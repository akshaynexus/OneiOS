# Hosted XNU drivers

The guest driver speaks to a [host bridge](../runtime/bridges/README.md) through a virtual
device. Android retains control of the physical hardware. For a symptom on a real phone,
start with [hardware diagnostics](../docs/hardware.md).

| Guest component | Responsibility | Host or test reference |
| --- | --- | --- |
| [Bridge](bridge/) | Channel protocol and message transport | [Host bridges](../runtime/bridges/README.md) |
| [Haptics](haptics/) | Actuator samples, vibration and button feedback | [Haptics](../docs/hardware-haptics.md) |
| [Bluetooth](bluetooth/) | Controller transport, framing and virtual devices | [Bluetooth](../docs/hardware-bluetooth.md) |
| [Brightness](brightness/README.md) | Backlight requests and ambient light reports | [Panel bridge](../runtime/bridges/brightness/README.md) |
| [Battery](battery/README.md) | Charge level and external power | [Power bridge](../runtime/bridges/battery/README.md) |
| [Camera](camera/README.md) | NV12 frames and camera control | [Camera bridge](../runtime/bridges/camera/README.md) |
| [Network](net/README.md) | Wi-Fi and AWDL | [Connectivity](../docs/hardware-wifi.md) |
| [Audio](audio/README.md) | Capture and speaker transport | [Audio](../docs/hardware-audio.md) |
| [CPU](cpu/README.md) and [GPU](gpu/README.md) | Execution and presentation | [Hardware platform](../docs/hardware-platform.md) |

For driver provenance and upstream patch names, see the [original source table](https://github.com/akshaynexus/OneiOS/blob/06aefb0ae31653b13d43756cb82443c01aa40c97/drivers/README.md).

## Build

```sh
oneios-tool kernel drivers            # out/drivers/liboneiosdrivers.a + objects.json (the sources: drivers/sources.txt)
oneios-tool kernel drivers --check    # compile only, a few seconds
```

It needs the kernel build's compile records (`kernel/build-linux.sh` leaves them under
`out/kernel/unixnu/oneios/*/oneios/tree/build/xnu/ios-obj/<CONFIG>/`) and compiles each source with the recorded
command of its universe (Mach, BSD, IOKit) plus `-Wall -Wextra -Werror`. No Apple file is read.

## Into the kernel (drivers -> release-kernel)

1. Link `out/drivers/liboneiosdrivers.a` with `CONFIG_XNU_EXTRA_LD_ARCHIVES` (`-Wl,-force_load,...`).
2. Call `oneios_drivers_start()` once from the board's late probe, after the IOKit bootstrap (where
   `native_source_storage_start()` is called): it starts the bridge transport, haptics and Bluetooth. Each part
   prints one `ONEIOS <PART>: on|off: <why>` line and does nothing when its device or its host is missing.
   Its last call is `oneios_hid_input_start()`: the touch screen, the buttons and the light sensor's HID device,
   which subclass a class of the kernel collection and live in the hosted kernel's own archive
   (`kernel/patches/oneios-hosted/hid`); `OneiOSBridge.c` has an empty weak default for a kernel without it.
   The hosted bridge clears channel 7 key requests after the host returns their TX slots and clears replies
   after dispatch, before reposting the RX slots. See [KeyMint wrapping](../docs/keystore-tee.md).
3. Symbols it needs from the rest of the board: `armcpu_spi_attach` (ArmCpu). Everything else is XNU's.
4. For the CPU: `droidvm-amp.patch` in the series and `DroidVMCpufreq.c` in the board's devices archive
   (`cpu/README.md`).
5. No KernelConfigTables entry, no patch to XNU's `conf/files`: the vibrator service is made by hand.

Boot arguments: `oneios-bridge=0`, `oneios_haptic=0`, `oneios_haptic_ui=0`, `oneios_haptic_report=0` (no `ONEIOS HAPTIC: counters:` line), `oneios-button-haptics=1` (on; default 0), `oneios-button-haptics-slots=N`, `oneios_vib_cap=0`, `oneios_bt=0`, `oneios-bt-hci=0` (bluetoothd: the tree's transport-encoding as published and no `BT_HCI_TRANSPORT`; `=TRANSPORT:DRIVER` another of bluetoothd's pairs; default `H4:POSIX` with transport-encoding 10: `docs/hardware.md` 4, "Bluetooth powers on"), `oneios_bl=0`,
`oneios_bl_conform=0`, `oneios_battery=0`; `oneios-hid=0` (the HID archive: no touch, buttons or light sensor device).

## Device tree (drivers -> booter)

- `/arm-io/bridge`: `compatible = "oneios,bridge"`, `reg` (one 4 KiB virtio-mmio window), `interrupts` (its SPI),
  `dma-coherent`. Host device: `br_bridge_create()`.
- `/arm-io/cpufreq`, cpu nodes: `cpu/README.md`. `/arm-io/net`, `/arm-io/virtio-snd`: as booter's
  `runtime/loader/src/machine.rs` already names them.
- Bluetooth node: `docs/hardware.md` section 4, "Missing".
