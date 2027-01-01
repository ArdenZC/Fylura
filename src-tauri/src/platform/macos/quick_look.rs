//! Safe Quick Look thumbnail adapter.
//!
//! The current objc2 bundle does not ship generated QuickLookThumbnailing
//! bindings. Until that bridge is available, /usr/bin/qlmanage is kept
//! behind this one adapter. It is used only after the same byte-read and
//! package gates as Content/Dedupe/Analysis, writes into a bounded cache, and
//! can be cancelled before the helper completes. QLPreviewPanel remains
//! deliberately deferred because it needs a stable AppKit view lifetime.

use std::collections::HashMap;
#[cfg(target_os = "macos")]
use std::ffi::OsStr;
#[cfg(target_os = "macos")]
use std::ffi::{CString, OsString};
use std::fs;
#[cfg(target_os = "macos")]
use std::fs::File;
#[cfg(target_os = "macos")]
use std::io::{Read, Seek, SeekFrom, Write};
#[cfg(target_os = "macos")]
use std::os::unix::ffi::OsStrExt;
#[cfg(target_os = "macos")]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::thread::{self, JoinHandle};
#[cfg(target_os = "macos")]
use std::time::{Duration, Instant};

#[cfg(target_os = "macos")]
const QLMANAGE_PATH: &str = "/usr/bin/qlmanage";
const DEFAULT_MAX_ENTRIES: usize = 128;
const DEFAULT_MAX_BYTES: u64 = 64 * 1024 * 1024;
#[cfg(target_os = "macos")]
const MAX_THUMBNAIL_SIZE: u32 = 2048;
#[cfg(target_os = "macos")]
const HELPER_TIMEOUT: Duration = Duration::from_secs(8);
#[cfg(target_os = "macos")]
const QUICK_LOOK_STAGE_HEADROOM_BYTES: u64 = 64 * 1024 * 1024;
#[cfg(any(test, target_os = "macos"))]
mod stage_policy;
#[cfg(target_os = "macos")]
mod staging;
#[cfg(target_os = "macos")]
use staging::{cleanup_stale_pending_at, Stage};
#[cfg(not(target_os = "macos"))]
type Stage = ();

pub const MAX_QUICK_LOOK_STAGE_BYTES: u64 = 256 * 1024 * 1024;
pub const QUICK_LOOK_SOURCE_TOO_LARGE: &str = "macos_quick_look_source_too_large";
pub const QUICK_LOOK_INSUFFICIENT_SPACE: &str = "macos_quick_look_insufficient_space";
pub const QUICK_LOOK_THUMBNAIL_CANCELLED: &str = "macos_quick_look_thumbnail_cancelled";
pub const QUICK_LOOK_THUMBNAIL_TIMEOUT: &str = "macos_quick_look_thumbnail_timeout";
pub const QUICK_LOOK_SOURCE_IDENTITY_CHANGED: &str = "macos_quick_look_source_identity_changed";
pub const QUICK_LOOK_PENDING_CLEANUP_FAILED: &str = "macos_quick_look_pending_cleanup_failed";

pub const PREVIEW_AVAILABLE: bool = false;

#[cfg(target_os = "macos")]
struct PreviewSourceSnapshot {
    handle: File,
    name: OsString,
    identity: crate::fs_safety::ExpectedFileIdentity,
}

#[cfg(target_os = "macos")]
fn open_preview_source(path: &Path) -> Result<PreviewSourceSnapshot, String> {
    let name = path
        .file_name()
        .filter(|name| !name.is_empty())
        .ok_or_else(|| "macos_quick_look_source_name_missing".to_string())?
        .to_os_string();
    let handle = crate::platform::macos::file_semantics::open_content_read(path)
        .map_err(|reason| format!("macos_quick_look_content_blocked:{reason}"))?;
    let metadata = handle
        .metadata()
        .map_err(|_| "macos_quick_look_source_identity_failed:metadata".to_string())?;
    validate_stage_budget(metadata.len())?;
    let identity = crate::fs_safety::capture_identity_from_handle(&handle, path, None)
        .map_err(|error| format!("macos_quick_look_source_identity_failed:{error}"))?;
    ensure_preview_path_binding(&handle, path)?;
    Ok(PreviewSourceSnapshot {
        handle,
        name,
        identity,
    })
}

#[cfg(target_os = "macos")]
fn ensure_preview_path_binding(handle: &File, path: &Path) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;

    let path_metadata =
        fs::symlink_metadata(path).map_err(|_| QUICK_LOOK_SOURCE_IDENTITY_CHANGED.to_string())?;
    let handle_metadata = handle
        .metadata()
        .map_err(|_| QUICK_LOOK_SOURCE_IDENTITY_CHANGED.to_string())?;
    if path_metadata.file_type().is_symlink()
        || !path_metadata.is_file()
        || !handle_metadata.is_file()
        || path_metadata.dev() != handle_metadata.dev()
        || path_metadata.ino() != handle_metadata.ino()
        || path_metadata.len() != handle_metadata.len()
    {
        return Err(QUICK_LOOK_SOURCE_IDENTITY_CHANGED.to_string());
    }
    Ok(())
}

