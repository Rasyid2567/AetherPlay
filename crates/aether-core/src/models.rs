use serde::{Deserialize, Serialize};

/// Reference to a track artist, optionally linked to an InnerTube browse ID.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtistRef {
    pub name: String,
    pub browse_id: Option<String>,
}

/// Reference to an album, optionally linked to an InnerTube browse ID.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlbumRef {
    pub title: String,
    pub browse_id: Option<String>,
}

/// Core playable track representation across YTM, cache, queue, lyrics, and UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Track {
    pub video_id: String,
    pub title: String,
    pub artists: Vec<ArtistRef>,
    pub album: Option<AlbumRef>,
    pub duration_secs: Option<u64>,
    pub thumbnail_url: Option<String>,
    pub is_explicit: bool,
}

impl Track {
    /// Returns a display-ready comma-separated artist string.
    pub fn artist_display(&self) -> String {
        if self.artists.is_empty() {
            "Unknown Artist".to_string()
        } else {
            self.artists
                .iter()
                .map(|a| a.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        }
    }

    /// Returns the primary artist name if available.
    pub fn primary_artist(&self) -> &str {
        self.artists
            .first()
            .map(|a| a.name.as_str())
            .unwrap_or("Unknown Artist")
    }

    /// Formats duration as `M:SS` or `H:MM:SS`.
    pub fn duration_display(&self) -> String {
        match self.duration_secs {
            Some(secs) => format_duration(secs),
            None => "--:--".to_string(),
        }
    }
}

/// Formats seconds into `M:SS` or `H:MM:SS`.
pub fn format_duration(total_secs: u64) -> String {
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}")
    } else {
        format!("{mins}:{secs:02}")
    }
}

/// Item displayed inside a Home or Browse shelf.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShelfItem {
    Track(Track),
    Album {
        browse_id: String,
        title: String,
        subtitle: String,
        thumbnail_url: Option<String>,
    },
    Playlist {
        browse_id: String,
        title: String,
        subtitle: String,
        thumbnail_url: Option<String>,
    },
    Artist {
        browse_id: String,
        name: String,
        subtitle: String,
        thumbnail_url: Option<String>,
    },
}

/// Horizontal or grid section on the Home feed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HomeSection {
    pub title: String,
    pub items: Vec<ShelfItem>,
}

/// Kind of browsable collection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CollectionKind {
    Album,
    Playlist,
    Artist,
}

/// Detailed view of an album, playlist, or artist top songs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollectionDetail {
    pub browse_id: String,
    pub kind: CollectionKind,
    pub title: String,
    pub subtitle: String,
    pub description: Option<String>,
    pub thumbnail_url: Option<String>,
    pub tracks: Vec<Track>,
}

/// Search category filter supported by YouTube Music InnerTube.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum SearchFilter {
    #[default]
    All,
    Songs,
    Videos,
    Albums,
    Artists,
    Playlists,
}

impl SearchFilter {
    /// Display label for filter chips.
    pub fn label(&self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Songs => "Songs",
            Self::Videos => "Videos",
            Self::Albums => "Albums",
            Self::Artists => "Artists",
            Self::Playlists => "Playlists",
        }
    }

    /// All filter variants in UI display order.
    pub const ALL: [Self; 6] = [
        Self::All,
        Self::Songs,
        Self::Albums,
        Self::Artists,
        Self::Playlists,
        Self::Videos,
    ];
}

/// Aggregated search results parsed from InnerTube.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchResults {
    pub tracks: Vec<Track>,
    pub albums: Vec<ShelfItem>,
    pub artists: Vec<ShelfItem>,
    pub playlists: Vec<ShelfItem>,
}

/// SponsorBlock segment to auto-skip during playback.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SponsorSegment {
    pub category: String,
    pub start_secs: f64,
    pub end_secs: f64,
}

/// User preference for audio stream bitrate selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum AudioQuality {
    #[default]
    Auto,
    High,
    Medium,
    Low,
}

impl AudioQuality {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Auto => "Auto (Best Opus/AAC)",
            Self::High => "High (Max Quality)",
            Self::Medium => "Medium (~128 kbps)",
            Self::Low => "Low (~64 kbps)",
        }
    }

    pub const ALL: [Self; 4] = [Self::Auto, Self::High, Self::Medium, Self::Low];
}

/// Queue repeat mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum RepeatMode {
    #[default]
    Off,
    All,
    One,
}

impl RepeatMode {
    /// Cycles through Off -> All -> One -> Off.
    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::All => Self::One,
            Self::One => Self::Off,
        }
    }
}

/// Color palette extracted from album artwork for UI accents and the Apple Music shader.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AccentPalette {
    pub accent: [f32; 3],
    pub mesh: [[f32; 3]; 4],
}

impl Default for AccentPalette {
    fn default() -> Self {
        Self {
            accent: [0.58, 0.64, 0.98],
            mesh: [
                [0.14, 0.16, 0.30],
                [0.24, 0.14, 0.28],
                [0.10, 0.22, 0.28],
                [0.18, 0.12, 0.20],
            ],
        }
    }
}

/// Active tab within the Library page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LibraryTab {
    #[default]
    Playlists,
    Liked,
    Albums,
    Artists,
    History,
}

impl LibraryTab {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Playlists => "Playlists",
            Self::Liked => "Liked Songs",
            Self::Albums => "Albums",
            Self::Artists => "Artists",
            Self::History => "History",
        }
    }

    pub const ALL: [Self; 5] = [
        Self::Playlists,
        Self::Liked,
        Self::Albums,
        Self::Artists,
        Self::History,
    ];
}

/// Locally stored or Spotify-imported playlist summary stored in SQLite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalPlaylist {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub source: String,
    pub source_id: Option<String>,
    pub thumbnail_url: Option<String>,
    pub track_count: usize,
    pub updated_at: i64,
}

/// Full local/imported playlist detail including ordered matched tracks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalPlaylistDetail {
    pub playlist: LocalPlaylist,
    pub tracks: Vec<Track>,
}

/// Verified YouTube Music account profile metadata from `account/account_menu`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct YtmAccountInfo {
    pub name: String,
    pub handle: Option<String>,
    pub avatar_url: Option<String>,
}

/// Snapshot of the signed-in user's synced YouTube Music library.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct YtmLibrarySnapshot {
    pub playlists: Vec<ShelfItem>,
    pub liked_songs: Vec<Track>,
    pub albums: Vec<ShelfItem>,
    pub artists: Vec<ShelfItem>,
    pub history: Vec<Track>,
}

/// Spotify playlist metadata returned from Web API `/v1/me/playlists`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpotifyPlaylistSummary {
    pub id: String,
    pub name: String,
    pub owner: String,
    pub track_count: usize,
    pub thumbnail_url: Option<String>,
}

/// Track seed extracted from Spotify playlist/album/track before matching on YTM.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpotifyTrackSeed {
    pub title: String,
    pub artists: Vec<String>,
    pub duration_ms: Option<u64>,
    pub thumbnail_url: Option<String>,
}

impl SpotifyTrackSeed {
    pub fn primary_artist(&self) -> &str {
        self.artists.first().map(String::as_str).unwrap_or("")
    }

    pub fn duration_secs(&self) -> Option<u64> {
        self.duration_ms.map(|ms| (ms + 500) / 1000)
    }
}
