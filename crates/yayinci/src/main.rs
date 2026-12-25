use anyhow::{ensure, Result};
use clap::{Parser, Subcommand};
use dalga_yayinci::{http, publish, Db, Policy};
use std::path::PathBuf;

/// Dalga yayıncı uygulaması. Yalnızca sizde (geliştiricide) durur; kullanıcılarınıza vermeyin.
#[derive(Parser)]
#[command(name = "dalga-yayinci", version, arg_required_else_help = true)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// İmza anahtarınızı üretir (bir kez; gizli dosyayı yedekleyin, kimseyle paylaşmayın)
    Anahtar { #[arg(default_value = "dalga.secret")] dosya: PathBuf },
    /// Programınızın klasörünü yeni sürüm olarak yayına hazırlar
    Yayinla {
        /// Kullanıcıya vereceğiniz klasör (dalga kütüphanesi de içinde olmalı)
        klasor: PathBuf,
        #[arg(long)] uygulama: String,
        #[arg(long)] surum: String,
        #[arg(long, default_value = "dalga.secret")] anahtar: PathBuf,
        /// Sürümlerin yazılacağı klasör
        #[arg(long, default_value = "data/releases")] cikti: PathBuf,
        #[arg(long, default_value = "")] notlar: String,
        /// Acil sürüm: herkes beklemeden sunucudan da indirebilir
        #[arg(long)] acil: bool,
        /// Kullanıcının değiştirebileceği dosya; varsa üzerine yazılmaz (tekrarlanabilir)
        #[arg(long)] koru: Vec<String>,
        /// Linux/macOS'ta çalıştırılabilir olacak dosya (tekrarlanabilir)
        #[arg(long)] calistirilabilir: Vec<String>,
    },
    /// Güncelleme sunucusunu başlatır
    Sunucu {
        #[arg(long, default_value = "data")] veri: PathBuf,
        #[arg(long, default_value = "127.0.0.1:8787")] dinle: String,
        /// Kullanıcıların internet adresini öğreneceği sunucular; kendi sunucunuz da olabilir (virgülle ayırın)
        #[arg(long, value_delimiter = ',', default_value = "stun.cloudflare.com:3478,stun.l.google.com:19302")] stun: Vec<String>,
        #[command(flatten)] policy: Policy,
    },
    /// Son sürümün ne kadar yayıldığını gösterir
    Durum { uygulama: String, #[arg(long, default_value = "data")] veri: PathBuf },
}

#[tokio::main]
async fn main() -> Result<()> {
    // Çift tıklayınca pencere hemen kapanmasın.
    #[cfg(windows)]
    if std::env::args_os().len() == 1 && std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        let _ = <Cli as clap::CommandFactory>::command().print_help();
        println!("\nBu uygulama komutla çalışır. Kapatmak için Enter'a basın.");
        let _ = std::io::stdin().read_line(&mut String::new());
        return Ok(());
    }
    match Cli::parse().cmd {
        Cmd::Anahtar { dosya } => {
            println!("Açık anahtar (programınızın koduna yazın): {}", publish::keygen(&dosya)?);
            println!("Gizli anahtar: {} (yedekleyin; programınızın klasörüne koymayın)", dosya.display());
        }
        Cmd::Yayinla { klasor, uygulama, surum, anahtar, cikti, notlar, acil, koru, calistirilabilir } => {
            let clean = |v: Vec<String>| v.into_iter().map(|p| p.replace('\\', "/").trim_start_matches("./").to_string()).collect::<Vec<_>>();
            let (keep, exec) = (clean(koru), clean(calistirilabilir));
            let o = publish::Options { app: &uygulama, version: &surum, notes: &notlar, critical: acil, exec: &exec, keep: &keep };
            let m = publish::publish(&klasor, &cikti, &publish::load_key(&anahtar)?, &o)?;
            println!("{uygulama} {surum} hazır (sıra {}, {} dosya, {:.1} MB)", m.sequence, m.files.len(), m.total_size() as f64 / 1e6);
            println!("Kullanıcılara verilecek klasör: {} (dalga.surum dosyasıyla birlikte)", klasor.display());
            let risky: Vec<_> = m.files.iter().filter(|f| !f.keep && publish::looks_like_user_data(&f.path)).map(|f| &*f.path).collect();
            if !risky.is_empty() {
                println!("DİKKAT: bunlar kullanıcıda değişen dosyalara benziyor; güncelleme üzerlerine yazar: {}", risky.join(", "));
                println!("Korumak için sürümü --koru ile yeniden yayınlayın, ör. --koru {}", risky[0]);
            }
        }
        Cmd::Sunucu { veri, dinle, stun, policy } => {
            raise_file_limit();
            std::fs::create_dir_all(veri.join("releases"))?;
            let stun = stun.into_iter().filter(|s| !s.is_empty()).collect();
            let app = http::App::new(veri.join("releases"), Db::open(&veri.join("dalga.db"))?, policy, stun);
            let l = tokio::net::TcpListener::bind(&dinle).await?;
            println!("dinleniyor: http://{}", l.local_addr()?);
            http::serve(app, l).await?;
        }
        Cmd::Durum { uygulama, veri } => {
            let seq = publish::latest_sequence(&veri.join("releases").join(&uygulama))?;
            ensure!(seq > 0, "{uygulama} için yayınlanmış sürüm yok");
            let db = Db::open(&veri.join("dalga.db"))?;
            let (all, online, done) = db.counts(&Policy::default(), &uygulama, dalga_core::now(), seq)?;
            let (o, p) = db.traffic(&uygulama, seq)?;
            println!("sıra {seq}: {done}/{all} kullanıcı güncel, {online} çevrimiçi");
            println!("sunucudan {:.1} MB, kullanıcılardan {:.1} MB (%{:.0} tasarruf)", o as f64 / 1e6, p as f64 / 1e6,
                100.0 * p as f64 / ((o + p).max(1)) as f64);
        }
    }
    Ok(())
}

/// Her çevrimiçi kullanıcı bir bağlantı tutar; Linux'ta varsayılan sınır 1024'tür.
fn raise_file_limit() {
    #[cfg(unix)]
    unsafe {
        let mut r: libc::rlimit = std::mem::zeroed();
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut r) == 0 {
            r.rlim_cur = r.rlim_max.min(100_000);
            libc::setrlimit(libc::RLIMIT_NOFILE, &r);
        }
    }
}
