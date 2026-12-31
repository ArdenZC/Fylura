//! Resolve only active Word headers and footers, using each part's own relationship scope.
//! No field instruction, document setting or package path is sent to the webview.
use super::*;
use crate::content::office_layout::attr;
use quick_xml::events::BytesStart;
use std::collections::BTreeMap;

fn page_field(s: &str) -> Option<&'static str> {
    if s.len() > 128 {
        return None;
    }
    match s
        .split_ascii_whitespace()
        .next()?
        .to_ascii_uppercase()
        .as_str()
    {
        "PAGE" => Some("pageNumber"),
        "NUMPAGES" => Some("pageCount"),
        _ => None,
    }
}

#[derive(Default)]
pub(super) struct PageFields {
    pub reading: bool,
    code: Option<String>,
    replacing: bool,
}

impl PageFields {
    pub fn collect(&mut self, event: &Event<'_>) -> Result<(), DbError> {
        if self.reading {
            if let (Some(code), Event::Text(t)) = (&mut self.code, event) {
                if code.len() + t.len() <= 128 {
                    code.push_str(&t.xml10_content().map_err(|_| invalid())?);
                } else {
                    self.code = None;
                }
            }
        }
        Ok(())
    }
    pub fn handle(
        &mut self,
        kind: &str,
        e: &BytesStart<'_>,
        parent: &mut Node,
    ) -> Result<bool, DbError> {
        let field = match kind {
            "instrText" => {
                self.reading = true;
                return Ok(true);
            }
            "fldSimple" => attr(e, b"w:instr")?.as_deref().and_then(page_field),
            "fldChar" => match attr(e, b"w:fldCharType")?.as_deref() {
                Some("begin") => {
                    self.code = Some(String::new());
                    self.replacing = false;
                    None
                }
                Some(action @ ("separate" | "end")) => {
                    let field = self.code.take().as_deref().and_then(page_field);
                    self.replacing = field.is_some() && action == "separate";
                    field
                }
                _ => None,
            },
            "t" if self.replacing => return Ok(true),
            _ => None,
        };
        if let Some(k) = field {
            parent.c.push(Node {
                k: k.into(),
                ..Default::default()
            });
            Ok(true)
        } else {
            Ok(false)
        }
    }
}

fn enabled(n: &Node) -> bool {
    !matches!(
        n.a.get("val").map(String::as_str),
        Some("false" | "0" | "off")
    )
}

fn even_pages(source: &mut Parts<'_, '_>, links: &Links) -> bool {
    if !links
        .values()
        .any(|(kind, name)| kind == "settings" && name == "word/settings.xml")
    {
        return false;
    }
    let Some(xml) = (source.read)("word/settings.xml") else {
        return false;
    };
    let mut even = false;
    let valid = walk(&xml, source.active, |event, depth| {
        let direct = if matches!(event, Event::Start(_)) {
            depth == 2
        } else {
            depth == 1
        };
        if let Event::Empty(e) | Event::Start(e) = event {
            if direct && e.local_name().as_ref() == b"evenAndOddHeaders" {
                even = !matches!(attr(&e, b"w:val")?.as_deref(), Some("false" | "0" | "off"));
            }
        }
        Ok(())
    });
    valid.is_ok() && even
}

fn section(n: &Node) -> Option<&Node> {
    match n.k.as_str() {
        "sectPr" => Some(n),
        "p" => {
            n.c.iter()
                .find(|p| p.k == "pPr")?
                .c
                .iter()
                .find(|s| s.k == "sectPr")
        }
        _ => None,
    }
}

