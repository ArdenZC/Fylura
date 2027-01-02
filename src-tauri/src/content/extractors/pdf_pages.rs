//! Select text streams from a single, unambiguous page tree. This is only
//! for Content Understanding, never the PDF viewer. Unsupported revisions
//! must not fall back to scraping every stream in physical file order.
use super::{
    pdf_budget_check, PdfCancellation, PdfStop, PDF_MAX_OBJECTS, PDF_MAX_TEMP_BUFFER_BYTES,
};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    time::Instant,
};

mod metrics;
pub(super) mod objects;
mod visibility;
mod xref;

const AMBIGUOUS: PdfStop = PdfStop::Limit("content_pdf_ambiguous_revision");
type Ref = (usize, usize);

enum Value<'a> {
    Atom(&'a [u8]),
    Reference(Ref),
    Array(Vec<Value<'a>>),
    Dict(HashMap<&'a [u8], Value<'a>>),
}

impl<'a> Value<'a> {
    fn field(&self, key: &[u8]) -> Option<&Self> {
        match self {
            Self::Dict(dict) => dict.get(key),
            _ => None,
        }
    }

    fn kind(&self) -> &[u8] {
        match self.field(b"/Type") {
            Some(Self::Atom(value)) => value,
            _ => b"",
        }
    }

    fn reference(&self) -> Result<Ref, PdfStop> {
        match self {
            Self::Reference(id) => Ok(*id),
            _ => Err(AMBIGUOUS),
        }
    }
}

fn number(token: &[u8]) -> Option<usize> {
    std::str::from_utf8(token).ok()?.parse().ok()
}

fn separator(b: u8) -> bool {
    b.is_ascii_whitespace() || b"()<>[]/%".contains(&b)
}

// Keep strings and comments opaque. A literal such as "(/Contents 8 0 R)"
// must never be interpreted as a dictionary entry.
fn token<'a>(input: &mut &'a [u8]) -> Option<&'a [u8]> {
    loop {
        *input = input.trim_ascii_start();
        if input.first()? != &b'%' {
            break;
        }
        *input = &input[input.iter().position(|b| matches!(b, b'\n' | b'\r'))?..];
    }
    let size = match input[0] {
        b'(' => {
            let mut depth = 1;
            let mut i = 1;
            while depth > 0 {
                match input.get(i)? {
                    b'\\' => i += 1,
                    b'(' => depth += 1,
                    b')' => depth -= 1,
                    _ => {}
                }
                i += 1;
            }
            i
        }
        b'<' if input.starts_with(b"<<") => 2,
        b'>' if input.starts_with(b">>") => 2,
        b'<' => input.iter().position(|b| *b == b'>')? + 1,
        b'[' | b']' | b')' | b'>' => 1,
        _ => 1 + input[1..].iter().take_while(|b| !separator(**b)).count(),
    };
    let (value, rest) = input.split_at(size);
    *input = rest;
    Some(value)
}

fn parse<'a>(input: &mut &'a [u8], budget: &mut usize, depth: usize) -> Result<Value<'a>, PdfStop> {
    if depth > 32 || *budget == 0 {
        return Err(PdfStop::Limit("content_pdf_object_limit_exceeded"));
    }
    *budget -= 1;
    let first = token(input).ok_or(PdfStop::Invalid)?;
    match first {
        b"<<" => {
            let mut fields = HashMap::new();
            loop {
                let key = token(input).ok_or(PdfStop::Invalid)?;
                if key == b">>" {
                    break;
                }
                if !key.starts_with(b"/")
                    || key.contains(&b'#')
                    || fields
                        .insert(key, parse(input, budget, depth + 1)?)
                        .is_some()
                {
                    return Err(AMBIGUOUS);
                }
            }
            Ok(Value::Dict(fields))
        }
        b"[" => {
            let mut items = Vec::new();
            loop {
                let mut rest = *input;
                if token(&mut rest) == Some(b"]") {
                    *input = rest;
                    break;
                }
                items.push(parse(input, budget, depth + 1)?);
            }
            Ok(Value::Array(items))
        }
        b"]" | b">>" => Err(PdfStop::Invalid),
        _ => {
            let mut rest = *input;
            if let Some(id) = number(first) {
                if let Some(generation) = token(&mut rest).and_then(number) {
                    if token(&mut rest) == Some(b"R") {
                        *input = rest;
                        return Ok(Value::Reference((id, generation)));
                    }
                }
            }
            Ok(Value::Atom(first))
        }
    }
}

