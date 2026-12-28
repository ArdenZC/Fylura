//! Preview-only Office reading layout. Keep it plain text, including for
//! non-visual consumers. Do not change what is indexed or follow external URLs.
use super::*;
use quick_xml::events::BytesStart;

fn invalid() -> DbError {
    DbError::Validation("content_office_xml_invalid".into())
}

pub(super) fn attr(e: &BytesStart<'_>, name: &[u8]) -> Result<Option<String>, DbError> {
    for value in e.attributes() {
        let value = value.map_err(|_| invalid())?;
        if value.key.as_ref() == name {
            let raw = std::str::from_utf8(&value.value).map_err(|_| invalid())?;
            return Ok(Some(unescape_xml(raw).map_err(|_| invalid())?.into_owned()));
        }
    }
    Ok(None)
}

pub(super) fn walk(
    xml: &[u8],
    active: &dyn Fn() -> bool,
    mut consume: impl FnMut(Event<'_>, i32) -> Result<(), DbError>,
) -> Result<(), DbError> {
    walk_spans(xml, active, |event, depth, _| consume(event, depth))
}

pub(super) fn walk_spans(
    xml: &[u8],
    active: &dyn Fn() -> bool,
    mut consume: impl FnMut(Event<'_>, i32, std::ops::Range<usize>) -> Result<(), DbError>,
) -> Result<(), DbError> {
    let mut input = XmlReader::from_reader(xml);
    let mut depth = 0;
    let mut events = 0usize;
    loop {
        if events.is_multiple_of(256) && !active() {
            return Err(DbError::Validation("content_extractor_cancelled".into()));
        }
        events += 1;
        let start = input.buffer_position() as usize;
        let event = input.read_event().map_err(|_| invalid())?;
        match &event {
            Event::Start(_) => enter_office_xml_depth(&mut depth)?,
            Event::End(_) if depth == 0 => return Err(invalid()),
            Event::DocType(_) => return Err(invalid()),
            Event::Eof => return (depth == 0).then_some(()).ok_or_else(invalid),
            _ => {}
        }
        let closing = matches!(event, Event::End(_));
        consume(event, depth, start..input.buffer_position() as usize)?;
        if closing {
            depth -= 1;
        }
    }
}

/// Resolve the ordered relationship IDs against the already screened archive.
/// A partial or invalid manifest must never expose orphaned worksheets/slides.
pub(super) fn ordered_parts(
    family: &str,
    parts: &mut Vec<String>,
    mut read: impl FnMut(&str) -> Result<Option<Vec<u8>>, DbError>,
    active: &dyn Fn() -> bool,
) -> Result<HashMap<String, String>, DbError> {
    let (root, index, child, prefix) = match family {
        "pptx" => ("ppt", "presentation.xml", "sldId", "ppt/slides/slide"),
        "xlsx" => ("xl", "workbook.xml", "sheet", "xl/worksheets/sheet"),
        _ => return Ok(HashMap::new()),
    };
    let book = read(&format!("{root}/{index}"))?;
    let links = read(&format!("{root}/_rels/{index}.rels"))?;
    if book.is_none() && links.is_none() {
        // Small, manifest-less fixtures do not have relationship metadata.
        parts.sort_by_key(|name| {
            name.strip_prefix(prefix)
                .and_then(|s| s.strip_suffix(".xml"))
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(u32::MAX)
        });
        return Ok(HashMap::new());
    }
    let mut targets = HashMap::new();
    walk(&links.ok_or_else(invalid)?, active, |event, _| {
        if let Event::Empty(e) | Event::Start(e) = event {
            if e.local_name().as_ref() == b"Relationship"
                && !attr(&e, b"TargetMode")?.is_some_and(|v| v.eq_ignore_ascii_case("external"))
            {
                let id = attr(&e, b"Id")?.ok_or_else(invalid)?;
                let target = attr(&e, b"Target")?.ok_or_else(invalid)?;
                let path = match target.strip_prefix('/') {
                    Some(absolute) => absolute.to_string(),
                    None => format!("{root}/{}", target.trim_start_matches("./")),
                };
                if targets.insert(id, path).is_some() {
                    return Err(invalid());
                }
            }
        }
        Ok(())
    })?;
    let mut labels = HashMap::new();
    let mut ordered = Vec::new();
    // PowerPoint section metadata repeats slide ids without relationship ids.
    // Only the manifest's actual entries define ordering and visibility.
    let mut extension = None;
    walk(&book.ok_or_else(invalid)?, active, |event, depth| {
        if let Some(limit) = extension {
            if depth == limit && matches!(&event, Event::End(_)) {
                extension = None;
            }
            return Ok(());
        }
        if let Event::Start(e) = &event {
            if e.local_name().as_ref() == b"extLst" {
                extension = Some(depth);
                return Ok(());
            }
        }
        if let Event::Empty(e) | Event::Start(e) = event {
            if e.local_name().as_ref() == child.as_bytes() {
                let id = attr(&e, b"r:id")?.ok_or_else(invalid)?;
                let target = targets.remove(&id).ok_or_else(invalid)?;
                if !parts.contains(&target) || ordered.contains(&target) {
                    return Err(invalid());
                }
                if family == "xlsx" {
                    if attr(&e, b"state")?
                        .is_some_and(|s| matches!(s.as_str(), "hidden" | "veryHidden"))
                    {
                        return Ok(());
                    }
                    if let Some(name) = attr(&e, b"name")? {
                        labels.insert(
                            target.clone(),
                            name.replace(['\t', '\n', '\r', '\u{c}'], " "),
                        );
                    }
                }
                ordered.push(target);
            }
        }
        Ok(())
    })?;
    *parts = ordered;
    Ok(labels)
}

/// Concatenate runs exactly (including xml:space). Ignore instructions,
/// comments and removed runs rather than reading every XML text node.
pub(super) fn paragraphs(xml: &[u8], active: &dyn Fn() -> bool) -> Result<String, DbError> {
    let mut text = String::new();
    let mut skip = None;
    let mut in_text = false;
    let mut cell = false;
    let mut run = None;
    let mut shapes = Vec::new();
    walk(xml, active, |event, depth| {
        if let Some(limit) = skip {
            if matches!(event, Event::End(_)) && depth == limit {
                skip = None;
            }
            return Ok(());
        }
        match event {
            Event::Start(ref e) | Event::Empty(ref e) => {
                let open = matches!(event, Event::Start(_));
                match e.local_name().as_ref() {
                    b"del" | b"moveFrom" | b"instrText" | b"delText" | b"fallback"
                    | b"Fallback"
                        if open =>
                    {
                        skip = Some(depth)
                    }
                    b"sp" | b"grpSp" | b"cxnSp" | b"graphicFrame" | b"pic" if open => {
                        shapes.push(depth);
                    }
                    b"cNvPr"
                        if matches!(attr(e, b"hidden")?.as_deref(), Some("1" | "true" | "on"))
                            && !shapes.is_empty() =>
                    {
                        skip = shapes.pop();
                    }
                    b"t" => in_text = open,
                    b"r" if open => run = Some(depth),
                    b"vanish"
                        if run.is_some()
                            && !attr(e, b"w:val")?
                                .is_some_and(|v| matches!(v.as_str(), "0" | "false" | "off")) =>
                    {
                        skip = run
                    }
                    b"pStyle" if !cell => {
                        if let Some(style) = attr(e, b"w:val")? {
                            let marker = match style.to_ascii_lowercase().as_str() {
                                "title" | "heading1" | "标题1" => "# ",
                                "heading2" | "标题2" => "## ",
                                "heading3" | "标题3" => "### ",
                                _ => "",
                            };
                            append_office_text(&mut text, marker)?;
                        }
                    }
                    b"tc" => cell = open,
                    b"br" | b"cr" => append_office_text(&mut text, if cell { " " } else { "\n" })?,
                    b"tab" => append_office_text(&mut text, "    ")?,
                    _ => {}
                }
            }
            Event::End(e) => match e.local_name().as_ref() {
                b"sp" | b"grpSp" | b"cxnSp" | b"graphicFrame" | b"pic" => {
                    shapes.pop();
                }
                b"t" => in_text = false,
                b"r" => run = None,
                b"p" => append_office_text(&mut text, if cell { " " } else { "\n" })?,
                b"tc" => {
                    cell = false;
                    append_office_text(&mut text, "\t")?;
                }
                b"tr" => append_office_text(&mut text, "\n")?,
                _ => {}
            },
            Event::Text(v) if in_text => {
                append_office_text(&mut text, &v.xml10_content().map_err(|_| invalid())?)?
            }
            Event::CData(v) if in_text => {
                append_office_text(&mut text, std::str::from_utf8(&v).map_err(|_| invalid())?)?
            }
            Event::GeneralRef(v) if in_text => {
                let reference = format!("&{};", v.decode().map_err(|_| invalid())?);
                append_office_text(&mut text, &unescape_xml(&reference).map_err(|_| invalid())?)?;
            }
            _ => {}
        }
        Ok(())
    })?;
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::{write::SimpleFileOptions, ZipWriter};

    fn preview(kind: &str, files: &[(&str, &str)]) -> Option<String> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, xml) in files {
            zip.start_file(*name, SimpleFileOptions::default()).unwrap();
            zip.write_all(xml.as_bytes()).unwrap();
        }
        office_preview_text(kind, zip.finish().unwrap().into_inner(), &|| true).map(|data| data.0)
    }

    #[test]
    fn preview_layout_docx_keeps_runs_and_tables_but_omits_deleted_and_hidden_data() {
        let xml = r#"<w:document><w:p><w:pStyle w:val="Heading1"/><w:r><w:t>第一</w:t></w:r><w:r><w:t>章 &amp; 说明</w:t></w:r></w:p>
            <w:del><w:r><w:t>removed</w:t></w:r></w:del><!--sensitive--><w:instrText>private</w:instrText>
            <w:r><w:rPr><w:vanish/></w:rPr><w:t>secret</w:t></w:r>
            <w:tbl><w:tr><w:tc><w:p><w:t>A</w:t></w:p></w:tc><w:tc><w:p><w:t>B</w:t></w:p></w:tc></w:tr></w:tbl></w:document>"#;
        let text = preview("docx", &[("word/document.xml", xml)]).unwrap();
        assert_eq!(text.trim_end_matches('\n'), "# 第一章 & 说明\nA \tB \t");
        assert!(paragraphs(b"<!DOCTYPE x><x/>", &|| true).is_err());
    }

    #[test]
    fn preview_layout_omits_hidden_group_from_slide_text() {
        let xml=br#"<p:sld><p:grpSp><p:nvGrpSpPr><p:cNvPr hidden="1"/></p:nvGrpSpPr><p:sp><a:p><a:t>hidden</a:t></a:p></p:sp></p:grpSp><p:sp><a:p><a:t>visible</a:t></a:p></p:sp></p:sld>"#;
        assert_eq!(paragraphs(xml, &|| true).unwrap().trim(), "visible");
    }

    #[test]
    fn preview_layout_orders_chart_only_sheets_and_uppercase_worksheet_parts() {
        let files = [
            (
                "xl/workbook.xml",
                r#"<workbook><sheets><sheet name="Figures" r:id="chart"/><sheet name="Values" r:id="data"/></sheets></workbook>"#,
            ),
            (
                "xl/_rels/workbook.xml.rels",
                r#"<Relationships><Relationship Id="data" Target="worksheets/Sheet1.xml"/><Relationship Id="chart" Target="chartsheets/sheet1.xml"/></Relationships>"#,
            ),
            (
                "xl/worksheets/Sheet1.xml",
                r#"<worksheet><row r="1"><c r="A1"><v>35</v></c></row></worksheet>"#,
            ),
            (
                "xl/chartsheets/sheet1.xml",
                r#"<chartsheet><drawing r:id="rId1"/><a:t>not a cell</a:t></chartsheet>"#,
            ),
        ];
        let text = preview("xlsx", &files).unwrap();
        assert!(text.starts_with("[Figures]"));
        assert!(text.contains("[Values]\nA1\t35"));
        assert!(!text.contains("not a cell"));
    }

    #[test]
    fn office_large_deck_charges_the_expansion_budget_per_requested_slide() {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        for index in 1..=4 {
            zip.start_file(
                format!("ppt/slides/slide{index}.xml"),
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
            )
            .unwrap();
            write!(
                zip,
                "<sld><p><t>Slide {index}</t></p>{}</sld>",
                " ".repeat(1_400_000)
            )
            .unwrap();
        }
        let bytes = zip.finish().unwrap().into_inner();
        let (text, partial, layout) =
            office_preview("pptx", Cursor::new(&bytes), &|| true, &mut |_| None).unwrap();
        assert!(!partial);
        assert_eq!(text.trim(), "Slide 1");
        let layout = layout.unwrap();
        assert_eq!(layout.slide_tokens.len(), 4);
        assert_eq!(
            serde_json::to_value(&layout).unwrap()["pages"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let OfficeAsset::Page(page) = layout.office_asset(&layout.slide_tokens[3]).unwrap() else {
            panic!()
        };
        let (text, partial, view) =
            preview_office_page(Cursor::new(&bytes), &|| true, page).unwrap();
        assert_eq!(text.trim(), "Slide 4");
        assert!(!partial && view.unwrap().slide_tokens.is_empty());
        assert!(preview_office_page(Cursor::new(&bytes), &|| false, page).is_none());
    }

    #[test]
    fn preview_layout_slides_follow_manifest_not_zip_order() {
        let links = r#"<Relationships><Relationship Id="a" Target="slides/slide1.xml"/><Relationship Id="b" Target="/ppt/slides/slide10.xml"/></Relationships>"#;
        let order = r#"<p:presentation><p:sldIdLst><p:sldId r:id="b"/><p:sldId r:id="a"/></p:sldIdLst><p:extLst><p14:sldId id="20"/></p:extLst></p:presentation>"#;
        let mut parts = [
            ("ppt/slides/slide1.xml", "<a:p><a:t>Last</a:t></a:p>"),
            ("ppt/slides/slide10.xml", "<a:p><a:t>First</a:t></a:p>"),
            ("ppt/slides/slide2.xml", "<a:p><a:t>unused</a:t></a:p>"),
            ("ppt/presentation.xml", order),
            ("ppt/_rels/presentation.xml.rels", links),
        ];
        let text = preview("pptx", &parts).unwrap();
        assert_eq!(
            text.split('\u{c}').map(str::trim).collect::<Vec<_>>(),
            vec!["First", "Last"]
        );
        parts[4].1 = r#"<Relationships><Relationship Id="b" TargetMode="External" Target="slides/slide10.xml"/></Relationships>"#;
        assert!(preview("pptx", &parts).is_none());
    }

    #[test]
    fn preview_layout_sheet_names_sparse_addresses_and_cached_values() {
        let files = [
            (
                "xl/workbook.xml",
                r#"<workbook><sheets><sheet name="总览" r:id="a"/><sheet name="private" r:id="b" state="veryHidden"/></sheets></workbook>"#,
            ),
            (
                "xl/_rels/workbook.xml.rels",
                r#"<Relationships><Relationship Id="a" Target="worksheets/sheet2.xml"/><Relationship Id="b" Target="worksheets/sheet1.xml"/></Relationships>"#,
            ),
            (
                "xl/worksheets/sheet1.xml",
                r#"<worksheet><row><c r="A1"><v>secret</v></c></row></worksheet>"#,
            ),
            (
                "xl/worksheets/sheet2.xml",
                r#"<worksheet><row><c r="A1" t="s"><v>0</v></c><c r="C1"><f>A1+10</f><v>21</v></c></row><row><c r="C8" t="inlineStr"><is><t>尾行
续行</t></is></c></row></worksheet>"#,
            ),
            (
                "xl/sharedStrings.xml",
                "<sst><si><t>visible</t></si><si><t>hidden</t></si></sst>",
            ),
        ];
        let text = preview("xlsx", &files).unwrap();
        assert_eq!(
            text.trim(),
            "[总览]\nA1\tvisible\nC1\t21\nC8\t尾行\u{2028}续行"
        );
    }
}
