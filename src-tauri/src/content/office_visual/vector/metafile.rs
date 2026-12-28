//! Static paths in Office EMF illustrations (MS-EMF). Unknown record types,
//! private comments, escapes, bitmaps and unsupported mapping modes abort the
//! whole illustration. No GDI handles, execution or OS rendering.
use super::{canvas, path, Node};
use std::collections::HashMap;
use std::fmt::Write;

fn word(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?))
}
fn pair(b: &[u8], i: usize) -> Option<[f64; 2]> {
    Some([word(b, i)? as i32 as f64, word(b, i + 4)? as i32 as f64])
}
mod geometry;
mod polygons;
mod strokes;
struct Records<'a> {
    rest: &'a [u8],
    remaining: u32,
}
impl<'a> Records<'a> {
    fn next(&mut self, kind: u32, size: usize) -> Option<&'a [u8]> {
        self.remaining = self.remaining.checked_sub(1)?;
        let len = word(self.rest, 4)? as usize;
        if word(self.rest, 0)? != kind
            || len < 8
            || !len.is_multiple_of(4)
            || (size != 0 && len != size)
        {
            return None;
        }
        let (rec, rest) = self.rest.split_at_checked(len)?;
        self.rest = rest;
        Some(rec)
    }
    fn value(&mut self, kind: u32, expected: u32) -> Option<()> {
        (word(self.next(kind, 12)?, 8)? == expected).then_some(())
    }
}

use geometry::{Batch, Outline};

struct Saved {
    color: Option<String>,
    even: bool,
    pen: bool,
    clipping: Option<bool>,
    painted: bool,
}

