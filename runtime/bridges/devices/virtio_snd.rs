// SPDX-License-Identifier: MIT
//! virtio-snd (VirtIO 1.2, 5.14) for the guest's speaker and microphone (C: devices/virtio_snd.c), as UniXNU-droidvm's
//! DroidVMVirtioSnd.c drives it: stream 0 is the output (48 kHz S16 stereo), stream 1 the input (48 kHz S16 mono),
//! periods of 240 frames. Queues: 0 control, 1 event (unused), 2 transmit, 3 receive. Output periods go to the backend
//! as they arrive (the guest's audio engine paces them); a capture thread fills the receive buffers the guest has
//! posted with what the backend recorded, or, once the guest gave it the Mic engine's ring (vendor request 0x4f01,
//! fix-mic-ring), writes each period straight into that ring at its place on the device clock.

use super::virtio_net::config_word;
use crate::audio::AudioBackend;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};
use xh_core::bytes::le;
use xh_core::virtio::{self, Device, Info, Viov, Virtio};

const Q_CONTROL: u32 = 0;
const Q_EVENT: u32 = 1;
const Q_TX: u32 = 2;
const Q_RX: u32 = 3;
const R_PCM_INFO: u32 = 0x0100;
const R_PCM_SET_PARAMS: u32 = 0x0101;
const R_PCM_PREPARE: u32 = 0x0102;
const R_PCM_RELEASE: u32 = 0x0103;
const R_PCM_START: u32 = 0x0104;
const R_PCM_STOP: u32 = 0x0105;
const S_OK: u32 = 0x8000;
const S_BAD_MSG: u32 = 0x8001;
const S_NOT_SUPP: u32 = 0x8002;
const S_IO_ERR: u32 = 0x8003;
const FMT_S16: u8 = 5;
const RATE_48000: u8 = 7;
const D_OUTPUT: usize = 0;
const D_INPUT: usize = 1;
const PERIOD_FRAMES: usize = 240;
/// struct virtio_snd_pcm_info: hda_fn_nid, features (u32), formats, rates (u64), direction, channels_min/max, padding[5].
const PCM_INFO: u32 = 32;
/// struct virtio_snd_pcm_set_params: code, stream_id, buffer_bytes, period_bytes, features, channels, format, rate.
const SET_PARAMS: usize = 24;

/// The device's state.
pub struct SndDevice {
    backend: Arc<dyn AudioBackend>,
    running: [AtomicBool; 2],
    channels: [Cell<u8>; 2],
    /// Counts the capture threads: one sees a newer number and ends (a stop does not wait for it: the transport's
    /// lock, which the stop holds, is what it may be waiting on).
    capture_gen: Arc<AtomicU32>,
    capture: RefCell<Option<std::thread::JoinHandle<()>>>,
    me: RefCell<Weak<Virtio<SndDevice>>>,
    pub tx_periods: AtomicU64,
    pub rx_periods: AtomicU64,
    pub rx_dropped: AtomicU64,
    /// The microphone's periods recorded while the guest had no free receive buffer, oldest first (fix-mic-gaps).
    backlog: RefCell<VecDeque<[i16; PERIOD_FRAMES]>>,
    /// The capture's counters since its last 10 s line, and since it started (less those).
    stats: Cell<CaptureStats>,
    total: Cell<CaptureStats>,
    /// When the guest last posted a receive buffer, and since when it has taken periods steadily with periods held
    /// (fix-mic-gaps: a backlog it does not drain is latency, not a stall's sound).
    last_kick: Cell<Option<Instant>>,
    steady_since: Cell<Option<Instant>>,
    /// fix-mic-ring: iOS's ring, when the guest gave it (CAPTURE_RING after START; gone at STOP and START).
    ring: RefCell<Option<HostRing>>,
}

/// The microphone's periods the guest had no receive buffer for, held for it (fix-mic-gaps, 2026-12-12): at most this
/// many (500 ms). DroidVMVirtioSnd.c posts 16 receive buffers (80 ms) and its engine (DroidVMAudio.cpp `run`) takes one
/// per 5 ms on its own clock, catching up period by period after a stall, each taken buffer posted again at once. A
/// guest stall longer than the posted buffers dropped the periods recorded meanwhile ("with no free buffer"), and the
/// catch-up then found no buffer filled and wrote silence: the 30-140 ms silent gaps of every recording. Held here, the
/// periods go into each buffer the guest posts again (the kick, on its vCPU, before the engine's next period), so the
/// catch-up reads the stall's sound in order. Past 500 ms the oldest held period is dropped (counted).
const BACKLOG_PERIODS: usize = 100;
/// No receive buffer posted for this long: the guest was stalled (its engine posts one each 5 ms period).
const STALL: Duration = Duration::from_millis(20);
/// Periods held while the guest takes one per period for this long are lead, not a stall's: dropped (trim_backlog).
const TRIM_AFTER: Duration = Duration::from_millis(250);

/// fix-mic-ring (2026-12-12): the vendor control requests of DroidVMVirtioSnd.c as OneiOS stages it
/// (tools/oneios-tool/crates/oneios-kernel/src/staged/audio.rs, TRANSPORT). CAPTURE_RING gives xnuhost the Mic
/// engine's ring (guest physical segments), its length and input safety offset, and the device clock's position at the
/// request; from then on the capture thread writes each recorded period straight into iOS's ring at its place on the
/// device clock, and no guest thread is in the microphone's path. CAPTURE_GAIN: iOS's input volume (Q16).
const R_ONEIOS_CAPTURE_RING: u32 = 0x4f01;
const R_ONEIOS_CAPTURE_GAIN: u32 = 0x4f02;
/// CAPTURE_RING: code, stream, ring frames, segments, position (u64), gain, safety; then segments x {pa, bytes} (u64).
const RING_HEADER: usize = 32;
const RING_SEGMENTS: usize = 8;
/// The control request's most bytes (CAPTURE_RING with all its segments).
const CONTROL_REQUEST: usize = RING_HEADER + RING_SEGMENTS * 16;
/// How far ahead of the device clock a period is first written (40 ms): the helper's 20 ms bursts plus the host's
/// jitter. A period that arrives after iOS has read its place moves the stream to the clock again (a late slip) and
/// the lead grows by [`LEAD_STEP`] (at most the ring allows).
const LEAD_START: u64 = 1920;
const LEAD_STEP: u64 = 480;
/// The most frames of the HAL's I/O buffer (DroidVMAudio.cpp: 0.375 of the ring, at most 4096).
const IOBUF_MAX: u64 = 4096;

/// The Mic engine's ring as xnuhost writes it (fix-mic-ring). Positions are device frames since the engine's start
/// (iOS's sample time); the device clock is the guest's absolute time, whose counter CLOCK_MONOTONIC_RAW also counts.
struct HostRing {
    /// The ring's bytes in guest RAM, in order (host address, bytes).
    segs: Vec<(NonNull<u8>, usize)>,
    frames: u64,
    safety: u64,
    /// CLOCK_MONOTONIC_RAW (ns) at the request, and the device clock's position then.
    origin_ns: u64,
    origin_pos: u64,
    /// iOS's input volume, Q16 (65536: as recorded).
    gain: u32,
    /// Where the next period goes; None until the first.
    next: Option<u64>,
    /// Frames from here on still hold the last ring's audio (stale): zeroed ahead of the writes, so a gap is silence.
    zeroed_to: u64,
    lead: u64,
    max_ahead: u64,
}

// SAFETY: the segments are guest RAM, mapped for the session; HostRing is reached only under the device's lock.
unsafe impl Send for HostRing {}

/// CLOCK_MONOTONIC_RAW in ns: the counter the guest's absolute time is (no NTP slew).
fn raw_ns() -> u64 {
    let ts = xh_core::time::now(libc::CLOCK_MONOTONIC_RAW);
    ts.tv_sec as u64 * 1_000_000_000 + ts.tv_nsec as u64
}

impl HostRing {
    /// From a CAPTURE_RING request (`req`, `len` bytes); Err: the status to answer.
    fn from_request(req: &[u8], len: usize, now_ns: u64) -> Result<HostRing, u32> {
        if len < RING_HEADER {
            return Err(S_BAD_MSG);
        }
        let (frames, count) = (u64::from(le::u32(req, 8)), le::u32(req, 12) as usize);
        let (position, gain, safety) = (le::u64(req, 16), le::u32(req, 24), u64::from(le::u32(req, 28)));
        if count == 0 || count > RING_SEGMENTS || len < RING_HEADER + count * 16 || !(960..=1 << 20).contains(&frames) {
            return Err(S_BAD_MSG);
        }
        let mut segs = Vec::with_capacity(count);
        let mut bytes = 0u64;
        for i in 0..count {
            let (pa, n) = (le::u64(req, RING_HEADER + 16 * i), le::u64(req, RING_HEADER + 16 * i + 8));
            let host = (n != 0 && n % 2 == 0).then(|| xh_core::hooks::ram(pa, n)).flatten().ok_or(S_BAD_MSG)?;
            segs.push((host, n as usize));
            bytes += n;
        }
        let iobuf = (frames * 3 / 8).min(IOBUF_MAX);
        let max_ahead = frames.saturating_sub(safety + iobuf + 2 * PERIOD_FRAMES as u64);
        // the ring must hold the lead, a burst and the HAL's reads of the last cycle
        if bytes < frames * 2 || max_ahead < LEAD_START + 4 * PERIOD_FRAMES as u64 {
            return Err(S_BAD_MSG);
        }
        Ok(HostRing {
            segs,
            frames,
            safety,
            origin_ns: now_ns,
            origin_pos: position,
            gain: gain.min(65536),
            next: None,
            zeroed_to: 0,
            lead: LEAD_START,
            max_ahead,
        })
    }

