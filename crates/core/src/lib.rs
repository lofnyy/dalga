//! Types shared by the embedded library and the publisher's tool.
pub mod api;
pub mod manifest;
pub mod stun;

pub use manifest::{ChunkRef, FileEntry, Manifest, SignedManifest};

use serde::{de::Error, Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};
use std::fmt;

/// Largest size of a chunk.
pub const CHUNK_MAX: usize = 2 * 1024 * 1024;

/// A SHA-256 hash. In JSON it is 64 lowercase hex digits.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Sha(pub [u8; 32]);

impl Sha {
    pub fn of(data: &[u8]) -> Self {
        Self(Sha256::digest(data).into())
    }

    /// Hash of a whole file, read without loading all of it into memory.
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
        // The same hash written in upper case must not count as a different value.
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
        Self::parse(&s).ok_or_else(|| D::Error::custom("invalid SHA-256"))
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
    getrandom::fill(&mut b).expect("the operating system couldn't provide random numbers");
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
