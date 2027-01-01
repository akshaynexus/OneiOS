# Hosted GPU tests and guest kernel

[Graphics and display](gpu.md) · [Device coverage](../README.md#devices)

The host tests exercise the transport. The device checks exercise the driver on a specific phone. Keep the initial bring-up gaps below separate from [current device status](../README.md#devices).

Dated commands and results apply to the stated build. For an existing phone use the [current workflow](../CLAUDE.md#existing-phone-installations).

## 3. Tests on the PC

`cd runtime && cargo test -p xnuhost -p drm2kgsl-sys` (also part of `runtime/host-tests.sh` and `runtime/build.sh
--test`). These are the C tests of `runtime/xnuhost/tests/` ported case for case on 2026-11-23 (commit `c61e7a5`: 34
tests pass with drm2kgsl and in the 2D-only build); the numbers of checks below are the C tests' unless said:

- `three_d` in `src/virtio_gpu/tests.rs` (`test_virtio_gpu3d` of `tests/test_xnuhost.c` in the C), the device against a
  recording renderer: capsets, contexts, the three kinds of blob with good and bad segments, `MAP_BLOB`'s pool answer,
  `SUBMIT_3D` bytes reaching the renderer whole, fences held and retired in order per ring, a context destroyed with a
  command held, a blob as the scanout, the 2D commands beside them (`two_d`), a device reset, the two lanes. Then a
  generated stream: 4000 commands of every type and of none, with random lengths, ids, flags and segments; each gets
  exactly one answer or error (the C ran it under ASan and UBSan). `XNUHOST_TEST_SEED=N` changes the stream (144 seeds
  were run with the C).
- `blob_entries_of_the_guest_driver`, same file: `CREATE_BLOB`s of 20480, 18316 and 65532 entries (the guest's
  `MaxBlobEntries`) are made, 65533 is refused with its line (section 2.4b).
- `gpu3d::udmabuf` against the real `/dev/udmabuf` of the PC: three segments of a sealed memfd read back in order
  through the dma-buf, a write seen in the memfd, an unsealed memfd refused.
- The split, same file, real udmabufs read back page by page: with the limits set to 8 pages and 3 runs
  (`gpu3d::udmabuf_set_limits`), 20 pages in one run become 8 + 8 + 4, seven separate pages 3 + 3 + 1, two joined
  segments and a third are cut where the first udmabuf is full, exactly the limit is one udmabuf and one page more
  is not; with the limits as on the phone, 72 MiB in one run become 64 + 8 MiB (the second begins where the
  first ends), 1100 separate pages 1024 + 76, and 20480 separate pages (an 80 MiB blob, section 2.4b) 20 udmabufs of
  1024 pages. The PC's own limit is 2147483647 MiB, and setting it to 64 needs root,
  so the kernel *refusing* a 65 MiB udmabuf was not seen here; the phone's `gpuctl nodes` printed 64. The ENOMEM
  halving against a stand-in `UDMABUF_CREATE_LIST` (section 2). Without `/dev/udmabuf` these say so and are skipped.
- `src/gpu3d_kgsl/tests.rs` (`tests/test_drm2kgsl.c` in the C; built when `external/virglrenderer` is there, else each
  scenario prints `skipped (no drm2kgsl in this build)`): the renderer with the patched drm2kgsl on the PC against a
  stand-in for KGSL's memory ioctls (`src/gpu3d_kgsl/tests/kgsl.rs`, reached through `drm2kgsl-sys`'s open/ioctl hooks,
  `glue/oneios_sys.c`; the C wrapped them at link time), the udmabufs real; each scenario runs in a child process of the
  test binary, as the C's did. The stand-in gives GPU addresses as Samsung's driver does (section 4.1): one range of
  256 GiB, a VBO as large as the range allowed, every object an address of its own. `whole_range`: with the room
  check off the VBO is 256 GiB and the first import fails with drm2kgsl's `GPUOBJ_IMPORT failed` ENOMEM, the phone's
  result; `with_room`: the VBO is 192 GiB, a 16 KiB buffer is one import and one range, 72 MiB two imports bound in a
  row by one call (64 + 8 MiB at the right offsets), 1100 pages two (1024 + 76), a blob shorter than its segments
  is bound only to its size, one longer is refused with nothing left imported, a second context imports both chunks
  and binds them at its own address on `GEM_SET_IOVA`, and at the end every chunk is unbound and freed (only the
  VBO is left). `a830` is the base S25's Adreno 830 (chip 0x44050000, gpu_id 6850, 12 MiB gmem, 192 GiB of
  VA): the 256 GiB rung then leaves no import room and the renderer takes the 128 GiB one, and a GEM_SUBMIT on a queue
  shows the default is the WAITTIMESTAMP_CTXTID path (no TIMESTAMP_EVENT) while `NCTX_NO_WAITTS` asks for
  TIMESTAMP_EVENT(FENCE) (patch 0007's A/B switch). Also `coherence` (patch 0007's read-back, section 2.4), `classes`
  and `shown_surfaces` (section 2.2b), and `zero_ids` (patch 0009, section 2.4a: every device entry point and msm
  request with resource, context, blob or queue id 0 is refused, and the context still makes a buffer and submits), and
  `refused_blob_then_context_end` (patch 0010, section 2.4b: a BO whose blob the device refused, then its context's
  end, and new contexts' first submits). The C had 36 checks in the memory scenarios (3 + 23 + 10). It models KGSL from
  its source; it is not KGSL. `layout_matches_msm_kgsl_h` checks the stand-in's mirror of `msm_kgsl.h` against the header
  (`glue/oneios_kgsl_layout.c`).
- `leaks` in the same file (`tests/test_gpu_leaks.c` in the C, which ran under LeakSanitizer): the same renderer and
  stand-in through 30 cycles each of 72 MiB, 16 KiB and 1100-page context blobs (create, upload, attach to a second
  context, its own GPU address there, detach, unref), display blobs in two contexts, contexts destroyed with their own,
  others' and display resources attached, blobs whose `get_blob` fails, and a reset; open fds and live KGSL objects
  must come back each time, and in place of LeakSanitizer a second round of the cycles must leave the heap where the
  first did (2026-11-23: +128 bytes). The C test found two leaks (fixed by
  `drm2kgsl/patches/0003-free-objects-of-a-failed-get-blob.patch`): a `get_blob` that failed after taking its object
  out of the blob table left the object, its KGSL objects and its udmabufs reachable from nowhere (+2 fds and 2 KGSL
  objects for a chunked blob, +1 and 1 single; a guest reaches it with a GEM_NEW at a GPU address outside its range or a
  size unlike the blob's), and a context destroyed with a dma-buf still parked for a `get_blob` kept that fd (956 checks
  in the C). `CYCLES=N` for more. Not covered off the phone: KGSL itself, submits and fences, the guest's driver and Metal.
- `src/gpu3d_kgsl/policy/tests.rs` (`tests/test_gpu_policy.c` in the C): the policy of section 2.2b alone, no KGSL and
  no udmabuf, so it runs on every host; it prints the before/after table of section 2.2b. `the_renderers_header_agrees`
  checks `drm2kgsl/oneios_gpu_policy.h`'s two functions against the Rust policy.
- The loader's `drm-host-pool` property (`runtime/loader/tests/loader.rs`).
- `runtime/xnuhost/check-arm64.sh check`: the static Android xnuhost with the 3D code linked still boots the test kernel
  under `qemu-aarch64` (2D: no KGSL there).

Not tested on the PC: anything the GPU does (submits, fences), and KGSL itself. That is `gpuctl`.

## 4. `gpuctl`: the check on the phone

Built by `runtime/build.sh STAGE` as `STAGE/bin/gpuctl` (static; the bin `gpuctl` of the crate `xnuhost`,
`runtime/xnuhost/tools/gpuctl.rs`, the port of `tools/gpuctl.c` with the same steps, lines and verdicts; the Rust one
has not run on the phone yet). As root on the S24 Ultra:

```sh
adb push STAGE/bin/gpuctl /data/local/tmp/gpuctl
adb shell su -c 'chmod 755 /data/local/tmp/gpuctl; /data/local/tmp/gpuctl'        # nodes, routes, probe, submit, large
adb shell su -c '/data/local/tmp/gpuctl routes'                                   # one step alone: nodes|routes|probe|submit|large
adb shell su -c '/data/local/tmp/gpuctl submit -v'                                # with drm2kgsl's own log lines
```

The fork's Hardware checks screen runs it with no argument. On the Galaxy A56 (no KGSL) `gpuctl amdgpu [NODE] [-v]`
runs the amdgpu renderer's self-test instead (not part of the run of all): the steps and lines of
[a56-gpu.md](a56-gpu.md) section 2, last line `ok` or `FAILED at: ...`. The steps:

- `gpuctl nodes` opens the three device nodes, prints udmabuf's limits and the limits xnuhost splits by.
- `gpuctl routes` asks KGSL directly, by raw ioctls and without drm2kgsl, in processes of its own. First each way
  memory could reach the GPU, 1 MiB each, one line each with `PASS` or `FAIL <step>: <error> (<errno>)` per step:
  a **udmabuf** of memfd pages imported (`GPUOBJ_IMPORT`; what xnuhost does), a **`/dev/dma_heap/system`** buffer
  imported, a **`/dev/dma_heap/qcom,system`** buffer imported, KGSL's own **`GPUOBJ_ALLOC`** mapped; for each also
  the bind into a 4 GiB VBO and a CPU mapping written and read. Then the **address room**: a 64 KiB udmabuf imported
  beside a VBO of each size drm2kgsl tries, largest first, until one passes
  (`VBO of 256 GiB at 0x4000000000: granted; a udmabuf import beside it FAIL: Out of memory (12)`, then
  `VBO of 192 GiB ...: PASS`). Its summary line names the size that fills the range and the one that leaves room.
  Between the two, for a kernel with neither VBO nor udmabuf (Linux 4.14 KGSL, the Xiaomi Mi A3), one `SVM import at
  0xADDR` line per candidate address: memfd pages mapped there in two out-of-order halves through a second open of the
  memfd (closed at once, so KGSL finds no descriptor of them), imported by address (`KGSL_USER_MEM_TYPE_ADDR`) with
  `USE_CPU_MAP` (+ `IOCOHERENT`), then without; `PASS GPU address = CPU address` would be a route that needs no
  udmabuf. On the Mi A3 (2026-11-30, LineageOS 24, 4.14.357) all eight addresses answer `EINVAL` for every flag set
  ([laurel-sprout.md](laurel-sprout.md) 7): KGSL there cannot take guest RAM (a memfd), so 3D needs a kernel with
  `CONFIG_UDMABUF` or KGSL's VBO. (The probe's first version opened that second view but mapped the memfd itself;
  fixed the same day, same result.)
  Alone, its last line is `ok` or `FAILED at: routes: ...` (the udmabuf route or the room failed); in a whole run it
  only reports (`routes: FAIL: ...`) and the run goes on.
- `gpuctl probe` opens KGSL through drm2kgsl and prints the capset a guest would get (expect chip `0x43051400`, the
  Adreno 750, and on this phone `GPU addresses 0x4000000000 + 192 GiB`, not 256).
- `gpuctl submit` does what one guest context does: the context, its response buffer from the pool, `GET_PARAM`
  answered there, a submit queue, 16 KiB of its own "guest" memory imported through udmabuf and bound at a GPU
  address, one command buffer of 32 `CP_NOP`s run by the GPU, and its fence retired without a new GPU fault.
- `gpuctl large` does the same with buffers one udmabuf cannot hold, split as xnuhost splits them: **96 MiB** in one
  run of pages (two udmabufs of 64 and 32 MiB) with commands run from its first 256 bytes and from its last 64 KiB,
  and **1100 separate pages** (4.4 MiB, two udmabufs of 1024 and 76 runs) with commands run from its last page. A
  chunk bound at the wrong place leaves the GPU reading KGSL's zero page there: a fault, and the step fails. Each
  line prints the size, the count of udmabufs and the GPU address. It pins about 100 MiB while it runs.

The last line is `ok` or `FAILED at: <step>: <reason>`. It leaves nothing behind: the KGSL objects and the memory go
with the process.

What a failure means:

| Step | Likely cause |
|---|---|
| a node does not open | SELinux domain or permissions of the shell; run it from the session's domain |
| `udmabuf over the RAM memfd` | the kernel's udmabuf refuses the memfd (seal) or `list_limit`/`size_limit_mb` |
| `KGSL refused the probe` | no `KGSL_MEMFLAGS_VBO` on this kernel: drm2kgsl cannot place buffers at guest addresses |
| `the buffer's pages`, "Out of memory" | KGSL has no GPU address left for the object: the VBO fills its range (section 4.1). `routes`' address-room lines say which size does |
| `the buffer's pages`, another error | the udmabuf itself (`gpu: udmabuf over ...` in the lines above: seal, limits), or the bind into the VBO; `routes` shows the same steps without drm2kgsl |
| `routes`: udmabuf `FAIL GPUOBJ_IMPORT` with a small VBO, a heap `PASS` | this KGSL does not take udmabufs: the guest-pages design does not work here, see section 4.2 for the other route |
| `large` fails where `submit` passes | the split: a later udmabuf not imported, or bound at the wrong offset (`-v` shows drm2kgsl's lines) |
| `the fence retiring` | the command did not run, or this KGSL lacks the timestamp wait drm2kgsl uses |

### 4.1 The first run on the phone, and its cause

2026-11-11, SM-S928B, kernel `6.1.162-android14-11`, runtime 0.1.3, as root (KernelSU) from the fork's app:

```
/dev/kgsl-3d0 opens, /dev/udmabuf opens, /dev/dma_heap/system opens
/sys/module/udmabuf/parameters/list_limit    1024
/sys/module/udmabuf/parameters/size_limit_mb 64
gpu: drm2kgsl on /dev/kgsl-3d0: chip 0x43051400 (gpu id 6770), GPU addresses 0x4000000000 + 256 GiB, 1 priorities; pool 8 MiB
context 1: response buffer at pool offset 0x200000 (cache mode 1), responses from byte 16
GET_PARAM: gpu id 6770, chip 0x43051400, this context's GPU addresses 0x4000000000 + 8 GiB
  ERROR drm2kgsl: kgsl_import_dmabuf:818: GPUOBJ_IMPORT failed: Out of memory
FAILED at: the buffer's pages (udmabuf -> KGSL import -> bind): Out of memory
```

`dmesg` for the whole import: one line, `kgsl kgsl-3d0: Skipped access check`.

**The cause** [I, from the source below and these lines; `gpuctl routes` confirms or refutes it on the phone]: the
VBO drm2kgsl reserved took every GPU address KGSL has for the process, and the import had none left. In Samsung's
`graphics-kernel` ([android_kernel_samsung_sm8650-modules@3e11ddc](https://github.com/samsung-sm8650/android_kernel_samsung_sm8650-modules/tree/3e11ddcb2b63ce5af65e229e4f340ba6221bddee/qcom/opensource/graphics-kernel),
the same in `487d9a6`; Qualcomm's `gfx-kernel.lnx.15.0`/`16.0` agree):

- `kgsl_iommu.h`: a 64-bit process's objects get addresses from `KGSL_IOMMU_VA_BASE64 0x4000000000` to
  `KGSL_IOMMU_VA_END64 0x8000000000`: 256 GiB. A VBO may be as large as that range (`gpumem_max_va_size`), which is
  why 1 TiB was refused and 256 GiB granted, at `0x4000000000`: the whole range.
- `kgsl_ioctl_gpuobj_import` -> `kgsl_setup_dma_buf`: attach, map (udmabuf's `dma_map_sgtable`), then
  `verify_secure_access`, which prints `Skipped access check` for a buffer that is not from Qualcomm's mem-buf
  exporter **and returns 0**. So the udmabuf was attached and mapped; that line is not a refusal.
- then `kgsl_mem_entry_attach_and_map` -> `kgsl_mem_entry_attach_to_process` -> `kgsl_mmu_get_gpuaddr`: every object
  gets a GPU address of its own in that same range, whether it will be bound into a VBO or not.
  `_get_unmapped_area` finds no gap and returns `-ENOMEM`; nothing is logged.

A dma-heap buffer or a `GPUOBJ_ALLOC` takes the same path to the same ENOMEM, so the exporter was not the problem
and another exporter would not have helped. Why Droid-VM's phones do not hit this is not known (a guard page on
their kernels would make the 256 GiB rung fail and leave 192; a guess). The other places that can return ENOMEM
silently on this path are the SMMU mapping of the object at its own address (`_kgsl_iommu_map`: nothing mapped, or
no guard page); `routes` tells them apart: an import with only a 4 GiB VBO passes if the cause is the address range.

**The fix**: drm2kgsl takes a VBO size only if 32 GiB of addresses remain beside it (section 2.1), which on this
phone gives a 192 GiB VBO (32 contexts of 6 GiB) and 64 GiB for the objects' own addresses. Each imported object
uses its size there (aligned to 1 MiB from 1 MiB up), so 64 GiB is far more than a guest's RAM.

### 4.2 The routes considered

| Route | Verdict |
|---|---|
| **Guest pages through udmabuf, chunked** (chosen) | What the guest driver, Turnip and drm2kgsl already do (`MSM_BO_GUEST_ALLOC`); no copy; no kernel setting changed. Needs the VBO fix above and the split for udmabuf's limits. Unproven until `gpuctl` passes on the phone |
| **Host-allocated memory** (KGSL `GPUOBJ_ALLOC`, or a `/dev/dma_heap/system` / `qcom,system` buffer imported), mapped into the guest as a host blob (`BLOB_MEM_HOST3D`, `MAP_BLOB`) | Not built. It would not have avoided the failure (same address allocation). drm2kgsl at this pin has no host allocator for buffer objects (`GEM_NEW` without `MSM_BO_GUEST_ALLOC` is refused with ENOTSUP; `kgsl_alloc_thp_bo` and `kgsl_alloc_arena_bo` are left in the file uncalled), the guest's Turnip and `DroidVMVirtioGpu3D.cpp` allocate from guest RAM, and under xnuhost a host buffer would have to be placed in the guest's physical window, which is the RAM memfd (today only the 8 MiB pool is). It is the route to build **if `gpuctl routes` shows the udmabuf import failing with a small VBO while a heap or `GPUOBJ_ALLOC` passes**: `routes` tests all three so that run decides |
| **Raising `size_limit_mb` and `list_limit` as root** | Possible, not used. Both are `module_param(..., 0644)` in `drivers/dma-buf/udmabuf.c` ([Samsung's kernel@809f7ed](https://github.com/samsung-sm8650/android_kernel_samsung_sm8650/blob/809f7edaad95be2f60ce09f577fe5104d8940214/drivers/dma-buf/udmabuf.c)), so root can write `/sys/module/udmabuf/parameters/*` on a built-in udmabuf (not tried on the phone; SELinux may still refuse the write). It is a system-wide setting that lets every process with `/dev/udmabuf` (crw-rw-rw- here) pin more unevictable shmem per buffer; xnuhost can be killed, so the restore would have to be the fork's stop path on every exit; and `list_limit` would have to be 65536 for a 256 MiB blob of single pages. The split needs none of that |
| One udmabuf of all guest RAM, bound by offset | Refused by the kernel (several GiB against 64 MiB); it would also pin all of guest RAM |

## 5. Guest kernel (`kernel/patches/oneios-hosted`)

Delivered in the hosted kernel, not as a kext:

- `0005-gpu-3d.patch`: under `#if XNU_HOSTED`, `oneios_board_late_start` calls `oneios_gpu3d_start` (weak default).
- `oneios-tool kernel gen gpu`: a board archive of the hosted build only (`kernel/build-hosted.sh` adds it to the board's
  archives of the build's device repository and `liboneiosgpu.a` to the force-loaded archives; was `gpu/build-oneios-gpu.py`). It compiles `gpu/OneiOSGpu.cpp`
  and, unchanged from `external/UniXNU-droidvm/package/`, `DroidVMVirtioGpu.cpp` (the transport) and
  `DroidVMVirtioGpu3D.cpp` (contexts, blobs over guest pages, fenced submissions, `droidvm_virtgpu_call`).
- The transport is compiled with `DROIDVM_VIRTIO_GPU_DYNAMIC=1`: its queues and command buffers (about 9 MB) are one
  wired allocation at start, not kernel bss. With them in bss the kernel's `__DATA` was 10.4 MB and did not fit the
  collection's stock layout (fable-prelink); it is 1.6 MB now.
- Boot arguments: `vgpu-3d=0` leaves the 3D half off; `vgpu-selftest=1` runs one context through the host at boot
  and logs the stage it reached (`oneios-gpu: selftest stage 8 ...` is the whole way: capset, context, response
  buffer mapped from the pool, `GET_PARAM(GPU_ID)` answered).

Checked: `HOSTED_OUT=gpu kernel/build-hosted.sh` from scratch builds and seals the kernel with the archive
(`_oneios_gpu3d_start`, `_droidvm_virtgpu_call`, `DroidVMVirtioGpu::start` defined in `xnu.macho`).

### 5.1 Metal's kernel side: NativeAdreno (native-adreno, 2026-11-11)

In the same archive (`liboneiosgpu.a`; `ONEIOS_GPU_ADRENO=0` in the build's environment leaves it out and only
compiles it; `build/oneios-gpu/adreno/status.json` says which). No kernel patch links it: `oneios_gpu3d_start` calls
`oneios_adreno_start`. `0024-gpu-pool.patch` is the one kernel change (below).

| Object | From | What |
|---|---|---|
| `NativeAdrenoPublish`, `NativeAdrenoUserClient`, `NativeAdrenoSubmit`, `NativeAdrenoMemory`, `NativeAdrenoCpu`, `AdrenoPM4.kit` | `external/NativeAdreno`, `external/AdrenoPM4`, built by Droid-VM's `build-droidvm-gpu.py` run up to its accelerator step (its edits to Publish and Memory included) | `AGXDeviceUserClient` (the user client), the published `NativeAdrenoGpu` service, execbuf and memory |
| `DroidVMGpu` | `external/UniXNU-droidvm/package/DroidVMGpu.cpp`, from a staged copy with four changes (`staged/gpu.rs` of `oneios-tool kernel gen gpu`) | NativeAdreno's hardware classes never attached; the publish; the accelerator's registration |
| `NativeAdrenoAccelerator.late` | `external/NativeAdreno/NativeAdrenoAccelerator.cpp` with `external/NativeMetal/OriginalAcceleratorABI.h`, staged since a56-gpu (2026-11-24, `staged/gpu.rs` `ACCELERATOR`: the A56 accelerator's open types and CPU-composition filter, hooks that answer false for the Adreno one) | `AGXAccelerator`, a subclass of the collection's `IOAcceleratorES`; its static initializer is out of `__mod_init_func` and runs after IOGPUFamily has loaded |
| `IOAcceleratorES-bindings`, `IOAcceleratorES-originals` | generated from `gpu/IOAcceleratorES-24A446-v54.json` | the parent's constructor and base destructor as stubs `bti c; b <name>.original`, its metaclass as an absolute symbol |
| `OneiOSAdreno` | `gpu/OneiOSAdreno.cpp`, `gpu/OneiOSGpuChoice.h` | the start (since a56-gpu, 2026-11-24: which accelerator, from the DRM capset's context type and `oneios-gpu-amd`: [a56-gpu.md](a56-gpu.md) 5), the bound-parent check, the superclass slide, the self-test, weak stand-ins for sheng's display hand-off and log export |

**The binding.** Apple's `AGXG18P` is not in the collection, so the names `AGXAccelerator` and `AGXDeviceUserClient`
are free. The parent is `IOAcceleratorES` of `com.apple.iokit.IOGPUFamily` (a root of `kernel.kc`), read from the
iPhone18,2 kernelcache by `oneios-tool prelink classes`: metaclass `0xfffffe000b976c78`, 136 bytes, 168 slots of which
only 0, 1 and 7 are its own (so a plain `IOService`, as `OriginalAcceleratorABI.h` declares and as on the iPad);
the protected constructor at `0xfffffe000a04bc50` and the base destructor at `0xfffffe000a04bcc0` (0x78 and 8
before the complete destructor; read from the code: the constructor calls IOService's with the caller's metaclass
and stores the vtable, the destructor is `bti c; b IOService::~IOService`). The build refuses a class of another
shape. XnuPrelink retargets the two stubs (`kernel.kc.prelink.json`, `native_original_branches`, owner
`com.apple.iokit.IOGPUFamily`). The metaclass symbol's value is the link address, so under xnuhost's slide
`OneiOSAdreno.cpp` checks that the live `IOAcceleratorES` is the bound one and gives `AGXAccelerator`'s metaclass the
slid superclass before `OSMetaClass::postModLoad` (as `aes/` and `display/` do). The three XNU hooks Droid-VM's
board needs are already in this kernel's board series: `OSMetaClassAdoptSuperclass` (the accelerator's chain becomes
`AGXAccelerator -> IOGPU -> IOAcceleratorES`, the user client's `AGXDeviceUserClient -> IOGPUDeviceUserClient`, so the
sandbox profiles match them as Apple's), the sandbox grant (`NativeSandboxGrantProcess`), `native_pmap_user_mappings`.

**The start.** `oneios_board_late_start` (bsd_init) -> `oneios_gpu3d_start` -> `oneios_adreno_start` ->
`sheng_gpu_power_probe` (DroidVMGpu.cpp), which publishes NativeAdreno, loads IOGPUFamily and registers
`AGXAccelerator` on the platform expert with `MetalPluginName = NativeAdrenoMetal`,
`MetalPluginClassName = NativeAdrenoMetalDevice`, `IOGLESBundleName = AppleMetalGLRenderer` and
`NativeSandboxGrantProcess`. It runs on bsd_init's thread, not on a thread of its own as in Droid-VM: registering a
class holds OSMetaClass's lock until `postModLoad`, which takes the kext lock, and a kext load on another thread
holds the kext lock and waits for the class lock. With the display archive loading IOMobileGraphicsFamily right
after this start, the first boot of the two together hung at accelerator stage 2. (Every archive that registers a
class this way, `aes/`, `keystore/`, `display/` and this one, has that window against a kext load on some other
thread; none was seen.) Boot arguments:

| Argument | |
|---|---|
| `oneios-gpu-metal=0` / `=1` | never / always publish (the Adreno accelerator). Not given: published when the host's virtio GPU offers 3D (`oneios_gpu3d_state` 3), so not on the PC. Since a56-gpu (2026-11-24) the start reads the DRM capset's context type: one that is read and is not MSM (the A56's AMDGPU) never gets this accelerator, whatever this argument says (`oneios-adreno: no Metal accelerator: the host's DRM context type is 2 (AMDGPU), not MSM; ...`), nor does a boot with `oneios-gpu-amd=1`; on an MSM capset the rule is unchanged. Droid-VM's `droidvm-gpu-metal` is read when this one is absent. iOS 16.5 (20F66) sessions pass `=0` (docs/a56.md): that build's stock Metal opens the accelerator as an IOGPU device client (type 1), which NativeAdreno refuses (`0xe00002c7`), and backboardd had a Metal device that could not draw. Without the accelerator the panel is still black for another reason: iOS 27's IOMobileGraphicsFamily refuses 20F66's swap record (kernel 0072). **2D sessions (2026-11-30):** the default boot arguments carry `droidvm-gpu-metal=1` (publish whatever the host offers), so a session that opened no renderer (`gpu=2d`, or `gpu=auto` falling back: no udmabuf on a 4.14 kernel, KGSL refused) gave every Metal client a device that refused its opens; xnuhost now adds `oneios-gpu-metal=0` then (`config::two_d_metal_off`, line `gpu: 2D: oneios-gpu-metal=0: no Metal accelerator; CoreAnimation composites on the CPU`) unless the boot arguments name `oneios-gpu-metal` already. A 3D session (the S24 Ultra's default) never reaches it. Phone-booted on the Xiaomi Mi A3 ([laurel-sprout.md](laurel-sprout.md) 7) |
| `droidvm-gpu-clients=a,b,...` or `*` | the processes besides `backboardd` that get a Metal device: the grant of the user client (DroidVMGpu.cpp `grantedProcesses`) and, since `0039`, the plug-in's `NativeAdrenoMetal.clients`, which the kernel writes beside the bundle at every boot from the same list (`oneios_gpu_client_list` in `gpu/OneiOSAdreno.cpp`). Forms: a name, `X*`, `*X*`, `@apps`, `*`. Not given: `*`, every process (since 2026-11-12, the owner's decision; before: `WidgetRenderer_Default,*Poster*,iconservicesagent,SBRendererService`, and SpringBoard, the apps, the keyboard and WebKit drew on the CPU). The default is in the kernel, not in xnuhost's boot arguments: the image's `overlay/userland/xnuhost.conf` carries its own `boot-args`, which replace xnuhost's default, so only a kernel default reaches every image without a new image or seed; empty: `backboardd` alone |
| `oneios-gpu-plugin-clients=...` | a test: the plug-in's list alone (the processes it names ask for a device; the grant decides for the names it holds, the sandbox for the rest). Not given: the list above |
| `vgpu-3d=1` | what `GETPARAM(DEFAULT_3D)` answers the plug-in (DroidVMVirtioGpu3D.cpp reads it with default 0; `vgpu-3d=0` also turns the driver off) |
| `oneios-gpu-read-wait=1` | a test switch (widgets, 2026-11-13; off by default): the render server's command buffers wait, as they name the IOSurfaces they sample, for other processes' GPU work begun before them that writes those surfaces (the driver's own `awaitWriters`, at most 100 ms: what a newer plug-in asks for and this pin does not). One line at the render server's first surface ticket: `oneios-gpu-read-wait: on ...` or `off`; its waits are `oneios-gpu-sync`'s "reads that waited for writers" |
| `oneios-adreno-selftest=1` | after the publish: IOKit's match of `IOAcceleratorES`, an in-kernel open with type `0x4149`, `GETPARAM(ABI_VERSION)` through the tunnel; two `oneios-adreno: selftest:` lines |
| `oneios-gpu-amd=1` | (a56-gpu, 2026-11-24; xnuhost adds it when, and only when, it picks its amdgpu renderer) with 3D and an AMDGPU DRM capset: the Galaxy A56's accelerator instead of the Adreno one: the same `AGXAccelerator` with `MetalPluginName` `OneiOSRadeonMetal`, `MetalPluginClassName` `OneiOSRadeonMetalDevice`, `OneiOSDrmContext` `amdgpu`, serving open type `0x4149` (and the plug-in's markers) alone; published whatever `oneios-gpu-metal` says (20F66's `=0` is against the Adreno accelerator only). With anything else (no 3D, an MSM capset): nothing, never the Adreno accelerator. Not given or `=0`: the rule above. [a56-gpu.md](a56-gpu.md) 5, `gpu/OneiOSGpuChoice.h` |
| `oneios-gpu-amd-cpu=a,b,...` | the processes that keep CPU composition on the A56's accelerator: its five discovery keys (`MetalPluginName`, `MetalPluginClassName`, `IOGLESBundleName`, `IOGLESMetalBundleName`, `IOGLESDefaultUseMetal`) read as absent there, as Jesvi-iOS's kernel does for its "incompatible core renderers". Not given: `backboardd,SpringBoard,mediaserverd,PosterBoard,CollectionsPoster,WeatherPoster,SBRendererService,MobileSlideShow`; empty: none (the test of backboardd on that Metal); `X*` a prefix, `*` every process. One `oneios-gpu-amd: NAME[PID] kept off the Metal plug-in: KEY hidden (oneios-gpu-amd-cpu); ...` line for each of the first 32 processes. With `oneios-gpu-amd-gl=1` they see `IOGLESBundleName` (only the four Metal keys hidden). No effect on the Adreno accelerator |
| `oneios-gpu-amd-gl=1` | (the A56 GPU port's GL stage, 2026-11-25; [a56-gpu.md](a56-gpu.md) 4a) on the A56's accelerator: `IOGLESBundleName` `OneiOSRadeonGL` (the A56's OpenGL ES, `userland/metal-amd/gl`) for every process instead of `AppleMetalGLRenderer`, and the `oneios-gpu-amd-cpu` processes see it, so backboardd's CoreAnimation composites on OpenGL ES (no Metal device: its GL renderer). xnuhost adds it with `oneios-gpu-amd=1` when the gpuaddon carries `OneiOSRadeonGL.bundle`; `=0` or not given: as before. Rule: `gpu/OneiOSGpuChoice.h` `oneios_gpu_gles_bundle_for`, `oneios_gpu_cpu_hides` (`test_choice.c`). No effect on the Adreno accelerator |

**How iOS finds the plug-in (`0031-gpu-addon-mount.patch`).** Metal loads
`/System/Library/Extensions/<MetalPluginName>.bundle`. That folder is on the sealed system volume, so UniXNU's
`native_gpu_addon_prepare` shows a Data folder over it as a read-only bindfs union, after the Data seed is unpacked and
before launchd. Before 0031 that never happened here: the mount wanted `sheng-gpu-addon=1`, which no session passes, and
looked in `/private/var/ngpu/addons`, while the image hook places the bundle in `/private/var/oneios/addons/Extensions`.
Nothing logged it, so `backboardd` simply had no Metal device and CoreAnimation composited on the CPU (phone, 2026-11-11:
no `AGX*` user-client call from backboardd). Now:

- The mount is on by default in the hosted kernel; `sheng-gpu-addon=0` turns it off.
- The source is the Data seed's folder, or `/private/var/ngpu/addons` if a GPU addon was handed to this boot:
  `kernel.kc.gpuaddon` beside the kernel (`userland/metal/build.sh addon` makes it as
  `out/userland/NativeAdrenoMetal.gpuaddon` with its `.cdhashes` list, xnuhost passes it on — or falls back to
  the runtime's `kernel/<build>/gpuaddon`, else `kernel/gpuaddon`, with its `.cdhashes`, when the image set has none
  and every plug-in in it names the set's build in its `oneios-target` (`runtime/xnuhost/src/addon.rs`) — and
  `native_ram_block_gpu_addon` in `gpu/OneiOSAdreno.cpp` finds it). The kernel writes its files into Data first, so a
  rebuilt plug-in needs no new seed. Its CDHashes must still be in the image's `overlay/userland/owner-trust.json` (or
  folded in from `<runtime>/kernel/gpuaddon.cdhashes` on the runtime fallback).
- The grant was not the gate for `backboardd`: `grantedProcesses` always names it. The other Metal clients are granted by default too (table below). Naming them was not enough: with both class chains adopted the sandbox decides the open, and the iPhone's profiles refused `iconservicesagent` every open (`0xe00002e2`, the home screen without icons). `0033-gpu-grant-decides.patch`: the grant decides for the processes it names; the rest are the sandbox's, as before.

Log lines (always on):

```
oneios-gpu-addon: boot addon: -1 files (-1 none), 0 written, 0 unchanged, 0 failed, last error 0
oneios-gpu-addon: /private/var/oneios/addons/Extensions over /System/Library/Extensions: stage 5, status 0 (...)
oneios-gpu-plugin: backboardd[53] code signature of NativeAdrenoMetal: error 0
oneios-gpu-plugin: backboardd[53] library validation of NativeAdrenoMetal: error 0
oneios-gpu-open: backboardd[53] AGXAccelerator type 0x4149 -> 0x0, AGXDeviceUserClient
```

Since `0039` (gpu, 2026-11-12; built, not yet run), three more:

```
oneios-gpu-list: /private/var/oneios/addons/Extensions/NativeAdrenoMetal.clients "WidgetRenderer_Default,...": written (0)
oneios-gpu-text: iconservicesagent[95] no-device device: Vulkan(VkResultCode(-3))
oneios-gpu-askers: backboardd 3, SpringBoard 2, iconservicesagent 1, ...
```

`oneios-gpu-list` is the plug-in's list as the kernel wrote it for this boot (`unchanged (-1)` when the file already
held it). `oneios-gpu-text` is one text row a process's plug-in streamed (its reason for having no device, the render
server's phase lines), whole; before 0039 each character was an `oneios-gpu-open` line of type `0x414770cc`.
`oneios-gpu-askers` (with the GPU report, when it changes) names the processes that read the accelerator's
`MetalPluginName`, the first twelve, with counts: who asked for a Metal device. A process that asked and has no line in
`oneios-gpu-clients` got no device (the list did not name it, the open was refused, or the device failed: its
`oneios-gpu-text` line says which).

**The boot addon carries more than the Metal plug-in (hosted 0090, 2026-11-23).** `oneios-tool ios addon OUT --metal
out/userland/NativeAdrenoMetal.bundle --camera out/userland/camera` writes one sidecar with both (`addons/...` and
`camera/MediaCapture/H9ISP.mediacapture`) and `OUT.cdhashes`; `oneios-tool phone addon OUT` stages it as
`image/kernel.kc.gpuaddon` with the phone's `owner-trust.json` plus those CDHashes. 0031 now takes
`/private/var/ngpu/addons` only when the addon has files under `addons/` (before 0090: any addon), so a camera-only addon
leaves the seed's Metal plug-in in place; `oneios-camera-addon: boot addon: N files (-1 none), C of the capture plug-in
(camera/), M of the Metal plug-in (addons/)` says what this boot's addon held. `phone addon --remove` takes it away.

**An image made on the phone gets the Metal plug-in from the runtime (2026-11-24).** Before this, the phone's Make
iOS image (`serve make-image`) placed no plug-in (the app gives none, the runtime carried none), and iOS composited
on the CPU unless a developer staged the boot add-on from the Mac. Now a release's runtime carries the bundle and
the capture plug-in in `lib/guest/` (`oneios-tool release` builds them from HEAD; `runtime/package.sh`
`METAL_DIR`, `CAMERA_DIR`; [releases.md](releases.md)), and `make-image` seeds the staged runtime's into the image
when the bundle's `oneios-target` is the image's, with their CDHashes in `owner-trust.json`
([image-format.md](image-format.md), "The Metal plug-in of an image made on the phone"). The same log lines as
above prove it on such an image: `oneios-gpu-addon: ... stage 5`, `oneios-gpu-plugin: backboardd[N] code signature
of NativeAdrenoMetal: error 0`, `oneios-gpu-open: backboardd[N] AGXAccelerator type 0x4149 -> 0x0,
AGXDeviceUserClient`.

**A runtime update brings its plug-in to an image made before it (issue #86, 2026-11-28).** Before this, an image kept
the plug-in its Data seed was made with, whatever runtime booted it: on an SM-S928B an image made on v0.1.36 (whose
metal2vulkan-rt plug-in refused the blur over `BGR10_XR`, issue #81) and booted by v0.1.38 (whose plug-in has the
fix) still ran v0.1.36's plug-in (`oneios-gpu-addon: boot addon: -1 files (-1 none)`: nothing replaced the seed's;
the same seed and a Data store carried on from the #81 boots), and backboardd aborted three times with `Metal failed
to build render pipeline`. xnuhost had a fallback to the runtime's `kernel/gpuaddon` (v0.1.39), but no release
carried one. Now `oneios-tool release` packs each plug-in it builds also as the runtime's boot addon
(`runtime/package.sh` `METAL_BOOT_ADDON=1`: the default build's `NativeAdrenoMetal.gpuaddon` as `kernel/gpuaddon`,
24A446's as `kernel/24A446/gpuaddon`, each with its `.cdhashes`; about 9.5 MB each), and xnuhost, when the image set
has no `kernel.kc.gpuaddon`, takes `kernel/<the set's build>/gpuaddon`, else `kernel/gpuaddon`, only when every
`addons/*.bundle/oneios-target` in it names the set's build; its CDHashes join this boot's trust cache
(`imageset.rs` `trustcaches_trusting`), so the image's `owner-trust.json` is not rewritten. The kernel writes the
addon's files into the Data store at every boot and mounts them instead of the seed's (0031, 0090). An image of
another build (the A56's 20F66) keeps its own plug-in. Log lines (xnuhost, always on):

```
gpuaddon: /data/runtime/kernel/gpuaddon: N bytes, 2 CDHashes trusted, plug-ins for iPhone18,2 24A446 (the runtime's; the image set has no kernel.kc.gpuaddon): they replace the Data store's
gpuaddon: .../kernel/gpuaddon: its NativeAdrenoMetal plug-in is for "iPhone18,2 24A446", the image set is build 20F66: the runtime's add-on left out (the image's own plug-in stays)
```

and in the guest `oneios-gpu-addon: boot addon: N files ...` (N > 0, written or unchanged) and `oneios-camera-addon: ... M of the Metal plug-in
(addons/)` with M > 0. Host-tested (`addon::tests`, `runtime/package/test.sh`); not booted on a phone yet: the proof on
an image made by v0.1.36-v0.1.38 is the lines above and backboardd with no `sheng-exit ... Metal failed to build render
pipeline`, SpringBoard 9 of 9.

**What the camera needs (fix-camera-preview-stream, 2026-11-23).** cameracaptured's capture graph (CMCapture,
CMImaging) is a Metal client; on the phone (main 44d9c49) two answers of the frontend at b0d6a07 stopped it, and
cameracaptured crashed (SIGSEGV) about 2 s later, again at each restart. Both are fixed as text edits of the staged
frontend (`oneios-tool ios metal-stage-edit`, `frontend_camera_edits` in `crates/oneios-ios/src/metal.rs`; build.sh's
stage step prints one `metal: staged ...` line for each):
- `native-metal: heap refused: resource options: ... UndefinedValue { ty: "MTLResourceOptions", raw: 6291968 }`, then
  `Fig assert: "_heap" ... Failed to allocate metal heap` (FigMetalAllocator.m:878): FigMetalAllocator's heaps set bits
  21 and 22 (0x600000 over `0x200`, tracked), which metal2vulkan's `ResourceOptions::from_raw` refuses (it takes only
  bits 0-9 and the private bit 24). The frontend now takes such bits off for heaps, heap buffers, buffers, no-copy
  buffers, texture descriptors and heap size queries (`nbKnownOptions`), and says each new set once:
  `native-metal: heap options 0x600200: bits 0x600000 are not Metal's known ones; made without them`. [U] what the
  two bits ask Apple's driver for; the heap works without them.
- `native-metal: missing NBLibrary newFunctionWithName:constantValues:pipelineLibrary:error: (answered nil)` and
  `Fig assert: "function" ... function is nil` (FigMetalContext.m:565): CMImaging's `-[FigMetalContext
  computePipelineStateFor:constants:additionalPipelineOptions:reflection:]` (read in the 24A446 cache) makes each compute
  function with that selector when it has a pipeline library. NBLibrary answers it (and its `completionHandler:` form)
  with the function `newFunctionWithName:constantValues:error:` makes; the pipeline library is not used.
- (2026-11-25, fix/s24-fps-heat-camera, ported from Droid-VM/NativeMetal 3c46b5e, MIT) A SIGSEGV at 0 in
  `nmb_compute_pipeline_reflection` (`Function::clone`): `newComputePipelineStateWithDescriptor:options:reflection:error:`
  retries a kernel that reads an unset function constant with those constants zero, but held the rebuilt function in
  the retry's block alone; ARC freed it at the block's end and the reflection read it. Droid-VM's cameracaptured died
  so at its CCPortrait precompilation every boot. The eleventh edit declares the rebuilt function before the block.
  That it is our "cameracaptured restarted" of 2026-11-23 is a guess: ReportCrash's log names the function if so.
Tested: the edits' unit test (`cargo test -p oneios-ios`), and on the build laptop `userland/metal/build.sh` staged all ten
edits (one `metal: staged ...` line each). **Built:** the laptop's Mesa step stopped before the frontend was
compiled (2026-11-23), in `ir3_lexer.c` (`use of undeclared identifier 'Dl_info'`, `disk_cache.h:86`): the laptop's flex 2.6.10 writes
`#define _POSIX_C_SOURCE 1` into the lexer, and Darwin's `dlfcn.h` then hides `Dl_info` and `dladdr` (`_DARWIN_C_SOURCE`
would show them). Not caused by these edits. Fixed since (031edda: Mesa's cross c, cpp and objc args get
`-D_DARWIN_C_SOURCE`, a `metal: staged ...` line): on 2026-11-24 the laptop built the whole bundle from main c62f974
in 7 minutes with its work in `out/metal` (Turnip set up again; CDHashes `acba1d3c...` NativeAdrenoMetal,
`1078358a...` libvulkan_freedreno.dylib), and the capture plug-in after it.
The stage step also stopped at once in a fresh `METAL_WORK` (the Turnip trace patch was applied before the Mesa
clone); `build.sh` applies it after the clone now.

Reading them, in order: `oneios-gpu-addon` stage 5 means iOS can see the plug-in; `oneios-gpu-plugin` is dyld loading it (no
line: nobody tried, or the vnode had no name; an error on the first line is the trust cache, on the second AMFI's library
validation); `oneios-gpu-open` with `0x41476800` is the plug-in's code running in that process.

Stages of the mount: 1 source found, 2 mounting, 3 mounted, 4 the sealed `AGXMetalG18P.bundle` visible through it, 5 the
plug-in's `Info.plist` visible too. `oneios-gpu-open` is one line per open of an `AGX*` service, at most 400 per boot. The
plug-in's progress markers arrive the same way, as open types `0x4147xxxx` answered unsupported by design: `0x6800` entered,
`0x6801` Turnip found, `0x6802` device made, `0x6803` handed to Metal's discovery, `0x68f1` no Turnip, `0x68f2` no device.
One Apple open is answered in spite of the refusal (0119, 2026-12-03, the backboardd crash-loop hotfix): the escaped
device open `0x41476e20..0x41476e23` of the shader-graph compiler — the only refusal a client died on (backboardd's
`DG::GenerateFunctionDigraph` path took a translation fault on the nil connection, the same instant, every life, until
runningboardd brought SpringBoard into the loop; `out/session-logs/2026-12-03-sbcrash`). The kernel re-enters the same
service with the device surface that works (`0x4149`, `AGXDeviceUserClient`) and says so honestly, once per type:

```
oneios-gpu-open-answer: backboardd[63] AGXAccelerator type 0x41476e23 -> answered as 0x4149 (this bridge's software AGX device surface, AGXDeviceUserClient)
```

Boot argument `oneios-gpu-open-answer=0` restores the plain refusal. Every other `0x4147xxxx` value keeps its
by-design unsupported answer (the plug-in reads its own markers back); the audit lives in
`kernel/patches/oneios-hosted/gpu/tests/test_open_answer.c` (kernel/tests/host.sh).

**The plug-in and the image must be of one iOS build** (2026-12-04). The S24 Ultra was staged with a kernel collection
and a Metal plug-in built for iOS 27.2.1 (`24B156`) while its `os.img`, `systemos.img` and `app.img` were still iOS
27.0.1's (`24A446`: the phone's manifest named them). The plug-in loaded in every process (`code signature` and
`library validation ... error 0`), the shader-graph compiler's open was answered as above, and the same instant
`backboardd` took `EXC_BAD_ACCESS` on a read of an unmapped page at the end of the shared cache
(`sheng-exc: backboardd[64] exception type=0x1 code=0x2 subcode=0x1fe91ebdc`, `far page 0x0`), every life, until
launchd said `Too many corpses being created`; SpringBoard went with each respawn
(`out/session-logs/2026-12-04-migration-final/boot-r3`). Every boot in the session logs that mixed builds this way
crashed at that line, and every one whose plug-in was built for the image's build went on. So `oneios-tool build
all`'s defaults are one build end to end (`--profile 24B156`: the kernel, the plug-in and the image), and a phone is
staged with the whole set of that build, not only its kernel: `oneios-tool phone manifest SET --stage` takes the
images, hash lists and trust caches of `SET` and renames the OS in the phone's manifest (leave the phone's own
`data.seed` out of the folder: a new seed makes the kernel start the Data store over, docs/releases.md v0.1.31).

**Is CoreAnimation drawing on the GPU?** (`gpu/OneiOSAdreno.cpp`, `report`). `oneios-iouc` cannot say: it prints the first
call of each class and selector only, stops at 600 lines, and every Turnip op goes through one selector with the op in the
payload. The tunnel's own counters (`DroidVMVirtioGpu3D.cpp`) are printed instead, every `oneios-gpu-report` seconds
(default 10, `0` off) while one changed:

```
oneios-gpu-report: 10 s: submits +612 (fenced +600); frames +598 mean 3100 us max ever 41000 us; <1/<2/<4/<8/<16/<32 ms +0/+12/+400/+150/+30/+6 longer +0; fence timeouts +0; refusals +0 (op 0 0x0)
oneios-gpu-memory: blobs +14 closed +9 (deferred +2, waiting 3); live 210: own 150 (64 MiB), wired 60 (32 MiB); contexts +0 clients 3
oneios-gpu-clients: backboardd 40+20 MiB, iconservicesagent 16+0 MiB
oneios-gpu-sizes: backboardd <1 120, <2 30, <4 12, <8 4, <16 2, <32 6, <64 0, 64+ 3 MiB blobs
```

Three lines because IOLog cuts a line at 256 bytes: the first phone runs lost the memory figures that way. "own" blobs are
pages the driver allocated (Turnip's buffers and textures): memory that exists for that client. "wired" blobs are the caller's
own pages wired for the GPU (`CREATE_BLOB_USER`: an IOSurface or a no-copy buffer imported, often another process's window
surface); those pages belong to the surface and are counted again wherever it is imported. The clients line gives own+wired
MiB per process; the memory line comes whenever the live counts change, the clients line too.

**Who keeps a still screen drawing.** `oneios-cpu: 10 s: backboardd[53] 62%, SpringBoard[30] 35%, ... (all 140%)`, every
report: the eight busiest processes in the interval, as a percentage of one CPU, from each task's recorded user and system time,
over the time measured since the last report (its seconds start the line; before 2026-11-13 the nominal 10 s, which a
late report in a stall inflated: 1,440 % on eight vCPUs). `kernel_task` likely includes its idle threads [inference: `oneios-perf`'s
`kernel_task: ... most:` counts them as kernel_task's, 198 of 206 s on the PC; this line was not seen on the PC, which
has no GPU report]: a high share there is not work until `most:` names a thread that is not `idle`.
Since 2026-11-14 a second line follows it, `oneios-cpu-sys: 10 s: backboardd[52] 180%, ... (kernel time of the same
processes)`: each one's system time (TASK_POWER_INFO `total_system`) over the same span, so a process's share splits into
kernel work (system calls, faults, IOKit calls: the framebuffer swap's CPU copy or half-float conversion is
backboardd's) and its own code (`docs/hardware.md` 7d, "It runs damn hot"). Compiled alone with the kernel's flags,
not yet in a booted kernel.
The phone's run of 2026-11-11 drew 40-58 frames a second for ten minutes with nobody touching the lock screen, from the lock
screen's first frame until the first SpringBoard (pid 30) aborted; after its restart the same screen drew 0 a second and
frames came only with touches. Before iconservicesagent had a GPU device (an earlier boot) the screen idled. Which process
drives those frames is what this line shows: a client that commits (SpringBoard busy beside backboardd) or the render server
alone running an animation of its own.

Reading a leak: "own" or the live count rising across screens that come back to the same state, while "closed" lags "blobs".
The sizes line (one per client, with the clients line) counts live blobs by size: metal2vulkan's pooled blocks are 64 MiB
buffers, so growth in "64+" is the runtime's pools (empty blocks it keeps, trimmed after 2 s idle, `NativeBridgeMetalFrontend.mm`
`watchIdleMemory`) and growth below it is resources (windows, textures). The plug-in's own pool report (`/private/var/ngpu/debug/client-mem`)
writes `m2v-mem.txt` in the process's temporary folder on the guest's Data volume, which nothing reads out of a phone session yet.
(The runtime's pooled blocks start at 4 MiB and double with the pool up to 64 MiB, NativeMetal `bridge/patches/0013`, so a
pool's first blocks are in the 4-32 MiB columns too.)

**Who keeps a blob, and who frees it** (read 2026-11-13, hang). A blob's life, from the top:

| Holder | What it keeps | When it lets go |
|---|---|---|
| Core Animation (backboardd's render server) and the app | its `MTLTexture`s, `MTLBuffer`s, render targets, its own texture caches; the `IOSurface`s of every window it composites | its own policy: on memory pressure (iOS's, inside the guest), when the layer goes |
| NativeMetal (`NativeBridgeMetalFrontend.mm`) | every imported IOSurface while anything in the process still retains it (`gHeldImports`) | the next import, a command buffer's completion, or a memory-pressure rise (`watchImportPressure`) |
| metal2vulkan (`memory.rs` pools) | the blocks resources are placed in (dedicated allocations for large ones) and up to two empty blocks a pool; a dedicated image block whose image went, as a spare for 10 s | an empty block after 2 s (`watchIdleMemory`), every kept block on a pressure rise; never while placements live in it; a spare past its 10 s at the next return or take, and since 2026-11-23 also at the 2 s idle trim (`m2v-idle-memory.patch`, "The idle memory" below) |
| metal2vulkan (`recycle.rs`) | images and buffers it made, parked as their last holder goes for the next of the same making (at most 32 images and 128 MiB, 64 buffers and 64 MiB), each with its placement | past their second at the next park or take; since 2026-11-23 also at the 2 s idle trim (`m2v-idle-memory.patch`) |
| metal2vulkan (`spares.rs`) | spare command pools, each with every command buffer it made and, in Turnip, the last command stream BO of each of their streams (8-64 KiB each; Turnip's reset keeps it); spare descriptor pools (at most 256 of each list) | a pool spare for 20 s, all but the 8 newest (`watchIdleMemory`); all but 2 on a pressure rise; since 2026-11-23 also a pool given back that holds more than 8 command buffers past the most one command buffer used of it in the last 10 s (`userland/metal/m2v-spare-command-pools.patch`, below) |
| Turnip (`tu_knl_darwin.cc`) | a freed BO until its fence is done (the retire queue), then in its BO cache: at most 16 MiB of BOs up to 1 MiB and 96 MiB of larger ones (`TU_DARWIN_BO_CACHE_SMALL_MB`, `TU_DARWIN_BO_CACHE_MB`; 8 and 16 MiB in every process but the render server) | past the budgets, oldest first: the close below; all at a pressure rise; since 2026-11-23 a BO no allocation took for 30 s, every 60 s (`turnip-idle-bo-cache.patch`) |
| the kernel (`DroidVMVirtioGpu3D.cpp`) | a closed blob while the client still has fenced work made before the close ("deferred", "waiting") | at the client's next method or fence wait once that work is done (`reapPending`); every blob at the connection's close |
| xnuhost (`virtio_gpu.rs`, `gpu3d_kgsl.rs`, drm2kgsl) | the resource, its udmabufs and KGSL's import of them | at `RESOURCE_UNREF`: detached from every context (drm2kgsl unbinds and frees the GPU object), the chunks closed |

**Every blob is wired guest RAM, and the holders let go only when they hear of memory pressure (2026-11-23 22:19,
hosted 0097).** The session's `oneios-mem` wired count (3195 of 5302 MiB) followed `oneios-gpu-memory`'s own + wired
bytes line for line (2044 + 629 MiB at the end). That is the GPU memory of every client, not the render server's alone
(backboardd 917+300, WebKit's GPU process 475+267, the widget renderer 179, MapKit 115 MiB, ...): about 2.0-2.7 GiB.
About 0.5 GiB was the rest. Every holder in the table above gives its memory back at a pressure rise. XNU tells
processes of a rise one at a time, 250 ms apart, the least important first, so the GPU clients came last in a round of
40-75 s, and a level that fell back could end the round before them. Hosted 0097 names the wired owners every 60 s
(`oneios-wired`), says who heard of each rise (`oneios-pressure`) and, with `oneios-pressure-big=512` (docs/switches.md),
notifies a process of 512 MiB or more first. A 16 MiB pooled block (`METAL2VULKAN_BLOCK_MIB`) was not tried again: the
plug-in's own note says it hung the render server's GPU context on 3 of 5 app cycles on the iPadOS guest.

So "blobs +N closed +M" with N far above M (the phone, 2026-11-12 23:45: backboardd +182, closed +17 in 10 s) means the
client has not closed them: the holder is in the process (Core Animation, NativeMetal, metal2vulkan or Turnip's cache, the
last bounded at 112 MiB), not the kernel or the host. Two lines per client name which of its memory it is (2026-11-13; the
gpu archive's staged `DroidVMVirtioGpu3D.cpp`, `tools/oneios-tool/crates/oneios-kernel/src/staged/gpu.rs` `GPU3D`, and
`OneiOSAdreno.cpp` `blobs::`), printed with the sizes lines for each client that made or let go of a blob in the interval
or still has closed ones held:

```
oneios-gpu-kinds: backboardd own task 900 (700 MiB), kernel 2 (1), mappable 650; wired IOSurface 80 (140 MiB), malloc 3 (2), other 1 (1); made +182 gone +17
oneios-gpu-ages: backboardd <16K 600, <64K 300, <256K 200, <1M 92; age <10 s 120, <1 min 300, <10 min 500, older 72; held closed 3 (1 MiB, oldest 2 s)
```

- "own task" / "kernel": this driver's pages for the blob (Turnip's BOs), in the client's task or (where that failed) the
  kernel's map; "mappable": those made with the blob flag `USE_MAPPABLE`, what the CPU writes (command streams, shared and
  staging buffers, descriptor sets) against GPU-only images.
- "wired": the caller's own pages (`CREATE_BLOB_USER`) by the VM tag of its mapping at that address: `IOSurface`
  (`VM_MEMORY_IOSURFACE`, an imported surface), `malloc` (a no-copy buffer over malloc'd memory) and the rest.
- The small sizes (under 1 MiB, where the phone's growth was), the ages of every live blob (from its creation), and "held
  closed": blobs closed while the client's work was in flight, with the oldest such wait. Up to 24,576 live blobs are
  followed (`table full` says when more are not counted).
- How to read them: small "own task" blobs, mostly mappable and growing in the older columns, are kept BOs (command streams
  or descriptor pools the runtime keeps, or Turnip's cache past its budget: a bug there); unmappable ones of a few MiB are
  textures Core Animation keeps; "wired IOSurface" growing is surfaces kept imported; "held closed" with an oldest age of
  minutes is GPU work that never finishes (a fence lost). A burst that the next quiet 10 s returns ("gone" catching up with
  "made", the counts falling) is a busy UI, not a leak.

**The command pools held the render server's small blobs (2026-11-23).** Sessions s1824, s1904 and s2023: backboardd
held 2,149-3,391 blobs under 1 MiB (`oneios-gpu-sizes` `<1`), all "own task" and mappable, 1,432 of them under 16 KiB,
1,077 under 64 KiB, most 1-10 minutes old, `held closed 0`. They grew by 200-630 in each 10 s an app opened (`made +632 gone
+13`) and stayed at idle; they fell by 500-660 at once only at a memory pressure rise (`made +4 gone +664`), which is the
trim of the spare command pools to their 2 newest. Turnip's command buffers keep the last BO of each of their 7 streams
across resets (`tu_cs_reset`, reset flags not read: 8 KiB tile-store and sub streams, 16 KiB and up the others), and
metal2vulkan's spare pools keep every command buffer they made (a secondary for each pass of the largest command buffer
they served), so each pool in the rotation kept its largest frame forever; the idle trim never reached the newest 8. Not
measured per BO name (no such line yet): the sizes and the drops at the pressure trims are what tie them to the pools.
The fix (`userland/metal/m2v-spare-command-pools.patch`, metal2vulkan `spares.rs`, applied after the trace patch by
`ios metal-stage-edit`): a pool given back counts the most command buffers one command buffer used of it in a 10 s
window; at the first give-back past the window, a pool holding more than that plus 8 is released (its BOs go to Turnip's
cache, past its budget to the host) and the next taker makes one. A pool that serves the same command buffers each frame
is never released, so a steady screen makes no pools. Host tests: the runtime's `tests::spares` (12, 4 new: the slack,
the window, steady use, the census). Switch: the boot argument `oneios-pool-cut=0` (`boot-args-add=oneios-pool-cut=0` in
the image set's `xnuhost.conf`) keeps the pools as before (the plug-in sets `METAL2VULKAN_POOL_USE_WINDOW_S=0`; the
runtime reads 1-3600 s, default 10). The bytes are another matter: backboardd's 0.8-1.8 GiB were mostly 5-21 blobs of 64
MiB and more (pooled blocks of its textures), which fell only when Core Animation let textures go at a pressure rise;
this fix does not change them.

A lasting line, each Metal client's command pools (`userland/metal/CommandPoolRow.inc`, appended to the plug-in), every
60 s when the command buffers moved by 32 or more or a pool went:

```
oneios-gpu-text: backboardd[64] CP 9/120 cut +2/80 idle +1/12 tuc 11M
```

Live pools / the command buffers made from them; `cut`: pools released since the last row for holding past their use,
/ their command buffers; `idle`: pools the idle trim released, / theirs; `tuc`: Turnip's cache of freed BOs now. With the
fix, backboardd's command buffers should stay in the low hundreds at a still screen and its `<1` blobs should fall back
after an app closes (the `oneios-gpu-kinds` `gone` moving without a pressure rise).

**The idle memory (2026-11-23, fix/m2v-update).** Session mac-int (2026-11-23 22:20,
`out/session-logs/2026-11-23-mac-int/live2.log`): at the end the Metal clients' own GPU blobs were 1.7-2.4 GiB
(`oneios-gpu-memory` own 2,358-2,662), backboardd 917 MiB own + 300 wired, WebKit's GPU process 475 + 267, and the
poster extensions got `no-device device: OutOfMemory(Device)`. backboardd's bytes were mostly 7 blobs of 64 MiB and more
and 11 of 32-64 MiB (`oneios-gpu-sizes`), WebKit's 5 and 2; backboardd's Turnip cache held `tuc 78M`. Three holders
that let go only when something else happened, never at a still screen, read in the code:

- metal2vulkan's recyclers (`recycle.rs`) park an image or a buffer it made as its last holder goes, for the next of the
  same making, up to 32 images and 128 MiB and 64 buffers and 64 MiB, "none parked longer than a second"; but the second
  is checked only as another object is parked or taken. A process that went still kept all of them, each a placement
  that keeps its block (a 64 MiB image a whole dedicated block).
- the spare dedicated image blocks (`memory.rs`, NativeMetal bridge patch 0021): an image's dedicated block kept 10 s
  for the next image of its size; aged only as a placement is returned or a dedicated image is made.
- Turnip's cache of freed BOs (`tu_knl_darwin.cc`): emptied only past its budgets or at a pressure rise.

The fix: `userland/metal/m2v-idle-memory.patch` (metal2vulkan `memory.rs`, `recycle.rs`, `work_counts.rs`, applied
after the pool patch): the plug-in's idle trim (`trim_kept_memory`, every 2 s, `watchIdleMemory`) also frees the parked
images and buffers past their second and the spares past their 10 s. And `userland/metal/turnip-idle-bo-cache.patch`
(Turnip `tu_knl_darwin.cc`, appended to the Mesa list after the trace patch): `tu_darwin_bo_cache_trim_idle(age_ms)`
gives back the cached BOs no allocation took for that long; the plug-in's row thread calls it every 60 s with 30000. A
busy process takes its parked objects and cached BOs back within the spans, so both reach a still one only. Switches:
`boot-args-add=oneios-idle-spares=0` (the plug-in sets `METAL2VULKAN_IDLE_SPARES=0`) and `oneios-bo-cache-idle=0` (no
call), `docs/switches.md`.

Two lasting rows with the command pool row (`userland/metal/CommandPoolRow.inc`), from `m2v_memory_census` (the
runtime's census as of its last idle trim):

```
oneios-gpu-text: backboardd[64] GM p 7/448M u 210M e 2/128M d 11/400M s 3/150M bo -78M tuc 78M
oneios-gpu-text: backboardd[64] RP enc +36000 inst +36100 split +100 barrier +0
```

`GM` (every 60 s when a figure, `tuc` included, moved by 8 MiB, or the trim gave BOs back): `p` pooled blocks with a placement / MiB, `u`
MiB placed in them, `e` kept empty pooled blocks / MiB, `d` dedicated blocks / MiB, `s` spare image blocks / MiB, `bo`
MiB of Turnip's cache given back since the last row, `tuc` Turnip's cache of freed BOs now (also carried on `GM` since 2026-11-29 because `rt`'s `m2v_command_pool_census` returns 0 so `CP` never prints; if a wide row would exceed `streamText`'s 63-character limit, it splits into `GM p ... d ...` and `GM s ... bo ... tuc ...`). So `p` far above `u` is room in pooled blocks (the 64 MiB block size
and the room kept ahead, below), `d` is large images, `s` spares. `RP` (every 5 minutes while encoders end): render
encoders ended, their render pass instances, the splits, of them at the program's memory barriers (section 7,
"Mobile").

Tested: metal2vulkan's own runtime tests on the build laptop on the patched stack (624bab3 + the 51 bridge patches +
the trace and pool patches + this one): the lib suite 1148 passed, the same 4 failing as on the stack without it
(`buffer_texture` x2, `exit_guard` x2); the device tests (`--cfg m2v_gpu`, Intel Iris Xe, ANV) 1397 passed, 15
failing, and the stack without it 13 failing in a parallel run: 10 in both (`buffer_texture` x2, `exit_guard` x2,
`completion_here` x2, `recorded_at_the_call`, `render_stage_digests::a_second_device...`, `ycbcr_device`,
`pipeline_wait_order`), the other 5 and 3 timing tests that failed in one run only; those 8 (and 2 neighbours) run one at a time all pass with
the patch (on the stack without it `teardown_threads` fails); the new `tests::idle_spares` makes a 4096x4096
render target (a 64 MiB dedicated block), drops it, and checks that a trim within the second keeps the parked image,
one past it frees it into a spare, one within 10 s keeps the spare and one past it frees it, and the census words.
Turnip's change is built for the phone; no host test reaches the darwin backend. Built on the build laptop
(`userland/metal/build.sh all`, own `METAL_WORK`): `NativeAdrenoMetal` CDHash `4b2f5d98...`, `libvulkan_freedreno.dylib`
`e674f5ee...` (both export the new entry points); with the camera plug-in (`fda818f2...`) the add-on
`combined.gpuaddon` is 12,327,696 bytes, sha256 `fa8e8c3a...`. Not booted. The proof on the
phone: the `GM` rows' `s` and `bo` at a still screen; backboardd's and WebKit's `oneios-gpu-kinds` own-task MiB falling
at a still screen with `gone` moving and no pressure rise (`oneios-mem`), and `tuc` near 0 in the `CP` rows of a still
process; frames no slower (`oneios-gpu-report` means).

The host's side, in xnuhost's log every 10 s while it changes (`virtio_gpu.rs`, the blob note): `gpu: 10 s: host blobs N (M
MiB), made +A unref'd +B`. N against the guest's `oneios-gpu-memory` live count says whether the host keeps blobs the guest
let go (N larger by more than the display's few 2D surfaces: a host leak); equal, the holding is the guest's.

**Where a surface's pixels go** (widgets, 2026-11-13). On the phone (2026-11-12 23:45) every widget was blank or white
while `WidgetRenderer_Default[174]` had a Metal device (`library validation of NativeAdrenoMetal: error 0`,
`libvulkan_freedreno.dylib: error 0`, `AGXAccelerator` opened 4 times, `WidgetRenderer_ 28+3 MiB` in the clients line).
How a widget reaches the screen, read in 24A446 and in the plug-in (not seen running): `WidgetRenderer_Default` is a
hidden app (`com.apple.chrono.WidgetRenderer-Default`, `WidgetRenderer.framework`) that hosts each widget's archived
SwiftUI view in a scene SpringBoard shows; SwiftUI draws through RenderBox (`RenderBox hosting configured - async? %d,
opaque: %d` in its log, or `RenderBox hosting disabled`), which renders with Metal in the widget renderer's own process
into IOSurfaces (RenderBox's CAMetalLayer path; NativeMetal presents a drawable when its command buffer completes) or
lets Core Animation draw; the render server (backboardd) then composites those IOSurfaces with its own Metal device. The
plug-in makes a texture over an IOSurface by importing the surface's mapping in the process
(`newTextureWithDescriptor:iosurface:plane:` -> a no-copy buffer -> `CREATE_BLOB_USER`, the caller's pages wired), so
each process imports the same physical pages as a blob of its own (a resource of its own on the host, its own udmabufs
over the same RAM memfd range, its own KGSL import): nothing is copied anywhere on this path, and nothing on it zeroes
or clears a surface. The steps where the image can be lost, and the line that shows each (the staged driver's hooks,
`staged/gpu.rs` `GPU3D`, `OneiOSAdreno.cpp` `trail::`, printed with the GPU report while they change):

| Step | Line | What says the image went missing there |
|---|---|---|
| The widget renderer draws with Metal at all | `oneios-gpu-surfaces: WidgetRenderer_ submits +N; writes +W ...` | `submits` 0 (no GPU work); submits but `writes +0` (it renders into no IOSurface: private textures only, or Core Animation draws it) |
| Its GPU work into a surface finishes | the same line: `done +D (closed +C)` | `done` far below `writes`, or only `closed` (the command buffers never complete) |
| The pages of the surface get the pixels | `oneios-gpu-pixels: WidgetRenderer_ S surfaces (M MiB): zero Z, white W, flat F, drawn D; changed X` | its surfaces `zero` (the GPU wrote elsewhere, or not into a format the pages show: a texture the runtime keeps apart and never copies back), `white` (what it drew is white) |
| The render server imports the same pages | `oneios-gpu-pixels: backboardd ...; pages of another process's surfaces N (WidgetRenderer_)` | `N` 0 while the widget renderer has surfaces: the render server never textures them, or gets other pages |
| The render server reads the surface after the write | `oneios-gpu-surfaces: WidgetRenderer_ ... on S surfaces: R since read by another (backboardd), U by none, T read while written` | `R` 0 (no GPU read of them), `T` high (it samples them while the widget's GPU work is still writing: on KGSL the render server's queue runs first, and this plug-in pin never asks the kernel's `SurfaceAwaitWriters` wait) |
| CPU access to GPU-drawn surfaces | `oneios-gpu-locks: 10 s: NAME n (GPU-written g, read-only r)` and `oneios-gpu-sync: ... CPU locks +L ... waited +A, gave up +B` | a snapshotter reading them (`gave up`: the lock waited 500 ms for GPU work that did not end) |
| The host keeps the GPU coherent with the CPUs | `gpu: KGSL imports ... coherence dropped by KGSL D` (xnuhost, section 2.4) | `D` above 0 |

The lines (examples, not from a run):

```
oneios-gpu-sync: 10 s: tickets +40 ended +40 (closed +0, not kept +0); CPU locks +12 (read-only +10, no wait +0): waited +2, gave up +0, mean 900 us, max ever 4000 us; reads that waited for writers +0, gave up +0, max ever 0 us
oneios-gpu-surfaces: WidgetRenderer_ submits +40; writes +24 done +24 (closed +0) on 6 surfaces: 5 since read by another (backboardd), 1 by none, 0 read while written; reads +2: others' +0 (while written +0), with no GPU writer +2
oneios-gpu-pixels: WidgetRenderer_ 6 surfaces (5 MiB): zero 0, white 1, flat 0, drawn 5; changed 3; pages of another process's surfaces 0 (-)
oneios-gpu-pixels: backboardd 40 surfaces (90 MiB): zero 2, white 4, flat 3, drawn 31; changed 9; pages of another process's surfaces 33 (SpringBoard)
oneios-gpu-locks: 10 s: SpringBoard 12 (GPU-written 3, read-only 10); other processes 0; surfaces forgotten for room 0
```

- `oneios-gpu-sync` is the tunnel's own IOSurface counters (`DroidVMVirtioGpu3D.cpp` `surfaceAccess`, `surfaceTrap`,
  `awaitWriters`), which nothing printed before: tickets (one per command buffer that names surfaces) begun and ended,
  ended because the connection closed, uses not kept (its table of 4096 full); CPU locks of IOSurfaces
  (`IOSurfaceLock`) and how many waited for GPU work, gave up after `droidvm_surface_wait_ms` (500), their mean wait;
  the render server's waits for other processes' writers (only a plug-in that asks for them: this pin does not).
- `oneios-gpu-surfaces`, one line per client that submitted or named a surface since the last report, by IOSurface ID
  (from what each command buffer names as it commits: NativeMetal's surfacesync, the surfaces it renders into and those
  it samples): its submissions; its writes begun and ended; the distinct surfaces whose last write ended in the
  interval, and of those how many another client read since (and who), none did, or another read while a write was in
  flight; its own reads of other clients' surfaces (and of surfaces no GPU wrote: a CPU-drawn backing store).
- `oneios-gpu-pixels`, one line per client whose figures changed, by blob: each IOSurface the client imported for the
  GPU (`CREATE_BLOB_USER` over a mapping tagged `VM_MEMORY_IOSURFACE`: the "wired IOSurface" of `oneios-gpu-kinds`),
  read here from its guest pages (`phystokv`, the identity on the RAM window): 8 pages spread over the surface and 16
  pixels in each, all zero, white (every byte 0xf0 or more), one other value, or drawn; "changed" is the import whose
  pixels differ from the last report's; "pages of another process's surfaces" is the import whose first page is the
  first page of an IOSurface another client imported (one physical range seen by both), with the client most of them
  share with. Up to 1536 imports are followed (`table full: some imports not read` when more are not).
- `oneios-gpu-locks`: who locked GPU-used surfaces with the CPU in the interval (the first eight processes).

A client slot is reused when its connection closes and another opens: a line names the slot's current process. What was
checked (Linux PC, 2026-11-13): `kernel gen gpu` in a hosted kernel build compiled `OneiOSAdreno.cpp` with no warning
and the staged driver with the hooks of the trail, and linked `liboneiosgpu.a`; the staged driver with the
`oneios-gpu-read-wait` hook too, compiled alone with the build's own command for an iokit source (it was added after
that build's tool was made); `cargo test -p oneios-kernel --test golden` 10 of 10. **Not done** (the work was paused):
the whole kernel's link, the prelink (`kernel.kc`, audit, stubs check) and a PC boot with these hooks; qemu has no 3D, so
a PC boot would only show that the kernel boots with them, none of these lines. Not yet run on the phone.

**The next phone boot (widgets, 2026-11-13).** The kernel and runtime of this change, the image's `xnuhost.conf`
`boot-args` as the baseline's plus `oneios-iouc=WidgetRenderer_Default,chronod` (0029: every IOSurface user-client call
those two make whose answer changes, so a refused lookup or create shows). Unlock, look at a home screen page with
widgets for a minute (add one from the gallery if none), swipe to it and away twice, and return. From xnuhost's log:
`oneios-gpu-surfaces`, `oneios-gpu-pixels`, `oneios-gpu-locks`, `oneios-gpu-sync` (all of them), `oneios-gpu-clients`,
`oneios-gpu-kinds` and `oneios-gpu-sizes` for `WidgetRenderer_` and `backboardd`, `oneios-gpu-text` and
`oneios-gpu-open`/`oneios-gpu-plugin` for `WidgetRenderer_Default`, `oneios-iouc: WidgetRenderer_Default` and
`chronod`, drm2kgsl's `guest import: KGSL ...` and the host's `gpu: KGSL imports ...`. From iOS's own log
(`oneios-tool phone pull-data data.img`, then):

```
oneios-tool ioslog show data.img --boot last --proc WidgetRenderer_Default --type error,fault
oneios-tool ioslog show data.img --boot last --proc WidgetRenderer_Default --grep 'native-metal|refused|Unsupported|444|_RB4|MTL|Metal|IOSurface|drawable'
oneios-tool ioslog show data.img --boot last --proc WidgetRenderer_Default --grep 'RenderBox|Rendering view|placeholder|Placeholder|Archive was nil|Content load failed|Snapshot|archive'
oneios-tool ioslog show data.img --boot last --proc chronod --grep 'placeholder|timeline|archive|snapshot|extension|reload|fail|error'
oneios-tool ioslog show data.img --boot last --proc backboardd --grep 'native-metal|refused|Unsupported|IOSurface|surface import'
oneios-tool ioslog show data.img --boot last --proc SpringBoard --grep 'widget|Widget|WidgetRenderer|scene|placeholder'
oneios-tool ioslog show data.img --boot last --subsystem com.apple.chrono
oneios-tool ioslog checks data.img --boot last
```

What each would mean, as guesses to test: `native-metal: ... Unsupported ... 444` or `_RB4` in the widget renderer is
RenderBox drawing widgets into its own two-plane 4:4:4 IOSurfaces, which NativeMetal does not render into (Droid-VM's
note in `build-adreno-metal-plugin.py`: the iPad's Weather widget showed rows of stray colour until RenderBox was told
`MTLGPUFamilyApple2` by the caller's image path), with `oneios-gpu-pixels: WidgetRenderer_ ... zero` beside it; then
the fix is the plug-in's (built on the Mac, a new trust list and image seed). `placeholder` / `Archive was nil` /
`Content load failed` is the widget's content never reaching the renderer (chronod and the widget extensions: no GPU
cause). Drawn widget surfaces (`drawn`) that backboardd shares the pages of and reads after the write, while the screen
shows white, put the loss in the render server's composition. If `read while written` is well above 0, a second
session with `oneios-gpu-read-wait=1` added says whether the order of the two processes' GPU work is the cause
(widgets drawn with it, blank without). For the keyboard hang (`docs/newtodo.md` 11, 12): the image's
`xnuhost.conf` `boot-args` as the baseline's, with its `oneios-ubt...` part replaced by

```
oneios-ubt=Spotlight,kbd,backboardd oneios-ubt-at=300 oneios-ubt-every=10 oneios-ubt-count=150 oneios-iouc=kbd,Spotlight oneios-sysfail=kbd,Spotlight
```

(`oneios-ubt-count` is 0061's, on `fix-wifi-late-2`: without it the samples go on every 10 s to the end). Then unlock,
open Settings > Wi-Fi, tap a network and type its password for a minute, and return. From xnuhost's log, the lines
from 2 minutes before the keyboard to the return: `oneios-gpu-memory`, `oneios-gpu-clients`, `oneios-gpu-sizes`,
`oneios-gpu-kinds`, `oneios-gpu-ages` (backboardd, Spotlight, kbd, Preferences), `gpu: 10 s: host blobs`, `gpu: 10 s
host:`, `display: ... flushes`, `oneios-cpu:`, `oneios-perf:` (all of its lines, with `kernel_task: ... most:`),
`oneios-mem:` (four lines), both `memory:` lines, `thermal:`, `input: touch:`, `oneios-ubt:` (each report's lines;
name a thread's addresses with `oneios-tool sym ADDR...`, then `--slide`), `oneios-iouc: kbd`/`Spotlight`,
`oneios-sysfail: kbd`/`Spotlight`. From iOS's own log (`oneios-tool phone pull-data data.img`, then, with `--boot last`
and `--since`/`--until` around the keyboard):

```
oneios-tool ioslog show data.img --boot last --proc kbd --type error,fault
oneios-tool ioslog show data.img --boot last --proc kbd --grep 'ANE|Espresso|E5RT|e5rt|[Nn]eural|LanguageModel|[Mm]odel|timeout|retry'
oneios-tool ioslog show data.img --boot last --proc Spotlight --type error,fault
oneios-tool ioslog show data.img --boot last --proc Spotlight --grep 'ANE|Espresso|E5RT|MTL|Metal|GPU|embedding|query|index|timeout|retry'
oneios-tool ioslog show data.img --boot last --proc InputUI --grep '[Kk]eyboard|session|timeout|fail'
oneios-tool ioslog show data.img --boot last --proc SpringBoard --grep 'UIKeyboard|RemoteKeyboard|[Kk]eyboardArbiter|InputUI|focus'
oneios-tool ioslog show data.img --boot last --proc Preferences --grep '[Kk]eyboard|password|join|timeout'
oneios-tool ioslog show data.img --boot last --proc backboardd --grep '[Kk]eyboard|IOSurface|texture|memory|watchdog|hang|stall'
oneios-tool ioslog show data.img --boot last --subsystem com.apple.TextInput
oneios-tool ioslog show data.img --boot last --proc kernel --grep 'memorystatus|jetsam|idle_demotion|stuck'
oneios-tool ioslog checks data.img --boot last
```

The phone's numbers before this split (backboardd 20 -> 383 -> 431 -> 460 -> 543 -> 925 MiB in 16 min, 2026-11-11) mixed both
kinds; the steps at 543 and 925 came after SpringBoard restarts (it aborted on `processIdentity`, not a GPU fault). The
plug-in keeps each imported surface while anything else in backboardd still retains it and lets it go at the next import, a
command buffer's completion or memory pressure (`NativeBridgeMetalFrontend.mm`, `surfaceBuffer`), and trims the runtime's
empty blocks every 2 s; whether a dead SpringBoard's windows are let go is what "wired" after a restart will show.

"render server frames" are backboardd's fenced submissions (the tunnel counts the compositor's, `droidvm_virtgpu_rs_fences`):
one or more for every frame CoreAnimation draws with Metal, with the time from submission to the GPU being done. While the
screen changes (swipe on the lock screen) they should grow by about the frame rate; if the swaps grow and they do not,
CoreAnimation draws on the CPU. A device that was made but never used shows contexts and blobs with no submits.

`0xe00002d6` (`kIOReturnTimeout`) from the tunnel is mostly not a stall. Turnip's Darwin backend polls fences with a timeout of
0 (`dw_wait_fence_raw(dev, fence, 0)` as it sweeps its retired buffers, and `vkGetFenceStatus`), and the tunnel answers an
unsignalled fence that way; those are not counted. A real wait runs in 100 ms slices and sleeps on the device's interrupt, and
only one that runs out is counted, as "fence timeouts" in the report. In `oneios-iouc` the polls show as status changes
between `0x0` and `0xe00002d6` on the one tunnel selector.

The plug-in's own path in backboardd, by its markers (`oneios-gpu-open` types `0x4147xxxx`): `6800`, `6801`, `6A..` (what the
render server reads for its framebuffer format), `681x` (which cache folder served), `6802` device made, `6803` handed to
Metal; 3 s later its scanout thread opens type `0x4148` (`6700`, `6701`, `6702`). So an open of type `0x4148` by
backboardd already means the device was made.

**The user-client interface** (what `NativeAdrenoMetal.bundle` and Turnip's vdrm backend call; nothing here differs
from Droid-VM's, the header is `external/NativeAdreno/DroidVMVirtgpuABI.h`):

1. `IOServiceGetMatchingService(IOServiceMatching("IOAcceleratorES"))`; the service's class is `AGXAccelerator`.
   Metal's own discovery reads `MetalPluginName` and loads `/System/Library/Extensions/NativeAdrenoMetal.bundle`,
   class `NativeAdrenoMetalDevice`.
2. `IOServiceOpen(service, mach_task_self(), 0x4149, &connection)`: an `AGXDeviceUserClient` for virtgpu alone (one
   connection is one DRM context). Type `0x4147` (NativeAdreno's own KGSL-style client) is refused here: there is no
   hardware behind it. Type `0x4148` (display hand-off) opens and answers through the display archive's presenter.
   Types `0x4147xxxx` with nonzero `xxxx` are progress markers, not connections (`kIOReturnUnsupported` by design).
3. Every call is `IOConnectCallStructMethod(connection, any selector, in, inSize, out, &outSize)` with `in` =
   `{uint32 'NTNL' (0x4e544e4c), uint32 method}` followed by the op's record, `method = 0x7200 + op`
   (`DROIDVM_VIRTGPU_GETPARAM` 0 ... `CREATE_BLOB_USER` 9, and DroidVMVirtioGpu3D.cpp's two after them), and `out`
   exactly the op's reply size. Input over 4096 bytes arrives as a memory descriptor (the same header first; at most
   65536 + 64 bytes).
4. `MAP` returns an address in the caller's task: the context's response buffer (from the host's pool) or a blob's
   guest pages. `EXECBUFFER` with `DROIDVM_VIRTGPU_EXEC_FENCE` answers a fence number, `WAIT_FENCE` waits for it.
5. Closing the connection (or the process dying) destroys the context and unmaps what it mapped.

**`0024-gpu-pool.patch`.** The pool (`/arm-io/virtio-gpu` `drm-host-pool`) is 8 MiB of the host's RAM object between
the kernel's window and the boot framebuffer. The driver maps a context's response buffer from it with
`IOMemoryDescriptor::withPhysicalAddress`, into the client's task and (self-test) at a kernel address. The hosted
pmap handed only window pages to the host's `task_map` / `kernel_map`; the patch adds the pool's range
(`hosted_pa_in_gpu_pool`: from the end of the window to the boot framebuffer, at most 64 MiB), as `0020` did for
the boot framebuffer. copyin/copyout on a pool page still fail (it is not behind `phystokv`).

**Tested on the PC** (`HOSTED_OUT=adreno`, the series through `0024`, display and key store archives linked,
`kernel.kc` from `kernel/prelink/build.sh`, `qemu-aarch64`, 8 vCPUs, boot arguments `oneios-gpu-metal=1
oneios-adreno-selftest=1`):

```
oneios-gpu: the host offers no 3D (features 0x100000000): display only
droidvm-gpu: published for the virtio GPU
droidvm-gpu: Metal accelerator stage 5 status 0
oneios-adreno: selftest: IOKit matched IOAcceleratorES: class AGXAccelerator (parent IOGPU), 136 bytes, MetalPluginName NativeAdrenoMetal, registered 1, chains 5
oneios-adreno: selftest: user client AGXDeviceUserClient opened with type 0x4149; GETPARAM(ABI_VERSION) through the tunnel: status 0, value 1 (the 3D device is not there: gpu state 2)
```

Stage 5 is "registered"; chains 5 is both class chains adopted. The same boot went on through the display's start
and the key store to `hello, launchd` (7 minutes; stopped there by its timeout, before `backboardd`). The kernel
booted had the series through `0022` and the pool patch; the full series with the lead's `0023` and `0024` was
then built from scratch and not booted. **Not tested:** anything past `GETPARAM`
(`CONTEXT_INIT`, blobs, `MAP`, `EXECBUFFER`, fences: they need the host's renderer, and qemu has no KGSL); the pool
mapping of `0024` (no pool property without a renderer); an open from a user process (the sandbox's verdict, the
grant, the user client's method filter); the accelerator's destructor path; anything on the phone. The static
member `AGXAccelerator::superClass` keeps the parent's unslid link address (nothing read it in this boot).

### 5.2 iOS 16.5 without a Metal device: CoreImage's OpenGL ES fallback (fix/a56-ios16-faults, 2026-11-24)

**The fault (the Galaxy A56, OneiOS issue 73, boot of 2026-11-24 21:47, v0.1.24):** after the user turned Bold Text on
(Settings > Accessibility > Display & Text Size; iOS restarts SpringBoard for it), SpringBoard died at every start, 9
times: `trap kind 2 signal 11 far 0x0 esr 0x82000005 access 4; pc 0x0 lr 0x1c261c58c ... x0 0x0 x1 0xb71`, status 0xb.
Read in 20F66's `dyld_shared_cache_arm64` on the build laptop (`out/ios16-cache`; the shared region's slide 0x2db08000,
from the `oneios-srprot` lines' `vm_protect 0x203478000-0x208960000`, which is the `.27.dylddata` mapping
0x1d5970000 + 0x54e8000, slid; `oneios-tool sym --slide 0x2db08000`, `sym find`, `sym callers`, `ipsw dyld a2s`):

- lr = `CI::GLContext::init() + 0xcc`: `blr x8` with `x8` = the GL dispatch table's glDisable and `w1` = 0xb71
  (`GL_DEPTH_TEST`). The table comes from `GetMacroContext` -> `wrapGetMacroContext`, which zeroes 712 bytes and fills
  them only when `-[EAGLContext getMacroContextPrivate]` answers; there was no EAGL context, so the table stayed zero.
- How it got there: `-[CIContext initWithOptions:]` (0x19497ef1c unslid) makes a Metal context when
  `CIMetalCopyDefaultDevice` has a device, and otherwise calls `+[CIContext internalGLContextWithOptions:]`
  (0x1949bd62c), which tail-calls `internalContextWithEAGLContext:nil options:` -> `CI::GLContext(ShareContextInfo,
  ...)` -> `init`. `kCIContextUseSoftwareRenderer` (`software_renderer`) does not avoid it, `CIGLIsUsable` is
  `mov w0, #1` (`wrapGLIsUsable`), and iOS 16's CoreImage has no CPU renderer. The A56 has no Metal device on iOS
  16.5 (`oneios-adreno: no Metal accelerator ...`, gpu=2d) and no OpenGL ES driver of any kind.
- Who asked: with Bold Text, UIKit's styled images, `+[CUIShapeEffectStack sharedCIContext]` -> `contextWithOptions:`
  (the owner's iOSPlus10 port found the same fault on 20H392, its `docs/boldtext-crash.md`, with a whole backtrace:
  the same `CI::GLContext::init() + 204`). Any app that reaches a CIContext without Metal can die the same way.

**The fix:** a text fixup xnuhost adds for an image set of build 20F66 (`config::ios16_fixups`,
`runtime/xnuhost/src/config.rs`): `dyld_shared_cache_arm64.07,a162c,e30302aa88512490,000080d2c0035fd6`, the first two
instructions of `internalGLContextWithOptions:` (`mov x3, x2; adrp x8, ...`) become `mov x0, #0; ret`. The GL
fallback answers no context, `initWithOptions:` returns nil (its own path when the GL context is NULL), and CoreUI's
`_newFlattenedImageFromShapeCGImage:...` sends `render:toBitmap:...` to nil: the styled image is a blank bitmap instead
of a crash [I: read in the code, not seen]. A Metal device is taken before the fallback, so the A56's Metal plug-in
(docs/a56-gpu.md) is not affected when it is there, and no other caller of the fallback exists in the cache (`sym
callers`). `--set ios16-fixup=0` leaves it out (the A/B switch). The runtime alone: no image remake, no kernel.

**What it does not do:** draw. With Bold Text on, glyphs or symbols that UIKit styles through CoreUI may show blank
[I]. The full fix is a GL that works without a GPU or a Metal device: iOSPlus10's `userland/negronigl` (EAGL on
Mesa: freedreno, or softpipe on the CPU, with the GLI dispatch slots CoreImage reads) is that, written for 20H392
(its GLI table offsets are 20H392's, its route for apps untested on a phone there): a port to 20F66 and to the A56
(softpipe, or radeonsi with the Metal work) is a separate job, not done. iOSPlus10's other stop-gap, Bold Text kept
off in the root, is not taken: a fresh 20F66 Data store has the switch off already, and the user's own choice stays.
**The proof on the A56:** `ios16: 1 text fixup(s) added: ...` and `text fixups: 3 for /chosen text-fixups`, the kernel's
`text-fixup: dyld_shared_cache_arm64.07+0xa162c (8 bytes) applied`, and with Bold Text on no `trap ... pc 0x0 lr
0x1c261c58c` (the lr moves with the slide: `CI::GLContext::init + 0xcc`) and no `crashed: SpringBoard`.

**With the A56's OpenGL ES** ([a56-gpu.md](a56-gpu.md) 4a, 2026-11-25) the fixup is left out. That holds when xnuhost
picked the amdgpu renderer, found `OneiOSRadeonGL.bundle` in the same gpuaddon, and the guest's boot arguments say
`oneios-gpu-amd-gl=1` (`config::ios16_gl_driver`). The bundle answers CoreImage's EAGLContext: on radeonsi, or on
softpipe when radeonsi does not open in that process (every process but backboardd). So CoreImage draws Bold Text's
styled images instead of a blank bitmap: the full fix this section names. Its line is `ios16: CoreImage's GL fallback
fixup left out: oneios-gpu-amd-gl=1, OneiOSRadeonGL answers its EAGLContext`. A hand-written `oneios-gpu-amd-gl=1`
without the bundle keeps the fixup (the kernel would name a bundle that is not there). `oneios-gpu-amd-gl=0` in the
conf keeps it too. Test: `ios16_coreimage_fixup_is_left_out_only_with_the_a56_gl_driver`.

## 6. Original bring-up gaps

This is the November test backlog, not a list of tasks to run on a connected device.

1. **Anything on the phone.** Run `gpuctl` first; then `xnuhost --gpu 3d` with a kernel that has `0005` and
   `vgpu-selftest=1` in the boot arguments.
2. **The Metal user client in the kernel: linked and opened in the kernel on the PC** (section 5.1). Left: an open
   from a user process, and every call that needs the host's renderer. The seven kernel imports of the kexts on Metal's path
   that were on the panic stub are paired (2026-11-11, fable-prelink, `kernel/prelink/README.md`): IOGPUFamily's
   `thread_set_allocation_name`, `IOMemoryMap::wireRange` (also IOMobileGraphicsFamily's) and
   `IOSharedDataQueue::withEntries`; IOSurface's `IOMemoryDescriptor::ktraceEmitPhysicalSegments` and
   `IOMultiMemoryDescriptor::withDescriptors`; IOMobileGraphicsFamily's
   `IOFilterInterruptEventSource::filterInterruptEventSource` and `PEGetModelName`. Paired from the import order
   and the code; no caller has reached them in a boot yet. IOGPUFamily, IOSurface and IOMobileGraphicsFamily have
   no import on the stub now.
   NativeAdreno itself calls kext code only through the two bound stubs; the plug-in's
   IOSurface use and IOGPUFamily's own user clients can reach the others.
3. **The Metal plug-in running.** It is built and placed (section 7); nothing has loaded it. The kernel side publishes
   `MetalPluginName = NativeAdrenoMetal`, `MetalPluginClassName = NativeAdrenoMetalDevice`; the interface and the
   boot arguments are in section 5.1.
4. **Hosted mappings of the pool and of guest blobs.** The driver maps the pool with
   `IOMemoryDescriptor::withPhysicalAddress` and blobs into tasks; under the hosted pmap these are pages of the RAM
   memfd outside the kernel's window (the pool: allowed by `0024-gpu-pool.patch`) and ordinary pages (blobs). Not run.
5. **Zero-copy scanout**, EDID (refresh rate), cursor: not done; the display is one row copy per flush, by the helper
   (direct frames). A GPU blit would need a host Vulkan or KGSL path that imports a udmabuf; not done.
6. **`gpuctl` passing on the phone** with the VBO fix and the split (section 4.1): not run yet. Until it does,
   whether this KGSL binds several imported udmabufs in a row and runs commands from them is unproven.
