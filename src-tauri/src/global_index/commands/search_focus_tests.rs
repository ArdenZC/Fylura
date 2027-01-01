use super::*;
use crate::file_workspace::{
    browse::{
        BrowseQueryEntryKind, BrowseQuerySpecV1, BrowseSortDirection, BrowseSortField,
        BrowseSortSpec,
    },
    integration::{types::*, FileWorkspaceRuntime},
    WorkspacePlatform,
};
use crate::platform::macos::quick_look::MacThumbnailService;
use std::path::{Path, PathBuf};

struct Fixture {
    runtime: FileWorkspaceRuntime,
    volume: GlobalVolume,
    files: Vec<PathBuf>,
}

impl Fixture {
    fn open(&self, path: &Path, native: bool) -> BrowseOpenResponse {
        let mut entry = GlobalEntryInput::from_path(&self.volume.id, path, &self.volume.provider);
        if native {
            entry.platform_file_id =
                live_native_file_id(&entry.path, &fs::symlink_metadata(path).unwrap()).unwrap();
        }
        let id = entry.entry_id();
        self.runtime
            .inner
            .database
            .upsert_global_entries_batch(&[entry])
            .unwrap();
        self.runtime
            .open_browse(BrowseOpenRequest {
                platform: if cfg!(windows) {
                    WorkspacePlatform::Windows
                } else {
                    WorkspacePlatform::Macos
                },
                global_entry_id: Some(id),
                routing_hint: "ignored".into(),
                display_hint: None,
            })
            .unwrap()
    }

    fn restart(&self, opened: &BrowseOpenResponse, query: BrowseQuerySpecV1) -> BrowsePageDto {
        self.runtime
            .start_enumeration(BrowseStartEnumerationRequest {
                session_id: opened.session_id.clone(),
                path_ref: opened.root_path_ref.clone(),
                request_id: uuid::Uuid::new_v4().to_string(),
                page_size: 7,
                query,
            })
            .unwrap()
    }

    fn next(&self, page: &BrowsePageDto) -> BrowsePageDto {
        self.runtime
            .next_page(BrowseNextPageRequest {
                session_id: page.session_id.clone(),
                cursor: page.next_cursor.clone().unwrap(),
                page_size: 32,
            })
            .unwrap()
    }

    fn assert_found(&self, page: &BrowsePageDto, path: &Path) {
        let Some(BrowseSearchFocus::Found { entry_ref }) = &page.search_focus else {
            panic!("expected a verified hit")
        };
        assert!(page.entries.iter().any(|row| &row.entry_ref == entry_ref));
        assert_eq!(
            self.runtime
                .inner
                .browse
                .resolve_current_entry(entry_ref)
                .unwrap()
                .path,
            path
        );
    }
}

