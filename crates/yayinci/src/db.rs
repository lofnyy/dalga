//! Eş kayıtları ve "dalga" kararı: sürümü kim sunucudan, kim eşlerden indirecek?
use anyhow::Result;
use dalga_core::api::{Checkin, PeerInfo};
use rusqlite::{params, Connection, OptionalExtension};
use std::{cmp::Reverse, collections::{BTreeSet, HashMap}, path::Path};

/// Puanın yarılanma süresi: eski katkı zamanla değer kaybeder.
const HALF_LIFE: f64 = 14.0 * 86400.0;
const EPOCH: u64 = 1_735_689_600;
const GB: f64 = 1e9;

#[derive(Debug, Clone, clap::Args)]
pub struct Policy {
    /// Paylaşan kullanıcıların yüzde kaçı yeni sürümü ilk olarak sunucudan indirsin
    #[arg(long = "ilk-yuzde", default_value_t = 5.0)]
    pub seed_percent: f64,
    /// İlk grubun en küçük boyu
    #[arg(long = "ilk-en-az", default_value_t = 3)]
    pub min_seeds: u64,
    /// Hiç paylaşan yoksa bu kadar bekleyene sunucu açılır (saniye)
    #[arg(long = "en-cok-bekleme", default_value_t = 1800)]
    pub max_wait_secs: u64,
    /// Eşlerden indirmesi yavaş kalana bu süreden sonra sunucu açılır (saniye)
    #[arg(long = "yavas-bekleme", default_value_t = 120)]
    pub stall_secs: u64,
    /// İlk grup dışında aynı anda en fazla kaç kişiye sunucu açılsın
    #[arg(long = "en-cok-kurtarma", default_value_t = 50)]
    pub max_rescue: u64,
    /// Boştaki istemcinin yoklama aralığı (saniye)
    #[arg(long = "yoklama", default_value_t = 60)]
    pub heartbeat_secs: u64,
    /// İndiren istemcinin yoklama aralığı (saniye)
    #[arg(long = "indirirken-yoklama", default_value_t = 10)]
    pub busy_secs: u64,
    /// Paylaşılan her GB kaç çevrimiçi saate eşit sayılsın
    #[arg(long = "paylasim-agirligi", default_value_t = 2.0)]
    pub upload_weight: f64,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            seed_percent: 5.0, min_seeds: 3, max_wait_secs: 1800, stall_secs: 120,
            max_rescue: 50, heartbeat_secs: 60, busy_secs: 10, upload_weight: 2.0,
        }
    }
}

impl Policy {
    fn online_window(&self) -> u64 {
        self.heartbeat_secs * 5 / 2 + 5
    }
}

pub struct Release {
    pub sequence: u64,
    pub critical: bool,
    pub total_size: u64,
}

#[derive(Debug, Default, PartialEq)]
pub struct Plan {
    pub needs: bool,
    pub origin: bool,
    pub peers: Vec<String>,
}

/// Karar için gereken her şey bellekte durur; SQLite yalnızca kalıcı kayıttır.
/// Böylece bir yoklamanın süresi çevrimiçi kişi sayısıyla birlikte büyümez.
pub struct Db {
    sql: Connection,
    live: HashMap<String, Live>,
}

struct Peer {
    seen: u64,
    online: bool,
    /// Paylaşanların UDP adresleri (JSON); paylaşmayanlarda boş.
    addr: Option<String>,
    complete: u64,
    /// Bir kısmı elinde olan sürüm (yoksa 0).
    partial: u64,
    rank: f64,
    need_seq: u64,
    need_at: u64,
}

#[derive(Default)]
struct Live {
    seq: u64,
    peers: HashMap<String, Peer>,
    /// Sürümü paylaşabilecekler; `place` sayesinde O(1) çıkarılır, rastgele seçilir.
    sources: Vec<String>,
    place: HashMap<String, usize>,
    /// Sürümü bekleyen ve paylaşabilecek olanlar, en yüksek puan başta.
    queue: BTreeSet<(Reverse<u64>, String)>,
    /// eş → (ilk grupta mı, bitirdi mi)
    grants: HashMap<String, (bool, bool)>,
    /// Hesaplandığı an, biten ilk grup, süren ilk grup, süren kurtarma.
    counts: (u64, u64, u64, u64),
    sharers: (u64, u64),
}

