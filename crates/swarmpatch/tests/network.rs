//! Transport tests on a simulated internet: home routers (NAT), delay, loss and narrow lines.
mod common;

use swarmpatch::{download::{prepare, Job}, engine::Engine, net::{End, Net, Udp}, state::{Config, Install}, store::Store, sync::Bell};
use swarmpatch_core::{stun, Manifest, Sha};
use swarmpatch_cli::{publish, Policy};
use ed25519_dalek::SigningKey;
use std::{
    cmp::Reverse, collections::{BinaryHeap, HashMap, HashSet}, fs, net::{IpAddr, SocketAddr}, path::PathBuf,
    sync::{atomic::{AtomicBool, Ordering::Relaxed}, mpsc, Arc, Mutex}, time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq)]
enum Nat {
    /// Directly on the internet (or with a forwarded port).
    Open,
    /// Most home routers: a fixed port number, and only addresses that were written to before get in.
    Home,
    /// Mobile networks: a separate port number for every destination.
    Mobile,
}

#[derive(Clone, Copy)]
struct Line {
    nat: Nat, delay_ms: u64, jitter_ms: u64, loss: f64,
    /// Upload and download speed; if `down` is 0, downloads are unlimited.
    mbit: f64, down: f64, buffer_ms: u64,
}

const HOME: Line = Line { nat: Nat::Home, delay_ms: 10, jitter_ms: 0, loss: 0.0, mbit: 200.0, down: 0.0, buffer_ms: 200 };

struct Host {
    local: SocketAddr, public: IpAddr, line: Line, inbox: mpsc::Sender<(Vec<u8>, SocketAddr)>,
    ports: HashMap<Option<SocketAddr>, u16>, allowed: HashMap<u16, HashSet<SocketAddr>>,
    dead: bool, up: Queue, down: Queue,
}

/// The line in one direction: when it will be empty, total waiting time (ms), packets passed and dropped.
#[derive(Clone, Copy)]
struct Queue { free: Instant, waited: f64, passed: u64, dropped: u64 }

impl Queue {
    fn new() -> Self { Self { free: Instant::now(), waited: 0.0, passed: 0, dropped: 0 } }

    /// When the packet will leave the line; it is dropped if the buffer is full.
    fn pass(&mut self, bytes: usize, mbit: f64, buffer_ms: u64) -> Option<Instant> {
        let now = Instant::now();
        let wait = self.free.saturating_duration_since(now);
        if wait > Duration::from_millis(buffer_ms) { self.dropped += 1; return None }
        self.waited += wait.as_secs_f64() * 1000.0;
        self.passed += 1;
        self.free = self.free.max(now) + Duration::from_secs_f64((bytes + 48) as f64 * 8.0 / (mbit * 1e6));
        Some(self.free)
    }
}

/// If the sixth field is set, the packet has also passed that computer's download line. The last one is the home it came from.
type Packet = Reverse<(Instant, u64, SocketAddr, SocketAddr, Vec<u8>, Option<usize>, IpAddr)>;

#[derive(Default)]
struct World { hosts: Vec<Host>, road: BinaryHeap<Packet>, n: u64 }

struct Sim { w: Mutex<World>, stop: AtomicBool, no_stun: AtomicBool }

const STUN: &str = "198.18.0.1:3478";
/// An update server on the local network: it only sees our local address.
const LAN_STUN: &str = "192.168.0.1:3478";

struct Port { sim: Arc<Sim>, me: usize, local: SocketAddr, inbox: Mutex<mpsc::Receiver<(Vec<u8>, SocketAddr)>> }

fn chance() -> f64 { swarmpatch_core::random_below(1_000_000) as f64 / 1e6 }

impl Sim {
    fn new() -> Arc<Self> {
        let s = Arc::new(Self { w: Default::default(), stop: false.into(), no_stun: false.into() });
        let t = s.clone();
        std::thread::spawn(move || while !t.stop.load(Relaxed) { t.deliver(); std::thread::sleep(Duration::from_micros(500)); });
        s
    }

