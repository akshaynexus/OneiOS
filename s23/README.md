# Galaxy S23 (dm1q) setup

`setup-s23.sh` prepares a rooted Galaxy S23 (SM-S911, KernelSU or Magisk) for Julfys-iOS in one command, from WSL2 or Linux with adb.

## What it does

1. Checks: device is `dm1q`, root (`su` gives uid 0), and that `udmabuf.ko` was built for the phone's exact kernel (`vermagic` vs `uname -r`).
2. Installs the module `udmabuf-s23` into `/data/adb/modules/` (`udmabuf-autoload/`): `/dev/udmabuf` is loaded at every boot. Without it the slow KGSL SVM copy path is used instead of drm2kgsl.
3. Loads the module now (no reboot needed).
4. Backs up `xnuhost.conf` (`xnuhost.conf.bak-setup-<time>`) and writes only the lines you ask for. Safe to re-run.

Thermal protection is never disabled.

## Usage

```
cd s23
./setup-s23.sh --dry-run                 # checks only
./setup-s23.sh -s SERIAL                 # module + autoload
./setup-s23.sh --fault-around            # + boot-args-add=oneios-fault-around=8
./setup-s23.sh --thermal-s24             # + thermal-cap-uclamp-max=448, thermal-cap-dwell-ms=120000
./setup-s23.sh --reserve 1280M           # + ram-session-reserve=1280M
./setup-s23.sh --uninstall               # remove module + fault-around/thermal lines
```

`-s SERIAL` is needed only when several devices are connected. Config lines apply from the next iOS session start.

## udmabuf.ko is kernel-specific

The phone's kernel has no `/dev/udmabuf`, so the module must be built for the exact kernel (`uname -r`, e.g. `5.15.197-android13-8-34343818-abS911U1UES8GZK4`). After an Android update the old module stops loading and must be rebuilt. The script refuses a module whose `vermagic` differs from the phone's kernel (`--force` overrides).

Put the module as `udmabuf-autoload/udmabuf.ko`, pass `--ko FILE`, or leave it at `/data/local/tmp/udmabuf.ko` on the phone (then the kernel match is not checked).

## Status of the optional flags (S23 SM-S911U1, 1 h session)

- Module: verified. With drm2kgsl running, artifacts are gone and scrolling is smoother.
- `--fault-around`: page faults per frame fell by about a third in scroll windows (353 -> 224 median). An FPS gain is not proven yet.
- `--thermal-s24`: S24 Ultra values taken from `docs/hardware.md`, not verified on S23. It lowers peak clocks. Treat it as an experiment.
- `--reserve`: the profile default is 1536M; 1024M gives iOS 3328 MiB but Android once killed the session (SIGKILL).

Measuring: every session starts with a post-boot load of ~220 s (host CPU 600-700%, case +6-8 C). Compare scrolling only after `thermal: 30 s: host CPU` in `xnuhost.log` drops below ~300%.
