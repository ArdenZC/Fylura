//! RTF is tokenized as bytes. Code-page escapes belong to the current group.
//! Objects, non-raster pictures, field instructions, hidden text and destinations marked
//! ignorable are never materialized. Unicode fallback bytes are counted as RTF
//! characters rather than raw source bytes.
use super::*;
use encoding_rs::{Encoding, WINDOWS_1252};

#[derive(Clone, Copy)]
struct State {
    skip: bool,
    hidden: bool,
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    size: i32,
    align: &'static str,
    uc: usize,
    encoding: &'static Encoding,
}
impl Default for State {
    fn default() -> Self {
        Self {
            skip: false,
            hidden: false,
            bold: false,
            italic: false,
            underline: false,
            strike: false,
            size: 24,
            align: "left",
            uc: 1,
            encoding: WINDOWS_1252,
        }
    }
}
#[derive(Default)]
struct Body {
    raw: Vec<u8>,
    utf16: Vec<u16>,
    runs: Vec<Node>,
    paragraphs: Vec<Node>,
    plain: String,
    breaks: bool,
    count: usize,
    partial: bool,
}
impl Body {
    fn flush(&mut self, s: State) {
        if s.skip || s.hidden {
            self.utf16.clear();
            self.raw.clear();
            return;
        }
        if self.raw.is_empty() && self.utf16.is_empty() {
            return;
        }
        let mut value = String::from_utf16_lossy(&self.utf16);
        let (decoded, _, bad) = s.encoding.decode(&self.raw);
        self.partial |= bad;
        value.push_str(&decoded);
        value.retain(|c| !c.is_control() || c == '\t');
        self.raw.clear();
        self.utf16.clear();
        if value.is_empty() {
            return;
        }
        let mut props = vec![n("sz").prop("val", s.size)];
        for (flag, key) in [
            (s.bold, "b"),
            (s.italic, "i"),
            (s.underline, "u"),
            (s.strike, "strike"),
        ] {
            if flag {
                props.push(n(key));
            }
        }
        self.plain.push_str(&value);
        self.runs
            .push(n("r").kids(vec![n("rPr").kids(props), text(&value)]));
        self.count += 1;
    }
    fn paragraph(&mut self, s: State) {
        self.flush(s);
        let mut props = vec![n("jc").prop("val", s.align)];
        if std::mem::take(&mut self.breaks) {
            props.push(n("pageBreakBefore"));
        }
        let mut children = vec![n("pPr").kids(props)];
        children.append(&mut self.runs);
        self.paragraphs.push(n("p").kids(children));
        self.plain.push('\n');
        self.count += 1;
    }
}

// Only the pict group's own bytes count. Nested destinations can contain
// arbitrary IDs, metadata or alternate object data and are never decoded.
#[derive(Default)]
struct Picture {
    depth: usize,
    bytes: Vec<u8>,
    hi: Option<u8>,
    kind: Option<&'static [u8]>,
    width: Option<i32>,
    height: Option<i32>,
    scale_x: Option<i32>,
    scale_y: Option<i32>,
    invalid: bool,
}
impl Picture {
    fn control(&mut self, key: &str, arg: Option<i32>) {
        match key {
            "pngblip" => self.kind = Some(b"\x89PNG\r\n\x1a\n"),
            "jpegblip" => self.kind = Some(b"\xff\xd8\xff"),
            "picwgoal" => self.width = arg,
            "pichgoal" => self.height = arg,
            "picscalex" => self.scale_x = arg,
            "picscaley" => self.scale_y = arg,
            _ => {}
        }
    }
    fn hex(&mut self, b: u8) {
        if b.is_ascii_whitespace() {
            return;
        }
        if let Some(v) = (b as char).to_digit(16) {
            if let Some(hi) = self.hi.take() {
                self.bytes.push(hi * 16 + v as u8)
            } else {
                self.hi = Some(v as u8)
            }
        } else {
            self.invalid = true
        }
    }
    fn into_run(self, publish: &mut Publish<'_>) -> Option<Node> {
        if self.invalid || self.hi.is_some() || !self.bytes.starts_with(self.kind?) {
            return None;
        }
        let dim = |units: Option<i32>, scale: Option<i32>| {
            (i64::from(units.unwrap_or(2880).clamp(1, 48000))
                * 635
                * i64::from(scale.unwrap_or(100).clamp(1, 1000))
                / 100)
                .clamp(9525, 50000000)
        };
        Some(inline_picture(
            dim(self.width, self.scale_x),
            dim(self.height, self.scale_y),
            publish(&self.bytes)?,
        ))
    }
}

