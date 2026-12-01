mod app;
mod message;
mod mpris;
mod theme;
mod thumb_cache;
mod ui;

use std::path::{Path, PathBuf};

use iced::{window, Size};
use tracing_subscriber::EnvFilter;

use crate::app::AetherApp;

fn configure_lean_allocator() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 2);
        libc::mallopt(libc::M_MMAP_THRESHOLD, 128 * 1024);
        libc::mallopt(libc::M_TRIM_THRESHOLD, 128 * 1024);
    }
}

pub fn trim_heap() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    unsafe {
        let _ = libc::malloc_trim(0);
    }
}

fn select_hardware_vulkan_icds(icd_dir: &Path) -> Vec<PathBuf> {
    let Ok(icd_entries) = std::fs::read_dir(icd_dir) else {
        return Vec::new();
    };
    let icd_files: Vec<PathBuf> = icd_entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("json"))
        .collect();
    if icd_files.is_empty() {
        return Vec::new();
    }

    let Ok(drm_entries) = std::fs::read_dir("/sys/class/drm") else {
        return Vec::new();
    };

    let mut has_intel = false;
    let mut has_intel_legacy = false;
    let mut has_amd = false;
    let mut has_nvidia = false;

    for entry in drm_entries.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if !name_str.starts_with("card") || name_str.contains('-') {
            continue;
        }
        let dev_dir = entry.path().join("device");
        let Ok(vendor_raw) = std::fs::read_to_string(dev_dir.join("vendor")) else {
            continue;
        };
        let vendor = vendor_raw.trim().to_ascii_lowercase();
        match vendor.as_str() {
            "0x8086" => {
                has_intel = true;
                if let Ok(dev_raw) = std::fs::read_to_string(dev_dir.join("device")) {
                    let dev = dev_raw.trim().to_ascii_lowercase();
                    if [
                        "0x01", "0x04", "0x0a", "0x0c", "0x0d", "0x0f", "0x16", "0x22",
                    ]
                    .iter()
                    .any(|pfx| dev.starts_with(pfx))
                    {
                        has_intel_legacy = true;
                    }
                }
            }
            "0x1002" => has_amd = true,
            "0x10de" => has_nvidia = true,
            _ => {}
        }
    }

    let mut selected = Vec::new();
    let push_matching = |prefix: &str, out: &mut Vec<PathBuf>| -> bool {
        let mut found = false;
        for path in &icd_files {
            if let Some(fname) = path.file_name().and_then(|s| s.to_str()) {
                if fname.starts_with(prefix) {
                    out.push(path.clone());
                    found = true;
                }
            }
        }
        found
    };

    if has_intel {
        let found_modern = push_matching("intel_icd", &mut selected);
        if has_intel_legacy || !found_modern {
            push_matching("intel_hasvk_icd", &mut selected);
        }
    }
    if has_amd {
        push_matching("radeon_icd", &mut selected);
        push_matching("amd_icd", &mut selected);
    }
    if has_nvidia {
        if !push_matching("nvidia_icd", &mut selected) {
            push_matching("nouveau_icd", &mut selected);
        }
    }

    selected.sort();
    selected.dedup();
    selected
}

fn configure_lean_gpu_backend() {
    let icd_dir = Path::new("/usr/share/vulkan/icd.d");
    if std::env::var_os("VK_DRIVER_FILES").is_none() && std::env::var_os("VK_ICD_FILENAMES").is_none()
    {
        let selected = select_hardware_vulkan_icds(icd_dir);
        if !selected.is_empty() {
            let joined = selected
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join(":");
            std::env::set_var("VK_DRIVER_FILES", joined);
        }
    }

    // Prefer a single Vulkan backend on Linux when an ICD is present so wgpu does not
    // double-initialize Mesa GLES/Gallium/LLVM alongside Vulkan (~34 MB RAM saved).
    if std::env::var_os("WGPU_BACKEND").is_none() {
        let has_vulkan_icd = std::fs::read_dir(icd_dir)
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
    configure_lean_allocator();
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
