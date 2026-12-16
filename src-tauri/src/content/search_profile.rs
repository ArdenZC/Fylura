//! Test-only counters. No query, path, filename or denied source reaches IPC.
use super::*;
use std::{cell::Cell, fs};
thread_local! {static STATS: Cell<(usize,usize,usize)> = const {Cell::new((0,0,0))};}
thread_local! {static SQL: Cell<Duration> = const {Cell::new(Duration::ZERO)};}
pub(super) fn sql(time: Duration) {
    SQL.set(SQL.get() + time);
}
pub(super) fn scan() {
    let (n, o, b) = STATS.get();
    STATS.set((n + 1, o, b));
}
pub(super) fn open() {
    let (n, o, b) = STATS.get();
    STATS.set((n, o + 1, b));
}
pub(super) fn read(size: usize) {
    let (n, o, b) = STATS.get();
    STATS.set((n, o, b + size));
}
thread_local! {static TIMES: Cell<[u128;4]> = const {Cell::new([0;4])};}
pub(super) fn phase(index: usize, start: Instant) {
    let mut t = TIMES.get();
    t[index] += start.elapsed().as_nanos();
    TIMES.set(t);
}
fn peak() -> usize {
    use windows_sys::Win32::System::{
        ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        Threading::GetCurrentProcess,
    };
    let mut counters = PROCESS_MEMORY_COUNTERS::default();
    // SAFETY: current process handle, writable struct with matching byte size.
    assert_ne!(
        unsafe {
            GetProcessMemoryInfo(
                GetCurrentProcess(),
                &mut counters,
                std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
            )
        },
        0
    );
    counters.PeakWorkingSetSize
}
#[test]
#[ignore = "Windows real-file profile, 100k files"]
fn live_search_profile() {
    run_profile(false);
}

#[test]
#[ignore = "Windows full traversal, 100k real files"]
fn deep_content_profile() {
    run_profile(true);
}

