// SPDX-License-Identifier: Apache-2.0
//! `build gunyah setup`: prepare a host or an Android phone for `build gunyah full`.
//!
//! It checks the tools every step of a full build needs (installing the missing distribution packages after a
//! confirmation, on Arch, Debian/Ubuntu and Termux), fetches the pinned kernel sources and references, and reports
//! the iOS user-space toolchain the optional GPU add-on needs. Nothing here is Docker: the host modules come from the
//! pinned DDK archives and the rest are ordinary tools. Running it again is safe: everything already in place stays.

use super::{worker_tool, Ctx, FullOptions, Result};
use oneios_common::job;
use std::fs;
use std::io::{IsTerminal, Write};
use std::path::Path;
use std::process::Command;

/// A tool a full build uses, its alternatives and the packages that install it per package manager.
struct Need {
    label: &'static str,
    tools: &'static [&'static str],
    apt: &'static str,
    pacman: &'static str,
    termux: &'static str,
    /// Only on an x86_64 host (the arm64 host has its own compiler).
    x86_64_only: bool,
    /// Only when the GPU boot add-on (the iOS user-space toolchain) is built.
    guest_only: bool,
}

const NEEDS: &[Need] = &[
    Need {
        label: "bash",
        tools: &["bash"],
        apt: "bash",
        pacman: "bash",
        termux: "bash",
        x86_64_only: false,
        guest_only: false,
    },
    Need {
        label: "git",
        tools: &["git"],
        apt: "git",
        pacman: "git",
        termux: "git",
        x86_64_only: false,
        guest_only: false,
    },
    Need {
        label: "make",
        tools: &["make"],
        apt: "make",
        pacman: "make",
        termux: "make",
        x86_64_only: false,
        guest_only: false,
    },
    Need {
        label: "cmake",
        tools: &["cmake"],
        apt: "cmake",
        pacman: "cmake",
        termux: "cmake",
        x86_64_only: false,
        guest_only: false,
    },
    Need {
        label: "ninja",
        tools: &["ninja"],
        apt: "ninja-build",
        pacman: "ninja",
        termux: "ninja",
        x86_64_only: false,
        guest_only: false,
    },
    Need {
        label: "python3",
        tools: &["python3", "python"],
        apt: "python3",
        pacman: "python",
        termux: "python",
        x86_64_only: false,
        guest_only: false,
    },
    Need {
        label: "clang",
        tools: &["clang"],
        apt: "clang",
        pacman: "clang",
        termux: "clang",
        x86_64_only: false,
        guest_only: false,
    },
    Need {
        label: "llvm-lib",
        tools: &["llvm-lib"],
        apt: "llvm",
        pacman: "llvm",
        termux: "llvm",
        x86_64_only: false,
        guest_only: false,
    },
    Need {
        label: "llvm-rc",
        tools: &["llvm-rc"],
        apt: "llvm",
        pacman: "llvm",
        termux: "llvm",
        x86_64_only: false,
        guest_only: false,
    },
    Need {
        label: "lld-link",
        tools: &["lld-link"],
        apt: "lld",
        pacman: "lld",
        termux: "lld",
        x86_64_only: false,
        guest_only: false,
    },
    Need {
        label: "dsymutil",
        tools: &["dsymutil", "llvm-dsymutil"],
        apt: "llvm",
        pacman: "llvm",
        termux: "llvm",
        x86_64_only: false,
        guest_only: false,
    },
    Need {
        label: "flex",
        tools: &["flex"],
        apt: "flex",
        pacman: "flex",
        termux: "flex",
        x86_64_only: false,
        guest_only: false,
    },
    Need {
        label: "bison",
        tools: &["bison"],
        apt: "bison",
        pacman: "bison",
        termux: "bison",
        x86_64_only: false,
        guest_only: false,
    },
    Need { label: "m4", tools: &["m4"], apt: "m4", pacman: "m4", termux: "m4", x86_64_only: false, guest_only: false },
    Need {
        label: "patch",
        tools: &["patch"],
        apt: "patch",
        pacman: "patch",
        termux: "patch",
        x86_64_only: false,
        guest_only: false,
    },
    Need {
        label: "tar",
        tools: &["tar"],
        apt: "tar",
        pacman: "tar",
        termux: "tar",
        x86_64_only: false,
        guest_only: false,
    },
    Need {
        label: "zstd",
        tools: &["zstd"],
        apt: "zstd",
        pacman: "zstd",
        termux: "zstd",
        x86_64_only: false,
        guest_only: false,
    },
    Need {
        label: "awk",
        tools: &["awk", "gawk"],
        apt: "gawk",
        pacman: "gawk",
        termux: "gawk",
        x86_64_only: false,
        guest_only: false,
    },
    Need {
        label: "xz",
        tools: &["xz"],
        apt: "xz-utils",
        pacman: "xz",
        termux: "xz-utils",
        x86_64_only: false,
        guest_only: false,
    },
    Need {
        label: "unzip",
        tools: &["unzip"],
        apt: "unzip",
        pacman: "unzip",
        termux: "unzip",
        x86_64_only: false,
        guest_only: false,
    },
    Need {
        label: "pkg-config",
        tools: &["pkg-config", "pkgconf"],
        apt: "pkg-config",
        pacman: "pkgconf",
        termux: "pkg-config",
        x86_64_only: false,
        guest_only: false,
    },
    Need {
        label: "meson",
        tools: &["meson"],
        apt: "meson",
        pacman: "meson",
        termux: "meson",
        x86_64_only: false,
        guest_only: false,
    },
    Need {
        label: "gcc",
        tools: &["gcc"],
        apt: "gcc",
        pacman: "gcc",
        termux: "gcc",
        x86_64_only: false,
        guest_only: false,
    },
    Need {
        label: "nasm",
        tools: &["nasm"],
        apt: "nasm",
        pacman: "nasm",
        termux: "nasm",
        x86_64_only: false,
        guest_only: false,
    },
    Need {
        label: "iasl",
        tools: &["iasl"],
        apt: "acpica-tools",
        pacman: "acpica",
        termux: "acpica-utils",
        x86_64_only: false,
        guest_only: false,
    },
    Need {
        label: "aarch64-linux-gnu-gcc",
        tools: &["aarch64-linux-gnu-gcc"],
        apt: "gcc-aarch64-linux-gnu",
        pacman: "aarch64-linux-gnu-gcc",
        termux: "",
        x86_64_only: true,
        guest_only: false,
    },
    Need {
        label: "rustup",
        tools: &["rustup", "cargo"],
        apt: "rustup",
        pacman: "rustup",
        termux: "rust",
        x86_64_only: false,
        guest_only: false,
    },
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Pm {
    Apt,
    Pacman,
    Termux,
}

fn detect_pm() -> Option<Pm> {
    if cfg!(target_os = "android") || Path::new("/data/data/com.termux/files/usr/bin").is_dir() {
        if worker_tool("pkg").is_some() {
            return Some(Pm::Termux);
        }
    }
    if worker_tool("apt-get").is_some() {
        Some(Pm::Apt)
    } else if worker_tool("pacman").is_some() {
        Some(Pm::Pacman)
    } else {
        None
    }
}

fn package(need: &Need, pm: Pm) -> Option<&'static str> {
    let name = match pm {
        Pm::Apt => need.apt,
        Pm::Pacman => need.pacman,
        Pm::Termux => need.termux,
    };
    (!name.is_empty()).then_some(name)
}

