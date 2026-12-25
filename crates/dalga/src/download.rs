//! Eksik parçaların bulunması, sıralanması ve gelenlerin doğrulanıp yazılması.
use crate::{http::Http, state::Install, store::{read_at, Store}, sync::Mutex};
use anyhow::{ensure, Context, Result};
use dalga_core::{api::H_TICKET, ChunkRef, Manifest, Sha, CHUNK_MAX};
use std::{
    collections::{BTreeMap, HashMap}, fs::{self, File}, path::PathBuf,
    sync::{atomic::{AtomicBool, Ordering}, Arc}, time::Duration,
};

#[derive(Clone, Copy, PartialEq)]
enum St {
    Todo,
    /// Kaç kaynaktan birden indiriliyor?
    Busy(u8),
    /// Tamamı geldi, SHA-256 denetimini ve yazılmayı bekliyor.
    Landed,
    Done,
}

struct Inner {
    st: Vec<St>,
    /// Parçaya sahip bağlı eş sayısı: en nadir olan önce iner.
    avail: Vec<u32>,
    todo: usize,
    left: usize,
    done: u64,
    from_server: u64,
    from_peers: BTreeMap<String, u64>,
    fatal: Option<String>,
}

pub struct Job {
    pub chunks: Vec<ChunkRef>,
    targets: HashMap<Sha, Vec<(Arc<PathBuf>, u64)>>,
    files: Mutex<HashMap<Arc<PathBuf>, Arc<File>>>,
    /// Değişen dosyalar.
    pub staged: Vec<String>,
    /// İndirilmesi gereken bayt: elde olan parçalar sayılmaz.
    pub total: u64,
    inner: Mutex<Inner>,
    store: Arc<Store>,
    pub stop: AtomicBool,
}

#[derive(Clone, Default)]
pub struct Stats {
    pub done: u64,
    pub from_server: u64,
    pub from_peers: BTreeMap<String, u64>,
    pub fatal: Option<String>,
}

/// Değişen dosyaları belirler, içlerindeki tanıdık parçaları eski dosyalardan kopyalar ve
/// geriye yalnızca indirilmesi gerekenleri bırakır.
pub fn prepare(i: &Install, m: &Manifest, digest: Sha, store: Arc<Store>, stop: &AtomicBool) -> Result<Job> {
    let root = i.stage_dir(m.sequence).join("files");
    // Yarım kalmış eski hazırlıklar artık gereksiz. Kurulmayı bekleyen sürüm ise durur:
    // program bu indirme bitmeden kapanırsa hiç değilse o kurulur.
    let ready = i.ready().map_or(0, |(_, m)| m.sequence);
    if let Ok(rd) = fs::read_dir(i.state.join("staging")) {
        for e in rd.flatten().filter(|e| ![m.sequence, ready].iter().any(|s| e.file_name() == s.to_string().as_str())) {
            let _ = fs::remove_dir_all(e.path());
        }
    }

    let old = i.installed().map(|(_, m)| m);
    let old: HashMap<&str, &[ChunkRef]> = old.iter().flat_map(|m| &m.files).map(|f| (&*f.path, &*f.chunks)).collect();
    let mut targets: HashMap<Sha, Vec<(Arc<PathBuf>, u64)>> = HashMap::new();
    let mut staged = Vec::new();
    for f in &m.files {
        // Yeni sürümde değişmeyen dosyaya, kullanıcı elle değiştirmiş olsa bile dokunulmaz.
        if (f.keep || old.get(&*f.path) == Some(&&*f.chunks)) && i.file(&f.path).is_file() { continue }
        staged.push(f.path.clone());
        let p = Arc::new(root.join(&f.path));
        fs::create_dir_all(p.parent().unwrap())?;
        let resume = fs::metadata(&*p).is_ok_and(|x| x.len() == f.size);
        if !resume {
            let new = File::create(&*p)?;
            sparse(&new);
            new.set_len(f.size)?;
        }
        let mut off = 0;
        for c in &f.chunks {
            ensure!(!stop.load(Ordering::Relaxed), "durduruldu");
            // Önceki denemede inmiş parçalar da SHA-256 ile denetlenir.
            if resume && read_at(&p, off, c.len).is_some_and(|d| Sha::of(&d) == c.hash) {
                store.add(c.hash, &p, off, c.len);
            } else {
                targets.entry(c.hash).or_default().push((p.clone(), off));
            }
            off += c.len as u64;
        }
    }
    let chunks = m.unique_chunks();
    let mut job = Job {
        total: 0,
        inner: Mutex::new(Inner {
            st: vec![St::Done; chunks.len()], avail: vec![0; chunks.len()], todo: 0, left: 0,
            done: 0, from_server: 0, from_peers: BTreeMap::new(), fatal: None,
        }),
        chunks, targets, staged, store: store.clone(), files: Default::default(), stop: false.into(),
    };
    for (n, c) in job.chunks.iter().enumerate() {
        if !job.targets.contains_key(&c.hash) { continue }
        ensure!(!stop.load(Ordering::Relaxed), "durduruldu");
        if let Some(d) = store.read(&c.hash) {
            job.write(c, &d)?;
        } else {
            let mut g = job.inner.lock();
            g.st[n] = St::Todo;
            g.todo += 1;
            g.left += 1;
            job.total += c.len as u64;
        }
    }
    store.add_swarm(digest, m);
    Ok(job)
}

