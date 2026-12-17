//! Public YouTube Music catalog using the web client's InnerTube interface.
//! This unofficial interface can change without notice. No account cookies are sent.
use crate::{
    model::{Media, MediaKind},
    network,
    servers::{ServerFolder, ServerPage, Stream},
};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::collections::HashSet;

const ORIGIN: &str = "https://music.youtube.com";
// Public WEB_REMIX client key, also used by ytmusicapi. This is not an account credential.
const WEB_KEY: &str = "AIzaSyC9XL3ZjWddXya6X74dJoCTL-WEYFDNX30";
const LIMIT: usize = 8 * 1024 * 1024;

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 160
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}
fn video_id(id: &str) -> bool {
    id.len() == 11 && valid_id(id)
}
fn browse_id(id: &str) -> bool {
    valid_id(id)
        && (id.starts_with("UC")
            || id.starts_with("MPRE")
            || id.starts_with("VL")
            || id.starts_with("MPSP"))
}
async fn request(client: &reqwest::Client, endpoint: &str, mut body: Value) -> Result<Value> {
    body["context"] = json!({"client":{"clientName":"WEB_REMIX","clientVersion":"1.20261217.01.00","hl":"en","gl":"US"}});
    let response = client
        .post(format!("{ORIGIN}/youtubei/v1/{endpoint}"))
        .query(&[("key", WEB_KEY), ("prettyPrint", "false")])
        .header("Origin", ORIGIN)
        .json(&body)
        .send()
        .await
        .context("YouTube Music could not be reached")?;
    network::json_limited(response, LIMIT)
        .await
        .context("Invalid YouTube Music response")
}
fn text(v: &Value) -> String {
    v["runs"]
        .as_array()
        .map(|runs| {
            runs.iter()
                .filter_map(|r| r["text"].as_str())
                .collect::<String>()
        })
        .or_else(|| v["simpleText"].as_str().map(str::to_owned))
        .unwrap_or_default()
}
fn thumbnail(v: &Value) -> Option<String> {
    v.pointer("/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails")
        .or_else(|| v.pointer("/thumbnailRenderer/musicThumbnailRenderer/thumbnail/thumbnails"))
        .and_then(Value::as_array)
        .and_then(|a| a.iter().filter_map(|t| t["url"].as_str()).next_back())
        .filter(|u| network::validate_url(u, false).is_ok())
        .map(str::to_owned)
}
fn duration_ms(s: &str) -> Option<u64> {
    let parts: Vec<_> = s
        .split(':')
        .map(str::parse::<u64>)
        .collect::<Result<_, _>>()
        .ok()?;
    if !(2..=3).contains(&parts.len()) || parts.iter().skip(1).any(|n| *n >= 60) {
        return None;
    }
    parts
        .into_iter()
        .try_fold(0u64, |n, p| n.checked_mul(60)?.checked_add(p))?
        .checked_mul(1000)
}
fn first_run(v: &Value) -> Option<&Value> {
    v["runs"].as_array()?.first()
}
fn add_item(v: &Value, server: &str, out: &mut ServerPage, seen: &mut HashSet<String>) {
    let cols = v["flexColumns"].as_array();
    let title_text = cols
        .and_then(|c| c.first())
        .and_then(|c| c.pointer("/musicResponsiveListItemFlexColumnRenderer/text"))
        .unwrap_or(&v["title"]);
    let title = text(title_text);
    if title.is_empty() {
        return;
    }
    let subtitle = cols
        .and_then(|c| c.get(1))
        .and_then(|c| c.pointer("/musicResponsiveListItemFlexColumnRenderer/text"))
        .unwrap_or(&v["subtitle"]);
    let runs = subtitle["runs"].as_array();
    let category = first_run(subtitle)
        .and_then(|r| r["text"].as_str())
        .unwrap_or("");
    let endpoint = v
        .get("navigationEndpoint")
        .or_else(|| first_run(title_text).and_then(|r| r.get("navigationEndpoint")));
    let browse = endpoint
        .and_then(|e| e.pointer("/browseEndpoint/browseId"))
        .and_then(Value::as_str);
    let video = v
        .pointer("/playlistItemData/videoId")
        .and_then(Value::as_str)
        .or_else(|| {
            endpoint
                .and_then(|e| e.pointer("/watchEndpoint/videoId"))
                .and_then(Value::as_str)
        });
    if let Some(id) = video.filter(|id| video_id(id)) {
        if !seen.insert(format!("video:{id}")) {
            return;
        }
        let mut m = Media::new(
            MediaKind::OnlineMusic,
            &format!("server:{server}"),
            &format!("auvemir://server/{server}/{id}"),
            &title,
        );
        if let Some(runs) = runs {
            let artists: Vec<_> = runs
                .iter()
                .filter(|r| {
                    r.pointer("/navigationEndpoint/browseEndpoint/browseId")
                        .and_then(Value::as_str)
                        .is_some_and(|id| id.starts_with("UC"))
                })
                .filter_map(|r| r["text"].as_str())
                .collect();
            m.artist = artists.join(", ");
            if m.artist.is_empty() {
                m.artist = runs
                    .iter()
                    .skip(2)
                    .find_map(|r| {
                        r["text"]
                            .as_str()
                            .filter(|s| *s != " • " && duration_ms(s).is_none())
                    })
                    .unwrap_or("")
                    .into();
            }
            m.album = runs
                .iter()
                .find(|r| {
                    r.pointer("/navigationEndpoint/browseEndpoint/browseId")
                        .and_then(Value::as_str)
                        .is_some_and(|id| id.starts_with("MPRE"))
                })
                .and_then(|r| r["text"].as_str())
                .unwrap_or("")
                .into();
            m.duration_ms = runs
                .iter()
                .filter_map(|r| r["text"].as_str())
                .find_map(duration_ms)
                .unwrap_or(0);
        }
        if m.duration_ms == 0
            && let Some(cols) = v["fixedColumns"].as_array()
        {
            m.duration_ms = cols
                .iter()
                .filter_map(|c| c.pointer("/musicResponsiveListItemFixedColumnRenderer/text"))
                .map(text)
                .find_map(|s| duration_ms(&s))
                .unwrap_or(0);
        }
        m.artwork = thumbnail(v);
        out.items.push(m);
    } else if let Some(id) = browse.filter(|id| browse_id(id)) {
        if seen.insert(format!("browse:{id}")) {
            out.folders.push(ServerFolder {
                name: title,
                path: id.into(),
            });
        }
    } else if category == "Song" || category.is_empty() {
        // Some shelf renderers carry the watch endpoint on the play overlay.
        let id = v.pointer("/overlay/musicItemThumbnailOverlayRenderer/content/musicPlayButtonRenderer/playNavigationEndpoint/watchEndpoint/videoId")
            .and_then(Value::as_str);
        if let Some(id) = id.filter(|id| video_id(id))
            && seen.insert(format!("video:{id}"))
        {
            let mut m = Media::new(
                MediaKind::OnlineMusic,
                &format!("server:{server}"),
                &format!("auvemir://server/{server}/{id}"),
                &title,
            );
            m.artwork = thumbnail(v);
            out.items.push(m);
        }
    }
}
pub fn parse_page(value: &Value, server: &str) -> ServerPage {
    fn visit(
        v: &Value,
        server: &str,
        out: &mut ServerPage,
        seen: &mut HashSet<String>,
        depth: usize,
    ) {
        if depth > 48 || out.items.len() + out.folders.len() >= 100 {
            return;
        }
        if let Some(button) = v.get("musicNavigationButtonRenderer") {
            let title = text(&button["buttonText"]);
            let params = button
                .pointer("/clickCommand/browseEndpoint/params")
                .and_then(Value::as_str);
            if let Some(params) = params.filter(|p| {
                p.len() <= 1024
                    && p.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'=')
            }) && !title.is_empty()
                && seen.insert(format!("mood:{params}"))
            {
                out.folders.push(ServerFolder {
                    name: title,
                    path: format!("mood_{params}"),
                });
            }
            return;
        }
        if let Some(item) = v
            .get("musicResponsiveListItemRenderer")
            .or_else(|| v.get("musicTwoRowItemRenderer"))
        {
            add_item(item, server, out, seen);
            return;
        }
        match v {
            Value::Object(map) => {
                for child in map.values() {
                    visit(child, server, out, seen, depth + 1);
                }
            }
            Value::Array(array) => {
                for child in array {
                    visit(child, server, out, seen, depth + 1);
                }
            }
            _ => {}
        }
    }
    let mut page = ServerPage::default();
    visit(value, server, &mut page, &mut HashSet::new(), 0);
    page
}
pub fn region_code(region: &str) -> Option<String> {
    let code = region.trim().to_ascii_uppercase();
    (code.len() == 2 && code.bytes().all(|b| b.is_ascii_alphabetic())).then_some(code)
}

