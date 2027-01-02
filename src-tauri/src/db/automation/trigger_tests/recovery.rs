use super::*;

#[test]
fn schedule_catchup_is_latest_once_and_crash_claim_is_stable() {
    let f = Fixture::new();
    let db = f.db();
    let i = intent(&f, schedule("UTC", "09:00", &[1, 2, 3, 4, 5, 6, 7]));
    let first = timestamp("2020-01-01T09:00:00Z");
    force_due(db, &i.id, first);
    assert!(db.select_automation_trigger(first - 1).unwrap().0.is_none());
    let now = timestamp("2026-10-01T12:00:00Z");
    let cause = db.select_automation_trigger(now).unwrap().0.unwrap();
    assert_eq!(cause.context["localOccurrence"], "2026-10-01T09:00");
    let first_run = db.run_automation_intent_automatic(&cause).unwrap();
    // Restart after Run/Plan commit but before cursor advancement: even on a
    // later day, recover the exact selected logical occurrence and receipt.
    let reopened = Database::open(db.path()).unwrap();
    let recovered = reopened
        .select_automation_trigger(now + 86400)
        .unwrap()
        .0
        .unwrap();
    assert_eq!(recovered.request_key, cause.request_key);
    let retry = deliver(&reopened, &recovered, now + 86400);
    assert_eq!(retry.id, first_run.id);
    assert_eq!(retry.result_plan_id, first_run.result_plan_id);
    assert_eq!(db.list_organization_plans().unwrap().len(), 1);
    assert!(db.select_automation_trigger(now).unwrap().0.is_none());
    assert_eq!(db.list_automation_runs(None).unwrap().len(), 1);
}

#[test]
fn pause_and_edit_discard_backlog_and_manual_works_for_every_trigger() {
    let f = Fixture::new();
    let db = f.db();
    for t in [
        trigger(json!({"version":2,"kind":"manual"})),
        schedule("UTC", "09:00", &[1]),
        trigger(json!({"version":2,"kind":"managed_scope_change"})),
    ] {
        let i = intent(&f, t);
        let run = db.run_automation_intent_manual(request(&i, &i.id)).unwrap();
        assert_eq!(run.trigger_kind, "manual");
        assert_eq!(
            db.get_automation_intent(&i.id).unwrap().trigger.kind,
            i.trigger.kind
        );
        assert!(db
            .run_automation_intent_manual(request(&i, "auto:schedule:spoof"))
            .unwrap_err()
            .to_string()
            .contains("reserved"));
    }
    let i = intent(&f, schedule("UTC", "09:00", &[1]));
    force_due(db, &i.id, 1);
    let paused = db
        .set_automation_intent_enabled(AutomationIntentEnabledV1 {
            intent_id: i.id.clone(),
            expected_revision: i.revision,
            enabled: false,
        })
        .unwrap();
    assert!(paused.trigger_state.as_ref().unwrap().next_due_at.is_none());
    let enabled = db
        .set_automation_intent_enabled(AutomationIntentEnabledV1 {
            intent_id: i.id.clone(),
            expected_revision: paused.revision,
            enabled: true,
        })
        .unwrap();
    assert!(
        enabled.trigger_state.as_ref().unwrap().next_due_at.unwrap()
            > crate::db::current_unix_seconds()
    );
    force_due(db, &i.id, 1);
    let mut d = draft();
    d.trigger = schedule("UTC", "10:00", &[2]);
    let edited = db
        .update_automation_intent(AutomationIntentUpdateV1 {
            intent_id: i.id,
            expected_revision: enabled.revision,
            draft: d,
        })
        .unwrap();
    assert!(
        edited.trigger_state.as_ref().unwrap().next_due_at.unwrap()
            > crate::db::current_unix_seconds()
    );
}