    fn port(self: &Arc<Self>, public: &str, local: &str, line: Line) -> Box<Port> {
        let (tx, rx) = mpsc::channel();
        let mut w = self.w.lock().unwrap();
        let local: SocketAddr = local.parse().unwrap();
        w.hosts.push(Host {
            local, public: public.parse().unwrap(), line, inbox: tx, ports: HashMap::new(), allowed: HashMap::new(),
            dead: false, up: Queue::new(), down: Queue::new(),
        });
        Box::new(Port { sim: self.clone(), me: w.hosts.len() - 1, local, inbox: Mutex::new(rx) })
    }

    fn send(&self, me: usize, to: SocketAddr, data: &[u8]) {
        let mut w = self.w.lock().unwrap();
        w.n += 1;
        let n = w.n;
        let h = &mut w.hosts[me];
        if h.dead { return }
        let lan = !swarmpatch_core::api::is_public(to.ip()) && to != STUN.parse().unwrap();
        let home = h.public;
        let from = if lan || h.line.nat == Nat::Open { h.local } else {
            let key = (h.line.nat == Nat::Mobile).then_some(to);
            let next = 40_000 + (me * 1000 + h.ports.len() * 7) as u16;
            let p = *h.ports.entry(key).or_insert(next);
            h.allowed.entry(p).or_default().insert(to);
            SocketAddr::new(h.public, p)
        };
        let mut at = Instant::now();
        if !lan {
            let Some(out) = h.up.pass(data.len(), h.line.mbit, h.line.buffer_ms) else { return };
            if chance() < h.line.loss { return }
            at = out + Duration::from_millis(h.line.delay_ms) + Duration::from_secs_f64(h.line.jitter_ms as f64 * chance() / 1000.0);
        }
        w.road.push(Reverse((at, n, from, to, data.to_vec(), None, home)));
    }

    fn deliver(&self) {
        let mut w = self.w.lock().unwrap();
        let w = &mut *w;
        while w.road.peek().is_some_and(|p| p.0 .0 <= Instant::now()) {
            let Reverse((_, _, from, to, data, passed, home)) = w.road.pop().unwrap();
            if let Some(me) = passed { let _ = w.hosts[me].inbox.send((data, from)); continue }
            if [STUN, LAN_STUN].iter().any(|s| to == s.parse().unwrap()) {
                if let Some(a) = stun::answer(&data, from).filter(|_| !self.no_stun.load(Relaxed)) {
                    w.n += 1;
                    w.road.push(Reverse((Instant::now() + Duration::from_millis(5), w.n, to, from, a, None, home)));
                }
                continue;
            }
            for (me, h) in w.hosts.iter_mut().enumerate().filter(|(_, h)| !h.dead) {
                // Local addresses only lead to someone in the same home.
                let local = !swarmpatch_core::api::is_public(to.ip());
                let open = h.local == to && if local { h.public == home || from.port() == 3478 } else { h.line.nat == Nat::Open };
                let through = h.public == to.ip() && h.line.nat != Nat::Open && h.allowed.get(&to.port()).is_some_and(|a| a.contains(&from));
                if !open && !through { continue }
                if h.line.down == 0.0 { let _ = h.inbox.send((data.clone(), from)); continue }
                if let Some(at) = h.down.pass(data.len(), h.line.down, h.line.buffer_ms) {
                    w.n += 1;
                    w.road.push(Reverse((at, w.n, from, to, data.clone(), Some(me), home)));
                }
            }
        }
    }

    fn kill(&self, me: usize) { self.w.lock().unwrap().hosts[me].dead = true; }
    fn revive(&self, me: usize) { self.w.lock().unwrap().hosts[me].dead = false; }
    /// Average wait (ms) on the upload and the download line since the last call, and dropped packets (%).
    fn queue(&self, me: usize) -> [(f64, f64); 2] {
        let h = &mut self.w.lock().unwrap().hosts[me];
        [&mut h.up, &mut h.down].map(|q| {
            let was = std::mem::replace(q, Queue { free: q.free, ..Queue::new() });
            let all = (was.passed + was.dropped).max(1) as f64;
            (was.waited / was.passed.max(1) as f64, was.dropped as f64 * 100.0 / all)
        })
    }
}

impl Udp for Port {
    fn send(&self, to: SocketAddr, data: &[u8]) { self.sim.send(self.me, to, data) }
    fn recv(&self, buf: &mut [u8]) -> Option<(usize, SocketAddr)> {
        let (d, from) = self.inbox.lock().unwrap().recv_timeout(Duration::from_millis(500)).ok()?;
        buf[..d.len()].copy_from_slice(&d);
        Some((d.len(), from))
    }
    fn port(&self) -> u16 { self.local.port() }
    fn local_ip(&self, _: SocketAddr) -> Option<IpAddr> { Some(self.local.ip()) }
}

