//! Transport between users: a small protocol on a single UDP port, driven by the downloader.
//! The downloader says which blocks it wants, and the uploader sends exactly those. The downloader asks
//! again for whatever got lost. The uploader keeps its total rate to all downloaders low enough not to
//! fill its own line, and serves everyone equally, in turns.
//!
//! Packet: [0xDA][kind][session: 8] + body (little-endian numbers)
//!   1 HELLO    down→up    digest of the version (32)
//!   2 COOKIE   up→down    cookie (8): proves that the address really belongs to the downloader
//!   3 ASK_MAP  down→up    cookie (8), digest of the version (32), part (2)
//!   4 MAP      up→down    part (2), number of parts (2), one bit per chunk: do we have it?
//!   5 GET      down→up    sequence no. (4), state of the line (2), then [chunk (4), first block (2), count (2)]...
//!              state: extra delay building up on the line, ms (0x7FFF: not known yet) + 0x8000: many losses
//!   6 DATA     up→down    sequence no. (4), chunk (4), block (2), the uploader's clock (2, quarter ms),
//!              ms that the request waited at the uploader (2), data
//!   7 NO       up→down    reason (1), chunk (4)
//!   8 PUNCH    both ways  opens the NAT; first 8 bytes of the sender's ID
//!   9 BYE      down→up
//!
//! The data is not encrypted (these are publicly available update files), but no chunk is written to
//! disk before it has been compared with the SHA-256 in the signed manifest.
use crate::{download::Job, store::Store, sync::{spawn, Bell, Mutex}};
use swarmpatch_core::{stun, Sha};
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

/// With the 24-byte header this makes 1200: the largest size that passes every network unsplit.
pub const BLOCK: usize = 1176;
const PACKET: usize = BLOCK + 24;
const MAP_PART: usize = 1100;
/// Upload to at most this many peers at once; giving a few of them more speed makes an update spread faster.
const MAX_SESSIONS: usize = 12;
const MAX_WANTS: usize = 512;
/// A block counts as lost when this many later ones have arrived and its expected time has passed.
const REORDER: u32 = 8;
const SILENCE: Duration = Duration::from_secs(12);
/// No new chunk is requested while more data than this is waiting to be written to disk.
const MAX_PENDING: usize = 32 << 20;
const PUNCH_AT: [u64; 9] = [0, 100, 200, 300, 400, 500, 800, 1000, 1200];
const HELLO_AT: [u64; 9] = [150, 200, 300, 400, 500, 800, 1000, 1500, 2000];
const STUN_AT: [u64; 5] = [250, 500, 1000, 2000, 4000];
/// Short enough to keep the port on the home router open.
const STUN_EVERY: Duration = Duration::from_secs(20);

fn ms(n: u64) -> Duration { Duration::from_millis(n) }

/// An interface, so that the tests can plug in a simulated network instead of a real port.
pub trait Udp: Send + Sync + 'static {
    fn send(&self, to: SocketAddr, data: &[u8]);
    /// Sends back-to-back packets of `PACKET` bytes each (the last one may be shorter).
    fn send_all(&self, to: SocketAddr, data: &[u8]) { data.chunks(PACKET).for_each(|p| self.send(to, p)) }
    /// Waits for half a second at most.
    fn recv(&self, buf: &mut [u8]) -> Option<(usize, SocketAddr)>;
    fn port(&self) -> u16;
    /// The address that this computer uses in the direction of `probe`. Sends no packet.
    fn local_ip(&self, probe: SocketAddr) -> Option<IpAddr>;
}

