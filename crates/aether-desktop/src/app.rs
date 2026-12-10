use std::collections::HashSet;
use std::hash::{Hash, Hasher};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use aether_audio::{AudioCacheManager, AudioCommand, AudioEngine, AudioEvent, PlaybackClock};
use aether_core::{
    AccentPalette, AppPaths, AuthStore, CollectionDetail, Database, HomeSection, LibraryTab,
    LocalPlaylist, LocalPlaylistDetail, OAuthClientConfig, RepeatMode, SearchFilter, SearchResults,
    Settings, ShelfItem, SponsorSegment, SpotifyPlaylistSummary, Track, YtmAccountAuth,
    YtmLibrarySnapshot,
};
use aether_lyrics::{AudioSyncSource, AutoSyncOrigin, LyricsDocument, LyricsService, SyncLevel};
use aether_ytm::{
    ensure_fresh_spotify_token, fetch_sponsor_segments, fetch_spotify_liked_payload,
    fetch_spotify_oauth_payload, fetch_spotify_public, fetch_spotify_user_playlists,
    find_downloaded_google_client_json, is_ytdlp_available, open_url_in_browser,
    parse_google_client_json, parse_spotify_url, parse_ytm_cookie_input, poll_google_device_token,
    request_google_device_code, run_spotify_import_job, start_google_desktop_pkce_login,
    start_spotify_pkce_login, AuthHeaders, GoogleDeviceCode, GoogleOAuthFlow, ImportEvent,
    PlaybackTrackingSession, SpotifyTarget, YtmClient, SPOTIFY_LIKED_ID,
};
use futures_core::Stream;
use iced::clipboard;
use iced::gradient::{self, Linear};
use iced::keyboard::{self, key::Named};
use iced::widget::{column, container, operation, row, space, stack, text, Id};
use iced::{
    event, window, Background, Color, Degrees, Element, Length, Padding, Size, Subscription, Task,
    Theme,
};
use tokio::sync::mpsc;

use crate::message::{Message, Page, ResolvedTarget, YtmAuthTab};
use crate::mpris::{MprisCommand, MprisController, MprisSnapshot};
use crate::theme::{self, AetherPalette};
use crate::thumb_cache::{fetch_and_decode_thumb, ThumbCache, ThumbSize};
use crate::ui;

#[derive(Clone)]
struct SharedReceiver<T> {
    id: usize,
    rx: Arc<Mutex<Option<mpsc::UnboundedReceiver<T>>>>,
}

impl<T> Hash for SharedReceiver<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}

struct UnboundedRxStream<T> {
    rx: Option<mpsc::UnboundedReceiver<T>>,
}

impl<T> Stream for UnboundedRxStream<T> {
    type Item = T;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        match self.rx.as_mut() {
            Some(rx) => rx.poll_recv(cx),
            None => Poll::Pending,
        }
    }
}

fn spawn_audio_stream(data: &SharedReceiver<AudioEvent>) -> impl Stream<Item = Message> {
    struct Mapped(UnboundedRxStream<AudioEvent>);
    impl Stream for Mapped {
        type Item = Message;
        fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
            Pin::new(&mut self.0)
                .poll_next(cx)
                .map(|opt| opt.map(Message::AudioEvent))
        }
    }
    let rx = data.rx.lock().ok().and_then(|mut g| g.take());
    Mapped(UnboundedRxStream { rx })
}

fn spawn_mpris_stream(data: &SharedReceiver<MprisCommand>) -> impl Stream<Item = Message> {
    struct Mapped(UnboundedRxStream<MprisCommand>);
    impl Stream for Mapped {
        type Item = Message;
        fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
            Pin::new(&mut self.0)
                .poll_next(cx)
                .map(|opt| opt.map(Message::MprisCommand))
        }
    }
    let rx = data.rx.lock().ok().and_then(|mut g| g.take());
    Mapped(UnboundedRxStream { rx })
}

fn spawn_import_stream(data: &SharedReceiver<ImportEvent>) -> impl Stream<Item = Message> {
    struct Mapped(UnboundedRxStream<ImportEvent>);
    impl Stream for Mapped {
        type Item = Message;
        fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
            Pin::new(&mut self.0)
                .poll_next(cx)
                .map(|opt| opt.map(Message::ImportEvent))
        }
    }
    let rx = data.rx.lock().ok().and_then(|mut g| g.take());
    Mapped(UnboundedRxStream { rx })
}

#[derive(Debug, Clone)]
struct ActiveHistoryTracker {
    video_id: String,
    session: Option<PlaybackTrackingSession>,
    started_at: Instant,
    playback_ping_sent: bool,
    segment_start_secs: f64,
    last_pos_secs: f64,
    last_watchtime_ping_at: Instant,
    final_sent: bool,
}

pub struct AetherApp {
    paths: AppPaths,
    settings: Settings,
    auth_store: AuthStore,
    oauth_client: OAuthClientConfig,
    db: Arc<Database>,
    ytm: Arc<YtmClient>,
    lyrics_svc: Arc<LyricsService>,
    audio: AudioEngine,
    audio_cache: Arc<AudioCacheManager>,
    mpris: MprisController,
    audio_rx: SharedReceiver<AudioEvent>,
    mpris_rx: SharedReceiver<MprisCommand>,
    import_tx: mpsc::UnboundedSender<ImportEvent>,
    import_rx: SharedReceiver<ImportEvent>,

    // Navigation & layout
    page: Page,
    history_back: Vec<Page>,
    history_forward: Vec<Page>,
    queue_open: bool,
    lyrics_fullscreen: bool,
    window_size: Size,
    ytdlp_available: bool,

    // Discovery & search state
    home_sections: Vec<HomeSection>,
    home_loading: bool,
    home_error: Option<String>,
    recent_tracks: Vec<Track>,

    collection_detail: Option<CollectionDetail>,
    collection_loading: bool,
    collection_error: Option<String>,

    search_query: String,
    search_filter: SearchFilter,
    search_results: SearchResults,
    search_loading: bool,
    search_error: Option<String>,
    search_gen: u64,
    search_input_id: Id,

    quick_search_open: bool,
    quick_search_query: String,
    quick_search_results: SearchResults,
    quick_search_selected: usize,
    quick_search_loading: bool,
    quick_search_gen: u64,
    quick_search_input_id: Id,

    // Playback queue & active track
    queue: Vec<Track>,
    current_index: Option<usize>,
    shuffle: bool,
    repeat: RepeatMode,
    muted: bool,
    clock: PlaybackClock,
    seeking_preview: Option<f64>,
    stream_generation: u64,
    gapless_prefetched_for: Option<String>,
    gapless_queued_video_id: Option<String>,
    active_audio_source: Option<AudioSyncSource>,
    gapless_audio_source: Option<(String, AudioSyncSource)>,
    radio_fetching: bool,
    cached_bytes: u64,
    history_tracker: Option<ActiveHistoryTracker>,

    // SponsorBlock
    sponsor_segments: Vec<SponsorSegment>,
    skipped_segments: HashSet<usize>,

    // Lyrics & Apple Music animation
    active_lyrics: Option<LyricsDocument>,
    lyrics_loading: bool,
    lyrics_offset_ms: i64,
    lyrics_offset_has_saved: bool,
    lyrics_manual_touched: bool,
    lyrics_auto_syncing: bool,
    manual_scroll_until: Option<Instant>,
    lyrics_resync_gen: u64,
    lyrics_settle_until: Option<Instant>,
    anim_time: f32,
    last_tick: Instant,

    // Visuals & notifications
    thumbs: ThumbCache,
    current_palette: AccentPalette,
    target_palette: AccentPalette,
    palette_lerping: bool,
    toast: Option<(String, Instant)>,

    // Phase 2: Accounts, Library Sync & Spotify Import
    ytm_auth_tab: YtmAuthTab,
    ytm_oauth_flow: GoogleOAuthFlow,
    ytm_oauth_client_id: String,
    ytm_oauth_client_secret: String,
    editing_google_oauth: bool,
    editing_spotify_client: bool,
    ytm_device_pending: Option<GoogleDeviceCode>,
    ytm_oauth_gen: u64,
    ytm_oauth_cancel: Option<Arc<AtomicBool>>,
    ytm_cookie_input: String,
    ytm_connecting: bool,
    ytm_auth_error: Option<String>,
    spotify_client_id_input: String,
    spotify_connecting: bool,
    spotify_auth_error: Option<String>,
    spotify_playlists: Vec<SpotifyPlaylistSummary>,
    spotify_playlists_loading: bool,
    library_tab: LibraryTab,
    library_syncing: bool,
    library_error: Option<String>,
    ytm_library: YtmLibrarySnapshot,
    liked_tracks: Vec<Track>,
    liked_ids: HashSet<String>,
    local_playlists: Vec<LocalPlaylist>,
    active_local_playlist: Option<LocalPlaylistDetail>,
    show_create_playlist: bool,
    new_playlist_name: String,
    show_spotify_import: bool,
    spotify_url_input: String,
    import_status: Option<(String, usize, usize, usize)>,
    exporting_ytm: bool,
}

impl AetherApp {
    pub fn boot() -> (Self, Task<Message>) {
        let paths = AppPaths::discover().expect("XDG directories unavailable");
        let settings = Settings::load(&paths);
        let auth_store = AuthStore::load(&paths);
        let oauth_client = OAuthClientConfig::load(&paths);
        let db = Arc::new(Database::open(&paths.db_path).expect("SQLite init failed"));
        let ytm = Arc::new(YtmClient::new().expect("HTTP client init failed"));
        ytm.set_auth_paths(paths.clone());
        if let Some(ytm_auth) = &auth_store.ytm {
            ytm.set_auth(AuthHeaders::from_ytm_account(ytm_auth));
        }

        let (ytm_oauth_client_id, ytm_oauth_client_secret, ytm_oauth_flow) =
            if oauth_client.has_google() {
                let flow = match oauth_client.google_flow.as_deref() {
                    Some("device") => GoogleOAuthFlow::DeviceTv,
                    _ => GoogleOAuthFlow::DesktopLoopback,
                };
                (
                    oauth_client.google_client_id.clone().unwrap_or_default(),
                    oauth_client.google_client_secret.clone().unwrap_or_default(),
                    flow,
                )
            } else {
                auth_store
                    .ytm
                    .as_ref()
                    .and_then(|y| y.oauth.as_ref())
                    .map(|o| {
                        let flow = if o.flow == "device" {
                            GoogleOAuthFlow::DeviceTv
                        } else {
                            GoogleOAuthFlow::DesktopLoopback
                        };
                        (o.client_id.clone(), o.client_secret.clone(), flow)
                    })
                    .unwrap_or_default()
            };

        let lyrics_svc = Arc::new(LyricsService::new(Arc::clone(&db), Arc::clone(&ytm)));
        let audio_cache = Arc::new(AudioCacheManager::new(
            paths.audio_cache_dir.clone(),
            Arc::clone(&db),
        ));

        let (audio, audio_ev_rx) =
            AudioEngine::start(settings.volume).expect("libmpv initialization failed");
        let (mpris, mpris_cmd_rx) = MprisController::start();
        let (import_tx, import_ev_rx) = mpsc::unbounded_channel();

        let recent_tracks = db.list_recent_tracks(12).unwrap_or_default();
        let liked_tracks = db.list_liked_tracks().unwrap_or_default();
        let liked_ids = db.list_liked_video_ids().unwrap_or_default();
        let local_playlists = db.list_local_playlists().unwrap_or_default();
        let cached_bytes = audio_cache.total_size_bytes();
        let thumbs = ThumbCache::new(paths.thumb_cache_dir.clone());
        let ytdlp_available = is_ytdlp_available();

        let ytm_signed_in = auth_store.ytm.is_some();
        let sp_signed_in = auth_store.spotify.is_some();
        let spotify_client_id_input = oauth_client
            .spotify_client_id
            .clone()
            .or_else(|| auth_store.spotify.as_ref().map(|s| s.client_id.clone()))
            .unwrap_or_default();

        let mut app = Self {
            paths,
            settings,
            auth_store,
            oauth_client,
            db,
            ytm,
            lyrics_svc,
            audio,
            audio_cache,
            mpris,
            audio_rx: SharedReceiver {
                id: 1,
                rx: Arc::new(Mutex::new(Some(audio_ev_rx))),
            },
            mpris_rx: SharedReceiver {
                id: 2,
                rx: Arc::new(Mutex::new(Some(mpris_cmd_rx))),
            },
            import_tx,
            import_rx: SharedReceiver {
                id: 3,
                rx: Arc::new(Mutex::new(Some(import_ev_rx))),
            },
            page: Page::Home,
            history_back: Vec::new(),
            history_forward: Vec::new(),
            queue_open: false,
            lyrics_fullscreen: false,
            window_size: Size::new(1180.0, 760.0),
            ytdlp_available,
            home_sections: Vec::new(),
            home_loading: true,
            home_error: None,
            recent_tracks,
            collection_detail: None,
            collection_loading: false,
            collection_error: None,
            search_query: String::new(),
            search_filter: SearchFilter::All,
            search_results: SearchResults::default(),
            search_loading: false,
            search_error: None,
            search_gen: 0,
            search_input_id: Id::unique(),
            quick_search_open: false,
            quick_search_query: String::new(),
            quick_search_results: SearchResults::default(),
            quick_search_selected: 0,
            quick_search_loading: false,
            quick_search_gen: 0,
            quick_search_input_id: Id::unique(),
            queue: Vec::new(),
            current_index: None,
            shuffle: false,
            repeat: RepeatMode::Off,
            muted: false,
            clock: PlaybackClock::default(),
            seeking_preview: None,
            stream_generation: 0,
            gapless_prefetched_for: None,
            gapless_queued_video_id: None,
            active_audio_source: None,
            gapless_audio_source: None,
            radio_fetching: false,
            cached_bytes,
            history_tracker: None,
            sponsor_segments: Vec::new(),
            skipped_segments: HashSet::new(),
            active_lyrics: None,
            lyrics_loading: false,
            lyrics_offset_ms: 0,
            lyrics_offset_has_saved: false,
            lyrics_manual_touched: false,
            lyrics_auto_syncing: false,
            manual_scroll_until: None,
            lyrics_resync_gen: 0,
            lyrics_settle_until: None,
            anim_time: 0.0,
            last_tick: Instant::now(),
            thumbs,
            current_palette: AccentPalette::default(),
            target_palette: AccentPalette::default(),
            palette_lerping: false,
            toast: None,
            ytm_auth_tab: YtmAuthTab::OAuth2,
            ytm_oauth_flow,
            ytm_oauth_client_id,
            ytm_oauth_client_secret,
            editing_google_oauth: false,
            editing_spotify_client: false,
            ytm_device_pending: None,
            ytm_oauth_gen: 0,
            ytm_oauth_cancel: None,
            ytm_cookie_input: String::new(),
            ytm_connecting: false,
            ytm_auth_error: None,
            spotify_client_id_input,
            spotify_connecting: false,
            spotify_auth_error: None,
            spotify_playlists: Vec::new(),
            spotify_playlists_loading: sp_signed_in,
            library_tab: LibraryTab::default(),
            library_syncing: ytm_signed_in,
            library_error: None,
            ytm_library: YtmLibrarySnapshot::default(),
            liked_tracks,
            liked_ids,
            local_playlists,
            active_local_playlist: None,
            show_create_playlist: false,
            new_playlist_name: String::new(),
            show_spotify_import: false,
            spotify_url_input: String::new(),
            import_status: None,
            exporting_ytm: false,
        };

        let mut tasks = vec![app.fetch_home_task()];
        if ytm_signed_in {
            tasks.push(app.sync_ytm_library_task());
        }
        if sp_signed_in {
            tasks.push(app.refresh_spotify_playlists_task());
        }
        let recent_urls: Vec<String> = app
            .recent_tracks
            .iter()
            .filter_map(|t| t.thumbnail_url.clone())
            .collect();
        tasks.push(app.enqueue_thumbs(recent_urls, ThumbSize::Small256));

        (app, Task::batch(tasks))
    }

