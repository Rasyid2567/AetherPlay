use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use aether_core::Database;
use anyhow::Result;
use tokio::fs;
use tokio::io::AsyncWriteExt;

/// Manages Smart LRU audio stream caching on disk backed by SQLite metadata.
pub struct AudioCacheManager {
    cache_dir: PathBuf,
    db: Arc<Database>,
    http: reqwest::Client,
}

impl AudioCacheManager {
    pub fn new(cache_dir: PathBuf, db: Arc<Database>) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(90))
            .connect_timeout(Duration::from_secs(8))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            cache_dir,
            db,
            http,
        }
    }

    /// Returns a verified local cached file path if the track is already cached.
    pub fn lookup_cached_file(&self, video_id: &str) -> Option<PathBuf> {
        let entry = self.db.touch_audio_cache(video_id).ok().flatten()?;
        let path = PathBuf::from(&entry.file_path);
        if path.exists() {
            Some(path)
        } else {
            let _ = self.db.remove_audio_cache_entry(video_id);
            None
        }
    }

    /// Downloads and caches an audio stream in the background, enforcing `max_mb` via LRU eviction.
    pub fn spawn_cache_stream(
        self: &Arc<Self>,
        video_id: String,
        url: String,
        user_agent: String,
        mime_type: String,
        max_mb: u64,
    ) {
        if max_mb == 0 || self.lookup_cached_file(&video_id).is_some() {
            return;
        }
        let mgr = Arc::clone(self);
        tokio::spawn(async move {
            if let Err(err) = mgr
                .cache_stream_inner(&video_id, &url, &user_agent, &mime_type, max_mb)
                .await
            {
                tracing::debug!("Background audio cache skipped for {video_id}: {err}");
            }
        });
    }

    async fn cache_stream_inner(
        &self,
        video_id: &str,
        url: &str,
        user_agent: &str,
        mime_type: &str,
        max_mb: u64,
    ) -> Result<()> {
        let ext = if mime_type.contains("mp4") || mime_type.contains("m4a") {
            "m4a"
        } else {
            "webm"
        };
        let sanitized: String = video_id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect();
        if sanitized.is_empty() {
            return Ok(());
        }
        let final_path = self.cache_dir.join(format!("{sanitized}.{ext}"));
        let tmp_path = self.cache_dir.join(format!("{sanitized}.{ext}.part"));

        let resp = self
            .http
            .get(url)
            .header("User-Agent", user_agent)
            .send()
            .await?;

        if !resp.status().is_success() {
            anyhow::bail!("HTTP {}", resp.status());
        }

        // Guard against excessively large files (> 60 MB) blowing the cache.
        if let Some(len) = resp.content_length() {
            if len > 60 * 1024 * 1024 {
                return Ok(());
            }
        }

        let bytes = resp.bytes().await?;
        let size = bytes.len() as u64;
        if size < 16 * 1024 {
            return Ok(());
        }

        let mut file = fs::File::create(&tmp_path).await?;
        file.write_all(&bytes).await?;
        file.flush().await?;
        drop(file);
        fs::rename(&tmp_path, &final_path).await?;

        let max_bytes = max_mb.saturating_mul(1024 * 1024);
        let evicted = self.db.upsert_audio_cache_and_evict(
            video_id,
            &final_path,
            mime_type,
            size,
            max_bytes,
        )?;

        for path in evicted {
            let _ = fs::remove_file(path).await;
        }
        Ok(())
    }

    pub fn total_size_bytes(&self) -> u64 {
        self.db.total_audio_cache_bytes().unwrap_or(0)
    }

    pub fn clear_all(&self) -> Result<()> {
        let paths = self.db.clear_audio_cache()?;
        for p in paths {
            let _ = std::fs::remove_file(p);
        }
        // Clean up any leftover .part files
        if let Ok(entries) = std::fs::read_dir(&self.cache_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) == Some("part") {
                    let _ = std::fs::remove_file(path);
                }
            }
        }
        Ok(())
    }

    pub fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }
}
