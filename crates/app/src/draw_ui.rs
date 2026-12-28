//! Dark Holo (Android 4.x) OpenGL ES 3.0 UI renderer for Holo Browser v2.0.

#![cfg(any(target_os = "android", target_os = "ios"))]

use browser_core::player::{format_time_ms, RepeatMode};
use browser_core::store::DownloadStatus;
use browser_core::suggestions::SuggestionKind;
use browser_core::ui::{
    BottomMode, BrowserState, ChromeMenuAction, DownloadTab, Overlay, Screen, VideoFormat,
    BOT_BAR_DP, HEADER_DP, TOP_BAR_DP,
};
use browser_core::url::{display_url, is_https};
use browser_draw::batch::Batch;
use browser_draw::{Rect, Rgba};
use browser_platform::fonts::Weight;
use browser_platform::holo;
use browser_platform::render::Renderer;

pub const THUMB_PX: u32 = 256;

const BG: u32 = 0x000000;
const SURFACE: u32 = 0x000000;
const CARD: u32 = 0x141414;
const PILL: u32 = 0x141414;
const BORDER: u32 = 0x2E2E2E;
const DIVIDER: u32 = 0x1C1C1C;
const TEXT: u32 = 0xF0F0F0;
const SUB: u32 = 0x9A9A9A;
const MUTED: u32 = 0x6A6A6A;
const HOLO_BLUE: u32 = 0x33B5E5;
const HOLO_PURPLE: u32 = 0xAA66CC;
const HOLO_PRIVATE_BAR: u32 = 0x3A1F4D;
const HOLO_PRIVATE_BOX: u32 = 0x26142F;
const HOLO_GREEN: u32 = 0x5FB35F;
const HOLO_ORANGE: u32 = 0xFFBB33;
const HOLO_RED: u32 = 0xFF4444;

pub fn draw_frame(
    gl: &browser_platform::GpuCtx,
    r: &mut Renderer,
    batch: &mut Batch,
    st: &mut BrowserState,
) {
    let w = st.width;
    let h = st.height;
    let d = st.density;

    // Base dark canvas: skip on Browsing (live WebView sits transparently underneath!)
    // and on VideoPlayer (OES video pass / opaque black clear sits underneath).
    if st.screen != Screen::Browsing && st.screen != Screen::VideoPlayer {
        batch.rect(Rect::new(0.0, 0.0, w, h), Rgba::hex(BG), 0.0);
    }

    match st.screen {
        Screen::Browsing => draw_browsing_chrome(gl, r, batch, st),
        Screen::UrlEdit => draw_url_edit(gl, r, batch, st),
        Screen::Tabs => draw_tabs_screen(gl, r, batch, st),
        Screen::Bookmarks => draw_bookmarks_screen(gl, r, batch, st),
        Screen::History => draw_history_screen(gl, r, batch, st),
        Screen::Downloads => draw_downloads_screen(gl, r, batch, st),
        Screen::Adblock => draw_adblock_screen(gl, r, batch, st),
        Screen::Settings => draw_settings_screen(gl, r, batch, st),
        Screen::VideoPlayer => draw_video_player_hud(gl, r, batch, st),
    }

    match st.overlay.clone() {
        Overlay::None => {}
        Overlay::Menu => draw_menu_overlay(gl, r, batch, st),
        Overlay::SslInfo => draw_ssl_overlay(gl, r, batch, st),
        Overlay::LinkContext { url, is_image } => {
            draw_link_context_overlay(gl, r, batch, st, &url, is_image)
        }
        Overlay::VideoFormats { loading, title, formats, error, .. } => {
            draw_video_formats_overlay(gl, r, batch, st, loading, &title, &formats, error.as_deref())
        }
    }

    // Toast pill (Holo Android 4.x snackbar at foot of screen)
    if let Some((msg, _)) = &st.toast {
        let em = 13.5 * d;
        let tw = r.measure(msg, em, w - 48.0 * d, Weight::Medium);
        let pw = (tw + 32.0 * d).min(w - 24.0 * d);
        let ph = 38.0 * d;
        let px = (w - pw) * 0.5;
        let py = h - st.bot_ins - st.bot_bar_height_px() - ph - 14.0 * d;
        batch.rect(Rect::new(px, py, pw, ph), Rgba::hex(0x1C1C1C).with_alpha(0.96), 2.0 * d);
        batch.outline(Rect::new(px, py, pw, ph), Rgba::hex(HOLO_BLUE).with_alpha(0.8), 2.0 * d, 1.2 * d);
        let base = py + (ph + r.ascent(em)) * 0.5 - 1.0 * d;
        r.text(gl, batch, msg, px + (pw - tw) * 0.5, base, em, pw - 16.0 * d, Rgba::hex(TEXT), Weight::Medium);
    }
}

fn accent_for(st: &BrowserState) -> u32 {
    if st.active().is_some_and(|t| t.incognito) {
        HOLO_PURPLE
    } else {
        HOLO_BLUE
    }
}

fn draw_browsing_chrome(
    gl: &browser_platform::GpuCtx,
    r: &mut Renderer,
    batch: &mut Batch,
    st: &mut BrowserState,
) {
    let w = st.width;
    let h = st.height;
    let d = st.density;
    let accent = accent_for(st);
    let top_b = st.top_bar_bottom();
    let bot_t = st.bot_bar_top();

    let tab = st.active().cloned();
    let is_incog = tab.as_ref().is_some_and(|t| t.incognito);
    let is_sec = tab.as_ref().is_some_and(|t| is_https(&t.url));
    let blocked = tab.as_ref().map(|t| t.blocked_count).unwrap_or(0);
    let progress = tab.as_ref().map(|t| t.progress).unwrap_or(0);
    let loading = tab.as_ref().is_some_and(|t| t.loading);

    // Classic Early-Chrome Top Toolbar (#000000 OLED Black, #3A1F4D deep purple in Private tab)
    let bar_bg = if is_incog { HOLO_PRIVATE_BAR } else { SURFACE };
    batch.rect(Rect::new(0.0, 0.0, w, top_b), Rgba::hex(bar_bg), 0.0);

    let bar_cy = st.top_ins + TOP_BAR_DP * d * 0.5;

    if let BottomMode::FindInPage { active, total, .. } = &st.bottom_mode {
        let count_txt = if *total > 0 { format!("{active}/{total}") } else { "0/0".into() };
        let em = 11.5 * d;
        let cw = r.measure(&count_txt, em, 54.0 * d, Weight::Medium);
        r.text(
            gl,
            batch,
            &count_txt,
            w - 134.0 * d - cw,
            bar_cy + r.ascent(em) * 0.42,
            em,
            54.0 * d,
            Rgba::hex(HOLO_BLUE),
            Weight::Medium,
        );
        draw_up_down_chevron(batch, w - 114.0 * d, bar_cy, d, true, Rgba::hex(TEXT));
        draw_up_down_chevron(batch, w - 70.0 * d, bar_cy, d, false, Rgba::hex(TEXT));
        draw_x_icon(batch, w - 24.0 * d, bar_cy, 6.5 * d, 2.0 * d, Rgba::hex(TEXT));
    } else {
        // Early-Chrome Omnibox Card (8dp start, 9dp top/bottom, 2dp corners, 1dp border, lock icon inside!)
        let back_w = st.back_btn_width_px();
        if back_w > 0.0 {
            let col = if st.can_go_back() { TEXT } else { MUTED };
            draw_back_arrow(batch, back_w * 0.5 + 2.0 * d, bar_cy, d, Rgba::hex(col));
        }
        let box_x = back_w + if back_w > 0.0 { 2.0 * d } else { 8.0 * d };
        let box_w = (w - 98.0 * d - box_x).max(80.0 * d);
        let box_h = (TOP_BAR_DP - 18.0) * d;
        let box_y = bar_cy - box_h * 0.5;
        let box_fill = if is_incog { HOLO_PRIVATE_BOX } else { PILL };
        let box_stroke = if is_incog { HOLO_PURPLE } else { BORDER };
        batch.rect(Rect::new(box_x, box_y, box_w, box_h), Rgba::hex(box_fill), 2.0 * d);
        batch.outline(Rect::new(box_x, box_y, box_w, box_h), Rgba::hex(box_stroke), 2.0 * d, 1.0 * d);

        // Inside-omnibox security / private shield icon (left side)
        let badge_col = if is_incog {
            HOLO_PURPLE
        } else if is_sec {
            HOLO_GREEN
        } else {
            SUB
        };
        draw_shield_icon(batch, box_x + 17.0 * d, bar_cy, d * 0.9, Rgba::hex(badge_col));
        if blocked > 0 {
            let btxt = if blocked > 99 { "99+".into() } else { blocked.to_string() };
            let em = 8.0 * d;
            let bw = r.measure(&btxt, em, 24.0 * d, Weight::Bold);
            let bx = box_x + 21.0 * d;
            let by = bar_cy + 2.0 * d;
            batch.rect(Rect::new(bx, by, bw + 5.0 * d, 11.5 * d), Rgba::hex(HOLO_BLUE), 2.0 * d);
            r.text(gl, batch, &btxt, bx + 2.5 * d, by + 9.0 * d, em, 24.0 * d, Rgba::hex(0x000000), Weight::Bold);
        }

        // URL text inside Omnibox
        let url_str = st.active_display_url();
        let em = 14.5 * d;
        let txt_col = if tab.as_ref().is_some_and(|t| !t.url.is_empty() && t.url != "about:blank") {
            TEXT
        } else {
            SUB
        };
        let text_x = box_x + 36.0 * d;
        let base = bar_cy + r.ascent(em) * 0.42;
        let shown = if is_incog {
            format!("Private · {url_str}")
        } else {
            url_str
        };
        r.text(gl, batch, &shown, text_x, base, em, (box_w - 44.0 * d).max(20.0 * d), Rgba::hex(txt_col), Weight::Regular);

        // Tabs counter box [N] (48dp slot: w-96dp .. w-48dp)
        let tab_cx = w - 72.0 * d;
        let box_s = 21.0 * d;
        batch.outline(
            Rect::new(tab_cx - box_s * 0.5, bar_cy - box_s * 0.5, box_s, box_s),
            Rgba::hex(0xDDDDDD),
            2.0 * d,
            1.8 * d,
        );
        let n_str = if st.tabs.len() > 99 { ":D".into() } else { st.tabs.len().to_string() };
        let nem = 11.5 * d;
        let nw = r.measure(&n_str, nem, box_s, Weight::Bold);
        r.text(
            gl,
            batch,
            &n_str,
            tab_cx - nw * 0.5,
            bar_cy + r.ascent(nem) * 0.45,
            nem,
            box_s,
            Rgba::hex(0xDDDDDD),
            Weight::Bold,
        );

        // Overflow menu ⋮ (48dp slot: w-48dp .. w)
        let menu_cx = w - 24.0 * d;
        for dy in [-6.0, 0.0, 6.0] {
            batch.circle(menu_cx, bar_cy + dy * d, 2.0 * d, Rgba::hex(0xDDDDDD));
        }
    }

    // Top bar 1dp divider + Holo Blue loading progress bar
    batch.rect(Rect::new(0.0, top_b - 1.0 * d, w, 1.0 * d), Rgba::hex(DIVIDER), 0.0);
    if loading && progress > 0 && progress < 100 {
        let pw = w * (progress as f32 / 100.0);
        batch.rect(Rect::new(0.0, top_b - 2.5 * d, pw, 2.5 * d), Rgba::hex(accent), 0.0);
    }

    // Bottom navigation inset fill (true black) + Element Picker bar ONLY when active
    if st.bot_ins > 0.5 {
        batch.rect(Rect::new(0.0, h - st.bot_ins, w, st.bot_ins), Rgba::hex(0x000000), 0.0);
    }
    if let BottomMode::ElementPicker { label, has_selection } = st.bottom_mode.clone() {
        batch.rect(Rect::new(0.0, bot_t, w, h - bot_t), Rgba::hex(0x101010), 0.0);
        batch.rect(Rect::new(0.0, bot_t, w, 1.5 * d), Rgba::hex(HOLO_BLUE), 0.0);
        let bcy = bot_t + BOT_BAR_DP * d * 0.5;
        let em = 12.5 * d;
        let max_lw = (w - 224.0 * d).max(40.0 * d);
        r.text(
            gl,
            batch,
            &label,
            12.0 * d,
            bcy + r.ascent(em) * 0.42,
            em,
            max_lw,
            Rgba::hex(if has_selection { HOLO_BLUE } else { SUB }),
            Weight::Medium,
        );
        draw_pill_btn(gl, r, batch, w - 208.0 * d, bcy - 16.0 * d, 38.0 * d, 32.0 * d, "-", PILL, TEXT, d);
        draw_pill_btn(gl, r, batch, w - 164.0 * d, bcy - 16.0 * d, 38.0 * d, 32.0 * d, "+", PILL, TEXT, d);
        let hbg = if has_selection { HOLO_BLUE } else { PILL };
        let hfg = if has_selection { 0x000000 } else { MUTED };
        draw_pill_btn(gl, r, batch, w - 120.0 * d, bcy - 16.0 * d, 64.0 * d, 32.0 * d, "HIDE", hbg, hfg, d);
        draw_x_icon(batch, w - 26.0 * d, bcy, 6.5 * d, 2.0 * d, Rgba::hex(TEXT));
    }
}

