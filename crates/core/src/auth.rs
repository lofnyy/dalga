//! İstemci, eş kimliğinin anahtarıyla her isteği imzalar. Böylece kimse bir
//! başkasının adına çevrimiçi süre ya da paylaşım puanı bildiremez.
use ed25519_dalek::{Signature, VerifyingKey};

pub const H_PEER: &str = "x-dalga-peer";
pub const H_TIME: &str = "x-dalga-time";
pub const H_SIG: &str = "x-dalga-sig";
pub const H_TICKET: &str = "x-dalga-ticket";
pub const MAX_SKEW: u64 = 300;

pub fn message(method: &str, path: &str, time: u64, body: &[u8]) -> Vec<u8> {
    format!("dalga-request-v1\n{method}\n{path}\n{time}\n{}", blake3::hash(body).to_hex()).into_bytes()
}

pub fn verify(peer_hex: &str, sig_hex: &str, msg: &[u8]) -> bool {
    let parse = || -> Option<bool> {
        let k: [u8; 32] = hex::decode(peer_hex).ok()?.try_into().ok()?;
        let s: [u8; 64] = hex::decode(sig_hex).ok()?.try_into().ok()?;
        Some(VerifyingKey::from_bytes(&k).ok()?.verify_strict(msg, &Signature::from_bytes(&s)).is_ok())
    };
    // Aynı anahtarın büyük harfli yazımı ayrı bir eş sayılmasın.
    crate::valid_hash(peer_hex) && parse().unwrap_or(false)
}
