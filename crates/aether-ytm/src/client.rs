use std::sync::RwLock;
use std::time::Duration;

use anyhow::{Context, Result};
use serde_json::{json, Value};

const INNERTUBE_BASE: &str = "https://music.youtube.com/youtubei/v1";
const YT_INNERTUBE_BASE: &str = "https://www.youtube.com/youtubei/v1";

/// Authentication headers placeholder (expanded in Phase 2 for Google/YTM login).
#[derive(Debug, Clone, Default)]
pub struct AuthHeaders {
    pub cookie: Option<String>,
    pub authorization: Option<String>,
    pub x_goog_authuser: Option<String>,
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

pub const PROFILE_ANDROID_VR: ClientProfile = ClientProfile {
    name: "ANDROID_VR",
    version: "1.61.48",
    client_id: "28",
    user_agent: "com.google.android.apps.youtube.vr.oculus/1.61.48 (Linux; U; Android 12L; eureka-user Build/SQ3A.220605.009.A1) gzip",
    sdk_version: Some(32),
    os_name: Some("Android"),
    os_version: Some("12L"),
    device_make: Some("Oculus"),
    device_model: Some("Quest 3"),
    use_yt_domain: true,
};

pub const PROFILE_IOS: ClientProfile = ClientProfile {
    name: "IOS",
    version: "20.03.02",
    client_id: "5",
    user_agent: "com.google.ios.youtube/20.03.02 (iPhone16,2; U; CPU iOS 18_2_1 like Mac OS X;)",
    sdk_version: None,
    os_name: Some("iPhone"),
    os_version: Some("18.2.1.22C161"),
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

    pub(crate) fn build_context(profile: &ClientProfile) -> Value {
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
        json!({ "client": client })
    }

    pub(crate) async fn post_innertube(
        &self,
        endpoint: &str,
        profile: &ClientProfile,
        mut body: Value,
    ) -> Result<Value> {
        let base = if profile.use_yt_domain {
            YT_INNERTUBE_BASE
        } else {
            INNERTUBE_BASE
        };
        let url = format!("{base}/{endpoint}?prettyPrint=false");

        if let Some(obj) = body.as_object_mut() {
            obj.insert("context".to_string(), Self::build_context(profile));
        }

        let mut req = self
            .http
            .post(&url)
            .header("Content-Type", "application/json")
            .header("User-Agent", profile.user_agent)
            .header("X-YouTube-Client-Name", profile.client_id)
            .header("X-YouTube-Client-Version", profile.version);

        if profile.name == "WEB_REMIX" {
            req = req
                .header("Origin", "https://music.youtube.com")
                .header("Referer", "https://music.youtube.com/");
        } else if profile.use_yt_domain {
            req = req
                .header("Origin", "https://www.youtube.com")
                .header("Referer", "https://www.youtube.com/");
        }

        if let Ok(auth) = self.auth.read() {
            if let Some(cookie) = &auth.cookie {
                req = req.header("Cookie", cookie);
            }
            if let Some(authorization) = &auth.authorization {
                req = req.header("Authorization", authorization);
            }
            if let Some(user) = &auth.x_goog_authuser {
                req = req.header("X-Goog-AuthUser", user);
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

        serde_json::from_str(&text)
            .with_context(|| format!("Failed to decode InnerTube JSON from {endpoint}"))
    }
}
