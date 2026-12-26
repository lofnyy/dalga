use crate::Sha;
use anyhow::{bail, ensure, Context, Result};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

const DOMAIN: &[u8] = b"swarmpatch-manifest-v2\n";
/// The library's working folder.
pub const STATE_DIR: &str = ".swarmpatch";
/// The signed manifest of the version in a folder. Publishing puts it into the build folder; every update replaces it.
pub const MARKER: &str = "swarmpatch.version";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChunkRef {
    pub hash: Sha,
    pub len: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    /// Path relative to the installation folder, separated by `/`.
    pub path: String,
    pub size: u64,
    /// Hash of the whole file; the last check before installing.
    pub sha256: Sha,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub exec: bool,
    /// A file the user may change: if it exists, it is neither overwritten nor deleted.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep: bool,
    pub chunks: Vec<ChunkRef>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    pub format: u32,
    pub app: String,
    pub version: String,
    /// Grows with every release. The library never goes back to a smaller number.
    pub sequence: u64,
    #[serde(default)]
    pub critical: bool,
    #[serde(default)]
    pub notes: String,
    pub created: u64,
    pub files: Vec<FileEntry>,
}

/// The signature covers the bytes of the `manifest` text; the JSON is never re-encoded.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignedManifest {
    pub manifest: String,
    pub signature: String,
}

impl SignedManifest {
    pub fn sign(m: &Manifest, key: &SigningKey) -> Result<Self> {
        m.validate()?;
        let raw = serde_json::to_string(m)?;
        let signature = hex::encode(key.sign(&[DOMAIN, raw.as_bytes()].concat()).to_bytes());
        Ok(Self { manifest: raw, signature })
    }

    /// Verifies the signature, and only then reads the contents.
    pub fn verify(&self, public_key_hex: &str, app: &str) -> Result<Manifest> {
        let key = Sha::parse(public_key_hex).context("the public key must be 64 hex digits")?.0;
        let sig: [u8; 64] = hex::decode(&self.signature).ok().and_then(|v| v.try_into().ok()).context("the signature is malformed")?;
        VerifyingKey::from_bytes(&key)
            .ok()
            .context("the public key is invalid")?
            .verify_strict(&[DOMAIN, self.manifest.as_bytes()].concat(), &Signature::from_bytes(&sig))
            .ok()
            .context("the manifest's signature is invalid")?;
        let m: Manifest = serde_json::from_slice(self.manifest.as_bytes())?;
        ensure!(m.app == app, "the manifest belongs to a different app: {}", m.app);
        m.validate()?;
        Ok(m)
    }

    pub fn digest(&self) -> Sha {
        Sha::of(self.manifest.as_bytes())
    }
}

impl Manifest {
    pub fn total_size(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }

    /// Order of the bitfield that peers exchange: a sorted list of chunks without duplicates.
    pub fn unique_chunks(&self) -> Vec<ChunkRef> {
        let mut v: Vec<_> = self.files.iter().flat_map(|f| f.chunks.iter().copied()).collect();
        v.sort_by_key(|c| c.hash);
        v.dedup_by_key(|c| c.hash);
        v
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(self.format == 2, "unknown manifest format: {}", self.format);
        ensure!(crate::valid_app_name(&self.app), "invalid app name");
        ensure!(self.sequence > 0, "sequence must be 1 or greater");
        let mut seen = HashSet::new();
        let mut dirs = HashSet::new();
        for f in &self.files {
            check_path(&f.path)?;
            let low = f.path.to_lowercase();
            for (i, _) in low.match_indices('/') {
                dirs.insert(low[..i].to_string());
            }
            ensure!(seen.insert(low), "the same path appears twice: {}", f.path);
            let mut sum = 0u64;
            for c in &f.chunks {
                ensure!(c.len > 0 && c.len as usize <= crate::CHUNK_MAX, "invalid chunk size");
                sum += c.len as u64;
            }
            ensure!(sum == f.size, "the chunks don't add up to the size of the file: {}", f.path);
        }
        if let Some(p) = seen.intersection(&dirs).next() {
            bail!("the path is both a file and a folder: {p}");
        }
        Ok(())
    }
}

