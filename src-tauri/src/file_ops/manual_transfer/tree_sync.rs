//! A session plan owns observations only. Every step must obtain and consume a
//! fresh Transfer preview. A process restart drops all unconsumed authority.
mod restart;
mod scan;
use scan::{PageBudget, Scan, CANCELLED, PAGE_FULL, TIME_LIMIT};
#[cfg(all(test, windows))]
mod restart_tests;
use super::*;
use std::{collections::BTreeMap, sync::Mutex};

const STALE: &str = "sync_comparison_changed";
const LIMIT_ROWS: usize = 200_000;
type Pair = [Option<Stamp>; 2];

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Root {
    session_id: String,
    path_ref: crate::file_workspace::BrowsePathRef,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Scan {
        id: String,
        roots: [Root; 2],
    },
    Resume {
        id: String,
        cursor: String,
    },
    Preview {
        id: String,
        index: usize,
        source: usize,
        mirror: bool,
    },
    Dispose {
        id: String,
    },
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Stamp {
    object: String,
    directory: bool,
    modified: Option<i64>,
    bytes: u64,
    hash: Option<String>,
}

fn object(path: &Path) -> Result<PhysicalFileIdentity, String> {
    let identity = crate::fs_safety::capture_source_object_identity(path).map_err(|_| STALE)?;
    if identity.physical_key.is_none() {
        return Err(STALE.into());
    }
    Ok(identity)
}

fn stamp(path: &Path, cancel: &AtomicBool) -> Result<Option<Stamp>, String> {
    read_stamp(path, cancel, None, false)
}

fn read_stamp(
    path: &Path,
    cancel: &AtomicBool,
    page: Option<&mut PageBudget>,
    metadata_only: bool,
) -> Result<Option<Stamp>, String> {
    if cancel.load(Ordering::Acquire) {
        return Err(CANCELLED.into());
    }
    let meta = match fs::symlink_metadata(path) {
        Ok(v) => v,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(STALE.into()),
    };
    let name = utf8_file_name(path)?;
    if crate::file_workspace::browse::is_hidden_entry(&name, &meta) {
        return Err("sync_hidden".into());
    }
    let before = object(path)?;
    #[cfg(windows)]
    ensure_transfer_source_content_ready(path)?;
    let directory = meta.is_dir();
    let scanning = page.is_some();
    let hash = if directory {
        VerifiedDirectory::open_existing(path).map_err(|_| STALE)?;
        None
    } else {
        if !meta.is_file() {
            return Err(STALE.into());
        }
        if before.size > crate::file_workspace::integration::COMPARE_MAX_FILE_BYTES {
            return Err("sync_file_limit".into());
        }
        if before.link_count != Some(1) {
            return Err("sync_link".into());
        }
        if metadata_only {
            None
        } else {
            if let Some(budget) = page.as_deref() {
                budget.check(cancel)?;
                if before.size > budget.remaining {
                    return Err(PAGE_FULL.into());
                }
            }
            let stopped =
                || cancel.load(Ordering::Acquire) || page.as_ref().is_some_and(|p| p.expired());
            let hash = crate::fs_safety::identity::bounded_file_hash(path, &before, stopped)
                .map_err(|e| match e {
                    crate::fs_safety::IdentityError::Cancelled
                        if cancel.load(Ordering::Acquire) =>
                    {
                        CANCELLED
                    }
                    crate::fs_safety::IdentityError::Cancelled => TIME_LIMIT,
                    _ => STALE,
                })?;
            if let Some(budget) = page {
                budget.remaining -= before.size;
            }
            Some(hash)
        }
    };
    if before != object(path)? {
        return Err(STALE.into());
    }
    Ok(Some(Stamp {
        object: object_key(&before)?,
        directory,
        modified: if directory && !scanning {
            None
        } else {
            before.modified_ns
        },
        bytes: if directory { 0 } else { before.size },
        hash,
    }))
}
fn object_key(identity: &PhysicalFileIdentity) -> Result<String, String> {
    Ok(format!(
        "{}:{:?}",
        identity.physical_key.as_deref().ok_or(STALE)?,
        identity.created_ns
    ))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Item {
    path: String,
    state: &'static str,
    directory: bool,
    present: [bool; 2],
    #[serde(skip)]
    observed: Pair,
    #[serde(skip)]
    prepared: std::sync::OnceLock<Pair>,
    #[serde(skip)]
    baseline: Option<String>,
}

impl Item {
    fn proof(&self) -> &Pair {
        self.prepared.get().unwrap_or(&self.observed)
    }

    // A first-contact size or presence difference needs no content read to
    // display. Seal both live digests before generating any Transfer preview.
    // Compare every captured field first and never upgrade a deletion proof.
    fn seal_first_copy(&self, paths: &[PathBuf; 2], cancel: &AtomicBool) -> Result<(), String> {
        if self.state != "first" || self.baseline.is_some() || self.directory {
            return Err(STALE.into());
        }
        let current = [stamp(&paths[0], cancel)?, stamp(&paths[1], cancel)?];
        for (old, new) in self.observed.iter().zip(&current) {
            match (old, new) {
                (None, None) => {}
                (Some(a), Some(b))
                    if !a.directory
                        && !b.directory
                        && b.hash.is_some()
                        && a.object == b.object
                        && a.modified == b.modified
                        && a.bytes == b.bytes
                        && (a.hash.is_none() || a.hash == b.hash) => {}
                _ => return Err(STALE.into()),
            }
        }
        if let Err(attempt) = self.prepared.set(current) {
            if self.proof() != &attempt {
                return Err(STALE.into());
            }
        }
        Ok(())
    }
}

fn defer_first_copy(left: Option<&Stamp>, right: Option<&Stamp>) -> bool {
    match (left, right) {
        (Some(a), Some(b)) => !a.directory && !b.directory && a.bytes != b.bytes,
        (Some(a), None) | (None, Some(a)) => !a.directory,
        _ => false,
    }
}

fn classify(now: &Pair, last: Option<&Pair>) -> &'static str {
    if now
        .iter()
        .flatten()
        .any(|s| !s.directory && s.hash.is_none())
    {
        return "unknown";
    }
    match (&now[0], &now[1]) {
        (Some(l), Some(r)) if l.directory != r.directory => return "conflict",
        (Some(l), Some(r)) if l.directory || l.hash == r.hash => return "equal",
        _ => {}
    }
    let Some(last) = last else { return "first" };
    if last.iter().any(Option::is_none) {
        return "unknown";
    }
    match (now[0] != last[0], now[1] != last[1]) {
        (true, true) if now.iter().any(Option::is_none) => "deleteConflict",
        (true, true) => "both",
        (true, false) if now[0].is_none() => "deletedLeft",
        (false, true) if now[1].is_none() => "deletedRight",
        (true, false) => "changedLeft",
        (false, true) => "changedRight",
        _ => "unknown",
    }
}

struct Plan {
    roots: [Root; 2],
    paths: [PathBuf; 2],
    key: String,
    items: Vec<Item>,
    visible: [usize; 2],
    hidden: [usize; 2],
    mirror_allowed: bool,
    parents: Mutex<HashMap<(usize, String), String>>,
    cancel: Arc<AtomicBool>,
}
#[derive(Clone)]
pub(crate) struct Step {
    plan: Arc<Plan>,
    index: usize,
    source: usize,
    mirror: bool,
}

#[derive(Default)]
pub(super) struct Registry {
    current: Option<(String, Arc<AtomicBool>)>,
    pending: Option<(String, Box<Scan>)>,
    plan: Option<Arc<Plan>>,
}

fn resolve(runtime: &FileWorkspaceRuntime, root: &Root) -> Result<PathBuf, String> {
    let target = runtime
        .inner
        .browse
        .resolve_watch_target(&root.session_id, &root.path_ref)
        .map_err(|_| STALE)?;
    VerifiedDirectory::open_existing(target.as_path()).map_err(|_| STALE)?;
    target.as_path().canonicalize().map_err(|_| STALE.into())
}
fn pair_key(paths: &[PathBuf; 2]) -> Result<String, String> {
    validate_sync_directories(&paths[0], &paths[1])?;
    let keys = [
        object_key(&object(&paths[0])?)?,
        object_key(&object(&paths[1])?)?,
    ];
    if keys[0] == keys[1] {
        return Err(STALE.into());
    }
    serde_json::to_string(&keys).map_err(|_| STALE.into())
}
#[cfg(all(test, any(windows, target_os = "macos")))]
fn scan(
    runtime: &FileWorkspaceRuntime,
    roots: [Root; 2],
    cancel: Arc<AtomicBool>,
) -> Result<Plan, String> {
    let mut page = PageBudget::new();
    let mut scan = Scan::new(runtime, roots, cancel)?;
    scan.advance(runtime, &mut page)?;
    build_plan(runtime, scan, &page)
}

fn build_plan(
    runtime: &FileWorkspaceRuntime,
    scan: Scan,
    page: &PageBudget,
) -> Result<Plan, String> {
    let Scan {
        roots,
        paths,
        key,
        cancel,
        trees,
        blocked,
        hidden,
        ..
    } = scan;
    let mut names = std::collections::BTreeSet::new();
    let mut spellings = HashMap::new();
    let mut ambiguous = HashSet::new();
    let mut parents = HashMap::new();
    for (i, tree) in trees.iter().enumerate() {
        for (name, item) in tree {
            page.check(&cancel)?;
            if item.directory {
                parents.insert((i, name.clone()), item.object.clone());
            }
            if names.insert(name.clone()) {
                if names.len() > LIMIT_ROWS {
                    return Err("sync_capacity".into());
                }
                let folded = crate::path_identity::reservation_key(Path::new(name));
                if let Some(other) = spellings.insert(folded, name.clone()) {
                    ambiguous.insert(other);
                    ambiguous.insert(name.clone());
                }
            }
        }
    }
    if pair_key(&paths)? != key {
        return Err(STALE.into());
    }
    let unresolved =
        restart::reconcile(&runtime.inner.database, &key, &paths, &trees, &cancel, page)?;
    names.extend(unresolved.iter().cloned());
    if names.len() > LIMIT_ROWS {
        return Err("sync_capacity".into());
    }
    let db = runtime.inner.database.conn().map_err(|_| STALE)?;
    let mut stmt=db.prepare("SELECT left_state,right_state,batch_id,synced_at FROM file_workspace_sync_baselines WHERE root_pair=?1 AND relative_path=?2").map_err(|_|STALE)?;
    let mut items = Vec::new();
    for path in names {
        page.check(&cancel)?;
        let observed = [trees[0].get(&path).cloned(), trees[1].get(&path).cloned()];
        let last: Option<(String, String, String, i64)> = stmt
            .query_row(params![key, path], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })
            .optional()
            .map_err(|_| STALE)?;
        let baseline = last.as_ref().map(|row| row.2.clone());
        let unknown = blocked.contains(&path)
            || unresolved.contains(&path)
            || last.as_ref().is_some_and(|row| row.3 == 0)
            || Path::new(&path)
                .ancestors()
                .filter_map(Path::to_str)
                .any(|prefix| ambiguous.contains(prefix) || blocked.contains(prefix));
        let last = match last {
            Some(_) if unknown => None,
            Some((a, b, _, _)) => Some([
                serde_json::from_str(&a).map_err(|_| STALE)?,
                serde_json::from_str(&b).map_err(|_| STALE)?,
            ]),
            None => None,
        };
        let state = if unknown {
            "unknown"
        } else if last.is_none() && defer_first_copy(observed[0].as_ref(), observed[1].as_ref()) {
            "first"
        } else {
            classify(&observed, last.as_ref())
        };
        if state == "equal" {
            continue;
        }
        let directory = observed.iter().flatten().any(|s| s.directory);
        items.push(Item {
            path,
            state,
            directory,
            present: [observed[0].is_some(), observed[1].is_some()],
            observed,
            prepared: Default::default(),
            baseline,
        });
    }
    if pair_key(&paths)? != key {
        return Err(STALE.into());
    }
    if (!blocked.is_empty() || !ambiguous.is_empty())
        && items.iter().all(|item| item.state == "unknown")
    {
        return Err("sync_no_safe_entry".into());
    }
    page.check(&cancel)?;
    Ok(Plan {
        roots,
        paths,
        key,
        visible: [trees[0].len(), trees[1].len()],
        hidden,
        mirror_allowed: items.iter().all(|i| i.state != "unknown"),
        items,
        parents: Mutex::new(parents),
        cancel,
    })
}

