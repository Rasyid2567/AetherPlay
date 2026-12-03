use std::fmt;
use std::sync::RwLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aether_core::{AppPaths, AuthStore, YtmAccountAuth, YtmOAuthSession};
use anyhow::{Context, Result};
use serde_json::{json, Value};

use crate::auth::compute_sapisidhash;
use crate::google_oauth::refresh_google_oauth_token;

const INNERTUBE_BASE: &str = "https://music.youtube.com/youtubei/v1";
const YT_INNERTUBE_BASE: &str = "https://www.youtube.com/youtubei/v1";

/// Authentication headers for signed-in Google / YouTube Music InnerTube requests.
#[derive(Clone, Default)]
pub struct AuthHeaders {
    pub cookie: Option<String>,
    pub sapisid: Option<String>,
    pub authorization: Option<String>,
    pub x_goog_authuser: Option<String>,
    pub oauth: Option<YtmOAuthSession>,
}

impl fmt::Debug for AuthHeaders {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthHeaders")
            .field("cookie", &self.cookie.as_ref().map(|_| "<redacted>"))
            .field("sapisid", &self.sapisid.as_ref().map(|_| "<redacted>"))
            .field("x_goog_authuser", &self.x_goog_authuser)
            .field("oauth", &self.oauth)
            .finish()
    }
}

impl AuthHeaders {
    pub fn from_ytm_account(auth: &YtmAccountAuth) -> Self {
        Self {
            cookie: (!auth.cookie.is_empty()).then(|| auth.cookie.clone()),
            sapisid: (!auth.sapisid.is_empty()).then(|| auth.sapisid.clone()),
            authorization: None,
            x_goog_authuser: (!auth.authuser.is_empty()).then(|| auth.authuser.clone()),
            oauth: auth.oauth.clone(),
        }
    }

    pub fn is_valid(&self) -> bool {
        if self.oauth.is_some() {
            return true;
        }
        self.cookie
            .as_deref()
            .map(|c| !c.trim().is_empty())
            .unwrap_or(false)
            && self
                .sapisid
                .as_deref()
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false)
    }
}

/// InnerTube client profile descriptor for browsing vs audio stream resolution.
#[derive(Debug, Clone, Copy)]
pub struct ClientProfile {
    pub name: &'static str,
    pub version: &'static str,
    pub client_id: &'static str,
    pub user_agent: &'static str,
    pub sdk_version: Option<u32>,
    pub os_name: Option<&'static str>,
    pub os_version: Option<&'static str>,
    pub device_make: Option<&'static str>,
    pub device_model: Option<&'static str>,
    pub use_yt_domain: bool,
}

pub const PROFILE_WEB_REMIX: ClientProfile = ClientProfile {
    name: "WEB_REMIX",
    version: "1.20260213.01.00",
    client_id: "67",
    user_agent: "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/133.0.0.0 Safari/537.36",
    sdk_version: None,
    os_name: None,
    os_version: None,
    device_make: None,
    device_model: None,
    use_yt_domain: false,
};

pub const PROFILE_VISIONOS: ClientProfile = ClientProfile {
    name: "VISIONOS",
    version: "1.02",
    client_id: "101",
    user_agent: "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15",
    sdk_version: None,
    os_name: Some("visionOS"),
    os_version: Some("26.5.23O471"),
    device_make: Some("Apple"),
    device_model: Some("RealityDevice17,1"),
    use_yt_domain: true,
};

pub const PROFILE_ANDROID: ClientProfile = ClientProfile {
    name: "ANDROID",
    version: "20.10.38",
    client_id: "3",
    user_agent: "com.google.android.youtube/20.10.38 (Linux; U; Android 14) gzip",
    sdk_version: Some(34),
    os_name: Some("Android"),
    os_version: Some("14"),
    device_make: None,
    device_model: None,
    use_yt_domain: true,
};

pub const PROFILE_ANDROID_VR: ClientProfile = ClientProfile {
    name: "ANDROID_VR",
    version: "1.65.10",
    client_id: "28",
    user_agent: "com.google.android.apps.youtube.vr.oculus/1.65.10 (Linux; U; Android 12L; eureka-user Build/SQ3A.220605.009.A1) gzip",
    sdk_version: Some(32),
    os_name: Some("Android"),
    os_version: Some("12L"),
    device_make: Some("Oculus"),
    device_model: Some("Quest 3"),
    use_yt_domain: true,
};

pub const PROFILE_IOS: ClientProfile = ClientProfile {
    name: "IOS",
    version: "21.26.4",
    client_id: "5",
    user_agent: "com.google.ios.youtube/21.26.4 (iPhone16,2; U; CPU iOS 18_3_2 like Mac OS X;)",
    sdk_version: None,
    os_name: Some("iPhone"),
    os_version: Some("18.3.2.22D82"),
    device_make: Some("Apple"),
    device_model: Some("iPhone16,2"),
    use_yt_domain: true,
};

