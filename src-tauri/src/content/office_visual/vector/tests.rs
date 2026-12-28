use super::*;

#[test]
fn office_svg_rebuilds_local_gradients_and_rounded_geometry_without_source_ids() {
    let data = br##"<svg viewBox="0 0 18 18"><defs>
        <linearGradient id="private-a" x1="1" y1="10" x2="1" gradientUnits="userSpaceOnUse" gradientTransform="matrix(1 0 0 -1 0 12)">
            <stop offset="0" stop-color="#5EA0EF"/><stop offset="1" stop-opacity="0.3"/>
        </linearGradient>
        <radialGradient id="private-b" cx="4" cy="6" r="4" gradientUnits="userSpaceOnUse" gradientTransform="matrix(0.5 0 0 0.5 2 4)">
            <stop offset="0" stop-color="#123456"/>
        </radialGradient></defs>
        <g id="private-group"><rect x="1" y="2" width="8" height="2" rx="3" opacity="0.6" fill="url(#private-a)"/>
        <circle cx="4" cy="7" r="2" fill="url(#private-b)"/>
        <ellipse cx="9" cy="8" rx="2" ry="3"/>
        <path d="M2e-4-1.2E-3L1 2Z"/></g></svg>"##;
    let v = project(data, true, &|| true).unwrap();
    assert_eq!(v.c.len(), 6);
    assert_eq!(v.c[0].a["y1"], "2");
    assert_eq!(v.c[0].a["y2"], "12");
    assert_eq!(v.c[0].c[1].a["color"], "#000000");
    assert_eq!(v.c[0].c[1].a["opacity"], "0.3");
    assert_eq!(v.c[1].a["cx"], "4");
    assert_eq!(v.c[1].a["cy"], "7");
    assert_eq!(v.c[1].a["r"], "2");
    assert_eq!(v.c[2].a["gradient"], "0");
    assert_eq!(v.c[2].a["opacity"], "0.6");
    assert!(v.c[2].t.starts_with("M4 2H6A3 1 0 0 1 9 3"));
    assert_eq!(v.c[3].a["gradient"], "1");
    assert!(v.c[3].t.starts_with("M6 7A2 2"));
    assert!(v.c[4].t.starts_with("M11 8A2 3"));
    assert_eq!(v.c[5].t, "M0.0002 -0.0012L1 2Z");
    let wire = serde_json::to_string(&v).unwrap();
    for raw in ["private-", "url(", "matrix(", "<svg"] {
        assert!(!wire.contains(raw));
    }
}