fn package_list(needs: &[&Need], pm: Pm) -> Vec<&'static str> {
    let mut list: Vec<&'static str> = needs.iter().filter_map(|need| package(need, pm)).collect();
    list.sort_unstable();
    list.dedup();
    list
}

fn missing_needs(guest: bool) -> Vec<&'static Need> {
    let x86_64 = cfg!(target_arch = "x86_64");
    NEEDS
        .iter()
        .filter(|need| !need.x86_64_only || x86_64)
        .filter(|need| !need.guest_only || guest)
        .filter(|need| !need.tools.iter().any(|tool| worker_tool(tool).is_some()))
        .collect()
}

fn install_command(pm: Pm, packages: &[&str]) -> (String, Vec<String>) {
    let list: Vec<String> = packages.iter().map(|p| (*p).to_owned()).collect();
    match pm {
        Pm::Termux => {
            let pkg = worker_tool("pkg").map(|p| p.display().to_string()).unwrap_or_else(|| "pkg".into());
            (pkg, vec!["install".into(), "-y".into(), "--".into()].into_iter().chain(list).collect())
        }
        Pm::Apt => {
            let mut args = vec!["install".into(), "-y".into(), "--no-install-recommends".into()];
            args.extend(list);
            if unsafe { libc::geteuid() } == 0 {
                ("apt-get".into(), args)
            } else {
                ("sudo".into(), std::iter::once("apt-get".into()).chain(args).collect())
            }
        }
        Pm::Pacman => {
            let mut args = vec!["-S".into(), "--needed".into()];
            args.extend(list);
            if unsafe { libc::geteuid() } == 0 {
                ("pacman".into(), args)
            } else {
                ("sudo".into(), std::iter::once("pacman".into()).chain(args).collect())
            }
        }
    }
}

