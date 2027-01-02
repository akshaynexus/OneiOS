// SPDX-License-Identifier: GPL-3.0-or-later
//! Convert a single native camctl enumeration into the physical lenses understood by V54.
//! Keep device IDs local to validation. Only role names and lens properties enter the profile.

use std::collections::HashMap;

use crate::camera::{CameraLens, FpsRange, MeasuredCadencePolicy, MeasuredVideoMode, TelephotoRoute, VideoMode};
use crate::util::{errorf, Result};
use serde_json::Value as JsonValue;

const FIELDS: [&str; 17] = [
    "role",
    "id_hex",
    "parent_hex",
    "facing",
    "logical",
    "orientation",
    "still_w",
    "still_h",
    "min_focus_d",
    "equiv35_mm",
    "pixel_um",
    "focal_mm",
    "aperture",
    "videoModes",
    "fpsRanges",
    "measuredVideoModes",
    "controlCaps",
];

struct Record<'a> {
    fields: HashMap<&'a str, &'a str>,
    role: &'a str,
    id: &'a str,
    parent: &'a str,
    logical: bool,
    lens: CameraLens,
}

// CamInfo carries at most 31 UTF-8 bytes. Require canonical hex so a second encoding
// of the same ID cannot evade duplicate or parent checks.
fn valid_id(hex: &str) -> bool {
    if !(2..=62).contains(&hex.len()) || !hex.len().is_multiple_of(2) || !hex.is_ascii() {
        return false;
    }
    let mut id = [0u8; 31];
    for (i, byte) in id[..hex.len() / 2].iter_mut().enumerate() {
        let pair = &hex[i * 2..i * 2 + 2];
        let Ok(value) = u8::from_str_radix(pair, 16) else { return false };
        if value == 0 || !pair.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f')) {
            return false;
        }
        *byte = value;
    }
    std::str::from_utf8(&id[..hex.len() / 2]).is_ok()
}

fn parse_record(line: &str) -> Result<Record<'_>> {
    let mut words = line.split_ascii_whitespace();
    if words.next() != Some("oneios-camera-v1") {
        return Err(errorf!("expected a oneios-camera-v1 record"));
    }
    let mut fields = HashMap::with_capacity(FIELDS.len());
    for word in words {
        let (key, value) = word.split_once('=').ok_or_else(|| errorf!("invalid camera field"))?;
        if !FIELDS.contains(&key) || value.is_empty() || fields.insert(key, value).is_some() {
            return Err(errorf!("unknown, empty or repeated camera field"));
        }
    }
    if FIELDS[..13].iter().any(|key| !fields.contains_key(key)) {
        return Err(errorf!("incomplete camera record"));
    }

    let (role, id, parent) = (fields["role"], fields["id_hex"], fields["parent_hex"]);
    match (role, fields["facing"]) {
        ("wide" | "ultrawide" | "tele3" | "tele5", "back") | ("front", "front") => {}
        _ => return Err(errorf!("invalid camera role or facing")),
    }
    let logical = match fields["logical"] {
        "0" => false,
        "1" => true,
        _ => return Err(errorf!("invalid logical camera flag")),
    };
    if !valid_id(id) || (parent != "-" && (!valid_id(parent) || parent == id || logical)) {
        return Err(errorf!("invalid camera ID or physical route"));
    }
    if !matches!(fields["orientation"], "-" | "0" | "90" | "180" | "270") {
        return Err(errorf!("invalid camera mount"));
    }

    let dimension = |key: &str, limit: i64| {
        fields[key]
            .parse::<i64>()
            .ok()
            .filter(|&v| (2..=limit).contains(&v) && v & 1 == 0)
            .ok_or_else(|| errorf!("invalid {key} for the native still lane"))
    };
    let optical = |key: &str| -> Result<Option<f64>> {
        if fields[key] == "-" {
            return Ok(None);
        }
        let value = fields[key]
            .parse::<f64>()
            .ok()
            .filter(|&v| v.is_finite() && (v > 0.0 || (key == "min_focus_d" && v == 0.0)))
            .ok_or_else(|| errorf!("invalid {key}"))?;
        Ok(Some(value))
    };
    let equiv35_mm = optical("equiv35_mm")?;
    let diopters = optical("min_focus_d")?;
    let minimum_focus_distance_mm = match diopters {
        None | Some(0.0) => None,
        Some(d) => {
            let mm = (1000.0 / d).round();
            if !(1.0..i64::MAX as f64).contains(&mm) {
                return Err(errorf!("invalid minimum focus distance"));
            }
            Some(mm as i64)
        }
    };
    let video_modes = parse_video_modes(fields.get("videoModes").copied().unwrap_or("-"))?;
    let fps_ranges = parse_fps_ranges(fields.get("fpsRanges").copied().unwrap_or("-"))?;
    let measured_video_modes = parse_measured_video_modes(fields.get("measuredVideoModes").copied().unwrap_or("-"))?;
    let controls: HashMap<String, bool> = match fields.get("controlCaps") {
        None => HashMap::new(), // v1's old inventory omitted independently verifiable controls
        Some(raw) => parse_control_caps(raw)?,
    };
    if controls.keys().any(|key| !matches!(key.as_str(), "autoFocus" | "manualFocus" | "manualExposure")) {
        return Err(errorf!("unrecognized controlCaps field"));
    }
    let fixed_focus = diopters == Some(0.0);
    let width = dimension("still_w", 4096)?;
    let height = dimension("still_h", 3072)?;
    let lens = CameraLens {
        width,
        height,
        native_still: Some((width, height)),
        route_equiv35_mm: equiv35_mm,
        video_modes,
        fps_ranges,
        measured_video_modes,
        // v1 uses the HAL's default-mode pixel array. A smaller YUV stream may be
        // cropped or scaled, so its dimensions alone cannot establish extra binning.
        pixel_size: optical("pixel_um")?,
        focal_length: optical("focal_mm")?,
        equiv35_mm,
        lens_f_number: optical("aperture")?,
        // A movable lens could be manual-only; min focus >0 alone isn't proof of AF.
        has_auto_focus: if fixed_focus { Some(false) } else { controls.get("autoFocus").copied() },
        manual_focus_supported: if fixed_focus { Some(false) } else { controls.get("manualFocus").copied() },
        manual_exposure_supported: controls.get("manualExposure").copied(),
        minimum_focus_distance_mm,
        telephoto: TelephotoRoute::Standard,
    };
    Ok(Record { fields, role, id, parent, logical, lens })
}

