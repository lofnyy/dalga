use anyhow::{ensure, Result};
use clap::{Parser, Subcommand};
use swarmpatch_cli::{http, publish, Db, Policy};
use std::path::PathBuf;

/// SwarmPatch's tool for developers. It stays with you; don't give it to your users.
#[derive(Parser)]
#[command(name = "swarmpatch-cli", version, arg_required_else_help = true)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Creates your signing key (once; back up the secret file and never share it)
    Keygen { #[arg(default_value = "swarmpatch.secret")] file: PathBuf },
    /// Publishes your program's folder as a new version
    Publish {
        /// The folder that you give to your users (with the SwarmPatch library in it)
        folder: PathBuf,
        /// Name of your app, the same as in your program's code
        #[arg(long)] app: String,
        /// Version number, for example 1.2.0
        #[arg(long)] version: String,
        /// Your secret key
        #[arg(long, default_value = "swarmpatch.secret")] key: PathBuf,
        /// Folder that the versions are written to
        #[arg(long, default_value = "data/releases")] out: PathBuf,
        /// Release notes that your program can show
        #[arg(long, default_value = "")] notes: String,
        /// Critical version: everyone may also download it from the server without waiting
        #[arg(long)] critical: bool,
        /// A file that the user may change; if it exists, it is not overwritten (can be repeated)
        #[arg(long)] keep: Vec<String>,
    },
    /// Runs the update server
    Serve {
        /// Folder for versions and records
        #[arg(long, default_value = "data")] data: PathBuf,
        /// Address to listen on
        #[arg(long, default_value = "127.0.0.1:8787")] listen: String,
        /// Servers that tell users their own internet address, separated by commas; your own server can be one of them
        #[arg(long, value_delimiter = ',', default_value = "stun.cloudflare.com:3478,stun.l.google.com:19302")] stun: Vec<String>,
        #[command(flatten)] policy: Policy,
    },
    /// Shows how far the latest version has spread
    Status { app: String, #[arg(long, default_value = "data")] data: PathBuf },
}

#[tokio::main]
async fn main() -> Result<()> {
    // After a double click, the window shouldn't close right away.
    #[cfg(windows)]
    if std::env::args_os().len() == 1 && std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        let _ = <Cli as clap::CommandFactory>::command().print_help();
        println!("\nThis is a command-line tool. Press Enter to close this window.");
        let _ = std::io::stdin().read_line(&mut String::new());
        return Ok(());
    }
    match Cli::parse().cmd {
        Cmd::Keygen { file } => {
            println!("Public key (put it into your program's code): {}", publish::keygen(&file)?);
            println!("Secret key: {} (back it up, and keep it out of your program's folder)", file.display());
        }
        Cmd::Publish { folder, app, version, key, out, notes, critical, keep } => {
            let keep: Vec<_> = keep.into_iter().map(|p| p.replace('\\', "/").trim_start_matches("./").to_string()).collect();
            let o = publish::Options { app: &app, version: &version, notes: &notes, critical, keep: &keep };
            let m = publish::publish(&folder, &out, &publish::load_key(&key)?, &o)?;
            println!("{app} {version} is ready (release {}, {} files, {:.1} MB)", m.sequence, m.files.len(), m.total_size() as f64 / 1e6);
            println!("Folder for your users: {} (including its swarmpatch.version file)", folder.display());
            let risky: Vec<_> = m.files.iter().filter(|f| !f.keep && publish::looks_like_user_data(&f.path)).map(|f| &*f.path).collect();
            if !risky.is_empty() {
                println!("WARNING: these look like files that change on the user's computer, and updates overwrite them: {}", risky.join(", "));
                println!("To protect them, publish the version again with --keep, for example --keep {}", risky[0]);
            }
        }
        Cmd::Serve { data, listen, stun, policy } => {
            raise_file_limit();
            std::fs::create_dir_all(data.join("releases"))?;
            let stun = stun.into_iter().filter(|s| !s.is_empty()).collect();
            let app = http::App::new(data.join("releases"), Db::open(&data.join("swarmpatch.db"))?, policy, stun);
            let l = tokio::net::TcpListener::bind(&listen).await?;
            println!("listening on http://{}", l.local_addr()?);
            http::serve(app, l).await?;
        }
        Cmd::Status { app, data } => {
            let seq = publish::latest_sequence(&data.join("releases").join(&app))?;
            ensure!(seq > 0, "no version of {app} has been published");
            let db = Db::open(&data.join("swarmpatch.db"))?;
            let (all, online, done) = db.counts(&Policy::default(), &app, swarmpatch_core::now(), seq)?;
            let (o, p) = db.traffic(&app, seq)?;
            println!("release {seq}: {done} of {all} users up to date, {online} online");
            println!("{:.1} MB from the server, {:.1} MB from users ({:.0}% saved)", o as f64 / 1e6, p as f64 / 1e6,
                100.0 * p as f64 / ((o + p).max(1)) as f64);
        }
    }
    Ok(())
}

/// Every user online holds a connection; the default limit on Linux is 1024.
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
