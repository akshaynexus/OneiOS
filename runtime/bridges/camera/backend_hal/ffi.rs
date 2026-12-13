// SPDX-License-Identifier: MIT
//! The provider HAL over libbinder_ndk (Android only): the binder calls, the callback object the HAL calls, our gralloc
//! buffers. The parcels' layouts are the parent module's.
//!
//! Locks: the set-up (classes, provider, devices) is the back end's own (one thread: the helper's or camctl's). The
//! stream's state is one static lock shared with the HAL's calls into the callback (on this process's binder
//! threads) and the request thread; it is never held across a binder call of ours, since the HAL may call back while
//! it serves one.
use super::*;
use crate::cam_log;
use crate::convert::Yuv;
use crate::core::{Backend, FrameSink};
use crate::meta::{set_i32, torch_strength_level, CamInfo, CAM_MAX_LIST, CAM_TAG_AE_TARGET_FPS_RANGE};
use crate::util::verbose;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::ptr::null_mut;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

macro_rules! opaque {
    ($($name:ident),*) => { $( #[repr(C)] pub struct $name { _p: [u8; 0] } )* };
}
opaque!(AIBinder, AIBinderClass, AParcel, AStatus, AHardwareBuffer);

const STATUS_OK: i32 = 0;
const STATUS_UNKNOWN_TRANSACTION: i32 = -libc::EBADMSG;

type OnCreate = extern "C" fn(*mut c_void) -> *mut c_void;
type OnDestroy = extern "C" fn(*mut c_void);
type OnTransact = extern "C" fn(*mut AIBinder, u32, *const AParcel, *mut AParcel) -> i32;
type StringAllocator = extern "C" fn(*mut c_void, i32, *mut *mut c_char) -> bool;
type ByteAllocator = extern "C" fn(*mut c_void, i32, *mut *mut i8) -> bool;
type ArrayAllocator = extern "C" fn(*mut c_void, i32) -> bool;
type ElementAllocator = extern "C" fn(*mut c_void, usize, i32, *mut *mut c_char) -> bool;

#[repr(C)]
struct HardwareBufferDesc {
    width: u32,
    height: u32,
    layers: u32,
    format: u32,
    usage: u64,
    stride: u32,
    rfu0: u32,
    rfu1: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct HardwareBufferPlane {
    data: *mut u8,
    pixel_stride: u32,
    row_stride: u32,
}

#[repr(C)]
struct HardwareBufferPlanes {
    count: u32,
    planes: [HardwareBufferPlane; 4],
}

/// native_handle_t: version, numFds, numInts, then the fds and the ints.
#[repr(C)]
struct RawNativeHandle {
    version: c_int,
    num_fds: c_int,
    num_ints: c_int,
    data: [c_int; 0],
}

extern "C" {
    fn AIBinder_Class_define(
        descriptor: *const c_char,
        create: OnCreate,
        destroy: OnDestroy,
        transact: OnTransact,
    ) -> *mut AIBinderClass;
    fn AIBinder_associateClass(binder: *mut AIBinder, class: *const AIBinderClass) -> bool;
    fn AIBinder_new(class: *const AIBinderClass, args: *mut c_void) -> *mut AIBinder;
    fn AIBinder_decStrong(binder: *mut AIBinder);
    fn AIBinder_prepareTransaction(binder: *mut AIBinder, input: *mut *mut AParcel) -> i32;
    fn AIBinder_transact(
        binder: *mut AIBinder,
        code: u32,
        input: *mut *mut AParcel,
        output: *mut *mut AParcel,
        flags: u32,
    ) -> i32;
    fn AParcel_delete(parcel: *mut AParcel);
    fn AParcel_readStatusHeader(parcel: *const AParcel, status: *mut *mut AStatus) -> i32;
    fn AParcel_writeStatusHeader(parcel: *mut AParcel, status: *const AStatus) -> i32;
    fn AStatus_isOk(status: *const AStatus) -> bool;
    fn AStatus_getExceptionCode(status: *const AStatus) -> i32;
    fn AStatus_getServiceSpecificError(status: *const AStatus) -> i32;
    fn AStatus_newOk() -> *mut AStatus;
    fn AStatus_fromServiceSpecificError(error: i32) -> *mut AStatus;
    fn AStatus_delete(status: *mut AStatus);
    fn AParcel_getDataPosition(parcel: *const AParcel) -> i32;
    fn AParcel_setDataPosition(parcel: *const AParcel, position: i32) -> i32;
    fn AParcel_writeInt32(parcel: *mut AParcel, v: i32) -> i32;
    fn AParcel_writeInt64(parcel: *mut AParcel, v: i64) -> i32;
    fn AParcel_writeBool(parcel: *mut AParcel, v: bool) -> i32;
    fn AParcel_writeString(parcel: *mut AParcel, s: *const c_char, length: i32) -> i32;
    fn AParcel_writeByteArray(parcel: *mut AParcel, data: *const i8, length: i32) -> i32;
    fn AParcel_writeInt32Array(parcel: *mut AParcel, data: *const i32, length: i32) -> i32;
    fn AParcel_writeParcelFileDescriptor(parcel: *mut AParcel, fd: c_int) -> i32;
    fn AParcel_writeStrongBinder(parcel: *mut AParcel, binder: *mut AIBinder) -> i32;
    fn AParcel_readInt32(parcel: *const AParcel, v: *mut i32) -> i32;
    fn AParcel_readInt64(parcel: *const AParcel, v: *mut i64) -> i32;
    fn AParcel_readBool(parcel: *const AParcel, v: *mut bool) -> i32;
    fn AParcel_readString(parcel: *const AParcel, data: *mut c_void, allocator: StringAllocator) -> i32;
    fn AParcel_readByteArray(parcel: *const AParcel, data: *mut c_void, allocator: ByteAllocator) -> i32;
    fn AParcel_readStringArray(
        parcel: *const AParcel,
        data: *mut c_void,
        array: ArrayAllocator,
        element: ElementAllocator,
    ) -> i32;
    fn AParcel_readParcelFileDescriptor(parcel: *const AParcel, fd: *mut c_int) -> i32;
    fn AParcel_readStrongBinder(parcel: *const AParcel, binder: *mut *mut AIBinder) -> i32;
    fn AHardwareBuffer_allocate(desc: *const HardwareBufferDesc, out: *mut *mut AHardwareBuffer) -> c_int;
    fn AHardwareBuffer_release(buffer: *mut AHardwareBuffer);
    fn AHardwareBuffer_lockPlanes(
        buffer: *mut AHardwareBuffer,
        usage: u64,
        fence: i32,
        rect: *const c_void,
        out: *mut HardwareBufferPlanes,
    ) -> c_int;
    fn AHardwareBuffer_unlock(buffer: *mut AHardwareBuffer, fence: *mut i32) -> c_int;
}

// ---- parcels -----------------------------------------------------------------------------------------------------
/// An AParcel of libbinder_ndk as a [`Parcel`] (not owned: the reply type below deletes its own).
struct AParcelRef(*mut AParcel);

extern "C" fn string_allocator(ctx: *mut c_void, length: i32, out: *mut *mut c_char) -> bool {
    // SAFETY: ctx is the Option<Vec<u8>> read_string passed; out is the NDK's to fill.
    let into = unsafe { &mut *ctx.cast::<Option<Vec<u8>>>() };
    // length counts the terminator; -1 is a null string.
    if length < 0 {
        *into = Some(Vec::new());
        return true;
    }
    if length > 256 {
        return false;
    }
    let v = into.insert(vec![0; length as usize]);
    // SAFETY: as above.
    unsafe { *out = v.as_mut_ptr().cast() };
    true
}

extern "C" fn byte_allocator(ctx: *mut c_void, length: i32, out: *mut *mut i8) -> bool {
    // SAFETY: ctx is the Option<Vec<u8>> read_bytes passed; out is the NDK's to fill.
    let into = unsafe { &mut *ctx.cast::<Option<Vec<u8>>>() };
    if length < 0 {
        return false;
    }
    let v = into.insert(vec![0; (length as usize).max(1)]);
    v.truncate(length as usize);
    // SAFETY: as above (the capacity is at least one byte).
    unsafe { *out = v.as_mut_ptr().cast() };
    true
}

fn ok(rc: i32) -> Option<()> {
    (rc == STATUS_OK).then_some(())
}

impl Parcel for AParcelRef {
    fn position(&mut self) -> i32 {
        // SAFETY: a live parcel.
        unsafe { AParcel_getDataPosition(self.0) }
    }
    fn set_position(&mut self, at: i32) -> bool {
        // SAFETY: a live parcel.
        unsafe { AParcel_setDataPosition(self.0, at) == STATUS_OK }
    }
    fn write_i32(&mut self, v: i32) {
        // SAFETY: a live parcel.
        unsafe { AParcel_writeInt32(self.0, v) };
    }
    fn write_i64(&mut self, v: i64) {
        // SAFETY: a live parcel.
        unsafe { AParcel_writeInt64(self.0, v) };
    }
    fn write_bool(&mut self, v: bool) {
        // SAFETY: a live parcel.
        unsafe { AParcel_writeBool(self.0, v) };
    }
    fn write_string(&mut self, s: &str) {
        // SAFETY: a live parcel and `s.len()` bytes of UTF-8.
        unsafe { AParcel_writeString(self.0, s.as_ptr().cast(), s.len() as i32) };
    }
    fn write_bytes(&mut self, b: &[u8]) {
        let p = if b.is_empty() { std::ptr::null() } else { b.as_ptr().cast() };
        // SAFETY: a live parcel and `b.len()` bytes (NULL and 0 for none, as the C).
        unsafe { AParcel_writeByteArray(self.0, p, b.len() as i32) };
    }
    fn write_i32_array(&mut self, a: &[i32]) {
        let p = if a.is_empty() { std::ptr::null() } else { a.as_ptr() };
        // SAFETY: a live parcel and `a.len()` ints.
        unsafe { AParcel_writeInt32Array(self.0, p, a.len() as i32) };
    }
    fn write_fd(&mut self, fd: i32) {
        // SAFETY: a live parcel; binder duplicates the descriptor.
        unsafe { AParcel_writeParcelFileDescriptor(self.0, fd) };
    }
    fn read_i32(&mut self) -> Option<i32> {
        let mut v = 0;
        // SAFETY: a live parcel.
        ok(unsafe { AParcel_readInt32(self.0, &mut v) }).map(|()| v)
    }
    fn read_i64(&mut self) -> Option<i64> {
        let mut v = 0;
        // SAFETY: a live parcel.
        ok(unsafe { AParcel_readInt64(self.0, &mut v) }).map(|()| v)
    }
    fn read_bool(&mut self) -> Option<bool> {
        let mut v = false;
        // SAFETY: a live parcel.
        ok(unsafe { AParcel_readBool(self.0, &mut v) }).map(|()| v)
    }
    fn read_string(&mut self) -> Option<String> {
        let mut into: Option<Vec<u8>> = None;
        // SAFETY: a live parcel; the allocator fills `into`.
        ok(unsafe { AParcel_readString(self.0, (&mut into as *mut Option<Vec<u8>>).cast(), string_allocator) })?;
        let mut v = into.unwrap_or_default();
        if v.last() == Some(&0) {
            v.pop();
        }
        Some(String::from_utf8_lossy(&v).into_owned())
    }
    fn read_bytes(&mut self) -> Option<Vec<u8>> {
        let mut into: Option<Vec<u8>> = None;
        // SAFETY: a live parcel; the allocator fills `into`.
        ok(unsafe { AParcel_readByteArray(self.0, (&mut into as *mut Option<Vec<u8>>).cast(), byte_allocator) })?;
        Some(into.unwrap_or_default())
    }
    fn read_fd(&mut self) -> Option<i32> {
        let mut fd = -1;
        // SAFETY: a live parcel; the descriptor is ours.
        ok(unsafe { AParcel_readParcelFileDescriptor(self.0, &mut fd) }).map(|()| fd)
    }
}

impl AParcelRef {
    fn read_binder(&mut self) -> Option<*mut AIBinder> {
        let mut b = null_mut();
        // SAFETY: a live parcel; the binder's reference is ours.
        ok(unsafe { AParcel_readStrongBinder(self.0, &mut b) })?;
        (!b.is_null()).then_some(b)
    }

    fn write_binder(&mut self, b: *mut AIBinder) {
        // SAFETY: a live parcel and binder.
        unsafe { AParcel_writeStrongBinder(self.0, b) };
    }
}

/// A reply parcel, deleted on drop.
struct Reply(AParcelRef);

impl Drop for Reply {
    fn drop(&mut self) {
        // SAFETY: the reply transact gave us, deleted once.
        unsafe { AParcel_delete(self.0 .0) };
    }
}

/// A call (`call`): `fill` writes the arguments; the reply after its status was read (None on failure, said).
fn call(binder: *mut AIBinder, method: u32, what: &str, fill: impl FnOnce(&mut AParcelRef)) -> Option<Reply> {
    call_with_status(binder, method, what, fill).ok()
}

fn call_with_status(
    binder: *mut AIBinder,
    method: u32,
    what: &str,
    fill: impl FnOnce(&mut AParcelRef),
) -> Result<Reply, CallFailure> {
    let (mut input, mut output) = (null_mut(), null_mut());
    // SAFETY: a live binder; the parcels are the NDK's (transact takes `input`; `output` is ours to delete).
    let mut rc = unsafe { AIBinder_prepareTransaction(binder, &mut input) };
    if rc == STATUS_OK {
        fill(&mut AParcelRef(input));
        // SAFETY: as above.
        rc = unsafe { AIBinder_transact(binder, FIRST_CALL_TRANSACTION + method, &mut input, &mut output, 0) };
    }
    if rc != STATUS_OK {
        cam_log!("hal: {what}: binder status {rc}");
        if !input.is_null() {
            // SAFETY: a parcel transact did not take.
            unsafe { AParcel_delete(input) };
        }
        return Err(CallFailure::Transport);
    }
    let reply = Reply(AParcelRef(output));
    let mut status = null_mut();
    // SAFETY: the reply parcel; the status is deleted below.
    if unsafe { AParcel_readStatusHeader(output, &mut status) } != STATUS_OK || status.is_null() {
        cam_log!("hal: {what}: no status in the reply");
        return Err(CallFailure::Transport);
    }
    // SAFETY: the status read above, deleted once.
    unsafe {
        if AStatus_isOk(status) {
            AStatus_delete(status);
            return Ok(reply);
        }
        let exception = AStatus_getExceptionCode(status);
        let code = AStatus_getServiceSpecificError(status);
        AStatus_delete(status);
        cam_log!("hal: {what}: exception {exception}, camera status {code}");
        Err(CallFailure::Service { exception, status: code })
    }
}

// ---- the stream's state ------------------------------------------------------------------------------------------
struct Buffer {
    buffer: *mut AHardwareBuffer,
    state: BufferState,
}

struct Stream {
    session: *mut AIBinder,
    running: bool,
    submitting: bool,
    hal_buffers: bool,
    width: usize,
    height: usize,
    max_inflight: usize,
    inflight: usize,
    /// requests a processCaptureRequest call carries: 1, or a constrained high-speed session's batch (fps / 30)
    batch: usize,
    /// binder callback threads currently copying out of a locked AHardwareBuffer (outside STREAM lock)
    copying: usize,
    /// one-shot flag so AHardwareBuffer_lockPlanes / plane stride failures are logged once per stream
    lock_err_logged: bool,
    buffers: Vec<Buffer>,
    /// the preview template with our frame rate, sent with frame 0 (and updated on torch changes)
    settings: Vec<u8>,
    /// original preview template kept so torch toggles can patch CAM_TAG_FLASH_MODE cleanly
    base_settings: Vec<u8>,
    /// active camera id while streaming (so set_torch knows whether to patch request settings vs device AIDL)
    active_id: String,
    /// torch level in 0..=1000 applied to the active capture stream
    torch_level: u32,
    /// the zoom ratio in the active capture stream's settings (None: the template's own)
    zoom: Option<f32>,
    next_frame: u32,
    /// the exposure bias the guest asks for (Smart HDR's EV- frame) and the AE's values it starts from
    exposure: ExposurePlan,
    /// the still stream asked for the next open (2026-12-10, a photograph beside the preview; [`Backend::set_still`])
    still_wanted: Option<(i32, i32)>,
    /// the still stream the session took (None: none, or the HAL refused it and the stream runs alone)
    still: Option<(usize, usize)>,
    /// the stills asked and in flight
    stills: StillPlan,
    /// how results' metadata come, said once a stream: 1 by the FMQ, 2 inline
    results_said: u8,
    /// the capture results of the latest frames, for the guest's frames (2026-12-11, [`OcFrameMeta`])
    metas: ResultMetas,
    /// the open camera's highest sensitivity (SENSOR_INFO_SENSITIVITY_RANGE; 0: not known)
    sensitivity_max: i32,
    /// the open camera's active array width (SENSOR_INFO_ACTIVE_ARRAY_SIZE; 0: not known): a crop region's zoom
    active_width: i32,
    /// the shutter's time of each frame (frame % 64)
    stamps: [(u32, u64); 64],
    /// When the last sensor gap line was said (at most one each 200 ms)
    gap_said: Option<std::time::Instant>,
    /// the logical camera's active physical camera (LOGICAL_MULTI_CAMERA_ACTIVE_PHYSICAL_ID) of the latest result, and
    /// the latest zoom change sent (when, the ratio): the lens switch line ([`lens_switch`])
    physical: String,
    zoom_at: Option<(std::time::Instant, f32)>,
    /// the session puts `CONTROL_SETTINGS_OVERRIDE` in its requests (ZOOM with a zoom change), a request with ZOOM went
    /// (the next one sends OFF), and a zoom ramp under way ([`zoom_ramp_steps`])
    zoom_override: bool,
    override_sent: bool,
    zoom_ramp: Option<ZoomRamp>,
    /// The field of view through the last zoom change, frame by frame (one line a change).
    switch_watch: SwitchWatch,
    /// the ratio the guest asked last (x1000) and the camera's zoom range, and the cap on what the HAL is given for
    /// a lens that cannot serve the subject ([`LensGuard`], runtime-post23)
    zoom_asked: Option<(u32, (f32, f32))>,
    lens_guard: LensGuard,
    /// the guard's line said for the zoom capped now (said again once the zoom is under the cap; runtime-post25)
    guard_said: bool,
    /// the zoom in Samsung's style (`camera-zoom-style=samsung`, [`put_samsung_zoom`]; None: CONTROL_ZOOM_RATIO), and
    /// the lens jump under way in it (its target ratio; when its hold ends once its ramp is done)
    samsung: Option<SamsungZoom>,
    transition: Option<Transition>,
    sink: Option<Arc<dyn FrameSink>>,
    /// the 10 s rate line (`rate_note`): when it began, pictures copied to the ring, their copy time, the HAL's errors
    rate_since: Option<std::time::Instant>,
    rate: (u64, u64, u64, u64),
    /// when the latest preview picture came from the HAL, and since the last rate line the longest wait between two
    /// (ns) and the waits over 50 ms ([`arrival_note`])
    arrived: Option<std::time::Instant>,
    arrival_gap: (u64, u32),
    /// error messages for requests in flight when the stream stopped (2026-12-11, zm97): the close's flush answers each
    /// with ERROR_REQUEST / ERROR_RESULT / ERROR_BUFFER, as the HAL interface asks; counted, said once by `stop`
    flushed: u32,
}

// SAFETY: the binder and buffer pointers are libbinder_ndk's and libnativewindow's objects, usable from any thread;
// they are reached only with STREAM's lock held.
unsafe impl Send for Stream {}

static STREAM: Mutex<Stream> = Mutex::new(Stream {
    session: null_mut(),
    running: false,
    submitting: false,
    hal_buffers: false,
    width: 0,
    height: 0,
    max_inflight: 0,
    inflight: 0,
    batch: 1,
    copying: 0,
    lock_err_logged: false,
    buffers: Vec::new(),
    settings: Vec::new(),
    base_settings: Vec::new(),
    active_id: String::new(),
    torch_level: 0,
    zoom: None,
    next_frame: 0,
    exposure: ExposurePlan::new(),
    still_wanted: None,
    still: None,
    stills: StillPlan::new(),
    results_said: 0,
    metas: ResultMetas::new(),
    sensitivity_max: 0,
    active_width: 0,
    stamps: [(u32::MAX, u64::MAX); 64],
    gap_said: None,
    physical: String::new(),
    zoom_at: None,
    zoom_override: false,
    override_sent: false,
    zoom_ramp: None,
    switch_watch: SwitchWatch::new(),
    zoom_asked: None,
    lens_guard: LensGuard::new(),
    guard_said: false,
    samsung: None,
    transition: None,
    sink: None,
    rate_since: None,
    rate: (0, 0, 0, 0),
    arrived: None,
    arrival_gap: (0, 0),
    flushed: 0,
});
/// open replies of the buffers and new free buffers (the request thread waits on it)
static WAKE: Condvar = Condvar::new();

fn stream() -> MutexGuard<'static, Stream> {
    STREAM.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The platform's `AHardwareBuffer_getNativeHandle` (dlsym'd at the set-up).
static BUFFER_HANDLE: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
/// The lens switch's vendor sections ([`lens_sections`]), from the provider's vendor tags at the first camera list.
static LENS_SECTIONS: std::sync::OnceLock<Vec<u32>> = std::sync::OnceLock::new();
/// Whether the provider has Samsung's lens-switch tags ([`samsung_lens_tags`]), from the same list.
static SAMSUNG_TAGS: std::sync::OnceLock<Result<String, String>> = std::sync::OnceLock::new();

/// A lens jump in Samsung's style: its target ratio, and when its jump target and `transientAction` go back to 0 (set
/// as its ramp ends, [`SAMSUNG_TRANSITION_HOLD_MS`] later).
#[derive(Clone, Copy, Debug)]
struct Transition {
    target: f32,
    until: Option<std::time::Instant>,
}

/// A request's zoom style: Samsung's with the jump under way, or None (CONTROL_ZOOM_RATIO).
fn lens_zoom<'a>(samsung: &'a Option<SamsungZoom>, transition: &Option<Transition>) -> Option<LensZoom<'a>> {
    samsung.as_ref().map(|s| LensZoom { samsung: s, transition: transition.map(|t| t.target) })
}

