// Written with `oneios-tool kernel gen codec` (2026-11-15): no Python original.
/// DroidVMVTParavirt.cpp's lines that change.
///
/// 8. The service's sandbox grant (2026-12-04, `fix-120fps-latency`): the phone's boot of 2026-12-04 refused Safari
///    its video codec. Playing in Safari, the kernel answered WebKit's one VideoToolbox paravirtualization open with
///    `IOUC AppleVideoToolboxParavirtualizationUserClient failed MACF in process pid 810, com.apple.WebKit` (pid 810
///    is `com.apple.WebKit.GPU`, the process that decodes WebKit's video, oneios-top's same boot): with the grant
///    unset, `native_sandbox_grant` returns false (kernel/patches/oneios-hosted/0033-gpu-grant-decides.patch), the
///    open fell to the sandbox's verdict, and the WebKit GPU process's profile (24A446's, which names the codec user
///    clients of a real iPhone, not a paravirtualization guest's) refuses the class, while `videocodecd`'s and
///    `cameracaptured`'s pass it (the same boot decoded avc1 through videocodecd, 144 frames). Safari then decoded
///    everything in software: `com.apple.WebKit.Web[808] cpu 120%, com.apple.WebKit.GPU[810] 102%`, and software
///    H.264 heated the phone. The grant lists the processes that legitimately run VideoToolbox sessions against this
///    service (`com.apple.WebKit*`: the prefix form zzw-native-sandbox-grant-patterns.patch matches, however the
///    32-character name holds, the GPU process's, the networking's and WebContent's; `videocodecd`: the codec daemon,
///    whose sessions proved the device), so the hosted IOUserClient.cpp takes the grant for their verdicts (0033:
///    both the service open's and the user client's), as it does for the GPU's. Every other process keeps the
///    sandbox's verdict. The name is `NativeSandboxGrantProcess` on the service, as the display's (`backboardd`),
///    the Wi-Fi interface's (`wifid,wifip2pd`) and the Droid-VM GPU carry.
///
/// 9. The guest's queue waited for, not dropped (2026-12-10, zm63): a video recording's encoder session 4 1920x1080
///    coded `frames in 37 out 28, errors 8 (last: step 83 value 137)` in about 16 s with `to the guest 318 (dropped
///    49)`, and cameracaptured logged `VTEncoderSessionEmitEncodedFrame failed with error -12894, frame 28: sbuf PTS
///    0.000, 0 bytes` six times, two seconds apart (zm48 the same: dropped 58, step 83). DroidVMVTHost.cpp's
///    emitEncoded sends a coded frame as pieces of at most 16 KiB (MaxGuestMessage), back to back, and waits 2 s for
///    the guest's answer to the last one (step 83 is that wait running out; the value is the request). The queue the
///    pieces go into held 256 KiB, one or two 1080p HEVC frames (about 160 KiB each in zm63: 318 messages for 28
///    frames), and sendToGuest dropped whatever did not fit: the guest got a frame without its first pieces (the
///    framework's -12894, an empty sample buffer) or without its last (no answer: the 2 s wait, so the encoder handed
///    over about one frame in two seconds and the movie was blank). Now the queue holds 4 MiB, and a send that does not
///    fit waits for the guest to read (its selector 4 after each dequeue loop wakes the sender; 20 ms slices, at most
///    2 s, then it drops as before). Selector 4 is taken outside the user client's lock, since selector 3 holds that
///    lock while the host answers on the guest's thread; a send on that thread (an answer inside selector 3) never
///    waits, so the guest's own dequeue cannot be held up behind it. The counters line says how often a send waited and
///    the longest wait (OneiOSCodec.c: `to the guest N (dropped N; waited for room N, at most N ms)`).
pub const CODEC_PARAVIRT: &[(&str, &str)] = &[
    (
        "        setProperty(\"IOUserClientClass\", \"AppleVideoToolboxParavirtualizationUserClient\");\n",
        r#"        setProperty("IOUserClientClass", "AppleVideoToolboxParavirtualizationUserClient");
        // OneiOS (kernel gen codec, edit 8): the sandbox grant (kernel/patches/oneios-hosted/0033-gpu-grant-decides.patch
        // reads NativeSandboxGrantProcess in place of the sandbox's verdict). Without it the WebKit GPU process's profile
        // refused this class (the 2026-12-04 boot's `IOUC AppleVideoToolboxParavirtualizationUserClient failed MACF in
        // process pid 810, com.apple.WebKit`), Safari decoded every video in software and the phone heated.
        setProperty("NativeSandboxGrantProcess", "com.apple.WebKit*,videocodecd");
"#,
    ),
    (
        "#include <IOKit/IOSharedDataQueue.h>\n",
        "#include <IOKit/IOSharedDataQueue.h>\n#include <kern/clock.h>    // OneiOS (kernel gen codec, edit 9): the wait for room\n#include <kern/thread.h>\n",
    ),
    (
        "volatile uint32_t droidvm_vtpv_sent, droidvm_vtpv_dropped;\n",
        r#"volatile uint32_t droidvm_vtpv_sent, droidvm_vtpv_dropped;
// OneiOS (kernel gen codec, edit 9): the sends that waited for the guest to read its queue, and the longest wait (ms).
volatile uint32_t droidvm_vtpv_waited, droidvm_vtpv_wait_max_ms;
"#,
    ),
    (
        "constexpr uint32_t QueueBytes = 256 * 1024;       // the host's messages waiting for the guest\n",
        r#"// OneiOS (kernel gen codec, edit 9): 4 MiB, from 256 KiB, which one or two 1080p HEVC frames filled (zm63: dropped 49);
// a send that still does not fit waits for the guest's read, SendSliceMs at a time, at most SendWaitMs.
constexpr uint32_t QueueBytes = 4u << 20;         // the host's messages waiting for the guest
constexpr uint32_t SendWaitMs = 2000, SendSliceMs = 20;
"#,
    ),
    (
        "    IOLock *sendLock;     // the queue has one producer at a time: the guest's thread and the host's workers both send\n",
        r#"    IOLock *sendLock;     // the queue has one producer at a time: the guest's thread and the host's workers both send
    // OneiOS (kernel gen codec, edit 9): the guest's reads (selector 4; the event a sender waiting for room sleeps on),
    // the thread inside selector 3 (whose sends never wait), and the close (no send waits after it). Under sendLock.
    uint32_t drains;
    thread_t messageThread;
    bool stopping;
"#,
    ),
    (
        "    droidvm_vtpv_closes = droidvm_vtpv_closes + 1;\n",
        r#"    droidvm_vtpv_closes = droidvm_vtpv_closes + 1;
    // OneiOS (kernel gen codec, edit 9): a send waiting for room gives up now (the sessions' workers stop next)
    IOLockLock(sendLock);
    stopping = true;
    IOLockWakeup(sendLock, &drains, false);
    IOLockUnlock(sendLock);
"#,
    ),
    (
        "    if (host) droidvm_vthost_message(host, bytes, uint32_t(length), ids, r.surface_count);\n",
        r#"    // OneiOS (kernel gen codec, edit 9): the host's answers sent on this thread do not wait for room
    messageThread = current_thread();
    if (host) droidvm_vthost_message(host, bytes, uint32_t(length), ids, r.surface_count);
    messageThread = nullptr;
"#,
    ),
    (
        r#"    IOLockLock(self->sendLock);
    const bool sent = self->queue && self->queue->enqueue(const_cast<uint8_t *>(bytes), size);
    IOLockUnlock(self->sendLock);
"#,
        r#"    IOLockLock(self->sendLock);
    bool sent = self->queue && self->queue->enqueue(const_cast<uint8_t *>(bytes), size);
    // OneiOS (kernel gen codec, edit 9): a full queue is waited for (the guest's selector 4 after its read wakes this),
    // not dropped: a coded frame's pieces go back to back, and one dropped piece lost the frame (zm63's -12894 and the
    // 2 s wait of step 83). Not on the guest's own thread inside selector 3, not after the close.
    if (!sent && self->queue && !self->stopping && current_thread() != self->messageThread) {
        const uint64_t from = mach_absolute_time();
        AbsoluteTime end;
        clock_interval_to_deadline(SendWaitMs, kMillisecondScale, &end);
        do {
            AbsoluteTime slice;
            clock_interval_to_deadline(SendSliceMs, kMillisecondScale, &slice);
            IOLockSleepDeadline(self->sendLock, &self->drains, slice < end ? slice : end, THREAD_UNINT);
            sent = !self->stopping && self->queue->enqueue(const_cast<uint8_t *>(bytes), size);
        } while (!sent && !self->stopping && mach_absolute_time() < end);
        uint64_t ns = 0;
        absolutetime_to_nanoseconds(mach_absolute_time() - from, &ns);
        droidvm_vtpv_waited = droidvm_vtpv_waited + 1;
        if (ns / 1000000 > droidvm_vtpv_wait_max_ms) droidvm_vtpv_wait_max_ms = uint32_t(ns / 1000000);
    }
    IOLockUnlock(self->sendLock);
"#,
    ),
    (
        "    IOReturn result = kIOReturnUnsupported;\n    IOLockLock(lock);\n",
        r#"    // OneiOS (kernel gen codec, edit 9): the guest read its queue: a send waiting for room tries again. Before `lock`,
    // which selector 3 holds while the host answers (that answer may be the send waiting).
    if (selector == 4) {
        IOLockLock(sendLock);
        drains = drains + 1;
        IOLockWakeup(sendLock, &drains, false);
        IOLockUnlock(sendLock);
        return kIOReturnSuccess;
    }
    IOReturn result = kIOReturnUnsupported;
    IOLockLock(lock);
"#,
    ),
];
#[cfg(test)]
mod tests {
    use super::CODEC_PARAVIRT;

