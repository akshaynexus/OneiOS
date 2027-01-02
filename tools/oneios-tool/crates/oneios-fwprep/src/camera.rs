// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use plist::{Dictionary, Value as PlistValue};
use serde_json::Value as JsonValue;

use crate::plistx::{b, dict, int, marshal_binary, s, unmarshal};
use crate::registry::{
    camera_services, node_value, serialize_registry, v_str, Ids, Value as RegValue, REGISTRY_DIR, REGISTRY_FILE,
};
use crate::registry_migrate::{max_registry_id, read_registry};
use crate::util::{errorf, mkdir_all, quote, read_file, write_file_atomic, Result};

#[path = "camera_photo.rs"]
mod photo;

/// V54 has a single telephoto port. Keep the actual optical routes behind it.
#[derive(Clone, Debug, Default)]
pub enum TelephotoRoute {
    #[default]
    Standard,
    FiveOnly,
    Shared {
        five: Box<CameraLens>,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VideoMode {
    pub width: i64,
    pub height: i64,
    pub min_frame_duration_ns: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FpsRange {
    pub min: u32,
    pub max: u32,
}

/// Versioned cadence contract. Legacy/unversioned records retain their strict validator.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MeasuredCadencePolicy {
    #[default]
    Strict,
    HalUhd60V2,
}

/// An exact-output native camera probe. `fps` is the requested frames/sec;
/// cadence is validated from contiguous monotonic sensor timestamps in nanoseconds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MeasuredVideoMode {
    pub width: i64,
    pub height: i64,
    pub fps: u32,
    /// True only for a probe opened with the strict normal size and [fps,fps].
    /// Old automatic requests can be parsed but do not override the static table.
    pub fixed_request: bool,
    pub cadence_policy: MeasuredCadencePolicy,
    pub frame_timestamps_ns: Vec<u64>,
    pub missed_frames: u32,
}

#[derive(Clone, Debug, Default)]
pub struct CameraLens {
    pub width: i64,
    pub height: i64,
    /// Native still output selected by camctl, before a compatibility profile scales it.
    /// This is a YUV delivery size, not the sensor's advertised maximum megapixels.
    pub native_still: Option<(i64, i64)>,
    /// Equivalent focal length from inventory, preserved before S26 EXIF normalization.
    /// For comparing different sensor sizes; never use an EXIF-only override as routing evidence.
    pub route_equiv35_mm: Option<f64>,
    /// Native YUV video outputs and Camera2 minimum frame durations, when reported.
    pub video_modes: Vec<VideoMode>,
    /// Exact camera-level FPS ranges. Ranges are evidence, not a guarantee of every
    /// resolution's throughput; each selected rate is checked against the mode duration.
    pub fps_ranges: Vec<FpsRange>,
    /// Optional probe results tied to this inventory role by its producer. Unlike
    /// metadata, accepted probe entries establish only the exact measured output mode.
    pub measured_video_modes: Vec<MeasuredVideoMode>,
    /// Fig PixelSize in micrometres, as supplied by iDroid CameraLink.
    pub pixel_size: Option<f64>,
    /// Fig FocalLength in millimetres.
    pub focal_length: Option<f64>,
    /// EXIF FocalLengthIn35mmFilm, in whole millimetres, when the HAL reports it.
    pub equiv35_mm: Option<f64>,
    pub lens_f_number: Option<f64>,
    pub has_auto_focus: Option<bool>,
    /// HAL request/control evidence, independent from the ability to autofocus.
    pub manual_focus_supported: Option<bool>,
    pub manual_exposure_supported: Option<bool>,
    pub minimum_focus_distance_mm: Option<i64>,
    pub telephoto: TelephotoRoute,
}

impl CameraLens {
    // A shared Fig telephoto port still exposes each independent Android optic.
    fn physical_routes(&self) -> impl Iterator<Item = &Self> {
        std::iter::once(self).chain(match &self.telephoto {
            TelephotoRoute::Shared { five } => Some(five.as_ref()),
            _ => None,
        })
    }

    pub(crate) fn optics(&self) -> PlistValue {
        let mut props = Dictionary::new();
        for (key, value) in
            [("PixelSize", self.pixel_size), ("FocalLength", self.focal_length), ("LensFNumber", self.lens_f_number)]
        {
            if let Some(v) = value {
                props.insert(key.into(), PlistValue::Real(v));
            }
        }
        if let Some(v) = self.equiv35_mm {
            let mm = PlistValue::Integer((v.round() as i64).into());
            props.insert("FocalLengthIn35mmFilm".into(), mm.clone());
            props.insert("FocalLenIn35mmFilm".into(), mm);
        }
        PlistValue::Dictionary(props)
    }
}

const DEFAULT_CAMERA_PROFILE: &str = "System/Library/PrivateFrameworks/CMCapture.framework/D27/AVCaptureSession.plist";

const CMCAPTURE_REL: &str = "System/Library/PrivateFrameworks/CMCapture.framework";

/// ANE/Apple-ISP/Prewarm boolean capability flags disabled in both `AVCaptureDeviceCommonSettings` and per-device
/// entries (including nested sub-dictionaries) for 8-bit SDR NV12 passthrough. Some prewarming
/// still happens on 24B156 even with these flags cleared.
const DISABLED_BOOL_SETTINGS: &[&str] = &[
    "BackgroundBlurSupported",
    "BackgroundReplacementSupported",
    "ReactionEffectsSupported",
    "StudioLightingSupported",
    "smartCameraSupported",
    "softISPSupported",
    "SoftISPSupported",
    "SoftwareFlashRenderingSupported",
    "livePhotoVitalityScoringSupported",
    "objectDetectionSupported",
    "faceTrackingSupported",
    "visionDataDeliverySupported",
    "SmartStyleRenderingSupported",
    "SmartStyleReversibilitySupported",
    "SmartStyleLearningSupported",
    "StyleEngineSupported",
    "TextureStyleSupported",
    "PhotographicStylesSupported",
    "SemanticStylesSupported",
    "DeepFusionSupported",
    "DeepZoomSupported",
    "DemosaicSupported",
    "LearnedFusionSupported",
    "LearnedHRNRSupported",
    "NightModeSupported",
    "RawNightModeSupported",
    "DepthSupported",
    "DepthDataDeliverySupported",
    "DisparitySupported",
    "PortraitModeSupported",
    "PortraitLightingSupported",
    "SDOFSupported",
    "DigitalFlashSupported",
    "ResponsiveShutterSupported",
    "ZeroShutterLagSupported",
    "QuadraSupported",
    "QuadraHighResolutionStillImageCaptureEnabled",
    "ConstantColorSupported",
    "UltraHighResolutionZeroShutterLagSupported",
    "SpatialOverCaptureSupported",
    "StereoPhotoCaptureSupported",
    "StereoVideoCaptureSupported",
    "GeometricDistortionCorrectionSupported",
    "CinematicFramingSupported",
    "CinematicVideoSupported",
    "ActionModeSupported",
    "CenterStageSupported",
    "TimeOfFlightSupported",
    "LiDARSupported",
    "PortraitEffectsMatteDeliverySupported",
    "SemanticSegmentationMatteDeliverySupported",
    "DeferredProcessingSupported",
    "DeferredPhotoProcessingSupported",
    "AutoDeferredProcessingSupported",
    "BackgroundDeferredProcessingSupported",
    "PrewarmingSupported",
    "PrewarmingEnabled",
    "CameraLaunchPrewarmingSupported",
    "DeferredPhotoProcessorPrewarmingSupported",
    "ShaderPrewarmingEnabled",
    "ShaderPrecompilationEnabled",
    "ShaderPrecompilationSupported",
    "DemosaicSupported",
    "PrewarmShaders",
    "WideColorSupported",
    "HDR10BitVideoSupported",
    "AppleLogSupported",
    "DolbyVisionSupported",
];

/// ANE/Apple-ISP version integers zeroed when present in `AVCaptureDeviceCommonSettings` or per-device entries.
const ZEROED_VERSION_SETTINGS: &[&str] = &[
    "SemanticRenderingVersion",
    "SemanticDevelopmentVersion",
    "SmartStyleRenderingVersion",
    "TextureStyleRenderingVersion",
    "PhotographicStylesVersion",
    "DeepFusionVersion",
    "NRFVersion",
    "SoftISPVersion",
    "SoftwareFlashRenderingVersion",
    "DemosaicVersion",
    "PortraitRenderingVersion",
    "SDOFRenderingVersion",
    "DeferredProcessingVersion",
];

/// High-impact common settings explicitly written into `AVCaptureDeviceCommonSettings` even when absent from the
/// model's base plist (CMCapture defaults several of these to enabled when omitted).
const FORCED_COMMON_DISABLED_BOOLS: &[&str] = &[
    "SmartStyleRenderingSupported",
    "TextureStyleSupported",
    "PhotographicStylesSupported",
    "SoftISPSupported",
    "softISPSupported",
    "SoftwareFlashRenderingSupported",
    "DeepFusionSupported",
    "DeferredProcessingSupported",
    "DeferredPhotoProcessingSupported",
    "PrewarmingSupported",
    "CameraLaunchPrewarmingSupported",
    "DeferredPhotoProcessorPrewarmingSupported",
    "ShaderPrewarmingEnabled",
    "ShaderPrecompilationEnabled",
    "BackgroundBlurSupported",
    "BackgroundReplacementSupported",
    "StudioLightingSupported",
    "ReactionEffectsSupported",
    "HDR10BitVideoSupported",
    "DolbyVisionSupported",
    "AppleLogSupported",
    "CinematicVideoSupported",
    "ActionModeSupported",
    "SpatialOverCaptureSupported",
    "StereoVideoCaptureSupported",
    "CenterStageSupported",
    "CinematicFramingSupported",
    "SmartFramingSupported",
    "ProResSupported",
    "AppleLogSupportedForProRes",
    "AppleLog2SupportedForProRes",
    "DICOMCaptureSupported",
    "TeleAutoVideoFrameRateAllows24FPS",
];

const FORCED_COMMON_ZEROED_VERSIONS: &[&str] = &[
    "SemanticRenderingVersion",
    "SmartStyleRenderingVersion",
    "TextureStyleRenderingVersion",
    "DeepFusionVersion",
    "SoftISPVersion",
];

fn supported_lens_name(name: &str) -> bool {
    matches!(name, "Back Camera" | "Front Camera" | "Back Ultra Wide Camera" | "Back Telephoto Camera")
}
const VIDEO_TARGETS: &[(i64, i64)] = &[(1280, 720), (1920, 1080), (3840, 2160)];
// Normal (non-constrained high speed) capture only. A camera-level AE range is not
// evidence that a particular output can sustain a rate; join it with the YUV duration.
const VIDEO_RATES: &[u32] = &[24, 30, 60, 120];
// An unqualified preset is not an opt-in to HFR. Prefer normal playback cadence.
const PRESET_RATE_ORDER: &[u32] = &[30, 24, 60, 120];
// Ordinary S26 Ultra YUV Video. Restore exact fixed 24 when the same
// duration and AE evidence that governs 30/60 supports it. 120 remains a
// separate constrained-high-speed path, not a nominal normal capture rate.
const S26_VIDEO_RATES: &[u32] = &[24, 30, 60];

impl MeasuredVideoMode {
    pub(crate) fn is_credible(&self) -> bool {
        if !VIDEO_TARGETS.contains(&(self.width, self.height))
            || !VIDEO_RATES.contains(&self.fps)
            || !(60..=120).contains(&self.frame_timestamps_ns.len())
            || self.frame_timestamps_ns.first() == Some(&0)
            || self.missed_frames != 0
        {
            return false;
        }
        if self.cadence_policy == MeasuredCadencePolicy::HalUhd60V2 {
            return self.fixed_request
                && (self.width, self.height, self.fps) == (3840, 2160, 60)
                && valid_hal_uhd60_samples(&self.frame_timestamps_ns);
        }
        let mut previous = self.frame_timestamps_ns[0];
        let interval_limit = 1_000_000_000u64.div_ceil(u64::from(self.fps)) * 3 / 2;
        for &timestamp in &self.frame_timestamps_ns[1..] {
            let Some(interval) = timestamp.checked_sub(previous) else { return false };
            if interval == 0 || interval > interval_limit {
                return false;
            }
            previous = timestamp;
        }
        let elapsed = self.frame_timestamps_ns[self.frame_timestamps_ns.len() - 1] - self.frame_timestamps_ns[0];
        let intervals = (self.frame_timestamps_ns.len() - 1) as u64;
        if elapsed == 0 || elapsed > 5_000_000_000 {
            return false;
        }
        let expected = elapsed * u64::from(self.fps);
        (expected * 950..=expected * 1050).contains(&(intervals * 1_000_000_000_000))
    }
}

// Match the versioned HAL-only producer in runtime/bridges/camera/camctl.rs.
// Validate the original sensor intervals again instead of trusting a reported mean/gap count.
fn valid_hal_uhd60_samples(timestamps: &[u64]) -> bool {
    const T: u64 = 1_000_000_000u64.div_ceil(60);
    if timestamps.len() != 120 || timestamps[0] == 0 {
        return false;
    }
    let mut long = 0;
    let mut previous_long = false;
    for pair in timestamps.windows(2) {
        let Some(gap) = pair[1].checked_sub(pair[0]) else { return false };
        let near = (T * 9 / 10..=T * 11 / 10).contains(&gap);
        let extended = (T * 3 / 2 + 1..=T * 21 / 10).contains(&gap);
        if !near && (!extended || previous_long) {
            return false;
        }
        long += usize::from(extended);
        previous_long = extended;
    }
    let intervals = timestamps.len() - 1;
    if long * 100 > intervals * 5 {
        return false;
    }
    let elapsed = timestamps[timestamps.len() - 1] - timestamps[0];
    let observed = intervals as u128 * 1_000_000_000u128 * 100;
    let target = u128::from(elapsed) * 60;
    (95 * target..=105 * target).contains(&observed)
}

type VideoConfiguration = (i64, i64, u32);

fn has_video_inventory(lens: &CameraLens, s26_ultra: bool) -> bool {
    (s26_ultra && lens.native_still.is_some())
        || !lens.video_modes.is_empty()
        || !lens.fps_ranges.is_empty()
        || lens.measured_video_modes.iter().any(MeasuredVideoMode::is_credible)
}

fn supported_video_rates(lens: &CameraLens, width: i64, height: i64, s26_ultra: bool) -> Vec<u32> {
    let Some(mode) = lens.video_modes.iter().find(|mode| mode.width == width && mode.height == height) else {
        return Vec::new();
    };
    let duration_fits = |fps: u32| {
        // A min frame duration bounds the maximum achievable rate. Round the
        // rational frame interval up to the next representable nanosecond.
        let divisor = u64::from(fps);
        let frame_duration = 1_000_000_000u64.div_ceil(divisor);
        (!s26_ultra || mode.min_frame_duration_ns > 0) && mode.min_frame_duration_ns <= frame_duration
    };
    let exact: Vec<u32> = VIDEO_RATES
        .iter()
        .copied()
        .filter(|&fps| {
            (!s26_ultra || S26_VIDEO_RATES.contains(&fps))
                && duration_fits(fps)
                && lens.fps_ranges.iter().any(|range| range.min == fps && range.max == fps)
        })
        .collect();
    // S26U dedicated movie transport opens [fps,fps] on the selected physical lens.
    // A covering variable AE range describes a different request, not a fixed mode.
    if s26_ultra || !exact.is_empty() {
        return exact;
    }
    // Some Android HALs only expose variable AE FPS ranges (e.g. [15, 30]) without an exact
    // fixed (fps, fps) entry. Fall back to covering ranges bounded by min_frame_duration_ns.
    VIDEO_RATES
        .iter()
        .copied()
        .filter(|&fps| duration_fits(fps) && lens.fps_ranges.iter().any(|range| range.min <= fps && range.max >= fps))
        .collect()
}

fn supported_video_modes(lens: &CameraLens, s26_ultra: bool) -> Vec<VideoConfiguration> {
    let mut modes: Vec<_> = VIDEO_TARGETS
        .iter()
        .flat_map(|&(width, height)| {
            supported_video_rates(lens, width, height, s26_ultra).into_iter().map(move |fps| (width, height, fps))
        })
        .collect();
    modes.extend(
        lens.measured_video_modes
            .iter()
            .filter(|probe| {
                // A bounded, verified HAL probe may override an understated duration on
                // this exact route/resolution, never add an absent stream or AE range.
                // Retain the old acceptance behavior outside S26U only for legacy evidence.
                // S26U publishes only supported normal movie rates;
                // evidence for constrained HFR remains separate.
                if !s26_ultra && probe.cadence_policy == MeasuredCadencePolicy::Strict {
                    return probe.is_credible();
                }
                (!s26_ultra || S26_VIDEO_RATES.contains(&probe.fps))
                    && probe.fixed_request
                    && probe.is_credible()
                    && lens.video_modes.iter().any(|mode| (mode.width, mode.height) == (probe.width, probe.height))
                    && lens.fps_ranges.iter().any(|range| (range.min, range.max) == (probe.fps, probe.fps))
            })
            .map(|probe| (probe.width, probe.height, probe.fps)),
    );
    modes.sort_unstable();
    modes.dedup();
    modes
}

fn intersect_video_modes(mode_sets: &[Vec<VideoConfiguration>]) -> Vec<VideoConfiguration> {
    let Some((first, rest)) = mode_sets.split_first() else {
        return Vec::new();
    };
    let mut common = first.to_vec();
    for modes in rest {
        common.retain(|mode| modes.contains(mode));
    }
    common
}

fn physical_camera_video_modes(name: &str, lens: &CameraLens, s26_ultra: bool) -> (bool, Vec<VideoConfiguration>) {
    if name == "Back Telephoto Camera" {
        if let TelephotoRoute::Shared { five } = &lens.telephoto {
            let primary_has = has_video_inventory(lens, s26_ultra);
            let five_has = has_video_inventory(five, s26_ultra);
            let observed = primary_has || five_has;
            if !s26_ultra && primary_has && !five_has {
                return (true, supported_video_modes(lens, s26_ultra));
            }
            if !s26_ultra && !primary_has && five_has {
                return (true, supported_video_modes(five, s26_ultra));
            }
            return (
                observed,
                intersect_video_modes(&[
                    supported_video_modes(lens, s26_ultra),
                    supported_video_modes(five, s26_ultra),
                ]),
            );
        }
    }
    (has_video_inventory(lens, s26_ultra), supported_video_modes(lens, s26_ultra))
}

/// Provider marker required before publishing a virtual Wide-backed UHD mode
/// that another constituent can only configure while dormant.
pub const CAMERA_STANDBY_VIDEO_MARKER: &str = "oneios-camera-standby-video-v1";
/// Legacy v7 profile key; only retained to migrate already installed profiles.
pub const CAMERA_FHD25_ALIAS_KEY: &str = "iDroidFHD25Alias";
/// Process-local CameraUI policy, not a persistent com.apple.camera preference.
const S26U_MOVIE_PAL_SUPPORTED: &str = "iDroidMoviePALSupported"; // obsolete UI opt-out
const S26U_MOVIE_INVENTORY: &str = "iDroidS26UltraMovieInventory";
pub const CAMERA_PHOTO_HIRES_MARKER: &str = "oneios-camera-photo-hires-v2";
pub const CAMERA_PRIVATE_VIDEO_MARKER: &str = "oneios-camera-private-video-v1";
pub const CAMERA_PRIVATE_VIDEO_24_MARKER: &str = "oneios-camera-private-video-24-v1";
pub const CAMERA_PRIVATE_VIDEO_KEY: &str = "iDroidExperimentalPrivateLogicalVideoModes";
const LEGACY_PRIVATE_VIDEO_KEY: &str = "iDroidExperimentalPrivateLogicalUHD60";
// Single source of truth: the guest's PRIVATE movie list in formats.inc
// (`[name isEqual:@"1080p30"]?oneios_video_tuple(1920,1080,30):...`). fwprep
// derives its tuples from that list at compile time; a guest edit that breaks
// the pattern fails the build instead of silently drifting. Declaration order
// preserves the historical compact bits 0..3; normal 24 uses bits 4/5.
const PRIVATE_VIDEO_GUEST_CATALOG: &str = include_str!("../../../../../userland/ikernel-camera/formats.inc");
const fn unfold_private_video_tuples(catalog: &[u8]) -> [VideoConfiguration; 6] {
    let needle = b"?oneios_video_tuple(";
    let mut tuples = [(0, 0, 0); 6];
    let mut found = 0usize;
    let mut i = 0usize;
    while i + needle.len() <= catalog.len() {
        let mut k = 0usize;
        while k < needle.len() && catalog[i + k] == needle[k] {
            k += 1;
        }
        if k == needle.len() {
            let mut nums = [0i64; 3];
            let mut n = 0usize;
            let mut j = i + needle.len();
            while j < catalog.len() && catalog[j] != b')' {
                if catalog[j].is_ascii_digit() {
                    let mut value: i64 = 0;
                    while j < catalog.len() && catalog[j].is_ascii_digit() {
                        value = value * 10 + (catalog[j] - b'0') as i64;
                        j += 1;
                    }
                    if n < 3 {
                        nums[n] = value;
                    }
                    n += 1;
                } else {
                    j += 1;
                }
            }
            if found < 6 {
                tuples[found] = (nums[0], nums[1], nums[2] as u32);
            }
            found += 1;
            i = j;
        } else {
            i += 1;
        }
    }
    if found != 6 {
        panic!("guest PRIVATE movie catalog must list exactly six tuples");
    }
    tuples
}
const PRIVATE_VIDEO_TUPLES: [VideoConfiguration; 6] =
    unfold_private_video_tuples(PRIVATE_VIDEO_GUEST_CATALOG.as_bytes());
/// Receipt names (`1920x1080@30`) in declaration order, derived from the same tuples.
pub fn private_video_receipt_modes() -> [String; 6] {
    PRIVATE_VIDEO_TUPLES.map(|(w, h, fps)| format!("{w}x{h}@{fps}"))
}
const PRIVATE_REAR_DEVICES: [&str; 4] =
    ["Back Camera", "Back Ultra Wide Camera", "Back Telephoto Camera", "Back Triple Camera"];
fn private_video_declaration(mask: u8) -> PlistValue {
    PlistValue::Array(
        PRIVATE_VIDEO_TUPLES
            .iter()
            .enumerate()
            .filter(|(i, _)| mask & (1 << i) != 0)
            .map(|(_, &(w, h, fps))| s(&video_format_name(w, h, fps)))
            .collect(),
    )
}
fn private_video_mask(value: &PlistValue) -> Option<u8> {
    let mut mask = 0;
    for mode in value.as_array()? {
        let i = PRIVATE_VIDEO_TUPLES
            .iter()
            .position(|&(w, h, fps)| mode.as_string() == Some(&video_format_name(w, h, fps)))?;
        if mask & (1 << i) != 0 {
            return None;
        }
        mask |= 1 << i;
    }
    (mask != 0).then_some(mask)
}

// CMCapture resolves the virtual format on its physical AVCaptureDevice and
// Fig streams. A Fig shape alone is insufficient: the 24C69 regression
// selected 1080p30 on all three constituents after asking for Triple UHD60.
// This checks their matching *graph* records, not physical transport support.
fn movie_graph_row(ms: &Dictionary, mode: &str, w: i64, h: i64, fps: u32, selectable: bool) -> bool {
    let Some(format) = ms
        .get("AVCaptureDeviceFormats")
        .and_then(PlistValue::as_dictionary)
        .and_then(|f| f.get(mode))
        .and_then(PlistValue::as_dictionary)
    else {
        return false;
    };
    let Some(stream) = ms
        .get("FigCaptureStreamFormats")
        .and_then(PlistValue::as_dictionary)
        .and_then(|f| f.get(mode))
        .and_then(PlistValue::as_dictionary)
    else {
        return false;
    };
    let Some(presets) = ms.get("AVCaptureSessionPresets").and_then(PlistValue::as_dictionary) else { return false };
    let preset_key = format!("AVCaptureSessionPreset{mode}");
    let exact =
        |row: &Dictionary, key: &str, value: i64| row.get(key).and_then(PlistValue::as_signed_integer) == Some(value);
    let fps = i64::from(fps);
    format.get("CaptureStreamFormat").and_then(PlistValue::as_string) == Some(mode)
        && exact(format, "Width", w)
        && exact(format, "Height", h)
        && exact(format, "MinFrameRate", fps)
        && exact(format, "MaxFrameRate", fps)
        && exact(format, "MaxFrameRateOverride", fps)
        && exact(stream, "SensorWidth", w)
        && exact(stream, "SensorHeight", h)
        && exact(stream, "MaxFrameRate", fps)
        && if h == 720 {
            true // Lower-level 720p formats do not require a named Camera.app preset.
        } else if selectable {
            presets.get(&preset_key).and_then(PlistValue::as_dictionary).is_some_and(|preset| {
                preset.get("DeviceFormat").and_then(PlistValue::as_string) == Some(mode)
                    && exact(preset, "MinFrameRate", fps)
                    && exact(preset, "MaxFrameRate", fps)
            })
        } else {
            // Graph-only backing is not a selectable standalone preset, even
            // through an alias such as High or the generic 4K preset.
            !presets.contains_key(&preset_key)
                && !presets.values().any(|p| {
                    p.as_dictionary().and_then(|d| d.get("DeviceFormat")).and_then(PlistValue::as_string) == Some(mode)
                })
        }
}
const S26U_MOVIE_30_60_ONLY: &str = "iDroidNormalMovie30And60Only";

fn is_group_uhd_video((w, h, fps): VideoConfiguration) -> bool {
    (w, h) == (3840, 2160) && S26_VIDEO_RATES.contains(&fps)
}

fn virtual_camera_video_modes(
    required: &[&str],
    lenses: &HashMap<String, CameraLens>,
    s26_ultra: bool,
    standby_video: bool,
) -> (bool, Vec<VideoConfiguration>) {
    let mut observed = false;
    let mut mode_sets = Vec::with_capacity(required.len() + 1);
    for lens in required.iter().flat_map(|name| lenses[*name].physical_routes()) {
        observed |= has_video_inventory(lens, s26_ultra);
        mode_sets.push(supported_video_modes(lens, s26_ultra));
    }
    let mut common = intersect_video_modes(&mode_sets);
    if s26_ultra && standby_video {
        // Wide is the virtual device's base/initial capture route. Only it can
        // introduce a non-common UHD movie tuple. The physical per-role table
        // still governs every Start/switch; never publish a tele-only union.
        if required.contains(&"Back Camera") {
            if let Some(wide) = lenses.get("Back Camera") {
                common.extend(supported_video_modes(wide, true).into_iter().filter(|m| is_group_uhd_video(*m)));
            }
        }
        common.sort_unstable();
        common.dedup();
    }
    if s26_ultra || !observed || !common.is_empty() {
        return (observed, common);
    }
    // If a sub-lens omitted video modes/fps ranges (or reported disjoint modes), intersect the
    // lenses that did report usable modes, then fall back to the primary wide Back Camera's
    // video modes, and finally to the standard 1080p30/720p30 fallback (observed=false) rather
    // than stripping every Video preset from the virtual multi-camera device.
    let populated: Vec<Vec<VideoConfiguration>> = mode_sets.into_iter().filter(|m| !m.is_empty()).collect();
    let populated_common = intersect_video_modes(&populated);
    if !populated_common.is_empty() {
        return (true, populated_common);
    }
    if let Some(back) = lenses.get("Back Camera") {
        let back_modes = supported_video_modes(back, s26_ultra);
        if !back_modes.is_empty() {
            return (true, back_modes);
        }
    }
    (false, Vec::new())
}

fn video_format_name(width: i64, height: i64, fps: u32) -> String {
    let resolution = match (width, height) {
        (1280, 720) => "720p",
        (1920, 1080) => "1080p",
        (3840, 2160) => "2160p",
        _ => return format!("{width}x{height}p{fps}"),
    };
    format!("{resolution}{fps}")
}

fn preset_format(preset: &str, available: &[VideoConfiguration]) -> Option<VideoConfiguration> {
    let lower = preset.to_ascii_lowercase();
    // These features need separate session/encoder support, not merely a like-sized image.
    if ["8k", "hdr", "dolby", "prores", "cinematic", "spatial", "highspeed", "slowmotion"]
        .iter()
        .any(|tag| lower.contains(tag))
    {
        return None;
    }
    let aliases: &[(&str, &[(i64, i64)])] = &[
        ("3840x2160", &[(3840, 2160)]),
        ("2160", &[(3840, 2160)]),
        ("4k", &[(3840, 2160)]),
        ("uhd", &[(3840, 2160)]),
        ("1920x1080", &[(1920, 1080)]),
        ("1080", &[(1920, 1080)]),
        ("1280x720", &[(1280, 720)]),
        ("720", &[(1280, 720)]),
        ("640x480", &[(1280, 720)]),
        ("352x288", &[(1280, 720)]),
        ("medium", &[(1280, 720)]),
        ("low", &[(1280, 720)]),
    ];
    // Remove the full resolution token before looking for a requested FPS, so
    // "3840x2160" does not accidentally match "60". Multiple or unsupported rate
    // tokens (e.g. "2160p240") are not a request for the default.
    // Keep the unqualified format in lockstep with the guest's FormatIndex
    // selection: 1080p30, then 720p30, not the first sorted "1080p120".
    let default_sizes: &[(i64, i64)] = &[(1920, 1080), (1280, 720), (3840, 2160)];
    let (remaining, preferred) = match aliases.iter().find(|(token, _)| lower.contains(token)) {
        Some((token, sizes)) => (lower.replacen(token, "", 1), *sizes),
        None => (lower, default_sizes),
    };
    let mut numbers = remaining.split(|c: char| !c.is_ascii_digit()).filter(|s| !s.is_empty());
    let exact_rate = match numbers.next() {
        Some(token) => Some(token.parse::<u32>().ok()?),
        None => None,
    };
    if numbers.next().is_some() {
        return None;
    }
    PRESET_RATE_ORDER.iter().copied().find_map(|fps| {
        if exact_rate.is_some_and(|wanted| fps != wanted) {
            return None;
        }
        preferred.iter().copied().find_map(|(w, h)| available.contains(&(w, h, fps)).then_some((w, h, fps)))
    })
}

/// Virtual multi-camera devices in Apple's `AVCaptureSession.plist` and the physical lenses required to enable each.
fn virtual_camera_requirements(name: &str) -> Option<&'static [&'static str]> {
    match name {
        "Back Dual Camera" => Some(&["Back Camera", "Back Telephoto Camera"]),
        "Back Dual Wide Camera" => Some(&["Back Camera", "Back Ultra Wide Camera"]),
        "Back Triple Camera" => Some(&["Back Camera", "Back Ultra Wide Camera", "Back Telephoto Camera"]),
        _ => None,
    }
}