/// A buffer's handle, copied (for its first trip to the HAL).
fn handle_of(buffer: *mut AHardwareBuffer) -> Option<NativeHandle> {
    let f = *BUFFER_HANDLE.get()?;
    // SAFETY: the platform function by its C signature; the handle belongs to the buffer and is read at once.
    unsafe {
        let f: extern "C" fn(*const AHardwareBuffer) -> *const RawNativeHandle = std::mem::transmute(f);
        let h = f(buffer);
        if h.is_null() {
            return None;
        }
        let (nf, ni) = ((*h).num_fds.max(0) as usize, (*h).num_ints.max(0) as usize);
        let data = std::slice::from_raw_parts((*h).data.as_ptr(), nf + ni);
        Some(NativeHandle { fds: data[..nf].to_vec(), ints: data[nf..].to_vec() })
    }
}

/// A buffer came back: in a result (the request it belonged to is done) or unused (`buffer_done`).
/// Releases the STREAM lock while locking/converting/unlocking the AHardwareBuffer so binder callbacks
/// (shutter timestamps, buffer requests) are not blocked during frame conversion. A still's picture is converted on the
/// still thread ([`still_thread`]), not on the HAL's result thread.
fn buffer_done(mut st: MutexGuard<'static, Stream>, r: Returned) {
    if r.result && st.inflight > 0 {
        st.inflight -= 1;
    }
    let Some(index) = usize::try_from(r.id).ok().filter(|&i| i >= 1 && i <= st.buffers.len()).map(|i| i - 1) else {
        WAKE.notify_all();
        return;
    };
    // a picture of the still stream (2026-12-10): to the sink's still lane with its tag
    let still = if st.buffers[index].state.stream == STILL_STREAM { Some(st.stills.done(r.frame)) } else { None };
    let b = &st.buffers[index];
    if let Some(None) = still {
        // not one we asked (a buffer the HAL gave back unused): nothing to hand on
        st.buffers[index].state.held = false;
        WAKE.notify_all();
        return;
    }
    if let (Some(Some((tag, _))), false) = (still, r.picture) {
        cam_log!("hal: still {tag} lost: frame {}'s still buffer came back without a picture", r.frame);
    }
    if r.picture && st.running && b.state.held {
        let stamp = st.stamps[(r.frame % 64) as usize];
        let time = if stamp.0 == r.frame && stamp.1 != 0 { stamp.1 } else { crate::util::monotonic_ns() };
        let buffer = b.buffer;
        let (width, height) = match (still, st.still) {
            (Some(_), Some(size)) => size,
            _ => (st.width, st.height),
        };
        let sink = st.sink.clone();
        // the frame's exposure (a biased request's values, else the AE's latest), and whether its luma is measured;
        // a still's: its request's bias, else the AE's (the stream's picture of the same request reads the plan)
        let (mut exposure, biased) = match still {
            Some(Some((_, e))) => (e.unwrap_or_else(|| st.exposure.ae_exposure(r.frame)), None),
            _ => st.exposure.frame_done(r.frame),
        };
        // the frame's own capture result (2026-12-11): it goes to the guest after the picture, and fills the header's
        // exposure words when the plan has none
        exposure.meta = st.metas.get(r.frame);
        // the field of view through a zoom change, from this frame's own result (a stream frame, not a still)
        if still.is_none() {
            let m = exposure.meta;
            let zoom = m.filter(|m| m.known & OC_META_ZOOM != 0).map(|m| m.zoom_milli);
            let physical = m.filter(|m| m.known & OC_META_PHYSICAL != 0).map(|m| m.physical as u8);
            if let Some(line) = st.switch_watch.frame(r.frame, zoom, physical, std::time::Instant::now()) {
                cam_log!("{line}");
            }
        }
        if let Some(m) = exposure.meta {
            if exposure.time_ns == 0 && m.known & OC_META_EXPOSURE != 0 {
                exposure.time_ns = m.exposure_ns;
            }
            if exposure.iso == 0 {
                exposure.iso = m.effective_iso();
            }
        }
        let still_tag = still.flatten().map(|(tag, _)| tag);
        let measure = still_tag.is_none() && (biased.is_some() || st.exposure.measuring(r.frame));
        if still_tag.is_none() {
            arrival_note(&mut st);
        }
        // Keep `held = true` and bump `copying` so neither submit()/CALLBACK_REQUEST_BUFFERS nor teardown()
        // reuses or releases this AHardwareBuffer until the copy finishes.
        st.copying += 1;
        drop(st);
        let job = CopyJob {
            buffer: buffer as usize,
            index,
            frame: r.frame,
            width,
            height,
            sink,
            time,
            exposure,
            biased,
            still_tag,
            measure,
            on_still_thread: false,
        };
        match still_tag {
            Some(_) => still_thread(job),
            None => copy_out(job),
        }
        return;
    }
    st.buffers[index].state.held = false;
    WAKE.notify_all();
}

