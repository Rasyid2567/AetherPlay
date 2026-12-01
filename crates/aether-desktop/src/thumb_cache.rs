use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use aether_core::{extract_palette_from_bytes, AccentPalette};
use iced::widget::image::Handle;
use image::imageops::FilterType;
use tokio::sync::Semaphore;

static DECODE_SEMAPHORE: OnceLock<Arc<Semaphore>> = OnceLock::new();

fn decode_semaphore() -> &'static Arc<Semaphore> {
    DECODE_SEMAPHORE.get_or_init(|| Arc::new(Semaphore::new(2)))
}

/// Target thumbnail dimensions keeping GPU texture memory strictly bounded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ThumbSize {
    Small256,
    Large600,
}

impl ThumbSize {
    fn pixels(self) -> u32 {
        match self {
            Self::Small256 => 176,
            Self::Large600 => 360,
        }
    }

    fn tag(self) -> &'static str {
        match self {
            Self::Small256 => "s176",
            Self::Large600 => "l360",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ThumbKey {
    url: String,
    size: ThumbSize,
}

/// Output of an async thumbnail fetch/decode task.
#[derive(Debug, Clone)]
pub struct LoadedThumb {
    pub url: String,
    pub size: ThumbSize,
    pub handle: Handle,
    pub disk_path: PathBuf,
    pub palette: Option<AccentPalette>,
}

/// Bounded in-memory LRU (`max_entries = 28`) + persistent disk cache for album artwork.
pub struct ThumbCache {
    dir: PathBuf,
    http: reqwest::Client,
    max_entries: usize,
    entries: HashMap<ThumbKey, Handle>,
    order: VecDeque<ThumbKey>,
    disk_paths: HashMap<String, PathBuf>,
    inflight: HashSet<ThumbKey>,
}

impl ThumbCache {
    pub fn new(dir: PathBuf) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .connect_timeout(Duration::from_secs(5))
            .pool_max_idle_per_host(2)
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            dir,
            http,
            max_entries: 28,
            entries: HashMap::new(),
            order: VecDeque::new(),
            disk_paths: HashMap::new(),
            inflight: HashSet::new(),
        }
    }

    /// Read-only cache lookup for immutable `view()` rendering.
    pub fn peek(&self, url: &str, size: ThumbSize) -> Option<&Handle> {
        self.entries.get(&ThumbKey {
            url: url.to_string(),
            size,
        })
    }

    /// Returns `file://` URI for MPRIS2 `mpris:artUrl` if already on disk.
    pub fn local_file_uri(&self, url: &str) -> Option<String> {
        if let Some(p) = self.disk_paths.get(url) {
            if p.exists() {
                return Some(format!("file://{}", p.display()));
            }
        }
        let p = disk_path_for(&self.dir, url, ThumbSize::Large600);
        if p.exists() {
            return Some(format!("file://{}", p.display()));
        }
        let s = disk_path_for(&self.dir, url, ThumbSize::Small256);
        if s.exists() {
            return Some(format!("file://{}", s.display()));
        }
        None
    }

    /// Marks `(url, size)` as pending download if not yet cached or in-flight.
    pub fn mark_if_needed(&mut self, url: &str, size: ThumbSize) -> bool {
        if url.is_empty() {
            return false;
        }
        let key = ThumbKey {
            url: url.to_string(),
            size,
        };
        if self.entries.contains_key(&key) || self.inflight.contains(&key) {
            return false;
        }
        self.inflight.insert(key);
        true
    }

    pub fn insert_loaded(&mut self, loaded: LoadedThumb) {
        let key = ThumbKey {
            url: loaded.url.clone(),
            size: loaded.size,
        };
        self.inflight.remove(&key);
        self.disk_paths.insert(loaded.url, loaded.disk_path);
        self.entries.insert(key.clone(), loaded.handle);
        self.touch(&key);

        while self.entries.len() > self.max_entries {
            if let Some(oldest) = self.order.pop_front() {
                self.entries.remove(&oldest);
            } else {
                break;
            }
        }
    }

    pub fn clear_inflight(&mut self, url: &str, size: ThumbSize) {
        self.inflight.remove(&ThumbKey {
            url: url.to_string(),
            size,
        });
    }

    pub fn inflight_is_empty(&self) -> bool {
        self.inflight.is_empty()
    }

    fn touch(&mut self, key: &ThumbKey) {
        self.order.retain(|k| k != key);
        self.order.push_back(key.clone());
    }

    pub fn clone_fetcher(&self) -> (PathBuf, reqwest::Client) {
        (self.dir.clone(), self.http.clone())
    }
}

/// Downloads (if missing on disk), resizes, decodes into RGBA `Handle`, and extracts palette if Large.
pub async fn fetch_and_decode_thumb(
    dir: Arc<PathBuf>,
    http: reqwest::Client,
    url: String,
    size: ThumbSize,
) -> Option<LoadedThumb> {
    let disk_path = disk_path_for(&dir, &url, size);
    let extract_pal = size == ThumbSize::Large600;
    let target_px = size.pixels();

    let (rgba, width, height, palette) = if let Ok(existing) = tokio::fs::read(&disk_path).await {
        let _permit = decode_semaphore().acquire().await.ok()?;
        tokio::task::spawn_blocking(move || {
            let img = image::load_from_memory(&existing).ok()?;
            let resized = if img.width() > target_px || img.height() > target_px {
                img.resize_to_fill(target_px, target_px, FilterType::Triangle)
            } else {
                img
            };
            let palette = if extract_pal {
                extract_palette_from_bytes(&existing)
            } else {
                None
            };
            let rgba8 = resized.to_rgba8();
            let (w, h) = rgba8.dimensions();
            Some((rgba8.into_raw(), w, h, palette))
        })
        .await
        .ok()??
    } else {
        let resp = http.get(&url).send().await.ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let bytes = resp.bytes().await.ok()?.to_vec();
        let disk_path_clone = disk_path.clone();
        let _permit = decode_semaphore().acquire().await.ok()?;
        tokio::task::spawn_blocking(move || {
            let decoded = image::load_from_memory(&bytes).ok()?;
            let resized = decoded.resize_to_fill(target_px, target_px, FilterType::Triangle);
            let mut out = Vec::new();
            if resized
                .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
                .is_ok()
            {
                let _ = std::fs::write(&disk_path_clone, &out);
            }
            let palette = if extract_pal {
                if !out.is_empty() {
                    extract_palette_from_bytes(&out)
                } else {
                    extract_palette_from_bytes(&bytes)
                }
            } else {
                None
            };
            let rgba8 = resized.to_rgba8();
            let (w, h) = rgba8.dimensions();
            Some((rgba8.into_raw(), w, h, palette))
        })
        .await
        .ok()??
    };

    Some(LoadedThumb {
        url,
        size,
        handle: Handle::from_rgba(width, height, rgba),
        disk_path,
        palette,
    })
}

fn disk_path_for(dir: &std::path::Path, url: &str, size: ThumbSize) -> PathBuf {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    url.hash(&mut hasher);
    let h = hasher.finish();
    dir.join(format!("{h:016x}_{}.png", size.tag()))
}
