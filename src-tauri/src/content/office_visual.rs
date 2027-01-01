//! Read-only layout projection. Only follow typed, internal package relationships.
//! Never expose XML, relationship targets, links, hidden text or arbitrary ZIP entries.
use super::{office_layout::walk, *};
use serde::{Deserialize, Serialize};
mod graphics;
mod numbering;
mod paging;
pub(crate) use paging::{OfficeAsset, OfficePage};
mod pictures;
pub(crate) mod portable;
mod presentation;
mod vector;
mod word;
mod word_segments;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfficeLayout {
    pages: Vec<Node>,
    styles: Vec<Node>,
    #[serde(default)]
    incomplete: bool,
    #[serde(default, rename = "slideTokens", skip_serializing_if = "Vec::is_empty")]
    pub(crate) slide_tokens: Vec<String>,
    #[serde(default, rename = "wordTokens", skip_serializing_if = "Vec::is_empty")]
    pub(crate) word_tokens: Vec<String>,
    // Bound to the current preview generation. Never serialize ZIP names,
    // indices or read capabilities alongside the slide tree.
    #[serde(skip)]
    page_pictures: HashMap<String, OfficePicture>,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct OfficePicture {
    member: String,
    size: u64,
    pub(crate) mime: &'static str,
}

impl std::fmt::Debug for OfficePicture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("OfficePicture")
    }
}

impl OfficeLayout {
    pub(super) fn mark_partial(&mut self) {
        self.incomplete = true;
    }

