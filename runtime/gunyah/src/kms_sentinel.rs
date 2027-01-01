// SPDX-License-Identifier: Apache-2.0
//! `oneios-gunyah kms-sentinel`: the display guard of the Galaxy S25 Gunyah session. A Rust port of the
//! `--kms-sentinel` mode of `oneos-ios-drm.c` from Cris's OneOS `ios/display` (crisazas/OneOS branch ios). Its VNC
//! viewer mode is not ported: the KMS session (`crosvm --kms-display`) scans out directly.
//!
//! 1. Holds an exclusive `flock` on the lock file, so only one KMS session owns `/dev/dri/card0`.
//! 2. One UI's composer turns the panel's CRTC off when it stops. The sentinel lights the CRTC again with a black dumb
//!    buffer (`SETCRTC`), corrects a Samsung LTPO panel that stays at a low refresh rate, and drops DRM master but keeps
//!    the descriptor, so crosvm's `DisplayKms` gets an active CRTC.
//! 3. Ends when Vol+ and Vol- are held together for 1.5 s (it runs `--stop-cmd` first), when the VM's process in
//!    `--pid-file` exits, or on SIGTERM/SIGINT. The session's way back then returns to One UI.

use onebridges::hw::keys::discover_key_devices;
use std::ffi::CString;
use std::fs;
use std::io;
use std::mem;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn on_signal(_sig: libc::c_int) {
    STOP.store(true, Ordering::SeqCst);
}

const CHORD_HOLD: Duration = Duration::from_millis(1500);
const PID_CHECK: Duration = Duration::from_millis(500);
const EV_KEY: u16 = 1;
const KEY_VOLUMEDOWN: u16 = 114;
const KEY_VOLUMEUP: u16 = 115;

// The DRM uapi (include/uapi/drm/drm.h, drm_mode.h): the same layout on aarch64 and x86_64.
const DRM_MODE_CONNECTOR_DISPLAYPORT: u32 = 10;
const DRM_MODE_CONNECTOR_HDMIA: u32 = 11;
const DRM_MODE_CONNECTOR_HDMIB: u32 = 12;
const DRM_MODE_CONNECTOR_EDP: u32 = 14;
const DRM_MODE_CONNECTOR_VIRTUAL: u32 = 15;
const DRM_MODE_CONNECTOR_DSI: u32 = 16;
const DRM_MODE_CONNECTOR_WRITEBACK: u32 = 18;
const DRM_MODE_TYPE_PREFERRED: u32 = 1 << 3;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ModeInfo {
    clock: u32,
    hdisplay: u16,
    hsync_start: u16,
    hsync_end: u16,
    htotal: u16,
    hskew: u16,
    vdisplay: u16,
    vsync_start: u16,
    vsync_end: u16,
    vtotal: u16,
    vscan: u16,
    vrefresh: u32,
    flags: u32,
    type_: u32,
    name: [u8; 32],
}

impl ModeInfo {
    fn name(&self) -> String {
        let end = self.name.iter().position(|&b| b == 0).unwrap_or(self.name.len());
        String::from_utf8_lossy(&self.name[..end]).into_owned()
    }
}

#[repr(C)]
#[derive(Default)]
struct CardRes {
    fb_id_ptr: u64,
    crtc_id_ptr: u64,
    connector_id_ptr: u64,
    encoder_id_ptr: u64,
    count_fbs: u32,
    count_crtcs: u32,
    count_connectors: u32,
    count_encoders: u32,
    min_width: u32,
    max_width: u32,
    min_height: u32,
    max_height: u32,
}

#[repr(C)]
#[derive(Default)]
struct GetConnector {
    encoders_ptr: u64,
    modes_ptr: u64,
    props_ptr: u64,
    prop_values_ptr: u64,
    count_modes: u32,
    count_props: u32,
    count_encoders: u32,
    encoder_id: u32,
    connector_id: u32,
    connector_type: u32,
    connector_type_id: u32,
    connection: u32,
    mm_width: u32,
    mm_height: u32,
    subpixel: u32,
    pad: u32,
}

#[repr(C)]
#[derive(Default)]
struct GetEncoder {
    encoder_id: u32,
    encoder_type: u32,
    crtc_id: u32,
    possible_crtcs: u32,
    possible_clones: u32,
}

#[repr(C)]
#[derive(Default)]
struct CreateDumb {
    height: u32,
    width: u32,
    bpp: u32,
    flags: u32,
    handle: u32,
    pitch: u32,
    size: u64,
}

#[repr(C)]
#[derive(Default)]
struct FbCmd {
    fb_id: u32,
    width: u32,
    height: u32,
    pitch: u32,
    bpp: u32,
    depth: u32,
    handle: u32,
}

#[repr(C)]
#[derive(Default)]
struct Crtc {
    set_connectors_ptr: u64,
    count_connectors: u32,
    crtc_id: u32,
    fb_id: u32,
    x: u32,
    y: u32,
    gamma_size: u32,
    mode_valid: u32,
    mode: ModeInfo,
}

#[repr(C)]
#[derive(Default)]
struct SetClientCap {
    capability: u64,
    value: u64,
}