#[test]
fn event_burst_two_roots_coalesces_maxima_and_consumes_without_replay() {
    let f = Fixture::new();
    let db = f.db();
    db.conn().unwrap().execute("INSERT INTO scan_roots(id,normalized_path,display_name,source_kind,enabled,health_status,current_generation,needs_reconciliation,created_at,updated_at) VALUES('root-two','/var/tmp','Two','file_library',1,'healthy',1,0,1,1)",[]).unwrap();
    f.set_watcher_roots(vec![
        watcher_root_setting("root", "/tmp"),
        watcher_root_setting("root-two", "/var/tmp"),
    ]);
    let i = intent(
        &f,
        trigger(json!({"version":2,"kind":"managed_scope_change"})),
    );
    revise_root(db, "root", 1);
    assert!(db.select_automation_trigger(100).unwrap().0.is_none());
    revise_root(db, "root", 3);
    revise_root(db, "root-two", 2);
    assert_eq!(db.select_automation_trigger(103).unwrap().1, Some(108));
    assert!(db.select_automation_trigger(107).unwrap().0.is_none());
    let cause = db.select_automation_trigger(108).unwrap().0.unwrap();
    assert_eq!(cause.root_revisions["root"], 3);
    assert_eq!(cause.root_revisions["root-two"], 2);
    let run = deliver(db, &cause, 108);
    assert_eq!(run.trigger_kind, "managed_scope_change");
    assert!(db.select_automation_trigger(10000).unwrap().0.is_none());
    assert_eq!(db.list_automation_runs(Some(&i.id)).unwrap().len(), 1);
    assert!(!serde_json::to_string(&run.trigger_context)
        .unwrap()
        .contains("/tmp"));
}

#[test]
fn lost_wake_reconciliation_and_new_root_baseline_are_durable() {
    let f = Fixture::new();
    let db = f.db();
    f.set_watcher_roots(vec![watcher_root_setting("settings-root", "/tmp")]);
    let i = intent(
        &f,
        trigger(json!({"version":2,"kind":"managed_scope_change"})),
    );
    revise_root(db, "root", 2);
    db.conn()
        .unwrap()
        .execute(
            "UPDATE scan_roots SET needs_reconciliation=1 WHERE id='root'",
            [],
        )
        .unwrap();
    let reopened = Database::open(db.path()).unwrap();
    assert!(reopened.select_automation_trigger(10).unwrap().0.is_none());
    assert!(reopened.select_automation_trigger(20).unwrap().0.is_none());
    db.conn()
        .unwrap()
        .execute(
            "UPDATE scan_roots SET needs_reconciliation=0 WHERE id='root'",
            [],
        )
        .unwrap();
    let cause = reopened.select_automation_trigger(20).unwrap().0.unwrap();
    deliver(&reopened, &cause, 20);
    db.conn().unwrap().execute("INSERT INTO scan_roots(id,normalized_path,display_name,source_kind,enabled,health_status,current_generation,needs_reconciliation,library_change_revision,created_at,updated_at) VALUES('new','/var/tmp','New','file_library',1,'healthy',1,0,1000,1,1)",[]).unwrap();
    f.set_watcher_roots(vec![
        watcher_root_setting("root", "/tmp"),
        watcher_root_setting("new-settings-id", "/var/tmp"),
    ]);
    assert!(db.select_automation_trigger(30).unwrap().0.is_none());
    let mut d = draft();
    d.trigger = trigger(json!({"version":2,"kind":"managed_scope_change"}));
    d.scope_query["scope"] = json!({"kind":"roots","scanRootIds":["root"]});
    let explicit = db
        .update_automation_intent(AutomationIntentUpdateV1 {
            intent_id: i.id,
            expected_revision: i.revision,
            draft: d,
        })
        .unwrap();
    revise_root(db, "root", 3);
    db.conn()
        .unwrap()
        .execute("UPDATE scan_roots SET enabled=0 WHERE id='root'", [])
        .unwrap();
    assert!(db.select_automation_trigger(40).unwrap().0.is_none());
    assert_eq!(
        db.get_automation_intent(&explicit.id)
            .unwrap()
            .trigger_state
            .unwrap()
            .last_error_code
            .as_deref(),
        Some("automation_event_root_not_watched")
    );
}