    pub(crate) fn page_picture(&self, selector: &str) -> Option<OfficePicture> {
        self.page_pictures.get(selector).cloned()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Node {
    k: String,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    a: HashMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    c: Vec<Node>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    t: String,
}

fn invalid() -> DbError {
    DbError::Validation("content_office_layout_invalid".into())
}

fn allowed(kind: &str) -> bool {
    matches!(
        kind,
        "p" | "r"
            | "t"
            | "br"
            | "tab"
            | "cr"
            | "pPr"
            | "rPr"
            | "pStyle"
            | "jc"
            | "spacing"
            | "ind"
            | "b"
            | "i"
            | "u"
            | "sz"
            | "rFonts"
            | "color"
            | "highlight"
            | "shd"
            | "strike"
            | "sectPr"
            | "pgSz"
            | "pgMar"
            | "titlePg"
            | "headerReference"
            | "footerReference"
            | "vAlign"
            | "pgNumType"
            | "pageBreakBefore"
            | "lastRenderedPageBreak"
            | "tbl"
            | "tr"
            | "tc"
            | "gridCol"
            | "tcW"
            | "tcPr"
            | "gridSpan"
            | "tblGrid"
            | "tblPr"
            | "trPr"
            | "trHeight"
            | "vMerge"
            | "tblHeader"
            | "style"
            | "basedOn"
            | "docDefaults"
            | "rPrDefault"
            | "pPrDefault"
            | "numPr"
            | "ilvl"
            | "numId"
            | "inline"
            | "anchor"
            | "extent"
            | "blip"
            | "srcRect"
            | "sldSz"
            | "sp"
            | "grpSp"
            | "pic"
            | "spPr"
            | "xfrm"
            | "txXfrm"
            | "off"
            | "ext"
            | "chOff"
            | "chExt"
            | "txBody"
            | "bodyPr"
            | "solidFill"
            | "srgbClr"
            | "schemeClr"
            | "latin"
            | "ea"
            | "ph"
            | "bg"
            | "bgPr"
            | "graphicFrame"
            | "chart"
            | "relIds"
            | "cxnSp"
            | "headEnd"
            | "tailEnd"
            | "prstDash"
            | "gradFill"
            | "gs"
            | "lin"
            | "buAutoNum"
            | "normAutofit"
            | "custGeom"
            | "path"
            | "moveTo"
            | "lnTo"
            | "cubicBezTo"
            | "quadBezTo"
            | "close"
            | "pt"
            | "defRPr"
            | "prstGeom"
            | "aStyle"
            | "col"
            | "row"
            | "c"
            | "mergeCell"
            | "drawing"
            | "absoluteAnchor"
            | "pos"
            | "oneCellAnchor"
            | "twoCellAnchor"
            | "from"
            | "to"
            | "colOff"
            | "rowOff"
            | "workbookPr"
            | "numFmt"
            | "cellXfs"
            | "xf"
            | "fills"
            | "fill"
            | "patternFill"
            | "fgColor"
            | "fonts"
            | "font"
            | "alignment"
            | "sheetFormatPr"
            | "sheetView"
            | "pane"
            | "borders"
            | "border"
            | "left"
            | "right"
            | "top"
            | "bottom"
            | "name"
            | "grpSpPr"
            | "ln"
            | "noFill"
            | "alpha"
            | "alphaModFix"
            | "lumMod"
            | "lumOff"
            | "shade"
            | "tint"
            | "fillRef"
            | "lnRef"
            | "fontRef"
            | "buChar"
            | "buNone"
            | "spcBef"
            | "spcAft"
            | "lnSpc"
            | "spcPts"
            | "spcPct"
            | "titleStyle"
            | "bodyStyle"
            | "lstStyle"
            | "lvl1pPr"
            | "lvl2pPr"
            | "lvl3pPr"
            | "lvl4pPr"
            | "lvl5pPr"
            | "lvl6pPr"
            | "lvl7pPr"
            | "lvl8pPr"
            | "lvl9pPr"
            | "Relationship"
    )
}

fn safe_attribute(key: &str) -> bool {
    matches!(
        key,
        "val"
            | "type"
            | "styleId"
            | "w"
            | "h"
            | "cx"
            | "cy"
            | "x"
            | "y"
            | "left"
            | "right"
            | "top"
            | "bottom"
            | "header"
            | "footer"
            | "start"
            | "before"
            | "after"
            | "line"
            | "firstLine"
            | "hanging"
            | "lineRule"
            | "ascii"
            | "eastAsia"
            | "fill"
            | "color"
            | "embed"
            | "id"
            | "idx"
            | "sz"
            | "b"
            | "i"
            | "u"
            | "algn"
            | "anchor"
            | "prst"
            | "lvl"
            | "useBgFill"
            | "amt"
            | "typeface"
            | "l"
            | "t"
            | "r"
            | "s"
            | "min"
            | "max"
            | "width"
            | "ht"
            | "ref"
            | "date1904"
            | "numFmtId"
            | "formatCode"
            | "fontId"
            | "fillId"
            | "horizontal"
            | "rgb"
            | "hidden"
            | "vertAlign"
            | "defaultColWidth"
            | "defaultRowHeight"
            | "showGridLines"
            | "xSplit"
            | "ySplit"
            | "state"
            | "borderId"
            | "style"
            | "vertical"
            | "wrapText"
            | "indent"
            | "theme"
            | "indexed"
            | "tint"
            | "patternType"
            | "lIns"
            | "tIns"
            | "rIns"
            | "bIns"
            | "marL"
            | "marR"
            | "marT"
            | "marB"
            | "char"
            | "flipH"
            | "flipV"
            | "gridSpan"
            | "rowSpan"
            | "hMerge"
            | "vMerge"
            | "rot"
            | "vert"
            | "baseline"
            | "startAt"
            | "spc"
            | "numCol"
            | "spcCol"
            | "fontScale"
            | "rtl"
            | "pos"
            | "ang"
            | "wrap"
            | "Id"
            | "Type"
            | "Target"
            | "TargetMode"
    )
}

// Only the drawing's own positioning records may supply text outside a run.
// Use direct parents so unrelated extension and chart elements cannot become
// placement instructions or expose arbitrary text to the renderer.
fn word_position(parent: &str, kind: &str) -> bool {
    match parent {
        "pPr" => kind == "keepNext",
        "anchor" => matches!(
            kind,
            "positionH"
                | "positionV"
                | "wrapNone"
                | "wrapSquare"
                | "wrapTight"
                | "wrapThrough"
                | "wrapTopAndBottom"
        ),
        "positionH" | "positionV" => matches!(kind, "align" | "posOffset"),
        "wrapTight" | "wrapThrough" => kind == "wrapPolygon",
        "wrapPolygon" => matches!(kind, "start" | "lineTo"),
        _ => false,
    }
}

fn placement_attr(kind: &str, key: &str) -> bool {
    match kind {
        "anchor" => matches!(key, "distL" | "distT" | "distR" | "distB" | "behindDoc"),
        "positionH" | "positionV" => key == "relativeFrom",
        _ => false,
    }
}

fn parse(xml: &[u8], sheet: bool, links: bool, active: &dyn Fn() -> bool) -> Result<Node, DbError> {
    parse_nodes(xml, sheet, links, active, None)
}

fn parse_nodes(
    xml: &[u8],
    sheet: bool,
    links: bool,
    active: &dyn Fn() -> bool,
    story: Option<&str>,
) -> Result<Node, DbError> {
    // Some workbooks style tens of thousands of trailing empty cells.
    // Keep the row geometry for drawings and frozen panes, but do not spend
    // the bounded layout on styles after the last row with cell content.
    let mut last_content = usize::MAX;
    if sheet && xml.len() > 128 * 1024 {
        let mut row = 0;
        last_content = 0;
        walk(xml, active, |event, _| {
            if let Event::Start(e) = event {
                match e.local_name().as_ref() {
                    b"row" => row += 1,
                    b"c" => last_content = row,
                    _ => {}
                }
            }
            Ok(())
        })?;
    }
    let mut row = 0;
    let mut fields = word::PageFields::default();
    let mut root_seen = false;
    let mut stack = vec![Node::default()];
    let mut skip = None;
    let mut svg_list = false;
    let mut svg_ext = false;
    let mut budget = 24_000usize;
    walk(xml, active, |event, depth| {
        // The layout is recursive in memory and on the wire. The independent
        // plain-text reader remains available for deeply nested documents.
        if depth > 48 {
            return Err(invalid());
        }
        if let Some(limit) = skip {
            // An Office SVG alternative lives inside the otherwise ignored
            // extension list. Retain only its local relationship id, never
            // the extension content or any other nested drawing.
            if svg_list {
                if depth == limit + 1 && matches!(event, Event::Start(_) | Event::End(_)) {
                    svg_ext = matches!(&event,Event::Start(e) if e.local_name().as_ref()==b"ext");
                }
                if let (Some(blip), Event::Empty(e) | Event::Start(e)) = (stack.last_mut(), &event)
                {
                    let parent = if matches!(event, Event::Start(_)) {
                        depth - 1
                    } else {
                        depth
                    };
                    if svg_ext
                        && parent == limit + 1
                        && e.name().as_ref() == b"asvg:svgBlip"
                        && super::office_layout::attr(e, b"xmlns:asvg")?.as_deref()
                            == Some("http://schemas.microsoft.com/office/drawing/2016/SVG/main")
                    {
                        if let Some(id) =
                            super::office_layout::attr(e, b"r:embed")?.filter(|s| s.len() <= 128)
                        {
                            blip.a.insert("svgAlt".into(), id);
                        }
                    }
                }
            }
            fields.collect(&event)?;
            if matches!(event, Event::End(_)) && depth == limit {
                fields.reading = false;
                svg_ext = false;
                svg_list = false;
                skip = None;
            }
            return Ok(());
        }
        match event {
            Event::Start(ref e) | Event::Empty(ref e) => {
                let key = e.local_name();
                let kind = std::str::from_utf8(key.as_ref()).map_err(|_| invalid())?;
                let open = matches!(event, Event::Start(_));
                if sheet && open && kind == "row" {
                    row += 1;
                }
                if sheet && !open && kind == "c" && row > last_content {
                    return Ok(());
                }
                if let Some(root) = story {
                    if stack.len() == 1 {
                        if root_seen || root != kind {
                            return Err(invalid());
                        }
                        root_seen = true;
                    }
                    if !matches!(
                        root,
                        "numbering" | "chartSpace" | "drawing" | "dataModel" | "workbook"
                    ) && fields.handle(kind, e, stack.last_mut().ok_or_else(invalid)?)?
                    {
                        budget = budget.checked_sub(1).ok_or_else(invalid)?;
                        if open {
                            skip = Some(depth);
                        } else {
                            fields.reading = false;
                        }
                        return Ok(());
                    }
                }
                if matches!(
                    kind,
                    "del"
                        | "moveFrom"
                        | "instrText"
                        | "delText"
                        | "Fallback"
                        | "fallback"
                        | "extLst"
                        | "rPrChange"
                        | "pPrChange"
                        | "sectPrChange"
                        | "hidden"
                        | "object"
                        | "oleObj"
                        | "script"
                        | "customXmlPr"
                        | "sdtPr"
                        | "comment"
                ) && !(story == Some("dataModel") && kind == "extLst")
                {
                    if open {
                        svg_list = kind == "extLst"
                            && !sheet
                            && !links
                            && story.is_none()
                            && stack.last().is_some_and(|n| n.k == "blip");
                        skip = Some(depth);
                    }
                    return Ok(());
                }
                let mut node = Node::default();
                if !sheet && !links && story.is_none() {
                    presentation::properties(kind, e, &mut stack, &mut budget)?;
                }
                if matches!(kind, "vanish" | "webHidden" | "specVanish") {
                    let hidden = !super::office_layout::attr(e, b"w:val")?
                        .is_some_and(|v| matches!(v.as_str(), "0" | "false" | "off"));
                    if hidden {
                        if let Some(run) = stack.iter_mut().rev().find(|n| n.k == "r") {
                            run.k = "omit".into();
                        }
                    }
                }
                let list_element = story == Some("numbering")
                    && matches!(
                        kind,
                        "abstractNum"
                            | "lvl"
                            | "start"
                            | "lvlText"
                            | "num"
                            | "abstractNumId"
                            | "lvlOverride"
                            | "startOverride"
                    );
                let placement = !sheet
                    && !links
                    && matches!(story, None | Some("hdr" | "ftr"))
                    && stack
                        .last()
                        .is_some_and(|parent| word_position(&parent.k, kind));
                if (allowed(kind)
                    || placement
                    || list_element
                    || graphics::private_kind(story, kind))
                    && (kind == "Relationship") == links
                {
                    budget = budget.checked_sub(1).ok_or_else(invalid)?;
                    node.k = kind.into();
                    for attr in e.attributes() {
                        let attr = attr.map_err(|_| invalid())?;
                        if attr.key.as_ref().starts_with(b"xmlns") {
                            continue;
                        }
                        let local = attr.key.local_name();
                        let key = std::str::from_utf8(local.as_ref()).map_err(|_| invalid())?;
                        let list_attribute =
                            list_element && matches!(key, "abstractNumId" | "numId" | "ilvl");
                        if (!safe_attribute(key)
                            && !placement_attr(kind, key)
                            && !list_attribute
                            && !graphics::private_attr(story, kind, key))
                            || (!links && matches!(key, "Target" | "Type" | "TargetMode" | "Id"))
                            || attr.value.len() > 256
                        {
                            continue;
                        }
                        let s = std::str::from_utf8(&attr.value).map_err(|_| invalid())?;
                        node.a.insert(
                            key.to_owned(),
                            unescape_xml(s).map_err(|_| invalid())?.into_owned(),
                        );
                    }
                }
                if open {
                    stack.push(node);
                } else if !node.k.is_empty() && !matches!(node.k.as_str(), "posOffset" | "align") {
                    stack.last_mut().ok_or_else(invalid)?.c.push(node);
                }
            }
            Event::End(_) => {
                let mut node = stack.pop().ok_or_else(invalid)?;
                if matches!(node.k.as_str(), "posOffset" | "align") {
                    if !node.c.is_empty() {
                        return Ok(());
                    }
                    node.t = match (node.k.as_str(), node.t.trim()) {
                        ("posOffset", raw) => match raw.parse::<i32>() {
                            Ok(v) => v.to_string(),
                            Err(_) => return Ok(()),
                        },
                        (
                            "align",
                            v @ ("top" | "bottom" | "center" | "left" | "right" | "inside"
                            | "outside"),
                        ) => v.into(),
                        _ => return Ok(()),
                    };
                }
                let parent = stack.last_mut().ok_or_else(invalid)?;
                if node.k.is_empty() {
                    parent.c.extend(node.c);
                } else if node.k != "omit" {
                    parent.c.push(node);
                }
            }
            _ => {
                let n = stack.last_mut().ok_or_else(invalid)?;
                if (!sheet && matches!(n.k.as_str(), "t" | "posOffset" | "align"))
                    || (story == Some("chartSpace")
                        && matches!(n.k.as_str(), "f" | "v" | "formatCode" | "pt"))
                    || (story == Some("workbook") && n.k == "definedName")
                    || (sheet
                        && matches!(n.k.as_str(), "col" | "row" | "colOff" | "rowOff")
                        && n.a.is_empty())
                {
                    match event {
                        Event::Text(t) => n.t.push_str(&t.xml10_content().map_err(|_| invalid())?),
                        Event::CData(t) => {
                            n.t.push_str(std::str::from_utf8(&t).map_err(|_| invalid())?)
                        }
                        Event::GeneralRef(t) => {
                            let escaped = format!("&{};", t.decode().map_err(|_| invalid())?);
                            n.t.push_str(&unescape_xml(&escaped).map_err(|_| invalid())?);
                        }
                        _ => {}
                    }
                }
            }
        }
        Ok(())
    })?;
    if story.is_some() && !root_seen {
        return Err(invalid());
    }
    stack.pop().ok_or_else(invalid)
}

pub(super) type ImagePublisher<'a> = dyn FnMut(&[u8]) -> Option<(String, String)> + 'a;

pub(super) struct Projection<'a> {
    pub data: Option<OfficeLayout>,
    pub publish: &'a mut ImagePublisher<'a>,
}
struct Parts<'a, 'b> {
    read: &'a mut dyn FnMut(&str) -> Option<Vec<u8>>,
    active: &'a dyn Fn() -> bool,
    publish: &'a mut ImagePublisher<'b>,
    assets: HashMap<String, (String, String)>,
    pending_pictures: Vec<pictures::Source>,
    paged_word: bool,
    drawings: pictures::Drawings,
    incomplete: bool,
    attempts: usize,
    references: usize,
    graphics: usize,
    sheet_values: graphics::SheetValues,
    chart_sources: graphics::ChartSources,
}
type Links = HashMap<String, (String, String)>;

fn internal_target(part: &str, target: &str) -> Option<String> {
    if target.contains(['\\', ':', '%', '?', '#']) || target.starts_with("//") {
        return None;
    }
    let mut dirs = if target.starts_with('/') {
        vec![]
    } else {
        part.rsplit_once('/')?.0.split('/').collect()
    };
    for seg in target.trim_start_matches('/').split('/') {
        match seg {
            ".." => {
                dirs.pop()?;
            }
            "." => {}
            "" => return None,
            _ => dirs.push(seg),
        }
    }
    Some(dirs.join("/"))
}

impl Parts<'_, '_> {
    fn links(&mut self, part: &str) -> Links {
        let Some((parent, name)) = part.rsplit_once('/') else {
            return Links::new();
        };
        let Some(xml) = (self.read)(&format!("{parent}/_rels/{name}.rels")) else {
            return Links::new();
        };
        let Ok(root) = parse(&xml, false, true, self.active) else {
            return Links::new();
        };
        let mut links = Links::new();
        for rel in root.c {
            if rel
                .a
                .get("TargetMode")
                .is_some_and(|s| !s.eq_ignore_ascii_case("internal"))
            {
                continue;
            }
            let (Some(id), Some(ty), Some(target)) =
                (rel.a.get("Id"), rel.a.get("Type"), rel.a.get("Target"))
            else {
                continue;
            };
            if let Some(name) = internal_target(part, target) {
                let kind = ty.rsplit('/').next().unwrap_or_default().to_string();
                if links.insert(id.clone(), (kind, name)).is_some() {
                    return Links::new();
                }
            }
        }
        links
    }
    fn image(&mut self, path: &str) -> Option<(String, String)> {
        // Bound webview image instances even if one relationship is repeated.
        self.references += 1;
        if self.references > 64 {
            return None;
        }
        if let Some(pair) = self.assets.get(path) {
            return Some(pair.clone());
        }
        if path.starts_with("ppt/media/")
            && path.rsplit_once('.').is_some_and(|(_, extension)| {
                matches!(
                    extension.to_ascii_lowercase().as_str(),
                    "emf" | "wmf" | "svg" | "mp4"
                )
            })
        {
            return None;
        }
        self.attempts += 1;
        if self.attempts > 16 || !(self.active)() {
            return None;
        }
        let bytes = (self.read)(path)?;
        let pair = (self.publish)(&bytes)?;
        self.assets.insert(path.into(), pair.clone());
        Some(pair)
    }
    fn publish_picture(&mut self, node: &mut Node, path: Option<&str>) {
        if let Some((token, mime)) = path.and_then(|p| self.image(p)) {
            node.a.insert("token".into(), token);
            node.a.insert("mime".into(), mime);
        } else {
            self.incomplete = true;
        }
    }
    fn attach(&mut self, node: &mut Node, links: &Links, root: &str, drawings: bool) {
        if matches!(node.k.as_str(), "chart" | "relIds") {
            self.attach_graphic(node, links, root, drawings);
            return;
        }
        if node.k == "blip" {
            let path = node
                .a
                .remove("embed")
                .and_then(|id| links.get(&id))
                .filter(|(k, p)| k == "image" && p.starts_with(&format!("{root}/media/")))
                .map(|(_, p)| p);
            if root == "ppt"
                || root == "word" && self.paged_word
                || path.is_some_and(|key| pictures::is_vector(key))
            {
                self.defer_picture(node, path, links);
            } else {
                node.a.clear();
                self.publish_picture(node, path.map(String::as_str));
            }
        } else if node.k == "drawing" && root == "xl" && drawings {
            if let Some((_, part)) =
                node.a
                    .get("id")
                    .and_then(|id| links.get(id))
                    .filter(|(k, p)| {
                        k == "drawing" && p.starts_with("xl/drawings/") && p.ends_with(".xml")
                    })
            {
                if let Some(mut drawing) =
                    (self.read)(part).and_then(|xml| parse(&xml, true, false, self.active).ok())
                {
                    let refs = self.links(part);
                    // A nested drawing relationship cannot recurse through the package.
                    self.attach(&mut drawing, &refs, "xl", false);
                    node.c = drawing.c;
                    return;
                }
            }
            self.incomplete = true;
            return;
        }
        for n in &mut node.c {
            self.attach(n, links, root, drawings);
        }
    }
}
impl Projection<'_> {
    #[cfg(test)]
    pub(super) fn collect(
        &mut self,
        family: &str,
        parts: &[String],
        xmls: &[Vec<u8>],
        sheet_text: &str,
        read: impl FnMut(&str) -> Option<Vec<u8>>,
        active: &dyn Fn() -> bool,
    ) -> Option<OfficeLayout> {
        self.collect_sized(
            (family, &HashMap::new(), false),
            parts,
            xmls,
            sheet_text,
            read,
            active,
        )
    }
    pub(super) fn collect_sized(
        &mut self,
        (family, picture_sizes, single_page): (&str, &HashMap<String, u64>, bool),
        parts: &[String],
        xmls: &[Vec<u8>],
        sheet_text: &str,
        mut read: impl FnMut(&str) -> Option<Vec<u8>>,
        active: &dyn Fn() -> bool,
    ) -> Option<OfficeLayout> {
        const MAX_LAYOUT_PAGES: usize = 80;
        let slides_only = family == "pptx" && (single_page || parts.len() > 1);
        let paged_word = family == "docx" && single_page;
        if parts.len() != xmls.len()
            || parts.is_empty()
            || (!slides_only && parts.len() > MAX_LAYOUT_PAGES)
        {
            return None;
        }
        let mut source = Parts {
            read: &mut read,
            active,
            publish: self.publish,
            assets: HashMap::new(),
            pending_pictures: Vec::new(),
            paged_word,
            drawings: Default::default(),
            incomplete: paged_word || parts.len() > MAX_LAYOUT_PAGES,
            attempts: 0,
            references: 0,
            graphics: 0,
            sheet_values: Default::default(),
            chart_sources: Default::default(),
        };
        let (root, style) = match family {
            "docx" => ("word", "word/styles.xml"),
            "pptx" => ("ppt", "ppt/presentation.xml"),
            "xlsx" => ("xl", "xl/styles.xml"),
            _ => return None,
        };
        let mut styles = read_style(&mut source, style, active);
        if family == "xlsx" {
            if let Some(book) = (source.read)("xl/workbook.xml")
                .and_then(|xml| parse_nodes(&xml, false, false, active, Some("workbook")).ok())
            {
                source.chart_sources = graphics::ChartSources::from_workbook(&book);
                for mut props in book.c.into_iter().filter(|n| n.k == "workbookPr") {
                    props.c.clear();
                    styles.push(props);
                }
            }
            presentation::workbook(&mut source, &mut styles);
        }
        if family == "pptx" {
            styles.retain(|n| n.k == "sldSz");
        }
        let mut slides = presentation::Slides::default();
        let mut pages = Vec::new();
        let mut budget = 1024 * 1024usize;
        let mut templates = Vec::new();
        let plain = || Node {
            a: HashMap::from([("type".into(), "textOnly".into())]),
            ..Node::default()
        };
        let marker_cost = serde_json::to_vec(&plain()).ok()?.len();
        let mut sheets = sheet_text.split('\u{c}');
        for (part, xml) in parts.iter().zip(xmls).take(MAX_LAYOUT_PAGES) {
            let Ok(mut doc) = parse(xml, family == "xlsx", false, active) else {
                if !slides_only || !active() {
                    return None;
                }
                source.incomplete = true;
                pages.push(plain());
                continue;
            };
            let refs = source.links(part);
            if family == "xlsx" {
                source.sheet_values =
                    graphics::SheetValues::new(sheets.next().unwrap_or_default(), &doc);
            }
            source.attach(&mut doc, &refs, root, true);
            if family == "docx" {
                word::attach_margins(&mut source, &mut doc, &refs);
                numbering::attach(&mut source, &doc, &refs, &mut styles);
            }
            if family == "pptx" {
                presentation::compact_slide(&mut doc);
                // Resolve slide-owned pictures and diagrams before reading
                // decorative templates, which share the expansion quota.
                let mut refs = refs;
                refs.retain(|_, (kind, _)| kind == "slideLayout");
                templates.push((pages.len(), refs));
            }
            pages.push(doc);
        }
        if slides_only {
            source.prepare_unpaired(picture_sizes);
        }
        for (index, refs) in templates {
            slides.attach(&mut source, &mut pages[index], &refs, &mut styles);
        }
        let mut costs = Vec::new();
        for (index, page) in pages.iter().enumerate() {
            let size = serde_json::to_vec(page).ok()?.len();
            if slides_only {
                costs.push((size, index));
            } else {
                budget = budget.checked_sub(size)?;
            }
        }
        let mut remaining = budget.checked_sub(serde_json::to_vec(&styles).ok()?.len())?;
        if slides_only {
            // Keep the most pages that fit, with room for the picture selectors.
            // Text keeps the original order, including gaps in the layout.
            let reserved = source.pending_pictures.len() * 100 + 128;
            let mut used = costs.iter().map(|&(size, _)| size).sum::<usize>() + pages.len() + 5;
            costs.sort_unstable_by_key(|&(size, index)| {
                (std::cmp::Reverse(size), std::cmp::Reverse(index))
            });
            for (size, index) in costs {
                if used + reserved <= remaining || size <= marker_cost {
                    break;
                }
                pages[index] = plain();
                used -= size - marker_cost;
                source.incomplete = true;
            }
            if pages
                .iter()
                .all(|p| p.a.get("type").is_some_and(|v| v == "textOnly"))
            {
                return None;
            }
            remaining = remaining.checked_sub(used)?;
        }
        let mut page_pictures = HashMap::new();
        if !source.pending_pictures.is_empty() {
            source.resolve_pictures(
                &mut pages,
                &mut styles,
                picture_sizes,
                remaining,
                &mut page_pictures,
                slides_only || paged_word,
            );
            // Charge the final token strings, not the smaller private slots.
            if serde_json::to_vec(&(&pages, &styles)).ok()?.len() > 1024 * 1024 {
                return None;
            }
        }
        Some(OfficeLayout {
            slide_tokens: Vec::new(),
            word_tokens: Vec::new(),
            page_pictures,
            pages,
            styles,
            incomplete: source.incomplete,
        })
    }
}