fn draw_url_edit(
    gl: &browser_platform::GpuCtx,
    r: &mut Renderer,
    batch: &mut Batch,
    st: &mut BrowserState,
) {
    let w = st.width;
    let h = st.height;
    let d = st.density;
    let top_b = st.top_bar_bottom();
    let bar_cy = st.top_ins + TOP_BAR_DP * d * 0.5;

    let strip_h = 38.0 * d;
    let list_top = top_b + strip_h;
    let row_h = 56.0 * d;
    let total_h = st.suggestions.len() as f32 * row_h;
    st.max_scroll = (total_h - (h - list_top - st.bot_ins)).max(0.0);

    // Draw scrolled suggestion rows first so top bar + search-engine strip overdraw cleanly on top
    for (i, sug) in st.suggestions.iter().enumerate() {
        let ry = list_top + i as f32 * row_h - st.scroll_y;
        if ry + row_h < list_top || ry > h {
            continue;
        }
        let cy = ry + row_h * 0.5;
        let icon_col = match sug.kind {
            SuggestionKind::DirectUrl => HOLO_BLUE,
            SuggestionKind::Bookmark => HOLO_ORANGE,
            SuggestionKind::History => SUB,
            SuggestionKind::Search => HOLO_BLUE,
        };
        match sug.kind {
            SuggestionKind::Bookmark => draw_star_icon(batch, 24.0 * d, cy, d * 0.85, true, Rgba::hex(icon_col)),
            SuggestionKind::Search => holo::magnifier(batch, 24.0 * d, cy, d * 0.85, Rgba::hex(icon_col)),
            SuggestionKind::DirectUrl => draw_globe_icon(batch, 24.0 * d, cy, d * 0.85, Rgba::hex(icon_col)),
            SuggestionKind::History => draw_clock_icon(batch, 24.0 * d, cy, d * 0.85, Rgba::hex(icon_col)),
        }
        let em1 = 15.0 * d;
        let em2 = 12.0 * d;
        r.text(gl, batch, &sug.title, 48.0 * d, ry + 24.0 * d, em1, w - 64.0 * d, Rgba::hex(TEXT), Weight::Regular);
        r.text(gl, batch, &sug.subtitle, 48.0 * d, ry + 43.0 * d, em2, w - 64.0 * d, Rgba::hex(SUB), Weight::Regular);
        batch.rect(Rect::new(48.0 * d, ry + row_h - 1.0 * d, w - 48.0 * d, 1.0 * d), Rgba::hex(DIVIDER), 0.0);
    }

    batch.rect(Rect::new(0.0, 0.0, w, top_b), Rgba::hex(SURFACE), 0.0);
    draw_back_arrow(batch, 23.0 * d, bar_cy, d, Rgba::hex(TEXT));
    draw_chevron(batch, w - 23.0 * d, bar_cy, d, false, Rgba::hex(HOLO_BLUE));
    batch.rect(Rect::new(0.0, top_b - 2.0 * d, w, 2.0 * d), Rgba::hex(HOLO_BLUE), 0.0);

    batch.rect(Rect::new(0.0, top_b, w, strip_h), Rgba::hex(0x131313), 0.0);
    let eng_label = format!("Search engine: {}  (tap to switch)", st.store.settings.search_engine.name());
    let em_s = 12.5 * d;
    r.text(
        gl,
        batch,
        &eng_label,
        14.0 * d,
        top_b + strip_h * 0.5 + r.ascent(em_s) * 0.42,
        em_s,
        w - 28.0 * d,
        Rgba::hex(HOLO_BLUE),
        Weight::Medium,
    );
    batch.rect(Rect::new(0.0, top_b + strip_h - 1.0 * d, w, 1.0 * d), Rgba::hex(DIVIDER), 0.0);
}

fn draw_screen_header(
    gl: &browser_platform::GpuCtx,
    r: &mut Renderer,
    batch: &mut Batch,
    st: &BrowserState,
    title: &str,
    right_action: Option<&str>,
) {
    let w = st.width;
    let d = st.density;
    let hb = st.header_bottom();
    let cy = st.top_ins + HEADER_DP * d * 0.5;
    batch.rect(Rect::new(0.0, 0.0, w, hb), Rgba::hex(SURFACE), 0.0);
    draw_back_arrow(batch, 24.0 * d, cy, d, Rgba::hex(TEXT));
    let em = 18.0 * d;
    r.text(gl, batch, title, 52.0 * d, cy + r.ascent(em) * 0.42, em, w - 160.0 * d, Rgba::hex(TEXT), Weight::Medium);
    if let Some(act) = right_action {
        let aem = 13.0 * d;
        let aw = r.measure(act, aem, 100.0 * d, Weight::Bold);
        r.text(
            gl,
            batch,
            act,
            w - aw - 14.0 * d,
            cy + r.ascent(aem) * 0.42,
            aem,
            100.0 * d,
            Rgba::hex(HOLO_BLUE),
            Weight::Bold,
        );
    }
    batch.rect(Rect::new(0.0, hb - 2.0 * d, w, 2.0 * d), Rgba::hex(HOLO_BLUE), 0.0);
}

fn draw_tabs_screen(
    gl: &browser_platform::GpuCtx,
    r: &mut Renderer,
    batch: &mut Batch,
    st: &mut BrowserState,
) {
    let w = st.width;
    let h = st.height;
    let d = st.density;
    let hb = st.header_bottom();
    let cy = st.top_ins + HEADER_DP * d * 0.5;

    // 2-column grid drawn FIRST so the top header bar overdraws cleanly on top!
    let pad = 12.0 * d;
    let gap = 10.0 * d;
    let card_w = (w - pad * 2.0 - gap) / 2.0;
    let card_h = card_w * 1.18;
    let rows = (st.tabs.len() + 1) / 2;
    let total_h = pad * 2.0 + rows as f32 * (card_h + gap);
    st.max_scroll = (total_h - (h - hb - st.bot_ins)).max(0.0);

    for (idx, tab) in st.tabs.iter().enumerate() {
        let row = idx / 2;
        let col = idx % 2;
        let cx = pad + col as f32 * (card_w + gap);
        let cy_card = hb + pad + row as f32 * (card_h + gap) - st.scroll_y;
        if cy_card + card_h < hb || cy_card > h {
            continue;
        }
        let is_active = idx == st.active_tab;
        let border_col = if is_active {
            if tab.incognito { HOLO_PURPLE } else { HOLO_BLUE }
        } else {
            BORDER
        };
        let header_h = 36.0 * d;
        batch.rect(Rect::new(cx, cy_card, card_w, card_h), Rgba::hex(CARD), 4.0 * d);
        batch.rect(
            Rect::new(cx, cy_card, card_w, header_h),
            Rgba::hex(if tab.incognito { 0x24192C } else { 0x1F1F1F }),
            4.0 * d,
        );

        // Card title
        let tem = 12.5 * d;
        r.text(
            gl,
            batch,
            tab.display_title(),
            cx + 8.0 * d,
            cy_card + 23.0 * d,
            tem,
            card_w - 40.0 * d,
            Rgba::hex(if tab.incognito { HOLO_PURPLE } else { TEXT }),
            Weight::Medium,
        );
        // Close X
        draw_x_icon(batch, cx + card_w - 18.0 * d, cy_card + 18.0 * d, 5.5 * d, 1.8 * d, Rgba::hex(SUB));

        // Thumbnail preview
        let thumb_rect = Rect::new(cx + 3.0 * d, cy_card + header_h + 2.0 * d, card_w - 6.0 * d, card_h - header_h - 5.0 * d);
        if let Some(uv) = r.icon_uv(&tab.thumb_key()) {
            batch.image(thumb_rect, uv, 2.0 * d, 1.0);
        } else {
            batch.rect(thumb_rect, Rgba::hex(0x121212), 2.0 * d);
            let host = display_url(&tab.url);
            let hem = 11.5 * d;
            let hw = r.measure(&host, hem, thumb_rect.w - 16.0 * d, Weight::Regular);
            r.text(
                gl,
                batch,
                &host,
                thumb_rect.x + (thumb_rect.w - hw) * 0.5,
                thumb_rect.y + thumb_rect.h * 0.5,
                hem,
                thumb_rect.w - 16.0 * d,
                Rgba::hex(SUB),
                Weight::Regular,
            );
        }

        batch.outline(
            Rect::new(cx, cy_card, card_w, card_h),
            Rgba::hex(border_col),
            4.0 * d,
            if is_active { 2.2 * d } else { 1.0 * d },
        );
    }

    // Top Header drawn LAST to cleanly mask scrolled cards sliding underneath
    batch.rect(Rect::new(0.0, 0.0, w, hb), Rgba::hex(SURFACE), 0.0);
    draw_back_arrow(batch, 24.0 * d, cy, d, Rgba::hex(TEXT));
    let title = format!("Tabs ({})", st.tabs.len());
    let em = 17.5 * d;
    r.text(gl, batch, &title, 50.0 * d, cy + r.ascent(em) * 0.42, em, w - 260.0 * d, Rgba::hex(TEXT), Weight::Medium);

    draw_pill_btn(gl, r, batch, w - 212.0 * d, cy - 15.0 * d, 76.0 * d, 30.0 * d, "+ PRIV", 0x261B2E, HOLO_PURPLE, d);
    draw_pill_btn(gl, r, batch, w - 130.0 * d, cy - 15.0 * d, 62.0 * d, 30.0 * d, "+ TAB", 0x152730, HOLO_BLUE, d);
    draw_pill_btn(gl, r, batch, w - 62.0 * d, cy - 15.0 * d, 52.0 * d, 30.0 * d, "ALL", PILL, SUB, d);
    batch.rect(Rect::new(0.0, hb - 2.0 * d, w, 2.0 * d), Rgba::hex(HOLO_BLUE), 0.0);
}

