use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};

use crate::models::AudioQuality;

/// Filesystem paths resolved via XDG directories for AetherPlay.
#[derive(Debug, Clone)]
pub struct AppPaths {
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub audio_cache_dir: PathBuf,
    pub thumb_cache_dir: PathBuf,
    pub db_path: PathBuf,
    pub settings_path: PathBuf,
    pub auth_path: PathBuf,
    pub oauth_client_path: PathBuf,
}

impl AppPaths {
    /// Resolves standard XDG directories and ensures required subdirectories exist.
    pub fn discover() -> Result<Self> {
        let proj = ProjectDirs::from("io", "aetherplay", "AetherPlay")
            .context("Failed to determine XDG project directories")?;
        Self::from_roots(
            proj.config_dir().to_path_buf(),
            proj.data_local_dir().to_path_buf(),
            proj.cache_dir().to_path_buf(),
        )
    }

    /// Constructs paths under an arbitrary root directory (useful for tests).
    pub fn with_base_dir(base: impl AsRef<Path>) -> Result<Self> {
        let b = base.as_ref();
        Self::from_roots(b.join("config"), b.join("data"), b.join("cache"))
    }

    fn from_roots(config_dir: PathBuf, data_dir: PathBuf, cache_dir: PathBuf) -> Result<Self> {
        let audio_cache_dir = cache_dir.join("audio");
        let thumb_cache_dir = cache_dir.join("thumbs");
        let db_path = data_dir.join("aetherplay.db");
        let settings_path = config_dir.join("settings.json");
        let auth_path = config_dir.join("auth.json");
        let oauth_client_path = config_dir.join("oauth_client.json");

        for dir in [&config_dir, &data_dir, &cache_dir, &audio_cache_dir, &thumb_cache_dir] {
            fs::create_dir_all(dir)
                .with_context(|| format!("Failed to create directory {}", dir.display()))?;
        }

        Ok(Self {
            config_dir,
            data_dir,
            cache_dir,
            audio_cache_dir,
            thumb_cache_dir,
            db_path,
            settings_path,
            auth_path,
            oauth_client_path,
        })
    }
}

/// Persistent user settings for AetherPlay.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub audio_quality: AudioQuality,
    pub sponsorblock_enabled: bool,
    pub autoplay_radio: bool,
    pub ytm_history_sync: bool,
    pub dynamic_accent: bool,
    pub lyrics_low_power: bool,
    pub lyrics_romanization: bool,
    pub lyrics_auto_sync: bool,
    pub audio_cache_max_mb: u64,
    pub volume: f64,
    pub sidebar_collapsed: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            audio_quality: AudioQuality::Auto,
            sponsorblock_enabled: true,
            autoplay_radio: true,
            ytm_history_sync: true,
            dynamic_accent: true,
            lyrics_low_power: false,
            lyrics_romanization: true,
            lyrics_auto_sync: true,
            audio_cache_max_mb: 512,
            volume: 0.85,
            sidebar_collapsed: false,
        }
    }
}

impl Settings {
    /// Loads settings from disk, returning defaults if missing or invalid.
    pub fn load(paths: &AppPaths) -> Self {
        match fs::read_to_string(&paths.settings_path) {
            Ok(raw) => serde_json::from_str(&raw).unwrap_or_else(|err| {
                tracing::warn!("Invalid settings.json, using defaults: {err}");
                Self::default()
            }),
            Err(_) => Self::default(),
        }
    }

    /// Saves settings atomically to `settings.json`.
    pub fn save(&self, paths: &AppPaths) -> Result<()> {
        let json = serde_json::to_string_pretty(self)?;
        let tmp = paths.settings_path.with_extension("json.tmp");
        fs::write(&tmp, json)?;
        fs::rename(tmp, &paths.settings_path)?;
        Ok(())
    }
}