#[test]
fn event_scope_rejects_explicit_and_all_enabled_unwatched_roots() {
    let f = Fixture::new();
    let db = f.db();
    db.conn().unwrap().execute("INSERT INTO scan_roots(id,normalized_path,display_name,source_kind,enabled,health_status,current_generation,needs_reconciliation,created_at,updated_at) VALUES('ad-hoc','/var/tmp','Ad hoc','file_library',1,'healthy',1,0,1,1)",[]).unwrap();
    f.persist_watcher_settings(vec![watcher_root_setting("settings-root", "/tmp")]);

    for scope in [
        json!({"kind":"roots","scanRootIds":["ad-hoc"]}),
        json!({"kind":"all_enabled_roots"}),
    ] {
        let mut d = draft();
        d.scope_query["scope"] = scope;
        d.trigger = trigger(json!({"version":2,"kind":"managed_scope_change"}));
        let event = db.create_automation_intent(d).unwrap();
        assert_eq!(
            event
                .trigger_state
                .as_ref()
                .unwrap()
                .last_error_code
                .as_deref(),
            Some("automation_event_root_not_watched")
        );

        revise_root(db, "root", 2);
        revise_root(db, "ad-hoc", 2);
        assert!(db.select_automation_trigger(100).unwrap().0.is_none());
        assert_eq!(
            db.get_automation_intent(&event.id)
                .unwrap()
                .trigger_state
                .unwrap()
                .last_error_code
                .as_deref(),
            Some("automation_event_root_not_watched")
        );
    }

    assert!(db.list_automation_runs(None).unwrap().is_empty());
    assert!(db.list_organization_plans().unwrap().is_empty());
}

#[test]
fn removing_and_readding_settings_root_clears_stale_event_claim_and_baselines_current_revision() {
    let f = Fixture::new();
    let db = f.db();
    f.set_watcher_roots(vec![watcher_root_setting("settings-root", "/tmp")]);
    let mut d = draft();
    d.scope_query["scope"] = json!({"kind":"roots","scanRootIds":["root"]});
    d.trigger = trigger(json!({"version":2,"kind":"managed_scope_change"}));
    let event = db.create_automation_intent(d).unwrap();

    revise_root(db, "root", 2);
    assert!(db.select_automation_trigger(100).unwrap().0.is_none());
    let stale_cause = db.select_automation_trigger(105).unwrap().0.unwrap();
    f.set_watcher_roots(Vec::new());
    assert!(db.run_automation_intent_automatic(&stale_cause).is_err());
    assert!(db.list_automation_runs(None).unwrap().is_empty());
    assert!(db.list_organization_plans().unwrap().is_empty());

    f.set_watcher_roots(vec![watcher_root_setting("readded-settings-id", "/tmp")]);
    let (claimed, pending, consumed): (Option<String>, String, String) = db
        .conn()
        .unwrap()
        .query_row(
            "SELECT claimed_cause_json, pending_root_revisions_json, consumed_root_revisions_json FROM automation_trigger_state WHERE intent_id=?1",
            [&event.id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .expect("read re-enrolled trigger cursors");
    assert!(
        claimed.is_none(),
        "removed-root claims must not survive re-add"
    );
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&pending).unwrap(),
        json!({})
    );
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&consumed).unwrap()["root"],
        2
    );
    let configured = db
        .list_watcher_root_configs()
        .unwrap()
        .into_iter()
        .find(|root| root.path == "/tmp")
        .expect("re-added watcher root");
    assert_eq!(
        configured.id, "root",
        "normalized path must reuse its durable id"
    );
    assert!(db.select_automation_trigger(200).unwrap().0.is_none());
    assert_eq!(
        db.get_automation_intent(&event.id)
            .unwrap()
            .trigger_state
            .unwrap()
            .last_error_code,
        None
    );

    revise_root(db, "root", 3);
    assert!(db.select_automation_trigger(201).unwrap().0.is_none());
    let fresh_cause = db.select_automation_trigger(206).unwrap().0.unwrap();
    assert_eq!(fresh_cause.root_revisions.get("root"), Some(&3));
    let run = deliver(db, &fresh_cause, 206);
    assert_eq!(run.trigger_kind, "managed_scope_change");
    assert_eq!(db.list_automation_runs(None).unwrap().len(), 1);
    assert_eq!(db.list_organization_plans().unwrap().len(), 1);
}

#[test]
fn event_claim_survives_newer_root_revision_without_consuming_new_cause() {
    let f = Fixture::new();
    f.set_watcher_roots(vec![watcher_root_setting("settings-root", "/tmp")]);
    intent(
        &f,
        trigger(json!({"version":2,"kind":"managed_scope_change"})),
    );
    revise_root(f.db(), "root", 1);
    f.db().select_automation_trigger(100).unwrap();
    let cause = f.db().select_automation_trigger(105).unwrap().0.unwrap();
    let run = f.db().run_automation_intent_automatic(&cause).unwrap();
    revise_root(f.db(), "root", 2);
    let retry = f.db().select_automation_trigger(106).unwrap().0.unwrap();
    assert_eq!(retry.request_key, cause.request_key);
    assert_eq!(
        f.db().run_automation_intent_automatic(&retry).unwrap().id,
        run.id
    );
    f.db().finish_automation_trigger(&retry, 106).unwrap();
    let (next, deadline) = f.db().select_automation_trigger(107).unwrap();
    assert!(next.is_none());
    assert_eq!(deadline, Some(111));
    let later = f.db().select_automation_trigger(111).unwrap().0.unwrap();
    assert_ne!(later.request_key, cause.request_key);
    assert_eq!(later.root_revisions.get("root"), Some(&2));
    assert_eq!(
        deliver(f.db(), &later, 111).error_code.as_deref(),
        Some("automation_review_pending")
    );
}