fn approved(answer: &str) -> bool {
    matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}

fn install(pm: Pm, packages: &[&str]) -> Result<()> {
    if packages.is_empty() {
        return Err("no distribution packages are available for the missing tools; install them manually".into());
    }
    let (program, args) = install_command(pm, packages);
    let command = format!("{program} {}", args.join(" "));
    let interactive = std::io::stdin().is_terminal()
        && std::io::stderr().is_terminal()
        && std::env::var_os("CI").is_none()
        && std::env::var_os("ONEIOS_SETUP_NO_INSTALL").is_none();
    if !interactive {
        return Err(format!("missing Gunyah build tools; install first: {command}"));
    }
    eprint!("Gunyah setup: install missing packages with `{command}`? [y/N] ");
    std::io::stderr().flush().map_err(|e| format!("write dependency prompt: {e}"))?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer).map_err(|e| format!("read dependency confirmation: {e}"))?;
    if !approved(&answer) {
        return Err(format!("dependency installation declined; install manually: {command}"));
    }
    eprintln!("Gunyah setup: {command}");
    let status = Command::new(&program)
        .args(&args)
        .env("PATH", super::tool_path())
        .status()
        .map_err(|e| format!("could not run {command}: {e}"))?;
    if !status.success() {
        return Err(format!("{command} failed ({status}); install the tools and rerun setup"));
    }
    Ok(())
}

/// Whether a usable libclang.so exists (crosvm's bindgen build).
fn has_libclang() -> bool {
    if std::env::var_os("LIBCLANG_PATH").is_some_and(|p| Path::new(&p).is_dir()) {
        return true;
    }
    let looks = |dir: &Path| {
        fs::read_dir(dir).is_ok_and(|entries| {
            entries.flatten().any(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                name.starts_with("libclang-") || name == "libclang.so" || name.starts_with("libclang.so.")
            })
        })
    };
    ["/usr/lib", "/usr/lib64", "/usr/local/lib"].iter().any(|dir| looks(Path::new(dir)))
        || super::tool_dirs().iter().any(|dir| dir.parent().is_some_and(|prefix| looks(&prefix.join("lib"))))
}

/// Whether libdispatch's headers (with the BlocksRuntime macOS cc requires) are installed.
fn has_dispatch() -> bool {
    [
        "/usr/include/dispatch/dispatch.h",
        "/usr/lib/swift/dispatch/dispatch.h",
        "/usr/lib/swift/linux/dispatch/dispatch.h",
    ]
    .iter()
    .any(|path| Path::new(path).is_file())
}

/// Whether the uuid headers edk2 BaseTools needs are present.
fn has_uuid_header() -> bool {
    ["/usr/include/uuid/uuid.h", "/usr/local/include/uuid/uuid.h"].iter().any(|path| Path::new(path).is_file())
}

/// Whether the ncurses headers cctools (the native XNU toolchain) needs are present.
fn has_ncurses_header() -> bool {
    ["/usr/include/ncurses.h", "/usr/include/curses.h", "/usr/include/ncurses/ncurses.h"]
        .iter()
        .any(|path| Path::new(path).is_file())
}

fn has_native_kapi_libs() -> bool {
    ["/usr/include/bpf/btf.h", "/usr/include/libelf.h", "/usr/include/zlib.h", "/usr/include/zstd.h"]
        .iter()
        .all(|path| Path::new(path).is_file())
}

