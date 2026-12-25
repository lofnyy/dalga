//! İçinde çalıştığımız programın kapanışı ve yeniden açılışı.
//!
//! Windows açık dosyaların üzerine yazdırmaz, bu yüzden kurulum program kapanınca yapılır.
//! Bunun için ayrı bir program dağıtılmaz: kütüphanenin bir kopyası, Windows'un kendi
//! `rundll32.exe`'si ile çalıştırılır; programın kapanmasını bekler, kurar, istendiyse
//! programı yeniden açar. Diğer sistemlerde dosyalar açıkken de değiştirilebildiği için
//! kurulum programın kendi içinde yapılır.
use crate::{apply, state::Install};
use std::path::PathBuf;

/// Yardımcının `.dalga` içindeki kopyası; motor açılınca silinir.
pub const HELPER: &str = "yardimci.dll";
/// Yeniden açılan programa verilir: kurulum başarısız olsa bile sonsuza dek yeniden başlamasın.
const SKIP: &str = "DALGA_ATLA";

/// PyInstaller'ın kendi alt işlemine bıraktığı izler yeni açılan programı yanıltır.
fn stale(var: &std::ffi::OsStr) -> bool {
    let name = var.to_string_lossy();
    name.starts_with("_PYI_") || name == "_MEIPASS2"
}
const FRESH: (&str, &str) = ("PYINSTALLER_RESET_ENVIRONMENT", "1");

pub use os::*;

/// Programın açılışında çağrılır. Kurulmayı bekleyen sürüm varsa kurup programı yeniden
/// açar; o durumda geri dönmez.
pub fn startup(i: &Install) {
    let skip = std::env::var_os(SKIP).is_some();
    std::env::remove_var(SKIP);
    let newer = || i.ready().is_some_and(|(_, m)| i.installed().is_none_or(|(_, o)| o.sequence < m.sequence));
    if skip || !i.pending() || !(apply::interrupted(i) || newer()) { return }
    // Programın başka bir kopyası açıksa dosyalar değiştirilmez.
    if i.alone().is_some() { install_now(i) }
}

#[cfg(windows)]
mod os {
    use super::*;
    use crate::{state::{read_json, Config}, sync::Mutex};
    use anyhow::{ensure, Context, Result};
    use dalga_core::manifest::STATE_DIR;
    use serde::{Deserialize, Serialize};
    use std::{ffi::OsStr, fs, os::windows::ffi::{OsStrExt, OsStringExt}, path::Path, ptr::{null, null_mut}, time::Duration};
    use windows_sys::Win32::{
        Foundation::*,
        System::{Environment::GetCommandLineW, LibraryLoader::*, SystemInformation::GetSystemDirectoryW, Threading::*},
    };

    const TASK: &str = "gorev.json";
    /// Kütüphane programın içine statik olarak bağlandıysa yardımcı, programın kendisidir.
    const AS_HELPER: &str = "DALGA_YARDIMCI";

    #[derive(Clone, Serialize, Deserialize)]
    pub struct Reopen { program: PathBuf, command: String, cwd: PathBuf }

    #[derive(Serialize, Deserialize)]
    struct Task {
        pid: u32,
        /// Aynı numarayı sonradan alan başka bir programı beklemeyelim diye.
        born: u64,
        cfg: Config,
        reopen: Option<Reopen>,
    }

    /// Bekleyen yardımcının tutamacı.
    static WAITING: Mutex<Option<usize>> = Mutex::new(None);
    static COMMAND: Mutex<Option<(PathBuf, String)>> = Mutex::new(None);

    /// Windows'un beklediği, sonu sıfırlı UTF-16 metin.
    pub fn wide(s: impl AsRef<OsStr>) -> Vec<u16> { s.as_ref().encode_wide().chain([0]).collect() }