pub struct Socket {
    udp: UdpSocket,
    dual: bool,
    /// Can the operating system split one large write into packets by itself? That is much easier on the
    /// processor (USO on Windows, GSO on Linux).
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
        // The default of 64 KB fills up within a few hundred microseconds on a fast network.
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
        // If they go through one by one, it is the network card or a virtual network (VPN) that can't split.
        if split && sent > 0 { set_split(&self.udp, 0); self.split.store(false, Relaxed) }
    }

    fn recv(&self, buf: &mut [u8]) -> Option<(usize, SocketAddr)> {
        match self.udp.recv_from(buf) {
            Ok((n, from)) => Some((n, SocketAddr::new(from.ip().to_canonical(), from.port()))),
            Err(e) => {
                // Windows reports a packet sent to a closed port as an error in the next read.
                // 10040: the packet is larger than any of ours, so it isn't from us.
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

// ---------------------------------------------------------------- rate control

// An update must not slow down a game or a call on the same line. The measure for that is not loss but
// delay: once the line's queue starts to fill, packets arrive late. There are two controls:
//   * The uploader adjusts its total rate to all downloaders to its own upload line (Pace).
//   * The downloader keeps a little work queued at the uploader, and less when its own line fills up (Cc).

/// Delay that the uploader allows to build up on its line.
const TARGET_MS: f64 = 30.0;
/// Delay that the downloader allows. Higher, so that the two don't watch the same queue and slow each other down.
const DOWN_TARGET_MS: f64 = 75.0;
/// This much of our requested work should be waiting at the uploader, so that it never runs idle.
const HOLD_MS: f64 = 120.0;
/// We go quiet for a moment at this interval, so that the delay of an empty line can be measured again.
const REST_EVERY: Duration = Duration::from_secs(15);
const UNKNOWN: u16 = 0x7FFF;
const JAM: u16 = 0x8000;

/// How long to stay quiet so that a full line can drain.
fn rest_for(queue: f64) -> Duration { ms((queue * 1.5 + 15.0).clamp(25.0, 250.0) as u64) }

/// How many blocks the downloader requests from one source at a time.
struct Cc {
    cwnd: f64,
    ssthresh: f64,
    /// Round-trip time, not counting the wait at the uploader.
    srtt: f64,
    var: f64,
    /// Travel time from the uploader to us. Because the two clocks differ, only its changes mean something:
    /// `zero` is the first measurement, `base` the shortest of the last two periods (when the queue was empty).
    zero: u16,
    base: [f64; 2],
    base_at: Instant,
    way: [f64; 8],
    /// How long the requests waited at the uploader.
    held: [f64; 8],
    at: usize,
    acked: u32,
    lost: u32,
    epoch: Instant,
    jam: Option<Instant>,
    backoff: u32,
}

/// Measurements of one block: round trip and wait at the uploader (ms), difference of the two clocks (quarter ms).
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

    /// Extra delay on the line compared with when it is empty.
    fn queue(&self) -> f64 { if self.at == 0 { 0.0 } else { least(&self.way) - least(&self.base) } }

    /// State of the line, as reported to the uploader.
    fn report(&self, now: Instant) -> u16 {
        let q = if self.at < 8 { UNKNOWN } else { self.queue().min(30e3) as u16 };
        if self.jam.is_some_and(|t| now - t < ms(300)) { q | JAM } else { q }
    }

    /// Time allowed for packets that arrive out of order.
    fn patience(&self) -> Duration { ms((self.srtt * 1.25 + 2.0 * self.var + self.hold() * 1.25) as u64 + 3) }

    fn rto(&self) -> Duration {
        let t = if self.srtt == 0.0 { 1000.0 } else { (self.srtt + 4.0 * self.var).clamp(250.0, 3000.0) };
        ms((t + 2.0 * self.hold()) as u64) * (1 << self.backoff)
    }

    /// `limited`: there was nothing left to request before the window was full; growing it would be pointless.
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
        // Every period contains at least one quiet moment; short periods also make clock drift irrelevant.
        if now - self.base_at > REST_EVERY + REST_EVERY / 3 {
            (self.base, self.base_at) = ([way, self.base[0]], now);
        }
        self.base[0] = self.base[0].min(way);
        let (queue, waiting) = (self.queue() / DOWN_TARGET_MS, least(&self.held) / HOLD_MS);
        if queue < 0.5 && (waiting > 0.1 || self.cwnd < self.ssthresh) {
            // The line is empty; the limit is the uploader's rate, or hasn't been found yet.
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
            // Occasional loss is normal on wireless networks; only noticeable loss means congestion.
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

// ---------------------------------------------------------------- downloading side

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum End {
    /// Never answered.
    Unreachable,
    /// The connection broke, or the other side doesn't share any more.
    Lost,
    /// Busy with others right now; can be tried again a little later.
    Busy,
    /// Sent data whose SHA-256 doesn't match.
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

/// A block request that is on its way.
struct Shot {
    chunk: u32,
    block: u16,
    sent: Instant,
    out: bool,
    /// Shared by everything requested in the same packet: 0 nothing has arrived, 1 something has, 2 the
    /// packet itself counts as lost. One lost request packet must not look like dozens of losses.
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
    /// Time of the next hello or map request.
    next: Instant,
    map: Vec<Option<Vec<u8>>>,
    have: Vec<bool>,
    full: bool,
    parts: Vec<Part>,
    /// Requests on their way; the first one has the sequence number `base`, and `top` is one past the newest
    /// that arrived. Whether those before `scan` are lost has already been decided.
    flight: VecDeque<Shot>,
    base: u32,
    scan: u32,
    top: u32,
    out: usize,
    cc: Cc,
    limited: bool,
    heard: Instant,
    /// When data last arrived, or when the first request went out on an empty line.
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

    /// A request that dropped out goes back into the queue.
    fn lose(&mut self, k: usize) {
        let s = &mut self.flight[k];
        if !std::mem::take(&mut s.out) { return }
        self.out -= 1;
        // If it was already 2, this request packet has been counted as one loss before.
        if s.fate.compare_exchange(0, 2, Relaxed, Relaxed) != Err(2) { self.cc.lost += 1 }
        if let Some(p) = self.parts.iter_mut().find(|p| p.n == s.chunk as usize) {
            if !p.got[s.block as usize] { p.retry.push(s.block) }
        }
    }

    fn find_lost(&mut self, now: Instant) {
        let patience = self.cc.patience();
        while self.scan.wrapping_add(REORDER) < self.top {
            let k = self.scan.wrapping_sub(self.base) as usize;
            // Those after it were requested even later.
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

    /// `way`: our clock minus the uploader's; `hold`: ms that the request waited at the uploader.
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
    /// Nothing new is requested from anyone until then, so that the download line can drain.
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

// ---------------------------------------------------------------- uploading side

type Key = (SocketAddr, u64);

struct Want { seq: u32, chunk: u32, block: u32, left: u32, at: Instant }

struct Session {
    list: Arc<Vec<Sha>>, wants: VecDeque<Want>, seen: Instant, cur: Option<(u32, Arc<Vec<u8>>)>,
    asked: bool,
    /// The delay that the downloader reported (ms), and when it did.
    queue: Option<(f64, Instant)>,
    jam: Option<Instant>,
}

/// Traffic on the local network doesn't use the internet line; the rate limit doesn't apply to it.
fn is_lan(k: &Key) -> bool { !swarmpatch_core::api::is_public(k.0.ip()) }

/// Control of the total rate to all downloaders.
struct Pace {
    /// Bytes/s; the rate that we think the line can carry.
    rate: f64,
    /// Small correction that follows the current delay.
    push: f64,
    /// The line's limit hasn't been found yet; the rate grows quickly.
    starting: bool,
    /// Has this rate really been the limit since the last adjustment?
    busy: bool,
    tuned: Instant,
    /// When we last slowed down because of loss.
    cut: Instant,
    rest: Instant,
    next_rest: Instant,
}

struct Up {
    sessions: HashMap<Key, Session>,
    /// Served in turns: a few blocks for every session in each round.
    order: VecDeque<Key>,
    /// Everyone who wants the same chunk shares a single copy in memory.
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

    /// Delay building up on our own line. We look at the lower reports, so that one downloader with a slow
    /// line doesn't slow everyone down; even the very lowest ones may be wrong.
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

    /// Are enough of them reporting loss? A single bad wireless connection must not slow everyone down.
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

    /// On a narrow line, serving fewer peers lets chunks finish sooner and spread on from there.
    fn room(&self) -> usize {
        if self.pace.starting { MAX_SESSIONS } else { ((self.pace.rate / 50e3) as usize).clamp(3, MAX_SESSIONS) }
    }
}

struct Punch { addrs: Vec<SocketAddr>, tries: usize, next: Instant }

struct Stun {
    /// Addresses of the update server, and the servers that it suggested.
    ours: Vec<SocketAddr>, others: Vec<SocketAddr>,
    id: [u8; 12], tries: usize, next: Instant,
    /// Whoever told us our address last; as long as it answers, we don't ask anyone else.
    good: Option<SocketAddr>,
}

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
            udp, store, bell, disk, born: now, tag: Self::tag_of(id), cookie_key: swarmpatch_core::random_bytes(),
            down: Mutex::new(Down { task: None, links: HashMap::new(), ended: vec![], rest: now, next_rest: now + REST_EVERY }),
            tick: Default::default(), up: Mutex::new(Up::new()), up_cv: Default::default(),
            punches: Default::default(), stun: Mutex::new(Stun {
                ours: vec![], others: vec![], id: swarmpatch_core::random_bytes(), tries: 0, next: now, good: None,
            }),
            public: Default::default(), pending: 0.into(), stop: false.into(), share: false.into(),
            kib_per_sec: 0.into(), sent: 0.into(),
        });
        let (a, b, c, d) = (net.clone(), net.clone(), net.clone(), net.clone());
        spawn("swarm-net", move || a.listen());
        spawn("swarm-clock", move || b.clock());
        spawn("swarm-upload", move || c.upload());
        spawn("swarm-disk", move || d.write(rx));
        net
    }

    fn tag_of(id: &str) -> [u8; 8] {
        Sha::parse(id).map_or([0; 8], |s| s.0[..8].try_into().unwrap())
    }

    /// Clock in quarter milliseconds.
    fn stamp(&self, now: Instant) -> u16 { ((now - self.born).as_micros() / 250) as u16 }

    pub fn port(&self) -> u16 { self.udp.port() }
    pub fn local_ip(&self, probe: SocketAddr) -> Option<IpAddr> { self.udp.local_ip(probe) }
    pub fn public(&self) -> Option<SocketAddr> { *self.public.lock() }

    // ------------------------------------------------ called by the engine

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
        let (now, sid, n) = (Instant::now(), u64::from_le_bytes(swarmpatch_core::random_bytes()), task.job.chunks.len());
        d.links.insert(sid, Link {
            id: id.into(), sid, to: addrs[0], addrs, cookie: [0; 8], stage: Stage::Hello, tries: 0, next: now, map: vec![],
            have: vec![false; n], full: false, parts: vec![], flight: VecDeque::new(), base: 0, scan: 0, top: 0, out: 0,
            cc: Cc::new(now), limited: false, heard: now, progress: now,
        });
        self.tick.notify_one();
    }

    /// Peers that we are connected to or connecting to.
    pub fn links(&self) -> Vec<String> { self.down.lock().links.values().map(|l| l.id.clone()).collect() }
    pub fn open_links(&self) -> usize { self.down.lock().links.values().filter(|l| l.stage == Stage::Open).count() }
    pub fn ended(&self) -> Vec<(String, End)> { std::mem::take(&mut self.down.lock().ended) }

    /// Opens a path towards someone who wants to download from us.
    pub fn punch(&self, addrs: Vec<SocketAddr>) {
        if !self.share.load(Relaxed) { return }
        let mut p = self.punches.lock();
        if p.len() < 200 { p.push(Punch { addrs, tries: 0, next: Instant::now() }) }
        drop(p);
        self.tick.notify_one();
    }

    /// Gives up on those who haven't answered yet, without counting it as their failure.
    pub fn drop_unanswered(&self) {
        let mut d = self.down.lock();
        let sids: Vec<u64> = d.links.values().filter(|l| l.stage == Stage::Hello).map(|l| l.sid).collect();
        for s in sids { self.unlink(&mut d, s, None) }
    }

    /// Servers that can tell us our address: those of the update server, and others in case it doesn't answer.
    /// A name resolves to a different order all the time, so only a server that is really new starts a search.
    pub fn set_stun(&self, ours: Vec<SocketAddr>, others: Vec<SocketAddr>) {
        let mut s = self.stun.lock();
        let new = ours.iter().chain(&others).any(|a| !s.ours.contains(a) && !s.others.contains(a));
        (s.ours, s.others) = (ours, others);
        if new && s.good.is_none() { (s.tries, s.next) = (s.tries.min(1), Instant::now()) }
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

    // ------------------------------------------------ threads

    fn listen(&self) {
        let mut buf = [0u8; 2048];
        while !self.stop.load(Relaxed) {
            let Some((n, from)) = self.udp.recv(&mut buf) else { continue };
            let p = &buf[..n];
            if stun::is_stun(p) {
                self.on_stun(p, from);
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
            let mut busy = self.knock(now) | self.ask_address(now);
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
            // The lock is released while waiting; new work wakes us up through `tick`.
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

    // ------------------------------------------------ downloading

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
        // A peer that is known to have everything is only asked so that it knows we are still here.
        let parts = if l.full { 1 } else { l.map.len().max(1) };
        for part in (0..parts).filter(|p| l.map.get(*p).is_none_or(|m| m.is_none())) {
            let mut p = head(ASK_MAP, l.sid);
            p.extend(l.cookie);
            p.extend(digest.0);
            p.extend((part as u16).to_le_bytes());
            self.udp.send(l.to, &p);
        }
    }

    /// Time-based work of one connection. Some: the connection has ended.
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
            // A chunk that was also requested from a second source may have arrived from the other one.
            let gone: Vec<usize> = l.parts.iter().map(|p| p.n).filter(|n| job.is_done(*n)).collect();
            for n in gone { l.drop_part(n, job) }
            if now >= l.next {
                l.map.iter_mut().for_each(|m| *m = None);
                self.ask_map(l, digest);
                l.next = now + Duration::from_secs(3);
            }
            if ask { self.fill(l, job, now) }
        } else if now >= l.next {
            let Some(wait) = HELLO_AT.get(l.tries) else { return Some(End::Unreachable) };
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

    /// Requests new blocks as long as there is room in the window.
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
            // Only the peer that we greeted knows the session number; whichever address it answered from
            // is one that works.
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
                        // A new connection should measure its delay on an empty line, not mistake what others have queued for normal.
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

    /// The other side has opened a path to us: greet it right away. Its address may differ from what we expected.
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

    // ------------------------------------------------ sharing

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
        // A user who has turned sharing off doesn't answer at all.
        if !self.share.load(Relaxed) { return None }
        let (key, now) = ((from, sid), Instant::now());
        match kind {
            HELLO => {
                self.store.swarm(&r.sha()?)?;
                // The answer is smaller than the request, so a forged address can't be used to flood someone.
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
                // A newcomer should measure its delay on an empty line, not mistake what the others have queued for normal.
                if fresh && !is_lan(&key) && up.sessions.keys().filter(|k| !is_lan(k)).count() > 1 { up.take_rest(now) }
                self.up_cv.notify_one();
            }
            BYE => { self.up.lock().sessions.remove(&key); }
            _ => {}
        }
        None
    }

    fn upload(&self) {
        // Time of the next send to the internet.
        let mut next = Instant::now();
        while !self.stop.load(Relaxed) {
            let mut up = self.up.lock();
            let now = Instant::now();
            up.steer(now);
            let at = next.max(up.pace.rest);
            let Some(k) = up.order.iter().position(|k| is_lan(k) || at <= now) else {
                if up.order.is_empty() {
                    // No chunks are kept in memory while idle.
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
            // If the user's own limit is what holds us back, there is no point in looking for the line's limit.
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
                    // The network shouldn't wait while we read from disk. What we read is verified with SHA-256.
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
            // On a narrow line, even a burst of packets would raise a game's latency.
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
                // Nothing can be appended after a short packet (the end of a chunk).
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

    /// Asks for the address that we have on the internet. `true`: we are waiting for an answer.
    fn ask_address(&self, now: Instant) -> bool {
        let mut s = self.stun.lock();
        if s.ours.is_empty() && s.others.is_empty() { return false }
        if now >= s.next {
            let ask = stun::request(&s.id);
            match s.good {
                // A single lost packet is no reason to ask everyone.
                Some(a) if s.tries < 2 => self.udp.send(a, &ask),
                _ => {
                    let more = if s.tries > 0 || s.ours.is_empty() { &s.others[..] } else { &[] };
                    for a in s.ours.iter().chain(more) { self.udp.send(*a, &ask) }
                }
            }
            s.next = now + STUN_AT.get(s.tries).map_or(STUN_EVERY, |t| ms(*t));
            s.tries = (s.tries + 1).min(STUN_AT.len() + 1);
        }
        (1..=STUN_AT.len()).contains(&s.tries)
    }

    fn on_stun(&self, p: &[u8], from: SocketAddr) {
        let mut s = self.stun.lock();
        let Some(a) = stun::parse(p, &s.id) else { return };
        let public = |a: SocketAddr| swarmpatch_core::api::is_public(a.ip());
        if public(a) {
            // With the new ID, answers from the others no longer count.
            (s.good, s.id) = (Some(from), swarmpatch_core::random_bytes());
            (s.tries, s.next) = (0, Instant::now() + STUN_EVERY);
        } else if self.public().is_some_and(public) {
            // A server on our local network only sees our local address.
            return;
        }
        if self.public.lock().replace(a) != Some(a) { self.bell.ring() }
    }
}