#[test]
fn office_svg_drops_the_whole_picture_on_unsafe_or_unbounded_paints() {
    let stop = r#"<stop offset="0"/>"#;
    let definition = |stops: &str| {
        format!(
            r#"<linearGradient id="g" x2="2" gradientUnits="userSpaceOnUse">{stops}</linearGradient>"#
        )
    };
    let valid = definition(stop);
    let check = |defs: &str, extra: &str| {
        let data = format!(
            r#"<svg viewBox="0 0 10 10"><defs>{defs}</defs><rect width="5" height="5"/><circle r="2" fill="url(#g)" {extra}/></svg>"#
        );
        project(data.as_bytes(), true, &|| true).is_some()
    };
    assert!(check(&definition(&stop.repeat(16)), ""));
    for defs in [
        definition(&stop.repeat(17)),
        definition(""),
        definition(r#"<stop offset="1" stop-color="url(#g)"/>"#),
        definition(r#"<stop offset="0" onclick="bad"/>"#),
        valid.repeat(2),
        valid.replace("x2=", "href=\"https://example.invalid\" x2="),
        valid.replace("x2=", "gradientTransform=\"matrix(1 0 1 1 0 0)\" x2="),
        valid.replace("x2=\"2\"", "x2=\"NaN\""),
        valid.replace("id=\"g\"", "id=\"other\""),
    ] {
        assert!(!check(&defs, ""), "{defs}");
    }
    assert!(!check(&valid, "opacity=\"1.1\""));
    assert!(!check(&valid, "style=\"fill:red\""));
}

#[test]
fn office_svg_rejects_unsupported_content_without_returning_partial_art() {
    let rect = r#"<rect x="1" y="2" width="8" height="4"/>"#;
    let svg = |body: &str| format!(r#"<svg viewBox="0 0 12 12">{body}</svg>"#);
    let project_svg = |xml: &str| project(xml.as_bytes(), true, &|| true);
    for extra in [
        r#"<image href="https://example.invalid/picture.png"/>"#,
        r#"<script>ignored</script>"#,
        r#"<path d="M1 1L4 4" fill="url(#pattern)"/>"#,
        r#"<path d="M0 0L1 1" onclick="ignored"/>"#,
        r#"<path d="M0 0L10000001 1"/>"#,
    ] {
        assert!(
            project_svg(&svg(&format!("{rect}{extra}"))).is_none(),
            "{extra}"
        );
    }

    let valid = svg(&rect.repeat(128));
    let paths = project_svg(&valid).unwrap().c;
    assert_eq!(paths.len(), 128);
    assert_eq!(paths[0].t, "M1 2H9V6H1Z");
    assert!(project_svg(&svg(&rect.repeat(129))).is_none());
    assert!(project_svg(&format!("{valid}{}", " ".repeat(65536))).is_none());
    assert!(project(valid.as_bytes(), true, &|| false).is_none());
}

// A 10x10 EMF with a solid brush, a single triangle and a final EOF record.
fn triangle_emf(extra: &[u32]) -> Vec<u8> {
    let mut words = vec![
        1,
        88,
        0,
        0,
        9,
        9,
        0,
        0,
        254,
        254,
        0x464d4520,
        0x10000,
        0,
        5 + u32::from(!extra.is_empty()),
        2,
        0,
        0,
        0,
        100,
        100,
        25,
        25,
    ];
    words.extend([39, 24, 1, 0, 0x00332211, 0]); // EMR_CREATEBRUSHINDIRECT
    words.extend([37, 12, 1]); // EMR_SELECTOBJECT
    words.extend([91, 48, 1, 1, 8, 8, 1, 3, 3, 0x10001, 0x10008, 0x80008]); // EMR_POLYPOLYGON16
    words.extend_from_slice(extra);
    words.extend([14, 20, 0, 0, 20]);
    words[12] = (words.len() * 4) as u32;
    words.into_iter().flat_map(u32::to_le_bytes).collect()
}

#[test]
fn office_emf_exports_only_static_geometry_and_requires_complete_supported_records() {
    let bytes = triangle_emf(&[]);
    let vector = project(&bytes, false, &|| true).unwrap();
    assert_eq!(vector.k, "vector");
    assert_eq!(vector.a["w"], "10");
    assert_eq!(vector.c.len(), 1);
    let path = &vector.c[0];
    assert_eq!(path.k, "vectorPath");
    assert_eq!(path.a["fill"], "#112233");
    assert_eq!(path.t, "M1 1L8 1L8 8Z");
    assert!(project(&bytes, false, &|| false).is_none());
    assert!(project(&bytes[..bytes.len() - 4], false, &|| true).is_none());
    // Even a complete polygon must be discarded on a later unsupported comment.
    let with_comment = triangle_emf(&[70, 16, 4, 0]);
    assert!(project(&with_comment, false, &|| true).is_none());
}

#[test]
fn office_emf_relative_curves_preserve_compound_fills_and_reset_after_close() {
    // Scale logical coordinates by 1/3. A repeated short cubic near
    // (1000, 1000) would overflow 8 KiB as absolute floating point values.
    let base = triangle_emf(&[]);
    let mut bytes = base[..88 + 24 + 12].to_vec();
    let point = |x: u32, y: u32| x | (y << 16);
    let n = 400;
    let mut words = vec![
        9,
        16,
        30,
        30,
        11,
        16,
        10,
        10,
        59,
        8,
        27,
        16,
        1000,
        1000,
        88,
        28 + 12 * n,
        0,
        0,
        0,
        0,
        n * 3,
    ];
    for i in 0..n {
        words.extend([
            point(1001 + i, 1002),
            point(1002 + i, 1003),
            point(1001 + i, 1000),
        ]);
    }
    words.extend([
        61,
        8,
        88,
        40,
        0,
        0,
        0,
        0,
        3,
        point(999, 1002),
        point(1000, 1002),
        point(1001, 1001),
        61,
        8,
        60,
        8,
        62,
        24,
        0,
        0,
        0,
        0,
        14,
        20,
        0,
        0,
        20,
    ]);
    bytes.extend(words.into_iter().flat_map(u32::to_le_bytes));
    let size = bytes.len() as u32;
    bytes[48..52].copy_from_slice(&size.to_le_bytes());
    bytes[52..56].copy_from_slice(&14u32.to_le_bytes());
    let v = project(&bytes, false, &|| true).unwrap();
    assert_eq!(v.a["w"], "30");
    assert_eq!(v.c.len(), 1);
    let d = &v.c[0].t;
    assert!(d.starts_with("M1000 1000c1 2 2 3 1 0c1 2"));
    assert!(d.ends_with("Zc-1 2 0 2 1 1Z"));
    assert!(d.len() <= 8192);
}

// Insert complete records before the triangle's EOF, preserving the header.
fn extend_emf(records: &[u32]) -> Vec<u8> {
    let mut data = triangle_emf(&[]);
    let eof = data.split_off(data.len() - 20);
    let mut rest = records;
    let mut count = 5u32;
    while !rest.is_empty() {
        rest = &rest[rest[1] as usize / 4..];
        count += 1;
    }
    data.extend(records.iter().flat_map(|n| n.to_le_bytes()));
    data.extend(eof);
    let len = data.len() as u32;
    data[48..52].copy_from_slice(&len.to_le_bytes());
    data[52..56].copy_from_slice(&count.to_le_bytes());
    data
}

#[test]
fn office_emf_batches_only_disjoint_fills_and_keeps_dense_records_bounded() {
    let mut records = Vec::new();
    for i in 0..500 {
        let x = 10 + 4 * i;
        records.extend([19, 12, 1, 39, 24, 2, 0, 0x00332211, 0, 37, 12, 2]);
        records.extend([
            91,
            68,
            0,
            0,
            0,
            0,
            1,
            8,
            8,
            x,
            x + 1,
            x + 2,
            x + 0x10003,
            x + 0x20002,
            x + 0x20001,
            x + 0x10000,
            x,
        ]);
        records.extend([37, 12, 1, 40, 12, 2]);
    }
    let data = extend_emf(&records);
    assert!(data.len() > 64 * 1024);
    let result = project(&data, false, &|| true).unwrap();
    assert!(result.c.len() < 128);
    assert_eq!(
        result
            .c
            .iter()
            .map(|shape| shape.t.matches('M').count())
            .sum::<usize>(),
        501
    );
    assert!(result.c.iter().all(|shape| shape.t.len() <= 8192));
    assert!(!allows_size(data.len() as u64, true));
    assert!(!allows_size(96 * 1024 + 1, false));

    let overlap = [91, 48, 0, 0, 0, 0, 1, 3, 3, 0x10001, 0x10008, 0x80008];
    assert_eq!(
        project(&extend_emf(&overlap), false, &|| true)
            .unwrap()
            .c
            .len(),
        2
    );
    assert!(project(&extend_emf(&overlap.repeat(128)), false, &|| true).is_none());
    assert!(project(&extend_emf(&[19, 12, 1].repeat(3072)), false, &|| true).is_none());
}

#[test]
fn office_emf_paints_a_clip_only_when_the_rectangle_covers_it() {
    let clip = |right, mode| {
        let records = [
            95,
            52,
            2,
            44,
            0,
            44,
            0,
            5,
            0,
            0,
            0,
            0,
            0,
            37,
            12,
            2, // PS_NULL
            90,
            44,
            0,
            0,
            0,
            0,
            1,
            2,
            2,
            0,
            0x40004, // invisible polyline
            33,
            8,
            59,
            8,
            27,
            16,
            1,
            1,
            6,
            44,
            0,
            0,
            0,
            0,
            2,
            3,
            1,
            2,
            4,
            60,
            8,
            67,
            12,
            mode, // RGN_AND
            91,
            56,
            0,
            0,
            0,
            0,
            1,
            5,
            5,
            0,
            right,
            right + 0x50000,
            0x50000,
            0,
            34,
            12,
            u32::MAX,
        ];
        project(&extend_emf(&records), false, &|| true)
    };
    let projected = clip(4, 1).unwrap();
    assert_eq!(projected.c[1].t, "M1 1L3 1L2 4");
    assert!(clip(2, 1).is_none());
    assert!(clip(4, 2).is_none());
    assert!(project(&extend_emf(&[33, 8]), false, &|| true).is_none());
    assert!(project(&extend_emf(&[34, 12, u32::MAX]), false, &|| true).is_none());
    assert!(project(
        &extend_emf(&[90, 44, 0, 0, 0, 0, 1, 2, 2, 0, 0x40004]),
        false,
        &|| true
    )
    .is_none());
}

fn stroke_emf() -> Vec<u8> {
    let mut data = triangle_emf(&[])[..88].to_vec();
    let mut records: Vec<u32> = Vec::new();
    let mut count = 1u32;
    let mut push = |values: &[u32]| {
        records.extend_from_slice(values);
        count += 1;
    };
    // Opaque multiformat envelope followed by independent EMF artwork.
    push(&[
        70,
        68,
        56,
        u32::from_le_bytes(*b"GDIC"),
        0x4000_0004,
        0,
        0,
        9,
        9,
        1,
        u32::from_le_bytes(*b" FDP"),
        1,
        12,
        44,
        u32::from_le_bytes(*b"%PDF"),
        u32::from_le_bytes(*b"-1.5"),
        u32::from_le_bytes(*b"HIDE"),
    ]);
    push(&[17, 12, 8]);
    push(&[10, 16, 0, 0]);
    push(&[9, 16, 90, 90]);
    push(&[12, 16, 0, 0]);
    push(&[11, 16, 9, 9]);
    push(&[22, 12, 24]);
    push(&[18, 12, 1]);
    push(&[21, 12, 4]);
    push(&[13, 16, 0, 0]);
    push(&[75, 16, 0, 5]);
    push(&[59, 8]);
    push(&[27, 16, 0, 0]);
    push(&[89, 44, 0, 0, 0, 0, 4, 0, 100 << 16, (100 << 16) + 100, 100]);
    push(&[60, 8]);
    push(&[67, 12, 5]);
    push(&[58, 12, 8]);
    push(&[95, 56, 1, 56, 0, 56, 0, 0x12200, 26, 0, 0xd77800, 0, 0, 0]);
    for offset in [10, 20] {
        push(&[37, 12, 1]);
        push(&[59, 8]);
        push(&[27, 16, offset, 20]);
        push(&[89, 32, 0, 0, 0, 0, 1, (40 << 16) + 30]);
        push(&[
            88,
            40,
            0,
            0,
            0,
            0,
            3,
            (42 << 16) + 31,
            (44 << 16) + 33,
            (46 << 16) + 35,
        ]);
        push(&[60, 8]);
        push(&[64, 24, 0, 0, 9, 9]);
        push(&[37, 12, 0x8000_0007]);
    }
    push(&[40, 12, 1]);
    push(&[14, 20, 0, 0, 20]);
    data.extend(records.into_iter().flat_map(u32::to_le_bytes));
    let len = data.len() as u32;
    data[48..52].copy_from_slice(&len.to_le_bytes());
    data[52..56].copy_from_slice(&count.to_le_bytes());
    data
}

#[test]
fn office_emf_discards_the_alternate_document_and_rebuilds_only_static_strokes() {
    let data = stroke_emf();
    let v = project(&data, false, &|| true).unwrap();
    assert_eq!(v.c.len(), 2);
    assert_eq!(v.a["w"], "100");
    for (n, offset) in v.c.iter().zip([10, 20]) {
        assert_eq!(n.t, format!("M{offset} 20L30 40c1 2 3 4 5 6"));
        assert_eq!(n.a["fill"], "none");
        assert_eq!(n.a["stroke"], "#0078d7");
        assert_eq!(n.a["width"], "26");
    }
    let wire = serde_json::to_string(&v).unwrap();
    assert!(!wire.contains("HIDE") && !wire.contains("PDF"));

    for (idx, value) in [
        (8, 64),
        (12, 0),
        (16, 0),
        (32, 100),
        (36, 2),
        (40, 0),
        (44, 2),
        (48, u32::MAX),
        (52, 0),
        (56, 0),
    ] {
        let mut bad = data.clone();
        bad[88 + idx..92 + idx].copy_from_slice(&value.to_le_bytes());
        assert!(project(&bad, false, &|| true).is_none(), "{idx}");
    }

    let mut truncated = data[..88 + 68].to_vec();
    truncated.extend([14u32, 20, 0, 0, 20].into_iter().flat_map(u32::to_le_bytes));
    let len = truncated.len() as u32;
    truncated[48..52].copy_from_slice(&len.to_le_bytes());
    truncated[52..56].copy_from_slice(&3u32.to_le_bytes());
    assert!(project(&truncated, false, &|| true).is_none());
    let mut missing = data.clone();
    missing.drain(88..88 + 68);
    let len = missing.len() as u32;
    missing[48..52].copy_from_slice(&len.to_le_bytes());
    missing[52..56]
        .copy_from_slice(&(u32::from_le_bytes(data[52..56].try_into().unwrap()) - 1).to_le_bytes());
    assert!(project(&missing, false, &|| true).is_none());

    for (kind, field, value) in [
        (89, 36, 1u32),
        (67, 8, 1),
        (95, 28, 5),
        (95, 20, 0),
        (95, 32, 0),
        (95, 48, 1),
        (64, 0, 70),
    ] {
        let mut bad = data.clone();
        let mut at = 88;
        while u32::from_le_bytes(bad[at..at + 4].try_into().unwrap()) != kind {
            at += u32::from_le_bytes(bad[at + 4..at + 8].try_into().unwrap()) as usize;
        }
        bad[at + field..at + field + 4].copy_from_slice(&value.to_le_bytes());
        assert!(project(&bad, false, &|| true).is_none(), "{kind}/{field}");
    }
}
