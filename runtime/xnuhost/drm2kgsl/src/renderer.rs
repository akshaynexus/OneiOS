// SPDX-License-Identifier: MIT
//! The renderer's calls (glue/oneios_glue.c), each under the front's one lock.
use std::ffi::CStr;
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, IntoRawFd, OwnedFd, RawFd};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::Instant;

use libc::{c_char, c_int, c_void};

use crate::ffi;
use crate::Errno;

/// What the probe found (the capset's msm part).
pub use ffi::Caps;

/// A log line of the renderer: level 0 error, 1 info, 2 debug; "drm2kgsl: " and the text.
pub type LineFn = fn(level: u8, line: &str);
/// A context's `ring` passed `fence` (and every earlier fence of the ring). From any thread.
pub type RetireFn = fn(ctx: u32, ring: u32, fence: u64);

static SINKS: OnceLock<(LineFn, RetireFn)> = OnceLock::new();
static LOCK: Mutex<()> = Mutex::new(());

fn lock() -> MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

// ---- teardown timing (2026-12-13, the app-close half of app spam) ------------------------------------------------
// Every drm2kgsl call takes the one front lock. A context's destroy (its drawctxts, the slice's unbind, every object's
// GPUOBJ_FREE and close) and each resource's unref hold it while the render server's submits wait for it. These count
// how long each kind held it and how long submits waited while one of them held it (xnuhost's `gpu: 10 s teardown:`).
const HOLD_NONE: u8 = 0;
const HOLD_DESTROY: u8 = 1;
const HOLD_UNREF: u8 = 2;
static HOLDER: AtomicU8 = AtomicU8::new(HOLD_NONE);
static T_DESTROYS: AtomicU64 = AtomicU64::new(0);
static T_DESTROY_NS: AtomicU64 = AtomicU64::new(0);
static T_DESTROY_MAX: AtomicU64 = AtomicU64::new(0);
static T_UNREFS: AtomicU64 = AtomicU64::new(0);
static T_UNREF_NS: AtomicU64 = AtomicU64::new(0);
static T_UNREF_MAX: AtomicU64 = AtomicU64::new(0);
static T_WAITS: AtomicU64 = AtomicU64::new(0);
static T_WAIT_NS: AtomicU64 = AtomicU64::new(0);
static T_WAIT_MAX: AtomicU64 = AtomicU64::new(0);

/// One teardown call under the front lock: marks the holder, and at `done` adds the time held to its kind.
struct Holding {
    kind: u8,
    began: Instant,
}

impl Holding {
    fn new(kind: u8) -> Self {
        HOLDER.store(kind, Ordering::Relaxed);
        Holding { kind, began: Instant::now() }
    }

    fn done(self) -> u64 {
        let ns = self.began.elapsed().as_nanos() as u64;
        HOLDER.store(HOLD_NONE, Ordering::Relaxed);
        let (n, total, max) = if self.kind == HOLD_DESTROY {
            (&T_DESTROYS, &T_DESTROY_NS, &T_DESTROY_MAX)
        } else {
            (&T_UNREFS, &T_UNREF_NS, &T_UNREF_MAX)
        };
        n.fetch_add(1, Ordering::Relaxed);
        total.fetch_add(ns, Ordering::Relaxed);
        max.fetch_max(ns, Ordering::Relaxed);
        ns
    }
}

/// The front lock for a submit: the wait is counted when a teardown held the lock as the submit came to it.
fn lock_timed() -> MutexGuard<'static, ()> {
    if let Ok(g) = LOCK.try_lock() {
        return g;
    }
    let behind = HOLDER.load(Ordering::Relaxed) != HOLD_NONE;
    let began = Instant::now();
    let g = lock();
    if behind {
        let ns = began.elapsed().as_nanos() as u64;
        T_WAITS.fetch_add(1, Ordering::Relaxed);
        T_WAIT_NS.fetch_add(ns, Ordering::Relaxed);
        T_WAIT_MAX.fetch_max(ns, Ordering::Relaxed);
    }
    g
}

/// Teardown under the front lock since the start; the longest ones since the last call (taken: they start again).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct TeardownStats {
    pub destroys: u64,
    pub destroy_ns: u64,
    pub destroy_max_ns: u64,
    pub unrefs: u64,
    pub unref_ns: u64,
    pub unref_max_ns: u64,
    pub waits: u64,
    pub wait_ns: u64,
    pub wait_max_ns: u64,
}

