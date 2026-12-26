//! Puts a ready version in place. Every step is written to a journal; even after a power cut, the next
//! start finds either the complete old version or the complete new one. A file that changes never
//! disappears, not even for a moment: the new one takes the old one's place in a single step.
use crate::state::{read_json, Failure, Install, Ready, Staged};
use anyhow::{ensure, Context, Result};
use swarmpatch_core::{manifest::check_path, FileEntry, Manifest, Sha};
use serde::{Deserialize, Serialize};
use std::{collections::{HashMap, HashSet}, fs, io, path::{Path, PathBuf}, time::Duration};

#[derive(Serialize, Deserialize)]
struct Journal {
    seq: u64,
    /// Files that are not in the new version.
    remove: Vec<String>,
    /// Files that come from staging, and whether an old one exists.
    place: Vec<(String, bool)>,
}

/// Tries several times, because virus scanners may lock a new file for a short while.
fn patiently(what: &Path, mut f: impl FnMut() -> io::Result<()>) -> Result<()> {
    #[cfg(test)]
    tests::power_cut()?;
    let mut wait = 20;
    loop {
        match f() {
            Ok(()) => return Ok(()),
            Err(e) if wait > 700 || e.kind() == io::ErrorKind::NotFound =>
                return Err(e).with_context(|| format!("couldn't be replaced: {}", what.display())),
            Err(_) => std::thread::sleep(Duration::from_millis(wait)),
        }
        wait *= 2;
    }
}

pub fn rename(from: &Path, to: &Path) -> Result<()> {
    patiently(to, || fs::rename(from, to))
}

fn mv(from: &Path, to: &Path) -> Result<()> {
    if let Some(p) = to.parent() {
        fs::create_dir_all(p)?;
    }
    rename(from, to)
}

/// `from` takes the place of `to`. If `to` is a running program or a loaded library, Windows
/// doesn't allow overwriting it, but it does allow moving it aside.
fn swap(i: &Install, from: &Path, to: &Path) -> Result<()> {
    if let Some(p) = to.parent() {
        fs::create_dir_all(p)?;
    }
    patiently(to, || {
        let Err(e) = fs::rename(from, to) else { return Ok(()) };
        if !to.is_file() { return Err(e) }
        if let Ok(m) = fs::metadata(to) {
            let mut p = m.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            if p.readonly() { p.set_readonly(false); let _ = fs::set_permissions(to, p); }
        }
        let aside = i.state.join("trash").join(hex::encode(swarmpatch_core::random_bytes::<8>()));
        fs::create_dir_all(aside.parent().unwrap())?;
        fs::rename(to, &aside)?;
        fs::rename(from, to).inspect_err(|_| { let _ = fs::rename(&aside, to); })
    })
}

fn remove_empty_parents(i: &Install, rel: &str) {
    let mut p = i.file(rel);
    while p.pop() && p != i.dir && p.starts_with(&i.dir) {
        if fs::remove_dir(&p).is_err() { break }
    }
}

fn journal_path(i: &Install) -> PathBuf { i.state.join("journal.json") }

pub fn interrupted(i: &Install) -> bool { journal_path(i).exists() }

/// Rolls back or cleans up an interrupted installation.
pub fn recover(i: &Install) -> Result<()> {
    let jp = journal_path(i);
    if jp.exists() {
        let j: Journal = read_json(&jp).context("the installation journal is corrupt")?;
        for p in j.remove.iter().chain(j.place.iter().map(|p| &p.0)) {
            check_path(p)?;
        }
        if i.installed().is_none_or(|(_, m)| m.sequence != j.seq) {
            rollback(i, &j)?;
        }
        patiently(&jp, || fs::remove_file(&jp))?;
    }
    cleanup(i);
    Ok(())
}

