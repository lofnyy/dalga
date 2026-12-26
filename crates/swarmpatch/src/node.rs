//! Node.js and Electron: the same library can also be loaded as an add-on with `process.dlopen`. Node's
//! functions are looked up at run time in the program that loads it, so the other languages don't get any
//! extra dependency. It exports a single function, `swarmpatch(name, ...texts)`; the convenient version
//! is in `bindings/node/swarmpatch.js`.
use std::{ffi::{c_char, c_int, c_void, CStr}, panic::{catch_unwind, AssertUnwindSafe}, path::Path, ptr::{null, null_mut}};

type Ptr = *mut c_void;
type Callback = unsafe extern "C" fn(Ptr, Ptr) -> Ptr;
type CreateFunction = unsafe extern "C" fn(Ptr, *const c_char, usize, Callback, Ptr, *mut Ptr) -> c_int;
type GetCbInfo = unsafe extern "C" fn(Ptr, Ptr, *mut usize, *mut Ptr, *mut Ptr, *mut Ptr) -> c_int;
type GetString = unsafe extern "C" fn(Ptr, Ptr, *mut c_char, usize, *mut usize) -> c_int;
type CreateString = unsafe extern "C" fn(Ptr, *const c_char, usize, *mut Ptr) -> c_int;

#[cfg(windows)]
unsafe fn find(name: &CStr) -> Option<Ptr> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    let node = crate::host::wide("node.dll");
    [null(), node.as_ptr()].into_iter().map(|m| GetModuleHandleW(m)).filter(|h| !h.is_null())
        .find_map(|h| GetProcAddress(h, name.as_ptr().cast())).map(|f| f as Ptr)
}

#[cfg(unix)]
unsafe fn find(name: &CStr) -> Option<Ptr> {
    let p = libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr());
    (!p.is_null()).then_some(p)
}

/// `T` must be the type of the Node function called `name`.
unsafe fn node<T>(name: &CStr) -> Option<T> { find(name).map(|p| std::mem::transmute_copy::<Ptr, T>(&p)) }

fn run(name: &str, a: &[String]) -> Option<String> {
    let arg = |n: usize| a.get(n).map(|s| s.as_str());
    let yes = |b: bool| b.then(String::new);
    match name {
        "start" => return yes(crate::start(arg(0)?, arg(1)?, arg(2)?, arg(3).map(Path::new)).is_ok()),
        "status" => return serde_json::to_string(&crate::status()).ok(),
        "notice" => return crate::notice().map(|s| s.into()),
        "ready" => return yes(crate::ready()),
        "restart" => return yes(crate::restart()),
        "set_sharing" => crate::set_sharing(arg(0)? == "1"),
        "set_upload_limit" => crate::set_upload_limit(arg(0)?.parse().ok()?),
        "stop" => crate::stop(),
        _ => {}
    }
    None
}

unsafe extern "C" fn call(env: Ptr, info: Ptr) -> Ptr {
    let f = || -> Option<Ptr> {
        let (mut argc, mut argv) = (5, [null_mut(); 5]);
        if node::<GetCbInfo>(c"napi_get_cb_info")?(env, info, &mut argc, argv.as_mut_ptr(), null_mut(), null_mut()) != 0 { return None }
        let get = node::<GetString>(c"napi_get_value_string_utf8")?;
        let mut all = vec![];
        for v in &argv[..argc.min(5)] {
            let mut n = 0;
            if get(env, *v, null_mut(), 0, &mut n) != 0 { break }
            let mut buf = vec![0u8; n + 1];
            if get(env, *v, buf.as_mut_ptr().cast(), n + 1, &mut n) != 0 { break }
            buf.truncate(n);
            all.push(String::from_utf8(buf).ok()?);
        }
        let (name, rest) = all.split_first()?;
        let (text, mut out) = (run(name, rest)?, null_mut());
        node::<CreateString>(c"napi_create_string_utf8")?(env, text.as_ptr().cast(), text.len(), &mut out);
        Some(out)
    };
    // An empty return value becomes `undefined` in JavaScript.
    catch_unwind(AssertUnwindSafe(f)).ok().flatten().unwrap_or(null_mut())
}

/// The entry point that Node calls after loading the add-on. Programs don't call this.
///
/// # Safety
/// May only be called by Node.
#[no_mangle]
pub unsafe extern "C" fn napi_register_module_v1(env: Ptr, exports: Ptr) -> Ptr {
    let mut f = null_mut();
    match node::<CreateFunction>(c"napi_create_function") {
        Some(create) if create(env, null(), 0, call, null_mut(), &mut f) == 0 => f,
        _ => exports,
    }
}
