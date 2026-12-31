//! Object boundaries are determined by parsed values and byte lengths.
//! Only xref and object streams must be decoded before resolving live pages.
use super::super::{
    contains_pdf_token_bounded, find_pdf_keyword_bounded, pdf_decompressed_limit,
    pdf_stream_data_start_bounded, ContentScopePolicyDto, ZlibDecoder, PDF_MAX_CMAP_DECODED_BYTES,
};
use super::*;
use std::io::Read;

pub(in crate::content::extractors) struct Frame<'a> {
    pub end: usize,
    pub data: Option<Stream<'a>>,
}
pub(in crate::content::extractors) struct Stream<'a> {
    raw: &'a [u8],
    flate: bool,
    pub control: bool,
}

fn stream_end(
    bytes: &[u8],
    start: usize,
    length: &Value<'_>,
    deadline: Instant,
    cancel: Option<&dyn PdfCancellation>,
) -> Result<(usize, usize), PdfStop> {
    let end = match length {
        Value::Atom(n) => {
            let end = start
                .checked_add(number(n).ok_or(AMBIGUOUS)?)
                .ok_or(AMBIGUOUS)?;
            let tail = bytes.get(end..).ok_or(AMBIGUOUS)?;
            let padding = if tail.starts_with(b"\r\n") {
                2
            } else {
                usize::from(matches!(tail.first(), Some(b'\n' | b'\r')))
            };
            if !tail[padding..].starts_with(b"endstream") {
                return Err(AMBIGUOUS);
            }
            return Ok((end, end + padding + 9));
        }
        Value::Reference(_) => {
            // The active graph must resolve and verify the indirect length
            // before text is accepted. Never guess a length for control data.
            let mut from = start;
            loop {
                let stop = find_pdf_keyword_bounded(bytes, b"endstream", from, deadline, cancel)?
                    .ok_or(AMBIGUOUS)?;
                from = stop + 9;
                if bytes[from..].trim_ascii_start().starts_with(b"endobj") {
                    break stop;
                }
            }
        }
        _ => return Err(AMBIGUOUS),
    };
    Ok((end, end + 9))
}

impl<'a> Graph<'a> {
    pub(in crate::content::extractors) fn read_object(
        &mut self,
        bytes: &'a [u8],
        offset: usize,
        index: usize,
        deadline: Instant,
        cancel: Option<&dyn PdfCancellation>,
    ) -> Result<Frame<'a>, PdfStop> {
        let mut header = &bytes[offset..bytes.len().min(offset + PDF_MAX_TEMP_BUFFER_BYTES + 16)];
        let header_end = offset + header.len();
        let id = token(&mut header)
            .and_then(number)
            .ok_or(PdfStop::Invalid)?;
        let generation = token(&mut header)
            .and_then(number)
            .ok_or(PdfStop::Invalid)?;
        if token(&mut header) != Some(b"obj") {
            return Err(PdfStop::Invalid);
        }
        let value = parse(&mut header, &mut self.remaining, 0)?;
        let kind = token(&mut header).ok_or(AMBIGUOUS)?;
        let after = header_end - header.len();
        if after - offset - kind.len() > PDF_MAX_TEMP_BUFFER_BYTES {
            return Err(PdfStop::Limit("content_pdf_object_limit_exceeded"));
        }
        let mut data = None;
        let end = match kind {
            b"endobj" => after,
            b"stream" => {
                let start = pdf_stream_data_start_bounded(bytes, after, deadline, cancel)?;
                let control = matches!(value.kind(), b"/ObjStm" | b"/XRef");
                let length = value.field(b"/Length").ok_or(AMBIGUOUS)?;
                if control {
                    length.integer()?;
                    value.check_filter()?;
                }
                let (stop, after) = stream_end(bytes, start, length, deadline, cancel)?;
                let mut rest = &bytes[after..];
                if !rest.first().is_some_and(|b| separator(*b))
                    || token(&mut rest) != Some(b"endobj")
                {
                    return Err(AMBIGUOUS);
                }
                let raw = &bytes[start..stop];
                data = Some(Stream {
                    raw,
                    flate: value.field(b"/Filter").is_some(),
                    control,
                });
                bytes.len() - rest.len()
            }
            _ => return Err(AMBIGUOUS),
        };
        let stream = data.as_ref().map(|_| index);
        let raw = data.as_ref().map(|s| s.raw);
        self.physical.insert(
            offset,
            ((id, generation), end, Object { value, stream, raw }),
        );
        Ok(Frame { end, data })
    }
}

pub(in crate::content::extractors) struct StreamBudget<'a> {
    available: usize,
    max_input: usize,
    deadline: Instant,
    cancel: Option<&'a dyn PdfCancellation>,
}
impl<'a> StreamBudget<'a> {
    pub fn new(
        policy: &ContentScopePolicyDto,
        deadline: Instant,
        cancel: Option<&'a dyn PdfCancellation>,
    ) -> Self {
        Self {
            available: pdf_decompressed_limit(policy),
            max_input: policy.max_bytes.max(0) as usize,
            deadline,
            cancel,
        }
    }
    pub fn decode(&mut self, stream: &Stream<'_>) -> Result<Vec<u8>, PdfStop> {
        let bytes = stream.raw;
        if bytes.len() > self.max_input {
            return Err(PdfStop::Limit("content_decompressed_byte_limit_exceeded"));
        }
        let limit = PdfStop::Limit("content_pdf_decompressed_byte_limit_exceeded");
        if !stream.flate {
            if bytes.len() > PDF_MAX_CMAP_DECODED_BYTES
                && contains_pdf_token_bounded(bytes, b"/CIDInit", self.deadline, self.cancel)?
                && (contains_pdf_token_bounded(bytes, b"beginbfchar", self.deadline, self.cancel)?
                    || contains_pdf_token_bounded(
                        bytes,
                        b"beginbfrange",
                        self.deadline,
                        self.cancel,
                    )?)
            {
                return Err(PdfStop::Limit(
                    "content_pdf_cmap_decoded_byte_limit_exceeded",
                ));
            }
            self.available = self.available.checked_sub(bytes.len()).ok_or(limit)?;
            return Ok(bytes.to_vec());
        }
        let mut decoder = ZlibDecoder::new(bytes);
        let mut out = Vec::new();
        let mut chunk = [0; 8192];
        loop {
            pdf_budget_check(0, bytes.len(), self.deadline, self.cancel)?;
            let count = decoder.read(&mut chunk).map_err(|_| PdfStop::Invalid)?;
            if count == 0 {
                break;
            }
            self.available = self.available.checked_sub(count).ok_or(limit)?;
            out.extend_from_slice(&chunk[..count]);
        }
        Ok(out)
    }
}
