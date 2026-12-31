use super::*;
use std::collections::HashSet;

mod orientation;
mod styles;

#[cfg(test)]
mod tests;

// Keep only actual text nodes, not presentation helpers, placeholders,
// document nodes, sample layouts, or hidden alternate content.
fn text(n: &Node, buf: &mut String) {
    if n.k == "t" {
        buf.push_str(&n.t)
    }
    if n.k == "br" || (n.k == "p" && !buf.is_empty()) {
        buf.push('\n')
    }
    for c in &n.c {
        if matches!(c.k.as_str(), "p" | "r" | "t" | "txBody" | "br") {
            text(c, buf)
        }
    }
}
// Templates without a saved drawing still carry DrawingML run formatting.
// Retain a property only when every nonempty run in the label agrees.
// In particular, do not make a whole caption bold from its first word.
fn label_style(point: &Node, item: &mut Node) {
    let Some(body) = point.part("t") else { return };
    // An explicit bullet choice wins over indentation inferred from the tree.
    // Only carry one display character, never a font or list definition.
    if let Some(props) = single(body, "p").and_then(|p| p.part("pPr")) {
        if props.part("buNone").is_some() {
            item.c.push(Node::make("buNone"));
        } else if let Some(mark) = props
            .part("buChar")
            .and_then(|b| b.attr("char"))
            .filter(|s| s.chars().count() == 1 && !s.contains(char::is_control))
        {
            item.put("char", Some(mark));
        }
        item.put(
            "algn",
            props
                .attr("algn")
                .filter(|s| matches!(*s, "l" | "ctr" | "r")),
        );
    }
    let runs = body
        .c
        .iter()
        .filter(|p| p.k == "p")
        .flat_map(|p| p.c.iter())
        .filter(|r| {
            (r.k == "r" && r.part("t").is_some_and(|t| !t.t.trim().is_empty()))
                || (r.k == "t" && !r.t.trim().is_empty())
        });
    for key in ["sz", "b", "i"] {
        let mut values = runs.clone().map(|r| r.part("rPr")?.attr(key));
        let Some(Some(value)) = values.next() else {
            continue;
        };
        if !values.all(|n| n == Some(value)) {
            continue;
        }
        let enabled = match key {
            "sz" => {
                value.bytes().all(|b| b.is_ascii_digit())
                    && value
                        .parse::<u32>()
                        .is_ok_and(|n| (300..=28000).contains(&n))
            }
            _ => matches!(value, "1" | "true" | "0" | "false"),
        };
        if enabled {
            item.put(key, Some(value));
        }
    }
}

fn layout_ref(root: &Node) -> Option<&str> {
    root.part("dataModelExt")
        .or_else(|| {
            root.c
                .iter()
                .filter(|n| n.k == "ext")
                .find_map(|n| n.part("dataModelExt"))
        })?
        .attr("relId")
}
fn shape_text(shape: &Node) -> String {
    let mut value = String::new();
    text(shape, &mut value);
    value.trim().to_string()
}
fn caption_node(value: &str) -> Node {
    Node {
        t: value.chars().take(2048).collect(),
        ..Node::make("t")
    }
}
fn add_label(shape: &mut Node, label: &str) {
    let mut p = Node::make("p");
    let mut props = Node::make("pPr");
    props.put("algn", Some("ctr"));
    p.c.extend([props, caption_node(label)]);
    if let Some(body) = shape.c.iter_mut().find(|n| n.k == "txBody") {
        body.c.retain(|n| n.k != "p");
        body.c.push(p);
    } else {
        let mut body = Node::make("txBody");
        body.c.push(p);
        shape.c.push(body)
    }
}

// A saved text box may contain several semantic nodes. Check the full text
// (including paragraph boundaries) in presentation order before retaining
// any formatting. Preview labels alone can be truncated.
fn shared_caption(
    shape: &Node,
    destinations: &HashMap<&str, Vec<(u32, usize)>>,
    captions: &[String],
) -> Option<Vec<usize>> {
    let group = destinations.get(shape.attr("modelId")?)?;
    if group.len() < 2 || group.len() > captions.len() {
        return None;
    }
    let mut ordered = group.clone();
    ordered.sort_unstable();
    let current = shape_text(shape);
    let mut rest = current.as_str();
    let mut ids = Vec::new();
    for (position, (order, id)) in ordered.into_iter().enumerate() {
        if order as usize != position || ids.contains(&id) {
            return None;
        }
        if position != 0 {
            rest = rest.strip_prefix('\n')?;
        }
        rest = rest.strip_prefix(&captions[id])?;
        ids.push(id);
    }
    rest.is_empty().then_some(ids)
}

