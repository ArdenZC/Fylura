use super::*;

fn interrupt(db: &Database, blocked: Slots) {
    let original = stored_ai_settings_json(db).unwrap();
    let settings = stored_ai_settings(db).unwrap().unwrap_or_default();
    let pending = credential_change::encode(&settings, &blocked).unwrap();
    assert!(serde_json::from_str::<AISettings>(&pending).is_err());
    credential_change::stage(
        &mut db.journal_conn().unwrap(),
        original.as_deref(),
        &pending,
    )
    .unwrap();
}

#[test]
fn interrupted_origin_change_cannot_send_new_key_to_old_endpoint() {
    let path = concurrency_test_db_path("pending-main");
    let keys = InMemoryCredentialStore::default();
    let initial = AISettings {
        enabled: true,
        api_key: "first-fixture-value".into(),
        api_key_action: ApiKeyAction::Replace,
        ..Default::default()
    };
    {
        let db = Database::open(&path).unwrap();
        save_ai_settings_with_store(&db, &initial, &keys).unwrap();
        interrupt(&db, Slots::from([None]));
        keys.set("second-fixture-value").unwrap();
        // The process goes away before the new origin is committed.
    }
    let db = Database::open(&path).unwrap();
    let paused = get_ai_settings_with_store(&db, &keys).unwrap();
    assert!(!paused.enabled && !paused.api_key_configured && paused.api_key.is_empty());
    assert_eq!(paused.credential_recovery, Slots::from([None]));
    assert!(automatic_model_settings(paused.clone(), Some(&paused)).is_err());
    let mut request = public_ai_settings(initial.clone());
    request.credential_recovery.clear();
    let resolved =
        get_ai_settings_for_request_with_store(&db, Some(request.clone()), &keys).unwrap();
    assert!(resolved.api_key.is_empty());
    assert!(save_ai_settings_with_store(&db, &request, &keys).is_err());
    let raw = stored_ai_settings_json(&db).unwrap().unwrap();
    assert!(!raw.contains("fixture-value"));
    let repaired = save_ai_settings_with_store(&db, &initial, &keys).unwrap();
    assert!(repaired.credential_recovery.is_empty());
    assert_eq!(
        get_ai_settings_with_store(&db, &keys).unwrap().api_key,
        initial.api_key
    );
    let raw = stored_ai_settings_json(&db).unwrap().unwrap();
    assert!(!raw.contains("fixture-value") && !raw.contains("apiKeyAction"));
    drop(db);
    let _ = std::fs::remove_file(path);
}

#[test]
fn custom_key_cannot_be_inherited_after_interrupted_profile_removal() {
    let path = concurrency_test_db_path("pending-profiles");
    let keys = InMemoryCredentialStore::default();
    let mut profile = profile_settings("alpha", ApiKeyAction::Replace);
    profile.custom_profiles.push(custom_profile("beta"));
    profile.custom_profiles.push(custom_profile("other"));
    {
        let db = Database::open(&path).unwrap();
        save_ai_settings_with_store(&db, &profile, &keys).unwrap();
        keys.set_profile("beta", "beta-test").unwrap();
        keys.set_profile("other", "unaffected-test").unwrap();
        interrupt(
            &db,
            Slots::from([Some("alpha".into()), Some("beta".into())]),
        );
        keys.set_profile("alpha", "new-alpha-test").unwrap();
        keys.delete_profile("beta").unwrap();
    }
    let db = Database::open(&path).unwrap();
    let paused = get_ai_settings_with_store(&db, &keys).unwrap();
    assert!(!paused.api_key_configured);
    assert!(!saved_profile(&paused, "alpha").unwrap().api_key_configured);
    assert!(!saved_profile(&paused, "beta").unwrap().api_key_configured);
    assert!(saved_profile(&paused, "other").unwrap().api_key_configured);
    let request = public_ai_settings(profile);
    let resolved = get_ai_settings_for_request_with_store(&db, Some(request), &keys).unwrap();
    assert!(resolved.api_key.is_empty());
    let mut repair = paused;
    repair.custom_profiles.retain(|p| p.id != "beta");
    repair.api_key_action = ApiKeyAction::Clear;
    save_ai_settings_with_store(&db, &repair, &keys).unwrap();
    assert!(get_ai_settings_with_store(&db, &keys)
        .unwrap()
        .credential_recovery
        .is_empty());
    assert!(keys.get_profile("alpha").unwrap().is_none());
    assert_eq!(
        keys.get_profile("other").unwrap().as_deref(),
        Some("unaffected-test")
    );
    drop(db);
    let _ = std::fs::remove_file(path);
}

