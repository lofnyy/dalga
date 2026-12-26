//! SwarmPatch: an updater that you embed in your program. Users download new versions from each
//! other, and no chunk is written to disk before it matches its SHA-256 in the signed manifest.
//!
//! ```no_run
//! swarmpatch::start("my-app", "https://updates.example.com", "PUBLIC_KEY", None).ok();
//! if let Some(text) = swarmpatch::notice() { println!("{text}"); }
//! // ... your program ...
//! swarmpatch::stop(); // an update that is ready is installed after the program has closed
//! ```
//!
//! Other languages use the same functions through the C interface: `bindings/c/swarmpatch.h`.
#[doc(hidden)] pub mod apply;
mod capi;
#[doc(hidden)] pub mod download;
#[doc(hidden)] pub mod engine;
#[doc(hidden)] pub mod host;
#[doc(hidden)] pub mod http;
#[doc(hidden)] pub mod net;
mod node;
#[doc(hidden)] pub mod state;
#[doc(hidden)] pub mod store;
#[doc(hidden)] pub mod sync;

pub use state::Status;

use anyhow::{ensure, Context};
use engine::Engine;
use state::{Config, Install};
use std::{path::Path, sync::{atomic::{AtomicBool, Ordering}, Arc}};
use sync::Mutex;

static ENGINE: Mutex<Option<Arc<Engine>>> = Mutex::new(None);
static WHY: Mutex<String> = Mutex::new(String::new());
static RESTARTING: AtomicBool = AtomicBool::new(false);

/// Call this first, before your program opens any of its own files. Without `dir`, the folder of
/// the running program is used. If a version is waiting to be installed, installs it and reopens
/// the program. If this returns an error, updates are off but your program isn't affected.
pub fn start(app: &str, server: &str, public_key: &str, dir: Option<&Path>) -> Result<(), String> {
    host::help_if_asked();
    let mut g = ENGINE.lock();
    if g.is_some() { return Ok(()) }
    let open = || -> anyhow::Result<Arc<Engine>> {
        let exe = std::env::current_exe().context("couldn't find where the program is")?;
        let dir = dir.or(exe.parent()).context("couldn't find the program's folder")?;
        let cfg = Config { app: app.into(), server: server.into(), public_key: public_key.into() };
        // A program that is run straight from its source folder shouldn't leave traces there.
        ensure!(dir.join(swarmpatch_core::manifest::MARKER).exists() || exe.parent() == Some(dir),
            "swarmpatch.version is missing; this folder wasn't published with swarmpatch-cli: {}", dir.display());
        let i = Install::open(dir, cfg)?;
        host::pin();
        host::startup(&i);
        Engine::start(i, exe)
    };
    RESTARTING.store(false, Ordering::Relaxed);
    match open() {
        Ok(e) => { *g = Some(e); WHY.lock().clear(); Ok(()) }
        Err(e) => { let e = format!("{e:#}"); *WHY.lock() = e.clone(); Err(e) }
    }
}

fn engine() -> Option<Arc<Engine>> { ENGINE.lock().clone() }

/// Progress, versions and errors for your interface. You can call this as often as you like.
pub fn status() -> Status {
    engine().map_or_else(|| Status { state: "off", error: WHY.lock().clone(), ..Default::default() }, |e| e.status())
}

/// Has a new version been downloaded and verified, and is it waiting to be installed?
pub fn ready() -> bool { engine().is_some_and(|e| e.ready()) }

/// The sharing notice, which you have to show to the user; returned once per installation.
/// No files are sent to anyone before you have fetched this text.
pub fn notice() -> Option<&'static str> { engine()?.notice() }

/// The user's choice: turning sharing off stops uploads immediately; updates still arrive.
pub fn set_sharing(on: bool) { if let Some(e) = engine() { e.set_share(on) } }

/// Upload limit in KiB/s (1024 by default; 0 means no limit).
pub fn set_upload_limit(kib: u64) { if let Some(e) = engine() { e.set_upload_limit(kib) } }

/// For an "Update now" button. If this returns `true`, close your program as usual: the update is
/// installed once it has closed, and the program reopens.
pub fn restart() -> bool {
    let Some(e) = engine().filter(|e| e.ready()) else { return false };
    let ok = RESTARTING.load(Ordering::Relaxed) || host::restart(&e.i);
    RESTARTING.store(ok, Ordering::Relaxed);
    ok
}

/// Call this when your program closes. Takes a few seconds at most; if a version is ready, starts
/// installing it.
pub fn stop() {
    let Some(e) = ENGINE.lock().take() else { return };
    e.stop();
    host::finish(&e.i, RESTARTING.load(Ordering::Relaxed));
}
