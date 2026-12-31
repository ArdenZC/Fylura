//! Slide art is scheduled only after we know the set of linked templates.
//! Keep visible, reusable small assets from being starved by early photos.
use super::{vector, Links, Node, OfficePicture, Parts};
use std::collections::HashMap;

pub(super) struct Source {
    raster: Option<String>,
    vector: Option<String>,
}
fn extension(s: &str) -> &str {
    s.rsplit_once('.').map_or("", |(_, e)| e)
}
pub(super) fn is_vector(s: &str) -> bool {
    let ext = extension(s);
    ["emf", "wmf", "svg"]
        .iter()
        .any(|v| ext.eq_ignore_ascii_case(v))
}

const MAX_PICTURE_BYTES: u64 = 4 * 1024 * 1024;

// Some Word exporters use imageNN.tmp for PNGs. Only accept an explicit
// package-wide declaration without conflicting exceptions. The ordinary
// decoder still verifies each selected member before any bytes reach the UI.
fn tmp_png(xml: &[u8], active: &dyn Fn() -> bool) -> bool {
    use super::super::office_layout::attr;
    use super::{invalid, walk, Event};
    let mut root = false;
    let mut declared = false;
    walk(xml, active, |event, depth| {
        if let Event::Start(e) | Event::Empty(e) = &event {
            let level = depth + i32::from(matches!(event, Event::Empty(_)));
            match (level, e.local_name().as_ref()) {
                (1, b"Types") if !root => root = true,
                (2, b"Default") if root => {
                    if attr(e, b"Extension")?.is_some_and(|v| v.eq_ignore_ascii_case("tmp")) {
                        if declared || attr(e, b"ContentType")?.as_deref() != Some("image/png") {
                            return Err(invalid());
                        }
                        declared = true;
                    }
                }
                (2, b"Override") if root => {
                    if attr(e, b"PartName")?
                        .is_some_and(|v| extension(&v).eq_ignore_ascii_case("tmp"))
                    {
                        return Err(invalid());
                    }
                }
                _ => return Err(invalid()),
            }
        }
        Ok(())
    })
    .is_ok()
        && declared
}

impl OfficePicture {
    fn new(member: &str, size: u64, word: bool, tmp_png: bool) -> Option<Self> {
        let mime = match extension(member).to_ascii_lowercase().as_str() {
            "jpg" | "jpeg" => "image/jpeg",
            "png" => "image/png",
            "tmp" if word && tmp_png => "image/png",
            "gif" => "image/gif",
            "tif" | "tiff" => "image/tiff",
            _ => return None,
        };
        (member.starts_with(if word { "word/media/" } else { "ppt/media/" })
            && member.len() <= 1024
            && (1..=MAX_PICTURE_BYTES).contains(&size))
        .then(|| Self {
            member: member.to_owned(),
            size,
            mime,
        })
    }

    pub(crate) fn output_mime(&self) -> &'static str {
        if matches!(self.mime, "image/gif" | "image/tiff") {
            "image/png"
        } else {
            self.mime
        }
    }

    // Re-open the one typed member of the same validated source. A renderer
    // cannot supply an archive index, path, offset, or uncompressed size.
    pub(crate) fn load(
        &self,
        input: impl std::io::Read + std::io::Seek,
        active: &dyn Fn() -> bool,
    ) -> Option<Vec<u8>> {
        let mut archive = zip::ZipArchive::with_config(
            zip::read::Config {
                archive_offset: zip::read::ArchiveOffset::Known(0),
            },
            input,
        )
        .ok()?;
        if !active() || archive.len() > 1000 {
            return None;
        }
        let mut member = archive.by_name(&self.member).ok()?;
        if member.encrypted()
            || member.size() != self.size
            || self.size > member.compressed_size().saturating_mul(100)
        {
            return None;
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        let data =
            crate::content::extractors::read_active_xml(&mut member, self.size, deadline, active)
                .ok()?;
        (data.len() as u64 == self.size && active()).then_some(data)
    }
}