/// A returned picture to copy out of its locked AHardwareBuffer into the ring ([`copy_out`]).
struct CopyJob {
    /// the AHardwareBuffer (a pointer, kept as an address so the job can go to the still thread)
    buffer: usize,
    index: usize,
    frame: u32,
    width: usize,
    height: usize,
    sink: Option<Arc<dyn FrameSink>>,
    time: u64,
    exposure: crate::core::Exposure,
    biased: Option<Biased>,
    still_tag: Option<u32>,
    measure: bool,
    /// copied on the still thread (said in the still's line)
    on_still_thread: bool,
}

/// `ONEIOS_CAMERA_STILL_THREAD=0` (the helper's environment, inherited from xnuhost's): a still is copied on the HAL's
/// result thread, as before 2026-12-11.
fn still_thread_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("ONEIOS_CAMERA_STILL_THREAD").map_or(true, |v| v.trim() != "0"))
}

/// A still's copy goes to a thread of its own (2026-12-11, zm111-zm115): the HAL delivers its results one after the
/// other on its callback, so while a 4080x3060 still (18 MiB of NV12, plus its means) was converted there, the preview's
/// next pictures waited behind it, then came at once and all but the newest were passed over (the hub's `a gap of 332
/// ms ... (the sensor's own 133.4 ms) ... (a photograph)`, `still 2 came: 305 ms and 3 stream frames after the ask`).
/// One thread, so the stills are copied in the order they came (the still lane has one place). An ordinary thread: no
/// realtime class, no nice value. If it cannot be started the copy is made here.
fn still_thread(mut job: CopyJob) {
    static WORKER: Mutex<Option<std::sync::mpsc::Sender<CopyJob>>> = Mutex::new(None);
    if !still_thread_on() {
        copy_out(job);
        return;
    }
    job.on_still_thread = true;
    let mut worker = WORKER.lock().unwrap_or_else(PoisonError::into_inner);
    if worker.is_none() {
        let (tx, rx) = std::sync::mpsc::channel::<CopyJob>();
        let started = std::thread::Builder::new().name("oneios-cam-still".into()).spawn(move || {
            for job in rx {
                copy_out(job);
            }
        });
        match started {
            Ok(_) => *worker = Some(tx),
            Err(e) => {
                cam_log!("hal: the still thread could not be started ({e}): stills are copied on the result thread")
            }
        }
    }
    let job = match worker.as_ref() {
        Some(tx) => match tx.send(job) {
            Ok(()) => return,
            Err(std::sync::mpsc::SendError(job)) => job,
        },
        None => job,
    };
    *worker = None;
    drop(worker);
    copy_out(CopyJob { on_still_thread: false, ..job });
}

/// Copies a returned picture out of its AHardwareBuffer into the ring (a still into the still lane) and gives the
/// buffer back to the request thread. `copying` was counted for it by [`buffer_done`].
fn copy_out(job: CopyJob) {
    let CopyJob {
        buffer,
        index,
        frame,
        width,
        height,
        sink,
        time,
        exposure,
        biased,
        still_tag,
        measure,
        on_still_thread,
    } = job;
    let buffer = buffer as *mut AHardwareBuffer;
    // SAFETY: an all-zero planes record to fill.
    let mut planes: HardwareBufferPlanes = unsafe { std::mem::zeroed() };
    let began = std::time::Instant::now();
    // SAFETY: our buffer, held (and counted in `copying`) until the end of this copy; locked for reading and unlocked
    // below.
    let lock_rc = unsafe {
        AHardwareBuffer_lockPlanes(buffer, AHARDWAREBUFFER_USAGE_CPU_READ_OFTEN, -1, std::ptr::null(), &mut planes)
    };
    let mut lock_err: Option<String> = None;
    let mut copied_ns = None;
    let mut luma = None;
    let mut means = None;
    if lock_rc == 0 {
        let p = planes.planes;
        let y_stride = p[0].row_stride as usize;
        let uv_stride = p[1].row_stride as usize;
        let uv_step = p[1].pixel_stride as usize;
        let valid_strides = y_stride >= width && uv_step >= 1 && uv_stride >= (width / 2) * uv_step;
        if planes.count >= 3 && !p[0].data.is_null() && !p[1].data.is_null() && !p[2].data.is_null() && valid_strides {
            // SAFETY: the locked buffer's planes, as gralloc describes them, valid until the unlock.
            let picture =
                unsafe { Yuv::from_raw(p[0].data, p[1].data, p[2].data, y_stride, uv_stride, uv_step, width, height) };
            if measure {
                luma = Some(luma_mean(&picture));
            }
            if still_tag.is_some() {
                means = Some(still_means(&picture));
            }
            if let Some(sink) = &sink {
                let from = std::time::Instant::now();
                match still_tag {
                    Some(tag) => sink.still(&picture, time, exposure, tag),
                    None => sink.frame_exposed(&picture, time, exposure),
                }
                copied_ns = Some(from.elapsed().as_nanos() as u64);
            }
        } else {
            lock_err = Some(format!(
                "unexpected planes: count={}, y_stride={}, uv_stride={}, uv_step={} for {}x{}",
                planes.count, y_stride, uv_stride, uv_step, width, height
            ));
        }
        // SAFETY: as above.
        unsafe { AHardwareBuffer_unlock(buffer, null_mut()) };
    } else {
        lock_err = Some(format!("AHardwareBuffer_lockPlanes returned {lock_rc}"));
    }
    let whole_ms = began.elapsed().as_secs_f64() * 1e3;
    let mut st = stream();
    if let Some(err) = lock_err {
        if !st.lock_err_logged {
            st.lock_err_logged = true;
            cam_log!("hal: frame drop: {err}");
        }
    }
    st.copying -= 1;
    if let (Some(ns), None) = (copied_ns, still_tag) {
        rate_note(&mut st, ns, false);
    }
    if let Some(line) = luma.and_then(|l| st.exposure.measured(frame, l, biased.as_ref())) {
        cam_log!("{line}");
    }
    if let (Some(tag), Some([y, cb, cr, n, bcb, bcr])) = (still_tag, means) {
        let thread = if on_still_thread {
            "on the still thread, the HAL's result thread free meanwhile"
        } else {
            "on the HAL's result thread (ONEIOS_CAMERA_STILL_THREAD=0)"
        };
        cam_log!(
            "hal: still {tag} as the HAL gave it ({width}x{height}): mean Y {y} Cb {cb} Cr {cr}; {n} bright samples (Y \
             {STILL_BRIGHT_Y}+, every 2nd pixel of every 4th row) Cb {bcb} Cr {bcr}; copied in {whole_ms:.1} ms {thread}"
        );
    }
    if index < st.buffers.len() && st.buffers[index].buffer == buffer {
        st.buffers[index].state.held = false;
    }
    WAKE.notify_all();
}

/// A preview picture came from the HAL: the longest wait between two of them and how many waits passed 50 ms, for the
/// 10 s rate line (2026-12-11): whether a gap the guest sees began on the host (the HAL late) or after it.
fn arrival_note(st: &mut Stream) {
    let now = std::time::Instant::now();
    if let Some(at) = st.arrived.replace(now) {
        let gap = now.duration_since(at).as_nanos() as u64;
        st.arrival_gap.0 = st.arrival_gap.0.max(gap);
        if gap > 50_000_000 {
            st.arrival_gap.1 += 1;
        }
    }
}

/// The helper's 10 s rate line (2026-12-10, zm26-zm28: the HAL made 30 frames a second, about one reached the guest's
/// camera): pictures copied into the ring (each converted to NV12 once), their copy time, and the HAL's error messages.
/// `error`: one error message, else one copy of `ns`.
fn rate_note(st: &mut Stream, ns: u64, error: bool) {
    let now = std::time::Instant::now();
    let since = *st.rate_since.get_or_insert(now);
    if error {
        st.rate.3 += 1;
    } else {
        st.rate.0 += 1;
        st.rate.1 += ns;
        st.rate.2 = st.rate.2.max(ns);
    }
    let span = now.duration_since(since).as_secs_f64();
    if span < 10.0 {
        return;
    }
    let (copies, total, max, errors) = std::mem::take(&mut st.rate);
    let (gap, late) = std::mem::take(&mut st.arrival_gap);
    st.rate_since = Some(now);
    cam_log!(
        "hal: 10 s: {copies} pictures copied ({:.1} fps) of {}x{}, {:.1} ms a copy (at most {:.1}); the longest wait for \
         the HAL's next picture {:.1} ms, {late} over 50 ms; {errors} error messages",
        copies as f64 / span,
        st.width,
        st.height,
        if copies > 0 { total as f64 / 1e6 / copies as f64 } else { 0.0 },
        max as f64 / 1e6,
        gap as f64 / 1e6
    );
}

use crate::backend_ndk::AHARDWAREBUFFER_USAGE_CPU_READ_OFTEN;

fn reply_ok(out: *mut AParcel) {
    // SAFETY: a fresh OK status written into the reply and deleted.
    unsafe {
        let status = AStatus_newOk();
        AParcel_writeStatusHeader(out, status);
        AStatus_delete(status);
    }
}

/// The stream's end by itself: the sink's error, outside the lock.
fn stream_error(st: MutexGuard<'_, Stream>, errno: i32) {
    let sink = if st.running { st.sink.clone() } else { None };
    drop(st);
    if let Some(s) = sink {
        s.error(errno);
    }
}

/// A result's metadata, read for every frame while the stream runs (2026-12-11: before, only while the exposure plan
/// wanted the AE's values, so from about frame 22 on the frames and stills went to the guest with exposure 0 and ISO 0,
/// zm73): the AE's values go to the plan, the values the guest's frames carry to [`ResultMetas`]. How the results come
/// (inline, or by the FMQ this helper does not read: then inline once the HAL finds it full) and which of the tags the
/// guest gets they have are said once a stream.
fn result_meta(frame: u32, fmq: i64, meta: &[u8]) {
    let mut st = stream();
    if meta.is_empty() {
        if fmq > 0 && st.results_said & 1 == 0 {
            st.results_said |= 1;
            cam_log!(
                "hal: frame {frame}'s result metadata by the FMQ ({fmq} bytes): no AE values until it comes inline"
            );
        }
        return;
    }
    if st.results_said & 2 == 0 {
        st.results_said |= 2;
        cam_log!("hal: result metadata inline from frame {frame} ({} bytes)", meta.len());
    }
    let part = result_frame_meta(meta, st.sensitivity_max, st.active_width);
    if st.results_said & 4 == 0 && part.known & (OC_META_SENSITIVITY | OC_META_EXPOSURE) != 0 {
        st.results_said |= 4;
        cam_log!("{}", result_tags_line(frame, meta));
    }
    st.metas.put(frame, &part);
    st.exposure.result(frame, meta);
    // a lens that cannot serve the subject is kept out of the ratio the HAL is given (runtime-post23, `LensGuard`)
    let lenses = guard_lenses();
    if let (false, true, Some((asked_milli, range))) = (lenses.is_empty(), st.running, st.zoom_asked) {
        let on = if part.known & OC_META_ZOOM != 0 { part.zoom_milli as f32 / 1000.0 } else { st.zoom.unwrap_or(1.0) };
        // the ultra-wide's frames are not read (`guard_reads`): the guard stays as the wide's last frames left it
        let change = guard_reads(on)
            .then(|| st.lens_guard.frame(lenses, guard_current(lenses, on), result_focus_m(meta), part.effective_iso()))
            .flatten();
        if let Some(change) = change {
            let asked = zoom_ratio(asked_milli.max(1), range).filter(|_| asked_milli != 0).unwrap_or(1.0);
            // every change is said (rare: ENTER_FRAMES and CLEAR_FRAMES); zm142's were not, as the asked zoom was
            // under the cap then, and the cap at the next lens button said nothing either
            cam_log!("{}", guard_line(lenses, &change, asked));
            st.guard_said = change.cap.is_some_and(|cap| asked > cap);
            if !st.base_settings.is_empty() {
                let _ = send_zoom(&mut st, asked_milli, range);
            }
        }
    }
    if let Some(id) = active_physical_id(meta) {
        if id != st.physical {
            if !st.physical.is_empty() {
                let line = lens_switch(&st, frame, &id);
                cam_log!("{line}");
            }
            st.physical = id;
        }
    }
}

