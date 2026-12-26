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
        let (h, p) = recv_ocdc(fd).unwrap();
        assert_eq!(h.kind, MSG_HELLO);
        assert_eq!(p, OCDC_VERSION.to_le_bytes());
        let mut body = Vec::new();
        body.extend_from_slice(&OCDC_VERSION.to_le_bytes());
        body.extend_from_slice(&0x0fu32.to_le_bytes());
        body.extend_from_slice(&(2u64 << 20).to_le_bytes());
        body.extend_from_slice(b"mock-mediacodec");
        let mut wire =
            OcdcHeader { kind: MSG_HELLO_REPLY, flags: 3, session: 0, len: body.len() as u32 }.encode().to_vec();
        wire.extend(body);
        send_with_fd(fd, &wire, pool.as_raw_fd());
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
    let mut ack = VtWriter::new(h.msg_type, FLAG_GUEST_REPLY, &uuid, h.request);
    ack.s32(cc(b",err"), 0);
    send_guest_msg(handle, send, &ack.into_bytes(), &[]);

    // Wait for actual pressure, rather than guessing how long the worker needs.
    let words = queue as *const AtomicU32;
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let head = unsafe { &*words.add(1) }.load(Ordering::Acquire);
        let tail = unsafe { &*words.add(2) }.load(Ordering::Acquire);
        let occupied = if tail >= head { tail - head } else { QUEUE_CAPACITY - head + tail };
        if occupied > 220 * 1024 {
            break;
        }
        assert!(Instant::now() < deadline, "fixture did not reach ring pressure");
        std::thread::sleep(Duration::from_millis(1));
    }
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
            let mut ack = VtWriter::new(h.msg_type, FLAG_GUEST_REPLY, &uuid, h.request);
            ack.s32(cc(b",err"), 0);
            send_guest_msg(handle, send, &ack.into_bytes(), &[]);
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
        let queue = Arc::new(Mutex::new(GuestQueue {
            queue_addr: addr,
            notify_port: 7,
            pending: VecDeque::new(),
            pending_bytes: 0,
            published: 0,
            awaiting_output: BTreeSet::new(),
            finish_slots: BTreeMap::new(),
        }));
        Self { queue, session: Session::new(cc(b"avc1"), true, Arc::new(AtomicU64::new(100))), addr, _backing: backing }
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
        let deadline = Instant::now() + Duration::from_secs(2);
        while f.queue.lock().unwrap().pending.is_empty() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(1));
        }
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
            g.reply = Some(GuestReply { error: 0, uuid: [0; 16], surface_id: None });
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
                assert!(!g.accept_reply(900, GuestReply { error: -999, uuid: [0; 16], surface_id: None }));
            }
            pieces += 1;
            restored.extend_from_slice(find_param(&wire, cc(b",sbf")).unwrap().value);
            if h.flags == FLAG_HOST_REQUEST {
                assert_eq!(h.request, 901);
                f.queue.lock().unwrap().ack_output(&uuid, h.request);
                let (lock, cv) = &*f.session.shared;
                assert!(lock
                    .lock()
                    .unwrap()
                    .accept_reply(901, GuestReply { error: 0, uuid: [0; 16], surface_id: None }));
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
        lock.lock().unwrap().events.push_back(SessionEvent::EncodeFinish {
            msg_type: cc(b"ecfr"),
            request: 8,
            deadline: now + Duration::from_millis(25),
        });
        cv.notify_all();
        assert_eq!(work.join().unwrap(), Err(delivery::Fault::ReplyTimeout));
        assert!(now.elapsed() < Duration::from_millis(300));
    });
    lock.lock().unwrap().events.clear();
    std::thread::scope(|s| {
        let work = s.spawn(|| f.send(b"frame", 322, Duration::from_secs(2)));
        let h = parse_vt_header(&dequeue_guest(f.addr)).unwrap();
        assert_eq!(h.request, 322);
        assert!(lock.lock().unwrap().accept_reply(322, GuestReply { error: -12912, uuid: [0; 16], surface_id: None }));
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
    fn item(id: i64) -> EncodeFrameItem {
        EncodeFrameItem {
            force_key: false,
            restore: false,
            airplay_flags: false,
            sync_interval: u32::MAX,
            bitrate: 0,
            frame_id: id,
            host_pts_us: 0,
            uuid: [8; 16],
            pts: [0; 24],
            duration: [0; 24],
            surface_id: 7,
            origin_x: 0,
            origin_y: 0,
            area_w: 128,
            area_h: 128,
        }
    }
    let f = DeliveryFixture::new();
    let other = DeliveryFixture::new();
    let mut g = f.session.shared.0.lock().unwrap();
    g.enc_frames.push_back(item(1));
    g.events.push_back(SessionEvent::EncodeFrame(item(2)));
    g.events.push_back(SessionEvent::EncodeFinish {
        msg_type: cc(b"ecfr"),
        request: 7,
        deadline: Instant::now() + Duration::from_secs(2),
    });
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
