//! A small allowlist for document structure and full-page office clipping.
//! Any uncertainty invalidates the whole extraction, including prior streams.
use super::{number, token, PdfStop, Value, AMBIGUOUS};

fn decimal(value: &[u8]) -> Option<f64> {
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
    transformed: bool,
}

impl Visibility {
    pub(super) fn complete(&self) -> bool {
        self.marked == 0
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
        match op {
            b"Tr" | b"g" if zeros < 1 => return Err(AMBIGUOUS),
            b"rg" if zeros < 3 => return Err(AMBIGUOUS),
            b"cm" => self.transformed = true,
            b"q" if !self.transformed => {
                let _ = page_clip(rest, area);
            }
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
