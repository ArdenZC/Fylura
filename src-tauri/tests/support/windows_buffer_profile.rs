//! Manual ordinary-user qualification. Only the allocation size changes.
use super::{native_copy_resources, physical_volume_id};
use fylura_tauri::{
    db::Database,
    file_ops::{
        execute_moves_with_persistence, native_qa_copy_phase_timings,
        native_qa_transfer_copy_preview, reset_native_qa_copy_phase_timings, ExecuteMovesRequest,
    },
    fs_safety::{copy_commit::with_windows_copy_buffer_for_qa, identity::capture_identity},
};
use std::{fs, path::Path, time::Instant};

pub(super) fn run(db: &Database, root: &Path) {
    fs::create_dir(root).expect("create isolated buffer profile root");
    let sizes = [0usize, 4, 4095, 4096, 4097, 16384, 65536, 1048576];
    let boundary = std::env::var("ZC_BUFFER_BOUNDARY").as_deref() == Ok("1");
    let cases = if boundary {
        sizes
            .into_iter()
            .map(|size| (128, Some(size)))
            .chain([(256, None)])
            .collect::<Vec<_>>()
    } else {
        vec![(10_000_u32, None), (100_000, None), (512, None)]
    };
    for (entries, uniform) in cases {
        let label = uniform.map_or_else(|| "mixed".to_owned(), |n| n.to_string());
        let name = format!("files-{entries}-{label}");
        let source = root.join(&name);
        fs::create_dir(&source).unwrap();
        let mut payload = Vec::new();
        let mut file_bytes = 0_u64;
        let mut adaptive_bytes = 0_u64;
        for ordinal in 0..entries {
            // Match the existing 10k, 100k and mixed-size native fixtures.
            let size = match entries {
                128 | 256 => uniform.unwrap_or(sizes[ordinal as usize % sizes.len()]),
                10_000 => 4096,
                100_000 => 4,
                _ => match ordinal % 8 {
                    0 => 1024 * 1024,
                    1..=3 => 64 * 1024,
                    _ => 4 * 1024,
                },
            };
            payload.resize(size, 0x41);
            if size >= 4 {
                payload[..4].copy_from_slice(&ordinal.to_le_bytes());
            }
            file_bytes += size as u64;
            adaptive_bytes += if size < 4096 { 4096 } else { 1 << 20 };
            fs::write(source.join(format!("{ordinal:06}.bin")), &payload).unwrap();
        }
        let reference = capture_identity(&source, None).unwrap();
        assert!(reference.full_hash.is_some());
        assert_eq!(reference.size, file_bytes);
        let volume = physical_volume_id(&source);
        for (sample, fixed_first) in [(1, true), (2, false)] {
            for fixed in [fixed_first, !fixed_first] {
                let mode = if fixed { "fixed" } else { "adaptive" };
                let destination = root.join(format!("{entries}-{label}-{sample}-{mode}"));
                fs::create_dir(&destination).unwrap();
                assert_eq!(physical_volume_id(&destination), volume);
                // Reread and validate the same fixture before each arm. Do not
                // claim control over Windows' cache residency or disk load.
                let before = capture_identity(&source, None).unwrap();
                assert_eq!(before.full_hash, reference.full_hash);
                let start = Instant::now();
                let preview = native_qa_transfer_copy_preview(&source, &destination).unwrap();
                let preview_ms = start.elapsed().as_millis();
                let request = ExecuteMovesRequest {
                    operations: vec![preview],
                };
                let resources = native_copy_resources::NativeProcessMonitor::start()
                    .expect("sample Windows process resources");
                reset_native_qa_copy_phase_timings();
                let start = Instant::now();
                let (result, buffer_bytes) = with_windows_copy_buffer_for_qa(fixed, || {
                    execute_moves_with_persistence(db, request)
                });
                let execute_ms = start.elapsed().as_millis();
                let stats =
                    native_copy_resources::format_native_process_stats(Some(resources.finish()));
                let phases = native_qa_copy_phase_timings();
                assert_eq!(result.unwrap().logs[0].status, "success");
                // Catch a bypassed buffer, a new worker thread, or a mode that
                // did not take effect before attributing any timing difference.
                assert_eq!(
                    buffer_bytes,
                    if fixed {
                        u64::from(entries) << 20
                    } else {
                        adaptive_bytes
                    }
                );
                let target = destination.join(&name);
                let actual = capture_identity(&target, None).unwrap();
                assert_eq!(actual.full_hash, reference.full_hash);
                assert_eq!(actual.size, reference.size);
                assert_eq!(fs::read_dir(&target).unwrap().count(), entries as usize);
                assert_eq!(
                    fs::metadata(target.join("000000.bin"))
                        .unwrap()
                        .modified()
                        .unwrap(),
                    fs::metadata(source.join("000000.bin"))
                        .unwrap()
                        .modified()
                        .unwrap()
                );
                println!(
                    "Windows buffer-only entries={entries} sample={sample} mode={mode} uniformBytes={label} fixedFirst={fixed_first} volume={volume} payloadBytes={file_bytes} bufferBytes={buffer_bytes} cache=sourceRereadUncontrolled previewMs={preview_ms} executeMs={execute_ms} phaseTimingsNs={phases:?} resources={stats} contentVerified=true"
                );
            }
        }
        assert_eq!(
            capture_identity(&source, None).unwrap().full_hash,
            reference.full_hash
        );
    }
}
