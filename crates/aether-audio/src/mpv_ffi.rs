use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_double, c_int, c_void};
use std::ptr;

use anyhow::{bail, Result};

#[repr(C)]
pub struct MpvHandle {
    _private: [u8; 0],
}

pub const MPV_FORMAT_NONE: c_int = 0;
pub const MPV_FORMAT_STRING: c_int = 1;
pub const MPV_FORMAT_FLAG: c_int = 3;
pub const MPV_FORMAT_INT64: c_int = 4;
pub const MPV_FORMAT_DOUBLE: c_int = 5;

pub const MPV_EVENT_NONE: c_int = 0;
pub const MPV_EVENT_SHUTDOWN: c_int = 1;
pub const MPV_EVENT_START_FILE: c_int = 6;
pub const MPV_EVENT_END_FILE: c_int = 7;
pub const MPV_EVENT_FILE_LOADED: c_int = 8;
pub const MPV_EVENT_SEEK: c_int = 20;
pub const MPV_EVENT_PLAYBACK_RESTART: c_int = 21;
pub const MPV_EVENT_PROPERTY_CHANGE: c_int = 22;

pub const MPV_END_FILE_REASON_EOF: c_int = 0;
pub const MPV_END_FILE_REASON_STOP: c_int = 2;
pub const MPV_END_FILE_REASON_QUIT: c_int = 3;
pub const MPV_END_FILE_REASON_ERROR: c_int = 4;

#[repr(C)]
pub struct MpvEvent {
    pub event_id: c_int,
    pub error: c_int,
    pub reply_userdata: u64,
    pub data: *mut c_void,
}

#[repr(C)]
pub struct MpvEventProperty {
    pub name: *const c_char,
    pub format: c_int,
    pub data: *mut c_void,
}

#[repr(C)]
pub struct MpvEventEndFile {
    pub reason: c_int,
    pub error: c_int,
    pub playlist_entry_id: i64,
    pub playlist_insert_id: i64,
    pub playlist_insert_num_entries: c_int,
}

#[link(name = "mpv")]
extern "C" {
    fn mpv_create() -> *mut MpvHandle;
    fn mpv_initialize(ctx: *mut MpvHandle) -> c_int;
    fn mpv_terminate_destroy(ctx: *mut MpvHandle);
    fn mpv_set_option_string(ctx: *mut MpvHandle, name: *const c_char, data: *const c_char) -> c_int;
    fn mpv_command(ctx: *mut MpvHandle, args: *const *const c_char) -> c_int;
    fn mpv_set_property(
        ctx: *mut MpvHandle,
        name: *const c_char,
        format: c_int,
        data: *mut c_void,
    ) -> c_int;
    fn mpv_set_property_string(
        ctx: *mut MpvHandle,
        name: *const c_char,
        data: *const c_char,
    ) -> c_int;
    fn mpv_get_property(
        ctx: *mut MpvHandle,
        name: *const c_char,
        format: c_int,
        data: *mut c_void,
    ) -> c_int;
    fn mpv_observe_property(
        ctx: *mut MpvHandle,
        reply_userdata: u64,
        name: *const c_char,
        format: c_int,
    ) -> c_int;
    fn mpv_wait_event(ctx: *mut MpvHandle, timeout: c_double) -> *mut MpvEvent;
    fn mpv_wakeup(ctx: *mut MpvHandle);
    #[allow(dead_code)]
    fn mpv_free(data: *mut c_void);
    fn mpv_error_string(error: c_int) -> *const c_char;
}

fn check_mpv_err(code: c_int, context: &str) -> Result<()> {
    if code >= 0 {
        return Ok(());
    }
    let msg = unsafe {
        let ptr = mpv_error_string(code);
        if ptr.is_null() {
            "unknown mpv error".to_string()
        } else {
            CStr::from_ptr(ptr).to_string_lossy().into_owned()
        }
    };
    bail!("{context}: {msg} ({code})")
}

/// Thread-safe handle to send wakeups to a running `MpvInstance`.
#[derive(Clone, Copy)]
pub struct MpvWakeupHandle {
    ptr: *mut MpvHandle,
}

// `mpv_wakeup` is explicitly documented as thread-safe in libmpv.
unsafe impl Send for MpvWakeupHandle {}
unsafe impl Sync for MpvWakeupHandle {}

impl MpvWakeupHandle {
    pub fn wakeup(&self) {
        if !self.ptr.is_null() {
            unsafe { mpv_wakeup(self.ptr) };
        }
    }
}

