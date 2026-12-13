//! `oneios-tool phone screen-record --seconds N [--scale S] OUT_DIR` and `oneios-tool screen-frames DIR` (2026-12-12):
//! every frame iOS presents during a takeover session, as xnuhost gets it, and a frame-by-frame reading of them.
//!
//! In a takeover session Android's `screenrecord` does not see iOS's frames (they do not go through SurfaceFlinger's
//! capture), and iOS's own screen recording adds its load to what it records. xnuhost's recorder
//! (runtime/xnuhost/src/display/record.rs) takes each frame at its present, downscaled by a whole factor, into
//! `session/screen-record.d/`; it is asked through the FIFO `session/screen-record` and says its summary into the FIFO
//! `session/screen-record.done`, where this command waits (no polling). The frames are then copied here and removed
//! from the phone.
//!
//! `screen-frames` reads them: each frame's interval, the repeats (a frame the same as the one before), and the change
//! of the field of view between two frames inside a region (by default the camera app's preview): the zoom factor
//! that best maps the frame before onto this one, searched in log steps, with the brightness of each taken out. Lines
//! in `DIR/frames-analysis.tsv`, a summary on the standard output; `--mp4 FILE` also writes the frames as a video at a
//! constant rate (each frame held until the next one's present), through ffmpeg.

use crate::adb::{plain, Adb, STAGE};
use anyhow::{bail, Context, Result};
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const RGB: &str = "frames.rgb";
const TSV: &str = "frames.tsv";
const SUMMARY: &str = "summary.txt";
const ANALYSIS: &str = "frames-analysis.tsv";

/// The phone's side: refuse without a session or a recorder; wait on the done FIFO while the request runs.
pub fn phone_script(session: &str, seconds: u32, scale: u32) -> String {
    format!(
        "S={session}\n\
         [ -p $S/screen-record ] || {{ echo 'no $S/screen-record: no session, or a runtime from before the screen \
         recorder'; exit 3; }}\n\
         timeout {wait} cat $S/screen-record.done > $S/screen-record.said &\n\
         r=$!\n\
         echo '{seconds} {scale}' | timeout 5 tee $S/screen-record > /dev/null || {{ echo 'xnuhost did not take the \
         request (is it running?)'; kill $r; exit 4; }}\n\
         wait $r\n\
         cat $S/screen-record.said\n\
         rm -f $S/screen-record.said\n\
         [ -s $S/screen-record.d/frames.tsv ] || {{ echo 'no frames written'; exit 5; }}\n",
        wait = seconds + 60
    )
}

pub fn record(adb: &Adb, seconds: u32, scale: u32, out: &Path, keep: bool) -> Result<()> {
    if !(1..=120).contains(&seconds) || !(1..=8).contains(&scale) {
        bail!("--seconds 1-120 and --scale 1-8");
    }
    if !adb.session_open()? {
        bail!("no session: screen-record records iOS's frames during a takeover session");
    }
    let session = format!("{STAGE}/session");
    let dir = format!("{session}/screen-record.d");
    plain(&dir, "the recorder's folder")?;
    std::fs::create_dir_all(out).with_context(|| out.display().to_string())?;
    println!("screen-record: {seconds} s at 1/{scale}, every frame iOS presents (xnuhost's recorder)");
    let said = adb.root_ok(&phone_script(&session, seconds, scale), "the screen recording")?;
    print!("{said}");
    for name in [TSV, SUMMARY, RGB] {
        let path = out.join(name);
        let mut child = adb.exec_out(&adb.root_cmd(&format!("cat {dir}/{name}")))?;
        let mut from = child.stdout.take().expect("piped");
        let mut file = std::fs::File::create(&path).with_context(|| path.display().to_string())?;
        let bytes = std::io::copy(&mut from, &mut file).with_context(|| format!("copying {name}"))?;
        let status = child.wait().context("waiting for adb")?;
        if !status.success() {
            bail!("adb exec-out cat {dir}/{name} ended with {status}");
        }
        println!("screen-record: {} ({bytes} bytes)", path.display());
    }
    if !keep {
        let _ = adb.root(&format!("rm -rf {dir}\n"));
    }
    println!("screen-record: read them with oneios-tool screen-frames {}", out.display());
    Ok(())
}

