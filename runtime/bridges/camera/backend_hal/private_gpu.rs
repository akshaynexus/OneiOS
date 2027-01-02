// SPDX-License-Identifier: MIT
//! Read a HAL-produced *sampleable* PRIVATE video allocation, not the preview or the CPU YUV path.
//! EGL imports the AHardwareBuffer and the GLES implementation decodes its real gralloc layout.
//! GL_EXT_YUV_target reads YCbCr rather than guessing plane addresses from a vendor format number.
//! A single packed RGBA8 FBO holds all NV12 bytes, not a full RGBA copy; ReadPixels is still a
//! synchronous download (~746 MB/s of payload for 3840x2160@60), NOT a zero-copy encoder path.
//! Hardware import support, exact output cadence and orientation must be measured on the device.
#[path = "private_gpu_api.rs"]
mod api;
#[path = "private_gpu_layout.rs"]
mod layout;
use super::{AHardwareBuffer, AHardwareBuffer_describe, AHardwareBuffer_release, HardwareBufferDesc};
use api::{Api, Ext, Handle};
use layout::{color_matrix, Packed};
use std::ffi::{c_void, CStr};
use std::marker::PhantomData;
use std::ptr::{null_mut, NonNull};
use std::rc::Rc;

extern "C" {
    fn AHardwareBuffer_acquire(buffer: *mut AHardwareBuffer);
}

// EGL and GLES ABI enums (NDK egl.h/eglext.h and gl3.h/gl2ext.h).
const EGL_NONE: i32 = 0x3038;
const EGL_OPENGL_ES_API: u32 = 0x30a0;
const EGL_NATIVE_BUFFER_ANDROID: u32 = 0x3140;
const GL_EXTERNAL: u32 = 0x8d65;
const GL_RENDERBUFFER: u32 = 0x8d41;
const GL_FRAMEBUFFER: u32 = 0x8d40;
const GL_COLOR_ATTACHMENT0: u32 = 0x8ce0;
const GL_EXTENSIONS: u32 = 0x1f03;
const MAX_IMAGES: usize = 8;

struct Context {
    api: &'static Api,
    display: Handle,
    surface: Handle,
    context: Handle,
    // GL/EGL context ownership never crosses a thread.
    _thread: PhantomData<Rc<()>>,
}
impl Context {
    fn new() -> Result<Self, i32> {
        let api = Api::get()?;
        // SAFETY: thread-local EGL state and handle construction as required by EGL 1.4; no application context
        // is replaced. Attribute lists below are EGL_NONE terminated. Context::drop owns partial construction.
        unsafe {
            if !(api.eglGetCurrentContext)().is_null() || (api.eglQueryAPI)() != EGL_OPENGL_ES_API {
                return Err(-libc::EBUSY);
            }
            let display = (api.eglGetDisplay)(null_mut());
            let (mut major, mut minor) = (0, 0);
            if display.is_null() || (api.eglInitialize)(display, &mut major, &mut minor) == 0 || (major, minor) < (1, 4)
            {
                return Err(-libc::ENOTSUP);
            }
            let extensions = (api.eglQueryString)(display, 0x3055);
            if extensions.is_null() {
                return Err(-libc::ENOTSUP);
            }
            let extensions = CStr::from_ptr(extensions).to_bytes();
            for needed in [
                &b"EGL_ANDROID_image_native_buffer"[..],
                b"EGL_ANDROID_get_native_client_buffer",
                b"EGL_KHR_image_base",
            ] {
                if !extensions.split(|v| v.is_ascii_whitespace()).any(|ext| ext == needed) {
                    return Err(-libc::ENOTSUP);
                }
            }
            let mut owner = Self { api, display, surface: null_mut(), context: null_mut(), _thread: PhantomData };
            let cfg = [
                0x3040, 0x40, // RENDERABLE_TYPE, OPENGL_ES3_BIT
                0x3033, 1, // SURFACE_TYPE, PBUFFER_BIT
                EGL_NONE,
            ];
            let mut conf = null_mut();
            let mut n = 0;
            if (api.eglChooseConfig)(display, cfg.as_ptr(), &mut conf, 1, &mut n) == 0 || n != 1 || conf.is_null() {
                return Err(-libc::ENOTSUP);
            }
            owner.context = (api.eglCreateContext)(display, conf, null_mut(), [0x3098, 3, EGL_NONE].as_ptr());
            if owner.context.is_null() {
                return Err(-libc::ENOTSUP);
            }
            owner.surface = (api.eglCreatePbufferSurface)(display, conf, [0x3057, 1, 0x3056, 1, EGL_NONE].as_ptr());
            if owner.surface.is_null()
                || (api.eglMakeCurrent)(display, owner.surface, owner.surface, owner.context) == 0
            {
                return Err(-libc::ENOTSUP);
            }
            let mut count = 0;
            (api.glGetIntegerv)(0x821d, &mut count); // GL_NUM_EXTENSIONS
            let has = |needed: &CStr| {
                (0..count.max(0) as u32).any(|i| {
                    let s = (api.glGetStringi)(GL_EXTENSIONS, i);
                    !s.is_null() && CStr::from_ptr(s.cast()) == needed
                })
            };
            if !has(c"GL_OES_EGL_image_external") || !has(c"GL_EXT_YUV_target") {
                return Err(-libc::ENOTSUP);
            }
            Ok(owner)
        }
    }
}
impl Drop for Context {
    fn drop(&mut self) {
        // SAFETY: same thread, only this reader's context/surface. Destruction releases all GLES resources.
        // Don't call eglTerminate: the default display may be shared with another component.
        unsafe {
            if !self.context.is_null() && (self.api.eglGetCurrentContext)() == self.context {
                (self.api.eglMakeCurrent)(self.display, null_mut(), null_mut(), null_mut());
            }
            if !self.context.is_null() {
                (self.api.eglDestroyContext)(self.display, self.context);
            }
            if !self.surface.is_null() {
                (self.api.eglDestroySurface)(self.display, self.surface);
            }
        }
    }
}

