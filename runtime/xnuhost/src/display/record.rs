//! The screen recorder (2026-12-12; `oneios-tool phone screen-record --seconds N OUT_DIR`, docs/booter.md "The screen
//! recorder"). In a takeover session Android's `screenrecord` does not see iOS's frames (they do not go through
//! SurfaceFlinger's capture), and iOS's own recording adds its load to what it records. Here every frame the guest
//! presents (display::post's direct frames, display::flush's copied ones) is taken as xnuhost sees it, downscaled by a
//! whole factor (point samples: the middle pixel of each SCALE x SCALE block), as 8-bit R,G,B, with the time it was
//! presented.
//!
//! Cost: none when not recording but one relaxed atomic load a frame (and a thread blocked in open(2) on a FIFO).
//! While recording the present path queues the frame's segment list (an Arc clone) and returns; the recorder's own
//! thread (`xh-screenrec`, an ordinary thread) reads the samples from guest RAM and writes them. A frame the thread
//! has not reached before the guest presents the same surface again is marked `reused` (its pixels may be the next
//! frame's); more than QUEUE_MAX frames behind, a frame is dropped and counted.
//!
//! Control: `<session>/screen-record`, a FIFO made at the start; a line `SECONDS [SCALE]` written into it records for
//! SECONDS (1-120) at 1/SCALE (1-8, 3 by default) into `<session>/screen-record.d/` (`frames.rgb`: the frames one
//! after another, `frames.tsv`: a header line, then a line a frame: number, present time and copy time in ns of
//! CLOCK_MONOTONIC, flags). At the end the summary line goes to the log, to `summary.txt` and, when a reader has it
//! open, to the FIFO `<session>/screen-record.done` (the tool waits there: no polling).

use std::collections::VecDeque;
use std::io::{BufWriter, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::Duration;

use xh_core::{loge, logi, pixels};

use super::Frame;
use crate::gpu3d::Entry;
use crate::virtio_gpu::BlobEntries;

/// Recording now: the present path's only look when not.
static ON: AtomicBool = AtomicBool::new(false);
static QUEUE: OnceLock<(Mutex<Queue>, Condvar)> = OnceLock::new();

const QUEUE_MAX: usize = 8;
const SECONDS_MAX: u32 = 120;
const SCALE_DEFAULT: u32 = 3;
const SCALE_MAX: u32 = 8;
pub const REQUEST: &str = "screen-record";
pub const DONE: &str = "screen-record.done";
pub const DIR: &str = "screen-record.d";

enum Source {
    /// A direct frame: rows of `stride` bytes from `offset` of the guest segments, B,G,R,X.
    Guest { entries: BlobEntries, offset: u64, stride: u32 },
    /// xnuhost's own frame (the copied path).
    Host(Frame),
}

struct Job {
    src: Source,
    width: u32,
    height: u32,
    seq: u64,
    present_ns: u64,
}

#[derive(Default)]
struct Queue {
    jobs: VecDeque<Job>,
    dropped: u64,
    /// Each guest surface's last present (its segment list's address, its seq): a frame copied after its surface was
    /// presented again is `reused`.
    last: Vec<(usize, u64)>,
    host_seq: u64,
}

fn now_ns() -> u64 {
    xh_core::time::monotonic_ns()
}

fn queue() -> &'static (Mutex<Queue>, Condvar) {
    QUEUE.get_or_init(Default::default)
}

fn push(src: Source, width: u32, height: u32, seq: Option<u64>) {
    let present_ns = now_ns();
    let (m, cv) = queue();
    let mut q = m.lock().unwrap_or_else(|e| e.into_inner());
    let seq = match (&src, seq) {
        (Source::Guest { entries, .. }, Some(seq)) => {
            let key = std::sync::Arc::as_ptr(entries) as usize;
            match q.last.iter_mut().find(|(k, _)| *k == key) {
                Some(l) => l.1 = seq,
                None => {
                    if q.last.len() == 16 {
                        q.last.remove(0);
                    }
                    q.last.push((key, seq));
                }
            }
            seq
        }
        _ => {
            q.host_seq += 1;
            q.host_seq
        }
    };
    if q.jobs.len() >= QUEUE_MAX {
        q.dropped += 1;
        return;
    }
    q.jobs.push_back(Job { src, width, height, seq, present_ns });
    cv.notify_one();
}