/// The callback the HAL calls (ICameraDeviceCallback), on this process's binder threads.
extern "C" fn callback_transact(_: *mut AIBinder, code: u32, input: *const AParcel, out: *mut AParcel) -> i32 {
    let mut p = AParcelRef(input.cast_mut());
    match code.wrapping_sub(FIRST_CALL_TRANSACTION) {
        CALLBACK_NOTIFY => {
            for m in read_notify(&mut p) {
                match m {
                    Notify::Shutter { frame, time } => {
                        let mut st = stream();
                        st.stamps[(frame % 64) as usize] = (frame, time);
                        if let Some(line) = gap_line(&mut st, frame) {
                            cam_log!("{line}");
                        }
                    }
                    Notify::Error { frame, code } => {
                        let mut st = stream();
                        if code != 1 && !st.running {
                            // a request in flight at the stop, answered by the close's flush (zm97: 5 of them, each
                            // error 3 and 4, read as a fault at Photo to Video): counted, said once by `stop`
                            st.flushed += 1;
                            continue;
                        }
                        cam_log!("hal: error {code} for frame {frame} (1 device, 2 request, 3 result, 4 buffer)");
                        if code == 1 {
                            stream_error(st, libc::EIO);
                        } else {
                            rate_note(&mut st, 0, true);
                        }
                    }
                }
            }
            reply_ok(out);
        }
        CALLBACK_RESULT => {
            let want = stream().running;
            read_results(&mut p, want, &mut result_meta, &mut |r| {
                buffer_done(stream(), r);
            });
            reply_ok(out);
        }
        CALLBACK_REQUEST_BUFFERS => {
            // The HAL asks for buffers itself (HAL buffer management): every free buffer of ours may go out.
            let requests = read_buffer_requests(&mut p);
            reply_ok(out);
            let mut st = stream();
            let handles: Vec<Option<NativeHandle>> =
                st.buffers.iter().map(|b| if b.state.sent { None } else { handle_of(b.buffer) }).collect();
            let running = st.running;
            let mut states: Vec<BufferState> = st.buffers.iter().map(|b| b.state).collect();
            write_buffer_replies(&mut AParcelRef(out), &requests, running, &mut states, |i| handles[i].as_ref());
            for (b, s) in st.buffers.iter_mut().zip(states) {
                b.state = s;
            }
        }
        CALLBACK_RETURN_BUFFERS => {
            read_returned(&mut p, &mut |r| {
                buffer_done(stream(), r);
            });
            reply_ok(out);
        }
        METHOD_INTERFACE_VERSION => {
            reply_ok(out);
            AParcelRef(out).write_i32(3);
        }
        METHOD_INTERFACE_HASH => {
            reply_ok(out);
            AParcelRef(out).write_string(DEVICE_V3_HASH);
        }
        _ => return STATUS_UNKNOWN_TRANSACTION,
    }
    STATUS_OK
}

extern "C" fn class_create(args: *mut c_void) -> *mut c_void {
    args
}
extern "C" fn class_destroy(_: *mut c_void) {}
extern "C" fn no_transact(_: *mut AIBinder, _: u32, _: *const AParcel, _: *mut AParcel) -> i32 {
    STATUS_UNKNOWN_TRANSACTION
}

/// The request thread: a request per free buffer (or, with the HAL's own buffer management, up to its count in
/// flight), until the stop (`submit`).
fn submit() {
    let mut st = stream();
    while st.submitting {
        // A batch goes whole (a constrained high-speed session takes its requests fps / 30 at a time); 1 otherwise.
        let batch = st.batch.max(1);
        let free: Vec<usize> = if st.hal_buffers {
            Vec::new()
        } else {
            st.buffers
                .iter()
                .enumerate()
                .filter(|(_, b)| !b.state.held && b.state.stream == 0)
                .map(|(i, _)| i)
                .take(batch)
                .collect()
        };
        if st.inflight + batch > st.max_inflight.max(batch) || (!st.hal_buffers && free.len() < batch) {
            let (guard, timeout) =
                WAKE.wait_timeout(st, Duration::from_secs(1)).unwrap_or_else(PoisonError::into_inner);
            st = guard;
            // With the HAL's own buffer management a failed request returns no buffer: after a second without one,
            // the count of requests in flight starts again.
            if timeout.timed_out() && st.hal_buffers {
                st.inflight = 0;
            }
            continue;
        }
        // The settings go with the first request and whenever torch state changes (empty = as the request before);
        // a buffer's handle only on its first trip.
        let mut taken = std::mem::take(&mut st.settings);
        let mut from_ramp = false;
        // A zoom ramp's next ratio (any other change ends it: a torch's settings carry the ratio asked), and after a
        // request with the zoom override ZOOM the stream's settings again (OFF: "as before" would repeat ZOOM).
        if batch == 1 {
            let s: &mut Stream = &mut st;
            let torch = (s.torch_level > 0).then_some(s.torch_level);
            // Samsung's style: a jump's hold starts once its ramp is done, and ends with a request without its target.
            let now = std::time::Instant::now();
            if s.zoom_ramp.is_none() {
                if let Some(t) = s.transition.as_mut() {
                    t.until.get_or_insert(now + Duration::from_millis(SAMSUNG_TRANSITION_HOLD_MS));
                }
            }
            if !taken.is_empty() {
                s.zoom_ramp = None;
            } else if let Some(z) = s.zoom_ramp.as_mut().and_then(ZoomRamp::next_ratio) {
                from_ramp = true;
                taken = request_settings_with(&s.base_settings, torch, Some(z), lens_zoom(&s.samsung, &s.transition)).0;
                if s.zoom_override {
                    put_zoom_override(&mut taken, true);
                }
            } else if s.zoom_ramp.take().is_some() || s.override_sent {
                taken = request_settings_with(&s.base_settings, torch, s.zoom, lens_zoom(&s.samsung, &s.transition)).0;
            } else if s.transition.is_some_and(|t| t.until.is_some_and(|u| now >= u)) {
                s.transition = None;
                taken = request_settings_with(&s.base_settings, torch, s.zoom, lens_zoom(&s.samsung, &None)).0;
            }
        }
        let taken_zoom = (!taken.is_empty()).then(|| asks_zoom_override(&taken));
        let mut taken_sent = batch > 1;
        let first = st.next_frame;
        // A still asked (2026-12-10): armed when a still buffer is free (ours, or with the HAL's own buffer management
        // fewer stills in flight than its buffers); its bias goes to the exposure plan for this one request (at 0 EV too:
        // a manual request at the AE's values, 2026-12-11, unless ONEIOS_CAMERA_STILL_EV0=ae).
        let mut still_tag = None;
        if batch == 1 && st.still.is_some() {
            let still_free = still_buffer_free(&st);
            if let Some((bias, _)) = st.stills.arm(still_free) {
                if st.stills.asks_exposure(bias) {
                    st.exposure.ask(bias, 1, first);
                }
            }
        }
        // An exposure bias (one request at a time: a high-speed batch has none): the biased request's settings, the
        // requests after it repeat them, then the stream's own again.
        let settings = if batch > 1 {
            taken
        } else {
            let s: &mut Stream = &mut st;
            let (torch, zoom, base) = ((s.torch_level > 0).then_some(s.torch_level), s.zoom, &s.base_settings);
            let lens = lens_zoom(&s.samsung, &s.transition);
            let next = s.exposure.next_request(first, || request_settings_with(base, torch, zoom, lens).0);
            if s.still.is_some() {
                still_tag = s.stills.attach(first, &next);
            }
            match next {
                NextRequest::As => {
                    taken_sent = true;
                    taken
                }
                NextRequest::Biased(biased, _) | NextRequest::Restore(biased) => {
                    if let (true, Some(r)) = (from_ramp, s.zoom_ramp.as_mut()) {
                        r.back(); // the ramp's step goes with a later request
                    }
                    biased
                }
                NextRequest::Repeat(_) => {
                    match (from_ramp, s.zoom_ramp.as_mut()) {
                        (true, Some(r)) => r.back(),
                        _ => s.settings = taken, // a torch or zoom change: with the request after the biased ones
                    }
                    Vec::new()
                }
                NextRequest::Dropped { bias_milli, waited } => {
                    cam_log!(
                        "hal: exposure {:+.2} EV not taken: no AE values in {waited} requests (results by the FMQ?)",
                        f64::from(bias_milli) / 1000.0
                    );
                    taken_sent = true;
                    taken
                }
            }
        };
        if let (true, Some(zoom)) = (taken_sent, taken_zoom) {
            st.override_sent = zoom;
        }
        st.next_frame += batch as u32;
        st.inflight += batch;
        let mut handles = Vec::with_capacity(batch);
        for &b in &free {
            st.buffers[b].state.held = true;
            handles.push((!st.buffers[b].state.sent).then(|| handle_of(st.buffers[b].buffer)).flatten());
        }
        // the still's buffer: a free one of ours (held from here), or the HAL's own buffer management asks for it
        let still_buffer = still_tag.and_then(|_| {
            if st.hal_buffers {
                return None;
            }
            let i = st.buffers.iter().position(|b| !b.state.held && b.state.stream == STILL_STREAM)?;
            st.buffers[i].state.held = true;
            Some(i)
        });
        let still_handle =
            still_buffer.and_then(|i| (!st.buffers[i].state.sent).then(|| handle_of(st.buffers[i].buffer)).flatten());
        let session = st.session;
        drop(st);
        let reply = if let Some(tag) = still_tag {
            let buffer = match free.first() {
                Some(&b) => RequestBuffer::Ours { id: b as i64 + 1, handle: handles[0].as_ref() },
                None => RequestBuffer::HalAsks,
            };
            let still = match still_buffer {
                Some(i) => RequestBuffer::Ours { id: i as i64 + 1, handle: still_handle.as_ref() },
                None => RequestBuffer::HalAsks,
            };
            if verbose() != 0 {
                cam_log!("hal: still {tag} with request {first}");
            }
            call(session, SESSION_PROCESS_REQUEST, "processCaptureRequest", |p| {
                write_still_request(p, first, &settings, buffer, still)
            })
        } else {
            send_requests(session, first, batch, &settings, &free, &handles)
        };
        st = stream();
        if let Some(i) = still_buffer {
            st.buffers[i].state.sent = true;
            if reply.is_none() {
                st.buffers[i].state.held = false;
            }
        }
        if reply.is_none() && still_tag.is_some() {
            st.stills.unsent(first);
        }
        for &b in &free {
            st.buffers[b].state.sent = true;
        }
        if reply.is_none() {
            st.inflight = st.inflight.saturating_sub(batch);
            for &b in &free {
                st.buffers[b].state.held = false;
            }
            st.submitting = false;
            stream_error(st, libc::EIO);
            return;
        }
    }
}

/// Whether the next still has a buffer: a free one of ours, or (the HAL's own buffer management) fewer stills in flight
/// than the still stream's buffers.
fn still_buffer_free(st: &Stream) -> bool {
    let ours = st.buffers.iter().filter(|b| b.state.stream == STILL_STREAM);
    if st.hal_buffers {
        return st.stills.inflight() < ours.count().max(1);
    }
    ours.clone().any(|b| !b.state.held)
}

