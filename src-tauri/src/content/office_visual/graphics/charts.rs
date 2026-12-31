use super::*;
use std::collections::HashSet;

mod extended;
pub(super) use extended::extended;
pub(in crate::content::office_visual) use extended::ChartSources;

const POINTS: usize = 512;
#[derive(Default)]
pub(in crate::content::office_visual) struct SheetValues {
    name: String,
    cells: HashMap<(usize, usize), String>,
}

// Only direct, one-dimensional references to visible cells on this sheet.
// Read values from the existing bounded preview, never evaluate expressions.
fn cell(reference: &str) -> Option<(usize, usize)> {
    let s = reference.strip_prefix('$').unwrap_or(reference);
    let split = s.find(|ch: char| !ch.is_ascii_uppercase())?;
    if !(1..=3).contains(&split) {
        return None;
    }
    let x = s[..split]
        .bytes()
        .fold(0, |v, b| v * 26 + usize::from(b - b'A' + 1));
    let row = s[split..].strip_prefix('$').unwrap_or(&s[split..]);
    if row.is_empty() || !row.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let y = row.parse::<usize>().ok()?;
    (x <= 16384 && (1..=1048576).contains(&y)).then_some((x, y))
}
fn sheet_name(name: &str) -> String {
    name.strip_prefix('\'')
        .and_then(|s| s.strip_suffix('\''))
        .unwrap_or(name)
        .replace("''", "'")
}

fn numeric_point(text: &str) -> bool {
    text.trim()
        .parse::<f64>()
        .is_ok_and(|v| v.is_finite() && v.abs() < 1e100)
}
impl SheetValues {
    pub(in crate::content::office_visual) fn new(text: &str, doc: &Node) -> Self {
        if !doc.c.iter().any(|n| n.k == "drawing") {
            return Self::default();
        }
        let mut lines = text.lines();
        let Some(name) = lines
            .next()
            .and_then(|s| s.strip_prefix('[')?.strip_suffix(']'))
        else {
            return Self::default();
        };
        let mut rows = HashSet::new();
        let mut columns = vec![false; 16385];
        let mut remaining = 32768usize;
        for n in &doc.c {
            if !matches!(n.attr("hidden"), Some("true" | "1" | "on"))
                && n.attr("width") != Some("0")
                && n.attr("ht") != Some("0")
            {
                continue;
            }
            let number = |key| {
                n.attr(key)
                    .and_then(|v| v.parse::<usize>().ok())
                    .unwrap_or(0)
            };
            if n.k == "row" {
                rows.insert(number("r"));
            }
            if n.k == "col" {
                let (first, last) = (number("min"), number("max"));
                if first > last || last > 16384 || last - first + 1 > remaining {
                    return Self::default();
                }
                remaining -= last - first + 1;
                columns[first..=last].fill(true);
            }
        }
        let mut cells = HashMap::new();
        for line in lines {
            let Some((id, value)) = line.split_once('\t') else {
                continue;
            };
            let Some((x, y)) = cell(id) else { continue };
            if !columns[x] && !rows.contains(&y) && cells.insert((x, y), value.to_owned()).is_some()
            {
                return Self::default();
            }
        }
        Self {
            name: name.into(),
            cells,
        }
    }
    fn range(&self, f: &str) -> Option<Vec<Node>> {
        let (name, range) = f.rsplit_once('!')?;
        let clean = sheet_name(name);
        if clean != self.name || name.contains(['[', ']']) || self.name.is_empty() {
            return None;
        }
        let (a, b) = range.split_once(':').unwrap_or((range, range));
        let (x, y) = cell(a)?;
        let (xx, yy) = cell(b)?;
        if xx < x || yy < y || (x != xx && y != yy) || (xx - x) + (yy - y) >= POINTS {
            return None;
        }
        let mut points = vec![];
        for i in 0..=(xx - x) + (yy - y) {
            if let Some(value) = self.cells.get(&(x + i.min(xx - x), y + i.min(yy - y))) {
                let mut p = Node::label(value);
                p.put("idx", Some(&i.to_string()));
                points.push(p);
            }
        }
        Some(points)
    }
}

