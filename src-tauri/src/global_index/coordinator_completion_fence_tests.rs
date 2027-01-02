// A source may be disabled after provider state reporting but before the
// Coordinator's terminal write. Fencing must preserve the disable and allow
// the remaining source operations to continue.
struct CompletionFenceProvider {
    sources: Vec<GlobalSourceDescriptor>,
    control: Database,
}

#[test]
fn fenced_initial_fts_owner_does_not_block_stale_entry_on_next_source() {
    let path = TestDatabasePath::new();
    let db = Database::open(&path.0).unwrap();
    let mut sink = DatabaseIndexSink::new(db.clone(), None);
    let root = TestDirectoryPath::new(path.0.with_extension("fts-fence"));
    for id in ["fts-fenced", "fts-next"] {
        let mut volume = crate::global_index::tests::test_volume();
        let mount = root.0.join(id);
        fs::create_dir(&mount).unwrap();
        let file = mount.join("entry.txt");
        fs::write(&file, b"fixture").unwrap();
        volume.id = id.into();
        volume.platform = "macos".into();
        volume.stable_volume_id = format!("macos:{id}");
        volume.mount_path = mount.to_string_lossy().into_owned();
        volume.filesystem_type = "apfs".into();
        volume.scope_authorization_state = SCOPE_AUTHORIZATION_NOT_REQUIRED.into();
        volume.provider = PROVIDER_MACOS_SPOTLIGHT.into();
        db.upsert_global_volume(&volume).unwrap();
        sink.admit_source_operation(
            &volume,
            &format!("initial-{id}"),
            SourceOperationKind::Initial,
            SourceOperationRoute::Coordinator,
        )
        .unwrap();
        let entry = GlobalEntryInput {
            volume_id: id.into(),
            platform_file_id: "mac:1:123".into(),
            parent_platform_file_id: "mac:1:root".into(),
            name: "entry.txt".into(),
            path: file.to_string_lossy().into_owned(),
            extension: "txt".into(),
            is_directory: false,
            size: 7,
            created_at_fs: Some(1),
            modified_at_fs: Some(2),
            file_attributes: 0,
            is_hidden: false,
            is_system: false,
            source_provider: PROVIDER_MACOS_SPOTLIGHT.into(),
            last_seen_at: 3,
        };
        assert_eq!(sink.write_batch(std::slice::from_ref(&entry)).unwrap(), 1);
        assert!(sink.initial_fts_bulk_sources.contains(id));
        if id == "fts-fenced" {
            db.set_global_volume_enabled(id, false).unwrap();
        } else {
            fs::remove_file(&file).unwrap();
            sink.mark_entry_stale(&entry.entry_id()).unwrap();
            let stale: bool = db
                .conn()
                .unwrap()
                .query_row(
                    "SELECT is_stale FROM global_entries WHERE id=?1 AND volume_id=?2",
                    [entry.entry_id(), id.to_string()],
                    |row| row.get(0),
                )
                .unwrap();
            assert!(stale);
        }
        finish_coordinator_source_operation(
            &mut sink,
            id,
            INDEX_STATUS_READY,
            None,
            Some(unix_now()),
            None,
            false,
        )
        .unwrap();
        let actual = db.get_global_volume(id).unwrap().unwrap();
        assert_eq!(actual.enabled, id == "fts-next");
        assert_eq!(actual.last_full_index_at.is_some(), id == "fts-next");
    }
    assert!(sink.owners.is_empty());
    assert!(sink.initial_fts_bulk_sources.is_empty());
    assert!(sink.operation_context.is_empty());
    assert!(sink.write_timings.is_empty());
}
impl GlobalIndexProvider for CompletionFenceProvider {
    fn discover_sources(&self) -> Result<Vec<GlobalSourceDescriptor>, GlobalIndexError> {
        Ok(self.sources.clone())
    }
    fn start_initial_index(
        &self,
        source: &GlobalSourceDescriptor,
        sink: &mut dyn GlobalIndexSink,
        _: &AtomicBool,
    ) -> Result<(), GlobalIndexError> {
        sink.checkpoint(&source.volume.id, Some("fixture-journal"), Some("43"))?;
        if source.volume.id == "completion-fence-a" {
            sink.set_source_state(
                &source.volume.id,
                INDEX_STATUS_WATCHER_UNAVAILABLE,
                Some("injected watcher failure"),
            )?;
            self.control
                .set_global_volume_enabled(&source.volume.id, false)?;
        }
        Ok(())
    }
    fn resume_incremental_sync(
        &self,
        source: &GlobalSourceDescriptor,
        sink: &mut dyn GlobalIndexSink,
        cancel: &AtomicBool,
    ) -> Result<(), GlobalIndexError> {
        self.start_initial_index(source, sink, cancel)
    }
    fn pause(&self) -> Result<(), GlobalIndexError> {
        Ok(())
    }
    fn status(&self) -> Result<String, GlobalIndexError> {
        Ok("fixture".into())
    }
    fn shutdown(&self) -> Result<(), GlobalIndexError> {
        Ok(())
    }
}
#[test]
fn disable_after_provider_health_report_fences_completion_without_ending_other_sources() {
    let path = TestDatabasePath::new();
    let db = Database::open(&path.0).unwrap();
    let mut sources = Vec::new();
    for id in ["completion-fence-a", "completion-fence-b"] {
        let mut volume = crate::global_index::tests::test_volume();
        volume.mount_path = format!("fixture-{id}");
        volume.id = id.into();
        volume.stable_volume_id = format!("stable-{id}");
        db.upsert_global_volume(&volume).unwrap();
        sources.push(GlobalSourceDescriptor { volume });
    }
    // Stable list order is mount_path; force the fenced source to run first.
    let provider = CompletionFenceProvider {
        sources,
        control: Database::open(&path.0).unwrap(),
    };
    run_index_cycle(
        &provider,
        &db,
        &Arc::new(AtomicBool::new(false)),
        &GlobalIndexWakeSlot::default(),
    )
    .expect("fenced completion must not terminate the entire worker cycle");
    let disabled = db.get_global_volume("completion-fence-a").unwrap().unwrap();
    assert!(!disabled.enabled);
    assert_eq!(
        disabled.last_full_index_at, None,
        "stale owner cannot save a successful full-index timestamp"
    );
    assert_eq!(
        db.global_index_operation_state(&disabled.id)
            .unwrap()
            .unwrap()
            .owner_id,
        None
    );
    let other = db.get_global_volume("completion-fence-b").unwrap().unwrap();
    assert_eq!(other.index_status, INDEX_STATUS_READY);
    assert!(other.last_full_index_at.is_some());
    assert_eq!(other.journal_cursor.as_deref(), Some("43"));
    assert_eq!(
        db.global_index_operation_state(&other.id)
            .unwrap()
            .unwrap()
            .owner_id,
        None
    );
}