struct Object<'a> {
    value: Value<'a>,
    stream: Option<usize>,
    raw: Option<&'a [u8]>,
}

pub(super) struct Graph<'a> {
    objects: HashMap<Ref, Object<'a>>,
    physical: BTreeMap<usize, (Ref, usize, Object<'a>)>,
    remaining: usize,
}

impl<'a> Graph<'a> {
    pub(super) fn new() -> Self {
        Self {
            objects: HashMap::new(),
            physical: BTreeMap::new(),
            remaining: PDF_MAX_OBJECTS * 8,
        }
    }

    fn text_stream(&self, id: Ref) -> Result<usize, PdfStop> {
        let obj = self.get(id)?;
        if matches!(obj.value.kind(), b"/ObjStm" | b"/XRef")
            || obj.value.field(b"/DecodeParms").is_some()
        {
            return Err(AMBIGUOUS);
        }
        let length = self
            .resolve(obj.value.field(b"/Length").ok_or(AMBIGUOUS)?)?
            .integer()?;
        let extra = obj.raw.and_then(|raw| raw.get(length..)).ok_or(AMBIGUOUS)?;
        if !matches!(extra, b"" | b"\n" | b"\r" | b"\r\n") {
            return Err(AMBIGUOUS);
        }
        obj.value.check_filter()?;
        obj.stream.ok_or(AMBIGUOUS)
    }

    fn get(&self, id: Ref) -> Result<&Object<'a>, PdfStop> {
        self.objects.get(&id).ok_or(AMBIGUOUS)
    }

    fn resolve<'s>(&'s self, value: &'s Value<'a>) -> Result<&'s Value<'a>, PdfStop> {
        match value {
            Value::Reference(id) => Ok(&self.get(*id)?.value),
            _ => Ok(value),
        }
    }

    pub(super) fn pages(
        &mut self,
        bytes: &'a [u8],
        streams: &'a [Vec<u8>],
        max_pages: i64,
        deadline: Instant,
        cancel: Option<&dyn PdfCancellation>,
    ) -> Result<Vec<Page<'a>>, PdfStop> {
        let root = self.select_revision(bytes, streams, deadline, cancel)?;
        let mut count = 0;
        let catalog = &self.get(root)?.value;
        if catalog.kind() != b"/Catalog"
            || catalog.field(b"/OCProperties").is_some()
            || catalog.field(b"/AcroForm").is_some()
        {
            return Err(AMBIGUOUS);
        }
        let tree = catalog.field(b"/Pages").ok_or(AMBIGUOUS)?.reference()?;
        let mut visited = HashSet::new();
        let mut stack = vec![(tree, None, None, None)];
        let mut pages = Vec::new();
        let mut remaining = PDF_MAX_OBJECTS;
        let mut width_budget = PDF_MAX_OBJECTS * 8;
        while let Some((id, inherited, inherited_box, inherited_crop)) = stack.pop() {
            pdf_budget_check(visited.len(), bytes.len(), deadline, cancel)?;
            if !visited.insert(id) {
                return Err(AMBIGUOUS);
            }
            let node = &self.get(id)?.value;
            let resources = node.field(b"/Resources").or(inherited);
            let media = node.field(b"/MediaBox").or(inherited_box);
            let crop = node.field(b"/CropBox").or(inherited_crop);
            if let Some(crop) = crop {
                let area = visibility::bounds(self.resolve(crop)?)?;
                if area != visibility::bounds(self.resolve(media.ok_or(AMBIGUOUS)?)?)? {
                    return Err(AMBIGUOUS);
                }
            }
            match node.kind() {
                b"/Pages" => {
                    let kids = self.resolve(node.field(b"/Kids").ok_or(AMBIGUOUS)?)?;
                    let Value::Array(kids) = kids else {
                        return Err(AMBIGUOUS);
                    };
                    remaining = remaining.checked_sub(kids.len()).ok_or(AMBIGUOUS)?;
                    for kid in kids.iter().rev() {
                        stack.push((kid.reference()?, resources, media, crop));
                    }
                }
                b"/Page" => {
                    if node.field(b"/Annots").is_some() || node.field(b"/Group").is_some() {
                        return Err(AMBIGUOUS);
                    }
                    count += 1;
                    if count > max_pages {
                        return Err(PdfStop::Limit("content_pdf_page_limit_exceeded"));
                    }
                    let Some(contents) = node.field(b"/Contents") else {
                        continue;
                    };
                    let mut page = Page {
                        bounds: media
                            .map(|v| visibility::bounds(self.resolve(v)?))
                            .transpose()?,
                        ..Page::default()
                    };
                    let refs = match self.resolve(contents)? {
                        Value::Array(list) => list.as_slice(),
                        _ => std::slice::from_ref(contents),
                    };
                    remaining = remaining.checked_sub(refs.len()).ok_or(AMBIGUOUS)?;
                    for value in refs {
                        page.streams.push(self.text_stream(value.reference()?)?);
                    }
                    if let Some(resources) = resources {
                        if let Some(fonts) = self.resolve(resources)?.field(b"/Font") {
                            let Value::Dict(map) = self.resolve(fonts)? else {
                                return Err(AMBIGUOUS);
                            };
                            remaining = remaining.checked_sub(map.len()).ok_or(AMBIGUOUS)?;
                            for (name, font) in map {
                                let font = self.resolve(font)?;
                                if matches!(font.field(b"/Subtype"), Some(Value::Atom(b"/Type3"))) {
                                    return Err(AMBIGUOUS);
                                }
                                let id = page.metrics.len();
                                page.metrics.push(self.metrics(font, &mut width_budget)?);
                                page.metric_ids.insert(*name, id);
                                if let Some(mapping) = font.field(b"/ToUnicode") {
                                    let index = self.text_stream(mapping.reference()?)?;
                                    page.fonts.insert(*name, index);
                                }
                            }
                        }
                    }
                    pages.push(page);
                }
                _ => return Err(AMBIGUOUS),
            }
        }
        if count == 0 {
            return Err(PdfStop::Invalid);
        }
        Ok(pages)
    }
}

