//! Jelly Holo's ad and tracker blocker: a thin layer over adblock-rust that
//! the app calls (through `jni`) for every request a page makes.

use std::sync::RwLock;

use adblock::lists::ParseOptions;
use adblock::request::Request;
use adblock::{Engine, FilterSet};

#[cfg(feature = "legacy-jni")]
mod jni;
pub mod remux;

/// Parse filter lists (EasyList syntax) and return the engine in its saved
/// form, ready for [`Blocker::load`].
pub fn compile(lists: &[&str]) -> Vec<u8> {
    let mut set = FilterSet::new(false);
    for list in lists {
        set.add_filter_list(popups_as_pages(list), ParseOptions::default());
    }
    Engine::new_with_filter_set(set).serialize()
}

/// Convert filter lists (EasyList/EasyPrivacy syntax) into Apple WebKit
/// `WKContentRuleList` JSON chunks (each kept safely under WebKit's per-list
/// rule limit). Network rules go into native C++ WebKit content blocking;
/// first-party document loads are exempted at the end of every chunk.
#[cfg(feature = "content-blocking")]
pub fn compile_content_blocking(lists: &[&str]) -> Vec<String> {
    use adblock::content_blocking::{ignore_previous_fp_documents, CbRule, CbType};

    let mut set = FilterSet::new(true);
    for list in lists {
        set.add_filter_list(list.to_string(), ParseOptions::default());
    }
    let Ok((rules, _used)) = set.into_content_blocking() else {
        return Vec::new();
    };

    // Separate blocking rules from ignore-previous-rules exceptions, keeping
    // only WebKit-safe ASCII rules (non-ASCII triggers fail WKContentRuleListStore).
    let mut block_rules: Vec<CbRule> = Vec::with_capacity(rules.len());
    let mut ignore_rules: Vec<CbRule> = Vec::new();
    for rule in rules {
        if !rule_is_webkit_safe(&rule) {
            continue;
        }
        if matches!(rule.action.typ, CbType::IgnorePreviousRules) {
            ignore_rules.push(rule);
        } else {
            block_rules.push(rule);
        }
    }
    if block_rules.is_empty() {
        return Vec::new();
    }

    // Keep each chunk well below Apple's 150k rule ceiling (and safe for older
    // WebKit limits) while appending exceptions + first-party document escape.
    const MAX_TOTAL_PER_LIST: usize = 70_000;
    let tail_len = ignore_rules.len().min(15_000) + 1;
    let block_chunk_size = MAX_TOTAL_PER_LIST.saturating_sub(tail_len).max(10_000);
    let ignore_slice = &ignore_rules[..ignore_rules.len().min(15_000)];
    let fp_doc = ignore_previous_fp_documents();

    let mut out = Vec::new();
    for chunk in block_rules.chunks(block_chunk_size) {
        let mut list: Vec<CbRule> = Vec::with_capacity(chunk.len() + ignore_slice.len() + 1);
        list.extend_from_slice(chunk);
        list.extend_from_slice(ignore_slice);
        list.push(fp_doc.clone());
        if let Ok(json) = serde_json::to_string(&list) {
            out.push(json);
        }
    }
    out
}

#[cfg(feature = "content-blocking")]
fn rule_is_webkit_safe(rule: &adblock::content_blocking::CbRule) -> bool {
    let t = &rule.trigger;
    if t.url_filter.is_empty() || !t.url_filter.is_ascii() {
        return false;
    }
    if let Some(sel) = &rule.action.selector {
        if sel.is_empty() || !sel.is_ascii() {
            return false;
        }
    }
    let domains_ok = |opt: &Option<Vec<String>>| {
        opt.as_ref().is_none_or(|v| {
            !v.is_empty()
                && v.iter()
                    .all(|d| !d.is_empty() && d.is_ascii() && !d.contains(char::is_whitespace))
        })
    };
    domains_ok(&t.if_domain)
        && domains_ok(&t.unless_domain)
        && domains_ok(&t.if_top_url)
        && domains_ok(&t.unless_top_url)
}

