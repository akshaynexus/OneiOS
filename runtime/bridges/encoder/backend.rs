// SPDX-License-Identifier: MIT
//! The backend interface (encoder.h): one encoder session per virtio-media session, fed NV12 or P010 frames, giving
//! coded access units back. Backends (both samsung and treble use the same path: Android's MediaCodec):
//! - [`crate::backend_ndk`]: the NDK's AMediaCodec (video/hevc -> c2.qti.hevc.encoder, video/avc); the phone and
//!   `encctl`.
//! - [`crate::backend_stub`]: the stand-in: no MediaCodec on the box, so it writes a real HEVC/H.264 Annex-B access
//!   unit of the frame's own samples (the host tests, xnuhost's encoder=sim and its PC boots).
//! - [`crate::backend_helper`]: the device-side backend that runs the real encoder in the oneios-encoder helper
//!   process.
//!
//! 10-bit pictures (2026-11-23): the guest sends iOS's 10-bit surfaces (x420, xf20) as P010. A backend codes them as
//! HEVC Main10 when its encoder offers Main10 at that size, and else as 8-bit (each sample's high byte, NV12): the
//! session says which ([`Coding`]).
use crate::proto::{MEDIA_PIXFMT_H264, MEDIA_PIXFMT_HEVC, MEDIA_PIXFMT_NV12, MEDIA_PIXFMT_P010};

/// OCDC and helper OPEN reserve this for the AVConference video-range
/// screen stream. VideoToolbox and V4L2 numeric GOPs fit a signed int.
pub const AIRPLAY_SCREEN_GOP: u32 = u32::MAX - 1;

/// OCDC and helper OPEN reserve this for iPhone `airplayd`'s low-latency
/// H.264 display stream (`ftvc`, iDroid mode 11: BT.709, CBR with VBR
/// fallback, 2.5-5.5 Mbps, 30 fps operating rate, 5 s fallback IDR).
/// VideoToolbox and V4L2 numeric GOPs fit a signed int.
pub const AIRPLAY_DISPLAY_AVC_GOP: u32 = u32::MAX - 2;

/// Rate control mode for an encoder session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BitrateMode {
    /// Backend default: constant quality (CQ) for still-image HEVC, variable bitrate (VBR) for streaming video.
    #[default]
    Default = 0,
    /// Variable bitrate (`V4L2_MPEG_VIDEO_BITRATE_MODE_VBR`, MediaCodec `BITRATE_MODE_VBR = 1`).
    Vbr = 1,
    /// Constant bitrate (`V4L2_MPEG_VIDEO_BITRATE_MODE_CBR`, MediaCodec `BITRATE_MODE_CBR = 2`).
    Cbr = 2,
    /// Constant quality (`V4L2_MPEG_VIDEO_BITRATE_MODE_CQ`, MediaCodec `BITRATE_MODE_CQ = 0`).
    Cq = 3,
}

impl BitrateMode {
    pub fn from_u32(v: u32) -> BitrateMode {
        match v {
            1 => BitrateMode::Vbr,
            2 => BitrateMode::Cbr,
            3 => BitrateMode::Cq,
            _ => BitrateMode::Default,
        }
    }
}

/// Optional encoder configuration carried from V4L2 controls (`S_CTRL`, `S_EXT_CTRLS`, `S_PARM`) into the backend
/// when an encoder session opens. [`EncoderConfig::default`] keeps still-image HEVC behavior unchanged (CQ quality 90,
/// `i-frame-interval = 0`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EncoderConfig {
    /// Target bitrate in bits/sec (`V4L2_CID_MPEG_VIDEO_BITRATE`), 0 = backend default.
    pub bitrate_bps: u32,
    /// Keyframe interval in frames (`V4L2_CID_MPEG_VIDEO_GOP_SIZE` / `V4L2_CID_MPEG_VIDEO_H264_I_PERIOD`).
    /// `None` = backend default; `Some(0)` or `Some(1)` = all-intra (`i-frame-interval = 0`); `Some(n)` = GOP of `n`
    /// frames. [`AIRPLAY_SCREEN_GOP`] leaves keyframe timing to the sender; [`AIRPLAY_DISPLAY_AVC_GOP`] selects the
    /// low-latency H.264 display profile (5 s fallback IDR).
    pub gop_frames: Option<u32>,
    /// Frames per second (`VIDIOC_S_PARM` `timeperframe`), 0 = backend default (30).
    pub fps: u32,
    /// Rate control mode (`V4L2_CID_MPEG_VIDEO_BITRATE_MODE`).
    pub bitrate_mode: BitrateMode,
    /// Prepend VPS/SPS/PPS before every IDR (`V4L2_CID_MPEG_VIDEO_REPEAT_SEQ_HEADER`); `None` enables it
    /// automatically in streaming mode so AirPlay/WebRTC receivers recover on any IDR.
    pub prepend_headers: Option<bool>,
}