#[repr(C)]
#[derive(Default)]
struct GetProperty {
    values_ptr: u64,
    enum_blob_ptr: u64,
    prop_id: u32,
    flags: u32,
    name: [u8; 32],
    count_values: u32,
    count_enum_blobs: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct PropEnum {
    value: u64,
    name: [u8; 32],
}

#[repr(C)]
#[derive(Default)]
struct ObjGetProperties {
    props_ptr: u64,
    prop_values_ptr: u64,
    count_props: u32,
    obj_id: u32,
    obj_type: u32,
}

#[repr(C)]
#[derive(Default)]
struct PlaneRes {
    plane_id_ptr: u64,
    count_planes: u32,
    pad: u32,
}

#[repr(C)]
#[derive(Default)]
struct GetPlane {
    plane_id: u32,
    crtc_id: u32,
    fb_id: u32,
    possible_crtcs: u32,
    gamma_size: u32,
    count_format_types: u32,
    format_type_ptr: u64,
}

#[repr(C)]
#[derive(Default)]
struct Atomic {
    flags: u32,
    count_objs: u32,
    objs_ptr: u64,
    count_props_ptr: u64,
    props_ptr: u64,
    prop_values_ptr: u64,
    reserved: u64,
    user_data: u64,
}

#[repr(C)]
#[derive(Default)]
struct CreateBlob {
    data: u64,
    length: u32,
    blob_id: u32,
}

#[repr(C)]
#[derive(Default)]
struct DestroyBlob {
    blob_id: u32,
}

const fn ioc(dir: u32, nr: u32, size: usize) -> libc::c_ulong {
    ((dir << 30) | ((size as u32) << 16) | ((b'd' as u32) << 8) | nr) as libc::c_ulong
}
const fn iowr(nr: u32, size: usize) -> libc::c_ulong {
    ioc(3, nr, size)
}
const SET_MASTER: libc::c_ulong = ioc(0, 0x1e, 0);
const DROP_MASTER: libc::c_ulong = ioc(0, 0x1f, 0);
const GETRESOURCES: libc::c_ulong = iowr(0xa0, mem::size_of::<CardRes>());
const GETCRTC: libc::c_ulong = iowr(0xa1, mem::size_of::<Crtc>());
const SETCRTC: libc::c_ulong = iowr(0xa2, mem::size_of::<Crtc>());
const GETENCODER: libc::c_ulong = iowr(0xa6, mem::size_of::<GetEncoder>());
const GETCONNECTOR: libc::c_ulong = iowr(0xa7, mem::size_of::<GetConnector>());
const ADDFB: libc::c_ulong = iowr(0xae, mem::size_of::<FbCmd>());
const RMFB: libc::c_ulong = iowr(0xaf, mem::size_of::<u32>());
const CREATE_DUMB: libc::c_ulong = iowr(0xb2, mem::size_of::<CreateDumb>());
const DESTROY_DUMB: libc::c_ulong = iowr(0xb4, mem::size_of::<u32>());
const SET_CLIENT_CAP: libc::c_ulong = ioc(1, 0x0d, mem::size_of::<SetClientCap>());
const GETPROPERTY: libc::c_ulong = iowr(0xaa, mem::size_of::<GetProperty>());
const GETPLANERESOURCES: libc::c_ulong = iowr(0xb5, mem::size_of::<PlaneRes>());
const GETPLANE: libc::c_ulong = iowr(0xb6, mem::size_of::<GetPlane>());
const OBJ_GETPROPERTIES: libc::c_ulong = iowr(0xb9, mem::size_of::<ObjGetProperties>());
const ATOMIC: libc::c_ulong = iowr(0xbc, mem::size_of::<Atomic>());
const CREATEPROPBLOB: libc::c_ulong = iowr(0xbd, mem::size_of::<CreateBlob>());
const DESTROYPROPBLOB: libc::c_ulong = iowr(0xbe, mem::size_of::<DestroyBlob>());
const DRM_CLIENT_CAP_UNIVERSAL_PLANES: u64 = 2;
const DRM_CLIENT_CAP_ATOMIC: u64 = 3;
const DRM_MODE_OBJECT_CRTC: u32 = 0xcccc_cccc;
const DRM_MODE_OBJECT_CONNECTOR: u32 = 0xc0c0_c0c0;
const DRM_MODE_OBJECT_PLANE: u32 = 0xeeee_eeee;
const ATOMIC_TEST_ONLY: u32 = 0x0100;
const ATOMIC_ALLOW_MODESET: u32 = 0x0400;
const DRM_PLANE_TYPE_PRIMARY: u64 = 1;

fn xioctl<T>(fd: RawFd, req: libc::c_ulong, arg: *mut T) -> io::Result<()> {
    loop {
        // SAFETY: every caller passes the uapi struct that REQ encodes, or null for a request without one.
        let r = unsafe { libc::ioctl(fd, req as _, arg) };
        if r == 0 {
            return Ok(());
        }
        let e = io::Error::last_os_error();
        if e.raw_os_error() != Some(libc::EINTR) {
            return Err(e);
        }
    }
}

fn connector_priority(kind: u32) -> i32 {
    match kind {
        DRM_MODE_CONNECTOR_DISPLAYPORT => 100,
        DRM_MODE_CONNECTOR_HDMIA => 95,
        DRM_MODE_CONNECTOR_HDMIB => 90,
        DRM_MODE_CONNECTOR_EDP => 80,
        DRM_MODE_CONNECTOR_DSI => 50,
        _ => 10,
    }
}

/// One black dumb buffer and its framebuffer.
struct Buffer {
    handle: u32,
    fb_id: u32,
}

/// The card, held without DRM master after [`Card::light`], until drop.
struct Card {
    fd: OwnedFd,
    buffers: Vec<Buffer>,
}

impl Drop for Card {
    fn drop(&mut self) {
        let fd = self.fd.as_raw_fd();
        for b in &mut self.buffers {
            let _ = xioctl(fd, RMFB, &mut b.fb_id);
            let _ = xioctl(fd, DESTROY_DUMB, &mut b.handle);
        }
        let _ = xioctl(fd, DROP_MASTER, std::ptr::null_mut::<u8>());
    }
}

#[derive(Clone)]
struct Prop {
    id: u32,
    value: u64,
    name: String,
}

struct PlaneInfo {
    id: u32,
    crtc: u32,
    possible: u32,
    props: Vec<Prop>,
}

fn prop_name(name: &[u8; 32]) -> String {
    let end = name.iter().position(|&b| b == 0).unwrap_or(name.len());
    String::from_utf8_lossy(&name[..end]).into_owned()
}

fn object_props(fd: RawFd, obj_id: u32, obj_type: u32) -> Vec<Prop> {
    let mut ids = vec![0u32; 64];
    let mut vals = vec![0u64; 64];
    let mut o = ObjGetProperties {
        props_ptr: ids.as_mut_ptr() as u64,
        prop_values_ptr: vals.as_mut_ptr() as u64,
        count_props: ids.len() as u32,
        obj_id,
        obj_type,
    };
    if xioctl(fd, OBJ_GETPROPERTIES, &mut o).is_err() {
        return Vec::new();
    }
    let n = o.count_props as usize;
    if n > ids.len() && n <= 256 {
        ids.resize(n, 0);
        vals.resize(n, 0);
        o.props_ptr = ids.as_mut_ptr() as u64;
        o.prop_values_ptr = vals.as_mut_ptr() as u64;
        o.count_props = n as u32;
        if xioctl(fd, OBJ_GETPROPERTIES, &mut o).is_err() {
            return Vec::new();
        }
    }
    let count = (o.count_props as usize).min(ids.len());
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let mut gp = GetProperty { prop_id: ids[i], ..Default::default() };
        if xioctl(fd, GETPROPERTY, &mut gp).is_ok() {
            out.push(Prop { id: ids[i], value: vals[i], name: prop_name(&gp.name) });
        }
    }
    out
}

