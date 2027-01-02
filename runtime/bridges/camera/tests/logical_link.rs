// SPDX-License-Identifier: MIT
//! Exercise the real helper/host socket contract without an Android camera.
use onecamera::link::Camera;
use onecamera::msg::{self, Kind, Msg};
use onecamera::pod::Pod;
use onecamera::proto::{OcCamera, FIXED_VIDEO_MAP_V1, OC_ROLE_WIDE};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::time::Duration;

fn fake_helper(capabilities: impl IntoIterator<Item = Msg>, list_roles: u8, map_version: u32) -> (Camera, OwnedFd) {
    let (host, helper) = xh_core::fd::socket_pair(libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC).unwrap();
    let camera = Camera::from_socket(host, 0).unwrap();
    for cap in capabilities {
        msg::send(helper.as_fd(), &cap, &[], None).unwrap();
    }
    let roles: Vec<_> = (1..=6)
        .filter(|&role| list_roles & (1u8 << role) != 0)
        .map(|role| OcCamera { role, ..OcCamera::default() })
        .collect();
    let payload: Vec<u8> = roles.iter().flat_map(|c| c.as_bytes().iter().copied()).collect();
    msg::send(
        helper.as_fd(),
        &Msg { a: roles.len() as u32, c: map_version, ..Msg::new(Kind::Cameras) },
        &payload,
        None,
    )
    .unwrap();
    assert_eq!(camera.list(8, Duration::from_secs(3)).len(), roles.len());
    (camera, helper)
}

fn start_message(helper: &OwnedFd) -> Msg {
    let mut wire = [0; std::mem::size_of::<Msg>()];
    let (got, fd) = msg::recv(helper.as_fd(), &mut wire).unwrap();
    assert_eq!(got, wire.len());
    assert!(fd.is_none());
    let m = Msg::read_from(&wire);
    assert_eq!(m.kind, Kind::Start as u32);
    m
}

#[test]
fn group_start_requires_negotiated_exact_mode_and_uses_distinct_start_flag() {
    let roles = msg::LOGICAL_VIDEO_REAR_ROLES;
    let cap = msg::logical_video_capability(u32::from(roles)).unwrap();
    let (camera, helper) = fake_helper(Some(cap), roles, FIXED_VIDEO_MAP_V1);
    assert!(!camera.supports_logical_video_at((3840, 2160, 60), 1000, false));
    assert_eq!(camera.start_logical_video_at((3840, 2160, 60), 1000, false), Err(libc::ENOTSUP));
    assert!(camera.supports_logical_video_at((3840, 2160, 30), 1000, false));
    assert!(!camera.supports_logical_video_at((3840, 2160, 30), 3000, false));
    assert_eq!(camera.start_logical_video_at((3840, 2160, 30), 3000, false), Err(libc::ENOTSUP));
    assert_eq!(camera.start_logical_video_at((3840, 2160, 30), 1000, false), Ok(()));
    let message = start_message(&helper);
    assert_eq!((message.a, message.b, message.c, message.d), (OC_ROLE_WIDE, 3840, 2160, 30));
    assert_eq!(message.status, 0);
    assert_eq!(message.seq, msg::START_FLAG_LOGICAL_VIDEO | msg::START_FLAG_EXACT_VIDEO | msg::START_FLAG_FIXED_FPS);
}

#[test]
fn legacy_or_inconsistent_helper_never_receives_group_start() {
    let roles = msg::LOGICAL_VIDEO_REAR_ROLES;
    let cap = msg::logical_video_capability(u32::from(roles)).unwrap();
    for (advertisement, listed, version) in [
        (None, roles, FIXED_VIDEO_MAP_V1),
        (Some(Msg { status: 0, ..cap }), roles, FIXED_VIDEO_MAP_V1),
        (Some(Msg { c: 60, ..cap }), roles, FIXED_VIDEO_MAP_V1),
        (Some(Msg { d: 0x02, ..cap }), roles, FIXED_VIDEO_MAP_V1),
        (Some(cap), roles & !(1 << 4), FIXED_VIDEO_MAP_V1),
        (Some(cap), roles, 0),
    ] {
        let (camera, helper) = fake_helper(advertisement, listed, version);
        assert!(!camera.supports_logical_video_at((3840, 2160, 30), 1000, false));
        assert_eq!(camera.start_logical_video_at((3840, 2160, 30), 1000, false), Err(libc::ENOTSUP));
        let mut byte = 0u8;
        // SAFETY: read into a single live byte on our nonblocking socket.
        let result = unsafe { libc::recv(helper.as_raw_fd(), (&mut byte as *mut u8).cast(), 1, libc::MSG_DONTWAIT) };
        assert_eq!(result, -1);
        assert_eq!(std::io::Error::last_os_error().raw_os_error(), Some(libc::EAGAIN));
    }
}