struct Imported {
    buffer: NonNull<AHardwareBuffer>,
    image: Handle,
    display: Handle,
    destroy: unsafe extern "C" fn(Handle, Handle) -> u32,
}
impl Drop for Imported {
    fn drop(&mut self) {
        // SAFETY: image owns a reference until destroyed, plus our explicit AHB ref for cache key identity.
        unsafe {
            (self.destroy)(self.display, self.image);
            AHardwareBuffer_release(self.buffer.as_ptr());
        }
    }
}

pub(super) struct PrivateReader {
    // Drop cached images while display/context remain valid. GL texture retains its bound sibling as required by EGL.
    images: Vec<Imported>,
    ctx: Context,
    ext: Ext,
    packed: Packed,
    texture: u32,
}

impl PrivateReader {
    pub(super) fn new(width: u32, height: u32, dataspace: i32) -> Result<Self, i32> {
        let packed = Packed::new(width, height).ok_or(-libc::EINVAL)?;
        let matrix = color_matrix(dataspace).ok_or(-libc::ENOTSUP)?;
        let ctx = Context::new()?;
        let api = ctx.api;
        let ext = Ext::load(api)?;
        // SAFETY: private current ES3 context; valid output pointer lengths and dimensions. On any error all GL
        // objects are scoped to ctx and are reclaimed when it is destroyed.
        unsafe {
            let mut rb_max = 0;
            let mut viewport = [0; 2];
            (api.glGetIntegerv)(0x84e8, &mut rb_max); // GL_MAX_RENDERBUFFER_SIZE
            (api.glGetIntegerv)(0x0d3a, viewport.as_mut_ptr()); // MAX_VIEWPORT_DIMS
            if packed.tex_width > rb_max
                || packed.tex_height > rb_max
                || packed.tex_width > viewport[0]
                || packed.tex_height > viewport[1]
            {
                return Err(-libc::ENOTSUP);
            }
            let program = (api.glCreateProgram)();
            if program == 0 {
                return Err(-libc::EIO);
            }
            for (kind, src) in
                [(0x8b31, &include_bytes!("private_gpu.vert")[..]), (0x8b30, &include_bytes!("private_gpu.frag")[..])]
            {
                let shader = (api.glCreateShader)(kind);
                if shader == 0 {
                    return Err(-libc::EIO);
                }
                let src_ptr = src.as_ptr().cast();
                (api.glShaderSource)(shader, 1, &src_ptr, &(src.len() as i32));
                (api.glCompileShader)(shader);
                let mut ok = 0;
                (api.glGetShaderiv)(shader, 0x8b81, &mut ok);
                if ok == 0 {
                    return Err(-libc::ENOTSUP);
                }
                (api.glAttachShader)(program, shader);
                (api.glDeleteShader)(shader);
            }
            (api.glLinkProgram)(program);
            let mut ok = 0;
            (api.glGetProgramiv)(program, 0x8b82, &mut ok);
            if ok == 0 {
                return Err(-libc::ENOTSUP);
            }
            (api.glUseProgram)(program);
            for (k, v) in [(c"camera", 0), (c"frame_height", packed.height)] {
                let location = (api.glGetUniformLocation)(program, k.as_ptr());
                if location < 0 {
                    return Err(-libc::EIO);
                }
                (api.glUniform1i)(location, v);
            }
            let loc = (api.glGetUniformLocation)(program, c"to_full601".as_ptr());
            if loc < 0 {
                return Err(-libc::EIO);
            }
            (api.glUniformMatrix4fv)(loc, 1, 0, matrix.as_ptr());
            // Delete after link/use: the current program persists until its context is gone.
            (api.glDeleteProgram)(program);
            let (mut attachment, mut framebuffer, mut texture) = (0, 0, 0);
            (api.glGenRenderbuffers)(1, &mut attachment);
            (api.glBindRenderbuffer)(GL_RENDERBUFFER, attachment);
            (api.glRenderbufferStorage)(GL_RENDERBUFFER, 0x8058, packed.tex_width, packed.tex_height); // RGBA8
            (api.glGenFramebuffers)(1, &mut framebuffer);
            (api.glBindFramebuffer)(GL_FRAMEBUFFER, framebuffer);
            (api.glFramebufferRenderbuffer)(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_RENDERBUFFER, attachment);
            if (api.glCheckFramebufferStatus)(GL_FRAMEBUFFER) != 0x8cd5 {
                return Err(-libc::ENOTSUP);
            }
            (api.glGenTextures)(1, &mut texture);
            (api.glBindTexture)(GL_EXTERNAL, texture);
            for (param, value) in [(0x2801, 0x2600), (0x2800, 0x2600), (0x2802, 0x812f), (0x2803, 0x812f)] {
                (api.glTexParameteri)(GL_EXTERNAL, param, value); // no mipmaps; sample nearest; clamp S/T
            }
            (api.glViewport)(0, 0, packed.tex_width, packed.tex_height);
            (api.glDisable)(0x0bd0); // GL_DITHER must be off: RGBA channels here are individual plane bytes.
            if texture == 0 || (api.glGetError)() != 0 {
                return Err(-libc::EIO);
            }
            Ok(Self { images: Vec::with_capacity(MAX_IMAGES), ctx, ext, packed, texture })
        }
    }

