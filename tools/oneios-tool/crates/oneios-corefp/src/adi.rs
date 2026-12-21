//! `corefp adi`: Phase A read-only discovery and ARM64 ELF / Bionic compatibility audit
//! for Apple's Android ADI libraries (`libCoreADI.so` and `libstoreservicescore.so`)
//! unpacked from a user's own Apple Music for Android APK.
//!
//! Read-only static audit: never executes Apple code, never redistributes Apple binaries,
//! never spoofs device identity, and never claims Apple ID sign-in works from ELF checks alone.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::deps;
use crate::elf::{self, ElfDyn};
use crate::unpack;

pub const CORE_ADI_NAME: &str = "libCoreADI.so";
pub const STORE_SERVICES_CORE_NAME: &str = "libstoreservicescore.so";
pub const CORE_ADI_REL: &str = "lib/arm64-v8a/libCoreADI.so";
pub const STORE_SERVICES_CORE_REL: &str = "lib/arm64-v8a/libstoreservicescore.so";

/// Standard Android NDK / Bionic system shared objects available to native ARM64 host
/// processes on Android 17 (API 37, SM8850) via `/system/bin/linker64`.
pub const ANDROID_SYSTEM_LIBS: &[&str] = &[
    "libc.so",
    "libm.so",
    "libdl.so",
    "liblog.so",
    "libz.so",
    "libandroid.so",
    "libOpenSLES.so",
    "libGLESv2.so",
    "libEGL.so",
    "libstdc++.so",
];

/// Known ADI / StoreServices initialization and entry-point symbol prefixes/names.
const ADI_ENTRY_EXPORTS: &[&str] = &[
    "JNI_OnLoad",
    "ADIProvisioningStart",
    "ADIProvisioningEnd",
    "ADIProvisioningDestroy",
    "ADIProvisioningErase",
    "ADIOTPRequest",
    "ADISynchronize",
    "ADIGetIDMSRouting",
    "ADISetAndroidID",
    "ADISetProvisioningPath",
];

#[derive(Debug, Clone)]
pub struct LibAudit {
    pub name: String,
    pub path: PathBuf,
    pub present: bool,
    pub sha256: Option<String>,
    pub elf_error: Option<String>,
    pub soname: Option<String>,
    pub needed: Vec<String>,
    pub missing_needed: Vec<String>,
    pub import_count: usize,
    pub export_count: usize,
    pub missing_stub_bindings: Vec<String>,
    pub has_jni_onload: bool,
    pub has_java_exports: bool,
    pub matched_adi_exports: Vec<String>,
    pub rela_count: u64,
    pub relative_relocs: u64,
    pub glob_dat_relocs: u64,
    pub abs64_relocs: u64,
    pub jump_slot_relocs: u64,
}

#[derive(Debug, Clone)]
pub struct AdiAudit {
    pub lib_dir: PathBuf,
    pub core_adi: LibAudit,
    pub store_services_core: LibAudit,
    pub core_fp_present: bool,
    pub sibling_so_count: usize,
    pub can_load_in_android_host: bool,
    pub requires_jni_env: bool,
    pub requires_native_bionic_linker: bool,
    pub provisioning_verified: bool,
}

/// Resolves the `arm64-v8a` library directory whether the caller passed the unpacked root
/// (`DIR/lib/arm64-v8a`) or the `.so` directory directly.
pub fn resolve_lib_dir(dir: &Path) -> PathBuf {
    let nested = dir.join("lib").join("arm64-v8a");
    if nested.is_dir() {
        nested
    } else {
        dir.to_path_buf()
    }
}

fn collect_siblings(lib_dir: &Path) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    if let Ok(rd) = std::fs::read_dir(lib_dir) {
        for entry in rd.flatten() {
            if let Some(name) = entry.file_name().to_str() {
                if name.ends_with(".so") && entry.path().is_file() {
                    set.insert(name.to_string());
                }
            }
        }
    }
    set
}

fn is_system_lib(name: &str) -> bool {
    ANDROID_SYSTEM_LIBS.contains(&name)
}

