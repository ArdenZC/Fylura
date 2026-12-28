//! Read color slots, placeholder styles and static art used for local rendering.
//! Layout examples, notes, unused masters and external targets never enter the preview.
use super::super::office_layout::attr;
use super::*;

const SLOTS: [&str; 12] = [
    "lt1", "dk1", "lt2", "dk2", "accent1", "accent2", "accent3", "accent4", "accent5", "accent6",
    "hlink", "folHlink",
];

fn part<'a>(links: &'a Links, kind: &str, prefix: &str) -> Option<&'a str> {
    let mut matches = links.values().filter(|(k, path)| {
        k == kind
            && path
                .strip_prefix(prefix)
                .and_then(|name| name.strip_suffix(".xml"))
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|v| v.is_ascii_digit()))
    });
    let (_, path) = matches.next()?;
    matches.next().is_none().then_some(path)
}

// Themes also contain arbitrary extension trees, graphical samples and text.
// Keep only direct RGB (or system fallback) colors in the active scheme.
fn palette(source: &mut Parts<'_, '_>, links: &Links, prefix: &str) -> Vec<Node> {
    let Some(xml) = part(links, "theme", prefix).and_then(|p| (source.read)(p)) else {
        return vec![];
    };
    let mut slots = HashMap::new();
    let mut path = Vec::<String>::new();
    let result = walk(&xml, source.active, |event, _| {
        if let Event::Start(e) | Event::Empty(e) = &event {
            let local = e.local_name();
            let kind = std::str::from_utf8(local.as_ref()).map_err(|_| invalid())?;
            if let [theme, elements, colors, slot] = path.as_slice() {
                if theme == "theme"
                    && elements == "themeElements"
                    && colors == "clrScheme"
                    && SLOTS.contains(&slot.as_str())
                {
                    let color = match kind {
                        "srgbClr" => attr(e, b"val")?,
                        "sysClr" => attr(e, b"lastClr")?,
                        _ => None,
                    };
                    if let Some(rgb) =
                        color.filter(|s| s.len() == 6 && s.bytes().all(|x| x.is_ascii_hexdigit()))
                    {
                        slots.insert(slot.clone(), rgb);
                    }
                }
            }
            if matches!(event, Event::Start(_)) {
                path.push(kind.to_owned());
            }
        } else if matches!(event, Event::End(_)) {
            path.pop();
        }
        Ok(())
    });
    if result.is_err() {
        return vec![];
    }
    SLOTS
        .iter()
        .filter_map(|&key| {
            Some(Node {
                k: "themeColor".into(),
                a: HashMap::from([
                    ("type".into(), key.into()),
                    ("val".into(), slots.remove(key)?),
                ]),
                ..Default::default()
            })
        })
        .collect()
}

pub(super) fn workbook(source: &mut Parts<'_, '_>, styles: &mut Vec<Node>) {
    let links = source.links("xl/workbook.xml");
    styles.extend(palette(source, &links, "xl/theme/theme"));
}

#[derive(Default)]
pub(super) struct Slides {
    layouts: HashMap<String, String>,
    masters: HashMap<String, String>,
}

// Replace the verbose point tree only when the entire path can be written
// as literal integers. Never use XML text, guide names or raw SVG commands.
fn compact_path(path: &Node) -> Option<String> {
    use std::fmt::Write;
    if !path.t.is_empty() || path.c.first()?.k != "moveTo" || path.c.len() > 3000 {
        return None;
    }
    // Missing dimensions depend on the shape's final size. The renderer
    // checks the relative limits again after resolving that coordinate space.
    let limit = |key: &str| match path.a.get(key) {
        Some(value) => value
            .parse::<u64>()
            .ok()
            .filter(|v| *v > 0)
            .map(|v| v.min(1_000_000_000) * 10),
        None => Some(10_000_000_000),
    };
    let bounds = [("x", limit("w")?), ("y", limit("h")?)];
    let mut result = String::new();
    let mut tokens = 0;
    for segment in &path.c {
        let (command, points) = match segment.k.as_str() {
            "moveTo" => ('M', 1),
            "lnTo" => ('L', 1),
            "quadBezTo" => ('Q', 2),
            "cubicBezTo" => ('C', 3),
            "close" => ('Z', 0),
            _ => return None,
        };
        tokens += 1 + points * 2;
        if tokens > 3000 || segment.c.len() != points || !segment.t.is_empty() {
            return None;
        }
        if !result.is_empty() {
            result.push(' ');
        }
        result.push(command);
        for point in &segment.c {
            if point.k != "pt" || !point.c.is_empty() || !point.t.is_empty() {
                return None;
            }
            for (key, max) in bounds {
                let value = point.a.get(key)?.parse::<i64>().ok()?;
                if value.unsigned_abs() > max {
                    return None;
                }
                write!(&mut result, " {value}").ok()?;
            }
        }
        if result.len() > 32_768 {
            return None;
        }
    }
    Some(result)
}

