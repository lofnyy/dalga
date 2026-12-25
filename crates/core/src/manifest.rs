use crate::Sha;
use anyhow::{bail, ensure, Context, Result};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

const DOMAIN: &[u8] = b"dalga-manifest-v2\n";
/// Kütüphanenin çalışma klasörü.
pub const STATE_DIR: &str = ".dalga";
/// Klasördeki sürümün imzalı listesi. Yayınlarken derleme klasörüne konur, güncellemede yenilenir.
pub const MARKER: &str = "dalga.surum";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChunkRef {
    pub hash: Sha,
    pub len: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    /// `/` ile ayrılmış, kurulum klasörüne göreli yol.
    pub path: String,
    pub size: u64,
    /// Dosyanın tamamının özeti; kurmadan önceki son kontrol.
    pub sha256: Sha,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub exec: bool,
    /// Kullanıcının değiştirebileceği dosya: varsa ne üzerine yazılır ne silinir.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep: bool,
    pub chunks: Vec<ChunkRef>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    pub format: u32,
    pub app: String,
    pub version: String,
    /// Her yayında artar. Kütüphane daha küçük numaraya asla dönmez.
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
        let key = Sha::parse(public_key_hex).context("açık anahtar 64 haneli hex olmalı")?.0;
        let sig: [u8; 64] = hex::decode(&self.signature).ok().and_then(|v| v.try_into().ok()).context("imza biçimi bozuk")?;
        VerifyingKey::from_bytes(&key)
            .ok()
            .context("açık anahtar geçersiz")?
            .verify_strict(&[DOMAIN, self.manifest.as_bytes()].concat(), &Signature::from_bytes(&sig))
            .ok()
            .context("sürüm listesinin imzası geçersiz")?;
        let m: Manifest = serde_json::from_slice(self.manifest.as_bytes())?;
        ensure!(m.app == app, "sürüm listesi başka bir uygulamaya ait: {}", m.app);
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

    /// Eşler arası bit haritasının sırası: tekrarsız ve sıralı parça listesi.
    pub fn unique_chunks(&self) -> Vec<ChunkRef> {
        let mut v: Vec<_> = self.files.iter().flat_map(|f| f.chunks.iter().copied()).collect();
        v.sort_by_key(|c| c.hash);
        v.dedup_by_key(|c| c.hash);
        v
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(self.format == 2, "bilinmeyen sürüm listesi biçimi: {}", self.format);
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
                ensure!(c.len > 0 && c.len as usize <= crate::CHUNK_MAX, "geçersiz parça boyu");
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
        let reserved = i == 0
            && (part.eq_ignore_ascii_case(STATE_DIR) || part.eq_ignore_ascii_case(MARKER) || part.to_ascii_uppercase().starts_with("DALGA~"));
        ensure!(!bad && !device && !reserved, "izin verilmeyen yol: {p}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Manifest {
        Manifest {
            format: 2, app: "oyun".into(), version: "1.0".into(), sequence: 1, critical: false,
            notes: String::new(), created: 0,
            files: vec![FileEntry {
                path: "veri/a.bin".into(), size: 3, sha256: Sha::of(b"abc"), exec: false, keep: false,
                chunks: vec![ChunkRef { hash: Sha::of(b"abc"), len: 3 }],
            }],
        }
    }

    #[test]
    fn ozet_gercekten_sha256() {
        // FIPS 180-2'deki örnek.
        let want = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(Sha::of(b"abc").to_string(), want);
        let p = std::env::temp_dir().join(format!("dalga-sha-{}", std::process::id()));
        std::fs::write(&p, b"abc").unwrap();
        assert_eq!(Sha::of_file(&p).unwrap().to_string(), want);
        std::fs::remove_file(p).unwrap();
        assert!(Sha::parse(want).is_some() && Sha::parse(&want.to_uppercase()).is_none() && Sha::parse("ab").is_none());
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
        for p in ["../a", "a/../b", "/etc/x", "C:/x", "a\\b", ".dalga/x", ".DALGA/x", "DALGA~1/x", "Dalga.surum",
                  "a//b", "nul", "x/COM1.txt", "a.", "b /c", "", "a:ads"] {
            assert!(check_path(p).is_err(), "{p} kabul edildi");
        }
        for p in ["oyun.exe", "Oyun_Data/level0", "a/.gizli", "Türkçe ad/ş.txt", "common.dll", "b/.dalga", "dalga.dll"] {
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
}
