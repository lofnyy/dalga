//! Elimizdeki parçaların diskte nerede durduğunu bilen dizin.
use crate::sync::Mutex;
use dalga_core::{ChunkRef, Manifest, Sha};
use std::{collections::HashMap, fs::File, io::{Read, Seek, SeekFrom}, path::{Path, PathBuf}, sync::Arc};

type Place = (Arc<PathBuf>, u64, u32);

#[derive(Default)]
pub struct Store {
    places: Mutex<HashMap<Sha, Place>>,
    /// Sürüm listesinin özeti → sıralı parça listesi (bit haritası için).
    swarms: Mutex<HashMap<Sha, Arc<Vec<Sha>>>>,
}

impl Store {
    pub fn add(&self, hash: Sha, path: &Arc<PathBuf>, offset: u64, len: u32) {
        self.places.lock().insert(hash, (path.clone(), offset, len));
    }

    /// Dosyanın bütün parçalarını, içeriğin listeyle aynı olduğu varsayımıyla ekler.
    /// Varsayım yanlışsa `read` fark eder.
    pub fn add_file(&self, path: PathBuf, chunks: &[ChunkRef]) {
        let path = Arc::new(path);
        let mut off = 0;
        for c in chunks {
            self.add(c.hash, &path, off, c.len);
            off += c.len as u64;
        }
    }

    pub fn add_swarm(&self, digest: Sha, m: &Manifest) {
        let list = m.unique_chunks().into_iter().map(|c| c.hash).collect();
        self.swarms.lock().insert(digest, Arc::new(list));
    }

    pub fn swarm(&self, digest: &Sha) -> Option<Arc<Vec<Sha>>> {
        self.swarms.lock().get(digest).cloned()
    }

    /// Okuduğunun SHA-256'sını denetler: bozuk ya da değişmiş veri ne kullanılır ne paylaşılır.
    pub fn read(&self, hash: &Sha) -> Option<Vec<u8>> {
        let place = self.places.lock().get(hash).cloned()?;
        let data = read_at(&place.0, place.1, place.2).filter(|d| Sha::of(d) == *hash);
        if data.is_none() {
            let mut w = self.places.lock();
            if w.get(hash) == Some(&place) {
                w.remove(hash);
            }
        }
        data
    }

    pub fn bitfield(&self, list: &[Sha]) -> Vec<u8> {
        let places = self.places.lock();
        let mut bits = vec![0u8; list.len().div_ceil(8)];
        for (i, h) in list.iter().enumerate() {
            if places.contains_key(h) {
                bits[i / 8] |= 1 << (i % 8);
            }
        }
        bits
    }
}

pub fn read_at(path: &Path, offset: u64, len: u32) -> Option<Vec<u8>> {
    let mut f = File::open(path).ok()?;
    f.seek(SeekFrom::Start(offset)).ok()?;
    let mut v = vec![0; len as usize];
    f.read_exact(&mut v).ok()?;
    Some(v)
}
