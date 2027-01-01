//! Shared bounded Office document order and visibility, plus preview text.
//! Resolve package-local relationships only. Never open external URLs.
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
    bare_parts: bool,
    mut read: impl FnMut(&str) -> Result<Option<Vec<u8>>, DbError>,
    active: &dyn Fn() -> bool,
) -> Result<HashMap<String, String>, DbError> {
    let (root, index, list, child, prefix) = match family {
        "pptx" => (
            "ppt",
            "presentation.xml",
            "sldIdLst",
            "sldId",
            "ppt/slides/slide",
        ),
        "xlsx" => (
            "xl",
            "workbook.xml",
            "sheets",
            "sheet",
            "xl/worksheets/sheet",
        ),
        _ => return Ok(HashMap::new()),
    };
    let book = read(&format!("{root}/{index}"))?;
    let links = read(&format!("{root}/_rels/{index}.rels"))?;
    if bare_parts && book.is_none() && links.is_none() {
        // Preserve numeric order for bare XML bundles only. An OOXML
        // package with missing or partial metadata must fail closed.
        parts.sort_by_key(|name| {
            name.strip_prefix(prefix)
                .and_then(|s| s.strip_suffix(".xml"))
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(u32::MAX)
        });
        return Ok(HashMap::new());
    }
    let mut targets = HashMap::new();
    walk(&links.ok_or_else(invalid)?, active, |event, depth| {
        let direct = matches!(event, Event::Empty(_)) && depth == 1
            || matches!(event, Event::Start(_)) && depth == 2;
        if let Event::Empty(e) | Event::Start(e) = event {
            if direct && e.local_name().as_ref() == b"Relationship" {
                let id = attr(&e, b"Id")?.ok_or_else(invalid)?;
                let target = attr(&e, b"Target")?.ok_or_else(invalid)?;
                let path = match target.strip_prefix('/') {
                    Some(absolute) => absolute.to_string(),
                    None => format!("{root}/{}", target.trim_start_matches("./")),
                };
                let internal =
                    attr(&e, b"TargetMode")?.is_none_or(|v| v.eq_ignore_ascii_case("internal"));
                let kind = attr(&e, b"Type")?;
                if id.is_empty() || targets.insert(id, (path, internal, kind)).is_some() {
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
    let mut in_list = false;
    let mut seen = HashSet::new();
    walk(&book.ok_or_else(invalid)?, active, |event, depth| {
        if depth == 2 {
            match &event {
                Event::Start(e) => in_list = e.local_name().as_ref() == list.as_bytes(),
                Event::End(_) => in_list = false,
                _ => {}
            }
        }
        let direct = matches!(event, Event::Empty(_)) && depth == 2
            || matches!(event, Event::Start(_)) && depth == 3;
        if !in_list || !direct {
            return Ok(());
        }
        if let Event::Empty(e) | Event::Start(e) = event {
            if e.local_name().as_ref() == child.as_bytes() {
                let id = attr(&e, b"r:id")?.ok_or_else(invalid)?;
                let (target, internal, kind) = targets.remove(&id).ok_or_else(invalid)?;
                let expected = if family == "pptx" {
                    "slide"
                } else if target.starts_with("xl/chartsheets/") {
                    "chartsheet"
                } else {
                    "worksheet"
                };
                if !internal
                    || kind.is_some_and(|k| k.rsplit('/').next() != Some(expected))
                    || !parts.contains(&target)
                    || !seen.insert(target.clone())
                {
                    return Err(invalid());
                }
                if family == "xlsx" {
                    match attr(&e, b"state")?.as_deref() {
                        None | Some("visible") => {}
                        Some("hidden" | "veryHidden") => return Ok(()),
                        _ => return Err(invalid()),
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

pub(super) fn hidden_slide(xml: &[u8], active: &dyn Fn() -> bool) -> Result<bool, DbError> {
    let mut reader = XmlReader::from_reader(xml);
    loop {
        if !active() {
            return Err(DbError::Validation("content_extractor_cancelled".into()));
        }
        match reader.read_event().map_err(|_| invalid())? {
            Event::Start(e) | Event::Empty(e) => {
                return Ok(e.local_name().as_ref() == b"sld"
                    && matches!(attr(&e, b"show")?.as_deref(), Some("0" | "false" | "off")));
            }
            Event::Eof | Event::DocType(_) => return Err(invalid()),
            _ => {}
        }
    }
}

/// Concatenate runs exactly (including xml:space). Ignore instructions,
/// comments and removed runs rather than reading every XML text node.
pub(super) fn hidden_dimension(element: &BytesStart<'_>, size: &[u8]) -> Result<bool, DbError> {
    Ok(attr(element, b"hidden")?
        .is_some_and(|value| !matches!(value.as_str(), "0" | "false" | "off"))
        || attr(element, size)?
            .is_some_and(|value| !value.parse::<f64>().is_ok_and(|v| v.is_finite() && v > 0.)))
}

// Excel caps columns at XFD. A difference array bounds overlapping ranges
// without expanding every column in every <col> declaration.
const MAX_COLUMNS: usize = 16_384;
pub(super) fn hidden_columns(xml: &[u8], active: &dyn Fn() -> bool) -> Result<Vec<i32>, DbError> {
    let mut hidden = Vec::new();
    walk(xml, active, |event, _| {
        if let Event::Start(e) | Event::Empty(e) = event {
            if e.local_name().as_ref() == b"col" && hidden_dimension(&e, b"width")? {
                let col = |key| {
                    attr(&e, key)?
                        .and_then(|v| v.parse::<usize>().ok())
                        .filter(|v| (1..=MAX_COLUMNS).contains(v))
                        .ok_or_else(invalid)
                };
                let (first, last) = (col(b"min")?, col(b"max")?);
                if first > last {
                    return Err(invalid());
                }
                hidden.resize(MAX_COLUMNS + 2, 0);
                hidden[first] += 1;
                hidden[last + 1] -= 1;
            }
        }
        Ok(())
    })?;
    for i in 1..hidden.len() {
        hidden[i] += hidden[i - 1];
    }
    Ok(hidden)
}

pub(super) fn column_is_hidden(hidden: &[i32], address: &str) -> bool {
    if hidden.is_empty() {
        return false;
    }
    let mut column = 0;
    for c in address.bytes().take_while(u8::is_ascii_alphabetic) {
        column = column * 26 + usize::from(c.to_ascii_uppercase() - b'A' + 1);
        if column > MAX_COLUMNS {
            return true;
        }
    }
    column == 0 || hidden[column] > 0
}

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
                    | b"Fallback" | b"extLst" | b"rPrChange" | b"pPrChange" | b"sectPrChange"
                    | b"hidden" | b"object" | b"oleObj" | b"script" | b"customXmlPr" | b"sdtPr"
                    | b"comment"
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
                    b"vanish" | b"webHidden" | b"specVanish"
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

    fn package(files: &[(&str, &str)]) -> Vec<u8> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, xml) in files {
            zip.start_file(*name, SimpleFileOptions::default()).unwrap();
            zip.write_all(xml.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn preview(kind: &str, files: &[(&str, &str)]) -> Option<String> {
        office_preview_text(kind, package(files), &|| true).map(|data| data.0)
    }

    fn indexed(kind: &str, files: &[(&str, &str)], chars: i64) -> Result<Extraction, DbError> {
        let policy = ContentScopePolicyDto {
            max_chars: chars,
            ..default_policy("fixture", 0)
        };
        office_xml_extraction(kind, package(files), &policy, &[])
    }

    #[test]
    fn hidden_rows_columns_and_zero_height_are_absent_in_text_and_index() {
        let files = [(
            "xl/worksheets/sheet1.xml",
            r#"<worksheet>
            <cols><col min="2" max="4" hidden="1"/></cols>
            <row><c r="A1"><v>visible</v></c><c r="C1"><v>private</v></c></row>
            <row hidden="true"><c r="A2"><v>private</v></c></row>
            <row ht="0"><c r="A3"><v>private</v></c></row></worksheet>"#,
        )];
        assert_eq!(
            indexed("xlsx", &files, 1024).unwrap().text.trim(),
            "visible"
        );
        assert_eq!(preview("xlsx", &files).unwrap().trim(), "A1\tvisible");
    }

    #[test]
    fn exact_character_boundary_distinguishes_a_complete_part_from_a_complete_file() {
        let files = [
            ("ppt/slides/slide1.xml", "<p:sld><a:t>中文</a:t></p:sld>"),
            ("ppt/slides/slide2.xml", "<p:sld><a:t>more</a:t></p:sld>"),
        ];
        let first = indexed("pptx", &files[..1], 3).unwrap();
        assert_eq!(first.text, "中文\n");
        assert!(!first.truncated);
        let partial = indexed("pptx", &files, 3).unwrap();
        assert_eq!(partial.text, first.text);
        assert!(partial.truncated);
    }

    #[test]
    fn office_xlsx_only_uses_cached_results_and_displayed_string_runs() {
        let files = [
            ("xl/worksheets/sheet1.xml", r#"<worksheet><row>
              <c r="A1"><f>IF(1&lt;2,30,40)</f><v>30</v></c>
              <c r="B1" t="str"><f>PRIVATE()</f><v>saved &amp; safe</v></c>
              <c r="C1"><f><![CDATA[NO_CACHE()]]></f></c>
              <c r="D1" t="s"><v>1</v></c>
              <c r="E1" t="inlineStr"><is><r><t>in</t></r><r><t><![CDATA[line]]></t></r><rPh><t>ignored</t></rPh></is></c>
              <c r="F1"><v>17</v><extLst><ext><t>private</t><v>99</v></ext></extLst></c>
              <c r="G1" t="s"><v>99</v></c>
              <c r="H1"><f t="shared" si="0"/><v>0</v></c>
            </row></worksheet>"#),
            ("xl/sharedStrings.xml", "<sst><si/><si><r><t>Shar</t></r><r><t>ed</t></r><rPh><t>ignored</t></rPh></si><si><t>unused</t></si></sst>"),
        ];
        assert_eq!(
            indexed("xlsx", &files, 1024).unwrap().text.trim(),
            "30\tsaved & safe\tShared\tinline\t17\t0"
        );
        assert_eq!(
            preview("xlsx", &files).unwrap().trim(),
            "A1\t30\nB1\tsaved & safe\nD1\tShared\nE1\tinline\nF1\t17\nH1\t0"
        );
        assert!(parse_xlsx_sheet_text(b"<row><c><v>1</v><v>2</v></c></row>", &[], 1).is_err());
    }

    #[test]
    fn office_xlsx_manifest_precedes_truncation_and_drops_orphan_and_hidden_sheets() {
        let files = [
            (
                "xl/workbook.xml",
                r#"<workbook><sheets><sheet name="Hidden" r:id="h" state="hidden"/><sheet name="First" r:id="b"/><sheet r:id="v" state="veryHidden"/><sheet name="Last" r:id="a"/></sheets></workbook>"#,
            ),
            (
                "xl/_rels/workbook.xml.rels",
                r#"<Relationships>
              <Relationship Id="a" Target="/xl/worksheets/sheet1.xml"/>
              <Relationship Id="h" Target="worksheets/sheet2.xml"/>
              <Relationship Id="v" Target="worksheets/sheet3.xml"/>
              <Relationship Id="b" Target="worksheets/sheet10.xml"/>
              <Relationship Id="orphan" Target="worksheets/sheet4.xml"/>
            </Relationships>"#,
            ),
            (
                "xl/worksheets/sheet1.xml",
                "<worksheet><row><c><v>last</v></c></row></worksheet>",
            ),
            (
                "xl/worksheets/sheet2.xml",
                "<worksheet><row><c><v>private</v></c></row></worksheet>",
            ),
            (
                "xl/worksheets/sheet3.xml",
                "<worksheet><row><c><v>secret</v></c></row></worksheet>",
            ),
            (
                "xl/worksheets/sheet4.xml",
                "<worksheet><row><c><v>orphan</v></c></row></worksheet>",
            ),
            (
                "xl/worksheets/sheet10.xml",
                "<worksheet><row><c><v>first</v></c></row></worksheet>",
            ),
        ];
        let truncated = indexed("xlsx", &files, 4).unwrap();
        assert!(truncated.truncated);
        assert_eq!(truncated.text, "firs");
        assert_eq!(
            indexed("xlsx", &files, 1024)
                .unwrap()
                .text
                .split_whitespace()
                .collect::<Vec<_>>(),
            ["first", "last"]
        );
        assert_eq!(
            preview("xlsx", &files)
                .unwrap()
                .split_whitespace()
                .collect::<Vec<_>>(),
            ["[First]", "first", "[Last]", "last"]
        );
        assert!(indexed("xlsx", &files[1..], 1024).is_err());
        let missing = [("[Content_Types].xml", "<Types/>"), files[2]];
        assert!(indexed("xlsx", &missing, 1024).is_err());
        assert!(preview("xlsx", &missing).is_none());
    }

    #[test]
    fn office_pptx_hidden_slides_do_not_contribute_text_or_graphics() {
        let files = [
            (
                "ppt/presentation.xml",
                r#"<p:presentation><p:sldIdLst><p:sldId r:id="h"/><p:sldId r:id="b"/><p:sldId r:id="a"/></p:sldIdLst></p:presentation>"#,
            ),
            (
                "ppt/_rels/presentation.xml.rels",
                r#"<Relationships><Relationship Id="a" Target="slides/slide1.xml"/><Relationship Id="b" Target="slides/slide10.xml"/><Relationship Id="h" Target="slides/slide2.xml"/></Relationships>"#,
            ),
            (
                "ppt/slides/slide1.xml",
                "<p:sld><a:p><a:t>Last</a:t></a:p></p:sld>",
            ),
            (
                "ppt/slides/slide2.xml",
                r#"<p:sld show="0"><a:p><a:t>secret</a:t></a:p></p:sld>"#,
            ),
            (
                "ppt/slides/slide3.xml",
                "<p:sld><a:p><a:t>orphan</a:t></a:p></p:sld>",
            ),
            (
                "ppt/slides/slide10.xml",
                "<p:sld><a:p><a:t>First</a:t></a:p></p:sld>",
            ),
        ];
        let (text, _, layout) =
            office_preview("pptx", Cursor::new(package(&files)), &|| true, &mut |_| {
                None
            })
            .unwrap();
        assert_eq!(
            text.split('\u{c}').map(str::trim).collect::<Vec<_>>(),
            ["First", "Last"]
        );
        assert!(!serde_json::to_string(&layout).unwrap().contains("secret"));
        assert_eq!(
            indexed("pptx", &files, 1024)
                .unwrap()
                .text
                .split_whitespace()
                .collect::<Vec<_>>(),
            ["First", "Last"]
        );
        assert_eq!(indexed("pptx", &files, 4).unwrap().text, "Firs");
    }

    #[test]
    fn preview_layout_docx_keeps_runs_and_tables_but_omits_deleted_and_hidden_data() {
        let xml = r#"<w:document><w:p><w:pStyle w:val="Heading1"/><w:r><w:t>第一</w:t></w:r><w:r><w:t>章 &amp; 说明</w:t></w:r></w:p>
            <w:del><w:r><w:t>removed</w:t></w:r></w:del><!--sensitive--><w:instrText>private</w:instrText>
            <w:r><w:rPr><w:vanish/></w:rPr><w:t>secret</w:t></w:r>
            <w:tbl><w:tr><w:tc><w:p><w:t>A</w:t></w:p></w:tc><w:tc><w:p><w:t>B</w:t></w:p></w:tc></w:tr></w:tbl></w:document>"#;
        let files = [("word/document.xml", xml)];
        let text = preview("docx", &files).unwrap();
        let indexed = office_xml_extraction(
            "docx",
            package(&files),
            &default_policy("fixture", 0),
            &["word/document.xml"],
        )
        .unwrap();
        assert_eq!(text, indexed.text);
        assert_eq!(text.trim_end_matches('\n'), "# 第一章 & 说明\nA \tB \t");
        assert!(paragraphs(b"<!DOCTYPE x><x/>", &|| true).is_err());
    }

    #[test]
    fn preview_layout_omits_hidden_group_from_slide_text() {
        let xml=br#"<p:sld><p:grpSp><p:nvGrpSpPr><p:cNvPr hidden="1"/></p:nvGrpSpPr><p:sp><a:p><a:t>hidden</a:t></a:p></p:sp></p:grpSp><p:sp><a:p><a:t>visible</a:t></a:p></p:sp></p:sld>"#;
        assert_eq!(paragraphs(xml, &|| true).unwrap().trim(), "visible");
        let files = [("ppt/slides/slide1.xml", std::str::from_utf8(xml).unwrap())];
        assert_eq!(
            indexed("pptx", &files, 1024).unwrap().text.trim(),
            "visible"
        );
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
        assert_eq!(indexed("xlsx", &files, 1024).unwrap().text.trim(), "35");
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
                "<sld show=\"{}\"><p><t>Slide {index}</t></p>{}</sld>",
                index != 2,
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
        let OfficeAsset::Page(hidden) = layout.office_asset(&layout.slide_tokens[1]).unwrap()
        else {
            panic!()
        };
        let (text, _, view) = preview_office_page(Cursor::new(&bytes), &|| true, hidden).unwrap();
        assert!(text.is_empty() && view.is_none());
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
        assert!(indexed("pptx", &parts, 1024).is_err());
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