impl Live {
    fn load(sql: &Connection, app: &str, seq: u64, since: u64) -> Result<Self> {
        let mut l = Live { seq, ..Default::default() };
        let mut q = sql.prepare(
            "SELECT id,last_seen,online,addr,complete,CASE WHEN permille>0 THEN partial ELSE 0 END,rank,need_seq,need_at
             FROM peers WHERE app=?1 AND last_seen>=?2")?;
        for x in q.query_map(params![app, since], |r| Ok((r.get(0)?, Peer {
            seen: r.get(1)?, online: r.get(2)?, addr: r.get(3)?, complete: r.get(4)?, partial: r.get(5)?,
            rank: r.get(6)?, need_seq: r.get(7)?, need_at: r.get(8)?,
        })))? {
            let (id, p) = x?;
            l.peers.insert(id, p);
        }
        let mut q = sql.prepare("SELECT peer,seed,done FROM grants WHERE app=?1 AND seq=?2")?;
        for x in q.query_map(params![app, seq], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))? {
            let (id, g) = x?;
            l.grants.insert(id, g);
        }
        let ids: Vec<String> = l.peers.keys().cloned().collect();
        for id in ids { l.link(&id) }
        Ok(l)
    }

    fn unlink(&mut self, id: &str) {
        if let Some(p) = self.peers.get(id) {
            self.queue.remove(&(Reverse(p.rank.to_bits()), id.to_string()));
        }
        if let Some(n) = self.place.remove(id) {
            self.sources.swap_remove(n);
            if let Some(moved) = self.sources.get(n) {
                self.place.insert(moved.clone(), n);
            }
        }
    }

    fn link(&mut self, id: &str) {
        let Some(p) = self.peers.get(id).filter(|p| p.online && p.addr.is_some()) else { return };
        if (p.complete == self.seq || p.partial == self.seq) && !self.place.contains_key(id) {
            self.place.insert(id.into(), self.sources.len());
            self.sources.push(id.into());
        }
        if p.complete < self.seq && !self.grants.contains_key(id) {
            // Puan hiç eksi olmaz; bu yüzden bit sırası sayı sırasıyla aynıdır.
            self.queue.insert((Reverse(p.rank.to_bits()), id.into()));
        }
    }

    fn fresh(&self, id: &str, since: u64) -> bool {
        self.peers.get(id).is_some_and(|p| p.online && p.seen >= since)
    }

    /// Rastgele en çok `n` kaynak; sessizce kaybolmuş olanları listeden atar.
    fn sample(&mut self, me: &str, since: u64, n: usize, known: &[String]) -> Vec<String> {
        let skip = |id: &String| id == me || known.contains(id);
        let mut out: Vec<String> = Vec::new();
        for _ in 0..n * 4 {
            if self.sources.is_empty() || out.len() == n { break }
            // Az kaynak varken rastgele seçim bazılarını kaçırırdı; hepsini sırayla al.
            if self.sources.len() <= n * 2 {
                let gone: Vec<String> = self.sources.iter().filter(|s| !self.fresh(s, since)).cloned().collect();
                for g in gone { self.unlink(&g) }
                let len = self.sources.len().max(1);
                let start = u64::from_le_bytes(dalga_core::random_bytes()) as usize % len;
                return self.sources.iter().cycle().skip(start).take(self.sources.len())
                    .filter(|s| !skip(s)).take(n).cloned().collect();
            }
            let k = u64::from_le_bytes(dalga_core::random_bytes()) as usize % self.sources.len();
            let id = self.sources[k].clone();
            if !self.fresh(&id, since) {
                self.unlink(&id);
            } else if !skip(&id) && !out.contains(&id) {
                out.push(id);
            }
        }
        out
    }

    fn has_source(&self, me: &str, since: u64) -> bool {
        self.sources.iter().any(|s| s != me && self.fresh(s, since))
    }