impl EncoderConfig {
    /// Whether this session should configure MediaCodec for real-time video streaming (VBR/CBR rate control,
    /// inter-frame GOP, `"prepend-sps-pps-to-idr-frames" = 1`, low-latency / zero B-frames) rather than still-image
    /// HEIC encoding (CQ quality 90, `i-frame-interval = 0`).
    ///
    /// Activates when streaming controls are set (`Vbr`/`Cbr`, explicit `bitrate_bps`, `gop_frames > 1`, or `fps > 0`),
    /// or for H.264 by default (CMPhoto uses HEVC for HEIC stills; H.264 is used for AirPlay Mirroring, screen
    /// recording, and video calls), unless the caller explicitly requests constant quality or all-intra (`gop <= 1`).
    pub fn is_streaming(&self, codec: u32) -> bool {
        if self.bitrate_mode == BitrateMode::Cq || matches!(self.gop_frames, Some(0 | 1)) {
            return false;
        }
        matches!(self.bitrate_mode, BitrateMode::Vbr | BitrateMode::Cbr)
            || self.bitrate_bps > 0
            || self.gop_frames.is_some_and(|g| g > 1)
            || self.fps > 0
            || codec == MEDIA_PIXFMT_H264
    }

    /// Whether this session selects the dedicated low-latency H.264 display profile
    /// (iDroid mode 11) for iPhone `airplayd` (`ftvc`).
    pub fn is_airplay_display_avc(&self, codec: u32) -> bool {
        codec == MEDIA_PIXFMT_H264
            && self.gop_frames == Some(AIRPLAY_DISPLAY_AVC_GOP)
            && self.bitrate_mode != BitrateMode::Cq
    }

    /// [`EncoderConfig::is_streaming`] for a session of `width` x `height`: also an HEVC session that set nothing (the
    /// guest's VideoToolbox host sends no control) whose picture is a camera recording's (1280x720, 1920x1080,
    /// 3840x2160, and a Live Photo's 1440x1080 and 1920x1440, either way up). CMPhoto's HEIC stills come as 512x512 tiles
    /// and keep the still-image settings. A recording with those settings has every frame an IDR at quality 90: far
    /// above a recording's rate at 4K (a guess from the settings, not measured on the phone).
    pub fn is_streaming_at(&self, codec: u32, width: u32, height: u32) -> bool {
        self.is_streaming(codec)
            || (codec == MEDIA_PIXFMT_HEVC && *self == EncoderConfig::default() && video_size(width, height))
    }
}

/// A camera recording's picture size (either way up): 1280x720, 1920x1080, 3840x2160, and a Live Photo's 1440x1080 and
/// 1920x1440.
pub fn video_size(width: u32, height: u32) -> bool {
    let (long, short) = (width.max(height), width.min(height));
    matches!((long, short), (1280, 720) | (1920, 1080) | (3840, 2160) | (1440, 1080) | (1920, 1440))
}

/// What a poll gave: `bytes` of one coded access unit (0: none ready yet), whether it is a keyframe, its pts, and
/// whether the last buffer has come out after a drain.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Polled {
    pub bytes: usize,
    pub key: bool,
    pub pts_us: i64,
    pub eos: bool,
}

/// How a session codes its pictures: 8-bit from NV12, HEVC Main10 from P010, or P010 coded 8-bit (its samples' high
/// bytes: the encoder offers no Main10 at that size). The number is the helper link's (`ENC_MSG_OPEN_REPLY`'s b).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Coding {
    #[default]
    Eight = 0,
    Main10 = 1,
    TenAsEight = 2,
}

impl Coding {
    pub fn from_u32(v: u32) -> Coding {
        match v {
            1 => Coding::Main10,
            2 => Coding::TenAsEight,
            _ => Coding::Eight,
        }
    }

    /// The words of the session's log line.
    pub fn text(self) -> &'static str {
        match self {
            Coding::Eight => "8-bit",
            Coding::Main10 => "10-bit pictures as Main10 (P010)",
            Coding::TenAsEight => "10-bit pictures as 8-bit (the encoder offers no Main10 at this size)",
        }
    }
}

/// The device's worker's wake-up, which a session calls when a coded unit (or a drain's end) is ready for its poll.
pub type Wakeup = std::sync::Arc<dyn Fn() + Send + Sync>;

