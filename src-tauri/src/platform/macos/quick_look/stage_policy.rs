//! Admission and restart rules shared by the native adapter and portable tests.
use super::MAX_QUICK_LOOK_STAGE_BYTES;
use std::time::{Duration, SystemTime};

pub(super) const STALE_PENDING_AGE: Duration = Duration::from_secs(10 * 60);
pub(super) const MAX_STAGES: usize = 128;

pub(super) fn is_stage_name(name: &str) -> bool {
    let Some(id) = name
        .strip_prefix(".pending-")
        .or_else(|| name.strip_prefix(".gated-"))
    else {
        return false;
    };
    uuid::Uuid::try_parse(id)
        .is_ok_and(|uuid| uuid.get_version_num() == 4 && uuid.to_string() == id)
}

pub(super) fn is_source_name(name: &[u8]) -> bool {
    (name == b"input" || name.starts_with(b"input."))
        && name.len() <= 255
        && !name.contains(&0)
        && !name.contains(&b'/')
}

pub(super) fn stale(now: SystemTime, directory: SystemTime, source: SystemTime) -> bool {
    now.duration_since(directory.max(source))
        .is_ok_and(|age| age >= STALE_PENDING_AGE)
}

#[derive(Default)]
pub(super) struct StageBudget {
    pub entries: usize,
    pub bytes: u64,
}

impl StageBudget {
    // Charge a reservation even during a partial write and while its owner holds the lock.
    pub fn retain(&mut self, reserved: u64) {
        self.entries = self.entries.saturating_add(1);
        self.bytes = self.bytes.saturating_add(reserved);
    }

    pub fn admits(&self, bytes: u64) -> bool {
        self.entries < MAX_STAGES
            && self
                .bytes
                .checked_add(bytes)
                .is_some_and(|total| total <= MAX_QUICK_LOOK_STAGE_BYTES)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Object {
    pub device: u64,
    pub inode: u64,
    pub owner: u32,
    pub mode: u32,
    pub links: u64,
}

impl Object {
    pub fn owned(self, uid: u32, device: u64, inode: u64, directory: bool) -> bool {
        // Exact POSIX type and private permissions. Never accept a link or special file as data.
        self.owner == uid
            && self.device == device
            && self.inode == inode
            && self.mode == if directory { 0o040700 } else { 0o100600 }
            && (directory || self.links == 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_candidates_require_generated_names_and_a_single_safe_leaf() {
        let id = "aceefeee-c514-4a77-8137-2c8ea1d97f28";
        for prefix in [".pending-", ".gated-"] {
            assert!(is_stage_name(&format!("{prefix}{id}")));
            assert!(!is_stage_name(&format!("{prefix}{id}/other")));
            assert!(!is_stage_name(&format!("{prefix}legacy-{id}")));
            assert!(!is_stage_name(&format!("{prefix}foreign")));
        }
        assert!(!is_stage_name(id));
        assert!(is_source_name(b"input.docx"));
        assert!(is_source_name(b"input"));
        for name in [
            b"../outside".as_slice(),
            b"input.a/b",
            b"input.\0x",
            b"output",
        ] {
            assert!(!is_source_name(name));
        }
    }

    #[test]
    fn stage_cleanup_requires_a_matching_private_physical_object() {
        let file = Object {
            device: 9,
            inode: 8,
            owner: 501,
            mode: 0o100600,
            links: 1,
        };
        assert!(file.owned(501, 9, 8, false));
        for changed in [
            Object { device: 2, ..file },
            Object { inode: 6, ..file },
            Object { owner: 502, ..file },
            Object {
                mode: 0o120600,
                ..file
            },
            Object {
                mode: 0o100644,
                ..file
            },
            Object { links: 2, ..file },
        ] {
            assert!(!changed.owned(501, 9, 8, false));
        }
        let directory = Object {
            mode: 0o040700,
            links: 3,
            ..file
        };
        assert!(directory.owned(501, 9, 8, true));
        assert!(!directory.owned(501, 9, 8, false));
    }

    #[test]
    fn stage_age_uses_latest_write_and_refuses_clock_rollback() {
        let start = SystemTime::UNIX_EPOCH + STALE_PENDING_AGE;
        let now = start + STALE_PENDING_AGE;
        assert!(stale(now, start, start));
        assert!(!stale(now, start, start + Duration::from_secs(1)));
        assert!(!stale(now, now, start));
        assert!(!stale(start, start, now));
    }

    #[test]
    fn stage_admission_bounds_all_reservations_without_evicting_active_sources() {
        let mut budget = StageBudget::default();
        assert!(budget.admits(MAX_QUICK_LOOK_STAGE_BYTES));
        budget.retain(MAX_QUICK_LOOK_STAGE_BYTES - 1);
        assert!(budget.admits(1));
        assert!(!budget.admits(2));
        budget.retain(u64::MAX);
        assert!(!budget.admits(1));
        let mut empty_stages = StageBudget::default();
        for _ in 0..MAX_STAGES {
            assert!(empty_stages.admits(0));
            empty_stages.retain(0);
        }
        assert!(!empty_stages.admits(0));
    }
}
