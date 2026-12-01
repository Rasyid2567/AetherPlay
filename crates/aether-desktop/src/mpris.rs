use std::sync::{Arc, RwLock};

use aether_core::{RepeatMode, Track};
use mpris_server::{
    zbus::fdo, LoopStatus, Metadata, PlaybackRate, PlaybackStatus, PlayerInterface, Property,
    RootInterface, Server, Signal, Time, TrackId, Volume,
};
use tokio::sync::mpsc;

/// Commands routed from D-Bus MPRIS2 clients (Waybar, playerctl, lockscreen) to `AetherApp`.
#[derive(Debug, Clone)]
pub enum MprisCommand {
    Raise,
    Quit,
    Play,
    Pause,
    PlayPause,
    Stop,
    Next,
    Previous,
    SeekRelativeSecs(f64),
    SetPositionSecs(f64),
    SetVolume(f64),
    SetShuffle(bool),
    SetRepeat(RepeatMode),
}

#[derive(Debug, Clone)]
pub struct MprisSnapshot {
    pub track: Option<Track>,
    pub art_uri: Option<String>,
    pub is_playing: bool,
    pub position_secs: f64,
    pub duration_secs: f64,
    pub volume: f64,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub can_next: bool,
    pub can_prev: bool,
}

impl Default for MprisSnapshot {
    fn default() -> Self {
        Self {
            track: None,
            art_uri: None,
            is_playing: false,
            position_secs: 0.0,
            duration_secs: 0.0,
            volume: 0.85,
            shuffle: false,
            repeat: RepeatMode::Off,
            can_next: false,
            can_prev: false,
        }
    }
}

struct MprisHandler {
    state: Arc<RwLock<MprisSnapshot>>,
    cmd_tx: mpsc::UnboundedSender<MprisCommand>,
}

impl RootInterface for MprisHandler {
    async fn raise(&self) -> fdo::Result<()> {
        let _ = self.cmd_tx.send(MprisCommand::Raise);
        Ok(())
    }

    async fn quit(&self) -> fdo::Result<()> {
        let _ = self.cmd_tx.send(MprisCommand::Quit);
        Ok(())
    }

    async fn can_quit(&self) -> fdo::Result<bool> {
        Ok(true)
    }

    async fn fullscreen(&self) -> fdo::Result<bool> {
        Ok(false)
    }

    async fn set_fullscreen(&self, _fullscreen: bool) -> mpris_server::zbus::Result<()> {
        Ok(())
    }

    async fn can_set_fullscreen(&self) -> fdo::Result<bool> {
        Ok(false)
    }

    async fn can_raise(&self) -> fdo::Result<bool> {
        Ok(true)
    }

    async fn has_track_list(&self) -> fdo::Result<bool> {
        Ok(false)
    }

    async fn identity(&self) -> fdo::Result<String> {
        Ok("AetherPlay".to_string())
    }

    async fn desktop_entry(&self) -> fdo::Result<String> {
        Ok("aetherplay".to_string())
    }

    async fn supported_uri_schemes(&self) -> fdo::Result<Vec<String>> {
        Ok(vec!["https".into(), "file".into()])
    }

    async fn supported_mime_types(&self) -> fdo::Result<Vec<String>> {
        Ok(vec![
            "audio/webm".into(),
            "audio/mp4".into(),
            "audio/mpeg".into(),
            "audio/flac".into(),
            "audio/ogg".into(),
        ])
    }
}

impl PlayerInterface for MprisHandler {
    async fn next(&self) -> fdo::Result<()> {
        let _ = self.cmd_tx.send(MprisCommand::Next);
        Ok(())
    }

    async fn previous(&self) -> fdo::Result<()> {
        let _ = self.cmd_tx.send(MprisCommand::Previous);
        Ok(())
    }

    async fn pause(&self) -> fdo::Result<()> {
        let _ = self.cmd_tx.send(MprisCommand::Pause);
        Ok(())
    }

    async fn play_pause(&self) -> fdo::Result<()> {
        let _ = self.cmd_tx.send(MprisCommand::PlayPause);
        Ok(())
    }

    async fn stop(&self) -> fdo::Result<()> {
        let _ = self.cmd_tx.send(MprisCommand::Stop);
        Ok(())
    }

    async fn play(&self) -> fdo::Result<()> {
        let _ = self.cmd_tx.send(MprisCommand::Play);
        Ok(())
    }

    async fn seek(&self, offset: Time) -> fdo::Result<()> {
        let secs = offset.as_micros() as f64 / 1_000_000.0;
        let _ = self.cmd_tx.send(MprisCommand::SeekRelativeSecs(secs));
        Ok(())
    }