fn draw_bookmarks_screen(
    gl: &browser_platform::GpuCtx,
    r: &mut Renderer,
    batch: &mut Batch,
    st: &mut BrowserState,
) {
    let w = st.width;
    let h = st.height;
    let d = st.density;
    let hb = st.header_bottom();
    if st.store.bookmarks.is_empty() {
        draw_empty_state(gl, r, batch, st, "No bookmarks yet", "Tap the star in the Chrome menu to save pages");
        draw_screen_header(gl, r, batch, st, "Bookmarks", Some("+ ADD"));
        return;
    }

    let row_h = 62.0 * d;
    st.max_scroll = (st.store.bookmarks.len() as f32 * row_h - (h - hb - st.bot_ins)).max(0.0);
    for (i, b) in st.store.bookmarks.iter().enumerate() {
        let ry = hb + i as f32 * row_h - st.scroll_y;
        if ry + row_h < hb || ry > h {
            continue;
        }
        let cy = ry + row_h * 0.5;
        draw_star_icon(batch, 24.0 * d, cy, d * 0.85, true, Rgba::hex(HOLO_BLUE));
        r.text(gl, batch, &b.title, 48.0 * d, ry + 26.0 * d, 15.0 * d, w - 144.0 * d, Rgba::hex(TEXT), Weight::Medium);
        r.text(gl, batch, &display_url(&b.url), 48.0 * d, ry + 46.0 * d, 12.0 * d, w - 144.0 * d, Rgba::hex(SUB), Weight::Regular);
        draw_pill_btn(gl, r, batch, w - 90.0 * d, cy - 13.0 * d, 40.0 * d, 26.0 * d, "EDIT", PILL, SUB, d);
        draw_x_icon(batch, w - 24.0 * d, cy, 6.0 * d, 1.8 * d, Rgba::hex(SUB));
        batch.rect(Rect::new(48.0 * d, ry + row_h - 1.0 * d, w - 48.0 * d, 1.0 * d), Rgba::hex(DIVIDER), 0.0);
    }
    draw_screen_header(gl, r, batch, st, "Bookmarks", Some("+ ADD"));
}

fn draw_history_screen(
    gl: &browser_platform::GpuCtx,
    r: &mut Renderer,
    batch: &mut Batch,
    st: &mut BrowserState,
) {
    let w = st.width;
    let h = st.height;
    let d = st.density;
    let hb = st.header_bottom();

    if st.store.history.is_empty() {
        draw_empty_state(gl, r, batch, st, "No browsing history", "Pages visited in normal tabs appear here");
        draw_screen_header(gl, r, batch, st, "History", Some("CLEAR"));
        return;
    }

    let row_h = 62.0 * d;
    st.max_scroll = (st.store.history.len() as f32 * row_h - (h - hb - st.bot_ins)).max(0.0);
    for (i, item) in st.store.history.iter().enumerate() {
        let ry = hb + i as f32 * row_h - st.scroll_y;
        if ry + row_h < hb || ry > h {
            continue;
        }
        let cy = ry + row_h * 0.5;
        draw_clock_icon(batch, 24.0 * d, cy, d * 0.85, Rgba::hex(SUB));
        r.text(gl, batch, &item.title, 48.0 * d, ry + 26.0 * d, 15.0 * d, w - 104.0 * d, Rgba::hex(TEXT), Weight::Regular);
        r.text(gl, batch, &display_url(&item.url), 48.0 * d, ry + 46.0 * d, 12.0 * d, w - 104.0 * d, Rgba::hex(SUB), Weight::Regular);
        draw_x_icon(batch, w - 24.0 * d, cy, 6.0 * d, 1.8 * d, Rgba::hex(SUB));
        batch.rect(Rect::new(48.0 * d, ry + row_h - 1.0 * d, w - 48.0 * d, 1.0 * d), Rgba::hex(DIVIDER), 0.0);
    }
    draw_screen_header(gl, r, batch, st, "History", Some("CLEAR"));
}

fn draw_downloads_screen(
    gl: &browser_platform::GpuCtx,
    r: &mut Renderer,
    batch: &mut Batch,
    st: &mut BrowserState,
) {
    let w = st.width;
    let h = st.height;
    let d = st.density;
    let hb = st.header_bottom();
    let tab_h = 42.0 * d;
    let list_top = hb + tab_h;
    match st.download_tab {
        DownloadTab::Files => {
            if st.store.downloads.is_empty() {
                draw_empty_state(gl, r, batch, st, "No downloaded files", "Web downloads and yt-dlp videos appear here");
            } else {
                let row_h = 68.0 * d;
                st.max_scroll = (st.store.downloads.len() as f32 * row_h - (h - list_top - st.bot_ins)).max(0.0);
                for (i, dl) in st.store.downloads.iter().enumerate() {
                    let ry = list_top + i as f32 * row_h - st.scroll_y;
                    if ry + row_h < list_top || ry > h {
                        continue;
                    }
                    let cy = ry + row_h * 0.5;
                    let status_col = match dl.status {
                        DownloadStatus::Active => HOLO_BLUE,
                        DownloadStatus::Done => HOLO_GREEN,
                        DownloadStatus::Failed => HOLO_RED,
                        DownloadStatus::Cancelled => SUB,
                    };
                    batch.circle(24.0 * d, cy, 6.0 * d, Rgba::hex(status_col));
                    r.text(gl, batch, &dl.filename, 44.0 * d, ry + 26.0 * d, 14.5 * d, w - 96.0 * d, Rgba::hex(TEXT), Weight::Medium);
                    let sub = match dl.status {
                        DownloadStatus::Active => {
                            if dl.total_bytes > 0 {
                                format!("{} / {}", fmt_bytes(dl.done_bytes), fmt_bytes(dl.total_bytes))
                            } else {
                                format!("Downloading... {}", fmt_bytes(dl.done_bytes))
                            }
                        }
                        DownloadStatus::Done => format!("Saved · {}", fmt_bytes(dl.done_bytes.max(dl.total_bytes))),
                        DownloadStatus::Failed => dl.error.clone().unwrap_or_else(|| "Download failed".into()),
                        DownloadStatus::Cancelled => "Cancelled".into(),
                    };
                    r.text(gl, batch, &sub, 44.0 * d, ry + 46.0 * d, 12.0 * d, w - 96.0 * d, Rgba::hex(SUB), Weight::Regular);
                    if dl.status == DownloadStatus::Active && dl.total_bytes > 0 {
                        let pct = (dl.done_bytes as f32 / dl.total_bytes as f32).clamp(0.0, 1.0);
                        let bar_w = w - 96.0 * d;
                        batch.rect(Rect::new(44.0 * d, ry + 54.0 * d, bar_w, 3.0 * d), Rgba::hex(PILL), 1.5 * d);
                        batch.rect(Rect::new(44.0 * d, ry + 54.0 * d, bar_w * pct, 3.0 * d), Rgba::hex(HOLO_BLUE), 1.5 * d);
                    }
                    draw_x_icon(batch, w - 24.0 * d, cy, 6.0 * d, 1.8 * d, Rgba::hex(SUB));
                    batch.rect(Rect::new(44.0 * d, ry + row_h - 1.0 * d, w - 44.0 * d, 1.0 * d), Rgba::hex(DIVIDER), 0.0);
                }
            }
        }
        DownloadTab::Torrents => {
            if st.torrents.is_empty() {
                draw_empty_state(gl, r, batch, st, "No active torrents", "Tap + MAGNET above or open any magnet: link");
            } else {
                let row_h = 84.0 * d;
                st.max_scroll = (st.torrents.len() as f32 * row_h - (h - list_top - st.bot_ins)).max(0.0);
                for (i, t) in st.torrents.iter().enumerate() {
                    let ry = list_top + i as f32 * row_h - st.scroll_y;
                    if ry + row_h < list_top || ry > h {
                        continue;
                    }
                    let cy = ry + row_h * 0.5;
                    let st_col = if t.finished {
                        HOLO_GREEN
                    } else if t.state == "paused" {
                        HOLO_ORANGE
                    } else if t.state == "error" {
                        HOLO_RED
                    } else {
                        HOLO_BLUE
                    };
                    batch.circle(20.0 * d, ry + 26.0 * d, 5.0 * d, Rgba::hex(st_col));
                    let title = if t.name.is_empty() { &t.info_hash } else { &t.name };
                    r.text(gl, batch, title, 34.0 * d, ry + 28.0 * d, 14.0 * d, w - 154.0 * d, Rgba::hex(TEXT), Weight::Medium);
                    let stats_txt = if let Some(err) = &t.error {
                        format!("Error: {err}")
                    } else if t.finished {
                        if t.up_bps > 0 {
                            format!("Seeding · {} · ↑{}/s · {} peers", fmt_bytes(t.total), fmt_bytes(t.up_bps), t.peers)
                        } else {
                            format!("Done · {} · tap to open", fmt_bytes(t.total.max(t.done)))
                        }
                    } else {
                        format!(
                            "{}/{} · ↓{}/s · {} peers",
                            fmt_bytes(t.done),
                            fmt_bytes(t.total),
                            fmt_bytes(t.down_bps),
                            t.peers
                        )
                    };
                    r.text(gl, batch, &stats_txt, 34.0 * d, ry + 48.0 * d, 11.5 * d, w - 154.0 * d, Rgba::hex(SUB), Weight::Regular);
                    let pct = if t.total > 0 { (t.done as f32 / t.total as f32).clamp(0.0, 1.0) } else { 0.0 };
                    let bar_w = w - 158.0 * d;
                    batch.rect(Rect::new(34.0 * d, ry + 60.0 * d, bar_w, 3.5 * d), Rgba::hex(PILL), 1.5 * d);
                    batch.rect(Rect::new(34.0 * d, ry + 60.0 * d, bar_w * pct, 3.5 * d), Rgba::hex(st_col), 1.5 * d);

                    let btn_lbl = if t.state == "paused" { "PLAY" } else { "PAUSE" };
                    draw_pill_btn(gl, r, batch, w - 114.0 * d, cy - 14.0 * d, 62.0 * d, 28.0 * d, btn_lbl, PILL, HOLO_BLUE, d);
                    draw_x_icon(batch, w - 24.0 * d, cy, 6.0 * d, 1.8 * d, Rgba::hex(SUB));
                    batch.rect(Rect::new(34.0 * d, ry + row_h - 1.0 * d, w - 34.0 * d, 1.0 * d), Rgba::hex(DIVIDER), 0.0);
                }
            }
        }
    }

    // Header + segmented 2-tab bar drawn LAST so scrolled rows slide cleanly underneath
    draw_screen_header(gl, r, batch, st, "Downloads", Some("+ MAGNET"));
    batch.rect(Rect::new(0.0, hb, w, tab_h), Rgba::hex(0x131313), 0.0);
    let f_lbl = format!("FILES ({})", st.store.downloads.len());
    let t_lbl = format!("TORRENTS ({})", st.torrents.len());
    let em_t = 12.5 * d;
    let fw = r.measure(&f_lbl, em_t, w * 0.5 - 16.0 * d, Weight::Bold);
    let tw = r.measure(&t_lbl, em_t, w * 0.5 - 16.0 * d, Weight::Bold);
    let f_act = st.download_tab == DownloadTab::Files;
    let ty = hb + tab_h * 0.5 + r.ascent(em_t) * 0.42;
    r.text(gl, batch, &f_lbl, (w * 0.5 - fw) * 0.5, ty, em_t, w * 0.5, Rgba::hex(if f_act { HOLO_BLUE } else { SUB }), Weight::Bold);
    r.text(gl, batch, &t_lbl, w * 0.5 + (w * 0.5 - tw) * 0.5, ty, em_t, w * 0.5, Rgba::hex(if !f_act { HOLO_BLUE } else { SUB }), Weight::Bold);
    batch.rect(Rect::new(0.0, hb + tab_h - 1.0 * d, w, 1.0 * d), Rgba::hex(DIVIDER), 0.0);
    let ul_x = if f_act { 0.0 } else { w * 0.5 };
    batch.rect(Rect::new(ul_x, hb + tab_h - 2.5 * d, w * 0.5, 2.5 * d), Rgba::hex(HOLO_BLUE), 0.0);
}