/// adblock-rust drops rules marked `$popup` (pop-up windows only). They name
/// the networks that redirect tabs, so they become `$document` rules, which
/// stop whole-page visits and nothing a page loads inside itself. Pop-up
/// exceptions are dropped: as `$document` they would turn blocking off for
/// whole sites.
fn popups_as_pages(list: &str) -> String {
    let mut out = String::with_capacity(list.len());
    for line in list.lines() {
        let rule = line.trim();
        let popup = !rule.starts_with('!')
            && !rule.contains("##")
            && !rule.contains("#@#")
            && rule.rfind('$').is_some_and(|i| rule[i + 1..].split(',').any(|o| o == "popup"));
        if !popup {
            out.push_str(line);
        } else if !rule.starts_with("@@") {
            let i = rule.rfind('$').unwrap_or(rule.len());
            let options: Vec<&str> = rule[i + 1..]
                .split(',')
                .map(|o| if o == "popup" { "document" } else { o })
                .collect();
            out.push_str(&rule[..i]);
            out.push('$');
            out.push_str(&options.join(","));
        }
        out.push('\n');
    }
    out
}

/// The loaded engine, shared by every page-loading thread.
pub struct Blocker {
    engine: RwLock<Option<Engine>>,
}

impl Blocker {
    pub const fn new() -> Blocker {
        Blocker { engine: RwLock::new(None) }
    }

    /// Swap in an engine from its saved form. On failure the current one
    /// stays, so a bad file never turns blocking off.
    pub fn load(&self, bytes: &[u8]) -> bool {
        let mut engine = Engine::default();
        if engine.deserialize(bytes).is_err() {
            return false;
        }
        warm_up(&engine);
        *self.engine.write().unwrap_or_else(|e| e.into_inner()) = Some(engine);
        true
    }

    pub fn is_loaded(&self) -> bool {
        self.engine.read().map(|e| e.is_some()).unwrap_or(false)
    }

    /// Whether a request for `url`, made by the page at `page_url`, should
    /// be dropped. `accept` is the request's Accept header. Anything that
    /// can't be checked is allowed.
    pub fn should_block(&self, url: &str, page_url: &str, accept: &str) -> bool {
        let Ok(guard) = self.engine.read() else { return false };
        let Some(engine) = guard.as_ref() else { return false };
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return false;
        }
        let Ok(request) = Request::new(url, page_url, request_type(url, accept), "GET") else {
            return false;
        };
        engine.check_network_request(&request).should_block()
    }

    /// Whether the page at `from_url` jumping to `url` (in its own tab, or by
    /// opening a new one) should be stopped: `url` is a known ad or tracker
    /// address. Rules meant only for pop-up windows count too, since the same
    /// networks redirect tabs. Without a real page to jump from, nothing is
    /// stopped.
    pub fn should_block_page(&self, url: &str, from_url: &str) -> bool {
        if !(from_url.starts_with("http://") || from_url.starts_with("https://")) {
            return false;
        }
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return false;
        }
        let Ok(guard) = self.engine.read() else { return false };
        let Some(engine) = guard.as_ref() else { return false };
        ["document", "popup"].iter().any(|kind| {
            Request::new(url, from_url, kind, "GET")
                .map(|r| engine.check_network_request(&r).should_block())
                .unwrap_or(false)
        })
    }

    /// Per-page cosmetic CSS hiding selectors from the loaded filter lists.
    pub fn hide_css(&self, url: &str) -> String {
        let Ok(guard) = self.engine.read() else { return String::new() };
        let Some(engine) = guard.as_ref() else { return String::new() };
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return String::new();
        }
        let mut css = String::new();
        for sel in engine.url_cosmetic_resources(url).hide_selectors {
            if sel.contains(['{', '}', '<']) || sel.is_empty() {
                continue;
            }
            css.push_str(&sel);
            css.push_str("{display:none!important}\n");
        }
        css
    }
}