/// processCaptureRequest of `batch` requests of the stream from `first` (the settings with the first).
fn send_requests(
    session: *mut AIBinder,
    first: u32,
    batch: usize,
    settings: &[u8],
    free: &[usize],
    handles: &[Option<NativeHandle>],
) -> Option<Reply> {
    {
        let requests: Vec<(u32, &[u8], RequestBuffer<'_>)> = (0..batch)
            .map(|i| {
                let buffer = match free.get(i) {
                    Some(&b) => RequestBuffer::Ours { id: b as i64 + 1, handle: handles[i].as_ref() },
                    None => RequestBuffer::HalAsks,
                };
                // the settings with the batch's first request: the others repeat them
                (first + i as u32, if i == 0 { settings } else { &[][..] }, buffer)
            })
            .collect();
        call(session, SESSION_PROCESS_REQUEST, "processCaptureRequest", |p| write_requests(p, &requests))
    }
}

// ---- the back end ------------------------------------------------------------------------------------------------
type CheckService = extern "C" fn(*const c_char) -> *mut AIBinder;
type MarkVintf = extern "C" fn(*mut AIBinder);
type AddService = extern "C" fn(*mut AIBinder, *const c_char) -> i32;

type IsDeclared = extern "C" fn(*const c_char) -> bool;
type WaitForService = extern "C" fn(*const c_char) -> *mut AIBinder;

use crate::provider::PROVIDER_WAIT;

/// A provider the device declares (VINTF, `AServiceManager_isDeclared`, API 31) but that is not registered at the
/// helper's start: waited for, at most `limit`, on a thread of its own (`AServiceManager_waitForService` has no time
/// limit; a provider stopped for good leaves that thread waiting, and the binder it finds later is let go). zm129:
/// xnuhost ended the camera provider for its swap (host-provider-swap-max) 3.5 s before the helper started; init had
/// not started it again, so the helper took `external/0` with 0 cameras and the guest had no camera all session. None:
/// not declared, no such platform calls (API 30), or not there in time; the line says which.
fn wait_declared(name: &CStr, limit: Duration) -> Option<*mut AIBinder> {
    let declared = crate::android::platform_symbol(c"AServiceManager_isDeclared");
    let wait = crate::android::platform_symbol(c"AServiceManager_waitForService");
    let (Some(declared), Some(wait)) = (declared, wait) else { return None };
    // SAFETY: the platform functions by their C signatures (libbinder_ndk, API 31).
    let (declared, wait): (IsDeclared, WaitForService) = unsafe {
        (
            std::mem::transmute::<*mut c_void, IsDeclared>(declared),
            std::mem::transmute::<*mut c_void, WaitForService>(wait),
        )
    };
    let svc = name.to_string_lossy().into_owned();
    if !declared(name.as_ptr()) {
        return None;
    }
    let started = std::time::Instant::now();
    let (tx, rx) = std::sync::mpsc::channel::<usize>();
    let owned = name.to_owned();
    let spawned = std::thread::Builder::new().name("cam-provider-wait".into()).spawn(move || {
        let found = wait(owned.as_ptr());
        if !found.is_null() && tx.send(found as usize).is_err() {
            // SAFETY: the reference waitForService gave; nobody takes it any more.
            unsafe { AIBinder_decStrong(found) };
        }
    });
    if spawned.is_err() {
        return None;
    }
    match rx.recv_timeout(limit) {
        Ok(found) => {
            cam_log!(
                "hal: {svc} was not registered at the start (restarting?): there after {} ms",
                started.elapsed().as_millis()
            );
            Some(found as *mut AIBinder)
        }
        Err(_) => {
            cam_log!("hal: {svc} is declared but not registered in {} s: the next provider", limit.as_secs());
            None
        }
    }
}

/// The framework's sensor service, as the camera HAL asks for it (2026-12-09, S25 Ultra SM-S938B: Samsung's provider
/// configures the streams, then one of its threads waits for this service and no frame comes; `Waited one second for
/// android.frameworks.sensorservice.ISensorManager/default` once a second in logcat). It lives in system_server, which
/// a session stops.
const SENSOR_MANAGER: &str = "android.frameworks.sensorservice.ISensorManager";
/// ISensorManager.RESULT_NOT_EXIST: the answer of the stand-in to every call (no sensor, no queue, no channel).
const SENSOR_RESULT_NOT_EXIST: i32 = 1;
/// AIDL's getInterfaceVersion and getInterfaceHash, which the stand-in answers like a generated stub.
const GET_INTERFACE_VERSION: u32 = 0x00ff_fffe;
const GET_INTERFACE_HASH: u32 = 0x00ff_ffff;
static SENSOR_STAND_IN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

extern "C" fn sensor_manager_transact(_: *mut AIBinder, code: u32, _: *const AParcel, out: *mut AParcel) -> i32 {
    // SAFETY: the reply parcel the binder library gave this call; each status is made and deleted here.
    unsafe {
        if code == GET_INTERFACE_VERSION || code == GET_INTERFACE_HASH {
            let ok = AStatus_newOk();
            AParcel_writeStatusHeader(out, ok);
            AStatus_delete(ok);
            return if code == GET_INTERFACE_VERSION {
                AParcel_writeInt32(out, 1)
            } else {
                AParcel_writeString(out, c"notfrozen".as_ptr(), 9)
            };
        }
        let status = AStatus_fromServiceSpecificError(SENSOR_RESULT_NOT_EXIST);
        let rc = AParcel_writeStatusHeader(out, status);
        AStatus_delete(status);
        rc
    }
}

/// With system_server stopped (a session) nothing serves `ISensorManager/default`: a stand-in that has no sensors is
/// registered for this process's life, so the camera HAL's wait for it ends and it streams without sensor input. Its
/// binder dies with the helper, so at the return One UI's own sensorservice registers the name again. Never with
/// system_server running (the service is there: nothing is done). One lasting line says which.
fn stand_in_sensor_manager(check: CheckService, vintf: MarkVintf) {
    if SENSOR_STAND_IN.load(std::sync::atomic::Ordering::Relaxed) != 0 {
        return;
    }
    let name = CString::new(format!("{SENSOR_MANAGER}/default")).unwrap();
    let found = check(name.as_ptr());
    if !found.is_null() {
        // SAFETY: the reference checkService gave us.
        unsafe { AIBinder_decStrong(found) };
        return;
    }
    stop_cameraserver_for_session();
    let Some(add) = crate::android::platform_symbol(c"AServiceManager_addService") else {
        cam_log!("hal: no {SENSOR_MANAGER}/default and no AServiceManager_addService: the HAL may wait for it");
        return;
    };
    // SAFETY: the platform function by its C signature; the class and the binder live for the process's life.
    let status = unsafe {
        let add: AddService = std::mem::transmute(add);
        let descriptor = CString::new(SENSOR_MANAGER).unwrap();
        let class = AIBinder_Class_define(descriptor.as_ptr(), class_create, class_destroy, sensor_manager_transact);
        let binder = if class.is_null() { null_mut() } else { AIBinder_new(class, null_mut()) };
        if binder.is_null() {
            cam_log!("hal: no {SENSOR_MANAGER}/default, and no stand-in could be made");
            return;
        }
        vintf(binder); // the HAL is a vendor process
        let status = add(binder, name.as_ptr());
        if status == STATUS_OK {
            SENSOR_STAND_IN.store(binder as usize, std::sync::atomic::Ordering::Relaxed);
        } else {
            AIBinder_decStrong(binder);
        }
        status
    };
    cam_log!(
        "hal: {SENSOR_MANAGER}/default is not running (system_server is stopped): a stand-in with no sensors {} (status {status})",
        if status == STATUS_OK { "is registered" } else { "was refused" }
    );
}

/// The provider-HAL back end: its binder objects (the set-up of `hal_init`) and the request thread.
#[derive(Default)]
pub struct HalBackend {
    ready: bool,
    device_class: usize,
    session_class: usize,
    provider: usize,
    callback: usize,
    devices: Vec<(String, usize)>,
    submitter: Option<JoinHandle<()>>,
    /// Camera id currently holding an AIDL torch lock (so Drop always turns it OFF cleanly).
    torch_device_id: Option<String>,
    /// Sysfs fallback path if used (so Drop always restores it to 0 cleanly).
    torch_sysfs: Option<String>,
    /// The zoom ratio x1000 the core asked for (0: none), for the next start; a running stream has it in its settings.
    zoom_milli: u32,
    /// When a zoom change was last said (one line a second at most: a pinch sends many).
    zoom_said: Option<std::time::Instant>,
    /// The next start's session: Some(batch) = constrained high-speed ([`Backend::set_high_speed`]).
    high_speed: Option<i32>,
    /// The next start's still stream ([`Backend::set_still`]).
    still: Option<(i32, i32)>,
    /// Failed starts in a row, and when the next may go to the HAL (zm131).
    backoff: StartBackoff,
}

impl HalBackend {
    fn init(&mut self) -> Result<(), i32> {
        if self.ready {
            return Ok(());
        }
        let check = crate::android::platform_symbol(c"AServiceManager_checkService");
        let vintf = crate::android::platform_symbol(c"AIBinder_markVintfStability");
        let handle = crate::android::platform_symbol(c"AHardwareBuffer_getNativeHandle");
        let (Some(check), Some(vintf), Some(handle), Ok(())) = (check, vintf, handle, crate::android::binder_threads())
        else {
            cam_log!(
                "hal: this Android's libbinder_ndk or libnativewindow lacks a platform symbol (service {}, vintf {}, handle {}, or the thread pool's)",
                i32::from(check.is_some()),
                i32::from(vintf.is_some()),
                i32::from(handle.is_some())
            );
            return Err(libc::ENOSYS);
        };
        let _ = BUFFER_HANDLE.set(handle as usize);
        // SAFETY: the platform functions by their C signatures; the classes live for the process's life.
        unsafe {
            let check: CheckService = std::mem::transmute(check);
            let vintf: MarkVintf = std::mem::transmute(vintf);
            let define = |name: &str, transact: OnTransact| {
                let name = CString::new(name).unwrap();
                AIBinder_Class_define(name.as_ptr(), class_create, class_destroy, transact)
            };
            let provider_class = define(PROVIDER, no_transact);
            let device_class = define(DEVICE, no_transact);
            let session_class = define(SESSION, no_transact);
            let callback_class = define(CALLBACK, callback_transact);
            if provider_class.is_null() || device_class.is_null() || session_class.is_null() || callback_class.is_null()
            {
                return Err(libc::ENOMEM);
            }
            // binder_threads() above: the HAL's calls into the callback arrive on those threads.
            // Discover AIDL ICameraProvider instances (ONEIOS_CAMERA_PROVIDER override, VINTF manifests, then
            // standard Treble fallbacks starting with internal/0 so Samsung/Qualcomm takes the exact same first hit).
            let env_override = std::env::var("ONEIOS_CAMERA_PROVIDER").ok();
            let candidates = super::discover_provider_instances("", env_override.as_deref());
            let mut chosen: Option<(*mut AIBinder, String)> = None;
            for svc in &candidates {
                let Ok(name) = CString::new(svc.as_str()) else { continue };
                let mut candidate = check(name.as_ptr());
                if candidate.is_null() && svc.ends_with("/internal/0") {
                    candidate = wait_declared(&name, PROVIDER_WAIT).unwrap_or(std::ptr::null_mut());
                }
                if candidate.is_null() {
                    continue;
                }
                if !AIBinder_associateClass(candidate, provider_class) {
                    cam_log!("hal: {svc} is not an {PROVIDER}");
                    AIBinder_decStrong(candidate);
                    continue;
                }
                chosen = Some((candidate, svc.clone()));
                break;
            }
            let Some((provider, chosen_name)) = chosen else {
                cam_log!("hal: no service {PROVIDER}/internal/0 (tried: {})", candidates.join(", "));
                return Err(libc::ENOENT);
            };
            if chosen_name != format!("{PROVIDER}/internal/0") {
                cam_log!("hal: using camera provider {chosen_name}");
            }
            let callback = AIBinder_new(callback_class, null_mut());
            if callback.is_null() {
                return Err(libc::ENOMEM);
            }
            vintf(callback); // a vendor process may call it only with this
            stand_in_sensor_manager(check, vintf);
            (self.device_class, self.session_class) = (device_class as usize, session_class as usize);
            (self.provider, self.callback) = (provider as usize, callback as usize);
        }
        self.ready = true;
        Ok(())
    }

    fn teardown(&mut self) {
        let session = std::mem::replace(&mut stream().session, null_mut());
        if !session.is_null() {
            drop(call(session, SESSION_FLUSH, "flush", |_| {}));
            drop(call(session, SESSION_CLOSE, "close", |_| {})); // returns when the HAL holds nothing of ours
                                                                 // SAFETY: our reference to the session, given back once.
            unsafe { AIBinder_decStrong(session) };
        }
        let mut st = stream();
        while st.copying > 0 {
            st = WAKE.wait(st).unwrap_or_else(PoisonError::into_inner);
        }
        st.arrived = None;
        for b in st.buffers.drain(..) {
            // SAFETY: our buffer, released once.
            unsafe { AHardwareBuffer_release(b.buffer) };
        }
        st.inflight = 0;
        st.settings = Vec::new();
        st.base_settings = Vec::new();
        st.active_id.clear();
        st.physical.clear();
        st.zoom_at = None;
        st.torch_level = 0;
        (st.zoom_override, st.override_sent, st.zoom_ramp) = (false, false, None);
        st.switch_watch = SwitchWatch::new();
        st.zoom = None;
        (st.zoom_asked, st.lens_guard, st.guard_said) = (None, LensGuard::new(), false);
        (st.samsung, st.transition) = (None, None);
        st.exposure = ExposurePlan::new();
        st.still = None;
        st.stills = StillPlan::new();
    }

    /// The steps of a start up to the request thread (`hal_start` before its `failed:` label): the failed step.
    fn open(&mut self, camera: &CamInfo, device: *mut AIBinder, fps: [i32; 2]) -> Result<(), &'static str> {
        let callback = self.callback as *mut AIBinder;
        let reply = call(device, DEVICE_OPEN, "open", |p| p.write_binder(callback)).ok_or("")?;
        let session = AParcelRef(reply.0 .0).read_binder().ok_or("open")?;
        stream().session = session;
        drop(reply);
        // SAFETY: a live binder and our class.
        if !unsafe { AIBinder_associateClass(session, self.session_class as *const AIBinderClass) } {
            return Err("open");
        }
        // cameraserver takes both metadata queues before anything else; a HAL may expect them made. They are not
        // used: settings go in the request, and a result's metadata is not needed.
        drop(call(session, SESSION_REQUEST_QUEUE, "getCaptureRequestMetadataQueue", |_| {}));
        drop(call(session, SESSION_RESULT_QUEUE, "getCaptureResultMetadataQueue", |_| {}));

        let step = "constructDefaultRequestSettings";
        // A high-speed session records (cameraserver's createHighSpeedRequestList takes the RECORD template).
        let template = if self.high_speed.is_some() { 3 } else { 1 }; // RECORD, PREVIEW
        let reply = call(session, SESSION_DEFAULT_SETTINGS, step, |p| p.write_i32(template)).ok_or(step)?;
        let mut settings = get_metadata(&mut AParcelRef(reply.0 .0)).filter(|s| s.len() >= 48).ok_or(step)?;
        drop(reply);
        if set_i32(&mut settings, CAM_TAG_AE_TARGET_FPS_RANGE, &fps).is_err() {
            cam_log!("hal: the preview template has no frame rate range: the camera's own rate is used");
        }
        // The template's own values of the lens switch's vendor sections, then camera-vendor-set='s (2026-12-11, an A/B
        // switch for a transition or multi-camera setting of the HAL's own; none by default).
        if let Some(line) = LENS_SECTIONS.get().and_then(|s| template_vendor_line(&settings, s)) {
            cam_log!("hal: camera {}: the template's lens-switch vendor settings: {line}", camera.id);
        }
        let sets = vendor_sets();
        let put = sets.as_ref().map_or((0, 0), |s| put_vendor_sets(&mut settings, s));
        cam_log!("hal: camera {}: vendor settings: {}", camera.id, vendor_sets_text(sets, put));
        // A zoom change overtakes the requests in flight (2026-12-11) where the camera offers it: OFF in the stream's
        // settings, ZOOM in a zoom change's request.
        let zoom_override = camera.zoom_override
            && zoom_override_on()
            && self.high_speed.is_none()
            && put_zoom_override(&mut settings, false);
        cam_log!(
            "hal: camera {}: a zoom change {}; zoom ramp {}",
            camera.id,
            if zoom_override {
                "overtakes the requests in flight (CONTROL_SETTINGS_OVERRIDE ZOOM; ONEIOS_CAMERA_ZOOM_OVERRIDE=0: not)"
            } else if !camera.zoom_override {
                "waits behind the requests in flight (the camera offers no CONTROL_SETTINGS_OVERRIDE ZOOM)"
            } else {
                "waits behind the requests in flight (ONEIOS_CAMERA_ZOOM_OVERRIDE=0, or high speed)"
            },
            match zoom_ramp_steps() {
                0 => "off (camera-zoom-ramp=N: a jump of 1.5x or more in N requests)".to_owned(),
                n => format!("{n} requests for a jump of 1.5x or more (camera-zoom-ramp=)"),
            }
        );
        // Samsung's lens switch (2026-12-11, camera-zoom-style=samsung|samsung-client): the zoom as Samsung's Camera app
        // gives it to this HAL, a lens jump with its target ahead of a ramp, and with samsung-client its session values.
        let style = zoom_style();
        let samsung = match (style, SAMSUNG_TAGS.get()) {
            (ZoomStyle::Android, _) => None,
            _ if self.high_speed.is_some() => {
                cam_log!("hal: camera {}: zoom style {}: not for a high-speed session", camera.id, style.name());
                None
            }
            _ if !camera.parent.is_empty() || !camera.logical => {
                cam_log!("hal: camera {}: zoom style {}: not a logical camera", camera.id, style.name());
                None
            }
            (_, Some(Ok(seen))) => {
                cam_log!("hal: camera {}: zoom style {}: the provider's tags: {seen}", camera.id, style.name());
                Some(SamsungZoom { active: camera.active_array })
            }
            (_, Some(Err(e))) => {
                cam_log!("hal: camera {}: zoom style {}: {e}: CONTROL_ZOOM_RATIO", camera.id, style.name());
                None
            }
            (_, None) => {
                cam_log!("hal: camera {}: zoom style {}: no vendor tags read", camera.id, style.name());
                None
            }
        };
        let session_values =
            samsung.is_some() && style == ZoomStyle::SamsungClient && put_samsung_session(&mut settings);
        if samsung.is_some() {
            let a = camera.active_array;
            cam_log!(
                "hal: camera {}: zoom style {}: samsung.android.scaler.zoomRatio with CONTROL_ZOOM_RATIO of at least 1 \
                 and the crop region {}x{} at {},{}; a lens jump: its target and transientAction 1, {}, held \
                 {SAMSUNG_TRANSITION_HOLD_MS} ms; session values {}",
                camera.id,
                style.name(),
                a[2],
                a[3],
                a[0],
                a[1],
                match zoom_ramp_steps() {
                    0 => "a zoom out at once, a zoom in as a ramp 4 requests shorter than the plug-in's ease of what is \
                          shown (camera-zoom-ramp=N: a ramp of N requests)"
                        .to_owned(),
                    n => format!("a ramp of {n} requests (camera-zoom-ramp=)"),
                },
                if session_values {
                    "shootingMode 1 cameraClient 0 (samsung-client)"
                } else if style == ZoomStyle::SamsungClient {
                    "not put (the template took no entry)"
                } else {
                    "none (camera-zoom-style=samsung-client: shootingMode 1 cameraClient 0)"
                }
            );
        }
        {
            let mut st = stream();
            (st.zoom_override, st.override_sent, st.zoom_ramp) = (zoom_override, false, None);
            (st.samsung, st.transition) = (samsung, None);
            let torch = (st.torch_level > 0).then_some(st.torch_level);
            let (with, done) = request_settings_with(&settings, torch, st.zoom, lens_zoom(&st.samsung, &None));
            if let (Some(z), false) = (st.zoom, done.zoom) {
                cam_log!("hal: camera {}: the zoom ratio {z:.2} could not be put in the settings", camera.id);
            }
            st.base_settings = settings;
            st.settings = with;
        }

        let step = "configureStreams";
        let (width, height) = {
            let st = stream();
            (st.width as i32, st.height as i32)
        };
        let physical_id = if !camera.parent.is_empty() { camera.id.as_str() } else { "" };
        // A high-speed session's parameters: the request settings, which hold the AE target fps range the HAL picks the
        // sensor mode by.
        let params = self.high_speed.map(|_| stream().base_settings.clone());
        // Samsung's session values (camera-zoom-style=samsung-client): the request settings, which hold them, as the session
        // parameters of an ordinary session.
        let session_params = session_values.then(|| stream().base_settings.clone());
        // The still stream (2026-12-10): a second output beside the stream, as Android's own camera configures its
        // still capture beside the preview. A HAL that refuses the pair gets the stream alone (said once a start).
        let still = stream().still_wanted.filter(|_| self.high_speed.is_none());
        let mut reply = None;
        if let Some((sw, sh)) = still {
            reply = call(session, SESSION_CONFIGURE_STREAMS, step, |p| {
                write_session_configuration_with(
                    p,
                    width,
                    height,
                    physical_id,
                    None,
                    Some((sw, sh)),
                    session_params.as_deref(),
                )
            });
            if reply.is_none() {
                cam_log!(
                    "hal: camera {}: configureStreams refused a still stream {sw}x{sh} beside {width}x{height}: the \
                     stream alone (photographs from the stream)",
                    camera.id
                );
            }
        }
        let with_still = reply.is_some();
        let reply = match reply {
            Some(r) => r,
            // A refusal of the stream itself (ILLEGAL_ARGUMENT / OPERATION_NOT_SUPPORTED) says so, so that the core
            // can try one smaller mode of the same lens (EOPNOTSUPP); a transport or busy error stays a failure.
            None => call_with_status(session, SESSION_CONFIGURE_STREAMS, step, |p| {
                write_session_configuration_with(
                    p,
                    width,
                    height,
                    physical_id,
                    params.as_deref(),
                    None,
                    session_params.as_deref(),
                )
            })
            .map_err(|failure| {
                if preview_configuration_refused(failure) {
                    "unsupported stream configuration"
                } else {
                    step
                }
            })?,
        };
        let streams = read_hal_streams(&mut AParcelRef(reply.0 .0)).unwrap_or_default();
        drop(reply);
        let Some(hal) = streams.iter().find(|(id, _)| *id == 0).map(|(_, s)| *s) else {
            cam_log!("hal: configureStreams: the answer could not be read");
            return Err(step);
        };
        let still_hal = if with_still {
            let s = streams.iter().find(|(id, _)| *id == STILL_STREAM).map(|(_, s)| *s);
            if s.is_none() {
                cam_log!("hal: configureStreams: no answer for the still stream: the stream alone");
            }
            s
        } else {
            None
        };
        let mut st = stream();
        st.hal_buffers = resolve_hal_buffers(hal.hal_buffers, camera.hal_buffers);
        let hal_inflight = (hal.max_buffers.max(1) as usize).min(MAX_BUFFERS - 1);
        st.max_inflight = inflight_for(hal_inflight, self.high_speed.is_some(), inflight_cap());
        cam_log!(
            "hal: camera {}: {} requests in flight at most (the HAL's {}{}): a zoom, torch or exposure change reaches the \
             HAL behind them",
            camera.id,
            st.max_inflight,
            hal.max_buffers,
            inflight_cap().map_or(String::new(), |c| format!("; camera-inflight={c}"))
        );
        // A batch is sent whole: the HAL must take that many in flight (else smaller batches).
        st.batch = self.high_speed.map_or(1, |b| b as usize).min(st.max_inflight).max(1);
        if let Some(b) = self.high_speed {
            cam_log!(
                "hal: constrained high-speed session {width}x{height} at {}-{} fps: batches of {} (asked {b}), {} in flight, \
                 stream format {:#x}",
                fps[0],
                fps[1],
                st.batch,
                st.max_inflight,
                hal.format
            );
        }
        let count = st.max_inflight + 1;
        if verbose() != 0 {
            let format = if hal.format == 0 { "0".into() } else { format!("{:#x}", hal.format) };
            let producer = if hal.producer == 0 { "0".into() } else { format!("{:#x}", hal.producer) };
            cam_log!(
                "hal: stream format {format}, producer usage {producer}, at most {} buffers, HAL buffer management {}",
                hal.max_buffers,
                i32::from(st.hal_buffers)
            );
        }
        let desc = HardwareBufferDesc {
            width: width as u32,
            height: height as u32,
            layers: 1,
            format: if self.high_speed.is_some() && hal.format <= 0 {
                FORMAT_IMPLEMENTATION_DEFINED as u32
            } else {
                resolve_alloc_format(hal.format)
            },
            usage: hal.producer as u64 | hal.consumer as u64 | AHARDWAREBUFFER_USAGE_CPU_READ_OFTEN,
            stride: 0,
            rfu0: 0,
            rfu1: 0,
        };
        allocate_buffers(&mut st, desc, count, 0)?;
        st.still = None;
        if let (Some((sw, sh)), Some(s)) = (still, still_hal) {
            let desc = HardwareBufferDesc {
                width: sw as u32,
                height: sh as u32,
                layers: 1,
                format: resolve_alloc_format(s.format),
                usage: s.producer as u64 | s.consumer as u64 | AHARDWAREBUFFER_USAGE_CPU_READ_OFTEN,
                stride: 0,
                rfu0: 0,
                rfu1: 0,
            };
            // two at most: a photograph asks its stills one after the other
            let n = (s.max_buffers.max(1) as usize).min(STILL_BUFFERS);
            if allocate_buffers(&mut st, desc, n, STILL_STREAM).is_ok() {
                st.still = Some((sw as usize, sh as usize));
                cam_log!(
                    "hal: still stream {sw}x{sh} beside the preview {width}x{height} ({n} buffers, format {:#x}, the HAL's \
                     at most {}); stills at 0 EV {}",
                    s.format,
                    s.max_buffers,
                    if st.stills.manual_ev0 {
                        "manual at the AE's values (ONEIOS_CAMERA_STILL_EV0=ae: under the AE)"
                    } else {
                        "under the AE (ONEIOS_CAMERA_STILL_EV0=ae)"
                    }
                );
            } else {
                // the stream's own buffers stay; requests never name the still stream
                st.buffers.retain(|b| {
                    if b.state.stream == STILL_STREAM {
                        // SAFETY: our buffer, released once.
                        unsafe { AHardwareBuffer_release(b.buffer) };
                        false
                    } else {
                        true
                    }
                });
                cam_log!(
                    "hal: the still stream {sw}x{sh}'s buffers could not be allocated: photographs from the stream"
                );
            }
        }
        Ok(())
    }
}