pub(super) fn attach_margins(source: &mut Parts<'_, '_>, doc: &mut Node, links: &Links) {
    let even = doc.c.iter().filter_map(section).any(|s| {
        s.c.iter().any(|n| {
            matches!(n.k.as_str(), "headerReference" | "footerReference")
                && n.a.get("type").is_some_and(|t| t == "even")
        })
    }) && even_pages(source, links);
    let mut current = BTreeMap::new();
    let mut needed = Vec::new();
    for sect in doc.c.iter().filter_map(section) {
        let first = sect.c.iter().any(|n| n.k == "titlePg" && enabled(n));
        for n in &sect.c {
            let role = match n.k.as_str() {
                "headerReference" => "header",
                "footerReference" => "footer",
                _ => continue,
            };
            let variant = n.a.get("type").map(String::as_str).unwrap_or("default");
            if matches!(variant, "default" | "first" | "even") {
                if let Some(id) = n.a.get("id") {
                    current.insert((role, variant), id);
                }
            }
        }
        for (&(role, variant), &id) in &current {
            if (variant == "first" && !first) || (variant == "even" && !even) {
                continue;
            }
            if needed.contains(&(role, id)) {
                continue;
            }
            if needed.len() >= 12 {
                source.incomplete = true;
            } else {
                needed.push((role, id));
            }
        }
    }
    let mut stories = Vec::new();
    for (role, id) in needed {
        let Some((_, part)) = links.get(id).filter(|(kind, part)| {
            kind == role
                && part
                    .strip_prefix("word/")
                    .and_then(|s| s.strip_prefix(role))
                    .and_then(|s| s.strip_suffix(".xml"))
                    .is_some_and(|s| s.bytes().all(|x| x.is_ascii_digit()))
        }) else {
            source.incomplete = true;
            continue;
        };
        let root = if role == "header" { "hdr" } else { "ftr" };
        let Some(mut story) = (source.read)(part)
            .and_then(|xml| parse_nodes(&xml, false, false, source.active, Some(root)).ok())
        else {
            source.incomplete = true;
            continue;
        };
        let rels = source.links(part);
        source.attach(&mut story, &rels, "word", false);
        story.k = role.into();
        story.a.insert("id".into(), id.clone());
        stories.push(story);
    }
    doc.c.extend(stories);
    if even {
        doc.c.push(Node {
            k: "evenAndOddHeaders".into(),
            ..Default::default()
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn office_word_margins_read_only_active_stories_and_resolve_local_images() {
        let body = br#"<w:document><w:body><w:p><w:r><w:t>Body</w:t></w:r></w:p>
        <w:sectPr><w:headerReference w:type="default" r:id="a"/>
        <w:headerReference w:type="first" r:id="b"/>
        <w:headerReference w:type="even" r:id="c"/>
        <w:footerReference w:type="default" r:id="d"/>
        <w:sectPrChange><w:sectPr><w:headerReference w:type="default" r:id="z"/>
        </w:sectPr></w:sectPrChange>
        <w:pgMar w:header="720" w:footer="500"/></w:sectPr></w:body></w:document>"#;
        let links = br#"<Relationships>
        <Relationship Id="a" Type="o/header" Target="header1.xml"/>
        <Relationship Id="b" Type="o/header" Target="header2.xml"/>
        <Relationship Id="c" Type="o/header" Target="header3.xml"/>
        <Relationship Id="d" Type="o/footer" Target="footer1.xml"/>
        <Relationship Id="i" Type="o/image" Target="media/body.png"/>
        <Relationship Id="z" Type="o/header" Target="header4.xml"/></Relationships>"#;
        let header = br#"<w:hdr><w:p><w:r><w:t>Logo</w:t><a:blip r:embed="i"/></w:r>
        <w:del><w:r><w:t>DELETED</w:t></w:r></w:del>
        <w:r><w:rPr><w:vanish/></w:rPr><w:t>HIDDEN</w:t></w:r></w:p></w:hdr>"#;
        let local=br#"<Relationships><Relationship Id="i" Type="o/image" Target="media/logo.png"/></Relationships>"#;
        let footer = br#"<w:ftr><w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r>
        <w:r><w:instrText> PA</w:instrText><w:instrText>GE \* MERGEFORMAT</w:instrText></w:r>
        <w:r><w:fldChar w:fldCharType="separate"/><w:t>OLD</w:t></w:r>
        <w:r><w:fldChar w:fldCharType="end"/><w:t> of </w:t></w:r>
        <w:fldSimple w:instr=" NUMPAGES "><w:r><w:t>OLD</w:t></w:r></w:fldSimple>
        <w:r><w:instrText>INCLUDETEXT forbidden</w:instrText></w:r></w:p></w:ftr>"#;
        let layout = Projection {
            data: None,
            publish: &mut |b| {
                assert_eq!(b, b"logo");
                Some(("preview-asset-1".into(), "image/png".into()))
            },
        }
        .collect(
            "docx",
            &["word/document.xml".into()],
            &[body.to_vec()],
            "",
            |name| match name {
                "word/styles.xml" | "word/_rels/footer1.xml.rels" => None,
                "word/_rels/document.xml.rels" => Some(links.to_vec()),
                "word/header1.xml" => Some(header.to_vec()),
                "word/footer1.xml" => Some(footer.to_vec()),
                "word/_rels/header1.xml.rels" => Some(local.to_vec()),
                "word/media/logo.png" => Some(b"logo".to_vec()),
                _ => panic!("unexpected part {name}"),
            },
            &|| true,
        )
        .unwrap();
        assert!(!layout.incomplete);
        let out = serde_json::to_string(&layout).unwrap();
        for s in ["Logo", "pageNumber", "pageCount", "preview-asset-1", " of "] {
            assert!(out.contains(s), "{out}");
        }
        for s in [
            "HIDDEN",
            "DELETED",
            "OLD",
            "MERGEFORMAT",
            "forbidden",
            "media/",
            "header1.xml",
        ] {
            assert!(!out.contains(s), "{out}");
        }
    }

    #[test]
    fn office_word_first_and_even_stories_require_their_settings() {
        let body = br#"<w:document><w:body><w:p/><w:sectPr><w:titlePg/>
        <w:headerReference w:type="first" r:id="a"/>
        <w:headerReference w:type="even" r:id="b"/></w:sectPr></w:body></w:document>"#;
        let links = br#"<Relationships><Relationship Id="a" Type="o/header" Target="header1.xml"/>
        <Relationship Id="b" Type="o/header" Target="header2.xml"/>
        <Relationship Id="s" Type="o/settings" Target="settings.xml"/></Relationships>"#;
        for (enabled, setting) in [
            (true, "<w:evenAndOddHeaders/>"),
            (false, r#"<w:evenAndOddHeaders w:val="0"/>"#),
        ] {
            let layout = Projection {
                data: None,
                publish: &mut |_| None,
            }
            .collect(
                "docx",
                &["word/document.xml".into()],
                &[body.to_vec()],
                "",
                |name| match name {
                    "word/_rels/document.xml.rels" => Some(links.to_vec()),
                    "word/settings.xml" => {
                        Some(format!("<w:settings>{setting}</w:settings>").into_bytes())
                    }
                    "word/header1.xml" => {
                        Some(b"<w:hdr><w:p><w:r><w:t>Cover</w:t></w:r></w:p></w:hdr>".to_vec())
                    }
                    "word/header2.xml" => {
                        assert!(enabled);
                        Some(b"<w:hdr><w:p><w:r><w:t>Even</w:t></w:r></w:p></w:hdr>".to_vec())
                    }
                    _ => None,
                },
                &|| true,
            )
            .unwrap();
            assert!(!layout.incomplete);
            let out = serde_json::to_string(&layout).unwrap();
            assert!(out.contains("Cover"));
            assert_eq!(out.contains("Even"), enabled);
            assert_eq!(out.contains("evenAndOddHeaders"), enabled);
        }
    }

    #[test]
    fn office_word_rejects_invalid_or_external_margin_parts() {
        let body =
            br#"<w:document><w:sectPr><w:titlePg/><w:headerReference w:type="first" r:id="a"/>
        <w:headerReference w:type="default" r:id="b"/><w:footerReference w:type="default" r:id="c"/>
        </w:sectPr></w:document>"#;
        let links=br#"<Relationships>
        <Relationship Id="a" Type="o/header" Target="https://outside.example/header1.xml" TargetMode="External"/>
        <Relationship Id="b" Type="o/header" Target="comments.xml"/>
        <Relationship Id="c" Type="o/footer" Target="footer1.xml"/></Relationships>"#;
        let layout = Projection {
            data: None,
            publish: &mut |_| panic!("no images"),
        }
        .collect(
            "docx",
            &["word/document.xml".into()],
            &[body.to_vec()],
            "",
            |name| match name {
                "word/styles.xml" => None,
                "word/_rels/document.xml.rels" => Some(links.to_vec()),
                "word/footer1.xml" => Some(b"<w:comments><w:t>private</w:t></w:comments>".to_vec()),
                _ => panic!("unexpected part {name}"),
            },
            &|| true,
        )
        .unwrap();
        assert!(layout.incomplete);
        assert!(!serde_json::to_string(&layout).unwrap().contains("private"));
    }
}
