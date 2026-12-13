# Sampling a two-plane IOSurface in place (design, 2026-12-11; nothing built)

Status: a design and a test plan. No code. Statements marked **[read]** are read in the code or a log named beside
them; **[guess]** marks what is not checked. The work is the GPU runtime's (`userland/metal/rt`, the pinned
metal2vulkan and its patches); the numbers are the S25 Ultra's (zm115, zm118).

## 1. What is there now, and what it costs

A two-plane (YCbCr) Metal texture over an IOSurface (`YCBCR8_420_2P` 500, `RGB8_420_2P` 540 and their kin) is held
as an RGBA image of its own, which a compute pass fills from the surface's two planes (`ycbcr.rs`, rt patches 0011,
0048-0050, 0053, 0058; `docs/gpu.md` 5.1, 5.6). **[read]**

- Memory: one image a surface in each process that holds a texture of it. zm118: cameracaptured 22-27 images in
  323-413 MiB, backboardd 8-15 in 168-324 MiB. The ring and the narrower format (`docs/gpu.md` 5.6, built as
  `out/metal-mem3`, not booted) should bring that to about 150 and 45 MiB; this design brings it to 0 for the
  textures it covers.
- GPU time: one decode a new picture a process (cameracaptured `GV dy 300-450` a 10 s, the runtime's own command
  buffers `GA rt 800-1200 ms` of GPU a 10 s; backboardd decodes at every submission that samples one, as
  `oneios-camera-surface-copies` is cameracaptured's alone). **[read: zm118's rows; backboardd prints no GV row yet]**
- CPU: each decode is recorded on the submit thread (`GS ci 5-16 ms` a 10 s: small).

An iPhone holds no such image: its GPU samples the two planes.

## 2. Ways to do it

**A. `VkSamplerYcbcrConversion` over a `G8_B8R8_2PLANE_420_UNORM` image.** Rejected. The conversion is part of an
immutable sampler in the set layout; set 1 is one layout for every pipeline, with a sampled-image array of 65,536
elements and separate sampler arrays that programs index at run time (`external/metal2vulkan/docs/RESOURCE-ID.md`,
"The arrays"). **[read]** A combined immutable sampler cannot sit in those arrays, and Metal's answers (section 3)
are not Vulkan's conversion in any case: its chroma filter, rounding and clamp are its own.

**B. Two plane views and the conversion in the translated shader, as a slot variant.** Chosen. The translator
already does this for another family: an extended-range texture (`BGR10_XR` and its kin) is an integer image of the
raw texels, and the shader of a slot bound to one fetches the taps and decodes and filters them itself
(`crates/metal2vulkan/src/lower/sampler/extended.rs`, `LoweringInputs::extended_range`; the variant is chosen by
the texture bound to the slot). **[read: the module's header; how the runtime picks the variant at a draw is not
read line by line]** A two-plane texture becomes the same kind of thing: a slot whose texture is two-plane takes a
variant that reads plane 0 and plane 1 and computes the texel.

**C. A branch at run time on the texture's word.** The high word of a `gpuResourceID` holds the pixel format (bits
16-31, `metal/resource_word.rs`) **[read]**, so every sample site could test it and take the two-plane path with
no variant. It reaches argument-buffer textures, which B does not, but it puts a test and a second path into every
sample of every shader. Kept as the follow-up for argument buffers only if B's fallback (section 4.5) shows up in
the rows.

## 3. What the shader has to compute

Metal's texels are measured and written down in `crates/metal2vulkan/src/bind/ycbcr_convert.rs` (an M4 under macOS
27.0.1) **[read]**; the compute decode implements them, and the variant must give the same values:

- Luma: the code at the texel. Chroma: the four nearest chroma texels weighted 9/3/3/1 (the nearer column and row 3,
  the farther 1), `C = (S + 8) >> 4`; 4:2:2 and 4:4:4 their own rules.
- Code formats (540 and kin): red `Cr`, green `Y`, blue `Cb`, each `code / (2^b - 1)`, alpha 1. No matrix.
- Converted formats (500 and kin): fixed point, `v = clamp((L + kb Cb' + kr Cr' + 2048) >> 12, 0, 2048)`, each
  channel `v / 2048`, with the luma term by the surface's range ('420v' or '420f') and `(kb, kr)` by the format's
  matrix.