fn find_prop(props: &[Prop], want: &str) -> Option<Prop> {
    props.iter().find(|p| p.name == want).cloned()
}

fn find_enum(fd: RawFd, prop_id: u32, want: &str) -> Option<u64> {
    let mut gp = GetProperty { prop_id, ..Default::default() };
    if xioctl(fd, GETPROPERTY, &mut gp).is_err() || gp.count_enum_blobs == 0 || gp.count_enum_blobs > 64 {
        return None;
    }
    let mut enums = vec![PropEnum::default(); gp.count_enum_blobs as usize];
    let mut gp2 = GetProperty {
        prop_id,
        enum_blob_ptr: enums.as_mut_ptr() as u64,
        count_enum_blobs: enums.len() as u32,
        ..Default::default()
    };
    if xioctl(fd, GETPROPERTY, &mut gp2).is_err() {
        return None;
    }
    let n = (gp2.count_enum_blobs as usize).min(enums.len());
    enums[..n].iter().find(|e| prop_name(&e.name) == want).map(|e| e.value)
}

fn enable_atomic(fd: RawFd) -> io::Result<()> {
    let mut cap = SetClientCap { capability: DRM_CLIENT_CAP_UNIVERSAL_PLANES, value: 1 };
    xioctl(fd, SET_CLIENT_CAP, &mut cap)?;
    let mut cap = SetClientCap { capability: DRM_CLIENT_CAP_ATOMIC, value: 1 };
    xioctl(fd, SET_CLIENT_CAP, &mut cap)
}

fn crtc_index(fd: RawFd, crtc_id: u32) -> io::Result<usize> {
    let mut res = CardRes::default();
    xioctl(fd, GETRESOURCES, &mut res)?;
    let n = res.count_crtcs as usize;
    let mut crtcs = vec![0u32; n.max(1)];
    res.crtc_id_ptr = crtcs.as_mut_ptr() as u64;
    res.connector_id_ptr = 0;
    res.encoder_id_ptr = 0;
    res.fb_id_ptr = 0;
    res.count_crtcs = n as u32;
    res.count_connectors = 0;
    res.count_encoders = 0;
    res.count_fbs = 0;
    xioctl(fd, GETRESOURCES, &mut res)?;
    let count = (res.count_crtcs as usize).min(crtcs.len());
    crtcs[..count]
        .iter()
        .position(|&c| c == crtc_id)
        .ok_or_else(|| io::Error::other(format!("CRTC {crtc_id} not in card resources")))
}

fn discover_planes(fd: RawFd, crtc_idx: usize) -> io::Result<Vec<PlaneInfo>> {
    let mut ids = vec![0u32; 64];
    let mut pr = PlaneRes { plane_id_ptr: ids.as_mut_ptr() as u64, count_planes: ids.len() as u32, pad: 0 };
    xioctl(fd, GETPLANERESOURCES, &mut pr)?;
    let n = pr.count_planes as usize;
    if n > ids.len() && n <= 256 {
        ids.resize(n, 0);
        pr.plane_id_ptr = ids.as_mut_ptr() as u64;
        pr.count_planes = n as u32;
        xioctl(fd, GETPLANERESOURCES, &mut pr)?;
    }
    let count = (pr.count_planes as usize).min(ids.len());
    let bit = 1u32.checked_shl(crtc_idx as u32).unwrap_or(0);
    let mut out = Vec::new();
    for &id in &ids[..count] {
        let mut gp = GetPlane { plane_id: id, ..Default::default() };
        if xioctl(fd, GETPLANE, &mut gp).is_err() || (gp.possible_crtcs & bit) == 0 {
            continue;
        }
        let props = object_props(fd, id, DRM_MODE_OBJECT_PLANE);
        out.push(PlaneInfo { id, crtc: gp.crtc_id, possible: gp.possible_crtcs, props });
    }
    Ok(out)
}

