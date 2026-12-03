use std::collections::VecDeque;
use std::ffi::CStr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use anyhow::Result;
use tokio::sync::mpsc;

use crate::mpv_ffi::{
    MpvEventEndFile, MpvEventProperty, MpvInstance, MpvWakeupHandle, MPV_END_FILE_REASON_EOF,
    MPV_END_FILE_REASON_ERROR, MPV_END_FILE_REASON_STOP, MPV_EVENT_END_FILE,
    MPV_EVENT_FILE_LOADED, MPV_EVENT_PROPERTY_CHANGE, MPV_EVENT_SHUTDOWN, MPV_FORMAT_DOUBLE,
    MPV_FORMAT_FLAG,
};

/// Commands accepted by the dedicated `libmpv` audio thread.
#[derive(Debug, Clone)]
pub enum AudioCommand {
    PlayUrl {
        url: String,
        user_agent: String,
        video_id: String,
    },
    PlayFile {
        path: PathBuf,
        video_id: String,
    },
    AppendGaplessUrl {
        url: String,
        user_agent: String,
        video_id: String,
    },
    AppendGaplessFile {
        path: PathBuf,
        video_id: String,
    },
    Pause,
    Resume,
    TogglePause,
    SeekAbsolute(f64),
    SeekRelative(f64),
    SetVolume(f64),
    SetMute(bool),
    Stop,
    Shutdown,
}

/// Events emitted from `libmpv` back to the UI / MPRIS controller.
#[derive(Debug, Clone)]
pub enum AudioEvent {
    Position(f64),
    Duration(f64),
    Paused(bool),
    Buffering(bool),
    FileLoaded,
    TrackEnded { eof: bool },
    Error(String),
}

/// Smooth 60fps interpolated playback clock between mpv `time-pos` ticks.
#[derive(Debug, Clone)]
pub struct PlaybackClock {
    pub last_reported_secs: f64,
    pub duration_secs: f64,
    pub is_playing: bool,
    pub is_buffering: bool,
    rate_scale: f64,
    last_sync: Instant,
}

impl Default for PlaybackClock {
    fn default() -> Self {
        Self {
            last_reported_secs: 0.0,
            duration_secs: 0.0,
            is_playing: false,
            is_buffering: false,
            rate_scale: 1.0,
            last_sync: Instant::now(),
        }
    }
}

impl PlaybackClock {
    pub fn reset(&mut self, duration_secs: f64) {
        self.last_reported_secs = 0.0;
        self.duration_secs = duration_secs.max(0.0);
        self.is_playing = false;
        self.is_buffering = false;
        self.rate_scale = 1.0;
        self.last_sync = Instant::now();
    }

    pub fn update_position(&mut self, pos_secs: f64) {
        self.last_reported_secs = pos_secs.max(0.0);
        self.rate_scale = 1.0;
        self.last_sync = Instant::now();
    }

    /// Reconciles `mpv` `time-pos` updates with a monotonic phase-locked rate scale.
    pub fn sync_from_audio(&mut self, pos_secs: f64) {
        let clamped = pos_secs.max(0.0);
        if !self.is_playing || self.is_buffering {
            self.update_position(clamped);
            return;
        }
        let predicted = self.current_secs();
        let drift = clamped - predicted;
        if drift.abs() > 0.35 {
            self.update_position(clamped);
        } else {
            self.last_reported_secs = predicted;
            self.last_sync = Instant::now();
            self.rate_scale = if drift.abs() < 0.015 {
                1.0
            } else {
                (1.0 + drift * 1.4).clamp(0.82, 1.22)
            };
        }
    }

    pub fn set_playing(&mut self, playing: bool) {
        if self.is_playing && !playing {
            self.last_reported_secs = self.current_secs();
        }
        self.is_playing = playing;
        self.rate_scale = 1.0;
        self.last_sync = Instant::now();
    }

    pub fn set_buffering(&mut self, buffering: bool) {
        if self.is_playing && !self.is_buffering && buffering {
            self.last_reported_secs = self.current_secs();
        }
        self.is_buffering = buffering;
        self.rate_scale = 1.0;
        self.last_sync = Instant::now();
    }

    /// Returns interpolated playback position in seconds.
    pub fn current_secs(&self) -> f64 {
        let pos = if self.is_playing && !self.is_buffering {
            self.last_reported_secs + self.last_sync.elapsed().as_secs_f64() * self.rate_scale
        } else {
            self.last_reported_secs
        };
        if self.duration_secs > 0.0 {
            pos.clamp(0.0, self.duration_secs)
        } else {
            pos.max(0.0)
        }
    }

    pub fn current_ms(&self) -> u64 {
        (self.current_secs() * 1000.0).round().max(0.0) as u64
    }
}

/// Controller for the single background `libmpv` thread.
pub struct AudioEngine {
    queue: Arc<Mutex<VecDeque<AudioCommand>>>,
    wakeup: MpvWakeupHandle,
    thread: Option<JoinHandle<()>>,
}