// ---- the reading ---------------------------------------------------------------------------------------------------

#[derive(clap::Args, Debug)]
pub struct FramesArgs {
    /// The folder `phone screen-record` wrote
    pub dir: PathBuf,
    /// The region measured, in fractions of the frame: X0,Y0,X1,Y1 (the iPhone camera app's 4:3 preview by default)
    #[arg(long, default_value = SCREEN_ROI)]
    pub roi: String,
    /// The steps of the field of view listed, at least this many percent
    #[arg(long, default_value_t = 9.5)]
    pub over: f64,
    /// Also write the frames as an H.264 video at a constant rate (ffmpeg)
    #[arg(long, value_name = "FILE")]
    pub mp4: Option<PathBuf>,
    /// The video's rate
    #[arg(long, default_value_t = 120)]
    pub fps: u32,
    /// Read a movie instead (iOS's recorded .MOV, an .mp4): its frames decoded by ffmpeg into DIR at their own times,
    /// then measured the same way (the region the whole picture but a 5% margin unless --roi is given)
    #[arg(long, value_name = "FILE")]
    pub movie: Option<PathBuf>,
    /// The width the movie's frames are measured at (the height kept to the picture's aspect)
    #[arg(long, default_value_t = 480)]
    pub movie_width: usize,
}

/// The region `screen-frames` measures by default: the iPhone camera app's 4:3 preview in a screen recording.
pub const SCREEN_ROI: &str = "0.10,0.25,0.90,0.65";
/// The region of a movie's frames by default: the whole picture but a 5% margin.
pub const MOVIE_ROI: &str = "0.05,0.05,0.95,0.95";

/// A movie's frame size at OUT_WIDTH: the stream's size turned by its rotation (a quarter turn swaps it), even.
pub fn movie_size(width: usize, height: usize, rotation: i64, out_width: usize) -> (usize, usize) {
    let (w, h) = if rotation.rem_euclid(180) == 90 { (height, width) } else { (width, height) };
    let ow = out_width.max(16) & !1;
    let oh = ((ow as f64 * h as f64 / w.max(1) as f64 / 2.0).round() as usize * 2).max(2);
    (ow, oh)
}

/// A movie's frames into DIR as `phone screen-record` writes them (frames.tsv with each frame's time, frames.rgb at
/// the size `movie_size` gives), through ffprobe and ffmpeg: a recorded movie read frame by frame like the screen.
pub fn movie_frames(movie: &Path, dir: &Path, out_width: usize) -> Result<(usize, usize, usize)> {
    std::fs::create_dir_all(dir)?;
    let probe = |entries: &str| -> Result<String> {
        let o = Command::new("ffprobe")
            .args(["-v", "error", "-select_streams", "v:0", "-show_entries", entries, "-of", "csv=p=0"])
            .arg(movie)
            .output()
            .context("ffprobe (install ffmpeg for --movie)")?;
        if !o.status.success() {
            bail!("ffprobe {}: {}", movie.display(), String::from_utf8_lossy(&o.stderr).trim());
        }
        Ok(String::from_utf8_lossy(&o.stdout).into_owned())
    };
    let dims = probe("stream=width,height")?;
    let mut d = dims.trim().split(',').map(|v| v.trim().parse::<usize>());
    let (w, h) = match (d.next(), d.next()) {
        (Some(Ok(w)), Some(Ok(h))) => (w, h),
        _ => bail!("ffprobe {}: no size in {dims:?}", movie.display()),
    };
    let rotation = probe("stream_side_data=rotation")?
        .split(|c: char| !(c.is_ascii_digit() || c == '-'))
        .find_map(|t| t.parse::<i64>().ok())
        .unwrap_or(0);
    let times: Vec<u64> = probe("frame=best_effort_timestamp_time")?
        .lines()
        .filter_map(|l| l.trim().trim_end_matches(',').parse::<f64>().ok())
        .map(|s| (s * 1e9).round() as u64)
        .collect();
    let (ow, oh) = movie_size(w, h, rotation, out_width);
    let mut tsv = format!(
        "# oneios screen-record: width {ow} height {oh} scale 1 source {w}x{h} rgb24 (movie {}); seq\tpresent_ns\tcopied_ns\tflags\n",
        movie.display()
    );
    for (i, t) in times.iter().enumerate() {
        tsv += &format!("{i}\t{t}\t0\t-\n");
    }
    std::fs::write(dir.join(TSV), tsv)?;
    let status = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(movie)
        .args(["-vf", &format!("scale={ow}:{oh}"), "-fps_mode", "passthrough", "-f", "rawvideo", "-pix_fmt", "rgb24"])
        .arg(dir.join(RGB))
        .status()
        .context("ffmpeg (install it for --movie)")?;
    if !status.success() {
        bail!("ffmpeg ended with {status}");
    }
    println!(
        "screen-frames: {} frames of {} ({w}x{h}, turned {rotation}) at {ow}x{oh} into {}",
        times.len(),
        movie.display(),
        dir.display()
    );
    Ok((times.len(), ow, oh))
}

