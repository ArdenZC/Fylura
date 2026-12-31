use super::*;

#[test]
fn compound_extension_uses_binary_index_without_losing_case_variants_or_or_branches() {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "CREATE TABLE files(extension TEXT NOT NULL, is_dir INTEGER NOT NULL, size INTEGER);
         CREATE INDEX idx_files_extension ON files(extension);
         INSERT INTO files VALUES ('other',0,12),('other',0,5);",
    )
    .unwrap();
    for (expected, spelling, indexed) in [
        ("mp4", "Mp4", true),
        ("mp3", "MP3", true),
        ("m4a", "M4a", true),
        ("jsonl", "JsOnL", true),
        ("ipynb", "iPyNb", true),
        ("7z", "7Z", true),
        ("sqlite3", "SqLiTe3", true),
        ("mkv", "MKv", true),
        ("lock", "LocK", true),
        ("éxt", "ÉXT", false),
        ("abcdefgh", "AbCdEfGh", false),
    ] {
        conn.execute("DELETE FROM files WHERE extension <> 'other'", [])
            .unwrap();
        conn.execute(
            "INSERT INTO files VALUES (?1,0,12), (?1,0,5), (?1,1,12), (?2,0,12)",
            params![spelling, expected],
        )
        .unwrap();
        let mut draft = extension_draft(None);
        draft.groups[0].conditions[0].value = Value::String(expected.into());
        draft.groups[0].conditions.push(RuleConditionDraftV2 {
            field: "size".into(),
            operator: "greaterThan".into(),
            value: Value::Number(10.into()),
        });
        for (op, count) in [("AND", 2), ("OR", 5)] {
            draft.groups[0].operator = op.into();
            let candidate = canonicalize_rule_draft_v2(draft.clone()).unwrap().candidate;
            let compiled = compile_candidate_predicate(&conn, &candidate).unwrap();
            let sql = format!("SELECT COUNT(*) FROM files f WHERE {}", compiled.sql);
            let actual: i64 = conn
                .query_row(&sql, params_from_iter(&compiled.params), |r| r.get(0))
                .unwrap();
            assert_eq!(actual, count, "{expected} {op}");
            if op == "AND" && indexed {
                let plan: String = conn
                    .query_row(
                        &format!("EXPLAIN QUERY PLAN {sql}"),
                        params_from_iter(&compiled.params),
                        |r| r.get(3),
                    )
                    .unwrap();
                assert!(plan.contains("idx_files_extension"), "{expected}: {plan}");
            }
        }
    }
}

fn preview(db: &Database, proposal: &RuleProposalDto) -> RuleProposalImpactDto {
    db.preview_rule_proposal(PreviewRuleProposalRequest {
        proposal_id: proposal.id.clone(),
        expected_proposal_revision: proposal.revision,
        scope: FileLibraryScopeV2::AllEnabledRoots,
        page_size: 1,
    })
    .unwrap()
}

fn apply_and_enable(db: &Database, impact: &RuleProposalImpactDto) -> RuleMutationResultV2 {
    let applied = db
        .apply_rule_proposal(ApplyRuleProposalRequest {
            proposal_id: impact.proposal_id.clone(),
            expected_proposal_revision: impact.proposal_revision,
            expected_catalog_revision: impact.catalog_revision,
            expected_target_rule_revision: None,
            preview_fingerprint: impact.preview_fingerprint.clone(),
            confirmed: true,
        })
        .unwrap();
    assert!(!applied.rule.rule.enabled);
    toggle(db, &applied.rule, applied.catalog_revision, true)
}

fn toggle(db: &Database, rule: &UserRuleV2, revision: i64, enabled: bool) -> RuleMutationResultV2 {
    db.set_user_rule_enabled_v2(SetUserRuleEnabledV2Request {
        rule_id: rule.rule.id.clone(),
        expected_rule_revision: rule.revision,
        expected_catalog_revision: revision,
        enabled,
    })
    .unwrap()
}

fn execute(db: &Database, revision: i64) {
    db.execute_rules_for_scope_v2(ExecuteRulesForScopeV2Request {
        scope: FileLibraryScopeV2::AllEnabledRoots,
        mode: RuleExecutionMode::AllChangedOrRuleChanged,
        expected_catalog_revision: revision,
        confirmed: true,
    })
    .unwrap();
}

