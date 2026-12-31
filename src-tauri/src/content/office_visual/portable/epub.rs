//! Follow only the declared package spine. Never use a path outside the archive.
use super::*;
use serde::Serialize;

#[derive(Serialize)]
struct Chapter {
    title: String,
    html: String,
    images: HashMap<String, (String, String)>,
}

fn target(opf: &str, href: &str) -> Option<String> {
    let href = href.split('#').next()?;
    if href.is_empty() || href.starts_with('/') || href.contains([':', '\\', '?']) {
        return None;
    }
    let mut path = opf.split('/').collect::<Vec<_>>();
    path.pop()?;
    for part in href.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                path.pop()?;
            }
            other => path.push(other),
        }
    }
    let joined = path.join("/").replace("%20", " ");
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
    let package = bundle.xml(opf)?;
    let doc = xml(&package)?;
    if tag(doc.root_element()) != "package" {
        return None;
    }
    let mut manifest = HashMap::new();
    let mut illustrations = std::collections::HashSet::new();
    let mut assets = HashMap::<String, (String, String)>::new();
    for item in doc
        .descendants()
        .filter(|&x| tag(x) == "item" && x.parent().is_some_and(|p| tag(p) == "manifest"))
    {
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
    let spine = doc.descendants().find(|&el| tag(el) == "spine")?;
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
        if html.len() > left {
            html.truncate(html.floor_char_boundary(left));
            partial = true;
        }
        left -= html.len();
        // Accept only inline JPEG/PNG illustrations explicitly listed in the
        // manifest. A chapter URL can never serve as an asset capability.
        let mut images = HashMap::new();
        let title = xml(&html)
            .and_then(|doc| {
                for image in doc.descendants().filter(|&el| tag(el) == "img").take(32) {
                    let Some(src) = attr(image, "src").filter(|s| s.len() <= 512) else {
                        continue;
                    };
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
                    if let Some(asset) = bundle
                        .part(&key, XML_LIMIT)
                        .and_then(|bytes| publish(&bytes))
                    {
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