pub use xh_core::time::StageTiming;

/// Tightly packed UHD NV12 payload, exclusive of any wire header.
pub const NATIVE_UHD60_NV12_BYTES: usize = 3840 * 2160 * 3 / 2;
/// Maximum host ingress prefix and single nonblocking direct read.
pub const DIRECT_RAW_CHUNK: usize = 64 * 1024;

/// Exact native UHD24/30/60 NV12 transport/measurements only; the caller must also qualify the native session.
/// Not a claim of Camera.app identity or supported cadence.
pub fn uhd_nv12_transport(input: u32, width: u32, height: u32, config: &EncoderConfig) -> bool {
    (width, height) == (3840, 2160)
        && recording_nv12(input, config)
        && (matches!(config.fps, 30 | 60) || (config.fps == 24 && config.gop_frames != Some(1)))
}

fn recording_nv12(input: u32, config: &EncoderConfig) -> bool {
    input == MEDIA_PIXFMT_NV12 && !matches!(config.gop_frames, Some(AIRPLAY_SCREEN_GOP | AIRPLAY_DISPLAY_AVC_GOP))
}

pub(crate) fn movie_copy_eligible(input: u32, width: u32, height: u32, config: &EncoderConfig) -> bool {
    config.gop_frames != Some(1)
        && (uhd_nv12_transport(input, width, height, config)
            || ((width, height) == (1920, 1080) && matches!(config.fps, 30 | 60) && recording_nv12(input, config)))
}

#[derive(Clone, Copy, Debug, Default)]
pub struct InputStageTiming {
    pub dequeue: StageTiming,
    pub copy: StageTiming,
    pub queue: StageTiming,
    pub dequeue_busy: u64,
}

/// One encoder session on a backend (`br_enc_session`). Dropping it closes it.
pub trait Session: Send {
    /// Feeds one frame, tightly packed in the session's input format (NV12: w*h luma + w*h/2 chroma; P010: the same
    /// with two bytes a sample); pts in microseconds; `force_key` asks for an IDR. The backend copies what it needs:
    /// the caller may reuse the buffer at once. An errno on failure.
    fn feed(&mut self, frame: &[u8], pts_us: i64, force_key: bool) -> Result<(), i32>;
    /// Whether the helper already admitted a RAW1 arena for this session.
    fn direct_input_enabled(&self) -> bool {
        false
    }
    /// Optional host-only ingress into the negotiated RAW1 arena. A false
    /// return changes nothing and permits the caller's ordinary buffered feed.
    /// Once accepted, finish this single input or drop the session; do not feed
    /// a second packet or retry a partially consumed packet on another path.
    fn begin_direct_input(&mut self, _bytes: usize, _prefix: &[u8]) -> bool {
        false
    }
    /// Supply a bounded writable remainder to one nonblocking reader call.
    /// The reader cannot retain the borrowed slot after returning. A successful
    /// count advances exactly that many bytes; EOF/error never publishes it.
    fn read_direct_input(
        &mut self,
        _read: &mut dyn FnMut(&mut [u8]) -> std::io::Result<usize>,
    ) -> std::io::Result<usize> {
        Err(std::io::Error::from_raw_os_error(libc::ENOTSUP))
    }
    /// Publish only after the complete frame was received. Same PTS/force and
    /// hardware ownership semantics as feed(), with no second pixel copy.
    fn finish_direct_input(&mut self, _pts_us: i64, _force_key: bool) -> Result<(), i32> {
        Err(libc::ENOTSUP)
    }

