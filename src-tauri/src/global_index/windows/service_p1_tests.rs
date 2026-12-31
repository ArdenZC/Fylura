//! Deterministic tests of the production client exchange and admission validator.
use super::*;
use crate::global_index::coordinator::{
    DirectoryReconciliation, GlobalIndexError, GlobalIndexSink,
};
use crate::global_index::models::*;
use std::collections::VecDeque;

pub(crate) fn source() -> GlobalVolume {
    serde_json::from_value(serde_json::json!({
        "id":"v", "platform":"windows", "stableVolumeId":"native-v", "displayName":"test", "mountPath":"Z:\\",
        "filesystemType":"NTFS", "driveKind":"fixed", "enabled":true, "scopeAuthorizationState":"authorized", "provider":PROVIDER_WINDOWS_MFT_USN,
        "indexStatus":INDEX_STATUS_READY, "lastError":null, "journalId":null, "journalCursor":null,
        "lastFullIndexAt":null, "lastIncrementalSyncAt":null, "entryCount":0, "createdAt":0, "updatedAt":0
    })).unwrap()
}
pub(crate) fn owned_entry() -> GlobalEntry {
    serde_json::from_value(serde_json::json!({
        "id":"owned-id", "volumeId":"v", "platformFileId":"f", "parentPlatformFileId":"p", "name":"name", "nameNormalized":"name",
        "path":"Z:\\name", "pathNormalized":"z:/name", "extension":"", "isDirectory":false, "size":0, "createdAtFs":null, "modifiedAtFs":null,
        "fileAttributes":0, "isHidden":false, "isSystem":false, "isStale":false, "sourceProvider":PROVIDER_WINDOWS_MFT_USN, "lastSeenAt":0
    })).unwrap()
}
fn request(full: bool) -> IndexServiceRequest {
    IndexServiceRequest::new(
        if full {
            IndexServiceCommand::Rebuild {
                source_id: "v".into(),
            }
        } else {
            IndexServiceCommand::ResumeIncrementalSync {
                source_id: "v".into(),
            }
        },
        Some(source()),
    )
}
pub(super) fn response(request: &IndexServiceRequest, code: Option<&str>) -> IndexServiceResponse {
    IndexServiceResponse {
        protocol_version: super::IPC_PROTOCOL_VERSION,
        request_id: request.request_id.clone(),
        ok: code.is_none(),
        error_code: code.map(str::to_string),
        message: None,
        status: None,
    }
}

fn entry_input(index: usize, path: String) -> GlobalEntryInput {
    GlobalEntryInput {
        volume_id: "v".into(),
        platform_file_id: format!("file-{index}"),
        parent_platform_file_id: "parent".into(),
        name: format!("name-{index}.txt"),
        path,
        extension: "txt".into(),
        is_directory: false,
        size: 1,
        created_at_fs: None,
        modified_at_fs: None,
        file_attributes: 0,
        is_hidden: false,
        is_system: false,
        source_provider: PROVIDER_WINDOWS_MFT_USN.into(),
        last_seen_at: 1,
    }
}

#[test]
fn incremental_interleaved_lookups_preserve_batches_and_dependent_reads() {
    let mut batcher = IndexServiceEntryBatcher::for_request(&request(false));
    let mut writes = Vec::new();
    let mut collect = |event| -> Result<(), ()> {
        match event {
            IndexServiceEvent::Entries { entries } => writes.push(entries.len()),
            IndexServiceEvent::FindEntryById { lookup_id, .. } if lookup_id == "same" => {
                assert_eq!(writes, [300]);
            }
            IndexServiceEvent::ResolveParentPath { lookup_id, .. } if lookup_id == "new-parent" => {
                assert_eq!(writes, [300, 1]);
            }
            _ => {}
        }
        Ok(())
    };
    let lookup = |id: String, tag: &str| IndexServiceEvent::FindEntryById {
        lookup_id: tag.into(),
        volume_id: "v".into(),
        entry_id: id,
    };
    let parent = |id: &str, tag: &str| IndexServiceEvent::ResolveParentPath {
        lookup_id: tag.into(),
        volume_id: "v".into(),
        parent_platform_file_id: id.into(),
    };
    for i in 0..300 {
        let entry = entry_input(i, format!(r"Z:\name-{i}.txt"));
        batcher
            .dispatch(lookup(entry.entry_id(), "unrelated"), &mut collect)
            .unwrap();
        batcher
            .dispatch(parent("parent", "existing"), &mut collect)
            .unwrap();
        batcher
            .dispatch(
                IndexServiceEvent::Entries {
                    entries: vec![entry],
                },
                &mut collect,
            )
            .unwrap();
    }
    batcher
        .dispatch(
            lookup(entry_input(20, r"Z:\name-20.txt".into()).entry_id(), "same"),
            &mut collect,
        )
        .unwrap();
    let mut directory = entry_input(301, r"Z:\folder".into());
    directory.is_directory = true;
    batcher
        .dispatch(
            IndexServiceEvent::Entries {
                entries: vec![directory],
            },
            &mut collect,
        )
        .unwrap();
    batcher
        .dispatch(parent("file-301", "new-parent"), &mut collect)
        .unwrap();
    batcher
        .dispatch(
            IndexServiceEvent::Entries {
                entries: vec![entry_input(302, "child".into())],
            },
            &mut collect,
        )
        .unwrap();
    batcher.dispatch(checkpoint(), &mut collect).unwrap();
    assert_eq!(writes, [300, 1, 1]);
}