struct Files { tmp: tempfile::TempDir, build: PathBuf, m: Manifest, digest: Sha, key: SigningKey }

fn files(bytes: usize) -> Files {
    let tmp = tempfile::tempdir().unwrap();
    let build = tmp.path().join("b");
    fs::create_dir(&build).unwrap();
    let mut x = 88172645463325252u64;
    let data: Vec<u8> = (0..bytes / 8).flat_map(|_| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; x.to_le_bytes() }).collect();
    fs::write(build.join("data"), data).unwrap();
    let key = SigningKey::from_bytes(&[4; 32]);
    let o = publish::Options { app: "a", version: "1", notes: "", critical: false, keep: &[] };
    let m = publish::publish(&build, &tmp.path().join("o"), &key, &o).unwrap();
    let s: swarmpatch_core::SignedManifest = serde_json::from_slice(&fs::read(build.join("swarmpatch.version")).unwrap()).unwrap();
    Files { build, digest: s.digest(), m, tmp, key }
}

struct Peer { net: Arc<Net>, id: String, addrs: Vec<SocketAddr>, bell: Arc<Bell>, store: Arc<Store>, me: usize }

fn peer(sim: &Arc<Sim>, n: u8, line: Line) -> Peer {
    let public = format!("85.0.0.{n}");
    let local = if line.nat == Nat::Open { format!("{public}:5000") } else { format!("192.168.{n}.2:5000") };
    let port = sim.port(&public, &local, line);
    let (me, id) = (port.me, Sha::of(&[n]).to_string());
    let (bell, store) = (Arc::new(Bell::default()), Arc::new(Store::default()));
    let net = Net::new(port, store.clone(), &id, bell.clone());
    net.set_stun(vec![], vec![STUN.parse().unwrap()]);
    let t = Instant::now();
    while net.public().is_none() { assert!(t.elapsed().as_secs() < 8, "didn't learn the address"); std::thread::sleep(Duration::from_millis(5)); }
    Peer { addrs: vec![net.public().unwrap()], net, id, bell, store, me }
}

/// Someone who has all files and no upload limit.
fn seed(sim: &Arc<Sim>, n: u8, line: Line, f: &Files) -> Peer {
    let p = peer(sim, n, line);
    p.store.add_file(f.build.join("data"), &f.m.files[0].chunks);
    p.store.add_swarm(f.digest, &f.m);
    p.net.share.store(true, Relaxed);
    p
}

fn leech(sim: &Arc<Sim>, n: u8, line: Line, f: &Files) -> (Peer, Arc<Job>) {
    let p = peer(sim, n, line);
    let dir = f.tmp.path().join(format!("i{n}"));
    fs::create_dir(&dir).unwrap();
    let public_key = hex::encode(f.key.verifying_key().to_bytes());
    let i = Install::open(&dir, Config { app: "a".into(), server: "http://x".into(), public_key }).unwrap();
    let job = Arc::new(prepare(&i, &f.m, f.digest, p.store.clone(), &AtomicBool::new(false)).unwrap());
    p.net.begin(job.clone(), f.digest);
    p.net.share.store(true, Relaxed);
    (p, job)
}

/// Tells both sides at the same time, as the server does.
fn introduce(down: &Peer, up: &Peer) {
    up.net.punch(down.addrs.clone());
    down.net.connect(&up.id, up.addrs.clone());
}

/// Waits for the download to finish; returns the seconds.
#[track_caller]
fn wait(job: &Job, secs: u64) -> f64 {
    let t = Instant::now();
    while !job.finished() {
        let s = job.stats();
        assert!(t.elapsed().as_secs() < secs, "not downloaded: {}/{} {:?}", s.done, job.total, s.fatal);
        std::thread::sleep(Duration::from_millis(5));
    }
    t.elapsed().as_secs_f64()
}

/// Is the downloaded file really identical?
fn check(f: &Files, n: u8) {
    let p = f.tmp.path().join(format!("i{n}/.swarmpatch/staging/1/files/data"));
    assert_eq!(Sha::of_file(&p).unwrap(), f.m.files[0].sha256);
}

