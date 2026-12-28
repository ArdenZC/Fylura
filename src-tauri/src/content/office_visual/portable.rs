//! Project document formats onto the same inert layout vocabulary as OOXML.
//! Only the existing preview reader can supply bytes or publish raster assets.
use super::{Node, OfficeLayout};
use std::{
    collections::HashMap,
    io::{Read, Seek},
};
mod binary;
mod cells;
mod epub;
mod odf;
mod rich_text;
#[cfg(test)]
mod tests;
pub(crate) use binary::legacy_layout;
pub(crate) use rich_text::rtf;
pub(crate) const RTF_BYTES: u64 = 2 * 1024 * 1024;
pub(crate) type Output = (String, bool, Option<Box<OfficeLayout>>);
pub(crate) type Publish<'a> = super::ImagePublisher<'a>;
const MAX_TEXT: usize = 1 << 20;
const MAX_PAGES: usize = 80;
const MAX_NODES: usize = 18000;
const XML_LIMIT: usize = 2 << 20;

fn n(k: &str) -> Node {
    Node {
        k: k.to_owned(),
        ..Default::default()
    }
}
impl Node {
    fn prop(mut self, key: &str, value: impl ToString) -> Self {
        let value = value.to_string();
        if value.len() <= 256 {
            self.a.insert(key.into(), value);
        }
        self
    }
    fn kids(mut self, children: Vec<Self>) -> Self {
        self.c = children;
        self
    }
}
fn text(value: &str) -> Node {
    Node {
        k: "t".into(),
        t: value.into(),
        ..Default::default()
    }
}
fn display_line(value: &str) -> String {
    value
        .replace(['\r', '\n'], "\u{2028}")
        .replace(['\t', '\x0c'], " ")
}
fn point(x: usize, y: usize) -> String {
    let mut col = x + 1;
    let mut name = String::new();
    while col > 0 {
        col -= 1;
        name.insert(0, (b'A' + (col % 26) as u8) as char);
        col /= 26;
    }
    format!("{name}{}", y + 1)
}
fn merge(x: usize, y: usize, right: usize, bottom: usize) -> Node {
    n("mergeCell").prop("ref", format!("{}:{}", point(x, y), point(right, bottom)))
}
fn size_node(w: i64, h: i64) -> Node {
    n("sldSz").prop("cx", w).prop("cy", h)
}
fn bounds(rect: [i64; 4]) -> Node {
    let [x, y, w, h] = rect;
    n("spPr").kids(vec![n("xfrm").kids(vec![
        n("off").prop("x", x).prop("y", y),
        n("ext").prop("cx", w.max(1)).prop("cy", h.max(1)),
    ])])
}
fn shape(rect: [i64; 4], paragraphs: Vec<Node>) -> Node {
    n("sp").kids(vec![bounds(rect), n("txBody").kids(paragraphs)])
}
fn link(asset: (String, String)) -> Node {
    n("blip").prop("token", asset.0).prop("mime", asset.1)
}
fn inline_picture(w: i64, h: i64, asset: (String, String)) -> Node {
    n("r").kids(vec![
        n("inline").kids(vec![n("extent").prop("cx", w).prop("cy", h), link(asset)])
    ])
}
fn slide_picture(rect: [i64; 4], asset: (String, String)) -> Node {
    n("pic").kids(vec![bounds(rect), link(asset)])
}
fn finish(mut out: String, mut layout: OfficeLayout, mut partial: bool) -> Option<Output> {
    if out.len() > MAX_TEXT {
        partial = true;
        out.truncate(out.floor_char_boundary(MAX_TEXT));
    }
    if out.trim().is_empty() && !layout.has_visual() {
        return None;
    }
    layout.incomplete |= partial;
    let ok = !layout.pages.is_empty()
        && layout.pages.len() <= MAX_PAGES
        && serde_json::to_vec(&layout).ok()?.len() <= MAX_TEXT;
    Some((out, partial || !ok, ok.then(|| Box::new(layout))))
}
struct Bundle<'a, R: Read + Seek> {
    archive: zip::ZipArchive<R>,
    remaining: usize,
    active: &'a dyn Fn() -> bool,
}
impl<R: Read + Seek> Bundle<'_, R> {
    fn part(&mut self, path: &str, max: usize) -> Option<Vec<u8>> {
        if !(self.active)() || !local(path) {
            return None;
        }
        let mut part = self.archive.by_name(path).ok()?;
        let size = usize::try_from(part.size()).ok()?;
        if part.encrypted() || part.is_dir() || size > max || size > self.remaining {
            return None;
        }
        self.remaining -= size;
        let mut bytes = Vec::with_capacity(size);
        (&mut part)
            .take(size as u64 + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        (bytes.len() == size && (self.active)()).then_some(bytes)
    }
    fn xml(&mut self, path: &str) -> Option<String> {
        String::from_utf8(self.part(path, XML_LIMIT)?).ok()
    }
}
fn local(s: &str) -> bool {
    s.len() <= 512
        && !s.contains([':', '\\', '?', '#', '\0'])
        && !s.split('/').any(|part| matches!(part, "" | "." | ".."))
}
fn xml(input: &str) -> Option<roxmltree::Document<'_>> {
    let opts = roxmltree::ParsingOptions {
        allow_dtd: false,
        nodes_limit: 60000,
        ..Default::default()
    };
    let doc = roxmltree::Document::parse_with_options(input, opts).ok()?;
    if doc.descendants().any(|n| n.ancestors().nth(65).is_some()) {
        return None;
    }
    Some(doc)
}
type X<'a> = roxmltree::Node<'a, 'a>;
fn attr<'a>(elem: X<'a>, name: &str) -> Option<&'a str> {
    elem.attributes()
        .find(|a| a.name() == name)
        .map(|a| a.value())
}
fn tag<'a>(elem: X<'a>) -> &'a str {
    elem.tag_name().name()
}
pub(crate) fn package(
    family: &str,
    reader: impl Read + Seek,
    active: &dyn Fn() -> bool,
    publish: &mut Publish<'_>,
) -> Option<Output> {
    let archive = zip::ZipArchive::new(reader).ok()?;
    if archive.len() > 1000 {
        return None;
    }
    let mut bundle = Bundle {
        archive,
        remaining: 5 << 20,
        active,
    };
    if family == "epub" {
        epub::read(&mut bundle, publish)
    } else {
        odf::read(family, &mut bundle, publish)
    }
}
