//! Resolve the terminal cross-reference chain before walking the page tree.
//! Object numbers (including free entries) shadow every older generation.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Entry {
    Free,
    Direct(usize, usize),
    Packed(usize, usize),
}

type Entries = HashMap<usize, Entry>;

impl Value<'_> {
    pub(super) fn integer(&self) -> Result<usize, PdfStop> {
        match self {
            Self::Atom(a) => number(a).ok_or(AMBIGUOUS),
            _ => Err(AMBIGUOUS),
        }
    }

    fn int_field(&self, key: &[u8]) -> Result<usize, PdfStop> {
        self.field(key).ok_or(AMBIGUOUS)?.integer()
    }

    pub(super) fn check_filter(&self) -> Result<(), PdfStop> {
        match self.field(b"/Filter") {
            None | Some(Self::Atom(b"/FlateDecode")) => Ok(()),
            Some(Self::Array(a)) if matches!(a.as_slice(), [Self::Atom(b"/FlateDecode")]) => Ok(()),
            _ => Err(AMBIGUOUS),
        }
    }
}

fn read_int(input: &mut &[u8]) -> Result<usize, PdfStop> {
    token(input).and_then(number).ok_or(AMBIGUOUS)
}

fn table(input: &mut &[u8], budget: &mut usize) -> Result<Entries, PdfStop> {
    let mut entries = Entries::new();
    loop {
        let first = token(input).ok_or(AMBIGUOUS)?;
        if first == b"trailer" {
            return Ok(entries);
        }
        let base = number(first).ok_or(AMBIGUOUS)?;
        let count = read_int(input)?;
        *budget = budget.checked_sub(count.max(1)).ok_or(AMBIGUOUS)?;
        for i in 0..count {
            let offset = read_int(input)?;
            let generation = read_int(input)?;
            let entry = match token(input) {
                Some(b"f") => Entry::Free,
                Some(b"n") => Entry::Direct(offset, generation),
                _ => return Err(AMBIGUOUS),
            };
            if entries
                .insert(base.checked_add(i).ok_or(AMBIGUOUS)?, entry)
                .is_some()
            {
                return Err(AMBIGUOUS);
            }
        }
    }
}

// Xref rows often use PNG Up prediction. Decode a single bounded row at a
// time so a /Columns or /Index declaration never determines an allocation.
fn stream_entries(
    dict: &Value<'_>,
    mut data: &[u8],
    budget: &mut usize,
) -> Result<Entries, PdfStop> {
    dict.check_filter()?;
    if dict.field(b"/Filter").is_none() {
        data = data.get(..dict.int_field(b"/Length")?).ok_or(AMBIGUOUS)?;
    }
    let Some(Value::Array(widths)) = dict.field(b"/W") else {
        return Err(AMBIGUOUS);
    };
    let [a, b, c] = widths.as_slice() else {
        return Err(AMBIGUOUS);
    };
    let widths = [a.integer()?, b.integer()?, c.integer()?];
    if widths.iter().any(|w| *w > 8) || widths[1] == 0 {
        return Err(AMBIGUOUS);
    }
    let width: usize = widths.iter().sum();
    let predicted = if let Some(params) = dict.field(b"/DecodeParms") {
        if !(10..=15).contains(&params.int_field(b"/Predictor")?)
            || params.int_field(b"/Columns")? != width
            || params
                .field(b"/Colors")
                .is_some_and(|v| v.integer() != Ok(1))
            || params
                .field(b"/BitsPerComponent")
                .is_some_and(|v| v.integer() != Ok(8))
        {
            return Err(AMBIGUOUS);
        }
        true
    } else {
        false
    };
    let size = dict.int_field(b"/Size")?;
    let mut entries = Entries::new();
    let mut row = [0u8; 24];
    let mut range = |base: usize, count: usize| -> Result<(), PdfStop> {
        *budget = budget.checked_sub(count.max(1)).ok_or(AMBIGUOUS)?;
        let end = base
            .checked_add(count)
            .filter(|n| *n <= size)
            .ok_or(AMBIGUOUS)?;
        for id in base..end {
            let filter = if predicted {
                let (&filter, rest) = data.split_first().ok_or(AMBIGUOUS)?;
                data = rest;
                filter
            } else {
                0
            };
            let (next, rest) = data.split_at_checked(width).ok_or(AMBIGUOUS)?;
            data = rest;
            for (idx, &byte) in next.iter().enumerate() {
                row[idx] = match filter {
                    0 => byte,
                    1 => byte.wrapping_add(if idx > 0 { row[idx - 1] } else { 0 }),
                    2 => byte.wrapping_add(row[idx]),
                    _ => return Err(AMBIGUOUS),
                };
            }
            let mut fields = [0usize; 3];
            let mut cursor = 0;
            for (i, width) in widths.iter().enumerate() {
                for byte in &row[cursor..cursor + width] {
                    fields[i] = fields[i]
                        .checked_mul(256)
                        .and_then(|v| v.checked_add(usize::from(*byte)))
                        .ok_or(AMBIGUOUS)?;
                }
                cursor += width;
            }
            let [kind, first, second] = fields;
            let entry = match if widths[0] == 0 { 1 } else { kind } {
                0 => Entry::Free,
                1 => Entry::Direct(first, second),
                2 => Entry::Packed(first, second),
                _ => return Err(AMBIGUOUS),
            };
            if entries.insert(id, entry).is_some() {
                return Err(AMBIGUOUS);
            }
        }
        Ok(())
    };
    match dict.field(b"/Index") {
        None => range(0, size)?,
        Some(Value::Array(a)) if a.len().is_multiple_of(2) => {
            for pair in a.chunks_exact(2) {
                range(pair[0].integer()?, pair[1].integer()?)?;
            }
        }
        _ => return Err(AMBIGUOUS),
    }
    if !data.is_empty() {
        return Err(AMBIGUOUS);
    }
    Ok(entries)
}