// Local lists often repeat all nine default levels. A paragraph without a
// level uses lvl1pPr. Leave unexpected levels alone to preserve inheritance.
fn compact_text_body(body: &mut Node) {
    let mut used = [false; 9];
    for p in body.c.iter().filter(|p| p.k == "p") {
        let level =
            p.c.iter()
                .find(|n| n.k == "pPr")
                .and_then(|n| n.a.get("lvl"));
        let index = match level {
            Some(value) => match value.parse::<usize>() {
                Ok(i) if i < used.len() => i,
                _ => return,
            },
            None => 0,
        };
        used[index] = true;
    }
    for list in body.c.iter_mut().filter(|n| n.k == "lstStyle") {
        list.c.retain(|level| match level.k.as_bytes() {
            [b'l', b'v', b'l', n @ b'1'..=b'9', b'p', b'P', b'r'] => used[(n - b'1') as usize],
            _ => true,
        });
    }
    body.c
        .retain(|n| n.k != "lstStyle" || !n.c.is_empty() || !n.a.is_empty());
}

// Apply only to page-owned shapes and tables. Layout/master templates
// supply inherited defaults and are attached separately after this pass.
pub(super) fn compact_slide(node: &mut Node) {
    fn has_text(n: &Node) -> bool {
        (n.k == "t" && !n.t.is_empty()) || n.c.iter().any(has_text)
    }
    match node.k.as_str() {
        "layout" | "master" => return,
        "sp" => node
            .c
            .retain(|child| child.k != "txBody" || has_text(child)),
        "txBody" => return compact_text_body(node),
        "custGeom" => {
            for path in node.c.iter_mut().filter(|n| n.k == "path") {
                if let Some(encoded) = compact_path(path) {
                    path.c.clear();
                    path.t = encoded;
                }
            }
            return;
        }
        _ => (),
    }
    for child in &mut node.c {
        if matches!(
            child.k.as_str(),
            "sp" | "grpSp"
                | "pic"
                | "spPr"
                | "custGeom"
                | "graphicFrame"
                | "diagram"
                | "tbl"
                | "tr"
                | "tc"
                | "txBody"
        ) {
            compact_slide(child);
        }
    }
}

fn is_art(n: &Node) -> bool {
    matches!(n.k.as_str(), "pic" | "sp" | "grpSp" | "cxnSp") && !n.c.iter().any(|c| c.k == "ph")
}

pub(super) fn properties(
    kind: &str,
    e: &quick_xml::events::BytesStart<'_>,
    stack: &mut [Node],
    budget: &mut usize,
) -> Result<(), DbError> {
    match kind {
        "cNvPr" if matches!(attr(e, b"hidden")?.as_deref(), Some("1" | "true" | "on")) => {
            if let Some(shape) = stack.iter_mut().rev().find(|n| {
                matches!(
                    n.k.as_str(),
                    "pic" | "sp" | "grpSp" | "cxnSp" | "graphicFrame"
                )
            }) {
                shape.k = "omit".into();
            }
        }
        "sld" | "sldLayout"
            if stack.len() == 1
                && matches!(
                    attr(e, b"showMasterSp")?.as_deref(),
                    Some("false" | "0" | "off")
                ) =>
        {
            *budget = budget.checked_sub(1).ok_or_else(invalid)?;
            stack[0].c.push(Node {
                k: "hideMaster".into(),
                ..Default::default()
            });
        }
        "clrMap" | "overrideClrMapping" => {
            for key in [
                "bg1", "tx1", "bg2", "tx2", "accent1", "accent2", "accent3", "accent4", "accent5",
                "accent6",
            ] {
                if let Some(value) =
                    attr(e, key.as_bytes())?.filter(|v| SLOTS.contains(&v.as_str()))
                {
                    *budget = budget.checked_sub(1).ok_or_else(invalid)?;
                    stack.last_mut().ok_or_else(invalid)?.c.push(Node {
                        k: "mapColor".into(),
                        a: HashMap::from([("type".into(), key.into()), ("val".into(), value)]),
                        ..Default::default()
                    });
                }
            }
        }
        _ => {}
    }
    Ok(())
}