fn select_primary_plane(planes: &[PlaneInfo], crtc: u32, crtc_idx: usize) -> io::Result<&PlaneInfo> {
    let bit = 1u32.checked_shl(crtc_idx as u32).unwrap_or(0);
    planes
        .iter()
        .filter(|p| p.possible & bit != 0 && p.props.iter().any(|x| x.name == "FB_ID"))
        .max_by_key(|p| {
            let primary = find_prop(&p.props, "type").map(|x| x.value) == Some(DRM_PLANE_TYPE_PRIMARY);
            let rank = if p.crtc == crtc && primary {
                2u8
            } else if primary {
                1u8
            } else {
                0u8
            };
            (rank, (p.possible == bit) as u8, std::cmp::Reverse(p.id))
        })
        .ok_or_else(|| io::Error::other(format!("no primary plane for CRTC {crtc}")))
}

fn atomic_commit(fd: RawFd, objs: &[u32], counts: &[u32], props: &[u32], values: &[u64], flags: u32) -> io::Result<()> {
    let mut o = objs.to_vec();
    let mut c = counts.to_vec();
    let mut p = props.to_vec();
    let mut v = values.to_vec();
    let mut req = Atomic {
        flags,
        count_objs: o.len() as u32,
        objs_ptr: o.as_mut_ptr() as u64,
        count_props_ptr: c.as_mut_ptr() as u64,
        props_ptr: p.as_mut_ptr() as u64,
        prop_values_ptr: v.as_mut_ptr() as u64,
        reserved: 0,
        user_data: 0,
    };
    xioctl(fd, ATOMIC, &mut req)
}

fn atomic_test_and_commit(
    fd: RawFd,
    objs: &[u32],
    counts: &[u32],
    props: &[u32],
    values: &[u64],
    flags: u32,
) -> io::Result<()> {
    atomic_commit(fd, objs, counts, props, values, flags | ATOMIC_TEST_ONLY)?;
    atomic_commit(fd, objs, counts, props, values, flags)
}

/// Binds the connector to `crtc`, activates the CRTC and attaches `mode`'s blob (mode only, no planes).
fn atomic_mode_only(
    fd: RawFd,
    connector: u32,
    crtc: u32,
    conn_props: &[Prop],
    crtc_props: &[Prop],
    mode: &ModeInfo,
) -> io::Result<()> {
    let conn_crtc = find_prop(conn_props, "CRTC_ID").ok_or_else(|| io::Error::other("connector has no CRTC_ID"))?;
    let active = find_prop(crtc_props, "ACTIVE").ok_or_else(|| io::Error::other("CRTC has no ACTIVE"))?;
    let mode_prop = find_prop(crtc_props, "MODE_ID").ok_or_else(|| io::Error::other("CRTC has no MODE_ID"))?;
    let frame_trigger =
        find_prop(conn_props, "frame_trigger_mode").and_then(|p| find_enum(fd, p.id, "default").map(|v| (p.id, v)));
    let mut blob =
        CreateBlob { data: mode as *const ModeInfo as u64, length: mem::size_of::<ModeInfo>() as u32, blob_id: 0 };
    xioctl(fd, CREATEPROPBLOB, &mut blob)?;
    if blob.blob_id == 0 {
        return Err(io::Error::other("CREATEPROPBLOB returned no blob id"));
    }
    let result = (|| -> io::Result<()> {
        let mut counts = vec![1u32, 2u32];
        let mut props = vec![conn_crtc.id];
        let mut values = vec![crtc as u64];
        if let Some((id, v)) = frame_trigger {
            counts[0] = 2;
            props.push(id);
            values.push(v);
        }
        props.extend_from_slice(&[active.id, mode_prop.id]);
        values.extend_from_slice(&[1, blob.blob_id as u64]);
        atomic_test_and_commit(fd, &[connector, crtc], &counts, &props, &values, ATOMIC_ALLOW_MODESET)?;
        let conn_now = object_props(fd, connector, DRM_MODE_OBJECT_CONNECTOR);
        if find_prop(&conn_now, "CRTC_ID").map(|p| p.value) != Some(crtc as u64) {
            return Err(io::Error::other(format!("connector {connector} CRTC_ID readback mismatch")));
        }
        let crtc_now = object_props(fd, crtc, DRM_MODE_OBJECT_CRTC);
        if find_prop(&crtc_now, "ACTIVE").map(|p| p.value) != Some(1)
            || find_prop(&crtc_now, "MODE_ID").map(|p| p.value) != Some(blob.blob_id as u64)
        {
            return Err(io::Error::other(format!("CRTC {crtc} ACTIVE/MODE_ID readback mismatch")));
        }
        let mut state = Crtc { crtc_id: crtc, ..Default::default() };
        xioctl(fd, GETCRTC, &mut state)?;
        if state.mode_valid == 0 || state.mode.hdisplay != mode.hdisplay || state.mode.vdisplay != mode.vdisplay {
            return Err(io::Error::other(format!(
                "CRTC {crtc} mode readback: valid={} {}x{}",
                state.mode_valid, state.mode.hdisplay, state.mode.vdisplay
            )));
        }
        Ok(())
    })();
    let mut destroy = DestroyBlob { blob_id: blob.blob_id };
    let _ = xioctl(fd, DESTROYPROPBLOB, &mut destroy);
    result
}

fn atomic_set_mode(fd: RawFd, connector: u32, crtc: u32, mode: &ModeInfo) -> io::Result<()> {
    enable_atomic(fd)?;
    let conn_props = object_props(fd, connector, DRM_MODE_OBJECT_CONNECTOR);
    let crtc_props = object_props(fd, crtc, DRM_MODE_OBJECT_CRTC);
    atomic_mode_only(fd, connector, crtc, &conn_props, &crtc_props, mode)
}