#[derive(Debug, Clone, PartialEq)]
pub struct Header {
    pub width: usize,
    pub height: usize,
    pub scale: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub seq: u64,
    pub present_ns: u64,
    pub reused: bool,
}

pub fn parse_header(line: &str) -> Option<Header> {
    let mut w = line.split_whitespace();
    let mut get = |key: &str| -> Option<u64> {
        w.by_ref().skip_while(|t| *t != key).nth(1).and_then(|v| v.trim_end_matches(';').parse().ok())
    };
    let width = get("width")? as usize;
    let height = get("height")? as usize;
    let scale = get("scale")? as u32;
    (width > 0 && height > 0).then_some(Header { width, height, scale })
}

pub fn parse_line(line: &str) -> Option<Line> {
    let mut f = line.split('\t');
    let seq = f.next()?.parse().ok()?;
    let present_ns = f.next()?.parse().ok()?;
    let _copied = f.next()?;
    let reused = f.next()?.trim() == "reused";
    Some(Line { seq, present_ns, reused })
}

/// A frame's luma (8-bit, BT.601 weights) from R,G,B.
fn luma(rgb: &[u8], out: &mut Vec<f32>) {
    out.clear();
    out.extend(rgb.chunks_exact(3).map(|p| 0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32));
}

#[derive(Debug, Clone, Copy)]
pub struct Roi {
    pub x0: usize,
    pub y0: usize,
    pub x1: usize,
    pub y1: usize,
}

pub fn parse_roi(s: &str, w: usize, h: usize) -> Result<Roi> {
    let v: Vec<f64> = s.split(',').map(|t| t.trim().parse::<f64>()).collect::<Result<_, _>>().context("--roi")?;
    let ok = v.len() == 4 && v.iter().all(|f| (0.0..=1.0).contains(f)) && v[0] < v[2] && v[1] < v[3];
    if !ok {
        bail!("--roi X0,Y0,X1,Y1: fractions, X0 < X1 and Y0 < Y1");
    }
    let r = Roi {
        x0: (v[0] * w as f64) as usize,
        y0: (v[1] * h as f64) as usize,
        x1: ((v[2] * w as f64) as usize).min(w),
        y1: ((v[3] * h as f64) as usize).min(h),
    };
    if r.x1 - r.x0 < 16 || r.y1 - r.y0 < 16 {
        bail!("--roi: under 16 pixels across");
    }
    Ok(r)
}

fn bilinear(img: &[f32], w: usize, h: usize, x: f32, y: f32) -> Option<f32> {
    if x < 0.0 || y < 0.0 || x > (w - 1) as f32 || y > (h - 1) as f32 {
        return None;
    }
    let (x0, y0) = (x as usize, y as usize);
    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let a = img[y0 * w + x0] * (1.0 - fx) + img[y0 * w + x1] * fx;
    let b = img[y1 * w + x0] * (1.0 - fx) + img[y1 * w + x1] * fx;
    Some(a * (1.0 - fy) + b * fy)
}