pub async fn page(
    server: &str,
    query: &str,
    browse: Option<&str>,
    region: &str,
) -> Result<ServerPage> {
    let client = network::client(false)?;
    let value = if let Some(id) = browse {
        if let Some(params) = id.strip_prefix("mood_") {
            anyhow::ensure!(
                !params.is_empty()
                    && params.len() <= 1024
                    && params
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'='),
                "Invalid genre"
            );
            request(
                &client,
                "browse",
                json!({"browseId":"FEmusic_moods_and_genres_category","params":params}),
            )
            .await?
        } else {
            anyhow::ensure!(browse_id(id), "Invalid YouTube Music browse ID");
            request(&client, "browse", json!({"browseId":id})).await?
        }
    } else if query.trim().is_empty() {
        let country = region_code(region).unwrap_or_else(|| "ZZ".into());
        request(
            &client,
            "browse",
            json!({"browseId":"FEmusic_charts","formData":{"selectedValues":[country]}}),
        )
        .await?
    } else if matches!(query, ":explore" | ":genres" | ":releases") {
        let browse_id = match query {
            ":genres" => "FEmusic_moods_and_genres",
            ":releases" => "FEmusic_new_releases_albums",
            _ => "FEmusic_explore",
        };
        request(&client, "browse", json!({"browseId":browse_id})).await?
    } else {
        let (kind, query) = query
            .split_once(':')
            .filter(|(kind, _)| matches!(*kind, "songs" | "albums" | "artists" | "playlists"))
            .unwrap_or(("songs", query));
        let param = match kind {
            "albums" => "IY",
            "artists" => "Ig",
            "playlists" => "Io",
            _ => "II",
        };
        request(
            &client,
            "search",
            json!({"query":query.trim(),"params":format!("EgWKAQ{param}AWoMEA4QChADEAQQCRAF")}),
        )
        .await?
    };
    let page = parse_page(&value, server);
    if page.items.is_empty() && page.folders.is_empty() {
        bail!("YouTube Music returned no public catalog results");
    }
    Ok(page)
}
pub async fn resolve(id: &str) -> Result<Stream> {
    anyhow::ensure!(video_id(id), "Invalid YouTube Music video ID");
    let client = network::client(false)?;
    let value = request(&client, "player", json!({"videoId":id})).await?;
    let status = value
        .pointer("/playabilityStatus/status")
        .and_then(Value::as_str)
        .unwrap_or("UNKNOWN");
    if status != "OK" {
        bail!(
            "YouTube Music does not permit playback here ({status}). Open https://music.youtube.com/watch?v={id} in YouTube Music"
        );
    }
    let url = value
        .pointer("/streamingData/adaptiveFormats")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|f| {
            f["mimeType"]
                .as_str()
                .is_some_and(|m| m.starts_with("audio/"))
        })
        .filter_map(|f| {
            f["url"]
                .as_str()
                .map(|u| (f["bitrate"].as_u64().unwrap_or(0), u))
        })
        .filter(|(_, u)| network::validate_url(u, false).is_ok())
        .max_by_key(|(rate, _)| *rate)
        .map(|(_, u)| u)
        .context("YouTube Music did not provide a directly playable audio stream")?;
    Ok(Stream {
        location: url.into(),
        client,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    #[ignore = "requires public YouTube Music network access"]
    async fn public_catalog_smoke() {
        for query in [
            "songs:Oasis",
            "albums:Oasis",
            "artists:Oasis",
            "playlists:Oasis",
            ":genres",
            ":releases",
            "",
        ] {
            let result = page("test", query, None, "ZZ").await;
            assert!(result.is_ok(), "{query}: {result:?}");
            let page = result.unwrap();
            assert!(!page.items.is_empty() || !page.folders.is_empty());
            if matches!(
                query,
                "albums:Oasis" | "artists:Oasis" | "playlists:Oasis" | ":genres"
            ) && let Some(folder) = page.folders.first()
            {
                let nested = super::page("test", "", Some(&folder.path), "ZZ")
                    .await
                    .unwrap_or_else(|e| panic!("{query} browse {}: {e}", folder.path));
                assert!(
                    !nested.items.is_empty() || !nested.folders.is_empty(),
                    "{query} browse"
                );
            }
        }
    }
    #[test]
    fn parses_catalog_and_validates_ids() {
        let value = json!({"contents":[{"musicResponsiveListItemRenderer":{
            "playlistItemData":{"videoId":"abcdefghijk"},
            "flexColumns":[
                {"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"Song title"}]}}},
                {"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[
                    {"text":"Song"},{"text":" • "},{"text":"Artist","navigationEndpoint":{"browseEndpoint":{"browseId":"UCabcdef"}}},
                    {"text":" • "},{"text":"3:42"}]}}}
            ]
        }}]});
        let page = parse_page(&value, "native");
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].artist, "Artist");
        assert_eq!(page.items[0].duration_ms, 222000);
        assert!(!browse_id("../../private"));
        assert_eq!(region_code(" iq ").as_deref(), Some("IQ"));
        assert!(region_code("../").is_none());
        assert!(!video_id("short"));
        assert_eq!(duration_ms("1:02:03"), Some(3723000));
        assert_eq!(duration_ms("2:99"), None);
    }
}
