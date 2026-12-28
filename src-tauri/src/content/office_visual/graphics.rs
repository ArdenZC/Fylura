//! Project internal Office graphics to plain data. Never run a chart formula,
//! load an embedded workbook, or pass package locations to the renderer.
use super::*;

mod charts;
mod diagrams;
#[cfg(test)]
mod tests;
pub(super) use charts::{ChartSources, SheetValues};

pub(super) fn private_kind(story: Option<&str>, k: &str) -> bool {
    match story {
        Some("workbook") => matches!(k, "sheets" | "sheet" | "definedNames" | "definedName"),
        Some("chartSpace") => matches!(
            k,
            "chartData"
                | "data"
                | "numDim"
                | "strDim"
                | "lvl"
                | "txData"
                | "plotAreaRegion"
                | "series"
                | "dataId"
                | "dataLabels"
                | "visibility"
                | "binning"
                | "title"
                | "tx"
                | "txPr"
                | "plotArea"
                | "legend"
                | "legendPos"
                | "view3D"
                | "rotX"
                | "rotY"
                | "depthPercent"
                | "hPercent"
                | "perspective"
                | "rAngAx"
                | "gapDepth"
                | "wireframe"
                | "explosion"
                | "bar3DChart"
                | "line3DChart"
                | "area3DChart"
                | "pie3DChart"
                | "surface3DChart"
                | "surfaceChart"
                | "barChart"
                | "lineChart"
                | "areaChart"
                | "pieChart"
                | "doughnutChart"
                | "scatterChart"
                | "bubbleChart"
                | "bubbleSize"
                | "bubbleScale"
                | "showBubbleSize"
                | "scatterStyle"
                | "radarChart"
                | "radarStyle"
                | "barDir"
                | "grouping"
                | "holeSize"
                | "ser"
                | "idx"
                | "dPt"
                | "dLbls"
                | "showVal"
                | "showPercent"
                | "showCatName"
                | "cat"
                | "val"
                | "xVal"
                | "yVal"
                | "numRef"
                | "strRef"
                | "numCache"
                | "strCache"
                | "numLit"
                | "strLit"
                | "f"
                | "v"
                | "formatCode"
                | "axId"
                | "axPos"
                | "valAx"
                | "catAx"
                | "scaling"
                | "majorUnit"
                | "min"
                | "max"
                | "ptCount"
                | "orientation"
                | "marker"
                | "symbol"
                | "size"
                | "overlap"
                | "crossBetween"
                | "smooth"
                | "dispBlanksAs"
                | "gapWidth"
                | "firstSliceAng"
        ),
        Some("dataModel") => matches!(
            k,
            "dataModelExt" | "ptLst" | "cxnLst" | "cxn" | "prSet" | "hierBranch" | "dir"
        ),
        Some("colorsDef") => matches!(k, "colorsDef" | "styleLbl" | "fillClrLst"),
        Some("layoutDef") => matches!(
            k,
            "layoutDef"
                | "layoutNode"
                | "constr"
                | "alg"
                | "param"
                | "forEach"
                | "shape"
                | "choose"
                | "if"
                | "else"
                | "sampData"
                | "styleData"
                | "clrData"
        ),
        _ => false,
    }
}
pub(super) fn private_attr(story: Option<&str>, k: &str, key: &str) -> bool {
    matches!((k, key), ("relIds", "dm" | "lo" | "cs"))
        || match story {
            Some("workbook") => matches!(
                (k, key),
                ("sheet", "name") | ("definedName", "name" | "localSheetId")
            ),
            Some("chartSpace") => {
                matches!((k, key), ("series", "layoutId") | ("visibility", "value"))
            }
            Some("dataModel") => matches!(
                key,
                "modelId"
                    | "presAssocID"
                    | "presStyleLbl"
                    | "presStyleIdx"
                    | "presStyleCnt"
                    | "srcId"
                    | "destId"
                    | "srcOrd"
                    | "destOrd"
                    | "relId"
                    | "phldr"
                    | "loTypeId"
                    | "csTypeId"
            ),
            Some("colorsDef") => matches!(key, "name" | "uniqueId" | "meth"),
            Some("layoutDef") => {
                matches!(
                    key,
                    "uniqueId" | "forName" | "ptType" | "axis" | "arg" | "op" | "func"
                )
            }
            Some("drawing") => k == "sp" && key == "modelId",
            _ => false,
        }
}

impl Node {
    fn part(&self, k: &str) -> Option<&Node> {
        self.c.iter().find(|n| n.k == k)
    }
    fn attr(&self, key: &str) -> Option<&str> {
        self.a.get(key).map(String::as_str)
    }
    fn value(&self, k: &str) -> Option<&str> {
        self.part(k)?.attr("val")
    }
    fn put(&mut self, key: &str, v: Option<&str>) {
        if let Some(value) = v.filter(|s| !s.is_empty() && s.len() <= 256) {
            self.a.insert(key.to_owned(), value.to_owned());
        }
    }
    fn make(k: &str) -> Self {
        Self {
            k: k.into(),
            ..Default::default()
        }
    }
    fn label(t: &str) -> Self {
        Self {
            t: t.chars().take(160).collect(),
            ..Self::make("t")
        }
    }
}

fn internal<'a>(links: &'a Links, id: &str, role: &str, prefix: &str) -> Option<&'a str> {
    let (ty, path) = links.get(id)?;
    let num = path.strip_prefix(prefix)?.strip_suffix(".xml")?;
    (ty == role && !num.is_empty() && num.bytes().all(|b| b.is_ascii_digit())).then_some(path)
}
impl Parts<'_, '_> {
    fn graph_part(&mut self, path: &str, root: &str) -> Option<Node> {
        let xml = (self.read)(path)?;
        parse_nodes(&xml, false, false, self.active, Some(root)).ok()
    }
    pub(super) fn attach_graphic(
        &mut self,
        n: &mut Node,
        links: &Links,
        root: &str,
        on_page: bool,
    ) {
        self.graphics += 1;
        let is_chart = n.k == "chart";
        let output = if self.graphics > 20 || !(self.active)() {
            None
        } else if is_chart && ((root == "xl" && !on_page) || (root == "ppt" && on_page)) {
            n.attr("id").and_then(|id| {
                if root == "xl" {
                    if let Some(path) = internal(links, id, "chartEx", "xl/charts/chartEx") {
                        let raw = self.graph_part(path, "chartSpace")?;
                        return charts::extended(&raw, &self.sheet_values, &self.chart_sources);
                    }
                }
                let path = internal(links, id, "chart", &format!("{root}/charts/chart"))?;
                let raw = self.graph_part(path, "chartSpace")?;
                charts::project(
                    raw.part("chart")?,
                    &self.sheet_values,
                    &self.chart_sources,
                    &mut self.incomplete,
                )
            })
        } else if !is_chart && root == "ppt" && on_page {
            n.attr("dm")
                .and_then(|id| internal(links, id, "diagramData", "ppt/diagrams/data"))
                .and_then(|path| diagrams::project(self, links, path, n.attr("lo"), n.attr("cs")))
        } else {
            None
        };
        *n = output.unwrap_or_else(|| {
            self.incomplete = true;
            Node::make(if is_chart { "chart" } else { "diagram" })
        });
    }
}
