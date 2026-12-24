use crate::{db::{Db, Policy, Release}, publish};
use anyhow::{Context, Result};
use axum::{
    body::Bytes, extract::{DefaultBodyLimit, OriginalUri, Path as UrlPath, State},
    http::{header, HeaderMap, StatusCode}, response::{IntoResponse, Response},
    routing::{get, post}, Json, Router,
};
use dalga_core::{api::*, auth, Manifest, SignedManifest};
use std::{collections::HashMap, path::PathBuf, sync::{Arc, Mutex}, time::{Duration, Instant}};

const TICKET_LIFE: Duration = Duration::from_secs(600);
const RESCAN: Duration = Duration::from_secs(3);

struct Latest { rel: Arc<Release>, version: String }
struct Ticket { app: String, seq: u64, expires: Instant }

pub struct App {
    releases: PathBuf,
    policy: Policy,
    db: Mutex<Db>,
    latest: Mutex<HashMap<String, (Instant, Option<Arc<Latest>>)>>,
    /// Anahtar: (uygulama, eş). Her eşin tek bir bileti olur.
    tickets: Mutex<HashMap<String, Ticket>>,
    by_peer: Mutex<HashMap<(String, String), String>>,
}

impl App {
    pub fn new(releases: PathBuf, db: Db, policy: Policy) -> Arc<Self> {
        Arc::new(Self {
            releases, policy, db: Mutex::new(db), latest: Default::default(),
            tickets: Default::default(), by_peer: Default::default(),
        })
    }

    pub fn with_db<T>(&self, f: impl FnOnce(&mut Db) -> T) -> T {
        f(&mut self.db.lock().unwrap())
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
            _ => {
                let s: SignedManifest = serde_json::from_slice(&std::fs::read(publish::manifest_path(&dir, seq))?)?;
                let m: Manifest = serde_json::from_str(&s.manifest)?;
                anyhow::ensure!(m.sequence == seq && m.app == app, "manifest dosya adıyla uyuşmuyor");
                let rel = Release { sequence: seq, critical: m.critical, total_size: m.total_size() };
                Some(Arc::new(Latest { rel: Arc::new(rel), version: m.version }))
            }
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

    fn sweep(&self) {
        let mut by_peer = self.by_peer.lock().unwrap();
        let mut tickets = self.tickets.lock().unwrap();
        tickets.retain(|_, t| t.expires > Instant::now());
        by_peer.retain(|_, id| tickets.contains_key(id));
    }
}

pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/v1/{app}/checkin", post(checkin))
        .route("/v1/{app}/manifest/{seq}", get(manifest))
        .route("/v1/{app}/chunk/{hash}", get(chunk))
        .layer(DefaultBodyLimit::max(256 * 1024))
        .with_state(app)
}

pub async fn serve(app: Arc<App>, listener: tokio::net::TcpListener) -> Result<()> {
    let bg = app.clone();
    tokio::spawn(async move {
        loop {
            bg.sweep();
            let a = bg.clone();
            let _ = tokio::task::spawn_blocking(move || a.with_db(|d| d.prune(dalga_core::now()))).await;
            tokio::time::sleep(Duration::from_secs(600)).await;
        }
    });
    axum::serve(listener, router(app)).await.context("HTTP sunucusu durdu")
}

fn fail(code: StatusCode, msg: &str) -> Response {
    (code, Json(ApiError { error: msg.into(), server_time: dalga_core::now() })).into_response()
}

fn internal(e: anyhow::Error) -> Response {
    eprintln!("hata: {e:#}");
    fail(StatusCode::INTERNAL_SERVER_ERROR, "sunucu hatası")
}

async fn checkin(
    State(s): State<Arc<App>>, UrlPath(app): UrlPath<String>, OriginalUri(uri): OriginalUri, h: HeaderMap, body: Bytes,
) -> Response {
    let get = |k: &str| h.get(k).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    let (peer, time) = (get(auth::H_PEER), get(auth::H_TIME).parse::<u64>().unwrap_or(0));
    if dalga_core::now().abs_diff(time) > auth::MAX_SKEW {
        return fail(StatusCode::UNAUTHORIZED, "clock");
    }
    if !auth::verify(&peer, &get(auth::H_SIG), &auth::message("POST", uri.path(), time, &body)) {
        return fail(StatusCode::UNAUTHORIZED, "signature");
    }
    let Ok(req) = serde_json::from_slice::<Checkin>(&body) else {
        return fail(StatusCode::BAD_REQUEST, "geçersiz istek");
    };
    if req.addr.as_ref().is_some_and(|a| a.len() > 4096) {
        return fail(StatusCode::BAD_REQUEST, "adres çok uzun");
    }
    let work = move || -> Result<Option<CheckinReply>> {
        let Some(l) = s.latest(&app)? else { return Ok(None) };
        let mut db = s.db.lock().unwrap();
        let plan = db.checkin(&s.policy, dalga_core::now(), &app, &l.rel, &peer, &req)?;
        let peers = db.addresses(&app, &plan.peers);
        let busy = db.busy_secs(&s.policy, &app);
        drop(db);
        Ok(Some(CheckinReply {
            latest: l.rel.sequence, version: l.version.clone(), critical: l.rel.critical,
            ticket: plan.origin.then(|| s.ticket(&app, &peer, l.rel.sequence)), peers,
            next_secs: if plan.needs { busy } else { s.policy.heartbeat_secs },
        }))
    };
    match tokio::task::spawn_blocking(work).await {
        Ok(Ok(Some(r))) => Json(r).into_response(),
        Ok(Ok(None)) => fail(StatusCode::NOT_FOUND, "uygulama ya da sürüm yok"),
        Ok(Err(e)) => internal(e),
        Err(e) => internal(e.into()),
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

async fn chunk(State(s): State<Arc<App>>, UrlPath((app, hash)): UrlPath<(String, String)>, h: HeaderMap) -> Response {
    let id = h.get(auth::H_TICKET).and_then(|v| v.to_str().ok()).unwrap_or("");
    let seq = s.tickets.lock().unwrap().get(id).filter(|t| t.app == app && t.expires > Instant::now()).map(|t| t.seq);
    let Some(seq) = seq else { return fail(StatusCode::FORBIDDEN, "bilet geçersiz") };
    if !dalga_core::valid_hash(&hash) {
        return fail(StatusCode::NOT_FOUND, "yok");
    }
    match tokio::fs::read(publish::chunk_path(&s.releases.join(&app), &hash)).await {
        Ok(b) => {
            let n = b.len() as u64;
            let _ = tokio::task::spawn_blocking(move || s.with_db(|d| d.add_origin(&app, seq, n))).await;
            b.into_response()
        }
        Err(_) => fail(StatusCode::NOT_FOUND, "yok"),
    }
}
