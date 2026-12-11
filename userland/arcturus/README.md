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

The Adreno 750 tile-geometry patch applies to the exact upstream revision
below. It does not enable A750 on the phone or pass the A750 ID off as
A635. The 96-pixel horizontal granularity cannot use power-of-two
rounding. The existing A635 path remains the default upstream path.

Remaining before staging:

- Implement BO allocation, IOSurface ownership/import, mapping and
  retirement per context; bind submissions to the existing tunnel and
  return its real fence results.
- Finish FD750 shader compiler selection and chip-specific PM4, including
  CCU/cache transitions, A7xx state, and format/compression handling;
  isolate compiled shader caches by chip and compiler.
- Build and register a separate experimental guest plug-in for 24B156.
  Keep the current Metal bundle as the rollback path. Confirm the new
  plug-in paints frames before comparing app-switch and scrolling frame
  times, case temperature, and SoC temperature at native resolution.

[arc]: https://github.com/oosexgang/hakios-xnu-kernel/tree/81aa0e7c76d9a6ff1242a58c4d3dc1709766fe8e/graphics/arcturus
