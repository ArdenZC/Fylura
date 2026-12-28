//! Compact list definitions for the currently rendered Word paragraphs.
//! Do not copy picture bullets, unused list templates or raw XML to the renderer.
use super::*;
use std::collections::HashSet;

fn child<'a>(node: &'a Node, kind: &str) -> Option<&'a Node> {
    node.c.iter().find(|n| n.k == kind)
}
fn value<'a>(node: &'a Node, kind: &str) -> Option<&'a str> {
    child(node, kind)?.a.get("val").map(String::as_str)
}
fn referenced_lists(doc: &Node, styles: &[Node]) -> HashSet<String> {
    let by_id: HashMap<_, _> = styles
        .iter()
        .filter(|n| n.k == "style")
        .filter_map(|n| Some((n.a.get("styleId")?.as_str(), n)))
        .collect();
    let mut ids = HashSet::new();
    let mut stack = vec![doc];
    while let Some(n) = stack.pop() {
        stack.extend(&n.c);
        if n.k != "p" {
            continue;
        }
        let props = child(n, "pPr");
        let mut style_id = props.and_then(|p| value(p, "pStyle")).unwrap_or("Normal");
        let mut id = props
            .and_then(|p| child(p, "numPr"))
            .and_then(|n| value(n, "numId"));
        // Match the bounded paragraph style lookup in wordFlow.ts.
        for _ in 0..7 {
            if id.is_some() {
                break;
            }
            let Some(style) = by_id.get(style_id) else {
                break;
            };
            id = child(style, "pPr")
                .and_then(|p| child(p, "numPr"))
                .and_then(|n| value(n, "numId"));
            let Some(parent) = value(style, "basedOn") else {
                break;
            };
            style_id = parent;
        }
        if let Some(list) = id.filter(|v| *v != "0") {
            ids.insert(list.to_owned());
        }
    }
    ids
}

pub(super) fn attach(
    source: &mut Parts<'_, '_>,
    doc: &Node,
    links: &Links,
    styles: &mut Vec<Node>,
) {
    if !links
        .values()
        .any(|(k, p)| k == "numbering" && p == "word/numbering.xml")
    {
        return;
    }
    let ids = referenced_lists(doc, styles);
    if ids.is_empty() {
        return;
    }
    let Some(tree) = (source.read)("word/numbering.xml")
        .and_then(|xml| parse_nodes(&xml, false, false, source.active, Some("numbering")).ok())
    else {
        source.incomplete = true;
        return;
    };
    project_levels(&tree, &ids, styles);
}

fn project_levels(tree: &Node, ids: &HashSet<String>, styles: &mut Vec<Node>) {
    let mut templates = HashMap::new();
    for n in tree.c.iter().filter(|n| n.k == "abstractNum") {
        let Some(id) = n.a.get("abstractNumId") else {
            continue;
        };
        for level in n.c.iter().filter(|c| c.k == "lvl") {
            if let Some(i) = level.a.get("ilvl") {
                templates.insert((id.as_str(), i.as_str()), level);
            }
        }
    }
    for list in tree.c.iter().filter(|n| n.k == "num") {
        let Some(id) = list.a.get("numId").filter(|id| ids.contains(*id)) else {
            continue;
        };
        let Some(base) = value(list, "abstractNumId") else {
            continue;
        };
        for i in ["0", "1", "2", "3", "4", "5", "6", "7", "8"] {
            if styles.len() >= 24_000 {
                return;
            }
            let over = list
                .c
                .iter()
                .find(|n| n.k == "lvlOverride" && n.a.get("ilvl").is_some_and(|v| v == i));
            let Some(level) = over
                .and_then(|n| child(n, "lvl"))
                .or_else(|| templates.get(&(base, i)).copied())
            else {
                continue;
            };
            let format = value(level, "numFmt").unwrap_or("decimal");
            let pattern = value(level, "lvlText").unwrap_or("%1.");
            let start = over
                .and_then(|n| value(n, "startOverride"))
                .or_else(|| value(level, "start"))
                .unwrap_or("1");
            let mut a = HashMap::from([
                ("id".into(), id.clone()),
                ("lvl".into(), i.to_owned()),
                ("type".into(), format.into()),
                ("val".into(), pattern.into()),
                ("start".into(), start.into()),
            ]);
            if let Some(ind) = child(level, "pPr").and_then(|n| child(n, "ind")) {
                for key in ["left", "hanging"] {
                    if let Some(v) = ind.a.get(key) {
                        a.insert(key.into(), v.clone());
                    }
                }
            }
            styles.push(Node {
                k: "numberLevel".into(),
                a,
                ..Default::default()
            });
        }
    }
}

#[test]
fn office_word_numbering_keeps_active_levels_and_start_override() {
    let xml=br#"<w:numbering><w:abstractNum w:abstractNumId="4">
    <w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="upperRoman"/><w:lvlText w:val="%1."/>
    <w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr></w:lvl></w:abstractNum>
    <w:num w:numId="9"><w:abstractNumId w:val="4"/><w:lvlOverride w:ilvl="0"><w:startOverride w:val="3"/></w:lvlOverride></w:num>
    <w:num w:numId="8"><w:abstractNumId w:val="4"/></w:num></w:numbering>"#;
    let tree = parse_nodes(xml, false, false, &|| true, Some("numbering")).unwrap();
    let doc = parse_nodes(br#"<w:document><w:p><w:pPr><w:pStyle w:val="Child"/></w:pPr></w:p>
    <w:p><w:pPr><w:pStyle w:val="Unused"/><w:numPr><w:numId w:val="0"/></w:numPr></w:pPr></w:p></w:document>"#,
        false,false,&||true,None).unwrap();
    let source = parse_nodes(br#"<w:styles><w:style w:styleId="Child"><w:basedOn w:val="Parent"/></w:style>
    <w:style w:styleId="Parent"><w:pPr><w:numPr><w:numId w:val="9"/></w:numPr></w:pPr></w:style>
    <w:style w:styleId="Unused"><w:pPr><w:numPr><w:numId w:val="8"/></w:numPr></w:pPr></w:style></w:styles>"#,
        false,false,&||true,None).unwrap();
    let ids = referenced_lists(&doc, &source.c);
    assert_eq!(ids, HashSet::from(["9".to_owned()]));
    let mut styles = Vec::new();
    project_levels(&tree, &ids, &mut styles);
    assert_eq!(styles.len(), 1);
    let attrs = &styles[0].a;
    assert_eq!(attrs["type"], "upperRoman");
    assert_eq!(attrs["start"], "3");
    assert_eq!(attrs["val"], "%1.");
    assert_eq!(attrs["hanging"], "360");
}