pub fn teardown_stats() -> TeardownStats {
    TeardownStats {
        destroys: T_DESTROYS.load(Ordering::Relaxed),
        destroy_ns: T_DESTROY_NS.load(Ordering::Relaxed),
        destroy_max_ns: T_DESTROY_MAX.swap(0, Ordering::Relaxed),
        unrefs: T_UNREFS.load(Ordering::Relaxed),
        unref_ns: T_UNREF_NS.load(Ordering::Relaxed),
        unref_max_ns: T_UNREF_MAX.swap(0, Ordering::Relaxed),
        waits: T_WAITS.load(Ordering::Relaxed),
        wait_ns: T_WAIT_NS.load(Ordering::Relaxed),
        wait_max_ns: T_WAIT_MAX.swap(0, Ordering::Relaxed),
    }
}

extern "C" fn on_line(level: c_int, line: *const c_char) {
    if let (Some(&(f, _)), false) = (SINKS.get(), line.is_null()) {
        // SAFETY: the glue passes a NUL-terminated buffer of its own.
        let text = unsafe { CStr::from_ptr(line) }.to_string_lossy();
        f(level.clamp(0, 2) as u8, &text);
    }
}

extern "C" fn on_retire(ctx: u32, ring: u32, fence: u64) {
    if let Some(&(_, f)) = SINKS.get() {
        f(ctx, ring, fence)
    }
}

/// The renderer's tables and log, once per process: `ENOMEM` when the tables could not be made, `EEXIST` when it was
/// already started.
pub fn init(line: LineFn, retire: RetireFn) -> Result<(), Errno> {
    SINKS.set((line, retire)).map_err(|_| Errno(libc::EEXIST))?;
    let _g = lock();
    // SAFETY: two extern "C" functions with the glue's signatures.
    Errno::check(unsafe { ffi::oneios_d2k_init(on_line, on_retire) })
}

/// The DRM capset a guest gets (`virgl_renderer_capset_drm`, its bytes) and its msm figures.
#[derive(Clone)]
pub struct Capset {
    bytes: [u8; 256],
    len: usize,
    /// The figures the log line names.
    pub caps: Caps,
}