#[derive(Default)]
pub(super) struct Page<'a> {
    bounds: Option<[f64; 4]>,
    pub(super) streams: Vec<usize>,
    metrics: Vec<metrics::Metrics>,
    metric_ids: HashMap<&'a [u8], usize>,
    pub(super) fonts: HashMap<&'a [u8], usize>,
}

#[derive(Default)]
pub(super) struct TextState {
    active: Option<usize>,
    metric_id: Option<usize>,
    font_operand: bool,
    saved_fonts: Vec<(Option<usize>, Option<usize>)>,
    in_text: bool,
    array: bool,
    visibility: visibility::Visibility,
}

pub(super) type Maps = HashMap<usize, HashMap<Vec<u8>, String>>;

impl TextState {
    pub(super) fn show(
        &mut self,
        page: &Page<'_>,
        maps: &Maps,
        bytes: &[u8],
    ) -> Result<(), PdfStop> {
        let Some(id) = self.metric_id else {
            // Older unstyled streams do not select a font.
            return Ok(());
        };
        let metrics = &page.metrics[id];
        let cmap = self
            .active
            .map(|i| maps.get(&i).ok_or(AMBIGUOUS))
            .transpose()?;
        let step = if metrics.composite { 2 } else { 1 };
        if !bytes.len().is_multiple_of(step) || (metrics.composite && cmap.is_none()) {
            return Err(AMBIGUOUS);
        }
        for glyph in bytes.chunks_exact(step) {
            if cmap.is_some_and(|map| !map.contains_key(glyph)) {
                return Err(AMBIGUOUS);
            }
            let n = super::pdf_big_endian_value(glyph) as usize;
            self.visibility.glyph(metrics.width(n)?, page.bounds)?;
        }
        Ok(())
    }