fn lens_port_and_role(name: &str, five_only: bool) -> (&'static str, i64) {
    match name {
        "Front Camera" => ("PortTypeFront", 2),
        "Back Ultra Wide Camera" => ("PortTypeBackSuperWide", 3),
        "Back Telephoto Camera" => ("PortTypeBackTelephoto", if five_only { 5 } else { 4 }),
        _ => ("PortTypeBack", 1),
    }
}

/// Both scales are relative to the wide lens, not to a dual/triple device's first port.
struct LensZoom {
    // From the HAL when valid, or an explicitly labelled nominal fallback. Not an EXIF override.
    optical: f64,
    source: &'static str,
    // UI stop for a known model. Other models continue using their optical positions.
    display: Option<f64>,
}

impl LensZoom {
    fn client_base(&self) -> f64 {
        self.display.unwrap_or(self.optical)
    }
}

fn lens_zoom(role: i64, lens: Option<&CameraLens>, lenses: &HashMap<String, CameraLens>, s26_ultra: bool) -> LensZoom {
    let nominal = match role {
        1 | 2 => 1.0,
        3 if s26_ultra => 0.6,
        3 => 0.5,
        4 => 3.0,
        5 => 5.0,
        _ => unreachable!("not a physical lens role"),
    };
    let display = s26_ultra.then_some(nominal);
    if role == 1 || role == 2 {
        return LensZoom { optical: 1.0, source: "reference", display };
    }
    // Raw focal lengths on different sensor sizes aren't directly comparable.
    let wide_mm = lenses.get("Back Camera").and_then(|lens| lens.route_equiv35_mm);
    let ratio = |candidate: Option<&CameraLens>| -> Option<f64> {
        let mm = candidate?.route_equiv35_mm?;
        let wide = wide_mm?;
        let zoom = mm / wide;
        // Keep the inputs in the range the guest actually accepts.
        (mm.is_finite() && wide.is_finite() && mm > 0.0 && wide > 0.0 && (0.01..=100.0).contains(&zoom)).then_some(zoom)
    };
    if let Some(zoom) = ratio(lens) {
        let mut consistent = if role == 3 { zoom < 1.0 } else { zoom > 1.0 };
        if role == 4 || role == 5 {
            if let Some(three) = lenses.get("Back Telephoto Camera") {
                if let TelephotoRoute::Shared { five } = &three.telephoto {
                    // If one row lacks optics it will use its existing role label.
                    // Do not publish an inverted 3x/5x pair to the zoom switcher.
                    let tele3 = ratio(Some(three)).filter(|&r| r > 1.0).unwrap_or(3.0);
                    let tele5 = ratio(Some(five)).filter(|&r| r > 1.0).unwrap_or(5.0);
                    consistent &= tele3 < tele5;
                }
            }
        }
        if consistent {
            return LensZoom { optical: zoom, source: "equiv35", display };
        }
    }
    LensZoom { optical: nominal, source: "nominal", display }
}

#[derive(Default, Clone, Copy)]
struct ControlSupport {
    auto: bool,
    smooth: bool,
    manual_focus: bool,
    manual_exposure: bool,
}

impl ControlSupport {
    fn write(self, device: &mut Dictionary) {
        device.insert("hasAutoFocus".into(), b(self.auto));
        device.insert("smoothAutoFocusSupported".into(), b(self.smooth));
        device.insert("manualFocusSupported".into(), b(self.manual_focus));
        device.insert("manualExposureSupported".into(), b(self.manual_exposure));
    }
}

// An unrestricted dual/triple/telephoto port cannot promise a control if an
// eligible constituent doesn't implement it. Don't conflate laser-assisted AF
// internal to the HAL with manual position, smooth AF ramps, or exposure control.
fn control_support<'a>(ports: impl IntoIterator<Item = &'a CameraLens>, s26: bool) -> ControlSupport {
    ports
        .into_iter()
        .flat_map(CameraLens::physical_routes)
        .map(|l| {
            let legacy = l.native_still.is_none() && !s26;
            let auto = l.has_auto_focus.unwrap_or(legacy);
            ControlSupport {
                auto,
                smooth: legacy && auto, // No native smooth-focus ramp capability in v1.
                manual_focus: l.manual_focus_supported.unwrap_or(legacy && auto),
                manual_exposure: l.manual_exposure_supported.unwrap_or(legacy),
            }
        })
        .reduce(|a, b| ControlSupport {
            auto: a.auto && b.auto,
            smooth: a.smooth && b.smooth,
            manual_focus: a.manual_focus && b.manual_focus,
            manual_exposure: a.manual_exposure && b.manual_exposure,
        })
        .unwrap_or_default()
}

/// A V54 telephoto Fig port can contain two physically different Android cameras.
/// Its freely switchable Fig formats are the common subset. Preserve the individual
/// mode lists (even if disjoint) so the guest can reject an ineligible physical route.
fn video_roles(required: &[&str], lenses: &HashMap<String, CameraLens>, s26_ultra: bool) -> PlistValue {
    let mut table = Dictionary::new();
    let mut add = |role: i64, lens: &CameraLens| {
        let modes = supported_video_modes(lens, s26_ultra);
        let inventory_state = match (lens.video_modes.is_empty(), lens.fps_ranges.is_empty()) {
            (false, false) => "enumerated",
            (true, true) if lens.measured_video_modes.is_empty() => "unknown",
            _ => "partial",
        };
        let zoom = lens_zoom(role, Some(lens), lenses, s26_ultra);
        let mut row = Dictionary::new();
        row.insert("inventoryState".into(), s(inventory_state));
        row.insert(
            "formats".into(),
            PlistValue::Array(modes.iter().map(|&(w, h, fps)| s(&video_format_name(w, h, fps))).collect()),
        );
        row.insert("zoomFactor".into(), PlistValue::Real(zoom.optical));
        row.insert("zoomSource".into(), s(zoom.source));
        if let Some(label) = zoom.display {
            // Do not regenerate optics from a rounded UI label (or labels from EXIF).
            row.insert("displayZoomFactor".into(), PlistValue::Real(label));
        }
        if let Some((w, h)) = lens.native_still {
            row.insert("nativeStillWidth".into(), int(w));
            row.insert("nativeStillHeight".into(), int(h));
        }
        if let Some(mm) = lens.minimum_focus_distance_mm {
            row.insert("minimumFocusDistanceMM".into(), int(mm));
        }
        for (key, capability) in [
            ("hasAutoFocus", lens.has_auto_focus),
            ("manualFocusSupported", lens.manual_focus_supported),
            ("manualExposureSupported", lens.manual_exposure_supported),
        ] {
            if let Some(value) = capability {
                row.insert(key.into(), b(value));
            }
        }
        table.insert(role.to_string(), PlistValue::Dictionary(row));
    };
    for name in required {
        let lens = &lenses[*name];
        let (_, role) = lens_port_and_role(name, matches!(lens.telephoto, TelephotoRoute::FiveOnly));
        add(role, lens);
        if let TelephotoRoute::Shared { five } = &lens.telephoto {
            add(5, five);
        }
    }
    PlistValue::Dictionary(table)
}

/// SM-S928B oneios-camera-v1 inventory, 2026-12-16. V54 minimumFocusDistance is in
/// millimetres (1000 / min_fd). The 5x lens shares the telephoto port.
pub fn s24_ultra_default_lenses() -> HashMap<String, CameraLens> {
    let mut lenses = HashMap::with_capacity(4);
    lenses.insert(
        "Back Camera".to_string(),
        CameraLens {
            width: 4080,
            height: 3060,
            // About 9.8 mm across 4080 active columns in the binned wide mode.
            pixel_size: Some(2.4),
            focal_length: Some(6.3),
            lens_f_number: Some(1.7),
            has_auto_focus: Some(true),
            minimum_focus_distance_mm: Some(100),
            ..Default::default()
        },
    );
    lenses.insert(
        "Back Ultra Wide Camera".to_string(),
        CameraLens {
            width: 4000,
            height: 3000,
            pixel_size: Some(1.4),
            focal_length: Some(2.2),
            lens_f_number: Some(2.2),
            has_auto_focus: Some(true),
            minimum_focus_distance_mm: Some(50),
            ..Default::default()
        },
    );
    lenses.insert(
        "Back Telephoto Camera".to_string(),
        CameraLens {
            width: 4000,
            height: 3000,
            pixel_size: Some(1.12),
            focal_length: Some(7.9),
            lens_f_number: Some(2.4),
            has_auto_focus: Some(true),
            minimum_focus_distance_mm: Some(400),
            telephoto: TelephotoRoute::Shared {
                five: Box::new(CameraLens {
                    width: 4080,
                    height: 3060,
                    pixel_size: Some(1.4),
                    focal_length: Some(18.6),
                    lens_f_number: Some(3.4),
                    has_auto_focus: Some(true),
                    minimum_focus_distance_mm: Some(800),
                    ..Default::default()
                }),
            },
            ..Default::default()
        },
    );
    lenses.insert(
        "Front Camera".to_string(),
        CameraLens {
            width: 4000,
            height: 3000,
            pixel_size: Some(1.12),
            focal_length: Some(3.3),
            lens_f_number: Some(2.2),
            has_auto_focus: Some(true),
            minimum_focus_distance_mm: Some(200),
            ..Default::default()
        },
    );
    lenses
}

/// One UI's 12 MP stills on the SM-S948 (S26 Ultra) are 4000x3000 (3000x4000 in portrait) on every
/// lens. Align every V54 lens with that single 4:3 geometry instead of exposing the HAL's mixed
/// readout sizes (4000x3000 on wide, ultrawide and front, 4080x3060 on tele5, 3648x2736 on tele3).
/// The native camera link uniformly scales tele3 3648x2736 and tele5 4080x3060 to 4000x3000
/// without cropping them.
pub fn normalize_s26_ultra_stills(lenses: &mut HashMap<String, CameraLens>) {
    for (name, lens) in lenses.iter_mut() {
        lens.width = 4000;
        lens.height = 3000;
        if let TelephotoRoute::Shared { five } = &mut lens.telephoto {
            five.width = 4000;
            five.height = 3000;
        }
        // One UI S26 Ultra EXIF values, checked against four rear-lens captures on 2026-12-18.
        // The HAL's diagonal-only estimate gives 66/113 mm for the teles; One UI stores 69/115 mm.
        match name.as_str() {
            "Back Camera" => lens.equiv35_mm = Some(23.0),
            "Back Ultra Wide Camera" => lens.equiv35_mm = Some(13.0),
            "Back Telephoto Camera" => {
                lens.equiv35_mm = Some(if matches!(lens.telephoto, TelephotoRoute::FiveOnly) { 115.0 } else { 69.0 });
                if let TelephotoRoute::Shared { five } = &mut lens.telephoto {
                    five.equiv35_mm = Some(115.0);
                }
            }
            _ => {}
        }
    }
}

/// Fallback session preset names if an iOS 27 device plist delegates all presets to `deviceInfoBase`
/// and no sibling device carries presets.
const FALLBACK_SESSION_PRESETS: &[&str] = &[
    "Common",
    "AVCaptureSessionPresetPhoto",
    "AVCaptureSessionPresetHigh",
    "AVCaptureSessionPreset1920x1080",
    "AVCaptureSessionPresetMedium",
    "AVCaptureSessionPresetLow",
    "AVCaptureSessionPreset1280x720",
    "AVCaptureSessionPreset640x480",
    "AVCaptureSessionPreset352x288",
    "AVCaptureSessionPresetInputPriority",
];

fn strip_model_suffix(raw: &str) -> &str {
    raw.strip_suffix("AP").or_else(|| raw.strip_suffix("DEV")).unwrap_or(raw)
}

fn disable_device_framing_capabilities(d: &mut Dictionary) {
    for &k in &["CenterStageSupported", "CinematicFramingSupported", "SmartFramingSupported"] {
        d.insert(k.into(), b(false));
    }
}

fn disable_ane_isp_keys(d: &mut Dictionary) {
    for &k in DISABLED_BOOL_SETTINGS {
        if d.contains_key(k) {
            d.insert(k.into(), b(false));
        }
    }
    for &k in ZEROED_VERSION_SETTINGS {
        if d.contains_key(k) {
            d.insert(k.into(), int(0));
        }
    }
    for (k, v) in d.iter_mut() {
        if k == "iDroidLensProperties" || k == "iDroidTele5LensProperties" {
            continue;
        }
        if let Some(sub) = v.as_dictionary_mut() {
            disable_ane_isp_keys(sub);
        }
    }
}

/// Resolves `CMCapture.framework/<TARGET>/AVCaptureSession.plist` from `System/Library/Caches/idroid/identity`
/// (`target_type=V54` or `board=V54AP` on iPhone18,2 -> `V54/AVCaptureSession.plist`), falling back to `V54`, `V68`, `D27`,
/// or any `<dir>/AVCaptureSession.plist` present under `CMCapture.framework`.
pub fn camera_profile_path(root: &Path) -> PathBuf {
    let cm_root = root.join(CMCAPTURE_REL);
    let candidate_for = |target: &str| -> Option<PathBuf> {
        if target.is_empty() || !target.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return None;
        }
        let cand = cm_root.join(target).join("AVCaptureSession.plist");
        cand.exists().then_some(cand)
    };

    let id_path = root.join(REGISTRY_DIR).join(crate::identity::IDENTITY_FILE);
    if let Ok(raw) = read_file(&id_path) {
        let text = String::from_utf8_lossy(&raw);
        let mut candidates = Vec::new();
        for prefix in ["target_type=", "board="] {
            for line in text.lines() {
                if let Some(val) = line.strip_prefix(prefix).map(str::trim) {
                    if !val.is_empty() {
                        let val = val.to_ascii_uppercase();
                        candidates.push(val.clone());
                        let stripped = strip_model_suffix(&val);
                        if stripped != val && !stripped.is_empty() {
                            candidates.push(stripped.to_string());
                        }
                    }
                }
            }
        }
        for target in candidates {
            if let Some(cand) = candidate_for(&target) {
                return cand;
            }
        }
    }

    // Keep this order aligned with oneios_load_camera_profile in the native guest provider.
    for fallback in ["V54", "V68", "D27"] {
        if let Some(cand) = candidate_for(fallback) {
            return cand;
        }
    }

    if let Ok(entries) = std::fs::read_dir(&cm_root) {
        let mut dirs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        dirs.sort();
        for dir in dirs {
            let cand = dir.join("AVCaptureSession.plist");
            if cand.exists() {
                return cand;
            }
        }
    }

    root.join(DEFAULT_CAMERA_PROFILE)
}

fn parse_lenses(inventory: &[u8]) -> Result<HashMap<String, CameraLens>> {
    let val: JsonValue = serde_json::from_slice(inventory).map_err(|e| errorf!("{e}"))?;
    if val.is_null() {
        return Ok(HashMap::new());
    }
    let Some(map) = val.as_object() else {
        return Err(errorf!("json: cannot unmarshal into camera lens map"));
    };
    let mut lenses = HashMap::with_capacity(map.len());
    for (name, entry) in map {
        let Some(obj) = entry.as_object() else {
            return Err(errorf!("json: cannot unmarshal lens {name}"));
        };
        let mut lens = CameraLens::default();
        for (k, v) in obj {
            if v.is_null() {
                continue;
            }
            if k.eq_ignore_ascii_case("width") {
                lens.width = v.as_i64().ok_or_else(|| errorf!("json: invalid width for {name}"))?;
            } else if k.eq_ignore_ascii_case("height") {
                lens.height = v.as_i64().ok_or_else(|| errorf!("json: invalid height for {name}"))?;
            } else if k.eq_ignore_ascii_case("pixelsize") {
                lens.pixel_size = Some(v.as_f64().ok_or_else(|| errorf!("json: invalid pixelSize for {name}"))?);
            } else if k.eq_ignore_ascii_case("focallength") {
                lens.focal_length = Some(v.as_f64().ok_or_else(|| errorf!("json: invalid focalLength for {name}"))?);
            } else if k.eq_ignore_ascii_case("focallengthin35mmfilm") || k.eq_ignore_ascii_case("equiv35mm") {
                lens.equiv35_mm =
                    Some(v.as_f64().ok_or_else(|| errorf!("json: invalid focalLengthIn35mmFilm for {name}"))?);
                lens.route_equiv35_mm = lens.equiv35_mm;
            } else if k.eq_ignore_ascii_case("lensfnumber") {
                lens.lens_f_number = Some(v.as_f64().ok_or_else(|| errorf!("json: invalid lensFNumber for {name}"))?);
            } else if k.eq_ignore_ascii_case("hasautofocus") {
                lens.has_auto_focus =
                    Some(v.as_bool().ok_or_else(|| errorf!("json: invalid hasAutoFocus for {name}"))?);
            }
        }
        lenses.insert(name.clone(), lens);
    }
    Ok(lenses)
}

pub fn camera_cmd(args: &[String]) -> Result<()> {
    let microphone = args.len() == 4 && args[3] == "-microphone";
    if args.len() != 3 && !microphone {
        return Err(errorf!("camera needs ROOT PROVIDER CAPABILITIES.json [-microphone]"));
    }
    let inventory = read_file(&args[2])?;
    let lenses = parse_lenses(&inventory)?;
    for (name, lens) in &lenses {
        if !supported_lens_name(name)
            || lens.width <= 0
            || lens.height <= 0
            || lens.width > 4096
            || lens.height > 4096
            || lens.width * lens.height > 4096 * 3072
            || (lens.width | lens.height) & 1 != 0
        {
            return Err(errorf!("unsupported camera {} geometry {}x{}", quote(name), lens.width, lens.height));
        }
    }
    let root = Path::new(&args[0]);
    let path = camera_profile_path(root);
    let original = PathBuf::from(format!("{}.idroid-original", path.display()));
    let source = match read_file(&original) {
        Ok(raw) => raw,
        Err(err) if err.is_not_exist() => {
            let raw = read_file(&path)?;
            write_file_atomic(&original, &raw)?;
            raw
        }
        Err(err) => return Err(err),
    };
    let input = if microphone { CameraMicrophone::Firmware } else { CameraMicrophone::Disabled };
    let profile = configure_camera_profile_with_input(&source, &lenses, "unknown", input)?;
    let module = read_file(&args[1])?;
    if module.is_empty() {
        return Err(errorf!("empty camera provider"));
    }
    let target = root.join("System/Library/MediaCapture/ISP.mediacapture");
    mkdir_all(target.parent().unwrap_or(Path::new("")), 0o755)?;
    write_camera_file(&target, &module)?;
    write_camera_file(&path, &profile)?;
    default_camera_encoding(root)?;
    publish_camera_services(&root.join(REGISTRY_DIR).join(REGISTRY_FILE))
}

