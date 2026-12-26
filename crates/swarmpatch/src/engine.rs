//! The engine that runs in the background: checks in, downloads, shares, and gets a new version ready to install.
use crate::{
    apply, download::{self, json, Job}, http::Http, net::{End, Net, Socket, Udp}, state::*, store::Store,
    sync::{spawn, Bell, Mutex},
};
use anyhow::{bail, ensure, Context, Result};
use swarmpatch_core::{api::*, Manifest, Sha, SignedManifest};
use std::{
    collections::{HashMap, HashSet, VecDeque}, fs::{self, File}, net::{SocketAddr, ToSocketAddrs}, path::PathBuf,
    sync::{atomic::{AtomicBool, AtomicU64, Ordering::Relaxed}, Arc, OnceLock}, time::{Duration, Instant},
};

/// Number of peers to download from at the same time; connection attempts may go a little above it.
const MAX_OPEN: usize = 8;
const MAX_LINKS: usize = 14;
const SERVER_WORKERS: usize = 4;
const SLOW_WINDOW: Duration = Duration::from_secs(60);

/// Is downloading from peers so slow that we should ask the server for help?
fn is_slow(bytes: u64, secs: u64, left: u64) -> bool {
    let rate = bytes / secs.max(1);
    // Very slow, or medium speed but more than five minutes to go at this rate.
    rate < 50 * 1024 || (rate < 512 * 1024 && left / rate > 300)
}

#[derive(PartialEq)]
enum Fetch { Complete, Newer, Stopped }

pub struct Engine {
    pub i: Install,
    pub id: String,
    secret: String,
    http: Http,
    /// The running program itself; without a version file, it tells us which version this is.
    exe: PathBuf,
    udp: Mutex<Option<Box<dyn Udp>>>,
    store: Arc<Store>,
    net: OnceLock<Arc<Net>>,
    bell: Arc<Bell>,
    ended: Bell,
    stop: AtomicBool,
    /// Check in again without waiting.
    check: AtomicBool,
    latest: AtomicU64,
    /// Newest version that we have in full, and the one waiting to be installed, if any.
    have: AtomicU64,
    ready: AtomicU64,
    settings: Mutex<Settings>,
    status: Mutex<Status>,
    /// Resolved addresses of the update server.
    server: Mutex<Vec<SocketAddr>>,
    /// Our address on the internet at the last check-in.
    told: Mutex<Option<SocketAddr>>,
    job: Mutex<Option<Arc<Job>>>,
    locks: Mutex<(Option<File>, Option<File>)>,
}

impl Engine {
    pub fn start(i: Install, exe: PathBuf) -> Result<Arc<Self>> { Self::start_on(i, exe, None) }

    pub fn start_on(i: Install, exe: PathBuf, udp: Option<Box<dyn Udp>>) -> Result<Arc<Self>> {
        let secret = i.secret()?;
        let e = Arc::new(Self {
            id: peer_id(&secret).context("the identity file is corrupt")?, http: Http::new(&i.cfg.server)?, secret, exe, udp: Mutex::new(udp),
            store: Default::default(), net: OnceLock::new(), bell: Default::default(), ended: Default::default(),
            stop: false.into(), check: false.into(), latest: 0.into(), have: 0.into(), ready: 0.into(),
            settings: Mutex::new(i.settings()), status: Mutex::new(Status { state: "checking", ..Default::default() }),
            server: Default::default(), told: Default::default(), job: Default::default(), locks: Mutex::new((None, i.presence())), i,
        });
        let t = e.clone();
        spawn("swarm-engine", move || {
            // Even if `run` crashes, `stop` must not wait in vain.
            struct Done(Arc<Engine>);
            impl Drop for Done { fn drop(&mut self) { self.0.ended.ring() } }
            let t = Done(t);
            t.0.run();
        });
        Ok(e)
    }

    // ------------------------------------------------ called by the program