/// The SM8850's msm_drm validates planes against a zero-sized adjusted CRTC mode after Android releases the display,
/// so legacy SETCRTC fails with E2BIG. This is the complete disable/re-enable cycle the xnuhost display does for
/// the Galaxy S26 Ultra: reset the CRTC and its planes, activate the mode alone, then attach the primary plane.
fn atomic_light(fd: RawFd, connector: u32, crtc: u32, crtc_idx: usize, mode: &ModeInfo, fb: u32) -> io::Result<()> {
    enable_atomic(fd)?;
    let conn_props = object_props(fd, connector, DRM_MODE_OBJECT_CONNECTOR);
    let crtc_props = object_props(fd, crtc, DRM_MODE_OBJECT_CRTC);
    let conn_crtc = find_prop(&conn_props, "CRTC_ID").ok_or_else(|| io::Error::other("connector has no CRTC_ID"))?;
    let crtc_active = find_prop(&crtc_props, "ACTIVE").ok_or_else(|| io::Error::other("CRTC has no ACTIVE"))?;
    let crtc_mode = find_prop(&crtc_props, "MODE_ID").ok_or_else(|| io::Error::other("CRTC has no MODE_ID"))?;

    let planes = discover_planes(fd, crtc_idx)?;
    let mut objs = vec![connector, crtc];
    let mut counts = vec![1u32, 2u32];
    let mut props = vec![conn_crtc.id, crtc_active.id, crtc_mode.id];
    let mut values = vec![0u64, 0, 0];
    for p in planes.iter().filter(|p| p.crtc == crtc) {
        let fb_prop =
            find_prop(&p.props, "FB_ID").ok_or_else(|| io::Error::other(format!("plane {} has no FB_ID", p.id)))?;
        let crtc_prop =
            find_prop(&p.props, "CRTC_ID").ok_or_else(|| io::Error::other(format!("plane {} has no CRTC_ID", p.id)))?;
        objs.push(p.id);
        counts.push(2);
        props.extend_from_slice(&[fb_prop.id, crtc_prop.id]);
        values.extend_from_slice(&[0, 0]);
    }
    atomic_test_and_commit(fd, &objs, &counts, &props, &values, ATOMIC_ALLOW_MODESET)?;

    atomic_mode_only(fd, connector, crtc, &conn_props, &crtc_props, mode)?;

    let planes = discover_planes(fd, crtc_idx)?;
    let primary = select_primary_plane(&planes, crtc, crtc_idx)?;
    let (w, h) = (u64::from(mode.hdisplay), u64::from(mode.vdisplay));
    let plane_props = [
        ("FB_ID", fb as u64),
        ("CRTC_ID", crtc as u64),
        ("SRC_X", 0),
        ("SRC_Y", 0),
        ("SRC_W", w << 16),
        ("SRC_H", h << 16),
        ("CRTC_X", 0),
        ("CRTC_Y", 0),
        ("CRTC_W", w),
        ("CRTC_H", h),
    ];
    let mut pids = Vec::with_capacity(plane_props.len());
    let mut pvals = Vec::with_capacity(plane_props.len());
    for (name, value) in plane_props {
        let p = find_prop(&primary.props, name)
            .ok_or_else(|| io::Error::other(format!("plane {} has no {name}", primary.id)))?;
        pids.push(p.id);
        pvals.push(value);
    }
    atomic_test_and_commit(fd, &[primary.id], &[pids.len() as u32], &pids, &pvals, 0)?;

    let mut gp = GetPlane { plane_id: primary.id, ..Default::default() };
    xioctl(fd, GETPLANE, &mut gp)?;
    if gp.crtc_id != crtc || gp.fb_id != fb {
        return Err(io::Error::other(format!(
            "plane {} readback: crtc={} fb={} (want crtc={crtc} fb={fb})",
            primary.id, gp.crtc_id, gp.fb_id
        )));
    }
    Ok(())
}