#[test]
fn exact_unicode_impact_and_execution_match_beyond_the_sample() {
    let (db, path) = test_database();
    seed_managed_pdf(&db);
    for (id, name, ext, stored_type) in [
        ("a", "ÉTUDE.pdf", "pdf", "Other"),
        ("b", "ÉTUDE-plan.pdf", "PDF", ""),
        ("c", "ÉTUDE-photo.png", "png", "Other"),
        ("d", "ÉTUDE-image.pdf", "pdf", "Image"),
    ] {
        db.insert_file(InsertFileRequest {
            id: id.into(),
            name: name.into(),
            path: format!("/managed/{name}"),
            extension: ext.into(),
            size: 100,
            mtime: 100,
            ctime: 100,
            is_dir: false,
            state_code: 0,
        })
        .unwrap();
        db.conn()
            .unwrap()
            .execute(
                "UPDATE files SET file_type = ?1 WHERE id = ?2",
                params![stored_type, id],
            )
            .unwrap();
    }
    let mut draft = extension_draft(None);
    draft.groups[0].conditions = [
        ("name", "startsWith", Value::String("étude".into())),
        ("file_type", "is", Value::String("Document".into())),
        ("size", "equals", Value::Number(100.into())),
    ]
    .into_iter()
    .map(|(field, operator, value)| RuleConditionDraftV2 {
        field: field.into(),
        operator: operator.into(),
        value,
    })
    .collect();
    let proposal = create_and_finalize(&db, "Classify 100 byte étude documents as Work", draft);
    let impact = preview(&db, &proposal);
    assert_eq!(impact.impact_state, "exact");
    assert_eq!(impact.matched_count, Some(2));
    assert_eq!(impact.sample_rows.len(), 1);
    assert_eq!(impact.sample_rows[0].after_purpose.as_deref(), Some("Work"));
    let enabled = apply_and_enable(&db, &impact);
    execute(&db, enabled.catalog_revision);
    let matched: String = db.conn().unwrap().query_row(
        "SELECT group_concat(id, ',') FROM (SELECT id FROM files WHERE purpose='Work' ORDER BY id)",
        [], |row| row.get(0)).unwrap();
    assert_eq!(matched, "a,b");
    drop(db);
    let _ = std::fs::remove_file(path);
}

#[test]
fn tied_proposal_preserves_both_ranked_rule_ids_after_enable() {
    let (db, path) = test_database();
    seed_managed_pdf(&db);
    let mut first = extension_draft(None);
    first.name = "Existing project".into();
    first.action.purpose = Some("Project".into());
    let created = db
        .create_user_rule_v2(CreateUserRuleV2Request {
            version: 2,
            request_id: "first".into(),
            expected_catalog_revision: 1,
            draft: first,
        })
        .unwrap();
    toggle(&db, &created.rule, created.catalog_revision, true);
    let proposal = create_and_finalize(&db, "Organize PDF files as Work", extension_draft(None));
    let impact = preview(&db, &proposal);
    let sample = &impact.sample_rows[0];
    let enabled = apply_and_enable(&db, &impact);
    execute(&db, enabled.catalog_revision);
    let (markers, purpose): (String, String) = db
        .conn()
        .unwrap()
        .query_row(
            "SELECT matched_rules, purpose FROM files WHERE id='proposal-file'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    let markers: Vec<String> = serde_json::from_str(&markers).unwrap();
    assert_eq!(markers.len(), 2);
    assert_eq!(markers.first(), sample.after_winner_rule.as_ref());
    assert_eq!(markers.get(1), sample.after_runner_rule.as_ref());
    assert_eq!(Some(&purpose), sample.after_purpose.as_ref());
    drop(db);
    let _ = std::fs::remove_file(path);
}

#[test]
fn recomputation_removes_retired_rule_targets_and_preserves_confirmations() {
    let (db, path) = test_database();
    seed_managed_pdf(&db);
    db.conn()
        .unwrap()
        .execute_batch(
            "INSERT INTO files (id,path,name,extension,size,mtime,ctime,is_dir,state_code)
         VALUES ('confirmed','/managed/confirmed.pdf','confirmed.pdf','pdf',100,100,100,0,0)",
        )
        .unwrap();
    let mut draft = extension_draft(Some("Move"));
    draft.action.target_template = Some("Reports".into());
    draft.action.context = Some("Reports".into());
    let proposal = create_and_finalize(&db, "Move PDF files to Reports as Work", draft);
    let enabled = apply_and_enable(&db, &preview(&db, &proposal));
    execute(&db, enabled.catalog_revision);
    let facts = |id: &str| -> (String, String, String, String) {
        db.conn().unwrap().query_row(
            "SELECT purpose, context, suggested_action, suggested_target_path FROM files WHERE id=?1",
            [id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))).unwrap()
    };
    let initial = facts("proposal-file");
    assert_eq!(initial.2, "Move");
    assert!(initial.3.ends_with("/Reports"));
    let confirmed = facts("confirmed");
    db.conn().unwrap().execute(
        "UPDATE files SET matched_rules=json_insert(matched_rules, '$[#]', 'user_confirmed') WHERE id='confirmed'",
        []).unwrap();
    let disabled = toggle(&db, &enabled.rule, enabled.catalog_revision, false);
    execute(&db, disabled.catalog_revision);
    let neutral = (
        "Unknown".into(),
        String::new(),
        "Keep".into(),
        String::new(),
    );
    assert_eq!(facts("proposal-file"), neutral);
    assert_eq!(facts("confirmed"), confirmed);
    let enabled = toggle(&db, &disabled.rule, disabled.catalog_revision, true);
    execute(&db, enabled.catalog_revision);
    assert_eq!(facts("proposal-file"), initial);
    let deleted = db
        .delete_user_rule_v2(DeleteUserRuleV2Request {
            rule_id: enabled.rule.rule.id,
            expected_rule_revision: enabled.rule.revision,
            expected_catalog_revision: enabled.catalog_revision,
            confirmed: true,
        })
        .unwrap();
    execute(&db, deleted.revision);
    assert_eq!(facts("proposal-file"), neutral);
    assert_eq!(facts("confirmed"), confirmed);
    drop(db);
    let _ = std::fs::remove_file(path);
}