#[test]
fn adjacent_entry_events_are_coalesced_and_flushed_at_ordered_boundaries() {
    let mut batcher = IndexServiceEntryBatcher::default();
    let observed = std::cell::RefCell::new(Vec::new());
    let mut collect = |event| {
        observed.borrow_mut().push(match event {
            IndexServiceEvent::Entries { entries } => entries.len(),
            IndexServiceEvent::Checkpoint { .. } => 0,
            other => panic!("unexpected batched event: {other:?}"),
        });
        Ok::<_, ()>(())
    };

    for start in (0..512).step_by(64) {
        batcher
            .dispatch(
                IndexServiceEvent::Entries {
                    entries: (start..start + 64)
                        .map(|index| entry_input(index, format!("Z:\\{index}.txt")))
                        .collect(),
                },
                &mut collect,
            )
            .unwrap();
    }
    assert_eq!(observed.borrow().as_slice(), &[512]);

    batcher
        .dispatch(
            IndexServiceEvent::Entries {
                entries: (512..515)
                    .map(|index| entry_input(index, format!("Z:\\{index}.txt")))
                    .collect(),
            },
            &mut collect,
        )
        .unwrap();
    batcher
        .dispatch(
            IndexServiceEvent::Checkpoint {
                volume_id: "v".into(),
                journal_id: Some("7".into()),
                journal_cursor: Some("42".into()),
            },
            &mut collect,
        )
        .unwrap();
    assert_eq!(
        observed.borrow().as_slice(),
        &[512, 3, 0],
        "entries flush before checkpoint"
    );

    batcher
        .dispatch(
            IndexServiceEvent::Entries {
                entries: vec![entry_input(515, format!("Z:\\{}", "x".repeat(600 * 1024)))],
            },
            &mut collect,
        )
        .unwrap();
    assert_eq!(
        observed.borrow().as_slice(),
        &[512, 3, 0, 1],
        "byte cap flushes a large entry"
    );
    batcher.flush(&mut collect).unwrap();
    assert_eq!(observed.borrow().as_slice(), &[512, 3, 0, 1]);
}

