//! Authorized, bounded source reads. Extraction and provider revalidation
//! deliberately use separate snapshots, with one digest per read.
use super::*;

pub(super) fn read_bounded_file(
    path: &Path,
    max_bytes: usize,
    cancel: Option<&CancellationToken>,
) -> Result<(Vec<u8>, String), DbError> {
    let mut bytes = Vec::new();
    let digest = stream_bounded(path, max_bytes, cancel, |chunk| {
        bytes.extend_from_slice(chunk)
    })?;
    Ok((bytes, digest))
}

pub(super) fn stream_bounded(
    path: &Path,
    max_bytes: usize,
    cancel: Option<&CancellationToken>,
    mut consume: impl FnMut(&[u8]),
) -> Result<String, DbError> {
    if cancel.is_some_and(CancellationToken::is_cancelled) {
        return Err(DbError::Validation("content_run_cancelled".into()));
    }
    let eligibility = classify_path(path, false);
    if !eligibility.is_eligible() {
        return Err(DbError::Validation(eligibility.reason().into()));
    }
    let (metadata, expected) = crate::fs_safety::physical::capture_library_observation(path)
        .map_err(|_| DbError::Validation("content_source_unavailable".into()))?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err(DbError::Validation(
            "content_source_not_regular_file".into(),
        ));
    }
    if metadata.len() > max_bytes as u64 {
        return Err(DbError::Validation(
            "content_source_byte_limit_exceeded".into(),
        ));
    }
    let file = {
        #[cfg(target_os = "macos")]
        {
            crate::platform::macos::file_semantics::open_content_read(path)
                .map_err(|reason| DbError::Validation(reason.to_string()))
        }
        #[cfg(not(target_os = "macos"))]
        {
            #[cfg(windows)]
            {
                crate::platform::windows::cloud_metadata::open_transfer_content(path)
                    .map_err(|error| DbError::Validation(error.to_string()))
            }
            #[cfg(not(windows))]
            File::open(path).map_err(|error| DbError::Validation(error.to_string()))
        }
    }?;
    #[cfg(all(test, windows))]
    search_profile::open();
    #[cfg(all(test, windows))]
    let hash_time = Instant::now();
    let mut digest = Hasher::new();
    let read = || -> std::io::Result<()> {
        crate::fs_safety::physical::verify_content_handle(path, &file, &expected)?;
        let mut input = &file;
        let mut total = 0;
        let mut buffer = [0u8; 64 * 1024];
        loop {
            if cancel.is_some_and(CancellationToken::is_cancelled) {
                return Err(std::io::Error::other("cancelled"));
            }
            let n = input.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            total += n;
            if total > max_bytes {
                return Err(std::io::Error::other("too large"));
            }
            #[cfg(all(test, windows))]
            search_profile::read(n);
            digest.update(&buffer[..n]);
            consume(&buffer[..n]);
        }
        if total as u64 != metadata.len() {
            return Err(std::io::Error::other("content_source_changed"));
        }
        crate::fs_safety::physical::verify_content_handle(path, &file, &expected)
    };
    #[cfg(windows)]
    let result = crate::platform::windows::cloud_metadata::with_transfer_content_read(&file, read);
    #[cfg(all(test, windows))]
    search_profile::phase(3, hash_time);
    #[cfg(not(windows))]
    let result = {
        let mut read = read;
        read()
    };
    if cancel.is_some_and(CancellationToken::is_cancelled) {
        return Err(DbError::Validation("content_run_cancelled".into()));
    }
    result.map_err(|_| DbError::Validation("content_source_read_failed".into()))?;
    Ok(digest.finalize().to_hex().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn same_size_rebinding_during_extraction_never_returns_a_digest() {
        let root =
            crate::path_filter::managed_test_temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("source.txt");
        let kept = root.join("kept.txt");
        let bytes = vec![b'x'; 128 * 1024];
        std::fs::write(&path, &bytes).unwrap();
        let mut swapped = false;
        let result = stream_bounded(&path, bytes.len(), None, |_| {
            if !swapped {
                std::fs::rename(&path, &kept).unwrap();
                std::fs::copy(&kept, &path).unwrap();
                swapped = true;
            }
        });
        assert!(swapped);
        assert!(
            matches!(result, Err(DbError::Validation(reason)) if reason=="content_source_read_failed")
        );
        std::fs::remove_file(kept).unwrap();
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(root).unwrap();
    }

    #[test]
    fn cancel_at_chunk_boundary_never_returns_a_partial_digest() {
        let path =
            std::env::temp_dir().join(format!("content-stream-{}.txt", uuid::Uuid::new_v4()));
        let data = vec![b'a'; 192 * 1024];
        std::fs::write(&path, &data).unwrap();
        let token = CancellationToken::new();
        let mut delivered = 0;
        let error = stream_bounded(&path, data.len(), Some(&token), |chunk| {
            delivered += chunk.len();
            token.cancel();
        })
        .unwrap_err();
        assert!(matches!(error,DbError::Validation(code) if code=="content_run_cancelled"));
        assert!(delivered > 0 && delivered <= 64 * 1024);
        let (bytes, hash) = read_bounded_file(&path, data.len(), None).unwrap();
        assert_eq!(bytes, data);
        assert_eq!(hash, hash_bytes(&data));
        assert!(read_bounded_file(&path, data.len() - 1, None).is_err());
        std::fs::remove_file(path).unwrap();
    }
}
