//! Kullanıcılar arası taşıma: tek UDP kapısı üstünde, indirenin yönettiği küçük bir protokol.
//! İndiren hangi blokları istediğini söyler, veren yalnızca onları gönderir. Kayıpları indiren
//! yeniden ister. Veren, bütün indirenlere giden toplam hızı kendi hattı dolmayacak kadar tutar
//! ve sırayla herkese eşit verir.
//!
//! Paket: [0xDA][tür][oturum: 8] + gövde (sayılar küçük uçlu)
//!   1 MERHABA  indiren→veren  sürüm özeti (32)
//!   2 ÇEREZ    veren→indiren  çerez (8): adresin gerçekten indirene ait olduğunu kanıtlar
//!   3 HARİTA?  indiren→veren  çerez (8), sürüm özeti (32), bölüm (2)
//!   4 HARİTA   veren→indiren  bölüm (2), bölüm sayısı (2), eldeki parçaların bitleri
//!   5 İSTE     indiren→veren  sıra no (4), hattın durumu (2), sonra [parça (4), ilk blok (2), adet (2)]...
//!              durum: hatta oluşan fazladan gecikme, ms (0x7FFF: henüz bilinmiyor) + 0x8000: çok kayıp var
//!   6 VERİ     veren→indiren  sıra no (4), parça (4), blok (2), verenin saati (2, çeyrek ms),
//!              istek verende kaç ms bekledi (2), veri
//!   7 HAYIR    veren→indiren  neden (1), parça (4)
//!   8 KAPI     iki yöne       NAT'ı açar; gönderenin kimliğinin ilk 8 baytı
//!   9 HOŞÇAKAL indiren→veren
//!
//! Veri şifrelenmez (herkese açık güncelleme dosyalarıdır) ama her parça, imzalı listedeki
//! SHA-256 ile karşılaştırılmadan diske yazılmaz.
use crate::{download::Job, store::Store, sync::{spawn, Bell, Mutex}};
use dalga_core::{stun, Sha};
use std::{
    collections::{HashMap, VecDeque}, io::ErrorKind, net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket},
    sync::{atomic::{AtomicBool, AtomicU64, AtomicU8, AtomicUsize, Ordering::Relaxed}, mpsc, Arc, Condvar, Weak},
    time::{Duration, Instant},
};

const MAGIC: u8 = 0xDA;
const HELLO: u8 = 1;
const COOKIE: u8 = 2;
const ASK_MAP: u8 = 3;
const MAP: u8 = 4;
const GET: u8 = 5;
const DATA: u8 = 6;
const NO: u8 = 7;
const PUNCH: u8 = 8;
const BYE: u8 = 9;

const NO_CHUNK: u8 = 1;
const NO_ROOM: u8 = 2;
const NO_MORE: u8 = 3;

/// 24 baytlık başlıkla 1200: her ağdan bölünmeden geçen en büyük boy.
pub const BLOCK: usize = 1176;
const PACKET: usize = BLOCK + 24;
const MAP_PART: usize = 1100;
/// Aynı anda en çok bu kadar kişiye yüklenir; az kişiye hızlı vermek dağıtımı hızlandırır.
const MAX_SESSIONS: usize = 12;
const MAX_WANTS: usize = 512;
/// Bu kadar sonrası gelmiş ve beklenen süre geçmişken gelmeyen blok kaybolmuş sayılır.
const REORDER: u32 = 8;
const SILENCE: Duration = Duration::from_secs(12);
/// Diske yazılmayı bekleyen veri bunu aşınca yeni parça istenmez.
const MAX_PENDING: usize = 32 << 20;
const PUNCH_AT: [u64; 9] = [0, 100, 200, 300, 400, 500, 800, 1000, 1200];
const HELLO_AT: [u64; 9] = [150, 200, 300, 400, 500, 800, 1000, 1500, 2000];

fn ms(n: u64) -> Duration { Duration::from_millis(n) }

/// Testler gerçek kapı yerine benzetilmiş bir ağ takabilsin diye arayüz.
pub trait Udp: Send + Sync + 'static {
    fn send(&self, to: SocketAddr, data: &[u8]);
    /// Arka arkaya duran `PACKET` boyundaki paketleri (sonuncusu kısa olabilir) gönderir.
    fn send_all(&self, to: SocketAddr, data: &[u8]) { data.chunks(PACKET).for_each(|p| self.send(to, p)) }
    /// En çok yarım saniye bekler.
    fn recv(&self, buf: &mut [u8]) -> Option<(usize, SocketAddr)>;
    fn port(&self) -> u16;
    /// Bu bilgisayarın `probe` yönüne çıkarken kullandığı adres. Paket göndermez.
    fn local_ip(&self, probe: SocketAddr) -> Option<IpAddr>;
}

pub struct Socket {
    udp: UdpSocket,
    dual: bool,
    /// İşletim sistemi büyük bir yazmayı kendisi paketlere bölebiliyor mu? İşlemciyi çok
    /// daha az yorar (Windows'ta USO, Linux'ta GSO).
    split: AtomicBool,
}

fn set_split(_udp: &UdpSocket, _size: i32) -> bool {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::Networking::WinSock::*;
        let s = std::os::windows::io::AsRawSocket::as_raw_socket(_udp) as SOCKET;
        return setsockopt(s, IPPROTO_UDP, UDP_SEND_MSG_SIZE, (&_size as *const i32).cast(), 4) == 0;
    }
    #[cfg(target_os = "linux")]
    unsafe {
        let s = std::os::fd::AsRawFd::as_raw_fd(_udp);
        return libc::setsockopt(s, libc::SOL_UDP, libc::UDP_SEGMENT, (&_size as *const i32).cast(), 4) == 0;
    }
    #[allow(unreachable_code)]
    false
}

impl Socket {
    pub fn open() -> std::io::Result<Self> {
        use socket2::{Domain, Protocol, Socket as S, Type};
        let dual = || -> std::io::Result<S> {
            let s = S::new(Domain::IPV6, Type::DGRAM, Some(Protocol::UDP))?;
            s.set_only_v6(false)?;
            s.bind(&SocketAddr::from((Ipv6Addr::UNSPECIFIED, 0)).into())?;
            Ok(s)
        };
        let (s, dual) = match dual() {
            Ok(s) => (s, true),
            Err(_) => {
                let s = S::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
                s.bind(&SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)).into())?;
                (s, false)
            }
        };
        // Varsayılan 64 KB, hızlı ağda birkaç yüz mikrosaniyede dolar.
        let _ = s.set_recv_buffer_size(4 << 20);
        let _ = s.set_send_buffer_size(1 << 20);
        s.set_read_timeout(Some(ms(500)))?;
        let udp = s.into();
        Ok(Self { split: set_split(&udp, PACKET as i32).into(), udp, dual })
    }

    fn put(&self, to: SocketAddr, data: &[u8]) -> bool {
        let to = match to {
            SocketAddr::V4(a) if self.dual => SocketAddr::from((a.ip().to_ipv6_mapped(), a.port())),
            a => a,
        };
        self.udp.send_to(data, to).is_ok()
    }
}

