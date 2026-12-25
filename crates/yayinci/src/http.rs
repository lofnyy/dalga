//! Sunucunun uçları. Kararı `db` verir; burası isteği doğrular, dosyayı verir ve
//! birbirine bağlanacak iki eşe aynı anda haber ulaştırır.
use crate::{db::{Db, Policy, Release}, publish};
use anyhow::{Context, Result};
use axum::{
    body::Bytes, extract::{DefaultBodyLimit, Path as UrlPath, State}, http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response}, routing::{get, post}, Json, Router,
};
use dalga_core::{api::*, stun, Manifest, Sha, SignedManifest};
use std::{
    collections::HashMap, net::SocketAddr, path::PathBuf,
    sync::{atomic::{AtomicUsize, Ordering}, Arc, Mutex}, time::{Duration, Instant},
};
use tokio::sync::Notify;

const TICKET_LIFE: Duration = Duration::from_secs(600);
const RESCAN: Duration = Duration::from_secs(2);
/// Bağlanmak isteyen kişi bu süreden sonra denemeyi bırakmış olur.
const CALLER_LIFE: Duration = Duration::from_secs(10);
const MAX_CALLERS: usize = 64;
/// Vekil sunucular daha uzun süre sessiz kalan bağlantıyı kesebiliyor.
const MAX_WAIT: Duration = Duration::from_secs(50);
/// Aynı anda haber bekleyebilecek kişi; fazlası yalnızca düzenli yoklamayla çalışır.
const MAX_WAITERS: usize = 20_000;

struct Latest { rel: Arc<Release>, version: String }
struct Ticket { app: String, seq: u64, expires: Instant }
struct Mail { callers: Vec<(Instant, Vec<SocketAddr>)>, touched: Instant, bell: Arc<Notify> }
/// Taranan son sürüm ve ana klasördeki programların özeti → sürüm (birden çoksa None).
type Programs = (u64, HashMap<Sha, Option<u64>>);

pub struct App {
    releases: PathBuf,
    policy: Policy,
    stun: Vec<String>,
    db: Mutex<Db>,
    latest: Mutex<HashMap<String, (Instant, Option<Arc<Latest>>)>>,
    /// Her eşin tek bir bileti olur.
    tickets: Mutex<HashMap<String, Ticket>>,
    by_peer: Mutex<HashMap<(String, String), String>>,
    mail: Mutex<HashMap<(String, String), Mail>>,
    waiters: AtomicUsize,
    programs: Mutex<HashMap<String, Programs>>,
}

impl App {
    pub fn new(releases: PathBuf, db: Db, policy: Policy, stun: Vec<String>) -> Arc<Self> {
        Arc::new(Self {
            releases, policy, stun, db: Mutex::new(db), latest: Default::default(), tickets: Default::default(),
            by_peer: Default::default(), mail: Default::default(), waiters: Default::default(), programs: Default::default(),
        })
    }

    pub fn with_db<T>(&self, f: impl FnOnce(&mut Db) -> T) -> T {
        f(&mut self.db.lock().unwrap())
    }

    fn signed(&self, app: &str, seq: u64) -> Result<(SignedManifest, Manifest)> {
        let s: SignedManifest = serde_json::from_slice(&std::fs::read(publish::manifest_path(&self.releases.join(app), seq))?)?;
        let m: Manifest = serde_json::from_str(&s.manifest)?;
        anyhow::ensure!(m.sequence == seq && m.app == app, "sürüm listesi dosya adıyla uyuşmuyor");
        Ok((s, m))
    }