pub(crate) fn rtf(
    data: &[u8],
    active: &dyn Fn() -> bool,
    publish: &mut Publish<'_>,
) -> Option<Output> {
    if !data.starts_with(br"{\rtf") || data.len() > RTF_BYTES as usize {
        return None;
    }
    let mut s = State::default();
    let mut stack = Vec::new();
    let mut body = Body::default();
    let mut picture: Option<Picture> = None;
    let mut pictures = 0;
    let (mut pos, mut skip) = (0, 0);
    while pos < data.len() {
        if body.count >= MAX_NODES / 3 || body.plain.len() >= MAX_TEXT {
            body.partial = true;
            break;
        }
        if pos % 4096 == 0 && !active() {
            return None;
        }
        let byte = data[pos];
        pos += 1;
        match byte {
            b'{' => {
                body.flush(s);
                if stack.len() >= 64 {
                    return None;
                }
                stack.push(s);
                skip = 0;
            }
            b'}' => {
                body.flush(s);
                if picture.as_ref().is_some_and(|p| p.depth == stack.len()) {
                    if let Some(run) = picture.take()?.into_run(publish) {
                        body.runs.push(run);
                        body.count += 1;
                    } else {
                        body.partial = true;
                    }
                }
                s = stack.pop()?;
                skip = 0;
                if stack.is_empty() {
                    break;
                }
            }
            b'\n' | b'\r' => {}
            b'\\' => {
                let next = *data.get(pos)?;
                if !next.is_ascii_alphabetic() {
                    pos += 1;
                    if next == b'*' {
                        body.flush(s);
                        s.skip = true;
                        continue;
                    }
                    let val = match next {
                        b'\'' => {
                            let v = u8::from_str_radix(
                                std::str::from_utf8(data.get(pos..pos + 2)?).ok()?,
                                16,
                            )
                            .ok()?;
                            pos += 2;
                            v
                        }
                        b'\\' | b'{' | b'}' => next,
                        b'~' => b' ',
                        b'_' => b'-',
                        _ => continue,
                    };
                    if skip > 0 {
                        skip -= 1;
                    } else if !s.skip && !s.hidden {
                        body.raw.push(val);
                    }
                    continue;
                }
                let start = pos;
                while data.get(pos).is_some_and(u8::is_ascii_alphabetic) {
                    pos += 1;
                }
                let key = std::str::from_utf8(&data[start..pos]).ok()?;
                let start = pos;
                if data.get(pos) == Some(&b'-') {
                    pos += 1;
                }
                while data.get(pos).is_some_and(u8::is_ascii_digit) {
                    pos += 1;
                }
                let arg = if pos > start {
                    Some(
                        std::str::from_utf8(&data[start..pos])
                            .ok()?
                            .parse::<i32>()
                            .ok()?,
                    )
                } else {
                    None
                };
                if data.get(pos) == Some(&b' ') {
                    pos += 1;
                }
                if key == "bin" {
                    let end = pos.checked_add(usize::try_from(arg?).ok()?)?;
                    let bytes = data.get(pos..end)?;
                    if let Some(pic) = picture.as_mut().filter(|p| p.depth == stack.len()) {
                        pic.bytes.extend_from_slice(bytes);
                    }
                    pos = end;
                    continue;
                }
                if let Some(pic) = picture.as_mut().filter(|p| p.depth == stack.len()) {
                    pic.control(key, arg);
                }
                if s.skip {
                    continue;
                }
                if key == "u" {
                    if !body.raw.is_empty() {
                        body.flush(s);
                    }
                    if !s.hidden {
                        body.utf16.push(arg? as u16);
                    }
                    skip = s.uc;
                    continue;
                }
                body.flush(s);
                let on = arg != Some(0);
                match key {
                    "fonttbl" | "colortbl" | "stylesheet" | "filetbl" | "info" | "generator"
                    | "listtable" | "listoverridetable" | "xmlnstbl" | "revtbl" | "rsidtbl"
                    | "fldinst" | "datastore" | "themedata" | "annotation" | "footnote"
                    | "header" | "headerl" | "headerr" | "headerf" | "footer" | "footerl"
                    | "footerr" | "footerf" | "shp" | "shpinst" | "nonshppict" | "objdata"
                    | "datafield" | "deleted" => s.skip = true,
                    "pict" if !s.hidden && pictures < 48 => {
                        s.skip = true;
                        pictures += 1;
                        picture = Some(Picture {
                            depth: stack.len(),
                            ..Default::default()
                        });
                    }
                    "object" | "pict" => {
                        s.skip = true;
                        body.partial = true;
                    }
                    "v" => s.hidden = on,
                    "ansicpg" => {
                        let code = arg?;
                        s.encoding = match code {
                            936 => encoding_rs::GBK,
                            950 => encoding_rs::BIG5,
                            932 => encoding_rs::SHIFT_JIS,
                            949 => encoding_rs::EUC_KR,
                            65001 => encoding_rs::UTF_8,
                            _ => Encoding::for_label(format!("windows-{code}").as_bytes())
                                .unwrap_or(WINDOWS_1252),
                        }
                    }
                    "uc" => s.uc = arg?.clamp(0, 16) as usize,
                    "b" => s.bold = on,
                    "i" => s.italic = on,
                    "strike" => s.strike = on,
                    "ul" => s.underline = on,
                    "ulnone" => s.underline = false,
                    "fs" => s.size = arg?.clamp(8, 288),
                    "qc" => s.align = "center",
                    "qr" => s.align = "right",
                    "qj" => s.align = "both",
                    "ql" | "pard" => s.align = "left",
                    "plain" => {
                        s = State {
                            encoding: s.encoding,
                            align: s.align,
                            uc: s.uc,
                            ..State::default()
                        }
                    }
                    _ if s.hidden => {}
                    "par" | "line" | "row" => body.paragraph(s),
                    "page" => {
                        if !body.runs.is_empty() {
                            body.paragraph(s);
                        }
                        body.breaks = true;
                    }
                    "tab" | "cell" => body.raw.push(b'\t'),
                    "emdash" | "endash" | "bullet" | "lquote" | "rquote" | "ldblquote"
                    | "rdblquote" => {
                        body.utf16.push(match key {
                            "emdash" => 0x2014,
                            "endash" => 0x2013,
                            "bullet" => 0x2022,
                            "lquote" => 0x2018,
                            "rquote" => 0x2019,
                            "ldblquote" => 0x201c,
                            _ => 0x201d,
                        });
                    }
                    _ => {}
                }
            }
            _ if picture.as_ref().is_some_and(|p| p.depth == stack.len()) => {
                picture.as_mut()?.hex(byte)
            }
            _ if skip > 0 => skip -= 1,
            _ if !s.skip && !s.hidden => body.raw.push(byte),
            _ => {}
        }
    }
    if !active() {
        return None;
    }
    if !stack.is_empty() {
        body.partial = true;
    }
    body.flush(s);
    if !body.runs.is_empty() {
        body.paragraph(s);
    }
    finish(
        body.plain,
        OfficeLayout {
            pages: vec![n("").kids(body.paragraphs)],
            ..Default::default()
        },
        body.partial,
    )
}

