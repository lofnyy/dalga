//! Publishing a version. Runs on the developer's machine; the secret key never goes to the server.
use anyhow::{ensure, Context, Result};
use swarmpatch_core::{manifest::{MARKER, STATE_DIR}, ChunkRef, FileEntry, Manifest, Sha, SignedManifest, CHUNK_MAX};
use ed25519_dalek::SigningKey;
use fastcdc::v2020::StreamCDC;
use sha2::{Digest, Sha256};
use std::{fs::{self, File}, io::{BufReader, Read}, path::{Path, PathBuf}};

const CHUNK_MIN: usize = 128 * 1024;
const CHUNK_AVG: usize = 512 * 1024;

pub struct Options<'a> {
    pub app: &'a str,
    pub version: &'a str,
    pub notes: &'a str,
    pub critical: bool,
    pub keep: &'a [String],
}

pub fn keygen(path: &Path) -> Result<String> {
    let key = SigningKey::from_bytes(&swarmpatch_core::random_bytes());
    let mut o = fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let mut f = o.open(path).with_context(|| format!("couldn't create {} (does it already exist?)", path.display()))?;
    std::io::Write::write_all(&mut f, hex::encode(key.to_bytes()).as_bytes())?;
    Ok(hex::encode(key.verifying_key().to_bytes()))
}

pub fn load_key(path: &Path) -> Result<SigningKey> {
    let s = fs::read_to_string(path).with_context(|| format!("couldn't read {}", path.display()))?;
    let b: [u8; 32] = hex::decode(s.trim()).ok().and_then(|v| v.try_into().ok()).context("the key file is corrupt")?;
    Ok(SigningKey::from_bytes(&b))
}

pub fn chunk_path(app_dir: &Path, hash: &Sha) -> PathBuf {
    let h = hash.to_string();
    app_dir.join("chunks").join(&h[..2]).join(h)
}

pub fn manifest_path(app_dir: &Path, seq: u64) -> PathBuf {
    app_dir.join("manifests").join(format!("{seq}.json"))
}

pub fn latest_sequence(app_dir: &Path) -> Result<u64> {
    let mut max = 0;
    let dir = app_dir.join("manifests");
    if dir.exists() {
        for e in fs::read_dir(dir)? {
            let p = e?.path();
            if p.extension().is_some_and(|e| e == "json") {
                max = max.max(p.file_stem().and_then(|s| s.to_str()).and_then(|s| s.parse().ok()).unwrap_or(0));
            }
        }
    }
    Ok(max)
}

fn walk(root: &Path, rel: &str, out: &mut Vec<String>) -> Result<()> {
    for e in fs::read_dir(root.join(rel))? {
        let e = e?;
        let name = e.file_name().into_string().ok().context("a file name isn't valid Unicode")?;
        if (rel.is_empty() && (name.eq_ignore_ascii_case(STATE_DIR) || name.eq_ignore_ascii_case(MARKER)))
            // Leftovers of development: either recreated on the user's computer anyway, or unnecessary.
            || name == "__pycache__" || name == ".git"
            // Debugging folders that Unity creates and marks as "do not ship".
            || name.ends_with("_BackUpThisFolder_ButDontShipItWithYourGame")
            || name.ends_with("_BurstDebugInformation_DoNotShip")
        {
            continue;
        }
        let path = if rel.is_empty() { name } else { format!("{rel}/{name}") };
        let t = e.file_type()?;
        ensure!(!t.is_symlink(), "symbolic links are not supported: {path}");
        if t.is_dir() { walk(root, &path, out)? } else { out.push(path) }
    }
    Ok(())
}

/// Files whose name (in English or Turkish) suggests that they change on the user's computer.
pub fn looks_like_user_data(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_lowercase();
    [".db", ".sqlite", ".sqlite3", ".log", ".sav", ".save"].iter().any(|e| name.ends_with(e))
        || ["settings", "config", "preferences", "prefs", "ayar", "ayarlar"].iter().any(|n| name.split('.').next() == Some(*n))
}

/// Files that need permission to run on Linux and macOS: ELF and Mach-O programs, and scripts that start
/// with `#!`. Windows doesn't know this permission and zip files lose it, so we look at the contents.
fn is_program(src: &Path) -> Result<bool> {
    let mut b = Vec::new();
    File::open(src)?.take(4).read_to_end(&mut b)?;
    Ok(b.starts_with(b"#!") || [*b"\x7fELF", [0xcf, 0xfa, 0xed, 0xfe], [0xca, 0xfe, 0xba, 0xbe]].iter().any(|m| b == m))
}

/// Splits a file based on its content: even if data is inserted in the middle, the chunks after it stay
/// the same, so an update downloads only what really changed.
fn split(src: &Path, app_dir: &Path) -> Result<(Vec<ChunkRef>, Sha)> {
    let (mut out, mut whole) = (Vec::new(), Sha256::new());
    for c in StreamCDC::new(BufReader::new(File::open(src)?), CHUNK_MIN, CHUNK_AVG, CHUNK_MAX) {
        let data = c.map_err(std::io::Error::from)?.data;
        whole.update(&data);
        let r = ChunkRef { hash: Sha::of(&data), len: data.len() as u32 };
        out.push(r);
        let dst = chunk_path(app_dir, &r.hash);
        if fs::metadata(&dst).is_ok_and(|m| m.len() == data.len() as u64) { continue }
        fs::create_dir_all(dst.parent().unwrap())?;
        let tmp = dst.with_extension("tmp");
        fs::write(&tmp, data)?;
        fs::rename(tmp, dst)?;
    }
    Ok((out, Sha(whole.finalize().into())))
}

