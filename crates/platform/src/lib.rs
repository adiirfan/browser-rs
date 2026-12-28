pub mod holo;

#[cfg(any(target_os = "android", target_os = "ios"))]
pub mod fonts;
#[cfg(any(target_os = "android", target_os = "ios"))]
pub mod render;

#[cfg(target_os = "android")]
pub mod gl_surface;
#[cfg(target_os = "android")]
pub mod video_pass;
#[cfg(target_os = "android")]
pub type GpuCtx = glow::Context;

#[cfg(target_os = "ios")]
pub mod metal_surface;
#[cfg(target_os = "ios")]
pub use metal_surface::GpuCtx;