- `_sRGB` twins: the same sum through the curve's knots on the grid of 1/8192.

A **read or a nearest sample** is one luma fetch and four chroma fetches (`texelFetch` on an `R8` and an `RG8`
view) and integer arithmetic: exact, bit for bit, as the decode is. A **linear sample** in Metal blends four such
texels (the extended-range module's header has Metal's footprint and weights: the position quantized to 1/256 of a
texel, each tap addressed on its own). Two forms:

- Exact: four texels computed as above and blended: 4 luma and up to 16 chroma fetches (9 distinct). The
  extended-range path already pays four fetches and a blend a sample.
- Fast: one filtered luma sample and one filtered chroma sample (the device's bilinear filter on each plane), then
  the matrix in float. The chroma weights of a bilinear sample at the luma texel's centre are the 9/3/3/1 of
  Metal's rule, so at texel centres it differs only by the rounding to a code (at most half a code of chroma) and
  the float matrix; between centres it filters chroma once where Metal's result is a blend of four filtered
  values, which is the same linear function of the chroma plane away from the plane's edge (a bilinear blend of
  bilinear samples of one plane at four points is the bilinear sample at their blend only where the four lie in
  one chroma cell; across a cell's edge it is not). **[guess: the size of that difference; the test in section 6
  measures it]**

The plan is the exact form first (it is the one a test can hold to the old path bit for bit), and the fast form
as a second switch once the phone says what the exact one costs a frame.

## 4. The parts

### 4.1 The planes as images (runtime)

rt patch 0057 already lays a texture over one plane of a host import in place on Turnip (a linear image bound in
the import, no image memory, no copy): an `R8Unorm` over plane 0 and an `RG8Unorm` over plane 1. **[read; zm118:
`host_in_place=1` active]** A two-plane texture of the new kind is those two images and no RGBA image. Where a
plane does not lie in place (a pitch Turnip does not take, a device that is not Turnip), the texture stays on the
old path: the variant is never chosen for it.

### 4.2 Where the second plane's element goes

A texture has one index, and element `i` of binding 0 is its image. **[read: RESOURCE-ID.md]** The chroma plane
needs an element a shader can find from `i` with no table: a second sampled-image array, a new binding of set 1
with the same count, whose element `i` is the chroma view of texture `i` and null for every other texture. The ID
and its word do not change, so nothing written into an argument buffer moves. Cost: one more 65,536-element
partially bound array in the layout. **[guess: that Turnip takes a set of that size; its limits are not read]**

### 4.3 The variant (translator)

A slot's lowering inputs gain a two-plane class beside `extended_range`: the format's codes (`YCbCrCodes`: bits,
subsampling, packed), its output (codes, converted, sRGB), its matrix and the surface's range. The range is the
surface's ('420v' against '420f'), not the format's, so it is either a part of the variant's key or a push
constant of the slot; a push field is the cheaper (one variant for both ranges). The emitted code: the fetches of
4.2's two arrays, section 3's arithmetic (the compute shader's, `ycbcr.rs`, is the reference to lift it from), then
the sample's own tail (swizzle, the result type's conversion). Everything the sample lowering does for a texture
of the held format today stays on the old path, so a function the variant does not cover (a gather, a bicubic or
anisotropic sample, a compare) refuses the variant and the slot falls back.

Scope: `crates/metal2vulkan/src/lower/texture` and `lower/sampler` are about 11 thousand lines **[read: `wc`]**;
the extended-range module is the template, about 1,400 lines with its tests. **[guess: 1,500-2,500 lines new,
most of it the exact linear form and tests]**

### 4.4 Choosing the variant at a draw (runtime)

A pipeline's variant is made for the classes of the textures bound to its slots, as for an extended-range one.
A two-plane texture bound to a slot of a pipeline whose function has no two-plane variant (refused in 4.3) takes
the fallback of 4.5. First use of a variant is a pipeline make: on the phone it must be made ahead (the existing
ahead-of-time path) or the first preview frame waits for it. **[guess: how the ahead-of-time path keys variants]**

### 4.5 What stays on the converted image

- A render target of a two-plane format (CMCapture renders into '420f' surfaces): the pass draws RGBA and the copy
  back encodes the planes, as now. Only sampled textures go direct.
