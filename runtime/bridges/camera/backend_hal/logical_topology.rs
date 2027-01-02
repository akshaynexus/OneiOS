// SPDX-License-Identifier: MIT
//! The AIDL provider's logical parents are a graph, not another list of independently openable cameras.
//! Member IDs are meaningful only relative to the parent that declared them. Do not mutate or deduplicate
//! the legacy role inventory to express these edges. A static candidate is eligibility to try one
//! unbound logical output, NOT evidence of a delivered physical lens, recording mode or frame cadence.
use super::{TAG_CONTROL_ZOOM_RATIO, TAG_LOGICAL_MULTI_CAMERA_ACTIVE_PHYSICAL_ID, TAG_SCALER_CROP_REGION};
use crate::meta::{
    find, CamInfo, CAM_MAX_LIST, CAM_META_BYTE, CAM_META_INT32, CAM_TAG_ACTIVE_ARRAY_SIZE, CAM_TAG_AE_TARGET_FPS_RANGE,
    CAM_TAG_LOGICAL_MULTI_CAMERA_PHYSICAL_IDS,
};
use crate::proto::{Role, OC_FACING_BACK};

const AVAILABLE_RESULT_KEYS: u32 = 0xc000e;
const ROLES: [Role; 4] = [Role::Wide, Role::Ultrawide, Role::Tele3, Role::Tele5];

// The legacy inventory projects camera IDs onto char[32]. The logical graph must never identify
// members by that lossy projection. Reject the whole list on truncation, ambiguity or malformed data.
pub(super) fn representable_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 31 && !id.as_bytes().contains(&0)
}

fn physical_ids(metadata: &[u8]) -> Option<Vec<String>> {
    let e = find(metadata, CAM_TAG_LOGICAL_MULTI_CAMERA_PHYSICAL_IDS).ok()?;
    if e.ty != CAM_META_BYTE || e.data.len() > CAM_MAX_LIST * 32 {
        return None;
    }
    let list = e.data.strip_suffix(&[0])?;
    let mut ids = Vec::new();
    for bytes in list.split(|&b| b == 0) {
        let id = std::str::from_utf8(bytes).ok()?;
        if !representable_id(id) || ids.len() == CAM_MAX_LIST || ids.iter().any(|v: &String| v == id) {
            return None;
        }
        ids.push(id.to_owned());
    }
    Some(ids)
}

fn calibrated(c: &CamInfo) -> bool {
    c.facing == OC_FACING_BACK
        && [c.focal_mm, c.equiv35, c.physical_w, c.physical_h].into_iter().all(|v| v.is_finite() && v > 0.)
}

fn same_optics(c: &CamInfo, d: &CamInfo) -> bool {
    calibrated(c) && calibrated(d) && (c.focal_mm - d.focal_mm).abs() <= 0.05 && (c.equiv35 - d.equiv35).abs() <= 0.5
}

struct Parent {
    camera: CamInfo,
    // Keep unresolved entries: an incomplete or ambiguous group must not become a valid quad.
    members: Vec<(String, Option<Role>)>,
}

#[derive(Default)]
pub(super) struct LogicalGroups(Vec<Parent>);

impl LogicalGroups {
    /// Called only for a logical device enumerated on the currently connected provider.
    pub(super) fn add_parent(&mut self, c: &CamInfo, meta: &[u8]) {
        if !c.logical
            || !c.parent.is_empty()
            || !calibrated(c)
            || c.natural_role() != Role::Wide
            || c.active_array[2] <= 0
            || c.active_array[3] <= 0
            || !c
                .zoom_range
                .is_some_and(|(lo, hi)| lo.is_finite() && lo > 0. && lo <= 0.6 && hi.is_finite() && hi >= 5.)
            || [CAM_TAG_AE_TARGET_FPS_RANGE, TAG_CONTROL_ZOOM_RATIO, TAG_SCALER_CROP_REGION]
                .into_iter()
                .any(|k| c.modes.has_request_key(k) != Some(true))
        {
            return;
        }
        // CamInfo has a pixel-array fallback for old devices; don't apply it as the full crop for a logical group.
        let Ok(array) = find(meta, CAM_TAG_ACTIVE_ARRAY_SIZE) else { return };
        if array.ty != CAM_META_INT32 || array.count != 4 || (0..4).any(|i| array.i32_at(i) != c.active_array[i]) {
            return;
        }
        let Ok(keys) = find(meta, AVAILABLE_RESULT_KEYS) else { return };
        if keys.ty != CAM_META_INT32
            || !(0..keys.count as usize).any(|i| keys.i32_at(i) as u32 == TAG_LOGICAL_MULTI_CAMERA_ACTIVE_PHYSICAL_ID)
        {
            return;
        }
        let Some(ids) = physical_ids(meta) else { return };
        // This lane currently handles exactly the four independently identifiable rear color lenses.
        // Extra/unknown members have no wire role and can become active; keep the existing path there.
        if ids.len() != ROLES.len() {
            return;
        }
        self.0.push(Parent { camera: c.clone(), members: ids.into_iter().map(|id| (id, None)).collect() });
    }