/// Büyük dosyanın sonuna yazmak, NTFS'in arayı sıfırla doldurmasını beklemesin.
fn sparse(_f: &File) {
    #[cfg(windows)]
    unsafe {
        use std::{os::windows::io::AsRawHandle, ptr::{null, null_mut}};
        let mut n = 0;
        windows_sys::Win32::System::IO::DeviceIoControl(_f.as_raw_handle(), windows_sys::Win32::System::Ioctl::FSCTL_SET_SPARSE,
            null(), 0, null_mut(), 0, &mut n, null_mut());
    }
}

fn write_at(f: &File, mut data: &[u8], mut off: u64) -> std::io::Result<()> {
    while !data.is_empty() {
        #[cfg(windows)]
        let n = std::os::windows::fs::FileExt::seek_write(f, data, off)?;
        #[cfg(unix)]
        let n = std::os::unix::fs::FileExt::write_at(f, data, off)?;
        if n == 0 { return Err(std::io::ErrorKind::WriteZero.into()) }
        (data, off) = (&data[n..], off + n as u64);
    }
    Ok(())
}

impl Job {
    fn write(&self, c: &ChunkRef, data: &[u8]) -> Result<()> {
        for (p, off) in self.targets.get(&c.hash).into_iter().flatten() {
            // Her parça için dosyayı açıp kapatmak, virüs tarayıcısını da her seferinde uyandırır.
            let known = self.files.lock().get(p).cloned();
            let f = match known {
                Some(f) => f,
                None => {
                    let f = Arc::new(File::options().write(true).open(&**p)?);
                    let mut all = self.files.lock();
                    if all.len() >= 64 { all.clear() }
                    all.insert(p.clone(), f.clone());
                    f
                }
            };
            write_at(&f, data, *off)?;
            self.store.add(c.hash, p, *off, c.len);
        }
        Ok(())
    }

    /// İndirilecek bir parça seçer. `have`: kaynağın sahip oldukları (sunucuda hepsi var).
    /// Yeni parça kalmadıysa, `mine` olmayan ve hâlâ beklenen birini ikinci kaynaktan da ister;
    /// böylece son parçalar yavaş bir eşe takılmaz.
    pub fn claim(&self, have: Option<&[bool]>, mine: impl Fn(usize) -> bool) -> Option<usize> {
        let mut g = self.inner.lock();
        if g.fatal.is_some() || g.left == 0 || self.stop.load(Ordering::Relaxed) { return None }
        let len = g.st.len();
        let start = dalga_core::random_below(len);
        let owns = |k: usize| have.is_none_or(|h| h[k]);
        let order = || (0..len).map(|k| (k + start) % len);
        if g.todo > 0 {
            let n = order().filter(|&k| g.st[k] == St::Todo && owns(k)).min_by_key(|&k| g.avail[k])?;
            g.st[n] = St::Busy(1);
            g.todo -= 1;
            return Some(n);
        }
        have?;
        let n = order().find(|&k| g.st[k] == St::Busy(1) && owns(k) && !mine(k))?;
        g.st[n] = St::Busy(2);
        Some(n)
    }