/// The still stream's buffers at most (2026-12-10).
const STILL_BUFFERS: usize = 2;

/// `count` buffers of `desc` for `stream` (0, or [`STILL_STREAM`]), with the fallbacks to YCbCr_420_888 and to camera
/// output usage when the first allocation is refused.
fn allocate_buffers(
    st: &mut Stream,
    mut desc: HardwareBufferDesc,
    count: usize,
    stream: i32,
) -> Result<(), &'static str> {
    let (width, height) = (desc.width, desc.height);
    {
        for i in 0..count {
            let mut buffer = null_mut();
            // SAFETY: a buffer description; the buffer is released at the teardown.
            let mut rc = unsafe { AHardwareBuffer_allocate(&desc, &mut buffer) };
            // Some vendor HALs (e.g. QTI/Samsung) report a private overrideFormat or vendor usage bit that
            // AHardwareBuffer_allocate refuses; fall back cleanly to standard YCbCr_420_888 / CAMERA_OUTPUT.
            if (rc != 0 || buffer.is_null()) && i == 0 && desc.format != FORMAT_YCBCR_420_888 as u32 {
                cam_log!(
                    "hal: AHardwareBuffer_allocate({width}x{height} fmt={:#x} usage={:#x}) returned {rc}; retrying with YCbCr_420_888",
                    desc.format,
                    desc.usage
                );
                desc.format = FORMAT_YCBCR_420_888 as u32;
                buffer = null_mut();
                // SAFETY: as above.
                rc = unsafe { AHardwareBuffer_allocate(&desc, &mut buffer) };
            }
            if (rc != 0 || buffer.is_null()) && i == 0 {
                let fallback_usage = USAGE_CAMERA_OUTPUT | AHARDWAREBUFFER_USAGE_CPU_READ_OFTEN;
                if desc.usage != fallback_usage {
                    cam_log!(
                        "hal: AHardwareBuffer_allocate({width}x{height} fmt={:#x} usage={:#x}) returned {rc}; retrying with usage={:#x}",
                        desc.format,
                        desc.usage,
                        fallback_usage
                    );
                    desc.usage = fallback_usage;
                    buffer = null_mut();
                    // SAFETY: as above.
                    rc = unsafe { AHardwareBuffer_allocate(&desc, &mut buffer) };
                }
            }
            if rc != 0 || buffer.is_null() {
                cam_log!(
                    "hal: AHardwareBuffer_allocate({width}x{height} fmt={:#x} usage={:#x}) failed: {rc}",
                    desc.format,
                    desc.usage
                );
                return Err("AHardwareBuffer_allocate");
            }
            st.buffers.push(Buffer { buffer, state: BufferState { stream, ..BufferState::default() } });
            if handle_of(buffer).is_none() {
                return Err("AHardwareBuffer_allocate");
            }
        }
        Ok(())
    }
}