#[test]
fn rich_text_codepages_groups_and_private_destinations() {
    let data=br"{\rtf1\ansi\ansicpg936\uc1{\b Title}\par \'d6\'d0\'ce\'c4 \u-10179?\u-8704?{\*\x unknown}{\v secret}{\object\objdata private}{\field{\*\fldinst HYPERLINK bad}{\fldrslt Visible}}}";
    let (body, partial, layout) = rtf(data, &|| true, &mut |_| panic!()).unwrap();
    assert!(partial && layout.is_some());
    assert_eq!(body.trim(), "Title\n中文 😀Visible");
    assert!(rtf(br"{\rtf1\bin500 xx}", &|| true, &mut |_| panic!()).is_none());
}

#[test]
fn rich_text_only_publishes_visible_inline_raster_bytes() {
    let data=br"{\rtf1 Text{\pict{\*\picprop abc}\pngblip\picwgoal2400\picscalex120 89504e470d0a1a0a01}{\object{\pict\pngblip 89504e470d0a1a0a02}}{\v{\pict\pngblip 89504e470d0a1a0a03}}{\pict\jpegblip 0000}}";
    let mut calls = 0;
    let (body, partial, layout) = rtf(data, &|| true, &mut |bytes| {
        calls += 1;
        assert_eq!(bytes, b"\x89PNG\r\n\x1a\n\x01");
        Some(("token".into(), "image/png".into()))
    })
    .unwrap();
    assert_eq!(calls, 1);
    assert!(partial && body.trim() == "Text");
    let run = &layout.unwrap().pages[0].c[0].c[2].c[0];
    assert_eq!(run.k, "inline");
    assert_eq!(run.c[0].a["cx"], "1828800");
}
