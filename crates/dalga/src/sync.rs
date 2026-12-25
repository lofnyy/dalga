//! Bizdeki bir hata, içine gömüldüğümüz programı düşürmemeli.
use std::{sync::{Condvar, Mutex as Raw, MutexGuard, PoisonError}, time::Duration};

/// Kilidi tutarken çöken bir iş parçacığından sonra da kullanılabilen Mutex.
#[derive(Default)]
pub struct Mutex<T>(Raw<T>);

impl<T> Mutex<T> {
    pub const fn new(v: T) -> Self { Self(Raw::new(v)) }
    pub fn lock(&self) -> MutexGuard<'_, T> { self.0.lock().unwrap_or_else(PoisonError::into_inner) }
}

/// Bekleyen iş parçacığını uyandırır. Kimse beklemezken çalınırsa sonraki bekleyiş hemen biter.
#[derive(Default)]
pub struct Bell { rung: Mutex<bool>, cv: Condvar }

impl Bell {
    pub fn ring(&self) {
        *self.rung.lock() = true;
        self.cv.notify_all();
    }

    pub fn wait(&self, at_most: Duration) -> bool {
        let g = self.rung.lock();
        let (mut g, _) = self.cv.wait_timeout_while(g, at_most, |r| !*r).unwrap_or_else(PoisonError::into_inner);
        std::mem::take(&mut *g)
    }
}

/// Arka plan işi: programın kendi işlerinden düşük öncelikli, küçük yığınlı.
pub fn spawn(name: &str, f: impl FnOnce() + Send + 'static) {
    let work = move || {
        #[cfg(windows)]
        unsafe {
            use windows_sys::Win32::System::Threading::*;
            SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
        }
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    };
    // İş parçacığı açılamıyorsa (bellek bitmiş) güncelleme çalışmaz ama program sürer.
    let _ = std::thread::Builder::new().name(name.into()).stack_size(512 * 1024).spawn(work);
}
