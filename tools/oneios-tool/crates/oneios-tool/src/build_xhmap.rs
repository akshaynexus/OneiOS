//! `oneios-tool build xhmap [--kheaders KO] [--kabi FILE] [OUT]`: the oneios_xhmap kernel module for the phone's own
//! kernel (runtime/xhmap/README.md). The phone's kernel headers come from its kheaders.ko (the tarball the module
//! carries), the vermagic and the symbol CRCs from runtime/xhmap/kabi/<build>.txt (the file whose vermagic is the
//! headers' kernel); the module object is linked the way Kbuild's modpost links one: __this_module, .modinfo and
//! __versions from a generated mod.c, the arm64 PLT sections from a linker script. Every symbol the module leaves
//! undefined must have a CRC in the kabi file and be one GKI leaves to unsigned modules (gki_module_unprotected.h),
//! else the build fails. Output: OUT/oneios_xhmap.ko (default OUT: out/xhmap; default KO: OUT/kheaders.ko).

use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use sha2::{Digest, Sha256};

const USAGE: &str = "usage: oneios-tool build xhmap [--kheaders KHEADERS.ko] [--kabi FILE] [OUT]";
const MODNAME: &str = "oneios_xhmap";
const XZ_MAGIC: &[u8] = b"\xfd7zXZ\x00";

/// The linker script: Kbuild's scripts/module.lds and arm64's asm/module.lds.h (the loader refuses a module
/// without .plt and .init.plt).
const MODULE_LDS: &str = "SECTIONS {
	/DISCARD/ : { *(.discard) *(.discard.*) *(.export_symbol) }
	__ksymtab 0 : ALIGN(8) { *(SORT(___ksymtab+*)) }
	__ksymtab_gpl 0 : ALIGN(8) { *(SORT(___ksymtab_gpl+*)) }
	__kcrctab 0 : ALIGN(4) { *(SORT(___kcrctab+*)) }
	__kcrctab_gpl 0 : ALIGN(4) { *(SORT(___kcrctab_gpl+*)) }
	.ctors 0 : ALIGN(8) { *(SORT(.ctors.*)) *(.ctors) }
	.init_array 0 : ALIGN(8) { *(SORT(.init_array.*)) *(.init_array) }
	.altinstructions 0 : ALIGN(8) { KEEP(*(.altinstructions)) }
	__bug_table 0 : ALIGN(8) { KEEP(*(__bug_table)) }
	__jump_table 0 : ALIGN(8) { KEEP(*(__jump_table)) }
	.plt 0 : { BYTE(0) }
	.init.plt 0 : { BYTE(0) }
	.text.ftrace_trampoline 0 : { BYTE(0) }
}
";

/// The kernel's ABI for one build: its vermagic and the CRC of each symbol the module may use.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Kabi {
    pub vermagic: String,
    pub crcs: Vec<(String, u32)>,
}

/// `vermagic TEXT` and `crc NAME 0xHEX` lines; `#` comments and blank lines skipped.
pub fn parse_kabi(text: &str) -> Result<Kabi, String> {
    let mut kabi = Kabi::default();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(v) = line.strip_prefix("vermagic ") {
            kabi.vermagic = v.trim().to_owned();
        } else if let Some(rest) = line.strip_prefix("crc ") {
            let mut words = rest.split_whitespace();
            let (Some(name), Some(value), None) = (words.next(), words.next(), words.next()) else {
                return Err(format!("line {}: crc NAME 0xHEX", n + 1));
            };
            let crc = u32::from_str_radix(value.trim_start_matches("0x"), 16)
                .map_err(|_| format!("line {}: '{value}' is not a hex CRC", n + 1))?;
            kabi.crcs.push((name.to_owned(), crc));
        } else {
            return Err(format!("line {}: unknown line '{line}'", n + 1));
        }
    }
    if kabi.vermagic.is_empty() {
        return Err("no vermagic line".into());
    }
    Ok(kabi)
}

