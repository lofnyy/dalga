#![cfg_attr(windows, windows_subsystem = "windows")]
//! The real program that `tests/program.rs` opens and closes. If the swarmpatch library is next to
//! it, uses that through the C interface; otherwise uses the one that is compiled in.
//!   test_program <log> restart|close|crash ...
//!   test_program <log> watch <seconds>   fetches the notice and logs the status; once the update is
//!                                        there, keeps sharing for that long (e2e/player.sh)
use std::{ffi::{c_char, c_int, c_void, CStr, CString}, fs, io::Write, path::PathBuf, time::{Duration, Instant}};

type Start = unsafe extern "C" fn(*const c_char, *const c_char, *const c_char, *const c_char) -> c_int;
type Int = unsafe extern "C" fn() -> c_int;
type Text = unsafe extern "C" fn() -> *const c_char;
type Void = unsafe extern "C" fn();
type Limit = unsafe extern "C" fn(c_int);

enum Api { Dll(*mut c_void), Static }

#[cfg(windows)]
unsafe fn load(p: &std::path::Path) -> *mut c_void {
    let w: Vec<u16> = std::os::windows::ffi::OsStrExt::encode_wide(p.as_os_str()).chain([0]).collect();
    windows_sys::Win32::System::LibraryLoader::LoadLibraryW(w.as_ptr())
}
#[cfg(windows)]
unsafe fn find(h: *mut c_void, name: &CStr) -> *const c_void {
    std::mem::transmute(windows_sys::Win32::System::LibraryLoader::GetProcAddress(h, name.as_ptr().cast()))
}
#[cfg(unix)]
unsafe fn load(p: &std::path::Path) -> *mut c_void {
    libc::dlopen(CString::new(p.to_str().unwrap()).unwrap().as_ptr(), libc::RTLD_NOW)
}
#[cfg(unix)]
unsafe fn find(h: *mut c_void, name: &CStr) -> *const c_void { libc::dlsym(h, name.as_ptr()) }

macro_rules! sym { ($h:expr, $t:ty, $n:literal) => { std::mem::transmute::<*const c_void, $t>({ let p = find($h, $n); assert!(!p.is_null()); p }) } }

impl Api {
    fn start(&self, app: &str, url: &str, key: &str) -> bool {
        let c = |s: &str| CString::new(s).unwrap();
        match self {
            Api::Dll(h) => unsafe { sym!(*h, Start, c"swarmpatch_start")(c(app).as_ptr(), c(url).as_ptr(), c(key).as_ptr(), std::ptr::null()) != 0 },
            Api::Static => swarmpatch::start(app, url, key, None).is_ok(),
        }
    }
    fn ready(&self) -> bool { match self { Api::Dll(h) => unsafe { sym!(*h, Int, c"swarmpatch_ready")() != 0 }, _ => swarmpatch::ready() } }
    fn restart(&self) -> bool { match self { Api::Dll(h) => unsafe { sym!(*h, Int, c"swarmpatch_restart")() != 0 }, _ => swarmpatch::restart() } }
    fn notice(&self) -> bool { match self { Api::Dll(h) => unsafe { !sym!(*h, Text, c"swarmpatch_notice")().is_null() }, _ => swarmpatch::notice().is_some() } }
    fn unlimited(&self) { match self { Api::Dll(h) => unsafe { sym!(*h, Limit, c"swarmpatch_set_upload_limit")(0) }, _ => swarmpatch::set_upload_limit(0) } }
    fn close(&self) { match self { Api::Dll(h) => unsafe { sym!(*h, Void, c"swarmpatch_stop")() }, _ => swarmpatch::stop() } }
    fn status(&self) -> String {
        match self {
            Api::Dll(h) => unsafe { CStr::from_ptr(sym!(*h, Text, c"swarmpatch_status")()).to_str().unwrap().into() },
            _ => serde_json::to_string(&swarmpatch::status()).unwrap(),
        }
    }
}

fn main() {
    let dir: PathBuf = std::env::current_exe().unwrap().parent().unwrap().into();
    // The address and the key come with the version here; a real program has them in its code.
    let cfg = fs::read_to_string(dir.join("config.txt")).unwrap();
    let (url, key) = cfg.trim().split_once(' ').unwrap();
    let lib = dir.join(if cfg!(windows) { "swarmpatch.dll" } else if cfg!(target_vendor = "apple") { "libswarmpatch.dylib" } else { "libswarmpatch.so" });
    let api = if lib.exists() { let h = unsafe { load(&lib) }; assert!(!h.is_null(), "couldn't load the library"); Api::Dll(h) } else { Api::Static };
    let ok = api.start("game", url, key);

    let args: Vec<String> = std::env::args().skip(1).collect();
    let version = fs::read_to_string(dir.join("version.txt")).unwrap();
    let mut log = fs::File::options().create(true).append(true).open(&args[0]).unwrap();
    writeln!(log, "version={version} running={ok} dll={} arg={:?} cwd={}", matches!(api, Api::Dll(_)), &args[1..],
        std::env::current_dir().unwrap().file_name().unwrap().to_string_lossy()).unwrap();
    if args[1] == "watch" { return watch(&api, &version, args[2].parse().unwrap(), log) }
    if version == "2" { api.close(); return }

    // Game engines keep their data file open; Windows doesn't allow such a file to be replaced.
    #[cfg(windows)]
    let _data = std::os::windows::fs::OpenOptionsExt::share_mode(fs::File::options().read(true), 1).open(dir.join("data.bin")).unwrap();
    let t = Instant::now();
    while !api.ready() {
        if t.elapsed().as_secs() > 30 { writeln!(log, "timed out {}", api.status()).unwrap(); std::process::exit(3) }
        std::thread::sleep(Duration::from_millis(50));
    }
    match &*args[1] {
        "restart" => assert!(api.restart()),
        "close" => {}
        _ => std::process::exit(5), // dies without calling stop
    }
    api.close();
}

fn watch(api: &Api, version: &str, secs: u64, mut log: fs::File) {
    writeln!(log, "notice={}", api.notice()).unwrap();
    api.unlimited();
    let (t, mut last, mut left) = (Instant::now(), String::new(), if version == "1" { u64::MAX } else { secs });
    let mut since = Instant::now();
    while since.elapsed().as_secs() < left && t.elapsed().as_secs() < 900 {
        let s = api.status();
        if s != last { writeln!(log, "{:.1} {s}", t.elapsed().as_secs_f64()).unwrap(); last = s }
        if left == u64::MAX && api.ready() { (left, since) = (secs, Instant::now()) }
        std::thread::sleep(Duration::from_millis(500));
    }
    if version == "1" { assert!(api.restart(), "the update didn't arrive") } else { writeln!(log, "done").unwrap() }
    api.close();
}