#[test]
fn connects_through_two_home_routers() {
    let (sim, f) = (Sim::new(), files(8 << 20));
    let up = seed(&sim, 1, HOME, &f);
    let (down, job) = leech(&sim, 2, HOME, &f);
    assert_ne!(up.addrs[0].port(), 5000, "simulation: the port number should have changed");
    introduce(&down, &up);
    let t = wait(&job, 20);
    println!("two homes: 8 MB in {t:.2} s ({:.0} Mbit/s on a 200 Mbit/s line)", 8.0 * 8.4 / t);
    check(&f, 2);
}

/// Someone on a mobile connection can connect to someone with an open port, in both directions.
#[test]
fn mobile_and_open_connect() {
    let (sim, f) = (Sim::new(), files(2 << 20));
    let (mobile, open) = (Line { nat: Nat::Mobile, ..HOME }, Line { nat: Nat::Open, ..HOME });
    let up = seed(&sim, 1, mobile, &f);
    let (down, job) = leech(&sim, 2, open, &f);
    introduce(&down, &up);
    wait(&job, 20);
    check(&f, 2);
    let up = seed(&sim, 3, open, &f);
    let (down, job) = leech(&sim, 4, mobile, &f);
    introduce(&down, &up);
    wait(&job, 20);
    check(&f, 4);
}

/// Two mobile connections can't reach each other: this must be noticed quickly, so that the server can step in.
#[test]
fn unreachable_peer_is_noticed_quickly() {
    let (sim, f) = (Sim::new(), files(1 << 20));
    let mobile = Line { nat: Nat::Mobile, ..HOME };
    let up = seed(&sim, 1, mobile, &f);
    let (down, job) = leech(&sim, 2, mobile, &f);
    introduce(&down, &up);
    let t = Instant::now();
    let mut ended = vec![];
    while ended.is_empty() { assert!(t.elapsed().as_secs() < 12); down.bell.wait(Duration::from_millis(100)); ended = down.net.ended(); }
    println!("noticed after {:.1} seconds that the peer can't be reached", t.elapsed().as_secs_f64());
    assert_eq!(ended, [(up.id.clone(), End::Unreachable)]);
    assert_eq!(job.stats().done, 0);
}

/// A distant country, on a line with losses and reordering.
#[test]
fn distant_line_with_losses() {
    let (sim, f) = (Sim::new(), files(24 << 20));
    let line = Line { delay_ms: 50, jitter_ms: 4, loss: 0.01, mbit: 50.0, ..HOME };
    let up = seed(&sim, 1, line, &f);
    let (down, job) = leech(&sim, 2, line, &f);
    introduce(&down, &up);
    let t = wait(&job, 50);
    let mbit = 24.0 * 8.4 / t;
    println!("distant line with losses (50 Mbit/s, 100 ms, 1% loss): {mbit:.0} Mbit/s");
    // A control that takes loss for congestion (like TCP Reno) is stuck at 1-2 Mbit/s on this line. The
    // simulation runs in real time, so the machine matters too: 33-38 on a desktop, down to 21 on GitHub.
    assert!(mbit > 12.0, "too slow: {mbit:.0}");
    check(&f, 2);
}

/// The uploader's line is narrow and its buffer large: an update must not fill the line and add lag to a game.
#[test]
fn does_not_clog_the_line() {
    let (sim, f) = (Sim::new(), files(20 << 20));
    let line = Line { mbit: 20.0, buffer_ms: 1000, delay_ms: 15, ..HOME };
    let up = seed(&sim, 1, line, &f);
    let (down, job) = leech(&sim, 2, line, &f);
    introduce(&down, &up);
    let t = wait(&job, 40);
    let (mbit, queue) = (20.0 * 8.4 / t, sim.queue(up.me)[0].0);
    println!("20 Mbit/s line: {mbit:.1} Mbit/s, average added delay {queue:.0} ms (1000 ms buffer)");
    assert!(mbit > 13.0, "doesn't use the line: {mbit:.1}");
    assert!(queue < 100.0, "clogs the line: {queue:.0} ms");
}

