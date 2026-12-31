//! Office SVG illustrations. Interpret only inert shapes and local paints.
//! Every accepted attribute is consumed; unsupported content discards the image.
use super::{canvas, invalid, path, segments, walk, Node};
use quick_xml::events::{BytesStart, Event};
use std::collections::{HashMap, HashSet};

mod gradient;

type Attrs = HashMap<String, String>;
fn attributes(e: &BytesStart<'_>, ids: &mut HashSet<String>) -> Option<Attrs> {
    let mut attrs = Attrs::new();
    for attr in e.attributes().take(17) {
        let a = attr.ok()?;
        let key = std::str::from_utf8(a.key.as_ref()).ok()?;
        let value = std::str::from_utf8(&a.value).ok()?;
        if attrs.len() >= 16 || attrs.insert(key.to_owned(), value.to_owned()).is_some() {
            return None;
        }
    }
    if let Some(id) = attrs.get("id") {
        if id.is_empty()
            || id.len() > 128
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
            || !ids.insert(id.clone())
        {
            return None;
        }
    }
    Some(attrs)
}

fn bounded(n: f64) -> Option<f64> {
    (n.abs() <= 1e7 && n.to_string().len() <= 256).then_some(n)
}
fn number(raw: &str) -> Option<f64> {
    bounded(raw.parse().ok()?)
}
fn numbers<const N: usize>(raw: &str) -> Option<[f64; N]> {
    let mut parts = raw.split_ascii_whitespace();
    let mut values = [0.; N];
    for value in &mut values {
        *value = number(parts.next()?)?;
    }
    parts.next().is_none().then_some(values)
}
fn optional(a: &mut Attrs, k: &str, fallback: f64) -> Option<f64> {
    a.remove(k).map_or(Some(fallback), |s| number(&s))
}
fn opacity(a: &mut Attrs, k: &str) -> Option<f64> {
    optional(a, k, 1.).filter(|v| (0.0..=1.0).contains(v))
}

fn geometry(kind: &[u8], a: &mut Attrs) -> Option<String> {
    match kind {
        b"path" => segments(&a.remove("d")?),
        b"rect" => {
            let (x, y) = (optional(a, "x", 0.)?, optional(a, "y", 0.)?);
            let (w, h) = (number(&a.remove("width")?)?, number(&a.remove("height")?)?);
            let (r, b) = (bounded(x + w)?, bounded(y + h)?);
            let has_rx = a.contains_key("rx");
            let rx = optional(a, "rx", 0.)?;
            let ry = optional(a, "ry", rx)?;
            let rx = if has_rx { rx } else { ry };
            if w <= 0. || h <= 0. || rx < 0. || ry < 0. {
                return None;
            }
            if rx == 0. || ry == 0. {
                return Some(format!("M{x} {y}H{r}V{b}H{x}Z"));
            }
            let (rx, ry) = (rx.min(w * 0.5), ry.min(h * 0.5));
            let arc = format!("A{rx} {ry} 0 0 1");
            let (x1, x2, y1, y2) = (x + rx, r - rx, y + ry, b - ry);
            Some(format!("M{x1} {y}H{x2}{arc} {r} {y1}V{y2}{arc} {x2} {b}H{x1}{arc} {x} {y2}V{y1}{arc} {x1} {y}Z"))
        }
        b"circle" | b"ellipse" => {
            let (x, y) = (optional(a, "cx", 0.)?, optional(a, "cy", 0.)?);
            let (rx, ry) = if kind == b"circle" {
                let r = number(&a.remove("r")?)?;
                (r, r)
            } else {
                (number(&a.remove("rx")?)?, number(&a.remove("ry")?)?)
            };
            if rx <= 0. || ry <= 0. || y.abs() + ry > 1e7 {
                return None;
            }
            let (l, r) = (bounded(x - rx)?, bounded(x + rx)?);
            Some(format!(
                "M{r} {y}A{rx} {ry} 0 0 1 {l} {y}A{rx} {ry} 0 0 1 {r} {y}Z"
            ))
        }
        _ => None,
    }
}

