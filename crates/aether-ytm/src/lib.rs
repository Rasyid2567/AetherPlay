pub mod auth;
pub mod browse;
pub mod client;
pub mod google_oauth;
pub mod history;
pub mod library;
pub mod parser;
pub mod sponsorblock;
pub mod spotify;
pub mod stream;

pub use auth::{parse_ytm_cookie_input, ParsedYtmAuth};
pub use browse::{YtmLyricsLine, YtmRawLyrics};
pub use client::{AuthHeaders, YtmClient};
pub use history::PlaybackTrackingSession;
pub use google_oauth::{
    build_google_desktop_auth_url, find_downloaded_google_client_json, open_url_in_browser,
    parse_google_client_json, poll_google_device_token, refresh_google_oauth_token,
    request_google_device_code, start_google_desktop_pkce_login, GoogleDeviceCode,
    GoogleOAuthFlow, ParsedGoogleClient, GOOGLE_REDIRECT_URI,
};
pub use sponsorblock::fetch_sponsor_segments;
pub use spotify::{
    ensure_fresh_spotify_token, fetch_spotify_liked_payload, fetch_spotify_oauth_payload,
    fetch_spotify_public, fetch_spotify_user_playlists, parse_spotify_url,
    run_spotify_import_job, start_spotify_pkce_login, ImportEvent, SpotifyPlaylistPayload,
    SpotifyTarget, SPOTIFY_LIKED_ID, SPOTIFY_REDIRECT_URI,
};
pub use stream::{is_ytdlp_available, ResolvedStream};
