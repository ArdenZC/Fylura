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
        crate::platform::windows::qos::BackgroundIo::enter()
    } else {
        None
    }
}

// The hint is advisory. No lock, queue or wait until all panes go idle.
// Always let another chunk through, even during continuous scrolling.
const CHUNK: usize = 128;

fn should_yield(class: WorkClass, processed: usize, reads: &AtomicUsize) -> bool {
    class == WorkClass::Background
        && processed.is_multiple_of(CHUNK)
        && reads.load(Ordering::Relaxed) != 0
}

#[cfg(windows)]
pub(crate) fn scan_checkpoint(class: WorkClass) -> impl FnMut() {
    let mut processed = 0usize;
    move || {
        processed = processed.wrapping_add(1);
        if should_yield(class, processed, &BROWSE_READS) {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_background_chunks_yield_until_the_last_pane_releases() {
        let reads = AtomicUsize::new(0);
        let at_boundary = || should_yield(WorkClass::Background, CHUNK, &reads);
        assert!(!at_boundary());
        let first = BrowseRead::begin(&reads);
        let second = BrowseRead::begin(&reads);
        assert!(at_boundary());
        assert!(!should_yield(WorkClass::Foreground, CHUNK, &reads));
        assert!(!should_yield(WorkClass::Interactive, CHUNK, &reads));
        assert!(!should_yield(WorkClass::Background, CHUNK + 1, &reads));
        drop(first);
        assert!(at_boundary());
        drop(second);
        assert!(!at_boundary());
    }
}
