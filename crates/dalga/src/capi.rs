//! C arayüzü: her dil kütüphaneyi bununla kullanır. Hiçbir çağrı, içinde çalıştığı
//! programı bir hata yüzünden düşürmez.
use std::{cell::RefCell, ffi::{c_char, c_int, CStr, CString}, panic::{catch_unwind, AssertUnwindSafe}, path::Path};

thread_local!(static TEXT: RefCell<CString> = RefCell::default());

fn safe<T>(other: T, f: impl FnOnce() -> T) -> T { catch_unwind(AssertUnwindSafe(f)).unwrap_or(other) }

unsafe fn text<'a>(p: *const c_char) -> Option<&'a str> {
    if p.is_null() { None } else { CStr::from_ptr(p).to_str().ok() }
}

/// Metni, aynı iş parçacığından gelecek sonraki çağrıya kadar yaşatır.
fn give(s: impl Into<Vec<u8>>) -> *const c_char {
    TEXT.with(|t| {
        *t.borrow_mut() = CString::new(s).unwrap_or_default();
        t.borrow().as_ptr()
    })
}

/// # Safety
/// Metinler sonu sıfırlı UTF-8 olmalı; `klasor` NULL olabilir.
#[no_mangle]
pub unsafe extern "C" fn dalga_baslat(uygulama: *const c_char, sunucu: *const c_char, anahtar: *const c_char, klasor: *const c_char) -> c_int {
    safe(0, || match (text(uygulama), text(sunucu), text(anahtar)) {
        (Some(u), Some(s), Some(a)) => crate::baslat(u, s, a, text(klasor).map(Path::new)).is_ok() as c_int,
        _ => 0,
    })
}

#[no_mangle]
pub extern "C" fn dalga_durum() -> *const c_char {
    safe(c"{}".as_ptr(), || give(serde_json::to_string(&crate::durum()).unwrap_or_else(|_| "{}".into())))
}

#[no_mangle]
pub extern "C" fn dalga_hazir() -> c_int { safe(0, || crate::hazir() as c_int) }

#[no_mangle]
pub extern "C" fn dalga_bildirim() -> *const c_char {
    safe(std::ptr::null(), || crate::bildirim().map_or(std::ptr::null(), give))
}

#[no_mangle]
pub extern "C" fn dalga_paylasim(acik: c_int) { safe((), || crate::paylasim(acik != 0)) }

#[no_mangle]
pub extern "C" fn dalga_yukleme_siniri(kib: c_int) { safe((), || crate::yukleme_siniri(kib.max(0) as u64)) }

/// # Safety
/// Metinler sonu sıfırlı UTF-8 olmalı.
#[no_mangle]
pub unsafe extern "C" fn dalga_yeniden_acma_komutu(program: *const c_char, komut: *const c_char) {
    safe((), || if let (Some(p), Some(k)) = (text(program), text(komut)) { crate::host::set_command(p.into(), k.into()) })
}

#[no_mangle]
pub extern "C" fn dalga_yeniden_baslat() -> c_int { safe(0, || crate::yeniden_baslat() as c_int) }

#[no_mangle]
pub extern "C" fn dalga_kapat() { safe((), crate::kapat) }