    pub(super) fn map<'m>(
        &self,
        maps: &'m Maps,
        empty: &'m HashMap<Vec<u8>, String>,
    ) -> &'m HashMap<Vec<u8>, String> {
        self.active.and_then(|id| maps.get(&id)).unwrap_or(empty)
    }

    pub(super) fn visible(&self, remainder: &[u8]) -> Result<bool, PdfStop> {
        if !self.in_text {
            return Ok(false);
        }
        // /Contents is one program. If the operator is in another stream
        // we cannot discard its operand and then trust the old cursor.
        let mut rest = remainder;
        Ok(self.array || matches!(token(&mut rest).ok_or(AMBIGUOUS)?, b"Tj" | b"'" | b"\""))
    }

    pub(super) fn finish_page(&self) -> Result<(), PdfStop> {
        if self.in_text || self.array || !self.visibility.complete() {
            Err(AMBIGUOUS)
        } else {
            Ok(())
        }
    }

    pub(super) fn advance(&mut self, bytes: &[u8], page: &Page<'_>) -> Result<usize, PdfStop> {
        let mut rest = bytes;
        let op = token(&mut rest).ok_or(AMBIGUOUS)?;
        if self.array && op != b"]" {
            self.visibility
                .shift(visibility::decimal(op).ok_or(AMBIGUOUS)?);
            return Ok(bytes.len() - rest.len());
        }
        self.visibility.observe(op, &mut rest, page.bounds)?;
        match op {
            b"q" => self.saved_fonts.push((self.active, self.metric_id)),
            b"Q" => (self.active, self.metric_id) = self.saved_fonts.pop().ok_or(AMBIGUOUS)?,
            b"Tf" if !std::mem::take(&mut self.font_operand) || self.metric_id.is_none() => {
                return Err(AMBIGUOUS)
            }
            b"BT" if self.in_text => return Err(AMBIGUOUS),
            b"ET" if !self.in_text || self.array => return Err(AMBIGUOUS),
            b"BT" => {
                self.in_text = true;
                self.array = false;
            }
            b"ET" => {
                self.in_text = false;
                self.array = false;
            }
            b"[" if self.in_text => {
                // Only the text-showing operator consumes a string array.
                // Do not treat marked-content properties as glyphs.
                let mut ahead = rest;
                self.array = loop {
                    match token(&mut ahead).ok_or(AMBIGUOUS)? {
                        b"]" => break token(&mut ahead).ok_or(AMBIGUOUS)? == b"TJ",
                        b"[" => break false,
                        _ => {}
                    }
                };
            }
            b"]" => self.array = false,
            name if name.starts_with(b"/") => {
                let mut lookahead = rest;
                if token(&mut lookahead).is_some() && token(&mut lookahead) == Some(b"Tf") {
                    self.font_operand = true;
                    self.active = page.fonts.get(name).copied();
                    self.metric_id = page.metric_ids.get(name).copied();
                }
            }
            _ => {}
        }
        Ok(bytes.len() - rest.len())
    }
}

#[cfg(test)]
mod tests {
    use super::super::{default_policy, pdf_text_extraction, Extraction};

    fn extract(objects: &[&str]) -> Extraction {
        let mut bytes = String::from("%PDF-1.4\n");
        for (i, obj) in objects.iter().enumerate() {
            bytes.push_str(&format!("{} 0 obj\n{obj}\nendobj\n", i + 1));
        }
        pdf_text_extraction(bytes.into_bytes(), &default_policy("root", 0)).unwrap()
    }

    fn stream(data: &str) -> String {
        format!("<< /Length {} >>\nstream\n{data}\nendstream", data.len())
    }

    // Complete, renderable PDF with a classic xref. Every stream contributes
    // to the same page and therefore to the same text position.
    fn rendered_page(font: &str, parts: &[&str]) -> Extraction {
        let refs = (5..5 + parts.len())
            .map(|n| format!("{n} 0 R"))
            .collect::<Vec<_>>()
            .join(" ");
        let mut objects = vec![
            "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
            "<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_owned(),
            format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /Font << /F1 4 0 R >> >> /Contents [{refs}] >>"),
            format!("<< /Type /Font /Subtype /Type1 {font} >>"),
        ];
        objects.extend(parts.iter().map(|part| stream(part)));
        let mut bytes = String::from("%PDF-1.4\n");
        let mut xref = String::from("0000000000 65535 f \n");
        for (i, obj) in objects.iter().enumerate() {
            xref.push_str(&format!("{:010} 00000 n \n", bytes.len()));
            bytes.push_str(&format!("{} 0 obj\n{obj}\nendobj\n", i + 1));
        }
        let size = objects.len() + 1;
        bytes.push_str(&format!(
            "xref\n0 {size}\n{xref}trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
            bytes.len()
        ));
        pdf_text_extraction(bytes.into_bytes(), &default_policy("root", 0)).unwrap()
    }

