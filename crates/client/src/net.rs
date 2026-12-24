//! Eşler arası protokol (QUIC üstünde). Her akış tek istektir: [tür: 1 bayt][özet: 32 bayt]
//!   1 = manifest özeti → elimdeki parçaların bit haritası
//!   2 = parça özeti    → parça
//! Yanıt: [0 = tamam, 1 = yok, 2 = meşgul] + veri
use crate::store::Store;
use anyhow::{bail, Context, Result};
use iroh::{endpoint::{presets, Connection}, Endpoint, EndpointAddr, RelayMode, SecretKey};
use std::{sync::{atomic::{AtomicBool, AtomicU64, Ordering}, Arc, Mutex}, time::{Duration, Instant}};
use tokio::sync::Semaphore;

const MAX_UPLOADS: usize = 8;
const MAX_CONNS: usize = 40;
const TRANSFER_LIMIT: Duration = Duration::from_secs(300);
/// Bu kadar süre tek bayt gelmezse eş kopmuş sayılır.
const IDLE_LIMIT: Duration = Duration::from_secs(30);

pub fn alpn(app: &str) -> Vec<u8> {
    format!("dalga/1/{app}").into_bytes()
}

pub struct Uploads {
    pub enabled: AtomicBool,
    pub kib_per_sec: AtomicU64,
    pub bytes: AtomicU64,
    next: Mutex<Instant>,
}

impl Uploads {
    pub fn new(enabled: bool, kib: u64) -> Arc<Self> {
        Arc::new(Self { enabled: enabled.into(), kib_per_sec: kib.into(), bytes: 0.into(), next: Mutex::new(Instant::now()) })
    }

    async fn pace(&self, bytes: usize) {
        let rate = self.kib_per_sec.load(Ordering::Relaxed) * 1024;
        if rate == 0 { return }
        let at = {
            let mut next = self.next.lock().unwrap();
            let at = (*next).max(Instant::now());
            *next = at + Duration::from_secs_f64(bytes as f64 / rate as f64);
            at
        };
        tokio::time::sleep_until(at.into()).await;
    }
}

pub async fn bind(key: SecretKey, app: &str, relay: &str) -> Result<Endpoint> {
    let mode = match relay {
        "default" => RelayMode::Default,
        "disabled" => RelayMode::Disabled,
        urls => RelayMode::custom(
            urls.split(',').map(|u| u.trim().parse()).collect::<Result<Vec<_>, _>>().context("geçersiz relay adresi")?),
    };
    // Adresler takip sunucusundan geldiği için genel bir adres dizinine kayıt yapılmaz.
    let mut b = Endpoint::builder(presets::Minimal).secret_key(key).alpns(vec![alpn(app)]).relay_mode(mode);
    // Deneme için: doğrudan bağlantı kurulamayan ağları taklit eder.
    if std::env::var_os("DALGA_ONLY_RELAY").is_some() {
        b = b.clear_ip_transports();
    }
    let ep = b.bind().await.context("P2P bağlantı noktası açılamadı")?;
    if relay != "disabled" {
        let _ = tokio::time::timeout(Duration::from_secs(5), ep.online()).await;
    }
    Ok(ep)
}

