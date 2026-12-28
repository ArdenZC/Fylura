//! Binary Office projections. Never reopen a generated document using the
//! original session's ZIP selectors. The conversion exists only in memory.
use super::*;
use office_oxide::{
    cfb::CfbReader,
    ir::SheetKind,
    ppt::{TextRun, TextType},
    Document, DocumentFormat,
};
use std::{
    fmt::Write as _,
    io::{Cursor, Write},
};
mod geometry;
mod word;

pub(crate) fn legacy_layout(
    doc: &Document,
    bytes: &[u8],
    active: &dyn Fn() -> bool,
    publish: &mut Publish<'_>,
) -> Option<Output> {
    if let Some(book) = doc.as_xls() {
        let mut layout = OfficeLayout::default();
        let mut out = String::new();
        let mut count = 0;
        let mut partial = false;
        let dims = geometry::sheets(bytes);
        layout.styles = dims.styles;
        'book: for (i, sheet) in book
            .sheets
            .iter()
            .enumerate()
            .filter(|(_, s)| !s.hidden && matches!(s.kind, SheetKind::Worksheet))
        {
            if !active() {
                return None;
            }
            if layout.pages.len() >= MAX_PAGES {
                partial = true;
                break;
            }
            let Some(metrics) = dims.sheets.get(i).filter(|m| m.complete) else {
                partial = true;
                continue;
            };
            if !out.is_empty() {
                out.push('\x0c');
            }
            let _ = writeln!(out, "[{}]", display_line(&sheet.name));
            let mut page = n("").kids(vec![n("sheetFormatPr")]);
            page.c.extend(metrics.properties.clone());
            for &(a, b, c, d) in sheet.merged_cells.iter().take(2048) {
                if b >= a && d >= c && b < 1000 && d < 52 {
                    page.c
                        .push(merge(c as usize, a as usize, d as usize, b as usize));
                }
            }
            layout.pages.push(page);
            let page = layout.pages.last_mut()?;
            let heights: HashMap<usize, usize> = page
                .c
                .iter()
                .enumerate()
                .filter(|(_, item)| item.k == "row")
                .filter_map(|(idx, item)| Some((item.a.get("r")?.parse().ok()?, idx)))
                .collect();
            for (row, cells) in sheet.rows.iter().enumerate() {
                if row % 64 == 0 && !active() {
                    return None;
                }
                if metrics.hidden_rows.contains(&row) {
                    continue;
                }
                let mut styled = n("row").prop("r", row + 1);
                for col in 0..cells.len().min(256) {
                    if metrics.hidden_cols.contains(&col) {
                        continue;
                    }
                    let Some(s) = sheet.display_text(row, col) else {
                        continue;
                    };
                    if s.is_empty() {
                        continue;
                    }
                    if count >= 20000 || out.len() + s.len() + 32 > MAX_TEXT {
                        partial = true;
                        break 'book;
                    }
                    count += 1;
                    if let Some(id) = sheet
                        .xf
                        .get(row)
                        .and_then(|r| r.get(col))
                        .and_then(|&xf| dims.ids.get(usize::from(xf)))
                    {
                        cells::cell(&mut styled, col, row, *id);
                    }
                    let _ = writeln!(out, "{}\t{}", point(col, row), display_line(&s));
                }
                if !styled.c.is_empty() {
                    if let Some(&idx) = heights.get(&(row + 1)) {
                        page.c[idx].c = styled.c;
                    } else {
                        page.c.push(styled);
                    }
                }
            }
        }
        return finish(out, layout, partial);
    }
    if let Some(deck) = doc.as_ppt() {
        let info = geometry::slides(bytes);
        let (width, height) = info.size.unwrap_or((9144000, 6858000));
        let mut layout = OfficeLayout {
            styles: vec![size_node(width, height)],
            ..Default::default()
        };
        let mut out = String::new();
        let mut count = 0;
        let mut pictures = 0;
        let mut partial = false;
        let unique = info.slides.len() == deck.slides.len();
        for (idx, slide) in deck.slides.iter().enumerate().filter(|(_, s)| !s.hidden) {
            if !active() {
                return None;
            }
            if layout.pages.len() >= MAX_PAGES {
                partial = true;
                break;
            }
            if !layout.pages.is_empty() {
                out.push('\x0c');
            }
            let mut page = n("");
            let positions = info.slides.get(idx).filter(|_| unique);
            let runs: Vec<_> = slide
                .text_runs
                .iter()
                .filter(|r| r.text_type != TextType::Notes && !r.text.trim().is_empty())
                .collect();
            let cols = if slide.image_refs.is_empty() {
                width * 88 / 100
            } else {
                width * 52 / 100
            };
            let slots = (runs.len() + slide.tables.len()).max(1) as i64;
            let step = height * 86 / 100 / slots;
            for (i, run) in runs.iter().enumerate() {
                if out.len() + run.text.len() > MAX_TEXT || count >= MAX_NODES / 4 {
                    return None;
                }
                let title = matches!(run.text_type, TextType::Title | TextType::CenterTitle);
                if title {
                    out.push_str("# ");
                }
                let value = run.text.replace(['\r', '\x0b', '\x0c'], "\n");
                out.push_str(&value);
                out.push('\n');
                let rect = positions
                    .and_then(|pos| pos.locate(i, runs.len()))
                    .unwrap_or_else(|| {
                        partial = true;
                        [
                            width * 6 / 100,
                            height * 7 / 100 + step * i as i64,
                            cols,
                            step,
                        ]
                    });
                let paras = slide_paragraphs(run, &value, title, &mut count)?;
                page.c.push(shape(rect, paras));
            }
            for (i, table) in slide.tables.iter().enumerate() {
                let mut grid = n("tbl");
                for row in &table.rows {
                    let mut tr = n("tr");
                    for cell in row {
                        let mut paras = Vec::new();
                        for run in cell {
                            let value = display_line(&run.text);
                            out.push_str(&value);
                            paras.extend(slide_paragraphs(run, &value, false, &mut count)?);
                        }
                        out.push('\t');
                        tr.c.push(n("tc").kids(vec![n("txBody").kids(paras)]));
                        count += 1;
                        if count >= MAX_NODES / 4 || out.len() > MAX_TEXT {
                            return None;
                        }
                    }
                    grid.c.push(tr);
                    out.push('\n');
                }
                let rect = [
                    width * 6 / 100,
                    height * 7 / 100 + step * (i + runs.len()) as i64,
                    cols,
                    step,
                ];
                let mut xfrm = bounds(rect).c.remove(0);
                xfrm.k = "xfrm".into();
                page.c.push(n("graphicFrame").kids(vec![xfrm, grid]));
                partial = true;
            }
            for (i, id) in slide.image_refs.iter().enumerate() {
                if pictures >= 48 {
                    partial = true;
                    break;
                }
                pictures += 1;
                if let Some(asset) = deck
                    .images()
                    .iter()
                    .find(|p| p.index == *id)
                    .and_then(|p| publish(&p.data))
                {
                    let step = height * 84 / 100 / slide.image_refs.len() as i64;
                    let rect = positions
                        .and_then(|pos| pos.images.get(i))
                        .copied()
                        .unwrap_or_else(|| {
                            partial = true;
                            let margin = if runs.is_empty() {
                                width / 10
                            } else {
                                width * 62 / 100
                            };
                            [
                                margin,
                                height * 8 / 100 + step * i as i64,
                                width * 94 / 100 - margin,
                                step,
                            ]
                        });
                    page.c.push(slide_picture(rect, asset));
                } else {
                    partial = true;
                }
            }
            layout.pages.push(page);
        }
        return finish(out, layout, partial);
    }
    // Do not rebind lazy selectors to an OLE source. Long Word documents
    // that cannot fit a single projection retain the original text reader.
    let word = doc.as_doc()?;
    if word.plain_text_ref().len() > MAX_TEXT || !active() {
        return None;
    }
    let mut ir = doc.to_ir();
    ir.sections.retain(|s| !s.hidden);
    if ir.sections.is_empty() || ir.sections.len() > MAX_PAGES || !active() {
        return None;
    }
    word::restore(bytes, &mut ir);
    if !active() {
        return None;
    }
    let mut sink = Limited(Cursor::new(Vec::new()));
    office_oxide::create::create_from_ir_to_writer(&ir, DocumentFormat::Docx, &mut sink).ok()?;
    if !active() {
        return None;
    }
    sink.0.set_position(0);
    let (text, partial, Some(layout)) =
        crate::content::office_preview("docx", sink.0, active, publish)?
    else {
        return None;
    };
    if !layout.word_tokens.is_empty() || !layout.page_pictures.is_empty() {
        return None;
    }
    Some((text, partial || !word.text_complete(), Some(layout)))
}
struct Limited(Cursor<Vec<u8>>);
impl Write for Limited {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.0.position().saturating_add(buf.len() as u64) > 8 << 20 {
            return Err(std::io::Error::other("layout budget"));
        }
        self.0.write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
impl Seek for Limited {
    fn seek(&mut self, pos: std::io::SeekFrom) -> std::io::Result<u64> {
        self.0.seek(pos)
    }
}
fn slide_paragraphs(
    run: &TextRun,
    value: &str,
    title: bool,
    count: &mut usize,
) -> Option<Vec<Node>> {
    let mut result = Vec::new();
    let mut first = 0;
    let mut style_idx = 0;
    let mut align_idx = 0;
    for line in value.split('\n') {
        while run
            .para_formats
            .get(align_idx)
            .is_some_and(|r| r.end <= first)
        {
            align_idx += 1;
        }
        let align = run
            .para_formats
            .get(align_idx)
            .and_then(|r| r.format.alignment);
        let mut p = n("p").kids(vec![n("pPr").prop(
            "algn",
            match align {
                Some(1) => "ctr",
                Some(2) => "r",
                Some(3) => "just",
                _ => "l",
            },
        )]);
        let indices: Vec<_> = line
            .char_indices()
            .map(|(i, _)| i)
            .chain([line.len()])
            .collect();
        let mut at = 0;
        while at + 1 < indices.len() {
            while run
                .char_formats
                .get(style_idx)
                .is_some_and(|r| r.end <= first + at)
            {
                style_idx += 1;
            }
            let span = run.char_formats.get(style_idx);
            let style = span.filter(|r| r.start <= first + at).map(|r| &r.format);
            let end = span
                .map(|r| if r.start > first + at { r.start } else { r.end })
                .unwrap_or(usize::MAX)
                .saturating_sub(first)
                .min(indices.len() - 1);
            let size = style
                .and_then(|s| s.font_size)
                .unwrap_or(if title { 30 } else { 20 })
                .clamp(5, 160);
            let mut props = n("rPr").prop("sz", size * 100);
            if style.and_then(|s| s.bold).unwrap_or(title) {
                props = props.prop("b", 1);
            }
            if style.and_then(|s| s.italic) == Some(true) {
                props = props.prop("i", 1);
            }
            if let Some([r, g, b]) = style.and_then(|s| s.color) {
                props.c.push(n("solidFill").kids(vec![
                    n("srgbClr").prop("val", format!("{r:02X}{g:02X}{b:02X}")),
                ]));
            }
            p.c.push(n("r").kids(vec![props, text(&line[indices[at]..indices[end]])]));
            at = end;
            *count += 1;
            if *count > MAX_NODES / 4 {
                return None;
            }
        }
        first += indices.len();
        result.push(p);
        *count += 1;
        if *count > MAX_NODES / 4 {
            return None;
        }
    }
    Some(result)
}
