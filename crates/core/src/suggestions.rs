//! Local + remote omnibox suggestions for Holo Browser.

use std::collections::HashSet;

use crate::store::{Bookmark, HistoryItem};
use crate::url::{display_url, looks_like_url, resolve_input, SearchEngine};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SuggestionKind {
    DirectUrl,
    Bookmark,
    History,
    Search,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    pub kind: SuggestionKind,
    pub title: String,
    pub subtitle: String,
    pub target_url: String,
}

pub fn build_suggestions(
    query: &str,
    engine: SearchEngine,
    bookmarks: &[Bookmark],
    history: &[HistoryItem],
    remote: &[String],
) -> Vec<Suggestion> {
    let q = query.trim();
    let ql = q.to_ascii_lowercase();
    let mut out = Vec::with_capacity(10);
    let mut seen: HashSet<String> = HashSet::new();

    if q.is_empty() {
        for b in bookmarks.iter().take(4) {
            if seen.insert(b.url.clone()) {
                out.push(Suggestion {
                    kind: SuggestionKind::Bookmark,
                    title: b.title.clone(),
                    subtitle: display_url(&b.url),
                    target_url: b.url.clone(),
                });
            }
        }
        for h in history.iter().take(6) {
            if out.len() >= 10 {
                break;
            }
            if seen.insert(h.url.clone()) {
                out.push(Suggestion {
                    kind: SuggestionKind::History,
                    title: h.title.clone(),
                    subtitle: display_url(&h.url),
                    target_url: h.url.clone(),
                });
            }
        }
        return out;
    }

    if looks_like_url(q) {
        let resolved = resolve_input(q, engine, "");
        if seen.insert(resolved.clone()) {
            out.push(Suggestion {
                kind: SuggestionKind::DirectUrl,
                title: display_url(&resolved),
                subtitle: "Go to address".to_string(),
                target_url: resolved,
            });
        }
    } else {
        let search = engine.search_url(q);
        seen.insert(ql.clone());
        out.push(Suggestion {
            kind: SuggestionKind::Search,
            title: q.to_string(),
            subtitle: format!("Search with {}", engine.name()),
            target_url: search,
        });
    }

    // Matching bookmarks (up to 3)
    let mut bm_count = 0;
    for b in bookmarks {
        if bm_count >= 3 || out.len() >= 10 {
            break;
        }
        if b.title.to_ascii_lowercase().contains(&ql) || b.url.to_ascii_lowercase().contains(&ql) {
            if seen.insert(b.url.clone()) {
                out.push(Suggestion {
                    kind: SuggestionKind::Bookmark,
                    title: b.title.clone(),
                    subtitle: display_url(&b.url),
                    target_url: b.url.clone(),
                });
                bm_count += 1;
            }
        }
    }

    // Matching history (up to 4)
    let mut hi_count = 0;
    for h in history {
        if hi_count >= 4 || out.len() >= 10 {
            break;
        }
        if h.title.to_ascii_lowercase().contains(&ql) || h.url.to_ascii_lowercase().contains(&ql) {
            if seen.insert(h.url.clone()) {
                out.push(Suggestion {
                    kind: SuggestionKind::History,
                    title: h.title.clone(),
                    subtitle: display_url(&h.url),
                    target_url: h.url.clone(),
                });
                hi_count += 1;
            }
        }
    }

    // Remote autocomplete suggestions
    for r in remote {
        if out.len() >= 10 {
            break;
        }
        let rt = r.trim();
        if rt.is_empty() {
            continue;
        }
        if seen.insert(rt.to_ascii_lowercase()) {
            out.push(Suggestion {
                kind: SuggestionKind::Search,
                title: rt.to_string(),
                subtitle: engine.name().to_string(),
                target_url: engine.search_url(rt),
            });
        }
    }

    out
}

/// Parse OpenSearch JSON autocomplete responses: `["query", ["s1", "s2", ...]]`.
pub fn parse_opensearch_suggestions(body: &str) -> Vec<String> {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(arr) = val.as_array() else {
        return Vec::new();
    };
    let Some(list) = arr.get(1).and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|v| v.as_str().map(|s| s.to_string()))
        .take(6)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggestions_rank_and_parse_opensearch() {
        let bm = vec![Bookmark {
            id: 1,
            title: "Rust Lang".into(),
            url: "https://www.rust-lang.org".into(),
            added_ms: 0,
        }];
        let hi = vec![HistoryItem {
            title: "Rust Book".into(),
            url: "https://doc.rust-lang.org/book/".into(),
            visited_ms: 100,
            visits: 3,
        }];
        let rem = parse_opensearch_suggestions(r#"["rust",["rust lang","rust cargo"]]"#);
        assert_eq!(rem, vec!["rust lang", "rust cargo"]);
        let sugs = build_suggestions("rust", SearchEngine::DuckDuckGo, &bm, &hi, &rem);
        assert_eq!(sugs[0].kind, SuggestionKind::Search);
        assert_eq!(sugs[1].kind, SuggestionKind::Bookmark);
        assert_eq!(sugs[2].kind, SuggestionKind::History);
        assert!(sugs.iter().any(|s| s.title == "rust cargo"));
    }
}