fn cache(n: &Node, sheet: &SheetValues) -> Option<Vec<Node>> {
    let data = n.part("numRef").or_else(|| n.part("strRef")).unwrap_or(n);
    let source = data
        .c
        .iter()
        .find(|c| matches!(c.k.as_str(), "numCache" | "strCache" | "numLit" | "strLit"));
    if let Some(src) = source {
        let mut used = HashSet::new();
        let mut points = Vec::new();
        for pt in src.c.iter().filter(|n| n.k == "pt") {
            let i = pt.attr("idx")?.parse::<usize>().ok()?;
            if i >= POINTS || !used.insert(i) {
                return None;
            }
            let Some(val) = pt.part("v") else { continue };
            let mut point = Node::label(&val.t);
            point.put("idx", Some(&i.to_string()));
            points.push(point);
        }
        if !points.is_empty() {
            return Some(points);
        }
    }
    sheet.range(data.part("f")?.t.trim())
}
fn title(tx: &Node, sheet: &SheetValues) -> Option<Node> {
    if let Some(s) = tx.part("v") {
        return Some(Node::label(&s.t));
    }
    if let Some(v) = cache(tx, sheet).and_then(|v| v.into_iter().next()) {
        return Some(v);
    }
    let text: String =
        tx.c.iter()
            .filter(|n| n.k == "p")
            .flat_map(|p| &p.c)
            .filter_map(|r| r.part("t"))
            .map(|t| t.t.as_str())
            .collect();
    (!text.trim().is_empty()).then(|| Node::label(&text))
}
fn swatch(f: &Node) -> Option<Node> {
    let color = f.part("srgbClr").or_else(|| f.part("schemeClr"))?;
    let mut result = Node::make(&color.k);
    result.put("val", color.attr("val"));
    for k in ["lumMod", "lumOff", "shade", "tint", "alpha"] {
        if let Some(v) = color.value(k).and_then(|v| v.parse::<u32>().ok()) {
            let mut transform = Node::make(k);
            transform.put("val", Some(&v.min(100_000).to_string()));
            result.c.push(transform);
        }
    }
    Some(result)
}

// Copy just numeric offsets, the linear angle and local colour stops.
// In particular a shape's outline colour isn't its gradient fill.
fn gradient(pr: &Node) -> Option<Node> {
    let src = pr.part("gradFill")?;
    let mut out = Node::make("gradFill");
    for stop in src.c.iter().filter(|n| n.k == "gs").take(16) {
        let Some(color) = swatch(stop) else { continue };
        let mut gs = Node::make("gs");
        gs.put("pos", stop.attr("pos"));
        gs.c.push(color);
        out.c.push(gs);
    }
    if out.c.len() < 2 {
        return None;
    }
    let mut line = Node::make("lin");
    line.put("ang", src.part("lin")?.attr("ang"));
    out.c.push(line);
    Some(out)
}

fn fill(n: &Node) -> Option<Node> {
    let pr = n.part("spPr")?;
    let f = pr
        .part("solidFill")
        .or_else(|| pr.part("ln")?.part("solidFill"))?;
    let mut result = Node::make("solidFill");
    result.c.push(swatch(f)?);
    Some(result)
}

// Marker paint is independent of the line connecting the data points.
fn marker_paint(pr: &Node) -> Option<Node> {
    if pr.part("noFill").is_some() {
        return Some(Node::make("noFill"));
    }
    let mut paint = Node::make("solidFill");
    paint.c.push(swatch(pr.part("solidFill")?)?);
    Some(paint)
}

fn marker_style(pr: &Node) -> Option<Node> {
    let mut style = Node::make("spPr");
    style.c.extend(marker_paint(pr));
    if let Some(line) = pr.part("ln") {
        if let Some(paint) = marker_paint(line) {
            let mut edge = Node::make("ln");
            edge.put("w", line.attr("w"));
            edge.c.push(paint);
            style.c.push(edge);
        }
    }
    (!style.c.is_empty()).then_some(style)
}

