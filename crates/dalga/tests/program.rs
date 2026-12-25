//! Gerçek bir program açılır, güncellemeyi alır, kapanır ve yeni sürümüyle geri gelir.
mod ortak;

use ortak::*;
use std::{fs, path::{Path, PathBuf}, process::Command, time::Duration};

struct Case { w: World, dir: PathBuf, exe: PathBuf, log: PathBuf, cwd: PathBuf }

/// `dll`: program kütüphaneyi yanındaki dosyadan yükler; değilse kütüphane programın içindedir.
fn case(dll: bool) -> Case {
    let w = World::seeds(1);
    let target = std::env::current_exe().unwrap().ancestors().find(|p| p.join("examples").is_dir()).unwrap().to_path_buf();
    let ext = std::env::consts::EXE_SUFFIX;
    let name = format!("Oyun Programı{ext}");
    let lib = format!("{}dalga{}", std::env::consts::DLL_PREFIX, std::env::consts::DLL_SUFFIX);
    let key = hex::encode(w.key.verifying_key().to_bytes());
    for v in [1u64, 2] {
        let b = w.root.join(format!("build{v}"));
        put(b.join("ayar.txt"), format!("{} {key}", w.url).as_bytes());
        put(b.join("surum.txt"), v.to_string().as_bytes());
        put(b.join("veri.bin"), &noise(v, 1_000_000));
        let mut files = vec![(target.join("examples").join(format!("deneme_programi{ext}")), &name)];
        if dll { files.push((library(&target, &lib), &lib)) }
        for (from, to) in files {
            fs::copy(&from, b.join(to)).unwrap_or_else(|e| panic!("{}: {e}", from.display()));
            // Yeni sürümün programı ve kütüphanesi de değişmiş olsun (macOS'ta imzayı bozardı).
            if v == 2 && !cfg!(target_vendor = "apple") {
                std::io::Write::write_all(&mut fs::File::options().append(true).open(b.join(to)).unwrap(), b"v2").unwrap();
            }
        }
    }
    w.publish(1);
    // Yardımcıya giden yolda boşluk, virgül, ayraç ve Türkçe harf bulunsun.
    let dir = w.root.join("Oyunlarım, (yeni) klasör");
    copy(&w.build(1), &dir);
    let cwd = w.root.join("çalışma yeri");
    fs::create_dir(&cwd).unwrap();
    w.publish(2);
    Case { exe: dir.join(name), dir, log: w.root.join("günlük.txt"), cwd, w }
}

/// Cargo'nun, sürümüne göre farklı yerlere koyduğu kütüphanenin en yenisi.
fn library(target: &Path, name: &str) -> PathBuf {
    let mut all = vec![target.join(name), target.join("deps").join(name)];
    for e in fs::read_dir(target.join("build/dalga")).into_iter().flatten().flatten() { all.push(e.path().join("out").join(name)) }
    all.into_iter().filter(|p| p.is_file()).max_by_key(|p| fs::metadata(p).unwrap().modified().unwrap()).expect("dalga kütüphanesi derlenmemiş")
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for e in fs::read_dir(from).unwrap().flatten() { fs::copy(e.path(), to.join(e.file_name())).unwrap(); }
}

impl Case {
    fn run(&self, mode: &str) {
        let s = Command::new(&self.exe).arg(&self.log).args([mode, "boşluklu bağımsız değişken", "tırnak\"lı"]).current_dir(&self.cwd).status().unwrap();
        println!("{mode}: {s}");
    }
    fn lines(&self) -> Vec<String> { fs::read_to_string(&self.log).unwrap_or_default().lines().map(Into::into).collect() }
    fn installed(&self) -> u64 {
        let s: Option<dalga_core::SignedManifest> = dalga::state::read_json(&self.dir.join("dalga.surum"));
        s.and_then(|s| serde_json::from_str::<dalga_core::Manifest>(&s.manifest).ok()).map_or(0, |m| m.sequence)
    }
    #[track_caller]
    fn check(&self, mode: &str, dll: bool) {
        let want = |v: u32| format!("surum={v} calisiyor=true dll={dll} arg={:?} cwd=çalışma yeri", [mode, "boşluklu bağımsız değişken", "tırnak\"lı"]);
        until("yeni sürüm açıldı", 20, || self.lines().len() >= 2);
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(self.lines(), [want(1), want(2)]);
        assert_eq!(self.installed(), 2);
        assert!(tree(&self.dir) == tree(&self.w.build(2)));
    }
}

/// "Şimdi güncelle": program kapanır, kurulur, aynı bağımsız değişkenlerle yeniden açılır.
fn restarts(dll: bool) {
    let c = case(dll);
    c.run("yeniden");
    c.check("yeniden", dll);
}

/// Program normal kapanır: arkadan kurulur, sonraki açılış yeni sürümdür.
fn closes(dll: bool) {
    let c = case(dll);
    c.run("kapan");
    until("kapanınca kuruldu", 20, || c.installed() == 2);
    assert_eq!(c.lines().len(), 1, "istenmeden yeniden açıldı");
    std::thread::sleep(Duration::from_millis(300));
    c.run("kapan");
    c.check("kapan", dll);
}

/// Program çöker ya da öldürülür: güncelleme sonraki açılışta kurulur.
fn crashes(dll: bool) {
    let c = case(dll);
    c.run("cok");
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(c.installed(), 1);
    c.run("cok");
    c.check("cok", dll);
}

#[test] fn kutuphane_yeniden_baslat() { restarts(true) }
#[test] fn kutuphane_kapat() { closes(true) }
#[test] fn kutuphane_cokme() { crashes(true) }
#[test] fn gomulu_yeniden_baslat() { restarts(false) }
#[test] fn gomulu_kapat() { closes(false) }
#[test] fn gomulu_cokme() { crashes(false) }
