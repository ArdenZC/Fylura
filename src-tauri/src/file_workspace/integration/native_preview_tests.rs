#[cfg(target_os = "macos")]
use super::types::PreviewSnapshotDto;
use super::{
    types::{
        BrowseOpenRequest, BrowseSessionRequest, BrowseStartEnumerationRequest,
        PreviewCreateRequest, PreviewSessionRequest, PreviewSwitchSourceRequest,
    },
    FileWorkspaceRuntime,
};
#[cfg(target_os = "macos")]
use crate::file_workspace::{
    integration::types::{PreviewNativeBounds, PreviewNativePresentation},
    preview::PreviewRepresentation,
};
use crate::{
    db::Database,
    file_workspace::{
        native_preview::{
            access::{
                NativePreviewAccessError, NativePreviewAccessRequest,
                NativePreviewAccessResolveRequest,
            },
            host_provided::{
                HostProvidedReadSource, HostProvidedRegistration, HostProvidedSourceError,
            },
        },
        BoundedContentRead, BrowseEntryRef, PreviewCancellation, PreviewHostKind,
        PreviewOperationContext, PreviewSourceRef, WorkspacePlatform,
    },
    platform::macos::quick_look::MacThumbnailService,
    scheduler::{SchedulerConfig, WorkScheduler},
};
use std::path::Path;
use std::{
    fs,
    path::PathBuf,
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join(".tmp-tests")
            .join(format!("w4-01-{name}-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).expect("fixture root");
        fs::write(root.join("alpha.txt"), vec![b'a'; 512 * 1024 + 17]).expect("alpha fixture");
        fs::write(root.join("beta.txt"), b"native preview beta").expect("beta fixture");
        fs::write(
            root.join("native.pdf"),
            b"%PDF-1.4\n% native preview fixture\n",
        )
        .expect("native PDF fixture");
        Self { root }
    }

    fn runtime(&self) -> FileWorkspaceRuntime {
        FileWorkspaceRuntime::new(
            Database::open(self.root.join("zen-canvas.sqlite3")).expect("database"),
            MacThumbnailService::new(self.root.join("legacy-thumbnail-cache")),
            self.root.join("thumbnail-cache"),
        )
        .expect("workspace runtime")
    }

    fn runtime_with_isolated_scheduler(&self) -> FileWorkspaceRuntime {
        FileWorkspaceRuntime::new_with_test_scheduler(
            Database::open(self.root.join("zen-canvas.sqlite3")).expect("database"),
            MacThumbnailService::new(self.root.join("legacy-thumbnail-cache")),
            self.root.join("thumbnail-cache"),
            Arc::new(WorkScheduler::new(SchedulerConfig::default())),
        )
        .expect("workspace runtime with isolated scheduler")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn platform() -> WorkspacePlatform {
    if cfg!(target_os = "windows") {
        WorkspacePlatform::Windows
    } else {
        WorkspacePlatform::Macos
    }
}

fn open_sources(
    runtime: &FileWorkspaceRuntime,
    fixture: &Fixture,
) -> (String, PreviewSourceRef, PreviewSourceRef, PreviewSourceRef) {
    open_with_document(runtime, fixture, "native.pdf")
}

fn open_with_document(
    runtime: &FileWorkspaceRuntime,
    fixture: &Fixture,
    name: &str,
) -> (String, PreviewSourceRef, PreviewSourceRef, PreviewSourceRef) {
    let opened = runtime
        .open_browse(BrowseOpenRequest {
            global_entry_id: None,
            platform: platform(),
            routing_hint: fixture.root.to_string_lossy().into_owned(),
            display_hint: Some("W4-01 native fixture".to_string()),
        })
        .expect("open browse fixture");
    let page = runtime
        .start_enumeration(BrowseStartEnumerationRequest {
            session_id: opened.session_id.clone(),
            request_id: "w4-native-enumerate".to_string(),
            path_ref: opened.root_path_ref,
            page_size: 16,
            query: Default::default(),
        })
        .expect("enumerate fixture");

    let source_for = |name: &str| {
        let entry = page
            .entries
            .iter()
            .find(|entry| entry.name == name)
            .unwrap_or_else(|| panic!("missing fixture entry {name}"));
        match &entry.entry_ref {
            BrowseEntryRef::Ephemeral {
                browse_session_id,
                entry_id,
            } => PreviewSourceRef::Ephemeral {
                browse_session_id: browse_session_id.clone(),
                entry_id: entry_id.clone(),
            },
        }
    };

    (
        opened.session_id,
        source_for("alpha.txt"),
        source_for("beta.txt"),
        source_for(name),
    )
}

fn stage_for_preview(
    runtime: &FileWorkspaceRuntime,
    preview_id: &str,
    request_id: &str,
    source: PreviewSourceRef,
) -> PathBuf {
    stage_request_for_preview(runtime, preview_id, request_id, source).1
}

fn stage_request_for_preview(
    runtime: &FileWorkspaceRuntime,
    preview_id: &str,
    request_id: &str,
    source: PreviewSourceRef,
) -> (NativePreviewAccessResolveRequest, PathBuf) {
    let source_version = runtime
        .inner
        .read_gate
        .current_source_version(&source)
        .expect("source version");
    let context = PreviewOperationContext::for_backend_content_read(
        preview_id.to_string(),
        request_id.to_string(),
        source_version.clone(),
        PreviewCancellation::default(),
        Instant::now() + Duration::from_secs(5),
    );
    let handle = runtime
        .inner
        .native_preview_access
        .stage(
            NativePreviewAccessRequest {
                session_id: preview_id.to_string(),
                request_id: request_id.to_string(),
                source,
                source_version: source_version.clone(),
                host: PreviewHostKind::ZenFloating,
            },
            &context,
        )
        .expect("stage native preview");
    let resolve_request = NativePreviewAccessResolveRequest {
        token: handle.token,
        session_id: preview_id.to_string(),
        request_id: request_id.to_string(),
        source_version,
        host: PreviewHostKind::ZenFloating,
    };
    let staged_path = runtime
        .inner
        .native_preview_access
        .resolve(&resolve_request)
        .expect("resolve staged native preview");
    (resolve_request, staged_path)
}

fn create_preview(
    runtime: &FileWorkspaceRuntime,
    request_id: &str,
    source: PreviewSourceRef,
) -> String {
    runtime
        .create_preview(PreviewCreateRequest {
            request_id: request_id.to_string(),
            source,
            host_kind: PreviewHostKind::ZenFloating,
        })
        .expect("create preview")
        .preview_id
}

fn assert_native_empty(runtime: &FileWorkspaceRuntime) {
    let (records, inflight, bytes) = runtime.inner.native_preview_access.counts();
    assert_eq!((records, inflight, bytes), (0, 0, 0));
}

fn assert_no_native_stage_roots(fixture: &Fixture) {
    let roots = fs::read_dir(fixture.root.join("native-preview"))
        .expect("native preview root")
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(".native-preview-")
        })
        .count();
    assert_eq!(roots, 0);
}

#[test]
fn preview_cancel_dispose_and_switch_revoke_native_staging() {
    let fixture = Fixture::new("preview-lifecycle");
    let runtime = fixture.runtime();
    let (_browse_session_id, alpha, beta, _) = open_sources(&runtime, &fixture);

    let cancel_id = create_preview(&runtime, "cancel-request", alpha.clone());
    let cancel_path = stage_for_preview(&runtime, &cancel_id, "cancel-request", alpha.clone());
    assert!(cancel_path.is_file());
    runtime
        .cancel_preview(PreviewSessionRequest {
            preview_id: cancel_id,
            native_presentation: None,
        })
        .expect("cancel preview");
    assert!(!cancel_path.exists());
    assert_native_empty(&runtime);

    let dispose_id = create_preview(&runtime, "dispose-request", alpha.clone());
    let dispose_path = stage_for_preview(&runtime, &dispose_id, "dispose-request", alpha.clone());
    runtime
        .dispose_preview(PreviewSessionRequest {
            preview_id: dispose_id,
            native_presentation: None,
        })
        .expect("dispose preview");
    assert!(!dispose_path.exists());
    assert_native_empty(&runtime);

    let switch_id = create_preview(&runtime, "switch-request-a", alpha.clone());
    let switch_path = stage_for_preview(&runtime, &switch_id, "switch-request-a", alpha);
    runtime
        .switch_preview_source(PreviewSwitchSourceRequest {
            preview_id: switch_id,
            request_id: "switch-request-b".to_string(),
            source: beta,
        })
        .expect("switch preview source");
    assert!(!switch_path.exists());
    assert_native_empty(&runtime);

    assert!(runtime.dispose());
}

#[test]
fn browse_dispose_revokes_ephemeral_preview_native_staging() {
    let fixture = Fixture::new("browse-dispose");
    let runtime = fixture.runtime();
    let (browse_session_id, alpha, _, _) = open_sources(&runtime, &fixture);
    let preview_id = create_preview(&runtime, "browse-preview", alpha.clone());
    let staged_path = stage_for_preview(&runtime, &preview_id, "browse-preview", alpha);

    runtime
        .dispose_browse(BrowseSessionRequest {
            session_id: browse_session_id,
        })
        .expect("dispose browse");
    assert!(!staged_path.exists());
    assert_native_empty(&runtime);
    assert_eq!(
        runtime
            .inner
            .preview_sessions
            .lock()
            .expect("preview sessions")
            .len(),
        0
    );
    assert!(runtime.dispose());
}

#[cfg(target_os = "macos")]
fn assert_staged_request_revoked(
    runtime: &FileWorkspaceRuntime,
    request: &NativePreviewAccessResolveRequest,
    staged_path: &Path,
) {
    assert!(runtime
        .inner
        .native_preview_access
        .resolve(request)
        .is_err());
    assert!(!staged_path.exists());
    assert_native_empty(runtime);
}

#[cfg(target_os = "macos")]
#[test]
fn detach_failure_still_revokes_cancel_dispose_switch_and_browse_teardown() {
    let fixture = Fixture::new("detach-failure-lifecycle");
    let runtime = fixture.runtime();
    let (browse_session_id, alpha, beta, _) = open_sources(&runtime, &fixture);

    let cancel_id = create_preview(&runtime, "cancel-failure", alpha.clone());
    let (cancel_request, cancel_path) =
        stage_request_for_preview(&runtime, &cancel_id, "cancel-failure", alpha.clone());
    runtime
        .inner
        .native_preview_host
        .fail_next_detach_for_test();
    assert!(runtime
        .cancel_preview(PreviewSessionRequest {
            preview_id: cancel_id,
            native_presentation: None,
        })
        .is_err());
    assert_staged_request_revoked(&runtime, &cancel_request, &cancel_path);

    let dispose_id = create_preview(&runtime, "dispose-failure", alpha.clone());
    let (dispose_request, dispose_path) =
        stage_request_for_preview(&runtime, &dispose_id, "dispose-failure", alpha.clone());
    runtime
        .inner
        .native_preview_host
        .fail_next_detach_for_test();
    assert!(runtime
        .dispose_preview(PreviewSessionRequest {
            preview_id: dispose_id,
            native_presentation: None,
        })
        .is_err());
    assert_staged_request_revoked(&runtime, &dispose_request, &dispose_path);

    let switch_id = create_preview(&runtime, "switch-failure-a", alpha.clone());
    let (switch_request, switch_path) =
        stage_request_for_preview(&runtime, &switch_id, "switch-failure-a", alpha.clone());
    runtime
        .inner
        .native_preview_host
        .fail_next_detach_for_test();
    assert!(runtime
        .switch_preview_source(PreviewSwitchSourceRequest {
            preview_id: switch_id,
            request_id: "switch-failure-b".to_string(),
            source: beta,
        })
        .is_err());
    assert_staged_request_revoked(&runtime, &switch_request, &switch_path);

    let browse_preview_id = create_preview(&runtime, "browse-failure", alpha.clone());
    let (browse_request, browse_path) =
        stage_request_for_preview(&runtime, &browse_preview_id, "browse-failure", alpha);
    runtime
        .inner
        .native_preview_host
        .fail_next_detach_for_test();
    assert!(runtime
        .dispose_browse(BrowseSessionRequest {
            session_id: browse_session_id,
        })
        .is_err());
    assert_staged_request_revoked(&runtime, &browse_request, &browse_path);
    assert!(runtime.dispose());
}

#[cfg(target_os = "macos")]
fn native_presentation_for_snapshot(snapshot: &PreviewSnapshotDto) -> PreviewNativePresentation {
    let Some(crate::file_workspace::preview::PreviewRepresentation::NativeOpaque { host, token }) =
        snapshot
            .representation
            .as_ref()
            .map(|envelope| &envelope.representation)
    else {
        panic!("expected native representation");
    };
    PreviewNativePresentation {
        host: *host,
        token: token.clone(),
        source_version: snapshot
            .source_version
            .clone()
            .expect("native source version"),
        bounds: PreviewNativeBounds {
            x: 0,
            y: 0,
            width: 400,
            height: 300,
        },
    }
}

#[cfg(target_os = "macos")]
#[test]
fn native_presentation_failure_revokes_exact_claim_after_detach_failure() {
    let fixture = Fixture::new("native-failure-cleanup");
    let runtime = fixture.runtime();
    let (_browse_session_id, _, _, native_source) = open_sources(&runtime, &fixture);
    let preview_id = create_preview(&runtime, "native-failure", native_source);
    let snapshot = runtime
        .start_preview(PreviewSessionRequest {
            preview_id: preview_id.clone(),
            native_presentation: None,
        })
        .expect("native preview starts");
    let presentation = native_presentation_for_snapshot(&snapshot);
    let request = NativePreviewAccessResolveRequest {
        token: presentation.token.clone(),
        session_id: snapshot.session_id.clone(),
        request_id: snapshot.request_id.clone(),
        source_version: presentation.source_version.clone(),
        host: presentation.host,
    };
    let staged_path = runtime
        .inner
        .native_preview_access
        .resolve(&request)
        .expect("native stage resolves before attach failure");

    runtime
        .inner
        .native_preview_host
        .fail_next_detach_for_test();
    let result = runtime.native_preview_attach_failed(
        &snapshot,
        &presentation,
        "test_native_presentation_failed".to_string(),
    );
    let error = result.expect_err("detach failure remains observable");
    assert!(error.contains("macos_quick_look_test_detach_failed"));
    assert_staged_request_revoked(&runtime, &request, &staged_path);
    let fallback = runtime
        .snapshot_preview(PreviewSessionRequest {
            preview_id,
            native_presentation: None,
        })
        .expect("snapshot after native fallback");
    assert!(matches!(
        fallback
            .representation
            .as_ref()
            .map(|envelope| &envelope.representation),
        Some(PreviewRepresentation::Metadata { .. })
    ));
    assert!(runtime.dispose());
}

struct DropTrackedSource {
    drops: Arc<AtomicUsize>,
}

impl Drop for DropTrackedSource {
    fn drop(&mut self) {
        self.drops.fetch_add(1, Ordering::AcqRel);
    }
}

impl HostProvidedReadSource for DropTrackedSource {
    fn read_bounded(
        &self,
        _offset_bytes: u64,
        _max_bytes: u32,
        _context: &crate::file_workspace::native_preview::host_provided::HostProvidedReadContext,
    ) -> Result<BoundedContentRead, HostProvidedSourceError> {
        Ok(BoundedContentRead {
            bytes: b"shell-owned".to_vec(),
            complete: true,
        })
    }
}

#[test]
fn runtime_dispose_revokes_native_and_host_provided_resources() {
    let fixture = Fixture::new("runtime-dispose");
    let runtime = fixture.runtime();
    let (_browse_session_id, alpha, _, _) = open_sources(&runtime, &fixture);
    let preview_id = create_preview(&runtime, "runtime-preview", alpha.clone());
    let staged_path = stage_for_preview(&runtime, &preview_id, "runtime-preview", alpha);

    let drops = Arc::new(AtomicUsize::new(0));
    runtime
        .inner
        .host_provided
        .register(HostProvidedRegistration {
            host: PreviewHostKind::WindowsPreviewHandler,
            generation_id: "runtime-host-generation".to_string(),
            source: Arc::new(DropTrackedSource {
                drops: Arc::clone(&drops),
            }),
        })
        .expect("register host-provided source");
    assert_eq!(runtime.inner.host_provided.count(), 1);

    assert!(runtime.dispose());
    assert!(!staged_path.exists());
    assert_native_empty(&runtime);
    assert_eq!(runtime.inner.host_provided.count(), 0);
    assert_eq!(drops.load(Ordering::Acquire), 1);
}

#[test]
fn runtime_dispose_cancels_inflight_native_staging_and_releases_composition() {
    let fixture = Fixture::new("runtime-inflight-dispose");
    let runtime = fixture.runtime();
    let (_browse_session_id, alpha, _, _) = open_sources(&runtime, &fixture);
    let preview_id = create_preview(&runtime, "runtime-inflight", alpha.clone());
    let source_version = runtime
        .inner
        .read_gate
        .current_source_version(&alpha)
        .expect("source version");
    let context = PreviewOperationContext::for_backend_content_read(
        preview_id.clone(),
        "runtime-inflight",
        source_version.clone(),
        PreviewCancellation::default(),
        Instant::now() + Duration::from_secs(5),
    );
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = Mutex::new(release_rx);
    runtime
        .inner
        .native_preview_access
        .set_after_first_copy_chunk_hook(Some(Arc::new(move || {
            entered_tx
                .send(())
                .expect("staging worker entered copy hook");
            release_rx
                .lock()
                .expect("copy hook release lock")
                .recv_timeout(Duration::from_secs(5))
                .expect("release in-flight staging");
        })));

    let worker_registry = Arc::clone(&runtime.inner.native_preview_access);
    let worker_source = alpha;
    let worker_version = source_version.clone();
    let worker_context = context;
    let worker = thread::spawn(move || {
        worker_registry.stage(
            NativePreviewAccessRequest {
                session_id: preview_id,
                request_id: "runtime-inflight".to_string(),
                source: worker_source,
                source_version: worker_version,
                host: PreviewHostKind::ZenFloating,
            },
            &worker_context,
        )
    });

    entered_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("multi-chunk staging reached first-copy hook");
    let during = runtime.resource_counts();
    assert_eq!(
        (
            during.native_preview_records,
            during.native_preview_inflight,
            during.native_preview_bytes
        ),
        (0, 1, 0)
    );
    assert_eq!(runtime.inner.read_gate.active_lease_count(), 1);

    assert!(runtime.dispose());
    assert!(runtime.ensure_live().is_err());
    let after_dispose = runtime.resource_counts();
    assert_eq!(after_dispose.native_preview_records, 0);
    assert_eq!(after_dispose.native_preview_bytes, 0);
    assert_eq!(runtime.inner.read_gate.active_lease_count(), 0);

    release_tx
        .send(())
        .expect("release disposed staging worker");
    assert_eq!(
        worker.join().unwrap(),
        Err(NativePreviewAccessError::Cancelled)
    );
    assert_native_empty(&runtime);
    assert_eq!(runtime.inner.read_gate.active_lease_count(), 0);
    assert_no_native_stage_roots(&fixture);
    assert_eq!(runtime.inner.host_provided.count(), 0);
}

#[cfg(windows)]
#[test]
fn windows_real_documents_use_preview_core_and_bound_office_fallback() {
    use crate::file_workspace::preview::PreviewRepresentation;
    for ext in [
        "txt",
        "md",
        "log",
        "rs",
        "pdf",
        "docx",
        "xlsx",
        "pptx",
        "docm",
        "xlsm",
        "pptm",
        "invalid.doc",
        "invalid.xls",
        "invalid.ppt",
        "corrupt.docx",
        "oversize.xlsx",
        "invalid.txt",
    ] {
        let fixture = Fixture::new("document-preview");
        let name = format!("sample.{ext}");
        let path = fixture.root.join(&name);
        match ext {
            "invalid.doc" | "invalid.xls" | "invalid.ppt" | "corrupt.docx" => {
                fs::write(&path, b"wrong format").unwrap()
            }
            "oversize.xlsx" => fs::write(&path, vec![0; 2 * 1024 * 1024 + 1]).unwrap(),
            "invalid.txt" => fs::write(&path, [0xff, 0xfe, 0xff]).unwrap(),
            _ => {
                fs::copy(
                    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                        .join("tests/fixtures/content-s07")
                        .join(match ext {
                            "docm" => "sample.docx",
                            "xlsm" => "sample.xlsx",
                            "pptm" => "sample.pptx",
                            _ => &name,
                        }),
                    &path,
                )
                .unwrap();
            }
        }
        let runtime = fixture.runtime();
        let (_, _, _, source) = open_with_document(&runtime, &fixture, &name);
        let preview_id = create_preview(&runtime, "document-preview", source);
        let snapshot = runtime
            .start_preview(PreviewSessionRequest {
                preview_id: preview_id.clone(),
                native_presentation: None,
            })
            .unwrap();
        let envelope = snapshot.representation.unwrap();
        let kind = match &envelope.representation {
            PreviewRepresentation::Text { text, .. } if text.contains("FyluraSample") => "text",
            PreviewRepresentation::SafeHtml { html } if html.contains("FyluraSample") => {
                "safe_html"
            }
            PreviewRepresentation::Pdf { length_bytes, .. }
                if *length_bytes == path.metadata().unwrap().len() =>
            {
                "pdf_range"
            }
            PreviewRepresentation::Metadata { .. } => "metadata",
            _ => "unexpected",
        };
        println!("DOCUMENT,{ext},{kind}");
        assert_eq!(
            kind,
            match ext {
                "md" => "safe_html",
                "pdf" => "pdf_range",
                "invalid.doc" | "invalid.xls" | "invalid.ppt" | "corrupt.docx"
                | "oversize.xlsx" | "invalid.txt" => "metadata",
                _ => "text",
            },
            "{ext}"
        );
        runtime
            .dispose_preview(PreviewSessionRequest {
                preview_id,
                native_presentation: None,
            })
            .unwrap();
        assert_native_empty(&runtime);
        assert!(runtime.dispose());
    }
}

#[cfg(windows)]
#[test]
#[ignore = "Run scripts/prepareOfficePreviewFixtures.py before this Windows profile"]
fn windows_illustrated_office_profile() {
    use crate::file_workspace::preview::PreviewRepresentation;
    use windows_sys::Win32::System::{
        ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        Threading::GetCurrentProcess,
    };
    for mode in ["ordinary", "illustrated"] {
        for family in ["docx", "xlsx", "pptx"] {
            let fixture = Fixture::new("illustrated-office");
            let name = format!("{mode}.{family}");
            let src = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join(".tmp-tests/office-profile")
                .join(&name);
            let size = fs::copy(src, fixture.root.join(&name)).unwrap();
            assert_eq!(size > 512 * 1024, mode == "illustrated");
            let runtime = fixture.runtime();
            let (_, _, _, source) = open_with_document(&runtime, &fixture, &name);
            for trial in 1..=5 {
                let start = Instant::now();
                let preview_id =
                    create_preview(&runtime, &format!("office-{trial}"), source.clone());
                let snapshot = runtime
                    .start_preview(PreviewSessionRequest {
                        preview_id: preview_id.clone(),
                        native_presentation: None,
                    })
                    .unwrap();
                let elapsed = start.elapsed().as_micros();
                let envelope = snapshot.representation.unwrap();
                let PreviewRepresentation::Text { text, office, .. } = envelope.representation
                else {
                    panic!("no text for {name}")
                };
                let layout = office.unwrap_or_else(|| panic!("no layout for {name}"));
                let tokens = layout.picture_tokens();
                assert_eq!(
                    tokens.len(),
                    if mode == "illustrated" { 2 } else { 0 },
                    "{name}"
                );
                for token in tokens {
                    let picture = runtime
                        .request_preview_asset(super::types::PreviewAssetRequestDto {
                            preview_id: preview_id.clone(),
                            request_id: snapshot.request_id.clone(),
                            source_version: snapshot.source_version.clone().unwrap(),
                            asset_token: token.to_string(),
                            offset_bytes: None,
                            max_bytes: None,
                        })
                        .unwrap();
                    assert_eq!(picture.media_type, "image/png");
                    assert_eq!(
                        image::guess_format(&picture.bytes).unwrap(),
                        image::ImageFormat::Png
                    );
                }
                assert!(
                    text.contains("FyluraSample") && text.contains("report 3"),
                    "{name}"
                );
                let mut counters = PROCESS_MEMORY_COUNTERS::default();
                // SAFETY: the current process handle and correctly sized writable counter structure are valid for this call.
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
                println!(
                    "OFFICE,{mode},{family},{trial},{size},{},{elapsed},{}",
                    text.len(),
                    counters.PeakWorkingSetSize
                );
                runtime
                    .dispose_preview(PreviewSessionRequest {
                        preview_id,
                        native_presentation: None,
                    })
                    .unwrap();
                assert_native_empty(&runtime);
            }
            assert!(runtime.dispose());
        }
    }
}

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn image_copy_preserves_original_resolution_and_revalidates_before_commit() {
    use crate::file_ops::manual_transfer::{image_copy::confirm_fixture, TransferPreviewIntent};
    use crate::file_workspace::preview::PreviewRepresentation;
    use image::{Rgba, RgbaImage};
    let f = Fixture::new("image-copy");
    let file = f.root.join("source.png");
    let mut img = RgbaImage::from_pixel(5100, 300, Rgba([0, 0, 0, 0]));
    img.put_pixel(92, 123, Rgba([4, 51, 200, 255]));
    img.save(&file).unwrap();
    let original = fs::read(&file).unwrap();
    let rt = f.runtime_with_isolated_scheduler();
    let (_, _, _, source) = open_with_document(&rt, &f, "source.png");
    let preview_id = create_preview(&rt, "image-edit", source);
    let snap = rt
        .start_preview(PreviewSessionRequest {
            preview_id: preview_id.clone(),
            native_presentation: None,
        })
        .unwrap();
    let env = snap.representation.unwrap();
    let (asset_token, original_size) = match &env.representation {
        PreviewRepresentation::Image {
            asset_token,
            original_size,
            ..
        } => (asset_token.clone(), *original_size),
        other => panic!(
            "expected image preview, got {other:?}; active provider: {:?}; warnings: {:?}",
            snap.active_provider_id, env.warnings
        ),
    };
    assert_eq!(original_size, Some([5100, 300]));
    let prepare = |name: &str| {
        let request: TransferPreviewIntent = serde_json::from_value(serde_json::json!({
            "imageCopy": {
                "previewId": preview_id, "requestId": snap.request_id,
                "sourceVersion": snap.source_version, "assetToken": asset_token, "name": name,
                "edit": {"turns": 1, "crop": [0,0,300,5100], "marks": null}
            }
        }))
        .unwrap();
        request.prepare(&rt)
    };
    let saved = f.root.join("result.png");
    // Metadata alone can miss an in-place rewrite with a restored timestamp.
    let modified = fs::metadata(&file).unwrap().modified().unwrap();
    let mut different = original.clone();
    different[40] ^= 1;
    let replace = |bytes: &[u8]| {
        fs::write(&file, bytes).unwrap();
        fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(modified)
            .unwrap();
    };
    replace(&different);
    assert!(prepare("different.png").is_err());
    replace(&original);
    assert!(prepare("../unsafe.png").is_err());
    assert!(prepare("bad.txt").is_err());
    assert!(prepare("source.png").is_err());
    let pending = prepare("result.png").unwrap();
    assert!(!saved.exists());
    assert!(confirm_fixture(&rt, pending.id.clone(), false).is_err());
    assert!(!saved.exists());
    confirm_fixture(&rt, pending.id.clone(), true).unwrap();
    assert!(confirm_fixture(&rt, pending.id, true).is_err());
    let result = image::open(&saved).unwrap().into_rgba8();
    assert_eq!(result.dimensions(), (300, 5100));
    assert_eq!(result.get_pixel(176, 92).0, [4, 51, 200, 255]);
    assert_eq!(result.get_pixel(0, 0).0, [0, 0, 0, 0]);
    assert_eq!(fs::read(&file).unwrap(), original);
    let conflict = prepare("other.png").unwrap();
    fs::write(f.root.join("other.png"), b"untouched").unwrap();
    assert!(confirm_fixture(&rt, conflict.id, true).is_err());
    assert_eq!(fs::read(f.root.join("other.png")).unwrap(), b"untouched");
    let changed = prepare("unchanged.png").unwrap();
    fs::write(&file, b"updated").unwrap();
    assert!(confirm_fixture(&rt, changed.id, true).is_err());
    assert!(!f.root.join("unchanged.png").exists());
    assert!(rt.dispose());
}

#[cfg(windows)]
#[test]
fn windows_large_office_preview_reads_only_selected_parts_through_the_gate() {
    use crate::file_workspace::preview::PreviewRepresentation;
    use std::io::Write;
    use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};
    let fixture = Fixture::new("large-office");
    let name = "illustrated.docx";
    let path = fixture.root.join(name);
    let mut archive = ZipWriter::new(fs::File::create(&path).unwrap());
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    archive.start_file("word/document.xml", stored).unwrap();
    archive
        .write_all(
            br#"<w:document><w:body><w:p><w:r><w:t>Preview across ranges</w:t>
      <w:drawing><wp:inline><a:blip r:embed="picture"/></wp:inline></w:drawing></w:r></w:p>
      </w:body></w:document>"#,
        )
        .unwrap();
    // A real deck also has hundreds of tiny relationship and style parts.
    // Seeking through these with large read-ahead windows used to exhaust
    // the entire 12 MiB budget before the first visible image was read.
    for i in 0..390 {
        archive
            .start_file(format!("word/unused/style{i}.xml"), stored)
            .unwrap();
        archive.write_all(b"<style/>").unwrap();
    }
    // Unreferenced media alone exceeds the total ZIP read budget (12 MiB).
    archive.start_file("word/media/unused.bin", stored).unwrap();
    for _ in 0..208 {
        archive.write_all(&[0x35; 65536]).unwrap();
    }
    archive
        .start_file("word/_rels/document.xml.rels", stored)
        .unwrap();
    archive
        .write_all(
            br#"<Relationships><Relationship Id="picture" Type="office/image"
      Target="media/logo.png"/></Relationships>"#,
        )
        .unwrap();
    archive.start_file("word/media/logo.png", stored).unwrap();
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(9, 7, image::Rgba([91, 21, 8, 255]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    archive.write_all(&png.into_inner()).unwrap();
    drop(archive.finish().unwrap());
    assert!(fs::metadata(&path).unwrap().len() > 12 * 1024 * 1024);
    let runtime = fixture.runtime();
    let (_, _, _, source) = open_with_document(&runtime, &fixture, name);
    let preview_id = create_preview(&runtime, "large-office", source);
    let request = || PreviewSessionRequest {
        preview_id: preview_id.clone(),
        native_presentation: None,
    };
    let snap = runtime.start_preview(request()).unwrap();
    let PreviewRepresentation::Text {
        text,
        office: Some(view),
        ..
    } = snap.representation.unwrap().representation
    else {
        panic!("expected a layout for a document above the whole-file limit");
    };
    assert!(text.contains("Preview across ranges"));
    let tokens = view.picture_tokens();
    assert_eq!(tokens.len(), 1);
    let asset = || super::types::PreviewAssetRequestDto {
        preview_id: preview_id.clone(),
        request_id: snap.request_id.clone(),
        source_version: snap.source_version.clone().unwrap(),
        asset_token: tokens[0].to_owned(),
        offset_bytes: None,
        max_bytes: None,
    };
    let bytes = runtime.request_preview_asset(asset()).unwrap().bytes;
    assert_eq!(
        image::load_from_memory(&bytes)
            .unwrap()
            .into_rgba8()
            .get_pixel(0, 0)
            .0,
        [91, 21, 8, 255]
    );
    runtime.dispose_preview(request()).unwrap();
    assert!(runtime.request_preview_asset(asset()).is_err());
    assert_native_empty(&runtime);
    assert!(runtime.dispose());
}

#[cfg(windows)]
#[test]
fn windows_office_slide_pictures_are_lazy_bound_and_revocable() {
    use crate::file_workspace::preview::PreviewRepresentation;
    use std::io::Write;
    use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};
    let fixture = Fixture::new("page-art");
    let name = "slides.pptx";
    let path = fixture.root.join(name);
    let mut zip = ZipWriter::new(fs::File::create(&path).unwrap());
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    for i in 1..=2 {
        zip.start_file(format!("ppt/slides/slide{i}.xml"), options)
            .unwrap();
        zip.write_all(br#"<p:sld><p:cSld><p:spTree><a:p><a:t>A slide</a:t></a:p><p:pic><a:blip r:embed="p"/></p:pic><p:pic><a:blip r:embed="external"/></p:pic></p:spTree></p:cSld></p:sld>"#).unwrap();
        zip.start_file(format!("ppt/slides/_rels/slide{i}.xml.rels"), options)
            .unwrap();
        zip.write_all(br#"<Relationships><Relationship Id="p" Type="office/image" Target="../media/logo.png"/><Relationship Id="external" Type="office/image" TargetMode="External" Target="https://example.invalid/no.png"/></Relationships>"#).unwrap();
    }
    zip.start_file("ppt/media/logo.png", options).unwrap();
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(3, 2, image::Rgba([19, 80, 71, 255]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    zip.write_all(&png.into_inner()).unwrap();
    zip.finish().unwrap();
    let rt = fixture.runtime();
    let (_, alpha, _, source) = open_with_document(&rt, &fixture, name);
    let preview_id = create_preview(&rt, "lazy", source.clone());
    let req = || PreviewSessionRequest {
        preview_id: preview_id.clone(),
        native_presentation: None,
    };
    let snap = rt.start_preview(req()).unwrap();
    let PreviewRepresentation::Text {
        office: Some(view), ..
    } = snap.representation.unwrap().representation
    else {
        panic!("expected slide layout")
    };
    let json = serde_json::to_string(&view).unwrap();
    assert!(!json.contains("logo.png") && !json.contains("example.invalid"));
    let tokens = view.picture_tokens();
    assert_eq!(tokens.len(), 2);
    assert_eq!(tokens[0], tokens[1]);
    assert!(tokens[0].starts_with("preview-asset-slide-"));
    let asset = || super::types::PreviewAssetRequestDto {
        preview_id: preview_id.clone(),
        request_id: snap.request_id.clone(),
        source_version: snap.source_version.clone().unwrap(),
        asset_token: tokens[0].into(),
        offset_bytes: None,
        max_bytes: None,
    };
    let mut wrong = asset();
    wrong.source_version.push('x');
    assert!(rt.request_preview_asset(wrong).is_err());
    let mut wrong = asset();
    wrong.asset_token.push('x');
    assert!(rt.request_preview_asset(wrong).is_err());
    let mut range = asset();
    range.offset_bytes = Some(1);
    range.max_bytes = Some(8);
    assert!(rt.request_preview_asset(range).is_err());
    let img = rt.request_preview_asset(asset()).unwrap();
    assert_eq!(
        image::load_from_memory(&img.bytes)
            .unwrap()
            .into_rgba8()
            .get_pixel(0, 0)
            .0,
        [19, 80, 71, 255]
    );
    let other_id = create_preview(&rt, "second", source);
    let other = || PreviewSessionRequest {
        preview_id: other_id.clone(),
        native_presentation: None,
    };
    let next = rt.start_preview(other()).unwrap();
    let PreviewRepresentation::Text {
        office: Some(other_view),
        ..
    } = next.representation.unwrap().representation
    else {
        panic!()
    };
    let mut other_asset = asset();
    other_asset.preview_id = other_id.clone();
    other_asset.request_id = next.request_id;
    assert!(rt.request_preview_asset(other_asset).is_err());
    rt.switch_preview_source(PreviewSwitchSourceRequest {
        preview_id: preview_id.clone(),
        request_id: "switched".into(),
        source: alpha,
    })
    .unwrap();
    assert!(rt.request_preview_asset(asset()).is_err());
    let mut changed = asset();
    changed.preview_id = other_id.clone();
    changed.request_id = "second".into();
    changed.asset_token = other_view.picture_tokens()[0].into();
    assert!(rt.request_preview_asset(changed.clone()).is_ok());
    fs::write(&path, b"replaced").unwrap();
    assert!(rt.request_preview_asset(changed).is_err());
    rt.dispose_preview(other()).unwrap();
    rt.dispose_preview(req()).unwrap();
    assert!(rt.dispose());
}

#[cfg(windows)]
#[test]
fn windows_office_slide_directory_is_lazy_bound_and_survives_an_invalid_middle_slide() {
    use crate::file_workspace::preview::PreviewRepresentation;
    use std::io::Write;
    use zip::{write::SimpleFileOptions, ZipWriter};
    let fixture = Fixture::new("slide-layout");
    let name = "large.pptx";
    let path = fixture.root.join(name);
    let mut zip = ZipWriter::new(fs::File::create(&path).unwrap());
    let options = SimpleFileOptions::default();
    for i in 1..=130 {
        zip.start_file(format!("ppt/slides/slide{i}.xml"), options)
            .unwrap();
        if i == 30 {
            zip.write_all(b"<broken>").unwrap();
            continue;
        }
        write!(
            zip,
            r#"<sld><p><t>Slide {i}</t></p><pic><blip r:embed="im"/></pic></sld>"#
        )
        .unwrap();
        if i >= 129 {
            zip.start_file(format!("ppt/slides/_rels/slide{i}.xml.rels"), options)
                .unwrap();
            zip.write_all(br#"<Relationships><Relationship Id="im" Type="office/image" Target="../media/late.png"/></Relationships>"#).unwrap();
        }
    }
    zip.start_file("ppt/media/late.png", options).unwrap();
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(2, 2, image::Rgba([1, 2, 3, 255]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    zip.write_all(&png.into_inner()).unwrap();
    zip.finish().unwrap();
    let rt = fixture.runtime();
    let (_, alpha, _, source) = open_with_document(&rt, &fixture, name);
    let preview_id = create_preview(&rt, "paging", source);
    let req = || PreviewSessionRequest {
        preview_id: preview_id.clone(),
        native_presentation: None,
    };
    let snap = rt.start_preview(req()).unwrap();
    let PreviewRepresentation::Text {
        text,
        office: Some(view),
        ..
    } = snap.representation.unwrap().representation
    else {
        panic!("missing layout")
    };
    assert_eq!(text.trim(), "Slide 1");
    assert_eq!(view.slide_tokens.len(), 130);
    assert!(view.picture_tokens().is_empty());
    let asset = |token: &str| super::types::PreviewAssetRequestDto {
        preview_id: preview_id.clone(),
        request_id: snap.request_id.clone(),
        source_version: snap.source_version.clone().unwrap(),
        asset_token: token.into(),
        offset_bytes: None,
        max_bytes: None,
    };
    let last = || asset(&view.slide_tokens[129]);
    let mut wrong = last();
    wrong.request_id.push('x');
    assert!(rt.request_preview_asset(wrong).is_err());
    let mut wrong = last();
    wrong.source_version.push('x');
    assert!(rt.request_preview_asset(wrong).is_err());
    let mut range = last();
    range.offset_bytes = Some(0);
    assert!(rt.request_preview_asset(range).is_err());
    assert!(rt
        .request_preview_asset(asset("preview-asset-page-130"))
        .is_err());
    assert!(rt
        .request_preview_asset(asset(&view.slide_tokens[29]))
        .is_err());
    let load = |i: usize| {
        let res = rt
            .request_preview_asset(asset(&view.slide_tokens[i - 1]))
            .unwrap();
        assert_eq!(res.media_type, "application/vnd.fylura.slide+json");
        let doc: serde_json::Value = serde_json::from_slice(&res.bytes).unwrap();
        assert_eq!(doc["text"].as_str().unwrap().trim(), format!("Slide {i}"));
        assert!(!doc.to_string().contains("ppt/"));
        assert!(doc["office"].get("slideTokens").is_none());
        let layout: crate::content::OfficeLayout =
            serde_json::from_value(doc["office"].clone()).unwrap();
        let key = layout.picture_tokens()[0].to_owned();
        key
    };
    let picture = load(130);
    assert_eq!(picture, load(129));
    assert_eq!(
        rt.request_preview_asset(asset(&picture))
            .unwrap()
            .media_type,
        "image/png"
    );
    rt.switch_preview_source(PreviewSwitchSourceRequest {
        preview_id: preview_id.clone(),
        request_id: "switched".into(),
        source: alpha,
    })
    .unwrap();
    assert!(rt.request_preview_asset(asset(&picture)).is_err());
    assert!(rt.request_preview_asset(last()).is_err());
    rt.dispose_preview(req()).unwrap();
    assert!(rt.dispose());
}

#[cfg(windows)]
#[test]
fn windows_office_word_segments_keep_tables_whole_and_revoke_late_images() {
    use crate::file_workspace::preview::PreviewRepresentation;
    use std::io::Write;
    use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};
    let fixture = Fixture::new("word-parts");
    let name = "guide.docx";
    let mut zip = ZipWriter::new(fs::File::create(fixture.root.join(name)).unwrap());
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    zip.start_file("word/document.xml", opts).unwrap();
    let paragraph = "Paragraph ".repeat(1900);
    write!(zip,r#"<w:document><w:body>
      <w:p><w:r><w:t>First {paragraph}</w:t></w:r></w:p>
      <w:tbl><w:tr><w:tc><w:p><w:r><w:t>Table start {paragraph}</w:t></w:r></w:p></w:tc>
      <w:tc><w:p><w:r><w:t>Table end</w:t></w:r><w:r><w:rPr><w:vanish/></w:rPr><w:t>secret</w:t></w:r>
      <w:r><w:drawing><wp:inline><a:blip r:embed="photo"/></wp:inline></w:drawing></w:r></w:p></w:tc></w:tr></w:tbl>
      <w:p><w:r><w:t>Last {paragraph}</w:t></w:r></w:p><w:sectPr><w:pgSz w:w="12345" w:h="23456"/></w:sectPr>
      </w:body></w:document>"#).unwrap();
    zip.start_file("word/_rels/document.xml.rels", opts)
        .unwrap();
    zip.write_all(br#"<Relationships><Relationship Id="photo" Type="o/image" Target="media/late.png"/></Relationships>"#).unwrap();
    zip.start_file("word/media/late.png", opts).unwrap();
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(2, 2, image::Rgba([2, 4, 6, 255]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    zip.write_all(&png.into_inner()).unwrap();
    zip.finish().unwrap();
    let rt = fixture.runtime();
    let (_, alpha, _, source) = open_with_document(&rt, &fixture, name);
    let preview_id = create_preview(&rt, "word", source);
    let req = || PreviewSessionRequest {
        preview_id: preview_id.clone(),
        native_presentation: None,
    };
    let snap = rt.start_preview(req()).unwrap();
    let PreviewRepresentation::Text {
        text,
        office: Some(view),
        ..
    } = snap.representation.unwrap().representation
    else {
        panic!("missing Word layout")
    };
    assert!(text.contains("First") && !text.contains("Table"));
    assert_eq!(view.word_tokens.len(), 3);
    assert!(view.slide_tokens.is_empty() && view.picture_tokens().is_empty());
    assert!(serde_json::to_string(&view).unwrap().contains("12345"));
    let asset = |key: &str| super::types::PreviewAssetRequestDto {
        preview_id: preview_id.clone(),
        request_id: snap.request_id.clone(),
        source_version: snap.source_version.clone().unwrap(),
        asset_token: key.into(),
        offset_bytes: None,
        max_bytes: None,
    };
    let page = || asset(&view.word_tokens[1]);
    let mut wrong = page();
    wrong.source_version.push('x');
    assert!(rt.request_preview_asset(wrong).is_err());
    let mut wrong = page();
    wrong.request_id.push('x');
    assert!(rt.request_preview_asset(wrong).is_err());
    assert!(rt
        .request_preview_asset(asset("preview-asset-page-2"))
        .is_err());
    let load = || {
        let result = rt.request_preview_asset(page()).unwrap();
        assert_eq!(result.media_type, "application/vnd.fylura.word+json");
        let part: serde_json::Value = serde_json::from_slice(&result.bytes).unwrap();
        let text = part["text"].as_str().unwrap();
        assert!(
            text.contains("Table start")
                && text.contains("Table end")
                && !text.contains("First")
                && !text.contains("Last")
        );
        assert!(!part.to_string().contains("secret") && !part.to_string().contains("late.png"));
        assert!(part["office"].get("wordTokens").is_none());
        let layout: crate::content::OfficeLayout =
            serde_json::from_value(part["office"].clone()).unwrap();
        layout.picture_tokens()[0].to_owned()
    };
    let key = load();
    assert_eq!(key, load());
    assert_eq!(
        rt.request_preview_asset(asset(&key)).unwrap().media_type,
        "image/png"
    );
    rt.switch_preview_source(PreviewSwitchSourceRequest {
        preview_id: preview_id.clone(),
        request_id: "next".into(),
        source: alpha,
    })
    .unwrap();
    assert!(rt.request_preview_asset(page()).is_err());
    assert!(rt.request_preview_asset(asset(&key)).is_err());
    rt.dispose_preview(req()).unwrap();
    assert!(rt.dispose());
}

// Opt-in only. The directory must contain purpose-built fixtures, never personal files.
#[test]
#[ignore = "requires the local generated preview format corpus"]
fn preview_format_corpus() {
    use crate::file_workspace::preview::PreviewRepresentation as Rep;
    let root = PathBuf::from(std::env::var_os("FYLURA_PREVIEW_FORMAT_SAMPLES").unwrap());
    let mut failures = vec![];
    let mut checked = 0;
    for item in fs::read_dir(root).unwrap() {
        let item = item.unwrap();
        let name = item.file_name().to_str().unwrap().to_owned();
        let extension = name.rsplit('.').next().unwrap();
        let expected = match extension {
            "xls" | "doc" | "ppt" | "docx" | "pptx" | "xlsx" | "docm" | "pptm" | "xlsm" | "odt"
            | "ods" | "odp" | "rtf" => "office",
            "html" | "htm" | "epub" => "reading",
            "rar" | "7z" | "tar" | "gz" | "tgz" | "zip" => "archive",
            "mp4" | "mkv" | "webm" | "mov" | "avi" | "ogg" | "mp3" | "m4a" | "aac" | "flac"
            | "wav" => "media",
            "png" | "jpg" | "tiff" | "bmp" | "heic" | "webp" | "avif" | "gif" | "svg" => "image",
            _ => continue,
        };
        checked += 1;
        let fixture = Fixture::new("format-corpus");
        fs::copy(item.path(), fixture.root.join(&name)).unwrap();
        let runtime = fixture.runtime();
        let (_, _, _, source) = open_with_document(&runtime, &fixture, &name);
        let id = create_preview(&runtime, "corpus", source);
        let request = PreviewSessionRequest {
            preview_id: id.clone(),
            native_presentation: None,
        };
        let start = std::time::Instant::now();
        let snap = runtime.start_preview(request.clone()).unwrap();
        let artifact = |token: &str, max_bytes: Option<u32>| {
            runtime
                .request_preview_asset(super::types::PreviewAssetRequestDto {
                    preview_id: id.clone(),
                    request_id: snap.request_id.clone(),
                    source_version: snap.source_version.clone().unwrap(),
                    asset_token: token.into(),
                    offset_bytes: max_bytes.map(|_| 0),
                    max_bytes,
                })
                .unwrap()
        };
        let actual = match snap.representation.as_ref().map(|e| &e.representation) {
            Some(Rep::Text {
                text,
                language: Some(language),
                ..
            }) if matches!(language.as_str(), "html" | "epub") && text.contains("FyluraSample") => {
                "reading"
            }
            Some(Rep::Text { text, office, .. })
                if text.contains("FyluraSample") && !text.contains("INERT_PREVIEW_MARKER") =>
            {
                if matches!(
                    extension,
                    "doc"
                        | "xls"
                        | "ppt"
                        | "docx"
                        | "pptx"
                        | "xlsx"
                        | "odt"
                        | "ods"
                        | "odp"
                        | "rtf"
                ) {
                    assert!(office.is_some(), "expected layout for {name}");
                }
                "office"
            }
            Some(Rep::ArchiveTree { encoded_tree })
                if encoded_tree.contains("\"kind\":\"file\"") =>
            {
                "archive"
            }
            Some(Rep::Image {
                asset_token,
                media_type,
                ..
            }) => {
                let bytes = artifact(asset_token, None).bytes;
                if extension == "gif" {
                    assert_eq!(media_type, "image/gif");
                    let mut frames = gif::DecodeOptions::new().read_info(&bytes[..]).unwrap();
                    for _ in 0..2 {
                        assert!(frames.read_next_frame().unwrap().is_some());
                    }
                } else {
                    assert!(image::load_from_memory(&bytes).is_ok());
                }
                "image"
            }
            Some(Rep::Media {
                asset_token, tags, ..
            }) => {
                if matches!(name.as_str(), "sample.ogg" | "sample.flac" | "sample.mkv") {
                    let wav = artifact(asset_token, None);
                    assert_eq!(wav.media_type, "audio/wav");
                    assert!(wav.bytes.starts_with(b"RIFF") && wav.bytes.len() > 44);
                }
                if extension == "mp3" {
                    let tags = tags.as_ref().unwrap();
                    assert_eq!(tags.title.as_deref(), Some("Signal Study"));
                    assert!(tags.artwork.is_some());
                }
                assert_eq!(
                    artifact(asset_token, Some(64)).bytes,
                    fs::read(item.path()).unwrap()[..64]
                );
                "media"
            }
            _ => "missing",
        };
        println!("CORPUS {name} {actual} {}ms", start.elapsed().as_millis());
        if actual != expected {
            failures.push(name);
        }
        runtime.dispose_preview(request).unwrap();
        assert!(runtime.dispose());
    }
    assert!(checked > 0, "no preview fixtures found");
    assert!(failures.is_empty(), "{failures:?}");
}

fn observe_preview_files(db: &Database, root: &Path, paths: &[String]) {
    use crate::db::{
        scan::{ScanAdmissionOptions, ScanBatchInput},
        InsertFileRequest,
    };
    let admission = db
        .admit_managed_scan(&ScanAdmissionOptions {
            request: crate::scanner::ManagedScanRequest {
                roots: vec![root.to_string_lossy().into_owned()],
                request_key: Some("preview-read-proof".into()),
                dedupe: false,
            },
            run_id_override: None,
        })
        .unwrap();
    let run = db.claim_queued_scan_run(&admission.runs[0].id).unwrap();
    let entries: Vec<_> = paths
        .iter()
        .map(|path| {
            let file = Path::new(path);
            let normalized = path.replace('\\', "/");
            InsertFileRequest {
                id: normalized.clone(),
                path: normalized,
                name: file.file_name().unwrap().to_str().unwrap().to_owned(),
                extension: file.extension().unwrap().to_str().unwrap().to_owned(),
                size: file.metadata().unwrap().len() as i64,
                mtime: 2,
                ctime: 1,
                is_dir: false,
                state_code: 0,
            }
        })
        .collect();
    db.persist_scan_batch(
        &run.dto.id,
        run.dto.revision,
        run.root_revision,
        run.session_revision,
        &ScanBatchInput {
            entries: &entries,
            errors: &[],
            scanned_files: entries.len() as _,
            scanned_directories: 0,
            processed_bytes: 0,
            warnings: 0,
        },
    )
    .unwrap();
}

#[test]
fn preview_managed_first_lease_rejects_an_equal_byte_replacement() {
    let fixture = Fixture::new("first-lease");
    let runtime = fixture.runtime();
    let db = &runtime.inner.database;
    let path = fixture.root.join("beta.txt");
    observe_preview_files(db, &fixture.root, &[path.to_string_lossy().into_owned()]);
    let file_id = db.get_paged_files(Some(1), Some(0), None).unwrap().files[0]
        .id
        .clone();
    let source = PreviewSourceRef::Managed { file_id };
    let kept = fixture.root.join("kept.txt");
    fs::rename(&path, &kept).unwrap();
    fs::copy(&kept, &path).unwrap();
    assert!(runtime
        .inner
        .read_gate
        .current_source_version(&source)
        .is_err());
    assert_eq!(runtime.inner.read_gate.active_lease_count(), 0);
    fs::rename(&path, fixture.root.join("other.txt")).unwrap();
    fs::rename(&kept, &path).unwrap();
    fs::write(&path, b"ordinary edit to original object").unwrap();
    assert!(runtime
        .inner
        .read_gate
        .current_source_version(&source)
        .is_ok());
}

#[test]
fn preview_external_open_requires_a_current_managed_preview() {
    let fixture = Fixture::new("managed-preview-open");
    let runtime = fixture.runtime();
    let db = &runtime.inner.database;
    let path = fixture.root.join("native.pdf");
    observe_preview_files(db, &fixture.root, &[path.to_string_lossy().into_owned()]);
    let file_id = db.get_paged_files(Some(1), Some(0), None).unwrap().files[0]
        .id
        .clone();
    let preview_id = create_preview(&runtime, "managed", PreviewSourceRef::Managed { file_id });
    let request = PreviewSessionRequest {
        preview_id: preview_id.clone(),
        native_presentation: None,
    };
    let snapshot = runtime.start_preview(request.clone()).unwrap();
    let open = super::types::PreviewOpenExternalRequest {
        preview_id,
        request_id: snapshot.request_id.clone(),
        source_version: snapshot.source_version.clone().unwrap(),
    };
    // Quick Look does not grant external open. Simulate a failed attachment
    // so the same managed PDF reaches the authorized metadata fallback.
    #[cfg(target_os = "macos")]
    if crate::platform::macos::native_preview::available() {
        let presentation = native_presentation_for_snapshot(&snapshot);
        assert!(!snapshot.effective_capabilities.can_open_external);
        assert!(runtime.resolve_preview_launch_path(&open).is_err());
        let fallback = runtime
            .native_preview_attach_failed(&snapshot, &presentation, "test_attach_failed".into())
            .expect("managed PDF fallback");
        assert!(fallback.effective_capabilities.can_open_external);
    }
    assert_eq!(
        runtime
            .resolve_preview_launch_path(&open)
            .unwrap()
            .canonicalize()
            .unwrap(),
        path.canonicalize().unwrap()
    );
    runtime.dispose_preview(request).unwrap();
    assert!(runtime.resolve_preview_launch_path(&open).is_err());
}

#[test]
fn preview_external_open_rechecks_the_live_source_without_launching_an_app() {
    use super::types::PreviewOpenExternalRequest;
    let fixture = Fixture::new("external-open");
    let runtime = fixture.runtime();
    let path = fixture.root.join("sample.WMV");
    fs::write(&path, b"unsupported codec").unwrap();
    let (_, next, _, source) = open_with_document(&runtime, &fixture, "sample.WMV");
    let id = create_preview(&runtime, "first", source);
    let snapshot = runtime
        .start_preview(PreviewSessionRequest {
            preview_id: id.clone(),
            native_presentation: None,
        })
        .unwrap();
    let request = PreviewOpenExternalRequest {
        preview_id: id.clone(),
        request_id: "first".into(),
        source_version: snapshot.source_version.unwrap(),
    };
    assert_eq!(
        runtime
            .resolve_preview_launch_path(&request)
            .unwrap()
            .canonicalize()
            .unwrap(),
        path.canonicalize().unwrap()
    );
    for bad in [
        PreviewOpenExternalRequest {
            request_id: "wrong".into(),
            ..request.clone()
        },
        PreviewOpenExternalRequest {
            source_version: "wrong".into(),
            ..request.clone()
        },
    ] {
        assert!(runtime.resolve_preview_launch_path(&bad).is_err());
    }
    let mut forged = serde_json::to_value(&request).unwrap();
    forged["path"] = "another.mp4".into();
    assert!(serde_json::from_value::<PreviewOpenExternalRequest>(forged).is_err());
    for name in [
        "track.mp4.exe",
        "x.lnk",
        "app.command",
        "y.url",
        "x.cmd",
        "no-extension",
    ] {
        assert!(!super::launch::supports_preview_open(
            &fixture.root.join(name)
        ));
    }
    fs::write(path, b"changed on disk").unwrap();
    assert!(runtime.resolve_preview_launch_path(&request).is_err());
    runtime
        .switch_preview_source(PreviewSwitchSourceRequest {
            preview_id: id,
            request_id: "next".into(),
            source: next,
        })
        .unwrap();
    assert!(runtime.resolve_preview_launch_path(&request).is_err());
}

#[test]
fn streaming_preview_seeks_and_revokes_after_switch() {
    use crate::file_workspace::preview::PreviewRepresentation;
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    use tauri::http::Request;
    let fixture = Fixture::new("local-media");
    let mut bytes = vec![0; 2 * 1024 * 1024];
    let size = bytes.len() as u32;
    bytes[..4].copy_from_slice(b"RIFF");
    bytes[4..8].copy_from_slice(&(size - 8).to_le_bytes());
    bytes[8..16].copy_from_slice(b"WAVEfmt ");
    bytes[16..20].copy_from_slice(&16u32.to_le_bytes());
    bytes[20..24].copy_from_slice(&[1, 0, 1, 0]);
    bytes[24..28].copy_from_slice(&44100u32.to_le_bytes());
    bytes[28..32].copy_from_slice(&88200u32.to_le_bytes());
    bytes[32..36].copy_from_slice(&[2, 0, 16, 0]);
    bytes[36..40].copy_from_slice(b"data");
    bytes[40..44].copy_from_slice(&(size - 44).to_le_bytes());
    bytes[2 * 1024 * 1024 - 1] = 97;
    fs::write(fixture.root.join("track.wav"), bytes).unwrap();
    let runtime = fixture.runtime();
    let (_, next, _, source) = open_with_document(&runtime, &fixture, "track.wav");
    let preview_id = create_preview(&runtime, "media", source);
    let request = PreviewSessionRequest {
        preview_id: preview_id.clone(),
        native_presentation: None,
    };
    let snap = runtime.start_preview(request.clone()).unwrap();
    let PreviewRepresentation::Media { asset_token, .. } =
        snap.representation.unwrap().representation
    else {
        panic!("not media")
    };
    let open = super::types::PreviewOpenExternalRequest {
        preview_id: preview_id.clone(),
        request_id: snap.request_id.clone(),
        source_version: snap.source_version.clone().unwrap(),
    };
    assert!(runtime.resolve_preview_launch_path(&open).is_ok());
    let make = |id: &str, range: &str| {
        let token=URL_SAFE_NO_PAD.encode(serde_json::to_vec(&serde_json::json!({
            "previewId":preview_id,"requestId":id,"assetToken":asset_token,"sourceVersion":snap.source_version
        })).unwrap());
        Request::builder()
            .uri(format!("/{token}"))
            .header("Range", range)
            .body(Vec::new())
            .unwrap()
    };
    let read = |id: &str, r: &str| super::media::serve(&runtime, &make(id, r));
    let compatible = |id: &str, r: &str| {
        let mut req = make(id, r);
        *req.uri_mut() = format!("/pcm-{}", req.uri().path().trim_start_matches('/'))
            .parse()
            .unwrap();
        super::media::serve(&runtime, &req)
    };
    assert!(compatible("other", "bytes=0-1").is_none());
    assert!(read("other", "bytes=0-1").is_none());
    let id = &snap.request_id;
    let converted = compatible(id, "bytes=0-3").unwrap();
    assert_eq!(converted.status(), 206);
    assert_eq!(converted.body(), b"RIFF");
    assert_eq!(compatible(id, "bytes=-1").unwrap().body(), &vec![97]);
    assert_eq!(read(id, "bytes=0-").unwrap().body().len(), 1024 * 1024);
    assert_eq!(read(id, "bytes=2097152-").unwrap().status(), 416);
    let last = read(id, "bytes=-1").unwrap();
    assert_eq!(last.body(), &vec![97]);
    assert_eq!(
        last.headers()["content-range"],
        "bytes 2097151-2097151/2097152"
    );
    runtime
        .switch_preview_source(PreviewSwitchSourceRequest {
            preview_id: preview_id.clone(),
            request_id: "next".into(),
            source: next,
        })
        .unwrap();
    assert!(runtime.resolve_preview_launch_path(&open).is_err());
    assert!(read(id, "bytes=0-1").is_none());
    assert!(compatible(id, "bytes=0-3").is_none());
    runtime.dispose_preview(request).unwrap();
    assert!(runtime.dispose());
}

#[cfg(windows)]
#[test]
fn switching_away_from_a_large_word_preview_drops_the_old_layout() {
    use crate::file_workspace::preview::PreviewRepresentation;
    use std::io::Write;
    use zip::{write::SimpleFileOptions, ZipWriter};
    let fixture = Fixture::new("word-turn");
    let name = "large.docx";
    let mut zip = ZipWriter::new(fs::File::create(fixture.root.join(name)).unwrap());
    zip.start_file(
        "word/document.xml",
        SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
    )
    .unwrap();
    let paragraph = "<w:p><w:r><w:t>Long document with multiple pages and runs. </w:t></w:r><w:r><w:t>A second run.</w:t></w:r></w:p>";
    write!(
        zip,
        "<w:document><w:body>{}</w:body></w:document>",
        paragraph.repeat(3000)
    )
    .unwrap();
    zip.finish().unwrap();
    let rt = fixture.runtime();
    let (_, _, next, source) = open_with_document(&rt, &fixture, name);
    let preview_id = create_preview(&rt, "large", source);
    let req = PreviewSessionRequest {
        preview_id: preview_id.clone(),
        native_presentation: None,
    };
    let snap = rt.start_preview(req.clone()).unwrap();
    let session = rt
        .inner
        .preview_sessions
        .lock()
        .unwrap()
        .get(&preview_id)
        .cloned()
        .unwrap();
    let revoked = session.revocation_snapshot();
    assert!(revoked.representation.is_none());
    assert_eq!(revoked.source_version, snap.source_version);
    assert_eq!(revoked.request_id, snap.request_id);
    assert!(matches!(
        snap.representation.unwrap().representation,
        PreviewRepresentation::Text {
            office: Some(_),
            ..
        }
    ));
    let switched = rt
        .switch_preview_source(PreviewSwitchSourceRequest {
            preview_id,
            request_id: "after".into(),
            source: next.clone(),
        })
        .unwrap();
    assert_eq!(switched.source, next);
    assert!(switched.representation.is_none());
    assert!(rt.dispose_preview(req).unwrap());
}

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn preview_neighbor_reads_once_and_keeps_no_lease_or_session() {
    use super::types::PreviewPreloadRequest;
    let fixture = Fixture::new("preload");
    let runtime = fixture.runtime();
    let (_, alpha, beta, _) = open_sources(&runtime, &fixture);
    let preview_id = create_preview(&runtime, "first", beta);
    let req = PreviewSessionRequest {
        preview_id: preview_id.clone(),
        native_presentation: None,
    };
    let snap = runtime.start_preview(req.clone()).unwrap();
    let read = PreviewPreloadRequest {
        preview_id: preview_id.clone(),
        request_id: snap.request_id.clone(),
        source_version: snap.source_version.clone().unwrap(),
        source: alpha.clone(),
    };
    for stale in [
        PreviewPreloadRequest {
            request_id: "stale".into(),
            ..read.clone()
        },
        PreviewPreloadRequest {
            source_version: "stale".into(),
            ..read.clone()
        },
    ] {
        assert!(!runtime.preload_preview_neighbor(stale).unwrap());
    }
    let leases = runtime.inner.read_gate.active_lease_count();
    assert!(runtime.preload_preview_neighbor(read.clone()).unwrap());
    assert!(!runtime.preload_preview_neighbor(read.clone()).unwrap());
    assert_eq!(runtime.inner.read_gate.active_lease_count(), leases);
    assert_eq!(runtime.inner.preview_sessions.lock().unwrap().len(), 1);
    assert_eq!(
        runtime.snapshot_preview(req.clone()).unwrap().source,
        snap.source
    );
    runtime
        .switch_preview_source(PreviewSwitchSourceRequest {
            preview_id,
            request_id: "second".into(),
            source: alpha,
        })
        .unwrap();
    assert!(!runtime.preload_preview_neighbor(read.clone()).unwrap());
    assert!(runtime.dispose_preview(req).unwrap());
    assert!(!runtime.preload_preview_neighbor(read).unwrap());
}

#[test]
fn preview_neighbor_rejects_other_enumerations_and_nonlocal_files() {
    use super::types::PreviewPreloadRequest;
    use crate::file_workspace::contracts::ContentReadEligibility;
    let fixture = Fixture::new("preload-boundary");
    let runtime = fixture.runtime();
    let (_, alpha, beta, _) = open_sources(&runtime, &fixture);
    let (_, other, _, _) = open_sources(&runtime, &fixture);
    for (n, source) in [other, beta.clone(), alpha].into_iter().enumerate() {
        let preview_id = create_preview(&runtime, &format!("turn-{n}"), beta.clone());
        let req = PreviewSessionRequest {
            preview_id: preview_id.clone(),
            native_presentation: None,
        };
        let snap = runtime.start_preview(req.clone()).unwrap();
        let read = PreviewPreloadRequest {
            preview_id,
            request_id: snap.request_id,
            source_version: snap.source_version.unwrap(),
            source,
        };
        if n == 2 {
            runtime
                .inner
                .read_gate
                .set_test_eligibility(Some(ContentReadEligibility::MaterializationRequired));
        }
        assert!(!runtime.preload_preview_neighbor(read).unwrap());
        runtime.inner.read_gate.set_test_eligibility(None);
        runtime.dispose_preview(req).unwrap();
        assert_eq!(runtime.inner.read_gate.active_lease_count(), 0);
    }
}

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn preview_neighbor_managed_stays_in_directory_and_cancels_with_owner() {
    use super::types::PreviewPreloadRequest;
    let fixture = Fixture::new("preload-library");
    let runtime = fixture.runtime();
    let db = &runtime.inner.database;
    fs::create_dir(fixture.root.join("nested")).unwrap();
    fs::write(fixture.root.join("nested/other.txt"), "other").unwrap();
    let paths = ["alpha.txt", "beta.txt", "nested/other.txt"]
        .map(|name| fixture.root.join(name).to_string_lossy().into_owned());
    observe_preview_files(db, &fixture.root, &paths);
    let rows = db.get_paged_files(Some(10), Some(0), None).unwrap().files;
    let file = |name: &str| PreviewSourceRef::Managed {
        file_id: rows.iter().find(|row| row.name == name).unwrap().id.clone(),
    };
    for (name, allow) in [("other.txt", false), ("alpha.txt", true)] {
        let preview_id = create_preview(&runtime, "managed-neighbor", file("beta.txt"));
        let req = PreviewSessionRequest {
            preview_id: preview_id.clone(),
            native_presentation: None,
        };
        let snap = runtime.start_preview(req.clone()).unwrap();
        let read = PreviewPreloadRequest {
            preview_id,
            request_id: snap.request_id,
            source_version: snap.source_version.unwrap(),
            source: file(name),
        };
        assert_eq!(runtime.preload_preview_neighbor(read).unwrap(), allow);
        runtime.dispose_preview(req).unwrap();
    }
    let preview_id = create_preview(&runtime, "cancellable", file("beta.txt"));
    let req = PreviewSessionRequest {
        preview_id: preview_id.clone(),
        native_presentation: None,
    };
    let snap = runtime.start_preview(req).unwrap();
    let session = runtime
        .inner
        .preview_sessions
        .lock()
        .unwrap()
        .get(&preview_id)
        .cloned()
        .unwrap();
    let (_, cancel) = session
        .claim_neighbor_read(&snap.request_id, snap.source_version.as_deref().unwrap())
        .unwrap();
    assert!(!cancel.is_cancelled());
    runtime
        .switch_preview_source(PreviewSwitchSourceRequest {
            preview_id,
            request_id: "later".into(),
            source: file("alpha.txt"),
        })
        .unwrap();
    assert!(cancel.is_cancelled());
}
