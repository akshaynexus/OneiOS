# Native source selection

[CLI reference](../README.md) · [Build targets](ikernel.md)

## Native iDroid and Metal source selection

`oneios-tool build ikernel ref`, the `fwprep --fwprep-ref` target and upstream guest
helpers use [iDroid 3d85d8fe](https://github.com/tiann/iDroid/commit/3d85d8fed41edc7f99511dcf7dd9962d912ae1be).
See the [port tracker](../../../idroid_todo.md) and [overlay mapping](../../../runtime/ikernel-gpuhost/patches/metal2vulkan-base/README.md).

1. The builder searches `IDROID_REF`, `external/ikernel-oneios`, `out/ref/idroid` and
   `out/ikernel-cache/idroid.git`. It fetches missing revisions and archives exact commits.
   Only `--src DIR` reads working files. To refresh a clean submodule, run
   `git submodule sync -- external/ikernel-oneios` then
   `git submodule update --init --checkout -- external/ikernel-oneios`.
2. GPU and guest builds share the source tree. The [GPU lock and manifests](../../../docs/port-handoff/gpu-patches.md)
   reject missing, linked, duplicate, case-colliding and unlisted patches before modifying sources.
   Each upstream series precedes [GPU host patches](../../../runtime/ikernel-gpuhost/patches)
   and [userland patches](../../../userland/metal/ikernel-patches).
3. In `tools/oneios-tool`, `cargo test --locked -p oneios-tool metal_ikernel_patches_carry_cc_widget_and_clock_fixes`
   checks the ordered userland Metal2Vulkan and Reims patches, including feedback layout,
   in-place XR channel order and submission tracking across device reuse.

| After `oneios-tool build ikernel` | Source and output |
| --- | --- |
| `gpu --gpu-parts sources` | Replays all five series, including PanVK. This leaves driver selection unchanged. |
| `gpu --gpu-parts lib` | [Reims 54088c08, its compiler and Metal2Vulkan 9d1c797c](../../../docs/references.md#native-runtime-reference-pin). Locked builds use NDK binutils and 16 KiB jemalloc pages. Both guest bundle builds include the new pass and command units and key OpenGL variants to the four lowering sources. |
| `gpu --gpu-parts driver` | Links the Vulkan shim and adapter. Standalone `host` or `record` refreshes matching headers and library through Cargo. |
| `guest --guest-parts tests` | Linux xtool builds `metaltri`, `metalsurf`, `metalblur`, `metalfetch`, `metalroute`, `metalxr`, `metalphoto` and `metalmoon` with embedded MSL for guest compilation. `IOS_METALLIB=FILE` selects a prebuilt library. Signed `metalrecord` links Metal, IOSurface and CoreVideo. Network and pipe ABI tests supply Darwin 27 declarations for older SDKs. |

The camera unit leaves encoder registration to VideoToolbox and installs no Android-panel
encoder plug-in. Rust `fwprep registry -root DIR [DEVICETREE]` checks the registry and stamp
and can rebuild a corrupt registry. Supply the tree if the retained copy fails.
See [cache, slide and DeviceTree checks](../../../docs/port-handoff/fwprep.md).