    async fn set_position(&self, _track_id: TrackId, position: Time) -> fdo::Result<()> {
        let secs = (position.as_micros().max(0) as f64) / 1_000_000.0;
        let _ = self.cmd_tx.send(MprisCommand::SetPositionSecs(secs));
        Ok(())
    }

    async fn open_uri(&self, _uri: String) -> fdo::Result<()> {
        Ok(())
    }

    async fn playback_status(&self) -> fdo::Result<PlaybackStatus> {
        let guard = self.state.read().expect("mpris state poisoned");
        Ok(snapshot_status(&guard))
    }

    async fn loop_status(&self) -> fdo::Result<LoopStatus> {
        let guard = self.state.read().expect("mpris state poisoned");
        Ok(repeat_to_loop(guard.repeat))
    }

    async fn set_loop_status(&self, loop_status: LoopStatus) -> mpris_server::zbus::Result<()> {
        let repeat = match loop_status {
            LoopStatus::None => RepeatMode::Off,
            LoopStatus::Track => RepeatMode::One,
            LoopStatus::Playlist => RepeatMode::All,
        };
        let _ = self.cmd_tx.send(MprisCommand::SetRepeat(repeat));
        Ok(())
    }

    async fn rate(&self) -> fdo::Result<PlaybackRate> {
        Ok(1.0)
    }

    async fn set_rate(&self, _rate: PlaybackRate) -> mpris_server::zbus::Result<()> {
        Ok(())
    }

    async fn shuffle(&self) -> fdo::Result<bool> {
        let guard = self.state.read().expect("mpris state poisoned");
        Ok(guard.shuffle)
    }

    async fn set_shuffle(&self, shuffle: bool) -> mpris_server::zbus::Result<()> {
        let _ = self.cmd_tx.send(MprisCommand::SetShuffle(shuffle));
        Ok(())
    }

    async fn metadata(&self) -> fdo::Result<Metadata> {
        let guard = self.state.read().expect("mpris state poisoned");
        Ok(build_metadata(&guard))
    }

    async fn volume(&self) -> fdo::Result<Volume> {
        let guard = self.state.read().expect("mpris state poisoned");
        Ok(guard.volume)
    }

    async fn set_volume(&self, volume: Volume) -> mpris_server::zbus::Result<()> {
        let _ = self
            .cmd_tx
            .send(MprisCommand::SetVolume(volume.clamp(0.0, 1.0)));
        Ok(())
    }

    async fn position(&self) -> fdo::Result<Time> {
        let guard = self.state.read().expect("mpris state poisoned");
        Ok(Time::from_micros((guard.position_secs * 1_000_000.0) as i64))
    }

    async fn minimum_rate(&self) -> fdo::Result<PlaybackRate> {
        Ok(1.0)
    }

    async fn maximum_rate(&self) -> fdo::Result<PlaybackRate> {
        Ok(1.0)
    }

    async fn can_go_next(&self) -> fdo::Result<bool> {
        let guard = self.state.read().expect("mpris state poisoned");
        Ok(guard.can_next)
    }

    async fn can_go_previous(&self) -> fdo::Result<bool> {
        let guard = self.state.read().expect("mpris state poisoned");
        Ok(guard.can_prev)
    }

    async fn can_play(&self) -> fdo::Result<bool> {
        let guard = self.state.read().expect("mpris state poisoned");
        Ok(guard.track.is_some())
    }

    async fn can_pause(&self) -> fdo::Result<bool> {
        let guard = self.state.read().expect("mpris state poisoned");
        Ok(guard.track.is_some())
    }

    async fn can_seek(&self) -> fdo::Result<bool> {
        let guard = self.state.read().expect("mpris state poisoned");
        Ok(guard.track.is_some())
    }

    async fn can_control(&self) -> fdo::Result<bool> {
        Ok(true)
    }
}

fn snapshot_status(s: &MprisSnapshot) -> PlaybackStatus {
    if s.track.is_none() {
        PlaybackStatus::Stopped
    } else if s.is_playing {
        PlaybackStatus::Playing
    } else {
        PlaybackStatus::Paused
    }
}

fn repeat_to_loop(r: RepeatMode) -> LoopStatus {
    match r {
        RepeatMode::Off => LoopStatus::None,
        RepeatMode::All => LoopStatus::Playlist,
        RepeatMode::One => LoopStatus::Track,
    }
}

