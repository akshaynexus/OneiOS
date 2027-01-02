// SPDX-License-Identifier: MIT
//! Per-frame evidence for unbound logical capture. Neither the last observed member nor a
//! physical child's metadata identifies which sensor supplied a *different* logical frame.
use super::TAG_CONTROL_ZOOM_RATIO;
use crate::meta::{find, MetaError, CAM_META_FLOAT};
use crate::proto::Role;

const SLOTS: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Evidence<T> {
    Seen(T),
    Invalid,
}

#[derive(Clone, Copy, Default)]
struct FrameEvidence {
    role: Option<Evidence<Role>>,
    zoom: Option<Evidence<u32>>,
}

fn merge<T: Copy + Eq>(current: &mut Option<Evidence<T>>, update: Option<Evidence<T>>) {
    if let Some(next) = update {
        *current = Some(match *current {
            None => next,
            Some(old) if old == next => old,
            Some(_) => Evidence::Invalid,
        });
    }
}

fn applied_zoom(metadata: &[u8]) -> Option<Evidence<u32>> {
    match find(metadata, TAG_CONTROL_ZOOM_RATIO) {
        Err(MetaError::NotFound) => None,
        Ok(e) if e.ty == CAM_META_FLOAT && e.count == 1 => {
            let z = e.f32_at(0);
            let milli = (z * 1000.0).round() as u32;
            Some(if (0.6..=5.0).contains(&z) { Evidence::Seen(milli) } else { Evidence::Invalid })
        }
        _ => Some(Evidence::Invalid),
    }
}

pub(super) struct FrameRoles {
    members: Vec<(String, Role)>,
    records: [Option<(u32, FrameEvidence)>; SLOTS],
}

impl FrameRoles {
    pub(super) fn new(members: Vec<(String, Role)>) -> Self {
        Self { members, records: [None; SLOTS] }
    }

    pub(super) fn observe(&mut self, number: u32, physical: Option<&str>, metadata: &[u8]) {
        if physical.is_some() {
            return;
        }
        let role = match super::active_physical_id(metadata) {
            Err(MetaError::NotFound) => None, // A different partial result can carry the ID.
            Ok(id) => Some(
                self.members
                    .iter()
                    .find(|(member, _)| member == id)
                    .map_or(Evidence::Invalid, |(_, role)| Evidence::Seen(*role)),
            ),
            Err(MetaError::Invalid) => Some(Evidence::Invalid),
        };
        let zoom = applied_zoom(metadata);
        if role.is_none() && zoom.is_none() {
            return;
        }
        let slot = &mut self.records[number as usize % SLOTS];
        // A very late partial cannot displace a newer frame in the bounded live window.
        let mut evidence = match *slot {
            Some((f, _)) if f != number && number.wrapping_sub(f) > i32::MAX as u32 => return,
            Some((f, entry)) if f == number => entry,
            _ => FrameEvidence::default(),
        };
        merge(&mut evidence.role, role);
        merge(&mut evidence.zoom, zoom);
        *slot = Some((number, evidence));
    }

    fn exact(&self, number: u32) -> Option<FrameEvidence> {
        self.records[number as usize % SLOTS].filter(|(f, _)| *f == number).map(|(_, e)| e)
    }
    pub(super) fn reported(&self, number: u32) -> bool {
        self.exact(number).is_some_and(|e| e.role.is_some())
    }
    #[cfg(test)]
    pub(super) fn zoom_reported(&self, number: u32) -> bool {
        self.exact(number).is_some_and(|e| e.zoom.is_some())
    }
    pub(super) fn role(&self, number: u32) -> Option<Role> {
        match self.exact(number)?.role {
            Some(Evidence::Seen(role)) => Some(role),
            _ => None,
        }
    }
    pub(super) fn zoom_milli(&self, number: u32) -> u32 {
        match self.exact(number).and_then(|e| e.zoom) {
            Some(Evidence::Seen(milli)) => milli,
            _ => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend_hal::TAG_LOGICAL_MULTI_CAMERA_ACTIVE_PHYSICAL_ID as ID;
    use crate::meta::tests::Builder;

    #[test]
    fn actual_member_is_frame_and_parent_scoped_not_the_requested_lens() {
        let mut f = FrameRoles::new(vec![("optic-wide".into(), Role::Wide), ("optic-tele".into(), Role::Tele3)]);
        let id = |s: &[u8]| Builder::new().bytes(ID, s).finish();
        f.observe(3, Some("optic-tele"), &id(b"optic-tele\0"));
        f.observe(3, None, &Builder::new().bytes(ID - 1, b"optic-tele\0").finish()); // SYNC_TYPE != ID
        assert!(!f.reported(3));
        f.observe(4, None, &id(b"optic-tele\0"));
        f.observe(3, None, &id(b"optic-wide\0"));
        assert_eq!(f.role(3), Some(Role::Wide));
        assert_eq!(f.role(4), Some(Role::Tele3));
        f.observe(4, None, &id(b"optic-wide\0")); // conflicting partial
        assert!(f.reported(4));
        assert_eq!(f.role(4), None);
        f.observe(4, None, &id(b"optic-tele\0"));
        assert_eq!(f.role(4), None);
        assert_eq!(f.role(5), None);
        for invalid in [b"optic-wide".as_slice(), b"alien\0", b"x\0y\0"] {
            f.observe(5, None, &id(invalid));
            assert!(f.reported(5));
            assert_eq!(f.role(5), None);
        }
        f.observe(3 + SLOTS as u32, None, &id(b"optic-tele\0"));
        f.observe(3, None, &id(b"optic-wide\0"));
        assert_eq!(f.role(3 + SLOTS as u32), Some(Role::Tele3));
        assert_eq!(f.role(3), None);
    }
    #[test]
    fn zoom_requires_exact_top_level_frame_even_with_split_partial_results() {
        let mut f = FrameRoles::new(vec![("wide".into(), Role::Wide)]);
        let zoom = |z| Builder::new().f32s(TAG_CONTROL_ZOOM_RATIO, &[z]).finish();
        let id = || Builder::new().bytes(ID, b"wide\0").finish();
        f.observe(9, Some("wide"), &zoom(0.6)); // physical child axis is not global
        f.observe(9, None, &id());
        assert!(f.reported(9) && !f.zoom_reported(9));
        assert_eq!(f.zoom_milli(9), 0);
        f.observe(10, None, &zoom(0.9));
        assert!(f.zoom_reported(10) && !f.reported(10));
        f.observe(9, None, &zoom(1.0));
        f.observe(10, None, &id());
        assert_eq!((f.zoom_milli(9), f.zoom_milli(10)), (1000, 900));
        assert_eq!(f.zoom_milli(11), 0);
        f.observe(10, None, &zoom(0.8)); // conflicting partial is not evidence
        f.observe(10, None, &zoom(0.9));
        assert_eq!(f.zoom_milli(10), 0);
        assert_eq!(f.role(10), Some(Role::Wide));
        for bad in [f32::NAN, f32::INFINITY, 0.0, 0.1, 0.5996, 5.0004, 9.0] {
            f.observe(11, None, &zoom(bad));
            assert_eq!(f.zoom_milli(11), 0);
        }
        f.observe(9 + SLOTS as u32, None, &zoom(0.6));
        f.observe(9, None, &id());
        assert_eq!((f.zoom_milli(9 + SLOTS as u32), f.zoom_milli(9)), (600, 0));
    }
}
