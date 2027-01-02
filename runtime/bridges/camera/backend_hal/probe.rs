// SPDX-License-Identifier: MIT
//! Opt-in camctl evidence only. No changes to the normal capture or mode-selection path.
use crate::meta::CamInfo;

/// Fail closed instead of relying on a default request if the zoom/crop
/// patch does not produce exactly the standard settings we need.
pub(super) fn logical_zoom_settings(base: &[u8], zoom: f32, array: [i32; 4]) -> Option<Vec<u8>> {
    use super::{patch_camera_metadata, MetaOverride, TAG_CONTROL_ZOOM_RATIO, TAG_SCALER_CROP_REGION};
    if !zoom.is_finite() || zoom <= 0. || array[2] <= 0 || array[3] <= 0 {
        return None;
    }
    let patched = patch_camera_metadata(
        base,
        &[MetaOverride::f32_val(TAG_CONTROL_ZOOM_RATIO, zoom), MetaOverride::i32s(TAG_SCALER_CROP_REGION, &array)],
    )?;
    logical_zoom_exact(&patched, zoom, array).then_some(patched)
}

pub(super) fn logical_zoom_exact(settings: &[u8], zoom: f32, array: [i32; 4]) -> bool {
    use super::{TAG_CONTROL_ZOOM_RATIO, TAG_SCALER_CROP_REGION};
    use crate::meta::{find, CAM_META_FLOAT, CAM_META_INT32};
    let Ok(ratio) = find(settings, TAG_CONTROL_ZOOM_RATIO) else { return false };
    let Ok(crop) = find(settings, TAG_SCALER_CROP_REGION) else { return false };
    ratio.ty == CAM_META_FLOAT
        && ratio.count == 1
        && ratio.f32_at(0) == zoom
        && crop.ty == CAM_META_INT32
        && crop.count == 4
        && (0..4).all(|i| crop.i32_at(i) == array[i])
}

/// Known physical members of this logical camera, from its own ID list, with independent
/// characteristics when available. A camera ID is local to the device; never infer a lens from its number.
pub(super) type Members = Vec<(String, String, Option<Optics>)>;
#[derive(Clone, Copy)]
pub(super) struct Optics(i32, f32, f32);
impl Optics {
    pub(super) fn of(c: &CamInfo) -> Option<Self> {
        (!c.logical && c.focal_mm.is_finite() && c.equiv35.is_finite() && c.focal_mm > 0. && c.equiv35 > 0.)
            .then_some(Self(c.facing, c.focal_mm, c.equiv35))
    }
    pub(super) fn matches(self, wanted: &CamInfo) -> bool {
        // Both native focal length AND field of view must agree with the wanted logical camera's
        // nominal optics. No guesses based on a zoom ratio or the order of HAL camera IDs.
        self.0 == wanted.facing && (self.1 - wanted.focal_mm).abs() <= 0.05 && (self.2 - wanted.equiv35).abs() <= 0.5
    }
}

#[derive(Debug, PartialEq)]
pub(super) enum Route {
    Direct,
    Bound,
    Logical(String),
}

pub(super) fn route(c: &CamInfo, binding_required: bool, members: &Members) -> Option<Route> {
    if !c.parent.is_empty() {
        // The actual configureStreams reply must have been required to echo the physical ID,
        // and fixed-video mode may not retry with a logical (unbound) stream.
        return (binding_required && !c.logical).then_some(Route::Bound);
    }
    if !c.logical {
        return Some(Route::Direct);
    }
    let mut matches =
        members.iter().filter(|(parent, _, optics)| parent == &c.id && optics.is_some_and(|optics| optics.matches(c)));
    let (_, id, _) = matches.next()?;
    (!id.is_empty() && matches.next().is_none()).then(|| Route::Logical(id.clone()))
}

