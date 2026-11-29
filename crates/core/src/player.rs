//! Embedded Holo Video (`video-rs`) player state, aspect math, and gesture logic.

use std::time::{Duration, Instant};

use crate::store::PlaylistVideo;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum RepeatMode {
    #[default]
    Off,
    One,
    All,
}

impl RepeatMode {
    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::One,
            Self::One => Self::All,
            Self::All => Self::Off,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "RPT OFF",
            Self::One => "RPT 1",
            Self::All => "RPT ALL",
        }
    }

    pub fn toast_label(self) -> &'static str {
        match self {
            Self::Off => "Repeat: OFF",
            Self::One => "Repeat: Replay Current Video",
            Self::All => "Repeat: Loop Playlist",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AspectMode {
    Fit,
    Fill,
    Ratio16x9,
}

impl AspectMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Fit => "FIT",
            Self::Fill => "FILL",
            Self::Ratio16x9 => "16:9",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Fit => Self::Fill,
            Self::Fill => Self::Ratio16x9,
            Self::Ratio16x9 => Self::Fit,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayerGesture {
    None,
    ScrubBar,
    Brightness,
    Volume,
    HorizontalSeek,
}

#[derive(Clone, Debug)]
pub struct EmbeddedPlayer {
    pub title: String,
    pub source_url: String,
    pub page_url: String,
    pub loading: bool,
    pub error: Option<String>,
    pub playing: bool,
    pub completed: bool,
    pub pos_ms: i64,
    pub dur_ms: i64,
    pub video_w: u32,
    pub video_h: u32,
    pub speed: f32,
    pub aspect: AspectMode,
    pub repeat_mode: RepeatMode,
    pub locked: bool,
    pub hud_visible: bool,
    pub hud_until: Instant,

    pub queue: Vec<PlaylistVideo>,
    pub queue_index: usize,
    pub queue_drawer_open: bool,
    pub queue_is_saved_playlist: bool,

    pub brightness: f32,
    pub volume: f32,
    pub gesture: PlayerGesture,
    pub gesture_start_x: f32,
    pub gesture_start_y: f32,
    pub gesture_base_val: f32,
    pub gesture_base_pos: i64,
    pub gesture_seek_target: i64,
    pub last_tap: Option<(Instant, f32)>,
    pub feedback: Option<(String, Instant)>,
    pub return_to_downloads: bool,
    /// When `Some(tab_id)`, the Rust GL HUD floats transparently over the live
    /// WebView HTML5 fullscreen `<video>` (Samsung-Internet style, zero yt-dlp).
    pub web_tab_id: Option<u64>,
}

impl Default for EmbeddedPlayer {
    fn default() -> Self {
        Self::new()
    }
}

impl EmbeddedPlayer {
    pub fn new() -> Self {
        Self {
            title: String::new(),
            source_url: String::new(),
            page_url: String::new(),
            loading: false,
            error: None,
            playing: false,
            completed: false,
            pos_ms: 0,
            dur_ms: 0,
            video_w: 16,
            video_h: 9,
            speed: 1.0,
            aspect: AspectMode::Fit,
            repeat_mode: RepeatMode::Off,
            locked: false,
            hud_visible: true,
            hud_until: Instant::now() + Duration::from_secs(4),
            queue: Vec::new(),
            queue_index: 0,
            queue_drawer_open: false,
            queue_is_saved_playlist: false,
            brightness: 0.5,
            volume: 0.6,
            gesture: PlayerGesture::None,
            gesture_start_x: 0.0,
            gesture_start_y: 0.0,
            gesture_base_val: 0.5,
            gesture_base_pos: 0,
            gesture_seek_target: 0,
            last_tap: None,
            feedback: None,
            return_to_downloads: false,
            web_tab_id: None,
        }
    }

    pub fn open(&mut self, title: String, source_url: String, page_url: String, start_ms: i64, from_downloads: bool) {
        self.web_tab_id = None;
        self.title = if title.trim().is_empty() { "Holo Video".into() } else { title };
        self.source_url = source_url;
        self.page_url = page_url;
        self.loading = true;
        self.error = None;
        self.playing = false;
        self.completed = false;
        self.pos_ms = start_ms.max(0);
        self.dur_ms = 0;
        self.speed = 1.0;
        self.locked = false;
        self.queue_drawer_open = false;
        self.gesture = PlayerGesture::None;
        self.return_to_downloads = from_downloads;
        self.show_hud();
    }

    pub fn open_web_fullscreen(
        &mut self,
        tab_id: u64,
        title: String,
        page_url: String,
        playing: bool,
        pos_ms: i64,
        dur_ms: i64,
        speed: f32,
        brightness: f32,
        volume: f32,
    ) {
        self.web_tab_id = Some(tab_id);
        self.title = if title.trim().is_empty() { "Holo Video".into() } else { title };
        self.source_url.clear();
        self.page_url = page_url;
        self.loading = false;
        self.error = None;
        self.playing = playing;
        self.completed = false;
        self.pos_ms = pos_ms.max(0);
        self.dur_ms = dur_ms.max(0);
        self.speed = if speed > 0.1 { speed } else { 1.0 };
        self.brightness = brightness.clamp(0.02, 1.0);
        self.volume = volume.clamp(0.0, 1.0);
        self.aspect = AspectMode::Fit;
        self.locked = false;
        self.queue_drawer_open = false;
        self.gesture = PlayerGesture::None;
        self.return_to_downloads = false;
        self.show_hud();
    }

    pub fn show_hud(&mut self) {
        self.hud_visible = true;
        self.hud_until = Instant::now() + Duration::from_millis(3600);
    }

    pub fn flash(&mut self, msg: impl Into<String>) {
        self.feedback = Some((msg.into(), Instant::now() + Duration::from_millis(1100)));
    }

    pub fn tick_timers(&mut self) -> bool {
        let now = Instant::now();
        let mut changed = false;
        if self.hud_visible
            && self.playing
            && !self.loading
            && self.gesture == PlayerGesture::None
            && now >= self.hud_until
        {
            self.hud_visible = false;
            changed = true;
        }
        if let Some((_, until)) = &self.feedback {
            if now >= *until {
                self.feedback = None;
                changed = true;
            }
        }
        changed
    }

    pub fn next_speed(&mut self) -> f32 {
        const SPEEDS: [f32; 6] = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0];
        let idx = SPEEDS
            .iter()
            .position(|&s| (s - self.speed).abs() < 0.05)
            .unwrap_or(2);
        self.speed = SPEEDS[(idx + 1) % SPEEDS.len()];
        self.flash(format!("Speed {:.2}x", self.speed).replace(".00x", ".0x"));
        self.speed
    }

    /// Compute the destination viewport rectangle `[x, y, w, h]` for `VideoPass`.
    pub fn video_rect(&self, screen_w: f32, screen_h: f32) -> [f32; 4] {
        let vw = self.video_w.max(1) as f32;
        let vh = self.video_h.max(1) as f32;
        let target_ar = match self.aspect {
            AspectMode::Fit | AspectMode::Fill => vw / vh,
            AspectMode::Ratio16x9 => 16.0 / 9.0,
        };
        let screen_ar = screen_w / screen_h.max(1.0);
        let (dw, dh) = match self.aspect {
            AspectMode::Fill => {
                if target_ar > screen_ar {
                    (screen_h * target_ar, screen_h)
                } else {
                    (screen_w, screen_w / target_ar)
                }
            }
            AspectMode::Fit | AspectMode::Ratio16x9 => {
                if target_ar > screen_ar {
                    (screen_w, screen_w / target_ar)
                } else {
                    (screen_h * target_ar, screen_h)
                }
            }
        };
        [(screen_w - dw) * 0.5, (screen_h - dh) * 0.5, dw, dh]
    }
}

