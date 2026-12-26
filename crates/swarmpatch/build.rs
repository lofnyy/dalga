/// C programs that link to the library should look for it next to themselves, not where it was built.
fn main() {
    let arg = match (&*var("CARGO_CFG_TARGET_VENDOR"), &*var("CARGO_CFG_TARGET_OS")) {
        ("apple", _) => "-Wl,-install_name,@rpath/libswarmpatch.dylib",
        (_, "linux") => "-Wl,-soname,libswarmpatch.so",
        _ => return,
    };
    println!("cargo:rustc-cdylib-link-arg={arg}");
    println!("cargo:rerun-if-changed=build.rs");
}

fn var(k: &str) -> String { std::env::var(k).unwrap_or_default() }