#[test]
fn failure_after_key_write_restores_exact_previous_row_and_key() {
    let path = concurrency_test_db_path("binding-rollback");
    let db = Database::open(&path).unwrap();
    let keys = InMemoryCredentialStore::default();
    let mut settings = AISettings {
        api_key: "old-test-value".into(),
        api_key_action: ApiKeyAction::Replace,
        ..Default::default()
    };
    save_ai_settings_with_store(&db, &settings, &keys).unwrap();
    let original = stored_ai_settings_json(&db).unwrap();
    db.conn()
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER fail_final_config BEFORE UPDATE ON app_settings
         WHEN NEW.key='ai_settings_v1' AND json_extract(NEW.value, '$.model')='reject-final'
         BEGIN SELECT RAISE(ABORT,'injected final write failure'); END;",
        )
        .unwrap();
    settings.model = "reject-final".into();
    settings.api_key = "new-test-value".into();
    let err = save_ai_settings_with_store(&db, &settings, &keys).unwrap_err();
    assert!(err.to_string().contains("injected final write failure"));
    assert_eq!(stored_ai_settings_json(&db).unwrap(), original);
    assert_eq!(keys.get().unwrap().as_deref(), Some("old-test-value"));
    drop(db);
    let _ = std::fs::remove_file(path);
}

#[test]
fn failure_to_stage_prevents_any_keyring_write() {
    let path = concurrency_test_db_path("binding-stage");
    let db = Database::open(&path).unwrap();
    let keys = InMemoryCredentialStore::default();
    db.conn()
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER fail_stage BEFORE INSERT ON app_settings
         WHEN NEW.key='ai_settings_v1'
         BEGIN SELECT RAISE(ABORT,'injected staging failure'); END;",
        )
        .unwrap();
    let settings = AISettings {
        api_key: "fixture-key".into(),
        api_key_action: ApiKeyAction::Replace,
        ..Default::default()
    };
    let err = save_ai_settings_with_store(&db, &settings, &keys).unwrap_err();
    assert!(err.to_string().contains("injected staging failure"));
    assert!(keys.get().unwrap().is_none());
    assert!(stored_ai_settings_json(&db).unwrap().is_none());
    drop(db);
    let _ = std::fs::remove_file(path);
}

#[test]
fn abandoned_first_profile_cannot_rebind_its_key_or_block_unrelated_saves() {
    let path = concurrency_test_db_path("pending-new-profile");
    let db = Database::open(&path).unwrap();
    let keys = InMemoryCredentialStore::default();
    interrupt(&db, Slots::from([Some("abandoned".into())]));
    keys.set_profile("abandoned", "unbound-test-key").unwrap();
    let mut profile = profile_settings("abandoned", ApiKeyAction::Preserve);
    profile.api_key.clear();
    assert!(
        get_ai_settings_for_request_with_store(&db, Some(profile.clone()), &keys)
            .unwrap()
            .api_key
            .is_empty()
    );
    assert!(save_ai_settings_with_store(&db, &profile, &keys).is_err());
    let saved = save_ai_settings_with_store(&db, &AISettings::default(), &keys).unwrap();
    assert!(saved.credential_recovery.is_empty());
    assert!(!stored_ai_settings_json(&db)
        .unwrap()
        .unwrap()
        .contains("apiKeyAction"));
    assert!(save_ai_settings_with_store(&db, &profile, &keys).is_err());
    drop(db);
    let _ = std::fs::remove_file(path);
}