pub fn format_time_ms(ms: i64) -> String {
    let total_s = (ms.max(0) / 1000) as u64;
    let h = total_s / 3600;
    let m = (total_s % 3600) / 60;
    let s = total_s % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

pub fn is_video_file(path_or_mime: &str) -> bool {
    let low = path_or_mime.to_ascii_lowercase();
    if low.starts_with("video/") {
        return true;
    }
    let clean = low.split(['?', '#']).next().unwrap_or("");
    [".mp4", ".webm", ".mkv", ".mov", ".m4v", ".m3u8", ".ts"]
        .iter()
        .any(|ext| clean.ends_with(ext))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aspect_fit_and_fill_rects() {
        let mut p = EmbeddedPlayer::new();
        p.video_w = 1920;
        p.video_h = 1080;
        let fit = p.video_rect(1080.0, 2160.0);
        assert!((fit[2] - 1080.0).abs() < 0.5);
        assert!((fit[3] - 607.5).abs() < 0.5);

        p.aspect = AspectMode::Fill;
        let fill = p.video_rect(1080.0, 2160.0);
        assert!((fill[3] - 2160.0).abs() < 0.5);
        assert!(fill[2] > 1080.0);
    }

    #[test]
    fn time_format_and_speed_cycle() {
        assert_eq!(format_time_ms(65_000), "01:05");
        assert_eq!(format_time_ms(3_661_000), "1:01:01");
        let mut p = EmbeddedPlayer::new();
        assert!((p.next_speed() - 1.25).abs() < 0.01);
        assert!(is_video_file("movie.mp4"));
        assert!(is_video_file("video/webm"));
        assert!(!is_video_file("report.pdf"));
    }
}
