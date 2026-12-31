//! Private workbook references and ChartEx clustered columns. Only direct,
//! already projected visible cells or the chart's own saved points are used.
use super::*;

#[derive(Default)]
pub(in crate::content::office_visual) struct ChartSources {
    hidden: HashSet<String>,
    aliases: HashMap<String, String>,
}

impl ChartSources {
    pub(in crate::content::office_visual) fn from_workbook(book: &Node) -> Self {
        let mut result = Self::default();
        if let Some(sheets) = book.part("sheets") {
            for sheet in &sheets.c {
                if sheet.k == "sheet"
                    && matches!(sheet.attr("state"), Some("hidden" | "veryHidden"))
                {
                    if let Some(name) = sheet.attr("name") {
                        result.hidden.insert(name.to_owned());
                    }
                }
            }
        }
        // Excel creates private aliases for ChartEx instead of writing the
        // visible range directly. Ignore user-defined, scoped or ambiguous names.
        let mut seen = HashSet::new();
        for names in book.c.iter().filter(|n| n.k == "definedNames") {
            for item in names.c.iter().filter(|n| n.k == "definedName") {
                let Some(key) = item.attr("name").filter(|s| s.starts_with("_xlchart.")) else {
                    continue;
                };
                if !seen.insert(key) {
                    result.aliases.remove(key);
                } else if seen.len() <= 256
                    && item.attr("localSheetId").is_none()
                    && item.c.is_empty()
                    && item.t.len() <= 256
                    && item.t.contains('!')
                {
                    result
                        .aliases
                        .insert(key.to_owned(), item.t.trim().to_owned());
                }
            }
        }
        result
    }

    pub(super) fn hidden_series(&self, plot: &Node) -> bool {
        plot.c.iter().filter(|n| n.k == "ser").all(|s| {
            let Some(values) = s.part("val").and_then(|v| v.part("numRef")) else {
                return false;
            };
            if values
                .part("numCache")
                .is_some_and(|c| c.part("pt").is_some())
            {
                return false;
            }
            let Some((name, range)) = values.part("f").and_then(|f| f.t.trim().rsplit_once('!'))
            else {
                return false;
            };
            let (a, b) = range.split_once(':').unwrap_or((range, range));
            self.hidden.contains(&sheet_name(name)) && cell(a).is_some() && cell(b).is_some()
        })
    }
}

fn dimension(n: &Node, sheet: &SheetValues, sources: &ChartSources) -> Option<Vec<Node>> {
    if let Some(level) = n.part("lvl") {
        if n.c.iter().filter(|v| v.k == "lvl").count() > 1 {
            return None;
        }
        let mut known = HashSet::new();
        let mut points = Vec::new();
        for pt in level.c.iter().filter(|p| p.k == "pt") {
            let idx = pt.attr("idx")?.parse::<usize>().ok()?;
            if idx >= POINTS || !known.insert(idx) || !pt.c.is_empty() {
                return None;
            }
            let mut point = Node::label(&pt.t);
            point.put("idx", Some(&idx.to_string()));
            points.push(point);
        }
        if !points.is_empty() {
            return Some(points);
        }
    }
    let f = n.part("f")?.t.trim();
    sheet.range(sources.aliases.get(f).map(String::as_str).unwrap_or(f))
}

pub(in crate::content::office_visual::graphics) fn extended(
    raw: &Node,
    sheet: &SheetValues,
    sources: &ChartSources,
) -> Option<Node> {
    let mut data = HashMap::new();
    for n in raw.part("chartData")?.c.iter().filter(|n| n.k == "data") {
        if data.len() >= 24 || data.insert(n.attr("id")?, n).is_some() {
            return None;
        }
    }
    let chart = raw.part("chart")?;
    let region = chart.part("plotArea")?.part("plotAreaRegion")?;
    let mut out = Node::make("chart");
    let label = |n: &Node| {
        n.part("tx")?
            .part("txData")?
            .part("v")
            .map(|v| Node::label(&v.t))
    };
    out.c.extend(chart.part("title").and_then(label));
    if let Some(legend) = chart.part("legend") {
        out.put("legend", legend.attr("pos"));
    }
    let mut plot = Node::make("plot");
    plot.put("type", Some("bar"));
    plot.put("dir", Some("col"));
    plot.put("grouping", Some("clustered"));
    let mut remaining = 4096usize;
    for src in region.c.iter().filter(|n| n.k == "series") {
        // A histogram with binning is not a column per source value.
        if src.attr("layoutId") != Some("clusteredColumn")
            || src.part("binning").is_some()
            || plot.c.len() >= 24
        {
            return None;
        }
        let dataset = data.get(src.value("dataId")?)?;
        let mut series = Node::make("series");
        series.c.extend(label(src));
        if let Some(fill) = fill(src) {
            series.c.push(fill);
        }
        if src
            .part("dataLabels")
            .and_then(|n| n.part("visibility"))
            .is_some_and(|n| matches!(n.attr("value"), Some("1" | "true")))
        {
            plot.put("labels", Some("showVal"));
        }
        for dim in &dataset.c {
            let name = match (dim.k.as_str(), dim.attr("type")) {
                ("numDim", Some("val")) => "values",
                ("strDim" | "numDim", Some("cat")) => "categories",
                _ => continue,
            };
            if series.part(name).is_some() {
                return None;
            }
            let mut group = Node::make(name);
            group.c = dimension(dim, sheet, sources)?;
            remaining = remaining.checked_sub(group.c.len())?;
            if name == "values" {
                group.c.retain(|n| numeric_point(&n.t));
            }
            series.c.push(group);
        }
        if series.part("values")?.c.is_empty() {
            return None;
        }
        plot.c.push(series);
    }
    plot.part("series")?;
    out.c.push(plot);
    Some(out)
}
