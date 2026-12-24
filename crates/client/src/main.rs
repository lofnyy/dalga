// Yayın derlemesinde oyuncunun önüne siyah konsol penceresi açılmasın.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use anyhow::{Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use dalga::{apply, client::Events, Client, Event, Install, Outcome};
use dalga_core::api::Checkin;
use std::{future::Future, path::{Path, PathBuf}, process::{Child, Command, Stdio}, sync::Arc, time::Duration};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

#[derive(Parser)]
#[command(name = "dalga", version, about = "Dalga güncelleyici. Çıktı: her satırda bir JSON olayı.")]
struct Cli {
    /// dalga.json dosyasının bulunduğu kurulum klasörü (varsayılan: bu programın klasörü)
    #[arg(long, global = true)]
    dir: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Oyunu açar, açıkken arka planda günceller ve paylaşır, kapanınca kurar.
    /// Oyun `.dalga/status.json` okuyup `.dalga/settings.json` ve `.dalga/restart` yazarak konuşur.
    Play { #[arg(long)] launch: Option<String> },
    /// Uygulama açıkken çalışır: arka planda indirir ve paylaşır
    Agent {
        /// Bu işlem kapanınca dur
        #[arg(long)] parent_pid: Option<u32>,
        /// Üst işlem kapanınca hazır güncellemeyi kur
        #[arg(long, requires = "parent_pid")] apply_on_exit: bool,
    },
    /// Başlatıcı modu: güncelle, kur, uygulamayı aç
    Update {
        #[arg(long)] launch: Option<String>,
        /// Hiç veri gelmezse kaç saniye sonra vazgeçilsin
        #[arg(long, default_value_t = 20)] patience: u64,
    },
    /// Hazır güncellemeyi kurar
    Apply {
        /// Önce bu işlemin kapanmasını bekle
        #[arg(long)] wait_pid: Option<u32>,
        /// Kurulumdan sonra uygulamayı aç
        #[arg(long)] restart: bool,
        #[arg(long)] launch: Option<String>,
    },
    /// Dosyaları denetler; bozuk ya da eksik olanları yeniden indirip onarır (oyun kapalı olmalı)
    Repair,
    /// Paylaşım ayarı
    Share { action: Share, /// Yükleme sınırı, KiB/sn (0: sınırsız)
        #[arg(long)] limit: Option<u64> },
}

#[derive(Clone, Copy, ValueEnum, PartialEq)]
enum Share { On, Off, Ack, Status }

async fn wait_exit(pid: u32) {
    let pid = Pid::from_u32(pid);
    let mut s = System::new();
    loop {
        s.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, ProcessRefreshKind::nothing());
        if s.process(pid).is_none() { return }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

fn launch(i: &Install, prog: Option<String>) -> Result<Option<Child>> {
    let Some(p) = prog.or_else(|| i.cfg.launch.clone()) else { return Ok(None) };
    let path = if Path::new(&p).is_absolute() { p.clone().into() } else { i.dir.join(&p) };
    let child = Command::new(path).current_dir(&i.dir).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
        .spawn().with_context(|| format!("{p} açılamadı"))?;
    Ok(Some(child))
}

/// `quit` bitene kadar arka planda günceller ve paylaşır.
async fn background(i: &Install, ev: &Events, quit: impl Future<Output = ()>) -> Result<()> {
    let _lock = i.lock(Duration::from_secs(15)).await?;
    let c = Client::new(i.clone(), ev.clone()).await?;
    let work = c.agent();
    tokio::pin!(work);
    tokio::select! {
        r = &mut work => r?,
        _ = quit => { c.stop.send_replace(true); let _ = tokio::time::timeout(Duration::from_secs(10), work).await; }
    }
    c.close().await;
    Ok(())
}

async fn play(i: &Install, ev: &Events, prog: Option<String>) -> Result<()> {
    let restart = i.state.join("restart");
    loop {
        let _ = std::fs::remove_file(&restart);
        // Kurulum başarısız olursa eski sürüm yerinde kalır ve oyun yine açılır.
        let ready = async { let _l = i.lock(Duration::from_secs(15)).await?; install_ready(i, ev) };
        if let Err(e) = ready.await { ev(Event::Error { message: format!("{e:#}") }) }
        let mut game = launch(i, prog.clone())?.context("açılacak program belirtilmemiş (dalga.json: launch)")?;
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        let wait = tokio::task::spawn_blocking(move || { let _ = game.wait(); let _ = tx.send(()); });
        if let Err(e) = background(i, ev, async { let _ = rx.await; }).await {
            ev(Event::Error { message: format!("{e:#}") });
        }
        wait.await?;
        let ready = async { let _l = i.lock(Duration::from_secs(15)).await?; install_ready(i, ev) };
        if let Err(e) = ready.await { ev(Event::Error { message: format!("{e:#}") }) }
        if !restart.exists() { return Ok(()) }
    }
}

fn install_ready(i: &Install, ev: &Events) -> Result<()> {
    if let Some(m) = apply::apply(i)? {
        ev(Event::Applied { version: m.version });
    }
    Ok(())
}

async fn update(i: &Install, ev: &Events, patience: Option<u64>) -> Result<()> {
    let _lock = i.lock(Duration::from_secs(15)).await?;
    let c = Client::new(i.clone(), ev.clone()).await?;
    let work = async {
        loop {
            let have = c.complete();
            let r = c.checkin(Checkin { complete: have, ..Default::default() }).await?;
            if r.latest <= have {
                if i.ready().is_none() { ev(Event::UpToDate { version: r.version }) }
                return Ok(());
            }
            match c.download(r, patience.map(Duration::from_secs)).await? {
                Outcome::Superseded => continue,
                Outcome::Deferred => ev(Event::Deferred),
                _ => {}
            }
            return anyhow::Ok(());
        }
    };
    let res = work.await;
    c.close().await;
    // İndirme başarısız olsa bile önceden hazırlanmış bir sürüm varsa kurulur.
    install_ready(i, ev)?;
    res
}

async fn run(cli: Cli, ev: &Events) -> Result<()> {
    let dir = match cli.dir {
        Some(d) => d,
        None => std::env::current_exe()?.parent().context("program klasörü bulunamadı")?.to_path_buf(),
    };
    let i = Install::open(&dir)?;
    let (print, inst) = (ev.clone(), i.clone());
    let ev: Events = Arc::new(move |e: Event| { inst.write_status(&e); print(e) });
    let ev = &ev;
    match cli.cmd {
        Cmd::Play { launch: prog } => play(&i, ev, prog).await?,
        Cmd::Agent { parent_pid, apply_on_exit } => {
            let quit = async {
                match parent_pid {
                    Some(p) => tokio::select! { _ = wait_exit(p) => {}, _ = tokio::signal::ctrl_c() => {} },
                    None => { let _ = tokio::signal::ctrl_c().await; }
                }
            };
            background(&i, ev, quit).await?;
            if apply_on_exit {
                let _lock = i.lock(Duration::from_secs(15)).await?;
                install_ready(&i, ev)?;
            }
        }
        Cmd::Update { launch: prog, patience } => {
            // Güncelleme sorunu oyunu açmaya engel olmamalı.
            if let Err(e) = update(&i, ev, Some(patience)).await {
                ev(Event::Error { message: format!("{e:#}") });
            }
            launch(&i, prog)?;
        }
        Cmd::Apply { wait_pid, restart, launch: prog } => {
            if let Some(p) = wait_pid { wait_exit(p).await }
            let done = async {
                let _lock = i.lock(Duration::from_secs(90)).await?;
                install_ready(&i, ev)
            }.await;
            if restart || prog.is_some() { launch(&i, prog)?; }
            done?;
        }
        Cmd::Repair => {
            {
                let _lock = i.lock(Duration::from_secs(15)).await?;
                apply::recover(&i)?;
                let files = i.damaged();
                if files.is_empty() {
                    if let Some((_, m)) = i.installed() {
                        ev(Event::UpToDate { version: m.version });
                        return Ok(());
                    }
                }
                ev(Event::Damaged { files });
                // Kurulu kaydı silinince bütün dosyalar yeniden denetlenir ve yalnızca bozuk parçalar iner.
                let _ = std::fs::remove_file(i.state.join("installed.json"));
            }
            update(&i, ev, None).await?;
        }
        Cmd::Share { action, limit } => {
            let mut s = i.settings();
            match action {
                Share::On => (s.share, s.notice_seen) = (true, true),
                Share::Off => (s.share, s.notice_seen) = (false, true),
                Share::Ack => s.notice_seen = true,
                Share::Status => {}
            }
            if limit.is_some() { s.upload_kib = limit }
            if action != Share::Status || limit.is_some() { i.save_settings(&s)? }
            println!("{}", serde_json::to_string(&s)?);
        }
    }
    Ok(())
}

#[tokio::main]
async fn main() {
    let ev: Events = Arc::new(|e| {
        use std::io::Write;
        // Oyun kapandıysa boru da kapanmıştır; yazma hatası önemsizdir.
        let _ = writeln!(std::io::stdout(), "{}", serde_json::to_string(&e).unwrap_or_default());
    });
    if let Err(e) = run(Cli::parse(), &ev).await {
        ev(Event::Error { message: format!("{e:#}") });
        std::process::exit(1);
    }
}