pub(super) fn project(
    source: &mut Parts<'_, '_>,
    links: &Links,
    path: &str,
    layout_id: Option<&str>,
    color_id: Option<&str>,
) -> Option<Node> {
    let data = source.graph_part(path, "dataModel")?;
    let mut items = Vec::new();
    let mut layout_urn = None;
    let mut captions = Vec::new();
    let mut destinations: HashMap<&str, Vec<(u32, usize)>> = HashMap::new();
    let mut color_urn = None;
    let mut branches = HashMap::new();
    let mut photos = Vec::new();
    let mut by_id = HashMap::new();
    let mut alias = HashMap::new();
    let mut blanks = HashSet::new();
    let mut order = HashMap::new();
    let mut parents = HashMap::new();
    for entry in data.part("ptLst")?.c.iter().filter(|n| n.k == "pt") {
        let id = entry.attr("modelId")?;
        let props = entry.part("prSet");
        if entry.attr("type") == Some("doc") {
            layout_urn = props.and_then(|p| p.attr("loTypeId"));
            color_urn = props.and_then(|p| p.attr("csTypeId"));
        }
        if let Some(other) = props.and_then(|p| p.attr("presAssocID")) {
            if let Some(val) = props
                .and_then(|p| p.value("hierBranch"))
                .filter(|s| matches!(*s, "std" | "hang" | "l" | "r"))
            {
                branches.insert(other, val);
            }
            if let Some(sp) = entry.part("spPr").filter(|sp| sp.part("blip").is_some()) {
                photos.push((other, sp));
            }
            alias.insert(id, other);
        }
        if !matches!(entry.attr("type"), None | Some("node" | "asst")) {
            continue;
        }
        let value = shape_text(entry);
        if matches!(props.and_then(|p| p.attr("phldr")), Some("1" | "true")) {
            if value.is_empty() {
                blanks.insert(id);
            }
            continue;
        }
        if value.is_empty() {
            continue;
        }
        if items.len() >= 64 || by_id.insert(id, items.len()).is_some() {
            return None;
        }
        let mut item = Node::make("item");
        if entry.attr("type") == Some("asst") {
            item.put("type", Some("assistant"));
        }
        label_style(entry, &mut item);
        // Unlike a chart legend, a diagram caption can contain whole paragraphs.
        // Keep the graphic budget bounded while avoiding a 160-character cut mid-line.
        item.c.insert(0, caption_node(&value));
        captions.push(value);
        items.push(item)
    }
    if let Some(edges) = data.part("cxnLst") {
        for e in edges.c.iter().filter(|n| n.k == "cxn") {
            let (Some(from), Some(to)) = (e.attr("srcId"), e.attr("destId")) else {
                continue;
            };
            match e.attr("type") {
                Some("presOf") => {
                    alias.entry(to).or_insert(from);
                    if let Some(&i) = by_id.get(from) {
                        let dest = e
                            .attr("destOrd")
                            .and_then(|s| s.parse().ok())
                            .unwrap_or(u32::MAX);
                        destinations.entry(to).or_default().push((dest, i));
                    }
                }
                None | Some("parOf") => {
                    parents.insert(to, from);
                    order.insert(to, e.attr("srcOrd"));
                }
                _ => (),
            }
        }
    }
    for (&id, &index) in &by_id {
        let item = &mut items[index];
        item.put("dir", branches.get(id).copied());
        if let Some(&parent) = parents.get(id).and_then(|id| by_id.get(id)) {
            if parent != index {
                item.put("parent", Some(&parent.to_string()));
            }
        }
        item.put(
            "idx",
            order
                .get(id)
                .copied()
                .flatten()
                .filter(|v| v.parse::<u32>().is_ok()),
        );
    }
    let mut result = Node::make("diagram");
    if data
        .part("ptLst")?
        .c
        .iter()
        .filter_map(|n| n.part("prSet"))
        .any(|p| p.value("dir") == Some("rev"))
    {
        result.put("dir", Some("rev"));
    }
    if let Some(rgb) = data
        .part("bg")
        .and_then(|n| n.part("solidFill"))
        .and_then(|n| n.value("srgbClr"))
        .filter(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        result.put("fill", Some(rgb));
    } else if let Some(scheme) = data
        .part("bg")
        .and_then(|n| n.part("solidFill"))
        .and_then(|n| n.part("schemeClr"))
    {
        let mut fill = Node::make("solidFill");
        let mut color = Node::make("schemeClr");
        color.put("val", scheme.attr("val"));
        for c in &scheme.c {
            if matches!(
                c.k.as_str(),
                "tint" | "shade" | "lumMod" | "lumOff" | "alpha"
            ) {
                let mut adjustment = Node::make(&c.k);
                adjustment.put("val", c.attr("val"));
                color.c.push(adjustment);
            }
        }
        fill.c.push(color);
        result.c.push(fill);
    }
    // A cached drawing is authoritative only for this particular data part.
    // Some producers put the typed drawing relationship on the data part.
    if let Some(id) = layout_ref(&data) {
        let refs = source.links(path);
        let drawing = internal(links, id, "diagramDrawing", "ppt/diagrams/drawing")
            .or_else(|| internal(&refs, id, "diagramDrawing", "ppt/diagrams/drawing"));
        if let Some(root) = drawing
            .and_then(|path| source.graph_part(path, "drawing"))
            .and_then(|tree| tree.c.into_iter().find(|n| n.k == "drawing"))
        {
            let mut seen = HashSet::new();
            if root.c.len() <= 256 {
                let mut shapes = root.c;
                shapes.retain(|s| {
                    matches!(s.k.as_str(), "sp" | "cxnSp")
                        && s.part("spPr")
                            .and_then(|p| p.part("xfrm"))
                            .and_then(|t| t.part("ext"))
                            .is_some()
                });
                if items.is_empty() {
                    // Empty diagrams can still have a saved, visible layout.
                    // Require one blank rectangle per explicit placeholder.
                    if blanks.is_empty() || blanks.len() > 64 || blanks.len() != shapes.len() {
                        return None;
                    }
                    for s in &shapes {
                        let id = s.attr("modelId")?;
                        if !blanks.remove(alias.get(id).copied().unwrap_or(id)) {
                            return None;
                        }
                        result.c.push(blank_rectangle(s)?);
                    }
                    return Some(result);
                }
                // Multiple presentation shapes can point to the same parent.
                // A child caption in a separate box is identified by its own
                // unique semantic text, never by the parent's alias.
                let unique_label = |value: &str| {
                    let mut matches = captions
                        .iter()
                        .enumerate()
                        .filter(|(_, text)| *text == value);
                    let (i, _) = matches.next()?;
                    matches.next().is_none().then_some(i)
                };
                let placed: HashSet<_> = shapes
                    .iter()
                    .filter_map(|s| unique_label(&shape_text(s)))
                    .collect();
                for s in &mut shapes {
                    if let Some(ids) = shared_caption(s, &destinations, &captions) {
                        seen.extend(ids);
                        continue;
                    }
                    let id = s.a.remove("modelId").unwrap_or_default();
                    let idx = by_id
                        .get(id.as_str())
                        .or_else(|| alias.get(id.as_str()).and_then(|key| by_id.get(key)));
                    let current = shape_text(s);
                    if let Some(i) = unique_label(&current) {
                        seen.insert(i);
                        continue;
                    }
                    if let Some(&idx) = idx {
                        if current.is_empty() && placed.contains(&idx) {
                            continue;
                        }
                        if seen.insert(idx) || !current.is_empty() {
                            let label = &captions[idx];
                            if current != *label {
                                source.incomplete |= label.chars().nth(2048).is_some();
                                add_label(s, label)
                            }
                        }
                    } else if !current.is_empty() {
                        if let Some(i) = captions.iter().position(|n| *n == current) {
                            seen.insert(i);
                        } else {
                            // A stale template caption is not semantic document text.
                            s.c.retain(|n| n.k != "txBody");
                        }
                    }
                }
                if !shapes.is_empty() && seen.len() == items.len() {
                    result.c.extend(shapes);
                    // Do not import relationship fields, unsupported media or
                    // nested graphics from a cached diagram into the page.
                    result.c.iter_mut().for_each(clean_shape);
                    return Some(result);
                }
            }
        }
    }
    if items.is_empty() {
        return None;
    }
    source.incomplete = true;
    let mut layout = layout_urn.and_then(layout_kind);
    let read_definition = || {
        let urn = layout_urn.filter(|s| !s.is_empty())?;
        let path = internal(links, layout_id?, "diagramLayout", "ppt/diagrams/layout")?;
        let tree = source.graph_part(path, "layoutDef")?;
        let def = tree.c.into_iter().find(|n| n.k == "layoutDef")?;
        (def.attr("uniqueId") == Some(urn)).then_some(def)
    };
    if let Some(def) = matches!(layout, None | Some("arrows" | "horizontalTree" | "blocks"))
        .then(read_definition)
        .flatten()
    {
        match layout {
            None if curved_chain(&def) => layout = Some("curvedChain"),
            Some("blocks") => {
                if let Some(size) = styles::block_font(&def) {
                    result.put("sz", Some(&size.to_string()));
                }
            }
            Some("arrows") => result.put("labels", orientation::arrow_text(&def)),
            Some("horizontalTree") => {
                let reverse = result.attr("dir") == Some("rev");
                result.put("rot", orientation::root_rotation(&def, reverse));
            }
            _ => {}
        }
    }
    result.put("type", layout);
    result.put("color", color_urn.and_then(accent_slot));
    if matches!(layout, Some("horizontalTree" | "increasingArrows")) {
        if let (Some(urn), Some(colors)) = (
            color_urn,
            color_id.and_then(|id| internal(links, id, "diagramColors", "ppt/diagrams/colors")),
        ) {
            if let Some(tree) = source.graph_part(colors, "colorsDef") {
                styles::theme_fills(&tree, urn, data.part("ptLst")?, &by_id, &mut items);
            }
        }
    }
    if matches!(layout, Some("pictures" | "pictureRows" | "pictureColumns")) && !photos.is_empty() {
        let refs = source.links(path);
        for (id, props) in photos {
            let Some(&i) = by_id.get(id) else { continue };
            if items[i].part("blip").is_some() {
                continue;
            }
            if let Some(mut blip) = props.part("blip").cloned() {
                blip.c.retain(|n| n.k == "alphaModFix");
                source.attach(&mut blip, &refs, "ppt", false);
                items[i].c.push(blip);
                if let Some(crop) = props.part("srcRect") {
                    items[i].c.push(Node {
                        k: "srcRect".into(),
                        a: crop.a.clone(),
                        ..Default::default()
                    });
                }
            }
        }
    }
    result.c.extend(items);
    Some(result)
}

