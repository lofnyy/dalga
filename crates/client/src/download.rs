//! Eksik parçaların bulunması, sıralanması ve kaynaklardan çekilmesi.
use crate::{net::{self, Answer}, state::Install, store::{read_at, Store}};
use anyhow::{ensure, Result};
use dalga_core::{auth::H_TICKET, chunk, ChunkRef, Manifest};
use iroh::Endpoint;
use std::{
    collections::{BTreeMap, HashMap, HashSet}, fs::{self, File}, io::{Seek, SeekFrom, Write}, path::PathBuf,
    sync::{Arc, Mutex}, time::Duration,
};

#[derive(Clone, Copy, PartialEq)]
enum St { Todo, Busy, Done }

struct Inner {
    st: Vec<St>,
    /// Parçaya sahip bağlı eş sayısı: en nadir olan önce iner.
    avail: Vec<u32>,
    left: usize,
    done_bytes: u64,
    from_server: u64,
    from_peers: BTreeMap<String, u64>,
    fatal: Option<String>,
    connected: usize,
    via_relay: u64,
}

pub struct Job {
    pub chunks: Vec<ChunkRef>,
    targets: HashMap<String, Vec<(Arc<PathBuf>, u64)>>,
    pub staged: Vec<String>,
    pub total: u64,
    inner: Mutex<Inner>,
    store: Arc<Store>,
}

#[derive(Clone, Default)]
pub struct Stats {
    pub done: u64,
    pub from_server: u64,
    pub from_peers: BTreeMap<String, u64>,
    pub left: usize,
    pub connected: usize,
    pub via_relay: u64,
    pub fatal: Option<String>,
}

/// Yerel dosyaları tarar; aynı kalanları atlar, değişenleri eldeki parçalardan
/// kurmaya başlar ve geriye yalnızca indirilmesi gerekenleri bırakır.
pub fn prepare(i: &Install, m: &Manifest, digest: [u8; 32], store: Arc<Store>) -> Result<Job> {
    let root = i.stage_dir(m.sequence).join("files");
    // Yarım kalmış eski sürüm hazırlıkları artık gereksiz.
    if let Ok(rd) = fs::read_dir(i.state.join("staging")) {
        for e in rd.flatten().filter(|e| e.file_name() != m.sequence.to_string().as_str()) {
            let _ = fs::remove_dir_all(e.path());
        }
    }
    let _ = fs::remove_file(i.state.join("ready.json"));

    let mut names: Vec<String> = m.files.iter().map(|f| f.path.clone()).collect();
    names.extend(i.installed().into_iter().flat_map(|(_, o)| o.files).map(|f| f.path));
    let mut seen = HashSet::new();
    let mut local: HashMap<String, Vec<ChunkRef>> = HashMap::new();
    for n in names {
        let p = i.file(&n);
        if seen.insert(n.to_lowercase()) && p.is_file() {
            if let Ok(c) = chunk::split_file(&p, |_, _| Ok(())) {
                store.add_file(p, &c);
                local.insert(n, c);
            }
        }
    }

    let mut done: HashSet<String> = HashSet::new();
    let mut targets: HashMap<String, Vec<(Arc<PathBuf>, u64)>> = HashMap::new();
    let mut staged = Vec::new();
    for f in &m.files {
        if local.get(&f.path) == Some(&f.chunks) {
            done.extend(f.chunks.iter().map(|c| c.hash.clone()));
            continue;
        }
        staged.push(f.path.clone());
        let p = Arc::new(root.join(&f.path));
        fs::create_dir_all(p.parent().unwrap())?;
        let resume = fs::metadata(&*p).is_ok_and(|x| x.len() == f.size);
        if !resume {
            File::create(&*p)?.set_len(f.size)?;
        }
        let mut off = 0;
        for c in &f.chunks {
            if resume && read_at(&p, off, c.len).is_some_and(|d| chunk::hash(&d) == c.hash) {
                store.add(&c.hash, &p, off, c.len);
                done.insert(c.hash.clone());
            } else {
                targets.entry(c.hash.clone()).or_default().push((p.clone(), off));
            }
            off += c.len as u64;
        }
    }
    let chunks = m.unique_chunks();
    let job = Job {
        total: chunks.iter().map(|c| c.len as u64).sum(),
        inner: Mutex::new(Inner {
            st: vec![St::Todo; chunks.len()], avail: vec![0; chunks.len()], left: chunks.len(),
            done_bytes: 0, from_server: 0, from_peers: BTreeMap::new(), fatal: None, connected: 0, via_relay: 0,
        }),
        chunks, targets, staged, store: store.clone(),
    };
    // Elde zaten olan parçaları (başka dosyada da olsa) yerlerine kopyala.
    for (n, c) in job.chunks.iter().enumerate() {
        let have = if !job.targets.contains_key(&c.hash) {
            done.contains(&c.hash)
        } else if let Some(d) = store.read(&c.hash) {
            job.write(c, &d)?;
            true
        } else {
            false
        };
        if have {
            let mut g = job.inner.lock().unwrap();
            g.st[n] = St::Done;
            g.left -= 1;
            g.done_bytes += c.len as u64;
        }
    }
    store.add_swarm(digest, m);
    Ok(job)
}

