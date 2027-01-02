use super::*;
use std::io::{Cursor, Write};
fn bundle(parts: &[(&str, &str)]) -> Cursor<Vec<u8>> {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, body) in parts {
        writer
            .start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(body.as_bytes()).unwrap();
    }
    writer.finish().unwrap()
}
#[test]
fn epub_uses_spine_order_and_never_opens_an_external_or_unlisted_chapter() {
    let data = bundle(&[
        (
            "META-INF/container.xml",
            r#"<container><rootfile full-path="OPS/package.opf"/></container>"#,
        ),
        (
            "OPS/package.opf",
            r#"<package><manifest>
         <item id="one" media-type="application/xhtml+xml" href="one.xhtml"/>
         <item id="two" media-type="application/xhtml+xml" href="pages/two.xhtml"/>
         <item id="ext" media-type="text/html" href="https://invalid.local/a"/>
         </manifest><spine><itemref idref="two"/><itemref idref="one"/><itemref idref="ext"/></spine></package>"#,
        ),
        ("OPS/one.xhtml", "<html><h1>One</h1></html>"),
        (
            "OPS/pages/two.xhtml",
            "<html><title>二</title><p>Two</p></html>",
        ),
        ("OPS/draft.xhtml", "private"),
    ]);
    let (out, partial, _) = package("epub", data, &|| true, &mut |_| None).unwrap();
    let chapters: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(chapters[0]["title"], "二");
    assert_eq!(chapters[1]["title"], "One");
    assert!(partial && !out.contains("private") && !out.contains("invalid.local"));
}
#[test]
fn sheet_repeats_hidden_values_and_merges_are_bounded() {
    let data = bundle(&[(
        "content.xml",
        r#"<document-content><automatic-styles>
    <style name="ta2"><table-properties display="false"/></style>
    </automatic-styles><body><spreadsheet>
    <table name="Draft" style-name="ta2"><table-row><table-cell value="private"/></table-row></table>
    <table name="Data"><table-column/><table-column visibility="collapse"/>
    <table-row><table-cell number-columns-spanned="2"><p>Title</p></table-cell><covered-table-cell/></table-row>
    <table-row number-rows-repeated="2"><table-cell value="2"/><table-cell><p>private</p></table-cell><table-cell number-columns-repeated="9000000"/></table-row>
    <table-row visibility="collapse"><table-cell value="secret"/></table-row></table>
    <table name="Hidden" display="false"><table-row><table-cell value="secret"/></table-row></table>
    </spreadsheet></body></document-content>"#,
    )]);
    let (out, _, layout) = package("ods", data, &|| true, &mut |_| None).unwrap();
    assert_eq!(out, "[Data]\nA1\tTitle\nA2\t2\nA3\t2\n");
    assert_eq!(layout.unwrap().pages[0].c.last().unwrap().a["ref"], "A1:B1");
}
#[test]
fn slide_uses_its_master_size_not_the_notes_layout() {
    let data = bundle(&[
        (
            "content.xml",
            r#"<document-content><body><presentation>
        <page master-page-name="main"><frame x="2cm" y="1cm"><text-box><p>Slide</p></text-box></frame><notes><frame><p>private</p></frame></notes></page>
        <page visibility="hidden"><frame><p>hidden</p></frame></page>
        </presentation></body></document-content>"#,
        ),
        (
            "styles.xml",
            r#"<styles>
        <page-layout name="notes"><page-layout-properties page-width="21cm"/></page-layout>
        <page-layout name="show"><page-layout-properties page-width="30cm" page-height="18cm"/></page-layout>
        <master-page name="main" page-layout-name="show"/></styles>"#,
        ),
    ]);
    let (out, _, layout) = package("odp", data, &|| true, &mut |_| None).unwrap();
    assert_eq!(out, "Slide\n");
    assert_eq!(layout.unwrap().styles[0].a["cx"], "10800000");
}
#[test]
fn odt_excludes_deleted_text_and_never_publishes_an_external_picture() {
    let data = bundle(&[(
        "content.xml",
        r#"<document-content><body><text><h>Heading</h>
      <tracked-changes><p>private</p></tracked-changes><p>Hello <span>world</span><image href="https://invalid.local/a.png"/></p>
      <table><table-row><table-cell><p>Cell</p></table-cell></table-row></table></text></body></document-content>"#,
    )]);
    let (out, partial, layout) = package("odt", data, &|| true, &mut |_| panic!()).unwrap();
    assert!(
        partial && out.contains("Hello world") && out.contains("Cell") && !out.contains("private")
    );
    assert_eq!(layout.unwrap().pages[0].c[2].k, "tbl");
}
#[test]
fn mismatched_package_entities_and_cancellation_do_not_render() {
    for source in [
        "<root><body><spreadsheet/></body></root>",
        r#"<!DOCTYPE r [<!ENTITY text "abc">]><root><body><text><p>&text;</p></text></body></root>"#,
    ] {
        assert!(package(
            "odt",
            bundle(&[("content.xml", source)]),
            &|| true,
            &mut |_| None
        )
        .is_none());
    }
    assert!(package("epub", bundle(&[]), &|| false, &mut |_| None).is_none());
}

