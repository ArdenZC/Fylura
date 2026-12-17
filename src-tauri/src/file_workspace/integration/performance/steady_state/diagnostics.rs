//! Separate processes, never additional samples in the five-epoch hard gate.
use super::*;
use crate::file_workspace::integration::{types::BrowseCancelRequest, FileWorkspaceRuntime};
use windows_sys::Win32::System::Memory::{GetProcessHeap, HeapSummary, HEAP_SUMMARY};

const LONG_EPOCHS: usize = 20;

#[derive(serde::Serialize)]
struct Sample {
    phase: &'static str,
    epoch: usize,
    process: ProcessResources,
    default_heap_allocated: Option<usize>,
    default_heap_committed: Option<usize>,
    owners: RetainedOwners,
    browse_refs: usize,
    native_preview_bytes: u64,
    native_preview_inflight: usize,
}

fn sample(runtime: &FileWorkspaceRuntime, phase: &'static str, epoch: usize) -> Sample {
    let process = resources::snapshot();
    let mut heap = HEAP_SUMMARY {
        cb: std::mem::size_of::<HEAP_SUMMARY>() as u32,
        ..Default::default()
    };
    // The default process heap includes Rust System allocations but excludes
    // other heaps, stacks and direct VirtualAlloc. A failed query is unknown.
    // SAFETY: the borrowed process heap outlives the call and cb matches the output.
    let valid = unsafe { HeapSummary(GetProcessHeap(), 0, &mut heap) != 0 };
    let counts = runtime.resource_counts();
    Sample {
        phase,
        epoch,
        process,
        default_heap_allocated: valid.then_some(heap.cbAllocated),
        default_heap_committed: valid.then_some(heap.cbCommitted),
        owners: retained_owners(runtime),
        browse_refs: counts.browse_entry_refs,
        native_preview_bytes: counts.native_preview_bytes,
        native_preview_inflight: counts.native_preview_inflight,
    }
}

#[test]
#[ignore = "Windows attribution only, one workload per prepared-binary invocation"]
fn isolated_resource_lifetime() {
    let workload = std::env::var("FYLURA_RESOURCE_WORKLOAD").expect("select a workload");
    let fixture = WorkspaceFixture::large("resource-10k", 9_000, 1_000);
    let runtime = runtime_for_with_renderer(&fixture, Arc::new(PerformanceThumbnailRenderer));
    // Allocate storage once and serialize only after the final observation.
    let mut samples = Vec::with_capacity(5 * LONG_EPOCHS + 4);
    samples.push(sample(&runtime, "initialized", 0));
    let fixed = match workload.as_str() {
        "preview" | "thumbnail" => {
            if workload == "preview" {
                warm_preview_execution(&runtime, &fixture);
            } else {
                warm_thumbnail_cache(&runtime, &fixture);
            }
            let opened = open_fixture(&runtime, &fixture, "fixed-source");
            let pages = enumerate_fixture(
                &runtime,
                &opened.session_id,
                &opened.root_path_ref,
                "fixed-pages",
            );
            Some((opened.session_id, pages))
        }
        "combined" => {
            warm_preview_execution(&runtime, &fixture);
            warm_thumbnail_cache(&runtime, &fixture);
            None
        }
        "browse" => None,
        _ => panic!("unknown workload"),
    };
    resources::settle_allocator();
    samples.push(sample(&runtime, "baseline", 0));
    for epoch in 1..=LONG_EPOCHS {
        if let Some((session, pages)) = &fixed {
            if workload == "preview" {
                preview_cycles(&runtime, pages, epoch);
            } else {
                thumbnail_cycles(&runtime, pages, session, epoch, resources::snapshot());
            }
        } else if workload == "combined" {
            run_epoch(&runtime, &fixture, epoch);
        } else {
            let opened = open_fixture(&runtime, &fixture, &format!("browse-only-{epoch}"));
            let session_id = opened.session_id;
            let request = format!("browse-only-pages-{epoch}");
            let pages = enumerate_fixture(&runtime, &session_id, &opened.root_path_ref, &request);
            samples.push(sample(&runtime, "enumerated", epoch));
            runtime
                .cancel_enumeration(BrowseCancelRequest {
                    session_id: session_id.clone(),
                    enumeration: None,
                    request_id: Some(request),
                })
                .expect("cancel current enumeration");
            samples.push(sample(&runtime, "cancelled_with_pages", epoch));
            drop(pages);
            samples.push(sample(&runtime, "pages_dropped", epoch));
            runtime
                .dispose_browse(BrowseSessionRequest { session_id })
                .expect("dispose browse");
        }
        samples.push(sample(&runtime, "released", epoch));
        thread::sleep(Duration::from_millis(250));
        resources::settle_allocator();
        samples.push(sample(&runtime, "settled", epoch));
    }
    if let Some((session_id, pages)) = fixed {
        drop(pages);
        runtime
            .dispose_browse(BrowseSessionRequest { session_id })
            .expect("dispose fixed source");
    }
    assert!(runtime.dispose());
    samples.push(sample(&runtime, "disposed", LONG_EPOCHS));
    drop(runtime);
    thread::sleep(Duration::from_millis(250));
    resources::settle_allocator();
    let dropped = resources::snapshot();
    for observation in samples {
        metrics::emit_metric(
            "resource_isolation",
            metrics::OBSERVED,
            [
                ("workload".to_string(), json!(workload)),
                ("sample".to_string(), json!(observation)),
            ],
        );
    }
    metrics::emit_metric(
        "resource_after_drop",
        metrics::OBSERVED,
        [
            ("workload".to_string(), json!(workload)),
            ("process".to_string(), json!(dropped)),
        ],
    );
}