#[test]
fn event_settle_waits_five_complete_seconds_from_subsecond_observation() {
    let f = Fixture::new();
    f.set_watcher_roots(vec![watcher_root_setting("settings-root", "/tmp")]);
    intent(
        &f,
        trigger(json!({"version":2,"kind":"managed_scope_change"})),
    );
    revise_root(f.db(), "root", 1);
    let clock = |ms| jiff::Timestamp::from_millisecond(ms).unwrap();
    let observed = jiff::Timestamp::new(100, 999_999_999).unwrap();
    let (cause, due) = f.db().select_automation_trigger_at(observed).unwrap();
    assert!(cause.is_none());
    assert_eq!(due, Some(106_000));
    assert_eq!(
        f.db().list_automation_intents().unwrap()[0]
            .trigger_state
            .as_ref()
            .unwrap()
            .pending_event_due_at,
        Some(106.0)
    );
    assert!(f
        .db()
        .select_automation_trigger_at(clock(105_999))
        .unwrap()
        .0
        .is_none());
    assert!(f
        .db()
        .select_automation_trigger_at(clock(106_000))
        .unwrap()
        .0
        .is_some());
}

#[test]
fn failed_delivery_yields_to_other_due_intents_and_keeps_the_exact_claim() {
    let f = Fixture::new();
    let db = f.db();
    let now = timestamp("2026-10-01T12:00:00Z");
    let clock = jiff::Timestamp::from_second(now).unwrap();
    for _ in 0..2 {
        let i = intent(&f, schedule("UTC", "09:00", &[1, 2, 3, 4, 5, 6, 7]));
        force_due(db, &i.id, now - 10800);
    }
    let mut retries = super::super::trigger_state::RetryDeadlines::default();
    let failed = db
        .select_ready_automation_trigger(clock, &mut retries)
        .unwrap()
        .0
        .unwrap();
    retries.defer(&failed, clock.as_millisecond());
    let other = db
        .select_ready_automation_trigger(clock, &mut retries)
        .unwrap()
        .0
        .unwrap();
    assert_ne!(failed.intent_id, other.intent_id);
    deliver(db, &other, now);
    let (idle, deadline) = db
        .select_ready_automation_trigger(clock, &mut retries)
        .unwrap();
    assert!(idle.is_none());
    assert_eq!(deadline, Some(clock.as_millisecond() + 500));
    let later = jiff::Timestamp::from_millisecond(deadline.unwrap()).unwrap();
    let retry = db
        .select_ready_automation_trigger(later, &mut retries)
        .unwrap()
        .0
        .unwrap();
    assert_eq!(failed.request_key, retry.request_key);
    assert_eq!(failed.context, retry.context);
    db.conn()
        .unwrap()
        .execute(
            "UPDATE automation_trigger_state SET claimed_cause_json='{}' WHERE intent_id=?1",
            [&failed.intent_id],
        )
        .unwrap();
    force_due(db, &other.intent_id, now - 10800);
    let next = db
        .select_ready_automation_trigger(later, &mut retries)
        .unwrap()
        .0
        .unwrap();
    assert_eq!(next.intent_id, other.intent_id);
    let row:(String,String)=db.conn().unwrap().query_row("SELECT claimed_cause_json,last_error_code FROM automation_trigger_state WHERE intent_id=?1",[&failed.intent_id],|r|Ok((r.get(0)?,r.get(1)?))).unwrap();
    assert_eq!(row, ("{}".into(), "automation_trigger_invalid".into()));
}

fn exceed_event_scope_limit(db: &Database) {
    db.conn()
        .unwrap()
        .execute_batch(
            "WITH RECURSIVE extra(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM extra WHERE n<128)
             INSERT INTO scan_roots(id,normalized_path,display_name,created_at,updated_at)
             SELECT 'extra-'||n,'/extra/'||n,'Extra',1,1 FROM extra",
        )
        .unwrap();
}

