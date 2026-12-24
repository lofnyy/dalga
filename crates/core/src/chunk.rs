//! İçeriğe göre parçalama. Dosyanın ortasına veri eklense bile sonraki parçalar
//! aynı kaldığı için güncellemede yalnızca gerçekten değişen kısım iner.
use crate::ChunkRef;
use anyhow::Result;
use fastcdc::v2020::StreamCDC;
use std::{fs::File, io::BufReader, path::Path};

pub const MIN: usize = 128 * 1024;
pub const AVG: usize = 512 * 1024;
pub const MAX: usize = 2 * 1024 * 1024;

pub fn hash(data: &[u8]) -> String {
    blake3::hash(data).to_hex().to_string()
}

/// Dosyayı parçalar; her parçayı `f` ile çağırana verir.
pub fn split_file(path: &Path, mut f: impl FnMut(&ChunkRef, &[u8]) -> Result<()>) -> Result<Vec<ChunkRef>> {
    let mut out = Vec::new();
    for c in StreamCDC::new(BufReader::new(File::open(path)?), MIN, AVG, MAX) {
        let c = c.map_err(std::io::Error::from)?;
        let r = ChunkRef { hash: hash(&c.data), len: c.data.len() as u32 };
        f(&r, &c.data)?;
        out.push(r);
    }
    Ok(out)
}