#[derive(Default)]
pub(super) struct Drawings(HashMap<String, Option<(Node, usize)>>);
impl Drawings {
    fn prepare(
        &mut self,
        key: &str,
        sizes: &HashMap<String, u64>,
        read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
        active: &dyn Fn() -> bool,
    ) {
        let svg = extension(key).eq_ignore_ascii_case("svg");
        if self.0.contains_key(key)
            || self.0.len() >= 24
            || sizes
                .get(key)
                .is_some_and(|&s| !vector::allows_size(s, svg))
            || !active()
        {
            return;
        }
        let projected = read(key)
            .and_then(|bytes| vector::project(&bytes, svg, active))
            .and_then(|v| {
                let size = serde_json::to_vec(&v).ok()?.len() + 8;
                Some((v, size))
            });
        self.0.insert(key.to_owned(), projected);
    }
}

impl Parts<'_, '_> {
    // An SVG paired with a PNG can fall back to that PNG at display time.
    // A standalone vector has no such alternative. Give small slide-owned
    // graphics the first read slots, ahead of optional template artwork.
    pub(super) fn prepare_unpaired(&mut self, sizes: &HashMap<String, u64>) {
        for source in &self.pending_pictures {
            if let Some(key) = source
                .vector
                .as_deref()
                .filter(|k| source.raster.is_none() && sizes.get(*k).is_some_and(|s| *s <= 8192))
            {
                self.drawings.prepare(key, sizes, self.read, self.active);
            }
        }
    }

    pub(super) fn defer_picture(&mut self, n: &mut Node, path: Option<&String>, links: &Links) {
        let alt =
            n.a.get("svgAlt")
                .and_then(|id| links.get(id))
                .filter(|(kind, s)| {
                    kind == "image"
                        && s.starts_with(if self.paged_word {
                            "word/media/"
                        } else {
                            "ppt/media/"
                        })
                        && extension(s).eq_ignore_ascii_case("svg")
                })
                .map(|(_, s)| s);
        let vector = alt.or_else(|| path.filter(|s| is_vector(s))).cloned();
        let raster = path.filter(|s| !is_vector(s)).cloned();
        n.a.clear();
        if (raster.is_none() && vector.is_none()) || self.pending_pictures.len() >= 256 {
            self.incomplete = true;
            return;
        }
        n.a.insert("slot".into(), self.pending_pictures.len().to_string());
        self.pending_pictures.push(Source { raster, vector });
    }