impl Udp for Socket {
    fn send(&self, to: SocketAddr, data: &[u8]) { self.put(to, data); }

    fn send_all(&self, to: SocketAddr, data: &[u8]) {
        let split = self.split.load(Relaxed);
        if split && self.put(to, data) { return }
        let sent = data.chunks(PACKET).filter(|p| self.put(to, p)).count();
        // Tek tek gidiyorsa bölmeyi ağ kartı ya da sanal ağ (VPN) desteklemiyordur.
        if split && sent > 0 { set_split(&self.udp, 0); self.split.store(false, Relaxed) }
    }

    fn recv(&self, buf: &mut [u8]) -> Option<(usize, SocketAddr)> {
        match self.udp.recv_from(buf) {
            Ok((n, from)) => Some((n, SocketAddr::new(from.ip().to_canonical(), from.port()))),
            Err(e) => {
                // Windows, kapalı bir kapıya giden paketi sonraki okumada hata olarak bildirir.
                // 10040: gelen paket bizimkilerden büyük, yani bizden değil.
                let usual = matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::ConnectionReset);
                if !usual && e.raw_os_error() != Some(10040) {
                    std::thread::sleep(ms(20));
                }
                None
            }
        }
    }

    fn port(&self) -> u16 { self.udp.local_addr().map_or(0, |a| a.port()) }

    fn local_ip(&self, probe: SocketAddr) -> Option<IpAddr> {
        let any: SocketAddr = match probe {
            SocketAddr::V4(_) => (Ipv4Addr::UNSPECIFIED, 0).into(),
            SocketAddr::V6(_) if self.dual => (Ipv6Addr::UNSPECIFIED, 0).into(),
            _ => return None,
        };
        let s = UdpSocket::bind(any).ok()?;
        s.connect(probe).ok()?;
        Some(s.local_addr().ok()?.ip()).filter(|i| !i.is_unspecified())
    }
}

fn head(kind: u8, sid: u64) -> Vec<u8> {
    let mut p = Vec::with_capacity(PACKET);
    p.extend([MAGIC, kind]);
    p.extend(sid.to_le_bytes());
    p
}

struct Rd<'a>(&'a [u8]);
impl<'a> Rd<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }
    fn u16(&mut self) -> Option<u16> { Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?)) }
    fn u32(&mut self) -> Option<u32> { Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?)) }
    fn sha(&mut self) -> Option<Sha> { Some(Sha(self.take(32)?.try_into().ok()?)) }
}

// ---------------------------------------------------------------- hız ayarı

// Bir oyun ya da görüşme, aynı hattaki güncelleme yüzünden yavaşlamamalı. Bunun ölçüsü
// kayıp değil gecikmedir: hattın kuyruğu dolmaya başlayınca paketler geç gelir. İki ayar var:
//   * Veren, bütün indirenlere giden toplam hızı kendi yükleme hattına göre ayarlar (Pace).
//   * İndiren, verenin önünde hep biraz iş biriktirir; kendi indirme hattı dolarsa azaltır (Cc).

/// Verenin, hattında oluşmasına izin verdiği gecikme.
const TARGET_MS: f64 = 30.0;
/// İndirenin izin verdiği. Daha yüksek ki ikisi aynı kuyruğa bakıp birbirini frenlemesin.
const DOWN_TARGET_MS: f64 = 75.0;
/// İsteklerimizden bu kadar sürelik iş verende sırada beklesin ki o hiç boş kalmasın.
const HOLD_MS: f64 = 120.0;
/// Boş hattın gecikmesi yeniden ölçülebilsin diye bu aralıkla kısa bir an susulur.
const REST_EVERY: Duration = Duration::from_secs(15);
const UNKNOWN: u16 = 0x7FFF;
const JAM: u16 = 0x8000;

/// Dolu bir hattın boşalması için susulacak süre.
fn rest_for(queue: f64) -> Duration { ms((queue * 1.5 + 15.0).clamp(25.0, 250.0) as u64) }

/// İndirenin bir kaynaktan aynı anda kaç blok isteyeceği.
struct Cc {
    cwnd: f64,
    ssthresh: f64,
    /// Gidiş dönüş süresi, verende bekleme hariç.
    srtt: f64,
    var: f64,
    /// Verenden bize geliş süresi. İki saat farklı olduğu için yalnızca değişimi anlamlıdır:
    /// `zero` ilk ölçüm, `base` son iki dönemin en kısası (kuyruk boşken).
    zero: u16,
    base: [f64; 2],
    base_at: Instant,
    way: [f64; 8],
    /// İsteklerin verende beklediği süre.
    held: [f64; 8],
    at: usize,
    acked: u32,
    lost: u32,
    epoch: Instant,
    jam: Option<Instant>,
    backoff: u32,
}

/// Bir bloğun ölçümleri: gidiş dönüş ve verende bekleme (ms), iki saat arasındaki fark (çeyrek ms).
struct Timing { rtt: f64, hold: f64, way: u16 }

fn least(v: &[f64]) -> f64 { v.iter().copied().fold(f64::MAX, f64::min) }

impl Cc {
    fn new(now: Instant) -> Self {
        Self {
            cwnd: 32.0, ssthresh: f64::MAX, srtt: 0.0, var: 0.0, zero: 0, base: [f64::MAX; 2], base_at: now,
            way: [0.0; 8], held: [0.0; 8], at: 0, acked: 0, lost: 0, epoch: now, jam: None, backoff: 0,
        }
    }

    fn hold(&self) -> f64 { self.held.iter().copied().fold(0.0, f64::max) }

    /// Hatta, boşkenkine göre oluşan fazladan gecikme.
    fn queue(&self) -> f64 { if self.at == 0 { 0.0 } else { least(&self.way) - least(&self.base) } }

    /// Verene bildirilen hat durumu.
    fn report(&self, now: Instant) -> u16 {
        let q = if self.at < 8 { UNKNOWN } else { self.queue().min(30e3) as u16 };
        if self.jam.is_some_and(|t| now - t < ms(300)) { q | JAM } else { q }
    }

    /// Sırası karışan paketlere tanınan süre.
    fn patience(&self) -> Duration { ms((self.srtt * 1.25 + 2.0 * self.var + self.hold() * 1.25) as u64 + 3) }

    fn rto(&self) -> Duration {
        let t = if self.srtt == 0.0 { 1000.0 } else { (self.srtt + 4.0 * self.var).clamp(250.0, 3000.0) };
        ms((t + 2.0 * self.hold()) as u64) * (1 << self.backoff)
    }