/// Configure a camera profile using the physical Android model observed by the caller.
pub fn configure_camera_profile(source: &[u8], lenses: &HashMap<String, CameraLens>, model: &str) -> Result<Vec<u8>> {
    configure_camera_profile_with_input(source, lenses, model, CameraMicrophone::Disabled)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CameraMicrophone {
    Disabled,
    Firmware,
    IDroidPcm,
}

impl CameraMicrophone {
    pub fn idroid_pcm(available: bool) -> Self {
        if available {
            Self::IDroidPcm
        } else {
            Self::Disabled
        }
    }
}

/// Keep the firmware audio presets only when the installed guest has microphone input.
pub fn configure_camera_profile_with_input(
    source: &[u8],
    lenses: &HashMap<String, CameraLens>,
    model: &str,
    input: CameraMicrophone,
) -> Result<Vec<u8>> {
    // Keep older callers and legacy ISP binaries on their intersection-only
    // contract. The verified guest preparation path opts in explicitly.
    configure_camera_profile_with_standby_video(source, lenses, model, input, false)
}

fn named_movie_rate(key: &str) -> Option<u32> {
    let key = key.strip_prefix("AVCaptureSessionPreset").unwrap_or(key);
    ["720p", "1080p", "2160p"].iter().find_map(|prefix| key.strip_prefix(prefix)?.parse().ok())
}

fn has_retired_movie_value(value: &PlistValue) -> bool {
    match value {
        PlistValue::Dictionary(d) => d.iter().any(|(key, val)| {
            key == CAMERA_FHD25_ALIAS_KEY
                || named_movie_rate(key).is_some_and(|rate| !S26_VIDEO_RATES.contains(&rate))
                || has_retired_movie_value(val)
        }),
        PlistValue::Array(a) => a.iter().any(has_retired_movie_value),
        PlistValue::String(s) => named_movie_rate(s).is_some_and(|rate| !S26_VIDEO_RATES.contains(&rate)),
        _ => false,
    }
}

/// The marker is the fresh exact logical rear qualification.
pub fn s26_photo_profile_current(source: &[u8], allow_hires: bool) -> bool {
    let Ok(profile) = unmarshal(source) else { return false };
    let Some(root) = profile.as_dictionary() else { return false };
    let mask = match root.get(photo::HIRES_KEY) {
        None => 0,
        Some(value) if allow_hires => match [1, 3].into_iter().find(|&m| *value == photo::hires_sizes(m)) {
            Some(m) => m,
            None => return false,
        },
        _ => return false,
    };
    let default = root.get(photo::DEFAULT_HIRES_KEY);
    if (mask & 1 != 0 && default != Some(&photo::default_hires_size())) || (mask & 1 == 0 && default.is_some()) {
        return false;
    }
    if mask != 0
        && !root
            .get("AVCaptureDeviceCommonSettings")
            .and_then(PlistValue::as_dictionary)
            .is_some_and(photo::processed_flags_clear)
    {
        return false;
    }
    let Some(devices) = root.get("AVCaptureDevices").and_then(PlistValue::as_array) else { return false };
    let mut seen = 0;
    for device in devices {
        let Some(d) = device.as_dictionary() else { return false };
        let name = d.get("uniqueName").and_then(PlistValue::as_string).unwrap_or_default();
        let local = photo::local_mask(name, mask);
        if mask != 0 && name != "Microphone" && !photo::processed_flags_clear(d) {
            return false;
        }
        if local != 0 {
            let bit = 1 << photo::REAR_NAMES.iter().position(|n| *n == name).unwrap();
            if seen & bit != 0 {
                return false;
            }
            seen |= bit;
        }
        if !photo::hires_device_current(d, mask) {
            return false;
        }
    }
    seen == if mask & 1 != 0 {
        0xf
    } else if mask & 2 != 0 {
        1
    } else {
        0
    }
}

/// The actual installed plist, rather than the runtime stamp, is the source
/// of truth about whether retired PAL/HFR declarations survive migration.
pub fn s26_movie_profile_has_retired_options(source: &[u8]) -> Result<bool> {
    Ok(has_retired_movie_value(&unmarshal(source)?))
}

/// Certify that the profile is generated for our current exact movie contract,
/// including an explicit named preset for every published HD/UHD format.
pub fn s26_movie_profile_current(source: &[u8], allow_private: bool) -> bool {
    let Ok(profile) = unmarshal(source) else { return false };
    let Some(dict) = profile.as_dictionary() else { return false };
    let mask = match dict.get(CAMERA_PRIVATE_VIDEO_KEY) {
        None => 0,
        Some(v) => match private_video_mask(v) {
            Some(mask) if allow_private => mask,
            _ => return false,
        },
    };
    if dict.contains_key(LEGACY_PRIVATE_VIDEO_KEY)
        || dict.get(S26U_MOVIE_INVENTORY).and_then(PlistValue::as_boolean) != Some(true)
        || (mask != 0
            && (dict.get(S26U_MOVIE_PAL_SUPPORTED).and_then(PlistValue::as_boolean) != Some(false)
                || dict.get(S26U_MOVIE_30_60_ONLY).and_then(PlistValue::as_boolean) != Some(true)))
        || (mask == 0 && (dict.contains_key(S26U_MOVIE_PAL_SUPPORTED) || dict.contains_key(S26U_MOVIE_30_60_ONLY)))
        || has_retired_movie_value(&profile)
    {
        return false;
    }
    let Some(devices) = dict.get("AVCaptureDevices").and_then(PlistValue::as_array) else { return false };
    let mut video = false;
    let mut seen = 0u8;
    for device in devices {
        let Some(d) = device.as_dictionary() else { return false };
        let name = d.get("uniqueName").and_then(PlistValue::as_string);
        let scope = PRIVATE_REAR_DEVICES.iter().position(|n| name == Some(n)).filter(|_| mask != 0);
        let marker = d.get(CAMERA_PRIVATE_VIDEO_KEY);
        if d.contains_key(LEGACY_PRIVATE_VIDEO_KEY) {
            return false;
        }
        if let Some(index) = scope {
            if marker.and_then(private_video_mask) != Some(mask) || seen & (1 << index) != 0 {
                return false;
            }
            seen |= 1 << index;
        } else if marker.is_some() {
            return false;
        }
        if name == Some("Microphone") {
            continue;
        }
        // Only physical Fig ports create sockets. Their separate-transport flag
        // is required to emit the host's mandatory S26U strict NV12 request.
        if matches!(
            name,
            Some(
                "Back Camera"
                    | "Front Camera"
                    | "Front Ultra Wide Camera"
                    | "Back Ultra Wide Camera"
                    | "Back Telephoto Camera"
            )
        ) && d.get("iDroidSeparateVideoTransport").and_then(PlistValue::as_boolean) != Some(true)
        {
            return false;
        }
        let Some(roles) = d.get("iDroidVideoModesByRole").and_then(PlistValue::as_dictionary) else { return false };
        if roles.is_empty() {
            return false;
        }
        let Some(ms) = d.get("MultiStream").and_then(PlistValue::as_dictionary) else { return false };
        let Some(formats) = ms.get("AVCaptureDeviceFormats").and_then(PlistValue::as_dictionary) else { return false };
        let Some(presets) = ms.get("AVCaptureSessionPresets").and_then(PlistValue::as_dictionary) else { return false };
        if ms.get("FigCaptureStreamFormats").and_then(PlistValue::as_dictionary).is_none() {
            return false;
        }
        // Every advertised group tuple must have a real AV and Fig row on all four devices.
        // A dormant physical row backs only the group; no preset may make it independently selectable.
        let mut required = if scope.is_some() { mask } else { 0 };
        for name in formats.keys() {
            let (w, h) = match name.split_once('p') {
                Some(("720", _)) => (1280, 720),
                Some(("1080", _)) => (1920, 1080),
                Some(("2160", _)) => (3840, 2160),
                _ => continue,
            };
            let Some(fps) = named_movie_rate(name) else { return false };
            let mut selectable = true;
            if let Some((index, bit)) = scope
                .zip(PRIVATE_VIDEO_TUPLES.iter().position(|mode| *mode == (w, h, fps)))
                .filter(|(_, bit)| required & (1 << bit) != 0 && video_format_name(w, h, fps) == *name)
            {
                required &= !(1 << bit);
                if index != 3 {
                    let role_keys: &[&str] = match index {
                        0 => &["1"],
                        1 => &["3"],
                        _ => &["4", "5"],
                    };
                    selectable = role_keys.iter().all(|key| {
                        roles
                            .get(*key)
                            .and_then(PlistValue::as_dictionary)
                            .and_then(|row| row.get("formats"))
                            .and_then(PlistValue::as_array)
                            .is_some_and(|modes| modes.iter().any(|m| m.as_string() == Some(name)))
                    });
                    let dormant = d
                        .get("iDroidStandbyVideoModes")
                        .and_then(PlistValue::as_array)
                        .map_or(0, |modes| modes.iter().filter(|m| m.as_string() == Some(name)).count());
                    if dormant != usize::from(!selectable) {
                        return false;
                    }
                }
            }
            if !movie_graph_row(ms, name, w, h, fps, selectable) {
                return false;
            }
        }
        if required != 0 {
            return false;
        }
        for (key, val) in presets {
            if let Some(name) =
                key.strip_prefix("AVCaptureSessionPreset").filter(|name| named_movie_rate(name).is_some())
            {
                if !formats.contains_key(name)
                    || val.as_dictionary().and_then(|d| d.get("DeviceFormat")).and_then(PlistValue::as_string)
                        != Some(name)
                {
                    return false;
                }
            }
        }
        video = true;
    }
    video && (mask == 0 || seen == 0xf)
}

/// Only set `standby_video` when the installed/staged ISP provider declares
/// CAMERA_STANDBY_VIDEO_MARKER and implements the dormant-stream contract.
pub fn configure_camera_profile_with_standby_video(
    source: &[u8],
    lenses: &HashMap<String, CameraLens>,
    model: &str,
    input: CameraMicrophone,
    standby_video: bool,
) -> Result<Vec<u8>> {
    configure_camera_profile_with_private_video(source, lenses, model, input, standby_video, 0)
}

/// Only the preparer's positive static PRIVATE capability receipt can enable this
/// experiment. This is an unbound rear group, never evidence of a physical YUV tuple.
pub fn configure_camera_profile_with_private_video(
    source: &[u8],
    lenses: &HashMap<String, CameraLens>,
    model: &str,
    input: CameraMicrophone,
    standby_video: bool,
    private_video: u8,
) -> Result<Vec<u8>> {
    configure_camera_profile_with_photo_hires(source, lenses, model, input, standby_video, private_video, 0)
}

/// Positive fresh same-parent query only. The 12MP canonical logical Photo
/// graph remains intact until the guest makes an exact qualified still request.
pub fn configure_camera_profile_with_photo_hires(
    source: &[u8],
    lenses: &HashMap<String, CameraLens>,
    model: &str,
    input: CameraMicrophone,
    standby_video: bool,
    private_video: u8,
    photo_hires: u8,
) -> Result<Vec<u8>> {
    let s26_ultra = model.starts_with("SM-S948");
    let standby_video = standby_video && s26_ultra;
    let bounded_s26 = s26_ultra && !lenses.is_empty() && lenses.values().all(photo::fits_processed_still);
    let five_only =
        matches!(lenses.get("Back Telephoto Camera").map(|lens| &lens.telephoto), Some(TelephotoRoute::FiveOnly));
    let tele_zoom =
        lens_zoom(if five_only { 5 } else { 4 }, lenses.get("Back Telephoto Camera"), lenses, s26_ultra).client_base();
    let ultra_zoom = lens_zoom(3, lenses.get("Back Ultra Wide Camera"), lenses, s26_ultra).client_base();
    let mut profile =
        unmarshal(source)?.into_dictionary().ok_or_else(|| errorf!("camera profile is not a dictionary"))?;
    let devices = profile.get("AVCaptureDevices").and_then(PlistValue::as_array).cloned().unwrap_or_default();
    // A complete triple graph is mandatory: the guest streams and a shared tele
    // port must represent all four rear optics. Missing topology cannot degrade
    // the experiment into a physical-camera format.
    let complete_rear = ["Back Camera", "Back Ultra Wide Camera", "Back Telephoto Camera", "Back Triple Camera"]
        .into_iter()
        .all(|name| {
            devices.iter().any(|d| {
                d.as_dictionary().and_then(|d| d.get("uniqueName")).and_then(PlistValue::as_string) == Some(name)
            })
        })
        && ["Back Camera", "Back Ultra Wide Camera", "Back Telephoto Camera"]
            .into_iter()
            .all(|name| lenses.contains_key(name))
        && matches!(
            lenses.get("Back Telephoto Camera").map(|lens| &lens.telephoto),
            Some(TelephotoRoute::Shared { .. })
        );
    let private_video =
        if s26_ultra && standby_video && complete_rear && private_video < 1 << PRIVATE_VIDEO_TUPLES.len() {
            private_video
        } else {
            0
        };
    let photo_hires = if s26_ultra
        && complete_rear
        && bounded_s26
        && matches!(photo_hires, 1 | 3)
        && photo::REAR_NAMES[..3]
            .iter()
            .all(|name| lenses.get(*name).is_some_and(|lens| (lens.width, lens.height) == (4000, 3000)))
    {
        photo_hires
    } else {
        0
    };
    profile.remove(photo::HIRES_KEY);
    profile.remove(photo::DEFAULT_HIRES_KEY);
    if photo_hires & 1 != 0 {
        profile.insert(photo::DEFAULT_HIRES_KEY.into(), photo::default_hires_size());
    }
    if photo_hires != 0 {
        profile.insert(photo::HIRES_KEY.into(), photo::hires_sizes(photo_hires));
    }
    let private_modes: Vec<_> = PRIVATE_VIDEO_TUPLES
        .iter()
        .enumerate()
        .filter(|(i, _)| private_video & (1 << i) != 0)
        .map(|(_, m)| *m)
        .collect();
    profile.remove(LEGACY_PRIVATE_VIDEO_KEY);
    profile.remove(CAMERA_PRIVATE_VIDEO_KEY);
    if private_video != 0 {
        profile.insert(CAMERA_PRIVATE_VIDEO_KEY.into(), private_video_declaration(private_video));
    }
    let has_explicit_front = devices.iter().any(|entry| {
        entry.as_dictionary().and_then(|d| d.get("uniqueName")).and_then(PlistValue::as_string) == Some("Front Camera")
    });
    let has_front_ultra_wide = devices.iter().any(|entry| {
        entry.as_dictionary().and_then(|d| d.get("uniqueName")).and_then(PlistValue::as_string)
            == Some("Front Ultra Wide Camera")
    });
    // A physical Fig stream must have a matching named sensor mode for every
    // participating group, even when it cannot actively deliver that tuple.
    // Keep the dormant marker independent of AV graph geometry and native
    // device transport. Ordinary standby-only modes still use Fig shapes.
    let mut standby_modes: HashMap<&str, Vec<VideoConfiguration>> = HashMap::new();
    if standby_video {
        for d in &devices {
            let Some(name) = d.as_dictionary().and_then(|d| d.get("uniqueName")).and_then(PlistValue::as_string) else {
                continue;
            };
            let Some(required) = virtual_camera_requirements(name) else { continue };

            if !required.iter().all(|req| lenses.contains_key(*req)) {
                continue;
            }
            let (_, mut group) = virtual_camera_video_modes(required, lenses, s26_ultra, standby_video);
            if name == "Back Triple Camera" {
                group.extend(private_modes.iter().copied());
            }
            for &member in required {
                let (_, actual) = physical_camera_video_modes(member, &lenses[member], s26_ultra);
                let pending = standby_modes.entry(member).or_default();
                pending.extend(
                    group
                        .iter()
                        .copied()
                        .filter(|m| (is_group_uhd_video(*m) || private_modes.contains(m)) && !actual.contains(m)),
                );
                pending.sort_unstable();
                pending.dedup();
            }
        }
    }
    // V54 (iPhone18,2) delegates Front Ultra Wide Camera presets to a sidecar deviceInfoBase plist;
    // keep Back Camera's preset keys as fallback when normalizing it into "Front Camera".
    let fallback_presets = devices
        .iter()
        .filter_map(|entry| {
            let d = entry.as_dictionary()?;
            let presets = d.get("MultiStream")?.as_dictionary()?.get("AVCaptureSessionPresets")?.as_dictionary()?;
            if presets.is_empty() {
                None
            } else {
                Some(presets.clone())
            }
        })
        .next()
        .unwrap_or_default();

    let build_multistream = |wide: bool,
                             rear: bool,
                             existing_presets: Option<&Dictionary>,
                             lens: &CameraLens,
                             sensor: &CameraLens,
                             max_zoom: f64,
                             auto_focus: bool,
                             has_video_inventory: bool,
                             available_video: Vec<VideoConfiguration>,
                             standby_shapes: &[VideoConfiguration],
                             private_backing: &[VideoConfiguration]|
     -> PlistValue {
        let mut presets = existing_presets.cloned().unwrap_or_default();
        if presets.is_empty() {
            presets = fallback_presets.clone();
        }
        if presets.is_empty() {
            for &preset in FALLBACK_SESSION_PRESETS {
                presets.insert(preset.into(), dict([]));
            }
        }
        // Native inventory (including a record without reported video fields) and
        // S26U never infer a recordable format from a still image's dimensions.
        // Preserve the legacy transport for other explicitly supplied offline profiles.
        let has_video_inventory = has_video_inventory || s26_ultra;
        // A sidecar may leave only video presets on the physical device.
        if !presets.contains_key("AVCaptureSessionPresetPhoto") {
            presets.insert("AVCaptureSessionPresetPhoto".into(), dict([]));
        }
        if !has_video_inventory
            && lens.width >= 1920
            && lens.height >= 1080
            && !presets.contains_key("AVCaptureSessionPreset1920x1080")
        {
            presets.insert("AVCaptureSessionPreset1920x1080".into(), dict([]));
        }
        if has_video_inventory {
            presets.retain(|name, _| {
                name.contains("Photo") || name == "Common" || preset_format(name, &available_video).is_some()
            });
            for &(width, height) in VIDEO_TARGETS {
                let key = format!("AVCaptureSessionPreset{width}x{height}");
                if preset_format(&key, &available_video).is_some() {
                    // All presets are resolved once below with the same rate policy.
                    presets.insert(key, dict([]));
                }
            }
            if s26_ultra {
                // Stock firmware can omit a named preset even when the HAL
                // supports the actual tuple; publish exact HD/UHD named presets
                // without substituting a rate or another resolution.
                for &(width, height, fps) in &available_video {
                    if matches!((width, height), (1920, 1080) | (3840, 2160)) {
                        presets.insert(
                            format!("AVCaptureSessionPreset{}", video_format_name(width, height, fps)),
                            dict([]),
                        );
                    }
                }
            }
        }
        let format = format!("{}x{}", lens.width, lens.height);
        // CMCapture resolves the virtual device's Fig mode on every constituent port.
        // Keep native photo dimensions independent from the shared transport format.
        let photo_stream_name = format!("{}x{}", sensor.width, sensor.height);
        let has_1080p = if has_video_inventory {
            available_video.iter().any(|(w, h, _)| *w == 1920 && *h == 1080)
        } else {
            lens.width >= 1920 && lens.height >= 1080
        };
        let has_720p = if has_video_inventory {
            available_video.iter().any(|(w, h, _)| *w == 1280 && *h == 720)
        } else {
            lens.width >= 1280 && lens.height >= 720
        };
        let high_video = if has_1080p {
            "1080p30".to_string()
        } else if has_720p {
            "720p30".to_string()
        } else {
            format.clone()
        };
        let low_video = if has_720p { "720p30".to_string() } else { format.clone() };
        let af_system = if auto_focus { 2 } else { 0 };
        let make_format_dict = |w: i64, h: i64, stream_format: &str, fps: u32| -> PlistValue {
            let mut d = Dictionary::new();
            d.insert("Width".into(), int(w));
            d.insert("Height".into(), int(h));
            d.insert("CaptureStreamFormat".into(), s(stream_format));
            d.insert("MaxFrameRateOverride".into(), int(fps as i64));
            d.insert("AutoFocusSystem".into(), int(af_system));
            d.insert("VideoMaxZoomFactor".into(), PlistValue::Real(max_zoom));
            d.insert("HDR10BitVideoSupported".into(), b(false));
            d.insert("DolbyVisionSupported".into(), b(false));
            d.insert("AppleLogSupported".into(), b(false));
            d.insert("StereoVideoCaptureSupported".into(), b(false));
            d.insert("SpatialOverCaptureSupported".into(), b(false));
            d.insert("CinematicVideoSupported".into(), b(false));
            if lens.width >= 1920 && lens.height >= 1080 {
                d.insert(
                    "HighResStillImageDimensions".into(),
                    PlistValue::Array(vec![dict([("Width", int(lens.width)), ("Height", int(lens.height))])]),
                );
            }
            PlistValue::Dictionary(d)
        };
        let mut formats = Dictionary::new();
        formats.insert("Common".into(), dict([]));
        formats.insert(format.clone(), make_format_dict(lens.width, lens.height, &photo_stream_name, 30));
        if has_video_inventory {
            for &(width, height, fps) in available_video.iter().chain(private_backing) {
                let name = video_format_name(width, height, fps);
                let mut format = make_format_dict(width, height, &name, fps).into_dictionary().unwrap();
                // The dedicated exact-video HAL session has no separate still output.
                // Keep the still-capable Photo/shared formats above unchanged.
                if s26_ultra {
                    format.remove("HighResStillImageDimensions");
                    if rear {
                        // The dedicated HAL movie transport provides the lens's processed NV12.
                        // It has no Apple-ISP calibration or overscan for CMCapture's separate
                        // geometric-distortion-corrected preview/video outputs.
                        format.insert("GeometricDistortionCorrectionSupported".into(), b(false));
                    }
                }
                format.insert("MinFrameRate".into(), int(fps as i64));
                format.insert("MaxFrameRate".into(), int(fps as i64));
                formats.insert(name, PlistValue::Dictionary(format));
            }
        } else {
            if has_1080p {
                formats.insert("1080p30".into(), make_format_dict(1920, 1080, &photo_stream_name, 30));
            }
            if has_720p {
                formats.insert("720p30".into(), make_format_dict(1280, 720, &photo_stream_name, 30));
            }
        }
        if wide {
            for (w, h) in [(1920, 1440), (1440, 1080)] {
                if lens.width < w
                    || lens.height < h
                    || (has_video_inventory && !supported_video_rates(lens, w, h, s26_ultra).contains(&30))
                {
                    continue;
                }
                let key = format!("{w}x{h}");
                let mut device_format = formats
                    .remove(&key)
                    .unwrap_or_else(|| make_format_dict(w, h, &photo_stream_name, 30))
                    .into_dictionary()
                    .unwrap();
                device_format.insert("MultiCamSupported".into(), b(true));
                formats.insert(key, PlistValue::Dictionary(device_format));
            }
        }
        for (p, val) in presets.iter_mut() {
            if p == "Common" {
                continue;
            }
            if has_video_inventory {
                if p.contains("Photo") {
                    *val = dict([("DeviceFormat", s(&format))]);
                    continue;
                }
                if p.ends_with("640x480") && lens.width >= 640 && lens.height >= 480 {
                    // A VGA data output needs a 4:3 device format even when the
                    // same physical stream also supplies 720p/1080p video (iDroid #2658, #2842).
                    formats.insert("640x480".into(), make_format_dict(640, 480, &photo_stream_name, 30));
                    *val = dict([("DeviceFormat", s("640x480")), ("MinFrameRate", int(15)), ("MaxFrameRate", int(30))]);
                    continue;
                }
                if let Some((w, h, fps)) = preset_format(p, &available_video) {
                    *val = dict([
                        ("DeviceFormat", s(&video_format_name(w, h, fps))),
                        ("MinFrameRate", int(fps as i64)),
                        ("MaxFrameRate", int(fps as i64)),
                    ]);
                }
                continue;
            }
            let f: String = if p.contains("Photo") {
                format.clone()
            } else if p.ends_with("640x480") && lens.width >= 640 && lens.height >= 480 {
                // Keep the physical stream across resolution changes, but give explicit
                // VGA / 1080p / 4K presets their own output geometry (iDroid #2842, #3462).
                formats.insert("640x480".into(), make_format_dict(640, 480, &photo_stream_name, 30));
                "640x480".to_string()
            } else if p.ends_with("3840x2160") && lens.width >= 3840 && lens.height >= 2160 {
                formats.insert("3840x2160".into(), make_format_dict(3840, 2160, &photo_stream_name, 30));
                "3840x2160".to_string()
            } else if p.contains("1280x720")
                || p.contains("720")
                || p.contains("Medium")
                || p.contains("Low")
                || p.contains("640")
                || p.contains("352")
            {
                low_video.clone()
            } else {
                high_video.clone()
            };
            *val = dict([("DeviceFormat", s(&f)), ("MinFrameRate", int(15)), ("MaxFrameRate", int(30))]);
        }
        let mut ms = Dictionary::new();
        ms.insert("AVCaptureSessionPresets".into(), PlistValue::Dictionary(presets));
        ms.insert("AVCaptureDeviceFormats".into(), PlistValue::Dictionary(formats));
        // Photo retains the shared sensor-mode name. Actual video entries are
        // freely interchangeable only where advertised in the role table. A
        // marked standby shape may satisfy group graph construction, never an
        // independent device format or request to open an unsupported lens.
        let mut stream_formats = Dictionary::new();
        stream_formats.insert(
            photo_stream_name.clone(),
            dict([("SensorWidth", int(sensor.width)), ("SensorHeight", int(sensor.height)), ("MaxFrameRate", int(30))]),
        );
        for &(width, height, fps) in available_video.iter().chain(standby_shapes) {
            let name = video_format_name(width, height, fps);
            stream_formats.insert(
                name,
                dict([("SensorWidth", int(width)), ("SensorHeight", int(height)), ("MaxFrameRate", int(fps as i64))]),
            );
        }
        ms.insert("FigCaptureStreamFormats".into(), PlistValue::Dictionary(stream_formats));
        PlistValue::Dictionary(ms)
    };

    let mut active = Vec::new();
    let mut matched = std::collections::HashSet::new();
    let mut matched_virtual = std::collections::HashSet::new();
    let mut mic = None;
    for entry in devices {
        let Some(mut device) = entry.into_dictionary() else {
            continue;
        };
        let raw_name = device.get("uniqueName").and_then(PlistValue::as_string).unwrap_or_default().to_string();
        // Never keep a stale marker if the provider changed, the profile was
        // regenerated for another model, or a previously probed tuple is gone.
        device.remove(photo::HIRES_KEY);
        device.remove(photo::DEFAULT_HIRES_KEY);
        device.remove("iDroidStandbyVideoModes");
        device.remove(CAMERA_PRIVATE_VIDEO_KEY);
        device.remove(LEGACY_PRIVATE_VIDEO_KEY);
        device.remove(CAMERA_FHD25_ALIAS_KEY);
        if raw_name == "Microphone" {
            if input != CameraMicrophone::Disabled {
                // /dev/idroid-mic-pcm carries one 48 kHz input duplicated to stereo.
                // Advertising the iPhone microphone array also selects the cinematic
                // Audio Remix analysis graph, which crashes cameracaptured in BNNS.
                if input == CameraMicrophone::IDroidPcm && device.contains_key("cinematicAudioCaptureSupported") {
                    device.insert("cinematicAudioCaptureSupported".into(), b(false));
                }
                mic = Some(PlistValue::Dictionary(device));
            }
            continue;
        }
        if let Some(required) = virtual_camera_requirements(&raw_name) {
            if !required.iter().all(|req| lenses.contains_key(*req)) || !matched_virtual.insert(raw_name.clone()) {
                continue;
            }
            let Some(base_lens) = lenses.get("Back Camera") else {
                continue;
            };
            // Strip sidecar/depth/ANE keys on virtual multi-camera devices so Camera.app exposes the
            // rear lens switcher without Depth/Portrait/SmartStyle/HDR10 failures.
            device.remove("deviceInfoBase");
            device.remove("stillImageDepthDataType");
            device.remove("PortraitEffectsMatteMainImageDownscalingFactor");
            device.remove("constituentPhotoCalibrationDataSupported");
            // V54 calibrates its 4032-pixel readout and GDC corrections against iPhone optics.
            // The passthrough uses explicit zoom factors and the Android camera's own correction.
            device.remove("synchronizedStreamsBaseZoomFactorCalibrations");
            device.insert("mediaType".into(), s("vide"));
            device.insert("baseCaptureDeviceUniqueName".into(), s("Back Camera"));
            device.insert("stillImageNoiseReductionAndFusionScheme".into(), int(0));
            let controls = control_support(required.iter().map(|name| &lenses[*name]), s26_ultra);
            let has_af = controls.auto;
            let (has_video_inventory, mut available_video) =
                virtual_camera_video_modes(required, lenses, s26_ultra, standby_video);
            if private_video != 0 && raw_name == "Back Triple Camera" {
                device.insert(CAMERA_PRIVATE_VIDEO_KEY.into(), private_video_declaration(private_video));
                available_video.extend(private_modes.iter().copied());
                available_video.sort_unstable();
                available_video.dedup();
            }
            if let Some(mm) = required.iter().filter_map(|name| lenses[*name].minimum_focus_distance_mm).min() {
                device.insert("minimumFocusDistance".into(), int(mm));
            } else {
                device.remove("minimumFocusDistance");
            }
            device.insert("iDroidVideoModesByRole".into(), video_roles(required, lenses, s26_ultra));
            controls.write(&mut device);
            let (client_zooms, max_zoom) = match raw_name.as_str() {
                "Back Dual Wide Camera" => (
                    dict([
                        ("PortTypeBackSuperWide", PlistValue::Real(1.0)),
                        ("PortTypeBack", PlistValue::Real(1.0 / ultra_zoom)),
                    ]),
                    10.0,
                ),
                "Back Dual Camera" => (
                    dict([
                        ("PortTypeBack", PlistValue::Real(1.0)),
                        ("PortTypeBackTelephoto", PlistValue::Real(tele_zoom)),
                    ]),
                    15.0,
                ),
                _ => (
                    // Client units start at the ultrawide and use the same stops as the guest lens selector.
                    dict([
                        ("PortTypeBackSuperWide", PlistValue::Real(1.0)),
                        ("PortTypeBack", PlistValue::Real(1.0 / ultra_zoom)),
                        ("PortTypeBackTelephoto", PlistValue::Real(tele_zoom / ultra_zoom)),
                    ]),
                    20.0,
                ),
            };
            device.insert("synchronizedStreamsClientBaseZoomFactorsByPortType".into(), client_zooms.clone());
            device.insert("synchronizedStreamsBaseZoomFactorOverrides".into(), client_zooms);
            disable_ane_isp_keys(&mut device);
            disable_device_framing_capabilities(&mut device);
            let existing_presets = device
                .get("MultiStream")
                .and_then(PlistValue::as_dictionary)
                .and_then(|m| m.get("AVCaptureSessionPresets"))
                .and_then(PlistValue::as_dictionary)
                .cloned();
            device.insert(
                "MultiStream".into(),
                build_multistream(
                    false,
                    true,
                    existing_presets.as_ref(),
                    base_lens,
                    base_lens,
                    max_zoom,
                    has_af,
                    has_video_inventory,
                    available_video,
                    &[],
                    &[],
                ),
            );
            photo::describe_processed_still(&mut device, bounded_s26);
            photo::describe_hires(&mut device, photo_hires);
            active.push(PlistValue::Dictionary(device));
            continue;
        }
        let normalized_v54_front = !has_explicit_front
            && lenses.contains_key("Front Camera")
            && (raw_name == "Front Ultra Wide Camera" || (!has_front_ultra_wide && raw_name == "Front Virtual Camera"));
        let name = if normalized_v54_front { "Front Camera".to_string() } else { raw_name };
        let Some(lens) = lenses.get(&name) else {
            continue;
        };
        if !matched.insert(name.clone()) {
            continue;
        }
        // Strip sidecar deviceInfoBase on ALL kept lenses (both Back and Front): on V54 (iOS 27)
        // sidecar plists otherwise re-inject dozens of unconfigured stream formats, SensorRaw, and ANE features.
        device.remove("deviceInfoBase");
        if !device.contains_key("mediaType") {
            device.insert("mediaType".into(), s("vide"));
        }
        if normalized_v54_front {
            device.insert("uniqueName".into(), s("Front Camera"));
            for port_key in ["PortType", "portType"] {
                if device.get(port_key).and_then(PlistValue::as_string) == Some("PortTypeFrontSuperWide") {
                    device.insert(port_key.into(), s("PortTypeFront"));
                }
            }
            for type_key in ["deviceType", "DeviceType", "AVCaptureDeviceType", "captureDeviceType"] {
                if let Some(val) = device.get(type_key).and_then(PlistValue::as_string).map(str::to_owned) {
                    if val.contains("UltraWide") {
                        device.insert(type_key.into(), s(&val.replace("UltraWide", "WideAngle")));
                    }
                }
            }
        }
        let (port_type, role_id) = lens_port_and_role(&name, five_only);
        device.insert("iDroidPortType".into(), s(port_type));
        device.insert("iDroidCameraRole".into(), int(role_id));
        if private_video != 0 && PRIVATE_REAR_DEVICES[..3].contains(&name.as_str()) {
            // This physical port may own the group's socket. Its role table
            // still describes only native modes; actual start of a graph-only
            // tuple requires the group's explicit PRIVATE ACK.
            device.insert(CAMERA_PRIVATE_VIDEO_KEY.into(), private_video_declaration(private_video));
        }
        device.insert("iDroidVideoModesByRole".into(), video_roles(&[name.as_str()], lenses, s26_ultra));
        // Photo may use a 4:3 preview; a named, fixed-rate video format must start
        // its own exact 16:9 transport on the selected physical lens, including 30fps.
        if s26_ultra {
            device.insert("iDroidSeparateVideoTransport".into(), b(true));
            // The stock rear ultra-wide can still request Apple ISP rectification at the
            // device level, separately from GeometricDistortionCorrectionSupported in
            // each video format. This passthrough does not implement that correction.
            // Do not synthesize a device key or reinterpret an unknown profile type.
            if name == "Back Ultra Wide Camera"
                && device.get("geometricDistortionCorrection").and_then(PlistValue::as_boolean) == Some(true)
            {
                device.insert("geometricDistortionCorrection".into(), b(false));
            }
        } else {
            device.remove("iDroidSeparateVideoTransport");
        }
        let existing_presets = device
            .get("MultiStream")
            .and_then(PlistValue::as_dictionary)
            .and_then(|m| m.get("AVCaptureSessionPresets"))
            .and_then(PlistValue::as_dictionary)
            .cloned();
        device.insert("stillImageNoiseReductionAndFusionScheme".into(), int(0));
        disable_ane_isp_keys(&mut device);
        disable_device_framing_capabilities(&mut device);
        let controls = control_support([lens], s26_ultra);
        let has_af = controls.auto;
        let sensor = if name.starts_with("Back ") { lenses.get("Back Camera").unwrap_or(lens) } else { lens };
        let (has_video_inventory, available_video) = physical_camera_video_modes(&name, lens, s26_ultra);
        let private_backing = if private_video != 0 && PRIVATE_REAR_DEVICES[..3].contains(&name.as_str()) {
            // A synchronized Triple group needs the exact AV format and preset
            // on its virtual device, and matching underlying AV formats on all
            // constituents, not just dormant Fig sensor shapes.
            // Do NOT modify iDroidVideoModesByRole or clear standby markers:
            // these format-only backing rows do not enable a physical preset
            // or native capture, even when the member is the socket owner.
            private_modes.iter().copied().filter(|m| !available_video.contains(m)).collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let standby_shapes = standby_modes.get(name.as_str()).map(Vec::as_slice).unwrap_or_default();
        if !standby_shapes.is_empty() {
            device.insert(
                "iDroidStandbyVideoModes".into(),
                PlistValue::Array(standby_shapes.iter().map(|&(w, h, fps)| s(&video_format_name(w, h, fps))).collect()),
            );
        }
        device.insert(
            "MultiStream".into(),
            build_multistream(
                name == "Back Camera",
                name.starts_with("Back "),
                existing_presets.as_ref(),
                lens,
                sensor,
                10.0,
                has_af,
                has_video_inventory,
                available_video,
                standby_shapes,
                &private_backing,
            ),
        );
        if let Some(mm) = lens.minimum_focus_distance_mm {
            device.insert("minimumFocusDistance".into(), int(mm));
        } else {
            device.remove("minimumFocusDistance");
        }
        controls.write(&mut device);
        device.insert("iDroidLensProperties".into(), lens.optics());
        if let TelephotoRoute::Shared { five } = &lens.telephoto {
            device.insert("iDroidTele5LensProperties".into(), five.optics());
        } else {
            device.remove("iDroidTele5LensProperties");
        }
        photo::describe_processed_still(&mut device, bounded_s26);
        photo::describe_hires(&mut device, photo_hires);
        active.push(PlistValue::Dictionary(device));
    }
    if active.is_empty() || matched.len() != lenses.len() {
        return Err(errorf!("no matching camera profile for the available lenses"));
    }
    active.extend(mic);
    profile.insert("AVCaptureDevices".into(), PlistValue::Array(active));
    // Qualify evidence for the CameraUI adapter independently of preferences.
    // Current S26 UI suppresses PAL aliases but exposes exact qualified 24.
    // A transport tuple needs actual route evidence; never synthesize HFR.
    // A tool-only upgrade can still be paired with the v27.5 adapter. Its
    // PRIVATE decoder requires both historical booleans before examining
    // the graph. Current adapters ignore them as picker policy with the
    // stock-inventory marker. Never add them on unrelated profiles.
    if private_video != 0 {
        profile.insert(S26U_MOVIE_PAL_SUPPORTED.into(), b(false));
        profile.insert(S26U_MOVIE_30_60_ONLY.into(), b(true));
    } else {
        profile.remove(S26U_MOVIE_PAL_SUPPORTED);
        profile.remove(S26U_MOVIE_30_60_ONLY);
    }
    if s26_ultra {
        profile.insert(S26U_MOVIE_INVENTORY.into(), b(true));
    } else {
        profile.remove(S26U_MOVIE_INVENTORY);
    }
    // Trim the firmware's large initial camera memory pools and turn off Apple-ISP/Neural/Prewarm
    // effects (Portrait blur/lighting, SmartStyle/TextureStyle, SemanticRendering, SoftISP, DeepFusion,
    // Demosaic, DeferredProcessing, boot shader prewarming) so cameracaptured stays idle at boot and fits
    // under iOS's daemon jetsam ceiling on Android without ANE/shader failures.
    if !profile.contains_key("AVCaptureDeviceCommonSettings") {
        profile.insert("AVCaptureDeviceCommonSettings".into(), dict([]));
    }
    if let Some(common) = profile.get_mut("AVCaptureDeviceCommonSettings").and_then(PlistValue::as_dictionary_mut) {
        common.insert(
            "initialMemoryPoolSizeDistributionsMB".into(),
            dict([("Default", int(8)), ("RealTime", int(24)), ("WriteCombine", int(4))]),
        );
        disable_ane_isp_keys(common);
        for &k in FORCED_COMMON_DISABLED_BOOLS {
            common.insert(k.into(), b(false));
        }
        for &k in FORCED_COMMON_ZEROED_VERSIONS {
            common.insert(k.into(), int(0));
        }
        photo::describe_processed_still(common, bounded_s26);
    }
    marshal_binary(&PlistValue::Dictionary(profile))
}

fn write_camera_file(path: &Path, data: &[u8]) -> Result<()> {
    match read_file(path) {
        Ok(old) if old == data => Ok(()),
        Ok(_) => write_file_atomic(path, data),
        Err(err) if err.is_not_exist() => write_file_atomic(path, data),
        Err(err) => Err(err),
    }
}

// The software capture path can encode JPEG. Only seed the default when
// the guest user has not already selected a capture format.
pub fn default_camera_encoding(root: &Path) -> Result<()> {
    let path = root.join("private/var/mobile/Library/Preferences/com.apple.camera.plist");
    let mut prefs = match read_file(&path) {
        Ok(raw) => {
            unmarshal(&raw)?.into_dictionary().ok_or_else(|| errorf!("camera preferences are not a dictionary"))?
        }
        Err(err) if err.is_not_exist() => Dictionary::new(),
        Err(err) => return Err(err),
    };
    if prefs.contains_key("CAMUserPreferenceCaptureEncodingBehavior") {
        return Ok(());
    }
    prefs.insert("CAMUserPreferenceCaptureEncodingBehavior".into(), int(1));
    // CameraUI otherwise migrates Most Compatible back to High Efficiency
    // on first launch, requesting a file type the software encoder lacks.
    let migration = "CAMUserPreferenceDidPerformSpatialOverCaptureHighEfficiencyUpgrade";
    if !prefs.contains_key(migration) {
        prefs.insert(migration.into(), b(true));
    }
    let out = marshal_binary(&PlistValue::Dictionary(prefs))?;
    mkdir_all(path.parent().unwrap_or(Path::new("")), 0o755)?;
    write_file_atomic(&path, &out)
}

/// Disable unsupported framing controls without overriding CameraUI's selected video mode.
pub fn disable_s26_smart_framing(root: &Path) -> Result<()> {
    let path = root.join("private/var/mobile/Library/Preferences/com.apple.camera.plist");
    let mut prefs = match read_file(&path) {
        Ok(raw) => {
            unmarshal(&raw)?.into_dictionary().ok_or_else(|| errorf!("camera preferences are not a dictionary"))?
        }
        Err(err) if err.is_not_exist() => Dictionary::new(),
        Err(err) => return Err(err),
    };
    let bool_keys = [
        "CAMUserPreferencesWantsSmartFramingAutoZoomDefault",
        "CAMUserPreferencesWantsSmartFramingAutoRotationDefault",
        "CAMFeatureDevelopmentAllowSmartFraming",
        "CAMFeatureDevelopmentAllowAutoSmartFraming",
        "CAMFeatureDevelopmentAllowSmartFramingUsingDynamicAspectRatio",
        "CAMFeatureDevelopmentUserSelectableAspectRatio",
        "CAMFeatureDevelopmentAllowPortraitAspectRatio",
        "CAMFeatureDevelopmentAspectRatioCropThreeTwoSupported",
    ];
    let crop_key = "CAMUserPreferenceAspectRatioCrop";
    let video_control_key = "CAMUserPreferenceEnableVideoConfigurationControl";
    let video_configuration_key = "CAMUserPreferenceVideoConfiguration";
    let stale_forced_video_preferences = prefs.get(video_control_key).and_then(PlistValue::as_boolean) == Some(false)
        && prefs.get(video_configuration_key).and_then(PlistValue::as_signed_integer) == Some(13);
    let already_configured =
        bool_keys.iter().all(|key| prefs.get(*key).and_then(PlistValue::as_boolean) == Some(false))
            && prefs.get(crop_key).and_then(PlistValue::as_signed_integer) == Some(0)
            && !stale_forced_video_preferences;
    if already_configured {
        return Ok(());
    }
    for key in bool_keys {
        prefs.insert(key.into(), b(false));
    }
    prefs.insert(crop_key.into(), int(0));
    if stale_forced_video_preferences {
        prefs.remove(video_control_key);
        prefs.remove(video_configuration_key);
    }
    let out = marshal_binary(&PlistValue::Dictionary(prefs))?;
    mkdir_all(path.parent().unwrap_or(Path::new("")), 0o755)?;
    write_file_atomic(&path, &out)
}

/// Refresh only the camera services of an existing native registry.
pub fn publish_camera_services(path: &Path) -> Result<()> {
    let mut tree = read_registry(path)?;
    let next_id = max_registry_id(&tree) + 1;
    let RegValue::Dict(root_dict) = &mut tree else {
        return Err(errorf!("camera registry has no AppleARMPE"));
    };
    let Some(RegValue::Array(children)) = root_dict.get_mut("children") else {
        return Err(errorf!("camera registry has no AppleARMPE"));
    };
    for child in children.iter_mut() {
        let RegValue::Dict(platform) = child else {
            continue;
        };
        if platform.get("class") != Some(&v_str("AppleARMPE")) {
            continue;
        }
        let mut ids = Ids { next: next_id };
        let mut services = match platform.get("children") {
            Some(RegValue::Array(a)) => a.clone(),
            _ => Vec::new(),
        };
        for mut svc in camera_services(&mut ids) {
            let mut idx = None;
            for (i, entry) in services.iter().enumerate() {
                if let RegValue::Dict(node) = entry {
                    if node.get("class") == Some(&v_str(&svc.class)) {
                        match node.get("id") {
                            Some(RegValue::Num(v)) => {
                                svc.id = *v;
                                idx = Some(i);
                                break;
                            }
                            _ => return Err(errorf!("invalid {} service ID", svc.class)),
                        }
                    }
                }
            }
            let val = node_value(&svc);
            match idx {
                Some(i) => services[i] = val,
                None => services.push(val),
            }
        }
        platform.set("children", RegValue::Array(services));
        return write_camera_file(path, &serialize_registry(&tree));
    }
    Err(errorf!("camera registry has no AppleARMPE"))
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::plistx::write_plist;
    use crate::registry::{install_registry, u32 as dt_u32, REGISTRY_TREE};
    use crate::util::testutil::TempDir;
    use std::fs;

    // Keep the input stock: only the named devices exist until the real profile generator runs.
    pub(crate) fn stock_devices(names: &[&str]) -> Vec<u8> {
        stock_devices_with(names, |name| dict([("uniqueName", s(name))]))
    }

    fn stock_devices_with(names: &[&str], build: impl Fn(&str) -> PlistValue) -> Vec<u8> {
        marshal_binary(&dict([("AVCaptureDevices", PlistValue::Array(names.iter().map(|name| build(name)).collect()))]))
            .unwrap()
    }

    pub(crate) fn devices(profile: &PlistValue) -> &[PlistValue] {
        profile.as_dictionary().unwrap()["AVCaptureDevices"].as_array().unwrap()
    }

    pub(crate) fn find_device<'a>(profile: &'a PlistValue, name: &str) -> Option<&'a Dictionary> {
        devices(profile)
            .iter()
            .filter_map(PlistValue::as_dictionary)
            .find(|d| d["uniqueName"].as_string() == Some(name))
    }

    pub(crate) fn named_device<'a>(profile: &'a PlistValue, name: &str) -> &'a Dictionary {
        find_device(profile, name).unwrap_or_else(|| panic!("missing device {name}"))
    }

    fn stream_dict(device: &Dictionary) -> &Dictionary {
        device["MultiStream"].as_dictionary().unwrap()
    }

    fn tiny_tree() -> Vec<u8> {
        let mut out = dt_u32(1);
        out.extend_from_slice(&dt_u32(0));
        let mut name = [0u8; 32];
        name[..4].copy_from_slice(b"name");
        out.extend_from_slice(&name);
        out.extend_from_slice(&dt_u32(12));
        out.extend_from_slice(b"device-tree\0");
        out
    }

    #[test]
    fn test_camera_install_and_upgrade() {
        let root_dir = TempDir::new();
        let root = root_dir.path();
        let profile_path = root.join(DEFAULT_CAMERA_PROFILE);
        fs::create_dir_all(profile_path.parent().unwrap()).unwrap();
        let devices: Vec<PlistValue> = ["Back Camera", "Front Camera"]
            .into_iter()
            .map(|name| {
                dict([
                    ("uniqueName", s(name)),
                    (
                        "MultiStream",
                        dict([(
                            "AVCaptureSessionPresets",
                            dict([("Common", dict([])), ("Photo", dict([])), ("Video", dict([]))]),
                        )]),
                    ),
                ])
            })
            .collect();
        write_plist(
            &profile_path,
            &dict([
                ("AVCaptureDevices", PlistValue::Array(devices)),
                (
                    "AVCaptureDeviceCommonSettings",
                    dict([
                        (
                            "initialMemoryPoolSizeDistributionsMB",
                            dict([("Default", int(100)), ("RealTime", int(200)), ("WriteCombine", int(50))]),
                        ),
                        ("BackgroundBlurSupported", b(true)),
                        ("SemanticRenderingVersion", int(3)),
                        ("softISPSupported", b(true)),
                    ]),
                ),
            ]),
        )
        .unwrap();

        let tree_dir = TempDir::new();
        let tree = tree_dir.join("DeviceTree");
        fs::write(&tree, tiny_tree()).unwrap();
        install_registry(root, &tree).unwrap();
        // Older local IPSW installs retain only the generated registry.
        fs::remove_file(root.join(REGISTRY_DIR).join(REGISTRY_TREE)).unwrap();

        let tmp = TempDir::new();
        let module = tmp.join("provider");
        let caps = tmp.join("caps.json");
        let run = |payload: &str, inventory: &str| {
            fs::write(&module, payload).unwrap();
            fs::write(&caps, inventory).unwrap();
            camera_cmd(&[
                root.to_string_lossy().into_owned(),
                module.to_string_lossy().into_owned(),
                caps.to_string_lossy().into_owned(),
            ])
            .unwrap();
        };

        let original = fs::read(&profile_path).unwrap();
        let rear = r#"{"Back Camera":{"width":4096,"height":3072}}"#;
        let both = r#"{"Back Camera":{"width":4096,"height":3072},"Front Camera":{"width":3264,"height":2448}}"#;
        run("first", rear);
        let registry = root.join(REGISTRY_DIR).join(REGISTRY_FILE);
        let first = fs::read(&registry).unwrap();
        run("first", rear);
        assert_eq!(first, fs::read(&registry).unwrap(), "second boot changed service IDs or duplicated services");

        let pref = root.join("private/var/mobile/Library/Preferences/com.apple.camera.plist");
        let defaults = unmarshal(&fs::read(&pref).unwrap()).unwrap();
        let defaults_dict = defaults.as_dictionary().unwrap();
        assert_eq!(
            defaults_dict.get("CAMUserPreferenceCaptureEncodingBehavior").and_then(PlistValue::as_signed_integer),
            Some(1)
        );
        assert_eq!(
            defaults_dict
                .get("CAMUserPreferenceDidPerformSpatialOverCaptureHighEfficiencyUpgrade")
                .and_then(PlistValue::as_boolean),
            Some(true)
        );

        write_plist(&pref, &dict([("CAMUserPreferenceCaptureEncodingBehavior", int(2)), ("other", b(true))])).unwrap();
        let chosen = fs::read(&pref).unwrap();
        run("updated", both);
        assert_eq!(chosen, fs::read(&pref).unwrap(), "upgrade replaced user preferences");
        assert_eq!(
            original,
            fs::read(format!("{}.idroid-original", profile_path.display())).unwrap(),
            "upgrade replaced source profile"
        );
        assert_eq!(fs::read(root.join("System/Library/MediaCapture/ISP.mediacapture")).unwrap(), b"updated");

        let got = unmarshal(&fs::read(&profile_path).unwrap()).unwrap();
        let got_dict = got.as_dictionary().unwrap();
        assert_eq!(got_dict.get("AVCaptureDevices").and_then(PlistValue::as_array).unwrap().len(), 2);
        let common = got_dict.get("AVCaptureDeviceCommonSettings").and_then(PlistValue::as_dictionary).unwrap();
        let pools = common.get("initialMemoryPoolSizeDistributionsMB").and_then(PlistValue::as_dictionary).unwrap();
        assert_eq!(pools.get("RealTime").and_then(PlistValue::as_unsigned_integer), Some(24));
        assert_eq!(common.get("BackgroundBlurSupported").and_then(PlistValue::as_boolean), Some(false));
        assert_eq!(common.get("SemanticRenderingVersion").and_then(PlistValue::as_unsigned_integer), Some(0));

        for class in [b"AppleCamera".as_slice(), b"AppleM2ScalerCSCDriver".as_slice()] {
            assert!(
                first.windows(class.len()).any(|w| w == class),
                "missing registry class {}",
                String::from_utf8_lossy(class)
            );
        }
    }

    #[test]
    fn camera_encoding_seed_preserves_lens_and_migration_preferences_and_rejects_non_dicts() {
        let root = TempDir::new();
        let pref = root.join("private/var/mobile/Library/Preferences/com.apple.camera.plist");
        fs::create_dir_all(pref.parent().unwrap()).unwrap();
        let migration = "CAMUserPreferenceDidPerformSpatialOverCaptureHighEfficiencyUpgrade";
        let lens = "LastSelectedLens";
        write_plist(&pref, &dict([(lens, s("Front Camera")), (migration, b(false))])).unwrap();
        default_camera_encoding(root.path()).unwrap();
        let bytes = fs::read(&pref).unwrap();
        let saved = unmarshal(&bytes).unwrap();
        let prefs = saved.as_dictionary().unwrap();
        assert_eq!(prefs[lens], s("Front Camera"));
        assert_eq!(prefs[migration], b(false));
        assert_eq!(prefs["CAMUserPreferenceCaptureEncodingBehavior"], int(1));
        default_camera_encoding(root.path()).unwrap();
        assert_eq!(fs::read(&pref).unwrap(), bytes);
        write_plist(&pref, &PlistValue::Array(vec![])).unwrap();
        let malformed = fs::read(&pref).unwrap();
        assert!(default_camera_encoding(root.path()).is_err());
        assert_eq!(fs::read(&pref).unwrap(), malformed);
    }

    #[test]
    fn s26_still_geometry_normalizes_every_lens_and_shared_telephoto() {
        let mut lenses = s24_ultra_default_lenses();
        // Actual SM-S948 HAL readouts: tele3 is 3648x2736 and the other 4:3 stills are 4080x3060.
        let tele3 = lenses.get_mut("Back Telephoto Camera").unwrap();
        tele3.width = 3648;
        tele3.height = 2736;
        if let TelephotoRoute::Shared { five } = &mut tele3.telephoto {
            five.width = 4080;
            five.height = 3060;
        }
        lenses.get_mut("Back Camera").unwrap().width = 4080;
        lenses.get_mut("Back Camera").unwrap().height = 3060;
        lenses.get_mut("Back Ultra Wide Camera").unwrap().width = 4080;
        lenses.get_mut("Back Ultra Wide Camera").unwrap().height = 3060;
        normalize_s26_ultra_stills(&mut lenses);
        for lens in lenses.values() {
            assert_eq!((lens.width, lens.height), (4000, 3000));
        }
        let shared = lenses.values().find_map(|lens| match &lens.telephoto {
            TelephotoRoute::Shared { five } => Some(five),
            _ => None,
        });
        assert!(shared.is_some_and(|five| (five.width, five.height) == (4000, 3000)));

        let mk_dev = |name: &str| {
            dict([
                ("uniqueName", s(name)),
                (
                    "MultiStream",
                    dict([(
                        "AVCaptureSessionPresets",
                        dict([
                            ("AVCaptureSessionPresetPhoto", dict([])),
                            ("AVCaptureSessionPresetPhoto2592x1936", dict([])),
                            ("AVCaptureSessionPreset3840x2160", dict([])),
                            ("AVCaptureSessionPresetHigh120", dict([])),
                            ("AVCaptureSessionPresetHigh", dict([])),
                        ]),
                    )]),
                ),
            ])
        };
        let src = marshal_binary(&dict([(
            "AVCaptureDevices",
            PlistValue::Array(vec![
                mk_dev("Back Camera"),
                mk_dev("Front Camera"),
                mk_dev("Back Ultra Wide Camera"),
                mk_dev("Back Telephoto Camera"),
            ]),
        )]))
        .unwrap();
        let parsed = unmarshal(&configure_camera_profile(&src, &lenses, "SM-S948B").unwrap()).unwrap();
        let other_model = unmarshal(&configure_camera_profile(&src, &lenses, "SM-S918").unwrap()).unwrap();
        let other_presets = other_model.as_dictionary().unwrap()["AVCaptureDevices"].as_array().unwrap()[0]
            .as_dictionary()
            .unwrap()["MultiStream"]
            .as_dictionary()
            .unwrap()["AVCaptureSessionPresets"]
            .as_dictionary()
            .unwrap();
        assert!(other_presets.contains_key("AVCaptureSessionPreset3840x2160"));
        assert!(other_presets.contains_key("AVCaptureSessionPresetHigh120"));
        assert!(!other_model.as_dictionary().unwrap()["AVCaptureDevices"].as_array().unwrap()[0]
            .as_dictionary()
            .unwrap()
            .contains_key("iDroidSeparateVideoTransport"));
        for device in parsed.as_dictionary().unwrap()["AVCaptureDevices"].as_array().unwrap() {
            let profile = device.as_dictionary().unwrap();
            assert_eq!(profile.get("iDroidSeparateVideoTransport").and_then(PlistValue::as_boolean), Some(true));
            let ms = device.as_dictionary().unwrap()["MultiStream"].as_dictionary().unwrap();
            let formats = ms["AVCaptureDeviceFormats"].as_dictionary().unwrap();
            let presets = ms["AVCaptureSessionPresets"].as_dictionary().unwrap();
            assert!(!presets.contains_key("AVCaptureSessionPreset3840x2160"));
            assert!(!presets.contains_key("AVCaptureSessionPresetHigh120"));
            assert!(presets.contains_key("AVCaptureSessionPresetPhoto"));
            assert!(presets.contains_key("AVCaptureSessionPresetPhoto2592x1936"));
            // Even a 12MP still does not prove that the video bridge can deliver
            // an exact 1080p30 transport. This fixture has no video inventory.
            assert!(!presets.contains_key("AVCaptureSessionPresetHigh"));
            let photo = formats["4000x3000"].as_dictionary().unwrap();
            assert_eq!(
                photo["HighResStillImageDimensions"],
                PlistValue::Array(vec![dict([("Width", int(4000)), ("Height", int(3000))])])
            );
            let fig = ms["FigCaptureStreamFormats"].as_dictionary().unwrap()["4000x3000"].as_dictionary().unwrap();
            assert_eq!(fig["SensorWidth"].as_signed_integer(), Some(4000));
            assert_eq!(fig["SensorHeight"].as_signed_integer(), Some(3000));
        }
    }

    #[test]
    fn s26_hires_defaults_to_exact24_only_on_complete_logical_rear() {
        let mut lenses = s24_ultra_default_lenses();
        normalize_s26_ultra_stills(&mut lenses);
        let source = marshal_binary(&dict([(
            "AVCaptureDevices",
            PlistValue::Array(
                [
                    "Back Camera",
                    "Back Ultra Wide Camera",
                    "Back Telephoto Camera",
                    "Back Triple Camera",
                    "Front Camera",
                ]
                .into_iter()
                .map(|name| {
                    dict([
                        ("uniqueName", s(name)),
                        (
                            "MultiStream",
                            dict([(
                                "AVCaptureSessionPresets",
                                dict([
                                    ("AVCaptureSessionPresetPhoto", dict([])),
                                    ("AVCaptureSessionPresetPhoto2592x1936", dict([])),
                                ]),
                            )]),
                        ),
                        (
                            "InheritedOverrides",
                            dict([
                                ("UltraHighResolutionZeroShutterLagSupported", b(true)),
                                ("QuadraSupported", b(true)),
                                ("ProRAWSupported", b(true)),
                            ]),
                        ),
                    ])
                })
                .collect(),
            ),
        )]))
        .unwrap();
        let generate = |src: &[u8], model, mask| {
            configure_camera_profile_with_photo_hires(src, &lenses, model, CameraMicrophone::Disabled, false, 0, mask)
                .unwrap()
        };
        let high = generate(&source, "SM-S948B", 3);
        let plain = generate(&source, "SM-S948B", 0);
        assert!(s26_photo_profile_current(&high, true));
        assert!(!s26_photo_profile_current(&high, false));
        assert!(s26_movie_profile_current(&high, false));
        let mut wrong_default = unmarshal(&high).unwrap().into_dictionary().unwrap();
        let wide = wrong_default
            .get_mut("AVCaptureDevices")
            .unwrap()
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find_map(|v| v.as_dictionary_mut().filter(|d| d["uniqueName"].as_string() == Some("Back Camera")))
            .unwrap();
        wide.get_mut("MultiStream")
            .unwrap()
            .as_dictionary_mut()
            .unwrap()
            .get_mut("AVCaptureSessionPresets")
            .unwrap()
            .as_dictionary_mut()
            .unwrap()
            .insert("AVCaptureSessionPresetPhoto".into(), dict([("DeviceFormat", s("5712x4284"))]));
        assert!(!s26_photo_profile_current(&marshal_binary(&PlistValue::Dictionary(wrong_default)).unwrap(), true));
        // Reject stale alternate presets, misleading AV sensor dimensions,
        // old duplicate Photo24 rows, missing canonical markers, and transport
        // source dimensions masquerading as the native 48MP output.
        for wrong in 0..7 {
            let mut stale = unmarshal(&high).unwrap().into_dictionary().unwrap();
            let triple = stale
                .get_mut("AVCaptureDevices")
                .unwrap()
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find_map(|v| {
                    v.as_dictionary_mut().filter(|d| d["uniqueName"].as_string() == Some("Back Triple Camera"))
                })
                .unwrap();
            let ms = triple.get_mut("MultiStream").unwrap().as_dictionary_mut().unwrap();
            match wrong {
                0 => {
                    ms.get_mut("AVCaptureSessionPresets").unwrap().as_dictionary_mut().unwrap().insert(
                        "AVCaptureSessionPresetPhoto2592x1936".into(),
                        dict([("DeviceFormat", s("5712x4284"))]),
                    );
                }
                1 | 2 | 5 => {
                    let formats = ms.get_mut("AVCaptureDeviceFormats").unwrap().as_dictionary_mut().unwrap();
                    if wrong == 1 {
                        let row = formats.get_mut("4000x3000").unwrap().as_dictionary_mut().unwrap();
                        row.insert("Width".into(), int(5712));
                        row.insert("Height".into(), int(4284));
                    } else if wrong == 2 {
                        formats.insert("5712x4284".into(), formats["4000x3000"].clone());
                    } else {
                        formats
                            .get_mut("4000x3000")
                            .unwrap()
                            .as_dictionary_mut()
                            .unwrap()
                            .insert("HighResStillImageDimensions".into(), photo::hires_sizes(3));
                    }
                }
                _ => {
                    let fig = ms.get_mut("FigCaptureStreamFormats").unwrap().as_dictionary_mut().unwrap();
                    if wrong == 3 {
                        fig.insert("Photo24".into(), fig["4000x3000"].clone());
                    } else {
                        let (row, key) = if wrong == 4 {
                            ("4000x3000", photo::DEFAULT_HIRES_KEY)
                        } else {
                            (photo::NATIVE_48_ROW, photo::NATIVE_48_KEY)
                        };
                        fig.get_mut(row).unwrap().as_dictionary_mut().unwrap().remove(key);
                    }
                }
            }
            assert!(!s26_photo_profile_current(&marshal_binary(&PlistValue::Dictionary(stale)).unwrap(), true));
        }
        for wrong in 0..4 {
            let mut stale=unmarshal(&high).unwrap().into_dictionary().unwrap();
            let devices=stale.get_mut("AVCaptureDevices").unwrap().as_array_mut().unwrap();
            let name=if wrong==3 {"Back Ultra Wide Camera"} else {"Back Camera"};
            let ms=devices.iter_mut().find_map(|v| v.as_dictionary_mut().filter(|d| d["uniqueName"].as_string()==Some(name)))
                .unwrap().get_mut("MultiStream").unwrap().as_dictionary_mut().unwrap();
            match wrong {
                0 => {
                    ms.get_mut("AVCaptureDeviceFormats").unwrap().as_dictionary_mut().unwrap()
                        .get_mut("4000x3000").unwrap().as_dictionary_mut().unwrap().insert(
                            "HighResStillImageDimensions".into(), PlistValue::Array(vec![photo::default_hires_size(),photo::native_48_size()]));
                }
                1 => {
                    let f=ms.get_mut("AVCaptureDeviceFormats").unwrap().as_dictionary_mut().unwrap();
                    f.get_mut(photo::NATIVE_48_ROW).unwrap().as_dictionary_mut().unwrap().insert(
                        "HighResStillImageDimensions".into(), PlistValue::Array(vec![dict([("Width",int(4000)),("Height",int(3000))]),photo::native_48_size()]));
                }
                2 => {
                    ms.get_mut("AVCaptureSessionPresets").unwrap().as_dictionary_mut().unwrap()
                        .insert("AVCaptureSessionPresetHigh".into(),dict([("DeviceFormat", s(photo::NATIVE_48_ROW))]));
                }
                _ => {
                    let f=ms.get_mut("FigCaptureStreamFormats").unwrap().as_dictionary_mut().unwrap();
                    f.remove(photo::NATIVE_48_ROW);
                }
            }
            assert!(!s26_photo_profile_current(&marshal_binary(&PlistValue::Dictionary(stale)).unwrap(), true));
        }
        let mut unsafe_flags = unmarshal(&high).unwrap().into_dictionary().unwrap();
        unsafe_flags
            .get_mut("AVCaptureDeviceCommonSettings")
            .unwrap()
            .as_dictionary_mut()
            .unwrap()
            .insert("UltraHighResolutionZeroShutterLagSupported".into(), b(true));
        assert!(!s26_photo_profile_current(&marshal_binary(&PlistValue::Dictionary(unsafe_flags)).unwrap(), true));
        assert!(s26_photo_profile_current(&plain, false));
        let subset = generate(&source, "SM-S948B", 1);
        assert!(s26_photo_profile_current(&subset, true));
        assert_eq!(unmarshal(&subset).unwrap().as_dictionary().unwrap()[photo::HIRES_KEY], photo::hires_sizes(1));
        // A 48-only qualification is not a complete logical Photo graph.
        assert_eq!(generate(&source, "SM-S948B", 2), plain);
        let mut stale = unmarshal(&high).unwrap().into_dictionary().unwrap();
        stale.remove(photo::HIRES_KEY);
        assert!(!s26_photo_profile_current(&marshal_binary(&PlistValue::Dictionary(stale.clone())).unwrap(), true));
        for entry in stale.get_mut("AVCaptureDevices").unwrap().as_array_mut().unwrap() {
            entry.as_dictionary_mut().unwrap().remove(photo::HIRES_KEY);
        }
        assert!(!s26_photo_profile_current(&marshal_binary(&PlistValue::Dictionary(stale)).unwrap(), true));
        assert_eq!(generate(&high, "SM-S948B", 3), high);
        assert_eq!(generate(&high, "SM-S948B", 0), plain);
        assert_eq!(generate(&source, "SM-S948B", 7), plain);
        assert_eq!(generate(&source, "SM-S928B", 3), generate(&source, "SM-S928B", 0));
        let tree = unmarshal(&high).unwrap();
        let root = tree.as_dictionary().unwrap();
        assert_eq!(root[photo::HIRES_KEY], photo::hires_sizes(3));
        assert_eq!(root[photo::DEFAULT_HIRES_KEY], photo::default_hires_size());
        for d in root["AVCaptureDevices"].as_array().unwrap() {
            let device = d.as_dictionary().unwrap();
            let name = device["uniqueName"].as_string().unwrap();
            let wide = name == "Back Camera";
            let triple = name == "Back Triple Camera";
            let rear = photo::REAR_NAMES.contains(&name);
            assert_eq!(device.contains_key(photo::HIRES_KEY), rear);
            assert_eq!(device.contains_key(photo::DEFAULT_HIRES_KEY), triple);
            if rear {
                assert_eq!(device[photo::HIRES_KEY], photo::hires_sizes(if wide || triple { 3 } else { 1 }));
            }
            for k in [
                "QuadraSupported",
                "QuadraHighResolutionStillImageCaptureEnabled",
                "UltraHighResolutionZeroShutterLagSupported",
                "RAWCaptureSupported",
                "ProRAWSupported",
            ] {
                assert_eq!(device[k].as_boolean(), Some(false));
            }
            let inherited = device["InheritedOverrides"].as_dictionary().unwrap();
            for k in ["UltraHighResolutionZeroShutterLagSupported", "QuadraSupported", "ProRAWSupported"] {
                assert_eq!(inherited[k].as_boolean(), Some(false));
            }
            let ms = device["MultiStream"].as_dictionary().unwrap();
            let formats = ms["AVCaptureDeviceFormats"].as_dictionary().unwrap();
            let photo = formats["4000x3000"].as_dictionary().unwrap();
            assert_eq!(photo["Width"].as_signed_integer(), Some(4000));
            assert_eq!(photo["Height"], int(3000));
            if rear {
                assert_eq!(
                    photo["HighResStillImageDimensions"],
                    photo::native_sizes(if wide || triple { 3 } else { 1 })
                );
            } else {
                assert_eq!(photo["HighResStillImageDimensions"].as_array().unwrap().len(), 1);
            }
            let presets = ms["AVCaptureSessionPresets"].as_dictionary().unwrap();
            assert_eq!(presets["AVCaptureSessionPresetPhoto"].as_dictionary().unwrap()["DeviceFormat"], s("4000x3000"));
            assert_eq!(
                presets["AVCaptureSessionPresetPhoto2592x1936"].as_dictionary().unwrap()["DeviceFormat"],
                s("4000x3000")
            );
            assert!(!formats.contains_key("5712x4284"));
            assert_eq!(photo["CaptureStreamFormat"], s("4000x3000"));
            let fig = ms["FigCaptureStreamFormats"].as_dictionary().unwrap();
            assert!(!fig.contains_key("Photo24"));
            let stream = fig["4000x3000"].as_dictionary().unwrap();
            assert_eq!(stream["SensorWidth"], int(4000));
            assert_eq!(stream["SensorHeight"], int(3000));
            assert!(!stream.contains_key(photo::NATIVE_48_KEY));
            if wide || triple {
                let native = fig[photo::NATIVE_48_ROW].as_dictionary().unwrap();
                assert_eq!(native[photo::NATIVE_48_KEY], photo::native_48_size());
                assert_eq!(native["SensorWidth"], int(8064));
                assert_eq!(native["SensorHeight"], int(6048));
                let av = formats[photo::NATIVE_48_ROW].as_dictionary().unwrap();
                assert_eq!(av["CaptureStreamFormat"], s(photo::NATIVE_48_ROW));
                assert_eq!(av["HighResStillImageDimensions"], PlistValue::Array(vec![photo::native_48_size()]));
            } else {
                assert!(!formats.contains_key(photo::NATIVE_48_ROW));
                if rear {
                    assert_eq!(fig[photo::NATIVE_48_ROW].as_dictionary().unwrap()["iDroidStandbyPhoto48"], b(true));
                } else {
                    assert!(!fig.contains_key(photo::NATIVE_48_ROW));
                }
            }
            if rear {
                assert_eq!(stream[photo::DEFAULT_HIRES_KEY], photo::default_hires_size());
            } else {
                assert!(!stream.contains_key(photo::DEFAULT_HIRES_KEY));
            }
        }
    }

    #[test]
    fn s26_camera_preferences_disable_framing_without_overriding_video_mode() {
        let root = TempDir::new();
        let pref = root.join("private/var/mobile/Library/Preferences/com.apple.camera.plist");
        fs::create_dir_all(pref.parent().unwrap()).unwrap();
        let zoom = "CAMUserPreferencesWantsSmartFramingAutoZoomDefault";
        let rotation = "CAMUserPreferencesWantsSmartFramingAutoRotationDefault";
        write_plist(
            &pref,
            &dict([
                (zoom, b(true)),
                (rotation, b(true)),
                ("CAMFeatureDevelopmentAllowSmartFraming", b(true)),
                ("CAMFeatureDevelopmentUserSelectableAspectRatio", b(true)),
                ("CAMUserPreferenceEnableVideoConfigurationControl", b(true)),
                ("CAMUserPreferenceVideoConfiguration", int(7)),
                ("CAMUserPreferenceAspectRatioCrop", int(1)),
                ("LastSelectedLens", s("Front Camera")),
            ]),
        )
        .unwrap();

        disable_s26_smart_framing(root.path()).unwrap();
        let bytes = fs::read(&pref).unwrap();
        let saved = unmarshal(&bytes).unwrap();
        let prefs = saved.as_dictionary().unwrap();
        for key in [
            zoom,
            rotation,
            "CAMFeatureDevelopmentAllowSmartFraming",
            "CAMFeatureDevelopmentAllowAutoSmartFraming",
            "CAMFeatureDevelopmentAllowSmartFramingUsingDynamicAspectRatio",
            "CAMFeatureDevelopmentUserSelectableAspectRatio",
            "CAMFeatureDevelopmentAllowPortraitAspectRatio",
            "CAMFeatureDevelopmentAspectRatioCropThreeTwoSupported",
        ] {
            assert_eq!(prefs[key], b(false), "expected {key}=false");
        }
        assert_eq!(prefs["CAMUserPreferenceEnableVideoConfigurationControl"], b(true));
        assert_eq!(prefs["CAMUserPreferenceVideoConfiguration"], int(7));
        assert_eq!(prefs["CAMUserPreferenceAspectRatioCrop"], int(0));
        assert_eq!(prefs["LastSelectedLens"], s("Front Camera"));
        disable_s26_smart_framing(root.path()).unwrap();
        assert_eq!(fs::read(&pref).unwrap(), bytes);

        let stale_forced = dict([
            ("CAMUserPreferenceEnableVideoConfigurationControl", b(false)),
            ("CAMUserPreferenceVideoConfiguration", int(13)),
            ("LastSelectedLens", s("Front Camera")),
        ]);
        write_plist(&pref, &stale_forced).unwrap();
        disable_s26_smart_framing(root.path()).unwrap();
        let migrated = unmarshal(&fs::read(&pref).unwrap()).unwrap();
        let migrated = migrated.as_dictionary().unwrap();
        assert!(!migrated.contains_key("CAMUserPreferenceEnableVideoConfigurationControl"));
        assert!(!migrated.contains_key("CAMUserPreferenceVideoConfiguration"));
        assert_eq!(migrated["LastSelectedLens"], s("Front Camera"));
        let migrated_bytes = fs::read(&pref).unwrap();
        disable_s26_smart_framing(root.path()).unwrap();
        assert_eq!(fs::read(&pref).unwrap(), migrated_bytes);
        write_plist(&pref, &PlistValue::Array(vec![])).unwrap();
        let malformed = fs::read(&pref).unwrap();
        assert!(disable_s26_smart_framing(root.path()).is_err());
        assert_eq!(fs::read(&pref).unwrap(), malformed);
    }

    #[test]
    fn test_camera_profile_path_prefers_v68_for_iphone19_4() {
        let dir = TempDir::new();
        let root = dir.path();
        let id = root.join(REGISTRY_DIR);
        fs::create_dir_all(&id).unwrap();
        fs::write(id.join(crate::identity::IDENTITY_FILE), b"machine=iPhone19,4\ntarget_type=v68\n").unwrap();
        for target in ["D27", "V54", "V68"] {
            let path = root.join(CMCAPTURE_REL).join(target);
            fs::create_dir_all(&path).unwrap();
            fs::write(path.join("AVCaptureSession.plist"), b"test").unwrap();
        }
        assert_eq!(camera_profile_path(root), root.join(CMCAPTURE_REL).join("V68/AVCaptureSession.plist"));
        fs::write(id.join(crate::identity::IDENTITY_FILE), b"board=v68ap\n").unwrap();
        assert_eq!(camera_profile_path(root), root.join(CMCAPTURE_REL).join("V68/AVCaptureSession.plist"));
        fs::remove_file(id.join(crate::identity::IDENTITY_FILE)).unwrap();
        assert_eq!(camera_profile_path(root), root.join(CMCAPTURE_REL).join("V54/AVCaptureSession.plist"));
    }

    #[test]
    fn test_camera_profile_path_prefers_v54_for_iphone18_2() {
        let root_dir = TempDir::new();
        let root = root_dir.path();
        let id_dir = root.join(REGISTRY_DIR);
        let v54_plist = root.join("System/Library/PrivateFrameworks/CMCapture.framework/V54/AVCaptureSession.plist");
        fs::create_dir_all(&id_dir).unwrap();
        fs::create_dir_all(v54_plist.parent().unwrap()).unwrap();
        fs::write(id_dir.join(crate::identity::IDENTITY_FILE), b"machine=iPhone18,2\ntarget_type=V54\n").unwrap();
        fs::write(&v54_plist, b"v54").unwrap();
        assert_eq!(camera_profile_path(root), v54_plist);
    }

    #[test]
    fn test_configure_camera_profile_supports_v54_front_ultra_wide() {
        let v54 = marshal_binary(&dict([(
            "AVCaptureDevices",
            PlistValue::Array(vec![
                dict([
                    ("uniqueName", s("Back Camera")),
                    (
                        "MultiStream",
                        dict([(
                            "AVCaptureSessionPresets",
                            dict([("AVCaptureSessionPresetPhoto", dict([])), ("AVCaptureSessionPresetHigh", dict([]))]),
                        )]),
                    ),
                ]),
                dict([
                    ("uniqueName", s("Front Ultra Wide Camera")),
                    ("deviceInfoBase", s("Charleston-v1-Camera.plist")),
                    ("minimumFocusDistance", int(250)),
                    (
                        "MultiStream",
                        dict([("AVCaptureSessionPresets", dict([("AVCaptureSessionPresetHigh", dict([]))]))]),
                    ),
                ]),
            ]),
        )]))
        .unwrap();

        let mut lenses = HashMap::new();
        lenses.insert("Back Camera".into(), CameraLens { width: 1280, height: 720, ..Default::default() });
        lenses.insert(
            "Front Camera".into(),
            CameraLens { width: 1280, height: 720, has_auto_focus: Some(false), ..Default::default() },
        );

        let out = configure_camera_profile(&v54, &lenses, "unknown").unwrap();
        let parsed = unmarshal(&out).unwrap();
        let devices = parsed.as_dictionary().unwrap().get("AVCaptureDevices").and_then(PlistValue::as_array).unwrap();
        assert_eq!(devices.len(), 2);
        let front = devices[1].as_dictionary().unwrap();
        assert_eq!(front.get("uniqueName").and_then(PlistValue::as_string), Some("Front Camera"));
        assert!(!front.contains_key("deviceInfoBase"));
        assert!(!front.contains_key("minimumFocusDistance"));
        assert_eq!(front["manualFocusSupported"], b(false));
        assert_eq!(front.get("mediaType").and_then(PlistValue::as_string), Some("vide"));
        let presets = front
            .get("MultiStream")
            .and_then(PlistValue::as_dictionary)
            .and_then(|m| m.get("AVCaptureSessionPresets"))
            .and_then(PlistValue::as_dictionary)
            .unwrap();
        assert!(presets.contains_key("AVCaptureSessionPresetPhoto"));
        assert!(presets.contains_key("AVCaptureSessionPresetHigh"));
    }

    #[test]
    fn test_camera_profile_path_strips_ap_and_scans_fallback() {
        let root_dir = TempDir::new();
        let root = root_dir.path();
        let id_dir = root.join(REGISTRY_DIR);
        let v54_plist = root.join("System/Library/PrivateFrameworks/CMCapture.framework/V54/AVCaptureSession.plist");
        fs::create_dir_all(&id_dir).unwrap();
        fs::create_dir_all(v54_plist.parent().unwrap()).unwrap();
        fs::write(&v54_plist, b"v54").unwrap();

        // board=V54AP without target_type still strips AP -> V54.
        fs::write(id_dir.join(crate::identity::IDENTITY_FILE), b"machine=iPhone18,2\nboard=V54AP\n").unwrap();
        assert_eq!(camera_profile_path(root), v54_plist);

        // target_type=V54AP strips AP -> V54.
        fs::write(id_dir.join(crate::identity::IDENTITY_FILE), b"target_type=V54AP\n").unwrap();
        assert_eq!(camera_profile_path(root), v54_plist);

        // Missing identity still discovers V54 when D27 is absent.
        fs::remove_file(id_dir.join(crate::identity::IDENTITY_FILE)).unwrap();
        assert_eq!(camera_profile_path(root), v54_plist);

        // Unknown future target (e.g. V99) discovered by directory scan when neither D27 nor V54 exists.
        fs::remove_dir_all(v54_plist.parent().unwrap()).unwrap();
        let v99_plist = root.join("System/Library/PrivateFrameworks/CMCapture.framework/V99/AVCaptureSession.plist");
        fs::create_dir_all(v99_plist.parent().unwrap()).unwrap();
        fs::write(&v99_plist, b"v99").unwrap();
        assert_eq!(camera_profile_path(root), v99_plist);
    }

    #[test]
    fn test_configure_camera_profile_disables_v54_ane_smartstyle_and_normalizes_ports() {
        let v54 = marshal_binary(&dict([
            (
                "AVCaptureDevices",
                PlistValue::Array(vec![
                    dict([
                        ("uniqueName", s("Back Camera")),
                        ("deviceInfoBase", s("BackCamera-DeviceInfoBase.plist")),
                        ("SmartStyleRenderingSupported", b(true)),
                        ("TextureStyleSupported", b(true)),
                        ("sensorRawStillImageOutputEnabled", b(true)),
                        ("DeepFusionSupported", b(true)),
                        (
                            "MultiStream",
                            dict([(
                                "AVCaptureSessionPresets",
                                dict([
                                    ("AVCaptureSessionPresetPhoto", dict([])),
                                    ("AVCaptureSessionPresetHigh", dict([])),
                                ]),
                            )]),
                        ),
                    ]),
                    dict([
                        ("uniqueName", s("Front Ultra Wide Camera")),
                        ("deviceInfoBase", s("FrontUltraWideCamera-DeviceInfoBase.plist")),
                        ("PortType", s("PortTypeFrontSuperWide")),
                        ("deviceType", s("AVCaptureDeviceTypeBuiltInUltraWideCamera")),
                        ("SmartStyleRenderingSupported", b(true)),
                        ("MultiStream", dict([("AVCaptureDeviceFormats", dict([]))])),
                    ]),
                ]),
            ),
            (
                "AVCaptureDeviceCommonSettings",
                dict([
                    ("SmartStyleRenderingVersion", int(1)),
                    ("SmartStyleRenderingSupported", b(true)),
                    ("TextureStyleRenderingVersion", int(1)),
                    ("TextureStyleSupported", b(true)),
                    ("SemanticRenderingVersion", int(3)),
                    ("DeepFusionSupported", b(true)),
                    ("SoftISPSupported", b(true)),
                ]),
            ),
        ]))
        .unwrap();

        let mut lenses = HashMap::new();
        lenses.insert("Back Camera".into(), CameraLens { width: 1280, height: 720, ..Default::default() });
        lenses.insert("Front Camera".into(), CameraLens { width: 1280, height: 720, ..Default::default() });

        let out = configure_camera_profile(&v54, &lenses, "unknown").unwrap();
        let parsed = unmarshal(&out).unwrap();
        let root = parsed.as_dictionary().unwrap();
        let devices = root.get("AVCaptureDevices").and_then(PlistValue::as_array).unwrap();
        assert_eq!(devices.len(), 2);

        let back = devices[0].as_dictionary().unwrap();
        assert!(!back.contains_key("deviceInfoBase"));
        assert_eq!(back.get("iDroidPortType").and_then(PlistValue::as_string), Some("PortTypeBack"));
        assert_eq!(back.get("SmartStyleRenderingSupported").and_then(PlistValue::as_boolean), Some(false));
        assert_eq!(back.get("TextureStyleSupported").and_then(PlistValue::as_boolean), Some(false));
        assert_eq!(back.get("sensorRawStillImageOutputEnabled").and_then(PlistValue::as_boolean), Some(false));
        assert_eq!(back.get("DeepFusionSupported").and_then(PlistValue::as_boolean), Some(false));

        let front = devices[1].as_dictionary().unwrap();
        assert_eq!(front.get("uniqueName").and_then(PlistValue::as_string), Some("Front Camera"));
        assert!(!front.contains_key("deviceInfoBase"));
        assert_eq!(front.get("PortType").and_then(PlistValue::as_string), Some("PortTypeFront"));
        assert_eq!(front.get("iDroidPortType").and_then(PlistValue::as_string), Some("PortTypeFront"));
        assert_eq!(
            front.get("deviceType").and_then(PlistValue::as_string),
            Some("AVCaptureDeviceTypeBuiltInWideAngleCamera")
        );
        assert_eq!(front.get("SmartStyleRenderingSupported").and_then(PlistValue::as_boolean), Some(false));

        let common = root.get("AVCaptureDeviceCommonSettings").and_then(PlistValue::as_dictionary).unwrap();
        assert_eq!(common.get("SmartStyleRenderingVersion").and_then(PlistValue::as_unsigned_integer), Some(0));
        assert_eq!(common.get("SmartStyleRenderingSupported").and_then(PlistValue::as_boolean), Some(false));
        assert_eq!(common.get("TextureStyleRenderingVersion").and_then(PlistValue::as_unsigned_integer), Some(0));
        assert_eq!(common.get("TextureStyleSupported").and_then(PlistValue::as_boolean), Some(false));
        assert_eq!(common.get("SemanticRenderingVersion").and_then(PlistValue::as_unsigned_integer), Some(0));
        assert_eq!(common.get("DeepFusionSupported").and_then(PlistValue::as_boolean), Some(false));
        assert_eq!(common.get("SoftISPSupported").and_then(PlistValue::as_boolean), Some(false));
    }

    #[test]
    fn test_configure_camera_profile_forces_common_prewarm_off_and_recursive_disable() {
        // Source plist omits AVCaptureDeviceCommonSettings and nests prewarm/StyleEngine/Demosaic keys inside dicts.
        let src = marshal_binary(&dict([(
            "AVCaptureDevices",
            PlistValue::Array(vec![dict([
                ("uniqueName", s("Back Camera")),
                ("ShaderPrecompilationEnabled", b(true)),
                ("PhotographicStylesSupported", b(true)),
                (
                    "NestedCaptureSettings",
                    dict([
                        ("DemosaicSupported", b(true)),
                        ("DeferredPhotoProcessingSupported", b(true)),
                        ("PrewarmingEnabled", b(true)),
                        ("SmartStyleRenderingVersion", int(2)),
                    ]),
                ),
                ("MultiStream", dict([("AVCaptureSessionPresets", dict([("AVCaptureSessionPresetPhoto", dict([]))]))])),
            ])]),
        )]))
        .unwrap();

        let mut lenses = HashMap::new();
        lenses.insert("Back Camera".into(), CameraLens { width: 1280, height: 720, ..Default::default() });

        let out = configure_camera_profile(&src, &lenses, "unknown").unwrap();
        let parsed = unmarshal(&out).unwrap();
        let root = parsed.as_dictionary().unwrap();
        let devices = root.get("AVCaptureDevices").and_then(PlistValue::as_array).unwrap();
        let back = devices[0].as_dictionary().unwrap();
        assert_eq!(back.get("ShaderPrecompilationEnabled").and_then(PlistValue::as_boolean), Some(false));
        assert_eq!(back.get("PhotographicStylesSupported").and_then(PlistValue::as_boolean), Some(false));
        assert_eq!(back.get("CenterStageSupported").and_then(PlistValue::as_boolean), Some(false));
        assert_eq!(back.get("CinematicFramingSupported").and_then(PlistValue::as_boolean), Some(false));
        let nested = back.get("NestedCaptureSettings").and_then(PlistValue::as_dictionary).unwrap();
        assert_eq!(nested.get("DemosaicSupported").and_then(PlistValue::as_boolean), Some(false));
        assert_eq!(nested.get("DeferredPhotoProcessingSupported").and_then(PlistValue::as_boolean), Some(false));
        assert_eq!(nested.get("PrewarmingEnabled").and_then(PlistValue::as_boolean), Some(false));
        assert_eq!(nested.get("SmartStyleRenderingVersion").and_then(PlistValue::as_unsigned_integer), Some(0));

        // AVCaptureDeviceCommonSettings must be created and populated with forced prewarm/video/pool clamps.
        let common = root.get("AVCaptureDeviceCommonSettings").and_then(PlistValue::as_dictionary).unwrap();
        assert_eq!(common.get("HDR10BitVideoSupported").and_then(PlistValue::as_boolean), Some(false));
        assert_eq!(common.get("DolbyVisionSupported").and_then(PlistValue::as_boolean), Some(false));
        assert_eq!(common.get("AppleLogSupported").and_then(PlistValue::as_boolean), Some(false));
        assert_eq!(common.get("StereoVideoCaptureSupported").and_then(PlistValue::as_boolean), Some(false));
        assert_eq!(common.get("CenterStageSupported").and_then(PlistValue::as_boolean), Some(false));
        assert_eq!(common.get("CinematicFramingSupported").and_then(PlistValue::as_boolean), Some(false));
        assert_eq!(common.get("ProResSupported").and_then(PlistValue::as_boolean), Some(false));
        let pools = common.get("initialMemoryPoolSizeDistributionsMB").and_then(PlistValue::as_dictionary).unwrap();
        assert_eq!(pools.get("Default").and_then(PlistValue::as_unsigned_integer), Some(8));
        assert_eq!(pools.get("RealTime").and_then(PlistValue::as_unsigned_integer), Some(24));
        assert_eq!(pools.get("WriteCombine").and_then(PlistValue::as_unsigned_integer), Some(4));
        for &k in FORCED_COMMON_DISABLED_BOOLS {
            assert_eq!(common.get(k).and_then(PlistValue::as_boolean), Some(false), "expected {k}=false");
        }
        for &k in FORCED_COMMON_ZEROED_VERSIONS {
            assert_eq!(common.get(k).and_then(PlistValue::as_unsigned_integer), Some(0), "expected {k}=0");
        }
    }

    #[test]
    fn test_configure_camera_profile_multi_lens_ultrawide_and_telephoto() {
        let mk_dev = |name: &str| {
            dict([
                ("uniqueName", s(name)),
                ("MultiStream", dict([("AVCaptureSessionPresets", dict([("AVCaptureSessionPresetPhoto", dict([]))]))])),
            ])
        };
        let src = marshal_binary(&dict([(
            "AVCaptureDevices",
            PlistValue::Array(vec![
                mk_dev("Back Camera"),
                mk_dev("Front Camera"),
                mk_dev("Back Ultra Wide Camera"),
                mk_dev("Back Telephoto Camera"),
            ]),
        )]))
        .unwrap();

        let mut lenses = HashMap::new();
        for name in ["Back Camera", "Front Camera", "Back Ultra Wide Camera", "Back Telephoto Camera"] {
            lenses.insert(name.into(), CameraLens { width: 1280, height: 720, ..Default::default() });
        }

        let out = configure_camera_profile(&src, &lenses, "unknown").unwrap();
        let parsed = unmarshal(&out).unwrap();
        let devices = parsed.as_dictionary().unwrap().get("AVCaptureDevices").and_then(PlistValue::as_array).unwrap();
        assert_eq!(devices.len(), 4);
        let expected = [
            ("Back Camera", "PortTypeBack", 1u64),
            ("Front Camera", "PortTypeFront", 2u64),
            ("Back Ultra Wide Camera", "PortTypeBackSuperWide", 3u64),
            ("Back Telephoto Camera", "PortTypeBackTelephoto", 4u64),
        ];
        for (idx, (name, port, role)) in expected.into_iter().enumerate() {
            let d = devices[idx].as_dictionary().unwrap();
            assert_eq!(d.get("uniqueName").and_then(PlistValue::as_string), Some(name));
            assert_eq!(d.get("iDroidPortType").and_then(PlistValue::as_string), Some(port));
            assert_eq!(d.get("iDroidCameraRole").and_then(PlistValue::as_unsigned_integer), Some(role));
        }
    }

    #[test]
    fn s26_normal_movie_inventory_publishes_only_ordinary_fig_streams() {
        let source = stock_devices(&["Back Camera"]);
        let lens = CameraLens {
            width: 4000,
            height: 3000,
            video_modes: VIDEO_TARGETS
                .iter()
                .map(|&(width, height)| VideoMode { width, height, min_frame_duration_ns: 8_333_334 })
                .collect(),
            fps_ranges: VIDEO_RATES.iter().map(|&fps| FpsRange { min: fps, max: fps }).collect(),
            ..Default::default()
        };
        let mut lenses = HashMap::new();
        lenses.insert("Back Camera".to_owned(), lens);
        let output = configure_camera_profile(&source, &lenses, "SM-S948B").unwrap();
        let profile = unmarshal(&output).unwrap();
        let device = self::devices(&profile)[0].as_dictionary().unwrap();
        let multistream = stream_dict(device);
        let device_formats = multistream["AVCaptureDeviceFormats"].as_dictionary().unwrap();
        let fig_formats = multistream["FigCaptureStreamFormats"].as_dictionary().unwrap();

        for &(width, height) in VIDEO_TARGETS {
            for &fps in S26_VIDEO_RATES {
                let name = video_format_name(width, height, fps);
                let format = device_formats[&name].as_dictionary().unwrap();
                assert_eq!(format["Width"], int(width), "{name}");
                assert_eq!(format["Height"], int(height), "{name}");
                assert_eq!(format["MaxFrameRateOverride"], int(fps as i64), "{name}");
                assert_eq!(format["CaptureStreamFormat"], s(&name), "{name}");
                assert!(!format.contains_key("HighResStillImageDimensions"), "{name}");
                let stream = fig_formats[&name].as_dictionary().unwrap();
                assert_eq!(stream["SensorWidth"], int(width), "{name}");
                assert_eq!(stream["SensorHeight"], int(height), "{name}");
                assert_eq!(stream["MaxFrameRate"], int(fps as i64), "{name}");
            }
        }

        let photo = device_formats["4000x3000"].as_dictionary().unwrap();
        assert_eq!(photo["CaptureStreamFormat"], s("4000x3000"));
        assert_eq!(
            photo["HighResStillImageDimensions"],
            PlistValue::Array(vec![dict([("Width", int(4000)), ("Height", int(3000))])])
        );
        // A different model can have the same exact rate inventory without
        // using the dedicated, still-less transport.
        let other = unmarshal(&configure_camera_profile(&source, &lenses, "other").unwrap()).unwrap();
        let shared = &self::devices(&other)[0].as_dictionary().unwrap()["MultiStream"].as_dictionary().unwrap()
            ["AVCaptureDeviceFormats"]
            .as_dictionary()
            .unwrap()["1080p30"];
        assert!(shared.as_dictionary().unwrap().contains_key("HighResStillImageDimensions"));
        let photo_stream = fig_formats["4000x3000"].as_dictionary().unwrap();
        assert_eq!(photo_stream["SensorWidth"], int(4000));
        assert_eq!(photo_stream["SensorHeight"], int(3000));
    }

    #[test]
    fn absent_ultrawide_calibration_is_nominal_not_evidence_of_an_extra_lens() {
        let lenses = HashMap::from([("Back Camera".to_string(), CameraLens::default())]);
        for (s26, expected) in [(true, 0.6), (false, 0.5)] {
            let fallback = lens_zoom(3, None, &lenses, s26);
            assert_eq!((fallback.optical, fallback.client_base(), fallback.source), (expected, expected, "nominal"));
            assert_eq!(fallback.display, s26.then_some(expected));
            let roles = video_roles(&["Back Camera"], &lenses, s26).into_dictionary().unwrap();
            assert_eq!(roles.len(), 1);
            assert!(roles.contains_key("1"));
        }
    }

    #[test]
    fn five_only_keeps_native_optics_and_inverted_shared_zooms_do_not_swap_lenses() {
        let lens = |mm| CameraLens { equiv35_mm: Some(mm), route_equiv35_mm: Some(mm), ..Default::default() };
        let mut tele = lens(108.0);
        tele.telephoto = TelephotoRoute::FiveOnly;
        let mut lenses = HashMap::from([("Back Camera".into(), lens(20.0)), ("Back Telephoto Camera".into(), tele)]);
        normalize_s26_ultra_stills(&mut lenses);
        assert_eq!(lenses["Back Telephoto Camera"].equiv35_mm, Some(115.0)); // EXIF, not the 3x calibration
        let tele_row = video_roles(&["Back Telephoto Camera"], &lenses, true).into_dictionary().unwrap();
        assert_eq!(tele_row.len(), 1);
        let row = tele_row["5"].as_dictionary().unwrap();
        assert_eq!(row["zoomFactor"].as_real(), Some(108.0 / 20.0));
        assert_eq!(row["displayZoomFactor"].as_real(), Some(5.0));
        assert_eq!(row["zoomSource"], s("equiv35"));
        let mut tele = lens(120.0);
        tele.has_auto_focus = Some(true);
        tele.telephoto =
            TelephotoRoute::Shared { five: Box::new(CameraLens { has_auto_focus: Some(false), ..lens(110.0) }) };
        assert!(!control_support([&tele], true).auto);
        lenses.insert("Back Telephoto Camera".into(), tele);
        let table = video_roles(&["Back Telephoto Camera"], &lenses, true).into_dictionary().unwrap();
        for (role, zoom) in [("4", 3.0), ("5", 5.0)] {
            let row = table[role].as_dictionary().unwrap();
            assert_eq!(row["zoomSource"], s("nominal"));
            assert_eq!(row["zoomFactor"].as_real(), Some(zoom));
        }
    }

    #[test]
    fn generic_and_explicit_presets_use_whole_rate_tokens() {
        let modes: Vec<_> =
            VIDEO_TARGETS.iter().flat_map(|&(w, h)| VIDEO_RATES.iter().map(move |&f| (w, h, f))).collect();
        for (name, expected) in [
            ("AVCaptureSessionPreset3840x2160", Some((3840, 2160, 30))),
            ("AVCaptureSessionPreset2160p24", Some((3840, 2160, 24))),
            ("AVCaptureSessionPreset4K120fps", Some((3840, 2160, 120))),
            ("AVCaptureSessionPreset1080p60", Some((1920, 1080, 60))),
            ("AVCaptureSessionPresetHigh120", Some((1920, 1080, 120))),
            ("AVCaptureSessionPresetHigh", Some((1920, 1080, 30))),
            ("AVCaptureSessionPreset2160p240", None),
            ("AVCaptureSessionPreset2160p60HDR", None),
            ("AVCaptureSessionPreset8K30", None),
            ("AVCaptureSessionPreset4K30To60", None),
        ] {
            assert_eq!(preset_format(name, &modes), expected, "{name}");
        }
        assert_eq!(preset_format("High", &[(3840, 2160, 120), (1280, 720, 30)]), Some((1280, 720, 30)));
        assert_eq!(preset_format("High", &[(3840, 2160, 30), (1280, 720, 30)]), Some((1280, 720, 30)));
        assert_eq!(preset_format("AVCaptureSessionPreset2160p60", &[(3840, 2160, 30)]), None);
    }

    #[test]
    fn hal_uhd60_v2_can_override_duration_without_inventing_native_size_or_ae_range() {
        let mut timestamps = vec![1_000_000_000];
        for i in 0..119 {
            let gap = if [0, 20, 40, 80].contains(&i) { 33_320_000 } else { 16_666_667 };
            timestamps.push(timestamps[i] + gap);
        }
        let mut lens = CameraLens {
            video_modes: vec![VideoMode { width: 3840, height: 2160, min_frame_duration_ns: 33_333_333 }],
            fps_ranges: vec![FpsRange { min: 60, max: 60 }],
            measured_video_modes: vec![MeasuredVideoMode {
                width: 3840,
                height: 2160,
                fps: 60,
                fixed_request: true,
                cadence_policy: MeasuredCadencePolicy::HalUhd60V2,
                frame_timestamps_ns: timestamps,
                missed_frames: 0,
            }],
            ..Default::default()
        };
        assert_eq!(supported_video_modes(&lens, true), [(3840, 2160, 60)]);
        lens.fps_ranges[0].min = 30;
        assert!(supported_video_modes(&lens, true).is_empty());
        lens.fps_ranges[0].min = 60;
        lens.video_modes[0].width = 3648;
        assert!(supported_video_modes(&lens, true).is_empty());
        // The versioned policy is model-agnostic but always exact HAL evidence.
        assert!(supported_video_modes(&lens, false).is_empty());
        lens.video_modes[0].width = 3840;
        lens.measured_video_modes[0].cadence_policy = MeasuredCadencePolicy::Strict;
        assert!(supported_video_modes(&lens, true).is_empty());
    }

    #[test]
    fn measured_cadence_cannot_create_an_exact_ae_range_or_a_normal_120_session() {
        let mut lens = CameraLens {
            video_modes: vec![VideoMode { width: 1920, height: 1080, min_frame_duration_ns: 33_333_334 }],
            fps_ranges: vec![FpsRange { min: 30, max: 120 }],
            measured_video_modes: [60, 120]
                .iter()
                .map(|&fps| MeasuredVideoMode {
                    width: 1920,
                    height: 1080,
                    fps,
                    fixed_request: true,
                    cadence_policy: MeasuredCadencePolicy::Strict,
                    frame_timestamps_ns: (1..=60).map(|i| i * 1_000_000_000u64.div_ceil(u64::from(fps))).collect(),
                    missed_frames: 0,
                })
                .collect(),
            ..Default::default()
        };
        assert!(lens.measured_video_modes.iter().all(MeasuredVideoMode::is_credible));
        assert!(supported_video_modes(&lens, true).is_empty(), "variable range is not fixed-rate evidence");
        lens.fps_ranges = [60, 120].iter().map(|&fps| FpsRange { min: fps, max: fps }).collect();
        assert_eq!(
            supported_video_modes(&lens, true),
            [(1920, 1080, 60)],
            "measured 60 overrides duration, 120 cannot"
        );
        lens.video_modes[0].min_frame_duration_ns = 8_333_334;
        assert_eq!(supported_video_modes(&lens, true), [(1920, 1080, 60)]);
        assert!(supported_video_modes(&lens, false).contains(&(1920, 1080, 120)));
        lens.video_modes[0].min_frame_duration_ns = 33_333_334;
        lens.measured_video_modes[0].fixed_request = false;
        assert!(
            supported_video_modes(&lens, true).is_empty(),
            "legacy automatic probe cannot establish a fixed session"
        );
        let mut faster = lens.measured_video_modes[1].clone();
        faster.fps = 60; // actually delivering twice the requested rate
        assert!(!faster.is_credible());
        lens.measured_video_modes[1].frame_timestamps_ns[0] = 0;
        assert!(!lens.measured_video_modes[1].is_credible());
        lens.video_modes.clear();
        assert!(supported_video_modes(&lens, true).is_empty());
    }

    #[test]
    fn disjoint_shared_port_is_not_wide_fallback_and_each_role_keeps_its_own_evidence() {
        let lens = |w, h, fps, equiv| CameraLens {
            width: 4000,
            height: 3000,
            native_still: Some((4000, 3000)),
            equiv35_mm: Some(equiv),
            route_equiv35_mm: Some(equiv),
            video_modes: vec![VideoMode { width: w, height: h, min_frame_duration_ns: 8_333_334 }],
            fps_ranges: vec![FpsRange { min: fps, max: fps }],
            ..Default::default()
        };
        let mut tele = lens(1920, 1080, 60, 60.0);
        tele.telephoto = TelephotoRoute::Shared { five: Box::new(lens(3840, 2160, 120, 110.0)) };
        let mut front =
            CameraLens { width: 2000, height: 1500, native_still: Some((2000, 1500)), ..Default::default() };
        front.fps_ranges.push(FpsRange { min: 15, max: 30 });
        let mut lenses = HashMap::from([
            ("Back Camera".into(), lens(3840, 2160, 30, 20.0)),
            ("Back Telephoto Camera".into(), tele),
            (
                "Back Ultra Wide Camera".into(),
                CameraLens {
                    width: 2000,
                    height: 1500,
                    native_still: Some((2000, 1500)),
                    equiv35_mm: Some(12.0),
                    route_equiv35_mm: Some(12.0),
                    ..Default::default()
                },
            ),
            ("Front Camera".into(), front),
        ]);
        let names =
            ["Back Camera", "Front Camera", "Back Ultra Wide Camera", "Back Telephoto Camera", "Back Triple Camera"];
        let src = stock_devices(&names);
        normalize_s26_ultra_stills(&mut lenses);
        let out = configure_camera_profile(&src, &lenses, "SM-S948B").unwrap();
        assert_eq!(configure_camera_profile(&out, &lenses, "SM-S948B").unwrap(), out);
        let profile = unmarshal(&out).unwrap();
        let device = |name| named_device(&profile, name);
        let triple = device("Back Triple Camera");
        let roles = triple["iDroidVideoModesByRole"].as_dictionary().unwrap();
        assert_eq!(roles.len(), 4);
        let row = |role: &str| roles[role].as_dictionary().unwrap();
        for (role, formats, zoom, state, source) in [
            ("1", vec!["2160p30"], 1.0, "enumerated", "reference"),
            ("3", vec![], 0.6, "unknown", "equiv35"),
            ("4", vec!["1080p60"], 3.0, "enumerated", "equiv35"),
            ("5", vec![], 5.5, "enumerated", "equiv35"),
        ] {
            assert_eq!(row(role)["formats"], PlistValue::Array(formats.into_iter().map(s).collect()));
            assert_eq!(row(role)["zoomFactor"].as_real(), Some(zoom));
            assert_eq!(row(role)["zoomSource"], s(source));
            assert_eq!(row(role)["inventoryState"], s(state));
        }
        assert_eq!(row("3")["nativeStillWidth"], int(2000)); // not the normalized 4000.
        for name in ["Back Triple Camera", "Back Telephoto Camera", "Front Camera", "Back Ultra Wide Camera"] {
            let ms = device(name)["MultiStream"].as_dictionary().unwrap();
            let presets = ms["AVCaptureSessionPresets"].as_dictionary().unwrap();
            let formats = ms["AVCaptureDeviceFormats"].as_dictionary().unwrap();
            assert!(presets.contains_key("AVCaptureSessionPresetPhoto"));
            assert!(!presets.contains_key("AVCaptureSessionPresetHigh"));
            for &(w, h) in VIDEO_TARGETS {
                for &rate in VIDEO_RATES {
                    assert!(!formats.contains_key(&video_format_name(w, h, rate)), "{name}");
                }
            }
        }
        let frows = device("Front Camera")["iDroidVideoModesByRole"].as_dictionary().unwrap();
        assert_eq!(frows.len(), 1);
        assert_eq!(frows["2"].as_dictionary().unwrap()["inventoryState"], s("partial"));
        let native_zooms = triple["synchronizedStreamsClientBaseZoomFactorsByPortType"].as_dictionary().unwrap();
        assert_eq!(native_zooms["PortTypeBack"].as_real(), Some(1.0 / 0.6));
        assert_eq!(native_zooms["PortTypeBackTelephoto"].as_real(), Some(3.0 / 0.6));
    }

    #[test]
    fn s26_physical_ultra_disclaims_stock_device_rectification_without_rewriting_other_roles_or_formats() {
        // On 24C69 the stock physical ultra-wide retains this *device* Boolean even
        // when the generated 1080p30 format already says GDC is unsupported.
        let key = "geometricDistortionCorrection";
        let ultra = "Back Ultra Wide Camera";
        let names = ["Back Camera", ultra, "Back Telephoto Camera", "Front Camera", "Back Dual Wide Camera"];
        let lens = CameraLens {
            width: 4000,
            height: 3000,
            video_modes: vec![VideoMode { width: 1920, height: 1080, min_frame_duration_ns: 33_333_333 }],
            fps_ranges: vec![FpsRange { min: 30, max: 30 }],
            ..Default::default()
        };
        let lenses = names[..4].iter().map(|&name| (name.to_string(), lens.clone())).collect();
        let generate = |model, flag: Option<PlistValue>| {
            let devices = names
                .iter()
                .map(|&name| {
                    let mut device = dict([("uniqueName", s(name))]).into_dictionary().unwrap();
                    // Mark the controls too, to catch an accidental global/recursive rewrite.
                    if let Some(value) = if name == ultra { flag.clone() } else { Some(b(true)) } {
                        device.insert(key.into(), value);
                    }
                    PlistValue::Dictionary(device)
                })
                .collect();
            let source = marshal_binary(&dict([("AVCaptureDevices", PlistValue::Array(devices))])).unwrap();
            configure_camera_profile(&source, &lenses, model).unwrap()
        };
        for model in ["SM-S948B", "SM-S928B"] {
            for input in [Some(b(true)), Some(b(false)), None, Some(s("unknown"))] {
                let output = generate(model, input.clone());
                let profile = unmarshal(&output).unwrap();
                let devices = self::devices(&profile);
                assert_eq!(devices.len(), names.len());
                for device in devices.iter().map(|row| row.as_dictionary().unwrap()) {
                    let name = device["uniqueName"].as_string().unwrap();
                    let expected = if name != ultra {
                        Some(b(true))
                    } else if model == "SM-S948B" && input == Some(b(true)) {
                        Some(b(false))
                    } else {
                        input.clone()
                    };
                    assert_eq!(device.get(key), expected.as_ref(), "{model} {name} {input:?}");
                }
                assert_eq!(configure_camera_profile(&output, &lenses, model).unwrap(), output);
            }
        }
        // Both inputs must generate byte-identical S26U profiles, including all
        // Photo/video presets, physical routes, zoom factors and transport settings.
        assert_eq!(generate("SM-S948B", Some(b(true))), generate("SM-S948B", Some(b(false))));
    }

    #[test]
    fn s26_rear_named_video_formats_explicitly_disclaim_apple_geometric_distortion_correction() {
        let names = [
            "Back Camera",
            "Back Ultra Wide Camera",
            "Back Telephoto Camera",
            "Front Camera",
            "Back Dual Camera",
            "Back Dual Wide Camera",
            "Back Triple Camera",
        ];
        let gdc = "GeometricDistortionCorrectionSupported";
        let source = marshal_binary(&dict([(
            "AVCaptureDevices",
            PlistValue::Array(
                names
                    .iter()
                    .enumerate()
                    .map(|(i, &name)| {
                        let mut device = dict([("uniqueName", s(name))]).into_dictionary().unwrap();
                        // Existing stock profiles can have an enabled device-level key or omit it.
                        if i % 2 == 0 {
                            device.insert(gdc.into(), b(true));
                        }
                        PlistValue::Dictionary(device)
                    })
                    .collect(),
            ),
        )]))
        .unwrap();
        let video = |four_k: bool| CameraLens {
            width: 4000,
            height: 3000,
            video_modes: VIDEO_TARGETS
                .iter()
                .filter(|&&(width, _)| four_k || width != 3840)
                .map(|&(width, height)| VideoMode { width, height, min_frame_duration_ns: 16_666_667 })
                .collect(),
            fps_ranges: [24, 30, 60].into_iter().map(|fps| FpsRange { min: fps, max: fps }).collect(),
            ..Default::default()
        };
        let mut tele = video(false);
        tele.telephoto = TelephotoRoute::Shared { five: Box::new(video(false)) };
        let lenses = HashMap::from([
            ("Back Camera".to_owned(), video(true)),
            ("Back Ultra Wide Camera".to_owned(), video(true)),
            ("Back Telephoto Camera".to_owned(), tele),
            ("Front Camera".to_owned(), video(true)),
        ]);

        for model in ["SM-S948B", "SM-S928B"] {
            let output = configure_camera_profile(&source, &lenses, model).unwrap();
            let profile = unmarshal(&output).unwrap();
            for name in names {
                let device = named_device(&profile, name);
                let multi = stream_dict(device);
                let formats = multi["AVCaptureDeviceFormats"].as_dictionary().unwrap();
                let fig = multi["FigCaptureStreamFormats"].as_dictionary().unwrap();
                let deny = model == "SM-S948B" && name.starts_with("Back ");
                for &rate in &[24, 30, 60] {
                    for resolution in ["720p", "1080p"] {
                        let mode = format!("{resolution}{rate}");
                        let format = formats[&mode].as_dictionary().unwrap();
                        assert_eq!(
                            format.get(gdc).and_then(PlistValue::as_boolean),
                            deny.then_some(false),
                            "{model} {name} {mode}"
                        );
                        assert_eq!(format["CaptureStreamFormat"], s(&mode));
                        assert_eq!(fig[&mode].as_dictionary().unwrap()["MaxFrameRate"], int(rate));
                    }
                }
                // The unsupported 120 Hz and non-common 4K modes stay absent.
                assert!(!formats.contains_key("1080p120"));
                if name == "Back Telephoto Camera" || name == "Back Dual Camera" || name == "Back Triple Camera" {
                    assert!(!formats.contains_key("2160p30"));
                } else {
                    let format = formats["2160p30"].as_dictionary().unwrap();
                    assert_eq!(format.get(gdc).and_then(PlistValue::as_boolean), deny.then_some(false));
                }
                // Photo/shared sensor format does not acquire the dedicated-video flag.
                let presets = multi["AVCaptureSessionPresets"].as_dictionary().unwrap();
                let photo = presets["AVCaptureSessionPresetPhoto"].as_dictionary().unwrap()["DeviceFormat"]
                    .as_string()
                    .unwrap();
                let photo_format = formats[photo].as_dictionary().unwrap();
                assert!(!photo_format.contains_key(gdc), "{model} {name} Photo");
                assert!(photo_format.contains_key("HighResStillImageDimensions"));
                assert!(!formats["Common"].as_dictionary().unwrap().contains_key(gdc));
            }
            // Re-preparing the generated profile must not change its bytes.
            assert_eq!(configure_camera_profile(&output, &lenses, model).unwrap(), output);
        }
    }

    #[test]
    fn virtual_camera_uses_only_common_shared_telephoto_video_modes() {
        let mk_dev = |name: &str| {
            dict([
                ("uniqueName", s(name)),
                (
                    "MultiStream",
                    dict([(
                        "AVCaptureSessionPresets",
                        dict([("AVCaptureSessionPresetPhoto", dict([])), ("AVCaptureSessionPresetHigh", dict([]))]),
                    )]),
                ),
            ])
        };
        let source = marshal_binary(&dict([(
            "AVCaptureDevices",
            PlistValue::Array(vec![mk_dev("Back Camera"), mk_dev("Back Telephoto Camera"), mk_dev("Back Dual Camera")]),
        )]))
        .unwrap();
        let full_video = || CameraLens {
            width: 4000,
            height: 3000,
            video_modes: VIDEO_TARGETS
                .iter()
                .map(|&(width, height)| VideoMode { width, height, min_frame_duration_ns: 16_666_667 })
                .collect(),
            fps_ranges: VIDEO_RATES.iter().map(|&fps| FpsRange { min: fps, max: fps }).collect(),
            ..Default::default()
        };
        let mut tele = full_video();
        tele.telephoto = TelephotoRoute::Shared {
            five: Box::new(CameraLens {
                width: 4000,
                height: 3000,
                video_modes: vec![VideoMode { width: 1280, height: 720, min_frame_duration_ns: 33_333_334 }],
                fps_ranges: vec![FpsRange { min: 24, max: 24 }, FpsRange { min: 30, max: 30 }],
                ..Default::default()
            }),
        };
        let mut lenses = HashMap::new();
        lenses.insert("Back Camera".to_owned(), full_video());
        lenses.insert("Back Telephoto Camera".to_owned(), tele);
        let output = configure_camera_profile(&source, &lenses, "SM-S948B").unwrap();
        let profile = unmarshal(&output).unwrap();
        let devices = profile.as_dictionary().unwrap()["AVCaptureDevices"].as_array().unwrap();
        let wide_device = devices
            .iter()
            .filter_map(PlistValue::as_dictionary)
            .find(|device| device["uniqueName"].as_string() == Some("Back Camera"))
            .unwrap();
        let tele_device = devices
            .iter()
            .filter_map(PlistValue::as_dictionary)
            .find(|device| device["uniqueName"].as_string() == Some("Back Telephoto Camera"))
            .unwrap();
        let dual = devices
            .iter()
            .filter_map(PlistValue::as_dictionary)
            .find(|device| device["uniqueName"].as_string() == Some("Back Dual Camera"))
            .unwrap();
        let wide = wide_device["MultiStream"].as_dictionary().unwrap();
        let tele = tele_device["MultiStream"].as_dictionary().unwrap();
        let dual_multistream = dual["MultiStream"].as_dictionary().unwrap();

        let common = "720p30";
        for multistream in [wide, tele, dual_multistream] {
            let formats = multistream["AVCaptureDeviceFormats"].as_dictionary().unwrap();
            let fig = multistream["FigCaptureStreamFormats"].as_dictionary().unwrap();
            for (name, rate) in [("720p24", 24), (common, 30)] {
                let video = formats[name].as_dictionary().unwrap();
                assert_eq!(video["CaptureStreamFormat"], s(name));
                assert_eq!(video["MinFrameRate"], int(rate));
                let stream = fig[name].as_dictionary().unwrap();
                assert_eq!(stream["SensorWidth"], int(1280));
                assert_eq!(stream["SensorHeight"], int(720));
                assert_eq!(stream["MaxFrameRate"], int(rate));
            }
        }
        let wide_formats = wide["AVCaptureDeviceFormats"].as_dictionary().unwrap();
        assert!(wide_formats.contains_key("1080p30"));
        assert!(wide_formats.contains_key("2160p60"));
        for (multistream, name) in [(tele, "telephoto"), (dual_multistream, "dual")] {
            let formats = multistream["AVCaptureDeviceFormats"].as_dictionary().unwrap();
            assert!(!formats.contains_key("1080p30"), "{name} must not claim a non-common rate/size");
            assert!(!formats.contains_key("2160p60"), "{name} must not claim 4K absent on the 5x route");
        }
        let tele_formats = tele["AVCaptureDeviceFormats"].as_dictionary().unwrap();
        assert_eq!(tele_formats.len(), 4); // Common, photo and the two shared normal 720p rates.
        let dual_presets = dual_multistream["AVCaptureSessionPresets"].as_dictionary().unwrap();
        assert_eq!(dual_presets["AVCaptureSessionPresetHigh"].as_dictionary().unwrap()["DeviceFormat"], s(common));
    }

    #[test]
    fn s26_uhd_standby_modes_are_wide_backed_shapes_never_false_physical_formats() {
        let names = [
            "Back Camera",
            "Back Ultra Wide Camera",
            "Back Telephoto Camera",
            "Front Camera",
            "Back Dual Camera",
            "Back Dual Wide Camera",
            "Back Triple Camera",
        ];
        let source = stock_devices(&names);
        let lens = |uhd: bool| {
            let mut video_modes = vec![VideoMode { width: 1920, height: 1080, min_frame_duration_ns: 16_666_666 }];
            if uhd {
                video_modes.push(VideoMode { width: 3840, height: 2160, min_frame_duration_ns: 33_333_333 });
            }
            CameraLens {
                width: 4000,
                height: 3000,
                video_modes,
                fps_ranges: [24, 30, 60].into_iter().map(|fps| FpsRange { min: fps, max: fps }).collect(),
                ..Default::default()
            }
        };
        let mut tele = lens(false);
        tele.telephoto = TelephotoRoute::Shared { five: Box::new(lens(true)) };
        let mut lenses = HashMap::from([
            ("Back Camera".to_owned(), lens(true)),
            ("Back Ultra Wide Camera".to_owned(), lens(true)),
            ("Back Telephoto Camera".to_owned(), tele),
            ("Front Camera".to_owned(), lens(true)),
        ]);
        let generate = |source: &[u8], lenses: &HashMap<String, CameraLens>, model, standby| {
            configure_camera_profile_with_standby_video(source, lenses, model, CameraMicrophone::Disabled, standby)
                .unwrap()
        };
        let private = |lenses: &HashMap<String, CameraLens>, model, standby, mask| {
            configure_camera_profile_with_private_video(
                &source,
                lenses,
                model,
                CameraMicrophone::Disabled,
                standby,
                mask,
            )
            .unwrap()
        };
        let has_mode = |profile: &PlistValue, name: &str, table: &str, mode: &str| {
            stream_dict(named_device(profile, name))[table].as_dictionary().unwrap().contains_key(mode)
        };
        let legacy_bytes = generate(&source, &lenses, "SM-S948B", false);
        let legacy = unmarshal(&legacy_bytes).unwrap();
        let out = generate(&source, &lenses, "SM-S948B", true);
        assert_eq!(generate(&out, &lenses, "SM-S948B", true), out);
        let profile = unmarshal(&out).unwrap();
        for physical in &names[..4] {
            let current = named_device(&profile, physical);
            let old = named_device(&legacy, physical);
            let ms = stream_dict(current);
            let old_ms = stream_dict(old);
            assert_eq!(ms["AVCaptureDeviceFormats"], old_ms["AVCaptureDeviceFormats"], "{physical}");
            assert_eq!(ms["AVCaptureSessionPresets"], old_ms["AVCaptureSessionPresets"], "{physical}");
            assert_eq!(current["iDroidVideoModesByRole"], old["iDroidVideoModesByRole"], "{physical}");
            let fmt = ms["FigCaptureStreamFormats"].as_dictionary().unwrap();
            if *physical == "Back Telephoto Camera" {
                assert_eq!(current["iDroidStandbyVideoModes"], PlistValue::Array(vec![s("2160p24"), s("2160p30")]));
                let rows = current["iDroidVideoModesByRole"].as_dictionary().unwrap();
                for (name, rate) in [("2160p24", 24), ("2160p30", 30)] {
                    assert_eq!(fmt[name].as_dictionary().unwrap()["MaxFrameRate"], int(rate));
                    assert!(!ms["AVCaptureDeviceFormats"].as_dictionary().unwrap().contains_key(name));
                    assert!(!rows["4"].as_dictionary().unwrap()["formats"].as_array().unwrap().contains(&s(name)));
                    assert!(rows["5"].as_dictionary().unwrap()["formats"].as_array().unwrap().contains(&s(name)));
                }
            } else {
                assert!(!current.contains_key("iDroidStandbyVideoModes"));
            }
        }
        for group in &names[4..] {
            let d = named_device(&profile, group);
            let before = named_device(&legacy, group);
            let formats = stream_dict(d)["AVCaptureDeviceFormats"].as_dictionary().unwrap();
            let old = stream_dict(before)["AVCaptureDeviceFormats"].as_dictionary().unwrap();
            for name in ["1080p30", "1080p60", "4000x3000"] {
                assert_eq!(formats[name], old[name]);
            }
            assert!(formats.contains_key("2160p30"), "{group}");
            assert!(formats.contains_key("2160p24"));
            assert!(!formats.contains_key("2160p60"));
            assert!(!formats.contains_key("2160p120"));
            assert_eq!(d["iDroidVideoModesByRole"], before["iDroidVideoModesByRole"]);
        }

        // The explicit PRIVATE graph needs matching AV+Fig formats on every
        // constituent. Only role evidence authorizes native physical capture;
        // dormant graph rows must preserve their marker and not leak into other
        // virtual cameras, front, or the Photo contract.
        let private_bytes = private(&lenses, "SM-S948B", true, 0b11_1111);
        let experimental = unmarshal(&private_bytes).unwrap();
        let private_dict = experimental.as_dictionary().unwrap();
        assert_eq!(private_dict[S26U_MOVIE_INVENTORY].as_boolean(), Some(true)); // new shim: stock picker
        assert_eq!(private_dict[S26U_MOVIE_PAL_SUPPORTED].as_boolean(), Some(false)); // old decoder gate
        assert_eq!(private_dict[S26U_MOVIE_30_60_ONLY].as_boolean(), Some(true));
        for key in [S26U_MOVIE_PAL_SUPPORTED, S26U_MOVIE_30_60_ONLY] {
            let mut incomplete = experimental.clone();
            incomplete.as_dictionary_mut().unwrap().remove(key);
            assert!(!s26_movie_profile_current(&marshal_binary(&incomplete).unwrap(), true));
        }
        // A per-device declaration without a root declaration must not certify, even with opt-in.
        let mut orphan = experimental.clone();
        orphan.as_dictionary_mut().unwrap().remove(CAMERA_PRIVATE_VIDEO_KEY);
        for key in [S26U_MOVIE_PAL_SUPPORTED, S26U_MOVIE_30_60_ONLY] {
            orphan.as_dictionary_mut().unwrap().remove(key);
        }
        assert!(!s26_movie_profile_current(&marshal_binary(&orphan).unwrap(), true));
        assert!(s26_movie_profile_current(&private_bytes, true));
        assert!(!s26_movie_profile_current(&private_bytes, false));
        for name in names {
            let before = named_device(&profile, name);
            let after = named_device(&experimental, name);
            let a = stream_dict(after);
            let b = stream_dict(before);
            assert_eq!(after["iDroidVideoModesByRole"], before["iDroidVideoModesByRole"]);
            if PRIVATE_REAR_DEVICES.contains(&name) {
                for &(w, h, fps) in &PRIVATE_VIDEO_TUPLES {
                    let mode = video_format_name(w, h, fps);
                    let native = name == "Back Triple Camera"
                        || b["AVCaptureDeviceFormats"].as_dictionary().unwrap().contains_key(&mode);
                    assert!(movie_graph_row(a, &mode, w, h, fps, native), "{name}: {mode}");
                }
                assert_eq!(private_video_mask(&after[CAMERA_PRIVATE_VIDEO_KEY]), Some(63));
                if name != "Back Triple Camera" {
                    assert_eq!(a["AVCaptureSessionPresets"], b["AVCaptureSessionPresets"]);
                }
                let photo = "AVCaptureSessionPresetPhoto";
                assert_eq!(
                    a["AVCaptureSessionPresets"].as_dictionary().unwrap()[photo],
                    b["AVCaptureSessionPresets"].as_dictionary().unwrap()[photo]
                );
            } else {
                assert_eq!(a["AVCaptureDeviceFormats"], b["AVCaptureDeviceFormats"]);
                assert_eq!(a["AVCaptureSessionPresets"], b["AVCaptureSessionPresets"]);
            }
            if matches!(name, "Back Camera" | "Back Ultra Wide Camera" | "Back Telephoto Camera") {
                assert!(after["iDroidStandbyVideoModes"].as_array().unwrap().contains(&s("2160p60")));
            } else if name != "Back Triple Camera" {
                assert!(!after.contains_key(CAMERA_PRIVATE_VIDEO_KEY));
                assert_eq!(a["FigCaptureStreamFormats"], b["FigCaptureStreamFormats"]);
            }
        }
        assert_eq!(generate(&private_bytes, &lenses, "SM-S948B", true), out);
        assert!(s26_movie_profile_current(&out, false));
        let only24 = private(&lenses, "SM-S948B", true, 0b11_0000);
        assert!(s26_movie_profile_current(&only24, true));
        let only24 = unmarshal(&only24).unwrap();
        assert_eq!(private_video_mask(&only24.as_dictionary().unwrap()[CAMERA_PRIVATE_VIDEO_KEY]), Some(48));
        let triple = stream_dict(named_device(&only24, "Back Triple Camera"));
        for (w, h) in [(1920, 1080), (3840, 2160)] {
            let name = video_format_name(w, h, 24);
            assert!(movie_graph_row(triple, &name, w, h, 24, true));
        }
        let formats = triple["AVCaptureDeviceFormats"].as_dictionary().unwrap();
        assert!(!formats.contains_key("1080p25") && !formats.contains_key("1080p120"));
        let mut partial_lenses = lenses.clone();
        partial_lenses
            .get_mut("Back Camera")
            .unwrap()
            .video_modes
            .iter_mut()
            .find(|m| m.width == 1920)
            .unwrap()
            .min_frame_duration_ns = 33_333_333;
        let partial = private(&partial_lenses, "SM-S948B", true, 0b0010);
        assert!(s26_movie_profile_current(&partial, true));
        let partial = unmarshal(&partial).unwrap();
        assert_eq!(private_video_mask(&partial.as_dictionary().unwrap()[CAMERA_PRIVATE_VIDEO_KEY]), Some(2));
        let triple = named_device(&partial, "Back Triple Camera");
        let formats = stream_dict(triple)["AVCaptureDeviceFormats"].as_dictionary().unwrap();
        assert!(formats.contains_key("1080p60"));
        assert!(!formats.contains_key("2160p60"));
        let wide = named_device(&partial, "Back Camera");
        assert!(wide["iDroidStandbyVideoModes"].as_array().unwrap().contains(&s("1080p60")));
        assert!(movie_graph_row(stream_dict(wide), "1080p60", 1920, 1080, 60, false));
        assert!(!wide["iDroidVideoModesByRole"].as_dictionary().unwrap()["1"].as_dictionary().unwrap()["formats"]
            .as_array()
            .unwrap()
            .contains(&s("1080p60")));
        // No constituent may retain merely the previous shape-only contract.
        // Failing one exact AV row, one preset, or the standby marker invalidates
        // the active profile and forces regeneration on the next preparation.
        for key in ["AVCaptureDeviceFormats", "AVCaptureSessionPresets", "iDroidStandbyVideoModes"] {
            let mut stale = experimental.clone();
            let devices =
                stale.as_dictionary_mut().unwrap().get_mut("AVCaptureDevices").unwrap().as_array_mut().unwrap();
            let dev = devices
                .iter_mut()
                .filter_map(PlistValue::as_dictionary_mut)
                .find(|d| d["uniqueName"].as_string() == Some("Back Camera"))
                .unwrap();
            if key == "iDroidStandbyVideoModes" {
                dev.remove(key);
            } else {
                let rows = dev
                    .get_mut("MultiStream")
                    .unwrap()
                    .as_dictionary_mut()
                    .unwrap()
                    .get_mut(key)
                    .unwrap()
                    .as_dictionary_mut()
                    .unwrap();
                if key == "AVCaptureSessionPresets" {
                    // Even an alias must not make a backing-only mode selectable.
                    rows.insert("AVCaptureSessionPresetHigh".into(), dict([("DeviceFormat", s("2160p60"))]));
                } else {
                    rows.remove("2160p60");
                }
            }
            assert!(!s26_movie_profile_current(&marshal_binary(&stale).unwrap(), true), "{key}");
        }
        let unsupported = private(&lenses, "SM-S948B", false, 0b1111);
        assert_eq!(unsupported, legacy_bytes);
        let incomplete = private(&lenses, "SM-S928B", true, 0b1111);
        let incomplete = unmarshal(&incomplete).unwrap();
        assert!(!incomplete.as_dictionary().unwrap().contains_key(CAMERA_PRIVATE_VIDEO_KEY));

        // Only the actual Wide probe can introduce non-common UHD60. A
        // plausible-looking sample that missed even one frame is not evidence.
        let wide = lenses.get_mut("Back Camera").unwrap();
        wide.measured_video_modes.push(MeasuredVideoMode {
            width: 3840,
            height: 2160,
            fps: 60,
            fixed_request: true,
            cadence_policy: MeasuredCadencePolicy::Strict,
            frame_timestamps_ns: (1..=60).map(|f| f * 16_666_666).collect(),
            missed_frames: 0,
        });
        let measured = unmarshal(&generate(&source, &lenses, "SM-S948B", true)).unwrap();
        assert!(has_mode(&measured, "Back Triple Camera", "AVCaptureDeviceFormats", "2160p60"));
        let ultrawide = named_device(&measured, "Back Ultra Wide Camera");
        assert!(ultrawide["iDroidStandbyVideoModes"].as_array().unwrap().contains(&s("2160p60")));
        assert!(!ultrawide["iDroidVideoModesByRole"].as_dictionary().unwrap()["3"].as_dictionary().unwrap()["formats"]
            .as_array()
            .unwrap()
            .contains(&s("2160p60")));
        let mixed = private(&lenses, "SM-S948B", true, 0b1000);
        assert!(s26_movie_profile_current(&mixed, true));
        let mixed = unmarshal(&mixed).unwrap();
        let wide = named_device(&mixed, "Back Camera");
        assert!(movie_graph_row(stream_dict(wide), "2160p60", 3840, 2160, 60, true));
        assert!(wide["iDroidVideoModesByRole"].as_dictionary().unwrap()["1"].as_dictionary().unwrap()["formats"]
            .as_array()
            .unwrap()
            .contains(&s("2160p60")));
        assert!(!wide
            .get("iDroidStandbyVideoModes")
            .and_then(PlistValue::as_array)
            .is_some_and(|modes| modes.contains(&s("2160p60"))));
        let tele = named_device(&mixed, "Back Telephoto Camera");
        assert!(movie_graph_row(stream_dict(tele), "2160p60", 3840, 2160, 60, false));
        assert!(tele["iDroidStandbyVideoModes"].as_array().unwrap().contains(&s("2160p60")));
        lenses.get_mut("Back Camera").unwrap().measured_video_modes[0].missed_frames = 1;
        let failed = unmarshal(&generate(&source, &lenses, "SM-S948B", true)).unwrap();
        assert!(!has_mode(&failed, "Back Triple Camera", "AVCaptureDeviceFormats", "2160p60"));

        // A provider downgrade removes graph-only rows and reverts to the
        // actual intersection, even if the input is an already patched plist.
        let downgraded = unmarshal(&generate(&out, &lenses, "SM-S948B", false)).unwrap();
        assert!(!named_device(&downgraded, "Back Telephoto Camera").contains_key("iDroidStandbyVideoModes"));
        assert!(!has_mode(&downgraded, "Back Telephoto Camera", "FigCaptureStreamFormats", "2160p30"));
        assert!(!has_mode(&downgraded, "Back Triple Camera", "AVCaptureDeviceFormats", "2160p30"));

        lenses.get_mut("Back Camera").unwrap().video_modes.retain(|m| m.width != 3840);
        let tele_only = unmarshal(&generate(&source, &lenses, "SM-S948B", true)).unwrap();
        assert!(!has_mode(&tele_only, "Back Triple Camera", "AVCaptureDeviceFormats", "2160p30"));
        assert_eq!(generate(&source, &lenses, "SM-S928B", true), generate(&source, &lenses, "SM-S928B", false));
    }

    #[test]
    fn s26_named_hd_uhd_modes_are_exact_and_stock_picker_is_preserved() {
        let names = [
            "Back Camera",
            "Back Ultra Wide Camera",
            "Back Telephoto Camera",
            "Front Camera",
            "Back Dual Camera",
            "Back Dual Wide Camera",
            "Back Triple Camera",
        ];
        let source = stock_devices_with(&names, |name| {
            dict([
                ("uniqueName", s(name)),
                (CAMERA_FHD25_ALIAS_KEY, b(true)),
                (
                    "MultiStream",
                    dict([(
                        "AVCaptureSessionPresets",
                        dict([
                            ("AVCaptureSessionPresetPhoto", dict([])),
                            ("AVCaptureSessionPreset1080p24", dict([])),
                            ("AVCaptureSessionPreset4K24", dict([])),
                            ("AVCaptureSessionPreset1080p120", dict([])),
                            ("AVCaptureSessionPreset1080p25", dict([])),
                            ("AVCaptureSessionPreset1080p100", dict([])),
                            ("AVCaptureSessionPreset2160p120", dict([])),
                        ]),
                    )]),
                ),
            ])
        });
        let lens = || CameraLens {
            width: 4000,
            height: 3000,
            video_modes: vec![
                VideoMode { width: 1920, height: 1080, min_frame_duration_ns: 8_333_333 },
                VideoMode { width: 3840, height: 2160, min_frame_duration_ns: 33_333_333 },
            ],
            fps_ranges: [24, 25, 30, 60, 100, 120].into_iter().map(|fps| FpsRange { min: fps, max: fps }).collect(),
            ..Default::default()
        };
        let mut tele = lens();
        tele.telephoto = TelephotoRoute::Shared { five: Box::new(lens()) };
        let mut lenses = HashMap::from([
            ("Back Camera".to_owned(), lens()),
            ("Back Ultra Wide Camera".to_owned(), lens()),
            ("Back Telephoto Camera".to_owned(), tele),
            ("Front Camera".to_owned(), lens()),
        ]);
        // Positive exact normal 24 is retained; measured 120 alone still cannot
        // authorize a normal session in place of the distinct HFR route.
        for fps in [24, 120] {
            let probe = MeasuredVideoMode {
                width: 1920,
                height: 1080,
                fps,
                fixed_request: true,
                cadence_policy: MeasuredCadencePolicy::Strict,
                missed_frames: 0,
                frame_timestamps_ns: (1..=60).map(|i| i * (1_000_000_000 / u64::from(fps))).collect(),
            };
            assert!(probe.is_credible());
            lenses.get_mut("Back Camera").unwrap().measured_video_modes.push(probe);
        }
        let generate = |source: &[u8], lenses: &HashMap<String, CameraLens>| {
            configure_camera_profile_with_standby_video(source, lenses, "SM-S948B", CameraMicrophone::Disabled, true)
                .unwrap()
        };
        let out = generate(&source, &lenses);
        assert_eq!(generate(&out, &lenses), out);
        assert!(s26_movie_profile_current(&out, false));
        assert!(!s26_movie_profile_current(&source, false));
        assert!(s26_movie_profile_has_retired_options(&source).unwrap());
        // Only the new explicit inventory marker qualifies evidence.
        for value in [None, Some(b(false)), Some(int(1)), Some(s("true"))] {
            let mut old = unmarshal(&out).unwrap();
            let d = old.as_dictionary_mut().unwrap();
            d.remove(S26U_MOVIE_INVENTORY);
            if let Some(value) = value {
                d.insert(S26U_MOVIE_INVENTORY.into(), value);
            }
            assert!(!s26_movie_profile_current(&marshal_binary(&old).unwrap(), false));
        }
        // Old suppression keys must be regenerated, even when the rest of the
        // profile was already structurally valid.
        for (key, value) in [(S26U_MOVIE_PAL_SUPPORTED, b(false)), (S26U_MOVIE_30_60_ONLY, b(true))] {
            let mut old = unmarshal(&out).unwrap();
            old.as_dictionary_mut().unwrap().insert(key.into(), value);
            let old = marshal_binary(&old).unwrap();
            assert!(!s26_movie_profile_current(&old, false));
            assert_eq!(generate(&old, &lenses), out);
        }
        // Even input copied from this S26 Ultra must not carry the policy onto
        // a base Galaxy S26 or older Ultra. Preserve their normal PAL behavior.
        for model in ["SM-S942B", "SM-S928B"] {
            let other =
                configure_camera_profile_with_standby_video(&out, &lenses, model, CameraMicrophone::Disabled, true)
                    .unwrap();
            let other = unmarshal(&other).unwrap();
            let d = other.as_dictionary().unwrap();
            assert!(
                !d.contains_key(S26U_MOVIE_PAL_SUPPORTED)
                    && !d.contains_key(S26U_MOVIE_30_60_ONLY)
                    && !d.contains_key(S26U_MOVIE_INVENTORY)
            );
            let formats = &d["AVCaptureDevices"].as_array().unwrap()[0].as_dictionary().unwrap()["MultiStream"]
                .as_dictionary()
                .unwrap()["AVCaptureDeviceFormats"];
            assert!(formats.as_dictionary().unwrap().contains_key("1080p24"));
            assert!(formats.as_dictionary().unwrap().contains_key("1080p120"));
        }
        let parsed = unmarshal(&out).unwrap();
        assert_eq!(parsed.as_dictionary().unwrap()[S26U_MOVIE_INVENTORY], b(true));
        assert!(!parsed.as_dictionary().unwrap().contains_key(S26U_MOVIE_PAL_SUPPORTED));
        assert!(!parsed.as_dictionary().unwrap().contains_key(S26U_MOVIE_30_60_ONLY));
        let devices = self::devices(&parsed);
        let mut verified_roles = std::collections::BTreeSet::new();
        for device in devices {
            let device = device.as_dictionary().unwrap();
            assert!(!device.contains_key(CAMERA_FHD25_ALIAS_KEY));
            let roles = device["iDroidVideoModesByRole"].as_dictionary().unwrap();
            for (role, row) in roles {
                verified_roles.insert(role.as_str());
                let row = row.as_dictionary().unwrap()["formats"].as_array().unwrap();
                assert!(!row.is_empty());
                assert!(row.iter().all(|v| matches!(v.as_string().and_then(named_movie_rate), Some(24 | 30 | 60))));
            }
            let ms = stream_dict(device);
            let formats = ms["AVCaptureDeviceFormats"].as_dictionary().unwrap();
            let streams = ms["FigCaptureStreamFormats"].as_dictionary().unwrap();
            let presets = ms["AVCaptureSessionPresets"].as_dictionary().unwrap();
            for (name, rate) in [("1080p24", 24), ("1080p30", 30), ("1080p60", 60), ("2160p24", 24), ("2160p30", 30)] {
                let row = presets[&format!("AVCaptureSessionPreset{name}")].as_dictionary().unwrap();
                assert_eq!(row["DeviceFormat"], s(name));
                assert_eq!(row["MinFrameRate"], int(rate));
                assert_eq!(row["MaxFrameRate"], int(rate));
                assert!(formats.contains_key(name) && streams.contains_key(name));
            }
            // Preserve Apple's spelling when it addresses the same real fixed 24 tuple.
            let native_4k24 = presets["AVCaptureSessionPreset4K24"].as_dictionary().unwrap();
            assert_eq!(native_4k24["DeviceFormat"], s("2160p24"));
            assert_eq!(native_4k24["MinFrameRate"], int(24));
            assert_eq!(native_4k24["MaxFrameRate"], int(24));
            assert!(!formats.contains_key("4K24") && !streams.contains_key("4K24"));
            for name in ["1080p25", "1080p100", "1080p120", "2160p60", "2160p100", "2160p120"] {
                assert!(!presets.contains_key(&format!("AVCaptureSessionPreset{name}")));
                assert!(!formats.contains_key(name) && !streams.contains_key(name));
            }
        }
        assert_eq!(verified_roles.into_iter().collect::<Vec<_>>(), ["1", "2", "3", "4", "5"]);
        let mut corrupted = unmarshal(&out).unwrap();
        let row =
            &mut corrupted.as_dictionary_mut().unwrap().get_mut("AVCaptureDevices").unwrap().as_array_mut().unwrap()[0];
        let formats = row
            .as_dictionary_mut()
            .unwrap()
            .get_mut("MultiStream")
            .unwrap()
            .as_dictionary_mut()
            .unwrap()
            .get_mut("AVCaptureDeviceFormats")
            .unwrap()
            .as_dictionary_mut()
            .unwrap();
        let row = formats.get_mut("1080p30").unwrap().as_dictionary_mut().unwrap();
        row.insert("MaxFrameRate".into(), int(25));
        assert!(!s26_movie_profile_current(&marshal_binary(&corrupted).unwrap(), false));

        // Resolutions alone cannot add 24 or 60 when only exact 30
        // survives. An incoming native 4K24 preset must not be relabeled 30.
        lenses.get_mut("Back Ultra Wide Camera").unwrap().fps_ranges.retain(|r| r.min == 30);
        let partial = unmarshal(&generate(&source, &lenses)).unwrap();
        let ms = stream_dict(named_device(&partial, "Back Ultra Wide Camera"));
        let presets = ms["AVCaptureSessionPresets"].as_dictionary().unwrap();
        for name in ["1080p24", "1080p60", "2160p24", "4K24"] {
            assert!(!presets.contains_key(&format!("AVCaptureSessionPreset{name}")));
        }
        assert_eq!(presets["AVCaptureSessionPreset1080p30"].as_dictionary().unwrap()["MaxFrameRate"], int(30));
    }

    #[test]
    fn test_inventory_capabilities_gate_formats_by_exact_fps_and_duration() {
        let src = marshal_binary(&dict([(
            "AVCaptureDevices",
            PlistValue::Array(vec![dict([
                ("uniqueName", s("Back Camera")),
                (
                    "MultiStream",
                    dict([(
                        "AVCaptureSessionPresets",
                        dict([("AVCaptureSessionPresetPhoto", dict([])), ("AVCaptureSessionPresetHigh", dict([]))]),
                    )]),
                ),
            ])]),
        )]))
        .unwrap();

        let mut lens = CameraLens {
            width: 4000,
            height: 3000,
            video_modes: vec![
                VideoMode { width: 1280, height: 720, min_frame_duration_ns: 41_666_667 },
                VideoMode { width: 1920, height: 1080, min_frame_duration_ns: 33_333_334 },
                VideoMode { width: 3840, height: 2160, min_frame_duration_ns: 16_666_667 },
            ],
            fps_ranges: vec![
                FpsRange { min: 24, max: 24 },
                FpsRange { min: 24, max: 30 },
                FpsRange { min: 30, max: 30 },
                FpsRange { min: 60, max: 60 },
            ],
            ..Default::default()
        };
        let mut lenses = HashMap::new();
        lenses.insert("Back Camera".to_owned(), lens.clone());
        let output = configure_camera_profile(&src, &lenses, "SM-S948B").unwrap();
        let profile = unmarshal(&output).unwrap();
        let device =
            profile.as_dictionary().unwrap()["AVCaptureDevices"].as_array().unwrap()[0].as_dictionary().unwrap();
        let multistream = device["MultiStream"].as_dictionary().unwrap();
        let formats = multistream["AVCaptureDeviceFormats"].as_dictionary().unwrap();
        assert!(formats.contains_key("720p24"));
        assert!(formats.contains_key("1080p30"));
        assert!(formats.contains_key("2160p60"));
        assert!(!formats.contains_key("720p30"));
        assert!(formats.contains_key("1080p24"));
        let presets = multistream["AVCaptureSessionPresets"].as_dictionary().unwrap();
        assert_eq!(presets["AVCaptureSessionPreset1280x720"].as_dictionary().unwrap()["MaxFrameRate"], int(24));
        assert_eq!(presets["AVCaptureSessionPreset1920x1080"].as_dictionary().unwrap()["MaxFrameRate"], int(30));
        assert_eq!(presets["AVCaptureSessionPreset3840x2160"].as_dictionary().unwrap()["MaxFrameRate"], int(30));
        assert_eq!(presets["AVCaptureSessionPresetHigh"].as_dictionary().unwrap()["DeviceFormat"], s("1080p30"));
        assert_eq!(presets["AVCaptureSessionPresetPhoto"].as_dictionary().unwrap()["DeviceFormat"], s("4000x3000"));

        // Variable-only FPS ranges still gate rates by min_frame_duration_ns when no exact fixed
        // (fps, fps) range exists: bumped durations reject 720p24/1080p30/2160p60 while admitting
        // lower covered rates whose duration fits (1080p24, 2160p24, 2160p30).
        lens.fps_ranges = vec![FpsRange { min: 24, max: 30 }, FpsRange { min: 30, max: 60 }];
        lens.video_modes[0].min_frame_duration_ns = 41_666_668;
        lens.video_modes[1].min_frame_duration_ns = 33_333_335;
        lens.video_modes[2].min_frame_duration_ns = 16_666_668;
        lenses.insert("Back Camera".to_owned(), lens.clone());
        // The dedicated S26U movie path cannot request a covering variable range.
        let fixed = unmarshal(&configure_camera_profile(&src, &lenses, "SM-S948B").unwrap()).unwrap();
        let physical =
            fixed.as_dictionary().unwrap()["AVCaptureDevices"].as_array().unwrap()[0].as_dictionary().unwrap();
        let ms = physical["MultiStream"].as_dictionary().unwrap();
        assert!(!ms["AVCaptureDeviceFormats"].as_dictionary().unwrap().contains_key("1080p24"));
        assert!(!ms["AVCaptureSessionPresets"].as_dictionary().unwrap().contains_key("AVCaptureSessionPresetHigh"));

        // The legacy shared-transport profile retains upstream's covered-rate fallback.
        let output = configure_camera_profile(&src, &lenses, "SM-S938B").unwrap();
        let profile = unmarshal(&output).unwrap();
        let device =
            profile.as_dictionary().unwrap()["AVCaptureDevices"].as_array().unwrap()[0].as_dictionary().unwrap();
        let multistream = device["MultiStream"].as_dictionary().unwrap();
        let formats = multistream["AVCaptureDeviceFormats"].as_dictionary().unwrap();
        assert!(!formats.contains_key("720p24"));
        assert!(!formats.contains_key("1080p30"));
        assert!(!formats.contains_key("2160p60"));
        assert!(formats.contains_key("1080p24"));
        assert!(formats.contains_key("2160p30"));
        assert!(formats.contains_key("4000x3000"));
        let presets = multistream["AVCaptureSessionPresets"].as_dictionary().unwrap();
        assert!(presets.contains_key("AVCaptureSessionPresetPhoto"));
        assert_eq!(presets["AVCaptureSessionPreset3840x2160"].as_dictionary().unwrap()["DeviceFormat"], s("2160p30"));
        assert_eq!(presets["AVCaptureSessionPresetHigh"].as_dictionary().unwrap()["DeviceFormat"], s("2160p30"));

        // When no range covers any duration-fitting rate, video presets are still withheld.
        lens.fps_ranges = vec![FpsRange { min: 10, max: 15 }];
        lenses.insert("Back Camera".to_owned(), lens);
        let output = configure_camera_profile(&src, &lenses, "SM-S938B").unwrap();
        let profile = unmarshal(&output).unwrap();
        let device =
            profile.as_dictionary().unwrap()["AVCaptureDevices"].as_array().unwrap()[0].as_dictionary().unwrap();
        let multistream = device["MultiStream"].as_dictionary().unwrap();
        let formats = multistream["AVCaptureDeviceFormats"].as_dictionary().unwrap();
        assert!(!formats.contains_key("720p24"));
        assert!(!formats.contains_key("1080p24"));
        assert!(!formats.contains_key("2160p30"));
        assert!(formats.contains_key("4000x3000"));
        let presets = multistream["AVCaptureSessionPresets"].as_dictionary().unwrap();
        assert!(presets.contains_key("AVCaptureSessionPresetPhoto"));
        assert!(!presets.contains_key("AVCaptureSessionPreset3840x2160"));
        assert!(!presets.contains_key("AVCaptureSessionPresetHigh"));
    }

    #[test]
    fn variable_fps_ranges_and_partial_sub_lens_inventory_preserve_virtual_camera_video_presets() {
        let mk_dev = |name: &str| {
            dict([
                ("uniqueName", s(name)),
                (
                    "MultiStream",
                    dict([(
                        "AVCaptureSessionPresets",
                        dict([
                            ("AVCaptureSessionPresetPhoto", dict([])),
                            ("AVCaptureSessionPresetHigh", dict([])),
                            ("AVCaptureSessionPreset1920x1080", dict([])),
                            ("AVCaptureSessionPreset1280x720", dict([])),
                        ]),
                    )]),
                ),
            ])
        };
        let source = marshal_binary(&dict([(
            "AVCaptureDevices",
            PlistValue::Array(vec![
                mk_dev("Back Camera"),
                mk_dev("Back Ultra Wide Camera"),
                mk_dev("Back Telephoto Camera"),
                mk_dev("Back Dual Camera"),
                mk_dev("Back Dual Wide Camera"),
                mk_dev("Back Triple Camera"),
            ]),
        )]))
        .unwrap();

        // Case 1: variable-only FPS range [15, 30] (no exact [30, 30]) on wide + partial sub-lens
        // inventory (ultrawide and telephoto omit video_modes/fps_ranges).
        let wide = CameraLens {
            width: 4000,
            height: 3000,
            video_modes: vec![
                VideoMode { width: 1280, height: 720, min_frame_duration_ns: 33_333_333 },
                VideoMode { width: 1920, height: 1080, min_frame_duration_ns: 33_333_333 },
            ],
            fps_ranges: vec![FpsRange { min: 15, max: 30 }],
            ..Default::default()
        };
        let mut lenses = HashMap::from([
            ("Back Camera".to_owned(), wide.clone()),
            ("Back Ultra Wide Camera".to_owned(), CameraLens { width: 4000, height: 3000, ..Default::default() }),
            ("Back Telephoto Camera".to_owned(), CameraLens { width: 4000, height: 3000, ..Default::default() }),
        ]);

        let output = configure_camera_profile(&source, &lenses, "SM-S938B").unwrap();
        let profile = unmarshal(&output).unwrap();
        let devices = profile.as_dictionary().unwrap()["AVCaptureDevices"].as_array().unwrap();
        let by_name = |want: &str| {
            devices
                .iter()
                .filter_map(PlistValue::as_dictionary)
                .find(|d| d["uniqueName"].as_string() == Some(want))
                .unwrap_or_else(|| panic!("missing device {want}"))
        };
        for name in ["Back Camera", "Back Dual Camera", "Back Dual Wide Camera", "Back Triple Camera"] {
            let ms = by_name(name)["MultiStream"].as_dictionary().unwrap();
            let presets = ms["AVCaptureSessionPresets"].as_dictionary().unwrap();
            let formats = ms["AVCaptureDeviceFormats"].as_dictionary().unwrap();
            assert!(formats.contains_key("1080p30"), "{name} missing 1080p30");
            assert!(formats.contains_key("720p30"), "{name} missing 720p30");
            assert_eq!(presets["AVCaptureSessionPresetHigh"].as_dictionary().unwrap()["DeviceFormat"], s("1080p30"));
            assert_eq!(
                presets["AVCaptureSessionPreset1920x1080"].as_dictionary().unwrap()["DeviceFormat"],
                s("1080p30")
            );
            assert_eq!(presets["AVCaptureSessionPreset1280x720"].as_dictionary().unwrap()["DeviceFormat"], s("720p30"));
        }

        // Case 2: wide has [1080p30] only, telephoto has disjoint [720p24] only -> virtual cameras
        // fall back to Back Camera's video modes rather than stripping every Video preset.
        lenses.insert(
            "Back Camera".to_owned(),
            CameraLens {
                width: 4000,
                height: 3000,
                video_modes: vec![VideoMode { width: 1920, height: 1080, min_frame_duration_ns: 33_333_333 }],
                fps_ranges: vec![FpsRange { min: 30, max: 30 }],
                ..Default::default()
            },
        );
        lenses.insert(
            "Back Telephoto Camera".to_owned(),
            CameraLens {
                width: 4000,
                height: 3000,
                video_modes: vec![VideoMode { width: 1280, height: 720, min_frame_duration_ns: 41_666_667 }],
                fps_ranges: vec![FpsRange { min: 24, max: 24 }],
                ..Default::default()
            },
        );
        let output = configure_camera_profile(&source, &lenses, "SM-F946B").unwrap();
        let profile = unmarshal(&output).unwrap();
        let devices = profile.as_dictionary().unwrap()["AVCaptureDevices"].as_array().unwrap();
        for name in ["Back Dual Camera", "Back Triple Camera"] {
            let dev = devices
                .iter()
                .filter_map(PlistValue::as_dictionary)
                .find(|d| d["uniqueName"].as_string() == Some(name))
                .unwrap();
            let ms = dev["MultiStream"].as_dictionary().unwrap();
            let presets = ms["AVCaptureSessionPresets"].as_dictionary().unwrap();
            assert_eq!(presets["AVCaptureSessionPresetHigh"].as_dictionary().unwrap()["DeviceFormat"], s("1080p30"));
            assert_eq!(
                presets["AVCaptureSessionPreset1920x1080"].as_dictionary().unwrap()["DeviceFormat"],
                s("1080p30")
            );
        }

        // Case 3: a sub-lens reported non-target inventory while wide reported none -> virtual
        // cameras fall back to standard 1080p30/720p30 presets rather than stripping all video.
        lenses.insert("Back Camera".to_owned(), CameraLens { width: 4000, height: 3000, ..Default::default() });
        lenses.insert(
            "Back Telephoto Camera".to_owned(),
            CameraLens {
                width: 4000,
                height: 3000,
                video_modes: vec![VideoMode { width: 640, height: 480, min_frame_duration_ns: 33_333_333 }],
                fps_ranges: vec![FpsRange { min: 15, max: 30 }],
                ..Default::default()
            },
        );
        let output = configure_camera_profile(&source, &lenses, "SM-F946B").unwrap();
        let profile = unmarshal(&output).unwrap();
        let devices = profile.as_dictionary().unwrap()["AVCaptureDevices"].as_array().unwrap();
        let triple = devices
            .iter()
            .filter_map(PlistValue::as_dictionary)
            .find(|d| d["uniqueName"].as_string() == Some("Back Triple Camera"))
            .unwrap();
        let ms = triple["MultiStream"].as_dictionary().unwrap();
        let presets = ms["AVCaptureSessionPresets"].as_dictionary().unwrap();
        assert_eq!(presets["AVCaptureSessionPresetHigh"].as_dictionary().unwrap()["DeviceFormat"], s("1080p30"));
        assert_eq!(presets["AVCaptureSessionPreset1280x720"].as_dictionary().unwrap()["DeviceFormat"], s("720p30"));
    }

    #[test]
    fn s26_uhd60_measured_per_physical_role_and_virtual_intersections() {
        let devices = [
            ("Back Camera", &[1][..]),
            ("Back Ultra Wide Camera", &[3][..]),
            ("Back Telephoto Camera", &[4, 5][..]),
            ("Front Camera", &[2][..]),
            ("Back Dual Camera", &[1, 4, 5][..]),
            ("Back Dual Wide Camera", &[1, 3][..]),
            ("Back Triple Camera", &[1, 3, 4, 5][..]),
        ];
        let source = stock_devices(&devices.map(|(name, _)| name));
        // Each physical route owns its own independent measured sample.
        // Model the actual understated HAL duration with a verified fixed-rate observation.
        let lens = |offset: u64| CameraLens {
            width: 4000,
            height: 3000,
            native_still: Some((4000, 3000)),
            video_modes: vec![
                VideoMode { width: 1920, height: 1080, min_frame_duration_ns: 16_666_667 },
                VideoMode { width: 3840, height: 2160, min_frame_duration_ns: 33_333_333 },
            ],
            fps_ranges: [24, 30, 60].into_iter().map(|fps| FpsRange { min: fps, max: fps }).collect(),
            measured_video_modes: vec![MeasuredVideoMode {
                width: 3840,
                height: 2160,
                fps: 60,
                fixed_request: true,
                cadence_policy: MeasuredCadencePolicy::Strict,
                frame_timestamps_ns: (1..=60).map(|f| offset + f * 16_666_666).collect(),
                missed_frames: 0,
            }],
            ..Default::default()
        };
        let mut tele = lens(4_000_000_000);
        tele.telephoto = TelephotoRoute::Shared { five: Box::new(lens(5_000_000_000)) };
        let mut lenses = HashMap::from([
            ("Back Camera".to_owned(), lens(1_000_000_000)),
            ("Front Camera".to_owned(), lens(2_000_000_000)),
            ("Back Ultra Wide Camera".to_owned(), lens(3_000_000_000)),
            ("Back Telephoto Camera".to_owned(), tele),
        ]);
        let generate = |lenses: &HashMap<String, CameraLens>, standby| {
            let profile = configure_camera_profile_with_standby_video(
                &source,
                lenses,
                "SM-S948B",
                CameraMicrophone::Disabled,
                standby,
            )
            .unwrap();
            assert!(s26_movie_profile_current(&profile, false));
            unmarshal(&profile).unwrap()
        };
        let device = |profile: &PlistValue, name: &str| named_device(profile, name).clone();
        for standby in [false, true] {
            let profile = generate(&lenses, standby);
            for (name, roles) in devices {
                let d = device(&profile, name);
                assert!(!d.contains_key("iDroidStandbyVideoModes"));
                let rows = d["iDroidVideoModesByRole"].as_dictionary().unwrap();
                assert_eq!(rows.len(), roles.len(), "{name}");
                for role in roles {
                    let row = rows[&role.to_string()].as_dictionary().unwrap();
                    assert_eq!(row["inventoryState"], s("enumerated"));
                    assert!(row["formats"].as_array().unwrap().contains(&s("2160p60")), "{name}/{role}");
                }
                let m = stream_dict(&d);
                let f = m["AVCaptureDeviceFormats"].as_dictionary().unwrap()["2160p60"].as_dictionary().unwrap();
                let st = m["FigCaptureStreamFormats"].as_dictionary().unwrap()["2160p60"].as_dictionary().unwrap();
                let preset = m["AVCaptureSessionPresets"].as_dictionary().unwrap()["AVCaptureSessionPreset2160p60"]
                    .as_dictionary()
                    .unwrap();
                assert_eq!(f["Width"], int(3840));
                assert_eq!(f["Height"], int(2160));
                assert_eq!(f["MinFrameRate"], int(60));
                assert_eq!(f["MaxFrameRate"], int(60));
                assert_eq!(f["MaxFrameRateOverride"], int(60));
                assert_eq!(f["CaptureStreamFormat"], s("2160p60"));
                assert_eq!(st["SensorWidth"], int(3840));
                assert_eq!(st["SensorHeight"], int(2160));
                assert_eq!(st["MaxFrameRate"], int(60));
                assert_eq!(preset["DeviceFormat"], s("2160p60"));
            }
        }
        // A seemingly credible probe may not conjure a missing native YUV size.
        // Preserve the real tele5 evidence and disqualify tele3 independently.
        lenses.get_mut("Back Telephoto Camera").unwrap().video_modes.retain(|m| m.width != 3840);
        assert!(lenses["Back Telephoto Camera"].measured_video_modes[0].is_credible());
        for standby in [false, true] {
            let profile = generate(&lenses, standby);
            let tele = device(&profile, "Back Telephoto Camera");
            let rows = tele["iDroidVideoModesByRole"].as_dictionary().unwrap();
            assert!(!rows["4"].as_dictionary().unwrap()["formats"].as_array().unwrap().contains(&s("2160p60")));
            assert!(rows["5"].as_dictionary().unwrap()["formats"].as_array().unwrap().contains(&s("2160p60")));
            assert!(!stream_dict(&tele)["AVCaptureDeviceFormats"].as_dictionary().unwrap().contains_key("2160p60"));
            assert_eq!(tele.contains_key("iDroidStandbyVideoModes"), standby);
            let triple = device(&profile, "Back Triple Camera");
            assert_eq!(
                stream_dict(&triple)["AVCaptureDeviceFormats"].as_dictionary().unwrap().contains_key("2160p60"),
                standby
            ); // Only the verified Wide can seed a group.
        }
    }

    #[test]
    fn measured_probe_can_confirm_wide_4k60_without_promoting_other_routes() {
        let source = marshal_binary(&dict([(
            "AVCaptureDevices",
            PlistValue::Array(vec![
                dict([
                    ("uniqueName", s("Back Camera")),
                    (
                        "MultiStream",
                        dict([(
                            "AVCaptureSessionPresets",
                            dict([("AVCaptureSessionPresetPhoto", dict([])), ("AVCaptureSessionPresetHigh", dict([]))]),
                        )]),
                    ),
                ]),
                dict([
                    ("uniqueName", s("Back Telephoto Camera")),
                    (
                        "MultiStream",
                        dict([(
                            "AVCaptureSessionPresets",
                            dict([("AVCaptureSessionPresetPhoto", dict([])), ("AVCaptureSessionPresetHigh", dict([]))]),
                        )]),
                    ),
                ]),
            ]),
        )]))
        .unwrap();
        let mut wide = CameraLens {
            width: 4000,
            height: 3000,
            video_modes: vec![VideoMode { width: 3840, height: 2160, min_frame_duration_ns: 33_333_333 }],
            fps_ranges: vec![FpsRange { min: 60, max: 60 }],
            measured_video_modes: vec![MeasuredVideoMode {
                width: 3840,
                height: 2160,
                fps: 60,
                fixed_request: true,
                cadence_policy: MeasuredCadencePolicy::Strict,
                frame_timestamps_ns: (1..=60).map(|frame| frame * 16_940_000).collect(),
                missed_frames: 0,
            }],
            ..Default::default()
        };
        let tele3 = CameraLens {
            width: 3648,
            height: 2052,
            video_modes: vec![VideoMode { width: 3648, height: 2052, min_frame_duration_ns: 16_666_667 }],
            fps_ranges: vec![FpsRange { min: 30, max: 60 }],
            ..Default::default()
        };
        let mut lenses = HashMap::from([
            ("Back Camera".to_owned(), wide.clone()),
            ("Back Telephoto Camera".to_owned(), tele3.clone()),
        ]);
        let profile_with = |lenses: &HashMap<String, CameraLens>| {
            unmarshal(&configure_camera_profile(&source, lenses, "SM-S948B").unwrap()).unwrap()
        };
        let profile = profile_with(&lenses);
        let device =
            profile.as_dictionary().unwrap()["AVCaptureDevices"].as_array().unwrap()[0].as_dictionary().unwrap();
        let formats = device["MultiStream"].as_dictionary().unwrap()["AVCaptureDeviceFormats"].as_dictionary().unwrap();
        assert!(formats.contains_key("2160p60"));
        let tele = profile.as_dictionary().unwrap()["AVCaptureDevices"].as_array().unwrap()[1].as_dictionary().unwrap();
        let tele_formats =
            tele["MultiStream"].as_dictionary().unwrap()["AVCaptureDeviceFormats"].as_dictionary().unwrap();
        assert!(!tele_formats.contains_key("2160p60"));

        wide.measured_video_modes[0].missed_frames = 1;
        lenses.insert("Back Camera".to_owned(), wide);
        let profile = profile_with(&lenses);
        let device =
            profile.as_dictionary().unwrap()["AVCaptureDevices"].as_array().unwrap()[0].as_dictionary().unwrap();
        let formats = device["MultiStream"].as_dictionary().unwrap()["AVCaptureDeviceFormats"].as_dictionary().unwrap();
        assert!(!formats.contains_key("2160p60"));
        let tele = profile.as_dictionary().unwrap()["AVCaptureDevices"].as_array().unwrap()[1].as_dictionary().unwrap();
        let tele_formats =
            tele["MultiStream"].as_dictionary().unwrap()["AVCaptureDeviceFormats"].as_dictionary().unwrap();
        assert!(!tele_formats.contains_key("2160p60"));
    }

    #[test]
    fn test_configure_camera_profile_s24u_1080p_12mp_af_ae_and_virtual_triple_camera() {
        let mk_dev = |name: &str| {
            if virtual_camera_requirements(name).is_some() {
                // Real V54 virtual devices inherit presets and have partial stream overrides.
                return dict([
                    ("uniqueName", s(name)),
                    ("baseCaptureDeviceUniqueName", s("Back Camera")),
                    ("stillImageDepthDataType", int(8)),
                    (
                        "synchronizedStreamsBaseZoomFactorCalibrations",
                        dict([("PortTypeBack", dict([("referenceSensorReadoutWidth", int(4032))]))]),
                    ),
                    ("MultiStream", dict([("FigCaptureStreamFormats", dict([("Photo", dict([]))]))])),
                ]);
            }
            dict([
                ("uniqueName", s(name)),
                ("minimumFocusDistance", int(1160)),
                ("manualFocusSupported", b(false)),
                ("manualExposureSupported", b(false)),
                ("stillImageDepthDataType", int(8)),
                (
                    "MultiStream",
                    dict([(
                        "AVCaptureSessionPresets",
                        dict([
                            ("Common", dict([])),
                            ("AVCaptureSessionPresetPhoto", dict([])),
                            ("AVCaptureSessionPresetHigh", dict([])),
                            ("AVCaptureSessionPreset1280x720", dict([])),
                        ]),
                    )]),
                ),
            ])
        };
        let src = marshal_binary(&dict([(
            "AVCaptureDevices",
            PlistValue::Array(vec![
                mk_dev("Back Camera"),
                mk_dev("Back Ultra Wide Camera"),
                mk_dev("Back Telephoto Camera"),
                mk_dev("Back Dual Camera"),
                mk_dev("Back Dual Wide Camera"),
                mk_dev("Back Triple Camera"),
                mk_dev("Front Ultra Wide Camera"),
            ]),
        )]))
        .unwrap();

        let lenses = s24_ultra_default_lenses();
        let out = configure_camera_profile(&src, &lenses, "unknown").unwrap();
        assert_eq!(configure_camera_profile(&out, &lenses, "unknown").unwrap(), out);
        let parsed = unmarshal(&out).unwrap();
        let devices = parsed.as_dictionary().unwrap().get("AVCaptureDevices").and_then(PlistValue::as_array).unwrap();
        // 4 physical lenses + 3 virtual multi-camera devices (Dual, Dual Wide, Triple).
        assert_eq!(devices.len(), 7);

        let by_name = |want: &str| {
            devices
                .iter()
                .find_map(|v| {
                    let d = v.as_dictionary()?;
                    (d.get("uniqueName").and_then(PlistValue::as_string) == Some(want)).then_some(d)
                })
                .unwrap_or_else(|| panic!("missing device {want}"))
        };

        let back = by_name("Back Camera");
        // The HAL rounds to whole mm and wide uses 4080x3060.
        // Reconstruct equivalent focal length from the serialized Fig properties to catch
        // both millimetres leaking into PixelSize and the wrong sensor's pitch.
        for (name, equiv_mm) in [
            ("Back Camera", 22.0),
            ("Back Ultra Wide Camera", 14.0),
            ("Back Telephoto Camera", 61.0),
            ("Front Camera", 25.0),
        ] {
            let props = by_name(name)["iDroidLensProperties"].as_dictionary().unwrap();
            let pitch_um = props["PixelSize"].as_real().unwrap();
            let focal_mm = props["FocalLength"].as_real().unwrap();
            let lens = &lenses[name];
            let diagonal_mm = (lens.width as f64).hypot(lens.height as f64) * pitch_um / 1000.0;
            let projected = focal_mm * 43.27 / diagonal_mm;
            assert!((projected - equiv_mm).abs() < 1.0, "{name} projects to {projected} mm");
        }
        assert_eq!(back.get("hasAutoFocus").and_then(PlistValue::as_boolean), Some(true));
        assert_eq!(back.get("manualFocusSupported").and_then(PlistValue::as_boolean), Some(true));
        assert_eq!(back.get("manualExposureSupported").and_then(PlistValue::as_boolean), Some(true));
        let back_ms = back.get("MultiStream").and_then(PlistValue::as_dictionary).unwrap();
        for (name, mm) in [
            ("Back Camera", 100),
            ("Back Ultra Wide Camera", 50),
            ("Back Telephoto Camera", 400),
            ("Front Camera", 200),
            ("Back Dual Camera", 100),
            ("Back Dual Wide Camera", 50),
            ("Back Triple Camera", 50),
        ] {
            let device = by_name(name);
            assert_eq!(device["minimumFocusDistance"], int(mm), "{name}");
            let ms = device["MultiStream"].as_dictionary().unwrap();
            let lens = lenses.get(name).unwrap_or(&lenses["Back Camera"]);
            if virtual_camera_requirements(name).is_some() {
                assert_eq!(ms["FigCaptureStreamFormats"], back_ms["FigCaptureStreamFormats"], "{name}");
                assert!(!device.contains_key("synchronizedStreamsBaseZoomFactorCalibrations"));
                assert!(!device.contains_key("iDroidCameraRole"));
                assert_eq!(device["baseCaptureDeviceUniqueName"], s("Back Camera"));
            }
            let presets = ms["AVCaptureSessionPresets"].as_dictionary().unwrap();
            for preset in
                ["AVCaptureSessionPresetPhoto", "AVCaptureSessionPresetHigh", "AVCaptureSessionPreset1280x720"]
            {
                let mode = presets[preset].as_dictionary().unwrap()["DeviceFormat"].as_string().unwrap();
                let fmt = ms["AVCaptureDeviceFormats"].as_dictionary().unwrap()[mode].as_dictionary().unwrap();
                let stream = fmt["CaptureStreamFormat"].as_string().unwrap();
                let fig = ms["FigCaptureStreamFormats"].as_dictionary().unwrap()[stream].as_dictionary().unwrap();
                let sensor = if name.starts_with("Back ") { &lenses["Back Camera"] } else { lens };
                assert_eq!(fig["SensorWidth"], int(sensor.width), "{name} {preset}");
                assert_eq!(fig["SensorHeight"], int(sensor.height), "{name} {preset}");
                if name.starts_with("Back ") {
                    assert_eq!(stream, "4080x3060");
                }
                assert_eq!(
                    fmt["HighResStillImageDimensions"],
                    PlistValue::Array(vec![dict([("Width", int(lens.width)), ("Height", int(lens.height))])])
                );
            }
        }
        let back_fmts = back_ms.get("AVCaptureDeviceFormats").and_then(PlistValue::as_dictionary).unwrap();
        assert!(back_fmts.contains_key("4080x3060"));
        assert!(back_fmts.contains_key("1080p30"));
        assert!(back_fmts.contains_key("720p30"));
        // The full sensor mode is retained for photos, while the tested video transport is 1080p30.
        // Never infer a 4K/120 video mode from still-image dimensions.
        let fmt_still = back_fmts.get("4080x3060").and_then(PlistValue::as_dictionary).unwrap();
        assert_eq!(fmt_still.get("MaxFrameRateOverride").and_then(PlistValue::as_signed_integer), Some(30));
        assert_eq!(
            fmt_still.get("HighResStillImageDimensions"),
            Some(&PlistValue::Array(vec![dict([("Width", int(4080)), ("Height", int(3060))])]))
        );
        let stream_formats = back_ms.get("FigCaptureStreamFormats").and_then(PlistValue::as_dictionary).unwrap();
        assert_eq!(
            stream_formats
                .get("4080x3060")
                .and_then(PlistValue::as_dictionary)
                .and_then(|format| format.get("MaxFrameRate"))
                .and_then(PlistValue::as_signed_integer),
            Some(30)
        );
        let fmt_1080 = back_fmts.get("1080p30").and_then(PlistValue::as_dictionary).unwrap();
        assert_eq!(fmt_1080.get("Width").and_then(PlistValue::as_signed_integer), Some(1920));
        assert_eq!(fmt_1080.get("Height").and_then(PlistValue::as_signed_integer), Some(1080));
        assert_eq!(fmt_1080.get("HDR10BitVideoSupported").and_then(PlistValue::as_boolean), Some(false));
        assert_eq!(fmt_1080.get("StereoVideoCaptureSupported").and_then(PlistValue::as_boolean), Some(false));
        assert!(fmt_1080.contains_key("HighResStillImageDimensions"));

        let back_presets = back_ms.get("AVCaptureSessionPresets").and_then(PlistValue::as_dictionary).unwrap();
        assert_eq!(
            back_presets
                .get("AVCaptureSessionPresetPhoto")
                .and_then(PlistValue::as_dictionary)
                .and_then(|d| d.get("DeviceFormat"))
                .and_then(PlistValue::as_string),
            Some("4080x3060")
        );
        assert_eq!(
            back_presets
                .get("AVCaptureSessionPresetHigh")
                .and_then(PlistValue::as_dictionary)
                .and_then(|d| d.get("DeviceFormat"))
                .and_then(PlistValue::as_string),
            Some("1080p30")
        );
        assert_eq!(
            back_presets
                .get("AVCaptureSessionPreset1280x720")
                .and_then(PlistValue::as_dictionary)
                .and_then(|d| d.get("DeviceFormat"))
                .and_then(PlistValue::as_string),
            Some("720p30")
        );
        for preset in ["AVCaptureSessionPresetHigh", "AVCaptureSessionPreset1280x720"] {
            let configured = back_presets[preset].as_dictionary().unwrap();
            assert_eq!(configured["MinFrameRate"], int(15));
            assert_eq!(configured["MaxFrameRate"], int(30));
        }

        let triple = by_name("Back Triple Camera");
        assert!(!triple.contains_key("stillImageDepthDataType"));
        assert_eq!(triple.get("manualFocusSupported").and_then(PlistValue::as_boolean), Some(true));
        assert_eq!(triple.get("manualExposureSupported").and_then(PlistValue::as_boolean), Some(true));
        let zooms = triple
            .get("synchronizedStreamsClientBaseZoomFactorsByPortType")
            .and_then(PlistValue::as_dictionary)
            .unwrap();
        assert_eq!(zooms.get("PortTypeBackSuperWide").and_then(PlistValue::as_real), Some(1.0));
        assert_eq!(zooms.get("PortTypeBack").and_then(PlistValue::as_real), Some(2.0));
        assert_eq!(zooms.get("PortTypeBackTelephoto").and_then(PlistValue::as_real), Some(6.0));

        // Front Ultra Wide normalized to Front Camera at 4000x3000 + 1080p30.
        let front = by_name("Front Camera");
        assert_eq!(front.get("iDroidPortType").and_then(PlistValue::as_string), Some("PortTypeFront"));
        let front_props = front["iDroidLensProperties"].as_dictionary().unwrap();
        assert_eq!(front_props["FocalLength"].as_real(), Some(3.3));
        assert_eq!(front_props["LensFNumber"].as_real(), Some(2.2));
        let tele = by_name("Back Telephoto Camera");
        assert_eq!(tele["iDroidCameraRole"], int(4));
        let five = tele["iDroidTele5LensProperties"].as_dictionary().unwrap();
        assert_eq!(five["FocalLength"].as_real(), Some(18.6));
        assert_eq!(five["PixelSize"].as_real(), Some(1.4));
        assert_eq!(five["LensFNumber"].as_real(), Some(3.4));

        // Reprofiling a shared port for a phone with only tele5 must drop stale 3x routing.
        let mut five_only = lenses;
        let tele = five_only.get_mut("Back Telephoto Camera").unwrap();
        let TelephotoRoute::Shared { five } = std::mem::take(&mut tele.telephoto) else { panic!() };
        *tele = *five;
        tele.telephoto = TelephotoRoute::FiveOnly;
        let updated = unmarshal(&configure_camera_profile(&out, &five_only, "unknown").unwrap()).unwrap();
        let devices = updated.as_dictionary().unwrap()["AVCaptureDevices"].as_array().unwrap();
        for d in devices {
            let device = d.as_dictionary().unwrap();
            match device["uniqueName"].as_string().unwrap() {
                "Back Telephoto Camera" => {
                    assert!(!device.contains_key("iDroidTele5LensProperties"));
                    assert_eq!(device["iDroidCameraRole"], int(5));
                    assert_eq!(device["iDroidLensProperties"], five_only["Back Telephoto Camera"].optics());
                    assert_eq!(device["minimumFocusDistance"], int(800));
                }
                name @ ("Back Dual Camera" | "Back Triple Camera") => {
                    let zoom = if name == "Back Dual Camera" { 5.0 } else { 10.0 };
                    for key in [
                        "synchronizedStreamsClientBaseZoomFactorsByPortType",
                        "synchronizedStreamsBaseZoomFactorOverrides",
                    ] {
                        assert_eq!(device[key].as_dictionary().unwrap()["PortTypeBackTelephoto"].as_real(), Some(zoom));
                    }
                }
                _ => {}
            }
        }
    }

    #[test]
    fn test_camera_resolution_presets_vga_1080p_and_4k() {
        for (width, height) in [(4096, 3072), (2304, 1728), (640, 480), (320, 240)] {
            let mut presets = Dictionary::new();
            for p in [
                "AVCaptureSessionPreset640x480",
                "AVCaptureSessionPreset1280x720",
                "AVCaptureSessionPreset1920x1080",
                "AVCaptureSessionPreset3840x2160",
                "High",
                "Photo",
            ] {
                presets.insert(p.into(), dict([]));
            }
            let source = marshal_binary(&dict([(
                "AVCaptureDevices",
                PlistValue::Array(vec![dict([
                    ("uniqueName", s("Front Camera")),
                    ("MultiStream", dict([("AVCaptureSessionPresets", PlistValue::Dictionary(presets))])),
                ])]),
            )]))
            .unwrap();
            let mut lenses = HashMap::new();
            lenses.insert("Front Camera".to_string(), CameraLens { width, height, ..Default::default() });
            let out = configure_camera_profile(&source, &lenses, "unknown").unwrap();
            let parsed = unmarshal(&out).unwrap();
            let ms = parsed.as_dictionary().unwrap()["AVCaptureDevices"].as_array().unwrap()[0]
                .as_dictionary()
                .unwrap()["MultiStream"]
                .as_dictionary()
                .unwrap();
            let got_presets = ms["AVCaptureSessionPresets"].as_dictionary().unwrap();
            let got_formats = ms["AVCaptureDeviceFormats"].as_dictionary().unwrap();
            let sensor = format!("{width}x{height}");
            let fmt_for = |preset: &str| {
                let name = got_presets[preset].as_dictionary().unwrap()["DeviceFormat"].as_string().unwrap();
                let d = got_formats[name].as_dictionary().unwrap();
                (
                    d["Width"].as_signed_integer().unwrap(),
                    d["Height"].as_signed_integer().unwrap(),
                    d["CaptureStreamFormat"].as_string().unwrap().to_string(),
                )
            };

            // Explicit 4:3 VGA preset keeps 640x480 on lenses >= 640x480.
            assert_eq!(fmt_for("AVCaptureSessionPreset640x480"), (width.min(640), height.min(480), sensor.clone()));
            // Explicit 720p, 1080p, 4K presets preserve their dimensions when the lens fits.
            for (tw, th) in [(1280, 720), (1920, 1080), (3840, 2160)] {
                let key = format!("AVCaptureSessionPreset{tw}x{th}");
                let (gw, gh, gstream) = fmt_for(&key);
                assert_eq!(gstream, sensor, "{sensor} {key}");
                if width >= tw && height >= th {
                    assert_eq!((gw, gh), (tw, th), "{sensor} {key}");
                }
            }
            assert_eq!(
                got_presets["Photo"].as_dictionary().unwrap()["DeviceFormat"].as_string(),
                Some(sensor.as_str())
            );
        }
    }
}

