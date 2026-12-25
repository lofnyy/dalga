//! Kütüphane ile sunucu arasındaki HTTP iletileri.
use crate::Sha;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, net::{IpAddr, SocketAddr}};

/// Her kurulumun kendi gizli anahtarı. Yalnızca sunucuya gider; eşler onun özetini,
/// yani kimliği görür. Böylece kimse başkasının adına puan toplayamaz.
pub const H_SECRET: &str = "x-dalga-secret";
pub const H_TICKET: &str = "x-dalga-ticket";
pub const MAX_ADDRS: usize = 6;

pub fn peer_id(secret_hex: &str) -> Option<String> {
    let s = Sha::parse(secret_hex)?;
    Some(Sha::of(&[b"dalga-kimlik\n", &s.0[..]].concat()).to_string())
}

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
    /// Bize ulaşılabilecek UDP adresleri: önce internetten görünen, sonra yerel.
    #[serde(default)]
    pub addrs: Vec<SocketAddr>,
    /// Kaç yeni eşe daha bağlanmak istiyoruz ve hangilerini zaten biliyoruz?
    #[serde(default)]
    pub want: u32,
    #[serde(default)]
    pub known: Vec<String>,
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
    /// Varsa sunucudan doğrudan indirilebilir.
    #[serde(default)]
    pub ticket: Option<String>,
    #[serde(default)]
    pub peers: Vec<PeerInfo>,
    /// Bizden indirmek isteyenlerin adresleri; onlara kapı açmamız gerekiyor.
    #[serde(default)]
    pub callers: Vec<Vec<SocketAddr>>,
    pub next_secs: u64,
    /// İnternetten görünen adresimizi öğrenebileceğimiz sunucular.
    #[serde(default)]
    pub stun: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeerInfo {
    pub id: String,
    pub addrs: Vec<SocketAddr>,
}

/// Yanıtı, haber çıkana kadar bekletilen istek.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Wait {
    pub latest: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct WaitReply {
    pub latest: u64,
    #[serde(default)]
    pub callers: Vec<Vec<SocketAddr>>,
    /// Yeni istekten önce beklenecek süre: herkes aynı anda yüklenmesin.
    #[serde(default)]
    pub delay_ms: u64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ApiError {
    pub error: String,
}

/// İnternetten doğrudan ulaşılabilir türden bir adres mi?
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
