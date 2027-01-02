//! OpenDocument content is read from the body only. Keep sheet coordinates
//! sparse, including repeated empty cells, and never evaluate a formula.
use super::*;
use std::fmt::Write;

fn length(s: &str) -> Option<i64> {
    for (suffix, scale) in [
        ("cm", 360000.),
        ("mm", 36000.),
        ("in", 914400.),
        ("pt", 12700.),
        ("px", 9525.),
    ] {
        if let Some(value) = s.strip_suffix(suffix) {
            let value = value.parse::<f64>().ok()?;
            if value.is_finite() {
                return Some((value * scale).clamp(-50000000., 50000000.) as i64);
            }
        }
    }
    None
}
fn dim(elem: X<'_>, k: &str, default: i64) -> i64 {
    attr(elem, k).and_then(length).unwrap_or(default)
}
fn number(el: X<'_>, k: &str) -> usize {
    attr(el, k)
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(1)
        .clamp(1, 1048576)
}
fn visible(el: X<'_>) -> bool {
    !el.ancestors().any(|p| {
        matches!(
            tag(p),
            "tracked-changes"
                | "changed-region"
                | "annotation"
                | "deletion"
                | "note"
                | "scripts"
                | "binary-data"
                | "hidden-text"
                | "hidden-paragraph"
                | "hidden-field"
                | "notes"
                | "forms"
        ) || matches!(attr(p, "display"), Some("none" | "false"))
            || matches!(
                attr(p, "visibility"),
                Some("hidden" | "collapse" | "filter")
            )
    })
}
fn value(el: X<'_>, partial: &mut bool) -> String {
    let mut buf = String::new();
    for x in el.descendants().filter(|&p| visible(p)) {
        if x.is_text() {
            buf.push_str(x.text().unwrap_or_default());
        } else {
            match tag(x) {
                "s" => buf.push_str(&" ".repeat(number(x, "c").min(64))),
                "tab" => buf.push('\t'),
                "line-break" => buf.push('\n'),
                "p" if !buf.is_empty() => buf.push('\n'),
                _ => {}
            }
        }
        if buf.len() > 65536 {
            buf.truncate(buf.floor_char_boundary(65536));
            *partial = true;
            break;
        }
    }
    buf.trim().to_string()
}
fn sheets(body: X<'_>, active: &dyn Fn() -> bool) -> Option<Output> {
    let mut layout = OfficeLayout::default();
    let mut out = String::new();
    let mut partial = false;
    let mut count = 0;
    let styles = style_map(body.document().root());
    let mut formats = cells::Formats::default();
    let mut applied = HashMap::new();
    // Calc writes table:display on the automatic style's table-properties.
    // Resolve each style once even for sheets with many repeated rows.
    let hidden_styles: std::collections::HashSet<_> = styles
        .iter()
        .filter(|(_, style)| {
            style.children().any(|prop| {
                matches!(
                    tag(prop),
                    "table-properties" | "table-row-properties" | "table-column-properties"
                ) && !visible(prop)
            })
        })
        .map(|(&name, _)| name)
        .collect();
    let shown =
        |el| visible(el) && !attr(el, "style-name").is_some_and(|key| hidden_styles.contains(key));
    'book: for table in body.children().filter(|&x| tag(x) == "table" && shown(x)) {
        if !active() {
            return None;
        }
        if layout.pages.len() >= MAX_PAGES {
            partial = true;
            break;
        }
        if !out.is_empty() {
            out.push('\x0c');
        }
        let _ = writeln!(
            out,
            "[{}]",
            display_line(attr(table, "name").unwrap_or("Sheet"))
        );
        layout.pages.push(n("").kids(vec![n("sheetFormatPr")]));
        let page = layout.pages.last_mut()?;
        let mut x = 0usize;
        let mut hidden = Vec::new();
        for col in table.descendants().filter(|&e| tag(e) == "table-column") {
            let to = (x + number(col, "number-columns-repeated")).min(16384);
            let mut entry = n("col").prop("min", x + 1).prop("max", to);
            if !shown(col) {
                entry = entry.prop("hidden", "1");
                hidden.resize(to, true);
            } else {
                hidden.resize(to, false);
                if let Some(w) = style(col, &styles).and_then(|s| {
                    s.children()
                        .find_map(|e| attr(e, "column-width").and_then(length))
                }) {
                    entry = entry.prop("width", w / 66675);
                }
            }
            page.c.push(entry);
            x = to;
            if x >= 16384 {
                break;
            }
        }
        let mut y = 0usize;
        for row in table.descendants().filter(|&x| {
            tag(x) == "table-row" && x.ancestors().find(|&a| tag(a) == "table") == Some(table)
        }) {
            if !active() {
                return None;
            }
            let end = (y + number(row, "number-rows-repeated")).min(1048576);
            if !shown(row) {
                y = end;
                continue;
            }
            let mut x = 0usize;
            let mut cells = Vec::new();
            for cell in row
                .children()
                .filter(|&x| matches!(tag(x), "table-cell" | "covered-table-cell"))
            {
                let to = (x + number(cell, "number-columns-repeated")).min(16384);
                if tag(cell) == "table-cell" && visible(cell) {
                    let mut clipped = false;
                    let mut cell_text = value(cell, &mut clipped);
                    if cell_text.is_empty() {
                        cell_text = [
                            "string-value",
                            "date-value",
                            "time-value",
                            "boolean-value",
                            "value",
                        ]
                        .into_iter()
                        .find_map(|k| attr(cell, k))
                        .unwrap_or_default()
                        .to_owned();
                    }
                    let across = number(cell, "number-columns-spanned").min(256);
                    let down = number(cell, "number-rows-spanned").min(1000);
                    if !cell_text.is_empty() || across + down > 2 {
                        let id = style(cell, &styles)
                            .map(|st| {
                                *applied
                                    .entry(st.id())
                                    .or_insert_with(|| cells::odf(st, &mut formats))
                            })
                            .unwrap_or(0);
                        cells.push((x, to, across, down, display_line(&cell_text), id, clipped));
                    }
                }
                x = to;
                if x >= 16384 {
                    break;
                }
            }
            if !cells.is_empty() {
                let height = style(row, &styles).and_then(|s| {
                    s.children()
                        .find_map(|p| attr(p, "row-height").and_then(length))
                });
                for base in y..end {
                    let mut styled = n("row").prop("r", base + 1);
                    if let Some(h) = height {
                        styled = styled.prop("ht", h as f64 / 12700.);
                    }
                    for (start, to, across, down, v, id, clipped) in &cells {
                        for col in *start..*to {
                            count += 1;
                            if count > MAX_NODES || out.len() + v.len() + 32 > MAX_TEXT {
                                partial = true;
                                break 'book;
                            }
                            if hidden.get(col) == Some(&true) {
                                continue;
                            }
                            partial |= *clipped;
                            cells::cell(&mut styled, col, base, *id);
                            let _ = writeln!(out, "{}\t{}", point(col, base), v);
                            if across + down > 2 {
                                page.c
                                    .push(merge(col, base, col + across - 1, base + down - 1));
                            }
                        }
                    }
                    if base < 1000 && (height.is_some() || !styled.c.is_empty()) {
                        page.c.push(styled);
                    }
                }
            }
            y = end;
            if y >= 1048576 {
                break;
            }
        }
    }
    layout.styles = formats.layout();
    finish(out, layout, partial)
}
type Styles<'a> = HashMap<&'a str, X<'a>>;
fn style_map(root: X<'_>) -> Styles<'_> {
    root.descendants()
        .filter(|&e| tag(e) == "style")
        .filter_map(|e| Some((attr(e, "name")?, e)))
        .collect()
}
fn style<'a>(el: X<'a>, styles: &Styles<'a>) -> Option<X<'a>> {
    styles.get(attr(el, "style-name")?).copied()
}
fn paragraph(
    el: X<'_>,
    styles: &Styles<'_>,
    slide: bool,
    out: &mut String,
    partial: &mut bool,
) -> Node {
    let mut para = n("p");
    let mut run = n("rPr");
    let mut props = n("pPr");
    let heading = tag(el) == "h";
    let mut bold = heading;
    let mut font = if heading {
        Some(20)
    } else if slide {
        Some(22)
    } else {
        None
    };
    if let Some(st) = style(el, styles) {
        for prop in st.children().filter(|e| e.is_element()).take(16) {
            if let Some(s) = attr(prop, "font-size").and_then(length) {
                font = Some((s / 12700).clamp(6, 120));
            }
            if attr(prop, "font-weight") == Some("bold") {
                bold = true;
            }
            if let Some(color) = attr(prop, "color")
                .and_then(|s| s.strip_prefix('#'))
                .filter(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            {
                run.c.push(if slide {
                    n("solidFill").kids(vec![n("srgbClr").prop("val", color)])
                } else {
                    n("color").prop("val", color)
                });
            }
            if let Some(al) = attr(prop, "text-align") {
                if slide {
                    props = props.prop(
                        "algn",
                        match al {
                            "center" => "ctr",
                            "end" | "right" => "r",
                            _ => "l",
                        },
                    );
                } else {
                    props.c.push(n("jc").prop(
                        "val",
                        match al {
                            "end" => "right",
                            "justify" => "both",
                            a => a,
                        },
                    ));
                }
            }
            if attr(prop, "break-before") == Some("page") {
                props.c.push(n("pageBreakBefore"));
            }
        }
    }
    if bold {
        if slide {
            run = run.prop("b", "1");
        } else {
            run.c.push(n("b"));
        }
    }
    if let Some(pt) = font {
        if slide {
            run = run.prop("sz", pt * 100);
        } else {
            run.c.push(n("sz").prop("val", pt * 2));
        }
    }
    let mut v = value(el, partial);
    if el.ancestors().any(|a| tag(a) == "list-item") {
        v.insert_str(0, "• ");
    }
    v = v.replace('\x0c', " ");
    out.push_str(&v);
    out.push('\n');
    para.c = vec![props, n("r").kids(vec![run, text(&v)])];
    para
}
fn picture<R: Read + Seek>(
    image: X<'_>,
    bundle: &mut Bundle<R>,
    publish: &mut Publish<'_>,
) -> Option<(String, String)> {
    let path = attr(image, "href")?.trim_start_matches("./");
    if !path.starts_with("Pictures/")
        || !matches!(
            path.rsplit('.').next()?.to_ascii_lowercase().as_str(),
            "png" | "jpg" | "jpeg"
        )
    {
        return None;
    }
    publish(&bundle.part(path, 2 << 20)?)
}
fn frame_rect(f: X<'_>) -> [i64; 4] {
    [
        dim(f, "x", 0),
        dim(f, "y", 0),
        dim(f, "width", 4572000),
        dim(f, "height", 1371600),
    ]
}
fn slide_size<R: Read + Seek>(bundle: &mut Bundle<R>, master: Option<&str>) -> (i64, i64) {
    let mut size = || -> Option<(i64, i64)> {
        let data = bundle.xml("styles.xml")?;
        let doc = xml(&data)?;
        let named = doc
            .descendants()
            .find(|&el| tag(el) == "master-page" && attr(el, "name") == master)
            .and_then(|el| attr(el, "page-layout-name"));
        let e = doc.descendants().find(|&e| {
            tag(e) == "page-layout-properties"
                && attr(e, "page-width").is_some()
                && named.is_none_or(|name| e.parent().and_then(|p| attr(p, "name")) == Some(name))
        })?;
        Some((
            dim(e, "page-width", 12192000),
            dim(e, "page-height", 6858000),
        ))
    };
    size().unwrap_or((12192000, 6858000))
}
pub(super) fn read<R: Read + Seek>(
    family: &str,
    bundle: &mut Bundle<R>,
    publish: &mut Publish<'_>,
) -> Option<Output> {
    let data = bundle.xml("content.xml")?;
    let doc = xml(&data)?;
    let body = doc
        .root_element()
        .children()
        .find(|&x| tag(x) == "body")?
        .children()
        .find(|x| x.is_element())?;
    match (family, tag(body)) {
        ("ods", "spreadsheet") => return sheets(body, bundle.active),
        ("odp", "presentation") | ("odt", "text") => {}
        _ => return None,
    }
    let styles = style_map(doc.root());
    let mut layout = OfficeLayout::default();
    let mut out = String::new();
    let mut partial = false;
    let mut count = 0;
    let mut images = 0;
    if family == "odp" {
        let master = body
            .children()
            .find(|&x| tag(x) == "page" && visible(x))
            .and_then(|page| attr(page, "master-page-name"));
        let (w, h) = slide_size(bundle, master);
        layout.styles.push(size_node(w, h));
        'slides: for el in body.children().filter(|&x| tag(x) == "page" && visible(x)) {
            if !(bundle.active)() {
                return None;
            }
            if layout.pages.len() >= MAX_PAGES {
                partial = true;
                break;
            }
            if !layout.pages.is_empty() {
                out.push('\x0c');
            }
            layout.pages.push(n(""));
            let page = layout.pages.last_mut()?;
            for frame in el.descendants().filter(|&e| {
                matches!(tag(e), "frame" | "custom-shape" | "rect" | "ellipse") && visible(e)
            }) {
                let rect = frame_rect(frame);
                let mut paras = Vec::new();
                for item in frame
                    .descendants()
                    .filter(|&e| visible(e) && matches!(tag(e), "image" | "p" | "h"))
                {
                    count += 1;
                    if count > MAX_NODES / 6 || out.len() > MAX_TEXT {
                        partial = true;
                        break 'slides;
                    }
                    if tag(item) == "image" {
                        images += 1;
                        if let Some(pair) = (images <= 48)
                            .then(|| picture(item, bundle, publish))
                            .flatten()
                        {
                            page.c.push(slide_picture(rect, pair));
                        } else {
                            partial = true;
                        }
                    } else {
                        paras.push(paragraph(item, &styles, true, &mut out, &mut partial));
                    }
                }
                if !paras.is_empty() {
                    page.c.push(shape(rect, paras));
                }
            }
        }
    } else {
        let mut page = n("");
        for el in body
            .descendants()
            .filter(|&x| matches!(tag(x), "h" | "p" | "table" | "image") && visible(x))
        {
            if !(bundle.active)() {
                return None;
            }
            if el
                .ancestors()
                .skip(1)
                .any(|a| matches!(tag(a), "table" | "p" | "h"))
            {
                continue;
            }
            if count > MAX_NODES / 5 || out.len() > MAX_TEXT {
                partial = true;
                break;
            }
            count += 1;
            if tag(el) == "table" {
                let mut table = n("tbl");
                for row in el
                    .descendants()
                    .filter(|&x| tag(x) == "table-row" && visible(x))
                {
                    if table.c.len() >= 512 {
                        partial = true;
                        break;
                    }
                    let mut tr = n("tr");
                    for cell in row
                        .children()
                        .filter(|&x| tag(x) == "table-cell" && visible(x))
                    {
                        if tr.c.len() >= 64 {
                            partial = true;
                            break;
                        }
                        count += 1;
                        if count > MAX_NODES / 5 || out.len() > MAX_TEXT {
                            partial = true;
                            break;
                        }
                        let span = number(cell, "number-columns-spanned").min(64);
                        let props = n("tcPr").kids(vec![n("gridSpan").prop("val", span)]);
                        let v = value(cell, &mut partial);
                        out.push_str(&v);
                        out.push('\t');
                        tr.c.push(
                            n("tc")
                                .kids(vec![props, n("p").kids(vec![n("r").kids(vec![text(&v)])])]),
                        );
                    }
                    out.push('\n');
                    table.c.push(tr);
                }
                page.c.push(table);
            } else {
                let mut p = if tag(el) == "image" {
                    n("p")
                } else {
                    paragraph(el, &styles, false, &mut out, &mut partial)
                };
                for image in el
                    .descendants()
                    .filter(|&x| tag(x) == "image" && visible(x))
                {
                    images += 1;
                    if let Some(pair) = (images <= 48)
                        .then(|| picture(image, bundle, publish))
                        .flatten()
                    {
                        let [_, _, w, h] = frame_rect(image.parent()?);
                        p.c.push(inline_picture(w, h, pair));
                    } else {
                        partial = true;
                    }
                }
                page.c.push(p);
            }
        }
        layout.pages.push(page);
    }
    finish(out, layout, partial)
}
