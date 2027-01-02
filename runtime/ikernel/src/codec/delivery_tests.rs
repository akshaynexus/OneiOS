// SPDX-License-Identifier: GPL-3.0-or-later

// The mock's compressed bytes are a transport fixture, not a decode or device test.
#[test]
fn camera_recording_large_idr_survives_slow_guest() {
    let _guard = TEST_SOCK_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let path = temp_sock_path("large-record");
    let listener = UnixListener::bind(&path).unwrap();
    const EXTRA: usize = 320 * 1024;
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let fd = stream.as_raw_fd();
        let pool = make_memfd(2 << 20);
        mock_hello(fd, pool.as_raw_fd(), 2 << 20, 3);
        while let Some((h, p)) = recv_ocdc(fd) {
            match h.kind {
                MSG_ENC_OPEN => {
                    let mut response = [0; 12];
                    response[..4].copy_from_slice(&h.session.to_le_bytes());
                    assert!(send_all_blocking(fd, &ocdc_message(MSG_ENC_OPENED, 77, &response)));
                }
                MSG_ENC_FEED => {
                    let mut coded = p[..8].to_vec();
                    coded.extend_from_slice(&0u32.to_le_bytes());
                    coded.extend_from_slice(&[
                        0, 0, 0, 1, 0x67, 0x64, 0, 0x28, 0xac, 0, 0, 0, 1, 0x68, 0xee, 0x3c, 0x80, 0, 0, 0, 1, 0x65,
                        0x88, 0x84, 0x21,
                    ]);
                    coded.resize(coded.len() + EXTRA, 0xaa);
                    assert!(send_all_blocking(fd, &ocdc_message(MSG_ENC_CODED, h.session, &coded)));
                }
                MSG_ENC_DRAIN => panic!("completed frame must not require EOS"),
                MSG_ENC_CLOSE => (),
                kind => panic!("unexpected request {kind}"),
            }
        }
    });
    let (handle, send, queue) = open_streaming_test_client(&path, c"/usr/sbin/cameracaptured");
    let uuid = [0x6a; 16];
    let surf = 9017;
    install_streaming_test_surface(surf);
    let mut add = VtWriter::new(cc(b"+enc"), FLAG_REQUEST, &uuid, 1);
    add.s32(cc(b",cod"), cc(b"avc1") as i32);
    send_guest_msg(handle, send, &add.into_bytes(), &[]);
    assert_eq!(param_s32(&dequeue_guest(queue), cc(b",err")), Some(0));
    let mut start = VtWriter::new(cc(b"esta"), FLAG_REQUEST, &uuid, 2);
    start.size32(cc(b",vdi"), 128, 128);
    send_guest_msg(handle, send, &start.into_bytes(), &[]);
    assert_eq!(parse_vt_header(&dequeue_guest(queue)).unwrap().msg_type, cc(b"Epba"));
    assert_eq!(param_s32(&dequeue_guest(queue), cc(b",err")), Some(0));
    let mut frame = VtWriter::new(cc(b"efrm"), FLAG_REQUEST, &uuid, 3);
    frame.s64(cc(b",frm"), 1);
    frame.para(cc(b",pts"), cc(b"=tim"), &test_time(1, 30, 1));
    frame.uuid(cc(b",uui"), &[0x88; 16]);
    send_guest_msg(handle, send, &frame.into_bytes(), &[surf]);
    assert_eq!(param_s32(&dequeue_guest(queue), cc(b",err")), Some(0));
    let describe = dequeue_guest(queue);
    let h = parse_vt_header(&describe).unwrap();
    assert_eq!(h.msg_type, cc(b"Efds"));
    let acknowledge = |h: &VtHeader| {
        let mut ack = VtWriter::new(h.msg_type, FLAG_GUEST_REPLY, &uuid, h.request);
        ack.s32(cc(b",err"), 0);
        send_guest_msg(handle, send, &ack.into_bytes(), &[]);
    };
    acknowledge(&h);

    // Wait for actual pressure, rather than guessing how long the worker needs.
    let words = queue as *const AtomicU32;
    wait_until("ring pressure", || {
        let head = unsafe { &*words.add(1) }.load(Ordering::Acquire);
        let tail = unsafe { &*words.add(2) }.load(Ordering::Acquire);
        let occupied = if tail >= head { tail - head } else { QUEUE_CAPACITY - head + tail };
        occupied > 220 * 1024
    });
    let mut full = Vec::new();
    let mut parts = 0;
    loop {
        let chunk = dequeue_guest(queue);
        let h = parse_vt_header(&chunk).unwrap();
        assert_eq!(h.msg_type, cc(b"Eemt"));
        assert_eq!(h.uuid, uuid);
        if parts == 0 {
            assert_eq!(param_s64(&chunk, cc(b",frm")), Some(1));
        }
        parts += 1;
        full.extend_from_slice(find_param(&chunk, cc(b",sbf")).unwrap().value);
        if h.flags == FLAG_HOST_REQUEST {
            acknowledge(&h);
            break;
        }
        assert_eq!(h.flags, FLAG_CONTINUATION);
        assert_eq!(h.request, 0);
        // Deliberately omit selector 4 to exercise the bounded recheck fallback.
    }
    assert!(parts > 16);
    let sample = find_atom(&full, cc(b"sbuf")).unwrap().body;
    let data = find_atom(sample, cc(b"sdat")).unwrap().body;
    assert_eq!(be32(data) as usize, 4 + EXTRA);
    assert_eq!(&data[4..8], &[0x65, 0x88, 0x84, 0x21]);
    assert_eq!(data.len(), 8 + EXTRA);
    assert!(data[8..].iter().all(|v| *v == 0xaa));
    send_guest_msg(handle, send, &VtWriter::new(cc(b"ecfr"), FLAG_REQUEST, &uuid, 4).into_bytes(), &[]);
    let reply = dequeue_guest(queue);
    assert_eq!(parse_vt_header(&reply).unwrap().msg_type, cc(b"ecfr"));
    assert_eq!(param_s32(&reply, cc(b",err")), Some(0));
    assert_eq!(close_user_client(handle), kIOReturnSuccess);
    server.join().unwrap();
    host_bridge::test_surfaces().lock().unwrap().remove(&surf);
    std::fs::remove_file(path).unwrap();
}

