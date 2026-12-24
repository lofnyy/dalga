use anyhow::{bail, ensure, Context, Result};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

const DOMAIN: &[u8] = b"dalga-manifest-v1\n";
pub const STATE_DIR: &str = ".dalga";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChunkRef {
    pub hash: String,
    pub len: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    /// `/` ile ayrılmış, kurulum klasörüne göreli yol.
    pub path: String,
    pub size: u64,
    #[serde(default)]
    pub exec: bool,
    pub chunks: Vec<ChunkRef>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    pub format: u32,
    pub app: String,
    pub version: String,
    /// Her yayında artar. İstemci daha küçük numaraya asla dönmez.
    pub sequence: u64,
    #[serde(default)]
    pub critical: bool,
    #[serde(default)]
    pub notes: String,
    pub created: u64,
    pub files: Vec<FileEntry>,
}

/// İmza, `manifest` metninin baytları üzerinedir; JSON yeniden yazılmaz.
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

    /// İmzayı doğrular ve ancak ondan sonra içeriği okur.
    pub fn verify(&self, public_key_hex: &str, app: &str) -> Result<Manifest> {
        let key: [u8; 32] = hex::decode(public_key_hex)
            .ok()
            .and_then(|v| v.try_into().ok())
            .context("public_key 64 haneli hex olmalı")?;
        let sig: [u8; 64] = hex::decode(&self.signature)
            .ok()
            .and_then(|v| v.try_into().ok())
            .context("imza biçimi bozuk")?;
        VerifyingKey::from_bytes(&key)?
            .verify_strict(&[DOMAIN, self.manifest.as_bytes()].concat(), &Signature::from_bytes(&sig))
            .context("manifest imzası geçersiz")?;
        let m: Manifest = serde_json::from_str(&self.manifest)?;
        ensure!(m.app == app, "manifest başka bir uygulamaya ait: {}", m.app);
        m.validate()?;
        Ok(m)
    }

    pub fn digest(&self) -> [u8; 32] {
        *blake3::hash(self.manifest.as_bytes()).as_bytes()
    }
}

impl Manifest {
    pub fn total_size(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }

    /// Eşler arası bit haritasının sırası: tekrarsız ve sıralı parça listesi.
    pub fn unique_chunks(&self) -> Vec<ChunkRef> {
        let mut v: Vec<_> = self.files.iter().flat_map(|f| f.chunks.iter().cloned()).collect();
        v.sort_by(|a, b| a.hash.cmp(&b.hash));
        v.dedup_by(|a, b| a.hash == b.hash);
        v
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(self.format == 1, "bilinmeyen manifest biçimi: {}", self.format);
        ensure!(crate::valid_app_name(&self.app), "geçersiz uygulama adı");
        ensure!(self.sequence > 0, "sequence 1 veya daha büyük olmalı");
        let mut seen = HashSet::new();
        let mut dirs = HashSet::new();
        for f in &self.files {
            check_path(&f.path)?;
            let low = f.path.to_lowercase();
            for (i, _) in low.match_indices('/') {
                dirs.insert(low[..i].to_string());
            }
            ensure!(seen.insert(low), "aynı yol iki kez geçiyor: {}", f.path);
            let mut sum = 0u64;
            for c in &f.chunks {
                ensure!(crate::valid_hash(&c.hash), "geçersiz parça özeti");
                ensure!(c.len > 0 && c.len as usize <= crate::chunk::MAX, "geçersiz parça boyu");
                sum += c.len as u64;
            }
            ensure!(sum == f.size, "parça toplamı dosya boyuna eşit değil: {}", f.path);
        }
        if let Some(p) = seen.intersection(&dirs).next() {
            bail!("yol hem dosya hem klasör: {p}");
        }
        Ok(())
    }
}

/// Kurulum klasörünün dışına çıkabilecek veya Windows'ta sorun çıkaracak yolları reddeder.
pub fn check_path(p: &str) -> Result<()> {
    ensure!(!p.is_empty() && p.len() <= 1024, "geçersiz yol uzunluğu");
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
        // "~" kısa ad (8.3) hilesiyle .dalga klasörüne ulaşmayı engeller.
        let reserved = i == 0 && (part.eq_ignore_ascii_case(STATE_DIR) || part.to_ascii_uppercase().starts_with("DALGA~"));
        ensure!(!bad && !device && !reserved, "izin verilmeyen yol: {p}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Manifest {
        Manifest {
            format: 1, app: "oyun".into(), version: "1.0".into(), sequence: 1, critical: false,
            notes: String::new(), created: 0,
            files: vec![FileEntry {
                path: "veri/a.bin".into(), size: 3, exec: false,
                chunks: vec![ChunkRef { hash: crate::chunk::hash(b"abc"), len: 3 }],
            }],
        }
    }

    #[test]
    fn imza() {
        let k = SigningKey::from_bytes(&[7; 32]);
        let pk = hex::encode(k.verifying_key().to_bytes());
        let mut s = SignedManifest::sign(&sample(), &k).unwrap();
        assert!(s.verify(&pk, "oyun").is_ok());
        assert!(s.verify(&pk, "baska").is_err());
        let other = hex::encode(SigningKey::from_bytes(&[8; 32]).verifying_key().to_bytes());
        assert!(s.verify(&other, "oyun").is_err());
        s.manifest = s.manifest.replace("1.0", "6.6");
        assert!(s.verify(&pk, "oyun").is_err());
    }

    #[test]
    fn tehlikeli_yollar() {
        for p in ["../a", "a/../b", "/etc/x", "C:/x", "a\\b", ".dalga/x", ".DALGA/x", "DALGA~1/x",
                  "a//b", "nul", "x/COM1.txt", "a.", "b /c", "", "a:ads"] {
            assert!(check_path(p).is_err(), "{p} kabul edildi");
        }
        for p in ["oyun.exe", "Oyun_Data/level0", "a/.gizli", "Türkçe ad/ş.txt", "common.dll", "b/.dalga"] {
            assert!(check_path(p).is_ok(), "{p} reddedildi");
        }
    }

    #[test]
    fn cakisan_yollar() {
        let mut m = sample();
        let mut f = m.files[0].clone();
        f.path = "VERI/A.BIN".into();
        m.files.push(f);
        assert!(m.validate().is_err());
        m.files[1].path = "veri".into();
        assert!(m.validate().is_err());
        m.files[1].path = "c".into();
        assert!(m.validate().is_ok());
        m.files[1].size = 4;
        assert!(m.validate().is_err());
    }

    #[test]
    fn araya_ekleme_az_parca_degistirir() {
        let d = tempfile::tempdir().unwrap();
        let mut x = 1u64;
        let mut data: Vec<u8> = (0..12_000_000)
            .map(|_| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; x as u8 })
            .collect();
        let p = d.path().join("a");
        std::fs::write(&p, &data).unwrap();
        let old = crate::chunk::split_file(&p, |_, _| Ok(())).unwrap();
        data.splice(5_000_000..5_000_000, *b"yeni veri");
        std::fs::write(&p, &data).unwrap();
        let new = crate::chunk::split_file(&p, |_, _| Ok(())).unwrap();
        let old: HashSet<_> = old.into_iter().map(|c| c.hash).collect();
        let changed = new.iter().filter(|c| !old.contains(&c.hash)).count();
        assert!(changed <= 3, "{changed}/{} parça değişti", new.len());
    }
}