fn shape(v: &mut Node, kind: &[u8], mut a: Attrs, paints: &HashMap<String, usize>) -> Option<()> {
    a.remove("id");
    let drawing = geometry(kind, &mut a)?;
    let fill = a.remove("fill").unwrap_or_else(|| "#000000".into());
    let stroke = a.remove("stroke").unwrap_or_else(|| "none".into());
    let width = optional(&mut a, "stroke-width", 1.)?;
    let alpha = opacity(&mut a, "opacity")?;
    let even = match a.remove("fill-rule").as_deref() {
        Some("evenodd") => true,
        Some("nonzero") | None => false,
        _ => return None,
    };
    let gradient = if let Some(id) = fill.strip_prefix("url(#") {
        Some(*paints.get(id.strip_suffix(')')?)?)
    } else {
        None
    };
    // As with simple SVG, stroke joins use the renderer default.
    a.remove("stroke-miterlimit");
    if !a.is_empty() {
        return None;
    }
    path(
        v,
        drawing,
        if gradient.is_some() { "none" } else { &fill },
        &stroke,
        width,
        even,
    )?;
    let p = v.c.last_mut()?;
    if let Some(index) = gradient {
        p.a.insert("gradient".into(), index.to_string());
    }
    if alpha != 1. {
        p.a.insert("opacity".into(), alpha.to_string());
    }
    Some(())
}

pub(super) fn read(data: &[u8], active: &dyn Fn() -> bool) -> Option<Node> {
    let mut result = None;
    let mut ids = HashSet::new();
    let mut paints = HashMap::new();
    let mut defs = false;
    walk(data, active, |event, depth| {
        match event {
            Event::Start(ref e)
                if depth == 1 && e.name().as_ref() == b"svg" && result.is_none() =>
            {
                let mut a = attributes(e, &mut ids).ok_or_else(invalid)?;
                let dims = a
                    .remove("viewBox")
                    .and_then(|s| numbers(&s))
                    .and_then(canvas);
                if !a.keys().all(|k| {
                    matches!(
                        k.as_str(),
                        "xmlns" | "xmlns:xlink" | "width" | "height" | "id" | "overflow"
                    )
                }) {
                    return Err(invalid());
                }
                result = Some(dims.ok_or_else(invalid)?);
            }
            Event::Start(ref e)
                if depth == 2
                    && e.name().as_ref() == b"defs"
                    && e.attributes().next().is_none()
                    && result.as_ref().is_some_and(|v| v.c.is_empty()) =>
            {
                defs = true
            }
            Event::Start(ref e) if defs && depth == 3 => {
                let a = attributes(e, &mut ids).ok_or_else(invalid)?;
                let v = result.as_mut().ok_or_else(invalid)?;
                let (id, paint) = gradient::definition(e.name().as_ref(), a).ok_or_else(invalid)?;
                if paints.len() >= 16 {
                    return Err(invalid());
                }
                paints.insert(id, v.c.len());
                v.c.push(paint);
            }
            Event::Empty(ref e) if defs && depth == 3 && e.name().as_ref() == b"stop" => {
                let a = attributes(e, &mut ids).ok_or_else(invalid)?;
                let paint = result
                    .as_mut()
                    .and_then(|v| v.c.last_mut())
                    .ok_or_else(invalid)?;
                if paint.c.len() >= 16 {
                    return Err(invalid());
                }
                paint.c.push(gradient::stop(a).ok_or_else(invalid)?);
            }
            Event::End(_) if defs && depth == 3 => {
                if result
                    .as_ref()
                    .and_then(|v| v.c.last())
                    .is_none_or(|paint| paint.c.is_empty())
                {
                    return Err(invalid());
                }
            }
            Event::End(_) if defs && depth == 2 => defs = false,
            Event::Start(ref e) if !defs && depth > 1 && e.name().as_ref() == b"g" => {
                if attributes(e, &mut ids)
                    .ok_or_else(invalid)?
                    .keys()
                    .any(|k| k != "id")
                {
                    return Err(invalid());
                }
            }
            Event::Empty(ref e) if !defs && depth >= 1 => {
                let a = attributes(e, &mut ids).ok_or_else(invalid)?;
                shape(
                    result.as_mut().ok_or_else(invalid)?,
                    e.name().as_ref(),
                    a,
                    &paints,
                )
                .ok_or_else(invalid)?
            }
            Event::End(_) | Event::Decl(_) | Event::Comment(_) => (),
            Event::Text(t) if t.iter().all(u8::is_ascii_whitespace) => (),
            _ => return Err(invalid()),
        }
        Ok(())
    })
    .ok()?;
    result.filter(|v| v.c.len() > paints.len())
}