#[test]
fn test_backend_has_no_invented_logical_group() {
    let camera = Camera::helper(env!("CARGO_BIN_EXE_oneios-camera"), Some("test")).unwrap();
    assert!(!camera.list(8, Duration::from_secs(3)).is_empty());
    assert!(!camera.supports_logical_video_at((3840, 2160, 30), 1000, false));
    assert_eq!(camera.start_logical_video_at((3840, 2160, 30), 1000, false), Err(libc::ENOTSUP));
}

#[test]
fn v2_negotiates_independent_modes_and_keeps_v1_compatibility() {
    let roles = msg::LOGICAL_VIDEO_REAR_ROLES;
    let requested = [(1280, 720, 30), (1920, 1080, 24), (1920, 1080, 60), (3840, 2160, 30)];
    let map = requested.iter().fold(0, |bits, &(w, h, fps)| bits | msg::logical_video_mode_bit(w, h, fps).unwrap());
    let v2 = msg::logical_video_capability_v2(map).unwrap();
    let v1 = msg::logical_video_capability(u32::from(roles)).unwrap();
    // Old helpers speak LGV1; old hosts ignore LGV2 then see LGV1.
    assert_eq!(msg::logical_video_roles(&v2), 0);
    assert_eq!(msg::logical_video_roles(&v1), roles);
    let (camera, helper) = fake_helper([v2, v1], roles, FIXED_VIDEO_MAP_V1);
    for (w, h, fps) in requested {
        assert!(camera.supports_logical_video_at((w, h, fps), 1000, false));
        assert!(camera.supports_logical_video_at((w, h, fps), 3000, false));
        camera.start_logical_video_at((w, h, fps), 3000, false).unwrap();
        let m = start_message(&helper);
        assert_eq!((m.a, m.b, m.c, m.d), (OC_ROLE_WIDE, w, h, fps));
        assert_eq!(m.status, 3000);
        assert_eq!(m.seq, msg::START_FLAG_LOGICAL_VIDEO | msg::START_FLAG_EXACT_VIDEO | msg::START_FLAG_FIXED_FPS);
    }
    assert_eq!(camera.start_logical_video_at((1920, 1080, 60), 599, false), Err(libc::EINVAL));
    assert_eq!(camera.start_logical_video_at((1920, 1080, 60), 5001, false), Err(libc::EINVAL));
    // An independent HD60 row must never imply UHD60 or any 120 fps mode.
    for (w, h, fps) in [(3840, 2160, 60), (1920, 1080, 120), (3840, 2160, 24), (1440, 1080, 30)] {
        assert!(!camera.supports_logical_video_at((w, h, fps), 1000, false));
        assert_eq!(camera.start_logical_video_at((w, h, fps), 1000, false), Err(libc::ENOTSUP));
    }
}

#[test]
fn malformed_v2_advertisement_cannot_authorize_any_mode() {
    let roles = msg::LOGICAL_VIDEO_REAR_ROLES;
    let bit = msg::logical_video_mode_bit(1920, 1080, 60).unwrap();
    let cap = msg::logical_video_capability_v2(bit).unwrap();
    let (v2_only, helper) = fake_helper([cap], roles, FIXED_VIDEO_MAP_V1);
    assert!(v2_only.supports_logical_video_at((1920, 1080, 60), 1000, false));
    assert!(!v2_only.supports_logical_video_at((3840, 2160, 30), 1000, false));
    v2_only.start_logical_video_at((1920, 1080, 60), 600, false).unwrap();
    let actual = start_message(&helper);
    assert_eq!((actual.a, actual.b, actual.c, actual.d, actual.status), (OC_ROLE_WIDE, 1920, 1080, 60, 600));
    assert!(msg::logical_video_capability_v2(0).is_none());
    assert!(msg::logical_video_capability_v2(1 << 15).is_none());
    for bad in
        [Msg { a: 2, ..cap }, Msg { b: 1, ..cap }, Msg { seq: cap.seq | (1 << 32), ..cap }, Msg { status: 0, ..cap }]
    {
        let (camera, _helper) = fake_helper([bad], roles, FIXED_VIDEO_MAP_V1);
        assert!(!camera.supports_logical_video_at((1920, 1080, 60), 1000, false));
        assert_eq!(camera.start_logical_video_at((1920, 1080, 60), 1000, false), Err(libc::ENOTSUP));
    }
}