pub fn thumbnail_available() -> bool {
    #[cfg(target_os = "macos")]
    {
        Path::new(QLMANAGE_PATH).is_file()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

#[derive(Clone)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub struct MacThumbnailService {
    cache_dir: Arc<PathBuf>,
    max_entries: usize,
    max_bytes: u64,
    active: Arc<Mutex<HashMap<String, ActiveThumbnailRequest>>>,
}

#[derive(Clone)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
struct ActiveThumbnailRequest {
    cache_key: String,
    cancel: Arc<AtomicBool>,
}

impl MacThumbnailService {
    pub fn new(cache_dir: PathBuf) -> Self {
        let service = Self {
            cache_dir: Arc::new(cache_dir),
            max_entries: DEFAULT_MAX_ENTRIES,
            max_bytes: DEFAULT_MAX_BYTES,
            active: Arc::new(Mutex::new(HashMap::new())),
        };
        initialize_cache_namespace(&service.cache_dir);
        service
    }

    pub fn with_limits(cache_dir: PathBuf, max_entries: usize, max_bytes: u64) -> Self {
        let service = Self {
            cache_dir: Arc::new(cache_dir),
            max_entries: max_entries.max(1),
            max_bytes: max_bytes.max(1),
            active: Arc::new(Mutex::new(HashMap::new())),
        };
        initialize_cache_namespace(&service.cache_dir);
        service
    }

    pub fn request(
        &self,
        path: &Path,
        size: u32,
        request_id: &str,
    ) -> Result<MacThumbnailJob, String> {
        self.request_internal(path, size, request_id, None, None, None, None)
    }

    /// Generate from bytes that have already crossed the W1-07 thumbnail read
    /// gate.  The service owns the private staging path and removes it after
    /// the native job finishes; callers never authorize a source with this
    /// path.  This is intentionally crate-private so W1-10 cannot expose a
    /// renderer-facing path API by accident.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    #[expect(
        clippy::too_many_arguments,
        reason = "gated adapter keeps source, cache, cancellation, and deadline explicit"
    )]
    pub(crate) fn request_gated_bytes(
        &self,
        source_name: &str,
        bytes: &[u8],
        size: u32,
        request_id: &str,
        logical_cache_key: &str,
        is_cancelled: impl Fn() -> bool,
        deadline: std::time::Instant,
    ) -> Result<MacThumbnailJob, String> {
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (
                source_name,
                bytes,
                size,
                request_id,
                logical_cache_key,
                is_cancelled,
                deadline,
            );
            Err("macos_quick_look_thumbnail_unavailable".to_string())
        }

        #[cfg(target_os = "macos")]
        {
            self.request_gated_bytes_with_helper(
                source_name,
                bytes,
                size,
                request_id,
                logical_cache_key,
                Path::new(QLMANAGE_PATH),
                &is_cancelled,
                deadline,
            )
        }
    }

    #[cfg(target_os = "macos")]
    #[expect(
        clippy::too_many_arguments,
        reason = "gated adapter keeps source, cache, helper, cancellation, and deadline explicit"
    )]
    fn request_gated_bytes_with_helper(
        &self,
        source_name: &str,
        bytes: &[u8],
        size: u32,
        request_id: &str,
        logical_cache_key: &str,
        helper_path: &Path,
        is_cancelled: &dyn Fn() -> bool,
        deadline: Instant,
    ) -> Result<MacThumbnailJob, String> {
        if !helper_path.is_file() {
            return Err("macos_quick_look_thumbnail_unavailable".to_string());
        }
        check_gated_state(is_cancelled, Some(deadline))?;
        if logical_cache_key.is_empty()
            || logical_cache_key.len() > 128
            || !logical_cache_key
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        {
            return Err("macos_quick_look_cache_key_invalid".to_string());
        }
        let safe_name = Path::new(source_name)
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| *name == source_name)
            .ok_or_else(|| "macos_quick_look_source_name_invalid".to_string())?;
        validate_stage_budget(bytes.len() as u64)?;
        ensure_cache_dir(&self.cache_dir)?;
        ensure_staging_space(&self.cache_dir, bytes.len() as u64)?;

        let mut stage = Stage::create(
            &self.cache_dir,
            OsStr::new(safe_name),
            bytes.len() as u64,
            true,
        )?;
        write_gated_stage(&mut stage.source, bytes, is_cancelled, Some(deadline))?;
        stage.verify_for_helper()?;
        self.request_internal(
            &stage.source_path(),
            size,
            request_id,
            Some(logical_cache_key.to_string()),
            Some(stage),
            Some(helper_path),
            Some(deadline),
        )
    }

    #[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
    #[expect(
        clippy::too_many_arguments,
        reason = "native adapter keeps source, cache, helper, and deadline explicit"
    )]
    fn request_internal(
        &self,
        path: &Path,
        size: u32,
        request_id: &str,
        logical_cache_key: Option<String>,
        stage: Option<Stage>,
        helper_path: Option<&Path>,
        deadline: Option<std::time::Instant>,
    ) -> Result<MacThumbnailJob, String> {
        if !path.is_absolute() {
            return Err("macos_quick_look_path_must_be_absolute".to_string());
        }
        if request_id.is_empty() || request_id.len() > 128 {
            return Err("macos_quick_look_request_id_invalid".to_string());
        }

        #[cfg(not(target_os = "macos"))]
        let _ = size;

        #[cfg(not(target_os = "macos"))]
        return Err("macos_quick_look_thumbnail_unavailable".to_string());

        #[cfg(target_os = "macos")]
        {
            let helper_path = helper_path
                .unwrap_or_else(|| Path::new(QLMANAGE_PATH))
                .to_path_buf();
            if !helper_path.is_file() {
                return Err("macos_quick_look_thumbnail_unavailable".to_string());
            }
            let snapshot = open_preview_source(path)?;
            let size = size.clamp(1, MAX_THUMBNAIL_SIZE);
            ensure_cache_dir(&self.cache_dir)?;
            let key =
                logical_cache_key.unwrap_or_else(|| cache_key(path, size, &snapshot.identity));
            let cache_path = self.cache_dir.join(format!("{key}.png"));
            reject_cache_symlink(&cache_path)?;
            if is_usable_cache_file(&cache_path, self.max_bytes) {
                return Ok(MacThumbnailJob::ready(cache_path));
            }
            if stage.is_none() {
                ensure_staging_space(&self.cache_dir, snapshot.identity.size)?;
            }

            let cancel = Arc::new(AtomicBool::new(false));
            let mut active = self
                .active
                .lock()
                .map_err(|_| "macos_quick_look_state_unavailable".to_string())?;
            if active.contains_key(request_id)
                || active.values().any(|request| request.cache_key == key)
            {
                return Err("macos_quick_look_thumbnail_already_requested".to_string());
            }
            active.insert(
                request_id.to_string(),
                ActiveThumbnailRequest {
                    cache_key: key.clone(),
                    cancel: Arc::clone(&cancel),
                },
            );
            drop(active);

            let cache_dir = Arc::clone(&self.cache_dir);
            let active = Arc::clone(&self.active);
            let max_entries = self.max_entries;
            let max_bytes = self.max_bytes;
            let source_path = path.to_path_buf();
            let source_handle = snapshot.handle;
            let source_name = snapshot.name;
            let source_identity = snapshot.identity;
            let worker_cancel = Arc::clone(&cancel);
            let worker_key = key.clone();
            let worker_request_id = request_id.to_string();
            let worker_helper_path = helper_path.clone();
            let worker = thread::Builder::new()
                .name("fylura-macos-quick-look".to_string())
                .spawn(move || {
                    let result = generate_thumbnail(
                        &source_handle,
                        &source_path,
                        &source_name,
                        &source_identity,
                        stage,
                        &cache_dir,
                        &worker_key,
                        size,
                        &worker_cancel,
                        max_entries,
                        max_bytes,
                        &worker_helper_path,
                        HELPER_TIMEOUT,
                        deadline,
                    );
                    if let Ok(mut active) = active.lock() {
                        active.remove(&worker_request_id);
                    }
                    result
                })
                .map_err(|error| format!("macos_quick_look_thread_start_failed: {error}"));

            match worker {
                Ok(worker) => Ok(MacThumbnailJob {
                    cancel,
                    result: Some(worker),
                }),
                Err(error) => {
                    if let Ok(mut active) = self.active.lock() {
                        active.remove(request_id);
                    }
                    Err(error)
                }
            }
        }
    }

    pub fn cancel(&self, request_id: &str) -> bool {
        self.active
            .lock()
            .ok()
            .and_then(|active| active.get(request_id).cloned())
            .map(|request| {
                request.cancel.store(true, Ordering::Release);
                true
            })
            .unwrap_or(false)
    }
}