    /// Diagnostic only: the helper scopes this to an exact native UHD24/30/60 NV12 session.
    fn enable_input_timing(&mut self) {}
    /// Only eligible native HD30/60 or UHD24/30/60 NV12 movie inputs enable a persistent copy pool.
    fn enable_movie_copy(&mut self) {}
    fn input_timing(&self) -> Option<InputStageTiming> {
        None
    }
    /// Asks the backend to finish every frame fed so far (end of stream).
    fn drain(&mut self) -> Result<(), i32>;
    /// One coded access unit, Annex-B (start codes), into `buf`, or an errno.
    fn poll(&mut self, buf: &mut [u8]) -> Result<Polled, i32>;
    /// The helper also needs to know if this is a standalone codec configuration.
    /// It forwards those bytes, but the submitted picture is still outstanding.
    fn poll_with_config(&mut self, buf: &mut [u8]) -> Result<(Polled, bool), i32> {
        self.poll(buf).map(|unit| (unit, false))
    }
    /// How this session codes its pictures.
    fn coding(&self) -> Coding {
        Coding::Eight
    }
    /// Optional backend's actual selected component and configured format,
    /// queried after a successful open. This is not a sustained-rate claim.
    fn open_info(&self) -> Option<String> {
        None
    }
    /// The device's worker hands its wake-up over once, when the session opens (2026-11-25). A session that keeps it
    /// and calls it each time a poll would find something (a coded unit, a drain's end, its helper gone) says true;
    /// so does one whose units are ready only after a `feed` or `drain`, which come in a guest's command, and a
    /// command wakes the worker anyway (the stand-in). The worker then sleeps until it is woken, its guard at most
    /// (`media_device::MEDIA_IDLE_MS`). False, the default (the NDK's MediaCodec in-process: encctl): the worker asks
    /// every millisecond for `media_device::MEDIA_BUSY_MS` after each command, as it did for every backend before.
    fn wakes(&mut self, wake: Wakeup) -> bool {
        let _ = wake;
        false
    }
    /// Updates the running session's target bitrate in bits/sec (e.g. `V4L2_CID_MPEG_VIDEO_BITRATE` mid-stream).
    fn set_bitrate(&mut self, _bitrate_bps: u32) -> Result<(), i32> {
        Ok(())
    }
}

/// Why an open was refused ([`Backend::open_checked`]), so a caller knows what it may remember (issue #551: after the
/// helper's give-up a guest asked again for the same HEVC 96x96 encoder 137 times in 5.6 s, and each open was asked of
/// the backend and logged again).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The encoder answered no to this configuration: the same open is refused again this session.
    Config,
    /// The encoder hung in this open, or its helper died in it (the helper was killed): the same open would hang again.
    Hung,
    /// Not now (a killed helper not gone yet, no free session, a helper that did not start or took no message): a
    /// later open may work.
    Busy,
    /// No encoder for the rest of this session (the helper hung [`crate::backend_helper::HELPER_HANGS`] times).
    Off,
}

impl Refusal {
    /// The words for a log line.
    pub fn text(self) -> &'static str {
        match self {
            Refusal::Config => "refused the configuration",
            Refusal::Hung => "hung in the open",
            Refusal::Busy => "busy",
            Refusal::Off => "off for this session",
        }
    }

    /// Whether the same open gets the same answer for the rest of the session (worth remembering).
    pub fn lasting(self) -> bool {
        self != Refusal::Busy
    }
}

/// A backend (`br_encoder_backend`).
pub trait Backend: Send + Sync {
    fn name(&self) -> &'static str;
    /// A session for `codec` (MEDIA_PIXFMT_HEVC or MEDIA_PIXFMT_H264) at width x height, its input tightly packed
    /// `input` (MEDIA_PIXFMT_NV12 or MEDIA_PIXFMT_P010); None when it is refused.
    fn open(&self, codec: u32, input: u32, width: u32, height: u32) -> Option<Box<dyn Session>>;
    /// Like [`Self::open`], passing V4L2 encoder controls (bitrate, GOP, framerate, bitrate mode). Backends that do not
    /// override this fall back to [`Self::open`].
    fn open_with_config(
        &self,
        codec: u32,
        input: u32,
        width: u32,
        height: u32,
        config: &EncoderConfig,
    ) -> Option<Box<dyn Session>> {
        let _ = config;
        self.open(codec, input, width, height)
    }
    /// Like [`Self::open_with_config`], saying why it was refused. Backends that do not override it say
    /// [`Refusal::Config`] for every refusal.
    fn open_checked(
        &self,
        codec: u32,
        input: u32,
        width: u32,
        height: u32,
        config: &EncoderConfig,
    ) -> Result<Box<dyn Session>, Refusal> {
        self.open_with_config(codec, input, width, height, config).ok_or(Refusal::Config)
    }
    /// Native OCDC has explicit async terminal failure completion and can
    /// reject an affected encoder epoch. Hosted virtio-media does not yet use
    /// this contract; preserve its existing open_with_config behavior.
    fn open_checked_terminal(
        &self,
        codec: u32,
        input: u32,
        width: u32,
        height: u32,
        config: &EncoderConfig,
    ) -> Result<Box<dyn Session>, Refusal> {
        self.open_checked(codec, input, width, height, config)
    }
    /// What a refusal line may add (the helper: the Android media services that were not registered when it started,
    /// the likely reason its MediaCodec open waited). None: nothing to add.
    fn refusal_note(&self) -> Option<String> {
        None
    }
    /// A guest opened a virtio-media session (a vCPU calls it): the backend may get ready for an encoder's open (the
    /// helper backend starts its helper, which loads MediaCodec then). Never waits long.
    fn prepare(&self) {}
}