fn child<'a>(node: &'a Node, kind: &str) -> Option<&'a Node> {
    node.c.iter().find(|n| n.k == kind)
}

fn has_picture(node: &Node) -> bool {
    child(node, "blip").is_some_and(|b| b.a.contains_key("token") || child(b, "vector").is_some())
}

// Match the foreground renderer's supported background properties. The XML
// projection flattens bgRef, leaving its scheme or RGB color directly in bg.
fn painted_background(bg: &Node) -> bool {
    fn color(fill: &Node) -> bool {
        if let Some(rgb) = child(fill, "srgbClr") {
            return rgb.a.get("val").is_some_and(|s| {
                matches!(s.len(), 6 | 8) && s.bytes().all(|b| b.is_ascii_hexdigit())
            });
        }
        child(fill, "schemeClr")
            .and_then(|n| n.a.get("val"))
            .is_some_and(|v| {
                SLOTS.contains(&v.as_str()) || matches!(v.as_str(), "bg1" | "bg2" | "tx1" | "tx2")
            })
    }
    let props = child(bg, "bgPr").unwrap_or(bg);
    color(props)
        || child(props, "solidFill").is_some_and(color)
        || has_picture(props)
        || child(props, "gradFill").is_some_and(|gradient| {
            gradient
                .c
                .iter()
                .filter(|s| s.k == "gs")
                .take(32)
                .filter(|s| color(s))
                .nth(1)
                .is_some()
        })
}

// Empty placeholders and the root group's transform are not visible artwork.
pub(super) fn drawn_slide(layout: &OfficeLayout) -> bool {
    if !layout.styles.iter().any(|n| n.k == "sldSz") {
        return false;
    }
    fn painted(n: &Node) -> bool {
        if !is_art(n) {
            return false;
        }
        match n.k.as_str() {
            "grpSp" => n.c.iter().any(painted),
            "pic" => has_picture(n),
            "cxnSp" => true,
            _ => child(n, "spPr").is_some_and(|props| {
                props.c.iter().any(|c| {
                    matches!(
                        c.k.as_str(),
                        "prstGeom" | "custGeom" | "solidFill" | "gradFill" | "ln"
                    )
                })
            }),
        }
    }
    let template = |node: &Node, kind: &str| {
        let id = child(node, kind)?.a.get("id")?;
        layout
            .styles
            .iter()
            .find(|s| s.k == kind && s.a.get("id") == Some(id))
    };
    let art = |owner: &Node| owner.c.iter().any(painted);
    layout.pages.iter().any(|page| {
        let local = template(page, "layout");
        let master = local.and_then(|l| template(l, "master"));
        // showMasterSp controls master shapes only. The first background
        // wins even if it explicitly removes a lower template's fill.
        let bg = child(page, "bg")
            .or_else(|| local.and_then(|l| child(l, "bg")))
            .or_else(|| master.and_then(|m| child(m, "bg")));
        art(page)
            || local.is_some_and(art)
            || bg.is_some_and(painted_background)
            || (child(page, "hideMaster").is_none()
                && local.and_then(|l| child(l, "hideMaster")).is_none()
                && master.is_some_and(art))
    })
}

fn retain_style(n: &mut Node) {
    n.c.retain(|c| {
        matches!(
            c.k.as_str(),
            "ph" | "spPr"
                | "xfrm"
                | "off"
                | "ext"
                | "txBody"
                | "bodyPr"
                | "lstStyle"
                | "defRPr"
                | "lvl1pPr"
                | "lvl2pPr"
                | "lvl3pPr"
                | "lvl4pPr"
                | "lvl5pPr"
                | "lvl6pPr"
                | "lvl7pPr"
                | "lvl8pPr"
                | "lvl9pPr"
                | "solidFill"
                | "schemeClr"
                | "srgbClr"
                | "lumMod"
                | "lumOff"
                | "alpha"
                | "shade"
                | "tint"
                | "bgPr"
                | "ea"
                | "latin"
                | "buChar"
                | "buNone"
                | "buAutoNum"
                | "normAutofit"
                | "spcBef"
                | "spcAft"
                | "lnSpc"
                | "spcPts"
                | "spcPct"
        )
    });
    n.c.iter_mut().for_each(retain_style);
}