pub struct MacThumbnailJob {
    cancel: Arc<AtomicBool>,
    result: Option<JoinHandle<Result<PathBuf, String>>>,
}

impl MacThumbnailJob {
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    fn ready(path: PathBuf) -> Self {
        let result = thread::spawn(move || Ok(path));
        Self {
            cancel: Arc::new(AtomicBool::new(false)),
            result: Some(result),
        }
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
    }

    pub fn join(mut self) -> Result<PathBuf, String> {
        self.result
            .take()
            .ok_or_else(|| "macos_quick_look_thumbnail_missing_result".to_string())?
            .join()
            .map_err(|_| "macos_quick_look_thumbnail_worker_panicked".to_string())?
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn join_until(
        self,
        is_cancelled: impl Fn() -> bool,
        deadline: Instant,
    ) -> Result<PathBuf, String> {
        let mut cancelled = false;
        let mut timed_out = false;
        loop {
            if self
                .result
                .as_ref()
                .is_some_and(|handle| handle.is_finished())
            {
                let result = self.join();
                if timed_out {
                    return Err(QUICK_LOOK_THUMBNAIL_TIMEOUT.to_string());
                }
                if cancelled {
                    return Err(QUICK_LOOK_THUMBNAIL_CANCELLED.to_string());
                }
                return result;
            }
            if is_cancelled() {
                self.cancel();
                cancelled = true;
            } else if Instant::now() >= deadline {
                self.cancel();
                timed_out = true;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for MacThumbnailJob {
    fn drop(&mut self) {
        self.cancel();
    }
}

fn initialize_cache_namespace(cache_dir: &Path) {
    #[cfg(target_os = "macos")]
    {
        if let Err(error) = ensure_cache_dir(cache_dir) {
            eprintln!("macos_quick_look_cache_namespace_init_failed:{error}");
            return;
        }
        cleanup_stale_pending_at(cache_dir, std::time::SystemTime::now());
    }
    #[cfg(not(target_os = "macos"))]
    let _ = cache_dir;
}

#[cfg(target_os = "macos")]
fn ensure_cache_dir(cache_dir: &Path) -> Result<(), String> {
    crate::fs_safety::path_guard::create_directory_chain_no_links(cache_dir)
        .map_err(|error| format!("macos_quick_look_cache_create_failed:{error}"))?;
    staging::open_cache(cache_dir)
        .and_then(|dir| dir.set_permissions(fs::Permissions::from_mode(0o700)))
        .map_err(|error| format!("macos_quick_look_cache_permissions_failed:{error}"))
}

#[cfg(all(test, target_os = "macos"))]
fn set_private_file(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::OpenOptionsExt;
    File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
        .and_then(|file| staging::make_private(&file))
        .map_err(|error| error.to_string())
}

#[cfg(target_os = "macos")]
fn validate_stage_budget(size: u64) -> Result<(), String> {
    if size > MAX_QUICK_LOOK_STAGE_BYTES {
        return Err(QUICK_LOOK_SOURCE_TOO_LARGE.to_string());
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn ensure_staging_space(cache_dir: &Path, size: u64) -> Result<(), String> {
    validate_stage_budget(size)?;
    let required = size.saturating_add(QUICK_LOOK_STAGE_HEADROOM_BYTES);
    let path_bytes = CString::new(cache_dir.as_os_str().as_bytes())
        .map_err(|_| QUICK_LOOK_INSUFFICIENT_SPACE.to_string())?;
    let mut stats = unsafe { std::mem::zeroed::<libc::statvfs>() };
    let result = unsafe { libc::statvfs(path_bytes.as_ptr(), &mut stats) };
    if result != 0 {
        return Err(QUICK_LOOK_INSUFFICIENT_SPACE.to_string());
    }
    let available = (stats.f_bavail as u64).saturating_mul(stats.f_frsize as u64);
    if available < required {
        return Err(QUICK_LOOK_INSUFFICIENT_SPACE.to_string());
    }
    Ok(())
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn reject_cache_symlink(path: &Path) -> Result<(), String> {
    if fs::symlink_metadata(path)
        .map(|metadata| metadata.file_type().is_symlink())
        .unwrap_or(false)
    {
        return Err("macos_quick_look_cache_entry_not_safe".to_string());
    }
    Ok(())
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn is_usable_cache_file(path: &Path, max_bytes: u64) -> bool {
    fs::symlink_metadata(path)
        .map(|metadata| {
            metadata.is_file()
                && !metadata.file_type().is_symlink()
                && metadata.len() <= max_bytes
                && is_private_cache_file(&metadata)
        })
        .unwrap_or(false)
}

fn is_private_cache_file(metadata: &fs::Metadata) -> bool {
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::MetadataExt;
        metadata.permissions().mode() & 0o077 == 0
            && metadata.nlink() == 1
            && metadata.uid() == unsafe { libc::geteuid() }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = metadata;
        true
    }
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn cache_key(path: &Path, size: u32, identity: &crate::fs_safety::ExpectedFileIdentity) -> String {
    let input = format!(
        "{}:{size}:{}:{}:{}:{}:{}:{}",
        path.to_string_lossy(),
        identity.platform_volume_id.as_deref().unwrap_or_default(),
        identity.platform_file_id.as_deref().unwrap_or_default(),
        identity.modified_ns.unwrap_or_default(),
        identity.size,
        identity.sample_hash.as_deref().unwrap_or_default(),
        identity.full_hash.as_deref().unwrap_or_default(),
    );
    blake3::hash(input.as_bytes()).to_hex().to_string()
}

#[cfg(target_os = "macos")]
fn write_gated_stage(
    staged: &mut File,
    bytes: &[u8],
    is_cancelled: &dyn Fn() -> bool,
    deadline: Option<Instant>,
) -> Result<(), String> {
    let mut offset = 0;
    while offset < bytes.len() {
        check_gated_state(is_cancelled, deadline)?;
        let end = (offset + 1024 * 1024).min(bytes.len());
        staged
            .write_all(&bytes[offset..end])
            .map_err(|error| format!("macos_quick_look_gated_stage_write_failed:{error}"))?;
        offset = end;
    }
    check_gated_state(is_cancelled, deadline)?;
    staged
        .sync_all()
        .map_err(|error| format!("macos_quick_look_gated_stage_sync_failed:{error}"))?;
    check_gated_state(is_cancelled, deadline)
}

#[cfg(target_os = "macos")]
fn check_gated_state(
    is_cancelled: &dyn Fn() -> bool,
    deadline: Option<Instant>,
) -> Result<(), String> {
    if is_cancelled() {
        return Err(QUICK_LOOK_THUMBNAIL_CANCELLED.to_string());
    }
    if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
        return Err(QUICK_LOOK_THUMBNAIL_TIMEOUT.to_string());
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn check_native_state(cancel: &AtomicBool, deadline: Option<Instant>) -> Result<(), String> {
    if cancel.load(Ordering::Acquire) {
        return Err(QUICK_LOOK_THUMBNAIL_CANCELLED.to_string());
    }
    if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
        return Err(QUICK_LOOK_THUMBNAIL_TIMEOUT.to_string());
    }
    Ok(())
}

#[cfg(target_os = "macos")]
#[expect(
    clippy::too_many_arguments,
    reason = "thumbnail helper keeps source identity, cache, cancellation, and bounds explicit"
)]
fn generate_thumbnail(
    source_handle: &File,
    source_path: &Path,
    source_name: &OsStr,
    expected_identity: &crate::fs_safety::ExpectedFileIdentity,
    stage: Option<Stage>,
    cache_dir: &Path,
    key: &str,
    size: u32,
    cancel: &AtomicBool,
    max_entries: usize,
    max_bytes: u64,
    helper_path: &Path,
    helper_timeout: Duration,
    deadline: Option<Instant>,
) -> Result<PathBuf, String> {
    use std::process::{Command, Stdio};
    use std::time::Instant;

    let size_arg = size.to_string();
    check_native_state(cancel, deadline)?;
    let stage = if let Some(stage) = stage {
        // The caller already wrote bytes obtained through the thumbnail read gate.
        // Keep the original locked stage instead of making another source copy.
        revalidate_preview_source(source_handle, source_path, expected_identity)?;
        stage
    } else {
        ensure_staging_space(cache_dir, expected_identity.size)?;
        let mut stage = Stage::create(cache_dir, source_name, expected_identity.size, false)?;
        copy_preview_source(
            source_handle,
            source_path,
            &mut stage.source,
            expected_identity,
            cancel,
            deadline,
        )?;
        stage
    };
    let output_dir = stage.output_path();
    let staged_source = stage.source_path();
    stage.verify_for_helper()?;
    check_native_state(cancel, deadline)?;
    let mut child = Command::new(helper_path)
        .args(["-t", "-s"])
        .arg(size_arg)
        .arg("-o")
        .arg(&output_dir)
        .arg(&staged_source)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("macos_quick_look_helper_start_failed:{error}"))?;
    let started = Instant::now();
    let helper_deadline = deadline
        .unwrap_or_else(|| started + helper_timeout)
        .min(started + helper_timeout);
    let status = loop {
        if cancel.load(Ordering::Acquire) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(QUICK_LOOK_THUMBNAIL_CANCELLED.to_string());
        }
        if Instant::now() >= helper_deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(QUICK_LOOK_THUMBNAIL_TIMEOUT.to_string());
        }
        if let Some(status) = child
            .try_wait()
            .map_err(|error| format!("macos_quick_look_helper_wait_failed:{error}"))?
        {
            break status;
        }
        thread::sleep(Duration::from_millis(25));
    };
    if !status.success() {
        return Err("macos_quick_look_thumbnail_failed".to_string());
    }
    check_native_state(cancel, deadline)?;

    stage.verify_for_helper()?;
    let generated = stage
        .bind_thumbnail(max_bytes)
        .map_err(|error| format!("macos_quick_look_thumbnail_output_failed:{error}"))?;
    check_native_state(cancel, deadline)?;
    let cache_name = format!("{key}.png");
    let cache_path = cache_dir.join(&cache_name);
    stage
        .publish_thumbnail(&generated, OsStr::new(&cache_name))
        .map_err(|error| format!("macos_quick_look_thumbnail_cache_commit_failed:{error}"))?;
    trim_cache(cache_dir, max_entries, max_bytes, &cache_path);
    Ok(cache_path)
}

#[cfg(target_os = "macos")]
fn copy_preview_source(
    source_handle: &File,
    source_path: &Path,
    staged: &mut File,
    expected_identity: &crate::fs_safety::ExpectedFileIdentity,
    cancel: &AtomicBool,
    deadline: Option<Instant>,
) -> Result<(), String> {
    check_native_state(cancel, deadline)?;
    validate_stage_budget(expected_identity.size)?;
    ensure_preview_path_binding(source_handle, source_path)?;
    let mut source = source_handle
        .try_clone()
        .map_err(|error| format!("macos_quick_look_source_clone_failed:{error}"))?;
    source
        .seek(SeekFrom::Start(0))
        .map_err(|error| format!("macos_quick_look_source_seek_failed:{error}"))?;
    let mut buffer = [0_u8; 1024 * 1024];
    let mut bytes_written = 0_u64;
    loop {
        check_native_state(cancel, deadline)?;
        let read = source
            .read(&mut buffer)
            .map_err(|error| format!("macos_quick_look_source_read_failed:{error}"))?;
        if read == 0 {
            break;
        }
        bytes_written = bytes_written.saturating_add(read as u64);
        if bytes_written > MAX_QUICK_LOOK_STAGE_BYTES {
            return Err(QUICK_LOOK_SOURCE_TOO_LARGE.to_string());
        }
        if bytes_written > expected_identity.size {
            return Err(QUICK_LOOK_SOURCE_IDENTITY_CHANGED.to_string());
        }
        staged
            .write_all(&buffer[..read])
            .map_err(|error| format!("macos_quick_look_source_stage_write_failed:{error}"))?;
    }
    staged
        .sync_all()
        .map_err(|error| format!("macos_quick_look_source_stage_sync_failed:{error}"))?;
    check_native_state(cancel, deadline)?;

    revalidate_preview_source(source_handle, source_path, expected_identity)
}

#[cfg(target_os = "macos")]
fn revalidate_preview_source(
    source_handle: &File,
    source_path: &Path,
    expected_identity: &crate::fs_safety::ExpectedFileIdentity,
) -> Result<(), String> {
    let actual = crate::fs_safety::capture_identity_from_handle(source_handle, source_path, None)
        .map_err(|error| format!("macos_quick_look_source_identity_failed:{error}"))?;
    if !crate::fs_safety::identity_matches(expected_identity, &actual) {
        return Err(QUICK_LOOK_SOURCE_IDENTITY_CHANGED.to_string());
    }
    ensure_preview_path_binding(source_handle, source_path)
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn trim_cache(cache_dir: &Path, max_entries: usize, max_bytes: u64, keep: &Path) {
    let mut entries = fs::read_dir(cache_dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            let metadata = fs::symlink_metadata(&path).ok()?;
            if path.extension().is_none_or(|ext| ext != "png")
                || !metadata.is_file()
                || metadata.file_type().is_symlink()
                || !is_private_cache_file(&metadata)
                || path == keep
            {
                return None;
            }
            Some((path, metadata.len(), metadata.modified().ok()))
        })
        .collect::<Vec<_>>();
    entries.sort_by(
        |(left_path, _, left_modified), (right_path, _, right_modified)| {
            right_modified
                .cmp(left_modified)
                .then_with(|| left_path.cmp(right_path))
        },
    );
    let mut total = fs::symlink_metadata(keep)
        .map(|metadata| metadata.len())
        .unwrap_or(0);
    let mut count = 1usize;
    for (path, size, _) in entries {
        if count < max_entries && total.saturating_add(size) <= max_bytes {
            total = total.saturating_add(size);
            count += 1;
        } else {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    #[cfg(not(target_os = "macos"))]
    use super::thumbnail_available;
    use super::{cache_key, trim_cache};
    #[cfg(target_os = "macos")]
    use super::{
        cleanup_stale_pending_at, copy_preview_source, ensure_cache_dir,
        ensure_preview_path_binding, generate_thumbnail, is_usable_cache_file, set_private_file,
        stage_policy::STALE_PENDING_AGE, MacThumbnailService, Stage, MAX_QUICK_LOOK_STAGE_BYTES,
        QUICK_LOOK_SOURCE_TOO_LARGE, QUICK_LOOK_THUMBNAIL_CANCELLED, QUICK_LOOK_THUMBNAIL_TIMEOUT,
    };
    use crate::fs_safety::ExpectedFileIdentity;
    #[cfg(target_os = "macos")]
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    #[cfg(target_os = "macos")]
    use std::time::Instant;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    #[test]
    fn thumbnail_availability_is_false_outside_native_macos() {
        #[cfg(not(target_os = "macos"))]
        assert!(!thumbnail_available());
    }

    #[test]
    fn cache_key_is_stable_and_path_specific() {
        let identity_a = ExpectedFileIdentity {
            size: 1,
            modified_ns: Some(2),
            platform_volume_id: Some("volume".to_string()),
            platform_file_id: Some("file-a".to_string()),
            sample_hash: Some("sample-a".to_string()),
            full_hash: Some("full-a".to_string()),
        };
        let identity_b = ExpectedFileIdentity {
            platform_file_id: Some("file-b".to_string()),
            ..identity_a.clone()
        };
        assert_eq!(
            cache_key(std::path::Path::new("/tmp/a.txt"), 256, &identity_a),
            cache_key(std::path::Path::new("/tmp/a.txt"), 256, &identity_a)
        );
        assert_ne!(
            cache_key(std::path::Path::new("/tmp/a.txt"), 256, &identity_a),
            cache_key(std::path::Path::new("/tmp/b.txt"), 256, &identity_a)
        );
        assert_ne!(
            cache_key(std::path::Path::new("/tmp/a.txt"), 256, &identity_a),
            cache_key(std::path::Path::new("/tmp/a.txt"), 256, &identity_b)
        );
    }

    #[test]
    fn cache_trim_uses_path_order_for_entries_with_equal_modification_times() {
        let root = test_root("trim-equal-mtime");
        let modified = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let keep = write_cache_entry(&root, "keep.png", b"k", modified);
        let first = write_cache_entry(&root, "a.png", b"a", modified);
        let second = write_cache_entry(&root, "b.png", b"b", modified);

        trim_cache(&root, 2, 10, &keep);

        assert!(keep.exists());
        assert!(first.exists());
        assert!(!second.exists());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn cache_trim_keeps_the_newest_entries_within_the_byte_limit() {
        let root = test_root("trim-byte-limit");
        let keep = write_cache_entry(&root, "keep.png", b"kk", UNIX_EPOCH);
        let old = write_cache_entry(&root, "old.png", b"oo", UNIX_EPOCH + Duration::from_secs(1));
        let newest = write_cache_entry(
            &root,
            "newest.png",
            b"nnn",
            UNIX_EPOCH + Duration::from_secs(2),
        );

        trim_cache(&root, 10, 5, &keep);

        assert!(keep.exists());
        assert!(newest.exists());
        assert!(!old.exists());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn cache_trim_enforces_the_entry_limit_by_removing_the_oldest_entries() {
        let root = test_root("trim-entry-limit");
        let keep = write_cache_entry(&root, "keep.png", b"k", UNIX_EPOCH);
        let oldest = write_cache_entry(
            &root,
            "oldest.png",
            b"a",
            UNIX_EPOCH + Duration::from_secs(1),
        );
        let middle = write_cache_entry(
            &root,
            "middle.png",
            b"b",
            UNIX_EPOCH + Duration::from_secs(2),
        );
        let newest = write_cache_entry(
            &root,
            "newest.png",
            b"c",
            UNIX_EPOCH + Duration::from_secs(3),
        );

        trim_cache(&root, 3, 10, &keep);

        assert!(keep.exists());
        assert!(!oldest.exists());
        assert!(middle.exists());
        assert!(newest.exists());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn cache_trim_preserves_the_keep_file_even_when_it_exceeds_limits() {
        let root = test_root("trim-keep-over-limit");
        let keep = write_cache_entry(&root, "keep.png", b"larger-than-limit", UNIX_EPOCH);
        let unrelated = write_cache_entry(&root, ".gated-foreign", b"x", UNIX_EPOCH);
        let other = write_cache_entry(
            &root,
            "other.png",
            b"x",
            UNIX_EPOCH + Duration::from_secs(1),
        );

        trim_cache(&root, 1, 1, &keep);

        assert!(keep.exists());
        assert!(!other.exists());
        assert!(unrelated.exists());
        let _ = std::fs::remove_dir_all(root);
    }

    fn write_cache_entry(
        root: &Path,
        name: &str,
        contents: &[u8],
        modified: SystemTime,
    ) -> PathBuf {
        use std::fs::{FileTimes, OpenOptions};

        let path = root.join(name);
        std::fs::write(&path, contents).expect("cache entry");
        #[cfg(target_os = "macos")]
        set_private_file(&path).expect("private cache entry");
        OpenOptions::new()
            .write(true)
            .open(&path)
            .expect("open cache entry")
            .set_times(FileTimes::new().set_modified(modified))
            .expect("set cache entry modification time");
        path
    }

    #[cfg(target_os = "macos")]
    fn test_identity(size: u64) -> ExpectedFileIdentity {
        ExpectedFileIdentity {
            size,
            modified_ns: None,
            platform_volume_id: None,
            platform_file_id: None,
            sample_hash: None,
            full_hash: None,
        }
    }

    fn test_root(name: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!(
            "zen-canvas-quick-look-{name}-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&root).expect("test root");
        root
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn oversized_source_is_rejected_before_staging() {
        let root = test_root("budget");
        let source = root.join("source.txt");
        let mut staged = std::fs::File::create(root.join("empty")).expect("staging descriptor");
        std::fs::write(&source, b"small").expect("source");
        let handle = std::fs::File::open(&source).expect("open source");
        let error = copy_preview_source(
            &handle,
            &source,
            &mut staged,
            &test_identity(MAX_QUICK_LOOK_STAGE_BYTES + 1),
            &std::sync::atomic::AtomicBool::new(false),
            None,
        )
        .expect_err("oversized source must fail closed");
        assert_eq!(error, QUICK_LOOK_SOURCE_TOO_LARGE);
        assert_eq!(staged.metadata().expect("staging metadata").len(), 0);
        assert_no_staging_residue(&root);
        std::fs::remove_dir_all(root).expect("cleanup");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn pending_guard_removes_private_staging_on_drop() {
        let root = test_root("guard");
        ensure_cache_dir(&root).expect("cache");
        let guard =
            Stage::create(&root, std::ffi::OsStr::new("data.pdf"), 4, false).expect("stage");
        let staged = guard.source_path();
        assert!(staged.exists());
        drop(guard);
        assert!(!staged.parent().unwrap().exists());
        std::fs::remove_dir_all(root).expect("cleanup");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn startup_cleanup_keeps_unmarked_and_active_stages() {
        let root = test_root("stale");
        ensure_cache_dir(&root).expect("cache");
        let unrelated = root.join(format!(".pending-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&unrelated).expect("unrelated");
        let live = Stage::create(&root, std::ffi::OsStr::new("data.pdf"), 4, true).expect("stage");
        cleanup_stale_pending_at(
            &root,
            SystemTime::now() + STALE_PENDING_AGE + Duration::from_secs(1),
        );
        assert!(live.source_path().exists());
        assert!(unrelated.exists());
        drop(live);
        std::fs::remove_dir_all(root).expect("cleanup");
    }

    #[cfg(target_os = "macos")]
    fn interrupted_stage(cache: &Path, gated: bool) -> PathBuf {
        use std::{ffi::OsStr, fs, io::Write};
        let mut stage =
            Stage::create(cache, OsStr::new("sensitive.pdf"), 16, gated).expect("stage");
        stage.source.write_all(b"partial").expect("stage write");
        let path = stage.source_path();
        let original = path.parent().expect("stage root");
        let detached = cache.join("detached");
        // A name rebind prevents Drop from cleaning the original. Once the
        // descriptors close, put the intact fixture back for startup recovery.
        fs::rename(original, &detached).expect("detach");
        drop(stage);
        fs::rename(&detached, original).expect("restore fixture");
        path
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn restart_reaps_only_expired_sources_and_leaves_unknown_children() {
        use std::fs;
        let cache = test_root("restart");
        ensure_cache_dir(&cache).expect("cache");
        let gated = interrupted_stage(&cache, true);
        let pending = interrupted_stage(&cache, false);
        let extra = pending.parent().unwrap().join("unknown");
        fs::write(&extra, b"unowned").expect("extra");
        cleanup_stale_pending_at(&cache, SystemTime::now());
        assert!(gated.exists() && pending.exists());
        cleanup_stale_pending_at(
            &cache,
            SystemTime::now() + STALE_PENDING_AGE + Duration::from_secs(1),
        );
        assert!(!gated.parent().unwrap().exists());
        assert!(!pending.exists());
        assert_eq!(fs::read(extra).expect("preserved"), b"unowned");
        // Retained, unknown children cannot pin an already retired source reservation.
        let reservation = Stage::create(
            &cache,
            std::ffi::OsStr::new("data.bin"),
            MAX_QUICK_LOOK_STAGE_BYTES,
            false,
        )
        .expect("released source budget");
        assert!(Stage::create(&cache, std::ffi::OsStr::new("more.bin"), 1, true).is_err());
        drop(reservation);
        fs::remove_dir_all(cache).expect("cleanup");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn restart_rejects_replaced_hardlinked_and_symlinked_sources() {
        use std::{fs, os::unix::fs::symlink};
        let cache = test_root("restart-identity");
        ensure_cache_dir(&cache).expect("cache");
        let replaced = interrupted_stage(&cache, false);
        let linked = interrupted_stage(&cache, true);
        let redirected = interrupted_stage(&cache, false);
        fs::rename(&replaced, cache.join("original")).expect("move");
        fs::write(&replaced, b"foreign").expect("replace");
        set_private_file(&replaced).expect("private replacement");
        fs::hard_link(&linked, cache.join("second")).expect("link");
        fs::remove_file(&redirected).expect("remove fixture");
        symlink(&replaced, &redirected).expect("symlink");
        let alias = cache.join(format!(".gated-{}", uuid::Uuid::new_v4()));
        symlink(linked.parent().unwrap(), &alias).expect("stage link");
        cleanup_stale_pending_at(
            &cache,
            SystemTime::now() + STALE_PENDING_AGE + Duration::from_secs(1),
        );
        assert_eq!(fs::read(replaced).expect("replacement"), b"foreign");
        assert_eq!(fs::read(linked).expect("hardlink"), b"partial");
        assert!(redirected.is_symlink() && alias.is_symlink());
        fs::remove_dir_all(cache).expect("cleanup");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn cache_namespace_and_entries_are_private() {
        let root = test_root("permissions");
        ensure_cache_dir(&root).expect("cache dir");
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&root)
                .expect("cache metadata")
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        let entry = root.join("entry.png");
        std::fs::write(&entry, b"png").expect("cache entry");
        set_private_file(&entry).expect("cache permissions");
        assert_eq!(
            std::fs::metadata(&entry)
                .expect("entry metadata")
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        assert!(is_usable_cache_file(&entry, 16));
        std::fs::remove_dir_all(root).expect("cleanup");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn canceled_copy_cleans_pending_directory() {
        let root = test_root("cancel");
        let source = root.join("source.txt");
        ensure_cache_dir(&root).expect("cache");
        std::fs::write(&source, b"small").expect("source");
        let handle = std::fs::File::open(&source).expect("open source");
        let identity = crate::fs_safety::capture_identity_from_handle(&handle, &source, None)
            .expect("identity");
        let cancel = std::sync::atomic::AtomicBool::new(true);
        let error = generate_thumbnail(
            &handle,
            &source,
            source.file_name().expect("source name"),
            &identity,
            None,
            &root,
            "cancel-key",
            256,
            &cancel,
            4,
            1024,
            std::path::Path::new("/definitely/missing/qlmanage"),
            std::time::Duration::from_secs(1),
            None,
        )
        .expect_err("cancelled copy");
        assert_eq!(error, QUICK_LOOK_THUMBNAIL_CANCELLED);
        assert_no_staging_residue(&root);
        std::fs::remove_dir_all(root).expect("cleanup");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn helper_spawn_failure_cleans_pending_directory() {
        let root = test_root("helper-failure");
        let source = root.join("source.txt");
        ensure_cache_dir(&root).expect("cache");
        std::fs::write(&source, b"small").expect("source");
        let handle = std::fs::File::open(&source).expect("open source");
        let identity = crate::fs_safety::capture_identity_from_handle(&handle, &source, None)
            .expect("identity");
        let error = generate_thumbnail(
            &handle,
            &source,
            source.file_name().expect("source name"),
            &identity,
            None,
            &root,
            "helper-failure-key",
            256,
            &std::sync::atomic::AtomicBool::new(false),
            4,
            1024,
            std::path::Path::new("/definitely/missing/qlmanage"),
            std::time::Duration::from_secs(1),
            None,
        )
        .expect_err("helper spawn failure");
        assert!(error.starts_with("macos_quick_look_helper_start_failed:"));
        assert_no_staging_residue(&root);
        std::fs::remove_dir_all(root).expect("cleanup");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn helper_output_swap_or_occupied_cache_never_replaces_the_winner() {
        use std::{ffi::OsStr, fs};
        let root = test_root("output-binding");
        ensure_cache_dir(&root).unwrap();
        let stage = Stage::create(&root, OsStr::new("fixture.txt"), 3, true).unwrap();
        let generated = stage.output_path().join("thumbnail.png");
        let cache_name = OsStr::new("bound.png");
        let cache_path = root.join(cache_name);
        fs::write(&generated, b"png").unwrap();
        assert!(stage.bind_thumbnail(2).is_err());
        let thumbnail = stage.bind_thumbnail(3).unwrap();
        let kept = root.join("kept");
        fs::rename(&generated, &kept).unwrap();
        fs::copy(&kept, &generated).unwrap();
        assert!(stage.publish_thumbnail(&thumbnail, cache_name).is_err());
        assert_eq!(fs::read(&generated).unwrap(), b"png");
        assert!(!cache_path.exists());
        fs::remove_file(&generated).unwrap();
        fs::rename(&kept, &generated).unwrap();
        fs::write(&cache_path, b"winner").unwrap();
        assert!(stage.publish_thumbnail(&thumbnail, cache_name).is_err());
        assert_eq!(fs::read(&cache_path).unwrap(), b"winner");
        assert_eq!(fs::read(&generated).unwrap(), b"png");
        fs::remove_file(&generated).unwrap();
        drop(thumbnail);
        drop(stage);
        assert_no_staging_residue(&root);
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn helper_output_links_and_unrecognized_names_are_preserved() {
        use std::{ffi::OsStr, fs, os::unix::fs::symlink};
        let root = test_root("unsafe-output");
        ensure_cache_dir(&root).unwrap();
        let stage = Stage::create(&root, OsStr::new("fixture.txt"), 4, true).unwrap();
        let unrelated = root.join("unrelated");
        let generated = stage.output_path().join("input.txt.png");
        fs::write(&unrelated, b"foreign").unwrap();
        symlink(&unrelated, &generated).unwrap();
        assert!(stage.bind_thumbnail(32).is_err());
        fs::remove_file(&generated).unwrap();
        fs::hard_link(&unrelated, &generated).unwrap();
        assert!(stage.bind_thumbnail(32).is_err());
        fs::remove_file(&generated).unwrap();
        let unknown = stage.output_path().join("unknown.png");
        fs::write(&unknown, b"foreign").unwrap();
        assert!(stage.bind_thumbnail(32).is_err());
        drop(stage);
        assert_eq!(fs::read(&unrelated).unwrap(), b"foreign");
        assert_eq!(fs::read(&unknown).unwrap(), b"foreign");
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn successful_generation_cleans_pending_directory() {
        let root = test_root("success");
        let source = root.join("source.txt");
        let helper = root.join("qlmanage-test");
        ensure_cache_dir(&root).expect("cache");
        std::fs::write(&source, b"small").expect("source");
        std::fs::write(
            &helper,
            b"#!/bin/sh\noutput=\nwhile [ \"$#\" -gt 0 ]; do\n  if [ \"$1\" = \"-o\" ]; then output=\"$2\"; shift 2; else shift; fi\ndone\nprintf 'png' > \"$output/thumbnail.png\"\n",
        )
        .expect("helper");
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o700))
            .expect("helper permissions");
        let handle = std::fs::File::open(&source).expect("open source");
        let identity = crate::fs_safety::capture_identity_from_handle(&handle, &source, None)
            .expect("identity");
        let cache = generate_thumbnail(
            &handle,
            &source,
            source.file_name().expect("source name"),
            &identity,
            None,
            &root,
            "success-key",
            256,
            &std::sync::atomic::AtomicBool::new(false),
            4,
            1024,
            &helper,
            std::time::Duration::from_secs(1),
            None,
        )
        .expect("thumbnail");
        assert!(cache.exists());
        assert_no_staging_residue(&root);
        std::fs::remove_dir_all(root).expect("cleanup");
    }

    #[cfg(target_os = "macos")]
    fn write_gated_test_helper(path: &Path, body: &str) {
        std::fs::write(path, format!("#!/bin/sh\n{body}\n")).expect("helper");
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
            .expect("helper permissions");
    }

    #[cfg(target_os = "macos")]
    fn assert_no_staging_residue(root: &Path) {
        assert!(std::fs::read_dir(root)
            .expect("cache root")
            .filter_map(Result::ok)
            .all(|entry| {
                !entry.file_name().to_str().is_some_and(|name| {
                    name.starts_with(".gated-") || name.starts_with(".pending-")
                })
            }));
    }

    #[cfg(target_os = "macos")]
    fn gated_helper_body(action: &str) -> String {
        format!(
            r#"output=
while [ "$#" -gt 0 ]; do
  if [ "$1" = "-o" ]; then output="$2"; shift 2; else shift; fi
done
{action}"#
        )
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn gated_adapter_success_cleans_gated_residue() {
        let root = test_root("gated-success");
        let helper = root.join("helper-success");
        write_gated_test_helper(
            &helper,
            &gated_helper_body("printf 'png' > \"$output/thumbnail.png\""),
        );
        let service = MacThumbnailService::new(root.clone());
        let deadline = Instant::now() + Duration::from_secs(2);
        let job = service
            .request_gated_bytes_with_helper(
                "source.txt",
                b"gated source",
                256,
                "gated-success",
                "gated-success-key",
                &helper,
                &|| false,
                deadline,
            )
            .expect("gated request");
        let output = job.join_until(|| false, deadline).expect("gated result");
        assert!(output.exists());
        assert_no_staging_residue(&root);
        std::fs::remove_dir_all(root).expect("cleanup");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn gated_adapter_failure_cleans_gated_residue() {
        let root = test_root("gated-failure");
        let helper = root.join("helper-failure");
        write_gated_test_helper(&helper, &gated_helper_body("exit 7"));
        let service = MacThumbnailService::new(root.clone());
        let deadline = Instant::now() + Duration::from_secs(2);
        let job = service
            .request_gated_bytes_with_helper(
                "source.txt",
                b"gated source",
                256,
                "gated-failure",
                "gated-failure-key",
                &helper,
                &|| false,
                deadline,
            )
            .expect("gated request");
        let error = job
            .join_until(|| false, deadline)
            .expect_err("helper failure");
        assert_eq!(error, "macos_quick_look_thumbnail_failed");
        assert_no_staging_residue(&root);
        std::fs::remove_dir_all(root).expect("cleanup");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn gated_adapter_cancel_cleans_gated_residue() {
        let root = test_root("gated-cancel");
        let helper = root.join("helper-cancel");
        write_gated_test_helper(
            &helper,
            &gated_helper_body("sleep 2\nprintf 'png' > \"$output/thumbnail.png\""),
        );
        let service = MacThumbnailService::new(root.clone());
        let deadline = Instant::now() + Duration::from_secs(2);
        let job = service
            .request_gated_bytes_with_helper(
                "source.txt",
                b"gated source",
                256,
                "gated-cancel",
                "gated-cancel-key",
                &helper,
                &|| false,
                deadline,
            )
            .expect("gated request");
        let error = job
            .join_until(|| true, deadline)
            .expect_err("cancelled helper");
        assert_eq!(error, QUICK_LOOK_THUMBNAIL_CANCELLED);
        assert_no_staging_residue(&root);
        std::fs::remove_dir_all(root).expect("cleanup");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn gated_adapter_timeout_cleans_gated_residue() {
        let root = test_root("gated-timeout");
        let helper = root.join("helper-timeout");
        write_gated_test_helper(
            &helper,
            &gated_helper_body("sleep 2\nprintf 'png' > \"$output/thumbnail.png\""),
        );
        let service = MacThumbnailService::new(root.clone());
        let deadline = Instant::now() + Duration::from_secs(1);
        let job = service
            .request_gated_bytes_with_helper(
                "source.txt",
                b"gated source",
                256,
                "gated-timeout",
                "gated-timeout-key",
                &helper,
                &|| false,
                deadline,
            )
            .expect("gated request");
        let error = job
            .join_until(|| false, deadline)
            .expect_err("timed out helper");
        assert_eq!(error, QUICK_LOOK_THUMBNAIL_TIMEOUT);
        assert_no_staging_residue(&root);
        std::fs::remove_dir_all(root).expect("cleanup");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn preview_source_binding_rejects_path_replacement() {
        let root = std::env::temp_dir().join(format!(
            "zen-canvas-quick-look-binding-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&root).expect("fixture");
        let source = root.join("source.txt");
        let displaced = root.join("displaced.txt");
        std::fs::write(&source, b"verified source").expect("source");
        let handle = std::fs::File::open(&source).expect("open source");

        std::fs::rename(&source, &displaced).expect("displace source");
        std::fs::write(&source, b"replacement source").expect("replacement");

        assert!(ensure_preview_path_binding(&handle, &source).is_err());
        std::fs::remove_dir_all(root).expect("remove fixture");
    }
}
