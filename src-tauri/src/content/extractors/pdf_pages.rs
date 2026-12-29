//! Select text streams from a single, unambiguous page tree. This is only
//! for Content Understanding, never the PDF viewer. Unsupported revisions
//! must not fall back to scraping every stream in physical file order.
use super::{pdf_budget_check, PdfStop, PDF_MAX_OBJECTS, PDF_MAX_TEMP_BUFFER_BYTES};
use std::{
    collections::{HashMap, HashSet},
    sync::atomic::AtomicBool,
    time::Instant,
};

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
    offset: usize,
    value: Value<'a>,
    stream: Option<usize>,
}

pub(super) struct Graph<'a> {
    objects: HashMap<Ref, Object<'a>>,
    remaining: usize,
}

impl<'a> Graph<'a> {
    pub(super) fn new() -> Self {
        Self {
            objects: HashMap::new(),
            remaining: PDF_MAX_OBJECTS * 8,
        }
    }

    pub(super) fn insert(
        &mut self,
        offset: usize,
        mut header: &'a [u8],
        stream: Option<usize>,
    ) -> Result<(), PdfStop> {
        if header.len() > PDF_MAX_TEMP_BUFFER_BYTES {
            return Err(PdfStop::Limit("content_pdf_object_limit_exceeded"));
        }
        let id = token(&mut header)
            .and_then(number)
            .ok_or(PdfStop::Invalid)?;
        let generation = token(&mut header)
            .and_then(number)
            .ok_or(PdfStop::Invalid)?;
        if token(&mut header) != Some(b"obj") {
            return Err(PdfStop::Invalid);
        }
        let value = parse(&mut header, &mut self.remaining, 0)?;
        if matches!(value.kind(), b"/ObjStm" | b"/XRef")
            || self
                .objects
                .insert(
                    (id, generation),
                    Object {
                        offset,
                        value,
                        stream,
                    },
                )
                .is_some()
        {
            return Err(AMBIGUOUS);
        }
        Ok(())
    }

