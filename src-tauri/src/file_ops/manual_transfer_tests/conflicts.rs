use super::*;

fn confirm(
    rt: &FileWorkspaceRuntime,
    plan: TransferPreview,
) -> Result<ExecuteMovesRequest, String> {
    rt.take_transfer(TransferExecuteRequest {
        preview_id: plan.id,
        confirmed: true,
    })
}

fn reject(rt: &FileWorkspaceRuntime, plan: TransferPreview, error: &str) {
    assert!(
        plan.rows
            .iter()
            .any(|row| row.error.as_deref() == Some(error)),
        "unexpected rows: {:?}",
        plan.rows.iter().map(|row| &row.error).collect::<Vec<_>>()
    );
    assert_eq!(
        confirm(rt, plan).err().as_deref(),
        Some("operation_preview_stale")
    );
}

fn finish(f: Fixture, rt: FileWorkspaceRuntime) {
    assert!(f.db.get_operation_logs(None).unwrap().is_empty());
    rt.dispose();
    drop(rt);
    f.finish();
}

#[test]
fn browse_directory_merge_rejects_self_ancestors_and_descendants_before_consent() {
    let f = Fixture::new();
    let rt = runtime(&f);
    let parent = f.root.join("input");
    let outer = parent.join("Foo");
    let inner = outer.join("Foo");
    fs::create_dir_all(inner.join("Foo")).unwrap();
    fs::write(outer.join("sibling.txt"), b"outer").unwrap();
    fs::write(inner.join("item.txt"), b"inner").unwrap();
    let outer_id = capture_named(&rt, &parent, "Foo").id;
    let inner_id = capture_named(&rt, &outer, "Foo").id;
    for action in [
        TransferAction::Copy,
        TransferAction::Move,
        TransferAction::Duplicate,
    ] {
        for (id, destination) in [
            (&outer_id, &parent), // merge onto the exact same directory
            (&outer_id, &outer),  // Foo -> Foo/Foo
            (&outer_id, &inner),  // Foo -> Foo/Foo/Foo
            (&inner_id, &parent), // Foo/Foo -> Foo
        ] {
            reject(
                &rt,
                preview_with_overwrite(
                    &rt,
                    vec![id.clone()],
                    destination,
                    action,
                    vec![],
                    vec![],
                    vec![id.clone()],
                ),
                "transfer_directory_into_itself",
            );
        }
    }
    assert_eq!(fs::read(outer.join("sibling.txt")).unwrap(), b"outer");
    assert_eq!(fs::read(inner.join("item.txt")).unwrap(), b"inner");
    assert!(!inner.join("sibling.txt").exists());

    // Renaming the copy to an independent sibling is safe.
    let copy = preview(
        &rt,
        vec![outer_id.clone()],
        &parent,
        TransferAction::Duplicate,
        vec![outer_id],
        vec![],
    );
    let request = confirm(&rt, copy).unwrap();
    assert_eq!(request.operations[0].new_name, "Foo (2)");
    finish(f, rt);
}

#[test]
fn replacement_rejects_same_file_and_hard_links_including_nested_merge_children() {
    let f = Fixture::new();
    let rt = runtime(&f);
    let id = capture(&rt, &f)[0].id.clone();
    let destination = f.root.join("destination");
    let target = destination.join("folder.txt");
    fs::create_dir_all(&target).unwrap();
    fs::hard_link(&f.source, target.join("original.txt")).unwrap();
    fs::write(f.root.join("folder.txt/first.txt"), b"do not move").unwrap();
    let folder_id = capture_named(&rt, &f.root, "folder.txt").id;
    for action in [
        TransferAction::Copy,
        TransferAction::Move,
        TransferAction::Duplicate,
    ] {
        for (ticket, directory) in [
            (&id, f.source.parent().unwrap()),
            (&id, target.as_path()),
            (&folder_id, destination.as_path()),
        ] {
            reject(
                &rt,
                preview_with_overwrite(
                    &rt,
                    vec![ticket.clone()],
                    directory,
                    action,
                    vec![],
                    vec![],
                    vec![ticket.clone()],
                ),
                "transfer_target_exists",
            );
        }
    }
    assert!(!target.join("first.txt").exists());
    assert_eq!(fs::read(&f.source).unwrap(), b"owned fixture");
    assert_eq!(
        fs::read(target.join("original.txt")).unwrap(),
        b"owned fixture"
    );
    finish(f, rt);
}

#[test]
fn merge_confirmation_rejects_rebound_directories_and_late_conflicts_before_siblings_move() {
    let f = Fixture::new();
    let rt = runtime(&f);
    let source = f.root.join("folder.txt");
    let destination = f.root.join("destination");
    let target = destination.join("folder.txt");
    fs::create_dir_all(target.join("nested")).unwrap();
    fs::create_dir(source.join("nested")).unwrap();
    fs::write(source.join("nested/last.txt"), b"last").unwrap();
    fs::write(source.join("first.txt"), b"first").unwrap();
    let id = capture_named(&rt, &f.root, "folder.txt").id;
    let plan = || {
        let plan = preview_with_overwrite(
            &rt,
            vec![id.clone()],
            &destination,
            TransferAction::Move,
            vec![],
            vec![],
            vec![id.clone()],
        );
        assert!(plan.rows[0].error.is_none(), "{:?}", plan.rows[0].error);
        plan
    };
    let initial = plan();
    fs::rename(target.join("nested"), target.join("retained")).unwrap();
    fs::create_dir(target.join("nested")).unwrap();
    assert_eq!(
        confirm(&rt, initial).err().as_deref(),
        Some("operation_preview_stale")
    );
    let next = plan();
    fs::write(target.join("nested/last.txt"), b"foreign").unwrap();
    assert_eq!(
        confirm(&rt, next).err().as_deref(),
        Some("transfer_target_exists")
    );
    let last = plan();
    fs::write(source.join("nested/added-after-preview"), b"changed").unwrap();
    assert_eq!(
        confirm(&rt, last).err().as_deref(),
        Some("transfer_source_tree_changed")
    );
    assert_eq!(fs::read(source.join("first.txt")).unwrap(), b"first");
    assert!(!target.join("first.txt").exists());
    assert_eq!(
        fs::read(target.join("nested/last.txt")).unwrap(),
        b"foreign"
    );
    finish(f, rt);
}

#[test]
fn same_batch_reserves_case_insensitive_targets_and_refuses_nested_selections() {
    let f = Fixture::new();
    let rt = runtime(&f);
    let destination = f.root.join("destination");
    let other = f.root.join("other");
    fs::create_dir(&destination).unwrap();
    fs::create_dir(&other).unwrap();
    fs::write(other.join("ORIGINAL.txt"), b"other").unwrap();
    let id = capture(&rt, &f)[0].id.clone();
    let second = capture_named(&rt, &other, "ORIGINAL.txt").id;
    let folder = capture_named(&rt, &f.root, "folder.txt").id;
    reject(
        &rt,
        preview(
            &rt,
            vec![id.clone(), second],
            &destination,
            TransferAction::Move,
            vec![],
            vec![],
        ),
        "transfer_target_exists",
    );
    reject(
        &rt,
        preview(
            &rt,
            vec![folder, id],
            &destination,
            TransferAction::Move,
            vec![],
            vec![],
        ),
        "transfer_directory_into_itself",
    );
    assert_eq!(fs::read_dir(&destination).unwrap().count(), 0);
    assert_eq!(fs::read(&f.source).unwrap(), b"owned fixture");
    finish(f, rt);
}