    /// `limited`: pencere dolmadan istenecek şey bitti; bu durumda büyütmenin anlamı yok.
    fn on_ack(&mut self, t: Timing, now: Instant, limited: bool) {
        if self.at == 0 { self.zero = t.way }
        let way = t.way.wrapping_sub(self.zero) as i16 as f64 / 4.0;
        if self.at == 0 {
            (self.srtt, self.var, self.way, self.held) = (t.rtt, t.rtt / 2.0, [way; 8], [t.hold; 8]);
        } else {
            self.var += ((t.rtt - self.srtt).abs() - self.var) / 4.0;
            self.srtt += (t.rtt - self.srtt) / 8.0;
        }
        self.backoff = 0;
        self.acked += 1;
        self.way[self.at % 8] = way;
        self.held[self.at % 8] = t.hold;
        self.at += 1;
        // Her dönemde en az bir susma olur; kısa dönem, saatlerin kaymasını da önemsiz kılar.
        if now - self.base_at > REST_EVERY + REST_EVERY / 3 {
            (self.base, self.base_at) = ([way, self.base[0]], now);
        }
        self.base[0] = self.base[0].min(way);
        let (queue, waiting) = (self.queue() / DOWN_TARGET_MS, least(&self.held) / HOLD_MS);
        if queue < 0.5 && (waiting > 0.1 || self.cwnd < self.ssthresh) {
            // Hat boş; sınır verenin hızı ya da henüz bulunmadı.
            if waiting > 1.0 {
                self.cwnd -= ((waiting - 1.0) / 2.0).min(0.5);
            } else if !limited {
                self.cwnd += 1.0 - waiting;
            }
        } else {
            self.ssthresh = self.ssthresh.min(self.cwnd);
            let off = 1.0 - queue.max(waiting);
            if off < 0.0 {
                self.cwnd -= (-off / 2.0).min(0.5);
            } else if !limited {
                self.cwnd += off * (1.0 + self.cwnd * 0.08) / self.cwnd;
            }
        }
        let (n, took) = (self.acked + self.lost, now - self.epoch);
        if took >= ms(self.srtt as u64 + 1) && (n >= 50 || took > ms(1000)) {
            // Kablosuz ağlarda tek tük kayıp olağandır; yalnızca belirgin kayıp tıkanıklıktır.
            if self.lost as f64 > 2.0 + 0.02 * n as f64 {
                self.cwnd *= 0.7;
                self.ssthresh = self.cwnd;
                self.jam = Some(now);
            }
            (self.acked, self.lost, self.epoch) = (0, 0, now);
        }
        self.cwnd = self.cwnd.clamp(2.0, 4096.0);
    }

    fn on_timeout(&mut self) {
        self.cwnd = (self.cwnd / 2.0).max(2.0);
        self.ssthresh = self.cwnd;
        self.backoff = (self.backoff + 1).min(4);
    }
}

// ---------------------------------------------------------------- indiren taraf

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum End {
    /// Ulaşılamadı ya da bağlantı koptu.
    Lost,
    /// Şu an başkalarına veriyor; biraz sonra yeniden denenebilir.
    Busy,
    /// SHA-256'sı tutmayan veri gönderdi.
    Corrupt,
}

struct Part { n: usize, buf: Vec<u8>, got: Vec<bool>, left: usize, next: usize, retry: Vec<u16> }

impl Part {
    fn new(n: usize, len: usize) -> Self {
        let blocks = len.div_ceil(BLOCK);
        Self { n, buf: vec![0; len], got: vec![false; blocks], left: blocks, next: 0, retry: vec![] }
    }

    fn put(&mut self, block: usize, data: &[u8]) {
        let at = block * BLOCK;
        if self.got.get(block) == Some(&false) && data.len() == BLOCK.min(self.buf.len() - at) {
            self.buf[at..at + data.len()].copy_from_slice(data);
            self.got[block] = true;
            self.left -= 1;
        }
    }
}

/// Yoldaki bir blok isteği.
struct Shot {
    chunk: u32,
    block: u16,
    sent: Instant,
    out: bool,
    /// Aynı pakette istenenler ortak kullanır: 0 hiçbiri gelmedi, 1 gelen var, 2 paketin
    /// kendisi kayıp sayıldı. Kaybolan tek bir istek paketi, onlarca kayıp gibi görünmesin.
    fate: Arc<AtomicU8>,
}

#[derive(PartialEq, Clone, Copy)]
enum Stage { Hello, Map, Open }

struct Link {
    id: String,
    sid: u64,
    addrs: Vec<SocketAddr>,
    to: SocketAddr,
    cookie: [u8; 8],
    stage: Stage,
    tries: usize,
    /// Sıradaki selam ya da harita isteğinin zamanı.
    next: Instant,
    map: Vec<Option<Vec<u8>>>,
    have: Vec<bool>,
    full: bool,
    parts: Vec<Part>,
    /// Yoldaki istekler; ilkinin sıra numarası `base`, gelen en yeninin sonrası `top`.
    /// `scan`'den öncekilerin kaybına karar verildi.
    flight: VecDeque<Shot>,
    base: u32,
    scan: u32,
    top: u32,
    out: usize,
    cc: Cc,
    limited: bool,
    heard: Instant,
    /// Son veri geldiğinde ya da boş hatta ilk istek çıktığında.
    progress: Instant,
}

impl Link {
    fn next_block(&mut self, job: &Job, claim: bool) -> Option<(u32, u16)> {
        for p in &mut self.parts {
            while let Some(b) = p.retry.pop() {
                if !p.got[b as usize] { return Some((p.n as u32, b)) }
            }
            if p.next < p.got.len() {
                p.next += 1;
                return Some((p.n as u32, p.next as u16 - 1));
            }
        }
        if !claim { return None }
        let n = job.claim(Some(&self.have), |n| self.parts.iter().any(|p| p.n == n))?;
        let mut p = Part::new(n, job.chunks[n].len as usize);
        p.next = 1;
        self.parts.push(p);
        Some((n as u32, 0))
    }

    /// Yoldan düşen istek yeniden sıraya girer.
    fn lose(&mut self, k: usize) {
        let s = &mut self.flight[k];
        if !std::mem::take(&mut s.out) { return }
        self.out -= 1;
        // Önceki değer 2 ise bu istek paketi zaten bir kayıp olarak sayıldı.
        if s.fate.compare_exchange(0, 2, Relaxed, Relaxed) != Err(2) { self.cc.lost += 1 }
        if let Some(p) = self.parts.iter_mut().find(|p| p.n == s.chunk as usize) {
            if !p.got[s.block as usize] { p.retry.push(s.block) }
        }
    }

