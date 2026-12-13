//! sapd: the App Store's action signature, made on the phone.
//!
//! The phone binary: listens on `127.0.0.1:8099` and signs the AMS Mescal
//! requests the store daemons send, so the storefront/catalog/Today/Weather
//! chain can carry a real `X-Apple-ActionSignature` (docs/sapd.md).
//!
//! Subcommands:
//!   sapd serve             the HTTP service (default)
//!   sapd assets fetch DIR  download + verify the four pinned Apple files into
//!                          DIR/Library/Caches/ipatool/sap (the build-time
//!                          fetch; also the phone's fallback when its cache is
//!                          missing)
//!   sapd --help
//!
//! Build: oneios-tool build guest sapd (host and aarch64-apple-ios). No Python,
//! no Apple code in the tree: the four files and Unicorn live in git-ignored out/.

use std::path::{Path, PathBuf};

use sapd::service::Service;
use sapd::signer::Config;

const USAGE: &str = "usage: sapd [serve] | sapd assets fetch DIR | sapd --help";

/// The sapd-home override the reference uses on the phone: `$SAPD_HOME`, or the
/// binary's sibling `sapd-home` when it holds the asset cache. On the phone the
/// boot job forces HOME=/var/mobile, so sapd sets its own HOME to find the
/// shipped cache (read-only). On the host the same override lets a build fetch
/// into the build directory.
fn home_override() -> Option<PathBuf> {
    if let Some(h) = std::env::var_os("SAPD_HOME") {
        if !h.is_empty() {
            return Some(PathBuf::from(h));
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        let home = exe.parent()?.join("sapd-home");
        if home.join("Library/Caches/ipatool/sap").is_dir() {
            return Some(home);
        }
    }
    None
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None | Some("serve") => serve(),
        Some("assets") if args.get(1).map(String::as_str) == Some("fetch") => {
            let Some(dir) = args.get(2) else {
                eprintln!("{USAGE}");
                std::process::exit(2);
            };
            assets_fetch(Path::new(dir));
        }
        Some("--help" | "-h") => {
            println!("{USAGE}");
        }
        Some(other) => {
            eprintln!("sapd: unknown command {other}\n{USAGE}");
            std::process::exit(2);
        }
    }
}

/// Raise our own jetsam memory limit to 256 MB on iOS before Unicorn maps
/// CoreFP and its JIT code buffers. Failures are logged and ignored so
/// non-entitled environments keep running.
#[cfg(target_os = "ios")]
fn raise_jetsam_limit() {
    const MEMORYSTATUS_CMD_SET_MEMLIMIT_PROPERTIES: u32 = 7;
    const MEMORYSTATUS_MEMLIMIT_ATTR_FATAL: u32 = 0x1;
    const SAPD_MEMLIMIT_MB: i32 = 256;

    #[repr(C)]
    struct MemorystatusMemlimitProperties {
        memlimit_active: i32,
        memlimit_active_attr: u32,
        memlimit_inactive: i32,
        memlimit_inactive_attr: u32,
    }

    extern "C" {
        fn memorystatus_control(
            command: u32,
            pid: i32,
            flags: u32,
            buffer: *mut libc::c_void,
            buffersize: libc::size_t,
        ) -> libc::c_int;
    }

    let mut props = MemorystatusMemlimitProperties {
        memlimit_active: SAPD_MEMLIMIT_MB,
        memlimit_active_attr: MEMORYSTATUS_MEMLIMIT_ATTR_FATAL,
        memlimit_inactive: SAPD_MEMLIMIT_MB,
        memlimit_inactive_attr: MEMORYSTATUS_MEMLIMIT_ATTR_FATAL,
    };

    let rc = unsafe {
        memorystatus_control(
            MEMORYSTATUS_CMD_SET_MEMLIMIT_PROPERTIES,
            libc::getpid(),
            0,
            (&mut props as *mut MemorystatusMemlimitProperties).cast::<libc::c_void>(),
            std::mem::size_of::<MemorystatusMemlimitProperties>(),
        )
    };
    if rc != 0 {
        let err = std::io::Error::last_os_error();
        eprintln!("sapd: memorystatus_control(256 MB) failed (continuing): {err}");
    }
}

#[cfg(not(target_os = "ios"))]
fn raise_jetsam_limit() {}

fn serve() {
    raise_jetsam_limit();
    let home = home_override();
    let service = Service::new(Config::oneios(), home);
    if let Err(e) = service.serve() {
        eprintln!("sapd: {e:#}");
        std::process::exit(1);
    }
}

fn assets_fetch(dir: &Path) {
    eprintln!("sapd: verifying Apple SAP assets in {}", dir.display());
    // Reuse a complete, digest-verified cache. `load` downloads only when the
    // cache is absent or invalid, and writes a newly downloaded bundle back.
    match sapd::assets::load(Some(dir)) {
        Ok(_) => {
            let cache = sapd::assets::cache_directory(Some(dir));
            eprintln!("sapd: four Apple SAP assets verified and cached in {}", cache.display());
        }
        Err(e) => {
            eprintln!("sapd: fetch failed: {e:#}");
            std::process::exit(1);
        }
    }
}
