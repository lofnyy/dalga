//! Gerçek HTTP sunucusu ve gerçek UDP bağlantılarıyla (yalnızca bu makinede) uçtan uca testler.
mod ortak;

use dalga::{apply, engine::Engine, net::{Socket, Udp, BLOCK}, state::{Settings, Status}};
use dalga_core::{api::*, manifest::MARKER, Sha};
use dalga_yayinci::{publish, Policy};
use ortak::*;
use std::{fs, sync::{atomic::{AtomicUsize, Ordering::Relaxed}, Arc}, time::{Duration, Instant}};

fn show(e: &Engine) -> String { let Status { durum, inen, toplam, sunucudan, kullanicilardan, bagli, hata, .. } = e.status();
    format!("{durum} {inen}/{toplam} sunucudan {sunucudan} kullanıcılardan {kullanicilardan} bağlı {bagli} {hata}") }

/// Kapatıp hazır sürümü kurar.
fn finish(w: &World, e: Arc<Engine>) {
    e.stop();
    assert_eq!(apply::apply(&e.i).unwrap().unwrap().sequence, 2);
    w.assert_v2(&e.i);
}

#[test]
fn dalga_yayilir() {
    let w = World::seeds(2);
    w.publish(1);
    let mut all = vec![];
    for n in 0..8 {
        all.push(start(w.player(&n.to_string(), &sharing(n != 7))));
        // İlk iki oyuncu daha uzun süredir çevrimiçi.
        if n == 1 { std::thread::sleep(Duration::from_secs(4)); }
    }
    until("herkes güncel", 10, || all.iter().all(|e| e.status().durum == "guncel"));
    std::thread::sleep(Duration::from_secs(1));
    w.publish(2);
    let t = Instant::now();
    until("herkes hazır", 40, || { let ok = all.iter().all(|e| e.ready()); if !ok && t.elapsed().as_secs() > 38 { for e in &all { println!("{}", show(e)) } } ok });
    println!("8 oyuncu {:.1} saniyede hazır", t.elapsed().as_secs_f64());
    std::thread::sleep(Duration::from_millis(500));

    let mut seeds = w.app.with_db(|d| d.seeds("oyun", 2)).unwrap();
    let mut want = vec![all[0].id.clone(), all[1].id.clone()];
    (seeds.sort(), want.sort());
    assert_eq!(seeds, want, "sunucudan en çok çevrimiçi kalan iki kişi indirmeliydi");
    let (origin, peers) = w.app.with_db(|d| d.traffic("oyun", 2)).unwrap();
    println!("sunucudan {:.1} MB, kullanıcılardan {:.1} MB", origin as f64 / 1e6, peers as f64 / 1e6);
    // 8 kişi x ~13 MB fark. Sunucu en fazla iki kopya vermeli, kalanı kullanıcılardan gelmeli.
    assert!(origin < 30_000_000, "sunucudan {origin}");
    assert!(peers > 70_000_000, "kullanıcılardan {peers}");
    assert_eq!(all[7].status().gonderilen, 0, "paylaşımı kapalı olan yükleme yaptı");
    for e in all { finish(&w, e) }
}

/// Bildirim metni alınmadan yükleme yapılmaz; alınınca başlar, kapatılınca durur.
#[test]
fn bildirim_gorulmeden_paylasilmaz() {
    let w = World::seeds(1);
    w.publish(1);
    let i = w.player("a", &Settings { upload_kib: 0, ..Default::default() });
    let e = start(i.clone());
    let online = || w.app.with_db(|d| d.addresses("oyun", &[e.id.clone()])).len();
    until("güncel", 10, || e.status().durum == "guncel");
    assert!(!e.status().bildirim.is_empty() && e.status().paylasim);
    assert_eq!(online(), 0, "bildirimden önce adres paylaşıldı");
    assert!(e.notice().unwrap().contains("IP adresiniz"));
    assert!(e.notice().is_none() && e.status().bildirim.is_empty());
    until("paylaşan olarak kaydoldu", 5, || online() == 1);
    e.set_share(false);
    until("kaydı düştü", 5, || online() == 0);
    e.stop();
    // Tercih kalıcıdır.
    assert!(!i.settings().share && i.settings().notice_seen);
}