    fn edit(needle: &str) -> (&'static str, &'static str) {
        let found: Vec<_> = CODEC_PARAVIRT.iter().filter(|(anchor, _)| anchor.contains(needle)).collect();
        assert_eq!(found.len(), 1, "one edit anchored on {needle:?}");
        *found[0]
    }

    /// The anchor is the line upstream's start() sets the user client class with (DroidVMVTParavirt.cpp, the only
    /// setProperty there): the replacement must keep it, add the grant, and both must name the strings the hosted
    /// kernel and the grant matcher read.
    #[test]
    fn grant_edit_shape() {
        let (anchor, replacement) = CODEC_PARAVIRT[0];
        assert!(replacement.contains(anchor), "the replacement keeps the anchored line");
        assert!(replacement.contains("NativeSandboxGrantProcess"), "the property the 0033 grant reads");
        assert!(replacement.contains("\"com.apple.WebKit*,videocodecd\""), "the granted callers");
        assert!(
            anchor.matches("setProperty").count() == 1 && anchor.ends_with('\n'),
            "the anchor is upstream's one setProperty line, newline ended"
        );
    }

    /// Edit 9 (zm63): the queue larger, a full queue waited for (woken by selector 4, which is taken before the user
    /// client's lock), the guest's own thread and a closed client never waiting, the waits counted.
    #[test]
    fn room_edit_shape() {
        let (_, queue) = edit("constexpr uint32_t QueueBytes");
        assert!(queue.contains("QueueBytes = 4u << 20;") && queue.contains("SendWaitMs = 2000, SendSliceMs = 20;"));
        let (anchor, send) = edit("->enqueue(");
        assert!(anchor.contains("const bool sent") && !send.contains("const bool sent"), "the send may be retried");
        for needle in [
            "current_thread() != self->messageThread",
            "!self->stopping",
            "IOLockSleepDeadline(self->sendLock, &self->drains, slice < end ? slice : end, THREAD_UNINT);",
            "droidvm_vtpv_waited = droidvm_vtpv_waited + 1;",
            "IOLockUnlock(self->sendLock);",
        ] {
            assert!(send.contains(needle), "the send's wait has {needle:?}");
        }
        let (_, selector) = edit("IOReturn result = kIOReturnUnsupported;");
        let woken = selector.find("if (selector == 4)").expect("selector 4 handled");
        assert!(woken < selector.find("IOLockLock(lock);").unwrap(), "selector 4 before the user client's lock");
        assert!(selector.contains("IOLockWakeup(sendLock, &drains, false);"));
        let (_, message) = edit("droidvm_vthost_message(host");
        assert!(
            message.find("messageThread = current_thread();").unwrap()
                < message.find("droidvm_vthost_message").unwrap()
        );
        assert!(message.trim_end().ends_with("messageThread = nullptr;"));
        let (_, close) = edit("droidvm_vtpv_closes + 1");
        assert!(close.contains("stopping = true;") && close.contains("IOLockWakeup(sendLock, &drains, false);"));
        let (_, members) = edit("IOLock *sendLock;");
        for member in ["uint32_t drains;", "thread_t messageThread;", "bool stopping;"] {
            assert!(members.contains(member));
        }
        let (_, counters) = edit("droidvm_vtpv_sent, droidvm_vtpv_dropped;");
        assert!(counters.contains("volatile uint32_t droidvm_vtpv_waited, droidvm_vtpv_wait_max_ms;"));
    }