/// Rejects paths that could leave the installation folder or cause trouble on Windows.
pub fn check_path(p: &str) -> Result<()> {
    ensure!(!p.is_empty() && p.len() <= 1024, "invalid path length");
    for (i, part) in p.split('/').enumerate() {
        let bad = part.is_empty()
            || part == "."
            || part == ".."
            || part.ends_with('.')
            || part.ends_with(' ')
            || part.chars().any(|c| c.is_control() || r#"\:*?"<>|"#.contains(c));
        let stem = part.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
        let numbered = |pre: &str| {
            stem.strip_prefix(pre)
                .is_some_and(|n| n.chars().count() == 1 && "123456789¹²³".contains(n))
        };
        let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
            || numbered("COM")
            || numbered("LPT");
        // "~" stops a short (8.3) name from reaching the .swarmpatch folder.
        let reserved = i == 0
            && (part.eq_ignore_ascii_case(STATE_DIR) || part.eq_ignore_ascii_case(MARKER) || part.to_ascii_uppercase().starts_with("SWARMP~"));
        ensure!(!bad && !device && !reserved, "path not allowed: {p}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Manifest {
        Manifest {
            format: 2, app: "game".into(), version: "1.0".into(), sequence: 1, critical: false,
            notes: String::new(), created: 0,
            files: vec![FileEntry {
                path: "data/a.bin".into(), size: 3, sha256: Sha::of(b"abc"), exec: false, keep: false,
                chunks: vec![ChunkRef { hash: Sha::of(b"abc"), len: 3 }],
            }],
        }
    }

    #[test]
    fn hash_is_really_sha256() {
        // The example in FIPS 180-2.
        let want = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(Sha::of(b"abc").to_string(), want);
        let p = std::env::temp_dir().join(format!("swarmpatch-sha-{}", std::process::id()));
        std::fs::write(&p, b"abc").unwrap();
        assert_eq!(Sha::of_file(&p).unwrap().to_string(), want);
        std::fs::remove_file(p).unwrap();
        assert!(Sha::parse(want).is_some() && Sha::parse(&want.to_uppercase()).is_none() && Sha::parse("ab").is_none());
    }

    #[test]
    fn signature() {
        let k = SigningKey::from_bytes(&[7; 32]);
        let pk = hex::encode(k.verifying_key().to_bytes());
        let mut s = SignedManifest::sign(&sample(), &k).unwrap();
        assert!(s.verify(&pk, "game").is_ok());
        assert!(s.verify(&pk, "other").is_err());
        let other = hex::encode(SigningKey::from_bytes(&[8; 32]).verifying_key().to_bytes());
        assert!(s.verify(&other, "game").is_err());
        s.manifest = s.manifest.replace("1.0", "6.6");
        assert!(s.verify(&pk, "game").is_err());
    }

    #[test]
    fn dangerous_paths() {
        for p in ["../a", "a/../b", "/etc/x", "C:/x", "a\\b", ".swarmpatch/x", ".SWARMPATCH/x", "SWARMP~1/x", "SwarmPatch.version",
                  "a//b", "nul", "x/COM1.txt", "a.", "b /c", "", "a:ads"] {
            assert!(check_path(p).is_err(), "{p} was accepted");
        }
        for p in ["game.exe", "Game_Data/level0", "a/.hidden", "Ünïcode/名前.txt", "common.dll", "b/.swarmpatch", "swarmpatch.dll"] {
            assert!(check_path(p).is_ok(), "{p} was rejected");
        }
    }

    #[test]
    fn conflicting_paths() {
        let mut m = sample();
        let mut f = m.files[0].clone();
        f.path = "DATA/A.BIN".into();
        m.files.push(f);
        assert!(m.validate().is_err());
        m.files[1].path = "data".into();
        assert!(m.validate().is_err());
        m.files[1].path = "c".into();
        assert!(m.validate().is_ok());
        m.files[1].size = 4;
        assert!(m.validate().is_err());
    }
}
