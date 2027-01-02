//! Bounded horizontal glyph advances, in font design units. Unsupported
//! vertical writing or ambiguous metrics invalidate the extraction.
use super::{number, visibility::decimal, Graph, PdfStop, Value, AMBIGUOUS};
use std::collections::HashMap;

pub(super) struct Metrics {
    widths: HashMap<usize, f64>,
    fallback: f64,
    pub(super) composite: bool,
}

impl Metrics {
    pub(super) fn width(&self, code: usize) -> Result<f64, PdfStop> {
        if let Some(width) = self.widths.get(&code) {
            return Ok(*width);
        }
        if self.composite {
            return Ok(self.fallback);
        }
        // Supported standard Type1 fonts have no embedded width table.
        let width = match self.fallback as u16 {
            600 => 600,
            556 => *HELVETICA
                .get(code.checked_sub(32).ok_or(AMBIGUOUS)?)
                .ok_or(AMBIGUOUS)?,
            _ => return Err(AMBIGUOUS),
        };
        Ok(width.into())
    }
}

// Printable ASCII horizontal advances in the standard Helvetica font.
const HELVETICA: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556,
    556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667, 667, 722, 722, 667,
    611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667,
    667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500,
    222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
];

fn code(value: &Value<'_>) -> Result<usize, PdfStop> {
    let Value::Atom(token) = value else {
        return Err(AMBIGUOUS);
    };
    number(token).filter(|n| *n <= 65535).ok_or(AMBIGUOUS)
}

fn width(value: &Value<'_>) -> Result<f64, PdfStop> {
    let Value::Atom(token) = value else {
        return Err(AMBIGUOUS);
    };
    decimal(token).filter(|n| *n >= 0.).ok_or(AMBIGUOUS)
}

impl Graph<'_> {
    pub(super) fn metrics(&self, font: &Value<'_>, budget: &mut usize) -> Result<Metrics, PdfStop> {
        let mut metrics = Metrics {
            widths: HashMap::new(),
            fallback: 1000.,
            composite: false,
        };
        let mut insert = |index, value| {
            *budget = budget.checked_sub(1).ok_or(AMBIGUOUS)?;
            if index > 65535 || metrics.widths.insert(index, width(value)?).is_some() {
                return Err(AMBIGUOUS);
            }
            Ok(())
        };
        if let Some(value) = font.field(b"/DescendantFonts") {
            metrics.composite = true;
            if !matches!(font.field(b"/Encoding"), Some(Value::Atom(b"/Identity-H"))) {
                return Err(AMBIGUOUS);
            }
            let Value::Array(list) = self.resolve(value)? else {
                return Err(AMBIGUOUS);
            };
            let [descendant] = list.as_slice() else {
                return Err(AMBIGUOUS);
            };
            let descendant = self.resolve(descendant)?;
            if let Some(value) = descendant.field(b"/DW") {
                metrics.fallback = width(self.resolve(value)?)?;
            }
            if let Some(value) = descendant.field(b"/W") {
                let Value::Array(list) = self.resolve(value)? else {
                    return Err(AMBIGUOUS);
                };
                let mut tokens = list.iter();
                while let Some(first) = tokens.next() {
                    let start = code(first)?;
                    let next = self.resolve(tokens.next().ok_or(AMBIGUOUS)?)?;
                    if let Value::Array(widths) = next {
                        for (i, w) in widths.iter().enumerate() {
                            insert(start + i, w)?;
                        }
                    } else {
                        let end = code(next)?;
                        if end < start {
                            return Err(AMBIGUOUS);
                        }
                        let value = tokens.next().ok_or(AMBIGUOUS)?;
                        for i in start..=end {
                            insert(i, value)?;
                        }
                    }
                }
            }
        } else if let Some(value) = font.field(b"/Widths") {
            let first = code(font.field(b"/FirstChar").ok_or(AMBIGUOUS)?)?;
            let Value::Array(widths) = self.resolve(value)? else {
                return Err(AMBIGUOUS);
            };
            for (i, w) in widths.iter().enumerate() {
                insert(first + i, w)?;
            }
        } else if matches!(
            font.field(b"/Encoding"),
            None | Some(Value::Atom(b"/WinAnsiEncoding"))
        ) {
            // A Differences dictionary can remap an ASCII code to a much
            // wider glyph. Only use built-in widths for known encodings.
            metrics.fallback = match font.field(b"/BaseFont") {
                Some(Value::Atom(b"/Helvetica")) => 556.,
                Some(Value::Atom(b"/Courier")) => 600.,
                _ => 0.,
            };
        } else {
            metrics.fallback = 0.;
        }
        Ok(metrics)
    }
}
