// SPDX-License-Identifier: GPL-3.0-or-later
//! The iKernel provider delivers a processed 8-bit bi-planar still to Fig.
//! Android's optional calibrated Bayer frame is a *source* for that still, not
//! an Apple sensor RAW output, ProRAW stream, or app-visible DNG.

use plist::{Dictionary, Value};

const RAW_OUTPUT_FLAGS: &[&str] =
    &["RAWCaptureSupported", "ProRAWSupported", "AppleProRAWSupported", "sensorRawStillImageOutputEnabled"];

// These are Apple capture-mode flags, not the Android Bayer sensor's optical
// metadata. The S26 path currently delivers at most 4096x3072 processed pixels.
const QUADRA_OUTPUT_FLAGS: &[&str] =
    &["QuadraSupported", "QuadraHighResolutionStillImageCaptureEnabled", "UltraHighResolutionZeroShutterLagSupported"];

/// The *guest output*, not a module's native/marketing resolution. If a future
/// port selects a larger still, do not use this workaround for its profile.
pub(super) fn fits_processed_still(lens: &super::CameraLens) -> bool {
    (1..=4096).contains(&lens.width)
        && (1..=3072).contains(&lens.height)
        && match &lens.telephoto {
            super::TelephotoRoute::Shared { five } => fits_processed_still(five),
            _ => true,
        }
}

pub(super) fn describe_processed_still(settings: &mut Dictionary, bounded_s26: bool) {
    // Set these at common/device roots, even if firmware omitted a value or
    // inherited it from an Apple deviceInfoBase. Fig's passive RAW-pool keys
    // are a separate compatibility contract; do not strip those here.
    fn clear_flags(settings: &mut Dictionary, flags: &[&str]) {
        for &key in flags {
            settings.insert(key.into(), Value::Boolean(false));
        }
        clear_inherited_flags(settings, flags);
    }
    clear_flags(settings, RAW_OUTPUT_FLAGS);
    if bounded_s26 {
        clear_flags(settings, QUADRA_OUTPUT_FLAGS);
    }
}

fn clear_inherited_flags(settings: &mut Dictionary, flags: &[&str]) {
    for (key, value) in settings.iter_mut() {
        if flags.contains(&key.as_str()) {
            *value = Value::Boolean(false);
        } else if !key.starts_with("iDroid") {
            clear_child_overrides(value, flags);
        }
    }
}

fn clear_child_overrides(value: &mut Value, flags: &[&str]) {
    match value {
        Value::Dictionary(dict) => clear_inherited_flags(dict, flags),
        Value::Array(entries) => entries.iter_mut().for_each(|entry| clear_child_overrides(entry, flags)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::{configure_camera_profile_with_input, CameraLens, CameraMicrophone};
    use crate::plistx::{b, dict, int, marshal_binary, s, unmarshal};
    use std::collections::HashMap;

    #[test]
    fn quadra_policy_is_scoped_to_verified_processed_geometry_including_shared_tele() {
        let bounded = CameraLens { width: 4096, height: 3072, ..Default::default() };
        let large = CameraLens { width: 8000, height: 6000, ..Default::default() };
        assert!(fits_processed_still(&bounded));
        assert!(!fits_processed_still(&CameraLens::default()));
        assert!(!fits_processed_still(&large));
        assert!(!fits_processed_still(&CameraLens {
            telephoto: super::super::TelephotoRoute::Shared { five: Box::new(large) },
            ..bounded
        }));
        let mut other = Dictionary::new();
        describe_processed_still(&mut other, false);
        assert!(QUADRA_OUTPUT_FLAGS.iter().all(|key| !other.contains_key(*key)));
    }

    #[test]
    fn processed_still_contract_is_explicit_for_every_port_without_overwriting_optics_or_audio() {
        let fixture = dict([
            ("AVCaptureDeviceCommonSettings", dict([("HasFlash", b(true))])),
            (
                "AVCaptureDevices",
                Value::Array(vec![
                    dict([("uniqueName", s("Back Camera"))]),
                    dict([("uniqueName", s("Back Ultra Wide Camera"))]),
                    dict([
                        ("uniqueName", s("Back Dual Wide Camera")),
                        (
                            "InheritedOverrides",
                            Value::Array(vec![Value::Array(vec![dict([
                                ("RAWCaptureSupported", b(true)),
                                ("AppleProRAWSupported", b(true)),
                                ("QuadraHighResolutionStillImageCaptureEnabled", b(true)),
                                ("CalibratedValue", int(17)),
                            ])])]),
                        ),
                    ]),
                    dict([("uniqueName", s("Microphone")), ("audioSource", s("mic"))]),
                ]),
            ),
        ]);
        let lens = CameraLens { width: 1440, height: 1080, focal_length: Some(6.3), ..Default::default() };
        let lenses = HashMap::from([("Back Camera".into(), lens.clone()), ("Back Ultra Wide Camera".into(), lens)]);
        let transform = |source: &[u8]| {
            configure_camera_profile_with_input(source, &lenses, "SM-S948B", CameraMicrophone::IDroidPcm).unwrap()
        };
        let bytes = transform(&marshal_binary(&fixture).unwrap());
        let tree = unmarshal(&bytes).unwrap();
        let root = tree.as_dictionary().unwrap();
        let common = root["AVCaptureDeviceCommonSettings"].as_dictionary().unwrap();
        let assert_processed = |d: &Dictionary| {
            for &key in RAW_OUTPUT_FLAGS.iter().chain(QUADRA_OUTPUT_FLAGS) {
                assert_eq!(d.get(key).and_then(Value::as_boolean), Some(false), "{key}");
            }
        };
        assert_processed(common);
        assert_eq!(common["HasFlash"].as_boolean(), Some(true));
        let devices = root["AVCaptureDevices"].as_array().unwrap();
        assert_eq!(devices.len(), 4);
        for device in devices {
            let d = device.as_dictionary().unwrap();
            match d["uniqueName"].as_string().unwrap() {
                "Microphone" => {
                    assert_eq!(d.len(), 2);
                    assert_eq!(d["audioSource"].as_string(), Some("mic"));
                }
                "Back Dual Wide Camera" => {
                    assert_processed(d);
                    let nested = &d["InheritedOverrides"].as_array().unwrap()[0].as_array().unwrap()[0];
                    let overrides = nested.as_dictionary().unwrap();
                    assert_eq!(overrides.len(), 4);
                    assert_eq!(overrides["QuadraHighResolutionStillImageCaptureEnabled"].as_boolean(), Some(false));
                    assert_eq!(overrides["RAWCaptureSupported"].as_boolean(), Some(false));
                    assert_eq!(overrides["AppleProRAWSupported"].as_boolean(), Some(false));
                    assert_eq!(overrides["CalibratedValue"].as_signed_integer(), Some(17));
                }
                _ => {
                    assert_processed(d);
                    let optics = d["iDroidLensProperties"].as_dictionary().unwrap();
                    assert_eq!(optics["FocalLength"].as_real(), Some(6.3));
                    assert!(!optics.contains_key("RAWCaptureSupported"));
                }
            }
        }
        assert_eq!(bytes, transform(&bytes));
    }
}