/// Owned `libmpv` client handle.
pub struct MpvInstance {
    ptr: *mut MpvHandle,
}

impl MpvInstance {
    /// Creates an uninitialized mpv handle after ensuring `LC_NUMERIC` is `"C"`.
    pub fn create() -> Result<Self> {
        unsafe {
            libc::setlocale(libc::LC_NUMERIC, b"C\0".as_ptr() as *const c_char);
            let ptr = mpv_create();
            if ptr.is_null() {
                bail!("mpv_create() returned NULL (verify LC_NUMERIC=C and libmpv installation)");
            }
            Ok(Self { ptr })
        }
    }

    pub fn wakeup_handle(&self) -> MpvWakeupHandle {
        MpvWakeupHandle { ptr: self.ptr }
    }

    pub fn set_option_string(&self, name: &str, value: &str) -> Result<()> {
        let c_name = CString::new(name)?;
        let c_val = CString::new(value)?;
        let rc = unsafe { mpv_set_option_string(self.ptr, c_name.as_ptr(), c_val.as_ptr()) };
        check_mpv_err(rc, &format!("mpv_set_option_string({name})"))
    }

    pub fn initialize(&self) -> Result<()> {
        let rc = unsafe { mpv_initialize(self.ptr) };
        check_mpv_err(rc, "mpv_initialize")
    }

    pub fn observe_property(&self, userdata: u64, name: &str, format: c_int) -> Result<()> {
        let c_name = CString::new(name)?;
        let rc = unsafe { mpv_observe_property(self.ptr, userdata, c_name.as_ptr(), format) };
        check_mpv_err(rc, &format!("mpv_observe_property({name})"))
    }

    pub fn command(&self, args: &[&str]) -> Result<()> {
        let c_args: Vec<CString> = args
            .iter()
            .map(|s| CString::new(*s))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let mut ptrs: Vec<*const c_char> = c_args.iter().map(|s| s.as_ptr()).collect();
        ptrs.push(ptr::null());
        let rc = unsafe { mpv_command(self.ptr, ptrs.as_ptr()) };
        check_mpv_err(rc, &format!("mpv_command({args:?})"))
    }

    pub fn set_property_string(&self, name: &str, value: &str) -> Result<()> {
        let c_name = CString::new(name)?;
        let c_val = CString::new(value)?;
        let rc = unsafe { mpv_set_property_string(self.ptr, c_name.as_ptr(), c_val.as_ptr()) };
        check_mpv_err(rc, &format!("mpv_set_property_string({name})"))
    }

    pub fn set_property_double(&self, name: &str, mut value: f64) -> Result<()> {
        let c_name = CString::new(name)?;
        let rc = unsafe {
            mpv_set_property(
                self.ptr,
                c_name.as_ptr(),
                MPV_FORMAT_DOUBLE,
                (&mut value as *mut f64).cast::<c_void>(),
            )
        };
        check_mpv_err(rc, &format!("mpv_set_property_double({name})"))
    }

    pub fn set_property_flag(&self, name: &str, value: bool) -> Result<()> {
        let c_name = CString::new(name)?;
        let mut flag: c_int = if value { 1 } else { 0 };
        let rc = unsafe {
            mpv_set_property(
                self.ptr,
                c_name.as_ptr(),
                MPV_FORMAT_FLAG,
                (&mut flag as *mut c_int).cast::<c_void>(),
            )
        };
        check_mpv_err(rc, &format!("mpv_set_property_flag({name})"))
    }

    pub fn get_property_flag(&self, name: &str) -> Result<bool> {
        let c_name = CString::new(name)?;
        let mut flag: c_int = 0;
        let rc = unsafe {
            mpv_get_property(
                self.ptr,
                c_name.as_ptr(),
                MPV_FORMAT_FLAG,
                (&mut flag as *mut c_int).cast::<c_void>(),
            )
        };
        check_mpv_err(rc, &format!("mpv_get_property_flag({name})"))?;
        Ok(flag != 0)
    }

    /// Waits for the next libmpv event; timeout `< 0.0` blocks until an event or `mpv_wakeup`.
    pub fn wait_event(&self, timeout_secs: f64) -> &MpvEvent {
        unsafe {
            let ptr = mpv_wait_event(self.ptr, timeout_secs);
            &*ptr
        }
    }
}

impl Drop for MpvInstance {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe {
                mpv_terminate_destroy(self.ptr);
            }
            self.ptr = ptr::null_mut();
        }
    }
}