fn draw_adblock_screen(
    gl: &browser_platform::GpuCtx,
    r: &mut Renderer,
    batch: &mut Batch,
    st: &mut BrowserState,
) {
    let w = st.width;
    let h = st.height;
    let d = st.density;
    let hb = st.header_bottom();
    let act_lbl = if st.blocklist_updating { "UPDATING" } else { "UPDATE" };
    let mut cur = hb - st.scroll_y;

    // Summary Card (84dp)
    let card_h = 72.0 * d;
    batch.rect(Rect::new(12.0 * d, cur + 8.0 * d, w - 24.0 * d, card_h), Rgba::hex(CARD), 4.0 * d);
    batch.outline(Rect::new(12.0 * d, cur + 8.0 * d, w - 24.0 * d, card_h), Rgba::hex(BORDER), 4.0 * d, 1.0 * d);
    let stat_title = format!("{} ads & trackers blocked", st.store.total_blocked);
    r.text(gl, batch, &stat_title, 24.0 * d, cur + 36.0 * d, 15.5 * d, w - 140.0 * d, Rgba::hex(TEXT), Weight::Medium);
    let sub_str = if st.blocklist_updating {
        "Downloading & compiling filter lists..."
    } else if st.blocklist_ready {
        "Rust adblock engine active"
    } else {
        "Tap UPDATE to fetch EasyList & EasyPrivacy"
    };
    r.text(gl, batch, sub_str, 24.0 * d, cur + 58.0 * d, 12.0 * d, w - 140.0 * d, Rgba::hex(SUB), Weight::Regular);
    draw_holo_switch(batch, w - 74.0 * d, cur + 32.0 * d, d, st.store.settings.adblock_enabled);
    cur += 84.0 * d;

    // 2 action buttons (48dp)
    let bw = (w - 34.0 * d) * 0.5;
    draw_pill_btn(gl, r, batch, 12.0 * d, cur + 4.0 * d, bw, 36.0 * d, "PICK ELEMENT", 0x152730, HOLO_BLUE, d);
    draw_pill_btn(gl, r, batch, 22.0 * d + bw, cur + 4.0 * d, bw, 36.0 * d, "+ CUSTOM LIST", PILL, TEXT, d);
    cur += 48.0 * d;

    // Active Filter Lists
    draw_section_hdr(gl, r, batch, cur, w, d, "FILTER LISTS");
    cur += 32.0 * d;
    for l in &st.store.block_lists {
        if cur + 56.0 * d >= hb && cur <= h {
            r.text(gl, batch, &l.name, 16.0 * d, cur + 24.0 * d, 14.5 * d, w - 120.0 * d, Rgba::hex(TEXT), Weight::Medium);
            let info = if let Some(err) = &l.error {
                format!("Error: {err}")
            } else if l.updated_ms > 0 {
                "Compiled & ready".into()
            } else {
                "Pending download".into()
            };
            r.text(gl, batch, &info, 16.0 * d, cur + 43.0 * d, 11.5 * d, w - 120.0 * d, Rgba::hex(SUB), Weight::Regular);
            draw_holo_switch(batch, w - 102.0 * d, cur + 16.0 * d, d, l.enabled);
            draw_x_icon(batch, w - 24.0 * d, cur + 28.0 * d, 5.5 * d, 1.8 * d, Rgba::hex(SUB));
            batch.rect(Rect::new(16.0 * d, cur + 55.0 * d, w - 16.0 * d, 1.0 * d), Rgba::hex(DIVIDER), 0.0);
        }
        cur += 56.0 * d;
    }

    // Suggested Lists
    let suggested = st.store.suggestions_left();
    if !suggested.is_empty() {
        draw_section_hdr(gl, r, batch, cur, w, d, "ADD SUGGESTED LISTS");
        cur += 32.0 * d;
        for s in suggested {
            if cur + 52.0 * d >= hb && cur <= h {
                r.text(gl, batch, s.name, 16.0 * d, cur + 23.0 * d, 14.0 * d, w - 84.0 * d, Rgba::hex(TEXT), Weight::Regular);
                r.text(gl, batch, s.about, 16.0 * d, cur + 41.0 * d, 11.5 * d, w - 84.0 * d, Rgba::hex(SUB), Weight::Regular);
                draw_pill_btn(gl, r, batch, w - 64.0 * d, cur + 12.0 * d, 50.0 * d, 26.0 * d, "+ ADD", PILL, HOLO_BLUE, d);
                batch.rect(Rect::new(16.0 * d, cur + 51.0 * d, w - 16.0 * d, 1.0 * d), Rgba::hex(DIVIDER), 0.0);
            }
            cur += 52.0 * d;
        }
    }

    // Element Hiding Rules
    if !st.store.element_rules.is_empty() {
        draw_section_hdr(gl, r, batch, cur, w, d, "HIDDEN ELEMENTS");
        cur += 32.0 * d;
        for rule in &st.store.element_rules {
            if cur + 52.0 * d >= hb && cur <= h {
                r.text(gl, batch, &rule.host, 16.0 * d, cur + 22.0 * d, 13.5 * d, w - 70.0 * d, Rgba::hex(HOLO_BLUE), Weight::Medium);
                r.text(gl, batch, &rule.selector, 16.0 * d, cur + 41.0 * d, 11.5 * d, w - 70.0 * d, Rgba::hex(SUB), Weight::Regular);
                draw_x_icon(batch, w - 24.0 * d, cur + 26.0 * d, 5.5 * d, 1.8 * d, Rgba::hex(SUB));
                batch.rect(Rect::new(16.0 * d, cur + 51.0 * d, w - 16.0 * d, 1.0 * d), Rgba::hex(DIVIDER), 0.0);
            }
            cur += 52.0 * d;
        }
    }

    let content_h = (cur + st.scroll_y) - hb + 24.0 * d;
    st.max_scroll = (content_h - (h - hb - st.bot_ins)).max(0.0);
    draw_screen_header(gl, r, batch, st, "Adblock", Some(act_lbl));
}

fn draw_settings_screen(
    gl: &browser_platform::GpuCtx,
    r: &mut Renderer,
    batch: &mut Batch,
    st: &mut BrowserState,
) {
    let w = st.width;
    let h = st.height;
    let d = st.density;
    let hb = st.header_bottom();

    let s = &st.store.settings;
        let upd_sub = if st.update_status.is_empty() {
            "Holo Browser v2.2.0 · adiirfan/browser-rs".into()
        } else {
            st.update_status.clone()
        };
        let rows: [(&str, String, Option<bool>); 12] = [
        ("Search engine", format!("{} (tap to switch)", s.search_engine.name()), None),
        ("Homepage", display_url(&s.homepage), None),
        ("Ad & tracker blocker", "Powered by Rust adblock engine".into(), Some(s.adblock_enabled)),
        ("Block ad pop-ups", "Stop ad-network tab redirects".into(), Some(s.block_popups)),
        ("JavaScript", "Allow websites to run scripts".into(), Some(s.js_enabled)),
        ("Third-party cookies", "Allow cross-site cookies".into(), Some(s.third_party_cookies)),
        ("Force dark web pages", "Algorithmic dark mode in WebView".into(), Some(s.force_dark_pages)),
        ("Desktop mode by default", "Request desktop sites for new tabs".into(), Some(s.desktop_default)),
        ("Send Do Not Track", "Include DNT: 1 header on requests".into(), Some(s.do_not_track)),
        ("Clear cache & cookies", "Free cached web files and sessions".into(), None),
        ("Clear browsing history", format!("{} entries saved", st.store.history.len()), None),
        ("Check for updates", upd_sub, None),
    ];

    let row_h = 60.0 * d;
    st.max_scroll = (rows.len() as f32 * row_h - (h - hb - st.bot_ins)).max(0.0);

    for (i, (title, sub, toggle)) in rows.iter().enumerate() {
        let ry = hb + i as f32 * row_h - st.scroll_y;
        if ry + row_h < hb || ry > h {
            continue;
        }
        let max_w = if toggle.is_some() { w - 92.0 * d } else { w - 32.0 * d };
        r.text(gl, batch, title, 16.0 * d, ry + 26.0 * d, 15.0 * d, max_w, Rgba::hex(TEXT), Weight::Medium);
        r.text(gl, batch, sub, 16.0 * d, ry + 46.0 * d, 12.0 * d, max_w, Rgba::hex(SUB), Weight::Regular);
        if let Some(on) = toggle {
            draw_holo_switch(batch, w - 66.0 * d, ry + 18.0 * d, d, *on);
        }
        batch.rect(Rect::new(16.0 * d, ry + row_h - 1.0 * d, w - 16.0 * d, 1.0 * d), Rgba::hex(DIVIDER), 0.0);
    }
    draw_screen_header(gl, r, batch, st, "Settings", None);
}

