pub mod config;
pub mod db;
pub mod models;
pub mod palette;

pub use config::{AppPaths, Settings};
pub use db::{AudioCacheEntry, CachedLyrics, Database};
pub use models::{
    format_duration, AccentPalette, AlbumRef, ArtistRef, AudioQuality, CollectionDetail,
    CollectionKind, HomeSection, RepeatMode, SearchFilter, SearchResults, ShelfItem,
    SponsorSegment, Track,
};
pub use palette::extract_palette_from_bytes;
