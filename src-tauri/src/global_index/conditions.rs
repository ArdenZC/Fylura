use super::{models::SearchFilters, search::canonical};
use pinyin::ToPinyinMulti;
use regex::{Regex, RegexBuilder};

const INVALID: &str = "global_search_filter_invalid";

pub(super) enum Matcher {
    Literal,
    Pattern(Regex),
    Wildcard(Regex),
    // A disjunction of conjunctions. NOT binds to the following term.
    Groups(Vec<Vec<(String, bool)>>),
    Romanized(String, bool),
}

impl Matcher {
    pub fn compile(query: &str, filters: &SearchFilters) -> Result<Self, String> {
        for (low, high) in [
            (filters.min_size, filters.max_size),
            (filters.created_from, filters.created_to),
            (filters.modified_from, filters.modified_to),
        ] {
            if low.zip(high).is_some_and(|(a, b)| a > b) {
                return Err(INVALID.into());
            }
        }
        if filters.min_size.or(filters.max_size).is_some_and(|v| v < 0)
            || !matches!(filters.kind.as_deref(), None | Some("file" | "directory"))
            || [
                &filters.name,
                &filters.extension,
                &filters.path,
                &filters.source_id,
            ]
            .into_iter()
            .flatten()
            .any(|s| s.trim().is_empty() || s.len() > 2048 || s.contains('\0'))
            || query.contains('\0')
            || query.chars().count() > 512
        {
            return Err(INVALID.into());
        }
        let mode = filters.mode.as_deref().unwrap_or("literal");
        if mode == "literal" || query.is_empty() {
            return Ok(Self::Literal);
        }
        match mode {
            "regex" | "wildcard" => {
                let pattern = if mode == "wildcard" {
                    let body = regex::escape(&canonical::nfc(query))
                        .replace(r"\*", ".*")
                        .replace(r"\?", ".");
                    format!("^{body}$")
                } else {
                    query.to_owned()
                };
                RegexBuilder::new(&pattern)
                    .case_insensitive(true)
                    .size_limit(1 << 20)
                    .dfa_size_limit(1 << 20)
                    .nest_limit(32)
                    .build()
                    .map(if mode == "wildcard" {
                        Self::Wildcard
                    } else {
                        Self::Pattern
                    })
                    .map_err(|_| INVALID.into())
            }
            "terms" | "boolean" => parse_terms(query, mode == "boolean").map(Self::Groups),
            "pinyin" | "initials"
                if (mode == "pinyin" || query.is_ascii()) && query.len() <= 128 =>
            {
                Ok(Self::Romanized(
                    query.to_ascii_lowercase(),
                    mode == "initials",
                ))
            }
            _ => Err(INVALID.into()),
        }
    }

    pub fn matches(&self, name: &str) -> bool {
        match self {
            Self::Literal => true,
            // Regex syntax and explicit character classes retain the original spelling.
            Self::Pattern(re) => re.is_match(name),
            Self::Wildcard(re) => re.is_match(&canonical::nfc(name)),
            Self::Groups(groups) => {
                let name = canonical::key(name);
                groups.iter().any(|terms| {
                    terms
                        .iter()
                        .all(|(word, negated)| name.contains(word) != *negated)
                })
            }
            Self::Romanized(q, initials) => romanized(name, q, *initials),
        }
    }
}

fn parse_terms(query: &str, boolean: bool) -> Result<Vec<Vec<(String, bool)>>, String> {
    let mut groups = Vec::new();
    let mut terms = Vec::new();
    let mut negate = false;
    let mut need_word = true;
    let mut rest = query.trim();
    while !rest.is_empty() {
        let quoted = rest.starts_with('"');
        let (token, tail) = if quoted {
            rest[1..].split_once('"').ok_or(INVALID)?
        } else {
            rest.split_once(char::is_whitespace).unwrap_or((rest, ""))
        };
        rest = tail.trim_start();
        if token.trim().is_empty() {
            return Err(INVALID.into());
        }
        match token {
            "OR" | "AND" if boolean && !quoted => {
                if need_word {
                    return Err(INVALID.into());
                }
                if token == "OR" {
                    groups.push(std::mem::take(&mut terms));
                }
                need_word = true;
            }
            "NOT" if boolean && !quoted => {
                if negate {
                    return Err(INVALID.into());
                }
                negate = true;
                need_word = true;
            }
            _ => {
                terms.push((canonical::key(token), negate));
                negate = false;
                need_word = false;
            }
        }
    }
    if need_word {
        return Err(INVALID.into());
    }
    groups.push(terms);
    Ok(groups)
}