    pub(super) fn has_edge(&self, parent: &str, id: &str) -> bool {
        self.0.iter().any(|p| p.camera.id == parent && p.members.iter().any(|(m, _)| m == id))
    }

    /// A standalone member's own camera characteristics, or the physical characteristics explicitly
    /// requested from THIS parent. A logical ID (even when equal to a member) is not a physical lens.
    pub(super) fn observe(&mut self, parent: &str, member: &CamInfo) {
        if member.logical || !calibrated(member) || (!member.parent.is_empty() && member.parent != parent) {
            return;
        }
        let Some(p) = self.0.iter_mut().find(|p| p.camera.id == parent) else { return };
        let Some((_, slot)) = p.members.iter_mut().find(|(id, _)| *id == member.id) else { return };
        let ratio = member.equiv35 / p.camera.equiv35;
        let role = member.natural_role();
        // Preserve the public S26 Ultra stops, but identify the optics from focal length AND sensor
        // diagonal. A 2x-only lens isn't a Tele3 merely because our legacy bucket calls it one.
        let nominal = match role {
            Role::Wide if same_optics(member, &p.camera) => 1.0,
            Role::Ultrawide => 0.6,
            Role::Tele3 => 3.0,
            Role::Tele5 => 5.0,
            _ => return,
        };
        if !(nominal * 0.8..=nominal * 1.2).contains(&ratio) {
            return;
        }
        *slot = Some(role);
    }

    /// Exact group mode and member IDs. Prefer the requested logical parent, otherwise only its own
    /// declared Wide member, never an unrelated camera with similar optics or the same numeric alias.
    /// Enumeration order breaks ties for a standalone Wide explicitly belonging to multiple parents.
    pub(super) fn candidate(
        &self,
        requested: &CamInfo,
        w: i32,
        h: i32,
        fps: i32,
    ) -> Option<(CamInfo, Vec<(String, Role)>)> {
        self.candidate_where(requested, |c| c.logical_fixed_video_request(w, h, fps))
    }

    /// Look up the calibrated parent/member identities independently of any media mode. The
    /// caller must verify its exact stream combination separately; identity alone is not support.
    pub(super) fn candidate_where(
        &self,
        requested: &CamInfo,
        accepts: impl Fn(&CamInfo) -> bool,
    ) -> Option<(CamInfo, Vec<(String, Role)>)> {
        if requested.role != Role::Wide || !calibrated(requested) || requested.natural_role() != Role::Wide {
            return None;
        }
        for p in &self.0 {
            let c = &p.camera;
            let anchor = if requested.logical {
                requested.parent.is_empty() && requested.id == c.id
            } else {
                (requested.parent.is_empty() || requested.parent == c.id)
                    && p.members.iter().any(|(id, lens)| id == &requested.id && *lens == Some(Role::Wide))
            };
            if !anchor || !same_optics(requested, c) || !accepts(c) {
                continue;
            }
            if let Some(group) = Self::resolved(p) {
                return Some(group);
            }
        }
        None
    }

    /// Diagnostic-only enumeration: a different logical namespace can expose the
    /// same set of optical roles as the preferred Wide camera. Keep these options
    /// separate; never join member IDs across parents or try an unlisted ID.
    pub(super) fn diagnostic_candidates(
        &self,
        accepts: impl Fn(&CamInfo) -> bool,
    ) -> Vec<(CamInfo, Vec<(String, Role)>)> {
        self.0
            .iter()
            .filter(|p| self.0.iter().filter(|other| other.camera.id == p.camera.id).count() == 1)
            .filter_map(|p| Self::diagnostic_resolved(p, &accepts))
            .collect()
    }

