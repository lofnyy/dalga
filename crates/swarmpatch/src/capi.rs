//! The C interface, through which every language uses the library. No call ever brings down the
//! program that it runs in because of an error.
use std::{cell::RefCell, ffi::{c_char, c_int, CStr, CString}, panic::{catch_unwind, AssertUnwindSafe}, path::Path};

thread_local!(static TEXT: RefCell<CString> = RefCell::default());

fn safe<T>(other: T, f: impl FnOnce() -> T) -> T { catch_unwind(AssertUnwindSafe(f)).unwrap_or(other) }

unsafe fn text<'a>(p: *const c_char) -> Option<&'a str> {
    if p.is_null() { None } else { CStr::from_ptr(p).to_str().ok() }
}

/// Keeps the text alive until the next call from the same thread.
fn give(s: impl Into<Vec<u8>>) -> *const c_char {
    TEXT.with(|t| {
        *t.borrow_mut() = CString::new(s).unwrap_or_default();
        t.borrow().as_ptr()
    })
}

/// # Safety
/// The texts must be null-terminated UTF-8; `dir` may be NULL.
#[no_mangle]
pub unsafe extern "C" fn swarmpatch_start(app: *const c_char, server: *const c_char, public_key: *const c_char, dir: *const c_char) -> c_int {
    safe(0, || match (text(app), text(server), text(public_key)) {
        (Some(a), Some(s), Some(k)) => crate::start(a, s, k, text(dir).map(Path::new)).is_ok() as c_int,
        _ => 0,
    })
}

#[no_mangle]
pub extern "C" fn swarmpatch_status() -> *const c_char {
    safe(c"{}".as_ptr(), || give(serde_json::to_string(&crate::status()).unwrap_or_else(|_| "{}".into())))
}

#[no_mangle]
pub extern "C" fn swarmpatch_ready() -> c_int { safe(0, || crate::ready() as c_int) }

#[no_mangle]
pub extern "C" fn swarmpatch_notice() -> *const c_char {
    safe(std::ptr::null(), || crate::notice().map_or(std::ptr::null(), give))
}

#[no_mangle]
pub extern "C" fn swarmpatch_set_sharing(on: c_int) { safe((), || crate::set_sharing(on != 0)) }

#[no_mangle]
pub extern "C" fn swarmpatch_set_upload_limit(kib: c_int) { safe((), || crate::set_upload_limit(kib.max(0) as u64)) }

/// # Safety
/// The texts must be null-terminated UTF-8.
#[no_mangle]
pub unsafe extern "C" fn swarmpatch_set_restart_command(program: *const c_char, command: *const c_char) {
    safe((), || if let (Some(p), Some(c)) = (text(program), text(command)) { crate::host::set_command(p.into(), c.into()) })
}

#[no_mangle]
pub extern "C" fn swarmpatch_restart() -> c_int { safe(0, || crate::restart() as c_int) }

#[no_mangle]
pub extern "C" fn swarmpatch_stop() { safe((), crate::stop) }