fn build_metadata(s: &MprisSnapshot) -> Metadata {
    let Some(track) = &s.track else {
        let mut empty = Metadata::new();
        empty.set_trackid(Some(TrackId::NO_TRACK));
        return empty;
    };

    let clean_id: String = track
        .video_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    let track_path = format!(
        "/io/aetherplay/track/{}",
        if clean_id.is_empty() {
            "current"
        } else {
            &clean_id
        }
    );
    let track_id = TrackId::try_from(track_path).unwrap_or(TrackId::NO_TRACK);

    let mut meta = Metadata::new();
    meta.set_trackid(Some(track_id));
    meta.set_title(Some(track.title.clone()));
    let artists: Vec<String> = if track.artists.is_empty() {
        vec!["Unknown Artist".to_string()]
    } else {
        track.artists.iter().map(|a| a.name.clone()).collect()
    };
    meta.set_artist(Some(artists));
    if let Some(album) = &track.album {
        meta.set_album(Some(album.title.clone()));
    }
    let dur_secs = if s.duration_secs > 0.0 {
        s.duration_secs
    } else {
        track.duration_secs.unwrap_or(0) as f64
    };
    if dur_secs > 0.0 {
        meta.set_length(Some(Time::from_micros((dur_secs * 1_000_000.0) as i64)));
    }
    if let Some(art) = s.art_uri.as_ref().or(track.thumbnail_url.as_ref()) {
        meta.set_art_url(Some(art.clone()));
    }
    meta
}

enum MprisUpdate {
    Sync(MprisSnapshot, bool),
    Seeked(f64),
}

/// Asynchronous controller maintaining `org.mpris.MediaPlayer2.AetherPlay` on the session D-Bus.
pub struct MprisController {
    state: Arc<RwLock<MprisSnapshot>>,
    update_tx: mpsc::UnboundedSender<MprisUpdate>,
}

impl MprisController {
    /// Spawns the MPRIS2 D-Bus server task and returns `(controller, command_rx)`.
    pub fn start() -> (Self, mpsc::UnboundedReceiver<MprisCommand>) {
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (update_tx, mut update_rx) = mpsc::unbounded_channel::<MprisUpdate>();
        let state = Arc::new(RwLock::new(MprisSnapshot::default()));
        let state_bg = Arc::clone(&state);

        tokio::spawn(async move {
            let handler = MprisHandler {
                state: Arc::clone(&state_bg),
                cmd_tx,
            };
            let server = match Server::new("AetherPlay", handler).await {
                Ok(srv) => {
                    tracing::info!("MPRIS2 registered: {}", srv.bus_name());
                    srv
                }
                Err(err) => {
                    tracing::warn!("Failed to start MPRIS2 server: {err}");
                    return;
                }
            };

            while let Some(msg) = update_rx.recv().await {
                match msg {
                    MprisUpdate::Sync(snap, metadata_dirty) => {
                        let status = snapshot_status(&snap);
                        let loop_status = repeat_to_loop(snap.repeat);
                        let shuffle = snap.shuffle;
                        let volume = snap.volume;
                        let can_next = snap.can_next;
                        let can_prev = snap.can_prev;
                        let has_track = snap.track.is_some();
                        let meta = if metadata_dirty {
                            Some(build_metadata(&snap))
                        } else {
                            None
                        };

                        let mut props = vec![
                            Property::PlaybackStatus(status),
                            Property::LoopStatus(loop_status),
                            Property::Shuffle(shuffle),
                            Property::Volume(volume),
                            Property::CanGoNext(can_next),
                            Property::CanGoPrevious(can_prev),
                            Property::CanPlay(has_track),
                            Property::CanPause(has_track),
                            Property::CanSeek(has_track),
                        ];
                        if let Some(m) = meta {
                            props.push(Property::Metadata(m));
                        }
                        let _ = server.properties_changed(props).await;
                    }
                    MprisUpdate::Seeked(pos_secs) => {
                        let pos = Time::from_micros((pos_secs * 1_000_000.0) as i64);
                        let _ = server.emit(Signal::Seeked { position: pos }).await;
                    }
                }
            }
        });

        (Self { state, update_tx }, cmd_rx)
    }

    pub fn update_position_silent(&self, pos_secs: f64) {
        if let Ok(mut guard) = self.state.write() {
            guard.position_secs = pos_secs;
        }
    }

    pub fn sync_state(&self, snapshot: MprisSnapshot, metadata_dirty: bool) {
        if let Ok(mut guard) = self.state.write() {
            *guard = snapshot.clone();
        }
        let _ = self.update_tx.send(MprisUpdate::Sync(snapshot, metadata_dirty));
    }

    pub fn emit_seeked(&self, pos_secs: f64) {
        if let Ok(mut guard) = self.state.write() {
            guard.position_secs = pos_secs;
        }
        let _ = self.update_tx.send(MprisUpdate::Seeked(pos_secs));
    }
}