fn audit_one(lib_dir: &Path, name: &str, siblings: &BTreeSet<String>) -> LibAudit {
    let path = lib_dir.join(name);
    let mut out = LibAudit {
        name: name.to_string(),
        path: path.clone(),
        present: path.is_file(),
        sha256: None,
        elf_error: None,
        soname: None,
        needed: Vec::new(),
        missing_needed: Vec::new(),
        import_count: 0,
        export_count: 0,
        missing_stub_bindings: Vec::new(),
        has_jni_onload: false,
        has_java_exports: false,
        matched_adi_exports: Vec::new(),
        rela_count: 0,
        relative_relocs: 0,
        glob_dat_relocs: 0,
        abs64_relocs: 0,
        jump_slot_relocs: 0,
    };
    if !out.present {
        return out;
    }
    if let Ok(bytes) = std::fs::read(&path) {
        out.sha256 = Some(oneios_common::sha256_hex(&bytes));
    }
    match elf::read(&path) {
        Ok(d) => fill_elf(&mut out, &d, siblings),
        Err(e) => out.elf_error = Some(format!("{e:#}")),
    }
    out
}

fn fill_elf(out: &mut LibAudit, d: &ElfDyn, siblings: &BTreeSet<String>) {
    out.soname = d.soname.clone();
    out.needed = d.needed.clone();
    for dep in &d.needed {
        if !is_system_lib(dep) && !siblings.contains(dep) {
            out.missing_needed.push(dep.clone());
        }
    }
    out.import_count = d.imports.len();
    out.export_count = d.exports.len();
    for sym in &d.imports {
        if deps::bindable(&sym.name).is_none() {
            out.missing_stub_bindings.push(sym.name.clone());
        }
    }
    for sym in &d.exports {
        if sym.name == "JNI_OnLoad" {
            out.has_jni_onload = true;
        }
        if sym.name.starts_with("Java_") {
            out.has_java_exports = true;
        }
        if ADI_ENTRY_EXPORTS.contains(&sym.name.as_str()) {
            out.matched_adi_exports.push(sym.name.clone());
        }
    }
    out.rela_count = d.relocs.rela;
    out.relative_relocs = d.relocs.relative;
    out.glob_dat_relocs = d.relocs.glob_dat;
    out.abs64_relocs = d.relocs.abs64;
    out.jump_slot_relocs = d.relocs.jump_slot;
}

/// Runs a read-only ARM64 ELF and Bionic dependency audit for `libCoreADI.so` and
/// `libstoreservicescore.so` in `dir`.
pub fn audit_dir(dir: &Path) -> Result<AdiAudit> {
    let lib_dir = resolve_lib_dir(dir);
    if !lib_dir.is_dir() {
        anyhow::bail!("{}: library directory does not exist", lib_dir.display());
    }
    let siblings = collect_siblings(&lib_dir);
    let core_adi = audit_one(&lib_dir, CORE_ADI_NAME, &siblings);
    let store_services_core = audit_one(&lib_dir, STORE_SERVICES_CORE_NAME, &siblings);
    let core_fp_name = unpack::CORE_FP.rsplit('/').next().unwrap_or("libCoreFP.so");
    let core_fp_present = siblings.contains(core_fp_name);

    let both_valid = core_adi.present
        && core_adi.elf_error.is_none()
        && core_adi.missing_needed.is_empty()
        && store_services_core.present
        && store_services_core.elf_error.is_none()
        && store_services_core.missing_needed.is_empty();

    let requires_jni_env = core_adi.has_jni_onload
        || core_adi.has_java_exports
        || store_services_core.has_jni_onload
        || store_services_core.has_java_exports;

    let requires_native_bionic_linker =
        !core_adi.missing_stub_bindings.is_empty() || !store_services_core.missing_stub_bindings.is_empty();

    Ok(AdiAudit {
        lib_dir,
        core_adi,
        store_services_core,
        core_fp_present,
        sibling_so_count: siblings.len(),
        can_load_in_android_host: both_valid,
        requires_jni_env,
        requires_native_bionic_linker,
        // Static ELF compatibility never proves live Apple server provisioning.
        provisioning_verified: false,
    })
}