    /// The device clock's position at `now_ns`.
    fn clock(&self, now_ns: u64) -> u64 {
        self.origin_pos + (u128::from(now_ns.saturating_sub(self.origin_ns)) * 48_000 / 1_000_000_000) as u64
    }

    /// `n` frames at position `p` (around the ring's end and across its segments): `pcm`'s at the gain, or zeros.
    fn copy_in(&self, mut p: u64, pcm: Option<&[i16]>, n: u64) {
        let mut done = 0usize;
        let n = n.min(self.frames) as usize;
        let mut tmp = [0i16; PERIOD_FRAMES];
        while done < n {
            let mut off = (p % self.frames) as usize * 2;
            let run = (n - done).min((self.frames - p % self.frames) as usize).min(PERIOD_FRAMES);
            match pcm {
                Some(s) => {
                    for (t, &v) in tmp[..run].iter_mut().zip(&s[done..done + run]) {
                        *t = ((i32::from(v) * self.gain as i32) >> 16).clamp(-32768, 32767) as i16;
                    }
                }
                None => tmp[..run].fill(0),
            }
            let src = &tmp[..run];
            // SAFETY: plain i16s viewed as their bytes.
            let mut bytes = unsafe { std::slice::from_raw_parts(src.as_ptr().cast::<u8>(), run * 2) };
            for &(base, len) in &self.segs {
                if bytes.is_empty() {
                    break;
                }
                if off >= len {
                    off -= len;
                    continue;
                }
                let k = bytes.len().min(len - off);
                // SAFETY: [off, off + k) is inside this segment of guest RAM (hooks::ram checked it at the request);
                // the guest's readers (iOS's HAL) take the bytes as they are.
                unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), base.as_ptr().add(off), k) };
                bytes = &bytes[k..];
                off = 0;
            }
            done += run;
            p += run as u64;
        }
    }

    /// One recorded period, at `now_ns`: into its place, a lead ahead of the device clock; a period whose place iOS
    /// has read already (late) or that runs too far ahead (early: a burst after a host stall, clock drift) moves the
    /// stream back to the lead. Then the stale frames past it are zeroed up to where iOS still reads the last cycle.
    fn put(&mut self, pcm: &[i16; PERIOD_FRAMES], now_ns: u64, s: &mut CaptureStats) {
        let c = self.clock(now_ns);
        let period = PERIOD_FRAMES as u64;
        let mut next = match self.next {
            None => {
                self.zeroed_to = c + self.lead;
                c + self.lead
            }
            Some(n) => n,
        };
        let ahead = next as i64 - c as i64;
        if self.next.is_some() && ahead < -(self.safety as i64) {
            self.lead = (self.lead + LEAD_STEP).min(self.max_ahead - 4 * period);
            let to = c + self.lead;
            s.late += 1;
            s.gap_frames += to - next;
            let from = next.max(self.zeroed_to);
            if to > from {
                self.copy_in(from, None, to - from);
            }
            self.zeroed_to = self.zeroed_to.max(to);
            next = to;
        } else if ahead > self.max_ahead as i64 {
            let to = c + self.lead;
            s.early += 1;
            s.early_frames += next - to;
            next = to;
        }
        let ahead = next as i64 - c as i64;
        if s.ring_periods == 0 || ahead < s.ahead_min {
            s.ahead_min = ahead;
        }
        if s.ring_periods == 0 || ahead > s.ahead_max {
            s.ahead_max = ahead;
        }
        s.ring_periods += 1;
        s.lead = self.lead;
        self.copy_in(next, Some(pcm), period);
        next += period;
        self.next = Some(next);
        // the last cycle's frames iOS has read: (place - ring) behind its read start (clock - safety - I/O buffer)
        let limit = (c + self.frames).saturating_sub(self.safety + (self.frames * 3 / 8).min(IOBUF_MAX) + period);
        self.zeroed_to = self.zeroed_to.max(next);
        if limit > self.zeroed_to {
            self.copy_in(self.zeroed_to, None, limit - self.zeroed_to);
            self.zeroed_to = limit;
        }
    }
}

/// The capture's counters for its 10 s line (and the line when it ends).
#[derive(Default, Clone, Copy)]
struct CaptureStats {
    /// Periods put into a receive buffer.
    given: u64,
    /// Of them, periods that had waited in the backlog (the guest had no free buffer when they were recorded).
    from_backlog: u64,
    /// Periods recorded while the guest had no free buffer (held in the backlog).
    held: u64,
    /// Periods dropped: the backlog was full.
    dropped: u64,
    /// Periods dropped: held while the guest took its periods steadily for 250 ms (its buffers all full: lead, not a
    /// stall).
    trimmed: u64,
    /// The backlog's most periods.
    peak: usize,
    /// fix-mic-ring: periods xnuhost wrote into iOS's ring itself.
    ring_periods: u64,
    /// Late slips (a period arrived after iOS had read its place) and the frames of silence they left.
    late: u64,
    gap_frames: u64,
    /// Early slips (periods too far ahead of the clock) and the frames they took back.
    early: u64,
    early_frames: u64,
    /// How far ahead of the device clock the periods went (frames), and the lead at the last one.
    ahead_min: i64,
    ahead_max: i64,
    lead: u64,
}

impl CaptureStats {
    /// `self` with `s`'s counts added (the ring's lead: the latest).
    fn plus(mut self, s: &CaptureStats) -> CaptureStats {
        self.given += s.given;
        self.from_backlog += s.from_backlog;
        self.held += s.held;
        self.dropped += s.dropped;
        self.trimmed += s.trimmed;
        self.peak = self.peak.max(s.peak);
        if s.ring_periods != 0 {
            let first = self.ring_periods == 0;
            self.ahead_min = if first { s.ahead_min } else { self.ahead_min.min(s.ahead_min) };
            self.ahead_max = if first { s.ahead_max } else { self.ahead_max.max(s.ahead_max) };
            self.lead = s.lead;
        }
        self.ring_periods += s.ring_periods;
        self.late += s.late;
        self.gap_frames += s.gap_frames;
        self.early += s.early;
        self.early_frames += s.early_frames;
        self
    }

    /// The ring's part of a line (fix-mic-ring), empty when xnuhost wrote no period into iOS's ring.
    fn ring_text(&self) -> String {
        if self.ring_periods == 0 {
            return String::new();
        }
        format!(
            "; {} periods written into iOS's ring by xnuhost (fix-mic-ring: no guest thread in the path), lead {} ms, {}..{} ms ahead of the device clock, {} late ({} ms of silence: arrived after iOS read their place), {} early ({} ms taken back to stay on the clock)",
            self.ring_periods,
            self.lead / 48,
            self.ahead_min / 48,
            self.ahead_max / 48,
            self.late,
            self.gap_frames / 48,
            self.early,
            self.early_frames / 48
        )
    }
}

/// The capture thread: a full period from the backend into each receive buffer the guest posted, with one line when it ends (fix-mic-open-thread, 2026-12-06; stays on, one line a recording): why
/// it ended, the periods it gave the guest, those it had to hold or drop, and how long it ran; and while it runs a
/// line every 10 s (fix-mic-gaps, 2026-12-12; stays on, only while the microphone records): the periods held for a
/// guest with no free buffer and those dropped, the cause of a silent gap in the recording. S24 Ultra Boot 15b had
/// no line of xnuhost's side of a recording: the guest saw 0 receive periods while the helper had sent 308.
fn capture(weak: Weak<Virtio<SndDevice>>, backend: Arc<dyn AudioBackend>, gen: Arc<AtomicU32>, mine: u32) {
    let t0 = Instant::now();
    let mut reads = 0u64;
    let why = capture_loop(&weak, &*backend, &gen, mine, &mut reads);
    let s = weak.upgrade().map(|dev| dev.lock().take_stats(true)).unwrap_or_default();
    crate::br_info!(
        "virtio-snd: microphone capture ended ({why}) after {:.1} s: {} periods through the receive queue ({} held for a guest with no free buffer, {} given late from the backlog, peak {} ms), {} dropped (backlog over {} ms), {} trimmed (held 250 ms behind 16 full buffers), {reads} reads from the helper{}",
        t0.elapsed().as_secs_f64(),
        s.given,
        s.held,
        s.from_backlog,
        s.peak * 5,
        s.dropped,
        BACKLOG_PERIODS * 5,
        s.trimmed,
        s.ring_text()
    );
}

