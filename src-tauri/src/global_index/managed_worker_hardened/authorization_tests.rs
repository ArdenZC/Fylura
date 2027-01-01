mod authorization {
    use super::*;
    use crate::ai::settings::ApiKeyAction;

    struct Fixture {
        db: Database,
        job: ManagedAiJob,
        listener: TcpListener,
        keys: InMemoryCredentialStore,
        snapshot: AISettings,
        revision: String,
        _dir: TestDatabaseDirectory,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = TestDatabaseDirectory::new();
            let db = Database::open(dir.database_path()).unwrap();
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let keys = InMemoryCredentialStore::default();
            let settings = AISettings {
                enabled: true,
                preset: AIProviderPresetId::CustomOpenAICompatible,
                base_url: format!("http://{}", listener.local_addr().unwrap()),
                model: "fixture-model".into(),
                api_key: "virtual-cloud-key".into(),
                api_key_action: ApiKeyAction::Replace,
                send_full_path: true,
                timeout_seconds: 8,
                ..AISettings::default()
            };
            save_ai_settings_with_store(&db, &settings, &keys).unwrap();
            let (snapshot, revision) = get_ai_settings_with_store_and_revision(&db, &keys).unwrap();
            db.upsert_global_volume(&worker_test_volume()).unwrap();
            db.add_managed_scope(AddManagedScopeRequest {
                path: r"C:\Managed\WakeTest".into(),
                global_entry_id: None,
                enabled: true,
                allow_local_ai: true,
                allow_cloud_ai: true,
            })
            .unwrap();
            db.upsert_global_entries_batch(&[worker_test_entry(0)])
                .unwrap();
            let job = db.claim_next_managed_ai_job("cloud").unwrap().unwrap();
            Self {
                db,
                job,
                listener,
                keys,
                snapshot,
                revision,
                _dir: dir,
            }
        }

        fn process(&self) {
            process_job(
                &self.db,
                &self.job,
                &self.snapshot,
                &self.revision,
                &AtomicBool::new(false),
                &self.keys,
            );
        }

        fn allow_cloud(&self, enabled: bool) {
            self.db
                .update_managed_scope_policy(UpdateManagedScopePolicyRequest {
                    id: self.job.managed_scope_id.clone(),
                    enabled: None,
                    allow_local_ai: None,
                    allow_cloud_ai: Some(enabled),
                })
                .unwrap();
        }

        fn assert_not_sent(&self) {
            assert_eq!(
                self.listener.accept().unwrap_err().kind(),
                std::io::ErrorKind::WouldBlock
            );
            let started: bool = self
                .db
                .conn()
                .unwrap()
                .query_row(
                    "SELECT started_at IS NOT NULL FROM ai_jobs WHERE id=?1",
                    [&self.job.id],
                    |row| row.get(0),
                )
                .unwrap();
            assert!(!started);
            self.assert_not_published();
        }

        fn assert_not_published(&self) {
            let published: bool = self
                .db
                .conn()
                .unwrap()
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM ai_analysis_state
                 WHERE classification_json IS NOT NULL OR status = 'completed')",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert!(!published);
        }

        fn classification(&self) -> String {
            json!({
                "refId": format!("managed:{}", self.job.global_entry_id),
                "fileType": "document", "purpose": "work", "lifecycle": "active",
                "riskLevel": "low", "suggestedAction": "keep", "confidence": 0.9,
                "reason": "fixture classification"
            })
            .to_string()
        }
    }

    #[test]
    fn completed_advice_cannot_reactivate_after_an_endpoint_round_trip() {
        let f = Fixture::new();
        let response = parse_semantic_assessment(&f.job, &f.classification()).unwrap();
        f.db.complete_managed_ai_job(&f.job, &f.snapshot.model, &response)
            .unwrap();
        let mut changed = f.snapshot.clone();
        changed.base_url = "https://other.example".into();
        changed.api_key.clear();
        changed.api_key_action = crate::ai::settings::ApiKeyAction::Clear;
        changed.enabled = false;
        save_ai_settings_with_store(&f.db, &changed, &f.keys).unwrap();
        let mut original = f.snapshot.clone();
        original.api_key_action = crate::ai::settings::ApiKeyAction::Replace;
        save_ai_settings_with_store(&f.db, &original, &f.keys).unwrap();
        let (status, retained): (String, bool) = f.db.conn().unwrap().query_row(
            "SELECT status,classification_json IS NOT NULL FROM ai_analysis_state WHERE global_entry_id=?1",
            [&f.job.global_entry_id], |row|Ok((row.get(0)?,row.get(1)?))
        ).unwrap();
        assert_eq!(status, "stale");
        assert!(retained);
    }

    #[test]
    fn managed_dispatch_rejects_privacy_aba_and_key_rotation_without_json_changes() {
        for rotate_key in [true, false] {
            let f = Fixture::new();
            if rotate_key {
                f.keys.set("rotated-virtual-key").unwrap();
            } else {
                let mut restricted = f.snapshot.clone();
                restricted.send_full_path = false;
                save_ai_settings_with_store(&f.db, &restricted, &f.keys).unwrap();
                save_ai_settings_with_store(&f.db, &f.snapshot, &f.keys).unwrap();
            }
            assert_eq!(
                ai_settings_revision_on(&f.db.conn().unwrap()).unwrap(),
                f.revision
            );
            f.process();
            f.assert_not_sent();
        }
    }

    #[test]
    fn managed_dispatch_rejects_revoked_source_coverage_and_narrower_scope() {
        for change in ["authorization", "coverage", "bulk", "disabled", "narrower"] {
            let f = Fixture::new();
            match change {
                "narrower" => {
                    f.db.add_managed_scope(AddManagedScopeRequest {
                        path: f.job.path.clone(),
                        global_entry_id: None,
                        enabled: true,
                        allow_local_ai: true,
                        allow_cloud_ai: false,
                    })
                    .unwrap();
                }
                "disabled" => {
                    f.db.set_global_volume_enabled(&f.job.volume_id, false)
                        .unwrap();
                    f.db.set_global_volume_enabled(&f.job.volume_id, true)
                        .unwrap();
                }
                _ => {
                    let sql = match change {
                        "authorization" => {
                            "UPDATE global_volumes SET scope_authorization_state='not_authorized'"
                        }
                        "coverage" => "UPDATE global_volumes SET coverage_pending=1",
                        "bulk" => "UPDATE global_volumes SET fts_bulk_build=1",
                        _ => unreachable!(),
                    };
                    f.db.conn().unwrap().execute(sql, []).unwrap();
                }
            }
            f.process();
            f.assert_not_sent();
        }
    }

    #[test]
    fn revoked_cloud_attempt_cannot_send_complete_or_fail_a_reclaimed_job() {
        let f = Fixture::new();
        f.allow_cloud(false);
        assert!(f.db.claim_next_managed_ai_job("cloud").unwrap().is_none());
        f.allow_cloud(true);
        let new = f.db.claim_next_managed_ai_job("cloud").unwrap().unwrap();
        assert_eq!(new.id, f.job.id);
        assert_ne!(new.claim_id, f.job.claim_id);
        f.process();
        f.db.complete_managed_ai_job(&f.job, "late", &f.classification())
            .unwrap();
        f.db.fail_managed_ai_job(&f.job, "late failure").unwrap();
        f.db.stale_managed_ai_job(&f.job, "late retirement")
            .unwrap();
        f.assert_not_sent();
        assert_eq!(
            f.db.validate_managed_ai_job(&new, "cloud").unwrap(),
            ValidationDisposition::Valid
        );
    }

    #[test]
    fn managed_publication_rechecks_db_authority_even_after_prevalidation() {
        for sql in [
            "UPDATE global_volumes SET coverage_pending=1",
            "UPDATE global_volumes SET scope_authorization_state='not_authorized'",
            "UPDATE managed_scopes SET allow_cloud_ai=0",
            "UPDATE global_entries SET path='outside-the-scope'",
            "UPDATE app_settings SET value=json_set(value,'$.enabled',0) WHERE key='ai_settings_v1'",
        ] {
            let f = Fixture::new();
            assert_eq!(f.db.validate_managed_ai_job(&f.job, "cloud").unwrap(),
                       ValidationDisposition::Valid);
            f.db.conn().unwrap().execute(sql, []).unwrap();
            f.db.complete_managed_ai_job(&f.job, "late", &f.classification()).unwrap();
            f.assert_not_published();
        }
    }

    #[test]
    fn managed_shutdown_interrupts_stalled_headers_and_body_and_preserves_recovery() {
        for send_headers in [false, true] {
            let f = Fixture::new();
            let stop = AtomicBool::new(false);
            thread::scope(|scope| {
                let worker = scope
                    .spawn(|| process_job(&f.db, &f.job, &f.snapshot, &f.revision, &stop, &f.keys));
                let deadline = Instant::now() + Duration::from_secs(4);
                let mut socket = loop {
                    match f.listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            assert!(
                                Instant::now() < deadline && !worker.is_finished(),
                                "request was not submitted"
                            );
                            thread::sleep(Duration::from_millis(5));
                        }
                        Err(e) => panic!("loopback accept failed: {e}"),
                    }
                };
                socket.set_nonblocking(false).unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let _ = read_json_request(&mut socket);
                if send_headers {
                    socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 100\r\nConnection: close\r\n\r\n{").unwrap();
                }
                thread::sleep(Duration::from_millis(100));
                assert!(!worker.is_finished());
                let started = Instant::now();
                stop.store(true, Ordering::Release);
                worker.join().unwrap();
                assert!(started.elapsed() < Duration::from_secs(2));
            });
            f.assert_not_published();
            f.db.reset_running_managed_ai_jobs().unwrap();
            let new = f.db.claim_next_managed_ai_job("cloud").unwrap().unwrap();
            assert_eq!(new.id, f.job.id);
            assert_ne!(new.claim_id, f.job.claim_id);
        }
    }

    #[test]
    fn managed_cloud_wait_releases_database_and_credentials_before_response() {
        for change in ["control", "cloud", "provider", "coverage"] {
            let f = Fixture::new();
            thread::scope(|scope| {
                let worker = scope.spawn(|| f.process());
                let deadline = Instant::now() + Duration::from_secs(5);
                let mut socket = loop {
                    match f.listener.accept() {
                        Ok((socket, _)) => break socket,
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            assert!(
                                Instant::now() < deadline && !worker.is_finished(),
                                "worker did not submit its authorized request"
                            );
                            thread::sleep(Duration::from_millis(5));
                        }
                        Err(e) => panic!("loopback accept failed: {e}"),
                    }
                };
                socket.set_nonblocking(false).unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let body = read_json_request(&mut socket);
                assert_eq!(body["model"], f.snapshot.model);
                // Wait for the first poll's short transaction before reading
                // its audit fields. No server reply has been sent yet.
                {
                    let mut conn = f.db.conn().unwrap();
                    let tx = conn
                        .transaction_with_behavior(TransactionBehavior::Immediate)
                        .unwrap();
                    let submitted: bool = tx
                        .query_row(
                            "SELECT started_at IS NOT NULL AND model=?2 AND status='running'
                         FROM ai_jobs WHERE id=?1",
                            params![f.job.id, f.snapshot.model],
                            |r| r.get(0),
                        )
                        .unwrap();
                    assert!(submitted);
                }
                match change {
                    "cloud" => f.allow_cloud(false),
                    "provider" => {
                        let mut disabled = f.snapshot.clone();
                        disabled.enabled = false;
                        save_ai_settings_with_store(&f.db, &disabled, &f.keys).unwrap();
                    }
                    "coverage" => {
                        f.db.save_global_index_coverage(
                            1,
                            crate::global_index::coverage::CoverageMode::BroadCoverage,
                            Vec::new(),
                        )
                        .unwrap();
                    }
                    _ => {}
                }
                assert!(!worker.is_finished());
                let body =
                    json!({"choices":[{"message":{"content":f.classification()}}]}).to_string();
                write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
                worker.join().unwrap();
            });
            if change == "control" {
                let done: bool = f.db.conn().unwrap().query_row(
                    "SELECT status='completed' AND classification_json IS NOT NULL FROM ai_analysis_state",
                    [], |r| r.get(0),
                ).unwrap();
                assert!(done);
            } else {
                f.assert_not_published();
            }
            assert_eq!(
                f.listener.accept().unwrap_err().kind(),
                std::io::ErrorKind::WouldBlock
            );
        }
    }
}