    #[test]
    fn split_operands_cannot_hide_advances_across_contents_streams() {
        for parts in [
            ["BT /F1 10 Tf 70 50 Td (12345) ", "Tj (LOST) Tj ET"],
            ["BT /F1 10 Tf 70 50 Td <3132333435> ", "Tj (LOST) Tj ET"],
            ["BT /F1 10 Tf 70 50 Td [(12345)] ", "TJ (LOST) Tj ET"],
            ["BT /F1 10 Tf 70 50 Td [(12) ", "(345)] TJ (LOST) Tj ET"],
            ["BT /F1 10 Tf 70 50 Td /Unknown ", "10 Tf (LOST) Tj ET"],
        ] {
            let result = rendered_page("/BaseFont /Courier", &parts);
            assert_eq!(result.status, "blocked", "{parts:?}: {}", result.text);
            assert!(result.text.is_empty());
        }
        // Splitting at complete operators is supported, including the cursor.
        let visible = rendered_page(
            "/BaseFont /Courier",
            &["BT /F1 10 Tf 70 50 Td (123) Tj ", "(45) Tj ET"],
        );
        assert_eq!(visible.text, "12345");
    }

    #[test]
    fn remapped_helvetica_does_not_assume_ascii_widths() {
        // Code 105 now paints W (944 units) instead of i (222). The eight
        // glyphs exhaust the page width before LOST can appear.
        let result = rendered_page(
            "/BaseFont /Helvetica /Encoding << /BaseEncoding /WinAnsiEncoding /Differences [105 /W] >>",
            &["BT /F1 10 Tf 25 50 Td (iiiiiiii) Tj (LOST) Tj ET"],
        );
        assert_eq!(result.status, "blocked", "{}", result.text);
        assert!(result.text.is_empty());
    }

    #[test]
    fn literal_bytes_match_rendered_glyphs_and_count_once() {
        for literal in [r"A\102\103", "A\\\r\nBC", "AB\\\nC", "AB\\\rC"] {
            let result = rendered_page(
                "/BaseFont /Courier",
                &[&format!("BT /F1 10 Tf 10 50 Td ({literal}) Tj ET")],
            );
            assert_eq!(result.text, "ABC", "{literal:?}");
        }
        let delimiters = rendered_page(
            "/BaseFont /Courier",
            &[r"BT /F1 10 Tf 10 50 Td (\50A\051\1012) Tj ET"],
        );
        assert_eq!(delimiters.text, "(A)A2");
    }

    #[test]
    fn complete_pages_keep_visible_tj_but_refuse_clipped_and_invisible_text() {
        let run = |part: &str| rendered_page("/BaseFont /Courier", &[part]);
        assert_eq!(
            run("BT /F1 10 Tf 70 50 Td [(12) -100 (34)] TJ ET").text,
            "1234"
        );
        for part in [
            "BT /F1 10 Tf 70 50 Td [(12) -2000 (34)] TJ ET",
            "BT /F1 10 Tf 20 50 Td (keep) Tj 3 Tr (omit) Tj ET",
            "q 0 0 50 100 re W n BT /F1 10 Tf 20 50 Td (right) Tj (LEFT) Tj ET Q",
        ] {
            let result = run(part);
            assert_eq!(result.status, "blocked", "{part}");
            assert!(result.text.is_empty());
        }
    }

    #[test]
    fn mixed_type0_low_cids_use_tounicode_before_ascii_shortcuts() {
        let bytes = include_bytes!("../../../tests/fixtures/content-s07/mixed-low-cid.pdf");
        let out = pdf_text_extraction(bytes.to_vec(), &default_policy("root", 0)).unwrap();
        assert_eq!(out.text, "中文ABC");
    }

