use super::*;

const SHEET: &str = r#"<worksheet><col min="3" max="3" hidden="1"/><row r="2" hidden="true"/><drawing r:id="d"/></worksheet>"#;
const ANCHOR: &str = r#"<xdr:wsDr><xdr:twoCellAnchor><xdr:graphicFrame><a:graphicData><c:chart r:id="c"/></a:graphicData></xdr:graphicFrame></xdr:twoCellAnchor></xdr:wsDr>"#;

fn sheet(rel: &str, chart: &str) -> OfficeLayout {
    workbook(rel, chart, None)
}

fn workbook(rel: &str, chart: &str, book: Option<&str>) -> OfficeLayout {
    Projection{data:None,publish:&mut |_|None}.collect("xlsx",
        &["xl/worksheets/sheet1.xml".into()], &[SHEET.as_bytes().to_vec()],
        "[地区 1]\nA1\t42\nA2\t67124\nA3\t18\nC1\t81239\n",
        |name|Some(match name{
            "xl/worksheets/_rels/sheet1.xml.rels"=>r#"<Relationships><Relationship Id="d" Type="o/drawing" Target="../drawings/drawing1.xml"/></Relationships>"#,
            "xl/drawings/drawing1.xml"=>ANCHOR,
            "xl/drawings/_rels/drawing1.xml.rels"=>rel,
            "xl/charts/chart1.xml"|"xl/charts/chartEx1.xml"=>chart,
            "xl/workbook.xml"=>book?,
            "xl/styles.xml"|"xl/_rels/workbook.xml.rels"=>return None,
            _=>panic!("unexpected part {name}"),
        }.as_bytes().to_vec()),&||true).unwrap()
}
const CHART_REL: &str = r#"<Relationships><Relationship Id="c" Type="o/chart" Target="../charts/chart1.xml"/></Relationships>"#;

#[test]
fn office_combo_chart_only_exports_cached_points_and_visible_direct_ranges() {
    let layout = sheet(
        CHART_REL,
        r#"<c:chartSpace><c:chart><c:title><c:tx><c:rich><a:p><a:r><a:t>Budget</a:t></a:r></a:p></c:rich></c:tx></c:title>
        <c:plotArea><c:barChart><c:grouping val="stacked"/><c:ser><c:val><c:numRef><c:f>'地区 1'!$A$1:$A$3</c:f></c:numRef></c:val></c:ser><c:axId val="3"/><c:axId val="4"/></c:barChart>
        <c:lineChart><c:ser><c:val><c:numRef><c:f>PRIVATE_EXPRESSION</c:f><c:numCache><c:pt idx="0"><c:v>0.812</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser><c:axId val="3"/><c:axId val="5"/></c:lineChart>
        <c:valAx><c:axId val="5"/><c:numFmt formatCode="0%"/><c:scaling><c:min val="0.5"/></c:scaling></c:valAx></c:plotArea>
        </c:chart><c:externalData r:id="external"/><c:extLst><c:v>unused</c:v></c:extLst></c:chartSpace>"#,
    );
    assert!(layout.has_visual());
    assert!(!layout.incomplete);
    let chart = layout.pages[0]
        .part("drawing")
        .unwrap()
        .part("twoCellAnchor")
        .unwrap()
        .part("graphicFrame")
        .unwrap()
        .part("chart")
        .unwrap();
    let plot = chart.part("plot").unwrap();
    assert_eq!(plot.attr("id"), Some("4"));
    assert_eq!(chart.part("axis").unwrap().attr("min"), Some("0.5"));
    let values = plot.part("series").unwrap().part("values").unwrap();
    assert_eq!(values.c.len(), 2);
    assert_eq!(values.c[1].attr("idx"), Some("2"));
    assert_eq!(values.c[1].t, "18");
    let wire = serde_json::to_string(&layout).unwrap();
    for good in ["Budget", "stacked", "0.812", "0%"] {
        assert!(wire.contains(good));
    }
    for bad in [
        "地区",
        "67124",
        "81239",
        "PRIVATE",
        "unused",
        "external",
        "chart1.xml",
        "$A",
    ] {
        assert!(!wire.contains(bad));
    }
}

