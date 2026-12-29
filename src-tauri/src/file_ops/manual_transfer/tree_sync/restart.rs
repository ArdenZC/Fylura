//! A zero synced_at fences an interrupted file step. It is never a successful
//! baseline. The journal remains the only execution authority. A rescan can
//! settle a fence from a single completed operation, never replay its intent.
use super::*;
type Previous = (String, String, String, i64);
#[derive(Serialize, Deserialize)]
struct Pending {
    source: usize,
    mirror: bool,
    observed: Pair,
    previous: Option<Previous>,
}

impl Step {
    pub(crate) fn fence(&self, database: &Database, batch: &str) -> Result<(), String> {
        let item = &self.plan.items[self.index];
        if item.directory {
            return Ok(());
        }
        let mut db = database.conn().map_err(|_| STALE)?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| STALE)?;
        let previous:Option<Previous>=tx.query_row(
            "SELECT left_state,right_state,batch_id,synced_at FROM file_workspace_sync_baselines WHERE root_pair=?1 AND relative_path=?2",
            params![self.plan.key,item.path],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).optional().map_err(|_|STALE)?;
        if previous.as_ref().is_some_and(|row| row.3 == 0)
            || previous.as_ref().map(|row| &row.2) != item.baseline.as_ref()
        {
            return Err(STALE.into());
        }
        let pending = Pending {
            source: self.source,
            mirror: self.mirror,
            observed: item.observed.clone(),
            previous,
        };
        tx.execute("INSERT OR REPLACE INTO file_workspace_sync_baselines(root_pair,relative_path,left_state,right_state,batch_id,synced_at) VALUES(?1,?2,?3,'null',?4,0)",
            params![self.plan.key,item.path,serde_json::to_string(&pending).map_err(|_|STALE)?,batch]).map_err(|_|STALE)?;
        tx.commit().map_err(|_| STALE.into())
    }
}

pub(super) fn published(log: &OperationLogDto, target: &Path, current: &Stamp) -> bool {
    let Ok(actual) = object(target) else {
        return false;
    };
    log.source_platform_file_id.is_some()
        && log.source_platform_file_id == actual.platform_file_id
        && log.source_platform_volume_id.is_some()
        && log.source_platform_volume_id == actual.platform_volume_id
        && current.hash.is_some()
        && current.hash == log.source_full_hash
        && object_key(&actual).ok().as_ref() == Some(&current.object)
}

pub(super) fn reconcile(
    database: &Database,
    key: &str,
    paths: &[PathBuf; 2],
    trees: &[BTreeMap<String, Stamp>; 2],
    cancel: &AtomicBool,
    page: &PageBudget,
) -> Result<HashSet<String>, String> {
    let rows = {
        let conn = database.conn().map_err(|_| STALE)?;
        let mut stmt=conn.prepare("SELECT relative_path,left_state,batch_id FROM file_workspace_sync_baselines WHERE root_pair=?1 AND synced_at=0 LIMIT ?2").map_err(|_|STALE)?;
        let rows = stmt
            .query_map(params![key, (LIMIT_ROWS + 1) as i64], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .map_err(|_| STALE)?;
        let mut pending = Vec::new();
        for row in rows {
            page.check(cancel)?;
            pending.push(row.map_err(|_| STALE)?);
        }
        pending
    };
    if rows.len() > LIMIT_ROWS {
        return Err("sync_capacity".into());
    }
    let mut unresolved = HashSet::new();
    for (path, json, batch) in rows {
        page.check(cancel)?;
        let pending: Pending = serde_json::from_str(&json).map_err(|_| STALE)?;
        let relative = Path::new(&path);
        if pending.source > 1 || utf8_relative_path(relative)? != path {
            return Err(STALE.into());
        }
        unresolved.insert(path.clone());
        let Some(history) = database.get_operation_batch(&batch).map_err(|_| STALE)? else {
            continue;
        };
        let [log] = history.logs.as_slice() else {
            continue;
        };
        if !history.is_complete || log.restore_phase != "idle" || log.restored_at.is_some() {
            continue;
        }
        let observed = [trees[0].get(&path).cloned(), trees[1].get(&path).cloned()];
        let from = pending.source;
        let to = 1 - from;
        let target = paths[to].join(relative);
        let replacement = if log.status == "success" && log.operation_phase == "completed" {
            if pending.mirror {
                if log.operation_type != "move_to_trash"
                    || log.path_before != normalize_path(&target)
                    || observed.iter().any(Option::is_some)
                {
                    continue;
                }
                // Both visible entries must be truly absent. A hidden object,
                // missing ancestor or permission denial leaves the fence intact.
                if !paths.iter().all(|root| {
                    let p = root.join(relative);
                    p.parent()
                        .is_some_and(|parent| VerifiedDirectory::open_existing(parent).is_ok())
                        && fs::symlink_metadata(p)
                            .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
                }) {
                    continue;
                }
                None
            } else {
                let (Some(a), Some(b)) = (&observed[from], &observed[to]) else {
                    continue;
                };
                if !matches!(log.operation_type.as_str(), "copy" | "copy_replace")
                    || log.path_after != normalize_path(&target)
                    || observed[from] != pending.observed[from]
                    || a.hash != b.hash
                    || !published(log, &target, b)
                {
                    continue;
                }
                Some((
                    serde_json::to_string(&observed[0]).map_err(|_| STALE)?,
                    serde_json::to_string(&observed[1]).map_err(|_| STALE)?,
                    batch.clone(),
                    crate::file_ops::current_timestamp_ms() as i64 / 1000,
                ))
            }
        } else if matches!(log.status.as_str(), "skipped" | "failed")
            && log.operation_phase == "rolled_back"
            && observed == pending.observed
        {
            pending.previous
        } else {
            continue;
        };
        let conn = database.conn().map_err(|_| STALE)?;
        let changed=if let Some((left,right,id,time))=replacement {
            conn.execute("UPDATE file_workspace_sync_baselines SET left_state=?4,right_state=?5,batch_id=?6,synced_at=?7 WHERE root_pair=?1 AND relative_path=?2 AND batch_id=?3 AND synced_at=0",params![key,path,batch,left,right,id,time])
        } else {
            conn.execute("DELETE FROM file_workspace_sync_baselines WHERE root_pair=?1 AND relative_path=?2 AND batch_id=?3 AND synced_at=0",params![key,path,batch])
        }.map_err(|_|STALE)?;
        if changed != 1 {
            return Err(STALE.into());
        }
        unresolved.remove(&path);
    }
    Ok(unresolved)
}