fn capture_loop(
    weak: &Weak<Virtio<SndDevice>>,
    backend: &dyn AudioBackend,
    gen: &AtomicU32,
    mine: u32,
    reads: &mut u64,
) -> &'static str {
    let mut pcm = [0i16; PERIOD_FRAMES];
    let mut have = 0usize;
    let mut last_line = Instant::now();
    loop {
        // The backend blocks until frames are recorded (or returns 0 on poll timeout / -EPIPE on helper exit).
        let got = backend.read(&mut pcm[have..]);
        if got > 0 {
            *reads += 1;
        }
        let Some(dev) = weak.upgrade() else { return "the device is gone" };
        let g = dev.lock();
        if gen.load(Ordering::Acquire) != mine || !g.running[D_INPUT].load(Ordering::Acquire) {
            return "the guest stopped it";
        }
        if got == -libc::EPIPE {
            return "the helper closed its socket";
        }
        if last_line.elapsed() >= Duration::from_secs(10) {
            last_line = Instant::now();
            let s = g.take_stats(false);
            crate::br_info!(
                "virtio-snd: microphone 10 s: {} periods through the receive queue, {} held for a guest with no free buffer ({} given late from the backlog, peak {} ms, {} ms held now), {} dropped (backlog over {} ms), {} trimmed (held 250 ms behind 16 full buffers){}",
                s.given,
                s.held,
                s.from_backlog,
                s.peak * 5,
                g.backlog.borrow().len() * 5,
                s.dropped,
                BACKLOG_PERIODS * 5,
                s.trimmed,
                s.ring_text()
            );
        }
        if got <= 0 {
            drop(g);
            drop(dev);
            if got < 0 {
                std::thread::sleep(Duration::from_millis(5));
            }
            continue;
        }
        have += (got as usize).min(PERIOD_FRAMES - have);
        if have < PERIOD_FRAMES {
            continue; // accumulate a complete 240-frame period instead of zero-padding gaps
        }
        have = 0;
        g.capture_period(&dev, &pcm);
    }
}

impl SndDevice {
    /// One recorded period for the guest: into iOS's ring when the guest gave it (fix-mic-ring); else into the next
    /// receive buffer it posted, behind the periods held before it, held when it posted none (fix-mic-gaps).
    fn capture_period(&self, dev: &Virtio<SndDevice>, pcm: &[i16; PERIOD_FRAMES]) {
        if let Some(ring) = self.ring.borrow_mut().as_mut() {
            // fix-mic-ring: straight into iOS's ring, at its place on the device clock
            let mut s = self.stats.get();
            ring.put(pcm, raw_ns(), &mut s);
            self.stats.set(s);
            self.rx_periods.fetch_add(1, Ordering::Relaxed);
            return;
        }
        let mut backlog = self.backlog.borrow_mut();
        if backlog.is_empty() && self.fill_rx(dev, pcm) {
            drop(backlog);
            self.stats.set(CaptureStats { given: self.stats.get().given + 1, ..self.stats.get() });
            return;
        }
        let mut s = self.stats.get();
        s.held += 1;
        if backlog.len() >= BACKLOG_PERIODS {
            backlog.pop_front();
            s.dropped += 1;
            self.rx_dropped.fetch_add(1, Ordering::Relaxed);
        }
        backlog.push_back(*pcm);
        s.peak = s.peak.max(backlog.len());
        self.stats.set(s);
        drop(backlog);
        self.drain_backlog(dev);
    }

    /// The held periods, oldest first, into the receive buffers the guest has posted (the capture thread, and the
    /// guest's kick of the receive queue as its engine takes a period and posts the buffer again).
    fn drain_backlog(&self, dev: &Virtio<SndDevice>) {
        if !self.running[D_INPUT].load(Ordering::Acquire) {
            return;
        }
        let mut backlog = self.backlog.borrow_mut();
        let mut s = self.stats.get();
        while let Some(pcm) = backlog.front() {
            if !self.fill_rx(dev, pcm) {
                break;
            }
            backlog.pop_front();
            s.given += 1;
            s.from_backlog += 1;
        }
        self.stats.set(s);
    }

    /// After the guest posted buffers: periods still held while it takes one per period for [`TRIM_AFTER`] are not a
    /// stall's (a catch-up drains them at once) but lead the guest's 16 full buffers already give (the helper's
    /// bursts, a host-side delay the engine wrote silence for): dropped, so the recording's latency stays where it
    /// was before the backlog (at most the 16 buffers, 80 ms).
    fn trim_backlog(&self, now: Instant, resumed: bool) {
        let mut backlog = self.backlog.borrow_mut();
        if backlog.is_empty() {
            self.steady_since.set(None);
            return;
        }
        let Some(since) = self.steady_since.get().filter(|_| !resumed) else {
            self.steady_since.set(Some(now));
            return;
        };
        if now.duration_since(since) >= TRIM_AFTER {
            let n = backlog.len() as u64;
            backlog.clear();
            self.steady_since.set(None);
            self.stats.set(CaptureStats { trimmed: self.stats.get().trimmed + n, ..self.stats.get() });
            self.rx_dropped.fetch_add(n, Ordering::Relaxed);
        }
    }

    /// The counters since the last call (`all`: since the capture started), then cleared.
    fn take_stats(&self, all: bool) -> CaptureStats {
        let s = self.stats.replace(CaptureStats { peak: self.backlog.borrow().len(), ..CaptureStats::default() });
        let total = self.total.get().plus(&s);
        if all {
            self.total.set(CaptureStats::default());
            total
        } else {
            self.total.set(total);
            s
        }
    }

    /// One period into the next receive buffer the guest posted: false when it posted none.
    fn fill_rx(&self, dev: &Virtio<SndDevice>, pcm: &[i16; PERIOD_FRAMES]) -> bool {
        let mut iov = [Viov::EMPTY; 4];
        let Some((head, n)) = dev.pop(Q_RX, &mut iov) else { return false };
        // header (readable), data (writable), status (writable, 8 bytes: status, latency)
        let channels = usize::from(self.channels[D_INPUT].get().max(1));
        let mut written = 0u32;
        let parts = &iov[..n];
        for (i, part) in parts.iter().enumerate().filter(|(_, p)| p.writable()) {
            if i + 1 < n {
                // the data part
                let frames = (part.len() as usize / (2 * channels)).min(PERIOD_FRAMES);
                let bytes = frames * channels * 2;
                if channels == 1 {
                    #[cfg(target_endian = "little")]
                    {
                        // SAFETY: `pcm[..frames]` is a live slice of little-endian `i16` samples.
                        let raw = unsafe { std::slice::from_raw_parts(pcm.as_ptr().cast::<u8>(), bytes) };
                        part.write_at(0, raw);
                    }
                    #[cfg(not(target_endian = "little"))]
                    {
                        let mut out = [0u8; PERIOD_FRAMES * 2];
                        for (dst, &s) in out[..bytes].chunks_exact_mut(2).zip(&pcm[..frames]) {
                            dst.copy_from_slice(&s.to_le_bytes());
                        }
                        part.write_at(0, &out[..bytes]);
                    }
                } else if channels == 2 {
                    let mut out = [0u8; PERIOD_FRAMES * 4];
                    for (dst, &s) in out[..bytes].as_chunks_mut::<4>().0.iter_mut().zip(&pcm[..frames]) {
                        let le = s.to_le_bytes();
                        dst[0] = le[0];
                        dst[1] = le[1];
                        dst[2] = le[0];
                        dst[3] = le[1];
                    }
                    part.write_at(0, &out[..bytes]);
                } else {
                    let mut out = Vec::with_capacity(bytes);
                    for &s in &pcm[..frames] {
                        for _ in 0..channels {
                            out.extend_from_slice(&s.to_le_bytes());
                        }
                    }
                    part.write_at(0, &out);
                }
                written += bytes as u32;
            } else if part.len() >= 8 {
                let mut status = [0u8; 8];
                status[..4].copy_from_slice(&S_OK.to_le_bytes());
                part.write_at(0, &status);
                written += 8;
            }
        }
        self.rx_periods.fetch_add(1, Ordering::Relaxed);
        dev.push(Q_RX, head, written);
        true
    }
    /// Gives back the receive buffers the guest posted (a stopped stream returns what it holds).
    fn return_rx(dev: &Virtio<SndDevice>) {
        let mut iov = [Viov::EMPTY; 4];
        while let Some((head, _)) = dev.pop(Q_RX, &mut iov) {
            dev.push(Q_RX, head, 0);
        }
    }

    fn pcm_command(&self, dev: &Virtio<SndDevice>, code: u32, stream: u32) -> u32 {
        if stream > 1 {
            return S_BAD_MSG;
        }
        let output = stream == 0;
        let d = if output { D_OUTPUT } else { D_INPUT };
        match code {
            R_PCM_PREPARE | R_PCM_RELEASE => S_OK,
            R_PCM_START => {
                if self.running[d].load(Ordering::Acquire) {
                    return S_OK;
                }
                let channels = match self.channels[d].get() {
                    0 if output => 2,
                    0 => 1,
                    n => n,
                };
                if self.backend.start(output, 48000, channels.into()).is_err() {
                    return S_IO_ERR;
                }
                if !output {
                    // a new recording: nothing of the last one held, its counters from 0 (fix-mic-gaps)
                    self.backlog.borrow_mut().clear();
                    self.ring.borrow_mut().take(); // fix-mic-ring: the guest gives its ring again after START
                    self.stats.set(CaptureStats::default());
                    self.total.set(CaptureStats::default());
                    self.last_kick.set(None);
                    self.steady_since.set(None);
                }
                self.running[d].store(true, Ordering::Release);
                // A thread that ended by itself (the helper closed its socket) no longer counts: it was kept and stopped
                // every later recording from getting a capture thread.
                if !output && self.capture.borrow().as_ref().is_none_or(|t| t.is_finished()) {
                    let mine = self.capture_gen.fetch_add(1, Ordering::AcqRel) + 1;
                    let (weak, backend, gen) =
                        (self.me.borrow().clone(), Arc::clone(&self.backend), Arc::clone(&self.capture_gen));
                    match xh_core::thread::spawn("snd-capture", move || capture(weak, backend, gen, mine)) {
                        Ok(t) => *self.capture.borrow_mut() = Some(t),
                        Err(e) => {
                            // was silent: the guest's microphone then ran with every period empty
                            crate::br_error!("virtio-snd: microphone: no capture thread: {e}");
                            self.running[d].store(false, Ordering::Release);
                            let _ = self.backend.stop(output);
                            return S_IO_ERR;
                        }
                    }
                }
                S_OK
            }
            R_PCM_STOP => {
                if !self.running[d].load(Ordering::Acquire) {
                    return S_OK;
                }
                self.running[d].store(false, Ordering::Release);
                let _ = self.backend.stop(output);
                if !output {
                    // The capture thread ends at its next period (it takes the device's lock, which this holds).
                    self.capture_gen.fetch_add(1, Ordering::AcqRel);
                    self.capture.borrow_mut().take();
                    SndDevice::return_rx(dev);
                    self.backlog.borrow_mut().clear();
                    self.ring.borrow_mut().take();
                }
                S_OK
            }
            _ => S_NOT_SUPP,
        }
    }