#[test]
fn private_capability_is_a_disjoint_explicit_non_physical_contract() {
    let roles = msg::LOGICAL_VIDEO_REAR_ROLES;
    let uhd60 = msg::logical_video_mode_bit(3840, 2160, 60).unwrap();
    let uhd30 = msg::logical_video_mode_bit(3840, 2160, 30).unwrap();
    let lgv = msg::logical_video_capability_v2(uhd30).unwrap();
    let fhd24 = msg::logical_video_mode_bit(1920, 1080, 24).unwrap();
    let uhd24 = msg::logical_video_mode_bit(3840, 2160, 24).unwrap();
    let lpv = msg::private_video_capability(uhd30 | uhd60 | fhd24 | uhd24).unwrap();
    assert_eq!(msg::logical_video_mode_map(&lpv), 0);
    assert_eq!(msg::private_video_mode_map(&lgv), 0);
    let (camera, helper) = fake_helper([lgv, lpv], roles, FIXED_VIDEO_MAP_V1);
    assert!(!camera.supports_logical_video_at((3840, 2160, 60), 1000, false));
    assert!(camera.supports_logical_video_at((3840, 2160, 60), 1000, true));
    assert_eq!(camera.supports_fixed_mode(OC_ROLE_WIDE, 3840, 2160, 60), Some(false));
    assert_eq!(camera.start_logical_video_at((3840, 2160, 60), 1000, false), Err(libc::ENOTSUP));
    assert_eq!(camera.start_logical_video_at((3840, 2160, 120), 1000, true), Err(libc::ENOTSUP));
    assert_eq!(camera.start_logical_video_at((3840, 2160, 60), 0, true), Err(libc::EINVAL));
    camera.start_logical_video_at((3840, 2160, 30), 600, false).unwrap();
    assert_eq!(start_message(&helper).seq & msg::START_FLAG_PRIVATE_VIDEO, 0);
    camera.start_logical_video_at((3840, 2160, 60), 5000, true).unwrap();
    let m = start_message(&helper);
    assert_eq!((m.a, m.b, m.c, m.d, m.status), (OC_ROLE_WIDE, 3840, 2160, 60, 5000));
    assert_eq!(
        m.seq,
        msg::START_FLAG_LOGICAL_VIDEO
            | msg::START_FLAG_EXACT_VIDEO
            | msg::START_FLAG_FIXED_FPS
            | msg::START_FLAG_PRIVATE_VIDEO
    );
    for (w, h) in [(1920, 1080), (3840, 2160)] {
        assert!(camera.supports_logical_video_at((w, h, 24), 1000, true));
        camera.start_logical_video_at((w, h, 24), 1000, true).unwrap();
        let m = start_message(&helper);
        assert_eq!((m.b, m.c, m.d), (w, h, 24));
        assert_ne!(m.seq & msg::START_FLAG_PRIVATE_VIDEO, 0);
    }
    for invalid in [
        msg::logical_video_mode_bit(1280, 720, 24).unwrap(),
        msg::logical_video_mode_bit(1920, 1080, 120).unwrap(),
        msg::logical_video_mode_bit(1280, 720, 60).unwrap(),
    ] {
        assert!(msg::private_video_capability(uhd60 | invalid).is_none());
        assert_eq!(msg::private_video_mode_map(&Msg { seq: u64::from(uhd60 | invalid), ..lpv }), 0);
    }
    for (cap, listed, map) in
        [(None, roles, FIXED_VIDEO_MAP_V1), (Some(lpv), roles & !(1 << 4), FIXED_VIDEO_MAP_V1), (Some(lpv), roles, 0)]
    {
        let (camera, _) = fake_helper(cap, listed, map);
        assert!(!camera.supports_logical_video_at((3840, 2160, 60), 1000, true));
    }
}