impl Capset {
    /// The capset's bytes, as the guest reads them.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

/// drm2kgsl_renderer_probe on a KGSL descriptor (the renderer keeps its own for the VBO).
pub fn probe(fd: BorrowedFd<'_>) -> Result<Capset, Errno> {
    let mut c = Capset { bytes: [0; 256], len: 0, caps: Caps::default() };
    let _g = lock();
    // SAFETY: the buffer and the summary are ours, of the sizes given.
    let r = unsafe { ffi::oneios_d2k_probe(fd.as_raw_fd(), c.bytes.as_mut_ptr().cast(), c.bytes.len(), &mut c.caps) };
    Errno::check(r)?;
    c.len = r as usize;
    Ok(c)
}

/// Whether context `id` exists.
pub fn context_exists(id: u32) -> bool {
    let _g = lock();
    // SAFETY: a lookup by id.
    unsafe { ffi::oneios_d2k_context_exists(id) }
}

/// A context on a KGSL descriptor (it owns `fd` from now on, also when this fails), named as the guest names it.
pub fn context_create(id: u32, fd: OwnedFd, name: &[u8]) -> Result<(), Errno> {
    let _g = lock();
    // SAFETY: the name's bytes and length; the fd is handed over.
    Errno::check(unsafe { ffi::oneios_d2k_context_create(id, fd.into_raw_fd(), name.as_ptr().cast(), name.len()) })
}

/// The context goes (virgl_context_remove). Returns how long the front lock was held for it (ns): its drawctxts
/// destroyed, its slice unbound and every object freed (patch 0012), while the render server's submits wait
/// (teardown_stats).
pub fn context_destroy(id: u32) -> u64 {
    let _g = lock();
    let held = Holding::new(HOLD_DESTROY);
    // SAFETY: a removal by id.
    unsafe { ffi::oneios_d2k_context_destroy(id) }
    held.done()
}

/// The context's commands (whole 32-bit words: the renderer reads them in place).
pub fn submit(id: u32, commands: &[u32]) -> Result<(), Errno> {
    let _g = lock_timed();
    // SAFETY: the words and their byte length.
    Errno::check(unsafe { ffi::oneios_d2k_submit(id, commands.as_ptr().cast(), std::mem::size_of_val(commands)) })
}

/// A mergeable fence on `ring` of context `id`: retired later through the retire callback, or from inside this call.
pub fn submit_fence(id: u32, ring: u32, fence: u64) -> Result<(), Errno> {
    let _g = lock();
    // SAFETY: plain values.
    Errno::check(unsafe { ffi::oneios_d2k_submit_fence(id, ring, fence) })
}

/// patch 0008: the context's class (oneios_gpu_policy.h enum og_class) and whether its queues carry KGSL's lowest level.
pub fn set_class(id: u32, cls: u32, lowest: bool) {
    let _g = lock();
    // SAFETY: plain values.
    unsafe { ffi::oneios_d2k_set_class(id, cls, lowest) }
}

/// Whether resource `res` exists.
pub fn resource_exists(res: u32) -> bool {
    let _g = lock();
    // SAFETY: a lookup by id.
    unsafe { ffi::oneios_d2k_resource_exists(res) }
}

/// A resource that is this dma-buf (a display surface: cached, `size` bytes). It owns `fd` when this succeeds; when it
/// fails the fd is closed.
pub fn resource_dmabuf(res: u32, fd: OwnedFd, size: u64) -> Result<(), Errno> {
    let _g = lock();
    let raw = fd.into_raw_fd();
    // SAFETY: the fd is handed over on success.
    let r = unsafe { ffi::oneios_d2k_resource_dmabuf(res, raw, size) };
    if r < 0 {
        // SAFETY: the glue left it the caller's.
        drop(unsafe { OwnedFd::from_raw_fd(raw) });
    }
    Errno::check(r)
}

/// The resource goes from the table (no detach from the contexts: [`unref`] does that).
pub fn resource_remove(res: u32) {
    let _g = lock();
    // SAFETY: a removal by id.
    unsafe { ffi::oneios_d2k_resource_remove(res) }
}

fn split(chunks: &[(RawFd, u64)]) -> (Vec<c_int>, Vec<u64>) {
    chunks.iter().copied().unzip()
}

/// Parks a single dma-buf for the following get_blob without allocating chunk arrays.
/// Like set_guest_blob_chunks, this hands the descriptor over even on error.
pub fn set_guest_blob(id: u32, blob_id: u64, fd: OwnedFd, size: u64) -> Result<(), Errno> {
    let _g = lock_blob();
    let fd = fd.into_raw_fd();
    // SAFETY: both stack values live through the call; the renderer takes the fd even on failure.
    Errno::check(unsafe { ffi::oneios_d2k_set_guest_blob_chunks(id, blob_id, &fd, &size, 1) })
}

/// patch 0001: a guest BO's pages as dma-bufs in the blob's order, parked for the [`get_blob`] that follows. Takes
/// every fd, also when it fails.
pub fn set_guest_blob_chunks(id: u32, blob_id: u64, chunks: Vec<(OwnedFd, u64)>) -> Result<(), Errno> {
    let (fds, sizes): (Vec<c_int>, Vec<u64>) = chunks.into_iter().map(|(f, s)| (f.into_raw_fd(), s)).unzip();
    let _g = lock_blob();
    // SAFETY: n fds (handed over) and n sizes.
    Errno::check(unsafe {
        ffi::oneios_d2k_set_guest_blob_chunks(id, blob_id, fds.as_ptr(), sizes.as_ptr(), fds.len() as u32)
    })
}

/// get_blob and the resource made from it (its fd, mapping, cache mode).
pub fn get_blob(id: u32, res: u32, blob_id: u64, size: u64, flags: u32) -> Result<(), Errno> {
    let _g = lock_blob();
    get_blob_locked(id, res, blob_id, size, flags)
}

/// A resource's host mapping: where it is (None: no mapping), its size and its cache mode (map_info).
pub fn resource_map(res: u32) -> Option<(Option<NonNull<u8>>, u64, u32)> {
    let (mut ptr, mut size, mut info) = (std::ptr::null_mut::<c_void>(), 0u64, 0u32);
    let _g = lock();
    // SAFETY: three outputs of ours.
    let r = unsafe { ffi::oneios_d2k_resource_map(res, &mut ptr, &mut size, &mut info) };
    (r == 0).then(|| (NonNull::new(ptr.cast()), size, info))
}

/// Attaches resource `res` to context `id` (or detaches it). `chunks`: the dma-bufs of a resource of several, which
/// the context imports each (they stay the caller's).
pub fn attach(id: u32, res: u32, on: bool, chunks: &[(BorrowedFd<'_>, u64)]) -> Result<(), Errno> {
    let raw: Vec<(RawFd, u64)> = chunks.iter().map(|(f, s)| (f.as_raw_fd(), *s)).collect();
    let (fds, sizes) = split(&raw);
    let _g = lock();
    // SAFETY: n fds (borrowed) and n sizes.
    Errno::check(unsafe { ffi::oneios_d2k_attach(id, res, on, fds.as_ptr(), sizes.as_ptr(), fds.len() as u32) })
}

/// The resource is detached from every context and goes.
pub fn unref(res: u32) {
    let _g = lock();
    let held = Holding::new(HOLD_UNREF);
    // SAFETY: by id.
    unsafe { ffi::oneios_d2k_unref(res) }
    held.done();
}

/// patch 0005: how often the render server's clock hold started, and its keep-alive submissions, since the start.
pub fn hold_stats() -> (u64, u64) {
    let (mut holds, mut keepalives) = (0, 0);
    // SAFETY: two outputs of ours. The renderer reads them under its own lock (no front lock: a retire callback calls this).
    unsafe { ffi::drm2kgsl_renderer_hold_stats(&mut holds, &mut keepalives) };
    (holds, keepalives)
}

/// patch 0015: 3-tier GPU/CPU level from xnuhost's policy: 0 = Governor, 1 = Interactive Mid (L3 boost + uclamp 384,
/// no PWR_MAX keep-alives), 2 = Turbo Top (PWR_MAX + L3 boost + keep-alives, uclamp 640).
pub fn set_tier(tier: u8) {
    // SAFETY: a plain value (atomics and its own lock in the renderer).
    unsafe { ffi::drm2kgsl_renderer_set_tier(tier as c_int) }
}

/// patch 0008: the GPU's level from xnuhost's policy: the top (true -> tier 2) or the governor's (false -> tier 0).
pub fn set_level(top: bool) {
    // SAFETY: a plain value (atomics and its own lock in the renderer).
    unsafe { ffi::drm2kgsl_renderer_set_level(top as c_int) }
}

/// patch 0007: KGSL's imports and the coherence read back of them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImportStats {
    pub imports: u64,
    pub checked: u64,
    pub kept: u64,
    pub dropped: u64,
    pub plain: u64,
    pub unreadable: u64,
}

/// patch 0007's counters since the start.
pub fn import_stats() -> ImportStats {
    let mut s = ImportStats::default();
    // SAFETY: six outputs of ours (read under the renderer's own lock).
    unsafe {
        ffi::drm2kgsl_renderer_import_stats(
            &mut s.imports,
            &mut s.checked,
            &mut s.kept,
            &mut s.dropped,
            &mut s.plain,
            &mut s.unreadable,
        )
    };
    s
}

/// patch 0019 (gpu-blob-cache): before a guest blob's dma-buf is made, a freed import of exactly the same pages for
/// context `id`'s next blob. `k1`, `k2`: two hashes of the page list (`k1` 0: no key, only clears the last one);
/// `generation`: xnuhost's discard generation, read before the blob's pages were known to be the guest's. True: the
/// cached import stands for the blob's dma-buf, none is to be set before [`get_blob`].
pub fn blob_cache_take(id: u32, k1: u64, k2: u64, generation: u64, size: u64) -> bool {
    let _g = lock_blob();
    // SAFETY: plain values.
    unsafe { ffi::oneios_d2k_blob_cache_take(id, k1, k2, generation, size) == 1 }
}

// ---- a blob make by step (patch 0020, xnuhost's `gpu: 10 s blob makes:` line) -------------------------------------
// The front lock as the blob calls take it: how often, how long they waited for it and how long they held it.
static B_LOCKS: AtomicU64 = AtomicU64::new(0);
static B_WAIT_NS: AtomicU64 = AtomicU64::new(0);
static B_HELD_NS: AtomicU64 = AtomicU64::new(0);

/// The front lock for a blob call, its wait and hold counted.
struct BlobLock {
    _g: MutexGuard<'static, ()>,
    at: Instant,
}

impl Drop for BlobLock {
    fn drop(&mut self) {
        B_HELD_NS.fetch_add(self.at.elapsed().as_nanos() as u64, Ordering::Relaxed);
    }
}

fn lock_blob() -> BlobLock {
    let asked = Instant::now();
    let g = lock();
    let at = Instant::now();
    B_LOCKS.fetch_add(1, Ordering::Relaxed);
    B_WAIT_NS.fetch_add(at.duration_since(asked).as_nanos() as u64, Ordering::Relaxed);
    BlobLock { _g: g, at }
}

/// A blob make's steps since the start: the KGSL imports (all, and those made outside the front lock), the binds, and
/// the front lock as the blob calls took it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BlobSteps {
    pub imports: u64,
    pub import_ns: u64,
    pub early: u64,
    pub early_ns: u64,
    pub binds: u64,
    pub bind_ns: u64,
    pub locks: u64,
    pub lock_wait_ns: u64,
    pub lock_held_ns: u64,
}

pub fn blob_steps() -> BlobSteps {
    let mut o = [0u64; 6];
    // SAFETY: six outputs of ours (atomics inside).
    unsafe { ffi::drm2kgsl_renderer_blob_steps(o.as_mut_ptr()) };
    BlobSteps {
        imports: o[0],
        import_ns: o[1],
        early: o[2],
        early_ns: o[3],
        binds: o[4],
        bind_ns: o[5],
        locks: B_LOCKS.load(Ordering::Relaxed),
        lock_wait_ns: B_WAIT_NS.load(Ordering::Relaxed),
        lock_held_ns: B_HELD_NS.load(Ordering::Relaxed),
    }
}

/// What [`blob_cache_take_get`] did: a cached import stood for the blob and get_blob ran (its result), or none did and
/// these are the cache's keys for the coming [`guest_blob_get`].
#[derive(Debug, PartialEq, Eq)]
pub enum Taken {
    Hit(Result<(), Errno>),
    Miss([u64; 4]),
}

fn get_blob_locked(id: u32, res: u32, blob_id: u64, size: u64, flags: u32) -> Result<(), Errno> {
    // SAFETY: plain values; the caller holds the front lock.
    Errno::check(unsafe { ffi::oneios_d2k_get_blob(id, res, blob_id, size, flags) })
}

/// A blob made on xnuhost's helpers (gpu-blob-helpers), whose take and get_blob must not be split by another blob of
/// the same context: the take ([`blob_cache_take`]) and, on a hit, the get_blob, in one hold of the front lock; on a
/// miss the keys the take left (k1 0 with `k1` 0).
#[allow(clippy::too_many_arguments)]
pub fn blob_cache_take_get(
    id: u32,
    k1: u64,
    k2: u64,
    generation: u64,
    size: u64,
    res: u32,
    blob_id: u64,
    flags: u32,
) -> Taken {
    let _g = lock_blob();
    // SAFETY: plain values.
    if unsafe { ffi::oneios_d2k_blob_cache_take(id, k1, k2, generation, size) } == 1 {
        return Taken::Hit(get_blob_locked(id, res, blob_id, size, flags));
    }
    let mut keys = [0u64; 4];
    // SAFETY: four outputs of ours.
    unsafe { ffi::oneios_d2k_blob_pending(id, keys.as_mut_ptr()) };
    Taken::Miss(keys)
}

/// The context's KGSL descriptor and the flags get_blob would import guest blob `blob_id` with (None: no such object
/// of `size` bytes waits for its blob).
pub fn blob_import_args(id: u32, blob_id: u64, size: u64) -> Option<(RawFd, u32)> {
    let (mut fd, mut flags): (c_int, u32) = (-1, 0);
    let _g = lock_blob();
    // SAFETY: two outputs of ours.
    let r = unsafe { ffi::oneios_d2k_blob_import_args(id, blob_id, size, &mut fd, &mut flags) };
    (r == 0 && fd >= 0).then_some((fd, flags))
}

/// GPUOBJ_IMPORT of a blob's dma-buf outside the front lock (the KGSL id, 0: failed). `kgsl_fd` is
/// [`blob_import_args`]'s: the context must live on through the call (xnuhost's lanes wait for its helpers).
pub fn blob_import(kgsl_fd: RawFd, dmabuf: BorrowedFd<'_>, kgsl_flags: u32) -> u32 {
    // SAFETY: plain values; the descriptors are open (the caller's).
    unsafe { ffi::drm2kgsl_renderer_blob_import(kgsl_fd, dmabuf.as_raw_fd(), kgsl_flags) }
}

/// The parts of an import made outside the lock: the context's KGSL descriptor, the import's id and its flags.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Early {
    pub kgsl_fd: RawFd,
    pub mem: u32,
    pub flags: u32,
}