/// Six people start downloading from the same person, one after another. A newcomer must not mistake the
/// full line for an empty one and add even more delay, and they should share the line about equally.
#[test]
fn does_not_clog_in_a_crowd() {
    let (sim, f) = (Sim::new(), files(40 << 20));
    let line = Line { mbit: 40.0, buffer_ms: 2000, delay_ms: 15, ..HOME };
    let up = seed(&sim, 1, line, &f);
    let mut all = vec![];
    for n in 2..8 {
        let (down, job) = leech(&sim, n, HOME, &f);
        introduce(&down, &up);
        all.push((down, job));
        std::thread::sleep(Duration::from_millis(1000));
        println!("{} downloading: added delay {:.0} ms", n - 1, sim.queue(up.me)[0].0);
    }
    let before: Vec<u64> = all.iter().map(|(_, j)| j.stats().done).collect();
    std::thread::sleep(Duration::from_secs(5));
    let got: Vec<f64> = all.iter().zip(before).map(|((_, j), b)| (j.stats().done - b) as f64 * 8.0 / 5e6).collect();
    let queue = sim.queue(up.me)[0].0;
    println!("6 downloading on a 40 Mbit/s line: {got:.1?} Mbit/s, added delay {queue:.0} ms");
    assert!(queue < 80.0, "clogs the line: {queue:.0} ms");
    assert!(got.iter().sum::<f64>() > 28.0, "doesn't use the line");
    assert!(got.iter().all(|g| *g > 3.0), "not shared equally");
}

/// From eight fast sources to someone with a narrow download line: this time it must not clog its own line.
#[test]
fn narrow_download_line() {
    let (sim, f) = (Sim::new(), files(48 << 20));
    let ups: Vec<Peer> = (2..10).map(|n| seed(&sim, n, HOME, &f)).collect();
    let (down, job) = leech(&sim, 1, Line { down: 30.0, buffer_ms: 1500, ..HOME }, &f);
    for u in &ups { introduce(&down, u); std::thread::sleep(Duration::from_millis(100)); }
    std::thread::sleep(Duration::from_secs(3));
    let (first, before) = (sim.queue(down.me)[1].0, job.stats().done);
    std::thread::sleep(Duration::from_secs(6));
    let ((queue, _), mbit) = (sim.queue(down.me)[1], (job.stats().done - before) as f64 * 8.0 / 6e6);
    println!("8 sources, 30 Mbit/s download: {mbit:.1} Mbit/s, added delay {first:.0} ms at first, then {queue:.0} ms");
    assert!(queue < 130.0, "clogs the download line: {queue:.0} ms");
    assert!(mbit > 20.0, "doesn't use the line: {mbit:.1}");
}

/// With a very small buffer, packets are dropped before any delay builds up; it must notice that and slow down.
#[test]
fn line_with_a_small_buffer() {
    let (sim, f) = (Sim::new(), files(40 << 20));
    let up = seed(&sim, 1, Line { mbit: 30.0, buffer_ms: 12, delay_ms: 15, ..HOME }, &f);
    let all: Vec<_> = (2..5).map(|n| { let l = leech(&sim, n, HOME, &f); introduce(&l.0, &up); l }).collect();
    std::thread::sleep(Duration::from_secs(4));
    let (first, before) = (sim.queue(up.me)[0].1, all.iter().map(|l| l.1.stats().done).sum::<u64>());
    std::thread::sleep(Duration::from_secs(6));
    let mbit = (all.iter().map(|l| l.1.stats().done).sum::<u64>() - before) as f64 * 8.0 / 6e6;
    let lost = sim.queue(up.me)[0].1;
    println!("30 Mbit/s line with a 12 ms buffer: {mbit:.1} Mbit/s, dropped packets {first:.1}% at first, then {lost:.1}%");
    assert!(lost < 4.0, "drops too many packets: {lost:.1}%");
    assert!(mbit > 15.0, "doesn't use the line: {mbit:.1}");
}