    /// Bekleyenler arasında ilk `free` kişiden biri miyim? Listede başkası var mı?
    fn my_turn(&mut self, me: &str, since: u64, free: u64) -> (bool, bool) {
        let (mut gone, mut n, mut mine, mut any) = (vec![], 0, false, false);
        for (_, id) in &self.queue {
            if n >= free { break }
            if !self.fresh(id, since) { gone.push(id.clone()); continue }
            any = true;
            if id == me { mine = true; break }
            n += 1;
        }
        for g in gone { self.unlink(&g) }
        (mine, any)
    }

    fn count(&mut self, now: u64, since: u64) -> (u64, u64, u64) {
        if self.counts.0 != now {
            let (mut done, mut seeds, mut rescue) = (0, 0, 0);
            for (id, (seed, fin)) in &self.grants {
                match (seed, fin) {
                    (true, true) => done += 1,
                    // Yarıda bırakıp çıkanlar yer tutmaz; onların yeri sıradakine geçer.
                    (_, false) if self.fresh(id, since) => if *seed { seeds += 1 } else { rescue += 1 },
                    _ => {}
                }
            }
            self.counts = (now, done, seeds, rescue);
        }
        (self.counts.1, self.counts.2, self.counts.3)
    }
}

impl Db {
    pub fn open(path: &Path) -> Result<Self> {
        let c = Connection::open(path)?;
        c.pragma_update(None, "journal_mode", "WAL")?;
        c.pragma_update(None, "synchronous", "NORMAL")?;
        Self::init(c)
    }

