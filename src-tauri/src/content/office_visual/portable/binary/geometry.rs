//! Recover geometry and cell formatting. The active document parser owns actual slide text,
//! picture references and cell values. Never publish cached or deleted records.
use super::*;
use std::collections::HashSet;

pub(super) fn word(b: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?))
}
pub(super) fn long(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?))
}
pub(super) fn stream(data: &[u8], name: &str) -> Option<Vec<u8>> {
    let mut cfb = CfbReader::new(Cursor::new(data)).ok()?;
    cfb.open_stream(name).ok().filter(|v| v.len() <= data.len())
}
#[derive(Default)]
pub(super) struct Dimensions {
    pub(super) complete: bool,
    pub(super) properties: Vec<Node>,
    pub(super) hidden_rows: HashSet<usize>,
    pub(super) hidden_cols: HashSet<usize>,
}
#[derive(Default)]
pub(super) struct Workbook {
    pub(super) sheets: Vec<Dimensions>,
    pub(super) ids: Vec<usize>,
    pub(super) styles: Vec<Node>,
}
pub(super) fn sheets(bytes: &[u8]) -> Workbook {
    let Some(book) = stream(bytes, "Workbook").or_else(|| stream(bytes, "Book")) else {
        return Workbook::default();
    };
    let mut offsets = Vec::new();
    let records = |pos: usize| {
        let mut data = book.get(pos..).unwrap_or_default();
        std::iter::from_fn(move || {
            let kind = word(data, 0)?;
            let len = word(data, 2)? as usize;
            let record = data.get(4..4 + len)?;
            data = data.get(4 + len..)?;
            Some((kind, record))
        })
        .take_while(|(kind, _)| *kind != 0x0a)
    };
    let mut biff = cells::Biff::default();
    for (kind, record) in records(0) {
        biff.record(kind, record);
        if kind == 0x85 && offsets.len() < MAX_PAGES {
            if let Some(pos) = long(record, 0) {
                offsets.push(pos as usize);
            }
        }
    }
    // Ordinary value records must not consume the geometry budget and
    // inadvertently expose hidden rows near the end of a large worksheet.
    let mut bytes_left = book.len();
    let mut budget = MAX_NODES;
    let mut seen = HashSet::new();
    let sheets = offsets
        .into_iter()
        .map(|pos| {
            let mut sheet = Dimensions::default();
            if pos >= book.len() || !seen.insert(pos) {
                return sheet;
            }
            for (kind, data) in records(pos) {
                let Some(next) = bytes_left.checked_sub(data.len() + 4) else {
                    return sheet;
                };
                bytes_left = next;
                if !matches!(kind, 0x7d | 0x208) {
                    continue;
                }
                if budget == 0 {
                    return sheet;
                }
                budget -= 1;
                match kind {
                    0x7d if data.len() >= 10 => {
                        let first = word(data, 0).unwrap() as usize;
                        let last = word(data, 2).unwrap() as usize;
                        let width = word(data, 4).unwrap();
                        if first > last || last > 255 {
                            continue;
                        }
                        let mut entry = n("col")
                            .prop("min", first + 1)
                            .prop("max", last + 1)
                            .prop("width", f64::from(width) / 256.);
                        if data[8] & 1 != 0 || width == 0 {
                            entry = entry.prop("hidden", "1");
                            sheet.hidden_cols.extend(first..=last);
                        }
                        sheet.properties.push(entry);
                    }
                    0x208 if data.len() >= 14 => {
                        let row = word(data, 0).unwrap() as usize;
                        let height = word(data, 6).unwrap() & 0x7fff;
                        let mut entry = n("row").prop("r", row + 1);
                        if data[12] & 32 != 0 {
                            entry = entry.prop("hidden", "1");
                            sheet.hidden_rows.insert(row);
                        } else if height > 0 {
                            entry = entry.prop("ht", f64::from(height) / 20.);
                        }
                        if row < 1000 {
                            sheet.properties.push(entry);
                        }
                    }
                    _ => {}
                }
            }
            sheet.complete = true;
            sheet
        })
        .collect();
    let (ids, styles) = biff.formats();
    Workbook {
        sheets,
        ids,
        styles,
    }
}

