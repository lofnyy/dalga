//! HTTP messages between the library and the server.
use crate::Sha;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, net::{IpAddr, SocketAddr}};

/// Every installation's own secret key. Only the server ever sees it; peers see its hash, which is the ID.
/// This way nobody can collect points in someone else's name.
pub const H_SECRET: &str = "x-swarmpatch-secret";
pub const H_TICKET: &str = "x-swarmpatch-ticket";
pub const MAX_ADDRS: usize = 6;

pub fn peer_id(secret_hex: &str) -> Option<String> {
    let s = Sha::parse(secret_hex)?;
    Some(Sha::of(&[b"swarmpatch-id\n", &s.0[..]].concat()).to_string())
}

/// Regular check-in: both an "I'm here" signal and a question about updates.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Checkin {
    /// Newest version whose files we have in full (installed, or ready and waiting).
    pub complete: u64,
    /// Version being downloaded, and how much of it is done, in thousandths.
    #[serde(default)]
    pub partial: u64,
    #[serde(default)]
    pub partial_permille: u32,
    #[serde(default)]
    pub sharing: bool,
    /// UDP addresses we can be reached at: first the one seen from the internet, then the local ones.
    #[serde(default)]
    pub addrs: Vec<SocketAddr>,
    /// How many more peers do we want to connect to, and which ones do we already know?
    #[serde(default)]
    pub want: u32,
    #[serde(default)]
    pub known: Vec<String>,
    /// Sources that never answered.
    #[serde(default)]
    pub unreachable: Vec<String>,
    /// Downloading from peers is going very slowly.
    #[serde(default)]
    pub struggling: bool,
    #[serde(default)]
    pub leaving: bool,
    /// Total bytes received from each peer for version `received_seq`.
    #[serde(default)]
    pub received_seq: u64,
    #[serde(default)]
    pub received: BTreeMap<String, u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CheckinReply {
    pub latest: u64,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub critical: bool,
    /// If present, chunks can be downloaded straight from the server.
    #[serde(default)]
    pub ticket: Option<String>,
    #[serde(default)]
    pub peers: Vec<PeerInfo>,
    /// Addresses of those who want to download from us; we have to open a path to them.
    #[serde(default)]
    pub callers: Vec<Vec<SocketAddr>>,
    pub next_secs: u64,
    /// Servers that can tell us the address we have on the internet.
    #[serde(default)]
    pub stun: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeerInfo {
    pub id: String,
    pub addrs: Vec<SocketAddr>,
}

/// A request whose answer is held back until there is news.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Wait {
    pub latest: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct WaitReply {
    pub latest: u64,
    #[serde(default)]
    pub callers: Vec<Vec<SocketAddr>>,
    /// Time to wait before the next request, so that not everyone asks at once.
    #[serde(default)]
    pub delay_ms: u64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ApiError {
    pub error: String,
}

/// Can an address of this kind be reached directly from the internet?
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let o = v.octets();
            !(v.is_private() || v.is_loopback() || v.is_link_local() || v.is_broadcast() || v.is_documentation()
                || o[0] == 0 || o[0] >= 224 || (o[0] == 100 && (64..128).contains(&o[1])))
        }
        IpAddr::V6(v) => v.segments()[0] & 0xe000 == 0x2000,
    }
}
