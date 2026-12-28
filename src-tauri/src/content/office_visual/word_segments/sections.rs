//! A Word section is described at its end. Carry only the active paper
//! geometry and relationship selectors into a fragment, never runs, tracked
//! revisions, inactive alternate branches or the contents of another story.
use super::{invalid, DbError, Event, Range};
use crate::content::office_layout::attr;
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Body,
    Control,
    Paragraph,
    Properties,
    Section,
    Other,
}

type References = BTreeMap<(bool, String), Range<usize>>;

struct Section {
    first: usize,
    span: Range<usize>,
    paper: Vec<Range<usize>>,
    refs: References,
    title: Option<Range<usize>>,
}

// Accept both XML spellings of an empty Word property. Only copy its
// opening tag and attributes, never content nested inside the property.
fn append_property(xml: &[u8], span: &Range<usize>, out: &mut Vec<u8>) -> Result<(), DbError> {
    let start = xml
        .get(span.clone())
        .and_then(|raw| raw.strip_suffix(b">"))
        .ok_or_else(invalid)?;
    out.extend_from_slice(start);
    if !start.ends_with(b"/") {
        out.push(b'/');
    }
    out.push(b'>');
    Ok(())
}

#[derive(Default)]
pub(super) struct Sections {
    stack: Vec<Kind>,
    first: Option<usize>,
    sections: Vec<Section>,
}

