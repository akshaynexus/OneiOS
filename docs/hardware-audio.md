# Speaker output and audio latency

[Hardware bridges](hardware.md) · [Device coverage](../README.md#devices)

For native playback, check [speaker reconnection](#recovering-a-disconnected-native-speaker) and [quiet gaps](#quiet-gaps-between-native-sounds). For volume, crackles or recording problems use [volume and capture](hardware-audio-capture.md). The dated latency measurements describe the hosted audio pipeline.

Dated commands and results apply to the stated build. For an existing phone use the [current workflow](../CLAUDE.md#existing-phone-installations).

## 6. Audio

### Native iKernel PCM playback

The S24 Ultra Boot 36 playback session recorded 37 underruns and 2,848 dropped frames. The native
speaker path now waits for actual PCM before opening output and passes complete interleaved 48 kHz
stereo S16 packets to AAudio. The helper preserves unread samples on MMAP fallback. Hosted
virtio-snd keeps its existing drift correction. See [the bridge](../runtime/bridges/README.md) for
buffering and volume controls.

On Boot 37, all 150,784 frames reached the helper. The MMAP output logged no sample slips or
silence cuts, but 71 overflows discarded 32,816 frames in the first ten seconds. A host replay
of a 65,537-frame burst displaced the very first stereo pair. The native helper now allocates
a 72,000-frame ring at stream start, keeps the 32 ms target and copies each packet in up to
two contiguous spans. The same test preserves every sample through wraparound. This adds
192,000 bytes per active native helper. Long sustained producer overrun can still exhaust the ring.

Host checks cover all 65,536 sample values at unity gain and bit-exact playback through simulated
MMAP, mixer, burst and stalled-stream recovery. Update `ikernel`, `xnuhost`, `oneios-audio` and
the signed `iDroidAudio.driver` together. On the phone verify `PCM passthrough`, `slips +0/-0`,
no silence cuts or drops and listen for crackling after pauses and output switches.

During [Boot 46 local playback](port-handoff/boot46-pcm.md) the speaker ring grew to
270 ms and drained without dropping samples. Two host regressions exposed a blocking
speaker index query during startup and a lost reconnect request on a second START.
The sender now starts independently of the read-only index query and retains pending
recovery work. See [Safari and AirPlay playback](port-handoff/boot45-playback.md)
for the separate media cache and renderer waits.

#### Recovering a disconnected native speaker

On the Galaxy S26 Ultra SM-S948B ([#623](https://github.com/akshaynexus/OneiOS/issues/623),
Android 17, iKernel 27.3 24C69, runtime 0.1.121), nonzero PCM reached AAudio and the live
speaker index reached 15/15. After two pauses the MMAP read position stopped advancing for
300 ms. At fallback, 75,776 frames appeared outstanding and the helper dropped 3,776 while
rewinding into its 72,000-frame ring. The shared mixer opened, then the speaker socket broke.
The guest kept sending audio. xnuhost rejected another 5,989,376 frames with `EPIPE`.
The trace does not establish why the helper disconnected.

On fallback the writer now requeues at most one MMAP buffer of accepted audio (6,144 frames
on this phone) plus any unwritten suffix and the PCM still in the ring. A retryable mixer
open failure inside the initial wait now preserves the request and queued playback.
If the socket breaks, xnuhost starts a replacement on demand and retries just the rejected
packet with its original gain. Audio already handed to the lost process cannot be recovered.
Repeated failures back off from 0.5 to 30 seconds. Return to One UI retires the speaker
before stopping other links. The [volume restore rules](hardware-audio-capture.md#ikernel-takeover-speaker-handoff) still apply.

Host-tested only, not booted. Stage `bin/xnuhost` and `bin/oneios-audio` together.
On the SM-S948B with `s26-cellular=1`, play short sounds across a pause and listen to YouTube.
Check that played frames advance after fallback. If the helper disconnects, look for
`replacement speaker helper accepted` and no sustained growth in rejected frames.
Check the iOS slider and mute, then verify One UI returns to its saved Media volume.

#### Quiet gaps between native sounds

The S24 Ultra session 63 reports exactly 5,846,656 frames received and played from
260.1 through 330.1 seconds (lines 3847–4227). The S23 Ultra session 65 reports
1,778,560 from 140 through 200 seconds (lines 2530–2747). The guest kept its
audio connection open. The writer continued feeding the speaker zeros throughout
those gaps. The logs establish idle work, with no measurement of its battery cost.

The native speaker now follows [iDroid's adaptive hold](https://github.com/tiann/iDroid/commit/da4f736ebc0d18e68e463d761e6854774899435f).
Once the last guest frame has left the ring and Android has read it, the writer
allows 100 ms for the next sound. Closely spaced bursts can raise the hold to
400 ms. It then [pauses AAudio](https://developer.android.com/ndk/guides/audio/aaudio/aaudio)
and waits for a packet or shutdown. Guest silence inside a packet still plays.
The next burst uses the same output stream and waits for a fresh read before
releasing the first samples. A failed restart leaves the samples queued for
reconnection. This changes neither microphone demand nor hosted virtio-snd.

Host-tested only, not booted. The host test reproduced continuous silent output
before the fix. It now preserves the first stereo pair after a pause, including
on a failed restart, a stalled DSP and a stalled mixer. On device, update
`bin/oneios-audio`, play two short
sounds a minute apart and compare the final `idle pauses`, played frames and drops
with `ikernel: audio link ended`. Listen for the end of the first sound and start of
the second, then verify One UI volume on return. Set `ONEIOS_AUDIO_NATIVE_IDLE=0`
to retain continuous output for a route comparison.

### The phone [F]

- One ALSA card, `pineapple-mtp-snd-card`. Codec WCD939x (`qcom,wcd939x-codec`, DT line 24679; modules
  `wcd939x`/`wcd938x`), speaker amplifiers WSA884x on SoundWire (`qcom,wsa884x`, lines 24550 and 24621; modules
  `wsa884x`/`wsa883x`); the DT also carries two Cirrus `cs35l43` nodes (lines 25216, 25249) named by the sound node's
  `cirrus-codec-name`. LPASS macros `lpass-cdc-{rx,tx,va,wsa,wsa2}-macro`. The DSP graph is AudioReach
  (`android_vendor_qcom_opensource_agm`, `arpal-lx` in the same GitHub organisation).
- `audioserver` runs in a session with `media.audio_flinger` and `media.aaudio`; Samsung's `ISecAudioHal` is the HAL.
- Android 17 (SDK 37). Properties: `aaudio.mmap_policy` 2 (MMAP when it can), `aaudio.mmap_exclusive_policy` 2,
  `audio.deep_buffer.media` true (a media track with no flags goes to the deep-buffer output). libaaudio exports
  `AAudio_setMMapPolicy` and `AAudioStream_isMMapUsed` (AAudioTesting.h). The media stream's volume was 14 of 15
  (2026-11-12).

### iOS side

UniXNU-droidvm f9121cd's `package/DroidVMAudio.cpp` (two `IOAudio2Device`s, UIDs "Speaker" and "Mic", which
VirtualAudio turns into routable ports) over `DroidVMVirtioSnd.c` (virtio-snd transport, node `/arm-io/virtio-snd`,
compatible `droidvm,virtio-snd`, 48 kHz S16, stereo out, mono in, periods of 240 frames, polling).

**Until 2026-11-12 neither was built into the hosted kernel**: iOS had no audio device at all. The five session logs
on the phone of 2026-11-11/12 show `audio: on: helper ...` and then nothing: the guest never started a stream. Now
they are the hosted build's audio archive, `oneios-tool kernel gen audio`
(`liboneiosaudio.a`, force-loaded; `oneios_drivers_start` calls `oneios_audio_start`, weak in `OneiOSBridge.c`):
the transport unchanged (`-DDROIDVM_DEVICE_DYNAMIC=1`), `DroidVMAudio.cpp` staged with boot arguments, and
`OneiOSAudio.c` (the start line and a report every 30 s while the counters move). Kernel log lines:
`ONEIOS AUDIO: on|off: virtio-snd ... IOAudio2 devices: ...`, `DroidVMAudio: published Speaker=1 Mic=1 ...`,
`ONEIOS AUDIO: speaker running|idle, ... engine N periods, N late, ...; virtio-snd N tx periods, N dropped ...`
(the speaker's and the mic's periods, and those of them taken over a period late; until 2026-11-24 `late` also
counted the Actuator's), and `ONEIOS AUDIO: late periods: ...` ("Late periods" below).
Boot arguments: `droidvm-snd=0`, `droidvm-audio=0`, `oneios-audio-out-uid=`, `oneios-audio-in-uid=` (default
Speaker, Mic; `none`: no microphone), `oneios-audio-latency=FRAMES` (the speaker's "output latency", so iOS keeps
video in step: since 2026-11-15 xnuhost passes the helper's measured latency, its probe before the boot; without it
the default 720 = 15 ms, the MMAP path's prediction; 6480 = 135 ms before), `oneios-audio-ring=FRAMES` (the speaker's ring, default 12000 since 2026-12-06, clamped 960..16384; was 1920: iOS's
I/O buffer is at most `min(0.375 * ring, 4096)`, "Safari YouTube Music crackling" below), `oneios-audio-safety=FRAMES`
(the speaker's output safety offset, default 480 = 10 ms since 2026-12-06, clamped 240..4096; was 240),
`oneios-audio-rt=0` (the engines at kernel priority and their wait `clock_delay_until`'s, as before 2026-11-24;
default 1: "Late periods" below), `oneios-audio-curve=0` (linear -64..0 dB volume; default 1: sheng -36 dB squared),
`oneios-audio-zero-step=N` (steps `0..N` silenced to gain 0, default `0`, clamped to `0..127`),
`oneios-audio-report=0`, `oneios-audio-selftest=SECONDS`
(1..10: 3 s after the start a 1 kHz sine at -30 dBFS straight into the transport, before iOS's audio server: the
guest kernel to the speaker without iOS; UniXNU-droidvm's `droidvm-snd-selftest` is a full-scale sawtooth, never with
a speaker).

VirtualAudio publishes only its Null device when the guest says it is a VM (`vmm-present` 1 in xnuhost's tree):
the boot argument `owner-hide-vmm=audiomxd,com.apple.WebKit.GPU` (lead's decision of 2026-11-11, Droid-VM-UniXNU's
`patches/xnu-12377/zzyd-owner-hide-vmm.patch`, in the arch series the build uses) hides it from audiomxd. xnuhost's default boot arguments do not carry it
yet: the audio test cycle adds it (below).

### The bridge

- `runtime/bridges/devices/virtio_snd.rs`: the device (control queue: `PCM_INFO`, `SET_PARAMS`, `PREPARE`, `START`,
  `STOP`, `RELEASE`; two streams; output periods go to the back end as they arrive; a capture thread fills the
  receive buffers the guest posted).
- `runtime/bridges/audio/aaudio_helper.rs` (the bin `audio/oneios_audio.rs`) -> `bin/oneios-audio`: **a helper process**, because AAudio is a shared
  library and xnuhost is static. xnuhost starts it (`AudioHelper::spawn(path)`, `posix_spawn`, a `SOCK_SEQPACKET`
  pair); it lives in xnuhost's namespace and cgroup, and the return's SIGKILL of the namespace (or xnuhost's exit,
  which closes the socket) ends it and with it the stream: audioserver closes a dead client's track.
  - **No realtime thread, by construction.** AAudio makes a SCHED_FIFO thread only for a data callback (an MMAP
    stream's or a FAST track's: `AudioStream::createThread_l` registers it, which asks system_server's
    `scheduling_policy` service; in a session that service is gone). So the helper uses no data callback: one
    blocking `AAudioStream_write` from its own SCHED_OTHER thread, with a uclamp.min boost (`ONEIOS_AUDIO_UCLAMP`,
    512 of 1024, `sched_setattr` with the policy and nice kept, as `runtime/bridges/cpu`'s vCPU hint). Measured
    beside One UI (2026-11-12): every thread of the helper SCHED_OTHER (policy 0), the threads in the parent's
    cpuset; AudioTrack sets the starting thread's nice to -16 (`ANDROID_PRIORITY_AUDIO`, not realtime). A guard
    checks every thread after each start and every 10 s and sets one found SCHED_FIFO or SCHED_RR back to
    SCHED_OTHER (logged).
  - **Since 2026-11-15 (fix-audio-latency): LOW_LATENCY and MMAP exclusive by default**, the path in "Latency end
    to end" below: MMAP exclusive (the DSP reads our buffer; nothing asks for a priority), MMAP shared only while
    system_server runs (audioserver's endpoint thread registers itself through `scheduling_policy` and would wait
    for it forever in a session), else a mixer track (MMAP refused, LOW_LATENCY: what the rest of this bullet
    describes). `ONEIOS_AUDIO_MMAP=exclusive|shared|off`, `ONEIOS_AUDIO_PERF=none` (the path before 2026-11-15).
  - **An MMAP stream that opens but does not start (2026-12-19, host-tested, not booted):** on a Galaxy Z Fold5
    ([#416](https://github.com/akshaynexus/OneiOS/issues/416)) `requestStart` returns `AAUDIO_ERROR_DISCONNECTED`, as
    its HAL has no route for MMAP playback, and iOS had no sound. The helper now opens a mixer track at once and asks
    for no MMAP again in that run. Proof: `speaker: MMAP exclusive... did not start: opened again as a mixer track`,
    then `speaker running` with `played` going up.
  - **Performance mode before 2026-11-15: NONE by default; LOW_LATENCY opt-in since 2026-11-13** (`ONEIOS_AUDIO_PERF=low`, not run on the phone), asked only when the MMAP
    refusal worked (AAudio tries MMAP only for LOW_LATENCY; a stream that says `AAudioStream_isMMapUsed` anyway is
    closed and opened again with NONE). What it gives a blocking writer, read in AOSP `main` (2026-11-13; not read
    in One UI's own build): AAudio's legacy path (`AudioStreamTrack::open`) sets `AUDIO_OUTPUT_FLAG_FAST|RAW` for
    usage MEDIA with no session, but with `TRANSFER_SYNC` ("Note that TRANSFER_SYNC does not allow FAST track");
    `AudioTrack::createTrack_l` then takes FAST off itself ("AUDIO_OUTPUT_FLAG_FAST denied by client": a synchronous
    writer gets FAST only from a Java thread) and sends no client thread for a priority boost (`clientTid` is set only
    for a FAST callback thread). So there is no FAST mixer track and no SCHED_FIFO request: the track is a normal
    mixer track, AAudio reports performance mode NONE (the open line says `low latency asked, none given`), its burst
    is the normal track's notification period. What is left of LOW_LATENCY is `AUDIO_OUTPUT_FLAG_RAW`: the audio
    policy's `selectOutput` prefers an output whose flags have the most requested performance flags, so if the
    speaker's `fast` mixPort declares RAW the track goes on that output's normal mixer (20-24 ms periods,
    AudioFlinger's `kMinNormalSinkBufferSizeMs`) instead of `primary-out`; if not, nothing changes (the earlier phone
    run of LOW_LATENCY, 2026-11-12, saw "the same normal-mixer track"). Whether One UI's `fast` mixPort has RAW: not
    known ([U]; `grep -B2 -A6 'name="fast"' /vendor/etc/audio_policy_configuration.xml` on the phone says).
  - Output (rewritten 2026-11-13, fix-audio-latency): the guest's periods go into a ring; the writer moves 240-frame
    chunks into AAudio (woken by each period, not on a 2 ms poll). **The level follows the server's pulls**: a
    normal mixer track is read a whole mixer period at a time and only when it holds one (AudioFlinger's
    `prepareTracks_l`: `desiredFrames` = `mNormalFrameCount`), so `AAudioStream_getFramesRead` jumps once per
    period. The writer measures the jumps (steps less than 3 ms apart are one pull; the median of the last 16) and
    the time of the last one, and holds the level (ring + AAudio's unread frames) at the target
    (`ONEIOS_AUDIO_TARGET_MS`, 20 ms) above what the next pull takes of what came in since the last one: right
    after a pull only the target. Before that it was a burst plus the target at every moment, so the level the
    guest's audio started on was up to a whole period (on average half) higher than needed, and then the writer
    filled AAudio to its 2-burst buffer. Until the pulls are seen (a new stream's first ~170 ms) the old rule holds.
    Priming (before the guest's first chunk, while it is stopped, after an underrun) keeps that level with silence.
    An underrun (the level below what the next pull takes) plays what the ring has, primes again and raises the
    target by 5 ms (at most 80); **each `ONEIOS_AUDIO_TARGET_DECAY_S` (20 s) without one lowers it by 5 ms back to
    its floor** (before, it only went up for the stream's life, and the stream lingers). Drift and excess: the level
    averaged over 1 s is held within 5 ms of its aim by playing a chunk of 240 ring frames as 239 or 241 (237 while
    10 ms above: 1.25 %; linear interpolation). **Silence is cut, sound is not**: while the level is 10 ms above its
    aim, a chunk at the ring's head that is digital silence (every sample within ±1) is dropped, so a backlog (a new
    track's stall, a burst of late periods) goes at the first pause instead of over 16 s at 1.25 %. **AAudio's
    buffer** (AudioFlinger's start threshold, and the most a blocking write leaves queued) is a burst plus the
    target plus one chunk, set again when the target moves (`ONEIOS_AUDIO_BURSTS=N` fixes it at N bursts as
    before). Above the target plus 60 ms the ring drops its oldest audio to the target (an overflow). Until the
    server takes the stream's first frames (a newly opened track takes nothing for about 200 ms) nothing is cut:
    the ring holds 500 ms, and after the stall its backlog (plus 40 ms) is the limit. A partial blocking write (a
    stall over 200 ms) is finished, not dropped. The guest's STOP keeps the stream open for `ONEIOS_AUDIO_LINGER_S`
    (60 s): what the ring holds plays, then silence; iOS stops and starts its device around each sound, and a
    reopened track stalls again. The price is One UI's speaker path kept on with silence for that minute.
  - Input: a reader thread, blocking `AAudioStream_read` of 240 frames, input preset VOICE_RECOGNITION, the first
    channel to xnuhost, performance mode NONE. `audio/backend.rs` drops what an earlier recording left in the socket at
    each input START.
  - Log (xnuhost's log; the numbers are the host test's): `oneios-audio: ready: performance mode low latency, MMAP
    exclusive first (shared only with system_server) (a blocking writer at SCHED_OTHER, uclamp.min 512: no data
    callback, no realtime thread), AAudio buffer a burst + the target + 5 ms, ring 500 ms, target 5 ms on MMAP (a new stream at 10), 20 ms
    on a mixer (at most 80, down 5 ms per 20 s without an underrun), linger 60 s`; `oneios-audio: probe: speaker
    latency 720 frames (15 ms) on MMAP exclusive: the DSP reads the buffer: 5 ms below AAudio's read + 10 ms of level
    when a period comes in` and xnuhost's `audio: speaker latency 720 frames (15 ms) measured by the helper:
    oneios-audio-latency=720`, then `oneios-audio: iOS is told an output latency of 720 frames (15 ms)`;
    `oneios-audio: speaker open: 48000 Hz, 2 channel(s), low latency asked, low latency given, sharing exclusive,
    mmap 1, burst 192, buffer 672 of 3072 frames, device 3, session -1; MMAP exclusive: the DSP reads the buffer`
    (on a mixer: `...; a mixer track (MMAP not given)` or the reason MMAP was passed over); on a mixer, once the
    server has pulled five times, `oneios-audio: speaker: the server pulls N frames every N ms: the level follows its
    pulls`; `oneios-audio: speaker: target N ms (20 s without an underrun)`; every 10 s and at each stop `speaker
    running|stopped ...: frames in, played, underruns, overflows, slips +N/-N, N frames of silence cut, ring N ms
    (min..max, target N, peak N), margin N ms, the reader takes frames all the time (MMAP exclusive) | server pulls
    N frames every N ms, AAudio N ms queued, N xruns; latency about N ms; end-to-end N ms (max N; the guest's period
    late by N ms + the host N ms; iOS is told N ms)` (`margin`: the level above what the reader takes before the
    guest's next period, or above the next pull, averaged; it should sit near the target. `end-to-end`: from iOS's
    sample time to the speaker, per guest period since the last report); the same for the microphone.
  - Fixed 2026-11-12: the helper's state reports were blocking sends that xnuhost reads only while the microphone
    runs, so after a few hundred speaker starts the socket would fill and the helper stop for good. They are
    `MSG_DONTWAIT` now.
- Why AAudio and not tinyalsa: on this SoC a PCM device plays only after the AudioReach graph is set up through the
  AGM plug-ins and PAL, which the audio HAL does; opening the card beside it would also fight audioserver.
- Tests: `runtime/bridges/audio/test_audio_helper.rs` (`cargo test -p onebridges audio::`, about 50 s of real time; the C's `tests/test_audio_helper.c`, every section ported; the check counts below are the C's): the helper against a
  fake AAudio whose server thread stands in for AudioFlinger's normal mixer (it starts reading once the track holds
  its buffer size, then takes a whole period of `pull` frames each period and nothing in a period where the track
  holds less; burst and pull set apart): no underrun or overflow at 0 and ±2000 ppm, the drift steered the right way
  over the last 6 s of 9 and the level ending within 10 ms of its aim, latency under 120 ms, the microphone's
  periods in order, the linger, a 200 ms start stall followed by silence (the backlog cut as silence, a marker 1 s
  later on time), a guest 40 ms late every 0.5 s (underruns raise the target; it is back at 20 ms 5 s after), the
  latency per stage at six phases of the pulls (below), MMAP not refused (NONE) and MMAP in use anyway (opened again
  NONE), LOW_LATENCY only with `ONEIOS_AUDIO_PERF=low`, a clean stop when the socket closes: 11,101 checks (most are the guest's sends; timing checks are skipped, each with a line, when a loaded host runs the test late: since 2026-11-25 "late" also counts a canary thread on a 2 ms absolute schedule, because a host that ran only the helper's own writer late failed `audio_helper` with 1 underrun at a load average of 24 while the fake server and the sends were on time).
  Since 2026-11-15 the fake HAL can also give MMAP exclusive or shared, and the test checks the path choice, the MMAP
  level, the end-to-end figure, the probe and the target's recovery on MMAP (20,213 checks; "Latency end to end"
  below). `devices/test_devices.rs` (the C's `test_bridges.c`) checks
  that virtio-snd takes each output period inside the guest's notify (0 in flight), and that the latency probe of a
  back end other than the helper is `-ENOTSUP`.

### Measured on the phone (2026-11-12, `bridgectl audio`, One UI running, no session)

| What | Result |
|---|---|
| uid 0 opens an AAudio output and input beside One UI | yes, no SELinux denial (`dmesg`: 0 `avc: denied`), domain `ksu` |
| Track | a normal mixer track (AudioFlinger: flags 0x000, frame count 3200, `Latency 133 ms`), 48 kHz stereo, `mmap 0`; written down as deep-buffer, but [F `/vendor/etc/audio_policy_configuration.xml`] the Speaker's route has only `primary-out`, `fast` and `mmap_no_irq_out`: [I] the track is on `primary-out` |
| 12 s of a 440 Hz tone at -30 dBFS | 0 underruns, 0 xruns, 0 overflows, 70 slips; a first run had 3 overflows at the start (the track's stall) |
| Latency (written to presented, AAudio's timestamp) | 128-137 ms: AAudio 128-136 ms (our 67 ms buffer + the deep-buffer path), ring 1-5 ms |
| Second tone 0.5 s after a stop | the lingering stream: no new open, no stall, 0 underruns |
| Microphone, 2 s | 92,400 frames (96,000 expected; the stream's start), room noise RMS -52 dBFS, peak -41.5 dBFS |

### In a session (2026-11-12, agent prelink's two sessions: `kernel.kc` `66faa3e8` from main 924a0d9, runtime 0.1.8-dev; read from their `xnuhost.log`)

- Kernel: `ONEIOS AUDIO: on: virtio-snd up: output stream 0, input stream 1 x1 (found 1, stage 3, 2 streams);
  IOAudio2 devices: Speaker and Mic published`, `DroidVMAudio: published Speaker=1 Mic=1 ... output latency 6480
  frames`, 1.2 s after xnuhost placed the kernel.
- audiomxd opens both devices and takes hog mode: `2 clients (hog 106)`, `4 selectors (0 refused, last 6)`, `9 maps`
  (the status pages and both rings), without `owner-hide-vmm`. In the first session nothing started IO.
- The second session played iOS's first sound through the whole path: the helper opened its stream (`none, sharing
  shared, mmap 0, burst 1600, buffer 3200 of 4800`), 12,720 frames (265 ms) came in 0.2 s, and the guest stopped.
  The guest's report after it: `6 selectors (0 refused, last 1)` (StartIO and StopIO), `engine 53 periods, 9 late,
  12720 frames played`, `virtio-snd 53 tx periods, 0 dropped, 0 errors`: audiomxd ran IO for 265 ms, and 9 of 53
  engine periods were late by more than a period (the vCPU ran late; the engine then sends back to back), which is
  why the frames came in a burst.
  The helper of that runtime cut 5,760 frames (2 overflows: the new track's stall against an 80 ms limit) and
  cleared the ring at the STOP: fixed after it (above), not yet run on the phone. `0 underruns`, `0 xruns`; the
  stream closed after the 15 s linger. Which sound it was and whether it was heard: not known (not my session).
- With system_server gone the helper opened and played (the stream above): AAudio from uid 0 works in a session.

### "Very slow" playback: the cause (media, 2026-11-12: iOS's logs of the 2026-11-11/12 sessions and the 14:12 session)

- **[F] iOS's audio I/O thread could not start for large I/O buffers.** In every boot audiomxd logs `Throwing Exception:
  not (kernel_error == 0) AMCP::Utility::Thread_Utilities::configure_thread_for_realtime - thread_policy_set failed.
  Cycle Size: 1536000 Thread Parameters: 1536000 1200000 1536000 1` (2229115 for the Null device), then `An Exception
  was thrown during Init`, `IO Stopped Context 80 after 0 frames`, `AQMEIO.cpp:201 timed out after 3.000s` and
  `System sound finished playing ... total time 2441 ms` (2.4-3.3 s in each boot). The guest's counter runs at
  19.2 MHz (`host: ... counter 19200000 Hz`): the cycle, 1536000 ticks, is 80 ms (`vaemCalculateAndSetDeviceBufferDuration:
  duration = 0.080, ... 3840`), and the computation, 1200000 ticks, is 62.5 ms here but 50 ms at Apple's 24 MHz. XNU
  refuses a computation above `max_rt_quantum` (50 ms = 960000 ticks at 19.2 MHz; osfmk/kern/thread_policy.c). So
  every sound played with a large buffer (system sounds: buffer 3072 frames; long-form media) got no I/O at all and
  waited out the 3 s timeout; a 1024-frame buffer (the Settings ringtone preview of the 14:12 session: `IO Stopped
  Context 96 after 52224 frames`) asks less and played. macOS-DroidVM found the same on its 19.2 MHz board (WebKit's
  players stopped at their first second). [I] This is the "very slow": sounds seconds late or missing, players that
  stall.
- **Fix: hosted 0052** (`kernel/patches/oneios-hosted/0052-rt-computation-held.patch`): a computation above the
  maximum is held to it when the constraint allows. The guest's scheduler only: no host thread changes its policy.
  Needs a new `kernel.kc`. Expected in iOS's log after it: no `configure_thread_for_realtime` exception, `IO Stopped
  Context N after N frames` with N > 0 for system sounds, no `timed out after 3.000s`; in xnuhost's log a
  `speaker open` at the lock click or a keyboard click, `frames in` close to the sound's length.
- **The host path's latency** (the rest of the delay, after the fix): 131-142 ms in the 14:12 session (`AAudio 131 ms
  queued`), as measured beside One UI. It is AAudio's buffer level (one 1600-frame burst plus a 20 ms target, about
  53 ms) plus the normal mixer and the HAL (about 78 ms). **Superseded on 2026-11-13** by "Latency per stage" below
  (the helper's level measured in a harness, the burst shown to be the mixer's period, the level, the target, the
  buffer changed; the reported latency not yet). What was looked at on 2026-11-12:
  - a non-deep-buffer route: the track is on `primary-out` already (above); the `fast` port needs a FAST track,
    which AudioFlinger grants only to a callback or a Java writer and then raises that client's thread to SCHED_FIFO
    through system_server: not allowed (no realtime thread) and not there in a session. MMAP is out the same way.
  - a smaller buffer: `ONEIOS_AUDIO_BURSTS=1` and `ONEIOS_AUDIO_TARGET_MS=10` are the knobs (xnuhost's environment, which the helper inherits; no `xnuhost.conf` key); not
    made the default, because the server's mixer period on this phone is not measured (the burst of 1600 is the
    track's notification period, not the mixer's) and an underrun is worse than 30 ms.
  - the stream kept open in silence: the linger is 60 s now (above). A sound after a longer pause pays the open
    and the new track's first 200 ms once.
  - the latency iOS is told (`oneios-audio-latency`, 6480 frames = 135 ms): it matched the 131-142 ms measured (the new helper: about
    105 ms predicted, below; the default is unchanged until the phone measures it).
  - iOS's own buffer: system sounds use a 3072-frame I/O buffer (64 ms) of iOS's choosing; not changed.

### Latency per stage (fix-audio-latency, 2026-11-13; host-tested, not run on the phone; the mixer-track path, superseded as the default by "Latency end to end" below)

The fault (the phone's 23:45 boot of 2026-11-12): `DroidVMAudio: ... output latency 6480 frames`, `oneios-audio:
ready: performance mode none, MMAP off, AAudio buffer 2 bursts, ring 500 ms, target 20 ms (at most 80), linger 60
s`, playback about 130-140 ms late.

**What the owner hears.** iOS's HAL adds a device's `output latency` (and its safety offset) to the time stamps it
gives its clients; AVFoundation's players use them to show a video frame when its sound comes out. So the number
delays pictures (A/V sync), not the sound: DroidVMAudio's engine plays its ring on its own clock whatever the
property says. A tap or key click that comes late is the real path below; a reported latency larger than the path
shows only as video waiting for its sound (sound ahead of the lips), a smaller one as sound behind the lips.

| Stage (the order a sample takes) | Before | After | How it is known |
|---|---|---|---|
| iOS's HAL: the I/O buffer it writes ahead (1024-3840 frames, 21-80 ms, iOS's choice per client) plus the safety offset (480 frames, 10 ms) | the same | the same | [F] iOS's logs (`vaemCalculateAndSetDeviceBufferDuration: duration = 0.080`), DroidVMAudio.cpp; iOS's own, as on a device |
| The guest's engine (hands a period on once it has passed) | 0-5 ms | the same | DroidVMAudio.cpp `run()` |
| virtio-snd, guest to xnuhost | under 0.01 ms, 0 periods in flight | the same | `devices/test_devices.rs` (C: `test_bridges.c`): each period is with the back end before the guest's notify returns (0.7 us on average, 6 us at most); the guest's 16 slots (`SND_SLOTS`) never fill, so fewer slots would cut nothing |
| Socket and the helper's ring | 10.5 ms (harness; the writer waited for 244 frames and polled every 2 ms; the phone's reports said 1-5 ms) | 0.1-0.7 ms | harness |
| AAudio's queue, to the server's read | 62.9 ms (harness: the writer filled AAudio to its 2-burst buffer, 3200 frames) | 32.7 ms (the target plus half a pull) | harness |
| Android after the read: the normal mixer, the HAL, the DSP | 65-73 ms | the same | [I] the phone's AAudio timestamp latency of 2026-11-12 (128-136 ms written to presented) less the old helper's 63 ms in the harness |
| **Host path** (the helper's `latency about N ms`) | 131-142 ms (phone) | **about 98-106 ms** [I, predicted] | the two rows above |
| A new stream's first sound (the open and the new track's ~200 ms before the server reads) | late by the stall, the backlog then played 1.25 % faster for about 16 s | the backlog's silence is cut at the sound's first pause: a marker 1 s after a 200 ms stall went from 268 ms to 22 ms (harness) | harness |

The harness: `test_audio_helper.c`'s latency cases (now `audio/test_audio_helper.rs`) (`stage:` lines), the helper of `origin/main` 3d0644f and the new
one built against the same fake (pulls of 1600 frames, burst 1600, the guest starting at six phases of the pulls, 60
markers each), averages:

| Fake server | Helper | Socket + ring | AAudio queue | Guest send to server read (max) |
|---|---|---|---|---|
| pulls 1600 (33 ms), burst 1600: the phone's | before | 10.5 ms | 62.9 ms | 73.4 ms (84.3) |
| | after | 0.1-0.7 ms | 32.7-34.1 ms | 33.4-34.2 ms (44.5-45.0) |
| pulls 800 (17 ms), burst 1600 | before | 6.4 ms | 55.9 ms | 62.4 ms (72.0) |
| | after | 0.1 ms | 25.6-27.0 ms | 25.7-27.2 ms (34.4-35.3) |
| a 200 ms start stall, then 1 s of silence, then markers | before | 201.6 ms | 66.4 ms | 268.0 ms |
| | after | 0.1-0.2 ms | 21.7-22.0 ms | 21.8-22.1 ms |

(Before, in the harness, also failed 13 of the new test's checks: the drift and level checks and the stall case.)

**The burst is the mixer's period** [I, from AOSP `main`'s sizing, not read in One UI's build]: the phone's track has
burst 1600 of capacity 4800 (`bridgectl audio`, 2026-11-12). A normal track's notification period (AAudio's burst)
is its frame count over `nBuffering`, 3 when the frame count is three normal-mixer periods, else 2
(`PlaybackThread::createTrack_l`), and the frame count is `calculateMinFrameCount` = a whole number of mixer
periods. 4800 / 1600 = 3 holds only for a mixer period of 1600 frames (33.3 ms), which also means `primary-out` has
no fast mixer in front (a fast mixer's normal sink is 20-24 ms) and reports a latency of 100-133 ms. The helper now
measures it (`the server pulls N frames every N ms`).

**What changed, and what each measured** (all in the harness above; the phone has not run any of it):
1. The level follows the server's pulls (the old one was phase-blind: a burst plus the target at every moment, then
   AAudio filled to 2 bursts): AAudio's queue 62.9 -> 32.7 ms; with pulls of 800, 55.9 -> 25.6 ms (the burst no
   longer counts, the pull does).
2. The writer is woken by each period and plays a chunk as soon as a period is in the ring (slips change the output
   length instead of waiting for 241 frames): socket + ring 10.5 -> 0.1-0.7 ms.
3. AAudio's buffer is a burst plus the target plus a chunk (2800 frames on the phone) instead of 2 bursts (3200): it
   is AudioFlinger's start threshold, so a new stream starts 400 frames (8 ms) lower, and a backlog waits in the
   ring where its silence can be cut.
4. Silence in a backlog is cut: after a 200 ms stall the next sound is on time once a pause has come (268 -> 22 ms);
   continuous sound still loses a backlog only by playing 1.25 % faster (as before).
5. The target comes back down: 5 ms per 20 s without an underrun (a guest 40 ms late every 0.5 s raised it to
   25 ms; 5 s on time brought it back to 20). Before, it only went up, for a stream that lingers 60 s after each
   sound. The floor stays 20 ms: the guest's engine was late by more than a period in 9 of 53 periods on the phone
   (2026-11-12), and an underrun is a gap.
6. LOW_LATENCY, opt-in (`ONEIOS_AUDIO_PERF=low`; above, "Performance mode"): no FAST track and no realtime thread for a blocking
   writer (AOSP source); the RAW flag it carries may move the track to the `fast` output's normal mixer [U]. Nothing
   to measure on the host: the fake has one output.
7. The reported latency: NOT changed (6480 = 135 ms, which also leaves the engine's 5 ms out). The new helper predicts 5040
   frames (105 ms = 5 ms + about 100 ms); a kernel build with that default was stopped at the hand-off of 2026-11-13: set `oneios-audio-latency=5040` (or the measured value) in the boot arguments instead.

**Not done, and why.** A FAST mixer track or MMAP needs a realtime client thread (AAudio's callback path asks
system_server for SCHED_FIFO), which the way back forbids. [I, AOSP source] AudioFlinger also gives a FAST track
without any priority request to a `TRANSFER_OBTAIN` client and to a synchronous Java writer (`clientTid` -1): the
next lever for the 65-73 ms after the read, but only through libaudioclient's private C++ API (no NDK, no stable
ABI across One UI builds) or a Java writer (app_process) beside xnuhost; not tried. iOS's own I/O buffer and safety
offset: unchanged (a smaller safety offset would glitch when the guest's audio thread is late).

**On the phone (what waited for it, for the helper of 2026-11-13; superseded by "Latency end to end" below, whose defaults are LOW_LATENCY, MMAP exclusive and the measured output latency).** A session with that runtime (any `kernel.kc`; the kernel was unchanged):
- xnuhost's log: `oneios-audio: ready: performance mode none ...`; `speaker open: ... none asked, none given, ...
  mmap 0, burst B, buffer B+1200 of C frames`; `oneios-audio: speaker: the server pulls N frames every M ms`
  (expected 1600 every 33.3: then the inference above holds); then a second session (or `bridgectl`, below) with
  `ONEIOS_AUDIO_PERF=low` in xnuhost's environment: `low latency asked, none given` expected (a `mmap 1` or a `given
  low latency` would be new: then leave it off), and a smaller N means RAW moved the track to the `fast` output;
  `speaker running|stopped ...: ... margin N ms` near the target (20); `latency about N ms` (AAudio's timestamp:
  written to presented, plus the ring): expected about 95-105, was 130-137; `0 underruns`, and if there are some,
  `target N ms (20 s without an underrun)` lines bringing it back. No `thread N was SCHED_FIFO` line.
- The reported latency: the kernel still says `output latency 6480 frames`. Set `oneios-audio-latency=` to (N + 5) x
  48 frames, N the helper's `latency about N ms`, in the `boot-args=` line of `xnuhost.conf` (5040 if N is 100), and
  then make it the default (`tools/oneios-tool/crates/oneios-kernel/src/staged/mod.rs` `output_latency!`, the goldens
  `tests/kernelgen/golden/synthetic/audio.out`, `stdout.txt`, `staged.sha256`, and a kernel build + prelink).
- Beside One UI, without a session (the same as 2026-11-12, so the two compare): `bridgectl audio
  /data/local/tmp/oneios-audio 12`, then once more with `ONEIOS_AUDIO_PERF=low`; the `latency about` of each says
  what RAW does. `dumpsys media.audio_flinger` while it plays shows which output thread holds the track (its pid) and
  the thread's frame count (the mixer's period).
- The owner's ear, end to end (touch to sound): Settings > Sounds & Haptics > Keyboard Feedback > Sound on; record
  the phone with another device's microphone while tapping keys with a fingernail (the nail's click on the glass is
  the first click in the recording, the keyboard's sound the second). The gap, over ten taps, before and after; it
  includes iOS's own I/O buffer, so it is longer than the host path. A/V: a lip-sync test video (a flash with a
  beep) in Safari, filmed with sound by another device: the beep before the flash means the reported latency is
  too large, after it too small.

### Latency end to end (fix-audio-latency, 2026-11-15; host-tested and built, not run on the phone)

The fault (the owner, high priority): "audio doesn't play in time, the delay of audio playback is very high". The
8644ae9 session's `xnuhost.log`: `oneios-audio: ready: performance mode none ..., MMAP off, ...`, `speaker open:
48000 Hz, 2 channel(s), none asked, none given, sharing shared, mmap 0, burst 1600, buffer 2800 of 4800 frames,
device 3`, `speaker running: ... ring 0 ms (0..0, target 20, peak 30), margin 20 ms, server pulls 960 frames every
19.9 ms, AAudio 106 ms queued, 2 xruns; latency about 116 ms` (105-123 ms over the session, the host side alone);
the kernel's `DroidVMAudio: published ... output latency 6480 frames` (135 ms told to iOS).

Each part, from iOS's mix to the speaker, its cause and the fix:

| Part | Cause | Fix | Before | After |
|---|---|---|---|---|
| iOS's I/O buffer: the HAL writes one to two I/O buffers plus the safety offset ahead of the device's clock (a frame waits 1.5 buffers + the safety offset on average) | [F] CoreAudio's `HALS_IOContextDescription::CalculateMaximumIOBufferFrameSize` (24A446's dyld cache, read with `ipsw dyld disass` on the Linux PC): the smallest `io buffer frame size` of the context's devices x 0.375, at most 4096. DroidVMAudio's ring was 8192 frames: at most 3072, which system sounds take (iOS asks 0.080 s, 3840: `vaemCalculateAndSetDeviceBufferDuration`, "system sounds: buffer 3072 frames" above). 0.375 is 3/8: two buffers ahead (3/4 of the ring) and a quarter for the device's read | the speaker's ring 1920 frames (`oneios-audio-ring`; a whole number of periods): at most 720 frames (15 ms) | 1.5 x 3072 + 480 = 5088 frames, 106 ms for a system sound [I, from the cap] | 1.5 x 720 + 240 = 1320 frames, 27.5 ms at the cap [I]; the guest's `speaker engine:` line measures it |
| The guest's engine | handed a period on once it had passed (+240 frames) behind a safety offset of 480 | hands the period on as it starts; the safety offset is that period (240): the HAL has written it by then | 5 ms after the safety offset | 0 (the safety offset is in the row above) |
| The ring's wrap (every device) | 8192 is not a whole number of 240-frame periods: once a ring (171 ms) the engine read and zeroed 208 frames past the ring's buffer (the microphone wrote them), and the ring's first 208 frames were never played; the zero time stamp moved only every 245760 frames (5.1 s), when a period happened to end on a wrap | a bounce buffer for a period over the end; the zero time stamp at each wrap | a 4.3 ms piece of the next allocation every 171 ms [I, from the code] | none |
| virtio-snd, the socket, the helper's ring | (unchanged: 0 periods in flight) | | under 1 ms | under 1 ms |
| The host: AAudio and Android after it | a normal mixer track (performance mode NONE; LOW_LATENCY cannot get a FAST track for a blocking writer) on `primary-out`: AAudio's queue (the target above a pull of 960-1600 frames) and the mixer, the HAL and the DSP after the read | LOW_LATENCY, MMAP exclusive (the DSP reads our buffer; a blocking SCHED_OTHER writer with uclamp.min 512); the level 5 ms (at least a burst) above what the DSP takes before the guest's next period (on MMAP shared a burst more: the endpoint takes one at a time); a new stream starts at 10 ms; AAudio's xruns and an underrun raise it 5 ms; it comes down 5 ms after 20 s without one only when the latest guest period of those 20 s was 3 ms inside the lower target (the floor of 5 ms needs periods within 2 ms) | 105-123 ms (8644ae9, phone) | [I] about 10-20 ms: the level 5-10 ms + what the HAL and DSP hold below the read (on the phone: the probe's `N ms below AAudio's read`) |
| What iOS is told (`output latency`) | a fixed 6480 frames | the helper's probe before the boot (`oneios-audio-latency=` from xnuhost) | 135 ms told, about 121 ms true | measured each boot |

So for a system sound (iOS at the cap): about 111 + 116 = 230 ms from iOS's mix to the speaker before [I], about
27 + 15 = 42 ms after [I]; from iOS's sample time to the speaker (what `output latency` means, and what A/V sync
uses) 121 ms before, 10-20 ms after [I]. A smaller ring lowers the first part further: `oneios-audio-ring=1440`
(at most 540 frames) leaves the HAL only 120 frames of slack for a late engine at the cap; 1920 leaves 240 (5 ms).

**One raise per starvation, and the probe's prefill** (2026-11-28, from YMGPwcca/OneiOS `c4d9e318`, `7cf70ce7`,
`4dd7242c`; host-tested, not run on a phone). AAudio's MMAP xrun counter goes up on each write attempt while its read is
ahead of the write: 18 increments in 0.3 ms on their SM-S948B, one starvation. The writer raised the target 5 ms for
each, so one episode put the level at its 80 ms ceiling and kept it there as latency. Now the writer raises the
target at most once per guest period (`CHUNK`, 5 ms) for xruns and underruns together (`Ring::raise_target`); the
counts in the `speaker running` line (`N underruns`, `N xruns`) still count every report. On every phone (a fix of
how the level reacts, not a new default); the S24 Ultra's line shows it as a lower `target_peak` after an xrun burst.
Test: `aaudio_helper::raise_tests`. `ONEIOS_AUDIO_PROBE_PREFILL=1` (off by default; the `galaxy-s26-ultra` row of
the host table sets it, 7h) fills the AU_PROBE speaker stream's buffer with silence by non-blocking writes before
`requestStart` (`oneios-audio: speaker prefill: N/N frames before requestStart`): on their phone a probe stream
started underfilled took 480 of 576 frames and never moved FramesRead or gave a timestamp. The frames already
written count in the stream's own frame counter, so the latency figure is not short by the silence. A guest START's
stream is never prefilled. Test: `aaudio_helper::prefill_tests`.

**Why not a FAST track.** [F, AOSP `main`'s source, not One UI's build] AAudio's legacy path asks
`AUDIO_OUTPUT_FLAG_FAST` for LOW_LATENCY but with `TRANSFER_SYNC` for a blocking writer, and `AudioTrack::
createTrack_l` takes FAST off ("denied by client": a synchronous writer gets FAST only with `threadCanCallJava`,
which AAudio passes false). A FAST track needs a data callback, whose thread AudioFlinger raises to SCHED_FIFO
(the way back forbids it, and the request through `scheduling_policy` would wait for system_server forever in a
session). MMAP exclusive needs neither: the DSP itself reads the buffer, `AudioStreamInternal` starts a thread only
for a callback, and neither `AAudioServiceStreamMMAP` nor AudioFlinger's `MmapThread` asks for a priority. MMAP
shared does (its endpoint thread in audioserver registers through `android::requestPriority`, which loops on
`checkService("scheduling_policy")` with `sleep(1)` forever without system_server): kept only while system_server
runs. What this phone's HAL gives: [U] until the phone runs it. The phone has `aaudio.mmap_policy` 2,
`aaudio.mmap_exclusive_policy` 2 and a `mmap_no_irq_out` port on the speaker's route (above), so MMAP exclusive is
expected; the helper's `speaker open` line says it (`sharing exclusive, mmap 1, burst B`).

**End to end, measured (lasting lines).**
- Host (`oneios-audio: speaker running|stopped ...; end-to-end N ms (max N; the guest's period late by N ms + the
  host N ms; iOS is told N ms)`): per guest period, its lateness against the guest's schedule (the earliest arrival
  of the last one to two seconds less its sample time, so that a guest that paused or lost a period is not late for good: the guest's engine hands period n on at its start, on the same counter as the
  host's `CLOCK_MONOTONIC_RAW`) plus what the ring and AAudio hold ahead of it when it comes in (frames written but
  not yet presented, from `AAudioStream_getTimestamp`). That is iOS's sample time to the speaker. A kernel from
  before this change hands a period on 5 ms later than the model says: its figure is 5 ms short.
- Guest (`ONEIOS AUDIO: speaker engine: N periods, taken late by N us on average (max N); the HAL wrote N..N frames
  ahead (N on average, N ms: iOS's I/O buffer and safety offset), N periods tight (ring N frames)`, every 30 s while
  it plays): the HAL's write end (`EngineStatus` +0x20) against the period being taken is iOS's mix to the handoff;
  `tight` counts periods where the HAL had written within a period of overwriting what was not taken yet (then raise
  `oneios-audio-ring`). If the HAL does not fill the write end, the line says `the HAL's write end not ahead (last N)`.
- iOS's mix to the speaker = the guest's average lead + the host's end-to-end.
- The phone check: `bridgectl audio-loop` (runtime/bridges/README.md, "On the phone"): clicks into the helper, heard
  by the microphone: the round trip bounds the speaker's part from above.

The Rust speaker test (`audio::test_audio_helper::audio_helper`) inserts four 40 ms stalls in two seconds
of playback on both the mixer and exclusive MMAP paths. Each stall starts midway through a half-second
block so all eight late packets can catch up before the six seconds of on-time playback. The test
checks that the playback target rises during underruns and decays once packet arrivals settle.

**Tested on the PC** (the C's `runtime/bridges/tests/test_audio_helper.c`, 20219 checks, 0 failed; the box had a load of 12-40
on 4 CPUs from other agents' qemu boots and builds, so every timing check was skipped with its line and the figures
below are under that load): a fake HAL with MMAP exclusive (burst 192 taken at once every 4 ms, a timestamp 240
frames behind the read): one open, `sharing exclusive, mmap 1`, floor 5 ms, a new stream at 10 ms; the probe
answered 720 frames (5 ms below the read + the 10 ms level), and the stream it opened was the one the next START used.
**The CI runner (a lightly loaded 4-CPU VM, PR #51's first run) found one underrun in 9 s on MMAP exclusive at a 5
ms target, with 0 xruns**: the helper's own "about to run dry" with the ring empty, and so a gap of silence, which
the phone would hear too. Two causes, both fixed: priming ended when the ring's chunk and AAudio's silence together
reached the need, so the guest's first chunk went in on whatever the DSP had left of the silence (up to a burst under
the target), and a slip up came only 5 ms under a 5 ms target (never); and 5 ms leaves a guest period only 3 ms to
be late, which the runner's (and a phone's busy vCPUs') periods were at times. Now priming fills AAudio itself to
the need, a level 1 ms under the target slips up, a new MMAP stream starts at 10 ms and comes down only when the
guest's periods were on time for it. The figures below are from before that fix; over six runs the six
latency sounds' end-to-end was 16-42 ms (16.3 at the lowest load, 12-15; the guest's lateness 0.8-2.4 ms), AAudio's
queue 13-34 ms, the target raised by the fake DSP's xruns when the loaded host ran the writer late (each +5 ms),
against the mixer track's queue 22-41 ms and end-to-end 17-77 ms in the same runs (that fake presents a pull's frames
from the pull on, so its end-to-end is under its queue); MMAP shared without system_server closed before
its start and a mixer track opened, with it kept; AAudio_setMMapPolicy refused: a mixer track kept LOW_LATENCY;
`ONEIOS_AUDIO_PERF=none` and `ONEIOS_AUDIO_MMAP=off`; a guest 40 ms late every 0.5 s on MMAP: 3 underruns, the
target up to 10-25 ms and back down as far as the guest's lateness allows. `origin/main`'s helper and test under the same load failed 5
checks (overflows, the stall's silence cut, the markers): this test now skips those, as the other timing checks,
when the host ran it late. `test_bridges.c` (now `devices/test_devices.rs`): the probe of a non-helper back end is `-ENOTSUP`. The kernel's edit
list against the pinned `DroidVMAudio.cpp` and the goldens: `cargo test -p oneios-kernel`; the hosted kernel build
(`HOSTED_OUT=audiolat`, 1229 s; `compare-golden.sh`: the audio files the same) and its prelink (`kernel.kc`
`ee72d94886023f31`, audit 0 failures). A PC boot of it was not run: the box's qemu queue had five boots of up to 100
minutes ahead, and a PC boot plays no iOS sound (the null back end), so it would only show the attach lines.
**The PC cannot show:** the phone's HAL and DSP (whether MMAP exclusive is given, its burst,
what it holds below the read), the real end to end, iOS's I/O buffer and the HAL's write end (no iOS sound plays on
a PC boot with the null back end), the round trip through air.

**On the phone (what waits for it).** A session with this runtime and kernel:
- xnuhost's log: `audio: speaker latency N frames (N ms) measured by the helper: oneios-audio-latency=N`, the
  helper's `probe:` line, `speaker open: ... low latency asked, low latency given, sharing exclusive, mmap 1, burst
  B ...; MMAP exclusive: the DSP reads the buffer` (or the reason it fell back), no `thread N was SCHED_FIFO` line;
  `speaker running: ... 0 underruns ..., N xruns; latency about N ms; end-to-end N ms (...)`: expected 10-20 ms, was
  116-121.
- The kernel's log: `DroidVMAudio: speaker: ring 1920 frames (iOS's I/O buffer at most 720), safety offset 240, each
  period handed on as it starts; output latency N frames` (N the probe's), and while sound plays `ONEIOS AUDIO:
  speaker engine: ... the HAL wrote N..N frames ahead ...`: expected 960-1680 (720 x 1..2 + 240), 0 tight.
- iOS's own log (`oneios-tool ioslog show ... --proc audiomxd`): `vaemCalculateAndSetDeviceBufferDuration` asking
  what it asks, the HAL taking at most 720 frames; no `Cannot set audio buffer frame size`.
- Beside One UI: `bridgectl audio /data/local/tmp/oneios-audio 12` (the probe, the path) and `bridgectl audio-loop
  /data/local/tmp/oneios-audio 10` (the round trip); then the keyboard-click recording above, before and after.
