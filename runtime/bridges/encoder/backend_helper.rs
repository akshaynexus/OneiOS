// SPDX-License-Identifier: MIT
//! The device-side encoder backend that runs the real encoder in the oneios-encoder helper process
//! ([`crate::helper`]), because MediaCodec is a shared library and xnuhost is static (backend_helper.c). It spawns the
//! helper (at the first session), multiplexes the encoder sessions over a UNIX socket ([`crate::link`]), and buffers
//! the coded access units the helper returns for poll(). Static, libc only, like the rest of the bridges.
//!
//! Writes to the helper go under a lock of their own, not the state's: in the C one lock covered both, so a device
//! writing a frame while the helper wrote coded units back could stop the receive thread at the lock with the socket
//! full both ways. The two are never held together the other way round (the state's, then the writer's, only).
//!
//! A vCPU calls the backend (the device's commands are answered on the vCPU, [`crate::media_device`]), so nothing
//! here may wait for the helper without a limit: a vCPU in a host call takes no interrupt, and the guest's debugger
//! cross-call (a stackshot: spindump, ReportCrash) panics after debug-ack (5 s on the phone, hosted 0017) when one
//! vCPU does not answer. Two phone boots of v0.1.16 (2026-11-23, the C runtime) froze that way: the helper never
//! answered an OPEN (MediaCodec's open hung in it), the vCPU waited here for ever with the virtio-media device held,
//! xnuhost's main loop then waited for that device, and 80-90 s later a stackshot panicked ("Debugger synch pending on
//! cpu 1", then "on cpu 2"). The limits: the HELLO and each write [`HELPER_IO_MS`], an open's reply [`OPEN_MS`]
//! ([`HelperBackend::with_open_ms`]); a helper that misses an open's reply (or takes no message) is killed (it is stuck
//! in MediaCodec), and the next open starts a new one, [`HELPER_HANGS`] times at most a session. [`stop`] (xnuhost's
//! stop) kills the helper, also one that hangs and would never see its socket's end. Session ids are never reused, so
//! a late reply cannot be taken for a new open.
//!
//! An open says why it was refused ([`Backend::open_checked`], issue #551): the helper answered no
//! ([`Refusal::Config`]), it hung or died in the open ([`Refusal::Hung`]), not now ([`Refusal::Busy`]), or no more
//! helpers this session ([`Refusal::Off`], at once). xnuhost's iKernel codec link remembers the lasting ones and
//! answers the same open at once. The HELLO carries the media services the helper found ([`MEDIA_SERVICES`]);
//! [`Backend::refusal_note`] names the missing ones for the refusal line.
//!
//! The decoder (2026-11-24) is the same helper's: [`HelperBackend`] is a [`DecodeBackend`] too. Right after the HELLO
//! the device sends the media pool (ENC_MSG_POOL, the RAM's memfd by SCM_RIGHTS, [`HelperBackend::set_pool`]): the
//! helper writes the decoded pictures straight into the guest's CAPTURE buffers there, and says each one
//! (DEC_MSG_FRAME), which the receive thread hands to the session's [`DecodeSink`]; the frames go over the socket
//! (they are small).
use crate::backend::{uhd_nv12_transport, Backend, Coding, EncoderConfig, Polled, Refusal, Session, Wakeup};
use crate::decoder::{CapLayout, DecEvent, DecodeBackend, DecodeSink, Decoder};
use crate::link::*;
use crate::pod::Pod;
use crate::raw_arena;
use onecamera::spawn::{reap_nowait, spawn_with_fd3};
use std::collections::VecDeque;
use std::io::Read;
use std::net::Shutdown;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd, RawFd};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError, TryLockError, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use xh_core::thread::lock;
use xh_core::{loge, logi};

const HELPER_MAX_SESSIONS: usize = 8;
const HELPER_CODED_RING: usize = 32;
/// The HELLO's and each write's limit (ms; SO_RCVTIMEO for the HELLO only, SO_SNDTIMEO for every write).
pub const HELPER_IO_MS: u32 = 1000;
/// An open's reply's limit (ms; `br_encoder_helper_open_ms`): MediaCodec's open of an HEVC encoder takes tens of ms.
pub const OPEN_MS: u32 = 2500;
/// Helpers killed for a hang before no more are started this session.
pub const HELPER_HANGS: u32 = 2;

struct Coded {
    bytes: Vec<u8>,
    pts: i64,
    key: bool,
    eos: bool,
}

#[derive(Default)]
struct Slot {
    used: bool,
    /// the session's id on the link (never 0, never reused)
    id: u32,
    open_ok: bool,
    open_done: bool,
    /// how the helper opened it (the OPEN_REPLY's b)
    coding: Coding,
    raw_open_fps: Option<u32>, // affirmative tag for this exact OPEN; not implied by the HELLO
    ring: VecDeque<Coded>,
    got_eos: bool,
    // Sticky terminal encoder fault: no old reference pictures may follow it.
    fault: Option<i32>,
    terminal_errors: bool,
    /// a decoder session's results go here (the receive thread calls it, the state's lock not held)
    sink: Option<DecodeSink>,
    /// an encoder session's: the device's worker, woken (the state's lock not held) at each coded unit and EOS and
    /// when the helper ends, so it waits for them instead of asking every millisecond (2026-11-25)
    wake: Option<Wakeup>,
}

impl Slot {
    fn note_open_reply(&mut self, m: EncMsg) {
        let first = !self.open_done;
        (self.open_ok, self.open_done, self.coding) = (m.session != 0 && m.a != 0, true, Coding::from_u32(m.b));
        self.raw_open_fps = if first
            && self.terminal_errors
            && self.sink.is_none()
            && m.session == self.id
            && m.a == 1
            && m.len == 0
            && m.pts == 0
        {
            match m.c {
                ENC_OPEN_REPLY_RAW_UHD24 => Some(24),
                ENC_OPEN_REPLY_RAW_UHD30 => Some(30),
                _ => None,
            }
        } else {
            None
        };
    }

    fn fail(&mut self, err: i32) -> bool {
        if self.fault.is_some() {
            return false;
        }
        self.fault = Some(if err > 0 { err } else { libc::EIO });
        self.ring.clear();
        self.got_eos = false;
        true
    }

    fn push_coded(&mut self, coded: Coded) -> Result<bool, i32> {
        if let Some(err) = self.fault {
            return Err(err);
        }
        if self.ring.len() >= HELPER_CODED_RING {
            if !self.terminal_errors {
                return Ok(false);
            } // unchanged hosted queue policy
              // A dropped reference frame would corrupt later pictures and
              // strand the source surface held by the waiting guest.
            self.fail(libc::ENOBUFS);
            return Err(libc::ENOBUFS);
        }
        self.ring.push_back(coded);
        Ok(true)
    }
}

/// The media pool as the helper maps it: the RAM's memfd (xnuhost's, open for the process's life), the pool's offset
/// in it and its size.
#[derive(Clone, Copy, Debug)]
pub struct PoolFd {
    pub fd: RawFd,
    pub offset: u64,
    pub size: u64,
}

struct RawInput {
    owner: u32,
    fps: u32,
    ready: bool,
    closing: bool,
    arena: raw_arena::Writer,
}

#[derive(Default)]
struct State {
    started: bool,
    gone: bool,
    /// this helper was killed (it hung, or the stop): its receive thread sees the socket's end soon
    killed: bool,
    /// helpers killed for a hang this session
    hangs: u32,
    off_said: bool,
    /// the HELLO's media services of the helper that started last: registered, asked about ([`MEDIA_SERVICES`])
    services: (u32, u32),
    next_id: u32,
    pid: libc::pid_t,
    /// a third end of the helper's socket, for the shutdown of a kill (the writer's may be held by a write)
    sock: Option<UnixStream>,
    receiver: Option<JoinHandle<()>>,
    slots: [Slot; HELPER_MAX_SESSIONS],
    raw_capable: bool,
    raw: Option<RawInput>,
}

