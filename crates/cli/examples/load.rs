//! Load test: how long a check-in takes with N peers online.  cargo run --release --example load -- 20000
use swarmpatch_core::api::Checkin;
use swarmpatch_cli::{db::Release, Db, Policy};
use std::time::Instant;

fn main() {
    let n: usize = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(20_000);
    let f = std::env::temp_dir().join(format!("swarmpatch-load-{}.db", std::process::id()));
    let mut d = Db::open(&f).unwrap();
    let p = Policy::default();
    let rel = |sequence| Release { sequence, critical: false, total_size: 1 << 30 };
    let ids: Vec<String> = (0..n).map(|i| swarmpatch_core::Sha::of(&i.to_le_bytes()).to_string()).collect();
    let t = swarmpatch_core::now();
    let req = |complete, permille| Checkin {
        complete, partial: 2, partial_permille: permille, sharing: true, want: 8,
        addrs: vec!["85.1.2.3:4000".parse().unwrap(), "192.168.1.5:4000".parse().unwrap()], ..Default::default()
    };
    let mut run = |what: &str, ids: &[String], now, seq, r: Checkin| {
        let mut v: Vec<f64> = ids.iter().map(|id| {
            let s = Instant::now();
            d.checkin(&p, now, "a", &rel(seq), id, &r).unwrap();
            s.elapsed().as_secs_f64() * 1000.0
        }).collect();
        v.sort_by(f64::total_cmp);
        println!("{what:<24} median {:.3} ms  99% {:.3} ms  {:.0} per second", v[v.len() / 2], v[v.len() * 99 / 100],
            1000.0 * v.len() as f64 / v.iter().sum::<f64>());
    };
    println!("{n} peers");
    let some = &ids[..n.min(1500)];
    run("first contact", &ids, t, 1, req(1, 0));
    run("idle check-in", some, t + 60, 1, req(1, 0));
    run("new version, waiting", some, t + 61, 2, req(1, 0));
    run("everyone downloading", &ids[..n.min(8000)], t + 62, 2, req(1, 300));
    run("during the download", some, t + 63, 2, req(1, 500));
    drop(d);
    for e in ["", "-wal", "-shm"] { let _ = std::fs::remove_file(format!("{}{e}", f.display())); }
}