/// Her şeye sahip olduğunu söyleyip çöp gönderen biri.
#[test]
fn bozuk_veri_gonderen_kullanici() {
    let w = World::new(Policy { min_seeds: 0, stall_secs: 0, ..Default::default() });
    w.publish(1);
    let sock = Arc::new(Socket::open().unwrap());
    let (s, asked) = (sock.clone(), Arc::new(AtomicUsize::new(0)));
    let n = asked.clone();
    w.publish(2);
    let chunks = w.signed(2).verify(&hex::encode(w.key.verifying_key().to_bytes()), "oyun").unwrap().unique_chunks();
    std::thread::spawn(move || {
        let mut buf = [0u8; 2048];
        loop {
            let Some((len, from)) = s.recv(&mut buf) else { continue };
            let p = &buf[..len];
            let reply = |kind: u8, body: &[u8]| s.send(from, &[&[0xDA, kind], &p[2..10], body].concat());
            match p.get(1) {
                Some(1) => reply(2, &[0; 8]),
                Some(3) => reply(4, &[&[0u8, 0, 1, 0][..], &vec![0xff; chunks.len().div_ceil(8)]].concat()),
                Some(5) => {
                    let mut seq = u32::from_le_bytes(p[10..14].try_into().unwrap());
                    for r in p[16..].chunks_exact(8) {
                        let (c, b, k) = (u32::from_le_bytes(r[..4].try_into().unwrap()), u16::from_le_bytes([r[4], r[5]]), u16::from_le_bytes([r[6], r[7]]));
                        for b in b..b + k {
                            let size = BLOCK.min(chunks[c as usize].len as usize - b as usize * BLOCK);
                            reply(6, &[&seq.to_le_bytes()[..], &c.to_le_bytes(), &b.to_le_bytes(), &[0; 4], &vec![7; size]].concat());
                            seq += 1;
                        }
                    }
                    n.fetch_add(1, Relaxed);
                }
                _ => {}
            }
        }
    });
    let web = dalga::http::Http::new(&w.url).unwrap();
    let port = sock.port();
    let bad = Checkin { complete: 2, sharing: true, addrs: vec![([127, 0, 0, 1], port).into()], ..Default::default() };
    let send = |h: &[(&str, &str)]| web.send("POST", "/v1/oyun/checkin", h, &serde_json::to_vec(&bad).unwrap(), 1 << 20, Duration::from_secs(5)).unwrap().code;
    assert_eq!(send(&[]), 401, "kimliksiz istek kabul edildi");
    assert_eq!(send(&[(H_SECRET, &"ab".repeat(32))]), 200);

    let e = start(w.player("a", &sharing(true)));
    until("kötü kullanıcı denendi", 20, || asked.load(Relaxed) > 0);
    // Kötü kullanıcı engellenince sunucu devreye girer ve güncelleme yine de tamamlanır.
    until("hazır", 60, || { std::thread::sleep(Duration::from_millis(200)); e.ready() });
    let s = e.status();
    assert_eq!(s.kullanicilardan, 0, "SHA-256'sı tutmayan veri kabul edildi");
    assert!(s.sunucudan > 12_000_000);
    finish(&w, e);
}

#[test]
fn sahte_surum_listesi_reddedilir() {
    let w = World::seeds(1);
    w.publish(1);
    w.publish(2);
    let p = publish::manifest_path(&w.root.join("rel/oyun"), 2);
    let mut s = w.signed(2);
    s.manifest = s.manifest.replace("yeni.bin", "kotu.bin");
    fs::write(p, serde_json::to_vec(&s).unwrap()).unwrap();
    let e = start(w.player("a", &sharing(true)));
    until("hata", 10, || e.status().durum == "hata");
    assert!(e.status().hata.contains("imza"), "{}", e.status().hata);
    assert!(!e.ready() && !e.i.stage_dir(2).exists());
    e.stop();
}

