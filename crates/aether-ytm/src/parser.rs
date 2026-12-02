use aether_core::{AlbumRef, ArtistRef, HomeSection, SearchResults, ShelfItem, Track};
use serde_json::Value;

/// Joins all `runs[].text` strings inside a text object.
pub fn extract_runs_text(val: &Value) -> Option<String> {
    if let Some(s) = val.get("simpleText").and_then(Value::as_str) {
        let trimmed = s.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    let runs = val.get("runs")?.as_array()?;
    let joined: String = runs
        .iter()
        .filter_map(|r| r.get("text").and_then(Value::as_str))
        .collect();
    let trimmed = joined.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// Extracts the highest-resolution thumbnail URL and upgrades small Googleusercontent thumbnails.
pub fn extract_best_thumbnail(val: &Value) -> Option<String> {
    let thumbs = val
        .get("thumbnails")
        .or_else(|| val.pointer("/musicThumbnailRenderer/thumbnail/thumbnails"))
        .or_else(|| val.pointer("/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails"))
        .or_else(|| val.pointer("/thumbnailRenderer/musicThumbnailRenderer/thumbnail/thumbnails"))
        .or_else(|| val.pointer("/thumbnail/thumbnails"))
        .and_then(Value::as_array)?;

    let best = thumbs
        .iter()
        .max_by_key(|t| t.get("width").and_then(Value::as_u64).unwrap_or(0))?;
    let url = best.get("url").and_then(Value::as_str)?;
    Some(upgrade_thumbnail_url(url))
}

/// Upgrades low-res `w60-h60` / `w120-h120` ytimg/googleusercontent URLs to crisp `544px`.
pub fn upgrade_thumbnail_url(url: &str) -> String {
    if url.contains("googleusercontent.com") {
        if let Some(eq_idx) = url.rfind('=') {
            let suffix = &url[eq_idx..];
            if suffix.contains("-h") && suffix.contains('w') {
                return format!("{}=w544-h544-l90-rj", &url[..eq_idx]);
            }
        }
    }
    url.to_string()
}

/// Parses `"3:45"` or `"1:02:15"` duration strings into seconds.
pub fn parse_duration_secs(text: &str) -> Option<u64> {
    let trimmed = text.trim();
    if trimmed.is_empty() || !trimmed.contains(':') {
        return None;
    }
    let parts: Vec<&str> = trimmed.split(':').collect();
    if parts.len() < 2 || parts.len() > 3 {
        return None;
    }
    let mut total: u64 = 0;
    for part in parts {
        let n: u64 = part.trim().parse().ok()?;
        total = total.checked_mul(60)?.checked_add(n)?;
    }
    Some(total)
}

fn has_explicit_badge(val: &Value) -> bool {
    let Some(badges) = val.get("badges").and_then(Value::as_array) else {
        return false;
    };
    badges.iter().any(|b| {
        b.pointer("/musicInlineBadgeRenderer/icon/iconType")
            .and_then(Value::as_str)
            == Some("MUSIC_EXPLICIT_BADGE")
    })
}

fn parse_runs_metadata(runs: &[Value]) -> (Vec<ArtistRef>, Option<AlbumRef>, Option<u64>, Vec<String>) {
    let mut artists = Vec::new();
    let mut album = None;
    let mut duration_secs = None;
    let mut subtitle_parts = Vec::new();

    for run in runs {
        let Some(text) = run.get("text").and_then(Value::as_str) else {
            continue;
        };
        let t = text.trim();
        if t.is_empty() || t == "•" || t == "," || t == "&" || t == "·" {
            continue;
        }
        if let Some(secs) = parse_duration_secs(t) {
            duration_secs = Some(secs);
            continue;
        }

        let browse_id = run
            .pointer("/navigationEndpoint/browseEndpoint/browseId")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let page_type = run
            .pointer("/navigationEndpoint/browseEndpoint/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType")
            .and_then(Value::as_str);

        if let Some(bid) = &browse_id {
            if page_type == Some("MUSIC_PAGE_TYPE_ALBUM") || bid.starts_with("MPREb_") {
                if album.is_none() {
                    album = Some(AlbumRef {
                        title: t.to_string(),
                        browse_id: Some(bid.clone()),
                    });
                }
                continue;
            }
            if page_type == Some("MUSIC_PAGE_TYPE_ARTIST")
                || page_type == Some("MUSIC_PAGE_TYPE_USER_CHANNEL")
                || bid.starts_with("UC")
            {
                artists.push(ArtistRef {
                    name: t.to_string(),
                    browse_id: Some(bid.clone()),
                });
                continue;
            }
        }

        // Skip type labels like "Song", "Video", "Album", "EP", "Single" and view counts.
        let lower = t.to_ascii_lowercase();
        let is_kind_label = matches!(
            lower.as_str(),
            "song" | "video" | "album" | "ep" | "single" | "playlist" | "artist"
        );
        let is_stats = lower.contains("plays") || lower.contains("views") || lower.contains("subscribers");
        if !is_kind_label && !is_stats {
            subtitle_parts.push(t.to_string());
        }
    }

    if artists.is_empty() {
        if let Some(first_name) = subtitle_parts.first() {
            artists.push(ArtistRef {
                name: first_name.clone(),
                browse_id: None,
            });
        }
    }

    (artists, album, duration_secs, subtitle_parts)
}

/// Parses a `musicResponsiveListItemRenderer` into either a Track or a ShelfItem.
pub fn parse_responsive_list_item(item: &Value, fallback_thumb: Option<&str>) -> Option<ShelfItem> {
    let r = item.get("musicResponsiveListItemRenderer").unwrap_or(item);
    let flex_cols = r.get("flexColumns").and_then(Value::as_array)?;
    if flex_cols.is_empty() {
        return None;
    }

    let title_col = flex_cols[0]
        .pointer("/musicResponsiveListItemFlexColumnRenderer/text")?;
    let title = extract_runs_text(title_col)?;

    let mut all_secondary_runs = Vec::new();
    for col in flex_cols.iter().skip(1) {
        if let Some(runs) = col
            .pointer("/musicResponsiveListItemFlexColumnRenderer/text/runs")
            .and_then(Value::as_array)
        {
            all_secondary_runs.extend(runs.iter().cloned());
        }
    }
    if let Some(fixed_cols) = r.get("fixedColumns").and_then(Value::as_array) {
        for col in fixed_cols {
            if let Some(runs) = col
                .pointer("/musicResponsiveListItemFixedColumnRenderer/text/runs")
                .and_then(Value::as_array)
            {
                all_secondary_runs.extend(runs.iter().cloned());
            }
        }
    }

    let (artists, album, duration_secs, secondary_parts) = parse_runs_metadata(&all_secondary_runs);
    let thumbnail_url = extract_best_thumbnail(r)
        .or_else(|| fallback_thumb.map(ToString::to_string));

    let video_id = r
        .pointer("/overlay/musicItemThumbnailOverlayRenderer/content/musicPlayButtonRenderer/playNavigationEndpoint/watchEndpoint/videoId")
        .and_then(Value::as_str)
        .or_else(|| r.pointer("/playlistItemData/videoId").and_then(Value::as_str))
        .or_else(|| {
            title_col
                .pointer("/runs/0/navigationEndpoint/watchEndpoint/videoId")
                .and_then(Value::as_str)
        });

    if let Some(vid) = video_id {
        return Some(ShelfItem::Track(Track {
            video_id: vid.to_string(),
            title,
            artists,
            album,
            duration_secs,
            thumbnail_url,
            is_explicit: has_explicit_badge(r),
        }));
    }

    // Otherwise check navigationEndpoint for Album / Playlist / Artist
    let nav = r
        .get("navigationEndpoint")
        .or_else(|| title_col.pointer("/runs/0/navigationEndpoint"))?;
    let browse_id = nav.pointer("/browseEndpoint/browseId").and_then(Value::as_str)?;
    let page_type = nav
        .pointer("/browseEndpoint/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType")
        .and_then(Value::as_str)
        .unwrap_or("");

    let subtitle = secondary_parts.join(" · ");
    if page_type == "MUSIC_PAGE_TYPE_ALBUM" || browse_id.starts_with("MPREb_") {
        Some(ShelfItem::Album {
            browse_id: browse_id.to_string(),
            title,
            subtitle,
            thumbnail_url,
        })
    } else if page_type == "MUSIC_PAGE_TYPE_ARTIST"
        || page_type == "MUSIC_PAGE_TYPE_USER_CHANNEL"
        || browse_id.starts_with("UC")
    {
        Some(ShelfItem::Artist {
            browse_id: browse_id.to_string(),
            name: title,
            subtitle,
            thumbnail_url,
        })
    } else {
        Some(ShelfItem::Playlist {
            browse_id: browse_id.to_string(),
            title,
            subtitle,
            thumbnail_url,
        })
    }
}

/// Parses a `musicTwoRowItemRenderer` (used in Home & Search carousels).
pub fn parse_two_row_item(item: &Value) -> Option<ShelfItem> {
    let r = item.get("musicTwoRowItemRenderer").unwrap_or(item);
    let title = r.get("title").and_then(extract_runs_text)?;
    let thumbnail_url = extract_best_thumbnail(r);
    let subtitle_runs = r
        .pointer("/subtitle/runs")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let subtitle_text = r.get("subtitle").and_then(extract_runs_text).unwrap_or_default();

    let nav = r.get("navigationEndpoint")?;
    if let Some(vid) = nav.pointer("/watchEndpoint/videoId").and_then(Value::as_str) {
        let (artists, album, duration_secs, _) = parse_runs_metadata(&subtitle_runs);
        return Some(ShelfItem::Track(Track {
            video_id: vid.to_string(),
            title,
            artists,
            album,
            duration_secs,
            thumbnail_url,
            is_explicit: has_explicit_badge(r),
        }));
    }

    let browse_id = nav.pointer("/browseEndpoint/browseId").and_then(Value::as_str)?;
    let page_type = nav
        .pointer("/browseEndpoint/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType")
        .and_then(Value::as_str)
        .unwrap_or("");

    if page_type == "MUSIC_PAGE_TYPE_ALBUM" || browse_id.starts_with("MPREb_") {
        Some(ShelfItem::Album {
            browse_id: browse_id.to_string(),
            title,
            subtitle: subtitle_text,
            thumbnail_url,
        })
    } else if page_type == "MUSIC_PAGE_TYPE_ARTIST"
        || page_type == "MUSIC_PAGE_TYPE_USER_CHANNEL"
        || browse_id.starts_with("UC")
    {
        Some(ShelfItem::Artist {
            browse_id: browse_id.to_string(),
            name: title,
            subtitle: subtitle_text,
            thumbnail_url,
        })
    } else {
        Some(ShelfItem::Playlist {
            browse_id: browse_id.to_string(),
            title,
            subtitle: subtitle_text,
            thumbnail_url,
        })
    }
}

/// Parses a `playlistPanelVideoRenderer` (used in `/next` radio & queue).
pub fn parse_playlist_panel_video(item: &Value) -> Option<Track> {
    let r = item.get("playlistPanelVideoRenderer").unwrap_or(item);
    let video_id = r
        .get("videoId")
        .and_then(Value::as_str)
        .or_else(|| r.pointer("/navigationEndpoint/watchEndpoint/videoId").and_then(Value::as_str))?;
    let title = r.get("title").and_then(extract_runs_text)?;
    let long_byline = r
        .pointer("/longBylineText/runs")
        .or_else(|| r.pointer("/shortBylineText/runs"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let (artists, album, _, _) = parse_runs_metadata(&long_byline);
    let duration_secs = r
        .get("lengthText")
        .and_then(extract_runs_text)
        .and_then(|s| parse_duration_secs(&s));
    let thumbnail_url = extract_best_thumbnail(r);

    Some(Track {
        video_id: video_id.to_string(),
        title,
        artists,
        album,
        duration_secs,
        thumbnail_url,
        is_explicit: has_explicit_badge(r),
    })
}

/// Extracts Home / Explore shelves from a `/browse` response.
pub fn parse_home_sections(root: &Value) -> Vec<HomeSection> {
    let mut sections = Vec::new();
    let Some(contents) = root
        .pointer("/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents")
        .and_then(Value::as_array)
    else {
        return sections;
    };

    for entry in contents {
        if let Some(carousel) = entry
            .get("musicCarouselShelfRenderer")
            .or_else(|| entry.get("musicImmersiveCarouselShelfRenderer"))
        {
            let title = carousel
                .pointer("/header/musicCarouselShelfBasicHeaderRenderer/title")
                .or_else(|| carousel.pointer("/header/musicImmersiveCarouselShelfBasicHeaderRenderer/title"))
                .and_then(extract_runs_text)
                .unwrap_or_else(|| "Discover".to_string());
            let items = carousel
                .get("contents")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|it| {
                            if it.get("musicTwoRowItemRenderer").is_some() {
                                parse_two_row_item(it)
                            } else if it.get("musicResponsiveListItemRenderer").is_some() {
                                parse_responsive_list_item(it, None)
                            } else {
                                None
                            }
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            if !items.is_empty() {
                sections.push(HomeSection { title, items });
            }
        } else if let Some(shelf) = entry.get("musicShelfRenderer") {
            let title = shelf
                .get("title")
                .and_then(extract_runs_text)
                .unwrap_or_else(|| "Highlights".to_string());
            let items = shelf
                .get("contents")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|it| parse_responsive_list_item(it, None))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            if !items.is_empty() {
                sections.push(HomeSection { title, items });
            }
        }
    }
    sections
}

/// Parses `/search` response into categorized `SearchResults`.
pub fn parse_search_results(root: &Value) -> SearchResults {
    let mut out = SearchResults::default();
    let Some(contents) = root
        .pointer("/contents/tabbedSearchResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents")
        .and_then(Value::as_array)
    else {
        return out;
    };

    for section in contents {
        if let Some(card) = section.get("musicCardShelfRenderer") {
            let title = card.get("title").and_then(extract_runs_text);
            let thumb = extract_best_thumbnail(card);
            let subtitle_runs = card
                .pointer("/subtitle/runs")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let (artists, album, duration_secs, _) = parse_runs_metadata(&subtitle_runs);
            if let (Some(title), Some(vid)) = (
                title,
                card.pointer("/onTap/watchEndpoint/videoId").and_then(Value::as_str),
            ) {
                out.tracks.push(Track {
                    video_id: vid.to_string(),
                    title,
                    artists,
                    album,
                    duration_secs,
                    thumbnail_url: thumb,
                    is_explicit: false,
                });
            }
            if let Some(card_items) = card.get("contents").and_then(Value::as_array) {
                for item in card_items {
                    if let Some(parsed) = parse_responsive_list_item(item, None) {
                        push_shelf_item_to_search(&mut out, parsed);
                    }
                }
            }
        } else if let Some(shelf) = section.get("musicShelfRenderer") {
            if let Some(items) = shelf.get("contents").and_then(Value::as_array) {
                for item in items {
                    if let Some(parsed) = parse_responsive_list_item(item, None) {
                        push_shelf_item_to_search(&mut out, parsed);
                    }
                }
            }
        }
    }

    out
}

fn push_shelf_item_to_search(out: &mut SearchResults, item: ShelfItem) {
    match item {
        ShelfItem::Track(t) => out.tracks.push(t),
        item @ ShelfItem::Album { .. } => out.albums.push(item),
        item @ ShelfItem::Artist { .. } => out.artists.push(item),
        item @ ShelfItem::Playlist { .. } => out.playlists.push(item),
    }
}

fn push_unique_shelf_item(out: &mut Vec<ShelfItem>, seen: &mut std::collections::HashSet<String>, item: ShelfItem) {
    let key = match &item {
        ShelfItem::Track(t) => format!("t:{}", t.video_id),
        ShelfItem::Album { browse_id, .. } => format!("b:{browse_id}"),
        ShelfItem::Playlist { browse_id, title, .. } => {
            if browse_id.trim().is_empty()
                || title.eq_ignore_ascii_case("New playlist")
            {
                return;
            }
            format!("b:{browse_id}")
        }
        ShelfItem::Artist { browse_id, .. } => format!("b:{browse_id}"),
    };
    if seen.insert(key) {
        out.push(item);
    }
}

fn collect_grid_or_shelf_entries(
    node: &Value,
    out: &mut Vec<ShelfItem>,
    seen: &mut std::collections::HashSet<String>,
) {
    if let Some(items) = node.pointer("/gridRenderer/items").and_then(Value::as_array) {
        for it in items {
            let parsed = if it.get("musicTwoRowItemRenderer").is_some() {
                parse_two_row_item(it)
            } else {
                parse_responsive_list_item(it, None)
            };
            if let Some(p) = parsed {
                push_unique_shelf_item(out, seen, p);
            }
        }
    }
    if let Some(contents) = node
        .pointer("/musicShelfRenderer/contents")
        .or_else(|| node.pointer("/musicPlaylistShelfRenderer/contents"))
        .and_then(Value::as_array)
    {
        for it in contents {
            if let Some(p) = parse_responsive_list_item(it, None) {
                push_unique_shelf_item(out, seen, p);
            }
        }
    }
    if let Some(contents) = node
        .pointer("/musicCarouselShelfRenderer/contents")
        .and_then(Value::as_array)
    {
        for it in contents {
            let parsed = if it.get("musicTwoRowItemRenderer").is_some() {
                parse_two_row_item(it)
            } else {
                parse_responsive_list_item(it, None)
            };
            if let Some(p) = parsed {
                push_unique_shelf_item(out, seen, p);
            }
        }
    }
    if let Some(sec_items) = node
        .pointer("/itemSectionRenderer/contents")
        .and_then(Value::as_array)
    {
        for sub in sec_items {
            collect_grid_or_shelf_entries(sub, out, seen);
        }
    }
}

/// Parses YTM Library `/browse` responses (playlists, albums, artists, history) across grid & shelf renderers.
pub fn parse_library_items(root: &Value) -> Vec<ShelfItem> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();

    let sections = root
        .pointer("/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents")
        .or_else(|| root.pointer("/contents/sectionListRenderer/contents"))
        .or_else(|| root.pointer("/contents/twoColumnBrowseResultsRenderer/secondaryContents/sectionListRenderer/contents"))
        .and_then(Value::as_array);

    if let Some(arr) = sections {
        for sec in arr {
            collect_grid_or_shelf_entries(sec, &mut out, &mut seen);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_duration_formats() {
        assert_eq!(parse_duration_secs("3:45"), Some(225));
        assert_eq!(parse_duration_secs("1:02:15"), Some(3735));
        assert_eq!(parse_duration_secs("Song"), None);
    }

    #[test]
    fn upgrades_small_ytm_thumbnail() {
        let u = "https://lh3.googleusercontent.com/abc=w60-h60-l90-rj";
        assert_eq!(
            upgrade_thumbnail_url(u),
            "https://lh3.googleusercontent.com/abc=w544-h544-l90-rj"
        );
    }

    #[test]
    fn parses_home_and_search_renderers() {
        let home_json = json!({
            "contents": {
                "singleColumnBrowseResultsRenderer": {
                    "tabs": [{
                        "tabRenderer": {
                            "content": {
                                "sectionListRenderer": {
                                    "contents": [{
                                        "musicCarouselShelfRenderer": {
                                            "header": {
                                                "musicCarouselShelfBasicHeaderRenderer": {
                                                    "title": { "runs": [{ "text": "Quick picks" }] }
                                                }
                                            },
                                            "contents": [{
                                                "musicResponsiveListItemRenderer": {
                                                    "overlay": {
                                                        "musicItemThumbnailOverlayRenderer": {
                                                            "content": {
                                                                "musicPlayButtonRenderer": {
                                                                    "playNavigationEndpoint": {
                                                                        "watchEndpoint": { "videoId": "dQw4w9WgXcQ" }
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    },
                                                    "thumbnail": {
                                                        "musicThumbnailRenderer": {
                                                            "thumbnail": {
                                                                "thumbnails": [{ "url": "https://lh3.googleusercontent.com/x=w120-h120-l90-rj", "width": 120 }]
                                                            }
                                                        }
                                                    },
                                                    "flexColumns": [
                                                        {
                                                            "musicResponsiveListItemFlexColumnRenderer": {
                                                                "text": { "runs": [{ "text": "Never Gonna Give You Up" }] }
                                                            }
                                                        },
                                                        {
                                                            "musicResponsiveListItemFlexColumnRenderer": {
                                                                "text": {
                                                                    "runs": [
                                                                        { "text": "Rick Astley", "navigationEndpoint": { "browseEndpoint": { "browseId": "UC123" } } },
                                                                        { "text": " • " },
                                                                        { "text": "3:33" }
                                                                    ]
                                                                }
                                                            }
                                                        }
                                                    ]
                                                }
                                            }]
                                        }
                                    }]
                                }
                            }
                        }
                    }]
                }
            }
        });

        let sections = parse_home_sections(&home_json);
        assert_eq!(sections.len(), 1);
        assert_eq!(sections[0].title, "Quick picks");
        match &sections[0].items[0] {
            ShelfItem::Track(t) => {
                assert_eq!(t.video_id, "dQw4w9WgXcQ");
                assert_eq!(t.title, "Never Gonna Give You Up");
                assert_eq!(t.artist_display(), "Rick Astley");
                assert_eq!(t.duration_secs, Some(213));
                assert!(t.thumbnail_url.as_deref().unwrap().contains("w544-h544"));
            }
            other => panic!("unexpected shelf item: {other:?}"),
        }
    }

    #[test]
    fn parses_library_grid_and_shelf_items() {
        let lib_json = json!({
            "contents": {
                "singleColumnBrowseResultsRenderer": {
                    "tabs": [{
                        "tabRenderer": {
                            "content": {
                                "sectionListRenderer": {
                                    "contents": [
                                        {
                                            "itemSectionRenderer": {
                                                "contents": [{
                                                    "gridRenderer": {
                                                        "items": [
                                                            {
                                                                "musicTwoRowItemRenderer": {
                                                                    "title": { "runs": [{ "text": "New playlist" }] },
                                                                    "subtitle": { "runs": [{ "text": "Create" }] },
                                                                    "navigationEndpoint": { "browseEndpoint": { "browseId": "" } }
                                                                }
                                                            },
                                                            {
                                                                "musicTwoRowItemRenderer": {
                                                                    "title": { "runs": [{ "text": "Midnight Synth" }] },
                                                                    "subtitle": { "runs": [{ "text": "Playlist · 42 songs" }] },
                                                                    "navigationEndpoint": { "browseEndpoint": { "browseId": "VLPL123" } }
                                                                }
                                                            }
                                                        ]
                                                    }
                                                }]
                                            }
                                        },
                                        {
                                            "musicShelfRenderer": {
                                                "contents": [{
                                                    "musicResponsiveListItemRenderer": {
                                                        "overlay": {
                                                            "musicItemThumbnailOverlayRenderer": {
                                                                "content": {
                                                                    "musicPlayButtonRenderer": {
                                                                        "playNavigationEndpoint": {
                                                                            "watchEndpoint": { "videoId": "vid_hist_1" }
                                                                        }
                                                                    }
                                                                }
                                                            }
                                                        },
                                                        "flexColumns": [
                                                            { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Resonance" }] } } },
                                                            { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "HOME" }, { "text": "3:32" }] } } }
                                                        ]
                                                    }
                                                }]
                                            }
                                        }
                                    ]
                                }
                            }
                        }
                    }]
                }
            }
        });

        let items = parse_library_items(&lib_json);
        assert_eq!(items.len(), 2);
        match &items[0] {
            ShelfItem::Playlist { browse_id, title, .. } => {
                assert_eq!(browse_id, "VLPL123");
                assert_eq!(title, "Midnight Synth");
            }
            other => panic!("expected playlist, got {other:?}"),
        }
        match &items[1] {
            ShelfItem::Track(t) => assert_eq!(t.video_id, "vid_hist_1"),
            other => panic!("expected track, got {other:?}"),
        }
    }
}
