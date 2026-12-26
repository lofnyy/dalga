//! The world that the tests share: a publisher in a temporary folder, a real HTTP server, and players.
#![allow(dead_code)]
use swarmpatch::{engine::Engine, state::{Config, Install, Settings}};
use swarmpatch_core::{manifest::MARKER, SignedManifest};
use swarmpatch_cli::{http, publish, Db, Policy};
use ed25519_dalek::SigningKey;
use std::{collections::BTreeMap, fs, path::{Path, PathBuf}, sync::Arc, time::{Duration, Instant}};

pub struct World {
    pub root: PathBuf, pub key: SigningKey, pub app: Arc<http::App>, pub url: String,
    _tmp: tempfile::TempDir, _rt: tokio::runtime::Runtime,
}

pub fn noise(seed: u64, len: usize) -> Vec<u8> {
    let mut x = seed.wrapping_mul(0x9E3779B97F4A7C15) | 1;
    let mut v = Vec::with_capacity(len + 8);
    while v.len() < len { x ^= x << 13; x ^= x >> 7; x ^= x << 17; v.extend(x.to_le_bytes()); }
    v.truncate(len);
    v
}

pub fn put(p: PathBuf, d: &[u8]) { fs::create_dir_all(p.parent().unwrap()).unwrap(); fs::write(p, d).unwrap(); }

/// A user who has seen the sharing notice and has no upload limit.
pub fn sharing(share: bool) -> Settings { Settings { share, notice_seen: true, upload_kib: 0 } }

impl World {
    pub fn new(policy: Policy) -> Self {
        Self::exact(Policy { seed_percent: 0.0, heartbeat_secs: 1, busy_secs: 1, ..policy }, vec![])
    }

    /// A server that runs with exactly this policy.
    pub fn exact(policy: Policy, stun: Vec<String>) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_path_buf();
        let app = http::App::new(root.join("rel"), Db::memory().unwrap(), policy, stun);
        let rt = tokio::runtime::Runtime::new().unwrap();
        let l = rt.block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        rt.spawn(http::serve(app.clone(), l));
        Self { _tmp: tmp, root, key: SigningKey::from_bytes(&[9; 32]), app, url, _rt: rt }
    }

    pub fn seeds(min_seeds: u64) -> Self { Self::new(Policy { min_seeds, ..Default::default() }) }

    /// v1: two files and the program. v2: an insertion in the large file, a new 12 MB file, and one file deleted.
    pub fn build(&self, v: u32) -> PathBuf {
        let b = self.root.join(format!("build{v}"));
        if b.exists() { return b }
        let mut big = noise(1, 6_000_000);
        if v == 2 {
            big.splice(3_000_000..3_000_000, *b"patch");
            put(b.join("Data/new.bin"), &noise(2, 12_000_000));
        } else {
            put(b.join("old.txt"), b"to be deleted");
        }
        put(b.join("Data/main.bin"), &big);
        put(b.join("game.exe"), format!("program {v}").as_bytes());
        b
    }

    pub fn publish(&self, v: u32) {
        let version = format!("{v}.0");
        let o = publish::Options { app: "game", version: &version, notes: "", critical: false, keep: &[] };
        publish::publish(&self.build(v), &self.root.join("rel"), &self.key, &o).unwrap();
    }

    pub fn signed(&self, seq: u64) -> SignedManifest {
        serde_json::from_slice(&fs::read(publish::manifest_path(&self.root.join("rel/game"), seq)).unwrap()).unwrap()
    }

    pub fn install(&self, name: &str) -> Install {
        let public_key = hex::encode(self.key.verifying_key().to_bytes());
        Install::open(&self.root.join("p").join(name), Config { app: "game".into(), server: self.url.clone(), public_key }).unwrap()
    }

    /// A player who downloaded v1 from the website and unpacked it into a folder.
    pub fn player(&self, name: &str, s: &Settings) -> Install {
        for (p, data) in tree(&self.build(1)) { put(self.root.join("p").join(name).join(p), &data); }
        let i = self.install(name);
        fs::copy(self.build(1).join(MARKER), i.marker()).unwrap();
        i.save_settings(s).unwrap();
        i
    }

    pub fn assert_v2(&self, i: &Install) { assert!(tree(&i.dir) == tree(&self.build(2)), "{} is not v2", i.dir.display()); }
}

pub fn tree(root: &Path) -> BTreeMap<String, Vec<u8>> {
    pub fn go(root: &Path, d: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for e in fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if p.file_name().unwrap() == ".swarmpatch" || p.file_name().unwrap() == MARKER { continue }
            if p.is_dir() { go(root, &p, out) } else {
                out.insert(p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"), fs::read(p).unwrap());
            }
        }
    }
    let mut m = BTreeMap::new();
    go(root, root, &mut m);
    m
}

pub fn start(i: Install) -> Arc<Engine> {
    let exe = i.file("game.exe");
    Engine::start(i, exe).unwrap()
}

#[track_caller]
pub fn until(what: &str, secs: u64, mut f: impl FnMut() -> bool) {
    let t = Instant::now();
    while t.elapsed().as_secs() < secs { if f() { return } std::thread::sleep(Duration::from_millis(50)); }
    panic!("timed out: {what}");
}
