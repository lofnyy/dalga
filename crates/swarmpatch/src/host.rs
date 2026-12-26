//! Closing and reopening the program that we run inside.
//!
//! Windows doesn't allow open files to be overwritten, so the installation happens after the program has
//! closed. No separate program is shipped for this: a copy of the library is run with Windows' own
//! `rundll32.exe`; it waits for the program to close, installs the update and, if asked to, reopens the
//! program. Other systems allow files to be replaced while they are open, so there the program installs
//! the update itself.
use crate::{apply, state::Install};
use std::path::PathBuf;

/// The helper's copy inside `.swarmpatch`; the engine deletes it when it starts.
pub const HELPER: &str = "helper.dll";
/// Passed to the reopened program: even if the installation fails, it must not restart forever.
const SKIP: &str = "SWARMPATCH_SKIP";

/// Traces that PyInstaller leaves for its own child process; they would confuse the reopened program.
fn stale(var: &std::ffi::OsStr) -> bool {
    let name = var.to_string_lossy();
    name.starts_with("_PYI_") || name == "_MEIPASS2"
}
const FRESH: (&str, &str) = ("PYINSTALLER_RESET_ENVIRONMENT", "1");

pub use os::*;

/// Called when the program starts. If a version is waiting to be installed, installs it and reopens
/// the program; in that case it doesn't return.
pub fn startup(i: &Install) {
    let skip = std::env::var_os(SKIP).is_some();
    std::env::remove_var(SKIP);
    let newer = || i.ready().is_some_and(|(_, m)| i.installed().is_none_or(|(_, o)| o.sequence < m.sequence));
    if skip || !i.pending() || !(apply::interrupted(i) || newer()) { return }
    // If another copy of the program is open, the files are not replaced.
    if i.alone().is_some() { install_now(i) }
}

#[cfg(windows)]
mod os {
    use super::*;
    use crate::{state::{read_json, Config}, sync::Mutex};
    use anyhow::{ensure, Context, Result};
    use swarmpatch_core::manifest::STATE_DIR;
    use serde::{Deserialize, Serialize};
    use std::{ffi::OsStr, fs, os::windows::ffi::{OsStrExt, OsStringExt}, path::Path, ptr::{null, null_mut}, time::Duration};
    use windows_sys::Win32::{
        Foundation::*,
        System::{Environment::GetCommandLineW, LibraryLoader::*, SystemInformation::GetSystemDirectoryW, Threading::*},
    };

    const TASK: &str = "task.json";
    /// If the library is linked into the program statically, the program itself is the helper.
    const AS_HELPER: &str = "SWARMPATCH_HELPER";

    #[derive(Clone, Serialize, Deserialize)]
    pub struct Reopen { program: PathBuf, command: String, cwd: PathBuf }

    #[derive(Serialize, Deserialize)]
    struct Task {
        pid: u32,
        /// So that we don't wait for another program that gets the same number later.
        born: u64,
        cfg: Config,
        reopen: Option<Reopen>,
    }

    /// Handle of the waiting helper.
    static WAITING: Mutex<Option<usize>> = Mutex::new(None);
    static COMMAND: Mutex<Option<(PathBuf, String)>> = Mutex::new(None);

    /// The null-terminated UTF-16 text that Windows expects.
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

    /// The library must not be unloaded while our threads are running.
    pub fn pin() { own_module(GET_MODULE_HANDLE_EX_FLAG_PIN); }

    fn born(process: HANDLE) -> u64 {
        let mut t = [FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }; 4];
        let [a, b, c, d] = &mut t;
        unsafe { GetProcessTimes(process, a, b, c, d) };
        (t[0].dwHighDateTime as u64) << 32 | t[0].dwLowDateTime as u64
    }

    /// std's `Command` lets the child inherit the program's open files and pipes; this doesn't.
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
            // Whoever opened the program (a game store, for example) may also close everything around it when it exits.
            for extra in [CREATE_BREAKAWAY_FROM_JOB, 0] {
                if CreateProcessW(program.as_ptr(), command.as_mut_ptr(), null(), null(), 0,
                    flags | extra | CREATE_UNICODE_ENVIRONMENT, block.as_ptr().cast(), cwd.as_ptr(), &si, &mut pi) != 0 {
                    CloseHandle(pi.hThread);
                    return Ok(pi.hProcess);
                }
            }
        }
        Err(std::io::Error::last_os_error()).context("couldn't start the process")
    }

    fn system_dir() -> PathBuf {
        let mut buf = [0u16; 260];
        let n = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), 260) } as usize;
        std::ffi::OsString::from_wide(&buf[..n.min(260)]).into()
    }

    /// The reopen command of programs that run through an interpreter (such as Python in a virtual environment).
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

    /// Starts the helper. `sure`: wait until it has definitely taken over the job.
    fn launch(i: &Install, reopen: Option<Reopen>, sure: bool) -> Result<()> {
        let mut waiting = WAITING.lock();
        if let Some(h) = waiting.take() {
            // The previous one was only waiting for us; the new one takes its place.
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
            fs::copy(&me, &copy).context("couldn't prepare the helper")?;
            let run = sys.join("rundll32.exe");
            create(&run, &format!("\"{}\" \"{}\",swarmpatch_helper", run.display(), copy.display()), &sys, &[], 0)?
        };
        *waiting = Some(h as usize);
        if !sure { return Ok(()) }
        for _ in 0..200 {
            // The helper deletes the file once it has the task.
            if !task.exists() { return Ok(()) }
            if unsafe { WaitForSingleObject(h, 25) } == WAIT_OBJECT_0 { break }
        }
        unsafe { TerminateProcess(h, 0) };
        let _ = fs::remove_file(task);
        ensure!(false, "the helper didn't run");
        Ok(())
    }

    fn help(dir: &Path) -> Option<()> {
        let task = dir.join(STATE_DIR).join(TASK);
        let t: Task = read_json(&task)?;
        let h = unsafe { OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, 0, t.pid) };
        let alive = !h.is_null() && born(h) == t.born;
        let _ = fs::remove_file(&task);
        // The program may be asking the user something while it closes; we give up after ten minutes.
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

    /// The entry point that `rundll32.exe` calls. Programs don't call this.
    #[no_mangle]
    pub extern "system" fn swarmpatch_helper(_: usize, _: usize, _: *const u8, _: i32) {
        let _ = std::panic::catch_unwind(|| {
            let me = module_path(own_module(0));
            help(me.parent()?.parent()?)
        });
    }

    /// If a statically linked program was started as the helper, does the job and exits.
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
        // The helper couldn't run (because of a company policy, for example). The program has only just
        // started and most files are still free; try to install right here.
        let alone = i.alone();
        if alone.is_some() && matches!(apply::apply(i), Ok(Some(_))) {
            drop(alone);
            if reopen(&reopen_info(), &i.dir).is_ok() { leave() }
        }
    }

    /// Prepares the installation and the reopening; both happen after the program has closed.
    pub fn restart(i: &Install) -> bool { launch(i, Some(reopen_info()), true).is_ok() }

    /// Called when the program closes. `restarting`: `restart` has already been called.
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
        // When we are loaded as a library, std's `args_os` is not filled in on every Linux.
        #[cfg(target_os = "linux")]
        if let Ok(raw) = std::fs::read("/proc/self/cmdline") {
            use std::os::unix::ffi::OsStringExt;
            return raw.strip_suffix(&[0]).unwrap_or(&raw).split(|b| *b == 0).map(|a| OsString::from_vec(a.to_vec())).collect();
        }
        std::env::args_os().collect()
    }

    /// Starts the program afresh in place of this process; returns only on failure.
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
