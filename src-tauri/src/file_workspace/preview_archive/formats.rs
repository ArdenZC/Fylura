//! Metadata only. Never ask the archive library to extract, follow a link,
//! open a volume or write an entry. All source reads use PreviewArchiveReader.
use super::*;
use std::io::BufReader;

// sevenz-rust2 0.30's public metadata API charges the header and the
// ArchiveEntry vector *before* allocating it, for both plain and encoded
// headers. Its explicit count parameter is private. Round down to KiB so
// even an all-empty vector cannot exceed the inspection budget. Names,
// dictionaries and stream maps can exhaust the budget earlier.
const SEVEN_Z_HEADER_KIB: usize =
    MAX_ZIP_ENTRIES_INSPECTED * std::mem::size_of::<sevenz_rust2::ArchiveEntry>() / 1024;
const _: () = assert!(SEVEN_Z_HEADER_KIB > 0 && SEVEN_Z_HEADER_KIB <= 32 * 1024);
const TAR_BLOCK_BYTES: usize = 512;
const MAX_EXPANDED_TAR_BYTES: u64 = 32 << 20;

pub(super) fn hint(snapshot: &PreviewSourceSnapshot) -> Option<&'static str> {
    let extension = snapshot
        .metadata
        .extension
        .as_deref()?
        .trim_start_matches('.');
    let (format, mime): (_, &[&str]) = match extension.to_ascii_lowercase().as_str() {
        "rar" => (
            "rar",
            &["application/vnd.rar", "application/x-rar-compressed"],
        ),
        "7z" => ("7z", &["application/x-7z-compressed"]),
        "tar" => ("tar", &["application/x-tar"]),
        "tgz" => ("tgz", &["application/gzip", "application/x-gzip"]),
        "gz" => ("gz", &["application/gzip", "application/x-gzip"]),
        _ => return None,
    };
    snapshot
        .metadata
        .media_type
        .as_deref()
        .is_none_or(|m| mime.iter().any(|v| v.eq_ignore_ascii_case(m)))
        .then_some(format)
}

struct Directory<'a> {
    builder: ArchiveTreeBuilder,
    context: &'a PreviewOperationContext,
}
impl Directory<'_> {
    fn add(&mut self, entry: ArchiveEntryMetadata) -> Result<bool, PreviewProviderError> {
        self.context.ensure_active().map_err(map_context_error)?;
        let b = &mut self.builder;
        let index = b.inspected_entries;
        if deadline_guard_reached(self.context) {
            b.set_limit(ArchiveLimitReason::Deadline);
        } else if index >= MAX_ZIP_ENTRIES_INSPECTED {
            b.set_limit(ArchiveLimitReason::EntryLimit);
        } else {
            b.observe_entry(&entry);
            if !b.insert_entry(index, entry) {
                b.set_limit(ArchiveLimitReason::TreeLimit);
            }
        }
        Ok(b.limit_reason.is_none())
    }
}