fn marker() -> IndexServiceEvent {
    IndexServiceEvent::Sources {
        sources: vec![source()],
    }
}
fn provider() -> IndexServiceEvent {
    IndexServiceEvent::SourceProvider {
        volume_id: "v".into(),
        provider: PROVIDER_WINDOWS_MFT_USN.into(),
    }
}
fn stale() -> IndexServiceEvent {
    IndexServiceEvent::VolumeEntriesStale {
        volume_id: "v".into(),
    }
}
fn checkpoint() -> IndexServiceEvent {
    IndexServiceEvent::Checkpoint {
        volume_id: "v".into(),
        journal_id: Some("7".into()),
        journal_cursor: Some("42".into()),
    }
}
fn event_frame(request: &IndexServiceRequest, event: IndexServiceEvent) -> IndexServiceFrame {
    IndexServiceFrame::Event {
        request_id: request.request_id.clone(),
        event,
    }
}
#[derive(Default)]
pub(crate) struct Sink {
    pub(crate) writes: usize,
    pub(crate) provider_writes: usize,
    pub(crate) volume_stale_writes: usize,
    pub(crate) batch_writes: usize,
    fail: Option<GlobalIndexError>,
    lookup: Option<GlobalEntry>,
    pub(crate) renamed: Option<GlobalEntry>,
    pub(crate) reconciled: usize,
    pub(crate) pending_pages: usize,
    pub(crate) parents: std::collections::HashMap<String, String>,
}
impl Sink {
    pub(crate) fn set_lookup(&mut self, entry: GlobalEntry) {
        self.lookup = Some(entry);
    }
    fn write(&mut self) -> Result<(), GlobalIndexError> {
        if let Some(error) = self.fail.take() {
            return Err(error);
        }
        self.writes += 1;
        Ok(())
    }
}
impl GlobalIndexSink for Sink {
    fn reconcile_directory(
        &mut self,
        volume: &str,
        old: &str,
        new: &str,
    ) -> Result<DirectoryReconciliation, GlobalIndexError> {
        let accepted = self
            .lookup
            .as_ref()
            .is_some_and(|row| row.id == old && row.volume_id == volume)
            && self
                .renamed
                .as_ref()
                .is_some_and(|row| row.id == new && row.volume_id == volume);
        if !accepted {
            return Ok(DirectoryReconciliation::RebuildRequired);
        }
        if self.pending_pages != 0 {
            self.pending_pages -= 1;
            return Ok(DirectoryReconciliation::Pending);
        }
        self.reconciled += 1;
        Ok(DirectoryReconciliation::Applied)
    }
    fn write_batch(&mut self, entries: &[GlobalEntryInput]) -> Result<usize, GlobalIndexError> {
        self.write()?;
        self.batch_writes += 1;
        Ok(entries.len())
    }
    fn mark_entry_stale(&mut self, _: &str) -> Result<(), GlobalIndexError> {
        self.write()
    }
    fn checkpoint(
        &mut self,
        _: &str,
        _: Option<&str>,
        _: Option<&str>,
    ) -> Result<(), GlobalIndexError> {
        self.write()
    }
    fn set_source_state(
        &mut self,
        _: &str,
        _: &str,
        _: Option<&str>,
    ) -> Result<(), GlobalIndexError> {
        self.write()
    }
    fn set_source_provider(&mut self, _: &str, _: &str) -> Result<(), GlobalIndexError> {
        self.write()?;
        self.provider_writes += 1;
        Ok(())
    }
    fn resolve_parent_path(
        &mut self,
        _: &str,
        parent: &str,
    ) -> Result<Option<String>, GlobalIndexError> {
        Ok(self.parents.get(parent).cloned())
    }
    fn find_entry_by_id(&mut self, _id: &str) -> Result<Option<GlobalEntry>, GlobalIndexError> {
        Ok(self.lookup.clone())
    }
    fn find_entry_by_identity(
        &mut self,
        _: &str,
        _: &str,
        _: &str,
        name: &str,
    ) -> Result<Option<GlobalEntry>, GlobalIndexError> {
        if let Some(new) = self
            .renamed
            .as_ref()
            .filter(|pending| pending.name == name && self.batch_writes != 0)
        {
            return Ok(Some(new.clone()));
        }
        Ok(self.lookup.clone())
    }
    fn mark_volume_entries_stale(&mut self, _: &str) -> Result<(), GlobalIndexError> {
        self.write()?;
        self.volume_stale_writes += 1;
        Ok(())
    }
}
struct Io {
    frames: VecDeque<IndexServiceFrame>,
    sent: bool,
    replies: usize,
    send_failure: bool,
}
impl IndexServiceIo for Io {
    fn send_request(&mut self, _: &IndexServiceRequest) -> Result<(), IndexServiceCallError> {
        self.sent = true;
        if self.send_failure {
            Err(IndexServiceCallError::UnknownOutcome(
                "partial write".into(),
            ))
        } else {
            Ok(())
        }
    }
    fn read_frame(&mut self) -> Result<IndexServiceFrame, IndexServiceCallError> {
        self.frames
            .pop_front()
            .ok_or_else(|| IndexServiceCallError::UnknownOutcome("disconnect".into()))
    }
    fn send_lookup(&mut self, _: IndexServiceLookupResponse) -> Result<(), String> {
        self.replies += 1;
        Ok(())
    }
}
fn run(
    request: &IndexServiceRequest,
    events: Vec<IndexServiceEvent>,
    terminal: Option<IndexServiceResponse>,
    sink: &mut Sink,
) -> Result<IndexServiceResponse, IndexServiceCallError> {
    let mut frames: VecDeque<_> = events
        .into_iter()
        .map(|event| event_frame(request, event))
        .collect();
    if let Some(response) = terminal {
        frames.push_back(IndexServiceFrame::Response { response });
    }
    let mut io = Io {
        frames,
        sent: false,
        replies: 0,
        send_failure: false,
    };
    let mut admission = IndexServiceAdmission::new(request);
    let response = exchange(request, &mut io, |event| admission.apply(sink, event))?;
    admission.finish(&response)?;
    Ok(response)
}