    #[test]
    fn glyph_advances_and_tj_offsets_do_not_publish_hidden_suffixes() {
        let run = |body: &str| {
            extract(&[
            "<< /Type/Catalog /Pages 2 0 R >>",
            "<< /Type/Pages /Kids [3 0 R] >>",
            "<< /Type/Page /MediaBox [0 0 100 100] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>",
            &stream(&format!("BT /F1 10 Tf 70 50 Td {body} ET")),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>",
        ])
        };
        assert_eq!(run("(12345) Tj 0 10 Td (next) Tj").text, "12345next");
        for body in [
            "(12345) Tj (hidden) Tj",
            "[(A) -9000 (B)] TJ",
            "[(A) 9000 (B)] TJ",
            "90 Tc (AB) Tj",
            "0 45 Td (A) Tj",
        ] {
            let out = run(body);
            assert_eq!(out.status, "blocked", "{body}");
            assert!(out.text.is_empty());
        }
    }

    #[test]
    fn stream_boundaries_ignore_literals_and_unreachable_deflate_is_never_inflated() {
        let text = "BT (/Encrypt endobj endstream current) Tj ET";
        let result = extract(&[
            "<< /Type/Catalog /Pages 2 0 R /Label (endobj) >>",
            "<< /Type/Pages /Kids [3 0 R] /Count 1 >>",
            "<< /Type/Page /Contents 4 0 R >>",
            &stream(text),
            "<< /Length 4 /Filter /FlateDecode >>\nstream\njunk\nendstream",
        ]);
        assert_eq!(result.text, "/Encrypt endobj endstream current");
        let indirect = extract(&[
            "<< /Type/Catalog /Pages 2 0 R >>",
            "<< /Type/Pages /Kids [3 0 R] >>",
            "<< /Type/Page /Contents 4 0 R >>",
            &format!("<< /Length 5 0 R >>\nstream\n{text}\nendstream"),
            &text.len().to_string(),
        ]);
        assert_eq!(indirect.text, result.text);
    }
    #[test]
    fn uncertain_layers_forms_and_annotations_do_not_publish_text() {
        for (catalog, page) in [
            ("/OCProperties << >>", ""),
            ("/AcroForm << >>", ""),
            ("", "/Annots []"),
        ] {
            let out = extract(&[
                &format!("<< /Type/Catalog /Pages 2 0 R {catalog} >>"),
                "<< /Type/Pages /Kids [3 0 R] >>",
                &format!("<< /Type/Page /Contents 4 0 R {page} >>"),
                &stream("BT (hidden) Tj ET"),
            ]);
            assert!(out.text.is_empty());
        }
    }
    #[test]
    fn visibility_guards_apply_to_operators_and_discard_earlier_page_text() {
        for extra in [
            "BT /F1 0 Tf (invisible) Tj ET",
            "0 0 0 0 0 0 cm BT (zero area) Tj ET",
            "BT 0 Tz (zero width) Tj ET",
            "BT 9000 Ts (offset) Tj ET",
            "BT 1 0 0 1 100 9999 Tm (off page) Tj ET",
            "BT 10 40 Td 9000 10 Td (off page) Tj ET",
            "BT 3 Tr (invisible) Tj ET",
            "BT 3\0Tr (invisible) Tj ET",
            "q 0 0 1 1 re W* n",
            "/Span <</MCID 4 /OC 8 0 R>> BDC BT (optional) Tj ET EMC",
            "q 1 1 1 rg BT (white) Tj ET Q",
            "/OC /Layer BDC BT (hidden) Tj ET EMC",
            "q 0 0 100 30 re f Q",
            "/Form Do",
            "/Fade gs",
            "W n",
            "1 g",
            "BT (unfinished) Tj",
        ] {
            let out = extract(&[
                "<< /Type/Catalog /Pages 2 0 R >>",
                "<< /Type/Pages /Kids [3 0 R] >>",
                "<< /Type/Page /MediaBox [0 0 612 792] /Contents [4 0 R 5 0 R] >>",
                &stream("BT (before) Tj ET"),
                &stream(extra),
            ]);
            assert_eq!(out.status, "blocked", "{extra}");
            assert!(out.text.is_empty());
        }
        let out = extract(&[
            "<< /Type/Catalog /Pages 2 0 R >>",
            "<< /Type/Pages /Kids [3 0 R] >>",
            "<< /Type/Page /Contents 4 0 R >>",
            &stream("BT 0 Tr (3 Tr Do BDC f) Tj ET"),
        ]);
        assert_eq!(out.text, "3 Tr Do BDC f");
    }