#[test]
fn rear_multicam_and_firmware_audio_follow_inventory() {
    let mic = dict([
        ("uniqueName", s("Microphone")),
        ("mediaType", s("soun")),
        ("AVCaptureSessionPresetHigh", dict([("RequiredSampleRate", int(48000))])),
        ("cinematicAudioCaptureSupported", b(true)),
        ("stereoAudioCaptureSupported", b(true)),
        ("windNoiseRemovalSupported", b(true)),
    ]);
    let source = marshal_binary(&dict([
        (
            "AVCaptureDevices",
            PlistValue::Array(vec![
                dict([("uniqueName", s("Back Camera")), ("visionDataDeliverySupported", b(true))]),
                mic.clone(),
            ]),
        ),
        ("AVCaptureDeviceCommonSettings", dict([("visionDataDeliverySupported", b(true))])),
    ]))
    .unwrap();
    let lens = CameraLens {
        width: 4000,
        height: 3000,
        video_modes: vec![VideoMode { width: 1440, height: 1080, min_frame_duration_ns: 16_666_666 }],
        fps_ranges: vec![FpsRange { min: 30, max: 30 }],
        ..Default::default()
    };
    let lenses = HashMap::from([("Back Camera".to_string(), lens)]);
    for input in [CameraMicrophone::Firmware, CameraMicrophone::idroid_pcm(true), CameraMicrophone::idroid_pcm(false)] {
        let bytes = configure_camera_profile_with_input(&source, &lenses, "SM-S948B", input).unwrap();
        let profile = unmarshal(&bytes).unwrap().into_dictionary().unwrap();
        let devices = profile["AVCaptureDevices"].as_array().unwrap();
        assert_eq!(devices.len(), 1 + usize::from(input != CameraMicrophone::Disabled));
        if input != CameraMicrophone::Disabled {
            let mut expected = mic.clone();
            if input == CameraMicrophone::IDroidPcm {
                expected.as_dictionary_mut().unwrap().insert("cinematicAudioCaptureSupported".into(), b(false));
            }
            assert_eq!(devices[1], expected);
        }
        let wide = devices[0].as_dictionary().unwrap();
        assert_eq!(wide["visionDataDeliverySupported"], b(false));
        assert_eq!(
            profile["AVCaptureDeviceCommonSettings"].as_dictionary().unwrap()["visionDataDeliverySupported"],
            b(false)
        );
        let formats = wide["MultiStream"].as_dictionary().unwrap()["AVCaptureDeviceFormats"].as_dictionary().unwrap();
        assert_eq!(formats["1440x1080"].as_dictionary().unwrap()["MultiCamSupported"], b(true));
        assert!(!formats.contains_key("1920x1440"));
    }
}
