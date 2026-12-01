use std::collections::HashSet;
use std::hash::{Hash, Hasher};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use aether_audio::{AudioCacheManager, AudioCommand, AudioEngine, AudioEvent, PlaybackClock};
use aether_core::{
    AccentPalette, AppPaths, CollectionDetail, Database, HomeSection, RepeatMode, SearchFilter,
    SearchResults, Settings, ShelfItem, SponsorSegment, Track,
};
use aether_lyrics::{LyricsDocument, LyricsService};
use aether_ytm::{fetch_sponsor_segments, is_ytdlp_available, YtmClient};
use futures_core::Stream;
use iced::gradient::{self, Linear};
use iced::keyboard::{self, key::Named};
use iced::widget::{column, container, operation, row, space, stack, text, Id};
use iced::{
    event, time, window, Background, Color, Degrees, Element, Length, Padding, Size, Subscription,
    Task, Theme,
};
use tokio::sync::mpsc;

use crate::message::{Message, Page, ResolvedTarget};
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

pub struct AetherApp {
    paths: AppPaths,
    settings: Settings,
    db: Arc<Database>,
    ytm: Arc<YtmClient>,
    lyrics_svc: Arc<LyricsService>,
    audio: AudioEngine,
    audio_cache: Arc<AudioCacheManager>,
    mpris: MprisController,
    audio_rx: SharedReceiver<AudioEvent>,
    mpris_rx: SharedReceiver<MprisCommand>,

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
    radio_fetching: bool,
    cached_bytes: u64,

    // SponsorBlock
    sponsor_segments: Vec<SponsorSegment>,
    skipped_segments: HashSet<usize>,

    // Lyrics & Apple Music animation
    active_lyrics: Option<LyricsDocument>,
    lyrics_loading: bool,
    lyrics_line_focus: Vec<f32>,
    lyrics_scroll_id: Id,
    current_scroll_y: f32,
    target_scroll_y: f32,
    lyrics_viewport_h: f32,
    lyrics_content_h: f32,
    manual_scroll_until: Option<Instant>,
    programmatic_scroll_until: Option<Instant>,
    last_auto_scroll_line: Option<usize>,
    anim_time: f32,
    last_tick: Instant,

    // Visuals & notifications
    thumbs: ThumbCache,
    current_palette: AccentPalette,
    target_palette: AccentPalette,
    palette_lerping: bool,
    toast: Option<(String, Instant)>,
}