impl Step {
    fn check_parents(&self, runtime: &FileWorkspaceRuntime) -> Result<[PathBuf; 2], String> {
        let plan = &self.plan;
        if plan.cancel.load(Ordering::Acquire) || pair_key(&plan.paths)? != plan.key {
            return Err(STALE.into());
        }
        let relative = Path::new(&plan.items[self.index].path);
        for (i, root) in plan.roots.iter().enumerate() {
            if resolve(runtime, root)? != plan.paths[i] {
                return Err(STALE.into());
            }
            for parent in relative
                .ancestors()
                .skip(1)
                .filter(|p| !p.as_os_str().is_empty())
            {
                let full = plan.paths[i].join(parent);
                VerifiedDirectory::open_existing(&full).map_err(|_| STALE)?;
                let key = object_key(&object(&full)?)?;
                if plan
                    .parents
                    .lock()
                    .map_err(|_| STALE)?
                    .get(&(i, utf8_relative_path(parent)?))
                    != Some(&key)
                {
                    return Err(STALE.into());
                }
            }
        }
        Ok([plan.paths[0].join(relative), plan.paths[1].join(relative)])
    }
    pub(super) fn validate(&self, runtime: &FileWorkspaceRuntime) -> Result<[PathBuf; 2], String> {
        let paths = self.check_parents(runtime)?;
        let item = &self.plan.items[self.index];
        for (i, path) in paths.iter().enumerate() {
            if stamp(path, &self.plan.cancel)? != item.proof()[i] {
                return Err(STALE.into());
            }
        }
        Ok(paths)
    }
    fn prepare(self, runtime: &FileWorkspaceRuntime) -> Result<TransferPreview, String> {
        let item = &self.plan.items[self.index];
        if self.source > 1
            || matches!(
                item.state,
                "conflict" | "both" | "deleteConflict" | "unknown"
            )
        {
            return Err(STALE.into());
        }
        let from = self.source;
        let to = 1 - from;
        if self.mirror {
            if !self.plan.mirror_allowed
                || item.directory
                || item.present[from]
                || !matches!(item.state, "deletedLeft" | "deletedRight")
            {
                return Err(STALE.into());
            }
        } else if !item.present[from] {
            return Err(STALE.into());
        }
        let paths = if !self.mirror
            && item.state == "first"
            && item
                .observed
                .iter()
                .flatten()
                .any(|s| !s.directory && s.hash.is_none())
        {
            let paths = self.check_parents(runtime)?;
            item.seal_first_copy(&paths, &self.plan.cancel)?;
            paths
        } else {
            self.validate(runtime)?
        };
        let src = &paths[if self.mirror { to } else { from }];
        let target = &paths[to];
        let action = if self.mirror {
            TransferAction::Trash
        } else if item.directory {
            TransferAction::CreateDirectory
        } else {
            TransferAction::Copy
        };
        let ticket_ids: Vec<_> = if item.directory {
            vec![]
        } else {
            runtime
                .register_transfer_sources(
                    capture_external_sources(vec![normalize_path(src)])?,
                    vec![],
                )?
                .into_iter()
                .map(|t| t.id)
                .collect()
        };
        let preview = runtime.preview_transfer(TransferPreviewRequest {
            action,
            ticket_ids: ticket_ids.clone(),
            destination_directory: normalize_path(target.parent().ok_or(STALE)?),
            destination_entry: None,
            destination_browse: None,
            new_name: if item.directory {
                Some(utf8_file_name(src)?)
            } else {
                None
            },
            new_names: HashMap::new(),
            keep_both: vec![],
            skip: vec![],
            overwrite: if item.present[to] && !self.mirror {
                ticket_ids.clone()
            } else {
                vec![]
            },
        });
        let mut state = runtime.inner.transfers.lock().map_err(|_| STALE)?;
        // Internal tickets have no renderer owner. The registered operation holds
        // the immutable source proof; no ID is reusable for a subsequent capture.
        for id in ticket_ids {
            state.sources.remove(&id);
        }
        let preview = preview?;
        let plan = state.previews.get_mut(&preview.id).ok_or(STALE)?;
        if plan.operations.len() != 1 {
            return Err(STALE.into());
        }
        let op = &plan.operations[0];
        let expected = if self.mirror {
            "move_to_trash"
        } else if item.directory {
            "create_directory"
        } else if item.present[to] {
            "copy_replace"
        } else {
            "copy"
        };
        if op.operation_type != expected
            || (!self.mirror && op.target_path != normalize_path(target))
        {
            state.previews.remove(&preview.id);
            return Err(STALE.into());
        }
        plan.tree_step = Some(self);
        Ok(preview)
    }
    pub(super) fn record(
        &self,
        runtime: &FileWorkspaceRuntime,
        result: &ExecuteMovesResult,
    ) -> Result<(), String> {
        if result.logs.len() != 1 || result.logs[0].status != "success" {
            return Ok(());
        }
        let paths = self.check_parents(runtime)?;
        let item = &self.plan.items[self.index];
        let now = [
            stamp(&paths[0], &self.plan.cancel)?,
            stamp(&paths[1], &self.plan.cancel)?,
        ];
        if now[self.source] != item.proof()[self.source] {
            return Err(STALE.into());
        }
        let target = 1 - self.source;
        if self.mirror {
            if now[target].is_some() {
                return Err(STALE.into());
            }
        } else {
            let a = now[self.source].as_ref().ok_or(STALE)?;
            let b = now[target].as_ref().ok_or(STALE)?;
            if a.directory != b.directory || a.hash != b.hash {
                return Err(STALE.into());
            }
            #[cfg(windows)]
            if !item.directory && !restart::published(&result.logs[0], &paths[target], b) {
                return Err(STALE.into());
            }
            if item.directory {
                self.plan
                    .parents
                    .lock()
                    .map_err(|_| STALE)?
                    .insert((target, item.path.clone()), b.object.clone());
                return Ok(());
            }
        }
        let db = runtime.inner.database.conn().map_err(|_| STALE)?;
        if self.mirror {
            if db.execute(
                "DELETE FROM file_workspace_sync_baselines WHERE root_pair=?1 AND relative_path=?2 AND batch_id=?3 AND synced_at=0",
                params![self.plan.key, item.path,result.batch_id],
            )
            .map_err(|_| STALE)?!=1 {return Err(STALE.into())}
        } else {
            if db.execute("UPDATE file_workspace_sync_baselines SET left_state=?3,right_state=?4,synced_at=unixepoch() WHERE root_pair=?1 AND relative_path=?2 AND batch_id=?5 AND synced_at=0",params![self.plan.key,item.path,serde_json::to_string(&now[0]).map_err(|_|STALE)?,serde_json::to_string(&now[1]).map_err(|_|STALE)?,result.batch_id]).map_err(|_|STALE)?!=1 {return Err(STALE.into())}
        }
        Ok(())
    }
}