    #[test]
    fn inherited_crop_cannot_expose_hidden_text_on_a_larger_child_page() {
        let out = extract(&[
            "<< /Type/Catalog /Pages 2 0 R >>",
            "<< /Type/Pages /Kids [3 0 R] /MediaBox [0 0 100 100] /CropBox [0 0 100 100] >>",
            "<< /Type/Page /MediaBox [0 0 612 792] /Contents 4 0 R >>",
            &stream("BT 1 0 0 1 300 300 Tm (outside crop) Tj ET"),
        ]);
        assert_eq!(out.status, "blocked");
        assert!(out.text.is_empty());
    }

    #[test]
    fn walks_only_reachable_pages_in_kids_and_contents_order() {
        let result = extract(&[
            "<< /Type/Catalog /Pages 2 0 R >>",
            "<< /Type/Pages /Kids [4 0 R 3 0 R] /Count 2 >>",
            "<< /Type/Page /Contents 5 0 R >>",
            "<< /Type/Page /Label (/Contents 8 0 R) /Contents [7 0 R 6 0 R] >>",
            &stream("BT (last) Tj ET"),
            &stream("BT (second) Tj ET"),
            &stream("(outside) BT (unused) 1 Tc [(private)] /Other (first) Tj ET"),
            &stream("BT (orphan) Tj ET"),
            "<< /Type/Page /Contents 8 0 R >>",
        ]);
        assert_eq!(result.text, "firstsecondlast");
    }

    #[test]
    fn same_glyph_uses_the_current_font_and_inherited_resources() {
        let result = extract(&[
            "<< /Type/Catalog /Pages 2 0 R >>",
            "<< /Type/Pages /Kids [3 0 R] /MediaBox [0 0 200 100] /Resources << /Font << /F1 5 0 R /F2 6 0 R >> >> >>",
            "<< /Type/Page /Contents 4 0 R >>",
            &stream("BT /F2 12 Tf <01> Tj /F1 12 Tf [<01> 4 <01>] TJ ET"),
            "<< /Type/Font /FirstChar 1 /Widths [520] /ToUnicode 7 0 R >>",
            "<< /Type/Font /FirstChar 1 /Widths [550] /ToUnicode 8 0 R >>",
            &stream("1 beginbfchar\n<01> <0041>\nendbfchar"),
            &stream("1 beginbfchar\n<01> <0042>\nendbfchar"),
            &stream("1 beginbfchar\n<01> <005A>\nendbfchar"),
        ]);
        assert_eq!(result.text, "BAA");
    }

    #[test]
    fn broken_revision_or_page_cycle_does_not_return_historical_text() {
        let sample = include_bytes!("../../../tests/fixtures/content-s07/sample.pdf");
        let mut appended = sample.to_vec();
        appended.extend_from_slice(b"\n3 0 obj\n<< /Type/Page /Contents 10 0 R >>\nendobj\n");
        let mut wrong_offset = sample.to_vec();
        let p = wrong_offset
            .windows(10)
            .position(|v| v == b"0000000790")
            .unwrap();
        wrong_offset[p + 9] = b'1';
        for bytes in [appended, wrong_offset] {
            let result = pdf_text_extraction(bytes, &default_policy("root", 0)).unwrap();
            assert_eq!(result.status, "blocked");
            assert!(result.text.is_empty());
        }
        let cycle = extract(&[
            "<< /Type/Catalog /Pages 2 0 R >>",
            "<< /Type/Pages /Kids [3 0 R 2 0 R] >>",
            "<< /Type/Page /Contents 4 0 R >>",
            &stream("BT (old) Tj ET"),
        ]);
        assert_eq!(cycle.status, "blocked");
        assert!(cycle.text.is_empty());
    }
}

// Generated by MuPDF 1.28.5 with use_objstms=1, deflate=True, no_new_id=True.
// The page tree lives in object stream 7, indexed by cross-reference stream 8.
#[cfg(test)]
mod revisions {
    use super::super::{default_policy, pdf_text_extraction, Extraction};
    const MODERN: &[u8] = include_bytes!("../../../tests/fixtures/content-s07/modern-objstm.pdf");

    fn extract(data: Vec<u8>) -> Extraction {
        pdf_text_extraction(data, &default_policy("fixture", 0)).unwrap()
    }