impl State {
    fn slot_of(&mut self, id: u32) -> Option<&mut Slot> {
        self.slots.iter_mut().find(|s| s.used && s.id == id)
    }

    fn raw_writer(&mut self, id: u32) -> Option<&mut raw_arena::Writer> {
        self.raw.as_mut().filter(|r| r.owner == id && r.ready && !r.closing).map(|r| &mut r.arena)
    }

    fn encoder_fault(&mut self, id: u32) -> Option<i32> {
        if !self.alive() {
            Some(libc::EPIPE)
        } else {
            self.slot_of(id).map_or(Some(libc::EPIPE), |s| s.fault)
        }
    }

    /// A helper that is up and was not killed.
    fn alive(&self) -> bool {
        self.started && !self.gone && !self.killed
    }
}

struct Shared {
    path: String,
    open_ms: u32,
    state: Mutex<State>,
    /// open replies and new coded buffers
    cond: Condvar,
    /// the device's end of the socket, once the helper said hello; writes under this lock
    writer: Mutex<Option<UnixStream>>,
    /// the helper's pid while it may run (0: none), for a stop that finds the state locked
    pid: AtomicI32,
    /// the media pool, sent to each helper after its HELLO (none: the helper decodes nothing)
    pool: Mutex<Option<PoolFd>>,
}

fn kill_now(pid: libc::pid_t) {
    if pid <= 0 {
        return; // 0 or -1 would be a process group, or every process
    }
    // SAFETY: a plain call on our own child.
    unsafe { libc::kill(pid, libc::SIGKILL) };
}

/// Reaps `pid` if it has ended, without waiting; whether it was.
fn reaped(pid: libc::pid_t) -> bool {
    // SAFETY: a plain call on our own child.
    pid > 0 && unsafe { libc::waitpid(pid, std::ptr::null_mut(), libc::WNOHANG) } == pid
}

/// Kills `pid` and reaps it (a SIGKILLed child ends at once).
fn kill_and_wait(pid: libc::pid_t) {
    kill_now(pid);
    // SAFETY: a plain call on our own child.
    unsafe { libc::waitpid(pid, std::ptr::null_mut(), 0) };
}

fn errno(e: &std::io::Error) -> i32 {
    e.raw_os_error().unwrap_or(libc::EIO)
}

