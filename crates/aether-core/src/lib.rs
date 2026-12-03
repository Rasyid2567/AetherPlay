pub mod auth;
pub mod config;
pub mod db;
pub mod models;
pub mod palette;

pub use auth::{AuthStore, OAuthClientConfig, SpotifyAuth, YtmAccountAuth, YtmOAuthSession};
pub use config::{AppPaths, Settings};
pub use db::{AudioCacheEntry, CachedLyrics, Database, LyricsOffsetEntry};
pub use models::{
    format_duration, AccentPalette, AlbumRef, ArtistRef, AudioQuality, CollectionDetail,
    CollectionKind, HomeSection, LibraryTab, LocalPlaylist, LocalPlaylistDetail, RepeatMode,
    SearchFilter, SearchResults, ShelfItem, SponsorSegment, SpotifyPlaylistSummary,
    SpotifyTrackSeed, Track, YtmAccountInfo, YtmLibrarySnapshot,
};
pub use palette::extract_palette_from_bytes;
