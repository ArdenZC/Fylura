//! Manifest order or complete Word body blocks determine page boundaries.
//! Clients receive only opaque, session-bound selectors;
//! a page number, file name or relationship from the renderer is never trusted.
use super::*;

pub(crate) enum OfficeAsset {
    Page(OfficePage),
    Picture(OfficePicture),
}

#[derive(Clone, Copy)]
pub(crate) struct OfficePage {
    pub(super) index: usize,
    pub(super) count: usize,
    pub(crate) word: bool,
}

impl OfficePage {
    /// Small decks keep the existing single response. Larger decks get a
    /// bounded directory and a separate XML/geometry budget for each page.
    pub(in crate::content) fn select(
        parts: &mut Vec<String>,
        slide_bytes: u64,
        requested: Option<Self>,
    ) -> Result<Option<Self>, DbError> {
        let count = parts.len();
        if requested.is_none() && (count <= 1 || count <= 8 && slide_bytes <= 512 * 1024) {
            return Ok(None);
        }
        let page = requested.unwrap_or(Self {
            index: 0,
            count,
            word: false,
        });
        if page.word || page.count != count || count > 512 || page.index >= count {
            return Err(invalid());
        }
        let selected = parts.swap_remove(page.index);
        parts.clear();
        parts.push(selected);
        Ok(Some(page))
    }

    pub(in crate::content) fn directory(self, layout: &mut Option<OfficeLayout>) {
        let layout = layout.get_or_insert_with(|| OfficeLayout {
            incomplete: true,
            pages: vec![Node {
                a: HashMap::from([("type".into(), "textOnly".into())]),
                ..Node::default()
            }],
            ..OfficeLayout::default()
        });
        let tokens = if self.word {
            &mut layout.word_tokens
        } else {
            &mut layout.slide_tokens
        };
        *tokens = (0..self.count)
            .map(|_| format!("preview-asset-page-{}", uuid::Uuid::new_v4()))
            .collect();
    }
}

impl OfficeLayout {
    pub(crate) fn office_asset(&self, token: &str) -> Option<OfficeAsset> {
        let word = !self.word_tokens.is_empty();
        let tokens = if word {
            &self.word_tokens
        } else {
            &self.slide_tokens
        };
        if let Some(index) = tokens.iter().position(|id| id == token) {
            return Some(OfficeAsset::Page(OfficePage {
                index,
                count: tokens.len(),
                word,
            }));
        }
        self.page_picture(token).map(OfficeAsset::Picture)
    }

    /// Only the live generation may register selectors. Keep at most one
    /// selector per member even if a viewer repeatedly visits the same slide.
    pub(crate) fn register_pictures(&mut self, page: &mut Self) -> Option<()> {
        if self.slide_tokens.is_empty() && self.word_tokens.is_empty()
            || !page.slide_tokens.is_empty()
            || !page.word_tokens.is_empty()
        {
            return None;
        }
        let mut aliases = HashMap::new();
        for (token, picture) in page.page_pictures.drain() {
            if let Some((current, _)) = self.page_pictures.iter().find(|(_, v)| **v == picture) {
                aliases.insert(token, current.clone());
            } else {
                if self.page_pictures.len() >= 1000 || self.page_pictures.contains_key(&token) {
                    return None;
                }
                self.page_pictures.insert(token, picture);
            }
        }
        fn replace(node: &mut Node, aliases: &HashMap<String, String>) {
            if let Some(token) = node.a.get_mut("token") {
                if let Some(current) = aliases.get(token) {
                    token.clone_from(current);
                }
            }
            for child in &mut node.c {
                replace(child, aliases);
            }
        }
        if !aliases.is_empty() {
            for node in page.pages.iter_mut().chain(&mut page.styles) {
                replace(node, &aliases);
            }
        }
        Some(())
    }
}
