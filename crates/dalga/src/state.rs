//! Kurulum klasörü, kullanıcının tercihleri ve `.dalga` altında tutulan durum.
use anyhow::{ensure, Context, Result};
use dalga_core::{manifest::{MARKER, STATE_DIR}, Manifest, Sha, SignedManifest};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{fs::{self, File}, io::Write, path::{Path, PathBuf}, time::UNIX_EPOCH};

/// Geliştiricinin koda yazdığı bilgiler.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub app: String,
    pub server: String,
    pub public_key: String,
}

/// Kullanıcının tercihleri; güncellemeler bunlara dokunmaz.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    pub share: bool,
    /// Kullanıcı paylaşım bildirimini gördü mü?
    #[serde(default)]
    pub notice_seen: bool,
    /// Yükleme sınırı, KiB/sn; 0 sınırsız.
    #[serde(default = "default_upload")]
    pub upload_kib: u64,
}

fn default_upload() -> u64 { 1024 }

impl Default for Settings {
    fn default() -> Self {
        Self { share: true, notice_seen: false, upload_kib: default_upload() }
    }
}

pub const NOTICE: &str = "Bu uygulama güncellemeleri diğer kullanıcılarla paylaşır. Açıkken güncelleme dosyaları \
sizin bağlantınızdan başkalarına yüklenir ve IP adresiniz onlar tarafından görülebilir. Yalnızca uygulamanın kendi \
dosyaları paylaşılır. Yüklemeyi ayarlardan kapatabilirsiniz; güncellemeleri yine alırsınız.";

/// Programın arayüzde gösterebileceği her şey. Alan adları bütün dillerde aynıdır.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Status {
    /// kapali, kontrol, guncel, bekliyor, iniyor, hazir, hata
    pub durum: &'static str,
    /// Kurulu sürüm ve varsa gelmekte olan.
    pub surum: String,
    pub yeni_surum: String,
    pub notlar: String,
    pub acil: bool,
    pub inen: u64,
    pub toplam: u64,
    pub sunucudan: u64,
    pub kullanicilardan: u64,
    /// Şu an bağlı olunan kullanıcı sayısı.
    pub bagli: usize,
    /// Başkalarına yüklenen bayt.
    pub gonderilen: u64,
    pub paylasim: bool,
    /// Boş değilse kullanıcıya gösterilmelidir.
    pub bildirim: String,
    pub hata: String,
}

/// Hazırlık klasöründe duran, yani değişen bir dosya.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Staged {
    pub path: String,
    pub size: u64,
    pub modified: u64,
}

impl Staged {
    pub fn of(root: &Path, path: &str) -> Result<Self> {
        let m = fs::metadata(root.join(path))?;
        let modified = m.modified()?.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
        Ok(Self { path: path.into(), size: m.len(), modified })
    }
}

/// Tamamı inmiş, SHA-256 ile doğrulanmış ve kurulmayı bekleyen sürüm.
#[derive(Serialize, Deserialize)]
pub struct Ready {
    pub signed: SignedManifest,
    pub staged: Vec<Staged>,
}

/// Başarısız kurulum denemeleri; aynı sürüm için sonsuza dek yeniden başlatmayı önler.
#[derive(Default, Serialize, Deserialize)]
pub struct Failure {
    pub seq: u64,
    pub count: u32,
    pub at: u64,
    pub error: String,
}

#[derive(Debug, Clone)]
pub struct Install {
    pub dir: PathBuf,
    pub state: PathBuf,
    pub cfg: Config,
}

impl Install {
    pub fn open(dir: &Path, mut cfg: Config) -> Result<Self> {
        ensure!(dalga_core::valid_app_name(&cfg.app), "uygulama adı yalnızca a-z, 0-9, - ve _ içerebilir");
        ensure!(Sha::parse(&cfg.public_key).is_some(), "açık anahtar 64 haneli olmalı");
        cfg.server = cfg.server.trim_end_matches('/').to_string();
        let dir = std::path::absolute(dir)?;
        ensure!(dir.is_dir(), "klasör yok: {}", dir.display());
        // Geliştiricinin kaynak kodu güncellemeyle ezilmesin.
        ensure!(!dir.join(".git").exists(), "geliştirme klasörü (.git var): güncelleme kapalı");
        let state = dir.join(STATE_DIR);
        if !state.is_dir() {
            fs::create_dir(&state).with_context(|| format!("program klasörüne yazılamıyor: {}", dir.display()))?;
            hide(&state);
        }
        Ok(Self { dir, state, cfg })
    }