/// The module's mod.c (what modpost writes): the vermagic and name, __this_module, and __versions for `undefined`.
/// Err: an undefined symbol with no CRC in the kabi.
pub fn mod_c(kabi: &Kabi, undefined: &[String]) -> Result<String, String> {
    let mut versions = String::new();
    let mut missing = Vec::new();
    for name in undefined.iter().filter(|n| n.as_str() != "__this_module") {
        match kabi.crcs.iter().find(|(n, _)| n == name) {
            Some((_, crc)) => versions.push_str(&format!("\t{{ {crc:#010x}, \"{name}\" }},\n")),
            None => missing.push(name.as_str()),
        }
    }
    if !missing.is_empty() {
        return Err(format!("no CRC in the kabi file for: {}", missing.join(" ")));
    }
    Ok(format!(
        "#include <linux/module.h>\n\
         MODULE_INFO(vermagic, \"{}\");\n\
         MODULE_INFO(name, \"{MODNAME}\");\n\
         MODULE_INFO(depends, \"\");\n\
         __visible struct module __this_module __section(\".gnu.linkonce.this_module\") = {{\n\
         \t.name = \"{MODNAME}\",\n\
         \t.init = init_module,\n\
         \t.exit = cleanup_module,\n\
         \t.arch = MODULE_ARCH_INIT,\n\
         }};\n\
         static const struct modversion_info ____versions[] __used __section(\"__versions\") = {{\n{versions}}};\n",
        kabi.vermagic
    ))
}

/// The names GKI lets an unsigned module use: the strings of gki_module_unprotected.h's array.
pub fn unprotected(header: &str) -> Vec<String> {
    header
        .lines()
        .filter_map(|l| l.trim().strip_prefix('"').and_then(|r| r.split_once('"')).map(|(n, _)| n.to_owned()))
        .collect()
}

/// Where the headers' xz stream starts in kheaders.ko.
pub fn xz_offset(ko: &[u8]) -> Option<usize> {
    ko.windows(XZ_MAGIC.len()).position(|w| w == XZ_MAGIC)
}

/// `vermagic=` in a module's .modinfo.
pub fn modinfo_vermagic(ko: &[u8]) -> Option<String> {
    let key = b"vermagic=";
    let at = ko.windows(key.len()).position(|w| w == key)? + key.len();
    let end = ko[at..].iter().position(|&b| b == 0)? + at;
    String::from_utf8(ko[at..end].to_vec()).ok()
}

struct Tools {
    clang: PathBuf,
    lld: PathBuf,
    nm: PathBuf,
}

fn setting(name: &str) -> Option<OsString> {
    env::var_os(name).filter(|v| !v.is_empty())
}

/// LLVM_BIN, else the newest NDK's LLVM (ANDROID_NDK_ROOT, or ~/Android/Sdk/ndk/*), else clang on PATH.
fn tools() -> Tools {
    let from = |bin: &Path| Tools { clang: bin.join("clang"), lld: bin.join("ld.lld"), nm: bin.join("llvm-nm") };
    if let Some(bin) = setting("LLVM_BIN") {
        return from(Path::new(&bin));
    }
    let mut ndks: Vec<PathBuf> = setting("ANDROID_NDK_ROOT").map(PathBuf::from).into_iter().collect();
    if ndks.is_empty() {
        let sdk = setting("HOME")
            .map(PathBuf::from)
            .map(|h| h.join(if cfg!(target_os = "macos") { "Library/Android/sdk/ndk" } else { "Android/Sdk/ndk" }));
        if let Some(Ok(dir)) = sdk.map(fs::read_dir) {
            let mut found: Vec<PathBuf> = dir.filter_map(Result::ok).map(|e| e.path()).collect();
            found.sort();
            ndks.extend(found.pop());
        }
    }
    for ndk in ndks {
        if let Ok(dir) = fs::read_dir(ndk.join("toolchains/llvm/prebuilt")) {
            for host in dir.filter_map(Result::ok) {
                let bin = host.path().join("bin");
                if bin.join("clang").is_file() && bin.join("ld.lld").is_file() {
                    return from(&bin);
                }
            }
        }
    }
    Tools { clang: "clang".into(), lld: "ld.lld".into(), nm: "llvm-nm".into() }
}

fn run(command: &mut Command) -> Result<Vec<u8>, String> {
    let out = command
        .stderr(Stdio::inherit())
        .output()
        .map_err(|e| format!("could not start {}: {e}", command.get_program().to_string_lossy()))?;
    if !out.status.success() {
        return Err(format!("{}: {}", command.get_program().to_string_lossy(), out.status));
    }
    Ok(out.stdout)
}