    fn control(&self, dev: &Virtio<SndDevice>, iov: &[Viov]) -> Option<u32> {
        let mut request = [0u8; CONTROL_REQUEST];
        let size = virtio::read_chain(iov, 0, &mut request);
        let reply = iov.iter().find(|p| p.writable())?;
        if reply.len() < 4 || size < 4 {
            return Some(0);
        }
        let code = le::u32(&request, 0);
        let mut status = S_NOT_SUPP;
        let mut written = 4u32;
        if code == R_PCM_INFO && size >= 16 {
            let (first, count, each) = (le::u32(&request, 4), le::u32(&request, 8), le::u32(&request, 12));
            if u64::from(first) + u64::from(count) > 2
                || each < PCM_INFO
                || u64::from(reply.len()) < 4 + u64::from(count) * u64::from(each)
            {
                status = S_BAD_MSG;
            } else {
                reply.fill(0, 0, (4 + count * each) as usize);
                for i in 0..count {
                    let output = first + i == 0;
                    let mut info = [0u8; PCM_INFO as usize];
                    info[8..16].copy_from_slice(&(1u64 << FMT_S16).to_le_bytes());
                    info[16..24].copy_from_slice(&(1u64 << RATE_48000).to_le_bytes());
                    info[24] = if output { D_OUTPUT as u8 } else { D_INPUT as u8 };
                    info[25] = if output { 2 } else { 1 };
                    info[26] = info[25];
                    reply.write_at((4 + i * each) as usize, &info);
                }
                written = 4 + count * each;
                status = S_OK;
            }
        } else if code == R_PCM_SET_PARAMS && size >= SET_PARAMS {
            let stream = le::u32(&request, 4);
            let (channels, format, rate) = (request[20], request[21], request[22]);
            let output = stream == 0;
            status = if stream > 1 || format != FMT_S16 || rate != RATE_48000 || channels != if output { 2 } else { 1 }
            {
                S_NOT_SUPP
            } else {
                self.channels[if output { D_OUTPUT } else { D_INPUT }].set(channels);
                S_OK
            };
        } else if (R_PCM_PREPARE..=R_PCM_STOP).contains(&code) && size >= 8 {
            status = self.pcm_command(dev, code, le::u32(&request, 4));
        } else if code == R_ONEIOS_CAPTURE_RING && size >= RING_HEADER {
            // fix-mic-ring: the Mic engine's ring, for a running mono input stream
            let ok = le::u32(&request, 4) == 1
                && self.running[D_INPUT].load(Ordering::Acquire)
                && self.channels[D_INPUT].get().max(1) == 1;
            status = match HostRing::from_request(&request, size, raw_ns()) {
                Ok(ring) if ok => {
                    let lead = ring.lead as u32;
                    crate::br_info!(
                        "virtio-snd: microphone: xnuhost writes iOS's ring itself (fix-mic-ring): {} frames in {} segment(s), input safety offset {}, lead {} ms, at most {} ms ahead, gain {} of 65536",
                        ring.frames,
                        ring.segs.len(),
                        ring.safety,
                        lead / 48,
                        ring.max_ahead / 48,
                        ring.gain
                    );
                    *self.ring.borrow_mut() = Some(ring);
                    if reply.len() >= 8 {
                        reply.write_at(4, &lead.to_le_bytes());
                        written = 8;
                    }
                    S_OK
                }
                Ok(_) => S_BAD_MSG,
                Err(e) => e,
            };
        } else if code == R_ONEIOS_CAPTURE_GAIN && size >= 12 {
            if let Some(ring) = self.ring.borrow_mut().as_mut() {
                ring.gain = le::u32(&request, 8).min(65536);
            }
            status = S_OK;
        }
        reply.write_at(0, &status.to_le_bytes());
        Some(written)
    }

    fn transmit(&self, iov: &[Viov]) -> Option<u32> {
        // Header { stream_id } then PCM (readable), then the status (writable).
        let mut stream = None;
        let mut stack_pcm = [0i16; 1024];
        for part in iov {
            if part.writable() {
                if part.len() >= 8 {
                    let mut status = [0u8; 8];
                    status[..4].copy_from_slice(&S_OK.to_le_bytes());
                    part.write_at(0, &status);
                    return Some(8);
                }
                continue;
            }
            let offset = if stream.is_none() {
                let mut header = [0; 4];
                if part.read_at(0, &mut header) != header.len() {
                    return Some(0);
                }
                stream = Some(u32::from_le_bytes(header));
                header.len()
            } else {
                0
            };
            if stream == Some(0) && self.running[D_OUTPUT].load(Ordering::Acquire) {
                let sample_count = ((part.len() as usize - offset) / 4) * 2;
                if sample_count == 0 {
                    continue;
                }
                let mut heap_pcm;
                let pcm = if sample_count <= stack_pcm.len() {
                    &mut stack_pcm[..sample_count]
                } else {
                    heap_pcm = vec![0i16; sample_count];
                    &mut heap_pcm[..]
                };
                read_output_pcm(part, offset, pcm);
                let _ = self.backend.write(pcm);
                self.tx_periods.fetch_add(1, Ordering::Relaxed);
            }
        }
        Some(0)
    }
}

// Copy into host-owned aligned storage directly, never borrow guest memory as i16. Each call receives
// complete stereo frames within one descriptor, just as before; a short tail is deliberately ignored.
fn read_output_pcm(part: &Viov, offset: usize, pcm: &mut [i16]) {
    // SAFETY: all bit patterns are valid i16s; the byte view covers only this initialized, exclusive
    // host slice and ends before the samples are read. Viov::read_at bounds the guest read.
    let bytes = unsafe { std::slice::from_raw_parts_mut(pcm.as_mut_ptr().cast::<u8>(), std::mem::size_of_val(pcm)) };
    let copied = part.read_at(offset, bytes);
    debug_assert_eq!(copied, bytes.len());
    #[cfg(not(target_endian = "little"))]
    for sample in pcm {
        *sample = i16::from_le(*sample);
    }
}

impl Device for SndDevice {
    fn config_read(&self, _dev: &Virtio<Self>, offset: u32, size: u32) -> u32 {
        const CONFIG: [u8; 12] = [0, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0]; // jacks, streams, chmaps
        config_word(&CONFIG, offset, size)
    }

    fn handle(&self, dev: &Virtio<Self>, queue: u32, _head: u16, iov: &[Viov]) -> Option<u32> {
        match queue {
            Q_CONTROL => self.control(dev, iov),
            Q_TX => self.transmit(iov),
            _ => Some(0),
        }
    }

    /// The guest posted receive buffers: the engine took a period and posted its buffer again. The held periods go in
    /// at once (fix-mic-gaps), so an engine catching up after a stall reads them, not silence.
    fn kick(&self, dev: &Virtio<Self>, queue: u32) {
        if queue == Q_RX {
            let now = Instant::now();
            // a first post after 20 ms without one: the guest ran again after a stall (its catch-up drains the backlog)
            let resumed = self.last_kick.replace(Some(now)).is_none_or(|t| now.duration_since(t) > STALL);
            self.drain_backlog(dev);
            self.trim_backlog(now, resumed);
        }
    }

    fn reset(&self, dev: &Virtio<Self>) {
        let _ = self.pcm_command(dev, R_PCM_STOP, 0);
        let _ = self.pcm_command(dev, R_PCM_STOP, 1);
    }
}