/// What the helper's main thread waits in (its /proc wchan and state), for the line that says it hung.
fn helper_wait_state(pid: libc::pid_t) -> String {
    // At most 63 bytes, as the C's buffer took (a kernel symbol: ASCII).
    let mut wchan = xh_core::fs::read_line(format!("/proc/{pid}/wchan")).unwrap_or_default();
    let mut end = wchan.len().min(63);
    while !wchan.is_char_boundary(end) {
        end -= 1;
    }
    wchan.truncate(end);
    if wchan.is_empty() {
        wchan = "?".into();
    }
    let stat = xh_core::fs::read_line(format!("/proc/{pid}/stat")).unwrap_or_default();
    let state = stat
        .rfind(')')
        .and_then(|close| stat[close + 1..].strip_prefix(' '))
        .and_then(|rest| rest.chars().next())
        .unwrap_or('?');
    format!("state {state}, waiting in {wchan}")
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    fn send(&self, m: EncMsg, payload: &[u8]) -> Result<(), i32> {
        let mut writer = lock(&self.writer);
        match writer.as_mut() {
            Some(w) => m.send(w, payload).map_err(|_| libc::EIO),
            None => Err(libc::EPIPE),
        }
    }

    /// The helper hung: killed. Its receive thread sees the socket's end and marks it gone; the next open starts
    /// another.
    fn kill(&self, st: &mut State, why: &str) {
        let state = helper_wait_state(st.pid);
        st.hangs += 1;
        loge!(
            "encoder: the helper (pid {}) {why} ({state}): killed ({} of {HELPER_HANGS}); the next open starts a new one",
            st.pid,
            st.hangs
        );
        kill_now(st.pid);
        st.killed = true;
        if let Some(sock) = &st.sock {
            let _ = sock.shutdown(Shutdown::Both);
        }
    }

    fn kill_if_alive(&self, why: &str) {
        let mut st = self.lock();
        if st.alive() {
            self.kill(&mut st, why);
        }
    }

    fn wait_raw<'a>(
        &self,
        mut st: MutexGuard<'a, State>,
        deadline: Instant,
        why: &str,
    ) -> Result<MutexGuard<'a, State>, i32> {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            self.kill(&mut st, why);
            return Err(libc::ETIMEDOUT);
        }
        Ok(self.cond.wait_timeout(st, left).unwrap_or_else(PoisonError::into_inner).0)
    }

    // Optional only before the first feed. One exact session can own the arena
    // per helper, so mixed or concurrent ordinary encoders allocate no extra memory.
    fn offer_raw(&self, id: u32, fps: u32) -> Result<bool, i32> {
        let fd = {
            let mut st = self.lock();
            let deadline = Instant::now() + Duration::from_millis(u64::from(HELPER_IO_MS));
            loop {
                if !st.alive() {
                    return Err(libc::EPIPE);
                }
                let tag = st.slot_of(id).ok_or(libc::EPIPE)?.raw_open_fps;
                if !st.raw_capable || !(fps == 60 || matches!((fps, tag), (24, Some(24)) | (30, Some(30)))) {
                    return Ok(false);
                }
                match st.raw.as_ref() {
                    None => break,
                    Some(raw) if !raw.closing => return Ok(false), // concurrent owner, legacy before any frame
                    Some(_) => {}
                }
                st = self.wait_raw(st, deadline, "did not retire the previous raw arena")?;
            }
            let arena = match raw_arena::Writer::create() {
                Ok(a) => a,
                Err(e) => {
                    logi!("encoder: native UHD{fps} raw arena unavailable: {e}");
                    return Ok(false);
                }
            };
            let fd = arena.fd().try_clone_to_owned().map_err(|e| errno(&e))?;
            st.raw = Some(RawInput { owner: id, fps, ready: false, closing: false, arena });
            fd
        };
        let header = EncMsg::new(ENC_MSG_RAW_OFFER, id);
        let result = {
            let writer = lock(&self.writer);
            writer.as_ref().ok_or(libc::EPIPE).and_then(|w| {
                match xh_core::fd::send_with_fds(
                    w.as_fd(),
                    &[std::io::IoSlice::new(header.as_bytes())],
                    &[fd.as_fd()],
                    libc::MSG_NOSIGNAL,
                ) {
                    Ok(n) if n == header.as_bytes().len() => Ok(()),
                    _ => Err(libc::EIO),
                }
            })
        };
        if result.is_err() {
            self.kill_if_alive("did not take a raw arena offer");
            return Err(libc::EIO);
        }
        let mut st = self.lock();
        let deadline = Instant::now() + Duration::from_millis(u64::from(HELPER_IO_MS));
        loop {
            if !st.alive() {
                return Err(libc::EPIPE);
            }
            match st.raw.as_ref().filter(|r| r.owner == id) {
                None => return Ok(false), // explicit READY(0), before any shared frame
                Some(r) if r.ready => return Ok(true),
                Some(_) => {}
            }
            st = self.wait_raw(st, deadline, "did not acknowledge a raw arena")?;
        }
    }

    fn feed_raw(&self, id: u32, frame: &[u8], pts: i64, force: bool) -> Result<(), i32> {
        let token = {
            let mut st = self.lock();
            let deadline = Instant::now() + Duration::from_millis(u64::from(HELPER_IO_MS));
            loop {
                if let Some(err) = st.encoder_fault(id) {
                    return Err(err);
                }
                let arena = st.raw_writer(id).ok_or(libc::EPIPE)?;
                if arena.has_free() {
                    break arena.stage(id, frame)?;
                }
                // Receiver can process releases (and faults) during the bounded wait.
                st = self.wait_raw(st, deadline, "did not release a raw encoder slot")?;
            }
        };
        self.send_raw_token(token, pts, force)
    }

    fn begin_direct(&self, id: u32, bytes: usize, prefix: &[u8]) -> bool {
        let mut st = self.lock();
        st.encoder_fault(id).is_none() && st.raw_writer(id).is_some_and(|arena| arena.reserve(id, bytes, prefix))
    }

    fn read_direct(
        &self,
        id: u32,
        read: &mut dyn FnMut(&mut [u8]) -> std::io::Result<usize>,
    ) -> std::io::Result<usize> {
        let mut st = self.lock();
        if let Some(err) = st.encoder_fault(id) {
            // A terminal helper fault may itself be EAGAIN/EINTR; only
            // those errors from the actual guest recv are retryable.
            return Err(std::io::Error::new(std::io::ErrorKind::BrokenPipe, format!("raw encoder fault errno {err}")));
        }
        let arena = st.raw_writer(id).ok_or_else(|| std::io::Error::from_raw_os_error(libc::EPIPE))?;
        // No waiting on arena capacity or socket progress under this lock:
        // the caller performs just one bounded nonblocking receive.
        arena.read_reserved(id, read)
    }

    fn finish_direct(&self, id: u32, pts: i64, force: bool) -> Result<(), i32> {
        let token = {
            let mut st = self.lock();
            let error = st.encoder_fault(id);
            let arena = st.raw_writer(id).ok_or(libc::EPIPE)?;
            match error.map_or_else(|| arena.finish_reserved(id), Err) {
                Ok(token) => token,
                Err(err) => {
                    arena.abort_reserved(id);
                    return Err(err);
                }
            }
        };
        self.send_raw_token(token, pts, force)
    }

    fn send_raw_token(&self, token: raw_arena::Token, pts: i64, force: bool) -> Result<(), i32> {
        let m = EncMsg {
            pts,
            a: u32::from(force),
            b: token.slot,
            c: token.sequence,
            ..EncMsg::new(ENC_MSG_RAW_FEED, token.session)
        };
        // The token was staged once. On a partial or failed write retire the
        // entire helper; never reuse an ambiguous slot or resend pixel bytes.
        let result = self.send(m, &[]);
        if result.is_err() {
            self.kill_if_alive("did not take a raw encoder descriptor");
        }
        result
    }

    fn raw_reply(st: &mut State, m: EncMsg) -> bool {
        let Some(r) = st.raw.as_mut().filter(|r| r.owner == m.session) else { return false };
        if m.len != 0 || m.pts != 0 || m.c != 0 {
            return false;
        }
        match m.type_ {
            ENC_MSG_RAW_READY if !r.ready && !r.closing && m.b == 0 && m.a <= 1 => {
                if m.a == 1 {
                    r.ready = true;
                    logi!(
                        "encoder: native UHD{} helper session {} raw arena accepted slots={} bytes={}",
                        r.fps,
                        m.session,
                        raw_arena::SLOTS,
                        raw_arena::FRAME_BYTES
                    );
                } else {
                    st.raw = None;
                }
                true
            }
            ENC_MSG_RAW_RELEASE if r.ready => {
                r.arena.release(raw_arena::Token { session: m.session, slot: m.a, sequence: m.b })
            }
            ENC_MSG_RAW_CLOSED if r.ready && r.closing && m.a == 0 && m.b == 0 && r.arena.all_released() => {
                logi!("encoder: native UHD{} helper session {} raw arena closed sent={} released={} peak_slots={} copy_calls_avg_max_us={:?} lease_calls_avg_max_us={:?} direct_frames={} direct_prefix_bytes={} direct_reads={} direct_aborted={}",r.fps,m.session,r.arena.sent,r.arena.released,r.arena.peak,r.arena.copy.summary(),r.arena.hold.summary(),r.arena.direct_frames,r.arena.direct_prefix_bytes,r.arena.direct_reads,r.arena.direct_aborted);
                st.raw = None;
                true
            }
            _ => false,
        }
    }

    /// ENC_MSG_POOL: the pool's memfd as SCM_RIGHTS on the header (one sendmsg of the 32 bytes), its offset and size.
    fn send_pool(&self, to: &UnixStream) -> Result<(), i32> {
        let pool = *lock(&self.pool);
        let (offset, size) = pool.map_or((0, 0), |p| (p.offset, p.size));
        let m = EncMsg { pts: offset as i64, a: size as u32, b: (size >> 32) as u32, ..EncMsg::new(ENC_MSG_POOL, 0) };
        // SAFETY: xnuhost's RAM memfd, open for the process's life (set_pool's promise).
        let fds: Vec<BorrowedFd<'_>> = pool.map(|p| unsafe { BorrowedFd::borrow_raw(p.fd) }).into_iter().collect();
        let header = m.as_bytes();
        match xh_core::fd::send_with_fds(to.as_fd(), &[std::io::IoSlice::new(header)], &fds, libc::MSG_NOSIGNAL) {
            Ok(n) if n == header.len() => Ok(()),
            Ok(_) => Err(libc::EIO),
            Err(e) => Err(errno(&e)),
        }
    }

    /// The receive loop: open replies, coded buffers and EOS from the helper; a decoder's results to its sink.
    fn receive(&self, mut from: UnixStream) {
        while let Ok(m) = EncMsg::receive(&mut from) {
            if matches!(m.type_, ENC_MSG_RAW_READY | ENC_MSG_RAW_RELEASE | ENC_MSG_RAW_CLOSED) && m.len != 0 {
                self.kill_if_alive("sent nonempty raw arena reply");
                break;
            }
            let mut payload = vec![0u8; m.len as usize];
            if from.read_exact(&mut payload).is_err() {
                break;
            }
            // The helper's own lines (its binder threads, its warm-up, an open that takes long): into xnuhost's log.
            if m.type_ == ENC_MSG_LOG {
                let line = String::from_utf8_lossy(&payload);
                if m.a != 0 {
                    loge!("encoder: helper: {line}");
                } else {
                    logi!("encoder: helper: {line}");
                }
                continue;
            }
            let mut st = self.lock();
            if matches!(m.type_, ENC_MSG_RAW_READY | ENC_MSG_RAW_RELEASE | ENC_MSG_RAW_CLOSED) {
                if !Self::raw_reply(&mut st, m) {
                    if st.alive() {
                        self.kill(&mut st, "sent invalid raw arena reply");
                    }
                    break;
                }
                self.cond.notify_all();
                continue;
            }
            let mut result = None;
            let mut woken = None;
            if let Some(s) = st.slot_of(m.session) {
                match m.type_ {
                    ENC_MSG_OPEN_REPLY => {
                        s.note_open_reply(m);
                    }
                    ENC_MSG_CODED if !payload.is_empty() && s.fault.is_none() => {
                        match s.push_coded(Coded {
                            bytes: payload,
                            pts: m.pts,
                            key: m.a & 1 != 0,
                            eos: (m.a >> 1) & 1 != 0,
                        }) {
                            Ok(true) => woken = s.wake.clone(),
                            Ok(false) => {}
                            Err(err) => {
                                loge!("encoder: helper session {} coded queue overflow errno {}", m.session, err);
                                woken = s.wake.clone();
                            }
                        }
                    }
                    ENC_MSG_ERROR if s.terminal_errors && s.sink.is_none() => {
                        let err = i32::try_from(m.a).unwrap_or(libc::EIO);
                        if s.fail(err) {
                            woken = s.wake.clone();
                        }
                    }
                    // a decoder's results (2026-11-24): to its sink, below, the lock let go
                    ENC_MSG_EOS if s.sink.is_some() => result = s.sink.clone().map(|k| (k, DecEvent::Eos)),
                    ENC_MSG_EOS if s.fault.is_none() => {
                        s.got_eos = true;
                        woken = s.wake.clone();
                    }
                    DEC_MSG_FORMAT => {
                        let layout = CapLayout { width: m.a, height: m.b, stride: m.c };
                        result = s.sink.clone().map(|k| (k, DecEvent::Format(layout)));
                    }
                    DEC_MSG_FRAME => {
                        // decode, wait, place (rt-spam3); a helper before it sends the decode time alone
                        let word = |i: usize| {
                            payload.get(4 * i..4 * i + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                        };
                        let (decode_us, wait_us, place_us) = (word(0), word(1), word(2));
                        let frame = DecEvent::Frame {
                            index: m.a,
                            bytes: m.b,
                            pts: m.pts,
                            error: m.c & 1 != 0,
                            decode_us,
                            wait_us,
                            place_us,
                        };
                        result = s.sink.clone().map(|k| (k, frame));
                    }
                    _ => {}
                }
            }
            self.cond.notify_all();
            drop(st);
            if let Some((sink, event)) = result {
                sink(event);
            }
            if let Some(wake) = woken {
                wake();
            }
        }
        // The last thing this thread does with the state: a start that finds `gone` may join it at once. The encoder
        // sessions' workers look once more (nothing comes from this helper any more: their polls say none).
        let wakes: Vec<Wakeup> = {
            let mut st = self.lock();
            st.gone = true;
            // This socket is over: no mapping or lease is reused by a new helper.
            st.raw = None;
            st.raw_capable = false;
            for s in &mut st.slots {
                if s.used && s.open_ok && s.sink.is_none() && s.terminal_errors {
                    s.fail(libc::EPIPE);
                }
            }
            st.slots.iter().filter(|s| s.used).filter_map(|s| s.wake.clone()).collect()
        };
        self.cond.notify_all();
        for wake in wakes {
            wake();
        }
    }

    /// Spawns the helper and waits for its HELLO, or starts a new one after the last one ended (the state locked by
    /// the caller). An errno on failure.
    fn start(self: &Arc<Self>, st: &mut State) -> Result<(), i32> {
        if st.started && !st.gone {
            return if st.killed { Err(libc::EPIPE) } else { Ok(()) }; // a killed helper is not gone yet: this open fails
        }
        if st.started {
            // The last helper ended (it was killed, or it died): its receive thread has set `gone`, its last use of
            // the state, so the join under the lock returns at once.
            if let Some(t) = st.receiver.take() {
                let _ = t.join();
            }
            *lock(&self.writer) = None;
            st.sock = None;
            if st.pid > 0 {
                reap_nowait(st.pid);
            }
            st.pid = 0;
            self.pid.store(0, Ordering::Relaxed);
            (st.started, st.gone, st.killed) = (false, false, false);
            for s in &mut st.slots {
                *s = Slot::default();
            }
        }
        if st.hangs >= HELPER_HANGS {
            if !st.off_said {
                loge!(
                    "encoder: the helper hung {} times: no more helpers this session (VideoToolbox keeps its software encoder)",
                    st.hangs
                );
            }
            st.off_said = true;
            return Err(libc::EIO);
        }
        let (ours, theirs): (OwnedFd, OwnedFd) =
            xh_core::fd::socket_pair(libc::SOCK_STREAM | libc::SOCK_CLOEXEC).map_err(|e| errno(&e))?;
        let mut args = vec!["3"];
        args.extend(crate::switches::helper_args()); // encoder-10bit=, encoder-warmup= (docs/switches.md)
        let pid = spawn_with_fd3(&self.path, &args, theirs.as_fd());
        drop(theirs);
        let pid = pid?;
        let mut stream = UnixStream::from(ours);
        let io = Some(Duration::from_millis(u64::from(HELPER_IO_MS)));
        // The HELLO only: the receive thread waits without a limit. Every write: a helper that stops reading fails it.
        let timeouts = stream.set_read_timeout(io).and_then(|()| stream.set_write_timeout(io));
        let hello = timeouts.and_then(|()| EncMsg::receive(&mut stream));
        let hello = match hello {
            Ok(h) if h.type_ == ENC_MSG_HELLO && h.a == ENC_LINK_VERSION => h,
            _ => {
                loge!("encoder: the helper {} (pid {pid}) sent no HELLO in {HELPER_IO_MS} ms: killed", self.path);
                kill_and_wait(pid);
                return Err(libc::EPROTO);
            }
        };
        // The media services it found (issue #551); an older helper sends (0, 0): none asked.
        st.services = (hello.b & hello.c, hello.c);
        st.raw_capable = hello.pts == ENC_RAW_ARENA_CAP;
        st.raw = None;
        // The media pool, always (none: no descriptor, size 0): the helper maps it for its decoders (2026-11-24).
        if let Err(e) = self.send_pool(&stream) {
            loge!("encoder: the helper {} (pid {pid}) took no pool: {}: killed", self.path, xh_core::sys::strerror(e));
            kill_and_wait(pid);
            return Err(e);
        }
        let ends = stream.set_read_timeout(None).and_then(|()| Ok((stream.try_clone()?, stream.try_clone()?)));
        let (reader, sock) = match ends {
            Ok(ends) => ends,
            Err(e) => {
                kill_and_wait(pid);
                return Err(errno(&e));
            }
        };
        let shared = Arc::clone(self);
        let receiver = match xh_core::thread::spawn("encoder-link", move || shared.receive(reader)) {
            Ok(t) => t,
            Err(_) => {
                kill_and_wait(pid);
                return Err(libc::EAGAIN);
            }
        };
        *lock(&self.writer) = Some(stream);
        st.pid = pid;
        self.pid.store(pid, Ordering::Relaxed);
        st.sock = Some(sock);
        st.receiver = Some(receiver);
        st.started = true;
        logi!("encoder: helper {} (pid {pid})", self.path);
        Ok(())
    }

    /// xnuhost's stop: the helper goes with the session, also one that hangs in MediaCodec and would never see its
    /// socket's end. Never waits: the lock is only tried (a vCPU may be in a bounded wait), the kill is SIGKILL.
    fn stop(&self) {
        match self.state.try_lock() {
            Ok(mut st) => self.stop_locked(&mut st),
            Err(TryLockError::Poisoned(p)) => self.stop_locked(&mut p.into_inner()),
            Err(TryLockError::WouldBlock) => {
                // Busy: the kill alone; the receive thread sees the socket's end and marks the helper gone.
                let pid = self.pid.load(Ordering::Relaxed);
                if pid > 0 {
                    kill_now(pid);
                }
            }
        }
    }

    fn stop_locked(&self, st: &mut State) {
        if st.started && !st.gone && st.pid > 0 {
            kill_now(st.pid);
            if reaped(st.pid) {
                st.pid = 0; // never killed or reaped again: the number may be another process's now
                self.pid.store(0, Ordering::Relaxed);
            }
            st.killed = true;
        }
    }
}

