# Metal2Vulkan rendering overlays for iKernel

<a id="metal2vulkan-overlays-for-ikernel"></a>

The [GPU builder](../../../../tools/oneios-tool/crates/oneios-tool/src/build_ikernel_gpu.rs)
applies these mail patches in filename order after the
[iDroid manifest and runtime overlays](../../../../runtime/ikernel-gpuhost/patches/metal2vulkan-base/README.md).
Each patch contributes to the source stamp and stays a separate commit.

At iDroid `3d85d8fe` (following `6f3c0a6f`), scoped barriers replace 0002 and upstream range tracking
replaces 0004. Patch 0003 uses the new pass and feedback layout tracking. Patch
0005 preserves read access for swizzled texture buffers with unspecified usage.
Patch 0006 preserves GENERAL through clears until a feedback read.
Upstream replaced 0007. 0008 resets submission history on Vulkan device handle
reuse. Later patches 0009–0013 address XR channel order, unused texture checks,
repeated inputs, ordered subpasses and linear BGRA copies.

The [macOS replay](https://github.com/akshaynexus/OneiOS/blob/4e0c38219f1709bcfb8823f015e35b182bde7372/userland/metal/ikernel-patches/metal2vulkan/README.md) passed offline `metal2vulkan-runtime` checks,
all three `texture_barrier` tests and 438 library tests (2 ignored).
Compare [device results](../../../../docs/gpu-measurements.md) separately.