    /// Convert precisely this retained, HAL-returned buffer, after its producer release fence.
    /// No second raw-fd API: the HAL result decoder owns release-fence validation for both consumers.
    /// The caller must not publish output on Err or recycle an unsignalled producer buffer.
    ///
    /// # Safety
    /// `buffer` is live for the call and has been returned by the matching successful stream request.
    /// The HAL supplied no release fence, or its sync file completed successfully. A lost/invalid/error
    /// fence is not a completed fence. No producer may modify the buffer during readback.
    pub(super) unsafe fn read_nv12(&mut self, buffer: *mut AHardwareBuffer, out: &mut [u8]) -> Result<(), i32> {
        let buffer = NonNull::new(buffer).ok_or(-libc::EINVAL)?;
        let gl = self.ctx.api;
        // SAFETY: live AHB from caller, and owned context is confined to this thread.
        unsafe {
            if (gl.eglGetCurrentContext)() != self.ctx.context {
                return Err(-libc::EBUSY);
            }
            let mut desc = std::mem::MaybeUninit::uninit();
            AHardwareBuffer_describe(buffer.as_ptr(), desc.as_mut_ptr());
            let d: HardwareBufferDesc = desc.assume_init();
            if !self.packed.accepts(d.width, d.height, d.layers, d.usage, out.len()) {
                return Err(-libc::EINVAL);
            }
        }
        let image = if let Some(old) = self.images.iter().position(|x| x.buffer == buffer) {
            // LRU refresh; the cache cannot outgrow the fixed limit even if the HAL changes buffer pools.
            let img = self.images.remove(old);
            let handle = img.image;
            self.images.push(img);
            handle
        } else {
            // SAFETY: validated single sampleable AHB. The EGL driver must accept the actual allocator format
            // and usage. No assumption that vendor UBWC can be read as a linear buffer.
            unsafe {
                let cb = (self.ext.native)(buffer.as_ptr().cast());
                if cb.is_null() {
                    return Err(-libc::ENOTSUP);
                }
                let image = (self.ext.image)(
                    self.ctx.display,
                    null_mut(),
                    EGL_NATIVE_BUFFER_ANDROID,
                    cb,
                    [0x30d2, 1, EGL_NONE].as_ptr(),
                ); // IMAGE_PRESERVED
                if image.is_null() {
                    return Err(-libc::ENOTSUP);
                }
                AHardwareBuffer_acquire(buffer.as_ptr());
                if self.images.len() == MAX_IMAGES {
                    self.images.remove(0);
                }
                self.images.push(Imported { buffer, image, display: self.ctx.display, destroy: self.ext.destroy });
                image
            }
        };
        // SAFETY: private context/FBO, no pack buffer bound, default pack alignment=4 and exactly 4 bytes
        // per output texel. Caller gave exactly the computed destination size. ReadPixels returns synchronously;
        // finish on draw/read error before any caller can release/reuse a buffer we might have sampled.
        unsafe {
            (gl.glBindTexture)(GL_EXTERNAL, self.texture);
            (self.ext.bind)(GL_EXTERNAL, image);
            if (gl.glGetError)() != 0 {
                return Err(-libc::ENOTSUP);
            }
            (gl.glDrawArrays)(4, 0, 3); // GL_TRIANGLES
            if (gl.glGetError)() != 0 {
                (gl.glFinish)();
                return Err(-libc::ENOTSUP);
            }
            (gl.glReadPixels)(
                0,
                0,
                self.packed.tex_width,
                self.packed.tex_height,
                0x1908,
                0x1401,
                out.as_mut_ptr().cast::<c_void>(),
            );
            if (gl.glGetError)() != 0 {
                (gl.glFinish)();
                return Err(-libc::EIO);
            }
        }
        Ok(())
    }
}
