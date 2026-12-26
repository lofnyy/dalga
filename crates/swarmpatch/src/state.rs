//! The installation folder, the user's preferences and the state kept under `.swarmpatch`.
use anyhow::{ensure, Context, Result};
use swarmpatch_core::{manifest::{MARKER, STATE_DIR}, Manifest, Sha, SignedManifest};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{fs::{self, File}, io::Write, path::{Path, PathBuf}, time::UNIX_EPOCH};

/// What the developer writes into the code.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub app: String,
    pub server: String,
    pub public_key: String,
}

/// The user's preferences; updates don't touch them.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    pub share: bool,
    /// Has the user seen the sharing notice?
    #[serde(default)]
    pub notice_seen: bool,
    /// Upload limit in KiB/s; 0 means no limit.
    #[serde(default = "default_upload")]
    pub upload_kib: u64,
}

fn default_upload() -> u64 { 1024 }

impl Default for Settings {
    fn default() -> Self {
        Self { share: true, notice_seen: false, upload_kib: default_upload() }
    }
}

pub const NOTICE: &str = "This app shares its updates with other users. While sharing is on, update files are sent \
to others over your internet connection, and they can see your IP address. Only the app's own files are shared. \
You can turn sharing off in the settings; you will still receive updates.";

/// Everything that a program can show in its interface. The field names are the same in every language.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Status {
    /// off, checking, up_to_date, waiting, downloading, ready, error
    pub state: &'static str,
    /// The installed version and, if there is one, the version that is on its way.
    pub version: String,
    pub new_version: String,
    pub notes: String,
    pub critical: bool,
    pub downloaded: u64,
    pub total: u64,
    pub from_server: u64,
    pub from_peers: u64,
    /// Number of users connected right now.
    pub peers: usize,
    /// Bytes uploaded to others.
    pub uploaded: u64,
    pub sharing: bool,
    /// If not empty, it has to be shown to the user.
    pub notice: String,
    pub error: String,
}

/// A file in the staging folder, meaning one that changed.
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

/// A version that has been downloaded in full, verified with SHA-256 and is waiting to be installed.
#[derive(Serialize, Deserialize)]
pub struct Ready {
    pub signed: SignedManifest,
    pub staged: Vec<Staged>,
}

/// Failed attempts to install; stops us from restarting forever for the same version.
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
        ensure!(swarmpatch_core::valid_app_name(&cfg.app), "the app name may only contain a-z, 0-9, - and _");
        ensure!(Sha::parse(&cfg.public_key).is_some(), "the public key must have 64 digits");
        cfg.server = cfg.server.trim_end_matches('/').to_string();
        let dir = std::path::absolute(dir)?;
        ensure!(dir.is_dir(), "the folder doesn't exist: {}", dir.display());
        // An update must not overwrite the developer's source code.
        ensure!(!dir.join(".git").exists(), "updates are off in a development folder (it contains .git)");
        let state = dir.join(STATE_DIR);
        if !state.is_dir() {
            fs::create_dir(&state).with_context(|| format!("can't write to the program's folder: {}", dir.display()))?;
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

    /// If the program is open more than once, only one copy downloads and shares. However a process ends,
    /// its locks open by themselves.
    pub fn manager(&self) -> Option<File> {
        self.lock_file("lock").filter(|f| f.try_lock().is_ok())
    }

    /// Every open copy of the program holds this; nothing is installed until all of them have closed.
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

    /// Leaves either the old content or the new content, never half a file.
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

    /// Is there something to install, or an unfinished installation? If the same version has failed several
    /// times in a row, we pause for a day so that the program isn't held up at every start.
    pub fn pending(&self) -> bool {
        crate::apply::interrupted(self) || (self.ready_path().exists() && !self.blocked())
    }

    pub fn blocked(&self) -> bool {
        let f = self.failure();
        f.count >= 9 && swarmpatch_core::now().saturating_sub(f.at) < 86400 && self.ready().is_some_and(|(_, m)| m.sequence == f.seq)
    }

    /// This installation's secret identity.
    pub fn secret(&self) -> Result<String> {
        let p = self.state.join("identity.secret");
        if let Some(s) = fs::read_to_string(&p).ok().filter(|s| Sha::parse(s).is_some()) {
            return Ok(s);
        }
        let s = hex::encode(swarmpatch_core::random_bytes::<32>());
        self.write_atomic(&p, s.as_bytes())?;
        #[cfg(unix)]
        fs::set_permissions(&p, std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
        Ok(s)
    }
}

pub fn read_json<T: DeserializeOwned>(p: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(p).ok()?).ok()
}

/// Keeps the working folder from cluttering Windows Explorer.
fn hide(_p: &Path) {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::Storage::FileSystem::{SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN};
        SetFileAttributesW(crate::host::wide(_p.as_os_str()).as_ptr(), FILE_ATTRIBUTE_HIDDEN);
    }
}
