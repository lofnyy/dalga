//! Elimizdeki parçaların diskte nerede durduğunu bilen dizin.
use dalga_core::{chunk, Manifest};
use std::{collections::HashMap, fs::File, io::{Read, Seek, SeekFrom}, path::{Path, PathBuf}, sync::{Arc, RwLock}};

type Place = (Arc<PathBuf>, u64, u32);

#[derive(Default)]
pub struct Store {
    places: RwLock<HashMap<String, Place>>,
    /// manifest özeti → sıralı parça listesi (bit haritası için).
    swarms: RwLock<HashMap<[u8; 32], Arc<Vec<String>>>>,
}

impl Store {
    pub fn add(&self, hash: &str, path: &Arc<PathBuf>, offset: u64, len: u32) {
        self.places.write().unwrap().insert(hash.into(), (path.clone(), offset, len));
    }

    /// Dosyanın bütün parçalarını, içeriğin manifestle aynı olduğu varsayımıyla ekler.
    pub fn add_file(&self, path: PathBuf, chunks: &[dalga_core::ChunkRef]) {
        let path = Arc::new(path);
        let mut off = 0;
        for c in chunks {
            self.add(&c.hash, &path, off, c.len);
            off += c.len as u64;
        }
    }

    pub fn add_swarm(&self, digest: [u8; 32], m: &Manifest) {
        let list = m.unique_chunks().into_iter().map(|c| c.hash).collect();
        self.swarms.write().unwrap().insert(digest, Arc::new(list));
    }

    /// Okuduğunu doğrular: bozuk ya da değişmiş veri ne kullanılır ne de paylaşılır.
    pub fn read(&self, hash: &str) -> Option<Vec<u8>> {
        let place = self.places.read().unwrap().get(hash).cloned()?;
        let data = read_at(&place.0, place.1, place.2).filter(|d| chunk::hash(d) == hash);
        if data.is_none() {
            let mut w = self.places.write().unwrap();
            if w.get(hash) == Some(&place) {
                w.remove(hash);
            }
        }
        data
    }

    pub fn bitfield(&self, digest: &[u8; 32]) -> Option<Vec<u8>> {
        let list = self.swarms.read().unwrap().get(digest).cloned()?;
        let places = self.places.read().unwrap();
        let mut bits = vec![0u8; list.len().div_ceil(8)];
        for (i, h) in list.iter().enumerate() {
            if places.contains_key(h) {
                bits[i / 8] |= 1 << (i % 8);
            }
        }
        Some(bits)
    }
}

pub fn read_at(path: &Path, offset: u64, len: u32) -> Option<Vec<u8>> {
    let mut f = File::open(path).ok()?;
    f.seek(SeekFrom::Start(offset)).ok()?;
    let mut v = vec![0; len as usize];
    f.read_exact(&mut v).ok()?;
    Some(v)
}