    fn latest(&self, app: &str) -> Result<Option<Arc<Latest>>> {
        let dir = self.releases.join(app);
        if !dalga_core::valid_app_name(app) || !dir.is_dir() {
            return Ok(None);
        }
        let mut cache = self.latest.lock().unwrap();
        let old = match cache.get(app) {
            Some((at, l)) if at.elapsed() < RESCAN => return Ok(l.clone()),
            Some((_, l)) => l.clone(),
            None => None,
        };
        let seq = publish::latest_sequence(&dir)?;
        let new = match old {
            Some(l) if l.rel.sequence == seq => Some(l),
            _ if seq == 0 => None,
            old => match self.signed(app, seq) {
                Ok((_, m)) => {
                    let rel = Release { sequence: seq, critical: m.critical, total_size: m.total_size() };
                    Some(Arc::new(Latest { rel: Arc::new(rel), version: m.version }))
                }
                // Liste henüz sunucuya kopyalanıyor olabilir; bitene kadar eski sürüm geçerlidir.
                Err(_) if old.is_some() => old,
                Err(e) => return Err(e),
            },
        };
        cache.insert(app.into(), (Instant::now(), new.clone()));
        Ok(new)
    }

    fn ticket(&self, app: &str, peer: &str, seq: u64) -> String {
        let mut by_peer = self.by_peer.lock().unwrap();
        let mut tickets = self.tickets.lock().unwrap();
        let expires = Instant::now() + TICKET_LIFE;
        let key = (app.to_string(), peer.to_string());
        if let Some(id) = by_peer.get(&key) {
            if let Some(t) = tickets.get_mut(id).filter(|t| t.seq == seq) {
                t.expires = expires;
                return id.clone();
            }
        }
        let id = hex::encode(dalga_core::random_bytes::<16>());
        tickets.insert(id.clone(), Ticket { app: app.into(), seq, expires });
        if let Some(old) = by_peer.insert(key, id.clone()) {
            tickets.remove(&old);
        }
        id
    }

    fn mailbox<T>(&self, app: &str, peer: &str, f: impl FnOnce(&mut Mail) -> T) -> T {
        let mut all = self.mail.lock().unwrap();
        let m = all.entry((app.into(), peer.into()))
            .or_insert_with(|| Mail { callers: vec![], touched: Instant::now(), bell: Default::default() });
        m.touched = Instant::now();
        f(m)
    }

    /// `peer`'e, `addrs` adresindeki birinin ona bağlanmak istediğini söyler.
    fn call(&self, app: &str, peer: &str, addrs: Vec<SocketAddr>) {
        self.mailbox(app, peer, |m| {
            m.callers.retain(|c| c.0.elapsed() < CALLER_LIFE);
            if m.callers.len() < MAX_CALLERS { m.callers.push((Instant::now(), addrs)) }
            m.bell.notify_one();
        });
    }

    fn callers(&self, app: &str, peer: &str) -> Vec<Vec<SocketAddr>> {
        self.mailbox(app, peer, |m| std::mem::take(&mut m.callers)).into_iter()
            .filter(|c| c.0.elapsed() < CALLER_LIFE).map(|c| c.1).collect()
    }

    /// Yeni sürüm çıktıysa bekleyen herkesi uyandırır.
    fn watch(&self, seen: &mut HashMap<String, u64>) {
        let apps: Vec<String> = self.latest.lock().unwrap().keys().cloned().collect();
        for app in apps {
            let Ok(Some(l)) = self.latest(&app) else { continue };
            if seen.insert(app.clone(), l.rel.sequence).is_some_and(|s| s != l.rel.sequence) {
                for ((a, _), m) in self.mail.lock().unwrap().iter() {
                    if *a == app { m.bell.notify_one() }
                }
            }
        }
    }

    fn sweep(&self) {
        let mut by_peer = self.by_peer.lock().unwrap();
        let mut tickets = self.tickets.lock().unwrap();
        tickets.retain(|_, t| t.expires > Instant::now());
        by_peer.retain(|_, id| tickets.contains_key(id));
        self.mail.lock().unwrap().retain(|_, m| m.touched.elapsed() < Duration::from_secs(300));
    }

