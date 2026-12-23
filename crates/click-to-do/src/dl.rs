//! System libraries opened at run time, so the overlay also works (without that feature) when one is not installed.

use std::ffi::{CStr, CString, c_void};

pub struct Lib(*mut c_void);
// SAFETY: a dlopen handle may be used from any thread.
unsafe impl Send for Lib {}
unsafe impl Sync for Lib {}

impl Lib {
    pub fn open(name: &str) -> Result<Lib, String> {
        let c = CString::new(name).map_err(|e| e.to_string())?;
        // SAFETY: `c` is a valid string; the libraries named here have no harmful constructors.
        let h = unsafe { libc::dlopen(c.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        if h.is_null() {
            return Err(format!("{name} is not installed"));
        }
        Ok(Lib(h))
    }

    /// # Safety
    /// `T` must be the function pointer type of `name` in this library.
    pub unsafe fn get<T: Copy>(&self, name: &CStr) -> Result<T, String> {
        assert_eq!(size_of::<T>(), size_of::<*mut c_void>());
        // SAFETY: the handle is open for the life of the process.
        let p = unsafe { libc::dlsym(self.0, name.as_ptr()) };
        if p.is_null() {
            return Err(format!("{} is missing", name.to_string_lossy()));
        }
        // SAFETY: not null, a pointer in size, and of type `T` by the caller's promise.
        Ok(unsafe { std::mem::transmute_copy(&p) })
    }
}
