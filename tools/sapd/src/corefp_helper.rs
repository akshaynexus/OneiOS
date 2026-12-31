// SPDX-License-Identifier: BSD-2-Clause-Patent
//! In-process native AArch64 ELF loader for Android Apple Music's `libCoreFP.so` +
//! `libCoreLSKD.so` + `libstoreapi.so` (`UniXNU`'s `corefp-helper`, ported into `sapd`).
//!
//! Exposes the 24-byte framed `CFP1` IPC protocol over `sapd`'s loopback HTTP endpoint
//! `POST /corefp/rpc` so sandboxed iOS `Music.app` (`liboneios-musicbridge.dylib`) can
//! generate FairPlay Streaming SPCs, process CKCs, and decrypt fMP4 audio sample batches
//! at native ARM64 speed without Unicorn overhead or Seatbelt Unix-socket restrictions.

#[cfg(has_corefp_helper)]
use std::ffi::{CStr, CString};
#[cfg(has_corefp_helper)]
use std::os::raw::{c_char, c_int, c_void};
use std::path::{Path, PathBuf};

use anyhow::{bail, ensure};

pub const COREFP_IPC_MAGIC: u32 = 0x4346_5031; // "CFP1"
pub const COREFP_IPC_VERSION: u16 = 1;
pub const COREFP_IPC_HEADER_LEN: usize = 24;
pub const COREFP_IPC_MAX_PAYLOAD: usize = 4 * 1024 * 1024;

#[cfg(has_corefp_helper)]
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CoreFpIpcHeader {
    magic: u32,
    version: u16,
    opcode: u16,
    status: u32,
    session_id: u32,
    payload_len: u32,
    reserved: u32,
}

#[cfg(has_corefp_helper)]
unsafe extern "C" {
    fn corefp_ipc_server_create(adi_root: *const c_char) -> *mut c_void;
    fn corefp_ipc_server_destroy(srv: *mut c_void);
    fn corefp_ipc_server_load_lib(
        srv: *mut c_void,
        lib_path: *const c_char,
        err_buf: *mut c_char,
        err_buf_size: usize,
    ) -> u32;
    fn corefp_ipc_server_dispatch(
        srv: *mut c_void,
        req_hdr: *const CoreFpIpcHeader,
        req_payload: *const u8,
        out_resp_hdr: *mut CoreFpIpcHeader,
        out_resp_payload: *mut *mut u8,
    ) -> c_int;
    fn free(ptr: *mut c_void);
}

/// Candidate paths for Android Apple Music's `libCoreFP.so` (sibling `libCoreLSKD.so`
/// and `libstoreapi.so` are auto-loaded from the same directory).
pub fn candidate_lib_paths(home_override: Option<&Path>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(p) = std::env::var("ONEIOS_COREFP_LIB") {
        let p = p.trim();
        if !p.is_empty() {
            out.push(PathBuf::from(p));
        }
    }
    for dir in crate::engines::fp_engine_dirs(home_override) {
        out.push(dir.join("libCoreFP.so"));
    }
    out.push(PathBuf::from("/private/var/db/oneios-corefp/lib/libCoreFP.so"));
    out.push(PathBuf::from("/private/var/db/unixnu-corefp/lib/libCoreFP.so"));
    out
}

#[cfg(has_corefp_helper)]
fn default_adi_root() -> PathBuf {
    if let Ok(dir) = std::env::var("ONEIOS_COREFP_ADI_DIR") {
        let dir = dir.trim();
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
    }
    if cfg!(target_os = "ios") {
        PathBuf::from("/private/var/mobile/Library/Caches/oneios-corefp-adi")
    } else {
        std::env::temp_dir().join("oneios-corefp-adi")
    }
}

/// Stateful in-process Android CoreFP/CoreLSKD helper.
///
/// Must be accessed behind a `Mutex` (all `libCoreLSKD.so` / `libstoreapi.so` calls are
/// serialized through the server handle).
pub struct CoreFpHelper {
    #[cfg(has_corefp_helper)]
    raw: *mut c_void,
    loaded: bool,
    lib_path: Option<PathBuf>,
}

// SAFETY: Access is serialized by `Mutex<Option<CoreFpHelper>>` in `service.rs`.
unsafe impl Send for CoreFpHelper {}