fn lib_to_json(lib: &LibAudit) -> oneios_common::json::Value {
    use oneios_common::json::Value;
    let mut d = Value::dict();
    d.set("name", Value::str(&lib.name));
    d.set("present", Value::Bool(lib.present));
    if let Some(sha) = &lib.sha256 {
        d.set("sha256", Value::str(sha));
    }
    if let Some(err) = &lib.elf_error {
        d.set("elf_error", Value::str(err));
    }
    if let Some(so) = &lib.soname {
        d.set("soname", Value::str(so));
    }
    let list_of = |items: &[String]| {
        let mut l = Value::list();
        for it in items {
            l.push(Value::str(it));
        }
        l
    };
    d.set("needed", list_of(&lib.needed));
    d.set("missing_needed", list_of(&lib.missing_needed));
    d.set("import_count", Value::Int(lib.import_count as i128));
    d.set("export_count", Value::Int(lib.export_count as i128));
    d.set("missing_stub_bindings", list_of(&lib.missing_stub_bindings));
    d.set("has_jni_onload", Value::Bool(lib.has_jni_onload));
    d.set("has_java_exports", Value::Bool(lib.has_java_exports));
    d.set("matched_adi_exports", list_of(&lib.matched_adi_exports));
    d.set("rela_count", Value::Int(lib.rela_count as i128));
    d.set("jump_slot_relocs", Value::Int(lib.jump_slot_relocs as i128));
    d
}

pub fn to_json(audit: &AdiAudit) -> oneios_common::json::Value {
    use oneios_common::json::Value;
    let mut root = Value::dict();
    root.set("schema", Value::str("oneios-corefp-adi/1"));
    root.set("lib_dir", Value::str(audit.lib_dir.to_string_lossy()));
    root.set("sibling_so_count", Value::Int(audit.sibling_so_count as i128));
    root.set("core_fp_present", Value::Bool(audit.core_fp_present));
    root.set("can_load_in_android_host", Value::Bool(audit.can_load_in_android_host));
    root.set("requires_jni_env", Value::Bool(audit.requires_jni_env));
    root.set("requires_native_bionic_linker", Value::Bool(audit.requires_native_bionic_linker));
    root.set("provisioning_verified", Value::Bool(audit.provisioning_verified));
    root.set("libCoreADI", lib_to_json(&audit.core_adi));
    root.set("libstoreservicescore", lib_to_json(&audit.store_services_core));
    root
}

fn print_lib(lib: &LibAudit) {
    if !lib.present {
        println!("corefp adi: {}: MISSING ({})", lib.name, lib.path.display());
        return;
    }
    if let Some(err) = &lib.elf_error {
        println!("corefp adi: {}: INVALID ELF ({})", lib.name, err);
        return;
    }
    println!(
        "corefp adi: {}: OK aarch64 ELF64 (NEEDED: [{}], {} imports, {} exports, {} rela, {} plt)",
        lib.name,
        lib.needed.join(", "),
        lib.import_count,
        lib.export_count,
        lib.rela_count,
        lib.jump_slot_relocs
    );
    if !lib.missing_needed.is_empty() {
        println!("corefp adi:   MISSING NEEDED: {}", lib.missing_needed.join(", "));
    }
    if !lib.missing_stub_bindings.is_empty() {
        println!(
            "corefp adi:   imports outside minimal stub/loader.c ({}): {}",
            lib.missing_stub_bindings.len(),
            lib.missing_stub_bindings.join(", ")
        );
    }
    if lib.has_jni_onload || lib.has_java_exports {
        println!(
            "corefp adi:   JNI init surface: JNI_OnLoad={}, Java_*={}",
            lib.has_jni_onload, lib.has_java_exports
        );
    }
}