impl Backend for HalBackend {
    fn name(&self) -> &'static str {
        "hal"
    }

    fn list(&mut self, max: usize) -> Result<Vec<CamInfo>, i32> {
        self.init()?;
        let reply =
            call(self.provider as *mut AIBinder, PROVIDER_GET_ID_LIST, "getCameraIdList", |_| {}).ok_or(libc::EIO)?;
        let mut names = Names::default();
        // SAFETY: the reply parcel; the allocators fill `names`.
        let status = unsafe {
            AParcel_readStringArray(reply.0 .0, (&mut names as *mut Names).cast(), names_allocator, name_allocator)
        };
        drop(reply);
        if status != STATUS_OK {
            cam_log!("hal: getCameraIdList: the list could not be read ({status})");
            return Err(libc::EIO);
        }
        // The provider's vendor tags, once a helper (2026-12-11, a lasting tool): the names that may steer the logical
        // camera's lens switch (`ONEIOS_CAMERA_VENDOR_TAGS=all`: every one), where a setting of the HAL's own that keeps
        // a lens ready is to be looked for.
        static VENDOR_TAGS_SAID: std::sync::Once = std::sync::Once::new();
        VENDOR_TAGS_SAID.call_once(|| {
            let all = std::env::var("ONEIOS_CAMERA_VENDOR_TAGS").is_ok_and(|v| v.trim() == "all");
            match call(self.provider as *mut AIBinder, PROVIDER_GET_VENDOR_TAGS, "getVendorTags", |_| {}) {
                Some(reply) => {
                    let tags = read_vendor_tags(&mut AParcelRef(reply.0 .0));
                    drop(reply);
                    let _ = LENS_SECTIONS.set(lens_sections(&tags));
                    let _ = SAMSUNG_TAGS.set(samsung_lens_tags(&tags));
                    for line in vendor_tag_lines(&tags, all, 8) {
                        cam_log!("{line}");
                    }
                }
                None => cam_log!("hal: getVendorTags: no answer"),
            }
        });
        for (_, d) in self.devices.drain(..) {
            // SAFETY: our references to the devices of the last list.
            unsafe { AIBinder_decStrong(d as *mut AIBinder) };
        }
        let mut out = Vec::new();
        let mut logical_parents: Vec<(String, *mut AIBinder, Vec<String>)> = Vec::new();
        let limit = max.min(CAM_MAX_LIST);
        for name in names.names.iter().take(names.count) {
            if out.len() >= limit {
                break;
            }
            let name = xh_core::text::nul_text(name);
            let id = camera_id(&name).to_owned();
            let Some(reply) =
                call(self.provider as *mut AIBinder, PROVIDER_GET_DEVICE, "getCameraDeviceInterface", |p| {
                    p.write_string(&name)
                })
            else {
                continue;
            };
            let device = AParcelRef(reply.0 .0).read_binder();
            drop(reply);
            let Some(device) = device else { continue };
            // SAFETY: a live binder and our class.
            if !unsafe { AIBinder_associateClass(device, self.device_class as *const AIBinderClass) } {
                // SAFETY: our reference, given back.
                unsafe { AIBinder_decStrong(device) };
                continue;
            }
            let meta = call(device, DEVICE_GET_CHARACTERISTICS, "getCameraCharacteristics", |_| {})
                .and_then(|reply| get_metadata(&mut AParcelRef(reply.0 .0)));
            let Some(meta) = meta else {
                // SAFETY: as above.
                unsafe { AIBinder_decStrong(device) };
                continue;
            };
            let mut c = CamInfo::named(&id, "");
            c.read(&meta[..]);
            if c.logical {
                let phys = CamInfo::physical_ids(&meta[..]);
                if !phys.is_empty() {
                    logical_parents.push((c.id.clone(), device, phys));
                }
            }
            out.push(c);
            self.devices.push((crate::util::truncate(&id, 31).to_owned(), device as usize));
        }
        // Discover physical sub-cameras hidden behind logical multi-cameras (e.g. telephotos or wide/ultrawide
        // lenses exposed only via their logical parent's getPhysicalCameraCharacteristics).
        for (parent, device, phys_ids) in logical_parents {
            if verbose() != 0 {
                cam_log!("hal: logical camera {parent} has {} physical cameras", phys_ids.len());
            }
            for phys_id in phys_ids {
                if out.len() >= limit {
                    break;
                }
                if out.iter().any(|c| c.id == phys_id) {
                    continue;
                }
                let meta = call(device, DEVICE_GET_PHYSICAL_CHARACTERISTICS, "getPhysicalCameraCharacteristics", |p| {
                    p.write_string(&phys_id)
                })
                .and_then(|reply| get_metadata(&mut AParcelRef(reply.0 .0)));
                let Some(meta) = meta else { continue };
                let mut c = CamInfo::named(&phys_id, &parent);
                c.read(&meta[..]);
                out.push(c);
            }
        }
        Ok(out)
    }

    fn start(
        &mut self,
        camera: &CamInfo,
        width: i32,
        height: i32,
        fps_lo: i32,
        fps_hi: i32,
        sink: Arc<dyn FrameSink>,
    ) -> Result<(), i32> {
        // A start soon after failed ones waits its turn (zm131: the guest asked again every 100 ms all session).
        if let Err(left) = self.backoff.check(std::time::Instant::now()) {
            std::thread::sleep(left);
        }
        let start = || -> Result<(), i32> {
            self.init()?;
            let open_id = if !camera.parent.is_empty() { camera.parent.as_str() } else { camera.id.as_str() };
            let device =
                self.devices.iter().find(|(id, _)| id == open_id).map(|d| d.1 as *mut AIBinder).ok_or(libc::ENODEV)?;
            {
                let mut st = stream();
                (st.width, st.height, st.next_frame) = (width as usize, height as usize, 0);
                st.active_id = open_id.to_owned();
                st.zoom = zoom_ratio(self.zoom_milli, camera.zoom_range);
                (st.zoom_asked, st.lens_guard, st.guard_said) =
                    (Some((self.zoom_milli, camera.zoom_range)), LensGuard::new(), false);
                // once a helper: whether the lens guard is armed, and with what (zm142 had no line to tell)
                static GUARD_SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
                if !GUARD_SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
                    let setting = std::env::var("ONEIOS_CAMERA_LENS_GUARD").ok();
                    cam_log!("{}", guard_armed_line(guard_lenses(), setting.as_deref()));
                }
                if let Some(z) = st.zoom {
                    let (lo, hi) = camera.zoom_range;
                    cam_log!("hal: camera {open_id} zoom {z:.2} at the open (range {lo:.2}-{hi:.2})");
                } else if self.zoom_milli != 0 {
                    cam_log!("hal: camera {open_id} has no zoom ratio range: zoom {}/1000 not set", self.zoom_milli);
                }
                st.lock_err_logged = false;
                st.sink = Some(sink);
                st.exposure = ExposurePlan::new();
                (st.still_wanted, st.still, st.stills) = (self.still, None, StillPlan::for_session());
                st.results_said = 0;
                (st.metas, st.sensitivity_max) = (ResultMetas::new(), camera.sensitivity_max);
                st.active_width = camera.active_array[2];
                st.stamps = [(u32::MAX, u64::MAX); 64];
            }
            let failed = match self.open(camera, device, [fps_lo, fps_hi]) {
                Err("") => {
                    stream().sink = None;
                    return Err(libc::EBUSY); // open refused: in use, or the HAL said no
                }
                Err(step) => step,
                Ok(()) => {
                    {
                        let mut st = stream();
                        (st.running, st.submitting) = (true, true);
                    }
                    match std::thread::Builder::new().name("camera-hal".into()).spawn(submit) {
                        Ok(t) => {
                            self.submitter = Some(t);
                            return Ok(());
                        }
                        Err(_) => {
                            let mut st = stream();
                            (st.running, st.submitting) = (false, false);
                            "the request thread"
                        }
                    }
                }
            };
            cam_log!("hal: camera {}: {failed} failed", camera.id);
            stream().sink = None;
            self.teardown();
            // A refused stream configuration: EOPNOTSUPP, so that the core tries one smaller mode of the same lens.
            Err(if failed == "unsupported stream configuration" { libc::EOPNOTSUPP } else { libc::EIO })
        };
        let result = start();
        match result {
            Ok(()) => self.backoff.succeeded(),
            // The HAL answered (a refused mode, not a hung or busy service): the core's retry at one smaller mode of
            // the same lens goes at once, without the backoff's wait.
            Err(libc::EOPNOTSUPP) => {}
            Err(e) => {
                let wait = self.backoff.failed(std::time::Instant::now());
                cam_log!(
                    "hal: camera {}: the start failed ({}; {} in a row): the next start goes to the HAL {} ms after this",
                    camera.id,
                    crate::util::strerror(e),
                    self.backoff.failures,
                    wait.as_millis()
                );
            }
        }
        result
    }

    fn stop(&mut self) {
        let was = {
            let mut st = stream();
            let was = st.running;
            (st.running, st.submitting) = (false, false); // from here no frame is handed on
            WAKE.notify_all();
            was
        };
        if !was {
            return;
        }
        if let Some(t) = self.submitter.take() {
            let _ = t.join();
        }
        stream().sink = None;
        self.teardown();
        let flushed = std::mem::take(&mut stream().flushed);
        if flushed != 0 {
            cam_log!(
                "hal: {flushed} error messages for the requests in flight at the stop, as the close's flush answers them \
                 (ERROR_REQUEST/RESULT/BUFFER): not a fault"
            );
        }
    }

    fn set_torch(&mut self, camera: &CamInfo, level_milli: u32) -> Result<(), i32> {
        self.init()?;
        let level = level_milli.min(1000);
        let torch_id = if !camera.parent.is_empty() { camera.parent.as_str() } else { camera.id.as_str() };
        // Capture metadata cannot turn off a separate sysfs path we used as a fallback.
        let had_sysfs = self.torch_sysfs.is_some();
        let tracked_off = if level == 0 {
            clear_tracked_torch_at("", &mut self.torch_sysfs).map_err(|e| e.raw_os_error().unwrap_or(libc::EIO))
        } else {
            Ok(())
        };
        // If this camera (or its parent logical camera) is currently streaming, patch CAM_TAG_FLASH_MODE in the
        // capture request settings (ICameraDevice::setTorchMode returns CAMERA_IN_USE while a capture session is open).
        {
            let mut st = stream();
            if st.running && st.active_id == torch_id {
                st.torch_level = level;
                if !st.base_settings.is_empty() {
                    let lens = lens_zoom(&st.samsung, &st.transition);
                    let (patched, done) = request_settings_with(&st.base_settings, Some(level), st.zoom, lens);
                    if done.flash {
                        st.settings = patched;
                        WAKE.notify_all();
                        cam_log!("hal: camera {torch_id} torch {level}/1000 via capture request");
                        return tracked_off;
                    }
                }
            }
        }
        let device = self.devices.iter().find(|(id, _)| id == torch_id).map(|d| d.1 as *mut AIBinder);
        if level == 0 {
            let aidl_ok = device.is_some_and(|dev| {
                call(dev, DEVICE_SET_TORCH_MODE, "setTorchMode(off)", |p| write_torch_mode(p, false)).is_some()
            });
            if aidl_ok {
                self.torch_device_id = None;
            }
            // If HAL OFF failed, keep its device ID for another direct attempt at teardown.
            let sysfs_ok = (!aidl_ok || had_sysfs) && force_sysfs_torch_off(None);
            tracked_off?;
            if aidl_ok || (had_sysfs && self.torch_device_id.is_none()) || sysfs_ok {
                cam_log!(
                    "hal: camera {torch_id} torch off{}",
                    if !aidl_ok && sysfs_ok { " (sysfs failsafe)" } else { "" }
                );
                return Ok(());
            }
            return Err(libc::EIO);
        }
        let device = device.ok_or(libc::ENODEV)?;
        let strength = torch_strength_level(level, camera.flash_max_level);
        let aidl_ok = if camera.flash_max_level > 1 {
            call(device, DEVICE_TURN_ON_TORCH_STRENGTH, "turnOnTorchWithStrengthLevel", |p| {
                write_torch_strength(p, strength)
            })
            .is_some()
                || call(device, DEVICE_SET_TORCH_MODE, "setTorchMode(on)", |p| write_torch_mode(p, true)).is_some()
        } else {
            call(device, DEVICE_SET_TORCH_MODE, "setTorchMode(on)", |p| write_torch_mode(p, true)).is_some()
        };
        if aidl_ok {
            self.torch_device_id = Some(torch_id.to_owned());
            cam_log!(
                "hal: camera {torch_id} torch {level}/1000 (strength {strength}/{})",
                camera.flash_max_level.max(1)
            );
            return Ok(());
        }
        if let Some(path) = set_sysfs_torch(level, self.torch_sysfs.as_deref()) {
            cam_log!("hal: camera {torch_id} torch {level}/1000 via sysfs {path}");
            self.torch_sysfs = Some(path);
            return Ok(());
        }
        Err(libc::EIO)
    }

    fn set_high_speed(&mut self, batch: Option<i32>) -> bool {
        self.high_speed = batch.map(|b| b.clamp(1, MAX_BUFFERS as i32 / 2));
        true
    }

    fn set_still(&mut self, size: Option<(i32, i32)>) -> bool {
        self.still = size;
        true
    }

    fn still_size(&self) -> Option<(i32, i32)> {
        stream().still.map(|(w, h)| (w as i32, h as i32))
    }

    fn request_still(&mut self, camera: &CamInfo, bias_milli: i32, tag: u32) -> Result<(), i32> {
        let open_id = if !camera.parent.is_empty() { camera.parent.as_str() } else { camera.id.as_str() };
        let mut st = stream();
        if !st.running || st.active_id != open_id {
            return Err(libc::EAGAIN);
        }
        if st.still.is_none() || st.batch > 1 {
            return Err(libc::ENOTSUP);
        }
        if bias_milli != 0 && st.base_settings.is_empty() {
            return Err(libc::ENOTSUP);
        }
        st.stills.ask(bias_milli, tag);
        let next = st.next_frame;
        WAKE.notify_all();
        drop(st);
        cam_log!(
            "hal: camera {open_id} still {tag} at {:+.2} EV asked at request {next}",
            f64::from(bias_milli) / 1000.0
        );
        Ok(())
    }

    fn set_exposure(&mut self, camera: &CamInfo, bias_milli: i32, frames: u32) -> Result<(), i32> {
        let open_id = if !camera.parent.is_empty() { camera.parent.as_str() } else { camera.id.as_str() };
        let mut st = stream();
        if !st.running || st.active_id != open_id || st.base_settings.is_empty() {
            return Err(libc::EAGAIN);
        }
        if st.batch > 1 {
            return Err(libc::ENOTSUP); // a high-speed session's batches all have the same settings
        }
        let next = st.next_frame;
        st.exposure.ask(bias_milli, frames, next);
        drop(st);
        cam_log!(
            "hal: camera {open_id} exposure {:+.2} EV asked for {frames} frame(s) from request {next}",
            f64::from(bias_milli) / 1000.0
        );
        Ok(())
    }

    fn set_zoom(&mut self, camera: &CamInfo, ratio_milli: u32) -> Result<(), i32> {
        self.zoom_milli = ratio_milli; // the next start of this camera begins there (the core sets it before each)
        let open_id = if !camera.parent.is_empty() { camera.parent.as_str() } else { camera.id.as_str() };
        let (lo, hi) = camera.zoom_range;
        let mut st = stream();
        if !st.running || st.active_id != open_id || st.base_settings.is_empty() {
            return Ok(());
        }
        st.zoom_asked = Some((ratio_milli, camera.zoom_range));
        let Some((zoom, done)) = send_zoom(&mut st, ratio_milli, camera.zoom_range) else {
            return Ok(()); // no range (nothing to set), or already there: the same settings are not sent again
        };
        drop(st);
        // One line a second at most: a pinch sends a ratio a frame.
        let now = std::time::Instant::now();
        if self.zoom_said.is_none_or(|said| now.duration_since(said) >= Duration::from_secs(1)) {
            self.zoom_said = Some(now);
            let z = zoom.unwrap_or(1.0);
            if done {
                cam_log!("hal: camera {open_id} zoom {z:.2} (range {lo:.2}-{hi:.2})");
            } else {
                cam_log!("hal: camera {open_id} zoom {z:.2} not set: the settings are not camera_metadata");
            }
        }
        Ok(())
    }
}

