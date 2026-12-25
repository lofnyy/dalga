//! Dalga: programınızın içine gömülen güncelleyici. Yeni sürümü kullanıcılar birbirinden
//! indirir; gelen her parça imzalı listedeki SHA-256 ile doğrulanmadan diske yazılmaz.
//!
//! ```no_run
//! dalga::baslat("oyunum", "https://guncelle.ornek.com", "AÇIK ANAHTAR", None).ok();
//! if let Some(metin) = dalga::bildirim() { println!("{metin}"); }
//! // ... programınız ...
//! dalga::kapat(); // hazır güncelleme varsa program kapanınca kurulur
//! ```
//!
//! Diğer diller aynı işlevleri C arayüzünden kullanır: `entegrasyon/c/dalga.h`.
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

pub use state::Status as Durum;

use anyhow::{ensure, Context};
use engine::Engine;
use state::{Config, Install};
use std::{path::Path, sync::{atomic::{AtomicBool, Ordering}, Arc}};
use sync::Mutex;

static ENGINE: Mutex<Option<Arc<Engine>>> = Mutex::new(None);
static WHY: Mutex<String> = Mutex::new(String::new());
static RESTARTING: AtomicBool = AtomicBool::new(false);

/// Programın en başında, dosyalarınızı açmadan önce çağırın. `klasor` verilmezse çalışan
/// programın klasörü kullanılır. Kurulmayı bekleyen sürüm varsa onu kurup programı yeniden
/// açar. Hata dönerse güncelleme çalışmaz ama programınız etkilenmez.
pub fn baslat(uygulama: &str, sunucu: &str, anahtar: &str, klasor: Option<&Path>) -> Result<(), String> {
    host::help_if_asked();
    let mut g = ENGINE.lock();
    if g.is_some() { return Ok(()) }
    let start = || -> anyhow::Result<Arc<Engine>> {
        let exe = std::env::current_exe().context("programın yeri bulunamadı")?;
        let dir = klasor.or(exe.parent()).context("programın klasörü bulunamadı")?;
        let cfg = Config { app: uygulama.into(), server: sunucu.into(), public_key: anahtar.into() };
        // Yanlışlıkla kaynak klasöründen çalıştırılan program orada iz bırakmasın.
        ensure!(dir.join(dalga_core::manifest::MARKER).exists() || exe.parent() == Some(dir),
            "dalga.surum yok; bu klasör dalga-yayinci ile yayınlanmamış: {}", dir.display());
        let i = Install::open(dir, cfg)?;
        host::pin();
        host::startup(&i);
        Engine::start(i, exe)
    };
    RESTARTING.store(false, Ordering::Relaxed);
    match start() {
        Ok(e) => { *g = Some(e); WHY.lock().clear(); Ok(()) }
        Err(e) => { let e = format!("{e:#}"); *WHY.lock() = e.clone(); Err(e) }
    }
}

fn engine() -> Option<Arc<Engine>> { ENGINE.lock().clone() }

/// Arayüzde göstermek için: ilerleme, sürüm, hata. İstediğiniz sıklıkta çağırabilirsiniz.
pub fn durum() -> Durum {
    engine().map_or_else(|| Durum { durum: "kapali", hata: WHY.lock().clone(), ..Default::default() }, |e| e.status())
}

/// Yeni sürüm indi, doğrulandı ve kurulmayı bekliyor.
pub fn hazir() -> bool { engine().is_some_and(|e| e.ready()) }

/// Kullanıcıya göstermeniz gereken paylaşım bilgisi; her kurulumda bir kez dolu döner.
/// Bu metin alınmadan kimseye dosya gönderilmez.
pub fn bildirim() -> Option<&'static str> { engine()?.notice() }

/// Kullanıcının tercihi: kapatınca başkalarına yükleme o anda durur, güncellemeler yine gelir.
pub fn paylasim(acik: bool) { if let Some(e) = engine() { e.set_share(acik) } }

/// Yükleme sınırı, KiB/sn (başlangıçta 1024; 0 sınırsız).
pub fn yukleme_siniri(kib: u64) { if let Some(e) = engine() { e.set_upload_limit(kib) } }

/// "Şimdi güncelle" düğmesi için. `true` dönerse programınızı her zamanki gibi kapatın:
/// kapanınca güncelleme kurulur ve program yeniden açılır.
pub fn yeniden_baslat() -> bool {
    let Some(e) = engine().filter(|e| e.ready()) else { return false };
    let ok = RESTARTING.load(Ordering::Relaxed) || host::restart(&e.i);
    RESTARTING.store(ok, Ordering::Relaxed);
    ok
}

/// Program kapanırken çağırın. En çok birkaç saniye sürer; hazır sürüm varsa kurulumu başlatır.
pub fn kapat() {
    let Some(e) = ENGINE.lock().take() else { return };
    e.stop();
    host::finish(&e.i, RESTARTING.load(Ordering::Relaxed));
}