fn with_fixture(check: impl FnOnce(&Fixture)) {
    let root = std::env::temp_dir().join(format!("search-focus-{}", uuid::Uuid::new_v4()));
    let parent = root.join("files");
    fs::create_dir_all(&parent).unwrap();
    for i in 1..=70 {
        fs::write(parent.join(format!("item-{i:03}.txt")), b"test").unwrap();
    }
    let files = fs::read_dir(&parent)
        .unwrap()
        .map(|item| item.unwrap().path())
        .collect();
    let db = Database::open(root.join("index.sqlite3")).unwrap();
    let mut volume = crate::global_index::tests::test_volume();
    volume.mount_path = parent.to_string_lossy().into_owned();
    volume.provider = PROVIDER_RECURSIVE_FALLBACK.into();
    db.upsert_global_volume(&volume).unwrap();
    let runtime = FileWorkspaceRuntime::new(
        db,
        MacThumbnailService::new(root.join("legacy")),
        root.join("cache"),
    )
    .unwrap();
    let fixture = Fixture {
        runtime,
        volume,
        files,
    };
    check(&fixture);
    fixture.runtime.dispose();
    drop(fixture);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn legacy_hint_can_only_route_to_an_unverified_parent_after_replacement() {
    with_fixture(|f| {
        let target = &f.files[0];
        let opened = f.open(target, false);
        let id = GlobalEntryInput::from_path(&f.volume.id, target, &f.volume.provider).entry_id();
        assert_eq!(
            opened.initial_page.unwrap().search_focus,
            Some(BrowseSearchFocus::Unverified)
        );
        assert!(opened.focus_entry_ref.is_none());
        fs::rename(
            target,
            target.parent().unwrap().parent().unwrap().join("retired"),
        )
        .unwrap();
        fs::write(target, b"test").unwrap();
        let db = &f.runtime.inner.database;
        assert_eq!(
            revalidated_activation_target(db, &id).unwrap_err(),
            "global_search_result_identity_changed"
        );
        assert!(revalidated_global_entry(db, &id)
            .unwrap()
            .platform_file_id
            .starts_with("path:"));
    });
}

#[test]
fn search_focus_uses_real_page_refs_at_the_boundary_and_only_once() {
    with_fixture(|f| {
        for position in [32, 33, 64] {
            let path = &f.files[position - 1];
            let opened = f.open(path, true);
            let first = opened.initial_page.unwrap();
            assert_eq!(first.entries.len(), 32);
            let hit = if position > 32 {
                assert_eq!(first.search_focus, Some(BrowseSearchFocus::Pending));
                f.next(&first)
            } else {
                first
            };
            f.assert_found(&hit, path);
            assert!(f.next(&hit).search_focus.is_none());
        }
        let page = f.open(&f.files[32], false).initial_page.unwrap();
        assert_eq!(page.search_focus, Some(BrowseSearchFocus::Unverified));
        assert!(f.next(&page).search_focus.is_none());
    });
}

#[test]
fn search_focus_follows_the_retained_sort_without_promoting_or_replaying_the_hit() {
    with_fixture(|f| {
        let target = &f.files[0];
        for direction in [BrowseSortDirection::Asc, BrowseSortDirection::Desc] {
            let opened = f.open(target, true);
            let original = opened.focus_entry_ref.as_ref().unwrap();
            let query = BrowseQuerySpecV1 {
                sort: Some(BrowseSortSpec {
                    field: BrowseSortField::Name,
                    direction,
                    folders_first: true,
                }),
                ..Default::default()
            };
            let mut page = f.restart(&opened, query.clone());
            let mut names = vec![];
            let mut hits = 0;
            loop {
                if let Some(BrowseSearchFocus::Found { entry_ref }) = &page.search_focus {
                    assert_ne!(entry_ref, original);
                    f.assert_found(&page, target);
                    hits += 1;
                }
                names.extend(page.entries.iter().map(|item| item.name.clone()));
                if page.next_cursor.is_none() {
                    break;
                }
                page = f.next(&page);
            }
            assert_eq!(hits, 1);
            let mut expected: Vec<_> = (1..=70).map(|i| format!("item-{i:03}.txt")).collect();
            if direction == BrowseSortDirection::Desc {
                expected.reverse();
            }
            assert_eq!(names, expected);
            assert_eq!(page.known_count, Some(70));
            assert!(f.restart(&opened, query).search_focus.is_none());
        }
    });
}

#[test]
fn search_focus_does_not_select_filtered_revoked_or_replaced_objects() {
    with_fixture(|f| {
        let target = &f.files[32];
        let opened = f.open(target, true);
        let filtered = f.restart(
            &opened,
            BrowseQuerySpecV1 {
                entry_kind: BrowseQueryEntryKind::Directory,
                ..Default::default()
            },
        );
        assert!(filtered.entries.is_empty());
        assert_eq!(filtered.search_focus, Some(BrowseSearchFocus::Filtered));

        let first = f.open(target, true).initial_page.unwrap();
        let db = &f.runtime.inner.database;
        db.set_global_volume_enabled(&f.volume.id, false).unwrap();
        let revoked = f.next(&first);
        assert_eq!(revoked.search_focus, Some(BrowseSearchFocus::Unavailable));
        assert!(!revoked.entries.is_empty());
        db.set_global_volume_enabled(&f.volume.id, true).unwrap();

        let opened = f.open(target, true);
        fs::rename(
            target,
            target.parent().unwrap().parent().unwrap().join("retired"),
        )
        .unwrap();
        fs::write(target, b"test").unwrap();
        let page = f.restart(
            &opened,
            BrowseQuerySpecV1 {
                text: Some(target.file_name().unwrap().to_str().unwrap().to_owned()),
                ..Default::default()
            },
        );
        assert_eq!(page.entries.len(), 1);
        assert_eq!(page.search_focus, Some(BrowseSearchFocus::Changed));
    });
}
