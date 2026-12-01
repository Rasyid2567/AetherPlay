use std::time::Instant;

use aether_audio::AudioEvent;
use aether_core::{
    AudioQuality, CollectionDetail, HomeSection, SearchFilter, SearchResults, SponsorSegment, Track,
};
use aether_lyrics::LyricsDocument;
use iced::widget::scrollable;
use iced::{keyboard, window, Size};

use crate::mpris::MprisCommand;
use crate::thumb_cache::LoadedThumb;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Page {
    Home,
    Search,
    Collection(String),
    Lyrics,
    Settings,
}

#[derive(Debug, Clone)]
pub enum Message {
    // Navigation & layout
    Navigate(Page),
    GoBack,
    GoForward,
    ToggleSidebar,
    ToggleQueueDrawer,
    ToggleLyricsFullscreen,

    // Quick Search (Ctrl+K)
    OpenQuickSearch,
    CloseQuickSearch,
    QuickSearchInput(String),
    QuickSearchMove(i32),
    QuickSearchConfirm,

    // Home & Collection browsing
    RefreshHome,
    HomeLoaded(Result<Vec<HomeSection>, String>),
    OpenCollection(String),
    CollectionLoaded {
        browse_id: String,
        result: Result<CollectionDetail, String>,
    },

    // Search
    SearchInput(String),
    SearchFilterChanged(SearchFilter),
    SearchSubmit,
    SearchDebounceTick(u64),
    SearchCompleted {
        gen: u64,
        result: Result<SearchResults, String>,
    },
    QuickSearchCompleted {
        gen: u64,
        result: Result<SearchResults, String>,
    },

    // Queue & Playback controls
    PlayTrack(Track),
    PlayTrackList {
        tracks: Vec<Track>,
        start_index: usize,
    },
    EnqueueTrack(Track),
    EnqueueTracks(Vec<Track>),
    JumpToQueue(usize),
    RemoveFromQueue(usize),
    ClearQueue,
    TogglePlayPause,
    NextTrack,
    PrevTrack,
    ToggleShuffle,
    CycleRepeat,
    SeekChanged(f64),
    SeekReleased,
    SeekAbsolute(f64),
    VolumeChanged(f64),
    ToggleMute,

    // Async playback & background metadata
    StreamResolved {
        gen: u64,
        video_id: String,
        result: Result<ResolvedTarget, String>,
    },
    GaplessResolved {
        gen: u64,
        video_id: String,
        result: Result<ResolvedTarget, String>,
    },
    RadioLoaded {
        seed_video_id: String,
        result: Result<Vec<Track>, String>,
    },
    SponsorSegmentsLoaded {
        video_id: String,
        segments: Vec<SponsorSegment>,
    },
    AudioEvent(AudioEvent),

    // Lyrics
    LyricsLoaded {
        video_id: String,
        doc: Option<LyricsDocument>,
    },
    LyricsScrolled(scrollable::Viewport),
    ResyncLyrics,

    // Visuals & animation
    ThumbLoaded {
        url: String,
        size: crate::thumb_cache::ThumbSize,
        loaded: Option<LoadedThumb>,
    },
    AnimationTick(Instant),

    // Settings
    SetAudioQuality(AudioQuality),
    ToggleSponsorBlock(bool),
    ToggleAutoplayRadio(bool),
    ToggleDynamicAccent(bool),
    ToggleLyricsLowPower(bool),
    ToggleLyricsRomanization(bool),
    SetCacheLimitMb(u64),
    ClearAudioCache,

    // Window, keyboard, MPRIS2, notifications
    WindowResized(Size),
    WindowDrag,
    WindowMinimize,
    WindowToggleMaximize,
    WindowClose,
    CloseRequested(window::Id),
    KeyEvent(keyboard::Event),
    MprisCommand(MprisCommand),
    Noop,
}

/// Target resolved for playback: either a cached local file or a remote audio stream.
#[derive(Debug, Clone)]
pub enum ResolvedTarget {
    CachedFile(std::path::PathBuf),
    RemoteStream {
        url: String,
        user_agent: String,
        mime_type: String,
    },
}
