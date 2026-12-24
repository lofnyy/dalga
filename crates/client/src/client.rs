use crate::{apply, download::{self, PeerEnd}, net::{self, Uploads}, state::*, store::Store};
use anyhow::{bail, ensure, Context, Result};
use dalga_core::{api::*, auth, Manifest, SignedManifest};
use iroh::{Endpoint, SecretKey};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{atomic::{AtomicI64, Ordering}, Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{sync::watch, task::JoinSet};

const MAX_PEERS: usize = 12;
const SLOW_WINDOW: Duration = Duration::from_secs(60);

/// Eşlerden indirme, sunucudan yardım istemeyi gerektirecek kadar yavaş mı?
fn is_slow(bytes: u64, secs: u64, left: u64) -> bool {
    let rate = bytes / secs.max(1);
    // Çok yavaş ya da orta hızda ama bu gidişle beş dakikadan uzun sürecek.
    rate < 50 * 1024 || (rate < 512 * 1024 && left / rate > 300)
}

pub type Events = Arc<dyn Fn(Event) + Send + Sync>;

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Outcome {
    Ready,
    /// Verilen sabır süresinde hiç veri gelmedi.
    Deferred,
    /// İndirirken daha yeni bir sürüm çıktı.
    Superseded,
    Stopped,
}

pub struct Client {
    pub install: Install,
    key: SecretKey,
    peer_id: String,
    http: reqwest::Client,
    ep: Endpoint,
    store: Arc<Store>,
    pub uploads: Arc<Uploads>,
    /// Sunucu saati ile bizimki arasındaki fark; saati yanlış bilgisayarlar da çalışsın diye.
    skew: AtomicI64,
    events: Events,
    pub stop: watch::Sender<bool>,
}

impl Client {
    /// Kilit alınmış olmalı.
    pub async fn new(install: Install, events: Events) -> Result<Arc<Self>> {
        apply::recover(&install)?;
        let key = install.identity()?;
        let s = install.settings();
        let ep = net::bind(key.clone(), &install.cfg.app, &install.cfg.relay).await?;
        let store = Arc::new(Store::default());
        let uploads = Uploads::new(s.share, s.upload_kib.unwrap_or(install.cfg.upload_kib));
        tokio::spawn(net::serve(ep.clone(), store.clone(), uploads.clone()));
        let c = Arc::new(Self {
            peer_id: hex::encode(key.public().as_bytes()), key, ep, store, uploads, events, install,
            http: reqwest::Client::builder().connect_timeout(Duration::from_secs(15)).read_timeout(Duration::from_secs(60)).build()?,
            skew: AtomicI64::new(0), stop: watch::channel(false).0,
        });
        c.load_store();
        // Kullanıcı paylaşımı kapatınca yoklamayı beklemeden, hemen dursun.
        let (weak, mut stop) = (Arc::downgrade(&c), c.stop.subscribe());
        tokio::spawn(async move {
            while !*stop.borrow() {
                let Some(c) = weak.upgrade() else { return };
                c.apply_settings();
                drop(c);
                let _ = tokio::time::timeout(Duration::from_secs(2), stop.changed()).await;
            }
        });
        if s.share && !s.notice_seen {
            (c.events)(Event::SharingNotice { text: NOTICE.into() });
        }
        Ok(c)
    }

    pub fn id(&self) -> &str { &self.peer_id }

    /// Kurulu ve hazır bekleyen sürümlerin parçalarını paylaşıma açar.
    fn load_store(&self) {
        if let Some((s, m)) = self.install.installed() {
            for f in &m.files {
                self.store.add_file(self.install.file(&f.path), &f.chunks);
            }
            self.store.add_swarm(s.digest(), &m);
        }
        if let Some((r, m)) = self.install.ready() {
            let root = self.install.stage_dir(m.sequence).join("files");
            for f in &m.files {
                let p = if r.staged.contains(&f.path) { root.join(&f.path) } else { self.install.file(&f.path) };
                self.store.add_file(p, &f.chunks);
            }
            self.store.add_swarm(r.signed.digest(), &m);
        }
    }

    /// Dosyalarının tamamı elimizde olan en yeni sürüm.
    pub fn complete(&self) -> u64 {
        let a = self.install.installed().map_or(0, |(_, m)| m.sequence);
        a.max(self.install.ready().map_or(0, |(_, m)| m.sequence))
    }

    fn base(&self) -> String { format!("{}/v1/{}", self.install.cfg.server, self.install.cfg.app) }

    fn apply_settings(&self) -> Settings {
        let s = self.install.settings();
        self.uploads.enabled.store(s.share, Ordering::Relaxed);
        self.uploads.kib_per_sec.store(s.upload_kib.unwrap_or(self.install.cfg.upload_kib), Ordering::Relaxed);
        s
    }

    pub async fn checkin(&self, mut req: Checkin) -> Result<CheckinReply> {
        let s = self.apply_settings();
        req.sharing = s.share;
        req.addr = if s.share { Some(serde_json::to_string(&self.ep.addr())?) } else { None };
        let body = serde_json::to_vec(&req)?;
        let path = format!("/v1/{}/checkin", self.install.cfg.app);
        for attempt in 0..2 {
            let time = dalga_core::now().saturating_add_signed(self.skew.load(Ordering::Relaxed));
            let sig = self.key.sign(&auth::message("POST", &path, time, &body));
            let r = self.http.post(format!("{}{path}", self.install.cfg.server))
                .header(auth::H_PEER, &self.peer_id).header(auth::H_TIME, time)
                .header(auth::H_SIG, hex::encode(sig.to_bytes()))
                .timeout(Duration::from_secs(30)).body(body.clone()).send().await.context("güncelleme sunucusuna ulaşılamadı")?;
            if r.status().is_success() {
                return Ok(r.json().await?);
            }
            let code = r.status();
            let e: ApiError = r.json().await.with_context(|| format!("sunucu {code} döndürdü"))?;
            if e.error == "clock" && attempt == 0 {
                self.skew.store(e.server_time as i64 - dalga_core::now() as i64, Ordering::Relaxed);
                continue;
            }
            bail!("sunucu isteği reddetti: {}", e.error);
        }
        bail!("sunucu saatiyle eşitlenemedi")
    }

    async fn manifest(&self, seq: u64) -> Result<(SignedManifest, Manifest)> {
        let r = self.http.get(format!("{}/manifest/{seq}", self.base())).send().await?.error_for_status()?;
        let s: SignedManifest = r.json().await?;
        let m = s.verify(&self.install.cfg.public_key, &self.install.cfg.app)?;
        ensure!(m.sequence == seq, "sunucu yanlış sürümü gönderdi");
        Ok((s, m))
    }

    /// Sürümü indirip hazırlar. `patience` boyunca hiç veri gelmezse vazgeçer (kritik sürüm hariç).
    pub async fn download(self: &Arc<Self>, first: CheckinReply, patience: Option<Duration>) -> Result<Outcome> {
        let (signed, m) = self.manifest(first.latest).await?;
        let digest = signed.digest();
        let job = {
            let (i, m, s) = (self.install.clone(), m.clone(), self.store.clone());
            Arc::new(tokio::task::spawn_blocking(move || download::prepare(&i, &m, digest, s)).await??)
        };
        if !job.staged.is_empty() {
            (self.events)(Event::UpdateFound { version: m.version.clone(), critical: m.critical, notes: m.notes.clone() });
        }

        let ticket = Arc::new(Mutex::new(first.ticket.clone()));
        let mut servers = JoinSet::new();
        for _ in 0..4 {
            servers.spawn(download::origin(job.clone(), self.http.clone(), self.base(), ticket.clone()));
        }
        let mut peers: JoinSet<(String, PeerEnd)> = JoinSet::new();
        let (mut active, mut banned) = (HashSet::new(), HashSet::new());
        let mut cooldown: HashMap<String, Instant> = HashMap::new();
        let mut plan = first;
        let start = Instant::now();
        let mut next = start + Duration::from_secs(plan.next_secs.clamp(1, 300));
        let mut samples = VecDeque::from([(start, job.stats().done)]);
        let mut last = (u64::MAX, 0);
        let mut stop = self.stop.subscribe();

        while !job.finished() {
            for p in std::mem::take(&mut plan.peers) {
                let cool = cooldown.get(&p.id).is_some_and(|t| *t > Instant::now());
                if active.len() < MAX_PEERS && !cool && p.id != self.peer_id && !banned.contains(&p.id) && active.insert(p.id.clone()) {
                    let work = download::peer(job.clone(), self.ep.clone(), self.install.cfg.app.clone(), p.id.clone(), p.addr, digest);
                    peers.spawn(async move { (p.id, work.await) });
                }
            }
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_millis(250)) => {}
                _ = stop.wait_for(|s| *s) => return Ok(Outcome::Stopped),
                Some(Ok((id, end))) = peers.join_next() => {
                    active.remove(&id);
                    match end {
                        PeerEnd::Corrupt => { banned.insert(id); }
                        PeerEnd::Lost => { cooldown.insert(id, Instant::now() + Duration::from_secs(30)); }
                    }
                }
            }
            let s = job.stats();
            if let Some(e) = s.fatal { bail!(e) }
            if (s.done, s.connected) != last {
                last = (s.done, s.connected);
                (self.events)(Event::Progress {
                    done: s.done, total: job.total, from_server: s.from_server,
                    from_peers: s.from_peers.values().sum(), via_relay: s.via_relay, peers: s.connected,
                });
            }
            let fetched = s.from_server + s.from_peers.values().sum::<u64>();
            if patience.is_some_and(|p| start.elapsed() > p) && fetched == 0 && !m.critical {
                return Ok(Outcome::Deferred);
            }
            if Instant::now() >= next {
                samples.push_back((Instant::now(), s.done));
                while samples.get(1).is_some_and(|x| x.0.elapsed() >= SLOW_WINDOW) { samples.pop_front(); }
                let (at, bytes) = samples[0];
                let slow = at.elapsed() >= SLOW_WINDOW && is_slow(s.done - bytes, at.elapsed().as_secs(), job.total - s.done);
                let permille = (s.done as u128 * 1000 / job.total.max(1) as u128) as u32;
                let req = Checkin {
                    complete: self.complete(), partial: m.sequence, partial_permille: permille,
                    struggling: slow, received_seq: m.sequence, received: s.from_peers, ..Default::default()
                };
                // Sunucuya ulaşılamasa bile eldeki eşlerden indirmeye devam edilir.
                if let Ok(r) = self.checkin(req).await {
                    if r.latest > m.sequence { return Ok(Outcome::Superseded) }
                    *ticket.lock().unwrap() = r.ticket.clone();
                    if r.ticket.is_none() && r.peers.is_empty() && active.is_empty() {
                        (self.events)(Event::Waiting);
                    }
                    plan = r;
                }
                next = Instant::now() + Duration::from_secs(plan.next_secs.clamp(1, 300));
            }
        }
        servers.shutdown().await;
        peers.shutdown().await;

        // Dosyalar zaten bu sürümse (ör. oyunun ilk açılışı) kuracak bir şey yok; doğrudan
        // kurulu say. Yoksa bu sürümün dosya listesi, sonraki güncellemede kaybolurdu.
        let current = job.staged.is_empty() && self.install.installed()
            .is_none_or(|(_, o)| o.files.iter().all(|f| m.files.iter().any(|n| n.path == f.path)));
        let ready = Ready { signed, staged: job.staged.clone() };
        let i = self.install.clone();
        let root = i.stage_dir(m.sequence).join("files");
        tokio::task::spawn_blocking(move || -> Result<()> {
            for p in &ready.staged {
                std::fs::File::options().write(true).open(root.join(p))?.sync_all()?;
            }
            if current {
                return write_json(&i.state.join("installed.json"), &ready.signed);
            }
            write_json(&i.state.join("ready.json"), &ready)
        }).await??;
        // Bitirdiğimizi hemen bildir ki sıradakiler bizden indirebilsin.
        let received = job.stats().from_peers;
        let _ = self.checkin(Checkin { complete: m.sequence, received_seq: m.sequence, received, ..Default::default() }).await;
        (self.events)(if current { Event::UpToDate { version: m.version } } else { Event::Ready { version: m.version } });
        Ok(Outcome::Ready)
    }

    /// Uygulama açıkken arka planda çalışır: yoklar, indirir, paylaşır.
    pub async fn agent(self: &Arc<Self>) -> Result<()> {
        let mut stop = self.stop.subscribe();
        if let Some((_, m)) = self.install.ready() {
            (self.events)(Event::Ready { version: m.version });
        }
        let (mut announced, mut backoff) = (false, 15);
        while !*stop.borrow() {
            let step = async {
                let have = self.complete();
                let r = self.checkin(Checkin { complete: have, ..Default::default() }).await?;
                let next = r.next_secs.clamp(1, 3600);
                if r.latest > have {
                    return Ok(match self.download(r, None).await? {
                        // Sonucu download zaten bildirdi.
                        Outcome::Ready => { announced = true; next }
                        _ => 0,
                    });
                }
                if !std::mem::replace(&mut announced, true) && self.install.ready().is_none() {
                    (self.events)(Event::UpToDate { version: r.version });
                }
                anyhow::Ok(next)
            };
            let wait = match step.await {
                Ok(n) => { backoff = 15; n }
                Err(e) => {
                    (self.events)(Event::Error { message: format!("{e:#}") });
                    backoff = (backoff * 2).min(900);
                    backoff
                }
            };
            let _ = tokio::time::timeout(Duration::from_secs(wait), stop.wait_for(|s| *s)).await;
        }
        Ok(())
    }

    /// Ayrıldığını bildirip bağlantıları kapatır.
    pub async fn close(&self) {
        self.stop.send_replace(true);
        let bye = self.checkin(Checkin { complete: self.complete(), leaving: true, ..Default::default() });
        let _ = tokio::time::timeout(Duration::from_secs(3), bye).await;
        let _ = tokio::time::timeout(Duration::from_secs(3), self.ep.close()).await;
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn yavaslik() {
        use super::is_slow;
        const MB: u64 = 1 << 20;
        assert!(is_slow(0, 60, MB)); // hiç akmıyor
        assert!(is_slow(6 * MB, 60, 10_000 * MB)); // 100 KB/sn ile 10 GB
        assert!(!is_slow(6 * MB, 60, 20 * MB)); // 100 KB/sn ama az kaldı
        assert!(!is_slow(300 * MB, 60, 10_000 * MB)); // 5 MB/sn
    }
}