fn wait_until(label: &str, mut ready: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(2);
    while !ready() {
        assert!(Instant::now() < until, "timed out waiting for {label}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn finish_event(request: u64, deadline: Instant) -> SessionEvent {
    SessionEvent::EncodeFinish { msg_type: cc(b"ecfr"), request, deadline }
}

fn guest_reply(error: i32) -> GuestReply {
    GuestReply { error, uuid: [0; 16], surface_id: None }
}

struct DeliveryFixture {
    queue: Arc<Mutex<GuestQueue>>,
    session: Session,
    addr: u64,
    _backing: Box<[u32]>,
}
impl DeliveryFixture {
    fn new() -> Self {
        let mut backing = vec![0u32; QUEUE_MAP_BYTES as usize / 4].into_boxed_slice();
        backing[0] = QUEUE_CAPACITY;
        let addr = backing.as_mut_ptr() as u64;
        let queue = Arc::new(Mutex::new(GuestQueue { queue_addr: addr, notify_port: 1, ..Default::default() }));
        Self { queue, session: Session::new(cc(b"avc1"), true, Arc::new(AtomicU64::new(100))), addr, _backing: backing }
    }
    fn start_worker(&self, io: &Arc<LinkIo>, uuid: [u8; 16], sid: u32) -> std::thread::JoinHandle<()> {
        let arg = Box::new(EncodeWorkerArg {
            camera_raw_tx_grace: false,
            mirror_rate: None,
            controls: self.session.properties.controls(),
            uuid,
            codec: cc(b"avc1"),
            tiles: false,
            width: 128,
            height: 128,
            coded_w: 128,
            coded_h: 128,
            output_sample_bytes: 1,
            host_session: sid,
            shared: self.session.shared.clone(),
            queue: self.queue.clone(),
            io: io.clone(),
            next_req: self.session.next_host_req.clone(),
        });
        std::thread::spawn(move || {
            encode_worker_entry(Box::into_raw(arg).cast());
        })
    }

    fn send(&self, data: &[u8], req: u64, budget: Duration) -> Result<(), delivery::Fault> {
        delivery::send_sample(&self.session.shared, &self.queue, &[7; 16], req, 4, &[8; 16], false, 0, data, budget)
    }
}

#[test]
fn late_read_keeps_whole_group_ahead_of_control() {
    let f = DeliveryFixture::new();
    let data = (0..400_000).map(|i| (i % 247) as u8).collect::<Vec<_>>();
    assert_eq!(f.send(&data, 103, Duration::from_millis(45)), Err(delivery::Fault::PublicationTimeout));
    assert!(f.queue.lock().unwrap().awaiting_output.contains(&([7; 16], 103)));
    assert!(f.queue.lock().unwrap().enqueue(b"next control"));
    let mut reassembled = Vec::new();
    let mut finals = 0;
    loop {
        let wire = dequeue_guest(f.addr);
        if wire == b"next control" {
            break;
        }
        let h = parse_vt_header(&wire).unwrap();
        assert_eq!(h.msg_type, cc(b"Eemt"));
        if h.flags == FLAG_HOST_REQUEST {
            finals += 1;
            assert_eq!(h.request, 103);
        } else {
            assert_eq!(h.flags, FLAG_CONTINUATION);
        }
        reassembled.extend_from_slice(find_param(&wire, cc(b",sbf")).unwrap().value);
        f.queue.lock().unwrap().pump(); // ready-for-messages behavior after timeout
    }
    assert_eq!(reassembled, data);
    assert_eq!(finals, 1);
    let q = f.queue.lock().unwrap();
    assert!(q.pending.is_empty());
    assert_eq!(q.pending_bytes, 0);
}

#[test]
fn pressure_rejects_unstarted_group_without_sending_prefix() {
    let f = DeliveryFixture::new();
    {
        let mut q = f.queue.lock().unwrap();
        while q.pending.is_empty() {
            assert!(q.enqueue(&[42; MAX_GUEST_MESSAGE]));
        }
        while q.pending.len() < 4300 {
            assert!(q.enqueue(b"older control"));
        }
    }
    let (p, n) = {
        let q = f.queue.lock().unwrap();
        (q.published, q.pending.len())
    };
    assert_eq!(
        f.send(&[99; 32_000], 104, Duration::from_millis(20)),
        Err(delivery::Fault::AdmissionTimeout { drop_queued: true })
    );
    let q = f.queue.lock().unwrap();
    assert_eq!((q.published, q.pending.len()), (p, n + 1));
    let err = q.pending.back().unwrap();
    assert_eq!(param_s32(err, cc(b",err")), Some(VT_ENCODER_MALFUNCTION));
    assert!(find_param(err, cc(b",sbf")).is_none());
    assert!(q.awaiting_output.contains(&([7; 16], 104))); // the negative completion still carries its own callback
}

#[test]
fn stop_releases_worker_even_on_sustained_pressure() {
    let f = DeliveryFixture::new();
    std::thread::scope(|s| {
        let work = s.spawn(|| f.send(&vec![9; 400_000], 102, Duration::from_secs(5)));
        wait_until("pending sample", || !f.queue.lock().unwrap().pending.is_empty());
        let (lock, cv) = &*f.session.shared;
        lock.lock().unwrap().stopping = true;
        cv.notify_all();
        let now = Instant::now();
        assert_eq!(work.join().unwrap(), Err(delivery::Fault::Stopped));
        assert!(now.elapsed() < Duration::from_millis(500));
    });
}

#[test]
fn oversized_sample_has_only_a_negative_completion() {
    let f = DeliveryFixture::new();
    std::thread::scope(|s| {
        let work = s.spawn(|| f.send(&vec![0; (64 << 20) + 1], 107, Duration::from_secs(2)));
        let msg = dequeue_guest(f.addr);
        assert_eq!(param_s32(&msg, cc(b",err")), Some(VT_ENCODER_MALFUNCTION));
        assert!(find_param(&msg, cc(b",sbf")).is_none());
        assert_eq!(parse_vt_header(&msg).unwrap().flags, FLAG_HOST_REQUEST);
        let (lock, cv) = &*f.session.shared;
        {
            let mut g = lock.lock().unwrap();
            assert_eq!(g.awaited_request, 107);
            g.reply = Some(guest_reply(0));
        }
        cv.notify_all();
        assert_eq!(work.join().unwrap(), Err(delivery::Fault::TooLarge));
    });
}

#[test]
fn slow_reader_reassembles_megabyte_with_real_queue_and_late_ack_cannot_match() {
    let f = DeliveryFixture::new();
    let uuid = [7; 16];
    assert_eq!(f.send(&[1, 2, 3], 900, Duration::from_millis(10)), Err(delivery::Fault::ReplyTimeout));
    assert_eq!(parse_vt_header(&dequeue_guest(f.addr)).unwrap().request, 900);
    let payload = (0..1_280_000).map(|i| ((i * 31) % 251) as u8).collect::<Vec<_>>();
    std::thread::scope(|s| {
        let work = s.spawn(|| f.send(&payload, 901, Duration::from_secs(2)));
        let mut restored = Vec::new();
        let mut pieces = 0;
        loop {
            let wire = dequeue_guest(f.addr);
            let h = parse_vt_header(&wire).unwrap();
            assert_eq!(h.uuid, uuid);
            if pieces == 0 {
                let mut q = f.queue.lock().unwrap();
                q.ack_output(&uuid, 900);
                assert!(q.awaiting_output.contains(&(uuid, 901)));
                drop(q);
                let mut g = f.session.shared.0.lock().unwrap();
                assert!(!g.accept_reply(900, guest_reply(-999)));
            }
            pieces += 1;
            restored.extend_from_slice(find_param(&wire, cc(b",sbf")).unwrap().value);
            if h.flags == FLAG_HOST_REQUEST {
                assert_eq!(h.request, 901);
                f.queue.lock().unwrap().ack_output(&uuid, h.request);
                let (lock, cv) = &*f.session.shared;
                assert!(lock.lock().unwrap().accept_reply(901, guest_reply(0)));
                cv.notify_all();
                break;
            }
            assert_eq!((h.request, h.flags), (0, FLAG_CONTINUATION));
            if pieces % 15 == 0 {
                std::thread::sleep(Duration::from_millis(2));
            }
            // No ready-for-messages callback: worker must see the moving ring head.
        }
        assert_eq!(restored, payload);
        assert!(pieces > 70);
        assert!(work.join().unwrap().is_ok());
        assert!(!f.queue.lock().unwrap().has_output(&uuid));
    });
}

#[test]
fn finish_deadline_interrupts_wait_and_guest_rejection_is_distinct() {
    let f = DeliveryFixture::new();
    let (lock, cv) = &*f.session.shared;
    std::thread::scope(|s| {
        let work = s.spawn(|| f.send(b"frame", 321, Duration::from_secs(4)));
        let h = parse_vt_header(&dequeue_guest(f.addr)).unwrap();
        assert_eq!(h.request, 321);
        let now = Instant::now();
        lock.lock().unwrap().events.push_back(finish_event(8, now + Duration::from_millis(25)));
        cv.notify_all();
        assert_eq!(work.join().unwrap(), Err(delivery::Fault::ReplyTimeout));
        assert!(now.elapsed() < Duration::from_millis(300));
    });
    lock.lock().unwrap().events.clear();
    std::thread::scope(|s| {
        let work = s.spawn(|| f.send(b"frame", 322, Duration::from_secs(2)));
        let h = parse_vt_header(&dequeue_guest(f.addr)).unwrap();
        assert_eq!(h.request, 322);
        assert!(lock.lock().unwrap().accept_reply(322, guest_reply(-12912)));
        cv.notify_all();
        assert_eq!(work.join().unwrap(), Err(delivery::Fault::Guest(-12912)));
    });
}

#[test]
fn reserved_finish_survives_saturation_and_out_of_order_callbacks() {
    let f = DeliveryFixture::new();
    let uuid = [7; 16];
    let mut q = f.queue.lock().unwrap();
    while q.pending.is_empty() {
        assert!(q.enqueue(&[42; MAX_GUEST_MESSAGE]));
    }
    assert!(q.reserve_finish(&uuid, 55, cc(b"ecfr")));
    assert!(!q.reserve_finish(&uuid, 55, cc(b"ecfr")));
    q.awaiting_output.insert((uuid, 100));
    q.awaiting_output.insert((uuid, 101));
    q.ack_output(&uuid, 101);
    assert!(q.has_output(&uuid));
    q.ack_output(&[8; 16], 100);
    assert!(q.has_output(&uuid));
    q.ack_output(&uuid, 100);
    assert!(!q.has_output(&uuid));
    while q.enqueue(b"fill control") {}
    assert!(!q.reserve_finish(&uuid, 56, cc(b"ecfr")));
    q.cancel_finishes(&uuid);
    assert!(q.finish_slots.is_empty());
    let final_status = q.pending.back().unwrap();
    assert_eq!(parse_vt_header(final_status).unwrap().request, 55);
    assert_eq!(param_s32(final_status, cc(b",err")), Some(VT_ENCODER_MALFUNCTION));
}

#[test]
fn terminal_host_encoder_error_rejects_new_inputs_and_returns_accepted_ones_once() {
    let item = |id| test_frame(id, 7);
    let f = DeliveryFixture::new();
    let other = DeliveryFixture::new();
    let mut g = f.session.shared.0.lock().unwrap();
    g.enc_frames.push_back(item(1));
    g.events.push_back(SessionEvent::EncodeFrame(item(2)));
    g.events.push_back(finish_event(7, Instant::now() + Duration::from_secs(2)));
    g.events.push_back(SessionEvent::EncodeFrame(item(3)));
    g.events.push_back(SessionEvent::EncodedPacket { pts: 1, flags: 0, data: vec![3] });
    assert!(g.can_queue_encode());
    assert!(g.fail_encoder(VT_ENCODER_MALFUNCTION));
    assert!(!g.fail_encoder(VT_ENCODER_MALFUNCTION));
    assert!(!g.can_queue_encode());
    assert!(matches!(g.next_encode_event(), Some(SessionEvent::EncodeError(VT_ENCODER_MALFUNCTION))));
    assert_eq!(g.failed_encode_inputs().iter().map(|f| f.frame_id).collect::<Vec<_>>(), [1, 2, 3]);
    assert!(g.failed_encode_inputs().is_empty());
    assert!(matches!(g.next_encode_event(), Some(SessionEvent::EncodeFinish { request: 7, .. })));
    assert!(g.next_encode_event().is_none());
    assert!(other.session.shared.0.lock().unwrap().can_queue_encode());
}

fn test_frame(frame_id: i64, surface_id: u32) -> EncodeFrameItem {
    EncodeFrameItem {
        force_key: false,
        restore: false,
        airplay_flags: false,
        sync_interval: u32::MAX,
        bitrate: 0,
        frame_id,
        host_pts_us: 0,
        uuid: [8; 16],
        pts: [0; 24],
        duration: [0; 24],
        surface_id,
        origin_x: 0,
        origin_y: 0,
        area_w: 128,
        area_h: 128,
    }
}

fn stability_mem_fd() -> OwnedFd {
    std::fs::OpenOptions::new().read(true).write(true).open("/dev/null").unwrap().into()
}

fn stability_mem_io() -> Arc<LinkIo> {
    Arc::new(LinkIo::new(stability_mem_fd(), stability_mem_fd()))
}

fn host_opened(io: &LinkIo, sid: u32, tag: u32, error: i32, coding: u32) {
    let payload = [tag.to_le_bytes(), error.to_le_bytes(), coding.to_le_bytes()].concat();
    dispatch_host_message(io, OcdcHeader { kind: MSG_ENC_OPENED, flags: 0, session: sid, len: 12 }, &payload);
}

fn tx_headers(io: &LinkIo) -> Vec<(u16, u32)> {
    io.tx
        .lock()
        .unwrap()
        .iter()
        .map(|(packet, _)| {
            let h = OcdcHeader::decode(packet).unwrap();
            (h.kind, h.session)
        })
        .collect()
}

#[test]
fn late_successful_opens_close_exact_orphans_and_live_open_keeps_ownership() {
    let io = stability_mem_io();
    for (tag, sid) in [(1, 71), (2, 72)] {
        assert_eq!(io.open_sync(MSG_ENC_OPEN, &[], Duration::ZERO), None);
        host_opened(&io, sid, tag, 0, 0);
    }
    // Failure allocated nothing; no close should appear. The subsequent live
    // open claims its own successful reply, without closing an older session.
    host_opened(&io, 0, 2, VT_ENCODER_MALFUNCTION, 0);
    std::thread::scope(|scope| {
        let rx = scope.spawn(|| io.open_sync(MSG_ENC_OPEN, &[], Duration::from_secs(2)));
        wait_until("live open", || io.pending_opens.lock().unwrap().contains_key(&3));
        host_opened(&io, 73, 3, 0, 0);
        assert_eq!(rx.join().unwrap(), Some((73, 0, 0)));
    });
    assert_eq!(
        tx_headers(&io),
        [(MSG_ENC_OPEN, 1), (MSG_ENC_CLOSE, 71), (MSG_ENC_OPEN, 2), (MSG_ENC_CLOSE, 72), (MSG_ENC_OPEN, 3)]
    );
}

#[test]
fn timed_out_drain_retires_route_before_reuse_and_ignores_late_eos_and_error() {
    let mut f = DeliveryFixture::new();
    let io = stability_mem_io();
    let uuid = [0x51; 16];
    let sid = 71;
    f.session.host_session = sid;
    let shared = f.session.shared.clone();
    io.session_routes.lock().unwrap().insert(sid, (true, shared.clone()));
    assert!(f.queue.lock().unwrap().reserve_finish(&uuid, 9, cc(b"ecfr")));
    {
        let mut g = shared.0.lock().unwrap();
        g.draining = true;
        g.finish_req = Some((cc(b"ecfr"), 9, Instant::now()));
    }
    let worker = f.start_worker(&io, uuid, sid);
    let wire = dequeue_guest(f.addr);
    assert_eq!(parse_vt_header(&wire).unwrap().request, 9);
    assert_eq!(param_s32(&wire, cc(b",err")), Some(VT_ENCODER_MALFUNCTION));
    assert!(!io.session_routes.lock().unwrap().contains_key(&sid));
    {
        let mut g = shared.0.lock().unwrap();
        assert!(g.reopen_after_timeout);
        assert!(!g.can_queue_encode());
        g.stopping = true;
    }
    shared.1.notify_all();
    worker.join().unwrap();

    // Same guest object/UUID, not an unrelated session. This is the actual
    // retirement gate that ensure_encoder uses before opening a new epoch.
    assert!(Client::retire_encoder(&io, &f.queue, &mut f.session, &uuid));
    let next = &f.session;
    assert_eq!(next.host_session, 0);
    assert!(!Arc::ptr_eq(&next.shared, &shared));
    io.session_routes.lock().unwrap().insert(sid + 1, (true, next.shared.clone()));
    for kind in [MSG_ENC_EOS, MSG_ENC_ERROR] {
        dispatch_host_message(&io, OcdcHeader { kind, flags: 0, session: sid, len: 0 }, &[]);
    }
    assert!(next.shared.0.lock().unwrap().can_queue_encode());
    // Two wire terminals for one valid drain must produce just one event in the next session.
    next.shared.0.lock().unwrap().draining = true;
    for _ in 0..2 {
        dispatch_host_message(&io, OcdcHeader { kind: MSG_ENC_EOS, flags: 0, session: sid + 1, len: 0 }, &[]);
    }
    let mut g = next.shared.0.lock().unwrap();
    assert!(matches!(g.events.pop_front(), Some(SessionEvent::EncodeEos)));
    assert!(g.events.is_empty());
    assert!(g.can_queue_encode());
    drop(g);
    io.close_route(sid, &shared);
    assert_eq!(tx_headers(&io), [(MSG_ENC_CLOSE, sid)], "retiring and tearing down must not double-close");
}

#[test]
fn acknowledged_frame_error_still_fails_its_completion_only() {
    let _guard = TEST_SOCK_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let f = DeliveryFixture::new();
    let uuid = [0xa3; 16];
    let surf = 2000090;
    install_streaming_test_surface(surf);
    host_bridge::test_surfaces().lock().unwrap().get_mut(&surf).unwrap().layout.plane_count = 1;
    for req in [4, 5] {
        assert!(f.queue.lock().unwrap().reserve_finish(&uuid, req, cc(b"ecfr")));
    }
    {
        let mut g = f.session.shared.0.lock().unwrap();
        g.events.push_back(SessionEvent::EncodeFrame(EncodeFrameItem {
            force_key: true,
            pts: test_time(1, 30, 1),
            duration: test_time(1, 30, 1),
            ..test_frame(1, surf)
        }));
        for request in [4, 5] {
            g.events.push_back(finish_event(request, Instant::now() + HOST_WAIT_TIMEOUT));
        }
    }
    f.session.next_host_req.store(170, Ordering::Relaxed);
    let worker = f.start_worker(&stability_mem_io(), uuid, 77);
    let frame = dequeue_guest(f.addr);
    let msg = parse_vt_header(&frame).unwrap();
    assert_eq!(msg.msg_type, cc(b"Eemt"));
    assert_eq!(param_s32(&frame, cc(b",err")), Some(VT_ENCODER_MALFUNCTION));
    f.queue.lock().unwrap().ack_output(&uuid, msg.request);
    assert!(f.session.shared.0.lock().unwrap().accept_reply(msg.request, guest_reply(0)));
    f.session.shared.1.notify_all();
    for (req, err) in [(4, VT_ENCODER_MALFUNCTION), (5, 0)] {
        let fin = dequeue_guest(f.addr);
        let h = parse_vt_header(&fin).unwrap();
        assert_eq!((h.msg_type, h.request), (cc(b"ecfr"), req));
        assert_eq!(param_s32(&fin, cc(b",err")), Some(err));
    }
    f.session.shared.0.lock().unwrap().stopping = true;
    f.session.shared.1.notify_all();
    worker.join().unwrap();
    host_bridge::test_surfaces().lock().unwrap().remove(&surf);
}

#[test]
fn format_reopen_busy_preserves_epoch_and_succeeds_after_old_ack() {
    let _guard = TEST_SOCK_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let mut f = DeliveryFixture::new();
    let uuid = [0xc3; 16];
    f.session.host_session = 77;
    f.session.width = 128;
    f.session.height = 128;
    f.queue.lock().unwrap().awaiting_output.insert((uuid, 123));
    let io = stability_mem_io();
    // As in open_encoder_session, a live host session owns its route until retired.
    io.session_routes.lock().unwrap().insert(f.session.host_session, (true, f.session.shared.clone()));
    let mut c = Client {
        next_callback: Arc::new(AtomicU64::new(200)),
        submit_reply_lost: false,
        send_addr: 0,
        send_cap: 0,
        queue: f.queue.clone(),
        decode_codecs: 0,
        encode_codecs: 3,
        avconferenced: false,
        display_avc: false,
        backend_name: String::from("memory fixture"),
        pool: Arc::new(ReadonlyPool { base: ptr::null(), size: 0, _fd: stability_mem_fd() }),
        io: io.clone(),
        io_thread: None,
        sessions: HashMap::from([(uuid, f.session)]),
        registered_uuids: 0,
    };
    let assert_busy = |client: &mut Client| {
        assert_eq!(client.ensure_encoder(&uuid, cc(b"x420")), VT_ENCODER_MALFUNCTION);
        assert_eq!(client.sessions[&uuid].host_session, 77);
        assert!(client.sessions[&uuid].encode_open_error.is_none());
        assert!(io.tx.lock().unwrap().is_empty());
    };
    assert_busy(&mut c);
    let mut ack = VtWriter::new(cc(b"Eemt"), FLAG_GUEST_REPLY, &uuid, 123);
    ack.s32(cc(b",err"), 0);
    c.handle_message(&ack.into_bytes(), &[]);
    assert!(!f.queue.lock().unwrap().has_output(&uuid));
    // An event owned by the worker can still publish an output. No old ACK
    // alone may allow that active epoch to be retired.
    let shared = c.sessions[&uuid].shared.clone();
    shared.0.lock().unwrap().encoder_working = true;
    assert_busy(&mut c);
    shared.0.lock().unwrap().encoder_working = false;
    // The reservation remains authoritative until the terminal status is
    // queued, even if there are no pending pixel inputs or output callbacks.
    assert!(f.queue.lock().unwrap().reserve_finish(&uuid, 124, cc(b"ecfr")));
    assert_busy(&mut c);
    assert!(f.queue.lock().unwrap().enqueue_status(cc(b"ecfr"), &uuid, 124, 0));

    std::thread::scope(|scope| {
        let host = scope.spawn(|| {
            let mut tag = None;
            wait_until("new encoder open", || {
                tag = tx_headers(&io).into_iter().find_map(|(kind, tag)| (kind == MSG_ENC_OPEN).then_some(tag));
                tag.is_some()
            });
            host_opened(&io, 78, tag.unwrap(), 0, 1);
        });
        assert_eq!(c.ensure_encoder(&uuid, cc(b"x420")), 0);
        host.join().unwrap();
    });
    assert!(c.sessions[&uuid].ten_bit);
    assert_eq!(c.sessions[&uuid].host_session, 78);
    assert_eq!(tx_headers(&io), [(MSG_ENC_CLOSE, 77), (MSG_ENC_OPEN, 1)]);
    Client::teardown_session(&io, c.sessions.get_mut(&uuid).unwrap());
}

#[test]
fn raw_encoder_tx_budget_counts_partial_packet_and_preserves_stop_order() {
    let io = stability_mem_io();
    let first = Arc::new(vec![1; 20]);
    let next = Arc::new(vec![2; 20]);
    let mut stats = EncodeFrameStats::default();
    let sent = io.enqueue_tx(first, Some(32));
    assert_eq!(sent, Ok(20));
    assert!(stats.note_feed(sent));
    io.tx.lock().unwrap().front_mut().unwrap().1 = 19;
    // Only one byte remains to send, but the entire allocation is retained.
    let refused = io.enqueue_tx(next.clone(), Some(32));
    assert_eq!(refused, Err(TxError::Budget { resident_bytes: 20, attempted_bytes: 40 }));
    assert!(!stats.note_feed(refused));
    let drain = ocdc_message(MSG_ENC_DRAIN, 7, &[]);
    assert!(io.send(drain));
    let mut tx = io.tx.lock().unwrap();
    assert_eq!(tx.len(), 2);
    assert_eq!(tx[0].0[0], 1);
    assert_eq!(OcdcHeader::decode(&tx[1].0).unwrap().kind, MSG_ENC_DRAIN);
    tx.pop_front();
    tx.pop_front();
    drop(tx);
    assert!(stats.note_feed(io.enqueue_tx(next.clone(), Some(32))));
    io.dead.store(true, Ordering::Release);
    let refused = io.enqueue_tx(next, Some(32));
    assert_eq!(refused, Err(TxError::DeadLink));
    assert!(!stats.note_feed(refused));
    assert_eq!(stats.queued_to_host_link, 2);
    assert_eq!((stats.raw_tx_budget, stats.raw_tx_dead), (1, 1));
    assert_eq!((stats.raw_tx_resident_peak_bytes, stats.raw_tx_rejected_peak_bytes), (20, 40));
}

fn pressure_fixture() -> (Arc<LinkIo>, Arc<(Mutex<SessionShared>, Condvar)>, Arc<Vec<u8>>, TxError) {
    let io = stability_mem_io();
    let shared = Session::new(cc(b"avc1"), true, Arc::new(AtomicU64::new(1))).shared;
    let packet = Arc::new(vec![2; 20]);
    assert_eq!(io.enqueue_tx(Arc::new(vec![1; 20]), Some(32)), Ok(20));
    let refused = io.enqueue_tx(packet.clone(), Some(32)).unwrap_err();
    (io, shared, packet, refused)
}

fn pressure_retry(
    io: &Arc<LinkIo>,
    shared: &Arc<(Mutex<SessionShared>, Condvar)>,
    packet: &Arc<Vec<u8>>,
    refused: TxError,
    wait: Duration,
) -> std::thread::JoinHandle<Result<usize, TxError>> {
    let worker_io = io.clone();
    let shared = shared.clone();
    let packet = packet.clone();
    let t = std::thread::spawn(move || {
        worker_io.retry_encode_frame(77, &shared, &packet, 32, Instant::now() + wait, refused)
    });
    wait_until("raw TX retry registration", || io.tx_waiters.lock().unwrap().contains_key(&77));
    t
}

#[test]
fn raw_camera_retry_grace_does_not_repeat_in_continuously_full_burst() {
    let mut burst = RawTxBurst::default();
    let pressure = Err(TxError::Budget { resident_bytes: 20, attempted_bytes: 40 });
    assert!(burst.should_retry(&pressure));
    // A successful retry only consumes the current grace; the worker does
    // not feed that retry output into the immediate-admission state machine.
    let recovered = Ok(20);
    let mut stats = EncodeFrameStats::default();
    stats.note_pressure_wait(20, &recovered);
    assert!(stats.note_feed(recovered));
    for _ in 0..64 {
        assert!(!burst.should_retry(&pressure));
    }
    assert!(!burst.should_retry(&Ok(20)));
    assert!(burst.should_retry(&pressure));
    assert!(!burst.should_retry(&Err(TxError::DeadLink)));
    assert!(!burst.should_retry(&pressure));
}

#[test]
fn raw_camera_retry_recovers_one_original_packet_before_finish() {
    let (io, shared, packet, refused) = pressure_fixture();
    let worker = pressure_retry(&io, &shared, &packet, refused, Duration::from_secs(2));
    // The session's Finish becomes visible while the worker is blocked.
    // Its event cannot overtake the active frame.
    {
        let mut g = shared.0.lock().unwrap();
        g.events.push_back(finish_event(123, Instant::now() + Duration::from_secs(1)));
        shared.1.notify_all();
    }
    // Only complete writes release the underlying allocation.
    io.tx.lock().unwrap().front_mut().unwrap().1 = 19;
    io.wake_tx_waiters();
    assert_eq!(io.tx.lock().unwrap().len(), 1);
    io.tx.lock().unwrap().pop_front();
    io.wake_tx_waiters();
    let sent = worker.join().unwrap();
    assert_eq!(sent, Ok(20));
    let mut stats = EncodeFrameStats::default();
    stats.note_pressure_wait(20, &sent);
    assert!(stats.note_feed(sent));
    assert_eq!((stats.queued_to_host_link, stats.raw_tx_budget, stats.raw_tx_wait_recovered), (1, 0, 1));
    assert!(io.tx_waiters.lock().unwrap().is_empty());
    assert!(matches!(
        shared.0.lock().unwrap().next_encode_event(),
        Some(SessionEvent::EncodeFinish { request: 123, .. })
    ));
    assert!(io.send(ocdc_message(MSG_ENC_DRAIN, 77, &[])));
    let tx = io.tx.lock().unwrap();
    assert_eq!(tx.len(), 2);
    assert!(Arc::ptr_eq(&tx[0].0, &packet));
    assert_eq!(OcdcHeader::decode(&tx[1].0).unwrap().kind, MSG_ENC_DRAIN);
}

#[test]
fn raw_camera_retry_times_out_if_only_partial_write_progress() {
    let (io, shared, packet, refused) = pressure_fixture();
    let worker = pressure_retry(&io, &shared, &packet, refused, Duration::from_millis(200));
    io.tx.lock().unwrap().front_mut().unwrap().1 = 19;
    // Even spurious wakes must not extend the absolute deadline.
    io.wake_tx_waiters();
    io.wake_tx_waiters();
    let sent = worker.join().unwrap();
    assert_eq!(sent, Err(TxError::Budget { resident_bytes: 20, attempted_bytes: 40 }));
    let mut stats = EncodeFrameStats::default();
    stats.note_pressure_wait(20, &sent);
    assert!(!stats.note_feed(sent));
    assert_eq!((stats.queued_to_host_link, stats.raw_tx_budget, stats.raw_tx_wait_timed_out), (0, 1, 1));
    assert_eq!(io.tx.lock().unwrap().len(), 1);
    assert!(io.tx_waiters.lock().unwrap().is_empty());
}

#[test]
fn raw_camera_retry_cancels_on_stop_fault_and_dead_link() {
    for cancellation in 0..3 {
        let (io, shared, packet, refused) = pressure_fixture();
        let worker = pressure_retry(&io, &shared, &packet, refused, Duration::from_secs(2));
        if cancellation == 2 {
            io.wake_all_waiters();
        } else {
            let mut g = shared.0.lock().unwrap();
            if cancellation == 0 {
                g.stopping = true;
            } else {
                assert!(g.fail_encoder(VT_ENCODER_MALFUNCTION));
            }
            shared.1.notify_all();
        }
        let sent = worker.join().unwrap();
        assert_eq!(sent, Err(if cancellation == 2 { TxError::DeadLink } else { TxError::Cancelled }));
        assert_eq!(io.tx.lock().unwrap().len(), 1);
        assert!(io.tx_waiters.lock().unwrap().is_empty());
    }
}

#[test]
fn raw_camera_retry_never_admits_past_existing_finish_deadline() {
    let (io, shared, packet, refused) = pressure_fixture();
    // Already expired Finish must reject the pending frame even if the
    // writer freed space before the retry's first check.
    shared.0.lock().unwrap().events.push_back(finish_event(456, Instant::now()));
    io.tx.lock().unwrap().pop_front();
    let sent = io.retry_encode_frame(77, &shared, &packet, 32, Instant::now() + Duration::from_secs(2), refused);
    assert_eq!(sent, Err(TxError::Budget { resident_bytes: 20, attempted_bytes: 40 }));
    assert!(io.tx.lock().unwrap().is_empty());
    assert!(io.tx_waiters.lock().unwrap().is_empty());
    // Verify the lower-level admission guard too: acquiring the TX lock
    // only after a deadline expires cannot admit a packet.
    assert!(matches!(io.enqueue_tx_before(packet, Some(32), Some(Instant::now())), Err(TxError::Budget { .. })));
    assert!(io.tx.lock().unwrap().is_empty());
}

#[test]
fn encoder_diagnostics_distinguish_surface_access_pack_and_finish_outcome() {
    let mut stats = EncodeFrameStats::default();
    assert!(stats.note_surface(Some(true)));
    assert!(!stats.note_surface(None));
    assert!(!stats.note_surface(Some(false)));
    stats.note_finish(VT_ENCODER_MALFUNCTION);
    stats.note_finish(0);
    assert_eq!(
        stats,
        EncodeFrameStats {
            surface_access_failed: 1,
            surface_pack_failed: 1,
            finish_ok: 1,
            finish_error: 1,
            last_finish_error: Some(VT_ENCODER_MALFUNCTION),
            ..EncodeFrameStats::default()
        },
    );
}

#[test]
fn encoder_diagnostic_lines_fit_fixed_bridge_log_buffer() {
    // Account for the "ikernel: codec: " prefix plus newline.
    let stats = EncodeFrameStats {
        queued_to_host_link: u64::MAX,
        pts_invalid: u64::MAX,
        surface_access_failed: u64::MAX,
        surface_pack_failed: u64::MAX,
        raw_tx_budget: u64::MAX,
        raw_tx_dead: u64::MAX,
        raw_tx_wait_recovered: u64::MAX,
        raw_tx_wait_timed_out: u64::MAX,
        raw_tx_wait_cancelled: u64::MAX,
        control_tx_dead: u64::MAX,
        raw_tx_resident_peak_bytes: usize::MAX,
        raw_tx_rejected_peak_bytes: usize::MAX,
        host_fault_frames: u64::MAX,
        finish_timeout_frames: u64::MAX,
        eos_unreturned_frames: u64::MAX,
        output_description_failed: u64::MAX,
        output_delivery_failed: u64::MAX,
        finish_ok: u64::MAX,
        finish_error: u64::MAX,
        last_finish_error: Some(i32::MIN),
    };
    for line in stats.summary(u32::MAX, usize::MAX) {
        assert!(line.len() + b"ikernel: codec: ".len() + 1 <= 320, "truncated diagnostic: {line}");
    }
}