// The size dimension follows the same cache, visibility and total point
// budget as X and Y. A missing size never moves the next point's index.
fn bubble_sizes(
    src: &Node,
    sheet: &SheetValues,
    remaining: &mut usize,
) -> Option<HashMap<String, String>> {
    let points = cache(src.part("bubbleSize")?, sheet)?;
    *remaining = remaining.checked_sub(points.len())?;
    let mut sizes = HashMap::new();
    for point in points {
        let size = point.t.trim();
        if size.parse::<f64>().is_ok_and(|n| n > 0.0 && n < 1e100) {
            sizes.insert(point.attr("idx")?.to_owned(), size.to_owned());
        }
    }
    (!sizes.is_empty()).then_some(sizes)
}

fn series(src: &Node, sheet: &SheetValues, remaining: &mut usize, bubble: bool) -> Option<Node> {
    let mut out = Node::make("series");
    out.put("idx", src.value("idx"));
    out.put("smooth", src.value("smooth"));
    out.put("explosion", src.value("explosion"));
    if let Some(label) = src.part("tx").and_then(|t| title(t, sheet)) {
        out.c.push(label)
    }
    if let Some(marker) = src.part("marker") {
        out.put("marker", marker.value("symbol"));
        out.put("sz", marker.value("size"));
        out.c.extend(marker.part("spPr").and_then(marker_style));
    }
    if let Some(line) = src.part("spPr").and_then(|pr| pr.part("ln")) {
        out.put("w", line.attr("w"));
        if line.part("noFill").is_some() {
            let mut stroke = Node::make("ln");
            stroke.c.push(Node::make("noFill"));
            out.c.push(stroke);
        }
    }
    out.c
        .extend(src.part("spPr").and_then(gradient).or_else(|| fill(src)));
    let sizes = if bubble {
        Some(bubble_sizes(src, sheet, remaining)?)
    } else {
        None
    };
    let mut colors = HashMap::new();
    let mut explosions = HashMap::new();
    for point in src.c.iter().filter(|n| n.k == "dPt") {
        if let (Some(i), Some(distance)) = (point.value("idx"), point.value("explosion")) {
            explosions.insert(i, distance);
        }
        if let (Some(i), Some(fill)) = (point.value("idx"), fill(point)) {
            colors.insert(i, fill);
        }
    }
    for (key, name) in [
        ("val", "values"),
        ("yVal", "values"),
        ("xVal", "coordinates"),
        ("cat", "categories"),
    ] {
        let Some(n) = src.part(key) else { continue };
        let mut group = Node::make(name);
        let Some(points) = cache(n, sheet) else {
            if key == "cat" {
                continue;
            }
            return None;
        };
        *remaining = remaining.checked_sub(points.len())?;
        for mut p in points {
            if key != "cat" && !numeric_point(&p.t) {
                continue;
            }
            if name == "values" {
                if let Some(sizes) = &sizes {
                    let Some(size) = sizes.get(p.attr("idx")?) else {
                        continue;
                    };
                    p.put("sz", Some(size));
                }
                p.put("explosion", explosions.remove(p.attr("idx")?));
                if let Some(color) = colors.remove(p.attr("idx")?) {
                    p.c.push(color)
                }
            }
            group.c.push(p);
        }
        if name == "values" {
            let fmt = n
                .part("numRef")
                .and_then(|n| n.part("numCache"))
                .or_else(|| n.part("numLit"))
                .and_then(|n| n.part("formatCode"));
            out.put("formatCode", fmt.map(|n| n.t.as_str()));
        }
        out.c.push(group);
    }
    (!out.part("values")?.c.is_empty()).then_some(out)
}
pub(super) fn project(
    chart: &Node,
    sheet: &SheetValues,
    sources: &ChartSources,
    incomplete: &mut bool,
) -> Option<Node> {
    let raw = chart.part("plotArea")?;
    let mut out = Node::make("chart");
    out.put("state", chart.value("dispBlanksAs"));
    if let Some(node) = chart
        .part("title")
        .and_then(|n| n.part("tx"))
        .and_then(|tx| title(tx, sheet))
    {
        out.c.push(node);
    }
    if let Some(legend) = chart.part("legend") {
        out.put("legend", Some(legend.value("legendPos").unwrap_or("r")));
    }
    if let Some(view) = chart.part("view3D") {
        for key in [
            "rotX",
            "rotY",
            "depthPercent",
            "hPercent",
            "perspective",
            "rAngAx",
        ] {
            out.put(key, view.value(key));
        }
    }
    let mut remaining = 4096;
    let mut series_count = 0;
    for n in &raw.c {
        if n.k == "valAx" || n.k == "catAx" {
            let mut axis = Node::make("axis");
            axis.put("id", n.value("axId"));
            axis.put("type", Some(&n.k));
            axis.put("pos", n.value("axPos"));
            axis.put("gap", n.value("majorUnit"));
            // Only explicit tick angles. Excel also writes -60000000 for
            // automatic layout, and the axis title has its own text style.
            if let Some(rot) = n
                .part("txPr")
                .and_then(|tx| tx.part("bodyPr"))
                .and_then(|body| body.attr("rot"))
                .and_then(|v| v.parse::<i32>().ok())
                .filter(|v| (-5_400_000..=5_400_000).contains(v))
            {
                axis.put("rot", Some(&rot.to_string()));
            }
            axis.put("anchor", n.value("crossBetween"));
            axis.put(
                "formatCode",
                n.part("numFmt").and_then(|c| c.attr("formatCode")),
            );
            if let Some(s) = n.part("scaling") {
                axis.put("min", s.value("min"));
                axis.put("max", s.value("max"));
                axis.put("dir", s.value("orientation"));
            }
            if let Some(label) = n
                .part("title")
                .and_then(|n| n.part("tx"))
                .and_then(|tx| title(tx, sheet))
            {
                axis.c.push(label)
            }
            out.c.push(axis);
            continue;
        }
        let Some(kind) = n.k.strip_suffix("Chart") else {
            continue;
        };
        let mut group = Node::make("plot");
        group.put("type", Some(kind));
        group.put(
            "dir",
            n.value("barDir")
                .or_else(|| n.value("scatterStyle"))
                .or_else(|| n.value("radarStyle")),
        );
        group.put("grouping", n.value("grouping"));
        group.put("gap", n.value("gapWidth"));
        group.put("overlap", n.value("overlap"));
        group.put("marker", n.value("marker"));
        group.put("gapDepth", n.value("gapDepth"));
        group.put("wireframe", n.value("wireframe"));
        group.put(
            "sz",
            n.value(if kind == "bubble" {
                "bubbleScale"
            } else {
                "holeSize"
            }),
        );
        group.put("rot", n.value("firstSliceAng"));
        let mut axes =
            n.c.iter()
                .filter(|c| c.k == "axId")
                .filter_map(|c| c.attr("val"));
        group.put("x", axes.next());
        group.put("id", axes.next());
        let label = n
            .part("dLbls")
            .or_else(|| n.part("ser")?.part("dLbls"))
            .and_then(|d| {
                ["showPercent", "showVal", "showCatName", "showBubbleSize"]
                    .into_iter()
                    .find(|k| matches!(d.value(k), Some("1" | "true")))
            });
        group.put("labels", label);
        for s in n.c.iter().filter(|c| c.k == "ser") {
            series_count += 1;
            if series_count > 24 {
                return None;
            }
            if let Some(data) = series(s, sheet, &mut remaining, kind == "bubble") {
                group.c.push(data);
            } else {
                *incomplete = true;
            }
        }
        if !group.c.is_empty() {
            out.c.push(group)
        }
    }
    // Uncached series on a hidden worksheet must not trigger any sheet read.
    // Preserve only public chart metadata, never the source name or its ranges.
    if out.part("plot").is_none() {
        let mut plots = raw.c.iter().filter(|n| n.k.ends_with("Chart"));
        let plot = plots.next()?;
        if plots.next().is_some() || series_count == 0 || !sources.hidden_series(plot) {
            return None;
        }
        let mut detail = Node::make("plot");
        detail.put("type", plot.k.strip_suffix("Chart"));
        detail.put("dir", plot.value("barDir"));
        detail.put("sz", Some(&series_count.to_string()));
        out.put("state", Some("hiddenSource"));
        out.c.push(detail);
    }
    Some(out)
}
