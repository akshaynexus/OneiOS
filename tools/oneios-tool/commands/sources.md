# Native source selection

[CLI reference](../README.md)

Check the source pin and patch order for the build you are reproducing.

## Native iDroid and Metal source selection

Rust `fwprep registry -root DIR [DEVICETREE]` checks both the registry and its stamp.
Supply the tree if the retained copy cannot restore a corrupt registry.
[Firmware preparation](../../../docs/port-handoff/fwprep.md) covers cache invalidation and the
slide and DeviceTree checks.

`oneios-tool build ikernel ref`, `fwprep --fwprep-ref` and the upstream guest helpers
use [iDroid 1a7bdada](https://github.com/tiann/iDroid/commit/1a7bdada05131e92e64c99215f5cbeb6381c6528).
From this workspace, `cargo test --locked -p oneios-tool metal_ikernel_patches_carry_cc_widget_and_clock_fixes`
checks all eight userland Metal2Vulkan patches in order, including feedback layout,
XR in-place channel order and submission tracking across device reuse.
The [port ledger](../../../docs/port-handoff/idroid-1a7bdada.md) tracks older overlays now covered upstream.
For `build ikernel guest --guest-parts tests` the Linux xtool SDK builds
`metaltri`, `metalsurf`, `metalblur`, `metalfetch`, `metalroute`, `metalxr`, `metalphoto` and `metalmoon` with embedded MSL for runtime
compilation by guest Metal. `IOS_METALLIB=FILE` supplies a prebuilt library instead.
The signed `metalrecord` test links Metal, IOSurface and CoreVideo. The network and
pipe ABI programs build from the same pin, with Darwin 27 declarations supplied for
older SDKs. The camera unit leaves video encoder registration to OneiOS's existing
VideoToolbox service. It does not install an Android-panel encoder plug-in.

The builder looks for each commit in `IDROID_REF`, `external/ikernel-oneios`,
`out/ref/idroid` and the bare cache under `out/ikernel-cache`. It fetches missing
revisions and archives the exact commits. For an existing clone, run
`git submodule sync -- external/ikernel-oneios` followed by
`git submodule update --init --checkout -- external/ikernel-oneios`.
Only `--src DIR` uses files from a working tree. The GPU target reads
[iDroid's lock and ordered manifests](../../../docs/port-handoff/gpu-patches.md)
from the same tree as the guest build. It validates all manifests before touching
a source checkout. Missing, linked, duplicate, case-colliding and unlisted patches
fail validation.

`oneios-tool build ikernel gpu --gpu-parts lib` builds Reims `3b899cbd` and its
compiler with Metal2Vulkan `2d78d33a`. Both builds use `--locked`, the NDK binutils and
a 16 KiB jemalloc page size. The iOS and macOS bundles include the MPS caller.
Each upstream series runs first, followed by
the numbered [GPU host patches](../../../runtime/ikernel-gpuhost/patches) and then
the [userland patches](../../../userland/metal/ikernel-patches). The `driver` part links
the Vulkan shim and adapter together. A standalone `host` or `record` build refreshes
the matching headers and library through Cargo. See [the reference pins](../../../docs/references.md#native-runtime-reference-pin)
for the other GPU sources.
