# Phone hardware checks

[Build guide](../building.md)

Use `oneios-tool phone hw` to collect hardware evidence. Check the exact model, chipset and session before comparing results.

## Hardware checks

**The checks (One UI running, nothing switched):** in the OneOS fork app (0.4.75 or newer), Choose a system →
iOS 27 (OneiOS) → Open → **Hardware checks**. The screen uses the tools of the staged runtime (0.1.0 or newer has
them all); with none staged it offers *Download from OneiOS's releases* first. Then:

1. Turn Bluetooth and adaptive brightness off in One UI and close the Camera app (with either setting on, that
   row is skipped and says why).
2. **Run all**: one dialog says what will happen (colour bars for 5 s, two buzzes, a tone, the screen stepping dim
   to full, the camera used briefly), then twelve checks run in order, about two minutes: CPU layout, GPU, display
   layer, haptics, haptics pattern, audio, Bluetooth, brightness, brightness steps, light sensor (cover the back,
   then point it at a light), cameras, camera. Each row ends as Pass, Fail or Skipped with the tool's line; every
   row also has its own **Run**.
3. Tap a row for the full output (and, for the camera, the picture). **Share all** sends every log as one text.
4. The two rows under "Experimental" (the camera through Samsung's HAL directly) are not part of Run all.

Every check has a time limit (10 to 45 s); a tool that has not finished is ended and the backlight, the light
sensor's enable file and the display test's layer are put back. The checks start no session and stop nothing of
One UI's. How the screen runs them and what it tests: the fork's `docs/oneios.md`, "Hardware checks".

Or by hand, from `STAGE/bin` pushed to `/data/local/tmp`, as root: `gpuctl` (or one step of it:
`gpuctl nodes|routes|probe|submit|large`, [gpu.md](../gpu.md) section 4; on the Galaxy A56 `gpuctl amdgpu`, the amdgpu
renderer's self-test, and `gpuctl addon FILE [BUILD]`, whether a gpuaddon carries the A56's Metal plug-in as xnuhost
reads it, [a56-gpu.md](../a56-gpu.md) 2), `displayctl test`,
`bridgectl host|cpu|haptic|haptic-pattern|bt|audio`, `wifictl status|scan|p2p` (read only; `p2p`: every radio's peer-to-peer paths and Google's Wonder radio for AirDrop, [hardware.md](../hardware.md) 4a; `join NAME PASSPHRASE` takes the Wi-Fi from One UI while it runs; `wonder --seconds N --freq MHZ` opens a Wonder session beside wlan0 and closes it: `oneios-tool phone wifi wonder`), `brightctl info|levels|als`, `batteryctl [watch S]`, `thermalctl [watch -i S -n N | top -i S]`
(read only; `watch` logs temperatures, clocks, battery current and the session's CPU, `top` xnuhost's busiest threads), `camctl --backend ndk list|capture`.
Each tool's README has its exact commands and what a pass looks like. **None of this has run on the phone yet.**

**Which phone xnuhost thinks it is on:** `oneios-tool phone status` prints `host: NAME (...), matched by
ro.product.model=...; defaults: ...`, `host: automatic (untested), engine=ikernel metal=required` for an
unlisted model and codename, or `host: unknown phone (...)` for incomplete facts. `bridgectl host` shows the
whole table; xnuhost's log has the line at its start. On another phone the defaults of its row in
`runtime/bridges/hw/host_device.rs` apply ([hardware.md](../hardware.md) 7h); `--host-device none` (or
`ONEIOS_HOST_DEVICE=none` for the ctl tools) runs today's defaults, `--host-device NAME` forces a row.

For a new device, start with the [device porting guide](../porting.md) and its Rust CLI hardware baseline.
The historical S25 capture below is supplemental, not the generic first step.

If the automatic profile check returns `PREFLIGHT REFUSED: ONEIOS_GPU_UNSUPPORTED`, the switch
stops before Android takeover. Keep the reason from the check and see
[automatic profile graphics](../gpu.md#automatic-profile-graphics). Rebuilding the iOS image cannot
add missing Vulkan features to the Android GPU driver.

**Galaxy S25 probe:** `tools/probe/s25-probe.sh` is a read-only script for the phone (root, One UI running): CPU,
kernel config, KGSL, panel, touch, haptics, battery, Bluetooth HAL kind, SELinux. `adb push
tools/probe/s25-probe.sh /data/local/tmp/` then `adb shell su -c 'sh /data/local/tmp/s25-probe.sh'` (`... s25-probe.sh s25-plus` on an S25+: the output names only); it prints the
path of `oneios-<s25|s25-plus>-probe-<time>.tar.gz` (a folder per run; with the runtime staged, `gpu_crash.txt` holds gpuctl's crash-buffer lines and tombstones). What each file decides: [s25.md](../s25.md).

**Read-only host check.** Run `scripts/port/verify-host.sh` as root with Android running.
Supported model, codename and SoC combinations include `SM-S928`/`e3q`/`SM8650` (S24 Ultra),
`SM-S938`/`pa3q`/`SM8750` (S25 Ultra), `SM-S931`/`pa1q`/`SM8750` (S25),
`SM-S936`/`pa2q`/`SM8750` (S25+), `SM-S948`/`m3q`/`SM8850` ([S26 Ultra](../s26.md)),
`SM-S942` or `SC-51G` with `m1q`/`SM8850` (S26), `SM-S942`/`m1s`/`s5e9965` (S26 Exynos),
`SM-A566`/`a56x`/`s5e8855` (A56), `SM-S911`/`dm1q`/`SM8550` ([S23](../s23.md))
and `Mi A3`/`laurel_sprout`/`SM6125` (Xiaomi Mi A3). Mismatches exit with code 2.
The [Galaxy S22](../s22.md) requires `SCG13/SCG13/SM8450/taro` and the
[REDMAGIC 11 Pro+](../redmagic.md) requires `NX809J/NX809J/SM8850/canoe` and
`ro.soc.manufacturer=QTI`. These checks include the board platform and ignore case.
The script prints GPU and udmabuf details. Both phones still require hardware Metal
when the KGSL chip ID is unreadable. Run `sh scripts/port/test-verify-host.sh` for the
stand-in phones used by the `port` part of `runtime/host-tests.sh`.
`adb push scripts/port/verify-host.sh /data/local/tmp/` then `adb shell su -c 'sh /data/local/tmp/verify-host.sh'`.
The Ultra's host record is `profiles/host-galaxy-s25-ultra-sm8750.toml`; its bring-up deltas (Adreno 830 fence
default, `virgl_fence_table_init`) are in [s25.md](../s25.md), "Galaxy S25 Ultra". While a session runs, the guest's
debug shell (dropbear on port 2222, `userland/helpers/build-dropbear.sh`) is reachable through
`scripts/phone/ssh-forward.sh start`, then `ssh -p 2222 root@127.0.0.1`. Native iKernel uses a direct USB
ADB forward to the phone's port 2222; hosted TAP sessions use a phone-side busybox `nc` relay to
192.168.77.2:2222. Neither path changes Wi-Fi or cellular settings. Use `SSH_TRANSPORT=direct` or
`SSH_TRANSPORT=tap` to override detection, and `scripts/phone/ssh-forward.sh stop` to remove the forward.
Dropbear requires the guest's `/private/var/root/.ssh/authorized_keys` to contain the client's public key.

**Getting the image set onto the phone:** it is about 11 GB and never published. Serve it from the PC privately
over several Cloudflare quick tunnels at once, so a download manager fetches it in parallel parts from all of them
(the server, `oneios-tool rangeserve` (`scripts/serve/rangeserve.py` until 2026-11-13), binds 127.0.0.1 and answers byte ranges; Python's `http.server` does not):

```sh
scripts/serve/serve-image.sh out/image/OneiOS_iOS27.2.1_24B156_iPhone18-2.tar.zst 4   # 4 tunnels; prints the URLs
# on the phone (Termux, pkg install aria2): aria2c -x 16 -s 16 -k 8M -o <name> <url1> <url2> <url3> <url4>
scripts/serve/serve-image.sh --stop                                                    # when done
```

URLs are also in `logs/serve-urls.txt`; each tunnel's log is `logs/serve-tN.log`. Check the download against the
`.sha256` (same URL plus `.sha256`), then in the app: iOS 27 (OneiOS) → I have the file → the download.