/// A direct frame presented (display::post, after it was posted).
pub(super) fn guest_frame(entries: &BlobEntries, offset: u64, stride: u32, width: u32, height: u32, seq: u64) {
    if !ON.load(Ordering::Relaxed) {
        return;
    }
    push(Source::Guest { entries: entries.clone(), offset, stride }, width, height, Some(seq));
}

/// xnuhost's frame changed (display::flush).
pub(super) fn host_frame(frame: &Frame) {
    if !ON.load(Ordering::Relaxed) || frame.format != pixels::BGRX8 {
        return;
    }
    push(Source::Host(*frame), frame.width, frame.height, None);
}

/// The FIFOs made, and the thread that waits on the request one. Nothing without a session folder.
pub(super) fn start(session: &str) {
    if session.is_empty() {
        return;
    }
    let request = format!("{session}/{REQUEST}");
    let done = format!("{session}/{DONE}");
    for path in [&request, &done] {
        let _ = std::fs::remove_file(path);
        let Ok(c) = std::ffi::CString::new(path.as_bytes()) else { return };
        // SAFETY: a NUL-terminated path.
        if unsafe { libc::mkfifo(c.as_ptr(), 0o600) } != 0 {
            loge!("display: screen recorder: mkfifo {}: {}", path, std::io::Error::last_os_error());
            return;
        }
    }
    let session = session.to_string();
    let spawned = std::thread::Builder::new().name("xh-screenrec".into()).spawn(move || control_main(&session));
    if let Err(e) = spawned {
        loge!("display: screen recorder: no thread: {}", e);
    }
}

/// `SECONDS [SCALE]`: None for anything else.
fn parse(line: &str) -> Option<(u32, u32)> {
    let mut w = line.split_whitespace();
    let seconds: u32 = w.next()?.parse().ok().filter(|s| (1..=SECONDS_MAX).contains(s))?;
    let scale = match w.next() {
        Some(s) => s.parse().ok().filter(|s| (1..=SCALE_MAX).contains(s))?,
        None => SCALE_DEFAULT,
    };
    w.next().is_none().then_some((seconds, scale))
}

fn control_main(session: &str) {
    let request = format!("{session}/{REQUEST}");
    loop {
        // blocks until a writer opens it: the recorder costs nothing until asked
        let mut line = String::new();
        match std::fs::File::open(&request) {
            Ok(mut f) => {
                let _ = Read::take(&mut f, 64).read_to_string(&mut line);
            }
            Err(e) => {
                loge!("display: screen recorder: {}: {}; off", request, e);
                return;
            }
        }
        let Some((seconds, scale)) = parse(&line) else {
            logi!(
                "display: screen recorder: {:?} is not SECONDS (1-{}) [SCALE (1-{})]: nothing done",
                line.trim(),
                SECONDS_MAX,
                SCALE_MAX
            );
            continue;
        };
        let summary = match record(session, seconds, scale) {
            Ok(s) => s,
            Err(e) => format!("display: screen recorder: failed: {e}"),
        };
        logi!("{}", summary);
        let _ = std::fs::write(format!("{session}/{DIR}/summary.txt"), format!("{summary}\n"));
        tell_done(&format!("{session}/{DONE}"), &summary);
    }
}

/// The summary into the done FIFO when a reader has it open (O_NONBLOCK: never waits for one).
fn tell_done(path: &str, summary: &str) {
    let Ok(c) = std::ffi::CString::new(path.as_bytes()) else { return };
    // SAFETY: a NUL-terminated path; the descriptor is closed below.
    let fd = unsafe { libc::open(c.as_ptr(), libc::O_WRONLY | libc::O_NONBLOCK | libc::O_CLOEXEC) };
    if fd < 0 {
        return; // nobody waits (ENXIO)
    }
    let text = format!("{summary}\n");
    // SAFETY: writes our buffer to our descriptor, then closes it.
    unsafe {
        libc::write(fd, text.as_ptr().cast(), text.len());
        libc::close(fd);
    }
}

#[derive(Default)]
struct Totals {
    frames: u64,
    reused: u64,
    other_size: u64,
    unreadable: u64,
    copy_ns: u64,
    copy_max_ns: u64,
    size: Option<(u32, u32)>,
}