    pub fn title(&self) -> String {
        if let Some(t) = self.active_track() {
            format!("{} — {} · AetherPlay", t.title, t.artist_display())
        } else {
            "AetherPlay".to_string()
        }
    }

    pub fn theme(&self) -> Theme {
        self.palette().iced_theme()
    }

    fn palette(&self) -> AetherPalette {
        AetherPalette::build(&self.current_palette, self.settings.dynamic_accent)
    }

    fn active_track(&self) -> Option<&Track> {
        self.current_index.and_then(|idx| self.queue.get(idx))
    }

    fn sidebar_collapsed(&self) -> bool {
        self.settings.sidebar_collapsed || self.window_size.width < 920.0
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let audio_sub = Subscription::run_with(self.audio_rx.clone(), spawn_audio_stream);
        let mpris_sub = Subscription::run_with(self.mpris_rx.clone(), spawn_mpris_stream);
        let import_sub = Subscription::run_with(self.import_rx.clone(), spawn_import_stream);
        let resize_sub = window::resize_events().map(|(_id, size)| Message::WindowResized(size));
        let close_sub = window::close_requests().map(Message::CloseRequested);

        let key_sub = event::listen_with(|ev, status, _win| match ev {
            event::Event::Keyboard(ke) => match (&ke, status) {
                // Always capture global hotkeys Ctrl+K, Ctrl+L, and Escape.
                (
                    keyboard::Event::KeyPressed {
                        key: keyboard::Key::Character(c),
                        modifiers,
                        ..
                    },
                    _,
                ) if modifiers.control()
                    && (c.eq_ignore_ascii_case("k") || c.eq_ignore_ascii_case("l")) =>
                {
                    Some(Message::KeyEvent(ke))
                }
                (
                    keyboard::Event::KeyPressed {
                        key: keyboard::Key::Named(Named::Escape | Named::ArrowUp | Named::ArrowDown),
                        ..
                    },
                    _,
                ) => Some(Message::KeyEvent(ke)),
                (_, event::Status::Ignored) => Some(Message::KeyEvent(ke)),
                _ => None,
            },
            _ => None,
        });

        let lyrics_visible = self.lyrics_fullscreen || self.page == Page::Lyrics;
        let settle_active = lyrics_visible
            && self
                .lyrics_settle_until
                .map(|t| Instant::now() < t)
                .unwrap_or(false);
        let animate_shader = lyrics_visible && !self.settings.lyrics_low_power && self.clock.is_playing;
        let needs_tick = (self.clock.is_playing && !self.clock.is_buffering)
            || self.palette_lerping
            || settle_active
            || animate_shader
            || self.toast.is_some();

        let tick_sub = if needs_tick {
            window::frames().map(Message::AnimationTick)
        } else {
            Subscription::none()
        };

        Subscription::batch([
            audio_sub,
            mpris_sub,
            import_sub,
            resize_sub,
            close_sub,
            key_sub,
            tick_sub,
        ])
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Navigate(page) => {
                self.lyrics_fullscreen = false;
                if self.page != page {
                    self.history_back.push(self.page.clone());
                    self.history_forward.clear();
                    self.page = page.clone();
                    if page == Page::Search {
                        return operation::focus(self.search_input_id.clone());
                    }
                }
                Task::none()
            }
            Message::GoBack => {
                if let Some(prev) = self.history_back.pop() {
                    self.history_forward.push(self.page.clone());
                    self.page = prev.clone();
                    if let Page::LocalPlaylist(id) = prev {
                        return self.load_local_playlist_view(&id);
                    }
                }
                Task::none()
            }
            Message::GoForward => {
                if let Some(next) = self.history_forward.pop() {
                    self.history_back.push(self.page.clone());
                    self.page = next.clone();
                    if let Page::LocalPlaylist(id) = next {
                        return self.load_local_playlist_view(&id);
                    }
                }
                Task::none()
            }
            Message::ToggleSidebar => {
                self.settings.sidebar_collapsed = !self.settings.sidebar_collapsed;
                self.save_settings();
                Task::none()
            }
            Message::ToggleQueueDrawer => {
                self.queue_open = !self.queue_open;
                Task::none()
            }
            Message::ToggleLyricsFullscreen => {
                self.lyrics_fullscreen = !self.lyrics_fullscreen;
                self.lyrics_settle_until = Some(Instant::now() + Duration::from_millis(1400));
                Task::none()
            }

            // Quick Search (Ctrl+K)
            Message::OpenQuickSearch => {
                self.quick_search_open = true;
                self.quick_search_selected = 0;
                operation::focus(self.quick_search_input_id.clone())
            }
            Message::CloseQuickSearch => {
                self.quick_search_open = false;
                Task::none()
            }
            Message::QuickSearchInput(q) => {
                self.quick_search_query = q.clone();
                self.quick_search_selected = 0;
                self.quick_search_gen += 1;
                let gen = self.quick_search_gen;
                if q.trim().is_empty() {
                    self.quick_search_results = SearchResults::default();
                    self.quick_search_loading = false;
                    return Task::none();
                }
                self.quick_search_loading = true;
                let ytm = Arc::clone(&self.ytm);
                Task::perform(
                    async move {
                        tokio::time::sleep(Duration::from_millis(260)).await;
                        ytm.search(&q, SearchFilter::Songs)
                            .await
                            .map_err(|e| e.to_string())
                    },
                    move |result| Message::QuickSearchCompleted { gen, result },
                )
            }
            Message::QuickSearchConfirm => {
                if self
                    .quick_search_results
                    .tracks
                    .get(self.quick_search_selected)
                    .is_some()
                {
                    self.quick_search_open = false;
                    let tracks = self.quick_search_results.tracks.clone();
                    let start = self.quick_search_selected;
                    return self.start_track_list(tracks, start);
                }
                Task::none()
            }
            Message::QuickSearchMove(delta) => {
                let len = self.quick_search_results.tracks.len().min(8);
                if len > 0 {
                    let cur = self.quick_search_selected as i32;
                    let next = (cur + delta).clamp(0, len as i32 - 1) as usize;
                    self.quick_search_selected = next;
                }
                Task::none()
            }
            Message::QuickSearchCompleted { gen, result } => {
                if gen != self.quick_search_gen {
                    return Task::none();
                }
                self.quick_search_loading = false;
                if let Ok(res) = result {
                    let urls: Vec<String> = res
                        .tracks
                        .iter()
                        .take(8)
                        .filter_map(|t| t.thumbnail_url.clone())
                        .collect();
                    self.quick_search_results = res;
                    return self.enqueue_thumbs(urls, ThumbSize::Small256);
                }
                Task::none()
            }

            // Home & Collection
            Message::RefreshHome => {
                self.home_loading = true;
                self.home_error = None;
                self.fetch_home_task()
            }
            Message::HomeLoaded(res) => {
                self.home_loading = false;
                match res {
                    Ok(sections) => {
                        let urls: Vec<String> = sections
                            .iter()
                            .flat_map(|s| s.items.iter().take(14))
                            .filter_map(shelf_thumb_url)
                            .take(18)
                            .collect();
                        self.home_sections = sections;
                        self.home_error = None;
                        self.enqueue_thumbs(urls, ThumbSize::Small256)
                    }
                    Err(e) => {
                        self.home_error = Some(e);
                        Task::none()
                    }
                }
            }
            Message::OpenCollection(browse_id) => {
                self.lyrics_fullscreen = false;
                let target_page = Page::Collection(browse_id.clone());
                if self.page != target_page {
                    self.history_back.push(self.page.clone());
                    self.history_forward.clear();
                    self.page = target_page;
                }
                self.collection_loading = true;
                self.collection_error = None;
                self.collection_detail = None;
                let ytm = Arc::clone(&self.ytm);
                let bid = browse_id.clone();
                Task::perform(
                    async move { ytm.browse_collection(&bid).await.map_err(|e| e.to_string()) },
                    move |result| Message::CollectionLoaded { browse_id, result },
                )
            }
            Message::CollectionLoaded { browse_id, result } => {
                if self.page != Page::Collection(browse_id) {
                    return Task::none();
                }
                self.collection_loading = false;
                match result {
                    Ok(col) => {
                        let mut tasks = Vec::new();
                        if let Some(u) = &col.thumbnail_url {
                            tasks.push(self.enqueue_thumbs(vec![u.clone()], ThumbSize::Large600));
                        }
                        let track_urls: Vec<String> = col
                            .tracks
                            .iter()
                            .take(20)
                            .filter_map(|t| t.thumbnail_url.clone())
                            .collect();
                        tasks.push(self.enqueue_thumbs(track_urls, ThumbSize::Small256));
                        self.collection_detail = Some(col);
                        Task::batch(tasks)
                    }
                    Err(e) => {
                        self.collection_error = Some(e);
                        Task::none()
                    }
                }
            }

            // Search page
            Message::SearchInput(q) => {
                self.search_query = q.clone();
                self.search_gen += 1;
                let gen = self.search_gen;
                if q.trim().is_empty() {
                    self.search_loading = false;
                    self.search_results = SearchResults::default();
                    return Task::none();
                }
                Task::perform(
                    async move {
                        tokio::time::sleep(Duration::from_millis(320)).await;
                        gen
                    },
                    Message::SearchDebounceTick,
                )
            }
            Message::SearchDebounceTick(gen) => {
                if gen == self.search_gen && !self.search_query.trim().is_empty() {
                    return self.trigger_search();
                }
                Task::none()
            }
            Message::SearchFilterChanged(filter) => {
                self.search_filter = filter;
                if !self.search_query.trim().is_empty() {
                    return self.trigger_search();
                }
                Task::none()
            }
            Message::SearchSubmit => self.trigger_search(),
            Message::SearchCompleted { gen, result } => {
                if gen != self.search_gen {
                    return Task::none();
                }
                self.search_loading = false;
                match result {
                    Ok(res) => {
                        let mut urls: Vec<String> = res
                            .tracks
                            .iter()
                            .take(16)
                            .filter_map(|t| t.thumbnail_url.clone())
                            .collect();
                        urls.extend(
                            res.albums
                                .iter()
                                .chain(res.artists.iter())
                                .chain(res.playlists.iter())
                                .take(16)
                                .filter_map(shelf_thumb_url),
                        );
                        self.search_results = res;
                        self.search_error = None;
                        self.enqueue_thumbs(urls, ThumbSize::Small256)
                    }
                    Err(e) => {
                        self.search_error = Some(e);
                        Task::none()
                    }
                }
            }

            // Playback & Queue
            Message::PlayTrack(track) => self.start_track_list(vec![track], 0),
            Message::PlayTrackList {
                tracks,
                start_index,
            } => self.start_track_list(tracks, start_index),
            Message::EnqueueTrack(track) => {
                let thumb = track.thumbnail_url.clone();
                let was_empty = self.queue.is_empty();
                self.queue.push(track);
                self.show_toast("Added to queue");
                let mut tasks = Vec::new();
                if let Some(u) = thumb {
                    tasks.push(self.enqueue_thumbs(vec![u], ThumbSize::Small256));
                }
                if was_empty {
                    tasks.push(self.play_index(0));
                } else {
                    self.sync_mpris(false);
                }
                Task::batch(tasks)
            }
            Message::EnqueueTracks(tracks) => {
                let count = tracks.len();
                let was_empty = self.queue.is_empty();
                let urls: Vec<String> = tracks
                    .iter()
                    .take(20)
                    .filter_map(|t| t.thumbnail_url.clone())
                    .collect();
                self.queue.extend(tracks);
                self.show_toast(&format!("Queued {count} tracks"));
                let mut tasks = vec![self.enqueue_thumbs(urls, ThumbSize::Small256)];
                if was_empty && !self.queue.is_empty() {
                    tasks.push(self.play_index(0));
                } else {
                    self.sync_mpris(false);
                }
                Task::batch(tasks)
            }
            Message::JumpToQueue(idx) => {
                if idx < self.queue.len() {
                    return self.play_index(idx);
                }
                Task::none()
            }
            Message::RemoveFromQueue(idx) => {
                if idx >= self.queue.len() {
                    return Task::none();
                }
                self.queue.remove(idx);
                if let Some(cur) = self.current_index {
                    if idx == cur {
                        if self.queue.is_empty() {
                            let flush = self.flush_active_history(true);
                            self.history_tracker = None;
                            self.current_index = None;
                            self.lyrics_offset_ms = 0;
                            self.lyrics_offset_has_saved = false;
                            self.lyrics_manual_touched = false;
                            self.lyrics_auto_syncing = false;
                            self.active_audio_source = None;
                            self.gapless_audio_source = None;
                            self.audio.send(AudioCommand::Stop);
                            self.clock.reset(0.0);
                            self.sync_mpris(true);
                            return flush;
                        } else {
                            let next_idx = cur.min(self.queue.len() - 1);
                            return self.play_index(next_idx);
                        }
                    } else if idx < cur {
                        self.current_index = Some(cur - 1);
                    }
                }
                self.sync_mpris(false);
                Task::none()
            }
            Message::ClearQueue => {
                let flush = self.flush_active_history(true);
                self.history_tracker = None;
                self.queue.clear();
                self.current_index = None;
                self.active_lyrics = None;
                self.lyrics_offset_ms = 0;
                self.lyrics_offset_has_saved = false;
                self.lyrics_manual_touched = false;
                self.lyrics_auto_syncing = false;
                self.active_audio_source = None;
                self.gapless_audio_source = None;
                self.lyrics_settle_until = None;
                self.gapless_queued_video_id = None;
                self.gapless_prefetched_for = None;
                self.audio.send(AudioCommand::Stop);
                self.clock.reset(0.0);
                self.sync_mpris(true);
                flush
            }
            Message::TogglePlayPause => {
                if self.active_track().is_none() {
                    if !self.queue.is_empty() {
                        return self.play_index(0);
                    }
                    return Task::none();
                }
                self.audio.send(AudioCommand::TogglePause);
                Task::none()
            }
            Message::NextTrack => {
                if let Some(next_idx) = self.next_queue_index(true) {
                    return self.play_index(next_idx);
                }
                Task::none()
            }
            Message::PrevTrack => {
                if self.clock.current_secs() > 3.0 {
                    let task = self.on_history_seek(0.0);
                    self.audio.send(AudioCommand::SeekAbsolute(0.0));
                    self.clock.update_position(0.0);
                    self.mpris.emit_seeked(0.0);
                    return task;
                }
                if let Some(cur) = self.current_index {
                    if cur > 0 {
                        return self.play_index(cur - 1);
                    } else if self.repeat == RepeatMode::All && !self.queue.is_empty() {
                        return self.play_index(self.queue.len() - 1);
                    }
                }
                Task::none()
            }
            Message::ToggleShuffle => {
                self.shuffle = !self.shuffle;
                self.gapless_queued_video_id = None;
                self.gapless_prefetched_for = None;
                self.sync_mpris(false);
                Task::none()
            }
            Message::CycleRepeat => {
                self.repeat = self.repeat.next();
                self.gapless_queued_video_id = None;
                self.gapless_prefetched_for = None;
                self.sync_mpris(false);
                Task::none()
            }
            Message::SeekChanged(val) => {
                self.seeking_preview = Some(val);
                Task::none()
            }
            Message::SeekReleased => {
                if let Some(target) = self.seeking_preview.take() {
                    let task = self.on_history_seek(target);
                    self.audio.send(AudioCommand::SeekAbsolute(target));
                    self.clock.update_position(target);
                    self.mpris.emit_seeked(target);
                    self.lyrics_settle_until = Some(Instant::now() + Duration::from_millis(1400));
                    return task;
                }
                Task::none()
            }
            Message::SeekAbsolute(secs) => {
                let task = self.on_history_seek(secs);
                self.audio.send(AudioCommand::SeekAbsolute(secs));
                self.clock.update_position(secs);
                self.mpris.emit_seeked(secs);
                self.lyrics_settle_until = Some(Instant::now() + Duration::from_millis(1400));
                task
            }
            Message::VolumeChanged(vol) => {
                let v = vol.clamp(0.0, 1.0);
                self.settings.volume = v;
                self.muted = v <= 0.001;
                self.audio.send(AudioCommand::SetMute(self.muted));
                self.audio.send(AudioCommand::SetVolume(v));
                self.save_settings();
                self.sync_mpris(false);
                Task::none()
            }
            Message::ToggleMute => {
                self.muted = !self.muted;
                self.audio.send(AudioCommand::SetMute(self.muted));
                self.sync_mpris(false);
                Task::none()
            }

            // Stream Resolution & Audio Events
            Message::StreamResolved {
                gen,
                video_id,
                result,
            } => {
                if gen != self.stream_generation {
                    return Task::none();
                }
                match result {
                    Ok(ResolvedTarget::CachedFile(path)) => {
                        self.active_audio_source = Some(AudioSyncSource::LocalFile(path.clone()));
                        self.audio.send(AudioCommand::PlayFile { path, video_id });
                        return self.maybe_spawn_auto_sync(false);
                    }
                    Ok(ResolvedTarget::RemoteStream {
                        url,
                        user_agent,
                        mime_type,
                    }) => {
                        self.active_audio_source = Some(AudioSyncSource::RemoteUrl {
                            url: url.clone(),
                            user_agent: user_agent.clone(),
                        });
                        self.audio.send(AudioCommand::PlayUrl {
                            url: url.clone(),
                            user_agent: user_agent.clone(),
                            video_id: video_id.clone(),
                        });
                        self.audio_cache.spawn_cache_stream(
                            video_id,
                            url,
                            user_agent,
                            mime_type,
                            self.settings.audio_cache_max_mb,
                        );
                        return self.maybe_spawn_auto_sync(false);
                    }
                    Err(e) => {
                        self.clock.set_playing(false);
                        self.show_toast(&format!("Stream error: {e}"));
                    }
                }
                Task::none()
            }
            Message::GaplessResolved {
                gen,
                video_id,
                result,
            } => {
                if gen != self.stream_generation {
                    return Task::none();
                }
                match result {
                    Ok(ResolvedTarget::CachedFile(path)) => {
                        self.gapless_audio_source = Some((
                            video_id.clone(),
                            AudioSyncSource::LocalFile(path.clone()),
                        ));
                        self.audio
                            .send(AudioCommand::AppendGaplessFile { path, video_id: video_id.clone() });
                        self.gapless_queued_video_id = Some(video_id);
                    }
                    Ok(ResolvedTarget::RemoteStream {
                        url,
                        user_agent,
                        mime_type,
                    }) => {
                        self.gapless_audio_source = Some((
                            video_id.clone(),
                            AudioSyncSource::RemoteUrl {
                                url: url.clone(),
                                user_agent: user_agent.clone(),
                            },
                        ));
                        self.audio.send(AudioCommand::AppendGaplessUrl {
                            url: url.clone(),
                            user_agent: user_agent.clone(),
                            video_id: video_id.clone(),
                        });
                        self.gapless_queued_video_id = Some(video_id.clone());
                        self.audio_cache.spawn_cache_stream(
                            video_id,
                            url,
                            user_agent,
                            mime_type,
                            self.settings.audio_cache_max_mb,
                        );
                    }
                    Err(e) => {
                        tracing::debug!("Gapless prefetch failed for {video_id}: {e}");
                    }
                }
                Task::none()
            }
            Message::RadioLoaded {
                seed_video_id,
                result,
            } => {
                self.radio_fetching = false;
                if let Ok(tracks) = result {
                    let existing: HashSet<String> =
                        self.queue.iter().map(|t| t.video_id.clone()).collect();
                    let new_tracks: Vec<Track> = tracks
                        .into_iter()
                        .filter(|t| t.video_id != seed_video_id && !existing.contains(&t.video_id))
                        .take(15)
                        .collect();
                    if !new_tracks.is_empty() {
                        let urls: Vec<String> = new_tracks
                            .iter()
                            .filter_map(|t| t.thumbnail_url.clone())
                            .collect();
                        self.queue.extend(new_tracks);
                        self.sync_mpris(false);
                        return self.enqueue_thumbs(urls, ThumbSize::Small256);
                    }
                }
                Task::none()
            }
            Message::SponsorSegmentsLoaded { video_id, segments } => {
                if self.active_track().map(|t| t.video_id.as_str()) == Some(video_id.as_str()) {
                    self.sponsor_segments = segments;
                    self.skipped_segments.clear();
                }
                Task::none()
            }
            Message::PlaybackTrackingReady { video_id, session } => {
                let should_fire = if let Some(tracker) = self.history_tracker.as_mut() {
                    if tracker.video_id == video_id {
                        tracker.session = session;
                        if tracker.session.is_some()
                            && !tracker.playback_ping_sent
                            && tracker.last_pos_secs >= 1.5
                        {
                            Some(tracker.last_pos_secs)
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                } else {
                    None
                };
                if let Some(pos) = should_fire {
                    return self.fire_playback_start_ping(pos);
                }
                Task::none()
            }
            Message::AudioEvent(ev) => self.handle_audio_event(ev),

            // Lyrics & Animation
            Message::LyricsLoaded { video_id, doc } => {
                if self.active_track().map(|t| t.video_id.as_str()) == Some(video_id.as_str()) {
                    self.lyrics_loading = false;
                    self.active_lyrics = doc;
                    self.manual_scroll_until = None;
                    self.lyrics_resync_gen = self.lyrics_resync_gen.wrapping_add(1);
                    self.lyrics_settle_until = Some(Instant::now() + Duration::from_millis(1400));
                    return self.maybe_spawn_auto_sync(false);
                }
                Task::none()
            }
            Message::LyricsManualScroll => {
                self.manual_scroll_until = Some(Instant::now() + Duration::from_secs(4));
                self.lyrics_settle_until = Some(Instant::now() + Duration::from_millis(900));
                Task::none()
            }
            Message::ResyncLyrics => {
                self.manual_scroll_until = None;
                self.lyrics_resync_gen = self.lyrics_resync_gen.wrapping_add(1);
                self.lyrics_settle_until = Some(Instant::now() + Duration::from_millis(1400));
                Task::none()
            }
            Message::AdjustLyricsOffsetMs(delta) => {
                let next = (self.lyrics_offset_ms + delta).clamp(-30_000, 30_000);
                self.lyrics_offset_ms = next;
                self.lyrics_offset_has_saved = true;
                self.lyrics_manual_touched = true;
                self.lyrics_settle_until = Some(Instant::now() + Duration::from_millis(900));
                if let Some(track) = self.active_track() {
                    let _ = self
                        .db
                        .set_lyrics_offset_entry(&track.video_id, next, false);
                }
                Task::none()
            }
            Message::ResetLyricsOffset => {
                self.lyrics_offset_ms = 0;
                self.lyrics_offset_has_saved = true;
                self.lyrics_manual_touched = true;
                self.lyrics_settle_until = Some(Instant::now() + Duration::from_millis(900));
                if let Some(track) = self.active_track() {
                    let _ = self.db.set_lyrics_offset_entry(&track.video_id, 0, false);
                }
                Task::none()
            }
            Message::TriggerLyricsAutoSync => self.maybe_spawn_auto_sync(true),
            Message::LyricsAutoSyncCompleted {
                video_id,
                manual,
                result,
            } => {
                let is_active =
                    self.active_track().map(|t| t.video_id.as_str()) == Some(video_id.as_str());

                if result.origin == AutoSyncOrigin::Unavailable {
                    if is_active {
                        self.lyrics_auto_syncing = false;
                        if manual {
                            let msg = result
                                .note
                                .as_deref()
                                .unwrap_or("AI Sync unavailable for this track");
                            self.show_toast(msg);
                        }
                    }
                    return Task::none();
                }

                // Never overwrite manual offset on background auto-sync; skip saving empty background no-ops.
                let existing_is_manual = self
                    .db
                    .get_lyrics_offset_entry(&video_id)
                    .ok()
                    .flatten()
                    .is_some_and(|e| !e.is_auto);
                let should_persist = (manual || !existing_is_manual)
                    && (manual
                        || result.origin == AutoSyncOrigin::YtmReference
                        || result.matched_lines > 0);

                let mut retimed_doc = result.retimed_doc;
                if let Some(ref mut new_doc) = retimed_doc {
                    aether_lyrics::romanize_document(new_doc);
                    if should_persist {
                        if let Ok(json) = serde_json::to_string(new_doc) {
                            let _ = self.db.put_lyrics(
                                &video_id,
                                new_doc.sync_level.badge(),
                                &new_doc.provider,
                                &json,
                            );
                        }
                    }
                }

                if should_persist {
                    let _ = self
                        .db
                        .set_lyrics_offset_entry(&video_id, result.offset_ms, true);
                }

                if is_active {
                    self.lyrics_auto_syncing = false;
                    if manual || !self.lyrics_manual_touched {
                        if let Some(new_doc) = retimed_doc {
                            self.active_lyrics = Some(new_doc);
                            self.lyrics_offset_ms = 0;
                            self.lyrics_resync_gen = self.lyrics_resync_gen.wrapping_add(1);
                        } else {
                            self.lyrics_offset_ms = result.offset_ms;
                        }
                        if should_persist {
                            self.lyrics_offset_has_saved = true;
                        }
                        self.lyrics_settle_until =
                            Some(Instant::now() + Duration::from_millis(1200));

                        match result.origin {
                            AutoSyncOrigin::YtmReference => {
                                let secs = result.offset_ms as f64 / 1000.0;
                                self.show_toast(&format!("Auto-synced ({secs:+.2}s · YTM ref)"));
                            }
                            AutoSyncOrigin::WhisperOffset => {
                                let secs = result.offset_ms as f64 / 1000.0;
                                let m = result.matched_lines;
                                self.show_toast(&format!(
                                    "Whisper synced ({secs:+.2}s · {m} lines)"
                                ));
                            }
                            AutoSyncOrigin::WhisperRetimed => {
                                let m = result.matched_lines;
                                self.show_toast(&format!("Whisper re-timed {m} lines"));
                            }
                            AutoSyncOrigin::AlreadyAligned => {
                                if manual {
                                    self.show_toast("Lyrics already aligned with vocals (Whisper)");
                                }
                            }
                            AutoSyncOrigin::Unavailable => {}
                        }
                    }
                }
                Task::none()
            }
            Message::SeekToLyricLine(line_start_ms) => {
                let target_secs =
                    ((line_start_ms as i64 - self.lyrics_offset_ms).max(0) as f64) / 1000.0;
                let task = self.on_history_seek(target_secs);
                self.audio.send(AudioCommand::SeekAbsolute(target_secs));
                self.clock.update_position(target_secs);
                self.mpris.emit_seeked(target_secs);
                self.lyrics_settle_until = Some(Instant::now() + Duration::from_millis(1400));
                task
            }

            Message::ThumbLoaded { url, size, loaded } => {
                if let Some(loaded) = loaded {
                    let is_active_art = self
                        .active_track()
                        .and_then(|t| t.thumbnail_url.as_deref())
                        == Some(loaded.url.as_str());
                    if is_active_art {
                        if let Some(pal) = loaded.palette {
                            self.target_palette = pal;
                            self.palette_lerping = true;
                        }
                    }
                    self.thumbs.insert_loaded(loaded);
                    if is_active_art {
                        self.sync_mpris(true);
                    }
                } else {
                    self.thumbs.clear_inflight(&url, size);
                }
                if self.thumbs.inflight_is_empty() {
                    crate::trim_heap();
                }
                Task::none()
            }
            Message::AnimationTick(now) => self.handle_tick(now),

            // Settings
            Message::SetAudioQuality(q) => {
                self.settings.audio_quality = q;
                self.save_settings();
                Task::none()
            }
            Message::ToggleSponsorBlock(enabled) => {
                self.settings.sponsorblock_enabled = enabled;
                self.save_settings();
                Task::none()
            }
            Message::ToggleAutoplayRadio(enabled) => {
                self.settings.autoplay_radio = enabled;
                self.save_settings();
                Task::none()
            }
            Message::ToggleYtmHistorySync(enabled) => {
                if !enabled {
                    let task = self.flush_active_history(true);
                    self.history_tracker = None;
                    self.settings.ytm_history_sync = false;
                    self.save_settings();
                    return task;
                }
                self.settings.ytm_history_sync = true;
                self.save_settings();
                if self.history_tracker.is_none() && self.auth_store.ytm.is_some() {
                    if let Some(track) = self.active_track().cloned() {
                        let cur = self.clock.current_secs();
                        self.history_tracker = Some(ActiveHistoryTracker {
                            video_id: track.video_id.clone(),
                            session: None,
                            started_at: Instant::now(),
                            playback_ping_sent: false,
                            segment_start_secs: cur,
                            last_pos_secs: cur,
                            last_watchtime_ping_at: Instant::now(),
                            final_sent: false,
                        });
                        let ytm = Arc::clone(&self.ytm);
                        let vid = track.video_id;
                        let vid_ret = vid.clone();
                        return Task::perform(
                            async move { ytm.fetch_playback_tracking(&vid).await.ok().flatten() },
                            move |session| Message::PlaybackTrackingReady {
                                video_id: vid_ret,
                                session,
                            },
                        );
                    }
                }
                Task::none()
            }
            Message::ToggleDynamicAccent(enabled) => {
                self.settings.dynamic_accent = enabled;
                self.save_settings();
                Task::none()
            }
            Message::ToggleLyricsLowPower(enabled) => {
                self.settings.lyrics_low_power = enabled;
                self.save_settings();
                Task::none()
            }
            Message::ToggleLyricsRomanization(enabled) => {
                self.settings.lyrics_romanization = enabled;
                self.save_settings();
                Task::none()
            }
            Message::ToggleLyricsAutoSync(enabled) => {
                self.settings.lyrics_auto_sync = enabled;
                self.save_settings();
                if enabled {
                    return self.maybe_spawn_auto_sync(false);
                }
                Task::none()
            }
            Message::SetCacheLimitMb(mb) => {
                self.settings.audio_cache_max_mb = mb;
                self.save_settings();
                Task::none()
            }
            Message::ClearAudioCache => {
                let _ = self.audio_cache.clear_all();
                self.cached_bytes = 0;
                self.show_toast("Audio cache cleared");
                Task::none()
            }

            // Accounts & Auth
            Message::YtmAuthTabSelected(tab) => {
                self.ytm_auth_tab = tab;
                self.ytm_auth_error = None;
                Task::none()
            }
            Message::YtmOAuthFlowSelected(flow) => {
                self.ytm_oauth_flow = flow;
                self.ytm_auth_error = None;
                Task::none()
            }
            Message::YtmOAuthClientIdChanged(val) => {
                if let Some(parsed) = parse_google_client_json(&val) {
                    self.ytm_oauth_client_id = parsed.client_id;
                    if !parsed.client_secret.is_empty() {
                        self.ytm_oauth_client_secret = parsed.client_secret;
                    }
                    if let Some(flow) = parsed.detected_flow {
                        self.ytm_oauth_flow = flow;
                    }
                    self.show_toast("Parsed Google OAuth client JSON");
                } else {
                    self.ytm_oauth_client_id = val;
                }
                self.ytm_auth_error = None;
                Task::none()
            }
            Message::YtmOAuthClientSecretChanged(val) => {
                self.ytm_oauth_client_secret = val;
                self.ytm_auth_error = None;
                Task::none()
            }
            Message::ToggleEditGoogleOAuthApp => {
                self.editing_google_oauth = !self.editing_google_oauth;
                self.ytm_auth_error = None;
                Task::none()
            }
            Message::AutoDetectGoogleClientJson => {
                if let Some((path, parsed)) = find_downloaded_google_client_json() {
                    let fname = path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("client_secret.json")
                        .to_string();
                    let flow = parsed
                        .detected_flow
                        .unwrap_or(GoogleOAuthFlow::DesktopLoopback);
                    self.ytm_oauth_client_id = parsed.client_id.clone();
                    if !parsed.client_secret.is_empty() {
                        self.ytm_oauth_client_secret = parsed.client_secret.clone();
                    }
                    self.ytm_oauth_flow = flow;
                    self.oauth_client.google_client_id = Some(parsed.client_id);
                    self.oauth_client.google_client_secret = (!self.ytm_oauth_client_secret.trim().is_empty())
                        .then(|| self.ytm_oauth_client_secret.clone());
                    self.oauth_client.google_flow = Some(flow.as_str().to_string());
                    self.save_oauth_client();
                    self.editing_google_oauth = false;
                    self.ytm_auth_error = None;
                    self.show_toast(&format!("Loaded {fname} — click Sign in with Google"));
                } else {
                    self.ytm_auth_error = Some(
                        "No client_secret*.json found in ~/Downloads. Download it from Google Cloud Console or paste it into Client ID."
                            .to_string(),
                    );
                }
                Task::none()
            }
            Message::ToggleEditSpotifyClientId => {
                self.editing_spotify_client = !self.editing_spotify_client;
                self.spotify_auth_error = None;
                Task::none()
            }
            Message::StartYtmOAuth => {
                let cid = self.ytm_oauth_client_id.trim().to_string();
                let csec = self.ytm_oauth_client_secret.trim().to_string();
                if cid.is_empty() {
                    self.ytm_auth_error = Some("Enter your Google OAuth Client ID first.".to_string());
                    return Task::none();
                }
                self.oauth_client.google_client_id = Some(cid.clone());
                self.oauth_client.google_client_secret = (!csec.is_empty()).then(|| csec.clone());
                self.oauth_client.google_flow = Some(self.ytm_oauth_flow.as_str().to_string());
                self.save_oauth_client();
                self.editing_google_oauth = false;

                if let Some(prev) = self.ytm_oauth_cancel.take() {
                    prev.store(true, Ordering::Relaxed);
                }
                self.ytm_oauth_gen = self.ytm_oauth_gen.wrapping_add(1);
                let gen = self.ytm_oauth_gen;
                let cancel = Arc::new(AtomicBool::new(false));
                self.ytm_oauth_cancel = Some(Arc::clone(&cancel));
                self.ytm_connecting = true;
                self.ytm_auth_error = None;
                self.ytm_device_pending = None;
                let http = self.ytm.http().clone();

                match self.ytm_oauth_flow {
                    GoogleOAuthFlow::DeviceTv => Task::perform(
                        async move {
                            request_google_device_code(&http, &cid)
                                .await
                                .map_err(|e| e.to_string())
                        },
                        move |result| Message::YtmDeviceCodeReady { gen, result },
                    ),
                    GoogleOAuthFlow::DesktopLoopback => Task::perform(
                        async move {
                            let session =
                                start_google_desktop_pkce_login(&http, &cid, &csec, cancel)
                                    .await
                                    .map_err(|e| e.to_string())?;
                            let probe = YtmClient::new().map_err(|e| e.to_string())?;
                            let tmp_acct = YtmAccountAuth::from_oauth(session.clone(), None);
                            probe.set_auth(AuthHeaders::from_ytm_account(&tmp_acct));
                            let info = probe
                                .fetch_account_info()
                                .await
                                .map_err(|e| e.to_string())?;
                            let full = YtmAccountAuth::from_oauth(session, Some(&info));
                            Ok((full, info))
                        },
                        move |result| Message::YtmOAuthCompleted { gen, result },
                    ),
                }
            }
            Message::YtmDeviceCodeReady { gen, result } => {
                if gen != self.ytm_oauth_gen {
                    return Task::none();
                }
                match result {
                    Ok(device) => {
                        open_url_in_browser(&device.verification_url);
                        self.ytm_device_pending = Some(device.clone());
                        let cid = self.ytm_oauth_client_id.trim().to_string();
                        let csec = self.ytm_oauth_client_secret.trim().to_string();
                        let cancel = self
                            .ytm_oauth_cancel
                            .clone()
                            .unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
                        let http = self.ytm.http().clone();
                        Task::perform(
                            async move {
                                let session =
                                    poll_google_device_token(&http, &cid, &csec, &device, cancel)
                                        .await
                                        .map_err(|e| e.to_string())?;
                                let probe = YtmClient::new().map_err(|e| e.to_string())?;
                                let tmp_acct = YtmAccountAuth::from_oauth(session.clone(), None);
                                probe.set_auth(AuthHeaders::from_ytm_account(&tmp_acct));
                                let info = probe
                                    .fetch_account_info()
                                    .await
                                    .map_err(|e| e.to_string())?;
                                let full = YtmAccountAuth::from_oauth(session, Some(&info));
                                Ok((full, info))
                            },
                            move |result| Message::YtmOAuthCompleted { gen, result },
                        )
                    }
                    Err(e) => {
                        self.ytm_connecting = false;
                        self.ytm_device_pending = None;
                        self.ytm_oauth_cancel = None;
                        self.ytm_auth_error = Some(e);
                        Task::none()
                    }
                }
            }
            Message::YtmOAuthCompleted { gen, result } => {
                if gen != self.ytm_oauth_gen {
                    return Task::none();
                }
                self.ytm_connecting = false;
                self.ytm_device_pending = None;
                self.ytm_oauth_cancel = None;
                match result {
                    Ok((acct, info)) => {
                        self.ytm.set_auth(AuthHeaders::from_ytm_account(&acct));
                        self.auth_store.ytm = Some(acct);
                        self.save_auth_store();
                        self.ytm_auth_error = None;
                        self.show_toast(&format!("Signed in with Google OAuth2 as {}", info.name));
                        self.home_loading = true;
                        self.library_syncing = true;
                        Task::batch([self.fetch_home_task(), self.sync_ytm_library_task()])
                    }
                    Err(e) => {
                        self.ytm_auth_error = Some(e);
                        Task::none()
                    }
                }
            }
            Message::CancelYtmOAuth => {
                if let Some(cancel) = self.ytm_oauth_cancel.take() {
                    cancel.store(true, Ordering::Relaxed);
                }
                self.ytm_oauth_gen = self.ytm_oauth_gen.wrapping_add(1);
                self.ytm_connecting = false;
                self.ytm_device_pending = None;
                Task::none()
            }
            Message::CopyText(txt) => {
                self.show_toast("Copied code to clipboard");
                clipboard::write(txt)
            }
            Message::OpenExternalUrl(url) => {
                open_url_in_browser(&url);
                Task::none()
            }
            Message::YtmCookieInputChanged(val) => {
                self.ytm_cookie_input = val;
                self.ytm_auth_error = None;
                Task::none()
            }
            Message::ConnectYtmAccount => {
                let parsed = match parse_ytm_cookie_input(&self.ytm_cookie_input) {
                    Ok(p) => p,
                    Err(e) => {
                        self.ytm_auth_error = Some(e.to_string());
                        return Task::none();
                    }
                };
                self.ytm_connecting = true;
                self.ytm_auth_error = None;
                Task::perform(
                    async move {
                        let probe = YtmClient::new().map_err(|e| e.to_string())?;
                        let acct = YtmAccountAuth {
                            cookie: parsed.cookie,
                            sapisid: parsed.sapisid,
                            authuser: parsed.authuser,
                            oauth: None,
                            account_name: None,
                            account_handle: None,
                            avatar_url: None,
                        };
                        probe.set_auth(AuthHeaders::from_ytm_account(&acct));
                        let info = probe
                            .fetch_account_info()
                            .await
                            .map_err(|e| e.to_string())?;
                        let full = YtmAccountAuth {
                            account_name: Some(info.name.clone()),
                            account_handle: info.handle.clone(),
                            avatar_url: info.avatar_url.clone(),
                            ..acct
                        };
                        Ok((full, info))
                    },
                    Message::YtmAccountConnected,
                )
            }
            Message::YtmAccountConnected(res) => {
                self.ytm_connecting = false;
                match res {
                    Ok((acct, info)) => {
                        self.ytm.set_auth(AuthHeaders::from_ytm_account(&acct));
                        self.auth_store.ytm = Some(acct);
                        self.save_auth_store();
                        self.ytm_cookie_input.clear();
                        self.ytm_auth_error = None;
                        self.show_toast(&format!("Signed in as {}", info.name));
                        self.home_loading = true;
                        self.library_syncing = true;
                        Task::batch([self.fetch_home_task(), self.sync_ytm_library_task()])
                    }
                    Err(e) => {
                        self.ytm_auth_error = Some(e);
                        Task::none()
                    }
                }
            }
            Message::DisconnectYtmAccount => {
                if let Some(cancel) = self.ytm_oauth_cancel.take() {
                    cancel.store(true, Ordering::Relaxed);
                }
                self.history_tracker = None;
                self.ytm_device_pending = None;
                self.ytm_connecting = false;
                self.auth_store.ytm = None;
                self.save_auth_store();
                self.ytm.clear_auth();
                self.ytm_library = YtmLibrarySnapshot::default();
                self.library_error = None;
                self.show_toast("Signed out of YouTube Music");
                self.home_loading = true;
                self.fetch_home_task()
            }
            Message::SpotifyClientIdChanged(val) => {
                self.spotify_client_id_input = val;
                self.spotify_auth_error = None;
                Task::none()
            }
            Message::ConnectSpotifyAccount => {
                let cid = self.spotify_client_id_input.trim().to_string();
                if cid.is_empty() {
                    self.spotify_auth_error =
                        Some("Enter your Spotify Client ID first.".to_string());
                    return Task::none();
                }
                self.oauth_client.spotify_client_id = Some(cid.clone());
                self.save_oauth_client();
                self.editing_spotify_client = false;
                self.spotify_connecting = true;
                self.spotify_auth_error = None;
                let http = self.ytm.http().clone();
                Task::perform(
                    async move {
                        start_spotify_pkce_login(&http, &cid)
                            .await
                            .map_err(|e| e.to_string())
                    },
                    Message::SpotifyAccountConnected,
                )
            }
            Message::SpotifyAccountConnected(res) => {
                self.spotify_connecting = false;
                match res {
                    Ok(sp) => {
                        let label = sp
                            .display_name
                            .clone()
                            .unwrap_or_else(|| "Spotify".to_string());
                        self.auth_store.spotify = Some(sp);
                        self.save_auth_store();
                        self.spotify_auth_error = None;
                        self.show_toast(&format!("Connected to {label}"));
                        self.spotify_playlists_loading = true;
                        self.refresh_spotify_playlists_task()
                    }
                    Err(e) => {
                        self.spotify_auth_error = Some(e);
                        Task::none()
                    }
                }
            }
            Message::DisconnectSpotifyAccount => {
                self.auth_store.spotify = None;
                self.save_auth_store();
                self.spotify_playlists.clear();
                self.show_toast("Disconnected Spotify");
                Task::none()
            }
            Message::RefreshSpotifyPlaylists => {
                if self.auth_store.spotify.is_none() {
                    return Task::none();
                }
                self.spotify_playlists_loading = true;
                self.refresh_spotify_playlists_task()
            }
            Message::SpotifyPlaylistsLoaded(res) => {
                self.spotify_playlists_loading = false;
                match res {
                    Ok((refreshed_auth, playlists)) => {
                        if let Some(auth) = refreshed_auth {
                            self.auth_store.spotify = Some(auth);
                            self.save_auth_store();
                        }
                        self.spotify_playlists = playlists;
                    }
                    Err(e) => {
                        self.show_toast(&format!("Spotify refresh failed: {e}"));
                    }
                }
                Task::none()
            }

            // Library, Likes & Playlists
            Message::LibraryTabSelected(tab) => {
                self.library_tab = tab;
                Task::none()
            }
            Message::SyncYtmLibrary => {
                if !self.ytm.is_authenticated() {
                    return Task::none();
                }
                self.library_syncing = true;
                self.library_error = None;
                self.sync_ytm_library_task()
            }
            Message::YtmLibraryLoaded(res) => {
                self.library_syncing = false;
                match res {
                    Ok(snap) => {
                        let _ = self.db.merge_synced_liked_tracks(&snap.liked_songs);
                        self.liked_tracks = self.db.list_liked_tracks().unwrap_or_default();
                        self.liked_ids = self.db.list_liked_video_ids().unwrap_or_default();

                        let mut urls: Vec<String> = snap
                            .playlists
                            .iter()
                            .chain(snap.albums.iter())
                            .chain(snap.artists.iter())
                            .filter_map(shelf_thumb_url)
                            .take(16)
                            .collect();
                        urls.extend(
                            snap.liked_songs
                                .iter()
                                .filter_map(|t| t.thumbnail_url.clone())
                                .take(8),
                        );
                        self.ytm_library = snap;
                        self.library_error = None;
                        self.enqueue_thumbs(urls, ThumbSize::Small256)
                    }
                    Err(e) => {
                        self.library_error = Some(e);
                        Task::none()
                    }
                }
            }
            Message::ToggleLikeTrack(track) => {
                let now_liked = !self.liked_ids.contains(&track.video_id);
                if let Err(err) = self.db.set_track_liked(&track, now_liked) {
                    self.show_toast(&format!("Failed updating like: {err}"));
                    return Task::none();
                }
                self.liked_tracks = self.db.list_liked_tracks().unwrap_or_default();
                self.liked_ids = self.db.list_liked_video_ids().unwrap_or_default();
                self.show_toast(if now_liked {
                    "Added to Liked Songs"
                } else {
                    "Removed from Liked Songs"
                });

                if self.ytm.is_authenticated() {
                    let ytm = Arc::clone(&self.ytm);
                    let vid = track.video_id;
                    return Task::perform(
                        async move {
                            ytm.set_like_status(&vid, now_liked)
                                .await
                                .map_err(|e| e.to_string())
                        },
                        Message::LikeSyncCompleted,
                    );
                }
                Task::none()
            }
            Message::LikeSyncCompleted(res) => {
                if let Err(e) = res {
                    tracing::warn!("YouTube Music like sync failed: {e}");
                }
                Task::none()
            }
            Message::ToggleCreatePlaylistPanel => {
                self.show_create_playlist = !self.show_create_playlist;
                if self.show_create_playlist {
                    self.show_spotify_import = false;
                }
                Task::none()
            }
            Message::NewPlaylistNameInput(name) => {
                self.new_playlist_name = name;
                Task::none()
            }
            Message::CreateLocalPlaylist => {
                let name = self.new_playlist_name.trim().to_string();
                if name.is_empty() {
                    return Task::none();
                }
                let nanos = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0);
                let id = format!("local_{nanos}");
                match self.db.create_local_playlist(
                    &id,
                    &name,
                    Some("Created in AetherPlay"),
                    "local",
                    None,
                    None,
                    &[],
                ) {
                    Ok(_) => {
                        self.local_playlists = self.db.list_local_playlists().unwrap_or_default();
                        self.new_playlist_name.clear();
                        self.show_create_playlist = false;
                        self.show_toast(&format!("Created playlist '{name}'"));
                        self.open_local_playlist_page(&id)
                    }
                    Err(e) => {
                        self.show_toast(&format!("Failed creating playlist: {e}"));
                        Task::none()
                    }
                }
            }
            Message::OpenLocalPlaylist(id) => self.open_local_playlist_page(&id),
            Message::RemoveTrackFromLocalPlaylist {
                playlist_id,
                position,
            } => {
                let _ = self
                    .db
                    .remove_track_from_local_playlist(&playlist_id, position);
                self.local_playlists = self.db.list_local_playlists().unwrap_or_default();
                self.load_local_playlist_view(&playlist_id)
            }
            Message::DeleteLocalPlaylist(id) => {
                let _ = self.db.delete_local_playlist(&id);
                self.local_playlists = self.db.list_local_playlists().unwrap_or_default();
                self.active_local_playlist = None;
                self.show_toast("Playlist deleted");
                self.update(Message::Navigate(Page::Library))
            }
            Message::ExportLocalPlaylistToYtm(id) => {
                if !self.ytm.is_authenticated() {
                    self.show_toast("Connect YouTube Music in Settings first");
                    return Task::none();
                }
                let Some(detail) = self.db.get_local_playlist(&id).ok().flatten() else {
                    self.show_toast("Playlist not found");
                    return Task::none();
                };
                let vids: Vec<String> = detail
                    .tracks
                    .into_iter()
                    .map(|t| t.video_id)
                    .take(150)
                    .collect();
                if vids.is_empty() {
                    self.show_toast("Playlist has no tracks to save");
                    return Task::none();
                }
                self.exporting_ytm = true;
                let ytm = Arc::clone(&self.ytm);
                let title = detail.playlist.name;
                let desc = detail
                    .playlist
                    .description
                    .unwrap_or_else(|| "Exported from AetherPlay".to_string());
                Task::perform(
                    async move {
                        ytm.create_ytm_playlist(&title, &desc, &vids)
                            .await
                            .map_err(|e| e.to_string())
                    },
                    Message::YtmPlaylistExported,
                )
            }
            Message::YtmPlaylistExported(res) => {
                self.exporting_ytm = false;
                match res {
                    Ok(_) => {
                        self.show_toast("Saved playlist to YouTube Music");
                        self.library_syncing = true;
                        self.sync_ytm_library_task()
                    }
                    Err(e) => {
                        self.show_toast(&format!("YTM export failed: {e}"));
                        Task::none()
                    }
                }
            }

            // Spotify Import
            Message::ToggleSpotifyImportPanel => {
                self.show_spotify_import = !self.show_spotify_import;
                if self.show_spotify_import {
                    self.show_create_playlist = false;
                }
                Task::none()
            }
            Message::SpotifyUrlInputChanged(url) => {
                self.spotify_url_input = url;
                Task::none()
            }
            Message::StartSpotifyUrlImport => {
                let Some(target) = parse_spotify_url(&self.spotify_url_input) else {
                    self.show_toast("Paste a valid open.spotify.com playlist, album, or track URL");
                    return Task::none();
                };
                if self.import_status.is_some() {
                    self.show_toast("An import is already in progress");
                    return Task::none();
                }
                self.import_status = Some(("Fetching Spotify tracks...".into(), 0, 1, 0));
                let ytm = Arc::clone(&self.ytm);
                let sp_auth = self.auth_store.spotify.clone();
                let tx = self.import_tx.clone();
                tokio::spawn(async move {
                    let http = ytm.http().clone();
                    let payload_res = if let Some(auth) = sp_auth {
                        match ensure_fresh_spotify_token(&http, &auth).await {
                            Ok(fresh) => match fetch_spotify_oauth_payload(&http, &fresh.access_token, &target).await {
                                Ok(p) => Ok(p),
                                Err(_) => fetch_spotify_public(&http, &target).await,
                            },
                            Err(_) => fetch_spotify_public(&http, &target).await,
                        }
                    } else {
                        fetch_spotify_public(&http, &target).await
                    };

                    match payload_res {
                        Ok(payload) => run_spotify_import_job(ytm, payload, tx).await,
                        Err(e) => {
                            let _ = tx.send(ImportEvent::Failed(e.to_string()));
                        }
                    }
                });
                Task::none()
            }
            Message::StartSpotifyOauthPlaylistImport { id, name } => {
                let Some(auth) = self.auth_store.spotify.clone() else {
                    self.show_toast("Connect Spotify in Settings first");
                    return Task::none();
                };
                if self.import_status.is_some() {
                    self.show_toast("An import is already in progress");
                    return Task::none();
                }
                self.import_status = Some((name, 0, 1, 0));
                let ytm = Arc::clone(&self.ytm);
                let tx = self.import_tx.clone();
                tokio::spawn(async move {
                    let http = ytm.http().clone();
                    let payload_res = match ensure_fresh_spotify_token(&http, &auth).await {
                        Ok(fresh) => {
                            if id == SPOTIFY_LIKED_ID {
                                fetch_spotify_liked_payload(&http, &fresh.access_token).await
                            } else {
                                fetch_spotify_oauth_payload(
                                    &http,
                                    &fresh.access_token,
                                    &SpotifyTarget::Playlist(id),
                                )
                                .await
                            }
                        }
                        Err(e) => Err(e),
                    };
                    match payload_res {
                        Ok(payload) => run_spotify_import_job(ytm, payload, tx).await,
                        Err(e) => {
                            let _ = tx.send(ImportEvent::Failed(e.to_string()));
                        }
                    }
                });
                Task::none()
            }
            Message::ImportEvent(ev) => match ev {
                ImportEvent::Started {
                    playlist_name,
                    total,
                } => {
                    self.import_status = Some((playlist_name, 0, total, 0));
                    Task::none()
                }
                ImportEvent::Progress {
                    playlist_name,
                    done,
                    total,
                    matched,
                } => {
                    self.import_status = Some((playlist_name, done, total, matched));
                    Task::none()
                }
                ImportEvent::Finished {
                    playlist_name,
                    description,
                    source_id,
                    thumbnail_url,
                    matched_tracks,
                    total,
                } => {
                    self.import_status = None;
                    let local_id = format!("spotify_{source_id}");
                    let count = matched_tracks.len();
                    let _ = self.db.create_local_playlist(
                        &local_id,
                        &playlist_name,
                        description.as_deref(),
                        "spotify",
                        Some(&source_id),
                        thumbnail_url.as_deref(),
                        &matched_tracks,
                    );
                    self.local_playlists = self.db.list_local_playlists().unwrap_or_default();
                    self.spotify_url_input.clear();
                    self.show_toast(&format!(
                        "Imported '{playlist_name}' ({count}/{total} tracks matched)"
                    ));
                    self.open_local_playlist_page(&local_id)
                }
                ImportEvent::Failed(err) => {
                    self.import_status = None;
                    self.show_toast(&err);
                    Task::none()
                }
            },

            // Window / Keyboard / MPRIS
            Message::WindowResized(size) => {
                self.window_size = size;
                Task::none()
            }
            Message::WindowDrag => window::oldest().and_then(window::drag),
            Message::WindowMinimize => {
                window::oldest().and_then(|wid| window::minimize(wid, true))
            }
            Message::WindowToggleMaximize => window::oldest().and_then(window::toggle_maximize),
            Message::WindowClose => {
                let flush = self.flush_active_history(true);
                self.history_tracker = None;
                self.audio.send(AudioCommand::Shutdown);
                Task::batch([flush, window::oldest().and_then(window::close)])
            }
            Message::CloseRequested(id) => {
                let flush = self.flush_active_history(true);
                self.history_tracker = None;
                self.audio.send(AudioCommand::Shutdown);
                Task::batch([flush, window::close(id)])
            }
            Message::KeyEvent(ke) => self.handle_key_event(ke),
            Message::MprisCommand(cmd) => self.handle_mpris_command(cmd),
            Message::Noop => Task::none(),
        }
    }

