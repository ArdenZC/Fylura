//! Recover placement for conventional single-piece Word 97–2003 documents.
//! The converter puts pictures at the end and drops some pagination flags.
//! Match only unambiguous paragraphs already projected by the active parser.
//! No additional text or picture payloads are published from these streams.
use super::geometry::{long, stream, word};
use office_oxide::ir::{inline_to_text, DocumentIR, Element};
use std::collections::{HashMap, HashSet};

fn property(mut data: &[u8], target: u16) -> Option<&[u8]> {
    // Fixed-width SPRMs have a three-bit operand size code. Stop at complex
    // variable records instead of scanning through their payload for tags.
    while !data.is_empty() {
        let key = word(data, 0)?;
        let size = match key >> 13 {
            0 | 1 => 1,
            2 | 4 | 5 => 2,
            3 => 4,
            7 => 3,
            _ => return None,
        };
        let operand = data.get(2..2 + size)?;
        if key == target {
            return Some(operand);
        }
        data = &data[2 + size..];
    }
    None
}
fn index<'a>(doc: &[u8], table: &'a [u8], field: usize) -> Option<&'a [u8]> {
    let start = long(doc, field)? as usize;
    table.get(start..start.checked_add(long(doc, field + 4)? as usize)?)
}
// A BTE points at 512-byte FKPs. Each descriptor stores an offset in
// two-byte units into its own page, never an arbitrary file offset.
fn properties(doc: &[u8], bte: &[u8], paragraphs: bool) -> Option<HashMap<usize, usize>> {
    let count = bte.len().checked_sub(4)? / 8;
    if count > 2048 || bte.len() != 4 + count * 8 {
        return None;
    }
    let mut seen = HashSet::new();
    let mut result = HashMap::new();
    for i in 0..count {
        let page = ((long(bte, 4 * (count + 1 + i))? & 0x3fffff) as usize) * 512;
        if !seen.insert(page) {
            continue;
        }
        let fkp = doc.get(page..page + 512)?;
        let n = fkp[511] as usize;
        let width = if paragraphs { 13 } else { 1 };
        if 4 * (n + 1) + width * n > 511 {
            continue;
        }
        for run in 0..n {
            let p = fkp[4 * (n + 1) + width * run] as usize * 2;
            if p == 0 {
                continue;
            }
            let start = long(fkp, run * 4)? as usize;
            let end = long(fkp, run * 4 + 4)? as usize;
            if end <= start || end > doc.len() {
                continue;
            }
            if paragraphs {
                let extra = usize::from(fkp[p] == 0);
                let offset = p + extra;
                let end_offset = offset + 2 * fkp[offset] as usize + extra;
                if let Some(bytes) = fkp.get(offset + 3..end_offset) {
                    if property(bytes, 0x2407) == Some(&[1]) {
                        result.insert(start, 1);
                    }
                }
            } else if end == start + 2 && word(doc, start) == Some(1) {
                let Some(bytes) = fkp.get(p + 1..p + 1 + fkp[p] as usize) else {
                    continue;
                };
                if let Some(loc) = property(bytes, 0x6a03).and_then(|v| long(v, 0)) {
                    result.insert(start, loc as usize);
                }
            }
            if result.len() > 2048 {
                return None;
            }
        }
    }
    Some(result)
}

fn size(pic: &[u8]) -> Option<(u64, u64)> {
    if word(pic, 4)? != 68 {
        return None;
    }
    let dim = |i| {
        let twips = word(pic, i)?;
        let scale = word(pic, i + 4)?;
        let emu = u64::from(twips) * 635 * u64::from(scale) / 1000;
        (twips <= 32767 && (9525..=50000000).contains(&emu)).then_some(emu)
    };
    Some((dim(28)?, dim(30)?))
}

