//! A small allowlist for document structure and full-page office clipping.
//! Any uncertainty invalidates the whole extraction, including prior streams.
use super::{number, token, PdfStop, Value, AMBIGUOUS};

pub(super) fn decimal(value: &[u8]) -> Option<f64> {
    std::str::from_utf8(value)
        .ok()?
        .parse::<f64>()
        .ok()
        .filter(|n| n.is_finite())
}

pub(super) fn bounds(value: &Value<'_>) -> Result<[f64; 4], PdfStop> {
    let Value::Array(parts) = value else {
        return Err(AMBIGUOUS);
    };
    if parts.len() != 4 {
        return Err(AMBIGUOUS);
    }
    let mut result = [0.; 4];
    for (part, field) in parts.iter().zip(&mut result) {
        let Value::Atom(n) = part else {
            return Err(AMBIGUOUS);
        };
        *field = decimal(n).ok_or(AMBIGUOUS)?;
    }
    if result[2] <= result[0] || result[3] <= result[1] {
        return Err(AMBIGUOUS);
    }
    Ok(result)
}

fn page_clip(rest: &mut &[u8], bounds: Option<[f64; 4]>) -> Option<()> {
    let mut look = *rest;
    let mut coords = [0.; 4];
    for value in &mut coords {
        *value = decimal(token(&mut look)?)?;
    }
    if token(&mut look)? != b"re"
        || !matches!(token(&mut look)?, b"W" | b"W*")
        || token(&mut look)? != b"n"
    {
        return None;
    }
    coords[2] += coords[0];
    coords[3] += coords[1];
    // Office exporters round coordinates independently to hundredths of a point.
    if coords
        .iter()
        .zip(bounds?)
        .any(|(actual, page)| (*actual - page).abs() > 0.05)
    {
        return None;
    }
    *rest = look;
    Some(())
}

#[derive(Default)]
pub(super) struct Visibility {
    zeroes: u8,
    marked: usize,
    numbers: [f64; 6],
    count: usize,
    origin: [f64; 2],
    leading: f64,
    cursor: f64,
    size: f64,
    spacing: f64,
    saves: Vec<(f64, f64, f64)>,
}

impl Visibility {
    pub(super) fn complete(&self) -> bool {
        self.marked == 0 && self.saves.is_empty()
    }

    fn position(&mut self, x: f64, y: f64, area: Option<[f64; 4]>) -> Result<(), PdfStop> {
        let [left, bottom, right, top] = area.ok_or(AMBIGUOUS)?;
        if x < left || y < bottom || x >= right || y >= top {
            return Err(AMBIGUOUS);
        }
        self.origin = [x, y];
        self.cursor = x;
        Ok(())
    }

    pub(super) fn shift(&mut self, adjustment: f64) {
        self.cursor -= self.size * adjustment / 1000.;
    }

    pub(super) fn glyph(&mut self, width: f64, area: Option<[f64; 4]>) -> Result<(), PdfStop> {
        let [left, bottom, right, top] = area.ok_or(AMBIGUOUS)?;
        let next = self.cursor + self.size * width / 1000.;
        if !next.is_finite()
            || self.cursor < left
            || self.cursor >= right
            || next > right
            || self.origin[1] < bottom
            || self.origin[1] + self.size > top
            || self.size < 1.
        {
            return Err(AMBIGUOUS);
        }
        self.cursor = next + self.spacing;
        Ok(())
    }

    pub(super) fn observe(
        &mut self,
        op: &[u8],
        rest: &mut &[u8],
        area: Option<[f64; 4]>,
    ) -> Result<(), PdfStop> {
        if op.contains(&0) {
            return Err(AMBIGUOUS);
        }
        let zeros = self.zeroes;
        self.zeroes = if op == b"0" {
            zeros.saturating_add(1)
        } else {
            0
        };
        if let Some(value) = decimal(op) {
            if let Some(slot) = self.numbers.get_mut(self.count) {
                *slot = value;
            }
            self.count = self.count.saturating_add(1);
            return Ok(());
        }
        let count = std::mem::take(&mut self.count);
        let [a, b, c, d, e, f] = self.numbers;
        match op {
            b"BT" => {
                self.origin = [0., 0.];
                self.cursor = 0.;
            }
            // A general transform, invisible type size or off-page origin
            // requires a renderer. Never index the strings on speculation.
            b"cm" if count != 6 || self.numbers != [1., 0., 0., 1., 0., 0.] => {
                return Err(AMBIGUOUS)
            }
            b"Tm" => {
                if count != 6 || [a, b, c, d] != [1., 0., 0., 1.] {
                    return Err(AMBIGUOUS);
                }
                self.position(e, f, area)?;
            }
            b"Td" | b"TD" => {
                if count != 2 {
                    return Err(AMBIGUOUS);
                }
                self.position(self.origin[0] + a, self.origin[1] + b, area)?;
                if op == b"TD" {
                    self.leading = -b;
                }
            }
            b"TL" if count == 1 => self.leading = a,
            b"TL" => return Err(AMBIGUOUS),
            b"'" | b"\"" => return Err(AMBIGUOUS),
            b"T*" => self.position(self.origin[0], self.origin[1] - self.leading, area)?,
            b"Tf" if count != 1 || a < 1. => return Err(AMBIGUOUS),
            b"Tf" => self.size = a,
            b"Tc" if count == 1 => self.spacing = a,
            b"Tc" => return Err(AMBIGUOUS),
            b"Tw" if count != 1 || a != 0. => return Err(AMBIGUOUS),
            b"Tz" if count != 1 || a != 100. => return Err(AMBIGUOUS),
            b"Ts" if count != 1 || a != 0. => return Err(AMBIGUOUS),
            b"Tr" | b"g" if zeros < 1 => return Err(AMBIGUOUS),
            b"rg" if zeros < 3 => return Err(AMBIGUOUS),
            b"q" => {
                if self.saves.len() >= 64 {
                    return Err(AMBIGUOUS);
                }
                self.saves.push((self.leading, self.size, self.spacing));
                let _ = page_clip(rest, area);
            }
            b"Q" => (self.leading, self.size, self.spacing) = self.saves.pop().ok_or(AMBIGUOUS)?,
            b"/Artifact" => {
                if token(rest) != Some(b"BMC") {
                    return Err(AMBIGUOUS);
                }
                self.marked += 1;
            }
            b"/Span" => {
                if token(rest) != Some(b"<<")
                    || token(rest) != Some(b"/MCID")
                    || token(rest).and_then(number).is_none()
                    || token(rest) != Some(b">>")
                    || token(rest) != Some(b"BDC")
                {
                    return Err(AMBIGUOUS);
                }
                self.marked += 1;
            }
            b"EMC" => self.marked = self.marked.checked_sub(1).ok_or(AMBIGUOUS)?,
            // Clipping paths, paint, external graphics and arbitrary marked
            // content can hide text, including text in an earlier stream.
            b"gs" | b"W" | b"W*" | b"Do" | b"BI" | b"sh" | b"BDC" | b"BMC" | b"f" | b"F"
            | b"f*" | b"B" | b"B*" | b"b" | b"b*" | b"S" | b"s" | b"k" | b"cs" | b"sc" | b"scn"
            | b"/OC" | b"/ActualText" => return Err(AMBIGUOUS),
            _ => {}
        }
        Ok(())
    }
}