    /// Sürüm dosyası olmadan dağıtılmış tek bir program: özetinden hangi sürüm olduğunu bulur.
    /// Aynı program birden çok sürümde varsa (ör. Unity) yanılmamak için yanıt vermez.
    fn find(&self, app: &str, sha: &Sha) -> Result<Option<SignedManifest>> {
        let Some(l) = self.latest(app)? else { return Ok(None) };
        let mut all = self.programs.lock().unwrap();
        let (upto, map) = all.entry(app.into()).or_default();
        while *upto < l.rel.sequence {
            let seq = *upto + 1;
            // Eski sürümlerin listesi silinmiş olabilir.
            if let Ok((_, m)) = self.signed(app, seq) {
                for f in m.files.iter().filter(|f| !f.path.contains('/') && (f.exec || f.path.to_lowercase().ends_with(".exe"))) {
                    map.entry(f.sha256).and_modify(|s| *s = None).or_insert(Some(seq));
                }
            }
            *upto = seq;
        }
        match map.get(sha) {
            Some(Some(seq)) => Ok(Some(self.signed(app, *seq)?.0)),
            _ => Ok(None),
        }
    }
}

/// Yerel ağ adresleri yalnızca internete aynı adresten çıkanlara, yani aynı evdekilere verilir.
fn visible(theirs: &[SocketAddr], mine: &[SocketAddr]) -> Vec<SocketAddr> {
    let public = |v: &[SocketAddr]| v.iter().map(|a| a.ip()).filter(|i| is_public(*i)).collect::<Vec<_>>();
    let (t, m) = (public(theirs), public(mine));
    let same = t.is_empty() || m.is_empty() || t.iter().any(|ip| m.contains(ip));
    theirs.iter().filter(|a| same || is_public(a.ip())).copied().collect()
}

pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/v1/{app}/checkin", post(checkin))
        .route("/v1/{app}/wait", post(wait))
        .route("/v1/{app}/manifest/{seq}", get(manifest))
        .route("/v1/{app}/chunk/{hash}", get(chunk))
        .route("/v1/{app}/find/{hash}", get(find))
        .layer(DefaultBodyLimit::max(256 * 1024))
        .with_state(app)
}

pub async fn serve(app: Arc<App>, listener: tokio::net::TcpListener) -> Result<()> {
    // Aynı numaralı UDP kapısı, kullanıcılara internetten görünen adreslerini söyler.
    if let Ok(udp) = tokio::net::UdpSocket::bind(listener.local_addr()?).await {
        tokio::spawn(async move {
            let mut buf = [0u8; 1500];
            loop {
                match udp.recv_from(&mut buf).await {
                    Ok((n, from)) => if let Some(a) = stun::answer(&buf[..n], from) { let _ = udp.send_to(&a, from).await; },
                    Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
                }
            }
        });
    }
    let bg = app.clone();
    tokio::spawn(async move {
        loop {
            bg.sweep();
            let a = bg.clone();
            let _ = tokio::task::spawn_blocking(move || a.with_db(|d| d.prune(dalga_core::now()))).await;
            tokio::time::sleep(Duration::from_secs(300)).await;
        }
    });
    let bg = app.clone();
    tokio::spawn(async move {
        let mut seen = HashMap::new();
        loop {
            tokio::time::sleep(RESCAN / 2).await;
            let a = bg.clone();
            seen = tokio::task::spawn_blocking(move || { a.watch(&mut seen); seen }).await.unwrap_or_default();
        }
    });
    axum::serve(listener, router(app)).await.context("HTTP sunucusu durdu")
}

fn fail(code: StatusCode, msg: &str) -> Response {
    (code, Json(ApiError { error: msg.into() })).into_response()
}

fn internal(e: anyhow::Error) -> Response {
    eprintln!("hata: {e:#}");
    fail(StatusCode::INTERNAL_SERVER_ERROR, "sunucu hatası")
}

fn who(h: &HeaderMap) -> Option<String> {
    peer_id(h.get(H_SECRET)?.to_str().ok()?)
}

