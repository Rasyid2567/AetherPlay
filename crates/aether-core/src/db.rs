use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use rusqlite::{params, Connection, OptionalExtension};

use crate::models::{LocalPlaylist, LocalPlaylistDetail, SponsorSegment, Track};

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

/// Persistent per-track lyrics timing offset record stored in SQLite.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LyricsOffsetEntry {
    pub offset_ms: i64,
    pub is_auto: bool,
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

            CREATE TABLE IF NOT EXISTS liked_tracks (
                video_id TEXT PRIMARY KEY,
                payload_json TEXT NOT NULL,
                liked_at INTEGER NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_liked_tracks_at
                ON liked_tracks(liked_at DESC);

            CREATE TABLE IF NOT EXISTS local_playlists (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                description TEXT,
                source TEXT NOT NULL,
                source_id TEXT,
                thumbnail_url TEXT,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS local_playlist_tracks (
                playlist_id TEXT NOT NULL,
                position INTEGER NOT NULL,
                video_id TEXT NOT NULL,
                payload_json TEXT NOT NULL,
                PRIMARY KEY (playlist_id, position)
            );

            CREATE TABLE IF NOT EXISTS lyrics_offsets (
                video_id TEXT PRIMARY KEY,
                offset_ms INTEGER NOT NULL,
                is_auto INTEGER NOT NULL DEFAULT 0,
                sync_method TEXT NOT NULL DEFAULT 'manual',
                updated_at INTEGER NOT NULL
            );
            "#,
        )?;

        // Add `is_auto` to existing databases created before auto-sync tracking.
        let has_is_auto = {
            let mut stmt = conn.prepare("PRAGMA table_info(lyrics_offsets)")?;
            let cols = stmt.query_map([], |r| r.get::<_, String>(1))?;
            let found = cols.filter_map(|c| c.ok()).any(|c| c == "is_auto");
            found
        };
        if !has_is_auto {
            conn.execute(
                "ALTER TABLE lyrics_offsets ADD COLUMN is_auto INTEGER NOT NULL DEFAULT 0",
                [],
            )?;
        }

        // One-time cleanup of legacy RMS-DSP auto-offsets when upgrading to sync_method tracking.
        let has_sync_method = {
            let mut stmt = conn.prepare("PRAGMA table_info(lyrics_offsets)")?;
            let cols = stmt.query_map([], |r| r.get::<_, String>(1))?;
            let found = cols.filter_map(|c| c.ok()).any(|c| c == "sync_method");
            found
        };
        if !has_sync_method {
            conn.execute(
                "ALTER TABLE lyrics_offsets ADD COLUMN sync_method TEXT NOT NULL DEFAULT 'manual'",
                [],
            )?;
            conn.execute("DELETE FROM lyrics_offsets WHERE is_auto = 1", [])?;
        }

        // Remove any previously Whisper-warped Word/Syllable synced cache entries so
        // pristine provider timestamps are re-fetched cleanly.
        conn.execute(
            "DELETE FROM lyrics_offsets WHERE video_id IN (
                SELECT video_id FROM lyrics_cache
                WHERE provider LIKE '% · Whisper' AND sync_level IN ('Word Sync', 'Syllable Sync')
            )",
            [],
        )?;
        conn.execute(
            "DELETE FROM lyrics_cache
             WHERE provider LIKE '% · Whisper' AND sync_level IN ('Word Sync', 'Syllable Sync')",
            [],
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

    /// Likes or unlikes a track locally in SQLite.
    pub fn set_track_liked(&self, track: &Track, liked: bool) -> Result<()> {
        let conn = self.conn.lock().expect("database mutex poisoned");
        if liked {
            let json = serde_json::to_string(track)?;
            let now = unix_now();
            conn.execute(
                "INSERT INTO liked_tracks (video_id, payload_json, liked_at)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(video_id) DO UPDATE SET
                    payload_json = excluded.payload_json,
                    liked_at = excluded.liked_at",
                params![track.video_id, json, now],
            )?;
        } else {
            conn.execute(
                "DELETE FROM liked_tracks WHERE video_id = ?1",
                params![track.video_id],
            )?;
        }
        Ok(())
    }

    /// Lists all liked tracks ordered most recently liked first.
    pub fn list_liked_tracks(&self) -> Result<Vec<Track>> {
        let conn = self.conn.lock().expect("database mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT payload_json FROM liked_tracks ORDER BY liked_at DESC",
        )?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut tracks = Vec::new();
        for row in rows {
            if let Ok(track) = serde_json::from_str::<Track>(&row?) {
                tracks.push(track);
            }
        }
        Ok(tracks)
    }

    /// Returns the set of liked `video_id`s for O(1) UI heart state lookup.
    pub fn list_liked_video_ids(&self) -> Result<HashSet<String>> {
        let conn = self.conn.lock().expect("database mutex poisoned");
        let mut stmt = conn.prepare("SELECT video_id FROM liked_tracks")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut ids = HashSet::new();
        for row in rows {
            ids.insert(row?);
        }
        Ok(ids)
    }

    /// Merges remote YouTube Music liked songs into `liked_tracks` without deleting
    /// tracks already liked locally.
    pub fn merge_synced_liked_tracks(&self, tracks: &[Track]) -> Result<()> {
        if tracks.is_empty() {
            return Ok(());
        }
        let mut conn = self.conn.lock().expect("database mutex poisoned");
        let tx = conn.transaction()?;
        let base = unix_now() + tracks.len() as i64;
        for (idx, track) in tracks.iter().enumerate() {
            let json = serde_json::to_string(track)?;
            let ts = base - idx as i64;
            tx.execute(
                "INSERT INTO liked_tracks (video_id, payload_json, liked_at)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(video_id) DO UPDATE SET
                    payload_json = excluded.payload_json",
                params![track.video_id, json, ts],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Creates or replaces a local or imported playlist and its ordered track list.
    #[allow(clippy::too_many_arguments)]
    pub fn create_local_playlist(
        &self,
        id: &str,
        name: &str,
        description: Option<&str>,
        source: &str,
        source_id: Option<&str>,
        thumbnail_url: Option<&str>,
        tracks: &[Track],
    ) -> Result<LocalPlaylist> {
        let mut conn = self.conn.lock().expect("database mutex poisoned");
        let tx = conn.transaction()?;
        let now = unix_now();
        let resolved_thumb = thumbnail_url
            .map(ToString::to_string)
            .or_else(|| tracks.iter().find_map(|t| t.thumbnail_url.clone()));

        tx.execute(
            "INSERT INTO local_playlists
                (id, name, description, source, source_id, thumbnail_url, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                description = excluded.description,
                source = excluded.source,
                source_id = excluded.source_id,
                thumbnail_url = COALESCE(excluded.thumbnail_url, local_playlists.thumbnail_url),
                updated_at = excluded.updated_at",
            params![
                id,
                name,
                description,
                source,
                source_id,
                resolved_thumb,
                now,
                now
            ],
        )?;

        tx.execute(
            "DELETE FROM local_playlist_tracks WHERE playlist_id = ?1",
            params![id],
        )?;

        for (pos, track) in tracks.iter().enumerate() {
            let json = serde_json::to_string(track)?;
            tx.execute(
                "INSERT INTO local_playlist_tracks (playlist_id, position, video_id, payload_json)
                 VALUES (?1, ?2, ?3, ?4)",
                params![id, pos as i64, track.video_id, json],
            )?;
        }

        tx.commit()?;
        Ok(LocalPlaylist {
            id: id.to_string(),
            name: name.to_string(),
            description: description.map(ToString::to_string),
            source: source.to_string(),
            source_id: source_id.map(ToString::to_string),
            thumbnail_url: resolved_thumb,
            track_count: tracks.len(),
            updated_at: now,
        })
    }

    /// Lists all local and Spotify-imported playlists sorted by last update descending.
    pub fn list_local_playlists(&self) -> Result<Vec<LocalPlaylist>> {
        let conn = self.conn.lock().expect("database mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT p.id, p.name, p.description, p.source, p.source_id, p.thumbnail_url,
                    COUNT(t.position) AS track_count, p.updated_at
             FROM local_playlists p
             LEFT JOIN local_playlist_tracks t ON p.id = t.playlist_id
             GROUP BY p.id
             ORDER BY p.updated_at DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(LocalPlaylist {
                id: r.get(0)?,
                name: r.get(1)?,
                description: r.get(2)?,
                source: r.get(3)?,
                source_id: r.get(4)?,
                thumbnail_url: r.get(5)?,
                track_count: r.get::<_, i64>(6)?.max(0) as usize,
                updated_at: r.get(7)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Fetches a local playlist header and its ordered tracks.
    pub fn get_local_playlist(&self, id: &str) -> Result<Option<LocalPlaylistDetail>> {
        let conn = self.conn.lock().expect("database mutex poisoned");
        let header = conn
            .query_row(
                "SELECT id, name, description, source, source_id, thumbnail_url, updated_at
                 FROM local_playlists WHERE id = ?1",
                params![id],
                |r| {
                    Ok(LocalPlaylist {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        description: r.get(2)?,
                        source: r.get(3)?,
                        source_id: r.get(4)?,
                        thumbnail_url: r.get(5)?,
                        track_count: 0,
                        updated_at: r.get(6)?,
                    })
                },
            )
            .optional()?;

        let Some(mut playlist) = header else {
            return Ok(None);
        };

        let mut stmt = conn.prepare(
            "SELECT payload_json FROM local_playlist_tracks
             WHERE playlist_id = ?1 ORDER BY position ASC",
        )?;
        let rows = stmt.query_map(params![id], |r| r.get::<_, String>(0))?;
        let mut tracks = Vec::new();
        for row in rows {
            if let Ok(t) = serde_json::from_str::<Track>(&row?) {
                tracks.push(t);
            }
        }
        playlist.track_count = tracks.len();
        Ok(Some(LocalPlaylistDetail { playlist, tracks }))
    }

    /// Appends a track to an existing local playlist.
    pub fn add_track_to_local_playlist(&self, playlist_id: &str, track: &Track) -> Result<()> {
        let mut conn = self.conn.lock().expect("database mutex poisoned");
        let tx = conn.transaction()?;
        let next_pos: i64 = tx.query_row(
            "SELECT COALESCE(MAX(position), -1) + 1 FROM local_playlist_tracks WHERE playlist_id = ?1",
            params![playlist_id],
            |r| r.get(0),
        )?;
        let json = serde_json::to_string(track)?;
        tx.execute(
            "INSERT INTO local_playlist_tracks (playlist_id, position, video_id, payload_json)
             VALUES (?1, ?2, ?3, ?4)",
            params![playlist_id, next_pos, track.video_id, json],
        )?;
        tx.execute(
            "UPDATE local_playlists
             SET thumbnail_url = COALESCE(thumbnail_url, ?2),
                 updated_at = ?3
             WHERE id = ?1",
            params![playlist_id, track.thumbnail_url, unix_now()],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Removes the track at `position` from `playlist_id` and compacts remaining positions.
    pub fn remove_track_from_local_playlist(
        &self,
        playlist_id: &str,
        position: usize,
    ) -> Result<()> {
        let mut conn = self.conn.lock().expect("database mutex poisoned");
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM local_playlist_tracks WHERE playlist_id = ?1 AND position = ?2",
            params![playlist_id, position as i64],
        )?;

        let remaining: Vec<(String, String)> = {
            let mut stmt = tx.prepare(
                "SELECT video_id, payload_json FROM local_playlist_tracks
                 WHERE playlist_id = ?1 ORDER BY position ASC",
            )?;
            let mapped = stmt.query_map(params![playlist_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
            mapped.collect::<std::result::Result<Vec<_>, _>>()?
        };

        tx.execute(
            "DELETE FROM local_playlist_tracks WHERE playlist_id = ?1",
            params![playlist_id],
        )?;

        for (new_pos, (vid, json)) in remaining.into_iter().enumerate() {
            tx.execute(
                "INSERT INTO local_playlist_tracks (playlist_id, position, video_id, payload_json)
                 VALUES (?1, ?2, ?3, ?4)",
                params![playlist_id, new_pos as i64, vid, json],
            )?;
        }

        tx.execute(
            "UPDATE local_playlists SET updated_at = ?2 WHERE id = ?1",
            params![playlist_id, unix_now()],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Deletes a local playlist and all of its track entries.
    pub fn delete_local_playlist(&self, id: &str) -> Result<()> {
        let mut conn = self.conn.lock().expect("database mutex poisoned");
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM local_playlist_tracks WHERE playlist_id = ?1",
            params![id],
        )?;
        tx.execute("DELETE FROM local_playlists WHERE id = ?1", params![id])?;
        tx.commit()?;
        Ok(())
    }

    /// Returns persistent per-track lyrics timing offset record, if saved.
    pub fn get_lyrics_offset_entry(&self, video_id: &str) -> Result<Option<LyricsOffsetEntry>> {
        let conn = self.conn.lock().expect("database mutex poisoned");
        let row = conn
            .query_row(
                "SELECT offset_ms, is_auto FROM lyrics_offsets WHERE video_id = ?1",
                params![video_id],
                |r| {
                    Ok(LyricsOffsetEntry {
                        offset_ms: r.get(0)?,
                        is_auto: r.get::<_, i64>(1)? != 0,
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    /// Saves persistent per-track lyrics timing offset record (`is_auto` = automatic vs manual,
    /// always upserting even when `offset_ms == 0` so already-aligned tracks are remembered).
    pub fn set_lyrics_offset_entry(
        &self,
        video_id: &str,
        offset_ms: i64,
        is_auto: bool,
    ) -> Result<()> {
        let conn = self.conn.lock().expect("database mutex poisoned");
        let clamped = offset_ms.clamp(-30_000, 30_000);
        conn.execute(
            "INSERT INTO lyrics_offsets (video_id, offset_ms, is_auto, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(video_id) DO UPDATE SET
               offset_ms = excluded.offset_ms,
               is_auto = excluded.is_auto,
               updated_at = excluded.updated_at",
            params![video_id, clamped, i64::from(is_auto), unix_now()],
        )?;
        Ok(())
    }

    /// Returns persistent per-track lyrics timing offset in milliseconds (`0` if unset).
    pub fn get_lyrics_offset_ms(&self, video_id: &str) -> Result<i64> {
        Ok(self
            .get_lyrics_offset_entry(video_id)?
            .map(|e| e.offset_ms)
            .unwrap_or(0))
    }

    /// Saves manual persistent per-track lyrics timing offset (clamped to `±30_000` ms).
    pub fn set_lyrics_offset_ms(&self, video_id: &str, offset_ms: i64) -> Result<()> {
        self.set_lyrics_offset_entry(video_id, offset_ms, false)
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

    fn sample_track(id: &str, title: &str) -> Track {
        Track {
            video_id: id.into(),
            title: title.into(),
            artists: vec![crate::models::ArtistRef {
                name: "Artist".into(),
                browse_id: None,
            }],
            album: None,
            duration_secs: Some(180),
            thumbnail_url: Some(format!("https://img/{id}.jpg")),
            is_explicit: false,
        }
    }

    #[test]
    fn liked_tracks_roundtrip_and_merge() {
        let db = Database::open_in_memory().unwrap();
        let t1 = sample_track("v1", "Local Like");
        let t2 = sample_track("v2", "Remote One");
        let t3 = sample_track("v3", "Remote Two");

        db.set_track_liked(&t1, true).unwrap();
        assert!(db.list_liked_video_ids().unwrap().contains("v1"));

        db.merge_synced_liked_tracks(&[t2.clone(), t3.clone()])
            .unwrap();
        let ids = db.list_liked_video_ids().unwrap();
        assert_eq!(ids.len(), 3);
        assert!(ids.contains("v1"));
        assert!(ids.contains("v2"));
        assert!(ids.contains("v3"));

        db.set_track_liked(&t1, false).unwrap();
        let remaining = db.list_liked_tracks().unwrap();
        assert_eq!(remaining.len(), 2);
        assert_eq!(remaining[0].video_id, "v2");
        assert_eq!(remaining[1].video_id, "v3");
    }

    #[test]
    fn local_playlists_crud_and_remove() {
        let db = Database::open_in_memory().unwrap();
        let t1 = sample_track("a1", "One");
        let t2 = sample_track("a2", "Two");
        let t3 = sample_track("a3", "Three");

        let pl = db
            .create_local_playlist(
                "pl_1",
                "Late Night",
                Some("Imported vibe"),
                "spotify",
                Some("sp_1"),
                None,
                &[t1.clone(), t2.clone()],
            )
            .unwrap();
        assert_eq!(pl.track_count, 2);
        assert_eq!(pl.thumbnail_url.as_deref(), Some("https://img/a1.jpg"));

        db.add_track_to_local_playlist("pl_1", &t3).unwrap();
        let detail = db.get_local_playlist("pl_1").unwrap().unwrap();
        assert_eq!(detail.tracks.len(), 3);
        assert_eq!(detail.tracks[2].video_id, "a3");

        db.remove_track_from_local_playlist("pl_1", 1).unwrap();
        let after_remove = db.get_local_playlist("pl_1").unwrap().unwrap();
        assert_eq!(after_remove.tracks.len(), 2);
        assert_eq!(after_remove.tracks[0].video_id, "a1");
        assert_eq!(after_remove.tracks[1].video_id, "a3");

        let list = db.list_local_playlists().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].track_count, 2);

        db.delete_local_playlist("pl_1").unwrap();
        assert!(db.get_local_playlist("pl_1").unwrap().is_none());
        assert!(db.list_local_playlists().unwrap().is_empty());
    }

    #[test]
    fn lyrics_offset_roundtrip() {
        let db = Database::open_in_memory().unwrap();
        assert!(db.get_lyrics_offset_entry("vid_off").unwrap().is_none());
        assert_eq!(db.get_lyrics_offset_ms("vid_off").unwrap(), 0);

        db.set_lyrics_offset_ms("vid_off", 750).unwrap();
        assert_eq!(
            db.get_lyrics_offset_entry("vid_off").unwrap(),
            Some(LyricsOffsetEntry {
                offset_ms: 750,
                is_auto: false
            })
        );
        assert_eq!(db.get_lyrics_offset_ms("vid_off").unwrap(), 750);

        db.set_lyrics_offset_entry("vid_off", -1250, true).unwrap();
        assert_eq!(
            db.get_lyrics_offset_entry("vid_off").unwrap(),
            Some(LyricsOffsetEntry {
                offset_ms: -1250,
                is_auto: true
            })
        );

        // Clamped to +/-30_000 ms
        db.set_lyrics_offset_ms("vid_off", 45_000).unwrap();
        assert_eq!(db.get_lyrics_offset_ms("vid_off").unwrap(), 30_000);
        db.set_lyrics_offset_ms("vid_off", -45_000).unwrap();
        assert_eq!(db.get_lyrics_offset_ms("vid_off").unwrap(), -30_000);

        // Saving 0 remembers explicit aligned/reset state (persists entry with 0ms)
        db.set_lyrics_offset_entry("vid_off", 0, true).unwrap();
        assert_eq!(
            db.get_lyrics_offset_entry("vid_off").unwrap(),
            Some(LyricsOffsetEntry {
                offset_ms: 0,
                is_auto: true
            })
        );
        assert_eq!(db.get_lyrics_offset_ms("vid_off").unwrap(), 0);
    }
}
