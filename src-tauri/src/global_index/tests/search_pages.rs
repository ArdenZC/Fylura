use super::*;

fn fixture(n: u32) -> Connection {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("
    CREATE TABLE global_volumes(id TEXT PRIMARY KEY,enabled INTEGER,coverage_pending INTEGER,fts_bulk_build INTEGER,platform TEXT,scope_authorization_state TEXT);
    INSERT INTO global_volumes VALUES ('allowed',1,0,0,'windows','authorized'),('denied',1,0,0,'windows','not_authorized');
    CREATE TABLE global_entries(id TEXT PRIMARY KEY,volume_id TEXT,platform_file_id TEXT,name TEXT,name_normalized TEXT,path TEXT,path_normalized TEXT,extension TEXT,is_directory INTEGER,size INTEGER,created_at_fs INTEGER,modified_at_fs INTEGER,file_attributes INTEGER,is_hidden INTEGER,is_system INTEGER,source_provider TEXT,is_stale INTEGER);
    CREATE INDEX ext ON global_entries(extension,modified_at_fs DESC,id) WHERE is_stale=0;
    CREATE INDEX name ON global_entries(name_normalized,modified_at_fs DESC,id) WHERE is_stale=0;
    CREATE TABLE managed_entries(global_entry_id TEXT,managed_scope_id TEXT,enabled INTEGER);
    CREATE TABLE managed_scopes(id TEXT,enabled INTEGER);
    CREATE VIRTUAL TABLE global_entries_fts USING fts5(name,extension,path,tokenize='trigram');
    INSERT INTO global_entries VALUES('000000','denied','','secret.pdf','secret.pdf','/docs','/docs','pdf',0,10,10,10,0,0,0,'test',0);
    ").unwrap();
    db.execute("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<?1)
        INSERT INTO global_entries SELECT printf('%06d',i),'allowed','','a-note.pdf','a-note.pdf','/docs/a-note.pdf','/docs/a-note.pdf','pdf',0,i,CASE WHEN i%2=0 THEN 3 END,CASE WHEN i<=?1/2 THEN 5 END,0,0,0,'test',0 FROM n",[n]).unwrap();
    db
}

#[test]
fn continuation_crosses_candidate_window_with_stable_ties_and_missing_times() {
    let f = SearchFilters {
        extension: Some(".PDF".into()),
        ..Default::default()
    };
    let plan = Plan {
        query: "",
        filters: &f,
        matcher: Matcher::Literal,
    };
    for n in [4095, 4096, 4097, 10000, 100000] {
        let conn = fixture(n);
        let mut p = Position::default();
        let mut next = 1;
        let start = Instant::now();
        loop {
            let (rows, more) = plan.read(&conn, &mut p, 80, |_| true, || false).unwrap();
            assert!(rows.len() <= 80);
            for row in rows {
                assert_eq!(row.id, format!("{next:06}"));
                next += 1;
            }
            if !more {
                break;
            }
        }
        assert_eq!(next, n + 1);
        println!(
            "search_pages hits={n} elapsed_ms={}",
            start.elapsed().as_millis()
        );
    }
}

#[test]
fn denied_batch_does_not_end_query_and_cursor_is_bound_to_scope_and_revision() {
    let db = fixture(5000);
    let f = SearchFilters::default();
    let plan = Plan {
        query: ".pdf",
        filters: &f,
        matcher: Matcher::Literal,
    };
    let mut pos = Position::resume(None, plan.query, &f, "A", 1).unwrap();
    let (page, more) = plan
        .read(&db, &mut pos, 80, |r| r.size > 4096, || false)
        .unwrap();
    assert!(page.is_empty() && more && pos.filtered);
    let token = pos.save().unwrap();
    for (q, r, g) in [("other", "A", 1), (".pdf", "B", 1), (".pdf", "A", 2)] {
        assert!(Position::resume(Some(&token), q, &f, r, g).is_err());
    }
    let mut pos = Position::resume(Some(&token), ".pdf", &f, "A", 1).unwrap();
    loop {
        let (page, more) = plan
            .read(&db, &mut pos, 80, |r| r.size > 4096, || false)
            .unwrap();
        assert!(more);
        if !page.is_empty() {
            assert_eq!(page[0].size, 4097);
            break;
        }
    }
    assert!(plan.read(&db, &mut pos, 80, |_| true, || true).is_err());
}

#[test]
fn filters_apply_before_limit_and_null_creation_is_unknown() {
    let db = fixture(1000);
    let f = SearchFilters {
        kind: Some("file".into()),
        name: Some("NOTE".into()),
        path: Some("/docs".into()),
        source_id: Some("allowed".into()),
        min_size: Some(401),
        max_size: Some(600),
        modified_from: Some(4),
        created_to: Some(3),
        ..Default::default()
    };
    let plan = Plan {
        query: "",
        filters: &f,
        matcher: Matcher::Literal,
    };
    let (rows, more) = plan
        .read(&db, &mut Position::default(), 80, |_| true, || false)
        .unwrap();
    assert!(!more);
    assert_eq!(rows.len(), 50);
    assert_eq!(rows[0].size, 402);
}

#[test]
fn fts_fallback_preserves_order_across_fast_page_boundary() {
    let db = fixture(170);
    db.execute_batch("INSERT INTO global_entries_fts(rowid,name,extension,path) SELECT rowid,name,extension,path FROM global_entries;").unwrap();
    let f = SearchFilters::default();
    let plan = Plan {
        query: "note",
        filters: &f,
        matcher: Matcher::Literal,
    };
    let mut pos = Position {
        bm25: true,
        ..Default::default()
    };
    let (first, more) = plan.read(&db, &mut pos, 80, |_| true, || false).unwrap();
    assert!(more);
    let mut resume = Position::default();
    resume.following_fast_page(&first[79], "note", false);
    let (second, more) = plan.read(&db, &mut resume, 80, |_| true, || false).unwrap();
    assert!(more);
    assert_eq!(second[0].size, 81);
    assert_eq!(second[79].size, 160);
}

#[test]
fn refreshed_mft_ranges_keep_the_indexed_seek_position() {
    let db = fixture(170);
    db.execute_batch(
        "UPDATE global_entries SET source_provider='windows_mft_usn', size=0, created_at_fs=1;",
    )
    .unwrap();
    let f = SearchFilters {
        min_size: Some(50),
        created_from: Some(30),
        modified_from: Some(10),
        ..Default::default()
    };
    let plan = Plan {
        query: "",
        filters: &f,
        matcher: Matcher::Literal,
    };
    let mut pos = Position::default();
    let mut ids = Vec::new();
    for _ in 0..3 {
        let (page, more) = plan
            .read(
                &db,
                &mut pos,
                80,
                |row| {
                    row.size = if row.id == "000001" { 1 } else { 100 };
                    row.created_at_fs = (row.id != "000002").then_some(35);
                    row.modified_at_fs = Some(20);
                    true
                },
                || false,
            )
            .unwrap();
        ids.extend(page.into_iter().map(|row| row.id));
        if !more {
            break;
        }
    }
    assert!(!pos.filtered);
    assert_eq!(
        ids,
        (3..=170).map(|i| format!("{i:06}")).collect::<Vec<_>>()
    );
}