/// The best connected output: (connector, CRTC, preferred mode, another rate of the same size).
fn pick_output(fd: RawFd) -> io::Result<(u32, u32, ModeInfo, Option<ModeInfo>)> {
    let mut res = CardRes::default();
    xioctl(fd, GETRESOURCES, &mut res)?;
    let mut conns = vec![0u32; res.count_connectors.max(1) as usize];
    let mut crtcs = vec![0u32; res.count_crtcs.max(1) as usize];
    let mut encs = vec![0u32; res.count_encoders.max(1) as usize];
    let mut fbs = vec![0u32; res.count_fbs.max(1) as usize];
    res.connector_id_ptr = conns.as_mut_ptr() as u64;
    res.crtc_id_ptr = crtcs.as_mut_ptr() as u64;
    res.encoder_id_ptr = encs.as_mut_ptr() as u64;
    res.fb_id_ptr = fbs.as_mut_ptr() as u64;
    res.count_connectors = res.count_connectors.min(conns.len() as u32);
    res.count_crtcs = res.count_crtcs.min(crtcs.len() as u32);
    res.count_encoders = res.count_encoders.min(encs.len() as u32);
    res.count_fbs = res.count_fbs.min(fbs.len() as u32);
    xioctl(fd, GETRESOURCES, &mut res)?;

    let mut best: Option<(i32, u32, u32, ModeInfo, Option<ModeInfo>)> = None;
    for &conn in conns.iter().take(res.count_connectors as usize) {
        let mut c = GetConnector { connector_id: conn, ..Default::default() };
        if xioctl(fd, GETCONNECTOR, &mut c).is_err() || c.connection != 1 || c.count_modes == 0 {
            continue;
        }
        if c.connector_type == DRM_MODE_CONNECTOR_VIRTUAL || c.connector_type == DRM_MODE_CONNECTOR_WRITEBACK {
            continue;
        }
        let mut modes = vec![ModeInfo::default(); c.count_modes as usize];
        let mut cencs = vec![0u32; c.count_encoders.max(1) as usize];
        let mut props = vec![0u32; c.count_props.max(1) as usize];
        let mut pvals = vec![0u64; c.count_props.max(1) as usize];
        c.modes_ptr = modes.as_mut_ptr() as u64;
        c.encoders_ptr = cencs.as_mut_ptr() as u64;
        c.props_ptr = props.as_mut_ptr() as u64;
        c.prop_values_ptr = pvals.as_mut_ptr() as u64;
        c.count_encoders = c.count_encoders.min(cencs.len() as u32);
        c.count_props = c.count_props.min(props.len() as u32);
        if xioctl(fd, GETCONNECTOR, &mut c).is_err() {
            continue;
        }
        modes.truncate(c.count_modes as usize);
        if modes.is_empty() {
            continue;
        }
        let mut crtc = 0;
        if c.encoder_id != 0 {
            let mut e = GetEncoder { encoder_id: c.encoder_id, ..Default::default() };
            if xioctl(fd, GETENCODER, &mut e).is_ok() {
                crtc = e.crtc_id;
            }
        }
        for &enc in cencs.iter().take(c.count_encoders as usize) {
            if crtc != 0 {
                break;
            }
            let mut e = GetEncoder { encoder_id: enc, ..Default::default() };
            if xioctl(fd, GETENCODER, &mut e).is_ok() {
                crtc = crtcs
                    .iter()
                    .take(res.count_crtcs as usize)
                    .enumerate()
                    .find(|(i, _)| *i < 32 && e.possible_crtcs & (1 << i) != 0)
                    .map_or(0, |(_, id)| *id);
            }
        }
        let prio = connector_priority(c.connector_type);
        if crtc == 0 || best.as_ref().is_some_and(|b| b.0 >= prio) {
            continue;
        }
        eprintln!(
            "[kms-sentinel] connector {conn} modes: {}",
            modes
                .iter()
                .map(|m| format!("{}{}", m.name(), if m.type_ & DRM_MODE_TYPE_PREFERRED != 0 { "*" } else { "" }))
                .collect::<Vec<_>>()
                .join(", ")
        );
        // crosvm's KMS external takeover accepts only SDE command-mode panels; connectors also list video modes.
        let has_cmd = modes.iter().any(|m| m.name().contains("cmd"));
        let matches_kind = |m: &&ModeInfo| !has_cmd || m.name().contains("cmd");
        let mode = modes
            .iter()
            .filter(|m| matches_kind(m))
            .find(|m| m.type_ & DRM_MODE_TYPE_PREFERRED != 0)
            .or_else(|| {
                modes
                    .iter()
                    .filter(|m| matches_kind(m))
                    .max_by_key(|m| (u64::from(m.hdisplay) * u64::from(m.vdisplay), m.vrefresh))
            })
            .copied()
            .unwrap_or(modes[0]);
        // Another refresh rate at the same size (60 Hz first), to bounce a Samsung LTPO panel's rate.
        let same_size = |m: &&ModeInfo| {
            matches_kind(m) && m.hdisplay == mode.hdisplay && m.vdisplay == mode.vdisplay && m.vrefresh != mode.vrefresh
        };
        let alt = modes
            .iter()
            .filter(|m| same_size(m))
            .find(|m| m.vrefresh == 60)
            .or_else(|| modes.iter().find(|m| same_size(m)));
        best = Some((prio, conn, crtc, mode, alt.copied()));
    }
    best.map(|(_, conn, crtc, mode, alt)| (conn, crtc, mode, alt))
        .ok_or_else(|| io::Error::other("no connected DRM connector with a CRTC"))
}

fn samsung_panel_vrr() -> Option<(i32, i32)> {
    let text = fs::read_to_string("/sys/class/lcd/panel/vrr").ok()?;
    let mut it = text.split_whitespace().map(|w| w.parse::<i32>().ok());
    let hz = it.next()??;
    Some((hz, it.next().flatten().unwrap_or(-1)))
}

fn set_crtc(fd: RawFd, conn: &mut u32, crtc_id: u32, fb_id: u32, m: ModeInfo) -> io::Result<()> {
    let mut c = Crtc {
        set_connectors_ptr: conn as *mut u32 as u64,
        count_connectors: 1,
        crtc_id,
        fb_id,
        mode_valid: 1,
        mode: m,
        ..Default::default()
    };
    xioctl(fd, SETCRTC, &mut c)
}