#[test]
fn yarim_indirme_surer() {
    let w = World::seeds(1);
    w.publish(1);
    w.publish(2);
    let i = w.player("a", &sharing(true));
    // Yeni dosyanın ilk 9 MB'ı önceki denemede inmiş.
    let mut half = noise(2, 12_000_000);
    half[9_000_000..].fill(0);
    put(i.stage_dir(2).join("files/Veri/yeni.bin"), &half);
    let e = start(i);
    until("hazır", 20, || e.ready());
    let (origin, _) = w.app.with_db(|d| d.traffic("oyun", 2)).unwrap();
    assert!(origin < 8_000_000, "baştan indirdi: {origin}");
    assert_eq!(e.status().toplam, origin, "yalnızca gerçekten inecek olan sayılmalı");
    finish(&w, e);
}

/// Tek başına dağıtılan program (dalga.surum yok): hangi sürüm olduğunu kendi özetinden bulur.
#[test]
fn surum_dosyasi_olmadan_taninir() {
    let w = World::seeds(1);
    w.publish(1);
    let i = w.player("a", &sharing(true));
    fs::remove_file(i.marker()).unwrap();
    let e = start(i);
    until("güncel", 10, || e.status().durum == "guncel");
    assert_eq!((e.status().surum.as_str(), e.i.installed().unwrap().1.sequence), ("1.0", 1));
    e.stop();

    // Yayınlanmamış bir program tanınmaz ve güncellenmez.
    let i = w.player("b", &sharing(true));
    fs::remove_file(i.marker()).unwrap();
    fs::write(i.file("oyun.exe"), "başka program").unwrap();
    let e = start(i);
    until("kapalı", 10, || e.status().durum == "kapali");
    assert!(!e.i.marker().exists());
    e.stop();
}

/// Kullanıcının değiştirdiği ama yeni sürümde değişmeyen dosyaya dokunulmaz; silinen dosya geri gelir.
#[test]
fn kullanici_degisikligi_korunur() {
    let w = World::seeds(1);
    w.publish(1);
    put(w.build(2).join("eski.txt"), b"silinecek");
    put(w.build(1).join("ayar.txt"), b"varsayilan");
    put(w.build(2).join("ayar.txt"), b"varsayilan");
    w.publish(1);
    w.publish(2);
    let i = w.player("a", &sharing(true));
    fs::write(i.file("ayar.txt"), "benim ayarim").unwrap();
    fs::remove_file(i.file("eski.txt")).unwrap();
    let e = start(i);
    until("hazır", 20, || e.ready());
    e.stop();
    apply::apply(&e.i).unwrap().unwrap();
    assert_eq!(fs::read_to_string(e.i.file("ayar.txt")).unwrap(), "benim ayarim");
    assert_eq!(fs::read_to_string(e.i.file("eski.txt")).unwrap(), "silinecek");
}

/// Aynı program iki kez açılırsa yalnızca biri çalışır; o kapanınca öbürü devralır.
#[test]
fn ikinci_kopya_bekler() {
    let w = World::seeds(1);
    w.publish(1);
    let i = w.player("a", &sharing(true));
    let a = start(i.clone());
    until("güncel", 10, || a.status().durum == "guncel");
    let b = start(i.clone());
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(b.status().durum, "kontrol");
    assert!(i.alone().is_none(), "program açıkken kurulum yapılabilirdi");
    a.stop();
    assert!(i.alone().is_none(), "ikinci kopya hâlâ açık");
    b.check_now();
    until("devraldı", 10, || b.status().durum == "guncel");
    b.stop();
    assert!(i.alone().is_some());
}

/// Eski bir sunucu kopyası ya da kötü niyetli biri eski sürüme döndüremez.
#[test]
fn eski_surume_donulmez() {
    let w = World::seeds(1);
    w.publish(1);
    w.publish(2);
    let i = w.player("a", &sharing(true));
    fs::copy(w.build(2).join(MARKER), i.marker()).unwrap();
    fs::remove_file(publish::manifest_path(&w.root.join("rel/oyun"), 2)).unwrap();
    let e = start(i);
    until("güncel", 10, || e.status().durum == "guncel");
    std::thread::sleep(Duration::from_secs(1));
    assert!(!e.ready() && e.i.installed().unwrap().1.sequence == 2);
    assert_eq!(Sha::of(&fs::read(e.i.file("eski.txt")).unwrap()), Sha::of(b"silinecek"));
    e.stop();
}
