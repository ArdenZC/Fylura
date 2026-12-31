use super::{pair, path, Node};
use std::fmt::Write;

#[derive(Clone, Copy)]
struct Bounds {
    min: [f64; 2],
    max: [f64; 2],
}
impl Bounds {
    fn intersects(&self, other: Self) -> bool {
        (0..2).all(|i| self.min[i] <= other.max[i] && other.min[i] <= self.max[i])
    }
    fn contains(&self, other: Self) -> bool {
        (0..2).all(|i| self.min[i] <= other.min[i] && other.max[i] <= self.max[i])
    }
}

#[derive(Default)]
pub(super) struct Outline {
    pub d: String,
    bounds: Option<Bounds>,
}
fn scaled([x, y]: [f64; 2], scale: [f64; 2]) -> [f64; 2] {
    [
        (x * scale[0] * 100.).round() / 100.,
        (y * scale[1] * 100.).round() / 100.,
    ]
}

fn short(p: &[u8], scale: [f64; 2]) -> [f64; 2] {
    scaled(
        [
            i16::from_le_bytes([p[0], p[1]]) as f64,
            i16::from_le_bytes([p[2], p[3]]) as f64,
        ],
        scale,
    )
}
impl Outline {
    pub fn add(&mut self, point: [f64; 2]) {
        let bounds = self.bounds.get_or_insert(Bounds {
            min: point,
            max: point,
        });
        for (i, &x) in point.iter().enumerate() {
            bounds.min[i] = bounds.min[i].min(x);
            bounds.max[i] = bounds.max[i].max(x);
        }
    }

    pub fn polyline(
        &mut self,
        data: &[u8],
        count: usize,
        current: &mut [f64; 2],
        scale: [f64; 2],
    ) -> Option<()> {
        if count == 0 || count > 2048 || data.len() != count * 8 {
            return None;
        }
        for chunk in data.chunks_exact(8) {
            let point = pair(chunk, 0)?;
            if point.iter().any(|v| v.abs() > 1e5) {
                return None;
            }
            *current = scaled(point, scale);
            self.add(*current);
            write!(self.d, "L{} {}", current[0], current[1]).ok()?;
            if self.d.len() > 8192 {
                return None;
            }
        }
        Some(())
    }
    pub fn points(
        &mut self,
        data: &[u8],
        count: usize,
        mut origin: Option<&mut [f64; 2]>,
        scale: [f64; 2],
    ) -> Option<()> {
        let curve = origin.is_some();
        if count == 0
            || count > 2048
            || data.len() != 4 * count
            || curve && !count.is_multiple_of(3)
        {
            return None;
        }
        for (i, p) in data.chunks_exact(4).enumerate() {
            let [x, y] = short(p, scale);
            self.add([x, y]);
            if let Some(from) = origin.as_deref_mut() {
                // All three points of a relative cubic use the same origin.
                let delta = |end: f64, start: f64| ((end - start) * 100.).round() / 100.;
                let cmd = if i.is_multiple_of(3) { 'c' } else { ' ' };
                write!(self.d, "{cmd}{} {}", delta(x, from[0]), delta(y, from[1])).ok()?;
                if i % 3 == 2 {
                    *from = [x, y];
                }
            } else {
                let cmd = if i == 0 { 'M' } else { 'L' };
                write!(self.d, "{cmd}{x} {y}").ok()?;
            }
            if self.d.len() > 8192 {
                return None;
            }
        }
        Some(())
    }

    // Restrict RGN_AND to a single opaque rectangle covering the entire
    // clip. Cubics lie within the convex hull of their control points.
    // The exact intersection in this case is the original clip outline.
    pub fn covered_by(&self, polygon: &[u8], scale: [f64; 2]) -> bool {
        if polygon.len() != 20 {
            return false;
        }
        let [[x, y], [a, b], [u, v], [c, d], end] =
            std::array::from_fn(|i| short(&polygon[i * 4..], scale));
        x != u
            && y != v
            && [x, y] == end
            && ((a == x && b == v && c == u && d == y) || (a == u && b == y && c == x && d == v))
            && self.bounds.is_some_and(|hull| {
                Bounds {
                    min: [x.min(u), y.min(v)],
                    max: [x.max(u), y.max(v)],
                }
                .contains(hull)
            })
    }
}

#[derive(Default)]
pub(super) struct Batch {
    last: Vec<Bounds>,
    bytes: usize,
}
impl Batch {
    pub fn paint(
        &mut self,
        v: &mut Node,
        outline: &mut Outline,
        color: &str,
        even: bool,
    ) -> Option<()> {
        let Outline { d, bounds } = std::mem::take(outline);
        let bounds = bounds?;
        self.bytes = self.bytes.checked_add(d.len())?;
        if !d.starts_with('M') || self.bytes > 64 * 1024 {
            return None;
        }
        // Combine adjacent nonintersecting fills only. Overlapping paths
        // must retain independent winding, paint order and holes.
        if let Some(previous) = v.c.last_mut().filter(|node| {
            node.a.get("fill").is_some_and(|f| f == color)
                && node.a.contains_key("type") == even
                && node.t.len() + d.len() <= 8192
                && self.last.len() < 32
                && !self.last.iter().any(|b| b.intersects(bounds))
        }) {
            previous.t.push_str(&d);
        } else {
            path(v, d, color, "none", 0., even)?;
            self.last.clear();
        }
        self.last.push(bounds);
        Some(())
    }
}