/// The mean absolute difference, brightness taken out, between `cur` in the region and `prev` magnified by `s` about
/// the region's middle (s > 1: `cur` shows a narrower field), one sample in `step` each way; None when too little of
/// the region maps inside.
fn cost(prev: &[f32], cur: &[f32], w: usize, h: usize, r: Roi, s: f32, step: usize) -> Option<f32> {
    let (cx, cy) = ((r.x0 + r.x1) as f32 / 2.0, (r.y0 + r.y1) as f32 / 2.0);
    let (mut a, mut b, mut n) = (Vec::new(), Vec::new(), 0usize);
    for y in (r.y0..r.y1).step_by(step) {
        for x in (r.x0..r.x1).step_by(step) {
            n += 1;
            if let Some(p) = bilinear(prev, w, h, cx + (x as f32 - cx) / s, cy + (y as f32 - cy) / s) {
                a.push(cur[y * w + x]);
                b.push(p);
            }
        }
    }
    if a.len() * 2 < n {
        return None;
    }
    let (ma, mb) = (a.iter().sum::<f32>() / a.len() as f32, b.iter().sum::<f32>() / b.len() as f32);
    Some(a.iter().zip(&b).map(|(x, y)| ((x - ma) - (y - mb)).abs()).sum::<f32>() / a.len() as f32)
}

/// The cost of a step of `l` (the log of the field): a zoom out measured the other way round (`prev` in the region
/// against `cur` magnified), so that the region always maps inside the frame.
fn cost_either(prev: &[f32], cur: &[f32], w: usize, h: usize, r: Roi, l: f64, step: usize) -> Option<f32> {
    if l >= 0.0 {
        cost(prev, cur, w, h, r, l.exp() as f32, step)
    } else {
        cost(cur, prev, w, h, r, (-l).exp() as f32, step)
    }
}

/// The widest step searched, in the log of the field: 11 times either way (zm140's 8x -> 1x showed a 9 times jump; the
/// first search, 1.49 times, printed its limit for every larger step).
pub const ZOOM_SEARCH: f64 = 2.4;

/// The zoom factor from `prev` to `cur` (1: the same field), the cost at it and at 1, and whether the best lies at the
/// edge of the search (a step not measured).
pub fn zoom_step(prev: &[f32], cur: &[f32], w: usize, h: usize, r: Roi) -> (f64, f32, f32, bool) {
    let at1 = cost(prev, cur, w, h, r, 1.0, 2).unwrap_or(f32::MAX);
    let search = |from: f64, to: f64, by: f64, step: usize, best: &mut (f64, f32)| {
        let mut l = from;
        while l <= to + 1e-9 {
            if let Some(c) = cost_either(prev, cur, w, h, r, l, step) {
                if c < best.1 {
                    *best = (l, c);
                }
            }
            l += by;
        }
    };
    // coarse (one sample in 4), then the best's neighbourhood (one in 2)
    let mut coarse = (0.0f64, cost(prev, cur, w, h, r, 1.0, 4).unwrap_or(f32::MAX));
    search(-ZOOM_SEARCH, ZOOM_SEARCH, 0.04, 4, &mut coarse);
    let mut best = (0.0f64, at1);
    search(coarse.0 - 0.04, coarse.0 + 0.04, 0.002, 2, &mut best);
    (best.0.exp(), best.1, at1, best.0.abs() >= ZOOM_SEARCH - 0.04)
}

/// The share of the frame's width the picture covers in the region's rows: the columns between the first and the last
/// that are not black (mean luma under 3 and none over 8: the plug-in's black around a picture placed smaller).
pub fn picture_share(img: &[f32], w: usize, r: Roi) -> f64 {
    let black = |x: usize| {
        let (mut sum, mut max, mut n) = (0.0f32, 0.0f32, 0usize);
        for y in (r.y0..r.y1).step_by(2) {
            let v = img[y * w + x];
            sum += v;
            max = max.max(v);
            n += 1;
        }
        n == 0 || (sum / (n as f32) < 3.0 && max < 8.0)
    };
    match ((0..w).find(|&x| !black(x)), (0..w).rev().find(|&x| !black(x))) {
        (Some(a), Some(b)) => (b + 1 - a) as f64 / w as f64,
        _ => 0.0,
    }
}

fn mean_abs(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| (x - y).abs()).sum::<f32>() / a.len().max(1) as f32
}

/// The intervals while the picture changes: from the first frame that differs from the one before to the last
/// (`dts[k]` and `reps[k]` are frame k+1's). Before and after it iOS presents the same picture again at its idle rate
/// (10 Hz: a 100 ms interval each), which is no late frame; a recording longer than the gestures had p95 ~100 ms from
/// that tail alone (blob0, 2026-12-13). None when no frame changes.
fn changing_span(reps: &[bool]) -> Option<std::ops::Range<usize>> {
    let first = reps.iter().position(|r| !r)?;
    let last = reps.iter().rposition(|r| !r)?;
    // the intervals after the first changed frame up to the last one's
    Some(first + 1..last + 1)
}

