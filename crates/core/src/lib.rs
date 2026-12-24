//! Sunucu ve istemcinin ortak kullandığı türler: imzalı manifest, parçalama, istek imzası.
pub mod api;
pub mod auth;
pub mod chunk;
pub mod manifest;

pub use manifest::{ChunkRef, FileEntry, Manifest, SignedManifest};

pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).expect("işletim sistemi rastgele sayı üretemedi");
    b
}

pub fn valid_app_name(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' || c == b'_')
}

pub fn valid_hash(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