    fn find_lost(&mut self, now: Instant) {
        let patience = self.cc.patience();
        while self.scan.wrapping_add(REORDER) < self.top {
            let k = self.scan.wrapping_sub(self.base) as usize;
            // Sonrakiler daha da yeni istendi.
            if self.flight.get(k).is_none_or(|s| s.out && now - s.sent < patience) { break }
            self.lose(k);
            self.scan += 1;
        }
        while self.flight.front().is_some_and(|s| !s.out) {
            self.flight.pop_front();
            self.base = self.base.wrapping_add(1);
        }
        self.scan = self.scan.max(self.base);
    }

    /// `way`: bizim saatimiz eksi verenin saati; `hold`: isteğin verende beklediği ms.
    fn on_data(&mut self, seq: u32, chunk: u32, block: u16, (way, hold): (u16, u16), data: &[u8], now: Instant) -> Option<Part> {
        let i = seq.wrapping_sub(self.base) as usize;
        if i < self.flight.len() {
            self.progress = now;
            self.top = self.top.max(seq + 1);
            let s = &mut self.flight[i];
            s.fate.store(1, Relaxed);
            if std::mem::take(&mut s.out) {
                self.out -= 1;
                let (all, hold) = ((now - s.sent).as_secs_f64() * 1000.0, hold as f64);
                self.cc.on_ack(Timing { rtt: (all - hold).max(0.05), hold: hold.min(all), way }, now, self.limited);
            }
            self.find_lost(now);
        }
        let k = self.parts.iter().position(|p| p.n == chunk as usize)?;
        self.parts[k].put(block as usize, data);
        (self.parts[k].left == 0).then(|| self.parts.swap_remove(k))
    }

    fn drop_part(&mut self, n: usize, job: &Job) {
        for s in self.flight.iter_mut().filter(|s| s.chunk as usize == n && s.out) {
            s.out = false;
            self.out -= 1;
        }
        if let Some(k) = self.parts.iter().position(|p| p.n == n) {
            self.parts.swap_remove(k);
            job.release(n);
        }
    }

    fn set_have(&mut self, job: &Job, bits: &[u8]) {
        self.full = true;
        for n in 0..self.have.len() {
            let now = bits[n / 8] & (1 << (n % 8)) != 0;
            self.full &= now;
            if now != self.have[n] {
                self.have[n] = now;
                job.seen(n, now);
            }
        }
    }
}

struct Task { job: Arc<Job>, digest: Sha }

struct Down {
    task: Option<Task>, links: HashMap<u64, Link>, ended: Vec<(String, End)>,
    /// Bu ana kadar kimseden yeni bir şey istenmez: indirme hattı boşalsın.
    rest: Instant,
    next_rest: Instant,
}

impl Down {
    fn take_rest(&mut self, now: Instant) {
        let q = self.links.values().map(|l| l.cc.queue()).fold(0.0, f64::max);
        if q > 5.0 { self.rest = now + rest_for(q) }
        self.next_rest = now + REST_EVERY;
    }
}

struct Finished { job: Arc<Job>, sid: u64, id: String, part: Part }

// ---------------------------------------------------------------- veren taraf

type Key = (SocketAddr, u64);

struct Want { seq: u32, chunk: u32, block: u32, left: u32, at: Instant }

struct Session {
    list: Arc<Vec<Sha>>, wants: VecDeque<Want>, seen: Instant, cur: Option<(u32, Arc<Vec<u8>>)>,
    asked: bool,
    /// İndirenin bildirdiği gecikme (ms) ve bildirildiği an.
    queue: Option<(f64, Instant)>,
    jam: Option<Instant>,
}

/// Yerel ağdakine internet hattı kullanılmadan gider; hız sınırı onu ilgilendirmez.
fn is_lan(k: &Key) -> bool { !dalga_core::api::is_public(k.0.ip()) }

/// Bütün indirenlere giden toplam hızın ayarı.
struct Pace {
    /// Bayt/sn; hattın kaldırabildiği tahmin edilen hız.
    rate: f64,
    /// Anlık gecikmeye göre küçük düzeltme.
    push: f64,
    /// Hattın sınırı henüz bulunmadı; hız çabuk artırılır.
    starting: bool,
    /// Son ayardan beri bu hız gerçekten sınırladı mı?
    busy: bool,
    tuned: Instant,
    /// Kayıp yüzünden son yavaşlama.
    cut: Instant,
    rest: Instant,
    next_rest: Instant,
}

struct Up {
    sessions: HashMap<Key, Session>,
    /// Sırayla hizmet: her turda her oturuma birkaç blok.
    order: VecDeque<Key>,
    /// Aynı parçayı isteyenler bellekteki tek kopyayı paylaşır.
    loaded: HashMap<Sha, Weak<Vec<u8>>>,
    pace: Pace,
}

impl Up {
    fn new() -> Self {
        let now = Instant::now();
        Self {
            sessions: HashMap::new(), order: VecDeque::new(), loaded: HashMap::new(),
            pace: Pace { rate: 400e3, push: 1.0, starting: true, busy: false, tuned: now, cut: now, rest: now, next_rest: now + REST_EVERY },
        }
    }

    /// Hattımızda oluşan gecikme. Kendi hattı yavaş olan bir indiren yüzünden herkes yavaşlamasın
    /// diye düşük bildirimlere bakılır; en düşük birkaçı da yanlış olabilir.
    fn queue(&self, now: Instant) -> Option<f64> {
        let mut q: Vec<f64> = self.sessions.iter().filter(|(k, _)| !is_lan(k))
            .filter_map(|(_, s)| s.queue.filter(|q| now - q.1 < ms(1000))).map(|q| q.0).collect();
        q.sort_by(f64::total_cmp);
        q.get(q.len() / 4).copied()
    }

    fn take_rest(&mut self, now: Instant) {
        let q = self.queue(now).unwrap_or(TARGET_MS);
        if q > 5.0 { self.pace.rest = now + rest_for(q) }
        self.pace.next_rest = now + REST_EVERY;
    }

    /// Kayıp bildirenler yeterince çok mu? Tek bir kötü kablosuz bağlantı herkesi yavaşlatmasın.
    fn jammed(&self, now: Instant) -> bool {
        let far = || self.sessions.iter().filter(|(k, _)| !is_lan(k)).map(|(_, s)| s);
        let n = far().filter(|s| s.jam.is_some_and(|t| now - t < ms(300))).count();
        n > 0 && n * 4 >= far().filter(|s| s.queue.is_some_and(|q| now - q.1 < ms(1000))).count()
    }