#[test]
fn office_chart_rejects_unlinked_targets_expressions_and_unbounded_indexes() {
    for target in [
        r#"<Relationship Id="c" Type="o/chart" Target="https://example.invalid/private" TargetMode="External"/>"#,
        r#"<Relationship Id="c" Type="o/image" Target="../charts/chart1.xml"/>"#,
        r#"<Relationship Id="c" Type="o/chart" Target="../../word/charts/chart1.xml"/>"#,
    ] {
        let layout = sheet(
            &format!("<Relationships>{target}</Relationships>"),
            "<c:chartSpace/>",
        );
        assert!(layout.incomplete && !layout.has_visual());
    }
    for src in [
        "'地区 1'!$C$1",
        "'地区 1'!A2",
        "另一页!A1",
        "[Book.xls]地区 1!A1",
        "SUM(A1:A3)",
        "'地区 1'!A1:A99999",
        "'地区 1'!A1:B6",
    ] {
        let layout=sheet(CHART_REL,&format!("<chartSpace><chart><plotArea><barChart><ser><val><numRef><f>{src}</f></numRef></val></ser></barChart></plotArea></chart></chartSpace>"));
        assert!(layout.incomplete && !layout.has_visual(), "{src}");
    }
    let huge = sheet(
        CHART_REL,
        r#"<chartSpace><chart><plotArea><lineChart><ser><val><numLit><pt idx="99999999"><v>23</v></pt></numLit></val></ser></lineChart></plotArea></chart></chartSpace>"#,
    );
    assert!(huge.incomplete && !huge.has_visual());
}