/// Alınmış ama bitmemiş parça; düşerse parça yeniden sıraya girer.
struct Claim<'a> { job: &'a Job, n: usize }

impl Drop for Claim<'_> {
    fn drop(&mut self) {
        let mut g = self.job.inner.lock().unwrap();
        if g.st[self.n] == St::Busy {
            g.st[self.n] = St::Todo;
        }
    }
}

impl Job {
    fn write(&self, c: &ChunkRef, data: &[u8]) -> Result<()> {
        for (p, off) in self.targets.get(&c.hash).into_iter().flatten() {
            let mut f = File::options().write(true).open(&**p)?;
            f.seek(SeekFrom::Start(*off))?;
            f.write_all(data)?;
            self.store.add(&c.hash, p, *off, c.len);
        }
        Ok(())
    }

    fn claim(&self, have: Option<&[bool]>) -> Option<Claim<'_>> {
        let mut g = self.inner.lock().unwrap();
        if g.fatal.is_some() { return None }
        let start = u64::from_le_bytes(dalga_core::random_bytes()) as usize % g.st.len().max(1);
        let n = (0..g.st.len()).map(|k| (k + start) % g.st.len())
            .filter(|&k| g.st[k] == St::Todo && have.is_none_or(|h| h[k]))
            .min_by_key(|&k| g.avail[k])?;
        g.st[n] = St::Busy;
        Some(Claim { job: self, n })
    }

    /// Parçayı doğrulayıp yazar. `false`: kaynak bozuk veri gönderdi.
    async fn accept(self: &Arc<Self>, n: usize, data: Vec<u8>, peer: Option<&str>) -> bool {
        let job = self.clone();
        let res = tokio::task::spawn_blocking(move || {
            let c = &job.chunks[n];
            let len = data.len() as u64;
            if len != c.len as u64 || chunk::hash(&data) != c.hash { return Ok(None) }
            job.write(c, &data).map(|_| Some(len))
        }).await;
        let mut g = self.inner.lock().unwrap();
        match res {
            Ok(Ok(Some(len))) => {
                if g.st[n] != St::Done {
                    g.st[n] = St::Done;
                    g.left -= 1;
                    g.done_bytes += len;
                    match peer {
                        Some(p) => *g.from_peers.entry(p.into()).or_default() += len,
                        None => g.from_server += len,
                    }
                }
                true
            }
            Ok(Ok(None)) => false,
            Ok(Err(e)) => { g.fatal = Some(format!("diske yazılamadı: {e:#}")); true }
            Err(e) => { g.fatal = Some(e.to_string()); true }
        }
    }

    pub fn stats(&self) -> Stats {
        let g = self.inner.lock().unwrap();
        Stats {
            done: g.done_bytes, from_server: g.from_server, from_peers: g.from_peers.clone(),
            left: g.left, connected: g.connected, via_relay: g.via_relay, fatal: g.fatal.clone(),
        }
    }

    pub fn finished(&self) -> bool { self.inner.lock().unwrap().left == 0 }
}

pub enum PeerEnd { Lost, Corrupt }

/// Bağlı eş sayacını ve bulunurluk sayımını, görev iptal edilse bile geri alır.
struct Seat<'a> { job: &'a Job, have: Mutex<Vec<bool>> }

impl Drop for Seat<'_> {
    fn drop(&mut self) {
        let mut g = self.job.inner.lock().unwrap();
        g.connected -= 1;
        for (n, h) in self.have.lock().unwrap().iter().enumerate() {
            if *h { g.avail[n] -= 1 }
        }
    }
}