    fn steer(&mut self, now: Instant) {
        let dt = (now - self.pace.tuned).as_secs_f64();
        if dt < 0.02 { return }
        self.pace.tuned = now;
        let busy = std::mem::take(&mut self.pace.busy);
        let (q, jam) = (self.queue(now), self.jammed(now));
        let (p, dt) = (&mut self.pace, dt.min(0.1));
        if jam && now - p.cut > ms(300) {
            (p.cut, p.starting) = (now, false);
            p.rate *= 0.85;
        }
        if let Some(q) = q {
            let off = (1.0 - q / TARGET_MS).max(-3.0);
            if p.starting && off < 0.4 { (p.starting, p.rate) = (false, p.rate * 0.85) }
            if p.starting {
                if busy { p.rate *= 2f64.powf(dt / 0.2) }
            } else if busy || off < 0.0 {
                p.rate *= 1.0 + 0.3 * off * dt;
            }
            p.push = (1.0 + 0.2 * off).clamp(0.3, 1.2);
        }
        p.rate = p.rate.clamp(16e3, 1e9);
        if now >= p.next_rest { self.take_rest(now) }
    }

    /// Dar hatta az kişiye vermek, parçaların bitip oradan da yayılmasını hızlandırır.
    fn room(&self) -> usize {
        if self.pace.starting { MAX_SESSIONS } else { ((self.pace.rate / 50e3) as usize).clamp(3, MAX_SESSIONS) }
    }
}

struct Punch { addrs: Vec<SocketAddr>, tries: usize, next: Instant }

struct Stun { servers: Vec<SocketAddr>, id: [u8; 12], miss: u32, next: Instant }

pub struct Net {
    udp: Box<dyn Udp>,
    store: Arc<Store>,
    tag: [u8; 8],
    cookie_key: [u8; 32],
    down: Mutex<Down>,
    tick: Condvar,
    up: Mutex<Up>,
    up_cv: Condvar,
    punches: Mutex<Vec<Punch>>,
    stun: Mutex<Stun>,
    public: Mutex<Option<SocketAddr>>,
    disk: mpsc::Sender<Option<Finished>>,
    pending: AtomicUsize,
    bell: Arc<Bell>,
    born: Instant,
    stop: AtomicBool,
    pub share: AtomicBool,
    pub kib_per_sec: AtomicU64,
    pub sent: AtomicU64,
}

impl Net {
    pub fn new(udp: Box<dyn Udp>, store: Arc<Store>, id: &str, bell: Arc<Bell>) -> Arc<Self> {
        let (disk, rx) = mpsc::channel();
        let now = Instant::now();
        let net = Arc::new(Self {
            udp, store, bell, disk, born: now, tag: Self::tag_of(id), cookie_key: dalga_core::random_bytes(),
            down: Mutex::new(Down { task: None, links: HashMap::new(), ended: vec![], rest: now, next_rest: now + REST_EVERY }),
            tick: Default::default(), up: Mutex::new(Up::new()), up_cv: Default::default(),
            punches: Default::default(), stun: Mutex::new(Stun { servers: vec![], id: [0; 12], miss: 0, next: now }),
            public: Default::default(), pending: 0.into(), stop: false.into(), share: false.into(),
            kib_per_sec: 0.into(), sent: 0.into(),
        });
        let (a, b, c, d) = (net.clone(), net.clone(), net.clone(), net.clone());
        spawn("dalga-ag", move || a.listen());
        spawn("dalga-saat", move || b.clock());
        spawn("dalga-ver", move || c.upload());
        spawn("dalga-disk", move || d.write(rx));
        net
    }

    fn tag_of(id: &str) -> [u8; 8] {
        Sha::parse(id).map_or([0; 8], |s| s.0[..8].try_into().unwrap())
    }

    /// Çeyrek milisaniyelik saat.
    fn stamp(&self, now: Instant) -> u16 { ((now - self.born).as_micros() / 250) as u16 }

    pub fn port(&self) -> u16 { self.udp.port() }
    pub fn local_ip(&self, probe: SocketAddr) -> Option<IpAddr> { self.udp.local_ip(probe) }
    pub fn public(&self) -> Option<SocketAddr> { *self.public.lock() }

    // ------------------------------------------------ motorun çağırdıkları

    pub fn begin(&self, job: Arc<Job>, digest: Sha) {
        self.end();
        self.down.lock().task = Some(Task { job, digest });
    }

    pub fn end(&self) {
        let mut d = self.down.lock();
        let sids: Vec<u64> = d.links.keys().copied().collect();
        for s in sids { self.unlink(&mut d, s, None) }
        d.task = None;
        d.ended.clear();
    }

    pub fn connect(&self, id: &str, addrs: Vec<SocketAddr>) {
        let mut d = self.down.lock();
        let Some(task) = &d.task else { return };
        if addrs.is_empty() || d.links.values().any(|l| l.id == id) { return }
        let (now, sid, n) = (Instant::now(), u64::from_le_bytes(dalga_core::random_bytes()), task.job.chunks.len());
        d.links.insert(sid, Link {
            id: id.into(), sid, to: addrs[0], addrs, cookie: [0; 8], stage: Stage::Hello, tries: 0, next: now, map: vec![],
            have: vec![false; n], full: false, parts: vec![], flight: VecDeque::new(), base: 0, scan: 0, top: 0, out: 0,
            cc: Cc::new(now), limited: false, heard: now, progress: now,
        });
        self.tick.notify_one();
    }

    /// Bağlı ya da bağlanmakta olan eşler.
    pub fn links(&self) -> Vec<String> { self.down.lock().links.values().map(|l| l.id.clone()).collect() }
    pub fn open_links(&self) -> usize { self.down.lock().links.values().filter(|l| l.stage == Stage::Open).count() }
    pub fn ended(&self) -> Vec<(String, End)> { std::mem::take(&mut self.down.lock().ended) }

    /// Bizden indirmek isteyene doğru kapı açar.
    pub fn punch(&self, addrs: Vec<SocketAddr>) {
        if !self.share.load(Relaxed) { return }
        let mut p = self.punches.lock();
        if p.len() < 200 { p.push(Punch { addrs, tries: 0, next: Instant::now() }) }
        drop(p);
        self.tick.notify_one();
    }

    pub fn set_stun(&self, servers: Vec<SocketAddr>) {
        let mut s = self.stun.lock();
        if s.servers != servers { (s.servers, s.next, s.miss) = (servers, Instant::now(), 0) }
        drop(s);
        self.tick.notify_one();
    }

    pub fn close(&self) {
        self.end();
        self.stop_sharing();
        self.stop.store(true, Relaxed);
        self.tick.notify_all();
        self.up_cv.notify_all();
        let _ = self.disk.send(None);
    }

    pub fn stop_sharing(&self) {
        self.share.store(false, Relaxed);
        let mut up = self.up.lock();
        for (to, sid) in up.sessions.keys() { self.refuse(*to, *sid, NO_MORE, 0) }
        (up.sessions, up.order, up.loaded) = Default::default();
    }

    // ------------------------------------------------ iş parçacıkları