impl Default for Blocker {
    fn default() -> Self {
        Blocker::new()
    }
}

/// Requests of every kind, run once before an engine is used: the engine
/// sets parts of itself up on first use, which would otherwise land on the
/// first page load.
fn warm_up(engine: &Engine) {
    const PAGE: &str = "https://www.example.com/";
    const URLS: [(&str, &str); 8] = [
        ("https://static.example.net/x.js", "*/*"),
        ("https://ads.example.net/banner.png", "image/webp,*/*"),
        ("https://px.example.net/pixel?id=1&ev=PageView", "*/*"),
        ("https://cdn.example.net/app.css", "text/css,*/*;q=0.1"),
        ("https://securepubads.g.doubleclick.net/tag/js/gpt.js", "*/*"),
        ("https://t.example.net/beacon/track", "*/*"),
        ("https://www.google-analytics.com/g/collect?tid=G-1", "*/*"),
        ("https://www.example.com/api/data.json", "application/json"),
    ];
    for (url, accept) in URLS {
        if let Ok(r) = Request::new(url, PAGE, request_type(url, accept), "GET") {
            engine.check_network_request(&r);
        }
    }
}

/// Elements the user chose to hide ("site##selector" lines, the uBlock /
/// EasyList format), turned into a stylesheet per page.
pub struct ElementRules {
    engine: RwLock<Option<Engine>>,
}

impl ElementRules {
    pub const fn new() -> ElementRules {
        ElementRules { engine: RwLock::new(None) }
    }

    /// Replace all rules with `text`, one rule per line.
    pub fn set(&self, text: &str) {
        let engine = if text.trim().is_empty() {
            None
        } else {
            let mut set = FilterSet::new(false);
            set.add_filter_list(text.to_string(), ParseOptions::default());
            Some(Engine::new_with_filter_set(set))
        };
        *self.engine.write().unwrap_or_else(|e| e.into_inner()) = engine;
    }

    /// The CSS that hides this page's elements: one rule per selector, so a
    /// selector the page's engine can't read only loses itself. Selectors
    /// that could break out of the stylesheet are dropped.
    pub fn hide_css(&self, url: &str) -> String {
        let Ok(guard) = self.engine.read() else { return String::new() };
        let Some(engine) = guard.as_ref() else { return String::new() };
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return String::new();
        }
        let mut css = String::new();
        for sel in engine.url_cosmetic_resources(url).hide_selectors {
            if sel.contains(['{', '}', '<']) {
                continue;
            }
            css.push_str(&sel);
            css.push_str("{display:none!important}\n");
        }
        css
    }
}

impl Default for ElementRules {
    fn default() -> Self {
        ElementRules::new()
    }
}

/// The app's single set of element rules.
pub static ELEMENT_RULES: ElementRules = ElementRules::new();

/// The app's single blocker.
pub static BLOCKER: Blocker = Blocker::new();

/// Best guess at what kind of file a request fetches, in adblock's terms.
/// WebView doesn't say, so the Accept header goes first, then the extension.
pub fn request_type(url: &str, accept: &str) -> &'static str {
    let accept = accept.to_ascii_lowercase();
    if accept.starts_with("text/html") {
        return "subdocument";
    }
    if accept.starts_with("text/css") {
        return "stylesheet";
    }
    if accept.starts_with("image/") {
        return "image";
    }
    if accept.starts_with("video/") || accept.starts_with("audio/") {
        return "media";
    }
    if accept.starts_with("application/json") {
        return "xmlhttprequest";
    }
    let path = url.split(['?', '#']).next().unwrap_or("");
    let file = path.rsplit('/').next().unwrap_or("");
    let ext = file.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "js" | "mjs" => "script",
        "css" => "stylesheet",
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "avif" | "svg" | "ico" => "image",
        "woff" | "woff2" | "ttf" | "otf" => "font",
        "mp4" | "webm" | "m3u8" => "media",
        _ => "other",
    }
}