/// The headers in kheaders.ko, unpacked once into BUILD/headers-<sha256 prefix>.
fn headers(ko: &[u8], build: &Path) -> Result<PathBuf, String> {
    let sum = Sha256::digest(ko);
    let dir = build.join(format!("headers-{}", &format!("{sum:x}")[..16]));
    if dir.join(".done").is_file() {
        return Ok(dir);
    }
    let at = xz_offset(ko).ok_or("no xz stream in the kheaders module (is it kheaders.ko?)")?;
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let tar = build.join("kheaders.tar");
    let mut xz = Command::new("xz")
        .args(["-dc", "--single-stream"])
        .stdin(Stdio::piped())
        .stdout(fs::File::create(&tar).map_err(|e| format!("{}: {e}", tar.display()))?)
        .spawn()
        .map_err(|e| format!("could not start xz: {e}"))?;
    xz.stdin.take().ok_or("xz: no stdin")?.write_all(&ko[at..]).map_err(|e| format!("xz: {e}"))?;
    let status = xz.wait().map_err(|e| format!("xz: {e}"))?;
    if !status.success() {
        return Err(format!("xz: {status}"));
    }
    run(Command::new("tar").arg("-xf").arg(&tar).arg("-C").arg(&dir))?;
    let _ = fs::remove_file(&tar);
    fs::write(dir.join(".done"), b"").map_err(|e| e.to_string())?;
    Ok(dir)
}

/// Kbuild's flags for an arm64 module of this kernel (CONFIG_CFI_CLANG, the x18 of DYNAMIC_SCS, pac-ret); no stack
/// protector (STACKPROTECTOR_PER_TASK's guard needs task_struct's offset) and no UBSAN, which modules may leave out.
fn cflags(h: &Path) -> Vec<OsString> {
    let p = |s: &str| h.join(s).into_os_string();
    let mut f: Vec<OsString> = ["--target=aarch64-linux-gnu", "-nostdinc"].map(OsString::from).to_vec();
    for dir in [
        "arch/arm64/include",
        "arch/arm64/include/generated",
        "include",
        "arch/arm64/include/uapi",
        "arch/arm64/include/generated/uapi",
        "include/uapi",
        "include/generated/uapi",
    ] {
        f.push("-I".into());
        f.push(p(dir));
    }
    for inc in ["include/linux/compiler-version.h", "include/linux/kconfig.h", "include/linux/compiler_types.h"] {
        f.push("-include".into());
        f.push(p(inc));
    }
    f.extend(
        [
            "-D__KERNEL__",
            "-DMODULE",
            "-DKBUILD_MODNAME=\"oneios_xhmap\"",
            "-DKBUILD_BASENAME=\"xhmap\"",
            "-mlittle-endian",
            "-fno-strict-aliasing",
            "-fno-common",
            "-fshort-wchar",
            "-fno-PIE",
            "-std=gnu11",
            "-mgeneral-regs-only",
            "-fno-asynchronous-unwind-tables",
            "-fno-unwind-tables",
            "-mbranch-protection=pac-ret",
            "-ffixed-x18",
            "-fsanitize=kcfi",
            "-fno-delete-null-pointer-checks",
            "-fno-stack-protector",
            "-ftrivial-auto-var-init=zero",
            "-fno-strict-overflow",
            "-O2",
            "-Wall",
            "-Wno-unused-parameter",
            "-Wno-gnu-variable-sized-type-not-at-end",
            "-Wno-pointer-sign",
            "-Wno-unknown-warning-option",
        ]
        .map(OsString::from),
    );
    f
}

fn undefined(tools: &Tools, object: &Path) -> Result<Vec<String>, String> {
    let out = run(Command::new(&tools.nm).arg("-u").arg(object))?;
    Ok(String::from_utf8_lossy(&out).lines().filter_map(|l| l.split_whitespace().last().map(str::to_owned)).collect())
}