#[test]
fn oversized_event_scope_does_not_block_an_independent_schedule() {
    let f = Fixture::new();
    f.set_watcher_roots(vec![watcher_root_setting("root", "/tmp")]);
    let db = f.db();
    let event = intent(
        &f,
        trigger(json!({"version":2,"kind":"managed_scope_change"})),
    );
    let other = intent(&f, schedule("UTC", "09:00", &[1, 2, 3, 4, 5, 6, 7]));
    let now = timestamp("2026-10-01T12:00:00Z");
    force_due(db, &other.id, now + 86400);
    revise_root(db, "root", 1);
    assert_eq!(db.select_automation_trigger(now).unwrap().1, Some(now + 5));
    let frozen = db.select_automation_trigger(now + 5).unwrap().0.unwrap();
    assert_eq!(frozen.intent_id, event.id);

    // The dynamic all-enabled scope has grown past its limit after creation.
    exceed_event_scope_limit(db);
    force_due(db, &other.id, now - 10800);
    let ready = db.select_automation_trigger(now + 5).unwrap().0.unwrap();
    assert_eq!(ready.intent_id, other.id);
    assert_eq!(
        db.get_automation_intent(&event.id)
            .unwrap()
            .trigger_state
            .unwrap()
            .last_error_code
            .as_deref(),
        Some("automation_trigger_scope_too_large")
    );
    assert!(db.run_automation_intent_automatic(&frozen).is_err());
    db.conn()
        .unwrap()
        .execute("DELETE FROM scan_roots WHERE id LIKE 'extra-%'", [])
        .unwrap();
    deliver(db, &ready, now + 5);
    let resumed = db.select_automation_trigger(now + 6).unwrap().0.unwrap();
    assert_eq!(resumed.request_key, frozen.request_key);
}

#[test]
fn pause_oversized_event_discards_claim_and_reenable_requires_a_fresh_baseline() {
    let f = Fixture::new();
    f.set_watcher_roots(vec![watcher_root_setting("root", "/tmp")]);
    let db = f.db();
    let event = intent(
        &f,
        trigger(json!({"version":2,"kind":"managed_scope_change"})),
    );
    revise_root(db, "root", 1);
    assert_eq!(db.select_automation_trigger(100).unwrap().1, Some(105));
    let stale = db.select_automation_trigger(105).unwrap().0.unwrap();
    exceed_event_scope_limit(db);
    let toggle = |expected_revision, enabled| {
        db.set_automation_intent_enabled(AutomationIntentEnabledV1 {
            intent_id: event.id.clone(),
            expected_revision,
            enabled,
        })
    };
    let paused = toggle(event.revision, false).expect("allow pause even when the scope grew");
    assert!(!paused.enabled);
    assert!(matches!(
        toggle(paused.revision, true),
        Err(crate::db::DbError::Validation(code)) if code == "automation_trigger_scope_too_large"
    ));
    let current = db.get_automation_intent(&event.id).unwrap();
    assert_eq!(current.revision, paused.revision);
    assert!(!current.enabled);
    db.conn()
        .unwrap()
        .execute("DELETE FROM scan_roots WHERE id LIKE 'extra-%'", [])
        .unwrap();
    revise_root(db, "root", 2);
    assert!(db.run_automation_intent_automatic(&stale).is_err());
    assert!(db.select_automation_trigger(110).unwrap().0.is_none());
    assert!(toggle(paused.revision, true).unwrap().enabled);
    assert!(db.select_automation_trigger(111).unwrap().1.is_none());
    assert!(db.select_automation_trigger(116).unwrap().0.is_none());
    revise_root(db, "root", 3);
    assert_eq!(db.select_automation_trigger(117).unwrap().1, Some(122));
    let fresh = db.select_automation_trigger(122).unwrap().0.unwrap();
    assert_eq!(fresh.root_revisions.get("root"), Some(&3));
    assert_ne!(fresh.request_key, stale.request_key);
    deliver(db, &fresh, 122);
    assert_eq!(db.list_automation_runs(None).unwrap().len(), 1);
}