pub(super) fn list(
    mut format: &'static str,
    reader: &mut (impl Read + Seek),
    context: &PreviewOperationContext,
) -> Result<PreviewProviderResult, PreviewProviderError> {
    let mut directory = Directory {
        builder: ArchiveTreeBuilder::new(),
        context,
    };
    let invalid = PreviewProviderError::CorruptSource;
    let mut input = BufReader::with_capacity(32 * 1024, reader);
    match format {
        "rar" => {
            let mut limits = rar_reader::Limits::default();
            limits.max_entries = MAX_ZIP_ENTRIES_INSPECTED as u32;
            limits.max_memory = 32 << 20;
            limits.sfx_search = 0;
            limits.max_volumes = 1;
            let archive = rar_reader::Archive::with_limits(input, limits).map_err(|_| invalid)?;
            for e in archive.entries() {
                if !directory.add(ArchiveEntryMetadata {
                    name: e.name.clone(),
                    is_directory: e.is_dir(),
                    compressed_size: e.packed_size,
                    uncompressed_size: e.size,
                    compression_method: "RAR".into(),
                    encrypted: e.encrypted,
                })? {
                    break;
                }
            }
            if archive.is_multi_volume() {
                directory
                    .builder
                    .set_limit(ArchiveLimitReason::MetadataLimit);
            }
        }
        "7z" => {
            list_seven_z(&mut input, &mut directory)?;
        }
        "tar" => {
            input
                .read_exact(&mut [0; TAR_BLOCK_BYTES])
                .map_err(|_| invalid)?;
            input
                .seek_relative(-(TAR_BLOCK_BYTES as i64))
                .map_err(|_| invalid)?;
            let mut tar = tar::Archive::new(input);
            let entries = tar.entries_with_seek().map_err(|_| invalid)?;
            list_tar(entries, &mut directory, None)?;
        }
        "tgz" | "gz" => {
            let decoder = flate2::bufread::GzDecoder::new(input);
            let header = decoder.header().ok_or(invalid)?;
            let name = header
                .filename()
                .map(|s| String::from_utf8_lossy(s).into_owned())
                .unwrap_or_else(|| "gzip".into());
            // Compressed tar needs linear scanning. Bound the expanded stream too.
            let mut decoded = decoder.take(MAX_EXPANDED_TAR_BYTES);
            // Even a valid header may arrive across several DEFLATE blocks.
            // Replay the prefix exactly once, within the same expanded budget.
            let mut prefix = Vec::with_capacity(TAR_BLOCK_BYTES);
            decoded
                .by_ref()
                .take(TAR_BLOCK_BYTES as u64)
                .read_to_end(&mut prefix)
                .map_err(|_| invalid)?;
            if format == "tgz" || prefix.get(257..262) == Some(b"ustar") {
                format = "tgz";
                let mut tar = tar::Archive::new(prefix.as_slice().chain(&mut decoded));
                list_tar(
                    tar.entries().map_err(|_| invalid)?,
                    &mut directory,
                    Some(MAX_EXPANDED_TAR_BYTES),
                )?;
                if decoded.limit() == 0 {
                    directory
                        .builder
                        .set_limit(ArchiveLimitReason::SourceReadLimit);
                }
            } else {
                // A gzip header has no trustworthy expanded size or member count.
                directory.add(ArchiveEntryMetadata {
                    name,
                    is_directory: false,
                    compressed_size: 0,
                    uncompressed_size: 0,
                    compression_method: "gzip".into(),
                    encrypted: false,
                })?;
                directory
                    .builder
                    .set_limit(ArchiveLimitReason::MetadataLimit);
            }
        }
        _ => return Err(PreviewProviderError::Unsupported),
    }
    let complete = directory.builder.limit_reason.is_none();
    let encoded_tree = directory.builder.encode_as(format, complete)?;
    Ok(PreviewProviderResult {
        representation: PreviewRepresentation::ArchiveTree { encoded_tree },
        completeness: if complete {
            PreviewCompleteness::Complete
        } else {
            PreviewCompleteness::Partial
        },
        warnings: Vec::new(),
    })
}

fn list_seven_z(
    input: &mut (impl Read + Seek),
    directory: &mut Directory<'_>,
) -> Result<(), PreviewProviderError> {
    let archive = match sevenz_rust2::Archive::read_with_memory_limit(
        input,
        &sevenz_rust2::Password::empty(),
        SEVEN_Z_HEADER_KIB,
    ) {
        Ok(archive) => archive,
        Err(sevenz_rust2::Error::MaxMemLimited { .. }) => {
            directory
                .builder
                .set_limit(ArchiveLimitReason::MetadataLimit);
            return Ok(());
        }
        Err(_) => return Err(PreviewProviderError::CorruptSource),
    };
    for (index, e) in archive.files.iter().enumerate() {
        if !directory.add(ArchiveEntryMetadata {
            name: e.name.clone(),
            is_directory: e.is_directory,
            compressed_size: e.compressed_size,
            uncompressed_size: e.size,
            compression_method: "7z".into(),
            encrypted: archive.is_file_encrypted(index),
        })? {
            break;
        }
    }
    Ok(())
}

fn list_tar<R: Read>(
    entries: tar::Entries<'_, R>,
    dir: &mut Directory<'_>,
    expanded_limit: Option<u64>,
) -> Result<(), PreviewProviderError> {
    for entry in entries {
        let Ok(e) = entry else {
            if dir.builder.inspected_entries == 0 {
                return Err(PreviewProviderError::CorruptSource);
            }
            dir.builder.set_limit(ArchiveLimitReason::MetadataLimit);
            break;
        };
        let size = e.size();
        if !dir.add(ArchiveEntryMetadata {
            name: String::from_utf8_lossy(&e.path_bytes()).into_owned(),
            is_directory: e.header().entry_type().is_dir(),
            compressed_size: size,
            uncompressed_size: size,
            compression_method: "tar".into(),
            encrypted: false,
        })? {
            break;
        }
        // A linear skip to this entry's end would exhaust the gzip budget.
        // Report the known limit without decoding a large payload first.
        // A sparse file's logical size does not describe its stored extent.
        if !e.header().entry_type().is_gnu_sparse()
            && expanded_limit
                .is_some_and(|limit| e.raw_file_position().saturating_add(size) >= limit)
        {
            dir.builder.set_limit(ArchiveLimitReason::SourceReadLimit);
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
