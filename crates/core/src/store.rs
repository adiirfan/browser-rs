//! Persistent pure-Rust browser storage: bookmarks, history, downloads,
//! adblock filter lists, element hiding rules, settings, and open tabs.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::url::SearchEngine;

pub const DAY_MS: u64 = 24 * 60 * 60 * 1000;
pub const DEFAULT_EXPIRY_MS: u64 = 7 * DAY_MS;
const MIN_EXPIRY_MS: u64 = DAY_MS;
const MAX_EXPIRY_MS: u64 = 14 * DAY_MS;
const MAX_HISTORY: usize = 2000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bookmark {
    pub id: u64,
    pub title: String,
    pub url: String,
    pub added_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryItem {
    pub title: String,
    pub url: String,
    pub visited_ms: u64,
    pub visits: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DownloadStatus {
    Active,
    Done,
    Failed,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadItem {
    pub id: u64,
    pub filename: String,
    pub url: String,
    pub path: String,
    pub mime: String,
    pub total_bytes: u64,
    pub done_bytes: u64,
    pub status: DownloadStatus,
    pub started_ms: u64,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockListItem {
    pub id: String,
    pub name: String,
    pub url: String,
    pub enabled: bool,
    pub updated_ms: u64,
    pub expires_ms: u64,
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug)]
pub struct SuggestedList {
    pub id: &'static str,
    pub name: &'static str,
    pub url: &'static str,
    pub about: &'static str,
}

pub const SUGGESTED_LISTS: &[SuggestedList] = &[
    SuggestedList {
        id: "easylist",
        name: "EasyList",
        url: "https://easylist.to/easylist/easylist.txt",
        about: "Most ads",
    },
    SuggestedList {
        id: "easyprivacy",
        name: "EasyPrivacy",
        url: "https://easylist.to/easylist/easyprivacy.txt",
        about: "Trackers",
    },
    SuggestedList {
        id: "ublock",
        name: "uBlock filters",
        url: "https://ublockorigin.github.io/uAssets/filters/filters.txt",
        about: "Ads EasyList misses",
    },
    SuggestedList {
        id: "adguard-base",
        name: "AdGuard Base",
        url: "https://filters.adtidy.org/extension/ublock/filters/2.txt",
        about: "Ads (includes EasyList)",
    },
    SuggestedList {
        id: "peter-lowe",
        name: "Peter Lowe's list",
        url: "https://pgl.yoyo.org/adservers/serverlist.php?hostformat=adblockplus&showintro=0&mimetype=plaintext",
        about: "Ad and tracker servers",
    },
    SuggestedList {
        id: "fanboy-annoyance",
        name: "Fanboy's Annoyance",
        url: "https://secure.fanboy.co.nz/fanboy-annoyance.txt",
        about: "Pop-ups & banners",
    },
    SuggestedList {
        id: "easylist-cookie",
        name: "EasyList Cookie",
        url: "https://secure.fanboy.co.nz/fanboy-cookiemonster.txt",
        about: "Cookie banners",
    },
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ElementRule {
    pub host: String,
    pub selector: String,
}

impl ElementRule {
    pub fn to_adblock_line(&self) -> String {
        format!("{}##{}", self.host, self.selector)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserSettings {
    pub search_engine: SearchEngine,
    pub homepage: String,
    pub adblock_enabled: bool,
    pub js_enabled: bool,
    pub third_party_cookies: bool,
    pub force_dark_pages: bool,
    pub desktop_default: bool,
    pub do_not_track: bool,
    pub block_popups: bool,
}

impl Default for BrowserSettings {
    fn default() -> Self {
        Self {
            search_engine: SearchEngine::DuckDuckGo,
            homepage: "https://duckduckgo.com".to_string(),
            adblock_enabled: true,
            js_enabled: true,
            third_party_cookies: false,
            force_dark_pages: false,
            desktop_default: false,
            do_not_track: true,
            block_popups: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedTab {
    pub url: String,
    pub title: String,
    pub desktop_mode: bool,
    /// Position in `saved_tabs` of the tab that opened this one, so back still returns there after a restart.
    #[serde(default)]
    pub opener: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaylistVideo {
    pub title: String,
    pub source_url: String,
    pub page_url: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BrowserStore {
    pub next_id: u64,
    pub total_blocked: u64,
    pub settings: BrowserSettings,
    pub bookmarks: Vec<Bookmark>,
    pub history: Vec<HistoryItem>,
    pub downloads: Vec<DownloadItem>,
    pub block_lists: Vec<BlockListItem>,
    pub element_rules: Vec<ElementRule>,
    pub saved_tabs: Vec<SavedTab>,
    pub saved_active_tab: usize,
    #[serde(default)]
    pub video_playlist: Vec<PlaylistVideo>,
}

impl Default for BrowserStore {
    fn default() -> Self {
        let block_lists = SUGGESTED_LISTS
            .iter()
            .take(2)
            .map(|s| BlockListItem {
                id: s.id.to_string(),
                name: s.name.to_string(),
                url: s.url.to_string(),
                enabled: true,
                updated_ms: 0,
                expires_ms: DEFAULT_EXPIRY_MS,
                error: None,
            })
            .collect();
        let bookmarks = vec![
            Bookmark {
                id: 1,
                title: "DuckDuckGo".into(),
                url: "https://duckduckgo.com".into(),
                added_ms: 0,
            },
            Bookmark {
                id: 2,
                title: "Wikipedia".into(),
                url: "https://en.wikipedia.org".into(),
                added_ms: 0,
            },
            Bookmark {
                id: 3,
                title: "GitHub".into(),
                url: "https://github.com".into(),
                added_ms: 0,
            },
        ];
        Self {
            next_id: 10,
            total_blocked: 0,
            settings: BrowserSettings::default(),
            bookmarks,
            history: Vec::new(),
            downloads: Vec::new(),
            block_lists,
            element_rules: Vec::new(),
            saved_tabs: Vec::new(),
            saved_active_tab: 0,
            video_playlist: Vec::new(),
        }
    }
}

impl BrowserStore {
    pub fn load(dir: &Path) -> Self {
        let path = dir.join("browser_state.json");
        if let Ok(bytes) = std::fs::read(&path) {
            if let Ok(mut store) = serde_json::from_slice::<Self>(&bytes) {
                // Any download that was Active before app exit becomes Cancelled.
                for d in &mut store.downloads {
                    if d.status == DownloadStatus::Active {
                        d.status = DownloadStatus::Cancelled;
                    }
                }
                return store;
            }
        }
        Self::default()
    }

    pub fn save(&self, dir: &Path) {
        let _ = std::fs::create_dir_all(dir);
        let tmp = dir.join("browser_state.json.tmp");
        let dst = dir.join("browser_state.json");
        if let Ok(json) = serde_json::to_vec_pretty(self) {
            if std::fs::write(&tmp, json).is_ok() {
                let _ = std::fs::rename(&tmp, &dst);
            }
        }
    }

    pub fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn is_bookmarked(&self, url: &str) -> bool {
        !url.is_empty() && self.bookmarks.iter().any(|b| b.url == url)
    }

    /// Toggles bookmark for `url`; returns `true` if added, `false` if removed.
    pub fn toggle_bookmark(&mut self, title: &str, url: &str, now_ms: u64) -> bool {
        if let Some(pos) = self.bookmarks.iter().position(|b| b.url == url) {
            self.bookmarks.remove(pos);
            false
        } else {
            let id = self.alloc_id();
            let clean_title = if title.trim().is_empty() { url } else { title.trim() };
            self.bookmarks.insert(
                0,
                Bookmark {
                    id,
                    title: clean_title.to_string(),
                    url: url.to_string(),
                    added_ms: now_ms,
                },
            );
            true
        }
    }

    pub fn add_or_update_bookmark(&mut self, id: Option<u64>, title: &str, url: &str, now_ms: u64) {
        let clean_title = if title.trim().is_empty() { url } else { title.trim() };
        if let Some(id) = id {
            if let Some(b) = self.bookmarks.iter_mut().find(|b| b.id == id) {
                b.title = clean_title.to_string();
                b.url = url.to_string();
                return;
            }
        }
        if let Some(b) = self.bookmarks.iter_mut().find(|b| b.url == url) {
            b.title = clean_title.to_string();
            return;
        }
        let nid = self.alloc_id();
        self.bookmarks.insert(
            0,
            Bookmark {
                id: nid,
                title: clean_title.to_string(),
                url: url.to_string(),
                added_ms: now_ms,
            },
        );
    }

    pub fn delete_bookmark(&mut self, id: u64) {
        self.bookmarks.retain(|b| b.id != id);
    }

    pub fn record_history(&mut self, title: &str, url: &str, now_ms: u64) {
        if url.is_empty() || url == "about:blank" || url.starts_with("data:") {
            return;
        }
        let clean_title = if title.trim().is_empty() { url } else { title.trim() };
        if let Some(pos) = self.history.iter().position(|h| h.url == url) {
            let mut item = self.history.remove(pos);
            item.title = clean_title.to_string();
            item.visited_ms = now_ms;
            item.visits = item.visits.saturating_add(1);
            self.history.insert(0, item);
        } else {
            self.history.insert(
                0,
                HistoryItem {
                    title: clean_title.to_string(),
                    url: url.to_string(),
                    visited_ms: now_ms,
                    visits: 1,
                },
            );
            if self.history.len() > MAX_HISTORY {
                self.history.truncate(MAX_HISTORY);
            }
        }
    }

    pub fn delete_history(&mut self, url: &str) {
        self.history.retain(|h| h.url != url);
    }

    pub fn clear_history(&mut self) {
        self.history.clear();
    }

    pub fn add_element_rule(&mut self, host: &str, selector: &str) -> bool {
        let host = host.trim().to_ascii_lowercase();
        let selector = selector.trim();
        if host.is_empty() || selector.is_empty() || selector.contains(['{', '}', '<', '\n', '\r']) {
            return false;
        }
        if self.element_rules.iter().any(|r| r.host == host && r.selector == selector) {
            return false;
        }
        self.element_rules.insert(0, ElementRule { host, selector: selector.to_string() });
        true
    }

    pub fn remove_element_rule(&mut self, idx: usize) {
        if idx < self.element_rules.len() {
            self.element_rules.remove(idx);
        }
    }

    pub fn element_rules_text(&self) -> String {
        let mut out = String::new();
        for r in &self.element_rules {
            out.push_str(&r.to_adblock_line());
            out.push('\n');
        }
        out
    }

    pub fn sync_element_rules_to_engine(&self) {
        jellyblock::ELEMENT_RULES.set(&self.element_rules_text());
    }

    pub fn toggle_block_list(&mut self, id: &str) -> bool {
        if let Some(item) = self.block_lists.iter_mut().find(|l| l.id == id) {
            item.enabled = !item.enabled;
            return true;
        }
        false
    }

    pub fn add_suggested_list(&mut self, s: &SuggestedList) -> bool {
        if self.block_lists.iter().any(|l| l.url == s.url) {
            return false;
        }
        self.block_lists.push(BlockListItem {
            id: s.id.to_string(),
            name: s.name.to_string(),
            url: s.url.to_string(),
            enabled: true,
            updated_ms: 0,
            expires_ms: DEFAULT_EXPIRY_MS,
            error: None,
        });
        true
    }

    pub fn add_custom_list(&mut self, name: &str, url: &str) -> bool {
        let url = url.trim();
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            return false;
        }
        if self.block_lists.iter().any(|l| l.url == url) {
            return false;
        }
        let id = format!("custom-{}", self.alloc_id());
        let label = if name.trim().is_empty() {
            crate::url::extract_host(url)
        } else {
            name.trim().to_string()
        };
        self.block_lists.push(BlockListItem {
            id,
            name: label,
            url: url.to_string(),
            enabled: true,
            updated_ms: 0,
            expires_ms: DEFAULT_EXPIRY_MS,
            error: None,
        });
        true
    }

    pub fn remove_block_list(&mut self, id: &str) {
        self.block_lists.retain(|l| l.id != id);
    }

    pub fn suggestions_left(&self) -> Vec<&'static SuggestedList> {
        SUGGESTED_LISTS
            .iter()
            .filter(|s| !self.block_lists.iter().any(|l| l.url == s.url))
            .collect()
    }

    pub fn upsert_download(&mut self, item: DownloadItem) {
        if let Some(existing) = self.downloads.iter_mut().find(|d| d.id == item.id) {
            *existing = item;
        } else {
            self.downloads.insert(0, item);
        }
    }

    pub fn delete_download(&mut self, id: u64) {
        self.downloads.retain(|d| d.id != id);
    }
}

/// Extract `! Title: ...` from the first 40 lines of a filter list.
pub fn parse_list_title(text: &str) -> Option<String> {
    list_header(text, "title").filter(|s| !s.is_empty())
}

/// Extract `! Expires: N days|hours` clamped to 1..=14 days.
pub fn parse_list_expiry_ms(text: &str) -> u64 {
    let Some(val) = list_header(text, "expires") else {
        return DEFAULT_EXPIRY_MS;
    };
    let mut num = None::<u64>;
    let mut is_hour = false;
    for tok in val.split_whitespace() {
        if num.is_none() {
            if let Ok(n) = tok.parse::<u64>() {
                num = Some(n);
            }
        } else {
            let low = tok.to_ascii_lowercase();
            if low.starts_with("hour") {
                is_hour = true;
                break;
            }
            if low.starts_with("day") {
                break;
            }
        }
    }
    let Some(n) = num else {
        return DEFAULT_EXPIRY_MS;
    };
    let ms = if is_hour {
        n.saturating_mul(60 * 60 * 1000)
    } else {
        n.saturating_mul(DAY_MS)
    };
    ms.clamp(MIN_EXPIRY_MS, MAX_EXPIRY_MS)
}

fn list_header(text: &str, key: &str) -> Option<String> {
    for line in text.lines().take(40) {
        let t = line.trim();
        let Some(rest) = t.strip_prefix('!') else {
            continue;
        };
        let rest = rest.trim_start();
        if let Some((k, v)) = rest.split_once(':') {
            if k.trim().eq_ignore_ascii_case(key) {
                return Some(v.trim().to_string());
            }
        }
    }
    None
}

/// Reject HTML error pages or empty bodies when downloading filter lists.
pub fn looks_like_filter_list(text: &str) -> bool {
    let start: String = text.trim_start().chars().take(100).collect();
    let low = start.to_ascii_lowercase();
    !low.is_empty() && !low.starts_with("<!doctype") && !low.starts_with("<html")
}

pub fn is_list_due(item: &BlockListItem, now_ms: u64) -> bool {
    item.enabled && (item.updated_ms == 0 || now_ms.saturating_sub(item.updated_ms) >= item.expires_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bookmarks_and_history_dedup() {
        let mut s = BrowserStore::default();
        assert!(s.toggle_bookmark("Rust", "https://www.rust-lang.org", 100));
        assert!(s.is_bookmarked("https://www.rust-lang.org"));
        assert!(!s.toggle_bookmark("Rust", "https://www.rust-lang.org", 200));
        assert!(!s.is_bookmarked("https://www.rust-lang.org"));

        s.record_history("First", "https://example.com", 10);
        s.record_history("Second", "https://example.org", 20);
        s.record_history("First Updated", "https://example.com", 30);
        assert_eq!(s.history.len(), 2);
        assert_eq!(s.history[0].url, "https://example.com");
        assert_eq!(s.history[0].visits, 2);
        assert_eq!(s.history[0].title, "First Updated");
    }

    #[test]
    fn filter_list_headers_and_element_rules() {
        let list = "[Adblock Plus 2.0]\n! Title: My Custom List\n! Expires: 4 days\n||ads.example.com^\n";
        assert_eq!(parse_list_title(list).as_deref(), Some("My Custom List"));
        assert_eq!(parse_list_expiry_ms(list), 4 * DAY_MS);
        assert!(looks_like_filter_list(list));
        assert!(!looks_like_filter_list("<!DOCTYPE html><html>404</html>"));

        let mut s = BrowserStore::default();
        assert!(s.add_element_rule("example.com", "div.cookie-banner"));
        assert!(!s.add_element_rule("example.com", "div.cookie-banner"));
        assert!(!s.add_element_rule("example.com", "div{color:red}"));
        let rules = jellyblock::ElementRules::new();
        rules.set(&s.element_rules_text());
        let css = rules.hide_css("https://example.com/article");
        assert!(css.contains("div.cookie-banner{display:none!important}"));
    }

    #[test]
    fn adblock_compile_and_block() {
        let bytes = jellyblock::compile(&["||doubleclick.net^\n||evil-popup.test^$popup\n"]);
        assert!(jellyblock::BLOCKER.load(&bytes));
        assert!(jellyblock::BLOCKER.should_block(
            "https://ads.doubleclick.net/pixel.js",
            "https://news.example.com/",
            "*/*"
        ));
        assert!(jellyblock::BLOCKER.should_block_page(
            "https://evil-popup.test/promo",
            "https://news.example.com/"
        ));
    }
}