/// "droidvm,virtio-snd": one output stream (48 kHz S16 stereo) and one input stream (48 kHz S16 mono), 240-frame
/// periods, as DroidVMVirtioSnd.c asks. None when the device cannot be made.
pub fn create(base: u64, spi: u32, backend: Arc<dyn AudioBackend>) -> Option<Arc<Virtio<SndDevice>>> {
    let info = Info { device_id: 25, nqueues: 4, manual: 1 << Q_EVENT | 1 << Q_RX, ..Info::default() };
    let device = SndDevice {
        backend,
        running: Default::default(),
        channels: Default::default(),
        capture_gen: Arc::new(AtomicU32::new(0)),
        capture: RefCell::new(None),
        me: RefCell::new(Weak::new()),
        tx_periods: AtomicU64::new(0),
        rx_periods: AtomicU64::new(0),
        rx_dropped: AtomicU64::new(0),
        backlog: RefCell::new(VecDeque::with_capacity(BACKLOG_PERIODS)),
        stats: Cell::new(CaptureStats::default()),
        total: Cell::new(CaptureStats::default()),
        last_kick: Cell::new(None),
        steady_since: Cell::new(None),
        ring: RefCell::new(None),
    };
    let dev = Virtio::create(base, spi, info, device, "virtio-snd").ok()?;
    *dev.lock().me.borrow_mut() = Arc::downgrade(&dev);
    Some(dev)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::hint::black_box;
    use std::sync::{Condvar, Mutex};
    use std::time::Instant;
    use xh_core::virtio::testing::{install, Driver, GuestRam, RING_BYTES};

    #[derive(Default)]
    struct BenchAudio {
        tx_frames: AtomicU64,
        rx_gate: (Mutex<(usize, bool)>, Condvar),
    }

    impl BenchAudio {
        fn grant_rx(&self, n: usize) {
            let mut g = self.rx_gate.0.lock().unwrap();
            g.0 += n;
            self.rx_gate.1.notify_one();
        }
    }

    impl AudioBackend for BenchAudio {
        fn start(&self, output: bool, rate: u32, channels: u32) -> Result<(), i32> {
            if rate == 48000 && channels == if output { 2 } else { 1 } {
                if !output {
                    let mut g = self.rx_gate.0.lock().unwrap();
                    g.1 = false;
                }
                Ok(())
            } else {
                Err(libc::EINVAL)
            }
        }

        fn stop(&self, output: bool) -> Result<(), i32> {
            if !output {
                let mut g = self.rx_gate.0.lock().unwrap();
                g.1 = true;
                self.rx_gate.1.notify_all();
            }
            Ok(())
        }

        fn write(&self, pcm: &[i16]) -> usize {
            black_box(pcm[0]);
            self.tx_frames.fetch_add((pcm.len() / 2) as u64, Ordering::Relaxed);
            pcm.len() / 2
        }

        fn read(&self, pcm: &mut [i16]) -> i32 {
            let mut g = self.rx_gate.0.lock().unwrap();
            while g.0 == 0 && !g.1 {
                g = self.rx_gate.1.wait(g).unwrap();
            }
            if g.1 {
                return 0;
            }
            g.0 -= 1;
            drop(g);
            for (i, s) in pcm.iter_mut().enumerate() {
                *s = (i as i16).wrapping_mul(17);
            }
            pcm.len() as i32
        }
    }

    fn u32s(words: &[u32]) -> Vec<u8> {
        words.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    #[test]
    fn transmit_preserves_stereo_frames_and_completion() {
        #[derive(Default)]
        struct Sink(Mutex<Vec<Vec<i16>>>);
        impl AudioBackend for Sink {
            fn start(&self, _: bool, _: u32, _: u32) -> Result<(), i32> {
                Ok(())
            }
            fn stop(&self, _: bool) -> Result<(), i32> {
                Ok(())
            }
            fn read(&self, _: &mut [i16]) -> i32 {
                0
            }
            fn write(&self, pcm: &[i16]) -> usize {
                self.0.lock().unwrap().push(pcm.to_vec());
                pcm.len() / 2
            }
        }
        install();
        let sink = Arc::new(Sink::default());
        let dev = create(0, 45, Arc::clone(&sink) as Arc<dyn AudioBackend>).unwrap();
        let snd = dev.lock();
        let mut pcm = vec![i16::MIN, -1234, i16::MAX, 257];
        let large = (0..1280).map(|n| (n as i16).wrapping_mul(97)).collect::<Vec<_>>();
        let mut header_and_pcm = 0u32.to_le_bytes().to_vec();
        header_and_pcm.extend(pcm.iter().flat_map(|s| s.to_le_bytes()));
        header_and_pcm.push(0xff); // not part of a full stereo frame
        let mut large_bytes = large.iter().flat_map(|s| s.to_le_bytes()).collect::<Vec<_>>();
        let mut status = [0xff; 8];
        fn part(buf: &mut [u8], writable: bool) -> Viov {
            // SAFETY: the caller keeps each slice live and unaliased for the synchronous transfer.
            // Only the separate status buffer is device-writable.
            unsafe { Viov::from_raw(buf.as_mut_ptr(), buf.len() as u32, writable) }
        }

        assert_eq!(snd.transmit(&[part(&mut header_and_pcm[..3], false), part(&mut status, true)]), Some(0));
        assert_eq!(status, [0xff; 8]);
        assert_eq!(snd.transmit(&[part(&mut header_and_pcm, false), part(&mut status, true)]), Some(8));
        assert!(sink.0.lock().unwrap().is_empty());
        snd.running[D_OUTPUT].store(true, Ordering::Release);
        assert_eq!(
            snd.transmit(&[part(&mut header_and_pcm, false), part(&mut large_bytes, false), part(&mut status, true)]),
            Some(8)
        );
        assert_eq!(status, [0, 0x80, 0, 0, 0, 0, 0, 0]);
        assert_eq!(*sink.0.lock().unwrap(), [std::mem::take(&mut pcm), large]);
        assert_eq!(snd.tx_periods.load(Ordering::Relaxed), 2);
    }

    #[test]
    #[ignore]
    fn bench_snd_transmit_capture() {
        const TX_ITERS: usize = 50_000;
        const RX_ITERS: usize = 50_000;
        const RX_BATCH: usize = 32;
        const QN: u16 = 128; // >= RX_BATCH * 3 descriptors
        const BUF: usize = 0x10000;

        install();
        let audio = Arc::new(BenchAudio::default());
        let dev = create(0, 42, Arc::clone(&audio) as Arc<dyn AudioBackend>).unwrap();

        let ram = GuestRam::new(BUF + 0x40000);
        assert!(4 * RING_BYTES as usize <= BUF);
        let mut drv = Driver::up(dev.clone(), 0, 4, QN, ram.pa(0)).unwrap();

        let slot_off = |i: usize| BUF + i * 0x800; // 2 KiB per slot
        let slot_pa = |i: usize| ram.pa(slot_off(i));

        let control = |drv: &mut Driver, request: &[u8], reply_len: u32| -> u32 {
            ram.write(slot_off(0), request);
            ram.fill(slot_off(1), 0, reply_len as usize);
            drv.post(Q_CONTROL, &[(slot_pa(0), request.len() as u32, false), (slot_pa(1), reply_len, true)]);
            assert!(drv.reap(Q_CONTROL).is_some_and(|(_, n)| n >= 4));
            ram.u32(slot_off(1))
        };

        let set_params = |stream: u32, period_bytes: u32, channels: u8| {
            let mut p = u32s(&[R_PCM_SET_PARAMS, stream, 15360, period_bytes, 0]);
            p.extend([channels, FMT_S16, RATE_48000, 0]);
            p
        };

        // Configure & start output stream 0 (stereo 48 kHz S16, 960 B / 5 ms period)
        assert_eq!(control(&mut drv, &set_params(0, 960, 2), 4), S_OK);
        assert_eq!(control(&mut drv, &u32s(&[R_PCM_PREPARE, 0]), 4), S_OK);
        assert_eq!(control(&mut drv, &u32s(&[R_PCM_START, 0]), 4), S_OK);

        // Prepare TX period buffers (slots 2, 3, 4)
        let period: Vec<i16> = (0..480).map(|i| (i as i16).wrapping_mul(31)).collect();
        let pcm_bytes: Vec<u8> = period.iter().flat_map(|s| s.to_le_bytes()).collect();
        assert_eq!(pcm_bytes.len(), 960);
        ram.write(slot_off(2), &0u32.to_le_bytes());
        ram.write(slot_off(3), &pcm_bytes);
        let tx_parts = [(slot_pa(2), 4, false), (slot_pa(3), 960, false), (slot_pa(4), 8, true)];

        // Warmup TX
        for _ in 0..500 {
            drv.post(Q_TX, &tx_parts);
            assert_eq!(drv.reap(Q_TX).map(|(_, n)| n), Some(8));
        }

        // Benchmark 50,000 TX periods (960 B each)
        let t_tx = Instant::now();
        for _ in 0..TX_ITERS {
            drv.post(Q_TX, &tx_parts);
            let used = drv.reap(Q_TX).map(|(_, n)| n);
            black_box(used);
        }
        let tx_elapsed = t_tx.elapsed();
        assert!(dev.lock().tx_periods.load(Ordering::Relaxed) >= TX_ITERS as u64);
        assert!(audio.tx_frames.load(Ordering::Relaxed) >= (TX_ITERS * PERIOD_FRAMES) as u64);

        // Configure & start input stream 1 (mono 48 kHz S16, 480 B / 5 ms period)
        assert_eq!(control(&mut drv, &set_params(1, 480, 1), 4), S_OK);
        assert_eq!(control(&mut drv, &u32s(&[R_PCM_PREPARE, 1]), 4), S_OK);
        assert_eq!(control(&mut drv, &u32s(&[R_PCM_START, 1]), 4), S_OK);

        // Prepare RX_BATCH distinct RX descriptor chains (slots 8..8 + RX_BATCH * 3)
        let mut rx_chains = Vec::with_capacity(RX_BATCH);
        for b in 0..RX_BATCH {
            let base = 8 + b * 3;
            ram.write(slot_off(base), &1u32.to_le_bytes());
            rx_chains.push([(slot_pa(base), 4, false), (slot_pa(base + 1), 480, true), (slot_pa(base + 2), 8, true)]);
        }

        let run_rx_batch = |drv: &mut Driver, n: usize| {
            for chain in &rx_chains[..n] {
                drv.post(Q_RX, chain);
            }
            audio.grant_rx(n);
            let mut reaped = 0;
            while reaped < n {
                if let Some((_, len)) = drv.reap(Q_RX) {
                    black_box(len);
                    reaped += 1;
                } else {
                    std::hint::spin_loop();
                }
            }
        };

        // Warmup RX
        run_rx_batch(&mut drv, RX_BATCH);

        // Benchmark 50,000 RX capture periods
        let t_rx = Instant::now();
        let mut left = RX_ITERS;
        while left > 0 {
            let n = left.min(RX_BATCH);
            run_rx_batch(&mut drv, n);
            left -= n;
        }
        let rx_elapsed = t_rx.elapsed();

        assert_eq!(control(&mut drv, &u32s(&[R_PCM_STOP, 1]), 4), S_OK);
        assert_eq!(control(&mut drv, &u32s(&[R_PCM_STOP, 0]), 4), S_OK);
        assert!(dev.lock().rx_periods.load(Ordering::Relaxed) >= RX_ITERS as u64);
        assert_eq!(dev.lock().rx_dropped.load(Ordering::Relaxed), 0);

        let tx_ms = tx_elapsed.as_secs_f64() * 1e3;
        let rx_ms = rx_elapsed.as_secs_f64() * 1e3;
        let total_ms = tx_ms + rx_ms;
        let tx_mb_s = (TX_ITERS * 960) as f64 / tx_elapsed.as_secs_f64() / 1e6;
        let rx_mb_s = (RX_ITERS * 480) as f64 / rx_elapsed.as_secs_f64() / 1e6;
        println!(
            "BENCH bench_snd_transmit_capture: {TX_ITERS} TX ({tx_ms:.2} ms, {tx_mb_s:.1} MB/s) + \
             {RX_ITERS} RX ({rx_ms:.2} ms, {rx_mb_s:.1} MB/s) = {total_ms:.2} ms"
        );
    }

    #[test]
    fn capture_accumulates_partial_reads_without_zero_padding_and_exits_on_epipe() {
        struct ChunkedAudio {
            chunks: Mutex<std::collections::VecDeque<Result<Vec<i16>, i32>>>,
            cv: Condvar,
        }
        impl AudioBackend for ChunkedAudio {
            fn start(&self, _output: bool, _rate: u32, _channels: u32) -> Result<(), i32> {
                Ok(())
            }
            fn stop(&self, _output: bool) -> Result<(), i32> {
                self.cv.notify_all();
                Ok(())
            }
            fn write(&self, pcm: &[i16]) -> usize {
                pcm.len() / 2
            }
            fn read(&self, pcm: &mut [i16]) -> i32 {
                let mut q = self.chunks.lock().unwrap();
                while q.is_empty() {
                    q = self.cv.wait(q).unwrap();
                }
                match q.pop_front().unwrap() {
                    Ok(v) => {
                        let n = v.len().min(pcm.len());
                        pcm[..n].copy_from_slice(&v[..n]);
                        n as i32
                    }
                    Err(e) => -e,
                }
            }
        }

        install();
        // Three short chunks (96 + 96 + 48 = 240 frames) carrying a continuous ramp, then EPIPE.
        let mut q = std::collections::VecDeque::new();
        q.push_back(Ok((1..=96i16).collect()));
        q.push_back(Ok((97..=192i16).collect()));
        q.push_back(Ok((193..=240i16).collect()));
        q.push_back(Err(libc::EPIPE));
        let audio = Arc::new(ChunkedAudio { chunks: Mutex::new(q), cv: Condvar::new() });
        let dev = create(0, 43, Arc::clone(&audio) as Arc<dyn AudioBackend>).unwrap();

        const BUF: usize = 0x10000;
        let ram = GuestRam::new(BUF + 0x10000);
        let mut drv = Driver::up(dev.clone(), 0, 4, 32, ram.pa(0)).unwrap();
        let slot_off = |i: usize| BUF + i * 0x800;
        let slot_pa = |i: usize| ram.pa(slot_off(i));

        let control = |drv: &mut Driver, request: &[u8]| -> u32 {
            ram.write(slot_off(0), request);
            ram.fill(slot_off(1), 0, 4);
            drv.post(Q_CONTROL, &[(slot_pa(0), request.len() as u32, false), (slot_pa(1), 4, true)]);
            assert!(drv.reap(Q_CONTROL).is_some_and(|(_, n)| n >= 4));
            ram.u32(slot_off(1))
        };

        let mut params = u32s(&[R_PCM_SET_PARAMS, 1, 7680, 480, 0]);
        params.extend([1u8, FMT_S16, RATE_48000, 0]);
        assert_eq!(control(&mut drv, &params), S_OK);
        assert_eq!(control(&mut drv, &u32s(&[R_PCM_PREPARE, 1])), S_OK);

        // Post one RX chain (stream_id, 480-byte data buffer, 8-byte status) before starting capture.
        ram.write(slot_off(2), &1u32.to_le_bytes());
        ram.fill(slot_off(3), 0, 480);
        ram.fill(slot_off(4), 0, 8);
        drv.post(Q_RX, &[(slot_pa(2), 4, false), (slot_pa(3), 480, true), (slot_pa(4), 8, true)]);
        assert_eq!(control(&mut drv, &u32s(&[R_PCM_START, 1])), S_OK);

        let deadline = Instant::now() + Duration::from_secs(2);
        let mut got = None;
        while Instant::now() < deadline {
            if let Some(r) = drv.reap(Q_RX) {
                got = Some(r);
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(got.map(|(_, n)| n), Some(488));
        assert_eq!(ram.u32(slot_off(4)), S_OK);
        let bytes = ram.read(slot_off(3), 480);
        let samples: Vec<i16> = bytes.as_chunks::<2>().0.iter().copied().map(i16::from_le_bytes).collect();
        let expected: Vec<i16> = (1..=240i16).collect();
        assert_eq!(samples, expected, "short capture reads must accumulate cleanly without zero-padding");
        assert_eq!(dev.lock().rx_periods.load(Ordering::Relaxed), 1);
        assert_eq!(control(&mut drv, &u32s(&[R_PCM_STOP, 1])), S_OK);
    }

    /// fix-mic-gaps: periods held while the guest takes one per period (posts 5 ms apart) for 250 ms are dropped, so
    /// the backlog adds no lasting latency; a post after a stall (20 ms without one) starts the 250 ms again.
    #[test]
    fn a_backlog_the_guest_does_not_drain_is_trimmed_after_250_ms() {
        install();
        let dev = create(0, 45, Arc::new(crate::audio::backend::NullAudio) as Arc<dyn AudioBackend>).unwrap();
        let g = dev.lock();
        g.backlog.borrow_mut().extend([[1i16; PERIOD_FRAMES]; 3]);
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        g.trim_backlog(at(0), true);
        g.trim_backlog(at(200), false);
        assert_eq!(g.backlog.borrow().len(), 3, "200 ms: kept");
        g.trim_backlog(at(240), true); // a stall's end: the catch-up drains it, not a trim
        g.trim_backlog(at(400), false);
        assert_eq!(g.backlog.borrow().len(), 3, "160 ms since the stall: kept");
        g.trim_backlog(at(490), false);
        assert!(g.backlog.borrow().is_empty(), "250 ms of steady posts: trimmed");
        assert_eq!(g.stats.get().trimmed, 3);
        assert_eq!(g.rx_dropped.load(Ordering::Relaxed), 3);
    }

    /// fix-mic-gaps (2026-12-12): a guest that stops taking periods (a stall: its 2 posted buffers filled, none posted
    /// again) loses nothing: the 4 periods recorded meanwhile are held, and each buffer the guest posts again (the
    /// kick, as its engine catches up) gets the next one at once, in order. Before, they were dropped ("with no free
    /// buffer") and the engine's catch-up found nothing: 30-140 ms of silence in every recording.
    #[test]
    fn capture_holds_periods_through_a_guest_stall_and_gives_them_at_the_repost() {
        struct Periods(Mutex<std::collections::VecDeque<Result<Vec<i16>, i32>>>);
        impl AudioBackend for Periods {
            fn start(&self, _output: bool, _rate: u32, _channels: u32) -> Result<(), i32> {
                Ok(())
            }
            fn stop(&self, _output: bool) -> Result<(), i32> {
                Ok(())
            }
            fn write(&self, pcm: &[i16]) -> usize {
                pcm.len() / 2
            }
            fn read(&self, pcm: &mut [i16]) -> i32 {
                let next = self.0.lock().unwrap().pop_front();
                match next {
                    Some(Ok(v)) => {
                        pcm[..v.len()].copy_from_slice(&v);
                        v.len() as i32
                    }
                    Some(Err(e)) => -e,
                    None => -libc::EPIPE,
                }
            }
        }

        install();
        let mut q = std::collections::VecDeque::new();
        for k in 1..=6i16 {
            q.push_back(Ok(vec![k; PERIOD_FRAMES]));
        }
        q.push_back(Err(libc::EPIPE));
        let dev = create(0, 44, Arc::new(Periods(Mutex::new(q))) as Arc<dyn AudioBackend>).unwrap();

        const BUF: usize = 0x10000;
        let ram = GuestRam::new(BUF + 0x10000);
        let mut drv = Driver::up(dev.clone(), 0, 4, 32, ram.pa(0)).unwrap();
        let slot_off = |i: usize| BUF + i * 0x800;
        let slot_pa = |i: usize| ram.pa(slot_off(i));
        let control = |drv: &mut Driver, request: &[u8]| -> u32 {
            ram.write(slot_off(0), request);
            ram.fill(slot_off(1), 0, 4);
            drv.post(Q_CONTROL, &[(slot_pa(0), request.len() as u32, false), (slot_pa(1), 4, true)]);
            assert!(drv.reap(Q_CONTROL).is_some_and(|(_, n)| n >= 4));
            ram.u32(slot_off(1))
        };
        let mut params = u32s(&[R_PCM_SET_PARAMS, 1, 7680, 480, 0]);
        params.extend([1u8, FMT_S16, RATE_48000, 0]);
        assert_eq!(control(&mut drv, &params), S_OK);
        assert_eq!(control(&mut drv, &u32s(&[R_PCM_PREPARE, 1])), S_OK);

        // Two receive buffers (slots 2-4 and 5-7), then START; the guest then takes none until all six are recorded.
        let chain = |b: usize| [(slot_pa(b), 4, false), (slot_pa(b + 1), 480, true), (slot_pa(b + 2), 8, true)];
        let mut heads = std::collections::HashMap::new();
        for b in [2usize, 5] {
            ram.write(slot_off(b), &1u32.to_le_bytes());
            heads.insert(u32::from(drv.post(Q_RX, &chain(b))), b);
        }
        assert_eq!(control(&mut drv, &u32s(&[R_PCM_START, 1])), S_OK);
        let deadline = Instant::now() + Duration::from_secs(5);
        while dev.lock().backlog.borrow().len() < 4 {
            assert!(Instant::now() < deadline, "the capture held {} periods", dev.lock().backlog.borrow().len());
            std::thread::sleep(Duration::from_millis(1));
        }

        // The engine catches up: each buffer it takes it posts again, and the next period is in it at once.
        let mut seen = Vec::new();
        while seen.len() < 6 {
            let (head, len) = drv.reap(Q_RX).expect("a filled buffer at every period of the catch-up");
            assert_eq!(len, 488);
            let b = heads.remove(&head).unwrap();
            let bytes = ram.read(slot_off(b + 1), 480);
            let samples: Vec<i16> = bytes.as_chunks::<2>().0.iter().copied().map(i16::from_le_bytes).collect();
            assert!(samples.iter().all(|&s| s == samples[0]));
            seen.push(samples[0]);
            heads.insert(u32::from(drv.post(Q_RX, &chain(b))), b);
        }
        assert_eq!(seen, vec![1, 2, 3, 4, 5, 6], "every period, in order");
        assert!(dev.lock().backlog.borrow().is_empty());
        assert_eq!(dev.lock().rx_dropped.load(Ordering::Relaxed), 0);
        assert_eq!(dev.lock().rx_periods.load(Ordering::Relaxed), 6);
        assert_eq!(control(&mut drv, &u32s(&[R_PCM_STOP, 1])), S_OK);
    }

    /// The phone's path end to end: the real AudioHelper socket backend, a fake helper on the other end that answers
    /// AU_START(input) with 240-frame AU_PCM packets as oneios-audio does, and DroidVMVirtioSnd.c's order (16 receive
    /// chains posted, then START, each period reposted as the engine takes it, then STOP). S24 Ultra Boot 15b
    /// (2026-12-06): the helper sent 308 periods and then lost every one ("xnuhost behind"), the guest saw 0 rx periods.
    #[test]
    fn helper_capture_reaches_the_guest_and_stop_reaches_the_helper() {
        use crate::audio::proto::{au_message, AuHeader, AU_HEADER, AU_PCM, AU_START, AU_STOP};
        use crate::audio::AudioHelper;
        use crate::proto::wire::Wire;
        use std::os::fd::AsRawFd;

        install();
        let (mine, theirs) = xh_core::fd::socket_pair(libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC).unwrap();
        let helper = Arc::new(AudioHelper::from_fd(mine));
        let stopped = Arc::new(AtomicBool::new(false));
        let sent = Arc::new(AtomicU64::new(0));
        let fake = {
            let (stopped, sent) = (Arc::clone(&stopped), Arc::clone(&sent));
            std::thread::spawn(move || {
                let fd = theirs.as_raw_fd();
                let mut buf = [0u8; 4096];
                let mut capturing = false;
                let mut n = 0i16;
                let deadline = Instant::now() + Duration::from_secs(5);
                while Instant::now() < deadline {
                    // SAFETY: a valid buffer of its length on an open socket.
                    let got = unsafe { libc::recv(fd, buf.as_mut_ptr().cast(), buf.len(), libc::MSG_DONTWAIT) };
                    if got >= AU_HEADER as isize {
                        let h = AuHeader::read_from(&buf);
                        if h.output == 0 && h.kind == AU_START {
                            capturing = true;
                        }
                        if h.output == 0 && h.kind == AU_STOP {
                            stopped.store(true, Ordering::Release);
                            return;
                        }
                    }
                    if capturing {
                        let pcm: Vec<i16> = (0..240)
                            .map(|_| {
                                n = n.wrapping_add(1);
                                n
                            })
                            .collect();
                        let pkt = au_message(
                            AuHeader { kind: AU_PCM, output: 0, channels: 1, value: 240, ..Default::default() },
                            &pcm,
                        );
                        // SAFETY: a valid buffer of its length on an open socket.
                        let r = unsafe {
                            libc::send(fd, pkt.as_ptr().cast(), pkt.len(), libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL)
                        };
                        if r > 0 {
                            sent.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            })
        };
        let dev = create(0, 44, Arc::clone(&helper) as Arc<dyn AudioBackend>).unwrap();

        const BUF: usize = 0x10000;
        const SLOTS: usize = 16;
        let ram = GuestRam::new(BUF + 0x20000);
        let mut drv = Driver::up(dev.clone(), 0, 4, 64, ram.pa(0)).unwrap();
        let slot_off = |i: usize| BUF + i * 0x800;
        let slot_pa = |i: usize| ram.pa(slot_off(i));
        let control = |drv: &mut Driver, request: &[u8]| -> u32 {
            ram.write(slot_off(0), request);
            ram.fill(slot_off(1), 0, 4);
            drv.post(Q_CONTROL, &[(slot_pa(0), request.len() as u32, false), (slot_pa(1), 4, true)]);
            assert!(drv.reap(Q_CONTROL).is_some_and(|(_, n)| n >= 4));
            ram.u32(slot_off(1))
        };
        let mut params = u32s(&[R_PCM_SET_PARAMS, 1, 480 * SLOTS as u32, 480, 0]);
        params.extend([1u8, FMT_S16, RATE_48000, 0]);
        assert_eq!(control(&mut drv, &params), S_OK);
        assert_eq!(control(&mut drv, &u32s(&[R_PCM_PREPARE, 1])), S_OK);
        // Each receive slot: stream id (4), data (480), status (8), at slots 2 + 3 s ...
        let post_slot = |drv: &mut Driver, s: usize| {
            let base = 2 + 3 * s;
            ram.write(slot_off(base), &1u32.to_le_bytes());
            drv.post(Q_RX, &[(slot_pa(base), 4, false), (slot_pa(base + 1), 480, true), (slot_pa(base + 2), 8, true)]);
        };
        for s in 0..SLOTS {
            post_slot(&mut drv, s);
        }
        assert_eq!(control(&mut drv, &u32s(&[R_PCM_START, 1])), S_OK);

        let mut periods = 0;
        let deadline = Instant::now() + Duration::from_secs(2);
        while periods < 40 && Instant::now() < deadline {
            match drv.reap(Q_RX) {
                Some((_, n)) => {
                    assert_eq!(n, 488);
                    periods += 1;
                    post_slot(&mut drv, periods % SLOTS);
                }
                None => std::thread::sleep(Duration::from_millis(1)),
            }
        }
        assert_eq!(control(&mut drv, &u32s(&[R_PCM_STOP, 1])), S_OK);
        fake.join().unwrap();
        assert!(
            periods >= 40,
            "the guest got {periods} periods of the {} the helper sent",
            sent.load(Ordering::Relaxed)
        );
        assert!(stopped.load(Ordering::Acquire), "the helper never got AU_STOP(input)");
    }

    /// A CAPTURE_RING request for a mono ring of `frames` in `segs` (pa, bytes), the clock at `position`.
    fn ring_request(frames: u32, segs: &[(u64, u64)], position: u64, gain: u32, safety: u32) -> Vec<u8> {
        let mut r = u32s(&[R_ONEIOS_CAPTURE_RING, 1, frames, segs.len() as u32]);
        r.extend(position.to_le_bytes());
        r.extend(u32s(&[gain, safety]));
        for &(pa, n) in segs {
            r.extend(pa.to_le_bytes());
            r.extend(n.to_le_bytes());
        }
        r
    }

    /// The ring's frames from the guest RAM (two segments: `a` bytes at offset 0, the rest at `b_off`).
    fn ring_frames(ram: &GuestRam, a: usize, b_off: usize, frames: usize) -> Vec<i16> {
        let mut bytes = ram.read(0, a);
        bytes.extend(ram.read(b_off, frames * 2 - a));
        bytes.as_chunks::<2>().0.iter().copied().map(i16::from_le_bytes).collect()
    }

    const MS: u64 = 1_000_000;

    /// fix-mic-ring (2026-12-12): each period goes to its place on the device clock, a lead ahead of it, whatever a
    /// guest thread does: the helper's 20 ms bursts of four periods land one after the other, across the ring's two
    /// segments and its end, at iOS's input volume; the stale frames past them are zeroed.
    #[test]
    fn the_host_ring_puts_each_period_at_its_place_on_the_clock() {
        install();
        const FRAMES: usize = 12000;
        let (a, b_off) = (10000usize, 0x8000usize); // segment 1: 5000 frames; segment 2: 7000 frames
        let ram = GuestRam::new(0x10000);
        ram.fill(0, 0x55, a);
        ram.fill(b_off, 0x55, FRAMES * 2 - a);
        let req = ring_request(
            FRAMES as u32,
            &[(ram.pa(0), a as u64), (ram.pa(b_off), (FRAMES * 2 - a) as u64)],
            100,
            32768,
            480,
        );
        let mut ring = HostRing::from_request(&req, req.len(), 1000 * MS).unwrap();
        assert_eq!((ring.frames, ring.safety, ring.max_ahead), (12000, 480, 12000 - 480 - 4096 - 480));
        let mut s = CaptureStats::default();
        // 60 bursts (1.2 s: the ring's end passed), each period's samples its number
        let mut n = 0i16;
        for burst in 0..60u64 {
            for _ in 0..4 {
                n += 1;
                ring.put(&[n * 2; PERIOD_FRAMES], 1000 * MS + burst * 20 * MS, &mut s);
            }
        }
        assert_eq!((s.ring_periods, s.late, s.early), (240, 0, 0));
        assert_eq!((s.ahead_min, s.ahead_max), (1920, 1920 + 720));
        let ring_now = ring_frames(&ram, a, b_off, FRAMES);
        // period k (1-based) went to 100 + 1920 + 240 (k - 1), at half the volume (older ones, read by iOS, are zeroed)
        for k in [225i16, 235, 240] {
            let at = (100 + 1920 + 240 * (k as usize - 1)) % FRAMES;
            assert!(ring_now[at..at + PERIOD_FRAMES].iter().all(|&v| v == k), "period {k}");
        }
        // nothing of the 0x55 fill is left where iOS reads next: the frames after the newest are zeroed
        let newest = (100 + 1920 + 240 * 240) % FRAMES;
        assert!((newest..newest + 2000).all(|i| ring_now[i % FRAMES] == 0));
    }

    /// fix-mic-ring: a period that comes after iOS read its place (the host late by 200 ms) moves the stream to the
    /// clock again, the frames between are silence (not the last ring's audio), and the lead grows by 10 ms; a burst
    /// too far ahead of the clock (a backlog) is taken back to the lead.
    #[test]
    fn the_host_ring_slips_late_and_early_periods_back_onto_the_clock() {
        install();
        const FRAMES: usize = 12000;
        let ram = GuestRam::new(0x8000);
        ram.fill(0, 0x55, FRAMES * 2);
        let req = ring_request(FRAMES as u32, &[(ram.pa(0), (FRAMES * 2) as u64)], 0, 65536, 480);
        let mut ring = HostRing::from_request(&req, req.len(), 0).unwrap();
        let mut s = CaptureStats::default();
        ring.put(&[1; PERIOD_FRAMES], 0, &mut s); // at 1920
        assert!(ring_frames(&ram, FRAMES * 2, 0, FRAMES)[1920..2160].iter().all(|&v| v == 1));
        ring.put(&[2; PERIOD_FRAMES], 200 * MS, &mut s); // its place 2160, the clock at 9600: late
        assert_eq!((s.late, s.gap_frames, ring.lead), (1, 9600 + 2400 - 2160, 2400));
        let r = ring_frames(&ram, FRAMES * 2, 0, FRAMES);
        assert!(r[2160..12000].iter().all(|&v| v == 0), "the gap is silence");
        assert!(
            r[PERIOD_FRAMES..4784].iter().all(|&v| v == 0),
            "period 1's place, read by iOS, zeroed for the next cycle"
        );
        assert!(r[..PERIOD_FRAMES].iter().all(|&v| v == 2), "period 2 at 9600 + 2400 = 12000, the ring's start");
        // 40 periods at once (200 ms of a backlog): past the most ahead, taken back to the lead
        for _ in 0..40 {
            ring.put(&[3; PERIOD_FRAMES], 200 * MS, &mut s);
        }
        assert!(s.early >= 1);
        assert!(s.ahead_max <= ring.max_ahead as i64);
        assert_eq!(s.ring_periods, 42);
    }

    /// fix-mic-ring: a ring too small for the lead, a burst and the HAL's reads, or not in guest RAM, is refused (the
    /// guest then keeps its receive buffers, as before).
    #[test]
    fn the_host_ring_refuses_what_it_cannot_write() {
        install();
        let ram = GuestRam::new(0x8000);
        let small = ring_request(4800, &[(ram.pa(0), 9600)], 0, 65536, 480);
        assert_eq!(HostRing::from_request(&small, small.len(), 0).err(), Some(S_BAD_MSG));
        let short = ring_request(12000, &[(ram.pa(0), 20000)], 0, 65536, 480);
        assert_eq!(HostRing::from_request(&short, short.len(), 0).err(), Some(S_BAD_MSG));
        let none = ring_request(12000, &[], 0, 65536, 480);
        assert_eq!(HostRing::from_request(&none, none.len(), 0).err(), Some(S_BAD_MSG));
    }

    /// fix-mic-ring end to end through the control queue: START, CAPTURE_RING (answered with the lead), and the
    /// capture thread writes the helper's periods into the ring with no receive buffer taken; STOP lets go of it.
    #[test]
    fn capture_writes_the_ring_the_guest_gave_through_the_control_queue() {
        struct Periods(Mutex<std::collections::VecDeque<Result<Vec<i16>, i32>>>);
        impl AudioBackend for Periods {
            fn start(&self, _output: bool, _rate: u32, _channels: u32) -> Result<(), i32> {
                Ok(())
            }
            fn stop(&self, _output: bool) -> Result<(), i32> {
                Ok(())
            }
            fn write(&self, pcm: &[i16]) -> usize {
                pcm.len() / 2
            }
            fn read(&self, pcm: &mut [i16]) -> i32 {
                std::thread::sleep(Duration::from_millis(5));
                let next = self.0.lock().unwrap().pop_front();
                match next {
                    Some(Ok(v)) => {
                        pcm[..v.len()].copy_from_slice(&v);
                        v.len() as i32
                    }
                    Some(Err(e)) => -e,
                    None => 0,
                }
            }
        }
        install();
        let q = (1..=8i16).map(|k| Ok(vec![k; PERIOD_FRAMES])).collect();
        let dev = create(0, 46, Arc::new(Periods(Mutex::new(q))) as Arc<dyn AudioBackend>).unwrap();
        const BUF: usize = 0x10000;
        let ram = GuestRam::new(BUF + 0x20000);
        let ring_off = BUF + 0x8000;
        let mut drv = Driver::up(dev.clone(), 0, 4, 32, ram.pa(0)).unwrap();
        let slot_off = |i: usize| BUF + i * 0x800;
        let slot_pa = |i: usize| ram.pa(slot_off(i));
        let control = |drv: &mut Driver, request: &[u8]| -> (u32, u32) {
            ram.write(slot_off(0), request);
            ram.fill(slot_off(1), 0, 8);
            drv.post(Q_CONTROL, &[(slot_pa(0), request.len() as u32, false), (slot_pa(1), 8, true)]);
            assert!(drv.reap(Q_CONTROL).is_some_and(|(_, n)| n >= 4));
            (ram.u32(slot_off(1)), ram.u32(slot_off(1) + 4))
        };
        let mut params = u32s(&[R_PCM_SET_PARAMS, 1, 7680, 480, 0]);
        params.extend([1u8, FMT_S16, RATE_48000, 0]);
        assert_eq!(control(&mut drv, &params).0, S_OK);
        let req = ring_request(12000, &[(ram.pa(ring_off), 24000)], 0, 65536, 480);
        assert_eq!(control(&mut drv, &req).0, S_BAD_MSG, "no ring before START");
        assert_eq!(control(&mut drv, &u32s(&[R_PCM_START, 1])).0, S_OK);
        assert_eq!(control(&mut drv, &req), (S_OK, 1920));
        let deadline = Instant::now() + Duration::from_secs(5);
        while dev.lock().stats.get().ring_periods < 8 {
            assert!(Instant::now() < deadline, "{} periods written", dev.lock().stats.get().ring_periods);
            std::thread::sleep(Duration::from_millis(2));
        }
        let bytes = ram.read(ring_off, 24000);
        let r: Vec<i16> = bytes.as_chunks::<2>().0.iter().copied().map(i16::from_le_bytes).collect();
        for k in 1..=8i16 {
            assert_eq!(r.iter().filter(|&&v| v == k).count(), PERIOD_FRAMES, "period {k} written once");
        }
        assert_eq!(dev.lock().stats.get().given, 0, "no receive buffer used");
        assert_eq!(control(&mut drv, &u32s(&[R_PCM_STOP, 1])).0, S_OK);
        assert!(dev.lock().ring.borrow().is_none());
    }
}
