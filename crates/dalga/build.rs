/// Kütüphaneye bağlanan C programları onu derlendiği yerde değil, kendi yanlarında arasın.
fn main() {
    let arg = match (&*var("CARGO_CFG_TARGET_VENDOR"), &*var("CARGO_CFG_TARGET_OS")) {
        ("apple", _) => "-Wl,-install_name,@rpath/libdalga.dylib",
        (_, "linux") => "-Wl,-soname,libdalga.so",
        _ => return,
    };
    println!("cargo:rustc-cdylib-link-arg={arg}");
    println!("cargo:rerun-if-changed=build.rs");
}

fn var(k: &str) -> String { std::env::var(k).unwrap_or_default() }
