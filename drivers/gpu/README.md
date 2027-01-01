# GPU

See [graphics diagnostics](../../docs/gpu.md) for the active engine. The hosted kernel side is UniXNU-droidvm's virtio-gpu 3D transport and NativeAdreno's user
client (unchanged); the host side is the 3D half of `runtime/xnuhost/src/virtio_gpu.rs` with virglrenderer's
`drm2kgsl` on `/dev/kgsl-3d0` (`docs/references.md` section 1, `docs/hardware.md` section 2).
