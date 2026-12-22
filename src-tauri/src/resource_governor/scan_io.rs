//! Windows background traversal shares the filesystem with interactive Browse.
//! Keep admission, cancellation and the number of workers with WorkScheduler.
//! A page request publishes a short hint without waiting for the scanner.

use super::WorkClass;
use std::sync::{
    atomic::{AtomicU64, Ordering::Relaxed},
    Arc, OnceLock,
};
use std::time::{Duration, Instant};

// Coalesce consecutive page requests, including gaps between reads. Yield at
// most one frame, then let the walker make progress even under constant input.
const PAGE_US: u64 = 16_000;
const PROGRESS_US: u64 = 4_000;
static LAST_BROWSE: AtomicU64 = AtomicU64::new(0);

fn tick() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    // Zero denotes no demand.
    START.get_or_init(Instant::now).elapsed().as_micros() as u64 + 1
}

pub(crate) fn note_browse() {
    LAST_BROWSE.fetch_max(tick(), Relaxed);
}

// The callback and the walker share one cooldown per scan. No writer,
// scheduler or Browse lock is held at either traversal checkpoint.
#[derive(Clone)]
pub(crate) struct ScanPacer(Option<Arc<AtomicU64>>);

impl ScanPacer {
    pub(crate) fn for_class(class: WorkClass) -> Self {
        Self((class == WorkClass::Background).then(|| Arc::new(AtomicU64::new(0))))
    }

    pub(crate) fn checkpoint(&self) {
        let Some(resume) = &self.0 else { return };
        let request = LAST_BROWSE.load(Relaxed);
        if request <= resume.load(Relaxed) {
            return;
        }
        let wait = pause_us(request, tick());
        if wait == 0 {
            // No clock reads on subsequent entries until a new request arrives.
            resume.fetch_max(request, Relaxed);
            return;
        }
        std::thread::sleep(Duration::from_micros(wait));
        resume.fetch_max(tick() + PROGRESS_US, Relaxed);
    }
}

fn pause_us(request: u64, now: u64) -> u64 {
    PAGE_US.saturating_sub(now.saturating_sub(request))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yield_expires_and_never_exceeds_one_frame() {
        assert_eq!(pause_us(100, 100), PAGE_US);
        assert_eq!(pause_us(100, 101), PAGE_US - 1);
        assert_eq!(pause_us(100, 100 + PAGE_US), 0);
        assert_eq!(pause_us(100, 100 + PAGE_US * 2), 0);
    }

    #[test]
    fn only_background_traversal_shares_its_own_cooldown() {
        assert!(ScanPacer::for_class(WorkClass::Foreground).0.is_none());
        let scan = ScanPacer::for_class(WorkClass::Background);
        let filter = scan.clone();
        let other = ScanPacer::for_class(WorkClass::Background);
        filter.0.unwrap().store(37, Relaxed);
        assert_eq!(scan.0.unwrap().load(Relaxed), 37);
        assert_eq!(other.0.unwrap().load(Relaxed), 0);
    }
}
