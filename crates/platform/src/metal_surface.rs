//! iOS Metal GPU backend bridge for [`crate::render::Renderer`].
//! The actual `CAMetalLayer`, `MTLRenderPipelineState`, and `MTLTexture`
//! instances live in Objective-C (`crates/ios/csrc/metal_renderer.m`).

#[derive(Default)]
pub struct GpuCtx;

unsafe extern "C" {
    pub fn hb_metal_init(icons_w: u32, icons_h: u32, glyphs_w: u32, glyphs_h: u32);
    pub fn hb_metal_upload_icons(x: u32, y: u32, w: u32, h: u32, rgba: *const u8);
    pub fn hb_metal_grow_icons(w: u32, old_h: u32, new_h: u32);
    pub fn hb_metal_upload_glyphs(x: u32, y: u32, w: u32, h: u32, r8: *const u8);
    pub fn hb_metal_draw(
        instances: *const u8,
        count: u32,
        screen_w: f32,
        screen_h: f32,
        clear: bool,
    );
}

impl GpuCtx {
    pub fn new() -> Self {
        Self
    }

    pub fn init_atlases(&self, icons: (u32, u32), glyphs: (u32, u32)) {
        unsafe { hb_metal_init(icons.0, icons.1, glyphs.0, glyphs.1) };
    }

    pub fn upload_icons(&self, x: u32, y: u32, w: u32, h: u32, rgba: &[u8]) {
        unsafe { hb_metal_upload_icons(x, y, w, h, rgba.as_ptr()) };
    }

    pub fn grow_icons(&self, w: u32, old_h: u32, new_h: u32) {
        unsafe { hb_metal_grow_icons(w, old_h, new_h) };
    }

    pub fn upload_glyphs(&self, x: u32, y: u32, w: u32, h: u32, r8: &[u8]) {
        unsafe { hb_metal_upload_glyphs(x, y, w, h, r8.as_ptr()) };
    }

    pub fn draw(&self, bytes: &[u8], count: u32, screen_w: f32, screen_h: f32, clear: bool) {
        unsafe { hb_metal_draw(bytes.as_ptr(), count, screen_w, screen_h, clear) };
    }
}