// Rebuild only the geometry and theme fill. Never import cached placeholder
// captions, sample text, media, relationships, or arbitrary drawing children.
fn blank_rectangle(shape: &Node) -> Option<Node> {
    let props = shape.part("spPr")?;
    if shape.k != "sp"
        || !shape_text(shape).is_empty()
        || props.part("prstGeom")?.attr("prst")? != "rect"
    {
        return None;
    }
    let mut xfrm = Node::make("xfrm");
    for (part, keys) in [("off", ["x", "y"]), ("ext", ["cx", "cy"])] {
        let original = props.part("xfrm")?.part(part)?;
        let mut coords = Node::make(part);
        for key in keys {
            let coord = original.attr(key)?.parse::<i32>().ok()?;
            if part == "ext" && coord <= 0 {
                return None;
            }
            coords.put(key, Some(&coord.to_string()));
        }
        xfrm.c.push(coords);
    }
    let mut rect = Node::make("prstGeom");
    rect.put("prst", Some("rect"));
    let mut fill = Node::make("solidFill");
    let slot = props.part("solidFill")?.value("schemeClr")?;
    if !matches!(
        slot,
        "accent1" | "accent2" | "accent3" | "accent4" | "accent5" | "accent6"
    ) {
        return None;
    }
    let mut color = Node::make("schemeClr");
    color.put("val", Some(slot));
    fill.c.push(color);
    let mut pr = Node::make("spPr");
    pr.c.extend([xfrm, rect, fill]);
    let mut shell = Node::make("sp");
    shell.c.push(pr);
    Some(shell)
}