/// One of the sources disappears; the others complete the download. Downloaders also give to each other.
#[test]
fn lost_source_and_chain() {
    let (sim, f) = (Sim::new(), files(16 << 20));
    let line = Line { mbit: 30.0, ..HOME };
    let (a, b) = (seed(&sim, 1, line, &f), seed(&sim, 2, line, &f));
    let (c, c_job) = leech(&sim, 3, line, &f);
    // d only knows c, which is still downloading itself.
    let (d, d_job) = leech(&sim, 4, line, &f);
    introduce(&c, &a);
    introduce(&c, &b);
    introduce(&d, &c);
    while c_job.stats().done < 4 << 20 { std::thread::sleep(Duration::from_millis(10)); }
    sim.kill(a.me);
    wait(&c_job, 40);
    wait(&d_job, 40);
    check(&f, 3);
    check(&f, 4);
    assert!(d_job.stats().from_peers.keys().eq([&c.id]));
    assert!(c.net.sent.load(Relaxed) >= 16 << 20);
    sim.stop.store(true, Relaxed);
}

/// The upload limit is respected; when sharing is turned off, a running upload is cut immediately.
#[test]
fn limit_and_turning_off() {
    let (sim, f) = (Sim::new(), files(16 << 20));
    let up = seed(&sim, 1, HOME, &f);
    up.net.kib_per_sec.store(1024, Relaxed);
    let (down, job) = leech(&sim, 2, HOME, &f);
    introduce(&down, &up);
    std::thread::sleep(Duration::from_secs(5));
    let sent = up.net.sent.load(Relaxed);
    println!("sent {:.1} MiB in 5 seconds with a limit of 1 MiB/s", sent as f64 / 1048576.0);
    assert!((3 << 20..=(5 << 20) + 65536).contains(&sent), "{sent}");
    up.net.stop_sharing();
    std::thread::sleep(Duration::from_millis(100));
    let sent = up.net.sent.load(Relaxed);
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(up.net.sent.load(Relaxed), sent, "kept uploading after sharing was turned off");
    assert_eq!(down.net.open_links(), 0);
    assert!(!job.finished());
}

fn addr(s: &str) -> SocketAddr { s.parse().unwrap() }

fn silent(n: u8) -> SocketAddr { SocketAddr::new([198, 18, 0, n].into(), 3478) }