/// Every helper backend of this process, for [`stop`] (xnuhost's stop has no handle on the backend it made).
fn all() -> &'static Mutex<Vec<Weak<Shared>>> {
    static ALL: OnceLock<Mutex<Vec<Weak<Shared>>>> = OnceLock::new();
    ALL.get_or_init(Mutex::default)
}

/// xnuhost's stop (`br_encoder_helper_stop`): kills the helper of every helper backend of this process, also one
/// that hangs in MediaCodec and would never see its socket's end. Never waits for a helper or a vCPU.
pub fn stop() {
    let backends: Vec<Arc<Shared>> = lock(all()).iter().filter_map(Weak::upgrade).collect();
    for b in backends {
        b.stop();
    }
}

/// The backend ("mediacodec-helper", `br_encoder_backend_helper`): the helper at `path`.
pub struct HelperBackend {
    shared: Arc<Shared>,
}

impl HelperBackend {
    /// `path` is the helper binary (runtime/bin/oneios-encoder); it is started at the first session.
    pub fn new(path: &str) -> Arc<HelperBackend> {
        HelperBackend::with_open_ms(path, OPEN_MS)
    }

    /// The same, with an open's reply waited for at most `open_ms` (the tests' shorter limit).
    pub fn with_open_ms(path: &str, open_ms: u32) -> Arc<HelperBackend> {
        let shared = Arc::new(Shared {
            path: path.to_owned(),
            open_ms,
            state: Mutex::default(),
            cond: Condvar::new(),
            writer: Mutex::new(None),
            pid: AtomicI32::new(0),
            pool: Mutex::new(None),
        });
        let mut list = lock(all());
        list.retain(|w| w.strong_count() > 0);
        list.push(Arc::downgrade(&shared));
        Arc::new(HelperBackend { shared })
    }

