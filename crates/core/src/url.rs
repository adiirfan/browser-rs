//! URL normalization, host extraction, and search-engine query building.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum SearchEngine {
    #[default]
    DuckDuckGo,
    Google,
    Brave,
    Startpage,
    Bing,
    Wikipedia,
}

impl SearchEngine {
    pub const ALL: [SearchEngine; 6] = [
        SearchEngine::DuckDuckGo,
        SearchEngine::Google,
        SearchEngine::Brave,
        SearchEngine::Startpage,
        SearchEngine::Bing,
        SearchEngine::Wikipedia,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::DuckDuckGo => "DuckDuckGo",
            Self::Google => "Google",
            Self::Brave => "Brave Search",
            Self::Startpage => "Startpage",
            Self::Bing => "Bing",
            Self::Wikipedia => "Wikipedia",
        }
    }

    pub fn search_url(self, query: &str) -> String {
        let q = percent_encode(query.trim());
        match self {
            Self::DuckDuckGo => format!("https://duckduckgo.com/?q={q}"),
            Self::Google => format!("https://www.google.com/search?q={q}"),
            Self::Brave => format!("https://search.brave.com/search?q={q}"),
            Self::Startpage => format!("https://www.startpage.com/do/search?query={q}"),
            Self::Bing => format!("https://www.bing.com/search?q={q}"),
            Self::Wikipedia => format!("https://en.wikipedia.org/w/index.php?search={q}"),
        }
    }

    pub fn suggest_url(self, query: &str) -> Option<String> {
        let q = query.trim();
        if q.is_empty() {
            return None;
        }
        let enc = percent_encode(q);
        Some(match self {
            Self::DuckDuckGo | Self::Brave | Self::Startpage => {
                format!("https://duckduckgo.com/ac/?q={enc}&type=list")
            }
            Self::Google => {
                format!("https://suggestqueries.google.com/complete/search?client=firefox&q={enc}")
            }
            Self::Bing => format!("https://api.bing.com/osjson.aspx?query={enc}"),
            Self::Wikipedia => {
                format!("https://en.wikipedia.org/w/api.php?action=opensearch&search={enc}")
            }
        })
    }

    pub fn next(self) -> Self {
        let idx = Self::ALL.iter().position(|&e| e == self).unwrap_or(0);
        Self::ALL[(idx + 1) % Self::ALL.len()]
    }
}

pub fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 8);
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push('+'),
            _ => {
                const HEX: &[u8; 16] = b"0123456789ABCDEF";
                out.push('%');
                out.push(HEX[(b >> 4) as usize] as char);
                out.push(HEX[(b & 0xF) as usize] as char);
            }
        }
    }
    out
}

pub fn looks_like_url(input: &str) -> bool {
    let s = input.trim();
    if s.is_empty() || s.chars().any(char::is_whitespace) {
        return false;
    }
    let lower = s.to_ascii_lowercase();
    for scheme in ["http://", "https://", "about:", "file://", "data:", "javascript:", "view-source:"] {
        if lower.starts_with(scheme) {
            return true;
        }
    }
    let host_part = s.split(['/', '?', '#']).next().unwrap_or("");
    let host_no_port = host_part.split(':').next().unwrap_or("");
    if host_no_port.eq_ignore_ascii_case("localhost") {
        return true;
    }
    if is_ipv4(host_no_port) {
        return true;
    }
    if let Some((_, tld)) = host_no_port.rsplit_once('.') {
        return !host_no_port.starts_with('.')
            && !host_no_port.contains("..")
            && tld.len() >= 2
            && tld.len() <= 24
            && tld.chars().all(|c| c.is_ascii_alphabetic());
    }
    false
}

fn is_ipv4(host: &str) -> bool {
    let mut count = 0;
    for part in host.split('.') {
        if part.is_empty() || part.parse::<u8>().is_err() {
            return false;
        }
        count += 1;
    }
    count == 4
}

fn is_local_host(host: &str) -> bool {
    let h = host.split(':').next().unwrap_or("").to_ascii_lowercase();
    h == "localhost"
        || h.starts_with("127.")
        || h.starts_with("192.168.")
        || h.starts_with("10.")
        || h.ends_with(".local")
}

/// Turn user input from the URL bar into a navigable URL.
pub fn resolve_input(input: &str, engine: SearchEngine, homepage: &str) -> String {
    let s = input.trim();
    if s.is_empty() {
        return if homepage.trim().is_empty() {
            "https://duckduckgo.com".to_string()
        } else {
            homepage.trim().to_string()
        };
    }
    let lower = s.to_ascii_lowercase();
    for scheme in ["http://", "https://", "about:", "file://", "data:", "javascript:", "view-source:"] {
        if lower.starts_with(scheme) {
            return s.to_string();
        }
    }
    if looks_like_url(s) {
        let host_part = s.split(['/', '?', '#']).next().unwrap_or("");
        if is_local_host(host_part) {
            format!("http://{s}")
        } else {
            format!("https://{s}")
        }
    } else {
        engine.search_url(s)
    }
}

/// Lowercase host without scheme, credentials, port, or path.
pub fn extract_host(url: &str) -> String {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let no_user = authority.rsplit('@').next().unwrap_or(authority);
    let host = if no_user.starts_with('[') {
        no_user.split(']').next().unwrap_or(no_user).trim_start_matches('[')
    } else {
        no_user.split(':').next().unwrap_or(no_user)
    };
    host.to_ascii_lowercase()
}

/// Compact display string for the Holo URL bar.
pub fn display_url(url: &str) -> String {
    if url.is_empty() || url == "about:blank" {
        return String::new();
    }
    let s = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url);
    let s = s.strip_prefix("www.").unwrap_or(s);
    s.trim_end_matches('/').to_string()
}

pub fn is_https(url: &str) -> bool {
    url.starts_with("https://")
}

/// Derive a safe filename for a download from a URL when Content-Disposition is absent.
pub fn filename_from_url(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or("");
    let raw = path.rsplit('/').next().unwrap_or("").trim();
    let cleaned: String = raw
        .chars()
        .filter(|&c| !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        .collect();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        "download.bin".to_string()
    } else {
        cleaned
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_urls_and_queries() {
        assert_eq!(
            resolve_input("example.com", SearchEngine::DuckDuckGo, "https://duckduckgo.com"),
            "https://example.com"
        );
        assert_eq!(
            resolve_input("localhost:8080/test", SearchEngine::DuckDuckGo, ""),
            "http://localhost:8080/test"
        );
        assert_eq!(
            resolve_input("192.168.1.50/admin", SearchEngine::Google, ""),
            "http://192.168.1.50/admin"
        );
        assert_eq!(
            resolve_input("rust opengl android", SearchEngine::DuckDuckGo, ""),
            "https://duckduckgo.com/?q=rust+opengl+android"
        );
        assert_eq!(
            resolve_input("https://github.com/adiirfan/browser-rs", SearchEngine::Google, ""),
            "https://github.com/adiirfan/browser-rs"
        );
    }

    #[test]
    fn host_and_display_extraction() {
        assert_eq!(extract_host("https://www.GitHub.com:443/adiirfan/browser-rs?x=1"), "www.github.com");
        assert_eq!(display_url("https://www.github.com/adiirfan/browser-rs/"), "github.com/adiirfan/browser-rs");
        assert!(is_https("https://example.com"));
        assert!(!is_https("http://example.com"));
        assert_eq!(filename_from_url("https://example.com/files/report.pdf?dl=1"), "report.pdf");
    }
}