/// Distribution packages for libraries that have no executable to probe. Unknown package managers get none and
/// the clear message from report_extra_requirements.
fn extra_packages(pm: Pm) -> Vec<&'static str> {
    let native = cfg!(target_arch = "aarch64") && cfg!(target_os = "linux") && !has_native_kapi_libs();
    let mut list = Vec::new();
    match pm {
        Pm::Apt => {
            if !has_dispatch() {
                list.extend(["libdispatch-dev", "libblocksruntime-dev"]);
            }
            if !has_libclang() {
                list.push("libclang-dev");
            }
            if !has_uuid_header() {
                list.push("uuid-dev");
            }
            if !has_ncurses_header() {
                list.push("libncurses-dev");
            }
            if native {
                list.extend(["libbpf-dev", "libelf-dev", "zlib1g-dev", "libzstd-dev"]);
            }
            if worker_tool("pahole").is_none() {
                list.push("dwarves");
            }
        }
        Pm::Pacman => {
            if !has_dispatch() {
                list.push("libdispatch");
            }
            if !has_libclang() {
                list.push("clang");
            }
            if !has_uuid_header() {
                list.push("util-linux-libs");
            }
            if !has_ncurses_header() {
                list.push("ncurses");
            }
            if native {
                list.extend(["libbpf", "libelf", "zlib", "zstd"]);
            }
            if worker_tool("pahole").is_none() {
                list.push("dwarves");
            }
        }
        Pm::Termux => {
            if !has_libclang() {
                list.push("libclang");
            }
            if !has_uuid_header() {
                list.push("util-linux");
            }
            if !has_ncurses_header() {
                list.push("ncurses");
            }
            if native {
                list.extend(["libbpf", "libelf", "zlib", "zstd"]);
            }
        }
    }
    list.sort_unstable();
    list.dedup();
    list
}

/// Checks the C toolchain/libraries that have no simple executable check. They are reported as clear actions
/// instead of letting a later build fail halfway through.
fn report_extra_requirements(ctx: &Ctx, guest: bool) {
    if !cfg!(any(target_os = "linux", target_os = "android")) {
        return;
    }
    if worker_tool("clang").is_none() || worker_tool("llvm-strip").is_none() {
        eprintln!("Gunyah setup: Clang/LLVM tools are missing; edk2, crosvm and the native kernel need them");
    }
    // libclang.so for crosvm's bindgen step.
    if !has_libclang() {
        eprintln!("Gunyah setup: libclang.so is missing (crosvm needs it for bindgen); install clang's libclang (apt: libclang-dev; Arch: clang)");
    }
    // libdispatch and BlocksRuntime for cctools' ld64.
    if !has_dispatch() {
        eprintln!("Gunyah setup: libdispatch headers are missing (the native XNU toolchain needs them; apt: libdispatch-dev libblocksruntime-dev; Arch: libdispatch)");
    }
    if worker_tool("aarch64-linux-gnu-gcc").is_none() && cfg!(target_arch = "x86_64") {
        eprintln!("Gunyah setup: aarch64-linux-gnu-gcc is missing (edk2 and the source kapi_check build need it)");
    }
    if cfg!(target_arch = "aarch64") && cfg!(target_os = "linux") && !has_native_kapi_libs() {
        eprintln!("Gunyah setup: libbpf, libelf, zlib or libzstd headers are missing (kapi_check builds from source on an arm64 host; the pinned release fallback is used without them)");
    }
    if guest {
        if let Some(sh) = worker_tool("bash") {
            let script = ctx.root.join("scripts/setup/ios-toolchain.sh");
            if script.is_file() {
                if let Ok(output) =
                    Command::new(sh).arg(script).current_dir(&ctx.root).env("PATH", super::tool_path()).output()
                {
                    let text = format!(
                        "{}{}",
                        String::from_utf8_lossy(&output.stdout),
                        String::from_utf8_lossy(&output.stderr)
                    );
                    for line in text.lines().filter(|line| line.starts_with("ios toolchain:")) {
                        eprintln!("Gunyah setup: {line}");
                    }
                    if !output.status.success() {
                        eprintln!("Gunyah setup: the GPU add-on will be skipped until the iOS toolchain is complete (docs/building.md section 9)");
                    }
                }
            }
        }
    }
}

fn check_ndk() {
    let found = ["ANDROID_NDK_HOME", "ANDROID_NDK_ROOT", "NDK"]
        .iter()
        .any(|var| std::env::var_os(var).is_some_and(|path| Path::new(&path).is_dir()))
        || ["28.2.13676358", "27.2.12479018", "27.1.12297006"].iter().any(|version| {
            let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default();
            let dirs = [home.join("Android/Sdk/ndk").join(version), home.join("Library/Android/sdk/ndk").join(version)];
            dirs.iter().any(|dir| dir.is_dir())
        });
    if !found {
        eprintln!(
            "Gunyah setup: no Android NDK found (crosvm and the phone runtime need it). Download https://dl.google.com/android/repository/android-ndk-r28c-linux.zip, unzip it under ~/Android/Sdk/ndk/28.2.13676358 or anywhere and set ANDROID_NDK_HOME to that folder"
        );
    }
}