impl<'a> Graph<'a> {
    fn stream_section(
        &self,
        offset: usize,
        streams: &[Vec<u8>],
        budget: &mut usize,
    ) -> Result<(Entries, &Value<'a>, usize), PdfStop> {
        let (_, end, obj) = self.physical.get(&offset).ok_or(AMBIGUOUS)?;
        if obj.value.kind() != b"/XRef" || obj.value.field(b"/XRefStm").is_some() {
            return Err(AMBIGUOUS);
        }
        let entries = stream_entries(&obj.value, &streams[obj.stream.ok_or(AMBIGUOUS)?], budget)?;
        Ok((entries, &obj.value, *end))
    }

    fn unindexed(&mut self, bytes: &[u8]) -> Result<Ref, PdfStop> {
        let mut root = None;
        let mut numbers = HashSet::new();
        let mut end = 0;
        if bytes.windows(5).any(|s| s == b"%%EOF") || bytes.windows(9).any(|s| s == b"startxref") {
            return Err(AMBIGUOUS);
        }
        for (_, (id, stop, obj)) in std::mem::take(&mut self.physical) {
            end = end.max(stop);
            if !numbers.insert(id.0)
                || matches!(obj.value.kind(), b"/ObjStm" | b"/XRef")
                || (obj.value.kind() == b"/Catalog" && root.replace(id).is_some())
            {
                return Err(AMBIGUOUS);
            }
            self.objects.insert(id, obj);
        }
        if !bytes[end..].trim_ascii().is_empty() {
            return Err(AMBIGUOUS);
        }
        root.ok_or(AMBIGUOUS)
    }

