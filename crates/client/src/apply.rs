//! Hazır sürümü yerine koyar. Her adım günlüğe yazılır; elektrik kesilse bile
//! sonraki açılışta ya tamamen eski ya tamamen yeni sürüm bulunur.
use crate::state::{read_json, write_json, Install};
use anyhow::{ensure, Context, Result};
use dalga_core::{chunk, manifest::check_path, Manifest};
use serde::{Deserialize, Serialize};
use std::{fs, path::Path, time::Duration};

#[derive(Serialize, Deserialize)]
struct Journal {
    seq: u64,
    /// Yedeğe alınacak mevcut dosyalar (değişen + silinen).
    backup: Vec<String>,
    /// Hazırlık klasöründen gelecek dosyalar.
    place: Vec<String>,
}

/// Virüs tarayıcıları yeni dosyayı kısa süre kilitleyebildiği için birkaç kez dener.
pub fn rename(from: &Path, to: &Path) -> Result<()> {
    let mut wait = 20;
    loop {
        match fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) if wait > 1500 || e.kind() == std::io::ErrorKind::NotFound =>
                return Err(e).with_context(|| format!("{} taşınamadı", from.display())),
            Err(_) => std::thread::sleep(Duration::from_millis(wait)),
        }
        wait *= 2;
    }
}

fn mv(from: &Path, to: &Path) -> Result<()> {
    if let Some(p) = to.parent() {
        fs::create_dir_all(p)?;
    }
    rename(from, to)
}

fn remove_empty_parents(i: &Install, rel: &str) {
    let mut p = i.file(rel);
    while p.pop() && p != i.dir && p.starts_with(&i.dir) {
        if fs::remove_dir(&p).is_err() { break }
    }
}

/// Yarım kalmış bir kurulumu geri alır ya da temizler.
pub fn recover(i: &Install) -> Result<()> {
    let jp = i.state.join("journal.json");
    if jp.exists() {
        let j: Journal = read_json(&jp).context("kurulum günlüğü bozuk")?;
        for p in j.backup.iter().chain(&j.place) {
            check_path(p)?;
        }
        if i.installed().is_none_or(|(_, m)| m.sequence != j.seq) {
            rollback(i, &j)?;
        }
        fs::remove_file(&jp)?;
    }
    cleanup(i);
    Ok(())
}

fn rollback(i: &Install, j: &Journal) -> Result<()> {
    let staged = i.stage_dir(j.seq).join("files");
    for p in j.place.iter().rev() {
        // Hazırlıkta yoksa yerine konmuş demektir; geri al.
        if !staged.join(p).exists() && i.file(p).is_file() {
            mv(&i.file(p), &staged.join(p))?;
            remove_empty_parents(i, p);
        }
    }
    for p in j.backup.iter().rev() {
        let b = i.backup_dir().join(p);
        if b.exists() {
            mv(&b, &i.file(p))?;
        }
    }
    Ok(())
}

fn cleanup(i: &Install) {
    // Kendi exe'miz çalışırken silinemeyebilir; sonraki açılışta silinir.
    let _ = fs::remove_dir_all(i.backup_dir());
    let keep = i.ready().map(|(_, m)| m.sequence).filter(|s| i.installed().is_none_or(|(_, m)| *s > m.sequence));
    if keep.is_none() {
        let _ = fs::remove_file(i.state.join("ready.json"));
    }
    let done = i.installed().map_or(0, |(_, m)| m.sequence);
    if let Ok(rd) = fs::read_dir(i.state.join("staging")) {
        for e in rd.flatten() {
            let seq = e.file_name().to_str().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
            if seq <= done {
                let _ = fs::remove_dir_all(e.path());
            }
        }
    }
}

