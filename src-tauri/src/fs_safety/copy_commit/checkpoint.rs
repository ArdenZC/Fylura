use super::*;
use crate::fs_safety::{FileOperationEvent, PhaseObserver};
use std::{
    io::{Seek, SeekFrom},
    os::windows::io::AsRawHandle,
    sync::{Arc, OnceLock},
};
use windows_sys::Win32::Storage::FileSystem::{
    GetFileInformationByHandle, GetVolumeInformationByHandleW, BY_HANDLE_FILE_INFORMATION,
};

const STRIDE: u64 = 64 * 1024 * 1024;
#[cfg(test)]
thread_local! {pub(crate) static QA_STRIDE:std::cell::Cell<u64>=const{std::cell::Cell::new(STRIDE)};}
fn stride() -> u64 {
    #[cfg(test)]
    {
        QA_STRIDE.get()
    }
    #[cfg(not(test))]
    {
        STRIDE
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Session {
    name: String,
    parent_volume: String,
    parent_id: String,
    volume: String,
    id: String,
    size: u64,
    pub(super) offset: u64,
    digest: String,
}

pub(crate) fn matches_parent(parent: &VerifiedDirectory, proof: Option<&str>) -> bool {
    proof
        .and_then(|v| v.strip_prefix("copy-range-v1:"))
        .and_then(|v| serde_json::from_str::<Session>(v).ok())
        .is_some_and(|s| {
            s.parent_id == parent.identity().file_id
                && s.parent_volume == parent.identity().volume_id
        })
}

fn supported(file: &File) -> bool {
    let mut kind = [0u16; 32];
    let mut info = unsafe { std::mem::zeroed::<BY_HANDLE_FILE_INFORMATION>() };
    let ok = unsafe {
        GetFileInformationByHandle(file.as_raw_handle(), &mut info) != 0
            && GetVolumeInformationByHandleW(
                file.as_raw_handle(),
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                kind.as_mut_ptr(),
                kind.len() as u32,
            ) != 0
    };
    ok && info.nNumberOfLinks == 1 && kind.starts_with(&[78, 84, 70, 83, 0])
}

pub(super) fn open<'a>(
    parent: &'a VerifiedDirectory,
    target: &std::ffi::OsStr,
    source: &identity::ExpectedFileIdentity,
    observer: &mut Option<&mut PhaseObserver<'_>>,
) -> Result<(StagingFile<'a>, Option<Session>), AtomicMoveError> {
    let response = Arc::new(OnceLock::new());
    if source.size > stride() {
        if let Some(observer) = observer.as_deref_mut() {
            observer(FileOperationEvent::CopySession(response.clone()))?;
        }
    }
    let Some(resume) = response.get() else {
        // Copy verifies the source stream and may skip a second full read of
        // the stage. Keep the writer exclusive through handle publication.
        return Ok((StagingFile::protected(parent, target)?, None));
    };
    let directory = parent.identity();
    if let Some(encoded) = resume {
        let invalid = || AtomicMoveError::StagingIdentityChanged;
        let session: Session =
            serde_json::from_str(encoded.strip_prefix("copy-range-v1:").ok_or_else(invalid)?)
                .map_err(|_| invalid())?;
        let suffix = session
            .name
            .strip_prefix(".fylura-stage-")
            .ok_or_else(invalid)?;
        let uuid = uuid::Uuid::parse_str(suffix).map_err(|_| invalid())?;
        if uuid.to_string() != suffix
            || session.parent_volume != directory.volume_id
            || session.parent_id != directory.file_id
            || session.size != source.size
            || session.offset == 0
            || session.offset >= session.size
        {
            return Err(invalid());
        }
        let name = OsString::from(&session.name);
        parent.ensure_unchanged().map_err(map_directory_error)?;
        let handle = staging_handle(parent, &name, true, true).map_err(AtomicMoveError::Io)?;
        let path = parent.path().join(&name);
        let info = windows_handle_entry_info(&handle)?;
        if info.unsupported_reparse
            || info.is_directory
            || info.identity.file_id != session.id
            || info.identity.volume_id != session.volume
            || !supported(&handle)
        {
            return Err(invalid());
        }
        ensure_windows_no_named_streams(&path)?;
        let size = handle.metadata().map_err(AtomicMoveError::Io)?.len();
        if size < session.offset
            || size > session.size
            || size - session.offset > STRIDE + COPY_BUFFER_SIZE as u64
        {
            return Err(invalid());
        }
        return Ok((
            StagingFile {
                parent,
                name,
                path,
                handle,
                verified_identity: None,
                committed: false,
                retained: true,
            },
            Some(session),
        ));
    }
    let file = StagingFile::protected(parent, target)?;
    if !supported(&file.handle) {
        return Ok((file, None));
    }
    let info = windows_handle_entry_info(&file.handle)?;
    let session = Session {
        name: file.name.to_string_lossy().into_owned(),
        parent_volume: directory.volume_id.clone(),
        parent_id: directory.file_id.clone(),
        volume: info.identity.volume_id,
        id: info.identity.file_id,
        size: source.size,
        offset: 0,
        digest: String::new(),
    };
    Ok((file, Some(session)))
}

impl Session {
    pub(super) fn recheck(
        &self,
        reader: &mut File,
        writer: &mut File,
        hasher: &mut blake3::Hasher,
        cancel: Option<&AtomicBool>,
    ) -> Result<u64, AtomicMoveError> {
        if self.offset == 0 {
            return Ok(0);
        }
        // The persisted digest covers [0, offset). A crash can leave a later
        // unsynced tail. Validate that tail against the current source too,
        // but never count it as durable or skip writing it.
        let len = writer.metadata().map_err(AtomicMoveError::Io)?.len();
        let mut scratch = vec![0; COPY_BUFFER_SIZE];
        let mut source = vec![0; COPY_BUFFER_SIZE];
        let mut pos = 0;
        while pos < len {
            if is_cancelled(cancel) {
                return Err(AtomicMoveError::Cancelled);
            }
            let end = if pos < self.offset { self.offset } else { len };
            let n = (end - pos).min(scratch.len() as u64) as usize;
            writer
                .read_exact(&mut scratch[..n])
                .map_err(AtomicMoveError::Io)?;
            reader
                .read_exact(&mut source[..n])
                .map_err(AtomicMoveError::Io)?;
            if scratch[..n] != source[..n] {
                return Err(AtomicMoveError::StagingIdentityChanged);
            }
            if pos < self.offset {
                hasher.update(&scratch[..n]);
            }
            pos += n as u64;
        }
        if hasher.finalize().to_hex().as_str() != self.digest {
            return Err(AtomicMoveError::StagingIdentityChanged);
        }
        writer
            .seek(SeekFrom::Start(self.offset))
            .map_err(AtomicMoveError::Io)?;
        reader
            .seek(SeekFrom::Start(self.offset))
            .map_err(AtomicMoveError::Io)?;
        Ok(self.offset)
    }

    pub(super) fn record(
        &mut self,
        writer: &File,
        written: u64,
        hasher: &blake3::Hasher,
        observer: &mut Option<&mut PhaseObserver<'_>>,
        retained: &mut bool,
    ) -> Result<(), AtomicMoveError> {
        if written >= self.size || written - self.offset < stride() {
            return Ok(());
        }
        crate::file_ops::measure_native_qa_copy_phase("checkpoint_sync", || writer.sync_all())
            .map_err(AtomicMoveError::Io)?;
        self.offset = written;
        self.digest = hasher.finalize().to_hex().to_string();
        let json = serde_json::to_string(self).map_err(|_| AtomicMoveError::UnsafePath)?;
        crate::file_ops::measure_native_qa_copy_phase("checkpoint_journal", || {
            observer.as_deref_mut().ok_or(AtomicMoveError::UnsafePath)?(
                FileOperationEvent::DurableRange(format!("copy-range-v1:{json}")),
            )
        })?;
        *retained = true;
        Ok(())
    }
}
