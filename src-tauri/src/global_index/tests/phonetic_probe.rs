//! Disposable candidate filter. The production matcher still decides every hit.
use super::{Instant, Matcher, SearchFilters};
use pinyin::ToPinyinMulti;

type Row = (usize, u64);

// Both full and initial matches require every query letter to occur in
// some reading or literal. False positives are expected (order, multiplicity).
fn letters(s: &str) -> u64 {
    s.bytes()
        .filter(u8::is_ascii_alphabetic)
        .fold(0, |bits, b| bits | (1 << (b.to_ascii_lowercase() - b'a')))
}

fn signature(name: &str) -> Option<u64> {
    if name.is_ascii() {
        return None;
    }
    let mut bits = letters(name);
    let mut found = false;
    for readings in name.chars().filter_map(|ch| ch.to_pinyin_multi()) {
        found = true;
        for reading in readings {
            bits |= letters(reading.plain());
        }
    }
    found.then_some(bits)
}

fn update(rows: &mut Vec<Row>, id: usize, name: &str) {
    match (rows.binary_search_by_key(&id, |r| r.0), signature(name)) {
        (Ok(i), Some(bits)) => rows[i].1 = bits,
        (Ok(i), None) => {
            rows.remove(i);
        }
        (Err(i), Some(bits)) => rows.insert(i, (id, bits)),
        _ => {}
    }
}

fn build(names: &[String]) -> Vec<Row> {
    names
        .iter()
        .enumerate()
        .filter_map(|(id, name)| Some((id, signature(name)?)))
        .collect()
}

#[test]
#[ignore = "million-name release-mode component measurement"]
fn phonetic_component() {
    let mut names: Vec<_> = (0..1_000_000)
        .map(|id| {
            let stem = match id % 100_000 {
                0 => "重庆Lab",
                n if n % 5 == 0 => "项目报告",
                _ => "memo",
            };
            format!("{stem}-{id}.pdf")
        })
        .collect();
    let start = Instant::now();
    let mut rows = build(&names);
    eprintln!(
        "build_us={} entries={} vec_bytes={} disk_bytes=0",
        start.elapsed().as_micros(),
        rows.len(),
        rows.capacity() * std::mem::size_of::<Row>()
    );
    // Include transitions across the Han boundary and an interior deletion.
    for (op, id, new) in [
        ("add", names.len(), "重庆Lab"),
        ("rename", 501, "重庆Lab"),
        ("rename", 505, "memo"),
        ("rename", 510, "重庆Lab"),
        ("delete", 500, ""),
    ] {
        if id == names.len() {
            names.push(String::new());
        }
        names[id] = new.into();
        let start = Instant::now();
        update(&mut rows, id, new);
        eprintln!("{op} id={id} ns={}", start.elapsed().as_nanos());
    }
    assert_eq!(rows, build(&names));
    for (mode, q) in [
        ("pinyin", "xiangmu"),
        ("initials", "xm"),
        ("pinyin", "chongqingLAB"),
        ("initials", "cqLab"),
        ("pinyin", "zhongqing"),
        ("pinyin", "missing"),
        ("pinyin", "memo"),
    ] {
        let matcher = Matcher::compile(
            q,
            &SearchFilters {
                mode: Some(mode.into()),
                ..Default::default()
            },
        )
        .unwrap();
        let required = letters(q);
        let run = |filtered: bool| {
            let start = Instant::now();
            let mut iter = rows.iter().peekable();
            let mut hits = Vec::new();
            let mut first = None;
            for (id, name) in names.iter().enumerate() {
                if filtered
                    && iter.peek().is_some_and(|r| r.0 == id)
                    && iter.next().unwrap().1 & required != required
                {
                    continue;
                }
                // Synthetic live denial after matching, including the first sparse hit.
                if matcher.matches(name) && id % 7 != 0 {
                    first.get_or_insert_with(|| start.elapsed().as_micros());
                    hits.push(id);
                }
            }
            eprintln!(
                "{mode} {q} filtered={filtered} hits={} first_us={first:?} total_us={}",
                hits.len(),
                start.elapsed().as_micros()
            );
            hits
        };
        let baseline = run(false);
        assert_eq!(baseline, run(true));
        assert_eq!(baseline.is_empty(), q == "missing");
    }
}
