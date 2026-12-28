use super::{bounded, number, numbers, opacity, optional, Attrs, Node};

// A similarity transform preserves the linear ramp normal and circular bands.
// Reject skew and non-uniform scale rather than silently changing the paint.
pub(super) fn definition(kind: &[u8], mut a: Attrs) -> Option<(String, Node)> {
    let id = a.remove("id")?;
    if a.remove("gradientUnits")? != "userSpaceOnUse" {
        return None;
    }
    let [xx, yx, xy, yy, tx, ty] = match a.remove("gradientTransform") {
        Some(raw) => numbers(raw.strip_prefix("matrix(")?.strip_suffix(')')?)?,
        None => [1., 0., 0., 1., 0., 0.],
    };
    let scale = xx.hypot(yx);
    if !(0.001..=1000.).contains(&scale) || !((xx == yy && xy == -yx) || (xx == -yy && xy == yx)) {
        return None;
    }
    let point = |x, y| (xx * x + xy * y + tx, yx * x + yy * y + ty);
    let mut paint = Node::default();
    let mut set = |key: &str, value: f64| {
        paint.a.insert(key.into(), bounded(value)?.to_string());
        Some(())
    };
    match kind {
        b"linearGradient" => {
            paint.k = "vectorLinear".into();
            let (x1, y1) = point(optional(&mut a, "x1", 0.)?, optional(&mut a, "y1", 0.)?);
            let (x2, y2) = point(number(&a.remove("x2")?)?, optional(&mut a, "y2", 0.)?);
            set("x1", x1)?;
            set("y1", y1)?;
            set("x2", x2)?;
            set("y2", y2)?;
        }
        b"radialGradient" => {
            paint.k = "vectorRadial".into();
            let (cx, cy) = point(number(&a.remove("cx")?)?, number(&a.remove("cy")?)?);
            let r = number(&a.remove("r")?)? * scale;
            if r <= 0. {
                return None;
            }
            set("cx", cx)?;
            set("cy", cy)?;
            set("r", r)?;
        }
        _ => return None,
    }
    a.is_empty().then_some((id, paint))
}

pub(super) fn stop(mut a: Attrs) -> Option<Node> {
    let color = a.remove("stop-color").unwrap_or_else(|| "#000000".into());
    let offset = number(&a.remove("offset")?)?;
    let alpha = opacity(&mut a, "stop-opacity")?;
    if !a.is_empty()
        || !(0.0..=1.0).contains(&offset)
        || color.len() != 7
        || !color.starts_with('#')
        || !color[1..].bytes().all(|b| b.is_ascii_hexdigit())
    {
        return None;
    }
    Some(Node {
        k: "vectorStop".into(),
        a: Attrs::from([
            ("color".into(), color),
            ("offset".into(), offset.to_string()),
            ("opacity".into(), alpha.to_string()),
        ]),
        ..Default::default()
    })
}
