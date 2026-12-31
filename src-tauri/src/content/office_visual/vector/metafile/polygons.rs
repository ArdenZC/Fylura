//! Converted WMF illustrations may store a redundant copy of the original
//! in a public comment. Ignore that payload and accept only independent
//! opaque EMF polygon fills with a null pen and one fixed coordinate map.
use super::{canvas, pair, path, word, Node, Records};
use std::fmt::Write;

fn polygon(record: &[u8], origin: [i64; 2]) -> Option<String> {
    let count = word(record, 24)? as usize;
    if !(3..=2048).contains(&count) || record.len() != 28 + count * 4 {
        return None;
    }
    let mut points: Vec<[i64; 2]> = Vec::with_capacity(count);
    for p in record[28..].chunks_exact(4) {
        let x = i64::from(i16::from_le_bytes([p[0], p[1]])) - origin[0];
        let y = i64::from(i16::from_le_bytes([p[2], p[3]])) - origin[1];
        if points.last() == Some(&[x, y]) {
            continue;
        }
        // Discard only intermediate points on the same straight segment.
        while let [.., [a, b], [c, d]] = points.as_slice() {
            let (dx, dy) = (x - c, y - d);
            if dx * (d - b) != dy * (c - a) || dx * (c - a) + dy * (d - b) < 0 {
                break;
            }
            points.pop();
        }
        points.push([x, y]);
    }
    let [x, y] = *points.first()?;
    let mut result = format!("M{x} {y}");
    for edge in points.windows(2) {
        let [x, y] = edge[1];
        if x == edge[0][0] {
            write!(result, "V{y}").ok()?;
        } else if y == edge[0][1] {
            write!(result, "H{x}").ok()?;
        } else {
            write!(result, "L{x} {y}").ok()?;
        }
        if result.len() >= 8192 {
            return None;
        }
    }
    result.push('Z');
    Some(result)
}

pub(super) fn read(data: &[u8], offset: usize, active: &dyn Fn() -> bool) -> Option<Node> {
    let mut records = Records {
        remaining: word(data, 52)?.checked_sub(1)?,
        rest: data.get(offset..)?,
    };
    if records.remaining > 1024 || !offset.is_multiple_of(4) || pair(data, 8)? != [0., 0.] {
        return None;
    }
    let comment = records.next(70, 0)?;
    let bytes = word(comment, 8)? as usize;
    if comment.get(12..16)? != b"GDIC"
        || word(comment, 16)? != 0x8000_0001
        || word(comment, 20)? != 0x300
        || word(comment, 28)? != 0
        || word(comment, 32)? as usize + 24 != bytes
        || 12 + bytes.next_multiple_of(4) != comment.len()
    {
        return None;
    }
    records.value(17, 8)?;
    let viewport = pair(records.next(11, 16)?, 8)?;
    if viewport != pair(data, 16)? || viewport != pair(records.next(9, 16)?, 8)? {
        return None;
    }
    let origin = pair(records.next(10, 16)?, 8)?.map(|n| n as i64);
    let window = pair(records.next(9, 16)?, 8)?;
    for i in 0..2 {
        if window[i] <= 0.
            || !(0.001..=100.).contains(&(viewport[i] / window[i]))
            || origin[i].abs() > 1_000_000
        {
            return None;
        }
    }
    let mut drawing = canvas([0., 0., window[0], window[1]])?;
    records.value(20, 13)?; // R2_COPYPEN
    records.value(22, 24)?;
    records.value(18, 1)?;
    records.value(24, 0)?;
    records.value(25, 0x00ff_ffff)?;
    records.next(33, 8)?;
    let mut brushes = [None; 128];
    let mut selected = None;
    let mut no_pen = false;
    let mut remaining = 64 * 1024usize;
    loop {
        if !active() {
            return None;
        }
        let kind = word(records.rest, 0)?;
        match kind {
            39 => {
                let r = records.next(kind, 24)?;
                let id = word(r, 8)? as usize;
                let [red, green, blue, reserved] = word(r, 16)?.to_le_bytes();
                if id == 0
                    || word(r, 12)? != 0
                    || reserved != 0
                    || brushes.get_mut(id)?.replace([red, green, blue]).is_some()
                {
                    return None;
                }
            }
            37 => {
                let id = word(records.next(kind, 12)?, 8)? as usize;
                if id == 0x8000_0008 {
                    no_pen = true;
                } else {
                    brushes.get(id)?.as_ref()?;
                    selected = Some(id);
                }
            }
            40 => {
                let id = word(records.next(kind, 12)?, 8)? as usize;
                if selected == Some(id) {
                    return None;
                }
                brushes.get_mut(id)?.take()?;
            }
            86 if no_pen => {
                let [red, green, blue] = brushes[selected?]?;
                let d = polygon(records.next(kind, 0)?, origin)?;
                remaining = remaining.checked_sub(d.len())?;
                path(
                    &mut drawing,
                    d,
                    &format!("#{red:02x}{green:02x}{blue:02x}"),
                    "none",
                    0.,
                    true,
                )?;
            }
            34 => break,
            _ => return None,
        }
    }
    records.value(34, u32::MAX)?;
    records.value(37, 0x8000_0007)?;
    records.value(37, 0x8000_0000)?;
    records.value(48, 0x8000_000f)?;
    if pair(records.next(75, 16)?, 8)? != [0., 5.] {
        return None;
    }
    while word(records.rest, 0)? == 40 {
        let id = word(records.next(40, 12)?, 8)? as usize;
        brushes.get_mut(id)?.take()?;
    }
    records.next(14, 20)?;
    (records.remaining == 0 && records.rest.is_empty() && !drawing.c.is_empty() && active())
        .then_some(drawing)
}

