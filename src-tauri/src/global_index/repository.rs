use super::models::*;
use crate::db::{Database, DbError};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde::Serialize;
use std::{
    collections::HashSet,
    path::Path,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

mod storage;

static LOCAL_GLOBAL_INDEX_OPERATIONS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
const INITIAL_MFT_WAL_SIZE_LIMIT_BYTES: i64 = Database::SQLITE_JOURNAL_RETAIN_BYTES;
const INITIAL_MFT_FTS_BUILD_BATCH_SIZE: i64 = 8_192;
const INITIAL_MFT_WRITER_CACHE_KIB: i64 = 128 * 1024;
const INITIAL_MFT_LARGE_SOURCE_THRESHOLD: usize = 16_384;
const INITIAL_MFT_WRITER_HANDOFF: Duration = Duration::from_millis(150);
const GENERIC_FTS_BULK_WRITER_HANDOFF: Duration = Duration::from_millis(25);
const INITIAL_MFT_WAL_RESTART_BATCH_INTERVAL: usize = 4;

fn passive_wal_checkpoint(conn: &Connection) -> rusqlite::Result<(i64, i64, i64)> {
    conn.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |row| {
        Ok((row.get(0)?, row.get(1)?, row.get(2)?))
    })
}

fn restart_wal_checkpoint_without_waiting_for_readers(
    conn: &Connection,
) -> rusqlite::Result<(i64, i64, i64)> {
    let previous_busy_timeout =
        conn.query_row("PRAGMA busy_timeout", [], |row| row.get::<_, i64>(0))?;
    conn.busy_timeout(Duration::ZERO)?;
    let checkpoint = conn.query_row("PRAGMA wal_checkpoint(RESTART)", [], |row| {
        Ok((row.get(0)?, row.get(1)?, row.get(2)?))
    });
    let restore_timeout = conn.busy_timeout(Duration::from_millis(
        u64::try_from(previous_busy_timeout).unwrap_or_default(),
    ));
    restore_timeout?;
    checkpoint
}

fn sqlite_wal_file_bytes(database_path: &Path) -> u64 {
    let mut wal_path = database_path.as_os_str().to_os_string();
    wal_path.push("-wal");
    std::fs::metadata(Path::new(&wal_path))
        .map(|metadata| metadata.len())
        .unwrap_or_default()
}

#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct GlobalIndexBatchTiming {
    pub(crate) sqlite_transactions: u64,
    pub(crate) coverage_evaluation: Duration,
    pub(crate) coverage_policy_load: Duration,
    pub(crate) sqlite_transaction: Duration,
    pub(crate) connection_acquisition: Duration,
    pub(crate) transaction_acquisition: Duration,
    pub(crate) transaction_setup: Duration,
    pub(crate) writer_lock_max: Duration,
    pub(crate) entry_upsert: Duration,
    pub(crate) ai_task_qualification: Duration,
    pub(crate) record_decisions: Duration,
    pub(crate) fts_bulk_build: Duration,
    pub(crate) wal_checkpoint: Duration,
    pub(crate) metadata_update: Duration,
    pub(crate) metadata_commit: Duration,
    pub(crate) commit: Duration,
}

