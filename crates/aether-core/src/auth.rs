use std::fmt;
use std::fs;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::config::AppPaths;

/// Authenticated Google / YouTube Music cookie session.
#[derive(Clone, Serialize, Deserialize)]
pub struct YtmAccountAuth {
    pub cookie: String,
    pub sapisid: String,
    pub authuser: String,
    pub account_name: Option<String>,
    pub account_handle: Option<String>,
    pub avatar_url: Option<String>,
}

impl fmt::Debug for YtmAccountAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("YtmAccountAuth")
            .field("cookie", &"<redacted>")
            .field("sapisid", &"<redacted>")
            .field("authuser", &self.authuser)
            .field("account_name", &self.account_name)
            .field("account_handle", &self.account_handle)
            .field("avatar_url", &self.avatar_url)
            .finish()
    }
}

/// Authenticated Spotify OAuth 2.0 PKCE session.
#[derive(Clone, Serialize, Deserialize)]
pub struct SpotifyAuth {
    pub client_id: String,
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_at: i64,
    pub display_name: Option<String>,
}

impl fmt::Debug for SpotifyAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SpotifyAuth")
            .field("client_id", &self.client_id)
            .field("access_token", &"<redacted>")
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "<redacted>"),
            )
            .field("expires_at", &self.expires_at)
            .field("display_name", &self.display_name)
            .finish()
    }
}

/// Persistent credential store saved at `~/.config/aetherplay/auth.json` with mode `0o600`.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AuthStore {
    pub ytm: Option<YtmAccountAuth>,
    pub spotify: Option<SpotifyAuth>,
}

impl fmt::Debug for AuthStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthStore")
            .field("ytm", &self.ytm)
            .field("spotify", &self.spotify)
            .finish()
    }
}

impl AuthStore {
    /// Loads saved credentials from `paths.auth_path`, returning empty defaults if missing/invalid.
    pub fn load(paths: &AppPaths) -> Self {
        match fs::read_to_string(&paths.auth_path) {
            Ok(raw) => serde_json::from_str(&raw).unwrap_or_else(|err| {
                tracing::warn!("Invalid auth.json, using empty AuthStore: {err}");
                Self::default()
            }),
            Err(_) => Self::default(),
        }
    }

    /// Atomically saves credentials to `paths.auth_path` with `0o600` POSIX permissions.
    pub fn save(&self, paths: &AppPaths) -> Result<()> {
        let json = serde_json::to_string_pretty(self)?;
        let tmp = paths.auth_path.with_extension("json.tmp");
        fs::write(&tmp, json)
            .with_context(|| format!("Failed writing temp auth file {}", tmp.display()))?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let perms = fs::Permissions::from_mode(0o600);
            fs::set_permissions(&tmp, perms)
                .with_context(|| format!("Failed setting 0600 permissions on {}", tmp.display()))?;
        }

        fs::rename(&tmp, &paths.auth_path)
            .with_context(|| format!("Failed renaming {} to {}", tmp.display(), paths.auth_path.display()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn auth_store_roundtrip_and_permissions() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!(
            "aetherplay_auth_test_{}_{}",
            std::process::id(),
            unique
        ));
        let paths = AppPaths::with_base_dir(&base).expect("AppPaths::with_base_dir");

        let store = AuthStore {
            ytm: Some(YtmAccountAuth {
                cookie: "SAPISID=secret_val; SID=other".into(),
                sapisid: "secret_val".into(),
                authuser: "0".into(),
                account_name: Some("Syid".into()),
                account_handle: Some("@syid".into()),
                avatar_url: None,
            }),
            spotify: Some(SpotifyAuth {
                client_id: "client_123".into(),
                access_token: "access_secret".into(),
                refresh_token: Some("refresh_secret".into()),
                expires_at: 1_900_000_000,
                display_name: Some("Syid".into()),
            }),
        };

        let dbg = format!("{store:?}");
        assert!(!dbg.contains("secret_val"));
        assert!(!dbg.contains("access_secret"));
        assert!(!dbg.contains("refresh_secret"));

        store.save(&paths).expect("AuthStore::save");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&paths.auth_path)
                .expect("metadata")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }

        let loaded = AuthStore::load(&paths);
        let ytm = loaded.ytm.expect("ytm loaded");
        assert_eq!(ytm.sapisid, "secret_val");
        assert_eq!(ytm.account_name.as_deref(), Some("Syid"));
        let sp = loaded.spotify.expect("spotify loaded");
        assert_eq!(sp.client_id, "client_123");
        assert_eq!(sp.refresh_token.as_deref(), Some("refresh_secret"));

        let _ = fs::remove_dir_all(&base);
    }
}