#[test]
fn office_converted_polygon_preserves_reversals_and_rejects_bad_counts() {
    let mut record = vec![0; 28];
    record[24] = 6;
    for (x, y) in [(1i16, -5i16), (2, -5), (4, -5), (3, -5), (3, 0), (1, -5)] {
        record.extend(x.to_le_bytes());
        record.extend(y.to_le_bytes());
    }
    assert_eq!(polygon(&record, [1, -5]).unwrap(), "M0 0H3H2V5L0 0Z");
    record[24] = 5;
    assert!(polygon(&record, [1, -5]).is_none());
}

#[test]
fn office_converted_polygons_discard_the_alternate_and_require_a_null_pen() {
    fn example(pen: u32, command: u32) -> Vec<u8> {
        let mut data = vec![
            1, 88, 0, 0, 100, 100, 0, 0, 0, 0, 0x464d4520, 0x10000, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0,
        ];
        let records: &[&[u32]] = &[
            &[
                70, 40, 28, 0x43494447, 0x80000001, 0x300, 0, 0, 4, 0xdeadbeef,
            ],
            &[17, 12, 8],
            &[11, 16, 100, 100],
            &[9, 16, 100, 100],
            &[10, 16, 1, 1],
            &[9, 16, 200, 200],
            &[20, 12, 13],
            &[22, 12, 24],
            &[18, 12, 1],
            &[24, 12, 0],
            &[25, 12, 0xffffff],
            &[33, 8],
            &[39, 24, 1, 0, 0x332211, 0],
            &[37, 12, 1],
            &[37, 12, pen],
            &[command, 40, 0, 0, 4, 4, 3, 0x10001, 0x10009, 0x90009],
            &[34, 12, u32::MAX],
            &[37, 12, 0x80000007],
            &[37, 12, 0x80000000],
            &[48, 12, 0x8000000f],
            &[75, 16, 0, 5],
            &[40, 12, 1],
            &[14, 20, 0, 16, 20],
        ];
        for rec in records {
            data.extend_from_slice(rec);
        }
        data[12] = (data.len() * 4) as u32;
        data[13] = 1 + records.len() as u32;
        data.into_iter().flat_map(u32::to_le_bytes).collect()
    }
    let bytes = example(0x80000008, 86);
    let view = super::read(&bytes, &|| true).unwrap();
    assert_eq!(view.c.len(), 1);
    assert_eq!(view.c[0].a["fill"], "#112233");
    assert_eq!(view.c[0].t, "M0 0H8V8Z");
    assert!(super::read(&bytes, &|| false).is_none());
    assert!(super::read(&example(1, 86), &|| true).is_none());
    assert!(super::read(&example(0x80000008, 70), &|| true).is_none());
    let mut bad = bytes;
    bad[96] += 1;
    assert!(super::read(&bad, &|| true).is_none());
}
