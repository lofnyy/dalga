//! Kurulum klasörü, ayarlar ve `.dalga` altında tutulan durum.
use anyhow::{Context, Result};
use dalga_core::{manifest::STATE_DIR, Manifest, SignedManifest};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{fs::{self, File}, io::Write, path::{Path, PathBuf}, time::{Duration, Instant}};

/// Geliştiricinin oyunla birlikte dağıttığı `dalga.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub app: String,
    pub server: String,
    pub public_key: String,
    /// "default", "disabled" ya da virgülle ayrılmış relay adresleri.
    #[serde(default = "default_relay")]
    pub relay: String,
    /// Yükleme sınırı (KiB/sn); 0 sınırsız.
    #[serde(default = "default_upload")]
    pub upload_kib: u64,
    /// `--launch` verilmezse açılacak program.
    #[serde(default)]
    pub launch: Option<String>,
}

fn default_relay() -> String { "default".into() }
fn default_upload() -> u64 { 1024 }

/// Kullanıcının tercihleri; güncellemeler bunlara dokunmaz.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    pub share: bool,
    /// Kullanıcı paylaşım bildirimini gördü mü?
    #[serde(default)]
    pub notice_seen: bool,
    #[serde(default)]
    pub upload_kib: Option<u64>,
}

impl Default for Settings {
    fn default() -> Self {
        Self { share: true, notice_seen: false, upload_kib: None }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    /// Arayüzde gösterilmeli; `dalga share ack` çağrılana kadar her açılışta gelir.
    SharingNotice { text: String },
    UpToDate { version: String },
    UpdateFound { version: String, critical: bool, notes: String },
    /// Sıra bekleniyor: henüz indirilecek bir kaynak yok.
    Waiting,
    Progress { done: u64, total: u64, from_server: u64, from_peers: u64, via_relay: u64, peers: usize },
    /// İndi ve doğrulandı; oyun kapanınca kurulabilir.
    Ready { version: String },
    /// Kaynak bulunamadı, güncelleme sonraki açılışa kaldı.
    Deferred,
    Applied { version: String },
    /// Onarılacak dosyalar bulundu.
    Damaged { files: Vec<String> },
    Error { message: String },
}

pub const NOTICE: &str = "Bu uygulama güncellemeleri diğer kullanıcılarla paylaşır. Açıkken güncelleme dosyaları \
sizin bağlantınızdan başkalarına yüklenir ve IP adresiniz onlar tarafından görülebilir. Yalnızca uygulamanın kendi \
dosyaları paylaşılır. Yüklemeyi ayarlardan kapatabilirsiniz; güncellemeleri yine alırsınız.";

#[derive(Serialize, Deserialize)]
pub struct Ready {
    pub signed: SignedManifest,
    /// Hazırlık klasöründe duran, yani değişen dosyalar.
    pub staged: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Install {
    pub dir: PathBuf,
    pub state: PathBuf,
    pub cfg: Config,
}

impl Install {
    pub fn open(dir: &Path) -> Result<Self> {
        let dir = std::path::absolute(dir)?;
        let raw = fs::read(dir.join("dalga.json")).with_context(|| format!("{} içinde dalga.json yok", dir.display()))?;
        let mut cfg: Config = serde_json::from_slice(&raw).context("dalga.json okunamadı")?;
        anyhow::ensure!(dalga_core::valid_app_name(&cfg.app), "dalga.json: geçersiz app");
        cfg.server = cfg.server.trim_end_matches('/').to_string();
        let state = dir.join(STATE_DIR);
        fs::create_dir_all(&state).with_context(|| format!("{} klasörüne yazılamıyor", dir.display()))?;
        Ok(Self { dir, state, cfg })
    }

    pub fn file(&self, rel: &str) -> PathBuf { self.dir.join(rel) }
    pub fn stage_dir(&self, seq: u64) -> PathBuf { self.state.join("staging").join(seq.to_string()) }
    pub fn backup_dir(&self) -> PathBuf { self.state.join("backup") }

