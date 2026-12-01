use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use rusqlite::{params, Connection, OptionalExtension};

use crate::models::{SponsorSegment, Track};

/// Cached lyrics payload stored in SQLite.
#[derive(Debug, Clone)]
pub struct CachedLyrics {
    pub video_id: String,
    pub sync_level: String,
    pub provider: String,
    pub payload_json: String,
    pub updated_at: i64,
}

/// Cached audio stream entry stored in SQLite for LRU eviction.
#[derive(Debug, Clone)]
pub struct AudioCacheEntry {
    pub video_id: String,
    pub file_path: String,
    pub mime_type: String,
    pub size_bytes: u64,
    pub last_accessed_at: i64,
}

/// Thread-safe SQLite store for AetherPlay caches and recent playback history.
pub struct Database {
    conn: Mutex<Connection>,
}

impl Database {
    /// Opens or creates the SQLite database in WAL mode and runs schema migrations.
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)
            .with_context(|| format!("Failed to open SQLite database at {}", path.display()))?;
        let db = Self {
            conn: Mutex::new(conn),
        };
        db.migrate()?;
        Ok(db)
    }

    /// Opens an isolated in-memory SQLite database for testing.
    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        let db = Self {
            conn: Mutex::new(conn),
        };
        db.migrate()?;
        Ok(db)
    }

    fn migrate(&self) -> Result<()> {
        let conn = self.conn.lock().expect("database mutex poisoned");
        conn.execute_batch(
            r#"
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;

            CREATE TABLE IF NOT EXISTS lyrics_cache (
                video_id TEXT PRIMARY KEY,
                sync_level TEXT NOT NULL,
                provider TEXT NOT NULL,
                payload_json TEXT NOT NULL,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS sponsorblock_cache (
                video_id TEXT PRIMARY KEY,
                payload_json TEXT NOT NULL,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS audio_cache (
                video_id TEXT PRIMARY KEY,
                file_path TEXT NOT NULL,
                mime_type TEXT NOT NULL,
                size_bytes INTEGER NOT NULL,
                last_accessed_at INTEGER NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_audio_cache_lru
                ON audio_cache(last_accessed_at ASC);

            CREATE TABLE IF NOT EXISTS recent_tracks (
                video_id TEXT PRIMARY KEY,
                payload_json TEXT NOT NULL,
                played_at INTEGER NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_recent_tracks_played
                ON recent_tracks(played_at DESC);
            "#,
        )?;
        Ok(())
    }

    /// Retrieves cached lyrics JSON for `video_id`, if present.
    pub fn get_lyrics(&self, video_id: &str) -> Result<Option<CachedLyrics>> {
        let conn = self.conn.lock().expect("database mutex poisoned");
        let row = conn
            .query_row(
                "SELECT video_id, sync_level, provider, payload_json, updated_at
                 FROM lyrics_cache WHERE video_id = ?1",
                params![video_id],
                |r| {
                    Ok(CachedLyrics {
                        video_id: r.get(0)?,
                        sync_level: r.get(1)?,
                        provider: r.get(2)?,
                        payload_json: r.get(3)?,
                        updated_at: r.get(4)?,
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    /// Inserts or replaces cached lyrics for `video_id`.
    pub fn put_lyrics(
        &self,
        video_id: &str,
        sync_level: &str,
        provider: &str,
        payload_json: &str,
    ) -> Result<()> {
        let conn = self.conn.lock().expect("database mutex poisoned");
        let now = unix_now();
        conn.execute(
            "INSERT INTO lyrics_cache (video_id, sync_level, provider, payload_json, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(video_id) DO UPDATE SET
                sync_level = excluded.sync_level,
                provider = excluded.provider,
                payload_json = excluded.payload_json,
                updated_at = excluded.updated_at",
            params![video_id, sync_level, provider, payload_json, now],
        )?;
        Ok(())
    }

    /// Fetches cached SponsorBlock segments if fresher than `max_age_secs`.
    pub fn get_sponsorblock(
        &self,
        video_id: &str,
        max_age_secs: i64,
    ) -> Result<Option<Vec<SponsorSegment>>> {
        let conn = self.conn.lock().expect("database mutex poisoned");
        let row: Option<(String, i64)> = conn
            .query_row(
                "SELECT payload_json, updated_at FROM sponsorblock_cache WHERE video_id = ?1",
                params![video_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;

        let Some((json, updated_at)) = row else {
            return Ok(None);
        };

        if unix_now().saturating_sub(updated_at) > max_age_secs {
            return Ok(None);
        }

        let segments = serde_json::from_str(&json)?;
        Ok(Some(segments))
    }

    /// Stores SponsorBlock segments for `video_id`.
    pub fn put_sponsorblock(&self, video_id: &str, segments: &[SponsorSegment]) -> Result<()> {
        let conn = self.conn.lock().expect("database mutex poisoned");
        let json = serde_json::to_string(segments)?;
        let now = unix_now();
        conn.execute(
            "INSERT INTO sponsorblock_cache (video_id, payload_json, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(video_id) DO UPDATE SET
                payload_json = excluded.payload_json,
                updated_at = excluded.updated_at",
            params![video_id, json, now],
        )?;
        Ok(())
    }

    /// Records a track play in `recent_tracks`.
    pub fn record_recent_track(&self, track: &Track) -> Result<()> {
        let conn = self.conn.lock().expect("database mutex poisoned");
        let json = serde_json::to_string(track)?;
        let now = unix_now();
        conn.execute(
            "INSERT INTO recent_tracks (video_id, payload_json, played_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(video_id) DO UPDATE SET
                payload_json = excluded.payload_json,
                played_at = excluded.played_at",
            params![track.video_id, json, now],
        )?;
        Ok(())
    }

    /// Lists up to `limit` most recently played tracks.
    pub fn list_recent_tracks(&self, limit: usize) -> Result<Vec<Track>> {
        let conn = self.conn.lock().expect("database mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT payload_json FROM recent_tracks ORDER BY played_at DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], |r| r.get::<_, String>(0))?;
        let mut tracks = Vec::new();
        for row in rows {
            if let Ok(track) = serde_json::from_str::<Track>(&row?) {
                tracks.push(track);
            }
        }
        Ok(tracks)
    }

    /// Looks up a cached audio file and updates its `last_accessed_at` timestamp.
    pub fn touch_audio_cache(&self, video_id: &str) -> Result<Option<AudioCacheEntry>> {
        let conn = self.conn.lock().expect("database mutex poisoned");
        let row = conn
            .query_row(
                "SELECT video_id, file_path, mime_type, size_bytes, last_accessed_at
                 FROM audio_cache WHERE video_id = ?1",
                params![video_id],
                |r| {
                    Ok(AudioCacheEntry {
                        video_id: r.get(0)?,
                        file_path: r.get(1)?,
                        mime_type: r.get(2)?,
                        size_bytes: r.get::<_, i64>(3)?.max(0) as u64,
                        last_accessed_at: r.get(4)?,
                    })
                },
            )
            .optional()?;

        if row.is_some() {
            conn.execute(
                "UPDATE audio_cache SET last_accessed_at = ?2 WHERE video_id = ?1",
                params![video_id, unix_now()],
            )?;
        }
        Ok(row)
    }

    /// Removes a stale `audio_cache` metadata row (e.g. if the file disappeared on disk).
    pub fn remove_audio_cache_entry(&self, video_id: &str) -> Result<()> {
        let conn = self.conn.lock().expect("database mutex poisoned");
        conn.execute(
            "DELETE FROM audio_cache WHERE video_id = ?1",
            params![video_id],
        )?;
        Ok(())
    }

    /// Registers or updates a cached audio file and returns paths of LRU entries evicted
    /// if the total cached bytes exceed `max_bytes`.
    pub fn upsert_audio_cache_and_evict(
        &self,
        video_id: &str,
        file_path: &Path,
        mime_type: &str,
        size_bytes: u64,
        max_bytes: u64,
    ) -> Result<Vec<PathBuf>> {
        let mut conn = self.conn.lock().expect("database mutex poisoned");
        let tx = conn.transaction()?;
        let now = unix_now();
        let path_str = file_path.to_string_lossy().to_string();

        tx.execute(
            "INSERT INTO audio_cache (video_id, file_path, mime_type, size_bytes, last_accessed_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(video_id) DO UPDATE SET
                file_path = excluded.file_path,
                mime_type = excluded.mime_type,
                size_bytes = excluded.size_bytes,
                last_accessed_at = excluded.last_accessed_at",
            params![video_id, path_str, mime_type, size_bytes as i64, now],
        )?;

        let mut total_bytes: i64 = tx.query_row(
            "SELECT COALESCE(SUM(size_bytes), 0) FROM audio_cache",
            [],
            |r| r.get(0),
        )?;

        let mut evicted_paths = Vec::new();
        if (total_bytes.max(0) as u64) > max_bytes {
            let candidates: Vec<(String, String, i64)> = {
                let mut stmt = tx.prepare(
                    "SELECT video_id, file_path, size_bytes
                     FROM audio_cache
                     WHERE video_id != ?1
                     ORDER BY last_accessed_at ASC",
                )?;
                let mapped = stmt.query_map(params![video_id], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })?;
                mapped.collect::<std::result::Result<Vec<_>, _>>()?
            };

            for (evict_id, evict_path, evict_size) in candidates {
                if (total_bytes.max(0) as u64) <= max_bytes {
                    break;
                }
                tx.execute(
                    "DELETE FROM audio_cache WHERE video_id = ?1",
                    params![evict_id],
                )?;
                total_bytes -= evict_size;
                evicted_paths.push(PathBuf::from(evict_path));
            }
        }

        tx.commit()?;
        Ok(evicted_paths)
    }

    /// Returns total cached audio size in bytes.
    pub fn total_audio_cache_bytes(&self) -> Result<u64> {
        let conn = self.conn.lock().expect("database mutex poisoned");
        let total: i64 = conn.query_row(
            "SELECT COALESCE(SUM(size_bytes), 0) FROM audio_cache",
            [],
            |r| r.get(0),
        )?;
        Ok(total.max(0) as u64)
    }

    /// Clears all audio cache entries and returns their file paths for removal from disk.
    pub fn clear_audio_cache(&self) -> Result<Vec<PathBuf>> {
        let mut conn = self.conn.lock().expect("database mutex poisoned");
        let tx = conn.transaction()?;
        let paths: Vec<PathBuf> = {
            let mut stmt = tx.prepare("SELECT file_path FROM audio_cache")?;
            let mapped = stmt.query_map([], |r| r.get::<_, String>(0))?;
            mapped
                .filter_map(|res| res.ok().map(PathBuf::from))
                .collect()
        };
        tx.execute("DELETE FROM audio_cache", [])?;
        tx.commit()?;
        Ok(paths)
    }
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lyrics_and_sponsorblock_cache_roundtrip() {
        let db = Database::open_in_memory().unwrap();
        db.put_lyrics("vid1", "Syllable", "LyricsPlus", "{\"lines\":[]}")
            .unwrap();
        let got = db.get_lyrics("vid1").unwrap().unwrap();
        assert_eq!(got.sync_level, "Syllable");
        assert_eq!(got.provider, "LyricsPlus");

        let segs = vec![SponsorSegment {
            category: "intro".into(),
            start_secs: 0.0,
            end_secs: 12.5,
        }];
        db.put_sponsorblock("vid1", &segs).unwrap();
        let got_segs = db.get_sponsorblock("vid1", 3600).unwrap().unwrap();
        assert_eq!(got_segs.len(), 1);
        assert_eq!(got_segs[0].category, "intro");
    }

    #[test]
    fn audio_cache_lru_eviction() {
        let db = Database::open_in_memory().unwrap();
        db.upsert_audio_cache_and_evict("a", Path::new("/tmp/a.webm"), "audio/webm", 400, 1000)
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(2));
        db.upsert_audio_cache_and_evict("b", Path::new("/tmp/b.webm"), "audio/webm", 400, 1000)
            .unwrap();
        // Touch 'a' after a pause so 'b' becomes LRU (only 1-second resolution in unix_now,
        // so update last_accessed_at explicitly via SQL for deterministic unit testing).
        {
            let conn = db.conn.lock().unwrap();
            conn.execute(
                "UPDATE audio_cache SET last_accessed_at = 100 WHERE video_id = 'a'",
                [],
            )
            .unwrap();
            conn.execute(
                "UPDATE audio_cache SET last_accessed_at = 50 WHERE video_id = 'b'",
                [],
            )
            .unwrap();
        }
        let evicted = db
            .upsert_audio_cache_and_evict("c", Path::new("/tmp/c.webm"), "audio/webm", 400, 900)
            .unwrap();
        assert_eq!(evicted, vec![PathBuf::from("/tmp/b.webm")]);
        assert!(db.touch_audio_cache("b").unwrap().is_none());
        assert!(db.touch_audio_cache("a").unwrap().is_some());
        assert_eq!(db.total_audio_cache_bytes().unwrap(), 800);
    }
}