fn record(session: &str, seconds: u32, scale: u32) -> std::io::Result<String> {
    let dir = format!("{session}/{DIR}");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let mut rgb = BufWriter::with_capacity(4 << 20, std::fs::File::create(format!("{dir}/frames.rgb"))?);
    let mut tsv = BufWriter::new(std::fs::File::create(format!("{dir}/frames.tsv"))?);
    let (m, cv) = queue();
    {
        let mut q = m.lock().unwrap_or_else(|e| e.into_inner());
        q.jobs.clear();
        q.dropped = 0;
    }
    logi!("display: screen recorder: {} s at 1/{} into {}", seconds, scale, dir);
    let start = now_ns();
    let end = start + u64::from(seconds) * 1_000_000_000;
    ON.store(true, Ordering::Release);
    let mut t = Totals::default();
    let mut buf = Vec::new();
    loop {
        let job = {
            let mut q = m.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if let Some(j) = q.jobs.pop_front() {
                    break Some((j, q.last.clone()));
                }
                let now = now_ns();
                if now >= end || !ON.load(Ordering::Relaxed) {
                    break None;
                }
                q = cv.wait_timeout(q, Duration::from_nanos(end - now)).unwrap_or_else(|e| e.into_inner()).0;
            }
        };
        if now_ns() >= end {
            ON.store(false, Ordering::Release);
        }
        let Some((job, last)) = job else { break };
        let from = now_ns();
        let (w, h) = (job.width / scale, job.height / scale);
        if *t.size.get_or_insert_with(|| {
            let _ = writeln!(
                tsv,
                "# oneios screen-record: width {w} height {h} scale {scale} source {}x{} rgb24; seq\tpresent_ns\tcopied_ns\tflags",
                job.width, job.height
            );
            (w, h)
        }) != (w, h)
        {
            t.other_size += 1;
            continue;
        }
        buf.resize(w as usize * h as usize * 3, 0);
        let ok = match &job.src {
            Source::Guest { entries, offset, stride } => sample_guest(entries, *offset, *stride, w, h, scale, &mut buf),
            Source::Host(f) => sample_host(f, w, h, scale, &mut buf),
        };
        if !ok {
            t.unreadable += 1;
            continue;
        }
        let copied = now_ns();
        let reused = match &job.src {
            Source::Guest { entries, .. } => {
                let key = std::sync::Arc::as_ptr(entries) as usize;
                last.iter().any(|&(k, s)| k == key && s > job.seq)
            }
            Source::Host(_) => false,
        };
        rgb.write_all(&buf)?;
        writeln!(tsv, "{}\t{}\t{}\t{}", job.seq, job.present_ns, copied, if reused { "reused" } else { "-" })?;
        t.frames += 1;
        t.reused += u64::from(reused);
        let took = copied - from;
        t.copy_ns += took;
        t.copy_max_ns = t.copy_max_ns.max(took);
    }
    ON.store(false, Ordering::Release);
    // what was queued before the end is written too: the loop above ends only with the queue empty
    rgb.flush()?;
    tsv.flush()?;
    let dropped = m.lock().unwrap_or_else(|e| e.into_inner()).dropped;
    let span = (now_ns() - start) as f64 / 1e9;
    let (w, h) = t.size.unwrap_or((0, 0));
    Ok(format!(
        "display: screen recorder: {} frames in {:.1} s ({:.1}/s) at {}x{} (1/{}) into {}; {} dropped (the recorder {} \
         behind), {} reused (the surface presented again before its copy), {} of another size, {} not in RAM; the copy \
         {:.2} ms a frame, at most {:.2}",
        t.frames,
        span,
        t.frames as f64 / span.max(0.001),
        w,
        h,
        scale,
        dir,
        dropped,
        QUEUE_MAX,
        t.reused,
        t.other_size,
        t.unreadable,
        if t.frames != 0 { t.copy_ns as f64 / t.frames as f64 / 1e6 } else { 0.0 },
        t.copy_max_ns as f64 / 1e6
    ))
}