/// `HashMap` deserialization would silently let a repeated key win; the inventory is a
/// trust boundary, so a duplicated control capability is malformed input, not a mode.
fn parse_control_caps(raw: &str) -> Result<HashMap<String, bool>> {
    struct ControlCaps(HashMap<String, bool>);
    impl<'de> serde::Deserialize<'de> for ControlCaps {
        fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
            struct CapsVisitor;
            impl<'de> serde::de::Visitor<'de> for CapsVisitor {
                type Value = ControlCaps;
                fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                    f.write_str("a controlCaps object")
                }
                fn visit_map<A: serde::de::MapAccess<'de>>(
                    self,
                    mut map: A,
                ) -> std::result::Result<Self::Value, A::Error> {
                    let mut caps = HashMap::new();
                    while let Some((key, value)) = map.next_entry::<String, bool>()? {
                        if caps.insert(key, value).is_some() {
                            return Err(serde::de::Error::custom("duplicate controlCaps field"));
                        }
                    }
                    Ok(ControlCaps(caps))
                }
            }
            deserializer.deserialize_map(CapsVisitor)
        }
    }
    serde_json::from_str::<ControlCaps>(raw).map(|caps| caps.0).map_err(|_| errorf!("invalid controlCaps object"))
}

fn parse_video_modes(raw: &str) -> Result<Vec<VideoMode>> {
    if raw == "-" {
        return Ok(Vec::new());
    }
    let value = serde_json::from_str::<JsonValue>(raw).map_err(|_| errorf!("invalid videoModes JSON"))?;
    let modes = value.as_array().ok_or_else(|| errorf!("videoModes must be an array"))?;
    let mut parsed = Vec::with_capacity(modes.len());
    let mut seen = std::collections::HashSet::new();
    for value in modes {
        let object = value.as_object().ok_or_else(|| errorf!("invalid video mode"))?;
        let mode = VideoMode {
            width: object
                .get("width")
                .and_then(JsonValue::as_i64)
                .ok_or_else(|| errorf!("invalid video mode width"))?,
            height: object
                .get("height")
                .and_then(JsonValue::as_i64)
                .ok_or_else(|| errorf!("invalid video mode height"))?,
            min_frame_duration_ns: object
                .get("minFrameDurationNs")
                .and_then(JsonValue::as_u64)
                .ok_or_else(|| errorf!("invalid video mode frame duration"))?,
        };
        if !(2..=16384).contains(&mode.width)
            || !(2..=16384).contains(&mode.height)
            || mode.min_frame_duration_ns == 0
            || !seen.insert((mode.width, mode.height))
        {
            return Err(errorf!("invalid or duplicate video mode"));
        }
        parsed.push(mode);
    }
    Ok(parsed)
}