#[test]
fn photo_requires_its_own_pair_and_positive_started_state() {
    let pair = ((1440, 1080), (4000, 3000));
    let cap = msg::logical_photo_capability(pair);
    let roles = msg::LOGICAL_VIDEO_REAR_ROLES;
    for (m, mask) in
        [(Msg { c: msg::pack_dims(1920, 1440), ..cap }, roles), (Msg { seq: 1, ..cap }, roles), (cap, roles & !2)]
    {
        assert!(fake_helper([m], mask, 0).0.logical_photo_geometry().is_none());
    }
    let (cam, helper) = fake_helper([cap], roles, 0);
    use onecamera::{
        proto::{OcFrame, OC_FMT_NV12, OC_FRAME_MAGIC, OC_ROLE_TELE3},
        ring::{ReadError, RingWriter, CAM_RING_VERSION},
    };
    let bytes = 4000 * 3000 * 3 / 2;
    let mut ring = RingWriter::create_with_still_bytes(2, 1, 64, bytes).unwrap();
    msg::send(helper.as_fd(), &Msg { a: CAM_RING_VERSION, ..Msg::new(Kind::Hello) }, &[], Some(ring.fd())).unwrap();
    let mut capture = |sequence: u64, bias: i32| {
        let slot = ring.begin_still().unwrap();
        ring.picture(slot)[0] = sequence as u8;
        let f = OcFrame {
            magic: OC_FRAME_MAGIC,
            sequence,
            timestamp_ns: sequence * 100,
            width: 4000,
            height: 3000,
            stride: 4000,
            bytes,
            role: OC_ROLE_TELE3,
            format: OC_FMT_NV12,
            reserved: [19, bias as u32],
            ..Default::default()
        };
        ring.commit_still(slot, &f);
    };
    capture(1, -500);
    assert!(!cam.supports_logical_video_at((3840, 2160, 30), 1000, false));
    assert_eq!(cam.logical_photo_geometry(), Some(pair));
    assert_eq!(cam.start_logical_photo_at(pair.0, (4000, 2252), 30, 1000), Err(libc::ENOTSUP));
    assert_eq!(cam.start_logical_photo_at(pair.0, pair.1, 30, 0), Err(libc::ERANGE));
    cam.start_logical_photo_at(pair.0, pair.1, 30, 3000).unwrap();
    let mut wire = [0u8; 32];
    msg::recv(helper.as_fd(), &mut wire).unwrap();
    let m = Msg::read_from(&wire);
    assert_eq!(
        (m.kind, m.a, m.b, m.c, m.d, m.status, m.seq),
        (Kind::StartLogicalPhoto as u32, OC_ROLE_WIDE, 1440, 1080, 30, cap.c, 3000)
    );
    cam.set_torch(OC_ROLE_WIDE, 0).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    cam.listen(Some(std::sync::Arc::new(move |event| {
        tx.send(event).unwrap();
    })));
    for (a, still, active) in
        [(1, cap.c, false), (msg::LOGICAL_PHOTO_CAP_V1, 0, false), (msg::LOGICAL_PHOTO_CAP_V1, cap.c, true)]
    {
        msg::send(
            helper.as_fd(),
            &Msg { a, b: 1440, c: 1080, d: 30, seq: u64::from(still), ..Msg::new(Kind::State) },
            &[],
            None,
        )
        .unwrap();
        rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(cam.logical_photo_running(), active);
    }
    let mut dst = vec![0; bytes as usize];
    let mut f = OcFrame::default();
    assert_eq!(cam.logical_photo_still(19, &mut f, &mut dst), Err(ReadError::Again)); // before this State
    cam.set_torch(OC_ROLE_WIDE, 0).unwrap();
    capture(2, -1250);
    assert_eq!(cam.logical_photo_still(18, &mut f, &mut dst), Err(ReadError::Again)); // do not consume another tag
    cam.logical_photo_still(19, &mut f, &mut dst).unwrap();
    assert_eq!((dst[0], f.sequence, f.role, f.exposure_bias_milli()), (2, 2, OC_ROLE_TELE3, -1250));
    assert_eq!(cam.logical_photo_still(19, &mut f, &mut dst), Err(ReadError::Again));
    cam.stop().unwrap();
    assert!(!cam.logical_photo_running());
    cam.listen(None);
}
