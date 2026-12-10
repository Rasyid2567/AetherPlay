use std::path::PathBuf;
use std::process::Stdio;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use serde::Deserialize;
use tokio::process::Command;

use crate::sync::AudioSyncSource;

/// Single recognized word with millisecond timestamps from local `faster-whisper`.
#[derive(Debug, Clone, PartialEq)]
pub struct WhisperWord {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    pub prob: f32,
}

#[derive(Debug, Deserialize)]
struct RawWhisperWord {
    s: u64,
    e: u64,
    w: String,
    #[serde(default)]
    p: f32,
}

struct TempFileGuard(PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

const WHISPER_WORKER_PY: &str = r#"import json, sys
from faster_whisper import WhisperModel

wav_path = sys.argv[1]
model = None
for name, local_only in [("base", True), ("tiny", True), ("base", False)]:
    try:
        model = WhisperModel(name, device="cpu", compute_type="int8", cpu_threads=4, local_files_only=local_only)
        break
    except Exception:
        model = None

if model is None:
    raise RuntimeError("No faster-whisper model could be loaded")

segments, _info = model.transcribe(
    wav_path,
    beam_size=1,
    word_timestamps=True,
    vad_filter=False,
    condition_on_previous_text=False,
)
out = []
for seg in segments:
    if seg.words:
        for w in seg.words:
            txt = (w.word or "").strip()
            if txt:
                out.append({
                    "s": max(0, int(round(w.start * 1000.0))),
                    "e": max(0, int(round(w.end * 1000.0))),
                    "w": txt,
                    "p": round(float(getattr(w, "probability", 0.0)), 3),
                })
print(json.dumps(out, separators=(",", ":")))
"#;

/// Decodes `source` to a temporary 16 kHz mono WAV via `ffmpeg` and transcribes word timestamps
/// out-of-process using local `faster-whisper` (INT8 CPU).
pub async fn transcribe_audio_with_whisper(
    source: &AudioSyncSource,
    max_secs: u32,
) -> Result<Vec<WhisperWord>> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let wav_path = std::env::temp_dir().join(format!(
        "aether_whisper_{}_{}.wav",
        std::process::id(),
        nanos
    ));
    let _guard = TempFileGuard(wav_path.clone());
    let dur_str = max_secs.max(15).to_string();

    let mut ff = Command::new("ffmpeg");
    ff.kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .args(["-nostdin", "-y", "-v", "error"]);

    match source {
        AudioSyncSource::LocalFile(path) => {
            ff.args(["-t", dur_str.as_str(), "-i"]).arg(path);
        }
        AudioSyncSource::RemoteUrl { url, user_agent } => {
            ff.args([
                "-user_agent",
                user_agent,
                "-reconnect",
                "1",
                "-reconnect_streamed",
                "1",
                "-t",
                dur_str.as_str(),
                "-i",
                url,
            ]);
        }
    }

    ff.args(["-vn", "-sn", "-dn", "-ar", "16000", "-ac", "1"])
        .arg(&wav_path);

    let ff_out = tokio::time::timeout(Duration::from_secs(20), ff.output())
        .await
        .context("ffmpeg audio decode timed out")?
        .context("failed to spawn ffmpeg for Whisper decode")?;
    if !ff_out.status.success() {
        let err = String::from_utf8_lossy(&ff_out.stderr);
        bail!("ffmpeg failed: {}", err.trim());
    }

    let wav_arg = wav_path.to_string_lossy().into_owned();
    let timeout_secs = if max_secs > 120 { 180 } else { 90 };
    let py_out = run_whisper_worker(&wav_arg, timeout_secs).await?;
    parse_whisper_stdout(&py_out)
}

async fn run_whisper_worker(wav_arg: &str, timeout_secs: u64) -> Result<Vec<u8>> {
    // 1. Prefer offline cached uv environment (fast startup, no network required).
    let offline_attempt = Command::new("uv")
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .args([
            "run",
            "--offline",
            "--python",
            "3.11",
            "--with",
            "faster-whisper",
            "python",
            "-c",
            WHISPER_WORKER_PY,
            wav_arg,
        ])
        .output();

    if let Ok(res) = tokio::time::timeout(Duration::from_secs(timeout_secs), offline_attempt).await
    {
        match res {
            Ok(out) if out.status.success() => return Ok(out.stdout),
            Ok(out) => {
                tracing::debug!(
                    "uv --offline whisper attempt failed ({}): {}",
                    out.status,
                    String::from_utf8_lossy(&out.stderr).trim()
                );
            }
            Err(e) => {
                tracing::debug!("uv spawn failed ({e}), trying python3 fallback");
                return run_python_direct(wav_arg, timeout_secs).await;
            }
        }
    }

    // 2. Retry uv without --offline in case environment cache was not yet warmed.
    let online_attempt = Command::new("uv")
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .args([
            "run",
            "--python",
            "3.11",
            "--with",
            "faster-whisper",
            "python",
            "-c",
            WHISPER_WORKER_PY,
            wav_arg,
        ])
        .output();

    if let Ok(Ok(out)) =
        tokio::time::timeout(Duration::from_secs(timeout_secs), online_attempt).await
    {
        if out.status.success() {
            return Ok(out.stdout);
        }
    }

    // 3. Final fallback to system python3 if faster-whisper is installed globally.
    run_python_direct(wav_arg, timeout_secs).await
}

async fn run_python_direct(wav_arg: &str, timeout_secs: u64) -> Result<Vec<u8>> {
    let out = tokio::time::timeout(
        Duration::from_secs(timeout_secs),
        Command::new("python3")
            .kill_on_drop(true)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .args(["-c", WHISPER_WORKER_PY, wav_arg])
            .output(),
    )
    .await
    .context("Whisper worker timed out")?
    .context("neither uv nor python3 could run Whisper worker")?;

    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        bail!("Whisper worker failed: {}", err.trim());
    }
    Ok(out.stdout)
}

fn parse_whisper_stdout(stdout: &[u8]) -> Result<Vec<WhisperWord>> {
    let text = String::from_utf8_lossy(stdout);
    let json_line = text
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| l.starts_with('['))
        .context("Whisper worker produced no JSON word array")?;
    let raw: Vec<RawWhisperWord> =
        serde_json::from_str(json_line).context("invalid Whisper JSON output")?;
    Ok(raw
        .into_iter()
        .map(|r| WhisperWord {
            start_ms: r.s,
            end_ms: r.e.max(r.s),
            text: r.w,
            prob: r.p,
        })
        .collect())
}