    pub(super) fn resolve_pictures(
        &mut self,
        pages: &mut [Node],
        styles: &mut [Node],
        sizes: &HashMap<String, u64>,
        remaining: usize,
        page_pictures: &mut HashMap<String, OfficePicture>,
        paged: bool,
    ) {
        let mut selectors = HashMap::<&str, String>::new();
        let sources = std::mem::take(&mut self.pending_pictures);
        let mut drawings = std::mem::take(&mut self.drawings);
        let mut rasters = HashMap::new();
        let mut paths = Vec::new();
        // Keep the number of vector reads and total bytes bounded even if
        // one drawing has many aliases. Never attempt to load an external URL.
        let mut budget = remaining.saturating_sub(128);
        // A page can have fallen back to plain text. Do not resolve its
        // unused slots or let them take quota from the rest of the deck.
        fn mark(node: &Node, used: &mut [bool]) {
            if let Some(slot) = node
                .a
                .get("slot")
                .and_then(|i| i.parse::<usize>().ok())
                .and_then(|i| used.get_mut(i))
            {
                *slot = true;
            }
            for child in &node.c {
                mark(child, used);
            }
        }
        let mut used = vec![false; sources.len()];
        for node in pages.iter().chain(styles.iter()) {
            mark(node, &mut used);
        }
        let mut selected = vec![false; sources.len()];
        let mut vectors = 0;
        // Reserve room for all possible bitmap references before spending
        // space on inline geometry. A late photo should still be loadable.
        let mut reserved = if paged {
            used.iter().filter(|u| **u).count() * 100
        } else {
            0
        };
        let mut priority: Vec<_> = sources.iter().enumerate().collect();
        priority.sort_by_key(|(_, s)| s.raster.is_some());
        for (index, source) in priority {
            if !used[index] {
                continue;
            }
            if let Some(key) = source.vector.as_deref() {
                drawings.prepare(key, sizes, self.read, self.active);
                if let Some(Some((_, size))) = drawings.0.get(key) {
                    if let Some(left) = budget
                        .checked_sub(*size)
                        .filter(|&left| vectors < 64 && left >= reserved.saturating_sub(100))
                    {
                        reserved = reserved.saturating_sub(100);
                        vectors += 1;
                        selected[index] = true;
                        budget = left;
                        continue;
                    }
                }
            }
            if paged {
                continue;
            }
            if let Some(key) = source.raster.as_deref() {
                let count = rasters.entry(key).or_insert(0usize);
                if *count == 0 {
                    paths.push(key);
                }
                *count += 1;
            }
        }
        paths.sort_by_key(|key| {
            let size = sizes.get(*key).copied().unwrap_or(0);
            // Give repeated icons the first decode slots. A single photo
            // can otherwise consume most of the remaining wall-clock budget.
            let icon = rasters[key] > 1 && size <= 8 * 1024;
            (
                !icon,
                size > 128 * 1024,
                std::cmp::Reverse(rasters[key]),
                size,
            )
        });
        for key in paths {
            if self.attempts >= 16 || !(self.active)() {
                break;
            }
            self.image(key);
        }
        let allow_tmp = paged
            && self.paged_word
            && sources.iter().zip(&used).any(|(src, used)| {
                *used
                    && src
                        .raster
                        .as_deref()
                        .is_some_and(|name| extension(name).eq_ignore_ascii_case("tmp"))
            })
            && (self.read)("[Content_Types].xml").is_some_and(|xml| tmp_png(&xml, self.active));
        let mut refs = 0;
        let mut attach = |node: &mut Node, index: usize| {
            let src = sources.get(index)?;
            if paged && !selected[index] {
                let key = src.raster.as_deref()?;
                let image = OfficePicture::new(key, *sizes.get(key)?, self.paged_word, allow_tmp)?;
                let selector = selectors
                    .entry(key)
                    .or_insert_with(|| format!("preview-asset-slide-{}", uuid::Uuid::new_v4()));
                budget = budget.checked_sub(selector.len() + image.output_mime().len() + 32)?;
                node.a.insert("token".into(), selector.clone());
                node.a.insert("mime".into(), image.output_mime().into());
                page_pictures.entry(selector.clone()).or_insert(image);
                return Some(());
            }
            if refs >= 64 {
                return None;
            }
            if selected[index] {
                let (v, _) = drawings.0.get(src.vector.as_deref()?)?.as_ref()?;
                node.c.push(v.clone());
            } else {
                let (token, mime) = self.assets.get(src.raster.as_ref()?)?;
                budget = budget.checked_sub(token.len() + mime.len() + 32)?;
                node.a.insert("token".into(), token.clone());
                node.a.insert("mime".into(), mime.clone());
            }
            refs += 1;
            Some(())
        };
        fn visit(
            n: &mut Node,
            f: &mut impl FnMut(&mut Node, usize) -> Option<()>,
            incomplete: &mut bool,
        ) {
            if let Some(index) = n.a.remove("slot") {
                if index.parse().ok().and_then(|i| f(n, i)).is_none() {
                    *incomplete = true;
                }
            }
            for c in &mut n.c {
                visit(c, f, incomplete);
            }
        }
        for n in styles.iter_mut().chain(pages) {
            visit(n, &mut attach, &mut self.incomplete);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn office_word_png_alias_requires_one_unambiguous_declaration() {
        let png = r#"<Default Extension="tmp" ContentType="image/png"/>"#;
        let accept = |s: &str| tmp_png(format!("<Types>{s}</Types>").as_bytes(), &|| true);
        assert!(accept(png));
        assert!(!accept(""));
        assert!(!accept(&png.repeat(2)));
        assert!(!accept(
            &png.replace("image/png", "application/octet-stream")
        ));
        assert!(!accept(&format!(
            r#"{png}<Override PartName="/word/media/image1.TMP" ContentType="image/svg+xml"/>"#
        )));
        assert!(!accept(&format!("<nested>{png}</nested>")));
        assert!(OfficePicture::new("word/media/image1.tmp", 80, true, false).is_none());
        assert!(OfficePicture::new("ppt/media/image1.tmp", 80, false, true).is_none());
        assert!(
            OfficePicture::new("word/media/image1.tmp", MAX_PICTURE_BYTES + 1, true, true)
                .is_none()
        );
        assert_eq!(
            OfficePicture::new("word/media/image1.tmp", 80, true, true)
                .unwrap()
                .mime,
            "image/png"
        );
    }
}