fn rollback(i: &Install, j: &Journal) -> Result<()> {
    let staged = i.stage_dir(j.seq).join("files");
    for (p, had) in j.place.iter().rev() {
        let (new, now, old) = (staged.join(p), i.file(p), i.backup_dir().join(p));
        let placed = !new.exists() && now.is_file();
        if !had {
            if placed {
                mv(&now, &new)?;
                remove_empty_parents(i, p);
            }
        } else if old.exists() {
            // Keep the new content in staging as well, so that it doesn't have to be downloaded again. If a
            // backup exists, always restore it: an earlier rollback may have stopped right here.
            if placed { let _ = fs::hard_link(&now, &new); }
            swap(i, &old, &now)?;
        }
    }
    for p in j.remove.iter().rev() {
        let old = i.backup_dir().join(p);
        if old.exists() {
            mv(&old, &i.file(p))?;
        }
    }
    Ok(())
}

fn cleanup(i: &Install) {
    // A file that is still running may refuse to be deleted; the next start deletes it.
    for d in ["backup", "trash"] {
        let _ = fs::remove_dir_all(i.state.join(d));
    }
    let done = i.installed().map_or(0, |(_, m)| m.sequence);
    if i.ready().is_none_or(|(_, m)| m.sequence <= done) {
        let _ = fs::remove_file(i.ready_path());
    }
    if let Ok(rd) = fs::read_dir(i.state.join("staging")) {
        for e in rd.flatten() {
            let seq = e.file_name().to_str().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
            if seq <= done {
                let _ = fs::remove_dir_all(e.path());
            }
        }
    }
}

/// Reads all downloaded files back from disk and compares them with their signed SHA-256.
pub fn verify_staged(i: &Install, m: &Manifest, paths: &[String]) -> Result<Vec<Staged>> {
    let root = i.stage_dir(m.sequence).join("files");
    m.files.iter().filter(|f| paths.contains(&f.path)).map(|f| {
        fs::File::options().write(true).open(root.join(&f.path))?.sync_all()?;
        ensure!(Sha::of_file(&root.join(&f.path))? == f.sha256, "the SHA-256 of a downloaded file doesn't match: {}", f.path);
        Staged::of(&root, &f.path)
    }).collect()
}

/// If a backed-up file was changed by hand (a user's setting, code that the developer wrote in an old
/// copy), it must not be lost when the backups are deleted. Large files are skipped to keep installs short.
fn keep_changed(i: &Install, seq: u64, p: &str, was: Option<&&FileEntry>) -> Result<()> {
    let b = i.backup_dir().join(p);
    if fs::metadata(&b)?.len() > 64 << 20 || was.is_some_and(|f| Sha::of_file(&b).is_ok_and(|h| h == f.sha256)) {
        return Ok(());
    }
    let to = i.state.join("changed").join(seq.to_string()).join(p);
    fs::create_dir_all(to.parent().unwrap())?;
    let _ = fs::remove_file(&to); // left over from an interrupted attempt
    patiently(&to, || fs::hard_link(&b, &to).or_else(|_| fs::copy(&b, &to).map(drop)))
}

/// The program goes last: if something interrupts us, the old program can still start and finish the job.
fn order(path: &str) -> u8 {
    let p = path.to_lowercase();
    if p.ends_with(".exe") { 2 } else if [".dll", ".so", ".dylib"].iter().any(|e| p.ends_with(e)) { 1 } else { 0 }
}

/// Installs the ready version, if there is one. The caller must hold the `Install::alone` lock.
pub fn apply(i: &Install) -> Result<Option<Manifest>> {
    recover(i)?;
    let Some((ready, m)) = i.ready() else { return Ok(None) };
    match install(i, &ready, &m) {
        Ok(()) => {
            let _ = fs::remove_file(i.state.join("failure.json"));
            cleanup(i);
            Ok(Some(m))
        }
        Err(e) => {
            let f = i.failure();
            let count = if f.seq == m.sequence { f.count + 1 } else { 1 };
            let _ = i.save("failure.json", &Failure { seq: m.sequence, count, at: swarmpatch_core::now(), error: format!("{e:#}") });
            Err(e)
        }
    }
}

