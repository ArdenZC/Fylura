//! Publish the encoder output of a confirmed create_file in the source directory.
//! The transfer owns the preview token, journal and final target fingerprint.
use super::{AtomicMoveError, VerifiedDirectory};
use std::{
    ffi::OsStr,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

pub(crate) fn publish_image_copy(
    source: &Path,
    parent: &VerifiedDirectory,
    name: &OsStr,
    png: &[u8],
    cancel: Option<&AtomicBool>,
    source_current: impl FnOnce() -> bool,
) -> Result<(), AtomicMoveError> {
    if cancel.is_some_and(|flag| flag.load(Ordering::Acquire)) {
        return Err(AtomicMoveError::Cancelled);
    }
    if Path::new(name).file_name() != Some(name) {
        return Err(AtomicMoveError::UnsafePath);
    }
    let source_parent =
        VerifiedDirectory::open_existing(source.parent().ok_or(AtomicMoveError::UnsafePath)?)
            .map_err(super::atomic_move::map_directory_error)?;
    if source_parent.identity() != parent.identity() {
        return Err(AtomicMoveError::TargetParentIdentityChanged);
    }
    #[cfg(windows)]
    {
        super::copy_commit::publish_image_copy(parent, name, png, cancel, source_current)
    }
    #[cfg(target_os = "macos")]
    {
        crate::platform::macos::copy::publish_image_copy(
            source,
            parent,
            name,
            png,
            cancel,
            source_current,
        )
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (png, source_current);
        Err(AtomicMoveError::UnsupportedPlatformLinux)
    }
}

#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn write_verified_png(
    handle: &mut std::fs::File,
    path: &Path,
    png: &[u8],
    cancel: Option<&AtomicBool>,
) -> Result<super::ExpectedFileIdentity, AtomicMoveError> {
    #[cfg(target_os = "macos")]
    use super::atomic_move::map_identity_error;
    #[cfg(windows)]
    use super::copy_commit::map_identity_error;
    use std::io::Write;

    let mut hash = blake3::Hasher::new();
    hash.update(b"file\0");
    hash.update(&(png.len() as u64).to_le_bytes());
    for chunk in png.chunks(1024 * 1024) {
        if cancel.is_some_and(|flag| flag.load(Ordering::Acquire)) {
            return Err(AtomicMoveError::Cancelled);
        }
        handle
            .write_all(chunk)
            .map_err(|_| AtomicMoveError::CopyVerificationFailed)?;
        hash.update(chunk);
    }
    handle
        .sync_all()
        .map_err(|_| AtomicMoveError::CopyVerificationFailed)?;
    let identity = super::identity::capture_identity_from_handle(handle, path, cancel)
        .map_err(map_identity_error)?;
    if identity.size != png.len() as u64
        || identity.full_hash.as_deref() != Some(hash.finalize().to_hex().as_str())
    {
        return Err(AtomicMoveError::CopyVerificationFailed);
    }
    Ok(identity)
}

#[cfg(all(test, any(windows, target_os = "macos")))]
mod tests {
    use super::*;
    use std::fs;

    #[cfg(windows)]
    #[test]
    fn image_copy_protects_verified_output_until_publication() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(".tmp-tests")
            .join(format!("image-writer-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let source = root.join("source.png");
        fs::write(&source, b"original").unwrap();
        let parent = VerifiedDirectory::open_existing(&root).unwrap();
        let mut write_error = None;
        let result = publish_image_copy(
            &source,
            &parent,
            OsStr::new("result.png"),
            b"encoded",
            None,
            || {
                let stage = fs::read_dir(&root)
                    .unwrap()
                    .map(Result::unwrap)
                    .find(|entry| {
                        entry
                            .file_name()
                            .to_string_lossy()
                            .starts_with(".fylura-stage-")
                    })
                    .unwrap();
                write_error = fs::write(stage.path(), b"changed").err();
                true
            },
        );
        drop(parent);
        let output = fs::read(root.join("result.png")).unwrap();
        assert_eq!(fs::read(&source).unwrap(), b"original");
        fs::remove_dir_all(root).unwrap();
        result.unwrap();
        assert_eq!(write_error.unwrap().raw_os_error(), Some(32));
        assert_eq!(output, b"encoded");
    }

    #[test]
    fn image_copy_checks_cancellation_source_and_target_at_publication() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(".tmp-tests")
            .join(format!("image-copy-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let source = root.join("source.png");
        fs::write(&source, b"original").unwrap();
        let name = OsStr::new("copy.png");
        let target = root.join(name);
        let parent = VerifiedDirectory::open_existing(&root).unwrap();
        let cancel = AtomicBool::new(false);
        let publish = |current: &dyn Fn() -> bool| {
            publish_image_copy(&source, &parent, name, b"encoded", Some(&cancel), current)
        };
        assert!(matches!(
            publish(&|| false),
            Err(AtomicMoveError::SourceChanged)
        ));
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        let cancelled = publish(&|| {
            cancel.store(true, Ordering::Release);
            true
        });
        assert!(matches!(cancelled, Err(AtomicMoveError::Cancelled)));
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        cancel.store(false, Ordering::Release);
        let conflict = publish(&|| {
            fs::write(&target, b"competing writer").unwrap();
            true
        });
        assert!(matches!(conflict, Err(AtomicMoveError::TargetExists)));
        assert_eq!(fs::read(&source).unwrap(), b"original");
        assert_eq!(fs::read(&target).unwrap(), b"competing writer");
        assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
        drop(parent);
        fs::remove_dir_all(root).unwrap();
    }
}