    pub fn memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(c: Connection) -> Result<Self> {
        c.busy_timeout(std::time::Duration::from_secs(5))?;
        c.execute_batch(
            "CREATE TABLE IF NOT EXISTS peers(
                app TEXT, id TEXT, addr TEXT, sharing INTEGER NOT NULL,
                complete INTEGER NOT NULL, partial INTEGER NOT NULL, permille INTEGER NOT NULL,
                last_seen INTEGER NOT NULL, online INTEGER NOT NULL,
                online_secs INTEGER NOT NULL DEFAULT 0, uploaded INTEGER NOT NULL DEFAULT 0,
                rank REAL NOT NULL DEFAULT 0,
                need_seq INTEGER NOT NULL DEFAULT 0, need_at INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY(app, id)) WITHOUT ROWID;
             CREATE INDEX IF NOT EXISTS peers_seen ON peers(app, last_seen);
             CREATE TABLE IF NOT EXISTS grants(
                app TEXT, seq INTEGER, peer TEXT, seed INTEGER NOT NULL, done INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY(app, seq, peer)) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS receipts(
                app TEXT, seq INTEGER, downloader TEXT, uploader TEXT, bytes INTEGER NOT NULL,
                PRIMARY KEY(app, seq, downloader, uploader)) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS origin(
                app TEXT, seq INTEGER, bytes INTEGER NOT NULL, PRIMARY KEY(app, seq)) WITHOUT ROWID;",
        )?;
        Ok(Self { sql: c, live: HashMap::new() })
    }

    /// Puan, geleceğe doğru büyüyen bir katsayıyla toplanır. Bu, eski puanı
    /// küçültmekle aynı sıralamayı verir ve satırları sürekli güncellemek gerekmez.
    fn weight(now: u64) -> f64 {
        2f64.powf(now.saturating_sub(EPOCH) as f64 / HALF_LIFE)
    }

    pub fn checkin(&mut self, p: &Policy, now: u64, app: &str, rel: &Release, me: &str, r: &Checkin) -> Result<Plan> {
        let since = now.saturating_sub(p.online_window());
        if self.live.get(app).is_none_or(|l| l.seq != rel.sequence) {
            self.live.insert(app.into(), Live::load(&self.sql, app, rel.sequence, since)?);
        }
        let live = self.live.get_mut(app).unwrap();
        let res = Self::decide(&mut self.sql, live, p, now, app, rel, me, r);
        if res.is_err() {
            // Bellek ile disk ayrışmasın; sonraki istek diskten yeniden yükler.
            self.live.remove(app);
        }
        res
    }

    #[allow(clippy::too_many_arguments)]
    fn decide(sql: &mut Connection, live: &mut Live, p: &Policy, now: u64, app: &str, rel: &Release, me: &str, r: &Checkin) -> Result<Plan> {
        let tx = sql.transaction()?;
        let since = now.saturating_sub(p.online_window());
        let seq = rel.sequence;

        // 1) Eşin durumunu ve çevrimiçi süresini yaz.
        let old: Option<(u64, bool, u64, u64, f64)> = match live.peers.get(me) {
            Some(o) => Some((o.seen, o.online, o.need_seq, o.need_at, o.rank)),
            None => tx.prepare_cached("SELECT last_seen, online, need_seq, need_at, rank FROM peers WHERE app=?1 AND id=?2")?
                .query_row(params![app, me], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))).optional()?,
        };
        let secs = match old {
            Some((seen, true, ..)) if seen >= since => now.saturating_sub(seen),
            _ => 0,
        };
        let complete = r.complete.min(seq);
        let needs = complete < seq;
        let need_at = match old {
            Some((_, _, s, at, _)) if needs && s == seq => at,
            _ => now,
        };
        let need_seq = if needs { seq } else { 0 };
        let share = r.sharing && !r.leaving && !r.addrs.is_empty();
        let addr = if share { Some(serde_json::to_string(&r.addrs)?) } else { None };
        let permille = if r.partial == seq { r.partial_permille.min(1000) } else { 0 };
        let gain = secs as f64 / 3600.0 * Self::weight(now);
        tx.prepare_cached(
            "INSERT INTO peers(app,id,addr,sharing,complete,partial,permille,last_seen,online,online_secs,rank,need_seq,need_at)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)
             ON CONFLICT(app,id) DO UPDATE SET addr=?3, sharing=?4, complete=?5, partial=?6, permille=?7,
               last_seen=?8, online=?9, online_secs=online_secs+?10, rank=rank+?11, need_seq=?12, need_at=?13")?
            .execute(params![app, me, addr, r.sharing, complete, r.partial, permille, now, !r.leaving, secs, gain, need_seq, need_at])?;
        live.unlink(me);
        live.peers.insert(me.into(), Peer {
            seen: now, online: !r.leaving, addr, complete, partial: if permille > 0 { seq } else { 0 },
            rank: old.map_or(0.0, |o| o.4) + gain, need_seq, need_at,
        });
        live.link(me);

        // 2) Paylaşım puanı: yükleyenin kendi beyanı değil, indirenlerin bildirimi sayılır.
        if r.received_seq == seq {
            // Bir indiren, toplamda sürüm boyundan fazlasını bildiremez.
            let mut left = rel.total_size;
            for (up, bytes) in r.received.iter().filter(|(u, _)| u.as_str() != me).take(500) {
                let bytes = (*bytes).min(left);
                left -= bytes;
                let known: bool = live.peers.contains_key(up)
                    || tx.prepare_cached("SELECT EXISTS(SELECT 1 FROM peers WHERE app=?1 AND id=?2)")?.query_row(params![app, up], |r| r.get(0))?;
                if !known { continue; }
                let before: u64 = tx.prepare_cached("SELECT bytes FROM receipts WHERE app=?1 AND seq=?2 AND downloader=?3 AND uploader=?4")?
                    .query_row(params![app, seq, me, up], |r| r.get(0)).optional()?.unwrap_or(0);
                if bytes <= before { continue; }
                let add = bytes - before;
                let gain = add as f64 / GB * p.upload_weight * Self::weight(now);
                tx.prepare_cached("INSERT INTO receipts VALUES(?1,?2,?3,?4,?5)
                            ON CONFLICT(app,seq,downloader,uploader) DO UPDATE SET bytes=?5")?
                    .execute(params![app, seq, me, up, bytes])?;
                tx.prepare_cached("UPDATE peers SET uploaded=uploaded+?3, rank=rank+?4 WHERE app=?1 AND id=?2")?
                    .execute(params![app, up, add, gain])?;
                live.unlink(up);
                if let Some(o) = live.peers.get_mut(up) { o.rank += gain }
                live.link(up);
            }
        }

        if !needs {
            if let Some(g) = live.grants.get_mut(me).filter(|g| !g.1) {
                g.1 = true;
                live.counts.0 = 0;
                tx.execute("UPDATE grants SET done=1 WHERE app=?1 AND seq=?2 AND peer=?3", params![app, seq, me])?;
            }
        }
        if !needs || r.leaving {
            tx.commit()?;
            return Ok(Plan::default());
        }

        // 3) Bu sürümü (kısmen de olsa) paylaşabilecek çevrimiçi eşler.
        let peers = live.sample(me, since, r.want.min(20) as usize, &r.known);
        let hope = !peers.is_empty() || live.has_source(me, since);

        // 4) Sunucudan indirme izni var mı?
        let mut origin = live.grants.contains_key(me) || rel.critical;
        if !origin {
            if live.sharers.0 == 0 || now.saturating_sub(live.sharers.0) > 60 {
                let n: u64 = tx.query_row("SELECT COUNT(*) FROM peers WHERE app=?1 AND sharing=1 AND last_seen>=?2",
                    params![app, now.saturating_sub(14 * 86400)], |r| r.get(0))?;
                live.sharers = (now, n);
            }
            let size = p.min_seeds.max((live.sharers.1 as f64 * p.seed_percent / 100.0).ceil() as u64);
            let (done, seeds, rescues) = live.count(now, since);
            let free = size.saturating_sub(done + seeds);
            let (seed, others) = if free > 0 { live.my_turn(me, since, free) } else { (false, false) };
            let waited = now.saturating_sub(need_at);
            let rescue = !seed && rescues < p.max_rescue && if !hope {
                // Dosyayı alıp yayabilecek kimse yoksa beklemenin anlamı yok.
                (seeds == 0 && !others) || waited >= p.max_wait_secs
            } else {
                r.struggling && waited >= p.stall_secs
            };
            if seed || rescue {
                tx.execute("INSERT INTO grants(app,seq,peer,seed) VALUES(?1,?2,?3,?4)", params![app, seq, me, seed])?;
                live.unlink(me);
                live.grants.insert(me.into(), (seed, false));
                live.link(me);
                if seed { live.counts.2 += 1 } else { live.counts.3 += 1 }
                origin = true;
            }
        }
        tx.commit()?;
        Ok(Plan { needs, origin, peers })
    }

    pub fn addresses(&self, app: &str, ids: &[String]) -> Vec<PeerInfo> {
        let Some(l) = self.live.get(app) else { return vec![] };
        ids.iter().filter_map(|id| Some(PeerInfo { id: id.clone(), addrs: serde_json::from_str(l.peers.get(id)?.addr.as_ref()?).ok()? })).collect()
    }

    /// Kalabalıkta yoklama aralığını uzatır: indirenler saniyede en çok ~1000 istek üretir.
    pub fn busy_secs(&self, p: &Policy, app: &str) -> u64 {
        let crowd = self.live.get(app).map_or(0, |l| l.peers.len() as u64 / 1000);
        p.busy_secs.max(crowd.min(p.heartbeat_secs))
    }

    pub fn add_origin(&self, app: &str, seq: u64, bytes: u64) -> Result<()> {
        self.sql.execute("INSERT INTO origin VALUES(?1,?2,?3) ON CONFLICT(app,seq) DO UPDATE SET bytes=bytes+?3",
            params![app, seq, bytes])?;
        Ok(())
    }

    /// (sunucudan, eşlerden) inen toplam bayt.
    pub fn traffic(&self, app: &str, seq: u64) -> Result<(u64, u64)> {
        let q = |t: &str| self.sql.query_row(
            &format!("SELECT COALESCE(SUM(bytes),0) FROM {t} WHERE app=?1 AND seq=?2"), params![app, seq], |r| r.get(0));
        Ok((q("origin")?, q("receipts")?))
    }

    /// (kayıtlı, çevrimiçi, sürümü tamamlamış) eş sayısı.
    pub fn counts(&self, p: &Policy, app: &str, now: u64, seq: u64) -> Result<(u64, u64, u64)> {
        Ok(self.sql.query_row(
            "SELECT COUNT(*), COALESCE(SUM(online=1 AND last_seen>=?2),0), COALESCE(SUM(complete=?3),0) FROM peers WHERE app=?1",
            params![app, now.saturating_sub(p.online_window()), seq], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?)
    }

    pub fn seeds(&self, app: &str, seq: u64) -> Result<Vec<String>> {
        Ok(self.sql.prepare("SELECT peer FROM grants WHERE app=?1 AND seq=?2 AND seed=1")?
            .query_map(params![app, seq], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    }

    /// 90 gündür görünmeyen eşlerin kaydını (IP adresi dahil) siler; çıkanların adresini boşaltır.
    pub fn prune(&mut self, now: u64) -> Result<()> {
        for l in self.live.values_mut() {
            let old: Vec<String> = l.peers.iter().filter(|(_, p)| p.seen + 3600 < now).map(|(id, _)| id.clone()).collect();
            for id in old { l.unlink(&id); l.peers.remove(&id); }
        }
        self.sql.execute("DELETE FROM peers WHERE last_seen<?1", [now.saturating_sub(90 * 86400)])?;
        self.sql.execute("UPDATE peers SET addr=NULL WHERE addr IS NOT NULL AND last_seen<?1", [now.saturating_sub(86400)])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const T: u64 = EPOCH + 86400 * 100;

    fn rel(sequence: u64) -> Release {
        Release { sequence, critical: false, total_size: 1_000_000_000 }
    }
    fn req(complete: u64) -> Checkin {
        Checkin { complete, sharing: true, addrs: vec!["1.2.3.4:5".parse().unwrap()], want: 20, ..Default::default() }
    }
    fn policy(min_seeds: u64) -> Policy {
        Policy { min_seeds, ..Default::default() }
    }

    /// p0 en az, p9 en çok süre çevrimiçi kalmış on eş.
    fn ten(p: &Policy) -> (Db, u64) {
        let mut d = Db::memory().unwrap();
        for i in 0..10u64 {
            for k in 0..=(i + 1) {
                d.checkin(p, T + (10 - i + k) * 60, "a", &rel(1), &format!("p{i}"), &req(1)).unwrap();
            }
        }
        (d, T + 11 * 60)
    }

    #[test]
    fn once_en_cok_kullananlar() {
        let p = policy(2);
        let (mut d, t) = ten(&p);
        // Düşük puanlılar önce sorsa bile izin alamaz.
        for i in 0..8 {
            assert_eq!(d.checkin(&p, t, "a", &rel(2), &format!("p{i}"), &req(1)).unwrap(),
                Plan { needs: true, ..Default::default() }, "p{i}");
        }
        assert!(d.checkin(&p, t, "a", &rel(2), "p8", &req(1)).unwrap().origin);
        assert!(d.checkin(&p, t, "a", &rel(2), "p9", &req(1)).unwrap().origin);
        // p9 bitirince diğerleri sunucuya değil ona yönlendirilir.
        d.checkin(&p, t + 5, "a", &rel(2), "p9", &req(2)).unwrap();
        let r = d.checkin(&p, t + 6, "a", &rel(2), "p0", &req(1)).unwrap();
        assert!(!r.origin);
        assert_eq!(r.peers, ["p9"]);
    }

    #[test]
    fn bilinen_es_yeniden_onerilmez() {
        let p = policy(1);
        let (mut d, t) = ten(&p);
        d.checkin(&p, t, "a", &rel(2), "p9", &req(1)).unwrap();
        d.checkin(&p, t, "a", &rel(2), "p9", &req(2)).unwrap();
        let r = Checkin { known: vec!["p9".into()], ..req(1) };
        // Önerilecek yeni eş yok ama kaynak var: sunucu yine de açılmaz.
        assert_eq!(d.checkin(&p, t, "a", &rel(2), "p0", &r).unwrap(), Plan { needs: true, ..Default::default() });
        assert!(d.checkin(&p, t, "a", &rel(2), "p0", &Checkin { want: 0, ..req(1) }).unwrap().peers.is_empty());
        assert_eq!(d.addresses("a", &["p9".into()])[0].addrs, req(1).addrs);
    }

    #[test]
    fn cikan_tohumun_yeri_devredilir() {
        let p = policy(1);
        let (mut d, t) = ten(&p);
        assert!(d.checkin(&p, t, "a", &rel(2), "p9", &req(1)).unwrap().origin);
        assert!(!d.checkin(&p, t, "a", &rel(2), "p8", &req(1)).unwrap().origin);
        d.checkin(&p, t + 1, "a", &rel(2), "p9", &Checkin { leaving: true, ..req(1) }).unwrap();
        assert!(d.checkin(&p, t + 2, "a", &rel(2), "p8", &req(1)).unwrap().origin);
    }

    #[test]
    fn paylasmayan_ilk_gruba_giremez() {
        let p = policy(5);
        let mut d = Db::memory().unwrap();
        d.checkin(&p, T, "a", &rel(1), "acik", &req(1)).unwrap();
        let off = Checkin { sharing: false, ..req(1) };
        assert!(!d.checkin(&p, T + 1, "a", &rel(2), "kapali", &off).unwrap().origin);
        assert!(d.checkin(&p, T + 2, "a", &rel(2), "acik", &req(1)).unwrap().origin);
    }

    #[test]
    fn umut_yoksa_beklemez() {
        let p = policy(3);
        let mut d = Db::memory().unwrap();
        let off = Checkin { sharing: false, ..req(1) };
        assert!(d.checkin(&p, T, "a", &rel(2), "tek", &off).unwrap().origin);
    }

    #[test]
    fn yavas_kalan_kurtarilir() {
        let p = Policy { max_rescue: 1, ..policy(1) };
        let (mut d, t) = ten(&p);
        d.checkin(&p, t, "a", &rel(2), "p9", &req(1)).unwrap();
        d.checkin(&p, t + 1, "a", &rel(2), "p9", &req(2)).unwrap();
        let slow = Checkin { struggling: true, ..req(1) };
        assert!(!d.checkin(&p, t + 2, "a", &rel(2), "p1", &slow).unwrap().origin);
        assert!(!d.checkin(&p, t + 2, "a", &rel(2), "p2", &slow).unwrap().origin);
        assert!(d.checkin(&p, t + 125, "a", &rel(2), "p1", &slow).unwrap().origin);
        // Aynı anda en fazla bir kurtarma.
        assert!(!d.checkin(&p, t + 125, "a", &rel(2), "p2", &slow).unwrap().origin);
    }

    #[test]
    fn paylasim_puani_sinirlidir() {
        let p = policy(1);
        let (mut d, t) = ten(&p);
        let up = |d: &Db, id: &str| -> u64 {
            d.sql.query_row("SELECT uploaded FROM peers WHERE id=?1", [id], |r| r.get(0)).unwrap()
        };
        let mut r = Checkin { received_seq: 2, ..req(2) };
        r.received = [("p1".into(), u64::MAX), ("p2".into(), 50), ("p0".into(), 99)].into();
        d.checkin(&p, t, "a", &rel(2), "p0", &r).unwrap();
        d.checkin(&p, t + 1, "a", &rel(2), "p0", &r).unwrap();
        // Sürüm boyunu aşamaz, tekrar bildirmek puanı artırmaz, kendine puan yazamaz.
        assert_eq!((up(&d, "p0"), up(&d, "p1"), up(&d, "p2")), (0, 1_000_000_000, 0));
        // Paylaşım puanı ilk gruba sokar.
        assert!(d.checkin(&p, t + 2, "a", &rel(3), "p1", &req(2)).unwrap().origin);
    }

    #[test]
    fn sunucu_yeniden_baslayinca_surer() {
        let p = policy(1);
        let (mut d, t) = ten(&p);
        assert!(d.checkin(&p, t, "a", &rel(2), "p9", &req(1)).unwrap().origin);
        d.checkin(&p, t + 1, "a", &rel(2), "p9", &Checkin { partial: 2, partial_permille: 10, ..req(1) }).unwrap();
        d.live.clear();
        let r = d.checkin(&p, t + 2, "a", &rel(2), "p8", &req(1)).unwrap();
        assert!(!r.origin, "ikinci kişiye de izin çıktı");
        assert_eq!(r.peers, ["p9"]);
        assert!(d.checkin(&p, t + 3, "a", &rel(2), "p9", &req(1)).unwrap().origin);
    }

    #[test]
    fn kritik_surum_herkese_acik() {
        let p = policy(1);
        let (mut d, t) = ten(&p);
        let r = Release { critical: true, ..rel(2) };
        assert!(d.checkin(&p, t, "a", &r, "p0", &req(1)).unwrap().origin);
    }
}
