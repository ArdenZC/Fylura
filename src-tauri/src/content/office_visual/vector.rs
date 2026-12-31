//! Decode a small static subset only. No native playback, resource references,
//! fonts, styles, XML or drawing programs reach the webview.
use super::{invalid, walk, Node};
mod metafile;
mod placeable;
mod svg;
#[cfg(test)]
mod tests;

// Dense EMFs carry repeated object-table and path-management records.
// Only their binary envelope grows. SVG and emitted path budgets stay bounded.
pub(super) fn allows_size(size: u64, svg: bool) -> bool {
    size <= if svg { 64 * 1024 } else { 96 * 1024 }
}

pub(super) fn project(data: &[u8], svg: bool, active: &dyn Fn() -> bool) -> Option<Node> {
    if !allows_size(data.len() as u64, svg) || !active() {
        return None;
    }
    if svg {
        svg::read(data, active)
    } else if data.starts_with(&0x9ac6cdd7u32.to_le_bytes()) {
        placeable::read(data, active)
    } else {
        metafile::read(data, active)
    }
}
fn canvas([x, y, w, h]: [f64; 4]) -> Option<Node> {
    let mut v = Node {
        k: "vector".into(),
        ..Default::default()
    };
    if w < 0.001 || h < 0.001 || !(0.001..=1000.0).contains(&(w / h)) {
        return None;
    }
    for (k, n) in [("x", x), ("y", y), ("w", w), ("h", h)] {
        if !n.is_finite() || n.abs() > 1e7 || n.to_string().len() > 256 {
            return None;
        }
        v.a.insert(k.into(), n.to_string());
    }
    Some(v)
}
fn path(v: &mut Node, d: String, fill: &str, stroke: &str, width: f64, even: bool) -> Option<()> {
    if v.c.len() >= 128
        || d.len() > 8192
        || !d.starts_with('M')
        || !(0.0..=4096.0).contains(&width)
        || width.to_string().len() > 256
    {
        return None;
    }
    let mut p = Node {
        k: "vectorPath".into(),
        t: d,
        ..Default::default()
    };
    for (key, color) in [("fill", fill), ("stroke", stroke)] {
        if color != "none"
            && !(color.len() == 7
                && color.starts_with('#')
                && color[1..].bytes().all(|c| c.is_ascii_hexdigit()))
        {
            return None;
        }
        p.a.insert(key.into(), color.into());
    }
    p.a.insert("width".into(), width.to_string());
    if even {
        p.a.insert("type".into(), "even".into());
    }
    v.c.push(p);
    Some(())
}
// Rebuild explicit, finite absolute segments. More complex files can use
// their paired PNG/JPEG instead of a partially interpreted drawing.
fn segments(raw: &str) -> Option<String> {
    let mut out = String::new();
    let mut rest = raw.trim();
    let mut cmd = ' ';
    while !rest.is_empty() {
        let first = rest.chars().next()?;
        if first.is_ascii_alphabetic() {
            cmd = first;
            rest = rest[1..].trim_start();
        }
        let count = match cmd {
            'M' | 'L' => 2,
            'C' => 6,
            'Q' => 4,
            'H' | 'V' => 1,
            'Z' | 'z' => 0,
            _ => return None,
        };
        out.push(cmd.to_ascii_uppercase());
        for i in 0..count {
            rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ',');
            let b = rest.as_bytes();
            let mut end = usize::from(matches!(b.first(), Some(b'-' | b'+')));
            while matches!(b.get(end), Some(b'0'..=b'9' | b'.')) {
                end += 1;
            }
            // Office emits small coordinates as e.g. 2.4e-08 adjacent to
            // another coordinate. Only the parsed decimal reaches the path.
            if matches!(b.get(end), Some(b'e' | b'E')) {
                end += 1;
                end += usize::from(matches!(b.get(end), Some(b'-' | b'+')));
                while matches!(b.get(end), Some(b'0'..=b'9')) {
                    end += 1;
                }
            }
            let n = rest.get(..end)?.parse::<f64>().ok()?;
            if !n.is_finite() || n.abs() > 1e7 {
                return None;
            }
            if i > 0 {
                out.push(' ');
            }
            out.push_str(&n.to_string());
            rest = rest[end..].trim_start();
        }
        if out.len() > 8192 {
            return None;
        }
        if cmd == 'M' {
            cmd = 'L';
        }
        if count == 0 {
            cmd = ' ';
        }
    }
    Some(out)
}
