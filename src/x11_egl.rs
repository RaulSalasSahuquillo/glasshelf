//! Minimal dynamic `libX11.so.6` wrapper used solely to obtain an Xlib `Display*`
//! for `libEGL` on X11, avoiding any compile-time dependency on `libx11-dev` headers.
use anyhow::{anyhow, Result};
use libloading::{Library, Symbol};
use std::ffi::{c_char, c_int, c_void};

type XOpenDisplayFn = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type XCloseDisplayFn = unsafe extern "C" fn(*mut c_void) -> c_int;

pub struct XlibDisplay {
    _lib: Library,
    dpy: *mut c_void,
    close_fn: XCloseDisplayFn,
}

impl XlibDisplay {
    /// Loads `libX11.so.6` (or `libX11.so`) at runtime and calls `XOpenDisplay(NULL)`.
    pub fn open() -> Result<Self> {
        let lib = unsafe { Library::new("libX11.so.6").or_else(|_| Library::new("libX11.so")) }
            .map_err(|e| anyhow!("could not load libX11.so.6: {e}"))?;

        let open_fn: Symbol<XOpenDisplayFn> =
            unsafe { lib.get(b"XOpenDisplay\0") }.map_err(|e| anyhow!("missing XOpenDisplay in libX11: {e}"))?;
        let close_fn: XCloseDisplayFn = unsafe {
            let sym: Symbol<XCloseDisplayFn> = lib
                .get(b"XCloseDisplay\0")
                .map_err(|e| anyhow!("missing XCloseDisplay in libX11: {e}"))?;
            *sym
        };

        let dpy = unsafe { open_fn(std::ptr::null()) };
        if dpy.is_null() {
            return Err(anyhow!("XOpenDisplay(NULL) returned null"));
        }

        Ok(XlibDisplay {
            _lib: lib,
            dpy,
            close_fn,
        })
    }

    pub fn as_ptr(&self) -> *mut c_void {
        self.dpy
    }
}

impl Drop for XlibDisplay {
    fn drop(&mut self) {
        if !self.dpy.is_null() {
            unsafe {
                (self.close_fn)(self.dpy);
            }
            self.dpy = std::ptr::null_mut();
        }
    }
}