/// `screen-frames: while the picture changes ...`: the interval figures over [`changing_span`] only.
fn changing_line(dts: &[f64], reps: &[bool], t0: u64, rows: &[Line]) -> String {
    let Some(r) = changing_span(reps) else {
        return "screen-frames: while the picture changes: no frame changes (every frame a repeat)".to_string();
    };
    let at = |k: usize| (rows[k].present_ns - t0) as f64 / 1e6;
    let (a, b) = (r.start, r.end);
    let d = &dts[r.clone()];
    let new = reps[r.clone()].iter().filter(|x| !**x).count();
    let span = (at(b) - at(a)) / 1e3;
    format!(
        "screen-frames: while the picture changes (frame {a} at {:.1} ms to frame {b} at {:.1} ms, {span:.2} s): {} \
         intervals, {new} new pictures ({:.1}/s); interval ms p50/p95/p99/max {:.1}/{:.1}/{:.1}/{:.1}, over 34 ms {}, \
         over 50 ms {}; {} frames outside it (the same picture, at iOS's idle rate: not late frames)",
        at(a),
        at(b),
        d.len(),
        new as f64 / span.max(1e-3),
        percentile(d, 0.5),
        percentile(d, 0.95),
        percentile(d, 0.99),
        percentile(d, 1.0),
        d.iter().filter(|&&x| x > 34.0).count(),
        d.iter().filter(|&&x| x > 50.0).count(),
        rows.len() - 1 - d.len()
    )
}

fn percentile(v: &[f64], p: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.total_cmp(b));
    s[((s.len() - 1) as f64 * p).round() as usize]
}

