use anyhow::Result;
use clap::{Parser, Subcommand};
use dalga_server::{http, publish, Db, Policy};
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "dalga-server", version, about = "Dalga güncelleme sunucusu ve yayınlama aracı")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// İmzalama anahtarı üretir (gizli anahtarı yedekleyin, kimseyle paylaşmayın)
    Keygen { #[arg(default_value = "dalga.secret")] file: PathBuf },
    /// Bir derleme klasörünü yeni sürüm olarak hazırlar
    Publish {
        build: PathBuf,
        #[arg(long)] app: String,
        #[arg(long)] version: String,
        #[arg(long, default_value = "dalga.secret")] key: PathBuf,
        /// Sürümlerin yazılacağı klasör
        #[arg(long, default_value = "data/releases")] out: PathBuf,
        #[arg(long, default_value = "")] notes: String,
        /// Acil sürüm: herkes beklemeden sunucudan da indirebilir
        #[arg(long)] critical: bool,
        /// Linux/macOS'ta çalıştırılabilir olacak dosya (tekrarlanabilir)
        #[arg(long)] exec: Vec<String>,
    },
    /// Sunucuyu başlatır
    Run {
        #[arg(long, default_value = "data")] data: PathBuf,
        #[arg(long, default_value = "127.0.0.1:8787")] listen: String,
        #[command(flatten)] policy: Policy,
    },
    /// Bir uygulamanın yayılma durumunu gösterir
    Stats { app: String, #[arg(long, default_value = "data")] data: PathBuf },
}

#[tokio::main]
async fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::Keygen { file } => {
            println!("public_key: {}", publish::keygen(&file)?);
            println!("Gizli anahtar: {}", file.display());
        }
        Cmd::Publish { build, app, version, key, out, notes, critical, exec } => {
            let o = publish::Options { app: &app, version: &version, notes: &notes, critical, exec: &exec };
            let m = publish::publish(&build, &out, &publish::load_key(&key)?, &o)?;
            println!("{app} {version} hazır (sıra {}, {} dosya, {:.1} MB)", m.sequence, m.files.len(), m.total_size() as f64 / 1e6);
        }
        Cmd::Run { data, listen, policy } => {
            std::fs::create_dir_all(data.join("releases"))?;
            let app = http::App::new(data.join("releases"), Db::open(&data.join("dalga.db"))?, policy);
            let l = tokio::net::TcpListener::bind(&listen).await?;
            println!("dinleniyor: http://{}", l.local_addr()?);
            http::serve(app, l).await?;
        }
        Cmd::Stats { app, data } => {
            let db = Db::open(&data.join("dalga.db"))?;
            let seq = publish::latest_sequence(&data.join("releases").join(&app))?;
            let (all, online, done) = db.counts(&Policy::default(), &app, dalga_core::now(), seq)?;
            let (o, p) = db.traffic(&app, seq)?;
            println!("sıra {seq}: {done}/{all} eş güncel, {online} çevrimiçi");
            println!("sunucudan {:.1} MB, eşlerden {:.1} MB (%{:.0} tasarruf)", o as f64 / 1e6, p as f64 / 1e6,
                100.0 * p as f64 / ((o + p).max(1)) as f64);
        }
    }
    Ok(())
}
