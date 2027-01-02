// SPDX-License-Identifier: MIT

//! `oneios-tool build ikernel guest`: builds and ad-hoc signs iDroid's iOS-side guest helpers
//! (docs/port-handoff/guest.md) and guest/ABI test programs (`scripts/build-guest.sh`) with OneiOS's
//! iOS toolchain (`scripts/ios/ios-clang` + `oneios_ios::sign`), laid out under `guest/` as in the
//! iOS root:
//!
//! - `audio`: CoreAudio server plug-in (`arm64e`, iOS 27.0) -> `guest/Library/Audio/Plug-Ins/HAL/iDroidAudio.driver/`
//! - `camera`: capture provider dylib (`arm64e`, iOS 16.0) -> `guest/System/Library/MediaCapture/ISP.mediacapture`
//! - `clipboard`: foreground UIKit helper (`arm64`, iOS 15.0) -> `guest/usr/local/share/idroid/clip/Payload/Clip.app/`
//! - `dns`: UDP/configd bridge (`arm64e`, iOS 27.0, entitled) -> `guest/usr/libexec/idroid-dns`.
//!   Explicit `--fwprep-ref` keeps the upstream Mach listener required by Go fwprep.
//! - `status-bar` builds the 2x notch helper at `guest/usr/libexec/idroid-status-bar.dylib`
//! - `boot-guard`: SpringBoard startup guard (`arm64e`, iOS 27.0) -> `guest/usr/local/lib/liboneios-boot-guard.dylib`
//! - `passcode`: opt-in software passcode (`arm64e`, iOS 27.0) -> `guest/usr/local/lib/liboneios-passcode.dylib`
//! - `oneios-app`: OneiOS Companion App (`arm64e`, iOS 27.0, entitled) -> `guest/Applications/OneiOS.app/`
//! - `oneinstaller`: legacy standalone installer, built only when explicitly selected.
//! - `installer`: app installer daemon (`arm64e`, iOS 27.0, entitled) -> `guest/usr/libexec/idroid-installd`
//! - `tests`: `tests/guest/*.{c,m}`, `aiocheck`, `backportcheck`, `ipccheck` and `clockcheck` -> `guest/usr/local/bin/<name>`,
//!   `tests/abi/*.c` -> `guest/usr/local/bin/abi-<name>`
//!
//! Build artifacts and SHA-256 input stamps are cached under `out/ikernel-cache/guest` and shared
//! across runs; independent targets compile and sign in parallel up to `--jobs` (all CPUs by default).

use crate::build_guest::IosEnv;
use crate::build_ikernel::{copy_into_place, ios_allocator, logged, run_parallel, Ctx, GuestPart, Result};
use crate::build_ikernel_gpu::parse_bundle_id;
use oneios_common::job;
use oneios_ios::macho::MachO;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

const DEFAULT_PARTS: [GuestPart; 14] = [
    GuestPart::Audio,
    GuestPart::Camera,
    GuestPart::Clipboard,
    GuestPart::Dns,
    GuestPart::Gpsd,
    GuestPart::UltraIsland,
    GuestPart::VpnAuth,
    GuestPart::BootGuard,
    GuestPart::StatusBar,
    GuestPart::CameraZoom,
    GuestPart::OneiosApp,
    GuestPart::Installer,
    GuestPart::Tests,
    GuestPart::Netbench,
];

const ALL_PARTS: [GuestPart; 20] = [
    GuestPart::Audio,
    GuestPart::Camera,
    GuestPart::Clipboard,
    GuestPart::Dns,
    GuestPart::Gpsd,
    GuestPart::UltraIsland,
    GuestPart::VpnAuth,
    GuestPart::BootGuard,
    GuestPart::Passcode,
    GuestPart::FaceId,
    GuestPart::StatusBar,
    GuestPart::CameraZoom,
    GuestPart::OneiosApp,
    GuestPart::Oneinstaller,
    GuestPart::Installer,
    GuestPart::Tests,
    GuestPart::Netbench,
    GuestPart::AudioMac,
    GuestPart::DnsMac,
    GuestPart::MacInput,
];

fn is_mac_guest_part(part: GuestPart) -> bool {
    matches!(part, GuestPart::AudioMac | GuestPart::DnsMac | GuestPart::MacInput)
}

const SHADER_TESTS: [&str; 8] =
    ["metaltri", "metalsurf", "metalblur", "metalfetch", "metalroute", "metalxr", "metalphoto", "metalmoon"];

const INSTALLER_HEADERS: [&str; 7] = [
    "guest/installer/adhoc_sign.h",
    "guest/installer/clipboard_restore.h",
    "guest/installer/install_registration.h",
    "guest/installer/install_transaction.h",
    "guest/installer/jb_sync.h",
    "guest/installer/network_check.h",
    "guest/installer/pkg_spawn.h",
];

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct GuestUnit {
    pub cache_key: String,
    pub label: String,
    pub sources: Vec<PathBuf>,
    pub extra_inputs: Vec<PathBuf>,
    pub entitlements: Option<PathBuf>,
    pub plist_copy: Option<(PathBuf, PathBuf)>,
    pub dest_rel: PathBuf,
    pub expected_arch: &'static str,
    pub min_ios: String,
    pub target: String,
    pub flags: Vec<String>,
    pub sign_id: String,
}

/// Resolve the guest sub-steps to build in canonical order, deduplicated.
/// Omitting `--guest-parts` selects the default iOS parts so Linux builds never require a macOS SDK;
/// macOS parts (`audio-mac`, `dns-mac`, `mac-input`) run when explicitly requested.
pub(crate) fn resolve_parts(requested: &[GuestPart]) -> Vec<GuestPart> {
    if requested.is_empty() {
        return DEFAULT_PARTS.to_vec();
    }
    ALL_PARTS.into_iter().filter(|part| requested.contains(part)).collect()
}

/// Supply Darwin 27 declarations missing from the Linux toolchain's iOS SDK.
fn include_darwin27_fd_declarations(
    cache: &Path,
    flags: &mut Vec<String>,
    extra_inputs: &mut Vec<PathBuf>,
) -> Result<()> {
    // The iOS 27 libSystem stubs export both calls. SDK 26.5 lacks the
    // declarations and Darwin 27's O_CLOFORK (also in iDroid kernel/darwin.h).
    const DECLS: &str = r#"#include <fcntl.h>
#include <unistd.h>
#ifndef O_CLOFORK
#define O_CLOFORK 0x08000000
extern int pipe2(int [2], int);
extern int dup3(int, int, int);
#endif
"#;
    let dir = cache.join("guest/include");
    fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let header = dir.join("bootfixes_sdk.h");
    if fs::read_to_string(&header).ok().as_deref() != Some(DECLS) {
        fs::write(&header, DECLS).map_err(|e| format!("{}: {e}", header.display()))?;
    }
    flags.extend(["-include".into(), header.display().to_string()]);
    extra_inputs.push(header);
    Ok(())
}

/// Extra link flags for a `tests/guest/<name>` program (from iDroid's `scripts/build-guest.sh`).
/// Returns `None` when a shader-carrying Metal test needs `metaltri.metallib` and none is available.
pub(crate) fn test_extra_flags(name: &str, metallib: Option<&Path>) -> Option<Vec<String>> {
    match name {
        "surfaceport" => Some(frameworks(["CoreFoundation", "IOSurface"])),
        "metaldev" | "metalpvrtc" => Some(frameworks(["Metal"])),
        "metalrecord" => Some(frameworks(["Metal", "IOSurface", "CoreVideo"])),
        "motionattitude" => Some(frameworks(["UIKit", "CoreMotion", "CoreLocation"])),
        "postersnapshot" => Some(frameworks(["UIKit", "QuartzCore", "CoreGraphics"])),
        "network" => Some(frameworks(["Network"])),
        "avcpreset" => Some(frameworks(["AVFoundation", "CoreMedia"])),
        "tone" => Some(frameworks(["AVFAudio"])),
        "surfacetiles" => Some(frameworks(["IOSurface"])),
        "atxwrite" => Some(frameworks(["CoreGraphics", "ImageIO", "IOSurface"])),
        n if SHADER_TESTS.contains(&n) => metallib.map(|path| {
            let mut flags = frameworks(["Metal", "IOSurface"]);
            flags.push(format!("-Wl,-sectcreate,__DATA,__metallib,{}", path.display()));
            flags
        }),
        _ => Some(Vec::new()),
    }
}

fn frameworks(names: impl IntoIterator<Item = &'static str>) -> Vec<String> {
    names.into_iter().flat_map(|name| ["-framework".to_owned(), name.to_owned()]).collect()
}

// With the xtool SDK, embed the original MSL and ask the guest's Metal
// compiler for the library. Keep the offline path for IOS_METALLIB and xcrun.
fn runtime_shader_test(src: &Path, cache: &Path, name: &str) -> Result<PathBuf> {
    let raw = fs::read_to_string(src).map_err(|e| format!("{}: {e}", src.display()))?;
    let size = if name == "metalblur" { "lib_size" } else { "size" };
    let bytes = if matches!(name, "metalroute" | "metalphoto" | "metalmoon") { "bytes" } else { "lib" };
    let data = format!("dispatch_data_create({bytes}, {size}, NULL, DISPATCH_DATA_DESTRUCTOR_DEFAULT)");
    let (input, argument) = if matches!(name, "metaltri" | "metalroute" | "metalxr" | "metalphoto" | "metalmoon") {
        (replace_once(&raw, &format!("dispatch_data_t data = {data};"), "", name)?, "data")
    } else {
        (raw, data.as_str())
    };
    let input = replace_once(&input, "\"__metallib\"", "\"__oneios_msl\"", name)?;
    let output = replace_once(
        &input,
        &format!("newLibraryWithData:{argument}"),
        &format!("newLibraryWithSource:[[NSString alloc] initWithBytes:{bytes} length:{size} encoding:NSUTF8StringEncoding] options:nil"),
        name,
    )?;
    let dir = cache.join("guest/shaders");
    fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let dest = dir.join(format!("{name}.m"));
    if fs::read_to_string(&dest).ok().as_ref() != Some(&output) {
        fs::write(&dest, output).map_err(|e| format!("{}: {e}", dest.display()))?;
    }
    Ok(dest)
}

fn require_file(path: &Path) -> Result<PathBuf> {
    if !path.is_file() {
        return Err(format!("missing required iDroid guest source {}", path.display()));
    }
    Ok(path.to_path_buf())
}

fn replace_once(src: &str, needle: &str, replacement: &str, label: &str) -> Result<String> {
    let mut parts = src.splitn(2, needle);
    let head = parts.next().unwrap();
    let Some(tail) = parts.next() else {
        return Err(format!("guest source patch failed: missing anchor '{label}'"));
    };
    if tail.contains(needle) {
        return Err(format!("guest source patch failed: ambiguous anchor '{label}'"));
    }
    let mut out = String::with_capacity(head.len() + replacement.len() + tail.len());
    out.push_str(head);
    out.push_str(replacement);
    out.push_str(tail);
    Ok(out)
}

/// Source-family capabilities of the upstream provider, always detected on the
/// original source before any patch stage mutates it.
struct ProviderFlags {
    bgra: bool,
    metering: bool,
    multiport: bool,
}

impl ProviderFlags {
    fn from_source(source: &str) -> Self {
        Self {
            bgra: source.contains("#include \"nv12.h\""),
            metering: source.contains("static void start_controls("),
            // #722 added a third stream device. The OneiOS host selects all rear
            // lenses on its existing back stream with ONEIOS_OP_SELECT_ROLE. Keep
            // the two-device --src layout as well as the current port-aware one.
            multiport: source.contains("  CFStringRef unique;"),
        }
    }
}

/// Remove the standalone encoder registration: iDroid #2746 links
/// guest/camera/encoder.m, which opens /dev/idroid-camera-encoder. The Rust
/// iKernel has no such device, so the camera unit leaves the encoder out.
/// #4136 moved camera registration into the provider. Strip the pair together.
/// Camera and avconferenced use OneiOS's paravirtual VideoToolbox service.
fn strip_standalone_encoder(source: &str) -> Result<String> {
    let source = if source.contains("#include \"encoder.h\"") {
        let without_header = replace_once(source, "#include \"encoder.h\"\n", "", "camera encoder header")?;
        replace_once(
            &without_header,
            concat!(
                "__attribute__((constructor)) static void registerCameraEncoder(void) {\n",
                "  registerVideoEncoder(kCMVideoCodecType_H264, nil);\n",
                "}",
            ),
            "",
            "camera encoder registration",
        )?
    } else {
        source.to_owned()
    };
    let encoder_hook = "extern bool cameraEncoderStarting(void);";
    if source.contains(encoder_hook) {
        replace_once(&source, encoder_hook, "", "standalone camera encoder startup hook")
    } else {
        Ok(source)
    }
}

/// Patches upstream iDroid's `guest/camera/provider.m` in our build scratch directory (never touching
/// `out/ref/idroid/`) so `ISP.mediacapture`:
/// 1. Resolves `CMCapture.framework/<TARGET>/AVCaptureSession.plist` dynamically (`V54` on iPhone18,2, `D27`, etc.);
/// 2. Suppresses ANE-only SmartStyle/TextureStyle hooks AND boot-time Metal compute-pipeline prewarming
///    (`CMImagingShadersPrecompilation`, `PTEffect`, `CNUShaderPrewarm`, `CMIDemosaicStage`, `BWCoreImageFilterRenderer`,
///    `FigMetalContext`, etc.). Other prewarm paths still run on 24B156, including H13 dotFix.
/// 3. Supplies iOS 27 `ModuleInfo`, `WhiteBalanceGain`, `DeviceMethods` v3 (`request_streams`/`relinquish_streams`),
///    multi-lens stream creation (Wide, Front, Ultrawide, Telephoto), and full camera control (`SetProperty` ->
///    extended `[opcode >= 0x10, len, payload]` packets over `camera.sock` for AF/AE/Bias/ISO/Duration/Zoom/Flash/Torch).
pub(crate) fn patch_camera_provider(source: &str) -> Result<String> {
    // Only the OneiOS wire loop is replaced. Keep upstream pixel conversion,
    // scratch ownership and output negotiation on either side of it.
    fn section<'a>(source: &'a str, begin: &str, end: &str) -> Result<&'a str> {
        if source.matches(begin).count() != 1 || source.matches(end).count() != 1 {
            return Err(format!("camera provider: missing or ambiguous {begin:?}..{end:?}"));
        }
        let start = source.find(begin).unwrap();
        let stop = source.find(end).unwrap();
        source.get(start..stop).ok_or_else(|| format!("camera provider: reversed {begin:?}..{end:?}"))
    }
    let ProviderFlags { bgra, metering, multiport } = ProviderFlags::from_source(source);
    let normalized = strip_standalone_encoder(source)?;
    let source = normalized.as_str();
    let mut out = replace_once(
        source,
        "#import <Foundation/Foundation.h>",
        concat!(
            "#import <Foundation/Foundation.h>\n",
            "#import <CoreMedia/CoreMedia.h>\n",
            "#import <IOSurface/IOSurfaceRef.h>\n",
            "#import <objc/runtime.h>\n",
            "#import <os/log.h>\n",
            "#include <Block.h>\n",
            "#include <dispatch/dispatch.h>\n",
            "#include <stdlib.h>\n",
            "#include <string.h>\n",
            include_str!("../../../../../userland/ikernel-camera/raw.inc"),
            "\n",
            include_str!("../../../../../userland/ikernel-camera/dng.inc"),
            "\n",
            include_str!("../../../../../userland/ikernel-camera/system_raw.inc"),
            "\nstatic void oneios_release_sensor_frame(uint8_t **data) { free(*data); }\n",
            "\n",
            "#define ONEIOS_ROLE_WIDE 1u\n",
            "#define ONEIOS_ROLE_FRONT 2u\n",
            "#define ONEIOS_ROLE_ULTRAWIDE 3u\n",
            "#define ONEIOS_ROLE_TELE3 4u\n",
            "#define ONEIOS_ROLE_TELE5 5u\n",
            "// CameraUI's front '1x' on iPhone17,2 requests 1.585x; S26 has no front ultra-wide.\n",
            "#define ONEIOS_FRONT_UI_BASE_ZOOM 1.585f\n",
            include_str!("../../../../../userland/camera-zoom/route_inventory.inc"),
            include_str!("../../../../../userland/ikernel-camera/movie_rates.inc"),
            "\n",
            include_str!("../../../../../userland/ikernel-camera/recording_pool_startup.inc"),
            include_str!("../../../../../userland/ikernel-camera/private_primary_pool.inc"),
            include_str!("../../../../../userland/ikernel-camera/recording_state.inc"),
            include_str!("../../../../../userland/ikernel-camera/shared_transport.inc"),
            "#define ONEIOS_GUEST_DELIVERY_COREVIDEO 1\n",
            include_str!("../../../../../userland/ikernel-camera/private_range.inc"),
            include_str!("../../../../../userland/ikernel-camera/private_preview_scale.inc"),
            include_str!("../../../../../userland/ikernel-camera/guest_delivery.inc"),
            "\n",
            "#define ONEIOS_OP_SELECT_ROLE 0x10u\n",
            "#define ONEIOS_OP_AF_MODE 0x14u\n",
            "#define ONEIOS_OP_AF_TRIGGER 0x15u\n",
            "#define ONEIOS_OP_AF_REGION 0x16u\n",
            "#define ONEIOS_OP_AE_MODE 0x18u\n",
            "#define ONEIOS_OP_AE_LOCK 0x19u\n",
            "#define ONEIOS_OP_AE_BIAS 0x1Au\n",
            "#define ONEIOS_OP_AE_REGION 0x1Bu\n",
            "#define ONEIOS_OP_ISO 0x1Cu\n",
            "#define ONEIOS_OP_EXPOSURE_DURATION 0x1Du\n",
            "#define ONEIOS_OP_ZOOM 0x1Eu\n",
            "#define ONEIOS_OP_GROUP_ZOOM 0x28u\n",
            "#define ONEIOS_OP_FLASH_MODE 0x1Fu\n",
            "#define ONEIOS_OP_TORCH_LEVEL 0x20u\n",
            "#define ONEIOS_OP_RESET_CONTROLS 0x21u\n",
            "#define ONEIOS_OP_FOCUS_POSITION 0x23u\n",
            "#define ONEIOS_OP_SET_SIZE 0x22u\n",
            "#define ONEIOS_OP_SET_FPS 0x25u\n",
            "#include <objc/message.h>\n",
            "#include <pthread.h>\n",
            "static NSString *const oneiosSecondaryConfig = @\"SynchronizedStreamsSecondaryStreamConfiguration\";\n",
            "struct StreamState;\n",
            "static pthread_mutex_t g_oneios_active_lock = PTHREAD_MUTEX_INITIALIZER;\n",
            "static struct StreamState *g_oneios_active_stream = NULL;\n",
            "// Client-scale base of the DELIVERED multiplexed rear frame, not the last requested lens.\n",
            "static uint32_t g_oneios_mux_client_base_q10000 = 0;\n",
            "static bool g_oneios_logical_mux_ready = false;\n",
            "static struct StreamState *oneios_lock_active_stream(int *outFd);\n",
            "static void oneios_unlock_active_stream(struct StreamState *st);\n",
            "extern const void *FigCaptureSynchronizedStreamsGroupGetClassID(void);"
        ),
        "Foundation import",
    )?;
    out = replace_once(
        &out,
        if multiport {
            concat!(
                "  bool front;\n",
                "  /* The kernel device the stream opens (its byte to the app: 5 back, 6 ultra wide, 7 front),\n",
                "     the Fig port type and the profile's uniqueName (fwprep's iDroidStream, iDroidPortType). */\n",
                "  const char *device;\n  CFStringRef port;\n  CFStringRef unique;\n",
                "  int control; /* fd + 1 while active, zero-initialized by Core Media */"
            )
        } else {
            "  bool front;\n  int control; /* fd + 1 while active, zero-initialized by Core Media */"
        },
        concat!(
            "  bool front;\n",
            "  uint8_t role;\n",
            "  uint8_t physicalRole;\n",
            "  NSDictionary *lensByRole;\n",
            "  struct OneIOSZoomInventory zoomInventory;\n",
            "  uint8_t zoomGroupMask;\n",
            "  // Negotiated on this fd only, after a frame-bound physical member is known.\n",
            "  bool logicalRequested, privateLogicalRequested, sharedArenaReady;\n",
            "  unsigned shuttersPending;\n",
            "  uint16_t privateLogicalModes;\n",
            "  uint8_t logicalRoles;\n",
            "  uint32_t logicalMilli, offeredLogicalMilli, logicalAppliedMilli;\n",
            "  uint8_t logicalZoomWire;\n",
            "  bool appliedZoomRequested, logicalSetterOwns;\n",
            "  uint16_t zoomVideoMode;\n",
            "  uint16_t standbyVideoModes; // Graph-mode declarations, NOT physical capability.\n",
            "  struct OneIOSRateBounds movieRateBounds;\n",
            "  float requestedDisplay, requestedOptical;\n",
            "  bool focusSensor;\n",
            "  uint32_t previewFeedback;\n",
            "  uint8_t feedbackRole;\n",
            "  bool standbyPort;\n",
            "  CFTypeRef streamObject; // Borrowed while the pump owns the stream.\n",
            "  NSString *portType;\n",
            "  NSString *uniqueID;\n",
            "  uint32_t sensorID;\n",
            "  NSArray *supportedFormats;\n",
            "  NSSet *videoFormatNames;\n",
            "  int fallbackVideoWidth, fallbackVideoHeight, fallbackVideoFPS;\n",
            "  int formatIndex, videoWidth, videoHeight, videoFPS;\n",
            "  int wireWidth, wireHeight, wireFPS; // Snapshot at Start, before later graph writes.\n",
            "  bool wireMovieOnly, wireNativeStart; // Atomic movie intent, independent of later legacy AE hints.\n",
            "  bool sharedOfferRequested, photoStillRequested;\n",
            "  uint8_t photoHiresMask, photoHiresSelected;\n",
            "  bool photoDefaultHires;\n",
            "  struct OneIOSPhoto24Fallback photo24Fallback;\n",
            "  bool photo24FallbackActive;\n",
            "  uint64_t photo24AttemptRevision;\n",
            "  bool highresDelivering, photo48RebindBlocked;\n",
            "  unsigned outputWrites; // Maps supplied since the last Stop.\n",
            "  uint64_t outputRevision; // Monotonic admission token, not consumed by pump.\n",
            "  struct OneIOSPoolStartup recordPoolStartup;\n",
            "  struct OneIOSRecordingState recordingObserved;\n",
            "  bool separateVideoTransport;\n",
            "  bool formatRestartPending;\n",
            "  bool opening;\n",
            "  uint64_t openingSession; // Generation-owned in-flight socket open.\n",
            "  float zoomFactor;\n",
            "  float groupWideBase, clientZoom;\n",
            "  uint16_t exposureBiasQ8; // Fig linear gain, zero means unset.\n",
            "  int32_t iso;\n",
            "  int64_t exposureDurationNs;\n",
            "  uint8_t aeMode;\n",
            "  bool hasAeMode;\n",
            "  bool aeLocked;\n",
            "  bool hasAeLock;\n",
            "  uint8_t afMode;\n",
            "  bool hasAfMode;\n",
            "  bool smoothFocus, nearFocus;\n",
            "  float focusPosition;\n",
            "  bool hasFocusPosition;\n",
            "  uint8_t flashMode;\n",
            "  bool hasFlashMode;\n",
            "  int32_t afRegion[5];\n",
            "  bool hasAfRegion;\n",
            "  int32_t aeRegion[5];\n",
            "  bool hasAeRegion;\n",
            "  bool aeFollowsFocus;\n",
            "  int control; /* fd + 1 while active, zero-initialized by Core Media */"
        ),
        "StreamState fields",
    )?;
    out = replace_once(
        &out,
        "static int stream_copy(CFTypeRef o, CFStringRef k, CFAllocatorRef a,\n                       CFTypeRef *out) {",
        concat!(
            include_str!("../../../../../userland/camera-zoom/route_metadata.inc"),
            include_str!("../../../../../userland/ikernel-camera/formats.inc"),
            include_str!("../../../../../userland/ikernel-camera/movie_rate_set.inc"),
            "\n",
            r#"// Public monotonic clock and typed Fig property; never infer recording from preview or FPS alone.
static uint64_t oneios_record_pool_now(void) {
  struct timespec now;
  if (clock_gettime(CLOCK_MONOTONIC, &now) != 0 || now.tv_sec < 0 ||
      (uint64_t)now.tv_sec > (UINT64_MAX - UINT64_C(999999999)) / UINT64_C(1000000000))
    return 0;
  return (uint64_t)now.tv_sec * UINT64_C(1000000000) + (uint64_t)now.tv_nsec;
}
static bool oneios_record_pool_contract(const struct StreamState *state) {
  return oneios_pool_startup_contract(state->separateVideoTransport, state->zoomInventory.hasModeTable,
      state->physicalRole == ONEIOS_ROLE_WIDE, state->front,
      oneios_role_supports_movie(&state->zoomInventory, ONEIOS_ROLE_WIDE, oneios_video_tuple(1920, 1080, 60)));
}
// Observe only currently accepted typed Fig writes as evidence, without
// extending the existing HD60-capable object's advertised property ABI.
// Unsupported typed attempts are logged, but remain unsupported.
static bool oneios_recording_transport_locked(const struct StreamState *state) {
  return state->control && state->pumping && !state->opening && !state->standbyPort && !state->formatRestartPending;
}
static bool oneios_recording_live_locked(const struct StreamState *state) {
  if (!oneios_recording_transport_locked(state)) return false;
  pthread_mutex_lock(&g_oneios_active_lock);
  bool live = g_oneios_active_stream == state;
  pthread_mutex_unlock(&g_oneios_active_lock);
  return live;
}
static bool oneios_record_pool_eligible_locked(const struct StreamState *state) {
  // Start with the exact handset path that has measured pressure: rear wide,
  // a live fixed-rate 1920x1080 movie transport, and confirmed physical feedback.
  return oneios_record_pool_contract(state) && oneios_recording_transport_locked(state) &&
         state->role == ONEIOS_ROLE_WIDE && state->feedbackRole == ONEIOS_ROLE_WIDE &&
         oneios_profiled_movie_locked(state) &&
         state->videoWidth == 1920 && state->videoHeight == 1080 && state->videoFPS == 60 &&
         state->wireWidth == 1920 && state->wireHeight == 1080 && state->wireFPS == 60;
}
static size_t oneios_record_pool_sample_bytes(CVPixelBufferRef pixel) {
  if (!pixel || CVPixelBufferGetWidth(pixel) != 1920 || CVPixelBufferGetHeight(pixel) != 1080 ||
      CVPixelBufferGetPlaneCount(pixel) != 2) return 0;
  if (!oneios_processed_nv12_format(CVPixelBufferGetPixelFormatType(pixel))) return 0;
  IOSurfaceRef surface = CVPixelBufferGetIOSurface(pixel);
  if (!surface) return 0; // Cannot bound an unknown backing allocation.
  size_t bytes = IOSurfaceGetAllocSize(surface);
  if (!bytes || bytes > OneIOSPoolSampleBytes) return 0;
  return bytes;
}
// A negotiated logical PRIVATE group is owned by the physical wide master;
// active optical member may change without changing that graph's primary pool.
static bool oneios_private_primary_recording_locked(const struct StreamState *state,
    uint64_t session,uint64_t revision,uint64_t sequence) {
  return state->session==session && state->outputRevision==revision &&
      oneios_recording_transport_locked(state) && !state->front && state->physicalRole==ONEIOS_ROLE_WIDE &&
      state->privateLogicalRequested && state->sharedArenaReady &&
      state->logicalRoles==OneIOSLogicalRearRoles && state->wireWidth==3840 &&
      state->wireHeight==2160 && state->wireFPS==60 &&
      oneios_recording_current(&state->recordingObserved,true,session,revision)==OneIOSRecordingActive &&
      state->recordingObserved.sequence==sequence;
}
static unsigned oneios_private_primary_minimum(CVPixelBufferPoolRef pool) {
  if (!pool) return 0;
  CFDictionaryRef attrs=CVPixelBufferPoolGetAttributes(pool);
  if (!attrs || CFGetTypeID(attrs)!=CFDictionaryGetTypeID()) return 0;
  CFTypeRef value=CFDictionaryGetValue(attrs,kCVPixelBufferPoolMinimumBufferCountKey);
  int64_t minimum=0;
  if (!value || CFGetTypeID(value)!=CFNumberGetTypeID() ||
      CFNumberIsFloatType((CFNumberRef)value) ||
      !CFNumberGetValue((CFNumberRef)value,kCFNumberSInt64Type,&minimum) ||
      minimum<=0 || minimum>UINT_MAX) return 0;
  return (unsigned)minimum;
}
static size_t oneios_private_primary_sample_bytes(CVPixelBufferRef pixel) {
  if (!oneios_processed_nv12_output(pixel) ||
      CVPixelBufferGetWidthOfPlane(pixel,0)!=3840 ||
      CVPixelBufferGetHeightOfPlane(pixel,0)!=2160) return 0;
  IOSurfaceRef surface=CVPixelBufferGetIOSurface(pixel);
  return surface ? IOSurfaceGetAllocSize(surface) : 0;
}
"#,
            "static int stop_stream(CFTypeRef stream);\n",
            "static int oneios_start_session(CFTypeRef stream, uint64_t restart);\n",
            "static void oneios_unpublish_locked(struct StreamState *state) {\n",
            "  if (state->logicalRoles) {\n",
            "    bool keep = oneios_preserve_movie_zoom_for_restart(state);\n",
            "    if (!keep && state->photoDefaultHires && state->formatRestartPending && !state->wireFPS && !state->zoomVideoMode && (state->logicalRoles==OneIOSLogicalRearRoles || (state->photoHiresSelected==2 && state->logicalRoles==oneios_role_bit(ONEIOS_ROLE_WIDE))) && oneios_group_photo_candidate(state) && oneios_logical_milli(state->requestedDisplay)) {\n",
            "      uint8_t intended=oneios_choose_zoom_role(&state->zoomInventory,state->zoomGroupMask,0,state->requestedDisplay);\n",
            "      if (intended) { state->role=intended;state->requestedOptical=0;keep=true; }\n",
            "    }\n",
            "    if (!keep) { state->requestedDisplay = state->requestedOptical = 0; state->zoomFactor = 1; }\n",
            "    state->clientZoom = 0; state->feedbackRole = 0;\n",
            "  }\n",
            "  state->logicalRequested = state->privateLogicalRequested = state->sharedArenaReady = state->photoStillRequested = false; state->shuttersPending = 0; state->logicalRoles = 0; state->logicalMilli = state->offeredLogicalMilli = state->logicalAppliedMilli = 0;\n",
            "  state->logicalZoomWire = OneIOSZoomWireUnknown; state->appliedZoomRequested = state->logicalSetterOwns = false;\n",
            "  state->photoHiresSelected = 0; state->highresDelivering=false; state->photo24FallbackActive=false; state->photo24AttemptRevision=0;\n",
            "  pthread_mutex_lock(&g_oneios_active_lock);\n",
            "  if (g_oneios_active_stream == state) {\n",
            "    g_oneios_active_stream = NULL;\n",
            "    __atomic_store_n(&g_oneios_mux_client_base_q10000, 0, __ATOMIC_RELAXED);\n",
            "  }\n",
            "  pthread_mutex_unlock(&g_oneios_active_lock);\n",
            "}\n",
            "static void oneios_publish_mux_base_locked(struct StreamState *state) {\n",
            "  pthread_mutex_lock(&g_oneios_active_lock);\n",
            "  if (g_oneios_active_stream == state) {\n",
            "    uint8_t delivered = state->physicalRole == ONEIOS_ROLE_WIDE && state->groupWideBase > 0\n",
            "                      ? state->feedbackRole : 0;\n",
            "    float base = oneios_feedback_client_base(&state->zoomInventory, delivered,\n",
            "        state->requestedDisplay, state->requestedOptical);\n",
            "    if (state->logicalRoles && state->logicalMilli) {\n",
            "      // Keep HAL evidence separate from the BW crop neutralizer. During a\n",
            "      // zoom-in, a smaller applied ratio must not induce a second digital crop;\n",
            "      // during zoom-out, retain the last admitted HAL base until pixels arrive.\n",
            "      if (state->logicalZoomWire == OneIOSZoomWireUnknown) {\n",
            "        pthread_mutex_unlock(&g_oneios_active_lock); return;\n",
            "      }\n",
            "      base = (float)state->logicalMilli / 1000.0f;\n",
            "      if (state->logicalZoomWire == OneIOSZoomWireApplied)\n",
            "        base = fmaxf(base, (float)state->logicalAppliedMilli / 1000.0f);\n",
            "    }\n",
            "    __atomic_store_n(&g_oneios_mux_client_base_q10000, (uint32_t)lroundf(base * 10000.0f), __ATOMIC_RELAXED);\n",
            "  }\n",
            "  pthread_mutex_unlock(&g_oneios_active_lock);\n",
            "}\n",
            "static bool oneios_selector_accepts_zoom(const struct StreamState *state, float zoom) {\n",
            "  return !(((state->logicalRoles && state->logicalZoomWire == OneIOSZoomWireApplied) || (state->photoHiresSelected==1 && state->logicalRequested)) && state->logicalSetterOwns) && state->clientZoom != zoom;\n",
            "}\n",
            "static void oneios_commit_logical_zoom_locked(struct StreamState *state, int applied) {\n",
            "  if (!state->logicalRoles) return;\n",
            "  state->logicalZoomWire = applied < 0 ? OneIOSZoomWireLegacy : OneIOSZoomWireApplied;\n",
            "  if (applied > 0) state->logicalAppliedMilli = (uint32_t)applied;\n",
            "  oneios_publish_mux_base_locked(state);\n",
            "}\n",
            "static bool oneios_send_ctrl(int fd, uint8_t opcode, const void *payload, uint8_t len) {\n",
            "  if (fd < 0 || len > 64) return false;\n",
            "  uint8_t pkt[66];\n",
            "  pkt[0] = opcode;\n",
            "  pkt[1] = len;\n",
            "  if (len > 0 && payload) memcpy(pkt + 2, payload, len);\n",
            "  size_t total = (size_t)len + 2;\n",
            "  size_t sent = 0;\n",
            "  while (sent < total) {\n",
            "    ssize_t n = send(fd, pkt + sent, total - sent, MSG_DONTWAIT);\n",
            "    if (n < 0 && errno == EINTR) continue;\n",
            "    if (n <= 0) break;\n",
            "    sent += (size_t)n;\n",
            "  }\n",
            "  // A future control must not be read as the tail of an incomplete value.\n",
            "  if (sent && sent != total) shutdown(fd, SHUT_RDWR);\n",
            "  return sent == total;\n",
            "}\n",
            "static bool oneios_send_u8_ctrl(int fd, uint8_t op, uint8_t v) {\n",
            "  return oneios_send_ctrl(fd, op, &v, 1);\n",
            "}\n",
            "static void oneios_send_i32_ctrl(int fd, uint8_t op, int32_t v) {\n",
            "  oneios_send_ctrl(fd, op, &v, 4);\n",
            "}\n",
            "static bool oneios_send_u32_ctrl(int fd, uint8_t op, uint32_t v) {\n",
            "  return oneios_send_ctrl(fd, op, &v, 4);\n",
            "}\n",
            include_str!("../../../../../userland/camera-zoom/startup_options.inc"),
            include_str!("../../../../../userland/camera-zoom/private_startup_options.inc"),
            include_str!("../../../../../userland/camera-zoom/photo_startup_options.inc"),
            "static bool oneios_positive_u32(id value, uint32_t *out) {\n",
            "  if (![value isKindOfClass:[NSNumber class]]) return false;\n",
            "  double number = [(NSNumber *)value doubleValue];\n",
            "  if (!isfinite(number) || number < 1.0 || number > UINT32_MAX || floor(number) != number) return false;\n",
            "  *out = (uint32_t)number;\n",
            "  return true;\n",
            "}\n",
            r#"static bool oneios_photo_still_geometry(id still, uint32_t *w, uint32_t *h) {
  if (![still isKindOfClass:[NSDictionary class]]) return false;
  id pool=still[@"BufferPool"];
  if (!pool) return oneios_positive_u32(still[@"Width"],w) && oneios_positive_u32(still[@"Height"],h);
  if (CFGetTypeID((CFTypeRef)pool)!=CVPixelBufferPoolGetTypeID()) return false;
  NSDictionary *attrs=(NSDictionary *)CVPixelBufferPoolGetPixelBufferAttributes((CVPixelBufferPoolRef)pool);
  return oneios_positive_u32(attrs[(id)kCVPixelBufferWidthKey],w) &&
      oneios_positive_u32(attrs[(id)kCVPixelBufferHeightKey],h) &&
      (!still[@"Width"] || [still[@"Width"] isEqual:@(*w)]) &&
      (!still[@"Height"] || [still[@"Height"] isEqual:@(*h)]);
}
static bool oneios_photo24_selected_locked(struct StreamState *state) {
  return state->photoDefaultHires && state->formatIndex>=0 &&
      (NSUInteger)state->formatIndex<state->supportedFormats.count &&
      oneios_photo24_native_format(state->supportedFormats[(NSUInteger)state->formatIndex]);
}
static id oneios_selected_photo_format_locked(struct StreamState *state) {
  if (state->formatIndex<0 || (NSUInteger)state->formatIndex>=state->supportedFormats.count) return nil;
  return state->supportedFormats[(NSUInteger)state->formatIndex];
}
static bool oneios_photo48_selected_locked(struct StreamState *state) {
  return (state->photoHiresMask&2) && oneios_photo48_native_format(oneios_selected_photo_format_locked(state));
}
static bool oneios_photo24_mandatory_locked(struct StreamState *state) {
  if (oneios_photo48_format(oneios_selected_photo_format_locked(state))) return false; // never downgrade explicit48
  // Native full-group intent is not the same as the ability to start it.
  // Do not let missing mux/calibration/feedback silently authorize 12MP.
  return oneios_photo24_required(state->photoDefaultHires,state->zoomVideoMode!=0,state->front,
      state->physicalRole==ONEIOS_ROLE_WIDE,state->standbyPort,
      state->zoomGroupMask==OneIOSLogicalRearRoles);
}
static void oneios_photo24_failure_locked(struct StreamState *state, const char *reason) {
  if (!oneios_photo24_mandatory_locked(state) || !oneios_group_photo_candidate(state)) return;
  oneios_photo24_note_failure(&state->photo24Fallback,oneios_record_pool_now(),state->session,state->outputRevision,state->groupWideBase,state->physicalRole);
  os_log(OS_LOG_DEFAULT,"oneios-camera-photo24: confirmed failure=%{public}s; awaiting native 12MP rebind",reason);
}
static void oneios_photo24_failure_live(struct StreamState *state, uint64_t session, uint64_t revision, const char *reason) {
  pthread_mutex_lock(&state->lock);
  if (state->session==session && state->control && state->photoHiresSelected==1 &&
      revision==state->outputRevision)
    oneios_photo24_failure_locked(state,reason);
  pthread_mutex_unlock(&state->lock);
}
static bool oneios_photo_bound_nv12(id still, uint32_t *w, uint32_t *h) {
  // Dimensions without an actual typed pool may provision preview, never a shutter.
  if (!oneios_photo_still_geometry(still,w,h) || !still[@"BufferPool"]) return false;
  CVPixelBufferPoolRef pool=(CVPixelBufferPoolRef)still[@"BufferPool"];
  CFDictionaryRef attrs=CVPixelBufferPoolGetPixelBufferAttributes(pool);
  return attrs && CFDictionaryGetValue(attrs,kCVPixelBufferPixelFormatTypeKey) && oneios_still_pool_allows_nv12(pool);
}
static BOOL oneios_photo24_exact_native12_locked(struct StreamState *state, id still) {
  if (state->formatIndex<0 || (NSUInteger)state->formatIndex>=state->supportedFormats.count ||
      ![state->supportedFormats[(NSUInteger)state->formatIndex][@"FormatName"] isEqual:@"4000x3000"]) return NO;
  uint32_t w=0,h=0;
  return oneios_photo_bound_nv12(still,&w,&h) && w==4000 && h==3000;
}
// A refused native Start with an unusable, enabled Photo24 still pool is
// actual 24MP graph failure. Ordinary12 requests and unrelated preview
// setup/transport failures cannot arm the permit.
static bool oneios_photo24_binding_failed_locked(struct StreamState *state) {
  if (!oneios_photo24_selected_locked(state) || !oneios_photo24_mandatory_locked(state) || !oneios_group_photo_candidate(state)) return false;
  id enabled=state->properties[@"VideoOutputsEnabled"];
  id configs=state->properties[@"VideoOutputConfigurations"];
  id still=[configs isKindOfClass:[NSDictionary class]] ? configs[@"StillImage"] : nil;
  if (![enabled isKindOfClass:[NSDictionary class]] || ![enabled[@"StillImage"] respondsToSelector:@selector(boolValue)] ||
      ![enabled[@"StillImage"] boolValue] || ![still isKindOfClass:[NSDictionary class]]) return false;
  id pool=still[@"BufferPool"];
  // A missing/unbound pool can be an ordinary asynchronous Fig update.
  // Only an actual incompatible pool at a rejected Start is 24-specific.
  if (!pool || pool==[NSNull null] || CFGetTypeID((CFTypeRef)pool)!=CVPixelBufferPoolGetTypeID()) return false;
  uint32_t w=0,h=0,rw=0,rh=0;
  bool known=oneios_photo_still_geometry(still,&w,&h);
  // The canonical sensor row is also valid for standalone/authorized12.
  // A plain 12MP graph is not evidence of a failed 24MP request.
  uint8_t poolCode=oneios_highres_native_code(w,h);
  uint8_t requestCode=oneios_positive_u32(still[@"Width"],&rw) && oneios_positive_u32(still[@"Height"],&rh)
      ? oneios_highres_native_code(rw,rh) : 0;
  // Reject stale source-sized 50 requests as 50 intent too, never a 24 failure.
  return oneios_photo24_binding_failure(requestCode==1,poolCode==1,requestCode==2||poolCode==2||
      oneios_highres_photo_code(rw,rh)==2||oneios_highres_photo_code(w,h)==2,
      !known || poolCode!=1 || !oneios_still_pool_allows_nv12((CVPixelBufferPoolRef)pool));
}
static bool oneios_hires_output_current_locked(struct StreamState *state) {
  if (!state->photo24FallbackActive && !state->photoHiresSelected && (!state->separateVideoTransport || state->zoomVideoMode)) return true;
  id configs=state->properties[@"VideoOutputConfigurations"];
  id still=[configs isKindOfClass:[NSDictionary class]] ? configs[@"StillImage"] : nil;
  uint32_t w=0,h=0;
  bool known=oneios_photo_still_geometry(still,&w,&h);
  if (state->photo24FallbackActive)
    return !state->photo48RebindBlocked && oneios_photo24_mandatory_locked(state) && oneios_group_photo_candidate(state) && oneios_photo24_exact_native12_locked(state,still);
  if (!state->photoHiresSelected && (oneios_photo24_mandatory_locked(state) ||
      oneios_photo48_format(oneios_selected_photo_format_locked(state)))) return false;
  if (oneios_photo24_selected_locked(state) && !state->photoHiresSelected)
    return oneios_photo24_exact_native12_locked(state,still); // genuine standalone, not group
  // A late resolution change needs a new native session, not a fake enlarged still.
  if (state->photoHiresSelected) {
    bool bound=oneios_photo_bound_nv12(still,&w,&h);
    return !(state->photoHiresSelected==1 && state->photo48RebindBlocked) &&
        (state->photoHiresSelected==2)==oneios_photo48_selected_locked(state) &&
        oneios_highres_shutter_geometry_ready(state->photoHiresSelected,bound,w,h);
  }
  return (!known && !state->photoHiresMask) || (known && (uint64_t)w*h<=4096u*3072u);
}
"#,
            "static void oneios_requested_modes_locked(struct StreamState *state, int wire[3], bool strict) {\n",
            "  id outputValue = state->properties[@\"VideoOutputConfigurations\"];\n",
            "  NSDictionary *outputs = [outputValue isKindOfClass:[NSDictionary class]] ? outputValue : nil;\n",
            "  id primaryValue = outputs[@\"PrimaryScaler\"];\n",
            "  NSDictionary *primary = [primaryValue isKindOfClass:[NSDictionary class]] ? primaryValue : nil;\n",
            "  if ((strict || state->separateVideoTransport) && state->zoomVideoMode) {\n",
            "    wire[0] = state->videoWidth; wire[1] = state->videoHeight;\n",
            "    wire[2] = strict ? oneios_profiled_wire_rate(true, state->separateVideoTransport, true, wire[0], wire[1], state->videoFPS) : state->videoFPS;\n",
            "    return;\n",
            "  }\n",
            "  uint32_t width, height;\n",
            "  if (oneios_positive_u32(primary[@\"Width\"], &width) &&\n",
            "      oneios_positive_u32(primary[@\"Height\"], &height))\n",
            "  {\n",
            "    wire[0] = (int)width; wire[1] = (int)height;\n",
            "  }\n",
            "  else if (state->videoWidth > 0 && state->videoHeight > 0) {\n",
            "    wire[0] = state->videoWidth; wire[1] = state->videoHeight;\n",
            "  }\n",
            "  if (strict || state->separateVideoTransport) return;  // Photo: keep still-capable HAL session\n",
            "  uint32_t minFps, maxFps;\n",
            "  if (oneios_positive_u32(state->properties[@\"MinimumFrameRate\"], &minFps) &&\n",
            "      oneios_positive_u32(state->properties[@\"MaximumFrameRate\"], &maxFps) && minFps == maxFps)\n",
            "  {\n",
            "    wire[2] = (int)maxFps;\n",
            "  }\n",
            "  else if (state->videoFormatNames.count > 0 && state->videoFPS > 0) {\n",
            "    wire[2] = state->videoFPS;\n",
            "  }\n",
            "}\n",
            "static void oneios_send_f32_ctrl(int fd, uint8_t op, float v) {\n",
            "  oneios_send_ctrl(fd, op, &v, 4);\n",
            "}\n",
            "static void oneios_send_i64_ctrl(int fd, uint8_t op, int64_t v) {\n",
            "  oneios_send_ctrl(fd, op, &v, 8);\n",
            "}\n",
            "static void oneios_send_region_ctrl(int fd, uint8_t op, const int32_t r[5]) {\n",
            "  oneios_send_ctrl(fd, op, r, 20);\n",
            "}\n",
            "static bool oneios_num_double(id obj, double *outVal) {\n",
            "  if (!obj || ![obj isKindOfClass:[NSNumber class]]) return false;\n",
            "  double d = [(NSNumber *)obj doubleValue];\n",
            "  if (isnan(d) || isinf(d)) return false;\n",
            "  if (outVal) *outVal = d;\n",
            "  return true;\n",
            "}\n",
            "static int32_t oneios_norm10k(double v) {\n",
            "  if (v < 0.0) v = 0.0;\n",
            "  if (v > 1.0) v = 1.0;\n",
            "  return (int32_t)llround(v * 10000.0);\n",
            "}\n",
            "static bool oneios_parse_region(CFTypeRef v, int32_t out[5]) {\n",
            "  if (!v || ![(id)v isKindOfClass:[NSDictionary class]]) return false;\n",
            "  NSDictionary *d = (NSDictionary *)v;\n",
            "  NSDictionary *rect = d;\n",
            "  for (NSString *subKey in @[@\"Region\", @\"Rect\", @\"Window\", @\"FocusWindow\", @\"MeteringRect\"]) {\n",
            "    if ([d[subKey] isKindOfClass:[NSDictionary class]]) {\n",
            "      rect = d[subKey];\n",
            "      break;\n",
            "    }\n",
            "  }\n",
            "  double x = 0.0, y = 0.0, w = 0.0, h = 0.0;\n",
            "  bool hasX = oneios_num_double(rect[@\"X\"], &x) || oneios_num_double(rect[@\"x\"], &x);\n",
            "  bool hasY = oneios_num_double(rect[@\"Y\"], &y) || oneios_num_double(rect[@\"y\"], &y);\n",
            "  bool hasW = oneios_num_double(rect[@\"Width\"], &w) || oneios_num_double(rect[@\"width\"], &w)\n",
            "      || oneios_num_double(rect[@\"W\"], &w) || oneios_num_double(rect[@\"w\"], &w);\n",
            "  bool hasH = oneios_num_double(rect[@\"Height\"], &h) || oneios_num_double(rect[@\"height\"], &h)\n",
            "      || oneios_num_double(rect[@\"H\"], &h) || oneios_num_double(rect[@\"h\"], &h);\n",
            "  if (!hasX || !hasY) return false;\n",
            "  if (!hasW || !hasH || w <= 0.0 || h <= 0.0) {\n",
            "    /* Point-of-interest fallback: create a 15%x15% metering box around (x, y). */\n",
            "    double half = 0.075;\n",
            "    double x0 = x - half, y0 = y - half, x1 = x + half, y1 = y + half;\n",
            "    out[0] = oneios_norm10k(x0);\n",
            "    out[1] = oneios_norm10k(y0);\n",
            "    out[2] = oneios_norm10k(x1);\n",
            "    out[3] = oneios_norm10k(y1);\n",
            "  } else {\n",
            "    out[0] = oneios_norm10k(x);\n",
            "    out[1] = oneios_norm10k(y);\n",
            "    out[2] = oneios_norm10k(x + w);\n",
            "    out[3] = oneios_norm10k(y + h);\n",
            "  }\n",
            "  if (out[2] <= out[0]) out[2] = out[0] < 10000 ? out[0] + 1 : 10000;\n",
            "  if (out[3] <= out[1]) out[3] = out[1] < 10000 ? out[1] + 1 : 10000;\n",
            "  double wt = 1000.0;\n",
            "  if (oneios_num_double(rect[@\"Weight\"], &wt) || oneios_num_double(rect[@\"weight\"], &wt)) {\n",
            "    if (wt <= 1.0 && wt > 0.0) wt *= 1000.0;\n",
            "  }\n",
            "  int32_t iw = (int32_t)llround(wt);\n",
            "  out[4] = iw < 0 ? 0 : (iw > 1000 ? 1000 : iw);\n",
            "  return true;\n",
            "}\n",
            "static int64_t oneios_parse_duration_ns(CFTypeRef v) {\n",
            "  if (!v) return 0;\n",
            "  if ([(id)v isKindOfClass:[NSDictionary class]]) {\n",
            "    NSDictionary *d = (NSDictionary *)v;\n",
            "    double val = 0.0, scale = 0.0;\n",
            "    if (oneios_num_double(d[@\"value\"], &val) && oneios_num_double(d[@\"timescale\"], &scale) && scale > 0.0) {\n",
            "      if (val <= 0.0) return 0;\n",
            "      return (int64_t)llround((val / scale) * 1000000000.0);\n",
            "    }\n",
            "    return 0;\n",
            "  }\n",
            "  double num = 0.0;\n",
            "  if (!oneios_num_double((id)v, &num) || num <= 0.0) return 0;\n",
            "  if (num <= 60.0) return (int64_t)llround(num * 1000000000.0);\n",
            "  if (num <= 60000000.0) return (int64_t)llround(num * 1000.0);\n",
            "  return (int64_t)llround(num);\n",
            "}\n",
            "static bool oneios_focus_position_key(CFStringRef key) {\n",
            "  return key && (CFEqual(key, CFSTR(\"FocusPosition\")) || CFEqual(key, CFSTR(\"LensPosition\"))\n",
            "             || CFEqual(key, CFSTR(\"ManualFocusPosition\")));\n",
            "}\n",
            "static void oneios_set_focus_position_locked(struct StreamState *state, int fd, double pos) {\n",
            "  if (!isfinite(pos) || pos < 0.0 || pos > 1.0) return;\n",
            "  state->afMode = 0u;\n",
            "  state->hasAfMode = true;\n",
            "  state->focusPosition = (float)pos;\n",
            "  state->hasFocusPosition = true;\n",
            "  oneios_send_f32_ctrl(fd, ONEIOS_OP_FOCUS_POSITION, state->focusPosition);\n",
            "}\n",
            "// FigImageControl_SetExposureBias writes round(256 * exp2(EV)), including in command dictionaries.\n",
            "// Cache that exact representation so the BW request and its Fig echo produce only one HAL update.\n",
            "static int32_t oneios_bias_milli_ev(uint16_t gain) {\n",
            "  return (int32_t)lround(log2(gain / 256.0) * 1000.0);\n",
            "}\n",
            "static void oneios_set_bias_locked(struct StreamState *state, int fd, double value, bool isGain) {\n",
            "  if (!isfinite(value)) return;\n",
            "  if (isGain) {\n",
            "    if (value < 1 || value > 65535 || value != trunc(value)) return;\n",
            "  } else {\n",
            "    if (value < -8 || value > 8) return;\n",
            "    value = fmin(65535.0, round(256.0 * exp2(value)));\n",
            "  }\n",
            "  uint16_t gain = (uint16_t)value;\n",
            "  if (state->exposureBiasQ8 == gain) return;\n",
            "  state->exposureBiasQ8 = gain;\n",
            "  oneios_send_i32_ctrl(fd, ONEIOS_OP_AE_BIAS, oneios_bias_milli_ev(gain));\n",
            "}\n",
            "static void oneios_meter_locked(struct StreamState *state, int fd, const int32_t *region, bool fromFocus) {\n",
            "  int32_t clear[5] = {0};\n",
            "  bool active = region && region[4] > 0;\n",
            "  state->aeFollowsFocus = fromFocus && active;\n",
            "  if (state->hasAeRegion == active && (!active || !memcmp(state->aeRegion, region, sizeof(clear)))) return;\n",
            "  state->hasAeRegion = active;\n",
            "  memcpy(state->aeRegion, active ? region : clear, sizeof(clear));\n",
            "  oneios_send_region_ctrl(fd, ONEIOS_OP_AE_REGION, state->aeRegion);\n",
            "}\n",
            "// Camera2 MACRO is a one-shot scan. Smooth continuous requests use the video servo.\n",
            "static uint8_t oneios_af_mode(struct StreamState *state, bool continuous) {\n",
            "  return continuous ? (state->smoothFocus ? 3u : 4u) : (state->nearFocus ? 2u : 1u);\n",
            "}\n",
            "static void oneios_auto_focus_locked(struct StreamState *state, int fd, bool continuous, const int32_t *region) {\n",
            "  uint8_t mode = oneios_af_mode(state, continuous);\n",
            "  if (!state->hasAfMode || state->afMode != mode || state->hasFocusPosition) {\n",
            "    state->afMode = mode;\n",
            "    state->hasAfMode = true;\n",
            "    state->hasFocusPosition = false;\n",
            "    oneios_send_u8_ctrl(fd, ONEIOS_OP_AF_MODE, mode);\n",
            "  }\n",
            "  if (region && (!state->hasAfRegion || memcmp(state->afRegion, region, sizeof(state->afRegion)))) {\n",
            "    memcpy(state->afRegion, region, sizeof(state->afRegion));\n",
            "    state->hasAfRegion = true;\n",
            "    oneios_send_region_ctrl(fd, ONEIOS_OP_AF_REGION, region);\n",
            "  }\n",
            "  // Stock Camera can deliver only the tap's focus rectangle. Respect a separate AE point.\n",
            "  if (continuous && state->aeFollowsFocus) oneios_meter_locked(state, fd, NULL, false);\n",
            "  if (!continuous && region && (!state->hasAeRegion || state->aeFollowsFocus))\n",
            "    oneios_meter_locked(state, fd, region, true);\n",
            "  // START is an edge, even at the same point. The helper returns it to IDLE itself.\n",
            "  if (!continuous) oneios_send_u8_ctrl(fd, ONEIOS_OP_AF_TRIGGER, 1u);\n",
            "}\n",
            "static bool oneios_group_role_exact_locked(struct StreamState *state, int fd, uint8_t role, bool grouped) {\n",
            "  if (state->front || role == ONEIOS_ROLE_FRONT) return false;\n",
            "  role = oneios_effective_group_role(state->role, role, grouped);\n",
            "  if (state->photoHiresSelected==2) return role==ONEIOS_ROLE_WIDE;\n",
            "  uint8_t members = state->zoomGroupMask ?: state->zoomInventory.present;\n",
            "  if (state->logicalRoles || (state->photoHiresSelected==1 && state->logicalRequested)) {\n",
            "    // Fig may select the Tele graph port while a logical parent continues on Back.\n",
            "    // The global zoom setter drives the HAL; a port echo is not a lens observation.\n",
            "    return grouped && members == OneIOSLogicalRearRoles && (!state->logicalRoles || state->logicalRoles == members) && (members & oneios_role_bit(role));\n",
            "  }\n",
            "  if (!oneios_group_movie_route_allowed(&state->zoomInventory, members, role, state->zoomVideoMode, state->standbyVideoModes) &&\n",
            "      !(grouped && fd < 0 && oneios_can_try_group_for_missing_physical(state, members, role, state->zoomVideoMode))) return false;\n",
            "  if (state->role == role) return true;\n",
            "  if (fd >= 0 && !oneios_send_u8_ctrl(fd, ONEIOS_OP_SELECT_ROLE, role)) return false;\n",
            "  state->role = role;\n",
            "  oneios_scope_movie_bounds(&state->movieRateBounds, role, true);\n",
            "  state->requestedDisplay = state->requestedOptical = 0;\n",
            "  state->zoomFactor = 1.0f;\n",
            "  oneios_publish_mux_base_locked(state);\n",
            "  return true;\n",
            "}\n",
            "static bool oneios_group_role_locked(struct StreamState *state, int fd, uint8_t role) {\n",
            "  return oneios_group_role_exact_locked(state, fd, role, true);\n",
            "}\n",
            "static void oneios_replay_controls_locked(struct StreamState *state, int fd) {\n",
            "  if (fd < 0) return;\n",
            "  if (state->hasAfMode && !state->hasFocusPosition) oneios_send_u8_ctrl(fd, ONEIOS_OP_AF_MODE, state->afMode);\n",
            "  if (state->hasAfRegion) oneios_send_region_ctrl(fd, ONEIOS_OP_AF_REGION, state->afRegion);\n",
            "  if (!state->hasFocusPosition && state->hasAfMode && (state->afMode == 1u || state->afMode == 2u))\n",
            "    oneios_send_u8_ctrl(fd, ONEIOS_OP_AF_TRIGGER, 1u);\n",
            "  if (state->hasFocusPosition) oneios_send_f32_ctrl(fd, ONEIOS_OP_FOCUS_POSITION, state->focusPosition);\n",
            "  if (state->hasAeMode) oneios_send_u8_ctrl(fd, ONEIOS_OP_AE_MODE, state->aeMode);\n",
            "  if (state->hasAeLock) oneios_send_u8_ctrl(fd, ONEIOS_OP_AE_LOCK, state->aeLocked ? 1u : 0u);\n",
            "  if (state->exposureBiasQ8)\n",
            "    oneios_send_i32_ctrl(fd, ONEIOS_OP_AE_BIAS, oneios_bias_milli_ev(state->exposureBiasQ8));\n",
            "  if (state->hasAeRegion) oneios_send_region_ctrl(fd, ONEIOS_OP_AE_REGION, state->aeRegion);\n",
            "  if (state->iso > 0) oneios_send_i32_ctrl(fd, ONEIOS_OP_ISO, state->iso);\n",
            "  if (state->exposureDurationNs > 0)\n",
            "    oneios_send_i64_ctrl(fd, ONEIOS_OP_EXPOSURE_DURATION, state->exposureDurationNs);\n",
            "  // The camera graph applies digital zoom relative to the selected lens. Keep the\n",
            "  // HAL at its native field so preview and stills are not cropped twice.\n",
            "  oneios_send_u32_ctrl(fd, ONEIOS_OP_ZOOM, 1000u);\n",
            "  if (state->hasFlashMode) oneios_send_u8_ctrl(fd, ONEIOS_OP_FLASH_MODE, state->flashMode);\n",
            "  if (state->torchLevel > 0.0f) {\n",
            "    uint32_t tm = (uint32_t)lroundf(state->torchLevel * 1000.0f);\n",
            "    oneios_send_u32_ctrl(fd, ONEIOS_OP_TORCH_LEVEL, tm > 1000u ? 1000u : tm);\n",
            "  }\n",
            "}\n",
            "static void oneios_handle_control_set(struct StreamState *state, CFStringRef k, CFTypeRef v) {\n",
            "  if (!state->lockInit || !k) return;\n",
            "  double d = 0.0;\n",
            "  int32_t region[5] = {0};\n",
            "  pthread_mutex_lock(&state->lock);\n",
            "  int fd = state->control ? state->control - 1 : -1;\n",
            "  if (CFEqual(k, CFSTR(\"ZoomFactor\")) || CFEqual(k, CFSTR(\"VideoZoomFactor\"))) {\n",
            "    if (!state->logicalRoles && !state->clientZoom && oneios_num_double((id)v, &d) && d > 0.0) {\n",
            "      float z = (float)(d < 0.5 ? 0.5 : (d > 100.0 ? 100.0 : d));\n",
            "      state->zoomFactor = z;\n",
            "      oneios_send_u32_ctrl(fd, ONEIOS_OP_ZOOM, 1000u);\n",
            "    }\n",
            "  } else if (CFEqual(k, CFSTR(\"AutoFocusRangeRestriction\"))) {\n",
            "    if (oneios_num_double((id)v, &d) && (d == 0 || d == 1 || d == 2)) state->nearFocus = d == 1;\n",
            "  } else if (CFEqual(k, CFSTR(\"AutoFocusMode\")) || CFEqual(k, CFSTR(\"FocusMode\"))) {\n",
            "    if (oneios_num_double((id)v, &d)) {\n",
            "      int iosMode = (int)llround(d);\n",
            "      uint8_t af = iosMode == 0 ? 0u : oneios_af_mode(state, iosMode != 1);\n",
            "      if (!state->hasAfMode || state->afMode != af || (af && state->hasFocusPosition)) {\n",
            "        state->afMode = af;\n",
            "        state->hasAfMode = true;\n",
            "        if (af) state->hasFocusPosition = false;\n",
            "        oneios_send_u8_ctrl(fd, ONEIOS_OP_AF_MODE, af);\n",
            "      }\n",
            "    }\n",
            "  } else if (CFEqual(k, CFSTR(\"AutoFocusNow\")) || CFEqual(k, CFSTR(\"FocusNow\"))) {\n",
            "    oneios_auto_focus_locked(state, fd, false, oneios_parse_region(v, region) ? region : NULL);\n",
            "  } else if (CFEqual(k, CFSTR(\"ContinuousAutoFocusNow\"))) {\n",
            "    oneios_auto_focus_locked(state, fd, true, oneios_parse_region(v, region) ? region : NULL);\n",
            "  } else if (CFEqual(k, CFSTR(\"LockAFNow\"))) {\n",
            "    state->afMode = 0u;\n",
            "    state->hasAfMode = true;\n",
            "    oneios_send_u8_ctrl(fd, ONEIOS_OP_AF_TRIGGER, 2u);\n",
            "    oneios_send_u8_ctrl(fd, ONEIOS_OP_AF_MODE, 0u);\n",
            "  } else if (CFEqual(k, CFSTR(\"AFWindowParams\")) || CFEqual(k, CFSTR(\"FocusPointOfInterest\"))) {\n",
            "    if (oneios_parse_region(v, region) && (!state->hasAfRegion || memcmp(state->afRegion, region, sizeof(region)))) {\n",
            "      memcpy(state->afRegion, region, sizeof(region));\n",
            "      state->hasAfRegion = true;\n",
            "      oneios_send_region_ctrl(fd, ONEIOS_OP_AF_REGION, region);\n",
            "    }\n",
            "  } else if (CFEqual(k, CFSTR(\"Apply3AWindowSettings\")) && [(id)v isKindOfClass:[NSDictionary class]]) {\n",
            "    NSDictionary *windows = (NSDictionary *)v;\n",
            "    if (oneios_parse_region((CFTypeRef)windows[@\"AEWindowParams\"], region))\n",
            "      oneios_meter_locked(state, fd, region, false);\n",
            "    if (oneios_parse_region((CFTypeRef)windows[@\"AFWindowParams\"], region) &&\n",
            "        (!state->hasAfRegion || memcmp(state->afRegion, region, sizeof(region)))) {\n",
            "      memcpy(state->afRegion, region, sizeof(region));\n",
            "      state->hasAfRegion = true;\n",
            "      oneios_send_region_ctrl(fd, ONEIOS_OP_AF_REGION, region);\n",
            "    }\n",
            "  } else if (CFEqual(k, CFSTR(\"RegionOfInterestForCameraControls\"))) {\n",
            "    if (oneios_parse_region(v, region)) {\n",
            "      // A START in continuous AF locks the previous focus. A tap needs an AUTO scan.\n",
            "      oneios_auto_focus_locked(state, fd, false, region);\n",
            "      oneios_meter_locked(state, fd, region, true);\n",
            "    }\n",
            "  } else if (oneios_focus_position_key(k)) {\n",
            "    if (oneios_num_double((id)v, &d)) oneios_set_focus_position_locked(state, fd, d);\n",
            "  } else if (CFEqual(k, CFSTR(\"ExposureBias\")) || CFEqual(k, CFSTR(\"ExposureTargetBias\"))\n",
            "             || CFEqual(k, CFSTR(\"SetExposureBias\"))) {\n",
            "    bool isGain = CFEqual(k, CFSTR(\"ExposureBias\"));\n",
            "    id evObj = (id)v;\n",
            "    if ([evObj isKindOfClass:[NSDictionary class]]) {\n",
            "      NSDictionary *ed = (NSDictionary *)evObj;\n",
            "      if (ed[@\"ExposureBias\"]) isGain = true;\n",
            "      else if (ed[@\"ExposureTargetBias\"]) isGain = false;\n",
            "      evObj = ed[@\"ExposureBias\"] ?: ed[@\"ExposureTargetBias\"] ?: ed[@\"Bias\"] ?: ed[@\"Value\"];\n",
            "    }\n",
            "    if (oneios_num_double(evObj, &d)) oneios_set_bias_locked(state, fd, d, isGain);\n",
            "  } else if (CFEqual(k, CFSTR(\"ExposureMode\")) || CFEqual(k, CFSTR(\"AEMode\"))) {\n",
            "    if (oneios_num_double((id)v, &d)) {\n",
            "      int iosMode = (int)llround(d);\n",
            "      if (iosMode == 0) {\n",
            "        state->aeLocked = true;\n",
            "        state->hasAeLock = true;\n",
            "        oneios_send_u8_ctrl(fd, ONEIOS_OP_AE_LOCK, 1u);\n",
            "      } else if (iosMode == 3) {\n",
            "        state->aeMode = 0u;\n",
            "        state->hasAeMode = true;\n",
            "        state->aeLocked = false;\n",
            "        state->hasAeLock = true;\n",
            "        oneios_send_u8_ctrl(fd, ONEIOS_OP_AE_LOCK, 0u);\n",
            "        oneios_send_u8_ctrl(fd, ONEIOS_OP_AE_MODE, 0u);\n",
            "      } else {\n",
            "        state->aeMode = 1u;\n",
            "        state->hasAeMode = true;\n",
            "        state->aeLocked = false;\n",
            "        state->hasAeLock = true;\n",
            "        state->iso = 0;\n",
            "        state->exposureDurationNs = 0;\n",
            "        oneios_send_u8_ctrl(fd, ONEIOS_OP_AE_LOCK, 0u);\n",
            "        oneios_send_u8_ctrl(fd, ONEIOS_OP_AE_MODE, 1u);\n",
            "      }\n",
            "    }\n",
            "  } else if (CFEqual(k, CFSTR(\"LockAENow\"))) {\n",
            "    state->aeLocked = true;\n",
            "    state->hasAeLock = true;\n",
            "    oneios_send_u8_ctrl(fd, ONEIOS_OP_AE_LOCK, 1u);\n",
            "  } else if (CFEqual(k, CFSTR(\"UnlockAENow\"))) {\n",
            "    state->aeLocked = false;\n",
            "    state->hasAeLock = true;\n",
            "    oneios_send_u8_ctrl(fd, ONEIOS_OP_AE_LOCK, 0u);\n",
            "  } else if (CFEqual(k, CFSTR(\"AEWindowParams\")) || CFEqual(k, CFSTR(\"ExposurePointOfInterest\"))) {\n",
            "    if (!v || (id)v == [NSNull null]) oneios_meter_locked(state, fd, NULL, false);\n",
            "    else if (oneios_parse_region(v, region)) oneios_meter_locked(state, fd, region, false);\n",
            "  } else if (CFEqual(k, CFSTR(\"ISO\")) || CFEqual(k, CFSTR(\"ISOSensitivity\")) || CFEqual(k, CFSTR(\"ManualISO\"))) {\n",
            "    if (oneios_num_double((id)v, &d)) {\n",
            "      int32_t iso = d <= 0.0 ? 0 : (int32_t)llround(d);\n",
            "      state->iso = iso;\n",
            "      oneios_send_i32_ctrl(fd, ONEIOS_OP_ISO, iso);\n",
            "    }\n",
            "  } else if (CFEqual(k, CFSTR(\"ExposureDuration\")) || CFEqual(k, CFSTR(\"IntegrationTime\"))\n",
            "             || CFEqual(k, CFSTR(\"ManualExposureDuration\"))) {\n",
            "    int64_t ns = oneios_parse_duration_ns(v);\n",
            "    state->exposureDurationNs = ns;\n",
            "    oneios_send_i64_ctrl(fd, ONEIOS_OP_EXPOSURE_DURATION, ns);\n",
            "  } else if (CFEqual(k, CFSTR(\"FlashMode\"))) {\n",
            "    if (oneios_num_double((id)v, &d)) {\n",
            "      int iosFlash = (int)llround(d);\n",
            "      /* iOS: 0=Off, 1=On/Single, 2=Auto, 3=Torch -> wire: 0=OFF, 1=SINGLE, 2=TORCH, 3=AUTO */\n",
            "      uint8_t fm = (iosFlash == 1) ? 1u : ((iosFlash == 2) ? 3u : ((iosFlash == 3) ? 2u : 0u));\n",
            "      state->flashMode = fm;\n",
            "      state->hasFlashMode = true;\n",
            "      oneios_send_u8_ctrl(fd, ONEIOS_OP_FLASH_MODE, fm);\n",
            "    }\n",
            "  }\n",
            "  pthread_mutex_unlock(&state->lock);\n",
            "}\n",
            "static bool oneios_rect_to_region(CGRect r, int32_t out[5]) {\n",
            "  if (isnan(r.origin.x) || isnan(r.origin.y) || isnan(r.size.width) || isnan(r.size.height)) return false;\n",
            "  if (r.size.width <= 0.0 || r.size.height <= 0.0) {\n",
            "    double half = 0.075;\n",
            "    out[0] = oneios_norm10k(r.origin.x - half);\n",
            "    out[1] = oneios_norm10k(r.origin.y - half);\n",
            "    out[2] = oneios_norm10k(r.origin.x + half);\n",
            "    out[3] = oneios_norm10k(r.origin.y + half);\n",
            "  } else {\n",
            "    out[0] = oneios_norm10k(r.origin.x);\n",
            "    out[1] = oneios_norm10k(r.origin.y);\n",
            "    out[2] = oneios_norm10k(r.origin.x + r.size.width);\n",
            "    out[3] = oneios_norm10k(r.origin.y + r.size.height);\n",
            "  }\n",
            "  if (out[2] <= out[0]) out[2] = out[0] < 10000 ? out[0] + 1 : 10000;\n",
            "  if (out[3] <= out[1]) out[3] = out[1] < 10000 ? out[1] + 1 : 10000;\n",
            "  out[4] = 1000;\n",
            "  return true;\n",
            "}\n",
            "static bool oneios_apply_rear_zoom_and_lens_locked(struct StreamState *state, int fd, float totalZoom, float wideBase) {\n",
            "  // Any standalone physical stream reports lens-relative zoom, including Wide. It cannot route other optics.\n",
            "  if (!isfinite(totalZoom) || totalZoom <= 0 || !isfinite(wideBase)) return true;\n",
            "  if (state->photoHiresSelected==2) return fd>=0 && !state->front && wideBase>0 && oneios_logical_milli(totalZoom/wideBase)==1000;\n",
            "  if ((state->logicalRoles || state->photoHiresSelected==1) && (state->front || wideBase <= 0)) return false;\n",
            "  if (state->front || wideBase <= 0) {\n",
            "    state->requestedDisplay = state->requestedOptical = 0;\n",
            "    float z = totalZoom < 1.0f ? 1.0f : (totalZoom > 10.0f ? 10.0f : totalZoom);\n",
            "    state->zoomFactor = z;\n",
            "    oneios_send_u32_ctrl(fd, ONEIOS_OP_ZOOM, 1000u);\n",
            "    return true;\n",
            "  }\n",
            "  float display = totalZoom / wideBase;\n",
            "  uint8_t members = state->zoomGroupMask ? state->zoomGroupMask : state->zoomInventory.present;\n",
            "  if (state->photoHiresSelected==1 && state->logicalRequested && !state->logicalRoles) {\n",
            "    // No physical control during highres ACK flight. Apply the latest group target after ACK.\n",
            "    if (!oneios_logical_zoom_allowed(&state->zoomInventory,members,OneIOSLogicalRearRoles,display)) return false;\n",
            "    state->requestedDisplay=display; return true;\n",
            "  }\n",
            "  if (state->logicalRoles) {\n",
            "    if (fd < 0 || state->front || state->physicalRole != ONEIOS_ROLE_WIDE ||\n",
            "        !oneios_logical_zoom_allowed(&state->zoomInventory, members, state->logicalRoles, display)) return false;\n",
            "    // This protocol version negotiates .6..5x on the wide-relative HAL zoom axis.\n",
            "    // Above 5x only the residual is left for Fig; never apply the same crop twice.\n",
            "    uint32_t milli = oneios_logical_milli(display);\n",
            "    if (milli != state->logicalMilli && !oneios_send_u32_ctrl(fd, ONEIOS_OP_GROUP_ZOOM, milli)) return false;\n",
            "    state->logicalMilli = milli;\n",
            "    state->requestedDisplay = display;\n",
            "    state->requestedOptical = 0; // physical-lens crop math does not apply to a HAL-cropped frame\n",
            "    state->zoomFactor = fmaxf(1.f, display * 1000.f / (float)milli);\n",
            "    oneios_publish_mux_base_locked(state);\n",
            "    return true;\n",
            "  }\n",
            "  uint8_t targetRole = oneios_choose_zoom_role(&state->zoomInventory, members, state->zoomVideoMode, display);\n",
            "  if (!targetRole && fd < 0) {\n",
            "    uint8_t candidate = oneios_choose_zoom_role(&state->zoomInventory, members, 0, display);\n",
            "    if (oneios_can_try_group_for_missing_physical(state, members, candidate, state->zoomVideoMode)) targetRole = candidate;\n",
            "  }\n",
            "  float optical = oneios_optical_for_display(&state->zoomInventory, members, display);\n",
            "  if (!targetRole || !isfinite(optical) || !(optical > 0)) {\n",
            "    if (state->zoomVideoMode && state->zoomInventory.hasModeTable) return false;\n",
            "    return !oneios_refuses_detent(&state->zoomInventory, members, state->zoomVideoMode, display);\n",
            "  }\n",
            "  float lensZoom = optical / state->zoomInventory.base[targetRole];\n",
            "  if (lensZoom < 1.0f) lensZoom = 1.0f;\n",
            "  if (lensZoom > 20.0f) lensZoom = 20.0f;\n",
            "  if (targetRole != state->role) {\n",
            "    if (fd >= 0 && !oneios_send_u8_ctrl(fd, ONEIOS_OP_SELECT_ROLE, targetRole)) {\n",
            "      state->clientZoom = 0; // Allow the graph to retry a transient unsent request.\n",
            "      return false;\n",
            "    }\n",
            "    state->role = targetRole;\n",
            "    oneios_scope_movie_bounds(&state->movieRateBounds, targetRole, true);\n",
            "  }\n",
            "  state->requestedDisplay = display;\n",
            "  state->requestedOptical = optical;\n",
            "  state->zoomFactor = lensZoom;\n",
            "  oneios_publish_mux_base_locked(state);\n",
            "  // Let the camera graph crop the native lens frame; sending lensZoom to the\n",
            "  // HAL as well double-crops stills (and works differently per physical sensor).\n",
            "  oneios_send_u32_ctrl(fd, ONEIOS_OP_ZOOM, 1000u);\n",
            "  return true;\n",
            "}\n",
            "\n",
            "// Return false when forwarding this request to BW would misrepresent a\n",
            "// physical stop as a crop. This preflight is independent of clientZoom: BW\n",
            "// may call its setter again after the master selector cached an earlier zoom.\n",
            "static void oneios_physical_feedback_locked(struct StreamState *state, uint8_t actual, uint32_t meta) {\n",
            "  state->feedbackRole = actual;\n",
            "  uint32_t result=(meta>>12)&15u;\n",
            "  // A frame already queued on the old optic is not a refusal. A stale refusal for a different target\n",
            "  // (or any logical active-physical report) must not invalidate a newer selection.\n",
            "  if (state->logicalRoles || state->front || !oneios_role_bit(actual) || actual==ONEIOS_ROLE_FRONT ||\n",
            "      actual==state->role || result!=(8u | state->role)) return;\n",
            "  state->role=actual; state->clientZoom=0; state->requestedDisplay=state->requestedOptical=0; state->zoomFactor=1;\n",
            "  oneios_scope_movie_bounds(&state->movieRateBounds,actual,true);\n",
            "}\n",
            "static bool oneios_set_client_zoom_locked(struct StreamState *st, int fd, float zoom,\n",
            "                                           float base, uint8_t declaredMembers) {\n",
            "  uint8_t saved = st->zoomGroupMask;\n",
            "  uint8_t members = declaredMembers ? (saved ? saved & declaredMembers : declaredMembers)\n",
            "                                    : (saved ? saved : st->zoomInventory.present);\n",
            "  if (st->photoHiresSelected==2) return st->groupWideBase>0 && oneios_apply_rear_zoom_and_lens_locked(st,fd,zoom,st->groupWideBase);\n",
            "  if (st->logicalRoles || (st->photoHiresSelected==1 && st->logicalRequested)) {\n",
            "    // The applied-frame mux base is not the controller's optical origin.\n",
            "    if (st->logicalZoomWire == OneIOSZoomWireApplied || st->photoHiresSelected==1) base = st->groupWideBase;\n",
            "    if (base <= 0 || !oneios_logical_zoom_allowed(&st->zoomInventory, members, st->logicalRoles ?: OneIOSLogicalRearRoles, zoom/base)) return false;\n",
            "    st->zoomGroupMask = members;\n",
            "    bool ok = oneios_apply_rear_zoom_and_lens_locked(st, fd, zoom, base);\n",
            "    st->zoomGroupMask = saved;\n",
            "    if (ok) { st->logicalSetterOwns = true; if (st->logicalZoomWire == OneIOSZoomWireApplied) st->clientZoom = zoom; }\n",
            "    return ok;\n",
            "  }\n",
            "  if (!st->front && base > 0 && st->zoomVideoMode && st->zoomInventory.hasModeTable &&\n",
            "      !oneios_choose_zoom_role(&st->zoomInventory, members, st->zoomVideoMode, zoom/base) &&\n",
            "      !(fd < 0 && oneios_can_try_group_for_missing_physical(st, members,\n",
            "          oneios_choose_zoom_role(&st->zoomInventory, members, 0, zoom/base), st->zoomVideoMode))) return false;\n",
            "  if (st->clientZoom || (saved && declaredMembers && !members)) return true;\n",
            "  st->zoomGroupMask = members;\n",
            "  bool ok = oneios_apply_rear_zoom_and_lens_locked(st, fd, zoom, base);\n",
            "  st->zoomGroupMask = saved;\n",
            "  return ok;\n",
            "}\n",
            "static int stream_copy(CFTypeRef o, CFStringRef k, CFAllocatorRef a,\n",
            "                       CFTypeRef *out) {"
        ),
        "stream_copy declaration",
    )?;
    out = replace_once(
        &out,
        concat!(
            "  NSDictionary *configuration =\n",
            "      @{@\"Width\" : @(state->width),\n",
            "        @\"Height\" : @(state->height),\n",
            "        @\"PixelFormat\" : @0x34323076};\n",
            "  NSDictionary *values = @{\n",
            "    @\"VideoOutputsColorInfo\" :\n",
            "        @{@\"PrimaryScaler\" : empty, @\"StillImage\" : empty},\n",
            "    @\"MultipleOutputSupportEnabled\" : @YES,\n",
            "    @\"VideoOutputConfigurations\" :\n",
            "        @{@\"PrimaryScaler\" : configuration, @\"StillImage\" : configuration},"
        ),
        concat!(
            "  pthread_mutex_lock(&state->lock);\n",
            "  int prevW = state->videoWidth > 0 ? state->videoWidth : (state->width > 1920 ? 1920 : state->width);\n",
            "  int prevH = state->videoHeight > 0 ? state->videoHeight : (state->height > 1080 ? 1080 : state->height);\n",
            "  pthread_mutex_unlock(&state->lock);\n",
            "  // BWFigVideoCaptureStream.m:543 reads each active port before the group has a primary.\n",
            "  // All rear ports share the same cadence. Only the selected lens feeds the NV12 socket.\n",
            "  if (!state->front && [oneiosSecondaryConfig isEqualToString:(NSString *)k]) {\n",
            "    pthread_mutex_lock(&state->lock);\n",
            "    NSDictionary *config = [state->properties[oneiosSecondaryConfig] retain];\n",
            "    pthread_mutex_unlock(&state->lock);\n",
            "    *out = config ? (CFTypeRef)config : CFRetain((CFTypeRef)@{\n",
            "      @\"PrimaryToSecondaryFrameRateRatio\": @1, @\"FrameSkippingEnabled\": @0,\n",
            "      @\"StreamingOutputsEnabled\": @NO, @\"TimeMachineEnabled\": @NO\n",
            "    });\n",
            "    return 0;\n",
            "  }\n",
            "  if (CFEqual(k, CFSTR(\"SupportedFormatsArray\"))) {\n",
            "    pthread_mutex_lock(&state->lock);\n",
            "    *out = CFRetain((CFTypeRef)state->supportedFormats);\n",
            "    pthread_mutex_unlock(&state->lock);\n",
            "    return 0;\n",
            "  }\n",
            "  if (CFEqual(k, CFSTR(\"FormatIndex\"))) {\n",
            "    pthread_mutex_lock(&state->lock);\n",
            "    *out = CFRetain((CFTypeRef)@(state->formatIndex));\n",
            "    pthread_mutex_unlock(&state->lock);\n",
            "    return 0;\n",
            "  }\n",
            "  if (CFEqual(k, CFSTR(\"VideoRecordingInProgress\")) && oneios_record_pool_contract(state)) {\n",
            "    pthread_mutex_lock(&state->lock);\n",
            "    *out = CFRetain(state->recordPoolStartup.recording ? kCFBooleanTrue : kCFBooleanFalse);\n",
            "    pthread_mutex_unlock(&state->lock);\n",
            "    return 0;\n",
            "  }\n",
            "  if (oneios_focus_position_key(k)) {\n",
            "    pthread_mutex_lock(&state->lock);\n",
            "    bool hasPosition = state->hasFocusPosition;\n",
            "    float position = state->focusPosition;\n",
            "    if (!hasPosition && state->feedbackRole == state->role && (state->previewFeedback & 0x100)) {\n",
            "      position = (state->previewFeedback & 255) / 255.0f;\n",
            "      hasPosition = true;\n",
            "    }\n",
            "    pthread_mutex_unlock(&state->lock);\n",
            "    if (!hasPosition) return -12784;\n",
            "    *out = CFRetain((CFTypeRef) @(position));\n",
            "    return 0;\n",
            "  }\n",
            "  pthread_mutex_lock(&state->lock);\n",
            "  uint16_t biasQ8 = state->exposureBiasQ8 ?: 256u;\n",
            "  // A logical stream keeps its Fig identity when the HAL changes physical lenses.\n",
            "  bool logicalPhoto = state->photoStillRequested && state->logicalRoles;\n",
            "  NSDictionary *lens = state->lensByRole[@(logicalPhoto ? state->feedbackRole : (state->feedbackRole ?: state->role))];\n",
            "  if ((lens || logicalPhoto) && (CFEqual(k, CFSTR(\"LensFNumber\")) || CFEqual(k, CFSTR(\"FocalLength\")) ||\n",
            "               CFEqual(k, CFSTR(\"PixelSize\")) || CFEqual(k, CFSTR(\"FocalLengthIn35mmFilm\")) ||\n",
            "               CFEqual(k, CFSTR(\"FocalLenIn35mmFilm\")) || CFEqual(k, CFSTR(\"NominalFocalLengthIn35mmFilm\")))) {\n",
            "    NSString *lensKey = CFEqual(k, CFSTR(\"NominalFocalLengthIn35mmFilm\")) ? @\"FocalLengthIn35mmFilm\" : (NSString *)k;\n",
            "    id value = lens[lensKey];\n",
            "    if (value) *out = CFRetain((CFTypeRef)value);\n",
            "    pthread_mutex_unlock(&state->lock);\n",
            "    return value ? 0 : -12784;\n",
            "  }\n",
            "  pthread_mutex_unlock(&state->lock);\n",
            "  NSDictionary *prevConfig =\n",
            "      @{@\"Width\" : @(prevW),\n",
            "        @\"Height\" : @(prevH),\n",
            "        @\"PixelFormat\" : @0x34323066};\n",
            "  NSDictionary *stillConfig =\n",
            "      @{@\"Width\" : @(state->width),\n",
            "        @\"Height\" : @(state->height),\n",
            "        @\"PixelFormat\" : @0x34323066};\n",
            // Streams can receive partial configurations. Merge with profile defaults so format
            // selection and caller settings remain readable across starts.
            "  if (CFEqual(k, CFSTR(\"VideoOutputConfigurations\"))) {\n",
            "    pthread_mutex_lock(&state->lock);\n",
            "    bool movie = oneios_movie_snapshot_locked(state);\n",
            "    bool qualifiedPhoto = !movie && state->photoHiresMask;\n",
            "    bool defaultHires = qualifiedPhoto && oneios_photo24_selected_locked(state);\n",
            "    bool native48 = qualifiedPhoto && oneios_photo48_selected_locked(state);\n",
            "    NSDictionary *movieStill = movie ? @{@\"Width\":@(state->videoWidth), @\"Height\":@(state->videoHeight), @\"PixelFormat\":@0x34323066} : nil;\n",
            "    NSDictionary *secondaryBase = oneios_private_secondary_defaults_locked(state);\n",
            "    id saved = [state->properties[@\"VideoOutputConfigurations\"] retain];\n",
            "    pthread_mutex_unlock(&state->lock);\n",
            "    NSMutableDictionary *resolved = [saved isKindOfClass:[NSDictionary class]]\n",
            "        ? [saved mutableCopy] : [[NSMutableDictionary alloc] init];\n",
            "    [saved release];\n",
            "    for (NSString *key in @[@\"PrimaryScaler\", @\"StillImage\"]) {\n",
            "      NSDictionary *base = [key isEqualToString:@\"StillImage\"] ? stillConfig : prevConfig;\n",
            "      if (secondaryBase && [key isEqualToString:@\"SecondaryScaler\"]) {\n",
            "        resolved[key] = oneios_movie_snapshot_readback(resolved[key], secondaryBase);\n",
            "        continue;\n",
            "      }\n",
            "      if ((defaultHires || native48) && oneios_continuous_preview_port(key)) {\n",
            "        NSDictionary *photoPreview = @{@\"Width\":@1440, @\"Height\":@1080, @\"PixelFormat\":@0x34323066};\n",
            "        resolved[key] = oneios_movie_snapshot_readback(resolved[key],photoPreview);\n",
            "        continue;\n",
            "      }\n",
            "      if (movieStill && oneios_processed_still_port(key)) {\n",
            "        resolved[key] = oneios_movie_snapshot_readback(resolved[key], movieStill);\n",
            "        continue;\n",
            "      }\n",
            "      NSMutableDictionary *config = [NSMutableDictionary dictionaryWithDictionary:base];\n",
            "      if ([resolved[key] isKindOfClass:[NSDictionary class]]) [config addEntriesFromDictionary:resolved[key]];\n",
            "      if (qualifiedPhoto && [key isEqualToString:@\"StillImage\"]) {\n",
            "        uint32_t w=0,h=0; id prior=resolved[key];\n",
            "        if (oneios_photo_still_geometry(prior,&w,&h)) { config[@\"Width\"]=@(w);config[@\"Height\"]=@(h); }\n",
            "        else if ([prior isKindOfClass:[NSDictionary class]] && (prior[@\"BufferPool\"] || prior[@\"Width\"] || prior[@\"Height\"])) {\n",
            "          if (!prior[@\"Width\"]) [config removeObjectForKey:@\"Width\"];\n",
            "          if (!prior[@\"Height\"]) [config removeObjectForKey:@\"Height\"];\n",
            "        } else if (native48) { config[@\"Width\"]=@8064;config[@\"Height\"]=@6048; }\n",
            "        else if (defaultHires) { config[@\"Width\"]=@5712;config[@\"Height\"]=@4284; }\n",
            "      }\n",
            "      if (![config[@\"PixelFormat\"] intValue]) config[@\"PixelFormat\"] = base[@\"PixelFormat\"];\n",
            "      resolved[key] = config;\n",
            "    }\n",
            "    *out = (CFTypeRef)resolved;\n",
            "    return 0;\n",
            "  }\n",
            "  NSDictionary *values = @{\n",
            "    @\"VideoOutputsColorInfo\" :\n",
            "        @{@\"PrimaryScaler\" : empty, @\"StillImage\" : empty},\n",
            "    @\"MultipleOutputSupportEnabled\" : @YES,\n",
            "    @\"VideoOutputConfigurations\" :\n",
            "        @{@\"PrimaryScaler\" : prevConfig, @\"StillImage\" : stillConfig},"
        ),
        "stream_copy preview/still configurations",
    )?;
    if bgra {
        out = replace_once(
            &out,
            "#include \"nv12.h\"",
            "#include \"nv12.h\"\n#define ONEIOS_CAMERA_BGRA 1",
            "camera NV12 conversion",
        )?;
        out = replace_once(&out, "      [video release];\n", "", "BGRA split output ownership")?;
    }
    out = replace_once(
        &out,
        if bgra {
            section(&out, "    NSDictionary *output = @{\n", "\n        @\"SensorWidth\" : @(state->width),")?
        } else {
            concat!(
                "    NSDictionary *output = @{\n",
                "      @\"NativeWidth\" : @(state->width),\n",
                "      @\"NativeHeight\" : @(state->height),\n",
                "      @\"SupportedPixelFormats\" : @[ @0x34323076, @0x34323066 ]\n",
                "    };\n",
                "    if (fmt) {\n",
                "      *out = CFRetain((CFTypeRef) @[ @{\n",
                "        @\"SupportedOutputs\" :\n",
                "            @{@\"PrimaryScaler\" : output, @\"StillImage\" : output},"
            )
        },
        concat!(
            "    NSDictionary *prevOut = @{\n",
            "      @\"NativeWidth\" : @(prevW),\n",
            "      @\"NativeHeight\" : @(prevH),\n",
            "#ifdef ONEIOS_CAMERA_BGRA\n",
            "      @\"SupportedPixelFormats\" : @[ @0x34323076, @0x34323066, @(kCVPixelFormatType_32BGRA) ]\n",
            "#else\n",
            "      @\"SupportedPixelFormats\" : @[ @0x34323076, @0x34323066 ]\n",
            "#endif\n",
            "    };\n",
            "    NSDictionary *stillOut = @{\n",
            "      @\"NativeWidth\" : @(state->width),\n",
            "      @\"NativeHeight\" : @(state->height),\n",
            "      @\"SupportedPixelFormats\" : @[ @0x34323076, @0x34323066 ]\n",
            "    };\n",
            "    if (fmt) {\n",
            "      *out = CFRetain((CFTypeRef) @[ @{\n",
            "        @\"SupportedOutputs\" :\n",
            "            @{@\"PrimaryScaler\" : prevOut, @\"StillImage\" : stillOut},"
        ),
        "stream_copy SupportedFormatsArray split outputs",
    )?;
    out = replace_once(
        &out,
        if multiport {
            "    @\"PortType\" : (NSString *)state->port,\n    @\"UniqueID\" : (NSString *)state->unique\n  };"
        } else {
            concat!(
                "    @\"PortType\" : state->front ? @\"PortTypeFront\" : @\"PortTypeBack\",\n",
                "    @\"UniqueID\" : state->front ? @\"Front Camera\" : @\"Back Camera\"\n",
                "  };"
            )
        },
        concat!(
            "    @\"PortType\" : state->portType ?: (state->front ? @\"PortTypeFront\" : @\"PortTypeBack\"),\n",
            "    @\"UniqueID\" : state->uniqueID ?: (state->front ? @\"Front Camera\" : @\"Back Camera\"),\n",
            "    @\"ModelID\" : state->uniqueID ?: (state->front ? @\"Front Camera\" : @\"Back Camera\"),\n",
            "    @\"LocalizedName\" : state->uniqueID ?: (state->front ? @\"Front Camera\" : @\"Back Camera\"),\n",
            "    @\"Manufacturer\" : @\"Apple Inc.\",\n",
            "    @\"MaxZoomFactor\" : @10.0,\n",
            "    @\"ZoomFactor\" : @(state->zoomFactor > 0.0f ? state->zoomFactor : 1.0f),\n",
            "    @\"ExposureBias\" : @(biasQ8),\n",
            "    @\"ExposureTargetBias\" : @(log2(biasQ8 / 256.0)),\n",
            "    @\"AutoFocusMode\" : @(state->hasAfMode ? state->afMode : 4),\n",
            "    @\"FlashMode\" : @(state->flashMode),\n",
            "    @\"HasAutoFocusPositionSensor\" : @(state->focusSensor),\n",
            "    @\"SceneClassifierVersion\" : @0,\n",
            "    @\"WhiteBalanceGain\" : @{@\"RedGain\" : @4096, @\"GreenGain\" : @4096, @\"BlueGain\" : @4096},\n",
            "    @\"ModuleInfo\" : @{\n",
            "      @\"sensorID\" : @(state->sensorID ? state->sensorID : (state->front ? 0x0914u : 0x0903u)),\n",
            "      @\"ModuleLensID\" : @(state->sensorID ? state->sensorID : (state->front ? 0x0914u : 0x0903u)),\n",
            "      @\"ModuleActuatorID\" : @(state->sensorID ? state->sensorID : (state->front ? 0x0914u : 0x0903u)),\n",
            "      @\"ModuleIntegratorID\" : @(state->sensorID ? state->sensorID : (state->front ? 0x0914u : 0x0903u)),\n",
            "      @\"ModuleFocusID\" : @1,\n",
            "      @\"ModuleIRFilterID\" : @0\n",
            "    }\n",
            "  };"
        ),
        "stream_copy values",
    )?;
    out = replace_once(
        &out,
        "    props[@\"SupportedFormatsArray\"] = [NSDictionary dictionary];",
        concat!(
            "    if (!state->front) props[oneiosSecondaryConfig] =\n",
            "        @{@\"PropertyType\": @\"Collection\", @\"ReadWriteStatus\": @\"ReadWrite\"};\n",
            "    for (NSString *ctrlName in @[\n",
            "             @\"AutoFocusNow\", @\"ContinuousAutoFocusNow\", @\"FocusNow\", @\"LockAFNow\", @\"AutoFocusRangeRestriction\",\n",
            "             @\"AFWindowParams\", @\"Apply3AWindowSettings\", @\"FocusPointOfInterest\", @\"FocusPosition\", @\"LensPosition\",\n",
            "             @\"ManualFocusPosition\", @\"RegionOfInterestForCameraControls\", @\"ExposureMode\",\n",
            "             @\"AEMode\", @\"AEMeteringMode\", @\"AEWindowParams\", @\"ExposurePointOfInterest\",\n",
            "             @\"LockAENow\", @\"UnlockAENow\", @\"ISO\", @\"ISOSensitivity\", @\"ManualISO\",\n",
            "             @\"ExposureDuration\", @\"IntegrationTime\", @\"ManualExposureDuration\",\n",
            "             @\"VideoZoomFactor\"]) {\n",
            "      props[ctrlName] = empty;\n",
            "    }\n",
            "    if (oneios_record_pool_contract(state))\n",
            "      props[@\"VideoRecordingInProgress\"] = @{@\"PropertyType\": @\"Boolean\", @\"ReadWriteStatus\": @\"ReadWrite\"};\n",
            "    props[@\"SupportedFormatsArray\"] = [NSDictionary dictionary];"
        ),
        "SupportedPropertiesDictionary controls",
    )?;
    out = replace_once(
        &out,
        concat!(
            "    for (NSString *name in @[@\"PixelSize\", @\"FocalLength\", @\"LensFNumber\"])\n",
            "      if (state->properties[name]) props[name] = empty;\n"
        ),
        concat!(
            "    for (NSString *name in @[@\"PixelSize\", @\"FocalLength\", @\"LensFNumber\", @\"FocalLengthIn35mmFilm\",\n",
            "                             @\"FocalLenIn35mmFilm\", @\"NominalFocalLengthIn35mmFilm\"])\n",
            "      if (state->properties[name] || [name isEqualToString:@\"NominalFocalLengthIn35mmFilm\"] && state->properties[@\"FocalLengthIn35mmFilm\"])\n",
            "        props[name] = empty;\n"
        ),
        "SupportedPropertiesDictionary lens optics",
    )?;
    out = replace_once(
        &out,
        concat!(
            "static int set(CFTypeRef o, CFStringRef k, CFTypeRef v) {\n",
            "  if (CFEqual(k, CFSTR(\"FormatIndex\")))\n",
            "    return [(NSNumber *)v intValue] == 0 ? 0 : -12784;\n",
            "  struct StreamState *state = CMBaseObjectGetDerivedStorage(o);\n",
            "  if (CFEqual(k, CFSTR(\"TorchLevel\")))\n",
            "    return torch_set_level(state, v);"
        ),
        concat!(
            "static int set(CFTypeRef o, CFStringRef k, CFTypeRef v) {\n",
            "  if (!k) return -12780;\n",
            "  if (CFEqual(k, CFSTR(\"FormatIndex\"))) {\n",
            "    if (!v || ![(id)v isKindOfClass:[NSNumber class]]) return -12780;\n",
            "    int wanted = [(NSNumber *)v intValue];\n",
            "    struct StreamState *state = CMBaseObjectGetDerivedStorage(o);\n",
            "    pthread_mutex_lock(&state->lock);\n",
            "    static unsigned formatLogCount;\n",
            "    if (__atomic_fetch_add(&formatLogCount, 1u, __ATOMIC_RELAXED) < 100u)\n",
            "      os_log(OS_LOG_DEFAULT, \"oneios-mode: role=%{public}u wanted=%{public}d count=%{public}lu current=%{public}d control=%{public}d pumping=%{public}d pending=%{public}d\", state->role, wanted, (unsigned long)state->supportedFormats.count, state->formatIndex, state->control, state->pumping, state->formatRestartPending);\n",
            "    int retired;\n",
            "    uint16_t mode = oneios_named_tuple(state->supportedFormats, state->videoFormatNames, wanted);\n",
            "    // A virtual view of a physical port can expose more formats than the current optic.\n",
            "    // Reject before stopping a live session; never silently switch lens to accept the tuple.\n",
            "    uint8_t effective = oneios_group_intended_role(state, mode);\n",
            "    if (!oneios_can_configure_movie_tuple(&state->zoomInventory, effective, state->physicalRole,\n",
            "        mode, state->standbyVideoModes, state->separateVideoTransport, oneios_stream_busy_for_standby(state)) &&\n",
            "        !oneios_can_try_group_for_missing_physical(state, state->zoomGroupMask, effective, mode) &&\n",
            "        !oneios_prepare_private_master_shape(state,effective,mode)) {\n",
            "      pthread_mutex_unlock(&state->lock);\n",
            "      return -12784;\n",
            "    }\n",
            "    int previousIndex = state->formatIndex;\n",
            "    BOOL selected = oneios_select_format_locked(state, wanted, &retired);\n",
            "    if (selected) {\n",
            "      if (previousIndex != wanted) oneios_pool_startup_cancel(&state->recordPoolStartup);\n",
            "      state->zoomVideoMode = mode;\n",
            "      if (mode) state->photo24Fallback=(struct OneIOSPhoto24Fallback){0};\n",
            "      oneios_scope_movie_bounds(&state->movieRateBounds, state->role, previousIndex != wanted);\n",
            "    }\n",
            "    if (retired >= 0) oneios_unpublish_locked(state);\n",
            "    pthread_mutex_unlock(&state->lock);\n",
            "    if (retired >= 0) { shutdown(retired, SHUT_RDWR); close(retired); }\n",
            "    return selected ? 0 : -12784;\n",
            "  }\n",
            "  struct StreamState *state = CMBaseObjectGetDerivedStorage(o);\n",
            "  if (CFEqual(k, CFSTR(\"VideoOutputConfigurations\")) ||\n",
            "      CFEqual(k, CFSTR(\"VideoOutputsEnabled\")) ||\n",
            "      CFEqual(k, CFSTR(\"MinimumFrameRate\")) || CFEqual(k, CFSTR(\"MaximumFrameRate\")))\n",
            "    os_log(OS_LOG_DEFAULT, \"oneios-mode: %{public}@=%{public}@\", (NSString *)k, (id)v);\n",
            r#"  if (CFEqual(k, CFSTR("VideoRecordingInProgress"))) {
    bool supported = oneios_record_pool_contract(state);
    bool typed = v && CFGetTypeID(v) == CFBooleanGetTypeID();
    if (supported && !typed) return -12780;
    if (typed) {
      bool recording = CFBooleanGetValue((CFBooleanRef)v);
      pthread_mutex_lock(&state->lock);
      bool live = oneios_recording_live_locked(state);
      enum OneIOSRecordingObservation previous = oneios_recording_current(&state->recordingObserved,
          live && supported, state->session, state->outputRevision);
      bool accepted = oneios_recording_observe(&state->recordingObserved, true, recording, live && supported,
          state->session, state->outputRevision);
      enum OneIOSRecordingObservation observed = oneios_recording_current(&state->recordingObserved,
          live && supported, state->session, state->outputRevision);
      static unsigned duplicateLogs;
      if ((accepted && previous != observed) || __atomic_fetch_add(&duplicateLogs, 1u, __ATOMIC_RELAXED) < 64u)
        os_log(OS_LOG_DEFAULT, "oneios-record-state: role=%{public}u physical=%{public}u supported=%{public}d live=%{public}d value=%{public}d observed=%{public}d session=%{public}llu revision=%{public}llu sequence=%{public}llu size=%{public}dx%{public}d@%{public}d",
            (unsigned)state->role, (unsigned)state->physicalRole, supported, live, recording, observed,
            (unsigned long long)state->session, (unsigned long long)state->outputRevision,
            (unsigned long long)state->recordingObserved.sequence, state->wireWidth, state->wireHeight, state->wireFPS);
      bool armed = supported && oneios_pool_startup_recording(&state->recordPoolStartup, true, recording,
          oneios_record_pool_eligible_locked(state), state->session, state->outputRevision, oneios_record_pool_now());
      pthread_mutex_unlock(&state->lock);
      if (armed) os_log(OS_LOG_DEFAULT, "oneios-record-pool: armed HD60 startup");
      if (supported) return 0;
    }
    // Unadvertised properties follow the original setter's path unchanged.
  }
  if (CFEqual(k, CFSTR("MinimumFrameRate")) || CFEqual(k, CFSTR("MaximumFrameRate"))) {
    pthread_mutex_lock(&state->lock);
    if (oneios_profiled_movie_locked(state)) {
      int retired = -1;
      enum OneIOSRateSide side = CFEqual(k, CFSTR("MinimumFrameRate")) ? OneIOSMinimum : OneIOSMaximum;
      int previousIndex = state->formatIndex;
      int err = oneios_set_movie_rate_locked(state, v, side, &retired);
      if (retired >= 0 || previousIndex != state->formatIndex)
        oneios_pool_startup_cancel(&state->recordPoolStartup);
      if (retired >= 0) oneios_unpublish_locked(state);
      os_log(OS_LOG_DEFAULT, "oneios-mode: movie-bound=%{public}@ requested=%{public}@ role=%{public}u size=%{public}dx%{public}d selected=%{public}d deferred=%{public}d retired=%{public}d err=%{public}d",
             (NSString *)k, (id)v, state->role, state->videoWidth, state->videoHeight, state->videoFPS,
             state->movieRateBounds.side != OneIOSNoBound, retired >= 0, err);
      pthread_mutex_unlock(&state->lock);
      if (retired >= 0) { shutdown(retired, SHUT_RDWR); close(retired); }
      return err;
    }
    pthread_mutex_unlock(&state->lock);
  }
"#,
            "  if (!state->front && [oneiosSecondaryConfig isEqualToString:(NSString *)k]) {\n",
            "    // setMasterStream:allStreams: can write the per-port dictionary directly.\n",
            "    if ((id)v == [NSNull null]) v = NULL;\n",
            "    if (v) {\n",
            "      if (![(id)v isKindOfClass:[NSDictionary class]]) return -12780;\n",
            "      id ratio = ((NSDictionary *)v)[@\"PrimaryToSecondaryFrameRateRatio\"];\n",
            "      if (![ratio isKindOfClass:[NSNumber class]] || [ratio intValue] < 1) return -12780;\n",
            "      v = (CFTypeRef)[[(id)v copy] autorelease];\n",
            "    }\n",
            "  }\n",
            "  if (CFEqual(k, CFSTR(\"TorchLevel\"))) {\n",
            "    int err = torch_set_level(state, v);\n",
            "    double tl = 0.0;\n",
            "    if (oneios_num_double((id)v, &tl) && state->lockInit) {\n",
            "      uint32_t milli = tl <= 0.0 ? 0u : (tl >= 1.0 ? 1000u : (uint32_t)llround(tl * 1000.0));\n",
            "      pthread_mutex_lock(&state->lock);\n",
            "      int cfd = state->control ? state->control - 1 : -1;\n",
            "      pthread_mutex_unlock(&state->lock);\n",
            "      if (cfd >= 0) {\n",
            "        oneios_send_u32_ctrl(cfd, ONEIOS_OP_TORCH_LEVEL, milli);\n",
            "        err = 0;\n",
            "      }\n",
            "    }\n",
            "    return err;\n",
            "  }\n",
            r#"  if (CFEqual(k, CFSTR("VideoOutputConfigurations")) || CFEqual(k, CFSTR("VideoOutputsEnabled")) ||
      CFEqual(k, CFSTR("VideoOutputHandlers"))) {
    if (v && ![(id)v isKindOfClass:[NSDictionary class]]) return -12780;
    pthread_mutex_lock(&state->lock);
    NSString *key = (NSString *)k;
    NSDictionary *previous = [state->properties[key] retain];
    // Keep bindings for a plain Stop/Start. The first replacement of each
    // map after Stop must not inherit handlers or pools from the old graph.
    unsigned map = CFEqual(k, CFSTR("VideoOutputConfigurations")) ? 1 :
                   CFEqual(k, CFSTR("VideoOutputsEnabled")) ? 2 : 4;
    NSDictionary *base = (state->outputWrites & map) ? previous : nil;
    NSDictionary *next = v ? oneios_update_outputs(base, (NSDictionary *)v) : nil;
    int retired = -1;
    bool selected48=oneios_photo48_selected_locked(state);
    bool stillUpdate=map==1 && [(NSDictionary *)v objectForKey:@"StillImage"] &&
        !state->zoomVideoMode && (oneios_photo24_selected_locked(state) || selected48);
    uint8_t code=0;
    bool claimed48=false, accepted48=false;
    if (stillUpdate) {
      id still=next[@"StillImage"];
      uint32_t w=0,h=0,rw=0,rh=0;
      code=oneios_photo_bound_nv12(still,&w,&h)?oneios_highres_native_code(w,h):0;
      claimed48=oneios_highres_native_code(w,h)==2 || ([still isKindOfClass:[NSDictionary class]] &&
          oneios_positive_u32(still[@"Width"],&rw) && oneios_positive_u32(still[@"Height"],&rh) &&
          oneios_highres_native_code(rw,rh)==2);
      accepted48=selected48 && code==2 && state->photoHiresSelected==2;
    }
    // Canonical24 may rebind from a failure-authorized 12MP pool.
    // 48MP selects a separate FormatIndex/arena: a mismatched pool cannot
    // silently switch native modes within the same row.
    if (stillUpdate && oneios_group_photo_candidate(state) && state->control && state->pumping && !state->opening &&
        !state->formatRestartPending && (state->photoHiresSelected || state->photo24FallbackActive) &&
        (state->logicalRoles==(state->photoHiresSelected==2?oneios_role_bit(ONEIOS_ROLE_WIDE):OneIOSLogicalRearRoles) ||
         (state->logicalRequested && !state->logicalRoles))) {
      float display=state->requestedDisplay>0?state->requestedDisplay:oneios_display_base(&state->zoomInventory,state->role);
      uint16_t milli=oneios_logical_milli(display);
      int stage=oneios_highres_pending_format(selected48,code,state->photoHiresMask,
          state->shuttersPending,state->highresDelivering,state->role==ONEIOS_ROLE_WIDE,milli);
      int rebind=stage ? (stage<0?-1:0) : oneios_highres_rebind(state->photoHiresSelected,state->photo24FallbackActive,code,
          state->photoHiresMask & (selected48 ? 2u : 1u),
          state->shuttersPending,state->highresDelivering,state->role==ONEIOS_ROLE_WIDE,milli);
      if (rebind<0) {
        if (claimed48 || code==2) {
          if (!state->photo48RebindBlocked) os_log(OS_LOG_DEFAULT,"oneios-camera-photo48: rejected native rebind; shutter blocked");
          state->photo48RebindBlocked=true;
        }
        pthread_mutex_unlock(&state->lock); [previous release]; return -12784;
      }
      if (rebind>0) {
        retired=oneios_retire_transport_locked(state);
        accepted48=code==2 && retired>=0;
      }
    }
    bool blocked=oneios_photo48_rebind_blocked(state->photo48RebindBlocked,stillUpdate,claimed48,code,accepted48);
    if (blocked && !state->photo48RebindBlocked) os_log(OS_LOG_DEFAULT,"oneios-camera-photo48: awaiting valid native rebind; shutter blocked");
    state->photo48RebindBlocked=blocked;
    state->outputWrites |= map;
    if (next) state->properties[key] = next;
    else [state->properties removeObjectForKey:key];
    if (previous != next && ![previous isEqual:next]) {
      ++state->outputRevision;
      state->outputsChanged = true;
      oneios_pool_startup_cancel(&state->recordPoolStartup);
    }
    if (retired>=0) oneios_unpublish_locked(state);
    pthread_mutex_unlock(&state->lock);
    [previous release];
    if (retired>=0) { shutdown(retired, SHUT_RDWR); close(retired); }
    return 0;
  }
"#,
            "  oneios_handle_control_set(state, k, v);\n",
            "  // Do not let a command dictionary shadow the numeric property readback.\n",
            "  if (CFEqual(k, CFSTR(\"ExposureBias\")) || CFEqual(k, CFSTR(\"ExposureTargetBias\"))) return 0;"
        ),
        "set() controls and TorchLevel",
    )?;
    if metering {
        // The OneiOS AF/AE regions are separate, full-resolution rectangles.
        // Compact iDroid metering bytes collide with our camera control tags.
        out = replace_once(&out, "  send_metering(state, k, (id)v);\n", "", "camera metering wire")?;
        out = replace_once(
            &out,
            section(&out, "static void start_controls(", "static int set(CFTypeRef o,")?,
            "",
            "camera metering replay",
        )?;
    }
    if source.contains("static void send_target_fps_locked(") {
        // The OneiOS host accepts one target rate per negotiated mode, and
        // selects the matching Camera2 range. Never send iDroid's tag 6.
        out = replace_once(
            &out,
            section(&out, "// Under the stream lock. A point carries", "static int set(CFTypeRef o,")?,
            concat!(include_str!("../../../../../userland/ikernel-camera/legacy_rate_replay.inc"), "\n"),
            "camera frame rate control",
        )?;
        out = replace_once(
            &out,
            "    int cap = state->maxFrameRate >= 60 ? 60 : 30;",
            "    int cap = state->videoFPS > 0 ? state->videoFPS : (state->maxFrameRate >= 60 ? 60 : 30);",
            "camera frame rate ceiling",
        )?;
        out = replace_once(
            &out,
            "if (!isnan(d) && !isinf(d) && d > 0.0) val = (int)lround(d);",
            "if (isfinite(d) && d > 0.0) val = (int)lround(fmin(d, cap));",
            "camera bounded frame rate",
        )?;
    }
    if source.contains("static uint8_t flash_command_for_value(") {
        // Tags 3 and 4 select other OneiOS features. Set the HAL flash
        // control first, then issue the ordinary one-byte still request.
        out = replace_once(
            &out,
            section(
                &out,
                "      if (!flashVal) flashVal = state->properties",
                "      ssize_t n;\n      do {\n        n = send(state->control - 1, &shutter,",
            )?,
            r#"      uint8_t mode = state->hasFlashMode ? state->flashMode : 0;
      if (flashVal) {
        uint8_t command = flash_command_for_value(flashVal);
        mode = command == CAMERA_CMD_STILL_FLASH_ON ? 1 : command == CAMERA_CMD_STILL_FLASH_AUTO ? 3 : 0;
      }
      oneios_send_u8_ctrl(state->control - 1, ONEIOS_OP_FLASH_MODE, state->front ? 0 : mode);
      const uint8_t shutter = 1;
"#,
            "OneiOS photo flash",
        )?;
        out = replace_once(&out,
            "    if (state->control && state->hasStillOutput) {",
            r#"    // Existing StillImageCaptureNow boundary: record only payload shape
    // (never values) for the native Photo48 selection receipt.
    if (state->photoHiresMask && [(id)v isKindOfClass:[NSDictionary class]]) {
      static unsigned shapeLogs;
      if (__atomic_fetch_add(&shapeLogs,1u,__ATOMIC_RELAXED)<8u) {
        NSDictionary *request=(NSDictionary *)v;
        NSMutableArray *shape=[NSMutableArray array];
        for (id key in request) {
          if (shape.count>=16u) break;
          if (![key isKindOfClass:[NSString class]] || [key length]>64u) continue;
          if ([key rangeOfCharacterFromSet:[[NSCharacterSet alphanumericCharacterSet] invertedSet]].location!=NSNotFound) continue;
          id value=request[key];
          NSString *kind=[value isKindOfClass:[NSNumber class]]?@"number":
              [value isKindOfClass:[NSDictionary class]]?@"dictionary":
              [value isKindOfClass:[NSArray class]]?@"array":
              [value isKindOfClass:[NSString class]]?@"string":@"other";
          [shape addObject:[NSString stringWithFormat:@"%@:%@",key,kind]];
        }
        os_log(OS_LOG_DEFAULT,"oneios-camera-photo-shutter: mode=%{public}u keys=%{public}@",state->photoHiresSelected,
            [shape componentsJoinedByString:@","]);
      }
    }
    if (state->control && state->hasStillOutput && oneios_hires_output_current_locked(state) && (!state->separateVideoTransport || (state->sharedArenaReady && ((state->photoHiresSelected || state->photo24FallbackActive) ? oneios_highres_capture_ready(state->shuttersPending,state->highresDelivering) : state->shuttersPending < OneIOSPhotoMaxPending))) && (!state->privateLogicalRequested || state->shuttersPending==0)) {"#,
            "camera shutter readiness")?;
        out = replace_once(
            &out,
            "      if (n == 1) err = 0;",
            "      if (n == 1) { err = 0; if (state->separateVideoTransport) ++state->shuttersPending; }",
            "camera shutter credit",
        )?;
        // Tag 2 is already the compact OneiOS AF/AE record. Asking for a
        // second layout here would desynchronize the frame stream.
        out = replace_once(
            &out,
            section(
                &out,
                "  if (active) {\n    const uint8_t enableMeta",
                "  if (active && read_all(fd, sizes, sizeof(sizes))",
            )?,
            "",
            "camera feedback request",
        )?;
        out = replace_once(&out, "    pthread_mutex_lock(&state->lock);\n    struct SceneMeta sceneMeta = state->sceneMeta;\n    pthread_mutex_unlock(&state->lock);\n", "", "camera feedback snapshot")?;
    }
    let start_guard = "static int start_stream(CFTypeRef stream) {\n  struct StreamState *state = CMBaseObjectGetDerivedStorage(stream);\n  pthread_mutex_lock(&state->lock);\n";
    out = replace_once(
        &out,
        start_guard,
        r#"static int start_stream(CFTypeRef stream) {
  return oneios_start_session(stream, 0);
}
static int oneios_start_session(CFTypeRef stream, uint64_t restart) {
  struct StreamState *state = CMBaseObjectGetDerivedStorage(stream);
  pthread_mutex_lock(&state->lock);
  // A live mode change already owns a Start. Never wait on this pump from
  // a Fig callback, or reopen it after an explicit Stop or a newer session.
  if (state->opening || (restart ? !oneios_restart_due_locked(state, restart) : state->formatRestartPending)) {
    pthread_mutex_unlock(&state->lock);
    return 0;
  }
"#,
        "start_stream format restart guard",
    )?;
    out = replace_once(
        &out,
        "  state->pumping = false;\n  pthread_cond_broadcast(&state->done);\n  pthread_mutex_unlock(&state->lock);\n  if (staleControl >= 0) close(staleControl);",
        r#"  state->pumping = false;
  bool restart = oneios_restart_due_locked(state, session);
  pthread_cond_broadcast(&state->done);
  pthread_mutex_unlock(&state->lock);
  if (staleControl >= 0) close(staleControl);
  if (restart) {
    // The old session owns a retain through this call. Its pools and
    // socket are gone. A Stop racing open() also invalidates expectedSession.
    int err = oneios_start_session(stream, session);
    pthread_mutex_lock(&state->lock);
    if (oneios_restart_due_locked(state, session)) state->formatRestartPending = false;
    pthread_mutex_unlock(&state->lock);
    os_log(OS_LOG_DEFAULT, "oneios-mode: format restart result=%{public}d", err);
  }"#,
        "pump handoff to new format",
    )?;
    // Metering-capable iDroid publishes control through start_controls(), older
    // sources assign the descriptor inline. Both revalidation and final wire
    // publication must refer to the identical, checked anchor.
    let publish_controls = if metering {
        "  start_controls(state, control);\n  state->pumping = true;"
    } else {
        "  state->control = control + 1;\n  state->pumping = true;"
    };
    if multiport {
        // Only this pinned provider family has independently bound movie outputs.
        out = replace_once(
            &out,
            "  while (state->pumping)\n    pthread_cond_wait(&state->done, &state->lock);\n  if (state->control) {",
            "  uint64_t requestedSession = state->session;\n  while (state->pumping)\n    pthread_cond_wait(&state->done, &state->lock);\n  if (state->opening || state->session != requestedSession || state->control ||\n      (restart ? !oneios_restart_due_locked(state, restart) : state->formatRestartPending)) {",
            "recheck opening generation after pump wait",
        )?;
        out = replace_once(
            &out,
            "static int oneios_start_session(CFTypeRef stream, uint64_t restart) {",
            concat!(
                include_str!("../../../../../userland/ikernel-camera/movie_outputs.inc"),
                "\nstatic int oneios_start_session(CFTypeRef stream, uint64_t restart) {"
            ),
            "profiled movie startup bindings",
        )?;
        out = replace_once(
            &out,
            "  bool hasStillOutput;\n  if (!stream_outputs(state->properties, &hasStillOutput, true).count) {",
            r#"  // Fig starts even the two rear ports whose StreamingOutputsEnabled is false.
  // The group has one transport. Opening a standby socket would preempt its primary.
  if (state->standbyPort) {
    pthread_mutex_unlock(&state->lock);
    return 0;
  }
  // A graph-only 48MP constituent may be configured before group activation,
  // but never open an independent transport even if Fig starts that port.
  if (oneios_photo48_standby_format(oneios_selected_photo_format_locked(state))) {
    pthread_mutex_unlock(&state->lock);
    return -12784;
  }
  // Fig can still be replacing the output dictionaries during a handoff.
  // The new pump collects those changes before delivery.
  bool hasStillOutput = false, lateMovieStill = false;
  if (restart) (void)stream_outputs(state->properties, &hasStillOutput, false);
  if (!restart && !oneios_initial_graph_locked(state, &hasStillOutput, &lateMovieStill, false)) {
    if (oneios_photo24_binding_failed_locked(state)) oneios_photo24_failure_locked(state,"Fig still binding");
"#,
            "single rear group transport",
        )?;
        out = replace_once(
            &out,
            publish_controls,
            &[
                r#"  {
    // open() releases the lock, so the current graph may no longer be the
    // Photo/Movie graph validated before open. Validate the latest bindings.
    bool latestStill = false, stillDeferred = false;
    bool ready = oneios_initial_graph_locked(state, &latestStill, &stillDeferred, true);
    if (!ready && !restart) {
      if (oneios_photo24_binding_failed_locked(state)) oneios_photo24_failure_locked(state,"Fig still rebind");
      state->hasStillOutput = false;
      if (state->opening && state->openingSession == expectedSession) state->opening = false;
      pthread_mutex_unlock(&state->lock);
      shutdown(fd, SHUT_RDWR); close(control); close(fd);
      return -12780;
    }
    // During a format restart Fig may bind new pools only after Start.
    // Refresh from the latest graph, but allow its existing deferred handoff.
    // The pump admits individual bound outputs and not stale snapshots.
    if (!ready) (void)stream_outputs(state->properties, &latestStill, false);
    state->hasStillOutput = latestStill;
    if (ready && (lateMovieStill || stillDeferred) && oneios_profiled_movie_locked(state))
      os_log(OS_LOG_DEFAULT, "oneios-start: movie realtime outputs ready, deferred still=%{public}d", stillDeferred);
  }
"#,
                publish_controls,
            ]
            .concat(),
            "revalidate late movie still after open",
        )?;
        out = replace_once(
            &out,
            "      for (size_t y = 0; y < src.height; ++y)\n        memcpy((uint8_t *)dst.data + y * dst.rowBytes, start + y * width, cropWidth);",
            r#"      // A synchronous strip copy keeps the pool locked until every worker finishes.
      size_t strips = MIN((size_t)4, src.height);
      dispatch_apply(strips, dispatch_get_global_queue(DISPATCH_QUEUE_PRIORITY_DEFAULT, 0), ^(size_t i) {
        size_t begin = src.height * i / strips, end = src.height * (i + 1) / strips;
        uint8_t *to = (uint8_t *)dst.data + begin * dst.rowBytes;
        if (width == cropWidth && dst.rowBytes == cropWidth) {
          memcpy(to, start + begin * width, (end - begin) * cropWidth);
        } else {
          for (size_t y = begin; y < end; ++y)
            memcpy(to + (y - begin) * dst.rowBytes, start + y * width, cropWidth);
        }
      });"#,
            "parallel camera plane copy",
        )?;
        out = replace_once(
            &out,
            "  CFStringRef port = state->port;\n  const char *device = state->device;",
            concat!(
                "  CFStringRef port = (CFStringRef)state->portType;\n",
                "  const char *device = state->front ? \"/dev/idroid-camera-front-stream\" : \"/dev/idroid-camera-stream\";"
            ),
            "start_stream OneiOS device",
        )?;
    }
    out = replace_once(
        &out,
        "  uint64_t expectedSession = state->session;\n  pthread_mutex_unlock(&state->lock);",
        r#"  // The secondary's graph-only UHD row can be configured before group
  // activation. It must never become a standalone/ineligible HAL start.
  if (!oneios_can_open_movie_tuple(&state->zoomInventory, state->role, state->zoomVideoMode, state->standbyVideoModes) &&
      !oneios_can_try_group_for_missing_physical(state, state->zoomGroupMask, state->role, state->zoomVideoMode)) {
    os_log(OS_LOG_DEFAULT, "oneios-mode: physical-start-denied role=%{public}u tuple=%{public}x standby=%{public}x", state->role, state->zoomVideoMode, state->standbyVideoModes);
    pthread_mutex_unlock(&state->lock);
    return -12784;
  }
  uint64_t expectedSession = state->session;
  state->opening = true; state->openingSession = expectedSession;
  pthread_mutex_unlock(&state->lock);"#,
        "own socket open generation",
    )?;
    // The physical source has two stopped/superseded generation checks after
    // open. The synthetic provider fixture deliberately has neither.
    out = out.replace(
        "  if (state->control || state->session != expectedSession) {\n    int alreadyRunning = state->control != 0;",
        "  if (state->control || state->session != expectedSession) {\n    if (state->opening && state->openingSession == expectedSession) state->opening = false;\n    int alreadyRunning = state->control != 0;",
    );
    let port_expr = if multiport { "(NSString *)port" } else { "front ? @\"PortTypeFront\" : @\"PortTypeBack\"" };
    let meta_port = if multiport {
        "(NSString *)port"
    } else {
        "state->portType ?: (front ? @\"PortTypeFront\" : @\"PortTypeBack\")"
    };
    if source.contains("supported_size(sizes[0]) && supported_size(sizes[1])) {") {
        out = replace_once(&out,
            "  struct FrameSize sizes[2];\n",
            "  struct FrameSize sizes[2];\n  pthread_mutex_lock(&state->lock); uint8_t offeredHires = state->session==session ? state->photoHiresSelected : 0; bool fallback12=state->session==session && state->photo24FallbackActive; uint64_t offeredRevision=offeredHires==1 ? state->photo24AttemptRevision : state->outputRevision; pthread_mutex_unlock(&state->lock);\n",
            "highres selection snapshot")?;
        out = replace_once(&out,
            "  if (active && read_all(fd, sizes, sizeof(sizes)) &&",
            "  bool headerRead=active && read_all(fd,sizes,sizeof(sizes));\n  if (headerRead && offeredHires==1 && oneios_photo24_failure_header(sizes,sizeof(sizes))) oneios_photo24_failure_live(state,session,offeredRevision,\"host startup\");\n  if (headerRead &&",
            "explicit Photo24 startup failure")?;
        out = replace_once(&out,
            "supported_size(sizes[0]) && supported_size(sizes[1])) {",
            "supported_size(sizes[0]) && (offeredHires ? (sizes[0].width==1440 && sizes[0].height==1080 && oneios_highres_photo_code(sizes[1].width,sizes[1].height)==offeredHires) : supported_size(sizes[1])) && (!fallback12 || (sizes[1].width==4000 && sizes[1].height==3000 && sizes[0].width==1440 && sizes[0].height==1080))) {",
            "exact highres header")?;
        out = replace_once(
            &out,
            "size_t capacity = MAX((size_t)sizes[0].width * sizes[0].height,",
            "size_t capacity = offeredHires ? 0 : MAX((size_t)sizes[0].width * sizes[0].height,",
            "shared highres needs timestamp scratch only",
        )?;
    }
    let original_pump = if bgra {
        section(
            &out,
            "    int64_t first = 0;\n    CMTime base = kCMTimeInvalid;",
            "\n  }\n  [outputs release];\n  free(scratch.bytes);",
        )?
        .to_owned()
    } else {
        concat!(
            "    int64_t first = 0;\n",
            "    CMTime base = kCMTimeInvalid;\n",
            "    // The viewfinder and recorder both retain buffers from this continuous output.\n",
            "    // Bound the backlog without limiting individual still requests.\n",
            "    NSDictionary *captureLimits = @{(id)kCVPixelBufferPoolAllocationThresholdKey : @6};\n",
            "    // VT holds source buffers while MediaCodec starts and returns its parameter sets.\n",
            "    // Allow up to 400 ms more at 30 fps, including the first replies after setup.\n",
            "    NSDictionary *startupLimits = @{(id)kCVPixelBufferPoolAllocationThresholdKey : @18};\n",
            "    int drainFrames = 0;\n",
            "    while (buf && active) {\n",
            "      uint8_t tag = 0;\n",
            "      if (!read_all(fd, &tag, 1) || tag > 1) break;\n",
            "      int frameWidth = sizes[tag].width, frameHeight = sizes[tag].height;\n",
            "      if (!read_all(fd, buf, 8 + (size_t)frameWidth * frameHeight * 3 / 2)) break;\n",
            "      @autoreleasepool {\n",
            "        NSArray *previous = nil;\n",
            "        pthread_mutex_lock(&state->lock);\n",
            "        active = (state->session == session && state->control != 0);\n",
            "        if (active && (!outputs || state->outputsChanged)) {\n",
            "          previous = outputs;\n",
            "          outputs = [stream_outputs(state->properties, &state->hasStillOutput, false) retain];\n",
            "          state->outputsChanged = false;\n",
            "        }\n",
            "        pthread_mutex_unlock(&state->lock);\n",
            "        [previous release];\n",
            "        if (!active) break;\n",
            "        int64_t ts;\n",
            "        memcpy(&ts, buf, sizeof(ts));\n",
            "        if (!first) {\n",
            "          first = ts;\n",
            "          base = CMClockGetTime(CMClockGetHostTimeClock());\n",
            "        }\n",
            "        CMTime pts = CMTimeAdd(base, CMTimeMake(ts - first, 1000000000));\n",
            "        NSDictionary *limits = captureLimits;\n",
            "        if (tag == 0) {\n",
            "          if (cameraEncoderStarting()) {\n",
            "            drainFrames = 3;\n",
            "            limits = startupLimits;\n",
            "          } else if (drainFrames) {\n",
            "            --drainFrames;\n",
            "            limits = startupLimits;\n",
            "          }\n",
            "        }\n",
            "        for (NSDictionary *output in outputs) {\n",
            "          BOOL still = [output[@\"StillImage\"] boolValue];\n",
            "          if (still != (tag == 1))\n",
            "            continue;\n",
            "          CVPixelBufferPoolRef pool = (CVPixelBufferPoolRef)output[@\"BufferPool\"];\n",
            "          FrameHandler emit = output[@\"PixelBufferHandler\"];\n",
            "          CVPixelBufferRef pixel = NULL;\n",
            "          if (CVPixelBufferPoolCreatePixelBufferWithAuxAttributes(\n",
            "                  NULL, pool, still ? NULL : (CFDictionaryRef)limits, &pixel))\n",
            "            continue;  // a busy pool must not starve the other consumers\n",
            "          OSType format = CVPixelBufferGetPixelFormatType(pixel);\n",
            "          if ((format != kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange &&\n",
            "               format != kCVPixelFormatType_420YpCbCr8BiPlanarFullRange) ||\n",
            "              !fill_nv12(pixel, buf + 8, frameWidth, frameHeight)) {\n",
            "            CVPixelBufferRelease(pixel);\n",
            "            continue;\n",
            "          }\n",
            "          CVBufferSetAttachment(pixel, kCVImageBufferYCbCrMatrixKey,\n",
            "                                kCVImageBufferYCbCrMatrix_ITU_R_601_4,\n",
            "                                kCVAttachmentMode_ShouldPropagate);\n",
            "          CVBufferSetAttachment(pixel, CFSTR(\"MetadataDictionary\"),\n",
            "                                (CFTypeRef) @{@\"PortType\" : $PORT},\n",
            "                                kCVAttachmentMode_ShouldPropagate);\n",
            "          emit(pixel, pts);\n",
            "          if (output == outputs.firstObject)\n",
            "            count++;\n",
            "          CVPixelBufferRelease(pixel);\n",
            "          // A handler can stop its own stream without waiting for the pump.\n",
            "          if (output != outputs.lastObject) {\n",
            "            pthread_mutex_lock(&state->lock);\n",
            "            active = state->session == session && state->control != 0;\n",
            "            pthread_mutex_unlock(&state->lock);\n",
            "            if (!active) break;\n",
            "          }\n",
            "        }\n",
            "      }\n",
            "    }"
        )
        .replace("$PORT", port_expr)
    };
    out = replace_once(
        &out,
        &original_pump,
        &concat!(
            "    static dispatch_queue_t stillQueue = NULL;\n",
            "    static dispatch_once_t stillQueueOnce;\n",
            "    dispatch_once(&stillQueueOnce, ^{\n",
            "      stillQueue = dispatch_queue_create(\"oneios.camera.still\", DISPATCH_QUEUE_SERIAL);\n",
            "    });\n",
            "    int64_t first = 0;\n",
            "    CMTime base = kCMTimeInvalid;\n",
            "    CMTime lastPts[2] = {kCMTimeInvalid, kCMTimeInvalid};\n",
            "    NSDictionary *crop[2] = {nil, nil};\n",
            "    float cropZoom[2] = {0, 0};\n",
            "    uint32_t captureID = 0;\n",
            "    // Only a recording edge may permit a second, bounded allocation after a threshold failure.\n",
            "    NSDictionary *captureLimits = @{(id)kCVPixelBufferPoolAllocationThresholdKey : @(OneIOSPoolBase)};\n",
            "    CVPixelBufferPoolRef measuredPool = NULL;\n",
            "    uint64_t measuredRevision = 0;\n",
            "    size_t measuredBacking = 0;\n",
            "    NSUInteger realtimeBound = 0;\n",
            "    uint64_t startupRetries = 0, startupRecovered = 0, startupRejectedBacking = 0, startupRejectedEpoch = 0;\n",
            "    struct OneIOSPrivatePrimaryPool privatePrimaryPool = {0};\n",
            "    uint64_t privatePrimaryAttempts=0, privatePrimaryRecovered=0, privatePrimaryDenied=0, privatePrimaryStale=0;\n",
            "    uint64_t pumpStarted = torch_now_ns();\n",
            "    uint64_t received[2] = {0}, unbound[2] = {0};\n",
            "    struct { uint64_t attempted, admitted, pool, threshold, conversion, stale, firstPressureMs; } frameStats[3] = {0};\n",
            r#"    struct OneIOSSharedArena arena = {0}, highresArena = {0};
    pthread_mutex_lock(&state->lock);
    active = active && state->session==session && state->control!=0;
    size_t sharedSlotBytes = oneios_shared_slot_bytes(sizes[0].width, sizes[0].height);
    bool sharedRequested = state->session == session && state->sharedOfferRequested;
    bool privateRequested = state->session == session && state->privateLogicalRequested;
    bool photoRequested = state->session == session && state->photoStillRequested;
    bool sharedRequired = state->session == session && state->separateVideoTransport;
    bool highres = state->session==session && state->photoHiresSelected!=0;
    bool wide50 = highres && state->photoHiresSelected==2;
    unsigned highresLogs=0;
    bool rawAllowed = !state->wireMovieOnly && !privateRequested && !highres && !fallback12;
    size_t stillBytes = highres ? oneios_highres_slot_bytes(sizes[1].width,sizes[1].height) :
        sharedRequired ? oneios_shared_slot_bytes(sizes[1].width, sizes[1].height) : 0;
    bool privateAck = false, photoAck = false, logicalAck = false;
    bool appliedRequested = state->session == session && state->appliedZoomRequested;
    unsigned appliedWire = OneIOSZoomWireUnknown;
    uint64_t boundaryRevision=offeredRevision;
    int pendingApplied = -1;
    uint64_t appliedKnown[2] = {0}, appliedUnknown[2] = {0};
    uint8_t lastAppliedRole = 255;
    int stillRole = -1; // A logical still consumes exactly its own role record (0 = unknown).
    bool sharedEnabled = sharedRequested && sharedSlotBytes != 0;
    unsigned startRole = state->role;
    pthread_mutex_unlock(&state->lock);
    uint64_t sharedReceived = 0, sharedReleased = 0, legacyPreviewReceived = 0;
    uint64_t sharedStillReceived = 0, inlineStillReceived = 0, rawStillReceived = 0;
    if (sharedRequired && (!sharedEnabled || !stillBytes)) active = false;
    // PRIVATE UHD preview delivery only; preserve ordinary movie/Photo behavior.
    struct OneIOSGuestTiming perfRead = {0}, perfAlloc[2] = {0}, perfCopy[2] = {0},
        perfEmit[2] = {0}, perfRelease = {0}, perfFrame = {0};
    uint64_t dualPrepared = 0, splitLeases = 0, areaFrames = 0, halfFrames = 0, areaFallback = 0;
    uintptr_t lastSecondaryPool=0;
    uint64_t lastSecondaryRevision=0;
    unsigned secondaryShapeLogs=0;
    while (buf && active) {
      uint64_t readStarted = privateRequested ? torch_now_ns() : 0;
      uint8_t tag = 0;
      int arenaFd = -1;
      if (sharedEnabled ? !oneios_shared_read_tag(fd, &tag, &arenaFd) : !read_all(fd, &tag, 1)) break;
      if (tag==OneIOSPhoto24Failed) {
        if (arenaFd>=0) close(arenaFd);
        else if (oneios_photo24_failure_record(tag,offeredHires,pendingApplied,stillRole,arenaFd))
          oneios_photo24_failure_live(state,session,boundaryRevision,"host operation");
        break;
      }
      if (!oneios_photo_record_allowed(tag, photoAck, stillRole) ||
          !oneios_applied_zoom_record_allowed(tag, appliedRequested, logicalAck, appliedWire, pendingApplied)) {
        if (arenaFd >= 0) close(arenaFd);
        break;
      }
      if (tag == OneIOSAppliedZoomFrame) {
        uint8_t ratio[4];
        if (!read_all(fd, ratio, sizeof(ratio))) break;
        uint32_t milli = oneios_shared_u32(ratio);
        if (!oneios_valid_applied_zoom(milli) || (highres && !oneios_hires_applied_allowed(wide50,false,(int)milli))) break;
        pendingApplied = (int)milli;
        continue;
      }
      bool shutterPending = false;
      if (tag == OneIOSPhotoStillRole || tag == OneIOSSharedStill || tag == OneIOSHighresStill || (sharedRequired && tag == 3)) {
        pthread_mutex_lock(&state->lock);
        shutterPending = state->session == session && state->control && state->shuttersPending;
        pthread_mutex_unlock(&state->lock);
        if ((tag == OneIOSPhotoStillRole || tag == OneIOSSharedStill || tag == OneIOSHighresStill) &&
            (!sharedRequired || !shutterPending)) break;
      }
      if (sharedRequired && !oneios_required_image_allowed(tag, arena.epoch != 0 && (!highres || highresArena.epoch!=0), shutterPending,
            rawAllowed && !logicalAck)) {
        os_log(OS_LOG_DEFAULT, "oneios-camera-shared: required arena payload refused tag=%{public}u", tag); break;
      }
      if ((tag==OneIOSHighresStill && !highres) || (tag==OneIOSSharedStill && highres)) break;
      if (highres && (tag==OneIOSHighresStill || tag==OneIOSSharedFrame) &&
          !oneios_hires_applied_allowed(wide50,tag==OneIOSHighresStill || appliedWire==OneIOSZoomWireUnknown,pendingApplied)) break;
      if (tag == OneIOSPhotoStillRole) {
        uint8_t role = 0;
        if (!read_all(fd, &role, 1) || (role && !(OneIOSLogicalRearRoles & oneios_role_bit(role))) || (highres && !oneios_hires_role_allowed(wide50,role))) break;
        stillRole = role;
        continue;
      }
      if (tag == OneIOSSharedOffer || tag == OneIOSHighresOffer) {
        bool stillOffer=tag==OneIOSHighresOffer;
        if ((privateRequested && !privateAck) || ((highres || fallback12) && !photoAck) || (stillOffer && !highres)) {
          if (arenaFd>=0) close(arenaFd); break;
        }
        uint8_t offer[OneIOSSharedOfferBytes];
        if (!sharedEnabled || arenaFd < 0) { if (arenaFd>=0) close(arenaFd); break; }
        if (!read_all(fd, offer, sizeof(offer))) { close(arenaFd); break; }
        struct OneIOSSharedArena *other=stillOffer ? &arena : &highresArena;
        if (other->epoch && other->epoch==oneios_shared_u64(offer)) { close(arenaFd); break; }
        enum OneIOSSharedMapResult mapped = stillOffer
            ? oneios_highres_map(&highresArena,arenaFd,offer,sizes[1].width,sizes[1].height)
            : oneios_shared_map(&arena, arenaFd, offer,
                !highres && stillBytes > sharedSlotBytes ? stillBytes : sharedSlotBytes);
        if (mapped == OneIOSSharedInvalid || (sharedRequired && mapped != OneIOSSharedMapped)) break;
        // READY(0) is a negotiated decline, only after validating the
        // entire offer/descriptor. Only non-strict hosts can continue sending V1.
        uint8_t decline[8] = {0};
        pthread_mutex_lock(&state->lock);
        bool ready = state->session == session && state->control != 0 &&
                     oneios_send_ctrl(fd, OneIOSSharedReady, mapped == OneIOSSharedMapped ? offer : decline, 8);
        if (ready && mapped==OneIOSSharedMapped && arena.epoch && (!highres || highresArena.epoch)) state->sharedArenaReady=true;
        pthread_mutex_unlock(&state->lock);
        if (!ready) break;
        if (mapped == OneIOSSharedUnavailable) {
          sharedEnabled = false; // one offer per socket, no shared descriptors after a decline
          os_log(OS_LOG_DEFAULT, "oneios-camera-shared: mmap unavailable; continuing V1");
        } else {
          os_log(OS_LOG_DEFAULT, "oneios-camera-shared: arena accepted %{public}ux%{public}u slots=%{public}u bytes=%{public}zu",
                 (unsigned)(stillOffer?sizes[1].width:sizes[0].width), (unsigned)(stillOffer?sizes[1].height:sizes[0].height), stillOffer?highresArena.slots:arena.slots, stillOffer?highresArena.slotBytes:arena.slotBytes);
        }
        continue;
      }
      uint8_t descriptor[OneIOSSharedFrameBytes];
      bool highresFrame = tag==OneIOSHighresStill;
      bool sharedStill = tag == OneIOSSharedStill || highresFrame;
      // Both the hires and authorized fallback rows may rebind on this stream.
      // Account for their still until Fig callback delivery, not just ring receipt.
      bool exclusiveStill = highresFrame || (fallback12 && sharedStill);
      bool shared = tag == OneIOSSharedFrame || sharedStill;
      uint8_t *payload = buf + 8;
      if (shared) {
        int64_t timestamp = 0;
        struct OneIOSSharedArena *sourceArena=highresFrame ? &highresArena : &arena;
        if (!sharedEnabled || !sourceArena->epoch || (sharedStill && (!stillBytes || stillBytes > sourceArena->slotBytes)) ||
            !read_all(fd, descriptor, sizeof(descriptor))) break;
        payload = oneios_shared_frame(sourceArena, descriptor, sharedStill ? stillBytes : sharedSlotBytes, &timestamp);
        if (!payload) break;
        memcpy(buf, &timestamp, sizeof(timestamp));
        if (!sharedStill) ++sharedReceived; // the existing v2_preview counter is preview-only
        tag = sharedStill ? 1 : 0;
      }
"#,
            "      if (tag == OneIOSLogicalReady || tag == OneIOSPrivateLogicalReady || tag == OneIOSPhotoLogicalReady) {\n",
            "        if (!oneios_logical_ack_matches(tag,privateRequested,photoRequested)) break;\n",
            "        uint8_t ack[2];\n",
            "        if (!read_all(fd, ack, sizeof(ack))) break;\n",
            "        pthread_mutex_lock(&state->lock);\n",
            "        bool accept = state->session == session && state->control && state->groupWideBase > 0 &&\n",
            "            state->zoomGroupMask == OneIOSLogicalRearRoles && (wide50 ? (state->logicalRequested && !state->logicalRoles && ack[0]==oneios_role_bit(ONEIOS_ROLE_WIDE) && ack[1]==ONEIOS_ROLE_WIDE) : oneios_logical_ack_valid(ack, state->logicalRequested, state->logicalRoles != 0));\n",
            "        if (accept) {\n",
            "          // May have received a legacy physical zoom while opening; translate\n",
            "          // the *latest* requested view into the new coordinate once.\n",
            "          float display = state->requestedDisplay > 0 ? state->requestedDisplay : oneios_display_base(&state->zoomInventory, state->role);\n",
            "          state->logicalRoles = ack[0]; state->feedbackRole = ack[1];\n",
            "          state->logicalMilli = state->offeredLogicalMilli; state->role = ONEIOS_ROLE_WIDE;\n",
            "          state->clientZoom = 0;\n",
            "          accept = oneios_apply_rear_zoom_and_lens_locked(state, fd, display * state->groupWideBase, state->groupWideBase);\n",
            "        }\n",
            "        pthread_mutex_unlock(&state->lock);\n",
            "        if (!accept) break;\n",
            "        logicalAck = true; privateAck = privateRequested; photoAck = photoRequested;\n",
            "        continue;\n",
            "      }\n",
            "      if (tag == 2) {\n",
            "        // Latest HAL preview feedback (little endian). Stills keep their separate tag and bias.\n",
            "        uint8_t record[5];\n",
            "        if (!read_all(fd, record, sizeof(record)) || (highres && !oneios_hires_role_allowed(wide50,record[0]))) break;\n",
            "        pthread_mutex_lock(&state->lock);\n",
            "        if (state->session == session) {\n",
            "          memcpy(&state->previewFeedback, record + 1, 4);\n",
            "          oneios_physical_feedback_locked(state, record[0], state->previewFeedback);\n",
            "          if (!state->logicalRoles) oneios_publish_mux_base_locked(state);\n",
            "        }\n",
            "        pthread_mutex_unlock(&state->lock);\n",
            "        continue;\n",
            "      }\n",
            "      if (privateRequested) {\n",
            "        pthread_mutex_lock(&state->lock);\n",
            "        bool allowed=state->session==session && state->control && oneios_private_payload_allowed(tag,shared,privateAck,state->sharedArenaReady && arena.data,state->shuttersPending);\n",
            "        pthread_mutex_unlock(&state->lock);\n",
            "        if (!allowed) { os_log(OS_LOG_DEFAULT, \"oneios-camera-private-video-v1 unacknowledged/unrequested payload refused\"); break; }\n",
            "      }\n",
            "      uint8_t *sensor __attribute__((cleanup(oneios_release_sensor_frame))) = NULL;\n",
            "      uint32_t sensorSize[2] = {0};\n",
            "      uint8_t sensorMetadata[128];\n",
            "      if (tag == 3) {\n",
            "        // Preserve the CFA layout until the guest ISP has the complete raw frame.\n",
            "        if (!read_all(fd, buf, 8) || !read_all(fd, sensorSize, sizeof(sensorSize))) break;\n",
            "        unsigned sw = sensorSize[0], sh = sensorSize[1];\n",
            "        if (sw < 2 || sh < 2 || sw > 4096 || sh > 3072 || ((sw|sh)&1)) break;\n",
            "        size_t rawBytes = (size_t)sw * sh * 2;\n",
            "        if (!read_all(fd, sensorMetadata, sizeof(sensorMetadata)) || memcmp(sensorMetadata, \"RAW1\", 4)) break;\n",
            "        sensor = malloc(4096 + rawBytes);\n",
            "        if (!sensor || !read_all(fd, sensor + 4096, rawBytes)) break;\n",
            "        tag = 1;\n",
            "      }\n",
            "      if (tag > 1) break;\n",
            "      int frameWidth = sizes[tag].width, frameHeight = sizes[tag].height;\n",
            "      if (!sensor && !shared && !read_all(fd, buf, 8 + (size_t)frameWidth * frameHeight * 3 / 2)) break;\n",
            "      const int frameApplied = pendingApplied; pendingApplied = -1;\n",
            "      if (logicalAck) appliedWire = frameApplied < 0 ? OneIOSZoomWireLegacy : OneIOSZoomWireApplied;\n",
            "      if (sharedRequested && !tag && !shared) ++legacyPreviewReceived;\n",
            "      if (tag) { if (sensor) ++rawStillReceived; else if (sharedStill) ++sharedStillReceived; else ++inlineStillReceived; }\n",
            "      NSArray *previous = nil;\n",
            "      pthread_mutex_lock(&state->lock);\n",
            "      active = (state->session == session && state->control != 0);\n",
            "      if (active && sharedRequired && tag) {\n",
            "        if (exclusiveStill) active=oneios_highres_take_delivery(&state->shuttersPending,&state->highresDelivering);\n",
            "        else if (state->shuttersPending) --state->shuttersPending;\n",
            "        else active = false; // unsolicited lease: close and revoke the socket\n",
            "      }\n",
            "      // An offer is only live BEFORE the first preview (or Photo shutter). Legacy hosts\n",
            "      // have no ACK; once their pixels arrive a late/duplicate ACK must not change crop ownership.\n",
            "      if (active && (!tag || photoRequested) && !state->logicalRoles) state->logicalRequested = false;\n",
            "      // Fig can enable a video-data output or swap a pool while preview runs.\n",
            "      if (active && (!outputs || state->outputsChanged)) {\n",
            "        previous = outputs;\n",
            "        @autoreleasepool {\n",
            "          outputs = [stream_outputs(state->properties, &state->hasStillOutput, false) retain];\n",
            "        }\n",
            "        state->outputsChanged = false;\n",
            "        measuredPool = NULL; measuredBacking = 0; realtimeBound = 0;\n",
            "        for (NSDictionary *output in outputs) if (![output[@\"StillImage\"] boolValue]) ++realtimeBound;\n",
            "      }\n",
            "      const uint64_t frameOutputRevision = state->outputRevision; boundaryRevision=frameOutputRevision;\n",
            "      bool startupPoolCandidate = active && tag == 0 && oneios_record_pool_eligible_locked(state);\n",
            "      if (active && tag == 0 && state->recordPoolStartup.armed)\n",
            "        oneios_pool_startup_frame(&state->recordPoolStartup, startupPoolCandidate && realtimeBound == 1,\n",
            "                                  session, frameOutputRevision, oneios_record_pool_now());\n",
            "      const bool privateUHD60 = state->zoomVideoMode==oneios_video_tuple(3840,2160,60);\n",
            "      const bool timePrivateUHD = privateRequested && shared && !tag &&\n",
            "          frameWidth==3840 && frameHeight==2160 &&\n",
            "          (privateUHD60 || state->zoomVideoMode==oneios_video_tuple(3840,2160,30));\n",
            "      const uint64_t privateRecordingSequence = state->recordingObserved.sequence;\n",
            "      const bool privateRecording = timePrivateUHD && privateUHD60 && privateAck && oneios_private_primary_recording_locked(state,session,frameOutputRevision,privateRecordingSequence);\n",
            "      uint32_t feedback = state->previewFeedback;\n",
            "      int frameFocusPosition = (feedback & 0x100) ? (int)(feedback & 255) :\n",
            "          (state->hasFocusPosition ? (int)lroundf(state->focusPosition * 255.0f) : -1);\n",
            "      // Fig commands use Q8 linear gain, but image metadata and EXIF use signed EV.\n",
            "      double frameExposureBias = (feedback & 0x800) ? (int16_t)(feedback >> 16) / 1000.0 :\n",
            "          log2((state->exposureBiasQ8 ?: 256u) / 256.0);\n",
            "      float frameZoom = fmaxf(1.0f, state->zoomFactor);\n",
            "      if (state->front) frameZoom = fmaxf(1.0f, frameZoom / ONEIOS_FRONT_UI_BASE_ZOOM);\n",
            "      uint8_t frameRole = (state->feedbackRole || state->logicalRoles) ? state->feedbackRole : state->role;\n",
            "      if (photoAck && tag) { frameRole = (uint8_t)stillRole; stillRole = -1; } // never borrow preview EXIF\n",
            "      float frameBase = oneios_optical_base(&state->zoomInventory, frameRole);\n",
            "      if (state->requestedOptical > 0 && frameBase > 0)\n",
            "        frameZoom = fminf(20.0f, fmaxf(1.0f, state->requestedOptical / frameBase));\n",
            "      pthread_mutex_unlock(&state->lock);\n",
            "      [previous release];\n",
            "      if (!active) break;\n",
            "      ++received[tag];\n",
            r#"      if (frameApplied >= 0) {
        ++(frameApplied ? appliedKnown : appliedUnknown)[tag];
        if (tag || frameRole != lastAppliedRole) {
          int64_t appliedTs = 0; memcpy(&appliedTs, buf, sizeof(appliedTs));
          os_log(OS_LOG_DEFAULT, "oneios-zoom: received role=%{public}u applied_milli=%{public}d still=%{public}u ts=%{public}lld",
                 frameRole, frameApplied, tag, (long long)appliedTs);
          if (!tag) lastAppliedRole = frameRole;
        }
      }
      if (timePrivateUHD) oneios_guest_timing_note(&perfRead, readStarted, torch_now_ns());
      // Prepare both independent Fig pool buffers before returning a shared lease.
      // Callbacks remain serial on the pump; neither can see the arena mapping.
      // A configured StillImage may coexist with the two realtime outputs.
      // The tag filter below excludes it before allocating or deferring a callback.
      bool splitLease = timePrivateUHD && realtimeBound == OneIOSGuestPrivatePairMax;
      struct { CVPixelBufferRef pixel; FrameHandler emit; unsigned stats; bool first;
               uint64_t privateRetrySequence; } pending[OneIOSGuestPrivatePairMax] = {0};
      unsigned pendingCount = 0;
      CMTime pendingPTS = kCMTimeInvalid;
"#,
            "      @autoreleasepool {\n",
            "        NSData *mosaic = nil;\n",
            "        bool hasDNG = sensor && oneios_dng_header(sensor, sensorMetadata, sensorSize[0], sensorSize[1]);\n",
            "        if (sensor) {\n",
            "          size_t length = 4096 + (size_t)sensorSize[0]*sensorSize[1]*2;\n",
            "          // Transfer ownership, including any lazy reads by Core Image.\n",
            "          mosaic = [NSData dataWithBytesNoCopy:sensor length:length freeWhenDone:YES];\n",
            "          sensor = NULL;\n",
            "          if (!mosaic) break;\n",
            "        }\n",
            "        int64_t ts = 0;\n",
            "        memcpy(&ts, buf, sizeof(ts));\n",
            "        if (!first && ts > 0) {\n",
            "          first = ts;\n",
            "          base = CMClockGetTime(CMClockGetHostTimeClock());\n",
            "        } else if (!CMTIME_IS_VALID(base)) {\n",
            "          base = CMClockGetTime(CMClockGetHostTimeClock());\n",
            "        }\n",
            "        int64_t deltaNs = (first && ts >= first) ? (ts - first) : 0;\n",
            "        CMTime pts = CMTimeAdd(base, CMTimeMake(deltaNs, 1000000000));\n",
            "        if (CMTIME_IS_VALID(lastPts[tag]) && CMTimeCompare(pts, lastPts[tag]) <= 0) {\n",
            "          pts = CMTimeAdd(lastPts[tag], CMTimeMake(1, 1000000000));\n",
            "        }\n",
            "        lastPts[tag] = pts;\n",
            "        pendingPTS = pts;\n",
            "        bool anyBound = false;\n",
            "        for (NSDictionary *output in outputs) {\n",
            "          BOOL still = [output[@\"StillImage\"] boolValue];\n",
            "          if (still != (tag == 1))\n",
            "            continue;\n",
            "          anyBound = true;\n",
            "          // 0: primary preview, 1: auxiliary realtime, 2: still (enqueued).\n",
            "          unsigned stats = still ? 2 : [output[@\"Preview\"] boolValue] ? 0 : 1;\n",
            "          ++frameStats[stats].attempted;\n",
            "          CVPixelBufferPoolRef pool = (CVPixelBufferPoolRef)output[@\"BufferPool\"];\n",
            "          FrameHandler emit = output[@\"PixelBufferHandler\"];\n",
            "          CVPixelBufferRef pixel = NULL;\n",
            "          uint64_t allocationStart = timePrivateUHD ? torch_now_ns() : 0;\n",
            "          CVReturn allocation = CVPixelBufferPoolCreatePixelBufferWithAuxAttributes(\n",
            "                  NULL, pool, highresFrame ? (CFDictionaryRef)@{(id)kCVPixelBufferPoolAllocationThresholdKey:@2} : still ? NULL : (CFDictionaryRef)captureLimits, &pixel);\n",
            "          if (timePrivateUHD) oneios_guest_timing_note(&perfAlloc[stats], allocationStart, torch_now_ns());\n",
            r#"          bool privatePrimary = timePrivateUHD && privateUHD60 && stats==0 && [output[@"OneIOSOutputName"] isEqualToString:@"PrimaryScaler"];
          unsigned privateDeclared=privatePrimary ? oneios_private_primary_minimum(pool) : 0;
          uint64_t privateRetrySequence=0;
          if (privatePrimary && !allocation && pixel)
            oneios_private_primary_observe(&privatePrimaryPool,(uintptr_t)pool,frameOutputRevision,
                privateDeclared,oneios_private_primary_sample_bytes(pixel));
          // A typed live Record edge and the actual native minimum authorize a
          // single retry, never a global/auxiliary pool bump.
          if (privatePrimary && privateRecording && allocation==kCVReturnWouldExceedAllocationThreshold && !pixel) {
            pthread_mutex_lock(&state->lock);
            bool recording=oneios_private_primary_recording_locked(state,session,frameOutputRevision,privateRecordingSequence);
            unsigned limit=oneios_private_primary_retry(&privatePrimaryPool,recording,true,
                (uintptr_t)pool,frameOutputRevision,privateDeclared);
            pthread_mutex_unlock(&state->lock);
            if (!limit) {
              if (++privatePrimaryDenied==1)
                os_log(OS_LOG_DEFAULT,"oneios-private-primary-pool: denied declared=%{public}u measured_bytes=%{public}zu valid=%{public}d",
                    privateDeclared,privatePrimaryPool.bytes,privatePrimaryPool.valid);
            } else {
              ++privatePrimaryAttempts;
              if (privatePrimaryAttempts==1)
                os_log(OS_LOG_DEFAULT,"oneios-private-primary-pool: retry declared=%{public}u measured_bytes=%{public}zu limit=%{public}u extra_budget=%{public}u",
                    privateDeclared,privatePrimaryPool.bytes,limit,OneIOSPrivatePrimaryBudget);
              NSDictionary *retryAttributes=@{(id)kCVPixelBufferPoolAllocationThresholdKey:@(limit)};
              uint64_t retryStarted=torch_now_ns();
              allocation=CVPixelBufferPoolCreatePixelBufferWithAuxAttributes(NULL,pool,(CFDictionaryRef)retryAttributes,&pixel);
              if (timePrivateUHD) oneios_guest_timing_note(&perfAlloc[stats],retryStarted,torch_now_ns());
              if (!allocation && pixel) {
                size_t bytes=oneios_private_primary_sample_bytes(pixel);
                unsigned declared=oneios_private_primary_minimum(pool);
                pthread_mutex_lock(&state->lock);
                bool recording=oneios_private_primary_recording_locked(state,session,frameOutputRevision,privateRecordingSequence);
                bool accepted=oneios_private_primary_accept(&privatePrimaryPool,recording,(uintptr_t)pool,
                    frameOutputRevision,declared,bytes);
                pthread_mutex_unlock(&state->lock);
                if (!accepted) {
                  oneios_private_primary_observe(&privatePrimaryPool,(uintptr_t)pool,frameOutputRevision,declared,bytes);
                  CVPixelBufferRelease(pixel);pixel=NULL;
                  allocation=kCVReturnWouldExceedAllocationThreshold;
                  ++privatePrimaryStale;
                } else {
                  privateRetrySequence=privateRecordingSequence;
                  ++privatePrimaryRecovered;
                }
              }
            }
          }
          // Observe the actual allocated surface, including its aligned stride and plane size.
          // A revision change discards this pool observation. No extension for auxiliary or still outputs.
          bool pressureCandidate = startupPoolCandidate && tag == 0 && stats == 0 && realtimeBound == 1 &&
                                   frameWidth == 1920 && frameHeight == 1080;
          if (pressureCandidate && !allocation && pixel) {
            size_t actual = oneios_record_pool_sample_bytes(pixel);
            if (measuredPool != pool || measuredRevision != frameOutputRevision) {
              measuredPool = pool; measuredRevision = frameOutputRevision; measuredBacking = actual;
            } else if (!actual || actual != measuredBacking) {
              // No new allowance for this pool revision if its backing is not stable.
              measuredBacking = 0;
              pthread_mutex_lock(&state->lock);
              if (state->session == session && state->outputRevision == frameOutputRevision)
                oneios_pool_startup_cancel(&state->recordPoolStartup);
              pthread_mutex_unlock(&state->lock);
            }
          }
          uint64_t retryEpoch = 0;
          if (pressureCandidate && allocation == kCVReturnWouldExceedAllocationThreshold && !pixel &&
              measuredPool == pool && measuredRevision == frameOutputRevision && measuredBacking) {
            pthread_mutex_lock(&state->lock);
            unsigned retryLimit = oneios_pool_startup_retry(&state->recordPoolStartup,
                oneios_record_pool_eligible_locked(state) && state->session == session &&
                state->outputRevision == frameOutputRevision, true, session, frameOutputRevision,
                oneios_record_pool_now(), (uintptr_t)pool, measuredBacking);
            if (retryLimit) retryEpoch = state->recordPoolStartup.epoch;
            pthread_mutex_unlock(&state->lock);
            if (retryLimit) {
              if (++startupRetries == 1)
                os_log(OS_LOG_DEFAULT, "oneios-record-pool: first threshold retry limit=%{public}u aligned_bytes=%{public}zu",
                       retryLimit, oneios_pool_startup_reserve(measuredBacking));
              NSDictionary *retryAttributes = @{(id)kCVPixelBufferPoolAllocationThresholdKey : @(retryLimit)};
              allocation = CVPixelBufferPoolCreatePixelBufferWithAuxAttributes(
                  NULL, pool, (CFDictionaryRef)retryAttributes, &pixel);
              if (!allocation && pixel) {
                size_t actual = oneios_record_pool_sample_bytes(pixel);
                bool backingMatch = actual && actual == measuredBacking;
                pthread_mutex_lock(&state->lock);
                // An allocation may race Stop or a fresh recording. Recheck the
                // edge token as well as stream/output generations before accepting.
                bool sameGraph = state->session == session && state->outputRevision == frameOutputRevision;
                bool recovered = backingMatch && oneios_pool_startup_accept(&state->recordPoolStartup, retryEpoch,
                    sameGraph && oneios_record_pool_eligible_locked(state), session, frameOutputRevision,
                    oneios_record_pool_now(), (uintptr_t)pool, actual);
                if (!backingMatch) {
                  measuredBacking = 0;
                  if (sameGraph && state->recordPoolStartup.epoch == retryEpoch)
                    oneios_pool_startup_cancel(&state->recordPoolStartup);
                }
                pthread_mutex_unlock(&state->lock);
                if (!recovered) {
                  CVPixelBufferRelease(pixel); pixel = NULL;
                  allocation = kCVReturnWouldExceedAllocationThreshold;
                  if (!backingMatch) ++startupRejectedBacking;
                  else ++startupRejectedEpoch;
                } else ++startupRecovered; // Allocation only, not eventual MovieFileSink admission.
              }
            }
          }
"#,
            "          if (allocation || !pixel) {\n",
            "            if (pixel) CVPixelBufferRelease(pixel);\n",
            "            ++frameStats[stats].pool;\n",
            "            if (allocation == kCVReturnWouldExceedAllocationThreshold) {\n",
            "              if (++frameStats[stats].threshold == 1) {\n",
            "                uint64_t now = torch_now_ns();\n",
            "                if (pumpStarted && now >= pumpStarted) frameStats[stats].firstPressureMs = (now - pumpStarted) / 1000000u;\n",
            "              }\n",
            "            }\n",
            "            if (exclusiveStill) { active=false; break; } // close; no proven host teardown/12MP permit\n",
            "            continue; // A busy pool must not starve other consumers.\n",
            "          }\n",
            "          if (fallback12 && still && (CVPixelBufferGetWidth(pixel)!=4000 || CVPixelBufferGetHeight(pixel)!=3000)) { ++frameStats[stats].conversion; CVPixelBufferRelease(pixel); active=false; break; }\n",
            "          uint64_t copyStarted = timePrivateUHD ? torch_now_ns() : 0;\n",
            "          bool scopedSecondary = timePrivateUHD && [output[@\"OneIOSOutputName\"] isEqualToString:@\"SecondaryScaler\"];\n",
            "          bool areaFilled = false, halfFilled = false;\n",
            "          if (mosaic) {\n",
            "            uint8_t rendered = 0;\n",
            "            if (hasDNG) rendered = oneios_system_render(mosaic, sensorMetadata, pixel);\n",
            "            if (!rendered && CVPixelBufferGetPlaneCount(pixel) == 2 && CVPixelBufferLockBaseAddress(pixel, 0) == 0) {\n",
            "              rendered = oneios_raw_render(sensorMetadata, (const uint8_t *)mosaic.bytes + 4096, sensorSize[0], sensorSize[1], pixel);\n",
            "              CVPixelBufferUnlockBaseAddress(pixel, 0);\n",
            "            }\n",
            "            pthread_mutex_lock(&state->lock);\n",
            "            if (state->session == session && state->control) oneios_send_u8_ctrl(fd, 0x24u, rendered);\n",
            "            pthread_mutex_unlock(&state->lock);\n",
            "            if (!rendered) { ++frameStats[stats].conversion; CVPixelBufferRelease(pixel); continue; }\n",
            "          } else if (highresFrame ? !oneios_highres_fill(pixel,payload,frameWidth,frameHeight) : (!oneios_processed_nv12_output(pixel) ||\n",
            "                     !((areaFilled=oneios_guest_fill_private_scaled_preview(pixel, payload, frameWidth, frameHeight, scopedSecondary, privateAck, &halfFilled)) ||\n",
            "                       oneios_guest_fill_private_packed(pixel, payload, frameWidth, frameHeight, timePrivateUHD) ||\n",
            "                       (fill_nv12(pixel, payload, frameWidth, frameHeight) && (!privateAck || oneios_private_fallback_range(pixel)))))) {\n",
            "            ++frameStats[stats].conversion;\n",
            "            CVPixelBufferRelease(pixel);\n",
            "            if (exclusiveStill) { active=false; break; }\n",
            "            continue;\n",
            "          }\n",
            "          CVBufferSetAttachment(pixel, kCVImageBufferYCbCrMatrixKey,\n",
            "                                kCVImageBufferYCbCrMatrix_ITU_R_601_4,\n",
            "                                kCVAttachmentMode_ShouldPropagate);\n",
            "          CVBufferSetAttachment(pixel, kCVImageBufferColorPrimariesKey,\n",
            "                                kCVImageBufferColorPrimaries_ITU_R_709_2,\n",
            "                                kCVAttachmentMode_ShouldPropagate);\n",
            "          CVBufferSetAttachment(pixel, kCVImageBufferTransferFunctionKey,\n",
            "                                kCVImageBufferTransferFunction_ITU_R_709_2,\n",
            "                                kCVAttachmentMode_ShouldPropagate);\n",
            r#"          if (scopedSecondary) {
            if (halfFilled) ++halfFrames; else if (areaFilled) ++areaFrames; else ++areaFallback;
            // Log only successful actual negotiated pool/revision, never image data.
            if (((uintptr_t)pool!=lastSecondaryPool || frameOutputRevision!=lastSecondaryRevision) && secondaryShapeLogs<32u) {
              lastSecondaryPool=(uintptr_t)pool;lastSecondaryRevision=frameOutputRevision;++secondaryShapeLogs;
              os_log(OS_LOG_DEFAULT,"oneios-private-secondary: revision=%{public}llu actual=%{public}zux%{public}zu format=0x%{public}x path=%{public}s",
                     (unsigned long long)frameOutputRevision,CVPixelBufferGetWidth(pixel),
                     CVPixelBufferGetHeight(pixel),(unsigned)CVPixelBufferGetPixelFormatType(pixel),
                     halfFilled?"half-q7":areaFilled?"area-q7":"original");
            }
          }
"#,
            "          if (timePrivateUHD) oneios_guest_timing_note(&perfCopy[stats], copyStarted, torch_now_ns());\n",
            "          // If the logical result is unknown, retain ONLY the graph's transport port;\n",
            "          // lensByRole[0] has no physical EXIF calibration. Never substitute requested role.\n",
            "          NSString *metaPort = $PORT;\n",
            "          if (frameRole == ONEIOS_ROLE_TELE3 || frameRole == ONEIOS_ROLE_TELE5)\n",
            "            metaPort = @\"PortTypeBackTelephoto\";\n",
            "          else if (frameRole == ONEIOS_ROLE_ULTRAWIDE)\n",
            "            metaPort = @\"PortTypeBackSuperWide\";\n",
            "          else if (frameRole == ONEIOS_ROLE_WIDE)\n",
            "            metaPort = @\"PortTypeBack\";\n",
            "          if (cropZoom[tag] != frameZoom) {\n",
            "            // Crop metadata uses the selected Fig sensor identity, not the canonical 24MP row.\n",
            "            double sw = wide50 ? 8064 : state->width, sh = wide50 ? 6048 : state->height;\n",
            "            double factor = fmin(sw / frameWidth, sh / frameHeight) / frameZoom;\n",
            "            double cw = factor * frameWidth, ch = factor * frameHeight;\n",
            "            [crop[tag] release];\n",
            "            crop[tag] = [@{@\"X\": @((sw-cw)/2), @\"Y\": @((sh-ch)/2), @\"Width\": @(cw), @\"Height\": @(ch)} retain];\n",
            "            cropZoom[tag] = frameZoom;\n",
            "          }\n",
            "          NSMutableDictionary *metadata = [NSMutableDictionary dictionaryWithDictionary:@{\n",
            "                                  @\"PortType\" : metaPort,\n",
            "                                  @\"TotalSensorCropRect\" : crop[tag],\n",
            "                                  @\"AFStatus\" : (feedback & 0x200) ? @2 : @4,\n",
            "                                  @\"AEStable\" : @(!(feedback & 0x400)),\n",
            "                                  @\"ExposureBias\" : @(frameExposureBias)\n",
            "                                }];\n",
            "          if (frameFocusPosition >= 0) metadata[@\"FocusPosition\"] = @(frameFocusPosition);\n",
            "          NSDictionary *lens = state->lensByRole[@(frameRole)];\n",
            "          if (lens[@\"LensFNumber\"]) metadata[@\"Fnumber\"] = lens[@\"LensFNumber\"];\n",
            "          if (lens[@\"FocalLength\"]) metadata[@\"FocalLength\"] = lens[@\"FocalLength\"];\n",
            "          // BW applies the stream's relative zoom to the still; publish a neutral\n",
            "          // provider ratio so EXIF does not multiply the same zoom a second time.\n",
            "          metadata[@\"DigitalZoomRatio\"] = @1.0;\n",
            "          if (lens[@\"FocalLengthIn35mmFilm\"]) {\n",
            "            metadata[@\"FocalLengthIn35mmFilm\"] = lens[@\"FocalLengthIn35mmFilm\"];\n",
            "            metadata[@\"FocalLenIn35mmFilm\"] = lens[@\"FocalLengthIn35mmFilm\"];\n",
            "            metadata[@\"FocalLengthIn35mmFormat\"] = lens[@\"FocalLengthIn35mmFilm\"];\n",
            "            metadata[@\"NominalFocalLengthIn35mmFilm\"] = lens[@\"FocalLengthIn35mmFilm\"];\n",
            "          }\n",
            "          if (lens[@\"FocalLength\"] && lens[@\"LensFNumber\"])\n",
            "            metadata[@\"LensSpecification\"] = @[lens[@\"FocalLength\"], lens[@\"FocalLength\"],\n",
            "                                                 lens[@\"LensFNumber\"], lens[@\"LensFNumber\"]];\n",
            "          if (!state->front) {\n",
            "            metadata[@\"SynchronizedStreamsIsPrimaryStream\"] = @YES;\n",
            "            metadata[@\"SynchronizedStreamsCaptureID\"] = @(++captureID);\n",
            "            metadata[@\"SecondaryStreamFrameProcessingEnabled\"] = @NO;\n",
            "            metadata[@\"SynchronizedStreamsCameraControlsStatisticsPrimaryPortType\"] = metaPort;\n",
            "            metadata[@\"SynchronizedStreamsAWBStatisticsPrimaryPortType\"] = metaPort;\n",
            "          }\n",
            "          CVBufferSetAttachment(pixel, CFSTR(\"MetadataDictionary\"), (CFTypeRef)metadata,\n",
            "                                kCVAttachmentMode_ShouldPropagate);\n",
            "          // Stop or reconfiguration can race conversion or an outstanding still callback.\n",
            "          pthread_mutex_lock(&state->lock);\n",
            "          bool current = oneios_can_emit_revision(state->session, session, state->control, state->outputRevision, frameOutputRevision);\n",
            "          if (current && retryEpoch) current = oneios_pool_startup_accept(&state->recordPoolStartup, retryEpoch,\n",
            "              oneios_record_pool_eligible_locked(state), session, frameOutputRevision,\n",
            "              oneios_record_pool_now(), (uintptr_t)pool, measuredBacking);\n",
            "          bool privateRetryCurrent = !privateRetrySequence || (current && oneios_private_primary_recording_locked(state,session,frameOutputRevision,privateRetrySequence));\n",
            "          if (current && privateRetryCurrent && !tag && !splitLease) oneios_commit_logical_zoom_locked(state, frameApplied);\n",
            "          pthread_mutex_unlock(&state->lock);\n",
            "          if (!current) { if (retryEpoch) ++startupRejectedEpoch; if (privateRetrySequence) ++privatePrimaryStale; ++frameStats[stats].stale; CVPixelBufferRelease(pixel); if (exclusiveStill) active=false; break; }\n",
            "          if (!privateRetryCurrent) { ++privatePrimaryStale; ++frameStats[stats].stale; CVPixelBufferRelease(pixel); continue; }\n",
            r#"          if (splitLease) {
            // Capacity is fixed by the two realtime entries in the retained snapshot.
            // The tag filter excluded StillImage before allocation.
            // Transfer this independent pixel until release and serial emit below.
            // The retained immutable outputs snapshot owns each handler block.
            if (pendingCount >= OneIOSGuestPrivatePairMax) {
              // A corrupt output classification must not exceed the bounded array.
              ++frameStats[stats].stale; CVPixelBufferRelease(pixel); continue;
            }
            pending[pendingCount].pixel = pixel;
            pending[pendingCount].emit = emit;
            pending[pendingCount].stats = stats;
            pending[pendingCount].first = output == outputs.firstObject;
            pending[pendingCount].privateRetrySequence = privateRetrySequence;
            ++pendingCount;
            continue;
          }
"#,
            "          ++frameStats[stats].admitted;\n",
            "          if (highresFrame && highresLogs++<16u) os_log(OS_LOG_DEFAULT, \"oneios-camera-photo-hires: admitted role=%{public}u ratio=%{public}d pixel=%{public}zux%{public}zu pts=%{public}lld/%{public}d revision=%{public}llu\", frameRole,frameApplied,CVPixelBufferGetWidth(pixel),CVPixelBufferGetHeight(pixel),(long long)pts.value,pts.timescale,(unsigned long long)frameOutputRevision);\n",
            "          if (still && stillQueue) {\n",
            "            CFRetain(stream);\n",
            "            CVPixelBufferRetain(pixel);\n",
            "            FrameHandler copiedEmit = Block_copy(emit);\n",
            "            dispatch_async(stillQueue, ^{\n",
            "              pthread_mutex_lock(&state->lock);\n",
            "              bool live = oneios_can_emit_revision(state->session, session, state->control, state->outputRevision, frameOutputRevision);\n",
            "              pthread_mutex_unlock(&state->lock);\n",
            "              // Never hold the state lock through a reentrant Fig callback.\n",
            "              if (live) copiedEmit(pixel, pts);\n",
            "              else {\n",
            "                static unsigned discardedStill;\n",
            "                if (__atomic_fetch_add(&discardedStill, 1u, __ATOMIC_RELAXED) < 16u)\n",
            "                  os_log(OS_LOG_DEFAULT, \"oneios-frame: discarded superseded queued still\");\n",
            "              }\n",
            "              if (exclusiveStill) {\n",
            "                CVPixelBufferRelease(pixel);\n",
            "                pthread_mutex_lock(&state->lock);\n",
            "                oneios_highres_finish_delivery(&state->highresDelivering,state->session,session);\n",
            "                pthread_mutex_unlock(&state->lock);\n",
            "                CFRelease(stream);\n",
            "              } else { CFRelease(stream); CVPixelBufferRelease(pixel); }\n",
            "              Block_release(copiedEmit);\n",
            "            });\n",
            "          } else {\n",
            "            uint64_t emitStarted = timePrivateUHD ? torch_now_ns() : 0;\n",
            "            emit(pixel, pts);\n",
            "            if (timePrivateUHD) oneios_guest_timing_note(&perfEmit[stats], emitStarted, torch_now_ns());\n",
            "          }\n",
            "          if (output == outputs.firstObject)\n",
            "            count++;\n",
            "          CVPixelBufferRelease(pixel);\n",
            "          if (exclusiveStill && !stillQueue) { pthread_mutex_lock(&state->lock); oneios_highres_finish_delivery(&state->highresDelivering,state->session,session); pthread_mutex_unlock(&state->lock); }\n",
            "          // A handler can stop its own stream without waiting for the pump.\n",
            "          if (output != outputs.lastObject) {\n",
            "            pthread_mutex_lock(&state->lock);\n",
            "            active = state->session == session && state->control != 0;\n",
            "            pthread_mutex_unlock(&state->lock);\n",
            "            if (!active) break;\n",
            "          }\n",
            "        }\n",
            "        if (!anyBound) { ++unbound[tag]; if (exclusiveStill) active=false; }\n",
            "      }\n",
            r#"      // Every consumer has either copied its own image or
      // abandoned the frame. Retain no alias to the read-only arena across
      // this acknowledgment; callbacks only receive their own pool buffers.
      bool released = true;
      if (shared) {
        uint64_t releaseStarted = timePrivateUHD ? torch_now_ns() : 0;
        __atomic_thread_fence(__ATOMIC_RELEASE);
        pthread_mutex_lock(&state->lock);
        released = state->session == session && state->control != 0 &&
                        oneios_send_ctrl(fd, OneIOSSharedRelease, descriptor, OneIOSSharedLeaseBytes);
        pthread_mutex_unlock(&state->lock);
        if (timePrivateUHD) oneios_guest_timing_note(&perfRelease, releaseStarted, torch_now_ns());
        if (released) ++sharedReleased;
      }
      if (splitLease) {
        ++splitLeases;
        if (pendingCount == OneIOSGuestPrivatePairMax) ++dualPrepared;
        @autoreleasepool { for (unsigned i = 0; i < pendingCount; ++i) {
          // Only independent pool buffers cross RELEASE. An earlier callback can
          // stop/reconfigure the graph, so revalidate before each serial emit.
          pthread_mutex_lock(&state->lock);
          bool current = released && oneios_can_emit_revision(state->session, session, state->control,
                                                               state->outputRevision, frameOutputRevision);
          if (current && pending[i].privateRetrySequence)
            current=oneios_private_primary_recording_locked(state,session,frameOutputRevision,pending[i].privateRetrySequence);
          if (current) oneios_commit_logical_zoom_locked(state, frameApplied);
          pthread_mutex_unlock(&state->lock);
          CVPixelBufferRef pixel = pending[i].pixel;
          unsigned stats = pending[i].stats;
          if (current) {
            uint64_t emitStarted = torch_now_ns();
            ++frameStats[stats].admitted;
            pending[i].emit(pixel, pendingPTS);
            oneios_guest_timing_note(&perfEmit[stats], emitStarted, torch_now_ns());
            if (pending[i].first) ++count;
          } else {
            if (pending[i].privateRetrySequence) ++privatePrimaryStale;
            ++frameStats[stats].stale;
          }
          CVPixelBufferRelease(pixel);
        } }
        pthread_mutex_lock(&state->lock);
        active = state->session == session && state->control != 0;
        pthread_mutex_unlock(&state->lock);
      }
      if (timePrivateUHD) oneios_guest_timing_note(&perfFrame, readStarted, torch_now_ns());
      if (!released) break; // Connection teardown retires all outstanding leases.
"#,
            "      if ((received[0] + received[1]) % 120 == 0) {\n",
            r#"        if (perfRead.samples) {
          const char *labels[] = {"read_and_state", "alloc0", "alloc1", "copy0", "copy1", "emit0", "emit1", "release", "frame"};
          const struct OneIOSGuestTiming *timings[] = {&perfRead,&perfAlloc[0],&perfAlloc[1],&perfCopy[0],&perfCopy[1],&perfEmit[0],&perfEmit[1],&perfRelease,&perfFrame};
          for (unsigned i=0; i<sizeof(timings)/sizeof(timings[0]); ++i) {
            const struct OneIOSGuestTiming *t=timings[i];
            os_log(OS_LOG_DEFAULT,"oneios-camera-delivery: progress stage=%{public}s frames=%{public}llu avg_us=%{public}llu max_us=%{public}llu dual_prepared=%{public}llu split_leases=%{public}llu area_frames=%{public}llu half_frames=%{public}llu area_fallback=%{public}llu",
                   labels[i],(unsigned long long)t->samples,(unsigned long long)oneios_guest_timing_avg_us(t),
                   (unsigned long long)(t->maxNs/1000),(unsigned long long)dualPrepared,(unsigned long long)splitLeases,
                   (unsigned long long)areaFrames,(unsigned long long)halfFrames,(unsigned long long)areaFallback);
          }
        }
"#,
            "        for (unsigned i = 0; i < 3; ++i) {\n",
            "          if (!frameStats[i].attempted) continue;\n",
            "          os_log(OS_LOG_DEFAULT, \"oneios-frame: progress output=%{public}u attempted=%{public}llu admitted=%{public}llu pool_error=%{public}llu threshold=%{public}llu conversion=%{public}llu stale=%{public}llu first_pressure_ms=%{public}llu\", i, (unsigned long long)frameStats[i].attempted, (unsigned long long)frameStats[i].admitted, (unsigned long long)frameStats[i].pool, (unsigned long long)frameStats[i].threshold, (unsigned long long)frameStats[i].conversion, (unsigned long long)frameStats[i].stale, (unsigned long long)frameStats[i].firstPressureMs);\n",
            "        }\n",
            "        os_log(OS_LOG_DEFAULT, \"oneios-frame: progress received_video=%{public}llu received_still=%{public}llu unbound_video=%{public}llu unbound_still=%{public}llu\", (unsigned long long)received[0], (unsigned long long)received[1], (unsigned long long)unbound[0], (unsigned long long)unbound[1]);\n",
            "      }\n",
            "    }\n",
            r#"        if (perfRead.samples) {
          const char *labels[] = {"read_and_state", "alloc0", "alloc1", "copy0", "copy1", "emit0", "emit1", "release", "frame"};
          const struct OneIOSGuestTiming *timings[] = {&perfRead,&perfAlloc[0],&perfAlloc[1],&perfCopy[0],&perfCopy[1],&perfEmit[0],&perfEmit[1],&perfRelease,&perfFrame};
          for (unsigned i=0; i<sizeof(timings)/sizeof(timings[0]); ++i) {
            const struct OneIOSGuestTiming *t=timings[i];
            os_log(OS_LOG_DEFAULT,"oneios-camera-delivery: final stage=%{public}s frames=%{public}llu avg_us=%{public}llu max_us=%{public}llu dual_prepared=%{public}llu split_leases=%{public}llu area_frames=%{public}llu half_frames=%{public}llu area_fallback=%{public}llu",
                   labels[i],(unsigned long long)t->samples,(unsigned long long)oneios_guest_timing_avg_us(t),
                   (unsigned long long)(t->maxNs/1000),(unsigned long long)dualPrepared,(unsigned long long)splitLeases,
                   (unsigned long long)areaFrames,(unsigned long long)halfFrames,(unsigned long long)areaFallback);
          }
        }
"#,
            "    for (unsigned i = 0; i < 3; ++i) {\n",
            "      if (!frameStats[i].attempted) continue;\n",
            "      os_log(OS_LOG_DEFAULT, \"oneios-frame: final output=%{public}u attempted=%{public}llu admitted=%{public}llu pool_error=%{public}llu threshold=%{public}llu conversion=%{public}llu stale=%{public}llu first_pressure_ms=%{public}llu\", i, (unsigned long long)frameStats[i].attempted, (unsigned long long)frameStats[i].admitted, (unsigned long long)frameStats[i].pool, (unsigned long long)frameStats[i].threshold, (unsigned long long)frameStats[i].conversion, (unsigned long long)frameStats[i].stale, (unsigned long long)frameStats[i].firstPressureMs);\n",
            "    }\n",
            "    os_log(OS_LOG_DEFAULT, \"oneios-frame: final received_video=%{public}llu received_still=%{public}llu unbound_video=%{public}llu unbound_still=%{public}llu\", (unsigned long long)received[0], (unsigned long long)received[1], (unsigned long long)unbound[0], (unsigned long long)unbound[1]);\n",
            "    if (startupRetries) os_log(OS_LOG_DEFAULT, \"oneios-record-pool: final retries=%{public}llu recovered_allocations=%{public}llu rejected_backing=%{public}llu rejected_epoch=%{public}llu\", (unsigned long long)startupRetries, (unsigned long long)startupRecovered, (unsigned long long)startupRejectedBacking, (unsigned long long)startupRejectedEpoch);\n",
            "    if (privatePrimaryAttempts || privatePrimaryDenied) os_log(OS_LOG_DEFAULT, \"oneios-private-primary-pool: final retries=%{public}llu recovered_allocations=%{public}llu denied=%{public}llu rejected_stale=%{public}llu\", (unsigned long long)privatePrimaryAttempts, (unsigned long long)privatePrimaryRecovered, (unsigned long long)privatePrimaryDenied, (unsigned long long)privatePrimaryStale);\n",
            "    if (appliedWire == OneIOSZoomWireApplied) os_log(OS_LOG_DEFAULT, \"oneios-zoom: final preview_known=%{public}llu preview_unknown=%{public}llu still_known=%{public}llu still_unknown=%{public}llu\", (unsigned long long)appliedKnown[0], (unsigned long long)appliedUnknown[0], (unsigned long long)appliedKnown[1], (unsigned long long)appliedUnknown[1]);\n",
            "    if (sharedRequested) os_log(OS_LOG_DEFAULT, \"oneios-camera-shared: final start_role=%{public}u wire=%{public}ux%{public}u v1_preview=%{public}llu v2_preview=%{public}llu released=%{public}llu\", startRole, (unsigned)sizes[0].width, (unsigned)sizes[0].height, (unsigned long long)legacyPreviewReceived, (unsigned long long)sharedReceived, (unsigned long long)sharedReleased);\n",
            "    if (sharedRequired) os_log(OS_LOG_DEFAULT, \"oneios-camera-shared: strict v2_still=%{public}llu inline_nv12_still=%{public}llu raw_sensor_still=%{public}llu\", sharedStillReceived, inlineStillReceived, rawStillReceived);\n",
            "    if (arena.epoch || sharedRequired) shutdown(fd, SHUT_RDWR); // revoke unreleased leases or strict negotiation on every exit\n",
            "    oneios_shared_unmap(&arena);\n",
            "    oneios_shared_unmap(&highresArena);\n",
            "    [crop[0] release]; [crop[1] release];"
        ).replace("$PORT", meta_port),
        "pump monotonic PTS, still queue, and MetadataDictionary",
    )?;
    if bgra {
        let crop = source.contains("uint16_t *cropW, uint16_t *cropH");
        let fill = r#"          } else {
            OSType format = CVPixelBufferGetPixelFormatType(pixel);
            bool nv12 = oneios_processed_nv12_output(pixel);
            uint16_t cropW = frameWidth, cropH = frameHeight;
            bool filled = highresFrame ? oneios_highres_fill(pixel,payload,frameWidth,frameHeight) : nv12 ? ((areaFilled=oneios_guest_fill_private_scaled_preview(pixel, payload, frameWidth, frameHeight, scopedSecondary, privateAck, &halfFilled)) ||
                                  oneios_guest_fill_private_packed(pixel, payload, frameWidth, frameHeight, timePrivateUHD) ||
                                  (fill_nv12(pixel, payload, frameWidth, frameHeight$CROP) && (!privateAck || oneios_private_fallback_range(pixel))))
                               : !still && format == kCVPixelFormatType_32BGRA &&
                                 fill_bgra(pixel, payload, frameWidth, frameHeight, &scratch$CROP);
            if (!filled) { ++frameStats[stats].conversion; CVPixelBufferRelease(pixel); if (exclusiveStill) { active=false; break; } continue; }
          }
          if (CVPixelBufferGetPixelFormatType(pixel) != kCVPixelFormatType_32BGRA)
  "#
        .replace("$CROP", if crop { ", &cropW, &cropH" } else { "" });
        out = replace_once(
            &out,
            section(
                &out,
                "          } else if (highresFrame ? !oneios_highres_fill(pixel,payload,frameWidth,frameHeight) : (!oneios_processed_nv12_output(pixel) ||\n",
                "          CVBufferSetAttachment(pixel, kCVImageBufferYCbCrMatrixKey,",
            )?,
            &fill,
            "camera video pool formats",
        )?;
    }
    out = replace_once(
        &out,
        concat!(
            "  if (fd < 0) {\n",
            "    perror(\"camera-provider open\");\n",
            "    return -12780;\n",
            "  }\n",
            "  int control = fcntl(fd, F_DUPFD_CLOEXEC, 0);\n",
            "  if (control < 0) {\n",
            "    close(fd);\n",
            "    return -12780;\n",
            "  }"
        ),
        concat!(
            "  if (fd < 0) {\n",
            "    perror(\"camera-provider open\");\n",
            "    pthread_mutex_lock(&state->lock);\n",
            "    if (state->opening && state->openingSession == expectedSession) state->opening = false;\n",
            "    pthread_mutex_unlock(&state->lock);\n",
            "    return -12780;\n",
            "  }\n",
            "  int nosig = 1;\n",
            "  (void)setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &nosig, sizeof(nosig));\n",
            "  int control = fcntl(fd, F_DUPFD_CLOEXEC, 0);\n",
            "  if (control < 0) {\n",
            "    close(fd);\n",
            "    pthread_mutex_lock(&state->lock);\n",
            "    if (state->opening && state->openingSession == expectedSession) state->opening = false;\n",
            "    pthread_mutex_unlock(&state->lock);\n",
            "    return -12780;\n",
            "  }\n",
            "  (void)setsockopt(control, SOL_SOCKET, SO_NOSIGPIPE, &nosig, sizeof(nosig));"
        ),
        "start_stream open and role select",
    )?;
    out = replace_once(
        &out,
        publish_controls,
        &concat!(
            "  // Commit the latest requested mode after open() and both session checks.\n",
            "  int wire[3] = {0};\n",
            "  if (state->opening && state->openingSession == expectedSession) state->opening = false;\n",
            "  // open() released the lock: revalidate the latest role and tuple before any socket Start.\n",
            "  if (state->standbyPort || (!oneios_can_open_movie_tuple(&state->zoomInventory, state->role, state->zoomVideoMode, state->standbyVideoModes) &&\n",
            "      !oneios_can_try_group_for_missing_physical(state, state->zoomGroupMask, state->role, state->zoomVideoMode))) {\n",
            "    os_log(OS_LOG_DEFAULT, \"oneios-mode: physical-start-invalidated role=%{public}u tuple=%{public}x standby=%{public}x\", state->role, state->zoomVideoMode, state->standbyVideoModes);\n",
            "    state->formatRestartPending = false; state->hasStillOutput = false;\n",
            "    pthread_mutex_unlock(&state->lock);\n",
            "    shutdown(fd, SHUT_RDWR); close(control); close(fd);\n",
            "    return -12784;\n",
            "  }\n",
            "  // A legacy graph sharing one sensor entry for Photo/Video cannot label a fixed Video tuple.\n",
            "  bool strict = oneios_use_profiled_start(state->zoomInventory.hasModeTable, state->separateVideoTransport, state->videoFormatNames.count != 0);\n",
            "  oneios_requested_modes_locked(state, wire, strict);\n",
            "  uint8_t opts[40];\n",

            "  // Only offer logical zoom when this whole group and the guest single-crop\n",
            "  // hooks exist. An old host skips the option and receives legacy controls only.\n",
            "  state->logicalRoles = 0; state->logicalMilli = state->logicalAppliedMilli = 0; state->sharedArenaReady=false; state->shuttersPending=0;\n",
            "  state->logicalZoomWire = OneIOSZoomWireUnknown; state->appliedZoomRequested = state->logicalSetterOwns = false;\n",
            "  uint16_t wireMode = oneios_video_tuple(wire[0], wire[1], wire[2]);\n",
            "  bool offerGroup = strict && wireMode == state->zoomVideoMode &&\n",
            "      oneios_group_movie_candidate(state, state->zoomGroupMask, state->role, wireMode);\n",
            "  float initialDisplay = state->requestedDisplay > 0 ? state->requestedDisplay : oneios_display_base(&state->zoomInventory, state->role);\n",
            "  state->offeredLogicalMilli = oneios_logical_milli(initialDisplay);\n",
            "  bool requirePrivate = oneios_private_group_mode(state, state->zoomGroupMask, state->zoomVideoMode);\n",
            r#"  state->photoHiresSelected = 0; state->highresDelivering=false; state->photo24FallbackActive=false;
  if (state->separateVideoTransport && !state->zoomVideoMode && !wire[2]) {
    id configs = state->properties[@"VideoOutputConfigurations"];
    id still = [configs isKindOfClass:[NSDictionary class]] ? configs[@"StillImage"] : nil;
    uint32_t w=0,h=0;
    bool known=oneios_photo_still_geometry(still,&w,&h);
    uint32_t requestedW=0,requestedH=0;
    bool claimedHighres=[still isKindOfClass:[NSDictionary class]] &&
        oneios_positive_u32(still[@"Width"],&requestedW) && oneios_positive_u32(still[@"Height"],&requestedH) &&
        (uint64_t)requestedW*requestedH>4096u*3072u;
    bool photo24=oneios_photo24_selected_locked(state);
    bool photo48=oneios_photo48_selected_locked(state);
    bool mandatory24=oneios_photo24_mandatory_locked(state);
    bool hasPool=[still isKindOfClass:[NSDictionary class]] && still[@"BufferPool"] && still[@"BufferPool"]!=[NSNull null];
    bool hasEvidence=still && (![still isKindOfClass:[NSDictionary class]] ||
        still[@"Width"] || still[@"Height"] || still[@"BufferPool"]);
    bool provision24=oneios_photo24_default_provision(mandatory24,photo24,state->hasStillOutput,hasEvidence);
    if (!mandatory24) state->photo24Fallback=(struct OneIOSPhoto24Fallback){0};
    if (photo48 || provision24 || ((mandatory24 || !photo24 || state->hasStillOutput || hasPool) &&
        (claimedHighres || (uint64_t)w*h>4096u*3072u))) {
      // New highres attempt supersedes any old permit; no downgrade after 50MP.
      state->photo24Fallback=(struct OneIOSPhoto24Fallback){0};
      uint8_t code=provision24 ? 1 : oneios_highres_native_code(w,h);
      bool group=oneios_group_photo_candidate(state);
      bool badPool=hasPool && (CFGetTypeID((CFTypeRef)still[@"BufferPool"])!=CVPixelBufferPoolGetTypeID() ||
          !oneios_still_pool_allows_nv12((CVPixelBufferPoolRef)still[@"BufferPool"]));
      if (badPool || (!provision24 && (!known || !oneios_photo_native_geometry(state->photoHiresMask,w,h))) || !code ||
          !group || !state->offeredLogicalMilli || !strict || (code==1 && !photo24) ||
          (photo48 != (code==2)) || // an explicit48 mode is never a 24/12 source
          (code==2 && (!oneios_photo_bound_nv12(still,&w,&h) ||
                      state->role!=ONEIOS_ROLE_WIDE || state->offeredLogicalMilli!=1000))) {
        static unsigned highresRefused;
        if (__atomic_fetch_add(&highresRefused,1u,__ATOMIC_RELAXED)<16u)
          os_log(OS_LOG_DEFAULT,"oneios-camera-photo-hires: refused format=%{public}d role=%{public}u requested=%{public}ux%{public}u resolved=%{public}ux%{public}u known=%{public}d group=%{public}d mask=%{public}u",
                 state->formatIndex,state->role,requestedW,requestedH,w,h,known,group,state->photoHiresMask);
        if (!restart && oneios_photo24_binding_failed_locked(state)) oneios_photo24_failure_locked(state,"Fig Photo24 geometry");
        state->formatRestartPending=false; state->hasStillOutput=false;
        pthread_mutex_unlock(&state->lock); shutdown(fd,SHUT_RDWR); close(control); close(fd); return -12784;
      }
      state->photoHiresSelected=code;
      state->photo24AttemptRevision=state->outputRevision;
      wire[0]=1440;wire[1]=1080;
      os_log(OS_LOG_DEFAULT,"oneios-camera-photo-hires: start role=%{public}u code=%{public}u still=%{public}ux%{public}u pool=%{public}d format=%{public}d default24=%{public}d provision=%{public}d",
             state->role,code,w,h,hasPool,state->formatIndex,state->photoDefaultHires,provision24);
    } else if (mandatory24) {
      // The sole sensor row may bind 12MP only after a real 24MP failure,
      // a fresh graph generation/revision and actual exact native NV12 pool.
      bool exact12=photo24 && oneios_group_photo_candidate(state) && state->hasStillOutput &&
          oneios_photo24_exact_native12_locked(state,still);
      if (!oneios_photo24_take_fallback(&state->photo24Fallback,oneios_record_pool_now(),state->session,
              state->outputRevision,state->groupWideBase,state->physicalRole,exact12)) {
        state->formatRestartPending=false; state->hasStillOutput=false;
        pthread_mutex_unlock(&state->lock); shutdown(fd,SHUT_RDWR); close(control); close(fd); return -12784;
      }
      state->photo24FallbackActive=true;
      wire[0]=1440;wire[1]=1080;
      os_log(OS_LOG_DEFAULT,"oneios-camera-photo24: admitted native 12MP fallback after confirmed failure");
    } else if (photo24 && state->hasStillOutput && !oneios_photo24_exact_native12_locked(state,still)) {
      // An actual standalone still may keep native12; do not fabricate a
      // qualified physical highres path or turn an arbitrary pool into 12MP.
      state->formatRestartPending=false; state->hasStillOutput=false;
      pthread_mutex_unlock(&state->lock); shutdown(fd,SHUT_RDWR); close(control); close(fd); return -12784;
    }
  } else state->photo24Fallback=(struct OneIOSPhoto24Fallback){0};
"#,
            "  size_t n = 0;\n",
            "  state->logicalRequested = state->privateLogicalRequested = state->sharedOfferRequested = state->photoStillRequested = false;\n",
            "  if (requirePrivate) {\n",
            "    n = oneios_private_startup_options(opts, sizeof(opts), offerGroup, state->role, wire, state->offeredLogicalMilli);\n",
            "    if (!n) {\n",
            "      state->formatRestartPending=false; state->hasStillOutput=false;\n",
            "      pthread_mutex_unlock(&state->lock); shutdown(fd, SHUT_RDWR); close(control); close(fd); return -12784;\n",
            "    }\n",
            "    state->logicalRequested = state->privateLogicalRequested = state->sharedOfferRequested = true;\n",
            // Only providers with the actual shutter-credit hook may request a shared still.
            r#"  } else if (ONEIOS_PHOTO_CREDIT_PROVIDER && strict && state->separateVideoTransport && !state->zoomVideoMode && !wire[2]) {
    n = oneios_photo_startup_options_with_raw(opts, sizeof(opts), state->role, wire, oneios_group_photo_candidate(state),
                                     state->offeredLogicalMilli, &state->logicalRequested, !state->photoHiresSelected && !state->photo24FallbackActive);
    state->photoStillRequested = state->sharedOfferRequested = n != 0;
"#,
            "  } else {\n",
            "    n = oneios_initial_options(opts, strict, state->role, wire);\n",
            "    size_t beforeGroup = n;\n",
            "    n = oneios_logical_offer_zoom(opts,n,sizeof(opts),offerGroup,state->offeredLogicalMilli);\n",
            "    state->logicalRequested = n != beforeGroup;\n",
            "    size_t legacySize = n;\n",
            "    if (state->zoomInventory.hasModeTable || state->separateVideoTransport) {\n",
            "      n = oneios_request_shared(opts, n, sizeof(opts), strict);\n",
            "    }\n",
            "    state->sharedOfferRequested = n != legacySize;\n",
            "  }\n",
            "  size_t beforeApplied = n;\n",
            "  n = oneios_offer_applied_zoom(opts, n, sizeof(opts), state->logicalRequested);\n",
            "  state->appliedZoomRequested = n != beforeApplied;\n",
            "  // Separate video transport is generated only for the S26 Ultra profile.\n",
            "  if (state->separateVideoTransport) {\n",
            "    n = ONEIOS_PHOTO_CREDIT_PROVIDER ? oneios_require_shared(opts, n, sizeof(opts), strict, state->sharedOfferRequested) : 0;\n",
            "    if (state->photoHiresSelected) n = state->logicalRequested && state->appliedZoomRequested ? oneios_request_highres_photo(opts,n,sizeof(opts),state->photoHiresSelected) : 0;\n",
            "    if (state->photo24FallbackActive && (!state->logicalRequested || !state->appliedZoomRequested)) n=0;\n",
            "    if (!n) { state->photoHiresSelected=0; state->formatRestartPending=false; state->hasStillOutput=false; pthread_mutex_unlock(&state->lock); shutdown(fd, SHUT_RDWR); close(control); close(fd); return -12784; }\n",
            "  }\n",
            "  ssize_t written;\n",
            "  do { written = send(fd, opts, n, MSG_DONTWAIT); } while (written < 0 && errno == EINTR);\n",
            "  if (written < 0 || (size_t)written != n) {\n",
            "    state->photoHiresSelected=0;\n",
            "    state->formatRestartPending = false;\n",
            "    state->hasStillOutput = false;\n",
            "    pthread_mutex_unlock(&state->lock);\n",
            "    shutdown(fd, SHUT_RDWR); close(control); close(fd);\n",
            "    return -12780;\n",
            "  }\n",
            "  state->formatRestartPending = false;\n",
            "  state->wireWidth = wire[0]; state->wireHeight = wire[1]; state->wireFPS = wire[2];\n",
            "  state->wireMovieOnly = strict && wire[2] > 0; state->wireNativeStart = strict;\n",
            "ONEIOS_STRICT_NV12_START_LOG",
            "  if (requirePrivate) os_log(OS_LOG_DEFAULT, \"oneios-camera-private-video-v1 requested role=%{public}u size=%{public}dx%{public}d fps=%{public}d zoom-milli=%{public}u raw=0 feedback=1 shared=1\", state->role,wire[0],wire[1],wire[2],state->offeredLogicalMilli);\n",
            "  // A group can change primary while open() is outside the lock. Commit its latest role here.\n",
            "  state->feedbackRole = 0;\n",
            "  state->previewFeedback = 0;\n",
            "  state->control = control + 1;\n",
            "  state->recordingObserved = (struct OneIOSRecordingState){0};\n",
            "  oneios_pool_startup_cancel(&state->recordPoolStartup);\n",
            "  pthread_mutex_lock(&g_oneios_active_lock);\n",
            "  g_oneios_active_stream = state;\n",
            "  __atomic_store_n(&g_oneios_mux_client_base_q10000, 0, __ATOMIC_RELAXED);\n",
            "  pthread_mutex_unlock(&g_oneios_active_lock);\n",
            "  oneios_replay_controls_locked(state, control);\n",
            "  state->pumping = true;"
        ).replace("ONEIOS_PHOTO_CREDIT_PROVIDER", if source.contains("static uint8_t flash_command_for_value(") { "true" } else { "false" })
        .replace("ONEIOS_STRICT_NV12_START_LOG", if source.contains("static uint8_t flash_command_for_value(") {
            "  if (state->separateVideoTransport) os_log(OS_LOG_DEFAULT, \"oneios-camera-strict-nv12-start-v1 role=%{public}u\", state->role);\n"
        } else { "" }),
        "start_stream replay controls",
    )?;
    out = replace_once(
        &out,
        "  int fd = state->control ? state->control - 1 : -1;\n  state->control = 0;",
        concat!(
            "  int fd = state->control ? state->control - 1 : -1;\n",
            "  state->control = 0;\n",
            "  state->recordingObserved = (struct OneIOSRecordingState){0};\n",
            "  oneios_pool_startup_cancel(&state->recordPoolStartup);\n",
            "  state->opening = false;\n",
            "  state->formatRestartPending = false;\n",
            "  state->outputWrites = 0;\n",
            "  state->movieRateBounds = (struct OneIOSRateBounds){0};\n",
            "  state->standbyPort = false;\n",
            "  state->clientZoom = 0;\n",
            "  state->requestedDisplay = state->requestedOptical = 0;\n",
            "  if (state->role != state->physicalRole) {\n",
            "    state->role = state->physicalRole;\n",
            "    state->zoomFactor = 1.0f;\n",
            "  }\n",
            "  oneios_unpublish_locked(state);"
        ),
        "stop_stream clear active stream",
    )?;
    out = replace_once(
        &out,
        "      staleControl = state->control - 1;",
        "      oneios_unpublish_locked(state);\n      staleControl = state->control - 1;",
        "pump unpublish before releasing the stream",
    )?;
    out = replace_once(
        &out,
        if multiport {
            concat!(
                "  [state->properties release];\n  state->properties = nil;\n",
                "  if (state->port) CFRelease(state->port);\n",
                "  if (state->unique) CFRelease(state->unique);\n",
                "  state->port = state->unique = NULL;"
            )
        } else {
            "  [state->properties release];\n  state->properties = nil;"
        },
        concat!(
            "  [state->properties release];\n",
            "  state->properties = nil;\n",
            "  [state->supportedFormats release];\n",
            "  state->supportedFormats = nil;\n",
            "  [state->videoFormatNames release];\n",
            "  state->videoFormatNames = nil;\n",
            "  [state->portType release];\n",
            "  [state->lensByRole release];\n",
            "  state->lensByRole = nil;\n",
            "  state->portType = nil;\n",
            "  [state->uniqueID release];\n",
            "  state->uniqueID = nil;"
        ),
        "stream_dispose",
    )?;
    out = replace_once(
        &out,
        "static const uintptr_t device_methods[24] = {1};",
        concat!(
            "static int oneios_request_streams(CFTypeRef o, CFArrayRef streams, CFDictionaryRef options) {\n",
            "  (void)o; (void)streams; (void)options;\n",
            "  return 0;\n",
            "}\n",
            "static int oneios_relinquish_streams(CFTypeRef o, CFArrayRef streams, CFDictionaryRef options) {\n",
            "  (void)options;\n",
            "  CFArrayRef owned = o ? *(CFArrayRef *)CMBaseObjectGetDerivedStorage(o) : NULL;\n",
            "  if (owned && streams) {\n",
            "    CFIndex n = CFArrayGetCount(streams);\n",
            "    CFIndex ownedCount = CFArrayGetCount(owned);\n",
            "    for (CFIndex i = 0; i < n; i++) {\n",
            "      CFTypeRef s = CFArrayGetValueAtIndex(streams, i);\n",
            "      if (s && CFArrayContainsValue(owned, CFRangeMake(0, ownedCount), s))\n",
            "        (void)stop_stream(s);\n",
            "    }\n",
            "  }\n",
            "  return 0;\n",
            "}\n",
            "struct DeviceMethods {\n",
            "  uintptr_t version;\n",
            "  void *processing_session_create;\n",
            "  int (*request_streams)(CFTypeRef, CFArrayRef, CFDictionaryRef);\n",
            "  int (*relinquish_streams)(CFTypeRef, CFArrayRef, CFDictionaryRef);\n",
            "  void *reserved[20];\n",
            "};\n",
            "static const struct DeviceMethods device_methods = {\n",
            "    3, NULL, oneios_request_streams, oneios_relinquish_streams, {0}};"
        ),
        "device_methods v3",
    )?;
    out = replace_once(
        &out,
        concat!(
            "static int device_copy(CFTypeRef o, CFStringRef k, CFAllocatorRef a,\n",
            "                       CFTypeRef *out) {\n",
            "  (void)a;\n",
            "  *out = NULL;\n",
            "  if (CFEqual(k, CFSTR(\"SupportedPropertiesDictionary\")))\n",
            "    *out = CFRetain((CFTypeRef) @{\n",
            "      @\"StreamArray\" : [NSDictionary dictionary],\n",
            "      @\"Clock\" : [NSDictionary dictionary]\n",
            "    });\n",
            "  else if (CFEqual(k, CFSTR(\"Clock\")))\n",
            "    *out = CFRetain(CMClockGetHostTimeClock());\n",
            "  else if (CFEqual(k, CFSTR(\"StreamArray\")))\n",
            "    *out = CFRetain(*(CFArrayRef *)CMBaseObjectGetDerivedStorage(o));\n",
            "  return *out ? 0 : -12784;\n",
            "}\n",
            "static void dispose(CFTypeRef dev) {\n",
            "  CFArrayRef arr = *(CFArrayRef *)CMBaseObjectGetDerivedStorage(dev);\n",
            "  if (arr)\n",
            "    CFRelease(arr);\n",
            "}\n",
            "static const struct Base dev_base = {.version = 1,\n",
            "                                     .storage = sizeof(CFArrayRef),\n",
            "                                     .copy = device_copy,\n",
            "                                     .invalidate = stop,\n",
            "                                     .finalize = dispose};\n",
            "static const struct Table dev_table = {NULL, &dev_base, device_methods};"
        ),
        concat!(
            "struct SyncGroupState {\n",
            "  CFArrayRef streams;\n",
            "  CFTypeRef masterStream;\n",
            "  NSMutableDictionary *props;\n",
            "};\n",
            "// 24B156's legacy Master symbols resolve to these PrimaryStream strings.\n",
            "// CMCapture sends lens selection and the three control streams in separate writes.\n",
            "static NSArray *oneios_primary_keys(void) {\n",
            "  return @[@\"PrimaryStream\", @\"AutoFocusControlStream\", @\"AutoExposureControlStream\",\n",
            "           @\"AutoWhiteBalanceControlStream\", @\"SecondaryStreamConfigurationByPortType\"];\n",
            "}\n",
            "static int sync_group_copy(CFTypeRef o, CFStringRef k, CFAllocatorRef a, CFTypeRef *out) {\n",
            "  (void)a;\n",
            "  *out = NULL;\n",
            "  struct SyncGroupState *sg = CMBaseObjectGetDerivedStorage(o);\n",
            "  if (!sg || !k) return -12780;\n",
            "  @synchronized (sg->props) {\n",
            "    id primary = sg->props[@\"PrimaryStream\"] ?: sg->props[@\"SynchronizationPrimaryStream\"] ?: (id)sg->masterStream;\n",
            "    id value = nil;\n",
            "    if (CFEqual(k, CFSTR(\"SupportedPropertiesDictionary\"))) {\n",
            "      NSDictionary *ro = @{@\"PropertyType\": @\"Collection\", @\"ReadWriteStatus\": @\"ReadOnly\"};\n",
            "      NSDictionary *rw = @{@\"PropertyType\": @\"Collection\", @\"ReadWriteStatus\": @\"ReadWrite\"};\n",
            "      value = @{\n",
            "        @\"SupportedStreams\": ro, @\"ActiveStreams\": rw, @\"Extrinsics\": ro,\n",
            "        @\"SynchronizationPrimaryStream\": rw, @\"BaseZoomFactorsByPortType\": ro,\n",
            "        @\"PrimaryStreamConfigurationSupportedKeys\": ro, @\"PrimaryStreamConfiguration\": rw\n",
            "      };\n",
            "    } else if (CFEqual(k, CFSTR(\"SupportedStreams\"))) {\n",
            "      value = (id)sg->streams;\n",
            "    } else if (CFEqual(k, CFSTR(\"Extrinsics\"))) {\n",
            "      // Without per-stream CameraViewMatrix, 24B156 reads this port-pair map before\n",
            "      // starting the rear group. An unlisted key fails in BW with -12787. The HAL\n",
            "      // bridge supplies no calibrated pairs, so leave the relative poses unknown.\n",
            "      value = @{};\n",
            "    } else if (CFEqual(k, CFSTR(\"ActiveStreams\"))) {\n",
            "      value = sg->props[@\"ActiveStreams\"] ?: @[];\n",
            "    } else if (CFEqual(k, CFSTR(\"SynchronizationPrimaryStream\"))) {\n",
            "      value = sg->props[@\"SynchronizationPrimaryStream\"] ?: primary;\n",
            "    } else if (CFEqual(k, CFSTR(\"PrimaryStreamConfiguration\"))) {\n",
            "      value = @{\n",
            "        @\"PrimaryStream\": primary,\n",
            "        @\"AutoFocusControlStream\": sg->props[@\"AutoFocusControlStream\"] ?: primary,\n",
            "        @\"AutoExposureControlStream\": sg->props[@\"AutoExposureControlStream\"] ?: primary,\n",
            "        @\"AutoWhiteBalanceControlStream\": sg->props[@\"AutoWhiteBalanceControlStream\"] ?: primary,\n",
            "        @\"SecondaryStreamConfigurationByPortType\": sg->props[@\"SecondaryStreamConfigurationByPortType\"] ?: @{}\n",
            "      };\n",
            "    } else if (CFEqual(k, CFSTR(\"PrimaryStreamConfigurationSupportedKeys\"))) {\n",
            "      value = oneios_primary_keys();\n",
            "    } else {\n",
            "      value = sg->props[(NSString *)k];\n",
            "    }\n",
            "    if (value) *out = CFRetain((CFTypeRef)value);\n",
            "  }\n",
            "  return *out ? 0 : -12784;\n",
            "}\n",
            "static int sync_group_set(CFTypeRef o, CFStringRef k, CFTypeRef v) {\n",
            "  struct SyncGroupState *sg = CMBaseObjectGetDerivedStorage(o);\n",
            "  if (!sg || !k) return -12780;\n",
            "  if (CFEqual(k, CFSTR(\"Extrinsics\"))) return -12782;\n",
            "  NSArray *members = (NSArray *)sg->streams;\n",
            "  BOOL config = CFEqual(k, CFSTR(\"PrimaryStreamConfiguration\"));\n",
            "  BOOL sync = CFEqual(k, CFSTR(\"SynchronizationPrimaryStream\"));\n",
            "  BOOL activation = CFEqual(k, CFSTR(\"ActiveStreams\"));\n",
            "  NSString *key = (NSString *)k;\n",
            "  if (sync && v && (id)v != [NSNull null] && [members indexOfObjectIdenticalTo:(id)v] == NSNotFound) return -12780;\n",
            "  if (config && v && ![(id)v isKindOfClass:[NSDictionary class]]) return -12780;\n",
            "  NSDictionary *changes = config ? (NSDictionary *)v : (v ? @{key: (id)v} : nil);\n",
            "  for (NSString *name in oneios_primary_keys()) {\n",
            "    id master = changes[name];\n",
            "    if (!master || master == [NSNull null]) continue;\n",
            "    if ([name isEqualToString:@\"SecondaryStreamConfigurationByPortType\"]) {\n",
            "      if (![master isKindOfClass:[NSDictionary class]]) return -12780;\n",
            "    } else if ([members indexOfObjectIdenticalTo:master] == NSNotFound) return -12780;\n",
            "  }\n",
            "  NSArray *requested = changes[@\"ActiveStreams\"];\n",
            "  if (requested && ![requested isKindOfClass:[NSArray class]]) return -12780;\n",
            "  for (id stream in requested)\n",
            "    if ([members indexOfObjectIdenticalTo:stream] == NSNotFound) return -12780;\n",
            "  @synchronized (sg->props) {\n",
            // Check the imaging primary that this transaction would pick, before
            // publishing its state. AF/AE/AWB-only and group release writes must
            // remain independent. Only partial UHD groups need the new path.
            r#"    struct StreamState *guardedOwner = NULL;
    BOOL guardedMovie = NO;
    BOOL changesPrimary = (activation && requested.count) || (sync && !sg->props[@"PrimaryStream"]) ||
        (config && (changes[@"PrimaryStream"] || !v));
    if (changesPrimary) {
      id primary = sg->props[@"PrimaryStream"], synchronization = sg->props[@"SynchronizationPrimaryStream"];
      NSArray *prospectivePorts = activation ? requested : sg->props[@"ActiveStreams"];
      if (config) {
        if (!v || changes[@"PrimaryStream"] == [NSNull null]) primary = nil;
        else if (changes[@"PrimaryStream"]) primary = changes[@"PrimaryStream"];
      } else if (sync) {
        synchronization = (id)v == [NSNull null] ? nil : (id)v;
      }
      id prospective = primary ?: synchronization ?: (id)sg->masterStream;
      if (activation && [requested indexOfObjectIdenticalTo:prospective] == NSNotFound) prospective = requested.firstObject;
      BOOL grouped = prospectivePorts.count ? [prospectivePorts indexOfObjectIdenticalTo:(id)sg->masterStream] != NSNotFound : !activation;
      struct StreamState *selectedState = CMBaseObjectGetDerivedStorage((CFTypeRef)prospective);
      struct StreamState *owner = grouped ? CMBaseObjectGetDerivedStorage(sg->masterStream) : selectedState;
      if (owner && selectedState) {
        uint16_t prospectiveMode = 0;
        // Secondary FormatIndex can be written first. Snapshot it without
        // taking two stream locks, and prefer the actual master's mode below.
        if (selectedState != owner) {
          pthread_mutex_lock(&selectedState->lock);
          prospectiveMode = selectedState->zoomVideoMode;
          pthread_mutex_unlock(&selectedState->lock);
        }
        pthread_mutex_lock(&owner->lock);
        uint16_t tuple = owner->zoomVideoMode ?: prospectiveMode;
        // A cold standalone Wide can exist before any group configuration.
        // Never promote it to qualified logical Photo12 just by publishing
        // the full group later; Fig must rebind/start Photo24 (or a permitted fallback).
        bool mandatoryGroup=grouped && !tuple && owner->photoDefaultHires &&
            [sg->props[@"OneIOSPhysicalRoles"] unsignedCharValue]==OneIOSLogicalRearRoles;
        if (!oneios_photo24_promotion_allowed(mandatoryGroup,owner->control!=0,
                owner->photoHiresSelected,owner->photo24FallbackActive)) {
          pthread_mutex_unlock(&owner->lock);
          return -12784;
        }
        if (owner->separateVideoTransport && owner->zoomInventory.hasModeTable &&
            (tuple & (ONEIOS_STANDBY_UHD_MASK | owner->privateLogicalModes))) {
          uint8_t allowed = grouped ? [sg->props[@"OneIOSPhysicalRoles"] unsignedCharValue] : oneios_role_bit(selectedState->physicalRole);
          uint8_t effective = oneios_effective_group_role(owner->role, selectedState->physicalRole, grouped);
          // The first group activation may arrive before its mask/base have been
          // published. Inspect exactly this transaction's namespace, not state left
          // by a different group. Restore it before releasing the stream lock.
          uint8_t previousMask = owner->zoomGroupMask;
          float previousBase = owner->groupWideBase;
          owner->zoomGroupMask = allowed;
          owner->groupWideBase = grouped ? [sg->props[@"BaseZoomFactorsByPortType"][@"PortTypeBack"] floatValue] : 0;
          bool logical = grouped && oneios_can_try_group_for_missing_physical(owner, allowed, effective, tuple);
          bool permitted = logical || oneios_group_movie_route_allowed(&owner->zoomInventory, allowed, effective, tuple, owner->standbyVideoModes);
          BOOL chosen = permitted && oneios_group_role_exact_locked(owner, owner->control ? owner->control - 1 : -1,
              selectedState->physicalRole, grouped);
          owner->zoomGroupMask = previousMask;
          owner->groupWideBase = previousBase;
          if (!chosen) {
            pthread_mutex_unlock(&owner->lock);
            return -12784;
          }
          guardedOwner = owner;
          guardedMovie = YES;
        } else {
          pthread_mutex_unlock(&owner->lock);
        }
      }
    }
"#,
            "    if (config) {\n",
            "      if (!changes) [sg->props removeObjectsForKeys:oneios_primary_keys()];\n",
            "      else for (NSString *name in oneios_primary_keys()) {\n",
            "        // CMCapture clears the control streams with kCFNull.\n",
            "        if (changes[name] == [NSNull null]) [sg->props removeObjectForKey:name];\n",
            "        else if (changes[name]) sg->props[name] = changes[name];\n",
            "      }\n",
            "    } else if (v && (id)v != [NSNull null]) {\n",
            "      sg->props[key] = (id)v;\n",
            "    } else {\n",
            "      [sg->props removeObjectForKey:key];\n",
            "    }\n",
            "    if (guardedOwner) pthread_mutex_unlock(&guardedOwner->lock);\n",
            "    // BW can activate a singleton before sending a primary configuration. Its synchronization\n",
            "    // source and AF/AE/AWB sources are separate from the selected imaging lens.\n",
            "    if (activation || (config && changes[@\"PrimaryStream\"])) {\n",
            "      NSArray *ports = sg->props[@\"ActiveStreams\"];\n",
            "      BOOL grouped = ports.count ? [ports indexOfObjectIdenticalTo:(id)sg->masterStream] != NSNotFound : !activation;\n",
            "      for (id member in members) {\n",
            "        struct StreamState *port = CMBaseObjectGetDerivedStorage((CFTypeRef)member);\n",
            "        pthread_mutex_lock(&port->lock);\n",
            "        if (member == (id)sg->masterStream) {\n",
            "          float base = grouped ? [sg->props[@\"BaseZoomFactorsByPortType\"][@\"PortTypeBack\"] floatValue] : 0;\n",
            "          uint8_t allowed = grouped ? [sg->props[@\"OneIOSPhysicalRoles\"] unsignedCharValue] : oneios_role_bit(port->physicalRole);\n",
            "          if (port->groupWideBase != base || port->zoomGroupMask != allowed) {\n",
            "            port->clientZoom = 0;\n",
            "            port->requestedDisplay = port->requestedOptical = 0;\n",
            "          }\n",
            "          port->zoomGroupMask = allowed;\n",
            "          port->groupWideBase = base;\n",
            "          oneios_publish_mux_base_locked(port);\n",
            "        }\n",
            "        port->standbyPort = grouped && member != (id)sg->masterStream &&\n",
            "            (!ports.count || [ports indexOfObjectIdenticalTo:member] != NSNotFound);\n",
            "        pthread_mutex_unlock(&port->lock);\n",
            "      }\n",
            "    }\n",
            "    if (activation && !requested.count) {\n",
            "      [sg->props removeObjectsForKeys:oneios_primary_keys()];\n",
            "      [sg->props removeObjectForKey:@\"SynchronizationPrimaryStream\"];\n",
            "      return 0;\n",
            "    }\n",
            "    if (sync && sg->props[@\"PrimaryStream\"]) return 0;\n",
            "    if (!activation && !sync && !changes[@\"PrimaryStream\"] && !(config && !v)) return 0;\n",
            "    id selected = sg->props[@\"PrimaryStream\"] ?: sg->props[@\"SynchronizationPrimaryStream\"] ?: (id)sg->masterStream;\n",
            "    if (activation && [requested indexOfObjectIdenticalTo:selected] == NSNotFound) {\n",
            "      selected = requested.firstObject;\n",
            "      sg->props[@\"PrimaryStream\"] = selected;\n",
            "    }\n",
            "    CFTypeRef master = (CFTypeRef)selected;\n",
            "    struct StreamState *ms = CMBaseObjectGetDerivedStorage(master);\n",
            "    struct StreamState *wide = CMBaseObjectGetDerivedStorage(sg->masterStream);\n",
            "    // The guarded UHD route was applied before reporting the new primary.\n",
            "    if (guardedMovie) return 0;\n",
            "    // The group can be configured before start_stream, even while the front camera is running.\n",
            "    pthread_mutex_lock(&wide->lock);\n",
            "    if (!wide->control) oneios_group_role_locked(wide, -1, ms->physicalRole);\n",
            "    pthread_mutex_unlock(&wide->lock);\n",
            "    int fd = -1;\n",
            "    struct StreamState *active = oneios_lock_active_stream(&fd);\n",
            "    if (active) {\n",
            "      if ([members indexOfObjectIdenticalTo:(id)active->streamObject] != NSNotFound)\n",
            "        oneios_group_role_locked(active, fd, ms->physicalRole);\n",
            "      oneios_unlock_active_stream(active);\n",
            "    }\n",
            "  }\n",
            "  return 0;\n",
            "}\n",
            "static void sync_group_dispose(CFTypeRef o) {\n",
            "  struct SyncGroupState *sg = CMBaseObjectGetDerivedStorage(o);\n",
            "  if (!sg) return;\n",
            "  if (sg->streams) { CFRelease(sg->streams); sg->streams = NULL; }\n",
            "  if (sg->masterStream) { CFRelease(sg->masterStream); sg->masterStream = NULL; }\n",
            "  [sg->props release];\n",
            "  sg->props = nil;\n",
            "}\n",
            "static const struct Base sync_group_base = {.version = 1,\n",
            "                                            .storage = sizeof(struct SyncGroupState),\n",
            "                                            .copy = sync_group_copy,\n",
            "                                            .set = sync_group_set,\n",
            "                                            .invalidate = stop,\n",
            "                                            .finalize = sync_group_dispose};\n",
            "static const uintptr_t sync_group_methods[24] = {1};\n",
            "static const struct Table sync_group_table = {NULL, &sync_group_base, sync_group_methods};\n",
            "struct DeviceStorage {\n",
            "  CFArrayRef streams;\n",
            "  CFArrayRef syncGroups;\n",
            "};\n",
            "static int device_copy(CFTypeRef o, CFStringRef k, CFAllocatorRef a,\n",
            "                       CFTypeRef *out) {\n",
            "  (void)a;\n",
            "  *out = NULL;\n",
            "  struct DeviceStorage *ds = CMBaseObjectGetDerivedStorage(o);\n",
            "  if (CFEqual(k, CFSTR(\"SupportedPropertiesDictionary\")))\n",
            "    *out = CFRetain((CFTypeRef) @{\n",
            "      @\"StreamArray\" : [NSDictionary dictionary],\n",
            "      @\"Clock\" : [NSDictionary dictionary],\n",
            "      @\"SupportedSynchronizedStreamsGroups\" : [NSDictionary dictionary]\n",
            "    });\n",
            "  else if (CFEqual(k, CFSTR(\"Clock\")))\n",
            "    *out = CFRetain(CMClockGetHostTimeClock());\n",
            "  else if (CFEqual(k, CFSTR(\"StreamArray\")))\n",
            "    *out = ds && ds->streams ? CFRetain(ds->streams) : NULL;\n",
            "  else if (CFEqual(k, CFSTR(\"SupportedSynchronizedStreamsGroups\")))\n",
            "    *out = ds && ds->syncGroups ? CFRetain(ds->syncGroups) : CFRetain((CFTypeRef)@[]);\n",
            "  return *out ? 0 : -12784;\n",
            "}\n",
            "static void dispose(CFTypeRef dev) {\n",
            "  struct DeviceStorage *ds = CMBaseObjectGetDerivedStorage(dev);\n",
            "  if (!ds) return;\n",
            "  if (ds->streams) { CFRelease(ds->streams); ds->streams = NULL; }\n",
            "  if (ds->syncGroups) { CFRelease(ds->syncGroups); ds->syncGroups = NULL; }\n",
            "}\n",
            "static const struct Base dev_base = {.version = 1,\n",
            "                                     .storage = sizeof(struct DeviceStorage),\n",
            "                                     .copy = device_copy,\n",
            "                                     .invalidate = stop,\n",
            "                                     .finalize = dispose};\n",
            "static const struct Table dev_table = {NULL, &dev_base, &device_methods};"
        ),
        "device_copy and SupportedSynchronizedStreamsGroups",
    )?;
    // Both provider layouts build the stream list from the D27 profile. Replace
    // that complete loop so Go fwprep's device IDs cannot override V54 roles.
    let create = "int ISPCaptureDeviceCreate(CFAllocatorRef alloc, CFTypeRef deviceID,\n";
    let end = "    [streams addObject:(id)stream];\n    CFRelease(stream);\n  }";
    let (_, body) = source.split_once(create).ok_or("missing ISPCaptureDeviceCreate")?;
    let (body, _) = body.split_once(end).ok_or("missing ISPCaptureDeviceCreate stream list")?;
    let selector = if multiport { "device[@\"iDroidStream\"]" } else { "BOOL front = [name isEqualToString:" };
    if !body.contains("CMCapture.framework/D27/AVCaptureSession.plist") || !body.contains(selector) {
        return Err("unexpected ISPCaptureDeviceCreate camera profile".into());
    }
    out = replace_once(
        &out,
        &format!("{create}{body}{end}"),
        concat!(
            "static void oneios_ret_void(id self, SEL _cmd) {\n",
            "  (void)self;\n",
            "  (void)_cmd;\n",
            "}\n",
            "static int oneios_ret_zero_int(id self, SEL _cmd) {\n",
            "  (void)self;\n",
            "  (void)_cmd;\n",
            "  return 0;\n",
            "}\n",
            "static BOOL oneios_ret_false_bool(id self, SEL _cmd) {\n",
            "  (void)self;\n",
            "  (void)_cmd;\n",
            "  return NO;\n",
            "}\n",
            "static id oneios_ret_nil(id self, SEL _cmd) {\n",
            "  (void)self;\n",
            "  (void)_cmd;\n",
            "  return nil;\n",
            "}\n",
            "static id oneios_ret_empty_array(id self, SEL _cmd) {\n",
            "  (void)self;\n",
            "  (void)_cmd;\n",
            "  static NSArray *empty = nil;\n",
            "  static dispatch_once_t once;\n",
            "  dispatch_once(&once, ^{ empty = [[NSArray alloc] init]; });\n",
            "  return empty;\n",
            "}\n",
            "static bool oneios_patch_method_imp(const char *cls, const char *sel, bool isClassMethod, IMP imp) {\n",
            "  Class c = objc_getClass(cls);\n",
            "  if (!c || !imp) return false;\n",
            "  Method m = isClassMethod ? class_getClassMethod(c, sel_registerName(sel))\n",
            "                           : class_getInstanceMethod(c, sel_registerName(sel));\n",
            "  if (!m || method_getImplementation(m) == imp) return false;\n",
            "  method_setImplementation(m, imp);\n",
            "  return true;\n",
            "}\n",
            "static bool oneios_patch_method(const char *cls, const char *sel, bool isClassMethod) {\n",
            "  Class c = objc_getClass(cls);\n",
            "  if (!c) return false;\n",
            "  Method m = isClassMethod ? class_getClassMethod(c, sel_registerName(sel))\n",
            "                           : class_getInstanceMethod(c, sel_registerName(sel));\n",
            "  if (!m) return false;\n",
            "  const char *enc = method_getTypeEncoding(m);\n",
            "  if (!enc) return false;\n",
            "  while (*enc == 'r' || *enc == 'n' || *enc == 'N' || *enc == 'o' || *enc == 'O' || *enc == 'R' || *enc == 'V')\n",
            "    enc++;\n",
            "  IMP imp = NULL;\n",
            "  switch (*enc) {\n",
            "    case 'v': imp = (IMP)oneios_ret_void; break;\n",
            "    case 'B': case 'c': case 'C': imp = (IMP)oneios_ret_false_bool; break;\n",
            "    case 'i': case 'I': case 's': case 'S': case 'l': case 'L': case 'q': case 'Q':\n",
            "      imp = (IMP)oneios_ret_zero_int;\n",
            "      break;\n",
            "    case '@': imp = (IMP)oneios_ret_nil; break;\n",
            "    default: return false;\n",
            "  }\n",
            "  if (method_getImplementation(m) == imp) return false;\n",
            "  method_setImplementation(m, imp);\n",
            "  return true;\n",
            "}\n",
            "static void oneios_disable_ane_smartstyle(void) {\n",
            "  static const struct {\n",
            "    const char *cls;\n",
            "    const char *sel;\n",
            "    bool isClass;\n",
            "  } hooks[] = {\n",
            "    {\"FigCaptureSourceCommonSettings\", \"smartStyleRenderingVersion\", false},\n",
            "    {\"FigCaptureSourceCommonSettings\", \"textureStyleRenderingVersion\", false},\n",
            "    {\"FigCaptureSourceCommonSettings\", \"semanticRenderingVersion\", false},\n",
            "    {\"FigCaptureSourceVideoFormat\", \"isSmartStyleRenderingSupported\", false},\n",
            "    {\"FigCaptureSourceVideoFormat\", \"isTextureStyleSupported\", false},\n",
            "    {\"FigCaptureSourceVideoFormat\", \"isDeferredPhotoProcessingSupported\", false},\n",
            "    {\"FigCaptureSourceVideoFormat\", \"isDeepFusionSupported\", false},\n",
            "    {\"FigCaptureSourceVideoFormat\", \"isDigitalFlashSupported\", false},\n",
            "    {\"FigCaptureSourceVideoFormat\", \"isSoftISPSupported\", false},\n",
            "    {\"FigCaptureSourceVideoFormat\", \"isLearnedNRSupported\", false},\n",
            "    {\"FigCaptureSourceVideoFormat\", \"intelligentDistortionCorrectionSupported\", false},\n",
            "    {\"FigCaptureIrisSinkConfiguration\", \"intelligentDistortionCorrectionEnabled\", false},\n",
            "    {\"FigCaptureIrisSinkConfiguration\", \"semanticStylesEnabled\", false},\n",
            "    {\"FigCaptureStillImageSettings\", \"autoIntelligentDistortionCorrectionEnabled\", false},\n",
            "    {\"FigCaptureSessionConfiguration\", \"smartStyleRenderingEnabled\", false},\n",
            "    {\"FigCaptureSessionConfiguration\", \"smartStyleReversibilityEnabled\", false},\n",
            "    {\"FigCaptureSessionConfiguration\", \"textureStyleEnabled\", false},\n",
            "    {\"FigCaptureSessionParsedConfiguration\", \"smartStyleRenderingEnabled\", false},\n",
            "    {\"FigCaptureSessionParsedConfiguration\", \"smartStyleReversibilityEnabled\", false},\n",
            "    {\"FigCaptureSessionParsedConfiguration\", \"textureStyleEnabled\", false},\n",
            "    {\"FigCaptureStillImageUnifiedBracketingSinkPipelineConfiguration\", \"deferredProcessingSupported\", false},\n",
            "    {\"FigCapturePhotonicEngineSinkPipelineConfiguration\", \"deferredProcessingSupported\", false},\n",
            "    {\"BWFigVideoCaptureDevice\", \"learnedNRMode\", false},\n",
            "    {\"BWFigVideoCaptureDevice\", \"sensorRawStillImageOutputsEnabled\", false},\n",
            "    {\"BWFigVideoCaptureDevice\", \"setSensorRawStillImageOutputsEnabled:\", false},\n",
            "    {\"BWPhotonicEngineNodeConfiguration\", \"learnedNRMode\", false},\n",
            "    {\"BWPhotonicEngineNodeConfiguration\", \"intelligentDistortionCorrectionProcessorControllerConfiguration\", false},\n",
            "    {\"BWPhotonicEngineNodeConfiguration\", \"inferenceControllerConfiguration\", false},\n",
            "    {\"BWPhotonicEngineNodeConfiguration\", \"areInferencesRequiredByProcessorControllersForSettings:\", false},\n",
            "    {\"BWPhotonicEngineNodeConfiguration\", \"shouldProvideInferenceAttachedMediaWithSettings:\", false},\n",
            "    {\"BWPhotonicEngineNodeConfiguration\", \"isInferenceInputImageRequiredForSettings:portType:\", false},\n",
            "    {\"BWNRFProcessorControllerConfiguration\", \"learnedNRMode\", false},\n",
            "    {\"BWUBNRFProcessorControllerConfiguration\", \"learnedNRMode\", false},\n",
            "    {\"BWUBNodeConfiguration\", \"learnedNRMode\", false},\n",
            "    {\"SoftLTM\", \"isHazeCorrectionEnabled:\", false},\n",
            "    {\"SoftLTM\", \"isHazeCorrectionEnabledForPortType:\", false},\n",
            "    {\"CMIStyleEngineProcessor\", \"setup\", false},\n",
            "    {\"CMIStyleEngineProcessor\", \"prepareToProcess:\", false},\n",
            "    {\"CMIDemosaicStage\", \"prepareToProcess:\", false},\n",
            "    {\"H13FastPostDemosaicProc\", \"prepareToProcess:\", false},\n",
            "  };\n",
            "  unsigned patched = 0;\n",
            "  for (size_t i = 0; i < sizeof(hooks) / sizeof(hooks[0]); i++) {\n",
            "    if (oneios_patch_method(hooks[i].cls, hooks[i].sel, hooks[i].isClass))\n",
            "      patched++;\n",
            "  }\n",
            "  if (oneios_patch_method_imp(\"BWPhotonicEngineNodeConfiguration\",\n",
            "                              \"portTypesWithIntelligentDistortionCorrectionEnabled\",\n",
            "                              false, (IMP)oneios_ret_empty_array))\n",
            "    patched++;\n",
            "  if (patched > 0)\n",
            "    fprintf(stderr, \"camera-provider disabled ANE SmartStyle/IDC/RAW-demosaic (%u hooks)\\n\", patched);\n",
            "}\n",
            "static void oneios_disable_boot_shader_prewarm(void) {\n",
            "  static const struct {\n",
            "    const char *cls;\n",
            "    const char *sel;\n",
            "    bool isClass;\n",
            "  } hooks[] = {\n",
            "    {\"CMImagingShadersPrecompilation\", \"prewarmShaders\", true},\n",
            "    {\"CMImagingShadersPrecompilation\", \"prewarmShadersForFeatures:\", true},\n",
            "    {\"PTEffect\", \"prewarmForCameraCaptured\", true},\n",
            "    {\"PTEffect\", \"prewarmWithFormat:metalCommandQueue:effectType:sharedResources:\", true},\n",
            "    {\"CNUShaderPrewarm\", \"prewarmForCameraCaptured\", true},\n",
            "    {\"CNCShaderPrewarm\", \"prewarmForCameraCaptured\", true},\n",
            "    {\"PTDisparityPostProcessing\", \"prewarmForCameraCaptured\", true},\n",
            "    {\"PTMonocularDisparityProvider\", \"prewarmForCameraCaptured\", true},\n",
            "    {\"PTRenderPipeline\", \"prewarmForCameraCaptured\", true},\n",
            "    {\"CMIDemosaicStage\", \"prewarmShaders:\", true},\n",
            "    {\"CMIDraftDemosaicStage\", \"prewarmShaders:\", true},\n",
            "    {\"CMISubjectRelightingStage\", \"prewarmShaders:\", true},\n",
            "    {\"CMIRawNightModeRegistrationStage\", \"prewarmShaders:\", true},\n",
            "    {\"SemanticStylesStage\", \"prewarmShaders:\", true},\n",
            "    {\"CMIImagePyramid\", \"prewarmShaders:\", true},\n",
            "    {\"FigRegWarpPPGPU\", \"prewarmShaders:\", true},\n",
            "    {\"DenoiseFusePipeline\", \"prewarmShaders:\", true},\n",
            "    {\"DeepFusionPyramidBaseClass\", \"prewarmShaders:\", true},\n",
            "    {\"ToneMappingStage\", \"prewarmShaders:\", true},\n",
            "    {\"FigMetalContext\", \"prewarmInternalMetalShadersForFormatsList:\", false},\n",
            "    {\"BWCoreImageFilterRenderer\", \"prewarmCoreImageSDOFRenderingFilter\", true},\n",
            "    {\"BWCoreImageFilterRenderer\", \"_prewarmCoreImagePortraitFilterV1\", true},\n",
            "    {\"BWCoreImageFilterRenderer\", \"prewarmPortraitFilterVersion:semanticStyleFilters:\", true},\n",
            "    {\"BWPreviewStitcherNode\", \"prewarmCoreImageShaders\", true},\n",
            "    {\"BWVideoPIPOverlayNode\", \"prewarmCoreImageShaders\", true},\n",
            "    {\"BWPocketDetectionFFTProcessor\", \"prewarmShaders\", true},\n",
            "    {\"BWRedEyeReductionController\", \"prewarm\", true},\n",
            "    {\"BWStillImageFilterNodeResourceCoordinator\", \"prewarmWithSharedMetalAllocatorBackend:\", false},\n",
            "    {\"BWInferenceEngine\", \"prewarmInferencesUsingLimitedMemory:\", false},\n",
            "    {\"BWDeferredProcessingContainerManager\", \"waitForShaderCompilation\", false},\n",
            "    {\"FigCaptureLockScreenPrewarmingMonitor\", \"_prewarmAfterDelay:\", false},\n",
            "    {\"FigCaptureLockScreenPrewarmingMonitor\", \"_evaluatePrewarmingConditions\", false},\n",
            "    {\"FigCaptureDeferredProcessingEngine\", \"ensurePrewarmedGraphForSettings:processingSettings:applicationID:\", false},\n",
            "    {\"BWFigCaptureDeviceVendor\", \"prewarmDefaultVideoDeviceForPID:completionHandler:\", false},\n",
            "  };\n",
            "  unsigned patched = 0;\n",
            "  for (size_t i = 0; i < sizeof(hooks) / sizeof(hooks[0]); i++) {\n",
            "    if (oneios_patch_method(hooks[i].cls, hooks[i].sel, hooks[i].isClass))\n",
            "      patched++;\n",
            "  }\n",
            "  if (patched > 0)\n",
            "    fprintf(stderr, \"camera-provider disabled boot Metal shader prewarming (%u hooks)\\n\", patched);\n",
            "}\n",
            include_str!("../../../../../userland/ikernel-camera/still_ports.inc"),
            include_str!("../../../../../userland/ikernel-camera/preview.inc"),
            "\n",
            "typedef int (*oneios_set_bias_fn)(id, SEL, float, int);\n",
            "typedef int (*oneios_set_ae_auto_fn)(id, SEL, CGRect, BOOL);\n",
            "typedef int (*oneios_set_ae_lock_fn)(id, SEL);\n",
            "typedef int (*oneios_set_ae_custom_fn)(id, SEL, id, CGRect);\n",
            "typedef int (*oneios_set_af_custom_fn)(id, SEL, id);\n",
            "typedef int (*oneios_set_af_auto_fn)(id, SEL, CGRect, BOOL, BOOL, BOOL, BOOL, float, CGPoint, float, float, BOOL);\n",
            "typedef int (*oneios_set_zoom_fn)(id, SEL, float, BOOL);\n",
            "static oneios_set_bias_fn g_orig_set_bias = NULL;\n",
            "static oneios_set_ae_auto_fn g_orig_set_ae_auto = NULL;\n",
            "static oneios_set_ae_lock_fn g_orig_set_ae_lock = NULL;\n",
            "static oneios_set_ae_custom_fn g_orig_set_ae_custom = NULL;\n",
            "static oneios_set_af_custom_fn g_orig_set_af_custom = NULL;\n",
            "static oneios_set_af_auto_fn g_orig_set_af_auto = NULL;\n",
            "static oneios_set_zoom_fn g_orig_set_zoom = NULL;\n",
            "static void oneios_unlock_active_stream(struct StreamState *st) {\n",
            "  CFTypeRef stream = st->streamObject;\n",
            "  pthread_mutex_unlock(&st->lock);\n",
            "  CFRelease(stream);\n",
            "}\n",
            "static struct StreamState *oneios_lock_active_stream(int *outFd) {\n",
            "  if (outFd) *outFd = -1;\n",
            "  // Start/stop publish under the stream lock. Pin before dropping the registry\n",
            "  // lock, then recheck in the same lock order as start/stop.\n",
            "  pthread_mutex_lock(&g_oneios_active_lock);\n",
            "  struct StreamState *st = g_oneios_active_stream;\n",
            "  if (st) CFRetain(st->streamObject);\n",
            "  pthread_mutex_unlock(&g_oneios_active_lock);\n",
            "  if (!st) return NULL;\n",
            "  pthread_mutex_lock(&st->lock);\n",
            "  pthread_mutex_lock(&g_oneios_active_lock);\n",
            "  bool current = g_oneios_active_stream == st && st->control;\n",
            "  pthread_mutex_unlock(&g_oneios_active_lock);\n",
            "  if (!current) {\n",
            "    oneios_unlock_active_stream(st);\n",
            "    return NULL;\n",
            "  }\n",
            "  if (outFd) *outFd = st->control - 1;\n",
            "  return st;\n",
            "}\n",
            "static int oneios_hook_set_bias(id self, SEL _cmd, float bias, int reqID) {\n",
            "  int fd = -1;\n",
            "  struct StreamState *st = oneios_lock_active_stream(&fd);\n",
            "  if (st) {\n",
            "    oneios_set_bias_locked(st, fd, bias, false);\n",
            "    oneios_unlock_active_stream(st);\n",
            "  }\n",
            "  return g_orig_set_bias ? g_orig_set_bias(self, _cmd, bias, reqID) : 0;\n",
            "}\n",
            "static int oneios_hook_set_ae_auto(id self, SEL _cmd, CGRect rect, BOOL isDefault) {\n",
            "  int fd = -1;\n",
            "  struct StreamState *st = oneios_lock_active_stream(&fd);\n",
            "  if (st) {\n",
            "    st->aeMode = 1u;\n",
            "    st->hasAeMode = true;\n",
            "    st->aeLocked = false;\n",
            "    st->hasAeLock = true;\n",
            "    st->iso = 0;\n",
            "    st->exposureDurationNs = 0;\n",
            "    oneios_send_u8_ctrl(fd, ONEIOS_OP_AE_LOCK, 0u);\n",
            "    oneios_send_u8_ctrl(fd, ONEIOS_OP_AE_MODE, 1u);\n",
            "    int32_t region[5] = {0, 0, 0, 0, 0};\n",
            "    oneios_meter_locked(st, fd, !isDefault && oneios_rect_to_region(rect, region) ? region : NULL, false);\n",
            "    oneios_unlock_active_stream(st);\n",
            "  }\n",
            "  return g_orig_set_ae_auto ? g_orig_set_ae_auto(self, _cmd, rect, isDefault) : 0;\n",
            "}\n",
            "static int oneios_hook_set_ae_lock(id self, SEL _cmd) {\n",
            "  int fd = -1;\n",
            "  struct StreamState *st = oneios_lock_active_stream(&fd);\n",
            "  if (st) {\n",
            "    st->aeLocked = true;\n",
            "    st->hasAeLock = true;\n",
            "    oneios_send_u8_ctrl(fd, ONEIOS_OP_AE_LOCK, 1u);\n",
            "    oneios_unlock_active_stream(st);\n",
            "  }\n",
            "  return g_orig_set_ae_lock ? g_orig_set_ae_lock(self, _cmd) : 0;\n",
            "}\n",
            "static int oneios_hook_set_ae_custom(id self, SEL _cmd, id cfg, CGRect rect) {\n",
            "  int fd = -1;\n",
            "  struct StreamState *st = oneios_lock_active_stream(&fd);\n",
            "  if (st && cfg) {\n",
            "    float iso = 0.0f;\n",
            "    SEL isoSel = sel_registerName(\"ISO\");\n",
            "    if ([cfg respondsToSelector:isoSel])\n",
            "      iso = ((float (*)(id, SEL))objc_msgSend)(cfg, isoSel);\n",
            "    CMTime dur = kCMTimeInvalid;\n",
            "    SEL durSel = sel_registerName(\"exposureDuration\");\n",
            "    if ([cfg respondsToSelector:durSel])\n",
            "      dur = ((CMTime (*)(id, SEL))objc_msgSend)(cfg, durSel);\n",
            "    int64_t ns = (CMTIME_IS_NUMERIC(dur) && dur.timescale > 0 && dur.value > 0)\n",
            "        ? (int64_t)llround(((double)dur.value / (double)dur.timescale) * 1000000000.0) : 0;\n",
            "    if (iso > 0.0f || ns > 0) {\n",
            "      st->aeMode = 0u;\n",
            "      st->hasAeMode = true;\n",
            "      st->aeLocked = false;\n",
            "      st->hasAeLock = true;\n",
            "      oneios_send_u8_ctrl(fd, ONEIOS_OP_AE_LOCK, 0u);\n",
            "      oneios_send_u8_ctrl(fd, ONEIOS_OP_AE_MODE, 0u);\n",
            "      if (iso > 0.0f) {\n",
            "        st->iso = (int32_t)lroundf(iso);\n",
            "        oneios_send_i32_ctrl(fd, ONEIOS_OP_ISO, st->iso);\n",
            "      }\n",
            "      if (ns > 0) {\n",
            "        st->exposureDurationNs = ns;\n",
            "        oneios_send_i64_ctrl(fd, ONEIOS_OP_EXPOSURE_DURATION, ns);\n",
            "      }\n",
            "    }\n",
            "    int32_t region[5] = {0};\n",
            "    if (oneios_rect_to_region(rect, region)) oneios_meter_locked(st, fd, region, false);\n",
            "    oneios_unlock_active_stream(st);\n",
            "  } else if (st) {\n",
            "    oneios_unlock_active_stream(st);\n",
            "  }\n",
            "  return g_orig_set_ae_custom ? g_orig_set_ae_custom(self, _cmd, cfg, rect) : 0;\n",
            "}\n",
            "static int oneios_hook_set_af_custom(id self, SEL _cmd, id cfg) {\n",
            "  int fd = -1;\n",
            "  struct StreamState *st = oneios_lock_active_stream(&fd);\n",
            "  if (st && cfg) {\n",
            "    SEL posSel = sel_registerName(\"lensPosition\");\n",
            "    if ([cfg respondsToSelector:posSel]) {\n",
            "      float pos = ((float (*)(id, SEL))objc_msgSend)(cfg, posSel);\n",
            "      oneios_set_focus_position_locked(st, fd, pos);\n",
            "    }\n",
            "    oneios_unlock_active_stream(st);\n",
            "  } else if (st) {\n",
            "    oneios_unlock_active_stream(st);\n",
            "  }\n",
            "  return g_orig_set_af_custom ? g_orig_set_af_custom(self, _cmd, cfg) : 0;\n",
            "}\n",
            "static int oneios_hook_set_af_auto(id self, SEL _cmd, CGRect rect, BOOL restrictToRect,\n",
            "                                   BOOL continuous, BOOL smooth, BOOL tracking,\n",
            "                                   float bias, CGPoint seedPt, float nearR, float farR, BOOL inOverscan) {\n",
            "  int fd = -1;\n",
            "  struct StreamState *st = oneios_lock_active_stream(&fd);\n",
            "  if (st) {\n",
            "    int32_t region[5] = {0};\n",
            "    st->smoothFocus = smooth;\n",
            "    oneios_auto_focus_locked(st, fd, continuous, oneios_rect_to_region(rect, region) ? region : NULL);\n",
            "    oneios_unlock_active_stream(st);\n",
            "  }\n",
            "  return g_orig_set_af_auto\n",
            "      ? g_orig_set_af_auto(self, _cmd, rect, restrictToRect, continuous, smooth, tracking, bias, seedPt, nearR, farR, inOverscan)\n",
            "      : 0;\n",
            "}\n",
            "static int oneios_hook_set_zoom(id self, SEL _cmd, float zoom, BOOL cont) {\n",
            "  // The active subset changes during a zoom ramp. Its membership cannot define the zoom origin.\n",
            "  // Query the device before taking the stream mutex since the getters can re-enter stream_copy.\n",
            "  double wideBase = 0;\n",
            "  uint8_t declaredMembers = 0;\n",
            "  for (NSString *name in @[@\"clientBaseZoomFactorsByPortType\", @\"baseZoomFactorsByPortType\"]) {\n",
            "    SEL getter = NSSelectorFromString(name);\n",
            "    if (![self respondsToSelector:getter]) continue;\n",
            "    id bases = ((id (*)(id, SEL))objc_msgSend)(self, getter);\n",
            "    if ([bases isKindOfClass:[NSDictionary class]] && [bases count] >= 2 && oneios_num_double(bases[@\"PortTypeBack\"], &wideBase)\n",
            "        && wideBase > 0) {\n",
            "      declaredMembers = oneios_role_bit(ONEIOS_ROLE_WIDE);\n",
            "      if (bases[@\"PortTypeBackSuperWide\"]) declaredMembers |= oneios_role_bit(ONEIOS_ROLE_ULTRAWIDE);\n",
            "      if (bases[@\"PortTypeBackTelephoto\"]) declaredMembers |= oneios_role_bit(ONEIOS_ROLE_TELE3) | oneios_role_bit(ONEIOS_ROLE_TELE5);\n",
            "      break;\n",
            "    }\n",
            "  }\n",
            "  int fd = -1;\n",
            "  struct StreamState *st = oneios_lock_active_stream(&fd);\n",
            "  bool allow = true;\n",
            "  if (st) {\n",
            "    if (isfinite(zoom) && zoom > 0)\n",
            "      allow = oneios_set_client_zoom_locked(st, fd, zoom, wideBase > 0 ? (float)wideBase : st->groupWideBase, declaredMembers);\n",
            "    oneios_unlock_active_stream(st);\n",
            "  }\n",
            "  if (!allow) return -12784; // unsupported value: keep BW and the active native lens at the last accepted zoom\n",
            "  return g_orig_set_zoom ? g_orig_set_zoom(self, _cmd, zoom, cont) : 0;\n",
            "}\n",
            "static void oneios_install_camera_control_hooks(void) {\n",
            "  oneios_install_still_sink();\n",
            "  oneios_install_preview();\n",
            "  oneios_install_transport_ports();\n",
            "  static bool installed = false;\n",
            "  if (installed) return;\n",
            "  Class cls = objc_getClass(\"BWFigVideoCaptureDevice\");\n",
            "  if (!cls) return;\n",
            "  unsigned hooked = 0;\n",
            "  Method m;\n",
            "  if ((m = class_getInstanceMethod(cls, sel_registerName(\"setExposureTargetBias:requestID:\")))) {\n",
            "    g_orig_set_bias = (oneios_set_bias_fn)method_setImplementation(m, (IMP)oneios_hook_set_bias);\n",
            "    hooked++;\n",
            "  }\n",
            "  if ((m = class_getInstanceMethod(cls, sel_registerName(\"_setExposureModeAutoWithRect:isDefaultRect:\")))) {\n",
            "    g_orig_set_ae_auto = (oneios_set_ae_auto_fn)method_setImplementation(m, (IMP)oneios_hook_set_ae_auto);\n",
            "    hooked++;\n",
            "  }\n",
            "  if ((m = class_getInstanceMethod(cls, sel_registerName(\"setExposureModeLocked\")))) {\n",
            "    g_orig_set_ae_lock = (oneios_set_ae_lock_fn)method_setImplementation(m, (IMP)oneios_hook_set_ae_lock);\n",
            "    hooked++;\n",
            "  }\n",
            "  if ((m = class_getInstanceMethod(cls, sel_registerName(\"setExposureModeCustomWithConfiguration:normalizedRectOfInterest:\")))) {\n",
            "    g_orig_set_ae_custom = (oneios_set_ae_custom_fn)method_setImplementation(m, (IMP)oneios_hook_set_ae_custom);\n",
            "    hooked++;\n",
            "  }\n",
            "  if ((m = class_getInstanceMethod(cls, sel_registerName(\"setFocusModeCustomWithConfiguration:\")))) {\n",
            "    g_orig_set_af_custom = (oneios_set_af_custom_fn)method_setImplementation(m, (IMP)oneios_hook_set_af_custom);\n",
            "    hooked++;\n",
            "  }\n",
            "  if ((m = class_getInstanceMethod(cls, sel_registerName(\"setFocusModeAutoWithRect:restrictToRect:continuous:smooth:tracking:trackingLensPositionBias:trackingSeedingPoint:rangeRestrictionNear:rangeRestrictionFar:isFocusRectInOverscanSpace:\")))) {\n",
            "    g_orig_set_af_auto = (oneios_set_af_auto_fn)method_setImplementation(m, (IMP)oneios_hook_set_af_auto);\n",
            "    hooked++;\n",
            "  }\n",
            "  if ((m = class_getInstanceMethod(cls, sel_registerName(\"setZoomFactor:continueExistingRamp:\")))) {\n",
            "    g_orig_set_zoom = (oneios_set_zoom_fn)method_setImplementation(m, (IMP)oneios_hook_set_zoom);\n",
            "    hooked++;\n",
            "  }\n",
            "  installed = hooked > 0;\n",
            "  if (hooked > 0)\n",
            "    fprintf(stderr, \"camera-provider hooked BWFigVideoCaptureDevice AF/MF/AE/Zoom (%u hooks)\\n\", hooked);\n",
            "}\n",
            "__attribute__((constructor))\n",
            "static void oneios_camera_provider_init(void) {\n",
            "  oneios_disable_ane_smartstyle();\n",
            "  oneios_disable_boot_shader_prewarm();\n",
            "  oneios_install_camera_control_hooks();\n",
            "}\n",
            "static void oneios_add_target(NSMutableArray *targets, NSString *raw) {\n",
            "  NSString *val = [raw stringByTrimmingCharactersInSet:[NSCharacterSet whitespaceAndNewlineCharacterSet]];\n",
            "  if (!val.length) return;\n",
            "  if (![targets containsObject:val]) [targets addObject:val];\n",
            "  if ([val hasSuffix:@\"AP\"] && val.length > 2) {\n",
            "    NSString *s = [val substringToIndex:val.length - 2];\n",
            "    if (![targets containsObject:s]) [targets addObject:s];\n",
            "  } else if ([val hasSuffix:@\"DEV\"] && val.length > 3) {\n",
            "    NSString *s = [val substringToIndex:val.length - 3];\n",
            "    if (![targets containsObject:s]) [targets addObject:s];\n",
            "  }\n",
            "}\n",
            "static NSDictionary *oneios_load_camera_profile(NSString **outDir) {\n",
            "  NSString *base = @\"/System/Library/PrivateFrameworks/CMCapture.framework\";\n",
            "  NSMutableArray *targets = [NSMutableArray array];\n",
            "  NSString *ident = [NSString stringWithContentsOfFile:@\"/System/Library/Caches/idroid/identity\"\n",
            "                                              encoding:NSUTF8StringEncoding\n",
            "                                                 error:nil];\n",
            "  if (ident.length) {\n",
            "    NSArray *lines = [ident componentsSeparatedByCharactersInSet:[NSCharacterSet newlineCharacterSet]];\n",
            "    for (NSString *prefix in @[@\"target_type=\", @\"board=\"]) {\n",
            "      for (NSString *line in lines) {\n",
            "        if ([line hasPrefix:prefix])\n",
            "          oneios_add_target(targets, [line substringFromIndex:prefix.length]);\n",
            "      }\n",
            "    }\n",
            "  }\n",
            "  oneios_add_target(targets, @\"V54\");\n",
            "  oneios_add_target(targets, @\"V68\");\n",
            "  oneios_add_target(targets, @\"D27\");\n",
            "  NSFileManager *fm = [NSFileManager defaultManager];\n",
            "  for (NSString *target in targets) {\n",
            "    NSString *dir = [base stringByAppendingPathComponent:target];\n",
            "    NSString *path = [dir stringByAppendingPathComponent:@\"AVCaptureSession.plist\"];\n",
            "    if ([fm fileExistsAtPath:path]) {\n",
            "      NSDictionary *dict = [NSDictionary dictionaryWithContentsOfFile:path];\n",
            "      if (dict) {\n",
            "        if (outDir) *outDir = dir;\n",
            "        fprintf(stderr, \"camera-provider profile %s\\n\", path.UTF8String);\n",
            "        return dict;\n",
            "      }\n",
            "    }\n",
            "  }\n",
            "  NSArray *entries = [[fm contentsOfDirectoryAtPath:base error:nil]\n",
            "      sortedArrayUsingSelector:@selector(compare:)];\n",
            "  NSDictionary *fallbackDict = nil;\n",
            "  NSString *fallbackDir = nil;\n",
            "  NSString *fallbackPath = nil;\n",
            "  for (NSString *entry in entries) {\n",
            "    NSString *dir = [base stringByAppendingPathComponent:entry];\n",
            "    NSString *path = [dir stringByAppendingPathComponent:@\"AVCaptureSession.plist\"];\n",
            "    if (![fm fileExistsAtPath:path]) continue;\n",
            "    NSDictionary *dict = [NSDictionary dictionaryWithContentsOfFile:path];\n",
            "    if (!dict) continue;\n",
            "    NSArray *devs = dict[@\"AVCaptureDevices\"];\n",
            "    for (NSDictionary *d in devs) {\n",
            "      if ([d isKindOfClass:[NSDictionary class]] && d[@\"iDroidLensProperties\"]) {\n",
            "        if (outDir) *outDir = dir;\n",
            "        fprintf(stderr, \"camera-provider profile %s\\n\", path.UTF8String);\n",
            "        return dict;\n",
            "      }\n",
            "    }\n",
            "    if (!fallbackDict) {\n",
            "      fallbackDict = dict;\n",
            "      fallbackDir = dir;\n",
            "      fallbackPath = path;\n",
            "    }\n",
            "  }\n",
            "  if (fallbackDict) {\n",
            "    if (outDir) *outDir = fallbackDir;\n",
            "    fprintf(stderr, \"camera-provider profile %s\\n\", fallbackPath.UTF8String);\n",
            "  }\n",
            "  return fallbackDict;\n",
            "}\n",
            "static uint32_t oneios_parse_sensor_id(id val) {\n",
            "  if ([val isKindOfClass:[NSNumber class]]) return (uint32_t)[(NSNumber *)val unsignedIntValue];\n",
            "  if ([val isKindOfClass:[NSString class]]) {\n",
            "    unsigned long parsed = strtoul([(NSString *)val UTF8String], NULL, 0);\n",
            "    if (parsed > 0 && parsed <= 0xFFFFFFFFUL) return (uint32_t)parsed;\n",
            "  }\n",
            "  return 0;\n",
            "}\n",
            "static uint32_t oneios_default_sensor_id(NSString *modelDir, NSString *portType, uint8_t role) {\n",
            "  if (modelDir.length) {\n",
            "    NSDictionary *setup = [NSDictionary dictionaryWithContentsOfFile:\n",
            "        [modelDir stringByAppendingPathComponent:@\"CameraSetup.plist\"]];\n",
            "    NSDictionary *defaults = setup[@\"DefaultSensorIDs\"];\n",
            "    if ([defaults isKindOfClass:[NSDictionary class]]) {\n",
            "      uint32_t sid = oneios_parse_sensor_id(defaults[portType]);\n",
            "      if (sid) return sid;\n",
            "      if (role == ONEIOS_ROLE_FRONT) {\n",
            "        sid = oneios_parse_sensor_id(defaults[@\"PortTypeFrontSuperWide\"]);\n",
            "        if (sid) return sid;\n",
            "        sid = oneios_parse_sensor_id(defaults[@\"PortTypeFront\"]);\n",
            "        if (sid) return sid;\n",
            "      }\n",
            "    }\n",
            "  }\n",
            "  if (role == ONEIOS_ROLE_FRONT) return 0x0914u;\n",
            "  if (role == ONEIOS_ROLE_ULTRAWIDE) return 0x0972u;\n",
            "  if (role == ONEIOS_ROLE_TELE3 || role == ONEIOS_ROLE_TELE5) return 0x0973u;\n",
            "  return 0x0903u;\n",
            "}\n",
            "static NSDictionary *oneios_pick_stream_format(NSDictionary *formats, bool dedicated) {\n",
            "  if (![formats isKindOfClass:[NSDictionary class]] || formats.count == 0) return nil;\n",
            "  if (formats.count == 1) {\n",
            "    if (dedicated && oneios_named_movie_name([formats allKeys].firstObject)) return nil; // Named Video is never Photo fallback.\n",
            "    id only = [formats allValues].firstObject;\n",
            "    return oneios_stream_geometry_ok(only) ? (NSDictionary *)only : nil;\n",
            "  }\n",
            "  NSDictionary *best = nil;\n",
            "  long long bestArea = -1;\n",
            "  for (id key in [[formats allKeys] sortedArrayUsingSelector:@selector(compare:)]) {\n",
            "    if (dedicated && oneios_named_movie_name(key)) continue;\n",
            "    id cand = formats[key];\n",
            "    if (!oneios_stream_geometry_ok(cand)) continue;\n",
            "    NSDictionary *d = (NSDictionary *)cand;\n",
            "    int w = [d[@\"SensorWidth\"] intValue];\n",
            "    int h = [d[@\"SensorHeight\"] intValue];\n",
            "    if (w <= 0 || h <= 0 || w > 4096 || h > 3072) continue;\n",
            "    long long area = (long long)w * (long long)h;\n",
            "    if (!best || area > bestArea) {\n",
            "      best = d;\n",
            "      bestArea = area;\n",
            "    }\n",
            "  }\n",
            "  return best;\n",
            "}\n",
            "int ISPCaptureDeviceCreate(CFAllocatorRef alloc, CFTypeRef deviceID,\n",
            "                           CFTypeRef *out) {\n",
            "  (void)deviceID;\n",
            "  oneios_disable_ane_smartstyle();\n",
            "  oneios_disable_boot_shader_prewarm();\n",
            "  oneios_install_camera_control_hooks();\n",
            "  NSString *modelDir = nil;\n",
            "  NSDictionary *profile = oneios_load_camera_profile(&modelDir);\n",
            "  NSMutableArray *streams = [NSMutableArray array];\n",
            "  NSArray *devices = [profile isKindOfClass:[NSDictionary class]] ? profile[@\"AVCaptureDevices\"] : nil;\n",
            "  if (![devices isKindOfClass:[NSArray class]]) return -12780;\n",
            "  for (id d in devices) {\n",
            "    if (![d isKindOfClass:[NSDictionary class]]) continue;\n",
            "    id dedicatedVideo = d[@\"iDroidSeparateVideoTransport\"], role = d[@\"iDroidCameraRole\"];\n",
            "    if ([dedicatedVideo isKindOfClass:[NSNumber class]] && [dedicatedVideo boolValue] &&\n",
            "        [role isKindOfClass:[NSNumber class]] && [role unsignedIntValue] == ONEIOS_ROLE_WIDE) {\n",
            "      break;\n",
            "    }\n",
            "  }\n",
            "  NSMutableDictionary *lensByRole = [NSMutableDictionary dictionary];\n",
            "  struct OneIOSZoomInventory zoomInventory = {0};\n",
            "  for (NSDictionary *device in devices) {\n",
            "    if (![device isKindOfClass:[NSDictionary class]]) continue;\n",
            "    NSString *name = device[@\"uniqueName\"];\n",
            "    if (![name isKindOfClass:[NSString class]]) continue;\n",
            "    uint8_t role = 0;\n",
            "    NSString *defaultPort = @\"PortTypeBack\";\n",
            "    if ([name isEqualToString:@\"Back Camera\"]) {\n",
            "      role = ONEIOS_ROLE_WIDE;\n",
            "      defaultPort = @\"PortTypeBack\";\n",
            "    } else if ([name isEqualToString:@\"Front Camera\"] || [name isEqualToString:@\"Front Ultra Wide Camera\"]) {\n",
            "      role = ONEIOS_ROLE_FRONT;\n",
            "      defaultPort = @\"PortTypeFront\";\n",
            "    } else if ([name isEqualToString:@\"Back Ultra Wide Camera\"]) {\n",
            "      role = ONEIOS_ROLE_ULTRAWIDE;\n",
            "      defaultPort = @\"PortTypeBackSuperWide\";\n",
            "    } else if ([name isEqualToString:@\"Back Telephoto Camera\"]) {\n",
            "      role = ONEIOS_ROLE_TELE3;\n",
            "      defaultPort = @\"PortTypeBackTelephoto\";\n",
            "    } else {\n",
            "      continue;\n",
            "    }\n",
            "    if ([device[@\"iDroidCameraRole\"] isKindOfClass:[NSNumber class]]) {\n",
            "      int r = [(NSNumber *)device[@\"iDroidCameraRole\"] intValue];\n",
            "      if (r >= 1 && r <= 5) role = (uint8_t)r;\n",
            "    }\n",
            "    BOOL front = (role == ONEIOS_ROLE_FRONT);\n",
            "    NSDictionary *ms = [device[@\"MultiStream\"] isKindOfClass:[NSDictionary class]] ? device[@\"MultiStream\"] : nil;\n",
            "    NSDictionary *formats = [ms[@\"FigCaptureStreamFormats\"] isKindOfClass:[NSDictionary class]]\n",
            "        ? ms[@\"FigCaptureStreamFormats\"] : nil;\n",
            "    NSDictionary *df = ms[@\"AVCaptureDeviceFormats\"];\n",
            "    id photoPreset = [ms[@\"AVCaptureSessionPresets\"] isKindOfClass:[NSDictionary class]] ? ms[@\"AVCaptureSessionPresets\"][@\"AVCaptureSessionPresetPhoto\"] : nil;\n",
            "    id photoName = [photoPreset isKindOfClass:[NSDictionary class]] ? photoPreset[@\"DeviceFormat\"] : nil;\n",
            "    id photo = [df isKindOfClass:[NSDictionary class]] && [photoName isKindOfClass:[NSString class]] ? df[photoName] : nil;\n",
            "    id stillName = [photo isKindOfClass:[NSDictionary class]] ? photo[@\"CaptureStreamFormat\"] : nil;\n",
            "    NSDictionary *format = [stillName isKindOfClass:[NSString class]] ? formats[stillName] : nil;\n",
            "    // A 3840x2160 video can have more pixels than a physical lens' 4:3 still.\n",
            "    bool dedicated = [device[@\"iDroidSeparateVideoTransport\"] boolValue];\n",
            "    if (!oneios_stream_geometry_ok(format) || (dedicated && oneios_named_movie_name(stillName)))\n",
            "      format = oneios_pick_stream_format(formats, dedicated);\n",
            "    if (![format isKindOfClass:[NSDictionary class]]) continue;\n",
            "    CFTypeRef stream = NULL;\n",
            "    int err = CMDerivedObjectCreate(alloc, &stream_table, FigCaptureStreamGetClassID(), &stream);\n",
            "    if (err) return err;\n",
            "    struct StreamState *state = CMBaseObjectGetDerivedStorage(stream);\n",
            "    pthread_mutex_init(&state->lock, NULL);\n",
            "    pthread_cond_init(&state->done, NULL);\n",
            "    state->lockInit = true;\n",
            "    state->width = [format[@\"SensorWidth\"] intValue];\n",
            "    state->height = [format[@\"SensorHeight\"] intValue];\n",
            "    state->videoWidth = state->width > 1920 ? 1920 : state->width;\n",
            "    state->videoHeight = state->height > 1080 ? 1080 : state->height;\n",
            "    state->front = front;\n",
            "    state->role = role;\n",
            "    state->physicalRole = role;\n",
            "    state->separateVideoTransport = dedicated;\n",
            "    uint8_t hiresMask = oneios_photo_hires_mask(profile[@\"iDroidQualifiedPhotoStillSizes\"]);\n",
            "    uint8_t localHires = oneios_photo_hires_mask(device[@\"iDroidQualifiedPhotoStillSizes\"]);\n",
            "    state->photoHiresMask = dedicated && !front && !(localHires & ~hiresMask) ? localHires & (role==ONEIOS_ROLE_WIDE ? 3 : 1) : 0;\n",
            "    state->photoDefaultHires = (state->photoHiresMask & 1) && oneios_photo_default_hires(profile[@\"iDroidDefaultPhotoStillSize\"]);\n",
            "    if ((state->photoHiresMask&2) && !oneios_photo48_backing(formats[@\"8064x6048\"],df)) state->photoHiresMask &= ~2u;\n",
            "    if (state->photoHiresMask&2) os_log(OS_LOG_DEFAULT, \"oneios-camera-photo-native48-v2 role=%{public}u\",role);\n",
            "    if (state->photoDefaultHires) os_log(OS_LOG_DEFAULT, \"oneios-camera-photo-hires-v2 oneios-camera-photo-canonical-v1 role=%{public}u\",role);\n",
            "    if (state->photoHiresMask) os_log(OS_LOG_DEFAULT, \"oneios-camera-photo-hires-v1 qualified mask=%{public}u\", state->photoHiresMask);\n",
            "    uint16_t privateModes = oneios_private_movie_mask(profile[@\"iDroidExperimentalPrivateLogicalVideoModes\"]);\n",
            "    uint16_t localModes = oneios_private_movie_mask(device[@\"iDroidExperimentalPrivateLogicalVideoModes\"]);\n",
            "    state->privateLogicalModes = !front && dedicated && privateModes==localModes ? privateModes : 0;\n",
            "    if (state->privateLogicalModes) os_log(OS_LOG_DEFAULT, \"oneios-camera-private-video-v1 oneios-camera-private-video-24-v1 experimental logical modes=%{public}x role=%{public}d\", state->privateLogicalModes,role);\n",
            "    state->focusSensor = [device[@\"hasAutoFocus\"] boolValue];\n",
            "    id lens = device[@\"iDroidLensProperties\"];\n",
            "    if ([lens isKindOfClass:[NSDictionary class]]) lensByRole[@(role)] = lens;\n",
            "    id tele5 = device[@\"iDroidTele5LensProperties\"];\n",
            "    if (role == ONEIOS_ROLE_TELE3 && [tele5 isKindOfClass:[NSDictionary class]])\n",
            "      lensByRole[@(ONEIOS_ROLE_TELE5)] = tele5;\n",
            "    oneios_add_physical_route(&zoomInventory, role, device[@\"iDroidVideoModesByRole\"]);\n",
            "    if (role == ONEIOS_ROLE_TELE3 && [tele5 isKindOfClass:[NSDictionary class]])\n",
            "      oneios_add_physical_route(&zoomInventory, ONEIOS_ROLE_TELE5, device[@\"iDroidVideoModesByRole\"]);\n",
            "    state->streamObject = stream;\n",
            "    state->zoomFactor = 1.0f;\n",
            "    NSString *port = [device[@\"iDroidPortType\"] isKindOfClass:[NSString class]]\n",
            "        ? device[@\"iDroidPortType\"]\n",
            "        : defaultPort;\n",
            "    state->portType = [port copy];\n",
            "    state->uniqueID = [name copy];\n",
            "    state->sensorID = oneios_default_sensor_id(modelDir, state->portType, role);\n",
            "    state->properties = [device[@\"iDroidLensProperties\"] isKindOfClass:[NSDictionary class]]\n",
            "        ? [device[@\"iDroidLensProperties\"] mutableCopy] : [[NSMutableDictionary alloc] init];\n",
            "    id standbyDeclarations = (oneios_is_standby_constituent(role) || state->privateLogicalModes) ? device[@\"iDroidStandbyVideoModes\"] : nil;\n",
            "    // Dormant 48MP Fig shapes have permission only on the complete qualified rear inventory.\n",
            "    if (oneios_photo48_standby_backing(formats[@\"8064x6048\"],df) &&\n",
            "        (hiresMask!=3 || localHires!=1 || !oneios_is_standby_constituent(role) || !dedicated)) {\n",
            "      NSMutableDictionary *filtered=[[formats mutableCopy] autorelease]; [filtered removeObjectForKey:@\"8064x6048\"]; formats=filtered;\n",
            "    }\n",
            "    state->supportedFormats = [oneios_supported_formats(formats, ms[@\"AVCaptureDeviceFormats\"],\n",
            "        ms[@\"AVCaptureSessionPresets\"], state->width, state->height, state->separateVideoTransport, &state->videoFormatNames,\n",
            "        &state->fallbackVideoWidth, &state->fallbackVideoHeight, &state->fallbackVideoFPS,\n",
            "        standbyDeclarations, &state->standbyVideoModes,state->privateLogicalModes) retain];\n",
            "    if (state->photoDefaultHires && !oneios_photo24_backing(@\"4000x3000\",formats[@\"4000x3000\"],df)) { CFRelease(stream); return -12784; }\n",
            "    if (state->standbyVideoModes) os_log(OS_LOG_DEFAULT, \"oneios-camera-standby-video-v1 role=%{public}u graph-mask=%{public}x\", role, state->standbyVideoModes);\n",
            "    BOOL initialized = NO;\n",
            "    if (state->supportedFormats.count > 0) {\n",
            "      pthread_mutex_lock(&state->lock);\n",
            "      int initialIndex = oneios_initial_mode_index(state->supportedFormats, state->videoFormatNames, stillName, state->separateVideoTransport, state->standbyVideoModes);\n",
            "      if (initialIndex >= 0) initialized = oneios_select_format_locked(state, initialIndex, NULL);\n",
            "      pthread_mutex_unlock(&state->lock);\n",
            "    }\n",
            "    // A malformed graph-only profile with no valid initial format cannot\n",
            "    // fall through to the legacy geometry as though it were Photo.\n",
            "    if ((state->separateVideoTransport || standbyDeclarations) && !initialized) { CFRelease(stream); return -12784; }\n",
            "    [streams addObject:(id)stream];\n",
            "    CFRelease(stream);\n",
            "  }"
        ),
        "ISPCaptureDeviceCreate",
    )?;
    out = replace_once(
        &out,
        concat!(
            "  int err = CMDerivedObjectCreate(alloc, &dev_table, FigCaptureDeviceGetClassID(), out);\n",
            "  if (!err)\n",
            "    *(CFArrayRef *)CMBaseObjectGetDerivedStorage(*out) = CFArrayCreateCopy(alloc, (CFArrayRef)streams);"
        ),
        concat!(
            "  int err = CMDerivedObjectCreate(alloc, &dev_table, FigCaptureDeviceGetClassID(), out);\n",
            "  if (!err) {\n",
            "    struct DeviceStorage *ds = CMBaseObjectGetDerivedStorage(*out);\n",
            "    ds->streams = CFArrayCreateCopy(alloc, (CFArrayRef)streams);\n",
            "    NSMutableDictionary *byPort = [NSMutableDictionary dictionary];\n",
            "    for (id s in streams) {\n",
            "      struct StreamState *ss = CMBaseObjectGetDerivedStorage((CFTypeRef)s);\n",
            "      if (ss) {\n",
            "        ss->lensByRole = [lensByRole copy];\n",
            "        ss->zoomInventory = zoomInventory;\n",
            "        ss->zoomVideoMode = oneios_named_tuple(ss->supportedFormats, ss->videoFormatNames, ss->formatIndex);\n",
            "      }\n",
            "      if (ss && !ss->front && ss->portType) byPort[ss->portType] = s;\n",
            "    }\n",
            "    NSMutableArray *groups = [NSMutableArray array];\n",
            "    // V54 requests dual, dual-wide and triple separately, each with its own zoom origin.\n",
            "    for (NSDictionary *device in devices) {\n",
            "      if (![device isKindOfClass:[NSDictionary class]]) continue;\n",
            "      NSDictionary *zoom = device[@\"synchronizedStreamsClientBaseZoomFactorsByPortType\"];\n",
            "      if (![zoom isKindOfClass:[NSDictionary class]] || zoom.count < 2 || !zoom[@\"PortTypeBack\"]) continue;\n",
            "      NSMutableArray *rearStreams = [NSMutableArray array];\n",
            "      for (NSString *port in @[@\"PortTypeBack\", @\"PortTypeBackSuperWide\", @\"PortTypeBackTelephoto\"]) {\n",
            "        if (zoom[port] && byPort[port]) [rearStreams addObject:byPort[port]];\n",
            "      }\n",
            "      if (rearStreams.count != zoom.count) continue;\n",
            "      CFTypeRef sgObj = NULL;\n",
            "      if (CMDerivedObjectCreate(alloc, &sync_group_table, FigCaptureSynchronizedStreamsGroupGetClassID(), &sgObj) == 0 && sgObj) {\n",
            "        struct SyncGroupState *sg = CMBaseObjectGetDerivedStorage(sgObj);\n",
            "        sg->streams = CFArrayCreateCopy(alloc, (CFArrayRef)rearStreams);\n",
            "        sg->masterStream = CFRetain((CFTypeRef)byPort[@\"PortTypeBack\"]);\n",
            "        sg->props = [[NSMutableDictionary alloc] init];\n",
            "        sg->props[@\"BaseZoomFactorsByPortType\"] = zoom;\n",
            "        uint8_t members = 0;\n",
            "        for (id rear in rearStreams) {\n",
            "          struct StreamState *ss = CMBaseObjectGetDerivedStorage((CFTypeRef)rear);\n",
            "          if (!ss) continue;\n",
            "          members |= oneios_role_bit(ss->physicalRole);\n",
            "          if (ss->physicalRole == ONEIOS_ROLE_TELE3 && oneios_optical_base(&zoomInventory, ONEIOS_ROLE_TELE5) > 0)\n",
            "            members |= oneios_role_bit(ONEIOS_ROLE_TELE5);\n",
            "        }\n",
            "        sg->props[@\"OneIOSPhysicalRoles\"] = @(members);\n",
            "        // 24B156 copySynchronizedStreamsGroupForStreams:error: tests only firstObject.\n",
            "        // V54 lists dual before triple. A wide-first request would always hit wide + tele,\n",
            "        // whose member checks then reject every ultra-wide stream. Publish the superset first.\n",
            "        if (rearStreams.count == 3) [groups insertObject:(id)sgObj atIndex:0];\n",
            "        else [groups addObject:(id)sgObj];\n",
            "        CFRelease(sgObj);\n",
            "      }\n",
            "    }\n",
            "    ds->syncGroups = CFArrayCreateCopy(alloc, (CFArrayRef)groups);\n",
            "  }"
        ),
        "ISPCaptureDeviceCreate DeviceStorage and syncGroups",
    )?;
    out = out.replace("return -12780;", "return oneios_fail_12780(__LINE__, __func__);");
    out = replace_once(
        &out,
        "#import <os/log.h>",
        "#import <os/log.h>\nstatic int oneios_fail_12780(int line, const char *func) {\n  os_log(OS_LOG_DEFAULT, \"oneios-fail: -12780 at %{public}s:%{public}d\", func, line);\n  return -12780;\n}",
        "provider -12780 trace helper",
    )?;
    out = out.replace(
        "static int stream_copy(CFTypeRef o, CFStringRef k, CFAllocatorRef a,\n                       CFTypeRef *out) {",
        "static int oneios_stream_copy_impl(CFTypeRef o, CFStringRef k, CFAllocatorRef a,\n                       CFTypeRef *out) {",
    );
    out = out.replace(
        "static int set(CFTypeRef o, CFStringRef k, CFTypeRef v) {",
        "static int oneios_set_impl(CFTypeRef o, CFStringRef k, CFTypeRef v) {",
    );
    out = replace_once(
        &out,
        "static int oneios_set_impl(CFTypeRef o, CFStringRef k, CFTypeRef v) {",
        concat!(
            "static int stream_copy(CFTypeRef o, CFStringRef k, CFAllocatorRef a, CFTypeRef *out) {\n",
            "  static unsigned traceCount, formatListCount, configKeysCount;\n",
            "  int err = oneios_stream_copy_impl(o, k, a, out);\n",
            "  if (__atomic_fetch_add(&traceCount, 1u, __ATOMIC_RELAXED) < 2000u)\n",
            "    os_log(OS_LOG_DEFAULT, \"oneios-trace: copy %{public}@ -> %{public}d nonnull=%{public}d\", k ? (NSString *)k : @\"(null)\", err, out && *out ? 1 : 0);\n",
            "  if (err == 0 && k && CFEqual(k, CFSTR(\"VideoOutputConfigurations\")) && out && *out &&\n",
            "      [*out isKindOfClass:[NSDictionary class]] &&\n",
            "      __atomic_fetch_add(&configKeysCount, 1u, __ATOMIC_RELAXED) < 20u) {\n",
            "    NSArray *keys = [[(NSDictionary *)*out allKeys] sortedArrayUsingSelector:@selector(compare:)];\n",
            "    os_log(OS_LOG_DEFAULT, \"oneios-out: config keys %{public}@\", keys);\n",
            "  }\n",
            "  if (err == 0 && out && *out && k && CFEqual(k, CFSTR(\"SupportedFormatsArray\")) &&\n",
            "      __atomic_fetch_add(&formatListCount, 1u, __ATOMIC_RELAXED) < 12u) {\n",
            "    struct StreamState *st = o ? CMBaseObjectGetDerivedStorage(o) : NULL;\n",
            "    NSArray *fmts = (NSArray *)*out;\n",
            "    os_log(OS_LOG_DEFAULT, \"oneios-fmt: role=%{public}u count=%{public}lu\", st ? (unsigned)st->role : 0u, (unsigned long)fmts.count);\n",
            "    for (NSUInteger i = 0; i < fmts.count && i < 12; ++i) {\n",
            "      NSDictionary *f = [fmts[i] isKindOfClass:[NSDictionary class]] ? fmts[i] : nil;\n",
            "      id primary = [f[@\"SupportedOutputs\"] isKindOfClass:[NSDictionary class]] ? f[@\"SupportedOutputs\"][@\"PrimaryScaler\"] : nil;\n",
            "      os_log(OS_LOG_DEFAULT, \"oneios-fmt: role=%{public}u idx=%{public}lu name=%{public}@ sensor=%{public}@x%{public}@ maxfps=%{public}@ primary=%{public}@\", st ? (unsigned)st->role : 0u, (unsigned long)i, f[@\"FormatName\"], f[@\"SensorWidth\"], f[@\"SensorHeight\"], f[@\"VideoMaxFrameRate\"], primary);\n",
            "    }\n",
            "  }\n",
            "  return err;\n",
            "}\n",
            "static int oneios_set_impl(CFTypeRef o, CFStringRef k, CFTypeRef v) {"
        ),
        "provider stream_copy trace wrapper",
    )?;
    out = replace_once(
        &out,
        "static int stop_stream(CFTypeRef stream) {",
        concat!(
            "static int set(CFTypeRef o, CFStringRef k, CFTypeRef v) {\n",
            "  static unsigned traceCount;\n",
            "  int err = oneios_set_impl(o, k, v);\n",
            "  if (__atomic_fetch_add(&traceCount, 1u, __ATOMIC_RELAXED) < 2000u)\n",
            "    os_log(OS_LOG_DEFAULT, \"oneios-trace: set %{public}@ -> %{public}d\", k ? (NSString *)k : @\"(null)\", err);\n",
            "  if (err == 0 && k && CFEqual(k, CFSTR(\"FormatIndex\"))) {\n",
            "    struct StreamState *st = o ? CMBaseObjectGetDerivedStorage(o) : NULL;\n",
            "    if (st && st->lockInit) {\n",
            "      pthread_mutex_lock(&st->lock);\n",
            "      os_log(OS_LOG_DEFAULT, \"oneios-fmt: selected role=%{public}u index=%{public}d dims=%{public}dx%{public}d fps=%{public}d videoNames=%{public}@ name=%{public}@\", (unsigned)st->role, st->formatIndex, st->videoWidth, st->videoHeight, st->videoFPS, st->videoFormatNames, oneios_selected_photo_format_locked(st)[@\"FormatName\"]);\n",
            "      pthread_mutex_unlock(&st->lock);\n",
            "    }\n",
            "  }\n",
            "  if (err == 0 && k && v && CFEqual(k, CFSTR(\"VideoOutputHandlers\")) && [v isKindOfClass:[NSDictionary class]]) {\n",
            "    static unsigned handlerKeysCount;\n",
            "    if (__atomic_fetch_add(&handlerKeysCount, 1u, __ATOMIC_RELAXED) < 20u) {\n",
            "      struct StreamState *st = o ? CMBaseObjectGetDerivedStorage(o) : NULL;\n",
            "      NSArray *keys = [[(NSDictionary *)v allKeys] sortedArrayUsingSelector:@selector(compare:)];\n",
            "      os_log(OS_LOG_DEFAULT, \"oneios-out: role=%{public}u handlers %{public}@\", st ? (unsigned)st->role : 0u, keys);\n",
            "    }\n",
            "  }\n",
            "  return err;\n",
            "}\n",
            "static int stop_stream(CFTypeRef stream) {"
        ),
        "provider set trace wrapper",
    )?;
    out = out.replace(
        "static int sync_group_copy(CFTypeRef o, CFStringRef k, CFAllocatorRef a, CFTypeRef *out) {",
        "static int oneios_sync_group_copy_impl(CFTypeRef o, CFStringRef k, CFAllocatorRef a, CFTypeRef *out) {",
    );
    out = out.replace(
        "static int sync_group_set(CFTypeRef o, CFStringRef k, CFTypeRef v) {",
        "static int oneios_sync_group_set_impl(CFTypeRef o, CFStringRef k, CFTypeRef v) {",
    );
    out = out.replace(
        "static int device_copy(CFTypeRef o, CFStringRef k, CFAllocatorRef a,\n                       CFTypeRef *out) {",
        "static int oneios_device_copy_impl(CFTypeRef o, CFStringRef k, CFAllocatorRef a,\n                       CFTypeRef *out) {",
    );
    out = replace_once(
        &out,
        "static int oneios_sync_group_copy_impl(CFTypeRef o, CFStringRef k, CFAllocatorRef a, CFTypeRef *out) {",
        concat!(
            "static int oneios_sync_group_copy_impl(CFTypeRef o, CFStringRef k, CFAllocatorRef a, CFTypeRef *out);\n",
            "static int sync_group_copy(CFTypeRef o, CFStringRef k, CFAllocatorRef a, CFTypeRef *out) {\n",
            "  static unsigned traceCount;\n",
            "  int err = oneios_sync_group_copy_impl(o, k, a, out);\n",
            "  if (__atomic_fetch_add(&traceCount, 1u, __ATOMIC_RELAXED) < 2000u)\n",
            "    os_log(OS_LOG_DEFAULT, \"oneios-trace: syncCopy %{public}@ -> %{public}d nonnull=%{public}d\", k ? (NSString *)k : @\"(null)\", err, out && *out ? 1 : 0);\n",
            "  return err;\n",
            "}\n",
            "static int oneios_sync_group_set_impl(CFTypeRef o, CFStringRef k, CFTypeRef v);\n",
            "static int sync_group_set(CFTypeRef o, CFStringRef k, CFTypeRef v) {\n",
            "  static unsigned traceCount;\n",
            "  int err = oneios_sync_group_set_impl(o, k, v);\n",
            "  if (__atomic_fetch_add(&traceCount, 1u, __ATOMIC_RELAXED) < 2000u)\n",
            "    os_log(OS_LOG_DEFAULT, \"oneios-trace: syncSet %{public}@ -> %{public}d\", k ? (NSString *)k : @\"(null)\", err);\n",
            "  return err;\n",
            "}\n",
            "static int oneios_sync_group_copy_impl(CFTypeRef o, CFStringRef k, CFAllocatorRef a, CFTypeRef *out) {"
        ),
        "provider sync group trace wrappers",
    )?;
    out = replace_once(
        &out,
        "static int oneios_device_copy_impl(CFTypeRef o, CFStringRef k, CFAllocatorRef a,\n                       CFTypeRef *out) {",
        concat!(
            "static int oneios_device_copy_impl(CFTypeRef o, CFStringRef k, CFAllocatorRef a,\n                       CFTypeRef *out);\n",
            "static int device_copy(CFTypeRef o, CFStringRef k, CFAllocatorRef a, CFTypeRef *out) {\n",
            "  static unsigned traceCount;\n",
            "  int err = oneios_device_copy_impl(o, k, a, out);\n",
            "  if (__atomic_fetch_add(&traceCount, 1u, __ATOMIC_RELAXED) < 2000u)\n",
            "    os_log(OS_LOG_DEFAULT, \"oneios-trace: devCopy %{public}@ -> %{public}d nonnull=%{public}d\", k ? (NSString *)k : @\"(null)\", err, out && *out ? 1 : 0);\n",
            "  return err;\n",
            "}\n",
            "static int oneios_device_copy_impl(CFTypeRef o, CFStringRef k, CFAllocatorRef a,\n                       CFTypeRef *out) {"
        ),
        "provider device copy trace wrapper",
    )?;
    out = replace_once(
        &out,
        "    CFTypeRef master = (CFTypeRef)selected;\n    struct StreamState *ms = CMBaseObjectGetDerivedStorage(master);",
        concat!(
            "    CFTypeRef master = (CFTypeRef)selected;\n",
            "    struct StreamState *ms = CMBaseObjectGetDerivedStorage(master);\n",
            "    {\n",
            "      struct StreamState *act = g_oneios_active_stream;\n",
            "      os_log(OS_LOG_DEFAULT, \"oneios-sync: key=%{public}@ activeCount=%{public}lu selectedRole=%{public}u activeRole=%{public}u activePumping=%{public}d\", key, (unsigned long)[(NSArray *)sg->props[@\"ActiveStreams\"] count], ms ? (unsigned)ms->role : 0u, act ? (unsigned)act->role : 0u, act && act->pumping);\n",
            "      for (id m in members) {\n",
            "        struct StreamState *p = CMBaseObjectGetDerivedStorage((CFTypeRef)m);\n",
            "        if (p) os_log(OS_LOG_DEFAULT, \"oneios-sync: member role=%{public}u phys=%{public}u standby=%{public}d control=%{public}d\", (unsigned)p->role, (unsigned)p->physicalRole, p->standbyPort, p->control);\n",
            "      }\n",
            "    }"
        ),
        "provider sync primary trace",
    )?;
    // Diagnostics must never break a provider that lacks this exact function.
    out = out.replace(
        "static int start_stream(CFTypeRef stream) {",
        concat!(
            "static int oneios_start_stream_impl(CFTypeRef stream);\n",
            "static int start_stream(CFTypeRef stream) {\n",
            "  struct StreamState *st = CMBaseObjectGetDerivedStorage(stream);\n",
            "  os_log(OS_LOG_DEFAULT, \"oneios-start: enter role=%{public}u control=%{public}d pumping=%{public}d standby=%{public}d pending=%{public}d front=%{public}d\", st ? (unsigned)st->role : 0u, st ? st->control : 0, st && st->pumping, st && st->standbyPort, st && st->formatRestartPending, st && st->front);\n",
            "  int err = oneios_start_stream_impl(stream);\n",
            "  os_log(OS_LOG_DEFAULT, \"oneios-start: return role=%{public}u err=%{public}d control=%{public}d pumping=%{public}d pending=%{public}d\", st ? (unsigned)st->role : 0u, err, st ? st->control : 0, st && st->pumping, st && st->formatRestartPending);\n",
            "  return err;\n",
            "}\n",
            "static int oneios_start_stream_impl(CFTypeRef stream) {"
        ),
    );
    out = out.replace(
        "static void pump(CFTypeRef stream, int fd, uint64_t session, NSArray *outputs, CFStringRef port) {",
        concat!(
            "static void pump(CFTypeRef stream, int fd, uint64_t session, NSArray *outputs, CFStringRef port) {\n",
            "  { struct StreamState *st = CMBaseObjectGetDerivedStorage(stream);\n",
            "    os_log(OS_LOG_DEFAULT, \"oneios-start: pump enter role=%{public}u outputs=%{public}lu front=%{public}d\", st ? (unsigned)st->role : 0u, (unsigned long)outputs.count, st && st->front); }\n"
        ),
    );
    out = replace_once(
        &out,
        "  if (CFEqual(k, CFSTR(\"VideoOutputConfigurations\"))) {",
        concat!(
            "  if (CFEqual(k, CFSTR(\"SensorRawOutputBufferPoolRequirements\")) ||\n",
            "      CFEqual(k, CFSTR(\"ActiveNondisruptiveSwitchingFormatsSensorRawOutputBufferPoolRequirements\"))) {\n",
            "    int rw = state->width > 0 ? state->width : 4000;\n",
            "    int rh = state->height > 0 ? state->height : 3000;\n",
            "    *out = CFRetain((CFTypeRef) @{\n",
            "      @\"MinimumBufferCount\" : @3,\n",
            "      @\"Width\" : @(rw), @\"Height\" : @(rh),\n",
            "      @\"BytesPerRowAlignment\" : @64,\n",
            "      @\"PlaneAlignment\" : @64,\n",
            "      @\"PixelFormatType\" : @0x62766338,\n",
            "      @\"IOSurfaceProperties\" : @{}\n",
            "    });\n",
            "    return 0;\n",
            "  }\n",
            "  if (CFEqual(k, CFSTR(\"VideoOutputConfigurations\"))) {"
        ),
        "provider raw pool requirements",
    )?;
    for (old, new) in [
        (
            "@{@\"PrimaryScaler\" : empty, @\"StillImage\" : empty}",
            concat!(
                "@{@\"PrimaryScaler\" : empty, @\"SecondaryScaler\" : empty, @\"IntermediateTap\" : empty, @\"Depth\" : empty, ",
                "@\"StillImage\" : empty, @\"StillImageRaw\" : empty, @\"Raw\" : empty, @\"StillImageQuadra\" : empty, ",
                "@\"StillImageIntermediateTap\" : empty, @\"HueMap\" : empty, @\"FrontEndPyramidScale0\" : empty, ",
                "@\"FrontEndPyramidScale1\" : empty, @\"SecureSurfaces\" : empty}"
            ),
        ),
        (
            "@{@\"PrimaryScaler\" : prevConfig, @\"StillImage\" : stillConfig}",
            concat!(
                "@{@\"PrimaryScaler\" : prevConfig, @\"SecondaryScaler\" : prevConfig, @\"IntermediateTap\" : prevConfig, @\"Depth\" : prevConfig, ",
                "@\"StillImage\" : stillConfig, @\"StillImageRaw\" : stillConfig, @\"Raw\" : prevConfig, @\"StillImageQuadra\" : stillConfig, ",
                "@\"StillImageIntermediateTap\" : stillConfig, @\"HueMap\" : prevConfig, @\"FrontEndPyramidScale0\" : prevConfig, ",
                "@\"FrontEndPyramidScale1\" : prevConfig, @\"SecureSurfaces\" : prevConfig}"
            ),
        ),
        (
            "@{@\"PrimaryScaler\" : prevOut, @\"StillImage\" : stillOut}",
            concat!(
                "@{@\"PrimaryScaler\" : prevOut, @\"SecondaryScaler\" : prevOut, @\"IntermediateTap\" : prevOut, @\"Depth\" : prevOut, ",
                "@\"StillImage\" : stillOut, @\"StillImageRaw\" : stillOut, @\"Raw\" : prevOut, @\"StillImageQuadra\" : stillOut, ",
                "@\"StillImageIntermediateTap\" : stillOut, @\"HueMap\" : prevOut, @\"FrontEndPyramidScale0\" : prevOut, ",
                "@\"FrontEndPyramidScale1\" : prevOut, @\"SecureSurfaces\" : prevOut}"
            ),
        ),
        (
            "for (NSString *key in @[@\"PrimaryScaler\", @\"StillImage\"])",
            concat!(
                "for (NSString *key in @[@\"PrimaryScaler\", @\"SecondaryScaler\", @\"IntermediateTap\", @\"Depth\", ",
                "@\"StillImage\", @\"StillImageRaw\", @\"Raw\", @\"StillImageQuadra\", @\"StillImageIntermediateTap\", ",
                "@\"HueMap\", @\"FrontEndPyramidScale0\", @\"FrontEndPyramidScale1\", @\"SecureSurfaces\"])"
            ),
        ),
        (
            "NSDictionary *base = [key isEqualToString:@\"StillImage\"] ? stillConfig : prevConfig;",
            "BOOL stillKey = [key isEqualToString:@\"StillImage\"] || [key isEqualToString:@\"StillImageRaw\"] || [key isEqualToString:@\"StillImageQuadra\"] || [key isEqualToString:@\"StillImageIntermediateTap\"]; NSDictionary *base = stillKey ? stillConfig : prevConfig;",
        ),
    ] {
        out = out.replace(old, new);
    }
    restrict_camera_sample_handlers(&out)
}

/// Passive format and pool dictionaries (e.g. StillImageRaw, Depth) are needed
/// by Fig to negotiate a graph, but must never see a processed NV12 sample.
/// The pinned iDroid iterates the enabled dictionary, not the older static list.
/// Restrict the actual callback enumeration, not the capability readback.
fn restrict_camera_sample_handlers(src: &str) -> Result<String> {
    const ANCHOR: &str = "static NSArray *stream_outputs(";
    const DYNAMIC: &str = "for (NSString *name in enabled)";
    const OLD: &str = r#"for (NSString *name in @[ @"PrimaryScaler", @"StillImage" ])"#;
    const ACTIVE: &str =
        r#"for (NSString *name in @[ @"PrimaryScaler", @"SecondaryScaler", @"IntermediateTap", @"StillImage" ])"#;
    let (before, function_and_tail) = src.split_once(ANCHOR).ok_or("camera output router not found")?;
    let (body, after) = function_and_tail.split_once("\n}").ok_or("camera output router end not found")?;
    let selector = match (body.contains(DYNAMIC), body.contains(OLD)) {
        (true, false) => DYNAMIC,
        (false, true) => OLD,
        _ => return Err("unknown or ambiguous camera sample handler enumeration".into()),
    };
    let body = replace_once(body, selector, ACTIVE, "negotiated processed camera outputs")?;
    let body = replace_once(
        &body,
        "    *hasStill |= still;",
        "    if (still && !oneios_still_pool_allows_nv12((CVPixelBufferPoolRef)pool)) continue;\n    *hasStill |= still;",
        "processed still pool before shutter admission",
    )?;
    let field = r#"@"StillImage" : @(still), @"Preview" : @(preview)"#;
    let body = if body.contains(field) {
        replace_once(
            &body,
            field,
            r#"@"StillImage" : @(still), @"Preview" : @(preview), @"OneIOSOutputName" : name"#,
            "camera typed output identity",
        )?
    } else {
        body
    };
    Ok(format!("{before}{ANCHOR}{body}\n}}{after}"))
}

// The HAL hands WriteMix the native, packed stream. A zero-length SOCK_SEQPACKET
// record looks like EOF to the reader. Only EINTR permits a retry without risking
// duplicate PCM, and the real-time callback must never wait for space.
fn patch_audio_driver(source: &str) -> Result<String> {
    let source = replace_once(
        source,
        "static int gSpeaker = -1;",
        r#"static void mic_open_failed(const char *endpoint, int error) {
  os_log(gLog, "device 'DigitalMic': %{public}s endpoint open failed (errno %d)", endpoint, error);
}
static bool speaker_record(int fd, const void *data, size_t size) {
  if (!data || !size || fd < 0) return false;
  ssize_t n = write(fd, data, size);
  if (n < 0 && errno == EINTR) n = write(fd, data, size);
  return n == (ssize_t)size;
}
static int gSpeaker = -1;"#,
        "speaker descriptor",
    )?;
    // Report which endpoint failed without recording audio content or exposing
    // microphone access to other processes.
    let source = replace_once(
        &source,
        r#"  gMic = open("/dev/idroid-mic-pcm", O_RDONLY | O_NONBLOCK | O_CLOEXEC);
  if (gMic >= 0) {
    gDemand = open("/dev/idroid-mic-demand", O_RDWR | O_NONBLOCK | O_CLOEXEC);
    if (gDemand < 0) {
      close(gMic);
      gMic = -1;
    }
  }"#,
        r#"  gMic = open("/dev/idroid-mic-pcm", O_RDONLY | O_NONBLOCK | O_CLOEXEC);
  if (gMic < 0) {
    mic_open_failed("PCM", errno);
  } else {
    gDemand = open("/dev/idroid-mic-demand", O_RDWR | O_NONBLOCK | O_CLOEXEC);
    if (gDemand < 0) {
      const int error = errno;
      close(gMic);
      gMic = -1;
      mic_open_failed("demand", error);
    }
  }
  os_log(gLog, "device 'DigitalMic': %{public}s",
         mic_available() ? "input ready for publication (device 7, stream 6)" : "input not published");"#,
        "microphone endpoints",
    )?;
    let source = replace_once(
        &source,
        "if (gSpeaker >= 0) write(gSpeaker, format, sizeof format);",
        "if (gSpeaker >= 0 && !speaker_record(gSpeaker, format, sizeof format)) { close(gSpeaker); gSpeaker = -1; }",
        "speaker IDAU",
    )?;
    let source = replace_once(
        &source,
        "write(gSpeaker, mainBuffer, (size_t)frames * gSpeakerFormat.mBytesPerFrame);",
        "speaker_record(gSpeaker, mainBuffer, (size_t)frames * gSpeakerFormat.mBytesPerFrame);",
        "speaker WriteMix",
    )?;
    // Upstream's iPhone stream is Float32 (iDroid #3446). The AAudio path takes 16-bit PCM and plays nothing else, so
    // the stream and the IDAU header stay 16-bit.
    let source = replace_once(
        &source,
        "  gSpeakerFormat = kFormat;",
        "  gSpeakerFormat = kStereoFormat;",
        "speaker sample width",
    )?;
    let source = replace_once(
        &source,
        "f->mBitsPerChannel == own->mBitsPerChannel;",
        r#"f->mBitsPerChannel == own->mBitsPerChannel &&
                  (object != kObjStream || (f->mBytesPerFrame == own->mBytesPerFrame &&
                                            f->mFramesPerPacket == own->mFramesPerPacket &&
                                            f->mBytesPerPacket == own->mBytesPerPacket));"#,
        "speaker packed PCM stride",
    )?;
    // CoreAudio uses the seed to detect a new timeline. Like the hosted engine,
    // each device starts a generation only on the transition from zero clients.
    let source = replace_once(
        &source,
        "static Float64 gHostTicksPerFrame;",
        r#"static Float64 gHostTicksPerFrame;
static UInt64 gClockSeed[kDeviceCount];        // guarded by gLock
static UInt64 gStoppedHostTime[kDeviceCount];  // final client's stop, guarded by gLock"#,
        "audio clock state",
    )?;
    let source = replace_once(
        &source,
        "gAnchorHostTime[i] = mach_absolute_time();",
        "gAnchorHostTime[i] = mach_absolute_time();\n    ++gClockSeed[i];",
        "audio clock start",
    )?;
    // A timestamp requested while stopped covers the last complete period at
    // StopIO, including periods that elapsed after the final active query.
    let source = replace_once(
        &source,
        "if (gIOClients[i]) --gIOClients[i];",
        "if (gIOClients[i] && --gIOClients[i] == 0) gStoppedHostTime[i] = mach_absolute_time();",
        "audio clock stop",
    )?;
    let source = replace_once(
        &source,
        "UInt64 now = mach_absolute_time();",
        "UInt64 now = gIOClients[i] ? mach_absolute_time() : gStoppedHostTime[i];",
        "audio clock observation",
    )?;
    replace_once(&source, "*outSeed = 1;", "*outSeed = gClockSeed[i];", "audio clock seed")
}

/// `DigitalMic`'s input volume: the samples' gain and the scalar/decibel conversions. C of its own, so that the host
/// tests can compile it without Apple's headers.
const MIC_GAIN_C: &str = r#"
// OneiOS: DigitalMic's input volume. VirtualAudio reads the input scope's volume range when a device appears
// ("Device Mic does not support hardware volume range property [inpt/0]") and drops the controls of one without,
// so nothing ever starts its IO. 0 dB is unity: a guest that never sets it changes nothing.
#define kMicMinDB (-64.0f)
static _Atomic float gMicScalar = 1.0f;

static float mic_clamp(float s) { return s > 0.0f ? (s < 1.0f ? s : 1.0f) : 0.0f; }
static float mic_db(float s) { return kMicMinDB * (1.0f - mic_clamp(s)); }
static float mic_scalar(float db) { return mic_clamp(1.0f - db / kMicMinDB); }
static void mic_gain(int16_t* pcm, size_t samples) {
  const float s = atomic_load_explicit(&gMicScalar, memory_order_relaxed);
  if (s >= 1.0f) return;
  const float gain = s <= 0.0f ? 0.0f : powf(10.0f, mic_db(s) / 20.0f);
  for (size_t i = 0; i < samples; ++i) pcm[i] = (int16_t)((float)pcm[i] * gain);
}
"#;

/// `DigitalMic`'s data sources. C of its own, as above. `gLock` guards the selection.
const MIC_SOURCES_C: &str = r#"
// OneiOS: DigitalMic's data sources, the four of an iPhone's built-in microphone. Before it records, VirtualAudio
// writes the sources its route wants ('ssrc' on 'inpt': a list, not one ID), waits for the change, and gives up the
// route on an error. All of them are the one capture here, so every list is taken.
enum { kMicSources = 4 };
static const uint32_t kMicSourceIDs[kMicSources] = {0x6d633031, 0x6d633032, 0x6d633033, 0x6d633034};  // 'mc01'..'mc04'
static uint32_t gMicSelected[kMicSources] = {0x6d633031};
static uint32_t gMicSelectedCount = 1;

// Takes the list (its first four). True when the selection is another one than before.
static bool mic_select(const uint32_t* ids, uint32_t count) {
  if (count > kMicSources) count = kMicSources;
  const bool changed = count != gMicSelectedCount || memcmp(ids, gMicSelected, count * sizeof *ids);
  memcpy(gMicSelected, ids, count * sizeof *ids);
  gMicSelectedCount = count;
  return changed;
}
static int mic_source_index(const void* id, uint32_t size) {
  for (int i = 0; id && size == sizeof(uint32_t) && i < kMicSources; ++i)
    if (*(const uint32_t*)id == kMicSourceIDs[i]) return i;
  return 0;
}
"#;

/// Gives `DigitalMic` the input volume control and the data sources that iOS's recording route needs, and says
/// in both logs whether the microphone is there.
fn patch_audio_mic(source: &str) -> Result<String> {
    let mut out = source.to_owned();
    let edits: &[(&str, &str, &str)] = &[
        // iDroid #4884 appended the TV jack. Keep its numeric ID, including in --src builds.
        if source.contains("kObjSource, kObjJack\n};") {
            ("mic volume id", "kObjMic, kObjInput, kObjSource, kObjJack\n};", "kObjMic, kObjInput, kObjSource, kObjJack, kObjMicVolume\n};")
        } else {
            ("mic volume id", "kObjMic, kObjInput, kObjSource\n};", "kObjMic, kObjInput, kObjSource, kObjMicVolume\n};")
        },
        ("mic headers", "#include <stdatomic.h>\n", "#include <math.h>\n#include <stdatomic.h>\n"),
        (
            "mic volume scope",
            "object == kObjInput || object == kObjMic || object == kObjSource;",
            "object == kObjInput || object == kObjMic || object == kObjSource || object == kObjMicVolume;",
        ),
        (
            "mic owned objects",
            "children[] = {kObjMic, kObjSource};\n            return put_array(children, present ? 2 : 0,",
            "children[] = {kObjMic, kObjSource, kObjMicVolume};\n            return put_array(children, present ? 3 : 0,",
        ),
        (
            "mic control list",
            "static const AudioObjectID source = kObjSource;\n          return put_array(&source, input && present,",
            "static const AudioObjectID controls[] = {kObjSource, kObjMicVolume};\n          return put_array(controls, input && present ? 2 : 0,",
        ),
        (
            "mic volume properties",
            "    case kObjSource:\n      switch (a->mSelector) {",
            r#"    case kObjMicVolume:
      switch (a->mSelector) {
        case kAudioObjectPropertyBaseClass: PUT(AudioClassID, kAudioLevelControlClassID);
        case kAudioObjectPropertyClass: PUT(AudioClassID, kAudioVolumeControlClassID);
        case kAudioObjectPropertyOwner: PUT(AudioObjectID, kObjInput);
        case kAudioObjectPropertyOwnedObjects: return put_array(stream, 0, sizeof(AudioObjectID), inSize, outSize, out);
        case kAudioControlPropertyScope: PUT(AudioObjectPropertyScope, kAudioObjectPropertyScopeInput);
        case kAudioControlPropertyElement: PUT(AudioObjectPropertyElement, 0);
        case kAudioLevelControlPropertyScalarValue: PUT(Float32, atomic_load(&gMicScalar));
        case kAudioLevelControlPropertyDecibelValue: PUT(Float32, mic_db(atomic_load(&gMicScalar)));
        case kAudioLevelControlPropertyDecibelRange: {
          static const AudioValueRange kRange = {kMicMinDB, 0};
          PUT(AudioValueRange, kRange);
        }
        case kAudioLevelControlPropertyConvertScalarToDecibels:
        case kAudioLevelControlPropertyConvertDecibelsToScalar:
          *outSize = sizeof(Float32);
          if (out) {
            if (inSize < sizeof(Float32)) return kAudioHardwareBadPropertySizeError;
            const Float32 v = *(const Float32*)out;
            *(Float32*)out =
                a->mSelector == kAudioLevelControlPropertyConvertScalarToDecibels ? mic_db(v) : mic_scalar(v);
          }
          return kAudioHardwareNoError;
      }
      break;
    case kObjSource:
      switch (a->mSelector) {"#,
        ),
        (
            "mic data sources",
            r#"        case kAudioSelectorControlPropertyCurrentItem:
        case kAudioSelectorControlPropertyAvailableItems: PUT(UInt32, 1);
        case kAudioSelectorControlPropertyItemName: PUT(CFStringRef, CFSTR("Bottom"));
"#,
            r#"        case kAudioSelectorControlPropertyCurrentItem: {
          UInt32 selected[kMicSources];
          pthread_mutex_lock(&gLock);
          const UInt32 n = gMicSelectedCount;
          memcpy(selected, gMicSelected, sizeof selected);
          pthread_mutex_unlock(&gLock);
          return put_array(selected, n, sizeof(UInt32), inSize, outSize, out);
        }
        case kAudioSelectorControlPropertyAvailableItems:
          return put_array(kMicSourceIDs, kMicSources, sizeof(UInt32), inSize, outSize, out);
        case kAudioSelectorControlPropertyItemName: {
          static const CFStringRef names[kMicSources] = {CFSTR("Bottom"), CFSTR("Front"), CFSTR("Back"), CFSTR("Bottom 2")};
          PUT(CFStringRef, names[mic_source_index(qualifier, qualifierSize)]);
        }
"#,
        ),
        (
            "mic settable",
            "  if ((object == kObjInput || object == kObjMic) && !mic_available()) return false;\n",
            r#"  if ((object == kObjInput || object == kObjMic || object == kObjSource || object == kObjMicVolume) && !mic_available())
    return false;
  if (object == kObjMicVolume)
    return selector == kAudioLevelControlPropertyScalarValue || selector == kAudioLevelControlPropertyDecibelValue;
  if (object == kObjSource) return selector == kAudioSelectorControlPropertyCurrentItem;
"#,
        ),
        (
            "mic set property",
            "    case kAudioStreamPropertyIsActive:\n      return kAudioHardwareNoError;\n#if IDROID_AUDIO_MAC\n",
            r#"    case kAudioStreamPropertyIsActive:
      return kAudioHardwareNoError;
#if !IDROID_AUDIO_MAC
    case kAudioSelectorControlPropertyCurrentItem: {
      if (!inDataSize || inDataSize % sizeof(UInt32)) return kAudioHardwareBadPropertySizeError;
      const UInt32 wanted = inDataSize / sizeof(UInt32);
      pthread_mutex_lock(&gLock);
      const bool changed = mic_select(inData, wanted);
      pthread_mutex_unlock(&gLock);
      if (changed && gHost) {
        static const AudioObjectPropertyAddress current = {
            kAudioSelectorControlPropertyCurrentItem, kAudioObjectPropertyScopeGlobal, kAudioObjectPropertyElementMain};
        gHost->PropertiesChanged(gHost, kObjSource, 1, &current);
        os_log(gLog, "DigitalMic: %u data source(s) selected, first '%{public}s'", wanted,
               fourcc(*(const UInt32*)inData, sel));
      }
      return kAudioHardwareNoError;
    }
    case kAudioLevelControlPropertyScalarValue:
    case kAudioLevelControlPropertyDecibelValue: {
      if (inDataSize != sizeof(Float32)) return kAudioHardwareBadPropertySizeError;
      const Float32 raw = *(const Float32*)inData;
      const float v = address->mSelector == kAudioLevelControlPropertyScalarValue ? mic_clamp(raw) : mic_scalar(raw);
      if (atomic_exchange(&gMicScalar, v) != v && gHost) {
        static const AudioObjectPropertyAddress changed[2] = {
            {kAudioLevelControlPropertyScalarValue, kAudioObjectPropertyScopeGlobal, kAudioObjectPropertyElementMain},
            {kAudioLevelControlPropertyDecibelValue, kAudioObjectPropertyScopeGlobal, kAudioObjectPropertyElementMain},
        };
        gHost->PropertiesChanged(gHost, kObjMicVolume, 2, changed);
        os_log(gLog, "DigitalMic: input volume %.2f (%.1f dB)", v, mic_db(v));
      }
      return kAudioHardwareNoError;
    }
#endif
#if IDROID_AUDIO_MAC
"#,
        ),
        (
            "mic samples",
            "      read(gMic, mainBuffer, size);\n",
            "      const ssize_t got = read(gMic, mainBuffer, size);\n      if (got > 0) mic_gain((int16_t*)mainBuffer, (size_t)got / sizeof(int16_t));\n",
        ),
        (
            "mic gain helper",
            "static bool mic_available(void) { return gMic >= 0 && gDemand >= 0; }\n",
            concat!("static bool mic_available(void) { return gMic >= 0 && gDemand >= 0; }\n", "@MIC_GAIN@", "@MIC_SOURCES@"),
        ),
    ];
    for (what, from, to) in edits {
        out = replace_once(
            &out,
            from,
            &to.replace("@MIC_GAIN@", MIC_GAIN_C).replace("@MIC_SOURCES@", MIC_SOURCES_C),
            what,
        )?;
    }
    Ok(out)
}

// Keep the pinned helper's UDP server and lease reader. Only stock mDNSResponder
// can serve the full scoped DNS-SD API, including results from its multicast cache.
fn patch_dns_bridge(src: &str) -> Result<String> {
    let (headers, body) = src.split_once("#include <xpc/xpc.h>").ok_or("missing DNS XPC header")?;
    let (listener, udp) = body.split_once("enum { kDnsHeader").ok_or("missing DNS UDP implementation")?;
    // Since iDroid #4594, the loopback resolver is shared by the XPC and UDP listeners.
    // Preserve only the transport-independent helpers and keep mDNSResponder on XPC.
    let resolver = match listener.find("enum { kTypeA =") {
        Some(start) => listener[start..].split_once("static void answer(").ok_or("missing end of DNS helpers")?.0,
        None => "",
    };
    if !listener.contains("\"com.apple.dnssd.service\"")
        || !(if resolver.is_empty() { udp } else { resolver }).contains("\"net.idroid.resolve4\"")
    {
        return Err("unexpected iDroid DNS transports".into());
    }
    let (udp, publisher) = udp.split_once("// Sets en0's service (lease)").ok_or("missing DNS service publisher")?;
    if !publisher.contains("static void publish_service(void) {") || !publisher.contains("still_published(store") {
        return Err("unexpected iDroid DNS publisher".into());
    }
    // Drop the obsolete two-transport description while retaining the license and includes.
    let headers = match headers.split_once("// iOS's name lookups") {
        Some((license, description)) => {
            let (_, includes) = description.split_once("#include").ok_or("missing DNS includes")?;
            format!("{license}#include{includes}")
        }
        None => headers.to_owned(),
    };
    // iDroid #3358 moved the recheck period out of the UDP part. lease.inc still uses it.
    let recheck = if udp.contains("enum { kRecheckSeconds") { "" } else { "enum { kRecheckSeconds = 10 };\n" };
    let mut out = format!(
        r#"{headers}#include <strings.h>

{resolver}
static int serve_queries(void);
static void publish_service(void);
{recheck}
static void start_udp(void* unused) {{
  (void)unused;
  // en0's service names this daemon's server, so only once the server is there.
  if (serve_queries()) {{
    publish_service();
    return;
  }}
  // iDroid #2565: retry a transient bind failure instead of leaving no resolver.
  dispatch_after_f(dispatch_time(DISPATCH_TIME_NOW, kRecheckSeconds * NSEC_PER_SEC),
                   dispatch_get_main_queue(), NULL, start_udp);
}}

int main(void) {{
  start_udp(NULL);
  dispatch_main();
}}

enum {{ kDnsHeader{udp}"#
    );
    out = replace_once(&out, "dev.idroid.dns.udp", oneios_phone::ikernel::DNS_UDP_MARKER, "UDP-only bridge marker")?;
    // reply() validates label boundaries and appends the root dot.
    let guard = if resolver.is_empty() {
        "if (!rcode && type == 1 && qclass == 1 && name_len) {"
    } else {
        "if (!rcode && qclass == kClassIN && name_len) {"
    };
    out = replace_once(
        &out,
        guard,
        &format!(
            r#"if (!rcode && name_len >= 6 && (name_len == 6 || name[name_len - 7] == '.') &&
      !strncasecmp(name + name_len - 6, "local.", 6)) {{
    out[3] |= 5;  // REFUSED
  }} else {guard}"#
        ),
        "local DNS boundary",
    )?;
    // A lookup error is SERVFAIL. Zero addresses on success is NODATA.
    if resolver.is_empty() {
        out = replace_once(
            &out,
            r#"if (sysctlbyname("net.idroid.resolve4", addresses, &size, name, name_len)) size = 0;"#,
            r#"if (sysctlbyname("net.idroid.resolve4", addresses, &size, name, name_len)) {
      out[3] |= 2;  // SERVFAIL
      size = 0;
    }"#,
            "DNS lookup failure",
        )?;
    } else {
        out = replace_once(
            &out,
            "bytes > capacity)\n    return 0;",
            "bytes > capacity)\n    return (size_t)-1;",
            "DNS resolver failure",
        )?;
        out = replace_once(&out, "size_t found = resolve_ipv4(name, name_len, local, addresses);",
            "size_t found = resolve_ipv4(name, name_len, local, addresses);\n      if (found == (size_t)-1) { out[3] |= 2; found = 0; }", "DNS lookup failure")?;
    }
    // Keep cellular fallback and the pinned PF_ROUTE lookup. The bridge below
    // binds Wi-Fi to configd's configured en0 service whenever available.
    out = replace_once(
        &out,
        "struct in_addr addr, mask, router;",
        "struct in_addr addr, mask, router;\n  int cellular;",
        "DNS lease",
    )?;
    out = replace_once(
        &out,
        r#"    if (strcmp(i->ifa_name, "en0") || !i->ifa_addr || i->ifa_addr->sa_family != AF_INET) continue;
    lease->addr = ((struct sockaddr_in*)i->ifa_addr)->sin_addr;
    if (i->ifa_netmask) lease->mask = ((struct sockaddr_in*)i->ifa_netmask)->sin_addr;
    break;"#,
        r#"    if (!i->ifa_addr || i->ifa_addr->sa_family != AF_INET || !i->ifa_name) continue;
    int cell = !strcmp(i->ifa_name, "pdp_ip0");
    if (!cell && strcmp(i->ifa_name, "en0")) continue;
    struct in_addr ip = ((struct sockaddr_in*)i->ifa_addr)->sin_addr;
    uint32_t v4 = ntohl(ip.s_addr);
    if (!v4 || (v4 >> 24) == 127 || (v4 >> 16) == 0xa9fe || (v4 >> 28) >= 14) continue;
    lease->cellular = cell;
    lease->addr = ip;
    lease->mask = i->ifa_netmask ? ((struct sockaddr_in*)i->ifa_netmask)->sin_addr : (struct in_addr){0};
    if (!cell) break;"#,
        "DNS interface selection",
    )?;
    out = replace_once(
        &out,
        r#"if_nametoindex("en0")"#,
        r#"if_nametoindex(lease->cellular ? "pdp_ip0" : "en0")"#,
        "DNS gateway",
    )?;
    // iDroid #2317 publishes the host's IPv4 resolvers from net.idroid.dns4. The Rust
    // iKernel has no such sysctl, and lease.inc publishes the loopback bridge alone.
    for (start, end) in [
        ("struct DnsServers {", "// 1 for a complete lease"),
        ("static CFArrayRef server_addresses(", "static CFDictionaryRef dictionary("),
    ] {
        if let Some(from) = out.find(start) {
            let to = out[from..].find(end).ok_or("missing end of an unused iDroid DNS helper")?;
            out.replace_range(from..from + to, "");
        }
    }
    out.push_str(include_str!("../../../../../userland/ikernel-dns/lease.inc"));
    Ok(out)
}

fn prepare_installer(cache: &Path, src: &Path) -> Result<PathBuf> {
    let raw = fs::read_to_string(src).map_err(|e| format!("{}: {e}", src.display()))?;
    let (engine, _) = raw.split_once("int main(int argc, char **argv) {").ok_or("installer entry point changed")?;
    let tracked = "BOOL tracked = trackedInstall(entry);";
    let receipt = "return [text writeToFile:file atomically:YES encoding:NSUTF8StringEncoding error:nil];";
    if engine.matches(tracked).count() != 1 || engine.matches(receipt).count() != 1 {
        return Err("installer job tracking or receipt format changed".into());
    }
    let inbox = "/private/var/mobile/Media/iDroidInbox";
    let skip = r#"if ([n hasPrefix:@"."] || [n hasSuffix:@".part"]) continue;"#;
    if !engine.contains(inbox) || engine.matches(skip).count() != 1 {
        return Err("installer inbox format changed".into());
    }
    let mut code = engine
        .replace(inbox, "/private/var/mobile/Library/OneiOSInbox")
        .replace(skip, "if (![[NSUUID alloc] initWithUUIDString:n]) continue;")
        .replace(tracked, "BOOL tracked = [[NSUUID alloc] initWithUUIDString:entry.lastPathComponent] != nil || trackedInstall(entry);")
        .replace(receipt, r#"if (![text writeToFile:file atomically:YES encoding:NSUTF8StringEncoding error:nil]) return NO;
  if (lchown(file.fileSystemRepresentation, 501, 501)) return NO;
  notify_post("org.oneios.installer.receipt");
  return YES;"#);
    code.push_str(include_str!("../../../../../userland/OneiOSApp/installer-main.inc"));
    let dest = cache.join("guest/installer/oneios-installd.m");
    fs::create_dir_all(dest.parent().unwrap()).map_err(|e| e.to_string())?;
    fs::write(&dest, code).map_err(|e| e.to_string())?;
    Ok(dest)
}

fn prepare_dns_bridge(cache: &Path, src: &Path) -> Result<PathBuf> {
    let raw = fs::read_to_string(src).map_err(|e| format!("{}: {e}", src.display()))?;
    let patched = patch_dns_bridge(&raw)?;
    let dir = cache.join("guest/dns");
    fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let dst = dir.join("idroid-dns.c");
    if fs::read_to_string(&dst).ok().as_deref() != Some(&patched) {
        fs::write(&dst, patched).map_err(|e| format!("{}: {e}", dst.display()))?;
    }
    Ok(dst)
}

fn prepare_audio_driver(cache: &Path, src: &Path) -> Result<PathBuf> {
    let raw = fs::read_to_string(src).map_err(|e| format!("{}: {e}", src.display()))?;
    let patched = patch_audio_mic(&patch_audio_driver(&raw)?)?;
    let dir = cache.join("guest/audio");
    fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let dst = dir.join("idroid_audio.c");
    if fs::read_to_string(&dst).ok().as_deref() != Some(&patched) {
        fs::write(&dst, patched).map_err(|e| format!("{}: {e}", dst.display()))?;
    }
    Ok(dst)
}

fn prepare_camera_nv12_header(source: &Path, prepared: &Path) -> Result<()> {
    let header = source.with_file_name("nv12.h");
    let text = fs::read_to_string(&header).map_err(|e| format!("{}: {e}", header.display()))?;
    // vImage must be able to partition a large preview among workers.
    let tiled = replace_once(&text, "kvImageDoNotTile", "kvImageNoFlags", "camera BGRA tiling")?;
    let copy = prepared.with_file_name("nv12.h");
    if fs::read_to_string(&copy).ok().as_deref() != Some(&tiled) {
        fs::write(&copy, tiled).map_err(|e| format!("{}: {e}", copy.display()))?;
    }
    Ok(())
}

// A quoted include resolves against the *translation unit's* directory. The
// display-sink converter must not compile against the unpatched upstream
// nv12.h while the provider uses the prepared one.
fn prepare_camera_preview(cache: &Path, src: &Path) -> Result<PathBuf> {
    let raw = fs::read_to_string(src).map_err(|e| format!("{}: {e}", src.display()))?;
    let dst = cache.join("guest/camera/preview-layer.m");
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    if raw.contains("#include \"nv12.h\"") {
        prepare_camera_nv12_header(src, &dst)?;
    }
    if fs::read_to_string(&dst).ok().as_deref() != Some(raw.as_str()) {
        fs::write(&dst, raw).map_err(|e| format!("{}: {e}", dst.display()))?;
    }
    Ok(dst)
}

fn prepare_camera_provider(cache: &Path, src: &Path) -> Result<PathBuf> {
    let raw = fs::read_to_string(src).map_err(|e| format!("{}: {e}", src.display()))?;
    let patched = patch_camera_provider(&raw)?;
    let dst = cache.join("guest/camera/provider.m");
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    if fs::read_to_string(&dst).ok().as_deref() != Some(patched.as_str()) {
        fs::write(&dst, &patched).map_err(|e| format!("{}: {e}", dst.display()))?;
    }
    if raw.contains("#include \"nv12.h\"") {
        prepare_camera_nv12_header(src, &dst)?;
    }
    // Since iDroid #2746 the provider includes the CMBaseObject layout from base.h.
    let header = src.with_file_name("base.h");
    if header.is_file() {
        let copy = dst.with_file_name("base.h");
        let bytes = fs::read(&header).map_err(|e| format!("{}: {e}", header.display()))?;
        if fs::read(&copy).ok().as_deref() != Some(bytes.as_slice()) {
            fs::write(&copy, &bytes).map_err(|e| format!("{}: {e}", copy.display()))?;
        }
    }
    Ok(dst)
}

fn sorted_sources(dir: &Path, exts: &[&str]) -> Result<Vec<PathBuf>> {
    if !dir.is_dir() {
        return Err(format!("missing iDroid source directory {}", dir.display()));
    }
    let mut files = Vec::new();
    for entry in fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let path = entry.map_err(|e| format!("{}: {e}", dir.display()))?.path();
        if path.is_file() && path.extension().and_then(|e| e.to_str()).is_some_and(|e| exts.contains(&e)) {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

/// Plan every iOS guest unit for the selected parts. Returns `(units, skipped_shader_tests)`.
pub(crate) fn plan_units(
    repo_root: &Path,
    idroid_src: &Path,
    cache: &Path,
    parts: &[GuestPart],
    ios_min: &str,
    metallib: Option<&Path>,
    fwprep_ref: bool,
) -> Result<(Vec<GuestUnit>, Vec<String>)> {
    let mut units = Vec::new();
    let mut skipped = Vec::new();
    let target27 = format!("arm64e-apple-ios{ios_min}");

    for &part in parts {
        match part {
            GuestPart::Audio => {
                let src = require_file(&idroid_src.join("guest/audio/idroid_audio.c"))?;
                let driver = prepare_audio_driver(cache, &src)?;
                let plist = require_file(&idroid_src.join("guest/audio/Info.plist"))?;
                let plist_text = fs::read_to_string(&plist).map_err(|e| format!("{}: {e}", plist.display()))?;
                let sign_id = parse_bundle_id(&plist_text, "dev.idroid.audio");
                units.push(GuestUnit {
                    cache_key: "audio".into(),
                    label: "iDroidAudio.driver".into(),
                    sources: vec![driver],
                    extra_inputs: vec![src, plist.clone()],
                    entitlements: None,
                    plist_copy: Some((
                        plist,
                        PathBuf::from("guest/Library/Audio/Plug-Ins/HAL/iDroidAudio.driver/Info.plist"),
                    )),
                    dest_rel: PathBuf::from("guest/Library/Audio/Plug-Ins/HAL/iDroidAudio.driver/iDroidAudio"),
                    expected_arch: "arm64e",
                    min_ios: ios_min.to_owned(),
                    target: target27.clone(),
                    flags: [
                        "-O1",
                        "-Wall",
                        "-Wno-unused-parameter",
                        "-bundle",
                        "-framework",
                        "CoreFoundation",
                        "-framework",
                        "CoreAudio",
                        "-lobjc",
                    ]
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
                    sign_id,
                });
            }
            GuestPart::Camera => {
                let upstream_provider = require_file(&idroid_src.join("guest/camera/provider.m"))?;
                let provider = prepare_camera_provider(cache, &upstream_provider)?;
                let upstream_preview = require_file(&idroid_src.join("guest/camera/preview-layer.m"))?;
                let preview = prepare_camera_preview(cache, &upstream_preview)?;
                let prepared_header = provider.with_file_name("nv12.h");
                // Hash the actual compiled include, not only its original.
                let extra_inputs = [upstream_provider.clone(), upstream_preview]
                    .into_iter()
                    .chain(
                        ["base.h", "nv12.h"]
                            .map(|h| upstream_provider.with_file_name(h))
                            .into_iter()
                            .filter(|h| h.is_file()),
                    )
                    .chain([prepared_header].into_iter().filter(|h| h.is_file()))
                    .collect();
                units.push(GuestUnit {
                    cache_key: "camera".into(),
                    label: "ISP.mediacapture".into(),
                    sources: vec![provider, preview],
                    extra_inputs,
                    entitlements: None,
                    plist_copy: None,
                    dest_rel: PathBuf::from("guest/System/Library/MediaCapture/ISP.mediacapture"),
                    expected_arch: "arm64e",
                    min_ios: "16.0".into(),
                    target: "arm64e-apple-ios16.0".into(),
                    flags: [
                        "-O2",
                        "-dynamiclib",
                        "-Wl,-not_for_dyld_shared_cache",
                        "-fno-objc-arc",
                        "-fno-objc-msgsend-selector-stubs",
                        "-framework",
                        "Foundation",
                        "-framework",
                        "CoreMedia",
                        "-framework",
                        "CoreVideo",
                        "-framework",
                        "IOSurface",
                        "-framework",
                        "Accelerate",
                        "-framework",
                        "CoreImage",
                        "-framework",
                        "CoreGraphics",
                        "-framework",
                        "CoreFoundation",
                        "-framework",
                        "VideoToolbox",
                        "-Wl,-U,_BWCMSampleBufferCreateCopyWithNewPixelBuffer",
                        "-Wl,-U,_CMBaseObjectGetDerivedStorage,-U,_CMDerivedObjectCreate",
                        "-Wl,-U,_FigCaptureDeviceGetClassID,-U,_FigCaptureStreamGetClassID,-U,_FigCaptureSynchronizedStreamsGroupGetClassID",
                        "-Wl,-install_name,/System/Library/MediaCapture/ISP.mediacapture",
                    ]
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
                    sign_id: "ISP.mediacapture".into(),
                });
            }
            GuestPart::Clipboard => {
                let src = require_file(&idroid_src.join("guest/clipboard/main.m"))?;
                // iDroid #1295 moved main() into its installer. Keep Clip.app standalone,
                // including when --src points at a checkout predating that move.
                let legacy = idroid_src.join("guest/clipboard/Info.plist");
                let mut sources = vec![src];
                let plist = if legacy.is_file() {
                    legacy
                } else {
                    let dir = repo_root.join("userland/ikernel-clipboard");
                    sources.push(require_file(&dir.join("Clip.m"))?);
                    require_file(&dir.join("Info.plist"))?
                };
                let plist_text = fs::read_to_string(&plist).map_err(|e| format!("{}: {e}", plist.display()))?;
                let sign_id = parse_bundle_id(&plist_text, "dev.idroid.clip");
                units.push(GuestUnit {
                    cache_key: "clipboard".into(),
                    label: "Clip.app".into(),
                    sources,
                    extra_inputs: vec![plist.clone()],
                    entitlements: None,
                    plist_copy: Some((
                        plist,
                        PathBuf::from("guest/usr/local/share/idroid/clip/Payload/Clip.app/Info.plist"),
                    )),
                    dest_rel: PathBuf::from("guest/usr/local/share/idroid/clip/Payload/Clip.app/Clip"),
                    expected_arch: "arm64",
                    min_ios: "15.0".into(),
                    target: "arm64-apple-ios15.0".into(),
                    flags: ["-O1", "-Wall", "-fobjc-arc", "-framework", "Foundation", "-framework", "UIKit"]
                        .into_iter()
                        .map(str::to_owned)
                        .collect(),
                    sign_id,
                });
            }
            GuestPart::Dns => {
                let src = require_file(&idroid_src.join("guest/dns/idroid-dns.c"))?;
                let ent = if fwprep_ref {
                    require_file(&idroid_src.join("guest/dns/idroid-dns.entitlements"))?
                } else {
                    require_file(&repo_root.join("userland/ikernel-dns/entitlements.plist"))?
                };
                // The pinned Go reference still assigns the Mach service to this binary.
                let (bridge, extra_inputs) =
                    if fwprep_ref { (src, Vec::new()) } else { (prepare_dns_bridge(cache, &src)?, vec![src]) };
                units.push(GuestUnit {
                    cache_key: "dns".into(),
                    label: "idroid-dns".into(),
                    sources: vec![bridge],
                    extra_inputs,
                    entitlements: Some(ent),
                    plist_copy: None,
                    dest_rel: PathBuf::from("guest/usr/libexec/idroid-dns"),
                    expected_arch: "arm64e",
                    min_ios: ios_min.to_owned(),
                    target: target27.clone(),
                    flags: [
                        "-O1",
                        "-Wall",
                        "-fblocks",
                        "-framework",
                        "CoreFoundation",
                        "-framework",
                        "SystemConfiguration",
                    ]
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
                    sign_id: "idroid-dns".into(),
                });
            }
            GuestPart::Gpsd => {
                let dir = repo_root.join("userland/ikernel-gpsd");
                let proto = require_file(&dir.join("coregps_proto.c"))?;
                let main = require_file(&dir.join("ikernel-gpsd.m"))?;
                let hdr = require_file(&dir.join("coregps_proto.h"))?;
                let ent = require_file(&dir.join("entitlements.plist"))?;
                units.push(GuestUnit {
                    cache_key: "gpsd".into(),
                    label: "ikernel-gpsd".into(),
                    sources: vec![proto, main],
                    extra_inputs: vec![hdr],
                    entitlements: Some(ent),
                    plist_copy: None,
                    dest_rel: PathBuf::from("guest/usr/libexec/ikernel-gpsd"),
                    expected_arch: "arm64e",
                    min_ios: ios_min.to_owned(),
                    target: target27.clone(),
                    flags: ["-O2", "-Wall", "-Wextra", "-fobjc-arc", "-framework", "Foundation"]
                        .into_iter()
                        .map(str::to_owned)
                        .collect(),
                    sign_id: "com.apple.gpsd".into(),
                });
            }
            GuestPart::Netbench => {
                units.push(GuestUnit {
                    cache_key: "netbench".into(),
                    label: "iOS loopback TCP benchmark".into(),
                    sources: vec![require_file(&repo_root.join("runtime/ikernel/tests/netbench.c"))?],
                    extra_inputs: vec![],
                    entitlements: None,
                    plist_copy: None,
                    // Never include diagnostic binaries in the prepared root or shipping runtime.
                    dest_rel: PathBuf::from("bench/netbench-ios"),
                    expected_arch: "arm64e",
                    min_ios: ios_min.to_owned(),
                    target: target27.clone(),
                    flags: ["-O2", "-Wall", "-Wextra"].into_iter().map(str::to_owned).collect(),
                    sign_id: "org.oneios.netbench".into(),
                });
            }
            GuestPart::VpnAuth => {
                let source = repo_root.join("userland/vpn-auth/OneiOSVPNAuth.m");
                units.push(GuestUnit {
                    cache_key: "vpn-auth".into(),
                    label: "VPN authentication status".into(),
                    sources: vec![require_file(&source)?],
                    extra_inputs: vec![],
                    entitlements: None,
                    plist_copy: None,
                    dest_rel: PathBuf::from("guest/usr/local/lib/liboneios-vpn-auth.dylib"),
                    expected_arch: "arm64e",
                    min_ios: ios_min.to_owned(),
                    target: target27.clone(),
                    flags: [
                        "-O2",
                        "-Wall",
                        "-Wextra",
                        "-Werror",
                        "-fobjc-arc",
                        "-dynamiclib",
                        "-install_name",
                        "/usr/local/lib/liboneios-vpn-auth.dylib",
                        "-framework",
                        "Foundation",
                        "-framework",
                        "LocalAuthentication",
                        "-framework",
                        "IOKit",
                    ]
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
                    sign_id: "org.oneios.VPNAuth".into(),
                });
            }
            GuestPart::StatusBar => {
                let path = oneios_package::pack::IKERNEL_STATUS_BAR;
                units.push(GuestUnit {
                    cache_key: "status-bar".into(),
                    label: "Split status bar".into(),
                    sources: vec![require_file(&idroid_src.join("guest/panel/StatusBar.m"))?],
                    extra_inputs: vec![],
                    entitlements: None,
                    plist_copy: None,
                    dest_rel: Path::new("guest").join(path),
                    expected_arch: "arm64e",
                    min_ios: "16.0".into(),
                    target: "arm64e-apple-ios16.0".into(),
                    flags: [
                        "-Os",
                        "-Wall",
                        "-dynamiclib",
                        "-install_name",
                        &format!("/{path}"),
                        "-framework",
                        "Foundation",
                    ]
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
                    sign_id: "org.oneios.StatusBar".into(),
                });
            }
            GuestPart::BootGuard => {
                let source = repo_root.join("userland/boot-guard/oneios_boot_guard.c");
                let path = oneios_package::pack::IKERNEL_BOOT_GUARD;
                units.push(GuestUnit {
                    cache_key: "boot-guard".into(),
                    label: "SpringBoard startup guard".into(),
                    sources: vec![require_file(&source)?],
                    extra_inputs: vec![],
                    entitlements: None,
                    plist_copy: None,
                    dest_rel: Path::new("guest").join(path),
                    expected_arch: "arm64e",
                    min_ios: ios_min.to_owned(),
                    target: target27.clone(),
                    flags: ["-O2", "-Wall", "-Wextra", "-Werror", "-dynamiclib", "-install_name", &format!("/{path}")]
                        .into_iter()
                        .map(str::to_owned)
                        .collect(),
                    sign_id: "org.oneios.BootGuard".into(),
                });
            }
            GuestPart::FaceId => {
                let dir = repo_root.join("userland/ikernel-faceid");
                let ui = oneios_package::pack::IKERNEL_FACE_ID;
                let daemon = oneios_package::pack::IKERNEL_FACE_UNLOCK;
                for (key, source, path, sign, frameworks, dynamic) in [
                    (
                        "faceid",
                        "faceid.m",
                        ui,
                        "org.oneios.FaceID",
                        vec!["Foundation", "UIKit", "QuartzCore", "CoreGraphics"],
                        true,
                    ),
                    (
                        "faceunlockd",
                        "faceunlockd.m",
                        daemon,
                        "org.oneios.FaceUnlock",
                        vec!["Foundation", "AVFoundation", "Vision", "CoreMedia", "CoreVideo", "CoreGraphics"],
                        false,
                    ),
                ] {
                    let mut flags: Vec<String> = ["-O2", "-Wall", "-fobjc-arc", "-Wno-deprecated-declarations"]
                        .into_iter()
                        .map(str::to_owned)
                        .collect();
                    if dynamic {
                        flags.extend([
                            "-dynamiclib".into(),
                            "-install_name".into(),
                            format!("/{path}"),
                            "-lMobileGestalt".into(),
                        ]);
                    }
                    for framework in frameworks {
                        flags.extend(["-framework".into(), framework.into()]);
                    }
                    units.push(GuestUnit {
                        cache_key: key.into(),
                        label: key.into(),
                        sources: vec![require_file(&dir.join(source))?],
                        extra_inputs: vec![],
                        entitlements: if dynamic { None } else { Some(require_file(&dir.join("entitlements.plist"))?) },
                        plist_copy: None,
                        dest_rel: Path::new("guest").join(path),
                        expected_arch: "arm64e",
                        min_ios: ios_min.to_owned(),
                        target: target27.clone(),
                        flags,
                        sign_id: sign.into(),
                    });
                }
            }
            GuestPart::Passcode => {
                let dir = repo_root.join("userland/ikernel-passcode");
                let path = oneios_package::pack::IKERNEL_PASSCODE;
                units.push(GuestUnit {
                    cache_key: "passcode".into(),
                    label: "iKernel software passcode".into(),
                    sources: vec![require_file(&dir.join("passcode.m"))?, require_file(&dir.join("store.m"))?],
                    extra_inputs: vec![require_file(&dir.join("store.h"))?],
                    entitlements: None,
                    plist_copy: None,
                    dest_rel: Path::new("guest").join(path),
                    expected_arch: "arm64e",
                    min_ios: ios_min.to_owned(),
                    target: target27.clone(),
                    flags: [
                        "-O2",
                        "-Wall",
                        "-Wextra",
                        "-Werror",
                        // Objective-C method hooks keep all arguments from the original ABI.
                        "-Wno-unused-parameter",
                        "-fobjc-arc",
                        "-dynamiclib",
                        "-install_name",
                        &format!("/{path}"),
                        "-framework",
                        "Foundation",
                    ]
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
                    sign_id: "org.oneios.Passcode".into(),
                });
            }
            GuestPart::UltraIsland => {
                let dir = repo_root.join("userland/ultra-island");
                units.push(GuestUnit {
                    cache_key: "ultra-island".into(),
                    label: "Ultra Island".into(),
                    sources: vec![
                        require_file(&dir.join("ultra_island_geometry.c"))?,
                        require_file(&dir.join("UltraIslandTweak.m"))?,
                    ],
                    extra_inputs: vec![
                        require_file(&dir.join("ultra_island_geometry.h"))?,
                        require_file(&dir.join("ultra_island_targets.h"))?,
                    ],
                    entitlements: None,
                    plist_copy: None,
                    dest_rel: PathBuf::from("guest/usr/local/lib/liboneios-ultra-island.dylib"),
                    expected_arch: "arm64e",
                    min_ios: ios_min.to_owned(),
                    target: target27.clone(),
                    flags: [
                        "-O2",
                        "-Wall",
                        "-Wextra",
                        "-Werror",
                        "-fobjc-arc",
                        "-dynamiclib",
                        "-install_name",
                        "/usr/local/lib/liboneios-ultra-island.dylib",
                        "-framework",
                        "Foundation",
                        "-framework",
                        "UIKit",
                        "-framework",
                        "CoreGraphics",
                    ]
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
                    sign_id: "org.oneios.UltraIsland".into(),
                });
            }
            GuestPart::CameraZoom => {
                let dir = repo_root.join("userland/camera-zoom");
                units.push(GuestUnit {
                    cache_key: "camera-zoom".into(),
                    label: "Camera zoom stops".into(),
                    sources: vec![
                        require_file(&dir.join("CameraZoom.m"))?,
                        require_file(&dir.join("camera_zoom_mapping.c"))?,
                    ],
                    extra_inputs: vec![
                        require_file(&dir.join("camera_zoom_mapping.h"))?,
                        require_file(&dir.join("movie_inventory.inc"))?,
                        require_file(&dir.join("movie_uhd60.inc"))?,
                        require_file(&dir.join("zoom_factory_install.inc"))?,
                        require_file(&dir.join("camera_idle.inc"))?,
                        require_file(&dir.join("camera_idle_policy.h"))?,
                    ],
                    entitlements: None,
                    plist_copy: None,
                    dest_rel: PathBuf::from("guest/usr/local/lib/liboneios-camera-zoom.dylib"),
                    expected_arch: "arm64e",
                    min_ios: ios_min.to_owned(),
                    target: target27.clone(),
                    flags: [
                        "-O2",
                        "-Wall",
                        "-Wextra",
                        "-Werror",
                        "-fobjc-arc",
                        "-dynamiclib",
                        "-install_name",
                        "/usr/local/lib/liboneios-camera-zoom.dylib",
                        "-framework",
                        "UIKit",
                        "-framework",
                        "Foundation",
                        "-framework",
                        "CoreFoundation",
                    ]
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
                    sign_id: "org.oneios.CameraZoom".into(),
                });
            }
            GuestPart::OneiosApp => {
                let dir = repo_root.join("userland/OneiOSApp/LinuxUIKit");
                let src = require_file(&dir.join("main.m"))?;
                let plist = require_file(&dir.join("Info.plist"))?;
                let ent = require_file(&repo_root.join("userland/OneiOSApp/OneiOS/entitlements.plist"))?;
                let plist_text = fs::read_to_string(&plist).map_err(|e| format!("{}: {e}", plist.display()))?;
                let sign_id = parse_bundle_id(&plist_text, "org.oneios.ControlCenter");
                units.push(GuestUnit {
                    cache_key: "oneios-app".into(),
                    label: "OneiOS.app".into(),
                    sources: vec![
                        src,
                        require_file(&dir.join("OneiOSAppsTab.m"))?,
                        require_file(&dir.join("OneiOSImport.m"))?,
                    ],
                    extra_inputs: vec![
                        plist.clone(),
                        require_file(&dir.join("OneiOSAppsTab.h"))?,
                        require_file(&dir.join("OneiOSImport.h"))?,
                    ],
                    entitlements: Some(ent),
                    plist_copy: Some((plist, PathBuf::from("guest/Applications/OneiOS.app/Info.plist"))),
                    dest_rel: PathBuf::from("guest/Applications/OneiOS.app/OneiOS"),
                    expected_arch: "arm64e",
                    min_ios: ios_min.to_owned(),
                    target: target27.clone(),
                    flags: [
                        "-O2",
                        "-Wall",
                        "-Wextra",
                        "-Werror",
                        "-fobjc-arc",
                        "-framework",
                        "Foundation",
                        "-framework",
                        "UIKit",
                        "-framework",
                        "CoreFoundation",
                        "-framework",
                        "CoreGraphics",
                        "-framework",
                        "QuartzCore",
                        "-framework",
                        "NetworkExtension",
                        "-framework",
                        "UniformTypeIdentifiers",
                        "-lz",
                    ]
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
                    sign_id,
                });
            }
            GuestPart::Installer => {
                let src = require_file(&idroid_src.join("guest/installer/idroid-installd.m"))?;
                let ent = require_file(&idroid_src.join("guest/installer/entitlements.plist"))?;
                let mut headers = Vec::new();
                for rel in INSTALLER_HEADERS {
                    let path = idroid_src.join(rel);
                    if path.is_file() {
                        headers.push(path);
                    }
                }
                units.push(GuestUnit {
                    cache_key: "installer".into(),
                    label: "idroid-installd".into(),
                    sources: vec![prepare_installer(cache, &src)?],
                    extra_inputs: headers,
                    entitlements: Some(ent),
                    plist_copy: None,
                    dest_rel: PathBuf::from("guest/usr/libexec/idroid-installd"),
                    expected_arch: "arm64e",
                    min_ios: ios_min.to_owned(),
                    target: target27.clone(),
                    flags: [
                        "-O1",
                        "-g0", // The shipped daemon has no dSYM. Linux cross-builds need no dsymutil.
                        "-Wall",
                        "-fobjc-arc",
                        "-framework",
                        "Foundation",
                        "-I",
                        &idroid_src.join("guest/installer").to_string_lossy(),
                    ]
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
                    sign_id: "idroid-installd".into(),
                });
            }
            GuestPart::Tests => {
                const CHECKS: [(&str, &str); 4] = [
                    ("aiocheck", "native asynchronous file I/O check"),
                    ("backportcheck", "native iDroid backport checks"),
                    ("ipccheck", "native Mach IPC check"),
                    ("clockcheck", "native Mach and TimeSync clock check"),
                ];
                for (name, label) in CHECKS {
                    let mut flags = vec!["-O2", "-Wall", "-Wextra"];
                    if name == "clockcheck" {
                        flags.extend(["-framework", "CoreFoundation", "-framework", "IOKit"]);
                    }
                    units.push(GuestUnit {
                        cache_key: format!("test-{name}"),
                        label: label.into(),
                        sources: vec![require_file(&repo_root.join(format!("runtime/ikernel/tests/{name}.c")))?],
                        extra_inputs: vec![],
                        entitlements: None,
                        plist_copy: None,
                        dest_rel: PathBuf::from(format!("guest/usr/local/bin/{name}")),
                        expected_arch: "arm64e",
                        min_ios: ios_min.to_owned(),
                        target: target27.clone(),
                        flags: flags.into_iter().map(str::to_owned).collect(),
                        sign_id: name.into(),
                    });
                }
                for src in sorted_sources(&idroid_src.join("tests/guest"), &["c", "m"])? {
                    let name = src
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .ok_or_else(|| format!("non-UTF-8 test source {}", src.display()))?
                        .to_owned();
                    if CHECKS.iter().any(|(check, _)| *check == name) {
                        return Err(format!("upstream {name} conflicts with the native guest test"));
                    }
                    let mut extra_inputs = Vec::new();
                    let (src, extra) = if let Some(flags) = test_extra_flags(&name, metallib) {
                        (src, flags)
                    } else {
                        let shader = idroid_src.join("tests/guest/metaltri.metal");
                        if !shader.is_file() {
                            skipped.push(name);
                            continue;
                        }
                        let mut flags = frameworks(["Metal", "IOSurface"]);
                        flags.push(format!("-Wl,-sectcreate,__DATA,__oneios_msl,{}", shader.display()));
                        extra_inputs.push(shader);
                        (runtime_shader_test(&src, cache, &name)?, flags)
                    };
                    let mut flags: Vec<String> =
                        ["-O1", "-g", "-fobjc-arc", "-framework", "Foundation", "-framework", "IOKit"]
                            .into_iter()
                            .map(str::to_owned)
                            .collect();
                    flags.extend(extra);
                    flags.push("-lsqlite3".into());
                    if matches!(name.as_str(), "bootfixes" | "kqclear" | "openlock") {
                        include_darwin27_fd_declarations(cache, &mut flags, &mut extra_inputs)?;
                    }
                    let includes: &[&str] = match name.as_str() {
                        "installtxn" => {
                            &["guest/installer/install_transaction.h", "guest/installer/install_registration.h"]
                        }
                        "motionattitude" => &["guest/panel/Motion.m", "guest/panel/Motion.h"],
                        _ => &[],
                    };
                    extra_inputs.extend(includes.iter().map(|rel| idroid_src.join(rel)).filter(|path| path.is_file()));
                    if SHADER_TESTS.contains(&name.as_str()) {
                        if let Some(lib) = metallib {
                            extra_inputs.push(lib.to_path_buf());
                        }
                    }
                    units.push(GuestUnit {
                        cache_key: format!("test-{name}"),
                        label: format!("tests/guest/{name}"),
                        sources: vec![src],
                        extra_inputs,
                        entitlements: None,
                        plist_copy: None,
                        dest_rel: PathBuf::from(format!("guest/usr/local/bin/{name}")),
                        expected_arch: "arm64e",
                        min_ios: ios_min.to_owned(),
                        target: target27.clone(),
                        flags,
                        sign_id: name,
                    });
                }

                let abi_header = idroid_src.join("tests/abi/abi.h");
                for src in sorted_sources(&idroid_src.join("tests/abi"), &["c"])? {
                    let name = src
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .ok_or_else(|| format!("non-UTF-8 ABI test source {}", src.display()))?
                        .to_owned();
                    let bin_name = format!("abi-{name}");
                    let mut extra_inputs = if abi_header.is_file() { vec![abi_header.clone()] } else { Vec::new() };
                    let mut flags = vec!["-O1".to_owned(), "-g".to_owned()];
                    if name == "exec_pipe" {
                        include_darwin27_fd_declarations(cache, &mut flags, &mut extra_inputs)?;
                    }
                    units.push(GuestUnit {
                        cache_key: format!("abi-{name}"),
                        label: format!("tests/abi/{name}"),
                        sources: vec![src],
                        extra_inputs,
                        entitlements: None,
                        plist_copy: None,
                        dest_rel: PathBuf::from(format!("guest/usr/local/bin/{bin_name}")),
                        expected_arch: "arm64e",
                        min_ios: ios_min.to_owned(),
                        target: target27.clone(),
                        flags,
                        sign_id: bin_name,
                    });
                }
            }
            GuestPart::AudioMac | GuestPart::DnsMac | GuestPart::MacInput => {}
            // Built imperatively in build(): Theos app copied into the guest kit.
            GuestPart::Oneinstaller => {}
        }
    }

    Ok((units, skipped))
}

/// Plan macOS guest helpers (`audio-mac`, `dns-mac`, `mac-input`) into `guest-mac/...`.
/// Built with the macOS SDK (`xcrun --sdk macosx clang`) on macOS hosts.
pub(crate) fn plan_mac_units(idroid_src: &Path, parts: &[GuestPart]) -> Result<Vec<GuestUnit>> {
    let mut units = Vec::new();
    for &part in parts {
        match part {
            GuestPart::AudioMac => {
                let src = require_file(&idroid_src.join("guest/audio/idroid_audio.c"))?;
                let plist = require_file(&idroid_src.join("guest/audio/Info-mac.plist"))?;
                let plist_text = fs::read_to_string(&plist).map_err(|e| format!("{}: {e}", plist.display()))?;
                let sign_id = parse_bundle_id(&plist_text, "dev.idroid.audio");
                units.push(GuestUnit {
                    cache_key: "audio-mac".into(),
                    label: "iDroidAudio.driver (macOS)".into(),
                    sources: vec![src],
                    extra_inputs: vec![plist.clone()],
                    entitlements: None,
                    plist_copy: Some((
                        plist,
                        PathBuf::from("guest-mac/Library/Audio/Plug-Ins/HAL/iDroidAudio.driver/Contents/Info.plist"),
                    )),
                    dest_rel: PathBuf::from(
                        "guest-mac/Library/Audio/Plug-Ins/HAL/iDroidAudio.driver/Contents/MacOS/iDroidAudio",
                    ),
                    expected_arch: "arm64e",
                    min_ios: "15.0".into(),
                    target: "arm64e-apple-macos15.0".into(),
                    flags: [
                        "-arch",
                        "arm64e",
                        "-mmacosx-version-min=15.0",
                        "-DIDROID_AUDIO_MAC=1",
                        "-O1",
                        "-g",
                        "-Wall",
                        "-Wno-unused-parameter",
                        "-bundle",
                        "-framework",
                        "CoreFoundation",
                        "-framework",
                        "CoreAudio",
                    ]
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
                    sign_id,
                });
            }
            GuestPart::DnsMac => {
                let src = require_file(&idroid_src.join("guest/dns/idroid-dns.c"))?;
                let ent = require_file(&idroid_src.join("guest/dns/idroid-dns.entitlements"))?;
                units.push(GuestUnit {
                    cache_key: "dns-mac".into(),
                    label: "idroid-dns (macOS)".into(),
                    sources: vec![src],
                    extra_inputs: vec![],
                    entitlements: Some(ent),
                    plist_copy: None,
                    dest_rel: PathBuf::from("guest-mac/usr/libexec/idroid-dns"),
                    expected_arch: "arm64e",
                    min_ios: "15.0".into(),
                    target: "arm64e-apple-macos15.0".into(),
                    flags: [
                        "-arch",
                        "arm64e",
                        "-mmacosx-version-min=15.0",
                        "-O1",
                        "-Wall",
                        "-fblocks",
                        "-framework",
                        "CoreFoundation",
                        "-framework",
                        "SystemConfiguration",
                    ]
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
                    sign_id: "idroid-dns".into(),
                });
            }
            GuestPart::MacInput => {
                let src = require_file(&idroid_src.join("guest/panel/mac-input.c"))?;
                units.push(GuestUnit {
                    cache_key: "mac-input".into(),
                    label: "idroid-mac-input (macOS)".into(),
                    sources: vec![src],
                    extra_inputs: vec![],
                    entitlements: None,
                    plist_copy: None,
                    dest_rel: PathBuf::from("guest-mac/usr/libexec/idroid-mac-input"),
                    expected_arch: "arm64",
                    min_ios: "14.0".into(),
                    target: "arm64-apple-macos14.0".into(),
                    flags: [
                        "-arch",
                        "arm64",
                        "-mmacosx-version-min=14.0",
                        "-Os",
                        "-Wall",
                        "-framework",
                        "Carbon",
                        "-framework",
                        "CoreFoundation",
                        "-framework",
                        "ApplicationServices",
                        "-framework",
                        "CoreGraphics",
                    ]
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
                    sign_id: "idroid-mac-input".into(),
                });
            }
            _ => {}
        }
    }
    Ok(units)
}

/// Strip macOS-only `-arch <arch>` pairs when cross-compiling on Linux where `-target <arch>-apple-macos...`
/// already specifies the architecture.
fn strip_arch_flags(flags: &[String]) -> Vec<&str> {
    let mut out = Vec::with_capacity(flags.len());
    let mut i = 0;
    while i < flags.len() {
        if flags[i] == "-arch" && i + 1 < flags.len() {
            i += 2;
            continue;
        }
        out.push(flags[i].as_str());
        i += 1;
    }
    out
}

fn build_mac_unit(
    ctx: &Ctx,
    mac_sdk: &Path,
    cross: Option<&crate::build_ikernel::MacCrossToolchain>,
    unit: &GuestUnit,
) -> Result<Vec<PathBuf>> {
    let tag = if let Some(tc) = cross {
        format!("macos-linux-cross-v1:{}", tc.ld_version)
    } else {
        "macos-xcrun-v1".to_owned()
    };
    let stamp = unit_stamp(unit, mac_sdk, Path::new(""), &tag)?;
    let staged = ctx.cache.join("guest/stage").join(&unit.dest_rel);
    let stamp_path = ctx.cache.join("guest/stamps").join(format!("{}.sha256", unit.cache_key));

    let cached_ok = staged.is_file()
        && fs::read_to_string(&stamp_path).ok().as_deref() == Some(stamp.as_str())
        && fs::read(&staged)
            .ok()
            .is_some_and(|bytes| MachO::parse(&bytes).is_ok_and(|m| m.arch() == unit.expected_arch));

    if !cached_ok {
        if let Some(parent) = staged.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        if let Some(parent) = stamp_path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let staged_name = staged.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let staged_tmp = staged.with_file_name(format!(".{staged_name}.{}.tmp", std::process::id()));
        let _ = fs::remove_file(&staged_tmp);
        let temp = job::temp(staged_tmp.clone());

        if let Some(tc) = cross {
            let mut cmd = Command::new(&tc.clang);
            cmd.current_dir(&ctx.root).args(["-target", &unit.target]).arg("-isysroot").arg(&tc.sdk);
            tc.apply_link_args(&mut cmd);
            cmd.args(strip_arch_flags(&unit.flags)).args(&unit.sources).arg("-o").arg(&staged_tmp);
            let log = ctx.cache.join(format!("logs/guest-{}.log", unit.cache_key));
            logged(&mut cmd, &log, &format!("clang macOS cross ({})", unit.label), |_| {})?;

            let bytes = fs::read(&staged_tmp).map_err(|e| format!("{}: {e}", staged_tmp.display()))?;
            let macho = MachO::parse(&bytes).map_err(|e| format!("{}: invalid Mach-O: {e:#}", unit.label))?;
            if macho.arch() != unit.expected_arch {
                return Err(format!(
                    "{}: built Mach-O arch is {}, expected {}",
                    unit.label,
                    macho.arch(),
                    unit.expected_arch
                ));
            }
            let ent_bytes = match &unit.entitlements {
                Some(path) => Some(fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?),
                None => None,
            };
            let staged_str = staged_tmp.to_str().ok_or_else(|| format!("{}: non-UTF-8 path", staged_tmp.display()))?;
            oneios_ios::sign::sign(staged_str, &unit.sign_id, ent_bytes.as_deref(), &tc.allocate)
                .map_err(|e| format!("sign {}: {e:#}", unit.label))?;
        } else {
            let mut cmd = Command::new("xcrun");
            cmd.args(["-sdk", "macosx", "clang"]).args(&unit.flags).args(&unit.sources).arg("-o").arg(&staged_tmp);
            let log = ctx.cache.join(format!("logs/guest-{}.log", unit.cache_key));
            logged(&mut cmd, &log, &format!("xcrun clang ({})", unit.label), |_| {})?;
            let dsym = PathBuf::from(format!("{}.dSYM", staged_tmp.display()));
            if dsym.exists() {
                let _ = fs::remove_dir_all(&dsym);
            }

            let mut sign = Command::new("codesign");
            sign.args(["-f", "-s", "-", "-i", &unit.sign_id]);
            if let Some(ent) = &unit.entitlements {
                sign.arg("--entitlements").arg(ent);
            }
            sign.arg(&staged_tmp);
            let sign_log = ctx.cache.join(format!("logs/guest-{}-sign.log", unit.cache_key));
            logged(&mut sign, &sign_log, &format!("codesign ({})", unit.label), |_| {})?;
        }

        fs::rename(temp.path(), &staged)
            .map_err(|e| format!("{} -> {}: {e}", temp.path().display(), staged.display()))?;
        temp.keep();
        fs::write(&stamp_path, &stamp).map_err(|e| format!("{}: {e}", stamp_path.display()))?;
    }

    let mut outputs = Vec::new();
    let dest = ctx.out.join(&unit.dest_rel);
    copy_into_place(&staged, &dest, 0o755)?;
    outputs.push(dest);

    if let Some((src_plist, dest_plist_rel)) = &unit.plist_copy {
        let dest_plist = ctx.out.join(dest_plist_rel);
        copy_into_place(src_plist, &dest_plist, 0o644)?;
        outputs.push(dest_plist);
    }
    Ok(outputs)
}

/// Stable SHA-256 cache stamp over a guest unit's target, flags, toolchain identity, and every input file.
pub(crate) fn unit_stamp(unit: &GuestUnit, sdk: &Path, tbd: &Path, ld_version: &str) -> Result<String> {
    let mut hasher = Sha256::new();
    for field in [
        "oneios-ikernel-guest-v1",
        unit.cache_key.as_str(),
        unit.expected_arch,
        unit.min_ios.as_str(),
        unit.target.as_str(),
        unit.sign_id.as_str(),
        ld_version,
    ] {
        hasher.update(field.as_bytes());
        hasher.update(b"\0");
    }
    hasher.update(sdk.to_string_lossy().as_bytes());
    hasher.update(b"\0");
    if tbd.join("usr/lib/libSystem.B.tbd").is_file() {
        hasher.update(tbd.to_string_lossy().as_bytes());
    }
    hasher.update(b"\0");
    for flag in &unit.flags {
        hasher.update(flag.as_bytes());
        hasher.update(b"\0");
    }
    for path in unit.sources.iter().chain(unit.extra_inputs.iter()).chain(unit.entitlements.iter()) {
        hasher.update(path.file_name().unwrap_or_default().to_string_lossy().as_bytes());
        hasher.update(b"\0");
        let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        hasher.update(&bytes);
        hasher.update(b"\0");
    }
    Ok(oneios_common::hex(&hasher.finalize()))
}

fn resolve_metallib(ctx: &Ctx, idroid_src: &Path, ios_min: &str) -> Result<Option<PathBuf>> {
    if let Some(prebuilt) = std::env::var_os("IOS_METALLIB").filter(|v| !v.is_empty()).map(PathBuf::from) {
        if !prebuilt.is_file() {
            return Err(format!("IOS_METALLIB={} does not exist", prebuilt.display()));
        }
        return Ok(Some(prebuilt));
    }
    let shader = idroid_src.join("tests/guest/metaltri.metal");
    if !shader.is_file() || !cfg!(target_os = "macos") {
        return Ok(None);
    }
    let shader_dir = ctx.cache.join("guest/shaders");
    fs::create_dir_all(&shader_dir).map_err(|e| format!("{}: {e}", shader_dir.display()))?;
    let air = shader_dir.join("metaltri.air");
    let lib = shader_dir.join("metaltri.metallib");
    let stamp_path = shader_dir.join("metaltri.sha256");

    let mut hasher = Sha256::new();
    hasher.update(ios_min.as_bytes());
    hasher.update(b"\0");
    hasher.update(fs::read(&shader).map_err(|e| format!("{}: {e}", shader.display()))?);
    let stamp = oneios_common::hex(&hasher.finalize());
    if lib.is_file() && fs::read_to_string(&stamp_path).ok().as_deref() == Some(stamp.as_str()) {
        return Ok(Some(lib));
    }

    job::step("compile metaltri.metallib (xcrun metal)");
    logged(
        Command::new("xcrun")
            .args(["-sdk", "iphoneos", "metal", &format!("-mios-version-min={ios_min}"), "-c"])
            .arg(&shader)
            .arg("-o")
            .arg(&air),
        &ctx.cache.join("logs/guest-metaltri-air.log"),
        "xcrun metal (metaltri.metal)",
        |_| {},
    )?;
    logged(
        Command::new("xcrun").args(["-sdk", "iphoneos", "metallib"]).arg(&air).arg("-o").arg(&lib),
        &ctx.cache.join("logs/guest-metaltri-lib.log"),
        "xcrun metallib (metaltri.air)",
        |_| {},
    )?;
    fs::write(&stamp_path, &stamp).map_err(|e| format!("{}: {e}", stamp_path.display()))?;
    Ok(Some(lib))
}

fn audio_plugin_include_dir(ctx: &Ctx, ios_sdk: &Path) -> Option<PathBuf> {
    if ios_sdk.join("System/Library/Frameworks/CoreAudio.framework/Headers/AudioServerPlugIn.h").is_file() {
        return None;
    }
    // iPhoneOS 26.x SDKs omit AudioServerPlugIn.h / AudioHardwareBase.h even though iOS's
    // CoreAudio HAL implements the same ABI; borrow those two headers from the sibling MacOSX.sdk
    // inside the same Platforms directory when present.
    let platforms = ios_sdk.parent()?.parent()?.parent()?.parent()?;
    let mac_headers = platforms.join(
        "MacOSX.platform/Developer/SDKs/MacOSX.sdk/System/Library/Frameworks/CoreAudio.framework/Versions/A/Headers",
    );
    let asp = mac_headers.join("AudioServerPlugIn.h");
    let ahb = mac_headers.join("AudioHardwareBase.h");
    if !asp.is_file() || !ahb.is_file() {
        return None;
    }
    let inc_root = ctx.cache.join("guest/include");
    let ca_dir = inc_root.join("CoreAudio");
    fs::create_dir_all(&ca_dir).ok()?;
    for (name, src) in [("AudioServerPlugIn.h", asp), ("AudioHardwareBase.h", ahb)] {
        let dst = ca_dir.join(name);
        if fs::read_link(&dst).ok().as_deref() != Some(src.as_path()) {
            let _ = fs::remove_file(&dst);
            #[cfg(unix)]
            std::os::unix::fs::symlink(&src, &dst).ok()?;
        }
    }
    Some(inc_root)
}

// iDroid runs the same location test with and without the reader entitlement.
// Keep the second signature in its own cache entry and reuse the linked Mach-O.
fn location_reader(unit: &GuestUnit, out: &Path) -> Option<GuestUnit> {
    if unit.cache_key != "test-location" {
        return None;
    }
    let entitlements = unit.sources.first()?.with_file_name("location-reader.entitlements");
    entitlements.is_file().then(|| GuestUnit {
        cache_key: "test-location-reader".into(),
        label: "tests/guest/location-reader".into(),
        sources: vec![out.join(&unit.dest_rel)],
        entitlements: Some(entitlements),
        dest_rel: unit.dest_rel.with_file_name("location-reader"),
        sign_id: "location-reader".into(),
        ..unit.clone()
    })
}

enum GuestInput<'a> {
    Clang(&'a Path),
    Linked,
}

fn build_unit(
    ctx: &Ctx,
    ios: &IosEnv,
    input: GuestInput<'_>,
    allocate: &Path,
    unit: &GuestUnit,
) -> Result<Vec<PathBuf>> {
    let stamp = unit_stamp(unit, &ios.sdk, &ios.tbd, &ios.ld_version)?;
    let staged = ctx.cache.join("guest/stage").join(&unit.dest_rel);
    let stamp_path = ctx.cache.join("guest/stamps").join(format!("{}.sha256", unit.cache_key));

    let cached_ok = staged.is_file()
        && fs::read_to_string(&stamp_path).ok().as_deref() == Some(stamp.as_str())
        && fs::read(&staged)
            .ok()
            .is_some_and(|bytes| MachO::parse(&bytes).is_ok_and(|m| m.arch() == unit.expected_arch));

    if !cached_ok {
        if let Some(parent) = staged.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        if let Some(parent) = stamp_path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let staged_name = staged.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let staged_tmp = staged.with_file_name(format!(".{staged_name}.{}.tmp", std::process::id()));
        let _ = fs::remove_file(&staged_tmp);
        let temp = job::temp(staged_tmp.clone());

        match input {
            GuestInput::Linked => copy_into_place(&unit.sources[0], &staged_tmp, 0o755)?,
            GuestInput::Clang(clang) => {
                let mut cmd = Command::new(clang);
                cmd.current_dir(&ctx.root);
                ios.apply(&mut cmd);
                cmd.env("IOS_MIN", &unit.min_ios).env("IOS_TARGET", &unit.target).arg("-target").arg(&unit.target);
                if unit.cache_key == "audio" {
                    if let Some(inc_dir) = audio_plugin_include_dir(ctx, &ios.sdk) {
                        cmd.arg("-isystem").arg(inc_dir);
                    }
                }
                cmd.args(&unit.flags).args(&unit.sources).arg("-o").arg(&staged_tmp);
                let log = ctx.cache.join(format!("logs/guest-{}.log", unit.cache_key));
                logged(&mut cmd, &log, &format!("ios-clang ({})", unit.label), |_| {})?;
                let dsym = PathBuf::from(format!("{}.dSYM", staged_tmp.display()));
                if dsym.exists() {
                    let _ = fs::remove_dir_all(&dsym);
                }
            }
        }

        let bytes = fs::read(&staged_tmp).map_err(|e| format!("{}: {e}", staged_tmp.display()))?;
        let macho = MachO::parse(&bytes).map_err(|e| format!("{}: invalid Mach-O: {e:#}", unit.label))?;
        if macho.arch() != unit.expected_arch {
            return Err(format!(
                "{}: built Mach-O arch is {}, expected {}",
                unit.label,
                macho.arch(),
                unit.expected_arch
            ));
        }

        let ent_bytes = match &unit.entitlements {
            Some(path) => Some(fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?),
            None => None,
        };
        let staged_str = staged_tmp.to_str().ok_or_else(|| format!("{}: non-UTF-8 path", staged_tmp.display()))?;
        oneios_ios::sign::sign(staged_str, &unit.sign_id, ent_bytes.as_deref(), allocate)
            .map_err(|e| format!("sign {}: {e:#}", unit.label))?;

        fs::rename(temp.path(), &staged)
            .map_err(|e| format!("{} -> {}: {e}", temp.path().display(), staged.display()))?;
        temp.keep();
        fs::write(&stamp_path, &stamp).map_err(|e| format!("{}: {e}", stamp_path.display()))?;
    }

    let mut outputs = Vec::new();
    let dest = ctx.out.join(&unit.dest_rel);
    copy_into_place(&staged, &dest, 0o755)?;
    outputs.push(dest.clone());

    if let Some((src_plist, dest_plist_rel)) = &unit.plist_copy {
        let dest_plist = ctx.out.join(dest_plist_rel);
        copy_into_place(src_plist, &dest_plist, 0o644)?;
        outputs.push(dest_plist);
    }

    if unit.cache_key == "oneios-app" {
        let bundle_dir = dest.parent().ok_or_else(|| format!("{}: missing parent directory", dest.display()))?;
        for (name, size) in [("AppIcon60x60@3x.png", 180u32), ("AppIcon60x60@2x.png", 120u32)] {
            let icon_path = bundle_dir.join(name);
            write_png_atomic(&icon_path, &render_oneios_icon_png(size))?;
            outputs.push(icon_path);
        }
    }

    Ok(outputs)
}

fn png_crc32(chunk_type: &[u8; 4], data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &b in chunk_type.iter().chain(data.iter()) {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xedb8_8320u32 & mask);
        }
    }
    !crc
}

fn push_png_chunk(out: &mut Vec<u8>, chunk_type: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(chunk_type);
    out.extend_from_slice(data);
    out.extend_from_slice(&png_crc32(chunk_type, data).to_be_bytes());
}

fn zlib_stored(raw: &[u8]) -> Vec<u8> {
    let mut z = Vec::with_capacity(raw.len() + (raw.len() / 65535 + 1) * 5 + 6);
    // Zlib header: CMF=0x78 (deflate, 32K window), FLG=0x01 (no dict, FCHECK passes mod 31).
    z.push(0x78);
    z.push(0x01);

    let mut offset = 0usize;
    if raw.is_empty() {
        z.extend_from_slice(&[0x01, 0x00, 0x00, 0xff, 0xff]);
    } else {
        while offset < raw.len() {
            let end = (offset + 65535).min(raw.len());
            let chunk = &raw[offset..end];
            let bfinal = u8::from(end == raw.len());
            let len = chunk.len() as u16;
            let nlen = !len;
            z.push(bfinal);
            z.extend_from_slice(&len.to_le_bytes());
            z.extend_from_slice(&nlen.to_le_bytes());
            z.extend_from_slice(chunk);
            offset = end;
        }
    }

    let mut s1 = 1u32;
    let mut s2 = 0u32;
    for &b in raw {
        s1 = (s1 + u32::from(b)) % 65521;
        s2 = (s2 + s1) % 65521;
    }
    z.extend_from_slice(&((s2 << 16) | s1).to_be_bytes());
    z
}

/// Renders the OneiOS mark at Home Screen or asset-catalog scale as an opaque PNG.
pub(crate) fn render_oneios_icon_png(size: u32) -> Vec<u8> {
    let w = size.max(1);
    let h = w;
    let stride = 1 + (w as usize) * 3;
    let mut raw = Vec::with_capacity(stride * (h as usize));
    let inv = 1.0 / f64::from(w);
    let strokes =
        [((0.361, 0.394), (0.526, 0.260)), ((0.526, 0.260), (0.526, 0.742)), ((0.372, 0.742), (0.668, 0.742))];

    for y in 0..h {
        raw.push(0); // PNG filter: None.
        let fy = (f64::from(y) + 0.5) * inv;
        for x in 0..w {
            let fx = (f64::from(x) + 0.5) * inv;
            let distance = strokes.iter().fold(f64::INFINITY, |nearest, &((ax, ay), (bx, by))| {
                let (dx, dy) = (bx - ax, by - ay);
                let at = (((fx - ax) * dx + (fy - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
                nearest.min((fx - ax - at * dx).hypot(fy - ay - at * dy))
            });
            let coverage = ((0.066 - distance) / inv + 0.5).clamp(0.0, 1.0);
            let glow = (1.0 - (fx - 0.27).hypot(fy - 0.19) * 1.18).max(0.0).powi(2);
            let background = [10.0 + 14.0 * glow, 24.0 + 47.0 * glow, 27.0 + 43.0 * glow];
            let mark = [111.0 + 133.0 * (1.0 - fy), 216.0 + 37.0 * (1.0 - fy), 175.0 + 74.0 * (1.0 - fy)];
            for (background, mark) in background.into_iter().zip(mark) {
                raw.push((background + (mark - background) * coverage).round() as u8);
            }
        }
    }

    let mut png = Vec::with_capacity(raw.len() + 128);
    png.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]);
    let mut ihdr = [0u8; 13];
    ihdr[0..4].copy_from_slice(&w.to_be_bytes());
    ihdr[4..8].copy_from_slice(&h.to_be_bytes());
    ihdr[8] = 8; // bit depth
    ihdr[9] = 2; // RGB
    push_png_chunk(&mut png, b"IHDR", &ihdr);
    let idat = zlib_stored(&raw);
    push_png_chunk(&mut png, b"IDAT", &idat);
    push_png_chunk(&mut png, b"IEND", &[]);
    png
}

fn write_png_atomic(destination: &Path, bytes: &[u8]) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let name = destination.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = destination.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    let _ = fs::remove_file(&tmp);
    fs::write(&tmp, bytes).map_err(|e| format!("{}: {e}", tmp.display()))?;
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o644)).map_err(|e| format!("{}: {e}", tmp.display()))?;
    fs::rename(&tmp, destination).map_err(|e| format!("{} -> {}: {e}", tmp.display(), destination.display()))
}

fn android_netbench(ctx: &Ctx, unit: &GuestUnit) -> Result<PathBuf> {
    let (ndk, tools) = crate::build_runtime::android_ndk().map_err(|e| e.to_string())?;
    let cc = tools.join("aarch64-linux-android30-clang");
    let stamp = unit_stamp(unit, &ndk, &tools, "netbench-android30-static-v1")?;
    let dir = ctx.cache.join("guest/android").join(stamp);
    let cached = dir.join("netbench");
    let dest = ctx.out.join("bench/netbench-android");
    if cached.is_file() && crate::build_ikernel::stage(&cached, &dest).is_ok() {
        return Ok(dest);
    }
    fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let tmp = dir.join(format!("netbench.{}.tmp", std::process::id()));
    let mut cmd = Command::new(cc);
    cmd.args(&unit.flags).args(["-std=c11", "-static"]).args(&unit.sources).arg("-o").arg(&tmp);
    let result = logged(&mut cmd, &ctx.cache.join("logs/netbench-android.log"), "build Android TCP benchmark", |_| {})
        .and_then(|()| crate::build_ikernel::stage(&tmp, &cached));
    let _ = fs::remove_file(&tmp);
    result?;
    crate::build_ikernel::stage(&cached, &dest)?;
    Ok(dest)
}

fn build_installer(ctx: &Ctx) -> Result<PathBuf> {
    let xtool = Command::new("xtool")
        .args(["sdk", "status"])
        .output()
        .is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).contains("Darwin SDK is installed"));
    if xtool {
        let cache = ctx.root.join(crate::jailbreak::CACHE_REL_DIR);
        fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
        let guest = cache.join("xtool-stage");
        crate::jailbreak::stage_oneinstaller(&cache, &guest, None)?;
        let dest = guest.join("Applications/OneInstaller.app");
        crate::build_oneinstaller::build(ctx, &dest)?;
        let output = ctx.out.join("guest/Applications/OneInstaller.app");
        crate::build_ikernel::copy_bundle_dir(&dest, &output)?;
        return Ok(output);
    }
    let project = ctx.root.join("userland/OneInstaller");
    let src = project.join("TrollStoreLite");
    let helper_src = project.join("RootHelper");
    if !src.join("Makefile").is_file() || !helper_src.join("Makefile").is_file() {
        return Err(
            "userland/OneInstaller is not checked out: git submodule update --init userland/OneInstaller".to_owned()
        );
    }
    let theos = match std::env::var_os("THEOS") {
        Some(t) => PathBuf::from(t),
        None => {
            let home = std::env::var_os("HOME").ok_or_else(|| "HOME is not set".to_owned())?;
            Path::new(&home).join(".theos")
        }
    };
    job::step("build OneInstaller root helper (Theos)");
    let status = Command::new("make")
        .current_dir(&helper_src)
        .env("THEOS", &theos)
        .args(["DEBUG=0", "TROLLSTORE_LITE=1"])
        .status()
        .map_err(|e| format!("run make in {}: {e}", helper_src.display()))?;
    if !status.success() {
        return Err("Theos build of OneInstaller root helper failed".to_owned());
    }
    let helper = helper_src.join(".theos/obj/trollstorehelper_lite");
    if !helper.is_file() {
        return Err(format!("missing OneInstaller root helper at {}", helper.display()));
    }
    job::step("build OneInstaller (Theos)");
    let status = Command::new("make")
        .current_dir(&src)
        .env("THEOS", &theos)
        .env("TARGET", "iphone:clang:27.2:26.0")
        .status()
        .map_err(|e| format!("run make in {}: {e}", src.display()))?;
    if !status.success() {
        return Err("Theos build of userland/OneInstaller failed".to_owned());
    }
    let app = src.join(".theos/obj/iphone/debug/TrollStoreLite.app");
    let app = if app.join("Info.plist").is_file() { app } else { src.join(".theos/obj/debug/TrollStoreLite.app") };
    if !app.join("Info.plist").is_file() {
        return Err(format!("no TrollStoreLite.app under {}", app.display()));
    }
    let dest = ctx.out.join("guest/Applications/OneInstaller.app");
    let _ = fs::remove_dir_all(&dest);
    fs::create_dir_all(dest.parent().expect("Applications dir")).map_err(|e| e.to_string())?;
    let status = Command::new("/bin/cp")
        .arg("-R")
        .arg(&app)
        .arg(&dest)
        .status()
        .map_err(|e| format!("cp {}: {e}", app.display()))?;
    if !status.success() {
        return Err(format!("failed to copy {}", app.display()));
    }
    fs::copy(&helper, dest.join("trollstorehelper"))
        .map_err(|e| format!("stage OneInstaller root helper {}: {e}", helper.display()))?;

    Ok(dest)
}

pub(crate) fn build(ctx: &Ctx) -> Result<Vec<PathBuf>> {
    let parts = resolve_parts(&ctx.guest_parts);
    let ios_parts: Vec<GuestPart> =
        parts.iter().copied().filter(|p| !is_mac_guest_part(*p) && *p != GuestPart::Oneinstaller).collect();
    let mut mac_parts: Vec<GuestPart> = parts.iter().copied().filter(|p| is_mac_guest_part(*p)).collect();
    if mac_parts.is_empty() && ctx.guest_parts.is_empty() && crate::build_ikernel::resolve_macos_sdk(&ctx.root).is_ok()
    {
        mac_parts.extend([GuestPart::AudioMac, GuestPart::DnsMac, GuestPart::MacInput]);
    }
    let needs_idroid = !mac_parts.is_empty()
        || parts.iter().any(|p| {
            !matches!(
                p,
                GuestPart::Oneinstaller
                    | GuestPart::Gpsd
                    | GuestPart::UltraIsland
                    | GuestPart::BootGuard
                    | GuestPart::Passcode
                    | GuestPart::FaceId
                    | GuestPart::CameraZoom
                    | GuestPart::OneiosApp
                    | GuestPart::Netbench
            )
        });
    let idroid_src = if needs_idroid { ctx.source()? } else { ctx.root.clone() };
    let mut outputs = Vec::new();

    if parts.contains(&GuestPart::Oneinstaller) {
        let dest = build_installer(ctx)?;
        outputs.push(dest.join("TrollStoreLite"));
        outputs.push(dest.join("trollstorehelper"));
    }

    if !ios_parts.is_empty() {
        let clang = ctx.root.join("scripts/ios/ios-clang");
        if !oneios_ios::is_executable(&clang) {
            return Err(format!("missing iOS clang wrapper at {}", clang.display()));
        }
        let ios = IosEnv::load(&ctx.root).map_err(|e| e.to_string())?;
        let allocate = ios_allocator(&ctx.root)?;
        let ios_min = std::env::var("IOS_MIN").unwrap_or_else(|_| "27.0".to_owned());

        let metallib =
            if ios_parts.contains(&GuestPart::Tests) { resolve_metallib(ctx, &idroid_src, &ios_min)? } else { None };

        let (units, skipped) =
            plan_units(&ctx.root, &idroid_src, &ctx.cache, &ios_parts, &ios_min, metallib.as_deref(), ctx.fwprep_ref)?;
        if !skipped.is_empty() {
            eprintln!(
                "build ikernel: guest: skipping {} (missing tests/guest/metaltri.metal and IOS_METALLIB)",
                skipped.join(", ")
            );
        }

        let reader = units.iter().find_map(|unit| location_reader(unit, &ctx.out));
        let total = units.len() + usize::from(reader.is_some());
        job::step(&format!("compile & sign iKernel guest ({total} binaries)"));
        let progress = job::Progress::new("build ikernel guest", "binaries", total as u64);
        let results: Vec<Mutex<Option<Vec<PathBuf>>>> = (0..units.len()).map(|_| Mutex::new(None)).collect();
        let indexed: Vec<(usize, &GuestUnit)> = units.iter().enumerate().collect();

        let status = run_parallel(&indexed, ctx.jobs, |(idx, unit)| {
            let mut built = build_unit(ctx, &ios, GuestInput::Clang(&clang), &allocate, unit)?;
            if let Some(reader) = reader.as_ref().filter(|_| unit.cache_key == "test-location") {
                built.extend(build_unit(ctx, &ios, GuestInput::Linked, &allocate, reader)?);
                progress.add(1);
            }
            if unit.cache_key == "netbench" {
                if ctx.guest_parts.is_empty() && crate::build_runtime::android_ndk().is_err() {
                    eprintln!("build ikernel: guest: skipping Android netbench peer (no Android NDK)");
                } else {
                    built.push(android_netbench(ctx, unit)?);
                }
            }
            *results[*idx].lock().unwrap() = Some(built);
            progress.add(1);
            Ok(())
        });
        if status.is_ok() {
            progress.finish();
        }
        status?;

        for slot in results {
            if let Some(paths) = slot.into_inner().unwrap() {
                outputs.extend(paths);
            }
        }
    }

    if !mac_parts.is_empty() {
        let mac_sdk = crate::build_ikernel::resolve_macos_sdk(&ctx.root)?;
        let cross = if cfg!(target_os = "macos") {
            None
        } else {
            Some(crate::build_ikernel::MacCrossToolchain::load(&ctx.root, mac_sdk.clone())?)
        };
        let mac_units = plan_mac_units(&idroid_src, &mac_parts)?;
        job::step(&format!("compile & sign macOS guest ({} binaries)", mac_units.len()));
        for unit in &mac_units {
            outputs.extend(build_mac_unit(ctx, &mac_sdk, cross.as_ref(), unit)?);
        }
    }

    Ok(outputs)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn audio_source() -> String {
        // (both fixtures have this line of the driver; the source has it once)
        let line = "static bool mic_available(void) { return gMic >= 0 && gDemand >= 0; }\n";
        format!("{AUDIO_FIXTURE}{}", MIC_FIXTURE.replacen(line, "", 1))
    }

    // The lines of the pinned driver that `patch_audio_mic` edits.
    const MIC_FIXTURE: &str = r#"
#include <stdatomic.h>
enum {
  kObjMic, kObjInput, kObjSource
};
static bool mic_available(void) { return gMic >= 0 && gDemand >= 0; }
  const bool input = object == kObjInput || object == kObjMic || object == kObjSource;
    case kObjSource:
      switch (a->mSelector) {
        case kAudioSelectorControlPropertyCurrentItem:
        case kAudioSelectorControlPropertyAvailableItems: PUT(UInt32, 1);
        case kAudioSelectorControlPropertyItemName: PUT(CFStringRef, CFSTR("Bottom"));
            static const AudioObjectID children[] = {kObjMic, kObjSource};
            return put_array(children, present ? 2 : 0, sizeof(AudioObjectID), inSize, outSize, out);
          static const AudioObjectID source = kObjSource;
          return put_array(&source, input && present, sizeof(AudioObjectID), inSize, outSize, out);
  if ((object == kObjInput || object == kObjMic) && !mic_available()) return false;
    case kAudioStreamPropertyIsActive:
      return kAudioHardwareNoError;
#if IDROID_AUDIO_MAC
      close(gMic);
      gMic = -1;
    }
  }
#endif
      read(gMic, mainBuffer, size);
"#;

    const AUDIO_FIXTURE: &str = r#"
static int gSpeaker = -1;
static int gMic = -1, gDemand = -1;
static int gLog;
static bool mic_available(void) { return gMic >= 0 && gDemand >= 0; }
static void initialize_microphone(void) {
  gMic = open("/dev/idroid-mic-pcm", O_RDONLY | O_NONBLOCK | O_CLOEXEC);
  if (gMic >= 0) {
    gDemand = open("/dev/idroid-mic-demand", O_RDWR | O_NONBLOCK | O_CLOEXEC);
    if (gDemand < 0) {
      close(gMic);
      gMic = -1;
    }
  }
}
static const Format kFormat = {32, 8, 1, 8}, kStereoFormat = {16, kBytesPerFrame, 1, kBytesPerFrame};
static Format gSpeakerFormat;
static void init_speaker_format(void) {
  gSpeakerFormat = kFormat;
}
static void start(void) {
  const uint32_t format[4] = {0x55414449, 48000, 2, gSpeakerFormat.mBitsPerChannel};
  if (gSpeaker >= 0) write(gSpeaker, format, sizeof format);
}
static void mix(const void *mainBuffer, unsigned frames) {
  if (gSpeaker >= 0) write(gSpeaker, mainBuffer, (size_t)frames * gSpeakerFormat.mBytesPerFrame);
}
static bool accepts(const Format *f, const Format *own, int object) {
  return f->mBitsPerChannel == own->mBitsPerChannel;
}
static UInt32 gIOClients[kDeviceCount];
static UInt64 gAnchorHostTime[kDeviceCount], gPeriods[kDeviceCount];
static Float64 gHostTicksPerFrame;
static void start_clock(int i) {
  if (gIOClients[i]++ == 0) {
    gPeriods[i] = 0;
    gAnchorHostTime[i] = mach_absolute_time();
  }
}
static void stop_clock(int i) {
  if (gIOClients[i]) --gIOClients[i];
}
static void stamp(int i, Float64 *outSampleTime, UInt64 *outHostTime, UInt64 *outSeed) {
  const Float64 ticks_per_period = gHostTicksPerFrame * kPeriodFrames;
  UInt64 now = mach_absolute_time();
  if (gAnchorHostTime[i] && ticks_per_period > 0 && now > gAnchorHostTime[i]) {
    UInt64 periods = (UInt64)((now - gAnchorHostTime[i]) / ticks_per_period);
    if (periods > gPeriods[i]) gPeriods[i] = periods;
  }
  *outSampleTime = (Float64)(gPeriods[i] * kPeriodFrames);
  *outHostTime = gAnchorHostTime[i] + (UInt64)(gPeriods[i] * ticks_per_period);
  *outSeed = 1;
}
"#;

    const DNS_FIXTURE: &str = r#"#include <xpc/xpc.h>
int main(void) { mach_listener("com.apple.dnssd.service"); }
enum { kDnsHeader = 12 };
static int answer(const char *name, size_t name_len, int type, int qclass, int rcode) {
  unsigned char out[4] = {0, 0, 0, 0x80};
  if (!rcode && type == 1 && qclass == 1 && name_len) {
    uint32_t addresses[16];
    size_t size = sizeof addresses;
    if (sysctlbyname("net.idroid.resolve4", addresses, &size, name, name_len)) size = 0;
    if (size) return -(int)(size / 4);
  }
  assert(out[3] & 0x80);
  return out[3] & 15;
}
static const char *queue = "dev.idroid.dns.udp";
struct Lease { struct in_addr addr, mask, router; };
static void choose(struct Lease *lease, struct ifaddrs *list) {
  for (struct ifaddrs* i = list; i; i = i->ifa_next) {
    if (strcmp(i->ifa_name, "en0") || !i->ifa_addr || i->ifa_addr->sa_family != AF_INET) continue;
    lease->addr = ((struct sockaddr_in*)i->ifa_addr)->sin_addr;
    if (i->ifa_netmask) lease->mask = ((struct sockaddr_in*)i->ifa_netmask)->sin_addr;
    break;
  }
}
// if_nametoindex("en0")
// Sets en0's service (lease)
static void publish_service(void) { still_published(store); }
"#;

    #[cfg(unix)]
    #[test]
    fn dns_bridge_retains_upstream_udp_loopback_without_xpc() {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../external/ikernel-oneios/guest/dns/idroid-dns.c");
        if !path.is_file() {
            return;
        }
        let source = fs::read_to_string(path).unwrap();
        let patched = patch_dns_bridge(&source).unwrap();
        if source.contains("static bool localhost_name(") {
            for token in [
                "static bool localhost_name(",
                "htonl(INADDR_LOOPBACK)",
                "type == kTypeAAAA && local",
                "found == (size_t)-1",
            ] {
                assert!(patched.contains(token), "{token}");
            }
        }
        assert!(!patched.contains("xpc_connection_t"));
        assert!(patched.contains("REFUSED"));
    }

    #[cfg(unix)]
    #[test]
    fn dns_bridge_keeps_unicast_and_never_forwards_local_names() {
        let patched = patch_dns_bridge(DNS_FIXTURE).unwrap();
        assert!(!patched.contains("com.apple.dnssd.service"));
        assert!(patched.contains(oneios_phone::ikernel::DNS_UDP_MARKER));
        assert!(patched.contains(r#"if_nametoindex(lease->cellular ? "pdp_ip0" : "en0")"#));
        assert!(patched.contains(r#"lease->cellular ? CFSTR("pdp_ip0") : CFSTR("en0")"#));
        assert!(!patched.contains("still_published(store)"));
        assert!(patch_dns_bridge(&DNS_FIXTURE.replace("still_published(store)", "")).is_err());
        assert!(patch_dns_bridge(&DNS_FIXTURE.replace("type == 1", "type == 2")).is_err());
        assert!(patch_dns_bridge(&DNS_FIXTURE.replace("size = 0;", "size = 4;")).is_err());
        let source = [
            r#"#include <assert.h>
#include <ifaddrs.h>
#include <netinet/in.h>
#include <string.h>
#include <strings.h>
static int calls, fail;
static size_t count;
#define sysctlbyname fixture_sysctl
static int fixture_sysctl(const char *oid, uint32_t *out, size_t *size, const char *name, size_t name_len) {
  assert(!strcmp(oid, "net.idroid.resolve4"));
  assert(!strcmp(name, "notlocal.") || !strcmp(name, "local.example."));
  assert(name_len == strlen(name) && *size >= count * 4);
  ++calls;
  if (fail) return -1;
  *size = count * 4;
  memset(out, 0, *size);
  return 0;
}
"#,
            &patched[patched.find("enum { kDnsHeader").unwrap()..patched.find("// if_nametoindex").unwrap()],
            r#"
#define query(name, type) answer(name, sizeof(name) - 1, type, 1, 0)
int main(void) {
  assert(query("local.", 1) == 5);
  assert(query("tv.LoCaL.", 1) == 5);
  assert(query("_airplay._tcp.local.", 33) == 5);
  assert(query("example.", 28) == 0 && !calls);
  fail = 1;
  assert(query("notlocal.", 1) == 2 && calls == 1);
  fail = 0;
  assert(query("notlocal.", 1) == 0 && calls == 2);
  count = 2;
  assert(query("notlocal.", 1) == -2 && query("local.example.", 1) == -2 && calls == 4);
  struct sockaddr_in a = {.sin_family = AF_INET, .sin_addr.s_addr = htonl(0xc0000201)};
  struct ifaddrs wifi = {.ifa_name = "en0", .ifa_addr = (struct sockaddr *)&a};
  struct ifaddrs cell = {.ifa_name = "pdp_ip0", .ifa_addr = (struct sockaddr *)&a};
  struct Lease lease = {0};
  choose(&lease, NULL);
  assert(!lease.addr.s_addr);
  choose(&lease, &cell);
  assert(lease.addr.s_addr && lease.cellular);
  cell.ifa_next = &wifi;
  choose(&lease, &cell);
  assert(lease.addr.s_addr && !lease.cellular);
  a.sin_addr.s_addr = htonl(0xa9fe0102);
  lease = (struct Lease){0};
  choose(&lease, &wifi);
  assert(!lease.addr.s_addr);
  return 0;
}
"#,
        ]
        .concat();
        let dir = std::env::temp_dir().join(format!("oneios-dns-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let src = dir.join("test.c");
        let bin = dir.join("test");
        fs::write(&src, source).unwrap();
        assert!(Command::new("cc").arg(&src).arg("-o").arg(&bin).status().unwrap().success());
        assert!(Command::new(bin).status().unwrap().success());
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn dns_bridge_reconciles_configured_en0_lease_with_core_foundation() {
        // SystemConfiguration isn't available on Linux. Test the real CF dictionary
        // changes on macOS and with Swift's CoreFoundation when present on Linux.
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../userland/ikernel-dns");
        let bin = std::env::temp_dir().join(format!("oneios-dns-lease-test-{}", std::process::id()));
        let mut cc = Command::new("clang");
        cc.current_dir(dir).args(["-fblocks", "-Wall", "-Wextra", "-Werror", "test_lease.c", "-o"]).arg(&bin);
        if cfg!(target_os = "macos") {
            cc.args(["-framework", "CoreFoundation"]);
        } else {
            let Ok(swift) = Command::new("swiftc").arg("-print-target-info").output() else {
                eprintln!("Skipping the CoreFoundation fixture because swiftc is unavailable");
                return;
            };
            let info: serde_json::Value = serde_json::from_slice(&swift.stdout).unwrap();
            let include = Path::new(info["paths"]["runtimeResourcePath"].as_str().unwrap());
            let lib = include.join("linux");
            cc.arg("-isystem").arg(include).arg("-L").arg(&lib).arg(format!("-Wl,-rpath,{}", lib.display()));
            cc.args(["-lFoundation", "-lBlocksRuntime"]);
        }
        assert!(cc.status().unwrap().success());
        let result = Command::new(&bin).status().unwrap();
        fs::remove_file(bin).unwrap();
        assert!(result.success());
    }

    fn write_fixture_idroid(root: &Path) {
        for (rel, content) in [
            ("guest/audio/idroid_audio.c", audio_source().as_str()),
            (
                "guest/audio/Info.plist",
                "<plist><dict><key>CFBundleIdentifier</key><string>dev.idroid.audio</string></dict></plist>",
            ),
            (
                "guest/camera/provider.m",
                concat!(
                    "#import <Foundation/Foundation.h>\n",
                    "static NSArray *stream_outputs(NSDictionary *props, bool *hasStill, bool starting) {\n",
                    "  NSDictionary *enabled = props[@\"VideoOutputsEnabled\"];\n",
                    "  for (NSString *name in enabled) {\n",
                    "    if (![enabled[name] boolValue]) continue;\n",
                    "    *hasStill |= still;\n",
                    "  }\n",
                    "  return @[];\n",
                    "}\n",
                    "struct StreamState {\n",
                    "  bool front;\n",
                    "  int control; /* fd + 1 while active, zero-initialized by Core Media */\n",
                    "};\n",
                    "static int stream_copy(CFTypeRef o, CFStringRef k, CFAllocatorRef a,\n",
                    "                       CFTypeRef *out) {\n",
                    "  NSDictionary *configuration =\n",
                    "      @{@\"Width\" : @(state->width),\n",
                    "        @\"Height\" : @(state->height),\n",
                    "        @\"PixelFormat\" : @0x34323076};\n",
                    "  NSDictionary *values = @{\n",
                    "    @\"VideoOutputsColorInfo\" :\n",
                    "        @{@\"PrimaryScaler\" : empty, @\"StillImage\" : empty},\n",
                    "    @\"MultipleOutputSupportEnabled\" : @YES,\n",
                    "    @\"VideoOutputConfigurations\" :\n",
                    "        @{@\"PrimaryScaler\" : configuration, @\"StillImage\" : configuration},\n",
                    "    @\"SupportedColorSpaces\" : @[ @0 ],\n",
                    "    @\"FormatIndex\" : @0,\n",
                    "    @\"PortType\" : state->front ? @\"PortTypeFront\" : @\"PortTypeBack\",\n",
                    "    @\"UniqueID\" : state->front ? @\"Front Camera\" : @\"Back Camera\"\n",
                    "  };\n",
                    "    for (NSString *name in @[@\"PixelSize\", @\"FocalLength\", @\"LensFNumber\"])\n",
                    "      if (state->properties[name]) props[name] = empty;\n",
                    "    props[@\"SupportedFormatsArray\"] = [NSDictionary dictionary];\n",
                    "    NSDictionary *output = @{\n",
                    "      @\"NativeWidth\" : @(state->width),\n",
                    "      @\"NativeHeight\" : @(state->height),\n",
                    "      @\"SupportedPixelFormats\" : @[ @0x34323076, @0x34323066 ]\n",
                    "    };\n",
                    "    if (fmt) {\n",
                    "      *out = CFRetain((CFTypeRef) @[ @{\n",
                    "        @\"SupportedOutputs\" :\n",
                    "            @{@\"PrimaryScaler\" : output, @\"StillImage\" : output},\n",
                    "  return 0;\n",
                    "}\n",
                    "static int set(CFTypeRef o, CFStringRef k, CFTypeRef v) {\n",
                    "  if (CFEqual(k, CFSTR(\"FormatIndex\")))\n",
                    "    return [(NSNumber *)v intValue] == 0 ? 0 : -12784;\n",
                    "  struct StreamState *state = CMBaseObjectGetDerivedStorage(o);\n",
                    "  if (CFEqual(k, CFSTR(\"TorchLevel\")))\n",
                    "    return torch_set_level(state, v);\n",
                    "  return 0;\n",
                    "}\n",
                    "static void pump(void) {\n",
                    "      staleControl = state->control - 1;\n",
                    "    int64_t first = 0;\n",
                    "    CMTime base = kCMTimeInvalid;\n",
                    "    // The viewfinder and recorder both retain buffers from this continuous output.\n",
                    "    // Bound the backlog without limiting individual still requests.\n",
                    "    NSDictionary *captureLimits = @{(id)kCVPixelBufferPoolAllocationThresholdKey : @6};\n",
                    "    // VT holds source buffers while MediaCodec starts and returns its parameter sets.\n",
                    "    // Allow up to 400 ms more at 30 fps, including the first replies after setup.\n",
                    "    NSDictionary *startupLimits = @{(id)kCVPixelBufferPoolAllocationThresholdKey : @18};\n",
                    "    int drainFrames = 0;\n",
                    "    while (buf && active) {\n",
                    "      uint8_t tag = 0;\n",
                    "      if (!read_all(fd, &tag, 1) || tag > 1) break;\n",
                    "      int frameWidth = sizes[tag].width, frameHeight = sizes[tag].height;\n",
                    "      if (!read_all(fd, buf, 8 + (size_t)frameWidth * frameHeight * 3 / 2)) break;\n",
                    "      @autoreleasepool {\n",
                    "        NSArray *previous = nil;\n",
                    "        pthread_mutex_lock(&state->lock);\n",
                    "        active = (state->session == session && state->control != 0);\n",
                    "        if (active && (!outputs || state->outputsChanged)) {\n",
                    "          previous = outputs;\n",
                    "          outputs = [stream_outputs(state->properties, &state->hasStillOutput, false) retain];\n",
                    "          state->outputsChanged = false;\n",
                    "        }\n",
                    "        pthread_mutex_unlock(&state->lock);\n",
                    "        [previous release];\n",
                    "        if (!active) break;\n",
                    "        int64_t ts;\n",
                    "        memcpy(&ts, buf, sizeof(ts));\n",
                    "        if (!first) {\n",
                    "          first = ts;\n",
                    "          base = CMClockGetTime(CMClockGetHostTimeClock());\n",
                    "        }\n",
                    "        CMTime pts = CMTimeAdd(base, CMTimeMake(ts - first, 1000000000));\n",
                    "        NSDictionary *limits = captureLimits;\n",
                    "        if (tag == 0) {\n",
                    "          if (cameraEncoderStarting()) {\n",
                    "            drainFrames = 3;\n",
                    "            limits = startupLimits;\n",
                    "          } else if (drainFrames) {\n",
                    "            --drainFrames;\n",
                    "            limits = startupLimits;\n",
                    "          }\n",
                    "        }\n",
                    "        for (NSDictionary *output in outputs) {\n",
                    "          BOOL still = [output[@\"StillImage\"] boolValue];\n",
                    "          if (still != (tag == 1))\n",
                    "            continue;\n",
                    "          CVPixelBufferPoolRef pool = (CVPixelBufferPoolRef)output[@\"BufferPool\"];\n",
                    "          FrameHandler emit = output[@\"PixelBufferHandler\"];\n",
                    "          CVPixelBufferRef pixel = NULL;\n",
                    "          if (CVPixelBufferPoolCreatePixelBufferWithAuxAttributes(\n",
                    "                  NULL, pool, still ? NULL : (CFDictionaryRef)limits, &pixel))\n",
                    "            continue;  // a busy pool must not starve the other consumers\n",
                    "          OSType format = CVPixelBufferGetPixelFormatType(pixel);\n",
                    "          if ((format != kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange &&\n",
                    "               format != kCVPixelFormatType_420YpCbCr8BiPlanarFullRange) ||\n",
                    "              !fill_nv12(pixel, buf + 8, frameWidth, frameHeight)) {\n",
                    "            CVPixelBufferRelease(pixel);\n",
                    "            continue;\n",
                    "          }\n",
                    "          CVBufferSetAttachment(pixel, kCVImageBufferYCbCrMatrixKey,\n",
                    "                                kCVImageBufferYCbCrMatrix_ITU_R_601_4,\n",
                    "                                kCVAttachmentMode_ShouldPropagate);\n",
                    "          CVBufferSetAttachment(pixel, CFSTR(\"MetadataDictionary\"),\n",
                    "                                (CFTypeRef) @{@\"PortType\" : front ? @\"PortTypeFront\" : @\"PortTypeBack\"},\n",
                    "                                kCVAttachmentMode_ShouldPropagate);\n",
                    "          emit(pixel, pts);\n",
                    "          if (output == outputs.firstObject)\n",
                    "            count++;\n",
                    "          CVPixelBufferRelease(pixel);\n",
                    "          // A handler can stop its own stream without waiting for the pump.\n",
                    "          if (output != outputs.lastObject) {\n",
                    "            pthread_mutex_lock(&state->lock);\n",
                    "            active = state->session == session && state->control != 0;\n",
                    "            pthread_mutex_unlock(&state->lock);\n",
                    "            if (!active) break;\n",
                    "          }\n",
                    "        }\n",
                    "      }\n",
                    "    }\n",
                    "  state->pumping = false;\n",
                    "  pthread_cond_broadcast(&state->done);\n",
                    "  pthread_mutex_unlock(&state->lock);\n",
                    "  if (staleControl >= 0) close(staleControl);\n",
                    "}\n",
                    "static int start_stream(CFTypeRef stream) {\n",
                    "  struct StreamState *state = CMBaseObjectGetDerivedStorage(stream);\n",
                    "  pthread_mutex_lock(&state->lock);\n",
                    "  bool front = state->front;\n",
                    "  uint64_t expectedSession = state->session;\n",
                    "  pthread_mutex_unlock(&state->lock);\n",
                    "\n",
                    "  int fd = open(front ? \"/dev/idroid-camera-front-stream\" : \"/dev/idroid-camera-stream\",\n",
                    "                O_RDWR | O_CLOEXEC);\n",
                    "  if (fd < 0) {\n",
                    "    perror(\"camera-provider open\");\n",
                    "    return -12780;\n",
                    "  }\n",
                    "  int control = fcntl(fd, F_DUPFD_CLOEXEC, 0);\n",
                    "  if (control < 0) {\n",
                    "    close(fd);\n",
                    "    return -12780;\n",
                    "  }\n",
                    "  state->control = control + 1;\n",
                    "  state->pumping = true;\n",
                    "  return 0;\n",
                    "}\n",
                    "static int stop_stream(CFTypeRef stream) {\n",
                    "  int fd = state->control ? state->control - 1 : -1;\n",
                    "  state->control = 0;\n",
                    "  return 0;\n",
                    "}\n",
                    "static void stream_dispose(void) {\n",
                    "  [state->properties release];\n",
                    "  state->properties = nil;\n",
                    "}\n",
                    "static const uintptr_t device_methods[24] = {1};\n",
                    "static int device_copy(CFTypeRef o, CFStringRef k, CFAllocatorRef a,\n",
                    "                       CFTypeRef *out) {\n",
                    "  (void)a;\n",
                    "  *out = NULL;\n",
                    "  if (CFEqual(k, CFSTR(\"SupportedPropertiesDictionary\")))\n",
                    "    *out = CFRetain((CFTypeRef) @{\n",
                    "      @\"StreamArray\" : [NSDictionary dictionary],\n",
                    "      @\"Clock\" : [NSDictionary dictionary]\n",
                    "    });\n",
                    "  else if (CFEqual(k, CFSTR(\"Clock\")))\n",
                    "    *out = CFRetain(CMClockGetHostTimeClock());\n",
                    "  else if (CFEqual(k, CFSTR(\"StreamArray\")))\n",
                    "    *out = CFRetain(*(CFArrayRef *)CMBaseObjectGetDerivedStorage(o));\n",
                    "  return *out ? 0 : -12784;\n",
                    "}\n",
                    "static void dispose(CFTypeRef dev) {\n",
                    "  CFArrayRef arr = *(CFArrayRef *)CMBaseObjectGetDerivedStorage(dev);\n",
                    "  if (arr)\n",
                    "    CFRelease(arr);\n",
                    "}\n",
                    "static const struct Base dev_base = {.version = 1,\n",
                    "                                     .storage = sizeof(CFArrayRef),\n",
                    "                                     .copy = device_copy,\n",
                    "                                     .invalidate = stop,\n",
                    "                                     .finalize = dispose};\n",
                    "static const struct Table dev_table = {NULL, &dev_base, device_methods};\n",
                    "int ISPCaptureDeviceCreate(CFAllocatorRef alloc, CFTypeRef deviceID,\n",
                    "                           CFTypeRef *out) {\n",
                    "  (void)deviceID;\n",
                    "  NSDictionary *profile = [NSDictionary dictionaryWithContentsOfFile:\n",
                    "      @\"/System/Library/PrivateFrameworks/CMCapture.framework/D27/AVCaptureSession.plist\"];\n",
                    "  NSMutableArray *streams = [NSMutableArray array];\n",
                    "  NSArray *devices = profile[@\"AVCaptureDevices\"];\n",
                    "  for (NSDictionary *device in devices) {\n",
                    "    NSString *name = device[@\"uniqueName\"];\n",
                    "    BOOL front = [name isEqualToString:@\"Front Camera\"];\n",
                    "    if (!front && ![name isEqualToString:@\"Back Camera\"]) continue;\n",
                    "    NSDictionary *formats = device[@\"MultiStream\"][@\"FigCaptureStreamFormats\"];\n",
                    "    // Prepared profiles have one physical stream format per wide-angle lens.\n",
                    "    NSDictionary *format = formats.count == 1 ? [formats allValues].firstObject : nil;\n",
                    "    if (!format) continue;\n",
                    "    CFTypeRef stream = NULL;\n",
                    "    int err = CMDerivedObjectCreate(alloc, &stream_table, FigCaptureStreamGetClassID(), &stream);\n",
                    "    if (err) return err;\n",
                    "    struct StreamState *state = CMBaseObjectGetDerivedStorage(stream);\n",
                    "    pthread_mutex_init(&state->lock, NULL);\n",
                    "    pthread_cond_init(&state->done, NULL);\n",
                    "    state->lockInit = true;\n",
                    "    state->width = [format[@\"SensorWidth\"] intValue];\n",
                    "    state->height = [format[@\"SensorHeight\"] intValue];\n",
                    "    state->front = front;\n",
                    "    state->properties = [device[@\"iDroidLensProperties\"] mutableCopy];\n",
                    "    [streams addObject:(id)stream];\n",
                    "    CFRelease(stream);\n",
                    "  }\n",
                    "  int err = CMDerivedObjectCreate(alloc, &dev_table, FigCaptureDeviceGetClassID(), out);\n",
                    "  if (!err)\n",
                    "    *(CFArrayRef *)CMBaseObjectGetDerivedStorage(*out) = CFArrayCreateCopy(alloc, (CFArrayRef)streams);\n",
                    "  return 0;\n",
                    "}\n"
                ),
            ),
            ("guest/camera/preview-layer.m", "#include \"nv12.h\"\nvoid preview(void) {}\n"),
            ("guest/camera/nv12.h", "#define PREVIEW_TILING kvImageDoNotTile\n"),
            ("guest/clipboard/main.m", "int main(void) { return 0; }\n"),
            (
                "guest/clipboard/Info.plist",
                "<plist><dict><key>CFBundleIdentifier</key><string>dev.idroid.clip</string></dict></plist>",
            ),
            ("guest/dns/idroid-dns.c", DNS_FIXTURE),
            ("userland/ikernel-dns/entitlements.plist", include_str!("../../../../../userland/ikernel-dns/entitlements.plist")),
            (
                "guest/dns/idroid-dns.entitlements",
                r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
  <key>com.apple.SystemConfiguration.SCDynamicStore-write-access</key>
  <dict><key>keys</key><array>
    <string>State:/Network/Service/dev.idroid.en0/IPv4</string>
    <string>State:/Network/Service/dev.idroid.en0/DNS</string>
  </array></dict>
</dict></plist>"#,
            ),
            ("guest/installer/idroid-installd.m", "/private/var/mobile/Media/iDroidInbox\nif ([n hasPrefix:@\".\"] || [n hasSuffix:@\".part\"]) continue;\nBOOL tracked = trackedInstall(entry);\nreturn [text writeToFile:file atomically:YES encoding:NSUTF8StringEncoding error:nil];\nint main(int argc, char **argv) {}"),
            ("userland/OneiOSApp/LinuxUIKit/OneiOSAppsTab.m", ""),
            ("userland/OneiOSApp/LinuxUIKit/OneiOSAppsTab.h", ""),
            ("userland/OneiOSApp/LinuxUIKit/OneiOSImport.m", ""),
            ("userland/OneiOSApp/LinuxUIKit/OneiOSImport.h", ""),
            ("userland/ultra-island/ultra_island_geometry.c", ""),
            ("userland/ultra-island/UltraIslandTweak.m", ""),
            ("userland/vpn-auth/OneiOSVPNAuth.m", ""),
            ("userland/boot-guard/oneios_boot_guard.c", ""),
            ("userland/ikernel-passcode/passcode.m", ""),
            ("userland/ikernel-passcode/store.h", ""),
            ("userland/ikernel-passcode/store.m", ""),
            ("userland/ultra-island/ultra_island_geometry.h", ""),
            ("userland/ultra-island/ultra_island_targets.h", ""),
            ("userland/camera-zoom/CameraZoom.m", ""),
            ("userland/camera-zoom/camera_zoom_mapping.c", ""),
            ("userland/camera-zoom/camera_zoom_mapping.h", ""),
            ("userland/camera-zoom/movie_inventory.inc", ""),
            ("userland/camera-zoom/movie_uhd60.inc", ""),
            ("userland/camera-zoom/zoom_factory_install.inc", ""),
            ("userland/camera-zoom/camera_idle.inc", ""),
            ("userland/camera-zoom/camera_idle_policy.h", ""),
            ("runtime/ikernel/tests/netbench.c", ""),
            ("runtime/ikernel/tests/clockcheck.c", ""),
            ("runtime/ikernel/tests/aiocheck.c", ""),
            ("runtime/ikernel/tests/backportcheck.c", ""),
            ("runtime/ikernel/tests/ipccheck.c", ""),
            ("userland/OneiOSApp/LinuxUIKit/main.m", "int main(void) { return 0; }\n"),
            (
                "userland/OneiOSApp/LinuxUIKit/Info.plist",
                "<plist><dict><key>CFBundleIdentifier</key><string>org.oneios.ControlCenter</string></dict></plist>",
            ),
            ("userland/OneiOSApp/OneiOS/entitlements.plist", "<plist><dict/></plist>"),
            ("userland/ikernel-gpsd/coregps_proto.h", "int cg(void);\n"),
            ("userland/ikernel-gpsd/coregps_proto.c", "#include \"coregps_proto.h\"\nint cg(void) { return 0; }\n"),
            ("userland/ikernel-gpsd/ikernel-gpsd.m", "int main(void) { return 0; }\n"),
            ("userland/ikernel-gpsd/entitlements.plist", "<plist><dict/></plist>"),
            ("guest/installer/adhoc_sign.h", "// header\n"),
            ("guest/installer/install_registration.h", "// reg\n"),
            ("guest/installer/install_transaction.h", "// txn\n"),
            ("guest/installer/network_check.h", "// guest network check\n"),
            ("guest/panel/Motion.m", "#import \"Motion.h\"\n"),
            ("guest/panel/Motion.h", "// motion\n"),
            ("guest/panel/StatusBar.m", "// split status bar\n"),
            (
                "guest/installer/entitlements.plist",
                r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
  <key>platform-application</key><true/>
  <key>com.apple.private.security.no-sandbox</key><true/>
</dict></plist>"#,
            ),
            ("tests/guest/hello.c", "int main(void) { return 0; }\n"),
            ("tests/guest/bootfixes.c", "int main(void) { return 0; }\n"),
            ("tests/guest/openlock.c", "int main(void) { return 0; }\n"),
            ("tests/guest/kqclear.c", "int main(void) { return 0; }\n"),
            ("tests/guest/location.c", "int main(void) { return 0; }\n"),
            ("tests/guest/location-reader.entitlements", "<plist><dict/></plist>"),
            ("tests/guest/motionattitude.m", "#import \"../../guest/panel/Motion.m\"\n"),
            ("tests/guest/surfaceport.c", "int main(void) { return 0; }\n"),
            ("tests/guest/installtxn.m", "int main(void) { return 0; }\n"),
            ("tests/guest/metaltri.m", r#"getsectiondata(h,"__DATA","__metallib",&size);
dispatch_data_t data = dispatch_data_create(lib, size, NULL, DISPATCH_DATA_DESTRUCTOR_DEFAULT);
[device newLibraryWithData:data error:&error];"#),
            ("tests/guest/metalroute.m", r#"getsectiondata(h,"__DATA","__metallib",&size);
dispatch_data_t data = dispatch_data_create(bytes, size, NULL, DISPATCH_DATA_DESTRUCTOR_DEFAULT);
[device newLibraryWithData:data error:NULL];"#),
            ("tests/guest/metaltri.metal", "kernel void k() {}\n"),
            ("tests/abi/abi.h", "// abi\n"),
            ("tests/abi/exec_pipe.c", "int main(void) { return 0; }\n"),
            ("tests/abi/deadname.c", "int main(void) { return 0; }\n"),
        ] {
            let p = root.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, content).unwrap();
        }
    }

    #[test]
    fn ultra_island_is_default_and_selectable() {
        assert!(resolve_parts(&[]).contains(&GuestPart::UltraIsland));
        assert_eq!(resolve_parts(&[GuestPart::UltraIsland]), [GuestPart::UltraIsland]);
    }

    #[test]
    fn boot_guard_is_in_the_runtime_and_selectable_on_its_own() {
        assert!(crate::build_ikernel::runtime_guest_parts().contains(&GuestPart::BootGuard));
        assert_eq!(resolve_parts(&[GuestPart::BootGuard]), [GuestPart::BootGuard]);
    }

    #[test]
    fn passcode_is_opt_in_and_plans_one_signed_guest_library() {
        assert!(!resolve_parts(&[]).contains(&GuestPart::Passcode));
        assert!(!crate::build_ikernel::runtime_guest_parts().contains(&GuestPart::Passcode));
        let parts = resolve_parts(&[GuestPart::Passcode]);
        assert_eq!(parts, [GuestPart::Passcode]);
        let root = std::env::temp_dir().join(format!("oneios-passcode-plan-{}", std::process::id()));
        write_fixture_idroid(&root);
        let _cleanup = job::temp(&root);
        let (units, skipped) = plan_units(&root, &root, &root.join("cache"), &parts, "27.0", None, false).unwrap();
        assert!(skipped.is_empty());
        assert_eq!(units.len(), 1);
        let unit = &units[0];
        let source = root.join("userland/ikernel-passcode");
        assert_eq!(unit.sources, [source.join("passcode.m"), source.join("store.m")]);
        assert_eq!(unit.extra_inputs, [source.join("store.h")]);
        assert_eq!(unit.target, "arm64e-apple-ios27.0");
        assert_eq!(unit.sign_id, "org.oneios.Passcode");
        assert_eq!(unit.dest_rel, Path::new("guest").join(oneios_package::pack::IKERNEL_PASSCODE));
    }

    #[test]
    fn camera_zoom_is_default_and_selectable() {
        assert!(resolve_parts(&[]).contains(&GuestPart::CameraZoom));
        assert_eq!(resolve_parts(&[GuestPart::CameraZoom]), [GuestPart::CameraZoom]);
    }

    #[test]
    fn oneios_app_is_default_and_selectable() {
        assert!(resolve_parts(&[]).contains(&GuestPart::OneiosApp));
        assert_eq!(resolve_parts(&[GuestPart::OneiosApp]), [GuestPart::OneiosApp]);
    }

    #[test]
    fn render_oneios_icon_png_produces_valid_png_chunks_and_dimensions() {
        for size in [120u32, 180u32] {
            let png = render_oneios_icon_png(size);
            assert_eq!(&png[..8], &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]);
            let mut pos = 8usize;
            let mut saw_ihdr = false;
            let mut saw_idat = false;
            let mut saw_iend = false;
            while pos < png.len() {
                let len = u32::from_be_bytes(png[pos..pos + 4].try_into().unwrap()) as usize;
                let ctype: [u8; 4] = png[pos + 4..pos + 8].try_into().unwrap();
                let data = &png[pos + 8..pos + 8 + len];
                let got_crc = u32::from_be_bytes(png[pos + 8 + len..pos + 12 + len].try_into().unwrap());
                assert_eq!(got_crc, png_crc32(&ctype, data), "CRC mismatch for {:?}", ctype);
                match &ctype {
                    b"IHDR" => {
                        assert_eq!(len, 13);
                        assert_eq!(u32::from_be_bytes(data[0..4].try_into().unwrap()), size);
                        assert_eq!(u32::from_be_bytes(data[4..8].try_into().unwrap()), size);
                        assert_eq!(data[8], 8);
                        assert_eq!(data[9], 2);
                        saw_ihdr = true;
                    }
                    b"IDAT" => {
                        assert_eq!(data[0], 0x78);
                        assert_eq!(data[1], 0x01);
                        assert_eq!((u16::from(data[0]) * 256 + u16::from(data[1])) % 31, 0);
                        saw_idat = true;
                    }
                    b"IEND" => {
                        assert_eq!(len, 0);
                        saw_iend = true;
                    }
                    _ => {}
                }
                pos += 12 + len;
            }
            assert_eq!(pos, png.len());
            assert!(saw_ihdr && saw_idat && saw_iend);
        }
    }

    #[test]
    fn resolve_parts_defaults_to_all_and_deduplicates_in_order() {
        assert_eq!(resolve_parts(&[]), DEFAULT_PARTS);
        assert_eq!(
            resolve_parts(&[GuestPart::Installer, GuestPart::Audio, GuestPart::Installer]),
            [GuestPart::Audio, GuestPart::Installer]
        );
    }

    #[test]
    fn test_extra_flags_matches_idroid_script() {
        assert_eq!(
            test_extra_flags("surfaceport", None).unwrap(),
            ["-framework", "CoreFoundation", "-framework", "IOSurface"]
        );
        assert_eq!(test_extra_flags("metaldev", None).unwrap(), ["-framework", "Metal"]);
        assert_eq!(test_extra_flags("metalpvrtc", None).unwrap(), ["-framework", "Metal"]);
        assert_eq!(
            test_extra_flags("motionattitude", None).unwrap(),
            ["-framework", "UIKit", "-framework", "CoreMotion", "-framework", "CoreLocation"]
        );
        assert_eq!(
            test_extra_flags("postersnapshot", None).unwrap(),
            ["-framework", "UIKit", "-framework", "QuartzCore", "-framework", "CoreGraphics"]
        );
        assert_eq!(test_extra_flags("network", None).unwrap(), frameworks(["Network"]));
        assert_eq!(test_extra_flags("avcpreset", None).unwrap(), frameworks(["AVFoundation", "CoreMedia"]));
        assert_eq!(test_extra_flags("tone", None).unwrap(), ["-framework", "AVFAudio"]);
        assert_eq!(test_extra_flags("surfacetiles", None).unwrap(), ["-framework", "IOSurface"]);
        assert_eq!(
            test_extra_flags("atxwrite", None).unwrap(),
            ["-framework", "CoreGraphics", "-framework", "ImageIO", "-framework", "IOSurface"]
        );
        assert_eq!(test_extra_flags("metalrecord", None).unwrap(), frameworks(["Metal", "IOSurface", "CoreVideo"]));
        for test in SHADER_TESTS {
            assert!(test_extra_flags(test, None).is_none());
        }
        let with_lib = test_extra_flags("metaltri", Some(Path::new("/cache/metaltri.metallib"))).unwrap();
        assert!(with_lib.iter().any(|f| f == "-Wl,-sectcreate,__DATA,__metallib,/cache/metaltri.metallib"));
        assert!(test_extra_flags("hello", None).unwrap().is_empty());
    }

    #[test]
    fn plan_units_preserves_arches_targets_entitlements_and_paths() {
        let dir = std::env::temp_dir().join(format!("oneios-ikernel-guest-plan-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        write_fixture_idroid(&dir);

        let cache = dir.join("cache");
        let (units, skipped) = plan_units(&dir, &dir, &cache, &DEFAULT_PARTS, "27.0", None, false).unwrap();
        assert!(skipped.is_empty());

        let by_key = |k: &str| units.iter().find(|u| u.cache_key == k).unwrap();
        let shader = by_key("test-metaltri");
        let patched = fs::read_to_string(&shader.sources[0]).unwrap();
        assert!(patched.contains("newLibraryWithSource:") && !patched.contains("dispatch_data_create"));
        assert!(shader.flags.iter().any(|s| s.contains("__DATA,__oneios_msl,")));
        assert_eq!(shader.extra_inputs, [dir.join("tests/guest/metaltri.metal")]);

        let route = by_key("test-metalroute");
        let source = fs::read_to_string(&route.sources[0]).unwrap();
        assert!(source.contains("initWithBytes:bytes length:size") && !source.contains("dispatch_data_create"));
        assert_eq!(route.extra_inputs, shader.extra_inputs);
        let bench = by_key("netbench");
        assert_eq!(bench.dest_rel, Path::new("bench/netbench-ios"));
        assert_eq!(bench.sign_id, "org.oneios.netbench");
        assert_eq!(bench.sources, [dir.join("runtime/ikernel/tests/netbench.c")]);
        let bar = by_key("status-bar");
        assert!(crate::build_ikernel::runtime_guest_parts().contains(&GuestPart::StatusBar));
        assert_eq!(bar.sources, [dir.join("guest/panel/StatusBar.m")]);
        assert_eq!(bar.sign_id, "org.oneios.StatusBar");
        assert_eq!(bar.dest_rel, Path::new("guest/usr/libexec/idroid-status-bar.dylib"));
        assert_eq!(bar.target, "arm64e-apple-ios16.0");
        let guard = by_key("boot-guard");
        assert_eq!(guard.sources, [dir.join("userland/boot-guard/oneios_boot_guard.c")]);
        assert_eq!(guard.expected_arch, "arm64e");
        assert_eq!(guard.target, "arm64e-apple-ios27.0");
        assert_eq!(guard.sign_id, "org.oneios.BootGuard");
        assert_eq!(guard.dest_rel, Path::new("guest/usr/local/lib/liboneios-boot-guard.dylib"));
        assert!(guard.entitlements.is_none());
        assert_eq!(
            guard.flags,
            [
                "-O2",
                "-Wall",
                "-Wextra",
                "-Werror",
                "-dynamiclib",
                "-install_name",
                "/usr/local/lib/liboneios-boot-guard.dylib"
            ]
        );
        let island = by_key("ultra-island");
        assert_eq!(island.expected_arch, "arm64e");
        assert_eq!(island.sign_id, "org.oneios.UltraIsland");
        assert_eq!(island.dest_rel, Path::new("guest/usr/local/lib/liboneios-ultra-island.dylib"));
        assert_eq!(island.sources.len(), 2);
        assert_eq!(
            island.extra_inputs,
            [
                dir.join("userland/ultra-island/ultra_island_geometry.h"),
                dir.join("userland/ultra-island/ultra_island_targets.h"),
            ]
        );

        let app = by_key("oneios-app");
        let (camera_zoom_units, camera_zoom_skipped) =
            plan_units(&dir, &dir, &cache, &[GuestPart::CameraZoom], "27.0", None, false).unwrap();
        assert!(camera_zoom_skipped.is_empty());
        let camera_zoom = &camera_zoom_units[0];
        assert_eq!(camera_zoom.cache_key, "camera-zoom");
        assert_eq!(camera_zoom.expected_arch, "arm64e");
        assert_eq!(camera_zoom.sign_id, "org.oneios.CameraZoom");
        assert_eq!(camera_zoom.dest_rel, Path::new("guest/usr/local/lib/liboneios-camera-zoom.dylib"));
        assert_eq!(
            camera_zoom.sources,
            [dir.join("userland/camera-zoom/CameraZoom.m"), dir.join("userland/camera-zoom/camera_zoom_mapping.c"),]
        );
        assert_eq!(
            camera_zoom.extra_inputs,
            [
                dir.join("userland/camera-zoom/camera_zoom_mapping.h"),
                dir.join("userland/camera-zoom/movie_inventory.inc"),
                dir.join("userland/camera-zoom/movie_uhd60.inc"),
                dir.join("userland/camera-zoom/zoom_factory_install.inc"),
                dir.join("userland/camera-zoom/camera_idle.inc"),
                dir.join("userland/camera-zoom/camera_idle_policy.h")
            ]
        );
        assert!(camera_zoom.flags.windows(2).any(|f| f == ["-framework", "CoreFoundation"]));
        assert!(camera_zoom.flags.windows(2).any(|f| f == ["-framework", "UIKit"]));
        assert!(camera_zoom.entitlements.is_none());

        assert_eq!(app.expected_arch, "arm64e");
        assert_eq!(app.target, "arm64e-apple-ios27.0");
        assert_eq!(app.sign_id, "org.oneios.ControlCenter");
        assert_eq!(app.dest_rel, Path::new("guest/Applications/OneiOS.app/OneiOS"));
        assert_eq!(
            app.plist_copy.as_ref().map(|(_, dst)| dst.as_path()),
            Some(Path::new("guest/Applications/OneiOS.app/Info.plist"))
        );
        assert_eq!(app.sources.len(), 3);
        assert!(app.flags.iter().any(|f| f == "UniformTypeIdentifiers"));
        assert!(app.entitlements.is_some());
        assert!(app.flags.windows(2).any(|pair| pair == ["-framework", "NetworkExtension"]));
        let audio = by_key("audio");
        assert_eq!(audio.sources, [cache.join("guest/audio/idroid_audio.c")]);
        assert_eq!(
            fs::read_to_string(&audio.sources[0]).unwrap(),
            patch_audio_mic(&patch_audio_driver(&audio_source()).unwrap()).unwrap()
        );
        assert_eq!(fs::read_to_string(dir.join("guest/audio/idroid_audio.c")).unwrap(), audio_source());
        assert_eq!(audio.expected_arch, "arm64e");
        assert_eq!(audio.target, "arm64e-apple-ios27.0");
        assert_eq!(audio.sign_id, "dev.idroid.audio");
        assert_eq!(audio.dest_rel, Path::new("guest/Library/Audio/Plug-Ins/HAL/iDroidAudio.driver/iDroidAudio"));
        assert!(audio.plist_copy.is_some());
        assert!(audio.entitlements.is_none());

        let camera = by_key("camera");
        assert_eq!(camera.expected_arch, "arm64e");
        assert_eq!(camera.target, "arm64e-apple-ios16.0");
        assert_eq!(camera.sources.len(), 2);
        assert_eq!(camera.sources[0], cache.join("guest/camera/provider.m"));
        assert_eq!(camera.sources[1], cache.join("guest/camera/preview-layer.m"));
        let preview_header = camera.sources[1].with_file_name("nv12.h");
        assert_eq!(fs::read_to_string(&preview_header).unwrap(), "#define PREVIEW_TILING kvImageNoFlags\n");
        assert_eq!(
            fs::read_to_string(dir.join("guest/camera/nv12.h")).unwrap(),
            "#define PREVIEW_TILING kvImageDoNotTile\n"
        );
        assert!(camera.extra_inputs.contains(&preview_header));
        let before_preview = unit_stamp(camera, Path::new("/sdk"), Path::new("/tbd"), "956.6").unwrap();
        fs::write(&preview_header, "#define PREVIEW_TILING changed\n").unwrap();
        assert_ne!(unit_stamp(camera, Path::new("/sdk"), Path::new("/tbd"), "956.6").unwrap(), before_preview);
        assert_eq!(camera.dest_rel, Path::new("guest/System/Library/MediaCapture/ISP.mediacapture"));
        let patched_provider = fs::read_to_string(&camera.sources[0]).unwrap();
        assert!(patched_provider.contains(r#"oneios_add_target(targets, @"V68");"#));
        assert!(patched_provider.contains("oneios_load_camera_profile"));
        assert!(patched_provider.contains("oneios-camera-photo-hires-v2"));
        assert!(patched_provider.contains("oneios-camera-photo-canonical-v1"));
        assert!(patched_provider.contains("oneios_photo24_default_provision(mandatory24,photo24"));
        assert!(patched_provider.contains("bool bound=oneios_photo_bound_nv12(still,&w,&h);"));
        assert!(patched_provider.contains("oneios_highres_shutter_geometry_ready(state->photoHiresSelected,bound,w,h)"));
        assert!(patched_provider.contains("oneios-camera-photo-native48-v2"));
        assert!(patched_provider.contains("oneios_highres_native_code(w,h)"));
        assert!(patched_provider.contains("code==2 && (!oneios_photo_bound_nv12(still,&w,&h)"));
        assert!(patched_provider.contains("state->outputRevision,state->groupWideBase,state->physicalRole,exact12"));
        // The synthetic fixture omits the production FrameSize header anchor.
        assert!(patched_provider.contains("static bool oneios_photo24_failure_header("));
        assert!(patched_provider.contains("oneios_photo24_failure_live(state,session,boundaryRevision"));
        assert!(patched_provider.contains("oneios_photo24_take_fallback(&state->photo24Fallback"));
        assert!(patched_provider.contains("oneios_photo24_required(state->photoDefaultHires"));
        assert!(patched_provider.contains("oneios_photo24_promotion_allowed(mandatoryGroup,owner->control!=0"));
        assert!(patched_provider
            .contains("state->photo24FallbackActive && (!state->logicalRequested || !state->appliedZoomRequested)"));

        assert!(patched_provider.contains("oneios_photo24_selected_locked(state)"));
        assert!(patched_provider.contains("(defaultHires || native48) && oneios_continuous_preview_port(key)"));
        assert!(patched_provider.contains("oneios_photo48_selected_locked(state)"));
        assert!(patched_provider.contains("(photo48 != (code==2))"));
        assert!(patched_provider.contains("oneios_highres_pending_format(selected48,code,state->photoHiresMask"));
        assert!(patched_provider.contains("int rebind=stage ? (stage<0?-1:0)"));
        assert!(patched_provider.contains("oneios_photo48_standby_format(oneios_selected_photo_format_locked(state))"));
        assert!(patched_provider.contains(r#"@"Width":@1440, @"Height":@1080, @"PixelFormat":@0x34323066"#));
        assert!(patched_provider.contains("oneios_hires_applied_allowed(wide50,tag==OneIOSHighresStill"));

        assert!(patched_provider.contains("oneios_disable_ane_smartstyle"));
        assert!(patched_provider.contains("ModuleInfo"));
        assert!(patched_provider.contains("WhiteBalanceGain"));
        assert!(patched_provider.contains("oneios-record-pool: armed HD60 startup"));
        assert!(patched_provider.contains("CFGetTypeID(v) == CFBooleanGetTypeID()"));
        assert!(patched_provider.contains("oneios_record_pool_sample_bytes(pixel)"));
        assert!(patched_provider.contains("if (state->zoomInventory.hasModeTable || state->separateVideoTransport)"));
        assert!(patched_provider.contains("oneios_request_shared(opts, n, sizeof(opts), strict)"));
        assert!(patched_provider.contains("oneios_shared_slot_bytes(sizes[0].width, sizes[0].height)"));
        assert!(patched_provider.contains("stillBytes > sharedSlotBytes ? stillBytes : sharedSlotBytes"));
        assert!(patched_provider.contains("oneios_shared_read_tag(fd, &tag, &arenaFd)"));
        assert!(patched_provider.contains("!sensor && !shared && !read_all"));
        assert!(patched_provider.contains("oneios_shared_frame(sourceArena, descriptor"));
        assert!(patched_provider
            .contains("highresFrame ? (CFDictionaryRef)@{(id)kCVPixelBufferPoolAllocationThresholdKey:@2}"));
        assert!(patched_provider.contains(
            "oneios_highres_rebind(state->photoHiresSelected,state->photo24FallbackActive,code,"
        ));
        assert!(patched_provider.contains("bool exclusiveStill = highresFrame || (fallback12 && sharedStill);"));
        assert!(patched_provider.contains("if (exclusiveStill) active=oneios_highres_take_delivery(&state->shuttersPending,&state->highresDelivering)"));
        assert!(patched_provider
            .contains("oneios_highres_finish_delivery(&state->highresDelivering,state->session,session)"));
        assert!(patched_provider
            .contains("oneios_require_shared(opts, n, sizeof(opts), strict, state->sharedOfferRequested)"));
        assert!(patched_provider.contains("sharedRequired && mapped != OneIOSSharedMapped"));
        assert!(patched_provider.contains("oneios_required_image_allowed(tag, arena.epoch != 0 && (!highres || highresArena.epoch!=0), shutterPending,"));
        assert!(patched_provider
            .contains("bool rawAllowed = !state->wireMovieOnly && !privateRequested && !highres && !fallback12;"));
        assert!(patched_provider.contains("if (active && sharedRequired && tag)"));
        assert!(!patched_provider.contains("oneios_shared_map_companion"));
        assert!(!patched_provider.contains("oneios_shared_companion_frame"));
        assert!(!patched_provider.contains("OneIOSSharedCompanionOptIn"));
        assert!(patched_provider.contains("oneios_send_ctrl(fd, OneIOSSharedRelease, descriptor"));
        assert!(patched_provider.contains("oneios_shared_unmap(&arena)"));
        assert!(patched_provider.contains("privateRequested && shared && !tag &&"));
        assert!(patched_provider.contains("state->zoomVideoMode==oneios_video_tuple(3840,2160,60)"));
        assert!(patched_provider.contains("(privateUHD60 || state->zoomVideoMode==oneios_video_tuple(3840,2160,30))"));
        assert!(patched_provider.contains("privatePrimary = timePrivateUHD && privateUHD60 && stats==0"));
        assert!(patched_provider
            .contains("oneios_guest_fill_private_packed(pixel, payload, frameWidth, frameHeight, timePrivateUHD)"));
        assert!(patched_provider.contains("splitLease = timePrivateUHD && realtimeBound == OneIOSGuestPrivatePairMax"));
        assert!(patched_provider.contains("pendingCount >= OneIOSGuestPrivatePairMax"));
        assert!(patched_provider.contains(
            "oneios_guest_fill_private_scaled_preview(pixel, payload, frameWidth, frameHeight, scopedSecondary, privateAck, &halfFilled)"
        ));
        assert!(patched_provider.contains("oneios_private_secondary_defaults_locked(state)"));
        assert!(patched_provider.contains("oneios-camera-private-video-24-v1"));
        assert!(patched_provider.contains("if (secondaryBase && [key isEqualToString:@\"SecondaryScaler\"])"));
        assert!(patched_provider.contains("oneios-private-secondary: revision="));
        assert!(patched_provider.contains("half_frames=%{public}llu"));
        let prepare = patched_provider.find("pending[pendingCount].pixel = pixel;").unwrap();
        let release = patched_provider
            .find("oneios_send_ctrl(fd, OneIOSSharedRelease, descriptor, OneIOSSharedLeaseBytes)")
            .unwrap();
        let deferred = patched_provider.find("bool current = released && oneios_can_emit_revision(").unwrap();
        let callback = patched_provider.find("pending[i].emit(pixel, pendingPTS);").unwrap();
        let cleanup = patched_provider[callback..].find("CVPixelBufferRelease(pixel);").unwrap() + callback;
        assert!(prepare < release && release < deferred && deferred < callback && callback < cleanup);
        assert!(patched_provider.contains("if (pending[i].privateRetrySequence) ++privatePrimaryStale;"));
        assert!(patched_provider.contains("kCVPixelBufferPoolMinimumBufferCountKey"));
        assert!(patched_provider.contains("CFNumberIsFloatType((CFNumberRef)value)"));
        assert!(patched_provider.contains("IOSurfaceGetAllocSize(surface)"));
        assert!(patched_provider.contains(
            "privatePrimary && privateRecording && allocation==kCVReturnWouldExceedAllocationThreshold && !pixel"
        ));
        assert!(patched_provider.contains("oneios_private_primary_recording_locked(state,session,frameOutputRevision,pending[i].privateRetrySequence)"));
        assert!(patched_provider.contains("oneios-camera-delivery: final"));

        assert!(patched_provider.contains("state->outputRevision == frameOutputRevision"));
        assert!(patched_provider.contains("oneios_pool_startup_cancel(&state->recordPoolStartup)"));
        assert!(patched_provider.contains("oneios_pool_startup_retry(&state->recordPoolStartup"));
        assert!(patched_provider.contains("tag == 0 && stats == 0 && realtimeBound == 1"));
        assert!(patched_provider.contains("state->physicalRole == ONEIOS_ROLE_WIDE, state->front"));
        assert!(patched_provider.matches("oneios_record_pool_contract(state)").count() >= 4);
        assert!(!patched_provider.contains("oneios_recording_property_contract(state)"));
        assert!(patched_provider.contains("if (supported && !typed)"));
        assert!(patched_provider.contains("if (supported) return 0;"));
        assert!(patched_provider.contains("oneios_recording_observe(&state->recordingObserved"));
        assert!(patched_provider.contains("oneios-record-state: role="));
        assert!(patched_provider.matches("state->recordingObserved = (struct OneIOSRecordingState){0};").count() >= 2);
        assert!(patched_provider.contains("oneios_pool_startup_accept(&state->recordPoolStartup, retryEpoch"));
        assert!(patched_provider.contains("else if (!actual || actual != measuredBacking)"));
        assert!(camera.flags.windows(2).any(|f| f[0] == "-framework" && f[1] == "IOSurface"));
        assert!(!patched_provider.contains("CMCapture.framework/D27/AVCaptureSession.plist"));

        let clip = by_key("clipboard");
        assert_eq!(clip.expected_arch, "arm64");
        assert_eq!(clip.target, "arm64-apple-ios15.0");
        assert_eq!(clip.sign_id, "dev.idroid.clip");
        assert_eq!(clip.dest_rel, Path::new("guest/usr/local/share/idroid/clip/Payload/Clip.app/Clip"));
        assert!(clip.plist_copy.is_some());
        assert_eq!(clip.sources, [dir.join("guest/clipboard/main.m")]);
        let shell = dir.join("userland/ikernel-clipboard");
        fs::create_dir_all(&shell).unwrap();
        fs::rename(dir.join("guest/clipboard/Info.plist"), shell.join("Info.plist")).unwrap();
        fs::write(shell.join("Clip.m"), "").unwrap();
        let (embedded, _) = plan_units(&dir, &dir, &cache, &[GuestPart::Clipboard], "27.0", None, false).unwrap();
        assert_eq!(embedded[0].sources, [dir.join("guest/clipboard/main.m"), shell.join("Clip.m")]);
        assert_eq!(embedded[0].dest_rel, clip.dest_rel);
        assert_eq!(embedded[0].sign_id, clip.sign_id);

        let dns = by_key("dns");
        assert_eq!(dns.expected_arch, "arm64e");
        assert_eq!(dns.dest_rel, Path::new("guest/usr/libexec/idroid-dns"));
        assert_eq!(dns.entitlements, Some(dir.join("userland/ikernel-dns/entitlements.plist")));
        assert_eq!(dns.sources, [cache.join("guest/dns/idroid-dns.c")]);
        assert_eq!(dns.extra_inputs, [dir.join("guest/dns/idroid-dns.c")]);
        assert_eq!(fs::read_to_string(&dns.extra_inputs[0]).unwrap(), DNS_FIXTURE);
        let (reference, _) = plan_units(&dir, &dir, &cache, &[GuestPart::Dns], "27.0", None, true).unwrap();
        assert_eq!(reference[0].sources, dns.extra_inputs);
        assert_eq!(reference[0].entitlements, Some(dir.join("guest/dns/idroid-dns.entitlements")));
        assert!(reference[0].extra_inputs.is_empty());
        let stamp = |unit| unit_stamp(unit, Path::new("/sdk"), Path::new("/tbd"), "956.6").unwrap();
        assert_ne!(stamp(dns), stamp(&reference[0]));
        let before = stamp(camera_zoom);
        fs::write(dir.join("userland/camera-zoom/movie_inventory.inc"), "// changed admission").unwrap();
        assert_ne!(stamp(camera_zoom), before, "mode-policy-only edits must invalidate the guest dylib cache");

        let gpsd = by_key("gpsd");
        assert_eq!(gpsd.expected_arch, "arm64e");
        assert_eq!(gpsd.dest_rel, Path::new("guest/usr/libexec/ikernel-gpsd"));
        assert_eq!(gpsd.sign_id, "com.apple.gpsd");
        assert!(gpsd.entitlements.is_some());

        let inst = by_key("installer");
        assert_eq!(inst.expected_arch, "arm64e");
        assert_eq!(inst.dest_rel, Path::new("guest/usr/libexec/idroid-installd"));
        let engine = fs::read_to_string(&inst.sources[0]).unwrap();
        assert!(engine.contains("org.oneios.installer.receipt"));
        assert!(engine.contains("kern.oneios_jailbreak"));
        assert!(engine.contains("/Library/OneiOSInbox"));
        assert!(!engine.contains("/Media/iDroidInbox"));
        assert!(inst.entitlements.is_some());
        assert_eq!(inst.extra_inputs.len(), 4);
        assert!(inst.extra_inputs.contains(&dir.join("guest/installer/network_check.h")));

        let location = by_key("test-location");
        let reader = location_reader(location, &dir).unwrap();
        assert_eq!(reader.sources, [dir.join(&location.dest_rel)]);
        assert!(location.entitlements.is_none());
        assert_eq!(reader.entitlements, Some(dir.join("tests/guest/location-reader.entitlements")));
        assert_eq!(reader.dest_rel, Path::new("guest/usr/local/bin/location-reader"));
        let motion = by_key("test-motionattitude");
        assert_eq!(motion.extra_inputs, [dir.join("guest/panel/Motion.m"), dir.join("guest/panel/Motion.h")]);

        let txn = by_key("test-installtxn");
        assert_eq!(txn.dest_rel, Path::new("guest/usr/local/bin/installtxn"));
        assert_eq!(txn.extra_inputs.len(), 2);

        let aio = by_key("test-aiocheck");
        assert_eq!(aio.sources, [dir.join("runtime/ikernel/tests/aiocheck.c")]);
        assert_eq!(aio.dest_rel, Path::new("guest/usr/local/bin/aiocheck"));
        assert_eq!(aio.sign_id, "aiocheck");
        assert!(aio.entitlements.is_none());
        let ipc = by_key("test-ipccheck");
        assert_eq!(ipc.sources, [dir.join("runtime/ikernel/tests/ipccheck.c")]);
        assert_eq!(ipc.dest_rel, Path::new("guest/usr/local/bin/ipccheck"));
        assert_eq!(ipc.sign_id, "ipccheck");
        assert_eq!(ipc.flags, aio.flags);
        assert!(ipc.entitlements.is_none());
        let clock = by_key("test-clockcheck");
        assert_eq!(clock.sources, [dir.join("runtime/ikernel/tests/clockcheck.c")]);
        assert_eq!(clock.dest_rel, Path::new("guest/usr/local/bin/clockcheck"));
        assert_eq!(clock.sign_id, "clockcheck");
        assert!(clock.flags.iter().any(|flag| flag == "IOKit"));
        assert!(clock.flags.iter().any(|flag| flag == "CoreFoundation"));
        assert!(clock.entitlements.is_none());
        let bootfixes = by_key("test-bootfixes");
        let header = cache.join("guest/include/bootfixes_sdk.h");
        assert_eq!(bootfixes.extra_inputs, std::slice::from_ref(&header));
        assert!(bootfixes.flags.ends_with(&["-include".into(), header.display().to_string()]));
        assert_eq!(by_key("test-openlock").extra_inputs, std::slice::from_ref(&header));
        assert_eq!(by_key("abi-exec_pipe").extra_inputs, [dir.join("tests/abi/abi.h"), header.clone()]);
        let kqclear = by_key("test-kqclear");
        assert_eq!(kqclear.extra_inputs, std::slice::from_ref(&header));
        assert!(kqclear.flags.ends_with(&["-include".into(), header.display().to_string()]));
        assert!(fs::read_to_string(header).unwrap().contains("#ifndef O_CLOFORK"));
        assert!(by_key("test-hello").extra_inputs.is_empty());

        let abi = by_key("abi-deadname");
        assert_eq!(abi.dest_rel, Path::new("guest/usr/local/bin/abi-deadname"));
        assert_eq!(abi.sign_id, "abi-deadname");
        assert_eq!(abi.extra_inputs.len(), 1);

        // With a metallib, metaltri is included and not skipped.
        let lib = dir.join("metaltri.metallib");
        fs::write(&lib, b"MTLB").unwrap();
        let (units2, skipped2) =
            plan_units(&dir, &dir, &cache, &[GuestPart::Tests], "27.0", Some(&lib), false).unwrap();
        assert!(skipped2.is_empty());
        let tri = units2.iter().find(|u| u.cache_key == "test-metaltri").unwrap();
        assert!(tri.extra_inputs.contains(&lib));
        assert_eq!(units2.iter().filter(|u| u.dest_rel == clock.dest_rel).count(), 1);
        fs::write(dir.join("tests/guest/clockcheck.c"), "").unwrap();
        assert!(plan_units(&dir, &dir, &cache, &[GuestPart::Tests], "27.0", None, false).is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    // Pure C11 fixtures: Linux builders need a C compiler, not an Apple SDK.
    #[cfg(unix)]
    fn camera_c_fixture(dir: &str, source: &str, flags: &[&str]) {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../userland").join(dir);
        let exe = std::env::temp_dir().join(format!("oneios-{source}-{}", std::process::id()));
        let cc = std::env::var_os("CC").unwrap_or_else(|| "cc".into());
        let output = Command::new(cc)
            .current_dir(dir)
            .args(["-std=c11", "-Wall", "-Wextra", "-Werror"])
            .arg(source)
            .args(flags)
            .arg("-o")
            .arg(&exe)
            .output()
            .unwrap();
        assert!(output.status.success(), "{source}: {}", String::from_utf8_lossy(&output.stderr));
        let status = Command::new(&exe).status().unwrap();
        let _ = fs::remove_file(exe);
        assert!(status.success(), "{source}: {status}");
    }

    #[cfg(unix)]
    #[test]
    fn camera_provider_renders_calibrated_bayer() {
        camera_c_fixture("ikernel-camera", "raw_test.c", &["-lm"]);
    }

    #[cfg(unix)]
    #[test]
    fn camera_provider_negotiates_fixed_movie_rate_bounds() {
        camera_c_fixture("ikernel-camera", "movie_rates_test.c", &["-lm"]);
    }

    #[cfg(unix)]
    #[test]
    fn camera_ui_movie_inventory_and_capability_hooks() {
        for source in ["test_movie_inventory.c", "test_movie_uhd60.c", "test_camera_idle.c"] {
            camera_c_fixture("camera-zoom", source, &[]);
        }
    }

    #[cfg(unix)]
    #[test]
    fn camera_provider_bounds_recording_pool_startup() {
        camera_c_fixture("ikernel-camera", "recording_pool_startup_test.c", &[]);
    }

    #[cfg(unix)]
    #[test]
    fn camera_provider_guest_delivery_helpers() {
        camera_c_fixture("ikernel-camera", "guest_delivery_test.c", &[]);
    }

    #[cfg(unix)]
    #[test]
    fn camera_provider_private_preview_area_scaler() {
        #[cfg(target_arch = "x86_64")]
        if std::is_x86_feature_detected!("ssse3") {
            return camera_c_fixture("ikernel-camera", "private_preview_scale_test.c", &["-O2", "-pthread", "-mssse3"]);
        }
        camera_c_fixture("ikernel-camera", "private_preview_scale_test.c", &["-O2", "-pthread"]);
    }

    #[cfg(unix)]
    #[test]
    fn camera_provider_validates_shared_transport() {
        camera_c_fixture("ikernel-camera", "shared_transport_test.c", &[]);
    }

    #[cfg(unix)]
    #[test]
    fn camera_provider_observes_only_live_typed_recording_state() {
        camera_c_fixture("ikernel-camera", "recording_state_test.c", &[]);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn camera_provider_selects_profile_named_formats() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../userland/ikernel-camera");
        let exe = std::env::temp_dir().join(format!("oneios-camera-formats-{}", std::process::id()));
        let output = std::process::Command::new("clang")
            .current_dir(dir)
            .args([
                "formats_test.m",
                "-framework",
                "Foundation",
                "-framework",
                "CoreMedia",
                "-framework",
                "CoreVideo",
                "-o",
            ])
            .arg(&exe)
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        let status = std::process::Command::new(&exe).status().unwrap();
        let _ = fs::remove_file(exe);
        assert!(status.success());
    }

    #[cfg(unix)]
    #[test]
    fn camera_provider_translates_fig_gain_and_coalesces_continuous_controls() {
        // Run the actual provider's pure C helpers against a recording transport, without an iOS SDK.
        let dir = std::env::temp_dir().join(format!("oneios-cam-controls-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        write_fixture_idroid(&dir);
        let patched = patch_camera_provider(&fs::read_to_string(dir.join("guest/camera/provider.m")).unwrap()).unwrap();
        let section = |start: &str, end: &str| {
            let body = &patched[patched.find(start).unwrap()..];
            &body[..body.find(end).unwrap()]
        };
        let source = [
            r#"#include <assert.h>
#include <pthread.h>
#include <math.h>
#include <stdint.h>
#include <stdbool.h>
#include <string.h>
"#,
            section("#define ONEIOS_ROLE_WIDE", "#include <objc/message.h>"),
            r#"struct StreamState {
  int control;
  uint64_t session;
  bool pumping, hasStillOutput, formatRestartPending, opening;
  uint16_t exposureBiasQ8;
  uint8_t afMode, role, physicalRole, zoomGroupMask, feedbackRole, logicalRoles;
  bool separateVideoTransport, standbyPort;
  uint8_t photoHiresMask, photoHiresSelected;
  uint16_t privateLogicalModes;
  int wireWidth, wireHeight, wireFPS;
  uint32_t logicalMilli, logicalAppliedMilli;
  uint8_t logicalZoomWire;
  bool logicalSetterOwns, logicalRequested;
  uint16_t zoomVideoMode;
  uint16_t standbyVideoModes;
  struct OneIOSRateBounds movieRateBounds;
  float requestedDisplay, requestedOptical, clientZoom, groupWideBase;
  struct OneIOSZoomInventory zoomInventory;
  bool hasAfMode, hasFocusPosition, hasAfRegion, front;
  bool smoothFocus, nearFocus;
  bool hasAeRegion, aeFollowsFocus;
  int32_t afRegion[5], aeRegion[5];
  float zoomFactor;
};
static pthread_mutex_t g_oneios_active_lock = PTHREAD_MUTEX_INITIALIZER;
static struct StreamState *g_oneios_active_stream;
static uint32_t g_oneios_mux_client_base_q10000;
static bool g_oneios_logical_mux_ready;
static int sends[256], last[256];
static bool failNextRole;
static bool record(int fd, int op, int value) {
  if (op == ONEIOS_OP_SELECT_ROLE && failNextRole) { failNextRole = false; return false; }
  sends[op]++; last[op] = value; return true;
}
#define oneios_send_i32_ctrl record
#define oneios_send_u8_ctrl record
#define oneios_send_u32_ctrl record
#define oneios_send_region_ctrl(fd, op, r) record(fd, op, r[0])
"#,
            section("static void oneios_publish_mux_base_locked", "static bool oneios_send_ctrl"),
            section("static bool oneios_stream_busy_for_standby", "static BOOL oneios_can_keep_transport_locked"),
            section("static bool oneios_use_profiled_start", "static bool oneios_positive_u32"),
            section("static int32_t oneios_bias_milli_ev", "static void oneios_replay_controls_locked"),
            section("static bool oneios_apply_rear_zoom_and_lens_locked", "static int oneios_stream_copy_impl"),
            section("static float oneios_mux_camera_base_zoom", "typedef float (*OneIOSStreamBaseZoom)"),
            section("enum { STILL_WIDE", "static unsigned oneios_still_port(id"),
            r#"
int main(void) {
  // Photo -> Video -> Photo on the same 1080p transport. Never reuse
  // across a rate or size change, or when Stop has begun draining.
  assert(oneios_reuse_transport(true, 4, false, 1920, 1080, 0, 1920, 1080, 30));
  assert(oneios_reuse_transport(true, 4, false, 1920, 1080, 30, 1920, 1080, 0));
  assert(!oneios_reuse_transport(true, 4, false, 1920, 1080, 30, 1920, 1080, 60));
  assert(!oneios_reuse_transport(true, 4, false, 1920, 1080, 30, 1280, 720, 30));
  assert(!oneios_reuse_transport(true, 0, false, 1920, 1080, 30, 1920, 1080, 30));
  struct StreamState logical = { .control=2, .role=ONEIOS_ROLE_WIDE, .physicalRole=ONEIOS_ROLE_WIDE,
      .groupWideBase=2, .zoomGroupMask=OneIOSLogicalRearRoles, .logicalRoles=OneIOSLogicalRearRoles,
      .logicalZoomWire=OneIOSZoomWireLegacy, .zoomVideoMode=oneios_video_tuple(3840,2160,30) };
  logical.zoomInventory.present=OneIOSLogicalRearRoles; logical.zoomInventory.hasModeTable=true;
  logical.zoomInventory.display[1]=1; logical.zoomInventory.display[3]=.6f;
  logical.zoomInventory.display[4]=3; logical.zoomInventory.display[5]=5;
  logical.zoomInventory.base[1]=1; logical.zoomInventory.base[3]=.56f;
  logical.zoomInventory.base[4]=2.9f; logical.zoomInventory.base[5]=4.9f;
  g_oneios_active_stream=&logical;
  assert(oneios_set_client_zoom_locked(&logical,1,6,2,OneIOSLogicalRearRoles));
  assert(last[ONEIOS_OP_GROUP_ZOOM]==3000 && !sends[ONEIOS_OP_SELECT_ROLE] && logical.role==ONEIOS_ROLE_WIDE);
  assert(!logical.feedbackRole && logical.zoomFactor==1 && g_oneios_mux_client_base_q10000==30000);
  assert(oneios_apply_rear_zoom_and_lens_locked(&logical,1,6.25f,2) && last[ONEIOS_OP_GROUP_ZOOM]==3125);
  assert(oneios_set_client_zoom_locked(&logical,1,14,2,OneIOSLogicalRearRoles));
  assert(last[ONEIOS_OP_GROUP_ZOOM]==5000 && fabsf(logical.zoomFactor-1.4f)<1e-5f);
  assert(logical.logicalSetterOwns && oneios_selector_accepts_zoom(&logical, 6)); // old host retains selector
  logical.logicalSetterOwns=false;
  logical.logicalZoomWire=OneIOSZoomWireApplied;
  assert(oneios_selector_accepts_zoom(&logical, 6)); // absent setter still has fallback
  logical.logicalZoomWire=OneIOSZoomWireUnknown; logical.logicalAppliedMilli=0;
  assert(oneios_set_client_zoom_locked(&logical,1,2,2,OneIOSLogicalRearRoles));
  oneios_commit_logical_zoom_locked(&logical,1000);
  assert(logical.logicalZoomWire==OneIOSZoomWireApplied && logical.logicalAppliedMilli==1000);
  assert(logical.logicalSetterOwns && !oneios_selector_accepts_zoom(&logical, 6));
  // Down-ramp requests before their frames do not change the presented base.
  assert(oneios_set_client_zoom_locked(&logical,1,1.2f,2,OneIOSLogicalRearRoles));
  assert(g_oneios_mux_client_base_q10000==10000 && logical.zoomFactor==1);
  oneios_commit_logical_zoom_locked(&logical,0); // unknown never borrows the requested ratio
  assert(g_oneios_mux_client_base_q10000==10000 && logical.logicalAppliedMilli==1000);
  oneios_commit_logical_zoom_locked(&logical,790);
  assert(g_oneios_mux_client_base_q10000==7900 && logical.logicalAppliedMilli==790);
  oneios_commit_logical_zoom_locked(&logical,600);
  assert(g_oneios_mux_client_base_q10000==6000);
  // Up-ramp never uses target/applied as an extra digital crop.
  assert(oneios_set_client_zoom_locked(&logical,1,6,99,OneIOSLogicalRearRoles)); // mutable graph getter cannot rebase the controller
  assert(last[ONEIOS_OP_GROUP_ZOOM]==3000 && logical.logicalAppliedMilli==600 &&
         g_oneios_mux_client_base_q10000==30000 && logical.zoomFactor==1);
  oneios_commit_logical_zoom_locked(&logical,1000);
  assert(logical.logicalAppliedMilli==1000 && g_oneios_mux_client_base_q10000==30000);
  assert(oneios_set_client_zoom_locked(&logical,1,14,2,OneIOSLogicalRearRoles));
  assert(g_oneios_mux_client_base_q10000==50000 && fabsf(logical.zoomFactor-1.4f)<1e-5f);
  logical.photoHiresSelected=1;
  assert(oneios_set_client_zoom_locked(&logical,1,1.2f,99,OneIOSLogicalRearRoles));
  assert(last[ONEIOS_OP_GROUP_ZOOM]==600);
  assert(oneios_group_role_exact_locked(&logical,1,ONEIOS_ROLE_TELE3,true));
  logical.logicalRequested=true; logical.logicalRoles=0;
  int groupSends=sends[ONEIOS_OP_GROUP_ZOOM];
  assert(oneios_set_client_zoom_locked(&logical,1,10,99,OneIOSLogicalRearRoles));
  assert(logical.requestedDisplay==5 && sends[ONEIOS_OP_GROUP_ZOOM]==groupSends && !sends[ONEIOS_OP_SELECT_ROLE]);
  assert(!oneios_selector_accepts_zoom(&logical,2));
  assert(oneios_group_role_exact_locked(&logical,1,ONEIOS_ROLE_ULTRAWIDE,true));
  logical.logicalRoles=OneIOSLogicalRearRoles;
  logical.photoHiresSelected=2;
  assert(oneios_set_client_zoom_locked(&logical,1,2,99,OneIOSLogicalRearRoles));
  assert(!oneios_set_client_zoom_locked(&logical,1,6,2,OneIOSLogicalRearRoles));
  assert(oneios_group_role_exact_locked(&logical,1,ONEIOS_ROLE_WIDE,true));
  assert(!oneios_group_role_exact_locked(&logical,1,ONEIOS_ROLE_TELE3,true));
  logical.photoHiresSelected=0;
  assert(!oneios_set_client_zoom_locked(&logical,1,1,2,OneIOSLogicalRearRoles));
  assert(oneios_group_role_exact_locked(&logical,1,ONEIOS_ROLE_TELE3,true) && !sends[ONEIOS_OP_SELECT_ROLE]);
  assert(!oneios_group_role_exact_locked(&logical,1,ONEIOS_ROLE_FRONT,true));
  assert(!oneios_set_client_zoom_locked(&logical,1,6,2,oneios_role_bit(ONEIOS_ROLE_WIDE)));
  logical.zoomGroupMask=oneios_role_bit(ONEIOS_ROLE_WIDE);
  assert(!oneios_group_role_exact_locked(&logical,1,ONEIOS_ROLE_WIDE,true)); // narrower group cannot borrow this route
  // Non-Wide initial roles are trialled on the group's Wide Fig port with
  // their requested framing; a standalone secondary never borrows the group.
  logical.zoomGroupMask=OneIOSLogicalRearRoles; logical.separateVideoTransport=true;
  const uint16_t hd60=oneios_video_tuple(1920,1080,60), uhd30=oneios_video_tuple(3840,2160,30);
  g_oneios_logical_mux_ready=true;
  // On the complete calibrated master all four Photo detents use group
  // zoom; iOS primary-port echoes must not issue a physical role switch.
  logical.zoomVideoMode=0;
  assert(!oneios_group_photo_candidate(&logical));
  logical.zoomInventory.calibrated=OneIOSLogicalRearRoles;
  assert(oneios_group_photo_candidate(&logical));
  const uint8_t rearRoles[]={ONEIOS_ROLE_ULTRAWIDE,ONEIOS_ROLE_WIDE,ONEIOS_ROLE_TELE3,ONEIOS_ROLE_TELE5};
  for (unsigned i=0;i<4;++i) {
    float zoom=oneios_display_base(&logical.zoomInventory,rearRoles[i]);
    assert(oneios_set_client_zoom_locked(&logical,1,zoom*2,2,OneIOSLogicalRearRoles));
    assert(last[ONEIOS_OP_GROUP_ZOOM]==(int)lroundf(zoom*1000) && logical.zoomFactor==1);
    assert(oneios_group_role_exact_locked(&logical,1,rearRoles[i],true) && !sends[ONEIOS_OP_SELECT_ROLE]);
  }
  logical.standbyPort=true; assert(!oneios_group_photo_candidate(&logical)); logical.standbyPort=false;
  logical.zoomVideoMode=uhd30;
  logical.zoomInventory.modes[ONEIOS_ROLE_WIDE]=hd60|uhd30;
  logical.role=ONEIOS_ROLE_TELE3; logical.logicalRoles=0; logical.control=0;
  assert(oneios_can_try_group_for_missing_physical(&logical,OneIOSLogicalRearRoles,logical.role,hd60));
  assert(!oneios_can_try_group_for_missing_physical(&logical,OneIOSLogicalRearRoles,logical.role,oneios_video_tuple(3840,2160,60)));
  const uint16_t uhd60=oneios_video_tuple(3840,2160,60);
  uint8_t offer[16]={4,6};
  assert(oneios_private_logical_offer(offer,2,sizeof(offer),false,1000)==2);
  assert(oneios_private_logical_offer(offer,2,4,true,1000)==2);
  assert(oneios_private_logical_offer(offer,2,sizeof(offer),true,599)==2);
  assert(oneios_private_logical_offer(offer,2,sizeof(offer),true,1000)==10);
  assert(offer[1]==11 && offer[9]==6);
  uint32_t offerMilli=0;
  for(unsigned i=2;i<9;++i){ assert(offer[i]>=12 && offer[i]<=15); offerMilli=4*offerMilli+offer[i]-12; }
  assert(offerMilli==1000);
  for (uint8_t ack=7; ack<=12; ++ack) {
    assert(oneios_logical_ack_matches(ack,true,false)==(ack==8));
    assert(oneios_logical_ack_matches(ack,false,false)==(ack==7));
    assert(oneios_logical_ack_matches(ack,false,true)==(ack==11));
    assert(!oneios_logical_ack_matches(ack,true,true));
  }
  assert(oneios_private_payload_allowed(0,true,true,true,0));
  assert(oneios_private_payload_allowed(1,true,true,true,1));
  assert(!oneios_private_payload_allowed(1,true,true,true,0));
  assert(!oneios_private_payload_allowed(1,false,true,true,1));
  assert(!oneios_private_payload_allowed(1,true,false,true,1));
  assert(!oneios_private_payload_allowed(1,true,true,false,1));
  assert(!oneios_private_payload_allowed(0,false,true,true,1));
  assert(!oneios_private_payload_allowed(3,true,true,true,1));


  logical.privateLogicalModes=uhd60;
  logical.standbyVideoModes=uhd60;
  assert(oneios_prepare_private_master_shape(&logical,ONEIOS_ROLE_WIDE,uhd60));
  assert(!oneios_prepare_private_master_shape(&logical,ONEIOS_ROLE_TELE3,uhd60));
  assert(!oneios_prepare_private_master_shape(&logical,ONEIOS_ROLE_WIDE,hd60));
  assert(!oneios_can_open_movie_tuple(&logical.zoomInventory,ONEIOS_ROLE_WIDE,uhd60,logical.standbyVideoModes));
  assert(oneios_can_try_group_for_missing_physical(&logical,OneIOSLogicalRearRoles,logical.role,uhd60));
  assert(!oneios_can_open_movie_tuple(&logical.zoomInventory,logical.role,uhd60,0));
  assert(!oneios_can_try_group_for_missing_physical(&logical,2,logical.role,uhd60));
  logical.physicalRole=ONEIOS_ROLE_TELE3;
  assert(!oneios_can_try_group_for_missing_physical(&logical,OneIOSLogicalRearRoles,logical.role,uhd60));
  logical.physicalRole=ONEIOS_ROLE_WIDE;
  logical.privateLogicalModes=0;

  assert(!oneios_can_try_group_for_missing_physical(&logical,2,logical.role,hd60));
  logical.physicalRole=ONEIOS_ROLE_TELE3;
  assert(!oneios_can_try_group_for_missing_physical(&logical,OneIOSLogicalRearRoles,logical.role,hd60));
  logical.physicalRole=ONEIOS_ROLE_WIDE; logical.control=1;
  assert(!oneios_can_try_group_for_missing_physical(&logical,OneIOSLogicalRearRoles,logical.role,hd60));
  logical.logicalRoles=OneIOSLogicalRearRoles;logical.wireWidth=1920;logical.wireHeight=1080;logical.wireFPS=60;
  assert(oneios_can_try_group_for_missing_physical(&logical,OneIOSLogicalRearRoles,logical.role,hd60));
  assert(!oneios_can_try_group_for_missing_physical(&logical,OneIOSLogicalRearRoles,logical.role,uhd30));
  logical.zoomVideoMode=hd60; logical.role=ONEIOS_ROLE_WIDE; logical.requestedDisplay=3.25f;
  assert(oneios_group_intended_role(&logical,hd60)==ONEIOS_ROLE_TELE3);
  assert(!oneios_preserve_movie_zoom_for_restart(&logical)); // a real Stop does not preserve
  logical.formatRestartPending=true;
  assert(oneios_preserve_movie_zoom_for_restart(&logical) && logical.role==ONEIOS_ROLE_TELE3);
  assert(logical.requestedDisplay==3.25f && logical.requestedOptical>2.9f && logical.zoomFactor>1);
  logical.zoomVideoMode=0;
  assert(!oneios_preserve_movie_zoom_for_restart(&logical)); // Photo is a new lane
  logical.logicalRoles=0; g_oneios_logical_mux_ready=false;
  memset(sends,0,sizeof(sends)); memset(last,0,sizeof(last)); g_oneios_active_stream=NULL;
  struct StreamState idleSecondary = { .opening=true };
  assert(oneios_stream_busy_for_standby(&idleSecondary));
  idleSecondary.opening=false; idleSecondary.formatRestartPending=true;
  assert(oneios_stream_busy_for_standby(&idleSecondary));
  idleSecondary.formatRestartPending=false;
  assert(!oneios_stream_busy_for_standby(&idleSecondary));
  // SM-S948 wide: the same wire dimensions can hide different HAL shapes.
  assert(!oneios_reuse_transport(true, 4, true, 1920, 1080, 0, 1920, 1080, 30));
  assert(!oneios_reuse_transport(true, 4, true, 1920, 1080, 30, 1920, 1080, 0));
  assert(oneios_reuse_transport(true, 4, true, 1920, 1080, 30, 1920, 1080, 30));
  struct StreamState running = {.pumping=true, .hasStillOutput=true, .session=3, .control=4};
  assert(oneios_retire_transport_locked(&running) == 3);
  assert(!running.control && !running.hasStillOutput && running.formatRestartPending);
  assert(oneios_retire_transport_locked(&running) == -1); // coalesced while draining
  assert(!oneios_can_emit(3, 3, running.control, false));
  assert(!oneios_restart_due_locked(&running, 3));
  running.pumping = false;
  assert(oneios_restart_due_locked(&running, 3));
  running.session++; // a racing Stop invalidates the handoff
  assert(!oneios_restart_due_locked(&running, 3));
  running.formatRestartPending = false;
  assert(!oneios_restart_due_locked(&running, 4));
  running.control = 5;
  running.pumping = true;
  assert(!oneios_can_emit(running.session, 3, running.control, false));
  assert(oneios_can_emit(running.session, 4, running.control, false));
  assert(oneios_can_emit(3, 3, 4, false));
  assert(!oneios_can_emit(3, 3, 0, false));
  assert(!oneios_can_emit(4, 3, 4, false));
  assert(!oneios_can_emit(3, 3, 4, true));
  // Output snapshots cannot be revived when a later pump consumes outputsChanged.
  assert(oneios_can_emit_revision(4, 4, 5, 12, 12));
  assert(!oneios_can_emit_revision(4, 4, 5, 13, 12));
  assert(!oneios_can_emit_revision(5, 4, 5, 12, 12));
  assert(!oneios_can_emit_revision(4, 4, 0, 12, 12));
  // Boot 47: three preview sources, one or two real still inputs. Never lose
  // a primary, an independently selected physical lens, or a foreign graph.
  assert(oneios_still_port_mask(7, STILL_WIDE, 0) == STILL_WIDE);
  assert(oneios_still_port_mask(7, STILL_WIDE, STILL_TELE) == (STILL_WIDE | STILL_TELE));
  assert(oneios_still_port_mask(7, STILL_ULTRA, 0) == STILL_ULTRA);
  assert(oneios_still_port_mask(7, STILL_TELE, 0) == STILL_TELE);
  // A device with a tele stream whose sources leave it out builds a single-stream sink.
  assert(oneios_still_lacks_tele(true, true, false));
  assert(oneios_still_lacks_tele(true, false, false));
  assert(!oneios_still_lacks_tele(true, true, true));
  assert(!oneios_still_lacks_tele(false, true, false));
  assert(!oneios_still_lacks_tele(false, false, false));
  for (unsigned mask = 1; mask <= 7; ++mask) {
    assert(oneios_still_port_mask(mask, 0, 0) == mask);
    for (unsigned base = 1; base <= 4; base *= 2) {
      unsigned selected = oneios_still_port_mask(mask, base, 0);
      assert(selected == ((mask & base) ? base : mask));
      assert(oneios_still_port_mask(mask | 8, base, 0) == (mask | 8));
    }
  }
  // BW receives the physical image on the logical wide port. Its base must
  // follow the delivered lens or a 3x/5x photo is cropped a second time.
  assert(oneios_mux_camera_base_zoom(2, 0) == 2);
  assert(oneios_mux_camera_base_zoom(2, 5000) == 1);
  assert(oneios_mux_camera_base_zoom(2, 10000) == 2);
  assert(6 / oneios_mux_camera_base_zoom(2, 30000) == 1);
  assert(10 / oneios_mux_camera_base_zoom(2, 50000) == 1);
  assert(fabsf(oneios_mux_camera_base_zoom(2, 47000) - 9.4f) < 0.001f);
  struct StreamState s = { .front = true };
  int32_t region[] = {4600, 4467, 5400, 5533, 1000};
  for (int i = 0; i < 23; ++i) {
    oneios_auto_focus_locked(&s, 1, true, region);
    oneios_set_bias_locked(&s, 1, 0, false);
    oneios_set_bias_locked(&s, 1, 256, true);
  }
  assert(sends[ONEIOS_OP_AF_MODE] == 1 && sends[ONEIOS_OP_AF_REGION] == 1 && !sends[ONEIOS_OP_AF_TRIGGER]);
  assert(sends[ONEIOS_OP_AE_BIAS] == 1 && last[ONEIOS_OP_AE_BIAS] == 0);
  oneios_set_bias_locked(&s, 1, 128, true);
  assert(last[ONEIOS_OP_AE_BIAS] == -1000);
  oneios_set_bias_locked(&s, 1, 1, false);
  oneios_set_bias_locked(&s, 1, 512, true);
  oneios_set_bias_locked(&s, 1, 0, true);
  oneios_set_bias_locked(&s, 1, NAN, false);
  assert(sends[ONEIOS_OP_AE_BIAS] == 3 && last[ONEIOS_OP_AE_BIAS] == 1000);
  region[0]++;
  oneios_auto_focus_locked(&s, 1, true, region);
  oneios_auto_focus_locked(&s, 1, false, region);
  oneios_auto_focus_locked(&s, 1, false, region);
  assert(sends[ONEIOS_OP_AF_REGION] == 2 && sends[ONEIOS_OP_AF_TRIGGER] == 2);
  assert(sends[ONEIOS_OP_AE_REGION] == 1 && s.aeFollowsFocus);
  assert(s.afMode == 1 && sends[ONEIOS_OP_AF_MODE] == 2);
  oneios_auto_focus_locked(&s, 1, true, region);
  assert(!s.hasAeRegion && sends[ONEIOS_OP_AE_REGION] == 2 && last[ONEIOS_OP_AE_REGION] == 0);
  oneios_meter_locked(&s, 1, region, false);
  region[0]++;
  oneios_auto_focus_locked(&s, 1, false, region);
  oneios_auto_focus_locked(&s, 1, true, region);
  assert(s.hasAeRegion && !s.aeFollowsFocus && s.aeRegion[0] == region[0] - 1);
  assert(sends[ONEIOS_OP_AE_REGION] == 3);
  assert(s.afMode == 4 && sends[ONEIOS_OP_AF_MODE] == 5);
  s.smoothFocus = true;
  s.nearFocus = true;
  oneios_auto_focus_locked(&s, 1, true, region);
  assert(s.afMode == 3 && sends[ONEIOS_OP_AF_TRIGGER] == 3);
  oneios_auto_focus_locked(&s, 1, false, region);
  assert(s.afMode == 2 && sends[ONEIOS_OP_AF_TRIGGER] == 4);
  s.nearFocus = false;
  oneios_auto_focus_locked(&s, 1, false, region);
  assert(s.afMode == 1 && sends[ONEIOS_OP_AF_TRIGGER] == 5);
  oneios_apply_rear_zoom_and_lens_locked(&s, 1, 6, 2);
  assert(s.zoomFactor == 6 && last[ONEIOS_OP_ZOOM] == 1000 && !sends[ONEIOS_OP_SELECT_ROLE]);
  s.front = false;
  s.physicalRole = ONEIOS_ROLE_WIDE;
  struct OneIOSZoomInventory optics = {.base = {0,1,1,.5f,3,5}, .present = 0x3e};
  s.zoomInventory = optics;
  oneios_apply_rear_zoom_and_lens_locked(&s, 1, 1, 2);
  assert(s.role == ONEIOS_ROLE_ULTRAWIDE);
  oneios_apply_rear_zoom_and_lens_locked(&s, 1, 1.5f, 2);
  assert(last[ONEIOS_OP_ZOOM] == 1000 && s.zoomFactor == 1.5f);
  oneios_apply_rear_zoom_and_lens_locked(&s, 1, 2, 2);
  assert(s.role == ONEIOS_ROLE_WIDE && s.zoomFactor == 1 && last[ONEIOS_OP_ZOOM] == 1000);
  oneios_apply_rear_zoom_and_lens_locked(&s, 1, 4, 2);
  assert(s.role == ONEIOS_ROLE_WIDE && s.zoomFactor == 2 && last[ONEIOS_OP_ZOOM] == 1000);
  oneios_apply_rear_zoom_and_lens_locked(&s, 1, 6, 2);
  assert(s.role == ONEIOS_ROLE_TELE3);
  oneios_apply_rear_zoom_and_lens_locked(&s, 1, 10, 2);
  assert(s.role == ONEIOS_ROLE_TELE5 && s.zoomFactor == 1 && last[ONEIOS_OP_ZOOM] == 1000 &&
         sends[ONEIOS_OP_SELECT_ROLE] == 4);
  oneios_apply_rear_zoom_and_lens_locked(&s, 1, 20, 2);
  assert(s.role == ONEIOS_ROLE_TELE5 && s.zoomFactor == 2 && last[ONEIOS_OP_ZOOM] == 1000);
  oneios_apply_rear_zoom_and_lens_locked(&s, 1, 1, 1);
  assert(s.role == ONEIOS_ROLE_WIDE);
  oneios_apply_rear_zoom_and_lens_locked(&s, 1, 3, 1);
  assert(s.role == ONEIOS_ROLE_TELE3 && s.zoomFactor == 1);
  s.physicalRole = s.role = ONEIOS_ROLE_ULTRAWIDE;
  oneios_apply_rear_zoom_and_lens_locked(&s, 1, 1, 0);
  assert(s.role == ONEIOS_ROLE_ULTRAWIDE && sends[ONEIOS_OP_SELECT_ROLE] == 6);
  s.physicalRole = s.role = ONEIOS_ROLE_TELE3;
  oneios_apply_rear_zoom_and_lens_locked(&s, 1, 1, 0);
  assert(s.role == ONEIOS_ROLE_TELE3 && sends[ONEIOS_OP_SELECT_ROLE] == 6);
  // A pre-start group write may arrive while the front camera owns the transport.
  struct StreamState front = { .front = true, .role = ONEIOS_ROLE_FRONT };
  struct StreamState rear = { .role = ONEIOS_ROLE_WIDE, .physicalRole = ONEIOS_ROLE_WIDE };
  rear.zoomInventory = optics;
  oneios_group_role_locked(&front, 1, ONEIOS_ROLE_ULTRAWIDE);
  oneios_group_role_locked(&rear, -1, ONEIOS_ROLE_ULTRAWIDE);
  assert(front.role == ONEIOS_ROLE_FRONT && rear.role == ONEIOS_ROLE_ULTRAWIDE);
  assert(sends[ONEIOS_OP_SELECT_ROLE] == 6);
  oneios_group_role_locked(&rear, 1, ONEIOS_ROLE_WIDE);
  oneios_group_role_locked(&rear, 1, ONEIOS_ROLE_WIDE);
  assert(sends[ONEIOS_OP_SELECT_ROLE] == 7 && last[ONEIOS_OP_SELECT_ROLE] == ONEIOS_ROLE_WIDE);
  oneios_apply_rear_zoom_and_lens_locked(&rear, 1, 10, 2);
  oneios_group_role_locked(&rear, 1, ONEIOS_ROLE_TELE3);
  assert(rear.role == ONEIOS_ROLE_TELE5 && sends[ONEIOS_OP_SELECT_ROLE] == 8);
  oneios_apply_rear_zoom_and_lens_locked(&rear, 1, 6, 2);
  assert(rear.role == ONEIOS_ROLE_TELE3 && sends[ONEIOS_OP_SELECT_ROLE] == 9);
  struct StreamState solo = {.role = ONEIOS_ROLE_WIDE, .physicalRole = ONEIOS_ROLE_WIDE, .zoomInventory = optics};
  oneios_apply_rear_zoom_and_lens_locked(&solo, 1, 5, 0);
  assert(solo.role == ONEIOS_ROLE_WIDE && solo.zoomFactor == 5 && sends[ONEIOS_OP_SELECT_ROLE] == 9);
  assert(oneios_use_profiled_start(true, true, false)); // S26 photo-only with unknown video inventory
  assert(oneios_use_profiled_start(true, false, true));
  assert(!oneios_use_profiled_start(true, false, false)); // mixed legacy photo/video format
  assert(!oneios_use_profiled_start(false, true, true)); // no new inventory
  // V2 brackets the exact role/complete fixed tuple in *one* small bounded packet.
  uint8_t buf[32] = {0};
  const uint8_t expected[] = {4,0x22,8,0,15,0,0,112,8,0,0,0x25,4,120,0,0,0,3,2,0x10,1,5,6};
  assert(oneios_initial_options(buf, true, ONEIOS_ROLE_TELE5, (int[]){3840,2160,120}) == sizeof(expected));
  assert(!memcmp(buf,expected,sizeof(expected)));
  // FHD24 and UHD24 remain distinct wire tuples, with no PAL rate conversion.
  const uint8_t fhd24Expected[] = {4,0x22,8,128,7,0,0,56,4,0,0,0x25,4,24,0,0,0,3,2,0x10,1,1,6};
  assert(oneios_initial_options(buf,true,ONEIOS_ROLE_WIDE,(int[]){1920,1080,24})==sizeof(fhd24Expected));
  assert(!memcmp(buf,fhd24Expected,sizeof(fhd24Expected)));
  assert(oneios_video_tuple(1920,1080,24)!=oneios_video_tuple(3840,2160,24));
  assert(!oneios_valid_movie_tuple(oneios_video_tuple(1920,1080,25)));
  assert(!oneios_valid_movie_tuple(oneios_video_tuple(3840,2160,100)));
  assert(oneios_reuse_transport(true,4,true,1920,1080,24,1920,1080,24));
  assert(!oneios_reuse_transport(true,4,true,1920,1080,24,3840,2160,24));
  // Distinct normal Photo bytes: legacy RAW capability and selected physical
  // fallback survive the optional rear-group trial. No FPS/movie command.
  uint8_t photo[40]={0};
  const int photoWire[]={1920,1440,0};
  const uint8_t expectedPhoto[]={4,0x22,8,128,7,0,0,160,5,0,0,3,2,0x10,1,4,
      13,12,12,15,15,14,14,12,7,12,6};
  bool offered=false;
  assert(oneios_photo_startup_options(photo,sizeof(photo),4,photoWire,true,1000,&offered)==sizeof(expectedPhoto));
  assert(offered && !memcmp(photo,expectedPhoto,sizeof(expectedPhoto)));
  for (uint8_t role=1;role<=5;++role) {
    bool rear = role != ONEIOS_ROLE_FRONT;
    size_t n=oneios_photo_startup_options(photo,sizeof(photo),role,photoWire,true,3000,&offered);
    assert(offered==rear && photo[15]==role && n==sizeof(expectedPhoto)-(rear?0:8));
    assert(photo[n-3]==7 && photo[n-2]==12 && photo[n-1]==6);
    n=oneios_photo_startup_options(photo,sizeof(photo),role,photoWire,false,3000,&offered);
    assert(!offered && n==sizeof(expectedPhoto)-8 && photo[n-3]==7 && photo[n-2]==12);
  }
  assert(!oneios_photo_startup_options(photo,sizeof(photo),1,(int[]){1920,1080,30},true,1000,&offered) && !offered);
  assert(!oneios_photo_startup_options(photo,12,1,photoWire,true,1000,&offered));
  // Marker follows all seven digits, and the exact image consumes one metadata record.
  memcpy(photo,expectedPhoto,sizeof(expectedPhoto));
  size_t nApplied=oneios_offer_applied_zoom(photo,sizeof(expectedPhoto),sizeof(photo),true);
  assert(nApplied==sizeof(expectedPhoto)+1 && photo[nApplied-2]==14 && photo[nApplied-1]==6);
  assert(oneios_offer_applied_zoom(photo,nApplied,sizeof(photo),false)==nApplied);
  size_t nRequired=oneios_require_shared(photo,nApplied,sizeof(photo),true,true);
  assert(nRequired==nApplied+1 && photo[nRequired-3]==14 && photo[nRequired-2]==15 && photo[nRequired-1]==6);
  assert(oneios_valid_applied_zoom(0) && oneios_valid_applied_zoom(600) && oneios_valid_applied_zoom(5000));
  assert(!oneios_valid_applied_zoom(599) && !oneios_valid_applied_zoom(5001));
  for (unsigned r=1;r<=5;++r) {
    assert(oneios_hires_role_allowed(false,r)==(r!=ONEIOS_ROLE_FRONT));
    assert(oneios_hires_role_allowed(true,r)==(r==ONEIOS_ROLE_WIDE));
  }
  assert(!oneios_hires_role_allowed(false,0) && !oneios_hires_role_allowed(false,255));
  for (int milli=600;milli<=5000;milli+=100) {
    assert(oneios_hires_applied_allowed(false,true,milli));
    assert(oneios_hires_applied_allowed(true,true,milli)==(milli==1000));
  }
  assert(oneios_hires_applied_allowed(false,false,0) && oneios_hires_applied_allowed(true,false,0));
  assert(!oneios_hires_applied_allowed(false,true,0) && !oneios_hires_applied_allowed(true,true,0));
  assert(!oneios_hires_applied_allowed(false,false,-1) && !oneios_hires_applied_allowed(false,false,5001));

  assert(oneios_applied_zoom_record_allowed(13,true,true,OneIOSZoomWireUnknown,-1));
  assert(!oneios_applied_zoom_record_allowed(13,true,false,OneIOSZoomWireUnknown,-1));
  assert(!oneios_applied_zoom_record_allowed(13,true,true,OneIOSZoomWireLegacy,-1));
  assert(!oneios_applied_zoom_record_allowed(13,true,true,OneIOSZoomWireApplied,600));
  assert(oneios_applied_zoom_record_allowed(5,true,true,OneIOSZoomWireApplied,600));
  assert(oneios_applied_zoom_record_allowed(12,true,true,OneIOSZoomWireApplied,0));
  assert(oneios_applied_zoom_record_allowed(6,true,true,OneIOSZoomWireApplied,0));
  assert(oneios_applied_zoom_record_allowed(17,true,true,OneIOSZoomWireApplied,1000));
  assert(!oneios_applied_zoom_record_allowed(17,true,true,OneIOSZoomWireApplied,-1));
  assert(oneios_photo_record_allowed(17,true,ONEIOS_ROLE_WIDE));
  uint8_t hiresOpts[40]={0}; bool hiresGroup=false;
  size_t hiresN=oneios_photo_startup_options_with_raw(hiresOpts,sizeof(hiresOpts),ONEIOS_ROLE_WIDE,(int[]){1440,1080,0},true,1000,&hiresGroup,false);
  assert(hiresN && hiresGroup && hiresOpts[11]==2 && hiresOpts[12]==0x10);
  hiresN=oneios_offer_applied_zoom(hiresOpts,hiresN,sizeof(hiresOpts),true);
  hiresN=oneios_require_shared(hiresOpts,hiresN,sizeof(hiresOpts),true,true);
  hiresN=oneios_request_highres_photo(hiresOpts,hiresN,sizeof(hiresOpts),2);
  assert(hiresN && hiresOpts[hiresN-6]==14 && hiresOpts[hiresN-5]==15 && hiresOpts[hiresN-4]==0x29 &&
         hiresOpts[hiresN-3]==1 && hiresOpts[hiresN-2]==2 && hiresOpts[hiresN-1]==6);
  assert(!oneios_photo_record_allowed(17,true,-1));
  assert(!oneios_applied_zoom_record_allowed(5,true,true,OneIOSZoomWireApplied,-1));
  assert(!oneios_applied_zoom_record_allowed(12,true,true,OneIOSZoomWireApplied,-1));
  assert(!oneios_applied_zoom_record_allowed(2,true,true,OneIOSZoomWireApplied,600));
  assert(oneios_applied_zoom_record_allowed(0,true,true,OneIOSZoomWireUnknown,-1)); // old peer
  for (int tag=0;tag<=12;tag++) {
    assert(oneios_photo_record_allowed(tag,true,-1)==(tag!=1 && tag!=6 && tag!=3));
    assert(oneios_photo_record_allowed(tag,false,-1)==(tag!=12));
    assert(oneios_photo_record_allowed(tag,true,0)==(tag==1 || tag==6)); // unknown lens still needs its own shutter
    assert(oneios_photo_record_allowed(tag,true,4)==(tag==1 || tag==6)); // no duplicate, preview, or RAW after role
  }
  // Compare the entire production PRIVATE request to its exact packet.
  // RAW (3) is omitted, while feedback (2), role, LPV option11, seven
  // base4 zoom digits, shared dynamic option7 and commit6 are present.
  uint8_t privatePacket[40] = {0};
  const uint8_t privateExpected[] = {4,0x22,8,128,7,0,0,56,4,0,0,0x25,4,60,0,0,0,
      2,0x10,1,1,11,12,12,15,15,14,14,12,7,6};
  assert(oneios_private_startup_options(privatePacket,sizeof(privatePacket),true,ONEIOS_ROLE_WIDE,(int[]){1920,1080,60},1000)==sizeof(privateExpected));
  assert(!memcmp(privatePacket,privateExpected,sizeof(privateExpected)));
  assert(!oneios_private_startup_options(privatePacket,sizeof(privatePacket),true,ONEIOS_ROLE_FRONT,(int[]){1920,1080,60},1000));
  assert(oneios_private_startup_options(privatePacket,sizeof(privatePacket),true,ONEIOS_ROLE_WIDE,(int[]){1920,1080,24},1000));
  assert(privatePacket[13]==24);
  assert(!oneios_private_startup_options(privatePacket,sizeof(privatePacket),true,ONEIOS_ROLE_WIDE,(int[]){1920,1080,25},1000));
  assert(!oneios_private_startup_options(privatePacket,sizeof(privatePacket),true,ONEIOS_ROLE_WIDE,(int[]){1920,1080,120},1000));
  assert(!oneios_private_startup_options(privatePacket,sizeof(privatePacket),true,ONEIOS_ROLE_WIDE,(int[]){1920,1080,0},1000));
  assert(!oneios_private_startup_options(privatePacket,sizeof(privatePacket),false,ONEIOS_ROLE_WIDE,(int[]){1920,1080,60},1000));
  // Still capture requests preview dimensions, not a fixed video-only session.
  assert(oneios_initial_options(buf, true, ONEIOS_ROLE_WIDE, (int[]){1920,1080,0}) == 17);
  assert(buf[11] == 3 && buf[12] == 2 && buf[15] == ONEIOS_ROLE_WIDE && buf[16] == 6);
  assert(oneios_initial_options(buf, false, ONEIOS_ROLE_FRONT, (int[]){0,0,0}) == 2);
  assert(buf[0] == 3 && buf[1] == 2);
  // Physical routing is a function of actual optics, group membership and *selected* tuple.
  optics.hasModeTable = true;
  optics.base[ONEIOS_ROLE_TELE5] = 4.7f;
  optics.modes[ONEIOS_ROLE_WIDE] = oneios_video_tuple(3840,2160,120);
  optics.modes[ONEIOS_ROLE_TELE5] = oneios_video_tuple(1920,1080,30);
  assert(oneios_choose_zoom_role(&optics, optics.present, 0, 4.71f) == ONEIOS_ROLE_TELE5);
  assert(oneios_choose_zoom_role(&optics, optics.present, oneios_video_tuple(3840,2160,120), 5) == ONEIOS_ROLE_WIDE);
  assert(oneios_choose_zoom_role(&optics, optics.present, oneios_video_tuple(1280,720,120), 3) == 0);
  assert(oneios_choose_zoom_role(&optics, optics.present, oneios_video_tuple(1920,1080,30), 1) == 0);
  assert(oneios_choose_zoom_role(&optics, optics.present, 0, 0.49f) == ONEIOS_ROLE_ULTRAWIDE);
  assert(oneios_choose_zoom_role(&optics, optics.present, 0, NAN) == 0);
  assert(oneios_choose_zoom_role(&optics, oneios_role_bit(ONEIOS_ROLE_WIDE) | oneios_role_bit(ONEIOS_ROLE_ULTRAWIDE), 0, 8) == ONEIOS_ROLE_WIDE);
  optics.present &= ~oneios_role_bit(ONEIOS_ROLE_TELE3);
  assert(oneios_choose_zoom_role(&optics, optics.present, 0, 3) == ONEIOS_ROLE_WIDE);
  assert(oneios_choose_zoom_role(&optics, optics.present, 0, 5) == ONEIOS_ROLE_TELE5);
  rear.zoomInventory = optics; rear.zoomVideoMode = oneios_video_tuple(3840,2160,120);
  rear.role = ONEIOS_ROLE_WIDE;
  oneios_group_role_locked(&rear, 1, ONEIOS_ROLE_TELE5);
  assert(rear.role == ONEIOS_ROLE_WIDE && sends[ONEIOS_OP_SELECT_ROLE] == 9);
  rear.zoomVideoMode = 0; rear.clientZoom = 10; failNextRole = true;
  oneios_apply_rear_zoom_and_lens_locked(&rear, 1, 10, 2);
  assert(rear.role == ONEIOS_ROLE_WIDE && rear.clientZoom == 0 && sends[ONEIOS_OP_SELECT_ROLE] == 9);
  // S26: labels are not crop ratios. Both a tele wider and one narrower than
  // its nominal label must land on native 1x, including the mux/feedback path.
  struct OneIOSZoomInventory s26 = {
    .present = 0x3e, .hasModeTable = true, .base = {0,1,1,13.f/23,3.2f,4.7f},
    .display = {0,1,1,.6f,3,5}
  };
  for (uint8_t role = 1; role <= 5; ++role) s26.modes[role] = oneios_video_tuple(1920,1080,30);
  // Simulate a Wide/Tele3 UHD group. The latter can configure an idle graph row,
  // but cannot be promoted to an imaging primary or physically opened.
  struct OneIOSZoomInventory profiledUhd = s26;
  uint16_t uhd = oneios_video_tuple(3840,2160,30);
  profiledUhd.modes[ONEIOS_ROLE_WIDE] |= uhd;
  profiledUhd.modes[ONEIOS_ROLE_TELE5] |= uhd;
  assert(oneios_can_configure_movie_tuple(&profiledUhd,ONEIOS_ROLE_TELE3,ONEIOS_ROLE_TELE3,uhd,uhd,true,false));
  assert(oneios_can_configure_movie_tuple(&profiledUhd,ONEIOS_ROLE_WIDE,ONEIOS_ROLE_TELE3,uhd,0,true,false));
  assert(oneios_can_open_movie_tuple(&profiledUhd,ONEIOS_ROLE_WIDE,uhd,0));
  assert(!oneios_can_configure_movie_tuple(&profiledUhd,ONEIOS_ROLE_TELE3,ONEIOS_ROLE_WIDE,uhd,uhd,true,false));
  struct OneIOSZoomInventory legacyUhd = profiledUhd; legacyUhd.hasModeTable=false;
  assert(!oneios_can_configure_movie_tuple(&legacyUhd,ONEIOS_ROLE_TELE3,ONEIOS_ROLE_TELE3,uhd,uhd,true,false));
  assert(!oneios_can_open_movie_tuple(&legacyUhd,ONEIOS_ROLE_TELE3,uhd,uhd));
  assert(!oneios_can_configure_movie_tuple(&profiledUhd,ONEIOS_ROLE_TELE3,ONEIOS_ROLE_TELE3,uhd,uhd,true,true));
  assert(!oneios_can_open_movie_tuple(&profiledUhd,ONEIOS_ROLE_TELE3,uhd,uhd));
  assert(oneios_group_movie_route_allowed(&profiledUhd,profiledUhd.present,ONEIOS_ROLE_WIDE,uhd,0));
  assert(!oneios_group_movie_route_allowed(&profiledUhd,profiledUhd.present,ONEIOS_ROLE_TELE3,uhd,uhd));
  uint8_t sharedEcho = oneios_effective_group_role(ONEIOS_ROLE_TELE5,ONEIOS_ROLE_TELE3,true);
  assert(sharedEcho==ONEIOS_ROLE_TELE5 && oneios_group_movie_route_allowed(&profiledUhd,profiledUhd.present,sharedEcho,uhd,0));
  assert(oneios_effective_group_role(ONEIOS_ROLE_TELE5,ONEIOS_ROLE_TELE3,false)==ONEIOS_ROLE_TELE3);
  struct StreamState uhdPrimary = {.role=ONEIOS_ROLE_WIDE,.physicalRole=ONEIOS_ROLE_WIDE,.zoomInventory=profiledUhd,
      .zoomVideoMode=uhd,.groupWideBase=1.f/.6f};
  assert(!oneios_group_role_locked(&uhdPrimary,1,ONEIOS_ROLE_TELE3) && uhdPrimary.role==ONEIOS_ROLE_WIDE);
  assert(!oneios_set_client_zoom_locked(&uhdPrimary,1,.6f*uhdPrimary.groupWideBase,uhdPrimary.groupWideBase,0));

  struct StreamState primary = {.role = ONEIOS_ROLE_WIDE, .feedbackRole = ONEIOS_ROLE_WIDE,
      .physicalRole = ONEIOS_ROLE_WIDE, .zoomInventory = s26, .groupWideBase = 1.f/.6f,
      .zoomVideoMode = oneios_video_tuple(1920,1080,30)};
  g_oneios_active_stream = &primary;
  struct StreamState refused = primary;
  float retryBase=refused.groupWideBase;
  assert(oneios_apply_rear_zoom_and_lens_locked(&refused,1,.6f*retryBase,retryBase));
  refused.clientZoom=.6f*retryBase;
  int beforeRetry=sends[ONEIOS_OP_SELECT_ROLE];
  oneios_physical_feedback_locked(&refused,ONEIOS_ROLE_WIDE,0); // older frame, no refusal
  oneios_physical_feedback_locked(&refused,ONEIOS_ROLE_WIDE,(8u | ONEIOS_ROLE_TELE3)<<12);
  assert(refused.role==ONEIOS_ROLE_ULTRAWIDE && refused.clientZoom>0);
  oneios_physical_feedback_locked(&refused,ONEIOS_ROLE_WIDE,(8u | ONEIOS_ROLE_ULTRAWIDE)<<12);
  assert(refused.role==ONEIOS_ROLE_WIDE && !refused.clientZoom && refused.zoomFactor==1);
  assert(oneios_set_client_zoom_locked(&refused,1,.7f*retryBase,retryBase,0));
  assert(sends[ONEIOS_OP_SELECT_ROLE]==beforeRetry+1 && last[ONEIOS_OP_SELECT_ROLE]==ONEIOS_ROLE_ULTRAWIDE);
  const uint8_t sequence[] = {3,1,4,5,4,1,3};
  for (size_t i = 0; i < sizeof(sequence); ++i) {
    uint8_t role = sequence[i];
    float display = s26.display[role], client = display * primary.groupWideBase;
    oneios_apply_rear_zoom_and_lens_locked(&primary, 1, client, primary.groupWideBase);
    assert(primary.role == role && fabsf(primary.zoomFactor-1) < 1e-5f);
    assert(primary.requestedOptical == s26.base[role] && last[ONEIOS_OP_ZOOM] == 1000);
    // The previous lens may still be producing frames. Test the actual shim
    // and wire feedback entry points, not merely the selector's desired role.
    float pending = fmaxf(1, s26.base[role] / s26.base[primary.feedbackRole]);
    float bw = client / oneios_mux_camera_base_zoom(primary.groupWideBase, g_oneios_mux_client_base_q10000);
    assert(fabsf(bw-pending) < 0.001f);
    primary.feedbackRole = role;
    oneios_publish_mux_base_locked(&primary);
    assert(fabsf(client / oneios_mux_camera_base_zoom(primary.groupWideBase, g_oneios_mux_client_base_q10000)-1) < 1e-5f);
  }
  oneios_apply_rear_zoom_and_lens_locked(&primary, 1, 2 * primary.groupWideBase, primary.groupWideBase);
  assert(primary.role == ONEIOS_ROLE_WIDE && fabsf(primary.zoomFactor - 2.1f) < .0001f);
  oneios_apply_rear_zoom_and_lens_locked(&primary, 1, 10 * primary.groupWideBase, primary.groupWideBase);
  assert(primary.role == ONEIOS_ROLE_TELE5 && fabsf(primary.zoomFactor - 2) < .0001f);
  // Explicit unavailable tele detent: don't silently claim wide camera's digital
  // crop as a native shot; preserve both zoom and route on wire errors, too.
  primary.zoomInventory.modes[ONEIOS_ROLE_TELE3] = 0;
  int before = sends[ONEIOS_OP_SELECT_ROLE];
  oneios_apply_rear_zoom_and_lens_locked(&primary, 1, 3 * primary.groupWideBase, primary.groupWideBase);
  assert(primary.role == ONEIOS_ROLE_TELE5 && primary.requestedDisplay == 10 && sends[ONEIOS_OP_SELECT_ROLE] == before);
  primary.clientZoom = 10; // master selector already populated its cache
  assert(!oneios_set_client_zoom_locked(&primary, 1, 3 * primary.groupWideBase, primary.groupWideBase, 0));
  assert(primary.role == ONEIOS_ROLE_TELE5 && primary.clientZoom == 10 && sends[ONEIOS_OP_SELECT_ROLE] == before);
  primary.clientZoom = 0;
  failNextRole = true;
  assert(!oneios_set_client_zoom_locked(&primary, 1, primary.groupWideBase, primary.groupWideBase, 0));
  assert(primary.role == ONEIOS_ROLE_TELE5 && sends[ONEIOS_OP_SELECT_ROLE] == before);
  failNextRole = true;
  oneios_apply_rear_zoom_and_lens_locked(&primary, 1, primary.groupWideBase, primary.groupWideBase);
  assert(primary.role == ONEIOS_ROLE_TELE5 && primary.requestedDisplay == 10 && sends[ONEIOS_OP_SELECT_ROLE] == before);
  oneios_group_role_locked(&primary, 1, ONEIOS_ROLE_FRONT);
  assert(primary.role == ONEIOS_ROLE_TELE5 && sends[ONEIOS_OP_SELECT_ROLE] == before);
  // No rate write on B: a bounded transaction started on A cannot silently
  // resume when the lens returns to A. A no-op, disabled route or failed
  // transport write, by contrast, does not cancel a still-valid transaction.
  struct StreamState tx = {.role=ONEIOS_ROLE_WIDE, .physicalRole=ONEIOS_ROLE_WIDE,
      .zoomInventory=s26, .groupWideBase=1.f/.6f, .zoomVideoMode=oneios_video_tuple(1920,1080,30)};
  const unsigned modes = 7; // 24/30/60 at this size
  for (int groupFirst=0; groupFirst<2; ++groupFirst) {
    tx.movieRateBounds = (struct OneIOSRateBounds){.role=ONEIOS_ROLE_WIDE, .min=30, .max=30};
    assert(oneios_plan_movie_rate(&tx.movieRateBounds, modes, 30, OneIOSMinimum, 60)==30);
    oneios_group_role_locked(&tx,1,ONEIOS_ROLE_WIDE); // already selected
    oneios_group_role_locked(&tx,1,ONEIOS_ROLE_FRONT); // not a rear route
    failNextRole = true;
    assert(!oneios_apply_rear_zoom_and_lens_locked(&tx,1,.6f*tx.groupWideBase,tx.groupWideBase));
    failNextRole = true;
    oneios_group_role_locked(&tx,1,ONEIOS_ROLE_ULTRAWIDE);
    assert(tx.movieRateBounds.side==OneIOSMinimum && tx.role==ONEIOS_ROLE_WIDE);
    if (groupFirst) oneios_group_role_locked(&tx,1,ONEIOS_ROLE_ULTRAWIDE);
    else assert(oneios_apply_rear_zoom_and_lens_locked(&tx,1,.6f*tx.groupWideBase,tx.groupWideBase));
    assert(tx.role==ONEIOS_ROLE_ULTRAWIDE && tx.movieRateBounds.side==OneIOSNoBound);
    if (groupFirst) assert(oneios_apply_rear_zoom_and_lens_locked(&tx,1,tx.groupWideBase,tx.groupWideBase));
    else oneios_group_role_locked(&tx,1,ONEIOS_ROLE_WIDE);
    assert(tx.role==ONEIOS_ROLE_WIDE && tx.movieRateBounds.role==ONEIOS_ROLE_WIDE);
    assert(oneios_plan_movie_rate(&tx.movieRateBounds, modes, 30, OneIOSMaximum, 60)==30);
  }
  // A group with no telephoto deliberately remains digital, not a made-up lens.
  uint8_t dualWide = oneios_role_bit(ONEIOS_ROLE_WIDE) | oneios_role_bit(ONEIOS_ROLE_ULTRAWIDE);
  assert(oneios_choose_zoom_role(&s26, dualWide, primary.zoomVideoMode, 3) == ONEIOS_ROLE_WIDE);
  // FOV remains continuous on either side of all physical switches despite
  // the mismatch between measured optics and branded stops.
  for (unsigned r = 1; r <= 5; ++r) {
    if (r == ONEIOS_ROLE_FRONT) continue;
    float stop = s26.display[r], native = s26.base[r];
    float left = oneios_optical_for_display(&s26, s26.present, stop-.001f);
    float right = oneios_optical_for_display(&s26, s26.present, stop+.001f);
    assert(left <= native && native <= right && right-left < .004f);
  }
  assert(!oneios_optical_for_display(&s26, s26.present, INFINITY));
  assert(!oneios_optical_for_display(&s26, s26.present, 1e20f));


}
"#,
        ]
        .concat()
        // The fixture exercises the provider's C-only controls. Real ISP
        // keeps this macro, but standalone C has no CoreVideo types.
        .replace("#define ONEIOS_GUEST_DELIVERY_COREVIDEO 1\n", "");
        fs::write(dir.join("controls.c"), source).unwrap();
        let binary = dir.join("controls");
        assert!(Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()))
            .current_dir(&dir)
            .args(["-std=c11", "controls.c", "-lm", "-o"])
            .arg(&binary)
            .status()
            .unwrap()
            .success());
        let status = Command::new(&binary).current_dir(&dir).status().unwrap();
        let _ = fs::remove_dir_all(&dir);
        assert!(status.success());
    }

    #[test]
    fn digital_mic_has_an_input_volume_range_and_unity_gain_by_default() {
        let with_jack = MIC_FIXTURE.replacen("kObjSource\n};", "kObjSource, kObjJack\n};", 1);
        assert!(patch_audio_mic(&with_jack).unwrap().contains("kObjSource, kObjJack, kObjMicVolume\n};"));
        let patched = patch_audio_mic(MIC_FIXTURE).unwrap();
        for part in [
            "children[] = {kObjMic, kObjSource, kObjMicVolume}",
            "controls[] = {kObjSource, kObjMicVolume}",
            "case kAudioLevelControlPropertyDecibelRange",
            "PUT(AudioObjectPropertyScope, kAudioObjectPropertyScopeInput)",
            "put_array(kMicSourceIDs, kMicSources,",
            "PropertiesChanged(gHost, kObjSource, 1, &current)",
        ] {
            assert!(patched.contains(part), "{part}");
        }
        assert!(patch_audio_mic(AUDIO_FIXTURE).is_err());
        let dir = std::env::temp_dir().join(format!("oneios-mic-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let source = [
            "#include <assert.h>\n#include <math.h>\n#include <stdatomic.h>\n#include <stdbool.h>\n#include <stdint.h>\n#include <stddef.h>\n#include <string.h>\n",
            MIC_GAIN_C,
            MIC_SOURCES_C,
            r#"
int main(void) {
  int16_t pcm[4] = {-32768, 32767, 1000, 0};
  mic_gain(pcm, 4);
  assert(pcm[0] == -32768 && pcm[1] == 32767 && pcm[2] == 1000);
  assert(mic_db(1) == 0 && mic_db(0) == -64 && mic_scalar(-32) == 0.5f && mic_scalar(6) == 1 && mic_scalar(-99) == 0);
  assert(mic_clamp(NAN) == 0);
  atomic_store(&gMicScalar, mic_scalar(-6.0206f));
  mic_gain(pcm, 4);
  assert(pcm[0] < -16300 && pcm[0] > -16450 && pcm[2] >= 498 && pcm[2] <= 501);
  atomic_store(&gMicScalar, 0.0f);
  mic_gain(pcm, 4);
  assert(!pcm[0] && !pcm[1] && !pcm[2]);
  // VirtualAudio's writes: a list, IDs of its own, more than there are. Never refused.
  const uint32_t two[2] = {kMicSourceIDs[1], kMicSourceIDs[0]}, own = 0x696d6963, many[6] = {1, 2, 3, 4, 5, 6};
  assert(!mic_select(kMicSourceIDs, 1) && mic_select(two, 2) && !mic_select(two, 2) && gMicSelectedCount == 2);
  assert(mic_select(&own, 1) && gMicSelected[0] == own && gMicSelectedCount == 1);
  assert(mic_select(many, 6) && gMicSelectedCount == kMicSources && gMicSelected[3] == 4);
  assert(mic_source_index(&kMicSourceIDs[2], 4) == 2 && mic_source_index(&own, 4) == 0 && mic_source_index(0, 0) == 0);
}
"#,
        ]
        .concat();
        fs::write(dir.join("mic.c"), source).unwrap();
        let built =
            Command::new("cc").current_dir(&dir).args(["-std=c11", "mic.c", "-o", "mic", "-lm"]).status().unwrap();
        let ran = built.success() && Command::new(dir.join("mic")).status().unwrap().success();
        let _ = fs::remove_dir_all(&dir);
        assert!(ran);
    }

    #[test]
    fn audio_driver_preserves_stereo_cycles_and_restarts_its_clock() {
        assert!(patch_audio_driver("").is_err());
        assert!(patch_audio_driver(&AUDIO_FIXTURE.repeat(2)).is_err());
        let dir = std::env::temp_dir().join(format!("oneios-speaker-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let source = [
            r#"
#include <assert.h>
#include <errno.h>
#include <fcntl.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#ifndef O_CLOEXEC
#define O_CLOEXEC 02000000
#endif
#include <unistd.h>
enum { kSpeaker, kActuator, kDeviceCount, kObjStream = 3, kObjMic = 6, kObjInput = 7,
       kBytesPerFrame = 4, kPeriodFrames = 4800 };
typedef uint32_t UInt32;
typedef uint64_t UInt64;
typedef double Float64;
static UInt64 tick;
static UInt64 mach_absolute_time(void) { return tick; }
typedef struct { unsigned mBitsPerChannel, mBytesPerFrame, mFramesPerPacket, mBytesPerPacket; } Format;
static unsigned calls;
static unsigned closes;
static int error;
static int gLog;
static void mic_log(int log, const char *format, ...);
#define os_log mic_log
static unsigned char record[2048];
static int mic_open_calls, mic_close_calls, mic_results[2], mic_errors[2];
static char mic_logs[512];
static int mic_open(const char *path, int flags) {
  int n = mic_open_calls++;
  assert(n < 2);
  if (n == 0) assert(!strcmp(path, "/dev/idroid-mic-pcm") && flags == (O_RDONLY | O_NONBLOCK | O_CLOEXEC));
  else assert(!strcmp(path, "/dev/idroid-mic-demand") && flags == (O_RDWR | O_NONBLOCK | O_CLOEXEC));
  if (mic_results[n] < 0) errno = mic_errors[n];
  return mic_results[n];
}
static int mic_close(int fd) {
  if (fd == 42) {
    closes++;
    return 0;
  }
  assert(fd == 41);
  mic_close_calls++;
  errno = EINTR;  // ensure diagnostic uses open's errno, not errno after cleanup
  return 0;
}
static void mic_log(int log, const char *format, ...) {
  (void)log;
  const char *kind = strstr(format, "endpoint") ? "endpoint" : "state";
  size_t used = strlen(mic_logs);
  snprintf(mic_logs + used, sizeof mic_logs - used, "%s: ", kind);
  used = strlen(mic_logs);
  if (strstr(format, "%{public}s endpoint open failed (errno %d)")) {
    const char *endpoint = "";
    int error = 0;
    va_list ap;
    va_start(ap, format);
    endpoint = va_arg(ap, const char *);
    error = va_arg(ap, int);
    va_end(ap);
    snprintf(mic_logs + used, sizeof mic_logs - used, "%s endpoint open failed (errno %d)", endpoint, error);
  } else if (strstr(format, "%{public}s")) {
    const char *state = "";
    va_list ap;
    va_start(ap, format);
    state = va_arg(ap, const char *);
    va_end(ap);
    snprintf(mic_logs + used, sizeof mic_logs - used, "%s", state);
  } else {
    va_list ap;
    va_start(ap, format);
    vsnprintf(mic_logs + used, sizeof mic_logs - used, format, ap);
    va_end(ap);
  }
  strncat(mic_logs, "\n", sizeof mic_logs - strlen(mic_logs) - 1);
}
static int close_speaker(int fd) {
  assert(fd == 42);
  closes++;
  return 0;
}
static ssize_t capture(int fd, const void *src, size_t n) {
  assert(fd == 42 && n && n <= sizeof record);
  calls++;
  if (error) { errno = error; error = 0; return -1; }
  memcpy(record, src, n);
  return n;
}
#define open mic_open
#define close mic_close
#define write capture
"#,
            &patch_audio_driver(AUDIO_FIXTURE).unwrap(),
            r#"
static UInt64 check_stamp(int i, UInt64 frames, UInt64 ticks) {
  Float64 sample;
  UInt64 host, seed;
  stamp(i, &sample, &host, &seed);
  assert(sample == frames && host == ticks);
  return seed;
}
static void check_clock(int i, UInt32 numer, UInt32 denom, UInt64 period) {
  gHostTicksPerFrame = (1e9 / 48000.0) * denom / numer;
  assert(gHostTicksPerFrame * kPeriodFrames == period);
  const UInt64 anchor = tick;
  start_clock(i);
  const UInt64 first = check_stamp(i, 0, anchor);
  tick += period - 1;
  assert(check_stamp(i, 0, anchor) == first);
  start_clock(i);
  ++tick;
  assert(check_stamp(i, kPeriodFrames, anchor + period) == first);
  stop_clock(i);
  // A second client still owns the device. A late read must catch up immediately.
  tick += 5 * period + 1;
  assert(check_stamp(i, 6 * kPeriodFrames, anchor + 6 * period) == first);
  tick += 2 * period;
  stop_clock(i);
  tick += 15 * period;
  stop_clock(i);
  assert(check_stamp(i, 8 * kPeriodFrames, anchor + 8 * period) == first);
  start_clock(i);
  const UInt64 second = check_stamp(i, 0, tick);
  assert(second != first);
  stop_clock(i);
  // The generation identifies the run even if two starts share the same host tick.
  start_clock(i);
  assert(check_stamp(i, 0, tick) != second);
  stop_clock(i);
}
static void check_microphone_initialization(void) {
  mic_open_calls = mic_close_calls = 0;
  memset(mic_results, 0, sizeof mic_results);
  memset(mic_errors, 0, sizeof mic_errors);
  mic_logs[0] = 0;
  gMic = gDemand = -1;
  mic_results[0] = -1;
  mic_errors[0] = ENOENT;
  initialize_microphone();
  assert(mic_open_calls == 1 && mic_close_calls == 0 && !mic_available());
  assert(strstr(mic_logs, "PCM endpoint open failed (errno 2)"));
  assert(strstr(mic_logs, "input not published"));

  mic_open_calls = mic_close_calls = 0;
  mic_logs[0] = 0;
  gMic = gDemand = -1;
  mic_results[0] = 41;
  mic_results[1] = -1;
  mic_errors[1] = EACCES;
  initialize_microphone();
  assert(mic_open_calls == 2 && mic_close_calls == 1 && !mic_available());
  assert(strstr(mic_logs, "demand endpoint open failed (errno 13)"));
  assert(strstr(mic_logs, "input not published"));

  mic_open_calls = mic_close_calls = 0;
  mic_logs[0] = 0;
  gMic = gDemand = -1;
  mic_results[0] = 41;
  mic_results[1] = 42;
  initialize_microphone();
  assert(mic_open_calls == 2 && mic_close_calls == 0 && mic_available());
  assert(strstr(mic_logs, "input ready for publication (device 7, stream 6)"));
}
int main(void) {
  check_microphone_initialization();
  const Format fmt = {16, 4, 1, 4};
  Format padded = fmt;
  padded.mBytesPerFrame = 8;
  assert(accepts(&fmt, &fmt, kObjStream) && !accepts(&padded, &fmt, kObjStream));
  padded = fmt;
  padded.mBytesPerPacket = 8;
  assert(!accepts(&padded, &fmt, kObjStream));
  padded.mFramesPerPacket = 2;
  padded.mBytesPerPacket = 4;
  assert(!accepts(&padded, &fmt, kObjStream));
  tick = 1234567890123ULL;
  check_clock(kSpeaker, 125, 3, 2400000);
  check_clock(kActuator, 125, 3, 2400000);
  check_clock(kSpeaker, 1, 1, 100000000);
  check_clock(kActuator, 625, 12, 1920000);
  gSpeaker = 42;
  (void)kFormat;
  init_speaker_format();
  start();
  const uint32_t header[] = {0x55414449, 48000, 2, 16};
  assert(calls == 1 && !memcmp(header, record, sizeof header));
  int16_t pcm[512][2];
  for (int i = 0; i < 512; ++i) { pcm[i][0] = -32768 + i; pcm[i][1] = 32767 - i; }
  mix(pcm, 0);
  mix(NULL, 512);
  assert(calls == 1);
  error = EINTR;
  mix(pcm, 512);
  assert(calls == 3 && !memcmp(record, pcm, sizeof pcm));
  error = EAGAIN;
  mix(pcm, 512);
  assert(calls == 4);
  error = EINTR;
  start();
  assert(calls == 6 && !memcmp(header, record, sizeof header));
  error = EAGAIN;
  start();
  assert(calls == 7 && closes == 1 && gSpeaker == -1);
  mix(pcm, 512);
  assert(calls == 7);
}
"#,
        ]
        .concat();
        fs::write(dir.join("speaker.c"), source).unwrap();
        assert!(Command::new("cc")
            .current_dir(&dir)
            .args(["-std=c11", "speaker.c", "-o", "speaker"])
            .status()
            .unwrap()
            .success());
        let status = Command::new(dir.join("speaker")).status().unwrap();
        let _ = fs::remove_dir_all(&dir);
        assert!(status.success());
    }

    #[test]
    fn patch_camera_provider_fails_loudly_on_missing_anchor() {
        assert!(patch_camera_provider("void provider(void) {}\n").is_err());
    }

    #[test]
    fn camera_active_handlers_exclude_passive_outputs_in_modern_and_legacy_source() {
        let mk = |enumeration: &str| {
            format!(
                "static NSArray *stream_outputs(NSDictionary *props) {{\n  {enumeration} {{\n    if (![enabled[name] boolValue]) continue;\n    *hasStill |= still;\n  }}\n  return outputs;\n}}\n// other reader\nfor (NSString *name in enabled) {{}}\n"
            )
        };
        let active =
            r#"for (NSString *name in @[ @"PrimaryScaler", @"SecondaryScaler", @"IntermediateTap", @"StillImage" ])"#;
        for old in
            ["for (NSString *name in enabled)", r#"for (NSString *name in @[ @"PrimaryScaler", @"StillImage" ])"#]
        {
            let expected = mk(active).replace(
                "    *hasStill |= still;",
                "    if (still && !oneios_still_pool_allows_nv12((CVPixelBufferPoolRef)pool)) continue;\n    *hasStill |= still;",
            );
            assert_eq!(restrict_camera_sample_handlers(&mk(old)).unwrap(), expected);
        }
        assert!(restrict_camera_sample_handlers(&mk("for (NSString *name in unverified)")).is_err());
        let named = mk("for (NSString *name in enabled)").replace(
            "*hasStill |= still;",
            r#"*hasStill |= still; NSDictionary *output = @{@"StillImage" : @(still), @"Preview" : @(preview)};"#,
        );
        assert!(restrict_camera_sample_handlers(&named).unwrap().contains(r#"@"OneIOSOutputName" : name"#));
    }

    #[test]
    fn patch_camera_provider_adds_boot_prewarm_hooks_v3_table_multilens_and_controls() {
        // Test against the real upstream idroid/guest/camera/provider.m if present in the repo checkout,
        // otherwise fall back to the test fixture.
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let real_candidates = [
            root.join("external/ikernel-oneios/guest/camera/provider.m"),
            root.join("out/ref/idroid/guest/camera/provider.m"),
        ];
        let raw = if let Some(path) = real_candidates.into_iter().find(|p| p.is_file()) {
            fs::read_to_string(&path).unwrap()
        } else {
            let dir = std::env::temp_dir().join(format!("oneios-cam-patch-test-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            write_fixture_idroid(&dir);
            let s = fs::read_to_string(dir.join("guest/camera/provider.m")).unwrap();
            let _ = fs::remove_dir_all(&dir);
            s
        };

        let patched = patch_camera_provider(&raw).expect("patch_camera_provider must succeed");
        assert!(!patched.contains("\"encoder.h\""));
        assert!(!patched.contains("registerVideoEncoder("));
        if raw.contains("#include \"nv12.h\"") {
            assert!(patched.contains("bool nv12 = oneios_processed_nv12_output(pixel);"));
            assert!(patched.contains("!still && format == kCVPixelFormatType_32BGRA"));
            assert!(patched.contains("fill_bgra(pixel, payload"));
            assert_eq!(patched.matches("free(scratch.bytes)").count(), 1);
            assert!(patched.contains("#define ONEIOS_CAMERA_BGRA 1"));
            assert!(!patched.contains("[video release];"));
        }
        assert_eq!(
            patched.contains("oneios-camera-strict-nv12-start-v1"),
            raw.contains("static uint8_t flash_command_for_value(")
        );
        if raw.contains("static uint8_t flash_command_for_value(") {
            assert!(patched.contains("const uint8_t shutter = 1;"));
            assert!(
                patched.contains("else if (true && strict && state->separateVideoTransport && !state->zoomVideoMode")
            );
            assert!(patched.contains("if (state->separateVideoTransport) ++state->shuttersPending"));
            assert!(patched.contains("if (photoAck && tag) { frameRole = (uint8_t)stillRole; stillRole = -1; }"));
            assert!(patched.contains("command == CAMERA_CMD_STILL_FLASH_AUTO ? 3"));
            assert!(patched.contains("stop_stream_internal(stream, true)"));
            assert!(!patched.contains("send(fd, &enableMeta"));
        }
        assert!(!patched.contains("send_metering(state,"));
        assert!(!patched.contains("start_controls(state, control)"));
        if raw.contains("static void send_target_fps_locked(") {
            assert!(patched.contains("fps == state->wireFPS"));
            assert!(!patched.contains("uint8_t cmd[3] = {CAMERA_CMD_TARGET_FPS"));
        }
        assert!(patched.contains("state->videoFormatNames.count > 0 && state->videoFPS > 0"));
        assert!(patched.contains("out[n++] = ONEIOS_OP_SET_FPS; out[n++] = 4;"));
        assert!(!patched.contains("/dev/idroid-camera-ultrawide-stream"));
        assert!(patched.contains("/dev/idroid-camera-front-stream"));
        assert!(patched.contains("/dev/idroid-camera-stream"));
        if raw.contains("VideoMaxIntegrationTime") {
            assert!(patched.contains("VideoMaxIntegrationTime"));
        }
        // Boot 39 failed on the first Back stream, before the group received a port map.
        let stream = patched.split_once("static int oneios_stream_copy_impl(").unwrap().1;
        let (read, write) = stream.split_once("static int oneios_set_impl(").unwrap();
        assert!(patched.contains(r#"oneiosSecondaryConfig = @"SynchronizedStreamsSecondaryStreamConfiguration";"#));
        assert!(read.contains("if (!state->front) props[oneiosSecondaryConfig]"));
        let check = "if (!state->front && [oneiosSecondaryConfig isEqualToString:(NSString *)k])";
        let get = read.split_once(check).unwrap().1.split_once("return 0;").unwrap().0;
        assert!(get.contains("[state->properties[oneiosSecondaryConfig] retain]"));
        assert!(get.contains(r#"@"PrimaryToSecondaryFrameRateRatio": @1, @"FrameSkippingEnabled": @0"#));
        let put = write.split_once(check).unwrap().1.split_once("CFSTR(\"TorchLevel\")").unwrap().0;
        assert!(put.contains(r#"((NSDictionary *)v)[@"PrimaryToSecondaryFrameRateRatio"]"#));
        assert!(put.contains("if ((id)v == [NSNull null]) v = NULL;"));
        // BW checks the property list *before* calling copyProperty. Both steps must
        // work for the V54 group, even when no pair of cameras has a measured pose.
        let group = patched
            .split_once("static int oneios_sync_group_copy_impl(CFTypeRef o, CFStringRef k, CFAllocatorRef a, CFTypeRef *out) {")
            .unwrap()
            .1;
        let (copy, set) = group
            .split_once("static int oneios_sync_group_set_impl(CFTypeRef o, CFStringRef k, CFTypeRef v) {")
            .unwrap();
        let (supported, reads) = copy.split_once("} else if").unwrap();
        assert!(supported.contains("@\"Extrinsics\": ro"));
        let extrinsics = reads.split_once("CFSTR(\"Extrinsics\")").unwrap().1.split_once("} else").unwrap().0;
        assert!(extrinsics.contains("value = @{};"));
        assert!(set.contains("if (CFEqual(k, CFSTR(\"Extrinsics\"))) return -12782;"));
        for needle in [
            "__attribute__((constructor))",
            "oneios_camera_provider_init",
            "oneios_disable_ane_smartstyle",
            "oneios_disable_boot_shader_prewarm",
            "CMImagingShadersPrecompilation",
            "PTEffect",
            "CNUShaderPrewarm",
            "CMIDemosaicStage",
            "FigCaptureLockScreenPrewarmingMonitor",
            "BWFigCaptureDeviceVendor",
            "oneios_request_streams",
            "oneios_relinquish_streams",
            "SO_NOSIGPIPE",
            "Back Ultra Wide Camera",
            "indexOfObjectIdenticalTo:master",
            "SynchronizationPrimaryStream",
            "PrimaryStreamConfigurationSupportedKeys",
            "SecondaryStreamConfigurationByPortType",
            "AutoExposureControlStream",
            "AutoFocusControlStream",
            "AutoWhiteBalanceControlStream",
            "if (!wide->control) oneios_group_role_locked(wide, -1, ms->physicalRole);",
            "indexOfObjectIdenticalTo:(id)active->streamObject",
            "oneios_set_bias_locked(state, fd, d, isGain)",
            "oneios_set_bias_locked(st, fd, bias, false)",
            "synchronizedStreamsClientBaseZoomFactorsByPortType",
            "if (rearStreams.count != zoom.count) continue;",
            "if (rearStreams.count == 3) [groups insertObject:(id)sgObj atIndex:0];",
            "clientBaseZoomFactorsByPortType",
            "if (activation && [requested indexOfObjectIdenticalTo:selected] == NSNotFound)",
            "oneios_initial_options(opts, strict, state->role, wire)",
            "memcpy(&state->previewFeedback, record + 1, 4);",
            "if (raw) out[n++] = 3;",
            "oneios_private_startup_options(opts, sizeof(opts), offerGroup, state->role, wire, state->offeredLogicalMilli)",
            "oneios_system_render(mosaic, sensorMetadata, pixel)",
            "oneios_dng_header(sensor, sensorMetadata, sensorSize[0], sensorSize[1])",
            "(int16_t)(feedback >> 16) / 1000.0",
            "oneios_auto_focus_locked(state, fd, false, region);",
            "sg->props[@\"BaseZoomFactorsByPortType\"] = zoom;",
            "oneios_group_role_locked(active, fd, ms->physicalRole)",
            "oneios_unlock_active_stream(active)",
            "Back Telephoto Camera",
            "ONEIOS_OP_SELECT_ROLE",
            "ONEIOS_OP_AF_MODE",
            "ONEIOS_OP_AF_TRIGGER",
            "ONEIOS_OP_AF_REGION",
            "ONEIOS_OP_FOCUS_POSITION",
            "oneios_set_focus_position_locked(state, fd, d)",
            "oneios_set_focus_position_locked(st, fd, pos)",
            "state->focusPosition * 255.0f",
            "ONEIOS_OP_AE_MODE",
            "ONEIOS_OP_AE_LOCK",
            "ONEIOS_OP_AE_BIAS",
            "ONEIOS_OP_AE_REGION",
            "ONEIOS_OP_ISO",
            "ONEIOS_OP_EXPOSURE_DURATION",
            "ONEIOS_OP_ZOOM",
            "ONEIOS_OP_FLASH_MODE",
            "ONEIOS_OP_TORCH_LEVEL",
            "ONEIOS_OP_RESET_CONTROLS",
            "oneios_replay_controls",
            "oneios.camera.still",
            "lastPts[tag]",
            "oneios_pick_stream_format",
            "oneios_update_outputs(base, (NSDictionary *)v)",
            "oneios_select_format_locked(state, wanted, &retired)",
            "oneios_profiled_movie_locked(state)",
            "oneios_has_movie_contract(state->zoomInventory.hasModeTable, state->separateVideoTransport,",
            "oneios_set_movie_rate_locked(state, v, side, &retired)",
            "oneios_scope_movie_bounds(&state->movieRateBounds, state->role, previousIndex != wanted);",
            "oneios_named_tuple(state->supportedFormats, state->videoFormatNames, (int)i) == tuple",
            "wire[2] = state->videoFPS",
            "state->movieRateBounds = (struct OneIOSRateBounds){0};",
            "shutdown(retired, SHUT_RDWR)",
            "oneios_start_session(stream, session)",
            "oneios_restart_due_locked(state, restart)",
            "state->formatRestartPending = false;",
            "oneios-camera-standby-video-v1",
            "iDroidStandbyVideoModes",
            "oneios_stream_busy_for_standby(state)",
            "if (guardedMovie) return 0;",
            "oneios_group_movie_route_allowed(&owner->zoomInventory",
            "iDroidSeparateVideoTransport",
            "state->outputWrites = 0;",
            "oneios_can_emit_revision(state->session, session, state->control, state->outputRevision, frameOutputRevision)",
            "frameStats[stats].threshold",
            "oneios-frame: final received_video=",
            "if (live) copiedEmit(pixel, pts)",
            "CMVideoFormatDescriptionCreate(NULL, 0x34323066u, previewWidth, previewHeight",
            "oneios_install_still_sink();",
            "oneios_install_preview();",
            "port->standbyPort = grouped",
            "oneios_install_transport_ports();",
            "oneios_apply_rear_zoom_and_lens_locked(st, fd, zoom, st->groupWideBase)",
            "if (multiplex) return current;",
            "SynchronizedStreamsIsPrimaryStream",
            "TotalSensorCropRect",
            "FocalLengthIn35mmFilm",
            "FocalLenIn35mmFilm",
            "config[@\"PixelFormat\"] = base[@\"PixelFormat\"]",
            "multiCameraStitchingEnabled:sensorBinningFactor:",
            "lensByRole[@(ONEIOS_ROLE_TELE5)] = tele5",
            "oneios_still_sources(device, outputs)",
            "oneios_ret_empty_array",
            "sensorRawStillImageOutputsEnabled",
            "isLearnedNRSupported",
            "intelligentDistortionCorrectionSupported",
            "portTypesWithIntelligentDistortionCorrectionEnabled",
            "H13FastPostDemosaicProc",
            "CMIStyleEngineProcessor",
        ] {
            assert!(patched.contains(needle), "patched provider.m missing expected symbol/hook: {needle}");
        }
        for needle in [
            "state->openingSession = expectedSession",
            "oneios-mode: physical-start-denied",
            "oneios-mode: physical-start-invalidated",
        ] {
            assert!(patched.contains(needle), "provider missing start guard: {needle}");
        }
        if raw.contains("  CFStringRef unique;") {
            assert!(patched.contains("state->session != requestedSession"));
            assert!(!patched.contains("validateMovieAtCommit"));
            let (_, validation) = patched.split_once("// open() releases the lock, so the current graph").unwrap();
            let (before_start, _) =
                validation.split_once("oneios_initial_options(opts, strict, state->role, wire)").unwrap();
            assert!(before_start.contains("oneios_initial_graph_locked(state, &latestStill, &stillDeferred, true)"));
            assert!(before_start.contains("if (!ready && !restart)"));
            assert!(before_start.contains("state->hasStillOutput = latestStill"));
            assert!(!patched.contains("cameraEncoderStarting()"));
            assert!(!patched.contains("startupLimits"));
        }
        assert!(!patched.contains("MSG_NOSIGNAL"), "iOS lacks MSG_NOSIGNAL; must use SO_NOSIGPIPE");
        assert!(!patched.contains("CMCapture.framework/D27/AVCaptureSession.plist"));
    }

    #[test]
    fn unit_stamp_changes_when_inputs_or_toolchain_change() {
        let dir = std::env::temp_dir().join(format!("oneios-ikernel-guest-stamp-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        write_fixture_idroid(&dir);

        let cache = dir.join("cache");
        let (units, _) = plan_units(&dir, &dir, &cache, &[GuestPart::Installer], "27.0", None, false).unwrap();
        let u = &units[0];
        let s1 = unit_stamp(u, Path::new("/sdk/27"), Path::new("/tbd"), "956.6").unwrap();
        let s2 = unit_stamp(u, Path::new("/sdk/27"), Path::new("/tbd"), "956.6").unwrap();
        assert_eq!(s1, s2);

        // Changing a sibling header invalidates the stamp.
        fs::write(dir.join("guest/installer/adhoc_sign.h"), "// modified\n").unwrap();
        let s3 = unit_stamp(u, Path::new("/sdk/27"), Path::new("/tbd"), "956.6").unwrap();
        assert_ne!(s1, s3);

        // Changing the SDK path invalidates the stamp.
        let s4 = unit_stamp(u, Path::new("/sdk/28"), Path::new("/tbd"), "956.6").unwrap();
        assert_ne!(s3, s4);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn macos_guest_parts_are_opt_in_and_plan_expected_bundles() {
        let default = resolve_parts(&[]);
        for p in [GuestPart::AudioMac, GuestPart::DnsMac, GuestPart::MacInput] {
            assert!(!default.contains(&p), "{p:?} must not be in default iOS parts");
        }
        assert_eq!(
            resolve_parts(&[GuestPart::MacInput, GuestPart::AudioMac, GuestPart::DnsMac]),
            [GuestPart::AudioMac, GuestPart::DnsMac, GuestPart::MacInput]
        );

        let dir = std::env::temp_dir().join(format!("oneios-ikernel-guest-mac-plan-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for (rel, content) in [
            ("guest/audio/idroid_audio.c", "// audio\n"),
            (
                "guest/audio/Info-mac.plist",
                "<plist><dict><key>CFBundleIdentifier</key><string>dev.idroid.audio</string></dict></plist>",
            ),
            ("guest/dns/idroid-dns.c", "// dns\n"),
            ("guest/dns/idroid-dns.entitlements", "<plist><dict/></plist>"),
            ("guest/panel/mac-input.c", "// mac-input\n"),
        ] {
            let p = dir.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, content).unwrap();
        }
        let units = plan_mac_units(&dir, &[GuestPart::AudioMac, GuestPart::DnsMac, GuestPart::MacInput]).unwrap();
        assert_eq!(units.len(), 3);

        let audio = &units[0];
        assert_eq!(audio.cache_key, "audio-mac");
        assert_eq!(
            audio.dest_rel,
            Path::new("guest-mac/Library/Audio/Plug-Ins/HAL/iDroidAudio.driver/Contents/MacOS/iDroidAudio")
        );
        assert_eq!(
            audio.plist_copy.as_ref().map(|(_, d)| d.as_path()),
            Some(Path::new("guest-mac/Library/Audio/Plug-Ins/HAL/iDroidAudio.driver/Contents/Info.plist"))
        );
        assert!(audio.flags.iter().any(|f| f == "-DIDROID_AUDIO_MAC=1"));

        let dns = &units[1];
        assert_eq!(dns.cache_key, "dns-mac");
        assert_eq!(dns.dest_rel, Path::new("guest-mac/usr/libexec/idroid-dns"));
        assert!(dns.entitlements.is_some());

        let input = &units[2];
        assert_eq!(input.cache_key, "mac-input");
        assert_eq!(input.dest_rel, Path::new("guest-mac/usr/libexec/idroid-mac-input"));
        assert_eq!(input.expected_arch, "arm64");

        let _ = fs::remove_dir_all(&dir);
    }
}