    /// Every anchor is applied in order (gen::replace_once): no replacement may carry a later edit's anchor, and each
    /// anchored text keeps its own anchor (the edits add, they do not take upstream's lines away) except the send,
    /// whose `const bool sent` becomes a retried `bool sent`, and the queue's size.
    #[test]
    fn anchors_apply_once() {
        for (i, (_, replacement)) in CODEC_PARAVIRT.iter().enumerate() {
            for (later, _) in &CODEC_PARAVIRT[i + 1..] {
                assert!(!replacement.contains(later), "edit {i}'s replacement carries a later anchor {later:?}");
            }
        }
        for (anchor, replacement) in CODEC_PARAVIRT {
            if !anchor.contains("->enqueue(") && !anchor.contains("QueueBytes") {
                assert!(replacement.contains(anchor), "the replacement keeps {anchor:?}");
            }
        }
        // the pinned source, when it is checked out: every anchor once, and the staged text compiles the same names
        let pinned = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../external/UniXNU-droidvm/package/DroidVMVTParavirt.cpp");
        if pinned.exists() {
            let text = std::fs::read_to_string(&pinned).unwrap();
            let staged = crate::build_oneios_codec::staged_paravirt(text).unwrap();
            assert_eq!(staged.matches("if (selector == 4)").count(), 1);
            assert_eq!(staged.matches("QueueBytes = 4u << 20;").count(), 1);
        }
    }
}