async fn checkin(State(s): State<Arc<App>>, UrlPath(app): UrlPath<String>, h: HeaderMap, body: Bytes) -> Response {
    let Some(peer) = who(&h) else { return fail(StatusCode::UNAUTHORIZED, "kimlik eksik") };
    let Ok(mut req) = serde_json::from_slice::<Checkin>(&body) else {
        return fail(StatusCode::BAD_REQUEST, "geçersiz istek");
    };
    req.addrs.retain(|a| a.port() != 0 && !a.ip().is_unspecified() && !a.ip().is_multicast());
    req.addrs.truncate(MAX_ADDRS);
    req.known.truncate(200);
    let work = move || -> Result<Option<CheckinReply>> {
        let Some(l) = s.latest(&app)? else { return Ok(None) };
        let mut db = s.db.lock().unwrap();
        let plan = db.checkin(&s.policy, dalga_core::now(), &app, &l.rel, &peer, &req)?;
        let found = db.addresses(&app, &plan.peers);
        let busy = db.busy_secs(&s.policy, &app);
        drop(db);
        let peers = found.into_iter().filter_map(|p| {
            let addrs = visible(&p.addrs, &req.addrs);
            if addrs.is_empty() || req.addrs.is_empty() { return None }
            s.call(&app, &p.id, visible(&req.addrs, &p.addrs));
            Some(PeerInfo { id: p.id, addrs })
        }).collect();
        Ok(Some(CheckinReply {
            latest: l.rel.sequence, version: l.version.clone(), critical: l.rel.critical, peers,
            ticket: plan.origin.then(|| s.ticket(&app, &peer, l.rel.sequence)), callers: s.callers(&app, &peer),
            next_secs: if plan.needs { busy } else { s.policy.heartbeat_secs }, stun: s.stun.clone(),
        }))
    };
    match tokio::task::spawn_blocking(work).await {
        Ok(Ok(Some(r))) => Json(r).into_response(),
        Ok(Ok(None)) => fail(StatusCode::NOT_FOUND, "sunucuda bu uygulama yok"),
        Ok(Err(e)) => internal(e),
        Err(e) => internal(e.into()),
    }
}

/// Bekleyen sayısını, bağlantı yarıda kopsa bile geri alır.
struct Waiter(Arc<App>);
impl Drop for Waiter {
    fn drop(&mut self) { self.0.waiters.fetch_sub(1, Ordering::Relaxed); }
}

async fn wait(State(s): State<Arc<App>>, UrlPath(app): UrlPath<String>, h: HeaderMap, Json(req): Json<Wait>) -> Response {
    let Some(peer) = who(&h) else { return fail(StatusCode::UNAUTHORIZED, "kimlik eksik") };
    let n = s.waiters.fetch_add(1, Ordering::Relaxed);
    let _guard = Waiter(s.clone());
    if n >= MAX_WAITERS {
        return Json(WaitReply { latest: req.latest, delay_ms: 60_000, ..Default::default() }).into_response();
    }
    let end = tokio::time::Instant::now() + MAX_WAIT.min(Duration::from_secs(s.policy.heartbeat_secs));
    loop {
        let latest = match s.latest(&app) {
            Ok(Some(l)) => l.rel.sequence,
            Ok(None) => return fail(StatusCode::NOT_FOUND, "sunucuda bu uygulama yok"),
            Err(e) => return internal(e),
        };
        let callers = s.callers(&app, &peer);
        let news = latest != req.latest;
        if news || !callers.is_empty() || tokio::time::Instant::now() >= end {
            // Kalabalıkta saniyede ~500 kişi gelsin; hepsi aynı anda sormasın.
            let delay_ms = if news { dalga_core::random_below(1 + n * 2) as u64 } else { 0 };
            return Json(WaitReply { latest, callers, delay_ms }).into_response();
        }
        let bell = s.mailbox(&app, &peer, |m| m.bell.clone());
        let _ = tokio::time::timeout_at(end, bell.notified()).await;
    }
}

async fn manifest(State(s): State<Arc<App>>, UrlPath((app, seq)): UrlPath<(String, u64)>) -> Response {
    if !dalga_core::valid_app_name(&app) {
        return fail(StatusCode::NOT_FOUND, "yok");
    }
    match tokio::fs::read(publish::manifest_path(&s.releases.join(app), seq)).await {
        Ok(b) => ([(header::CONTENT_TYPE, "application/json")], b).into_response(),
        Err(_) => fail(StatusCode::NOT_FOUND, "yok"),
    }
}