/// A guest blob of one dma-buf made on xnuhost's helpers: the take's `keys` given back, the dma-buf (with `early`, as
/// imported outside the lock) parked, and get_blob, in one hold of the front lock. Takes the fd, and the import, also
/// when it fails.
#[allow(clippy::too_many_arguments)]
pub fn guest_blob_get(
    id: u32,
    keys: [u64; 4],
    fd: OwnedFd,
    early: Option<Early>,
    res: u32,
    blob_id: u64,
    size: u64,
    flags: u32,
) -> Result<(), Errno> {
    let _g = lock_blob();
    let raw = fd.into_raw_fd();
    match early {
        Some(e) => {
            // SAFETY: four keys of ours; the fd is handed over (closed on failure).
            let r = unsafe { ffi::oneios_d2k_blob_park(id, keys.as_ptr(), raw, e.mem, e.flags) };
            if r != 0 {
                // SAFETY: plain values: an import no get_blob takes.
                unsafe { ffi::drm2kgsl_renderer_blob_import_free(e.kgsl_fd, e.mem) };
                return Errno::check(r);
            }
        }
        None => {
            // SAFETY: four keys of ours, then the fd handed over (the renderer takes it, also on failure).
            let r = unsafe { ffi::oneios_d2k_blob_park(id, keys.as_ptr(), -1, 0, 0) };
            if r != 0 {
                // SAFETY: ours, not handed over.
                unsafe { libc::close(raw) };
                return Errno::check(r);
            }
            // SAFETY: one fd (handed over) and its size.
            Errno::check(unsafe { ffi::oneios_d2k_set_guest_blob_chunks(id, blob_id, &raw, &size, 1) })?;
        }
    }
    get_blob_locked(id, res, blob_id, size, flags)
}