#[test]
fn unavailable_stored_timezone_preserves_due_and_does_not_block_an_independent_schedule() {
    let f = Fixture::new();
    let db = f.db();
    let now = timestamp("2026-10-01T12:00:00Z");
    let unavailable = intent(&f, schedule("UTC", "09:00", &[1, 2, 3, 4, 5, 6, 7]));
    let other = intent(&f, unavailable.trigger.clone());
    force_due(db, &other.id, now + 86400);
    let set_zone = |zone: &str| {
        db.conn().unwrap().execute(
            "UPDATE automation_intents SET trigger_json=json_set(trigger_json,'$.timeZone',?2) WHERE id=?1",
            params![unavailable.id, zone],
        ).unwrap();
    };
    // The stored zone may no longer be available in the current tz database.
    set_zone("Unknown/No_Such_Zone");
    force_due(db, &unavailable.id, now - 10800);
    // Schedule the independent occurrence only after observing the bad one.
    assert!(db.select_automation_trigger(now).unwrap().0.is_none());
    let state = db
        .get_automation_intent(&unavailable.id)
        .unwrap()
        .trigger_state
        .unwrap();
    assert_eq!(state.next_due_at, Some(now - 10800));
    assert_eq!(
        state.last_error_code.as_deref(),
        Some("automation_timezone_invalid")
    );
    force_due(db, &other.id, now - 10800);
    let ready = db.select_automation_trigger(now).unwrap().0.unwrap();
    assert_eq!(ready.intent_id, other.id);
    deliver(db, &ready, now);
    set_zone("UTC");
    let resumed = db.select_automation_trigger(now).unwrap().0.unwrap();
    assert_eq!(resumed.intent_id, unavailable.id);
    assert_eq!(resumed.context["localOccurrence"], "2026-10-01T09:00");
}

#[test]
fn invalid_stored_query_does_not_discard_the_claim_or_block_other_intents() {
    let f = Fixture::new();
    let db = f.db();
    let now = timestamp("2026-10-01T12:00:00Z");
    let broken = intent(&f, schedule("UTC", "09:00", &[1, 2, 3, 4, 5, 6, 7]));
    let other = intent(&f, broken.trigger.clone());
    force_due(db, &other.id, now + 86400);
    force_due(db, &broken.id, now - 10800);
    let frozen = db.select_automation_trigger(now).unwrap().0.unwrap();
    // Valid JSON satisfies the storage constraint but cannot decode as Query V2.
    db.conn()
        .unwrap()
        .execute(
            "UPDATE automation_intents SET scope_query_json='{}' WHERE id=?1",
            [&broken.id],
        )
        .unwrap();
    force_due(db, &other.id, now - 10800);
    let ready = db.select_automation_trigger(now).unwrap().0.unwrap();
    assert_eq!(ready.intent_id, other.id);
    deliver(db, &ready, now);
    let row: (String, String) = db.conn().unwrap().query_row(
        "SELECT claimed_cause_json,last_error_code FROM automation_trigger_state WHERE intent_id=?1",
        [&broken.id], |r| Ok((r.get(0)?, r.get(1)?)),
    ).unwrap();
    assert_eq!(row.0, serde_json::to_string(&frozen).unwrap());
    assert_eq!(row.1, "automation_trigger_invalid");
    assert_eq!(db.list_automation_runs(None).unwrap().len(), 1);
}

#[test]
fn shared_root_read_failure_still_aborts_selection() {
    let f = Fixture::new();
    let db = f.db();
    let event = intent(
        &f,
        trigger(json!({"version":2,"kind":"managed_scope_change"})),
    );
    let other = intent(&f, schedule("UTC", "09:00", &[1, 2, 3, 4, 5, 6, 7]));
    let now = timestamp("2026-10-01T12:00:00Z");
    force_due(db, &other.id, now - 10800);
    db.conn()
        .unwrap()
        .execute(
            "UPDATE scan_roots SET display_name=x'80' WHERE id='root'",
            [],
        )
        .unwrap();
    assert!(matches!(
        db.select_automation_trigger(now),
        Err(crate::db::DbError::Sqlite(
            rusqlite::Error::InvalidColumnType(..)
        ))
    ));
    let claim: Option<String> = db
        .conn()
        .unwrap()
        .query_row(
            "SELECT claimed_cause_json FROM automation_trigger_state WHERE intent_id=?1",
            [&other.id],
            |r| r.get(0),
        )
        .unwrap();
    assert!(claim.is_none());
    assert_ne!(
        db.get_automation_intent(&event.id)
            .unwrap()
            .trigger_state
            .unwrap()
            .last_error_code
            .as_deref(),
        Some("automation_trigger_invalid")
    );
}
