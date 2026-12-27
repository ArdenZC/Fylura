use super::*;

fn fixture(n: u32) -> Connection {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("
    CREATE TABLE global_volumes(id TEXT PRIMARY KEY,enabled INTEGER,coverage_pending INTEGER,fts_bulk_build INTEGER,platform TEXT,scope_authorization_state TEXT);
    INSERT INTO global_volumes VALUES ('allowed',1,0,0,'windows','authorized'),('denied',1,0,0,'windows','not_authorized');
    CREATE TABLE global_entries(id TEXT PRIMARY KEY,volume_id TEXT,platform_file_id TEXT,name TEXT,name_normalized TEXT,path TEXT,path_normalized TEXT,extension TEXT,is_directory INTEGER,size INTEGER,created_at_fs INTEGER,modified_at_fs INTEGER,file_attributes INTEGER,is_hidden INTEGER,is_system INTEGER,source_provider TEXT,is_stale INTEGER);
    CREATE INDEX idx_global_entries_active_extension_order ON global_entries(extension,modified_at_fs DESC,id) WHERE is_stale=0;
    CREATE INDEX idx_global_entries_active_name_order ON global_entries(name_normalized,modified_at_fs DESC,id) WHERE is_stale=0;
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
fn unicode_exact_name_keeps_its_tier_across_fast_page_and_continuation() {
    let db = fixture(81);
    for exact in [80, 81] {
        db.execute(
            "UPDATE global_entries SET name=CASE WHEN size=?1 THEN 'café' ELSE 'café'||id END,
             extension='',modified_at_fs=1000-size WHERE volume_id='allowed'",
            [exact],
        )
        .unwrap();
        db.execute_batch("UPDATE global_entries SET name_normalized=name")
            .unwrap();
        for query in ["CAFÉ", "café"] {
            let mut rows = search::search_global_entries_on_connection(&db, query, 81, 0).unwrap();
            assert_eq!(rows.len(), 81);
            rows.truncate(80);
            let mut pos = Position::default();
            pos.following_fast_page(rows.last().unwrap(), query, false);
            let plan = Plan {
                query,
                filters: &SearchFilters::default(),
                matcher: Matcher::Literal,
            };
            let (tail, more) = plan.read(&db, &mut pos, 80, |_| true, || false).unwrap();
            assert!(!more);
            rows.extend(tail);
            let expected = std::iter::once(exact)
                .chain((1..=81).filter(|n| *n != exact))
                .collect::<Vec<_>>();
            assert_eq!(rows.iter().map(|r| r.size).collect::<Vec<_>>(), expected);
        }
    }
}

#[test]
fn location_matches_unicode_and_separators_in_persisted_and_overlay_rows() {
    let db = fixture(4);
    db.execute_batch(
        r"UPDATE global_entries SET path=CASE size
        WHEN 1 THEN '/Users/Alice/École/notes.pdf'
        WHEN 2 THEN 'C:\Users\Alice\École\notes.pdf'
        WHEN 3 THEN '/Users/Alice/École/notes.pdf'
        ELSE '/Users/Alice/Elsewhere/notes.pdf' END;
        UPDATE global_entries SET path_normalized=CASE size WHEN 2 THEN lower(path) ELSE path END;",
    )
    .unwrap();
    let all = Plan {
        query: "",
        filters: &SearchFilters::default(),
        matcher: Matcher::Literal,
    };
    let overlay = MixedRows(
        all.batch(&db, &Position::default(), 4)
            .unwrap()
            .into_iter()
            .filter(|r| r.size >= 3)
            .collect(),
    );
    db.execute_batch("DELETE FROM global_entries WHERE size IN (3,4)")
        .unwrap();
    for path in ["ALICE/éCOLE", r"alice\École"] {
        let filters = SearchFilters {
            path: Some(path.into()),
            ..Default::default()
        };
        let plan = Plan {
            filters: &filters,
            query: "",
            matcher: Matcher::Literal,
        };
        let mut pos = Position::default();
        let (rows, more) = plan
            .read_combined(&db, &mut pos, 80, |_| true, || false, Some(&overlay))
            .unwrap();
        assert!(!more && !pos.filtered);
        assert_eq!(rows.iter().map(|r| r.size).collect::<Vec<_>>(), [1, 2, 3]);
    }
}

#[test]
fn sparse_location_filters_before_candidate_budget_and_resumes_with_the_same_key() {
    let db = fixture(4200);
    db.execute_batch(
        "UPDATE global_entries SET path='/Users/Alice/Documents/'||id,
        path_normalized='/Users/Alice/Documents/'||id WHERE size>=4199",
    )
    .unwrap();
    let filters = SearchFilters {
        path: Some("alice/documents".into()),
        ..Default::default()
    };
    let plan = Plan {
        query: "",
        filters: &filters,
        matcher: Matcher::Literal,
    };
    let mut pos = Position::default();
    for size in [4199, 4200] {
        let (rows, more) = plan.read(&db, &mut pos, 1, |_| true, || false).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].size, size);
        assert_eq!(more, size == 4199);
        assert!(!pos.filtered);
    }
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
fn short_dotted_unicode_extension_uses_the_same_key_on_both_pages() {
    let db = fixture(81);
    db.execute(
        "UPDATE global_entries SET name='file.İ', name_normalized='file.'||?1,
         extension=?1 WHERE volume_id='allowed'",
        ["İ".to_lowercase()],
    )
    .unwrap();
    assert_single_tail(&db, ".İ");
}

#[test]
fn fts_continuation_preserves_literal_when_lowercase_expands() {
    let db = fixture(81);
    db.execute(
        "UPDATE global_entries SET name='prefix-İST-'||id, name_normalized=?1||id
         WHERE volume_id='allowed'",
        ["prefix-İST-".to_lowercase()],
    )
    .unwrap();
    db.execute_batch(
        "INSERT INTO global_entries_fts(rowid,name,extension,path)
         SELECT rowid,name,extension,path FROM global_entries;",
    )
    .unwrap();
    assert_single_tail(&db, "İST");
}

fn assert_single_tail(db: &Connection, query: &str) {
    let plan = Plan {
        query,
        filters: &SearchFilters::default(),
        matcher: Matcher::Literal,
    };
    let rows = search::search_global_entries_on_connection(db, plan.query, 81, 0).unwrap();
    assert_eq!(rows.len(), 81);
    let mut pos = Position::default();
    pos.following_fast_page(&rows[79], plan.query, false);
    let (tail, more) = plan.read(db, &mut pos, 80, |_| true, || false).unwrap();
    assert!(!more);
    assert_eq!(tail.len(), 1);
    assert_eq!(tail[0].id, rows[80].id);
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

#[test]
#[ignore = "explicit 1M professional search component profile"]
fn million_professional_search() {
    let conn = fixture(1_000_000);
    let start = Instant::now();
    conn.execute_batch("UPDATE global_entries SET modified_at_fs=1000001-size,name=CASE WHEN size=1000000 THEN '重庆Lab-final.pdf' WHEN size%100000=0 THEN '教学Lab.pdf' ELSE 'ordinary-data.pdf' END;
        CREATE INDEX modified ON global_entries(modified_at_fs DESC);").unwrap();
    println!(
        "professional rows=1000000 prepare_ms={}",
        start.elapsed().as_millis()
    );
    for (mode, query, expected) in [
        ("pinyin", "chongqingLAB", 1),
        ("pinyin", "ChongqLAB", 1),
        ("pinyin", "c庆LAB", 1),
        ("initials", "zqlab", 1),
        ("initials", "jxlAB", 9),
        ("regex", r"^重庆Lab-final\.pdf$", 1),
        ("wildcard", "*Lab*.pdf", 10),
        ("boolean", "Lab AND NOT final", 9),
        ("terms", "missing keyword", 0),
    ] {
        let f = SearchFilters {
            mode: Some(mode.into()),
            min_size: Some(1),
            path: Some("docs".into()),
            kind: Some("file".into()),
            ..Default::default()
        };
        let plan = Plan {
            query,
            filters: &f,
            matcher: Matcher::compile(query, &f).unwrap(),
        };
        let start = Instant::now();
        let mut pos = Position::default();
        let mut first = None;
        let mut found = 0;
        let mut pages = 0;
        loop {
            let (rows, more) = plan.read(&conn, &mut pos, 80, |_| true, || false).unwrap();
            pages += 1;
            if !rows.is_empty() {
                first.get_or_insert(start.elapsed().as_millis());
            }
            found += rows.len();
            if !more {
                break;
            }
        }
        println!("professional mode={mode} query={query} matches={found} first_ms={first:?} full_ms={} pages={pages}",start.elapsed().as_millis());
        assert_eq!(found, expected);
    }
}

struct MixedRows(Vec<GlobalSearchResult>);
impl Overlay for MixedRows {
    fn next_rows(
        &self,
        _: Option<(&str, u8)>,
        after: Option<(Option<i64>, &str)>,
        count: usize,
        _: &dyn Fn() -> bool,
    ) -> Result<Vec<GlobalSearchResult>, String> {
        Ok(self
            .0
            .iter()
            .filter(|r| {
                after.is_none_or(|(time, id)| {
                    r.modified_at_fs < time || (r.modified_at_fs == time && r.id.as_str() > id)
                })
            })
            .take(count)
            .cloned()
            .collect())
    }
}

#[test]
fn mixed_tiers_match_independent_order_with_overlaps_denials_and_null_dates() {
    let db = fixture(4200);
    let f = SearchFilters::default();
    let all = Plan {
        query: "",
        filters: &f,
        matcher: Matcher::Literal,
    };
    let mut expected = Vec::new();
    // Seven independent relevance buckets. All rows tie within each timestamp half.
    let names = [
        "key",
        "key-note",
        "other.key",
        "other.keys",
        "a-key-file",
        "monkey",
        "notes",
    ];
    for (tier, name) in names.iter().enumerate() {
        let ext = name.split_once('.').map_or("", |(_, e)| e);
        db.execute("UPDATE global_entries SET name=?1,name_normalized=?1,extension=?2,path='/key/'||?1,path_normalized='/key/'||?1 WHERE size%7=?3",rusqlite::params![name,ext,tier as i64]).unwrap();
        for i in 1..=4200 {
            if i % 7 == tier && i % 101 != 0 {
                expected.push(format!("{i:06}"));
            }
        }
    }
    let mut rows = all.batch(&db, &Position::default(), 4200).unwrap();
    rows.retain(|r| r.size % 2 == 1 || r.size % 20 == 0);
    let overlay = MixedRows(rows);
    db.execute_batch("DELETE FROM global_entries WHERE size%2=1;
    INSERT INTO global_entries_fts(rowid,name,extension,path) SELECT rowid,name,extension,path FROM global_entries;").unwrap();
    let mut pos = Position::default();
    let mut actual = Vec::new();
    let plan = Plan {
        query: "key",
        ..all
    };
    loop {
        let (rows, more) = plan
            .read_combined(
                &db,
                &mut pos,
                37,
                |r| r.size % 101 != 0,
                || false,
                Some(&overlay),
            )
            .unwrap();
        actual.extend(rows.into_iter().map(|r| r.id));
        if !more {
            break;
        }
    }
    assert_eq!(actual.len(), expected.len());
    assert_eq!(actual, expected);
}

#[path = "phonetic_probe.rs"]
mod phonetic_probe;
