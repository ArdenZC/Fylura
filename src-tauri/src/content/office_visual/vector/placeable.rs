//! Static polygon-only placeable WMF. Reject any unsupported state or
//! drawing record, even after successful paths. Never play a metafile.
use super::{canvas, path, Node};
use std::fmt::Write;

fn word(data: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes(data.get(i..i + 2)?.try_into().ok()?))
}

fn dword(data: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(i..i + 4)?.try_into().ok()?))
}

fn coordinate(data: &[u8], i: usize) -> Option<i32> {
    Some(i32::from(word(data, i)? as i16))
}

enum Object {
    Pen { null: bool },
    Brush(Option<String>),
}

pub(super) fn read(data: &[u8], active: &dyn Fn() -> bool) -> Option<Node> {
    if data.len() > 96 * 1024
        || !active()
        || dword(data, 0)? != 0x9ac6_cdd7
        || word(data, 4)? != 0
        || word(data, 14)? == 0
        || dword(data, 16)? != 0
        || word(data, 22)? != 1
        || word(data, 24)? != 9
        || word(data, 26)? != 0x300
        || dword(data, 28)? as usize != (data.len() - 22) / 2
        || word(data, 38)? != 0
    {
        return None;
    }
    let mut checksum = 0;
    for i in (0..22).step_by(2) {
        checksum ^= word(data, i)?;
    }
    let slots = word(data, 32)? as usize;
    if checksum != 0 || !(1..=64).contains(&slots) {
        return None;
    }
    let left = coordinate(data, 6)?;
    let top = coordinate(data, 8)?;
    let bottom = coordinate(data, 12)?;
    let w = coordinate(data, 10)? - left;
    let h = bottom - top;
    // Translate the viewBox with the drawing. This keeps dense paths short
    // without rounding any coordinates or dropping vertices.
    let (cx, cy) = (w / 2, h / 2);
    let mut result = canvas([(-cx).into(), (-cy).into(), w.into(), h.into()])?;
    let mut objects: Vec<Option<Object>> = (0..slots).map(|_| None).collect();
    let (mut pen, mut brush) = (None, None);
    let mut pos = 40;
    let mut peak = 0;
    let mut points = 0;
    let mut bytes = 0;
    let mut even = true;
    for index in 0usize..1024 {
        if index.is_multiple_of(32) && !active() {
            return None;
        }
        let words = dword(data, pos)?;
        if !(3..=2052).contains(&words) {
            return None;
        }
        peak = peak.max(words);
        let op = word(data, pos + 4)?;
        let end = pos + words as usize * 2;
        let args = data.get(pos + 6..end)?;
        pos = end;
        // Only one fixed mapping is accepted. An inverted y extent places
        // the window origin at the bottom of the logical bounding box.
        match (index, op, args.len()) {
            (0, 0x020b, 4) if coordinate(args, 0)? == bottom && coordinate(args, 2)? == left => {
                continue
            }
            (1, 0x020c, 4) if coordinate(args, 0)? == -h && coordinate(args, 2)? == w => continue,
            (0 | 1, _, _) => return None,
            _ => {}
        }
        match (op, args.len()) {
            (0, 0) if pos == data.len() && !result.c.is_empty() && peak == dword(data, 34)? => {
                return Some(result)
            }
            (0x0104, 2) if word(args, 0)? == 13 => {} // R2_COPYPEN
            (0x0106, 2) => {
                even = match word(args, 0)? {
                    1 => true,
                    2 => false,
                    _ => return None,
                }
            }
            (0x02fa, 10 | 12)
                if matches!(word(args, 0)?, 0 | 5)
                    && dword(args, 2)? == 0
                    && args[9] == 0
                    && (args.len() == 10 || word(args, 10)? == 0x22) =>
            {
                *objects.iter_mut().find(|v| v.is_none())? = Some(Object::Pen {
                    null: word(args, 0)? == 5,
                });
            }
            (0x02fc, 8) if args[5] == 0 && word(args, 6)? == 0 => {
                let color = match word(args, 0)? {
                    0 => Some(format!("#{:02x}{:02x}{:02x}", args[2], args[3], args[4])),
                    1 => None,
                    _ => return None,
                };
                *objects.iter_mut().find(|v| v.is_none())? = Some(Object::Brush(color));
            }
            (0x012d, 2) => {
                let id = word(args, 0)? as usize;
                match objects.get(id)?.as_ref()? {
                    Object::Pen { .. } => pen = Some(id),
                    Object::Brush(_) => brush = Some(id),
                }
            }
            (0x01f0, 2) => {
                let id = word(args, 0)? as usize;
                if Some(id) == pen || Some(id) == brush {
                    return None;
                }
                objects.get_mut(id)?.take()?;
            }
            (0x0324, _) => {
                let n = word(args, 0)? as usize;
                points += n;
                if !(3..=1024).contains(&n)
                    || args.len() != 2 + n * 4
                    || points > 8192
                    || !matches!(objects.get(pen?)?.as_ref()?, Object::Pen { null: true })
                {
                    return None;
                }
                let Object::Brush(Some(fill)) = objects.get(brush?)?.as_ref()? else {
                    return None;
                };
                let mut d = String::new();
                for (i, pt) in args[2..].chunks_exact(4).enumerate() {
                    if i.is_multiple_of(256) && !active() {
                        return None;
                    }
                    let x = coordinate(pt, 0)? - left;
                    let y = bottom - coordinate(pt, 2)?;
                    if !(0..=w).contains(&x) || !(0..=h).contains(&y) {
                        return None;
                    }
                    d.push(if i == 0 { 'M' } else { 'L' });
                    write!(d, "{} {}", x - cx, y - cy).ok()?;
                }
                d.push('Z');
                bytes += d.len();
                if bytes > 64 * 1024 {
                    return None;
                }
                path(&mut result, d, fill, "none", 0.0, even)?;
            }
            _ => return None,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture() -> Vec<u8> {
        let mut words: Vec<u16> = vec![
            0xcdd7, 0x9ac6, 0, 65436, 65386, 0, 65486, 1000, 0, 0, 0, 1, 9, 0x300, 0, 0, 2, 10, 0,
            0, 5, 0, 0x020b, 65486, 65436, 5, 0, 0x020c, 65436, 100, 8, 0, 0x02fa, 5, 0, 0, 0, 0,
            4, 0, 0x012d, 0, 7, 0, 0x02fc, 0, 0x2211, 0x33, 0, 4, 0, 0x012d, 1, 10, 0, 0x0324, 3,
            65436, 65486, 0, 65486, 0, 65386, 3, 0, 0,
        ];
        words[10] = words[..10].iter().fold(0, |acc, n| acc ^ n);
        words[14] = (words.len() - 11) as u16;
        words.into_iter().flat_map(u16::to_le_bytes).collect()
    }

    #[test]
    fn office_placeable_projects_only_bounded_solid_polygons() {
        let data = picture();
        let image = read(&data, &|| true).unwrap();
        assert_eq!(image.c.len(), 1);
        assert_eq!(image.c[0].t, "M-50 -50L50 -50L50 50Z");
        assert_eq!(image.c[0].a["fill"], "#112233");
        assert_eq!(image.c[0].a["type"], "even");
        assert!(read(&data, &|| false).is_none());
        for n in 0..data.len() {
            assert!(read(&data[..n], &|| true).is_none());
        }
        // Header checksum, record peak, mapping, pen, palette, handle,
        // point count, off-canvas point, or a late unsupported escape.
        for (word, value) in [
            (10, 0u16),
            (17, 11),
            (28, 100),
            (33, 0),
            (47, 0xff33),
            (52, 3),
            (56, 40),
            (57, 1),
            (65, 0x0626),
        ] {
            let mut bad = data.clone();
            bad[word * 2..word * 2 + 2].copy_from_slice(&value.to_le_bytes());
            assert!(read(&bad, &|| true).is_none(), "{word}");
        }
    }
}
