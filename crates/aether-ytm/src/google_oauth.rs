use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aether_core::YtmOAuthSession;
use anyhow::{bail, Context, Result};
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::auth::{
    encode_form_params, generate_pkce_pair, percent_decode, percent_encode, random_url_token,
};

pub const GOOGLE_OAUTH_SCOPE: &str = "https://www.googleapis.com/auth/youtube";
pub const GOOGLE_DEVICE_CODE_URL: &str = "https://www.youtube.com/o/oauth2/device/code";
pub const GOOGLE_DEVICE_CODE_FALLBACK_URL: &str = "https://oauth2.googleapis.com/device/code";
pub const GOOGLE_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
pub const GOOGLE_AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
pub const GOOGLE_REDIRECT_URI: &str = "http://127.0.0.1/callback";

const OAUTH_USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:88.0) Gecko/20100101 Firefox/88.0 Cobalt/Version";

/// Supported Google OAuth 2.0 flows for YouTube Music sign-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GoogleOAuthFlow {
    /// Desktop App OAuth2 Loopback (`http://127.0.0.1:<port>/callback`) with PKCE S256 (1-click direct browser sign-in).
    #[default]
    DesktopLoopback,
    /// TVs & Limited Input devices (`https://www.google.com/device`).
    DeviceTv,
}

impl GoogleOAuthFlow {
    pub fn label(&self) -> &'static str {
        match self {
            Self::DeviceTv => "Device Code (TV Client)",
            Self::DesktopLoopback => "Browser Loopback (Desktop)",
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::DeviceTv => "device",
            Self::DesktopLoopback => "desktop",
        }
    }
}

/// Device code challenge returned by Google's OAuth device endpoint.
#[derive(Debug, Clone)]
pub struct GoogleDeviceCode {
    pub device_code: String,
    pub user_code: String,
    pub verification_url: String,
    pub expires_in: u64,
    pub interval: u64,
}

/// Extracted `client_id` & `client_secret` from pasted Google Cloud Console JSON.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedGoogleClient {
    pub client_id: String,
    pub client_secret: String,
    pub detected_flow: Option<GoogleOAuthFlow>,
}

/// Parses Google Cloud Console OAuth `client_secret_*.json` (supports `installed`, `tv`, `web`, or flat JSON).
pub fn parse_google_client_json(raw: &str) -> Option<ParsedGoogleClient> {
    let trimmed = raw.trim();
    if !trimmed.starts_with('{') {
        return None;
    }
    let val: Value = serde_json::from_str(trimmed).ok()?;
    let obj = val.as_object()?;

    let (inner, detected_flow) = if let Some(tv) = obj.get("tv").and_then(Value::as_object) {
        (tv, Some(GoogleOAuthFlow::DeviceTv))
    } else if let Some(inst) = obj.get("installed").and_then(Value::as_object) {
        (inst, Some(GoogleOAuthFlow::DesktopLoopback))
    } else if let Some(web) = obj.get("web").and_then(Value::as_object) {
        (web, Some(GoogleOAuthFlow::DesktopLoopback))
    } else {
        (obj, None)
    };

    let client_id = inner.get("client_id")?.as_str()?.trim().to_string();
    let client_secret = inner
        .get("client_secret")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if client_id.is_empty() {
        return None;
    }

    Some(ParsedGoogleClient {
        client_id,
        client_secret,
        detected_flow,
    })
}

/// Builds the Google OAuth 2.0 Authorization Code URL with PKCE S256 for Desktop Loopback login.
pub fn build_google_desktop_auth_url(
    client_id: &str,
    redirect_uri: &str,
    challenge: &str,
    state: &str,
) -> String {
    format!(
        "{}?client_id={}&redirect_uri={}&response_type=code&scope={}&code_challenge={}&code_challenge_method=S256&access_type=offline&prompt=consent&state={}",
        GOOGLE_AUTH_URL,
        percent_encode(client_id.trim()),
        percent_encode(redirect_uri),
        percent_encode(GOOGLE_OAUTH_SCOPE),
        percent_encode(challenge),
        percent_encode(state),
    )
}

/// Searches `$XDG_DOWNLOAD_DIR` / `$HOME/Downloads` for Google Cloud `client_secret*.json` (newest first).
pub fn find_downloaded_google_client_json() -> Option<(PathBuf, ParsedGoogleClient)> {
    let mut dirs = Vec::new();
    if let Ok(xdg) = std::env::var("XDG_DOWNLOAD_DIR") {
        if !xdg.trim().is_empty() {
            dirs.push(PathBuf::from(xdg));
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        dirs.push(PathBuf::from(home).join("Downloads"));
    }

    let mut candidates: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let fname = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if fname.starts_with("client_secret") && fname.ends_with(".json") {
                let mtime = entry
                    .metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(SystemTime::UNIX_EPOCH);
                candidates.push((mtime, path));
            }
        }
    }

    candidates.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, path) in candidates {
        if let Ok(raw) = std::fs::read_to_string(&path) {
            if let Some(parsed) = parse_google_client_json(&raw) {
                return Some((path, parsed));
            }
        }
    }
    None
}