    pub(super) fn select_revision(
        &mut self,
        bytes: &'a [u8],
        streams: &'a [Vec<u8>],
        deadline: Instant,
        cancel: Option<&dyn PdfCancellation>,
    ) -> Result<Ref, PdfStop> {
        let Some(end) = bytes.trim_ascii_end().strip_suffix(b"%%EOF") else {
            return self.unindexed(bytes);
        };
        let footer = end
            .windows(9)
            .rposition(|s| s == b"startxref")
            .ok_or(AMBIGUOUS)?;
        let mut offset = number(end[footer + 9..].trim_ascii()).ok_or(AMBIGUOUS)?;
        let mut seen = HashSet::new();
        let mut budget = PDF_MAX_OBJECTS * 2 + 1;
        let mut active = Entries::new();
        let mut root = None;
        let mut linearized = false;
        let mut footer_checked = false;
        let mut latest_size = None;
        let mut upper = footer;
        let mut revisions = 0;
        let mut markers = 0;
        let mut start = 0;
        // Only count revision endings outside objects. A /Prev that skips
        // an intervening deletion must not resurrect the deleted text.
        for (&pos, (_, stop, _)) in &self.physical {
            pdf_budget_check(pos, bytes.len(), deadline, cancel)?;
            markers += bytes[start..pos]
                .windows(5)
                .filter(|s| *s == b"%%EOF")
                .count();
            start = *stop;
        }
        markers += bytes[start..].windows(5).filter(|s| *s == b"%%EOF").count();
        loop {
            pdf_budget_check(offset, bytes.len(), deadline, cancel)?;
            if seen.len() >= 128 || !seen.insert(offset) || offset >= footer {
                return Err(AMBIGUOUS);
            }
            revisions += 1;
            let primary = root.is_none();
            let tail = &bytes[offset..footer];
            let parsed;
            let (mut entries, trailer, section_end) =
                if let Some(mut data) = tail.strip_prefix(b"xref") {
                    if self
                        .physical
                        .range(..=offset)
                        .next_back()
                        .is_some_and(|(_, (_, end, _))| *end > offset)
                        || !data.first().is_some_and(u8::is_ascii_whitespace)
                    {
                        return Err(AMBIGUOUS);
                    }
                    let entries = table(&mut data, &mut budget)?;
                    parsed = parse(&mut data, &mut self.remaining, 0)?;
                    (entries, &parsed, footer - data.len())
                } else {
                    self.stream_section(offset, streams, &mut budget)?
                };
            if trailer.field(b"/Encrypt").is_some() {
                return Err(PdfStop::Limit("content_encrypted_document"));
            }
            let size = trailer.int_field(b"/Size")?;
            let previous = trailer.field(b"/Prev").map(Value::integer).transpose()?;
            if size > *latest_size.get_or_insert(size) {
                return Err(AMBIGUOUS);
            }
            if primary {
                root = Some(trailer.field(b"/Root").ok_or(AMBIGUOUS)?.reference()?);
                linearized = previous.is_some_and(|p| p > offset)
                    && self.physical.values().any(|(_, end, obj)| {
                        *end <= offset && obj.value.field(b"/Linearized").is_some()
                    });
            }
            if linearized && !primary && previous.is_some() {
                return Err(AMBIGUOUS);
            }
            if let Some(extra) = trailer.field(b"/XRefStm") {
                let pos = extra.integer()?;
                if pos >= offset || !seen.insert(pos) {
                    return Err(AMBIGUOUS);
                }
                let (supplement, dict, _) = self.stream_section(pos, streams, &mut budget)?;
                if dict.field(b"/Encrypt").is_some() {
                    return Err(PdfStop::Limit("content_encrypted_document"));
                }
                if dict.int_field(b"/Size")? != size
                    || (dict.field(b"/Prev").is_some()
                        && dict.field(b"/Prev").map(Value::integer).transpose()? != previous)
                    || dict
                        .field(b"/Root")
                        .is_some_and(|r| r.reference() != root.ok_or(AMBIGUOUS))
                {
                    return Err(AMBIGUOUS);
                }
                for (id, entry) in supplement {
                    // In a hybrid file the classic table reserves free
                    // slots for compressed objects, never a second offset.
                    if entries.get(&id).is_some_and(|old| {
                        *old != entry && !matches!((old, entry), (Entry::Free, Entry::Packed(..)))
                    }) {
                        return Err(AMBIGUOUS);
                    }
                    entries.insert(id, entry);
                }
            }
            for (id, entry) in entries {
                if id >= size || (id == 0 && entry != Entry::Free) {
                    return Err(AMBIGUOUS);
                }
                active.entry(id).or_insert(entry);
            }
            // A stale startxref pointing at an older trailer cannot silently
            // skip an appended revision. Linearized files put the main table
            // after the first-page table and its special forward /Prev.
            let tail = bytes
                .get(section_end..upper)
                .ok_or(AMBIGUOUS)?
                .trim_ascii_start();
            if tail.is_empty() && (primary || linearized) {
                footer_checked = true;
            } else if !linearized {
                if primary {
                    return Err(AMBIGUOUS);
                }
                let mut rest = tail.strip_prefix(b"startxref").ok_or(AMBIGUOUS)?;
                if read_int(&mut rest)? != offset || !rest.trim_ascii_start().starts_with(b"%%EOF")
                {
                    return Err(AMBIGUOUS);
                }
            }
            if !linearized {
                upper = offset;
            }
            let Some(prev) = previous else { break };
            if prev >= offset && !linearized {
                return Err(AMBIGUOUS);
            }
            offset = prev;
        }
        if !footer_checked || (!linearized && markers != revisions) || (linearized && markers > 2) {
            return Err(AMBIGUOUS);
        }
        self.install_entries(active, streams, deadline, cancel)?;
        root.ok_or(AMBIGUOUS)
    }