fn draw_menu_overlay(
    gl: &browser_platform::GpuCtx,
    r: &mut Renderer,
    batch: &mut Batch,
    st: &mut BrowserState,
) {
    let w = st.width;
    let h = st.height;
    let d = st.density;
    let accent = accent_for(st);

    // Subtle translucent scrim over live webpage behind Early-Chrome dropdown panel
    batch.rect(Rect::new(0.0, 0.0, w, h), Rgba::hex(0x000000).with_alpha(0.28), 0.0);

    let items = st.chrome_menu_items();
    let menu_w = (252.0 * d).min(w - 16.0 * d);
    let menu_x = w - menu_w - 6.0 * d;
    let menu_top = st.top_ins + 4.0 * d;
    let row_h = 46.0 * d;
    let content_h = 52.0 * d + items.len() as f32 * row_h;
    let max_h = (h - st.top_ins - st.bot_ins - 12.0 * d).max(120.0 * d);
    let menu_h = content_h.min(max_h);
    let menu_bot = menu_top + menu_h;
    st.max_scroll = (content_h - menu_h).max(0.0);
    st.scroll_y = st.scroll_y.clamp(0.0, st.max_scroll);

    // Panel background + crisp 1dp Holo border (2dp corners)
    batch.rect(Rect::new(menu_x, menu_top, menu_w, menu_h), Rgba::hex(0x101010), 2.0 * d);
    batch.outline(Rect::new(menu_x, menu_top, menu_w, menu_h), Rgba::hex(BORDER), 2.0 * d, 1.0 * d);

    let tab = st.active();
    let can_fwd = tab.is_some_and(|t| t.can_forward);
    let loading = tab.is_some_and(|t| t.loading);
    let bookmarked = tab.is_some_and(|t| st.store.is_bookmarked(&t.url));
    let desktop_on = tab.is_some_and(|t| t.desktop_mode);
    let dark_on = st.store.settings.force_dark_pages;
    let blocked = tab.map(|t| t.blocked_count).unwrap_or(0);

    // Top 52dp Early-Chrome 3-button icon bar: [Forward] | [Star] | [Reload/Stop]
    let bar_y = menu_top - st.scroll_y;
    if bar_y + 52.0 * d > menu_top && bar_y < menu_bot {
        let slot_w = menu_w / 3.0;
        let icy = bar_y + 26.0 * d;
        if icy > menu_top + 6.0 * d && icy < menu_bot - 6.0 * d {
            draw_chevron(batch, menu_x + slot_w * 0.5, icy, d, false, Rgba::hex(if can_fwd { TEXT } else { MUTED }));
            draw_star_icon(batch, menu_x + slot_w * 1.5, icy, d, bookmarked, Rgba::hex(if bookmarked { accent } else { TEXT }));
            if loading {
                draw_x_icon(batch, menu_x + slot_w * 2.5, icy, 6.5 * d, 2.0 * d, Rgba::hex(HOLO_BLUE));
            } else {
                draw_reload_icon(batch, menu_x + slot_w * 2.5, icy, d, Rgba::hex(TEXT));
            }
        }
        let div_top = bar_y.max(menu_top);
        let div_bot = (bar_y + 52.0 * d).min(menu_bot);
        if div_bot > div_top {
            batch.rect(Rect::new(menu_x + slot_w, div_top + 10.0 * d, 1.0 * d, (div_bot - div_top - 20.0 * d).max(0.0)), Rgba::hex(DIVIDER), 0.0);
            batch.rect(Rect::new(menu_x + slot_w * 2.0, div_top + 10.0 * d, 1.0 * d, (div_bot - div_top - 20.0 * d).max(0.0)), Rgba::hex(DIVIDER), 0.0);
        }
        if bar_y + 52.0 * d <= menu_bot {
            batch.rect(Rect::new(menu_x + 1.0 * d, bar_y + 51.0 * d, menu_w - 2.0 * d, 1.0 * d), Rgba::hex(BORDER), 0.0);
        }
    }

    let pl_lbl = if st.store.video_playlist.is_empty() {
        "Video Playlist".to_string()
    } else {
        format!("Video Playlist ({})", st.store.video_playlist.len())
    };
    let tor_lbl = if st.torrents.is_empty() {
        "Torrents".to_string()
    } else {
        format!("Torrents ({})", st.torrents.len())
    };
    let ad_lbl = format!("Adblock ({blocked} blocked)");

    let em = 15.5 * d;
    let row_count = items.len();
    for (i, action) in items.iter().enumerate() {
        let ry = menu_top + 52.0 * d + i as f32 * row_h - st.scroll_y;
        if ry < menu_top || ry + row_h > menu_bot + 1.0 {
            continue;
        }
        let (lbl, col, chk): (&str, u32, Option<bool>) = match action {
            ChromeMenuAction::NewTab => ("New tab", TEXT, None),
            ChromeMenuAction::NewPrivateTab => ("New private tab", HOLO_PURPLE, None),
            ChromeMenuAction::WatchInHoloPlayer => ("Watch in Holo Player", HOLO_BLUE, None),
            ChromeMenuAction::AddToVideoPlaylist => ("Add to Video Playlist", HOLO_BLUE, None),
            ChromeMenuAction::VideoPlaylist => (&pl_lbl, TEXT, None),
            ChromeMenuAction::DownloadVideoYtDlp => ("Download video (yt-dlp)", TEXT, None),
            ChromeMenuAction::Bookmarks => ("Bookmarks", TEXT, None),
            ChromeMenuAction::History => ("History", TEXT, None),
            ChromeMenuAction::Downloads => ("Downloads", TEXT, None),
            ChromeMenuAction::Torrents => (&tor_lbl, TEXT, None),
            ChromeMenuAction::Adblock => (&ad_lbl, SUB, None),
            ChromeMenuAction::Share => ("Share", TEXT, None),
            ChromeMenuAction::FindInPage => ("Find in page", TEXT, None),
            ChromeMenuAction::HidePageElement => ("Hide page element", TEXT, None),
            ChromeMenuAction::DesktopSite => ("Desktop site", TEXT, Some(desktop_on)),
            ChromeMenuAction::DarkPages => ("Dark pages", TEXT, Some(dark_on)),
            ChromeMenuAction::Settings => ("Settings", TEXT, None),
        };
        let max_w = if chk.is_some() { menu_w - 58.0 * d } else { menu_w - 30.0 * d };
        let cy = ry + row_h * 0.5;
        r.text(gl, batch, lbl, menu_x + 16.0 * d, cy + r.ascent(em) * 0.42, em, max_w, Rgba::hex(col), Weight::Regular);
        if let Some(checked) = chk {
            // Classic square Holo checkbox
            let cs = 18.0 * d;
            let cx = menu_x + menu_w - cs - 14.0 * d;
            let cyb = cy - cs * 0.5;
            batch.outline(Rect::new(cx, cyb, cs, cs), Rgba::hex(if checked { HOLO_BLUE } else { 0x777777 }), 1.5 * d, 1.6 * d);
            if checked {
                batch.rect(Rect::new(cx + 4.0 * d, cyb + 4.0 * d, cs - 8.0 * d, cs - 8.0 * d), Rgba::hex(HOLO_BLUE), 1.0 * d);
            }
        }
        if i + 1 < row_count {
            batch.rect(Rect::new(menu_x + 1.0 * d, ry + row_h - 1.0 * d, menu_w - 2.0 * d, 1.0 * d), Rgba::hex(DIVIDER), 0.0);
        }
    }

    // Subtle right-edge scroll thumb if menu scrolls (e.g., landscape)
    if st.max_scroll > 1.0 {
        let track_h = (menu_h - 12.0 * d).max(20.0 * d);
        let frac = (st.scroll_y / st.max_scroll).clamp(0.0, 1.0);
        let th = (track_h * (menu_h / content_h)).clamp(24.0 * d, track_h * 0.6);
        let ty = menu_top + 6.0 * d + frac * (track_h - th);
        batch.rect(Rect::new(menu_x + menu_w - 4.0 * d, ty, 2.5 * d, th), Rgba::hex(HOLO_BLUE).with_alpha(0.7), 1.0 * d);
    }
}