/// Parse optional probe records. `width`/`height` are returned output dimensions;
/// requested dimensions must match exactly. Timestamps are monotonic sensor times,
/// not wall-clock estimates. Probe records belong to their enclosing role record.
fn parse_measured_video_modes(raw: &str) -> Result<Vec<MeasuredVideoMode>> {
    if raw == "-" {
        return Ok(Vec::new());
    }
    let value = serde_json::from_str::<JsonValue>(raw).map_err(|_| errorf!("invalid measuredVideoModes JSON"))?;
    let modes = value.as_array().ok_or_else(|| errorf!("measuredVideoModes must be an array"))?;
    let mut parsed = Vec::with_capacity(modes.len());
    let mut seen = std::collections::HashSet::new();
    for value in modes {
        let object = value.as_object().ok_or_else(|| errorf!("invalid measured video mode"))?;
        let requested_width = object
            .get("requestedWidth")
            .and_then(JsonValue::as_i64)
            .ok_or_else(|| errorf!("invalid requested video width"))?;
        let requested_height = object
            .get("requestedHeight")
            .and_then(JsonValue::as_i64)
            .ok_or_else(|| errorf!("invalid requested video height"))?;
        let timestamps = object
            .get("frameTimestampsNs")
            .and_then(JsonValue::as_array)
            .ok_or_else(|| errorf!("invalid frame timestamp list"))?;
        if !(60..=120).contains(&timestamps.len()) {
            return Err(errorf!("invalid frame timestamp count"));
        }
        let mut frame_timestamps_ns = Vec::with_capacity(timestamps.len());
        for timestamp in timestamps {
            frame_timestamps_ns.push(timestamp.as_u64().ok_or_else(|| errorf!("invalid frame timestamp"))?);
        }
        let mode = MeasuredVideoMode {
            width: object
                .get("width")
                .and_then(JsonValue::as_i64)
                .ok_or_else(|| errorf!("invalid measured video width"))?,
            height: object
                .get("height")
                .and_then(JsonValue::as_i64)
                .ok_or_else(|| errorf!("invalid measured video height"))?,
            fps: object
                .get("fps")
                .and_then(JsonValue::as_u64)
                .and_then(|v| u32::try_from(v).ok())
                .ok_or_else(|| errorf!("invalid measured video FPS"))?,
            fixed_request: match object.get("fixedRequest") {
                None => false, // Existing auto probes remain readable; not fixed-session evidence.
                Some(v) => v.as_bool().ok_or_else(|| errorf!("invalid measured fixed-request flag"))?,
            },
            cadence_policy: match object.get("cadencePolicy") {
                None => MeasuredCadencePolicy::Strict,
                Some(v) if v.as_str() == Some("hal-uhd60-v2") => MeasuredCadencePolicy::HalUhd60V2,
                _ => return Err(errorf!("unknown measured video cadence policy")),
            },
            frame_timestamps_ns,
            missed_frames: object
                .get("missedFrames")
                .and_then(JsonValue::as_u64)
                .and_then(|v| u32::try_from(v).ok())
                .ok_or_else(|| errorf!("invalid missed frame count"))?,
        };
        if !(2..=16384).contains(&mode.width)
            || !(2..=16384).contains(&mode.height)
            || mode.width != requested_width
            || mode.height != requested_height
            || mode.fps == 0
            || mode.fps > 1000
            || !mode.is_credible()
            || !seen.insert((mode.width, mode.height, mode.fps))
        {
            return Err(errorf!("invalid or duplicate measured video mode"));
        }
        parsed.push(mode);
    }
    Ok(parsed)
}

fn parse_fps_ranges(raw: &str) -> Result<Vec<FpsRange>> {
    if raw == "-" {
        return Ok(Vec::new());
    }
    let value = serde_json::from_str::<JsonValue>(raw).map_err(|_| errorf!("invalid fpsRanges JSON"))?;
    let ranges = value.as_array().ok_or_else(|| errorf!("fpsRanges must be an array"))?;
    let mut parsed = Vec::with_capacity(ranges.len());
    let mut seen = std::collections::HashSet::new();
    for value in ranges {
        let object = value.as_object().ok_or_else(|| errorf!("invalid FPS range"))?;
        let range = FpsRange {
            min: object
                .get("min")
                .and_then(JsonValue::as_u64)
                .and_then(|v| u32::try_from(v).ok())
                .ok_or_else(|| errorf!("invalid minimum FPS"))?,
            max: object
                .get("max")
                .and_then(JsonValue::as_u64)
                .and_then(|v| u32::try_from(v).ok())
                .ok_or_else(|| errorf!("invalid maximum FPS"))?,
        };
        if range.min == 0 || range.min > range.max || range.max > 1000 || !seen.insert((range.min, range.max)) {
            return Err(errorf!("invalid or duplicate FPS range"));
        }
        parsed.push(range);
    }
    Ok(parsed)
}

/// Replace only one role's measurement, never its enumerated identity or capabilities.
/// The inventory parser already enforces the requested/output tuple, missed frames and sensor cadence.
pub fn merge_video_probe_record(inventory: &str, probe: &str, role: &str) -> Result<String> {
    let probe = probe.trim();
    if probe.contains('\n') {
        return Err(errorf!("camera probe returned multiple records"));
    }
    let mut record = parse_record(probe)?;
    if record.role != role
        || !matches!(record.lens.measured_video_modes.as_slice(), [m] if m.cadence_policy == MeasuredCadencePolicy::HalUhd60V2)
        || !record.lens.video_modes.iter().any(|m| (m.width, m.height) == (3840, 2160))
        || !record.lens.fps_ranges.iter().any(|r| (r.min, r.max) == (60, 60))
    {
        return Err(errorf!("camera probe lacks exact normal HAL UHD60 evidence for {role}"));
    }
    let modes = record.fields.remove("measuredVideoModes").ok_or_else(|| errorf!("camera probe omitted evidence"))?;
    let mut result = String::with_capacity(inventory.len() + modes.len());
    let mut matched = false;
    for line in inventory.lines().filter(|line| !line.trim().is_empty()) {
        let mut current = parse_record(line)?;
        if current.role == role {
            current.fields.remove("measuredVideoModes");
            if matched || current.fields != record.fields {
                return Err(errorf!("camera probe identity differs from inventory"));
            }
            matched = true;
            for field in line.split_ascii_whitespace().filter(|s| !s.starts_with("measuredVideoModes=")) {
                result.push_str(field);
                result.push(' ');
            }
            result.push_str("measuredVideoModes=");
            result.push_str(modes);
        } else {
            result.push_str(line);
        }
        result.push('\n');
    }
    if !matched {
        return Err(errorf!("HAL inventory has no requested camera role"));
    }
    parse_inventory(&result)?;
    Ok(result)
}

