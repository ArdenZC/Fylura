//! Large Word previews are divided at complete body children. A table,
//! tracked change, field container or content control is never cut in half.
//! Byte ranges live only for this parse and are rebuilt on every request.
use super::*;
use crate::content::office_layout::walk_spans;
use std::ops::Range;

mod sections;

#[derive(Default)]
struct Load {
    bytes: usize,
    elements: usize,
    text: usize,
    images: usize,
}

impl Load {
    fn would_overflow(&self, block: &Self) -> bool {
        self.bytes + block.bytes > 160 * 1024
            || self.text + block.text > 24 * 1024
            || self.elements + block.elements > 8000
            || self.images + block.images > 16
    }
    fn add(&mut self, block: &Self) {
        self.bytes += block.bytes;
        self.elements += block.elements;
        self.text += block.text;
        self.images += block.images;
    }
}

impl OfficePage {
    pub(in crate::content) fn word_segment(
        xml: &mut Vec<u8>,
        requested: Option<Self>,
        active: &dyn Fn() -> bool,
    ) -> Result<Option<Self>, DbError> {
        let mut ranges = Vec::<Range<usize>>::new();
        let mut start = 0;
        let mut block_start = 0;
        let mut block = Load::default();
        let mut current = Load::default();
        let mut body = false;
        let mut found = false;
        let mut document = false;
        let mut boundary = false;
        let mut sections = sections::Sections::default();
        let mut valid = true;
        walk_spans(xml, active, |event, depth, span| {
            let open = matches!(event, Event::Start(_));
            let empty = matches!(event, Event::Empty(_));
            let end = matches!(event, Event::End(_));
            let level = depth + i32::from(empty);
            if let Event::Start(e) | Event::Empty(e) = &event {
                let name = e.local_name();
                let tag = name.as_ref();
                if level == 1 {
                    valid &= !document;
                    document = open && tag == b"document";
                }
                if level == 2 && tag == b"body" && open && document {
                    valid &= !found;
                    found = true;
                    body = true;
                    start = span.end;
                }
                if !body || level < 3 {
                    return Ok(());
                }
                if level == 3 {
                    block_start = span.start;
                    block = Load::default();
                    boundary = matches!(tag, b"p" | b"tbl" | b"sdt" | b"customXml");
                }
                block.elements += 1;
                block.images += usize::from(tag == b"blip");
            }
            if !body {
                return Ok(());
            }
            if level >= 3 {
                sections.observe(&event, span.clone())?;
            }
            if matches!(
                event,
                Event::Text(_) | Event::CData(_) | Event::GeneralRef(_)
            ) {
                block.text += span.len();
            }
            if level == 3 && (end || empty) {
                block.bytes = span.end - block_start;
                if boundary && current.elements > 0 && current.would_overflow(&block) {
                    if ranges.len() >= 511 {
                        return Err(invalid());
                    }
                    ranges.push(start..block_start);
                    start = block_start;
                    current = Load::default();
                }
                current.add(&block);
            }
            if end && depth == 2 {
                ranges.push(start..span.start);
                body = false;
            }
            Ok(())
        })?;
        let count = ranges.len();
        if !valid || count < 2 {
            return if requested.is_none() {
                Ok(None)
            } else {
                Err(invalid())
            };
        }
        let page = requested.unwrap_or(Self {
            index: 0,
            count,
            word: true,
        });
        if !page.word || page.count != count || !active() {
            return Err(invalid());
        }
        let selected = ranges.get(page.index).ok_or_else(invalid)?;
        let mut fragment = Vec::with_capacity(selected.len() + 128);
        fragment.extend_from_slice(b"<document><body>");
        sections.append(xml, selected, &mut fragment)?;
        fragment.extend_from_slice(b"</body></document>");
        *xml = fragment;
        Ok(Some(page))
    }
}
