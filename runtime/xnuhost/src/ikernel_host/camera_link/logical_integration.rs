// SPDX-License-Identifier: MIT
// Real guest startup bytes -> xnuhost stream_peer -> helper protocol + memfd.
// Only the camera driver is a fixture. No filesystem socket/Android SDK needed.
mod logical_integration {
    use super::*;
    use onecamera::{
        msg::{self, Kind, Msg},
        pod::Pod,
        proto::{self, FIXED_VIDEO_MAP_V1, OC_FMT_NV12, OC_FRAME_MAGIC},
        ring::{RingWriter, CAM_RING_VERSION},
    };
    use std::{
        io::{Read, Write},
        os::unix::{fs::FileExt, net::UnixStream},
        path::{Path, PathBuf},
        process::Command,
    };

    const W: u32 = 3840;
    const H: u32 = 2160;
    const PHOTO: msg::PhotoGeometry = ((1440, 1080), (4000, 3000));
    #[derive(Clone, Copy)]
    struct Route {
        role: u32,
        milli: u32,
        physical: bool,
    }
    const WIDE: Route = Route { role: OC_ROLE_WIDE, milli: 1000, physical: true };

    struct Guest(PathBuf);
    impl Guest {
        fn compile() -> Self {
            static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("oneios-logical-wire-{}-{id}", std::process::id()));
            // Exclusive creation: do not follow an existing path supplied by another process.
            std::fs::create_dir(&dir).unwrap();
            let guest = Self(dir);
            assert!(Command::new("cc")
                .args(["-std=c11", "-O1"])
                .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/camera_logical_guest_wire.c"))
                .arg("-lm")
                .arg("-o")
                .arg(guest.0.join("guest"))
                .status()
                .unwrap()
                .success());
            guest
        }
        fn bytes(&self, args: &[&str]) -> Vec<u8> {
            let output = Command::new(self.0.join("guest")).args(args).output().unwrap();
            assert!(output.status.success());
            output.stdout
        }
        fn private_bytes(&self, op: &str, (w, h, fps): (u32, u32, u32), role: u32, milli: u32) -> Vec<u8> {
            self.bytes(&[op, &w.to_string(), &h.to_string(), &fps.to_string(), &role.to_string(), &milli.to_string()])
        }
    }
    impl Drop for Guest {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(self.0.join("guest"));
            let _ = std::fs::remove_dir(&self.0);
        }
    }

    #[test]
    fn shared_profile_default_and_same_size_photo_keep_the_requested_raw_and_full_still() {
        let guest = Guest::compile();
        // The guest format/reuse fixture selects fps=0 for both the shared
        // named FHD30 default and explicit same-size Photo. Drive the real
        // native-lens option encoder, host socket, and simulated helper.
        let wire = guest.bytes(&["open", "0", "1920", "1080", "0", "1", "1000"]);
        let starts = Arc::new(Mutex::new(Vec::new()));
        let (mut peer, server) =
            paired_helper(Some("SM-S928B"), HelperOptions { raw_starts: Some(starts.clone()), ..Default::default() });
        peer.write_all(&wire).unwrap();
        let hdr = wire_read::<16>(&mut peer);
        assert_eq!([0, 4, 8, 12].map(|i| read_u32_le(&hdr, i)), [1920, 1080, 4000, 3000]);
        let mut payload = vec![0; 4000 * 3000 * 3 / 2];
        for again in [false, true] {
            if again {
                peer.write_all(&wire[1..]).unwrap();
            } // same tuple on this live socket
            peer.write_all(&[CMD_STILL]).unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                assert!(Instant::now() < deadline, "dedicated photo not delivered");
                let mut tag = [0];
                peer.read_exact(&mut tag).unwrap();
                match tag[0] {
                    2 => {
                        peer.read_exact(&mut [0; 5]).unwrap();
                    }
                    0 | 1 => {
                        peer.read_exact(&mut [0; 8]).unwrap();
                        let n = if tag[0] == 1 { payload.len() } else { 1920 * 1080 * 3 / 2 };
                        peer.read_exact(&mut payload[..n]).unwrap();
                        if tag[0] == 1 {
                            break;
                        }
                    }
                    t => panic!("unexpected photo tag {t}"),
                }
            }
        }
        // Helper Start validates its simultaneous still request and logs RAW.
        // Reusing the same-size profile did not open a movie-only replacement.
        assert_eq!(starts.lock().unwrap().as_slice(), &[true]);
        server.finish(peer);
    }

    #[derive(Clone, Copy)]
    enum Capability {
        None,
        V1,
        V2(u16),
        DynamicV2(u16),
        LegacyZoomV2(u16),
        Private(u16),
        Photo,
        Highres((u32,u32), bool),
        LegacyCompanion(u16, bool), // old helper, including optionally old guest marker8
    }

    struct LiveArena {
        file: std::fs::File,
        epoch: [u8; 8],
        slot_bytes: u64,
    }

    impl LiveArena {
        fn pixel(&self, body: &[u8], offset: u64) -> u8 {
            let mut p = [0];
            self.file.read_exact_at(&mut p, u64::from(read_u32_le(body, 16)) * self.slot_bytes + offset).unwrap();
            p[0]
        }
    }

    struct Session {
        peer: UnixStream,
        helper: OwnedFd,
        server: JoinHandle<()>,
        ring: RingWriter,
        seq: u64,
        fps: u32,
        w: u32,
        h: u32,
        route: Route,
        capability: Capability,
        applied_zoom: bool,
        auto_arena: Option<LiveArena>,
    }
    impl Session {
        fn open(guest: &Guest, advertise: bool, offer: bool, fps: u32, queued_lens_zoom: bool) -> Self {
            Self::mode(
                guest,
                if advertise { Capability::V1 } else { Capability::None },
                offer,
                (W, H, fps),
                WIDE,
                queued_lens_zoom,
            )
        }
        fn mode(
            guest: &Guest,
            capability: Capability,
            offer: bool,
            (w, h, fps): (u32, u32, u32),
            route: Route,
            queued_lens_zoom: bool,
        ) -> Self {
            Self::mode_with_zoom(guest, capability, offer, (w, h, fps), route, queued_lens_zoom, false)
        }
        fn mode_with_zoom(
            guest: &Guest,
            capability: Capability,
            offer: bool,
            (w, h, fps): (u32, u32, u32),
            route: Route,
            queued_lens_zoom: bool,
            applied_zoom: bool,
        ) -> Self {
            let (host, helper) = xh_core::fd::socket_pair(libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC).unwrap();
            let host = Mutex::new(Some(host));
            let (mut peer, server) = paired_stream_for_model(
                Box::new(move || Camera::from_socket(host.lock().unwrap().take()?, 0)),
                Some("SM-S948B"),
            );
            // An old helper used larger slots; an old LPC1 announcement must not
            // change the primary-only V2 contract to the guest.
            let photo = matches!(capability, Capability::Photo | Capability::Highres(..));
            let (sw, sh) = match capability { Capability::Highres(size, _) => size, _ => PHOTO.1 };
            let ring = if photo {
                RingWriter::create_with_still_bytes(2, 1, w * h * 3 / 2, sw * sh * 3 / 2).unwrap()
            } else if matches!(capability, Capability::LegacyCompanion(..)) {
                RingWriter::create(4, (proto::PRIVATE_UHD_BYTES + 1920 * 1080 * 3 / 2) as u32).unwrap()
            } else {
                RingWriter::create(2, w * h * 3 / 2).unwrap()
            };
            let legacy_zoom = matches!(capability, Capability::LegacyZoomV2(_));
            if legacy_zoom {
                // Simulate an old ring with no LZV1 marker even if reserved slot bytes contain data.
                let file = std::fs::File::from(ring.fd().try_clone_to_owned().unwrap());
                file.write_all_at(&[0;4],48).unwrap();
            }
            let send = |m: Msg, payload: &[u8], fd| msg::send(helper.as_fd(), &m, payload, fd).unwrap();
            send(Msg { a: CAM_RING_VERSION, ..Msg::new(Kind::Hello) }, &[], Some(ring.fd()));
            let mask = msg::LOGICAL_VIDEO_REAR_ROLES;
            match capability {
                Capability::None => {}
                Capability::Photo => send(msg::logical_photo_capability(PHOTO), &[], None),
                Capability::Highres(size, logical24) => {
                    send(msg::logical_photo_capability(PHOTO), &[], None);
                    send(msg::highres_photo_capability(msg::highres_photo_size_bit(size).unwrap()).unwrap(), &[], None);
                    if logical24 && size == msg::HIGHRES_PHOTO_SIZES[0] {
                        send(msg::logical_highres_photo_capability(), &[], None);
                    }
                }
                Capability::V1 => send(msg::logical_video_capability(u32::from(mask)).unwrap(), &[], None),
                Capability::V2(bitset) | Capability::DynamicV2(bitset) | Capability::LegacyZoomV2(bitset) => {
                    send(msg::logical_video_capability_v2(bitset).unwrap(), &[], None)
                }
                Capability::Private(bitset) | Capability::LegacyCompanion(bitset, _) => {
                    send(msg::private_video_capability(bitset).unwrap(), &[], None);
                }
            }
            if matches!(capability, Capability::LegacyCompanion(..)) {
                send(
                    Msg {
                        status: u32::from_le_bytes(*b"LPC1"),
                        a: u32::from(mask),
                        seq: u64::from(msg::logical_video_mode_bit(3840, 2160, 60).unwrap()),
                        ..Msg::new(Kind::LogicalVideo)
                    },
                    &[],
                    None,
                );
            }
            let mut fixed = 0;
            let list: Vec<_> = [OC_ROLE_WIDE, OC_ROLE_FRONT, OC_ROLE_ULTRAWIDE, OC_ROLE_TELE3, OC_ROLE_TELE5]
                .into_iter()
                .map(|role| {
                    if role != route.role || route.physical {
                        fixed |= proto::fixed_video_mode_bit(role, w, h, fps).unwrap_or(0);
                    }
                    OcCamera {
                        role,
                        facing: (if role == OC_ROLE_FRONT { OC_FACING_FRONT } else { OC_FACING_BACK }) as u32,
                        equiv35_mm: match role {
                            OC_ROLE_ULTRAWIDE => 13,
                            OC_ROLE_WIDE => 24,
                            OC_ROLE_TELE3 => 72,
                            OC_ROLE_TELE5 => 120,
                            _ => 24,
                        },
                        orientation: 90,
                        max_width: w,
                        max_height: h,
                        max_fps: fps.max(60),
                        ..OcCamera::default()
                    }
                })
                .collect();
            let payload: Vec<_> = list.iter().flat_map(|c| c.as_bytes().iter().copied()).collect();
            send(
                Msg { a: list.len() as u32, c: FIXED_VIDEO_MAP_V1, seq: fixed, ..Msg::new(Kind::Cameras) },
                &payload,
                None,
            );
            // PRIVATE must exercise production C composition: the previously hand-built Rust
            // packet omitted the conflicting RAW flag in the real guest startup sequence.
            let mut wire = if matches!(capability, Capability::Private(_) | Capability::LegacyCompanion(..)) && offer {
                guest.private_bytes("private", (w, h, fps), route.role, route.milli)
            } else {
                guest.bytes(&[
                    if photo { "photo" } else { "open" },
                    if offer { "1" } else { "0" },
                    &w.to_string(),
                    &h.to_string(),
                    &(if photo { 0 } else { fps }).to_string(),
                    &route.role.to_string(),
                    &route.milli.to_string(),
                ])
            };
            if let Capability::LegacyCompanion(_, old_guest) = capability {
                // Exercise both a retired marker-bearing guest and the replacement,
                // independent of which provider revision generated the fixture.
                assert_eq!(wire.last(), Some(&CMD_OPTIONS_READY));
                let at = wire.len() - 2;
                match (old_guest, wire[at] == shared_nv12::RETIRED_COMPANION_REQUEST) {
                    (true, false) => wire.insert(at + 1, shared_nv12::RETIRED_COMPANION_REQUEST),
                    (false, true) => {
                        wire.remove(at);
                    }
                    _ => (),
                }
            }
            assert_eq!(wire.last(), Some(&CMD_OPTIONS_READY));
            if !photo && !(offer && matches!(capability, Capability::Private(_) | Capability::LegacyCompanion(..))) {
                wire.insert(wire.len() - 1, shared_nv12::DYNAMIC_REQUEST);
            }
            wire.insert(wire.len() - 1, shared_nv12::STRICT_REQUEST);
            if applied_zoom {
                assert_eq!(wire.last(), Some(&CMD_OPTIONS_READY));
                wire.insert(wire.len() - 1, CMD_APPLIED_ZOOM);
            }
            if let Capability::Highres(size, _) = capability {
                // Unlike ordinary Photo, the explicit high-res startup never offers RAW.
                wire = vec![MODE_BACK];
                wire.extend(group_start_prefix(CMD_PHOTO_GROUP_AT,route.milli));
                wire.extend([CMD_FEEDBACK,CMD_APPLIED_ZOOM,shared_nv12::DYNAMIC_REQUEST,shared_nv12::PHOTO_REQUEST,shared_nv12::STRICT_REQUEST]);
                push_ext(&mut wire,OP_SELECT_ROLE,&[route.role as u8]);
                push_ext(&mut wire,OP_HIGHRES_PHOTO,&[msg::highres_photo_size_bit(size).unwrap() as u8]);
                wire.push(CMD_OPTIONS_READY);
            }
            if queued_lens_zoom {
                // CMCapture can replay a lens-relative crop immediately after startup.
                wire.extend_from_slice(&[OP_ZOOM, 4]);
                wire.extend_from_slice(&2_500u32.to_le_bytes());
            }
            peer.write_all(&wire).unwrap();
            Self { peer, helper, server, ring, seq: 0, fps, w, h, route, capability, applied_zoom: applied_zoom && !legacy_zoom, auto_arena: None }
        }
        fn command(&self, kind: Kind) -> Msg {
            assert_ne!(poll_one(self.helper.as_fd(), libc::POLLIN, 4_000, false).unwrap() & libc::POLLIN, 0);
            let mut out = Msg::default();
            let (n, fd) = msg::recv(self.helper.as_fd(), out.as_bytes_mut()).unwrap();
            assert_eq!(n, std::mem::size_of::<Msg>());
            assert!(fd.is_none());
            assert_eq!(Kind::from_wire(out.kind), Some(kind), "unexpected helper command: {out:?}");
            out
        }
        fn start(&self, logical: bool) {
            let m = self.command(Kind::Start);
            let private =
                logical && matches!(self.capability, Capability::Private(_) | Capability::LegacyCompanion(..));
            assert_eq!(
                (m.a, m.b, m.c, m.d),
                (if logical { OC_ROLE_WIDE } else { self.route.role }, self.w, self.h, self.fps)
            );
            assert_eq!(
                m.status,
                if private || (logical && matches!(self.capability, Capability::V2(_) | Capability::DynamicV2(_) | Capability::LegacyZoomV2(_))) { self.route.milli } else { 0 },
                "initial framing must reach the same first logical Start"
            );
            assert_eq!(
                m.seq,
                msg::START_FLAG_EXACT_VIDEO
                    | msg::START_FLAG_FIXED_FPS
                    | if logical { msg::START_FLAG_LOGICAL_VIDEO } else { 0 }
                    | if private { msg::START_FLAG_PRIVATE_VIDEO } else { 0 }
            );
            if matches!(self.capability, Capability::LegacyCompanion(..)) {
                assert_eq!(m.seq & 32, 0, "retired helper flag cannot be sent");
            }
        }
        fn state(&self, err: u32) {
            msg::send(
                self.helper.as_fd(),
                &Msg {
                    status: err,
                    a: u32::from(err == 0),
                    b: self.w,
                    c: self.h,
                    d: self.fps,
                    seq: self.seq << 32,
                    ..Msg::new(Kind::State)
                },
                &[],
                None,
            )
            .unwrap();
        }
        fn frame(&mut self, member: u32) {
            self.frame_from(OC_ROLE_WIDE, member)
        }
        fn frame_from(&mut self, transport_role: u32, member: u32) {
            self.frame_from_with_zoom(transport_role, member, 0);
        }
        fn frame_with_zoom(&mut self, member: u32, zoom: u32) {
            self.frame_from_with_zoom(OC_ROLE_WIDE, member, zoom);
        }
        fn frame_from_with_zoom(&mut self, transport_role: u32, member: u32, zoom: u32) {
            self.publish_frame(transport_role, member, zoom);
            msg::send(self.helper.as_fd(), &Msg { seq: self.seq, ..Msg::new(Kind::Frame) }, &[], None).unwrap();
        }
        fn publish_frame(&mut self, transport_role: u32, member: u32, zoom: u32) {
            self.seq += 1;
            let slot = self.ring.begin();
            self.ring.picture(slot)[0] = self.seq as u8;
            if self.ring.slot_bytes() as usize > proto::PRIVATE_UHD_BYTES {
                let picture = self.ring.picture(slot);
                picture[proto::PRIVATE_UHD_BYTES - 1] = self.seq as u8;
                picture[proto::PRIVATE_UHD_BYTES..].fill(0xa5);
            }
            let frame = OcFrame {
                magic: OC_FRAME_MAGIC,
                sequence: self.seq,
                timestamp_ns: self.seq * (1_000_000_000 / u64::from(self.fps)),
                width: self.w,
                height: self.h,
                stride: self.w,
                format: OC_FMT_NV12,
                bytes: self.w * self.h * 3 / 2,
                role: transport_role,
                orientation: 90,
                fps: self.fps,
                reserved: [0, member << 12],
                ..OcFrame::default()
            };
            self.ring.commit_with_zoom(slot, &frame, zoom);
        }
        fn header(&mut self) {
            assert_eq!(
                self.read::<16>().as_slice(),
                [self.w, self.h, self.w, self.h].into_iter().flat_map(u32::to_le_bytes).collect::<Vec<_>>()
            );
        }
        fn read<const N: usize>(&mut self) -> [u8; N] {
            wire_read(&mut self.peer)
        }
        fn private_offer(&mut self, member: u32) -> (std::fs::File, [u8; 8]) {
            self.header();
            assert_eq!(self.read::<3>(), [TAG_PRIVATE_GROUP, msg::LOGICAL_VIDEO_REAR_ROLES, member as u8]);
            let mut tag = [0];
            let mut rights = recv_with_fds(self.peer.as_fd(), &mut tag, 1, 0).unwrap();
            assert_eq!(tag, [shared_nv12::OFFER], "PRIVATE must never send inline first pixels");
            assert!(!rights.truncated);
            assert_eq!(rights.fds.len(), 1);
            let file = std::fs::File::from(rights.fds.pop().unwrap());
            let offer = self.read::<16>();
            let n = self.w * self.h * 3 / 2;
            assert_eq!(read_u32_le(&offer, 8), n);
            assert_eq!(read_u32_le(&offer, 12), shared_nv12::SLOTS as u32);
            assert_eq!(file.metadata().unwrap().len(), u64::from(n) * shared_nv12::SLOTS as u64);
            (file, offer[..8].try_into().unwrap())
        }
        fn control(&mut self, op: u8, payload: &[u8]) {
            wire_send(&mut self.peer, op, payload);
        }
        fn descriptor(&mut self, epoch: &[u8; 8]) -> [u8; 28] {
            self.descriptor_with_zoom(epoch, 0)
        }
        fn expect_zoom(&mut self, zoom: u32) {
            if self.applied_zoom {
                assert_eq!(self.read::<1>(), [TAG_APPLIED_ZOOM]);
                assert_eq!(u32::from_le_bytes(self.read::<4>()), zoom);
            }
        }
        fn descriptor_with_zoom(&mut self, epoch: &[u8; 8], zoom: u32) -> [u8; 28] {
            let mut tag = self.read::<1>();
            if tag == [2] {
                self.read::<5>();
                tag = self.read::<1>();
            }
            if self.applied_zoom {
                assert_eq!(tag, [TAG_APPLIED_ZOOM]);
                assert_eq!(u32::from_le_bytes(self.read::<4>()), zoom);
                tag = self.read::<1>();
            }
            assert_eq!(tag, [shared_nv12::FRAME], "never inline");
            let body = self.read::<28>();
            assert_eq!(&body[..8], epoch);
            body
        }
        fn preview(&mut self, feedback: Option<u8>) {
            self.preview_with_zoom(feedback, 0)
        }
        fn preview_with_zoom(&mut self, feedback: Option<u8>, zoom: u32) {
            if self.auto_arena.is_none() {
                let mut tag=[0];
                let mut rights=recv_with_fds(self.peer.as_fd(),&mut tag,1,0).unwrap();
                assert_eq!(tag,[shared_nv12::OFFER]);
                let offer=self.read::<16>();
                let epoch: [u8;8]=offer[..8].try_into().unwrap();
                self.control(shared_nv12::READY,&epoch);
                self.auto_arena=Some(LiveArena{
                    file:std::fs::File::from(rights.fds.pop().unwrap()),epoch,
                    slot_bytes:u64::from(read_u32_le(&offer,8))
                });
            }
            if let Some(role) = feedback {
                assert_eq!(self.read::<2>(), [2, role], "feedback must follow actual frame, not request");
                self.read::<4>();
            }
            self.expect_zoom(zoom);
            assert_eq!(self.read::<1>(), [shared_nv12::FRAME], "S26U never sends inline NV12");
            let body=self.read::<28>();
            let arena=self.auto_arena.as_ref().unwrap();
            assert_eq!(&body[..8],&arena.epoch);
            assert_eq!(arena.pixel(&body,0),self.seq as u8);
            self.control(shared_nv12::RELEASE,&body[..20]);
        }
        // Assert the first acknowledged frame and its exact role. No ACK is allowed for a physical start.
        fn first_preview(&mut self, member: u32, physical: bool) {
            self.frame_from(if physical { member } else { OC_ROLE_WIDE }, if physical { 0 } else { member });
            self.header();
            if !physical {
                assert_eq!(self.read::<3>(), [7, msg::LOGICAL_VIDEO_REAR_ROLES, member as u8]);
            }
            self.preview(Some(member as u8));
        }

        fn fill_private_arena(&mut self, verify_last: bool) -> (LiveArena, Vec<[u8; 28]>) {
            self.state(0);
            self.frame(OC_ROLE_WIDE);
            let (file, epoch) = self.private_offer(OC_ROLE_WIDE);
            self.control(shared_nv12::READY, &epoch);
            let arena = LiveArena { file, epoch, slot_bytes: u64::from(self.w * self.h * 3 / 2) };
            let held = (0..shared_nv12::SLOTS)
                .map(|_| {
                    self.frame(OC_ROLE_WIDE);
                    let body = self.descriptor(&epoch);
                    assert_eq!(arena.pixel(&body, 0), self.seq as u8);
                    if verify_last {
                        assert_eq!(arena.pixel(&body, arena.slot_bytes - 1), self.seq as u8);
                    }
                    body
                })
                .collect();
            (arena, held)
        }

        fn close(self) {
            self.peer.shutdown(std::net::Shutdown::Both).unwrap();
            self.command(Kind::Stop);
            msg::send(self.helper.as_fd(), &Msg::new(Kind::State), &[], None).unwrap();
            self.server.join().unwrap();
        }
    }

    #[test]
    fn raw_capable_photo_negotiates_one_parent_and_keeps_shutter_across_full_arena_and_zoom() {
        let guest = Guest::compile();
        let (pw,ph)=PHOTO.0; let (sw,sh)=PHOTO.1;
        let mut s=Session::mode(&guest,Capability::Photo,true,(pw,ph,30),WIDE,false);
        let start=s.command(Kind::StartLogicalPhoto);
        assert_eq!((start.a,start.b,start.c,start.d,start.status,start.seq),
            (OC_ROLE_WIDE,pw,ph,30,msg::pack_dims(sw,sh),1000));
        // Older guest sends the Fig maximum-FPS AE hint immediately after the
        // atomic Photo startup. It must not turn the accepted group into a movie.
        s.control(OP_SET_FPS,&30u32.to_le_bytes());
        msg::send(s.helper.as_fd(),&Msg{a:msg::LOGICAL_PHOTO_CAP_V1,b:pw,c:ph,d:30,
            seq:u64::from(start.status),..Msg::new(Kind::State)},&[],None).unwrap();
        s.frame(0);
        assert_eq!(poll_one(s.peer.as_fd(),libc::POLLIN,60,false).unwrap(),0,"no evidence, no Photo ACK");
        s.frame(OC_ROLE_WIDE);
        let header=s.read::<16>();
        assert_eq!([0,4,8,12].map(|i|read_u32_le(&header,i)),[pw,ph,sw,sh]);
        assert_eq!(s.read::<3>(),[TAG_PHOTO_GROUP,LOGICAL_REAR_ROLES,OC_ROLE_WIDE as u8]);
        let mut tag=[0];
        // No new frame is published before READY; the saved first sample becomes V2.
        let mut rights=recv_with_fds(s.peer.as_fd(),&mut tag,1,0).unwrap();
        assert_eq!(tag,[shared_nv12::OFFER]);
        let offer=s.read::<16>(); let stride=u64::from(sw*sh*3/2);
        let arena=LiveArena{file:std::fs::File::from(rights.fds.pop().unwrap()),epoch:offer[..8].try_into().unwrap(),slot_bytes:stride};
        assert_eq!(u64::from(read_u32_le(&offer,8)),stride);
        assert_eq!(arena.file.metadata().unwrap().len(),stride*shared_nv12::SLOTS as u64);
        s.control(shared_nv12::READY,&arena.epoch);
        let mut held=vec![s.descriptor(&arena.epoch)];
        assert_eq!(arena.pixel(&held[0],0), s.seq as u8);
        // Fig can update this hint again after the first shared preview.
        s.control(OP_SET_FPS,&24u32.to_le_bytes());
        for _ in 1..shared_nv12::SLOTS {
            s.frame(OC_ROLE_WIDE);
            held.push(s.descriptor(&arena.epoch));
        }
        s.peer.write_all(&[CMD_STILL]).unwrap();
        let shot=s.command(Kind::Still);
        assert_eq!(shot.a,OC_ROLE_WIDE); assert_ne!(shot.c,0);
        // The last preview was Wide; capture evidence says Tele3. Never reuse preview EXIF.
        let slot=s.ring.begin_still().unwrap();
        s.ring.picture(slot).fill(0xb6);
        let frame=OcFrame{magic:OC_FRAME_MAGIC,sequence:1,timestamp_ns:800_000_000,width:sw,height:sh,
            stride:sw,format:OC_FMT_NV12,bytes:stride as u32,role:OC_ROLE_TELE3,orientation:90,
            fps:30,reserved:[shot.c,0],..Default::default()};
        s.ring.commit_still(slot,&frame);
        msg::send(s.helper.as_fd(),&Msg{a:shot.c,seq:1,..Msg::new(Kind::StillFrame)},&[],None).unwrap();
        s.control(OP_GROUP_ZOOM,&5000u32.to_le_bytes());
        assert_eq!(poll_one(s.peer.as_fd(),libc::POLLIN,60,false).unwrap(),0,"pinned slots must not be reused");
        s.control(shared_nv12::RELEASE,&held[0][..20]);
        assert_eq!(s.read::<3>(),[TAG_STILL_ROLE,OC_ROLE_TELE3 as u8,shared_nv12::STILL]);
        let image=s.read::<28>(); assert_eq!(&image[..8],&arena.epoch);
        assert_eq!(read_u32_le(&image,16),read_u32_le(&held[0],16));
        assert_eq!((arena.pixel(&image,0),arena.pixel(&image,stride-1)),(0xb6,0xb6));
        for (i,body) in held.iter().enumerate().skip(1) { assert_eq!(arena.pixel(body,0),2+i as u8); }
        assert_eq!(CameraControl::from_msg(&s.command(Kind::Control)),Some(CameraControl::ZoomRatio(5.0)));
        s.control(shared_nv12::RELEASE,&image[..20]); s.frame(OC_ROLE_TELE5);
        let last=s.descriptor(&arena.epoch);
        // A wrong-member frame after ACK must yield Stop, never a fallback physical Start.
        s.control(shared_nv12::RELEASE,&last[..20]); s.frame(OC_ROLE_FRONT);
        s.command(Kind::Stop);
        msg::send(s.helper.as_fd(),&Msg::new(Kind::State),&[],None).unwrap();
        assert_eq!(s.peer.read(&mut tag).unwrap(),0);
        s.server.join().unwrap();
    }

    #[test]
    fn highres_legacy_wide_offer_cannot_admit_default_logical24() {
        let guest = Guest::compile();
        let (pw,ph) = PHOTO.0;
        let mut s = Session::mode_with_zoom(&guest, Capability::Highres(msg::HIGHRES_PHOTO_SIZES[0],false),true,(pw,ph,30),WIDE,false,true);
        // No Start could have occurred: explicit proof requires a new 12MP graph.
        assert_eq!(s.read::<16>(),PHOTO24_FAILURE_HEADER);
        let mut tag=[0];
        assert_eq!(s.peer.read(&mut tag).unwrap(),0,"LPH2 cannot masquerade as LPH3");
        s.server.join().unwrap();
    }

    #[test]
    fn photo24_start_refusal_is_typed_but_busy_and_photo50_are_not() {
        let guest=Guest::compile();
        let (pw,ph)=PHOTO.0;
        for (size,error,typed) in [
            (msg::HIGHRES_PHOTO_SIZES[0],libc::ENOTSUP,true),
            (msg::HIGHRES_PHOTO_SIZES[0],libc::EBUSY,false),
            (msg::HIGHRES_PHOTO_SIZES[0],libc::EINVAL,false),
            (msg::HIGHRES_PHOTO_SIZES[1],libc::ENOTSUP,false),
        ] {
            let mut s=Session::mode_with_zoom(&guest,Capability::Highres(size,true),true,(pw,ph,30),WIDE,false,true);
            assert_eq!(msg::unpack_dims(s.command(Kind::StartLogicalPhoto).status),Some(size));
            s.state(error as u32);
            if typed {
                assert_eq!(s.read::<16>(),PHOTO24_FAILURE_HEADER);
            }
            let mut tag=[0]; assert_eq!(s.peer.read(&mut tag).unwrap(),0);
            s.server.join().unwrap();
        }
    }

    #[test]
    fn photo24_stopped_error_with_pending_still_ends_graph_without_replay() {
        let guest=Guest::compile();
        let (pw,ph)=PHOTO.0;
        let (sw,sh)=msg::HIGHRES_PHOTO_SIZES[0];
        let mut s=Session::mode_with_zoom(&guest,Capability::Highres((sw,sh),true),true,(pw,ph,30),WIDE,false,true);
        let start=s.command(Kind::StartLogicalPhoto);
        msg::send(s.helper.as_fd(),&Msg{a:msg::LOGICAL_PHOTO_CAP_V1,b:pw,c:ph,d:30,seq:u64::from(start.status),..Msg::new(Kind::State)},&[],None).unwrap();
        s.frame_with_zoom(OC_ROLE_WIDE,1000);
        let hdr=s.read::<16>(); assert_eq!([0,4,8,12].map(|i|read_u32_le(&hdr,i)),[pw,ph,sw,sh]);
        assert_eq!(s.read::<3>(),[TAG_PHOTO_GROUP,LOGICAL_REAR_ROLES,OC_ROLE_WIDE as u8]);
        let receive=|s:&mut Session,expected| {
            let mut tag=[0]; let rights=recv_with_fds(s.peer.as_fd(),&mut tag,1,0).unwrap();
            assert_eq!(tag,[expected]); assert_eq!(rights.fds.len(),1);
            let offer=s.read::<16>(); let epoch:[u8;8]=offer[..8].try_into().unwrap();
            s.control(shared_nv12::READY,&epoch);epoch
        };
        let preview=receive(&mut s,shared_nv12::OFFER);
        let _still=receive(&mut s,shared_nv12::HIGHRES_OFFER);
        let _held=s.descriptor_with_zoom(&preview,1000);
        s.peer.write_all(&[CMD_STILL]).unwrap(); let _shot=s.command(Kind::Still);
        // Helper's asynchronous error reports that the highres session is
        // already stopped and the failed shutter cannot be delivered.
        s.state(libc::EIO as u32);
        assert_eq!(s.read::<1>(),[PHOTO24_FAILURE_TAG]);
        let mut tag=[0];assert_eq!(s.peer.read(&mut tag).unwrap(),0);
        s.server.join().unwrap();
    }

    #[test]
    fn highres_still_has_independent_single_lease_with_full_preview_arena() {
        let guest = Guest::compile();
        let (pw,ph) = PHOTO.0;
        for (sw,sh) in [(5712,4284),(8160,6120)] {
            let full = (sw, sh) == msg::HIGHRES_PHOTO_SIZES[0];
            let route = if full { Route { role: OC_ROLE_ULTRAWIDE, milli: 600, physical: true } } else { WIDE };
            let mut s=Session::mode_with_zoom(&guest,Capability::Highres((sw,sh),full),true,(pw,ph,30),route,false,true);
            let start=s.command(Kind::StartLogicalPhoto);
            assert_eq!(msg::unpack_dims(start.status),Some((sw,sh)));
            assert_eq!(start.seq,u64::from(route.milli));
            msg::send(s.helper.as_fd(),&Msg{a:msg::LOGICAL_PHOTO_CAP_V1,b:pw,c:ph,d:30,seq:u64::from(start.status),..Msg::new(Kind::State)},&[],None).unwrap();
            s.frame_with_zoom(route.role,0);
            assert_eq!(poll_one(s.peer.as_fd(),libc::POLLIN,60,false).unwrap(),0,"do not acknowledge unknown first zoom");
            s.frame_with_zoom(route.role,route.milli);
            let hdr=s.read::<16>(); assert_eq!([0,4,8,12].map(|i|read_u32_le(&hdr,i)),[pw,ph,sw,sh]);
            assert_eq!(s.read::<3>(),[TAG_PHOTO_GROUP,if full {LOGICAL_REAR_ROLES} else {1<<OC_ROLE_WIDE},route.role as u8]);
            let offer=|s:&mut Session, expected, bytes:u64,count:u64| {
                let mut tag=[0]; let mut rights=recv_with_fds(s.peer.as_fd(),&mut tag,1,0).unwrap(); assert_eq!(tag,[expected]);
                let offer=s.read::<16>(); let arena=LiveArena{file:std::fs::File::from(rights.fds.pop().unwrap()),epoch:offer[..8].try_into().unwrap(),slot_bytes:bytes};
                assert_eq!(u64::from(read_u32_le(&offer,8)),bytes);assert_eq!(u64::from(read_u32_le(&offer,12)),count);assert_eq!(arena.file.metadata().unwrap().len(),bytes*count);
                s.control(shared_nv12::READY,&arena.epoch);arena
            };
            let preview=offer(&mut s,shared_nv12::OFFER,u64::from(pw*ph*3/2),4);
            let still=offer(&mut s,shared_nv12::HIGHRES_OFFER,u64::from(sw*sh*3/2),1);
            assert_ne!(preview.epoch,still.epoch);
            let mut held=vec![s.descriptor_with_zoom(&preview.epoch,route.milli)];
            if full {
                s.control(OP_GROUP_ZOOM,&5000u32.to_le_bytes());
                assert_eq!(CameraControl::from_msg(&s.command(Kind::Control)),Some(CameraControl::ZoomRatio(0.66)));
                std::thread::sleep(Duration::from_millis(40)); // one nominal Photo period after immediate step
            }
            let subsequent = if full { [(OC_ROLE_WIDE,1000), (OC_ROLE_TELE3,3000), (OC_ROLE_TELE5,5000)] } else { [(OC_ROLE_WIDE,1000);3] };
            let mut issued = 660;
            for (member, zoom) in subsequent {
                s.frame_with_zoom(member,zoom);
                held.push(s.descriptor_with_zoom(&preview.epoch,zoom));
                if full {
                    issued = group_zoom_step(issued,5000,30);
                    assert_eq!(CameraControl::from_msg(&s.command(Kind::Control)),Some(CameraControl::ZoomRatio(issued as f32/1000.0)));
                }
            }
            let (member, applied) = subsequent[2];
            s.peer.write_all(&[CMD_STILL]).unwrap();
            if full {
                assert_eq!(CameraControl::from_msg(&s.command(Kind::Control)),Some(CameraControl::ZoomRatio(5.0)));
            }
            let shot=s.command(Kind::Still);
            let slot=s.ring.begin_still().unwrap();let pixels=s.ring.picture(slot);pixels[0]=0xab;pixels[(sw*sh*3/2-1) as usize]=0xcd;
            let frame=OcFrame{magic:OC_FRAME_MAGIC,sequence:1,timestamp_ns:800_000_000,width:sw,height:sh,stride:sw,format:OC_FMT_NV12,bytes:sw*sh*3/2,role:member,orientation:90,fps:30,reserved:[shot.c,0],..Default::default()};
            s.ring.commit_still_with_zoom(slot,&frame,applied);
            msg::send(s.helper.as_fd(),&Msg{a:shot.c,seq:1,..Msg::new(Kind::StillFrame)},&[],None).unwrap();
            s.expect_zoom(applied);assert_eq!(s.read::<3>(),[TAG_STILL_ROLE,member as u8,shared_nv12::HIGHRES_STILL]);
            let body=s.read::<28>();assert_eq!(&body[..8],&still.epoch);assert_eq!(read_u32_le(&body,16),0);assert_eq!(still.pixel(&body,0),0xab);assert_eq!(still.pixel(&body,still.slot_bytes-1),0xcd);
            s.peer.write_all(&[CMD_STILL]).unwrap(); assert_eq!(poll_one(s.helper.as_fd(),libc::POLLIN,60,false).unwrap(),0,"do not queue second shutter with owned still lease");
            // A released preview remains independently writable while the still is pinned.
            s.control(shared_nv12::RELEASE,&held[0][..20]);s.frame_with_zoom(OC_ROLE_WIDE,0);let next=s.descriptor_with_zoom(&preview.epoch,0);assert_eq!(still.pixel(&body,0),0xab);
            s.control(shared_nv12::RELEASE,&body[..20]);let second=s.command(Kind::Still);assert_ne!(second.c,shot.c);
            s.control(shared_nv12::RELEASE,&next[..20]);
            s.peer.shutdown(std::net::Shutdown::Both).unwrap();s.command(Kind::Stop);msg::send(s.helper.as_fd(),&Msg::new(Kind::State),&[],None).unwrap();s.server.join().unwrap();
        }
    }

    #[test]
    fn logical_photo_zoom_feedback_stays_with_full_arena_shutter() {
        let guest = Guest::compile();
        let (pw, ph) = PHOTO.0;
        let (sw, sh) = PHOTO.1;
        let mut s = Session::mode_with_zoom(&guest, Capability::Photo, true, (pw, ph, 30), WIDE, false, true);
        let start = s.command(Kind::StartLogicalPhoto);
        msg::send(s.helper.as_fd(), &Msg { a:msg::LOGICAL_PHOTO_CAP_V1, b:pw, c:ph, d:30,
            seq:u64::from(start.status), ..Msg::new(Kind::State) }, &[], None).unwrap();
        s.frame_with_zoom(OC_ROLE_WIDE, 1000);
        let hdr = s.read::<16>();
        assert_eq!([0,4,8,12].map(|i| read_u32_le(&hdr,i)), [pw,ph,sw,sh]);
        assert_eq!(s.read::<3>(),[TAG_PHOTO_GROUP,LOGICAL_REAR_ROLES,OC_ROLE_WIDE as u8]);
        let mut tag = [0];
        let mut rights = recv_with_fds(s.peer.as_fd(), &mut tag, 1, 0).unwrap();
        assert_eq!(tag, [shared_nv12::OFFER]);
        let offer = s.read::<16>();
        let stride = u64::from(sw * sh * 3 / 2);
        let arena = LiveArena {file: std::fs::File::from(rights.fds.pop().unwrap()), epoch:offer[..8].try_into().unwrap(), slot_bytes:stride};
        s.control(shared_nv12::READY, &arena.epoch);
        let mut held = vec![s.descriptor_with_zoom(&arena.epoch, 1000)];
        assert_eq!(arena.pixel(&held[0],0), s.seq as u8);

        // The idle Photo preview permits one immediate bounded step. Two
        // native animation updates in the same batch must use the newest one.
        let mut burst = vec![OP_GROUP_ZOOM, 4];
        burst.extend_from_slice(&600u32.to_le_bytes());
        burst.extend_from_slice(&[OP_GROUP_ZOOM, 4]);
        burst.extend_from_slice(&3000u32.to_le_bytes());
        s.peer.write_all(&burst).unwrap();
        assert_eq!(CameraControl::from_msg(&s.command(Kind::Control)), Some(CameraControl::ZoomRatio(1.1)));
        // More commands alone cannot consume the same preview again. Wait at
        // least one nominal period before sending fresh frames.
        s.control(OP_GROUP_ZOOM, &2800u32.to_le_bytes());
        s.control(OP_GROUP_ZOOM, &3000u32.to_le_bytes());
        assert_eq!(poll_one(s.helper.as_fd(),libc::POLLIN,60,false).unwrap(),0,"no extra control before a frame");
        for (applied, issued) in [(1000,1210),(0,1331),(1100,1465)] {
            s.frame_with_zoom(OC_ROLE_WIDE, applied);
            held.push(s.descriptor_with_zoom(&arena.epoch, applied));
            assert_eq!(CameraControl::from_msg(&s.command(Kind::Control)), Some(CameraControl::ZoomRatio(issued as f32/1000.0)));
        }
        s.peer.write_all(&[CMD_STILL]).unwrap();
        // A shutter with every lease held still completes the last requested target first.
        assert_eq!(CameraControl::from_msg(&s.command(Kind::Control)), Some(CameraControl::ZoomRatio(3.0)));
        let shot = s.command(Kind::Still);
        let slot = s.ring.begin_still().unwrap();
        s.ring.picture(slot).fill(0xb6);
        let frame = OcFrame { magic: OC_FRAME_MAGIC, sequence:1, timestamp_ns:800_000_000, width:sw, height:sh,
            stride:sw, format:OC_FMT_NV12, bytes:stride as u32, role:OC_ROLE_TELE3, orientation:90,
            fps:30, reserved:[shot.c,0], ..Default::default() };
        s.ring.commit_still_with_zoom(slot, &frame, 2870);
        msg::send(s.helper.as_fd(),&Msg{a:shot.c,seq:1,..Msg::new(Kind::StillFrame)},&[],None).unwrap();
        // Later zoom cannot rewrite the shutter's measured ratio while that still is waiting for a lease.
        s.control(OP_GROUP_ZOOM,&5000u32.to_le_bytes());
        assert_eq!(poll_one(s.peer.as_fd(),libc::POLLIN,60,false).unwrap(),0);
        s.control(shared_nv12::RELEASE,&held[0][..20]);
        s.expect_zoom(2870);
        assert_eq!(s.read::<3>(),[TAG_STILL_ROLE,OC_ROLE_TELE3 as u8,shared_nv12::STILL]);
        let image=s.read::<28>();
        assert_eq!(&image[..8],&arena.epoch);
        assert_eq!(read_u32_le(&image,16),read_u32_le(&held[0],16));
        assert_eq!((arena.pixel(&image,0),arena.pixel(&image,stride-1)),(0xb6,0xb6));
        for (i,body) in held.iter().enumerate().skip(1) {
            assert_eq!(arena.pixel(body,0),1+i as u8);
        }
        s.control(shared_nv12::RELEASE,&image[..20]);
        s.frame_with_zoom(OC_ROLE_TELE3, 3000);
        let _next=s.descriptor_with_zoom(&arena.epoch, 3000);
        assert_eq!(CameraControl::from_msg(&s.command(Kind::Control)), Some(CameraControl::ZoomRatio(3.3)));
        s.close();
    }

    #[test]
    fn logical_video_zoom_is_frame_paced_in_both_directions() {
        let guest = Guest::compile();
        let mode = (1280,720,30);
        let cap = Capability::V2(msg::logical_video_mode_bit(mode.0,mode.1,mode.2).unwrap());
        let mut s = Session::mode_with_zoom(&guest,cap,true,mode,WIDE,false,true);
        s.start(true);
        s.state(0);
        s.frame_with_zoom(OC_ROLE_WIDE,1000);
        s.header();
        assert_eq!(s.read::<3>(),[TAG_LOGICAL_GROUP,LOGICAL_REAR_ROLES,OC_ROLE_WIDE as u8]);
        s.preview_with_zoom(Some(OC_ROLE_WIDE as u8),1000);
        s.control(OP_GROUP_ZOOM,&600u32.to_le_bytes());
        assert_eq!(poll_one(s.helper.as_fd(),libc::POLLIN,60,false).unwrap(),0);
        for (member, feedback, applied, issued) in [(OC_ROLE_WIDE,None,1000,900),(OC_ROLE_WIDE,None,1000,810),
            (OC_ROLE_ULTRAWIDE,Some(OC_ROLE_ULTRAWIDE as u8),780,729)] {
            s.frame_with_zoom(member,applied);
            s.preview_with_zoom(feedback,applied);
            assert_eq!(CameraControl::from_msg(&s.command(Kind::Control)),Some(CameraControl::ZoomRatio(issued as f32/1000.0)));
        }
        // Newer command reverses smoothly from the last *issued* step, not stale HAL feedback.
        s.control(OP_GROUP_ZOOM,&1000u32.to_le_bytes());
        assert_eq!(poll_one(s.helper.as_fd(),libc::POLLIN,60,false).unwrap(),0);
        for (applied, issued) in [(700,802),(0,883),(790,972),(883,1000)] {
            s.frame_with_zoom(OC_ROLE_ULTRAWIDE,applied);
            s.preview_with_zoom(None,applied);
            assert_eq!(CameraControl::from_msg(&s.command(Kind::Control)),Some(CameraControl::ZoomRatio(issued as f32/1000.0)));
        }
        s.frame_with_zoom(OC_ROLE_WIDE,1000);
        s.preview_with_zoom(Some(OC_ROLE_WIDE as u8),1000);
        assert_eq!(poll_one(s.helper.as_fd(),libc::POLLIN,60,false).unwrap(),0,"settled ramp sends no duplicate control");
        s.close();
    }

    #[test]
    fn video_five_times_endpoint_hold_cancels_jitter_but_not_shutter_or_persistent_pinch() {
        let guest=Guest::compile();
        let mode=(1280,720,60);
        let cap=Capability::V2(msg::logical_video_mode_bit(mode.0,mode.1,mode.2).unwrap());
        let route=Route { milli:5000,..WIDE };
        let mut s=Session::mode_with_zoom(&guest,cap,true,mode,route,false,true);
        s.start(true);
        s.state(0);
        s.frame_with_zoom(OC_ROLE_TELE5,5000);
        s.header();
        assert_eq!(s.read::<3>(),[TAG_LOGICAL_GROUP,LOGICAL_REAR_ROLES,OC_ROLE_TELE5 as u8]);
        s.preview_with_zoom(Some(OC_ROLE_TELE5 as u8),5000);
        // Actual HD60/UHD60 small reversals cancel, even when preview advances.
        for sequence in [&[4973u32,4976][..], &[4961,4966,4973,4979][..]] {
            s.control(OP_GROUP_ZOOM,&sequence[0].to_le_bytes());
            s.frame_with_zoom(OC_ROLE_TELE5,5000);
            s.preview_with_zoom(None,5000);
            assert_eq!(poll_one(s.helper.as_fd(),libc::POLLIN,30,false).unwrap(),0);
            for target in &sequence[1..] { s.control(OP_GROUP_ZOOM,&target.to_le_bytes()); }
            s.control(OP_GROUP_ZOOM,&5000u32.to_le_bytes());
            assert_eq!(poll_one(s.helper.as_fd(),libc::POLLIN,250,false).unwrap(),0);
        }
        // No new preview/event is required to apply a deliberate persistent tiny pinch.
        s.control(OP_GROUP_ZOOM,&4980u32.to_le_bytes());
        assert_eq!(poll_one(s.helper.as_fd(),libc::POLLIN,60,false).unwrap(),0);
        assert_ne!(poll_one(s.helper.as_fd(),libc::POLLIN,200,false).unwrap(),0);
        assert_eq!(CameraControl::from_msg(&s.command(Kind::Control)),Some(CameraControl::ZoomRatio(4.98)));
        s.control(OP_GROUP_ZOOM,&5000u32.to_le_bytes());
        s.frame_with_zoom(OC_ROLE_TELE3,4980);
        s.preview_with_zoom(Some(OC_ROLE_TELE3 as u8),4980);
        assert_eq!(CameraControl::from_msg(&s.command(Kind::Control)),Some(CameraControl::ZoomRatio(5.0)));
        // Leaving the band respects ordinary frame pacing, not the hold.
        s.control(OP_GROUP_ZOOM,&4961u32.to_le_bytes());
        s.control(OP_GROUP_ZOOM,&4750u32.to_le_bytes());
        s.frame_with_zoom(OC_ROLE_TELE5,5000);
        s.preview_with_zoom(Some(OC_ROLE_TELE5 as u8),5000);
        assert_eq!(CameraControl::from_msg(&s.command(Kind::Control)),Some(CameraControl::ZoomRatio(4.75)));
        s.control(OP_GROUP_ZOOM,&5000u32.to_le_bytes());
        for (applied,issued) in [(4750,4988),(4988,5000)] {
            s.frame_with_zoom(OC_ROLE_TELE3,applied);
            s.preview_with_zoom((applied==4750).then_some(OC_ROLE_TELE3 as u8),applied);
            assert_eq!(CameraControl::from_msg(&s.command(Kind::Control)),Some(CameraControl::ZoomRatio(issued as f32/1000.0)));
        }
        // The shutter flushes the latest tiny departure without waiting 220ms.
        s.control(OP_GROUP_ZOOM,&4961u32.to_le_bytes());
        s.peer.write_all(&[CMD_STILL]).unwrap();
        assert_ne!(poll_one(s.helper.as_fd(),libc::POLLIN,150,false).unwrap(),0);
        assert_eq!(CameraControl::from_msg(&s.command(Kind::Control)),Some(CameraControl::ZoomRatio(4.961)));
        s.frame_with_zoom(OC_ROLE_TELE3,4961);
        s.preview_with_zoom(None,4961);
        s.expect_zoom(4961);
        assert_eq!(s.read::<1>(),[shared_nv12::STILL]);
        let still=s.read::<28>();
        s.control(shared_nv12::RELEASE,&still[..20]);
        assert_eq!(poll_one(s.helper.as_fd(),libc::POLLIN,250,false).unwrap(),0);
        s.control(OP_GROUP_ZOOM,&5000u32.to_le_bytes());
        s.frame_with_zoom(OC_ROLE_TELE3,4961);
        s.preview_with_zoom(None,4961);
        assert_eq!(CameraControl::from_msg(&s.command(Kind::Control)),Some(CameraControl::ZoomRatio(5.0)));
        s.control(OP_GROUP_ZOOM,&4980u32.to_le_bytes());
        assert_eq!(poll_one(s.helper.as_fd(),libc::POLLIN,30,false).unwrap(),0);
        s.close(); // Stop, never the held zoom, must be the next helper command.
    }

    #[test]
    fn video_30fps_endpoint_keeps_normal_frame_pacing() {
        let guest=Guest::compile();
        let mode=(1280,720,30);
        let cap=Capability::V2(msg::logical_video_mode_bit(mode.0,mode.1,mode.2).unwrap());
        let route=Route { milli:5000,..WIDE };
        let mut s=Session::mode_with_zoom(&guest,cap,true,mode,route,false,true);
        s.start(true);
        s.state(0);
        s.frame_with_zoom(OC_ROLE_TELE5,5000);
        s.header();
        assert_eq!(s.read::<3>(),[TAG_LOGICAL_GROUP,LOGICAL_REAR_ROLES,OC_ROLE_TELE5 as u8]);
        s.preview_with_zoom(Some(OC_ROLE_TELE5 as u8),5000);
        s.control(OP_GROUP_ZOOM,&4980u32.to_le_bytes());
        s.frame_with_zoom(OC_ROLE_TELE5,5000);
        s.preview_with_zoom(None,5000);
        assert_ne!(poll_one(s.helper.as_fd(),libc::POLLIN,150,false).unwrap(),0);
        assert_eq!(CameraControl::from_msg(&s.command(Kind::Control)),Some(CameraControl::ZoomRatio(4.98)));
        s.close();
    }

    #[test]
    fn strict_full_lease_handoff_checks_ring_after_release_and_still_times_out_if_empty() {
        let guest=Guest::compile();
        let mut s=Session::mode(&guest,Capability::None,false,(1280,720,30),WIDE,false);
        s.start(false);
        s.state(0);
        s.frame_from(OC_ROLE_WIDE,0);
        s.header();
        let mut tag=[0];
        let mut rights=recv_with_fds(s.peer.as_fd(),&mut tag,1,0).unwrap();
        assert_eq!(tag,[shared_nv12::OFFER]);
        let offer=s.read::<16>();
        let epoch:[u8;8]=offer[..8].try_into().unwrap();
        let arena=LiveArena{
            file:std::fs::File::from(rights.fds.pop().unwrap()),epoch,
            slot_bytes:u64::from(read_u32_le(&offer,8))
        };
        s.control(shared_nv12::READY,&epoch);
        let mut held=vec![s.descriptor(&epoch)];
        while held.len()<shared_nv12::SLOTS {
            s.frame_from(OC_ROLE_WIDE,0);
            held.push(s.descriptor(&epoch));
        }
        s.control(OP_SELECT_ROLE,&[OC_ROLE_ULTRAWIDE as u8]);
        assert_eq!(s.command(Kind::Start).a,OC_ROLE_ULTRAWIDE);
        s.state(0);
        // Valid exact ring sample, deliberately no Frame notification.
        s.publish_frame(OC_ROLE_ULTRAWIDE,0,0);
        std::thread::sleep(FIRST_FRAME_WAIT+Duration::from_millis(100));
        assert_eq!(poll_one(s.helper.as_fd(),libc::POLLIN,0,false).unwrap(),0,"full arena cannot prove a failed route");
        s.control(shared_nv12::RELEASE,&held.remove(0)[..20]);
        assert_eq!(s.read::<2>(),[2,OC_ROLE_ULTRAWIDE as u8]);
        s.read::<4>();
        let proof=s.descriptor(&epoch);
        assert_eq!(arena.pixel(&proof,0),s.seq as u8);
        held.push(proof);

        // An actually empty replacement must still roll back once an
        // available slot permits a bounded frame-proof window.
        s.control(OP_SELECT_ROLE,&[OC_ROLE_TELE3 as u8]);
        assert_eq!(s.command(Kind::Start).a,OC_ROLE_TELE3);
        s.state(0);
        std::thread::sleep(FIRST_FRAME_WAIT+Duration::from_millis(100));
        assert_eq!(poll_one(s.helper.as_fd(),libc::POLLIN,0,false).unwrap(),0);
        s.control(shared_nv12::RELEASE,&held.remove(0)[..20]);
        assert_eq!(s.command(Kind::Start).a,OC_ROLE_ULTRAWIDE);
        s.state(0);
        s.frame_from(OC_ROLE_ULTRAWIDE,0);
        let proof=s.descriptor(&epoch);
        assert_eq!(arena.pixel(&proof,0),s.seq as u8);
        s.close();
    }

    #[test]
    fn strict_video_keeps_first_sample_and_waits_for_preview_and_snapshot_leases() {
        let guest = Guest::compile();
        let mode = (1280,720,30);
        let cap = Capability::DynamicV2(msg::logical_video_mode_bit(mode.0,mode.1,mode.2).unwrap());
        let mut s = Session::mode_with_zoom(&guest,cap,true,mode,WIDE,false,true);
        s.start(true);
        s.state(0);
        s.frame_with_zoom(OC_ROLE_WIDE,1000);
        s.header();
        assert_eq!(s.read::<3>(),[TAG_LOGICAL_GROUP,LOGICAL_REAR_ROLES,OC_ROLE_WIDE as u8]);
        let mut tag=[0];
        let mut rights=recv_with_fds(s.peer.as_fd(),&mut tag,1,0).unwrap();
        assert_eq!(tag,[shared_nv12::OFFER],"no inline first preview");
        let offer=s.read::<16>();
        let epoch: [u8;8]=offer[..8].try_into().unwrap();
        let file=std::fs::File::from(rights.fds.pop().unwrap());
        assert_eq!(poll_one(s.peer.as_fd(),libc::POLLIN,60,false).unwrap(),0);
        // Newer ring pixels cannot replace the saved first frame while waiting for READY.
        s.frame_with_zoom(OC_ROLE_WIDE,1100);
        s.control(shared_nv12::READY,&epoch);
        let arena = LiveArena{file,epoch,slot_bytes:u64::from(s.w*s.h*3/2)};
        let first=s.descriptor_with_zoom(&epoch,1000);
        assert_eq!(arena.pixel(&first,0),1);
        let second=s.descriptor_with_zoom(&epoch,1100);
        assert_eq!(arena.pixel(&second,0),2);
        let mut held=vec![(first,1u8),(second,2u8)];
        for (full,applied) in [(false,1200u32),(true,1300u32)] {
            if full {
                while held.len()<shared_nv12::SLOTS {
                    s.frame_with_zoom(OC_ROLE_WIDE,1100);
                    held.push((s.descriptor_with_zoom(&epoch,1100),s.seq as u8));
                }
            }
            // A non-equal final zoom control proves the shutter barrier has
            // dispatched before we publish its source frame.
            s.control(OP_GROUP_ZOOM,&applied.to_le_bytes());
            s.peer.write_all(&[CMD_STILL]).unwrap();
            assert_eq!(CameraControl::from_msg(&s.command(Kind::Control)),Some(CameraControl::ZoomRatio(applied as f32/1000.0)));
            s.frame_with_zoom(OC_ROLE_WIDE,applied);
            let captured=s.seq;
            if full {
                assert_eq!(poll_one(s.peer.as_fd(),libc::POLLIN,60,false).unwrap(),0,"no V1 escape while full");
                s.control(shared_nv12::RELEASE,&held.remove(0).0[..20]);
            }
            let preview=s.descriptor_with_zoom(&epoch,applied);
            assert_eq!(arena.pixel(&preview,0),captured as u8);
            held.push((preview,captured as u8));
            if full {
                // Snapshot uses a second lease and preserves the source even
                // when newer camera pixels arrive before that lease is freed.
                s.frame_with_zoom(OC_ROLE_WIDE,1400);
                assert_eq!(poll_one(s.peer.as_fd(),libc::POLLIN,60,false).unwrap(),0);
                s.control(shared_nv12::RELEASE,&held.remove(0).0[..20]);
            }
            s.expect_zoom(applied);
            assert_eq!(s.read::<1>(),[shared_nv12::STILL]);
            let still=s.read::<28>();
            assert_eq!(&still[..8],&epoch);
            let ts=u64::from_le_bytes(still[20..28].try_into().unwrap());
            assert_eq!(ts,captured*(1_000_000_000/u64::from(s.fps)));
            assert_eq!(arena.pixel(&still,0),captured as u8);
            for (body, pixel) in &held {
                assert_eq!(arena.pixel(body,0),*pixel,"held lease changed");
            }
            s.control(shared_nv12::RELEASE,&still[..20]);
        }
        for (body, _) in held {
            s.control(shared_nv12::RELEASE,&body[..20]);
        }
        let preview=s.descriptor_with_zoom(&epoch,1400);
        assert_eq!(arena.pixel(&preview,0),s.seq as u8);
        s.close();
    }

    #[test]
    fn applied_zoom_opt_in_keeps_legacy_helper_wire_compatible() {
        let guest = Guest::compile();
        let mode=(1280,720,30);
        let cap=Capability::LegacyZoomV2(msg::logical_video_mode_bit(mode.0,mode.1,mode.2).unwrap());
        let mut s=Session::mode_with_zoom(&guest,cap,true,mode,WIDE,false,true);
        s.start(true);
        s.state(0);
        s.frame_with_zoom(OC_ROLE_WIDE,1000);
        s.header();
        assert_eq!(s.read::<3>(),[TAG_LOGICAL_GROUP,LOGICAL_REAR_ROLES,OC_ROLE_WIDE as u8]);
        s.preview(Some(OC_ROLE_WIDE as u8)); // no tag13 even if the slot sideband contains a plausible ratio
        s.control(OP_GROUP_ZOOM,&600u32.to_le_bytes());
        assert_eq!(CameraControl::from_msg(&s.command(Kind::Control)),Some(CameraControl::ZoomRatio(0.6)));
        s.frame_with_zoom(OC_ROLE_ULTRAWIDE,600);
        s.preview(Some(OC_ROLE_ULTRAWIDE as u8));
        s.close();
    }

    #[test]
    fn private_zoom_metadata_and_pacing_use_the_direct_v2_lane() {
        let guest = Guest::compile();
        let mode = (1920,1080,60);
        let cap = Capability::Private(msg::logical_video_mode_bit(mode.0,mode.1,mode.2).unwrap());
        let mut s=Session::mode_with_zoom(&guest,cap,true,mode,WIDE,false,true);
        s.start(true);
        s.state(0);
        s.frame_with_zoom(OC_ROLE_WIDE,1000);
        let (file,epoch) = s.private_offer(OC_ROLE_WIDE);
        s.control(shared_nv12::READY,&epoch);
        let arena = LiveArena{file,epoch,slot_bytes:u64::from(s.w*s.h*3/2)};
        s.control(OP_GROUP_ZOOM,&600u32.to_le_bytes());
        assert_eq!(poll_one(s.helper.as_fd(),libc::POLLIN,60,false).unwrap(),0);
        for (applied,issued) in [(1000,950),(1000,902),(0,856)] {
            s.frame_with_zoom(OC_ROLE_WIDE,applied);
            let body = s.descriptor_with_zoom(&epoch,applied);
            assert_eq!(arena.pixel(&body,0),s.seq as u8);
            assert_eq!(CameraControl::from_msg(&s.command(Kind::Control)),Some(CameraControl::ZoomRatio(issued as f32/1000.0)));
            s.control(shared_nv12::RELEASE,&body[..20]);
        }
        s.close();
    }

    #[test]
    fn force_raw_photo_keeps_the_physical_role_even_with_lph1() {
        // A process-local override exercises the real environment policy without racing parallel tests.
        if std::env::var_os("ONEIOS_CAMERA_RAW").as_deref() != Some(std::ffi::OsStr::new("1")) {
            assert!(Command::new(std::env::current_exe().unwrap()).arg("force_raw_photo_keeps_the_physical_role_even_with_lph1")
                .env("ONEIOS_CAMERA_RAW","1").status().unwrap().success());
            return;
        }
        let guest=Guest::compile(); let (pw,ph)=PHOTO.0;
        let route=Route{role:OC_ROLE_TELE3,milli:3000,physical:true};
        let s=Session::mode(&guest,Capability::Photo,true,(pw,ph,30),route,false);
        let start=s.command(Kind::Start);
        assert_eq!(start.a,route.role);
        assert_ne!(start.seq & msg::START_FLAG_RAW_STILL,0);
        s.state(0); s.close();
    }

    #[test]
    fn logical_photo_refuses_legacy_state_before_ack_and_reopens_only_the_requested_lens() {
        let guest=Guest::compile(); let (pw,ph)=PHOTO.0;
        let route=Route{role:OC_ROLE_ULTRAWIDE,milli:600,physical:true};
        let mut s=Session::mode(&guest,Capability::Photo,true,(pw,ph,30),route,false);
        assert_eq!(s.command(Kind::StartLogicalPhoto).seq,600);
        s.state(0); // plausible preview size, but no LPH1 State and no simultaneous still
        let fallback=s.command(Kind::Start); assert_eq!(fallback.a,route.role);
        assert_eq!(fallback.seq & msg::START_FLAG_RAW_STILL,0,"byte 3 only advertises a RAW reader");
        s.state(0); s.frame_from(route.role,0);
        assert_eq!(s.read::<16>().len(),16);
        let mut tag=[0];
        let rights=recv_with_fds(s.peer.as_fd(),&mut tag,1,0).unwrap();
        assert_eq!(tag,[shared_nv12::OFFER]);
        assert_eq!(rights.fds.len(),1);
        s.read::<16>();
        // Physical fallback is a camera route, not a V1 transport fallback.
        // A declined strict arena closes the connection without inline pixels.
        s.control(shared_nv12::READY,&[0;8]);
        s.command(Kind::Stop);
        msg::send(s.helper.as_fd(), &Msg::new(Kind::State), &[],None).unwrap();
        assert_eq!(s.peer.read(&mut [0;1]).unwrap(),0);
        s.server.join().unwrap();
    }

    #[test]
    fn guest_and_host_negotiate_zoom_without_fake_physical_lens_or_restart() {
        let guest = Guest::compile();
        // A legacy/partial ACK never enables the new guest control.
        for mask in ["0", "2", "58"] {
            assert!(guest.bytes(&["zoom", mask, "0", "3"]).is_empty());
        }
        let mut s = Session::open(&guest, true, true, 30, true);
        s.start(true);
        s.state(0);
        s.frame(0);
        // Unknown physical metadata must not commit tag 7 (or any image).
        assert_eq!(poll_one(s.peer.as_fd(), libc::POLLIN, 100, false).unwrap(), 0);
        s.frame_with_zoom(OC_ROLE_WIDE, 1000);
        s.header();
        let ack = s.read::<3>();
        assert_eq!(ack, [7, msg::LOGICAL_VIDEO_REAR_ROLES, OC_ROLE_WIDE as u8]);
        s.preview(Some(OC_ROLE_WIDE as u8));
        let mask = ack[1].to_string();
        let actual = ack[2].to_string();
        for zoom in [2, 3] {
            s.peer.write_all(&guest.bytes(&["zoom", &mask, &actual, &zoom.to_string()])).unwrap();
            let m = s.command(Kind::Control);
            assert_eq!(CameraControl::from_msg(&m), Some(CameraControl::ZoomRatio(zoom as f32)));
            // Deliver a Wide frame even after zoom=3. No switch is reported until
            // matching capture metadata really says Tele3. No Start/Stop on zoom.
            s.frame(OC_ROLE_WIDE);
            s.preview(None);
        }
        s.frame(OC_ROLE_TELE3);
        s.preview(Some(OC_ROLE_TELE3 as u8));
        // Zoom out directly; retain the last measured Tele3 until a new frame
        // actually comes from the ultrawide. There is still no restart.
        s.peer.write_all(&guest.bytes(&["zoom", &mask, &actual, ".6"])).unwrap();
        assert_eq!(CameraControl::from_msg(&s.command(Kind::Control)), Some(CameraControl::ZoomRatio(0.6)));
        s.frame(OC_ROLE_TELE3);
        s.preview(None);
        s.frame(OC_ROLE_ULTRAWIDE);
        s.preview(Some(OC_ROLE_ULTRAWIDE as u8));
        s.frame(0);
        s.preview(Some(0));
        s.close();

        for (advertise, offer, fps, refuse) in
            [(false, true, 30, false), (true, false, 30, false), (true, true, 60, false), (true, true, 30, true)]
        {
            let mut legacy = Session::open(&guest, advertise, offer, fps, false);
            if refuse {
                legacy.start(true);
                legacy.state(libc::ENOTSUP as u32);
            }
            legacy.start(false);
            legacy.state(0);
            legacy.first_preview(OC_ROLE_WIDE, true); // Not a tag 7 ACK.
            legacy.close();
        }
    }

    #[test]
    fn lg_v2_selects_only_the_advertised_geometry_and_rate() {
        let guest = Guest::compile();
        let stock = [
            (1280, 720, 24),
            (1280, 720, 30),
            (1280, 720, 60),
            (1920, 1080, 24),
            (1920, 1080, 30),
            (1920, 1080, 60),
            (3840, 2160, 24),
            (3840, 2160, 30),
        ];
        let mask = stock.iter().fold(0, |acc, &(w, h, f)| acc | msg::logical_video_mode_bit(w, h, f).unwrap());
        // Missing logical UHD60/HD120 still get exact physical starts, and
        // Front never joins the rear group even when its tuple is advertised.
        let front = Route { role: OC_ROLE_FRONT, milli: 1000, physical: true };
        let cases = stock.into_iter().map(|mode| (mode, WIDE, true)).chain([
            ((3840, 2160, 60), WIDE, false),
            ((1920, 1080, 120), WIDE, false),
            ((1920, 1080, 60), front, false),
        ]);
        for (mode, route, logical) in cases {
            let mut s = Session::mode(&guest, Capability::V2(mask), true, mode, route, false);
            s.start(logical);
            s.state(0);
            s.first_preview(route.role, !logical);
            s.close();
        }
    }

    #[test]
    fn real_guest_private_options_are_atomic_and_omit_raw() {
        let guest = Guest::compile();
        for (w, h, fps) in [(1920u32,1080u32,24u32), (1920,1080,30), (1920,1080,60), (3840,2160,24), (3840,2160,30), (3840,2160,60)] {
            for (role, milli) in
                [(OC_ROLE_ULTRAWIDE, 600u32), (OC_ROLE_WIDE, 1000), (OC_ROLE_TELE3, 3000), (OC_ROLE_TELE5, 5000)]
            {
                let wire = guest.private_bytes("private", (w, h, fps), role, milli);
                assert_eq!(wire.first(), Some(&MODE_BACK));
                assert_eq!(wire.last(), Some(&CMD_OPTIONS_READY));
                let mut parser = ControlStreamParser::default();
                let mut commands = Vec::new();
                for &b in &wire[1..wire.len() - 1] {
                    parser.feed(&[b], &mut commands).unwrap();
                    assert!(commands.is_empty(), "no prefix may issue a camera start");
                }
                parser.feed(&[CMD_OPTIONS_READY], &mut commands).unwrap();
                assert!(parser.native_shared_dynamic);
                assert_eq!(
                    commands,
                    [GuestCommand::NativeStart(NativeStart {
                        role: Some(role),
                        size: Some((w, h)),
                        fps: Some(fps),
                        raw: false,
                        shared_photo: false,
                        strict_nv12: false,
                        photo_group: false,
                        feedback: true,
                        applied_zoom: false,
                        logical: true,
                        private: true,
                        initial_group_zoom: Some(milli),
                        highres: None,
                    })]
                );
                // The C fixture reproduces the formerly shipped composition, with its RAW
                // capability still present when PRIVATE and shared transport are appended.
                let bad = guest.private_bytes("private-raw", (w, h, fps), role, milli);
                commands.clear();
                assert!(ControlStreamParser::default().feed(&bad[1..], &mut commands).is_err());
                assert!(commands.is_empty());
            }
        }
    }

    #[test]
    fn private_24_keeps_exact_rate_and_requires_v2_for_both_geometries() {
        let guest=Guest::compile();
        for mode in [(1920,1080,24),(3840,2160,24)] {
            let cap=Capability::Private(msg::logical_video_mode_bit(mode.0,mode.1,mode.2).unwrap());
            let mut s=Session::mode(&guest,cap,true,mode,WIDE,false);
            s.start(true);
            s.state(0);
            s.frame(OC_ROLE_WIDE);
            let (file,epoch)=s.private_offer(OC_ROLE_WIDE);
            s.control(shared_nv12::READY,&epoch);
            let arena=LiveArena{file,epoch,slot_bytes:u64::from(mode.0*mode.1*3/2)};
            s.frame(OC_ROLE_WIDE);
            let preview=s.descriptor(&epoch);
            assert_eq!(arena.pixel(&preview,0),s.seq as u8);
            s.control(shared_nv12::RELEASE,&preview[..20]);
            s.close();
            // The same request with no exact 24 capability never falls
            // back to another rate or a normal YUV route.
            let unsupported=Capability::Private(msg::logical_video_mode_bit(mode.0,mode.1,30).unwrap());
            let mut rejected=Session::mode(&guest,unsupported,true,mode,WIDE,false);
            assert_eq!(rejected.peer.read(&mut [0;1]).unwrap(),0);
            rejected.server.join().unwrap();
        }
    }
    #[test]
    fn private_start_never_falls_back_and_shared_offer_precedes_all_pixels() {
        let guest = Guest::compile();
        let cap = Capability::Private(msg::logical_video_mode_bit(W, H, 60).unwrap());
        let route = Route { role: OC_ROLE_TELE3, milli: 3000, physical: true };
        let mut s = Session::mode(&guest, cap, true, (W, H, 60), route, false);

        s.start(true);
        s.state(0);
        s.frame(0);
        assert_eq!(poll_one(s.peer.as_fd(), libc::POLLIN, 100, false).unwrap(), 0);
        s.frame(OC_ROLE_TELE3);
        let _offered = s.private_offer(OC_ROLE_TELE3);
        s.control(shared_nv12::READY, &0u64.to_le_bytes());
        s.command(Kind::Stop);
        msg::send(s.helper.as_fd(), &Msg::new(Kind::State), &[], None).unwrap();
        assert_eq!(s.peer.read(&mut [0; 1]).unwrap(), 0);
        s.server.join().unwrap();

        let mut reject = Session::mode(&guest, cap, true, (W, H, 60), route, false);

        reject.start(true);
        reject.state(libc::ENOTSUP as u32);
        // Even though this fixture advertises a physical Tele3 4K60, there is no fallback.
        assert_eq!(reject.peer.read(&mut [0; 1]).unwrap(), 0);
        reject.server.join().unwrap();
    }

    #[test]
    fn old_companion_helper_and_guest_fall_back_to_exact_primary_v2() {
        let guest = Guest::compile();
        let mode = msg::logical_video_mode_bit(W, H, 60).unwrap();
        for old_guest in [false, true] {
            let mut s =
                Session::mode(&guest, Capability::LegacyCompanion(mode, old_guest), true, (W, H, 60), WIDE, false);

            s.start(true);
            let (arena, held) = s.fill_private_arena(true);
            assert_eq!(arena.slot_bytes, proto::PRIVATE_UHD_BYTES as u64);
            let last = s.seq;
            // The exact primary stays pinned across additional production.
            s.frame(OC_ROLE_WIDE);
            assert_eq!(poll_one(s.peer.as_fd(), libc::POLLIN, 100, false).unwrap(), 0);
            for (i, body) in held.iter().enumerate() {
                assert_eq!(arena.pixel(body, 0), (last + 1 - held.len() as u64 + i as u64) as u8);
            }
            for body in held {
                s.control(shared_nv12::RELEASE, &body[..20]);
            }
            // A retained frame may now be sent; stop retires any outstanding
            // lease. Existing stop command remains live.
            s.close();
        }
    }

    #[test]
    fn private_drains_retained_backlog_after_release_and_keeps_controls_and_stop_live() {
        let guest = Guest::compile();
        let (w, h, fps) = (1920, 1080, 60);
        let cap = Capability::Private(msg::logical_video_mode_bit(w, h, fps).unwrap());
        let mut s = Session::mode(&guest, cap, true, (w, h, fps), WIDE, false);

        s.start(true);
        let (arena, held) = s.fill_private_arena(false);
        // Production ring retention is independent of the V2 slots. Fixture uses two ring
        // places; publish exactly two retained frames and send no further camera events.
        s.frame(OC_ROLE_WIDE);
        let oldest = s.seq as u8;
        s.frame(OC_ROLE_WIDE);
        let newest = s.seq as u8;
        assert_eq!(poll_one(s.peer.as_fd(), libc::POLLIN, 100, false).unwrap(), 0);
        s.control(OP_GROUP_ZOOM, &3000u32.to_le_bytes());
        assert_eq!(CameraControl::from_msg(&s.command(Kind::Control)), Some(CameraControl::ZoomRatio(3.0)));
        // Releasing two slots opens the producer/consumer backlog. Both retained frames
        // must arrive in order without a new helper Frame event or fabricated duplicate.
        s.control(shared_nv12::RELEASE, &held[0][..20]);
        s.control(shared_nv12::RELEASE, &held[1][..20]);
        let a = s.descriptor(&arena.epoch);
        let b = s.descriptor(&arena.epoch);
        assert_eq!((arena.pixel(&a, 0), arena.pixel(&b, 0)), (oldest, newest));
        // Stop must remain responsive with every arena lease held (no hidden busy loop).
        s.close();
    }

    #[test]
    fn lg_v2_nonwide_start_preserves_the_initial_view_and_original_physical_fallback() {
        let guest = Guest::compile();
        let mode = (1920, 1080, 60);
        let cap = Capability::V2(msg::logical_video_mode_bit(mode.0, mode.1, mode.2).unwrap());
        for (role, milli) in
            [(OC_ROLE_TELE3, 3000), (OC_ROLE_ULTRAWIDE, 600), (OC_ROLE_TELE5, 5000), (OC_ROLE_WIDE, 2500)]
        {
            let route = Route { role, milli, physical: true };
            let mut s = Session::mode(&guest, cap, true, mode, route, true);
            s.start(true); // Asserts exact initial framing, not just the Wide transport anchor.
            s.state(0);
            s.frame(0);
            assert_eq!(
                poll_one(s.peer.as_fd(), libc::POLLIN, 100, false).unwrap(),
                0,
                "no active sensor proof for initial {milli}"
            );
            // HAL may keep Wide at 3x in low light. This is not a Tele3 frame.
            let actual = if role == OC_ROLE_TELE3 { OC_ROLE_WIDE } else { role };
            s.first_preview(actual, false);
            // Queued physical 2.5x must never stack on top of HAL logical framing.
            assert_eq!(poll_one(s.helper.as_fd(), libc::POLLIN, 100, false).unwrap(), 0);
            s.close();
        }

        let tele = Route { role: OC_ROLE_TELE3, milli: 3000, physical: true };
        // A refused LGV2 or neutral-only LGV1 must preserve the exact
        // requested physical Tele3, never silently substitute logical 1x.
        for (cap, mode, refuse) in [(cap, mode, true), (Capability::V1, (W, H, 30), false)] {
            let mut s = Session::mode(&guest, cap, true, mode, tele, false);
            if refuse {
                s.start(true);
                s.state(libc::ENOTSUP as u32);
            }
            s.start(false);
            s.state(0);
            s.first_preview(OC_ROLE_TELE3, true);
            s.close();
        }

        // A logical parent can expose UHD30 even when the physical Tele3 does
        // not. Its mode must not appear or be issued as a standalone mode.
        let uhd = (W, H, 30);
        let cap = Capability::V2(msg::logical_video_mode_bit(W, H, 30).unwrap());
        let group_only = Route { physical: false, ..tele };
        let mut group = Session::mode(&guest, cap, true, uhd, group_only, false);
        group.start(true);
        group.state(0);
        group.first_preview(OC_ROLE_TELE3, false);
        group.close();

        let mut refused = Session::mode(&guest, cap, true, uhd, group_only, false);
        refused.start(true);
        refused.state(libc::ENOTSUP as u32);
        // No header, no pixels pretending to come from Tele3, no UHD physical fallback.
        assert_eq!(refused.peer.read(&mut [0; 1]).unwrap(), 0);
        refused.server.join().unwrap();
    }
}
