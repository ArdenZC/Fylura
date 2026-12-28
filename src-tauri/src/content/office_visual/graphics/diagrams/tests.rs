use super::*;

fn project_slide(data: &str, relation: &str, part: &str) -> OfficeLayout {
    Projection { data: None, publish: &mut |_| None }.collect(
        "pptx", &["ppt/slides/slide1.xml".into()],
        &[br#"<p:sld><p:graphicFrame><a:relIds r:dm="dm" r:lo="layout" r:cs="palette"/></p:graphicFrame></p:sld>"#.to_vec()],
        "", |name| match name {
            "ppt/slides/_rels/slide1.xml.rels" => Some(format!(r#"<Relationships>
              <Relationship Id="dm" Type="o/diagramData" Target="../diagrams/data4.xml"/>
              {relation}</Relationships>"#).into_bytes()),
            "ppt/diagrams/data4.xml" => Some(data.as_bytes().to_vec()),
            "ppt/diagrams/layout7.xml" | "ppt/diagrams/colors9.xml" | "ppt/diagrams/drawing2.xml" if !part.is_empty() => Some(part.as_bytes().to_vec()),
            "ppt/presentation.xml" | "ppt/diagrams/_rels/data4.xml.rels" => None,
            _ => panic!("unexpected read {name}"),
        }, &|| true).unwrap()
}

fn diagram(view: &OfficeLayout) -> &Node {
    view.pages[0]
        .part("graphicFrame")
        .unwrap()
        .part("diagram")
        .unwrap()
}

#[test]
fn office_smartart_checks_all_shared_paragraphs_in_destination_order() {
    let long = "X".repeat(161);
    let paragraphs = format!("<p><r><t>{long}</t></r></p><p><t>After break</t></p>");
    let data = format!(
        r#"<dataModel><ptLst>
        <pt modelId="a"><t>{paragraphs}</t></pt><pt modelId="b"><t><p><t>Note</t></p></t></pt>
        <pt modelId="shared" type="pres"><prSet presAssocID="a"/></pt>
        </ptLst><cxnLst><cxn type="presOf" srcId="b" destId="shared" destOrd="1"/>
        <cxn type="presOf" srcId="a" destId="shared" destOrd="0"/></cxnLst>
        <bg><solidFill><schemeClr val="bg2"><lumMod val="90000"/></schemeClr></solidFill></bg>
        <dataModelExt relId="draw"/></dataModel>"#
    );
    let link =
        r#"<Relationship Id="draw" Type="o/diagramDrawing" Target="../diagrams/drawing2.xml"/>"#;
    let drawing = format!(
        r#"<drawing><spTree><sp modelId="shared">
        <spPr><xfrm><ext cx="1200" cy="450"/></xfrm></spPr><txBody>{paragraphs}
        <p><pPr><buChar char="•"/></pPr><r><t>Note</t></r></p></txBody></sp></spTree></drawing>"#
    );
    let view = project_slide(&data, link, &drawing);
    assert!(!view.incomplete);
    let node = diagram(&view);
    assert_eq!(
        node.part("solidFill").unwrap().value("schemeClr"),
        Some("bg2")
    );
    let body = node.part("sp").unwrap().part("txBody").unwrap();
    assert_eq!(body.c.len(), 3);
    assert_eq!(shape_text(body), format!("{long}\nAfter break\nNote"));
    let wire = serde_json::to_string(node).unwrap();
    assert!(wire.contains("buChar") && !wire.contains("modelId") && !wire.contains("destOrd"));
    for (model, drawing) in [
        (data.clone(), drawing.replace("Note", "Old caption")),
        (data.clone(), drawing.replace(&long, &"X".repeat(160))),
        (data.replace("destOrd=\"1\"", "destOrd=\"0\""), drawing),
    ] {
        let fallback = project_slide(&model, link, &drawing);
        assert!(fallback.incomplete && diagram(&fallback).part("item").is_some());
        assert!(!serde_json::to_string(&fallback)
            .unwrap()
            .contains("Old caption"));
    }
}

#[test]
fn office_smartart_requires_the_linked_layout_id_and_supported_geometry() {
    let data = r#"<dataModel><ptLst><pt modelId="root" type="doc"><prSet loTypeId="urn:custom:chain"/></pt>
      <pt modelId="a"><t><p><t>Alpha</t></p></t></pt><pt modelId="b"><t><p><t>Beta</t></p></t></pt>
      </ptLst></dataModel>"#;
    let link =
        r#"<Relationship Id="layout" Type="o/diagramLayout" Target="../diagrams/layout7.xml"/>"#;
    let definition = r#"<layoutDef uniqueId="urn:custom:chain"><sampData><t>Sample</t></sampData>
      <layoutNode><choose><if func="var" arg="dir" op="equ" val="norm"><alg type="lin"/></if>
      <else><alg type="lin"><param type="linDir" val="fromR"/></alg></else></choose>
      <forEach axis="ch" ptType="node"><layoutNode><alg type="tx"/><shape type="ellipse"/></layoutNode>
      <forEach axis="followSib" ptType="sibTrans"><layoutNode><alg type="conn">
      <param type="connRout" val="curve"/><param type="begPts" val="midR"/><param type="endPts" val="tL"/>
      </alg><shape type="conn"/></layoutNode></forEach></forEach></layoutNode></layoutDef>"#;
    let view = project_slide(data, link, definition);
    assert!(view.incomplete);
    assert_eq!(diagram(&view).attr("type"), Some("curvedChain"));
    let wire = serde_json::to_string(&view).unwrap();
    for private in ["urn:", "Sample", "layout7", "uniqueId", "connRout"] {
        assert!(!wire.contains(private));
    }
    for unsupported in [
        definition.replace("urn:custom:chain", "urn:unrelated"),
        definition.replace("ellipse", "rect"),
        definition.replace("curve", "straight"),
        definition.replace("<layoutNode><choose>", "<layoutNode/><layoutNode><choose>"),
    ] {
        assert_eq!(
            diagram(&project_slide(data, link, &unsupported)).attr("type"),
            None
        );
    }
    for invalid in [
        link.replace("diagramLayout", "image"),
        link.replace("Id=\"layout\"", "Id=\"unrelated\""),
        link.replace("Target=", "TargetMode=\"External\" Target="),
    ] {
        assert_eq!(
            diagram(&project_slide(data, &invalid, "")).attr("type"),
            None
        );
    }
}

#[test]
fn office_smartart_template_keeps_explicit_breaks_and_only_uniform_run_style() {
    let data = r#"<dataModel><ptLst>
      <pt modelId="root" type="doc"><prSet loTypeId="urn:microsoft.com/office/officeart/2005/8/layout/default"/></pt>
      <pt modelId="a"><t><p><r><rPr sz="1800" i="1" b="1"/><t>First</t></r>
        <br/><r><rPr sz="1800" i="1"/><t>Second</t></r></p><p><r><rPr sz="1800" i="1"/><t>Last</t></r></p></t></pt>
      <pt modelId="b"><t><p><r><rPr sz="28001" b="false" i="invalid"/><t>Body</t></r></p></t></pt>
      <pt modelId="c"><t><p><r><rPr sz="1100" b="1"/><t>A</t></r><r><rPr sz="1600" b="1"/><t>B</t></r></p></t></pt>
      </ptLst></dataModel>"#;
    let view = project_slide(data, "", "");
    let items = &diagram(&view).c;
    assert_eq!(shape_text(&items[0]), "First\nSecond\nLast");
    assert_eq!(items[0].attr("sz"), Some("1800"));
    assert_eq!(items[0].attr("i"), Some("1"));
    assert_eq!(items[0].attr("b"), None);
    assert_eq!(items[1].attr("b"), Some("false"));
    assert_eq!(items[1].attr("i"), None);
    assert_eq!(items[1].attr("sz"), None);
    assert_eq!(items[2].attr("b"), Some("1"));
    assert_eq!(items[2].attr("sz"), None);
}

#[test]
fn office_smartart_empty_template_requires_linked_blank_geometry() {
    let data = r#"<dataModel><ptLst>
    <pt modelId="blank"><prSet phldr="1"/></pt>
    <pt modelId="box" type="pres"><prSet presAssocID="blank"/></pt>
    </ptLst><dataModelExt relId="draw"/></dataModel>"#;
    let link =
        r#"<Relationship Id="draw" Type="o/diagramDrawing" Target="../diagrams/drawing2.xml"/>"#;
    let drawing = r#"<drawing><spTree><sp modelId="box">
      <spPr><xfrm><off x="38" y="21"/><ext cx="1200" cy="450"/></xfrm>
      <prstGeom prst="rect"/><solidFill><schemeClr val="accent1"/></solidFill></spPr>
      <txBody><p/></txBody><blip embed="secret"/></sp></spTree></drawing>"#;
    let view = project_slide(data, link, drawing);
    let shape = diagram(&view).part("sp").unwrap();
    assert_eq!(
        shape
            .part("spPr")
            .unwrap()
            .part("xfrm")
            .unwrap()
            .part("off")
            .unwrap()
            .attr("x"),
        Some("38")
    );
    let wire = serde_json::to_string(shape).unwrap();
    assert!(
        wire.contains("accent1")
            && !wire.contains("txBody")
            && !wire.contains("secret")
            && !wire.contains("modelId")
    );
    for bad in [
        drawing.replace("box", "missing"),
        drawing.replace("<p/>", "<p><t>stale</t></p>"),
        drawing.replace("1200", "0"),
    ] {
        let fallback = project_slide(data, link, &bad);
        assert!(!serde_json::to_string(&fallback)
            .unwrap()
            .contains("accent1"));
    }
}

#[test]
fn office_smartart_increasing_arrows_are_distinct_from_plain_columns() {
    assert_eq!(
        layout_kind("urn:microsoft.com/office/officeart/2008/layout/IncreasingArrowsProcess#v1"),
        Some("increasingArrows")
    );
}

#[test]
fn office_smartart_keeps_cached_caption_rotation_and_offset() {
    let data = r#"<dataModel><ptLst><pt modelId="node"><t><p><t>Writer</t></p></t></pt>
    </ptLst><dataModelExt relId="draw"/></dataModel>"#;
    let link =
        r#"<Relationship Id="draw" Type="o/diagramDrawing" Target="../diagrams/drawing2.xml"/>"#;
    let drawing = r#"<drawing><spTree><sp modelId="node">
    <spPr><xfrm rot="16200000"><off x="38" y="21"/><ext cx="1200" cy="450"/></xfrm></spPr>
    <txXfrm rot="5400000"><off x="25" y="18"/><ext cx="450" cy="700"/></txXfrm>
    <txBody><p><t>Writer</t></p></txBody></sp></spTree></drawing>"#;
    let view = project_slide(data, link, drawing);
    let shape = diagram(&view).part("sp").unwrap();
    let label = shape.part("txXfrm").unwrap();
    assert_eq!(label.attr("rot"), Some("5400000"));
    assert_eq!(label.part("off").unwrap().attr("y"), Some("18"));
    assert!(shape.part("off").is_none());
}

#[test]
fn office_smartart_only_uses_the_live_linked_arrow_label_mode() {
    let data = r#"<dataModel><ptLst>
      <pt modelId="root" type="doc"><prSet loTypeId="urn:microsoft.com/office/officeart/2005/8/layout/arrow5#2"/></pt>
      <pt modelId="a"><t><p><t>Alpha</t></p></t></pt></ptLst></dataModel>"#;
    let link =
        r#"<Relationship Id="layout" Type="o/diagramLayout" Target="../diagrams/layout7.xml"/>"#;
    let definition = r#"<layoutDef uniqueId="urn:microsoft.com/office/officeart/2005/8/layout/arrow5#2">
      <sampData><layoutNode><alg type="tx"><param type="autoTxRot" val="none"/></alg></layoutNode></sampData>
      <layoutNode><forEach axis="ch" ptType="node"><layoutNode>
      <alg type="tx"><param type="autoTxRot" val="grav"/></alg>
      <shape type="downArrow"/></layoutNode></forEach></layoutNode></layoutDef>"#;
    let param = r#"<param type="autoTxRot" val="grav"/>"#;
    for (doc, expected) in [
        (definition.to_owned(), Some("grav")),
        (definition.replace("grav", "none"), Some("none")),
        (definition.replace(param, ""), Some("upr")),
        (definition.replace("grav", "bad"), None),
        (definition.replace(param, &param.repeat(2)), None),
        (definition.replace("arrow5#2", "arrow5#1"), None),
        (definition.replace("downArrow", "ellipse"), None),
    ] {
        let view = project_slide(data, link, &doc);
        let node = diagram(&view);
        assert_eq!(node.attr("type"), Some("arrows"));
        assert_eq!(node.attr("labels"), expected);
        let wire = serde_json::to_string(&view).unwrap();
        assert!(!wire.contains("autoTxRot") && !wire.contains("arrow5#"));
    }
    let foreign = link.replace("Target=", r#"TargetMode="External" Target="#);
    assert_eq!(
        diagram(&project_slide(data, &foreign, "")).attr("labels"),
        None
    );
}

#[test]
fn office_smartart_preserves_root_rotation_but_never_inherits_from_a_child() {
    let data = r#"<dataModel><ptLst><pt modelId="d" type="doc">
      <prSet loTypeId="urn:microsoft.com/office/officeart/2008/layout/HorizontalMultiLevelHierarchy">
      <dir val="norm"/></prSet></pt><pt modelId="a"><t>One</t></pt></ptLst></dataModel>"#;
    let link =
        r#"<Relationship Id="layout" Type="o/diagramLayout" Target="../diagrams/layout7.xml"/>"#;
    let definition = r#"<layoutDef uniqueId="urn:microsoft.com/office/officeart/2008/layout/HorizontalMultiLevelHierarchy">
      <layoutNode><forEach axis="ch"><forEach axis="self" ptType="node"><layoutNode>
      <layoutNode><alg type="tx"><param type="autoTxRot" val="grav"/></alg>
      <choose><if func="var" arg="dir" op="equ" val="norm"><shape type="rect" rot="270"/></if>
      <else><shape type="rect" rot="90"/></else></choose></layoutNode>
      <layoutNode><layoutNode><alg type="tx"><param type="autoTxRot" val="grav"/></alg></layoutNode></layoutNode>
      </layoutNode></forEach></forEach></layoutNode></layoutDef>"#;
    assert_eq!(
        diagram(&project_slide(data, link, definition)).attr("rot"),
        Some("-90")
    );
    assert_eq!(
        diagram(&project_slide(
            &data.replace("norm", "rev"),
            link,
            definition
        ))
        .attr("rot"),
        Some("90")
    );
    for bad in [
        definition.replace("270", "450"),
        definition.replacen("grav", "upr", 1),
    ] {
        assert_eq!(diagram(&project_slide(data, link, &bad)).attr("rot"), None);
    }
}

#[test]
fn office_smartart_reads_template_font_cap_and_explicit_paragraph_choices() {
    let long = "中".repeat(234);
    let data = format!(
        r#"<dataModel><ptLst><pt modelId="d" type="doc">
        <prSet loTypeId="urn:microsoft.com/office/officeart/2005/8/layout/default"/></pt>
        <pt modelId="a"><t><p><pPr algn="l"><buNone/></pPr><r><t>{long}</t></r></p></t></pt>
        <pt modelId="b"><t><p><pPr><buChar char="✦"/></pPr><t>Note</t></p></t></pt>
        </ptLst></dataModel>"#
    );
    let link =
        r#"<Relationship Id="layout" Type="o/diagramLayout" Target="../diagrams/layout7.xml"/>"#;
    let def = r#"<layoutDef uniqueId="urn:microsoft.com/office/officeart/2005/8/layout/default">
      <layoutNode><constrLst><constr type="primFontSz" forName="node" val="65"/></constrLst>
      <choose><if><constr type="primFontSz" forName="node" val="35"/></if></choose>
      </layoutNode></layoutDef>"#;
    let view = project_slide(&data, link, def);
    let node = diagram(&view);
    assert_eq!(node.attr("sz"), Some("6500"));
    assert_eq!(node.c[0].part("t").unwrap().t, long);
    assert_eq!(node.c[0].attr("algn"), Some("l"));
    assert!(node.c[0].part("buNone").is_some());
    assert_eq!(node.c[1].attr("char"), Some("✦"));
    for bad in [
        def.replace("default", "other"),
        def.replace("65", "4294967295"),
    ] {
        assert_eq!(diagram(&project_slide(&data, link, &bad)).attr("sz"), None);
    }
}

#[test]
fn office_smartart_only_takes_known_node_fills_from_the_linked_palette() {
    let data = r#"<dataModel><ptLst><pt modelId="d" type="doc">
      <prSet loTypeId="urn:microsoft.com/office/officeart/2008/layout/IncreasingArrowsProcess" csTypeId="urn:demo/colors/colorful2"/></pt>
      <pt modelId="a"><t>One</t></pt><pt modelId="b"><t>Two</t></pt>
      <pt type="pres" modelId="s1"><prSet presAssocID="b" presStyleLbl="node1" presStyleIdx="3" presStyleCnt="4"/></pt>
      <pt type="pres" modelId="s2"><prSet presAssocID="a" presStyleLbl="node1" presStyleIdx="0" presStyleCnt="4"/></pt>
      </ptLst></dataModel>"#;
    let link =
        r#"<Relationship Id="palette" Type="o/diagramColors" Target="../diagrams/colors9.xml"/>"#;
    let palette = r#"<colorsDef uniqueId="urn:demo/colors/colorful2">
       <styleLbl name="node1"><fillClrLst><schemeClr val="accent2"/><schemeClr val="accent3"/></fillClrLst></styleLbl></colorsDef>"#;
    let view = project_slide(data, link, palette);
    assert!(view.incomplete);
    let node = diagram(&view);
    assert_eq!(node.c[0].attr("color"), Some("accent2"));
    assert_eq!(node.c[1].attr("color"), Some("accent3"));
    let wire = serde_json::to_string(node).unwrap();
    assert!(!wire.contains("presStyle") && !wire.contains("urn:"));
    for bad in [
        palette.replace("colorful2", "other"),
        palette.replace("accent2", "other"),
    ] {
        assert_eq!(
            diagram(&project_slide(data, link, &bad)).c[0].attr("color"),
            None
        );
    }
    let foreign = link.replace("Target=", r#"TargetMode="External" Target="#);
    assert_eq!(
        diagram(&project_slide(data, &foreign, "")).c[0].attr("color"),
        None
    );
}