fn build(root: &Path, ko_path: &Path, kabi_path: Option<&Path>, out: &Path) -> Result<PathBuf, String> {
    let step = oneios_common::job::step;
    let ko = fs::read(ko_path)
        .map_err(|e| format!("{}: {e} (pull the phone's kheaders.ko: docs/building.md)", ko_path.display()))?;
    let vermagic = modinfo_vermagic(&ko).ok_or("the kheaders module has no vermagic")?;
    // The kabi file: the one named, else the one whose vermagic is the headers' kernel.
    let kabi_dir = root.join("runtime/xhmap/kabi");
    let kabi_file = match kabi_path {
        Some(p) => p.to_path_buf(),
        None => {
            let mut files: Vec<PathBuf> = fs::read_dir(&kabi_dir)
                .map_err(|e| format!("{}: {e}", kabi_dir.display()))?
                .filter_map(Result::ok)
                .map(|e| e.path())
                .collect();
            files.sort();
            files
                .into_iter()
                .find(|f| {
                    fs::read_to_string(f).ok().and_then(|t| parse_kabi(&t).ok()).is_some_and(|k| k.vermagic == vermagic)
                })
                .ok_or_else(|| format!("no kabi file in {} for the kernel '{vermagic}'", kabi_dir.display()))?
        }
    };
    let kabi = parse_kabi(&fs::read_to_string(&kabi_file).map_err(|e| format!("{}: {e}", kabi_file.display()))?)
        .map_err(|e| format!("{}: {e}", kabi_file.display()))?;
    if kabi.vermagic != vermagic {
        return Err(format!("{}: vermagic '{}' is not the headers' '{vermagic}'", kabi_file.display(), kabi.vermagic));
    }
    let work = out.join("build");
    fs::create_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;
    step("headers");
    let h = headers(&ko, &work)?;
    let release = fs::read_to_string(h.join("include/generated/utsrelease.h")).unwrap_or_default();
    if !vermagic.starts_with(release.split('"').nth(1).unwrap_or("?")) {
        return Err(format!("the headers' UTS_RELEASE ({}) is not the vermagic's kernel", release.trim()));
    }
    let tools = tools();
    step("compile");
    let object = work.join("xhmap.o");
    run(Command::new(&tools.clang)
        .args(cflags(&h))
        .arg("-c")
        .arg(root.join("runtime/xhmap/xhmap.c"))
        .arg("-o")
        .arg(&object))?;
    let mut needed = undefined(&tools, &object)?;
    needed.sort();
    needed.dedup();
    let allowed =
        unprotected(&fs::read_to_string(h.join("include/generated/gki_module_unprotected.h")).unwrap_or_default());
    let protected: Vec<&String> = needed.iter().filter(|n| *n != "__this_module" && !allowed.contains(n)).collect();
    if !allowed.is_empty() && !protected.is_empty() {
        return Err(format!("symbols GKI keeps from unsigned modules: {protected:?}"));
    }
    let mod_c_path = work.join("xhmap.mod.c");
    fs::write(&mod_c_path, mod_c(&kabi, &needed)?).map_err(|e| e.to_string())?;
    let mod_o = work.join("xhmap.mod.o");
    run(Command::new(&tools.clang).args(cflags(&h)).arg("-c").arg(&mod_c_path).arg("-o").arg(&mod_o))?;
    step("link");
    let lds = work.join("module.lds");
    fs::write(&lds, MODULE_LDS).map_err(|e| e.to_string())?;
    fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let result = out.join(format!("{MODNAME}.ko"));
    run(Command::new(&tools.lld)
        .args(["-r", "-maarch64elf", "--build-id=none", "-T"])
        .arg(&lds)
        .arg("-o")
        .arg(&result)
        .arg(&object)
        .arg(&mod_o))?;
    // What the loader will resolve: each undefined symbol of the linked module has its CRC in __versions.
    let left = undefined(&tools, &result)?;
    if let Some(name) = left.iter().find(|n| !needed.contains(n)) {
        return Err(format!("the linked module needs {name}, which the object did not"));
    }
    let bytes = fs::read(&result).map_err(|e| e.to_string())?;
    if modinfo_vermagic(&bytes).as_deref() != Some(vermagic.as_str()) {
        return Err("the linked module's vermagic is not the kernel's".into());
    }
    let sum = format!("{:x}", Sha256::digest(&bytes));
    fs::write(out.join(format!("{MODNAME}.ko.sha256")), format!("{sum}  {MODNAME}.ko\n")).map_err(|e| e.to_string())?;
    eprintln!(
        "build xhmap: {} ({} bytes, sha256 {}), kernel {vermagic}, {} symbols from {}",
        result.display(),
        bytes.len(),
        &sum[..16],
        needed.len(),
        kabi_file.display()
    );
    Ok(result)
}