fn ensure_rust() {
    let Some(rustup) = worker_tool("rustup") else {
        if worker_tool("cargo").is_some() {
            eprintln!(
                "Gunyah setup: rustup is missing; crosvm builds with Rust 1.85.1 and its aarch64 targets. Install rustup (https://rustup.rs) for that step"
            );
        }
        return;
    };
    let path = super::tool_path();
    let run = |args: &[&str]| -> bool {
        Command::new(&rustup).args(args).env("PATH", &path).status().is_ok_and(|status| status.success())
    };
    let output = Command::new(&rustup).args(["toolchain", "list"]).env("PATH", &path).output();
    let has = output
        .as_ref()
        .is_ok_and(|output| String::from_utf8_lossy(&output.stdout).lines().any(|line| line.starts_with("1.85.1-")));
    if !has {
        eprintln!("Gunyah setup: installing the Rust 1.85.1 toolchain crosvm builds with");
        if !run(&[
            "toolchain",
            "install",
            "1.85.1",
            "--profile",
            "minimal",
            "--target",
            "aarch64-linux-android,aarch64-unknown-none-softfloat",
        ]) {
            eprintln!("Gunyah setup: could not install Rust 1.85.1; run `rustup toolchain install 1.85.1 --profile minimal --target aarch64-linux-android,aarch64-unknown-none-softfloat`");
        }
    }
    let targets = Command::new(&rustup)
        .args(["target", "list", "--toolchain", "1.85.1", "--installed"])
        .env("PATH", &path)
        .output();
    let installed = targets.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    for target in ["aarch64-linux-android", "aarch64-unknown-none-softfloat"] {
        if !installed.lines().any(|line| line.trim() == target) {
            let _ = run(&["target", "add", "--toolchain", "1.85.1", target]);
        }
    }
    let active = Command::new(&rustup).args(["target", "list", "--installed"]).env("PATH", &path).output();
    let active_text = active.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    for target in ["aarch64-linux-android", "aarch64-unknown-none"] {
        if !active_text.lines().any(|line| line.trim() == target) {
            let _ = run(&["target", "add", target]);
        }
    }
}

fn run_script(ctx: &Ctx, shell: &str, script: &Path, args: &[&str], log: &str, label: &str) -> Result<()> {
    let shell = worker_tool(shell)
        .ok_or_else(|| format!("{label}: {shell} is missing (install it; on Termux: pkg install bash)"))?;
    if !script.is_file() {
        return Err(format!("{label}: {} is missing", script.display()));
    }
    job::step(label);
    crate::build_ikernel::logged(
        Command::new(shell)
            .arg(script)
            .args(args)
            .current_dir(&ctx.root)
            .env("PATH", super::tool_path())
            .env("JOBS", ctx.jobs.to_string()),
        &ctx.log(log),
        label,
        |_| {},
    )
}

/// Fetches the pinned kernel sources and references, and reports the mobile/iOS toolchains. Shared by `setup` and
/// the first steps of `full`.
pub(crate) fn prepare(ctx: &Ctx, guest: bool, allow_install: bool) -> Result<()> {
    let missing = missing_needs(guest);
    let pm = detect_pm();
    if pm == Some(Pm::Termux) && !missing.is_empty() {
        eprintln!(
            "Gunyah setup: Termux does not package all Gunyah build tools (meson, gcc, acpica, rustup). For the complete build use an arm64 Linux userland: pkg install proot-distro; proot-distro install ubuntu, then run setup/full inside it with the checkout mounted; the lighter guest-kit prepare path works directly on the phone."
        );
    }
    let extras = pm.map(extra_packages).unwrap_or_default();
    let mut packages: Vec<&str> = pm.map(|pm| package_list(&missing, pm)).unwrap_or_default();
    packages.extend(extras);
    packages.sort_unstable();
    packages.dedup();
    if !missing.is_empty() || !packages.is_empty() {
        if let Some(pm) = pm {
            if allow_install {
                if !packages.is_empty() {
                    install(pm, &packages)?;
                }
                let still = missing_needs(guest);
                if !still.is_empty() {
                    let names: Vec<&str> = still.iter().map(|n| n.label).collect();
                    let command = install_command(pm, &package_list(&still, pm)).0;
                    let hint = if pm == Pm::Termux {
                        " On bare Termux install an arm64 Linux userland (pkg install proot-distro; proot-distro install ubuntu), run the checkout there and rerun setup/full inside it; Termux lacks meson, gcc, acpica and rustup."
                    } else {
                        ""
                    };
                    return Err(format!(
                        "missing Gunyah build tools after setup: {}; install them with {command} (or the equivalent) and rerun.{hint}",
                        names.join(", ")
                    ));
                }
                if !extra_packages(pm).is_empty() {
                    eprintln!(
                        "Gunyah setup: some optional libraries still look missing after install; see the notes below"
                    );
                }
            } else {
                let mut names: Vec<&str> = missing.iter().map(|n| n.label).collect();
                if !packages.is_empty() {
                    names.extend(packages.iter().map(|name| *name));
                }
                let (program, args) = install_command(pm, &packages);
                return Err(format!(
                    "missing Gunyah build tools or libraries: {}; install with `{program} {}`",
                    names.join(", "),
                    args.join(" ")
                ));
            }
        } else if !missing.is_empty() {
            return Err(format!(
                "missing Gunyah build tools: {}; install them with your package manager and rerun setup",
                missing.iter().map(|n| n.label).collect::<Vec<_>>().join(", ")
            ));
        }
    }
    check_ndk();
    report_extra_requirements(ctx, guest);
    ensure_rust();
    run_script(ctx, "bash", &ctx.root.join("kernel/fetch.sh"), &[], "setup-kernel-fetch", "kernel sources")?;
    run_script(
        ctx,
        "sh",
        &ctx.root.join("scripts/setup/get-references.sh"),
        &["XnuPrelink", "XnuPrelink-kb-fixtures", "virglrenderer"],
        "setup-references",
        "prelink references",
    )?;
    if guest {
        prepare_guest_refs(ctx)?;
    }
    Ok(())
}