    fn listen(&self) {
        let mut buf = [0u8; 2048];
        while !self.stop.load(Relaxed) {
            let Some((n, from)) = self.udp.recv(&mut buf) else { continue };
            let p = &buf[..n];
            if stun::is_stun(p) {
                self.on_stun(p);
            } else if n >= 10 && p[0] == MAGIC {
                let sid = u64::from_le_bytes(p[2..10].try_into().unwrap());
                let body = Rd(&p[10..]);
                match p[1] {
                    HELLO | ASK_MAP | GET | BYE => self.serve(p[1], from, sid, body),
                    COOKIE | MAP | DATA | NO => self.receive(p[1], from, sid, body),
                    PUNCH => self.nudge(from, body),
                    _ => None,
                };
            }
        }
    }

    fn clock(&self) {
        let mut swept = Instant::now();
        while !self.stop.load(Relaxed) {
            let now = Instant::now();
            let mut busy = self.knock(now);
            self.ask_address(now);
            if now - swept > ms(1000) {
                swept = now;
                self.up.lock().sessions.retain(|_, s| now - s.seen < SILENCE);
            }
            let mut d = self.down.lock();
            if let Some(job) = d.task.as_ref().map(|t| t.job.clone()) {
                let digest = d.task.as_ref().unwrap().digest;
                let mut dead = vec![];
                if now >= d.next_rest { d.take_rest(now) }
                let ask = now >= d.rest;
                for l in d.links.values_mut() {
                    if let Some(e) = self.beat(l, &job, digest, now, ask) { dead.push((l.sid, e)) }
                }
                for (sid, e) in dead { self.unlink(&mut d, sid, Some(e)) }
                busy |= !d.links.is_empty();
            }
            // Beklerken kilit bırakılır; yeni iş gelince `tick` uyandırır.
            drop(self.tick.wait_timeout(d, ms(if busy { 10 } else { 500 })));
        }
    }

    fn write(&self, rx: mpsc::Receiver<Option<Finished>>) {
        while let Ok(Some(f)) = rx.recv() {
            let len = f.part.buf.len();
            if !f.job.accept(f.part.n, &f.part.buf, Some(&f.id)) {
                self.unlink(&mut self.down.lock(), f.sid, Some(End::Corrupt));
            }
            self.pending.fetch_sub(len, Relaxed);
        }
    }

    // ------------------------------------------------ indirme

    fn unlink(&self, d: &mut Down, sid: u64, why: Option<End>) {
        let Some(l) = d.links.remove(&sid) else { return };
        if l.stage != Stage::Hello { self.udp.send(l.to, &head(BYE, sid)) }
        if let Some(t) = &d.task {
            for p in &l.parts { t.job.release(p.n) }
            for n in (0..l.have.len()).filter(|n| l.have[*n]) { t.job.seen(n, false) }
        }
        if let Some(e) = why {
            d.ended.push((l.id, e));
            self.bell.ring();
        }
    }

    fn ask_map(&self, l: &Link, digest: Sha) {
        // Her şeye sahip olduğu bilinen eşe yalnızca "hâlâ buradayım" demek için sorulur.
        let parts = if l.full { 1 } else { l.map.len().max(1) };
        for part in (0..parts).filter(|p| l.map.get(*p).is_none_or(|m| m.is_none())) {
            let mut p = head(ASK_MAP, l.sid);
            p.extend(l.cookie);
            p.extend(digest.0);
            p.extend((part as u16).to_le_bytes());
            self.udp.send(l.to, &p);
        }
    }

    /// Bir bağlantının zamana bağlı işleri. Some: bağlantı bitti.
    fn beat(&self, l: &mut Link, job: &Job, digest: Sha, now: Instant, ask: bool) -> Option<End> {
        if l.stage == Stage::Open {
            if now - l.heard > SILENCE { return Some(End::Lost) }
            if l.out > 0 && now - l.progress > l.cc.rto() {
                for k in 0..l.flight.len() { l.lose(k) }
                l.base = l.base.wrapping_add(l.flight.len() as u32);
                (l.scan, l.top) = (l.base, l.base);
                l.flight.clear();
                l.cc.on_timeout();
            }
            l.find_lost(now);
            // İkinci kaynaktan da istenmiş parça öbüründen gelmiş olabilir.
            let gone: Vec<usize> = l.parts.iter().map(|p| p.n).filter(|n| job.is_done(*n)).collect();
            for n in gone { l.drop_part(n, job) }
            if now >= l.next {
                l.map.iter_mut().for_each(|m| *m = None);
                self.ask_map(l, digest);
                l.next = now + Duration::from_secs(3);
            }
            if ask { self.fill(l, job, now) }
        } else if now >= l.next {
            let Some(wait) = HELLO_AT.get(l.tries) else { return Some(End::Lost) };
            l.next = now + ms(*wait);
            l.tries += 1;
            if l.stage == Stage::Hello {
                for a in &l.addrs { self.hello(l.sid, *a, digest) }
            } else {
                self.ask_map(l, digest);
            }
        }
        None
    }

    fn hello(&self, sid: u64, to: SocketAddr, digest: Sha) {
        let mut p = head(HELLO, sid);
        p.extend(digest.0);
        self.udp.send(to, &p);
    }

    /// Pencerede yer oldukça yeni blok ister.
    fn fill(&self, l: &mut Link, job: &Job, now: Instant) {
        let mut room = (l.cc.cwnd as usize).saturating_sub(l.out);
        if room < (l.cc.cwnd as usize / 8).clamp(1, 32) && l.out > 0 { return }
        let mut seq = l.base.wrapping_add(l.flight.len() as u32);
        let mut ranges: Vec<(u32, u16, u16)> = Vec::new();
        let (sid, to) = (l.sid, l.to);
        let report = l.cc.report(now);
        let send = |ranges: &mut Vec<(u32, u16, u16)>, seq: &mut u32| {
            if ranges.is_empty() { return }
            let mut p = head(GET, sid);
            p.extend(seq.to_le_bytes());
            p.extend(report.to_le_bytes());
            for (c, b, n) in ranges.drain(..) {
                p.extend(c.to_le_bytes());
                p.extend(b.to_le_bytes());
                p.extend(n.to_le_bytes());
                *seq = seq.wrapping_add(n as u32);
            }
            self.udp.send(to, &p);
        };
        l.limited = false;
        let mut fate = Arc::new(AtomicU8::new(0));
        while room > 0 {
            let Some((c, b)) = l.next_block(job, self.pending.load(Relaxed) < MAX_PENDING) else { l.limited = true; break };
            if l.out == 0 { l.progress = now }
            match ranges.last_mut() {
                Some((rc, rb, rn)) if *rc == c && *rb + *rn == b => *rn += 1,
                _ => {
                    if ranges.len() == 140 {
                        send(&mut ranges, &mut seq);
                        fate = Arc::new(AtomicU8::new(0));
                    }
                    ranges.push((c, b, 1));
                }
            }
            l.flight.push_back(Shot { chunk: c, block: b, sent: now, out: true, fate: fate.clone() });
            l.out += 1;
            room -= 1;
        }
        send(&mut ranges, &mut seq);
    }

