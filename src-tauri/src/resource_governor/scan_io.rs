//! Foreground Browse does not acquire a managed-scan lease. Signal its
//! short-lived metadata demand without contending on the scheduler mutex.
use super::WorkClass;
use std::sync::atomic::{AtomicUsize, Ordering};

#[cfg(windows)]
static BROWSE_READS: AtomicUsize = AtomicUsize::new(0);

pub(crate) struct BrowseRead<'a>(&'a AtomicUsize);

impl<'a> BrowseRead<'a> {
    fn begin(reads: &'a AtomicUsize) -> Self {
        reads.fetch_add(1, Ordering::Relaxed);
        Self(reads)
    }
}

impl Drop for BrowseRead<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

#[cfg(windows)]
pub(crate) fn browse_read() -> BrowseRead<'static> {
    BrowseRead::begin(&BROWSE_READS)
}

#[cfg(windows)]
pub(crate) fn traversal_priority(
    class: WorkClass,
) -> Option<crate::platform::windows::qos::BackgroundIo> {
    if class == WorkClass::Background {
        let mode = crate::platform::windows::qos::BackgroundIo::enter();
        #[cfg(all(test, feature = "performance-test-tauri"))]
        if mode.is_some() {
            activity::PRIORITY.fetch_add(1, Ordering::Relaxed);
        }
        mode
    } else {
        None
    }
}

// Checking once per 128 children can miss an entire foreground page:
// a single Windows metadata lookup can itself take hundreds of microseconds.
// Check before each item but grant a small, non-preemptible chunk after a
// yield. This bounds the backoff even if a pane scrolls continuously.
const PROGRESS_CHUNK: usize = 16;

fn should_yield(class: WorkClass, remaining: &mut usize, reads: &AtomicUsize) -> bool {
    if class != WorkClass::Background || reads.load(Ordering::Relaxed) == 0 {
        *remaining = 0;
        return false;
    }
    if *remaining != 0 {
        *remaining -= 1;
        return false;
    }
    *remaining = PROGRESS_CHUNK - 1;
    true
}

#[cfg(windows)]
pub(crate) fn scan_checkpoint(class: WorkClass) -> impl FnMut() {
    let mut remaining = 0;
    move || {
        if should_yield(class, &mut remaining, &BROWSE_READS) {
            // One bounded sleep per admitted chunk, never wait for the UI
            // to become idle. No database, scheduler or Browse lock is held.
            #[cfg(all(test, feature = "performance-test-tauri"))]
            crate::resource_governor::scan_io::activity::BACKOFF
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            std::thread::sleep(std::time::Duration::from_millis(8));
        }
    }
}

// Process-wide progress markers for the isolated managed scan benchmark.
// Never take scanner locks or sample the filesystem from the Browse thread.
#[cfg(all(test, feature = "performance-test-tauri"))]
pub(crate) mod activity {
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

    pub const NAMES: [&str; 7] = [
        "filter_children",
        "walker_results",
        "backoffs_started",
        "background_mode_entered",
        "persist_started",
        "persist_finished",
        "immediate_begin_completed_us",
    ];
    pub static FILTER: AtomicUsize = AtomicUsize::new(0);
    pub static WALK: AtomicUsize = AtomicUsize::new(0);
    pub static BACKOFF: AtomicUsize = AtomicUsize::new(0);
    pub static PRIORITY: AtomicUsize = AtomicUsize::new(0);
    pub static PERSIST: AtomicUsize = AtomicUsize::new(0);
    pub static FINISH: AtomicUsize = AtomicUsize::new(0);
    pub static BEGIN_US: AtomicUsize = AtomicUsize::new(0);

    pub fn snapshot() -> [usize; NAMES.len()] {
        [
            &FILTER, &WALK, &BACKOFF, &PRIORITY, &PERSIST, &FINISH, &BEGIN_US,
        ]
        .map(|v| v.load(Relaxed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_responds_to_the_next_item_and_preserves_progress() {
        let reads = AtomicUsize::new(0);
        let mut remaining = 0;
        let mut checkpoint = || should_yield(WorkClass::Background, &mut remaining, &reads);
        for _ in 0..7 {
            assert!(!checkpoint());
        }
        let first = BrowseRead::begin(&reads);
        let second = BrowseRead::begin(&reads);
        assert!(checkpoint());
        drop(first);
        for _ in 1..PROGRESS_CHUNK {
            assert!(!checkpoint());
        }
        assert!(checkpoint());
        drop(second);
        assert!(!checkpoint());
        // A new foreground burst must not inherit an unrelated chunk.
        let _next = BrowseRead::begin(&reads);
        assert!(checkpoint());
    }

    #[test]
    fn interactive_and_foreground_work_do_not_back_off() {
        let reads = AtomicUsize::new(0);
        let _read = BrowseRead::begin(&reads);
        for class in [WorkClass::Foreground, WorkClass::Interactive] {
            let mut remaining = 0;
            for _ in 0..=PROGRESS_CHUNK {
                assert!(!should_yield(class, &mut remaining, &reads));
            }
        }
    }
}