    /// Alınmış ama tamamlanamamış parçayı yeniden sıraya koyar.
    pub fn release(&self, n: usize) {
        let mut g = self.inner.lock();
        g.st[n] = match g.st[n] {
            St::Busy(1) => { g.todo += 1; St::Todo }
            St::Busy(k) => St::Busy(k - 1),
            s => s,
        };
    }

    /// Parçanın tamamı geldi; doğrulanana kadar kimse yeniden istemesin.
    pub fn landed(&self, n: usize) {
        let s = &mut self.inner.lock().st[n];
        if let St::Busy(_) = *s { *s = St::Landed }
    }

    /// Bu parçayı beklemeye gerek kalmadı mı?
    pub fn is_done(&self, n: usize) -> bool { matches!(self.inner.lock().st[n], St::Done | St::Landed) }

    pub fn seen(&self, n: usize, add: bool) {
        let mut g = self.inner.lock();
        if add { g.avail[n] += 1 } else { g.avail[n] = g.avail[n].saturating_sub(1) }
    }

    /// Parçanın SHA-256'sı tutuyorsa yazar. `false`: kaynak bozuk ya da sahte veri gönderdi.
    pub fn accept(&self, n: usize, data: &[u8], peer: Option<&str>) -> bool {
        let c = &self.chunks[n];
        if data.len() != c.len as usize || Sha::of(data) != c.hash {
            let mut g = self.inner.lock();
            if g.st[n] == St::Landed { g.st[n] = St::Busy(1) }
            drop(g);
            self.release(n);
            return false;
        }
        if self.inner.lock().st[n] == St::Done || self.stop.load(Ordering::Relaxed) { return true }
        let res = self.write(c, data);
        let mut g = self.inner.lock();
        if let Err(e) = res {
            g.fatal = Some(format!("diske yazılamadı: {e:#}"));
        } else if g.st[n] != St::Done {
            if g.st[n] == St::Todo { g.todo -= 1 }
            g.st[n] = St::Done;
            g.left -= 1;
            g.done += data.len() as u64;
            match peer {
                Some(p) => *g.from_peers.entry(p.into()).or_default() += data.len() as u64,
                None => g.from_server += data.len() as u64,
            }
        }
        true
    }

    pub fn stats(&self) -> Stats {
        let g = self.inner.lock();
        Stats { done: g.done, from_server: g.from_server, from_peers: g.from_peers.clone(), fatal: g.fatal.clone() }
    }

    pub fn finished(&self) -> bool { self.inner.lock().left == 0 }

    /// Açık dosyaları bırakır.
    pub fn close(&self) {
        self.stop.store(true, Ordering::Relaxed);
        self.files.lock().clear();
    }
}

/// Sunucudan indiren kol. Bilet yoksa bekler.
pub fn origin(job: &Job, http: &Http, app: &str, ticket: &Mutex<Option<String>>) {
    let nap = |ms| std::thread::sleep(Duration::from_millis(ms));
    while !job.finished() && !job.stop.load(Ordering::Relaxed) {
        let t = ticket.lock().clone();
        let (Some(t), Some(n)) = (t.as_ref(), t.as_ref().and_then(|_| job.claim(None, |_| false))) else { nap(200); continue };
        let path = format!("/v1/{app}/chunk/{}", job.chunks[n].hash);
        match http.send("GET", &path, &[(H_TICKET, t)], b"", CHUNK_MAX, Duration::from_secs(60)) {
            Ok(r) if r.code == 200 => {
                if !job.accept(n, &r.body, None) { nap(3000) }
            }
            r => {
                job.release(n);
                if r.is_ok_and(|r| r.code == 403) {
                    ticket.lock().take_if(|x| x == t);
                }
                nap(3000);
            }
        }
    }
}

/// Sunucudan küçük bir JSON alır ya da gönderir.
pub fn json<T: serde::de::DeserializeOwned>(r: crate::http::Reply) -> Result<T> {
    if r.code != 200 {
        let why = serde_json::from_slice::<dalga_core::api::ApiError>(&r.body).map(|e| e.error);
        anyhow::bail!("{}", why.unwrap_or_else(|_| format!("sunucu {} döndürdü", r.code)));
    }
    serde_json::from_slice(&r.body).context("sunucunun yanıtı anlaşılamadı")
}
