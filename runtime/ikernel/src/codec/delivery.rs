// SPDX-License-Identifier: GPL-3.0-or-later
//! An Eemt/TEem is one sample, often larger than the guest's 256 KiB IODataQueue.
//! Admit all fragments in order before publishing its prefix. Selector 4 (ready
//! for messages) pumps kept messages, as in Reims RgfxVtService::deliverKept.
//! The fixed guest ABI/ring is unchanged; the host FIFO grows only as needed.
use super::*;

const MAX_SAMPLE: usize = 64 << 20; // Reims ENCODED_FRAME_MAX; OCDC payloads are already bounded at 32 MiB.
const MAX_MESSAGES: usize = 4352; // Allows every 16 KiB fragment of one 64 MiB serialization, plus control traffic.
const MAX_BYTES: usize = 68 << 20; // Includes fragment headers and allocated spare capacity.
const CONTROL_MESSAGES: usize = 128; // Enough for 64 outstanding frame errors plus controls.
const FINISH_SLOT_BYTES: usize = 128; // A terminal status is the header plus one signed word.
const CONTROL_BYTES: usize = 256 << 10;
const HEAD_RECHECK: Duration = Duration::from_millis(10); // Only while data actually waits to enter the ring.

#[derive(Debug, PartialEq, Eq)]
enum Admission {
    Busy,
    Closed,
}

impl GuestQueue {
    fn live(&self) -> bool {
        self.queue_addr != 0 && self.notify_port != 0
    }

    pub(super) fn pump(&mut self) {
        // Bound a single selector call even if the guest drains concurrently.
        let (mut bytes, mut messages) = (0usize, 0usize);
        while let Some(front) = self.pending.front() {
            if bytes >= QUEUE_CAPACITY as usize || messages == 64 || !self.write_one(front) {
                break;
            }
            bytes += front.len() + 4;
            messages += 1;
            self.pending_bytes -= front.capacity();
            self.pending.pop_front();
            self.published += 1;
        }
    }

    fn enqueue_negative(&mut self, sample: &Sample<'_>, error: i32) -> bool {
        if self.awaiting_output.len() >= MAX_MESSAGES {
            return false;
        }
        let msg = sample.fragments(error, &[]).pop_front().unwrap();
        if !self.enqueue(&msg) {
            return false;
        }
        self.awaiting_output.insert((*sample.uuid, sample.req));
        true
    }

    pub(super) fn ack_output(&mut self, uuid: &[u8; 16], request: u64) {
        self.awaiting_output.remove(&(*uuid, request));
    }

    pub(super) fn has_output(&self, uuid: &[u8; 16]) -> bool {
        self.awaiting_output.range((*uuid, 0)..=(*uuid, u64::MAX)).next().is_some()
    }

    pub(super) fn reserve_finish(&mut self, uuid: &[u8; 16], req: u64, kind: u32) -> bool {
        self.pump();
        let key = (*uuid, req);
        if !self.live() || self.finish_slots.contains_key(&key) || !self.fits(1, FINISH_SLOT_BYTES, false) {
            return false;
        }
        self.finish_slots.insert(key, kind);
        true
    }

    pub(super) fn enqueue_status(&mut self, kind: u32, uuid: &[u8; 16], req: u64, err: i32) -> bool {
        let mut w = VtWriter::new(kind, FLAG_REPLY, uuid, req);
        w.s32(cc(b",err"), err);
        let msg = w.into_bytes();
        if kind == cc(b"ecfr") || kind == cc(b"ecti") {
            debug_assert!(msg.len() <= FINISH_SLOT_BYTES);
            self.finish_slots.remove(&(*uuid, req));
        }
        self.enqueue(&msg)
    }

    // Called only after joining the old worker. Retire all accepted Stops,
    // without changing the lifetime of already queued frame callbacks.
    pub(super) fn cancel_finishes(&mut self, uuid: &[u8; 16]) {
        while let Some(((_, req), kind)) =
            self.finish_slots.range((*uuid, 0)..=(*uuid, u64::MAX)).next().map(|(k, v)| (*k, *v))
        {
            if !self.enqueue_status(kind, uuid, req, VT_ENCODER_MALFUNCTION) {
                host_bridge::log_line("codec: canceled encoder completion could not queue");
            }
        }
    }

    fn fits(&self, count: usize, bytes: usize, reserve: bool) -> bool {
        let reserved = self.finish_slots.len();
        count
            <= (MAX_MESSAGES - if reserve { CONTROL_MESSAGES } else { 0 }).saturating_sub(self.pending.len() + reserved)
            && bytes
                <= (MAX_BYTES - if reserve { CONTROL_BYTES } else { 0 })
                    .saturating_sub(self.pending_bytes + reserved * FINISH_SLOT_BYTES)
    }

