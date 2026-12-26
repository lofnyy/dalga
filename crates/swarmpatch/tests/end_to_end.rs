//! End-to-end tests with a real HTTP server and real UDP connections (on this machine only).
mod common;

use swarmpatch::{apply, engine::Engine, net::{Socket, Udp, BLOCK}, state::{Settings, Status}};
use swarmpatch_core::{api::*, manifest::MARKER, Sha};
use swarmpatch_cli::{publish, Policy};
use common::*;
use std::{fs, sync::{atomic::{AtomicUsize, Ordering::Relaxed}, Arc}, time::{Duration, Instant}};

fn show(e: &Engine) -> String { let Status { state, downloaded, total, from_server, from_peers, peers, error, .. } = e.status();
    format!("{state} {downloaded}/{total} from the server {from_server} from users {from_peers} connected {peers} {error}") }

/// Closes the engine and installs the ready version.
fn finish(w: &World, e: Arc<Engine>) {
    e.stop();
    assert_eq!(apply::apply(&e.i).unwrap().unwrap().sequence, 2);
    w.assert_v2(&e.i);
}

#[test]
fn update_spreads() {
    let w = World::seeds(2);
    w.publish(1);
    let mut all = vec![];
    for n in 0..8 {
        all.push(start(w.player(&n.to_string(), &sharing(n != 7))));
        // The first two players have been online for longer.
        if n == 1 { std::thread::sleep(Duration::from_secs(4)); }
    }
    until("everyone is up to date", 10, || all.iter().all(|e| e.status().state == "up_to_date"));
    std::thread::sleep(Duration::from_secs(1));
    w.publish(2);
    let t = Instant::now();
    until("everyone is ready", 40, || { let ok = all.iter().all(|e| e.ready()); if !ok && t.elapsed().as_secs() > 38 { for e in &all { println!("{}", show(e)) } } ok });
    println!("8 players ready in {:.1} seconds", t.elapsed().as_secs_f64());
    std::thread::sleep(Duration::from_millis(500));

    let mut seeds = w.app.with_db(|d| d.seeds("game", 2)).unwrap();
    let mut want = vec![all[0].id.clone(), all[1].id.clone()];
    (seeds.sort(), want.sort());
    assert_eq!(seeds, want, "the two who were online the longest should have used the server");
    let (origin, peers) = w.app.with_db(|d| d.traffic("game", 2)).unwrap();
    println!("{:.1} MB from the server, {:.1} MB from users", origin as f64 / 1e6, peers as f64 / 1e6);
    // 8 people x ~13 MB of changes. The server should give at most two copies; the rest should come from users.
    assert!(origin < 30_000_000, "from the server: {origin}");
    assert!(peers > 70_000_000, "from users: {peers}");
    assert_eq!(all[7].status().uploaded, 0, "someone who had turned sharing off uploaded");
    for e in all { finish(&w, e) }
}

/// Nothing is uploaded before the notice has been fetched; then it starts, and it stops when sharing is turned off.
#[test]
fn nothing_is_shared_before_the_notice() {
    let w = World::seeds(1);
    w.publish(1);
    let i = w.player("a", &Settings { upload_kib: 0, ..Default::default() });
    let e = start(i.clone());
    let online = || w.app.with_db(|d| d.addresses("game", &[e.id.clone()])).len();
    until("up to date", 10, || e.status().state == "up_to_date");
    assert!(!e.status().notice.is_empty() && e.status().sharing);
    assert_eq!(online(), 0, "the address was shared before the notice");
    assert!(e.notice().unwrap().contains("your IP address"));
    assert!(e.notice().is_none() && e.status().notice.is_empty());
    until("registered as sharing", 5, || online() == 1);
    e.set_share(false);
    until("no longer registered", 5, || online() == 0);
    e.stop();
    // The preference is permanent.
    assert!(!i.settings().share && i.settings().notice_seen);
}

/// Someone who claims to have everything but sends garbage.
#[test]
fn user_who_sends_corrupt_data() {
    let w = World::new(Policy { min_seeds: 0, stall_secs: 0, ..Default::default() });
    w.publish(1);
    let sock = Arc::new(Socket::open().unwrap());
    let (s, asked) = (sock.clone(), Arc::new(AtomicUsize::new(0)));
    let n = asked.clone();
    w.publish(2);
    let chunks = w.signed(2).verify(&hex::encode(w.key.verifying_key().to_bytes()), "game").unwrap().unique_chunks();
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
    let web = swarmpatch::http::Http::new(&w.url).unwrap();
    let port = sock.port();
    let bad = Checkin { complete: 2, sharing: true, addrs: vec![([127, 0, 0, 1], port).into()], ..Default::default() };
    let send = |h: &[(&str, &str)]| web.send("POST", "/v1/game/checkin", h, &serde_json::to_vec(&bad).unwrap(), 1 << 20, Duration::from_secs(5)).unwrap().code;
    assert_eq!(send(&[]), 401, "a request without an identity was accepted");
    assert_eq!(send(&[(H_SECRET, &"ab".repeat(32))]), 200);

    let e = start(w.player("a", &sharing(true)));
    until("the bad user was tried", 20, || asked.load(Relaxed) > 0);
    // Once the bad user is blocked, the server steps in and the update still completes.
    until("ready", 60, || { std::thread::sleep(Duration::from_millis(200)); e.ready() });
    let s = e.status();
    assert_eq!(s.from_peers, 0, "data with the wrong SHA-256 was accepted");
    assert!(s.from_server > 12_000_000);
    finish(&w, e);
}

