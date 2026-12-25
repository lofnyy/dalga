//! Dalga'nın bir Rust programında en kısa kullanımı.
use std::{io::BufRead, thread::sleep, time::Duration};

fn main() {
    // Bu üç değer kendi yayınınızdan gelir: dalga-yayinci anahtar / sunucu / yayinla
    if let Err(neden) = dalga::baslat("oyunum", "http://127.0.0.1:8787", "AÇIK ANAHTAR", None) {
        eprintln!("güncelleme kapalı: {neden}");
    }
    if let Some(metin) = dalga::bildirim() { println!("{metin}"); }

    std::thread::spawn(|| loop {
        let d = dalga::durum();
        println!("{} {}/{} bayt {}", d.durum, d.inen, d.toplam, d.hata);
        if d.durum == "hazir" { println!("Yeni sürüm {} hazır; kapatınca kurulacak.", d.yeni_surum); return }
        sleep(Duration::from_secs(2));
    });
    println!("Programınız burada çalışıyor. Kapatmak için Enter'a basın.");
    let _ = std::io::stdin().lock().lines().next();
    dalga::kapat();
}
