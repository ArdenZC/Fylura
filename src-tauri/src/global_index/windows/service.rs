//! Versioned IPC protocol and hardened named-pipe transport for the Windows
//! global-index service.
//!
//! The service accepts metadata-index commands only from the same installed
//! Fylura executable running in an interactive session. It never receives
//! arbitrary paths or file-operation commands, and service shutdown remains an
//! SCM-only operation.

use crate::global_index::models::{GlobalEntry, GlobalEntryInput, GlobalVolume};
use serde::{Deserialize, Serialize};

pub const IPC_PROTOCOL_VERSION: u16 = 7;
pub const INDEX_SERVICE_PIPE: &str = r"\\.\pipe\Fylura.GlobalIndex.v7";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum IndexServiceCommand {
    DiscoverSources,
    StartInitialIndex {
        source_id: String,
    },
    ResumeIncrementalSync {
        source_id: String,
    },
    Pause,
    Status,
    Rebuild {
        source_id: String,
    },
    /// Retained for wire compatibility with pre-v3 clients. The hardened
    /// validator always rejects it; the SCM is the only shutdown authority.
    Shutdown,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct IndexServiceRequest {
    pub protocol_version: u16,
    pub request_id: String,
    // Present only for a targeted Pause. Older v7 services reject unknown
    // fields instead of interpreting it as a machine-wide cancellation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pause_operation_id: Option<String>,
    pub command: IndexServiceCommand,
    #[serde(default)]
    pub source: Option<GlobalVolume>,
    /// The desktop process and SCM-launched service have separate environments.
    /// Indexing requests carry the desktop's effective mode so a
    /// misconfigured installation cannot run half of the filename-first path.
    #[serde(default)]
    pub filename_first_enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct IndexServiceResponse {
    pub protocol_version: u16,
    pub request_id: String,
    pub ok: bool,
    pub error_code: Option<String>,
    pub message: Option<String>,
    pub status: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case", tag = "event")]
#[serde(deny_unknown_fields)]
pub enum IndexServiceEvent {
    Sources {
        sources: Vec<GlobalVolume>,
    },
    Entries {
        entries: Vec<GlobalEntryInput>,
    },
    EntryStale {
        entry_id: String,
    },
    ReconcileDirectory {
        lookup_id: String,
        volume_id: String,
        old_id: String,
        new_id: String,
    },
    VolumeEntriesStale {
        volume_id: String,
    },
    Checkpoint {
        volume_id: String,
        journal_id: Option<String>,
        journal_cursor: Option<String>,
    },
    SourceState {
        volume_id: String,
        status: String,
        error: Option<String>,
    },
    SourceProvider {
        volume_id: String,
        provider: String,
    },
    ResolveParentPath {
        lookup_id: String,
        volume_id: String,
        parent_platform_file_id: String,
    },
    FindEntryById {
        lookup_id: String,
        volume_id: String,
        entry_id: String,
    },
    FindEntryByIdentity {
        lookup_id: String,
        volume_id: String,
        platform_file_id: String,
        parent_platform_file_id: String,
        name: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case", tag = "response")]
#[serde(deny_unknown_fields)]
pub enum IndexServiceLookupResponse {
    // A distinct tag is deliberate. A pre-continuation v7 peer must reject
    // the frame, never mistake an intermediate page for a completed repair.
    ReconcilePending {
        lookup_id: String,
    },
    Reconciled {
        lookup_id: String,
        applied: bool,
    },
    ParentPath {
        lookup_id: String,
        path: Option<String>,
    },
    Entry {
        lookup_id: String,
        entry: Box<Option<GlobalEntry>>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case", tag = "kind")]
#[serde(deny_unknown_fields)]
pub enum IndexServiceFrame {
    Event {
        request_id: String,
        event: IndexServiceEvent,
    },
    LookupResponse {
        response: IndexServiceLookupResponse,
    },
    Response {
        response: IndexServiceResponse,
    },
}

impl IndexServiceRequest {
    pub fn new(command: IndexServiceCommand, source: Option<GlobalVolume>) -> Self {
        Self {
            protocol_version: IPC_PROTOCOL_VERSION,
            request_id: uuid::Uuid::new_v4().to_string(),
            pause_operation_id: None,
            command,
            source,
            filename_first_enabled: crate::global_index::filename_first_enabled(),
        }
    }

    pub(crate) fn pause_operation(operation_id: &str) -> Self {
        let mut request = Self::new(IndexServiceCommand::Pause, None);
        request.pause_operation_id = Some(operation_id.to_owned());
        request
    }

    #[cfg(test)]
    pub(crate) fn new_with_filename_first_mode(
        command: IndexServiceCommand,
        source: Option<GlobalVolume>,
        filename_first_enabled: bool,
    ) -> Self {
        Self {
            protocol_version: IPC_PROTOCOL_VERSION,
            request_id: uuid::Uuid::new_v4().to_string(),
            pause_operation_id: None,
            command,
            source,
            filename_first_enabled,
        }
    }
}

pub fn validate_request(request: &IndexServiceRequest) -> Result<(), String> {
    if request.protocol_version != IPC_PROTOCOL_VERSION {
        return Err("unsupported_index_service_protocol".to_string());
    }
    if request.request_id.trim().is_empty() || request.request_id.len() > 128 {
        return Err("invalid_index_service_request_id".to_string());
    }
    if let Some(id) = &request.pause_operation_id {
        if !matches!(request.command, IndexServiceCommand::Pause)
            || id.trim().is_empty()
            || id.len() > 128
        {
            return Err("invalid_index_service_pause_target".into());
        }
    }
    match &request.command {
        IndexServiceCommand::StartInitialIndex { source_id }
        | IndexServiceCommand::ResumeIncrementalSync { source_id }
        | IndexServiceCommand::Rebuild { source_id } => {
            if source_id.trim().is_empty() || source_id.len() > 256 {
                return Err("invalid_index_service_source_id".to_string());
            }
            let source = request
                .source
                .as_ref()
                .ok_or_else(|| "index_service_source_snapshot_required".to_string())?;
            validate_source_snapshot(source)?;
            if source.id != *source_id {
                return Err("index_service_source_identity_mismatch".into());
            }
        }
        IndexServiceCommand::Shutdown => {
            return Err("index_service_shutdown_via_scm_only".to_string());
        }
        IndexServiceCommand::DiscoverSources
        | IndexServiceCommand::Pause
        | IndexServiceCommand::Status => {
            if request.source.is_some() {
                return Err("index_service_unexpected_source_snapshot".to_string());
            }
        }
    }
    Ok(())
}

pub(crate) fn validate_source_snapshot(source: &GlobalVolume) -> Result<(), String> {
    for (field, value, max) in [
        ("id", source.id.as_str(), 256usize),
        ("stable_volume_id", source.stable_volume_id.as_str(), 1024),
        ("mount_path", source.mount_path.as_str(), 4096),
        ("filesystem_type", source.filesystem_type.as_str(), 128),
        ("provider", source.provider.as_str(), 128),
    ] {
        if value.trim().is_empty() || value.len() > max {
            return Err(format!("index_service_invalid_source_{field}"));
        }
    }
    Ok(())
}

pub fn direct_mode_reason() -> &'static str {
    "The Windows index service is unavailable; using the in-process least-privilege fallback."
}

/// Only connect failure before dispatch permits Direct. A write/read failure after
/// dispatch is ambiguous; a protocol rejection is not a remote outcome claim.
#[derive(Debug, thiserror::Error)]
pub(crate) enum IndexServiceCallError {
    #[error("request was not sent: {0}")]
    NotSent(String),
    #[error("invalid service protocol: {0}")]
    Protocol(String),
    #[error("service transport outcome unknown: {0}")]
    UnknownOutcome(String),
    #[error("local index sink failed: {0}")]
    Sink(#[from] crate::global_index::coordinator::GlobalIndexError),
}

impl IndexServiceCallError {
    pub(crate) fn into_global(self) -> crate::global_index::coordinator::GlobalIndexError {
        use crate::global_index::coordinator::GlobalIndexError;
        match self {
            Self::Protocol(message) => GlobalIndexError::ServiceProtocol(message),
            Self::UnknownOutcome(message) => GlobalIndexError::ServiceOutcomeUnknown(message),
            Self::NotSent(message) => GlobalIndexError::Provider(message),
            Self::Sink(error) => error,
        }
    }
}

pub(crate) trait IndexServiceIo {
    fn send_request(&mut self, request: &IndexServiceRequest) -> Result<(), IndexServiceCallError>;
    fn read_frame(&mut self) -> Result<IndexServiceFrame, IndexServiceCallError>;
    fn send_lookup(&mut self, response: IndexServiceLookupResponse) -> Result<(), String>;
}

/// Shared by the actual named-pipe client and deterministic transport tests.
/// Validate the envelope before the callback can touch a database or reply.
pub(crate) fn exchange<F>(
    request: &IndexServiceRequest,
    io: &mut impl IndexServiceIo,
    mut event: F,
) -> Result<IndexServiceResponse, IndexServiceCallError>
where
    F: FnMut(
        IndexServiceEvent,
    ) -> Result<Option<IndexServiceLookupResponse>, IndexServiceCallError>,
{
    validate_request(request).map_err(IndexServiceCallError::Protocol)?;
    io.send_request(request)?;
    let mut entry_batcher = IndexServiceEntryBatcher::for_request(request);
    loop {
        let frame = match io.read_frame() {
            Ok(frame) => frame,
            Err(error) => {
                flush_exchange_entries(&mut entry_batcher, &mut event, io)?;
                return Err(error);
            }
        };
        match frame {
            IndexServiceFrame::Event {
                request_id,
                event: item,
            } => {
                if request_id != request.request_id {
                    flush_exchange_entries(&mut entry_batcher, &mut event, io)?;
                    return Err(IndexServiceCallError::Protocol(
                        "event request identity mismatch".into(),
                    ));
                }
                dispatch_exchange_event(&mut entry_batcher, item, &mut event, io)?;
            }
            IndexServiceFrame::Response { response } => {
                flush_exchange_entries(&mut entry_batcher, &mut event, io)?;
                if response.protocol_version != IPC_PROTOCOL_VERSION
                    || response.request_id != request.request_id
                {
                    return Err(IndexServiceCallError::Protocol(
                        "response version/request identity mismatch".into(),
                    ));
                }
                if (response.ok && response.error_code.is_some())
                    || (!response.ok
                        && !response
                            .error_code
                            .as_deref()
                            .is_some_and(super::service_errors::known_code))
                {
                    return Err(IndexServiceCallError::Protocol(
                        "invalid response error_code/ok structure".into(),
                    ));
                }
                #[cfg(feature = "native-qa")]
                entry_batcher.record_qualification();
                return Ok(response);
            }
            IndexServiceFrame::LookupResponse { .. } => {
                flush_exchange_entries(&mut entry_batcher, &mut event, io)?;
                return Err(IndexServiceCallError::Protocol(
                    "unsolicited lookup response".into(),
                ));
            }
        }
    }
}

const MAX_COALESCED_ENTRY_COUNT: usize = 512;
const MAX_COALESCED_ENTRY_BYTES: usize = 512 * 1024;

#[derive(Default)]
pub(crate) struct IndexServiceEntryBatcher {
    entries: Vec<GlobalEntryInput>,
    estimated_bytes: usize,
    // The incremental service checks one opaque ID and parent per USN row.
    // Only a read of pending data needs to force a repository write.
    pending_ids: Option<std::collections::HashSet<String>>,
    pending_directories: std::collections::HashSet<String>,
    #[cfg(feature = "native-qa")]
    qualification: IndexServiceBatchQualification,
}

#[cfg(feature = "native-qa")]
#[derive(Default)]
struct IndexServiceBatchQualification {
    input_entry_frames: usize,
    input_entries: usize,
    repository_batches: usize,
    repository_entries: usize,
    max_repository_batch_entries: usize,
    checkpoints: usize,
    checkpoint_flushes: usize,
    checkpoint_flushed_entries: usize,
}

impl IndexServiceEntryBatcher {
    fn for_request(request: &IndexServiceRequest) -> Self {
        Self {
            pending_ids: matches!(
                request.command,
                IndexServiceCommand::ResumeIncrementalSync { .. }
            )
            .then(std::collections::HashSet::new),
            ..Self::default()
        }
    }

    fn dispatch<F, E>(&mut self, event: IndexServiceEvent, callback: &mut F) -> Result<(), E>
    where
        F: FnMut(IndexServiceEvent) -> Result<(), E>,
    {
        match event {
            IndexServiceEvent::Entries { entries } => {
                #[cfg(feature = "native-qa")]
                {
                    self.qualification.input_entry_frames += 1;
                    self.qualification.input_entries += entries.len();
                }
                for entry in entries {
                    let entry_bytes = entry_buffer_size(&entry);
                    if !self.entries.is_empty()
                        && (self.entries.len() >= MAX_COALESCED_ENTRY_COUNT
                            || self.estimated_bytes.saturating_add(entry_bytes)
                                > MAX_COALESCED_ENTRY_BYTES)
                    {
                        self.flush(callback)?;
                    }
                    self.estimated_bytes = self.estimated_bytes.saturating_add(entry_bytes);
                    if let Some(ids) = &mut self.pending_ids {
                        ids.insert(entry.entry_id());
                        if entry.is_directory {
                            self.pending_directories
                                .insert(entry.platform_file_id.clone());
                        }
                    }
                    self.entries.push(entry);
                    if self.entries.len() >= MAX_COALESCED_ENTRY_COUNT
                        || self.estimated_bytes >= MAX_COALESCED_ENTRY_BYTES
                    {
                        self.flush(callback)?;
                    }
                }
                Ok(())
            }
            IndexServiceEvent::FindEntryById { ref entry_id, .. }
                if self
                    .pending_ids
                    .as_ref()
                    .is_some_and(|ids| !ids.contains(entry_id)) =>
            {
                callback(event)
            }
            IndexServiceEvent::ResolveParentPath {
                ref parent_platform_file_id,
                ..
            } if self.pending_ids.is_some()
                && !self.pending_directories.contains(parent_platform_file_id) =>
            {
                callback(event)
            }
            other => {
                #[cfg(feature = "native-qa")]
                let is_checkpoint = matches!(&other, IndexServiceEvent::Checkpoint { .. });
                #[cfg(feature = "native-qa")]
                let pending_entries = self.entries.len();
                self.flush(callback)?;
                callback(other)?;
                #[cfg(feature = "native-qa")]
                if is_checkpoint {
                    self.qualification.checkpoints += 1;
                    if pending_entries > 0 {
                        self.qualification.checkpoint_flushes += 1;
                        self.qualification.checkpoint_flushed_entries += pending_entries;
                    }
                }
                Ok(())
            }
        }
    }

    fn flush<F, E>(&mut self, callback: &mut F) -> Result<(), E>
    where
        F: FnMut(IndexServiceEvent) -> Result<(), E>,
    {
        if self.entries.is_empty() {
            return Ok(());
        }
        self.estimated_bytes = 0;
        if let Some(ids) = &mut self.pending_ids {
            ids.clear();
            self.pending_directories.clear();
        }
        let entries = std::mem::take(&mut self.entries);
        #[cfg(feature = "native-qa")]
        let entry_count = entries.len();
        callback(IndexServiceEvent::Entries { entries })?;
        #[cfg(feature = "native-qa")]
        {
            self.qualification.repository_batches += 1;
            self.qualification.repository_entries += entry_count;
            self.qualification.max_repository_batch_entries = self
                .qualification
                .max_repository_batch_entries
                .max(entry_count);
        }
        Ok(())
    }

    #[cfg(feature = "native-qa")]
    fn record_qualification(&self) {
        if self.qualification.input_entries == 0 {
            return;
        }
        let stats = &self.qualification;
        crate::global_index::qa_trace::record(&format!(
            "index_service_batching entry_frames={} input_entries={} repository_batches={} repository_entries={} max_repository_batch_entries={} checkpoints={} checkpoint_flushes={} checkpoint_flushed_entries={}",
            stats.input_entry_frames,
            stats.input_entries,
            stats.repository_batches,
            stats.repository_entries,
            stats.max_repository_batch_entries,
            stats.checkpoints,
            stats.checkpoint_flushes,
            stats.checkpoint_flushed_entries,
        ));
    }
}

fn dispatch_exchange_event<F>(
    batcher: &mut IndexServiceEntryBatcher,
    item: IndexServiceEvent,
    event: &mut F,
    io: &mut impl IndexServiceIo,
) -> Result<(), IndexServiceCallError>
where
    F: FnMut(
        IndexServiceEvent,
    ) -> Result<Option<IndexServiceLookupResponse>, IndexServiceCallError>,
{
    batcher.dispatch(item, &mut |item| {
        if let Some(response) = event(item)? {
            io.send_lookup(response)
                .map_err(IndexServiceCallError::UnknownOutcome)?;
        }
        Ok(())
    })
}

fn flush_exchange_entries<F>(
    batcher: &mut IndexServiceEntryBatcher,
    event: &mut F,
    io: &mut impl IndexServiceIo,
) -> Result<(), IndexServiceCallError>
where
    F: FnMut(
        IndexServiceEvent,
    ) -> Result<Option<IndexServiceLookupResponse>, IndexServiceCallError>,
{
    batcher.flush(&mut |item| {
        if let Some(response) = event(item)? {
            io.send_lookup(response)
                .map_err(IndexServiceCallError::UnknownOutcome)?;
        }
        Ok(())
    })
}

fn entry_buffer_size(entry: &GlobalEntryInput) -> usize {
    std::mem::size_of::<GlobalEntryInput>()
        + [
            entry.volume_id.capacity(),
            entry.platform_file_id.capacity(),
            entry.parent_platform_file_id.capacity(),
            entry.name.capacity(),
            entry.path.capacity(),
            entry.extension.capacity(),
            entry.source_provider.capacity(),
        ]
        .into_iter()
        .sum::<usize>()
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(crate) struct ClientIdentity {
    pub session: u32,
    pub process: u32,
}

pub(crate) trait IndexServiceConnection: Send {
    fn client_identity(&self) -> ClientIdentity;
    fn send_event(&mut self, event: IndexServiceEvent) -> Result<(), String>;
    fn send_response(&mut self, response: IndexServiceResponse) -> Result<(), String>;
    fn read_lookup_response(
        &mut self,
        expected_lookup_id: &str,
    ) -> Result<IndexServiceLookupResponse, String>;
}

/// In-memory validation of an identity-bound v7 scan stream, not a persistent
/// Source ownership claim. EntryStale retains its original one-field wire shape.
pub(crate) struct IndexServiceAdmission<'a> {
    request: &'a IndexServiceRequest,
    admitted: bool,
    provider: bool,
    stale: bool,
    checkpoint: bool,
    fault: Option<String>,
    lookup_sequence: u64,
    owned_entries: std::collections::VecDeque<String>,
    pending_directory: Option<(String, String)>,
    directory_rejected: bool,
}

// v7 uses a request-bound, strictly increasing sequence. A journal replay
// needs one counter, not a set of every lookup ID seen since admission.
pub(super) fn lookup_key(request: &str, sequence: u64) -> String {
    if request.len() <= 96 {
        format!("r{request}:{sequence}")
    } else {
        format!("h{}:{sequence}", blake3::hash(request.as_bytes()).to_hex())
    }
}

impl<'a> IndexServiceAdmission<'a> {
    pub(crate) fn new(request: &'a IndexServiceRequest) -> Self {
        Self {
            request,
            admitted: false,
            provider: false,
            stale: false,
            checkpoint: false,
            fault: None,
            lookup_sequence: 0,
            owned_entries: Default::default(),
            pending_directory: None,
            directory_rejected: false,
        }
    }

    fn accept_lookup(&mut self, id: &str) -> bool {
        let Some(next) = self.lookup_sequence.checked_add(1) else {
            return false;
        };
        if id != lookup_key(&self.request.request_id, next) {
            return false;
        }
        self.lookup_sequence = next;
        true
    }

    // A delete needs the last successful identity, a rename the two sides
    // of the pair. Never retain a reusable proof for the entire volume.
    fn remember_entry(&mut self, id: String) {
        self.take_entry(&id);
        if self.owned_entries.len() == 2 {
            self.owned_entries.pop_front();
        }
        self.owned_entries.push_back(id);
    }

    fn take_entry(&mut self, id: &str) -> bool {
        let Some(index) = self.owned_entries.iter().position(|proof| proof == id) else {
            return false;
        };
        self.owned_entries.remove(index);
        true
    }

    fn reject(message: &str) -> IndexServiceCallError {
        IndexServiceCallError::Protocol(message.into())
    }

    pub(crate) fn apply(
        &mut self,
        sink: &mut dyn crate::global_index::coordinator::GlobalIndexSink,
        event: IndexServiceEvent,
    ) -> Result<Option<IndexServiceLookupResponse>, IndexServiceCallError> {
        use crate::global_index::models::*;
        let source = self
            .request
            .source
            .as_ref()
            .ok_or_else(|| Self::reject("scan source absent"))?;
        if let IndexServiceEvent::Sources { sources } = &event {
            if self.admitted
                || sources.len() != 1
                || !sources.first().is_some_and(|offered| {
                    offered.id == source.id
                        && offered.stable_volume_id == source.stable_volume_id
                        && offered.mount_path.eq_ignore_ascii_case(&source.mount_path)
                        && offered
                            .filesystem_type
                            .eq_ignore_ascii_case(&source.filesystem_type)
                        && offered.platform == source.platform
                        && offered.provider == PROVIDER_WINDOWS_MFT_USN
                        && offered.enabled == source.enabled
                        && offered.journal_id == source.journal_id
                        && offered.journal_cursor == source.journal_cursor
                })
            {
                return Err(Self::reject("invalid or duplicate admission"));
            }
            let kind = match &self.request.command {
                IndexServiceCommand::StartInitialIndex { .. } => {
                    crate::global_index::repository::SourceOperationKind::Initial
                }
                IndexServiceCommand::ResumeIncrementalSync { .. } => {
                    crate::global_index::repository::SourceOperationKind::Incremental
                }
                IndexServiceCommand::Rebuild { .. } => {
                    crate::global_index::repository::SourceOperationKind::Rebuild
                }
                _ => return Err(Self::reject("admission for a non-index command")),
            };
            sink.admit_source_operation(
                source,
                &self.request.request_id,
                kind,
                crate::global_index::repository::SourceOperationRoute::Service,
            )
            .map_err(IndexServiceCallError::Sink)?;
            self.admitted = true;
            return Ok(None);
        }
        if !self.admitted || self.fault.is_some() {
            return Err(Self::reject("event outside admitted active scan"));
        }
        let volume = match &event {
            IndexServiceEvent::Checkpoint { volume_id, .. }
            | IndexServiceEvent::SourceState { volume_id, .. }
            | IndexServiceEvent::SourceProvider { volume_id, .. }
            | IndexServiceEvent::VolumeEntriesStale { volume_id }
            | IndexServiceEvent::ResolveParentPath { volume_id, .. }
            | IndexServiceEvent::ReconcileDirectory { volume_id, .. }
            | IndexServiceEvent::FindEntryById { volume_id, .. }
            | IndexServiceEvent::FindEntryByIdentity { volume_id, .. } => Some(volume_id),
            _ => None,
        };
        if volume.is_some_and(|id| id != &source.id) {
            return Err(Self::reject("foreign volume event"));
        }
        if let Some((old, new)) = &self.pending_directory {
            if !matches!(&event, IndexServiceEvent::ReconcileDirectory { old_id, new_id, .. }
                if old_id == old && new_id == new)
            {
                return Err(Self::reject("interleaved directory reconciliation"));
            }
        }
        if self.directory_rejected
            && !matches!(
                &event,
                IndexServiceEvent::VolumeEntriesStale { .. }
                    | IndexServiceEvent::SourceState { .. }
            )
        {
            return Err(Self::reject("unreconciled directory change"));
        }
        let full = !matches!(
            self.request.command,
            IndexServiceCommand::ResumeIncrementalSync { .. }
        );
        match event {
            IndexServiceEvent::SourceProvider {
                volume_id,
                provider,
            } => {
                if self.provider
                    || self.checkpoint
                    || provider != crate::global_index::models::PROVIDER_WINDOWS_MFT_USN
                {
                    return Err(Self::reject("invalid scan provider/order"));
                }
                sink.set_source_provider(&volume_id, &provider)?;
                self.provider = true;
            }
            IndexServiceEvent::VolumeEntriesStale { volume_id } => {
                if !self.provider || self.stale || (full && self.checkpoint) {
                    return Err(Self::reject("invalid stale boundary"));
                }
                sink.mark_volume_entries_stale(&volume_id)?;
                self.stale = true;
            }
            IndexServiceEvent::Entries { entries } => {
                if !self.provider
                    || self.checkpoint
                    || (full && !self.stale)
                    || entries.iter().any(|entry| {
                        entry.volume_id != source.id
                            || entry.source_provider != PROVIDER_WINDOWS_MFT_USN
                    })
                {
                    return Err(Self::reject("unauthorized entries/order"));
                }
                sink.write_batch(&entries)?;
            }
            IndexServiceEvent::ReconcileDirectory {
                lookup_id,
                volume_id,
                old_id,
                new_id,
            } => {
                use crate::global_index::coordinator::DirectoryReconciliation;
                if full
                    || !self.provider
                    || self.checkpoint
                    || self.stale
                    || !self.accept_lookup(&lookup_id)
                    || old_id == new_id
                    || (self.pending_directory.is_none()
                        && (!self.take_entry(&old_id) || !self.take_entry(&new_id)))
                {
                    return Err(Self::reject("unproven directory reconciliation"));
                }
                let result = sink.reconcile_directory(&volume_id, &old_id, &new_id)?;
                if result == DirectoryReconciliation::Pending {
                    self.pending_directory = Some((old_id, new_id));
                    return Ok(Some(IndexServiceLookupResponse::ReconcilePending {
                        lookup_id,
                    }));
                }
                self.pending_directory = None;
                self.directory_rejected = result == DirectoryReconciliation::RebuildRequired;
                return Ok(Some(IndexServiceLookupResponse::Reconciled {
                    lookup_id,
                    applied: !self.directory_rejected,
                }));
            }
            IndexServiceEvent::EntryStale { entry_id } => {
                if !self.provider || self.checkpoint || !self.take_entry(&entry_id) {
                    return Err(Self::reject("unproven stale entry identity"));
                }
                sink.mark_entry_stale(&entry_id)?;
            }
            IndexServiceEvent::Checkpoint {
                volume_id,
                journal_id,
                journal_cursor,
            } => {
                if !self.provider
                    || self.checkpoint
                    || (full && !self.stale)
                    || journal_id.as_ref().is_none_or(|value| {
                        value
                            .parse::<u64>()
                            .ok()
                            .is_none_or(|parsed| parsed.to_string() != *value)
                    })
                    || journal_cursor.as_ref().is_none_or(|value| {
                        value
                            .parse::<i64>()
                            .ok()
                            .is_none_or(|parsed| parsed < 0 || parsed.to_string() != *value)
                    })
                {
                    return Err(Self::reject("missing scan completion boundary"));
                }
                if !full {
                    if source
                        .journal_id
                        .as_ref()
                        .is_some_and(|old| Some(old) != journal_id.as_ref())
                    {
                        return Err(Self::reject("incremental journal identity changed"));
                    }
                    if let Some(old) = &source.journal_cursor {
                        let old = old
                            .parse::<i64>()
                            .map_err(|_| Self::reject("invalid saved incremental cursor"))?;
                        if journal_cursor
                            .as_ref()
                            .and_then(|value| value.parse::<i64>().ok())
                            .is_none_or(|cursor| cursor < old)
                        {
                            return Err(Self::reject("incremental checkpoint rewind"));
                        }
                    }
                }
                sink.checkpoint(&volume_id, journal_id.as_deref(), journal_cursor.as_deref())?;
                self.checkpoint = true;
            }
            IndexServiceEvent::SourceState {
                volume_id,
                status,
                error,
            } => {
                if !matches!(
                    status.as_str(),
                    INDEX_STATUS_PAUSED
                        | INDEX_STATUS_PERMISSION_REQUIRED
                        | INDEX_STATUS_REBUILD_REQUIRED
                        | INDEX_STATUS_ERROR
                        | INDEX_STATUS_UNAVAILABLE
                ) {
                    return Err(Self::reject("illegal service source state"));
                }
                sink.set_source_state(&volume_id, &status, error.as_deref())?;
                self.fault = Some(status);
            }
            IndexServiceEvent::ResolveParentPath {
                lookup_id,
                volume_id,
                parent_platform_file_id,
            } => {
                if !self.provider || self.checkpoint || !self.accept_lookup(&lookup_id) {
                    return Err(Self::reject("invalid or replayed lookup"));
                }
                let path = sink.resolve_parent_path(&volume_id, &parent_platform_file_id)?;
                return Ok(Some(IndexServiceLookupResponse::ParentPath {
                    lookup_id,
                    path,
                }));
            }
            IndexServiceEvent::FindEntryById {
                lookup_id,
                volume_id,
                entry_id,
            } => {
                if full
                    || !self.provider
                    || self.checkpoint
                    || !self.accept_lookup(&lookup_id)
                    || !entry_id.strip_prefix("ge_").is_some_and(|digest| {
                        digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit())
                    })
                {
                    return Err(Self::reject("invalid opaque lookup"));
                }
                let entry = sink.find_entry_by_id(&entry_id)?;
                if let Some(row) = &entry {
                    if row.id != entry_id || row.volume_id != volume_id {
                        return Err(Self::reject("foreign opaque lookup"));
                    }
                    self.remember_entry(entry_id);
                }
                return Ok(Some(IndexServiceLookupResponse::Entry {
                    lookup_id,
                    entry: Box::new(entry),
                }));
            }
            IndexServiceEvent::FindEntryByIdentity {
                lookup_id,
                volume_id,
                platform_file_id,
                parent_platform_file_id,
                name,
            } => {
                if !self.provider || self.checkpoint || !self.accept_lookup(&lookup_id) {
                    return Err(Self::reject("invalid or replayed lookup"));
                }
                let entry = sink.find_entry_by_identity(
                    &volume_id,
                    &platform_file_id,
                    &parent_platform_file_id,
                    &name,
                )?;
                if let Some(entry) = &entry {
                    if entry.id.is_empty()
                        || entry.volume_id != volume_id
                        || entry.platform_file_id != platform_file_id
                        || entry.parent_platform_file_id != parent_platform_file_id
                        || entry.name != name
                    {
                        return Err(Self::reject("foreign lookup result identity"));
                    }
                    self.remember_entry(entry.id.clone());
                }
                return Ok(Some(IndexServiceLookupResponse::Entry {
                    lookup_id,
                    entry: Box::new(entry),
                }));
            }
            IndexServiceEvent::Sources { .. } => unreachable!(),
        }
        Ok(None)
    }

    pub(crate) fn finish(
        &self,
        response: &IndexServiceResponse,
    ) -> Result<(), IndexServiceCallError> {
        if response.ok {
            let full = !matches!(
                self.request.command,
                IndexServiceCommand::ResumeIncrementalSync { .. }
            );
            if !self.admitted
                || !self.provider
                || !self.checkpoint
                || (full && !self.stale)
                || (!full && self.stale)
                || self.fault.is_some()
            {
                return Err(Self::reject("success without complete scan evidence"));
            }
        } else if response.error_code.as_deref() == Some("index_service_busy") && self.admitted {
            return Err(Self::reject("busy after admission"));
        } else if let Some(fault) = &self.fault {
            let (_, expected) =
                super::service_errors::classify(&super::service_errors::decode(response));
            if fault != expected {
                return Err(Self::reject("source fault/terminal error mismatch"));
            }
        }
        Ok(())
    }
}

#[cfg(windows)]
#[path = "service_visibility.rs"]
pub(crate) mod visibility;

#[cfg(windows)]
#[path = "service_deadline.rs"]
mod pipe_deadline;
#[cfg(windows)]
pub(crate) use pipe_deadline::notify_stop as notify_pipe_stop;

#[cfg(windows)]
mod named_pipe {
    use super::pipe_deadline;
    use super::{
        validate_request, IndexServiceEvent, IndexServiceFrame, IndexServiceLookupResponse,
        IndexServiceRequest, IndexServiceResponse, INDEX_SERVICE_PIPE,
    };
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::path::PathBuf;
    use std::ptr;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex,
    };
    use std::thread;
    use windows_sys::Win32::Foundation::{
        CloseHandle, GetLastError, LocalFree, ERROR_MORE_DATA, ERROR_PIPE_BUSY,
        ERROR_PIPE_CONNECTED, HANDLE, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::{
        GetTokenInformation, RevertToSelf, TokenSessionId, SECURITY_ATTRIBUTES, TOKEN_IMPERSONATE,
        TOKEN_QUERY,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FlushFileBuffers, ReadFile, WriteFile, FILE_GENERIC_READ,
        FILE_WRITE_ATTRIBUTES, FILE_WRITE_DATA, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
    };
    use windows_sys::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeClientProcessId,
        GetNamedPipeClientSessionId, GetNamedPipeServerProcessId, ImpersonateNamedPipeClient,
        PeekNamedPipe, SetNamedPipeHandleState, WaitNamedPipeW, PIPE_READMODE_MESSAGE,
        PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_MESSAGE, PIPE_WAIT,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentThread, OpenProcess, OpenThreadToken, QueryFullProcessImageNameW,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };

    const MAX_FRAME_BYTES: usize = 1024 * 1024;
    const PIPE_BUFFER_BYTES: u32 = 64 * 1024;
    const PIPE_CONNECT_TIMEOUT_MS: u32 = 2_000;
    const MAX_PIPE_INSTANCES: u32 = 4;
    // FILE_GENERIC_WRITE also grants FILE_CREATE_PIPE_INSTANCE. Clients
    // only write messages and set the read mode on their own handle.
    const CLIENT_ACCESS: u32 = FILE_GENERIC_READ | FILE_WRITE_DATA | FILE_WRITE_ATTRIBUTES;

    pub struct IndexServiceClient {
        pipe: HANDLE,
    }

    impl Drop for IndexServiceClient {
        fn drop(&mut self) {
            unsafe { CloseHandle(self.pipe) };
        }
    }

    impl IndexServiceClient {
        pub fn send_lookup_response(
            &mut self,
            response: IndexServiceLookupResponse,
        ) -> Result<(), String> {
            write_frame(
                self.pipe,
                None,
                &IndexServiceFrame::LookupResponse { response },
            )
        }

        fn send_request(&mut self, request: &IndexServiceRequest) -> Result<(), String> {
            write_frame(self.pipe, None, request)
        }

        fn read_frame(&mut self) -> Result<IndexServiceFrame, String> {
            let bytes = read_frame(self.pipe, None)?;
            serde_json::from_slice(&bytes)
                .map_err(|error| format!("index_service_invalid_frame: {error}"))
        }
    }

    impl super::IndexServiceIo for IndexServiceClient {
        fn send_request(
            &mut self,
            request: &IndexServiceRequest,
        ) -> Result<(), super::IndexServiceCallError> {
            write_frame_typed(self.pipe, None, request)
        }
        fn read_frame(&mut self) -> Result<IndexServiceFrame, super::IndexServiceCallError> {
            let bytes = read_frame_typed(self.pipe, None)?;
            serde_json::from_slice(&bytes)
                .map_err(|error| super::IndexServiceCallError::Protocol(error.to_string()))
        }
        fn send_lookup(&mut self, response: IndexServiceLookupResponse) -> Result<(), String> {
            self.send_lookup_response(response)
        }
    }

    pub(crate) fn call_admitted<F>(
        request: &IndexServiceRequest,
        event: F,
    ) -> Result<IndexServiceResponse, super::IndexServiceCallError>
    where
        F: FnMut(
            IndexServiceEvent,
        )
            -> Result<Option<IndexServiceLookupResponse>, super::IndexServiceCallError>,
    {
        validate_request(request).map_err(super::IndexServiceCallError::Protocol)?;
        let mut client = connect().map_err(super::IndexServiceCallError::NotSent)?;
        super::exchange(request, &mut client, event)
    }

    pub fn call(request: &IndexServiceRequest) -> Result<IndexServiceResponse, String> {
        call_admitted(request, |_| {
            Err(super::IndexServiceCallError::Protocol(
                "unexpected control event".into(),
            ))
        })
        .map_err(|error| error.to_string())
    }

    pub fn call_stream<F>(
        request: &IndexServiceRequest,
        mut on_event: F,
    ) -> Result<IndexServiceResponse, String>
    where
        F: FnMut(&mut IndexServiceClient, IndexServiceEvent) -> Result<(), String>,
    {
        validate_request(request)?;
        let mut client = connect()?;
        client.send_request(request)?;
        let mut entry_batcher = super::IndexServiceEntryBatcher::for_request(request);
        loop {
            let frame = match client.read_frame() {
                Ok(frame) => frame,
                Err(error) => {
                    entry_batcher.flush(&mut |event| on_event(&mut client, event))?;
                    return Err(error);
                }
            };
            match frame {
                IndexServiceFrame::Response { response } => {
                    entry_batcher.flush(&mut |event| on_event(&mut client, event))?;
                    if response.protocol_version != super::IPC_PROTOCOL_VERSION
                        || response.request_id != request.request_id
                        || (response.ok && response.error_code.is_some())
                        || (!response.ok
                            && !response
                                .error_code
                                .as_deref()
                                .is_some_and(super::super::service_errors::known_code))
                    {
                        return Err("index_service_invalid_response".into());
                    }
                    return Ok(response);
                }
                IndexServiceFrame::Event { request_id, event } => {
                    if request_id != request.request_id {
                        entry_batcher.flush(&mut |event| on_event(&mut client, event))?;
                        return Err("index_service_event_identity_mismatch".into());
                    }
                    entry_batcher.dispatch(event, &mut |event| on_event(&mut client, event))?;
                }
                IndexServiceFrame::LookupResponse { .. } => {
                    entry_batcher.flush(&mut |event| on_event(&mut client, event))?;
                    return Err("index_service_unexpected_lookup_response".to_string());
                }
            }
        }
    }

    pub fn serve_once(
        handler: impl FnOnce(IndexServiceRequest) -> IndexServiceResponse,
    ) -> Result<(), String> {
        let (pipe, security_descriptor) =
            create_server_pipe()?.ok_or_else(|| "index_service_pipe_busy".to_string())?;
        accept_and_handle(pipe, security_descriptor, |request, connection| {
            let response = handler(request);
            connection.send_response(response)
        })
    }

    pub type ServiceRequestHandler = dyn Fn(IndexServiceRequest, &mut IndexServiceServerConnection) -> Result<(), String>
        + Send
        + Sync
        + 'static;

    pub struct IndexServiceServerConnection {
        pipe: HANDLE,
        stop: Option<Arc<AtomicBool>>,
        request_id: String,
        client: OwnedHandle,
        identity: super::ClientIdentity,
        previous: Option<String>,
    }

    unsafe impl Send for IndexServiceServerConnection {}

    impl IndexServiceServerConnection {
        pub fn send_event(&mut self, event: IndexServiceEvent) -> Result<(), String> {
            let Some(event) = super::visibility::project(event, &self.client, &mut self.previous)?
            else {
                return Ok(());
            };
            // Only the projected event is safe to encode. Its metadata and
            // escaped byte length can differ from the SYSTEM observation.
            send_projected_event(&self.request_id, event, &mut |bytes| {
                write_encoded_frame(self.pipe, self.stop.as_ref(), bytes)
            })
            .map_err(|error| error.to_string())
        }

        pub fn send_response(&mut self, mut response: IndexServiceResponse) -> Result<(), String> {
            // Provider and OS error text is not a wire contract. The typed
            // error_code and status retain recovery semantics.
            response.message = None;
            write_frame(
                self.pipe,
                self.stop.as_ref(),
                &IndexServiceFrame::Response { response },
            )
        }

        pub fn read_lookup_response(
            &mut self,
            expected_lookup_id: &str,
        ) -> Result<IndexServiceLookupResponse, String> {
            let frame = read_frame(self.pipe, self.stop.as_ref())?;
            let frame: IndexServiceFrame = serde_json::from_slice(&frame)
                .map_err(|error| format!("index_service_invalid_lookup_frame: {error}"))?;
            let IndexServiceFrame::LookupResponse { response } = frame else {
                return Err("index_service_expected_lookup_response".to_string());
            };
            let lookup_id = match &response {
                IndexServiceLookupResponse::ParentPath { lookup_id, .. }
                | IndexServiceLookupResponse::ReconcilePending { lookup_id }
                | IndexServiceLookupResponse::Reconciled { lookup_id, .. }
                | IndexServiceLookupResponse::Entry { lookup_id, .. } => lookup_id,
            };
            if lookup_id != expected_lookup_id {
                return Err("index_service_lookup_id_mismatch".to_string());
            }
            if let IndexServiceLookupResponse::Entry { entry, .. } = &response {
                self.previous = entry.as_ref().as_ref().map(|row| row.id.clone());
            }
            Ok(response)
        }
    }

    impl super::IndexServiceConnection for IndexServiceServerConnection {
        fn client_identity(&self) -> super::ClientIdentity {
            self.identity
        }
        fn send_event(&mut self, event: IndexServiceEvent) -> Result<(), String> {
            IndexServiceServerConnection::send_event(self, event)
        }
        fn send_response(&mut self, response: IndexServiceResponse) -> Result<(), String> {
            IndexServiceServerConnection::send_response(self, response)
        }
        fn read_lookup_response(&mut self, id: &str) -> Result<IndexServiceLookupResponse, String> {
            IndexServiceServerConnection::read_lookup_response(self, id)
        }
    }

    #[derive(Default)]
    struct PipeWorkers {
        active: Mutex<usize>,
        changed: Condvar,
    }

    impl PipeWorkers {
        fn release(&self) {
            let mut active = self.active.lock().unwrap_or_else(|e| e.into_inner());
            *active -= 1;
            self.changed.notify_one();
        }

        fn wait_for_capacity(&self, stop: &AtomicBool) -> bool {
            let mut active = self.active.lock().unwrap_or_else(|e| e.into_inner());
            while !stop.load(Ordering::Acquire) && !has_capacity(*active) {
                active = self.changed.wait(active).unwrap_or_else(|e| e.into_inner());
            }
            !stop.load(Ordering::Acquire)
        }

        // A closed transport releases its slot after the handler and all
        // provider work return. Elapsed time never proves that a worker exited.
        fn drain(&self) {
            let active = self.active.lock().unwrap_or_else(|e| e.into_inner());
            let _drained = self
                .changed
                .wait_while(active, |n| *n != 0)
                .unwrap_or_else(|e| e.into_inner());
        }
    }

    struct PipeLease {
        pipe: usize,
        descriptor: usize,
        active: Arc<PipeWorkers>,
    }

    impl Drop for PipeLease {
        fn drop(&mut self) {
            cleanup_pipe(self.pipe as HANDLE, self.descriptor as *mut _);
            self.active.release();
        }
    }

    fn has_capacity(active: usize) -> bool {
        active < MAX_PIPE_INSTANCES as usize
    }

    pub fn serve_loop(
        stop: Arc<AtomicBool>,
        handler: Arc<ServiceRequestHandler>,
    ) -> Result<(), String> {
        use windows_sys::Win32::Foundation::{ERROR_BROKEN_PIPE, ERROR_NO_DATA};
        let active = Arc::new(PipeWorkers::default());
        let result = (|| {
            while active.wait_for_capacity(&stop) {
                let Some((pipe, security_descriptor)) = create_server_pipe()? else {
                    thread::sleep(std::time::Duration::from_millis(20));
                    continue;
                };
                *active.active.lock().unwrap_or_else(|e| e.into_inner()) += 1;
                let lease = PipeLease {
                    pipe: pipe as usize,
                    descriptor: security_descriptor as usize,
                    active: active.clone(),
                };
                let connected = pipe_deadline::invoke(None, Some(&stop), || unsafe {
                    ConnectNamedPipe(pipe, ptr::null_mut())
                });
                if stop.load(Ordering::Acquire) {
                    break;
                }
                if let (0, error) = connected.map_err(|error| error.to_string())? {
                    match error {
                        ERROR_PIPE_CONNECTED => {}
                        ERROR_NO_DATA | ERROR_BROKEN_PIPE => continue,
                        _ => return Err(format!("index_service_pipe_connect_failed: {error}")),
                    }
                }
                let stop_for_connection = stop.clone();
                let handler = handler.clone();
                if thread::Builder::new()
                    .spawn(move || {
                        let _ = handle_connected_pipe(
                            lease.pipe as HANDLE,
                            stop_for_connection,
                            handler,
                        );
                        drop(lease);
                    })
                    .is_err()
                {
                    // Failed spawning drops the closure and returns its lease.
                    thread::sleep(std::time::Duration::from_millis(100));
                }
            }
            Ok(())
        })();
        stop.store(true, Ordering::Release);
        pipe_deadline::notify_stop();
        active.drain();
        result
    }

    #[test]
    fn drain_requires_release_of_every_worker_lease() {
        let workers = Arc::new(PipeWorkers::default());
        *workers.active.lock().unwrap() = 2;
        let waiter = workers.clone();
        let (send, recv) = std::sync::mpsc::channel();
        let thread = thread::spawn(move || {
            waiter.drain();
            send.send(()).unwrap();
        });
        workers.release();
        assert!(recv.try_recv().is_err());
        workers.release();
        recv.recv_timeout(std::time::Duration::from_secs(3))
            .unwrap();
        thread.join().unwrap();
    }

    #[test]
    fn interactive_pipe_access_excludes_instance_creation() {
        use windows_sys::Win32::Storage::FileSystem::FILE_CREATE_PIPE_INSTANCE;
        assert_eq!(CLIENT_ACCESS & FILE_CREATE_PIPE_INSTANCE, 0);
        assert_eq!(CLIENT_ACCESS & FILE_WRITE_DATA, FILE_WRITE_DATA);
    }

    #[test]
    fn service_stop_interrupts_only_the_registered_blocked_read() {
        use windows_sys::Win32::System::Pipes::CreatePipe;
        let mut read = ptr::null_mut();
        let mut write = ptr::null_mut();
        assert_ne!(
            unsafe { CreatePipe(&mut read, &mut write, ptr::null(), 0) },
            0
        );
        let reader = unsafe { OwnedHandle::from_raw_handle(read) };
        let writer = unsafe { OwnedHandle::from_raw_handle(write) };
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = stop.clone();
        let (entered, started) = std::sync::mpsc::channel();
        let (send, recv) = std::sync::mpsc::channel();
        let worker = thread::spawn(move || {
            let mut byte = 0u8;
            let mut count = 0u32;
            let result = pipe_deadline::invoke(None, Some(&worker_stop), || {
                entered.send(()).unwrap();
                unsafe {
                    ReadFile(
                        reader.as_raw_handle(),
                        &mut byte,
                        1,
                        &mut count,
                        ptr::null_mut(),
                    )
                }
            });
            send.send(result).unwrap();
        });
        started
            .recv_timeout(std::time::Duration::from_secs(3))
            .unwrap();
        stop.store(true, Ordering::Release);
        pipe_deadline::notify_stop();
        let response = recv.recv_timeout(std::time::Duration::from_secs(3));
        drop(writer);
        worker.join().unwrap();
        assert_eq!(
            response.unwrap().unwrap(),
            (0, windows_sys::Win32::Foundation::ERROR_OPERATION_ABORTED)
        );
    }

    #[test]
    fn untrusted_pipe_wait_releases_on_stop_timeout_or_disconnect() {
        use windows_sys::Win32::System::Pipes::CreatePipe;
        let mut read = ptr::null_mut();
        let mut write = ptr::null_mut();
        assert_ne!(
            unsafe { CreatePipe(&mut read, &mut write, ptr::null(), 0) },
            0
        );
        let reader = unsafe { OwnedHandle::from_raw_handle(read) };
        let writer = unsafe { OwnedHandle::from_raw_handle(write) };
        let stop = AtomicBool::new(false);
        assert_eq!(
            wait_for_request(
                reader.as_raw_handle(),
                &stop,
                std::time::Duration::from_millis(10)
            ),
            Err("index_service_request_timeout".to_string())
        );
        write_frame(writer.as_raw_handle(), None, &"ready").unwrap();
        stop.store(true, Ordering::Release);
        assert!(wait_for_request(
            reader.as_raw_handle(),
            &stop,
            std::time::Duration::from_secs(1)
        )
        .is_err());
        stop.store(false, Ordering::Release);
        wait_for_request(
            reader.as_raw_handle(),
            &stop,
            std::time::Duration::from_secs(1),
        )
        .unwrap();
        read_frame(reader.as_raw_handle(), None).unwrap();
        drop(writer);
        assert_eq!(
            wait_for_request(
                reader.as_raw_handle(),
                &stop,
                std::time::Duration::from_secs(1)
            ),
            Err("index_service_client_disconnected".to_string())
        );
    }

    #[test]
    fn only_create_instances_with_capacity_for_the_listener() {
        let max = MAX_PIPE_INSTANCES as usize;
        assert!(has_capacity(max - 1));
        assert!(!has_capacity(max));
        assert!(!has_capacity(max + 1));
    }

    fn verify_server(pipe: HANDLE) -> Result<(), String> {
        let mut server_pid = 0;
        if unsafe { GetNamedPipeServerProcessId(pipe, &mut server_pid) } == 0 || server_pid == 0 {
            return Err("index_service_server_identity_unavailable".into());
        }
        // A pipe name alone does not establish which service owns it. Do
        // this before sending even the first request or any lookup reply.
        let status = super::super::service_host::query_service_status()?;
        if !status.installed || status.state != "running" || status.process_id != server_pid {
            return Err("index_service_server_identity_mismatch".into());
        }
        Ok(())
    }

    fn connect() -> Result<IndexServiceClient, String> {
        let pipe_name = super::super::volumes::to_wide(INDEX_SERVICE_PIPE);
        let waited = unsafe { WaitNamedPipeW(pipe_name.as_ptr(), PIPE_CONNECT_TIMEOUT_MS) };
        if waited == 0 {
            let error = unsafe { GetLastError() };
            if error != ERROR_PIPE_BUSY {
                return Err(format!("index_service_pipe_wait_failed: {error}"));
            }
            return Err("index_service_pipe_busy".to_string());
        }
        let pipe = unsafe {
            CreateFileW(
                pipe_name.as_ptr(),
                CLIENT_ACCESS,
                0,
                ptr::null(),
                OPEN_EXISTING,
                0,
                ptr::null_mut(),
            )
        };
        if pipe == INVALID_HANDLE_VALUE {
            return Err(format!("index_service_pipe_open_failed: {}", unsafe {
                GetLastError()
            }));
        }
        let client = IndexServiceClient { pipe };
        verify_server(pipe)?;
        let mode = PIPE_READMODE_MESSAGE;
        if unsafe { SetNamedPipeHandleState(pipe, &mode, ptr::null(), ptr::null()) } == 0 {
            let error = unsafe { GetLastError() };
            return Err(format!("index_service_pipe_mode_failed: {error}"));
        }
        Ok(client)
    }

    // A connected client which never sends its request cannot reserve
    // one of the four service slots indefinitely. No response or flush
    // is attempted on this untrusted, pre-request connection.
    fn wait_for_request(
        pipe: HANDLE,
        stop: &AtomicBool,
        timeout: std::time::Duration,
    ) -> Result<(), String> {
        let started = std::time::Instant::now();
        while !stop.load(Ordering::Acquire) && started.elapsed() < timeout {
            let mut available = 0;
            if unsafe {
                PeekNamedPipe(
                    pipe,
                    ptr::null_mut(),
                    0,
                    ptr::null_mut(),
                    &mut available,
                    ptr::null_mut(),
                )
            } == 0
            {
                return Err("index_service_client_disconnected".into());
            }
            if available != 0 {
                return Ok(());
            }
            thread::sleep(std::time::Duration::from_millis(5));
        }
        Err("index_service_request_timeout".into())
    }

    fn handle_connected_pipe(
        pipe: HANDLE,
        stop: Arc<AtomicBool>,
        handler: Arc<ServiceRequestHandler>,
    ) -> Result<(), String> {
        wait_for_request(
            pipe,
            &stop,
            std::time::Duration::from_millis(u64::from(PIPE_CONNECT_TIMEOUT_MS)),
        )?;
        let bytes = read_frame(pipe, Some(&stop))?;
        // Reject failed authentication without issuing a blocking flush to
        // a peer which never intends to consume a reply.
        let (client, identity) = validate_pipe_client(pipe)?;
        let mut request_id = "unknown".to_string();
        let result = (|| {
            let request: IndexServiceRequest = serde_json::from_slice(&bytes)
                .map_err(|error| format!("index_service_invalid_request: {error}"))?;
            validate_request(&request)?;
            request_id = request.request_id.clone();
            let mut connection = IndexServiceServerConnection {
                pipe,
                stop: Some(stop.clone()),
                request_id: request_id.clone(),
                client,
                identity,
                previous: None,
            };
            handler(request, &mut connection)
        })();
        if result.is_err() && !stop.load(Ordering::Acquire) {
            let response = IndexServiceResponse {
                protocol_version: super::IPC_PROTOCOL_VERSION,
                request_id,
                ok: false,
                error_code: Some("index_service_request_failed".to_string()),
                message: None,
                status: None,
            };
            let _ = write_frame(pipe, Some(&stop), &IndexServiceFrame::Response { response });
        }
        let flush = pipe_deadline::invoke(
            Some(pipe_deadline::flush_deadline()),
            Some(&stop),
            || unsafe { FlushFileBuffers(pipe) },
        )
        .map(|_| ())
        .map_err(|error| error.to_string());
        result.and(flush)
    }

    fn accept_and_handle(
        pipe: HANDLE,
        security_descriptor: *mut core::ffi::c_void,
        handler: impl FnOnce(
            IndexServiceRequest,
            &mut IndexServiceServerConnection,
        ) -> Result<(), String>,
    ) -> Result<(), String> {
        let connection_result = unsafe { ConnectNamedPipe(pipe, ptr::null_mut()) };
        if connection_result == 0 && unsafe { GetLastError() } != ERROR_PIPE_CONNECTED {
            cleanup_pipe(pipe, security_descriptor);
            return Err(format!("index_service_pipe_connect_failed: {}", unsafe {
                GetLastError()
            }));
        }
        let result = (|| {
            let bytes = read_frame(pipe, None)?;
            let (client, identity) = validate_pipe_client(pipe)?;
            let request: IndexServiceRequest = serde_json::from_slice(&bytes)
                .map_err(|error| format!("index_service_invalid_request: {error}"))?;
            validate_request(&request)?;
            let request_id = request.request_id.clone();
            let mut connection = IndexServiceServerConnection {
                pipe,
                stop: None,
                request_id,
                client,
                identity,
                previous: None,
            };
            handler(request, &mut connection)
        })();
        let flush = pipe_deadline::invoke(Some(pipe_deadline::flush_deadline()), None, || unsafe {
            FlushFileBuffers(pipe)
        })
        .map(|_| ())
        .map_err(|error| error.to_string());
        cleanup_pipe(pipe, security_descriptor);
        result.and(flush)
    }

    fn validate_pipe_client(pipe: HANDLE) -> Result<(OwnedHandle, super::ClientIdentity), String> {
        if unsafe { ImpersonateNamedPipeClient(pipe) } == 0 {
            return Err(format!(
                "index_service_client_impersonation_failed: {}",
                unsafe { GetLastError() }
            ));
        }
        let mut token = ptr::null_mut();
        // Pin the token from the request frame. Subsequent lookup replies
        // must never switch the identity used for disclosure checks.
        let opened = unsafe {
            OpenThreadToken(
                GetCurrentThread(),
                TOKEN_QUERY | TOKEN_IMPERSONATE,
                1,
                &mut token,
            )
        };
        let error = unsafe { GetLastError() };
        if unsafe { RevertToSelf() } == 0 {
            std::process::abort();
        }
        if opened == 0 || token.is_null() {
            return Err(format!("index_service_client_token_failed: {error}"));
        }
        let token = unsafe { OwnedHandle::from_raw_handle(token) };

        let mut session_id = 0u32;
        if unsafe { GetNamedPipeClientSessionId(pipe, &mut session_id) } == 0 {
            return Err(format!("index_service_client_session_failed: {}", unsafe {
                GetLastError()
            }));
        }
        if session_id == 0 {
            return Err("index_service_client_not_interactive".to_string());
        }

        let mut token_session = 0u32;
        let mut size = 0;
        if unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                TokenSessionId,
                (&mut token_session as *mut u32).cast(),
                std::mem::size_of::<u32>() as u32,
                &mut size,
            )
        } == 0
            || token_session != session_id
        {
            return Err("index_service_client_token_session_mismatch".into());
        }
        let mut process_id = 0u32;
        if unsafe { GetNamedPipeClientProcessId(pipe, &mut process_id) } == 0 || process_id == 0 {
            return Err(format!("index_service_client_process_failed: {}", unsafe {
                GetLastError()
            }));
        }
        let client_path = process_image_path(process_id)?;
        let current_path = std::env::current_exe()
            .map_err(|error| format!("index_service_current_exe_failed: {error}"))?;
        if normalize_windows_path(&client_path) != normalize_windows_path(&current_path) {
            return Err("index_service_client_executable_mismatch".to_string());
        }
        Ok((
            token,
            super::ClientIdentity {
                session: session_id,
                process: process_id,
            },
        ))
    }

    fn process_image_path(process_id: u32) -> Result<PathBuf, String> {
        let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process_id) };
        if process.is_null() {
            return Err(format!(
                "index_service_client_process_open_failed: {}",
                unsafe { GetLastError() }
            ));
        }
        let mut buffer = vec![0u16; 32_768];
        let mut size = buffer.len() as u32;
        let ok = unsafe { QueryFullProcessImageNameW(process, 0, buffer.as_mut_ptr(), &mut size) };
        let error = if ok == 0 {
            Some(unsafe { GetLastError() })
        } else {
            None
        };
        unsafe { CloseHandle(process) };
        if let Some(error) = error {
            return Err(format!("index_service_client_image_failed: {error}"));
        }
        buffer.truncate(size as usize);
        Ok(PathBuf::from(String::from_utf16_lossy(&buffer)))
    }

    fn normalize_windows_path(path: &std::path::Path) -> String {
        path.to_string_lossy()
            .replace('/', "\\")
            .trim_start_matches(r"\\?\")
            .to_ascii_lowercase()
    }

    fn create_server_pipe() -> Result<Option<(HANDLE, *mut core::ffi::c_void)>, String> {
        let name = super::super::volumes::to_wide(INDEX_SERVICE_PIPE);
        let sddl = super::super::volumes::to_wide(&format!(
            "D:P(A;;GA;;;SY)(A;;0x{CLIENT_ACCESS:08x};;;BA)(A;;0x{CLIENT_ACCESS:08x};;;IU)"
        ));
        let mut descriptor = ptr::null_mut();
        let mut descriptor_size = 0u32;
        let descriptor_ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                &mut descriptor_size,
            )
        } != 0;
        if !descriptor_ok {
            return Err(format!(
                "index_service_security_descriptor_failed: {}",
                unsafe { GetLastError() }
            ));
        }
        let attributes = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let pipe = unsafe {
            CreateNamedPipeW(
                name.as_ptr(),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                MAX_PIPE_INSTANCES,
                PIPE_BUFFER_BYTES,
                PIPE_BUFFER_BYTES,
                1000,
                &attributes,
            )
        };
        if pipe == INVALID_HANDLE_VALUE {
            let error = unsafe { GetLastError() };
            unsafe { LocalFree(descriptor) };
            if error == ERROR_PIPE_BUSY {
                return Ok(None);
            }
            return Err(format!("index_service_pipe_create_failed: {error}"));
        }
        Ok(Some((pipe, descriptor)))
    }

    fn cleanup_pipe(pipe: HANDLE, security_descriptor: *mut core::ffi::c_void) {
        unsafe {
            DisconnectNamedPipe(pipe);
            CloseHandle(pipe);
            if !security_descriptor.is_null() {
                LocalFree(security_descriptor);
            }
        }
    }

    fn write_frame<T: serde::Serialize>(
        pipe: HANDLE,
        stop: Option<&Arc<AtomicBool>>,
        value: &T,
    ) -> Result<(), String> {
        write_frame_typed(pipe, stop, value).map_err(|error| error.to_string())
    }

    fn encode_frame<T: serde::Serialize>(
        value: &T,
    ) -> Result<Vec<u8>, super::IndexServiceCallError> {
        let mut frame = serde_json::to_vec(value).map_err(|error| {
            super::IndexServiceCallError::Protocol(format!("index_service_encode_failed: {error}"))
        })?;
        frame.push(b'\n');
        Ok(frame)
    }

    fn send_projected_event(
        request_id: &str,
        event: IndexServiceEvent,
        send: &mut impl FnMut(&[u8]) -> Result<(), super::IndexServiceCallError>,
    ) -> Result<(), super::IndexServiceCallError> {
        let event = IndexServiceFrame::Event {
            request_id: request_id.into(),
            event,
        };
        let frame = encode_frame(&event)?;
        if frame.len() <= MAX_FRAME_BYTES {
            return send(&frame);
        }
        drop(frame);
        if let IndexServiceFrame::Event {
            event: IndexServiceEvent::Entries { mut entries },
            ..
        } = event
        {
            if entries.len() > 1 {
                let tail = entries.split_off(entries.len() / 2);
                send_projected_event(request_id, IndexServiceEvent::Entries { entries }, send)?;
                return send_projected_event(
                    request_id,
                    IndexServiceEvent::Entries { entries: tail },
                    send,
                );
            }
        }
        Err(super::IndexServiceCallError::Protocol(
            "index_service_frame_too_large".into(),
        ))
    }

    fn write_frame_typed<T: serde::Serialize>(
        pipe: HANDLE,
        stop: Option<&Arc<AtomicBool>>,
        value: &T,
    ) -> Result<(), super::IndexServiceCallError> {
        write_encoded_frame(pipe, stop, &encode_frame(value)?)
    }

    fn write_encoded_frame(
        pipe: HANDLE,
        stop: Option<&Arc<AtomicBool>>,
        frame: &[u8],
    ) -> Result<(), super::IndexServiceCallError> {
        if frame.is_empty() || frame.len() > MAX_FRAME_BYTES {
            return Err(super::IndexServiceCallError::Protocol(
                "index_service_frame_too_large".into(),
            ));
        }
        let mut written = 0u32;
        let (ok, error) =
            pipe_deadline::invoke(Some(pipe_deadline::frame_deadline()), stop, || unsafe {
                WriteFile(
                    pipe,
                    frame.as_ptr(),
                    frame.len() as u32,
                    &mut written,
                    ptr::null_mut(),
                )
            })?;
        if ok == 0 || written as usize != frame.len() {
            return Err(super::IndexServiceCallError::UnknownOutcome(format!(
                "index_service_pipe_write_failed: {}",
                error
            )));
        }
        Ok(())
    }

    #[test]
    fn projected_unicode_entries_split_by_encoded_bytes_before_the_checkpoint() {
        use crate::global_index::models::GlobalEntryInput;
        let row = |i| {
            let mut row = GlobalEntryInput::from_path("v", std::path::Path::new("test"), "mft");
            row.name = format!("{i}.txt");
            row.path = format!("C:\\{}{}", "资料庫\\💿\\".repeat(1400), row.name);
            row
        };
        let mut received = vec![];
        let mut frames = 0usize;
        let mut done = false;
        let mut send = |bytes: &[u8]| {
            assert!(bytes.len() <= MAX_FRAME_BYTES);
            assert_eq!(bytes.last(), Some(&b'\n'));
            assert!(!done);
            frames += 1;
            let IndexServiceFrame::Event { request_id, event } =
                serde_json::from_slice(bytes).unwrap()
            else {
                panic!()
            };
            assert_eq!(request_id, "request");
            match event {
                IndexServiceEvent::Entries { entries } => {
                    received.extend(entries.into_iter().map(|row| row.name))
                }
                IndexServiceEvent::Checkpoint { .. } => done = true,
                _ => panic!(),
            }
            Ok(())
        };
        send_projected_event(
            "request",
            IndexServiceEvent::Entries {
                entries: (0..64).map(row).collect(),
            },
            &mut send,
        )
        .unwrap();
        send_projected_event(
            "request",
            IndexServiceEvent::Checkpoint {
                volume_id: "v".into(),
                journal_id: None,
                journal_cursor: None,
            },
            &mut send,
        )
        .unwrap();
        assert!(done && frames > 2);
        assert_eq!(
            received,
            (0..64).map(|i| format!("{i}.txt")).collect::<Vec<_>>()
        );
        let mut huge = row(0);
        huge.path = "x".repeat(MAX_FRAME_BYTES);
        assert!(send_projected_event(
            "request",
            IndexServiceEvent::Entries {
                entries: vec![huge]
            },
            &mut |_| panic!()
        )
        .is_err());
    }

    fn read_frame(pipe: HANDLE, stop: Option<&Arc<AtomicBool>>) -> Result<Vec<u8>, String> {
        read_frame_typed(pipe, stop).map_err(|error| error.to_string())
    }

    fn read_frame_typed(
        pipe: HANDLE,
        stop: Option<&Arc<AtomicBool>>,
    ) -> Result<Vec<u8>, super::IndexServiceCallError> {
        let deadline = pipe_deadline::frame_deadline();
        let mut frame = Vec::with_capacity(PIPE_BUFFER_BYTES as usize);
        loop {
            if frame.len() >= MAX_FRAME_BYTES {
                return Err(super::IndexServiceCallError::Protocol(
                    "index_service_invalid_frame_size".into(),
                ));
            }
            let remaining = MAX_FRAME_BYTES - frame.len();
            let chunk_len = remaining.min(PIPE_BUFFER_BYTES as usize);
            let start = frame.len();
            frame.resize(start + chunk_len, 0);
            let mut read = 0u32;
            let (ok, error) = pipe_deadline::invoke(Some(deadline), stop, || unsafe {
                ReadFile(
                    pipe,
                    frame[start..].as_mut_ptr(),
                    chunk_len as u32,
                    &mut read,
                    ptr::null_mut(),
                )
            })?;
            frame.truncate(start + read as usize);
            if ok != 0 {
                break;
            }
            if error != ERROR_MORE_DATA {
                return Err(super::IndexServiceCallError::UnknownOutcome(format!(
                    "index_service_pipe_read_failed: {error}"
                )));
            }
        }
        if frame.last() == Some(&b'\n') {
            frame.pop();
        }
        if frame.is_empty() || frame.len() > MAX_FRAME_BYTES {
            return Err(super::IndexServiceCallError::Protocol(
                "index_service_invalid_frame_size".into(),
            ));
        }
        Ok(frame)
    }
}