fn run_profile(deep: bool) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(".tmp-tests")
        .join(format!("fylura-s07-{}", uuid::Uuid::new_v4()));
    let dir = root.join("docs");
    fs::create_dir_all(&dir).unwrap();
    let db = Database::open(root.join("library.sqlite")).unwrap();
    db.conn().unwrap().execute("INSERT INTO scan_roots(id, normalized_path, display_name, source_kind, enabled,health_status,current_generation,revision,needs_reconciliation,created_at,updated_at) VALUES ('perf',?1,'docs','file_library',1,'healthy',1,1,0,1,1)",[dir.to_string_lossy().replace('\\',"/")]).unwrap();
    db.set_content_scope_policy(SetContentScopePolicyRequest {
        version: CONTENT_VERSION,
        root_id: "perf".into(),
        expected_root_revision: 1,
        expected_policy_revision: 0,
        confirmed: true,
        policy: ContentScopePolicyDto {
            root_revision: 1,
            enabled: true,
            local_allowed: true,
            raw_retention_mode: "bounded".into(),
            raw_retention_chars: 128,
            ..default_policy("perf", 1)
        },
    })
    .unwrap();
    let scope = FileLibraryScopeV2::Roots {
        scan_root_ids: vec!["perf".into()],
    };
    let large = format!("largeprobe {}", "a".repeat(4_000_000));
    let large_hash = hash_bytes(&large);
    let mut start = 1;
    for total in [10000, 100000] {
        let mut conn = db.conn().unwrap();
        let tx = conn.transaction().unwrap();
        {
            let mut file=tx.prepare("INSERT INTO files(id,path,name,extension,size,mtime,ctime,is_dir,state_code) VALUES (?1,?2,?3,'txt',?4,?5,1,0,0)").unwrap();
            let mut artifact=tx.prepare("INSERT INTO content_artifacts(id,file_id,scan_root_id,source_size,source_mtime,source_is_dir,source_hash,extractor_family,extractor_version,policy_revision,content_fingerprint,status,summary,keywords_json,provenance_json,revision,created_at,updated_at,text_retained,raw_text) VALUES (?1,?1,'perf',?2,?3,0,?4,'txt','content-extractor-v1',1,?4,'current','summary','[]','{}',1,?5,?5,1,?6)").unwrap();
            let mut index=tx.prepare("INSERT INTO content_artifact_fts(artifact_id,summary,raw_text) VALUES (?1,'summary',?2)").unwrap();
            for n in start..=total {
                let id = n.to_string();
                let name = format!("{n}.txt");
                let path = dir.join(&name);
                let body = if n <= 12 {
                    large.as_str()
                } else if n % 1000 < 10 {
                    "frequent infrequent"
                } else {
                    "frequent"
                };
                fs::write(&path, body).unwrap();
                let mtime = modified_unix_seconds(&path.metadata().unwrap());
                let retained = &body[..body.len().min(128)];
                let hash = if n <= 12 {
                    large_hash.clone()
                } else {
                    hash_bytes(body)
                };
                file.execute(params![
                    id,
                    path.to_string_lossy().replace('\\', "/"),
                    name,
                    body.len() as i64,
                    mtime
                ])
                .unwrap();
                artifact
                    .execute(params![id, body.len() as i64, mtime, hash, n, retained])
                    .unwrap();
                index.execute(params![id, retained]).unwrap();
            }
        }
        tx.commit().unwrap();
        start = total + 1;
        if deep {
            for invalid in [0, 10, 50, 90, 100] {
                conn.execute("UPDATE content_artifacts SET source_hash = CASE WHEN CAST(id AS INTEGER)%10 < ?1 THEN 'changed' ELSE content_fingerprint END",[invalid/10]).unwrap();
                let request = ContentArtifactPageRequest {
                    query: String::new(),
                    scope: scope.clone(),
                    expected_library_revision: current_library_revision(&conn).unwrap(),
                    expected_content_revision: current_content_revision(&conn).unwrap(),
                    limit: 100,
                    cursor: None,
                };
                for term in ["absent", "largeprobe", "infrequent", "frequent"] {
                    let mut req = request.clone();
                    req.query = term.to_string();
                    if term == "largeprobe" {
                        req.limit = 3;
                    }
                    let mut seen = HashSet::new();
                    let start = Instant::now();
                    for page in 1..=total + 1 {
                        STATS.set((0, 0, 0));
                        SQL.set(Duration::ZERO);
                        TIMES.set([0; 4]);
                        let clock = Instant::now();
                        let result = db.query_content_artifacts(req.clone());
                        let elapsed = clock.elapsed().as_micros();
                        let (n, o, b) = STATS.get();
                        let sql = SQL.get().as_micros();
                        let (count, state) = match result {
                            Ok(data) => {
                                for hit in &data.artifacts {
                                    assert!(seen.insert(hit.file_id.clone()));
                                    assert!(
                                        hit.file_id.parse::<i32>().unwrap() % 10 >= invalid / 10
                                    );
                                }
                                if data.verification_pending {
                                    assert!(data
                                        .next_cursor
                                        .as_deref()
                                        .unwrap()
                                        .starts_with("verify:"));
                                    println!("SLICE,{total},{term},{invalid},{page}");
                                }
                                req.cursor = data.next_cursor;
                                (
                                    data.artifacts.len(),
                                    if req.cursor.is_none() { "end" } else { "more" },
                                )
                            }
                            Err(err) if clock.elapsed() >= Duration::from_secs(30) => {
                                eprintln!("deadline: {err}");
                                (0, "deadline")
                            }
                            Err(err) => panic!("unexpected failure {err}"),
                        };
                        let [pool, policy, path, read_hash] = TIMES.get();
                        println!("TIMES,{pool},{policy},{path},{read_hash}");
                        println!("DEEP,{total},{term},{invalid},{page},{count},{n},{o},{b},{sql},{elapsed},{},{},{state}",start.elapsed().as_micros(),peak());
                        if state != "more" {
                            if state == "end" {
                                let expected = (1..=total)
                                    .filter(|id| {
                                        id % 10 >= invalid / 10
                                            && match term {
                                                "largeprobe" => *id <= 12,
                                                "frequent" => *id > 12,
                                                "infrequent" => *id > 12 && id % 1000 < 10,
                                                _ => false,
                                            }
                                    })
                                    .count();
                                assert_eq!(seen.len(), expected);
                            }
                            break;
                        }
                    }
                }
            }
            let token = CancellationToken::new();
            let cancel_req = ContentArtifactPageRequest {
                query: "frequent".into(),
                scope: scope.clone(),
                expected_library_revision: current_library_revision(&conn).unwrap(),
                expected_content_revision: current_content_revision(&conn).unwrap(),
                limit: 100,
                cursor: None,
            };
            std::thread::scope(|t| {
                let stop = t.spawn(|| {
                    std::thread::sleep(Duration::from_millis(10));
                    token.cancel();
                    Instant::now()
                });
                assert!(
                    matches!(db.search_page(cancel_req,&token), Err(DbError::Validation(s)) if s=="content_query_cancelled")
                );
                println!(
                    "CANCEL,{total},{}",
                    stop.join().unwrap().elapsed().as_micros()
                );
            });
            continue;
        }
        for invalid in [0, 10, 50, 90] {
            conn.execute("UPDATE content_artifacts SET source_hash = CASE WHEN CAST(id AS INTEGER)>12 AND CAST(id AS INTEGER)%10 < ?1 THEN 'changed' ELSE content_fingerprint END",[invalid/10]).unwrap();
            let library = current_library_revision(&conn).unwrap();
            let catalog = current_content_revision(&conn).unwrap();
            if invalid == 0 {
                for run in 1..=5 {
                    let token = CancellationToken::new();
                    let request = ContentArtifactPageRequest {
                        query: "frequent".into(),
                        scope: scope.clone(),
                        expected_library_revision: library,
                        expected_content_revision: catalog,
                        limit: 100,
                        cursor: None,
                    };
                    let latency = std::thread::scope(|threads| {
                        let stopper = threads.spawn(|| {
                            std::thread::sleep(Duration::from_millis(5));
                            let t = Instant::now();
                            token.cancel();
                            t
                        });
                        assert!(db.search_page(request, &token).is_err());
                        let finished = Instant::now();
                        finished.duration_since(stopper.join().unwrap()).as_micros()
                    });
                    println!("CANCEL,{total},{run},{latency}");
                }
            }
            for keyword in ["frequent", "infrequent", "largeprobe"] {
                if keyword == "largeprobe" && invalid != 0 {
                    continue;
                }
                for run in 1..=5 {
                    STATS.set((0, 0, 0));
                    let begin = Instant::now();
                    let mut cursor = None;
                    let mut first = 0;
                    let mut count = 0;
                    for page in 1..=2 {
                        let result = db
                            .query_content_artifacts(ContentArtifactPageRequest {
                                query: keyword.into(),
                                scope: scope.clone(),
                                expected_library_revision: library,
                                expected_content_revision: catalog,
                                limit: 10,
                                cursor,
                            })
                            .unwrap();
                        if page == 1 {
                            first = begin.elapsed().as_micros();
                        }
                        count += result.artifacts.len();
                        cursor = result.next_cursor;
                        if cursor.is_none() {
                            break;
                        }
                    }
                    let elapsed = begin.elapsed().as_micros();
                    let (n, o, b) = STATS.get();
                    assert!(count > 0 && o > 0 && b > 0);
                    println!("PROFILE,{total},{keyword},{invalid},{run},{count},{n},{o},{b},{first},{elapsed},{}",peak());
                }
            }
        }
    }
    drop(db);
    fs::remove_dir_all(root).unwrap();
}
