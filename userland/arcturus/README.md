# Arcturus on the Galaxy S24 Ultra (work in progress)

This is the start of a second Metal backend for SM8650/Adreno 750. It does
not alter the shipping renderer or produce a phone bundle. Do not stage it
on a handset yet.

The upstream [HakiOS Arcturus engine][arc] compiles Metal shaders via
AIR/NIR/ir3 and emits Adreno PM4 directly. It uses Mesa's compiler, not
Turnip's Vulkan renderer. HakiOS's `HakiosGPU` service owns a native GPU;
on OneiOS, Android already owns it. Port the service's semantics to
OneiOS's existing per-context virtio-GPU tunnel rather than binding a
second driver or accessing GPU registers from hosted XNU.

The native-context submit encoder translates Arcturus's in-process MSM
records to the existing `GEM_SUBMIT` format. It preserves resource
read/write dependencies separately from the executed command buffers,
resolves handles inside the current context, and bounds the command
ranges and total packet size. No kernel hooks or host policy changes are
required by the encoder.

The standalone connection layer opens the existing IOKit user client and
implements native-context creation, owned and imported blobs, CPU mapping,
resource close, fenced execution, and fence waits. It preserves distinct
guest handles, host resource IDs and 64-bit returned fences. An ambiguous
allocation or submit stops the connection rather than allowing callers to
reuse addresses or release a surface as if the submission never ran. The
connection also checks the native-context async error counter after a fence retires.
A rejected draw cannot appear as a successful one. The protocol regression uses a fake link; the IOKit implementation is not yet
linked into an iOS target.

The native-context control mailbox queries the real per-context GPU VA
aperture and opens/closes submit queues. It checks reply sizes, sequence
numbers and errors before using results; a late or malformed reply makes
the connection unusable instead of reusing a potentially busy mailbox.

The owned-buffer table reserves aligned space inside the reported aperture,
maps buffers on demand and tracks host fence tokens by submit queue. A
buffer address is not reused until the native context is drained and its
close is acknowledged: the pinned guest driver can defer even an unused
buffer's close while unrelated work is outstanding. This first version
chooses correctness over close latency. The standalone Transport dispatches
owned-buffer operations to this table. With its explicit Darwin provider,
it can describe and import already-accessible packed BGRA IOSurfaces. The
provider retains the object and its use count until the buffer is released,
and refuses layouts that would need rounding outside the allocation. A
failed import retains the surface until connection teardown. The provider
is not linked into an iOS target yet.

Submitting a shared surface still fails explicitly. The pinned tunnel's
[existing surface-use protocol][tunnel] can acknowledge a ticket even when
its table ran out of slots, and its writer-wait reply does not distinguish
completion from timeout. Do not treat that acknowledgment as ordering.
The stock engine factory is unchanged.

A separate, unapplied patch against the pinned Droid-VM guest source
adds an opt-in V2 ticket operation. It validates all records before
registering any, rejects batch overflow, checks ticket ownership, and
reports a timeout instead of saying the writer completed. The standalone
client checks for the V2 reply before using it; V1 clients keep their
existing behavior. This is not a kernel build or a policy change. Do not
enable mixed-client shared rendering on the strength of V2 alone:
legacy writers do not necessarily honor strict readers, and CPU
IOSurface locking still uses the existing V1 trap behavior. The resource
table now binds each isolated strict ticket to its actual queue fence. It
abandons tickets on pre-submit failure and retains the ticket and imported
surface after a timeout or an ambiguous host submit. This path is exercised
with a fake link only; the production transport still refuses shared-surface
submissions and does not supply the ticket client.

After applying `0003-droidvm-surface-ticket-v2.patch` at the root of the
[pinned Droid-VM guest source][guest], the host harness can check the actual
patched handlers with stub locks:

```sh
oneios-tool build guest arcturus --guest-source /path/to/UniXNU-droidvm/package/DroidVMVirtioGpu3D.cpp
```

The Adreno 750 tile-geometry patch applies to the exact upstream revision
below. It does not enable A750 on the phone or pass the A750 ID off as
A635. The 96-pixel horizontal granularity cannot use power-of-two
rounding. The second patch adds independently tested A7xx cache events,
render-thread selection, and render-completion packet encoders, based on
the [pinned Mesa event table][events]. They are not yet called by the
renderer. The existing A635 path remains the default upstream path.

`0004-fd750-host-compiler.patch` selects the native FD750 IR3 row
(`0x43051401`, as listed in the [pinned Mesa device table][mesa-devices])
for a separate host-only compiler test. It separates cached stages and
kernels from A635 builds, and the native live-device entry point refuses
this compiler-only build. It does not select a renderer or change the
shipping plug-in.

Apply patches 0001, 0002 and 0004 to the pinned [Arcturus source][arc], then
run from `graphics/arcturus` with HakiOS's patched Mesa 25.0.7 host build and
`llvm-as` available:

```sh
make test-fd750-compiler MESA=1 MESA_SRC=/path/to/patched/mesa MESA_BUILD=/path/to/build
```

The test compiles synthetic compute, vertex and fragment shaders, links the
graphics stages and verifies cached shader bytes in an isolated directory.
It issues no GPU submits.

`0005-fd750-sysmem-pass-boundaries.patch` adds FD750-only sysmem pass
begin/end encoders. The begin selects the render thread, cleans the CCUs
before invalidating them, and programs the FD750 cache layout. The end
cleans render writes before emitting a diagnostic completion word;
the host queue fence still owns resource lifetime. The caller must set
up FD750 static and vertex-attribute state first. This is not a complete
draw path and neither encoder is called by the shipping plug-in. Apply
after 0004 and run `make test` for exact packet order and the unchanged
A635 render suite.

Remaining before staging:

- Compile and test the V2 ticket patch and IOSurface provider on the
  actual guest. Verify all writers, readers and CPU locks honor the same
  strict protocol before connecting the transport to the engine factory.
- Connect FD750 shader compilation to the compatible renderer and finish
  chip-specific PM4, including integration of the sysmem boundaries, A7xx draw state, and
  format/compression handling. Keep caches isolated by chip and compiler.
- Build and register a separate experimental guest plug-in for 24B156.
  Keep the current Metal bundle as the rollback path. Confirm the new
  plug-in paints frames before comparing app-switch and scrolling frame
  times, case temperature, and SoC temperature at native resolution.

[arc]: https://github.com/oosexgang/hakios-xnu-kernel/tree/81aa0e7c76d9a6ff1242a58c4d3dc1709766fe8e/graphics/arcturus
[events]: https://github.com/Droid-VM/mesa/blob/cecc0e96d7193c72356a31abb0cc589e4fc0415e/src/freedreno/common/freedreno_gpu_event.h
[tunnel]: https://github.com/Droid-VM/UniXNU-droidvm/blob/f9121cdc629d64cbd148980cdeef1f069c7f0068/package/DroidVMVirtioGpu3D.cpp#L958-L1018
[guest]: https://github.com/Droid-VM/UniXNU-droidvm/tree/f9121cdc629d64cbd148980cdeef1f069c7f0068
[mesa-devices]: https://github.com/Droid-VM/mesa/blob/cecc0e96d7193c72356a31abb0cc589e4fc0415e/src/freedreno/common/freedreno_devices.py#L1228-L1231