/// The guest's segments as host memory: (offset in the blob, length, host address); None if one is not RAM.
fn segments(entries: &[Entry]) -> Option<Vec<(u64, u64, *const u8)>> {
    let mut at = 0u64;
    let mut out = Vec::with_capacity(entries.len());
    for e in entries {
        let len = u64::from(e.length);
        let p = crate::mem::ram(e.addr, len)?;
        out.push((at, len, p.as_ptr() as *const u8));
        at += len;
    }
    Some(out)
}

/// The middle pixel of each SCALE x SCALE block of a guest frame into `out` (R,G,B); false: a pixel not in RAM.
fn sample_guest(entries: &[Entry], offset: u64, stride: u32, w: u32, h: u32, scale: u32, out: &mut [u8]) -> bool {
    segments(entries).is_some_and(|segs| sample_segments(&segs, offset, stride, w, h, scale, out))
}

/// The same over segments (offset in the blob, length, host address).
fn sample_segments(
    segs: &[(u64, u64, *const u8)],
    offset: u64,
    stride: u32,
    w: u32,
    h: u32,
    scale: u32,
    out: &mut [u8],
) -> bool {
    let mut i = 0usize; // the segment of the last pixel: offsets only rise
    let mut o = 0usize;
    for oy in 0..h {
        let row = offset + u64::from(oy * scale + scale / 2) * u64::from(stride);
        for ox in 0..w {
            let at = row + u64::from(ox * scale + scale / 2) * 4;
            while i < segs.len() && at >= segs[i].0 + segs[i].1 {
                i += 1;
            }
            if i == segs.len() || at < segs[i].0 || at + 4 > segs[i].0 + segs[i].1 {
                return false;
            }
            // SAFETY: inside the segment's memory (mem::ram checked the whole segment); a read racing the guest's
            // writer only sees old or new pixels.
            let px = unsafe { std::ptr::read_unaligned(segs[i].2.add((at - segs[i].0) as usize) as *const [u8; 4]) };
            out[o..o + 3].copy_from_slice(&[px[2], px[1], px[0]]);
            o += 3;
        }
    }
    true
}

/// The same of xnuhost's frame (B,G,R,X 8-bit).
fn sample_host(f: &Frame, w: u32, h: u32, scale: u32, out: &mut [u8]) -> bool {
    let len = f.stride as usize * f.height as usize;
    let mut o = 0usize;
    for oy in 0..h {
        let row = (oy * scale + scale / 2) as usize * f.stride as usize;
        for ox in 0..w {
            let at = row + (ox * scale + scale / 2) as usize * 4;
            if at + 4 > len {
                return false;
            }
            // SAFETY: inside the frame's mapping (Frame's contract); a racing write only gives old or new pixels.
            let px = unsafe { std::ptr::read_unaligned(f.as_ptr().add(at) as *const [u8; 4]) };
            out[o..o + 3].copy_from_slice(&[px[2], px[1], px[0]]);
            o += 3;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_line() {
        assert_eq!(parse("10\n"), Some((10, 3)));
        assert_eq!(parse("5 4"), Some((5, 4)));
        assert_eq!(parse("0"), None);
        assert_eq!(parse("121"), None);
        assert_eq!(parse("5 9"), None);
        assert_eq!(parse("5 2 1"), None);
        assert_eq!(parse("x"), None);
    }

    #[test]
    fn samples_across_segments() {
        // a 6x6 B,G,R,X frame over guest "segments" of 20 bytes (rows of 24 straddle them)
        let mut ram = [0u8; 6 * 24];
        for (p, px) in ram.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            px.copy_from_slice(&[p as u8, 100 + p as u8, 200, 0]);
        }
        let mut segs = Vec::new();
        for (k, c) in ram.chunks(20).enumerate() {
            segs.push((k as u64 * 20, c.len() as u64, c.as_ptr()));
        }
        let mut out = vec![0u8; 2 * 2 * 3];
        assert!(sample_segments(&segs, 0, 24, 2, 2, 3, &mut out));
        // pixels (1,1)=7, (4,1)=10, (1,4)=25, (4,4)=28
        assert_eq!(out, [200, 107, 7, 200, 110, 10, 200, 125, 25, 200, 128, 28]);
        // a segment list that ends short of the frame: refused
        assert!(!sample_segments(&segs[..5], 0, 24, 2, 2, 3, &mut out));
    }
}
