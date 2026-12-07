# Galaxy S24 FE (SM-S721B) port record

The [host profile](../profiles/host-galaxy-s24-fe-s5e9945.toml) records proposed
settings for the SM-S721B. Runtime registration and the first iOS boot are pending.

## Device facts

On 2026-12-07, [the probe](../tools/probe/s25-probe.sh) produced 33 report files
over USB ADB while One UI was running. It ran as Android's shell user (UID 2000).
The phone reported a locked bootloader, green Verified Boot and enforcing SELinux.
ADB had no `su` command. The shell could read `getevent -p` but was denied access to
`/proc/bus/input/devices` and kernel logs. [F] marks facts observed in this run,
[I] proposed settings, and [U] behavior that needs a phone test.

| Area | Observation | Mark |
|---|---|---|
| Identity | SM-S721B, `r12s`, Samsung `s5e9945` SoC, `erd9945` platform. Android 17, build `S721BXXUEEZIF` | [F] |
| Kernel and ISA | Linux `6.1.162-android14-11`, 4 KiB pages, configured 39-bit VA. CPU advertises `paca` and `pacg` | [F] |
| CPU | Four frequency groups across 10 cores (4 × 1.959 GHz, 3 × 2.592 GHz, 2 × 2.9 GHz, 1 × 3.11 GHz) | [F] |
| Memory | Linux reported 7,397,720 KiB `MemTotal` | [F] |
| Display | Built-in 1080×2340 at 60 and 120 Hz in Android. `card1-DSI-1` lists both rates | [F] |
| GPU | `card0` uses Samsung `sgpu`, `card1` uses `exynos-drm`. `/dev/udmabuf` and DRM render nodes are visible. The KGSL nodes are absent | [F] |
| Input | `getevent -p` lists `sec_touchscreen`, `gpio_keys`, `s2mps27-power-keys` and `sec_vibrator_inputff` | [F] |
| Bluetooth | Vendor VINTF declares HIDL `@1.1::IBluetoothHci/default`. The OneiOS bridge needs a live test | [F] / [U] |

## Probe-to-profile decisions

| Evidence | Proposed setting | Verdict |
|---|---|---|
| Both Android and the DSI connector report a 1080×2340 mode at 120 Hz | `panel-fallback=1080x2340@120` | [I] Fallback records a real mode. OneiOS presentation is [U] |
| Exynos GPU with `sgpu` and no KGSL nodes | `gpu=2d` | [I] Start with the same 2D policy as the [S25 FE fork](forks.md#fork-census--s25-ultra-backport-pass-2026-12-07). The [A56 Xclipse path](a56-gpu.md) is a reference for later renderer testing |
| 10 cores and roughly 7.1 GiB visible to Linux | `topology=exynos-10core` and `ram=auto` | [I] Leave memory sizing to the runtime. Guest memory fit beside One UI is [U] |
| The probe ran without root | `takeover=false` | [I] Keep takeover disabled. SpringBoard, touch and return to One UI are [U] |

With a rooted SM-S721B, repeat the probe to verify privileged bridge access. Match
the runtime entry by model or codename because the S25 FE shares the `s5e9945`
SoC. Replay the S24 FE facts in the [host stand-ins](../tools/oneios-tool/tests/phone/hw-backend.sh)
before enabling it in OneOS. A hosted phone session needs to show SpringBoard on the
panel, working touch and a return to One UI in the `oneios-*` session logs.