fn draw_video_player_hud(
    gl: &browser_platform::GpuCtx,
    r: &mut Renderer,
    batch: &mut Batch,
    st: &BrowserState,
) {
    let w = st.width;
    let h = st.height;
    let d = st.density;
    let p = &st.player;

    // Loading or error banner in center
    if let Some(err) = &p.error {
        let bw = (w - 48.0 * d).min(380.0 * d);
        let bh = 88.0 * d;
        let bx = (w - bw) * 0.5;
        let by = (h - bh) * 0.5;
        batch.rect(Rect::new(bx, by, bw, bh), Rgba::hex(0x141414).with_alpha(0.92), 3.0 * d);
        batch.outline(Rect::new(bx, by, bw, bh), Rgba::hex(HOLO_RED), 3.0 * d, 1.5 * d);
        r.text(gl, batch, "Holo Video Player", bx + 16.0 * d, by + 30.0 * d, 14.5 * d, bw - 32.0 * d, Rgba::hex(HOLO_RED), Weight::Bold);
        r.text(gl, batch, err, bx + 16.0 * d, by + 56.0 * d, 12.5 * d, bw - 32.0 * d, Rgba::hex(TEXT), Weight::Regular);
    } else if p.loading {
        let msg = if p.source_url.is_empty() {
            "Resolving video stream via yt-dlp..."
        } else {
            "Buffering video in Holo Player..."
        };
        let em = 13.5 * d;
        let mw = r.measure(msg, em, w - 64.0 * d, Weight::Medium);
        let pw = (mw + 36.0 * d).min(w - 32.0 * d);
        let ph = 42.0 * d;
        let px = (w - pw) * 0.5;
        let py = (h - ph) * 0.5;
        batch.rect(Rect::new(px, py, pw, ph), Rgba::hex(0x141414).with_alpha(0.9), 3.0 * d);
        batch.outline(Rect::new(px, py, pw, ph), Rgba::hex(HOLO_BLUE), 3.0 * d, 1.2 * d);
        r.text(gl, batch, msg, px + (pw - mw) * 0.5, py + 26.0 * d, em, pw - 16.0 * d, Rgba::hex(TEXT), Weight::Medium);
    }

    // Gesture feedback pill (top-center)
    if let Some((fb, _)) = &p.feedback {
        let em = 14.0 * d;
        let fw = r.measure(fb, em, w - 64.0 * d, Weight::Bold);
        let pw = fw + 28.0 * d;
        let ph = 34.0 * d;
        let px = (w - pw) * 0.5;
        let py = st.top_ins + 70.0 * d;
        batch.rect(Rect::new(px, py, pw, ph), Rgba::hex(0x0E0E0E).with_alpha(0.86), 3.0 * d);
        batch.outline(Rect::new(px, py, pw, ph), Rgba::hex(HOLO_BLUE), 3.0 * d, 1.2 * d);
        r.text(gl, batch, fb, px + 14.0 * d, py + 22.0 * d, em, pw, Rgba::hex(HOLO_BLUE), Weight::Bold);
    }

    // Visual vertical Dark Holo meter when sliding Brightness (left) or Volume (right)
    if matches!(p.gesture, browser_core::player::PlayerGesture::Brightness | browser_core::player::PlayerGesture::Volume) {
        let is_brt = matches!(p.gesture, browser_core::player::PlayerGesture::Brightness);
        let val = if is_brt { p.brightness } else { p.volume }.clamp(0.0, 1.0);
        let box_w = 46.0 * d;
        let box_h = (h * 0.42).clamp(150.0 * d, 230.0 * d);
        let bx = if is_brt { 26.0 * d } else { w - 26.0 * d - box_w };
        let by = (h - box_h) * 0.5;
        batch.rect(Rect::new(bx, by, box_w, box_h), Rgba::hex(0x0E0E0E).with_alpha(0.88), 4.0 * d);
        batch.outline(Rect::new(bx, by, box_w, box_h), Rgba::hex(HOLO_BLUE), 4.0 * d, 1.3 * d);

        let top_lbl = if is_brt { "BRT" } else { "VOL" };
        let em_l = 10.5 * d;
        let lw = r.measure(top_lbl, em_l, box_w, Weight::Bold);
        r.text(gl, batch, top_lbl, bx + (box_w - lw) * 0.5, by + 18.0 * d, em_l, box_w, Rgba::hex(HOLO_BLUE), Weight::Bold);

        let track_w = 6.0 * d;
        let track_x = bx + (box_w - track_w) * 0.5;
        let track_top = by + 28.0 * d;
        let track_bot = by + box_h - 26.0 * d;
        let track_h = (track_bot - track_top).max(20.0 * d);
        batch.rect(Rect::new(track_x, track_top, track_w, track_h), Rgba::hex(0x303030), 3.0 * d);
        let fill_h = track_h * val;
        if fill_h > 0.5 {
            batch.rect(Rect::new(track_x, track_bot - fill_h, track_w, fill_h), Rgba::hex(HOLO_BLUE), 3.0 * d);
        }

        let pct = format!("{}%", (val * 100.0).round() as i32);
        let pw2 = r.measure(&pct, em_l, box_w, Weight::Bold);
        r.text(gl, batch, &pct, bx + (box_w - pw2) * 0.5, by + box_h - 9.0 * d, em_l, box_w, Rgba::hex(TEXT), Weight::Bold);
    }

    // Slide-over Dark Holo Queue / Playlist drawer
    if p.queue_drawer_open {
        let dw = (300.0 * d).min(w * 0.84);
        let dx = w - dw;
        batch.rect(Rect::new(0.0, 0.0, dx, h), Rgba::hex(0x000000).with_alpha(0.5), 0.0);
        batch.rect(Rect::new(dx, 0.0, dw, h), Rgba::hex(0x0D0D0D).with_alpha(0.96), 0.0);
        batch.rect(Rect::new(dx, 0.0, 2.0 * d, h), Rgba::hex(HOLO_BLUE), 0.0);

        let hdr_y = st.top_ins + 48.0 * d;
        let hdr_lbl = format!("PLAYLIST ({})", p.queue.len());
        r.text(gl, batch, &hdr_lbl, dx + 16.0 * d, st.top_ins + 30.0 * d, 14.0 * d, dw - 32.0 * d, Rgba::hex(HOLO_BLUE), Weight::Bold);
        batch.rect(Rect::new(dx, hdr_y, dw, 1.0 * d), Rgba::hex(BORDER), 0.0);

        let list_top = st.top_ins + 52.0 * d;
        let row_h = 48.0 * d;
        if p.queue.is_empty() {
            r.text(gl, batch, "No items in playlist", dx + 16.0 * d, list_top + 32.0 * d, 13.5 * d, dw - 32.0 * d, Rgba::hex(SUB), Weight::Regular);
        } else {
            for (i, item) in p.queue.iter().enumerate() {
                let ry = list_top + i as f32 * row_h;
                if ry + row_h > h - st.bot_ins { break; }
                let active = i == p.queue_index;
                if active {
                    batch.rect(Rect::new(dx + 4.0 * d, ry + 2.0 * d, dw - 8.0 * d, row_h - 4.0 * d), Rgba::hex(HOLO_BLUE).with_alpha(0.18), 2.0 * d);
                    batch.rect(Rect::new(dx + 4.0 * d, ry + 2.0 * d, 3.0 * d, row_h - 4.0 * d), Rgba::hex(HOLO_BLUE), 0.0);
                }
                let lbl = format!("{}.  {}", i + 1, item.title);
                let tw_max = if p.queue_is_saved_playlist { dw - 52.0 * d } else { dw - 28.0 * d };
                r.text(gl, batch, &lbl, dx + 16.0 * d, ry + 29.0 * d, 13.5 * d, tw_max, Rgba::hex(if active { HOLO_BLUE } else { TEXT }), if active { Weight::Medium } else { Weight::Regular });
                if p.queue_is_saved_playlist {
                    r.text(gl, batch, "×", dx + dw - 26.0 * d, ry + 30.0 * d, 16.0 * d, 20.0 * d, Rgba::hex(SUB), Weight::Regular);
                }
                batch.rect(Rect::new(dx + 12.0 * d, ry + row_h - 1.0 * d, dw - 24.0 * d, 1.0 * d), Rgba::hex(DIVIDER), 0.0);
            }
        }
        return;
    }

    if !p.hud_visible {
        return;
    }

    let top_h = st.top_ins + 56.0 * d;
    let bar_cy = st.top_ins + 28.0 * d;

    if p.locked {
        draw_pill_btn(gl, r, batch, w - 108.0 * d, bar_cy - 16.0 * d, 94.0 * d, 32.0 * d, "UNLOCK", 0x152730, HOLO_BLUE, d);
        return;
    }

    // Top translucent Dark Holo bar: [<-] Full Title [LCK]
    batch.rect(Rect::new(0.0, 0.0, w, top_h), Rgba::hex(0x000000).with_alpha(0.72), 0.0);
    batch.rect(Rect::new(0.0, top_h - 1.5 * d, w, 1.5 * d), Rgba::hex(HOLO_BLUE).with_alpha(0.8), 0.0);
    draw_back_arrow(batch, 24.0 * d, bar_cy, d, Rgba::hex(TEXT));

    let title_max = (w - 118.0 * d).max(60.0 * d);
    let em_t = 15.0 * d;
    r.text(gl, batch, &p.title, 48.0 * d, bar_cy + r.ascent(em_t) * 0.42, em_t, title_max, Rgba::hex(TEXT), Weight::Medium);
    draw_pill_btn(gl, r, batch, w - 56.0 * d, bar_cy - 15.0 * d, 46.0 * d, 30.0 * d, "LCK", PILL, SUB, d);

    // Center transport controls: [|<] [-10s] [PLAY / PAUSE / REPLAY] [+10s] [>|]
    if !p.loading && p.error.is_none() {
        let cx = w * 0.5;
        let cy = h * 0.5;
        let has_queue = p.queue.len() > 1;
        let seek_off = if has_queue { 86.0 * d } else { 100.0 * d };
        let seek_r = if has_queue { 23.0 * d } else { 28.0 * d };
        let em_s = if has_queue { 11.0 * d } else { 12.5 * d };

        // -10s circle
        batch.circle(cx - seek_off, cy, seek_r, Rgba::hex(0x000000).with_alpha(0.65));
        batch.outline(Rect::new(cx - seek_off - seek_r, cy - seek_r, seek_r * 2.0, seek_r * 2.0), Rgba::hex(BORDER), seek_r, 1.2 * d);
        let w_rew = r.measure("-10s", em_s, seek_r * 1.9, Weight::Bold);
        r.text(gl, batch, "-10s", cx - seek_off - w_rew * 0.5, cy + r.ascent(em_s) * 0.42, em_s, seek_r * 1.9, Rgba::hex(TEXT), Weight::Bold);

        // Center Play / Pause / REPLAY circle
        batch.circle(cx, cy, 35.0 * d, Rgba::hex(0x000000).with_alpha(0.75));
        batch.outline(Rect::new(cx - 35.0 * d, cy - 35.0 * d, 70.0 * d, 70.0 * d), Rgba::hex(HOLO_BLUE), 35.0 * d, 2.2 * d);
        if p.completed {
            let em_r = 12.0 * d;
            let rw = r.measure("REPLAY", em_r, 60.0 * d, Weight::Bold);
            r.text(gl, batch, "REPLAY", cx - rw * 0.5, cy + r.ascent(em_r) * 0.45, em_r, 60.0 * d, Rgba::hex(HOLO_BLUE), Weight::Bold);
        } else if p.playing {
            batch.rect(Rect::new(cx - 10.0 * d, cy - 13.0 * d, 6.5 * d, 26.0 * d), Rgba::hex(HOLO_BLUE), 1.5 * d);
            batch.rect(Rect::new(cx + 3.5 * d, cy - 13.0 * d, 6.5 * d, 26.0 * d), Rgba::hex(HOLO_BLUE), 1.5 * d);
        } else {
            holo::triangle(batch, cx - 8.0 * d, cy, 20.0 * d, 26.0 * d, true, Rgba::hex(HOLO_BLUE));
        }

        // +10s circle
        batch.circle(cx + seek_off, cy, seek_r, Rgba::hex(0x000000).with_alpha(0.65));
        batch.outline(Rect::new(cx + seek_off - seek_r, cy - seek_r, seek_r * 2.0, seek_r * 2.0), Rgba::hex(BORDER), seek_r, 1.2 * d);
        let w_fwd = r.measure("+10s", em_s, seek_r * 1.9, Weight::Bold);
        r.text(gl, batch, "+10s", cx + seek_off - w_fwd * 0.5, cy + r.ascent(em_s) * 0.42, em_s, seek_r * 1.9, Rgba::hex(TEXT), Weight::Bold);

        // Prev |< and Next >| circles when in playlist/queue
        if has_queue {
            let qr = 21.0 * d;
            for (ox, lbl) in [(-146.0 * d, "|<"), (146.0 * d, ">|")] {
                batch.circle(cx + ox, cy, qr, Rgba::hex(0x000000).with_alpha(0.68));
                batch.outline(Rect::new(cx + ox - qr, cy - qr, qr * 2.0, qr * 2.0), Rgba::hex(HOLO_BLUE).with_alpha(0.8), qr, 1.2 * d);
                let tw = r.measure(lbl, 12.0 * d, qr * 1.8, Weight::Bold);
                r.text(gl, batch, lbl, cx + ox - tw * 0.5, cy + r.ascent(12.0 * d) * 0.45, 12.0 * d, qr * 1.8, Rgba::hex(HOLO_BLUE), Weight::Bold);
            }
        }
    }

    // Bottom translucent Holo panel: scrubber + 5 action controls
    let bot_h = st.bot_ins + 92.0 * d;
    let bot_top = h - bot_h;
    batch.rect(Rect::new(0.0, bot_top, w, bot_h), Rgba::hex(0x000000).with_alpha(0.76), 0.0);

    let scrub_y = h - st.bot_ins - 64.0 * d;
    let scrub_l = 64.0 * d;
    let scrub_r = w - 64.0 * d;
    let scrub_w = (scrub_r - scrub_l).max(40.0 * d);
    let frac = if p.dur_ms > 0 {
        (p.pos_ms as f32 / p.dur_ms as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };

    let em_tm = 11.5 * d;
    let pos_s = format_time_ms(p.pos_ms);
    let dur_s = format_time_ms(p.dur_ms);
    r.text(gl, batch, &pos_s, 12.0 * d, scrub_y + r.ascent(em_tm) * 0.42, em_tm, 50.0 * d, Rgba::hex(TEXT), Weight::Medium);
    r.text(gl, batch, &dur_s, scrub_r + 10.0 * d, scrub_y + r.ascent(em_tm) * 0.42, em_tm, 50.0 * d, Rgba::hex(SUB), Weight::Medium);

    batch.rect(Rect::new(scrub_l, scrub_y - 2.0 * d, scrub_w, 4.0 * d), Rgba::hex(0x444444), 2.0 * d);
    batch.rect(Rect::new(scrub_l, scrub_y - 2.0 * d, scrub_w * frac, 4.0 * d), Rgba::hex(HOLO_BLUE), 2.0 * d);
    let kx = scrub_l + scrub_w * frac;
    batch.circle(kx, scrub_y, 11.0 * d, Rgba::hex(HOLO_BLUE).with_alpha(0.32));
    batch.circle(kx, scrub_y, 6.0 * d, Rgba::hex(HOLO_BLUE));

    // Bottom 5 action buttons: [1.0x] [FIT] [RPT OFF/1/ALL] [ROT] [LIST]
    let bar_y = h - st.bot_ins - 44.0 * d;
    let slot_w = w / 5.0;
    let sp_lbl = format!("{:.2}x", p.speed).replace(".00x", ".0x").replace("50x", "5x");
    let rpt_lbl = p.repeat_mode.label();
    let list_lbl = if p.queue.len() > 1 {
        format!("LIST {}/{}", p.queue_index + 1, p.queue.len())
    } else if !st.store.video_playlist.is_empty() {
        format!("LIST ({})", st.store.video_playlist.len())
    } else {
        "LIST".to_string()
    };
    let items = [sp_lbl.as_str(), p.aspect.label(), rpt_lbl, "ROTATE", list_lbl.as_str()];
    let p_em = 11.0 * d;
    for (i, lbl) in items.iter().enumerate() {
        let sx = i as f32 * slot_w;
        let tw = r.measure(lbl, p_em, slot_w - 6.0 * d, Weight::Bold);
        let col = if (i == 2 && p.repeat_mode != RepeatMode::Off) || (i == 4 && p.queue.len() > 1) {
            HOLO_BLUE
        } else {
            TEXT
        };
        r.text(gl, batch, lbl, sx + (slot_w - tw) * 0.5, bar_y + 22.0 * d + r.ascent(p_em) * 0.45, p_em, slot_w - 6.0 * d, Rgba::hex(col), Weight::Bold);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_video_formats_overlay(
    gl: &browser_platform::GpuCtx,
    r: &mut Renderer,
    batch: &mut Batch,
    st: &BrowserState,
    loading: bool,
    title: &str,
    formats: &[VideoFormat],
    error: Option<&str>,
) {
    let w = st.width;
    let h = st.height;
    let d = st.density;
    let rows = formats.len().max(1).min(6);
    let sheet_h = (110.0 + rows as f32 * 52.0) * d;
    let top = h - st.bot_ins - sheet_h;

    batch.rect(Rect::new(0.0, 0.0, w, h), Rgba::hex(0x000000).with_alpha(0.72), 0.0);
    batch.rect(Rect::new(0.0, top, w, h - top), Rgba::hex(SURFACE), 0.0);
    batch.rect(Rect::new(0.0, top, w, 2.0 * d), Rgba::hex(HOLO_GREEN), 0.0);

    r.text(gl, batch, "yt-dlp · Download Video", 18.0 * d, top + 28.0 * d, 15.0 * d, w - 36.0 * d, Rgba::hex(HOLO_GREEN), Weight::Bold);
    r.text(gl, batch, title, 18.0 * d, top + 49.0 * d, 12.5 * d, w - 36.0 * d, Rgba::hex(SUB), Weight::Regular);
    batch.rect(Rect::new(0.0, top + 60.0 * d, w, 1.0 * d), Rgba::hex(DIVIDER), 0.0);

    if loading {
        r.text(gl, batch, "Looking for videos on this page...", 18.0 * d, top + 96.0 * d, 13.5 * d, w - 36.0 * d, Rgba::hex(TEXT), Weight::Regular);
        return;
    }
    if let Some(err) = error {
        let (em, max) = (13.5 * d, w - 36.0 * d);
        let mut lines = vec![String::new()];
        for word in err.split_whitespace() {
            let line = lines.last_mut().unwrap();
            let longer = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if line.is_empty() || lines.len() == 3 || r.measure(&longer, em, f32::MAX, Weight::Regular) <= max {
                *lines.last_mut().unwrap() = longer;
            } else {
                lines.push(word.to_string());
            }
        }
        for (i, line) in lines.iter().enumerate() {
            let y = top + (90.0 + i as f32 * 21.0) * d;
            r.text(gl, batch, line, 18.0 * d, y, em, max, Rgba::hex(HOLO_RED), Weight::Regular);
        }
        return;
    }
    for (i, f) in formats.iter().take(6).enumerate() {
        let ry = top + 64.0 * d + i as f32 * 52.0 * d;
        r.text(gl, batch, &f.label, 18.0 * d, ry + 23.0 * d, 14.5 * d, w - 104.0 * d, Rgba::hex(TEXT), Weight::Medium);
        r.text(gl, batch, &f.detail, 18.0 * d, ry + 41.0 * d, 11.5 * d, w - 104.0 * d, Rgba::hex(SUB), Weight::Regular);
        draw_pill_btn(gl, r, batch, w - 82.0 * d, ry + 12.0 * d, 64.0 * d, 28.0 * d, "SAVE", 0x152730, HOLO_BLUE, d);
        batch.rect(Rect::new(16.0 * d, ry + 51.0 * d, w - 32.0 * d, 1.0 * d), Rgba::hex(DIVIDER), 0.0);
    }
}

fn draw_ssl_overlay(
    gl: &browser_platform::GpuCtx,
    r: &mut Renderer,
    batch: &mut Batch,
    st: &BrowserState,
) {
    let w = st.width;
    let h = st.height;
    let d = st.density;
    batch.rect(Rect::new(0.0, 0.0, w, h), Rgba::hex(0x000000).with_alpha(0.72), 0.0);

    let card_w = (w - 32.0 * d).min(420.0 * d);
    let card_h = 316.0 * d;
    let cx = (w - card_w) * 0.5;
    let cy = (h - card_h) * 0.5;

    batch.rect(Rect::new(cx, cy, card_w, card_h), Rgba::hex(SURFACE), 4.0 * d);
    batch.outline(Rect::new(cx, cy, card_w, card_h), Rgba::hex(HOLO_BLUE), 4.0 * d, 1.5 * d);

    let tab = st.active();
    let url = tab.map(|t| t.url.as_str()).unwrap_or("");
    let https = is_https(url);
    let blocked = tab.map(|t| t.blocked_count).unwrap_or(0);
    let ssl = tab.and_then(|t| t.ssl.as_ref());

    let hdr_col = if https { HOLO_GREEN } else { HOLO_ORANGE };
    let hdr_txt = if https { "Connection is secure (HTTPS)" } else { "Connection is not encrypted" };
    r.text(gl, batch, hdr_txt, cx + 18.0 * d, cy + 32.0 * d, 16.0 * d, card_w - 36.0 * d, Rgba::hex(hdr_col), Weight::Medium);
    batch.rect(Rect::new(cx, cy + 46.0 * d, card_w, 1.5 * d), Rgba::hex(HOLO_BLUE), 0.0);

    let host = ssl.map(|s| s.host.as_str()).filter(|s| !s.is_empty()).unwrap_or_else(|| url);
    let issued_to = ssl.map(|s| s.issued_to_cn.as_str()).filter(|s| !s.is_empty()).unwrap_or("—");
    let issued_by = ssl
        .map(|s| {
            if !s.issued_by_o.is_empty() {
                s.issued_by_o.as_str()
            } else {
                s.issued_by_cn.as_str()
            }
        })
        .filter(|s| !s.is_empty())
        .unwrap_or("—");
    let validity = ssl
        .map(|s| {
            if s.valid_from.is_empty() {
                "—".to_string()
            } else {
                format!("{} -> {}", s.valid_from, s.valid_until)
            }
        })
        .unwrap_or_else(|| "—".into());
    let blocked_str = format!("{blocked} blocked on this tab");

    let lines: [(&str, &str); 5] = [
        ("Site", host),
        ("Issued to", issued_to),
        ("Issued by", issued_by),
        ("Validity", &validity),
        ("Adblock", &blocked_str),
    ];
    let mut ly = cy + 72.0 * d;
    for (k, v) in lines {
        r.text(gl, batch, k, cx + 18.0 * d, ly, 11.5 * d, card_w - 36.0 * d, Rgba::hex(HOLO_BLUE), Weight::Bold);
        r.text(gl, batch, v, cx + 18.0 * d, ly + 18.0 * d, 13.5 * d, card_w - 36.0 * d, Rgba::hex(TEXT), Weight::Regular);
        ly += 38.0 * d;
    }

    // Bottom Holo button bar
    let by = cy + card_h - 48.0 * d;
    batch.rect(Rect::new(cx, by, card_w, 1.0 * d), Rgba::hex(DIVIDER), 0.0);
    batch.rect(Rect::new(cx + card_w * 0.5, by, 1.0 * d, 48.0 * d), Rgba::hex(DIVIDER), 0.0);
    let em_b = 14.0 * d;
    let w1 = r.measure("COPY URL", em_b, card_w * 0.5, Weight::Bold);
    let w2 = r.measure("CLOSE", em_b, card_w * 0.5, Weight::Bold);
    r.text(gl, batch, "COPY URL", cx + (card_w * 0.5 - w1) * 0.5, by + 30.0 * d, em_b, card_w * 0.5, Rgba::hex(TEXT), Weight::Bold);
    r.text(gl, batch, "CLOSE", cx + card_w * 0.5 + (card_w * 0.5 - w2) * 0.5, by + 30.0 * d, em_b, card_w * 0.5, Rgba::hex(HOLO_BLUE), Weight::Bold);
}

fn draw_link_context_overlay(
    gl: &browser_platform::GpuCtx,
    r: &mut Renderer,
    batch: &mut Batch,
    st: &BrowserState,
    url: &str,
    is_image: bool,
) {
    let w = st.width;
    let h = st.height;
    let d = st.density;
    let sheet_h = 286.0 * d;
    let top = h - st.bot_ins - sheet_h;

    batch.rect(Rect::new(0.0, 0.0, w, h), Rgba::hex(0x000000).with_alpha(0.68), 0.0);
    batch.rect(Rect::new(0.0, top, w, h - top), Rgba::hex(SURFACE), 0.0);
    batch.rect(Rect::new(0.0, top, w, 2.0 * d), Rgba::hex(HOLO_BLUE), 0.0);

    r.text(gl, batch, &display_url(url), 18.0 * d, top + 30.0 * d, 13.0 * d, w - 36.0 * d, Rgba::hex(HOLO_BLUE), Weight::Medium);
    batch.rect(Rect::new(0.0, top + 46.0 * d, w, 1.0 * d), Rgba::hex(DIVIDER), 0.0);

    let items = [
        "Open in new tab",
        "Open in private tab",
        "Copy link address",
        if is_image { "Download image" } else { "Download link" },
        "Share link",
    ];
    for (i, label) in items.iter().enumerate() {
        let ry = top + 48.0 * d + i as f32 * 46.0 * d;
        r.text(gl, batch, label, 18.0 * d, ry + 29.0 * d, 15.0 * d, w - 36.0 * d, Rgba::hex(TEXT), Weight::Regular);
        batch.rect(Rect::new(16.0 * d, ry + 45.0 * d, w - 32.0 * d, 1.0 * d), Rgba::hex(DIVIDER), 0.0);
    }
}

fn draw_empty_state(
    gl: &browser_platform::GpuCtx,
    r: &mut Renderer,
    batch: &mut Batch,
    st: &BrowserState,
    title: &str,
    sub: &str,
) {
    let w = st.width;
    let h = st.height;
    let d = st.density;
    let cy = h * 0.44;
    let em1 = 17.0 * d;
    let em2 = 13.0 * d;
    let w1 = r.measure(title, em1, w - 48.0 * d, Weight::Medium);
    let w2 = r.measure(sub, em2, w - 48.0 * d, Weight::Regular);
    r.text(gl, batch, title, (w - w1) * 0.5, cy, em1, w - 48.0 * d, Rgba::hex(TEXT), Weight::Medium);
    r.text(gl, batch, sub, (w - w2) * 0.5, cy + 26.0 * d, em2, w - 48.0 * d, Rgba::hex(SUB), Weight::Regular);
}

fn draw_section_hdr(
    gl: &browser_platform::GpuCtx,
    r: &mut Renderer,
    batch: &mut Batch,
    y: f32,
    w: f32,
    d: f32,
    label: &str,
) {
    r.text(gl, batch, label, 16.0 * d, y + 22.0 * d, 11.5 * d, w - 32.0 * d, Rgba::hex(HOLO_BLUE), Weight::Bold);
    batch.rect(Rect::new(16.0 * d, y + 30.0 * d, w - 32.0 * d, 1.5 * d), Rgba::hex(HOLO_BLUE).with_alpha(0.65), 0.0);
}

#[allow(clippy::too_many_arguments)]
fn draw_pill_btn(
    gl: &browser_platform::GpuCtx,
    r: &mut Renderer,
    batch: &mut Batch,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    label: &str,
    bg: u32,
    fg: u32,
    d: f32,
) {
    batch.rect(Rect::new(x, y, w, h), Rgba::hex(bg), 3.0 * d);
    batch.outline(Rect::new(x, y, w, h), Rgba::hex(BORDER), 3.0 * d, 1.0 * d);
    let em = 11.5 * d;
    let tw = r.measure(label, em, w - 6.0 * d, Weight::Bold);
    r.text(gl, batch, label, x + (w - tw) * 0.5, y + (h + r.ascent(em)) * 0.5 - 1.0 * d, em, w - 6.0 * d, Rgba::hex(fg), Weight::Bold);
}

fn draw_holo_switch(batch: &mut Batch, x: f32, y: f32, d: f32, on: bool) {
    let w = 48.0 * d;
    let h = 24.0 * d;
    batch.rect(Rect::new(x, y, w, h), Rgba::hex(0x232323), 3.0 * d);
    batch.outline(Rect::new(x, y, w, h), Rgba::hex(if on { HOLO_BLUE } else { 0x444444 }), 3.0 * d, 1.2 * d);
    let thumb_w = w * 0.52;
    let tx = if on { x + w - thumb_w } else { x };
    batch.rect(
        Rect::new(tx, y, thumb_w, h),
        Rgba::hex(if on { HOLO_BLUE } else { 0x555555 }),
        2.5 * d,
    );
}

// --- Vector Holo Icons ---

fn draw_back_arrow(batch: &mut Batch, cx: f32, cy: f32, d: f32, col: Rgba) {
    let s = 7.0 * d;
    holo::stroke(batch, (cx - s, cy), (cx + s, cy), 2.0 * d, col);
    holo::stroke(batch, (cx - s, cy), (cx - 1.0 * d, cy - s * 0.85), 2.0 * d, col);
    holo::stroke(batch, (cx - s, cy), (cx - 1.0 * d, cy + s * 0.85), 2.0 * d, col);
}

fn draw_chevron(batch: &mut Batch, cx: f32, cy: f32, d: f32, left: bool, col: Rgba) {
    let s = 6.5 * d;
    let dir = if left { 1.0 } else { -1.0 };
    let tip_x = cx - dir * 3.0 * d;
    holo::stroke(batch, (tip_x, cy), (tip_x + dir * s, cy - s), 2.1 * d, col);
    holo::stroke(batch, (tip_x, cy), (tip_x + dir * s, cy + s), 2.1 * d, col);
}

fn draw_up_down_chevron(batch: &mut Batch, cx: f32, cy: f32, d: f32, up: bool, col: Rgba) {
    let s = 5.5 * d;
    let dir = if up { 1.0 } else { -1.0 };
    let tip_y = cy - dir * 2.5 * d;
    holo::stroke(batch, (cx, tip_y), (cx - s, tip_y + dir * s), 2.0 * d, col);
    holo::stroke(batch, (cx, tip_y), (cx + s, tip_y + dir * s), 2.0 * d, col);
}

fn draw_x_icon(batch: &mut Batch, cx: f32, cy: f32, s: f32, stroke: f32, col: Rgba) {
    holo::stroke(batch, (cx - s, cy - s), (cx + s, cy + s), stroke, col);
    holo::stroke(batch, (cx + s, cy - s), (cx - s, cy + s), stroke, col);
}

fn draw_reload_icon(batch: &mut Batch, cx: f32, cy: f32, d: f32, col: Rgba) {
    let rad = 7.5 * d;
    batch.outline(Rect::new(cx - rad, cy - rad, rad * 2.0, rad * 2.0), col, rad, 2.0 * d);
    // Arrow head at top-right
    holo::stroke(batch, (cx + 2.0 * d, cy - rad), (cx + rad + 2.0 * d, cy - rad + 2.5 * d), 2.0 * d, col);
    holo::stroke(batch, (cx + rad + 1.5 * d, cy - rad + 2.5 * d), (cx + rad - 1.5 * d, cy - 2.0 * d), 2.0 * d, col);
}

fn draw_shield_icon(batch: &mut Batch, cx: f32, cy: f32, d: f32, col: Rgba) {
    let w = 13.0 * d;
    let h = 15.0 * d;
    batch.outline(Rect::new(cx - w * 0.5, cy - h * 0.5, w, h * 0.72), col, 2.0 * d, 1.8 * d);
    holo::stroke(batch, (cx - w * 0.5, cy + h * 0.12), (cx, cy + h * 0.52), 1.8 * d, col);
    holo::stroke(batch, (cx + w * 0.5, cy + h * 0.12), (cx, cy + h * 0.52), 1.8 * d, col);
}

fn draw_star_icon(batch: &mut Batch, cx: f32, cy: f32, d: f32, filled: bool, col: Rgba) {
    let r = 8.0 * d;
    if filled {
        batch.circle(cx, cy, 4.8 * d, col);
    }
    let pts: [(f32, f32); 5] = [
        (0.0, -r),
        (r * 0.95, -r * 0.31),
        (r * 0.59, r * 0.81),
        (-r * 0.59, r * 0.81),
        (-r * 0.95, -r * 0.31),
    ];
    for i in 0..5 {
        let a = pts[i];
        let b = pts[(i + 2) % 5];
        holo::stroke(batch, (cx + a.0, cy + a.1), (cx + b.0, cy + b.1), 1.7 * d, col);
    }
}

fn draw_globe_icon(batch: &mut Batch, cx: f32, cy: f32, d: f32, col: Rgba) {
    let r = 8.0 * d;
    batch.outline(Rect::new(cx - r, cy - r, r * 2.0, r * 2.0), col, r, 1.7 * d);
    batch.rect(Rect::new(cx - r, cy - 0.8 * d, r * 2.0, 1.6 * d), col, 0.0);
    batch.outline(Rect::new(cx - r * 0.48, cy - r, r * 0.96, r * 2.0), col, r * 0.48, 1.5 * d);
}

fn draw_clock_icon(batch: &mut Batch, cx: f32, cy: f32, d: f32, col: Rgba) {
    let r = 8.0 * d;
    batch.outline(Rect::new(cx - r, cy - r, r * 2.0, r * 2.0), col, r, 1.7 * d);
    holo::stroke(batch, (cx, cy), (cx, cy - 4.5 * d), 1.7 * d, col);
    holo::stroke(batch, (cx, cy), (cx + 3.8 * d, cy + 2.0 * d), 1.7 * d, col);
}

fn fmt_bytes(b: u64) -> String {
    if b < 1024 {
        format!("{b} B")
    } else if b < 1024 * 1024 {
        format!("{:.1} KB", b as f64 / 1024.0)
    } else if b < 1024 * 1024 * 1024 {
        format!("{:.1} MB", b as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.2} GB", b as f64 / (1024.0 * 1024.0 * 1024.0))
    }
}