impl Card {
    /// Opens DEV, lights the best output's CRTC with a black buffer, and drops DRM master.
    fn light(dev: &str) -> io::Result<Card> {
        let path = CString::new(dev).map_err(io::Error::other)?;
        // SAFETY: path ends with a NUL; the descriptor is owned below.
        let raw = unsafe { libc::open(path.as_ptr(), libc::O_RDWR | libc::O_CLOEXEC) };
        if raw < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: raw is a new descriptor that nothing else owns.
        let fd = unsafe { OwnedFd::from_raw_fd(raw) };
        if let Err(e) = xioctl(raw, SET_MASTER, std::ptr::null_mut::<u8>()) {
            eprintln!("[kms-sentinel] SET_MASTER failed ({e}), continuing");
        }
        let (mut conn, crtc_id, mode, alt) = pick_output(raw)?;
        let mut card = Card { fd, buffers: Vec::new() };
        for _ in 0..2 {
            let mut dumb =
                CreateDumb { width: mode.hdisplay.into(), height: mode.vdisplay.into(), bpp: 32, ..Default::default() };
            xioctl(raw, CREATE_DUMB, &mut dumb)?;
            let mut fb = FbCmd {
                width: dumb.width,
                height: dumb.height,
                pitch: dumb.pitch,
                bpp: 32,
                depth: 24,
                handle: dumb.handle,
                ..Default::default()
            };
            if let Err(e) = xioctl(raw, ADDFB, &mut fb) {
                let mut h = dumb.handle;
                let _ = xioctl(raw, DESTROY_DUMB, &mut h);
                return Err(e);
            }
            // A new dumb buffer is zero-filled by the kernel: black.
            card.buffers.push(Buffer { handle: dumb.handle, fb_id: fb.fb_id });
        }
        let crtc_idx = crtc_index(raw, crtc_id)?;
        let mut atomic_path = false;
        if let Err(legacy) = set_crtc(raw, &mut conn, crtc_id, card.buffers[0].fb_id, mode) {
            eprintln!("[kms-sentinel] legacy SETCRTC failed ({legacy}); trying the atomic modeset (SM8850)");
            atomic_light(raw, conn, crtc_id, crtc_idx, &mode, card.buffers[0].fb_id).map_err(|e| {
                io::Error::other(format!("SETCRTC failed ({legacy}) and the atomic modeset failed ({e})"))
            })?;
            atomic_path = true;
        }
        // A Samsung SM8750 LTPO panel skips its rate switch on the first SETCRTC after off, so it can stay at One
        // UI's last idle rate (often 30 Hz). Bounce through the other rate, then pin LFD so it stays at full rate.
        let mut vrr = samsung_panel_vrr();
        if let (Some((hz, hs)), Some(alt)) = (vrr, alt) {
            if hz > 0 && hz as u32 != mode.vrefresh {
                eprintln!(
                    "[kms-sentinel] panel at {hz} Hz (hs={hs}), want {} Hz: bouncing {} -> {}",
                    mode.vrefresh,
                    alt.name(),
                    mode.name()
                );
                if atomic_path {
                    let _ = atomic_set_mode(raw, conn, crtc_id, &alt);
                    std::thread::sleep(Duration::from_millis(50));
                    let _ = atomic_set_mode(raw, conn, crtc_id, &mode);
                    std::thread::sleep(Duration::from_millis(50));
                } else {
                    let _ = set_crtc(raw, &mut conn, crtc_id, card.buffers[1].fb_id, alt);
                    std::thread::sleep(Duration::from_millis(50));
                    let _ = set_crtc(raw, &mut conn, crtc_id, card.buffers[0].fb_id, mode);
                    std::thread::sleep(Duration::from_millis(50));
                }
                vrr = samsung_panel_vrr();
            }
        }
        if let Some((hz, hs)) = vrr.filter(|v| v.0 > 0) {
            let _ = fs::write("/sys/class/lcd/panel/vrr_lfd", "client=disp scope=normal fix=1\n");
            eprintln!("[kms-sentinel] panel at {hz} Hz (hs={hs}), LFD fix=1");
        }
        xioctl(raw, DROP_MASTER, std::ptr::null_mut::<u8>())?;
        eprintln!(
            "[kms-sentinel] CRTC {crtc_id} lit on connector {conn} ({}x{}@{} Hz), DRM master released for crosvm",
            mode.hdisplay, mode.vdisplay, mode.vrefresh
        );
        Ok(card)
    }
}

fn usage() {
    eprintln!(
        "usage: oneios-gunyah kms-sentinel [--drm DEV] [--lock FILE] [--ready-file FILE] [--pid-file FILE] [--stop-cmd CMD]"
    );
}