    pub fn view(&self) -> Element<'_, Message> {
        let pal = self.palette();
        let active_track = self.active_track();
        let active_vid = active_track.map(|t| t.video_id.as_str());
        let active_liked = active_vid
            .map(|vid| self.liked_ids.contains(vid))
            .unwrap_or(false);
        let pos_secs = self.seeking_preview.unwrap_or_else(|| self.clock.current_secs());
        let lyrics_pos_ms =
            (pos_secs * 1000.0 + self.lyrics_offset_ms as f64).round().max(0.0) as u64;
        let dur_secs = if self.clock.duration_secs > 0.0 {
            self.clock.duration_secs
        } else {
            active_track.and_then(|t| t.duration_secs).unwrap_or(0) as f64
        };
        let manual_paused = self
            .manual_scroll_until
            .map(|t| Instant::now() < t)
            .unwrap_or(false);

        let base_ui: Element<'_, Message> = if self.lyrics_fullscreen {
            let lyrics_pane = ui::lyrics_view::view(
                active_track,
                self.active_lyrics.as_ref(),
                self.lyrics_loading,
                lyrics_pos_ms,
                self.lyrics_offset_ms,
                self.lyrics_auto_syncing,
                self.anim_time,
                self.current_palette.mesh,
                self.settings.lyrics_low_power,
                self.settings.lyrics_romanization,
                true,
                self.window_size.width,
                manual_paused,
                self.lyrics_resync_gen,
                &self.thumbs,
                pal,
            );