#[test]
fn epub_only_binds_pictures_from_its_own_manifest() {
    let archive = bundle(&[
        (
            "META-INF/container.xml",
            r#"<container><rootfile full-path="OPS/book.opf"/></container>"#,
        ),
        (
            "OPS/book.opf",
            r#"<package><manifest>
        <item id="text" href="text/intro.xhtml" media-type="application/xhtml+xml"/>
        <item id="cover" href="images/cover.jpg" media-type="image/jpeg"/>
        </manifest><spine><itemref idref="text"/></spine></package>"#,
        ),
        (
            "OPS/text/intro.xhtml",
            r#"<html><body><img src="../images/cover.jpg"/><img src="../images/other.jpg"/><img src="https://invalid.local/leak"/></body></html>"#,
        ),
        ("OPS/images/cover.jpg", "allowed"),
        ("OPS/images/other.jpg", "excluded"),
    ]);
    let mut bound = 0;
    let (out, partial, _) = package("epub", archive, &|| true, &mut |data| {
        assert_eq!(data, b"allowed");
        bound += 1;
        Some(("preview-asset-test".into(), "image/jpeg".into()))
    })
    .unwrap();
    assert!(partial);
    assert_eq!(bound, 1);
    let chapters: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        chapters[0]["images"]["../images/cover.jpg"][0],
        "preview-asset-test"
    );
    assert_eq!(chapters[0]["images"].as_object().unwrap().len(), 1);
}

#[test]
fn spreadsheet_preserves_text_style_row_height_and_background() {
    let data = bundle(&[(
        "content.xml",
        r##"<document-content><automatic-styles>
    <style name="heading"><table-cell-properties background-color="#dcebf2"/><text-properties font-weight="bold" font-size="16pt"/></style>
    <style name="high"><table-row-properties row-height="32pt"/></style></automatic-styles>
    <body><spreadsheet><table><table-row style-name="high"><table-cell style-name="heading"><p>Sales</p></table-cell></table-row></table></spreadsheet></body></document-content>"##,
    )]);
    let (_, _, layout) = package("ods", data, &|| true, &mut |_| None).unwrap();
    let layout = layout.unwrap();
    let row = &layout.pages[0].c[1];
    assert_eq!(row.a["ht"], "32");
    assert_eq!(row.c[0].a["s"], "1");
    assert!(layout.styles[0].c[1].c.iter().any(|item| item.k == "b"));
    assert_eq!(layout.styles[1].c[1].c[0].c[0].a["rgb"], "dcebf2");
}

#[test]
fn epub_resolves_encoded_chinese_before_truncating_the_display() {
    let html = format!(
        "<html><title>章节</title><body><img src=\"%E5%9B%BE.jpg\"/><p>{}</p></body></html>",
        "中".repeat(MAX_TEXT / 3 + 1)
    );
    let archive = bundle(&[
        (
            "META-INF/container.xml",
            r#"<container><rootfile full-path="OPS/%E4%B9%A6.opf"/></container>"#,
        ),
        (
            "OPS/书.opf",
            r#"<package><manifest><item id="ch" href="%E7%AB%A0%20part.xhtml" media-type="application/xhtml+xml"/><item id="pic" href="图.jpg" media-type="image/jpeg"/></manifest><spine><itemref idref="ch"/></spine></package>"#,
        ),
        ("OPS/章 part.xhtml", &html),
        ("OPS/图.jpg", "image"),
    ]);
    let (out, partial, _) = package("epub", archive, &|| true, &mut |bytes| {
        assert_eq!(bytes, b"image");
        Some(("asset".into(), "image/jpeg".into()))
    })
    .unwrap();
    let data: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert!(partial);
    assert_eq!(data[0]["title"], "章节");
    assert_eq!(data[0]["images"]["%E5%9B%BE.jpg"][0], "asset");
    assert!(data[0]["html"].as_str().unwrap().len() <= MAX_TEXT);
}