pub fn frames(a: &FramesArgs) -> Result<()> {
    let mut roi_text = a.roi.as_str();
    if let Some(m) = &a.movie {
        movie_frames(m, &a.dir, a.movie_width)?;
        if roi_text == SCREEN_ROI {
            roi_text = MOVIE_ROI;
        }
    }
    let tsv = a.dir.join(TSV);
    let text = std::fs::read_to_string(&tsv).with_context(|| tsv.display().to_string())?;
    let mut lines = text.lines();
    let header = lines.next().and_then(parse_header).context("frames.tsv: no header line")?;
    let rows: Vec<Line> = lines.filter_map(parse_line).collect();
    let (w, h) = (header.width, header.height);
    let size = w * h * 3;
    let rgb_path = a.dir.join(RGB);
    let have = std::fs::metadata(&rgb_path).with_context(|| rgb_path.display().to_string())?.len() as usize / size;
    if have < rows.len() {
        println!("screen-frames: {} frames listed, {have} in {RGB}: the first {have} read", rows.len());
    }
    let rows = &rows[..rows.len().min(have)];
    if rows.len() < 2 {
        bail!("screen-frames: {} frames: nothing to compare", rows.len());
    }
    let roi = parse_roi(roi_text, w, h)?;
    let mut rgb = BufReader::with_capacity(8 << 20, std::fs::File::open(&rgb_path)?);
    let mut out = std::io::BufWriter::new(std::fs::File::create(a.dir.join(ANALYSIS))?);
    writeln!(out, "frame\tseq\tt_ms\tdt_ms\tdiff\tzoom\tstep_pct\tfit\tpicture\tflags")?;
    let mut video = match &a.mp4 {
        Some(p) => Some(Video::start(p, w, h, a.fps)?),
        None => None,
    };
    let (mut buf, mut prev, mut cur) = (vec![0u8; size], Vec::new(), Vec::new());
    let t0 = rows[0].present_ns;
    let (mut dts, mut repeats, mut reused, mut big) = (Vec::new(), 0usize, 0usize, Vec::new());
    let mut reps: Vec<bool> = Vec::new();
    let mut largest = (1.0f64, 0usize, 0.0f64);
    // black around the picture: frames, the least share of the width, its frame; the steps not measured
    let (mut blacks, mut least, mut unmeasured) = (0usize, (1.0f64, 0usize, 0.0f64), 0usize);
    let mut prev_share = 1.0f64;
    for (i, row) in rows.iter().enumerate() {
        rgb.read_exact(&mut buf).context("frames.rgb")?;
        luma(&buf, &mut cur);
        if let Some(v) = video.as_mut() {
            v.frame(&buf, row.present_ns - t0)?;
        }
        let t_ms = (row.present_ns - t0) as f64 / 1e6;
        reused += usize::from(row.reused);
        let flags = if row.reused { "reused" } else { "-" };
        let share = picture_share(&cur, w, roi);
        if share < 0.98 {
            blacks += 1;
            if share < least.0 {
                least = (share, i, t_ms);
            }
        }
        let dark = if share < 0.98 { ",black" } else { "" };
        if i == 0 {
            writeln!(out, "0\t{}\t0.0\t-\t-\t-\t-\t-\t{share:.2}\t{flags}{dark}", row.seq)?;
            prev_share = share;
            std::mem::swap(&mut prev, &mut cur);
            continue;
        }
        let dt = (row.present_ns - rows[i - 1].present_ns) as f64 / 1e6;
        dts.push(dt);
        let diff = mean_abs(&prev, &cur);
        let repeat = diff < 0.5;
        reps.push(repeat);
        repeats += usize::from(repeat);
        let (z, c, c1, edge) = if repeat { (1.0, 0.0, 0.0, false) } else { zoom_step(&prev, &cur, w, h, roi) };
        // a fit no better than the same field's, the search's edge, or black in either frame: a step not measured
        let fit = if c1 > 0.0 { 1.0 - c / c1 } else { 0.0 };
        let measured = repeat || (fit > 0.2 && !edge && share >= 0.98 && prev_share >= 0.98);
        unmeasured += usize::from(!measured);
        let step = if z >= 1.0 { z } else { 1.0 / z };
        let pct = (step - 1.0) * 100.0;
        if measured && pct >= a.over {
            big.push((i, t_ms, z, fit));
        }
        if measured && step > largest.0 {
            largest = (step, i, t_ms);
        }
        let (zs, ps) = if measured {
            (format!("{z:.4}"), format!("{:.1}", (z.ln().signum()) * pct))
        } else {
            ("-".to_string(), "-".to_string())
        };
        writeln!(
            out,
            "{i}\t{}\t{t_ms:.1}\t{dt:.1}\t{diff:.2}\t{zs}\t{ps}\t{fit:.2}\t{share:.2}\t{}{}{dark}",
            row.seq,
            if repeat { "repeat" } else { "-" },
            if row.reused { ",reused" } else { "" }
        )?;
        prev_share = share;
        std::mem::swap(&mut prev, &mut cur);
    }
    out.flush()?;
    if let Some(v) = video.take() {
        v.finish()?;
    }
    let span = (rows[rows.len() - 1].present_ns - t0) as f64 / 1e9;
    println!(
        "screen-frames: {} frames of {w}x{h} (1/{}) in {span:.2} s ({:.1}/s); interval ms p50/p95/max {:.1}/{:.1}/{:.1}, \
         over 50 ms {}; {repeats} repeats (the same picture again), {reused} marked reused (copied after their surface \
         was presented again)",
        rows.len(),
        header.scale,
        rows.len() as f64 / span.max(1e-3),
        percentile(&dts, 0.5),
        percentile(&dts, 0.95),
        percentile(&dts, 1.0),
        dts.iter().filter(|&&d| d > 50.0).count()
    );
    println!("{}", changing_line(&dts, &reps, t0, rows));
    println!(
        "screen-frames: the field of view in the region {:?}: the largest step between two frames {:.1}% (frame {} at \
         {:.1} ms); {} steps of {}% or more{}",
        (roi.x0, roi.y0, roi.x1, roi.y1),
        (largest.0 - 1.0) * 100.0,
        largest.1,
        largest.2,
        big.len(),
        a.over,
        if big.is_empty() { "" } else { ":" }
    );
    for (i, t, z, fit) in big.iter().take(30) {
        println!("  frame {i} at {t:.1} ms: x{z:.3} ({}, fit {fit:.2})", if *z > 1.0 { "in" } else { "out" });
    }
    println!(
        "screen-frames: black around the picture in {blacks} frames{}; {unmeasured} steps not measured (a poor fit, past \
         the search's {:.0} times, or black in the region)",
        if blacks == 0 {
            String::new()
        } else {
            format!(" (the least {:.0}% of the width, frame {} at {:.1} ms)", least.0 * 100.0, least.1, least.2)
        },
        ZOOM_SEARCH.exp()
    );
    println!("screen-frames: each frame in {}", a.dir.join(ANALYSIS).display());
    if let Some(p) = &a.mp4 {
        println!("screen-frames: the video {} at {} fps", p.display(), a.fps);
    }
    Ok(())
}