    pub fn file(&self, rel: &str) -> PathBuf { self.dir.join(rel) }
    pub fn marker(&self) -> PathBuf { self.dir.join(MARKER) }
    pub fn stage_dir(&self, seq: u64) -> PathBuf { self.state.join("staging").join(seq.to_string()) }
    pub fn backup_dir(&self) -> PathBuf { self.state.join("backup") }
    pub fn ready_path(&self) -> PathBuf { self.state.join("ready.json") }

    fn lock_file(&self, name: &str) -> Option<File> {
        File::options().create(true).truncate(false).read(true).write(true).open(self.state.join(name)).ok()
    }

    /// Program birkaç kez açıksa indirme ve paylaşma işini yalnızca biri yapar.
    /// Kilitler, işlem nasıl biterse bitsin kendiliğinden açılır.
    pub fn manager(&self) -> Option<File> {
        self.lock_file("lock").filter(|f| f.try_lock().is_ok())
    }

    /// Programın açık her kopyası bunu tutar; hepsi kapanmadan kurulum yapılmaz.
    pub fn presence(&self) -> Option<File> {
        self.lock_file("open").filter(|f| f.try_lock_shared().is_ok())
    }

    pub fn alone(&self) -> Option<File> {
        self.lock_file("open").filter(|f| f.try_lock().is_ok())
    }

    pub fn settings(&self) -> Settings {
        read_json(&self.state.join("settings.json")).unwrap_or_default()
    }

    pub fn save_settings(&self, s: &Settings) -> Result<()> {
        self.save("settings.json", s)
    }

    pub fn save(&self, name: &str, v: &impl Serialize) -> Result<()> {
        self.write_atomic(&self.state.join(name), &serde_json::to_vec(v)?)
    }

    /// Ya eski içerik ya yeni içerik kalır; yarım dosya oluşmaz.
    pub fn write_atomic(&self, to: &Path, data: &[u8]) -> Result<()> {
        let tmp = self.state.join(format!("{}.tmp", to.file_name().unwrap_or_default().to_string_lossy()));
        let mut f = File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        crate::apply::rename(&tmp, to)
    }

    pub fn installed(&self) -> Option<(SignedManifest, Manifest)> {
        self.checked(read_json(&self.marker())?)
    }

    pub fn ready(&self) -> Option<(Ready, Manifest)> {
        let r: Ready = read_json(&self.ready_path())?;
        let (_, m) = self.checked(r.signed.clone())?;
        r.staged.iter().all(|p| m.files.iter().any(|f| f.path == p.path)).then_some((r, m))
    }

    fn checked(&self, s: SignedManifest) -> Option<(SignedManifest, Manifest)> {
        let m = s.verify(&self.cfg.public_key, &self.cfg.app).ok()?;
        Some((s, m))
    }

    pub fn failure(&self) -> Failure {
        read_json(&self.state.join("failure.json")).unwrap_or_default()
    }

    /// Kurulması gereken ya da yarıda kalmış bir iş var mı? Aynı sürüm üst üste
    /// kurulamadıysa bir gün ara verilir ki program her açılışta oyalanmasın.
    pub fn pending(&self) -> bool {
        crate::apply::interrupted(self) || (self.ready_path().exists() && !self.blocked())
    }

    pub fn blocked(&self) -> bool {
        let f = self.failure();
        f.count >= 9 && dalga_core::now().saturating_sub(f.at) < 86400 && self.ready().is_some_and(|(_, m)| m.sequence == f.seq)
    }

    /// Bu kurulumun gizli kimliği.
    pub fn secret(&self) -> Result<String> {
        let p = self.state.join("identity.secret");
        if let Some(s) = fs::read_to_string(&p).ok().filter(|s| Sha::parse(s).is_some()) {
            return Ok(s);
        }
        let s = hex::encode(dalga_core::random_bytes::<32>());
        self.write_atomic(&p, s.as_bytes())?;
        #[cfg(unix)]
        fs::set_permissions(&p, std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
        Ok(s)
    }
}

pub fn read_json<T: DeserializeOwned>(p: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(p).ok()?).ok()
}

/// Çalışma klasörü Windows Gezgini'nde kalabalık etmesin.
fn hide(_p: &Path) {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::Storage::FileSystem::{SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN};
        SetFileAttributesW(crate::host::wide(_p.as_os_str()).as_ptr(), FILE_ATTRIBUTE_HIDDEN);
    }
}
