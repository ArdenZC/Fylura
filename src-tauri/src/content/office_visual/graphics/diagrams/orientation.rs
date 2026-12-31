//! Project only the supported orientation of a linked layout. Do not
//! traverse style data, example graphs or nested connector text algorithms.
use super::{single, Node};

fn text_mode(node: &Node) -> Option<&'static str> {
    let alg = single(node, "alg")?;
    if alg.attr("type")? != "tx" {
        return None;
    }
    let mut params = alg
        .c
        .iter()
        .filter(|p| p.k == "param" && p.attr("type") == Some("autoTxRot"));
    let value = match params.next() {
        Some(param) => param.attr("val")?,
        None => "upr",
    };
    if params.next().is_some() {
        return None;
    }
    match value {
        "upr" => Some("upr"),
        "none" => Some("none"),
        "grav" => Some("grav"),
        _ => None,
    }
}

pub(super) fn arrow_text(def: &Node) -> Option<&'static str> {
    let children = single(single(def, "layoutNode")?, "forEach")?;
    let arrow = single(children, "layoutNode")?;
    if children.attr("axis")? != "ch"
        || children.attr("ptType")? != "node"
        || single(arrow, "shape")?.attr("type")? != "downArrow"
    {
        return None;
    }
    text_mode(arrow)
}

pub(super) fn root_rotation(def: &Node, reverse: bool) -> Option<&'static str> {
    let children = single(single(def, "layoutNode")?, "forEach")?;
    let each = single(children, "forEach")?;
    if children.attr("axis")? != "ch"
        || each.attr("axis")? != "self"
        || each.attr("ptType")? != "node"
    {
        return None;
    }
    // The top-level label is a sibling of the descendant layout, not
    // a grandchild. Only the former can turn the root of this branch.
    let mut labels = single(each, "layoutNode")?
        .c
        .iter()
        .filter(|n| n.k == "layoutNode" && text_mode(n) == Some("grav"));
    let choose = single(labels.next()?, "choose")?;
    let normal = single(choose, "if")?;
    if labels.next().is_some()
        || normal.attr("func")? != "var"
        || normal.attr("arg")? != "dir"
        || normal.attr("op")? != "equ"
        || normal.attr("val")? != "norm"
    {
        return None;
    }
    let branch = if reverse {
        single(choose, "else")?
    } else {
        normal
    };
    let rect = single(branch, "shape")?;
    match (rect.attr("type")?, rect.attr("rot")?) {
        ("rect", "270" | "-90") => Some("-90"),
        ("rect", "90") => Some("90"),
        _ => None,
    }
}
