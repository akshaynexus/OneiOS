// SPDX-License-Identifier: MIT
//
// OneiOS: each Metal client's command pools and GPU memory on its kernel text line, lasting lines, and the idle trim of
// Turnip's cache of freed BOs. Appended to the Metal plug-in's NativeAdrenoMetalPlugin.mm by userland/metal/build.sh
// (stage), as DisplayWide.inc is; `oneios-tool ios metal-stage-edit` declares oneios_gpu_pool_row_start near the top of
// the file and calls it where a process gets its device (the render server's path and a client's).
//
// Why (2026-11-23, sessions s1824 and s2023): backboardd held 2,600-3,400 GPU blobs under 1 MiB, 1,400 of them under
// 16 KiB, growing by 200-600 in each 10 s an app opened, freed only at a memory pressure rise. Those are Turnip's command
// stream BOs that metal2vulkan's spare command pools keep (userland/metal/m2v-spare-command-pools.patch, docs/gpu.md
// "Who keeps a blob"). This line says how many command buffers the process's pools hold and how many the runtime let
// go, so the next boot shows whether the patch bounds them:
//   oneios-gpu-text: backboardd[64] CP 9/120 cut +2/80 idle +1/12 tuc 11M
// CP live pools / command buffers made from them; cut: pools released since the last row for holding past their recent
// use, with their command buffers; idle: pools the idle trim released, with theirs; tuc: Turnip's cache of freed BOs now.
// Every 60 s, only when the command buffers moved by 32 or more since the last row, or a pool went: the kernel prints at
// most 2000 text rows a boot (0039), and a quiet process sends none. Each row is about 60 marker calls, once a minute.
//
// The GPU memory row (2026-11-23, session mac-int): backboardd's 917 MiB and WebKit's GPU process's 475 MiB of own GPU
// blobs were mostly 5-18 blobs of 32 MiB and more each, and nothing said whether they were pooled blocks with little
// placed in them, dedicated images, or spares of images gone. metal2vulkan's census (userland/metal/m2v-idle-memory.patch,
// m2v_memory_census, as of its last idle trim, every 2 s) says it:
//   oneios-gpu-text: backboardd[64] GM p 7/448M u 210M e 2/128M d 11/400M cv 3/150M t 9 sh 0M bo -78M tuc 78M
// p: pooled blocks with a placement / their MiB; u: the MiB placed in them; e: kept empty pooled blocks / MiB; d: dedicated
// blocks / MiB (a placement past half a block, an image apart); cv: the images metal2vulkan-rt converts a texture over a
// buffer into and back / MiB (2026-12-10: a two-plane YCbCr surface's texture is an RGBA16Float image of the surface's
// whole size, 8 bytes a pixel, rt patch 0011; an extended-range one's, 0012; counted by rt patch 0048; the old runtime's
// spare dedicated image blocks, "s", were always 0 on rt; 2026-12-10, rt patch 0049, where its boot words are on (the S25 Ultra's host row): the textures over one surface
// with the same planes, format and usage share one image, and a code format's image is RGBA8 or RGB10A2, half the bytes);
// t: the textures over those images (views not among them), so t against cv's count says how many textures share each
// image, and a t that grows while cv stays says textures are not released; sh: the MiB of rt's attachment shadows; bo: MiB of Turnip's cached BOs the idle trim gave back since the last row; tuc:
// Turnip's cache of freed BOs now, as on the CP row (2026-11-29: on rt m2v_command_pool_census gives 0 words, so no CP
// row was ever sent and tuc was nowhere). Every 60 s, only when a figure, tuc among them, moved by 8 MiB or more (or the
// trim gave some back). streamText sends 63 characters at most: a row longer than that (figures of 4-5 digits) goes as
// two, "GM p .. u .. e .. d .." and "GM cv .. t .. sh .. bo .. tuc ..", so the tail is never cut.
//
// The two-plane YCbCr images' row (rt 0050, zm51: cv and t rose together, 24 then 87, and nothing said why), after each GM
// row where the bridge gives 21 words:
//   oneios-gpu-text: cameracaptured[60] GY cv 87 s 87 t 87 h 87 f 12
// cv: the two-plane converted images over named surfaces; s: the surfaces under them, each once (by IOSurface ID): s ==
// cv is one image to a surface (all the sharing there can be), s < cv images that did not share a surface; t: the
// textures over the converted images (the GM row's t); h: those textures the process still holds (made, not released), so
// t > h is released textures still in rt's work; f: the images freed since the process opened its device, so an f that
// does not move while cv grows is images that are never freed (their textures kept by their owner).
// With the two-plane textures' ring (oneios-ycbcr-ring=N, the rt bridge's texture.rs: only the N most recently used
// surfaces keep their converted image), where the bridge gives 24 words and the ring has let an image go:
//   oneios-gpu-text: cameracaptured[60] GY ring pk 5210 rm 5190 tb 12
// pk: the times a texture's image was let go; rm: the times one was made again at a later use (and decoded again, as a
// new texture's is); tb: the times one was taken back before it went (a command buffer made earlier still used it). cv
// then stays near N, and rm near the frames shown is one image made a frame, the ring's cost.
//
// The GPU memory kinds rows (2026-12-10, zm47: cameracaptured's GM p 14/1069M u 1061M, and nothing said what the 1069 MiB
// were), with each GM row where the bridge has m2v_memory_kinds (rt bridge, userland/metal/rt/bridge/src/abi/device.rs):
//   oneios-gpu-text: cameracaptured[60] GH heap 9/272M used 180M top 64/12 64/3 32/32
//   oneios-gpu-text: cameracaptured[60] GH tex 380M pbuf 96M sbuf 40M
//   oneios-gpu-text: cameracaptured[60] GH top p n 14 r 96M   (the biggest heap, where it is 32 MiB or more: a
//     automatic or p placement, whose resources lie at offsets the program names and used counts none of; n the
//     resources made in it and not yet gone; r the MiB up to the furthest end of any resource ever made in it. zm122:
//     the 260 MiB heap held its block through each photograph with "top 260/0", and no row said why)
// heap: the process's live MTLHeaps / the MiB they hold (each takes its whole size at its making, whatever is placed in it;
// with oneios-heap-lazy=1 at its first placement and until 2 s after its last resource went, so a heap nothing is placed in
// holds none and the MiB can be under the biggest heap's size); used:
// the MiB placed in them; top: the three biggest heaps' MiB size/placed; tex: the MiB of textures in rt's texture blocks
// (the converted images, cv, among them); pbuf/sbuf: the MiB of Private and Shared buffers (a buffer placed in a heap
// counts again). Labels are not known to the bridge (the frontend keeps them), so the rows name kinds and sizes.
//
// The texture kinds rows (2026-12-11, zm118: backboardd's GH tex 194-196M with no camera running, 217-272M beside the
// converted images with one, and nothing said what those textures were), after the GH rows where the bridge has
// m2v_texture_kinds (rt bridge, device.rs; the handles counted in texture.rs):
//   oneios-gpu-text: backboardd[62] GK rt 14/120M tx 420/61M ob 30/75M hp 0/0M yc 8
//   oneios-gpu-text: backboardd[62] GK vw 12 big 6/96M co 9 sh 2/34M hd 240M sp 16M
// Each n/MiB is the live texture handles of a kind and their bytes by their descriptors: rt textures of their own memory
// that are render targets, tx those that are none, ob textures over a buffer or one plane of a surface (in place, where
// they hold nothing, or an image of their own: co counts those images), hp textures placed in heaps; vw views, yc
// two-plane textures over surfaces (their images are the GM row's cv); big, of rt and tx, those of 8 MiB and more; sh
// the shadows of attachments a pass reads / their MiB; hd the MiB of the texture blocks held (GH tex is what is placed
// in them: the difference is room in blocks partly used), sp of those the blocks under a quarter placed.
//
// The memoryless row (2026-12-13, spike1: backboardd's GPU memory 485 -> 965 MiB for 10 s at app switches, Core
// Animation's memoryless attachments each a Private texture), from m2v_memoryless_counts (rt bridge, device.rs):
//   oneios-gpu-text: backboardd[62] GL ml 26/416M in 3/48M made 812 shared 790 lanes+ 1 kept 0
// ml: the live memoryless textures / the MiB they would hold each on its own (as before the lanes); in: the images they
// share (texture.rs Lanes: one per descriptor, one more for a pass naming two of a descriptor) / their MiB; made, shared:
// the textures made since the start and those that took images already there; lanes+: the images made for a pass
// naming two; kept: attachments that load or store a memoryless texture (Metal allows neither). Only with
// oneios-memoryless-shared=1: off by default on every device, no row, every memoryless texture a Private one of its
// own (rt, tx).
//
// The copied textures' rows (2026-12-11, zm118: with oneios-surface-in-place=1 cameracaptured still copied 110-780
// plane textures in and 650-800 back a 10 s, GV dp and GT cp, and nothing said which or why), with each GM row, each
// kind of texture over a buffer that rt holds as an image of its own once, as it is first copied (m2v_over_kinds, rt's
// over_copy_kinds), at most 4 a row time and 40 a process:
//   oneios-gpu-text: cameracaptured[60] GO host f10 2304x1650 u4
//   oneios-gpu-text: cameracaptured[60] GO reach f30 1152x825 u5
// The cause (host: a host import that does not lie in place, a render target at oneios-surface-in-place=1 among them;
// reach: a render target whose rows Turnip rounds past its plane; pitch, align, imgmem: the import's layout; the
// others are not this device's; a two-plane texture's converted image lists as linear under the format it is held
// in), the Metal pixel format, the size and the MTLTextureUsage bits (1 read, 2 write, 4 render target, 16 view).
//
// The render pass row, every 5 minutes where render encoders ended (the same census, its last four words): on a tiler
// each render pass instance loads and stores its attachments' tiles, so a pass split into several costs a store and a
// load per split. metal2vulkan makes one Vulkan render pass per Metal render encoder and splits it only where Metal's
// order needs it (render.rs, "Instances"); this row says how often that happens on the phone:
//   oneios-gpu-text: backboardd[64] RP enc +36000 inst +36100 split +100 barrier +0
// enc: render encoders ended; inst: their render pass instances begun; split: the splits of their passes (inst - enc is
// about split, plus resolve-only instances); barrier: the splits at a memory barrier of the program's.
//
// The idle trim of Turnip's BO cache (userland/metal/turnip-idle-bo-cache.patch): every 30 s, the cached BOs no allocation
// took for 30 s go back to the host (tu_darwin_bo_cache_trim_idle). The cache went back only past its budgets (96 + 16
// MiB in the render server, 16 + 8 elsewhere) or at a memory pressure rise, so a still render server kept it full (tuc
// 78M at a still screen, mac-int). A busy process takes its BOs back within seconds, so the trim reaches only a still one.
//
// The switches (docs/switches.md): the boot argument oneios-pool-cut=0 (xnuhost.conf boot-args-add=oneios-pool-cut=0)
// sets METAL2VULKAN_POOL_USE_WINDOW_S=0 in every process the plug-in loads in, before any device is made, so the runtime
// keeps its pools as before; oneios-idle-spares=0 sets METAL2VULKAN_IDLE_SPARES=0 (the spares age only as before);
// oneios-bo-cache-idle=0: no trim of Turnip's cache. The rows stay either way.
#include <atomic>
#include <stdlib.h>
#include <string.h>
#include <sys/sysctl.h>
#include <thread>

