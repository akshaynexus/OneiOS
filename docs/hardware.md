# Hardware bridges

Start with the [tested devices](../README.md#devices) and the [engine selection rules](architecture.md#engine-selection).
The same phone can run different hardware paths. Hosted XNU pairs [guest drivers](../drivers/README.md)
with [host bridges](../runtime/bridges/README.md). Native sessions use [iKernel](native-runtime.md).

## Diagnose a device report

1. Record the exact model, chipset, engine, iOS build and runtime version. Check the
   [device profile and backend](hardware-platform.md) before comparing another phone.
2. Use existing logs first. For an authorized phone, inspect the installed state with
   `oneios-tool phone status`. Use `oneios-tool phone ikernel status` for native sessions.
   See [log collection](agent-workflows.md#phone-diagnostics) for commands.
3. Match the symptom to one section below. Check both the guest request and the host response.
   Keep the current image and unrelated settings intact. Use the [targeted update guide](../CLAUDE.md#existing-phone-installations)
   only when the task includes a change.
4. Report the observed result, the test conditions and what remains unverified. A host test
   cannot establish device behavior. If you ran a session, include the return to One UI.

## Find the failing component

| Symptom | Read first | Check separately |
| --- | --- | --- |
| Wrong device profile or CPU topology | [Host detection and backends](hardware-platform.md) | [Porting a new device](porting.md) |
| Black screen or uneven frame pacing | [Graphics and display](gpu.md) | [Display helper](../runtime/display/README.md) |
| Wi-Fi fails to join or loses the network | [Wi-Fi association and DHCP](hardware-wifi.md) | [Earlier startup and packet-loss investigations](hardware-wifi-history.md) |
| Bluetooth starts but pairing fails | [Controller and pairing](hardware-bluetooth.md) | [H4 callbacks on 24C69](hardware-bluetooth.md#native-bluetooth-h4-callback-on-24c69) |
| Peers appear but transfers fail | [AirDrop and AirPlay](airdrop.md) | [AWDL transport](hardware-airdrop.md) |
| Mobile data or location is missing | [Data slot and GNSS](hardware-radio.md) | [Modem transport](cellular.md) |
| Missing taps or keyboard feedback | [Haptic routing](hardware-haptics.md) | [Touch and S Pen input](hardware-input.md) |
| Speaker stops or audio breaks up | [Playback and latency](hardware-audio.md) | [Volume and microphone capture](hardware-audio-capture.md) |
| Camera opens but capture fails | [Preview and capture paths](hardware-camera.md) | [Per-lens results](camera-todo.md) |
| Video freezes or fails to play | [Encoding and decoding](hardware-video.md) | [Encoder implementation](../runtime/bridges/encoder/README.md) |
| Screen brightness, rotation or stylus events are wrong | [Input and sensors](hardware-input.md) | [Sensor bridge](../runtime/bridges/sensors/README.md) |
| Phone gets hot or display fails to sleep | [Battery, thermal and panel behavior](hardware-power.md) | [Return safeguards](../CLAUDE.md#protect-the-return-to-one-ui) |
| USB pairing fails | [Native USB transport](usb.md) | [Guest and host requirements](hardware-platform.md) |

## Reading the evidence

The subsystem notes preserve measurements for specific builds. An old command or test
result describes its own run. Check [current commands](agent-workflows.md#command-index)
before using it. Earlier C filenames refer to the implementation before the [Rust port](../runtime/RUST.md).
In older notes, **[F]** marks an observation, **[I]** an inference and **[U]** an unverified claim.

## Section directory

These links preserve the earlier section numbers and cited device tests.

### Device profiles and shared bridges

- <a id="0-state-at-a-glance"></a>[0. Driver and bridge inventory](hardware-platform.md#0-driver-and-bridge-inventory)
- <a id="1-cpu"></a>[1. CPU](hardware-platform.md#1-cpu)
- <a id="2-gpu"></a>[2. GPU](hardware-platform.md#2-gpu)
- <a id="7e-hardware-backends-samsung-the-default-treble-and-auto-hw-backend-2026-11-15-expanded-2026-11-29"></a>[7e. Samsung, Treble and automatic backends](hardware-platform.md#7e-samsung-treble-and-automatic-backends)
- <a id="7h-the-host-device-host-device-2026-11-21"></a>[7h. The host device](hardware-platform.md#7h-the-host-device-host-device-2026-11-21)
- <a id="8-sources"></a>[8. Sources](hardware-platform.md#8-sources)
- <a id="galaxy-s25-sm-s931b-sm8750"></a>[Galaxy S25](hardware-platform.md#galaxy-s25-sm-s931b-sm8750)

### Wi-Fi and local networking

- <a id="3-wi-fi-and-network"></a>[3. Wi-Fi and network](hardware-wifi.md#3-wi-fi-and-network)
- <a id="native-wi-fi-join-results"></a>[Native Wi-Fi join results](hardware-wifi.md#native-wi-fi-join-results)

### Bluetooth controller and pairing

- <a id="4-bluetooth"></a>[4. Bluetooth](hardware-bluetooth.md#4-bluetooth)
- <a id="native-bluetooth-h4-callback-on-24c69"></a>[Native Bluetooth H4 callback on 24C69](hardware-bluetooth.md#native-bluetooth-h4-callback-on-24c69)
- <a id="native-bluetooth-startup-without-host-flow-control"></a>[Native Bluetooth startup without host flow control](hardware-bluetooth.md#native-bluetooth-startup-without-host-flow-control)
- <a id="native-bluetooth-startup-and-settings-on-sm-s918u1"></a>[Native Bluetooth startup and Settings on SM-S918U1](hardware-bluetooth.md#native-bluetooth-startup-and-settings-on-sm-s918u1)

### AirDrop transport and AWDL

- <a id="4a-airdrop-airdrop-2026-11-22-corrected-by-quick-share-airdrop-2026-11-23"></a>[4a. AirDrop and AWDL](hardware-airdrop.md#4a-airdrop-and-awdl)
- <a id="native-ikernel-awdl"></a>[Native iKernel AWDL](hardware-airdrop.md#native-ikernel-awdl)

### Vibration, haptics and button feedback

- <a id="5-vibration-and-haptics"></a>[5. Vibration and haptics](hardware-haptics.md#5-vibration-and-haptics)

### Speaker output and audio latency

- <a id="6-audio"></a>[6. Audio](hardware-audio.md#6-audio)
- <a id="recovering-a-disconnected-native-speaker"></a>[Recovering a disconnected native speaker](hardware-audio.md#recovering-a-disconnected-native-speaker)
- <a id="quiet-gaps-between-native-sounds"></a>[Quiet gaps between native sounds](hardware-audio.md#quiet-gaps-between-native-sounds)

### Volume, underruns and microphone capture

- <a id="ikernel-takeover-speaker-handoff"></a>[iKernel takeover speaker handoff](hardware-audio-capture.md#ikernel-takeover-speaker-handoff)

### Camera preview, photos and recording

- <a id="7-camera-fable-camera-2026-11-11-camera-2026-11-12"></a>[7. Camera](hardware-camera.md#7-camera)
- <a id="v54-native-camera-routing-on-the-galaxy-s24-ultra"></a>[V54 native camera routing on the Galaxy S24 Ultra](hardware-camera.md#v54-native-camera-routing-on-the-galaxy-s24-ultra)
- <a id="ikernel-rear-video-and-43-capture"></a>[iKernel rear video and 4:3 capture](hardware-camera.md#ikernel-rear-video-and-43-capture)

### Touch, S Pen, brightness and motion

- <a id="7a-panel-backlight-and-ambient-light-fable-brightness-2026-11-11"></a>[7a. Panel backlight and ambient light](hardware-input.md#7a-panel-backlight-and-ambient-light)
- <a id="7b-touch-screen-and-buttons-fable-hid-2026-11-11"></a>[7b. Touch screen and buttons](hardware-input.md#7b-touch-screen-and-buttons-fable-hid-2026-11-11)
- <a id="7f-s-pen-spen-2026-11-15-off-by-default"></a>[7f. S Pen](hardware-input.md#7f-s-pen)
- <a id="7i-sensors-motion-front-light-barometer-and-proximity-from-the-sensor-hub-fixsensors-als-2026-11-25-extended-2026-12-06"></a>[7i. Motion, ambient light, pressure and proximity](hardware-input.md#7i-motion-ambient-light-pressure-and-proximity)
- <a id="native-motion-during-always-on-display"></a>[Native motion during Always On Display](hardware-input.md#native-motion-during-always-on-display)

### Battery, thermals and display power

- <a id="7c-battery-battery-bridge-2026-11-11"></a>[7c. Battery](hardware-power.md#7c-battery-battery-bridge-2026-11-11)
- <a id="7d-thermal-thermal-2026-11-12"></a>[7d. Thermal](hardware-power.md#7d-thermal-thermal-2026-11-12)
- <a id="oled-lock-fades-and-always-on-display"></a>[OLED lock fades and Always On Display](hardware-power.md#oled-lock-fades-and-always-on-display)
- <a id="s24-ultra-panel-policy-boot-35"></a>[S24 Ultra panel policy, Boot 35](hardware-power.md#s24-ultra-panel-policy-boot-35)

### Video encode, decode and streaming

- <a id="7g-video-encoder-hevc-encoder-hevc-guest-2026-11-15-host-and-guest-built-booted-on-the-pc-on-main-and-built-on-the-mac-2026-11-22-on-the-phone-2026-11-22-no-frame-encoded-ios-27s-tile-session-added-booted-2026-11-22-widgets-render-encode-fail-0-no-tile-encoded-yet-2026-11-23-10-bit-tiles-p010-hevc-main10-and-the-helpers-binder-threads-not-yet-booted"></a>[7g. Video encoder](hardware-video.md#7g-video-encoder)
- <a id="galaxy-s25-ultra-av1-playback"></a>[Galaxy S25 Ultra AV1 playback](hardware-video.md#galaxy-s25-ultra-av1-playback)
- <a id="ikernel-video-bursts"></a>[iKernel video bursts](hardware-video.md#ikernel-video-bursts)

### Cellular data and positioning

- <a id="native-gnss-availability"></a>[Native GNSS availability](hardware-radio.md#native-gnss-availability)
- <a id="identifying-the-mobile-data-slot"></a>[Identifying the mobile data slot](hardware-radio.md#identifying-the-mobile-data-slot)