/// Whether `input` is a format the device takes on its OUTPUT queue.
pub fn input_format(input: u32) -> bool {
    input == MEDIA_PIXFMT_NV12 || input == MEDIA_PIXFMT_P010
}

/// The high byte of each 16-bit little-endian sample of `p010` (a tightly packed P010 picture) into `nv12`, the
/// 8-bit picture of the same size: the 10-bit value's top 8 bits. `nv12` takes `p010.len() / 2` bytes.
pub fn p010_to_nv12(p010: &[u8], nv12: &mut [u8]) {
    for (to, sample) in nv12.iter_mut().zip(p010.as_chunks::<2>().0) {
        *to = sample[1];
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn movie_copy_and_raw_transport_have_distinct_native_mode_gates() {
        for fps in [0, 24, 25, 30, 50, 60, 120] {
            for (input, w, h, copy, raw) in [
                (MEDIA_PIXFMT_NV12, 1920, 1080, true, false),
                (MEDIA_PIXFMT_NV12, 3840, 2160, true, true),
                (MEDIA_PIXFMT_NV12, 1280, 720, false, false),
                (MEDIA_PIXFMT_P010, 1920, 1080, false, false),
                (MEDIA_PIXFMT_P010, 3840, 2160, false, false),
            ] {
                for (gop, allow_copy, allow_raw) in [
                    (None, true, true),
                    (Some(30), true, true),
                    (Some(1), false, true),
                    (Some(AIRPLAY_SCREEN_GOP), false, false),
                    (Some(AIRPLAY_DISPLAY_AVC_GOP), false, false),
                ] {
                    let c = EncoderConfig { fps, gop_frames: gop, ..Default::default() };
                    let movie_rate = matches!(fps, 30 | 60) || (fps == 24 && w == 3840 && gop != Some(1));
                    assert_eq!(movie_copy_eligible(input, w, h, &c), copy && allow_copy && movie_rate);
                    assert_eq!(uhd_nv12_transport(input, w, h, &c), raw && allow_raw && movie_rate);
                }
            }
        }
    }

    #[test]
    fn stage_timing_reports_count_mean_and_max() {
        use std::time::Duration;
        let mut timing = StageTiming::default();
        assert_eq!(timing.summary(), [0; 3]);
        timing.note(Duration::from_micros(500));
        timing.note(Duration::from_micros(1500));
        assert_eq!(timing.summary(), [2, 1000, 1500]);
    }

    use super::*;

    #[test]
    fn high_bytes() {
        // 10-bit 1023 (0xffc0), 512 (0x8000), 4 (0x0100), 3 (0x00c0): high bytes 255, 128, 1, 0
        let p010 = [0xc0, 0xff, 0x00, 0x80, 0x00, 0x01, 0xc0, 0x00];
        let mut nv12 = [9u8; 4];
        p010_to_nv12(&p010, &mut nv12);
        assert_eq!(nv12, [255, 128, 1, 0]);
        assert_eq!(Coding::from_u32(Coding::Main10 as u32), Coding::Main10);
        assert_eq!(Coding::from_u32(Coding::TenAsEight as u32), Coding::TenAsEight);
        assert_eq!(Coding::from_u32(7), Coding::Eight);
    }

    #[test]
    fn airplay_display_avc_hint_is_distinct_and_h264_only() {
        assert_ne!(AIRPLAY_DISPLAY_AVC_GOP, AIRPLAY_SCREEN_GOP);
        assert_ne!(AIRPLAY_DISPLAY_AVC_GOP, u32::MAX);
        assert!(AIRPLAY_DISPLAY_AVC_GOP > i32::MAX as u32);
        let cfg = EncoderConfig { gop_frames: Some(AIRPLAY_DISPLAY_AVC_GOP), ..Default::default() };
        assert!(cfg.is_airplay_display_avc(MEDIA_PIXFMT_H264));
        assert!(cfg.is_streaming(MEDIA_PIXFMT_H264));
        assert!(!cfg.is_airplay_display_avc(MEDIA_PIXFMT_HEVC));
        let cq = EncoderConfig { bitrate_mode: BitrateMode::Cq, ..cfg };
        assert!(!cq.is_airplay_display_avc(MEDIA_PIXFMT_H264));
        let screen = EncoderConfig { gop_frames: Some(AIRPLAY_SCREEN_GOP), ..Default::default() };
        assert!(!screen.is_airplay_display_avc(MEDIA_PIXFMT_H264));
        assert!(!screen.is_airplay_display_avc(MEDIA_PIXFMT_HEVC));
    }
}
