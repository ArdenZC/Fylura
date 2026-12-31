use std::ffi::c_void;

use fylura_windows_preview_registration::SUPPORTED_EXTENSIONS;
use windows::{
    core::HRESULT,
    Win32::System::Com::{CoTaskMemFree, IStream, STATFLAG_DEFAULT, STATSTG, STREAM_SEEK_SET},
};

pub(crate) const MAX_CAPTURE_BYTES: usize = 512 * 1024;
const READ_CHUNK_BYTES: usize = 64 * 1024;
// Bound calls as well as bytes on the apartment thread. A broken stream
// returning one byte at a time cannot monopolize the preview host.
const MAX_CAPTURE_CALLS: usize = 32;
const S_OK: HRESULT = HRESULT(0);
const S_FALSE: HRESULT = HRESULT(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CaptureError {
    StreamCall(HRESULT),
    InvalidReadCount,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CapturedSource {
    pub(crate) bytes: Vec<u8>,
    pub(crate) complete: bool,
    pub(crate) read_calls: usize,
    pub(crate) declared_size: Option<u64>,
    /// An inert extension hint derived from the stream's display name. The
    /// full name/path is never retained or passed to deferred work.
    pub(crate) extension: Option<String>,
}

/// The capture algorithm is generic so its budget/EOF rules can be proved
/// without a real shell. The concrete IStream adapter below is the only place
/// that calls COM, and it is used synchronously by the owning apartment.
pub(crate) struct ReadOutcome {
    count: usize,
    eof: bool,
}
fn read_outcome(
    status: HRESULT,
    count: usize,
    requested: usize,
) -> Result<ReadOutcome, CaptureError> {
    if status != S_OK && status != S_FALSE {
        return Err(CaptureError::StreamCall(status));
    }
    if count > requested || (status == S_FALSE && count == requested) {
        return Err(CaptureError::InvalidReadCount);
    }
    // S_OK may accompany a short read. A positive count alone cannot
    // distinguish a fragmented provider from EOF.
    Ok(ReadOutcome {
        count,
        eof: status == S_FALSE || count == 0,
    })
}
pub(crate) trait CaptureReader {
    fn prepare(&mut self) -> Result<(), CaptureError> {
        Ok(())
    }

    fn declared_size(&mut self) -> Option<u64>;
    fn read(&mut self, destination: &mut [u8]) -> Result<ReadOutcome, CaptureError>;

    fn extension_hint(&self) -> Option<&str> {
        None
    }
}

pub(crate) fn capture<R: CaptureReader>(reader: &mut R) -> Result<CapturedSource, CaptureError> {
    reader.prepare()?;
    let declared_size = reader.declared_size();
    let target = declared_size
        .map(|size| size.min(MAX_CAPTURE_BYTES as u64) as usize)
        .unwrap_or(MAX_CAPTURE_BYTES);
    let mut bytes = Vec::with_capacity(target);
    let mut read_calls = 0;
    let mut complete = declared_size == Some(0);

    while !complete && bytes.len() < target && read_calls < MAX_CAPTURE_CALLS {
        let request = (target - bytes.len()).min(READ_CHUNK_BYTES);
        let start = bytes.len();
        bytes.resize(start + request, 0);
        let read = match reader.read(&mut bytes[start..]) {
            Ok(read) => read,
            Err(error) => {
                bytes.truncate(start);
                return Err(error);
            }
        };
        read_calls += 1;
        if read.count > request {
            return Err(CaptureError::InvalidReadCount);
        }
        bytes.truncate(start + read.count);
        if read.eof {
            complete = declared_size.is_none_or(|size| size == bytes.len() as u64);
            break;
        }
    }

    if !complete {
        if let Some(size) = declared_size {
            if size <= MAX_CAPTURE_BYTES as u64 && bytes.len() as u64 == size {
                complete = true;
            }
        }
    }

    Ok(CapturedSource {
        bytes,
        complete,
        read_calls,
        declared_size,
        extension: reader.extension_hint().map(str::to_owned),
    })
}

/// Owner-apartment-only adapter for the shell-owned stream. The resulting
/// `CapturedSource` contains no COM interface, proxy, clone or handle.
pub(crate) struct IStreamCaptureReader<'a> {
    stream: &'a IStream,
    declared_size: Option<u64>,
    extension: Option<String>,
}

impl<'a> IStreamCaptureReader<'a> {
    pub(crate) fn new(stream: &'a IStream) -> Self {
        Self {
            stream,
            declared_size: None,
            extension: None,
        }
    }
}

impl CaptureReader for IStreamCaptureReader<'_> {
    fn prepare(&mut self) -> Result<(), CaptureError> {
        unsafe {
            self.stream
                .Seek(0, STREAM_SEEK_SET, None)
                .map_err(|error| CaptureError::StreamCall(error.code()))
        }?;

        let mut stat = STATSTG::default();
        let status = unsafe { self.stream.Stat(&mut stat, STATFLAG_DEFAULT) };
        if status.is_ok() {
            self.declared_size = Some(stat.cbSize);
            self.extension = extension_hint_from_stat_name(stat.pwcsName);
        }
        if !stat.pwcsName.is_null() {
            unsafe { CoTaskMemFree(Some(stat.pwcsName.0.cast())) };
        }
        Ok(())
    }

    fn declared_size(&mut self) -> Option<u64> {
        self.declared_size
    }

    fn read(&mut self, destination: &mut [u8]) -> Result<ReadOutcome, CaptureError> {
        let requested =
            u32::try_from(destination.len()).map_err(|_| CaptureError::InvalidReadCount)?;
        let mut bytes_read = 0_u32;
        let status = unsafe {
            self.stream.Read(
                destination.as_mut_ptr().cast::<c_void>(),
                requested,
                Some(&mut bytes_read),
            )
        };
        read_outcome(status, bytes_read as usize, destination.len())
    }

    fn extension_hint(&self) -> Option<&str> {
        self.extension.as_deref()
    }
}

