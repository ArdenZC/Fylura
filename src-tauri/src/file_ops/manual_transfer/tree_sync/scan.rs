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
    #[cfg(test)]
    pub max_observations: usize,
}

impl PageBudget {
    pub fn new() -> Self {
        Self {
            // Both trees share one allowance. A pair at the file limit fits.
            #[cfg(test)]
            max_observations: usize::MAX,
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
    pub verified: usize,
    resumed: bool,
    pub blocked: HashSet<String>,
    checks: Option<Vec<(usize, String)>>,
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
            verified: 0,
            resumed: false,
            blocked: HashSet::new(),
            checks: None,
            pending: vec![(1, PathBuf::new(), 0), (0, PathBuf::new(), 0)],
            active: None,
        })
    }

    pub fn observed(&self) -> usize {
        self.trees.iter().map(BTreeMap::len).sum()
    }

    pub fn phase(&self) -> &'static str {
        match self.checks.as_ref() {
            None => "enumerating",
            Some(checks) if checks.is_empty() => "revalidating",
            Some(_) => "hashing",
        }
    }

    // Scheduling hashes cannot erase observations. Finishing enumeration
    // counts as progress even if the page runs out before the first hash.
    pub fn progress(&self) -> (usize, bool, usize) {
        (
            self.observed() + self.hidden.iter().sum::<usize>(),
            self.checks.is_some(),
            self.verified,
        )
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
        let resumed = std::mem::replace(&mut self.resumed, true);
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
                let label = utf8_relative_path(&relative)?;
                let item = match read_stamp(&child, &self.cancel, Some(page), true) {
                    Ok(Some(item)) => item,
                    Err(e)
                        if matches!(
                            e.as_str(),
                            "sync_link" | "sync_file_limit" | "cloud_file_requires_download"
                        ) =>
                    {
                        let before = object(&child)?;
                        self.blocked.insert(label);
                        Stamp {
                            object: object_key(&before)?,
                            directory: false,
                            modified: before.modified_ns,
                            bytes: before.size,
                            hash: None,
                        }
                    }
                    Err(e) => return Err(e),
                    Ok(None) => return Err(STALE.into()),
                };
                if item.directory {
                    self.pending
                        .push((side, relative.clone(), folder.depth + 1));
                }
                if entries
                    .insert(utf8_relative_path(&relative)?, item)
                    .is_some()
                {
                    return Err("sync_capacity".into());
                }
            }
            let _ = folder.entries.next();
            #[cfg(test)]
            if self.observed() >= page.max_observations {
                return Err(TIME_LIMIT.into());
            }
        }
        self.check_roots(runtime)?;
        if self.checks.is_none() {
            // Restrict the read to this root pair. If its history exceeds the
            // bounded lookup, require full verification for every observation.
            let known = {
                let conn = runtime.inner.database.conn().map_err(|_| STALE)?;
                let mut stmt=conn.prepare("SELECT relative_path FROM file_workspace_sync_baselines WHERE root_pair=?1 LIMIT ?2").map_err(|_|STALE)?;
                let rows = stmt
                    .query_map(params![self.key, (LIMIT_ROWS + 1) as i64], |r| {
                        r.get::<_, String>(0)
                    })
                    .map_err(|_| STALE)?;
                let mut names = HashSet::new();
                for row in rows {
                    page.check(&self.cancel)?;
                    names.insert(row.map_err(|_| STALE)?);
                }
                names
            };
            let mut checks = Vec::new();
            for (side, tree) in self.trees.iter().enumerate() {
                for (name, item) in tree {
                    page.check(&self.cancel)?;
                    if item.directory || self.blocked.contains(name) {
                        continue;
                    }
                    let other = self.trees[1 - side].get(name);
                    if known.len() <= LIMIT_ROWS
                        && !known.contains(name)
                        && defer_first_copy(Some(item), other)
                    {
                        let path = self.paths[side].join(name);
                        VerifiedDirectory::open_existing(path.parent().ok_or(STALE)?)
                            .map_err(|_| STALE)?;
                        crate::fs_safety::identity::probe_file_read(&path).map_err(|_| STALE)?;
                        continue;
                    }
                    checks.push((side, name.clone()));
                }
            }
            checks.reverse();
            self.checks = Some(checks);
        }
        // A failed or partial hash stays at the head of the remaining work.
        let checks = self.checks.as_mut().ok_or(STALE)?;
        while let Some((side, name)) = checks.last() {
            page.check(&self.cancel)?;
            let path = self.paths[*side].join(name);
            let parent = path.parent().ok_or(STALE)?;
            let _guard = VerifiedDirectory::open_existing(parent).map_err(|_| STALE)?;
            let relative = parent.strip_prefix(&self.paths[*side]).map_err(|_| STALE)?;
            if !relative.as_os_str().is_empty() {
                let observed = self.trees[*side]
                    .get(&utf8_relative_path(relative)?)
                    .ok_or(STALE)?;
                if !observed.directory || observed.object != object_key(&object(parent)?)? {
                    return Err(STALE.into());
                }
            }
            let current = read_stamp(&path, &self.cancel, Some(page), false)?.ok_or(STALE)?;
            let before = self.trees[*side].get_mut(name).ok_or(STALE)?;
            if current.directory
                || current.object != before.object
                || current.modified != before.modified
                || current.bytes != before.bytes
            {
                return Err(STALE.into());
            }
            self.verified_bytes += current.bytes;
            self.verified += 1;
            *before = current;
            checks.pop();
        }
        self.check_roots(runtime)?;
        // Do not strip the mtimes from half the directories on timeout.
        // A resumed final review verifies the full set before releasing a plan.
        for (side, entries) in self.trees.iter().enumerate() {
            for (name, stamp) in entries {
                page.check(&self.cancel)?;
                if resumed && !self.blocked.contains(name) {
                    let actual = object(&self.paths[side].join(name))?;
                    if stamp.object != object_key(&actual)?
                        || stamp.modified != actual.modified_ns
                        || (!stamp.directory
                            && (stamp.bytes != actual.size || actual.link_count != Some(1)))
                    {
                        return Err(STALE.into());
                    }
                }
            }
        }
        for tree in &mut self.trees {
            for stamp in tree.values_mut() {
                // Directory mtime only guards the walk, never a durable baseline.
                if stamp.directory {
                    stamp.modified = None;
                }
            }
        }
        Ok(())
    }
}