// Track reachable query prefixes instead of constructing the Cartesian
// product of pronunciations. A non-Chinese character consumes itself.
fn romanized(name: &str, query: &str, initials: bool) -> bool {
    if name.is_ascii() && !query.is_empty() {
        return name
            .as_bytes()
            .windows(query.len())
            .any(|part| part.eq_ignore_ascii_case(query.as_bytes()));
    }
    let mut active = [false; 129];
    for ch in name.chars() {
        active[0] = true;
        let mut next = [false; 129];
        let mut advance = |part: &str| {
            for (i, live) in active[..query.len()].iter().enumerate() {
                if *live && query.as_bytes()[i..].starts_with(part.as_bytes()) {
                    next[i + part.len()] = true;
                }
            }
        };
        // Each character consumes a literal, a full reading or its initial.
        // Track byte offsets instead of expanding combinations of polyphones.
        if !initials || ch.is_ascii() {
            advance(ch.to_ascii_lowercase().encode_utf8(&mut [0; 4]));
        }
        if let Some(readings) = ch.to_pinyin_multi() {
            for p in readings {
                let sound = p.plain();
                if !sound.is_empty() {
                    if !initials {
                        advance(sound);
                    }
                    if initials || query.len() > 1 {
                        advance(&sound[..1]);
                    }
                }
            }
        }
        if next[query.len()] {
            return true;
        }
        active = next;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    fn compile(mode: &str, q: &str) -> Result<Matcher, String> {
        Matcher::compile(
            q,
            &SearchFilters {
                mode: Some(mode.into()),
                ..Default::default()
            },
        )
    }
    #[test]
    fn language_and_limits() {
        for (mode, q, name) in [
            ("pinyin", "ChongQingABC", "重庆AbC.txt"),
            ("pinyin", "ChongqABC", "重庆AbC.txt"),
            ("pinyin", "c庆lab", "重庆Lab.txt"),
            ("pinyin", "重qing-XS", "重庆-学生.txt"),
            ("pinyin", "zhong", "重庆"),
            ("initials", "CQA", "重庆A"),
            ("terms", "report \"new york\"", "New York Report"),
            ("wildcard", "file?.PDF", "file1.pdf"),
            ("wildcard", "résum?.pdf", "re\u{301}sume\u{301}.PDF"),
            ("terms", "Re\u{301}sume\u{301}", "résumé.pdf"),
            ("boolean", "é AND NOT draft", "e\u{301}.pdf"),
            ("regex", r"^a[0-9]+", "A33"),
            ("boolean", "Q1 OR Q2 AND NOT old", "q2.txt"),
        ] {
            assert!(compile(mode, q).unwrap().matches(name), "{mode} {q}");
        }
        assert!(!compile("boolean", "Q1 OR Q2 AND NOT old")
            .unwrap()
            .matches("old q2"));
        assert!(compile("boolean", "Q1 OR").is_err());
        assert!(compile("terms", "\"unfinished").is_err());
        assert!(compile("regex", "a{10000000}").is_err());
        assert!(compile("pinyin", &"a".repeat(129)).is_err());
        assert!(!compile("pinyin", "chongq.X").unwrap().matches("重庆-X"));
        assert!(!compile("pinyin", "c").unwrap().matches("重庆"));
        assert!(!compile("initials", "chongq").unwrap().matches("重庆"));
    }
}
