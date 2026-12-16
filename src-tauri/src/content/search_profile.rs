//! Test-only counters. No query, path, filename or denied source reaches IPC.
use super::*;
use std::{cell::Cell, fs};
thread_local! {static STATS: Cell<(usize,usize,usize)> = const {Cell::new((0,0,0))};}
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
    let root = std::env::temp_dir().join(format!("fylura-s07-{}", uuid::Uuid::new_v4()));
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