/// ffmpeg fed raw R,G,B frames at a constant rate: each recorded frame held until the next one's present.
struct Video {
    child: std::process::Child,
    fps: u32,
    written: u64,
    last: Vec<u8>,
}

impl Video {
    fn start(path: &Path, w: usize, h: usize, fps: u32) -> Result<Video> {
        let child = Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s"])
            .arg(format!("{w}x{h}"))
            .args(["-r", &fps.to_string(), "-i", "-", "-vf", "pad=ceil(iw/2)*2:ceil(ih/2)*2"])
            .args(["-c:v", "libx264", "-preset", "medium", "-crf", "16", "-pix_fmt", "yuv420p"])
            .arg(path)
            .stdin(Stdio::piped())
            .spawn()
            .context("ffmpeg (install it for --mp4)")?;
        Ok(Video { child, fps, written: 0, last: Vec::new() })
    }

    /// The frame presented `at_ns` after the first: the one before held up to it, then this one.
    fn frame(&mut self, rgb: &[u8], at_ns: u64) -> Result<()> {
        let tick = at_ns * u64::from(self.fps) / 1_000_000_000;
        let stdin = self.child.stdin.as_mut().expect("piped");
        while !self.last.is_empty() && self.written < tick {
            stdin.write_all(&self.last).context("ffmpeg")?;
            self.written += 1;
        }
        self.last.clear();
        self.last.extend_from_slice(rgb);
        Ok(())
    }

    fn finish(mut self) -> Result<()> {
        if !self.last.is_empty() {
            self.child.stdin.as_mut().expect("piped").write_all(&self.last).context("ffmpeg")?;
        }
        drop(self.child.stdin.take());
        let status = self.child.wait().context("ffmpeg")?;
        if !status.success() {
            bail!("ffmpeg ended with {status}");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_index() {
        let h = parse_header(
            "# oneios screen-record: width 393 height 852 scale 3 source 1179x2556 rgb24; seq\tpresent_ns\tcopied_ns\tflags",
        )
        .unwrap();
        assert_eq!(h, Header { width: 393, height: 852, scale: 3 });
        assert_eq!(parse_line("12\t1000\t2000\treused"), Some(Line { seq: 12, present_ns: 1000, reused: true }));
        assert_eq!(parse_line("13\t1500\t2500\t-"), Some(Line { seq: 13, present_ns: 1500, reused: false }));
        assert_eq!(parse_line("x"), None);
        assert!(parse_roi("0.1,0.25,0.9,0.65", 393, 852).is_ok());
        assert!(parse_roi("0.9,0.25,0.1,0.65", 393, 852).is_err());
    }

    /// A textured picture, magnified by `s` about (cx, cy).
    fn scene(w: usize, h: usize, s: f32) -> Vec<f32> {
        let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
        let mut v = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let (u, t) = (cx + (x as f32 - cx) / s, cy + (y as f32 - cy) / s);
                v.push(128.0 + 60.0 * (u * 0.21).sin() * (t * 0.17).cos() + 30.0 * ((u + 2.0 * t) * 0.05).sin());
            }
        }
        v
    }

