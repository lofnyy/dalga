use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Düzenli yoklama: hem "buradayım" sinyali hem güncelleme sorgusu.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Checkin {
    /// Dosyalarının tamamı elimizde olan en yeni sürüm (kurulu ya da hazır bekleyen).
    pub complete: u64,
    /// İnmekte olan sürüm ve binde kaçının tamam olduğu.
    #[serde(default)]
    pub partial: u64,
    #[serde(default)]
    pub partial_permille: u32,
    #[serde(default)]
    pub sharing: bool,
    /// iroh `EndpointAddr` JSON'u; paylaşım kapalıysa boş.
    #[serde(default)]
    pub addr: Option<String>,
    /// Eşlerden indirme çok yavaş ilerliyor.
    #[serde(default)]
    pub struggling: bool,
    #[serde(default)]
    pub leaving: bool,
    /// `received_seq` sürümü için eş başına alınan toplam bayt.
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
    /// Varsa istemci sunucudan doğrudan indirebilir.
    #[serde(default)]
    pub ticket: Option<String>,
    #[serde(default)]
    pub peers: Vec<PeerInfo>,
    pub next_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeerInfo {
    pub id: String,
    pub addr: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ApiError {
    pub error: String,
    pub server_time: u64,
}