/// [`guest_blob_get`] for a blob of several dma-bufs (imported in get_blob, as before). Takes every fd.
pub fn guest_blob_chunks_get(
    id: u32,
    keys: [u64; 4],
    chunks: Vec<(OwnedFd, u64)>,
    res: u32,
    blob_id: u64,
    size: u64,
    flags: u32,
) -> Result<(), Errno> {
    let (fds, sizes): (Vec<c_int>, Vec<u64>) = chunks.into_iter().map(|(f, s)| (f.into_raw_fd(), s)).unzip();
    let _g = lock_blob();
    // SAFETY: four keys of ours.
    let r = unsafe { ffi::oneios_d2k_blob_park(id, keys.as_ptr(), -1, 0, 0) };
    if r != 0 {
        for fd in fds {
            // SAFETY: ours, not handed over.
            unsafe { libc::close(fd) };
        }
        return Errno::check(r);
    }
    // SAFETY: n fds (handed over) and n sizes.
    Errno::check(unsafe {
        ffi::oneios_d2k_set_guest_blob_chunks(id, blob_id, fds.as_ptr(), sizes.as_ptr(), fds.len() as u32)
    })?;
    get_blob_locked(id, res, blob_id, size, flags)
}

/// patch 0019: the cache's bounds (`max_n` 0: off, and emptied).
pub fn blob_cache_set(max_n: u32, max_bytes: u64) {
    let _g = lock();
    // SAFETY: plain values (the renderer's own lock inside).
    unsafe { ffi::drm2kgsl_renderer_blob_cache_set(max_n, max_bytes) }
}