// Master text, sample paragraphs, charts and embedded objects are never
// promoted to page content. Only project static geometry and internal blips.
fn retain_art(n: &mut Node) {
    n.c.retain(|c| {
        is_art(c)
            || matches!(
                c.k.as_str(),
                "spPr"
                    | "grpSpPr"
                    | "xfrm"
                    | "off"
                    | "ext"
                    | "chOff"
                    | "chExt"
                    | "bgPr"
                    | "style"
                    | "fillRef"
                    | "lnRef"
                    | "ln"
                    | "headEnd"
                    | "tailEnd"
                    | "prstDash"
                    | "prstGeom"
                    | "custGeom"
                    | "path"
                    | "moveTo"
                    | "lnTo"
                    | "cubicBezTo"
                    | "quadBezTo"
                    | "close"
                    | "pt"
                    | "blip"
                    | "srcRect"
                    | "alphaModFix"
                    | "noFill"
                    | "solidFill"
                    | "srgbClr"
                    | "schemeClr"
                    | "lumMod"
                    | "lumOff"
                    | "alpha"
                    | "shade"
                    | "tint"
                    | "gradFill"
                    | "gs"
                    | "lin"
            )
    });
    n.c.iter_mut().for_each(retain_art);
}
// Slide masters sometimes keep swatches outside the canvas for the author's
// eyedropper. A rotated picture's offset describes its unrotated rectangle.
// Test only direct template pictures with explicit, unambiguous geometry.
// Do not apply slide coordinates to children of groups or placeholders.
fn off_canvas(pic: &Node, styles: &[Node]) -> Option<bool> {
    fn unique<'a>(nodes: &'a [Node], k: &str) -> Option<&'a Node> {
        let mut matches = nodes.iter().filter(|n| n.k == k);
        let value = matches.next()?;
        matches.next().is_none().then_some(value)
    }
    let number = |node: &Node, k: &str| node.a.get(k)?.parse::<i32>().ok().map(i64::from);
    if pic.k != "pic" || !is_art(pic) {
        return None;
    }
    let size = unique(styles, "sldSz")?;
    let props = unique(&pic.c, "spPr")?;
    let transform = unique(&props.c, "xfrm")?;
    let origin = unique(&transform.c, "off")?;
    let extent = unique(&transform.c, "ext")?;
    let (w, h) = (number(extent, "cx")?, number(extent, "cy")?);
    let (sw, sh) = (number(size, "cx")?, number(size, "cy")?);
    if w.min(h).min(sw).min(sh) <= 0 || child(props, "ln").is_some() {
        return None;
    }
    let angle = if transform.a.contains_key("rot") {
        number(transform, "rot")?
    } else {
        0
    };
    let (dx, dy) = match angle.rem_euclid(180 * 60000) {
        0 => (w, h),
        5_400_000 => (h, w),
        _ => return None,
    };
    // Doubled coordinates preserve odd extents. Keep pictures at the edge.
    let x = 2 * number(origin, "x")? + w;
    let y = 2 * number(origin, "y")? + h;
    Some(x + dx < 0 || x - dx > 2 * sw || y + dy < 0 || y - dy > 2 * sh)
}

fn template(source: &mut Parts<'_, '_>, name: &str, links: &Links, styles: &[Node]) -> Vec<Node> {
    let mut nodes = read_style(source, name, source.active);
    nodes.retain(|n| {
        matches!(
            n.k.as_str(),
            "bg" | "titleStyle" | "bodyStyle" | "mapColor" | "hideMaster" | "sp"
        ) || is_art(n)
    });
    nodes.retain(|n| off_canvas(n, styles) != Some(true));
    for node in &mut nodes {
        if node.k == "bg" || is_art(node) {
            retain_art(node);
            source.attach(node, links, "ppt", false);
        } else {
            retain_style(node);
        }
    }
    nodes
}

// Store each referenced template once, even when many pages share it.
// Expose only projection-local ids. Package paths never leave the reader.
fn style_node(kind: &str, id: &str, c: Vec<Node>) -> Node {
    Node {
        k: kind.into(),
        a: HashMap::from([("id".into(), id.into())]),
        c,
        ..Default::default()
    }
}

