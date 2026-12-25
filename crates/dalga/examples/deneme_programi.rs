#![cfg_attr(windows, windows_subsystem = "windows")]
//! `tests/program.rs`'nin açıp kapattığı gerçek program. Yanında dalga kütüphanesi varsa C
//! arayüzünden onu, yoksa içine gömülü olanı kullanır.
//!   deneme_programi <günlük> yeniden|kapan|cok ...
//!   deneme_programi <günlük> izle <saniye>   bildirimi görür, durumu yazar, inince o kadar
//!                                            saniye daha paylaşır (deneme/oyuncu.sh)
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
            Api::Dll(h) => unsafe { sym!(*h, Start, c"dalga_baslat")(c(app).as_ptr(), c(url).as_ptr(), c(key).as_ptr(), std::ptr::null()) != 0 },
            Api::Static => dalga::baslat(app, url, key, None).is_ok(),
        }
    }
    fn ready(&self) -> bool { match self { Api::Dll(h) => unsafe { sym!(*h, Int, c"dalga_hazir")() != 0 }, _ => dalga::hazir() } }
    fn restart(&self) -> bool { match self { Api::Dll(h) => unsafe { sym!(*h, Int, c"dalga_yeniden_baslat")() != 0 }, _ => dalga::yeniden_baslat() } }
    fn notice(&self) -> bool { match self { Api::Dll(h) => unsafe { !sym!(*h, Text, c"dalga_bildirim")().is_null() }, _ => dalga::bildirim().is_some() } }
    fn unlimited(&self) { match self { Api::Dll(h) => unsafe { sym!(*h, Limit, c"dalga_yukleme_siniri")(0) }, _ => dalga::yukleme_siniri(0) } }
    fn close(&self) { match self { Api::Dll(h) => unsafe { sym!(*h, Void, c"dalga_kapat")() }, _ => dalga::kapat() } }
    fn status(&self) -> String {
        match self {
            Api::Dll(h) => unsafe { CStr::from_ptr(sym!(*h, Text, c"dalga_durum")()).to_str().unwrap().into() },
            _ => serde_json::to_string(&dalga::durum()).unwrap(),
        }
    }
}

fn main() {
    let dir: PathBuf = std::env::current_exe().unwrap().parent().unwrap().into();
    // Sürümle birlikte gelen adres ve anahtar; gerçek programda koda yazılır.
    let cfg = fs::read_to_string(dir.join("ayar.txt")).unwrap();
    let (url, key) = cfg.trim().split_once(' ').unwrap();
    let lib = dir.join(if cfg!(windows) { "dalga.dll" } else if cfg!(target_vendor = "apple") { "libdalga.dylib" } else { "libdalga.so" });
    let api = if lib.exists() { let h = unsafe { load(&lib) }; assert!(!h.is_null(), "kütüphane yüklenemedi"); Api::Dll(h) } else { Api::Static };
    let ok = api.start("oyun", url, key);

    let args: Vec<String> = std::env::args().skip(1).collect();
    let version = fs::read_to_string(dir.join("surum.txt")).unwrap();
    let mut log = fs::File::options().create(true).append(true).open(&args[0]).unwrap();
    writeln!(log, "surum={version} calisiyor={ok} dll={} arg={:?} cwd={}", matches!(api, Api::Dll(_)), &args[1..],
        std::env::current_dir().unwrap().file_name().unwrap().to_string_lossy()).unwrap();
    if args[1] == "izle" { return watch(&api, &version, args[2].parse().unwrap(), log) }
    if version == "2" { api.close(); return }

    // Oyun motorları veri dosyasını açık tutar; Windows bunu değiştirmeye izin vermez.
    #[cfg(windows)]
    let _data = std::os::windows::fs::OpenOptionsExt::share_mode(fs::File::options().read(true), 1).open(dir.join("veri.bin")).unwrap();
    let t = Instant::now();
    while !api.ready() {
        if t.elapsed().as_secs() > 30 { writeln!(log, "zaman aşımı {}", api.status()).unwrap(); std::process::exit(3) }
        std::thread::sleep(Duration::from_millis(50));
    }
    match &*args[1] {
        "yeniden" => assert!(api.restart()),
        "kapan" => {}
        _ => std::process::exit(5), // kapat çağrılmadan ölür
    }
    api.close();
}

fn watch(api: &Api, version: &str, secs: u64, mut log: fs::File) {
    writeln!(log, "bildirim={}", api.notice()).unwrap();
    api.unlimited();
    let (t, mut last, mut left) = (Instant::now(), String::new(), if version == "1" { u64::MAX } else { secs });
    let mut since = Instant::now();
    while since.elapsed().as_secs() < left && t.elapsed().as_secs() < 900 {
        let s = api.status();
        if s != last { writeln!(log, "{:.1} {s}", t.elapsed().as_secs_f64()).unwrap(); last = s }
        if left == u64::MAX && api.ready() { (left, since) = (secs, Instant::now()) }
        std::thread::sleep(Duration::from_millis(500));
    }
    if version == "1" { assert!(api.restart(), "güncelleme inmedi") } else { writeln!(log, "bitti").unwrap() }
    api.close();
}