    fn revision(entry: &str, previous: usize) -> Vec<u8> {
        let mut bytes = MODERN.to_vec();
        let pos = bytes.len();
        bytes.extend_from_slice(
            b"6 0 obj\n<< /Length 18 >>\nstream\nBT (Current) Tj ET\nendstream\nendobj\n",
        );
        let xref = bytes.len();
        bytes.extend_from_slice(format!("xref\n6 1\n{pos:010} {entry} \ntrailer\n<< /Root 1 0 R /Size 9 /Prev {previous} >>\nstartxref\n{xref}\n%%EOF\n").as_bytes());
        bytes
    }

    #[test]
    fn flate_object_streams_and_incremental_replacements_use_current_text() {
        assert_eq!(extract(MODERN.to_vec()).text, "Fresh");
        assert_eq!(extract(revision("00000 n", 524)).text, "Current");
        let mut policy = default_policy("fixture", 0);
        policy.max_pages = 0;
        assert_eq!(
            pdf_text_extraction(MODERN.to_vec(), &policy)
                .unwrap()
                .reason
                .as_deref(),
            Some("content_pdf_page_limit_exceeded")
        );
    }

    #[test]
    fn free_entries_generation_changes_and_broken_chains_never_revive_old_text() {
        for bytes in [
            revision("00001 f", 524),
            revision("00001 n", 524),
            revision("00000 n", 525),
            revision("00000 n", usize::MAX),
        ] {
            let result = extract(bytes);
            assert_eq!(result.status, "blocked");
            assert!(result.text.is_empty());
        }
    }

    #[test]
    fn hybrid_table_supplements_free_slots_but_rejects_conflicting_offsets() {
        let end = MODERN.windows(9).position(|s| s == b"startxref").unwrap();
        for (entry, expected) in [("0000000000 65535 f", "Fresh"), ("0000000010 00000 n", "")] {
            let mut bytes = MODERN[..end].to_vec();
            bytes.extend_from_slice(format!("xref\n2 1\n{entry} \ntrailer\n<< /Size 9 /Root 1 0 R /XRefStm 524 >>\nstartxref\n{end}\n%%EOF\n").as_bytes());
            assert_eq!(extract(bytes).text, expected);
        }
    }

    #[test]
    fn skipped_revision_and_cycle_cannot_restore_text() {
        for mut bytes in [revision("00001 f", 524), MODERN.to_vec()] {
            let end = bytes.len();
            let prev = if end == MODERN.len() { end } else { 524 };
            bytes.extend_from_slice(format!("xref\n0 1\n0000000000 65535 f \ntrailer\n<< /Size 9 /Root 1 0 R /Prev {prev} >>\nstartxref\n{end}\n%%EOF\n").as_bytes());
            let result = extract(bytes);
            assert_eq!(result.status, "blocked");
            assert!(result.text.is_empty());
        }
    }

    #[test]
    fn linearized_first_page_table_follows_forward_prev_to_main_table() {
        let mut pdf = String::from("%PDF-1.7\n");
        let linear = pdf.len();
        pdf.push_str("5 0 obj\n<< /Linearized 1 >>\nendobj\n");
        let first = pdf.len();
        pdf.push_str(&format!("xref\n5 1\n{linear:010} 00000 n \ntrailer\n<< /Size 6 /Root 1 0 R /Prev MAIN >>\nstartxref\n0\n%%EOF\n"));
        let mut offsets = String::new();
        for (i, value) in [
            "<< /Type/Catalog /Pages 2 0 R >>",
            "<< /Type/Pages /Kids [3 0 R] >>",
            "<< /Type/Page /Contents 4 0 R >>",
            "<< /Length 18 >>\nstream\nBT (Current) Tj ET\nendstream",
        ]
        .iter()
        .enumerate()
        {
            offsets.push_str(&format!("{:010} 00000 n \n", pdf.len()));
            pdf.push_str(&format!("{} 0 obj\n{value}\nendobj\n", i + 1));
        }
        let main = pdf.len();
        pdf.push_str(&format!("xref\n0 5\n0000000000 65535 f \n{offsets}trailer\n<< /Size 5 >>\nstartxref\n{first}\n%%EOF\n"));
        assert_eq!(
            extract(pdf.replace("MAIN", &format!("{main:04}")).into_bytes()).text,
            "Current"
        );
    }
}