impl Slides {
    pub(super) fn attach(
        &mut self,
        source: &mut Parts<'_, '_>,
        doc: &mut Node,
        links: &Links,
        styles: &mut Vec<Node>,
    ) {
        let Some(layout) = part(links, "slideLayout", "ppt/slideLayouts/slideLayout") else {
            return;
        };
        let id = self.layouts.entry(layout.to_owned()).or_insert_with(|| {
            let refs = source.links(layout);
            let mut nodes = template(source, layout, &refs, styles);
            if let Some(master) = part(&refs, "slideMaster", "ppt/slideMasters/slideMaster") {
                let inherited = self.masters.entry(master.to_owned()).or_insert_with(|| {
                    let links = source.links(master);
                    let mut values = template(source, master, &links, styles);
                    values.extend(palette(source, &links, "ppt/theme/theme"));
                    let id = styles.len().to_string();
                    styles.push(style_node("master", &id, values));
                    id
                });
                nodes.push(style_node("master", inherited, vec![]));
            }
            let id = styles.len().to_string();
            styles.push(style_node("layout", &id, nodes));
            id
        });
        doc.c.push(style_node("layout", id, vec![]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn office_template_swatches_do_not_consume_image_slots() {
        let styles = parse(
            br#"<doc><sldSz cx="100" cy="80"/></doc>"#,
            false,
            false,
            &|| true,
        )
        .unwrap()
        .c;
        let check = |x: i32, y: i32, rot: i32, extra: &str| {
            let xml = format!(
                r#"<pic><spPr><xfrm rot="{rot}"><off x="{x}" y="{y}"/><ext cx="81" cy="10"/></xfrm></spPr>{extra}</pic>"#
            );
            let nodes = parse(xml.as_bytes(), false, false, &|| true).unwrap();
            off_canvas(&nodes.c[0], &styles)
        };
        assert_eq!(check(65, 0, 5_400_000, ""), Some(true));
        assert_eq!(check(64, 0, 5_400_000, ""), Some(false));
        assert_eq!(check(65, 0, 0, ""), Some(false));
        assert_eq!(check(-81, 0, 0, ""), Some(false));
        assert_eq!(check(-82, 0, 0, ""), Some(true));
        assert_eq!(check(65, 0, 5_400_000, "<ph/>"), None);
        assert_eq!(check(65, 0, 1_800_000, ""), None);
        assert_eq!(check(0, i32::MAX, -5_400_000, ""), Some(true));
        assert_eq!(off_canvas(&Node::default(), &[]), None);
    }

    #[test]
    fn office_compacts_literal_slide_geometry_without_changing_its_coordinate_space() {
        let commands = r#"<a:moveTo><a:pt x="-02" y="3"/></a:moveTo>
            <a:lnTo><a:pt x="4" y="5"/></a:lnTo>
            <a:quadBezTo><a:pt x="6" y="7"/><a:pt x="8" y="9"/></a:quadBezTo>
            <a:cubicBezTo><a:pt x="10" y="11"/><a:pt x="12" y="13"/><a:pt x="14" y="15"/></a:cubicBezTo>
            <a:close/>"#;
        let shape = format!(
            r#"<p:grpSp><p:sp><p:spPr><a:custGeom><a:pathLst><a:path w="20" h="30">{commands}</a:path></a:pathLst></a:custGeom></p:spPr></p:sp></p:grpSp>"#
        );
        let mut slide = parse(shape.as_bytes(), false, false, &|| true).unwrap();
        let before = serde_json::to_vec(&slide).unwrap().len();
        compact_slide(&mut slide);
        let path = &slide.c[0].c[0].c[0].c[0].c[0];
        assert_eq!(path.t, "M -2 3 L 4 5 Q 6 7 8 9 C 10 11 12 13 14 15 Z");
        assert_eq!(path.a["w"], "20");
        assert_eq!(path.a["h"], "30");
        assert!(path.c.is_empty());
        assert!(!serde_json::to_string(path).unwrap().contains("\"c\":"));
        assert!(serde_json::to_vec(&slide).unwrap().len() < before / 2);

        for malformed in [
            commands.replace("-02", "formula"),
            commands.replace("-02", "201"),
            commands.replace("moveTo", "lnTo"),
            commands.replace("lnTo", "quadBezTo"),
            commands.replace("-02", "2.5"),
            commands.replace("a:pt", "a:off"),
            commands.repeat(160),
        ] {
            let mut raw = parse(
                shape.replace(commands, &malformed).as_bytes(),
                false,
                false,
                &|| true,
            )
            .unwrap();
            let original = raw.clone();
            compact_slide(&mut raw);
            assert_eq!(raw, original);
        }
    }

    #[test]
    fn office_keeps_only_used_local_list_levels_and_preserves_template_defaults() {
        let xml = br#"<p:sp><p:txBody><a:lstStyle>
          <a:lvl1pPr><a:defRPr sz="2500"/></a:lvl1pPr>
          <a:lvl2pPr><a:defRPr sz="2200"/></a:lvl2pPr>
          <a:lvl9pPr><a:defRPr sz="1800"/></a:lvl9pPr>
          </a:lstStyle><a:p><a:t>Heading</a:t></a:p>
          <a:p><a:pPr lvl="8"/><a:t>Detail</a:t></a:p></p:txBody></p:sp>"#;
        let mut local = parse(xml, false, false, &|| true).unwrap();
        let original = local.clone();
        compact_slide(&mut local);
        let output = serde_json::to_string(&local).unwrap();
        assert!(output.contains("2500") && output.contains("1800") && !output.contains("2200"));
        for kind in ["layout", "master"] {
            let mut template = Node {
                k: kind.into(),
                ..original.clone()
            };
            compact_slide(&mut template);
            assert_eq!(template.c, original.c);
        }
    }

    #[test]
    fn office_layout_art_keeps_only_internal_media_and_omits_placeholder_samples() {
        let mut published = 0;
        let layout=Projection{data:None,publish:&mut |bytes|{
            assert_eq!(bytes,b"picture");
            published+=1;
            Some(("preview-asset-7".into(),"image/png".into()))
        }}.collect("pptx",
            &["ppt/slides/slide1.xml".into()],
            &[br#"<p:sld showMasterSp="0"><p:cSld><p:grpSp><p:nvGrpSpPr><p:cNvPr hidden="1"/></p:nvGrpSpPr><p:sp><a:t>HIDDEN</a:t></p:sp></p:grpSp>
                <p:sp><p:spPr/><p:txBody><a:p><a:pPr><a:defRPr sz="010101"/></a:pPr></a:p></p:txBody></p:sp>
                <p:sp><p:txBody><a:p><a:r><a:t>visible</a:t></a:r></a:p></p:txBody></p:sp></p:cSld></p:sld>"#.to_vec()],
            "",|name|Some(match name{
                "ppt/presentation.xml"=>r#"<p:presentation><p:sldSz cx="9600000" cy="5400000"/></p:presentation>"#,
                "ppt/slides/_rels/slide1.xml.rels"=>r#"<Relationships><Relationship Id="sl" Type="o/slideLayout" Target="../slideLayouts/slideLayout1.xml"/></Relationships>"#,
                "ppt/slideLayouts/slideLayout1.xml"=>r#"<p:sldLayout><p:pic><a:blip r:embed="img"/><a:srcRect l="-200"/></p:pic><p:pic><a:blip r:embed="ext"/></p:pic>
                    <p:sp><p:ph type="body"/><a:t>SAMPLE</a:t></p:sp><p:sp><p:spPr><a:prstGeom prst="ellipse"/></p:spPr><p:txBody><a:t>UNUSED</a:t></p:txBody></p:sp>
                    <p:clrMapOvr><a:overrideClrMapping tx1="lt1" bg1="dk1"/></p:clrMapOvr></p:sldLayout>"#,
                "ppt/slideLayouts/_rels/slideLayout1.xml.rels"=>r#"<Relationships><Relationship Id="img" Type="o/image" Target="../media/title.png"/><Relationship Id="ext" Type="o/image" TargetMode="External" Target="https://invalid/test"/></Relationships>"#,
                "ppt/media/title.png"=>"picture",
                _=>panic!("unexpected read {name}"),
            }.as_bytes().to_vec()),&||true).unwrap();
        assert_eq!(published, 1);
        assert!(layout.has_visual());
        assert!(layout.incomplete);
        let output = serde_json::to_string(&layout).unwrap();
        for text in [
            "hideMaster",
            "mapColor",
            "ellipse",
            "-200",
            "preview-asset-7",
            "visible",
        ] {
            assert!(output.contains(text), "{text}");
        }
        for text in [
            "slot",
            "HIDDEN",
            "SAMPLE",
            "UNUSED",
            "embed",
            "010101",
            "title.png",
            "invalid",
        ] {
            assert!(!output.contains(text), "{text}");
        }
    }

    #[test]
    fn office_textless_slide_uses_only_the_effective_background_and_visible_shapes() {
        use std::io::{Cursor, Write};
        use zip::{write::SimpleFileOptions, ZipWriter};

        fn preview(page: &str, layout: &str, master: &str) -> Option<String> {
            let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
            let mut add = |name: &str, xml: &str| {
                zip.start_file(name, SimpleFileOptions::default()).unwrap();
                zip.write_all(xml.as_bytes()).unwrap();
            };
            add(
                "ppt/presentation.xml",
                r#"<p:presentation><p:sldIdLst><p:sldId r:id="s"/></p:sldIdLst><p:sldSz cx="12192000" cy="6858000"/></p:presentation>"#,
            );
            add(
                "ppt/_rels/presentation.xml.rels",
                r#"<Relationships><Relationship Id="s" Type="o/slide" Target="slides/slide1.xml"/></Relationships>"#,
            );
            add(
                "ppt/slides/slide1.xml",
                &format!(
                    r#"<p:sld showMasterSp="0"><p:cSld>{page}<p:spTree>
                <p:grpSp><p:nvGrpSpPr><p:cNvPr hidden="1"/></p:nvGrpSpPr><p:sp>
                <p:spPr><a:prstGeom prst="rect"/><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill></p:spPr>
                <p:txBody><a:p><a:r><a:t>HIDDEN</a:t></a:r></a:p></p:txBody></p:sp></p:grpSp>
                <p:sp><p:ph type="ctrTitle"/><p:spPr/><p:txBody><a:p/></p:txBody></p:sp>
                </p:spTree></p:cSld></p:sld>"#
                ),
            );
            add(
                "ppt/slides/_rels/slide1.xml.rels",
                r#"<Relationships><Relationship Id="l" Type="o/slideLayout" Target="../slideLayouts/slideLayout2.xml"/></Relationships>"#,
            );
            add(
                "ppt/slideLayouts/slideLayout2.xml",
                &format!(
                    r#"<p:sldLayout><p:cSld>{layout}<p:sp><p:ph type="body"/><p:txBody><a:p><a:r><a:t>SAMPLE</a:t></a:r></a:p></p:txBody></p:sp></p:cSld></p:sldLayout>"#
                ),
            );
            add(
                "ppt/slideLayouts/_rels/slideLayout2.xml.rels",
                r#"<Relationships><Relationship Id="m" Type="o/slideMaster" Target="../slideMasters/slideMaster1.xml"/></Relationships>"#,
            );
            add(
                "ppt/slideMasters/slideMaster1.xml",
                &format!("<p:sldMaster><p:cSld>{master}</p:cSld></p:sldMaster>"),
            );
            add(
                "ppt/slideMasters/slideMaster2.xml",
                r#"<p:sldMaster><p:bg><p:bgRef><a:srgbClr val="DEAD00"/></p:bgRef></p:bg></p:sldMaster>"#,
            );
            let bytes = zip.finish().unwrap().into_inner();
            let (text, partial, view) =
                office_preview("pptx", Cursor::new(bytes), &|| true, &mut |_| None)?;
            assert!(text.trim().is_empty() && !partial);
            let wire = serde_json::to_string(&view.unwrap()).unwrap();
            for private in ["HIDDEN", "FF0000", "SAMPLE", "DEAD00"] {
                assert!(!wire.contains(private), "{private}");
            }
            Some(wire)
        }

        let theme = r#"<p:bg><p:bgRef idx="1001"><a:schemeClr val="bg1"/></p:bgRef></p:bg>"#;
        let solid =
            r#"<p:bg><p:bgPr><a:solidFill><a:srgbClr val="123456"/></a:solidFill></p:bgPr></p:bg>"#;
        let clear = "<p:bg><p:bgPr><a:noFill/></p:bgPr></p:bg>";
        assert!(preview("", "", theme).unwrap().contains("bg1"));
        assert!(preview("", solid, "").unwrap().contains("123456"));
        assert!(preview(solid, "", "").unwrap().contains("123456"));
        assert!(preview(clear, solid, theme).is_none());
        assert!(preview("", clear, theme).is_none());
        assert!(preview("", "", "").is_none());
        let shape = r#"<p:sp><p:spPr><a:prstGeom prst="rect"/></p:spPr></p:sp>"#;
        assert!(preview("", "", shape).is_none());
        assert!(preview("", shape, "").is_some());
    }

    #[test]
    fn office_drawn_only_slide_can_open_without_text() {
        let shape = r#"<p:sld><p:cSld><p:grpSp><p:sp><p:spPr><a:prstGeom prst="rect"/></p:spPr></p:sp></p:grpSp></p:cSld></p:sld>"#;
        let view = Projection {
            data: None,
            publish: &mut |_| None,
        }
        .collect(
            "pptx",
            &["ppt/slides/slide1.xml".into()],
            &[shape.as_bytes().to_vec()],
            "",
            |part| {
                (part == "ppt/presentation.xml").then(|| {
                    br#"<p:presentation><p:sldSz cx="9600000" cy="5400000"/></p:presentation>"#
                        .to_vec()
                })
            },
            &|| true,
        )
        .unwrap();
        assert!(view.has_visual());
    }

    #[test]
    fn office_slide_inherits_only_linked_colors_and_placeholder_layout() {
        let mut reads = 0;
        let layout=Projection{data:None,publish:&mut |_|None}.collect("pptx",
            &["ppt/slides/slide1.xml".into(),"ppt/slides/slide2.xml".into()],
            &[b"<p:sld><p:sp/></p:sld>".to_vec(),b"<p:sld><p:sp/></p:sld>".to_vec()],
            "", |name|Some(match name {
                "ppt/slides/_rels/slide1.xml.rels"|"ppt/slides/_rels/slide2.xml.rels"=>
                    r#"<Relationships><Relationship Id="l" Type="o/slideLayout" Target="../slideLayouts/slideLayout1.xml"/></Relationships>"#,
                "ppt/slideLayouts/slideLayout1.xml"=>
                    r#"<p:sldLayout><p:sp><p:ph idx="3"/><p:txBody><a:p><a:r><a:t>Example</a:t></a:r></a:p></p:txBody></p:sp></p:sldLayout>"#,
                "ppt/slideLayouts/_rels/slideLayout1.xml.rels"=>
                    r#"<Relationships><Relationship Id="m" Type="o/slideMaster" Target="../slideMasters/slideMaster1.xml"/></Relationships>"#,
                "ppt/slideMasters/slideMaster1.xml"=>
                    r#"<p:sldMaster><p:sp><p:ph type="title"/><p:spPr><a:xfrm><a:off x="8821"/></a:xfrm></p:spPr></p:sp><p:titleStyle><a:lvl1pPr><a:defRPr sz="3200"/></a:lvl1pPr></p:titleStyle></p:sldMaster>"#,
                "ppt/slideMasters/_rels/slideMaster1.xml.rels"=>
                    r#"<Relationships><Relationship Id="t" Type="o/theme" Target="../theme/theme3.xml"/><Relationship Id="x" Type="o/theme" Target="https://invalid/other" TargetMode="External"/></Relationships>"#,
                "ppt/theme/theme3.xml"=>{reads+=1;
                    r#"<a:theme><a:themeElements><a:clrScheme><a:accent1><a:srgbClr val="142536"/></a:accent1><a:lt1><a:sysClr lastClr="EEEEEE"/></a:lt1></a:clrScheme></a:themeElements><a:t>Unused</a:t></a:theme>"#},
                _=>return None,
            }.as_bytes().to_vec()),&||true).unwrap();
        assert_eq!(reads, 1);
        let out = serde_json::to_string(&layout).unwrap();
        assert_eq!(out.matches("142536").count(), 1);
        assert_eq!(layout.pages[0].c.last(), layout.pages[1].c.last());
        assert_eq!(layout.pages[0].c.last().unwrap().k, "layout");
        for key in ["142536", "EEEEEE", "3200", "8821"] {
            assert!(out.contains(key));
        }
        for key in ["Example", "Unused", "theme3.xml", "invalid"] {
            assert!(!out.contains(key));
        }
    }
}