#[derive(Clone, Copy, Default)]
struct Frame {
    number: Option<u32>,
    shutter: u64,
    matched: bool,
    invalid_shutter: bool,
    invalid_physical: bool,
}
#[derive(Debug, PartialEq)]
pub(super) enum Verdict {
    Verified,
    AwaitingPhysical(usize),
    Rejected(&'static str),
}

/// Probe lasts at most 15 s but retains only the last 256 frames. Never keep images or HAL
/// metadata. Out-of-order callbacks are correlated by the HAL frame number, not by arrival time.
pub(super) struct Audit {
    route: Route,
    recent: [Frame; 256],
}
impl Audit {
    pub(super) fn new(route: Route) -> Self {
        Self { route, recent: [Frame::default(); 256] }
    }
    fn frame(&mut self, number: u32) -> &mut Frame {
        let slot = &mut self.recent[number as usize % 256];
        if slot.number != Some(number) {
            *slot = Frame { number: Some(number), ..Frame::default() };
        }
        slot
    }
    pub(super) fn shutter(&mut self, number: u32, ns: u64) {
        let f = self.frame(number);
        f.invalid_shutter |= ns == 0 || ns > i64::MAX as u64 || (f.shutter != 0 && f.shutter != ns);
        f.shutter = ns;
    }
    pub(super) fn active(&mut self, number: u32, physical_result: Option<&str>, metadata: &[u8]) {
        let Route::Logical(wanted) = &self.route else { return };
        if physical_result.is_some() {
            return;
        }
        // Camera3 partial metadata must report a key in only one partial result.
        // We require the active-ID tag for each sampled frame, and reject any
        // malformed or conflicting tag observed during the bounded audit.
        let matched = match super::active_physical_id(metadata) {
            Ok(id) => id == wanted,
            Err(crate::meta::MetaError::NotFound) => return,
            Err(crate::meta::MetaError::Invalid) => false,
        };
        let f = self.frame(number);
        f.matched |= matched;
        f.invalid_physical |= !matched;
    }
    pub(super) fn verdict(&self, timestamps: &[u64]) -> Verdict {
        if !(60..=120).contains(&timestamps.len()) || timestamps[0] == 0 {
            return Verdict::Rejected("invalid HAL probe sample count or first timestamp");
        }
        let mut candidates = self.recent.iter().filter(|f| f.shutter == timestamps[0]);
        let Some(first) = candidates.next().and_then(|f| f.number) else {
            return Verdict::Rejected("first returned PTS absent from HAL SHUTTER audit");
        };
        if candidates.next().is_some() {
            return Verdict::Rejected("ambiguous first HAL SHUTTER timestamp");
        }
        let mut missing = 0;
        for (offset, &ns) in timestamps.iter().enumerate() {
            let Some(number) = first.checked_add(offset as u32) else {
                return Verdict::Rejected("HAL SHUTTER counter wrapped during probe");
            };
            let f = &self.recent[number as usize % 256];
            if f.number != Some(number) || ns == 0 || f.shutter != ns || f.invalid_shutter {
                return Verdict::Rejected("missing, non-contiguous or conflicting HAL SHUTTER for returned frame");
            }
            if f.invalid_physical {
                return Verdict::Rejected("conflicting or malformed active physical ID for sampled frame");
            }
            if matches!(self.route, Route::Logical(_)) && !f.matched {
                missing += 1;
            }
        }
        if missing == 0 {
            Verdict::Verified
        } else {
            Verdict::AwaitingPhysical(missing)
        }
    }
    #[cfg(test)]
    fn verifies(&self, timestamps: &[u64]) -> bool {
        self.verdict(timestamps) == Verdict::Verified
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend_hal::TAG_LOGICAL_MULTI_CAMERA_ACTIVE_PHYSICAL_ID as ACTIVE;
    use crate::meta::tests::Builder;
    fn active(id: &[u8]) -> Vec<u8> {
        Builder::new().bytes(ACTIVE, id).finish()
    }
    fn times() -> Vec<u64> {
        (1..=60).map(|i| i * 16_666_667).collect()
    }
    #[test]
    fn logical_needs_calibrated_selected_member_not_nearest_or_unrelated_device() {
        let cam = CamInfo {
            id: "parent".into(),
            logical: true,
            facing: 1,
            focal_mm: 6.5,
            equiv35: 23.,
            ..CamInfo::default()
        };
        assert!(Optics::of(&cam).is_none());
        assert!(Optics::of(&CamInfo { logical: false, ..cam.clone() }).is_some());
        let mut members = vec![
            ("other-parent".into(), "unrelated".into(), Some(Optics(1, 6.5, 23.))),
            ("parent".into(), "tele".into(), Some(Optics(1, 6.5, 65.))),
        ];
        assert_eq!(route(&cam, false, &members), None);
        members.push(("parent".into(), "wide".into(), Some(Optics(1, 6.5, 23.))));
        assert_eq!(route(&cam, false, &members), Some(Route::Logical("wide".into())));
        members.push(("parent".into(), "ambiguous".into(), Some(Optics(1, 6.5, 23.))));
        assert_eq!(route(&cam, false, &members), None);
        let bound = CamInfo { parent: "parent".into(), ..CamInfo::default() };
        assert_eq!(route(&bound, false, &members), None);
        assert_eq!(route(&bound, true, &members), Some(Route::Bound));
    }
    #[test]
    fn logical_zoom_patch_is_exact_and_has_no_digital_crop_fallback() {
        use super::super::{TAG_CONTROL_ZOOM_RATIO, TAG_SCALER_CROP_REGION};
        use crate::meta::find;
        let base = Builder::new()
            .f32s(TAG_CONTROL_ZOOM_RATIO, &[1.0])
            .i32s(TAG_SCALER_CROP_REGION, &[0, 0, 2000, 1500])
            .finish();
        let full = [0, 0, 4000, 3000];
        let patched = logical_zoom_settings(&base, 2.95, full).unwrap();
        assert_eq!(find(&patched, TAG_CONTROL_ZOOM_RATIO).unwrap().f32_at(0), 2.95);
        assert_eq!(find(&patched, TAG_SCALER_CROP_REGION).unwrap().i32_at(2), 4000);
        for zoom in [0.6, 1., 2., 3., 5.] {
            assert!(logical_zoom_exact(&logical_zoom_settings(&base, zoom, full).unwrap(), zoom, full));
        }
        assert!(logical_zoom_settings(&base, f32::NAN, full).is_none());
        assert!(logical_zoom_settings(&base, 3.0, [0; 4]).is_none());
        assert!(logical_zoom_settings(&[], 3.0, full).is_none());
    }

    #[test]
    fn logical_probe_requires_the_actual_wide_or_tele_member_on_every_sample() {
        let ns = times();
        for (member, wrong, reverse) in [("wide", b"tele\0".as_slice(), true), ("tele3", b"wide\0", false)] {
            let good = active(format!("{member}\0").as_bytes());
            let mut audit = Audit::new(Route::Logical(member.into()));
            for (i, &stamp) in ns.iter().enumerate() {
                audit.shutter(i as u32, stamp);
                // Physical child metadata alone proves neither lens was active.
                audit.active(i as u32, Some(member), &good);
            }
            assert_eq!(audit.verdict(&ns), Verdict::AwaitingPhysical(ns.len()));
            for i in (0..59).map(|i| if reverse { 58 - i } else { i }) {
                audit.active(i, None, &good);
            }
            assert_eq!(audit.verdict(&ns), Verdict::AwaitingPhysical(1));
            audit.active(59, None, &good);
            assert_eq!(audit.verdict(&ns), Verdict::Verified);
            audit.active(45, None, &active(wrong));
            assert!(matches!(audit.verdict(&ns), Verdict::Rejected(_)));
            audit.active(45, None, &good);
            assert!(!audit.verifies(&ns));
        }
    }

    #[test]
    fn bound_uses_its_own_binding_not_logical_primary_and_rejects_missing_frames() {
        let ns = times();
        let mut audit = Audit::new(Route::Bound);
        for (i, &ts) in ns.iter().enumerate() {
            audit.shutter(100 + i as u32, ts);
        }
        audit.active(100, None, &active(b"other\0"));
        assert!(audit.verifies(&ns));
        audit.shutter(140, ns[40] + 1);
        assert!(!audit.verifies(&ns));
        let mut missed = Audit::new(Route::Direct);
        for (i, &ts) in ns.iter().enumerate() {
            missed.shutter(i as u32 + u32::from(i >= 12), ts);
        }
        assert!(!missed.verifies(&ns));
    }
}
