mod app;
mod message;
mod mpris;
mod theme;
mod thumb_cache;
mod ui;

use iced::{window, Size};
use tracing_subscriber::EnvFilter;

use crate::app::AetherApp;

fn configure_lean_gpu_backend() {
    // Prefer a single Vulkan backend on Linux when an ICD is present so wgpu does not
    // double-initialize Mesa GLES/Gallium/LLVM alongside Vulkan (~34 MB RAM saved).
    if std::env::var_os("WGPU_BACKEND").is_none() {
        let has_vulkan_icd = std::fs::read_dir("/usr/share/vulkan/icd.d")
            .map(|entries| {
                entries
                    .flatten()
                    .any(|e| e.path().extension().and_then(|s| s.to_str()) == Some("json"))
            })
            .unwrap_or(false);
        if has_vulkan_icd {
            std::env::set_var("WGPU_BACKEND", "vulkan");
        }
    }
    if std::env::var_os("WGPU_POWER_PREFERENCE").is_none() {
        std::env::set_var("WGPU_POWER_PREFERENCE", "low");
    }
}

fn main() -> iced::Result {
    configure_lean_gpu_backend();

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    iced::application(AetherApp::boot, AetherApp::update, AetherApp::view)
        .title(AetherApp::title)
        .theme(AetherApp::theme)
        .subscription(AetherApp::subscription)
        .default_font(theme::font_regular())
        .antialiasing(false)
        .window(window::Settings {
            size: Size::new(1180.0, 760.0),
            min_size: Some(Size::new(700.0, 500.0)),
            decorations: false,
            ..Default::default()
        })
        .run()
}