pub fn main(dir: &Path, json: bool) -> i32 {
    let audit = match audit_dir(dir).with_context(|| format!("audit {}", dir.display())) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("oneios-tool corefp adi: {e:#}");
            return 1;
        }
    };
    if json {
        println!("{}", oneios_common::json::dumps(&to_json(&audit), Some(2), false));
    } else {
        println!(
            "corefp adi: dir={} ({} .so files, libCoreFP.so={})",
            audit.lib_dir.display(),
            audit.sibling_so_count,
            audit.core_fp_present
        );
        print_lib(&audit.core_adi);
        print_lib(&audit.store_services_core);
        println!(
            "corefp adi: android_host_loadable={} requires_jni_env={} requires_native_bionic_linker={} provisioning_verified={}",
            audit.can_load_in_android_host,
            audit.requires_jni_env,
            audit.requires_native_bionic_linker,
            audit.provisioning_verified
        );
    }
    if audit.can_load_in_android_host { 0 } else { 1 }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a minimal, valid little-endian ELF64 shared object (for isolated host tests —
    /// zero Apple binaries) with configurable `e_machine`, `DT_NEEDED`, imports, exports, and relocs.
    fn make_synthetic_elf64(
        machine: u16,
        soname: &str,
        needed: &[&str],
        imports: &[&str],
        exports: &[&str],
        relative_relocs: usize,
        jump_slot_relocs: usize,
    ) -> Vec<u8> {
        let mut strtab = vec![0u8];
        let mut add_str = |s: &str| -> u32 {
            let off = strtab.len() as u32;
            strtab.extend_from_slice(s.as_bytes());
            strtab.push(0);
            off
        };
        let soname_off = add_str(soname);
        let needed_offs: Vec<u32> = needed.iter().map(|s| add_str(s)).collect();
        let import_offs: Vec<u32> = imports.iter().map(|s| add_str(s)).collect();
        let export_offs: Vec<u32> = exports.iter().map(|s| add_str(s)).collect();

        // Build Elf64_Sym table: index 0 is null sym, then imports (SHN_UNDEF), then exports (SHN=1).
        let mut symtab = vec![0u8; 24];
        let mut push_sym = |name_off: u32, shndx: u16| {
            let mut e = [0u8; 24];
            e[0..4].copy_from_slice(&name_off.to_le_bytes());
            e[4] = (1 << 4) | elf::STT_FUNC; // STB_GLOBAL | STT_FUNC
            e[6..8].copy_from_slice(&shndx.to_le_bytes());
            symtab.extend_from_slice(&e);
        };
        for &off in &import_offs {
            push_sym(off, elf::SHN_UNDEF);
        }
        for &off in &export_offs {
            push_sym(off, 1);
        }

        // Build .rela.dyn and .rela.plt (24 bytes each).
        let mut rela_dyn = Vec::new();
        for i in 0..relative_relocs {
            let mut r = [0u8; 24];
            r[0..8].copy_from_slice(&(0x2000u64 + (i as u64) * 8).to_le_bytes());
            r[8..16].copy_from_slice(&u64::from(elf::R_AARCH64_RELATIVE).to_le_bytes());
            rela_dyn.extend_from_slice(&r);
        }
        let mut rela_plt = Vec::new();
        for i in 0..jump_slot_relocs {
            let mut r = [0u8; 24];
            r[0..8].copy_from_slice(&(0x3000u64 + (i as u64) * 8).to_le_bytes());
            let r_info = ((1u64) << 32) | u64::from(elf::R_AARCH64_JUMP_SLOT);
            r[8..16].copy_from_slice(&r_info.to_le_bytes());
            rela_plt.extend_from_slice(&r);
        }

        // Layout:
        // 0x0000: ELF64 header (64)
        // 0x0040: 2 program headers (PT_LOAD + PT_DYNAMIC) = 112 bytes -> ends 0x00b0
        // 0x0100: strtab
        // aligned +8: symtab
        // aligned +8: rela_dyn
        // aligned +8: rela_plt
        // aligned +8: dynamic table
        let mut buf = vec![0u8; 0x100];
        let align8 = |v: &mut Vec<u8>| {
            while v.len() & 7 != 0 {
                v.push(0);
            }
        };
        let strtab_off = buf.len() as u64;
        buf.extend_from_slice(&strtab);
        align8(&mut buf);
        let symtab_off = buf.len() as u64;
        buf.extend_from_slice(&symtab);
        align8(&mut buf);
        let rela_off = buf.len() as u64;
        buf.extend_from_slice(&rela_dyn);
        align8(&mut buf);
        let jmprel_off = buf.len() as u64;
        buf.extend_from_slice(&rela_plt);
        align8(&mut buf);
        let dyn_off = buf.len() as u64;

        let mut dyn_entries: Vec<(u64, u64)> = Vec::new();
        for &no in &needed_offs {
            dyn_entries.push((elf::DT_NEEDED, u64::from(no)));
        }
        dyn_entries.push((elf::DT_SONAME, u64::from(soname_off)));
        dyn_entries.push((elf::DT_STRTAB, strtab_off));
        dyn_entries.push((elf::DT_STRSZ, strtab.len() as u64));
        dyn_entries.push((elf::DT_SYMTAB, symtab_off));
        // Put DT_VERSYM right after symtab so elf::read computes nsyms = (versym - symtab) / 24
        // accurately even without a DT_HASH section.
        dyn_entries.push((elf::DT_VERSYM, symtab_off + symtab.len() as u64));
        if !rela_dyn.is_empty() {
            dyn_entries.push((elf::DT_RELA, rela_off));
            dyn_entries.push((elf::DT_RELASZ, rela_dyn.len() as u64));
            dyn_entries.push((elf::DT_RELAENT, 24));
        }
        if !rela_plt.is_empty() {
            dyn_entries.push((elf::DT_JMPREL, jmprel_off));
            dyn_entries.push((elf::DT_PLTRELSZ, rela_plt.len() as u64));
        }
        dyn_entries.push((0, 0));
        for (tag, val) in &dyn_entries {
            buf.extend_from_slice(&tag.to_le_bytes());
            buf.extend_from_slice(&val.to_le_bytes());
        }
        let dyn_sz = (dyn_entries.len() * 16) as u64;
        let total_sz = buf.len() as u64;

        // ELF64 header
        buf[0..4].copy_from_slice(b"\x7fELF");
        buf[4] = 2; // ELFCLASS64
        buf[5] = 1; // ELFDATA2LSB
        buf[6] = 1; // EV_CURRENT
        buf[16..18].copy_from_slice(&elf::ET_DYN.to_le_bytes());
        buf[18..20].copy_from_slice(&machine.to_le_bytes());
        buf[20..24].copy_from_slice(&1u32.to_le_bytes());
        buf[32..40].copy_from_slice(&64u64.to_le_bytes()); // e_phoff
        buf[52..54].copy_from_slice(&64u16.to_le_bytes()); // e_ehsize
        buf[54..56].copy_from_slice(&56u16.to_le_bytes()); // e_phentsize
        buf[56..58].copy_from_slice(&2u16.to_le_bytes()); // e_phnum

        // PHDR 0: PT_LOAD covering the whole file 1:1 (vaddr == offset)
        let write_phdr = |b: &mut [u8], idx: usize, ptype: u32, off: u64, vaddr: u64, sz: u64| {
            let o = 64 + idx * 56;
            b[o..o + 4].copy_from_slice(&ptype.to_le_bytes());
            b[o + 4..o + 8].copy_from_slice(&5u32.to_le_bytes()); // PF_R | PF_X
            b[o + 8..o + 16].copy_from_slice(&off.to_le_bytes());
            b[o + 16..o + 24].copy_from_slice(&vaddr.to_le_bytes());
            b[o + 24..o + 32].copy_from_slice(&vaddr.to_le_bytes());
            b[o + 32..o + 40].copy_from_slice(&sz.to_le_bytes());
            b[o + 40..o + 48].copy_from_slice(&sz.to_le_bytes());
            b[o + 48..o + 56].copy_from_slice(&0x1000u64.to_le_bytes());
        };
        write_phdr(&mut buf, 0, elf::PT_LOAD, 0, 0, total_sz);
        write_phdr(&mut buf, 1, elf::PT_DYNAMIC, dyn_off, dyn_off, dyn_sz);
        buf
    }

    #[test]
    fn valid_arm64_adi_pair_passes_static_audit_and_reports_jni_and_linker_needs() {
        let dir = std::env::temp_dir().join(format!("oneios-adi-ok-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let arm64 = dir.join("lib/arm64-v8a");
        std::fs::create_dir_all(&arm64).unwrap();

        let core_adi = make_synthetic_elf64(
            elf::EM_AARCH64,
            "libCoreADI.so",
            &["libc.so", "libm.so", "libdl.so"],
            &["malloc", "free", "open", "__android_log_print"],
            &["ADIProvisioningStart", "ADIProvisioningEnd", "ADIOTPRequest"],
            4,
            2,
        );
        let store_core = make_synthetic_elf64(
            elf::EM_AARCH64,
            "libstoreservicescore.so",
            &["libc.so", "liblog.so", "libCoreADI.so"],
            &["malloc", "ADIProvisioningStart"],
            &["JNI_OnLoad", "Java_com_apple_android_storeservices_ADI_provision"],
            3,
            1,
        );
        std::fs::write(arm64.join(CORE_ADI_NAME), &core_adi).unwrap();
        std::fs::write(arm64.join(STORE_SERVICES_CORE_NAME), &store_core).unwrap();

        let audit = audit_dir(&dir).unwrap();
        assert!(audit.can_load_in_android_host);
        assert!(audit.requires_jni_env);
        assert!(audit.requires_native_bionic_linker);
        assert!(!audit.provisioning_verified);
        assert!(audit.core_adi.missing_needed.is_empty());
        assert!(audit.store_services_core.missing_needed.is_empty());
        assert_eq!(audit.core_adi.missing_stub_bindings, vec!["__android_log_print"]);
        assert_eq!(
            audit.core_adi.matched_adi_exports,
            vec!["ADIProvisioningStart", "ADIProvisioningEnd", "ADIOTPRequest"]
        );
        assert!(audit.store_services_core.has_jni_onload);
        assert!(audit.store_services_core.has_java_exports);

        let j = oneios_common::json::dumps(&to_json(&audit), Some(2), false);
        let parsed = oneios_common::json::parse(&j).unwrap();
        assert_eq!(parsed.get("schema").and_then(|v| v.as_str()), Some("oneios-corefp-adi/1"));
        assert_eq!(parsed.get("can_load_in_android_host").and_then(|v| v.as_bool()), Some(true));
        assert_eq!(parsed.get("provisioning_verified").and_then(|v| v.as_bool()), Some(false));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_dependency_or_wrong_arch_refuses_android_host_loadability() {
        let dir = std::env::temp_dir().join(format!("oneios-adi-fail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let arm64 = dir.join("lib/arm64-v8a");
        std::fs::create_dir_all(&arm64).unwrap();

        // Missing sibling library DT_NEEDED fails cleanly.
        let core_adi = make_synthetic_elf64(
            elf::EM_AARCH64,
            "libCoreADI.so",
            &["libc.so", "libmissing_vendor.so"],
            &["malloc"],
            &["ADIOTPRequest"],
            1,
            0,
        );
        // Wrong architecture (EM_X86_64 = 62) is rejected by elf::read.
        let bad_arch = make_synthetic_elf64(
            62,
            "libstoreservicescore.so",
            &["libc.so"],
            &["malloc"],
            &["JNI_OnLoad"],
            0,
            0,
        );
        std::fs::write(arm64.join(CORE_ADI_NAME), &core_adi).unwrap();
        std::fs::write(arm64.join(STORE_SERVICES_CORE_NAME), &bad_arch).unwrap();

        let audit = audit_dir(&dir).unwrap();
        assert!(!audit.can_load_in_android_host);
        assert_eq!(audit.core_adi.missing_needed, vec!["libmissing_vendor.so"]);
        assert!(audit.store_services_core.elf_error.as_deref().unwrap_or("").contains("not an aarch64 object"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_adi_library_reports_present_false() {
        let dir = std::env::temp_dir().join(format!("oneios-adi-missing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let arm64 = dir.join("lib/arm64-v8a");
        std::fs::create_dir_all(&arm64).unwrap();

        let audit = audit_dir(&dir).unwrap();
        assert!(!audit.core_adi.present);
        assert!(!audit.store_services_core.present);
        assert!(!audit.can_load_in_android_host);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
