//! Gerçek HTTP sunucusu ve gerçek P2P bağlantılarıyla (yalnızca bu makinede) uçtan uca testler.
use dalga::{apply, client::Events, state::{write_json, Install, Settings}, Client, Event, Outcome};
use dalga_core::{api::*, auth, SignedManifest};
use dalga_server::{http, publish, Db, Policy};
use ed25519_dalek::SigningKey;
use std::{collections::BTreeMap, fs, path::{Path, PathBuf}, sync::{Arc, Mutex}, time::Duration};

struct World { _tmp: tempfile::TempDir, root: PathBuf, key: SigningKey, app: Arc<http::App>, url: String }

fn noise(seed: u64, len: usize) -> Vec<u8> {
    let mut x = seed.wrapping_mul(0x9E3779B97F4A7C15) | 1;
    let mut v = Vec::with_capacity(len + 8);
    while v.len() < len { x ^= x << 13; x ^= x >> 7; x ^= x << 17; v.extend(x.to_le_bytes()); }
    v.truncate(len);
    v
}

fn put(p: PathBuf, d: &[u8]) { fs::create_dir_all(p.parent().unwrap()).unwrap(); fs::write(p, d).unwrap(); }

impl World {
    async fn new(min_seeds: u64) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_path_buf();
        let policy = Policy { min_seeds, seed_percent: 0.0, heartbeat_secs: 1, busy_secs: 1, ..Default::default() };
        let app = http::App::new(root.join("rel"), Db::memory().unwrap(), policy);
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(http::serve(app.clone(), l));
        Self { _tmp: tmp, root, key: SigningKey::from_bytes(&[9; 32]), app, url }
    }

    /// v1: iki dosya. v2: büyük dosyanın ortasına ekleme + 12 MB yeni dosya, bir dosya silinir.
    fn build(&self, v: u32) -> PathBuf {
        let b = self.root.join(format!("build{v}"));
        let pk = hex::encode(self.key.verifying_key().to_bytes());
        put(b.join("dalga.json"), format!(r#"{{"app":"oyun","server":"{}","public_key":"{pk}","relay":"disabled","upload_kib":0}}"#, self.url).as_bytes());
        let mut big = noise(1, 6_000_000);
        if v == 2 {
            big.splice(3_000_000..3_000_000, *b"yama");
            put(b.join("Veri/yeni.bin"), &noise(2, 12_000_000));
        } else {
            put(b.join("eski.txt"), b"silinecek");
        }
        put(b.join("Veri/ana.bin"), &big);
        b
    }

    fn publish(&self, v: u32) {
        let o = publish::Options { app: "oyun", version: &format!("{v}.0"), notes: "", critical: false, exec: &[] };
        publish::publish(&self.build(v), &self.root.join("rel"), &self.key, &o).unwrap();
    }

    fn signed(&self, seq: u64) -> SignedManifest {
        serde_json::from_slice(&fs::read(publish::manifest_path(&self.root.join("rel/oyun"), seq)).unwrap()).unwrap()
    }

    /// v1 kurulu bir oyuncu.
    fn player(&self, name: &str) -> Install {
        let d = self.root.join("p").join(name);
        for (p, data) in tree(&self.build(1)) { put(d.join(p), &data); }
        let i = Install::open(&d).unwrap();
        write_json(&i.state.join("installed.json"), &self.signed(1)).unwrap();
        i
    }

    fn assert_v2(&self, i: &Install) { assert!(tree(&i.dir) == tree(&self.root.join("build2")), "{} v2 değil", i.dir.display()); }
}

fn tree(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn go(root: &Path, d: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for e in fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if p.file_name().unwrap() == ".dalga" { continue }
            if p.is_dir() { go(root, &p, out) } else {
                out.insert(p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"), fs::read(p).unwrap());
            }
        }
    }
    let mut m = BTreeMap::new();
    go(root, root, &mut m);
    m
}

fn log() -> (Events, Arc<Mutex<Vec<Event>>>) {
    let v = Arc::new(Mutex::new(vec![]));
    let w = v.clone();
    (Arc::new(move |e| w.lock().unwrap().push(e)), v)
}

async fn until(what: &str, mut f: impl FnMut() -> bool) {
    for _ in 0..400 { if f() { return } tokio::time::sleep(Duration::from_millis(100)).await; }
    panic!("zaman aşımı: {what}");
}

#[tokio::test(flavor = "multi_thread")]
async fn dalga_yayilir() {
    let w = World::new(2).await;
    w.publish(1);
    let mut all = vec![];
    for n in 0..8 {
        let i = w.player(&n.to_string());
        if n == 7 { i.save_settings(&Settings { share: false, ..Default::default() }).unwrap(); }
        let c = Client::new(i, log().0).await.unwrap();
        let a = c.clone();
        all.push((c, tokio::spawn(async move { a.agent().await })));
        // İlk iki oyuncu daha uzun süredir çevrimiçi.
        if n == 1 { tokio::time::sleep(Duration::from_secs(4)).await; }
    }
    tokio::time::sleep(Duration::from_secs(2)).await;
    w.publish(2);
    until("herkes hazır", || all.iter().all(|(c, _)| c.complete() == 2)).await;
    tokio::time::sleep(Duration::from_millis(500)).await;

    let mut seeds = w.app.with_db(|d| d.seeds("oyun", 2)).unwrap();
    let mut want = vec![all[0].0.id().to_string(), all[1].0.id().to_string()];
    (seeds.sort(), want.sort());
    assert_eq!(seeds, want, "sunucudan en çok çevrimiçi kalan iki kişi indirmeliydi");
    let (origin, peers) = w.app.with_db(|d| d.traffic("oyun", 2)).unwrap();
    println!("sunucudan {:.1} MB, eşlerden {:.1} MB", origin as f64 / 1e6, peers as f64 / 1e6);
    // 8 kişi x ~13 MB fark. Sunucu en fazla iki kopya vermeli, kalanı eşlerden gelmeli.
    assert!(origin < 30_000_000, "sunucudan {origin}");
    assert!(peers > 70_000_000, "eşlerden {peers}");
    assert_eq!(all[7].0.uploads.bytes.load(std::sync::atomic::Ordering::Relaxed), 0, "paylaşımı kapalı olan yükleme yaptı");

    for (c, t) in all {
        c.close().await;
        t.await.unwrap().unwrap();
        assert_eq!(apply::apply(&c.install).unwrap().unwrap().sequence, 2);
        w.assert_v2(&c.install);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn bozuk_veri_gonderen_es() {
    let w = World::new(1).await;
    w.publish(1);
    w.publish(2);
    let m = w.signed(2);
    let chunks = m.verify(&hex::encode(w.key.verifying_key().to_bytes()), "oyun").unwrap().unique_chunks();

    // Her şeye sahip olduğunu söyleyip çöp gönderen bir eş.
    let key = iroh::SecretKey::from_bytes(&[5; 32]);
    let ep = dalga::net::bind(key.clone(), "oyun", "disabled").await.unwrap();
    let hits = Arc::new(Mutex::new(0));
    let (e, h, bits) = (ep.clone(), hits.clone(), chunks.len().div_ceil(8));
    tokio::spawn(async move {
        while let Some(inc) = e.accept().await {
            let h = h.clone();
            tokio::spawn(async move {
                let Ok(c) = inc.await else { return };
                while let Ok((mut tx, mut rx)) = c.accept_bi().await {
                    let r = rx.read_to_end(64).await.unwrap_or_default();
                    let body = if r.first() == Some(&1) { vec![0xff; bits] } else { *h.lock().unwrap() += 1; vec![7; 200_000] };
                    let _ = tx.write_all(&[&[0u8][..], &body].concat()).await;
                    let _ = tx.finish();
                }
            });
        }
    });
    let body = serde_json::to_vec(&Checkin { complete: 2, sharing: true, addr: Some(serde_json::to_string(&ep.addr()).unwrap()), ..Default::default() }).unwrap();
    let t = dalga_core::now();
    let sig = key.sign(&auth::message("POST", "/v1/oyun/checkin", t, &body));
    let send = |sig: String| reqwest::Client::new().post(format!("{}/v1/oyun/checkin", w.url))
        .header(auth::H_PEER, hex::encode(key.public().as_bytes())).header(auth::H_TIME, t).header(auth::H_SIG, sig).body(body.clone()).send();
    assert_eq!(send("00".repeat(64)).await.unwrap().status(), 401, "imzasız istek kabul edildi");
    assert_eq!(send(hex::encode(sig.to_bytes())).await.unwrap().status(), 200);

    let c = Client::new(w.player("a"), log().0).await.unwrap();
    let mut r = c.checkin(Checkin { complete: 1, ..Default::default() }).await.unwrap();
    assert_eq!(r.peers.len(), 1);
    // İlk 4 saniye yalnızca kötü eş var; sunucu izni sonraki yoklamada gelir.
    (r.ticket, r.next_secs) = (None, 4);
    assert_eq!(c.download(r, None).await.unwrap(), Outcome::Ready);
    c.close().await;
    assert!(*hits.lock().unwrap() > 0, "kötü eş hiç denenmedi");
    apply::apply(&c.install).unwrap().unwrap();
    w.assert_v2(&c.install);
}

#[tokio::test(flavor = "multi_thread")]
async fn sahte_manifest_reddedilir() {
    let w = World::new(1).await;
    w.publish(1);
    w.publish(2);
    let c = Client::new(w.player("a"), log().0).await.unwrap();
    let p = publish::manifest_path(&w.root.join("rel/oyun"), 2);
    let mut s = w.signed(2);
    s.manifest = s.manifest.replace("yeni.bin", "kotu.bin");
    fs::write(p, serde_json::to_vec(&s).unwrap()).unwrap();
    let r = c.checkin(Checkin { complete: 1, ..Default::default() }).await.unwrap();
    assert!(c.download(r, None).await.is_err());
    assert_eq!(c.complete(), 1);
    assert!(!c.install.stage_dir(2).exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn yarim_indirme_surer() {
    let w = World::new(1).await;
    w.publish(1);
    w.publish(2);
    let i = w.player("a");
    // Yeni dosyanın ilk 9 MB'ı önceki denemede inmiş.
    let mut half = noise(2, 12_000_000);
    half[9_000_000..].fill(0);
    put(i.stage_dir(2).join("files/Veri/yeni.bin"), &half);
    let c = Client::new(i, log().0).await.unwrap();
    let r = c.checkin(Checkin { complete: 1, ..Default::default() }).await.unwrap();
    assert_eq!(c.download(r, None).await.unwrap(), Outcome::Ready);
    let (origin, _) = w.app.with_db(|d| d.traffic("oyun", 2)).unwrap();
    assert!(origin < 8_000_000, "baştan indirdi: {origin}");
    c.close().await;
    apply::apply(&c.install).unwrap().unwrap();
    w.assert_v2(&c.install);
}

#[tokio::test(flavor = "multi_thread")]
async fn sirasi_gelmeyen_ertelenir() {
    let w = World::new(1).await;
    w.publish(1);
    // "once" çevrimiçi ve daha yüksek puanlı; "sonra" beklemeli ama oyunu bekletmemeli.
    let once = Client::new(w.player("once"), log().0).await.unwrap();
    for _ in 0..3 {
        once.checkin(Checkin { complete: 1, ..Default::default() }).await.unwrap();
        tokio::time::sleep(Duration::from_millis(1100)).await;
    }
    w.publish(2);
    let o = once.clone();
    tokio::spawn(async move {
        loop {
            let _ = o.checkin(Checkin { complete: 1, ..Default::default() }).await;
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    });
    tokio::time::sleep(Duration::from_secs(4)).await;
    let (ev, seen) = log();
    let c = Client::new(w.player("sonra"), ev).await.unwrap();
    let r = c.checkin(Checkin { complete: 1, ..Default::default() }).await.unwrap();
    assert!(r.latest == 2 && r.ticket.is_none() && r.peers.is_empty());
    assert_eq!(c.download(r, Some(Duration::from_secs(2))).await.unwrap(), Outcome::Deferred);
    assert!(seen.lock().unwrap().iter().any(|e| matches!(e, Event::SharingNotice { .. })));
}

/// Oyunu siteden indirip ilk kez açan oyuncu: yeniden başlatma istenmez, sonraki sürüm eskiyi temizler.
#[tokio::test(flavor = "multi_thread")]
async fn ilk_acilis_ve_sonraki_surum() {
    let w = World::new(1).await;
    w.publish(1);
    let i = w.player("a");
    fs::remove_file(i.state.join("installed.json")).unwrap();
    let (ev, seen) = log();
    let c = Client::new(i, ev).await.unwrap();
    let r = c.checkin(Checkin::default()).await.unwrap();
    assert_eq!(c.download(r, None).await.unwrap(), Outcome::Ready);
    assert_eq!(c.install.installed().unwrap().1.sequence, 1);
    assert!(c.install.ready().is_none());
    assert!(!seen.lock().unwrap().iter().any(|e| matches!(e, Event::Ready { .. } | Event::UpdateFound { .. })));
    w.publish(2);
    tokio::time::sleep(Duration::from_secs(4)).await;
    let r = c.checkin(Checkin { complete: 1, ..Default::default() }).await.unwrap();
    assert_eq!(c.download(r, None).await.unwrap(), Outcome::Ready);
    c.close().await;
    apply::apply(&c.install).unwrap().unwrap();
    w.assert_v2(&c.install); // eski.txt gitmiş olmalı
}

#[tokio::test(flavor = "multi_thread")]
async fn bozulan_dosya_onarilir() {
    let w = World::new(1).await;
    w.publish(1);
    let i = w.player("a");
    let p = i.file("Veri/ana.bin");
    let mut d = fs::read(&p).unwrap();
    d[4_000_000] ^= 1;
    fs::write(&p, &d).unwrap();
    fs::remove_file(i.file("eski.txt")).unwrap();
    assert_eq!(i.damaged(), ["Veri/ana.bin", "eski.txt"]);
    fs::remove_file(i.state.join("installed.json")).unwrap(); // "repair" komutunun yaptığı
    let c = Client::new(i, log().0).await.unwrap();
    let r = c.checkin(Checkin::default()).await.unwrap();
    assert_eq!(c.download(r, None).await.unwrap(), Outcome::Ready);
    c.close().await;
    apply::apply(&c.install).unwrap().unwrap();
    assert!(c.install.damaged().is_empty());
    assert!(tree(&c.install.dir) == tree(&w.root.join("build1")));
    let (origin, _) = w.app.with_db(|d| d.traffic("oyun", 1)).unwrap();
    assert!(origin < 2_200_000, "yalnızca bozuk parça inmeliydi: {origin}");
}
