//! A scan page contains observations only. Keep one iterator and no file
//! handles or partial hashes while waiting for the user's next request.
use super::*;
use std::time::{Duration, Instant};

pub(super) const CANCELLED: &str = "sync_cancelled";
pub(super) const PAGE_FULL: &str = "sync_read_limit";
pub(super) const TIME_LIMIT: &str = "sync_time_limit";

pub(super) struct PageBudget {
    pub remaining: u64,
    pub deadline: Instant,
}

impl PageBudget {
    pub fn new() -> Self {
        Self {
            // Both trees share one allowance. A pair at the file limit fits.
            remaining: 2 * crate::file_workspace::integration::COMPARE_MAX_FILE_BYTES,
            deadline: Instant::now() + Duration::from_secs(30),
        }
    }

    pub fn expired(&self) -> bool {
        Instant::now() >= self.deadline
    }

    pub fn check(&self, cancel: &AtomicBool) -> Result<(), String> {
        if cancel.load(Ordering::Acquire) {
            return Err(CANCELLED.into());
        }
        if self.expired() {
            return Err(TIME_LIMIT.into());
        }
        Ok(())
    }
}

struct Folder {
    side: usize,
    parent: PathBuf,
    depth: usize,
    before: PhysicalFileIdentity,
    entries: std::iter::Peekable<fs::ReadDir>,
}

pub(super) struct Scan {
    pub roots: [Root; 2],
    pub paths: [PathBuf; 2],
    pub key: String,
    pub cancel: Arc<AtomicBool>,
    pub trees: [BTreeMap<String, Stamp>; 2],
    pub hidden: [usize; 2],
    pub verified_bytes: u64,
    initial: [PhysicalFileIdentity; 2],
    pending: Vec<(usize, PathBuf, usize)>,
    active: Option<Folder>,
}

impl Scan {
    pub fn new(
        runtime: &FileWorkspaceRuntime,
        roots: [Root; 2],
        cancel: Arc<AtomicBool>,
    ) -> Result<Self, String> {
        let paths = [resolve(runtime, &roots[0])?, resolve(runtime, &roots[1])?];
        let key = pair_key(&paths)?;
        let initial = [object(&paths[0])?, object(&paths[1])?];
        Ok(Self {
            roots,
            paths,
            key,
            cancel,
            initial,
            trees: Default::default(),
            hidden: [0, 0],
            verified_bytes: 0,
            pending: vec![(1, PathBuf::new(), 0), (0, PathBuf::new(), 0)],
            active: None,
        })
    }

    pub fn has_more(&self) -> bool {
        self.active.is_some() || !self.pending.is_empty()
    }

    pub fn count(&self) -> usize {
        self.trees.iter().map(|t| t.len()).sum()
    }

    fn check_roots(&self, runtime: &FileWorkspaceRuntime) -> Result<(), String> {
        for (i, root) in self.roots.iter().enumerate() {
            if resolve(runtime, root)? != self.paths[i]
                || object(&self.paths[i])? != self.initial[i]
            {
                return Err(STALE.into());
            }
        }
        if pair_key(&self.paths)? != self.key {
            return Err(STALE.into());
        }
        Ok(())
    }

    pub fn advance(
        &mut self,
        runtime: &FileWorkspaceRuntime,
        page: &mut PageBudget,
    ) -> Result<(), String> {
        page.check(&self.cancel)?;
        let resumed = self.count() > 0;
        if resumed {
            self.check_roots(runtime)?;
            if let Some(folder) = &self.active {
                let path = self.paths[folder.side].join(&folder.parent);
                VerifiedDirectory::open_existing(&path).map_err(|_| STALE)?;
                if object(&path)? != folder.before {
                    return Err(STALE.into());
                }
            }
        }
        loop {
            page.check(&self.cancel)?;
            if self.active.is_none() {
                let Some((side, parent, depth)) = self.pending.pop() else {
                    break;
                };
                if depth > 128 {
                    return Err("sync_depth".into());
                }
                let path = self.paths[side].join(&parent);
                VerifiedDirectory::open_existing(&path).map_err(|_| STALE)?;
                let before = object(&path)?;
                let volume = self.initial[side]
                    .platform_volume_id
                    .as_ref()
                    .ok_or(STALE)?;
                if before.platform_volume_id.as_ref() != Some(volume) {
                    return Err(STALE.into());
                }
                if depth > 0 {
                    let observed = self.trees[side]
                        .get(&utf8_relative_path(&parent)?)
                        .ok_or(STALE)?;
                    if observed.object != object_key(&before)?
                        || observed.modified != before.modified_ns
                    {
                        return Err(STALE.into());
                    }
                }
                self.active = Some(Folder {
                    side,
                    parent,
                    depth,
                    before,
                    entries: fs::read_dir(&path).map_err(|_| STALE)?.peekable(),
                });
            }
            let folder = self.active.as_mut().ok_or(STALE)?;
            let side = folder.side;
            let Some(entry) = folder.entries.peek() else {
                if folder.before != object(&self.paths[side].join(&folder.parent))? {
                    return Err(STALE.into());
                }
                self.active = None;
                continue;
            };
            let entries = &mut self.trees[side];
            if entries.len() + self.hidden[side] >= LIMIT_ROWS {
                return Err("sync_capacity".into());
            }
            let child = entry.as_ref().map_err(|_| STALE)?.path();
            let name = utf8_file_name(&child)?;
            let meta = fs::symlink_metadata(&child).map_err(|_| STALE)?;
            // Hidden subtrees never enter a plan. A hidden counterpart still
            // blocks an individual step at revalidation.
            if crate::file_workspace::browse::is_hidden_entry(&name, &meta) {
                self.hidden[side] += 1;
            } else {
                if name.trim() != name || name.contains(['/', '\\']) {
                    return Err(STALE.into());
                }
                validate_safe_file_name(&name)?;
                let relative = folder.parent.join(name);
                // Peek until the full digest succeeds, so a page boundary
                // never consumes or silently skips the deferred entry.
                let item = read_stamp(&child, &self.cancel, Some(page))?.ok_or(STALE)?;
                if item.directory {
                    self.pending
                        .push((side, relative.clone(), folder.depth + 1));
                }
                self.verified_bytes += item.bytes;
                if entries
                    .insert(utf8_relative_path(&relative)?, item)
                    .is_some()
                {
                    return Err("sync_capacity".into());
                }
            }
            let _ = folder.entries.next();
        }
        self.check_roots(runtime)?;
        for (side, entries) in self.trees.iter_mut().enumerate() {
            for (name, stamp) in entries {
                page.check(&self.cancel)?;
                if resumed {
                    let actual = object(&self.paths[side].join(name))?;
                    if stamp.object != object_key(&actual)?
                        || stamp.modified != actual.modified_ns
                        || (!stamp.directory
                            && (stamp.bytes != actual.size || actual.link_count != Some(1)))
                    {
                        return Err(STALE.into());
                    }
                }
                // Directory mtime only guards the walk. It is not part of
                // the durable baseline or subsequent step validation.
                if stamp.directory {
                    stamp.modified = None;
                }
            }
        }
        Ok(())
    }
}