impl AetherApp {
    pub fn boot() -> (Self, Task<Message>) {
        let paths = AppPaths::discover().expect("XDG directories unavailable");
        let settings = Settings::load(&paths);
        let db = Arc::new(Database::open(&paths.db_path).expect("SQLite init failed"));
        let ytm = Arc::new(YtmClient::new().expect("HTTP client init failed"));
        let lyrics_svc = Arc::new(LyricsService::new(Arc::clone(&db), Arc::clone(&ytm)));
        let audio_cache = Arc::new(AudioCacheManager::new(
            paths.audio_cache_dir.clone(),
            Arc::clone(&db),
        ));

        let (audio, audio_ev_rx) =
            AudioEngine::start(settings.volume).expect("libmpv initialization failed");
        let (mpris, mpris_cmd_rx) = MprisController::start();

        let recent_tracks = db.list_recent_tracks(12).unwrap_or_default();
        let cached_bytes = audio_cache.total_size_bytes();
        let thumbs = ThumbCache::new(paths.thumb_cache_dir.clone());
        let ytdlp_available = is_ytdlp_available();

        let mut app = Self {
            paths,
            settings,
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
            radio_fetching: false,
            cached_bytes,
            sponsor_segments: Vec::new(),
            skipped_segments: HashSet::new(),
            active_lyrics: None,
            lyrics_loading: false,
            lyrics_line_focus: Vec::new(),
            lyrics_scroll_id: Id::unique(),
            current_scroll_y: 0.0,
            target_scroll_y: 0.0,
            lyrics_viewport_h: 480.0,
            lyrics_content_h: 900.0,
            manual_scroll_until: None,
            programmatic_scroll_until: None,
            last_auto_scroll_line: None,
            anim_time: 0.0,
            last_tick: Instant::now(),
            thumbs,
            current_palette: AccentPalette::default(),
            target_palette: AccentPalette::default(),
            palette_lerping: false,
            toast: None,
        };

        let mut tasks = vec![app.fetch_home_task()];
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

    fn lyrics_focus_animating(&self) -> bool {
        let Some(doc) = &self.active_lyrics else {
            return false;
        };
        let active_idx = doc.active_line_index(self.clock.current_ms());
        self.lyrics_line_focus.iter().enumerate().any(|(idx, &f)| {
            let target = if active_idx == Some(idx) { 1.0 } else { 0.0 };
            (target - f).abs() > 0.005
        })
    }

    fn sidebar_collapsed(&self) -> bool {
        self.settings.sidebar_collapsed || self.window_size.width < 920.0
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let audio_sub = Subscription::run_with(self.audio_rx.clone(), spawn_audio_stream);
        let mpris_sub = Subscription::run_with(self.mpris_rx.clone(), spawn_mpris_stream);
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
        let scroll_active = (self.target_scroll_y - self.current_scroll_y).abs() > 0.6;
        let animate_shader = lyrics_visible && !self.settings.lyrics_low_power && self.clock.is_playing;
        let focus_animating = lyrics_visible && self.lyrics_focus_animating();
        let needs_tick = (self.clock.is_playing && !self.clock.is_buffering)
            || self.palette_lerping
            || scroll_active
            || focus_animating
            || animate_shader
            || self.toast.is_some();

        let tick_sub = if needs_tick {
            time::every(Duration::from_millis(16)).map(Message::AnimationTick)
        } else {
            Subscription::none()
        };

        Subscription::batch([audio_sub, mpris_sub, resize_sub, close_sub, key_sub, tick_sub])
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
                    self.page = prev;
                }
                Task::none()
            }
            Message::GoForward => {
                if let Some(next) = self.history_forward.pop() {
                    self.history_back.push(self.page.clone());
                    self.page = next;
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
                self.last_auto_scroll_line = None;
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
                            .take(24)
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
                            .take(20)
                            .filter_map(|t| t.thumbnail_url.clone())
                            .collect();
                        urls.extend(
                            res.albums
                                .iter()
                                .chain(res.artists.iter())
                                .chain(res.playlists.iter())
                                .take(24)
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
                            self.current_index = None;
                            self.audio.send(AudioCommand::Stop);
                            self.clock.reset(0.0);
                            self.sync_mpris(true);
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
                self.queue.clear();
                self.current_index = None;
                self.active_lyrics = None;
                self.lyrics_line_focus.clear();
                self.gapless_queued_video_id = None;
                self.gapless_prefetched_for = None;
                self.audio.send(AudioCommand::Stop);
                self.clock.reset(0.0);
                self.sync_mpris(true);
                Task::none()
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
                    self.audio.send(AudioCommand::SeekAbsolute(0.0));
                    self.clock.update_position(0.0);
                    self.mpris.emit_seeked(0.0);
                    return Task::none();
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
                    self.audio.send(AudioCommand::SeekAbsolute(target));
                    self.clock.update_position(target);
                    self.mpris.emit_seeked(target);
                }
                Task::none()
            }
            Message::SeekAbsolute(secs) => {
                self.audio.send(AudioCommand::SeekAbsolute(secs));
                self.clock.update_position(secs);
                self.mpris.emit_seeked(secs);
                self.last_auto_scroll_line = None;
                Task::none()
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
                        self.audio.send(AudioCommand::PlayFile { path, video_id });
                    }
                    Ok(ResolvedTarget::RemoteStream {
                        url,
                        user_agent,
                        mime_type,
                    }) => {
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
                        self.audio
                            .send(AudioCommand::AppendGaplessFile { path, video_id: video_id.clone() });
                        self.gapless_queued_video_id = Some(video_id);
                    }
                    Ok(ResolvedTarget::RemoteStream {
                        url,
                        user_agent,
                        mime_type,
                    }) => {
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
            Message::AudioEvent(ev) => self.handle_audio_event(ev),

            // Lyrics & Animation
            Message::LyricsLoaded { video_id, doc } => {
                if self.active_track().map(|t| t.video_id.as_str()) == Some(video_id.as_str()) {
                    self.lyrics_loading = false;
                    self.lyrics_line_focus = doc
                        .as_ref()
                        .map(|d| vec![0.0; d.lines.len()])
                        .unwrap_or_default();
                    self.active_lyrics = doc;
                    self.last_auto_scroll_line = None;
                    if self.clock.current_ms() < 2000 {
                        self.current_scroll_y = 0.0;
                        self.target_scroll_y = 0.0;
                        self.programmatic_scroll_until =
                            Some(Instant::now() + Duration::from_millis(120));
                        return operation::scroll_to(
                            self.lyrics_scroll_id.clone(),
                            operation::AbsoluteOffset {
                                x: None,
                                y: Some(0.0),
                            },
                        );
                    }
                }
                Task::none()
            }
            Message::LyricsScrolled(viewport) => {
                let abs_y = viewport.absolute_offset().y;
                self.lyrics_viewport_h = viewport.bounds().height;
                self.lyrics_content_h = viewport.content_bounds().height;

                let is_programmatic = self
                    .programmatic_scroll_until
                    .map(|t| Instant::now() < t)
                    .unwrap_or(false);
                if !is_programmatic && (abs_y - self.current_scroll_y).abs() > 10.0 {
                    self.current_scroll_y = abs_y;
                    self.target_scroll_y = abs_y;
                    self.manual_scroll_until = Some(Instant::now() + Duration::from_secs(4));
                }
                Task::none()
            }
            Message::ResyncLyrics => {
                self.manual_scroll_until = None;
                self.last_auto_scroll_line = None;
                Task::none()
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

            // Window / Keyboard / MPRIS
            Message::WindowResized(size) => {
                self.window_size = size;
                self.lyrics_viewport_h =
                    (size.height - if self.lyrics_fullscreen { 160.0 } else { 220.0 }).max(260.0);
                Task::none()
            }
            Message::WindowDrag => window::oldest().and_then(window::drag),
            Message::WindowMinimize => {
                window::oldest().and_then(|wid| window::minimize(wid, true))
            }
            Message::WindowToggleMaximize => window::oldest().and_then(window::toggle_maximize),
            Message::WindowClose => {
                self.audio.send(AudioCommand::Shutdown);
                window::oldest().and_then(window::close)
            }
            Message::CloseRequested(id) => {
                self.audio.send(AudioCommand::Shutdown);
                window::close(id)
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
        let pos_secs = self.seeking_preview.unwrap_or_else(|| self.clock.current_secs());
        let pos_ms = (pos_secs * 1000.0).round() as u64;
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
                &self.lyrics_line_focus,
                self.lyrics_loading,
                pos_ms,
                self.anim_time,
                self.current_palette.mesh,
                self.settings.lyrics_low_power,
                self.settings.lyrics_romanization,
                true,
                self.window_size.width,
                self.lyrics_scroll_id.clone(),
                manual_paused,
                &self.thumbs,
                pal,
            );

            if let Some(track) = active_track {
                let docked_bar = container(ui::player_bar::view(
                    track,
                    &self.thumbs,
                    self.clock.is_playing,
                    self.clock.is_buffering,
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
                .width(Length::Fill)
                .height(Length::Fill)
                .align_y(iced::alignment::Vertical::Bottom)
                .padding(Padding {
                    top: 0.0,
                    right: 14.0,
                    bottom: 14.0,
                    left: 14.0,
                });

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
                    self.search_input_id.clone(),
                    &self.thumbs,
                    pal,
                ),
                Page::Collection(_) => ui::detail::view(
                    self.collection_detail.as_ref(),
                    self.collection_loading,
                    self.collection_error.as_deref(),
                    active_vid,
                    &self.thumbs,
                    pal,
                ),
                Page::Lyrics => ui::lyrics_view::view(
                    active_track,
                    self.active_lyrics.as_ref(),
                    &self.lyrics_line_focus,
                    self.lyrics_loading,
                    pos_ms,
                    self.anim_time,
                    self.current_palette.mesh,
                    self.settings.lyrics_low_power,
                    self.settings.lyrics_romanization,
                    false,
                    self.window_size.width,
                    self.lyrics_scroll_id.clone(),
                    manual_paused,
                    &self.thumbs,
                    pal,
                ),
                Page::Settings => ui::settings::view(
                    &self.settings,
                    self.cached_bytes,
                    self.ytdlp_available,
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

            let main_area = row![
                ui::sidebar::view(
                    &self.page,
                    self.sidebar_collapsed(),
                    self.queue.len(),
                    self.cached_bytes as f64 / (1024.0 * 1024.0),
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
        let _ = self.db.record_recent_track(track);
        self.recent_tracks = self.db.list_recent_tracks(12).unwrap_or_default();
        self.cached_bytes = self.audio_cache.total_size_bytes();

        self.sponsor_segments.clear();
        self.skipped_segments.clear();
        self.active_lyrics = None;
        self.lyrics_line_focus.clear();
        self.lyrics_loading = true;
        self.last_auto_scroll_line = None;
        self.manual_scroll_until = None;

        self.sync_mpris(true);

        let mut tasks = Vec::new();
        if let Some(url) = &track.thumbnail_url {
            tasks.push(self.enqueue_thumbs(vec![url.clone()], ThumbSize::Large600));
            tasks.push(self.enqueue_thumbs(vec![url.clone()], ThumbSize::Small256));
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
                self.clock.update_position(pos);
                self.mpris.update_position_silent(pos);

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
                                    return Task::perform(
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
                                    );
                                }
                            }
                        }
                    }
                }
                Task::none()
            }
            AudioEvent::Duration(dur) => {
                self.clock.duration_secs = dur;
                self.sync_mpris(true);
                Task::none()
            }
            AudioEvent::Paused(paused) => {
                self.clock.set_playing(!paused);
                self.sync_mpris(false);
                Task::none()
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
                if self.repeat == RepeatMode::One {
                    if let Some(idx) = self.current_index {
                        return self.play_index(idx);
                    }
                }
                if let Some(next_idx) = self.next_queue_index(false) {
                    let next_track = self.queue[next_idx].clone();
                    if self.gapless_queued_video_id.as_deref() == Some(&next_track.video_id) {
                        // mpv already transitioned seamlessly to the appended track!
                        self.current_index = Some(next_idx);
                        self.gapless_queued_video_id = None;
                        self.gapless_prefetched_for = None;
                        self.clock.reset(next_track.duration_secs.unwrap_or(0) as f64);
                        self.clock.set_playing(true);
                        let tasks = self.on_track_activated(&next_track);
                        return Task::batch(tasks);
                    }
                    return self.play_index(next_idx);
                }
                self.clock.set_playing(false);
                self.sync_mpris(false);
                Task::none()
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

        // Apple Music 60fps per-line focus bloom + spring scroll toward active lyric line
        let lyrics_visible = self.lyrics_fullscreen || self.page == Page::Lyrics;
        let manual_paused = self.manual_scroll_until.map(|t| now < t).unwrap_or(false);

        if lyrics_visible {
            if let Some(doc) = &self.active_lyrics {
                let pos_ms = self.clock.current_ms();
                let active_idx = doc.active_line_index(pos_ms);

                if self.lyrics_line_focus.len() != doc.lines.len() {
                    self.lyrics_line_focus.resize(doc.lines.len(), 0.0);
                }
                let ease = 1.0 - (-dt * 11.0).exp();
                for (idx, focus) in self.lyrics_line_focus.iter_mut().enumerate() {
                    let target = if active_idx == Some(idx) { 1.0 } else { 0.0 };
                    let diff = target - *focus;
                    if diff.abs() < 0.002 {
                        *focus = target;
                    } else {
                        *focus += diff * ease;
                    }
                }

                if !manual_paused {
                    if let Some(active_idx) = active_idx {
                        if self.last_auto_scroll_line != Some(active_idx) {
                            self.last_auto_scroll_line = Some(active_idx);
                            self.target_scroll_y = estimate_lyric_scroll_y(
                                doc,
                                active_idx,
                                self.settings.lyrics_romanization,
                                self.lyrics_viewport_h,
                                self.lyrics_content_h,
                                self.window_size.width,
                            );
                        }
                    }
                }
            }
        }

        let diff = self.target_scroll_y - self.current_scroll_y;
        if lyrics_visible && !manual_paused && diff.abs() > 0.6 {
            let spring = 1.0 - (-dt * 7.5).exp();
            self.current_scroll_y += diff * spring;
            self.programmatic_scroll_until = Some(now + Duration::from_millis(60));
            return operation::scroll_to(
                self.lyrics_scroll_id.clone(),
                operation::AbsoluteOffset {
                    x: None,
                    y: Some(self.current_scroll_y.max(0.0)),
                },
            );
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
                self.audio.send(AudioCommand::Stop);
                self.clock.set_playing(false);
                self.sync_mpris(false);
                Task::none()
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
}

fn shelf_thumb_url(item: &ShelfItem) -> Option<String> {
    match item {
        ShelfItem::Track(t) => t.thumbnail_url.clone(),
        ShelfItem::Album { thumbnail_url, .. }
        | ShelfItem::Playlist { thumbnail_url, .. }
        | ShelfItem::Artist { thumbnail_url, .. } => thumbnail_url.clone(),
    }
}

fn estimate_lyric_scroll_y(
    doc: &LyricsDocument,
    active_idx: usize,
    romanization: bool,
    viewport_h: f32,
    content_h: f32,
    window_width: f32,
) -> f32 {
    let pane_w = if window_width >= 880.0 {
        window_width * 0.56
    } else {
        window_width - 80.0
    };
    let chars_per_line = (pane_w / 16.5).clamp(22.0, 44.0);
    let mut y = 120.0f32;
    for (idx, line) in doc.lines.iter().enumerate() {
        let char_count = line.text.chars().count();
        let wrap_lines = ((char_count as f32 / chars_per_line).ceil()).max(1.0);
        let line_h = wrap_lines * 36.0
            + if romanization && line.romanized.is_some() {
                22.0
            } else {
                0.0
            }
            + 26.0;
        if idx == active_idx {
            let max_scroll = (content_h - viewport_h).max(0.0);
            let target = (y + line_h * 0.5) - viewport_h * 0.36;
            return target.clamp(0.0, max_scroll.max(target));
        }
        y += line_h;
    }
    0.0
}