/// Fetches the Metal/camera reference repositories the GPU boot add-on build reads.
pub(crate) fn prepare_guest_refs(ctx: &Ctx) -> Result<()> {
    const REFS: &[&str] = &[
        "NativeMetal",
        "NativeAdreno",
        "NativeMobileDisplay",
        "AdrenoPM4",
        "UniXNU-NativeMetal",
        "mesa-unixnu",
        "metal2vulkan",
        "mesa-droidvm",
    ];
    run_script(
        ctx,
        "sh",
        &ctx.root.join("scripts/setup/get-references.sh"),
        REFS,
        "setup-guest-references",
        "GPU add-on references",
    )
}

pub(crate) fn run(ctx: &Ctx) -> Result<()> {
    let options: &FullOptions = &ctx.full;
    if cfg!(target_os = "android") {
        if worker_tool("pkg").is_none() {
            eprintln!(
                "Gunyah setup: running on Android without Termux. Install Termux from F-Droid, or use an arm64 Linux userland (for example proot-distro Ubuntu), and run this setup inside it; the phone's own `build gunyah prepare` works without Termux for the guest kit."
            );
        }
    }
    prepare(ctx, !options.no_guest, true)?;
    println!("Gunyah setup: ready for `oneios-tool build gunyah full --build {}`", ctx.build);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn need(label: &str) -> &'static Need {
        NEEDS.iter().find(|n| n.label == label).unwrap()
    }

    #[test]
    fn package_lists_are_deduplicated_and_per_manager() {
        let needs = [need("make"), need("awk"), need("bash")];
        assert_eq!(package_list(&needs, Pm::Apt), ["bash", "gawk", "make"]);
        assert_eq!(package_list(&needs, Pm::Pacman), ["bash", "gawk", "make"]);
        assert_eq!(package_list(&needs, Pm::Termux), ["bash", "gawk", "make"]);
        assert_eq!(package(need("aarch64-linux-gnu-gcc"), Pm::Termux), None);
    }

    #[test]
    fn install_commands_never_use_docker_and_keep_arguments_separate() {
        let (program, args) = install_command(Pm::Apt, &["clang", "make"]);
        assert!(program == "apt-get" || program == "sudo");
        assert!(args.contains(&"install".to_owned()));
        assert!(args.contains(&"clang".to_owned()));
        assert!(args.contains(&"make".to_owned()));
        assert!(!args.iter().any(|arg| arg.contains(' ') && arg.contains(";")));
        let (program, args) = install_command(Pm::Termux, &["clang"]);
        assert!(program.ends_with("pkg") || program == "pkg");
        assert_eq!(args.iter().map(String::as_str).collect::<Vec<_>>(), ["install", "-y", "--", "clang"]);
    }

    #[test]
    fn only_explicit_yes_installs_packages() {
        for answer in ["", "n", "no", "y maybe", "yes; rm -rf /"] {
            assert!(!approved(answer), "{answer}");
        }
        assert!(approved("Y\n") && approved("yes\n"));
    }
}