fn run_page(
    runtime: &FileWorkspaceRuntime,
    cancel: Arc<AtomicBool>,
    scan: Result<Scan, String>,
    mut page: PageBudget,
) -> Result<serde_json::Value, String> {
    let result = scan.and_then(|mut scan| {
        let start = scan.progress();
        match scan.advance(runtime, &mut page) {
            Ok(()) => {
                let plan = Arc::new(build_plan(runtime, scan, &page)?);
                let response = serde_json::json!({"items":plan.items,"visible":plan.visible,"hidden":plan.hidden,"mirrorAllowed":plan.mirror_allowed});
                Ok((response, Some(plan), None))
            }
            Err(e) if matches!(e.as_str(), PAGE_FULL | TIME_LIMIT) && scan.progress() > start => {
                let cursor = uuid::Uuid::new_v4().to_string();
                let response = serde_json::json!({"cursor":cursor,"phase":scan.phase(),"observed":scan.observed(),"verified":scan.verified,"verifiedBytes":scan.verified_bytes});
                Ok((response, None, Some((cursor, Box::new(scan)))))
            }
            Err(e) => Err(e),
        }
    });
    let mut state = runtime.inner.transfers.lock().map_err(|_| STALE)?;
    let tree = &mut state.tree;
    if !tree
        .current
        .as_ref()
        .is_some_and(|(_, c)| Arc::ptr_eq(c, &cancel))
    {
        return Err(CANCELLED.into());
    }
    match result {
        Ok((response, plan, pending)) if !cancel.load(Ordering::Acquire) => {
            tree.plan = plan;
            tree.pending = pending;
            Ok(response)
        }
        result => {
            *tree = Registry::default();
            Err(result.err().unwrap_or_else(|| CANCELLED.into()))
        }
    }
}