impl Sections {
    pub(super) fn observe(&mut self, event: &Event<'_>, span: Range<usize>) -> Result<(), DbError> {
        let e = match event {
            Event::Start(e) | Event::Empty(e) => e,
            Event::End(_) => {
                if self.stack.pop() == Some(Kind::Section) {
                    self.sections.last_mut().ok_or_else(invalid)?.span.end = span.end;
                }
                return Ok(());
            }
            _ => return Ok(()),
        };
        let tag = e.local_name();
        let parent = self.stack.last().copied().unwrap_or(Kind::Body);
        let kind = match (parent, tag.as_ref()) {
            (Kind::Body, b"sdt") => Kind::Control,
            (Kind::Control, b"sdtContent") | (Kind::Body, b"ins" | b"moveTo" | b"customXml") => {
                Kind::Body
            }
            (Kind::Body, b"p" | b"tbl") => {
                self.first.get_or_insert(span.start);
                if tag.as_ref() == b"p" {
                    Kind::Paragraph
                } else {
                    Kind::Other
                }
            }
            (Kind::Paragraph, b"pPr") => Kind::Properties,
            (Kind::Properties, b"sectPr") | (Kind::Body, b"sectPr")
                if parent == Kind::Properties || self.stack.is_empty() =>
            {
                // Stop carrying metadata for implausibly large section counts.
                // Original in-fragment properties still pass through untouched.
                if self.sections.len() == 8192 {
                    if matches!(event, Event::Start(_)) {
                        self.stack.push(Kind::Other);
                    }
                    return Ok(());
                }
                self.sections.push(Section {
                    first: self.first.take().unwrap_or(span.start),
                    span: span.clone(),
                    paper: Vec::new(),
                    refs: References::new(),
                    title: None,
                });
                Kind::Section
            }
            _ => Kind::Other,
        };
        if matches!(event, Event::Start(_)) {
            self.stack.push(kind);
        }
        if parent == Kind::Section && span.len() <= 1024 {
            let section = self.sections.last_mut().ok_or_else(invalid)?;
            match tag.as_ref() {
                b"pgSz" | b"pgMar" if section.paper.len() < 2 => section.paper.push(span),
                b"titlePg" => section.title = Some(span),
                b"headerReference" | b"footerReference" => {
                    let variant = attr(e, b"w:type")?.unwrap_or_else(|| "default".into());
                    if matches!(variant.as_str(), "default" | "first" | "even") {
                        section
                            .refs
                            .insert((tag.as_ref() == b"headerReference", variant), span);
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    pub(super) fn append(
        self,
        xml: &[u8],
        selected: &Range<usize>,
        out: &mut Vec<u8>,
    ) -> Result<(), DbError> {
        let mut refs = References::new();
        let mut cursor = selected.start;
        let mut inherited = false;
        for section in self.sections {
            if section.first >= selected.end {
                break;
            }
            refs.extend(section.refs);
            if section.span.end <= selected.start {
                inherited = true;
                continue;
            }
            // Preserve ordinary sections. Only the entering section may need
            // inherited refs, and only the trailing section can lie outside.
            let outside = section.span.start >= selected.end;
            if outside || inherited || section.first < selected.start {
                let cut = section.span.start.min(selected.end);
                out.extend_from_slice(xml.get(cursor..cut).ok_or_else(invalid)?);
                out.extend_from_slice(b"<sectPr>");
                for range in section.paper.iter().chain(refs.values()) {
                    append_property(xml, range, out)?;
                }
                if let Some(title) = section.title.filter(|_| section.first >= selected.start) {
                    append_property(xml, &title, out)?;
                }
                out.extend_from_slice(b"</sectPr>");
                cursor = section.span.end.min(selected.end);
            }
            inherited = false;
            if outside {
                break;
            }
        }
        out.extend_from_slice(xml.get(cursor..selected.end).ok_or_else(invalid)?);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::OfficePage;

    #[test]
    fn office_word_segments_inherit_only_active_margins_across_body_controls() {
        let text = "x".repeat(14 * 1024);
        let doc = format!(
            r#"<w:document><w:body>
            <w:sdt><w:sdtContent><w:p><w:pPr><w:sectPr>
              <w:headerReference w:type="default" r:id="normal"></w:headerReference>
              <w:headerReference w:type="first" r:id="cover"/>
              <w:footerReference w:type="default" r:id="old"/>
              <w:titlePg/><w:pgSz w:w="9000"/>
            </w:sectPr></w:pPr><w:r><w:t>Title{text}</w:t></w:r></w:p></w:sdtContent></w:sdt>
            <w:p><w:r><w:t>Start{text}</w:t></w:r></w:p>
            <w:del><w:p><w:pPr><w:sectPr><w:headerReference w:type="default" r:id="deleted"/></w:sectPr></w:pPr></w:p></w:del>
            <w:p><w:r><w:t>Middle{text}</w:t></w:r></w:p>
            <w:p><w:r><w:t>End{text}</w:t></w:r></w:p>
            <w:sectPr><w:titlePg/><w:pgSz w:w="12345"></w:pgSz><w:pgMar w:top="1440">
                <w:t>unrelated</w:t></w:pgMar>
              <w:headerReference w:type="even" r:id="alternate"/>
              <w:footerReference w:type="default" r:id="next"/>
              <w:sectPrChange><w:sectPr><w:headerReference w:type="default" r:id="previous"/></w:sectPr></w:sectPrChange>
            </w:sectPr></w:body></w:document>"#
        );
        let part = |index| {
            let mut xml = doc.as_bytes().to_vec();
            let request = OfficePage {
                index,
                count: 4,
                word: true,
            };
            OfficePage::word_segment(&mut xml, Some(request), &|| true).unwrap();
            String::from_utf8(xml).unwrap()
        };
        let cover = part(0);
        assert!(cover.contains("9000") && !cover.contains("12345"));
        assert!(!cover.contains("alternate"));
        assert!(part(1).contains("titlePg"));
        for page in [part(2), part(3)] {
            assert!(page.contains("12345") && page.contains("1440"));
            assert!(page.contains("normal") && page.contains("alternate") && page.contains("next"));
            assert!(page.contains(r#"r:id="normal"/>"#));
            for inactive in [
                "titlePg",
                "old",
                "previous",
                "deleted",
                "unrelated",
                "Start",
                "Title",
            ] {
                assert!(!page.contains(inactive), "unexpected {inactive}");
            }
        }
    }
}