/// The update server's name resolves to several addresses in a different order every time, and none of them answers.
#[test]
fn address_is_found_although_the_order_changes() {
    let sim = Sim::new();
    let net = Net::new(sim.port("85.0.0.1", "192.168.1.2:5000", HOME), Default::default(), &Sha::of(b"a").to_string(), Default::default());
    let t = Instant::now();
    for n in 0.. {
        let mut ours = vec![silent(7), silent(8)];
        ours.rotate_left(n % 2);
        net.set_stun(ours, vec![silent(9), addr(STUN)]);
        if net.public().is_some() { break }
        assert!(t.elapsed().as_secs() < 2, "didn't learn the address");
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(net.public().unwrap().ip(), IpAddr::from([85, 0, 0, 1]));
}

/// An update server at home or in the office only sees local addresses.
#[test]
fn update_server_on_the_local_network() {
    let sim = Sim::new();
    let open = |n: u8, others| {
        let net = Net::new(sim.port(&format!("85.0.0.{n}"), &format!("192.168.{n}.2:5000"), HOME), Default::default(), "", Default::default());
        net.set_stun(vec![addr(LAN_STUN)], others);
        std::thread::sleep(Duration::from_millis(1000));
        net.public().unwrap()
    };
    // Those outside need our address on the internet; it must not matter who answers first.
    assert_eq!(open(1, vec![addr(STUN)]).ip(), IpAddr::from([85, 0, 0, 1]));
    // Without internet, everyone is on the same local network.
    assert_eq!(open(2, vec![silent(9)]), addr("192.168.2.2:5000"));
}

/// Opens a user's program, with a real update server over HTTP.
fn open(sim: &Arc<Sim>, n: u8, nat: Nat, i: Install) -> (Arc<Engine>, usize) {
    let port = sim.port(&format!("85.0.0.{n}"), &format!("192.168.{n}.2:5000"), Line { nat, ..HOME });
    let me = port.me;
    let exe = i.file("game.exe");
    (Engine::start_on(i, exe, Some(port)).unwrap(), me)
}

/// A server with the usual settings and one user who already has version 2. Being behind a web proxy, the server can't
/// tell anyone their address, and some of the servers that it suggests don't answer either.
fn behind_a_proxy() -> (Arc<Sim>, common::World, Arc<Engine>, usize) {
    let sim = Sim::new();
    let stun = [silent(7).to_string(), silent(8).to_string(), STUN.into()].to_vec();
    let w = common::World::exact(Policy { min_seeds: 1, ..Default::default() }, stun);
    w.publish(1);
    w.publish(2);
    let (a, me) = open(&sim, 1, Nat::Home, w.player("1", &common::sharing(true)));
    common::until("the first wave is ready", 20, || a.ready());
    (sim, w, a, me)
}

/// Waits until the second user has the update, which must have come from the first one.
#[track_caller]
fn from_the_first(b: Arc<Engine>, secs: u64) {
    let t = Instant::now();
    common::until("the second user is ready", secs, || b.ready());
    println!("{}: ready after {:.1} s", std::thread::current().name().unwrap(), t.elapsed().as_secs_f64());
    assert_eq!(b.status().from_server, 0, "used the server");
    b.stop();
}

/// Whoever opens the program after the release has to connect to the first wave right away.
#[test]
fn connects_when_the_update_server_is_behind_a_proxy() {
    let (sim, w, a, _) = behind_a_proxy();
    from_the_first(open(&sim, 2, Nat::Home, w.player("2", &common::sharing(true))).0, 8);
    a.stop();
}

/// A source that couldn't be reached at first gets another chance soon, not after a minute.
#[test]
fn unreachable_source_is_tried_again() {
    let (sim, w, a, me) = behind_a_proxy();
    // Once someone has received the update from the first user, the server no longer looks for a replacement.
    from_the_first(open(&sim, 3, Nat::Home, w.player("3", &common::sharing(true))).0, 8);
    sim.kill(me);
    let (b, _) = open(&sim, 2, Nat::Home, w.player("2", &common::sharing(true)));
    std::thread::sleep(Duration::from_secs(12));
    assert_eq!(b.status().from_peers, 0);
    sim.revive(me);
    from_the_first(b, 15);
    a.stop();
}

/// Sources that were told no address, or a wrong one, are asked again as soon as we know ours.
#[test]
fn address_that_arrives_late() {
    let (sim, w, a, _) = behind_a_proxy();
    sim.no_stun.store(true, Relaxed);
    let (b, _) = open(&sim, 2, Nat::Home, w.player("2", &common::sharing(true)));
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(b.status().from_peers, 0);
    sim.no_stun.store(false, Relaxed);
    from_the_first(b, 8);
    a.stop();
}

/// A source that has just been opened can be reached at once, not only after its next regular check-in, and although
/// the server still holds the request for news that it made before it was closed.
#[test]
fn reopened_source() {
    let (sim, w, a, me) = behind_a_proxy();
    std::thread::sleep(Duration::from_secs(1));
    a.stop();
    sim.kill(me);
    let (a, _) = open(&sim, 1, Nat::Home, w.install("1"));
    std::thread::sleep(Duration::from_secs(1));
    from_the_first(open(&sim, 2, Nat::Home, w.player("2", &common::sharing(true))).0, 8);
    a.stop();
}

/// If nobody can connect to the first wave, the next in line takes its place instead of everyone waiting for the server.
#[test]
fn first_wave_that_nobody_can_reach() {
    let sim = Sim::new();
    let policy = Policy { min_seeds: 1, seed_percent: 0.0, heartbeat_secs: 1, busy_secs: 1, ..Default::default() };
    let w = common::World::exact(policy, vec![STUN.into()]);
    w.publish(1);
    let player = |n: u8, nat| open(&sim, n, nat, w.player(&n.to_string(), &common::sharing(true))).0;
    // The first user has been online the longest, but on a network that uses a new port for every connection.
    let mut all = vec![player(1, Nat::Mobile)];
    std::thread::sleep(Duration::from_secs(4));
    all.extend([2, 3, 4].map(|n| player(n, Nat::Home)));
    common::until("everyone is online", 10, || all.iter().all(|e| e.status().state == "up_to_date"));
    std::thread::sleep(Duration::from_secs(1));
    w.publish(2);
    let t = Instant::now();
    common::until("everyone is ready", 30, || all.iter().all(|e| e.ready()));
    println!("everyone is ready after {:.1} s", t.elapsed().as_secs_f64());
    // Two copies of 13 MB: one for the first user and one for whoever took their place.
    let (origin, _) = w.app.with_db(|d| d.traffic("game", 2)).unwrap();
    assert!(origin < 30_000_000, "from the server: {origin}");
    all.iter().for_each(|e| e.stop());
}