    #[test]
    fn a_zoom_step_measured() {
        let (w, h) = (160, 200);
        let r = Roi { x0: 30, y0: 40, x1: 130, y1: 160 };
        let a = scene(w, h, 1.0);
        // zm140's steps of 1.52 and more were printed as the old search's limit: up to 11 times now
        for s in [1.0f32, 1.09, 1.2, 1.31, 1.0 / 1.15, 1.8, 3.0, 1.0 / 2.5] {
            let b = scene(w, h, s);
            let (z, c, c1, edge) = zoom_step(&a, &b, w, h, r);
            assert!((z / f64::from(s) - 1.0).abs() < 0.01 && !edge, "{s}: {z} (cost {c}, at 1 {c1})");
        }
        assert!((picture_share(&a, w, r) - 1.0).abs() < 1e-9);
        // the picture at half the width, black around it (zm140's 4x -> 8x frame 677)
        let mut half = a.clone();
        for (i, v) in half.iter_mut().enumerate() {
            if !(40..120).contains(&(i % w)) {
                *v = 0.0;
            }
        }
        assert!((picture_share(&half, w, r) - 0.5).abs() < 1e-9);
    }

    #[test]
    fn a_fake_recording_read() {
        let dir = std::env::temp_dir().join(format!("oneios-screen-frames-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (w, h) = (120usize, 240usize);
        let mut tsv = format!("# oneios screen-record: width {w} height {h} scale 3 source 360x720 rgb24; x\n");
        let mut rgb = Vec::new();
        // 1.0, 1.05, 1.05 (a repeat), then 1.31 (a step of 24.8%)
        for (k, s) in [1.0f32, 1.05, 1.05, 1.31].iter().enumerate() {
            for v in scene(w, h, *s) {
                rgb.extend([v as u8; 3]);
            }
            tsv += &format!("{k}\t{}\t0\t-\n", k as u64 * 8_333_333);
        }
        std::fs::write(dir.join(TSV), tsv).unwrap();
        std::fs::write(dir.join(RGB), rgb).unwrap();
        let a = FramesArgs {
            dir: dir.clone(),
            roi: "0.1,0.2,0.9,0.8".into(),
            over: 9.5,
            mp4: None,
            fps: 120,
            movie: None,
            movie_width: 480,
        };
        frames(&a).unwrap();
        let text = std::fs::read_to_string(dir.join(ANALYSIS)).unwrap();
        let rows: Vec<Vec<&str>> = text.lines().skip(1).map(|l| l.split('\t').collect()).collect();
        assert_eq!(rows.len(), 4);
        assert!(rows[2][9].contains("repeat"), "{text}");
        assert_eq!(rows[3][8], "1.00", "{text}");
        let z: f64 = rows[3][5].parse().unwrap();
        assert!((z - 1.31 / 1.05).abs() < 0.02, "{text}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The idle repeats before the first change and after the last are not counted (blob0: 10 Hz repeats after the
    /// gestures made p95 100 ms).
    #[test]
    fn the_changing_span() {
        // frames 1..=9: two idle repeats, changes at 3, 4 (a repeat), 5, then idle repeats
        let reps = [true, true, false, true, false, true, true, true, true];
        assert_eq!(changing_span(&reps), Some(3..5));
        assert_eq!(changing_span(&[true, true]), None);
        let dts = [100.0, 100.0, 100.0, 8.0, 9.0, 100.0, 100.0, 100.0, 100.0];
        let rows: Vec<Line> = (0..10u64).map(|k| Line { seq: k, present_ns: k * 1_000_000, reused: false }).collect();
        let line = changing_line(&dts, &reps, 0, &rows);
        assert!(line.contains("frame 3 at 3.0 ms to frame 5 at 5.0 ms"), "{line}");
        assert!(line.contains("2 intervals, 1 new pictures"), "{line}");
        assert!(
            line.contains("p50/p95/p99/max 9.0/9.0/9.0/9.0, over 34 ms 0, over 50 ms 0; 7 frames outside"),
            "{line}"
        );
    }

    #[test]
    fn a_movie_size() {
        // iOS's 1080p movie turned a quarter (zm169's IMG_0289.MOV: 1920x1080, rotation -90): portrait at 480 wide
        assert_eq!(movie_size(1920, 1080, -90, 480), (480, 854));
        assert_eq!(movie_size(1920, 1080, 0, 480), (480, 270));
        assert_eq!(movie_size(1920, 1080, 180, 481), (480, 270));
    }

    #[test]
    fn the_phone_script() {
        let s = phone_script("/data/local/tmp/oneios/session", 10, 3);
        assert!(s.contains("echo '10 3' | timeout 5 tee $S/screen-record"));
        assert!(s.contains("timeout 70 cat $S/screen-record.done"));
    }
}