#[cfg(windows)]
pub(crate) use named_pipe::call_admitted as call_index_service_admitted;

#[cfg(windows)]
pub use named_pipe::{
    call as call_index_service, call_stream as call_index_service_stream,
    serve_loop as serve_index_service_loop, serve_once as serve_index_service_once,
    IndexServiceClient, IndexServiceServerConnection, ServiceRequestHandler,
};

#[cfg(test)]
#[path = "service_p1_tests.rs"]
pub(crate) mod p1_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pause_operation_id_is_only_valid_on_a_bounded_pause_request() {
        let mut request = IndexServiceRequest::pause_operation("operation-1");
        validate_request(&request).unwrap();
        let bytes = serde_json::to_vec(&request).unwrap();
        assert_eq!(
            serde_json::from_slice::<IndexServiceRequest>(&bytes).unwrap(),
            request
        );
        request.command = IndexServiceCommand::Status;
        assert!(validate_request(&request).is_err());
        for target in [" ".to_owned(), "x".repeat(129)] {
            assert!(validate_request(&IndexServiceRequest::pause_operation(&target)).is_err());
        }
    }

    #[test]
    fn rejects_unknown_protocol_and_shutdown_over_ipc() {
        let request = IndexServiceRequest {
            protocol_version: IPC_PROTOCOL_VERSION + 1,
            request_id: "request".to_string(),
            pause_operation_id: None,
            command: IndexServiceCommand::Status,
            source: None,
            filename_first_enabled: false,
        };
        assert_eq!(
            validate_request(&request),
            Err("unsupported_index_service_protocol".to_string())
        );

        let shutdown = IndexServiceRequest::new(IndexServiceCommand::Shutdown, None);
        assert_eq!(
            validate_request(&shutdown),
            Err("index_service_shutdown_via_scm_only".to_string())
        );
    }

    #[test]
    fn v3_installed_service_request_cannot_reach_an_unapproved_source() {
        let mut unapproved = crate::global_index::tests::test_volume();
        unapproved.enabled = false;
        unapproved.scope_authorization_state = "not_authorized".into();
        let legacy_request = IndexServiceRequest {
            protocol_version: 3,
            request_id: "legacy-v3-index".into(),
            pause_operation_id: None,
            command: IndexServiceCommand::StartInitialIndex {
                source_id: unapproved.id.clone(),
            },
            source: Some(unapproved.clone()),
            filename_first_enabled: false,
        };
        assert_eq!(
            validate_request(&legacy_request),
            Err("unsupported_index_service_protocol".to_string()),
            "protocol rejection must happen before an old request can enter the v7 service"
        );

        let current_request = IndexServiceRequest {
            protocol_version: IPC_PROTOCOL_VERSION,
            ..legacy_request
        };
        // The service-host authorization test exercises the next boundary:
        // after a structurally valid v7 envelope, it rejects this source
        // before provider discovery or index work.
        validate_request(&current_request)
            .expect("v7 validates the envelope before runtime authorization");
    }

    #[test]
    fn index_commands_require_a_bounded_source_snapshot() {
        let request = IndexServiceRequest::new(
            IndexServiceCommand::Rebuild {
                source_id: "volume".to_string(),
            },
            None,
        );
        assert_eq!(
            validate_request(&request),
            Err("index_service_source_snapshot_required".to_string())
        );
    }

    #[test]
    fn v7_service_protocol_and_event_frame_shape_remain_stable() {
        assert_eq!(IPC_PROTOCOL_VERSION, 7);
        assert_eq!(INDEX_SERVICE_PIPE, r"\\.\pipe\Fylura.GlobalIndex.v7");

        let request = IndexServiceRequest {
            protocol_version: IPC_PROTOCOL_VERSION,
            request_id: "request-1".to_string(),
            pause_operation_id: None,
            command: IndexServiceCommand::Status,
            source: None,
            filename_first_enabled: false,
        };
        assert_eq!(
            serde_json::to_value(request).expect("serialize v7 request"),
            serde_json::json!({
                "protocol_version": 7,
                "request_id": "request-1",
                "command": "status",
                "source": null,
                "filename_first_enabled": false,
            })
        );

        let frame = IndexServiceFrame::Event {
            request_id: "request-1".to_string(),
            event: IndexServiceEvent::Checkpoint {
                volume_id: "volume-1".to_string(),
                journal_id: Some("journal-1".to_string()),
                journal_cursor: Some("cursor-1".to_string()),
            },
        };
        assert_eq!(
            serde_json::to_value(frame).expect("serialize v3 event frame"),
            serde_json::json!({
                "kind": "event",
                "request_id": "request-1",
                "event": {
                    "event": "checkpoint",
                    "volume_id": "volume-1",
                    "journal_id": "journal-1",
                    "journal_cursor": "cursor-1",
                },
            })
        );
    }
}
