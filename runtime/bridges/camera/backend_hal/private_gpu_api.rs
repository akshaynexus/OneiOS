// SPDX-License-Identifier: MIT
//! Optional Android ABI imports. The static non-camera host must not acquire EGL link dependencies.
//! Types mirror the NDK's EGL 1.4/GLES 3 headers on Android.
use std::ffi::{c_char, c_void, CStr};
use std::ptr::NonNull;
use std::sync::OnceLock;
pub(super) type Handle = *mut c_void;

struct Lib(NonNull<c_void>);
impl Lib {
    fn open(name: &CStr) -> Result<Self, i32> {
        // SAFETY: static NDK SONAME, no untrusted search paths or supplied library names.
        NonNull::new(unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) })
            .map(Self)
            .ok_or(-libc::ENOTSUP)
    }
}
impl Drop for Lib {
    fn drop(&mut self) {
        // SAFETY: the reference from our dlopen was not transferred.
        unsafe { libc::dlclose(self.0.as_ptr()) };
    }
}

macro_rules! base_fns {
    ($( $lib:ident . $name:ident ($($arg:ty),*) $(-> $ret:ty)? ),* $(,)?) => {
        #[allow(non_snake_case)]
        pub(super) struct Api {
            $(pub(super) $name: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)*
        }
        impl Api {
            fn load() -> Result<Self, i32> {
                let libs = (Lib::open(c"libEGL.so")?, Lib::open(c"libGLESv3.so")?);
                struct Both<'a> { egl:&'a Lib, gl:&'a Lib }
                let l = Both {egl:&libs.0, gl:&libs.1};
                let api=Self {
                    $($name: {
                        // SAFETY: static symbol requested from its own NDK library, whose signature is listed below.
                        let p=unsafe {libc::dlsym(l.$lib.0.as_ptr(),concat!(stringify!($name),"\0").as_ptr().cast())};
                        if p.is_null() {return Err(-libc::ENOTSUP)}
                        // SAFETY: NDK ELF C ABI, only a non-null pointer to this exact symbol is converted.
                        unsafe { std::mem::transmute::<Handle, unsafe extern "C" fn($($arg),*) $(-> $ret)?>(p) }
                    },)*
                };
                // eglGetDisplay(EGL_DEFAULT_DISPLAY) is process-wide. Do not unload libraries or terminate
                // a display that may be in use by another subsystem; this is once per helper, not per frame.
                std::mem::forget(libs);
                Ok(api)
            }
            pub(super) fn get() -> Result<&'static Self, i32> {
                static API:OnceLock<Result<Api,i32>>=OnceLock::new();
                API.get_or_init(Self::load).as_ref().map_err(|e|*e)
            }
        }
    }
}
base_fns! {
    egl.eglGetDisplay(Handle)->Handle,
    egl.eglInitialize(Handle,*mut i32,*mut i32)->u32,
    egl.eglQueryString(Handle,i32)->*const c_char,
    egl.eglQueryAPI()->u32,
    egl.eglGetCurrentContext()->Handle,
    egl.eglChooseConfig(Handle,*const i32,*mut Handle,i32,*mut i32)->u32,
    egl.eglCreateContext(Handle,Handle,Handle,*const i32)->Handle,
    egl.eglCreatePbufferSurface(Handle,Handle,*const i32)->Handle,
    egl.eglMakeCurrent(Handle,Handle,Handle,Handle)->u32,
    egl.eglDestroySurface(Handle,Handle)->u32,
    egl.eglDestroyContext(Handle,Handle)->u32,
    egl.eglGetProcAddress(*const c_char)->Handle,
    gl.glGetIntegerv(u32,*mut i32),
    gl.glGetStringi(u32,u32)->*const u8,
    gl.glGetError()->u32,
    gl.glDisable(u32),
    gl.glCreateShader(u32)->u32,
    gl.glShaderSource(u32,i32,*const *const c_char,*const i32),
    gl.glCompileShader(u32),
    gl.glGetShaderiv(u32,u32,*mut i32),
    gl.glDeleteShader(u32),
    gl.glCreateProgram()->u32,
    gl.glAttachShader(u32,u32),
    gl.glLinkProgram(u32),
    gl.glGetProgramiv(u32,u32,*mut i32),
    gl.glDeleteProgram(u32),
    gl.glUseProgram(u32),
    gl.glGetUniformLocation(u32,*const c_char)->i32,
    gl.glUniform1i(i32,i32),
    gl.glUniformMatrix4fv(i32,i32,u8,*const f32),
    gl.glGenRenderbuffers(i32,*mut u32),
    gl.glBindRenderbuffer(u32,u32),
    gl.glRenderbufferStorage(u32,u32,i32,i32),
    gl.glGenFramebuffers(i32,*mut u32),
    gl.glBindFramebuffer(u32,u32),
    gl.glFramebufferRenderbuffer(u32,u32,u32,u32),
    gl.glCheckFramebufferStatus(u32)->u32,
    gl.glGenTextures(i32,*mut u32),
    gl.glBindTexture(u32,u32),
    gl.glTexParameteri(u32,u32,i32),
    gl.glViewport(i32,i32,i32,i32),
    gl.glDrawArrays(u32,i32,i32),
    gl.glReadPixels(i32,i32,i32,i32,u32,u32,*mut c_void),
    gl.glFinish(),
}

#[allow(non_snake_case)]
pub(super) struct Ext {
    pub(super) native: unsafe extern "C" fn(*const c_void) -> Handle,
    pub(super) image: unsafe extern "C" fn(Handle, Handle, u32, Handle, *const i32) -> Handle,
    pub(super) destroy: unsafe extern "C" fn(Handle, Handle) -> u32,
    pub(super) bind: unsafe extern "C" fn(u32, Handle),
}
impl Ext {
    pub(super) fn load(api: &Api) -> Result<Self, i32> {
        macro_rules! get {
            ($name:literal, $ty:ty) => {{
                // SAFETY: get the named extension after validating extension support in the live context.
                let p = unsafe { (api.eglGetProcAddress)(concat!($name, "\0").as_ptr().cast()) };
                if p.is_null() {
                    return Err(-libc::ENOTSUP);
                }
                // SAFETY: extension entry point of exact NDK type, validated non-null.
                unsafe { std::mem::transmute::<Handle, $ty>(p) }
            }};
        }
        Ok(Self {
            native: get!("eglGetNativeClientBufferANDROID", unsafe extern "C" fn(*const c_void) -> Handle),
            image: get!("eglCreateImageKHR", unsafe extern "C" fn(Handle, Handle, u32, Handle, *const i32) -> Handle),
            destroy: get!("eglDestroyImageKHR", unsafe extern "C" fn(Handle, Handle) -> u32),
            bind: get!("glEGLImageTargetTexture2DOES", unsafe extern "C" fn(u32, Handle)),
        })
    }
}