    pub fn status(&self) -> Status {
        let mut s = self.status.lock().clone();
        let set = self.settings.lock().clone();
        s.sharing = set.share;
        if set.share && !set.notice_seen { s.notice = NOTICE.into() }
        if let Some(j) = &*self.job.lock() {
            let t = j.stats();
            (s.downloaded, s.total, s.from_server, s.from_peers) = (t.done, j.total, t.from_server, t.from_peers.values().sum());
        }
        if let Some(n) = self.net.get() { (s.peers, s.uploaded) = (n.open_links(), n.sent.load(Relaxed)) }
        s
    }

    pub fn ready(&self) -> bool { self.ready.load(Relaxed) > 0 }

    /// The sharing notice; only the first call returns it. Sharing doesn't start before this text has been fetched.
    pub fn notice(&self) -> Option<&'static str> {
        let s = self.settings.lock().clone();
        if !s.share || s.notice_seen { return None }
        self.change(Settings { notice_seen: true, ..s });
        Some(NOTICE)
    }

    pub fn set_share(&self, on: bool) {
        let s = self.settings.lock().clone();
        self.change(Settings { share: on, notice_seen: true, ..s });
    }

    /// Upload limit in KiB/s; 0 means no limit.
    pub fn set_upload_limit(&self, kib: u64) {
        let s = self.settings.lock().clone();
        self.change(Settings { upload_kib: kib, ..s });
    }

    fn change(&self, s: Settings) {
        let _ = self.i.save_settings(&s);
        *self.settings.lock() = s;
        self.obey();
        self.check_now();
    }

    pub fn check_now(&self) {
        self.check.store(true, Relaxed);
        self.bell.ring();
    }

    /// Stops everything and releases the locks. Waits for writes to finish, for two seconds at most.
    pub fn stop(&self) {
        if self.stop.swap(true, Relaxed) { return }
        if let Some(j) = &*self.job.lock() { j.close() }
        if let Some(n) = self.net.get() { n.close() }
        self.bell.ring();
        self.ended.wait(Duration::from_secs(2));
        *self.locks.lock() = (None, None);
    }

    // ------------------------------------------------ the engine

    fn stopped(&self) -> bool { self.stop.load(Relaxed) }

    /// Applies the user's preference to the network. Turning sharing off cuts running uploads immediately.
    fn obey(&self) -> bool {
        let s = self.settings.lock().clone();
        let on = s.share && s.notice_seen;
        if let Some(n) = self.net.get() {
            n.kib_per_sec.store(s.upload_kib, Relaxed);
            if on { n.share.store(!self.stopped(), Relaxed) } else if n.share.load(Relaxed) { n.stop_sharing() }
        }
        on
    }

    /// Has our address on the internet changed since the last check-in? Others can only reach us at the new one.
    fn moved(&self) -> bool { self.net.get().is_some_and(|n| n.public() != *self.told.lock()) }

    /// Waits until the time is up, `check_now` is called or we are stopped; those who share don't wait with a new address.
    fn nap(&self, d: Duration) {
        let end = Instant::now() + d;
        let shares = || self.net.get().is_some_and(|n| n.share.load(Relaxed));
        while !self.stopped() && !self.check.swap(false, Relaxed) && !(shares() && self.moved()) {
            let now = Instant::now();
            if now >= end { break }
            self.bell.wait(end - now);
        }
    }

    fn run(self: &Arc<Self>) {
        while !self.stopped() && self.locks.lock().0.is_none() {
            let got = self.i.manager();
            if got.is_none() { self.nap(Duration::from_secs(10)) }
            self.locks.lock().0 = got;
        }
        // Without a network, the waits double each time; if Wi-Fi connects late, we don't lose minutes.
        let mut wait = 2;
        let mut step = |r: Result<u64>| match r {
            Ok(n) => { wait = 2; n }
            Err(e) => {
                if !self.stopped() { self.fail(format!("{e:#}")) }
                wait = (wait * 2).min(300);
                wait
            }
        };
        loop {
            if self.stopped() { return }
            match self.setup() {
                Ok(true) => break,
                Ok(false) => return,
                e => { let n = step(e.map(|_| 0)); self.nap(Duration::from_secs(n)) }
            }
        }
        let t = self.clone();
        spawn("swarm-news", move || t.news());
        while !self.stopped() {
            let n = step(self.round());
            self.nap(Duration::from_secs(n));
        }
        let _ = self.checkin_within(Checkin { complete: self.have.load(Relaxed), leaving: true, ..Default::default() }, 1);
    }

    fn fail(&self, why: String) {
        let mut s = self.status.lock();
        s.error = why;
        if self.ready.load(Relaxed) == 0 { s.state = "error" }
    }

    /// Recognizes the installed version and opens the network. `false`: this program can't be updated.
    fn setup(&self) -> Result<bool> {
        let _ = fs::remove_file(self.i.state.join(crate::host::HELPER));
        if self.i.installed().is_none() && !self.recognize()? {
            let mut s = self.status.lock();
            (s.state, s.error) = ("off", "the file swarmpatch.version is missing or was signed with a different key".into());
            return Ok(false);
        }
        self.load();
        let udp = match self.udp.lock().take() { Some(u) => u, None => Box::new(Socket::open().context("couldn't open the network")?) };
        let net = Net::new(udp, self.store.clone(), &self.id, self.bell.clone());
        let _ = self.net.set(net.clone());
        self.obey();
        // We ask the update server itself for our address first; we may not need anyone else.
        net.set_stun(self.stun(&[]).0, vec![]);
        for _ in 0..6 {
            if net.public().is_none() { self.bell.wait(Duration::from_millis(50)); }
        }
        Ok(true)
    }

    /// Offers the chunks of the installed version and of the one waiting to be installed.
    fn load(&self) {
        let mut st = self.status.lock();
        if let Some((s, m)) = self.i.installed() {
            for f in &m.files { self.store.add_file(self.i.file(&f.path), &f.chunks) }
            self.store.add_swarm(s.digest(), &m);
            self.have.store(m.sequence, Relaxed);
            st.version = m.version;
        }
        if let Some((r, m)) = self.i.ready() {
            let root = self.i.stage_dir(m.sequence).join("files");
            for f in &m.files {
                let staged = r.staged.iter().any(|s| s.path == f.path);
                self.store.add_file(if staged { root.join(&f.path) } else { self.i.file(&f.path) }, &f.chunks);
            }
            self.store.add_swarm(r.signed.digest(), &m);
            self.have.store(m.sequence, Relaxed);
            self.ready.store(m.sequence, Relaxed);
            (st.state, st.new_version, st.notes, st.critical) = ("ready", m.version, m.notes, m.critical);
            let f = self.i.failure();
            if f.seq == m.sequence && f.count > 0 { st.error = format!("the update couldn't be installed: {}", f.error) }
        }
    }

    /// A program distributed without a version file (for example a single exe): ask the server by its hash.
    fn recognize(&self) -> Result<bool> {
        if self.i.marker().exists() || self.exe.parent() != Some(&*self.i.dir) { return Ok(false) }
        let path = format!("/v1/{}/find/{}", self.i.cfg.app, Sha::of_file(&self.exe)?);
        let r = self.http.send("GET", &path, &[], b"", 64 << 20, Duration::from_secs(30))?;
        if r.code == 404 { return Ok(false) }
        let s: SignedManifest = json(r)?;
        let m = s.verify(&self.i.cfg.public_key, &self.i.cfg.app)?;
        let same = |f: &swarmpatch_core::FileEntry| f.keep || Sha::of_file(&self.i.file(&f.path)).is_ok_and(|h| h == f.sha256);
        if !m.files.iter().all(same) { return Ok(false) }
        self.i.write_atomic(&self.i.marker(), &serde_json::to_vec(&s)?)?;
        Ok(true)
    }

    /// One check-in and, if needed, a download. Returns the seconds to wait until the next check-in.
    fn round(&self) -> Result<u64> {
        let have = self.have.load(Relaxed);
        let r = self.checkin(Checkin { complete: have, ..Default::default() })?;
        if r.latest > have {
            self.download(r)?;
            return Ok(0);
        }
        let mut s = self.status.lock();
        if self.ready.load(Relaxed) == 0 { (s.state, s.error) = ("up_to_date", String::new()) }
        Ok(r.next_secs.clamp(1, 3600))
    }

    fn post<T: serde::de::DeserializeOwned>(&self, what: &str, body: &impl serde::Serialize, idle: u64) -> Result<T> {
        let h = [(H_SECRET, &*self.secret), ("content-type", "application/json")];
        let path = format!("/v1/{}/{what}", self.i.cfg.app);
        json(self.http.send("POST", &path, &h, &serde_json::to_vec(body)?, 4 << 20, Duration::from_secs(idle))?)
    }

    fn checkin(&self, req: Checkin) -> Result<CheckinReply> { self.checkin_within(req, 30) }

    fn checkin_within(&self, mut req: Checkin, secs: u64) -> Result<CheckinReply> {
        // Another copy of the program may have changed them.
        *self.settings.lock() = self.i.settings();
        req.sharing = self.obey();
        *self.told.lock() = self.net.get().and_then(|n| n.public());
        // If someone neither shares nor downloads, even the server doesn't get their address.
        if (req.sharing || req.want > 0) && !req.leaving { req.addrs = self.addrs() }
        let r: CheckinReply = self.post("checkin", &req, secs)?;
        self.latest.store(r.latest, Relaxed);
        if let Some(n) = self.net.get() {
            let (ours, others) = self.stun(&r.stun);
            n.set_stun(ours, others);
            for c in &r.callers { n.punch(c.clone()) }
        }
        Ok(r)
    }

    /// Servers that can tell us our address: the update server itself, and the ones that it suggests.
    fn stun(&self, more: &[String]) -> (Vec<SocketAddr>, Vec<SocketAddr>) {
        let s = &self.i.cfg.server;
        let host = s.split("://").last().unwrap_or("").split('/').next().unwrap_or("");
        let with_port = format!("{host}:{}", if s.starts_with("https") { 443 } else { 80 });
        let ours: Vec<_> = host.to_socket_addrs().or_else(|_| with_port.to_socket_addrs()).map(|a| a.collect()).unwrap_or_default();
        *self.server.lock() = ours.clone();
        // A name may stand for many addresses; two of each are enough.
        let two = |a: Vec<SocketAddr>| a.into_iter().filter(|a| a.is_ipv4()).take(2);
        (two(ours).collect(), more.iter().take(4).filter_map(|s| Some(two(s.to_socket_addrs().ok()?.collect()))).flatten().collect())
    }

    /// Addresses we can be reached at: first the one seen from the internet, then the ones on the local network.
    fn addrs(&self) -> Vec<SocketAddr> {
        let Some(net) = self.net.get() else { return vec![] };
        let mut v: Vec<SocketAddr> = net.public().into_iter().collect();
        // Two addresses reserved for documentation: no packet is sent, this only asks which network would be used.
        let any = ["192.0.2.1:9".parse().unwrap(), "[2001:db8::1]:9".parse().unwrap()];
        for probe in any.into_iter().chain(self.server.lock().clone()) {
            if let Some(ip) = net.local_ip(probe) {
                let a = SocketAddr::new(ip, net.port());
                if !v.contains(&a) { v.push(a) }
            }
        }
        v.truncate(MAX_ADDRS);
        v
    }

    fn manifest(&self, seq: u64) -> Result<(SignedManifest, Manifest)> {
        let path = format!("/v1/{}/manifest/{seq}", self.i.cfg.app);
        let s: SignedManifest = json(self.http.send("GET", &path, &[], b"", 64 << 20, Duration::from_secs(30))?)?;
        let m = s.verify(&self.i.cfg.public_key, &self.i.cfg.app)?;
        ensure!(m.sequence == seq, "the server sent the wrong version");
        Ok((s, m))
    }

    fn download(&self, first: CheckinReply) -> Result<()> {
        let net = self.net.get().context("the network is closed")?;
        let (signed, m) = self.manifest(first.latest)?;
        {
            let mut s = self.status.lock();
            (s.new_version, s.notes, s.critical) = (m.version.clone(), m.notes.clone(), m.critical);
            (s.state, s.error) = ("downloading", String::new());
        }
        let digest = signed.digest();
        let job = Arc::new(download::prepare(&self.i, &m, digest, self.store.clone(), &self.stop)?);
        *self.job.lock() = Some(job.clone());
        net.begin(job.clone(), digest);
        let end = self.fetch(first, &m, &job, net);
        net.end();
        job.close();
        // The job is over, but the numbers should stay visible.
        let last = self.status();
        *self.job.lock() = None;
        {
            let mut s = self.status.lock();
            (s.downloaded, s.total, s.from_server, s.from_peers) = (last.downloaded, last.total, last.from_server, last.from_peers);
        }
        if end? != Fetch::Complete { return Ok(()) }

        let staged = apply::verify_staged(&self.i, &m, &job.staged).inspect_err(|_| {
            let _ = fs::remove_dir_all(self.i.stage_dir(m.sequence));
        })?;
        // Perhaps only the release notes changed; then there is nothing to install.
        let same = staged.is_empty() && self.i.installed()
            .is_some_and(|(_, o)| o.files.iter().all(|f| m.files.iter().any(|n| n.path == f.path)));
        if self.stopped() { return Ok(()) }
        if same {
            self.i.write_atomic(&self.i.marker(), &serde_json::to_vec(&signed)?)?;
            self.status.lock().version = m.version.clone();
        } else {
            self.i.save("ready.json", &Ready { signed, staged })?;
            self.ready.store(m.sequence, Relaxed);
            self.status.lock().state = "ready";
        }
        self.have.store(m.sequence, Relaxed);
        // Report right away that we are done, so that the next ones can download from us.
        let _ = self.checkin(Checkin {
            complete: m.sequence, received_seq: m.sequence, received: job.stats().from_peers, ..Default::default()
        });
        Ok(())
    }

    fn fetch(&self, first: CheckinReply, m: &Manifest, job: &Arc<Job>, net: &Net) -> Result<Fetch> {
        let ticket = Arc::new(Mutex::new(None));
        let mut workers = false;
        // Peers that we won't try for a while, or ever again, and how many times we couldn't reach someone.
        let mut rest: HashMap<String, Option<Instant>> = HashMap::new();
        let mut failed: HashMap<String, u32> = HashMap::new();
        let mut tried = HashSet::new();
        let mut opened = false;
        let mut plan = Some(first);
        let start = Instant::now();
        let (mut asked, mut every) = (None::<Instant>, 0);
        let mut samples = VecDeque::from([(start, 0u64)]);
        loop {
            if self.stopped() { return Ok(Fetch::Stopped) }
            if job.finished() { return Ok(Fetch::Complete) }
            for (id, why) in net.ended() {
                let secs = match why {
                    // Often the other side only heard about us too late, so the first pause is short.
                    End::Unreachable => {
                        let n = failed.entry(id.clone()).or_default();
                        *n += 1;
                        5 << ((*n).min(6) - 1)
                    }
                    End::Lost => 20, End::Busy => 15, End::Corrupt => u64::MAX,
                };
                rest.insert(id, Instant::now().checked_add(Duration::from_secs(secs)));
            }
            rest.retain(|_, t| t.is_none_or(|t| t > Instant::now()));
            if let Some(p) = plan.take() {
                if p.latest > m.sequence { return Ok(Fetch::Newer) }
                every = p.next_secs.clamp(1, 300);
                *ticket.lock() = p.ticket;
                if ticket.lock().is_some() && !std::mem::replace(&mut workers, true) {
                    let (http, app) = (Arc::new(Http::new(&self.i.cfg.server)?), self.i.cfg.app.clone());
                    for _ in 0..SERVER_WORKERS {
                        let (j, h, a, t) = (job.clone(), http.clone(), app.clone(), ticket.clone());
                        spawn("swarm-server", move || download::origin(&j, &h, &a, &t));
                    }
                }
                for p in p.peers {
                    if p.id != self.id && !rest.contains_key(&p.id) && net.links().len() < MAX_LINKS {
                        tried.insert(p.id.clone());
                        net.connect(&p.id, p.addrs);
                    }
                }
            }
            self.bell.wait(Duration::from_millis(200));

            let s = job.stats();
            if let Some(e) = s.fatal { bail!(e) }
            let (links, open) = (net.links(), net.open_links());
            opened |= open > 0;
            let fetched = s.from_server + s.from_peers.values().sum::<u64>();
            self.status.lock().state = if fetched == 0 && open == 0 && ticket.lock().is_none() { "waiting" } else { "downloading" };

            // If sources are running low or our address changed, don't wait for the next check-in.
            let due = match asked.map(|a| a.elapsed().as_secs()) {
                Some(s) => s >= every || (open < 3 && links.len() < MAX_OPEN && s >= (every / 3).max(3)),
                // Sources can only open a path to us once we know our address, and that takes a moment at most.
                None => net.public().is_some() || start.elapsed().as_secs() >= 1,
            };
            let moved = self.moved();
            if !self.check.swap(false, Relaxed) && !due && !moved { continue }
            if moved {
                // Those who haven't answered were told an address that isn't ours any more.
                net.drop_unanswered();
                rest.retain(|id, t| t.is_none() || !failed.contains_key(id));
                failed.clear();
            }
            let links = net.links();
            let now = Instant::now();
            asked = Some(now);
            samples.push_back((now, s.done));
            while samples.get(1).is_some_and(|x| x.0.elapsed() >= SLOW_WINDOW) { samples.pop_front(); }
            let (at, bytes) = samples[0];
            let slow = at.elapsed() >= SLOW_WINDOW && is_slow(s.done - bytes, at.elapsed().as_secs(), job.total - s.done);
            let shut_out = !tried.is_empty() && !opened && fetched == 0 && start.elapsed().as_secs() >= 20;
            // Even if the server can't be reached, we keep downloading from the peers we are connected to.
            plan = self.checkin(Checkin {
                complete: self.have.load(Relaxed), partial: m.sequence,
                partial_permille: (s.done as u128 * 1000 / job.total.max(1) as u128) as u32,
                want: if open < MAX_OPEN { MAX_LINKS.saturating_sub(links.len()) as u32 } else { 0 },
                unreachable: failed.keys().filter(|id| !links.contains(id)).cloned().collect(),
                known: links.into_iter().chain(rest.keys().cloned()).collect(),
                struggling: slow || shut_out, received_seq: m.sequence, received: s.from_peers, ..Default::default()
            }).ok();
        }
    }

    /// Waits for news from the server: a new version, or someone who wants to download from us.
    fn news(&self) {
        let snooze = |ms: u64| {
            let end = Instant::now() + Duration::from_millis(ms);
            while !self.stopped() && Instant::now() < end { std::thread::sleep(Duration::from_millis(200.min(ms))) }
        };
        let mut wait = 5_000;
        while !self.stopped() {
            let latest = self.latest.load(Relaxed);
            if latest == 0 { snooze(500); continue }
            match self.post::<WaitReply>("wait", &Wait { latest }, 75) {
                Ok(r) => {
                    wait = 5_000;
                    if let Some(n) = self.net.get() { for c in r.callers { n.punch(c) } }
                    snooze(r.delay_ms.min(300_000));
                    if r.latest != latest {
                        self.latest.store(r.latest, Relaxed);
                        self.check_now();
                    }
                }
                Err(_) => { snooze(wait); wait = (wait * 2).min(300_000) }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn slowness() {
        use super::is_slow;
        const MB: u64 = 1 << 20;
        assert!(is_slow(0, 60, MB)); // nothing is moving
        assert!(is_slow(6 * MB, 60, 10_000 * MB)); // 10 GB at 100 KB/s
        assert!(!is_slow(6 * MB, 60, 20 * MB)); // 100 KB/s, but almost done
        assert!(!is_slow(300 * MB, 60, 10_000 * MB)); // 5 MB/s
    }
}