    fn own_module(flags: u32) -> HMODULE {
        let mut h = null_mut();
        unsafe { GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | flags, own_module as *const () as *const u16, &mut h) };
        h
    }

    fn module_path(h: HMODULE) -> PathBuf {
        let mut buf = vec![0u16; 32 * 1024];
        let n = unsafe { GetModuleFileNameW(h, buf.as_mut_ptr(), buf.len() as u32) } as usize;
        std::ffi::OsString::from_wide(&buf[..n]).into()
    }

    /// İş parçacıklarımız çalışırken kütüphane bellekten atılmasın.
    pub fn pin() { own_module(GET_MODULE_HANDLE_EX_FLAG_PIN); }

    fn born(process: HANDLE) -> u64 {
        let mut t = [FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }; 4];
        let [a, b, c, d] = &mut t;
        unsafe { GetProcessTimes(process, a, b, c, d) };
        (t[0].dwHighDateTime as u64) << 32 | t[0].dwLowDateTime as u64
    }

    /// std'nin `Command`'ı programın açık dosya ve borularını da miras bırakır; bu bırakmaz.
    fn create(program: &Path, command: &str, cwd: &Path, env: &[(&str, &str)], flags: u32) -> Result<HANDLE> {
        let mut block: Vec<u16> = Vec::new();
        for (k, v) in std::env::vars_os() {
            if stale(&k) { continue }
            block.extend(k.encode_wide().chain([b'=' as u16]).chain(v.encode_wide()).chain([0]));
        }
        for (k, v) in env { block.extend(wide(format!("{k}={v}"))) }
        block.push(0);
        let (program, mut command, cwd) = (wide(program), wide(command), wide(cwd));
        unsafe {
            let mut si: STARTUPINFOW = std::mem::zeroed();
            si.cb = size_of::<STARTUPINFOW>() as u32;
            let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
            // Programı açan (ör. bir oyun mağazası), kapanınca yanındakileri de kapatıyor olabilir.
            for extra in [CREATE_BREAKAWAY_FROM_JOB, 0] {
                if CreateProcessW(program.as_ptr(), command.as_mut_ptr(), null(), null(), 0,
                    flags | extra | CREATE_UNICODE_ENVIRONMENT, block.as_ptr().cast(), cwd.as_ptr(), &si, &mut pi) != 0 {
                    CloseHandle(pi.hThread);
                    return Ok(pi.hProcess);
                }
            }
        }
        Err(std::io::Error::last_os_error()).context("işlem başlatılamadı")
    }

    fn system_dir() -> PathBuf {
        let mut buf = [0u16; 260];
        let n = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), 260) } as usize;
        std::ffi::OsString::from_wide(&buf[..n.min(260)]).into()
    }

    /// Yorumlayıcıyla çalışan programlarda (ör. sanal ortamdaki Python) yeniden açma komutu.
    pub fn set_command(program: PathBuf, command: String) { *COMMAND.lock() = Some((program, command)) }

    fn reopen_info() -> Reopen {
        let (program, command) = COMMAND.lock().clone().unwrap_or_else(|| unsafe {
            let p = GetCommandLineW();
            let len = (0..).take_while(|n| *p.add(*n) != 0).count();
            (module_path(null_mut()), String::from_utf16_lossy(std::slice::from_raw_parts(p, len)))
        });
        Reopen { program, command, cwd: std::env::current_dir().unwrap_or_default() }
    }

    fn reopen(r: &Reopen, dir: &Path) -> Result<()> {
        let cwd = if r.cwd.is_dir() { &r.cwd } else { dir };
        let h = create(&r.program, &r.command, cwd, &[(SKIP, "1"), FRESH], 0)?;
        unsafe { CloseHandle(h) };
        Ok(())
    }

    /// Yardımcıyı başlatır. `sure`: işi üstlendiğinden emin olana kadar bekle.
    fn launch(i: &Install, reopen: Option<Reopen>, sure: bool) -> Result<()> {
        let mut waiting = WAITING.lock();
        if let Some(h) = waiting.take() {
            // Öncekinin işi henüz bizi beklemekti; yenisi onun yerine geçer.
            unsafe { TerminateProcess(h as _, 0); WaitForSingleObject(h as _, 2000); CloseHandle(h as _); }
        }
        let task = i.state.join(TASK);
        i.save(TASK, &Task { pid: std::process::id(), born: born(unsafe { GetCurrentProcess() }), cfg: i.cfg.clone(), reopen })?;
        let (me, exe) = (module_path(own_module(0)), module_path(null_mut()));
        let sys = system_dir();
        let h = if me == exe {
            let dir = i.dir.to_string_lossy();
            create(&exe, &format!("\"{}\"", exe.display()), &sys, &[(AS_HELPER, &dir)], CREATE_NO_WINDOW)?
        } else {
            let copy = i.state.join(HELPER);
            fs::copy(&me, &copy).context("yardımcı hazırlanamadı")?;
            let run = sys.join("rundll32.exe");
            create(&run, &format!("\"{}\" \"{}\",dalga_yardimci", run.display(), copy.display()), &sys, &[], 0)?
        };
        *waiting = Some(h as usize);
        if !sure { return Ok(()) }
        for _ in 0..200 {
            // Yardımcı görevi alınca dosyayı siler.
            if !task.exists() { return Ok(()) }
            if unsafe { WaitForSingleObject(h, 25) } == WAIT_OBJECT_0 { break }
        }
        unsafe { TerminateProcess(h, 0) };
        let _ = fs::remove_file(task);
        ensure!(false, "yardımcı çalışmadı");
        Ok(())
    }

    fn help(dir: &Path) -> Option<()> {
        let task = dir.join(STATE_DIR).join(TASK);
        let t: Task = read_json(&task)?;
        let h = unsafe { OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, 0, t.pid) };
        let alive = !h.is_null() && born(h) == t.born;
        let _ = fs::remove_file(&task);
        // Program kapanırken kullanıcıya bir şey soruyor olabilir; on dakika sonra vazgeçilir.
        if alive && unsafe { WaitForSingleObject(h, 600_000) } != WAIT_OBJECT_0 { return None }
        let i = Install::open(dir, t.cfg).ok()?;
        let mut alone = None;
        for n in 0..50 {
            if n > 0 { std::thread::sleep(Duration::from_millis(200)) }
            alone = i.alone();
            if alone.is_some() { break }
        }
        if alone.is_some() {
            for n in 0..3 {
                if n > 0 { std::thread::sleep(Duration::from_secs(1)) }
                if apply::apply(&i).is_ok() { break }
            }
        }
        drop(alone);
        reopen(&t.reopen?, dir).ok()
    }

    /// `rundll32.exe`'nin çağırdığı giriş noktası. Programlar bunu çağırmaz.
    #[no_mangle]
    pub extern "system" fn dalga_yardimci(_: usize, _: usize, _: *const u8, _: i32) {
        let _ = std::panic::catch_unwind(|| {
            let me = module_path(own_module(0));
            help(me.parent()?.parent()?)
        });
    }

    /// Statik bağlı program yardımcı olarak açıldıysa işi yapıp çıkar.
    pub fn help_if_asked() {
        if let Some(dir) = std::env::var_os(AS_HELPER) {
            std::env::remove_var(AS_HELPER);
            let _ = std::panic::catch_unwind(|| help(Path::new(&dir)));
            std::process::exit(0);
        }
    }

    fn leave() -> ! {
        unsafe { TerminateProcess(GetCurrentProcess(), 0) };
        std::process::exit(0)
    }

    pub(super) fn install_now(i: &Install) {
        if launch(i, Some(reopen_info()), true).is_ok() { leave() }
        // Yardımcı çalıştırılamadı (ör. kurumsal bir kısıtlama). Program daha yeni açıldı;
        // dosyaların çoğu serbesttir, burada kurmayı dene.
        let alone = i.alone();
        if alone.is_some() && matches!(apply::apply(i), Ok(Some(_))) {
            drop(alone);
            if reopen(&reopen_info(), &i.dir).is_ok() { leave() }
        }
    }

    /// Kurulumu ve yeniden açılışı hazırlar; ikisi de program kapanınca olur.
    pub fn restart(i: &Install) -> bool { launch(i, Some(reopen_info()), true).is_ok() }

    /// Program kapanırken çağrılır. `restarting`: `restart` zaten çağrıldı.
    pub fn finish(i: &Install, restarting: bool) {
        if !restarting && i.pending() { let _ = launch(i, None, false); }
    }
}

