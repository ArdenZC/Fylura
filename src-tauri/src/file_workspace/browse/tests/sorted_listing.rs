use super::*;

#[test]
fn only_listing_may_use_regular_file_directory_records() {
    let fixture = Fixture::new();
    fs::create_dir(fixture.root.join("folder")).unwrap();
    let path = fixture.root.join("file.txt");
    fs::write(&path, b"abc").unwrap();
    let get = |name: &str| {
        fs::read_dir(&fixture.root)
            .unwrap()
            .map(Result::unwrap)
            .find(|e| e.file_name() == name)
            .unwrap()
    };
    let folder = ReadPurpose::Listing.read_sort_entry(get("folder")).unwrap();
    assert!(!folder.from_directory_record);
    assert!(folder.identity.is_some());
    let listing = get("file.txt");
    let selection = get("file.txt");
    fs::write(&path, b"new size").unwrap();
    let mut observed = ReadPurpose::Listing.read_sort_entry(listing).unwrap();
    assert!(observed.from_directory_record);
    assert!(observed.identity.is_none());
    assert!(!sort_metadata::still_current(&mut observed).unwrap());
    let fresh = ReadPurpose::DirectorySelection
        .read_sort_entry(selection)
        .unwrap();
    assert!(!fresh.from_directory_record);
    assert_eq!(fresh.size, Some(8));
}

#[test]
fn sorted_pages_omit_changed_missing_and_replaced_files_before_publication() {
    let fixture = Fixture::new();
    for name in ["a", "b", "c", "d", "e"] {
        fs::write(fixture.root.join(name), b"file").unwrap();
    }
    let service = service(BrowseLimits::default());
    let s = service.start_session(fixture.directory()).unwrap();
    let first = service
        .start_enumeration_with_query(
            &s.session_id,
            "sort",
            &s.root_path_ref,
            1,
            BrowseQuerySpecV1 {
                sort: Some(BrowseSortSpec {
                    field: BrowseSortField::Size,
                    direction: BrowseSortDirection::Asc,
                    folders_first: false,
                }),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(first.entries[0].name, "a");
    fs::write(fixture.root.join("b"), b"changed").unwrap();
    fs::remove_file(fixture.root.join("c")).unwrap();
    fs::remove_file(fixture.root.join("d")).unwrap();
    fs::create_dir(fixture.root.join("d")).unwrap();
    let empty = service
        .next_page(&s.session_id, first.next_cursor.as_deref().unwrap(), 3)
        .unwrap();
    assert!(empty.entries.is_empty());
    assert_eq!(empty.skipped_entries, 3);
    assert_eq!(empty.known_count, None);
    let last = service
        .next_page(&s.session_id, empty.next_cursor.as_deref().unwrap(), 3)
        .unwrap();
    assert_eq!(last.entries[0].name, "e");
    assert_eq!(last.known_count, Some(2));
    assert_eq!(last.skipped_entries, 3);
    assert_eq!(service.state_counts(&s.session_id).unwrap(), (1, 2));
}
