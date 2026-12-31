//! Some Office illustrations carry one public multiformat comment followed
//! by a plain EMF fallback. Never parse, copy or display the alternate payload.
//! Only accept independent stroked paths under a full-surface clip.
use super::{canvas, geometry::Outline, pair, path, word, Node};
use std::fmt::Write;

// EMR_COMMENT_MULTIFORMATS with one PDF descriptor. All offsets are
// relative to the public comment identifier, after the record header.
fn alternate(record: &[u8], bounds: &[u8]) -> Option<()> {
    let bytes = word(record, 8)? as usize;
    let length = word(record, 48)? as usize;
    if bytes != 44 + length
        || 12 + bytes.next_multiple_of(4) != record.len()
        || record.get(12..16)? != b"GDIC"
        || word(record, 16)? != 0x4000_0004
        || record.get(20..36)? != bounds
        || word(record, 36)? != 1
        || record.get(40..44)? != b" FDP"
        || word(record, 44)? != 1
        || word(record, 52)? != 44
        || !record.get(56..56 + length)?.starts_with(b"%PDF-")
    {
        return None;
    }
    Some(())
}

use super::Records;
impl Records<'_> {
    fn clip(&mut self, area: [f64; 2], scale: [f64; 2]) -> Option<()> {
        self.next(59, 8)?;
        if pair(self.next(27, 16)?, 8)? != [0., 0.] {
            return None;
        }
        let rect = self.next(89, 44)?;
        let [x, y] = short(rect.get(36..40)?);
        // RGN_COPY must cover the whole output canvas at device resolution.
        if word(rect, 24)? != 4
            || x <= 0.
            || y <= 0.
            || short(rect.get(28..32)?) != [0., 0.]
            || short(rect.get(32..36)?) != [0., y]
            || short(rect.get(40..44)?) != [x, 0.]
            || [(x * scale[0]).round(), (y * scale[1]).round()] != area
        {
            return None;
        }
        self.next(60, 8)?;
        self.value(67, 5)
    }
}
fn short(p: &[u8]) -> [f64; 2] {
    [
        i16::from_le_bytes([p[0], p[1]]) as f64,
        i16::from_le_bytes([p[2], p[3]]) as f64,
    ]
}

pub(super) fn read(data: &[u8], offset: usize, active: &dyn Fn() -> bool) -> Option<Node> {
    let count = word(data, 52)?;
    if count > 1024 || !offset.is_multiple_of(4) || pair(data, 8)? != [0., 0.] {
        return None;
    }
    let mut records = Records {
        remaining: count.checked_sub(1)?,
        rest: data.get(offset..)?,
    };
    alternate(records.next(70, 0)?, data.get(8..24)?)?;
    records.value(17, 8)?; // MM_ANISOTROPIC
    if pair(records.next(10, 16)?, 8)? != [0., 0.] {
        return None;
    }
    let window = pair(records.next(9, 16)?, 8)?;
    if pair(records.next(12, 16)?, 8)? != [0., 0.] {
        return None;
    }
    let viewport = pair(records.next(11, 16)?, 8)?;
    let [right, bottom] = pair(data, 16)?;
    let area = [right + 1., bottom + 1.];
    let scale = [viewport[0] / window[0], viewport[1] / window[1]];
    if viewport != [right, bottom] || scale.iter().any(|s| !(0.001..=100.).contains(s)) {
        return None;
    }
    let mut drawing = canvas([0., 0., area[0] / scale[0], area[1] / scale[1]])?;
    records.value(22, 24)?; // text alignment; text records are unsupported
    records.value(18, 1)?;
    records.value(21, 4)?;
    if pair(records.next(13, 16)?, 8)? != [0., 0.] || pair(records.next(75, 16)?, 8)? != [0., 5.] {
        return None;
    }
    while word(records.rest, 0)? == 59 {
        if !active() {
            return None;
        }
        records.clip(area, scale)?;
    }
    records.value(58, 8)?;
    // One solid geometric pen with flat caps and miter joins. No bitmap,
    // color table, custom brush, dash array or other embedded resources.
    let pen = records.next(95, 56)?;
    let id = word(pen, 8)?;
    let width = word(pen, 32)?;
    let [r, g, b, flags] = word(pen, 40)?.to_le_bytes();
    if id != 1
        || pair(pen, 12)? != [56., 0.]
        || pair(pen, 20)? != [56., 0.]
        || word(pen, 28)? != 0x12200
        || !(1..=4096).contains(&width)
        || word(pen, 36)? != 0
        || flags != 0
        || pen[44..].iter().any(|v| *v != 0)
    {
        return None;
    }
    let color = format!("#{r:02x}{g:02x}{b:02x}");
    let mut total = 0;
    while word(records.rest, 0)? == 37 {
        records.value(37, id)?;
        records.next(59, 8)?;
        let mut current = pair(records.next(27, 16)?, 8)?;
        if current.iter().any(|p| p.abs() > 1e5) {
            return None;
        }
        let mut outline = Outline::default();
        write!(outline.d, "M{} {}", current[0], current[1]).ok()?;
        while let kind @ (88 | 89) = word(records.rest, 0)? {
            if !active() {
                return None;
            }
            let rec = records.next(kind, 0)?;
            let points = word(rec, 24)? as usize;
            let bytes = rec.get(28..)?;
            if kind == 88 {
                outline.points(bytes, points, Some(&mut current), [1., 1.])?;
            } else {
                if !(1..=2048).contains(&points) || bytes.len() != 4 * points {
                    return None;
                }
                for point in bytes.chunks_exact(4) {
                    current = short(point);
                    write!(outline.d, "L{} {}", current[0], current[1]).ok()?;
                    if outline.d.len() > 8192 {
                        return None;
                    }
                }
            }
        }
        records.next(60, 8)?;
        records.next(64, 24)?;
        records.value(37, 0x8000_0007)?; // stock black pen
        total += outline.d.len();
        if total > 64 * 1024 || !outline.d.contains(['L', 'c']) {
            return None;
        }
        path(&mut drawing, outline.d, "none", &color, width as f64, false)?;
    }
    if word(records.rest, 0)? == 59 {
        records.clip(area, scale)?;
    }
    records.value(40, id)?;
    records.next(14, 20)?;
    (!drawing.c.is_empty() && records.rest.is_empty() && records.remaining == 0 && active())
        .then_some(drawing)
}