/// patch 0019's counters since the start (`entries` and `bytes`: now).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BlobCacheStats {
    pub takes: u64,
    pub hits: u64,
    pub parked: u64,
    pub evicted: u64,
    pub stale: u64,
    pub refused: u64,
    pub entries: u64,
    pub bytes: u64,
    /// v2: entries freed for not being taken within 1.5 s; frees not kept because their key had not recurred (one-off);
    /// imports freed by the cache's thread, and freed in the caller's call (a context's end, a full queue).
    pub aged: u64,
    pub oneoff: u64,
    pub reaped: u64,
    pub inline_frees: u64,
}

/// v2: one context's blob cache counts since the last read ([`blob_cache_rows`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BlobCacheRow {
    pub name: String,
    pub takes: u64,
    pub hits: u64,
    pub parked: u64,
    pub entries: u64,
}

/// v2: the contexts' counts since the last read (each read starts them again), under the renderer's own lock.
pub fn blob_cache_rows() -> Vec<BlobCacheRow> {
    const MAX: usize = 32;
    let mut names = [0u8; 24 * MAX];
    let mut counts = [0u64; 4 * MAX];
    // SAFETY: buffers of MAX rows of ours.
    let n = unsafe {
        ffi::drm2kgsl_renderer_blob_cache_rows(names.as_mut_ptr().cast(), counts.as_mut_ptr(), MAX as libc::c_int)
    };
    (0..n.clamp(0, MAX as libc::c_int) as usize)
        .map(|i| {
            let raw = &names[24 * i..24 * i + 24];
            let len = raw.iter().position(|&b| b == 0).unwrap_or(24);
            BlobCacheRow {
                name: String::from_utf8_lossy(&raw[..len]).into_owned(),
                takes: counts[4 * i],
                hits: counts[4 * i + 1],
                parked: counts[4 * i + 2],
                entries: counts[4 * i + 3],
            }
        })
        .collect()
}