/// Opens a URL in the user's default Linux browser without blocking.
pub fn open_url_in_browser(url: &str) {
    let _ = std::process::Command::new("xdg-open")
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

/// Step 1 of Google Device Code OAuth2: requests `device_code` + `user_code`.
pub async fn request_google_device_code(
    http: &reqwest::Client,
    client_id: &str,
) -> Result<GoogleDeviceCode> {
    let cid = client_id.trim();
    if cid.is_empty() {
        bail!("Enter your Google OAuth Client ID first.");
    }

    let body = encode_form_params(&[("client_id", cid), ("scope", GOOGLE_OAUTH_SCOPE)]);

    let mut resp = http
        .post(GOOGLE_DEVICE_CODE_URL)
        .header("User-Agent", OAUTH_USER_AGENT)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(body.clone())
        .send()
        .await;

    if matches!(&resp, Ok(r) if r.status().as_u16() == 404) || resp.is_err() {
        resp = http
            .post(GOOGLE_DEVICE_CODE_FALLBACK_URL)
            .header("User-Agent", OAUTH_USER_AGENT)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(body)
            .send()
            .await;
    }

    let resp = resp.context("Failed reaching Google OAuth device code endpoint")?;
    let status = resp.status();
    let val: Value = resp
        .json()
        .await
        .context("Invalid JSON from Google device code endpoint")?;

    if !status.is_success() {
        let msg = val
            .get("error_description")
            .or_else(|| val.get("error"))
            .and_then(Value::as_str)
            .unwrap_or("Device authorization request failed");
        bail!(
            "Google OAuth error ({status}): {msg}. Ensure your Client ID type is 'TVs and Limited Input devices'."
        );
    }

    let device_code = val
        .get("device_code")
        .and_then(Value::as_str)
        .context("Missing device_code")?
        .to_string();
    let user_code = val
        .get("user_code")
        .and_then(Value::as_str)
        .context("Missing user_code")?
        .to_string();
    let verification_url = val
        .get("verification_url")
        .or_else(|| val.get("verification_uri"))
        .and_then(Value::as_str)
        .unwrap_or("https://www.google.com/device")
        .to_string();
    let expires_in = val.get("expires_in").and_then(Value::as_u64).unwrap_or(1800);
    let interval = val
        .get("interval")
        .and_then(Value::as_u64)
        .unwrap_or(5)
        .max(2);

    Ok(GoogleDeviceCode {
        device_code,
        user_code,
        verification_url,
        expires_in,
        interval,
    })
}

/// Step 2 of Google Device Code OAuth2: polls Google token endpoint until user authorizes or cancels.
pub async fn poll_google_device_token(
    http: &reqwest::Client,
    client_id: &str,
    client_secret: &str,
    device: &GoogleDeviceCode,
    cancel: Arc<AtomicBool>,
) -> Result<YtmOAuthSession> {
    let cid = client_id.trim();
    let csec = client_secret.trim();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(device.expires_in.min(600));
    let mut interval_secs = device.interval.max(2);

    loop {
        // Sleep in short slices so UI cancellation stops polling immediately.
        let wait_until = tokio::time::Instant::now() + Duration::from_secs(interval_secs);
        while tokio::time::Instant::now() < wait_until {
            if cancel.load(Ordering::Relaxed) {
                bail!("Google OAuth cancelled.");
            }
            if tokio::time::Instant::now() >= deadline {
                bail!("Device code expired before browser authorization completed.");
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }

        let body = encode_form_params(&[
            ("client_id", cid),
            ("client_secret", csec),
            ("code", device.device_code.as_str()),
            ("grant_type", "http://oauth.net/grant_type/device/1.0"),
        ]);

        let resp = http
            .post(GOOGLE_TOKEN_URL)
            .header("User-Agent", OAUTH_USER_AGENT)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(body)
            .send()
            .await
            .context("Failed polling Google OAuth token endpoint")?;

        let status = resp.status();
        let val: Value = resp
            .json()
            .await
            .context("Invalid JSON from Google OAuth token endpoint")?;

        if status.is_success() {
            return parse_token_session(cid, csec, &val, None, "device");
        }

        let err = val.get("error").and_then(Value::as_str).unwrap_or("");
        match err {
            "authorization_pending" => continue,
            "slow_down" => {
                interval_secs += 5;
                continue;
            }
            "access_denied" => bail!("Google authorization was denied in browser."),
            "expired_token" => bail!("Device code expired; please try again."),
            _ => {
                let desc = val
                    .get("error_description")
                    .and_then(Value::as_str)
                    .unwrap_or("OAuth token request failed");
                bail!("Google OAuth failed ({err}): {desc}");
            }
        }
    }
}

/// Runs Desktop App Browser Loopback OAuth 2.0 + PKCE on an ephemeral `127.0.0.1:<port>/callback` URI.
pub async fn start_google_desktop_pkce_login(
    http: &reqwest::Client,
    client_id: &str,
    client_secret: &str,
    cancel: Arc<AtomicBool>,
) -> Result<YtmOAuthSession> {
    let cid = client_id.trim();
    let csec = client_secret.trim();
    if cid.is_empty() {
        bail!("Enter your Google OAuth Client ID first.");
    }

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .context("Failed to bind ephemeral loopback OAuth listener on 127.0.0.1")?;
    let port = listener.local_addr()?.port();
    let redirect_uri = format!("http://127.0.0.1:{port}/callback");

    let (verifier, challenge) = generate_pkce_pair();
    let state = random_url_token(24);
    let auth_url = build_google_desktop_auth_url(cid, &redirect_uri, &challenge, &state);
    open_url_in_browser(&auth_url);

    let (code, got_state) = accept_google_callback(listener, cancel).await?;
    if got_state.as_deref() != Some(state.as_str()) {
        bail!("Google OAuth state mismatch — login aborted for security.");
    }

    let mut pairs = vec![
        ("grant_type", "authorization_code"),
        ("code", code.as_str()),
        ("redirect_uri", redirect_uri.as_str()),
        ("client_id", cid),
        ("code_verifier", verifier.as_str()),
    ];
    if !csec.is_empty() {
        pairs.push(("client_secret", csec));
    }

    let resp = http
        .post(GOOGLE_TOKEN_URL)
        .header("User-Agent", OAUTH_USER_AGENT)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(encode_form_params(&pairs))
        .send()
        .await
        .context("Google token exchange failed")?;

    let status = resp.status();
    let val: Value = resp.json().await?;
    if !status.is_success() {
        let msg = val
            .get("error_description")
            .or_else(|| val.get("error"))
            .and_then(Value::as_str)
            .unwrap_or("Token exchange failed");
        bail!("Google OAuth failed ({status}): {msg}");
    }

    parse_token_session(cid, csec, &val, None, "desktop")
}

/// Refreshes an expired or near-expiry Google OAuth 2.0 `access_token`.
pub async fn refresh_google_oauth_token(
    http: &reqwest::Client,
    oauth: &YtmOAuthSession,
) -> Result<YtmOAuthSession> {
    let refresh = oauth
        .refresh_token
        .as_deref()
        .context("Google OAuth session has no refresh_token")?;

    let mut pairs = vec![
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh),
        ("client_id", oauth.client_id.as_str()),
    ];
    if !oauth.client_secret.is_empty() {
        pairs.push(("client_secret", oauth.client_secret.as_str()));
    }

    let resp = http
        .post(GOOGLE_TOKEN_URL)
        .header("User-Agent", OAUTH_USER_AGENT)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(encode_form_params(&pairs))
        .send()
        .await
        .context("Failed refreshing Google OAuth access token")?;

    let status = resp.status();
    let val: Value = resp.json().await?;
    if !status.is_success() {
        let msg = val
            .get("error_description")
            .or_else(|| val.get("error"))
            .and_then(Value::as_str)
            .unwrap_or("Token refresh failed");
        bail!("Google OAuth refresh failed ({status}): {msg}");
    }

    parse_token_session(
        &oauth.client_id,
        &oauth.client_secret,
        &val,
        oauth.refresh_token.as_deref(),
        &oauth.flow,
    )
}

async fn accept_google_callback(
    listener: TcpListener,
    cancel: Arc<AtomicBool>,
) -> Result<(String, Option<String>)> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(180);
    let mut socket = loop {
        if cancel.load(Ordering::Relaxed) {
            bail!("Google OAuth cancelled.");
        }
        if tokio::time::Instant::now() >= deadline {
            bail!("Timed out waiting for Google OAuth browser callback (180s).");
        }
        tokio::select! {
            accepted = listener.accept() => {
                let (stream, _) = accepted?;
                break stream;
            }
            _ = tokio::time::sleep(Duration::from_millis(250)) => {}
        }
    };

    let mut buf = [0u8; 4096];
    let n = socket.read(&mut buf).await?;
    let req_str = String::from_utf8_lossy(&buf[..n]);
    let first_line = req_str.lines().next().unwrap_or("");
    let path_query = first_line.split_whitespace().nth(1).unwrap_or("/");
    let query = path_query.split_once('?').map(|x| x.1).unwrap_or("");

    let mut code: Option<String> = None;
    let mut state: Option<String> = None;
    let mut err: Option<String> = None;

    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            let val = percent_decode(v);
            match k {
                "code" => code = Some(val),
                "state" => state = Some(val),
                "error" => err = Some(val),
                _ => {}
            }
        }
    }

    let (title, msg) = if err.is_some() || code.is_none() {
        (
            "Google Sign-In Failed",
            "You can close this tab and return to AetherPlay.",
        )
    } else {
        (
            "Connected to AetherPlay",
            "Google OAuth 2.0 authorization succeeded! You can close this tab.",
        )
    };

    let body = format!(
        "<!doctype html><html><body style=\"background:#08080b;color:#f6f6f9;font-family:sans-serif;display:grid;place-items:center;height:90vh;margin:0;\"><div style=\"text-align:center;padding:28px 36px;border-radius:16px;border:1px solid rgba(255,255,255,0.12);background:rgba(255,255,255,0.04);\"><h2 style=\"margin:0 0 8px;\">{title}</h2><p style=\"opacity:0.72;margin:0;\">{msg}</p></div></body></html>"
    );
    let http_resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    let _ = socket.write_all(http_resp.as_bytes()).await;
    let _ = socket.shutdown().await;

    if let Some(e) = err {
        bail!("Google OAuth declined: {e}");
    }
    let c = code.context("No authorization code in Google callback")?;
    Ok((c, state))
}

