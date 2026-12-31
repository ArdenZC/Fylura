//! Map a bounded subset of BIFF and ODF cell styles into the sheet reader.
//! Values have already been formatted, so never attach a second number format.
use super::*;

#[derive(Default)]
pub(super) struct Formats {
    fonts: Vec<Node>,
    fills: Vec<Node>,
    xfs: Vec<Node>,
}

impl Formats {
    pub(super) fn add(&mut self, font: Node, color: Option<Node>, alignment: Node) -> usize {
        if self.xfs.is_empty() {
            self.fonts.push(n("font"));
            self.fills.push(n("fill"));
            self.xfs.push(n("xf"));
        }
        let id = self.xfs.len();
        if id > 512 {
            return 0;
        }
        let mut fill = n("fill");
        if let Some(fg) = color {
            fill.c
                .push(n("patternFill").prop("patternType", "solid").kids(vec![fg]));
        }
        self.fonts.push(font);
        self.fills.push(fill);
        self.xfs.push(
            n("xf")
                .prop("fontId", id)
                .prop("fillId", id)
                .kids(vec![alignment]),
        );
        id
    }
    pub(super) fn layout(self) -> Vec<Node> {
        if self.xfs.is_empty() {
            return vec![];
        }
        vec![
            n("fonts").kids(self.fonts),
            n("fills").kids(self.fills),
            n("cellXfs").kids(self.xfs),
        ]
    }
}

pub(super) fn cell(row: &mut Node, col: usize, y: usize, id: usize) {
    if id > 0 && col < 52 && y < 1000 {
        row.c.push(n("c").prop("r", point(col, y)).prop("s", id));
    }
}

pub(super) fn odf(st: X<'_>, formats: &mut Formats) -> usize {
    let mut font = n("font");
    let mut fill = None;
    let mut align = n("alignment");
    for prop in st.children().filter(|e| e.is_element()).take(16) {
        let rgb = |attr_name| {
            attr(prop, attr_name)?
                .strip_prefix('#')
                .filter(|v| v.len() == 6 && v.bytes().all(|b| b.is_ascii_hexdigit()))
        };
        if let Some(c) = rgb("background-color") {
            fill = Some(n("fgColor").prop("rgb", c));
        }
        if let Some(c) = rgb("color") {
            font.c.push(n("color").prop("rgb", c));
        }
        if let Some(sz) = attr(prop, "font-size")
            .and_then(|v| v.strip_suffix("pt"))
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|x| x.is_finite())
        {
            font.c.push(n("sz").prop("val", sz.clamp(6., 72.)));
        }
        if attr(prop, "font-weight") == Some("bold") {
            font.c.push(n("b"));
        }
        if attr(prop, "font-style") == Some("italic") {
            font.c.push(n("i"));
        }
        if attr(prop, "wrap-option") == Some("wrap") {
            align = align.prop("wrapText", "1");
        }
        if let Some(h) = attr(prop, "text-align") {
            align = align.prop(
                "horizontal",
                match h {
                    "end" => "right",
                    "start" => "left",
                    a => a,
                },
            );
        }
        if let Some(v) = attr(prop, "vertical-align") {
            align = align.prop("vertical", if v == "middle" { "center" } else { v });
        }
    }
    if font.c.is_empty() && fill.is_none() && align.a.is_empty() {
        0
    } else {
        formats.add(font, fill, align)
    }
}

// BIFF8 reserves font index 4. A PALETTE entry is RGB plus a reserved byte,
// with entry zero mapped to the workbook's first custom colour (index 8).
#[derive(Default)]
pub(super) struct Biff<'a> {
    palette: &'a [u8],
    fonts: Vec<&'a [u8]>,
    xfs: Vec<&'a [u8]>,
}
impl<'a> Biff<'a> {
    pub(super) fn record(&mut self, kind: u16, data: &'a [u8]) {
        match kind {
            0x92 if data.len() >= 2 => self.palette = &data[2..],
            0x31 if self.fonts.len() < 512 => self.fonts.push(data),
            0xe0 if self.xfs.len() < 512 => self.xfs.push(data),
            _ => {}
        }
    }
    fn color(&self, key: &str, index: usize) -> Option<Node> {
        if index > 63 {
            return None;
        }
        let mut color = n(key);
        if let Some(rgb) = index
            .checked_sub(8)
            .and_then(|i| self.palette.get(i * 4..i * 4 + 3))
        {
            color = color.prop("rgb", format!("{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2]));
        } else {
            color = color.prop("indexed", index);
        }
        Some(color)
    }
    pub(super) fn formats(&self) -> (Vec<usize>, Vec<Node>) {
        let mut formats = Formats::default();
        let ids = self
            .xfs
            .iter()
            .map(|v| {
                if v.len() != 20 {
                    return 0;
                }
                let index = u16::from_le_bytes([v[0], v[1]]) as usize;
                let mut font = n("font");
                if let Some(f) = self
                    .fonts
                    .get(index - usize::from(index > 4))
                    .filter(|f| index != 4 && f.len() >= 11)
                {
                    let height = u16::from_le_bytes([f[0], f[1]]);
                    font.c.push(n("sz").prop("val", f64::from(height) / 20.));
                    if u16::from_le_bytes([f[6], f[7]]) >= 600 {
                        font.c.push(n("b"));
                    }
                    if f[2] & 2 != 0 {
                        font.c.push(n("i"));
                    }
                    if f[10] != 0 {
                        font.c.push(n("u"));
                    }
                    if let Some(ink) =
                        self.color("color", u16::from_le_bytes([f[4], f[5]]) as usize)
                    {
                        font.c.push(ink);
                    }
                }
                let fill = if v[17] >> 2 == 1 {
                    self.color("fgColor", (v[18] & 0x7f) as usize)
                } else {
                    None
                };
                let mut alignment = n("alignment");
                if let Some(a) = ["general", "left", "center", "right"].get((v[6] & 7) as usize) {
                    alignment = alignment.prop("horizontal", a);
                }
                if v[6] & 8 != 0 {
                    alignment = alignment.prop("wrapText", "1");
                }
                alignment = alignment.prop(
                    "vertical",
                    match (v[6] >> 4) & 7 {
                        0 => "top",
                        1 => "center",
                        _ => "bottom",
                    },
                );
                formats.add(font, fill, alignment)
            })
            .collect();
        (ids, formats.layout())
    }
}

#[test]
fn biff_style_uses_the_workbook_palette_and_reserved_font_index() {
    let mut biff = Biff::default();
    let mut font = [0u8; 16];
    font[0..2].copy_from_slice(&320u16.to_le_bytes());
    font[6..8].copy_from_slice(&700u16.to_le_bytes());
    for _ in 0..4 {
        biff.record(0x31, &[0; 16]);
    }
    biff.record(0x31, &font);
    biff.record(0x92, &[1, 0, 0xdc, 0xeb, 0xf2, 0]);
    let mut xf = [0u8; 20];
    xf[0] = 5;
    xf[6] = 2;
    xf[17] = 4;
    xf[18] = 8;
    biff.record(0xe0, &xf);
    let (ids, styles) = biff.formats();
    assert_eq!(ids, [1]);
    assert_eq!(styles[0].c[1].c[0].a["val"], "16");
    assert_eq!(styles[0].c[1].c[1].k, "b");
    assert_eq!(styles[1].c[1].c[0].c[0].a["rgb"], "DCEBF2");
    assert_eq!(styles[2].c[1].c[0].a["horizontal"], "center");
}