    /// This backend's part of [`stop`]: its helper killed (never waits).
    pub fn stop(&self) {
        self.shared.stop();
    }

    /// The media pool the helper's decoders write into (2026-11-24): `fd` the RAM's memfd, the pool `size` bytes at
    /// `offset` in it. Each helper started from now on gets it. The descriptor must stay open for the process's life
    /// (xnuhost's RAM memfd does).
    pub fn set_pool(&self, fd: RawFd, offset: u64, size: u64) {
        *lock(&self.shared.pool) = Some(PoolFd { fd, offset, size });
    }

    /// An OPEN or DEC_OPEN (`open`, its session filled in here) of a new session, and its reply (OPEN_MS at most; a
    /// helper that misses it is killed). The session's id and coding, or why it was refused (issue #551: the caller
    /// remembers a refused or hung configuration, and the give-up, and answers the same open at once).
    fn open_session(
        &self,
        mut open: EncMsg,
        payload: &[u8],
        sink: Option<DecodeSink>,
    ) -> Result<(u32, Coding), Refusal> {
        let shared = &self.shared;
        let mut st = shared.lock();
        if shared.start(&mut st).is_err() {
            return Err(if st.hangs >= HELPER_HANGS { Refusal::Off } else { Refusal::Busy });
        }
        let index = st.slots.iter().position(|s| !s.used).ok_or(Refusal::Busy)?;
        st.next_id = st.next_id.wrapping_add(1).max(1); // 0 is no session
        let id = st.next_id;
        st.slots[index] = Slot {
            used: true,
            id,
            sink,
            terminal_errors: open.type_ == ENC_MSG_OPEN && open.pts == ENC_OPEN_TERMINAL_ERRORS,
            ..Slot::default()
        };
        drop(st);
        open.session = id;
        let sent = shared.send(open, payload);
        let mut st = shared.lock();
        if sent.is_err() {
            if let Some(s) = st.slot_of(id) {
                *s = Slot::default();
            }
            if st.alive() {
                shared.kill(&mut st, "took no OPEN");
            }
            return Err(Refusal::Busy);
        }
        let limit = Duration::from_millis(u64::from(shared.open_ms));
        st = shared
            .cond
            .wait_timeout_while(st, limit, |st| st.slots[index].id == id && !st.slots[index].open_done && !st.gone)
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .0;
        let (done, ok, coding) =
            st.slot_of(id).map_or((false, false, Coding::Eight), |s| (s.open_done, s.open_done && s.open_ok, s.coding));
        if !done && st.alive() {
            shared.kill(&mut st, &format!("did not answer an open in {} ms", shared.open_ms));
        }
        if !ok {
            if let Some(s) = st.slot_of(id) {
                *s = Slot::default();
            }
            // Answered no: the configuration. No answer: the helper hung in it (killed above) or died in it.
            return Err(if done { Refusal::Config } else { Refusal::Hung });
        }
        Ok((id, coding))
    }
}

impl DecodeBackend for HelperBackend {
    fn name(&self) -> &'static str {
        "mediacodec-helper"
    }

    /// A decoder in the helper (2026-11-24): its results come back through the receive thread to `sink`.
    fn open_decoder(&self, codec: u32, width: u32, height: u32, sink: DecodeSink) -> Option<Box<dyn Decoder>> {
        if lock(&self.shared.pool).is_none() {
            return None; // the helper would have nowhere to put the pictures
        }
        let open = EncMsg { a: codec, b: width, c: height, ..EncMsg::new(DEC_MSG_OPEN, 0) };
        let (id, coding) = self.open_session(open, &[], Some(sink)).ok()?;
        Some(Box::new(HelperDecoder(HelperSession::new(&self.shared, id, coding, false))))
    }
}

/// A decoder session in the helper: its messages; its close is the session's (Drop).
struct HelperDecoder(HelperSession);

impl Decoder for HelperDecoder {
    fn feed(&mut self, data: &[u8], pts: i64) -> Result<(), i32> {
        let m = EncMsg { pts, ..EncMsg::new(DEC_MSG_FEED, self.0.id) };
        self.0.send(m, data, "did not take a frame to decode")
    }

    fn capture(&mut self, index: u32, offset: u64, size: u64) {
        let m = EncMsg { a: index, pts: offset as i64, b: size as u32, ..EncMsg::new(DEC_MSG_CAPTURE, self.0.id) };
        let _ = self.0.send(m, &[], "did not take a CAPTURE buffer");
    }

    fn reset_capture(&mut self) {
        let _ = self.0.send(EncMsg::new(DEC_MSG_RESET, self.0.id), &[], "did not take a reset");
    }

    fn drain(&mut self) -> Result<(), i32> {
        self.0.send(EncMsg::new(ENC_MSG_DRAIN, self.0.id), &[], "did not take a drain")
    }

    fn restart(&mut self) -> Result<(), i32> {
        self.0.send(EncMsg::new(DEC_MSG_START, self.0.id), &[], "did not take a start")
    }
}

struct HelperSession {
    shared: Arc<Shared>,
    id: u32,
    coding: Coding,
    fault_reported: bool,
    terminal_errors: bool,
    raw_input: bool,
}

impl Backend for HelperBackend {
    fn name(&self) -> &'static str {
        "mediacodec-helper"
    }

    fn open(&self, codec: u32, input: u32, width: u32, height: u32) -> Option<Box<dyn Session>> {
        self.open_with_config(codec, input, width, height, &EncoderConfig::default())
    }

    fn open_with_config(
        &self,
        codec: u32,
        input: u32,
        width: u32,
        height: u32,
        config: &EncoderConfig,
    ) -> Option<Box<dyn Session>> {
        self.open_checked(codec, input, width, height, config).ok()
    }

    fn open_checked(
        &self,
        codec: u32,
        input: u32,
        width: u32,
        height: u32,
        config: &EncoderConfig,
    ) -> Result<Box<dyn Session>, Refusal> {
        self.open_encoder_mode(codec, input, width, height, config, false)
    }
    fn open_checked_terminal(
        &self,
        codec: u32,
        input: u32,
        width: u32,
        height: u32,
        config: &EncoderConfig,
    ) -> Result<Box<dyn Session>, Refusal> {
        self.open_encoder_mode(codec, input, width, height, config, true)
    }

    /// The media services the last helper found not registered at its start (its HELLO), the likely wait of an open
    /// that hung in `AMediaCodec_createCodecByName` in takeover (issue #551). None: all there, or none asked.
    fn refusal_note(&self) -> Option<String> {
        let (present, checked) = self.shared.lock().services;
        let missing = missing_media_services(present, checked);
        if missing.is_empty() {
            return None;
        }
        let why = if present & MEDIA_SVC_RESOURCE_MANAGER == 0 && checked & MEDIA_SVC_RESOURCE_MANAGER != 0 {
            " (no media.resource_manager: MediaCodec's create waits for it; mediaserver, which registers it, looks stopped)"
        } else {
            ""
        };
        Some(format!("not registered when the helper started: {}{why}", missing.join(", ")))
    }

    /// The helper started at a guest's first virtio-media session (its transport's check at boot), not at the first
    /// encode: it starts its binder threads and opens one HEVC encoder at once (its warm-up line), so the first
    /// encode does not wait for MediaCodec's first load. A vCPU calls it: the HELLO's limit only.
    fn prepare(&self) {
        if !crate::switches::warmup() {
            return; // encoder-warmup=0: the helper starts at the first encode, as before b3da193
        }
        let shared = &self.shared;
        let mut st = shared.lock();
        if !st.alive() && st.hangs < HELPER_HANGS {
            let _ = shared.start(&mut st);
        }
    }
}