type Rect = [i64; 4];
#[derive(Default)]
pub(super) struct Deck {
    pub(super) size: Option<(i64, i64)>,
    pub(super) slides: Vec<Positions>,
}
#[derive(Default)]
pub(super) struct Positions {
    boxes: Vec<Rect>,
    pub(super) images: Vec<Rect>,
}
impl Positions {
    pub(super) fn locate(&self, index: usize, count: usize) -> Option<Rect> {
        if self.boxes.len() != count {
            return None;
        }
        self.boxes.get(index).copied()
    }
}
fn emu(v: i64) -> i64 {
    v * 3175 / 2
}
// MS-PPT 2.7.2, both SmallRectStruct and RectStruct store Y before X.
fn rect(data: &[u8]) -> Option<Rect> {
    let v = |i: usize| match data.len() {
        8 => word(data, i * 2).map(|v| emu(v as i16 as i64)),
        16 => long(data, i * 4).map(|v| emu(v as i32 as i64)),
        _ => None,
    };
    let (top, left, right, bottom) = (v(0)?, v(1)?, v(2)?, v(3)?);
    (right > left
        && bottom > top
        && [top, left, right, bottom]
            .iter()
            .all(|n| n.abs() <= 50_000_000))
    .then_some([left, top, right - left, bottom - top])
}
fn records(mut bytes: &[u8]) -> impl Iterator<Item = (u16, u16, &[u8])> {
    std::iter::from_fn(move || {
        let opts = word(bytes, 0)?;
        let kind = word(bytes, 2)?;
        let end = 8usize.checked_add(long(bytes, 4)? as usize)?;
        let body = bytes.get(8..end)?;
        bytes = bytes.get(end..)?;
        Some((kind, opts, body))
    })
}
fn boxes(data: &[u8], pos: &mut Positions, depth: u32, budget: &mut usize) {
    if depth > 10 {
        return;
    }
    for (kind, opts, body) in records(data) {
        if *budget == 0 {
            return;
        }
        *budget -= 1;
        if kind == 0xf004 {
            let mut anchor = None;
            let (mut label, mut picture) = (false, false);
            for (key, flags, child) in records(body).take(128) {
                match key {
                    0xf010 => anchor = rect(child),
                    0xf00d if !child.is_empty() => label = true,
                    0xf00a if flags >> 4 == 75 => picture = true,
                    _ => {}
                }
            }
            if let Some(bounds) = anchor {
                if picture {
                    pos.images.push(bounds);
                } else if label {
                    pos.boxes.push(bounds);
                }
            }
        } else if opts & 15 == 15 {
            boxes(body, pos, depth + 1, budget);
        }
    }
}
pub(super) fn slides(bytes: &[u8]) -> Deck {
    let mut result = Deck::default();
    let Some(data) = stream(bytes, "PowerPoint Document") else {
        return result;
    };
    let mut budget = MAX_NODES;
    for (kind, _, body) in records(&data).take(MAX_NODES) {
        if kind == 1000 {
            if let Some((1001, _, atom)) = records(body).next() {
                if let (Some(w), Some(h)) = (long(atom, 0), long(atom, 4)) {
                    if (240..=30000).contains(&w) && (240..=30000).contains(&h) {
                        result.size = Some((emu(w.into()), emu(h.into())));
                    }
                }
            }
        } else if kind == 1006 && result.slides.len() <= MAX_PAGES {
            let mut pos = Positions::default();
            boxes(body, &mut pos, 0, &mut budget);
            result.slides.push(pos);
        }
    }
    result
}
#[test]
fn legacy_shape_anchors() {
    let small = [10i16, 20, 120, 210].map(i16::to_le_bytes).concat();
    let wide = [10i32, 20, 120, 210].map(i32::to_le_bytes).concat();
    assert_eq!(rect(&small), Some([31750, 15875, 158750, 317500]));
    assert_eq!(rect(&small), rect(&wide));
    assert_eq!(rect(&[0; 16]), None);
}
