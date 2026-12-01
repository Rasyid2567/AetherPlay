use std::sync::Arc;

use aether_core::{AudioQuality, Database, SearchFilter};
use aether_lyrics::LyricsService;
use aether_ytm::YtmClient;

#[tokio::test]
#[ignore = "live network integration smoke test"]
async fn live_ytm_stream_and_romanized_lyrics() {
    let ytm = Arc::new(YtmClient::new().expect("YtmClient::new"));
    let db = Arc::new(Database::open_in_memory().expect("Database::open_in_memory"));
    let lyrics_svc = LyricsService::new(db, Arc::clone(&ytm));

    let home = ytm.fetch_home().await.expect("fetch_home");
    println!("Home sections loaded: {}", home.len());
    assert!(!home.is_empty(), "expected non-empty YTM home/explore feed");

    let search = ytm
        .search("YOASOBI 夜に駆ける", SearchFilter::Songs)
        .await
        .expect("search");
    println!("Search tracks returned: {}", search.tracks.len());
    let track = search
        .tracks
        .first()
        .expect("expected at least one search track")
        .clone();
    println!(
        "Top track: {} — {} ({})",
        track.title,
        track.artist_display(),
        track.video_id
    );

    let stream = ytm
        .resolve_audio_stream(&track.video_id, AudioQuality::Auto)
        .await
        .expect("resolve_audio_stream");
    println!(
        "Resolved stream via {} | mime={} | bitrate={}",
        stream.client_used, stream.mime_type, stream.bitrate
    );
    assert!(
        stream.mime_type.starts_with("audio/"),
        "expected strict audio-only mime type, got {}",
        stream.mime_type
    );
    assert!(!stream.url.is_empty());

    let doc = lyrics_svc
        .fetch_lyrics(&track)
        .await
        .expect("fetch_lyrics")
        .expect("expected lyrics for YOASOBI track");
    println!(
        "Lyrics provider={} | sync={:?} | lines={}",
        doc.provider,
        doc.sync_level,
        doc.lines.len()
    );
    assert!(!doc.lines.is_empty());

    if let Some(sample) = doc.lines.iter().find(|l| l.romanized.is_some()) {
        println!(
            "Sample romanized line: '{}' -> '{}'",
            sample.text,
            sample.romanized.as_deref().unwrap_or("")
        );
    }
}