#[test]
fn epub_omitted_image_reference_marks_partial_without_opening_an_extra_asset() {
    for (extra, omitted) in [("", false), ("one", false), ("two", true)] {
        let mut images = r#"<img src="one.jpg"/>"#.repeat(32);
        if !extra.is_empty() {
            images.push_str(&format!(r#"<img src="{extra}.jpg"/>"#));
        }
        let html = format!("<html><body>{images}</body></html>");
        let archive = bundle(&[
            (
                "META-INF/container.xml",
                r#"<container><rootfile full-path="book.opf"/></container>"#,
            ),
            (
                "book.opf",
                r#"<package><manifest>
             <item id="ch" href="text.xhtml" media-type="application/xhtml+xml"/>
             <item id="p1" href="one.jpg" media-type="image/jpeg"/>
             <item id="p2" href="two.jpg" media-type="image/jpeg"/>
             </manifest><spine><itemref idref="ch"/></spine></package>"#,
            ),
            ("text.xhtml", &html),
            ("one.jpg", "one"),
            ("two.jpg", "two"),
        ]);
        let mut published = 0;
        let (out, partial, _) = package("epub", archive, &|| true, &mut |bytes| {
            assert_eq!(bytes, b"one");
            published += 1;
            Some(("asset".into(), "image/jpeg".into()))
        })
        .unwrap();
        let chapters: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(chapters[0]["images"].as_object().unwrap().len(), 1);
        assert_eq!(published, 1);
        assert_eq!(partial, omitted, "{extra}");
    }
}

fn odt_preview(body: &str) -> Output {
    let xml = format!("<document-content><body><text>{body}</text></body></document-content>");
    package(
        "odt",
        bundle(&[("content.xml", &xml)]),
        &|| true,
        &mut |_| None,
    )
    .unwrap()
}

#[test]
fn odt_table_limits_distinguish_exact_fit_and_omitted_content() {
    for (rows, cols, omitted) in [
        (1, 64, false),
        (1, 65, true),
        (512, 1, false),
        (513, 1, true),
    ] {
        let cells = "<table-cell><p>Cell</p></table-cell>".repeat(cols);
        let body = format!("<table-row>{cells}</table-row>").repeat(rows);
        let (out, partial, layout) = odt_preview(&format!("<table>{body}</table>"));
        assert_eq!(out.matches("Cell").count(), rows.min(512) * cols.min(64));
        assert_eq!(partial, omitted, "{rows} x {cols}");
        assert_eq!(layout.unwrap().incomplete, omitted);
    }
}

#[test]
fn odf_value_limit_preserves_code_points_and_marks_partial_only_on_overflow() {
    for (suffix, omitted) in [("A", false), ("中", true)] {
        let prefix = "文".repeat(65535 / 3);
        let (out, partial, layout) = odt_preview(&format!("<p>{prefix}{suffix}</p>"));
        assert!(out.starts_with(&prefix));
        assert_eq!(out.contains(suffix), !omitted);
        assert_eq!(partial, omitted, "{suffix}");
        assert_eq!(layout.unwrap().incomplete, omitted);
    }
}

#[test]
fn odf_clipped_values_only_mark_visible_cells_and_slides_partial() {
    let long = "a".repeat(65537);
    for (family, body, clipped) in [
        ("ods", format!("<spreadsheet><table><table-row><table-cell><p>{long}</p></table-cell></table-row></table></spreadsheet>"), true),
        ("ods", format!(r#"<spreadsheet><table><table-column visibility="collapse"/><table-row><table-cell><p>{long}</p></table-cell><table-cell value="2"/></table-row></table></spreadsheet>"#), false),
        ("odp", format!("<presentation><page><frame><p>{long}</p></frame></page></presentation>"), true),
        ("odt", format!("<text><table><table-row><table-cell><p>{long}</p></table-cell></table-row></table></text>"), true),
    ] {
        let xml = format!("<document-content><body>{body}</body></document-content>");
        let (out, partial, layout) = package(family, bundle(&[("content.xml", &xml)]), &|| true, &mut |_| None).unwrap();
        assert_eq!(partial, clipped, "{family}");
        assert_eq!(layout.unwrap().incomplete, clipped);
        assert_eq!(out.contains(&long[..65536]), clipped);
        assert!(!out.contains(&long));
    }
}