impl HelperBackend {
    fn open_encoder_mode(
        &self,
        codec: u32,
        input: u32,
        width: u32,
        height: u32,
        config: &EncoderConfig,
        terminal_errors: bool,
    ) -> Result<Box<dyn Session>, Refusal> {
        let open = EncMsg {
            a: codec,
            b: width,
            c: height,
            pts: if terminal_errors { ENC_OPEN_TERMINAL_ERRORS } else { 0 },
            ..EncMsg::new(ENC_MSG_OPEN, 0)
        };
        let payload = EncOpenPayload::new(input, config);
        let (id, coding) = self.open_session(open, payload.as_bytes(), None)?;
        let mut session = HelperSession::new(&self.shared, id, coding, terminal_errors);
        if terminal_errors && uhd_nv12_transport(input, width, height, config) {
            session.raw_input = self.shared.offer_raw(id, config.fps).map_err(|_| Refusal::Hung)?;
        }
        Ok(Box::new(session))
    }
}

impl HelperSession {
    fn new(shared: &Arc<Shared>, id: u32, coding: Coding, terminal_errors: bool) -> Self {
        Self { shared: shared.clone(), id, coding, fault_reported: false, terminal_errors, raw_input: false }
    }

    /// A message of this session's; a write that fails on a helper still thought alive kills it (`why`).
    fn send(&self, m: EncMsg, payload: &[u8], why: &str) -> Result<(), i32> {
        {
            let mut st = self.shared.lock();
            let Some(s) = st.slot_of(self.id) else {
                return Err(libc::EPIPE);
            };
            if let Some(err) = s.fault {
                return Err(err);
            }
        }
        let rc = self.shared.send(m, payload).map_err(|_| libc::EIO);
        if rc.is_err() {
            self.shared.kill_if_alive(why);
        }
        rc
    }
    fn send_encoder(&self, m: EncMsg, data: &[u8], why: &str) -> Result<(), i32> {
        self.send(m, data, why).map_err(|err| if self.terminal_errors { err } else { libc::EIO })
    }
}

impl Session for HelperSession {
    fn coding(&self) -> Coding {
        self.coding
    }

    fn feed(&mut self, frame: &[u8], pts_us: i64, force_key: bool) -> Result<(), i32> {
        if self.raw_input {
            return self.shared.feed_raw(self.id, frame, pts_us, force_key);
        }
        let m = EncMsg { pts: pts_us, a: u32::from(force_key), ..EncMsg::new(ENC_MSG_FEED, self.id) };
        self.send_encoder(m, frame, "did not take a frame")
    }

    fn direct_input_enabled(&self) -> bool {
        self.raw_input
    }

    fn begin_direct_input(&mut self, bytes: usize, prefix: &[u8]) -> bool {
        self.raw_input && self.shared.begin_direct(self.id, bytes, prefix)
    }

    fn read_direct_input(
        &mut self,
        read: &mut dyn FnMut(&mut [u8]) -> std::io::Result<usize>,
    ) -> std::io::Result<usize> {
        if !self.raw_input {
            return Err(std::io::Error::from_raw_os_error(libc::ENOTSUP));
        }
        self.shared.read_direct(self.id, read)
    }

    fn finish_direct_input(&mut self, pts: i64, force: bool) -> Result<(), i32> {
        if !self.raw_input {
            return Err(libc::ENOTSUP);
        }
        self.shared.finish_direct(self.id, pts, force)
    }

    fn drain(&mut self) -> Result<(), i32> {
        self.send_encoder(EncMsg::new(ENC_MSG_DRAIN, self.id), &[], "did not take a drain")
    }

    fn set_bitrate(&mut self, bitrate_bps: u32) -> Result<(), i32> {
        let m = EncMsg { a: bitrate_bps, ..EncMsg::new(ENC_MSG_SET_BITRATE, self.id) };
        self.send_encoder(m, &[], "did not take a bitrate change")
    }

    /// The receive thread wakes the worker with each coded unit and EOS of this session, and when the helper ends
    /// (2026-11-25). A session whose helper already ended gets nothing more: no wake-up is needed for it either.
    fn wakes(&mut self, wake: Wakeup) -> bool {
        if let Some(s) = self.shared.lock().slot_of(self.id) {
            s.wake = Some(wake);
        }
        true
    }

    fn poll(&mut self, buf: &mut [u8]) -> Result<Polled, i32> {
        let mut st = self.shared.lock();
        // A slot may disappear when the process restarts. Report it once,
        // not on every reactor poll.
        let Some(s) = st.slot_of(self.id) else {
            return if !self.terminal_errors || std::mem::replace(&mut self.fault_reported, true) {
                Ok(Polled::default())
            } else {
                Err(libc::EPIPE)
            };
        };
        if let Some(err) = s.fault {
            return if std::mem::replace(&mut self.fault_reported, true) { Ok(Polled::default()) } else { Err(err) };
        }
        if let Some(c) = s.ring.pop_front() {
            if c.bytes.len() > buf.len() {
                if self.terminal_errors {
                    s.fail(libc::ENOSPC);
                    self.fault_reported = true;
                }
                return Err(libc::ENOSPC);
            }
            buf[..c.bytes.len()].copy_from_slice(&c.bytes);
            // Old native helpers can set EOS on the last nonempty packet and send
            // ENC_MSG_EOS separately. Only the latter terminates a native drain.
            return Ok(Polled { bytes: c.bytes.len(), key: c.key, pts_us: c.pts, eos: c.eos && !self.terminal_errors });
        }
        if s.got_eos {
            s.got_eos = false;
            return Ok(Polled { eos: true, ..Polled::default() });
        }
        Ok(Polled::default())
    }
}

impl Drop for HelperSession {
    fn drop(&mut self) {
        let alive = {
            let mut st = self.shared.lock();
            if let Some(r) = st.raw.as_mut().filter(|r| r.owner == self.id) {
                r.arena.abort_reserved(self.id);
                r.closing = true;
            }
            st.alive() && st.slots.iter().any(|s| s.used && s.id == self.id)
        };
        if alive {
            let sent = self.shared.send(EncMsg::new(ENC_MSG_CLOSE, self.id), &[]);
            if self.raw_input && sent.is_err() {
                self.shared.kill_if_alive("did not take a raw encoder close");
            }
        }
        if let Some(s) = self.shared.lock().slot_of(self.id) {
            *s = Slot::default();
        }
        self.shared.cond.notify_all();
    }
}

#[cfg(test)]
mod failure_tests {
    use super::*;

    fn shared() -> Arc<Shared> {
        HelperBackend::new("unused-in-this-fixture").shared.clone()
    }