    fn receive(&self, kind: u8, from: SocketAddr, sid: u64, mut r: Rd) -> Option<()> {
        let mut guard = self.down.lock();
        let d = &mut *guard;
        let now = Instant::now();
        let ask = now >= d.rest;
        let task = d.task.as_ref()?;
        let l = d.links.get_mut(&sid)?;
        if kind == COOKIE {
            if l.stage != Stage::Hello { return None }
            // Oturum numarasını yalnızca selam verdiğimiz kişi bilir; hangi adresten yanıt
            // verdiyse o adres çalışıyor demektir.
            l.cookie = r.take(8)?.try_into().ok()?;
            (l.to, l.stage, l.heard, l.tries, l.next) = (from, Stage::Map, now, 0, now);
            self.beat(l, &task.job, task.digest, now, ask);
            return None;
        }
        if from != l.to { return None }
        l.heard = now;
        match kind {
            MAP if l.stage != Stage::Hello => {
                let (part, of) = (r.u16()? as usize, r.u16()? as usize);
                let want = l.have.len().div_ceil(8);
                if l.full { return None }
                if of != want.div_ceil(MAP_PART).max(1) || part >= of || r.0.len() != MAP_PART.min(want - part * MAP_PART) {
                    self.unlink(d, sid, Some(End::Corrupt));
                    return None;
                }
                l.map.resize(of, None);
                l.map[part] = Some(r.0.to_vec());
                if l.map.iter().all(|m| m.is_some()) {
                    let bits: Vec<u8> = l.map.iter().flatten().flatten().copied().collect();
                    l.set_have(&task.job, &bits);
                    if l.stage == Stage::Map {
                        (l.stage, l.next) = (Stage::Open, now + Duration::from_secs(3));
                        // Yeni bağlantı gecikmeyi boş hatta ölçsün; öbürlerinin doldurduğunu normal sanmasın.
                        d.take_rest(now);
                    } else if ask {
                        self.fill(l, &task.job, now);
                    }
                } else if l.stage == Stage::Map && of > 1 && part == 0 {
                    self.ask_map(l, task.digest);
                }
            }
            DATA if l.stage == Stage::Open => {
                let (seq, chunk, block, sent, hold) = (r.u32()?, r.u32()?, r.u16()?, r.u16()?, r.u16()?);
                if let Some(part) = l.on_data(seq, chunk, block, (self.stamp(now).wrapping_sub(sent), hold), r.0, now) {
                    self.pending.fetch_add(part.buf.len(), Relaxed);
                    task.job.landed(part.n);
                    let f = Finished { job: task.job.clone(), sid, id: l.id.clone(), part };
                    let _ = self.disk.send(Some(f));
                }
                if ask { self.fill(l, &task.job, now) }
            }
            NO => match r.take(1)?[0] {
                NO_CHUNK => {
                    let n = r.u32()? as usize;
                    if l.have.get(n) == Some(&true) {
                        l.have[n] = false;
                        l.full = false;
                        task.job.seen(n, false);
                        l.drop_part(n, &task.job);
                    }
                }
                NO_ROOM => self.unlink(d, sid, Some(End::Busy)),
                _ => self.unlink(d, sid, Some(End::Lost)),
            },
            _ => {}
        }
        None
    }

    /// Karşı taraf bize kapı açtı: ona hemen selam ver. Adresi beklediğimizden farklı olabilir.
    fn nudge(&self, from: SocketAddr, mut r: Rd) -> Option<()> {
        let tag = r.take(8)?;
        let mut d = self.down.lock();
        let digest = d.task.as_ref()?.digest;
        for l in d.links.values_mut().filter(|l| l.stage == Stage::Hello && Self::tag_of(&l.id) == tag) {
            if !l.addrs.contains(&from) && l.addrs.len() < 12 { l.addrs.push(from) }
            self.hello(l.sid, from, digest);
        }
        None
    }

    // ------------------------------------------------ paylaşma

    fn cookie(&self, to: SocketAddr, sid: u64) -> [u8; 8] {
        let raw = [&self.cookie_key[..], to.to_string().as_bytes(), &sid.to_le_bytes()].concat();
        Sha::of(&raw).0[..8].try_into().unwrap()
    }

    fn refuse(&self, to: SocketAddr, sid: u64, why: u8, chunk: u32) {
        let mut p = head(NO, sid);
        p.push(why);
        p.extend(chunk.to_le_bytes());
        self.udp.send(to, &p);
    }

    fn serve(&self, kind: u8, from: SocketAddr, sid: u64, mut r: Rd) -> Option<()> {
        // Paylaşımı kapatan kullanıcı hiç yanıt vermez.
        if !self.share.load(Relaxed) { return None }
        let (key, now) = ((from, sid), Instant::now());
        match kind {
            HELLO => {
                self.store.swarm(&r.sha()?)?;
                // Yanıt istekten küçük: sahte adresle birini paket yağmuruna tutmak işe yaramaz.
                let mut p = head(COOKIE, sid);
                p.extend(self.cookie(from, sid));
                self.udp.send(from, &p);
            }
            ASK_MAP => {
                if r.take(8)? != self.cookie(from, sid) { return None }
                let list = self.store.swarm(&r.sha()?)?;
                let part = r.u16()? as usize;
                let mut up = self.up.lock();
                let room = up.sessions.len() < up.room();
                match up.sessions.get_mut(&key) {
                    Some(s) => s.seen = now,
                    None if room => {
                        up.sessions.insert(key, Session {
                            list: list.clone(), wants: VecDeque::new(), seen: now, cur: None, asked: false, queue: None, jam: None,
                        });
                    }
                    None => { self.refuse(from, sid, NO_ROOM, 0); return None }
                }
                drop(up);
                let bits = self.store.bitfield(&list);
                let of = bits.len().div_ceil(MAP_PART).max(1);
                if part >= of { return None }
                let mut p = head(MAP, sid);
                p.extend((part as u16).to_le_bytes());
                p.extend((of as u16).to_le_bytes());
                p.extend(&bits[part * MAP_PART..bits.len().min((part + 1) * MAP_PART)]);
                self.udp.send(from, &p);
            }
            GET => {
                let mut up = self.up.lock();
                let up = &mut *up;
                let s = up.sessions.get_mut(&key)?;
                s.seen = now;
                let mut seq = r.u32()?;
                let report = r.u16()?;
                let fresh = !std::mem::replace(&mut s.asked, true);
                if report & UNKNOWN != UNKNOWN { s.queue = Some(((report & UNKNOWN) as f64, now)) }
                if report & JAM != 0 { s.jam = Some(now) }
                if s.wants.is_empty() && !up.order.contains(&key) { up.order.push_back(key) }
                while let (Some(chunk), Some(block), Some(n)) = (r.u32(), r.u16(), r.u16()) {
                    if (chunk as usize) < s.list.len() && s.wants.len() < MAX_WANTS {
                        s.wants.push_back(Want { seq, chunk, block: block as u32, left: n as u32, at: now });
                    }
                    seq = seq.wrapping_add(n as u32);
                }
                // Yeni gelen, gecikmeyi boş hatta ölçsün; öncekilerin doldurduğunu normal sanmasın.
                if fresh && !is_lan(&key) && up.sessions.keys().filter(|k| !is_lan(k)).count() > 1 { up.take_rest(now) }
                self.up_cv.notify_one();
            }
            BYE => { self.up.lock().sessions.remove(&key); }
            _ => {}
        }
        None
    }

