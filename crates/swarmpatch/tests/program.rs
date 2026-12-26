//! A real program starts, gets its update, closes and comes back as its new version.
mod common;

use common::*;
use std::{fs, path::{Path, PathBuf}, process::Command, time::Duration};

struct Case { w: World, dir: PathBuf, exe: PathBuf, log: PathBuf, cwd: PathBuf }

/// `dll`: the program loads the library from the file next to it; otherwise the library is inside the program.
fn case(dll: bool) -> Case {
    let w = World::seeds(1);
    let target = std::env::current_exe().unwrap().ancestors().find(|p| p.join("examples").is_dir()).unwrap().to_path_buf();
    let ext = std::env::consts::EXE_SUFFIX;
    let name = format!("Café Game{ext}");
    let lib = format!("{}swarmpatch{}", std::env::consts::DLL_PREFIX, std::env::consts::DLL_SUFFIX);
    let key = hex::encode(w.key.verifying_key().to_bytes());
    for v in [1u64, 2] {
        let b = w.root.join(format!("build{v}"));
        put(b.join("config.txt"), format!("{} {key}", w.url).as_bytes());
        put(b.join("version.txt"), v.to_string().as_bytes());
        put(b.join("data.bin"), &noise(v, 1_000_000));
        let mut files = vec![(target.join("examples").join(format!("test_program{ext}")), &name)];
        if dll { files.push((library(&target, &lib), &lib)) }
        for (from, to) in files {
            fs::copy(&from, b.join(to)).unwrap_or_else(|e| panic!("{}: {e}", from.display()));
            // The new version's program and library should differ as well (on macOS that would break the signature).
            if v == 2 && !cfg!(target_vendor = "apple") {
                std::io::Write::write_all(&mut fs::File::options().append(true).open(b.join(to)).unwrap(), b"v2").unwrap();
            }
        }
    }
    w.publish(1);
    // The path to the helper should contain spaces, a comma, parentheses and non-ASCII letters.
    let dir = w.root.join("My Games, (new) földer");
    copy(&w.build(1), &dir);
    let cwd = w.root.join("wörking dir");
    fs::create_dir(&cwd).unwrap();
    w.publish(2);
    Case { exe: dir.join(name), dir, log: w.root.join("lög.txt"), cwd, w }
}

/// The newest of the libraries that Cargo puts in different places depending on its version.
fn library(target: &Path, name: &str) -> PathBuf {
    let mut all = vec![target.join(name), target.join("deps").join(name)];
    for e in fs::read_dir(target.join("build/swarmpatch")).into_iter().flatten().flatten() { all.push(e.path().join("out").join(name)) }
    all.into_iter().filter(|p| p.is_file()).max_by_key(|p| fs::metadata(p).unwrap().modified().unwrap()).expect("the swarmpatch library hasn't been built")
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for e in fs::read_dir(from).unwrap().flatten() { fs::copy(e.path(), to.join(e.file_name())).unwrap(); }
}

impl Case {
    fn run(&self, mode: &str) {
        let s = Command::new(&self.exe).arg(&self.log).args([mode, "argument with späces", "quo\"te"]).current_dir(&self.cwd).status().unwrap();
        println!("{mode}: {s}");
    }
    fn lines(&self) -> Vec<String> { fs::read_to_string(&self.log).unwrap_or_default().lines().map(Into::into).collect() }
    fn installed(&self) -> u64 {
        let s: Option<swarmpatch_core::SignedManifest> = swarmpatch::state::read_json(&self.dir.join("swarmpatch.version"));
        s.and_then(|s| serde_json::from_str::<swarmpatch_core::Manifest>(&s.manifest).ok()).map_or(0, |m| m.sequence)
    }
    #[track_caller]
    fn check(&self, mode: &str, dll: bool) {
        let want = |v: u32| format!("version={v} running=true dll={dll} arg={:?} cwd=wörking dir", [mode, "argument with späces", "quo\"te"]);
        until("the new version started", 20, || self.lines().len() >= 2);
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(self.lines(), [want(1), want(2)]);
        assert_eq!(self.installed(), 2);
        assert!(tree(&self.dir) == tree(&self.w.build(2)));
    }
}

/// "Update now": the program closes, the update is installed, and it reopens with the same arguments.
fn restarts(dll: bool) {
    let c = case(dll);
    c.run("restart");
    c.check("restart", dll);
}

/// The program closes normally: the update is installed afterwards, and the next start is the new version.
fn closes(dll: bool) {
    let c = case(dll);
    c.run("close");
    until("installed after closing", 20, || c.installed() == 2);
    assert_eq!(c.lines().len(), 1, "reopened without being asked to");
    std::thread::sleep(Duration::from_millis(300));
    c.run("close");
    c.check("close", dll);
}

/// The program crashes or is killed: the update is installed at the next start.
fn crashes(dll: bool) {
    let c = case(dll);
    c.run("crash");
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(c.installed(), 1);
    c.run("crash");
    c.check("crash", dll);
}

#[test] fn library_restart() { restarts(true) }
#[test] fn library_close() { closes(true) }
#[test] fn library_crash() { crashes(true) }
#[test] fn embedded_restart() { restarts(false) }
#[test] fn embedded_close() { closes(false) }
#[test] fn embedded_crash() { crashes(false) }