pub(super) fn read(data: &[u8], active: &dyn Fn() -> bool) -> Option<Node> {
    if word(data, 0)? != 1
        || word(data, 4)? < 88
        || data.get(40..44)? != b" EMF"
        || word(data, 48)? as usize != data.len()
    {
        return None;
    }
    let offset = word(data, 4)? as usize;
    if word(data, offset)? == 70 {
        // Only the static vector alternative of this envelope is supported.
        return match word(data, offset + 16)? {
            0x8000_0001 => polygons::read(data, offset, active),
            _ => strokes::read(data, offset, active),
        };
    }
    let [x, y] = pair(data, 8)?;
    let [right, bottom] = pair(data, 16)?;
    let mut v = canvas([x, y, right - x + 1., bottom - y + 1.])?;
    let mut brushes = HashMap::new();
    let mut selected: Option<String> = None;
    let mut null_pen = None;
    let mut even = true;
    let mut window = [1., 1.];
    let mut viewport = [1., 1.];
    let mut scale = [1., 1.];
    let mut cursor = 0;
    let mut logical_scale = None;
    let mut current = [0., 0.];
    let mut start = [0., 0.];
    let mut outline = Outline::default();
    let mut batch = Batch::default();
    let mut pen_selected = false;
    let mut saved: Option<Saved> = None;
    let mut opened = false;
    let records = word(data, 52)?;
    // Administrative records (brush changes, begin/end, etc.) do not
    // spend drawing slots. Cap the total scan, drawing records, points
    // per record and emitted geometry independently.
    let mut draws = 0;
    if records > 3072 {
        return None;
    }
    for index in 0..records {
        if index % 64 == 0 && !active() {
            return None;
        }
        let kind = word(data, cursor)?;
        let size = word(data, cursor + 4)? as usize;
        if size < 8 || size > data.len() - cursor || !size.is_multiple_of(4) {
            return None;
        }
        let rec = &data[cursor..cursor + size];
        cursor += size;
        let arg = || word(rec, 8);
        if matches!(kind, 6 | 27 | 88 | 90 | 91) {
            draws += 1;
            if draws > 1024 {
                return None;
            }
            if scale.iter().any(|x| !(0.001..=100.).contains(x)) {
                return None;
            }
            // Keep integer logical coordinates for paths under a common
            // mapping. The viewBox converts once, not once per control point.
            if logical_scale.is_none() {
                let [sx, sy] = scale;
                if let Some(logical) = canvas([
                    x / sx,
                    y / sy,
                    (right - x + 1.) / sx,
                    (bottom - y + 1.) / sy,
                ]) {
                    v = logical;
                    logical_scale = Some(scale);
                } else {
                    logical_scale = Some([1., 1.]);
                }
            }
        }
        let [sx, sy] = logical_scale.unwrap_or([1., 1.]);
        let units = [scale[0] / sx, scale[1] / sy];
        if matches!(kind, 6 | 27 | 88 | 90 | 91) && units.iter().any(|u| *u > 100.) {
            return None;
        }
        // One saved context, one clip, one covering rectangle. Fail
        // closed on unrelated drawing or coordinate changes in the group.
        if let Some(scope) = &saved {
            let valid = if scope.painted {
                kind == 34
            } else if scope.clipping.is_some() {
                matches!(kind, 19 | 37 | 39 | 40 | 91 | 95)
            } else {
                matches!(kind, 6 | 19 | 27 | 59 | 60 | 61 | 67 | 88)
            };
            if !valid {
                return None;
            }
        }
        match kind {
            1 if index == 0 => (),
            14 if cursor == data.len()
                && index + 1 == records
                && !v.c.is_empty()
                && outline.d.is_empty()
                && !opened =>
            {
                return Some(v)
            }
            17 if arg()? == 8 => (), // MM_ANISOTROPIC
            18 if arg()? == 1 => (),
            10 | 12 if pair(rec, 8)? == [0., 0.] => (),
            9 | 11 if pair(rec, 8)?.iter().all(|n| *n > 0.) => {
                if kind == 9 {
                    window = pair(rec, 8)?;
                } else {
                    viewport = pair(rec, 8)?;
                }
                for i in 0..2 {
                    scale[i] = viewport[i] / window[i];
                    if !(1e-9..=1e9).contains(&scale[i]) {
                        return None;
                    }
                }
            }
            19 if matches!(arg()?, 1 | 2) => even = arg()? == 1,
            33 if !opened && outline.d.is_empty() && size == 8 => {
                saved = Some(Saved {
                    color: selected.clone(),
                    even,
                    pen: pen_selected,
                    clipping: None,
                    painted: false,
                });
            }
            67 if !opened && !outline.d.is_empty() && size == 12 && arg()? == 1 => {
                saved.as_mut()?.clipping = Some(even);
            }
            34 if size == 12 && arg()? == u32::MAX => {
                let prior = saved.take()?;
                selected = prior.color;
                even = prior.even;
                pen_selected = prior.pen;
            }
            39 if brushes.len() < 128 => {
                let [r, g, b, _] = word(rec, 16)?.to_le_bytes();
                let brush = match word(rec, 12)? {
                    0 => Some(format!("#{r:02x}{g:02x}{b:02x}")),
                    1 => None, // BS_NULL is valid only for an unpainted outline
                    _ => return None,
                };
                brushes.insert(arg()?, brush);
            }
            95 if word(rec, 28)? & 15 == 5 => null_pen = Some(arg()?),
            37 if Some(arg()?) == null_pen => pen_selected = true,
            37 => selected = brushes.get(&arg()?)?.clone(),
            40 => {
                if Some(arg()?) == null_pen {
                    null_pen = None;
                    pen_selected = false;
                }
                brushes.remove(&arg()?);
            }
            59 if !opened && outline.d.is_empty() => opened = true,
            27 if opened => {
                let [a, b] = pair(rec, 8)?;
                if a.abs() > 1e5 || b.abs() > 1e5 {
                    return None;
                }
                start = [
                    (a * units[0] * 100.).round() / 100.,
                    (b * units[1] * 100.).round() / 100.,
                ];
                current = start;
                outline.add(current);
                write!(outline.d, "M{} {}", current[0], current[1]).ok()?;
            }
            6 if opened && !outline.d.is_empty() => {
                outline.polyline(rec.get(28..)?, word(rec, 24)? as usize, &mut current, units)?
            }
            88 if opened && !outline.d.is_empty() => outline.points(
                rec.get(28..)?,
                word(rec, 24)? as usize,
                Some(&mut current),
                units,
            )?,
            61 if opened && !outline.d.is_empty() => {
                outline.d.push('Z');
                current = start;
            }
            60 if opened => opened = false,
            62 if !opened => batch.paint(&mut v, &mut outline, selected.as_deref()?, even)?,
            90 | 91 if !opened && word(rec, 24)? == 1 && word(rec, 28)? == word(rec, 32)? => {
                let data = rec.get(36..)?;
                let count = word(rec, 28)? as usize;
                if !(2..=2048).contains(&count) || data.len() != count * 4 {
                    return None;
                }
                if kind == 90 {
                    // EMR_POLYPOLYLINE16 with a selected null pen paints
                    // nothing and does not move the current position.
                    if !pen_selected || !outline.d.is_empty() {
                        return None;
                    }
                } else if let Some(scope) = &mut saved {
                    if !pen_selected || !outline.covered_by(data, units) {
                        return None;
                    }
                    batch.paint(&mut v, &mut outline, selected.as_deref()?, scope.clipping?)?;
                    scope.painted = true;
                } else {
                    if !outline.d.is_empty() {
                        return None;
                    }
                    outline.points(data, count, None, units)?;
                    outline.d.push('Z');
                    batch.paint(&mut v, &mut outline, selected.as_deref()?, even)?;
                }
            }
            _ => return None,
        }
        if outline.d.len() > 8192 {
            return None;
        }
    }
    None
}
