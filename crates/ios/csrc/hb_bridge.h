#ifndef HB_BRIDGE_H
#define HB_BRIDGE_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

// ---- Rust -> ObjC: Metal renderer ----
void hb_metal_init(uint32_t icons_w, uint32_t icons_h, uint32_t glyphs_w, uint32_t glyphs_h);
void hb_metal_upload_icons(uint32_t x, uint32_t y, uint32_t w, uint32_t h, const uint8_t *rgba);
void hb_metal_grow_icons(uint32_t w, uint32_t old_h, uint32_t new_h);
void hb_metal_upload_glyphs(uint32_t x, uint32_t y, uint32_t w, uint32_t h, const uint8_t *r8);
void hb_metal_draw(const uint8_t *instances, uint32_t count, float screen_w, float screen_h, bool clear);

// ---- Rust -> ObjC: UIKit / WKWebView / AVPlayer host ----
int hb_ios_main(int argc, char **argv);
void hb_host_request_redraw(void);
void hb_host_sync_webview_layout(bool visible, bool interactive, int32_t top_px, int32_t bottom_px);
void hb_host_create_webview(uint64_t tab_id, bool incognito, bool desktop, const char *url);
void hb_host_attach_popup_webview(uint64_t tab_id, uint64_t popup_token, bool incognito, bool desktop);
void hb_host_switch_webview(uint64_t tab_id);
void hb_host_close_webview(uint64_t tab_id);
void hb_host_load_url(uint64_t tab_id, const char *url);
void hb_host_go_back(uint64_t tab_id);
void hb_host_go_forward(uint64_t tab_id);
void hb_host_reload(uint64_t tab_id);
void hb_host_stop_loading(uint64_t tab_id);
void hb_host_set_desktop_mode(uint64_t tab_id, bool enabled);
void hb_host_apply_web_settings(bool js, bool third_party_cookies, bool force_dark, bool do_not_track, bool adblock_enabled);
void hb_host_capture_tab_thumb(uint64_t tab_id);
void hb_host_show_url_input(bool show, const char *initial_text, bool select_all, int32_t top_px, int32_t height_px, int32_t left_px, int32_t right_px);
void hb_host_show_find_input(bool show, const char *initial_text, int32_t top_px, int32_t height_px, int32_t left_px, int32_t right_px);
void hb_host_find_in_page(uint64_t tab_id, const char *query);
void hb_host_find_next(uint64_t tab_id, bool forward);
void hb_host_clear_find(uint64_t tab_id);
void hb_host_start_picker(uint64_t tab_id);
void hb_host_picker_bigger(uint64_t tab_id);
void hb_host_picker_smaller(uint64_t tab_id);
void hb_host_picker_commit(uint64_t tab_id);
void hb_host_stop_picker(uint64_t tab_id);
void hb_host_inject_hide_css(uint64_t tab_id, const char *css);
void hb_host_fetch_suggestions(const char *query, const char *engine_url);
bool hb_host_fetch_url_sync(const char *url, uint8_t **out_data, size_t *out_len);
void hb_host_free_bytes(uint8_t *ptr);
void hb_host_install_content_blockers(const char *const *jsons, size_t count, bool enabled);
void hb_host_start_download(uint64_t id, const char *url, const char *filename, const char *mime, uint64_t blob_token);
void hb_host_open_download(const char *path, const char *mime);
void hb_host_share_text(const char *text);
void hb_host_copy_text(const char *text);
void hb_host_clear_data(bool cache, bool cookies);
void hb_host_show_prompt_dialog(int32_t kind, const char *title, const char *hint1, const char *val1, const char *hint2, const char *val2);
void hb_host_video_cmd(uint64_t tab_id, const char *cmd_json);
void hb_host_player_open(const char *source_url, const char *page_url, const char *title, int64_t start_ms);
void hb_host_player_close(void);
void hb_host_player_toggle_play(void);
void hb_host_player_replay(void);
void hb_host_player_seek_to(int64_t pos_ms);
void hb_host_player_set_speed(float speed);
void hb_host_player_set_brightness(float v);
void hb_host_player_set_volume(float v);
void hb_host_player_toggle_rotate(void);
void hb_host_exit_web_fullscreen(uint64_t tab_id);
const char *hb_host_downloads_dir(void);
void hb_host_set_keep_awake(bool on);
void hb_host_background_done(void);
void hb_host_page_context(uint64_t token, const char *page_url);

// ---- ObjC -> Rust callbacks ----
void hb_rs_init(const char *data_dir, const char *fonts_dir, const char *bundle_dir, float density, float width, float height, float top_ins, float bot_ins);
void hb_rs_resize(float width, float height, float density, float top_ins, float bot_ins);
bool hb_rs_render_frame(void);
void hb_rs_touch(int32_t kind, float x, float y);
void hb_rs_back(void);
void hb_rs_background(void);
void hb_rs_foreground(void);
void hb_rs_page_context(uint64_t token, const char *json);
void hb_rs_open_torrent_file(const char *path);
void hb_rs_open_url(const char *url);
void hb_rs_url_text_changed(const char *text);
void hb_rs_url_submitted(const char *text);
void hb_rs_find_text_changed(const char *text);
void hb_rs_find_results(int32_t active, int32_t total);
void hb_rs_page_started(uint64_t tab_id, const char *url);
void hb_rs_history_updated(uint64_t tab_id, const char *url, bool can_back, bool can_forward);
void hb_rs_page_progress(uint64_t tab_id, int32_t progress);
void hb_rs_page_title(uint64_t tab_id, const char *title);
void hb_rs_page_finished(
    uint64_t tab_id,
    const char *url,
    const char *title,
    bool can_back,
    bool can_forward,
    bool has_ssl,
    const char *ssl_subject,
    const char *ssl_issuer,
    const char *ssl_valid_from,
    const char *ssl_valid_to,
    const char *ssl_sha256
);
void hb_rs_tab_thumb(uint64_t tab_id, const uint8_t *rgba, size_t len);
void hb_rs_open_child_tab(uint64_t parent_tab_id, const char *url);
void hb_rs_open_popup_tab(uint64_t parent_tab_id, uint64_t popup_token);
void hb_rs_close_tab_by_id(uint64_t tab_id);
void hb_rs_long_press_link(const char *url, bool is_image);
void hb_rs_download_requested(const char *url, const char *filename, const char *mime, uint64_t blob_token);
void hb_rs_download_progress(uint64_t id, uint64_t done, uint64_t total, const char *path, int32_t status, const char *err);
void hb_rs_picker_selection(const char *label);
void hb_rs_picker_committed(const char *selector);
void hb_rs_suggestions_loaded(const char *query, const char *body);
void hb_rs_dialog_result(int32_t kind, const char *a, const char *b);
void hb_rs_video_state(uint64_t tab_id, const char *json);
void hb_rs_sniffed_stream(uint64_t tab_id, const char *url);
void hb_rs_player_status(bool playing, int64_t pos_ms, int64_t dur_ms, uint32_t vw, uint32_t vh, const char *err);
void hb_rs_player_completed(void);
void hb_rs_toast(const char *msg);
bool hb_rs_should_block_page(const char *url, const char *from_url);
char *hb_rs_hide_css_for_url(const char *url);
void hb_rs_free_str(char *s);
void hb_rs_poll_async(void);

#endif // HB_BRIDGE_H