fn smart_art(cached: bool) -> OfficeLayout {
    Projection{data:None,publish:&mut |_|None}.collect("pptx",&["ppt/slides/slide1.xml".into()],
      &[br#"<p:sld><p:graphicFrame><dgm:relIds r:dm="d"/></p:graphicFrame></p:sld>"#.to_vec()],"",
      |name|Some(match name{
       "ppt/slides/_rels/slide1.xml.rels"=>r#"<Relationships><Relationship Id="d" Type="o/diagramData" Target="../diagrams/data1.xml"/><Relationship Id="cache" Type="o/diagramDrawing" Target="../diagrams/drawing2.xml"/></Relationships>"#,
       "ppt/diagrams/data1.xml"=>r#"<dgm:dataModel><dgm:ptLst>
        <dgm:pt modelId="first"><dgm:t><a:p><a:r><a:t>Start</a:t></a:r></a:p></dgm:t></dgm:pt>
        <dgm:pt modelId="second"><dgm:t><a:p><a:r><a:t>Finish</a:t></a:r></a:p></dgm:t></dgm:pt>
        <dgm:pt modelId="box" type="pres"><dgm:prSet presAssocID="second"/><dgm:t><a:p><a:t>Example</a:t></a:p></dgm:t></dgm:pt>
        </dgm:ptLst><dgm:cxnLst><dgm:cxn srcId="first" destId="second" srcOrd="1"/></dgm:cxnLst>
        <dgm:extLst><a:ext><dsp:dataModelExt relId="cache"/></a:ext></dgm:extLst></dgm:dataModel>"#,
       "ppt/diagrams/drawing2.xml" if cached=>r#"<dsp:drawing><dsp:spTree><dsp:sp modelId="first"><dsp:spPr><a:xfrm><a:ext cx="24384" cy="4000"/></a:xfrm></dsp:spPr></dsp:sp>
       <dsp:sp modelId="box"><dsp:spPr><a:xfrm><a:ext cx="34567" cy="4000"/></a:xfrm></dsp:spPr><dsp:txBody><a:p><a:r><a:t>stale</a:t></a:r></a:p></dsp:txBody></dsp:sp></dsp:spTree></dsp:drawing>"#,
       _=>return None,
      }.as_bytes().to_vec()),&||true).unwrap()
}

#[test]
fn office_smartart_uses_saved_shapes_or_semantic_edges_without_leaking_ids() {
    for cached in [true, false] {
        let layout = smart_art(cached);
        assert!(layout.has_visual());
        assert_eq!(layout.incomplete, !cached);
        let diagram = layout.pages[0]
            .part("graphicFrame")
            .unwrap()
            .part("diagram")
            .unwrap();
        assert_eq!(diagram.c.len(), 2);
        if cached {
            assert!(diagram.part("sp").is_some());
        } else {
            assert_eq!(diagram.c[1].attr("parent"), Some("0"));
        }
        let wire = serde_json::to_string(&layout).unwrap();
        assert_eq!(wire.contains("34567"), cached);
        for good in ["Start", "Finish"] {
            assert!(wire.contains(good));
        }
        for bad in [
            "Example",
            "modelId",
            "first",
            "stale",
            "presAssocID",
            "drawing2.xml",
        ] {
            assert!(!wire.contains(bad));
        }
    }
}

#[test]
fn office_chart_keeps_gradient_and_explicit_marker_overrides() {
    let view = sheet(
        CHART_REL,
        r#"<chartSpace><chart><plotArea><barChart><overlap val="-20"/><ser>
        <spPr><gradFill><gsLst><gs pos="0"><srgbClr val="8599D3"/></gs><gs pos="100000"><schemeClr val="accent2"><lumMod val="70000"/></schemeClr></gs></gsLst><lin ang="0"/></gradFill>
        <ln w="0"><solidFill><srgbClr val="000000"/></solidFill></ln></spPr>
        <val><numLit><pt idx="0"><v>15</v></pt></numLit></val></ser></barChart>
        <lineChart><ser><marker><symbol val="none"/></marker><val><numLit><pt idx="0"><v>9</v></pt></numLit></val></ser><marker val="1"/></lineChart>
        <valAx><crossBetween val="midCat"/></valAx></plotArea></chart></chartSpace>"#,
    );
    assert!(!view.incomplete);
    let chart = view.pages[0]
        .part("drawing")
        .unwrap()
        .part("twoCellAnchor")
        .unwrap()
        .part("graphicFrame")
        .unwrap()
        .part("chart")
        .unwrap();
    let plot = chart.part("plot").unwrap();
    assert_eq!(plot.attr("overlap"), Some("-20"));
    let bar = plot.part("series").unwrap();
    assert!(bar.part("solidFill").is_none());
    let grad = bar.part("gradFill").unwrap();
    assert_eq!(grad.c[0].value("srgbClr"), Some("8599D3"));
    assert_eq!(
        grad.c[1].part("schemeClr").unwrap().value("lumMod"),
        Some("70000")
    );
    let line = chart
        .c
        .iter()
        .find(|n| n.attr("type") == Some("line"))
        .unwrap();
    assert_eq!(line.attr("marker"), Some("1"));
    assert_eq!(line.part("series").unwrap().attr("marker"), Some("none"));
    assert_eq!(chart.part("axis").unwrap().attr("anchor"), Some("midCat"));
}

#[test]
fn office_chart_separates_axis_angles_marker_paint_and_hidden_connectors() {
    let view = sheet(
        CHART_REL,
        r#"<chartSpace><chart><plotArea><scatterChart><scatterStyle val="lineMarker"/>
        <ser><spPr><ln w="19050"><noFill/></ln></spPr><marker><symbol val="circle"/>
        <spPr><solidFill><srgbClr val="92D050"/></solidFill><ln><noFill/></ln></spPr></marker>
        <xVal><numLit><pt idx="0"><v>1</v></pt></numLit></xVal>
        <yVal><numLit><pt idx="0"><v>2</v></pt></numLit></yVal></ser></scatterChart>
        <catAx><title><txPr><bodyPr rot="0"/></txPr></title><txPr><bodyPr rot="-5400000"/></txPr></catAx>
        <valAx><txPr><bodyPr rot="-60000000"/></txPr></valAx>
        <catAx><txPr><bodyPr rot="2700000"/></txPr></catAx></plotArea></chart></chartSpace>"#,
    );
    assert!(!view.incomplete);
    let chart = view.pages[0]
        .part("drawing")
        .unwrap()
        .part("twoCellAnchor")
        .unwrap()
        .part("graphicFrame")
        .unwrap()
        .part("chart")
        .unwrap();
    let angles: Vec<_> = chart
        .c
        .iter()
        .filter(|n| n.k == "axis")
        .map(|n| n.attr("rot"))
        .collect();
    assert_eq!(angles, [Some("-5400000"), None, Some("2700000")]);
    let series = chart.part("plot").unwrap().part("series").unwrap();
    assert!(series.part("ln").unwrap().part("noFill").is_some());
    let marker = series.part("spPr").unwrap();
    assert_eq!(
        marker.part("solidFill").unwrap().value("srgbClr"),
        Some("92D050")
    );
    assert!(marker.part("ln").unwrap().part("noFill").is_some());
}

#[test]
fn office_bubble_chart_aligns_sizes_and_obeys_visible_range_limits() {
    let run = |sizes: &str| {
        sheet(
            CHART_REL,
            &format!(
                r#"<chartSpace><chart><plotArea><bubbleChart>
        <ser><xVal><numLit><pt idx="0"><v>20</v></pt><pt idx="2"><v>50</v></pt></numLit></xVal>
        <yVal><numRef><f>PRIVATE</f><numCache><pt idx="0"><v>0</v></pt><pt idx="1"><v>2</v></pt><pt idx="2"><v>4</v></pt></numCache></numRef></yVal>
        <bubbleSize>{sizes}</bubbleSize></ser><bubbleScale val="140"/>
        </bubbleChart></plotArea></chart></chartSpace>"#
            ),
        )
    };
    for sizes in [
        "<numRef><f>'地区 1'!$A$1:$A$3</f></numRef>",
        r#"<numRef><f>PRIVATE</f><numCache><pt idx="2"><v>18</v></pt><pt idx="1"><v>-8</v></pt><pt idx="0"><v>42</v></pt></numCache></numRef>"#,
    ] {
        let view = run(sizes);
        assert!(!view.incomplete);
        let plot = view.pages[0]
            .part("drawing")
            .unwrap()
            .part("twoCellAnchor")
            .unwrap()
            .part("graphicFrame")
            .unwrap()
            .part("chart")
            .unwrap()
            .part("plot")
            .unwrap();
        assert_eq!(plot.attr("type"), Some("bubble"));
        assert_eq!(plot.attr("sz"), Some("140"));
        let series = plot.part("series").unwrap();
        let values = &series.part("values").unwrap().c;
        assert_eq!(values.len(), 2);
        assert_eq!(values[0].attr("sz"), Some("42"));
        assert_eq!(values[1].attr("idx"), Some("2"));
        assert_eq!(values[1].attr("sz"), Some("18"));
        assert_eq!(series.part("coordinates").unwrap().c[1].t, "50");
        let wire = serde_json::to_string(&view).unwrap();
        assert!(!wire.contains("67124") && !wire.contains("PRIVATE"));
    }
    for sizes in [
        "<numRef><f>'地区 1'!$A$2</f></numRef>",
        "<numRef><f>'Hidden'!A1</f></numRef>",
        r#"<numLit><pt idx="0"><v>NaN</v></pt><pt idx="1"><v>0</v></pt><pt idx="2"><v>-1</v></pt></numLit>"#,
        r#"<numLit><pt idx="512"><v>5</v></pt></numLit>"#,
    ] {
        let view = run(sizes);
        assert!(view.incomplete && !view.has_visual());
    }
}

#[test]
fn office_depth_charts_keep_camera_and_series_without_source_expressions() {
    for kind in ["bar3D", "pie3D", "area3D", "line3D", "surface3D"] {
        let chart = format!(
            r#"<c:chartSpace><c:chart><c:view3D><c:rotX val="-20"/><c:rotY val="88"/><c:rAngAx val="0"/><c:perspective val="35"/><c:depthPercent val="220"/></c:view3D>
        <c:plotArea><c:{kind}Chart><c:wireframe val="1"/><c:grouping val="standard"/><c:ser><c:dPt><c:idx val="0"/><c:explosion val="12"/></c:dPt><c:val><c:numRef><c:f>private</c:f><c:numCache><c:pt idx="0"><c:v>27.5</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser><c:gapDepth val="80"/></c:{kind}Chart></c:plotArea></c:chart></c:chartSpace>"#
        );
        let view = sheet(CHART_REL, &chart);
        assert!(!view.incomplete);
        let data = serde_json::to_string(&view).unwrap();
        for value in [
            kind,
            "-20",
            "88",
            "220",
            "perspective",
            "27.5",
            "gapDepth",
            "explosion",
            "wireframe",
        ] {
            assert!(data.contains(value), "{kind}: {value}");
        }
        assert!(!data.contains("private"));
    }
}

#[test]
fn office_sheet_retains_drawings_after_thousands_of_styled_blank_cells() {
    let empty = r#"<c s="3" r="C30"/>"#.repeat(25000);
    let xml = format!(
        r#"<worksheet><row r="1"><c r="A1" s="6"><v>200</v></c></row><row r="30" ht="42">{empty}</row><drawing r:id="d"/></worksheet>"#
    );
    let page = parse(xml.as_bytes(), true, false, &|| true).unwrap();
    assert_eq!(page.c.len(), 3);
    assert_eq!(page.c[0].c[0].attr("s"), Some("6"));
    assert_eq!(page.c[1].attr("ht"), Some("42"));
    assert!(page.c[1].c.is_empty());
    assert_eq!(page.c[2].k, "drawing");
}

fn slide_with_media(
    content: &str,
    relationships: &str,
    sizes: &HashMap<String, u64>,
    mut read: impl FnMut(&str) -> Vec<u8>,
) -> OfficeLayout {
    Projection {
        data: None,
        publish: &mut |bytes| {
            assert_eq!(bytes, b"raster fixture");
            Some(("local-token".into(), "image/png".into()))
        },
    }
    .collect_sized(
        ("pptx", sizes, false),
        &["ppt/slides/slide1.xml".into()],
        &[format!("<p:sld><p:cSld><p:spTree>{content}</p:spTree></p:cSld></p:sld>").into_bytes()],
        "",
        |name| match name {
            "ppt/presentation.xml" => None,
            "ppt/slides/_rels/slide1.xml.rels" => {
                Some(format!("<Relationships>{relationships}</Relationships>").into_bytes())
            }
            _ => Some(read(name)),
        },
        &|| true,
    )
    .unwrap()
}

#[test]
fn office_svg_blip_prefers_static_paths_and_falls_back_to_its_paired_png() {
    let pic = r#"<p:pic><p:blipFill><a:blip r:embed="rId2"><a:extLst>
        <a:ext uri="{96DAC541-7B7A-43D3-8B79-37D633B846F1}">
          <asvg:svgBlip xmlns:asvg="http://schemas.microsoft.com/office/drawing/2016/SVG/main" r:embed="rId3"/>
        </a:ext></a:extLst></a:blip><a:srcRect l="200"/></p:blipFill></p:pic>"#;
    let rels = r#"<Relationship Id="rId2" Type="o/image" Target="../media/icon.png"/>
        <Relationship Id="rId3" Type="o/image" Target="../media/icon.svg"/>"#;
    for skipped in [
        pic.replace("a:extLst", "mc:Fallback"),
        pic.replace("a:ext ", "a:other ")
            .replace("</a:ext>", "</a:other>"),
        pic.replace("2016/SVG/main", "2016/other"),
    ] {
        let view = slide_with_media(&skipped, rels, &HashMap::new(), |name| {
            assert_eq!(name, "ppt/media/icon.png");
            b"raster fixture".to_vec()
        });
        assert_eq!(
            view.pages[0].c[0].part("blip").unwrap().attr("token"),
            Some("local-token")
        );
    }
    let safe = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><g><path fill="#336699" d="M1,2 8,3 9,5z"/></g></svg>"##;
    let unsafe_svg = r#"<svg viewBox="0 0 24 24"><rect width="2" height="2"/><image href="https://example.invalid/private"/></svg>"#;
    for (svg, use_vector, oversized) in [
        (safe, true, false),
        (unsafe_svg, false, false),
        (safe, false, true),
    ] {
        let size = if oversized { 65537 } else { svg.len() as u64 };
        let sizes = HashMap::from([("ppt/media/icon.svg".into(), size)]);
        let mut reads = Vec::new();
        let view = slide_with_media(&pic.repeat(2), rels, &sizes, |name| {
            reads.push(name.to_owned());
            match name {
                "ppt/media/icon.svg" if !oversized => svg.as_bytes().to_vec(),
                "ppt/media/icon.png" if !use_vector => b"raster fixture".to_vec(),
                _ => panic!("unexpected read {name}"),
            }
        });
        assert_eq!(reads.len(), if use_vector || oversized { 1 } else { 2 });
        assert!(view.has_visual() && !view.incomplete);
        assert_eq!(view.pages[0].c.len(), 2);
        for picture in &view.pages[0].c {
            assert_eq!(picture.part("srcRect").unwrap().attr("l"), Some("200"));
            let image = picture.part("blip").unwrap();
            if use_vector {
                let vector = image.part("vector").unwrap();
                assert_eq!(vector.attr("w"), Some("24"));
                let path = vector.part("vectorPath").unwrap();
                assert_eq!(path.t, "M1 2L8 3L9 5Z");
                assert_eq!(path.attr("fill"), Some("#336699"));
                assert!(image.attr("token").is_none());
            } else {
                assert!(image.part("vector").is_none());
                assert_eq!(image.attr("token"), Some("local-token"));
            }
        }
        let wire = serde_json::to_string(&view).unwrap();
        for private in ["rId", "svgAlt", "slot", "icon.", "example.invalid", "<svg"] {
            assert!(!wire.contains(private));
        }
    }
}

#[test]
fn office_picture_budget_keeps_reused_small_art_and_limits_visible_instances() {
    let mut sizes = HashMap::new();
    let mut rels = String::new();
    let mut pictures = String::new();
    for i in 0..17 {
        let file = format!("image{i}.png");
        sizes.insert(
            format!("ppt/media/{file}"),
            if i == 0 { 200_000 } else { 100 },
        );
        rels.push_str(&format!(
            r#"<Relationship Id="p{i}" Type="o/image" Target="../media/{file}"/>"#
        ));
        pictures.push_str(&format!(r#"<p:pic><a:blip r:embed="p{i}"/></p:pic>"#));
    }
    pictures.push_str(&r#"<p:pic><a:blip r:embed="p16"/></p:pic>"#.repeat(49));
    let mut reads = Vec::new();
    let view = slide_with_media(&pictures, &rels, &sizes, |name| {
        reads.push(name.to_owned());
        b"raster fixture".to_vec()
    });
    assert!(view.incomplete);
    assert_eq!(reads.len(), 16);
    assert_eq!(reads[0], "ppt/media/image16.png");
    assert!(!reads.iter().any(|s| s == "ppt/media/image0.png"));
    let tokens: Vec<_> = view.pages[0]
        .c
        .iter()
        .map(|pic| pic.part("blip").unwrap().attr("token"))
        .collect();
    assert_eq!(tokens.len(), 66);
    assert!(tokens[0].is_none() && tokens[65].is_none());
    assert!(tokens[1..65].iter().all(Option::is_some));
    assert!(!serde_json::to_string(&view).unwrap().contains("slot"));
}

fn diagram_slide(data: &str, mut read: impl FnMut(&str) -> Vec<u8>) -> OfficeLayout {
    slide_with_media(
        r#"<p:graphicFrame><a:graphic><a:graphicData><dgm:relIds r:dm="data"/></a:graphicData></a:graphic></p:graphicFrame>"#,
        r#"<Relationship Id="data" Type="o/diagramData" Target="../diagrams/data1.xml"/>"#,
        &HashMap::new(),
        |part| match part {
            "ppt/diagrams/data1.xml" => data.as_bytes().to_vec(),
            _ => read(part),
        },
    )
}

fn diagram_node(view: &OfficeLayout) -> &Node {
    view.pages[0]
        .part("graphicFrame")
        .unwrap()
        .part("diagram")
        .unwrap()
}

#[test]
fn office_smartart_preserves_distinct_cached_captions_sharing_a_parent_alias() {
    let data = r#"<dgm:dataModel><dgm:ptLst>
        <dgm:pt modelId="root"><dgm:t><a:p><a:r><a:t>Planning</a:t></a:r></a:p></dgm:t></dgm:pt>
        <dgm:pt modelId="child"><dgm:t><a:p><a:r><a:t>Schedule</a:t></a:r></a:p></dgm:t></dgm:pt>
        <dgm:pt modelId="art" type="pres"><dgm:prSet presAssocID="root"/></dgm:pt>
        <dgm:pt modelId="heading" type="pres"><dgm:prSet presAssocID="root"/></dgm:pt>
        <dgm:pt modelId="caption" type="pres"><dgm:prSet presAssocID="root"/></dgm:pt>
        </dgm:ptLst><dgm:cxnLst><dgm:cxn type="parOf" srcId="root" destId="child"/></dgm:cxnLst>
        <dgm:extLst><a:ext><dsp:dataModelExt relId="cache"/></a:ext></dgm:extLst></dgm:dataModel>"#;
    let view = diagram_slide(data, |part| {
        match part {
        "ppt/diagrams/_rels/data1.xml.rels" => br#"<Relationships><Relationship Id="cache" Type="o/diagramDrawing" Target="drawing1.xml"/></Relationships>"#.to_vec(),
        "ppt/diagrams/drawing1.xml" => br#"<dsp:drawing><dsp:spTree>
            <dsp:sp modelId="art"><dsp:spPr><a:xfrm><a:ext cx="100" cy="80"/></a:xfrm></dsp:spPr></dsp:sp>
            <dsp:sp modelId="heading"><dsp:spPr><a:xfrm><a:ext cx="80" cy="40"/></a:xfrm></dsp:spPr><dsp:txBody><a:p><a:r><a:t>Planning</a:t></a:r></a:p></dsp:txBody></dsp:sp>
            <dsp:sp modelId="caption"><dsp:spPr><a:xfrm><a:ext cx="80" cy="20"/></a:xfrm></dsp:spPr><dsp:txBody><a:p><a:r><a:t>Schedule</a:t></a:r></a:p></dsp:txBody></dsp:sp>
            </dsp:spTree></dsp:drawing>"#.to_vec(),
        _ => panic!("unexpected read {part}"),
    }
    });
    assert!(!view.incomplete);
    let shapes = &diagram_node(&view).c;
    assert_eq!(shapes.len(), 3);
    assert!(shapes
        .iter()
        .all(|n| n.k == "sp" && n.attr("modelId").is_none()));
    assert!(shapes[0].part("txBody").is_none());
    for (shape, value) in shapes[1..].iter().zip(["Planning", "Schedule"]) {
        assert_eq!(
            shape
                .part("txBody")
                .unwrap()
                .part("p")
                .unwrap()
                .part("r")
                .unwrap()
                .part("t")
                .unwrap()
                .t,
            value
        );
    }
}

#[test]
fn office_smartart_maps_known_layout_hints_and_keeps_organization_metadata() {
    for (name, expected) in [
        ("orgChart1", Some("organization")),
        ("hProcess6", Some("arrowList")),
        ("bList2", Some("captionList")),
        ("HorizontalMultiLevelHierarchy", Some("horizontalTree")),
        ("unknown", None),
    ] {
        let data = format!(
            r#"<dgm:dataModel><dgm:ptLst>
            <dgm:pt modelId="doc" type="doc"><dgm:prSet loTypeId="urn:microsoft.com/office/officeart/2005/8/layout/{name}#v1" csTypeId="urn:microsoft.com/office/officeart/2005/8/colors/accent3_2"/></dgm:pt>
            <dgm:pt modelId="boss"><dgm:t><a:p><a:t>Director</a:t></a:p></dgm:t></dgm:pt>
            <dgm:pt modelId="helper" type="asst"><dgm:t><a:p><a:t>Deputy</a:t></a:p></dgm:t></dgm:pt>
            <dgm:pt modelId="box" type="pres"><dgm:prSet presAssocID="boss"><dgm:presLayoutVars><dgm:hierBranch val="hang"/><dgm:dir val="rev"/></dgm:presLayoutVars></dgm:prSet></dgm:pt>
            </dgm:ptLst><dgm:cxnLst><dgm:cxn srcId="boss" destId="helper" srcOrd="2"/></dgm:cxnLst>
            <dgm:bg><a:solidFill><a:srgbClr val="AABBCC"/></a:solidFill></dgm:bg></dgm:dataModel>"#
        );
        let view = diagram_slide(&data, |part| panic!("unexpected read {part}"));
        assert!(view.incomplete && view.has_visual());
        let diagram = diagram_node(&view);
        assert_eq!(diagram.attr("type"), expected);
        assert_eq!(diagram.attr("color"), Some("accent3"));
        assert_eq!(diagram.attr("fill"), Some("AABBCC"));
        assert_eq!(diagram.attr("dir"), Some("rev"));
        assert_eq!(diagram.c[0].attr("dir"), Some("hang"));
        assert_eq!(diagram.c[1].attr("type"), Some("assistant"));
        assert_eq!(diagram.c[1].attr("parent"), Some("0"));
        assert_eq!(diagram.c[1].attr("idx"), Some("2"));
        assert!(!serde_json::to_string(&view).unwrap().contains("urn:"));
    }
}

#[test]
fn office_smartart_picture_strips_only_read_typed_internal_data_part_images() {
    let data = r#"<dgm:dataModel><dgm:ptLst>
        <dgm:pt modelId="doc" type="doc"><dgm:prSet loTypeId="urn:microsoft.com/office/officeart/2008/layout/PictureStrips"/></dgm:pt>
        <dgm:pt modelId="one"><dgm:t><a:p><a:t>Lake</a:t></a:p></dgm:t></dgm:pt>
        <dgm:pt modelId="two"><dgm:t><a:p><a:t>Sky</a:t></a:p></dgm:t></dgm:pt>
        <dgm:pt modelId="pic1" type="pres"><dgm:prSet presAssocID="one"/><dgm:spPr><a:blipFill>
          <a:blip r:embed="local"><a:alphaModFix amt="50000"/></a:blip><a:srcRect l="3200"/></a:blipFill></dgm:spPr></dgm:pt>
        <dgm:pt modelId="pic2" type="pres"><dgm:prSet presAssocID="two"/><dgm:spPr><a:blipFill>
          <a:blip r:embed="remote"/></a:blipFill></dgm:spPr></dgm:pt>
        </dgm:ptLst></dgm:dataModel>"#;
    let view = diagram_slide(data, |name| {
        match name {
        "ppt/diagrams/_rels/data1.xml.rels" => br#"<Relationships>
          <Relationship Id="local" Type="o/image" Target="../media/photo.png"/>
          <Relationship Id="remote" Type="o/image" TargetMode="External" Target="https://example.invalid/hidden.png"/>
        </Relationships>"#.to_vec(),
        "ppt/media/photo.png" => b"raster fixture".to_vec(),
        _ => panic!("unexpected read {name}"),
    }
    });
    assert!(view.incomplete && view.has_visual());
    let diagram = diagram_node(&view);
    assert_eq!(diagram.attr("type"), Some("pictures"));
    let first = &diagram.c[0];
    let image = first.part("blip").unwrap();
    assert_eq!(image.attr("token"), Some("local-token"));
    assert_eq!(
        image.part("alphaModFix").unwrap().attr("amt"),
        Some("50000")
    );
    assert_eq!(first.part("srcRect").unwrap().attr("l"), Some("3200"));
    assert_eq!(diagram.c[1].part("t").unwrap().t, "Sky");
    let wire = serde_json::to_string(&view).unwrap();
    assert_eq!(wire.matches("local-token").count(), 1);
    for key in [
        "example.invalid",
        "photo.png",
        "embed",
        "slot",
        "remote",
        "presAssocID",
    ] {
        assert!(!wire.contains(key));
    }
}

const EXT_REL: &str = r#"<Relationships><Relationship Id="c" Type="o/chartEx" Target="../charts/chartEx1.xml"/></Relationships>"#;
const EXT_CHART: &str = r#"<cx:chartSpace>
  <cx:chartData><cx:data id="0"><cx:numDim type="val"><cx:f>_xlchart.v1.0</cx:f></cx:numDim></cx:data></cx:chartData>
  <cx:chart>
    <cx:title><cx:tx><cx:txData><cx:v>Sales</cx:v></cx:txData></cx:tx></cx:title>
    <cx:plotArea><cx:plotAreaRegion>
      <cx:series layoutId="clusteredColumn"><cx:dataLabels><cx:visibility value="1"/></cx:dataLabels><cx:dataId val="0"/></cx:series>
    </cx:plotAreaRegion></cx:plotArea>
    <cx:legend pos="t"/>
  </cx:chart></cx:chartSpace>"#;

#[test]
fn office_chart_ex_resolves_only_visible_direct_cells_and_preserves_point_positions() {
    let book = r#"<workbook><definedNames><definedName name="_xlchart.v1.0" hidden="1">'地区 1'!$A$1:$A$3</definedName></definedNames></workbook>"#;
    let layout = workbook(EXT_REL, EXT_CHART, Some(book));
    assert!(layout.has_visual() && !layout.incomplete);
    let chart = layout.pages[0]
        .part("drawing")
        .unwrap()
        .part("twoCellAnchor")
        .unwrap()
        .part("graphicFrame")
        .unwrap()
        .part("chart")
        .unwrap();
    assert_eq!(chart.part("t").unwrap().t, "Sales");
    assert_eq!(chart.attr("legend"), Some("t"));
    let plot = chart.part("plot").unwrap();
    assert_eq!(plot.attr("labels"), Some("showVal"));
    assert_eq!(plot.attr("type"), Some("bar"));
    assert_eq!(plot.attr("dir"), Some("col"));
    let points = &plot.part("series").unwrap().part("values").unwrap().c;
    assert_eq!(points.len(), 2);
    assert_eq!(points[0].t, "42");
    assert_eq!(points[1].t, "18");
    assert_eq!(points[1].attr("idx"), Some("2"));
    let serialized = serde_json::to_string(&layout).unwrap();
    for private in ["67124", "81239", "_xlchart", "$A", "地区 1", "definedName"] {
        assert!(!serialized.contains(private));
    }
    for target in [
        "'地区 1'!C1",
        "'地区 1'!A2",
        "'Other'!A1",
        "[Book]地区 1!A1",
        "SUM('地区 1'!A1:A3)",
        "'地区 1'!A1:A999",
    ] {
        let invalid = book.replace("'地区 1'!$A$1:$A$3", target);
        let view = workbook(EXT_REL, EXT_CHART, Some(&invalid));
        assert!(!view.has_visual() && view.incomplete, "{target}");
    }
    for invalid in [
        book.replace("hidden=", r#"localSheetId="2" hidden="#),
        book.replace(
            "</definedNames>",
            r#"<definedName name="_xlchart.v1.0">'地区 1'!A1</definedName></definedNames>"#,
        ),
    ] {
        assert!(!workbook(EXT_REL, EXT_CHART, Some(&invalid)).has_visual());
    }
    assert!(!workbook(
        &EXT_REL.replace("o/chartEx", "o/chart"),
        EXT_CHART,
        Some(book)
    )
    .has_visual());
    assert!(!workbook(
        &EXT_REL.replace("Id=", r#"TargetMode="External" Id="#),
        EXT_CHART,
        Some(book)
    )
    .has_visual());
}

#[test]
fn office_chart_ex_reads_direct_cache_and_rejects_binning_or_ambiguous_data() {
    let chart = EXT_CHART.replace(
        "</cx:numDim>",
        r#"<cx:lvl><cx:pt idx="0">-2</cx:pt><cx:pt idx="1">10</cx:pt></cx:lvl></cx:numDim>"#,
    );
    let view = sheet(EXT_REL, &chart);
    assert!(view.has_visual() && !view.incomplete);
    let serialized = serde_json::to_string(&view).unwrap();
    assert!(serialized.contains(r#""t":"-2""#));
    assert!(!serialized.contains("_xlchart"));
    for invalid in [
        chart.replace("clusteredColumn", "waterfall"),
        chart.replace(
            "</cx:series>",
            "<cx:layoutPr><cx:binning/></cx:layoutPr></cx:series>",
        ),
        chart.replace("</cx:chartData>", r#"<cx:data id="0"/></cx:chartData>"#),
        chart.replace(r#"idx="1""#, r#"idx="0""#),
        chart.replace(r#"idx="1""#, r#"idx="512""#),
    ] {
        assert!(!sheet(EXT_REL, &invalid).has_visual());
    }
}

#[test]
fn office_uncached_hidden_series_keep_only_public_metadata() {
    let book =
        r#"<workbook><sheets><sheet name="Private" state="veryHidden"/></sheets></workbook>"#;
    let chart = r#"<chartSpace><chart><title><tx><v>Revenue</v></tx></title><plotArea><lineChart>
        <ser><val><numRef><f>'Private'!A1:A5</f></numRef></val></ser>
        <ser><val><numRef><f>Private!B1:B5</f></numRef></val></ser>
        </lineChart><catAx><title><tx><v>Year</v></tx></title></catAx></plotArea></chart></chartSpace>"#;
    let view = workbook(CHART_REL, chart, Some(book));
    assert!(view.incomplete);
    let serialized = serde_json::to_string(&view).unwrap();
    for expected in [
        "Revenue",
        "Year",
        "hiddenSource",
        r#""type":"line""#,
        r#""sz":"2""#,
    ] {
        assert!(serialized.contains(expected), "{serialized}");
    }
    for secret in ["Private", "B1:B5", "A1:A5", "values", "series"] {
        assert!(!serialized.contains(secret));
    }
    assert!(!sheet(CHART_REL, chart).has_visual());
}