fn clean_shape(n: &mut Node) {
    n.a.remove("modelId");
    n.a.remove("embed");
    n.c.retain(|n| {
        !matches!(
            n.k.as_str(),
            "blip" | "relIds" | "chart" | "graphicFrame" | "drawing" | "pic"
        )
    });
    n.c.iter_mut().for_each(clean_shape);
}

fn single<'a>(node: &'a Node, kind: &str) -> Option<&'a Node> {
    let mut children = node.c.iter().filter(|n| n.k == kind);
    let first = children.next()?;
    children.next().is_none().then_some(first)
}

// A custom layout has no trusted name. Accept only this specific linear
// construction from its linked definition, outside sample/style data.
fn curved_chain(def: &Node) -> bool {
    fn parameter(node: &Node, key: &str, value: &str) -> bool {
        let mut params = node
            .c
            .iter()
            .filter(|n| n.k == "param" && n.attr("type") == Some(key));
        params.next().and_then(|p| p.attr("val")) == Some(value) && params.next().is_none()
    }
    fn matches_chain(def: &Node) -> Option<bool> {
        let root = single(def, "layoutNode")?;
        let choose = single(root, "choose")?;
        let normal = single(choose, "if")?;
        let reverse = single(single(choose, "else")?, "alg")?;
        let nodes = single(root, "forEach")?;
        let point = single(nodes, "layoutNode")?;
        let edges = single(nodes, "forEach")?;
        let connector = single(edges, "layoutNode")?;
        let route = single(connector, "alg")?;
        Some(
            root.part("alg").is_none()
                && normal.attr("func")? == "var"
                && normal.attr("arg")? == "dir"
                && normal.attr("op")? == "equ"
                && normal.attr("val")? == "norm"
                && single(normal, "alg")?.attr("type")? == "lin"
                && single(normal, "alg")?.part("param").is_none()
                && reverse.attr("type")? == "lin"
                && parameter(reverse, "linDir", "fromR")
                && nodes.attr("axis")? == "ch"
                && nodes.attr("ptType")? == "node"
                && single(point, "alg")?.attr("type")? == "tx"
                && single(point, "shape")?.attr("type")? == "ellipse"
                && edges.attr("axis")? == "followSib"
                && edges.attr("ptType")? == "sibTrans"
                && single(connector, "shape")?.attr("type")? == "conn"
                && route.attr("type")? == "conn"
                && parameter(route, "connRout", "curve")
                && parameter(route, "begPts", "midR")
                && parameter(route, "endPts", "tL"),
        )
    }
    matches_chain(def) == Some(true)
}