    fn upload(&self) {
        // İnternete sıradaki gönderimin zamanı.
        let mut next = Instant::now();
        while !self.stop.load(Relaxed) {
            let mut up = self.up.lock();
            let now = Instant::now();
            up.steer(now);
            let at = next.max(up.pace.rest);
            let Some(k) = up.order.iter().position(|k| is_lan(k) || at <= now) else {
                if up.order.is_empty() {
                    // Boşta kalınca bellekte parça tutulmaz.
                    up.loaded.retain(|_, w| w.strong_count() > 0);
                    drop(self.up_cv.wait_timeout(up, ms(1000)));
                } else {
                    up.pace.busy |= next > now;
                    drop(up);
                    std::thread::sleep((at - now).min(ms(10)));
                }
                continue;
            };
            let key = up.order.remove(k).unwrap();
            let lan = is_lan(&key);
            let limit = match self.kib_per_sec.load(Relaxed) { 0 => f64::MAX, k => k as f64 * 1024.0 };
            let rate = (up.pace.rate * up.pace.push).min(limit);
            // Kullanıcının koyduğu sınıra dayandıysak hattın sınırını aramanın anlamı yok.
            if limit < up.pace.rate { up.pace.rate = limit * 1.25 }
            let Some(s) = up.sessions.get_mut(&key) else { continue };
            let Some(chunk) = s.wants.front().map(|w| w.chunk) else { s.cur = None; continue };
            up.order.push_back(key);
            let s = up.sessions.get_mut(&key).unwrap();
            let data = match &s.cur {
                Some((c, d)) if *c == chunk => d.clone(),
                _ => {
                    let hash = s.list[chunk as usize];
                    s.cur = None;
                    let ram = up.loaded.get(&hash).and_then(Weak::upgrade);
                    drop(up);
                    // Diskten okurken ağ beklemesin. Okunan veri SHA-256 ile doğrulanır.
                    let data = ram.or_else(|| self.store.read(&hash).map(Arc::new));
                    up = self.up.lock();
                    let Some(s) = up.sessions.get_mut(&key) else { continue };
                    let Some(data) = data else {
                        s.wants.retain(|w| w.chunk != chunk);
                        self.refuse(key.0, key.1, NO_CHUNK, chunk);
                        continue;
                    };
                    s.cur = Some((chunk, data.clone()));
                    up.loaded.insert(hash, Arc::downgrade(&data));
                    data
                }
            };
            let s = up.sessions.get_mut(&key).unwrap();
            // Dar hatta aynı anda çok paket atmak bile oyunun gecikmesini artırır.
            let most = if lan { 40 } else { ((rate * 0.004) as usize / BLOCK).clamp(1, 8) };
            let mut burst = Vec::with_capacity(most);
            while burst.len() < most {
                let Some(w) = s.wants.front_mut().filter(|w| w.chunk == chunk) else { break };
                if w.left == 0 || w.block as usize * BLOCK >= data.len() { s.wants.pop_front(); continue }
                burst.push((w.seq, w.block, w.at));
                (w.seq, w.block, w.left) = (w.seq.wrapping_add(1), w.block + 1, w.left - 1);
            }
            drop(up);
            if !self.share.load(Relaxed) { continue }
            let (now, mut bytes) = (Instant::now(), 0);
            let mut out = Vec::with_capacity(burst.len() * PACKET);
            for (seq, block, asked) in burst {
                let at = block as usize * BLOCK;
                let body = &data[at..data.len().min(at + BLOCK)];
                out.extend([MAGIC, DATA]);
                out.extend(key.1.to_le_bytes());
                out.extend(seq.to_le_bytes());
                out.extend(chunk.to_le_bytes());
                out.extend((block as u16).to_le_bytes());
                out.extend(self.stamp(now).to_le_bytes());
                out.extend(((now - asked).as_millis().min(65535) as u16).to_le_bytes());
                out.extend(body);
                bytes += body.len() + 24 + 28;
                self.sent.fetch_add(body.len() as u64, Relaxed);
                // Kısa paketin (parçanın sonu) arkasına başkası eklenemez.
                if body.len() < BLOCK { self.udp.send_all(key.0, &out); out.clear() }
            }
            if !out.is_empty() { self.udp.send_all(key.0, &out) }
            if !lan { next = next.max(Instant::now() - ms(8)) + Duration::from_secs_f64(bytes as f64 / rate) }
        }
    }

    // ------------------------------------------------ NAT

    fn knock(&self, now: Instant) -> bool {
        let mut all = self.punches.lock();
        for p in all.iter_mut().filter(|p| now >= p.next) {
            for a in &p.addrs {
                let mut m = head(PUNCH, 0);
                m.extend(self.tag);
                self.udp.send(*a, &m);
            }
            p.tries += 1;
            p.next = now + ms(PUNCH_AT.get(p.tries).copied().unwrap_or(0));
        }
        all.retain(|p| p.tries < PUNCH_AT.len());
        !all.is_empty()
    }

    /// İnternetten görünen adresimizi sorar. 20 saniyede bir sormak, ev yönlendiricisindeki
    /// kapının da açık kalmasını sağlar.
    fn ask_address(&self, now: Instant) {
        let mut s = self.stun.lock();
        if s.servers.is_empty() || now < s.next { return }
        if s.miss > 0 && s.miss % 2 == 0 { s.servers.rotate_left(1) }
        s.id = dalga_core::random_bytes();
        s.miss += 1;
        s.next = now + if s.miss < 8 { ms(700) } else { Duration::from_secs(60) };
        self.udp.send(s.servers[0], &stun::request(&s.id));
    }

    fn on_stun(&self, p: &[u8]) {
        let mut s = self.stun.lock();
        let Some(a) = stun::parse(p, &s.id) else { return };
        (s.miss, s.next) = (0, Instant::now() + Duration::from_secs(20));
        drop(s);
        if self.public.lock().replace(a) != Some(a) { self.bell.ring() }
    }
}