// A typed eligibility receipt is separate from YUV inventory and handset
// diagnostic logs. Historical 30/60 metadata and 24's settings-aware query
// are not cadence/encoder measurements. No persistent camera ID is guessed.
pub fn private_video_receipt(output: &str) -> Option<u8> {
    let output = output.trim();
    if output == "oneios-camera-private-video-v1 result=none" {
        return Some(0);
    }
    fn parse(line: &str) -> Option<(&str, usize)> {
        let mut words = line.split_ascii_whitespace();
        if words.next() != Some(crate::camera::CAMERA_PRIVATE_VIDEO_MARKER) {
            return None;
        }
        let parent = words.next()?.strip_prefix("parent_hex=")?;
        if !valid_id(parent) || words.next() != Some("roles=3a") {
            return None;
        }
        let mode = words.next()?.strip_prefix("mode=")?;
        let modes = crate::camera::private_video_receipt_modes();
        let i = modes.iter().position(|m| m == mode)?;
        let expected = if i < 4 { "eligibility=static" } else { "eligibility=query" };
        if words.next() != Some(expected) || words.next().is_some() {
            return None;
        }
        Some((parent, i))
    }
    let mut parent = None;
    let mut mask = 0u8;
    for line in output.lines() {
        let (id, i) = parse(line)?;
        if parent.is_some_and(|expected| expected != id) || mask & (1 << i) != 0 {
            return None;
        }
        parent = Some(id);
        mask |= 1 << i;
    }
    parent.map(|_| mask)
}