// Only expose recognized layout families. URNs, implementation details and
// sample text from the layout definition stay outside the preview.
fn layout_kind(urn: &str) -> Option<&'static str> {
    let (prefix, id) = urn.rsplit_once("/layout/")?;
    if !prefix.starts_with("urn:microsoft.com/office/officeart/") {
        return None;
    }
    Some(match id.split('#').next()? {
        "orgChart1" => "organization",
        "hierarchy4" => "hierarchy",
        "HorizontalMultiLevelHierarchy" => "horizontalTree",
        "cycle2" => "cycle",
        "cycle7" => "multi",
        "radial3" => "radial",
        "arrow5" => "arrows",
        "chevron1" => "chevron",
        "hProcess3" => "longArrow",
        "process3" => "accentProcess",
        "hProcess6" => "arrowList",
        "bList2" => "captionList",
        "hProcess9" | "hProcess7" => "process",
        "lProcess2" => "groupedProcess",
        "vProcess5" => "verticalProcess",
        "default" => "blocks",
        "vList4" => "pictureRows",
        "list1" => "boxList",
        "vList5" => "list",
        "pList2" => "pictureColumns",
        "hList1" => "columns",
        "IncreasingArrowsProcess" => "increasingArrows",
        "cycle4" => "matrix",
        "pyramid1" => "pyramid",
        "PictureStrips" => "pictures",
        _ => return None,
    })
}
fn accent_slot(urn: &str) -> Option<&str> {
    let slot = urn.rsplit_once("/colors/")?.1.split('_').next()?;
    matches!(
        slot,
        "accent1" | "accent2" | "accent3" | "accent4" | "accent5" | "accent6"
    )
    .then_some(slot)
}