impl CoreFpHelper {
    pub fn try_new(home_override: Option<&Path>) -> crate::Result<Self> {
        #[cfg(not(has_corefp_helper))]
        {
            let _ = home_override;
            bail!("native AArch64 corefp-helper is only available on Apple AArch64 targets");
        }

        #[cfg(has_corefp_helper)]
        {
            let adi_dir = default_adi_root();
            let _ = std::fs::create_dir_all(&adi_dir);
            let c_adi = CString::new(adi_dir.to_string_lossy().as_bytes())
                .map_err(|_| anyhow::anyhow!("invalid ADI root path"))?;
            // SAFETY: valid NUL-terminated path.
            let raw = unsafe { corefp_ipc_server_create(c_adi.as_ptr()) };
            if raw.is_null() {
                bail!("corefp_ipc_server_create returned null");
            }
            let mut helper = Self { raw, loaded: false, lib_path: None };
            for cand in candidate_lib_paths(home_override) {
                if !cand.is_file() {
                    continue;
                }
                match helper.load_lib(&cand) {
                    Ok(()) => {
                        eprintln!("sapd[corefp-helper]: loaded native Android CoreFP/LSKD from {}", cand.display());
                        break;
                    }
                    Err(e) => {
                        eprintln!("sapd[corefp-helper]: skipping {}: {e:#}", cand.display());
                    }
                }
            }
            Ok(helper)
        }
    }

