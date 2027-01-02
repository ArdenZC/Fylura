//! Follow only the declared package spine. Never use a path outside the archive.
use super::*;
use serde::Serialize;

#[derive(Serialize)]
struct Chapter {
    title: String,
    html: String,
    images: HashMap<String, (String, String)>,
}

// Decode each URI segment once. A decoded delimiter must never change the
// archive hierarchy, including when the path belongs to the OPF itself.
fn component(part: &str) -> Option<String> {
    let mut input = part.as_bytes().iter().copied();
    let mut decoded = Vec::with_capacity(part.len());
    while let Some(b) = input.next() {
        if b == b'%' {
            let hi = (input.next()? as char).to_digit(16)?;
            let lo = (input.next()? as char).to_digit(16)?;
            decoded.push((hi * 16 + lo) as u8);
        } else {
            decoded.push(b);
        }
    }
    let value = String::from_utf8(decoded).ok()?;
    (local(&value) && !value.contains('/') && !value.chars().any(char::is_control)).then_some(value)
}
fn target(opf: &str, href: &str) -> Option<String> {
    let href = href.split('#').next()?;
    if href.is_empty() || href.len() > 1536 || href.starts_with('/') {
        return None;
    }
    let mut path = opf.split('/').map(str::to_owned).collect::<Vec<_>>();
    path.pop()?;
    for part in href.split('/') {
        match part {
            "." => {}
            ".." => {
                path.pop()?;
            }
            other => path.push(component(other)?),
        }
    }
    let joined = path.join("/");
    local(&joined).then_some(joined)
}
pub(super) fn read<R: Read + Seek>(
    bundle: &mut Bundle<R>,
    publish: &mut Publish<'_>,
) -> Option<Output> {
    let root = bundle.xml("META-INF/container.xml")?;
    let container = xml(&root)?;
    let opf = attr(
        container.descendants().find(|&el| tag(el) == "rootfile")?,
        "full-path",
    )?;
    let opf = target("", opf)?;
    let opf = opf.as_str();
    let package = bundle.xml(opf)?;
    let doc = xml(&package)?;
    if tag(doc.root_element()) != "package" {
        return None;
    }
    let mut manifest = HashMap::new();
    let mut illustrations = std::collections::HashSet::new();
    let mut assets = HashMap::<String, (String, String)>::new();
    let unique_child = |name: &str| {
        let mut matches = doc.root_element().children().filter(|&x| tag(x) == name);
        let first = matches.next()?;
        matches.next().is_none().then_some(first)
    };
    let mut ids = std::collections::HashSet::new();
    for item in unique_child("manifest")?
        .children()
        .filter(|&x| tag(x) == "item")
    {
        if let Some(id) = attr(item, "id") {
            if id.is_empty() || !ids.insert(id) {
                return None;
            }
        }
        if matches!(attr(item, "media-type"), Some("image/png" | "image/jpeg")) {
            if let Some(path) = attr(item, "href").and_then(|href| target(opf, href)) {
                illustrations.insert(path);
            }
        }
        if matches!(
            attr(item, "media-type"),
            Some("application/xhtml+xml" | "text/html")
        ) {
            if let (Some(id), Some(href)) = (attr(item, "id"), attr(item, "href")) {
                if manifest.insert(id, href).is_some() {
                    return None;
                }
            }
        }
    }
    let mut chapters = Vec::new();
    let mut partial = false;
    let mut left = MAX_TEXT;
    let spine = unique_child("spine")?;
    // This sub-budget is charged to the existing aggregate ZIP limit as well.
    let mut image_bytes = XML_LIMIT;
    for item in spine
        .children()
        .filter(|&el| tag(el) == "itemref" && attr(el, "linear") != Some("no"))
    {
        if chapters.len() >= 256 || left == 0 {
            partial = true;
            break;
        }
        let Some(path) = attr(item, "idref")
            .and_then(|id| manifest.get(id))
            .and_then(|href| target(opf, href))
        else {
            partial = true;
            continue;
        };
        let Some(mut html) = bundle.xml(&path) else {
            partial = true;
            continue;
        };
        // Accept only inline JPEG/PNG illustrations explicitly listed in the
        // manifest. A chapter URL can never serve as an asset capability.
        let mut images = HashMap::new();
        let parsed = xml(&html);
        if parsed.is_none() {
            partial = true;
        }
        let title = parsed
            .and_then(|doc| {
                for (index, image) in doc.descendants().filter(|&el| tag(el) == "img").enumerate() {
                    let Some(src) = attr(image, "src").filter(|s| s.len() <= 512) else {
                        partial = true;
                        continue;
                    };
                    // PageReader reuses a chapter's bindings by exact src. Beyond
                    // the display budget only check for an unbound reference.
                    if index >= 32 {
                        if !images.contains_key(src) {
                            partial = true;
                            break;
                        }
                        continue;
                    }
                    let Some(key) = target(&path, src).filter(|s| illustrations.contains(s)) else {
                        partial = true;
                        continue;
                    };
                    if let Some(known) = assets.get(&key) {
                        images.insert(src.to_owned(), known.clone());
                        continue;
                    }
                    if assets.len() >= 24 {
                        partial = true;
                        break;
                    }
                    if let Some(asset) = bundle.part(&key, image_bytes).and_then(|bytes| {
                        image_bytes -= bytes.len();
                        publish(&bytes)
                    }) {
                        images.insert(src.to_owned(), asset.clone());
                        assets.insert(key, asset);
                    } else {
                        partial = true;
                    }
                }
                doc.descendants()
                    .find(|&el| matches!(tag(el), "title" | "h1" | "h2") && el.text().is_some())
                    .and_then(|el| el.text())
                    .map(|s| s.trim().chars().take(120).collect())
            })
            .unwrap_or_default();
        if html.len() > left {
            html.truncate(html.floor_char_boundary(left));
            partial = true;
        }
        left -= html.len();
        chapters.push(Chapter {
            title,
            html,
            images,
        });
    }
    if chapters.is_empty() {
        return None;
    }
    Some((serde_json::to_string(&chapters).ok()?, partial, None))
}
#[test]
fn spine_paths_stay_inside_book() {
    assert_eq!(
        target("a/b/book.opf", "../c/d%20e.xhtml#p").as_deref(),
        Some("a/c/d e.xhtml")
    );
    for link in [
        "%2e%2E/private",
        "..%2fprivate",
        "%5croot",
        "%ff",
        "x%00",
        "%",
        "%2",
        "https%3a//example",
        "a%3fb",
        "%23",
        "%c0%af",
        "%2froot",
        "../../private",
        "/files",
        "//host",
        "https://example.org",
        "C:/test",
        "..\\test",
    ] {
        assert!(target("a/book.opf", link).is_none());
    }
}
