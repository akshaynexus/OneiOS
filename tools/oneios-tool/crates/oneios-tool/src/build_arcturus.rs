// SPDX-License-Identifier: MIT
//! Host regression for the opt-in ticket handlers in the pinned guest source.
use super::{checked, Result};
use oneios_common::job;
use std::{env, fs, path::Path, process::Command, time::SystemTime};

fn fragment<'s>(source: &'s str, start: &str, end: &str) -> Result<&'s str> {
    let start_at = source.find(start).ok_or_else(|| format!("patched guest source is missing {start:?}"))?;
    let rest = &source[start_at..];
    let end_at = rest.find(end).ok_or_else(|| format!("patched guest source is missing {end:?}"))?;
    Ok(&rest[..end_at])
}

pub(super) fn test_surface_ticket(root: &Path, guest_source: &Path) -> Result<()> {
    let source = fs::read_to_string(guest_source)?;
    let layout = fragment(&source, "struct SurfaceUse {", "const OSMetaClass *gSurfaceClientMeta;")?;
    let end_uses = fragment(&source, "uint32_t endSurfaceUses(", "// A lock of `surface`")?;
    let ticket =
        fragment(&source, "enum : uint32_t {\n    SurfaceAwaitWriters", "constexpr uint64_t SurfaceWaitAnswer")?;
    let fixture = fs::read_to_string(root.join("userland/arcturus/tests/surface_ticket_host.inc"))?;
    let (before, after) =
        fixture.split_once("// ONEIOS_INSERT_GUEST_HANDLERS").ok_or("missing ticket fixture marker")?;

    let nonce = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH)?.as_nanos();
    let staging = env::temp_dir().join(format!("oneios-arcturus-{}-{nonce}", std::process::id()));
    fs::create_dir(&staging)?;
    let _cleanup = job::temp(staging.clone());
    let cpp = staging.join("ticket.cpp");
    let exe = staging.join("ticket");
    fs::write(&cpp, format!("{before}\n{layout}\n{end_uses}\n{ticket}\n{after}"))?;
    let compiler = env::var_os("CXX").unwrap_or_else(|| "c++".into());
    checked(
        Command::new(compiler)
            .args(["-std=c++17", "-Wall", "-Wextra", "-Werror", "-fsanitize=undefined"])
            .arg(&cpp)
            .arg("-o")
            .arg(&exe),
        "Arcturus ticket fixture compile",
    )?;
    checked(&mut Command::new(exe), "Arcturus ticket fixture")?;
    println!("Arcturus ticket host regression passed");
    Ok(())
}