pub(super) fn restore(data: &[u8], ir: &mut DocumentIR) -> Option<()> {
    let [section] = ir.sections.as_mut_slice() else {
        return None;
    };
    let doc = stream(data, "WordDocument")?;
    let table = stream(
        data,
        if word(&doc, 10)? & 0x0200 != 0 {
            "1Table"
        } else {
            "0Table"
        },
    )?;
    let clx = index(&doc, &table, 0x1a2)?;
    // One uncompressed, contiguous piece starting at character zero.
    if clx.len() != 21 || clx[0] != 2 || long(clx, 1)? != 16 || long(clx, 5)? != 0 {
        return None;
    }
    let start = long(clx, 15)? as usize;
    let chars = long(&doc, 76)?;
    if chars > 524288 || chars > long(clx, 9)? || start != long(&doc, 24)? as usize {
        return None;
    }
    let body = doc.get(start..start + chars as usize * 2)?;
    let breaks = properties(&doc, index(&doc, &table, 0x102)?, true)?;
    let pictures = properties(&doc, index(&doc, &table, 0xfa)?, false)?;
    if breaks.is_empty() && pictures.is_empty() {
        return None;
    }
    let payloads = if pictures.is_empty() {
        None
    } else {
        stream(data, "Data")
    };
    let mut anchors = HashMap::new();
    let mut images = Vec::new();
    for (i, el) in section.elements.iter().enumerate() {
        let value = match el {
            Element::Heading(p) => inline_to_text(&p.content),
            Element::Paragraph(p) => inline_to_text(&p.content),
            Element::Image(pic) if pic.data.is_some() => {
                images.push(i);
                continue;
            }
            _ => continue,
        };
        if !value.is_empty() {
            anchors
                .entry(value)
                .and_modify(|v| *v = None)
                .or_insert(Some(i));
        }
    }
    let text: Vec<u16> = body
        .chunks_exact(2)
        .map(|v| u16::from_le_bytes([v[0], v[1]]))
        .collect();
    let mut offset = start;
    let mut previous = Some(0);
    let mut moves = Vec::new();
    let mut reads_left = 32 << 20;
    for line in text.split_inclusive(|&c| matches!(c, 7 | 12 | 13)) {
        let at = offset;
        offset += line.len() * 2;
        let Some((&last, slice)) = line.split_last() else {
            continue;
        };
        if last == 7 {
            previous = None;
            continue;
        }
        if slice == [1] && images.len() <= 48 {
            let Some(&pos) = pictures.get(&at) else {
                continue;
            };
            let Some(rest) = payloads.as_ref().and_then(|s| s.get(pos..)) else {
                continue;
            };
            let Some(pic) = long(rest, 0).and_then(|n| rest.get(..n as usize)) else {
                continue;
            };
            let Some((w, h)) = size(pic) else { continue };
            for &i in &images {
                let Element::Image(image) = &mut section.elements[i] else {
                    continue;
                };
                let bytes = image.data.as_deref()?;
                if bytes.len() > pic.len() || bytes.is_empty() {
                    continue;
                }
                if bytes.len() > reads_left {
                    break;
                }
                reads_left -= bytes.len();
                if pic.ends_with(bytes) {
                    image.display_width_emu = Some(w);
                    image.display_height_emu = Some(h);
                    if let Some(to) = previous.filter(|&to| to < i) {
                        if !moves.iter().any(|&(_, from)| from == i) {
                            moves.push((to, i));
                        }
                    }
                    break;
                }
            }
            continue;
        }
        if slice.is_empty() {
            continue;
        }
        let found = String::from_utf16(slice)
            .ok()
            .and_then(|key| anchors.get(&key).copied().flatten());
        if let Some(i) = found.filter(|_| breaks.contains_key(&at)) {
            match &mut section.elements[i] {
                Element::Heading(p) => p.page_break_before = true,
                Element::Paragraph(p) => p.page_break_before = true,
                _ => {}
            }
        }
        previous = found.map(|i| i + 1);
    }
    if !moves.is_empty() {
        let mut elements: Vec<_> = std::mem::take(&mut section.elements)
            .into_iter()
            .map(Some)
            .collect();
        let mut inserts = HashMap::new();
        for (to, from) in moves {
            inserts
                .entry(to)
                .or_insert_with(Vec::new)
                .push(elements[from].take());
        }
        for (i, el) in elements.into_iter().enumerate() {
            if let Some(list) = inserts.remove(&i) {
                section.elements.extend(list.into_iter().flatten());
            }
            section.elements.extend(el);
        }
    }
    Some(())
}

#[test]
fn formatting_does_not_scan_through_unrelated_property_data() {
    assert_eq!(
        property(&[0x13, 0xa4, 0, 0, 7, 0x24, 1], 0x2407),
        Some(&[1][..])
    );
    assert_eq!(property(&[0x03, 0x6a, 7, 0x24, 1, 0], 0x2407), None);
    let mut pic = [0; 68];
    pic[4] = 68;
    for (i, v) in [(28, 2400u16), (30, 1500), (32, 1200), (34, 1200)] {
        pic[i..i + 2].copy_from_slice(&v.to_le_bytes());
    }
    assert_eq!(size(&pic), Some((1828800, 1143000)));
    assert_eq!(size(&pic[..30]), None);
}
