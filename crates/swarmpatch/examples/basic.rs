//! The shortest way to use SwarmPatch in a Rust program.
use std::{io::BufRead, thread::sleep, time::Duration};

fn main() {
    // You get these three values when you publish: swarmpatch-cli keygen / publish / serve
    if let Err(why) = swarmpatch::start("my-app", "http://127.0.0.1:8787", "PUBLIC_KEY", None) {
        eprintln!("updates are off: {why}");
    }
    if let Some(text) = swarmpatch::notice() { println!("{text}"); }

    std::thread::spawn(|| loop {
        let s = swarmpatch::status();
        println!("{} {}/{} bytes {}", s.state, s.downloaded, s.total, s.error);
        if s.state == "ready" { println!("Version {} is ready; it is installed when you close the program.", s.new_version); return }
        sleep(Duration::from_secs(2));
    });
    println!("Your program runs here. Press Enter to close it.");
    let _ = std::io::stdin().lock().lines().next();
    swarmpatch::stop();
}