pub const PROFILE_ANDROID_MUSIC: ClientProfile = ClientProfile {
    name: "ANDROID_MUSIC",
    version: "8.12.53",
    client_id: "21",
    user_agent: "com.google.android.apps.youtube.music/8.12.53 (Linux; U; Android 14) gzip",
    sdk_version: Some(34),
    os_name: Some("Android"),
    os_version: Some("14"),
    device_make: None,
    device_model: None,
    use_yt_domain: false,
};

pub const PROFILE_TV_EMBEDDED: ClientProfile = ClientProfile {
    name: "TVHTML5_SIMPLY_EMBEDDED_PLAYER",
    version: "2.0",
    client_id: "85",
    user_agent: "Mozilla/5.0 (ChromiumStylePlatform) Cobalt/Version",
    sdk_version: None,
    os_name: None,
    os_version: None,
    device_make: None,
    device_model: None,
    use_yt_domain: true,
};

/// Client for YouTube Music InnerTube APIs (100% ad-free direct endpoints).
pub struct YtmClient {
    http: reqwest::Client,
    auth: RwLock<AuthHeaders>,
    auth_paths: RwLock<Option<AppPaths>>,
    visitor_data: RwLock<Option<String>>,
}

impl YtmClient {
    pub fn new() -> Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(12))
            .connect_timeout(Duration::from_secs(6))
            .pool_max_idle_per_host(6)
            .build()
            .context("Failed to construct HTTP client")?;
        Ok(Self {
            http,
            auth: RwLock::new(AuthHeaders::default()),
            auth_paths: RwLock::new(None),
            visitor_data: RwLock::new(None),
        })
    }

    pub fn http(&self) -> &reqwest::Client {
        &self.http
    }

    pub fn set_auth(&self, auth: AuthHeaders) {
        if let Ok(mut guard) = self.auth.write() {
            *guard = auth;
        }
    }

    pub fn set_auth_paths(&self, paths: AppPaths) {
        if let Ok(mut guard) = self.auth_paths.write() {
            *guard = Some(paths);
        }
    }

    pub fn clear_auth(&self) {
        self.set_auth(AuthHeaders::default());
    }

    pub fn is_authenticated(&self) -> bool {
        self.auth.read().map(|g| g.is_valid()).unwrap_or(false)
    }

    pub fn is_oauth(&self) -> bool {
        self.auth
            .read()
            .map(|g| g.oauth.is_some())
            .unwrap_or(false)
    }

    pub fn current_oauth_token(&self) -> Option<String> {
        self.auth
            .read()
            .ok()
            .and_then(|g| g.oauth.as_ref().map(|o| o.access_token.clone()))
    }

    /// Returns a fresh OAuth 2.0 access token, auto-refreshing and persisting to `auth.json` if needed.
    pub(crate) async fn ensure_fresh_oauth_token_string(&self) -> Option<String> {
        let oauth = self.auth.read().ok().and_then(|g| g.oauth.clone())?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        if now + 60 >= oauth.expires_at && oauth.refresh_token.is_some() {
            if let Ok(fresh) = refresh_google_oauth_token(&self.http, &oauth).await {
                if let Ok(mut guard) = self.auth.write() {
                    guard.oauth = Some(fresh.clone());
                }
                if let Some(paths) = self.auth_paths.read().ok().and_then(|p| p.clone()) {
                    let mut store = AuthStore::load(&paths);
                    if let Some(ref mut ytm_acct) = store.ytm {
                        ytm_acct.oauth = Some(fresh.clone());
                        let _ = store.save(&paths);
                    }
                }
                return Some(fresh.access_token);
            }
        }
        Some(oauth.access_token)
    }

    fn cached_visitor_data(&self) -> Option<String> {
        self.visitor_data.read().ok().and_then(|g| g.clone())
    }

    fn store_visitor_data(&self, vd: &str) {
        if vd.is_empty() {
            return;
        }
        if let Ok(mut guard) = self.visitor_data.write() {
            *guard = Some(vd.to_string());
        }
    }

    /// Ensures a session `visitorData` token is cached (needed by `VISIONOS` / InnerTube `player`).
    pub async fn ensure_visitor_data(&self) -> Option<String> {
        if let Some(vd) = self.cached_visitor_data() {
            return Some(vd);
        }

        let body = json!({
            "context": Self::build_context(&PROFILE_WEB_REMIX, None),
        });
        let resp = self
            .http
            .post(format!("{INNERTUBE_BASE}/visitor_id?prettyPrint=false"))
            .header("Content-Type", "application/json")
            .header("Origin", "https://music.youtube.com")
            .header("Referer", "https://music.youtube.com/")
            .json(&body)
            .send()
            .await
            .ok()?;

        if !resp.status().is_success() {
            return None;
        }
        let val: Value = resp.json().await.ok()?;
        let vd = val
            .pointer("/responseContext/visitorData")
            .and_then(Value::as_str)?
            .to_string();
        self.store_visitor_data(&vd);
        Some(vd)
    }

    pub(crate) fn build_context(profile: &ClientProfile, visitor_data: Option<&str>) -> Value {
        let mut client = json!({
            "clientName": profile.name,
            "clientVersion": profile.version,
            "hl": "en",
            "gl": "US",
            "utcOffsetMinutes": 0
        });
        if let Some(sdk) = profile.sdk_version {
            client["androidSdkVersion"] = json!(sdk);
        }
        if let Some(os) = profile.os_name {
            client["osName"] = json!(os);
        }
        if let Some(os_ver) = profile.os_version {
            client["osVersion"] = json!(os_ver);
        }
        if let Some(make) = profile.device_make {
            client["deviceMake"] = json!(make);
        }
        if let Some(model) = profile.device_model {
            client["deviceModel"] = json!(model);
        }
        if profile.name == "WEB_REMIX" {
            client["platform"] = json!("DESKTOP");
        }
        if profile.name == "VISIONOS" {
            client["userAgent"] = json!(profile.user_agent);
        }
        if let Some(vd) = visitor_data {
            client["visitorData"] = json!(vd);
        }
        json!({ "client": client })
    }

    pub(crate) async fn post_innertube(
        &self,
        endpoint: &str,
        profile: &ClientProfile,
        body: Value,
    ) -> Result<Value> {
        self.post_innertube_with_auth(endpoint, profile, body, profile.name == "WEB_REMIX")
            .await
    }

    /// Posts a `WEB_REMIX` InnerTube call, safely falling back to unauthenticated `WEB_REMIX`
    /// if a Google OAuth2 Desktop client token triggers an InnerTube rejection on public browse/search endpoints.
    pub(crate) async fn post_web_remix_or_public(
        &self,
        endpoint: &str,
        body: Value,
    ) -> Result<Value> {
        let primary = self
            .post_innertube(endpoint, &PROFILE_WEB_REMIX, body.clone())
            .await;
        if primary.is_err() && self.is_oauth() {
            return self
                .post_innertube_with_auth(endpoint, &PROFILE_WEB_REMIX, body, false)
                .await;
        }
        primary
    }

    pub(crate) async fn post_innertube_with_auth(
        &self,
        endpoint: &str,
        profile: &ClientProfile,
        mut body: Value,
        send_auth: bool,
    ) -> Result<Value> {
        let base = if profile.use_yt_domain {
            YT_INNERTUBE_BASE
        } else {
            INNERTUBE_BASE
        };
        let url = format!("{base}/{endpoint}?prettyPrint=false&alt=json");
        let vd = self.cached_visitor_data();

        if let Some(obj) = body.as_object_mut() {
            obj.insert(
                "context".to_string(),
                Self::build_context(profile, vd.as_deref()),
            );
        }

        let origin = if profile.use_yt_domain {
            "https://www.youtube.com"
        } else {
            "https://music.youtube.com"
        };

        // Refresh Google OAuth access token outside lock if expiring within 60s.
        let mut oauth_to_use = if send_auth {
            self.auth.read().ok().and_then(|g| g.oauth.clone())
        } else {
            None
        };

        if let Some(ref oauth) = oauth_to_use {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            if now + 60 >= oauth.expires_at && oauth.refresh_token.is_some() {
                match refresh_google_oauth_token(&self.http, oauth).await {
                    Ok(fresh) => {
                        if let Ok(mut guard) = self.auth.write() {
                            guard.oauth = Some(fresh.clone());
                        }
                        if let Some(paths) = self.auth_paths.read().ok().and_then(|p| p.clone()) {
                            let mut store = AuthStore::load(&paths);
                            if let Some(ref mut ytm_acct) = store.ytm {
                                ytm_acct.oauth = Some(fresh.clone());
                                let _ = store.save(&paths);
                            }
                        }
                        oauth_to_use = Some(fresh);
                    }
                    Err(err) => {
                        tracing::warn!("Google OAuth token auto-refresh failed: {err}");
                    }
                }
            }
        }

        let mut req = self
            .http
            .post(&url)
            .header("Content-Type", "application/json")
            .header("User-Agent", profile.user_agent)
            .header("X-YouTube-Client-Name", profile.client_id)
            .header("X-YouTube-Client-Version", profile.version);

        if let Some(vd) = &vd {
            req = req.header("X-Goog-Visitor-Id", vd);
        }

        if profile.name == "WEB_REMIX" {
            req = req
                .header("Origin", "https://music.youtube.com")
                .header("Referer", "https://music.youtube.com/");
        } else if profile.use_yt_domain {
            req = req
                .header("Origin", "https://www.youtube.com")
                .header("Referer", "https://www.youtube.com/");
        }

        if send_auth {
            if let Some(oauth) = oauth_to_use {
                let ts = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                let token_type = if oauth.token_type.is_empty() {
                    "Bearer"
                } else {
                    oauth.token_type.as_str()
                };
                req = req
                    .header("Authorization", format!("{token_type} {}", oauth.access_token))
                    .header("X-Goog-Request-Time", ts.to_string())
                    .header("Cookie", "SOCS=CAI");
            } else if let Ok(auth) = self.auth.read() {
                if let Some(cookie) = &auth.cookie {
                    req = req.header("Cookie", cookie);
                    req = req.header("X-Origin", origin);
                    let authuser = auth.x_goog_authuser.as_deref().unwrap_or("0");
                    req = req.header("X-Goog-AuthUser", authuser);

                    if let Some(sapisid) = &auth.sapisid {
                        let ts = SystemTime::now()
                            .duration_since(UNIX_EPOCH)
                            .map(|d| d.as_secs())
                            .unwrap_or(0);
                        req = req.header("Authorization", compute_sapisidhash(sapisid, origin, ts));
                    } else if let Some(authorization) = &auth.authorization {
                        req = req.header("Authorization", authorization);
                    }
                }
            }
        }

        let resp = req
            .json(&body)
            .send()
            .await
            .with_context(|| format!("InnerTube request failed: {url}"))?;

        let status = resp.status();
        let text = resp.text().await?;
        if !status.is_success() {
            anyhow::bail!("InnerTube {endpoint} ({}) returned HTTP {status}: {}", profile.name, &text[..text.len().min(280)]);
        }

        let val: Value = serde_json::from_str(&text)
            .with_context(|| format!("Failed to decode InnerTube JSON from {endpoint}"))?;
        if let Some(resp_vd) = val
            .pointer("/responseContext/visitorData")
            .and_then(Value::as_str)
        {
            self.store_visitor_data(resp_vd);
        }
        Ok(val)
    }

    /// Sends an authenticated GET request with active YouTube Music session headers
    /// (OAuth 2.0 Bearer + auto-refresh or browser cookie `SAPISIDHASH`), used for
    /// playback/watchtime history pings (`s.youtube.com/api/stats/...`).
    pub(crate) async fn get_with_ytm_auth(&self, url: &str) -> Result<u16> {
        let oauth_token = self.ensure_fresh_oauth_token_string().await;
        let (oauth_type, cookie, sapisid, authuser, static_auth) = {
            let guard = self.auth.read().ok();
            let oauth_t = guard
                .as_ref()
                .and_then(|g| g.oauth.as_ref().map(|o| o.token_type.clone()))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Bearer".to_string());
            let ck = guard.as_ref().and_then(|g| g.cookie.clone());
            let sp = guard.as_ref().and_then(|g| g.sapisid.clone());
            let au = guard
                .as_ref()
                .and_then(|g| g.x_goog_authuser.clone())
                .unwrap_or_else(|| "0".to_string());
            let st = guard.as_ref().and_then(|g| g.authorization.clone());
            (oauth_t, ck, sp, au, st)
        };

        let vd = self.cached_visitor_data();
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);

        let mut req = self
            .http
            .get(url)
            .header("User-Agent", PROFILE_WEB_REMIX.user_agent)
            .header("Origin", "https://music.youtube.com")
            .header("Referer", "https://music.youtube.com/");

        if let Some(vd) = &vd {
            req = req.header("X-Goog-Visitor-Id", vd);
        }

        if let Some(token) = oauth_token {
            req = req
                .header("Authorization", format!("{oauth_type} {token}"))
                .header("X-Goog-Request-Time", ts.to_string())
                .header("Cookie", "SOCS=CAI");
        } else if let Some(ck) = cookie {
            req = req
                .header("Cookie", ck)
                .header("X-Origin", "https://music.youtube.com")
                .header("X-Goog-AuthUser", authuser);
            if let Some(sp) = sapisid {
                req = req.header(
                    "Authorization",
                    compute_sapisidhash(&sp, "https://music.youtube.com", ts),
                );
            } else if let Some(auth) = static_auth {
                req = req.header("Authorization", auth);
            }
        }

        let resp = req
            .send()
            .await
            .with_context(|| format!("Tracking GET failed: {url}"))?;
        Ok(resp.status().as_u16())
    }
}