/// v2: the cache's free queue emptied now (`age_all`: every entry aged out first), for the tests.
pub fn blob_cache_drain(age_all: bool) {
    // SAFETY: a plain value (the renderer's own locks inside).
    unsafe { ffi::drm2kgsl_renderer_blob_cache_drain(libc::c_int::from(age_all)) }
}

/// patch 0019's counters, read under the renderer's own lock (no front lock: the 10 s report may come from inside a
/// call that holds it).
pub fn blob_cache_stats() -> BlobCacheStats {
    let mut o = [0u64; 12];
    // SAFETY: twelve outputs of ours.
    unsafe { ffi::drm2kgsl_renderer_blob_cache_stats(o.as_mut_ptr()) };
    BlobCacheStats {
        takes: o[0],
        hits: o[1],
        parked: o[2],
        evicted: o[3],
        stale: o[4],
        refused: o[5],
        entries: o[6],
        bytes: o[7],
        aged: o[8],
        oneoff: o[9],
        reaped: o[10],
        inline_frees: o[11],
    }
}

/// patch 0022 (gpu-blob-share): a blob over the pages of a live import (another context's) shares it.
pub fn blob_share_set(on: bool) {
    // SAFETY: a plain value (the renderer's own lock inside).
    unsafe { ffi::drm2kgsl_renderer_blob_share_set(libc::c_int::from(on)) }
}

/// patch 0022's counters since the start (`live`: now).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BlobShareStats {
    /// Makes with a key looked up; shared (no udmabuf, no import); of them by the render server.
    pub looks: u64,
    pub shared: u64,
    pub shared_render: u64,
    /// Imports made shareable; freed with their last ref; not made shareable (the table full); binds KGSL refused.
    pub registered: u64,
    pub last: u64,
    pub full: u64,
    pub refused: u64,
    pub live: u64,
}

/// patch 0022's counters, under the renderer's own lock (no front lock).
pub fn blob_share_stats() -> BlobShareStats {
    let mut o = [0u64; 8];
    // SAFETY: eight outputs of ours.
    unsafe { ffi::drm2kgsl_renderer_blob_share_stats(o.as_mut_ptr()) };
    BlobShareStats {
        looks: o[0],
        shared: o[1],
        shared_render: o[2],
        registered: o[3],
        last: o[4],
        full: o[5],
        refused: o[6],
        live: o[7],
    }
}

/// oneios_gpu_policy.h's og_kgsl_priority, as the patched renderer has it (for the test that Rust's policy agrees).
pub fn policy_priority(cls: u32) -> u32 {
    // SAFETY: a pure function.
    unsafe { ffi::oneios_d2k_policy_priority(cls) }
}

/// oneios_gpu_policy.h's og_kgsl_queue_priority (patch 0016), as the patched renderer has it; `ui_rb` is gpu-kgsl-ui-rb (0-2).
pub fn policy_queue_priority(cls: u32, ui_rb: u8, prio: u32, rings: u32) -> u32 {
    // SAFETY: a pure function.
    unsafe { ffi::oneios_d2k_policy_queue_priority(cls, u32::from(ui_rb), prio, rings) }
}

/// oneios_gpu_policy.h's og_class_name, as the patched renderer has it.
pub fn policy_class_name(cls: u32) -> String {
    // SAFETY: a static string of the header's.
    unsafe { CStr::from_ptr(ffi::oneios_d2k_policy_class_name(cls)) }.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{ErrorKind, Read};
    use std::os::unix::net::UnixStream;

    fn assert_closed(mut peer: UnixStream) {
        // Nonblocking so an ownership regression fails promptly instead of hanging the test.
        peer.set_nonblocking(true).unwrap();
        match peer.read(&mut [0]) {
            Ok(0) => {}
            Err(e) if e.kind() == ErrorKind::WouldBlock => panic!("renderer did not consume the descriptor"),
            other => panic!("unexpected read: {other:?}"),
        }
    }

    #[test]
    fn rejected_guest_blob_consumes_single_and_multiple_fds() {
        if crate::AVAILABLE {
            init(|_, _| {}, |_, _, _| {}).unwrap();
        }
        // Context 0 never exists; the C renderer and the absent stub both consume descriptors on failure.
        let (fd, peer) = UnixStream::pair().unwrap();
        assert!(set_guest_blob(0, 1, fd.into(), 4096).is_err());
        assert_closed(peer);

        let (fd1, peer1) = UnixStream::pair().unwrap();
        let (fd2, peer2) = UnixStream::pair().unwrap();
        assert!(set_guest_blob_chunks(0, 2, vec![(fd1.into(), 4096), (fd2.into(), 8192)]).is_err());
        assert_closed(peer1);
        assert_closed(peer2);
    }
}