pub async fn peer(job: Arc<Job>, ep: Endpoint, app: String, id: String, addr: String, digest: [u8; 32]) -> PeerEnd {
    let Ok(conn) = net::connect(&ep, &app, &id, &addr).await else { return PeerEnd::Lost };
    job.inner.lock().unwrap().connected += 1;
    let seat = Seat { job: &job, have: Mutex::new(vec![false; job.chunks.len()]) };
    let mut end = PeerEnd::Lost;
    while !job.finished() {
        let bits = match net::ask(&conn, 1, &digest, job.chunks.len() / 8 + 1).await {
            Ok(Answer::Data(b)) if b.len() == job.chunks.len().div_ceil(8) => b,
            Ok(Answer::Data(_)) => { end = PeerEnd::Corrupt; break }
            Ok(_) => { tokio::time::sleep(Duration::from_secs(3)).await; continue }
            Err(_) => break,
        };
        {
            let mut g = job.inner.lock().unwrap();
            let mut have = seat.have.lock().unwrap();
            for n in 0..have.len() {
                let now = bits[n / 8] & (1 << (n % 8)) != 0;
                if now && !have[n] { g.avail[n] += 1 }
                if !now && have[n] { g.avail[n] -= 1 }
                have[n] = now;
            }
        }
        // Eş başına üç koldan indir; bitince haritayı tazele.
        let lane = |extra: bool| { let (conn, seat, job, id) = (&conn, &seat, &job, &id); async move {
            loop {
                // Aktarma sunucusu yavaştır; oradan tek kol yeter.
                if extra && net::via_relay(conn) { return Ok(()) }
                let claim = { let h = seat.have.lock().unwrap(); job.claim(Some(&h)) };
                let Some(claim) = claim else { return Ok(()) };
                let n = claim.n;
                let hash: [u8; 32] = hex::decode(&job.chunks[n].hash).unwrap().try_into().unwrap();
                match net::ask(conn, 2, &hash, chunk::MAX).await {
                    Ok(Answer::Data(d)) => {
                        let len = d.len() as u64;
                        if !job.accept(n, d, Some(id)).await { return Err(PeerEnd::Corrupt) }
                        if net::via_relay(conn) { job.inner.lock().unwrap().via_relay += len }
                    }
                    Ok(Answer::Missing) => {
                        let mut g = job.inner.lock().unwrap();
                        let mut h = seat.have.lock().unwrap();
                        if h[n] { h[n] = false; g.avail[n] -= 1 }
                    }
                    Ok(Answer::Busy) => { drop(claim); tokio::time::sleep(Duration::from_millis(700)).await }
                    Err(_) => return Err(PeerEnd::Lost),
                }
            }
        } };
        if let Err(e) = tokio::try_join!(lane(false), lane(true), lane(true)) { end = e; break }
        if !job.finished() { tokio::time::sleep(Duration::from_secs(1)).await }
    }
    drop(seat);
    conn.close(0u32.into(), b"bitti");
    end
}

/// Sunucudan indiren kol. Bilet yoksa bekler.
pub async fn origin(job: Arc<Job>, http: reqwest::Client, base: String, ticket: Arc<Mutex<Option<String>>>) {
    while !job.finished() {
        let t = ticket.lock().unwrap().clone();
        let claim = t.as_ref().and_then(|_| job.claim(None));
        let (Some(t), Some(claim)) = (t, claim) else {
            tokio::time::sleep(Duration::from_millis(300)).await;
            continue;
        };
        let n = claim.n;
        let get = async {
            let r = http.get(format!("{base}/chunk/{}", job.chunks[n].hash)).header(H_TICKET, &t).send().await?;
            if r.status() == reqwest::StatusCode::FORBIDDEN {
                ticket.lock().unwrap().take_if(|x| *x == t);
            }
            let r = r.error_for_status()?;
            ensure!(r.content_length().unwrap_or(0) <= chunk::MAX as u64, "parça çok büyük");
            Ok(r.bytes().await?.to_vec())
        };
        let ok = match get.await {
            Ok(d) => job.accept(n, d, None).await,
            Err(_) => false,
        };
        drop(claim);
        if !ok { tokio::time::sleep(Duration::from_secs(3)).await }
    }
}