    #[cfg(has_corefp_helper)]
    pub fn load_lib(&mut self, path: &Path) -> crate::Result<()> {
        let c_path =
            CString::new(path.to_string_lossy().as_bytes()).map_err(|_| anyhow::anyhow!("invalid libCoreFP path"))?;
        let mut err_buf = [0 as c_char; 256];
        // SAFETY: `self.raw` is valid and buffers are valid for the call.
        let status =
            unsafe { corefp_ipc_server_load_lib(self.raw, c_path.as_ptr(), err_buf.as_mut_ptr(), err_buf.len()) };
        if status != 0 {
            let detail = unsafe { CStr::from_ptr(err_buf.as_ptr()) }.to_string_lossy().into_owned();
            bail!(
                "load {} failed (status {status}): {}",
                path.display(),
                if detail.is_empty() { "unknown error" } else { &detail }
            );
        }
        self.loaded = true;
        self.lib_path = Some(path.to_path_buf());
        Ok(())
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub fn lib_path(&self) -> Option<&Path> {
        self.lib_path.as_deref()
    }

    /// Dispatch a raw framed `CFP1` request (`24B header + payload`) and return the framed
    /// `CFP1` response (`24B header + payload`).
    pub fn dispatch_raw_frame(&mut self, frame: &[u8]) -> crate::Result<Vec<u8>> {
        ensure!(frame.len() >= COREFP_IPC_HEADER_LEN, "CFP1 frame shorter than 24-byte header");
        let magic = u32::from_le_bytes(frame[0..4].try_into().unwrap());
        let version = u16::from_le_bytes(frame[4..6].try_into().unwrap());
        let opcode = u16::from_le_bytes(frame[6..8].try_into().unwrap());
        let status = u32::from_le_bytes(frame[8..12].try_into().unwrap());
        let session_id = u32::from_le_bytes(frame[12..16].try_into().unwrap());
        let payload_len = u32::from_le_bytes(frame[16..20].try_into().unwrap()) as usize;
        let reserved = u32::from_le_bytes(frame[20..24].try_into().unwrap());
        ensure!(magic == COREFP_IPC_MAGIC, "invalid CFP1 magic {magic:#x}");
        ensure!(version == COREFP_IPC_VERSION, "unsupported CFP1 version {version}");
        ensure!(payload_len <= COREFP_IPC_MAX_PAYLOAD, "CFP1 payload exceeds max");
        ensure!(
            frame.len() == COREFP_IPC_HEADER_LEN + payload_len,
            "CFP1 length mismatch: header={payload_len} actual={}",
            frame.len() - COREFP_IPC_HEADER_LEN
        );

        #[cfg(not(has_corefp_helper))]
        {
            let _ = (opcode, status, session_id, reserved);
            bail!("native AArch64 corefp-helper is unavailable on this host");
        }

        #[cfg(has_corefp_helper)]
        {
            let req_hdr = CoreFpIpcHeader {
                magic,
                version,
                opcode,
                status,
                session_id,
                payload_len: payload_len as u32,
                reserved,
            };
            let req_payload = &frame[COREFP_IPC_HEADER_LEN..];
            let mut resp_hdr = CoreFpIpcHeader::default();
            let mut resp_ptr: *mut u8 = std::ptr::null_mut();
            // SAFETY: `self.raw` is valid and pointers are valid for the call.
            let rc = unsafe {
                corefp_ipc_server_dispatch(
                    self.raw,
                    &req_hdr,
                    if req_payload.is_empty() { std::ptr::null() } else { req_payload.as_ptr() },
                    &mut resp_hdr,
                    &mut resp_ptr,
                )
            };
            if rc != 0 {
                if !resp_ptr.is_null() {
                    unsafe { free(resp_ptr.cast::<c_void>()) };
                }
                bail!("corefp_ipc_server_dispatch failed ({rc})");
            }
            let rlen = resp_hdr.payload_len as usize;
            let mut out = Vec::with_capacity(COREFP_IPC_HEADER_LEN + rlen);
            out.extend_from_slice(&resp_hdr.magic.to_le_bytes());
            out.extend_from_slice(&resp_hdr.version.to_le_bytes());
            out.extend_from_slice(&resp_hdr.opcode.to_le_bytes());
            out.extend_from_slice(&resp_hdr.status.to_le_bytes());
            out.extend_from_slice(&resp_hdr.session_id.to_le_bytes());
            out.extend_from_slice(&resp_hdr.payload_len.to_le_bytes());
            out.extend_from_slice(&resp_hdr.reserved.to_le_bytes());
            if rlen > 0 && !resp_ptr.is_null() {
                // SAFETY: `corefp_ipc_server_dispatch` allocated `rlen` bytes.
                let slice = unsafe { std::slice::from_raw_parts(resp_ptr, rlen) };
                out.extend_from_slice(slice);
            }
            if !resp_ptr.is_null() {
                // SAFETY: allocated by `malloc` inside `corefp_ipc.c`.
                unsafe { free(resp_ptr.cast::<c_void>()) };
            }
            Ok(out)
        }
    }
}

#[cfg(has_corefp_helper)]
impl Drop for CoreFpHelper {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            // SAFETY: created by `corefp_ipc_server_create`.
            unsafe { corefp_ipc_server_destroy(self.raw) };
            self.raw = std::ptr::null_mut();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(has_corefp_helper)]
    #[test]
    fn status_opcode_responds_with_valid_cfp1_json() {
        let mut h = CoreFpHelper::try_new(None).expect("create corefp helper");
        let mut req = Vec::with_capacity(COREFP_IPC_HEADER_LEN);
        req.extend_from_slice(&COREFP_IPC_MAGIC.to_le_bytes());
        req.extend_from_slice(&COREFP_IPC_VERSION.to_le_bytes());
        req.extend_from_slice(&2u16.to_le_bytes()); // COREFP_OP_STATUS
        req.extend_from_slice(&0u32.to_le_bytes());
        req.extend_from_slice(&0u32.to_le_bytes());
        req.extend_from_slice(&0u32.to_le_bytes());
        req.extend_from_slice(&0u32.to_le_bytes());
        let resp = h.dispatch_raw_frame(&req).expect("dispatch status");
        assert!(resp.len() >= COREFP_IPC_HEADER_LEN);
        assert_eq!(u32::from_le_bytes(resp[0..4].try_into().unwrap()), COREFP_IPC_MAGIC);
        let body = std::str::from_utf8(&resp[COREFP_IPC_HEADER_LEN..]).expect("utf8 json");
        assert!(body.contains("\"kd_fps\""), "unexpected status json: {body}");
        if std::env::var_os("ONEIOS_COREFP_LIB").is_some() {
            eprintln!("corefp-helper status: {body}");
            assert!(body.contains("\"kd_fps\":true"), "expected kd_fps:true, got {body}");
            assert!(body.contains("\"kd_fps_decrypt\":true"), "expected kd_fps_decrypt:true, got {body}");
        }
    }
}
