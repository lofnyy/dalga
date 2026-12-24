//! Sürüm yayınlama. Geliştiricinin makinesinde çalışır; gizli anahtar sunucuya gitmez.
use anyhow::{ensure, Context, Result};
use dalga_core::{chunk, manifest::STATE_DIR, FileEntry, Manifest, SignedManifest};
use ed25519_dalek::SigningKey;
use std::{fs, path::{Path, PathBuf}};

pub struct Options<'a> {
    pub app: &'a str,
    pub version: &'a str,
    pub notes: &'a str,
    pub critical: bool,
    pub exec: &'a [String],
}

pub fn keygen(path: &Path) -> Result<String> {
    let key = SigningKey::from_bytes(&dalga_core::random_bytes());
    let mut o = fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let mut f = o.open(path).with_context(|| format!("{} oluşturulamadı (zaten var mı?)", path.display()))?;
    std::io::Write::write_all(&mut f, hex::encode(key.to_bytes()).as_bytes())?;
    Ok(hex::encode(key.verifying_key().to_bytes()))
}

pub fn load_key(path: &Path) -> Result<SigningKey> {
    let s = fs::read_to_string(path).with_context(|| format!("{} okunamadı", path.display()))?;
    let b: [u8; 32] = hex::decode(s.trim()).ok().and_then(|v| v.try_into().ok()).context("anahtar dosyası bozuk")?;
    Ok(SigningKey::from_bytes(&b))
}

pub fn chunk_path(app_dir: &Path, hash: &str) -> PathBuf {
    app_dir.join("chunks").join(&hash[..2]).join(hash)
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
        let name = e.file_name().into_string().ok().context("dosya adı Unicode değil")?;
        // Unity'nin "dağıtmayın" diye ürettiği hata ayıklama klasörleri.
        if (rel.is_empty() && name.eq_ignore_ascii_case(STATE_DIR))
            || name.ends_with("_BackUpThisFolder_ButDontShipItWithYourGame")
            || name.ends_with("_BurstDebugInformation_DoNotShip")
        {
            continue;
        }
        let path = if rel.is_empty() { name } else { format!("{rel}/{name}") };
        let t = e.file_type()?;
        ensure!(!t.is_symlink(), "sembolik bağ desteklenmiyor: {path}");
        if t.is_dir() { walk(root, &path, out)? } else { out.push(path) }
    }
    Ok(())
}

/// Dosyaları parçalar, `out/<app>` altına yazar ve imzalı manifesti en son ekler.
pub fn publish(build: &Path, out: &Path, key: &SigningKey, o: &Options) -> Result<Manifest> {
    ensure!(dalga_core::valid_app_name(o.app), "uygulama adı yalnızca a-z, 0-9, - ve _ içerebilir");
    let app_dir = out.join(o.app);
    let mut paths = Vec::new();
    walk(build, "", &mut paths)?;
    paths.sort();
    ensure!(!paths.is_empty(), "{} klasörü boş", build.display());
    for e in o.exec {
        ensure!(paths.contains(e), "--exec dosyası bulunamadı: {e}");
    }
    let mut files = Vec::new();
    for path in paths {
        let src = build.join(&path);
        let chunks = chunk::split_file(&src, |c, data| {
            let dst = chunk_path(&app_dir, &c.hash);
            if fs::metadata(&dst).is_ok_and(|m| m.len() == data.len() as u64) {
                return Ok(());
            }
            fs::create_dir_all(dst.parent().unwrap())?;
            let tmp = dst.with_extension("tmp");
            fs::write(&tmp, data)?;
            Ok(fs::rename(tmp, dst)?)
        }).with_context(|| format!("{path} işlenemedi"))?;
        #[allow(unused_mut)]
        let mut exec = o.exec.contains(&path);
        #[cfg(unix)]
        { exec |= std::os::unix::fs::PermissionsExt::mode(&fs::metadata(&src)?.permissions()) & 0o111 != 0; }
        files.push(FileEntry { size: chunks.iter().map(|c| c.len as u64).sum(), path, exec, chunks });
    }
    let m = Manifest {
        format: 1, app: o.app.into(), version: o.version.into(), sequence: latest_sequence(&app_dir)? + 1,
        critical: o.critical, notes: o.notes.into(), created: dalga_core::now(), files,
    };
    let signed = SignedManifest::sign(&m, key)?;
    let dst = manifest_path(&app_dir, m.sequence);
    fs::create_dir_all(dst.parent().unwrap())?;
    let tmp = dst.with_extension("tmp");
    fs::write(&tmp, serde_json::to_vec(&signed)?)?;
    fs::rename(tmp, dst)?;
    Ok(m)
}