impl AudioEngine {
    /// Initializes `libmpv` on its dedicated thread and returns `(AudioEngine, event_rx)`.
    pub fn start(initial_volume: f64) -> Result<(Self, mpsc::UnboundedReceiver<AudioEvent>)> {
        let (event_tx, event_rx) = mpsc::unbounded_channel();
        let queue = Arc::new(Mutex::new(VecDeque::new()));
        let queue_bg = Arc::clone(&queue);

        let (init_tx, init_rx) = std::sync::mpsc::channel::<Result<MpvWakeupHandle>>();

        let thread = thread::Builder::new()
            .name("aether-mpv".to_string())
            .spawn(move || {
                let mpv = match build_mpv(initial_volume) {
                    Ok(m) => {
                        let _ = init_tx.send(Ok(m.wakeup_handle()));
                        m
                    }
                    Err(err) => {
                        let _ = init_tx.send(Err(err));
                        return;
                    }
                };

                run_mpv_loop(mpv, queue_bg, event_tx);
            })?;

        let wakeup = init_rx
            .recv()
            .map_err(|_| anyhow::anyhow!("mpv thread died during initialization"))??;

        Ok((
            Self {
                queue,
                wakeup,
                thread: Some(thread),
            },
            event_rx,
        ))
    }

    /// Sends an audio command with immediate `mpv_wakeup`.
    pub fn send(&self, cmd: AudioCommand) {
        if let Ok(mut q) = self.queue.lock() {
            q.push_back(cmd);
        }
        self.wakeup.wakeup();
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        self.send(AudioCommand::Shutdown);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

fn build_mpv(initial_volume: f64) -> Result<MpvInstance> {
    let mpv = MpvInstance::create()?;
    for (k, v) in [
        ("video", "no"),
        ("vid", "no"),
        ("vo", "null"),
        ("audio-display", "no"),
        ("terminal", "no"),
        ("config", "no"),
        ("load-scripts", "no"),
        ("osc", "no"),
        ("osd-level", "0"),
        ("input-default-bindings", "no"),
        ("input-vo-keyboard", "no"),
        ("ytdl", "no"),
        ("idle", "yes"),
        ("gapless-audio", "yes"),
        ("prefetch-playlist", "yes"),
        ("force-seekable", "yes"),
        ("cache", "yes"),
        ("demuxer-max-bytes", "4MiB"),
        ("demuxer-max-back-bytes", "1MiB"),
        ("stream-lavf-o", "reconnect=1,reconnect_streamed=1,reconnect_delay_max=5"),
        ("audio-client-name", "AetherPlay"),
    ] {
        mpv.set_option_string(k, v)?;
    }

    mpv.initialize()?;
    let vol_pct = (initial_volume.clamp(0.0, 1.0) * 100.0).round();
    let _ = mpv.set_property_double("volume", vol_pct);

    mpv.observe_property(1, "time-pos", MPV_FORMAT_DOUBLE)?;
    mpv.observe_property(2, "duration", MPV_FORMAT_DOUBLE)?;
    mpv.observe_property(3, "pause", MPV_FORMAT_FLAG)?;
    mpv.observe_property(4, "paused-for-cache", MPV_FORMAT_FLAG)?;
    Ok(mpv)
}

fn run_mpv_loop(
    mpv: MpvInstance,
    queue: Arc<Mutex<VecDeque<AudioCommand>>>,
    event_tx: mpsc::UnboundedSender<AudioEvent>,
) {
    loop {
        // Drain pending commands first.
        loop {
            let next_cmd = queue.lock().ok().and_then(|mut q| q.pop_front());
            let Some(cmd) = next_cmd else { break };
            if matches!(cmd, AudioCommand::Shutdown) {
                let _ = mpv.command(&["quit"]);
                return;
            }
            if let Err(err) = handle_command(&mpv, cmd) {
                tracing::warn!("mpv command error: {err}");
                let _ = event_tx.send(AudioEvent::Error(err.to_string()));
            }
        }

        // Wait up to 60 seconds or until mpv event / mpv_wakeup arrives.
        let ev = mpv.wait_event(60.0);
        match ev.event_id {
            MPV_EVENT_SHUTDOWN => break,
            MPV_EVENT_FILE_LOADED => {
                let _ = event_tx.send(AudioEvent::FileLoaded);
            }
            MPV_EVENT_END_FILE => {
                if !ev.data.is_null() {
                    let end = unsafe { &*(ev.data as *const MpvEventEndFile) };
                    match end.reason {
                        MPV_END_FILE_REASON_EOF => {
                            let _ = event_tx.send(AudioEvent::TrackEnded { eof: true });
                        }
                        MPV_END_FILE_REASON_ERROR => {
                            let _ = event_tx.send(AudioEvent::Error(format!(
                                "Playback stream error (code {})",
                                end.error
                            )));
                            let _ = event_tx.send(AudioEvent::TrackEnded { eof: false });
                        }
                        MPV_END_FILE_REASON_STOP => {
                            let _ = event_tx.send(AudioEvent::TrackEnded { eof: false });
                        }
                        _ => {}
                    }
                }
            }
            MPV_EVENT_PROPERTY_CHANGE => {
                if !ev.data.is_null() {
                    let prop = unsafe { &*(ev.data as *const MpvEventProperty) };
                    if !prop.name.is_null() && !prop.data.is_null() {
                        let name = unsafe { CStr::from_ptr(prop.name) }.to_string_lossy();
                        match (name.as_ref(), prop.format) {
                            ("time-pos", MPV_FORMAT_DOUBLE) => {
                                let pos = unsafe { *(prop.data as *const f64) };
                                let _ = event_tx.send(AudioEvent::Position(pos));
                            }
                            ("duration", MPV_FORMAT_DOUBLE) => {
                                let dur = unsafe { *(prop.data as *const f64) };
                                let _ = event_tx.send(AudioEvent::Duration(dur));
                            }
                            ("pause", MPV_FORMAT_FLAG) => {
                                let flag = unsafe { *(prop.data as *const std::os::raw::c_int) };
                                let _ = event_tx.send(AudioEvent::Paused(flag != 0));
                            }
                            ("paused-for-cache", MPV_FORMAT_FLAG) => {
                                let flag = unsafe { *(prop.data as *const std::os::raw::c_int) };
                                let _ = event_tx.send(AudioEvent::Buffering(flag != 0));
                            }
                            _ => {}
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn handle_command(mpv: &MpvInstance, cmd: AudioCommand) -> Result<()> {
    match cmd {
        AudioCommand::PlayUrl {
            url,
            user_agent,
            video_id: _,
        } => {
            let _ = mpv.set_property_string("user-agent", &user_agent);
            let _ = mpv.set_property_flag("pause", false);
            mpv.command(&["loadfile", &url, "replace"])?;
        }
        AudioCommand::PlayFile { path, video_id: _ } => {
            let _ = mpv.set_property_flag("pause", false);
            let p = path.to_string_lossy();
            mpv.command(&["loadfile", &p, "replace"])?;
        }
        AudioCommand::AppendGaplessUrl {
            url,
            user_agent,
            video_id: _,
        } => {
            let _ = mpv.set_property_string("user-agent", &user_agent);
            mpv.command(&["loadfile", &url, "append"])?;
        }
        AudioCommand::AppendGaplessFile { path, video_id: _ } => {
            let p = path.to_string_lossy();
            mpv.command(&["loadfile", &p, "append"])?;
        }
        AudioCommand::Pause => {
            mpv.set_property_flag("pause", true)?;
        }
        AudioCommand::Resume => {
            mpv.set_property_flag("pause", false)?;
        }
        AudioCommand::TogglePause => {
            let paused = mpv.get_property_flag("pause").unwrap_or(false);
            mpv.set_property_flag("pause", !paused)?;
        }
        AudioCommand::SeekAbsolute(secs) => {
            let val = format!("{:.3}", secs.max(0.0));
            mpv.command(&["seek", &val, "absolute"])?;
        }
        AudioCommand::SeekRelative(delta) => {
            let val = format!("{delta:.3}");
            mpv.command(&["seek", &val, "relative"])?;
        }
        AudioCommand::SetVolume(vol) => {
            mpv.set_property_double("volume", (vol.clamp(0.0, 1.0)) * 100.0)?;
        }
        AudioCommand::SetMute(muted) => {
            mpv.set_property_flag("mute", muted)?;
        }
        AudioCommand::Stop => {
            mpv.command(&["stop"])?;
        }
        AudioCommand::Shutdown => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playback_clock_monotonic_pll_converges_without_backward_jump() {
        let mut clock = PlaybackClock::default();
        clock.reset(200.0);
        clock.set_playing(true);
        clock.update_position(10.0);

        // Positive drift (audio ahead of predicted clock): speeds rate_scale slightly up smoothly.
        clock.sync_from_audio(10.18);
        assert!(clock.rate_scale > 1.0 && clock.rate_scale <= 1.22);
        let after_ahead = clock.current_secs();
        assert!(after_ahead >= 10.0);

        // Small negative drift (clock slightly ahead of audio): slows rate_scale without stepping backwards.
        let before = clock.current_secs();
        clock.sync_from_audio((before - 0.15).max(0.0));
        assert!(clock.rate_scale < 1.0 && clock.rate_scale >= 0.82);
        assert!(clock.current_secs() >= before);

        // Near-zero drift locks rate_scale back to 1.0.
        let cur = clock.current_secs();
        clock.sync_from_audio(cur + 0.005);
        assert!((clock.rate_scale - 1.0).abs() < 1e-9);

        // Large seek/stall (> 0.35s) hard-snaps immediately and resets rate_scale.
        clock.sync_from_audio(50.0);
        assert!((clock.current_secs() - 50.0).abs() < 0.1);
        assert!((clock.rate_scale - 1.0).abs() < 1e-9);
    }
}