    /// Aynı kurulumda tek işlem çalışsın diye kilit alır.
    pub async fn lock(&self, wait: Duration) -> Result<File> {
        let f = File::options().create(true).truncate(false).write(true).open(self.state.join("lock"))?;
        let start = Instant::now();
        loop {
            match f.try_lock() {
                Ok(()) => return Ok(f),
                Err(_) if start.elapsed() < wait => tokio::time::sleep(Duration::from_millis(200)).await,
                Err(_) => anyhow::bail!("başka bir dalga işlemi çalışıyor"),
            }
        }
    }

    pub fn settings(&self) -> Settings {
        read_json(&self.state.join("settings.json")).unwrap_or_default()
    }

    pub fn save_settings(&self, s: &Settings) -> Result<()> {
        write_json(&self.state.join("settings.json"), s)
    }

    /// Oyunun okuyabileceği son durum. Yazılamazsa güncelleme yine sürer.
    pub fn write_status(&self, last: &Event) {
        // Uyarı ayrı alanda durur; durum olarak yazılsa asıl durumu örterdi.
        if matches!(last, Event::SharingNotice { .. }) { return }
        let s = self.settings();
        let notice = if s.share && !s.notice_seen { NOTICE } else { "" };
        let v = serde_json::json!({ "status": last, "share": s.share, "sharing_notice": notice });
        let (tmp, dst) = (self.state.join("status.tmp"), self.state.join("status.json"));
        let _ = fs::write(&tmp, v.to_string()).and_then(|_| fs::rename(tmp, dst));
    }

    pub fn installed(&self) -> Option<(SignedManifest, Manifest)> {
        self.checked(read_json(&self.state.join("installed.json"))?)
    }

    /// Kurulu sürümün eksik ya da değişmiş dosyaları.
    pub fn damaged(&self) -> Vec<String> {
        let Some((_, m)) = self.installed() else { return vec![] };
        m.files.into_iter()
            .filter(|f| dalga_core::chunk::split_file(&self.file(&f.path), |_, _| Ok(())).ok().as_ref() != Some(&f.chunks))
            .map(|f| f.path).collect()
    }

    pub fn ready(&self) -> Option<(Ready, Manifest)> {
        let r: Ready = read_json(&self.state.join("ready.json"))?;
        let (_, m) = self.checked(r.signed.clone())?;
        r.staged.iter().all(|p| m.files.iter().any(|f| &f.path == p)).then_some((r, m))
    }

    fn checked(&self, s: SignedManifest) -> Option<(SignedManifest, Manifest)> {
        let m = s.verify(&self.cfg.public_key, &self.cfg.app).ok()?;
        Some((s, m))
    }

    /// Bu kurulumun kalıcı eş kimliği.
    pub fn identity(&self) -> Result<iroh::SecretKey> {
        let p = self.state.join("identity.secret");
        if let Some(k) = fs::read_to_string(&p).ok()
            .and_then(|s| hex::decode(s.trim()).ok())
            .and_then(|v| <[u8; 32]>::try_from(v).ok())
        {
            return Ok(iroh::SecretKey::from_bytes(&k));
        }
        let k = dalga_core::random_bytes::<32>();
        write_atomic(&p, hex::encode(k).as_bytes())?;
        Ok(iroh::SecretKey::from_bytes(&k))
    }
}

pub fn read_json<T: DeserializeOwned>(p: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(p).ok()?).ok()
}

pub fn write_json(p: &Path, v: &impl Serialize) -> Result<()> {
    write_atomic(p, &serde_json::to_vec(v)?)
}

pub fn write_atomic(p: &Path, data: &[u8]) -> Result<()> {
    let tmp = p.with_extension("tmp");
    let mut f = File::create(&tmp)?;
    f.write_all(data)?;
    f.sync_all()?;
    drop(f);
    crate::apply::rename(&tmp, p)
}