    fn connected_peer() -> (Arc<Shared>, UnixStream) {
        let shared = shared();
        let (host, peer) = UnixStream::pair().unwrap();
        *lock(&shared.writer) = Some(host);
        shared.lock().started = true;
        (shared, peer)
    }

    fn native_slot(id: u32) -> Slot {
        Slot { used: true, id, open_ok: true, terminal_errors: true, ..Default::default() }
    }

    fn raw(owner: u32, closing: bool) -> RawInput {
        RawInput { owner, fps: 60, ready: true, closing, arena: raw_arena::Writer::create().unwrap() }
    }

    fn accept_offer(peer: UnixStream, shared: &Shared, id: u32) {
        let mut offer = EncMsg::default();
        let got = xh_core::fd::recv_with_fds(peer.as_fd(), offer.as_bytes_mut(), 2, libc::MSG_WAITALL).unwrap();
        assert_eq!(offer, EncMsg::new(ENC_MSG_RAW_OFFER, id));
        assert_eq!((got.length, got.fds.len(), got.truncated), (offer.as_bytes().len(), 1, false));
        let _reader = raw_arena::Reader::attach(got.fds.into_iter().next().unwrap()).unwrap();
        assert!(Shared::raw_reply(&mut shared.lock(), EncMsg { a: 1, ..EncMsg::new(ENC_MSG_RAW_READY, id) }));
        shared.cond.notify_all();
    }

    fn wait_eos(shared: &Shared, id: u32) {
        let (mut st, _) = shared
            .cond
            .wait_timeout_while(shared.lock(), Duration::from_secs(1), |st| !st.slot_of(id).unwrap().got_eos)
            .unwrap();
        assert!(st.slot_of(id).unwrap().got_eos);
    }

    fn coded(pts: i64) -> Coded {
        Coded { bytes: vec![1, 2, 3], pts, key: false, eos: false }
    }

    #[test]
    fn raw_partial_fault_and_drop_retire_without_a_descriptor() {
        let (shared, mut peer) = connected_peer();
        {
            let mut st = shared.lock();
            st.slots[0] = native_slot(7);
            st.raw = Some(raw(7, false));
        }
        let mut session = HelperSession::new(&shared, 7, Coding::Eight, true);
        session.raw_input = true;
        assert!(session.begin_direct_input(raw_arena::FRAME_BYTES, &[1, 2]));
        shared.lock().slot_of(7).unwrap().fault = Some(libc::EAGAIN);
        assert_eq!(
            session.read_direct_input(&mut |_| panic!("terminal fault must not read guest socket")).unwrap_err().kind(),
            std::io::ErrorKind::BrokenPipe
        );
        assert_eq!(session.finish_direct_input(1, false), Err(libc::EAGAIN));
        {
            let mut st = shared.lock();
            assert!(st.raw.as_ref().unwrap().arena.all_released());
            st.slot_of(7).unwrap().fault = None;
        }
        assert!(session.begin_direct_input(raw_arena::FRAME_BYTES, &[7]));
        drop(session);
        assert_eq!(EncMsg::receive(&mut peer).unwrap(), EncMsg::new(ENC_MSG_CLOSE, 7));
        let mut st = shared.lock();
        let arena = &st.raw.as_ref().unwrap().arena;
        assert!(arena.all_released());
        assert_eq!((arena.sent, arena.direct_aborted), (0, 2));
        assert!(Shared::raw_reply(&mut st, EncMsg::new(ENC_MSG_RAW_CLOSED, 7)));
        assert!(st.raw.is_none());
    }

    #[test]
    fn uhd24_30_require_rate_specific_open_reply_even_with_legacy_raw1_hello() {
        for (fps, tag, other_fps) in [(24, ENC_OPEN_REPLY_RAW_UHD24, 30), (30, ENC_OPEN_REPLY_RAW_UHD30, 24)] {
            check_rate_specific_open_reply(fps, tag, other_fps);
        }
    }

    fn check_rate_specific_open_reply(fps: u32, tag: u32, other_fps: u32) {
        let (shared, mut peer) = connected_peer();
        let reply = EncMsg { a: 1, ..EncMsg::new(ENC_MSG_OPEN_REPLY, 8) };
        {
            let mut st = shared.lock();
            st.raw_capable = true; // RAW1 HELLO from the old UHD60-only helper.
            st.slots[0] = Slot { used: true, id: 8, terminal_errors: true, ..Default::default() };
            st.slots[0].note_open_reply(reply);
        }
        assert_eq!(shared.offer_raw(8, fps), Ok(false));
        assert!(shared.lock().raw.is_none());
        // A successful OPEN from this old helper remains compatible with ordinary FEED.
        let mut enc = HelperSession::new(&shared, 8, Coding::Eight, true);
        let data = vec![0; 32];
        enc.feed(&data, 29, true).unwrap();
        let m = EncMsg::receive(&mut peer).unwrap();
        assert_eq!((m.type_, m.session, m.pts, m.a, m.len), (ENC_MSG_FEED, 8, 29, 1, 32));
        let mut body = [255; 32];
        std::io::Read::read_exact(&mut peer, &mut body).unwrap();
        assert_eq!(body, [0; 32]);
        drop(enc);
        assert_eq!(EncMsg::receive(&mut peer).unwrap(), EncMsg::new(ENC_MSG_CLOSE, 8));
        assert!(shared.lock().raw.is_none());

        // Exact affirmative tag on a new native open, not a stale copy of the old reply.
        let yes = EncMsg { a: 1, c: tag, ..EncMsg::new(ENC_MSG_OPEN_REPLY, 9) };
        for bad in [
            EncMsg { a: 0, ..yes },
            EncMsg { len: 1, ..yes },
            EncMsg { pts: 1, ..yes },
            EncMsg { c: tag ^ 1, ..yes },
            EncMsg { session: 8, ..yes },
        ] {
            let mut st = shared.lock();
            let mut slot = Slot { used: true, id: 9, terminal_errors: true, ..Default::default() };
            slot.note_open_reply(bad);
            assert_eq!(slot.raw_open_fps, None);
            st.slots[0] = slot;
        }
        assert_eq!(shared.offer_raw(9, fps), Ok(false));
        {
            let mut slot = Slot { used: true, id: 9, ..Default::default() };
            slot.note_open_reply(yes);
            assert_eq!(slot.raw_open_fps, None, "hosted session may not opt in");
            slot = Slot { used: true, id: 9, terminal_errors: true, ..Default::default() };
            slot.note_open_reply(yes);
            assert_eq!(slot.raw_open_fps, Some(fps));
            // The tag alone without RAW1 HELLO still cannot request an arena.
            let mut st = shared.lock();
            st.slots[0] = slot;
            st.raw_capable = false;
        }
        assert_eq!(shared.offer_raw(9, fps), Ok(false));
        shared.lock().raw_capable = true;
        assert_eq!(shared.offer_raw(9, other_fps), Ok(false), "wrong rate tag must not authorize an offer");
        let worker = shared.clone();
        let t = std::thread::spawn(move || accept_offer(peer, &worker, 9));
        assert_eq!(shared.offer_raw(9, fps), Ok(true));
        t.join().unwrap();
        assert_eq!(shared.lock().raw.as_ref().unwrap().fps, fps);
    }