- A blit from or to one, `getBytes`, `replaceRegion`.
- A texture bound through an argument buffer (a run-time ID), until way C.
- A view with another conversion than its parent's is a variant of its own (its format is in its word and its
  class); a view of levels or slices does not exist for these formats.

The fallback is the bridge's ring (`docs/gpu.md` 5.6) at a count of 1 or 2: the converted image is made at the use
that needs it and let go after, so a process that only samples its surfaces through slots holds none.

### 4.6 The switch

`oneios-ycbcr-direct=1` (a boot word, `METAL2VULKAN_YCBCR_DIRECT=1`, `DeviceOptions::ycbcr_direct`), off by
default and on no row until an A/B on the phone; with it off, nothing changes. The rollback is the word at 0.

## 5. Order of work

1. Runtime: the chroma array (4.2) and a two-plane texture as two in-place plane images, with the old image made
   on demand (4.5). Test: every existing two-plane test passes with the option on and no variant yet (all uses fall
   back).
2. Translator: the variant for a read and a nearest sample of the 8-bit 4:2:0 formats (500, 501, 540), exact.
3. The exact linear sample.
4. The runtime's choice at a draw and the ahead-of-time make; `abi_smoke`.
5. 4:2:2, 4:4:4, the 10-bit and packed formats, the `_sRGB` twins.
6. Phone A/B. Then the fast linear form under its own word, if the exact one's cost shows.

Steps 1-4 are the least that helps the Camera's preview (cameracaptured samples '420f' as 540, backboardd as
500). **[guess: 3-5 working sessions for 1-4; 5 is as much again]**

## 6. The test plan (lavapipe and Intel ANV on the PC, then the phone)

All on the PC first; none needs Turnip, except that lavapipe and ANV must lay a plane texture over a host import in
place for the test to take the new path at all (the in-place test of rt 0057 passes on both).

- **The comparison test** (runtime, device test, `--cfg m2v_cpu_icd` and `--cfg m2v_gpu`): for each format, range
  and matrix, a surface of every luma code and random chroma (as rt 0058's test makes its planes); a
  fragment function that reads, and one that samples nearest, every texel through a slot into an `RGBA16Float`
  target, with the option off and on. Pass: the two targets are equal bit for bit (both are Metal's rule in
  integer arithmetic). The bound asked for this work, a largest channel error of 1/255, is the test's hard limit;
  the aim is 0.
- **The linear comparison**: 4,096 random positions a format (the extended-range module's count), each address
  mode, with the option off and on. Exact form: equal within one step of the grid (1/2048), as the blend's
  arithmetic is the device's on both sides. Fast form: the largest error printed and held under 1/255 away from
  chroma edges; the worst case (alternating chroma columns) printed and judged, not assumed.
- **Fallbacks**: a render target, a blit, `getBytes`, an argument-buffer bind and a view of another conversion
  each give the old path's bytes with the option on, and the converted-images gauge returns to 0 after.
- **`abi_smoke`**: its two-plane section and the ring check with `METAL2VULKAN_YCBCR_DIRECT=1`, plus a draw that
  samples a 4 x 4 '420v' surface through a slot and reads the target back.
- **Translator unit tests**: the variant's SPIR-V validates (`spirv-val`) for each format class, and a function
  the variant refuses is refused with its reason.
- **The phone**, as an A/B of one word: `OneiOS rt switches: ... ycbcr_direct=1`; `GM cv 0/0M` in backboardd while
  the Camera shows its preview and at most the fallbacks' in cameracaptured; `GV dy` near 0 (no decodes) and
  `GA rt` down by the decodes' GPU time; `frame:` lines' GPU part no longer than before (the exact linear form
  costs fetches in the fragment shader: this line says how much); the preview's colours side by side with the
  word off (a screenshot each); the lens switch lines and `Metal allocations meanwhile` no worse.

## 7. Risks

- The first use of a variant makes a pipeline on the frame's thread unless it is made ahead (4.4).
- A set layout with a second 65,536-element array on Turnip (4.2).
- The exact linear form's cost on the Adreno 830 at 2304x1650: up to 20 fetches a sample against 1. The fast form
  exists for this, at a small colour difference at chroma edges.
- CoreImage and CMCapture bind most textures through slots **[guess]**; if the preview's are in argument buffers,
  the rows will show the fallback's images and way C is needed.
- Two paths for one texture kind for as long as the fallbacks exist: every later YCbCr fix has to hold on both.