fn parse_token_session(
    client_id: &str,
    client_secret: &str,
    val: &Value,
    fallback_refresh: Option<&str>,
    flow: &str,
) -> Result<YtmOAuthSession> {
    let access_token = val
        .get("access_token")
        .and_then(Value::as_str)
        .context("Missing access_token in Google OAuth response")?
        .to_string();
    let refresh_token = val
        .get("refresh_token")
        .and_then(Value::as_str)
        .map(ToString::to_string)
        .or_else(|| fallback_refresh.map(ToString::to_string));
    let expires_in = val.get("expires_in").and_then(Value::as_i64).unwrap_or(3600);
    let token_type = val
        .get("token_type")
        .and_then(Value::as_str)
        .unwrap_or("Bearer")
        .to_string();

    Ok(YtmOAuthSession {
        client_id: client_id.to_string(),
        client_secret: client_secret.to_string(),
        access_token,
        refresh_token,
        expires_at: unix_now() + expires_in,
        token_type,
        flow: flow.to_string(),
    })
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
    fn parses_google_client_secret_json_installed_and_tv() {
        let desktop_json = r#"{
            "installed": {
                "client_id": "12345.apps.googleusercontent.com",
                "client_secret": "GOCSPX-secret-desk",
                "redirect_uris": ["http://localhost"]
            }
        }"#;
        let parsed = parse_google_client_json(desktop_json).unwrap();
        assert_eq!(parsed.client_id, "12345.apps.googleusercontent.com");
        assert_eq!(parsed.client_secret, "GOCSPX-secret-desk");
        assert_eq!(parsed.detected_flow, Some(GoogleOAuthFlow::DesktopLoopback));

        let tv_json = r#"{
            "tv": {
                "client_id": "99999.apps.googleusercontent.com",
                "client_secret": "GOCSPX-secret-tv"
            }
        }"#;
        let parsed_tv = parse_google_client_json(tv_json).unwrap();
        assert_eq!(parsed_tv.client_id, "99999.apps.googleusercontent.com");
        assert_eq!(parsed_tv.detected_flow, Some(GoogleOAuthFlow::DeviceTv));

        assert!(parse_google_client_json("12345.apps.googleusercontent.com").is_none());
    }

    #[test]
    fn builds_google_desktop_pkce_url_with_required_params() {
        let redir = "http://127.0.0.1:43210/callback";
        let url = build_google_desktop_auth_url("cid_1", redir, "chall_1", "st_1");
        assert!(url.starts_with(GOOGLE_AUTH_URL));
        assert!(url.contains("client_id=cid_1"));
        assert!(url.contains("code_challenge=chall_1"));
        assert!(url.contains("code_challenge_method=S256"));
        assert!(url.contains("access_type=offline"));
        assert!(url.contains("prompt=consent"));
        assert!(url.contains(&format!("redirect_uri={}", percent_encode(redir))));
        assert!(url.contains(&format!("scope={}", percent_encode(GOOGLE_OAUTH_SCOPE))));
    }
}