// Inside the plug-in's own namespace (its Gpu, makeGpu, streamText and turnip::libraryPath are publish::'s); the
// extern "C" name is the one declared at the top of the file.
namespace publish {

// Whether the kernel's boot-args hold `word` as a whole word.
static bool oneiosBootWord(const char *args, const char *word) {
    const size_t length = strlen(word);
    for (const char *at = strstr(args, word); at; at = strstr(at + 1, word)) {
        const char end = at[length];
        if ((at == args || at[-1] == ' ') && (end == 0 || end == ' ')) return true;
    }
    return false;
}

static bool gOneiosBoCacheIdle = true;

__attribute__((constructor)) static void oneiosPoolCutSwitch() {
    char args[4096] = {}; // the kernel takes 4095 bytes of boot-args; the S25 Ultra's are past 1100 (zm50)
    size_t size = sizeof(args) - 1;
    if (sysctlbyname("kern.bootargs", args, &size, nullptr, 0)) return;
    if (oneiosBootWord(args, "oneios-pool-cut=0")) setenv("METAL2VULKAN_POOL_USE_WINDOW_S", "0", 1);
    if (oneiosBootWord(args, "oneios-idle-spares=0")) setenv("METAL2VULKAN_IDLE_SPARES", "0", 1);
    if (oneiosBootWord(args, "oneios-bo-cache-idle=0")) gOneiosBoCacheIdle = false;
}

extern "C" size_t m2v_command_pool_census(uint64_t *out, size_t count) __attribute__((weak));
extern "C" size_t m2v_memory_census(uint64_t *out, size_t count) __attribute__((weak));
extern "C" size_t m2v_memory_kinds(uint64_t *out, size_t count) __attribute__((weak));
extern "C" size_t m2v_texture_kinds(uint64_t *out, size_t count) __attribute__((weak));
extern "C" size_t m2v_memoryless_counts(uint64_t *out, size_t count) __attribute__((weak));
extern "C" size_t m2v_over_kinds(size_t from, uint64_t *out, size_t count) __attribute__((weak));

static unsigned long long oneiosMiB(uint64_t bytes) { return (unsigned long long)((bytes + (1 << 19)) >> 20); }

// The GPU time rows (2026-12-10, zm55: cameracaptured's preview fell to 1.5-6 fps for 4-6 s after each lens switch, and
// no line said whether its GPU work, its encoding or its allocations took the time; the only GPU times were the render
// server's, on xnuhost's frame: and gpu: lines), every 10 s while the process is busy on the GPU:
//   oneios-gpu-text: cameracaptured[60] GT cb 912 gpu 2310/41ms enc 812ms cp 1820
//   oneios-gpu-text: cameracaptured[60] GA al 361/1350ms fr 318 re 12 2900M rt 410ms L8
//   oneios-gpu-text: cameracaptured[60] GQ BWStitcherNo 300/812 CIRender 90/380 - 512/290
//   oneios-gpu-text: cameracaptured[60] GW cpu 640 sub 210 sy 95 tx 30 wc 0 ws 0 rw 2
//   oneios-gpu-text: cameracaptured[60] GL lag 4100 wl 812/350 q 3 pl 0 up 0 fu 0 an 270/2100
//   oneios-gpu-text: cameracaptured[60] GS n 700 cl 40 sh 900 sb 610 vk 220 ci 95
//   oneios-gpu-text: cameracaptured[60] GV dy 270 dx 0 dp 540 wm 0 fw 690
// GT, from the frontend's window (native_bridge_metal_gpu_window, the stage edit `gpu_time_frontend_edits` in
// tools/oneios-tool/crates/oneios-ios/src/metal.rs): cb the command buffers completed in the 10 s; gpu their
// GPU milliseconds by the runtime's own timestamps (GPUStartTime to GPUEndTime) / the longest one's; enc their
// milliseconds from making to commit (the encoding thread's time and its waits); cp the copies between a texture
// over a buffer and its image (a two-plane surface's decode is one); kp the copies a submission did not make, the
// image holding its surface's bytes already (rt 0053, oneios-camera-surface-copies=1; 0 off). GA, from rt's metrics
// (m2v_work_census, rt bridge device.rs): al the vkAllocateMemory calls made on the process's own threads inside its
// Metal calls / their milliseconds (each a host blob: zm55 125-361 a 10 s at 2.7-4.8 ms each during a lens switch);
// fr the idle allocations freed; re the takes a long allocation served again; then the MiB allocated for blocks;
// rt the GPU milliseconds of the runtime's own command buffers (its uploads and the copies in, the decodes among
// them, outside GT's gpu); L the pool's long steps (rt 0052, 0 off). GQ: the three labels of the most GPU time,
// each `label n/ms` (the first 12 characters of the label; `-` unlabelled). GW (rt 0053, zm60: enc 29767 ms in 10
// s, so threads wait between making and commit), where a commit's time goes, in milliseconds of the 10 s summed
// over threads: cpu the encoding thread's CPU of the command buffers GT counts (made and committed on one thread:
// enc minus cpu is their waits; by thread_info's times, which move only as a thread changes state, so often 0, as in
// zm61: a CPU clock read by syscall is not an option, backboardd's sandbox ends the process at it, zm64), sub the runtime half of commits (the
// surfaces' seed checks, the runtime's commit), sy surfacesync::begin (the kernel's surface tickets), tx making
// textures over IOSurfaces, wc waitUntilCompleted, ws waitUntilScheduled, rw resource waits. GL, from rt's metrics,
// in milliseconds: lag the command buffers' commit-to-submission spans summed (the submit thread's backlog), wl
// takes of rt's work lock another thread held / their ms (commits, staging, the submit thread's recording with the
// decodes in it), q the submit thread's queue-lock waits, pl the pool takes' lock waits, up uploads that waited
// for staging room (a count), fu first-use pipeline waits; an the surfaces the frontend announced as written /
// checked (rt 0053's seed checks: a surface is announced at its first commit, whenever its seed moved, and at
// every commit until its seed was seen to move once; zm61's an 0/0 was the frontend reading -buffer, nil for a
// texture over a surface). GS, from rt's metrics, the submit thread's own time in milliseconds (zm61: lag 0.5-2.6
// s with GPU 0.1-0.4 s): n its submissions, cl closing them under the work lock, sh running the scheduled handlers
// of their command buffers before them (the consumer's blocks: no submission goes meanwhile), sb the submissions
// themselves, of which vk inside vkQueueSubmit2 and ci recording the copies in (the decodes). GV, from rt's metrics
// (rt 0054, zm66: cp was 3-4 times the new pictures, and nothing said which copies): of GT's cp, dy the copies into a
// two-plane texture's image (decodes), dx into an extended-range form's, dp into any other texture's over a buffer (a
// camera surface's plane textures: kept like the decodes with oneios-camera-surface-copies=1), the rest of cp being
// copies back; wm the completion thread's waits on several semaphores at once, each a poll of every pending fence with
// no sleep on Turnip (Mesa's emulated timelines: zm66, 12-18 thousand Mach calls a second, 170-280 % CPU), and fw the
// values the fence-waiter thread saw reached (oneios-gpu-fence-waiter=1, which leaves wm only while an event is
// watched). GP, from rt's metrics (rt 0059, zm118: backboardd 600 psynch_cvbroad and 1700 psynch_cvwait traps a second
// under the Camera's preview): `GP ev 5400 mk 310`, ev the pool's takes, give-backs and held releases (each woke the
// block-maker thread before 0059), mk that thread's passes over the pool (far under ev with oneios-pool-wakes=1), and
// with a bridge of rt 0060 `GP ev 5400 mk 310 ck 61200/10`: ck the calls of the runtime's host clock in the process /
// the readings of the system's clock they made (each call one without oneios-clock-counter=1, about one a second with
// it; zm121: 11.8 % of backboardd's CPU samples were under those readings, each a trap). GD, with a bridge of rt 0062
// (zm152/zm153: the Camera's preview waited 261-306 ms behind cameracaptured's own photograph work, and no line said
// whether that was several submissions in flight or one long one): `GD 0:41 1:160 2:22 3:4 4:0 ah 2310 q 6/1 y 14/9
// g 3/8`, the 10 s's submissions by how many of the device's submissions, every Metal queue's, were not yet seen
// complete as each went (none, one, two, three, four or more); ah those submissions' expected GPU runs summed over the
// 10 s's submissions, in ms (ah over the submissions is what one waited behind, as the runtime expected it: many at 2
// and 3 with a high ah is several long jobs in flight, most at 0 and 1 beside a long fence is one long job); q the
// Metal queues the process holds now / those iOS lowered with setGPUPriority: (2 and up); y the submissions of queues
// that yielded (oneios-camera-queue-yield=) / their command buffers held behind one; g the submissions of more than
// one command buffer / the command buffers in them. GB, with a bridge of rt 0063 and only where it is not all zero:
// `GB h 212 lift 0 past 0`, h the command buffers scheduled while the bound on the process's submissions in flight held them
// (oneios-camera-gpu-depth=N: with it the GD row's 3: and 4: stay near 0 for N of 2), lift the times the bound was
// lifted for work it held with nothing in flight (expected 0), and with rt 0064 past the submissions that went though
// the bound left their queue no place (a wait on the completion thread, a group that must lead another's; zm158:
// host waits sent 57 of a 10 s past a bound of 2, which 0064 ends). GN, with a bridge of rt 0066 (zm158: the preview's
// 0.3 ms command buffers wait behind 450 ms of a photograph's GPU work on the process's one GPU queue; zm159 and zm161:
// holding work back in the runtime stalled the Camera), two rows: `GN n 420/1790 b 130/1500 lo 96/1320 led 12/90` and
// `GN k 3 np 31 e5 c20 p0 o9 x 14/2`, where the 10 s's submissions would go with a second, lower GPU queue for the process; all go to
// the one queue as before, nothing is held or moved. n the submissions / their expected GPU runs summed, in ms (a run
// not known counts 0); b those of bulk Metal queues (a command buffer of the queue expected to run 1 ms or longer, or
// none retired yet); lo those that would go to the low queue (bulk, plain, none of their textures and buffers in use
// by a first-queue submission in flight), led of them those led by uploads the process owed (which would stay on the
// first queue: the low share lies between lo less led and lo); k the bulk, plain ones an object in use on the first
// queue keeps there; np the bulk ones not plain, with e an event wait or signal, c a copy between a buffer and a
// texture over it (an IOSurface) or a copy-in, p a present, o a fence, a heap's block or aliased placements (one may
// count in several); x the first-queue submissions that would wait for low-queue work in flight / those of them of
// queues not bulk (the preview's kind: each is a preview command buffer the split would still leave behind the
// photograph). The split pays where lo's ms is most of n's and x's second number is near 0. zm162: it does not (lo
// 10/403 of b 88/1383, np 70 with c46). GU, with a bridge of rt 0067, asks it the other way, a second, higher GPU
// queue for the short work, two rows: `GU f 250/75 led 3 k 12/4 np 14/3` and `GU e0 c12 p2 o0 x 9`. f the submissions
// that would go to the fast queue (their Metal queue's command buffers known to run under 1 ms, plain, none of their
// textures and buffers in use by a first-queue submission in flight) / their expected runs in ms, led of them those
// led by uploads the process owed; k the short, plain ones an object in use on the first queue keeps there / ms; np
// the short ones not plain / ms, with e, c, p, o as in GN; x the first-queue submissions that would wait for
// fast-queue work in flight (a short wait). f + k + np is n less b. The fast queue pays where f is most of them
// during a photograph: k and np are preview command buffers that would still stand behind the photograph. GX, with a
// bridge of rt 0068 and the fast lane made (oneios-camera-gpu-fast-lane=1 and xnuhost's gpu-rings=2), says where the
// 10 s's submissions went, two rows: `GX f 262/71 led 4 a 240 up 9 x 31/420` and `GX k o3 q2 u1 np 9 e0 m0 p0 o2 s7`.
// f the submissions sent to the fast GPU queue / their expected runs in ms, led of them those that carried uploads, a
// the fast ones retired ahead of first-queue work still in flight (the preview no longer waiting for the photograph:
// near f during a photograph), up the first-queue submissions whose uploads went ahead of them on the fast queue, x
// the first-queue submissions that waited for the fast timeline / the microseconds their vkQueueSubmit2 calls took
// (the driver may wait there: it stays small); k the short ones kept on the first queue, o by memory first-queue
// work in flight uses (the same bytes, whatever the texture), q by a submission of their own Metal queue in flight
// there, u by the uploads that led them; np the short ones that need the first queue's order, with e an event, m a
// Managed copy, p a present, o a fence, a heap or a placed resource, s their shape (part of a command buffer, sent
// member by member, an address outside their resources). f + k + np is the short submissions; k and np are the
// preview command buffers still behind the photograph. Once in a process, as its rows begin: `GX lane on`, or
// `GX lane asked, not made` where the driver gave one queue (no gpu-rings=2) or the device does not allow the lane.
// Only while the 10 s held 1000 ms of GPU time, 3 s of making-to-commit or 30 allocations, and at most 250
// rows a process (the kernel prints at most 2000 text rows a boot, 0039; 250 rows are 35 busy windows of 7 rows, about
// 6 minutes of a camera session); the switch oneios-gpu-time-rows=0 sends none. In the render server only the windows
// that decoded a two-plane surface (dy above 0: a camera preview or a video on the screen), at most 140 rows (zm118:
// backboardd at 130-175 % of a CPU under the Camera's preview, 7500 traps a second, and no row said where its
// commits' time went; xnuhost's frame: and gpu: lines say its frames' and fences' times only).
extern "C" size_t native_bridge_metal_gpu_window(uint64_t *out, size_t count, char *labels, size_t size) __attribute__((weak));
extern "C" size_t m2v_work_census(uint64_t *out, size_t count) __attribute__((weak));
// The GF row (2026-12-12), in every Metal process, whatever the windows above show, at most 40 rows a process:
//   oneios-gpu-text: backboardd[62] GF rf 293 renderCommandEncoder: <the runtime's reason>
// rf the command buffers that ended without their work done in the 10 s (the frontend refused them: an encoder the
// runtime did not make, a commit it did not take; or the runtime completed them with an error), then the first reason
// of the 10 s, its first 47 characters (the stage edit `refusal_frontend_edits`, weak: an older frontend has none).
// zm126 (oneios-surface-in-place=2): the render server's frames reached the GPU in a few of each hundred for seven
// minutes (`oneios-gpu-report: frames +0` beside 43-1195 display frames a 10 s, `backboardd fences 0`), its render
// targets piled up to the task's limit (GK rt 15979/2703M, GM p 198/3372M) and the screen went black, and this log
// had no line for it: the frontend's "command buffer refused:" lines go to iOS's log, which that boot did not keep.
extern "C" uint64_t native_bridge_metal_refusals(char *why, size_t size) __attribute__((weak));

static void oneiosGpuTimeRows(Gpu *gpu) {
    const char *prog = getprogname();
    if (!&native_bridge_metal_gpu_window) return;
    const bool server = prog && !strcmp(prog, "backboardd");
    char args[4096] = {};
    size_t size = sizeof(args) - 1;
    if (sysctlbyname("kern.bootargs", args, &size, nullptr, 0) == 0 && oneiosBootWord(args, "oneios-gpu-time-rows=0")) return;
    std::thread([gpu, server] {
        pthread_setname_np("gpu-time-row");
        uint64_t shown[97] = {};
        if (&m2v_work_census) m2v_work_census(shown, 97);
        bool laneSaid = false;
        unsigned rows = 0;
        uint64_t refusedShown = 0;
        unsigned refusalRows = 0;
        for (;;) {
            sleep(10);
            if (&native_bridge_metal_refusals) {
                char why[48] = {};
                const uint64_t refused = native_bridge_metal_refusals(why, sizeof why);
                if (refused != refusedShown && refusalRows < 40) {
                    char row[64];
                    snprintf(row, sizeof row, "GF rf %llu %s", (unsigned long long)(refused - refusedShown),
                             why[0] ? why : "-");
                    streamText(*gpu, row);
                    ++refusalRows;
                }
                refusedShown = refused;
            }
            uint64_t window[13] = {};
            char labels[256] = {};
            const size_t got = native_bridge_metal_gpu_window(window, 13, labels, sizeof labels);
            if (got < 4) continue;
            // An older bridge answers 10 words (no rt 0053 words), an older frontend 4: the words it gave are shown.
            uint64_t now[97] = {};
            const size_t words = &m2v_work_census ? m2v_work_census(now, 97) : 0;
            const bool census = words >= 10;
            // rt 0068: whether the fast lane the process asked for was made, said once, at its first census.
            if (!laneSaid && words >= 97 && now[96]) {
                streamText(*gpu, now[96] == 2 ? "GX lane on" : "GX lane asked, not made");
                laneSaid = true;
            }
            uint64_t d[97] = {};
            for (size_t i = 0; i < words && census; i++) d[i] = now[i] - shown[i];
            if (census) memcpy(shown, now, sizeof shown);
            if (window[1] < 1000000 && window[3] < 3000000 && d[0] < 30) continue;
            if (server && (words < 25 || !d[24])) continue;
            if (rows >= (server ? 140u : 250u)) continue;
            char row[64];
            snprintf(row, sizeof row, "GT cb %llu gpu %llu/%llums enc %llums cp %llu kp %llu",
                     (unsigned long long)window[0],                     (unsigned long long)(window[1] / 1000), (unsigned long long)(window[2] / 1000),
                     (unsigned long long)(window[3] / 1000), (unsigned long long)d[7], (unsigned long long)d[10]);
            streamText(*gpu, row);
            ++rows;
            if (got >= 13) {
                snprintf(row, sizeof row, "GW cpu %llu sub %llu sy %llu tx %llu wc %llu ws %llu rw %llu",
                         (unsigned long long)(window[4] / 1000), (unsigned long long)(window[5] / 1000),
                         (unsigned long long)(window[6] / 1000), (unsigned long long)(window[7] / 1000),
                         (unsigned long long)(window[10] / 1000), (unsigned long long)(window[11] / 1000),
                         (unsigned long long)(window[12] / 1000));
                streamText(*gpu, row);
                ++rows;
            }
            if (words >= 18) {
                snprintf(row, sizeof row, "GL lag %llu wl %llu/%llu q %llu pl %llu up %llu fu %llu an %llu/%llu",
                         (unsigned long long)(d[17] / 1000), (unsigned long long)d[11], (unsigned long long)(d[12] / 1000),
                         (unsigned long long)(d[13] / 1000), (unsigned long long)(d[14] / 1000), (unsigned long long)d[15],
                         (unsigned long long)(d[16] / 1000), (unsigned long long)window[9], (unsigned long long)window[8]);
                streamText(*gpu, row);
                ++rows;
            }
            if (words >= 24) {
                snprintf(row, sizeof row, "GS n %llu cl %llu sh %llu sb %llu vk %llu ci %llu", (unsigned long long)d[18],
                         (unsigned long long)(d[19] / 1000), (unsigned long long)(d[20] / 1000), (unsigned long long)(d[21] / 1000),
                         (unsigned long long)(d[22] / 1000), (unsigned long long)(d[23] / 1000));
                streamText(*gpu, row);
                ++rows;
            }
            if (words >= 29) {
                snprintf(row, sizeof row, "GV dy %llu dx %llu dp %llu wm %llu fw %llu", (unsigned long long)d[24],
                         (unsigned long long)d[25], (unsigned long long)d[26], (unsigned long long)d[27],
                         (unsigned long long)d[28]);
                streamText(*gpu, row);
                ++rows;
            }
            if (census) {
                snprintf(row, sizeof row, "GA al %llu/%llums fr %llu re %llu %lluM rt %llums L%llu", (unsigned long long)d[0],
                         (unsigned long long)(d[1] / 1000), (unsigned long long)d[2], (unsigned long long)d[3],
                         oneiosMiB(d[4]), (unsigned long long)(d[6] / 1000), (unsigned long long)now[9]);
                streamText(*gpu, row);
                ++rows;
            }
            if (words >= 33) {
                snprintf(row, sizeof row, "GP ev %llu mk %llu ck %llu/%llu", (unsigned long long)d[29],
                         (unsigned long long)d[30], (unsigned long long)d[31], (unsigned long long)d[32]);
                streamText(*gpu, row);
                ++rows;
            } else if (words >= 31) {
                snprintf(row, sizeof row, "GP ev %llu mk %llu", (unsigned long long)d[29], (unsigned long long)d[30]);
                streamText(*gpu, row);
                ++rows;
            }
            // rt 0063's words: only where the bound held something in the 10 s.
            if (words >= 47 && (d[45] || d[46] || d[47])) {
                snprintf(row, sizeof row, "GB h %llu lift %llu past %llu", (unsigned long long)d[45],
                         (unsigned long long)d[46], (unsigned long long)d[47]);
                streamText(*gpu, row);
                ++rows;
            }
            if (words >= 45) {
                snprintf(row, sizeof row, "GD 0:%llu 1:%llu 2:%llu 3:%llu 4:%llu ah %llu q %llu/%llu y %llu/%llu g %llu/%llu",
                         (unsigned long long)d[33], (unsigned long long)d[34], (unsigned long long)d[35],
                         (unsigned long long)d[36], (unsigned long long)d[37], (unsigned long long)(d[38] / 1000),
                         (unsigned long long)now[43], (unsigned long long)now[44], (unsigned long long)d[41],
                         (unsigned long long)d[42], (unsigned long long)d[39], (unsigned long long)d[40]);
                streamText(*gpu, row);
                ++rows;
            }
            // rt 0066's words: where the 10 s's submissions would go with a second, lower GPU queue.
            // In two rows: one row of all its fields was cut at this buffer's 63 characters (zm162 lost x and half of o).
            if (words >= 64 && d[48]) {
                snprintf(row, sizeof row, "GN n %llu/%llu b %llu/%llu lo %llu/%llu led %llu/%llu",
                         (unsigned long long)d[48], (unsigned long long)(d[49] / 1000), (unsigned long long)d[50],
                         (unsigned long long)(d[51] / 1000), (unsigned long long)d[52],
                         (unsigned long long)(d[53] / 1000), (unsigned long long)d[62],
                         (unsigned long long)(d[63] / 1000));
                streamText(*gpu, row);
                snprintf(row, sizeof row, "GN k %llu np %llu e%llu c%llu p%llu o%llu x %llu/%llu",
                         (unsigned long long)d[54], (unsigned long long)d[55], (unsigned long long)d[56],
                         (unsigned long long)d[57], (unsigned long long)d[58], (unsigned long long)d[59],
                         (unsigned long long)d[60], (unsigned long long)d[61]);
                streamText(*gpu, row);
                rows += 2;
            }
            // rt 0067's words: where they would go with a second, higher GPU queue for the short work.
            if (words >= 80 && d[48]) {
                snprintf(row, sizeof row, "GU f %llu/%llu led %llu k %llu/%llu np %llu/%llu",
                         (unsigned long long)d[64], (unsigned long long)(d[65] / 1000), (unsigned long long)d[66],
                         (unsigned long long)d[67], (unsigned long long)(d[68] / 1000), (unsigned long long)d[69],
                         (unsigned long long)(d[70] / 1000));
                streamText(*gpu, row);
                snprintf(row, sizeof row, "GU e%llu c%llu p%llu o%llu x %llu", (unsigned long long)d[71],
                         (unsigned long long)d[72], (unsigned long long)d[73], (unsigned long long)d[74],
                         (unsigned long long)d[75]);
                streamText(*gpu, row);
                rows += 2;
            }
            // rt 0068's words: where they went with the fast lane, the rows only where it is made.
            if (words >= 97 && now[96] == 2 && d[48]) {
                snprintf(row, sizeof row, "GX f %llu/%llu led %llu a %llu up %llu x %llu/%llu",
                         (unsigned long long)d[80], (unsigned long long)(d[81] / 1000), (unsigned long long)d[82],
                         (unsigned long long)d[94], (unsigned long long)d[95], (unsigned long long)d[92],
                         (unsigned long long)d[93]);
                streamText(*gpu, row);
                snprintf(row, sizeof row, "GX k o%llu q%llu u%llu np %llu e%llu m%llu p%llu o%llu s%llu",
                         (unsigned long long)d[83], (unsigned long long)d[84], (unsigned long long)d[85],
                         (unsigned long long)d[86], (unsigned long long)d[87], (unsigned long long)d[88],
                         (unsigned long long)d[89], (unsigned long long)d[90], (unsigned long long)d[91]);
                streamText(*gpu, row);
                rows += 2;
            }
            // "name n us maxUs" lines, the most GPU time first: each as `name n/ms`, the name cut to 12 characters.
            size_t at = (size_t)snprintf(row, sizeof row, "GQ");
            for (char *line = labels; *line && at < sizeof row - 1;) {
                char *end = strchr(line, '\n');
                if (end) *end = 0;
                char name[24] = {};
                unsigned long long n = 0, us = 0, maxUs = 0;
                if (sscanf(line, "%23s %llu %llu %llu", name, &n, &us, &maxUs) == 4) {
                    name[12] = 0;
                    const int wrote = snprintf(row + at, sizeof row - at, " %s %llu/%llu", name, n, us / 1000);
                    if (wrote <= 0 || (size_t)wrote >= sizeof row - at) break;
                    at += (size_t)wrote;
                }
                if (!end) break;
                line = end + 1;
            }
            if (at > 2) {
                streamText(*gpu, row);
                ++rows;
            }
        }
    }).detach();
}

extern "C" void oneios_gpu_pool_row_start(unsigned port) {
    if (!&m2v_command_pool_census) return;
    static std::atomic<bool> started{false};
    if (started.exchange(true)) return;
    Gpu *gpu = makeGpu(port);
    if (!gpu) return;
    oneiosGpuTimeRows(gpu);
    std::thread([gpu]{
        pthread_setname_np("pool-reporter");
        void (*cacheStats)(uint64_t *) = nullptr;
        uint64_t (*cacheTrim)(uint64_t) = nullptr;
        uint64_t shown[6] = {}, memoryShown[16] = {}, passShown[4] = {}, trimmed = 0, tucShown = 0, texturesShown = 0, yShown[4] = {};
        size_t overShown = 0;
        const char *prog = getprogname();
        const bool poster = prog && strstr(prog, "Poster");
        const unsigned sleepSec = poster ? 10 : 30;
        const uint64_t trimIdleMs = poster ? 10000 : 30000;
        const unsigned ticksPerMinute = 60 / sleepSec;
        // Trim idle Turnip BOs every 30 s (30 s idle age, matching v0.1.44's idle window so reading pauses keep hot
        // BOs cached while post-boot bursts still return freed udmabufs within 30-60 s); poster processes trim every
        // 10 s (10 s idle age) so finished wallpaper-gallery previews return wired Turnip BOs promptly instead of
        // holding them across 6-9 concurrent gallery processes. Log CP/GM rows every 60 s and RP rows every 5 minutes.
        for (unsigned tick = 1;; ++tick) {
            sleep(sleepSec);
            if (!cacheStats) {
                char path[1024];
                if (turnip::libraryPath(path, sizeof path))
                    if (void *library = dlopen(path, RTLD_NOW | RTLD_NOLOAD)) {
                        cacheStats = (void (*)(uint64_t *))dlsym(library, "tu_darwin_bo_cache_stats");
                        cacheTrim = (uint64_t (*)(uint64_t))dlsym(library, "tu_darwin_bo_cache_trim_idle");
                    }
            }
            if (cacheTrim && gOneiosBoCacheIdle) trimmed += cacheTrim(trimIdleMs);
            if (tick % ticksPerMinute != 0) continue;
            const unsigned minute = tick / ticksPerMinute;
            uint64_t now[6] = {};
            if (m2v_command_pool_census(now, 6) == 6) {
                const uint64_t moved = now[1] > shown[1] ? now[1] - shown[1] : shown[1] - now[1];
                if (moved >= 32 || now[2] != shown[2] || now[4] != shown[4]) {
                    uint64_t cache[8] = {};
                    if (cacheStats) cacheStats(cache);
                    char row[64];
                    snprintf(row, sizeof row, "CP %llu/%llu cut +%llu/%llu idle +%llu/%llu tuc %lluM", (unsigned long long)now[0],
                             (unsigned long long)now[1], (unsigned long long)(now[2] - shown[2]), (unsigned long long)(now[3] - shown[3]),
                             (unsigned long long)(now[4] - shown[4]), (unsigned long long)(now[5] - shown[5]),
                             (unsigned long long)(cache[5] >> 20));
                    streamText(*gpu, row);
                    memcpy(shown, now, sizeof shown);
                }
            }
            // Word 16, where the bridge writes it (rt 0049): the textures over the converted images; words 17-20 (rt 0050):
            // the GY row's surfaces, images, images freed and textures held.
            uint64_t memory[24] = {};
            const size_t words = &m2v_memory_census ? m2v_memory_census(memory, 24) : 0;
            if (words < 16) continue;
            // Every 5 minutes, where encoders ended: the passes since the last row (words 12-15).
            if (minute % 5 == 0 && memory[12] != passShown[0]) {
                char row[64];
                snprintf(row, sizeof row, "RP enc +%llu inst +%llu split +%llu barrier +%llu",
                         (unsigned long long)(memory[12] - passShown[0]), (unsigned long long)(memory[13] - passShown[1]),
                         (unsigned long long)(memory[14] - passShown[2]), (unsigned long long)(memory[15] - passShown[3]));
                streamText(*gpu, row);
                memcpy(passShown, memory + 12, sizeof passShown);
            }
            // The byte words: pooled, placed, empty, dedicated, converted, shadows.
            static const int bytes[] = {1, 2, 4, 6, 8, 11};
            bool movedBytes = trimmed >= (1 << 20);
            for (int at : bytes) {
                const uint64_t a = memory[at], b = memoryShown[at];
                if ((a > b ? a - b : b - a) >= (8 << 20)) movedBytes = true;
            }
            // Turnip's cache of freed BOs (tuc): the CP row carries it only where metal2vulkan counts its pools, and on
            // rt m2v_command_pool_census gives 0 words, so the GM row carries it too; a move of 8 MiB is a row as well.
            uint64_t cache[8] = {};
            if (cacheStats) cacheStats(cache);
            if ((cache[5] > tucShown ? cache[5] - tucShown : tucShown - cache[5]) >= (8 << 20)) movedBytes = true;
            if ((memory[16] > texturesShown ? memory[16] - texturesShown : texturesShown - memory[16]) >= 8) movedBytes = true;
            for (int at = 0; at < 4 && words >= 21; at++) {
                const uint64_t a = memory[17 + at], b = yShown[at];
                if ((a > b ? a - b : b - a) >= 8) movedBytes = true;
            }
            if (!movedBytes) continue;
            // streamText sends at most 63 characters; a longer row (figures of 4-5 digits) would lose its tail, tuc
            // first. Then the head (p u e d) goes alone and the tail (cv sh bo tuc) as a second "GM cv ..." row.
            char head[64], tail[64], row[160];
            snprintf(head, sizeof head, "GM p %llu/%lluM u %lluM e %llu/%lluM d %llu/%lluM", (unsigned long long)memory[0],
                     oneiosMiB(memory[1]), oneiosMiB(memory[2]), (unsigned long long)memory[3], oneiosMiB(memory[4]),
                     (unsigned long long)memory[5], oneiosMiB(memory[6]));
            snprintf(tail, sizeof tail, "cv %llu/%lluM t %llu sh %lluM bo -%lluM tuc %lluM", (unsigned long long)memory[7],
                     oneiosMiB(memory[8]), (unsigned long long)memory[16], oneiosMiB(memory[11]), oneiosMiB(trimmed),
                     (unsigned long long)(cache[5] >> 20));
            if ((size_t)snprintf(row, sizeof row, "%s %s", head, tail) <= 63) {
                streamText(*gpu, row);
            } else {
                streamText(*gpu, head);
                snprintf(row, sizeof row, "GM %s", tail);
                streamText(*gpu, row);
            }
            uint64_t kinds[16] = {};
            size_t kindWords = &m2v_memory_kinds ? m2v_memory_kinds(kinds, 16) : 0;
            if (kindWords >= 12) {
                snprintf(row, sizeof row, "GH heap %llu/%lluM used %lluM top %llu/%llu %llu/%llu %llu/%llu",
                         (unsigned long long)kinds[0], oneiosMiB(kinds[1]), oneiosMiB(kinds[2]), oneiosMiB(kinds[3]),
                         oneiosMiB(kinds[4]), oneiosMiB(kinds[5]), oneiosMiB(kinds[6]), oneiosMiB(kinds[7]),
                         oneiosMiB(kinds[8]));
                streamText(*gpu, row);
                snprintf(row, sizeof row, "GH tex %lluM pbuf %lluM sbuf %lluM", oneiosMiB(kinds[9]), oneiosMiB(kinds[10]),
                         oneiosMiB(kinds[11]));
                streamText(*gpu, row);
                // The biggest heap, where it is 32 MiB or more: a (automatic) or p (placement: the program names each
                // offset, and used counts none of them), the resources made in it and not yet gone, and the furthest
                // end of any resource ever made in it.
                if (kindWords >= 16 && kinds[3] >= (32ull << 20)) {
                    snprintf(row, sizeof row, "GH top %s n %llu r %lluM", kinds[12] ? "p" : "a",
                             (unsigned long long)kinds[13], oneiosMiB(kinds[14]));
                    streamText(*gpu, row);
                }
            }
            uint64_t tk[20] = {};
            if (&m2v_texture_kinds && m2v_texture_kinds(tk, 20) == 20) {
                snprintf(row, sizeof row, "GK rt %llu/%lluM tx %llu/%lluM ob %llu/%lluM hp %llu/%lluM yc %llu",
                         (unsigned long long)tk[0], oneiosMiB(tk[1]), (unsigned long long)tk[2], oneiosMiB(tk[3]),
                         (unsigned long long)tk[4], oneiosMiB(tk[5]), (unsigned long long)tk[8], oneiosMiB(tk[9]),
                         (unsigned long long)tk[6]);
                streamText(*gpu, row);
                snprintf(row, sizeof row, "GK vw %llu big %llu/%lluM co %llu sh %llu/%lluM hd %lluM sp %lluM",
                         (unsigned long long)tk[10], (unsigned long long)tk[12], oneiosMiB(tk[13]),
                         (unsigned long long)tk[14], (unsigned long long)tk[15], oneiosMiB(tk[16]), oneiosMiB(tk[17]),
                         oneiosMiB(tk[18]));
                streamText(*gpu, row);
            }
            uint64_t ml[9] = {};
            if (&m2v_memoryless_counts && m2v_memoryless_counts(ml, 9) == 9 && ml[0]) {
                snprintf(row, sizeof row, "GL ml %llu/%lluM in %llu/%lluM made %llu shared %llu lanes+ %llu kept %llu",
                         (unsigned long long)ml[4], oneiosMiB(ml[5]), (unsigned long long)ml[6], oneiosMiB(ml[7]),
                         (unsigned long long)ml[0], (unsigned long long)ml[1], (unsigned long long)ml[2],
                         (unsigned long long)ml[3]);
                streamText(*gpu, row);
            }
            uint64_t over[16] = {};
            const size_t overNew = &m2v_over_kinds && overShown < 40 ? m2v_over_kinds(overShown, over, 16) : 0;
            static const char *const overCause[12] = {"host", "dmabuf", "dmabufs", "dedic", "surface", "spilled",
                                                      "linear", "linfeat", "pitch", "reach", "align", "imgmem"};
            for (size_t i = 0; i < overNew && i < 4; i++) {
                const uint64_t *k = over + 4 * i;
                snprintf(row, sizeof row, "GO %s f%llu %llux%llu u%llu", k[0] < 12 ? overCause[k[0]] : "?",
                         (unsigned long long)k[1], (unsigned long long)(k[2] >> 32),
                         (unsigned long long)(k[2] & 0xffffffffu), (unsigned long long)k[3]);
                streamText(*gpu, row);
                ++overShown;
            }
            if (words >= 21) {
                snprintf(row, sizeof row, "GY cv %llu s %llu t %llu h %llu f %llu", (unsigned long long)memory[18],
                         (unsigned long long)memory[17], (unsigned long long)memory[16], (unsigned long long)memory[20],
                         (unsigned long long)memory[19]);
                streamText(*gpu, row);
                memcpy(yShown, memory + 17, sizeof yShown);
            }
            if (words >= 24 && memory[21]) {
                snprintf(row, sizeof row, "GY ring pk %llu rm %llu tb %llu", (unsigned long long)memory[21],
                         (unsigned long long)memory[22], (unsigned long long)memory[23]);
                streamText(*gpu, row);
            }
            memcpy(memoryShown, memory, sizeof memoryShown);
            tucShown = cache[5];
            texturesShown = memory[16];
            trimmed = 0;
        }
    }).detach();
}

}  // namespace publish
