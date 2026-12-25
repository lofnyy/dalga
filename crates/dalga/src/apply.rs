//! Hazır sürümü yerine koyar. Her adım günlüğe yazılır; elektrik kesilse bile sonraki
//! açılışta ya tamamen eski ya tamamen yeni sürüm bulunur. Değişen bir dosya hiçbir an
//! ortadan kaybolmaz: yenisi eskisinin yerine tek adımda geçer.
use crate::state::{read_json, Failure, Install, Ready, Staged};
use anyhow::{ensure, Context, Result};
use dalga_core::{manifest::check_path, FileEntry, Manifest, Sha};
use serde::{Deserialize, Serialize};
use std::{collections::{HashMap, HashSet}, fs, io, path::{Path, PathBuf}, time::Duration};

#[derive(Serialize, Deserialize)]
struct Journal {
    seq: u64,
    /// Yeni sürümde olmayan dosyalar.
    remove: Vec<String>,
    /// Hazırlıktan gelecek dosyalar ve eskisi olup olmadığı.
    place: Vec<(String, bool)>,
}

/// Virüs tarayıcıları yeni dosyayı kısa süre kilitleyebildiği için birkaç kez dener.
fn patiently(what: &Path, mut f: impl FnMut() -> io::Result<()>) -> Result<()> {
    #[cfg(test)]
    tests::power_cut()?;
    let mut wait = 20;
    loop {
        match f() {
            Ok(()) => return Ok(()),
            Err(e) if wait > 700 || e.kind() == io::ErrorKind::NotFound =>
                return Err(e).with_context(|| format!("değiştirilemedi: {}", what.display())),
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

/// `from`, `to`'nun yerine geçer. `to` çalışan bir program ya da yüklü bir kütüphaneyse
/// Windows üzerine yazdırmaz ama kenara çekilmesine izin verir.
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
        let aside = i.state.join("trash").join(hex::encode(dalga_core::random_bytes::<8>()));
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

/// Yarım kalmış bir kurulumu geri alır ya da temizler.
pub fn recover(i: &Install) -> Result<()> {
    let jp = journal_path(i);
    if jp.exists() {
        let j: Journal = read_json(&jp).context("kurulum günlüğü bozuk")?;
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
            // Yeni içerik hazırlıkta da kalsın ki yeniden indirmek gerekmesin. Yedek varsa her
            // durumda geri konur: önceki geri alma da tam burada yarıda kalmış olabilir.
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
    // Hâlâ çalışan bir dosya silinemeyebilir; sonraki açılışta silinir.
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

/// İnen dosyaların tamamını diskten yeniden okuyup imzalı SHA-256'larıyla karşılaştırır.
pub fn verify_staged(i: &Install, m: &Manifest, paths: &[String]) -> Result<Vec<Staged>> {
    let root = i.stage_dir(m.sequence).join("files");
    m.files.iter().filter(|f| paths.contains(&f.path)).map(|f| {
        fs::File::options().write(true).open(root.join(&f.path))?.sync_all()?;
        ensure!(Sha::of_file(&root.join(&f.path))? == f.sha256, "inen dosyanın SHA-256'sı tutmuyor: {}", f.path);
        Staged::of(&root, &f.path)
    }).collect()
}

/// Yedeğe alınan dosya elle değiştirilmişse (kullanıcının ayarı, geliştiricinin eski kopyada
/// yazdığı kod) yedekler silinince kaybolmasın. Büyük dosyalar kurulumu uzatmasın diye geçilir.
fn keep_changed(i: &Install, seq: u64, p: &str, was: Option<&&FileEntry>) -> Result<()> {
    let b = i.backup_dir().join(p);
    if fs::metadata(&b)?.len() > 64 << 20 || was.is_some_and(|f| Sha::of_file(&b).is_ok_and(|h| h == f.sha256)) {
        return Ok(());
    }
    let to = i.state.join("degisen").join(seq.to_string()).join(p);
    fs::create_dir_all(to.parent().unwrap())?;
    let _ = fs::remove_file(&to); // yarıda kalmış önceki denemeden
    patiently(&to, || fs::hard_link(&b, &to).or_else(|_| fs::copy(&b, &to).map(drop)))
}

/// Program en sona kalsın: kesinti olursa eski program açılıp işi tamamlayabilir.
fn order(path: &str) -> u8 {
    let p = path.to_lowercase();
    if p.ends_with(".exe") { 2 } else if [".dll", ".so", ".dylib"].iter().any(|e| p.ends_with(e)) { 1 } else { 0 }
}

/// Hazır sürüm varsa kurar. Çağıran `Install::alone` kilidini tutmalı.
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
            let _ = i.save("failure.json", &Failure { seq: m.sequence, count, at: dalga_core::now(), error: format!("{e:#}") });
            Err(e)
        }
    }
}

fn install(i: &Install, ready: &Ready, m: &Manifest) -> Result<()> {
    let old = i.installed().map(|(_, m)| m);
    let staged = i.stage_dir(m.sequence).join("files");
    let is_staged = |p: &str| ready.staged.iter().find(|s| s.path == p);

    // Son kontrol. Dosyalar hazırlanırken SHA-256 ile doğrulandı; o günden beri boyu ve
    // tarihi değişen olduysa yeniden doğrulanır.
    let check = || -> Result<()> {
        for f in &m.files {
            match is_staged(&f.path) {
                Some(s) if Staged::of(&staged, &f.path)? == *s => {}
                Some(_) => ensure!(Sha::of_file(&staged.join(&f.path))? == f.sha256, "hazırlanan dosya bozulmuş: {}", f.path),
                None => ensure!(i.file(&f.path).is_file(), "dosya eksik: {}", f.path),
            }
        }
        Ok(())
    };
    if let Err(e) = check() {
        // Hazırlığı iptal et; sonraki yoklamada eksikler yeniden iner.
        let _ = fs::remove_file(i.ready_path());
        return Err(e);
    }

    let was: HashMap<String, &FileEntry> = old.iter().flat_map(|o| &o.files).map(|f| (f.path.to_lowercase(), f)).collect();
    let keep: HashSet<String> = m.files.iter().map(|f| f.path.to_lowercase()).collect();
    let mut place: Vec<(String, bool)> = ready.staged.iter().map(|s| (s.path.clone(), i.file(&s.path).is_file())).collect();
    place.sort_by_key(|p| order(&p.0));
    // Yalnızca eski sürümün kendi dosyaları silinir; kullanıcının dosyalarına dokunulmaz.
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
                // Listede işaretsiz olsa bile eskisi çalıştırılabiliyorsa yenisi de çalışsın; yoksa
                // program bir daha açılamaz.
                let listed = m.files.iter().any(|f| &f.path == p && f.exec);
                if (listed || runs(&i.file(p))) && !runs(&staged.join(p)) {
                    fs::set_permissions(staged.join(p), fs::Permissions::from_mode(0o755))?;
                }
            }
            if *had {
                let b = i.backup_dir().join(p);
                fs::create_dir_all(b.parent().unwrap())?;
                // İkinci bir ad vermek yeter. Bunu bilmeyen disklerde (FAT32) taşınır.
                if fs::hard_link(i.file(p), &b).is_err() { mv(&i.file(p), &b)? }
                keep_changed(i, m.sequence, p, was.get(&p.to_lowercase()))?;
            }
            swap(i, &staged.join(p), &i.file(p))?;
        }
        // Bu yazma, kurulumun kesinleştiği andır.
        i.write_atomic(&i.marker(), &serde_json::to_vec(&ready.signed)?)
    };
    if let Err(e) = work() {
        #[cfg(test)]
        if tests::is_cut() { return Err(e) }
        rollback(i, &j).context("geri alma da başarısız; sonraki açılışta yeniden denenecek")?;
        fs::remove_file(journal_path(i))?;
        return Err(e.context("kurulum geri alındı"));
    }
    patiently(&journal_path(i), || fs::remove_file(journal_path(i)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Config;
    use dalga_core::{ChunkRef, FileEntry, SignedManifest};
    use ed25519_dalek::SigningKey;
    use std::cell::Cell;

    thread_local!(static STEPS: Cell<Option<usize>> = const { Cell::new(None) });

    /// Belirlenen sayıda dosya işleminden sonra elektrik kesilmiş gibi davranır.
    pub fn power_cut() -> Result<()> {
        match STEPS.get() {
            Some(0) => anyhow::bail!("elektrik kesildi"),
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
            path: (*p).into(), size: s.len() as u64, sha256: Sha::of(s.as_bytes()), exec: false, keep: *p == "tercih.ini",
            chunks: vec![ChunkRef { hash: Sha::of(s.as_bytes()), len: s.len() as u32 }],
        }).collect();
        SignedManifest::sign(&Manifest {
            format: 2, app: "t".into(), version: seq.to_string(), sequence: seq, critical: false,
            notes: String::new(), created: 0, files,
        }, k).unwrap()
    }

    /// v1 kurulu, v2 hazır. v2: a ve p.exe değişti, b silindi, "k" klasörü dosyaya döndü, y/yeni
    /// eklendi. tercih.ini artık dağıtılmıyor ama kullanıcınındır.
    fn setup() -> (tempfile::TempDir, Install) {
        let d = tempfile::tempdir().unwrap();
        let k = SigningKey::from_bytes(&[3; 32]);
        let cfg = Config { app: "t".into(), server: "http://x".into(), public_key: hex::encode(k.verifying_key().to_bytes()) };
        let i = Install::open(d.path(), cfg).unwrap();
        let v1 = [("a", "eski"), ("p.exe", "program1"), ("b", "silinecek"), ("k/ic", "klasör"), ("sabit", "aynı"), ("tercih.ini", "x=1")];
        for (p, s) in v1 { put(&i.file(p), s); }
        put(&i.file("kayit.sav"), "oyuncu");
        fs::write(i.marker(), serde_json::to_vec(&signed(&k, 1, &v1)).unwrap()).unwrap();
        let v2 = [("a", "yeni"), ("p.exe", "program2"), ("k", "dosya"), ("y/yeni", "ek"), ("sabit", "aynı")];
        let st = i.stage_dir(2).join("files");
        for (p, s) in &v2[..4] { put(&st.join(p), s); }
        let staged = v2[..4].iter().map(|(p, _)| Staged::of(&st, p).unwrap()).collect();
        i.save("ready.json", &Ready { signed: signed(&k, 2, &v2), staged }).unwrap();
        (d, i)
    }

    fn read(i: &Install, p: &str) -> Option<String> { fs::read_to_string(i.file(p)).ok() }
    fn is_old(i: &Install) -> bool {
        read(i, "a").as_deref() == Some("eski") && read(i, "p.exe").as_deref() == Some("program1") && read(i, "b").is_some()
            && read(i, "k/ic").is_some() && read(i, "y/yeni").is_none() && i.installed().unwrap().1.sequence == 1
    }
    fn is_new(i: &Install) -> bool {
        read(i, "a").as_deref() == Some("yeni") && read(i, "p.exe").as_deref() == Some("program2") && read(i, "b").is_none()
            && read(i, "k").as_deref() == Some("dosya") && read(i, "y/yeni").is_some() && i.installed().unwrap().1.sequence == 2
    }
    fn untouched(i: &Install) -> bool {
        read(i, "kayit.sav").as_deref() == Some("oyuncu") && read(i, "tercih.ini").as_deref() == Some("x=1")
    }

    #[test]
    fn kurar_ve_kullanici_dosyalarina_dokunmaz() {
        let (_d, i) = setup();
        assert!(i.pending());
        assert_eq!(apply(&i).unwrap().unwrap().sequence, 2);
        assert!(is_new(&i) && untouched(&i) && !i.pending());
        assert!(!i.backup_dir().exists() && !i.stage_dir(2).exists());
        assert!(apply(&i).unwrap().is_none());
    }

    #[test]
    fn her_adimda_elektrik_kesintisi() {
        let mut steps = 0;
        for cut in 0.. {
            let (_d, i) = setup();
            STEPS.set(Some(cut));
            let done = apply(&i).is_ok();
            let left = STEPS.replace(None).unwrap();
            if done { steps = cut - left; break }
            // Program (ve değişen her dosya) hiçbir an ortadan kaybolmamalı.
            assert!(read(&i, "p.exe").is_some() && read(&i, "a").is_some(), "kesinti {cut}: dosya kayboldu");
            // Kurtarma sırasında ikinci bir kesinti de olabilir.
            for again in 0..4 {
                STEPS.set(Some(again));
                let _ = recover(&i);
                STEPS.set(None);
                assert!(read(&i, "p.exe").is_some(), "kesinti {cut}+{again}: program kayboldu");
            }
            recover(&i).unwrap();
            assert!((is_old(&i) || is_new(&i)) && untouched(&i), "kesinti {cut}: karışık sürüm kaldı");
            apply(&i).unwrap();
            assert!(is_new(&i) && untouched(&i), "kesinti {cut}: tekrar deneme başarısız");
        }
        // Günlük + 2 silme + 4 yerleştirme + sürüm kaydı + günlüğü silme: kesinti her adımda denendi.
        assert!(steps >= 9, "yalnızca {steps} adım denendi");
    }

    #[test]
    fn elle_degistirilen_dosya_saklanir() {
        for cut in 0.. {
            let (_d, i) = setup();
            // Üzerine yazılacak, silinecek ve yeni sürümün getirdiğiyle aynı adda olan dosyalar.
            let mine = [("a", "elle yazıldı"), ("b", "bu da"), ("y/yeni", "kullanıcının")];
            for (p, s) in mine { put(&i.file(p), s) }
            let kept = |p: &str| fs::read_to_string(i.state.join("degisen/2").join(p)).ok();
            STEPS.set(Some(cut));
            let done = apply(&i).is_ok();
            STEPS.set(None);
            for (p, s) in mine {
                let backup = fs::read_to_string(i.backup_dir().join(p)).ok();
                assert!([read(&i, p), kept(p), backup].contains(&Some(s.into())), "kesinti {cut}: {p} kayboldu");
            }
            if !done { apply(&i).unwrap(); }
            assert!(is_new(&i) && untouched(&i));
            for (p, s) in mine { assert_eq!(kept(p).as_deref(), Some(s), "kesinti {cut}: {p}") }
            assert!(kept("p.exe").is_none() && kept("k/ic").is_none(), "değişmemiş dosya saklanmış");
            if done { return }
        }
    }

    #[test]
    fn bozuk_hazirlik_kurulmaz() {
        let (_d, i) = setup();
        put(&i.stage_dir(2).join("files/a"), "virus");
        assert!(apply(&i).is_err());
        assert!(is_old(&i) && i.ready().is_none() && i.failure().count == 1);
    }

    #[test]
    fn inen_dosya_sha256_ile_dogrulanir() {
        let (_d, i) = setup();
        let (r, m) = i.ready().unwrap();
        let paths: Vec<String> = r.staged.iter().map(|s| s.path.clone()).collect();
        assert_eq!(verify_staged(&i, &m, &paths).unwrap().len(), 4);
        put(&i.stage_dir(2).join("files/p.exe"), "program3");
        assert!(verify_staged(&i, &m, &paths).unwrap_err().to_string().contains("SHA-256"));
    }

    #[cfg(windows)]
    #[test]
    fn acik_dosya_geri_alinir() {
        use std::os::windows::fs::OpenOptionsExt;
        let (_d, i) = setup();
        // Oyun motorları veri dosyalarını böyle, silinemez biçimde açık tutar.
        let f = fs::File::options().read(true).share_mode(1).open(i.file("a")).unwrap();
        assert!(apply(&i).is_err());
        assert!(is_old(&i) && i.failure().count == 1);
        drop(f);
        assert!(apply(&i).unwrap().is_some() && is_new(&i) && i.failure().count == 0);
    }

    #[cfg(unix)]
    #[test]
    fn calistirma_izni_korunur() {
        use std::os::unix::fs::PermissionsExt;
        let (_d, i) = setup();
        fs::set_permissions(i.file("p.exe"), fs::Permissions::from_mode(0o755)).unwrap();
        apply(&i).unwrap().unwrap();
        let runs = |p: &str| fs::metadata(i.file(p)).unwrap().permissions().mode() & 0o111 != 0;
        assert!(is_new(&i) && runs("p.exe") && !runs("a"));
    }

    /// Çalışan programın kendisi de değiştirilebilir.
    #[cfg(windows)]
    #[test]
    fn calisan_program_degisir() {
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
