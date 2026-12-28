use super::*;

// Only a direct, unambiguous primary font constraint applies to all the
// blocks. A rule under a conditional or a sample is not a global limit.
pub(super) fn block_font(def: &Node) -> Option<u32> {
    let root = single(def, "layoutNode")?;
    let mut matching = root.c.iter().filter(|node| {
        node.k == "constr"
            && node.attr("type") == Some("primFontSz")
            && node.attr("forName") == Some("node")
            && matches!(node.attr("op"), None | Some("equ"))
    });
    let points = u32::from(matching.next()?.attr("val")?.parse::<u16>().ok()?);
    (matching.next().is_none() && (3..=280).contains(&points)).then_some(points * 100)
}

// Color slots belong to presentation nodes, not to semantic display order.
// Pick the nearest saved stop for a spanning list, or repeat an explicit
// palette. Leave transformations and arbitrary style labels out of the wire.
fn slot<'a>(style: &'a Node, props: &Node) -> Option<&'a str> {
    let fills = single(style, "fillClrLst")?;
    let len = fills.c.len();
    if !(1..=6).contains(&len) {
        return None;
    }
    let stop = if len == 1 {
        0
    } else {
        let index = props.attr("presStyleIdx")?.parse::<u16>().ok()? as usize;
        let count = props.attr("presStyleCnt")?.parse::<u16>().ok()? as usize;
        if index >= count {
            return None;
        }
        match fills.attr("meth") {
            Some("repeat") => index % len,
            None | Some("span") if count > 1 => (index * (len - 1) + (count - 1) / 2) / (count - 1),
            _ => return None,
        }
    };
    let color = &fills.c[stop];
    let val = color.attr("val")?;
    (color.k == "schemeClr"
        && color.c.is_empty()
        && matches!(
            val,
            "accent1" | "accent2" | "accent3" | "accent4" | "accent5" | "accent6"
        ))
    .then_some(val)
}

pub(super) fn theme_fills(
    tree: &Node,
    urn: &str,
    points: &Node,
    ids: &HashMap<&str, usize>,
    items: &mut [Node],
) {
    let Some(def) = single(tree, "colorsDef").filter(|n| n.attr("uniqueId") == Some(urn)) else {
        return;
    };
    for key in ["node0", "node1", "node2", "node3", "node4"] {
        let mut styles = def
            .c
            .iter()
            .filter(|s| s.k == "styleLbl" && s.attr("name") == Some(key));
        let Some(style) = styles.next() else { continue };
        if styles.next().is_some() {
            continue;
        }
        for props in points
            .c
            .iter()
            .filter(|n| n.k == "pt" && n.attr("type") == Some("pres"))
            .filter_map(|n| n.part("prSet"))
            .filter(|p| p.attr("presStyleLbl") == Some(key))
        {
            if let Some(&id) = props.attr("presAssocID").and_then(|id| ids.get(id)) {
                items[id].put("color", slot(style, props));
            }
        }
    }
}