pub(crate) fn handle(
    runtime: &FileWorkspaceRuntime,
    request: Request,
) -> Result<serde_json::Value, String> {
    runtime.ensure_live()?;
    let lock = || {
        runtime
            .inner
            .transfers
            .lock()
            .map_err(|_| STALE.to_string())
    };
    match request {
        Request::Scan { id, roots } => {
            if id.is_empty() || id.len() > 96 {
                return Err(STALE.into());
            }
            let cancel = Arc::new(AtomicBool::new(false));
            {
                let mut state = lock()?;
                if state.tree.current.is_some() {
                    return Err("sync_busy".into());
                }
                state.tree.current = Some((id, cancel.clone()));
            }
            let page = PageBudget::new();
            let scan = Scan::new(runtime, roots, cancel.clone());
            run_page(runtime, cancel, scan, page)
        }
        Request::Resume { id, cursor } => {
            let (cancel, scan) = {
                let mut state = lock()?;
                let tree = &mut state.tree;
                let (_, cancel) = tree
                    .current
                    .as_ref()
                    .filter(|(key, _)| *key == id)
                    .ok_or(STALE)?;
                if !tree.pending.as_ref().is_some_and(|(key, _)| *key == cursor) {
                    return Err(STALE.into());
                }
                (cancel.clone(), tree.pending.take().ok_or(STALE)?.1)
            };
            run_page(runtime, cancel, Ok(*scan), PageBudget::new())
        }
        Request::Preview {
            id,
            index,
            source,
            mirror,
        } => {
            let plan = {
                let state = lock()?;
                if !state.tree.current.as_ref().is_some_and(|(k, _)| *k == id) {
                    return Err(STALE.into());
                }
                state.tree.plan.clone().ok_or(STALE)?
            };
            if index >= plan.items.len() {
                return Err(STALE.into());
            }
            let preview = Step {
                plan,
                index,
                source,
                mirror,
            }
            .prepare(runtime)?;
            serde_json::to_value(preview).map_err(|_| STALE.into())
        }
        Request::Dispose { id } => {
            let mut state = lock()?;
            if let Some((_, cancel)) = state.tree.current.as_ref().filter(|(key, _)| *key == id) {
                cancel.store(true, Ordering::Release);
                state.tree = Registry::default();
                state.previews.retain(|_, p| p.tree_step.is_none());
            }
            Ok(serde_json::Value::Null)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proof(hash: &str) -> Option<Stamp> {
        Some(Stamp {
            object: "identity".into(),
            directory: false,
            modified: Some(10),
            bytes: 1,
            hash: Some(hash.into()),
        })
    }
    #[test]
    fn tree_sync_missing_digests_and_expired_budget_fail_closed() {
        let mut entry = proof("a").unwrap();
        entry.hash = None;
        assert_eq!(
            classify(&[Some(entry.clone()), Some(entry.clone())], None),
            "unknown"
        );
        assert_eq!(classify(&[Some(entry), None], None), "unknown");

        let cancel = AtomicBool::new(false);
        let mut budget = PageBudget::new();
        budget.deadline = std::time::Instant::now();
        assert_eq!(budget.check(&cancel).unwrap_err(), TIME_LIMIT);
        cancel.store(true, Ordering::Release);
        assert_eq!(budget.check(&cancel).unwrap_err(), CANCELLED);
    }

    #[test]
    fn tree_sync_never_infers_deletion_on_first_contact_or_divergence() {
        let last = [proof("a"), proof("a")];
        assert_eq!(classify(&[None, proof("a")], None), "first");
        assert_eq!(classify(&[None, proof("a")], Some(&last)), "deletedLeft");
        assert_eq!(classify(&[proof("a"), None], Some(&last)), "deletedRight");
        assert_eq!(classify(&[proof("b"), None], Some(&last)), "deleteConflict");
        assert_eq!(classify(&[proof("b"), proof("c")], Some(&last)), "both");
        assert_eq!(
            classify(&[proof("b"), proof("a")], Some(&last)),
            "changedLeft"
        );
        assert_eq!(
            classify(&[proof("b"), proof("c")], Some(&[None, None])),
            "unknown"
        );
    }
    #[test]
    #[cfg(any(windows, target_os = "macos"))]
    fn tree_sync_nested_copy_overwrite_and_mirror_round_trip() {
        round_trip(false);
    }
    #[test]
    #[cfg(windows)]
    fn tree_sync_nested_restart_before_baseline() {
        round_trip(true);
    }
    #[cfg(any(windows, target_os = "macos"))]
    fn round_trip(interrupt_before_record: bool) {
        use crate::file_ops::manual_rename_tests::Fixture;
        use crate::file_workspace::{integration::types::BrowseOpenRequest, WorkspacePlatform};
        use crate::platform::macos::quick_look::MacThumbnailService;
        let f = Fixture::new();
        let runtime = FileWorkspaceRuntime::new(
            f.db.clone(),
            MacThumbnailService::new(f.root.join("legacy-cache")),
            f.root.join("thumbnail-cache"),
        )
        .unwrap();
        let left = f.root.join("source-tree");
        let right = f.root.join("target-tree");
        fs::create_dir_all(left.join("a/b")).unwrap();
        fs::create_dir(&right).unwrap();
        fs::write(left.join("a/b/file.txt"), "first").unwrap();
        let roots = [&left, &right].map(|path| {
            let browse = runtime
                .open_browse(BrowseOpenRequest {
                    platform: if cfg!(windows) {
                        WorkspacePlatform::Windows
                    } else {
                        WorkspacePlatform::Macos
                    },
                    routing_hint: normalize_path(path),
                    display_hint: None,
                    global_entry_id: None,
                })
                .unwrap();
            Root {
                session_id: browse.session_id,
                path_ref: browse.root_path_ref,
            }
        });
        let open =
            || Arc::new(scan(&runtime, roots.clone(), Arc::new(AtomicBool::new(false))).unwrap());
        let run = |plan: Arc<Plan>, index, mirror, interrupt: bool| {
            let step = Step {
                plan,
                index,
                source: 0,
                mirror,
            };
            let preview = step.clone().prepare(&runtime).unwrap();
            let request = runtime
                .take_transfer(TransferExecuteRequest {
                    preview_id: preview.id,
                    confirmed: true,
                })
                .unwrap();
            let result = execute_moves_with_precondition(
                &f.db,
                request,
                Arc::new(AtomicBool::new(false)),
                &NoopOperationProgressEmitter,
                None,
                None,
                Some(OperationPrecondition::TreeSync(&step)),
            )
            .unwrap();
            assert_eq!(result.logs[0].status, "success");
            if !interrupt || !interrupt_before_record {
                step.record(&runtime, &result).unwrap();
            }
            result.logs
        };
        let plan = open();
        assert_eq!(plan.items.len(), 3);
        run(plan, 0, false, true);
        let after_directory = open();
        assert_eq!(after_directory.items.len(), 2);
        run(after_directory.clone(), 0, false, false);
        run(after_directory, 1, false, true);
        assert!(open().items.is_empty());
        let target = right.join("a/b/file.txt");
        assert_eq!(fs::read(&target).unwrap(), b"first");
        fs::write(left.join("a/b/file.txt"), "other").unwrap();
        let changed = open();
        assert_eq!(changed.items[0].state, "changedLeft");
        run(changed, 0, false, true);
        assert!(open().items.is_empty());
        assert_eq!(fs::read(&target).unwrap(), b"other");
        fs::remove_file(left.join("a/b/file.txt")).unwrap();
        let deleted = open();
        assert_eq!(deleted.items[0].state, "deletedLeft");
        let logs = run(deleted, 0, true, true);
        assert!(open().items.is_empty());
        assert!(!target.exists());
        restore_moves_with_persistence(&f.db, RestoreMovesRequest { logs }).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"other");
        assert_eq!(open().items[0].state, "first");
        runtime.dispose();
        drop(runtime);
        f.finish();
    }
}