fn install(i: &Install, ready: &Ready, m: &Manifest) -> Result<()> {
    let old = i.installed().map(|(_, m)| m);
    let staged = i.stage_dir(m.sequence).join("files");
    let is_staged = |p: &str| ready.staged.iter().find(|s| s.path == p);

    // Last check. The files were verified with SHA-256 when they were staged; any file whose size or
    // date has changed since then is verified again.
    let check = || -> Result<()> {
        for f in &m.files {
            match is_staged(&f.path) {
                Some(s) if Staged::of(&staged, &f.path)? == *s => {}
                Some(_) => ensure!(Sha::of_file(&staged.join(&f.path))? == f.sha256, "a prepared file is corrupt: {}", f.path),
                None => ensure!(i.file(&f.path).is_file(), "a file is missing: {}", f.path),
            }
        }
        Ok(())
    };
    if let Err(e) = check() {
        // Discard the staging; the next check-in downloads whatever is missing.
        let _ = fs::remove_file(i.ready_path());
        return Err(e);
    }

    let was: HashMap<String, &FileEntry> = old.iter().flat_map(|o| &o.files).map(|f| (f.path.to_lowercase(), f)).collect();
    let keep: HashSet<String> = m.files.iter().map(|f| f.path.to_lowercase()).collect();
    let mut place: Vec<(String, bool)> = ready.staged.iter().map(|s| (s.path.clone(), i.file(&s.path).is_file())).collect();
    place.sort_by_key(|p| order(&p.0));
    // Only the old version's own files are deleted; the user's files are left alone.
    let remove = old.iter().flat_map(|o| &o.files).filter(|f| !f.keep).map(|f| f.path.clone())
        .filter(|p| !keep.contains(&p.to_lowercase()) && i.file(p).is_file()).collect();
    let j = Journal { seq: m.sequence, remove, place };
    i.save("journal.json", &j)?;

    let work = || -> Result<()> {
        for p in &j.remove {
            mv(&i.file(p), &i.backup_dir().join(p))?;
            keep_changed(i, m.sequence, p, was.get(&p.to_lowercase()))?;
            remove_empty_parents(i, p);
        }
        for (p, had) in &j.place {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let runs = |f: &Path| fs::metadata(f).is_ok_and(|m| m.permissions().mode() & 0o111 != 0);
                // Even if the manifest doesn't mark it, the new file must be executable if the old one was;
                // otherwise the program could never start again.
                let listed = m.files.iter().any(|f| &f.path == p && f.exec);
                if (listed || runs(&i.file(p))) && !runs(&staged.join(p)) {
                    fs::set_permissions(staged.join(p), fs::Permissions::from_mode(0o755))?;
                }
            }
            if *had {
                let b = i.backup_dir().join(p);
                fs::create_dir_all(b.parent().unwrap())?;
                // A second name is enough. Disks that don't support that (FAT32) move the file instead.
                if fs::hard_link(i.file(p), &b).is_err() { mv(&i.file(p), &b)? }
                keep_changed(i, m.sequence, p, was.get(&p.to_lowercase()))?;
            }
            swap(i, &staged.join(p), &i.file(p))?;
        }
        // This write is the moment at which the installation becomes final.
        i.write_atomic(&i.marker(), &serde_json::to_vec(&ready.signed)?)
    };
    if let Err(e) = work() {
        #[cfg(test)]
        if tests::is_cut() { return Err(e) }
        rollback(i, &j).context("undoing it failed as well; it will be tried again at the next start")?;
        fs::remove_file(journal_path(i))?;
        return Err(e.context("the installation was undone"));
    }
    patiently(&journal_path(i), || fs::remove_file(journal_path(i)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Config;
    use swarmpatch_core::{ChunkRef, FileEntry, SignedManifest};
    use ed25519_dalek::SigningKey;
    use std::cell::Cell;

    thread_local!(static STEPS: Cell<Option<usize>> = const { Cell::new(None) });

    /// Behaves as if the power went out after a given number of file operations.
    pub fn power_cut() -> Result<()> {
        match STEPS.get() {
            Some(0) => anyhow::bail!("the power went out"),
            Some(n) => { STEPS.set(Some(n - 1)); Ok(()) }
            None => Ok(()),
        }
    }
    pub fn is_cut() -> bool { STEPS.get() == Some(0) }

    fn put(p: &Path, s: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, s).unwrap();
    }

    fn signed(k: &SigningKey, seq: u64, files: &[(&str, &str)]) -> SignedManifest {
        let files = files.iter().map(|(p, s)| FileEntry {
            path: (*p).into(), size: s.len() as u64, sha256: Sha::of(s.as_bytes()), exec: false, keep: *p == "prefs.ini",
            chunks: vec![ChunkRef { hash: Sha::of(s.as_bytes()), len: s.len() as u32 }],
        }).collect();
        SignedManifest::sign(&Manifest {
            format: 2, app: "t".into(), version: seq.to_string(), sequence: seq, critical: false,
            notes: String::new(), created: 0, files,
        }, k).unwrap()
    }

    /// v1 is installed, v2 is ready. In v2, a and p.exe changed, b is gone, the folder "k" became a file
    /// and y/new was added. prefs.ini is no longer distributed, but it belongs to the user.
    fn setup() -> (tempfile::TempDir, Install) {
        let d = tempfile::tempdir().unwrap();
        let k = SigningKey::from_bytes(&[3; 32]);
        let cfg = Config { app: "t".into(), server: "http://x".into(), public_key: hex::encode(k.verifying_key().to_bytes()) };
        let i = Install::open(d.path(), cfg).unwrap();
        let v1 = [("a", "old"), ("p.exe", "program1"), ("b", "to be deleted"), ("k/in", "folder"), ("same", "unchanged"), ("prefs.ini", "x=1")];
        for (p, s) in v1 { put(&i.file(p), s); }
        put(&i.file("game.sav"), "player");
        fs::write(i.marker(), serde_json::to_vec(&signed(&k, 1, &v1)).unwrap()).unwrap();
        let v2 = [("a", "new"), ("p.exe", "program2"), ("k", "file"), ("y/new", "added"), ("same", "unchanged")];
        let st = i.stage_dir(2).join("files");
        for (p, s) in &v2[..4] { put(&st.join(p), s); }
        let staged = v2[..4].iter().map(|(p, _)| Staged::of(&st, p).unwrap()).collect();
        i.save("ready.json", &Ready { signed: signed(&k, 2, &v2), staged }).unwrap();
        (d, i)
    }

    fn read(i: &Install, p: &str) -> Option<String> { fs::read_to_string(i.file(p)).ok() }
    fn is_old(i: &Install) -> bool {
        read(i, "a").as_deref() == Some("old") && read(i, "p.exe").as_deref() == Some("program1") && read(i, "b").is_some()
            && read(i, "k/in").is_some() && read(i, "y/new").is_none() && i.installed().unwrap().1.sequence == 1
    }
    fn is_new(i: &Install) -> bool {
        read(i, "a").as_deref() == Some("new") && read(i, "p.exe").as_deref() == Some("program2") && read(i, "b").is_none()
            && read(i, "k").as_deref() == Some("file") && read(i, "y/new").is_some() && i.installed().unwrap().1.sequence == 2
    }
    fn untouched(i: &Install) -> bool {
        read(i, "game.sav").as_deref() == Some("player") && read(i, "prefs.ini").as_deref() == Some("x=1")
    }

    #[test]
    fn installs_and_leaves_user_files_alone() {
        let (_d, i) = setup();
        assert!(i.pending());
        assert_eq!(apply(&i).unwrap().unwrap().sequence, 2);
        assert!(is_new(&i) && untouched(&i) && !i.pending());
        assert!(!i.backup_dir().exists() && !i.stage_dir(2).exists());
        assert!(apply(&i).unwrap().is_none());
    }

    #[test]
    fn power_cut_at_every_step() {
        let mut steps = 0;
        for cut in 0.. {
            let (_d, i) = setup();
            STEPS.set(Some(cut));
            let done = apply(&i).is_ok();
            let left = STEPS.replace(None).unwrap();
            if done { steps = cut - left; break }
            // The program (and every file that changes) must never disappear.
            assert!(read(&i, "p.exe").is_some() && read(&i, "a").is_some(), "cut {cut}: a file disappeared");
            // A second power cut may happen during recovery.
            for again in 0..4 {
                STEPS.set(Some(again));
                let _ = recover(&i);
                STEPS.set(None);
                assert!(read(&i, "p.exe").is_some(), "cut {cut}+{again}: the program disappeared");
            }
            recover(&i).unwrap();
            assert!((is_old(&i) || is_new(&i)) && untouched(&i), "cut {cut}: a mix of versions was left");
            apply(&i).unwrap();
            assert!(is_new(&i) && untouched(&i), "cut {cut}: the second attempt failed");
        }
        // Journal + 2 removals + 4 placements + version record + deleting the journal: a cut was tried at every step.
        assert!(steps >= 9, "only {steps} steps were tried");
    }

    #[test]
    fn files_changed_by_hand_are_kept() {
        for cut in 0.. {
            let (_d, i) = setup();
            // Files that will be overwritten, deleted, or share a name with something the new version adds.
            let mine = [("a", "written by hand"), ("b", "this too"), ("y/new", "the user's")];
            for (p, s) in mine { put(&i.file(p), s) }
            let kept = |p: &str| fs::read_to_string(i.state.join("changed/2").join(p)).ok();
            STEPS.set(Some(cut));
            let done = apply(&i).is_ok();
            STEPS.set(None);
            for (p, s) in mine {
                let backup = fs::read_to_string(i.backup_dir().join(p)).ok();
                assert!([read(&i, p), kept(p), backup].contains(&Some(s.into())), "cut {cut}: {p} disappeared");
            }
            if !done { apply(&i).unwrap(); }
            assert!(is_new(&i) && untouched(&i));
            for (p, s) in mine { assert_eq!(kept(p).as_deref(), Some(s), "cut {cut}: {p}") }
            assert!(kept("p.exe").is_none() && kept("k/in").is_none(), "an unchanged file was kept");
            if done { return }
        }
    }

    #[test]
    fn corrupt_preparation_is_not_installed() {
        let (_d, i) = setup();
        put(&i.stage_dir(2).join("files/a"), "virus");
        assert!(apply(&i).is_err());
        assert!(is_old(&i) && i.ready().is_none() && i.failure().count == 1);
    }

    #[test]
    fn downloads_are_verified_with_sha256() {
        let (_d, i) = setup();
        let (r, m) = i.ready().unwrap();
        let paths: Vec<String> = r.staged.iter().map(|s| s.path.clone()).collect();
        assert_eq!(verify_staged(&i, &m, &paths).unwrap().len(), 4);
        put(&i.stage_dir(2).join("files/p.exe"), "program3");
        assert!(verify_staged(&i, &m, &paths).unwrap_err().to_string().contains("SHA-256"));
    }

    #[cfg(windows)]
    #[test]
    fn open_file_undoes_the_installation() {
        use std::os::windows::fs::OpenOptionsExt;
        let (_d, i) = setup();
        // Game engines keep their data files open like this, so that they can't be deleted.
        let f = fs::File::options().read(true).share_mode(1).open(i.file("a")).unwrap();
        assert!(apply(&i).is_err());
        assert!(is_old(&i) && i.failure().count == 1);
        drop(f);
        assert!(apply(&i).unwrap().is_some() && is_new(&i) && i.failure().count == 0);
    }

    #[cfg(unix)]
    #[test]
    fn permission_to_run_is_kept() {
        use std::os::unix::fs::PermissionsExt;
        let (_d, i) = setup();
        fs::set_permissions(i.file("p.exe"), fs::Permissions::from_mode(0o755)).unwrap();
        apply(&i).unwrap().unwrap();
        let runs = |p: &str| fs::metadata(i.file(p)).unwrap().permissions().mode() & 0o111 != 0;
        assert!(is_new(&i) && runs("p.exe") && !runs("a"));
    }

    /// Even the running program itself can be replaced.
    #[cfg(windows)]
    #[test]
    fn running_program_is_replaced() {
        let (_d, i) = setup();
        fs::copy(r"C:\Windows\System32\PING.EXE", i.file("p.exe")).unwrap();
        let mut p = std::process::Command::new(i.file("p.exe")).args(["-n", "20", "127.0.0.1"])
            .stdout(std::process::Stdio::null()).spawn().unwrap();
        let r = apply(&i);
        p.kill().unwrap();
        p.wait().unwrap();
        r.unwrap().unwrap();
        assert!(is_new(&i));
        recover(&i).unwrap();
        assert!(!i.state.join("trash").exists());
    }
}
