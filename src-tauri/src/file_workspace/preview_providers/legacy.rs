//! Legacy Office uses the existing read-only paged reader without pretending
//! that extracted text is a page-faithful rendering. Never open a file path,
//! dispatch Office, supply a password or hand macros or markup to the webview.
use super::*;
use office_oxide::{options::ParseOptions, ppt::TextType, Document, DocumentFormat};
use std::fmt::Write;
pub(super) const MAX_INPUT: u64 = 16 * 1024 * 1024;
const MAX_TEXT: usize = 1024 * 1024;
const MAX_CELLS: usize = 20_000;
const MAX_PAGES: usize = 512;

pub(super) fn binary(family: &str) -> bool {
    matches!(family, "doc" | "xls" | "ppt")
}
pub(super) fn reading_view(family: &'static str) -> &'static str {
    match family {
        "doc" => "docx",
        "xls" => "xlsx",
        "ppt" => "pptx",
        other => other,
    }
}

pub(super) fn read(
    family: &str,
    bytes: Vec<u8>,
    context: &PreviewOperationContext,
) -> Result<String, PreviewProviderError> {
    let invalid = PreviewProviderError::CorruptSource;
    if !bytes.starts_with(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1") || bytes.len() as u64 > MAX_INPUT {
        return Err(invalid);
    }
    let kind = match family {
        "doc" => DocumentFormat::Doc,
        "xls" => DocumentFormat::Xls,
        "ppt" => DocumentFormat::Ppt,
        _ => return Err(invalid),
    };
    let mut limits = office_oxide::limits::Limits::strict();
    limits.text_chars = 2 * MAX_TEXT;
    limits.embedded_depth = 0;
    limits.embedded_packages = 0;
    limits.memory_bytes = 96 << 20;
    limits.part_bytes = MAX_INPUT;
    let mut options = ParseOptions::default();
    options.limits = limits;
    options.include_hidden_text = false;
    options.include_deleted_text = false;
    options.lazy_pictures = true;
    let document = Document::from_reader_with(std::io::Cursor::new(bytes), kind, &options)
        .map_err(|_| invalid)?;
    let active = || context.ensure_active().map_err(map_context_error);
    active()?;
    let mut out = String::new();
    if let Some(book) = document.as_xls() {
        let mut cells = 0;
        'sheets: for sheet in book.sheets.iter().filter(|s| !s.hidden).take(MAX_PAGES) {
            active()?;
            if !out.is_empty() {
                out.push('\x0c');
            }
            let _ = writeln!(out, "[{}]", line(&sheet.name));
            for (r, row) in sheet.rows.iter().enumerate() {
                if r % 128 == 0 {
                    active()?;
                }
                for c in 0..row.len().min(256) {
                    let Some(value) = sheet.display_text(r, c) else {
                        continue;
                    };
                    if value.is_empty() {
                        continue;
                    }
                    cells += 1;
                    if cells > MAX_CELLS || out.len() + value.len() + 32 > MAX_TEXT {
                        break 'sheets;
                    }
                    if c >= 26 {
                        out.push((b'A' + (c / 26 - 1) as u8) as char);
                    }
                    out.push((b'A' + (c % 26) as u8) as char);
                    let _ = writeln!(out, "{}\t{}", r + 1, line(&value));
                }
            }
        }
    } else if let Some(deck) = document.as_ppt() {
        for (index, slide) in deck
            .slides
            .iter()
            .filter(|s| !s.hidden)
            .take(MAX_PAGES)
            .enumerate()
        {
            active()?;
            if index != 0 {
                out.push('\x0c');
            }
            for run in &slide.text_runs {
                if run.text_type == TextType::Notes {
                    continue;
                }
                if matches!(run.text_type, TextType::Title | TextType::CenterTitle) {
                    out.push_str("# ");
                }
                out.push_str(&run.text.replace(['\r', '\x0b', '\x0c'], "\n"));
                out.push('\n');
                if out.len() >= MAX_TEXT {
                    break;
                }
            }
            for table in &slide.tables {
                for row in &table.rows {
                    for cell in row {
                        for run in cell {
                            out.push_str(&line(&run.text));
                        }
                        out.push('\t');
                    }
                    out.push('\n');
                    if out.len() >= MAX_TEXT {
                        break;
                    }
                }
            }
            if out.len() >= MAX_TEXT {
                break;
            }
        }
    } else if let Some(word) = document.as_doc() {
        out = word.plain_text_ref().replace(['\r', '\x0b', '\x0c'], "\n");
    }
    active()?;
    out.truncate(out.floor_char_boundary(MAX_TEXT.min(out.len())));
    out.retain(|c| !c.is_control() || matches!(c, '\n' | '\t' | '\x0c'));
    if out.trim().is_empty() {
        return Err(PreviewProviderError::Unsupported);
    }
    Ok(out)
}

fn line(text: &str) -> String {
    text.replace(['\t', '\n', '\r', '\x0c'], " ")
}