const MAX_STREAM_NAME_WORDS: usize = 32_768;

/// Inspect only the bounded UTF-16 display name supplied by IStream::Stat and
/// retain at most a canonical supported extension. The full name/path is
/// never materialized as a Rust string, retained, or used as a resolver.
fn extension_hint_from_stat_name(name: windows::core::PWSTR) -> Option<String> {
    if name.is_null() {
        return None;
    }

    let mut leaf_start = 0;
    let mut dot = None;
    let mut length = None;
    for offset in 0..MAX_STREAM_NAME_WORDS {
        let value = unsafe { *name.0.add(offset) };
        if value == 0 {
            length = Some(offset);
            break;
        }
        if value == b'\\' as u16 || value == b'/' as u16 {
            leaf_start = offset + 1;
            dot = None;
        } else if value == b'.' as u16 {
            dot = Some(offset);
        }
    }
    let length = length?;
    let dot = dot?;
    if dot < leaf_start || dot + 1 >= length {
        return None;
    }
    let extension_length = length - dot - 1;
    SUPPORTED_EXTENSIONS
        .iter()
        .find(|supported| {
            let bytes = supported.as_bytes();
            bytes.len() - 1 == extension_length
                && bytes[1..].iter().enumerate().all(|(index, expected)| {
                    let actual = unsafe { *name.0.add(dot + 1 + index) };
                    ascii_lower(actual) == ascii_lower(u16::from(*expected))
                })
        })
        .map(|supported| supported.trim_start_matches('.').to_owned())
}

