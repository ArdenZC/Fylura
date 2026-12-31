use super::*;
use std::io::{Cursor, Write};

// Simulate a reader that can legitimately return short reads, including
// before the gzip decoder can see a whole tar header.
struct Fragmented(Cursor<Vec<u8>>);

impl Read for Fragmented {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = buffer.len().min(7);
        self.0.read(&mut buffer[..count])
    }
}

impl Seek for Fragmented {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.0.seek(position)
    }
}

fn tree(format: &'static str, bytes: Vec<u8>) -> serde_json::Value {
    let context = PreviewOperationContext::for_backend_content_read(
        "archive-formats",
        "read",
        "v1",
        Default::default(),
        std::time::Instant::now() + Duration::from_secs(10),
    );
    let result = list(format, &mut Fragmented(Cursor::new(bytes)), &context).unwrap();
    let PreviewRepresentation::ArchiveTree { encoded_tree } = result.representation else {
        panic!("missing archive tree");
    };
    serde_json::from_str(&encoded_tree).unwrap()
}

fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    for chunk in bytes.chunks(128) {
        encoder.write_all(chunk).unwrap();
        encoder.flush().unwrap();
    }
    encoder.finish().unwrap()
}

#[test]
fn fragmented_header_is_replayed_for_both_tar_and_gzip() {
    let mut builder = tar::Builder::new(Vec::new());
    let mut header = tar::Header::new_ustar();
    header.set_size(1);
    builder
        .append_data(&mut header, "first.txt", &b"x"[..])
        .unwrap();
    builder
        .append_data(&mut header, "second.txt", &b"y"[..])
        .unwrap();
    let bytes = builder.into_inner().unwrap();
    let gz = tree("gz", gzip(&bytes));
    assert_eq!(gz["format"], "tgz");
    for result in [gz, tree("tar", bytes)] {
        assert_eq!(result["progress"]["state"], "complete");
        assert_eq!(result["progress"]["inspectedEntries"], 2);
        assert_eq!(result["root"]["children"][0]["name"], "first.txt");
        assert_eq!(result["root"]["children"][1]["name"], "second.txt");
    }
}

#[test]
fn gzip_does_not_scan_an_entry_larger_than_the_expanded_budget() {
    let mut header = tar::Header::new_ustar();
    header.set_path("large.bin").unwrap();
    header.set_size(MAX_EXPANDED_TAR_BYTES);
    header.set_cksum();
    let result = tree("gz", gzip(header.as_bytes()));
    assert_eq!(result["progress"]["state"], "partial");
    assert_eq!(result["progress"]["limitReason"], "source_read_limit");
    assert_eq!(result["progress"]["inspectedEntries"], 1);
}

#[test]
fn short_plain_gzip_remains_a_single_partial_entry() {
    let result = tree("gz", gzip(b"text"));
    assert_eq!(result["format"], "gz");
    assert_eq!(result["progress"]["inspectedEntries"], 1);
    assert_eq!(result["progress"]["state"], "partial");
    assert_eq!(result["root"]["children"][0]["compressionMethod"], "gzip");
}

fn seven_z(header: &[u8]) -> Vec<u8> {
    let crc = |data: &[u8]| {
        let mut crc = flate2::Crc::new();
        crc.update(data);
        crc.sum().to_le_bytes()
    };
    let mut start = vec![0; 8];
    start.extend_from_slice(&(header.len() as u64).to_le_bytes());
    start.extend_from_slice(&crc(header));
    let mut bytes = b"7z\xbc\xaf\x27\x1c\x00\x04".to_vec();
    bytes.extend_from_slice(&crc(&start));
    bytes.extend_from_slice(&start);
    bytes.extend_from_slice(header);
    bytes
}

#[test]
fn seven_z_entry_allocation_is_charged_before_listing() {
    let empty = tree("7z", seven_z(&[1, 0]));
    assert_eq!(empty["progress"]["state"], "complete");
    // Header, FilesInfo, eight-byte count. Pad to pass the parser's
    // input-length check and exercise the vector allocation limit itself.
    let count = MAX_ZIP_ENTRIES_INSPECTED + 1;
    let mut header = vec![1, 5, 0xff];
    header.extend_from_slice(&(count as u64).to_le_bytes());
    header.resize(count + 1, 0);
    let limited = tree("7z", seven_z(&header));
    assert_eq!(limited["progress"]["state"], "partial");
    assert_eq!(limited["progress"]["limitReason"], "metadata_limit");
    assert_eq!(limited["progress"]["inspectedEntries"], 0);
}