#[test]
fn forged_manifest_is_rejected() {
    let w = World::seeds(1);
    w.publish(1);
    w.publish(2);
    let p = publish::manifest_path(&w.root.join("rel/game"), 2);
    let mut s = w.signed(2);
    s.manifest = s.manifest.replace("new.bin", "bad.bin");
    fs::write(p, serde_json::to_vec(&s).unwrap()).unwrap();
    let e = start(w.player("a", &sharing(true)));
    until("error", 10, || e.status().state == "error");
    assert!(e.status().error.contains("signature"), "{}", e.status().error);
    assert!(!e.ready() && !e.i.stage_dir(2).exists());
    e.stop();
}

#[test]
fn interrupted_download_continues() {
    let w = World::seeds(1);
    w.publish(1);
    w.publish(2);
    let i = w.player("a", &sharing(true));
    // The first 9 MB of the new file arrived in an earlier attempt.
    let mut half = noise(2, 12_000_000);
    half[9_000_000..].fill(0);
    put(i.stage_dir(2).join("files/Data/new.bin"), &half);
    let e = start(i);
    until("ready", 20, || e.ready());
    let (origin, _) = w.app.with_db(|d| d.traffic("game", 2)).unwrap();
    assert!(origin < 8_000_000, "downloaded everything again: {origin}");
    assert_eq!(e.status().total, origin, "only what really has to be downloaded should count");
    finish(&w, e);
}

/// A program distributed on its own (without swarmpatch.version): finds out its version from its own hash.
#[test]
fn recognized_without_a_version_file() {
    let w = World::seeds(1);
    w.publish(1);
    let i = w.player("a", &sharing(true));
    fs::remove_file(i.marker()).unwrap();
    let e = start(i);
    until("up to date", 10, || e.status().state == "up_to_date");
    assert_eq!((e.status().version.as_str(), e.i.installed().unwrap().1.sequence), ("1.0", 1));
    e.stop();

    // A program that was never published isn't recognized and isn't updated.
    let i = w.player("b", &sharing(true));
    fs::remove_file(i.marker()).unwrap();
    fs::write(i.file("game.exe"), "another program").unwrap();
    let e = start(i);
    until("off", 10, || e.status().state == "off");
    assert!(!e.i.marker().exists());
    e.stop();
}

/// A file that the user changed but the new version didn't is left alone; a deleted file comes back.
#[test]
fn user_changes_are_kept() {
    let w = World::seeds(1);
    w.publish(1);
    put(w.build(2).join("old.txt"), b"to be deleted");
    put(w.build(1).join("settings.txt"), b"default");
    put(w.build(2).join("settings.txt"), b"default");
    w.publish(1);
    w.publish(2);
    let i = w.player("a", &sharing(true));
    fs::write(i.file("settings.txt"), "my setting").unwrap();
    fs::remove_file(i.file("old.txt")).unwrap();
    let e = start(i);
    until("ready", 20, || e.ready());
    e.stop();
    apply::apply(&e.i).unwrap().unwrap();
    assert_eq!(fs::read_to_string(e.i.file("settings.txt")).unwrap(), "my setting");
    assert_eq!(fs::read_to_string(e.i.file("old.txt")).unwrap(), "to be deleted");
}

/// If the same program is opened twice, only one copy works; when it closes, the other one takes over.
#[test]
fn second_copy_waits() {
    let w = World::seeds(1);
    w.publish(1);
    let i = w.player("a", &sharing(true));
    let a = start(i.clone());
    until("up to date", 10, || a.status().state == "up_to_date");
    let b = start(i.clone());
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(b.status().state, "checking");
    assert!(i.alone().is_none(), "it could have installed while the program is open");
    a.stop();
    assert!(i.alone().is_none(), "the second copy is still open");
    b.check_now();
    until("took over", 10, || b.status().state == "up_to_date");
    b.stop();
    assert!(i.alone().is_some());
}

/// Neither an old copy of the server nor an attacker can bring back an old version.
#[test]
fn never_goes_back_to_an_old_version() {
    let w = World::seeds(1);
    w.publish(1);
    w.publish(2);
    let i = w.player("a", &sharing(true));
    fs::copy(w.build(2).join(MARKER), i.marker()).unwrap();
    fs::remove_file(publish::manifest_path(&w.root.join("rel/game"), 2)).unwrap();
    let e = start(i);
    until("up to date", 10, || e.status().state == "up_to_date");
    std::thread::sleep(Duration::from_secs(1));
    assert!(!e.ready() && e.i.installed().unwrap().1.sequence == 2);
    assert_eq!(Sha::of(&fs::read(e.i.file("old.txt")).unwrap()), Sha::of(b"to be deleted"));
    e.stop();
}