#[test]
fn p1_exchange_coalesces_pipe_sized_entry_events_before_repository_writes() {
    let request = request(true);
    let mut events = vec![marker(), provider(), stale()];
    for start in (0..448).step_by(64) {
        events.push(IndexServiceEvent::Entries {
            entries: (start..start + 64)
                .map(|index| entry_input(index, format!("Z:\\{index}.txt")))
                .collect(),
        });
    }
    events.push(checkpoint());

    let mut sink = Sink::default();
    run(&request, events, Some(response(&request, None)), &mut sink)
        .expect("coalesced stream remains a valid full rebuild");
    assert_eq!(
        sink.batch_writes, 1,
        "entries flush once at the following checkpoint boundary"
    );
}

#[test]
fn p1_t01_busy_before_admission_has_zero_sink_writes() {
    let request = request(true);
    let mut sink = Sink::default();
    let response = run(
        &request,
        vec![],
        Some(response(&request, Some("index_service_busy"))),
        &mut sink,
    )
    .unwrap();
    assert!(matches!(
        super::super::service_errors::decode(&response),
        GlobalIndexError::ServiceBusy(_)
    ));
    assert_eq!(sink.writes, 0);
}
#[test]
fn p1_t02_wrong_response_or_event_identity_and_version_are_rejected_before_callback() {
    let request = request(true);
    let mut previous = request.clone();
    previous.protocol_version = 5;
    assert_eq!(
        super::validate_request(&previous),
        Err("unsupported_index_service_protocol".to_string())
    );
    for frame in [
        IndexServiceFrame::Response {
            response: IndexServiceResponse {
                protocol_version: 5,
                ..response(&request, None)
            },
        },
        IndexServiceFrame::Response {
            response: IndexServiceResponse {
                protocol_version: super::IPC_PROTOCOL_VERSION + 1,
                ..response(&request, None)
            },
        },
        IndexServiceFrame::Response {
            response: IndexServiceResponse {
                request_id: "old".into(),
                ..response(&request, None)
            },
        },
        IndexServiceFrame::Event {
            request_id: "old".into(),
            event: marker(),
        },
    ] {
        let mut io = Io {
            frames: VecDeque::from([frame]),
            sent: false,
            replies: 0,
            send_failure: false,
        };
        let mut callbacks = 0;
        assert!(matches!(
            exchange(&request, &mut io, |_| {
                callbacks += 1;
                Ok(None)
            }),
            Err(IndexServiceCallError::Protocol(_))
        ));
        assert_eq!(callbacks, 0);
    }
}
#[test]
fn p1_t03_foreign_events_and_unproven_legacy_stale_never_write() {
    let request = request(false);
    for event in [
        IndexServiceEvent::SourceState {
            volume_id: "foreign".into(),
            status: INDEX_STATUS_ERROR.into(),
            error: None,
        },
        IndexServiceEvent::VolumeEntriesStale {
            volume_id: "foreign".into(),
        },
        IndexServiceEvent::EntryStale {
            entry_id: "foreign-id".into(),
        },
    ] {
        let mut sink = Sink::default();
        let mut admission = IndexServiceAdmission::new(&request);
        admission.apply(&mut sink, marker()).unwrap();
        admission.apply(&mut sink, provider()).unwrap();
        let before = sink.writes;
        assert!(matches!(
            admission.apply(&mut sink, event),
            Err(IndexServiceCallError::Protocol(_))
        ));
        assert_eq!(before, sink.writes);
    }
}
#[test]
fn p1_t04_duplicate_missing_and_late_admission_are_rejected() {
    let request = request(true);
    for events in [
        vec![provider()],
        vec![marker(), marker()],
        vec![checkpoint()],
        vec![marker(), checkpoint()],
    ] {
        assert!(matches!(
            run(
                &request,
                events,
                Some(response(&request, None)),
                &mut Sink::default()
            ),
            Err(IndexServiceCallError::Protocol(_))
        ));
    }
}
#[test]
fn p1_t05_real_fault_states_and_error_codes_keep_distinct_identity() {
    let request = request(false);
    for (status, code) in [
        (
            INDEX_STATUS_PERMISSION_REQUIRED,
            "index_permission_required",
        ),
        (INDEX_STATUS_REBUILD_REQUIRED, "index_rebuild_required"),
        (INDEX_STATUS_ERROR, "index_provider_error"),
    ] {
        let mut sink = Sink::default();
        let response = run(
            &request,
            vec![
                marker(),
                provider(),
                IndexServiceEvent::SourceState {
                    volume_id: "v".into(),
                    status: status.into(),
                    error: Some("same message".into()),
                },
            ],
            Some(response(&request, Some(code))),
            &mut sink,
        )
        .unwrap();
        assert_eq!(
            super::super::service_errors::classify(&super::super::service_errors::decode(
                &response
            ))
            .1,
            status
        );
    }
}
#[test]
fn p1_t06_initial_and_rebuild_require_real_full_completion_boundaries() {
    for command in [
        IndexServiceCommand::StartInitialIndex {
            source_id: "v".into(),
        },
        IndexServiceCommand::Rebuild {
            source_id: "v".into(),
        },
    ] {
        let request = IndexServiceRequest::new(command, Some(source()));
        run(
            &request,
            vec![marker(), provider(), stale(), checkpoint()],
            Some(response(&request, None)),
            &mut Sink::default(),
        )
        .unwrap();
        assert!(matches!(
            run(
                &request,
                vec![marker(), provider(), checkpoint()],
                Some(response(&request, None)),
                &mut Sink::default()
            ),
            Err(IndexServiceCallError::Protocol(_))
        ));
    }
}
#[test]
fn p1_t07_empty_scan_needs_completion_not_entries_or_terminal_ok() {
    for full in [true, false] {
        let request = request(full);
        let mut events = vec![marker(), provider()];
        if full {
            events.push(stale());
        }
        events.push(checkpoint());
        run(
            &request,
            events,
            Some(response(&request, None)),
            &mut Sink::default(),
        )
        .unwrap();
        assert!(matches!(
            run(
                &request,
                vec![],
                Some(response(&request, None)),
                &mut Sink::default()
            ),
            Err(IndexServiceCallError::Protocol(_))
        ));
    }
}
#[test]
fn p1_t08_partial_stream_disconnect_is_transport_unknown_not_provider() {
    let request = request(true);
    let mut sink = Sink::default();
    let error = run(&request, vec![marker(), provider()], None, &mut sink).unwrap_err();
    assert!(matches!(
        error.into_global(),
        GlobalIndexError::ServiceOutcomeUnknown(_)
    ));
    assert_eq!(sink.writes, 1);
}
#[test]
fn p1_t09_actual_sqlite_busy_survives_client_sink_boundary() {
    struct Directory(std::path::PathBuf);
    impl Drop for Directory {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let path = std::env::temp_dir().join(format!("zen380-p1-client-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&path).unwrap();
    let directory = Directory(path);
    let writer = rusqlite::Connection::open(directory.0.join("test.sqlite")).unwrap();
    writer
        .execute_batch(
            "CREATE TABLE sample(id INTEGER); INSERT INTO sample VALUES(1); BEGIN IMMEDIATE;",
        )
        .unwrap();
    let contender = rusqlite::Connection::open(directory.0.join("test.sqlite")).unwrap();
    contender.busy_timeout(std::time::Duration::ZERO).unwrap();
    let error = contender.execute("UPDATE sample SET id=2", []).unwrap_err();
    assert!(matches!(&error,rusqlite::Error::SqliteFailure(code,_) if code.extended_code==5));
    let request = request(false);
    let mut sink = Sink {
        fail: Some(GlobalIndexError::Database(error.into())),
        ..Default::default()
    };
    let error = run(&request, vec![marker(), provider()], None, &mut sink)
        .unwrap_err()
        .into_global();
    assert!(
        matches!(error,GlobalIndexError::Database(crate::db::DbError::Sqlite(rusqlite::Error::SqliteFailure(code,_))) if code.extended_code==5)
    );
    writer.execute_batch("ROLLBACK").unwrap();
}
#[test]
fn directory_repair_is_bound_to_incremental_admission_and_two_proven_ids() {
    for full in [true, false] {
        let req = request(full);
        let mut sink = Sink::default();
        let event = IndexServiceEvent::ReconcileDirectory {
            lookup_id: lookup_key(&req.request_id, 1),
            volume_id: "v".into(),
            old_id: "old".into(),
            new_id: "new".into(),
        };
        assert!(matches!(
            run(&req, vec![marker(), provider(), event], None, &mut sink),
            Err(IndexServiceCallError::Protocol(_))
        ));
        assert_eq!(sink.batch_writes, 0);
        assert_eq!(sink.volume_stale_writes, 0);
    }
}

#[test]
fn reconcile_pending_is_not_a_completed_v7_response() {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "snake_case", tag = "response", deny_unknown_fields)]
    enum PreviousReply {
        Reconciled { lookup_id: String, applied: bool },
        ParentPath,
        Entry,
    }
    let pending = IndexServiceLookupResponse::ReconcilePending {
        lookup_id: "r1:3".into(),
    };
    let wire = serde_json::to_vec(&pending).unwrap();
    assert!(serde_json::from_slice::<PreviousReply>(&wire).is_err());
    assert_eq!(
        serde_json::from_slice::<IndexServiceLookupResponse>(&wire).unwrap(),
        pending
    );
    let done = IndexServiceLookupResponse::Reconciled {
        lookup_id: "r1:4".into(),
        applied: true,
    };
    assert!(matches!(
        serde_json::from_slice::<PreviousReply>(&serde_json::to_vec(&done).unwrap()),
        Ok(PreviousReply::Reconciled { lookup_id, applied: true }) if lookup_id == "r1:4"
    ));
}

#[test]
fn directory_repair_binds_all_pages_to_the_admitted_pair_and_blocks_early_checkpoint() {
    let req = request(false);
    let mut admission = IndexServiceAdmission::new(&req);
    let mut sink = Sink::default();
    let old = owned_entry();
    let mut new = old.clone();
    new.id = "new".into();
    sink.set_lookup(old.clone());
    sink.renamed = Some(new.clone());
    sink.pending_pages = 1;
    admission.apply(&mut sink, marker()).unwrap();
    admission.apply(&mut sink, provider()).unwrap();
    admission.remember_entry(old.id.clone());
    admission.remember_entry(new.id.clone());
    let page = |seq, destination: &str| IndexServiceEvent::ReconcileDirectory {
        lookup_id: lookup_key(&req.request_id, seq),
        volume_id: "v".into(),
        old_id: old.id.clone(),
        new_id: destination.into(),
    };
    assert!(matches!(
        admission.apply(&mut sink, page(1, "new")),
        Ok(Some(IndexServiceLookupResponse::ReconcilePending { .. }))
    ));
    assert!(admission.owned_entries.is_empty());
    for invalid in [checkpoint(), page(1, "new"), page(2, "foreign"), stale()] {
        assert!(matches!(
            admission.apply(&mut sink, invalid),
            Err(IndexServiceCallError::Protocol(_))
        ));
    }
    assert_eq!(sink.reconciled, 0);
    assert!(matches!(
        admission.apply(&mut sink, page(2, "new")),
        Ok(Some(IndexServiceLookupResponse::Reconciled {
            applied: true,
            ..
        }))
    ));
    assert!(admission.pending_directory.is_none());
    assert_eq!(sink.reconciled, 1);
    assert!(matches!(
        admission.apply(&mut sink, page(3, "new")),
        Err(IndexServiceCallError::Protocol(_))
    ));
    admission.apply(&mut sink, checkpoint()).unwrap();
}

#[test]
fn directory_repair_rejection_cannot_be_followed_by_successful_checkpoint() {
    let req = request(false);
    let mut admission = IndexServiceAdmission::new(&req);
    let mut sink = Sink::default();
    admission.apply(&mut sink, marker()).unwrap();
    admission.apply(&mut sink, provider()).unwrap();
    admission.remember_entry("old".into());
    admission.remember_entry("new".into());
    let page = IndexServiceEvent::ReconcileDirectory {
        lookup_id: lookup_key(&req.request_id, 1),
        volume_id: "v".into(),
        old_id: "old".into(),
        new_id: "new".into(),
    };
    assert!(matches!(
        admission.apply(&mut sink, page),
        Ok(Some(IndexServiceLookupResponse::Reconciled {
            applied: false,
            ..
        }))
    ));
    assert!(matches!(
        admission.apply(&mut sink, checkpoint()),
        Err(IndexServiceCallError::Protocol(_))
    ));
    admission.apply(&mut sink, stale()).unwrap();
}

#[test]
fn million_lookups_have_constant_proof_storage_and_reject_old_or_skipped_ids() {
    let request = request(false);
    let mut admission = IndexServiceAdmission::new(&request);
    let key = |n| lookup_key(&request.request_id, n);
    assert!(!admission.accept_lookup(&lookup_key("foreign", 1)));
    assert!(!admission.accept_lookup(&key(2)));
    for i in 1..=1_000_000 {
        assert!(admission.accept_lookup(&key(i)));
        admission.remember_entry(i.to_string());
        assert!(admission.owned_entries.len() <= 2);
    }
    assert!(!admission.accept_lookup(&key(1)));
    assert!(!admission.accept_lookup(&key(1_000_000)));
    assert!(!admission.take_entry("999998"));
    assert!(admission.take_entry("999999"));
    assert!(admission.take_entry("1000000"));
    assert!(!admission.take_entry("1000000"));
}

#[test]
fn p1_t10_duplicate_cross_request_lookup_and_unsolicited_reply_are_rejected() {
    let request = request(false);
    let lookup = IndexServiceEvent::ResolveParentPath {
        lookup_id: lookup_key(&request.request_id, 1),
        volume_id: "v".into(),
        parent_platform_file_id: "p".into(),
    };
    assert!(matches!(
        run(
            &request,
            vec![marker(), provider(), lookup.clone(), lookup],
            None,
            &mut Sink::default()
        ),
        Err(IndexServiceCallError::Protocol(_))
    ));
    let mut io = Io {
        frames: VecDeque::from([IndexServiceFrame::LookupResponse {
            response: IndexServiceLookupResponse::ParentPath {
                lookup_id: "old".into(),
                path: None,
            },
        }]),
        sent: false,
        replies: 0,
        send_failure: false,
    };
    assert!(matches!(
        exchange(&request, &mut io, |_| Ok(None)),
        Err(IndexServiceCallError::Protocol(_))
    ));
    assert_eq!(io.replies, 0);
}
#[test]
fn p1_t11_unknown_remote_code_is_protocol_not_transport_unknown() {
    let request = request(false);
    assert!(matches!(
        run(
            &request,
            vec![],
            Some(response(&request, Some("index_outcome_unknown"))),
            &mut Sink::default()
        ),
        Err(IndexServiceCallError::Protocol(_))
    ));
}
#[test]
fn p1_t12_attempted_partial_send_is_never_not_sent() {
    let request = request(false);
    let mut io = Io {
        frames: VecDeque::new(),
        sent: false,
        replies: 0,
        send_failure: true,
    };
    assert!(matches!(
        exchange(&request, &mut io, |_| Ok(None)),
        Err(IndexServiceCallError::UnknownOutcome(_))
    ));
    assert!(io.sent);
}
#[test]
fn p1_t13_no_unadmitted_state_or_lookup_side_effects() {
    let request = request(false);
    for event in [
        IndexServiceEvent::SourceState {
            volume_id: "v".into(),
            status: INDEX_STATUS_ERROR.into(),
            error: None,
        },
        IndexServiceEvent::ResolveParentPath {
            lookup_id: lookup_key(&request.request_id, 1),
            volume_id: "v".into(),
            parent_platform_file_id: "p".into(),
        },
    ] {
        let mut sink = Sink::default();
        assert!(run(&request, vec![event], None, &mut sink).is_err());
        assert_eq!(sink.writes, 0);
    }
}
#[test]
fn p1_lookup_result_ownership_and_nonempty_entries_are_checked_before_effects() {
    let request = request(false);
    let lookup = IndexServiceEvent::FindEntryByIdentity {
        lookup_id: lookup_key(&request.request_id, 1),
        volume_id: "v".into(),
        platform_file_id: "f".into(),
        parent_platform_file_id: "p".into(),
        name: "name".into(),
    };
    let mut sink = Sink {
        lookup: Some(owned_entry()),
        ..Default::default()
    };
    run(
        &request,
        vec![
            marker(),
            provider(),
            lookup.clone(),
            IndexServiceEvent::EntryStale {
                entry_id: "owned-id".into(),
            },
            checkpoint(),
        ],
        Some(response(&request, None)),
        &mut sink,
    )
    .unwrap();
    assert_eq!(sink.writes, 3);
    let mut foreign = owned_entry();
    foreign.volume_id = "foreign".into();
    let mut sink = Sink {
        lookup: Some(foreign),
        ..Default::default()
    };
    assert!(matches!(
        run(
            &request,
            vec![marker(), provider(), lookup.clone()],
            None,
            &mut sink
        ),
        Err(IndexServiceCallError::Protocol(_))
    ));
    assert_eq!(sink.writes, 1);
    let mut input = serde_json::to_value(owned_entry()).unwrap();
    input["volumeId"] = "foreign".into();
    let entry: GlobalEntryInput = serde_json::from_value(input).unwrap();
    let mut sink = Sink::default();
    assert!(matches!(
        run(
            &request,
            vec![
                marker(),
                provider(),
                IndexServiceEvent::Entries {
                    entries: vec![entry]
                }
            ],
            None,
            &mut sink
        ),
        Err(IndexServiceCallError::Protocol(_))
    ));
    assert_eq!(sink.writes, 1);
    let mut io = Io {
        frames: VecDeque::from([IndexServiceFrame::Event {
            request_id: "previous-request".into(),
            event: lookup,
        }]),
        sent: false,
        replies: 0,
        send_failure: false,
    };
    assert!(matches!(
        exchange(&request, &mut io, |_| panic!(
            "replayed lookup must never reach callback"
        )),
        Err(IndexServiceCallError::Protocol(_))
    ));
    assert_eq!(io.replies, 0);
}

#[test]
fn p1_t14_v3_shape_and_checkpoint_type_remain_unchanged() {
    let json = serde_json::to_value(IndexServiceEvent::EntryStale {
        entry_id: "id".into(),
    })
    .unwrap();
    assert_eq!(json.as_object().unwrap().len(), 2);
    assert!(json.get("volume_id").is_none());
    assert!(serde_json::from_value::<IndexServiceFrame>(serde_json::json!({"kind":"response","response":{"protocol_version":3,"request_id":"r","ok":true,"error_code":null,"message":null,"status":null,"extra":true}})).is_err());
    let request = request(false);
    run(
        &request,
        vec![marker(), provider(), checkpoint()],
        Some(response(&request, None)),
        &mut Sink::default(),
    )
    .unwrap();
}

#[test]
fn p1_malformed_checkpoint_text_is_not_scan_completion() {
    let request = request(false);
    for (journal, cursor) in [("junk", "42"), ("7", "junk"), ("7", "-1"), ("07", "42")] {
        let mut sink = Sink::default();
        let event = IndexServiceEvent::Checkpoint {
            volume_id: "v".into(),
            journal_id: Some(journal.into()),
            journal_cursor: Some(cursor.into()),
        };
        assert!(matches!(
            run(
                &request,
                vec![marker(), provider(), event],
                Some(response(&request, None)),
                &mut sink
            ),
            Err(IndexServiceCallError::Protocol(_))
        ));
        assert_eq!(sink.writes, 1);
    }
}

#[test]
fn p1_resume_checkpoint_never_changes_journal_or_rewinds_snapshot() {
    for (journal, cursor) in [("8", "43"), ("7", "41")] {
        let mut volume = source();
        volume.journal_id = Some("7".into());
        volume.journal_cursor = Some("42".into());
        let request = IndexServiceRequest::new(
            IndexServiceCommand::ResumeIncrementalSync {
                source_id: "v".into(),
            },
            Some(volume.clone()),
        );
        let mut sink = Sink::default();
        assert!(matches!(
            run(
                &request,
                vec![
                    IndexServiceEvent::Sources {
                        sources: vec![volume]
                    },
                    provider(),
                    IndexServiceEvent::Checkpoint {
                        volume_id: "v".into(),
                        journal_id: Some(journal.into()),
                        journal_cursor: Some(cursor.into())
                    }
                ],
                Some(response(&request, None)),
                &mut sink
            ),
            Err(IndexServiceCallError::Protocol(_))
        ));
        assert_eq!(sink.writes, 1);
    }
}

#[test]
fn opaque_lookup_binds_stale_to_the_admitted_volume_and_id() {
    let request = request(false);
    let mut row = owned_entry();
    row.id = stable_entry_id("v", "f", "p", "name", "");
    let event = IndexServiceEvent::FindEntryById {
        volume_id: "v".into(),
        lookup_id: lookup_key(&request.request_id, 1),
        entry_id: row.id.clone(),
    };
    let mut sink = Sink {
        lookup: Some(row.clone()),
        ..Default::default()
    };
    run(
        &request,
        vec![
            marker(),
            provider(),
            event.clone(),
            IndexServiceEvent::EntryStale {
                entry_id: row.id.clone(),
            },
            checkpoint(),
        ],
        Some(response(&request, None)),
        &mut sink,
    )
    .unwrap();
    assert_eq!(sink.writes, 3);
    row.volume_id = "other".into();
    sink.set_lookup(row);
    assert!(matches!(
        run(&request, vec![marker(), provider(), event], None, &mut sink),
        Err(IndexServiceCallError::Protocol(_))
    ));
}