fn pid_alive(pid: libc::pid_t) -> bool {
    // SAFETY: signal 0 only checks that the process exists.
    let r = unsafe { libc::kill(pid, 0) };
    r == 0 || io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

/// The subcommand: ARGS are the words after its name.
pub fn run(args: Vec<String>) -> i32 {
    let mut drm = "/dev/dri/card0".to_owned();
    let mut lock = "/data/local/tmp/crosvm-kms.lock".to_owned();
    let (mut ready, mut pid_file, mut stop_cmd) = (None, None, None);
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        let mut value = || it.next().filter(|v| !v.is_empty());
        match a.as_str() {
            "--drm" => drm = value().unwrap_or(drm),
            "--lock" => lock = value().unwrap_or(lock),
            "--ready-file" => ready = value(),
            "--pid-file" => pid_file = value(),
            "--stop-cmd" => stop_cmd = value(),
            "-h" | "--help" => {
                usage();
                return 0;
            }
            other => {
                eprintln!("[kms-sentinel] unknown argument: {other}");
                usage();
                return 2;
            }
        }
    }
    // SAFETY: the handlers only store to an atomic.
    unsafe {
        libc::signal(libc::SIGTERM, on_signal as *const () as libc::sighandler_t);
        libc::signal(libc::SIGINT, on_signal as *const () as libc::sighandler_t);
    }

    let lock_fd = match fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&lock) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("[kms-sentinel] open {lock}: {e}");
            return 1;
        }
    };
    // SAFETY: lock_fd is open for the whole function.
    if unsafe { libc::flock(lock_fd.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        eprintln!("[kms-sentinel] {lock} is held by another session: {}", io::Error::last_os_error());
        return 1;
    }

    let card = match Card::light(&drm) {
        Ok(c) => Some(c),
        Err(e) => {
            eprintln!("[kms-sentinel] could not light the CRTC on {drm}: {e}");
            None
        }
    };
    if let Some(r) = &ready {
        let _ = fs::write(r, b"");
    }

    let keys = discover_key_devices();
    eprintln!(
        "[kms-sentinel] holding {lock} ({} key devices); hold Vol+ and Vol- 1.5 s to return to One UI",
        keys.len()
    );
    let (mut up, mut down) = (false, false);
    let mut chord: Option<Instant> = None;
    let mut last_pid_check = Instant::now() - PID_CHECK;
    let mut watched: libc::pid_t = 0;
    while !STOP.load(Ordering::SeqCst) {
        let mut fds: Vec<libc::pollfd> =
            keys.iter().map(|k| libc::pollfd { fd: k.fd.as_raw_fd(), events: libc::POLLIN, revents: 0 }).collect();
        // SAFETY: fds is a valid array of fds.len() entries.
        let rc = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, 100) };
        if rc < 0 && io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
            break;
        }
        for p in fds.iter().filter(|p| p.revents & libc::POLLIN != 0) {
            let mut ev = [0u8; mem::size_of::<libc::input_event>()];
            // SAFETY: ev is a buffer of exactly one input_event.
            while unsafe { libc::read(p.fd, ev.as_mut_ptr().cast(), ev.len()) } == ev.len() as isize {
                // SAFETY: the kernel wrote a whole input_event; read_unaligned copies it out of the byte buffer.
                let e: libc::input_event = unsafe { std::ptr::read_unaligned(ev.as_ptr().cast()) };
                if e.type_ == EV_KEY && (e.code == KEY_VOLUMEUP || e.code == KEY_VOLUMEDOWN) {
                    if e.code == KEY_VOLUMEUP {
                        up = e.value != 0;
                    } else {
                        down = e.value != 0;
                    }
                    chord = (up && down).then(Instant::now);
                }
            }
        }
        if chord.is_some_and(|t| t.elapsed() >= CHORD_HOLD) {
            eprintln!("[kms-sentinel] Vol+ and Vol- held: stopping the VM and returning to One UI");
            if let Some(cmd) = &stop_cmd {
                let _ = std::process::Command::new("/system/bin/sh").arg("-c").arg(cmd).status();
            }
            for _ in 0..40 {
                if watched <= 0 || !pid_alive(watched) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            break;
        }
        if let Some(pf) = pid_file.as_ref().filter(|_| last_pid_check.elapsed() >= PID_CHECK) {
            last_pid_check = Instant::now();
            if watched <= 0 {
                watched =
                    fs::read_to_string(pf).ok().and_then(|s| s.trim().parse().ok()).filter(|p| *p > 1).unwrap_or(0);
            } else if !pid_alive(watched) {
                eprintln!("[kms-sentinel] the VM (pid {watched}) exited: returning to One UI");
                break;
            }
        }
    }
    drop(keys);
    drop(card);
    // SAFETY: lock_fd is still open.
    unsafe { libc::flock(lock_fd.as_raw_fd(), libc::LOCK_UN) };
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uapi_layouts_match_the_kernel() {
        assert_eq!(mem::size_of::<ModeInfo>(), 68);
        assert_eq!(mem::size_of::<CardRes>(), 64);
        assert_eq!(mem::size_of::<GetConnector>(), 80);
        assert_eq!(mem::size_of::<GetEncoder>(), 20);
        assert_eq!(mem::size_of::<CreateDumb>(), 32);
        assert_eq!(mem::size_of::<FbCmd>(), 28);
        assert_eq!(mem::size_of::<Crtc>(), 104);
        assert_eq!(SETCRTC, 0xc068_64a2);
        assert_eq!(GETCONNECTOR, 0xc050_64a7);
        assert_eq!(CREATE_DUMB, 0xc020_64b2);
        assert_eq!(DROP_MASTER, 0x641f);
        assert_eq!(mem::size_of::<SetClientCap>(), 16);
        assert_eq!(mem::size_of::<GetProperty>(), 64);
        assert_eq!(mem::size_of::<PropEnum>(), 40);
        assert_eq!(mem::size_of::<ObjGetProperties>(), 32);
        assert_eq!(mem::size_of::<PlaneRes>(), 16);
        assert_eq!(mem::size_of::<GetPlane>(), 32);
        assert_eq!(mem::size_of::<Atomic>(), 56);
        assert_eq!(mem::size_of::<CreateBlob>(), 16);
        assert_eq!(mem::size_of::<DestroyBlob>(), 4);
        assert_eq!(SET_CLIENT_CAP, 0x4010_640d);
        assert_eq!(GETPROPERTY, 0xc040_64aa);
        assert_eq!(GETPLANERESOURCES, 0xc010_64b5);
        assert_eq!(GETPLANE, 0xc020_64b6);
        assert_eq!(OBJ_GETPROPERTIES, 0xc020_64b9);
        assert_eq!(ATOMIC, 0xc038_64bc);
        assert_eq!(CREATEPROPBLOB, 0xc010_64bd);
        assert_eq!(DESTROYPROPBLOB, 0xc004_64be);
        assert_eq!(GETCRTC, 0xc068_64a1);
    }

    #[test]
    fn prop_names_stop_at_the_nul() {
        let mut name = [0u8; 32];
        name[..4].copy_from_slice(b"type");
        assert_eq!(prop_name(&name), "type");
        assert_eq!(prop_name(&[0u8; 32]), "");
    }

    #[test]
    fn external_outputs_win_over_the_panel() {
        assert!(connector_priority(DRM_MODE_CONNECTOR_DISPLAYPORT) > connector_priority(DRM_MODE_CONNECTOR_DSI));
        assert!(connector_priority(DRM_MODE_CONNECTOR_HDMIA) > connector_priority(DRM_MODE_CONNECTOR_EDP));
    }
}