/// The guest's ratio `ratio_milli` (0: forgotten, back to 1x) in the repeating request's settings while streaming,
/// at most the lens guard's cap ([`LensGuard::capped`]): CONTROL_ZOOM_RATIO (or Samsung's ratio and its jump) sent
/// with the next request (no restart: on a logical camera the HAL's own lens switching follows). None when there is
/// nothing to set (no range) or the HAL has that ratio already; else the ratio and whether the settings took it.
fn send_zoom(st: &mut Stream, ratio_milli: u32, range: (f32, f32)) -> Option<(Option<f32>, bool)> {
    let zoom = match zoom_ratio(ratio_milli, range) {
        None if ratio_milli == 0 && st.zoom.is_some() => zoom_ratio(1000, range),
        z => z,
    };
    let uncapped = zoom;
    let zoom = zoom.map(|z| st.lens_guard.capped(guard_lenses(), z));
    // a zoom the guard caps: its line once (until the zoom is under the cap again), and no Samsung jump target (zm142:
    // 4x asked, the HAL given 3.20x with its jump target and transientAction 1 started the 3x all the same)
    let capped = zoom < uncapped;
    if capped && !st.guard_said {
        st.guard_said = true;
        let asked = uncapped.unwrap_or(1.0);
        cam_log!("{}", guard_line(guard_lenses(), &st.lens_guard.state(guard_lenses()), asked));
    } else if !capped {
        st.guard_said = false;
    }
    if zoom.is_none() || zoom == st.zoom {
        return None;
    }
    let torch = (st.torch_level > 0).then_some(st.torch_level);
    // A lens button's jump as a ramp of requests (ONEIOS_CAMERA_ZOOM_RAMP=N; off by default in the Android style,
    // a zoom in eased in the Samsung style): `submit` makes each.
    // From the ratio the HAL was last given: a ramp cut in by this jump is not finished (zm127's 0.6x -> 6.09x
    // then 4.30x would otherwise climb from 6.09x).
    let from = st.zoom_ramp.map(|r| r.current()).or(st.zoom).unwrap_or(1.0);
    // Samsung's style: a zoom out at once, a zoom in as a ramp a little shorter than the plug-in's ease of what is
    // shown (its target lens starts at the first request; `samsung_ramp_steps`).
    let steps = match (st.samsung.is_some(), zoom_ramp_steps(), zoom) {
        (true, 0, Some(to)) => samsung_ramp_steps(from, to),
        (_, n, _) => n,
    };
    let ramp = zoom.and_then(|to| ZoomRamp::new(from, to, steps));
    // a lens button's jump is watched frame by frame (a pinch's small steps are not: one line a change)
    if let Some(to) = zoom.filter(|&to| samsung_jump(from, to).is_some()) {
        if let Some(line) = st.switch_watch.start(from, to, std::time::Instant::now()) {
            cam_log!("{line}");
        }
    }
    // Samsung's style: a jump's target goes with each of its requests (without a ramp the first one has the target
    // ratio itself) until SAMSUNG_TRANSITION_HOLD_MS after its last; any other change
    // ends it (its request has the target 0.0 and transientAction 0).
    if st.samsung.is_some() {
        let target = ramp.map(|r| r.target()).or_else(|| zoom.and_then(|to| samsung_jump(from, to)));
        st.transition = target.filter(|_| !capped).map(|target| Transition { target, until: None });
    }
    let (mut settings, done) =
        request_settings_with(&st.base_settings, torch, zoom, lens_zoom(&st.samsung, &st.transition));
    if done.zoom && st.zoom_override {
        put_zoom_override(&mut settings, true);
    }
    if done.zoom {
        st.zoom = zoom;
        st.zoom_ramp = ramp;
        st.settings = if ramp.is_some() { Vec::new() } else { settings };
        st.zoom_at = zoom.map(|z| (std::time::Instant::now(), z));
        WAKE.notify_all();
    }
    Some((zoom, done.zoom))
}

impl Drop for HalBackend {
    fn drop(&mut self) {
        let mut aidl_ok = true;
        if let Some(id) = self.torch_device_id.take() {
            aidl_ok =
                self.devices.iter().find(|(did, _)| *did == id).map(|d| d.1 as *mut AIBinder).is_some_and(|device| {
                    call(device, DEVICE_SET_TORCH_MODE, "setTorchMode(off on drop)", |p| write_torch_mode(p, false))
                        .is_some()
                });
        }
        let prev_sysfs = self.torch_sysfs.take();
        if !aidl_ok || prev_sysfs.is_some() {
            let _ = force_sysfs_torch_off(prev_sysfs.as_deref());
        }
    }
}

// SAFETY: the back end's binder objects are libbinder_ndk's, usable from any thread; it is used by one at a time.
unsafe impl Send for HalBackend {}

/// getCameraIdList's names: 32 of 96 bytes at most.
struct Names {
    names: [[u8; 96]; CAM_MAX_LIST],
    count: usize,
}

impl Default for Names {
    fn default() -> Names {
        Names { names: [[0; 96]; CAM_MAX_LIST], count: 0 }
    }
}

extern "C" fn names_allocator(ctx: *mut c_void, length: i32) -> bool {
    // SAFETY: ctx is the Names list() passed.
    let l = unsafe { &mut *ctx.cast::<Names>() };
    l.count = length.clamp(0, CAM_MAX_LIST as i32) as usize;
    length <= CAM_MAX_LIST as i32
}

extern "C" fn name_allocator(ctx: *mut c_void, index: usize, length: i32, out: *mut *mut c_char) -> bool {
    // SAFETY: ctx is the Names list() passed; out is the NDK's to fill.
    let l = unsafe { &mut *ctx.cast::<Names>() };
    if index >= CAM_MAX_LIST || length > 96 {
        return false;
    }
    if length < 0 {
        l.names[index][0] = 0;
        return true;
    }
    // SAFETY: as above.
    unsafe { *out = l.names[index].as_mut_ptr().cast() };
    true
}

/// Whether this helper stopped cameraserver for the session (it starts it again at its end).
static CAMERASERVER_STOPPED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// An Android property, or "" (`__system_property_get`).
fn property(name: &std::ffi::CStr) -> String {
    let mut value = [0 as libc::c_char; 92];
    // SAFETY: name is NUL-terminated and value holds PROP_VALUE_MAX (92) bytes, as __system_property_get requires.
    let n = unsafe { libc::__system_property_get(name.as_ptr(), value.as_mut_ptr()) };
    if n <= 0 {
        return String::new();
    }
    // SAFETY: __system_property_get NUL-terminates what it wrote.
    unsafe { std::ffi::CStr::from_ptr(value.as_ptr()) }.to_string_lossy().into_owned()
}

/// With system_server stopped (a session; seen by the missing ISensorManager), cameraserver stays and hangs: its
/// binder threads wait on system_server. Samsung's provider calls it back on a rear camera's open (the torch's status:
/// the rear cameras have a flash) and waited for ever, so the back camera never opened (S25 Ultra, cam10, 2026-12-10:
/// the provider's outgoing transaction to cameraserver, 95 s). The helper uses the provider, never cameraserver, so it
/// stops cameraserver for the session (`ctl.stop`) and starts it again at its end (`restore_cameraserver`); the
/// return's zygote restart list restarts it as well. One lasting line each.
fn stop_cameraserver_for_session() {
    if CAMERASERVER_STOPPED.load(std::sync::atomic::Ordering::Relaxed)
        || property(c"init.svc.cameraserver") != "running"
    {
        return;
    }
    // SAFETY: two NUL-terminated strings; init does the stop.
    let rc = unsafe { libc::__system_property_set(c"ctl.stop".as_ptr(), c"cameraserver".as_ptr()) };
    if rc == 0 {
        CAMERASERVER_STOPPED.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    cam_log!(
        "hal: cameraserver runs without system_server (a session): {} for the session (the provider's calls back to it \
         hang a rear camera's open; status {rc})",
        if rc == 0 { "stopped" } else { "could not be stopped" }
    );
}

/// Starts cameraserver again if this helper stopped it (the helper's end).
pub fn restore_cameraserver() {
    if CAMERASERVER_STOPPED.swap(false, std::sync::atomic::Ordering::Relaxed) {
        // SAFETY: two NUL-terminated strings; init does the start.
        let rc = unsafe { libc::__system_property_set(c"ctl.start".as_ptr(), c"cameraserver".as_ptr()) };
        cam_log!("hal: cameraserver started again (status {rc})");
    }
}

/// The line of a gap in the HAL's frames at `frame` by the sensor's timestamps ([`sensor_gap`]), at most one each 200
/// ms (a lasting tool, 2026-12-11).
fn gap_line(st: &mut Stream, frame: u32) -> Option<String> {
    let stamp = |f: u32| st.stamps[(f % 64) as usize].0.eq(&f).then(|| st.stamps[(f % 64) as usize].1);
    let (t, t1, t2) = (stamp(frame)?, stamp(frame.checked_sub(1)?)?, stamp(frame.checked_sub(2)?)?);
    let (gap, before) = (t.checked_sub(t1)?, t1.checked_sub(t2)?);
    if !sensor_gap(gap, before) || st.gap_said.is_some_and(|at| at.elapsed() < Duration::from_millis(200)) {
        return None;
    }
    st.gap_said = Some(std::time::Instant::now());
    let since = st.zoom_at.map(|(at, z)| (at.elapsed().as_millis(), z));
    Some(sensor_gap_text(&st.active_id, &st.physical, frame, gap, before, since))
}

/// The line for a logical camera's change of physical camera at `frame` (2026-12-11, the zoom's lens switches: zm106
/// measured 92-167 ms between the frames iOS got around a switch, 107-152 ms by the sensors' timestamps, against 33
/// ms between frames): the gap from the frame before by the shutter's times, and the time since the zoom change
/// that asked for it.
fn lens_switch(st: &Stream, frame: u32, to: &str) -> String {
    let stamp = |f: u32| st.stamps[(f % 64) as usize].0.eq(&f).then(|| st.stamps[(f % 64) as usize].1);
    let gap = match (stamp(frame), frame.checked_sub(1).and_then(stamp)) {
        (Some(t), Some(before)) if t > before => Some(t - before),
        _ => None,
    };
    let since = st.zoom_at.map(|(at, z)| (at.elapsed().as_millis(), z));
    lens_switch_text(&st.active_id, &st.physical, to, frame, gap, since)
}