pub fn run_cli(root: &Path, args: &[String]) -> i32 {
    let mut kheaders = None;
    let mut kabi = None;
    let mut out = None;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--kheaders" => kheaders = it.next().map(PathBuf::from),
            "--kabi" => kabi = it.next().map(PathBuf::from),
            "-h" | "--help" => {
                println!("{USAGE}");
                return 0;
            }
            a if a.starts_with('-') || out.is_some() => {
                eprintln!("{USAGE}");
                return 2;
            }
            a => out = Some(PathBuf::from(a)),
        }
    }
    let out = out.unwrap_or_else(|| root.join("out/xhmap"));
    let kheaders = kheaders.unwrap_or_else(|| out.join("kheaders.ko"));
    match build(root, &kheaders, kabi.as_deref(), &out) {
        Ok(_) => 0,
        Err(e) => {
            let _ = writeln!(io::stderr(), "build xhmap: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kabi_lines() {
        let k = parse_kabi("# c\nvermagic 6.6.1-x SMP preempt\n\ncrc fget 0x84927b20\ncrc vfree 999e8297\n").unwrap();
        assert_eq!(k.vermagic, "6.6.1-x SMP preempt");
        assert_eq!(k.crcs, [("fget".to_owned(), 0x84927b20), ("vfree".to_owned(), 0x999e8297)]);
        assert!(parse_kabi("crc fget 0x1\n").is_err());
        assert!(parse_kabi("vermagic x\ncrc fget\n").is_err());
        assert!(parse_kabi("vermagic x\ncrc fget zz\n").is_err());
        assert!(parse_kabi("vermagic x\nbogus\n").is_err());
    }

    #[test]
    fn mod_c_has_every_crc_or_fails() {
        let k = parse_kabi("vermagic 6.6 SMP\ncrc fget 0x84927b20\ncrc fput 0x14dfd179\n").unwrap();
        let c = mod_c(&k, &["__this_module".into(), "fget".into(), "fput".into()]).unwrap();
        assert!(c.contains("{ 0x84927b20, \"fget\" },") && c.contains("{ 0x14dfd179, \"fput\" },"));
        assert!(c.contains("MODULE_INFO(vermagic, \"6.6 SMP\");") && c.contains(".name = \"oneios_xhmap\""));
        assert!(!c.contains("__this_module\" }"));
        assert_eq!(mod_c(&k, &["fget".into(), "vmalloc".into()]).unwrap_err(), "no CRC in the kabi file for: vmalloc");
    }

    #[test]
    fn unprotected_names_and_modinfo() {
        let h = "static const char gki_unprotected_symbols[][59] = {\n\t\"I_BDEV\",\n\t\"fget\",\n};\n";
        assert_eq!(unprotected(h), ["I_BDEV", "fget"]);
        let ko = b"\x7fELF....license=GPL\0vermagic=6.6.127-x SMP preempt\0name=k\0";
        assert_eq!(modinfo_vermagic(ko).as_deref(), Some("6.6.127-x SMP preempt"));
        assert_eq!(xz_offset(b"abc\xfd7zXZ\x00rest"), Some(3));
        assert_eq!(xz_offset(b"abc"), None);
    }

    /// The committed kabi file parses and names what the module needs.
    #[test]
    fn s25_ultra_kabi() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../runtime/xhmap/kabi/S938BXXUCDZIF.txt");
        let k = parse_kabi(&fs::read_to_string(root).unwrap()).unwrap();
        assert!(k.vermagic.starts_with("6.6.127-android15-8-p33f4ffe-abogkiS938BXXUCDZIF-4k "));
        for name in ["vmf_insert_pfn_prot", "zap_vma_ptes", "shmem_read_mapping_page_gfp", "caches_clean_inval_pou"] {
            assert!(k.crcs.iter().any(|(n, _)| n == name), "{name}");
        }
    }
}
