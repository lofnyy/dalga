//! Gömülen kütüphane ile yayıncı uygulamasının ortak türleri.
pub mod api;
pub mod manifest;
pub mod stun;

pub use manifest::{ChunkRef, FileEntry, Manifest, SignedManifest};

use serde::{de::Error, Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};
use std::fmt;

/// Bir parçanın en büyük boyu.
pub const CHUNK_MAX: usize = 2 * 1024 * 1024;

/// SHA-256 özeti. JSON'da 64 haneli küçük harfli hex olarak durur.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Sha(pub [u8; 32]);

impl Sha {
    pub fn of(data: &[u8]) -> Self {
        Self(Sha256::digest(data).into())
    }

    /// Dosyanın tamamı; belleğe bütünüyle alınmadan okunur.
    pub fn of_file(path: &std::path::Path) -> std::io::Result<Self> {
        let (mut f, mut h, mut buf) = (std::fs::File::open(path)?, Sha256::new(), vec![0u8; 256 * 1024]);
        loop {
            match std::io::Read::read(&mut f, &mut buf)? {
                0 => return Ok(Self(h.finalize().into())),
                n => h.update(&buf[..n]),
            }
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        // Aynı özetin büyük harfli yazımı ayrı bir değer sayılmasın.
        let ok = s.len() == 64 && s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c));
        ok.then(|| hex::decode(s).ok()?.try_into().ok().map(Self)).flatten()
    }
}

impl fmt::Display for Sha {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&hex::encode(self.0))
    }
}

impl fmt::Debug for Sha {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl Serialize for Sha {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Sha {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = std::borrow::Cow::<str>::deserialize(d)?;
        Self::parse(&s).ok_or_else(|| D::Error::custom("geçersiz SHA-256"))
    }
}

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

pub fn random_below(n: usize) -> usize {
    u64::from_le_bytes(random_bytes()) as usize % n.max(1)
}

pub fn valid_app_name(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' || c == b'_')
}