/// Hazır sürüm varsa kurar. Çağıran kilidi tutmalı ve oyun kapalı olmalı.
pub fn apply(i: &Install) -> Result<Option<Manifest>> {
    recover(i)?;
    let Some((ready, m)) = i.ready() else { return Ok(None) };
    let old = i.installed().map(|(_, m)| m);
    let staged = i.stage_dir(m.sequence).join("files");

    // Son kontrol: hazırlananlar hâlâ sağlam mı, dokunulmayanlar yerinde mi?
    let check = || -> Result<()> {
        for f in &m.files {
            if ready.staged.contains(&f.path) {
                let got = chunk::split_file(&staged.join(&f.path), |_, _| Ok(()))?;
                ensure!(got == f.chunks, "hazırlanan dosya bozulmuş: {}", f.path);
            } else {
                ensure!(fs::metadata(i.file(&f.path)).is_ok_and(|x| x.len() == f.size), "dosya eksik ya da değişmiş: {}", f.path);
            }
        }
        Ok(())
    };
    if let Err(e) = check() {
        // Hazırlığı iptal et; sonraki yoklamada eksikler yeniden iner.
        let _ = fs::remove_file(i.state.join("ready.json"));
        return Err(e);
    }

    let keep: std::collections::HashSet<String> = m.files.iter().map(|f| f.path.to_lowercase()).collect();
    let mut backup: Vec<String> = ready.staged.iter().filter(|p| i.file(p).is_file()).cloned().collect();
    // Yalnızca eski sürümün kendi dosyaları silinir; kayıt dosyalarına dokunulmaz.
    backup.extend(old.iter().flat_map(|o| &o.files).map(|f| f.path.clone())
        .filter(|p| !keep.contains(&p.to_lowercase()) && i.file(p).is_file()));
    let j = Journal { seq: m.sequence, backup, place: ready.staged.clone() };
    let jp = i.state.join("journal.json");
    write_json(&jp, &j)?;

    let swap = || -> Result<()> {
        for p in &j.backup {
            mv(&i.file(p), &i.backup_dir().join(p))?;
            remove_empty_parents(i, p);
        }
        for p in &j.place {
            #[cfg(unix)]
            if m.files.iter().any(|f| &f.path == p && f.exec) {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(staged.join(p), fs::Permissions::from_mode(0o755))?;
            }
            mv(&staged.join(p), &i.file(p))?;
        }
        // Bu yazma, kurulumun kesinleştiği andır.
        write_json(&i.state.join("installed.json"), &ready.signed)
    };
    if let Err(e) = swap() {
        rollback(i, &j).context("geri alma da başarısız; sonraki açılışta yeniden denenecek")?;
        fs::remove_file(&jp)?;
        return Err(e.context("kurulum geri alındı"));
    }
    fs::remove_file(&jp)?;
    cleanup(i);
    Ok(Some(m))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Ready;
    use dalga_core::{FileEntry, SignedManifest};
    use ed25519_dalek::SigningKey;

    fn put(p: &Path, s: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, s).unwrap();
    }

    fn signed(k: &SigningKey, seq: u64, files: &[(&str, &str)]) -> SignedManifest {
        let files = files.iter().map(|(p, s)| FileEntry {
            path: (*p).into(), size: s.len() as u64, exec: false,
            chunks: vec![dalga_core::ChunkRef { hash: chunk::hash(s.as_bytes()), len: s.len() as u32 }],
        }).collect();
        SignedManifest::sign(&Manifest {
            format: 1, app: "t".into(), version: seq.to_string(), sequence: seq, critical: false,
            notes: String::new(), created: 0, files,
        }, k).unwrap()
    }

    /// v1 kurulu, v2 hazır. v2: a değişti, b silindi, "k" klasöründen dosyaya döndü, y/yeni eklendi.
    fn setup() -> (tempfile::TempDir, Install) {
        let d = tempfile::tempdir().unwrap();
        let k = SigningKey::from_bytes(&[3; 32]);
        let pk = hex::encode(k.verifying_key().to_bytes());
        put(&d.path().join("dalga.json"), &format!(r#"{{"app":"t","server":"http://x","public_key":"{pk}"}}"#));
        let i = Install::open(d.path()).unwrap();
        for (p, s) in [("a", "eski"), ("b", "silinecek"), ("k/ic", "klasör"), ("sabit", "aynı"), ("kayit.sav", "oyuncu")] {
            put(&i.file(p), s);
        }
        write_json(&i.state.join("installed.json"),
            &signed(&k, 1, &[("a", "eski"), ("b", "silinecek"), ("k/ic", "klasör"), ("sabit", "aynı")])).unwrap();
        let st = i.stage_dir(2).join("files");
        for (p, s) in [("a", "yeni"), ("k", "dosya"), ("y/yeni", "ek")] { put(&st.join(p), s); }
        write_json(&i.state.join("ready.json"), &Ready {
            signed: signed(&k, 2, &[("a", "yeni"), ("k", "dosya"), ("y/yeni", "ek"), ("sabit", "aynı")]),
            staged: vec!["a".into(), "k".into(), "y/yeni".into()],
        }).unwrap();
        (d, i)
    }

    fn read(i: &Install, p: &str) -> Option<String> { fs::read_to_string(i.file(p)).ok() }
    fn is_old(i: &Install) -> bool {
        read(i, "a").as_deref() == Some("eski") && read(i, "b").is_some() && read(i, "k/ic").is_some() && read(i, "y/yeni").is_none()
    }
    fn is_new(i: &Install) -> bool {
        read(i, "a").as_deref() == Some("yeni") && read(i, "b").is_none() && read(i, "k").as_deref() == Some("dosya") && read(i, "y/yeni").is_some()
    }

    #[test]
    fn kurar_ve_kayitlara_dokunmaz() {
        let (_d, i) = setup();
        assert_eq!(apply(&i).unwrap().unwrap().sequence, 2);
        assert!(is_new(&i));
        assert_eq!(read(&i, "kayit.sav").as_deref(), Some("oyuncu"));
        assert!(!i.backup_dir().exists() && !i.stage_dir(2).exists());
        assert!(apply(&i).unwrap().is_none());
    }

    #[test]
    fn her_adimda_kesinti_geri_alinir() {
        // 3 yedekleme (a, b, k/ic) + 3 yerleştirme = 6 taşıma; her birinden sonra kesinti.
        for cut in 0..=6 {
            let (_d, i) = setup();
            let j = Journal { seq: 2, backup: ["a", "b", "k/ic"].map(String::from).into(), place: ["a", "k", "y/yeni"].map(String::from).into() };
            write_json(&i.state.join("journal.json"), &j).unwrap();
            for (n, p) in j.backup.iter().enumerate() {
                if n < cut { mv(&i.file(p), &i.backup_dir().join(p)).unwrap(); remove_empty_parents(&i, p); }
            }
            for (n, p) in j.place.iter().enumerate() {
                if n + 3 < cut { mv(&i.stage_dir(2).join("files").join(p), &i.file(p)).unwrap(); }
            }
            recover(&i).unwrap();
            assert!(is_old(&i), "kesinti {cut}: eski sürüm geri gelmedi");
            assert_eq!(apply(&i).unwrap().unwrap().sequence, 2, "kesinti {cut}");
            assert!(is_new(&i), "kesinti {cut}: tekrar deneme başarısız");
        }
    }

    #[test]
    fn bozuk_hazirlik_kurulmaz() {
        let (_d, i) = setup();
        put(&i.stage_dir(2).join("files/a"), "virus");
        assert!(apply(&i).is_err());
        assert!(is_old(&i) && i.ready().is_none());
    }

    #[cfg(windows)]
    #[test]
    fn kilitli_dosya_geri_alinir() {
        use std::os::windows::fs::OpenOptionsExt;
        let (_d, i) = setup();
        let f = fs::File::options().read(true).share_mode(1).open(i.file("k/ic")).unwrap();
        assert!(apply(&i).is_err());
        drop(f);
        assert!(is_old(&i));
        assert!(apply(&i).unwrap().is_some() && is_new(&i));
    }
}