#[cfg(unix)]
mod os {
    use super::*;
    use std::{ffi::OsString, os::unix::process::CommandExt, process::Command};

    pub fn pin() {}
    pub fn help_if_asked() {}
    pub fn set_command(_: PathBuf, _: String) {}

    fn args() -> Vec<OsString> {
        // Kütüphane olarak yüklenince std'nin `args_os`'u her Linux'ta dolu gelmez.
        #[cfg(target_os = "linux")]
        if let Ok(raw) = std::fs::read("/proc/self/cmdline") {
            use std::os::unix::ffi::OsStringExt;
            return raw.strip_suffix(&[0]).unwrap_or(&raw).split(|b| *b == 0).map(|a| OsString::from_vec(a.to_vec())).collect();
        }
        std::env::args_os().collect()
    }

    /// Bu işlemin yerine programı baştan açar; yalnızca başarısız olursa döner.
    fn replace(exe: PathBuf) {
        let a = args();
        let mut c = Command::new(exe);
        if let Some(name) = a.first() { c.arg0(name); }
        for (k, _) in std::env::vars_os().filter(|v| stale(&v.0)) { c.env_remove(k); }
        let _ = c.args(a.iter().skip(1)).env(SKIP, "1").env(FRESH.0, FRESH.1).exec();
    }

    pub(super) fn install_now(i: &Install) {
        let (Ok(exe), Some(alone)) = (std::env::current_exe(), i.alone()) else { return };
        if matches!(apply::apply(i), Ok(Some(_))) {
            drop(alone);
            replace(exe);
        }
    }

    pub fn restart(_: &Install) -> bool { true }

    pub fn finish(i: &Install, restarting: bool) {
        let exe = std::env::current_exe();
        if i.pending() {
            if let Some(_alone) = i.alone() { let _ = apply::apply(i); }
        }
        if let (true, Ok(exe)) = (restarting, exe) { replace(exe) }
    }
}