    // Nonblocking selector/control path. It may not jump a pending terminal
    // fragment or sleep waiting for the same guest that is making this call.
    pub(super) fn enqueue(&mut self, bytes: &[u8]) -> bool {
        if !self.live() || bytes.is_empty() || bytes.len() > MAX_GUEST_MESSAGE {
            return false;
        }
        self.pump();
        if self.pending.is_empty() && self.write_one(bytes) {
            self.published += 1;
            return true;
        }
        if !self.fits(1, bytes.len(), false) {
            return false;
        }
        let owned = bytes.to_vec();
        self.pending_bytes += owned.capacity();
        self.pending.push_back(owned);
        true
    }

    // No ring writes from this group, and no ownership transfer, if Busy.
    // Once accepted, even a late ACK cannot make the tail of this group vanish.
    fn admit(&mut self, group: &mut VecDeque<Vec<u8>>, bytes: usize) -> Result<u64, Admission> {
        if !self.live() {
            return Err(Admission::Closed);
        }
        self.pump();
        if !self.fits(group.len(), bytes, true) {
            return Err(Admission::Busy);
        }
        let last = self.published + self.pending.len() as u64 + group.len() as u64;
        self.pending_bytes += bytes;
        self.pending.append(group);
        self.pump();
        Ok(last)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Fault {
    QueueUnavailable,
    TooLarge,
    AdmissionTimeout { drop_queued: bool },
    PublicationTimeout,
    ReplyTimeout,
    Guest(i32),
    Stopped,
}

#[derive(Default, Debug)]
pub(super) struct DeliveryStats {
    no_queue: u64,
    too_large: u64,
    admission_timeout: u64,
    publication_timeout: u64,
    reply_timeout: u64,
    guest_rejected: u64,
    stopping: u64,
    since_finish: bool,
}

impl DeliveryStats {
    pub(super) fn mark_failed(&mut self) {
        self.since_finish = true;
    }

    pub(super) fn take_failed(&mut self) -> bool {
        std::mem::take(&mut self.since_finish)
    }

    pub(super) fn note(&mut self, session: u32, frame: i64, bytes: usize, fault: Fault) {
        self.since_finish = true;
        let counter = match fault {
            Fault::QueueUnavailable => &mut self.no_queue,
            Fault::TooLarge => &mut self.too_large,
            Fault::AdmissionTimeout { .. } => &mut self.admission_timeout,
            Fault::PublicationTimeout => &mut self.publication_timeout,
            Fault::ReplyTimeout => &mut self.reply_timeout,
            Fault::Guest(_) => &mut self.guest_rejected,
            Fault::Stopped => &mut self.stopping,
        };
        *counter += 1;
        if *counter <= 2 || counter.is_power_of_two() {
            host_bridge::log_line(&format!(
                "encode session {session} frame {frame}: {bytes} serialized bytes, guest output {fault:?} (count {counter})"
            ));
        }
    }
}

struct Sample<'a> {
    uuid: &'a [u8; 16],
    req: u64,
    frame_id: i64,
    frame_uuid: &'a [u8; 16],
    tiles: bool,
}

impl Sample<'_> {
    fn fragments(&self, error: i32, sample: &[u8]) -> VecDeque<Vec<u8>> {
        let mut group = VecDeque::new();
        let mut sent = 0;
        loop {
            let first = group.is_empty();
            let room = MAX_GUEST_MESSAGE - VT_HEADER_BYTES - 16 - if first { 24 + 20 + 20 + 32 } else { 0 };
            let end = (sent + room).min(sample.len());
            let last = end == sample.len();
            let mut w = VtWriter::new(
                if self.tiles { cc(b"TEem") } else { cc(b"Eemt") },
                if last { FLAG_HOST_REQUEST } else { FLAG_CONTINUATION },
                self.uuid,
                if last { self.req } else { 0 },
            );
            if first {
                w.s64(if self.tiles { cc(b",til") } else { cc(b",frm") }, self.frame_id);
                w.s32(cc(b",err"), error);
                w.u32(cc(b",efl"), if error != 0 { 3 } else { 1 });
                w.uuid(cc(b",uui"), self.frame_uuid);
            }
            if end != sent {
                w.para(cc(b",sbf"), cc(b"=sbf"), &sample[sent..end]);
            }
            group.push_back(w.into_bytes());
            if last {
                return group;
            }
            sent = end;
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn send_sample(
    shared: &Arc<(Mutex<SessionShared>, Condvar)>,
    queue: &Arc<Mutex<GuestQueue>>,
    uuid: &[u8; 16],
    req: u64,
    frame_id: i64,
    frame_uuid: &[u8; 16],
    tiles: bool,
    error: i32,
    bytes: &[u8],
    budget: Duration,
) -> Result<(), Fault> {
    let deadline = Instant::now() + budget;
    let sample = Sample { uuid, req, frame_id, frame_uuid, tiles };
    let oversized = bytes.len() > MAX_SAMPLE;
    let mut group =
        if oversized { sample.fragments(VT_ENCODER_MALFUNCTION, &[]) } else { sample.fragments(error, bytes) };
    let cost = group.iter().map(Vec::capacity).sum();
    let (lock, cv) = &**shared;
    {
        let mut g = lock.lock().unwrap_or_else(PoisonError::into_inner);
        if g.stopping {
            return Err(Fault::Stopped);
        }
        // Arm before exposing *any* fragment. A small-group ACK can be immediate.
        g.awaited_request = req;
        g.reply = None;
    }

    let mut admitted = None;
    let mut result = loop {
        let (epoch, limit) = {
            let mut g = lock.lock().unwrap_or_else(PoisonError::into_inner);
            if g.stopping {
                break Err(Fault::Stopped);
            }
            if let Some(reply) = g.reply.take() {
                break if reply.error != 0 {
                    Err(Fault::Guest(reply.error))
                } else if oversized {
                    Err(Fault::TooLarge)
                } else {
                    Ok(())
                };
            }
            (g.space_epoch, g.output_deadline(deadline))
        };
        let pending = {
            let mut q = queue.lock().unwrap_or_else(PoisonError::into_inner);
            if !q.live() {
                break Err(Fault::QueueUnavailable);
            }
            if Instant::now() >= limit {
                if let Some(last) = admitted {
                    // Never resend the sample on uncertain delivery. Any queued
                    // suffix stays ahead of all later samples and control replies.
                    break Err(if last > q.published { Fault::PublicationTimeout } else { Fault::ReplyTimeout });
                }
                // No prefix was ever committed. A small negative completion can
                // use the control reserve to return this frame to VideoToolbox.
                break Err(Fault::AdmissionTimeout {
                    drop_queued: q.enqueue_negative(&sample, VT_ENCODER_MALFUNCTION),
                });
            }
            if let Some(last) = admitted {
                q.pump();
                last > q.published
            } else {
                let has_epoch_slot = q.awaiting_output.len() < MAX_MESSAGES - CONTROL_MESSAGES;
                match if has_epoch_slot { q.admit(&mut group, cost) } else { Err(Admission::Busy) } {
                    Ok(last) => {
                        q.awaiting_output.insert((*uuid, req));
                        admitted = Some(last);
                        last > q.published
                    }
                    Err(Admission::Busy) => true,
                    Err(Admission::Closed) => break Err(Fault::QueueUnavailable),
                }
            }
        };
        let g = lock.lock().unwrap_or_else(PoisonError::into_inner);
        let remaining = limit.saturating_duration_since(Instant::now());
        let wait = if pending { remaining.min(HEAD_RECHECK) } else { remaining };
        // Never hold the queue or Client mutex here. A guest may move its head
        // without selector 4; only in that case does a bounded recheck pump it.
        drop(
            cv.wait_timeout_while(g, wait, |g| {
                !g.stopping && g.reply.is_none() && g.space_epoch == epoch && g.output_deadline(deadline) >= limit
            })
            .unwrap_or_else(PoisonError::into_inner),
        );
    };
    let mut g = lock.lock().unwrap_or_else(PoisonError::into_inner);
    if g.awaited_request == req {
        g.awaited_request = 0;
        // An ACK may have arrived after the last time check but before cleanup.
        if let Some(reply) = g.reply.take() {
            if admitted.is_some() && matches!(result, Err(Fault::ReplyTimeout | Fault::PublicationTimeout)) {
                result = if reply.error != 0 {
                    Err(Fault::Guest(reply.error))
                } else if oversized {
                    Err(Fault::TooLarge)
                } else {
                    Ok(())
                };
            }
        }
    }
    result
}

pub(super) fn queue_frame_error(arg: &EncodeWorkerArg, frame: &EncodeFrameItem, err: i32) {
    // A terminal failure has no fragmented prefix. Do not stack a two-second
    // acknowledgement wait per outstanding frame on an already-expired finish.
    let req = arg.next_req.fetch_add(1, Ordering::Relaxed);
    let sample = Sample { uuid: &arg.uuid, req, frame_id: frame.frame_id, frame_uuid: &frame.uuid, tiles: arg.tiles };
    if !arg.queue.lock().unwrap_or_else(PoisonError::into_inner).enqueue_negative(&sample, err) {
        host_bridge::log_line(&format!("encode session {}: could not queue terminal frame error", arg.host_session));
    }
}