async fn find(State(s): State<Arc<App>>, UrlPath((app, hash)): UrlPath<(String, String)>) -> Response {
    let Some(hash) = Sha::parse(&hash) else { return fail(StatusCode::NOT_FOUND, "yok") };
    match tokio::task::spawn_blocking(move || s.find(&app, &hash)).await {
        Ok(Ok(Some(m))) => Json(m).into_response(),
        Ok(Ok(None)) => fail(StatusCode::NOT_FOUND, "yok"),
        Ok(Err(e)) => internal(e),
        Err(e) => internal(e.into()),
    }
}

async fn chunk(State(s): State<Arc<App>>, UrlPath((app, hash)): UrlPath<(String, String)>, h: HeaderMap) -> Response {
    let id = h.get(H_TICKET).and_then(|v| v.to_str().ok()).unwrap_or("");
    let seq = s.tickets.lock().unwrap().get(id).filter(|t| t.app == app && t.expires > Instant::now()).map(|t| t.seq);
    let Some(seq) = seq else { return fail(StatusCode::FORBIDDEN, "bilet geçersiz") };
    let Some(hash) = Sha::parse(&hash) else { return fail(StatusCode::NOT_FOUND, "yok") };
    match tokio::fs::read(publish::chunk_path(&s.releases.join(&app), &hash)).await {
        Ok(b) => {
            let n = b.len() as u64;
            let _ = tokio::task::spawn_blocking(move || s.with_db(|d| d.add_origin(&app, seq, n))).await;
            b.into_response()
        }
        Err(_) => fail(StatusCode::NOT_FOUND, "yok"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yarim_kopyalanan_surum_beklenir() {
        let d = tempfile::tempdir().unwrap();
        let (build, rel) = (d.path().join("b"), d.path().join("rel"));
        std::fs::create_dir(&build).unwrap();
        std::fs::write(build.join("program"), "1").unwrap();
        let key = ed25519_dalek::SigningKey::from_bytes(&[5; 32]);
        let o = publish::Options { app: "a", version: "1", notes: "", critical: false, keep: &[] };
        let app = App::new(rel.clone(), Db::memory().unwrap(), Policy::default(), vec![]);
        let latest = || {
            for l in app.latest.lock().unwrap().values_mut() { l.0 -= RESCAN }
            app.latest("a").unwrap().map(|l| l.rel.sequence)
        };
        publish::publish(&build, &rel, &key, &o).unwrap();
        assert_eq!(latest(), Some(1));
        publish::publish(&build, &rel, &key, &o).unwrap();
        let p = publish::manifest_path(&rel.join("a"), 2);
        let full = std::fs::read(&p).unwrap();
        std::fs::write(&p, &full[..full.len() / 2]).unwrap();
        assert_eq!(latest(), Some(1));
        std::fs::write(&p, &full).unwrap();
        assert_eq!(latest(), Some(2));
    }

    #[test]
    fn yerel_adres_yabanciya_verilmez() {
        let a = |v: &[&str]| v.iter().map(|s| s.parse().unwrap()).collect::<Vec<SocketAddr>>();
        let ev1 = a(&["85.1.1.1:4000", "192.168.1.5:5000"]);
        let ev1b = a(&["85.1.1.1:4100", "192.168.1.6:5000"]);
        let ev2 = a(&["85.2.2.2:4000", "192.168.1.9:5000"]);
        assert_eq!(visible(&ev1, &ev1b), ev1);
        assert_eq!(visible(&ev1, &ev2), a(&["85.1.1.1:4000"]));
        // İnternet adresi öğrenilememişse yerel adres tek umuttur.
        assert_eq!(visible(&a(&["127.0.0.1:9"]), &ev2), a(&["127.0.0.1:9"]));
    }
}