/// Splits the files, writes them under `out/<app>`, adds the signed manifest last, and also puts it into
/// the folder to be distributed: that is how the library knows which version it is.
pub fn publish(build: &Path, out: &Path, key: &SigningKey, o: &Options) -> Result<Manifest> {
    ensure!(swarmpatch_core::valid_app_name(o.app), "the app name may only contain a-z, 0-9, - and _");
    let app_dir = out.join(o.app);
    let mut paths = Vec::new();
    walk(build, "", &mut paths).with_context(|| format!("couldn't read {}", build.display()))?;
    paths.sort();
    ensure!(!paths.is_empty(), "the folder {} is empty", build.display());
    for e in o.keep {
        ensure!(paths.contains(e), "there is no such file in the folder: {e}");
    }
    let secret = hex::encode(key.to_bytes());
    let mut files = Vec::new();
    for path in paths {
        let src = build.join(&path);
        let small = fs::metadata(&src)?.len() < 256;
        ensure!(!(small && fs::read(&src)?.trim_ascii() == secret.as_bytes()),
            "STOPPED: your secret key is inside the folder that you are publishing ({path}). Move it out of the folder.");
        let (chunks, sha256) = split(&src, &app_dir).with_context(|| format!("couldn't process {path}"))?;
        #[allow(unused_mut)]
        let mut exec = is_program(&src)?;
        #[cfg(unix)]
        { exec |= std::os::unix::fs::PermissionsExt::mode(&fs::metadata(&src)?.permissions()) & 0o111 != 0; }
        let size = chunks.iter().map(|c| c.len as u64).sum();
        files.push(FileEntry { size, sha256, exec, keep: o.keep.contains(&path), path, chunks });
    }
    let m = Manifest {
        format: 2, app: o.app.into(), version: o.version.into(), sequence: latest_sequence(&app_dir)? + 1,
        critical: o.critical, notes: o.notes.into(), created: swarmpatch_core::now(), files,
    };
    let signed = serde_json::to_vec(&SignedManifest::sign(&m, key)?)?;
    let dst = manifest_path(&app_dir, m.sequence);
    fs::create_dir_all(dst.parent().unwrap())?;
    fs::write(build.join(MARKER), &signed).context("couldn't write the version file to the build folder")?;
    let tmp = dst.with_extension("tmp");
    fs::write(&tmp, signed)?;
    fs::rename(tmp, dst)?;
    Ok(m)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn insertion_changes_few_chunks() {
        let d = tempfile::tempdir().unwrap();
        let mut x = 1u64;
        let mut data: Vec<u8> = (0..12_000_000).map(|_| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; x as u8 }).collect();
        let p = d.path().join("a");
        fs::write(&p, &data).unwrap();
        let (old, whole) = split(&p, d.path()).unwrap();
        assert_eq!(whole, Sha::of(&data));
        data.splice(5_000_000..5_000_000, *b"new data");
        fs::write(&p, &data).unwrap();
        let (new, _) = split(&p, d.path()).unwrap();
        let old: HashSet<_> = old.into_iter().map(|c| c.hash).collect();
        let changed = new.iter().filter(|c| !old.contains(&c.hash)).count();
        assert!(changed <= 3, "{changed}/{} chunks changed", new.len());
    }

    #[test]
    fn secret_key_is_never_published() {
        let d = tempfile::tempdir().unwrap();
        let (b, out) = (d.path().join("b"), d.path().join("o"));
        fs::create_dir_all(&b).unwrap();
        fs::write(b.join("program.py"), "print(1)").unwrap();
        keygen(&b.join("my-key.txt")).unwrap();
        let key = load_key(&b.join("my-key.txt")).unwrap();
        let o = Options { app: "a", version: "1", notes: "", critical: false, keep: &[] };
        assert!(publish(&b, &out, &key, &o).unwrap_err().to_string().contains("secret key"));
        assert_eq!(latest_sequence(&out.join("a")).unwrap(), 0);
        fs::rename(b.join("my-key.txt"), d.path().join("my-key.txt")).unwrap();
        let m = publish(&b, &out, &key, &o).unwrap();
        assert_eq!((m.sequence, m.files.len()), (1, 1));
        // In the second release, the version file that was put into the folder isn't listed itself.
        assert_eq!(publish(&b, &out, &key, &o).unwrap().files.len(), 1);
    }

    #[test]
    fn programs_are_recognized() {
        let d = tempfile::tempdir().unwrap();
        for (content, expected) in [(&b"\x7fELF\x02"[..], true), (b"\xcf\xfa\xed\xfe\x07", true), (b"\xca\xfe\xba\xbe\0", true),
            (b"#!/bin/sh\n", true), (b"MZ\x90\0", false), (b"#", false), (b"", false), (b"text", false)] {
            fs::write(d.path().join("x"), content).unwrap();
            assert_eq!(is_program(&d.path().join("x")).unwrap(), expected, "{content:?}");
        }
    }

    #[test]
    fn user_files() {
        for p in ["data/game.db", "Settings.json", "ayarlar.json", "config.ini", "x.log"] { assert!(looks_like_user_data(p), "{p}") }
        for p in ["program.exe", "configurator.dll", "data/map.dat", "blog"] { assert!(!looks_like_user_data(p), "{p}") }
    }
}