            if active_track.is_some() {
                let docked_bar = container(ui::player_bar::fullscreen_view(
                    active_track,
                    active_liked,
                    self.clock.is_playing,
                    pos_secs,
                    dur_secs,
                    self.settings.volume,
                    self.muted,
                    self.shuffle,
                    self.repeat,
                    self.queue_open,
                    self.toast.as_ref().map(|(s, _)| s.as_str()),
                    pal,
                ))
                .width(Length::Fill)
                .height(Length::Fill)
                .align_y(iced::alignment::Vertical::Bottom);

                stack![lyrics_pane, docked_bar].into()
            } else {
                lyrics_pane
            }
        } else {
            let page_content: Element<'_, Message> = match &self.page {
                Page::Home => ui::home::view(
                    &self.home_sections,
                    &self.recent_tracks,
                    active_track,
                    &self.liked_ids,
                    self.home_loading,
                    self.home_error.as_deref(),
                    &self.thumbs,
                    pal,
                ),
                Page::Search => ui::search::view(
                    &self.search_query,
                    self.search_filter,
                    &self.search_results,
                    self.search_loading,
                    self.search_error.as_deref(),
                    active_vid,
                    &self.liked_ids,
                    self.search_input_id.clone(),
                    &self.thumbs,
                    pal,
                ),
                Page::Library => ui::library::view(
                    self.library_tab,
                    self.auth_store.ytm.is_some(),
                    self.library_syncing,
                    self.library_error.as_deref(),
                    &self.ytm_library,
                    &self.liked_tracks,
                    &self.liked_ids,
                    &self.recent_tracks,
                    &self.local_playlists,
                    active_vid,
                    self.show_create_playlist,
                    &self.new_playlist_name,
                    self.show_spotify_import,
                    &self.spotify_url_input,
                    self.auth_store.spotify.is_some(),
                    &self.spotify_playlists,
                    self.spotify_playlists_loading,
                    self.import_status.as_ref(),
                    &self.thumbs,
                    pal,
                ),
                Page::Collection(_) => ui::detail::view(
                    self.collection_detail.as_ref(),
                    self.collection_loading,
                    self.collection_error.as_deref(),
                    active_vid,
                    &self.liked_ids,
                    &self.thumbs,
                    pal,
                ),
                Page::LocalPlaylist(_) => ui::library::local_playlist_view(
                    self.active_local_playlist.as_ref(),
                    self.auth_store.ytm.is_some(),
                    self.exporting_ytm,
                    active_vid,
                    &self.liked_ids,
                    &self.thumbs,
                    pal,
                ),
                Page::Lyrics => ui::lyrics_view::view(
                    active_track,
                    self.active_lyrics.as_ref(),
                    self.lyrics_loading,
                    lyrics_pos_ms,
                    self.lyrics_offset_ms,
                    self.lyrics_auto_syncing,
                    self.anim_time,
                    self.current_palette.mesh,
                    self.settings.lyrics_low_power,
                    self.settings.lyrics_romanization,
                    false,
                    self.window_size.width,
                    manual_paused,
                    self.lyrics_resync_gen,
                    &self.thumbs,
                    pal,
                ),
                Page::Settings => ui::settings::view(
                    &self.settings,
                    self.cached_bytes,
                    self.ytdlp_available,
                    &self.oauth_client,
                    self.editing_google_oauth,
                    self.editing_spotify_client,
                    self.auth_store.ytm.as_ref(),
                    self.ytm_auth_tab,
                    self.ytm_oauth_flow,
                    &self.ytm_oauth_client_id,
                    &self.ytm_oauth_client_secret,
                    self.ytm_device_pending.as_ref(),
                    &self.ytm_cookie_input,
                    self.ytm_connecting,
                    self.ytm_auth_error.as_deref(),
                    self.auth_store.spotify.as_ref(),
                    &self.spotify_client_id_input,
                    self.spotify_connecting,
                    self.spotify_auth_error.as_deref(),
                    self.library_syncing,
                    pal,
                ),
            };

            let mut center_row = row![container(page_content)
                .width(Length::Fill)
                .height(Length::Fill)
                .style(theme::transparent_container(pal))];

            if self.queue_open {
                center_row = center_row.push(
                    container(ui::queue_drawer::view(
                        &self.queue,
                        self.current_index,
                        self.settings.autoplay_radio,
                        &self.thumbs,
                        pal,
                    ))
                    .padding(Padding {
                        top: 4.0,
                        right: 12.0,
                        bottom: 12.0,
                        left: 0.0,
                    }),
                );
            }

            let right_area = column![
                ui::topbar::view(
                    !self.history_back.is_empty(),
                    !self.history_forward.is_empty(),
                    self.settings.dynamic_accent,
                    self.queue_open,
                    pal,
                ),
                center_row.height(Length::Fill),
            ]
            .width(Length::Fill)
            .height(Length::Fill);

            let ytm_account_name = self
                .auth_store
                .ytm
                .as_ref()
                .and_then(|a| a.account_name.as_deref());

            let main_area = row![
                ui::sidebar::view(
                    &self.page,
                    self.sidebar_collapsed(),
                    self.queue.len(),
                    self.cached_bytes as f64 / (1024.0 * 1024.0),
                    ytm_account_name,
                    pal,
                ),
                right_area,
            ]
            .height(Length::Fill);

            let mut shell = column![main_area]
                .width(Length::Fill)
                .height(Length::Fill);

            if let Some(track) = active_track {
                shell = shell.push(
                    container(ui::player_bar::view(
                        track,
                        &self.thumbs,
                        self.clock.is_playing,
                        self.clock.is_buffering,
                        active_liked,
                        pos_secs,
                        dur_secs,
                        self.settings.volume,
                        self.muted,
                        self.shuffle,
                        self.repeat,
                        &self.page,
                        self.queue_open,
                        self.toast.as_ref().map(|(s, _)| s.as_str()),
                        pal,
                    ))
                    .padding(Padding {
                        top: 0.0,
                        right: 12.0,
                        bottom: 12.0,
                        left: 12.0,
                    }),
                );
            }

            // Liner's calm atmospheric cover-art backdrop gradient on the main shell;
            // the animated wgpu ambient mesh shader activates specifically in Lyrics view.
            let m0 = self.current_palette.mesh[0];
            let m1 = self.current_palette.mesh[1];
            let grad = Linear::new(Degrees(155.0))
                .add_stop(0.0, Color::from_rgb(m0[0] * 0.44, m0[1] * 0.44, m0[2] * 0.44))
                .add_stop(0.42, Color::from_rgb(m1[0] * 0.24, m1[1] * 0.24, m1[2] * 0.24))
                .add_stop(1.0, pal.bg);
            let backdrop: Element<'_, Message> =
                container(space().width(Length::Fill).height(Length::Fill))
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .style(move |_| container::Style {
                        background: Some(Background::Gradient(gradient::Gradient::Linear(grad))),
                        ..Default::default()
                    })
                    .into();

            let mut layers = stack![backdrop, shell];
            if active_track.is_none() {
                if let Some((msg, _)) = &self.toast {
                    let toast_overlay = container(
                        container(
                            text(msg.clone())
                                .size(12)
                                .font(theme::font_medium())
                                .color(pal.text),
                        )
                        .padding([7, 14])
                        .style(theme::toast_pill(pal)),
                    )
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .align_x(iced::alignment::Horizontal::Right)
                    .align_y(iced::alignment::Vertical::Bottom)
                    .padding(18);
                    layers = layers.push(toast_overlay);
                }
            }
            layers.into()
        };

        if self.quick_search_open {
            stack![
                base_ui,
                ui::quick_search::view(
                    &self.quick_search_query,
                    &self.quick_search_results,
                    self.quick_search_selected,
                    self.quick_search_loading,
                    self.quick_search_input_id.clone(),
                    &self.thumbs,
                    pal,
                )
            ]
            .into()
        } else {
            base_ui
        }
    }

    // ---- Internal Helpers ----

    fn save_settings(&self) {
        if let Err(err) = self.settings.save(&self.paths) {
            tracing::warn!("Failed saving settings: {err}");
        }
    }

    fn save_auth_store(&self) {
        if let Err(err) = self.auth_store.save(&self.paths) {
            tracing::warn!("Failed saving auth.json: {err}");
        }
    }

    fn save_oauth_client(&self) {
        if let Err(err) = self.oauth_client.save(&self.paths) {
            tracing::warn!("Failed saving oauth_client.json: {err}");
        }
    }

    fn sync_ytm_library_task(&self) -> Task<Message> {
        let ytm = Arc::clone(&self.ytm);
        Task::perform(
            async move { ytm.fetch_library_snapshot().await.map_err(|e| e.to_string()) },
            Message::YtmLibraryLoaded,
        )
    }

    fn refresh_spotify_playlists_task(&self) -> Task<Message> {
        let Some(auth) = self.auth_store.spotify.clone() else {
            return Task::none();
        };
        let http = self.ytm.http().clone();
        Task::perform(
            async move {
                let fresh = ensure_fresh_spotify_token(&http, &auth)
                    .await
                    .map_err(|e| e.to_string())?;
                let changed = fresh.access_token != auth.access_token;
                let list = fetch_spotify_user_playlists(&http, &fresh.access_token)
                    .await
                    .map_err(|e| e.to_string())?;
                Ok((changed.then_some(fresh), list))
            },
            Message::SpotifyPlaylistsLoaded,
        )
    }

    fn open_local_playlist_page(&mut self, id: &str) -> Task<Message> {
        self.lyrics_fullscreen = false;
        let target_page = Page::LocalPlaylist(id.to_string());
        if self.page != target_page {
            self.history_back.push(self.page.clone());
            self.history_forward.clear();
            self.page = target_page;
        }
        self.load_local_playlist_view(id)
    }

    fn load_local_playlist_view(&mut self, id: &str) -> Task<Message> {
        self.active_local_playlist = self.db.get_local_playlist(id).ok().flatten();
        let (cover_url, track_urls) = {
            let Some(detail) = &self.active_local_playlist else {
                return Task::none();
            };
            let cover = detail.playlist.thumbnail_url.clone();
            let tracks: Vec<String> = detail
                .tracks
                .iter()
                .take(20)
                .filter_map(|t| t.thumbnail_url.clone())
                .collect();
            (cover, tracks)
        };
        let mut tasks = Vec::new();
        if let Some(u) = cover_url {
            tasks.push(self.enqueue_thumbs(vec![u], ThumbSize::Large600));
        }
        tasks.push(self.enqueue_thumbs(track_urls, ThumbSize::Small256));
        Task::batch(tasks)
    }

    fn show_toast(&mut self, msg: &str) {
        self.toast = Some((msg.to_string(), Instant::now() + Duration::from_millis(3500)));
    }

    fn fetch_home_task(&self) -> Task<Message> {
        let ytm = Arc::clone(&self.ytm);
        Task::perform(
            async move { ytm.fetch_home().await.map_err(|e| e.to_string()) },
            Message::HomeLoaded,
        )
    }

    fn trigger_search(&mut self) -> Task<Message> {
        let q = self.search_query.trim().to_string();
        if q.is_empty() {
            return Task::none();
        }
        self.search_gen += 1;
        let gen = self.search_gen;
        self.search_loading = true;
        self.search_error = None;
        let filter = self.search_filter;
        let ytm = Arc::clone(&self.ytm);
        Task::perform(
            async move { ytm.search(&q, filter).await.map_err(|e| e.to_string()) },
            move |result| Message::SearchCompleted { gen, result },
        )
    }

    fn start_track_list(&mut self, tracks: Vec<Track>, start_index: usize) -> Task<Message> {
        if tracks.is_empty() {
            return Task::none();
        }
        let idx = start_index.min(tracks.len() - 1);
        let urls: Vec<String> = tracks
            .iter()
            .take(20)
            .filter_map(|t| t.thumbnail_url.clone())
            .collect();
        self.queue = tracks;
        let thumb_task = self.enqueue_thumbs(urls, ThumbSize::Small256);
        let play_task = self.play_index(idx);
        Task::batch([thumb_task, play_task])
    }

    fn play_index(&mut self, idx: usize) -> Task<Message> {
        let Some(track) = self.queue.get(idx).cloned() else {
            return Task::none();
        };
        self.current_index = Some(idx);
        self.stream_generation += 1;
        let gen = self.stream_generation;
        self.gapless_prefetched_for = None;
        self.gapless_queued_video_id = None;
        self.gapless_audio_source = None;
        self.seeking_preview = None;
        self.clock.reset(track.duration_secs.unwrap_or(0) as f64);
        self.clock.set_buffering(true);

        let mut tasks = self.on_track_activated(&track);

        let vid = track.video_id.clone();
        let quality = self.settings.audio_quality;
        let ytm = Arc::clone(&self.ytm);
        let cache = Arc::clone(&self.audio_cache);

        let resolve_task = Task::perform(
            async move {
                if let Some(cached_path) = cache.lookup_cached_file(&vid) {
                    return Ok(ResolvedTarget::CachedFile(cached_path));
                }
                let stream = ytm
                    .resolve_audio_stream(&vid, quality)
                    .await
                    .map_err(|e| e.to_string())?;
                Ok(ResolvedTarget::RemoteStream {
                    url: stream.url,
                    user_agent: stream.user_agent,
                    mime_type: stream.mime_type,
                })
            },
            move |result| Message::StreamResolved {
                gen,
                video_id: track.video_id.clone(),
                result,
            },
        );
        tasks.push(resolve_task);
        Task::batch(tasks)
    }

    fn on_track_activated(&mut self, track: &Track) -> Vec<Task<Message>> {
        let mut tasks = Vec::new();
        let prev_flush = self.flush_active_history(true);
        self.history_tracker = None;
        tasks.push(prev_flush);

        let _ = self.db.record_recent_track(track);
        self.recent_tracks = self.db.list_recent_tracks(12).unwrap_or_default();
        self.cached_bytes = self.audio_cache.total_size_bytes();

        self.sponsor_segments.clear();
        self.skipped_segments.clear();
        self.active_lyrics = None;
        self.lyrics_loading = true;
        let offset_entry = self
            .db
            .get_lyrics_offset_entry(&track.video_id)
            .ok()
            .flatten();
        self.lyrics_offset_ms = offset_entry.map(|e| e.offset_ms).unwrap_or(0);
        self.lyrics_offset_has_saved = offset_entry.is_some();
        self.lyrics_manual_touched = false;
        self.lyrics_auto_syncing = false;
        self.active_audio_source = self
            .audio_cache
            .lookup_cached_file(&track.video_id)
            .map(AudioSyncSource::LocalFile);
        self.manual_scroll_until = None;
        self.lyrics_settle_until = Some(Instant::now() + Duration::from_millis(1400));

        self.sync_mpris(true);

        if let Some(url) = &track.thumbnail_url {
            tasks.push(self.enqueue_thumbs(vec![url.clone()], ThumbSize::Large600));
            tasks.push(self.enqueue_thumbs(vec![url.clone()], ThumbSize::Small256));
        }

        // Start YouTube Music History & Recap telemetry session
        if self.settings.ytm_history_sync && self.auth_store.ytm.is_some() {
            self.history_tracker = Some(ActiveHistoryTracker {
                video_id: track.video_id.clone(),
                session: None,
                started_at: Instant::now(),
                playback_ping_sent: false,
                segment_start_secs: 0.0,
                last_pos_secs: 0.0,
                last_watchtime_ping_at: Instant::now(),
                final_sent: false,
            });
            let ytm = Arc::clone(&self.ytm);
            let vid_track = track.video_id.clone();
            let vid_ret = track.video_id.clone();
            tasks.push(Task::perform(
                async move { ytm.fetch_playback_tracking(&vid_track).await.ok().flatten() },
                move |session| Message::PlaybackTrackingReady {
                    video_id: vid_ret,
                    session,
                },
            ));
        }

        // Fetch Apple Music / LRCLIB / YTM lyrics
        let lyrics_svc = Arc::clone(&self.lyrics_svc);
        let t_clone = track.clone();
        let vid_lyrics = track.video_id.clone();
        tasks.push(Task::perform(
            async move {
                lyrics_svc
                    .fetch_lyrics(&t_clone)
                    .await
                    .ok()
                    .flatten()
            },
            move |doc| Message::LyricsLoaded {
                video_id: vid_lyrics,
                doc,
            },
        ));

        // Fetch SponsorBlock Music segments if enabled
        if self.settings.sponsorblock_enabled {
            let db = Arc::clone(&self.db);
            let http = self.ytm.http().clone();
            let vid = track.video_id.clone();
            let vid_ret = track.video_id.clone();
            tasks.push(Task::perform(
                async move {
                    if let Ok(Some(cached)) = db.get_sponsorblock(&vid, 7 * 86_400) {
                        return cached;
                    }
                    let segs = fetch_sponsor_segments(&http, &vid).await.unwrap_or_default();
                    let _ = db.put_sponsorblock(&vid, &segs);
                    segs
                },
                move |segments| Message::SponsorSegmentsLoaded {
                    video_id: vid_ret,
                    segments,
                },
            ));
        }

        // Autoplay Radio refill when nearing queue end
        if self.settings.autoplay_radio && !self.radio_fetching {
            let remaining = self
                .current_index
                .map(|i| self.queue.len().saturating_sub(i + 1))
                .unwrap_or(0);
            if remaining <= 2 {
                self.radio_fetching = true;
                let ytm = Arc::clone(&self.ytm);
                let seed = track.video_id.clone();
                let seed_ret = track.video_id.clone();
                tasks.push(Task::perform(
                    async move {
                        ytm.fetch_radio_next(&seed, None)
                            .await
                            .map_err(|e| e.to_string())
                    },
                    move |result| Message::RadioLoaded {
                        seed_video_id: seed_ret,
                        result,
                    },
                ));
            }
        }

        tasks
    }

    fn handle_audio_event(&mut self, ev: AudioEvent) -> Task<Message> {
        match ev {
            AudioEvent::Position(pos) => {
                self.clock.sync_from_audio(pos);
                self.mpris.update_position_silent(pos);

                let mut tasks = Vec::new();
                let active_vid = self
                    .current_index
                    .and_then(|idx| self.queue.get(idx))
                    .map(|t| t.video_id.as_str());
                let (should_start, should_periodic_flush) =
                    if let Some(tracker) = self.history_tracker.as_mut() {
                        let is_active = active_vid == Some(tracker.video_id.as_str());
                        if is_active {
                            tracker.last_pos_secs = pos;
                            let start = self.clock.is_playing
                                && !tracker.playback_ping_sent
                                && tracker.session.is_some()
                                && pos >= 1.5;
                            let periodic = self.clock.is_playing
                                && tracker.playback_ping_sent
                                && !tracker.final_sent
                                && tracker.last_watchtime_ping_at.elapsed()
                                    >= Duration::from_secs(30)
                                && pos - tracker.segment_start_secs >= 1.0;
                            (start, periodic)
                        } else {
                            (false, false)
                        }
                    } else {
                        (false, false)
                    };
                if should_start {
                    tasks.push(self.fire_playback_start_ping(pos));
                } else if should_periodic_flush {
                    tasks.push(self.flush_active_history(false));
                }

                // SponsorBlock auto-skip check
                if self.settings.sponsorblock_enabled && !self.sponsor_segments.is_empty() {
                    for (idx, seg) in self.sponsor_segments.iter().enumerate() {
                        if !self.skipped_segments.contains(&idx)
                            && pos >= seg.start_secs
                            && pos < seg.end_secs - 0.5
                        {
                            self.skipped_segments.insert(idx);
                            let target = seg.end_secs;
                            let cat = seg.category.clone();
                            tasks.push(self.on_history_seek(target));
                            self.audio.send(AudioCommand::SeekAbsolute(target));
                            self.clock.update_position(target);
                            self.mpris.emit_seeked(target);
                            self.show_toast(&format!("Skipped {cat} via SponsorBlock"));
                            break;
                        }
                    }
                }

                // Gapless prefetch at 65% progress
                if let Some(active) = self.active_track().cloned() {
                    let dur = self.clock.duration_secs;
                    if self.clock.is_playing
                        && dur > 8.0
                        && pos / dur >= 0.65
                        && self.gapless_prefetched_for.as_deref() != Some(&active.video_id)
                    {
                        self.gapless_prefetched_for = Some(active.video_id.clone());
                        if let Some(next_idx) = self.next_queue_index(false) {
                            if let Some(next_track) = self.queue.get(next_idx).cloned() {
                                if next_track.video_id != active.video_id {
                                    let gen = self.stream_generation;
                                    let next_vid = next_track.video_id.clone();
                                    let quality = self.settings.audio_quality;
                                    let ytm = Arc::clone(&self.ytm);
                                    let cache = Arc::clone(&self.audio_cache);
                                    tasks.push(Task::perform(
                                        async move {
                                            if let Some(p) = cache.lookup_cached_file(&next_vid) {
                                                return Ok(ResolvedTarget::CachedFile(p));
                                            }
                                            let s = ytm
                                                .resolve_audio_stream(&next_vid, quality)
                                                .await
                                                .map_err(|e| e.to_string())?;
                                            Ok(ResolvedTarget::RemoteStream {
                                                url: s.url,
                                                user_agent: s.user_agent,
                                                mime_type: s.mime_type,
                                            })
                                        },
                                        move |result| Message::GaplessResolved {
                                            gen,
                                            video_id: next_track.video_id.clone(),
                                            result,
                                        },
                                    ));
                                }
                            }
                        }
                    }
                }
                if tasks.is_empty() {
                    Task::none()
                } else {
                    Task::batch(tasks)
                }
            }
            AudioEvent::Duration(dur) => {
                self.clock.duration_secs = dur;
                self.sync_mpris(true);
                Task::none()
            }
            AudioEvent::Paused(paused) => {
                self.clock.set_playing(!paused);
                let task = if paused {
                    self.flush_active_history(false)
                } else {
                    if let Some(tracker) = self.history_tracker.as_mut() {
                        tracker.last_watchtime_ping_at = Instant::now();
                    }
                    Task::none()
                };
                self.sync_mpris(false);
                task
            }
            AudioEvent::Buffering(buf) => {
                self.clock.set_buffering(buf);
                Task::none()
            }
            AudioEvent::FileLoaded => {
                self.clock.set_buffering(false);
                self.clock.set_playing(true);
                self.sync_mpris(false);
                Task::none()
            }
            AudioEvent::TrackEnded { eof } => {
                if !eof {
                    return Task::none();
                }
                if let Some(tracker) = self.history_tracker.as_mut() {
                    if self.clock.duration_secs > tracker.last_pos_secs {
                        tracker.last_pos_secs = self.clock.duration_secs;
                    }
                }
                if self.repeat == RepeatMode::One {
                    if let Some(idx) = self.current_index {
                        return self.play_index(idx);
                    }
                }
                if let Some(next_idx) = self.next_queue_index(false) {
                    let next_track = self.queue[next_idx].clone();
                    if self.gapless_queued_video_id.as_deref() == Some(&next_track.video_id) {
                        // mpv already transitioned seamlessly to the appended track!
                        let gapless_src = self
                            .gapless_audio_source
                            .take()
                            .filter(|(vid, _)| vid == &next_track.video_id)
                            .map(|(_, src)| src);
                        self.current_index = Some(next_idx);
                        self.gapless_queued_video_id = None;
                        self.gapless_prefetched_for = None;
                        self.clock.reset(next_track.duration_secs.unwrap_or(0) as f64);
                        self.clock.set_playing(true);
                        let tasks = self.on_track_activated(&next_track);
                        if self.active_audio_source.is_none() {
                            self.active_audio_source = gapless_src;
                        }
                        return Task::batch(tasks);
                    }
                    return self.play_index(next_idx);
                }
                let flush = self.flush_active_history(true);
                self.history_tracker = None;
                self.clock.set_playing(false);
                self.sync_mpris(false);
                flush
            }
            AudioEvent::Error(err) => {
                self.clock.set_playing(false);
                self.clock.set_buffering(false);
                self.sync_mpris(false);
                self.show_toast(&err);
                Task::none()
            }
        }
    }

    fn handle_tick(&mut self, now: Instant) -> Task<Message> {
        let dt = now.saturating_duration_since(self.last_tick).as_secs_f32().min(0.05);
        self.last_tick = now;

        if self.clock.is_playing && !self.clock.is_buffering {
            self.anim_time += dt;
        }

        if let Some((_, expires)) = &self.toast {
            if now >= *expires {
                self.toast = None;
            }
        }

        // Smooth cover palette interpolation
        if self.palette_lerping {
            let k = (dt * 4.5).min(1.0);
            let mut max_diff = 0.0f32;
            for i in 0..3 {
                let d = self.target_palette.accent[i] - self.current_palette.accent[i];
                max_diff = max_diff.max(d.abs());
                self.current_palette.accent[i] += d * k;
            }
            for row_i in 0..4 {
                for c in 0..3 {
                    let d = self.target_palette.mesh[row_i][c] - self.current_palette.mesh[row_i][c];
                    max_diff = max_diff.max(d.abs());
                    self.current_palette.mesh[row_i][c] += d * k;
                }
            }
            if max_diff < 0.004 {
                self.current_palette = self.target_palette;
                self.palette_lerping = false;
            }
        }

        if let Some(until) = self.lyrics_settle_until {
            if now >= until {
                self.lyrics_settle_until = None;
            }
        }

        Task::none()
    }

    fn handle_key_event(&mut self, ke: keyboard::Event) -> Task<Message> {
        let keyboard::Event::KeyPressed {
            key, modifiers, ..
        } = ke
        else {
            return Task::none();
        };

        match &key {
            keyboard::Key::Character(c) if modifiers.control() && c.eq_ignore_ascii_case("k") => {
                if self.quick_search_open {
                    return self.update(Message::CloseQuickSearch);
                } else {
                    return self.update(Message::OpenQuickSearch);
                }
            }
            keyboard::Key::Character(c) if modifiers.control() && c.eq_ignore_ascii_case("l") => {
                self.quick_search_open = false;
                return self.update(Message::ToggleLyricsFullscreen);
            }
            keyboard::Key::Named(Named::Escape) => {
                if self.quick_search_open {
                    return self.update(Message::CloseQuickSearch);
                }
                if self.lyrics_fullscreen {
                    self.lyrics_fullscreen = false;
                    return Task::none();
                }
            }
            _ => {}
        }

        if self.quick_search_open {
            match key {
                keyboard::Key::Named(Named::ArrowDown) => {
                    return self.update(Message::QuickSearchMove(1));
                }
                keyboard::Key::Named(Named::ArrowUp) => {
                    return self.update(Message::QuickSearchMove(-1));
                }
                _ => return Task::none(),
            }
        }

        match key {
            keyboard::Key::Named(Named::Space) => self.update(Message::TogglePlayPause),
            keyboard::Key::Named(Named::ArrowRight) => {
                let target = self.clock.current_secs() + 5.0;
                self.update(Message::SeekAbsolute(target))
            }
            keyboard::Key::Named(Named::ArrowLeft) => {
                let target = (self.clock.current_secs() - 5.0).max(0.0);
                self.update(Message::SeekAbsolute(target))
            }
            keyboard::Key::Named(Named::ArrowUp) => {
                let v = (self.settings.volume + 0.05).min(1.0);
                self.update(Message::VolumeChanged(v))
            }
            keyboard::Key::Named(Named::ArrowDown) => {
                let v = (self.settings.volume - 0.05).max(0.0);
                self.update(Message::VolumeChanged(v))
            }
            keyboard::Key::Character(c) if c.eq_ignore_ascii_case("m") => {
                self.update(Message::ToggleMute)
            }
            _ => Task::none(),
        }
    }

    fn handle_mpris_command(&mut self, cmd: MprisCommand) -> Task<Message> {
        match cmd {
            MprisCommand::Raise => window::oldest().and_then(window::gain_focus),
            MprisCommand::Quit => self.update(Message::WindowClose),
            MprisCommand::Play => {
                self.audio.send(AudioCommand::Resume);
                Task::none()
            }
            MprisCommand::Pause => {
                self.audio.send(AudioCommand::Pause);
                Task::none()
            }
            MprisCommand::PlayPause => self.update(Message::TogglePlayPause),
            MprisCommand::Stop => {
                let flush = self.flush_active_history(true);
                self.history_tracker = None;
                self.audio.send(AudioCommand::Stop);
                self.clock.set_playing(false);
                self.sync_mpris(false);
                flush
            }
            MprisCommand::Next => self.update(Message::NextTrack),
            MprisCommand::Previous => self.update(Message::PrevTrack),
            MprisCommand::SeekRelativeSecs(delta) => {
                let target = (self.clock.current_secs() + delta).max(0.0);
                self.update(Message::SeekAbsolute(target))
            }
            MprisCommand::SetPositionSecs(secs) => self.update(Message::SeekAbsolute(secs)),
            MprisCommand::SetVolume(vol) => self.update(Message::VolumeChanged(vol)),
            MprisCommand::SetShuffle(s) => {
                self.shuffle = s;
                self.sync_mpris(false);
                Task::none()
            }
            MprisCommand::SetRepeat(r) => {
                self.repeat = r;
                self.sync_mpris(false);
                Task::none()
            }
        }
    }

    fn next_queue_index(&self, wrap_on_manual: bool) -> Option<usize> {
        if self.queue.is_empty() {
            return None;
        }
        let cur = self.current_index.unwrap_or(0);
        if self.shuffle && self.queue.len() > 1 {
            // Deterministic pseudo-random hop based on current time nanos without extra rng crate
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.subsec_nanos() as usize)
                .unwrap_or(1);
            let mut next = (cur + 1 + (nanos % (self.queue.len() - 1))) % self.queue.len();
            if next == cur {
                next = (cur + 1) % self.queue.len();
            }
            return Some(next);
        }
        if cur + 1 < self.queue.len() {
            Some(cur + 1)
        } else if self.repeat == RepeatMode::All || wrap_on_manual {
            Some(0)
        } else {
            None
        }
    }

    fn sync_mpris(&self, metadata_dirty: bool) {
        let track = self.active_track().cloned();
        let art_uri = track
            .as_ref()
            .and_then(|t| t.thumbnail_url.as_deref())
            .and_then(|u| self.thumbs.local_file_uri(u).or_else(|| Some(u.to_string())));

        let can_prev = self.current_index.map(|i| i > 0).unwrap_or(false)
            || (self.repeat == RepeatMode::All && !self.queue.is_empty());
        let can_next = !self.queue.is_empty()
            && (self.current_index.map(|i| i + 1 < self.queue.len()).unwrap_or(false)
                || self.repeat == RepeatMode::All
                || self.shuffle);

        let snap = MprisSnapshot {
            track,
            art_uri,
            is_playing: self.clock.is_playing,
            position_secs: self.clock.current_secs(),
            duration_secs: self.clock.duration_secs,
            volume: if self.muted { 0.0 } else { self.settings.volume },
            shuffle: self.shuffle,
            repeat: self.repeat,
            can_next,
            can_prev,
        };
        self.mpris.sync_state(snap, metadata_dirty);
    }

    fn enqueue_thumbs(&mut self, urls: Vec<String>, size: ThumbSize) -> Task<Message> {
        let (dir, http) = self.thumbs.clone_fetcher();
        let dir = Arc::new(dir);
        let mut tasks = Vec::new();
        for url in urls {
            if self.thumbs.mark_if_needed(&url, size) {
                let d = Arc::clone(&dir);
                let h = http.clone();
                let u_task = url.clone();
                let u_msg = url.clone();
                tasks.push(Task::perform(
                    async move { fetch_and_decode_thumb(d, h, u_task, size).await },
                    move |loaded| Message::ThumbLoaded {
                        url: u_msg,
                        size,
                        loaded,
                    },
                ));
            }
        }
        if tasks.is_empty() {
            Task::none()
        } else {
            Task::batch(tasks)
        }
    }

    fn fire_playback_start_ping(&mut self, cmt_secs: f64) -> Task<Message> {
        if !self.settings.ytm_history_sync || self.auth_store.ytm.is_none() {
            return Task::none();
        }
        let Some(tracker) = self.history_tracker.as_mut() else {
            return Task::none();
        };
        if tracker.playback_ping_sent {
            return Task::none();
        }
        let Some(session) = tracker.session.clone() else {
            return Task::none();
        };
        tracker.playback_ping_sent = true;
        tracker.last_watchtime_ping_at = Instant::now();
        let ytm = Arc::clone(&self.ytm);
        let volume_pct = (self.settings.volume * 100.0).round().clamp(0.0, 100.0) as u8;
        let muted = self.muted;
        Task::perform(
            async move {
                if let Err(err) = ytm
                    .report_playback_start(&session, cmt_secs, volume_pct, muted)
                    .await
                {
                    tracing::debug!("YTM playback start telemetry failed: {err}");
                }
            },
            |_| Message::Noop,
        )
    }

    fn flush_active_history(&mut self, is_final: bool) -> Task<Message> {
        if !self.settings.ytm_history_sync || self.auth_store.ytm.is_none() {
            return Task::none();
        }
        let Some(tracker) = self.history_tracker.as_mut() else {
            return Task::none();
        };
        if tracker.final_sent {
            return Task::none();
        }
        let Some(session) = tracker.session.clone() else {
            return Task::none();
        };
        if !tracker.playback_ping_sent {
            if is_final {
                tracker.final_sent = true;
            }
            return Task::none();
        }

        let st_secs = tracker.segment_start_secs.max(0.0);
        let et_secs = tracker.last_pos_secs.max(st_secs);
        tracker.segment_start_secs = et_secs;
        tracker.last_watchtime_ping_at = Instant::now();
        if is_final {
            tracker.final_sent = true;
        }

        if et_secs - st_secs < 0.5 {
            return Task::none();
        }

        let rt_secs = tracker.started_at.elapsed().as_secs_f64();
        let playing = self.clock.is_playing && !is_final;
        let ytm = Arc::clone(&self.ytm);
        let volume_pct = (self.settings.volume * 100.0).round().clamp(0.0, 100.0) as u8;
        let muted = self.muted;
        Task::perform(
            async move {
                if let Err(err) = ytm
                    .report_watchtime(
                        &session, st_secs, et_secs, et_secs, rt_secs, playing, is_final,
                        volume_pct, muted,
                    )
                    .await
                {
                    tracing::debug!("YTM watchtime telemetry failed: {err}");
                }
            },
            |_| Message::Noop,
        )
    }

    fn on_history_seek(&mut self, target_secs: f64) -> Task<Message> {
        let task = self.flush_active_history(false);
        if let Some(tracker) = self.history_tracker.as_mut() {
            let clamped = if self.clock.duration_secs > 0.0 {
                target_secs.clamp(0.0, self.clock.duration_secs)
            } else {
                target_secs.max(0.0)
            };
            tracker.segment_start_secs = clamped;
            tracker.last_pos_secs = clamped;
            tracker.last_watchtime_ping_at = Instant::now();
        }
        task
    }

    fn maybe_spawn_auto_sync(&mut self, manual: bool) -> Task<Message> {
        if self.lyrics_auto_syncing {
            return Task::none();
        }
        let Some(track) = self.active_track().cloned() else {
            return Task::none();
        };
        let Some(doc) = self.active_lyrics.clone() else {
            return Task::none();
        };
        if doc.lines.len() < 3 {
            return Task::none();
        }
        if !manual {
            if !self.settings.lyrics_auto_sync
                || self.lyrics_offset_has_saved
                || doc.sync_level == SyncLevel::Plain
                || doc.provider == "YouTube Music"
                || self.active_audio_source.is_none()
            {
                return Task::none();
            }
        }

        let audio_src = self
            .audio_cache
            .lookup_cached_file(&track.video_id)
            .map(AudioSyncSource::LocalFile)
            .or_else(|| self.active_audio_source.clone());

        if manual
            && audio_src.is_none()
            && (doc.sync_level == SyncLevel::Plain || doc.provider == "YouTube Music")
        {
            self.show_toast("Audio stream not ready yet");
            return Task::none();
        }

        if manual {
            self.show_toast("Running local Whisper AI sync...");
        }

        self.lyrics_auto_syncing = true;
        let lyrics_svc = Arc::clone(&self.lyrics_svc);
        let vid = track.video_id;
        let vid_ret = vid.clone();
        Task::perform(
            async move {
                lyrics_svc
                    .auto_align_lyrics(&vid, &doc, audio_src.as_ref(), manual)
                    .await
            },
            move |result| Message::LyricsAutoSyncCompleted {
                video_id: vid_ret,
                manual,
                result,
            },
        )
    }
}

fn shelf_thumb_url(item: &ShelfItem) -> Option<String> {
    match item {
        ShelfItem::Track(t) => t.thumbnail_url.clone(),
        ShelfItem::Album { thumbnail_url, .. }
        | ShelfItem::Playlist { thumbnail_url, .. }
        | ShelfItem::Artist { thumbnail_url, .. } => thumbnail_url.clone(),
    }
}
