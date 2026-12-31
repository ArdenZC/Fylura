//! Synthetic rows only. No volume, service, file or native authorization is opened.
use super::*;

const OLD: &str = r"Z:\one\Archive[1]%_";
const NEW: &str = r"Z:\two\资料";
const ROOT: &str = "0001000000000020";
const FIRST: &str = "0001000000000011";
const SECOND: &str = "0001000000000012";

fn insert(db: &Connection, file: &str, parent: &str, path: &str, directory: bool) -> String {
    let name = Path::new(path).file_name().unwrap().to_str().unwrap();
    let id = stable_entry_id("v", file, parent, name, path);
    db.prepare_cached(
        "INSERT INTO global_entries VALUES (
            ?1,'v',?2,?3,?4,?4,?5,?6,'',?7,0,NULL,NULL,0,0,0,0,?8,1,'include'
         )",
    )
    .unwrap()
    .execute(params![
        id,
        file,
        parent,
        name,
        path,
        normalize_path(path),
        directory,
        PROVIDER_WINDOWS_MFT_USN
    ])
    .unwrap();
    id
}

fn fixture(new_parent: &str, new_path: &str) -> (Connection, String, String) {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(r"
        CREATE TABLE app_settings(key TEXT PRIMARY KEY, value TEXT);
        CREATE TABLE global_volumes(id TEXT PRIMARY KEY, mount_path TEXT,
            platform TEXT, enabled INTEGER, scope_authorization_state TEXT, provider TEXT,
            coverage_pending INTEGER, journal_cursor TEXT);
        INSERT INTO global_volumes VALUES ('v','Z:\','windows',1,'authorized','windows_mft_usn',0,'42');
        CREATE TABLE global_entries(
            id TEXT PRIMARY KEY, volume_id TEXT, platform_file_id TEXT, parent_platform_file_id TEXT,
            name TEXT, name_normalized TEXT, path TEXT, path_normalized TEXT, extension TEXT,
            is_directory INTEGER, size INTEGER, created_at_fs INTEGER, modified_at_fs INTEGER,
            file_attributes INTEGER, is_hidden INTEGER, is_system INTEGER, is_stale INTEGER,
            source_provider TEXT, last_seen_at INTEGER, scope_decision TEXT);
        CREATE INDEX idx_global_entries_path_normalized ON global_entries(path_normalized);
        CREATE INDEX idx_global_entries_platform_identity ON global_entries(volume_id,platform_file_id,parent_platform_file_id);
    ").unwrap();
    let old = insert(&db, ROOT, FIRST, OLD, true);
    let new = insert(&db, ROOT, new_parent, new_path, true);
    (db, old, new)
}

fn next(plan: &mut RenamePlan, db: &Connection) -> Option<RenameBatch> {
    plan.next_batch(db, Path::new(r"Z:\db\index.db")).unwrap()
}

fn publish(batch: &RenameBatch, db: &Connection) {
    assert!(batch.updates().len() <= PAGE_ROWS);
    for entry in batch.updates() {
        let count = db
            .prepare_cached("UPDATE global_entries SET path=?1,path_normalized=?2 WHERE id=?3")
            .unwrap()
            .execute(params![
                entry.path,
                normalize_path(&entry.path),
                entry.entry_id()
            ])
            .unwrap();
        assert_eq!(count, 1);
    }
    assert!(batch.published(db).unwrap());
}

#[test]
fn large_cross_parent_move_replays_interrupted_pages_without_touching_other_ranges() {
    let (db, old, new) = fixture(SECOND, NEW);
    let sibling = insert(&db, "0001000000000041", FIRST, &format!("{OLD}X"), true);
    let mut expected = Vec::new();
    let sub = "0001000000000039";
    let dir = insert(&db, sub, ROOT, &format!(r"{OLD}\sub"), true);
    expected.push((dir, format!(r"{NEW}\sub")));
    for i in 0..(3 * PAGE_ROWS + 7) {
        let parent = if i % 2 == 0 { ROOT } else { sub };
        let suffix = if i % 2 == 0 {
            format!("f{i}.txt")
        } else {
            format!(r"sub\f{i}.txt")
        };
        let id = insert(
            &db,
            &format!("{:016x}", 100 + i),
            parent,
            &format!(r"{OLD}\{suffix}"),
            false,
        );
        expected.push((id, format!(r"{NEW}\{suffix}")));
    }
    let mut first_run = RenamePlan::start(&db, "v", &old, &new).unwrap().unwrap();
    let first = next(&mut first_run, &db).unwrap();
    assert_eq!(first.updates().len(), PAGE_ROWS);
    assert!(!first.complete);
    assert!(!first.published(&db).unwrap());
    publish(&first, &db);
    drop(first_run); // crash before the next USN request

    let mut replay = RenamePlan::start(&db, "v", &old, &new).unwrap().unwrap();
    let previous = next(&mut replay, &db).unwrap();
    assert_eq!(previous.observations.len(), PAGE_ROWS + 1);
    assert!(previous.updates().is_empty() && !previous.complete);
    assert!(previous.published(&db).unwrap());
    let mut changed = PAGE_ROWS;
    for _ in 0..4 {
        let batch = next(&mut replay, &db).unwrap();
        let decisions = vec![Decision::Include; batch.observations.len()];
        assert!(replay.admits(&batch, &decisions, 1));
        publish(&batch, &db);
        changed += batch.updates().len();
        if batch.complete {
            break;
        }
    }
    assert_eq!(changed, expected.len());
    for (id, expected_path) in expected {
        let row = Database::get_global_entry_on(&db, &id).unwrap().unwrap();
        assert_eq!(row.path, expected_path);
        assert_eq!(row.path_normalized, normalize_path(&expected_path));
    }
    assert_eq!(
        Database::get_global_entry_on(&db, &sibling)
            .unwrap()
            .unwrap()
            .path,
        format!("{OLD}X")
    );
    assert!(
        !Database::get_global_entry_on(&db, &old)
            .unwrap()
            .unwrap()
            .is_stale
    );
    assert_eq!(
        db.query_row("SELECT journal_cursor FROM global_volumes", [], |r| r
            .get::<_, String>(0))
            .unwrap(),
        "42"
    );
}

#[test]
fn case_only_rename_uses_stable_keyset_even_when_the_normalized_key_does_not_change() {
    let new_path = r"Z:\one\archive[1]%_";
    let (db, old, new) = fixture(FIRST, new_path);
    for i in 0..=PAGE_ROWS {
        insert(
            &db,
            &format!("{:016x}", 100 + i),
            ROOT,
            &format!(r"{OLD}\{i}"),
            false,
        );
    }
    let mut plan = RenamePlan::start(&db, "v", &old, &new).unwrap().unwrap();
    let first = next(&mut plan, &db).unwrap();
    assert!(!first.complete);
    publish(&first, &db);
    let last = next(&mut plan, &db).unwrap();
    assert_eq!(last.updates().len(), 1);
    assert!(last.complete);
    publish(&last, &db);
    let count: i64 = db
        .query_row(
            "SELECT count(*) FROM global_entries WHERE instr(path,?1)=1",
            [format!(r"{new_path}\")],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(count, PAGE_ROWS as i64 + 1);
}

#[test]
fn literal_subtree_repair_keeps_child_identity_and_rejects_siblings_or_another_volume() {
    let (db, old, new) = fixture(SECOND, NEW);
    let mut plan = RenamePlan::start(&db, "v", &old, &new).unwrap().unwrap();
    assert!(!same_directory("foreign", &plan.old, &plan.new));
    let id = insert(
        &db,
        "0001000000000041",
        ROOT,
        &format!(r"{OLD}\x.txt"),
        false,
    );
    let batch = next(&mut plan, &db).unwrap();
    let mut child = batch.updates()[0].clone();
    assert_eq!(child.entry_id(), id);
    assert_eq!(child.path, format!(r"{NEW}\x.txt"));
    for path in [format!(r"{OLD}X\x.txt"), format!(r"{OLD}\..\x.txt")] {
        child.path = path;
        assert!(!remap(&mut child, &plan.old, &plan.new));
    }
    assert!(!plan.admits(
        &batch,
        &[Decision::Include, Decision::Undetermined("acl")],
        1
    ));
    assert!(!plan.admits(
        &batch,
        &[Decision::Include, Decision::MinimalAncestor("cache")],
        1
    ));
    assert!(!plan.admits(&batch, &[Decision::Include, Decision::Include], 2));
}

#[test]
fn folded_nested_sibling_cannot_be_remapped_by_normalized_prefix() {
    let (db, old, new) = fixture(SECOND, NEW);
    let mut plan = RenamePlan::start(&db, "v", &old, &new).unwrap().unwrap();
    let path = r"Z:\ONE\Archive[1]%_\nested\private.txt";
    let id = insert(&db, "0001000000000041", "0001000000000039", path, false);
    assert!(next(&mut plan, &db).is_none());
    assert_eq!(
        Database::get_global_entry_on(&db, &id)
            .unwrap()
            .unwrap()
            .path,
        path
    );
}

#[test]
#[ignore = "explicit 100k SQLite subtree profile without native volume access"]
fn profile_100k_incremental_subtree() {
    let (db, old, new) = fixture(SECOND, NEW);
    db.execute_batch("BEGIN").unwrap();
    for i in 0..100_000 {
        insert(
            &db,
            &format!("{:016x}", 100 + i),
            ROOT,
            &format!(r"{OLD}\f{i}.txt"),
            false,
        );
    }
    db.execute_batch("COMMIT").unwrap();
    let start = std::time::Instant::now();
    let mut plan = RenamePlan::start(&db, "v", &old, &new).unwrap().unwrap();
    let (mut changed, mut pages, mut longest) = (0, 0, 0);
    loop {
        let at = std::time::Instant::now();
        let batch = next(&mut plan, &db).unwrap();
        assert!(plan.admits(
            &batch,
            &vec![Decision::Include; batch.observations.len()],
            1
        ));
        db.execute_batch("BEGIN").unwrap();
        publish(&batch, &db);
        db.execute_batch("COMMIT").unwrap();
        changed += batch.updates().len();
        pages += 1;
        longest = longest.max(at.elapsed().as_micros());
        assert!(pages < 300);
        if batch.complete {
            break;
        }
    }
    println!(
        "subtree changed={changed} pages={pages} max_page_us={longest} elapsed_ms={}",
        start.elapsed().as_millis()
    );
    assert_eq!(changed, 100_000);
    let count: i64 = db
        .query_row(
            "SELECT count(*) FROM global_entries WHERE instr(path,?1)=1",
            [format!(r"{NEW}\")],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(count, 100_000);
}

#[test]
fn ambiguous_parents_scope_changes_or_reparse_points_require_recovery() {
    for (parent, path) in [
        (FIRST, NEW),
        (SECOND, r"Z:\one\other"),
        (SECOND, r"Z:\one\Archive[1]%_\inner"),
        (SECOND, r"Z:\$Recycle.Bin\logs"),
    ] {
        let (db, old, new) = fixture(parent, path);
        assert!(RenamePlan::start(&db, "v", &old, &new).unwrap().is_none());
    }
    let (db, old, new) = fixture(SECOND, NEW);
    let child = insert(&db, "0001000000000041", ROOT, &format!(r"{OLD}\x"), true);
    let mut plan = RenamePlan::start(&db, "v", &old, &new).unwrap().unwrap();
    db.execute(
        "UPDATE global_entries SET file_attributes=1024 WHERE id=?1",
        [&child],
    )
    .unwrap();
    assert!(next(&mut plan, &db).is_none());
    db.execute(
        "UPDATE global_entries SET file_attributes=0, scope_decision='undetermined' WHERE id=?1",
        [&child],
    )
    .unwrap();
    assert!(next(&mut plan, &db).is_none());
    db.execute(
        "UPDATE global_volumes SET scope_authorization_state='not_authorized'",
        [],
    )
    .unwrap();
    assert!(RenamePlan::start(&db, "v", &old, &new).unwrap().is_none());
}

#[test]
fn custom_move_revalidates_disjoint_rules_but_never_moves_a_boundary() {
    for (boundary, allowed) in [
        (r"Z:\unrelated", true),
        (r"\\?\z:\ONE", false),
        (r"Z:\two", false),
        (OLD, false),
        (r"z:\one\archive[1]%_\inside", false),
    ] {
        let (db, old, new) = fixture(SECOND, NEW);
        let policy = coverage::CoveragePolicy {
            mode: CoverageMode::Custom,
            rules: vec![coverage::CoverageRule {
                source_id: "v".into(),
                stable_volume_id: "v".into(),
                path: boundary.into(),
                directory_identity: "id".into(),
                include: false,
            }],
            ..Default::default()
        };
        db.execute(
            "INSERT INTO app_settings VALUES ('global_index_coverage_v1',?1)",
            [serde_json::to_string(&policy).unwrap()],
        )
        .unwrap();
        let plan = RenamePlan::start(&db, "v", &old, &new).unwrap();
        assert_eq!(plan.is_some(), allowed, "{boundary}");
        if let Some(mut plan) = plan {
            insert(
                &db,
                "0001000000000041",
                ROOT,
                r"Z:\ONE\archive[1]%_\x",
                false,
            );
            let batch = next(&mut plan, &db).unwrap();
            assert!(batch
                .observations
                .iter()
                .any(|e| e.path == format!(r"{NEW}\x")));
        }
    }
}
#[test]
fn mixed_namespace_subtree_cannot_skip_the_other_key_range() {
    let (db, old, new) = fixture(SECOND, NEW);
    insert(
        &db,
        "0001000000000041",
        ROOT,
        &format!(r"\\?\{OLD}\x"),
        false,
    );
    assert!(RenamePlan::start(&db, "v", &old, &new).unwrap().is_none());
}