fn ascii_lower(value: u16) -> u16 {
    if (u16::from(b'A')..=u16::from(b'Z')).contains(&value) {
        value + (u16::from(b'a') - u16::from(b'A'))
    } else {
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread::{self, ThreadId};

    struct FixtureReader {
        bytes: Vec<u8>,
        offset: usize,
        declared_size: Option<u64>,
        pub max_request: usize,
        pub accepted: usize,
        pub calls: usize,
        pub thread_id: ThreadId,
    }

    impl FixtureReader {
        fn new(bytes: Vec<u8>, declared_size: Option<u64>) -> Self {
            Self {
                bytes,
                offset: 0,
                declared_size,
                max_request: 0,
                accepted: 0,
                calls: 0,
                thread_id: thread::current().id(),
            }
        }
    }

    impl CaptureReader for FixtureReader {
        fn declared_size(&mut self) -> Option<u64> {
            self.declared_size
        }

        fn read(&mut self, destination: &mut [u8]) -> Result<ReadOutcome, CaptureError> {
            assert_eq!(self.thread_id, thread::current().id());
            self.calls += 1;
            self.max_request = self.max_request.max(destination.len());
            let remaining = self.bytes.len().saturating_sub(self.offset);
            let count = remaining.min(destination.len());
            destination[..count].copy_from_slice(&self.bytes[self.offset..self.offset + count]);
            self.offset += count;
            self.accepted += count;
            read_outcome(
                if count < destination.len() {
                    S_FALSE
                } else {
                    S_OK
                },
                count,
                destination.len(),
            )
        }
    }

    #[test]
    fn stream_name_hint_discards_path_and_keeps_only_canonical_extension() {
        let mut name = "C:\\fixtures\\sample.RS"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect::<Vec<_>>();
        assert_eq!(
            extension_hint_from_stat_name(windows::core::PWSTR(name.as_mut_ptr())),
            Some("rs".to_string())
        );

        let mut unknown = "C:\\fixtures\\sample.toml"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect::<Vec<_>>();
        assert_eq!(
            extension_hint_from_stat_name(windows::core::PWSTR(unknown.as_mut_ptr())),
            None
        );
    }

    #[test]
    fn initialize_capture_algorithm_is_not_read_until_called() {
        let reader = FixtureReader::new(b"content".to_vec(), Some(7));
        assert_eq!(reader.calls, 0);
    }

    #[test]
    fn short_read_is_complete_without_probe_byte() {
        let mut reader = FixtureReader::new(b"short".to_vec(), None);
        let captured = capture(&mut reader).unwrap();
        assert!(captured.complete);
        assert_eq!(captured.bytes, b"short");
        assert_eq!(reader.accepted, 5);
        assert_eq!(reader.calls, 1);
    }

    #[test]
    fn exact_cap_without_eof_fact_is_partial_and_never_overreads() {
        let mut reader = FixtureReader::new(vec![b'x'; MAX_CAPTURE_BYTES], None);
        let captured = capture(&mut reader).unwrap();
        assert!(!captured.complete);
        assert_eq!(captured.bytes.len(), MAX_CAPTURE_BYTES);
        assert_eq!(reader.accepted, MAX_CAPTURE_BYTES);
        assert_eq!(reader.accepted, captured.bytes.len());
    }

    #[test]
    fn exact_cap_with_trustworthy_stat_is_complete() {
        let mut reader = FixtureReader::new(
            vec![b'x'; MAX_CAPTURE_BYTES],
            Some(MAX_CAPTURE_BYTES as u64),
        );
        let captured = capture(&mut reader).unwrap();
        assert!(captured.complete);
        assert_eq!(captured.bytes.len(), MAX_CAPTURE_BYTES);
        assert_eq!(reader.accepted, MAX_CAPTURE_BYTES);
    }

    #[test]
    fn declared_size_cannot_convert_an_early_eof_into_a_complete_capture() {
        let mut reader = FixtureReader::new(b"short".to_vec(), Some(20));
        let captured = capture(&mut reader).unwrap();
        assert!(!captured.complete);
        assert_eq!(captured.bytes, b"short");
        assert_eq!(reader.calls, 1);
        assert!(matches!(
            read_outcome(HRESULT(-1), 1, 4),
            Err(CaptureError::StreamCall(_))
        ));
        assert!(read_outcome(S_FALSE, 4, 4).is_err());
        assert!(read_outcome(S_OK, 5, 4).is_err());
        assert!(read_outcome(S_OK, 0, 4).unwrap().eof);
    }
    #[test]
    fn fragments_with_s_ok_are_continued_within_both_budgets() {
        struct Fragment(usize);
        impl CaptureReader for Fragment {
            fn declared_size(&mut self) -> Option<u64> {
                None
            }
            fn read(&mut self, destination: &mut [u8]) -> Result<ReadOutcome, CaptureError> {
                let count = usize::from(self.0 > 0);
                self.0 -= count;
                destination[0] = b'a';
                read_outcome(S_OK, count, destination.len())
            }
        }
        let short = capture(&mut Fragment(3)).unwrap();
        assert!(short.complete);
        assert_eq!(short.bytes, b"aaa");
        let slow = capture(&mut Fragment(500)).unwrap();
        assert!(!slow.complete);
        assert_eq!(slow.read_calls, MAX_CAPTURE_CALLS);
    }
    #[test]
    fn larger_source_is_partial_and_budget_is_total() {
        let mut reader = FixtureReader::new(
            vec![b'x'; MAX_CAPTURE_BYTES + 1],
            Some((MAX_CAPTURE_BYTES + 1) as u64),
        );
        let captured = capture(&mut reader).unwrap();
        assert!(!captured.complete);
        assert_eq!(captured.bytes.len(), MAX_CAPTURE_BYTES);
        assert_eq!(reader.accepted, MAX_CAPTURE_BYTES);
    }
}