    fn install_entries(
        &mut self,
        active: Entries,
        streams: &'a [Vec<u8>],
        deadline: Instant,
        cancel: Option<&dyn PdfCancellation>,
    ) -> Result<(), PdfStop> {
        let mut packed = HashSet::new();
        for (&id, &entry) in &active {
            match entry {
                Entry::Free => (),
                Entry::Direct(pos, generation) => {
                    let (found, _, obj) = self.physical.remove(&pos).ok_or(AMBIGUOUS)?;
                    if found != (id, generation) {
                        return Err(AMBIGUOUS);
                    }
                    self.objects.insert(found, obj);
                }
                Entry::Packed(container, _) => {
                    packed.insert(container);
                }
            }
        }
        let mut remaining = PDF_MAX_OBJECTS
            .checked_sub(self.physical.len() + self.objects.len())
            .ok_or(AMBIGUOUS)?;
        for container in packed {
            pdf_budget_check(container, active.len(), deadline, cancel)?;
            let obj = self.get((container, 0))?;
            if obj.value.kind() != b"/ObjStm" || obj.value.field(b"/DecodeParms").is_some() {
                return Err(AMBIGUOUS);
            }
            obj.value.check_filter()?;
            let n = obj.value.int_field(b"/N")?;
            let first = obj.value.int_field(b"/First")?;
            remaining = remaining
                .checked_sub(n)
                .ok_or(PdfStop::Limit("content_pdf_object_limit_exceeded"))?;
            let (mut header, body) = streams[obj.stream.ok_or(AMBIGUOUS)?]
                .split_at_checked(first)
                .ok_or(AMBIGUOUS)?;
            let mut slots = Vec::with_capacity(n);
            let mut ids = HashSet::new();
            for _ in 0..n {
                let id = read_int(&mut header)?;
                if !ids.insert(id) {
                    return Err(AMBIGUOUS);
                }
                slots.push((id, read_int(&mut header)?));
            }
            if !header.trim_ascii().is_empty() {
                return Err(AMBIGUOUS);
            }
            slots.push((0, body.len()));
            for (idx, pair) in slots.windows(2).enumerate() {
                if idx.is_multiple_of(128) {
                    pdf_budget_check(idx, n, deadline, cancel)?;
                }
                let (id, start) = pair[0];
                let mut value_bytes = body.get(start..pair[1].1).ok_or(AMBIGUOUS)?;
                if active.get(&id) != Some(&Entry::Packed(container, idx)) {
                    continue;
                }
                if value_bytes.len() > PDF_MAX_TEMP_BUFFER_BYTES {
                    return Err(AMBIGUOUS);
                }
                let value = parse(&mut value_bytes, &mut self.remaining, 0)?;
                if !value_bytes.trim_ascii().is_empty() {
                    return Err(AMBIGUOUS);
                }
                self.objects.insert(
                    (id, 0),
                    Object {
                        value,
                        stream: None,
                        raw: None,
                    },
                );
            }
        }
        if active
            .iter()
            .any(|(id, e)| matches!(e, Entry::Packed(..)) && !self.objects.contains_key(&(*id, 0)))
        {
            return Err(AMBIGUOUS);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn predicted_rows_and_declared_ranges_are_bounded() {
        let mut input=b"<< /Size 8 /Filter /FlateDecode /DecodeParms << /Columns 4 /Predictor 12 >> /W [1 2 1] /Index [6 2] >>".as_slice();
        let dict = parse(&mut input, &mut 32, 0).unwrap();
        // Two PNG Up rows. Object 6 has offset 256, object 7 is in slot 1 of 9.
        let rows = [2, 1, 1, 0, 0, 2, 1, 255, 9, 1];
        let entries = stream_entries(&dict, &rows, &mut 2).unwrap();
        assert!(entries[&6] == Entry::Direct(256, 0));
        assert!(entries[&7] == Entry::Packed(9, 1));
        assert!(stream_entries(&dict, &rows[..9], &mut 2).is_err());
        assert!(stream_entries(&dict, &rows, &mut 1).is_err());
        for malformed in [
            "<< /Size 1 /Length 1 /W [0 9 0] >>",
            "<< /Size 1 /Length 1 /W [0 1 0] /Index [0 999999999] >>",
            "<< /Size 1 /Length 1 /W [0 1 0] /Index [0 1 0 1] >>",
        ] {
            let mut input = malformed.as_bytes();
            let dict = parse(&mut input, &mut 32, 0).unwrap();
            assert!(stream_entries(&dict, &[1], &mut 100).is_err());
        }
    }
}