pub async fn serve(ep: Endpoint, store: Arc<Store>, up: Arc<Uploads>) {
    let slots = Arc::new(Semaphore::new(MAX_UPLOADS));
    let conns = Arc::new(Semaphore::new(MAX_CONNS));
    while let Some(incoming) = ep.accept().await {
        let Ok(permit) = conns.clone().try_acquire_owned() else { incoming.refuse(); continue };
        if !up.enabled.load(Ordering::Relaxed) {
            incoming.refuse();
            continue;
        }
        let (store, up, slots) = (store.clone(), up.clone(), slots.clone());
        tokio::spawn(async move {
            let _permit = permit;
            let Ok(Ok(conn)) = tokio::time::timeout(Duration::from_secs(20), incoming).await else { return };
            while let Ok((mut tx, mut rx)) = conn.accept_bi().await {
                if !up.enabled.load(Ordering::Relaxed) {
                    conn.close(0u32.into(), b"kapali");
                    return;
                }
                let (store, up, slots) = (store.clone(), up.clone(), slots.clone());
                tokio::spawn(async move {
                    let mut req = [0u8; 33];
                    if !matches!(tokio::time::timeout(Duration::from_secs(10), rx.read_exact(&mut req)).await, Ok(Ok(()))) {
                        return;
                    }
                    let digest: [u8; 32] = req[1..].try_into().unwrap();
                    let send = async {
                        match req[0] {
                            1 => match store.bitfield(&digest) {
                                Some(b) => { tx.write_all(&[0]).await?; tx.write_all(&b).await?; }
                                None => tx.write_all(&[1]).await?,
                            },
                            2 => match slots.try_acquire() {
                                Err(_) => tx.write_all(&[2]).await?,
                                Ok(_slot) => {
                                    let s = store.clone();
                                    let data = tokio::task::spawn_blocking(move || s.read(&hex::encode(digest))).await.ok().flatten();
                                    match data {
                                        None => tx.write_all(&[1]).await?,
                                        Some(d) => {
                                            tx.write_all(&[0]).await?;
                                            for part in d.chunks(64 * 1024) {
                                                up.pace(part.len()).await;
                                                if !up.enabled.load(Ordering::Relaxed) { bail!("paylaşım kapatıldı") }
                                                tx.write_all(part).await?;
                                            }
                                            up.bytes.fetch_add(d.len() as u64, Ordering::Relaxed);
                                        }
                                    }
                                }
                            },
                            _ => tx.write_all(&[1]).await?,
                        }
                        anyhow::Ok(())
                    };
                    // Okumayan bir eş yükleme yuvasını sonsuza dek tutamasın.
                    let _ = tokio::time::timeout(TRANSFER_LIMIT, send).await;
                    let _ = tx.finish();
                });
            }
        });
    }
}

pub async fn connect(ep: &Endpoint, app: &str, id: &str, addr: &str) -> Result<Connection> {
    let addr: EndpointAddr = serde_json::from_str(addr)?;
    if hex::encode(addr.id.as_bytes()) != id {
        bail!("adres eşin kimliğiyle uyuşmuyor");
    }
    Ok(tokio::time::timeout(Duration::from_secs(20), ep.connect(addr, &alpn(app))).await??)
}

/// Veri şu an aktarma sunucusu üzerinden mi geçiyor?
pub fn via_relay(conn: &Connection) -> bool {
    conn.paths().iter().any(|p| p.is_selected() && p.is_relay())
}

pub enum Answer { Data(Vec<u8>), Missing, Busy }

pub async fn ask(conn: &Connection, kind: u8, digest: &[u8; 32], limit: usize) -> Result<Answer> {
    let work = async {
        let (mut tx, mut rx) = conn.open_bi().await?;
        let mut req = [kind; 33];
        req[1..].copy_from_slice(digest);
        tx.write_all(&req).await?;
        tx.finish()?;
        // Yavaş ama akan bağlantı kesilmez; yalnızca duran bağlantı kesilir.
        let mut v = Vec::new();
        while let Some(c) = tokio::time::timeout(IDLE_LIMIT, rx.read_chunk(64 * 1024)).await.context("eş yanıt vermiyor")?? {
            v.extend_from_slice(&c);
            anyhow::ensure!(v.len() <= limit + 1, "eş çok fazla veri gönderdi");
        }
        Ok(match v.first() {
            Some(0) => { v.remove(0); Answer::Data(v) }
            Some(1) => Answer::Missing,
            Some(2) => Answer::Busy,
            _ => bail!("eş geçersiz yanıt verdi"),
        })
    };
    tokio::time::timeout(TRANSFER_LIMIT, work).await.context("eş zaman aşımı")?
}