    #[test]
    fn raw_close_then_new_offer_waits_for_exact_retirement_and_old_peer_declines() {
        let (shared, peer) = connected_peer();
        {
            let mut st = shared.lock();
            st.slots[0] = Slot { used: true, id: 8, open_ok: true, ..Default::default() };
            assert!(!st.raw_capable);
        }
        assert_eq!(shared.offer_raw(8, 60), Ok(false)); // old helper, no offer or allocation
        {
            let mut st = shared.lock();
            st.raw_capable = true;
            st.raw = Some(raw(7, true));
        }
        let worker = shared.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(15));
            {
                let mut st = worker.lock();
                assert!(Shared::raw_reply(&mut st, EncMsg::new(ENC_MSG_RAW_CLOSED, 7)));
                worker.cond.notify_all();
            }
            accept_offer(peer, &worker, 8);
        });
        assert_eq!(shared.offer_raw(8, 60), Ok(true));
        t.join().unwrap();
        let mut st = shared.lock();
        assert_eq!(st.raw.as_ref().unwrap().owner, 8);
        assert!(!Shared::raw_reply(&mut st, EncMsg::new(ENC_MSG_RAW_CLOSED, 7)));
    }

    #[test]
    fn raw_wait_released_on_helper_death_and_wrong_release_never_reclaims() {
        let shared = shared();
        let data = vec![0xa5; raw_arena::FRAME_BYTES];
        {
            let mut st = shared.lock();
            st.started = true;
            st.raw_capable = true;
            st.slots[0] = native_slot(9);
            let mut arena = raw_arena::Writer::create().unwrap();
            let tokens: Vec<_> = (0..raw_arena::SLOTS).map(|_| arena.stage(9, &data).unwrap()).collect();
            st.raw = Some(RawInput { owner: 9, fps: 60, ready: true, closing: false, arena });
            assert!(!Shared::raw_reply(
                &mut st,
                EncMsg { a: tokens[0].slot, b: tokens[0].sequence + 1, ..EncMsg::new(ENC_MSG_RAW_RELEASE, 9) }
            ));
            assert!(!st.raw.as_ref().unwrap().arena.has_free());
        }
        let worker = shared.clone();
        let t = std::thread::spawn(move || worker.feed_raw(9, &data, 123, false));
        std::thread::sleep(Duration::from_millis(15));
        {
            let mut st = shared.lock();
            st.gone = true;
            st.raw = None;
            shared.cond.notify_all();
        }
        assert_eq!(t.join().unwrap(), Err(libc::EPIPE));
    }

    #[test]
    fn overflow_is_one_terminal_fault_and_never_continues_partial_picture_stream() {
        let shared = shared();
        let mut session = HelperSession::new(&shared, 9, Coding::Eight, true);
        let mut other = HelperSession::new(&shared, 10, Coding::Eight, true);
        let mut buf = [0u8; 16];
        {
            let mut st = shared.lock();
            st.slots[0] = native_slot(9);
            st.slots[1] = native_slot(10);
            let s = st.slot_of(9).unwrap();
            for i in 0..HELPER_CODED_RING {
                assert!(s.push_coded(coded(i as i64)).is_ok());
            }
            assert_eq!(s.push_coded(coded(100)), Err(libc::ENOBUFS));
            assert!(s.ring.is_empty());
            assert_eq!(s.push_coded(coded(101)), Err(libc::ENOBUFS));
            assert!(!s.fail(libc::EIO)); // first fault, not the unrelated later one
            assert!(st.slot_of(10).unwrap().push_coded(coded(42)).is_ok());
        }
        assert_eq!(session.poll(&mut buf), Err(libc::ENOBUFS));
        assert_eq!(session.poll(&mut buf), Ok(Polled::default()));
        assert_eq!(session.feed(&[], 0, false), Err(libc::ENOBUFS)); // no helper socket exists, sticky error before I/O
        assert_eq!(session.drain(), Err(libc::ENOBUFS));
        assert_eq!(other.poll(&mut buf), Ok(Polled { bytes: 3, pts_us: 42, ..Polled::default() }));
    }

    #[test]
    fn legacy_hosted_overflow_retains_existing_queue_and_does_not_fault() {
        let mut slot = Slot::default();
        for i in 0..HELPER_CODED_RING {
            assert_eq!(slot.push_coded(coded(i as i64)), Ok(true));
        }
        assert_eq!(slot.push_coded(coded(100)), Ok(false));
        assert_eq!(slot.fault, None);
        assert_eq!(slot.ring.pop_front().unwrap().pts, 0);
        assert_eq!(slot.push_coded(coded(101)), Ok(true));
        assert_eq!(slot.ring.back().unwrap().pts, 101);
    }
    #[test]
    fn native_helper_drain_reports_one_terminal_for_old_and_new_peers() {
        let (shared, mut peer) = connected_peer();
        peer.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        let host = lock(&shared.writer).as_ref().unwrap().try_clone().unwrap();
        shared.lock().slots[0] = native_slot(7);
        let rx = shared.clone();
        let t = std::thread::spawn(move || rx.receive(host));
        let session_for = |id| HelperSession::new(&shared, id, Coding::Eight, true);
        let mut session = session_for(7);
        let mut check_drain = |session: &mut HelperSession, pts, flags| {
            let id = session.id;
            session.drain().unwrap();
            assert_eq!(EncMsg::receive(&mut peer).unwrap(), EncMsg::new(ENC_MSG_DRAIN, id));
            EncMsg { pts, a: flags, ..EncMsg::new(ENC_MSG_CODED, id) }.send(&mut peer, &[0, 0, 1, 0x65]).unwrap();
            EncMsg::new(ENC_MSG_EOS, id).send(&mut peer, &[]).unwrap();
            wait_eos(&shared, id);
            let mut sample = [0; 8];
            assert_eq!(session.poll(&mut sample), Ok(Polled { bytes: 4, key: true, pts_us: pts, eos: false }));
            assert_eq!(&sample[..4], &[0, 0, 1, 0x65]);
            assert_eq!(session.poll(&mut sample), Ok(Polled { eos: true, ..Polled::default() }));
            assert_eq!(session.poll(&mut sample), Ok(Polled::default()));
        };
        check_drain(&mut session, 123, 3);
        check_drain(&mut session, 456, 1);
        drop(session);
        assert_eq!(EncMsg::receive(&mut peer).unwrap(), EncMsg::new(ENC_MSG_CLOSE, 7));
        shared.lock().slots[0] = native_slot(8);
        let mut next = session_for(8);
        EncMsg::new(ENC_MSG_EOS, 7).send(&mut peer, &[]).unwrap();
        next.drain().unwrap();
        assert_eq!(EncMsg::receive(&mut peer).unwrap(), EncMsg::new(ENC_MSG_DRAIN, 8));
        EncMsg::new(ENC_MSG_EOS, 8).send(&mut peer, &[]).unwrap();
        wait_eos(&shared, 8);
        assert_eq!(next.poll(&mut [0; 8]), Ok(Polled { eos: true, ..Polled::default() }));
        assert_eq!(next.poll(&mut [0; 8]), Ok(Polled::default()));
        drop(next);
        assert_eq!(EncMsg::receive(&mut peer).unwrap(), EncMsg::new(ENC_MSG_CLOSE, 8));
        drop(peer);
        t.join().unwrap();
    }

    #[test]
    fn terminal_helper_error_reaches_waiter_once_and_cannot_clear_on_late_eos() {
        let shared = shared();
        let mut session = HelperSession::new(&shared, 5, Coding::Eight, true);
        {
            let mut st = shared.lock();
            st.slots[0] = native_slot(5);
            let s = st.slot_of(5).unwrap();
            assert!(s.push_coded(coded(3)).is_ok());
            assert!(s.fail(libc::EAGAIN));
            assert_eq!(s.push_coded(coded(4)), Err(libc::EAGAIN));
            // EOS arriving after error is ignored by the receive path; even a
            // stale flag cannot mask the terminal error reported by poll().
            s.got_eos = true;
        }
        assert_eq!(session.poll(&mut [0; 8]), Err(libc::EAGAIN));
        assert_eq!(session.poll(&mut [0; 8]), Ok(Polled::default()));
        shared.lock().slots[0] = Slot::default();
        assert_eq!(session.poll(&mut [0; 8]), Ok(Polled::default()));
    }
}
