use super::*;

fn extract(archive: &Path, dest: &Path, policy: ZipConflictPolicy) -> Result<Vec<PathBuf>, String> {
    extract_zip(
        archive,
        &zip_source(archive).identity,
        dest,
        false,
        policy,
        &AtomicBool::new(false),
        |_| {},
    )
}

#[test]
fn repetitive_input_round_trips_without_relaxing_the_extraction_limit() {
    let temp = TestDir::new("repetitive");
    let source = temp.path().join("zeros.bin");
    let archive = temp.path().join("zeros.zip");
    let dest = temp.path().join("out");
    fs::create_dir(&dest).unwrap();
    let zeros = vec![0; 8 * 1024 * 1024];
    fs::write(&source, &zeros).unwrap();
    create_zip(
        &[zip_source(&source)],
        &archive,
        6,
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert!(fs::metadata(&archive).unwrap().len() < zeros.len() as u64 / 100);
    let files = extract(&archive, &dest, ZipConflictPolicy::Skip).unwrap();
    assert_eq!(files, [dest.join("zeros.bin")]);
    assert_eq!(fs::read(&files[0]).unwrap(), zeros);
}

#[test]
fn skip_reuses_verified_directories_and_skips_only_occupied_leaves_or_blocked_trees() {
    let temp = TestDir::new("skip-directories");
    let archive = temp.path().join("files.zip");
    let dest = temp.path().join("out");
    let docs = dest.join("Docs/nested");
    fs::create_dir_all(&docs).unwrap();
    fs::write(docs.join("existing.txt"), b"original").unwrap();
    fs::write(dest.join("blocked"), b"file").unwrap();
    write_zip(
        &archive,
        &[
            ("Docs/nested/existing.txt", b"changed"),
            ("Docs/nested/new.txt", b"new"),
            ("blocked/no.txt", b"blocked"),
        ],
    );
    let files = extract(&archive, &dest, ZipConflictPolicy::Skip).unwrap();
    assert_eq!(files, [docs.join("new.txt")]);
    assert_eq!(fs::read(docs.join("existing.txt")).unwrap(), b"original");
    assert_eq!(fs::read(&files[0]).unwrap(), b"new");
    assert_eq!(fs::read(dest.join("blocked")).unwrap(), b"file");
}

#[cfg(unix)]
#[test]
fn skip_never_reuses_a_symlinked_parent() {
    let temp = TestDir::new("skip-link");
    let archive = temp.path().join("files.zip");
    let dest = temp.path().join("out");
    fs::create_dir(&dest).unwrap();
    std::os::unix::fs::symlink(temp.path(), dest.join("link")).unwrap();
    write_zip(&archive, &[("link/escaped.txt", b"unsafe")]);
    assert!(extract(&archive, &dest, ZipConflictPolicy::Skip)
        .unwrap()
        .is_empty());
    assert!(!temp.path().join("escaped.txt").exists());
}

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn mixed_case_directories_share_one_mapping_for_both_policies() {
    let temp = TestDir::new("mixed-case-directories");
    let archive = temp.path().join("files.zip");
    write_zip(&archive, &[("Docs/A.txt", b"a"), ("docs/B.txt", b"b")]);
    for policy in [ZipConflictPolicy::KeepBoth, ZipConflictPolicy::Skip] {
        let dest = temp.path().join(format!("{policy:?}"));
        fs::create_dir_all(dest.join("Docs")).unwrap();
        let mapped = dest.join(if policy == ZipConflictPolicy::Skip {
            "Docs"
        } else {
            "Docs (2)"
        });
        let files = extract(&archive, &dest, policy).unwrap();
        assert_eq!(files, [mapped.join("A.txt"), mapped.join("B.txt")]);
        assert_eq!(fs::read(&files[0]).unwrap(), b"a");
        assert_eq!(fs::read(&files[1]).unwrap(), b"b");
    }
}

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn case_variant_file_as_parent_is_rejected_before_any_publication() {
    let temp = TestDir::new("mixed-case-types");
    let archive = temp.path().join("files.zip");
    let dest = temp.path().join("out");
    fs::create_dir(&dest).unwrap();
    write_zip(
        &archive,
        &[
            ("first.txt", b"first"),
            ("Config", b"file"),
            ("config/app.json", b"child"),
        ],
    );
    assert_eq!(
        extract(&archive, &dest, ZipConflictPolicy::KeepBoth).unwrap_err(),
        "zip_entry_type_mismatch"
    );
    assert_eq!(fs::read_dir(&dest).unwrap().count(), 0);
}