/// patch 0021 (gpu-free-async): a freed object's release (GPUOBJ_FREE, its munmaps, its dma-buf's close) on the glue's
/// release thread, outside the front lock, instead of in the unref that holds it. Off: in the call, as before.
pub fn release_set(on: bool) {
    // SAFETY: a plain value (the glue's own lock).
    unsafe { ffi::oneios_d2k_release_set(on as c_int) }
}

/// patch 0021: the release thread's counts since the start (`max_ns` since the last call).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReleaseStats {
    pub queued: u64,
    pub done: u64,
    pub ns: u64,
    pub max_ns: u64,
    /// releases made in the call: the queue full, or a dup of the context's KGSL descriptor refused
    pub refused: u64,
    /// queued and not released yet
    pub pending: u64,
}

pub fn release_stats() -> ReleaseStats {
    let mut o = [0u64; 6];
    // SAFETY: six outputs of ours.
    unsafe { ffi::oneios_d2k_release_stats(o.as_mut_ptr()) };
    ReleaseStats { queued: o[0], done: o[1], ns: o[2], max_ns: o[3], refused: o[4], pending: o[5] }
}

/// patch 0021: waits until every queued release is done (the renderer's shutdown, the tests).
pub fn release_flush() {
    // SAFETY: no arguments; the glue waits on its own condition.
    unsafe { ffi::oneios_d2k_release_flush() }
}

/// patch 0021: queues the release of a descriptor `fd` (and nothing else) as an unref's would be; false when off or the
/// queue refused it (then it is the caller's still). For the tests of the release thread.
pub fn release_fd_later(fd: std::os::fd::OwnedFd) -> bool {
    use std::os::fd::IntoRawFd;
    let raw = fd.into_raw_fd();
    // SAFETY: the descriptor is handed over when queued; taken back below when not.
    let queued =
        unsafe { ffi::oneios_d2k_release_later(-1, 0, std::ptr::null_mut(), 0, std::ptr::null_mut(), 0, raw) } != 0;
    if !queued {
        // SAFETY: ours again: not queued.
        drop(unsafe { <std::os::fd::OwnedFd as std::os::fd::FromRawFd>::from_raw_fd(raw) });
    }
    queued
}

#[cfg(all(test, drm2kgsl))]
mod release_tests {
    use super::*;

    /// gpu-free-async: off, nothing is queued; on, a release is queued and done by the thread (the descriptor closed:
    /// the pipe's reader sees its end), and the counts say it.
    #[test]
    fn release_thread_closes_what_it_is_given() {
        let _one = crate::FD_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pipe = || {
            let mut fds = [0; 2];
            // SAFETY: two outputs of ours.
            assert_eq!(unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) }, 0);
            // SAFETY: fresh descriptors of ours.
            unsafe {
                (
                    <std::os::fd::OwnedFd as std::os::fd::FromRawFd>::from_raw_fd(fds[0]),
                    <std::os::fd::OwnedFd as std::os::fd::FromRawFd>::from_raw_fd(fds[1]),
                )
            }
        };
        release_set(false);
        let (_r, w) = pipe();
        assert!(!release_fd_later(w));
        let before = release_stats();
        release_set(true);
        let mut readers = Vec::new();
        for _ in 0..64 {
            let (r, w) = pipe();
            assert!(release_fd_later(w));
            readers.push(r);
        }
        release_flush();
        release_set(false);
        let after = release_stats();
        assert_eq!(after.queued - before.queued, 64);
        assert_eq!(after.done - before.done, 64);
        assert_eq!(after.pending, 0);
        for r in readers {
            let mut b = [0u8; 1];
            use std::os::fd::AsRawFd;
            // SAFETY: reads into ours: 0 (the end) once the writer was closed by the thread.
            assert_eq!(unsafe { libc::read(r.as_raw_fd(), b.as_mut_ptr().cast(), 1) }, 0);
        }
    }
}