    fn root(&mut self, bytes: &[u8], offset: usize) -> Result<Ref, PdfStop> {
        let mut tail = bytes[offset..].trim_ascii_start();
        if tail.is_empty() {
            // The simple, trailerless input accepted by the bounded extractor
            // still needs one catalog and a complete, non-cyclic page tree.
            let mut catalogs = self
                .objects
                .iter()
                .filter(|(_, obj)| obj.value.kind() == b"/Catalog");
            let id = *catalogs.next().ok_or(AMBIGUOUS)?.0;
            return if catalogs.next().is_none() {
                Ok(id)
            } else {
                Err(AMBIGUOUS)
            };
        }
        let xref = bytes.len() - tail.len();
        if tail.len() > PDF_MAX_TEMP_BUFFER_BYTES * 2 || token(&mut tail) != Some(b"xref") {
            return Err(AMBIGUOUS);
        }
        let mut entries = PDF_MAX_OBJECTS + 1;
        let mut active = HashSet::new();
        loop {
            let start = token(&mut tail).ok_or(AMBIGUOUS)?;
            if start == b"trailer" {
                break;
            }
            let base = number(start).ok_or(AMBIGUOUS)?;
            let count = token(&mut tail).and_then(number).ok_or(AMBIGUOUS)?;
            entries = entries.checked_sub(count).ok_or(AMBIGUOUS)?;
            for i in 0..count {
                let pos = token(&mut tail).and_then(number).ok_or(AMBIGUOUS)?;
                let gen_id = token(&mut tail).and_then(number).ok_or(AMBIGUOUS)?;
                match token(&mut tail) {
                    Some(b"f") => continue,
                    Some(b"n") => {
                        let id = (base.checked_add(i).ok_or(AMBIGUOUS)?, gen_id);
                        if self.objects.get(&id).is_none_or(|obj| obj.offset != pos)
                            || !active.insert(id)
                        {
                            return Err(AMBIGUOUS);
                        }
                    }
                    _ => return Err(AMBIGUOUS),
                }
            }
        }
        self.objects.retain(|id, _| active.contains(id));
        let trailer = parse(&mut tail, &mut self.remaining, 0)?;
        if trailer.field(b"/Prev").is_some()
            || trailer.field(b"/XRefStm").is_some()
            || token(&mut tail) != Some(b"startxref")
            || token(&mut tail).and_then(number) != Some(xref)
            || tail.trim_ascii() != b"%%EOF"
        {
            return Err(AMBIGUOUS);
        }
        trailer.field(b"/Root").ok_or(AMBIGUOUS)?.reference()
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
        bytes: &[u8],
        offset: usize,
        deadline: Instant,
        cancel: Option<&AtomicBool>,
    ) -> Result<Vec<Page<'a>>, PdfStop> {
        let root = self.root(bytes, offset)?;
        let catalog = &self.get(root)?.value;
        if catalog.kind() != b"/Catalog" {
            return Err(AMBIGUOUS);
        }
        let tree = catalog.field(b"/Pages").ok_or(AMBIGUOUS)?.reference()?;
        let mut visited = HashSet::new();
        let mut stack = vec![(tree, None)];
        let mut pages = Vec::new();
        let mut remaining = PDF_MAX_OBJECTS;
        while let Some((id, inherited)) = stack.pop() {
            pdf_budget_check(offset, bytes.len(), deadline, cancel)?;
            if !visited.insert(id) {
                return Err(AMBIGUOUS);
            }
            let node = &self.get(id)?.value;
            let resources = node.field(b"/Resources").or(inherited);
            match node.kind() {
                b"/Pages" => {
                    let kids = self.resolve(node.field(b"/Kids").ok_or(AMBIGUOUS)?)?;
                    let Value::Array(kids) = kids else {
                        return Err(AMBIGUOUS);
                    };
                    remaining = remaining.checked_sub(kids.len()).ok_or(AMBIGUOUS)?;
                    for kid in kids.iter().rev() {
                        stack.push((kid.reference()?, resources));
                    }
                }
                b"/Page" => {
                    let Some(contents) = node.field(b"/Contents") else {
                        continue;
                    };
                    let mut page = Page::default();
                    let refs = match self.resolve(contents)? {
                        Value::Array(list) => list.as_slice(),
                        _ => std::slice::from_ref(contents),
                    };
                    remaining = remaining.checked_sub(refs.len()).ok_or(AMBIGUOUS)?;
                    for value in refs {
                        page.streams
                            .push(self.get(value.reference()?)?.stream.ok_or(AMBIGUOUS)?);
                    }
                    if let Some(resources) = resources {
                        if let Some(fonts) = self.resolve(resources)?.field(b"/Font") {
                            let Value::Dict(map) = self.resolve(fonts)? else {
                                return Err(AMBIGUOUS);
                            };
                            remaining = remaining.checked_sub(map.len()).ok_or(AMBIGUOUS)?;
                            for (name, font) in map {
                                if let Some(mapping) = self.resolve(font)?.field(b"/ToUnicode") {
                                    let index =
                                        self.get(mapping.reference()?)?.stream.ok_or(AMBIGUOUS)?;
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
        Ok(pages)
    }
}

#[derive(Default)]
pub(super) struct Page<'a> {
    pub(super) streams: Vec<usize>,
    pub(super) fonts: HashMap<&'a [u8], usize>,
}

#[derive(Default)]
pub(super) struct TextState {
    active: Option<usize>,
    in_text: bool,
    array: bool,
}

pub(super) type Maps = HashMap<usize, HashMap<Vec<u8>, String>>;

impl TextState {
    pub(super) fn map<'m>(
        &self,
        maps: &'m Maps,
        empty: &'m HashMap<Vec<u8>, String>,
    ) -> &'m HashMap<Vec<u8>, String> {
        self.active.and_then(|id| maps.get(&id)).unwrap_or(empty)
    }

    pub(super) fn visible(&self, remainder: &[u8]) -> bool {
        if !self.in_text {
            return false;
        }
        let mut rest = remainder;
        self.array || matches!(token(&mut rest), Some(b"Tj" | b"'" | b"\""))
    }

    pub(super) fn advance(&mut self, bytes: &[u8], page: &Page<'_>) -> usize {
        let mut rest = bytes;
        let Some(op) = token(&mut rest) else {
            return bytes.len();
        };
        match op {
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
                    match token(&mut ahead) {
                        Some(b"]") => break token(&mut ahead) == Some(b"TJ"),
                        Some(b"[") | None => break false,
                        _ => {}
                    }
                };
            }
            b"]" => self.array = false,
            name if name.starts_with(b"/") => {
                let mut lookahead = rest;
                if token(&mut lookahead).is_some() && token(&mut lookahead) == Some(b"Tf") {
                    self.active = page.fonts.get(name).copied();
                }
            }
            _ => {}
        }
        bytes.len() - rest.len()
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
            "<< /Type/Pages /Kids [3 0 R] /Resources << /Font << /F1 5 0 R /F2 6 0 R >> >> >>",
            "<< /Type/Page /Contents 4 0 R >>",
            &stream("BT /F2 12 Tf <01> Tj /F1 12 Tf [<01> 4 <01>] TJ ET"),
            "<< /Type/Font /ToUnicode 7 0 R >>",
            "<< /Type/Font /ToUnicode 8 0 R >>",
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