/// Accept one complete `camctl inventory` stdout block. A logged helper block must
/// be isolated by session and stripped of log prefixes by the caller first.
pub fn parse_inventory(input: &str) -> Result<HashMap<String, CameraLens>> {
    let mut records: HashMap<&str, Record<'_>> = HashMap::new();
    for (index, line) in input.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let record = parse_record(line).map_err(|err| err.wrap(format!("camera inventory line {}", index + 1)))?;
        if records.values().any(|r| r.id == record.id) || records.insert(record.role, record).is_some() {
            return Err(errorf!("duplicate camera ID or role"));
        }
    }
    for child in records.values().filter(|r| r.parent != "-") {
        // A logical group can lose its role to a separately listed physical camera.
        // That parent will be absent from a role-only inventory.
        if let Some(parent) = records.values().find(|r| r.id == child.parent) {
            if !parent.logical || (parent.role == "front") != (child.role == "front") {
                return Err(errorf!("inconsistent logical camera parent"));
            }
        }
    }
    let mut lenses = HashMap::with_capacity(4);
    for (role, name) in [("wide", "Back Camera"), ("front", "Front Camera")] {
        let record = records.remove(role).ok_or_else(|| errorf!("camera inventory lacks {role}"))?;
        lenses.insert(name.to_owned(), record.lens);
    }
    if let Some(ultra) = records.remove("ultrawide") {
        lenses.insert("Back Ultra Wide Camera".to_owned(), ultra.lens);
    }
    // V54 exposes one telephoto port. Preserve the 3x base when both physical routes exist.
    let five = records.remove("tele5");
    if let Some(mut tele) = records.remove("tele3") {
        if let Some(five) = five {
            tele.lens.telephoto = TelephotoRoute::Shared { five: Box::new(five.lens) };
        }
        lenses.insert("Back Telephoto Camera".to_owned(), tele.lens);
    } else if let Some(mut five) = five {
        five.lens.telephoto = TelephotoRoute::FiveOnly;
        lenses.insert("Back Telephoto Camera".to_owned(), five.lens);
    }
    Ok(lenses)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::tests::{devices, named_device, stock_devices};

    const WIDE: &str = "oneios-camera-v1 role=wide id_hex=30 parent_hex=- facing=back logical=1 orientation=90 still_w=4080 still_h=3060 min_focus_d=10 equiv35_mm=22 pixel_um=2.4 focal_mm=6.3 aperture=1.7";
    const VIDEO_WIDE: &str = r#"oneios-camera-v1 role=wide id_hex=30 parent_hex=- facing=back logical=1 orientation=90 still_w=4080 still_h=3060 min_focus_d=10 equiv35_mm=22 pixel_um=2.4 focal_mm=6.3 aperture=1.7 videoModes=[{"width":1280,"height":720,"minFrameDurationNs":33333333},{"width":1920,"height":1080,"minFrameDurationNs":33333333},{"width":3840,"height":2160,"minFrameDurationNs":16666667}] fpsRanges=[{"min":24,"max":24},{"min":30,"max":30},{"min":60,"max":60}]"#;
    const FRONT: &str = "oneios-camera-v1 role=front id_hex=31 parent_hex=- facing=front logical=0 orientation=270 still_w=4000 still_h=3000 min_focus_d=5 equiv35_mm=25 pixel_um=1.12 focal_mm=3.3 aperture=2.2";
    const ULTRA: &str = "oneios-camera-v1 role=ultrawide id_hex=32 parent_hex=- facing=back logical=0 orientation=90 still_w=4000 still_h=3000 min_focus_d=20 equiv35_mm=14 pixel_um=1.4 focal_mm=2.2 aperture=2.2";
    const TELE3: &str = "oneios-camera-v1 role=tele3 id_hex=36 parent_hex=30 facing=back logical=0 orientation=90 still_w=4000 still_h=3000 min_focus_d=2.5 equiv35_mm=61 pixel_um=1.12 focal_mm=7.9 aperture=2.4";
    const TELE5: &str = "oneios-camera-v1 role=tele5 id_hex=37 parent_hex=30 facing=back logical=0 orientation=90 still_w=4080 still_h=3060 min_focus_d=1.25 equiv35_mm=113 pixel_um=1.4 focal_mm=18.6 aperture=3.4";

    #[test]
    fn explicit_focus_and_exposure_caps_are_independent_on_native_ports() {
        use crate::{
            camera::configure_camera_profile,
            plistx::{b, unmarshal},
        };
        let mk = |row: &str, caps: &str| format!("{row} controlCaps={caps}");
        let wide = mk(WIDE, r#"{"autoFocus":true,"manualFocus":false,"manualExposure":true}"#);
        let three = mk(TELE3, r#"{"autoFocus":true,"manualFocus":true,"manualExposure":true}"#);
        let five = mk(TELE5, r#"{"autoFocus":false,"manualFocus":true}"#);
        let lenses = parse_inventory(&[wide.as_str(), FRONT, three.as_str(), five.as_str()].join("\n")).unwrap();
        let names = ["Back Camera", "Front Camera", "Back Telephoto Camera", "Back Dual Camera"];
        let src = stock_devices(&names);
        let profile = unmarshal(&configure_camera_profile(&src, &lenses, "SM-S948B").unwrap()).unwrap();
        let devices = devices(&profile);
        for (i, (af, mf, me)) in
            [(true, false, true), (false, false, false), (false, true, false), (false, false, false)]
                .into_iter()
                .enumerate()
        {
            let d = devices[i].as_dictionary().unwrap();
            assert_eq!(d["hasAutoFocus"], b(af), "{}", names[i]);
            assert_eq!(d["manualFocusSupported"], b(mf), "{}", names[i]);
            assert_eq!(d["manualExposureSupported"], b(me), "{}", names[i]);
            assert_eq!(d["smoothAutoFocusSupported"], b(false), "{}", names[i]);
        }
        for bad in [r#"{"autoFocus":1}"#, r#"{"laserFocus":true}"#, "null", r#"{"autoFocus":true,"autoFocus":false}"#] {
            assert!(parse_inventory(&format!("{}\n{FRONT}", mk(WIDE, bad))).is_err());
        }
    }

    #[test]
    fn parses_measured_modes_as_role_scoped_optional_evidence() {
        let timestamps = (1..=60).map(|frame| (frame * 16_940_000).to_string()).collect::<Vec<_>>().join(",");
        let measured = format!(
            r#"measuredVideoModes=[{{"fixedRequest":true,"requestedWidth":3840,"requestedHeight":2160,"width":3840,"height":2160,"fps":60,"frameTimestampsNs":[{timestamps}],"missedFrames":0}}]"#
        );
        let wide = VIDEO_WIDE.replace("fpsRanges=", &format!("{measured} fpsRanges="));
        let lenses = parse_inventory(&format!("{wide}\n{FRONT}")).unwrap();
        assert_eq!(
            lenses["Back Camera"].measured_video_modes,
            vec![MeasuredVideoMode {
                width: 3840,
                height: 2160,
                fps: 60,
                fixed_request: true,
                cadence_policy: MeasuredCadencePolicy::Strict,
                frame_timestamps_ns: (1..=60).map(|frame| frame * 16_940_000).collect(),
                missed_frames: 0,
            }]
        );
        assert!(lenses["Front Camera"].measured_video_modes.is_empty());
        let legacy = wide.replace(r#""fixedRequest":true,"#, "");
        assert!(
            !parse_inventory(&format!("{legacy}\n{FRONT}")).unwrap()["Back Camera"].measured_video_modes[0]
                .fixed_request
        );
        let invalid = wide.replace(r#""fixedRequest":true"#, r#""fixedRequest":1"#);
        assert!(parse_inventory(&format!("{invalid}\n{FRONT}")).is_err());
    }

    #[test]
    fn versioned_hal_uhd60_requires_fixed_exact_output_and_bounded_isolated_gaps() {
        let make = |overrides: &[(usize, u64)], normal: u64| {
            let mut timestamps = vec![1_000_000_000];
            for i in 0..119 {
                let interval = overrides.iter().find(|p| p.0 == i).map_or(normal, |p| p.1);
                timestamps.push(timestamps[i] + interval);
            }
            timestamps
        };
        let record = |timestamps: &[u64]| {
            let timestamps = timestamps.iter().map(u64::to_string).collect::<Vec<_>>().join(",");
            format!(
                r#"[{{"fixedRequest":true,"requestedWidth":3840,"requestedHeight":2160,"width":3840,"height":2160,"fps":60,"frameTimestampsNs":[{timestamps}],"missedFrames":0,"cadencePolicy":"hal-uhd60-v2"}}]"#
            )
        };
        let good = make(&[(0, 33_320_000), (20, 33_300_000), (40, 33_320_000), (80, 33_320_000)], 16_666_667);
        let valid = record(&good);
        let parsed = parse_measured_video_modes(&valid).unwrap();
        assert_eq!(parsed[0].cadence_policy, MeasuredCadencePolicy::HalUhd60V2);
        assert!(parsed[0].is_credible());
        for invalid in [
            valid.replace(r#","cadencePolicy":"hal-uhd60-v2""#, ""),
            valid.replace("hal-uhd60-v2", "hal-uhd60-v3"),
            valid.replace(r#""fixedRequest":true"#, r#""fixedRequest":false"#),
            valid.replace(r#""fixedRequest":true,"#, ""),
            valid.replace(r#""fps":60"#, r#""fps":30"#),
            valid.replace("3840", "1920"),
            valid.replace(r#""missedFrames":0"#, r#""missedFrames":1"#),
            record(&good[..119]),
            record(&make(&[(5, 33_333_333), (6, 33_333_333)], 16_666_667)),
            record(&make(&[(5, 50_000_000)], 16_666_667)),
            record(&make(&[(5, 8_000_000), (6, 25_333_334)], 16_666_667)),
            record(&make(&[], 33_333_333)),
            record(&make(&[], 18_000_000)),
            record(&make(
                &[
                    (0, 33_333_333),
                    (2, 33_333_333),
                    (4, 33_333_333),
                    (6, 33_333_333),
                    (8, 33_333_333),
                    (10, 33_333_333),
                ],
                16_666_667,
            )),
        ] {
            assert!(parse_measured_video_modes(&invalid).is_err(), "should reject: {invalid}");
        }
        assert!(parse_measured_video_modes(&record(&make(
            &[(0, 33_333_333), (2, 33_333_333), (4, 33_333_333), (6, 33_333_333), (8, 33_333_333)],
            16_666_667
        )))
        .is_ok());
    }

    #[test]
    fn rejects_duplicate_measured_mode_keys() {
        let timestamps = (1..=60).map(|frame| (frame * 16_940_000).to_string()).collect::<Vec<_>>().join(",");
        let one = format!(
            r#"{{"requestedWidth":3840,"requestedHeight":2160,"width":3840,"height":2160,"fps":60,"frameTimestampsNs":[{timestamps}],"missedFrames":0}}"#
        );
        assert!(parse_measured_video_modes(&format!("[{one},{one}]")).is_err());
        let scaled = one.replace(r#""width":3840"#, r#""width":3648"#);
        assert!(parse_measured_video_modes(&format!("[{scaled}]")).is_err());
        let stalled = one.replace("16940000", "50000000");
        assert!(parse_measured_video_modes(&format!("[{stalled}]")).is_err());
    }

    #[test]
    fn parses_optional_video_modes_and_fps_ranges_without_breaking_legacy_records() {
        let lenses = parse_inventory(&format!("{VIDEO_WIDE}\n{FRONT}")).unwrap();
        let wide = &lenses["Back Camera"];
        assert_eq!(
            wide.video_modes,
            vec![
                VideoMode { width: 1280, height: 720, min_frame_duration_ns: 33_333_333 },
                VideoMode { width: 1920, height: 1080, min_frame_duration_ns: 33_333_333 },
                VideoMode { width: 3840, height: 2160, min_frame_duration_ns: 16_666_667 },
            ]
        );
        assert_eq!(
            wide.fps_ranges,
            vec![FpsRange { min: 24, max: 24 }, FpsRange { min: 30, max: 30 }, FpsRange { min: 60, max: 60 },]
        );
        assert!(lenses["Front Camera"].video_modes.is_empty());
        assert!(lenses["Front Camera"].fps_ranges.is_empty());

        for (from, to) in [
            ("videoModes=[", "videoModes=[invalid"),
            ("fpsRanges=[", "fpsRanges=[invalid"),
            (r#"minFrameDurationNs":16666667"#, r#"minFrameDurationNs":0"#),
            (r#"minFrameDurationNs":16666667"#, r#"minFrameDurationNs":-1"#),
            (r#"fpsRanges=[{"min":24,"max":24}"#, r#"fpsRanges=[{"min":60,"max":24}"#),
        ] {
            assert!(parse_inventory(&format!("{}\n{FRONT}", VIDEO_WIDE.replace(from, to))).is_err());
        }
        let duplicate_mode = VIDEO_WIDE
            .replace("}] fpsRanges=", r#"},{"width":1280,"height":720,"minFrameDurationNs":40000000}] fpsRanges="#);
        assert!(parse_inventory(&format!("{duplicate_mode}\n{FRONT}")).is_err());
    }

    #[test]
    fn camera_profiles_match_each_optional_lens_combination_and_fixed_focus_front() {
        use crate::camera::configure_camera_profile;
        use crate::plistx::{b, dict, int, marshal_binary, s, unmarshal};
        let names = [
            "Back Camera",
            "Front Ultra Wide Camera",
            "Back Ultra Wide Camera",
            "Back Telephoto Camera",
            "Back Dual Wide Camera",
            "Back Dual Camera",
            "Back Triple Camera",
        ];
        let devices = names.map(|name| dict([("uniqueName", s(name))]));
        let source = marshal_binary(&dict([("AVCaptureDevices", plist::Value::Array(devices.to_vec()))])).unwrap();
        let front = FRONT.replace("min_focus_d=5", "min_focus_d=0").replace("aperture=2.2", "aperture=2.0");
        for mask in 0u8..8 {
            let (ultra, three, five) = (mask & 1 != 0, mask & 2 != 0, mask & 4 != 0);
            let mut rows = vec![WIDE, front.as_str()];
            for (present, row) in [(ultra, ULTRA), (three, TELE3), (five, TELE5)] {
                if present {
                    rows.push(row);
                }
            }
            let lenses = parse_inventory(&rows.join("\n")).unwrap();
            let output = configure_camera_profile(&source, &lenses, "unknown").unwrap();
            assert_eq!(configure_camera_profile(&output, &lenses, "unknown").unwrap(), output);
            let profile = unmarshal(&output).unwrap();
            let devices = profile.as_dictionary().unwrap()["AVCaptureDevices"].as_array().unwrap();
            let find = |name: &str| {
                devices
                    .iter()
                    .filter_map(plist::Value::as_dictionary)
                    .find(|d| d["uniqueName"].as_string() == Some(name))
            };
            let front = find("Front Camera").unwrap();
            assert_eq!(front["hasAutoFocus"], b(false));
            assert_eq!(front["manualFocusSupported"], b(false));
            assert_eq!(front["iDroidLensProperties"].as_dictionary().unwrap()["LensFNumber"].as_real(), Some(2.0));
            assert_eq!(find("Back Dual Wide Camera").is_some(), ultra);
            assert_eq!(find("Back Dual Camera").is_some(), three || five);
            assert_eq!(find("Back Triple Camera").is_some(), ultra && (three || five));
            let tele = find("Back Telephoto Camera");
            assert_eq!(tele.is_some(), three || five);
            if let Some(tele) = tele {
                assert_eq!(tele["iDroidCameraRole"], int(if three { 4 } else { 5 }));
                assert_eq!(tele.contains_key("iDroidTele5LensProperties"), three && five);
            }
        }
    }

    #[test]
    fn samsung_roles_and_shared_telephoto_are_order_independent() {
        let lenses = parse_inventory(&[TELE5, WIDE, ULTRA, FRONT, TELE3].join("\r\n")).unwrap();
        assert_eq!(lenses.len(), 4);
        let back = &lenses["Back Camera"];
        assert_eq!((back.width, back.height), (4080, 3060));
        assert_eq!((back.pixel_size, back.focal_length, back.lens_f_number), (Some(2.4), Some(6.3), Some(1.7)));
        assert_eq!(back.equiv35_mm, Some(22.0));
        assert_eq!(back.minimum_focus_distance_mm, Some(100));
        assert_eq!(lenses["Front Camera"].minimum_focus_distance_mm, Some(200));
        assert_eq!(lenses["Back Ultra Wide Camera"].minimum_focus_distance_mm, Some(50));
        let tele = &lenses["Back Telephoto Camera"];
        let TelephotoRoute::Shared { five } = &tele.telephoto else { panic!("missing second telephoto") };
        assert_eq!((five.focal_length, five.lens_f_number), (Some(18.6), Some(3.4)));
        assert_eq!((five.width, five.height, five.minimum_focus_distance_mm), (4080, 3060, Some(800)));
        assert_eq!(
            (tele.width, tele.height, tele.focal_length, tele.minimum_focus_distance_mm),
            (4000, 3000, Some(7.9), Some(400))
        );
    }

    #[test]
    fn s26_display_stops_and_virtual_client_factors_do_not_replace_native_optics() {
        use crate::{
            camera::{configure_camera_profile, normalize_s26_ultra_stills},
            plistx::unmarshal,
        };
        let names =
            ["Back Camera", "Front Camera", "Back Ultra Wide Camera", "Back Telephoto Camera", "Back Triple Camera"];
        let src = stock_devices(&names);
        // Exercises the inventory record path, including two physical roles sharing one V54 tele port.
        let mut lenses = parse_inventory(&[TELE5, WIDE, ULTRA, FRONT, TELE3].join("\n")).unwrap();
        normalize_s26_ultra_stills(&mut lenses);
        for (model, s26) in [("SM-S948B", true), ("SM-S928B", false)] {
            let out = configure_camera_profile(&src, &lenses, model).unwrap();
            let tree = unmarshal(&out).unwrap();
            let device = |name: &str| named_device(&tree, name);
            let roles = |name: &str| device(name)["iDroidVideoModesByRole"].as_dictionary().unwrap();
            for (group, ids) in [
                ("Front Camera", &["2"][..]),
                ("Back Triple Camera", &["1", "3", "4", "5"][..]),
                ("Back Telephoto Camera", &["4", "5"][..]),
            ] {
                let rows = roles(group);
                assert_eq!(rows.len(), ids.len());
                for &id in ids {
                    let row = rows[id].as_dictionary().unwrap();
                    let (label, optical) = match id {
                        "1" | "2" => (1.0, 1.0),
                        "3" => (0.6, 14.0 / 22.0),
                        "4" => (3.0, 61.0 / 22.0),
                        "5" => (5.0, 113.0 / 22.0),
                        _ => unreachable!(),
                    };
                    assert_eq!(row.get("displayZoomFactor").and_then(plist::Value::as_real), s26.then_some(label));
                    assert_eq!(row["zoomFactor"].as_real(), Some(optical));
                }
            }
            let (ultra, tele) = if s26 { (0.6, 3.0) } else { (14.0 / 22.0, 61.0 / 22.0) };
            let triple = device("Back Triple Camera");
            for key in
                ["synchronizedStreamsClientBaseZoomFactorsByPortType", "synchronizedStreamsBaseZoomFactorOverrides"]
            {
                let group = triple[key].as_dictionary().unwrap();
                assert_eq!(group["PortTypeBackSuperWide"].as_real(), Some(1.0));
                assert_eq!(group["PortTypeBack"].as_real(), Some(1.0 / ultra));
                assert_eq!(group["PortTypeBackTelephoto"].as_real(), Some(tele / ultra));
            }
        }
    }

    #[test]
    fn s26_profile_publishes_oneui_35mm_equivalent_values() {
        use crate::camera::normalize_s26_ultra_stills;
        let mut lenses = parse_inventory(&[WIDE, FRONT, ULTRA, TELE3, TELE5].join("\n")).unwrap();
        normalize_s26_ultra_stills(&mut lenses);
        let optics = |name: &str| lenses[name].optics();
        let field = |name: &str| optics(name).as_dictionary().unwrap()["FocalLengthIn35mmFilm"].as_unsigned_integer();
        let short = |name: &str| optics(name).as_dictionary().unwrap()["FocalLenIn35mmFilm"].as_unsigned_integer();
        assert_eq!(field("Back Camera"), Some(23));
        assert_eq!(short("Back Camera"), Some(23));
        assert_eq!(field("Back Ultra Wide Camera"), Some(13));
        assert_eq!(field("Back Telephoto Camera"), Some(69));
        let TelephotoRoute::Shared { five } = &lenses["Back Telephoto Camera"].telephoto else {
            panic!("missing shared 5x lens");
        };
        assert_eq!(five.optics().as_dictionary().unwrap()["FocalLengthIn35mmFilm"].as_unsigned_integer(), Some(115));
        assert_eq!(five.optics().as_dictionary().unwrap()["FocalLenIn35mmFilm"].as_unsigned_integer(), Some(115));
    }

    #[test]
    fn subset_missing_optics_and_fixed_focus_are_preserved() {
        let wide = WIDE.replace("pixel_um=2.4", "pixel_um=0.6").replace("min_focus_d=10", "min_focus_d=-");
        let front = FRONT.replace("min_focus_d=5", "min_focus_d=0").replace("aperture=2.2", "aperture=-");
        let pair = format!("{wide}\n{front}");
        let lenses = parse_inventory(&pair).unwrap();
        assert_eq!(lenses.len(), 2);
        assert_eq!(lenses["Back Camera"].pixel_size, Some(0.6));
        assert_eq!(lenses["Back Camera"].has_auto_focus, None);
        assert_eq!(lenses["Front Camera"].has_auto_focus, Some(false));
        assert_eq!(lenses["Front Camera"].minimum_focus_distance_mm, None);
        assert_eq!(lenses["Front Camera"].lens_f_number, None);
        let tele = TELE5.replace("parent_hex=30", "parent_hex=3939");
        let lenses = parse_inventory(&format!("{pair}\n{tele}")).unwrap();
        assert_eq!(lenses.len(), 3);
        assert_eq!(lenses["Back Telephoto Camera"].minimum_focus_distance_mm, Some(800));
        assert!(matches!(lenses["Back Telephoto Camera"].telephoto, TelephotoRoute::FiveOnly));
    }

    #[test]
    fn rejects_incomplete_mixed_or_impossible_inventory() {
        let pair = format!("{WIDE}\n{FRONT}");
        for input in ["", WIDE, FRONT, "oneios-camera: ", "oneios-camera-v2"] {
            assert!(parse_inventory(input).is_err());
        }
        for (a, b) in [
            ("role=wide", "role=other"),
            ("role=front", "role=wide"),
            ("facing=back", "facing=front"),
            ("id_hex=30", "id_hex=31"),
            ("id_hex=30", "id_hex=00"),
            ("id_hex=30", "id_hex=f"),
            ("id_hex=30", "id_hex=ff"),
            ("id_hex=30", "id_hex=-"),
            ("id_hex=30", "id_hex=+1"),
            ("logical=1", "logical=2"),
            ("orientation=90", "orientation=45"),
            ("still_w=4080", "still_w=-"),
            ("still_w=4080", "still_w=4081"),
            ("still_h=3060", "still_h=3074"),
            ("still_w=4080", "still_w=4098"),
            ("still_h=3060", "still_h=0"),
            ("min_focus_d=10", "min_focus_d=-1"),
            ("min_focus_d=10", "min_focus_d=1e-30"),
            ("equiv35_mm=22", "equiv35_mm=NaN"),
            ("pixel_um=2.4", "pixel_um=0"),
            ("focal_mm=6.3", "focal_mm=inf"),
            ("aperture=1.7", "aperture=-2"),
            ("aperture=1.7", "aperture=1.7 aperture=2"),
            ("aperture=1.7", ""),
        ] {
            assert!(parse_inventory(&pair.replace(a, b)).is_err(), "accepted {b}");
        }
        for extra in [
            WIDE,
            "diagnostic",
            "oneios-camera: broken",
            &TELE3.replace("parent_hex=30", "parent_hex=36"),
            &TELE3.replace("parent_hex=30", "parent_hex=31"),
        ] {
            assert!(parse_inventory(&format!("{pair}\n{extra}")).is_err());
        }
        assert!(parse_inventory(&format!("{}\n{TELE3}", pair.replace("logical=1", "logical=0"))).is_err());
    }
}