fn read_style(source: &mut Parts<'_, '_>, name: &str, active: &dyn Fn() -> bool) -> Vec<Node> {
    (source.read)(name)
        .and_then(|xml| parse(&xml, false, false, active).ok())
        .map(|n| n.c)
        .unwrap_or_default()
}

impl OfficeLayout {
    #[cfg(all(test, windows))]
    pub(crate) fn picture_tokens(&self) -> Vec<&str> {
        fn collect<'a>(n: &'a Node, tokens: &mut Vec<&'a str>) {
            if let Some(token) = n.a.get("token") {
                tokens.push(token);
            }
            for child in &n.c {
                collect(child, tokens);
            }
        }
        let mut tokens = Vec::new();
        for page in self.pages.iter().chain(&self.styles) {
            collect(page, &mut tokens);
        }
        tokens
    }

    pub(super) fn has_visual(&self) -> bool {
        fn visual(n: &Node) -> bool {
            n.a.contains_key("token")
                || n.k == "vector"
                // A blank form can consist entirely of bordered cells.
                || n.k == "tbl" && n.c.iter().any(|row| row.k == "tr" && row.c.iter().any(|cell| cell.k == "tc"))
                || matches!(n.k.as_str(), "chart" | "diagram") && !n.c.is_empty()
                || n.c.iter().any(visual)
        }
        self.pages.iter().any(visual) || presentation::drawn_slide(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn office_word_anchor_projects_only_scoped_position_values() {
        let input = br#"<w:p><w:pPr><w:keepNext/></w:pPr><wp:anchor distR="60" behindDoc="1">
            <wp:positionH relativeFrom="margin"><wp:posOffset> -9525 </wp:posOffset><wp:align>outside</wp:align></wp:positionH>
            <wp:positionV><wp:posOffset>2147483648</wp:posOffset><wp:align>private</wp:align></wp:positionV>
            <wp:wrapTight wrapText="left"><wp:wrapPolygon><wp:start x="0" y="5"/><wp:lineTo x="20" y="7"/></wp:wrapPolygon></wp:wrapTight>
        </wp:anchor><align>private</align><posOffset>98</posOffset></w:p>"#;
        let doc = parse(input, false, false, &|| true).unwrap();
        let p = &doc.c[0];
        assert_eq!(p.c.len(), 2);
        assert_eq!(p.c[0].c[0].k, "keepNext");
        let anchor = &p.c[1];
        assert_eq!(anchor.a["distR"], "60");
        assert_eq!(anchor.c[0].a["relativeFrom"], "margin");
        assert_eq!(anchor.c[0].c[0].t, "-9525");
        assert_eq!(anchor.c[0].c[1].t, "outside");
        assert!(anchor.c[1].c.is_empty());
        assert_eq!(anchor.c[2].c[0].c[1].a["x"], "20");
    }

    #[test]
    fn office_blank_table_is_visible_but_empty_structure_is_not() {
        for (xml, visible) in [
            ("<tbl><tr><tc><p/></tc></tr></tbl>", true),
            ("<tbl><tr/></tbl>", false),
            ("<del><tbl><tr><tc/></tr></tbl></del>", false),
        ] {
            let layout = OfficeLayout {
                pages: vec![parse(xml.as_bytes(), false, false, &|| true).unwrap()],
                ..Default::default()
            };
            assert_eq!(layout.has_visual(), visible);
        }
    }

    #[test]
    fn office_slide_relationships_precede_decorative_templates() {
        let names = [
            "ppt/slides/slide1.xml".into(),
            "ppt/slides/slide2.xml".into(),
        ];
        let mut template = false;
        let sizes = HashMap::from([
            ("ppt/media/end.jpg".into(), 123),
            ("ppt/media/only.svg".into(), 128),
        ]);
        let slide = br#"<sld><pic><blip r:embed="im"/></pic><pic><blip r:embed="v"/></pic></sld>"#;
        let links = br#"<Relationships>
            <Relationship Id="im" Type="o/image" Target="../media/end.jpg"/>
            <Relationship Id="v" Type="o/image" Target="../media/only.svg"/>
        </Relationships>"#;
        let template_link = br#"<Relationships>
            <Relationship Id="a" Type="o/slideLayout" Target="../slideLayouts/slideLayout1.xml"/>
        </Relationships>"#;
        let icon = br#"<svg viewBox="0 0 10 10"><rect width="8" height="4"/></svg>"#;
        let read = |name: &str| match name {
            "ppt/slides/_rels/slide1.xml.rels" => Some(template_link.to_vec()),
            "ppt/slides/_rels/slide2.xml.rels" if !template => Some(links.to_vec()),
            "ppt/media/only.svg" if !template => Some(icon.to_vec()),
            "ppt/slideLayouts/slideLayout1.xml" => {
                template = true;
                None
            }
            "ppt/media/end.jpg" => panic!("must be loaded on demand"),
            _ => None,
        };
        let layout = Projection {
            data: None,
            publish: &mut |_| None,
        }
        .collect_sized(
            ("pptx", &sizes, false),
            &names,
            &[b"<sld/>".to_vec(), slide.to_vec()],
            "",
            read,
            &|| true,
        )
        .unwrap();
        assert!(template);
        assert_eq!(layout.page_pictures.len(), 1);
        let last = serde_json::to_string(&layout.pages[1]).unwrap();
        assert!(last.contains("preview-asset-slide-"));
        assert!(last.contains("vectorPath"));
    }

    #[test]
    fn office_overflow_stays_on_the_original_slide() {
        let mut xmls = vec![b"<sld><t>text</t></sld>".to_vec(); 82];
        xmls[1] = format!("<sld><t>{}</t></sld>", "x".repeat(1024 * 1024)).into_bytes();
        xmls[4] = format!("<sld>{}</sld>", "<p/>".repeat(24001)).into_bytes();
        let names = (1..=82)
            .map(|i| format!("ppt/slides/slide{i}.xml"))
            .collect::<Vec<_>>();
        let out = Projection {
            data: None,
            publish: &mut |_| None,
        }
        .collect("pptx", &names, &xmls, "", |_| None, &|| true)
        .unwrap();
        assert_eq!(out.pages.len(), 80);
        assert!(out.incomplete);
        for i in [1, 4] {
            assert_eq!(out.pages[i].a["type"], "textOnly");
        }
        for i in [0, 2, 3, 5, 79] {
            assert_eq!(out.pages[i].c[0].t, "text");
        }
        assert!(serde_json::to_vec(&out).unwrap().len() < 1024 * 1024);
    }

    #[test]
    fn office_pictures_require_internal_typed_references_and_omit_deleted_runs() {
        let xml = br#"<w:document xmlns:r="urn:rels"><w:body><w:p>
        <w:del><w:r><w:t>DELETED</w:t></w:r></w:del>
        <w:r><w:rPr><w:vanish/></w:rPr><w:t>HIDDEN</w:t></w:r>
        <w:r><w:t>Visible &amp; safe</w:t><w:drawing><wp:inline>
        <a:blip r:embed="i1"/><a:blip r:embed="i1"/><a:blip r:embed="i2"/>
        <a:blip r:embed="i3"/><a:blip r:embed="i4"/><a:blip r:link="i1"/>
        </wp:inline></w:drawing></w:r></w:p></w:body></w:document>"#;
        let rels=br#"<Relationships>
          <Relationship Id="i1" Target="media/ok.png" Type="urn:rels/image"/>
          <Relationship Id="i2" Target="https://outside.example/a" TargetMode="External" Type="urn:rels/image"/>
          <Relationship Id="i3" Target="media/not.png" Type="urn:rels/oleObject"/>
          <Relationship Id="i4" Target="media/../../private/a" Type="urn:rels/image"/>
          <Relationship Id="unreferenced" Target="media/b.png" Type="urn:rels/image"/>
        </Relationships>"#;
        let mut count = 0;
        let layout = Projection {
            data: None,
            publish: &mut |bytes| {
                assert_eq!(bytes, b"fixture");
                count += 1;
                Some(("opaque-token".into(), "image/png".into()))
            },
        }
        .collect(
            "docx",
            &["word/document.xml".into()],
            &[xml.to_vec()],
            "",
            |name| match name {
                "word/styles.xml" => None,
                "word/_rels/document.xml.rels" => Some(rels.to_vec()),
                "word/media/ok.png" => Some(b"fixture".to_vec()),
                _ => panic!("unexpected read {name}"),
            },
            &|| true,
        )
        .unwrap();
        assert_eq!(count, 1);
        assert!(layout.incomplete);
        let output = serde_json::to_string(&layout).unwrap();
        assert_eq!(output.matches("opaque-token").count(), 2);
        assert!(output.contains("Visible & safe"));
        for s in [
            "DELETED",
            "HIDDEN",
            "urn:rels",
            "outside.example",
            "media/",
            "private",
        ] {
            assert!(!output.contains(s));
        }
    }
}