#[cfg(test)]
impl GlobalIndexBatchTiming {
    pub(crate) fn add(&mut self, other: Self) {
        self.sqlite_transactions = self
            .sqlite_transactions
            .saturating_add(other.sqlite_transactions);
        self.coverage_evaluation += other.coverage_evaluation;
        self.coverage_policy_load += other.coverage_policy_load;
        self.sqlite_transaction += other.sqlite_transaction;
        self.connection_acquisition += other.connection_acquisition;
        self.transaction_acquisition += other.transaction_acquisition;
        self.transaction_setup += other.transaction_setup;
        self.writer_lock_max = self.writer_lock_max.max(other.writer_lock_max);
        self.entry_upsert += other.entry_upsert;
        self.ai_task_qualification += other.ai_task_qualification;
        self.record_decisions += other.record_decisions;
        self.fts_bulk_build += other.fts_bulk_build;
        self.wal_checkpoint += other.wal_checkpoint;
        self.metadata_update += other.metadata_update;
        self.metadata_commit += other.metadata_commit;
        self.commit += other.commit;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceOperationKind {
    Initial,
    Incremental,
    Rebuild,
}

impl SourceOperationKind {
    fn as_db_value(self) -> &'static str {
        match self {
            Self::Initial => "initial",
            Self::Incremental => "incremental",
            Self::Rebuild => "rebuild",
        }
    }

    fn admitted_status(self) -> &'static str {
        match self {
            Self::Initial | Self::Rebuild => INDEX_STATUS_INDEXING,
            Self::Incremental => INDEX_STATUS_SYNCING,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceOperationRoute {
    Coordinator,
    Service,
    Direct,
}

impl SourceOperationRoute {
    fn as_db_value(self) -> &'static str {
        match self {
            Self::Coordinator => "coordinator",
            Self::Service => "service",
            Self::Direct => "direct",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SourceOperationOwner {
    pub volume_id: String,
    pub revision: i64,
    pub operation_id: String,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct TransientMftCatalogWriteRequest<'a> {
    pub volume_id: &'a str,
    pub operation_id: &'a str,
    pub entry_count: usize,
    pub batch_size: usize,
    pub staged_policy_revision: u64,
    pub owner: &'a SourceOperationOwner,
    pub cancellation: &'a super::coordinator::SourceCancellation,
}

pub(super) fn ensure_index_persistence_active(cancelled: bool) -> Result<(), DbError> {
    if cancelled {
        return Err(DbError::Validation(
            "global_index_persistence_cancelled".into(),
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SourceOperationState {
    pub revision: i64,
    pub owner_id: Option<String>,
    pub operation_state: Option<String>,
    pub operation_route: Option<String>,
    pub operation_kind: Option<String>,
    pub rebuild_intent_revision: i64,
    pub rebuild_completed_revision: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct GlobalIndexOperationClaimSnapshot {
    revision: i64,
    owner_id: Option<String>,
    owner_pid: Option<i64>,
    owner_started_at: Option<i64>,
    owner_route: Option<String>,
    operation_kind: Option<String>,
    operation_state: Option<String>,
}

impl SourceOperationState {
    pub fn rebuild_pending(&self) -> bool {
        self.rebuild_intent_revision > self.rebuild_completed_revision
    }
}

#[derive(Debug, Clone)]
pub(crate) struct GlobalSearchSnapshot {
    pub filename_first: bool,
    pub cursor_scope: String,
    pub results: Vec<GlobalSearchResult>,
    pub source_health: Vec<GlobalSearchSourceHealth>,
    pub source_revision: String,
    pub index_status: GlobalIndexStatus,
}

#[derive(Debug, Serialize)]
struct GlobalSearchRevisionFact {
    source_id: String,
    platform: String,
    enabled: bool,
    coverage_pending: bool,
    scope_authorization_state: String,
    provider: String,
    status: String,
    last_error: Option<String>,
    updated_at: i64,
    active_entry_count: i64,
    max_last_seen_at: Option<i64>,
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GlobalSearchSourceHealthQueryCandidate {
    Original,
    CorrelatedAggregates,
    NarrowAggregate,
    #[cfg(test)]
    GroupByVolumeId,
}

const UPSERT_GLOBAL_ENTRY_SQL: &str = r#"
                INSERT INTO global_entries (
                    id, volume_id, platform_file_id, parent_platform_file_id,
                    name, name_normalized, path, path_normalized, extension,
                    is_directory, size, created_at_fs, modified_at_fs,
                    file_attributes, is_hidden, is_system, is_stale,
                    source_provider, last_seen_at, scope_decision
                ) VALUES (
                    ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16,
                    CASE WHEN ?19 = 'minimal_ancestor' THEN 1 ELSE 0 END,
                    ?17, ?18, COALESCE(?19, 'include')
                )
                ON CONFLICT(id) DO UPDATE SET
                    volume_id = excluded.volume_id,
                    platform_file_id = excluded.platform_file_id,
                    parent_platform_file_id = excluded.parent_platform_file_id,
                    name = excluded.name,
                    name_normalized = excluded.name_normalized,
                    path = excluded.path,
                    path_normalized = excluded.path_normalized,
                    extension = excluded.extension,
                    is_directory = excluded.is_directory,
                    size = excluded.size,
                    created_at_fs = excluded.created_at_fs,
                    modified_at_fs = excluded.modified_at_fs,
                    file_attributes = excluded.file_attributes,
                    is_hidden = excluded.is_hidden,
                    is_system = excluded.is_system,
                    is_stale = excluded.is_stale,
                    source_provider = excluded.source_provider,
                    last_seen_at = excluded.last_seen_at,
                    scope_decision = CASE WHEN ?19 IS NULL
                        THEN global_entries.scope_decision ELSE excluded.scope_decision END
                WHERE global_entries.volume_id IS NOT excluded.volume_id
                    OR global_entries.platform_file_id IS NOT excluded.platform_file_id
                    OR global_entries.parent_platform_file_id IS NOT excluded.parent_platform_file_id
                    OR global_entries.name IS NOT excluded.name
                    OR global_entries.name_normalized IS NOT excluded.name_normalized
                    OR global_entries.path IS NOT excluded.path
                    OR global_entries.path_normalized IS NOT excluded.path_normalized
                    OR global_entries.extension IS NOT excluded.extension
                    OR global_entries.is_directory IS NOT excluded.is_directory
                    OR global_entries.size IS NOT excluded.size
                    OR global_entries.created_at_fs IS NOT excluded.created_at_fs
                    OR global_entries.modified_at_fs IS NOT excluded.modified_at_fs
                    OR global_entries.file_attributes IS NOT excluded.file_attributes
                    OR global_entries.is_hidden IS NOT excluded.is_hidden
                    OR global_entries.is_system IS NOT excluded.is_system
                    OR global_entries.is_stale IS NOT excluded.is_stale
                    OR global_entries.source_provider IS NOT excluded.source_provider
                    OR global_entries.last_seen_at IS NOT excluded.last_seen_at
                    OR ( ?19 IS NOT NULL AND global_entries.scope_decision IS NOT excluded.scope_decision )
                "#;

// A source with no prior entries is already proven empty by the FTS bulk-build
// admission check. Its transient catalogue deduplicates stable IDs before
// persistence, so a plain INSERT avoids carrying the conflict-update branch
// and its large no-op predicate through every initial row. SQLite still
// enforces the primary-key uniqueness constraint normally.
const INSERT_GLOBAL_ENTRY_SQL_INITIAL: &str = r#"
                INSERT INTO global_entries (
                    id, volume_id, platform_file_id, parent_platform_file_id,
                    name, name_normalized, path, path_normalized, extension,
                    is_directory, size, created_at_fs, modified_at_fs,
                    file_attributes, is_hidden, is_system, is_stale,
                    source_provider, last_seen_at, scope_decision
                ) VALUES (
                    ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16,
                    CASE WHEN ?19 = 'minimal_ancestor' THEN 1 ELSE 0 END,
                    ?17, ?18, COALESCE(?19, 'include')
                )
                "#;

#[cfg(test)]
const UPSERT_GLOBAL_ENTRY_SQL_CANONICAL: &str = r#"
                INSERT INTO global_entries (
                    id, volume_id, platform_file_id, parent_platform_file_id,
                    name, name_normalized, path, path_normalized, extension,
                    is_directory, size, created_at_fs, modified_at_fs,
                    file_attributes, is_hidden, is_system, is_stale,
                    source_provider, last_seen_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, 0, ?17, ?18)
                ON CONFLICT(id) DO UPDATE SET
                    volume_id = excluded.volume_id,
                    platform_file_id = excluded.platform_file_id,
                    parent_platform_file_id = excluded.parent_platform_file_id,
                    name = excluded.name,
                    name_normalized = excluded.name_normalized,
                    path = excluded.path,
                    path_normalized = excluded.path_normalized,
                    extension = excluded.extension,
                    is_directory = excluded.is_directory,
                    size = excluded.size,
                    created_at_fs = excluded.created_at_fs,
                    modified_at_fs = excluded.modified_at_fs,
                    file_attributes = excluded.file_attributes,
                    is_hidden = excluded.is_hidden,
                    is_system = excluded.is_system,
                    is_stale = 0,
                    source_provider = excluded.source_provider,
                    last_seen_at = excluded.last_seen_at
                "#;

struct EntryUpsertValues<'a> {
    entry_id: &'a str,
    entry: &'a GlobalEntryInput,
    normalized_name: &'a str,
    normalized_path: &'a str,
    scope_decision: Option<&'a str>,
    canonical_writer: bool,
}

fn execute_entry_upsert(
    _transaction: &rusqlite::Transaction<'_>,
    statement: &mut rusqlite::Statement<'_>,
    _sql: &str,
    values: EntryUpsertValues<'_>,
) -> Result<usize, DbError> {
    macro_rules! execute_values {
        ($bindings:expr) => {{
            #[cfg(test)]
            if CANONICAL_FACTS_READ.with(std::cell::Cell::get) {
                // Exact previous producer preparation strategy for the paired writer
                // baseline; production reuses one compiled statement for the batch.
                return Ok(_transaction.execute(_sql, $bindings)?);
            }
            Ok(statement.execute($bindings)?)
        }};
    }

    let EntryUpsertValues {
        entry_id,
        entry,
        normalized_name,
        normalized_path,
        scope_decision,
        canonical_writer,
    } = values;

    if canonical_writer {
        execute_values!(params![
            entry_id,
            entry.volume_id,
            entry.platform_file_id,
            entry.parent_platform_file_id,
            entry.name,
            normalized_name,
            entry.path,
            normalized_path,
            entry.extension,
            bool_to_i64(entry.is_directory),
            entry.size,
            entry.created_at_fs,
            entry.modified_at_fs,
            entry.file_attributes,
            bool_to_i64(entry.is_hidden),
            bool_to_i64(entry.is_system),
            entry.source_provider,
            entry.last_seen_at,
        ])
    } else {
        execute_values!(params![
            entry_id,
            entry.volume_id,
            entry.platform_file_id,
            entry.parent_platform_file_id,
            entry.name,
            normalized_name,
            entry.path,
            normalized_path,
            entry.extension,
            bool_to_i64(entry.is_directory),
            entry.size,
            entry.created_at_fs,
            entry.modified_at_fs,
            entry.file_attributes,
            bool_to_i64(entry.is_hidden),
            bool_to_i64(entry.is_system),
            entry.source_provider,
            entry.last_seen_at,
            scope_decision,
        ])
    }
}

const PREPARED_SOURCE_HEALTH_SQL: &str = r#"
    SELECT gv.id, gv.platform, gv.enabled, gv.coverage_pending, gv.scope_authorization_state, gv.provider, gv.index_status, gv.last_error, gv.updated_at,
           COALESCE(f.active_ids, 0), f.max_last_seen_at, COALESCE(f.active_rows, 0), f.volume_id
    FROM global_volumes gv
    LEFT JOIN global_entry_source_facts f ON f.volume_id = gv.id
    ORDER BY gv.id ASC
"#;

#[cfg(test)]
std::thread_local! {
    static CANONICAL_FACTS_READ: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static CANONICAL_DECISION_WRITES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
pub(crate) fn with_canonical_source_facts<T>(run: impl FnOnce() -> T) -> T {
    struct Reset(bool);
    impl Drop for Reset {
        fn drop(&mut self) {
            CANONICAL_FACTS_READ.with(|v| v.set(self.0));
        }
    }
    let old = CANONICAL_FACTS_READ.with(|v| v.replace(true));
    let _reset = Reset(old);
    run()
}

#[cfg(test)]
pub(crate) fn with_canonical_scope_decision_writes<T>(run: impl FnOnce() -> T) -> T {
    struct Reset(bool);
    impl Drop for Reset {
        fn drop(&mut self) {
            CANONICAL_DECISION_WRITES.with(|value| value.set(self.0));
        }
    }
    let old = CANONICAL_DECISION_WRITES.with(|value| value.replace(true));
    let _reset = Reset(old);
    run()
}

#[cfg(test)]
fn canonical_scope_decision_writes() -> bool {
    CANONICAL_DECISION_WRITES.with(std::cell::Cell::get)
}

#[cfg(not(test))]
fn canonical_scope_decision_writes() -> bool {
    false
}

fn use_prepared_source_facts(conn: &rusqlite::Connection) -> Result<bool, DbError> {
    #[cfg(test)]
    if CANONICAL_FACTS_READ.with(std::cell::Cell::get) {
        return Ok(false);
    }
    crate::db::schema_global_source_facts::materialized_relation_available(conn)
}

const GLOBAL_SEARCH_SOURCE_HEALTH_SQL: &str = r#"
    WITH active_volume_facts AS (
        SELECT volume_id,
               COUNT(id) AS active_entry_count,
               MAX(last_seen_at) AS max_last_seen_at
        FROM global_entries
        WHERE is_stale = 0
        GROUP BY volume_id
    )
    SELECT gv.id, gv.platform, gv.enabled, gv.coverage_pending, gv.scope_authorization_state, gv.provider, gv.index_status, gv.last_error, gv.updated_at,
           COALESCE(active_volume_facts.active_entry_count, 0),
           active_volume_facts.max_last_seen_at
    FROM global_volumes gv
    LEFT JOIN active_volume_facts ON active_volume_facts.volume_id = gv.id
    ORDER BY gv.id ASC
    "#;

#[cfg(test)]
std::thread_local! {
    static GLOBAL_SEARCH_SOURCE_HEALTH_CANDIDATE_OVERRIDE: std::cell::Cell<Option<GlobalSearchSourceHealthQueryCandidate>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
impl GlobalSearchSourceHealthQueryCandidate {
    pub(crate) fn sql(self) -> &'static str {
        match self {
            Self::Original => {
                r#"
                SELECT gv.id, gv.platform, gv.enabled, gv.coverage_pending, gv.scope_authorization_state, gv.provider, gv.index_status, gv.last_error, gv.updated_at,
                       COUNT(ge.id), MAX(ge.last_seen_at)
                FROM global_volumes gv
                LEFT JOIN global_entries ge
                  ON ge.volume_id = gv.id AND ge.is_stale = 0
                GROUP BY gv.id, gv.platform, gv.enabled, gv.coverage_pending, gv.scope_authorization_state, gv.provider, gv.index_status, gv.last_error, gv.updated_at
                ORDER BY gv.id ASC
                "#
            }
            Self::CorrelatedAggregates => {
                r#"
                SELECT gv.id, gv.platform, gv.enabled, gv.coverage_pending, gv.scope_authorization_state, gv.provider, gv.index_status, gv.last_error, gv.updated_at,
                       (SELECT COUNT(ge.id)
                        FROM global_entries ge
                        WHERE ge.volume_id = gv.id AND ge.is_stale = 0),
                       (SELECT MAX(ge.last_seen_at)
                        FROM global_entries ge
                        WHERE ge.volume_id = gv.id AND ge.is_stale = 0)
                FROM global_volumes gv
                ORDER BY gv.id ASC
                "#
            }
            Self::NarrowAggregate => GLOBAL_SEARCH_SOURCE_HEALTH_SQL,
            #[cfg(test)]
            Self::GroupByVolumeId => {
                r#"
                SELECT gv.id, gv.platform, gv.enabled, gv.coverage_pending, gv.scope_authorization_state, gv.provider, gv.index_status, gv.last_error, gv.updated_at,
                       COUNT(ge.id), MAX(ge.last_seen_at)
                FROM global_volumes gv
                LEFT JOIN global_entries ge
                  ON ge.volume_id = gv.id AND ge.is_stale = 0
                GROUP BY gv.id, gv.platform, gv.enabled, gv.coverage_pending, gv.scope_authorization_state, gv.provider, gv.index_status, gv.last_error, gv.updated_at
                ORDER BY gv.id ASC
                "#
            }
        }
    }
}

#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DiagnosticSourceHealth {
    pub(crate) source_health: Vec<GlobalSearchSourceHealth>,
    pub(crate) source_revision: String,
    pub(crate) revision_facts_json: Vec<u8>,
}

struct GlobalIndexStatusCounts {
    settled_volumes: i64,
    total_entries: i64,
    indexed_volumes: i64,
    ready_volumes: i64,
    pending_volumes: i64,
    authorization_required_volumes: i64,
    spotlight_not_indexed_volumes: i64,
    permission_required_volumes: i64,
    spotlight_unavailable_volumes: i64,
    spotlight_external_not_indexed_volumes: i64,
    fsevents_unavailable_volumes: i64,
    unavailable_volumes: i64,
    error_volumes: i64,
    paused_volumes: i64,
    last_sync_at: Option<i64>,
    last_error: Option<String>,
}

impl Database {
    /// Resource admission uses the existing operation fence. The desktop
    /// lifecycle lock excludes all Coordinator authority mutations until native
    /// registration completes; this read alone is deliberately not the fence.
    pub(crate) fn native_watcher_operation_is_current(
        &self,
        source: &GlobalVolume,
        owner: &SourceOperationOwner,
    ) -> Result<bool, DbError> {
        let conn = self.conn()?;
        Ok(conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM global_volumes
             WHERE id = ?1 AND stable_volume_id = ?2 AND mount_path = ?3
               AND operation_revision = ?4 AND operation_owner_id = ?5
               AND operation_state = 'running' AND enabled = 1
               AND ((platform = 'windows' AND provider = 'windows_mft_usn'
               AND lower(filesystem_type) = 'ntfs' AND drive_kind = 'fixed'
               AND scope_authorization_state = 'authorized')
               OR (platform='macos' AND provider='macos_spotlight' AND scope_authorization_state='not_required')))",
            params![
                source.id,
                source.stable_volume_id,
                source.mount_path,
                owner.revision,
                owner.operation_id
            ],
            |row| row.get(0),
        )?)
    }

    /// A disappeared mount invalidates in-flight work without deleting history
    /// or deleting consent on an ordinary disconnect. A different identity at
    /// the same mount revokes consent; capability recovery cannot reauthorize it.
    pub(crate) fn invalidate_missing_global_index_source(
        &self,
        id: &str,
        replaced: bool,
    ) -> Result<(), DbError> {
        let mut lease = self.conn()?;
        let conn = lease.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let retire_mac = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM global_volumes WHERE id=?1 AND platform='macos'
              AND (index_status <> 'unavailable' OR last_error IS NOT 'global_index_source_unavailable'))",
            [id], |row| row.get::<_, bool>(0)
        )?;
        conn.execute(
            "UPDATE global_volumes SET operation_revision = operation_revision + 1,
                operation_owner_id = NULL, operation_owner_pid = NULL,
                operation_owner_started_at = NULL, operation_owner_route = NULL,
                operation_kind = NULL, operation_state = NULL,
                enabled = CASE WHEN ?2 THEN 0 ELSE enabled END,
                scope_authorization_state = CASE WHEN ?2 THEN 'not_authorized' ELSE scope_authorization_state END
             WHERE id = ?1 AND (operation_owner_id IS NOT NULL OR ?2)", params![id, replaced],
        )?;
        if retire_mac {
            Self::retire_relocated_source(&conn, id)?;
            conn.execute(
                "UPDATE global_volumes SET index_status='unavailable',
                   last_error='global_index_source_unavailable' WHERE id=?1",
                [id],
            )?;
        }
        conn.commit()?;
        Ok(())
    }

    pub fn upsert_global_volume(&self, volume: &GlobalVolume) -> Result<(), DbError> {
        let mut lease = self.conn()?;
        let conn = lease.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let relocated: Option<(String, bool)> = conn
            .query_row(
                "SELECT id, platform='windows' AND (
                    provider IS NOT ?3 OR filesystem_type IS NOT ?4 OR drive_kind IS NOT ?5)
                 FROM global_volumes WHERE stable_volume_id=?1 AND mount_path IS NOT ?2",
                params![
                    volume.stable_volume_id,
                    volume.mount_path,
                    volume.provider,
                    volume.filesystem_type,
                    volume.drive_kind
                ],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        conn.execute(
            r#"
            INSERT INTO global_volumes (
                id, platform, stable_volume_id, display_name, mount_path,
                filesystem_type, drive_kind, enabled, scope_authorization_state,
                provider, index_status,
                last_error, journal_id, journal_cursor, last_full_index_at,
                last_incremental_sync_at, entry_count, created_at, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)
            ON CONFLICT(stable_volume_id) DO UPDATE SET
                platform = excluded.platform,
                display_name = excluded.display_name,
                mount_path = excluded.mount_path,
                filesystem_type = excluded.filesystem_type,
                drive_kind = excluded.drive_kind,
                provider = CASE
                    -- Keep the legacy fallback marker until explicit schema-44
                    -- reconfirmation can request its required native rebuild.
                    -- All other rows track freshly discovered capability even
                    -- while consent remains revoked.
                    WHEN global_volumes.platform = 'windows'
                     AND global_volumes.scope_authorization_state != 'authorized'
                     AND global_volumes.provider = 'windows_recursive_fallback'
                    THEN global_volumes.provider
                    ELSE excluded.provider
                END,
                operation_revision = operation_revision + CASE WHEN
                    platform IS NOT excluded.platform OR
                    mount_path IS NOT excluded.mount_path OR
                    filesystem_type IS NOT excluded.filesystem_type OR
                    drive_kind IS NOT excluded.drive_kind OR
                    provider IS NOT excluded.provider
                    THEN 1 ELSE 0 END,
                operation_owner_id = CASE WHEN
                    platform IS NOT excluded.platform OR
                    mount_path IS NOT excluded.mount_path OR
                    filesystem_type IS NOT excluded.filesystem_type OR
                    drive_kind IS NOT excluded.drive_kind OR
                    provider IS NOT excluded.provider
                    THEN NULL ELSE operation_owner_id END,
                operation_owner_pid = CASE WHEN
                    platform IS NOT excluded.platform OR
                    mount_path IS NOT excluded.mount_path OR
                    filesystem_type IS NOT excluded.filesystem_type OR
                    drive_kind IS NOT excluded.drive_kind OR
                    provider IS NOT excluded.provider
                    THEN NULL ELSE operation_owner_pid END,
                operation_owner_started_at = CASE WHEN
                    platform IS NOT excluded.platform OR
                    mount_path IS NOT excluded.mount_path OR
                    filesystem_type IS NOT excluded.filesystem_type OR
                    drive_kind IS NOT excluded.drive_kind OR
                    provider IS NOT excluded.provider
                    THEN NULL ELSE operation_owner_started_at END,
                operation_owner_route = CASE WHEN
                    platform IS NOT excluded.platform OR
                    mount_path IS NOT excluded.mount_path OR
                    filesystem_type IS NOT excluded.filesystem_type OR
                    drive_kind IS NOT excluded.drive_kind OR
                    provider IS NOT excluded.provider
                    THEN NULL ELSE operation_owner_route END,
                operation_kind = CASE WHEN
                    platform IS NOT excluded.platform OR
                    mount_path IS NOT excluded.mount_path OR
                    filesystem_type IS NOT excluded.filesystem_type OR
                    drive_kind IS NOT excluded.drive_kind OR
                    provider IS NOT excluded.provider
                    THEN NULL ELSE operation_kind END,
                operation_state = CASE WHEN
                    platform IS NOT excluded.platform OR
                    mount_path IS NOT excluded.mount_path OR
                    filesystem_type IS NOT excluded.filesystem_type OR
                    drive_kind IS NOT excluded.drive_kind OR
                    provider IS NOT excluded.provider
                    THEN NULL ELSE operation_state END,
                -- Whole-volume consent is bound to a specific volume identity
                -- *and* capability. If the same stable id now reports a
                -- different provider, filesystem or drive kind, the previous
                -- authorization cannot be assumed to describe this volume
                -- (GUID->serial drift, letter reuse, cloned serials, a cloud
                -- mount replacing a local disk). Fail closed: reset consent to
                -- the freshly discovered default instead of carrying it over.
                -- Index entries are deliberately left untouched.
                enabled = CASE WHEN
                    global_volumes.filesystem_type IS NOT excluded.filesystem_type OR
                    global_volumes.drive_kind IS NOT excluded.drive_kind OR
                    global_volumes.provider IS NOT excluded.provider
                    THEN excluded.enabled ELSE global_volumes.enabled END,
                scope_authorization_state = CASE WHEN
                    global_volumes.filesystem_type IS NOT excluded.filesystem_type OR
                    global_volumes.drive_kind IS NOT excluded.drive_kind OR
                    global_volumes.provider IS NOT excluded.provider
                    THEN excluded.scope_authorization_state
                    ELSE global_volumes.scope_authorization_state END,
                updated_at = excluded.updated_at
            "#,
            params![
                volume.id,
                volume.platform,
                volume.stable_volume_id,
                volume.display_name,
                volume.mount_path,
                volume.filesystem_type,
                volume.drive_kind,
                bool_to_i64(volume.enabled),
                volume.scope_authorization_state,
                volume.provider,
                volume.index_status,
                volume.last_error,
                volume.journal_id,
                volume.journal_cursor,
                volume.last_full_index_at,
                volume.last_incremental_sync_at,
                volume.entry_count,
                volume.created_at,
                volume.updated_at,
            ],
        )?;
        if let Some((id, capability_changed)) = relocated {
            // The mount and all absolute-path projections switch in one
            // transaction. Never derive new paths from a stale USN baseline.
            if capability_changed {
                // Quarantine the prior generation across a capability change.
                // Reconsent alone must not expose its old absolute paths.
                conn.execute(
                    "UPDATE global_volumes SET coverage_pending=1,
                         index_status='rebuild_required',
                         rebuild_intent_revision=CASE WHEN rebuild_intent_revision=rebuild_completed_revision
                             THEN rebuild_intent_revision+1 ELSE rebuild_intent_revision END
                     WHERE id=?1", [id])?;
            } else {
                Self::retire_relocated_source(&conn, &id)?;
            }
        }
        conn.commit()?;
        Ok(())
    }

    fn retire_relocated_source(tx: &Transaction<'_>, id: &str) -> Result<(), DbError> {
        Self::retire_volume_entries_tx(tx, id, false)?;
        tx.execute(
            "UPDATE global_volumes SET journal_id=NULL, journal_cursor=NULL,
                last_full_index_at=NULL, last_incremental_sync_at=NULL,
                index_status=CASE WHEN enabled=1 THEN 'rebuild_required' ELSE index_status END,
                rebuild_intent_revision=CASE WHEN rebuild_intent_revision=rebuild_completed_revision
                    THEN rebuild_intent_revision+1 ELSE rebuild_intent_revision END
             WHERE id=?1",
            [id],
        )?;
        Ok(())
    }

    pub fn list_global_volumes(&self) -> Result<Vec<GlobalVolume>, DbError> {
        let conn = self.conn()?;
        let mut statement = conn.prepare(
            r#"
            SELECT id, platform, stable_volume_id, display_name, mount_path,
                   filesystem_type, drive_kind, enabled, scope_authorization_state,
                   provider, index_status,
                   last_error, journal_id, journal_cursor, last_full_index_at,
                   last_incremental_sync_at, entry_count, created_at, updated_at
            FROM global_volumes
            ORDER BY mount_path COLLATE NOCASE
            "#,
        )?;
        let rows = statement.query_map([], map_global_volume)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(DbError::from)
    }

    /// Read persisted row totals for the isolated native QA probe.
    #[cfg(feature = "native-qa")]
    pub fn native_qa_global_entry_counts(&self, volume_id: &str) -> Result<(i64, i64), DbError> {
        let conn = self.conn()?;
        conn.query_row(
            "SELECT COUNT(*),COALESCE(SUM(CASE WHEN is_stale=0 THEN 1 ELSE 0 END),0) FROM global_entries WHERE volume_id=?1",
            params![volume_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(DbError::from)
    }

    pub fn get_global_volume(&self, id: &str) -> Result<Option<GlobalVolume>, DbError> {
        let conn = self.conn()?;
        Self::get_global_volume_on(&conn, id)
    }

    pub(super) fn get_global_volume_on(
        conn: &Connection,
        id: &str,
    ) -> Result<Option<GlobalVolume>, DbError> {
        conn.query_row(
            r#"
            SELECT id, platform, stable_volume_id, display_name, mount_path,
                   filesystem_type, drive_kind, enabled, scope_authorization_state,
                   provider, index_status,
                   last_error, journal_id, journal_cursor, last_full_index_at,
                   last_incremental_sync_at, entry_count, created_at, updated_at
            FROM global_volumes WHERE id = ?1
            "#,
            params![id],
            map_global_volume,
        )
        .optional()
        .map_err(DbError::from)
    }

    pub(crate) fn global_index_operation_state(
        &self,
        id: &str,
    ) -> Result<Option<SourceOperationState>, DbError> {
        let conn = self.conn()?;
        conn.query_row(
            r#"
            SELECT operation_revision, operation_owner_id, operation_state,
                   operation_owner_route, operation_kind,
                   rebuild_intent_revision, rebuild_completed_revision
            FROM global_volumes WHERE id = ?1
            "#,
            params![id],
            |row| {
                Ok(SourceOperationState {
                    revision: row.get(0)?,
                    owner_id: row.get(1)?,
                    operation_state: row.get(2)?,
                    operation_route: row.get(3)?,
                    operation_kind: row.get(4)?,
                    rebuild_intent_revision: row.get(5)?,
                    rebuild_completed_revision: row.get(6)?,
                })
            },
        )
        .optional()
        .map_err(DbError::from)
    }

    /// Persist a coalesced rebuild request without changing committed source health
    /// or the active index. The intent is cleared only by a successful owned rebuild.
    pub(crate) fn request_global_index_rebuild(&self, id: &str) -> Result<bool, DbError> {
        let conn = self.conn()?;
        let changed = conn.execute(
            r#"
            UPDATE global_volumes
            SET rebuild_intent_revision = CASE
                    WHEN rebuild_intent_revision = rebuild_completed_revision
                    THEN rebuild_intent_revision + 1
                    ELSE rebuild_intent_revision
                END
            WHERE id = ?1 AND enabled = 1
              AND (platform != 'windows' OR scope_authorization_state = 'authorized')
            "#,
            params![id],
        )?;
        Ok(changed == 1)
    }

    /// Older automatic MFT rebuilds could retire an entire baseline, then
    /// replace rebuild_required with paused without recording rebuild intent.
    /// A genuinely empty drive or ordinary USN deletes ('deleted') aren't
    /// sufficient evidence. Both probes use the volume/is_stale index.
    pub(crate) fn has_retired_mft_baseline(&self, id: &str) -> Result<bool, DbError> {
        Ok(self.conn()?.query_row(
            "SELECT NOT EXISTS (
                SELECT 1 FROM global_entries WHERE volume_id=?1 AND is_stale=0
            ) AND EXISTS (
                SELECT 1 FROM global_entries
                WHERE volume_id=?1 AND is_stale=1 AND scope_decision='unseen'
            )",
            [id],
            |row| row.get(0),
        )?)
    }

    /// Claim one source only after the caller has real operation admission.
    /// The revision fences every later provider write and terminal result.
    pub(crate) fn claim_global_index_operation(
        &self,
        volume: &GlobalVolume,
        operation_id: &str,
        kind: SourceOperationKind,
        route: SourceOperationRoute,
    ) -> Result<Option<SourceOperationOwner>, DbError> {
        self.claim_global_index_operation_with_process_check(
            volume,
            operation_id,
            kind,
            route,
            process_instance_is_alive,
            |_| false,
        )
    }

    #[cfg(windows)]
    pub(crate) fn claim_global_index_direct_after_not_sent(
        &self,
        volume: &GlobalVolume,
        operation_id: &str,
        kind: SourceOperationKind,
        service_stopped: impl FnOnce(i64) -> bool,
    ) -> Result<Option<SourceOperationOwner>, DbError> {
        self.claim_global_index_operation_with_process_check(
            volume,
            operation_id,
            kind,
            SourceOperationRoute::Direct,
            process_instance_is_alive,
            service_stopped,
        )
    }

    #[cfg(test)]
    pub(crate) fn claim_global_index_operation_with_process_check_for_test<F>(
        &self,
        volume: &GlobalVolume,
        operation_id: &str,
        kind: SourceOperationKind,
        route: SourceOperationRoute,
        process_is_alive: F,
    ) -> Result<Option<SourceOperationOwner>, DbError>
    where
        F: FnMut(i64, i64) -> Option<bool>,
    {
        self.claim_global_index_operation_with_process_check(
            volume,
            operation_id,
            kind,
            route,
            process_is_alive,
            |_| false,
        )
    }

    fn claim_global_index_operation_with_process_check<F>(
        &self,
        volume: &GlobalVolume,
        operation_id: &str,
        kind: SourceOperationKind,
        route: SourceOperationRoute,
        mut process_is_alive: F,
        service_stopped: impl FnOnce(i64) -> bool,
    ) -> Result<Option<SourceOperationOwner>, DbError>
    where
        F: FnMut(i64, i64) -> Option<bool>,
    {
        let (owner_pid, owner_started_at) = current_process_identity()?;

        // Keep both the pooled connection and its read statement out of the OS
        // process lookup below. The lookup may refresh system process state and
        // must not run while SQLite's IMMEDIATE writer reservation is held.
        let precheck_snapshot = {
            let conn = self.conn()?;
            query_global_index_operation_claim_snapshot(&conn, volume)?
        };
        let Some(precheck_snapshot) = precheck_snapshot else {
            return Ok(None);
        };

        let (existing_owner_locally_active, requested_id_locally_active) = {
            let active_operations = LOCAL_GLOBAL_INDEX_OPERATIONS
                .get_or_init(|| Mutex::new(HashSet::new()))
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            (
                precheck_snapshot
                    .owner_id
                    .as_ref()
                    .is_some_and(|owner_id| active_operations.contains(owner_id)),
                active_operations.contains(operation_id),
            )
        };
        if requested_id_locally_active
            || (route == SourceOperationRoute::Direct
                && precheck_snapshot.owner_route.as_deref() == Some("service")
                && precheck_snapshot.owner_id.as_deref() == Some(operation_id))
            || !global_index_operation_snapshot_allows_claim(
                &precheck_snapshot,
                owner_pid,
                owner_started_at,
                existing_owner_locally_active,
                route,
                &mut process_is_alive,
                service_stopped,
            )
        {
            return Ok(None);
        }

        let mut conn = self.conn()?;
        let transaction = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current_snapshot = query_global_index_operation_claim_snapshot(&transaction, volume)?;
        if current_snapshot.as_ref() != Some(&precheck_snapshot) {
            transaction.rollback()?;
            return Ok(None);
        }

        let next_revision = precheck_snapshot.revision.checked_add(1).ok_or_else(|| {
            DbError::Validation("global_index_operation_revision_exhausted".into())
        })?;
        // The claim replaces rebuild_required with indexing. Preserve the
        // obligation in this same fenced transaction even for automatic MFT
        // recovery, so a pause, failed write or process exit can't erase it.
        let changed = transaction.execute(
            r#"
            UPDATE global_volumes
            SET coverage_included = CASE WHEN ?9 IN ('initial','rebuild') THEN 0 ELSE coverage_included END,
                rebuild_intent_revision = CASE
                    WHEN ?9 = 'rebuild' AND platform = 'windows' AND provider = 'windows_mft_usn'
                     AND rebuild_intent_revision = rebuild_completed_revision
                    THEN rebuild_intent_revision + 1 ELSE rebuild_intent_revision END,
                coverage_excluded = CASE WHEN ?9 IN ('initial','rebuild') THEN 0 ELSE coverage_excluded END,
                coverage_undetermined = CASE WHEN ?9 IN ('initial','rebuild') THEN 0 ELSE coverage_undetermined END,
                operation_revision = ?4,
                operation_owner_id = ?5,
                operation_owner_pid = ?6,
                operation_owner_started_at = ?7,
                operation_owner_route = ?8,
                operation_kind = ?9,
                operation_state = 'running',
                index_status = ?11,
                last_error = CASE WHEN index_status = ?12 THEN last_error ELSE NULL END,
                updated_at = ?13
            WHERE id = ?1 AND stable_volume_id = ?2 AND provider = ?3
              AND enabled = 1 AND operation_revision = ?10
              AND operation_owner_id IS ?14
              AND operation_owner_pid IS ?15
              AND operation_owner_started_at IS ?16
              AND operation_owner_route IS ?17
              AND operation_kind IS ?18
              AND operation_state IS ?19
              AND NOT EXISTS (
                  SELECT 1 FROM global_volumes AS other_owner
                  WHERE other_owner.id <> ?1
                    AND other_owner.operation_owner_id = ?5
              )
            "#,
            params![
                volume.id,
                volume.stable_volume_id,
                volume.provider,
                next_revision,
                operation_id,
                owner_pid,
                owner_started_at,
                route.as_db_value(),
                kind.as_db_value(),
                precheck_snapshot.revision,
                kind.admitted_status(),
                INDEX_STATUS_PERMISSION_REQUIRED,
                unix_now(),
                precheck_snapshot.owner_id,
                precheck_snapshot.owner_pid,
                precheck_snapshot.owner_started_at,
                precheck_snapshot.owner_route,
                precheck_snapshot.operation_kind,
                precheck_snapshot.operation_state,
            ],
        )?;
        if changed != 1 {
            transaction.rollback()?;
            return Ok(None);
        }
        if !register_local_global_index_operation(operation_id) {
            transaction.rollback()?;
            return Ok(None);
        }
        if let Err(error) = transaction.commit() {
            unregister_local_global_index_operation(operation_id);
            return Err(DbError::from(error));
        }
        Ok(Some(SourceOperationOwner {
            volume_id: volume.id.clone(),
            revision: next_revision,
            operation_id: operation_id.to_string(),
        }))
    }

    pub(crate) fn mark_global_index_operation_unknown(
        &self,
        owner: &SourceOperationOwner,
    ) -> Result<bool, DbError> {
        let conn = self.conn()?;
        let changed = conn.execute(
            r#"
            UPDATE global_volumes SET operation_state = 'unknown'
            WHERE id = ?1 AND operation_revision = ?2
              AND operation_owner_id = ?3 AND operation_state = 'running'
            "#,
            params![owner.volume_id, owner.revision, owner.operation_id],
        )?;
        if changed == 1 {
            unregister_local_global_index_operation(&owner.operation_id);
        }
        Ok(changed == 1)
    }

    pub(crate) fn forget_local_global_index_operation(&self, owner: &SourceOperationOwner) {
        unregister_local_global_index_operation(&owner.operation_id);
    }

    #[cfg(test)]
    pub(crate) fn finish_global_index_operation(
        &self,
        owner: &SourceOperationOwner,
        status: &str,
        error: Option<&str>,
        full_index_at: Option<i64>,
        incremental_sync_at: Option<i64>,
        complete_rebuild_intent: bool,
    ) -> Result<bool, DbError> {
        self.finish_global_index_operation_with_cancel(
            owner,
            status,
            error,
            (full_index_at, incremental_sync_at),
            complete_rebuild_intent,
            &|| false,
        )
    }

    pub(crate) fn finish_global_index_operation_with_cancel(
        &self,
        owner: &SourceOperationOwner,
        status: &str,
        error: Option<&str>,
        timestamps: (Option<i64>, Option<i64>),
        complete_rebuild_intent: bool,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<bool, DbError> {
        let (full_index_at, incremental_sync_at) = timestamps;
        let mut conn = self.conn()?;
        let changed = conn.execute(
            r#"
            UPDATE global_volumes
            SET index_status = ?4,
                coverage_pending = CASE WHEN ?8 = 1 AND ?4 IN ('ready','watcher_unavailable','fsevents_unavailable') THEN 0 ELSE coverage_pending END,
                last_error = ?5,
                last_full_index_at = COALESCE(?6, last_full_index_at),
                last_incremental_sync_at = COALESCE(?7, last_incremental_sync_at),
                rebuild_completed_revision = CASE WHEN ?8 = 1 AND (coverage_pending=0 OR ?4 IN ('ready','watcher_unavailable','fsevents_unavailable'))
                    THEN rebuild_intent_revision ELSE rebuild_completed_revision END,
                operation_owner_id = NULL,
                operation_owner_pid = NULL,
                operation_owner_started_at = NULL,
                operation_owner_route = NULL,
                operation_kind = NULL,
                operation_state = NULL,
                updated_at = ?9
            WHERE id = ?1 AND operation_revision = ?2
              AND operation_owner_id = ?3 AND operation_state = 'running'
            "#,
            params![
                owner.volume_id,
                owner.revision,
                owner.operation_id,
                status,
                error,
                full_index_at,
                incremental_sync_at,
                bool_to_i64(complete_rebuild_intent),
                unix_now(),
            ],
        )?;
        if changed == 1 {
            unregister_local_global_index_operation(&owner.operation_id);
            if status == INDEX_STATUS_READY && error.is_none() {
                // The source has committed. Maintenance can defer independently
                // and must never turn a published operation into a failed one.
                self.maintain_index_storage_cancellable(&mut conn, owner, cancelled);
            }
        }
        Ok(changed == 1)
    }

    pub(crate) fn update_global_volume_checkpoint_owned(
        &self,
        owner: &SourceOperationOwner,
        journal_id: Option<&str>,
        journal_cursor: Option<&str>,
    ) -> Result<bool, DbError> {
        let conn = self.conn()?;
        let changed = conn.execute(
            r#"
            UPDATE global_volumes
            SET journal_id = COALESCE(?4, journal_id),
                journal_cursor = COALESCE(?5, journal_cursor),
                updated_at = ?6
            WHERE id = ?1 AND operation_revision = ?2
              AND operation_owner_id = ?3 AND operation_state = 'running' AND enabled = 1
            "#,
            params![
                owner.volume_id,
                owner.revision,
                owner.operation_id,
                journal_id,
                journal_cursor,
                unix_now(),
            ],
        )?;
        Ok(changed == 1)
    }

    pub(crate) fn update_global_volume_state_owned(
        &self,
        owner: &SourceOperationOwner,
        status: &str,
        error: Option<&str>,
    ) -> Result<bool, DbError> {
        let conn = self.conn()?;
        let changed = conn.execute(
            r#"
            UPDATE global_volumes
            SET index_status = ?4, last_error = ?5, updated_at = ?6
            WHERE id = ?1 AND operation_revision = ?2
              AND operation_owner_id = ?3 AND operation_state = 'running' AND enabled = 1
            "#,
            params![
                owner.volume_id,
                owner.revision,
                owner.operation_id,
                status,
                error,
                unix_now(),
            ],
        )?;
        Ok(changed == 1)
    }

    pub(crate) fn update_global_volume_provider_owned(
        &self,
        owner: &SourceOperationOwner,
        provider: &str,
    ) -> Result<bool, DbError> {
        let conn = self.conn()?;
        let changed = conn.execute(
            r#"
            UPDATE global_volumes
            SET provider = ?4, updated_at = ?5
            WHERE id = ?1 AND operation_revision = ?2
              AND operation_owner_id = ?3 AND operation_state = 'running' AND enabled = 1
            "#,
            params![
                owner.volume_id,
                owner.revision,
                owner.operation_id,
                provider,
                unix_now(),
            ],
        )?;
        Ok(changed == 1)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_global_volume_state(
        &self,
        id: &str,
        status: &str,
        error: Option<&str>,
        journal_id: Option<&str>,
        journal_cursor: Option<&str>,
        full_index_at: Option<i64>,
        incremental_sync_at: Option<i64>,
    ) -> Result<(), DbError> {
        let conn = self.conn()?;
        conn.execute(
            r#"
            UPDATE global_volumes
            SET index_status = ?2,
                last_error = ?3,
                journal_id = COALESCE(?4, journal_id),
                journal_cursor = COALESCE(?5, journal_cursor),
                last_full_index_at = COALESCE(?6, last_full_index_at),
                last_incremental_sync_at = COALESCE(?7, last_incremental_sync_at),
                updated_at = ?8
            WHERE id = ?1
            "#,
            params![
                id,
                status,
                error,
                journal_id,
                journal_cursor,
                full_index_at,
                incremental_sync_at,
                unix_now()
            ],
        )?;
        Ok(())
    }

    pub(crate) fn update_global_volume_state_if_unowned(
        &self,
        id: &str,
        status: &str,
        error: Option<&str>,
    ) -> Result<bool, DbError> {
        let conn = self.conn()?;
        let changed = conn.execute(
            r#"
            UPDATE global_volumes
            SET index_status = ?2, last_error = ?3, updated_at = ?4
            WHERE id = ?1 AND operation_owner_id IS NULL
            "#,
            params![id, status, error, unix_now()],
        )?;
        Ok(changed == 1)
    }

    pub fn set_global_volume_enabled(&self, id: &str, enabled: bool) -> Result<(), DbError> {
        self.set_global_volume_enabled_before_update(id, enabled, || {})
    }

    pub(crate) fn set_global_volume_enabled_before_update(
        &self,
        id: &str,
        enabled: bool,
        before_update: impl FnOnce(),
    ) -> Result<(), DbError> {
        let conn = self.conn()?;
        before_update();
        let changed = conn.execute(
            r#"
            UPDATE global_volumes
            SET enabled = ?2,
                operation_revision = operation_revision + CASE WHEN enabled != ?2 THEN 1 ELSE 0 END,
                operation_owner_id = CASE WHEN enabled != ?2 THEN NULL ELSE operation_owner_id END,
                operation_owner_pid = CASE WHEN enabled != ?2 THEN NULL ELSE operation_owner_pid END,
                operation_owner_started_at = CASE WHEN enabled != ?2 THEN NULL ELSE operation_owner_started_at END,
                operation_owner_route = CASE WHEN enabled != ?2 THEN NULL ELSE operation_owner_route END,
                operation_kind = CASE WHEN enabled != ?2 THEN NULL ELSE operation_kind END,
                operation_state = CASE WHEN enabled != ?2 THEN NULL ELSE operation_state END,
                updated_at = ?3
            WHERE id = ?1
              AND (?2 = 0 OR platform != 'windows' OR scope_authorization_state = 'authorized')
            "#,
            params![id, bool_to_i64(enabled), unix_now()],
        )?;
        if changed == 1 {
            return Ok(());
        }
        // This read only selects an error message; it never authorizes a write.
        let exists: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM global_volumes WHERE id = ?1)",
            [id],
            |row| row.get(0),
        )?;
        Err(DbError::Validation(if exists {
            "global_index_source_authorization_required".into()
        } else {
            "global_index_source_missing".into()
        }))
    }

    pub fn authorize_global_volume(
        &self,
        id: &str,
        confirmed: bool,
        discovered: &GlobalVolume,
    ) -> Result<(), DbError> {
        if !confirmed {
            return Err(DbError::Validation(
                "global_index_scope_confirmation_required".into(),
            ));
        }
        if discovered.id != id
            || discovered.platform != "windows"
            || discovered.drive_kind != "fixed"
            || !discovered.filesystem_type.eq_ignore_ascii_case("ntfs")
            || discovered.provider != PROVIDER_WINDOWS_MFT_USN
            || discovered.stable_volume_id.is_empty()
        {
            return Err(DbError::Validation(
                "global_index_source_not_authorizable".into(),
            ));
        }
        let conn = self.conn()?;
        let changed = conn.execute(
            r#"
            UPDATE global_volumes
            SET scope_authorization_state = 'authorized', enabled = 1,
                provider = 'windows_mft_usn',
                index_status = CASE
                    WHEN provider = 'windows_recursive_fallback' THEN 'rebuild_required'
                    ELSE index_status
                END,
                operation_revision = operation_revision + CASE
                    WHEN provider != 'windows_mft_usn' THEN 1 ELSE 0
                END,
                operation_owner_id = CASE WHEN provider != 'windows_mft_usn' THEN NULL ELSE operation_owner_id END,
                operation_owner_pid = CASE WHEN provider != 'windows_mft_usn' THEN NULL ELSE operation_owner_pid END,
                operation_owner_started_at = CASE WHEN provider != 'windows_mft_usn' THEN NULL ELSE operation_owner_started_at END,
                operation_owner_route = CASE WHEN provider != 'windows_mft_usn' THEN NULL ELSE operation_owner_route END,
                operation_kind = CASE WHEN provider != 'windows_mft_usn' THEN NULL ELSE operation_kind END,
                operation_state = CASE WHEN provider != 'windows_mft_usn' THEN NULL ELSE operation_state END,
                updated_at = ?2
            WHERE id = ?1 AND platform = 'windows' AND drive_kind = 'fixed'
              AND lower(filesystem_type) = 'ntfs'
              AND stable_volume_id = ?3
              AND provider IN ('windows_mft_usn', 'windows_recursive_fallback')
            "#,
            params![id, unix_now(), discovered.stable_volume_id],
        )?;
        if changed == 1 {
            Ok(())
        } else {
            Err(DbError::Validation(
                "global_index_source_not_authorizable".into(),
            ))
        }
    }

    pub fn update_global_volume_provider(&self, id: &str, provider: &str) -> Result<(), DbError> {
        let conn = self.conn()?;
        conn.execute(
            "UPDATE global_volumes SET provider = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, provider, unix_now()],
        )?;
        Ok(())
    }

    /// Trusted repository fixture/import primitive, not a renderer command.
    /// Native Global Index producers must use the source-owned admission method.
    pub fn upsert_global_entries_batch(
        &self,
        entries: &[GlobalEntryInput],
    ) -> Result<usize, DbError> {
        self.upsert_global_entries_batch_inner(entries, None, false)
            .map(|(count, _)| count)
    }

    #[cfg(test)]
    pub(crate) fn upsert_global_entries_batch_owned(
        &self,
        entries: &[GlobalEntryInput],
        owner: &SourceOperationOwner,
    ) -> Result<usize, DbError> {
        self.upsert_global_entries_batch_inner(entries, Some(owner), false)
            .map(|(count, _)| count)
    }

    pub(crate) fn upsert_global_entries_batch_owned_timed(
        &self,
        entries: &[GlobalEntryInput],
        owner: &SourceOperationOwner,
    ) -> Result<(usize, GlobalIndexBatchTiming), DbError> {
        self.upsert_global_entries_batch_inner(entries, Some(owner), false)
    }

    pub(crate) fn upsert_mft_fallback_batch(
        &self,
        entries: &[GlobalEntryInput],
        owner: &SourceOperationOwner,
    ) -> Result<(usize, GlobalIndexBatchTiming), DbError> {
        self.upsert_global_entries_batch_inner(entries, Some(owner), true)
    }

    pub(crate) fn begin_initial_global_source_fts_bulk_build_owned_timed(
        &self,
        owner: &SourceOperationOwner,
    ) -> Result<(bool, GlobalIndexBatchTiming), DbError> {
        let mut timing = GlobalIndexBatchTiming::default();
        let connection_started = Instant::now();
        let mut conn = self.conn()?;
        timing.connection_acquisition = connection_started.elapsed();
        let started = begin_initial_global_source_fts_bulk_build(
            &mut conn,
            owner,
            &mut timing,
            true,
            &|| false,
        )?;
        timing.sqlite_transaction =
            timing.transaction_acquisition + timing.commit + timing.fts_bulk_build;
        Ok((started, timing))
    }

    pub(crate) fn finish_initial_global_source_fts_bulk_build_owned_timed(
        &self,
        owner: &SourceOperationOwner,
    ) -> Result<GlobalIndexBatchTiming, DbError> {
        let mut timing = GlobalIndexBatchTiming::default();
        let connection_started = Instant::now();
        let mut conn = self.conn()?;
        timing.connection_acquisition = connection_started.elapsed();
        let started = Instant::now();
        continue_fts_bulk_build(&mut conn, &owner.volume_id, Some(owner), &mut timing)?;
        timing.fts_bulk_build = started.elapsed();
        timing.sqlite_transaction = timing.fts_bulk_build;
        Ok(timing)
    }

    /// Persist a completed filename-first MFT catalogue in bounded shared-DB
    /// transactions. Existing sources keep trigger-maintained FTS; a new empty
    /// source uses its durable rowid cursor to populate FTS in bounded chunks.
    pub(crate) fn upsert_transient_mft_catalog_bulk_owned_timed(
        &self,
        request: TransientMftCatalogWriteRequest<'_>,
    ) -> Result<(usize, GlobalIndexBatchTiming), DbError> {
        let mut no_op_observer = |_, _| Ok(());
        self.upsert_transient_mft_catalog_bulk_owned_timed_inner(request, &mut no_op_observer)
    }

    #[cfg(test)]
    pub(crate) fn upsert_transient_mft_catalog_bulk_owned_with_commit_observer(
        &self,
        request: TransientMftCatalogWriteRequest<'_>,
        after_batch_commit: &mut impl FnMut(usize, usize) -> Result<(), DbError>,
    ) -> Result<(usize, GlobalIndexBatchTiming), DbError> {
        self.upsert_transient_mft_catalog_bulk_owned_timed_inner(request, after_batch_commit)
    }

    fn upsert_transient_mft_catalog_bulk_owned_timed_inner(
        &self,
        request: TransientMftCatalogWriteRequest<'_>,
        after_batch_commit: &mut impl FnMut(usize, usize) -> Result<(), DbError>,
    ) -> Result<(usize, GlobalIndexBatchTiming), DbError> {
        let TransientMftCatalogWriteRequest {
            volume_id,
            operation_id,
            entry_count,
            batch_size,
            staged_policy_revision,
            owner,
            cancellation,
        } = request;
        let check_cancelled = || ensure_index_persistence_active(cancellation.is_cancelled());
        check_cancelled()?;
        let mut timing = GlobalIndexBatchTiming::default();
        if entry_count == 0 {
            return Ok((0, timing));
        }
        if volume_id != owner.volume_id.as_str()
            || operation_id != owner.operation_id.as_str()
            || batch_size == 0
        {
            return Err(DbError::Validation(
                "transient_initial_catalog_owner_mismatch".into(),
            ));
        }

        // SQLite's WAL autocheckpoint is connection-local. A large initial
        // MFT load suppresses it on the repository writer below, so suppress
        // it on other pooled leases too; otherwise an ordinary Files,
        // Journal, or Settings commit can inherit the index's entire
        // checkpoint and hold the shared writer slot for hundreds of ms.
        // Each pooled lease restores its prior threshold before returning.
        let _wal_checkpoint_session = (entry_count >= INITIAL_MFT_LARGE_SOURCE_THRESHOLD)
            .then(|| self.begin_initial_index_wal_checkpoint_session());

        let source = self
            .get_global_volume(volume_id)?
            .ok_or_else(|| DbError::Validation("global_index_operation_owner_lost".into()))?;
        let state = self
            .global_index_operation_state(volume_id)?
            .ok_or_else(|| DbError::Validation("global_index_operation_owner_lost".into()))?;
        if !source.enabled
            || (source.platform == "windows"
                && source.scope_authorization_state != SCOPE_AUTHORIZATION_AUTHORIZED)
            || state.revision != owner.revision
            || state.owner_id.as_deref() != Some(operation_id)
        {
            return Err(DbError::Validation(
                "global_index_operation_owner_lost".into(),
            ));
        }
        if !super::coverage::source_identity_current(&source) {
            return Err(DbError::Validation(
                "global_index_source_identity_changed".into(),
            ));
        }

        let sqlite_started = Instant::now();
        let connection_started = Instant::now();
        let mut conn = self.conn()?;
        timing.connection_acquisition = connection_started.elapsed();
        let fts_bulk_build_active = begin_initial_global_source_fts_bulk_build(
            &mut conn,
            owner,
            &mut timing,
            entry_count >= INITIAL_MFT_FTS_BUILD_BATCH_SIZE as usize,
            &|| cancellation.is_cancelled(),
        )?;
        // A rebuild may use the FTS cursor with old, now-stale rows.
        // Only a genuinely empty source can use the insert-only fast path.
        let insert_only = fts_bulk_build_active
            && !conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM global_entries WHERE volume_id=?1)",
                [volume_id],
                |row| row.get::<_, bool>(0),
            )?;
        let previous_journal_size_limit =
            conn.query_row("PRAGMA journal_size_limit", [], |row| row.get::<_, i64>(0))?;
        let previous_cache_size =
            conn.query_row("PRAGMA cache_size", [], |row| row.get::<_, i64>(0))?;
        let previous_cache_spill =
            conn.query_row("PRAGMA cache_spill", [], |row| row.get::<_, i64>(0))?;
        let previous_wal_autocheckpoint =
            conn.query_row("PRAGMA wal_autocheckpoint", [], |row| row.get::<_, i64>(0))?;
        // Keep the bounded entry+FTS batch in SQLite's page cache. The
        // connection's normal 2 MiB cache spills dirty index pages into WAL
        // before commit; disabling spill for this bounded writer prevents
        // multiple WAL frames for the same repeatedly updated pages. Restore
        // both connection-local settings before returning the lease to the
        // pool.
        let enlarged_writer_cache = entry_count >= INITIAL_MFT_LARGE_SOURCE_THRESHOLD;
        if enlarged_writer_cache {
            conn.pragma_update(None, "cache_size", -INITIAL_MFT_WRITER_CACHE_KIB)?;
            if let Err(error) = conn.pragma_update(None, "cache_spill", false) {
                let _ = conn.pragma_update(None, "cache_size", previous_cache_size);
                return Err(error.into());
            }
        }
        if let Err(error) =
            conn.pragma_update(None, "journal_size_limit", INITIAL_MFT_WAL_SIZE_LIMIT_BYTES)
        {
            if enlarged_writer_cache {
                let _ = conn.pragma_update(None, "cache_spill", previous_cache_spill);
                let _ = conn.pragma_update(None, "cache_size", previous_cache_size);
            }
            return Err(error.into());
        }
        // For large initial loads, let several committed batches share the
        // WAL before restarting it. SQLite's per-transaction PASSIVE
        // autocheckpoint rewrites hot global-entry and FTS pages to the main
        // database after every batch, while the WAL itself cannot be reused
        // until its readers release their snapshots. RESTART checkpoints are
        // scheduled below with a zero busy timeout; if a reader is active,
        // the committed data remains safe and the next interval retries.
        if enlarged_writer_cache {
            if let Err(error) = conn.pragma_update(None, "wal_autocheckpoint", 0) {
                let _ = conn.pragma_update(None, "journal_size_limit", previous_journal_size_limit);
                let _ = conn.pragma_update(None, "cache_spill", previous_cache_spill);
                let _ = conn.pragma_update(None, "cache_size", previous_cache_size);
                return Err(error.into());
            }
        }
        // The QA trace records both the normal shared policy and the
        // connection-local policy used by the bounded initial writer.
        let qa_trace_active = crate::global_index::qa_trace::is_enabled();
        if qa_trace_active {
            let cache_size = conn
                .query_row("PRAGMA cache_size", [], |row| row.get::<_, i64>(0))
                .unwrap_or(-1);
            let cache_spill = conn
                .query_row("PRAGMA cache_spill", [], |row| row.get::<_, i64>(0))
                .unwrap_or(-1);
            let journal_size_limit = conn
                .query_row("PRAGMA journal_size_limit", [], |row| row.get::<_, i64>(0))
                .unwrap_or(-1);
            let wal_autocheckpoint = conn
                .query_row("PRAGMA wal_autocheckpoint", [], |row| row.get::<_, i64>(0))
                .unwrap_or(-1);
            crate::global_index::qa_trace::record(&format!(
                "global_index_initial_writer_config wal_autocheckpoint_before={} wal_autocheckpoint_during={} cache_size_pages={cache_size} cache_spill={cache_spill} journal_size_limit={journal_size_limit}",
                previous_wal_autocheckpoint,
                wal_autocheckpoint,
            ));
        }
        let canonical_writer = canonical_scope_decision_writes();
        #[cfg(test)]
        let upsert_sql = if canonical_writer {
            UPSERT_GLOBAL_ENTRY_SQL_CANONICAL
        } else if insert_only {
            INSERT_GLOBAL_ENTRY_SQL_INITIAL
        } else {
            UPSERT_GLOBAL_ENTRY_SQL
        };
        #[cfg(not(test))]
        let upsert_sql = if insert_only {
            INSERT_GLOBAL_ENTRY_SQL_INITIAL
        } else {
            UPSERT_GLOBAL_ENTRY_SQL
        };
        let write_result = (|| -> Result<(usize, bool), DbError> {
            let mut offset = 0usize;
            let mut processed_entries = 0usize;
            let mut batches_committed = 0usize;
            let mut has_eligible_pending_work = false;
            while offset < entry_count {
                check_cancelled()?;
                let batch = self
                    .filename_search
                    .transient_catalog_batch(volume_id, operation_id, offset, batch_size)
                    .ok_or_else(|| {
                        DbError::Validation("transient_initial_catalog_lost_before_persist".into())
                    })?;
                let entries = &batch.entries;
                let ids = &batch.ids;
                let decisions = &batch.decisions;
                if entries.is_empty()
                    || entries.len() > batch_size
                    || entries.len() != ids.len()
                    || entries.len() != batch.normalized_names.len()
                    || entries.len() != decisions.len()
                    || offset.saturating_add(entries.len()) > entry_count
                    || entries.iter().any(|entry| entry.volume_id != volume_id)
                    || decisions
                        .iter()
                        .any(|decision| decision.reason() == "outside_authorized_source")
                {
                    return Err(DbError::Validation(
                        "transient_initial_catalog_batch_invalid".into(),
                    ));
                }

                if qa_trace_active {
                    let _ = crate::global_index::qa_trace::take_page_cache_counters(&conn);
                }
                let entry_upsert_before = timing.entry_upsert;
                let record_decisions_before = timing.record_decisions;
                let fts_bulk_build_before = timing.fts_bulk_build;
                let transaction_started = Instant::now();
                let transaction = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                timing.transaction_acquisition += transaction_started.elapsed();
                let transaction_lock_wait = transaction_started.elapsed();
                let _transaction_trace = crate::global_index::qa_trace::TransactionTrace::start(
                    "write",
                    "global_index.initial_mft_batch",
                );
                let writer_lock_started = Instant::now();
                let setup_started = Instant::now();
                ensure_source_operation_owner_tx(&transaction, owner)?;
                let policy_started = Instant::now();
                let policy = super::coverage::load_policy(&transaction)?;
                timing.coverage_policy_load += policy_started.elapsed();
                if policy.revision != staged_policy_revision {
                    return Err(DbError::Validation(
                        "global_index_scope_policy_changed".into(),
                    ));
                }
                let mut statement = transaction.prepare(upsert_sql)?;
                let scope_policies = load_enabled_scope_policies(&transaction)?;
                timing.transaction_setup += setup_started.elapsed();

                for (((input, entry_id), normalized_name), decision) in entries
                    .iter()
                    .zip(ids)
                    .zip(&batch.normalized_names)
                    .zip(decisions)
                {
                    check_cancelled()?;
                    let visible = decision.visible();
                    if !visible && !input.is_directory {
                        continue;
                    }
                    let scope_decision = if input.is_directory && !visible {
                        "minimal_ancestor"
                    } else if matches!(decision, super::coverage::Decision::Undetermined(_)) {
                        "undetermined"
                    } else if visible {
                        "include"
                    } else {
                        decision.reason()
                    };
                    let scope_decision = if canonical_writer {
                        None
                    } else {
                        Some(scope_decision)
                    };
                    let upsert_started = Instant::now();
                    let normalized_path = normalize_path(&input.path);
                    execute_entry_upsert(
                        &transaction,
                        &mut statement,
                        upsert_sql,
                        EntryUpsertValues {
                            entry_id,
                            entry: input,
                            normalized_name,
                            normalized_path: &normalized_path,
                            scope_decision,
                            canonical_writer,
                        },
                    )?;
                    timing.entry_upsert += upsert_started.elapsed();
                    if visible && (!scope_policies.is_empty() || canonical_writer) {
                        let qualification_started = Instant::now();
                        has_eligible_pending_work |= enqueue_ai_jobs_for_entry_with_scopes(
                            &transaction,
                            entry_id,
                            input,
                            &scope_policies,
                        )?;
                        timing.ai_task_qualification += qualification_started.elapsed();
                    }
                }
                drop(statement);
                let decisions_started = Instant::now();
                super::coverage::record_decisions_with_cached_ids(
                    &transaction,
                    entries
                        .iter()
                        .zip(ids)
                        .zip(decisions)
                        .map(|((entry, id), decision)| (entry, id.as_str(), *decision)),
                    canonical_writer,
                )?;
                timing.record_decisions += decisions_started.elapsed();
                check_cancelled()?;
                if fts_bulk_build_active {
                    // Write FTS postings with the same bounded row batch. This
                    // keeps the rowid cursor crash-safe and leaves no phase in
                    // which durable rows can be mistaken for searchable rows.
                    let fts_started = Instant::now();
                    let fts_batch_size =
                        batch_size.min(INITIAL_MFT_FTS_BUILD_BATCH_SIZE as usize) as i64;
                    persist_initial_fts_batch_tx(&transaction, volume_id, fts_batch_size)?;
                    timing.fts_bulk_build += fts_started.elapsed();
                }
                let wal_bytes_before_commit = if qa_trace_active {
                    sqlite_wal_file_bytes(self.path())
                } else {
                    0
                };
                let transaction_execution = writer_lock_started.elapsed();
                let commit_started = Instant::now();
                check_cancelled()?;
                transaction.commit()?;
                let commit_elapsed = commit_started.elapsed();
                let transaction_lock_hold = writer_lock_started.elapsed();
                timing.commit += commit_elapsed;
                timing.writer_lock_max = timing.writer_lock_max.max(transaction_lock_hold);
                timing.sqlite_transactions = timing.sqlite_transactions.saturating_add(1);
                drop(_transaction_trace);
                batches_committed = batches_committed.saturating_add(1);
                let committed_entries = processed_entries.saturating_add(entries.len());
                self.filename_search
                    .mark_transient_persisted(volume_id, operation_id, entries.len())
                    .map_err(|error| DbError::Validation(error.into()))?;
                after_batch_commit(batches_committed, committed_entries)?;

                if qa_trace_active {
                    let cache_counters_after =
                        crate::global_index::qa_trace::take_page_cache_counters(&conn);
                    let wal_state_result =
                        conn.query_row("PRAGMA wal_checkpoint(NOOP)", [], |row| {
                            Ok((
                                row.get::<_, i64>(0)?,
                                row.get::<_, i64>(1)?,
                                row.get::<_, i64>(2)?,
                            ))
                        });
                    if let Err(error) = &wal_state_result {
                        crate::global_index::qa_trace::record_sqlite_error(
                            "global_index.initial_mft_batch.wal_noop_probe",
                            error,
                        );
                    }
                    let wal_state = wal_state_result.ok();
                    let (spill_pages, cache_write_pages) = cache_counters_after.unwrap_or((-1, -1));
                    let (checkpoint_busy, wal_frames, checkpointed_frames) =
                        wal_state.unwrap_or((-1, -1, -1));
                    crate::global_index::qa_trace::record(&format!(
                        "global_index_initial_writer_batch batch={} rows={} connection_source=repository source=global_index.initial_mft_batch lock_wait_us={} execution_us={} commit_us={} upsert_us={} record_decisions_us={} fts_us={} wal_before_commit_bytes={} writer_lock_us={} cache_spill_count={} cache_write_pages={} wal_busy={} wal_frames={} checkpointed_frames={} wal_bytes={}",
                        batches_committed,
                        entries.len(),
                        transaction_lock_wait.as_micros(),
                        transaction_execution.as_micros(),
                        commit_elapsed.as_micros(),
                        timing.entry_upsert.saturating_sub(entry_upsert_before).as_micros(),
                        timing
                            .record_decisions
                            .saturating_sub(record_decisions_before)
                            .as_micros(),
                        timing
                            .fts_bulk_build
                            .saturating_sub(fts_bulk_build_before)
                            .as_micros(),
                        wal_bytes_before_commit,
                        transaction_lock_hold.as_micros(),
                        spill_pages,
                        cache_write_pages,
                        checkpoint_busy,
                        wal_frames,
                        checkpointed_frames,
                        sqlite_wal_file_bytes(self.path())
                    ));
                }
                // `yield_now` can immediately reschedule this indexing thread
                // on Windows. Leave a scheduling window long enough for a
                // normal writer's bounded BEGIN wait to expire and retry into
                // the gap before the next indexing batch. This longer delay is
                // confined to the initial Windows MFT writer; generic FTS
                // batches use the shorter handoff below.
                cancellation.wait_for_handoff(INITIAL_MFT_WRITER_HANDOFF);
                check_cancelled()?;

                if enlarged_writer_cache
                    && batches_committed.is_multiple_of(INITIAL_MFT_WAL_RESTART_BATCH_INTERVAL)
                {
                    let wal_bytes_before_restart = if qa_trace_active {
                        sqlite_wal_file_bytes(self.path())
                    } else {
                        0
                    };
                    let checkpoint_started = Instant::now();
                    let checkpoint = restart_wal_checkpoint_without_waiting_for_readers(&conn);
                    let checkpoint_elapsed = checkpoint_started.elapsed();
                    timing.wal_checkpoint += checkpoint_elapsed;
                    let wal_bytes_after_restart = if qa_trace_active {
                        sqlite_wal_file_bytes(self.path())
                    } else {
                        0
                    };
                    let passive_checkpoint_needed = match &checkpoint {
                        Ok((busy, log_frames, checkpointed_frames)) => {
                            *busy != 0 || *log_frames != *checkpointed_frames
                        }
                        Err(_) => true,
                    };
                    match checkpoint {
                        Ok((busy, log_frames, checkpointed_frames)) => {
                            if qa_trace_active {
                                crate::global_index::qa_trace::record(&format!(
                                    "global_index_wal_checkpoint mode=restart batch={} busy={busy} log_frames={log_frames} checkpointed_frames={checkpointed_frames} elapsed_us={} wal_before_bytes={} wal_after_bytes={} active_transactions_local={}",
                                    batches_committed,
                                    checkpoint_elapsed.as_micros(),
                                    wal_bytes_before_restart,
                                    wal_bytes_after_restart,
                                    crate::global_index::qa_trace::active_transaction_count(),
                                ));
                            }
                            if busy != 0 || log_frames != checkpointed_frames {
                                log::debug!(
                                    target: "global_index::repository",
                                    "deferred initial-index WAL restart because a reader or writer is active: busy={busy} log_frames={log_frames} checkpointed_frames={checkpointed_frames}"
                                );
                            }
                        }
                        Err(error) => {
                            crate::global_index::qa_trace::record_sqlite_error(
                                "global_index.initial_mft_batch.wal_restart_checkpoint",
                                &error,
                            );
                            log::warn!(
                                target: "global_index::repository",
                                "initial-index WAL restart checkpoint failed: {error}"
                            );
                        }
                    }
                    if passive_checkpoint_needed {
                        // RESTART cannot recycle the WAL while even a short
                        // ordinary transaction or reader is active. PASSIVE
                        // does not wait for either; it checkpoints every
                        // frame that is currently safe, then the next bounded
                        // batch retries the WAL reset.
                        let passive_wal_bytes_before = if qa_trace_active {
                            sqlite_wal_file_bytes(self.path())
                        } else {
                            0
                        };
                        let passive_started = Instant::now();
                        let passive = passive_wal_checkpoint(&conn);
                        let passive_elapsed = passive_started.elapsed();
                        timing.wal_checkpoint += passive_elapsed;
                        let passive_wal_bytes_after = if qa_trace_active {
                            sqlite_wal_file_bytes(self.path())
                        } else {
                            0
                        };
                        match passive {
                            Ok((busy, log_frames, checkpointed_frames)) => {
                                if qa_trace_active {
                                    crate::global_index::qa_trace::record(&format!(
                                        "global_index_wal_checkpoint mode=passive_after_restart busy={busy} log_frames={log_frames} checkpointed_frames={checkpointed_frames} elapsed_us={} wal_before_bytes={} wal_after_bytes={} active_transactions_local={}",
                                        passive_elapsed.as_micros(),
                                        passive_wal_bytes_before,
                                        passive_wal_bytes_after,
                                        crate::global_index::qa_trace::active_transaction_count(),
                                    ));
                                }
                            }
                            Err(error) => {
                                crate::global_index::qa_trace::record_sqlite_error(
                                    "global_index.initial_mft_batch.wal_passive_checkpoint",
                                    &error,
                                );
                                log::warn!(
                                    target: "global_index::repository",
                                    "initial-index passive WAL checkpoint failed: {error}"
                                );
                            }
                        }
                    }
                }

                offset += entries.len();
                processed_entries += entries.len();
            }
            if processed_entries != entry_count {
                return Err(DbError::Validation(
                    "transient_initial_catalog_persist_count_mismatch".into(),
                ));
            }
            if fts_bulk_build_active {
                let fts_started = Instant::now();
                continue_fts_bulk_build_with_cancellation(
                    &mut conn,
                    volume_id,
                    Some(owner),
                    &mut timing,
                    &|| cancellation.is_cancelled(),
                )?;
                check_cancelled()?;
                timing.fts_bulk_build += fts_started.elapsed();
            }
            Ok((processed_entries, has_eligible_pending_work))
        })();
        let wal_bytes_before_checkpoint = if qa_trace_active {
            sqlite_wal_file_bytes(self.path())
        } else {
            0
        };
        let mut checkpoint_mode = "passive";
        let checkpoint_started = Instant::now();
        let checkpoint_result = if cancellation.is_cancelled() {
            // Already committed WAL frames remain durable. Do not start more
            // maintenance during shutdown. Restore the lease settings below.
            None
        } else if enlarged_writer_cache {
            Some(
                match restart_wal_checkpoint_without_waiting_for_readers(&conn) {
                    Ok((busy, log_frames, checkpointed_frames))
                        if busy == 0 && log_frames == checkpointed_frames =>
                    {
                        checkpoint_mode = "restart";
                        Ok((busy, log_frames, checkpointed_frames))
                    }
                    Ok(_) => {
                        checkpoint_mode = "passive_after_restart_busy";
                        passive_wal_checkpoint(&conn)
                    }
                    Err(error) => {
                        crate::global_index::qa_trace::record_sqlite_error(
                            "global_index.initial_mft.final_wal_restart_checkpoint",
                            &error,
                        );
                        log::warn!(
                            target: "global_index::repository",
                            "final initial-index WAL restart checkpoint failed; trying a passive checkpoint: {error}"
                        );
                        checkpoint_mode = "passive_after_restart_error";
                        passive_wal_checkpoint(&conn)
                    }
                },
            )
        } else {
            Some(passive_wal_checkpoint(&conn))
        };
        let final_checkpoint_elapsed = checkpoint_started.elapsed();
        timing.wal_checkpoint += final_checkpoint_elapsed;
        let wal_bytes_after_checkpoint = if qa_trace_active {
            sqlite_wal_file_bytes(self.path())
        } else {
            0
        };
        let restore_journal_size_limit =
            conn.pragma_update(None, "journal_size_limit", previous_journal_size_limit);
        let restore_cache_size = conn.pragma_update(None, "cache_size", previous_cache_size);
        let restore_cache_spill = conn.pragma_update(None, "cache_spill", previous_cache_spill);
        let restore_wal_autocheckpoint =
            conn.pragma_update(None, "wal_autocheckpoint", previous_wal_autocheckpoint);
        match checkpoint_result {
            None => {}
            Some(Ok((busy, log_frames, checkpointed_frames))) => {
                if qa_trace_active {
                    crate::global_index::qa_trace::record(&format!(
                        "global_index_wal_checkpoint mode={checkpoint_mode} busy={busy} log_frames={log_frames} checkpointed_frames={checkpointed_frames} elapsed_us={} wal_before_bytes={} wal_after_bytes={} active_transactions_local={}",
                        final_checkpoint_elapsed.as_micros(),
                        wal_bytes_before_checkpoint,
                        wal_bytes_after_checkpoint,
                        crate::global_index::qa_trace::active_transaction_count(),
                    ));
                }
            }
            Some(Err(error)) => {
                crate::global_index::qa_trace::record_sqlite_error(
                    "global_index.initial_mft.final_wal_checkpoint",
                    &error,
                );
                log::warn!(
                    target: "global_index::repository",
                    "passive WAL checkpoint after filename indexing failed: {error}"
                );
            }
        }
        let (processed_entries, has_eligible_pending_work) = match write_result {
            Ok(result) => result,
            Err(error) => {
                crate::global_index::qa_trace::record_db_error(
                    "global_index.initial_mft_bulk",
                    &error,
                );
                if let Err(restore_error) = restore_cache_size {
                    log::warn!(
                        target: "global_index::repository",
                        "failed to restore SQLite writer cache after initial index error: {restore_error}"
                    );
                }
                if let Err(restore_error) = restore_journal_size_limit {
                    log::warn!(
                        target: "global_index::repository",
                        "failed to restore SQLite journal size limit after initial index error: {restore_error}"
                    );
                }
                if let Err(restore_error) = restore_cache_spill {
                    log::warn!(
                        target: "global_index::repository",
                        "failed to restore SQLite cache spill policy after initial index error: {restore_error}"
                    );
                }
                if let Err(restore_error) = restore_wal_autocheckpoint {
                    log::warn!(
                        target: "global_index::repository",
                        "failed to restore SQLite automatic WAL checkpoint policy after initial index error: {restore_error}"
                    );
                }
                return Err(error);
            }
        };
        restore_cache_size?;
        restore_journal_size_limit?;
        restore_cache_spill?;
        restore_wal_autocheckpoint?;
        debug_assert_eq!(processed_entries, entry_count);
        if has_eligible_pending_work {
            self.notify_managed_ai_work();
        }
        timing.sqlite_transaction = sqlite_started.elapsed();
        Ok((entry_count, timing))
    }

    /// Finish interrupted per-source FTS work in bounded transactions. Search
    /// excludes sources while `fts_bulk_build` is set, and the durable rowid
    /// cursor makes each batch restartable without rebuilding other sources.
    pub(crate) fn recover_pending_global_fts_bulk_builds_with_cancellation(
        &self,
        is_cancelled: impl Fn() -> bool,
    ) -> Result<(), DbError> {
        let pending_sources = {
            let conn = self.conn()?;
            let mut statement = conn.prepare(
                "SELECT id FROM global_volumes
                 WHERE fts_bulk_build=1 AND enabled=1
                   AND (platform!='windows' OR scope_authorization_state='authorized')
                 ORDER BY id",
            )?;
            let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        let mut first_error = None;
        for volume_id in pending_sources {
            if is_cancelled() {
                return Ok(());
            }
            let mut conn = self.conn()?;
            let mut timing = GlobalIndexBatchTiming::default();
            let started = Instant::now();
            match continue_fts_bulk_build_with_cancellation(
                &mut conn,
                &volume_id,
                None,
                &mut timing,
                &is_cancelled,
            ) {
                Ok(()) if is_cancelled() => return Ok(()),
                Ok(()) => {
                    timing.fts_bulk_build = started.elapsed();
                    crate::global_index::qa_trace::record(&format!(
                        "global_index_fts_bulk_recovery status=complete source={} transactions={} fts_bulk_build_us={} max_writer_lock_us={} commit_us={}",
                        volume_id,
                        timing.sqlite_transactions,
                        timing.fts_bulk_build.as_micros(),
                        timing.writer_lock_max.as_micros(),
                        timing.commit.as_micros(),
                    ));
                }
                Err(error) => {
                    timing.fts_bulk_build = started.elapsed();
                    log::warn!(
                        target: "global_index::repository",
                        "pending per-source FTS recovery remains incomplete for {volume_id}: {error}"
                    );
                    crate::global_index::qa_trace::record(&format!(
                        "global_index_fts_bulk_recovery status=incomplete source={} transactions={} fts_bulk_build_us={} max_writer_lock_us={} commit_us={} error={}",
                        volume_id,
                        timing.sqlite_transactions,
                        timing.fts_bulk_build.as_micros(),
                        timing.writer_lock_max.as_micros(),
                        timing.commit.as_micros(),
                        error,
                    ));
                    if first_error.is_none() {
                        first_error = Some(error);
                    }
                }
            }
        }
        first_error.map_or(Ok(()), Err)
    }

    /// Performs the authorization and Scope evaluation needed before an MFT
    /// batch may enter the disposable in-memory filename catalogue. The same
    /// checks run again when the staged entries are persisted to SQLite.
    pub(crate) fn preflight_global_entries_batch_owned(
        &self,
        entries: &[GlobalEntryInput],
        owner: &SourceOperationOwner,
        observation_cache: &mut super::coverage::ObservationCache,
    ) -> Result<(Vec<super::coverage::Decision>, u64, GlobalIndexBatchTiming), DbError> {
        let mut timing = GlobalIndexBatchTiming::default();
        if entries.is_empty() {
            return Ok((Vec::new(), 0, timing));
        }
        if entries
            .iter()
            .any(|entry| entry.volume_id != owner.volume_id)
        {
            return Err(DbError::Validation(
                "global_index_operation_foreign_volume_write".into(),
            ));
        }
        let source = self
            .get_global_volume(&owner.volume_id)?
            .ok_or_else(|| DbError::Validation("global_index_operation_owner_lost".into()))?;
        let state = self
            .global_index_operation_state(&owner.volume_id)?
            .ok_or_else(|| DbError::Validation("global_index_operation_owner_lost".into()))?;
        if !source.enabled
            || (source.platform == "windows"
                && source.scope_authorization_state != SCOPE_AUTHORIZATION_AUTHORIZED)
            || state.revision != owner.revision
            || state.owner_id.as_deref() != Some(&owner.operation_id)
        {
            return Err(DbError::Validation(
                "global_index_operation_owner_lost".into(),
            ));
        }
        if !super::coverage::source_identity_current(&source) {
            return Err(DbError::Validation(
                "global_index_source_identity_changed".into(),
            ));
        }
        let connection_started = Instant::now();
        let policy_conn = self.conn()?;
        timing.connection_acquisition = connection_started.elapsed();
        let policy_load_started = Instant::now();
        let policy = super::coverage::load_policy(&policy_conn)?;
        timing.coverage_policy_load = policy_load_started.elapsed();
        let coverage_started = Instant::now();
        let decisions =
            super::coverage::observe_batch_cached(&policy, &source, entries, observation_cache);
        timing.coverage_evaluation = coverage_started.elapsed();
        if decisions
            .iter()
            .any(|decision| decision.reason() == "outside_authorized_source")
        {
            return Err(DbError::Validation(
                "global_index_entry_outside_authorized_source".into(),
            ));
        }
        Ok((decisions, policy.revision, timing))
    }

    #[cfg(test)]
    pub(crate) fn upsert_global_entries_batch_timed(
        &self,
        entries: &[GlobalEntryInput],
    ) -> Result<(usize, GlobalIndexBatchTiming), DbError> {
        self.upsert_global_entries_batch_inner(entries, None, false)
    }

    fn upsert_global_entries_batch_inner(
        &self,
        entries: &[GlobalEntryInput],
        owner: Option<&SourceOperationOwner>,
        mft_fallback: bool,
    ) -> Result<(usize, GlobalIndexBatchTiming), DbError> {
        let mut timing = GlobalIndexBatchTiming::default();
        if entries.is_empty() {
            return Ok((0, timing));
        }
        // Native context acquisition must precede the writer lock and follow
        // source authorization. Unowned access is reserved for repository fixtures.
        let coverage = if let Some(owner) = owner {
            let source = self
                .get_global_volume(&owner.volume_id)?
                .ok_or_else(|| DbError::Validation("global_index_operation_owner_lost".into()))?;
            let state = self
                .global_index_operation_state(&owner.volume_id)?
                .ok_or_else(|| DbError::Validation("global_index_operation_owner_lost".into()))?;
            if !source.enabled
                || (source.platform == "windows"
                    && source.scope_authorization_state != SCOPE_AUTHORIZATION_AUTHORIZED)
                || state.revision != owner.revision
                || state.owner_id.as_deref() != Some(&owner.operation_id)
            {
                return Err(DbError::Validation(
                    "global_index_operation_owner_lost".into(),
                ));
            }
            if !super::coverage::source_identity_current(&source) {
                return Err(DbError::Validation(
                    "global_index_source_identity_changed".into(),
                ));
            }
            let connection_started = Instant::now();
            let policy_conn = self.conn()?;
            timing.connection_acquisition += connection_started.elapsed();
            let policy_load_started = Instant::now();
            let policy = super::coverage::load_policy(&policy_conn)?;
            timing.coverage_policy_load = policy_load_started.elapsed();
            let coverage_started = Instant::now();
            let decisions = super::coverage::observe_batch(&policy, &source, entries);
            timing.coverage_evaluation = coverage_started.elapsed();
            if decisions
                .iter()
                .any(|d| d.reason() == "outside_authorized_source")
            {
                return Err(DbError::Validation(
                    "global_index_entry_outside_authorized_source".into(),
                ));
            }
            Some((policy, decisions))
        } else {
            None
        };
        let sqlite_started = Instant::now();
        let connection_started = Instant::now();
        let mut conn = self.conn()?;
        if mft_fallback {
            conn.use_index_batch_cache(INITIAL_MFT_WRITER_CACHE_KIB)?;
        }
        timing.connection_acquisition += connection_started.elapsed();
        // Reserve the WAL writer before reading owner/scope policy state. A
        // DEFERRED read transaction can hold an obsolete snapshot and fail
        // with SQLITE_BUSY_SNAPSHOT when this batch later upgrades to write.
        // This is scoped to the batch's existing atomic unit, with no
        // filesystem/process/network work under the writer reservation.
        let transaction_started = Instant::now();
        let transaction = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        timing.transaction_acquisition = transaction_started.elapsed();
        let writer_lock_started = Instant::now();
        let setup_started = Instant::now();
        if let Some(owner) = owner {
            if entries
                .iter()
                .any(|entry| entry.volume_id != owner.volume_id)
            {
                return Err(DbError::Validation(
                    "global_index_operation_foreign_volume_write".into(),
                ));
            }
            ensure_source_operation_owner_tx(&transaction, owner)?;
        }
        if let Some((policy, _)) = &coverage {
            if super::coverage::load_policy(&transaction)?.revision != policy.revision {
                return Err(DbError::Validation(
                    "global_index_operation_owner_lost".into(),
                ));
            }
        }
        let scope_policies = load_enabled_scope_policies(&transaction)?;
        let mut count = 0;
        let mut has_eligible_pending_work = false;
        let canonical_writer = canonical_scope_decision_writes();
        #[cfg(test)]
        let upsert_sql = if canonical_writer {
            UPSERT_GLOBAL_ENTRY_SQL_CANONICAL
        } else {
            UPSERT_GLOBAL_ENTRY_SQL
        };
        #[cfg(not(test))]
        let upsert_sql = UPSERT_GLOBAL_ENTRY_SQL;
        let mut statement = transaction.prepare(upsert_sql)?;
        timing.transaction_setup = setup_started.elapsed();
        for (index, entry) in entries.iter().enumerate() {
            let visible = coverage
                .as_ref()
                .is_none_or(|(_, decisions)| decisions[index].visible());
            if !visible && !entry.is_directory {
                continue;
            }
            let scope_decision = coverage.as_ref().map(|(_, decisions)| {
                let decision = &decisions[index];
                if entry.is_directory && !decision.visible() {
                    "minimal_ancestor"
                } else if matches!(decision, super::coverage::Decision::Undetermined(_)) {
                    "undetermined"
                } else if decision.visible() {
                    "include"
                } else {
                    decision.reason()
                }
            });
            let scope_decision = if canonical_writer {
                None
            } else {
                scope_decision
            };
            let upsert_started = Instant::now();
            let entry_id = entry.entry_id();
            let normalized_name = entry.name.to_lowercase();
            let normalized_path = normalize_path(&entry.path);
            execute_entry_upsert(
                &transaction,
                &mut statement,
                upsert_sql,
                EntryUpsertValues {
                    entry_id: &entry_id,
                    entry,
                    normalized_name: &normalized_name,
                    normalized_path: &normalized_path,
                    scope_decision,
                    canonical_writer,
                },
            )?;
            timing.entry_upsert += upsert_started.elapsed();
            if visible {
                let qualification_started = Instant::now();
                has_eligible_pending_work |= enqueue_ai_jobs_for_entry_with_scopes(
                    &transaction,
                    &entry_id,
                    entry,
                    &scope_policies,
                )?;
                timing.ai_task_qualification += qualification_started.elapsed();
            }
            count += 1;
        }
        drop(statement);
        if let Some((_, decisions)) = &coverage {
            let decisions_started = Instant::now();
            super::coverage::record_decisions(&transaction, entries, decisions, canonical_writer)?;
            timing.record_decisions = decisions_started.elapsed();
        }
        let commit_started = Instant::now();
        transaction.commit()?;
        timing.commit = commit_started.elapsed();
        timing.writer_lock_max = writer_lock_started.elapsed();
        timing.sqlite_transactions = 1;
        timing.sqlite_transaction = sqlite_started.elapsed();
        if has_eligible_pending_work {
            self.notify_managed_ai_work();
        }
        // Provider emission counts consumed observations, including lawful zero
        // search-visible rows. Native-seen=0 remains an independent provider error.
        Ok((
            if owner.is_some() {
                entries.len()
            } else {
                count
            },
            timing,
        ))
    }

    pub fn mark_global_entries_stale_for_volume(&self, volume_id: &str) -> Result<usize, DbError> {
        self.mark_global_entries_stale_for_volume_inner(volume_id, None)
    }

    #[cfg(test)]
    pub(crate) fn mark_global_entries_stale_for_volume_owned(
        &self,
        owner: &SourceOperationOwner,
    ) -> Result<usize, DbError> {
        self.mark_global_entries_stale_for_volume_cancellable(owner, &Default::default())
    }

    pub(crate) fn mark_global_entries_stale_for_volume_cancellable(
        &self,
        owner: &SourceOperationOwner,
        token: &super::coordinator::SourceCancellation,
    ) -> Result<usize, DbError> {
        if let Some(count) = self.retire_coverage_for_rebuild(
            owner,
            || token.is_cancelled(),
            || token.wait_for_handoff(Duration::from_millis(1)),
        )? {
            return Ok(count);
        }
        ensure_index_persistence_active(token.is_cancelled())?;
        self.mark_global_entries_stale_for_volume_inner(&owner.volume_id, Some(owner))
    }

    fn mark_global_entries_stale_for_volume_inner(
        &self,
        volume_id: &str,
        owner: Option<&SourceOperationOwner>,
    ) -> Result<usize, DbError> {
        let mut conn = self.conn()?;
        let transaction = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(owner) = owner {
            ensure_source_operation_owner_tx(&transaction, owner)?;
        }
        let changed = Self::retire_volume_entries_tx(&transaction, volume_id, owner.is_some())?;
        transaction.commit()?;
        Ok(changed)
    }

    fn retire_volume_entries_tx(
        transaction: &Transaction<'_>,
        volume_id: &str,
        owned: bool,
    ) -> Result<usize, DbError> {
        let now = unix_now();
        let changed = transaction.execute(
            "UPDATE global_entries SET is_stale = 1, scope_decision = 'unseen' WHERE volume_id = ?1 AND (is_stale = 0 OR scope_decision = 'minimal_ancestor')",
            params![volume_id],
        )?;
        transaction.execute(
            "UPDATE managed_entries SET enabled = 0, updated_at = ?2 WHERE global_entry_id IN (SELECT id FROM global_entries WHERE volume_id = ?1)",
            params![volume_id, now],
        )?;
        transaction.execute(
            "UPDATE ai_jobs SET status = 'stale', completed_at = ?2, last_error = 'global_entry_stale' WHERE global_entry_id IN (SELECT id FROM global_entries WHERE volume_id = ?1) AND status IN ('pending', 'running')",
            params![volume_id, now],
        )?;
        transaction.execute(
            "UPDATE ai_job_items SET status = 'stale', updated_at = ?2, last_error = 'global_entry_stale' WHERE global_entry_id IN (SELECT id FROM global_entries WHERE volume_id = ?1) AND status IN ('pending', 'running')",
            params![volume_id, now],
        )?;
        transaction.execute(
            "UPDATE ai_analysis_state SET status = 'stale', last_error = 'global_entry_stale', updated_at = ?2 WHERE user_corrected=0 AND global_entry_id IN (SELECT id FROM global_entries WHERE volume_id = ?1)",
            params![volume_id, now],
        )?;
        // USN may invalidate the whole volume before the service can report
        // RebuildRequired. An interrupted stream must not leave the old cursor
        // usable. Initial scans and unowned retirements aren't rebuild requests.
        transaction.execute(
            "UPDATE global_volumes SET entry_count = 0, updated_at = ?2,
                rebuild_intent_revision = CASE
                    WHEN ?3 AND operation_kind = 'incremental'
                     AND platform = 'windows' AND provider = 'windows_mft_usn'
                     AND rebuild_intent_revision = rebuild_completed_revision
                    THEN rebuild_intent_revision + 1 ELSE rebuild_intent_revision END
             WHERE id = ?1",
            params![volume_id, now, owned],
        )?;
        Ok(changed)
    }

    pub fn mark_global_entry_stale(&self, entry_id: &str) -> Result<bool, DbError> {
        self.mark_global_entry_stale_inner(entry_id, None)
    }

    pub(crate) fn mark_global_entry_stale_owned(
        &self,
        entry_id: &str,
        owner: &SourceOperationOwner,
    ) -> Result<bool, DbError> {
        self.mark_global_entry_stale_inner(entry_id, Some(owner))
    }

    fn mark_global_entry_stale_inner(
        &self,
        entry_id: &str,
        owner: Option<&SourceOperationOwner>,
    ) -> Result<bool, DbError> {
        let mut conn = self.conn()?;
        let transaction = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = Self::mark_global_entry_stale_tx(&transaction, entry_id, owner)?;
        transaction.commit()?;
        Ok(changed)
    }

    pub(super) fn mark_global_entry_stale_tx(
        transaction: &Transaction<'_>,
        entry_id: &str,
        owner: Option<&SourceOperationOwner>,
    ) -> Result<bool, DbError> {
        if let Some(owner) = owner {
            ensure_source_operation_owner_tx(transaction, owner)?;
            // This write transaction pins both the operation and entry. Check
            // membership by primary key once, even for an already stale row
            // whose dependent work might still need retiring.
            let belongs = transaction.query_row(
                "SELECT EXISTS(SELECT 1 FROM global_entries WHERE id = ?1 AND volume_id = ?2)",
                params![entry_id, owner.volume_id],
                |row| row.get::<_, bool>(0),
            )?;
            if !belongs {
                return Ok(false);
            }
        }
        let now = unix_now();
        let changed = transaction.execute(
            "UPDATE global_entries SET is_stale = 1, scope_decision = 'deleted'
             WHERE id = ?1 AND (is_stale = 0 OR scope_decision = 'minimal_ancestor')",
            params![entry_id],
        )?;
        transaction.execute(
            "UPDATE managed_entries SET enabled = 0, updated_at = ?2 WHERE global_entry_id = ?1",
            params![entry_id, now],
        )?;
        retire_entry_ai_work(transaction, entry_id, now, EntryRetirement::Stale)?;
        Ok(changed > 0)
    }

    pub fn get_global_entry(&self, entry_id: &str) -> Result<Option<GlobalEntry>, DbError> {
        let conn = self.conn()?;
        Self::get_global_entry_on(&conn, entry_id)
    }

    pub(super) fn get_global_entry_on(
        conn: &Connection,
        entry_id: &str,
    ) -> Result<Option<GlobalEntry>, DbError> {
        conn.query_row(
            r#"
            SELECT id, volume_id, platform_file_id, parent_platform_file_id,
                   name, name_normalized, path, path_normalized, extension,
                   is_directory, size, created_at_fs, modified_at_fs,
                   file_attributes, is_hidden, is_system, is_stale,
                   source_provider, last_seen_at
            FROM global_entries WHERE id = ?1
            "#,
            params![entry_id],
            map_global_entry,
        )
        .optional()
        .map_err(DbError::from)
    }

    #[cfg(test)]
    pub(crate) fn get_global_entry_or_transient(
        &self,
        entry_id: &str,
    ) -> Result<Option<GlobalEntry>, DbError> {
        let conn = self.conn()?;
        self.get_global_entry_or_transient_on(&conn, entry_id)
    }

    pub(super) fn get_global_entry_or_transient_on(
        &self,
        conn: &Connection,
        entry_id: &str,
    ) -> Result<Option<GlobalEntry>, DbError> {
        if let Some(entry) = Self::get_global_entry_on(conn, entry_id)? {
            if !entry.is_stale {
                return Ok(Some(entry));
            }
        }
        if !self.filename_search.has_transient_catalog() {
            return Ok(None);
        }
        let policy_revision = super::coverage::load_policy(conn)?.revision;
        self.filename_search
            .transient_global_entry(conn, policy_revision, entry_id)
            .map_err(DbError::from)
    }

    pub(crate) fn global_entry_is_transient(&self, entry_id: &str) -> bool {
        self.filename_search.contains_transient_entry(entry_id)
    }

    pub(crate) fn global_index_has_transient_catalog(&self) -> bool {
        self.filename_search.has_transient_catalog()
    }

    pub fn global_index_status(&self) -> Result<GlobalIndexStatus, DbError> {
        let conn = self.conn()?;
        with_transient_catalog_progress(
            global_index_status_from_connection(&conn)?,
            &conn,
            &self.filename_search,
        )
    }

    /// True while an enabled source cannot observe changes.
    ///
    /// The coordinator uses this to keep a bounded poll fallback alive: a
    /// source whose change watcher never started is degraded, not ready, and
    /// must still be reconciled on the low-frequency audit tick until the
    /// watcher recovers.
    pub fn has_watcher_unavailable_sources(&self) -> Result<bool, DbError> {
        let conn = self.conn()?;
        let count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM global_volumes WHERE enabled = 1 AND index_status = ?1",
            [super::models::INDEX_STATUS_WATCHER_UNAVAILABLE],
            |row| row.get(0),
        )?;
        Ok(count > 0)
    }

    pub fn search_global_entries(
        &self,
        query: &str,
        limit: u32,
        offset: u32,
    ) -> Result<Vec<GlobalSearchResult>, DbError> {
        super::search::search_global_entries(self, query, limit, offset)
    }

    pub(crate) fn search_global_entries_snapshot(
        &self,
        query: &str,
        limit: u32,
        offset: u32,
    ) -> Result<GlobalSearchSnapshot, DbError> {
        if self.filename_search.has_transient_catalog() {
            let transaction_trace = crate::global_index::qa_trace::TransactionTrace::start(
                "read",
                "global_index.search_snapshot",
            );
            let mut conn = self.conn()?;
            let transaction = conn.transaction()?;
            let prepared = super::search::prepare_transient_catalog_search_on_connection(
                &transaction,
                &self.filename_search,
                query,
                limit,
                offset,
            )?;
            if let Some(prepared) = prepared {
                let (source_health, source_revision, enabled_rows) =
                    load_snapshot_source_health(&transaction)?;
                let cursor_scope = super::pages::cursor_scope(&transaction, None)?;
                let index_status = with_transient_catalog_progress(
                    global_index_status_with_total(&transaction, enabled_rows)?,
                    &transaction,
                    &self.filename_search,
                )?;
                transaction.commit()?;
                drop(conn);
                drop(transaction_trace);
                let results = super::search::complete_transient_catalog_search(
                    self,
                    &self.filename_search,
                    prepared,
                )?;
                return Ok(GlobalSearchSnapshot {
                    filename_first: false,
                    cursor_scope,
                    results,
                    source_health,
                    source_revision,
                    index_status,
                });
            }
            transaction.commit()?;
            drop(transaction_trace);
        }
        if self.filename_search.is_enabled()
            && super::search::filename_relevance_query_supported(query.trim())
        {
            if let Ok(Some(snapshot)) =
                self.filename_search
                    .try_with_snapshot(|transaction, index, changes| {
                        let Some(results) =
                            super::search::search_global_entries_with_filename_index_on_connection(
                                transaction,
                                query,
                                limit,
                                offset,
                                index,
                                changes,
                            )?
                        else {
                            return Ok(None);
                        };
                        #[cfg(test)]
                        let source_health_started = std::time::Instant::now();
                        let (source_health, source_revision, enabled_rows) =
                            load_snapshot_source_health(transaction)?;
                        #[cfg(test)]
                        super::filename_search::record_candidate_search_stage(
                            "snapshot_source_health",
                            source_health_started,
                        );
                        #[cfg(test)]
                        let index_status_started = std::time::Instant::now();
                        let index_status = with_transient_catalog_progress(
                            global_index_status_with_total(transaction, enabled_rows)?,
                            transaction,
                            &self.filename_search,
                        )?;
                        #[cfg(test)]
                        super::filename_search::record_candidate_search_stage(
                            "snapshot_index_status",
                            index_status_started,
                        );
                        Ok(Some(GlobalSearchSnapshot {
                            filename_first: true,
                            cursor_scope: super::pages::cursor_scope(transaction, None)?,
                            results,
                            source_health,
                            source_revision,
                            index_status,
                        }))
                    })
            {
                return Ok(snapshot);
            }
        }
        let _transaction_trace = crate::global_index::qa_trace::TransactionTrace::start(
            "read",
            "global_index.search_snapshot",
        );
        let mut conn = self.conn()?;
        let transaction = conn.transaction()?;
        let results =
            super::search::search_global_entries_on_connection(&transaction, query, limit, offset)?;
        let (source_health, source_revision, enabled_rows) =
            load_snapshot_source_health(&transaction)?;
        let cursor_scope = super::pages::cursor_scope(&transaction, None)?;
        let index_status = with_transient_catalog_progress(
            global_index_status_with_total(&transaction, enabled_rows)?,
            &transaction,
            &self.filename_search,
        )?;
        transaction.commit()?;
        Ok(GlobalSearchSnapshot {
            filename_first: false,
            cursor_scope,
            results,
            source_health,
            source_revision,
            index_status,
        })
    }

    #[cfg(test)]
    pub(crate) fn search_global_entries_snapshot_with_source_health_candidate(
        &self,
        query: &str,
        limit: u32,
        offset: u32,
        candidate: GlobalSearchSourceHealthQueryCandidate,
    ) -> Result<GlobalSearchSnapshot, DbError> {
        with_source_health_candidate_override(candidate, || {
            self.search_global_entries_snapshot(query, limit, offset)
        })
    }

    pub fn global_entry_for_path(&self, path: &Path) -> Result<Option<GlobalEntry>, DbError> {
        let normalized = normalize_path(&path.to_string_lossy());
        let conn = self.conn()?;
        conn.query_row(
            r#"
            SELECT id, volume_id, platform_file_id, parent_platform_file_id,
                   name, name_normalized, path, path_normalized, extension,
                   is_directory, size, created_at_fs, modified_at_fs,
                   file_attributes, is_hidden, is_system, is_stale,
                   source_provider, last_seen_at
            FROM global_entries
            WHERE path_normalized = ?1 AND is_stale = 0
            LIMIT 1
            "#,
            params![normalized],
            map_global_entry,
        )
        .optional()
        .map_err(DbError::from)
    }

    pub fn global_path_by_platform_identity(
        &self,
        volume_id: &str,
        platform_file_id: &str,
    ) -> Result<Option<String>, DbError> {
        let conn = self.conn()?;
        conn.query_row(
            "SELECT path FROM global_entries WHERE volume_id = ?1 AND platform_file_id = ?2 AND (is_stale = 0 OR scope_decision = 'minimal_ancestor') ORDER BY length(path) LIMIT 1",
            params![volume_id, platform_file_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(DbError::from)
    }

    pub fn global_entry_by_identity(
        &self,
        volume_id: &str,
        platform_file_id: &str,
        parent_platform_file_id: &str,
        name: &str,
    ) -> Result<Option<GlobalEntry>, DbError> {
        let conn = self.conn()?;
        conn.query_row(
            r#"
            SELECT id, volume_id, platform_file_id, parent_platform_file_id,
                   name, name_normalized, path, path_normalized, extension,
                   is_directory, size, created_at_fs, modified_at_fs,
                   file_attributes, is_hidden, is_system, is_stale,
                   source_provider, last_seen_at
            FROM global_entries
            WHERE volume_id = ?1 AND platform_file_id = ?2
              AND parent_platform_file_id = ?3 AND name = ?4
            LIMIT 1
            "#,
            params![volume_id, platform_file_id, parent_platform_file_id, name],
            map_global_entry,
        )
        .optional()
        .map_err(DbError::from)
    }
}

#[cfg(test)]
fn with_source_health_candidate_override<T>(
    candidate: GlobalSearchSourceHealthQueryCandidate,
    operation: impl FnOnce() -> T,
) -> T {
    struct ResetCandidate(Option<GlobalSearchSourceHealthQueryCandidate>);

    impl Drop for ResetCandidate {
        fn drop(&mut self) {
            GLOBAL_SEARCH_SOURCE_HEALTH_CANDIDATE_OVERRIDE
                .with(|override_slot| override_slot.set(self.0));
        }
    }

    GLOBAL_SEARCH_SOURCE_HEALTH_CANDIDATE_OVERRIDE.with(|override_slot| {
        let previous = override_slot.replace(Some(candidate));
        let _reset = ResetCandidate(previous);
        operation()
    })
}

fn global_index_status_from_connection(
    conn: &rusqlite::Connection,
) -> Result<GlobalIndexStatus, DbError> {
    global_index_status_with_total(conn, None)
}

pub(super) fn with_transient_catalog_progress(
    mut status: GlobalIndexStatus,
    conn: &Connection,
    filename_search: &super::filename_search::FilenameSearchManager,
) -> Result<GlobalIndexStatus, DbError> {
    if !filename_search.has_transient_catalog() {
        return Ok(status);
    }
    let policy_revision = super::coverage::load_policy(conn)?.revision;
    let transient_entries = filename_search.transient_visible_count(conn, policy_revision)?;
    status.processed_entries = status.processed_entries.saturating_add(transient_entries);
    status.total_entries = status.total_entries.saturating_add(transient_entries);
    project_partially_searchable(
        &mut status,
        transient_entries > 0 || has_searchable_persisted_entries(conn)?,
    );
    Ok(status)
}

fn project_partially_searchable(status: &mut GlobalIndexStatus, has_searchable_entries: bool) {
    if status.status == INDEX_STATUS_INDEXING && has_searchable_entries {
        status.status = INDEX_STATUS_PARTIALLY_SEARCHABLE.to_string();
    }
}

/// Match the source predicates used by filename search before presenting an
/// indexing source as partially searchable. `processed_entries` is a storage
/// count and can include rows hidden while authorization, coverage, or FTS
/// publication is pending.
fn has_searchable_persisted_entries(conn: &rusqlite::Connection) -> Result<bool, DbError> {
    conn.query_row(
        "SELECT EXISTS(
            SELECT 1
            FROM global_entries ge
            JOIN global_volumes gv ON gv.id=ge.volume_id
            WHERE gv.enabled=1
              AND gv.coverage_pending=0
              AND gv.fts_bulk_build=0
              AND (gv.platform!='windows' OR gv.scope_authorization_state='authorized')
              AND ge.is_stale=0
        )",
        [],
        |row| row.get(0),
    )
    .map_err(DbError::from)
}

pub(super) fn global_index_status_with_total(
    conn: &rusqlite::Connection,
    enabled_rows: Option<i64>,
) -> Result<GlobalIndexStatus, DbError> {
    // Standalone Status remains one atomic SQL statement. Snapshot supplies
    // its exact active_rows sum from the already-read facts in the same TX.
    let exact_count = if use_prepared_source_facts(conn)? {
        "(CASE WHEN EXISTS(SELECT 1 FROM global_volumes v LEFT JOIN global_entry_source_facts f
          ON f.volume_id=v.id WHERE v.enabled=1 AND f.volume_id IS NULL) THEN -1
          ELSE (SELECT COALESCE(SUM(f.active_rows),0) FROM global_entry_source_facts f
          JOIN global_volumes volume ON volume.id=f.volume_id WHERE volume.enabled=1) END)"
    } else {
        "(SELECT COUNT(*) FROM global_entries entry JOIN global_volumes volume ON volume.id=entry.volume_id
          WHERE entry.is_stale=0 AND volume.enabled=1)"
    };
    let GlobalIndexStatusCounts {
        settled_volumes,
        total_entries,
        indexed_volumes,
        ready_volumes,
        pending_volumes,
        authorization_required_volumes,
        spotlight_not_indexed_volumes,
        permission_required_volumes,
        spotlight_unavailable_volumes,
        spotlight_external_not_indexed_volumes,
        fsevents_unavailable_volumes,
        unavailable_volumes,
        error_volumes,
        paused_volumes,
        last_sync_at,
        last_error,
    } = conn.query_row(
        &format!(r#"
        SELECT
            CASE WHEN ?1 >= 0 THEN ?1 ELSE {exact_count} END,
            (SELECT COUNT(*) FROM global_volumes WHERE enabled = 1),
            (SELECT COUNT(*) FROM global_volumes v
              WHERE enabled=1 AND index_status='ready' AND coverage_pending=0 AND fts_bulk_build=0
                AND (platform!='windows' OR scope_authorization_state='authorized')
                AND NOT EXISTS(SELECT 1 FROM global_entries e WHERE e.volume_id=v.id
                               AND e.scope_decision='undetermined' AND e.is_stale=0)),
            (SELECT COUNT(*) FROM global_volumes WHERE enabled = 1 AND (index_status IN ('discovered', 'indexing', 'syncing', 'rebuild_required', 'ready') OR (platform = 'windows' AND scope_authorization_state != 'authorized'))),
            (SELECT COUNT(*) FROM global_volumes WHERE enabled = 1 AND platform = 'windows' AND scope_authorization_state != 'authorized'),
            (SELECT COUNT(*) FROM global_volumes WHERE enabled = 1 AND index_status = 'spotlight_not_indexed'),
            (SELECT COUNT(*) FROM global_volumes WHERE enabled = 1 AND index_status = 'permission_required'),
            (SELECT COUNT(*) FROM global_volumes WHERE enabled = 1 AND index_status = 'spotlight_unavailable'),
            (SELECT COUNT(*) FROM global_volumes WHERE enabled = 1 AND index_status = 'spotlight_external_not_indexed'),
            (SELECT COUNT(*) FROM global_volumes WHERE enabled = 1 AND index_status = 'fsevents_unavailable'),
            (SELECT COUNT(*) FROM global_volumes WHERE enabled = 1 AND index_status = 'unavailable'),
            (SELECT COUNT(*) FROM global_volumes WHERE enabled = 1 AND index_status IN ('error', 'database_busy', 'service_busy', 'watcher_unavailable')),
            (SELECT COUNT(*) FROM global_volumes WHERE enabled = 1 AND index_status = 'paused'),
            (SELECT MAX(last_incremental_sync_at) FROM global_volumes WHERE enabled = 1),
            (SELECT last_error FROM global_volumes WHERE enabled = 1 AND last_error IS NOT NULL ORDER BY updated_at DESC LIMIT 1),
            (SELECT COUNT(*) FROM global_volumes
              WHERE enabled=1 AND index_status='ready' AND coverage_pending=0 AND fts_bulk_build=0
                AND (platform!='windows' OR scope_authorization_state='authorized'))
        "#),
        [enabled_rows.unwrap_or(-1)],
        |row| {
            Ok(GlobalIndexStatusCounts {
                total_entries: row.get(0)?,
                indexed_volumes: row.get(1)?,
                ready_volumes: row.get(2)?,
                pending_volumes: row.get(3)?,
                authorization_required_volumes: row.get(4)?,
                spotlight_not_indexed_volumes: row.get(5)?,
                permission_required_volumes: row.get(6)?,
                spotlight_unavailable_volumes: row.get(7)?,
                spotlight_external_not_indexed_volumes: row.get(8)?,
                fsevents_unavailable_volumes: row.get(9)?,
                unavailable_volumes: row.get(10)?,
                error_volumes: row.get(11)?,
                paused_volumes: row.get(12)?,
                last_sync_at: row.get(13)?,
                last_error: row.get(14)?,
                settled_volumes: row.get(15)?,
            })
        },
    )?;
    if total_entries < 0 {
        return Err(DbError::Validation("global_source_facts_missing".into()));
    }
    // A published volume can have undetermined rows with no indexing
    // work outstanding. Keep it incomplete without reporting a running job.
    let pending_volumes = pending_volumes - settled_volumes;
    let status = if indexed_volumes == 0 {
        INDEX_STATUS_UNAVAILABLE
    } else if authorization_required_volumes > 0 {
        "authorization_required"
    } else if ready_volumes == indexed_volumes {
        INDEX_STATUS_READY
    } else if ready_volumes > 0 || settled_volumes == indexed_volumes {
        "partial"
    } else if unavailable_volumes > 0 {
        INDEX_STATUS_UNAVAILABLE
    } else if error_volumes > 0 {
        INDEX_STATUS_ERROR
    } else if spotlight_not_indexed_volumes > 0 {
        INDEX_STATUS_SPOTLIGHT_NOT_INDEXED
    } else if permission_required_volumes > 0 {
        INDEX_STATUS_PERMISSION_REQUIRED
    } else if spotlight_unavailable_volumes > 0 {
        INDEX_STATUS_SPOTLIGHT_UNAVAILABLE
    } else if spotlight_external_not_indexed_volumes > 0 {
        INDEX_STATUS_SPOTLIGHT_EXTERNAL_NOT_INDEXED
    } else if fsevents_unavailable_volumes > 0 {
        INDEX_STATUS_FSEVENTS_UNAVAILABLE
    } else if paused_volumes > 0 {
        INDEX_STATUS_PAUSED
    } else {
        INDEX_STATUS_INDEXING
    };
    let mut status = GlobalIndexStatus {
        platform: std::env::consts::OS.to_string(),
        enabled: indexed_volumes > 0,
        status: status.to_string(),
        provider_status: None,
        processed_entries: total_entries,
        // Completion is defined positively: every enabled source must be
        // genuinely `ready`, and no enabled source may still be awaiting
        // authorization. Deriving it from a partial exclusion list is what let
        // `permission_required` / `spotlight_*` / `fsevents_unavailable`
        // sources report a "complete" empty result. The authorization term is
        // kept explicitly because a legacy source can report `ready` while its
        // consent has not been re-confirmed.
        collection_complete: indexed_volumes > 0
            && ready_volumes == indexed_volumes
            && authorization_required_volumes == 0,
        total_entries,
        indexed_volumes,
        ready_volumes,
        pending_volumes,
        last_sync_at,
        last_error,
    };
    project_partially_searchable(&mut status, has_searchable_persisted_entries(conn)?);
    Ok(status)
}

#[cfg(test)]
pub(crate) fn diagnostic_snapshot_with_prepared_facts(
    conn: &rusqlite::Connection,
    query: &str,
) -> Result<GlobalSearchSnapshot, DbError> {
    let results = super::search::search_global_entries_on_connection(conn, query, 80, 0)?;
    let (source_health, source_revision, rows) = load_prepared_source_health(conn)?;
    let index_status = global_index_status_with_total(conn, rows)?;
    Ok(GlobalSearchSnapshot {
        filename_first: false,
        cursor_scope: super::pages::cursor_scope(conn, None)?,
        results,
        source_health,
        source_revision,
        index_status,
    })
}

#[cfg(test)]
pub(crate) fn diagnostic_load_production_source_health(
    conn: &rusqlite::Connection,
) -> Result<(Vec<GlobalSearchSourceHealth>, String), DbError> {
    load_global_search_sources_from_connection(conn)
}

#[cfg(test)]
fn load_global_search_sources_from_connection(
    conn: &rusqlite::Connection,
) -> Result<(Vec<GlobalSearchSourceHealth>, String), DbError> {
    let (health, revision, _) = load_prepared_source_health(conn)?;
    Ok((health, revision))
}

fn load_prepared_source_health(
    conn: &rusqlite::Connection,
) -> Result<(Vec<GlobalSearchSourceHealth>, String, Option<i64>), DbError> {
    let prepared = use_prepared_source_facts(conn)?;
    let mut statement = conn.prepare(if prepared {
        PREPARED_SOURCE_HEALTH_SQL
    } else {
        GLOBAL_SEARCH_SOURCE_HEALTH_SQL
    })?;
    let mut enabled_rows = 0_i64;
    let mut facts = Vec::new();
    let mut source_health = Vec::new();
    let rows = statement.query_map([], |row| {
        let source_id = row.get::<_, String>(0)?;
        let platform = row.get::<_, String>(1)?;
        let enabled = row.get::<_, i64>(2)? != 0;
        let coverage_pending = row.get::<_, i64>(3)? != 0;
        let scope_authorization_state = row.get::<_, String>(4)?;
        let provider = row.get::<_, String>(5)?;
        let status = row.get::<_, String>(6)?;
        let last_error = row.get::<_, Option<String>>(7)?;
        let updated_at = row.get::<_, i64>(8)?;
        let active_entry_count = row.get::<_, i64>(9)?;
        let max_last_seen_at = row.get::<_, Option<i64>>(10)?;
        let active_rows = if prepared { row.get::<_, i64>(11)? } else { 0 };
        let valid = !prepared || row.get::<_, Option<String>>(12)?.is_some();
        Ok((
            valid,
            active_rows,
            GlobalSearchSourceHealth {
                authorized: platform != "windows"
                    || scope_authorization_state == SCOPE_AUTHORIZATION_AUTHORIZED,
                source_id: source_id.clone(),
                enabled,
                provider: provider.clone(),
                status: status.clone(),
                last_error: last_error.clone(),
                updated_at,
            },
            GlobalSearchRevisionFact {
                source_id,
                platform,
                enabled,
                coverage_pending,
                scope_authorization_state,
                provider,
                status,
                last_error,
                updated_at,
                active_entry_count,
                max_last_seen_at,
            },
        ))
    })?;
    for row in rows {
        let (valid, active_rows, health, fact) = row?;
        if !valid {
            return Err(DbError::Validation(format!(
                "global_source_facts_missing:{}",
                health.source_id
            )));
        }
        if health.enabled {
            enabled_rows += active_rows;
        }
        source_health.push(health);
        facts.push(fact);
    }
    let serialized = serde_json::to_vec(&facts).unwrap_or_default();
    let revision = blake3::hash(&serialized).to_hex().to_string();
    Ok((source_health, revision, prepared.then_some(enabled_rows)))
}

pub(super) fn load_snapshot_source_health(
    conn: &rusqlite::Connection,
) -> Result<(Vec<GlobalSearchSourceHealth>, String, Option<i64>), DbError> {
    #[cfg(test)]
    if let Some(candidate) =
        GLOBAL_SEARCH_SOURCE_HEALTH_CANDIDATE_OVERRIDE.with(std::cell::Cell::get)
    {
        let health = load_global_search_source_health_candidate(conn, candidate)?;
        return Ok((health.source_health, health.source_revision, None));
    }

    load_prepared_source_health(conn)
}

#[cfg(test)]
pub(crate) fn load_global_search_source_health_candidate(
    conn: &rusqlite::Connection,
    candidate: GlobalSearchSourceHealthQueryCandidate,
) -> Result<DiagnosticSourceHealth, DbError> {
    let mut statement = conn.prepare(candidate.sql())?;
    let mut facts = Vec::new();
    let mut source_health = Vec::new();
    let rows = statement.query_map([], |row| {
        let source_id = row.get::<_, String>(0)?;
        let platform = row.get::<_, String>(1)?;
        let enabled = row.get::<_, i64>(2)? != 0;
        let coverage_pending = row.get::<_, i64>(3)? != 0;
        let scope_authorization_state = row.get::<_, String>(4)?;
        let provider = row.get::<_, String>(5)?;
        let status = row.get::<_, String>(6)?;
        let last_error = row.get::<_, Option<String>>(7)?;
        let updated_at = row.get::<_, i64>(8)?;
        let active_entry_count = row.get::<_, i64>(9)?;
        let max_last_seen_at = row.get::<_, Option<i64>>(10)?;
        Ok((
            GlobalSearchSourceHealth {
                authorized: platform != "windows"
                    || scope_authorization_state == SCOPE_AUTHORIZATION_AUTHORIZED,
                source_id: source_id.clone(),
                enabled,
                provider: provider.clone(),
                status: status.clone(),
                last_error: last_error.clone(),
                updated_at,
            },
            GlobalSearchRevisionFact {
                source_id,
                platform,
                enabled,
                coverage_pending,
                scope_authorization_state,
                provider,
                status,
                last_error,
                updated_at,
                active_entry_count,
                max_last_seen_at,
            },
        ))
    })?;
    for row in rows {
        let (health, fact) = row?;
        source_health.push(health);
        facts.push(fact);
    }
    let revision_facts_json = serde_json::to_vec(&facts).unwrap_or_default();
    let source_revision = blake3::hash(&revision_facts_json).to_hex().to_string();
    Ok(DiagnosticSourceHealth {
        source_health,
        source_revision,
        revision_facts_json,
    })
}

#[cfg(test)]
pub(crate) fn diagnostic_compare_snapshot_queries_on_connection(
    conn: &rusqlite::Connection,
    query: &str,
    limit: u32,
    offset: u32,
    candidate: GlobalSearchSourceHealthQueryCandidate,
) -> Result<(GlobalSearchSnapshot, GlobalSearchSnapshot), DbError> {
    let results = super::search::search_global_entries_on_connection(conn, query, limit, offset)?;
    let original_source_health = load_global_search_source_health_candidate(
        conn,
        GlobalSearchSourceHealthQueryCandidate::Original,
    )?;
    let candidate_source_health = load_global_search_source_health_candidate(conn, candidate)?;
    let index_status = global_index_status_from_connection(conn)?;
    Ok((
        GlobalSearchSnapshot {
            filename_first: false,
            cursor_scope: super::pages::cursor_scope(conn, None)?,
            results: results.clone(),
            source_health: original_source_health.source_health,
            source_revision: original_source_health.source_revision,
            index_status: index_status.clone(),
        },
        GlobalSearchSnapshot {
            filename_first: false,
            cursor_scope: super::pages::cursor_scope(conn, None)?,
            results,
            source_health: candidate_source_health.source_health,
            source_revision: candidate_source_health.source_revision,
            index_status,
        },
    ))
}

#[derive(Debug, Clone)]
pub(crate) struct ManagedScopePolicy {
    id: String,
    allow_local_ai: bool,
    allow_cloud_ai: bool,
    path: String,
}

pub(crate) fn load_enabled_scope_policies(
    transaction: &Connection,
) -> Result<Vec<ManagedScopePolicy>, DbError> {
    let mut statement = transaction.prepare(
        r#"
        SELECT id, allow_local_ai, allow_cloud_ai, path
        FROM managed_scopes
        WHERE enabled = 1
        ORDER BY length(path) DESC, id ASC
        "#,
    )?;
    let rows = statement.query_map([], |row| {
        Ok(ManagedScopePolicy {
            id: row.get(0)?,
            allow_local_ai: row.get::<_, i64>(1)? != 0,
            allow_cloud_ai: row.get::<_, i64>(2)? != 0,
            path: normalize_path(&row.get::<_, String>(3)?),
        })
    })?;
    let policies = rows.collect::<Result<Vec<_>, _>>().map_err(DbError::from)?;
    Ok(policies)
}

/// Use the same longest matching scope and tie break as ingestion. A
/// persisted membership alone cannot authorize a renamed or moved file.
pub(super) fn managed_scope_still_matches(
    conn: &Connection,
    path: &str,
    expected: &str,
) -> Result<bool, DbError> {
    let path = normalize_path(path);
    Ok(load_enabled_scope_policies(conn)?
        .into_iter()
        .find(|scope| path_is_within(&path, &scope.path))
        .is_some_and(|scope| scope.id == expected))
}

#[cfg(test)]
pub(crate) fn enqueue_ai_jobs_for_entry(
    transaction: &Transaction<'_>,
    entry_id: &str,
    entry: &GlobalEntryInput,
) -> Result<bool, DbError> {
    let scopes = load_enabled_scope_policies(transaction)?;
    enqueue_ai_jobs_for_entry_with_scopes(transaction, entry_id, entry, &scopes)
}

/// Both plan analysis and explicit classification resolve current, non-stale
/// library ids inside the same queue transaction. Never trust a cached path.
pub(crate) fn enqueue_managed_ai_for_library_files<'a>(
    transaction: &Transaction<'_>,
    file_ids: impl IntoIterator<Item = &'a str>,
    force: bool,
) -> Result<usize, DbError> {
    let scopes = load_enabled_scope_policies(transaction)?;
    if scopes.is_empty() {
        return Ok(0);
    }
    let mut queued = 0;
    let mut file =
        transaction.prepare("SELECT path FROM files WHERE id=?1 AND is_stale=0 AND is_dir=0")?;
    let mut current=transaction.prepare(
        "SELECT entry.volume_id, entry.platform_file_id, entry.parent_platform_file_id, entry.name,
         entry.path, entry.extension, entry.is_directory, entry.size, entry.created_at_fs, entry.modified_at_fs,
         entry.file_attributes, entry.is_hidden, entry.is_system, entry.source_provider, entry.last_seen_at, entry.id
         FROM global_entries entry JOIN global_volumes volume ON volume.id=entry.volume_id
         WHERE entry.path_normalized=?1 AND entry.is_stale=0 AND entry.is_directory=0
         AND volume.enabled=1 AND (volume.platform!='windows' OR volume.scope_authorization_state='authorized')
         AND entry.scope_decision IN ('include','undetermined')
         AND EXISTS (SELECT 1 FROM managed_entries membership
                     WHERE membership.global_entry_id=entry.id
                       AND membership.managed_scope_id=?2 AND membership.enabled=1)
         ORDER BY entry.last_seen_at DESC,entry.id LIMIT 1")?;
    for id in file_ids {
        let Some(path) = file
            .query_row([id], |row| row.get::<_, String>(0))
            .optional()?
        else {
            continue;
        };
        let normalized = normalize_path(&path);
        let Some(scope) = scopes
            .iter()
            .find(|scope| path_is_within(&normalized, &scope.path))
        else {
            continue;
        };
        if !scope.allow_local_ai && !scope.allow_cloud_ai {
            continue;
        }
        let Some((entry_id, input)) = current
            .query_row(params![normalized, scope.id], |row| {
                Ok((row.get::<_, String>(15)?, global_entry_input_from_row(row)?))
            })
            .optional()?
        else {
            continue;
        };
        if force {
            transaction.execute(
                "UPDATE ai_jobs SET status='stale', completed_at=?3, last_error='manual_reanalysis_requested'
                 WHERE global_entry_id=?1 AND managed_scope_id=?2 AND input_fingerprint=?4
                 AND status IN ('completed','failed','blocked_by_policy')
                 AND NOT EXISTS (SELECT 1 FROM ai_analysis_state WHERE global_entry_id=?1 AND user_corrected=1)",
                params![entry_id,scope.id,unix_now(),metadata_fingerprint(&input)])?;
        }
        if enqueue_ai_jobs_for_entry_with_scopes(transaction, &entry_id, &input, &scopes)? {
            queued += 1;
        }
    }
    Ok(queued)
}

enum EntryRetirement {
    Stale,
    Directory,
}

fn retire_entry_ai_work(
    transaction: &Transaction<'_>,
    entry_id: &str,
    now: i64,
    cause: EntryRetirement,
) -> Result<(), DbError> {
    let (reason, include_completed) = match cause {
        EntryRetirement::Stale => ("global_entry_stale", false),
        EntryRetirement::Directory => ("global_entry_is_directory", true),
    };
    transaction.execute(
        "UPDATE ai_jobs SET status = 'stale', completed_at = ?2, last_error = ?3
         WHERE global_entry_id = ?1
           AND (status IN ('pending', 'running') OR (?4 AND status = 'completed'))",
        params![entry_id, now, reason, include_completed],
    )?;
    // Start at the entry's jobs, then probe UNIQUE(job_id, global_entry_id).
    // An outer status predicate makes SQLite walk every pending item instead.
    transaction.execute(
        "UPDATE ai_job_items SET status = 'stale', updated_at = ?2, last_error = ?3
         WHERE rowid IN (
             SELECT item.rowid FROM ai_jobs job CROSS JOIN ai_job_items item
               ON item.job_id = job.id AND item.global_entry_id = job.global_entry_id
             WHERE job.global_entry_id = ?1
               AND (item.status IN ('pending', 'running') OR (?4 AND item.status = 'completed'))
         )",
        params![entry_id, now, reason, include_completed],
    )?;
    transaction.execute(
        "UPDATE ai_analysis_state SET status = 'stale', last_error = ?3, updated_at = ?2
         WHERE global_entry_id = ?1",
        params![entry_id, now, reason],
    )?;
    Ok(())
}

/// Returns true only when this entry creates or reactivates scope-eligible pending work.
pub(crate) fn enqueue_ai_jobs_for_entry_with_scopes(
    transaction: &Transaction<'_>,
    entry_id: &str,
    entry: &GlobalEntryInput,
    scopes: &[ManagedScopePolicy],
) -> Result<bool, DbError> {
    if scopes.is_empty() && !canonical_scope_decision_writes() {
        return Ok(false);
    }
    let fingerprint = metadata_fingerprint(entry);
    let path_normalized = normalize_path(&entry.path);
    super::managed_scope::retire_moved_memberships(transaction, entry_id, &path_normalized)?;
    let Some(scope) = scopes
        .iter()
        .find(|scope| path_is_within(&path_normalized, &scope.path))
    else {
        return Ok(false);
    };
    let scope_id = &scope.id;
    let allow_local_ai = scope.allow_local_ai;
    let allow_cloud_ai = scope.allow_cloud_ai;
    let managed_entry_id = format!(
        "me_{}",
        blake3::hash(format!("{scope_id}\0{entry_id}").as_bytes()).to_hex()
    );
    transaction.execute(
            r#"
            INSERT INTO managed_entries (id, global_entry_id, managed_scope_id, enabled, created_at, updated_at)
            VALUES (?1, ?2, ?3, 1, ?4, ?4)
            ON CONFLICT(global_entry_id, managed_scope_id) DO UPDATE SET enabled = 1, updated_at = excluded.updated_at WHERE managed_entries.enabled <> 1
            "#,
            params![managed_entry_id, entry_id, scope_id, unix_now()],
        )?;

    if entry.is_directory {
        retire_entry_ai_work(
            transaction,
            entry_id,
            unix_now(),
            EntryRetirement::Directory,
        )?;
        return Ok(false);
    }
    let now = unix_now();
    transaction.execute(
            "UPDATE ai_jobs SET status = 'stale', completed_at = ?2, last_error = 'input_fingerprint_changed' WHERE global_entry_id = ?1 AND input_fingerprint <> ?3 AND status IN ('pending', 'running', 'completed')",
            params![entry_id, now, fingerprint],
        )?;
    transaction.execute(
            "UPDATE ai_job_items SET status = 'stale', updated_at = ?2, last_error = 'input_fingerprint_changed'
             WHERE global_entry_id = ?1 AND job_id IN (
                 SELECT id FROM ai_jobs WHERE global_entry_id = ?1 AND input_fingerprint <> ?3
             ) AND (status <> 'stale' OR last_error IS NOT 'input_fingerprint_changed')",
            params![entry_id, now, fingerprint],
        )?;
    let existing: Option<(String, String)> = transaction
            .query_row(
                "SELECT id, status FROM ai_jobs WHERE global_entry_id = ?1 AND managed_scope_id = ?2 AND input_fingerprint = ?3 ORDER BY created_at DESC LIMIT 1",
                params![entry_id, scope_id, fingerprint],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
    if let Some((job_id, status)) = existing {
        if status == AI_JOB_STALE {
            let (provider, next_status) = if allow_local_ai {
                ("local", AI_JOB_PENDING)
            } else if allow_cloud_ai {
                ("cloud", AI_JOB_PENDING)
            } else {
                ("none", AI_JOB_BLOCKED_BY_POLICY)
            };
            let reactivated_eligible_work = next_status == AI_JOB_PENDING;
            transaction.execute(
                    "UPDATE ai_jobs SET provider = ?2, status = ?3, attempt_count = 0, last_error = NULL, started_at = NULL, completed_at = NULL WHERE id = ?1",
                    params![job_id, provider, next_status],
                )?;
            transaction.execute(
                    "UPDATE ai_job_items SET status = ?2, last_error = NULL, updated_at = ?3 WHERE job_id = ?1",
                    params![job_id, next_status, unix_now()],
                )?;
            transaction.execute(
                    "UPDATE ai_analysis_state SET status = ?2, provider = ?3, last_error = NULL, updated_at = ?4 WHERE global_entry_id = ?1",
                    params![entry_id, next_status, provider, unix_now()],
                )?;
            return Ok(reactivated_eligible_work);
        }
        return Ok(false);
    }
    let (provider, status) = if allow_local_ai {
        ("local", AI_JOB_PENDING)
    } else if allow_cloud_ai {
        ("cloud", AI_JOB_PENDING)
    } else {
        ("none", AI_JOB_BLOCKED_BY_POLICY)
    };
    let job_id = format!(
        "aij_{}",
        blake3::hash(format!("{entry_id}\0{scope_id}\0{fingerprint}").as_bytes()).to_hex()
    );
    transaction.execute(
        r#"
            INSERT INTO ai_jobs (
                id, global_entry_id, managed_scope_id, input_fingerprint, provider,
                model, processing_mode, status, attempt_count, created_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, '', 'metadata', ?6, 0, ?7)
            "#,
        params![
            job_id,
            entry_id,
            scope_id,
            fingerprint,
            provider,
            status,
            unix_now()
        ],
    )?;
    transaction.execute(
        r#"
            INSERT INTO ai_job_items (id, job_id, global_entry_id, status, created_at, updated_at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?5)
            "#,
        params![
            format!("aiji_{job_id}"),
            job_id,
            entry_id,
            status,
            unix_now()
        ],
    )?;
    transaction.execute(
        r#"
        INSERT INTO ai_analysis_state (global_entry_id, status, input_fingerprint, provider, updated_at)
        VALUES (?1, ?2, ?3, ?4, ?5)
        ON CONFLICT(global_entry_id) DO UPDATE SET
            status = excluded.status,
            input_fingerprint = excluded.input_fingerprint,
            provider = excluded.provider,
            updated_at = excluded.updated_at
        "#,
        params![entry_id, status, fingerprint, provider, unix_now()],
    )?;
    Ok(status == AI_JOB_PENDING)
}

fn metadata_fingerprint(entry: &GlobalEntryInput) -> String {
    format!(
        "mf_{}",
        blake3::hash(
            format!(
                "{}\0{}\0{}\0{}\0{}\0{}",
                entry.volume_id,
                entry.platform_file_id,
                entry.name,
                entry.size,
                entry.modified_at_fs.unwrap_or_default(),
                entry.is_directory
            )
            .as_bytes(),
        )
        .to_hex()
    )
}

pub(super) fn path_is_within(path: &str, scope: &str) -> bool {
    if scope == "/" {
        return path.starts_with('/');
    }
    !scope.is_empty()
        && (path == scope
            || path
                .strip_prefix(scope)
                .is_some_and(|rest| rest.starts_with('/')))
}

pub(crate) fn global_entry_input_from_row(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<GlobalEntryInput> {
    Ok(GlobalEntryInput {
        volume_id: row.get(0)?,
        platform_file_id: row.get(1)?,
        parent_platform_file_id: row.get(2)?,
        name: row.get(3)?,
        path: row.get(4)?,
        extension: row.get(5)?,
        is_directory: row.get::<_, i64>(6)? != 0,
        size: row.get(7)?,
        created_at_fs: row.get(8)?,
        modified_at_fs: row.get(9)?,
        file_attributes: row.get(10)?,
        is_hidden: row.get::<_, i64>(11)? != 0,
        is_system: row.get::<_, i64>(12)? != 0,
        source_provider: row.get(13)?,
        last_seen_at: row.get(14)?,
    })
}

fn map_global_volume(row: &rusqlite::Row<'_>) -> rusqlite::Result<GlobalVolume> {
    Ok(GlobalVolume {
        id: row.get(0)?,
        platform: row.get(1)?,
        stable_volume_id: row.get(2)?,
        display_name: row.get(3)?,
        mount_path: row.get(4)?,
        filesystem_type: row.get(5)?,
        drive_kind: row.get(6)?,
        enabled: row.get::<_, i64>(7)? != 0,
        scope_authorization_state: row.get(8)?,
        provider: row.get(9)?,
        index_status: row.get(10)?,
        last_error: row.get(11)?,
        journal_id: row.get(12)?,
        journal_cursor: row.get(13)?,
        last_full_index_at: row.get(14)?,
        last_incremental_sync_at: row.get(15)?,
        entry_count: row.get(16)?,
        created_at: row.get(17)?,
        updated_at: row.get(18)?,
    })
}

fn begin_initial_global_source_fts_bulk_build(
    conn: &mut Connection,
    owner: &SourceOperationOwner,
    timing: &mut GlobalIndexBatchTiming,
    allow_stale_rows: bool,
    is_cancelled: &dyn Fn() -> bool,
) -> Result<bool, DbError> {
    ensure_index_persistence_active(is_cancelled())?;
    let transaction_started = Instant::now();
    let transaction = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    timing.transaction_acquisition += transaction_started.elapsed();
    let writer_lock_started = Instant::now();
    ensure_source_operation_owner_tx(&transaction, owner)?;
    let (already_building, entry_count, active_rows): (bool, i64, i64) = transaction.query_row(
        "SELECT fts_bulk_build, entry_count,
                COALESCE((SELECT active_rows FROM global_entry_source_facts
                          WHERE volume_id=global_volumes.id),-1)
         FROM global_volumes WHERE id=?1",
        [&owner.volume_id],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    if already_building {
        let commit_started = Instant::now();
        transaction.commit()?;
        timing.commit += commit_started.elapsed();
        timing.writer_lock_max = timing.writer_lock_max.max(writer_lock_started.elapsed());
        timing.sqlite_transactions = timing.sqlite_transactions.saturating_add(1);
        let fts_started = Instant::now();
        continue_fts_bulk_build_with_cancellation(
            conn,
            &owner.volume_id,
            Some(owner),
            timing,
            is_cancelled,
        )?;
        ensure_index_persistence_active(is_cancelled())?;
        timing.fts_bulk_build += fts_started.elapsed();
        return Ok(false);
    }
    // Small rebuilds update existing postings via triggers. Avoid an extra
    // completion transaction when the catalog is under one FTS batch.
    let start_bulk_build = entry_count == 0
        && active_rows == 0
        && (allow_stale_rows
            || !transaction.query_row(
                "SELECT EXISTS(SELECT 1 FROM global_entries WHERE volume_id=?1)",
                [&owner.volume_id],
                |row| row.get::<_, bool>(0),
            )?);
    if start_bulk_build {
        // Stale rows still have FTS postings. The existing triggers maintain
        // every row through this fence (including reactivated rows). Only new
        // rowids above it are deferred. Capture the fence under the writer lock.
        transaction.execute(
            "UPDATE global_volumes SET fts_bulk_build=1,
                 fts_bulk_cursor=COALESCE((SELECT MAX(rowid) FROM global_entries),0)
             WHERE id=?1 AND operation_revision=?2 AND operation_owner_id=?3
               AND operation_state='running'",
            params![owner.volume_id, owner.revision, owner.operation_id],
        )?;
    }
    let commit_started = Instant::now();
    transaction.commit()?;
    timing.commit += commit_started.elapsed();
    timing.writer_lock_max = timing.writer_lock_max.max(writer_lock_started.elapsed());
    timing.sqlite_transactions = timing.sqlite_transactions.saturating_add(1);
    Ok(start_bulk_build)
}

/// Advance a fresh source's restartable FTS cursor inside the same bounded
/// transaction that inserted the corresponding global entries. The bulk flag
/// stays set until every initial entry batch is durable, so this never
/// publishes a partial source to durable search.
fn persist_initial_fts_batch_tx(
    transaction: &Transaction<'_>,
    volume_id: &str,
    batch_size: i64,
) -> Result<(), DbError> {
    let (is_building, cursor): (bool, i64) = transaction.query_row(
        "SELECT fts_bulk_build, fts_bulk_cursor
         FROM global_volumes WHERE id=?1",
        [volume_id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if !is_building {
        return Err(DbError::Validation(
            "global_index_initial_fts_build_lost_before_batch".into(),
        ));
    }
    let inserted = transaction.execute(
        "INSERT INTO global_entries_fts(rowid, name, path, extension)
         SELECT rowid, name, path, extension
         FROM global_entries
         WHERE volume_id=?1 AND rowid>?2
         ORDER BY rowid
         LIMIT ?3",
        params![volume_id, cursor, batch_size],
    )?;
    if inserted == 0 {
        return Ok(());
    }
    let next_cursor: i64 = transaction.query_row(
        "SELECT MAX(rowid) FROM (
            SELECT rowid FROM global_entries
            WHERE volume_id=?1 AND rowid>?2
            ORDER BY rowid LIMIT ?3
         )",
        params![volume_id, cursor, batch_size],
        |row| row.get(0),
    )?;
    if next_cursor <= cursor {
        return Err(DbError::Validation(
            "global_index_initial_fts_cursor_did_not_advance".into(),
        ));
    }
    let changed = transaction.execute(
        "UPDATE global_volumes SET fts_bulk_cursor=?2
         WHERE id=?1 AND fts_bulk_build=1 AND fts_bulk_cursor=?3",
        params![volume_id, next_cursor, cursor],
    )?;
    if changed != 1 {
        return Err(DbError::Validation(
            "global_index_initial_fts_cursor_update_lost".into(),
        ));
    }
    Ok(())
}

fn continue_fts_bulk_build(
    conn: &mut Connection,
    volume_id: &str,
    owner: Option<&SourceOperationOwner>,
    timing: &mut GlobalIndexBatchTiming,
) -> Result<(), DbError> {
    continue_fts_bulk_build_with_cancellation(conn, volume_id, owner, timing, &|| false)
}

fn continue_fts_bulk_build_with_cancellation(
    conn: &mut Connection,
    volume_id: &str,
    owner: Option<&SourceOperationOwner>,
    timing: &mut GlobalIndexBatchTiming,
    is_cancelled: &dyn Fn() -> bool,
) -> Result<(), DbError> {
    loop {
        if is_cancelled() {
            return Ok(());
        }
        let transaction_started = Instant::now();
        let transaction = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        timing.transaction_acquisition += transaction_started.elapsed();
        if is_cancelled() {
            return Ok(());
        }
        let writer_lock_started = Instant::now();
        if let Some(owner) = owner {
            ensure_source_operation_owner_tx(&transaction, owner)?;
        } else {
            let authorized: bool = transaction.query_row(
                "SELECT EXISTS(
                    SELECT 1 FROM global_volumes
                    WHERE id=?1 AND enabled=1
                      AND (platform!='windows' OR scope_authorization_state='authorized')
                )",
                [volume_id],
                |row| row.get(0),
            )?;
            if !authorized {
                return Err(DbError::Validation(
                    "global_index_fts_recovery_source_not_authorized".into(),
                ));
            }
        }
        let (is_building, cursor): (bool, i64) = transaction.query_row(
            "SELECT fts_bulk_build, fts_bulk_cursor
             FROM global_volumes WHERE id=?1",
            [volume_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        if !is_building {
            let commit_started = Instant::now();
            transaction.commit()?;
            timing.commit += commit_started.elapsed();
            timing.writer_lock_max = timing.writer_lock_max.max(writer_lock_started.elapsed());
            timing.sqlite_transactions = timing.sqlite_transactions.saturating_add(1);
            return Ok(());
        }

        let inserted = transaction.execute(
            "INSERT INTO global_entries_fts(rowid, name, path, extension)
             SELECT rowid, name, path, extension
             FROM global_entries
             WHERE volume_id=?1 AND rowid>?2
             ORDER BY rowid
             LIMIT ?3",
            params![volume_id, cursor, INITIAL_MFT_FTS_BUILD_BATCH_SIZE],
        )?;
        if inserted == 0 {
            let changed = transaction.execute(
                "UPDATE global_volumes
                 SET fts_bulk_build=0, fts_bulk_cursor=0
                 WHERE id=?1 AND fts_bulk_build=1 AND fts_bulk_cursor=?2",
                params![volume_id, cursor],
            )?;
            if changed != 1 {
                return Err(DbError::Validation(
                    "global_index_fts_bulk_completion_lost".into(),
                ));
            }
        } else {
            let next_cursor: i64 = transaction.query_row(
                "SELECT MAX(rowid) FROM (
                    SELECT rowid FROM global_entries
                    WHERE volume_id=?1 AND rowid>?2
                    ORDER BY rowid LIMIT ?3
                 )",
                params![volume_id, cursor, INITIAL_MFT_FTS_BUILD_BATCH_SIZE],
                |row| row.get(0),
            )?;
            if next_cursor <= cursor {
                return Err(DbError::Validation(
                    "global_index_fts_bulk_cursor_did_not_advance".into(),
                ));
            }
            let changed = transaction.execute(
                "UPDATE global_volumes SET fts_bulk_cursor=?2
                 WHERE id=?1 AND fts_bulk_build=1 AND fts_bulk_cursor=?3",
                params![volume_id, next_cursor, cursor],
            )?;
            if changed != 1 {
                return Err(DbError::Validation(
                    "global_index_fts_bulk_cursor_update_lost".into(),
                ));
            }
        }
        let commit_started = Instant::now();
        transaction.commit()?;
        timing.commit += commit_started.elapsed();
        timing.writer_lock_max = timing.writer_lock_max.max(writer_lock_started.elapsed());
        timing.sqlite_transactions = timing.sqlite_transactions.saturating_add(1);
        if inserted == 0 {
            break;
        }
        // Keep the generic FTS/recovery path on its short fairness window.
        // The longer delay is specific to initial Windows MFT persistence,
        // where the native writer repeatedly wins the writer slot otherwise.
        std::thread::sleep(GENERIC_FTS_BULK_WRITER_HANDOFF);
    }
    Ok(())
}

pub(super) fn ensure_source_operation_owner_tx(
    transaction: &Transaction<'_>,
    owner: &SourceOperationOwner,
) -> Result<(), DbError> {
    let owns_source = transaction.query_row(
        r#"
        SELECT EXISTS(
            SELECT 1 FROM global_volumes
            WHERE id = ?1 AND operation_revision = ?2
              AND operation_owner_id = ?3 AND operation_state = 'running'
              AND enabled = 1
              AND (platform != 'windows' OR scope_authorization_state = 'authorized')
        )
        "#,
        params![owner.volume_id, owner.revision, owner.operation_id],
        |row| row.get::<_, bool>(0),
    )?;
    if owns_source {
        Ok(())
    } else {
        Err(DbError::Validation(
            "global_index_operation_owner_lost".into(),
        ))
    }
}

fn current_process_identity() -> Result<(i64, i64), DbError> {
    let process_id = std::process::id();
    let started_at = process_start_time(process_id)
        .ok_or_else(|| DbError::Validation("global_index_process_identity_unavailable".into()))?;
    Ok((i64::from(process_id), started_at))
}

fn query_global_index_operation_claim_snapshot(
    conn: &Connection,
    volume: &GlobalVolume,
) -> Result<Option<GlobalIndexOperationClaimSnapshot>, DbError> {
    conn.query_row(
        r#"
        SELECT operation_revision, operation_owner_id, operation_owner_pid,
               operation_owner_started_at, operation_owner_route, operation_kind,
               operation_state
        FROM global_volumes
        WHERE id = ?1 AND stable_volume_id = ?2 AND provider = ?3 AND enabled = 1
          AND (platform != 'windows' OR scope_authorization_state = 'authorized')
        "#,
        params![volume.id, volume.stable_volume_id, volume.provider],
        |row| {
            Ok(GlobalIndexOperationClaimSnapshot {
                revision: row.get(0)?,
                owner_id: row.get(1)?,
                owner_pid: row.get(2)?,
                owner_started_at: row.get(3)?,
                owner_route: row.get(4)?,
                operation_kind: row.get(5)?,
                operation_state: row.get(6)?,
            })
        },
    )
    .optional()
    .map_err(DbError::from)
}

fn global_index_operation_snapshot_allows_claim(
    snapshot: &GlobalIndexOperationClaimSnapshot,
    current_pid: i64,
    current_started_at: i64,
    existing_owner_locally_active: bool,
    route: SourceOperationRoute,
    process_is_alive: &mut impl FnMut(i64, i64) -> Option<bool>,
    service_stopped: impl FnOnce(i64) -> bool,
) -> bool {
    if snapshot.owner_id.is_none() {
        // An ownerless row should not retain fragments of a previous owner.
        // Treat inconsistent durable state as ambiguous instead of reclaiming it.
        return snapshot.owner_pid.is_none()
            && snapshot.owner_started_at.is_none()
            && snapshot.owner_route.is_none()
            && snapshot.operation_kind.is_none()
            && snapshot.operation_state.is_none();
    }

    if existing_owner_locally_active {
        return false;
    }

    let (
        Some(owner_pid),
        Some(owner_started_at),
        Some(owner_route),
        Some(operation_kind),
        Some(state),
    ) = (
        snapshot.owner_pid,
        snapshot.owner_started_at,
        snapshot.owner_route.as_deref(),
        snapshot.operation_kind.as_deref(),
        snapshot.operation_state.as_deref(),
    )
    else {
        return false;
    };
    if !matches!(owner_route, "coordinator" | "service" | "direct")
        || !matches!(operation_kind, "initial" | "incremental" | "rebuild")
        || !matches!(state, "running" | "unknown")
    {
        return false;
    }

    let unresolved_service_owner = owner_route == "service";
    let same_process = owner_pid == current_pid && owner_started_at == current_started_at;
    let owner_alive = if same_process {
        false
    } else {
        // `None` means the OS could not verify the process identity. Fail closed;
        // only an explicit false result proves a foreign Direct owner is gone.
        let Some(owner_alive) = process_is_alive(owner_pid, owner_started_at) else {
            return false;
        };
        owner_alive
    };

    if unresolved_service_owner && route != SourceOperationRoute::Service {
        // Never replay the uncertain request. A later, definitely unsent
        // operation needs independent proof that both writers stopped. Probe
        // outside the transaction, then CAS the exact snapshot as usual.
        return route == SourceOperationRoute::Direct
            && !owner_alive
            && owner_pid > 0
            && owner_started_at > 0
            && service_stopped(owner_pid);
    }

    let admitted_service_recovery =
        route == SourceOperationRoute::Service && unresolved_service_owner;
    if admitted_service_recovery {
        // The caller reached this point only after the Service's real admission
        // reservation. Preserve its existing ability to reconcile a previous
        // Service operation, while still requiring a complete, verifiable owner
        // identity and no matching process-local active operation above.
        true
    } else {
        !owner_alive
    }
}

fn process_instance_is_alive(process_id: i64, started_at: i64) -> Option<bool> {
    let process_id = u32::try_from(process_id).ok()?;
    let pid = sysinfo::Pid::from_u32(process_id);
    let mut system = sysinfo::System::new();
    system.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[pid]), true);
    Some(
        system
            .process(pid)
            .is_some_and(|process| process.start_time() as i64 == started_at),
    )
}

fn process_start_time(process_id: u32) -> Option<i64> {
    let pid = sysinfo::Pid::from_u32(process_id);
    let mut system = sysinfo::System::new();
    system.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[pid]), true);
    system
        .process(pid)
        .map(|process| process.start_time() as i64)
}

fn unregister_local_global_index_operation(operation_id: &str) {
    if let Some(active) = LOCAL_GLOBAL_INDEX_OPERATIONS.get() {
        active
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(operation_id);
    }
}

fn register_local_global_index_operation(operation_id: &str) -> bool {
    LOCAL_GLOBAL_INDEX_OPERATIONS
        .get_or_init(|| Mutex::new(HashSet::new()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(operation_id.to_string())
}

fn map_global_entry(row: &rusqlite::Row<'_>) -> rusqlite::Result<GlobalEntry> {
    Ok(GlobalEntry {
        id: row.get(0)?,
        volume_id: row.get(1)?,
        platform_file_id: row.get(2)?,
        parent_platform_file_id: row.get(3)?,
        name: row.get(4)?,
        name_normalized: row.get(5)?,
        path: row.get(6)?,
        path_normalized: row.get(7)?,
        extension: row.get(8)?,
        is_directory: row.get::<_, i64>(9)? != 0,
        size: row.get(10)?,
        created_at_fs: row.get(11)?,
        modified_at_fs: row.get(12)?,
        file_attributes: row.get(13)?,
        is_hidden: row.get::<_, i64>(14)? != 0,
        is_system: row.get::<_, i64>(15)? != 0,
        is_stale: row.get::<_, i64>(16)? != 0,
        source_provider: row.get(17)?,
        last_seen_at: row.get(18)?,
    })
}

fn bool_to_i64(value: bool) -> i64 {
    i64::from(value)
}

#[cfg(test)]
#[test]
fn generic_fts_handoff_stays_short_and_independent_from_initial_mft() {
    assert_eq!(INITIAL_MFT_WRITER_HANDOFF, Duration::from_millis(150));
    assert_eq!(GENERIC_FTS_BULK_WRITER_HANDOFF, Duration::from_millis(25));
    assert!(GENERIC_FTS_BULK_WRITER_HANDOFF < INITIAL_MFT_WRITER_HANDOFF);
}