    /// Select one enumerated, complete and mode-eligible parent by its exact
    /// provider ID. No fallback to the production Wide anchor or the first
    /// candidate on rejection; this is only eligibility for a new live probe.
    pub(super) fn diagnostic_candidate(
        &self,
        parent_id: &str,
        accepts: impl Fn(&CamInfo) -> bool,
    ) -> Option<(CamInfo, Vec<(String, Role)>)> {
        if !representable_id(parent_id) {
            return None;
        }
        let mut exact = self.0.iter().filter(|p| p.camera.id == parent_id);
        let p = exact.next()?;
        if exact.next().is_some() {
            return None;
        }
        Self::diagnostic_resolved(p, &accepts)
    }

    fn diagnostic_resolved(p: &Parent, accepts: &impl Fn(&CamInfo) -> bool) -> Option<(CamInfo, Vec<(String, Role)>)> {
        let c = &p.camera;
        if !representable_id(&c.id)
            || !c.logical
            || !c.parent.is_empty()
            || !calibrated(c)
            || c.natural_role() != Role::Wide
            || !accepts(c)
            || p.members.len() != ROLES.len()
        {
            return None;
        }
        Self::resolved(p)
    }

    fn resolved(p: &Parent) -> Option<(CamInfo, Vec<(String, Role)>)> {
        if ROLES.iter().any(|role| p.members.iter().filter(|(_, lens)| lens.as_ref() == Some(role)).count() != 1) {
            return None;
        }
        let mut camera = p.camera.clone();
        camera.role = Role::Wide;
        Some((camera, p.members.iter().filter_map(|(id, l)| l.map(|role| (id.clone(), role))).collect()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meta::tests::Builder;
    use crate::meta::{
        CAM_TAG_AE_AVAILABLE_FPS_RANGES, CAM_TAG_AVAILABLE_REQUEST_KEYS, CAM_TAG_CAPABILITIES,
        CAM_TAG_CONTROL_ZOOM_RATIO_RANGE, CAM_TAG_FOCAL_LENGTHS, CAM_TAG_LENS_FACING, CAM_TAG_PHYSICAL_SIZE,
        CAM_TAG_SCALER_AVAILABLE_MIN_FRAME_DURATIONS, CAM_TAG_STREAM_CONFIGURATIONS, CAPABILITY_LOGICAL_MULTI_CAMERA,
    };

    // Physical optical calibration from the S26U stock dump, not IDs used for routing.
    fn lens(id: &str, parent: &str, role: Role) -> CamInfo {
        let (f, size) = match role {
            Role::Ultrawide => (2.2, [5.712, 4.284]),
            Role::Wide => (6.5, [9.792, 7.344]),
            Role::Tele3 => (7., [3.648, 2.736]),
            Role::Tele5 => (18.6, [5.712, 4.284]),
            _ => panic!(),
        };
        let mut meta = Builder::new();
        meta.bytes(CAM_TAG_LENS_FACING, &[OC_FACING_BACK as u8])
            .f32s(CAM_TAG_FOCAL_LENGTHS, &[f])
            .f32s(CAM_TAG_PHYSICAL_SIZE, &size);
        let mut c = CamInfo::named(id, parent);
        c.read(&meta.finish()[..]);
        c
    }

    // Represent the same two independent logical devices, one with hidden members, the other with
    // individually listed members. Construct the real Android metadata bytes used by list().
    fn group(graph: &mut LogicalGroups, parent: &str, ids: &[&str; 4], standalone: bool) -> CamInfo {
        let mut m = Builder::new();
        let ids_bytes: Vec<u8> = ids.iter().flat_map(|s| s.bytes().chain(std::iter::once(0))).collect();
        m.bytes(CAM_TAG_LENS_FACING, &[OC_FACING_BACK as u8])
            .f32s(CAM_TAG_FOCAL_LENGTHS, &[6.5])
            .f32s(CAM_TAG_PHYSICAL_SIZE, &[9.792, 7.344])
            .bytes(CAM_TAG_CAPABILITIES, &[CAPABILITY_LOGICAL_MULTI_CAMERA])
            .i32s(CAM_TAG_ACTIVE_ARRAY_SIZE, &[0, 0, 4080, 3060])
            .i32s(CAM_TAG_AE_AVAILABLE_FPS_RANGES, &[24, 24, 30, 30, 60, 60])
            .f32s(CAM_TAG_CONTROL_ZOOM_RATIO_RANGE, &[0.6, 10.])
            .bytes(CAM_TAG_LOGICAL_MULTI_CAMERA_PHYSICAL_IDS, &ids_bytes)
            .i32s(AVAILABLE_RESULT_KEYS, &[TAG_LOGICAL_MULTI_CAMERA_ACTIVE_PHYSICAL_ID as i32])
            .i32s(
                CAM_TAG_AVAILABLE_REQUEST_KEYS,
                &[CAM_TAG_AE_TARGET_FPS_RANGE as i32, TAG_CONTROL_ZOOM_RATIO as i32, TAG_SCALER_CROP_REGION as i32],
            )
            .i32s(CAM_TAG_STREAM_CONFIGURATIONS, &[35, 3840, 2160, 0, 35, 1920, 1080, 0, 34, 3840, 2160, 0])
            .i64s(
                CAM_TAG_SCALER_AVAILABLE_MIN_FRAME_DURATIONS,
                &[35, 3840, 2160, 33333333, 35, 1920, 1080, 16666667, 34, 3840, 2160, 33333333],
            );
        let meta = m.finish();
        let mut c = CamInfo::named(parent, "");
        c.read(&meta[..]);
        graph.add_parent(&c, &meta);
        for (&id, role) in ids.iter().zip(ROLES) {
            assert!(graph.has_edge(parent, id));
            graph.observe(parent, &lens(id, if standalone { "" } else { parent }, role));
        }
        c.role = Role::Wide;
        c
    }

    fn target(c: &CamInfo, id: &str, p: &str) -> CamInfo {
        let mut t = lens(id, p, Role::Wide);
        t.role = c.role;
        t
    }

    #[test]
    fn standalone_and_hidden_members_survive_flat_role_dedup_and_route_by_parent() {
        let mut g = LogicalGroups::default();
        let public = group(&mut g, "public", &["wide", "u", "t", "long"], false);
        let vendor = group(&mut g, "second", &["56", "58", "52", "54"], true);
        let (p, m) = g.candidate(&target(&vendor, "56", ""), 3840, 2160, 30).unwrap();
        assert_eq!(p.id, "second");
        assert_eq!(p.role, Role::Wide);
        assert!(p.parent.is_empty() && p.logical);
        assert_eq!(m.len(), 4);
        assert!(m.contains(&("52".to_owned(), Role::Tele3)));
        assert!(!m.iter().any(|(id, _)| id == "t"));
        assert_eq!(g.candidate(&public, 1920, 1080, 60).unwrap().0.id, "public");
        assert_eq!(g.candidate(&target(&public, "wide", "public"), 3840, 2160, 24).unwrap().0.id, "public");
        assert!(g.candidate(&target(&public, "wide", "wrong-parent"), 3840, 2160, 24).is_none());
        assert!(g.candidate(&target(&public, "unknown", ""), 3840, 2160, 30).is_none());
        // A separately advertised 60-60 AE and a PRIVATE output are not a YUV UHD60 mode.
        assert!(g.candidate(&public, 3840, 2160, 60).is_none());
        assert!(g.candidate(&vendor, 3840, 2160, 60).is_none());
        assert!(g.candidate(&public, 1920, 1080, 120).is_none());
    }

    #[test]
    fn two_parents_can_share_an_id_without_sharing_its_optics() {
        let mut g = LogicalGroups::default();
        let public = group(&mut g, "public", &["w", "u", "shared", "l"], false);
        let vendor = group(&mut g, "second", &["x", "y", "z", "shared"], false);
        assert!(g.candidate(&public, 3840, 2160, 30).unwrap().1.contains(&("shared".to_owned(), Role::Tele3)));
        assert!(g.candidate(&vendor, 3840, 2160, 30).unwrap().1.contains(&("shared".to_owned(), Role::Tele5)));
    }

    #[test]
    fn ambiguous_roles_incomplete_identity_and_conflicting_durations_are_not_support() {
        let mut g = LogicalGroups::default();
        let c = group(&mut g, "parent", &["w", "u", "t", "l"], true);
        g.0[0].members[3].1 = None;
        let mut overwritten = lens("l", "other", Role::Tele5);
        g.observe("parent", &overwritten);
        overwritten.parent.clear();
        overwritten.logical = true;
        g.observe("parent", &overwritten);
        assert!(g.candidate(&c, 1920, 1080, 60).is_none());
        g.observe("parent", &lens("l", "", Role::Tele3));
        assert!(g.candidate(&c, 1920, 1080, 60).is_none());
        g.observe("parent", &lens("l", "", Role::Tele5));
        assert!(g.candidate(&c, 1920, 1080, 60).is_some());
        // Exact duration absent/conflicting even though the ordinary inventory still has a row.
        g.0[0].camera.modes.logical_yuv_min_ns[1] = None;
        assert!(g.candidate(&c, 1920, 1080, 60).is_none());
        let mut front = c.clone();
        front.role = Role::Front;
        assert!(g.candidate(&front, 3840, 2160, 30).is_none());
        let mut unrelated = c;
        unrelated.focal_mm = 3.;
        assert!(g.candidate(&unrelated, 3840, 2160, 30).is_none());
    }

    #[test]
    fn alternate_diagnostic_parent_is_exact_and_does_not_change_the_production_anchor() {
        let mut graph = LogicalGroups::default();
        let chosen = group(&mut graph, "first", &["wa", "ua", "ta", "la"], false);
        let _alternate = group(&mut graph, "second", &["wb", "ub", "tb", "lb"], false);
        let pairs = graph.diagnostic_candidates(|c| c.logical_fixed_video_request(3840, 2160, 30));
        assert_eq!(pairs.iter().map(|(parent, _)| parent.id.as_str()).collect::<Vec<_>>(), ["first", "second"]);
        let alternate = graph.diagnostic_candidate("second", |_| true).unwrap();
        assert_eq!(alternate.0.id, "second");
        assert_eq!(alternate.0.role, Role::Wide);
        assert!(alternate.0.parent.is_empty());
        assert!(alternate.1.contains(&("wb".to_owned(), Role::Wide)));
        assert!(alternate.1.contains(&("tb".to_owned(), Role::Tele3)));
        assert!(!alternate.1.iter().any(|(id, _)| id == "wa" || id == "ta"));
        assert_eq!(graph.candidate(&chosen, 3840, 2160, 30).unwrap().0.id, "first");
        for wrong in ["", "SECOND", "wb", "hidden-20", "second\0", "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx"] {
            assert!(graph.diagnostic_candidate(wrong, |_| true).is_none(), "invalid {wrong:?}");
        }
        assert!(graph.diagnostic_candidate("second", |_| false).is_none());
        graph.0[1].members[3].1 = None;
        assert!(graph.diagnostic_candidate("second", |_| true).is_none());
        assert_eq!(graph.diagnostic_candidates(|_| true).len(), 1);
    }

    #[test]
    fn duplicate_enumerated_identity_and_ineligible_static_tuple_are_not_diagnostic_routes() {
        let mut graph = LogicalGroups::default();
        group(&mut graph, "duplicate", &["w1", "u1", "t1", "l1"], false);
        group(&mut graph, "unique", &["w2", "u2", "t2", "l2"], false);
        // Simulate duplicate provider IDs without changing production list behavior.
        graph.0.push(Parent { camera: graph.0[0].camera.clone(), members: graph.0[0].members.clone() });
        assert!(graph.diagnostic_candidate("duplicate", |_| true).is_none());
        assert_eq!(graph.diagnostic_candidates(|_| true).len(), 1);
        use crate::backend_hal::private_video::SplitMode;
        let mode = SplitMode::new(3840, 2160, 60).unwrap();
        assert!(graph.diagnostic_candidates(|p| mode.advertised(p)).is_empty());
        graph.0[1].camera.modes.session_keys.push(CAM_TAG_AE_TARGET_FPS_RANGE as i32);
        let only = graph.diagnostic_candidates(|p| mode.advertised(p));
        assert_eq!(only.len(), 1);
        assert_eq!(only[0].0.id, "unique");
    }

    #[test]
    fn strict_membership_never_truncates_or_interprets_ids_as_numbers() {
        let parse = |b: &[u8]| {
            let mut m = Builder::new();
            m.bytes(CAM_TAG_LOGICAL_MULTI_CAMERA_PHYSICAL_IDS, b);
            physical_ids(&m.finish())
        };
        assert_eq!(parse(b"02\x002\0"), Some(vec!["02".into(), "2".into()]));
        for invalid in [
            b"unterminated".as_slice(),
            b"a\0a\0",
            b"a\0\0b\0",
            b"\xff\0",
            b"12345678901234567890123456789012\0",
            b"\0",
        ] {
            assert!(parse(invalid).is_none(), "{invalid:?}");
        }
    }
}
