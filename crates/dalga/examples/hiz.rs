//! İki kullanıcı arasında, bu bilgisayarın içinde ulaşılan en yüksek hız:
//! `cargo run --release -p dalga --example hiz -- 300`
use dalga::{download::prepare, net::{Net, Socket}, state::{Config, Install}, store::Store, sync::Bell};
use dalga_core::{Sha, SignedManifest};
use std::{fs, sync::{atomic::{AtomicBool, Ordering::Relaxed}, Arc}, time::{Duration, Instant}};

fn main() {
    let mb: usize = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(300);
    let tmp = tempfile::tempdir().unwrap();
    let build = tmp.path().join("b");
    fs::create_dir(&build).unwrap();
    let mut x = 88172645463325252u64;
    let data: Vec<u8> = (0..mb << 17).flat_map(|_| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; x.to_le_bytes() }).collect();
    fs::write(build.join("veri"), data).unwrap();
    let key = ed25519_dalek::SigningKey::from_bytes(&[4; 32]);
    let o = dalga_yayinci::publish::Options { app: "a", version: "1", notes: "", critical: false, exec: &[], keep: &[] };
    let t = Instant::now();
    let m = dalga_yayinci::publish::publish(&build, &tmp.path().join("o"), &key, &o).unwrap();
    println!("yayınlama {:.0} MB/sn", mb as f64 / t.elapsed().as_secs_f64());
    let digest = serde_json::from_slice::<SignedManifest>(&fs::read(build.join("dalga.surum")).unwrap()).unwrap().digest();

    let peer = |n: u8| {
        let (store, bell) = (Arc::new(Store::default()), Arc::new(Bell::default()));
        (Net::new(Box::new(Socket::open().unwrap()), store.clone(), &Sha::of(&[n]).to_string(), bell), store)
    };
    let (up, store) = peer(1);
    store.add_file(build.join("veri"), &m.files[0].chunks);
    store.add_swarm(digest, &m);
    up.share.store(true, Relaxed);

    let dir = tmp.path().join("i");
    fs::create_dir(&dir).unwrap();
    let i = Install::open(&dir, Config { app: "a".into(), server: "http://x".into(), public_key: hex::encode(key.verifying_key().to_bytes()) }).unwrap();
    let (down, store) = peer(2);
    let job = Arc::new(prepare(&i, &m, digest, store, &AtomicBool::new(false)).unwrap());
    let t = Instant::now();
    down.begin(job.clone(), digest);
    down.connect(&Sha::of(&[1]).to_string(), vec![([127, 0, 0, 1], up.port()).into()]);
    while !job.finished() {
        assert!(t.elapsed().as_secs() < 60 && job.stats().fatal.is_none(), "{:?}", job.stats().fatal);
        std::thread::sleep(Duration::from_millis(2));
    }
    let s = t.elapsed().as_secs_f64();
    println!("kullanıcıdan kullanıcıya {:.0} MB/sn (SHA-256 denetimi ve diske yazma dahil), fazladan gönderilen %{:.1}",
        mb as f64 / s, (up.sent.load(Relaxed) as f64 / job.total as f64 - 1.0) * 100.0);
}
