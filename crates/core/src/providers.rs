use crate::{
    model::{CatalogBook, Media, MediaKind, Station, stable_id},
    network::{text_limited, validate_url},
};
use anyhow::{Result, bail};
use serde::Deserialize;

#[derive(Clone, Debug, Default)]
pub struct RadioFilters {
    pub name: String,
    pub country: String,
    pub tag: String,
    pub language: String,
    pub codec: String,
    pub min_bitrate: u32,
    pub order: RadioOrder,
}
#[derive(Clone, Copy, Debug, Default)]
pub enum RadioOrder {
    #[default]
    Votes,
    Trending,
    Clicks,
    Bitrate,
    Name,
}
impl RadioOrder {
    fn query(self) -> (&'static str, &'static str) {
        match self {
            Self::Votes => ("votes", "true"),
            Self::Trending => ("clicktrend", "true"),
            Self::Clicks => ("clickcount", "true"),
            Self::Bitrate => ("bitrate", "true"),
            Self::Name => ("name", "false"),
        }
    }
}
#[derive(Clone)]
pub struct Providers {
    pub client: reqwest::Client,
}
impl Providers {
    pub fn new() -> Result<Self> {
        Ok(Self {
            client: crate::network::client(false)?,
        })
    }
    pub async fn radio_search(&self, name: &str, country: &str, tag: &str) -> Result<Vec<Station>> {
        self.radio_filtered(&RadioFilters {
            name: name.into(),
            country: country.into(),
            tag: tag.into(),
            ..Default::default()
        })
        .await
    }
    pub async fn radio_trending(&self) -> Result<Vec<Station>> {
        self.radio_filtered(&RadioFilters {
            order: RadioOrder::Trending,
            ..Default::default()
        })
        .await
    }
    pub async fn radio_filtered(&self, filters: &RadioFilters) -> Result<Vec<Station>> {
        let (order, reverse) = filters.order.query();
        let mut last = None;
        for host in [
            "de1.api.radio-browser.info",
            "nl1.api.radio-browser.info",
            "at1.api.radio-browser.info",
        ] {
            let mut req = self
                .client
                .get(format!("https://{host}/json/stations/search"))
                .query(&[
                    ("limit", "100"),
                    ("hidebroken", "true"),
                    ("order", order),
                    ("reverse", reverse),
                ]);
            for (key, value) in [
                ("name", filters.name.as_str()),
                ("country", filters.country.as_str()),
                ("tag", filters.tag.as_str()),
                ("language", filters.language.as_str()),
                ("codec", filters.codec.as_str()),
            ] {
                if !value.trim().is_empty() {
                    req = req.query(&[(key, value.trim())]);
                }
            }
            if filters.min_bitrate > 0 {
                req = req.query(&[("bitrateMin", filters.min_bitrate)]);
            }
            let response = req.send().await;
            match response {
                Ok(r) if r.status().is_success() => {
                    let raw: Vec<RadioRecord> =
                        crate::network::json_limited(r, 8 * 1024 * 1024).await?;
                    return Ok(raw
                        .into_iter()
                        .filter(|s| validate_url(&s.url_resolved, false).is_ok())
                        .map(|s| Station {
                            id: format!("radio-browser:{}", s.stationuuid),
                            name: s.name,
                            url: s.url_resolved,
                            country: s.country,
                            language: s.language,
                            tags: s.tags,
                            logo: (!s.favicon.is_empty()).then_some(s.favicon),
                            custom: false,
                            favorite: false,
                        })
                        .collect());
                }
                Ok(r) => last = Some(format!("Radio directory: HTTP {}", r.status())),
                Err(e) => last = Some(e.to_string()),
            }
        }
        bail!(
            "{}",
            last.unwrap_or_else(|| "Radio directory unavailable".into())
        )
    }
    pub async fn radio(&self, search: &str) -> Result<Vec<Station>> {
        let s = search.trim();
        if let Some(country) = s.strip_prefix("country:") {
            self.radio_search("", country, "").await
        } else if let Some(tag) = s.strip_prefix("tag:") {
            self.radio_search("", "", tag).await
        } else {
            self.radio_search(s, "", "").await
        }
    }
    pub async fn radio_countries(&self) -> Result<Vec<(String, u64)>> {
        let mut last = None;
        for host in [
            "de1.api.radio-browser.info",
            "nl1.api.radio-browser.info",
            "at1.api.radio-browser.info",
        ] {
            let response = self
                .client
                .get(format!("https://{host}/json/countries"))
                .query(&[
                    ("order", "stationcount"),
                    ("reverse", "true"),
                    ("limit", "100"),
                ])
                .send()
                .await;
            match response {
                Ok(r) if r.status().is_success() => {
                    let raw: Vec<RadioCountRecord> =
                        crate::network::json_limited(r, 8 * 1024 * 1024).await?;
                    return Ok(raw
                        .into_iter()
                        .filter(|c| !c.name.trim().is_empty())
                        .map(|c| (c.name, c.stationcount))
                        .collect());
                }
                Ok(r) => last = Some(format!("Radio countries: HTTP {}", r.status())),
                Err(e) => last = Some(e.to_string()),
            }
        }
        bail!(
            "{}",
            last.unwrap_or_else(|| "Radio directory unavailable".into())
        )
    }
    pub async fn radio_tags(&self) -> Result<Vec<(String, u64)>> {
        let mut last = None;
        for host in [
            "de1.api.radio-browser.info",
            "nl1.api.radio-browser.info",
            "at1.api.radio-browser.info",
        ] {
            let response = self
                .client
                .get(format!("https://{host}/json/tags"))
                .query(&[
                    ("order", "stationcount"),
                    ("reverse", "true"),
                    ("limit", "100"),
                ])
                .send()
                .await;
            match response {
                Ok(r) if r.status().is_success() => {
                    let raw: Vec<RadioCountRecord> =
                        crate::network::json_limited(r, 8 * 1024 * 1024).await?;
                    return Ok(raw
                        .into_iter()
                        .filter(|t| !t.name.trim().is_empty())
                        .map(|t| (t.name, t.stationcount))
                        .collect());
                }
                Ok(r) => last = Some(format!("Radio tags: HTTP {}", r.status())),
                Err(e) => last = Some(e.to_string()),
            }
        }
        bail!(
            "{}",
            last.unwrap_or_else(|| "Radio directory unavailable".into())
        )
    }
    pub async fn books(&self, search: &str) -> Result<Vec<CatalogBook>> {
        let mut url = url::Url::parse("https://librivox.org/api/feed/audiobooks/")?;
        url.query_pairs_mut().extend_pairs([
            ("format", "json"),
            ("limit", "50"),
            ("coverart", "1"),
            ("sort_order", "desc"),
            ("sort_field", "date_catalog"),
        ]);
        let s = search.trim();
        if let Some(genre_id) = s.strip_prefix("genre:") {
            url.query_pairs_mut().append_pair("genre", genre_id.trim());
        } else if let Some(author) = s.strip_prefix("author:") {
            url.query_pairs_mut().append_pair("author", author.trim());
        } else if !s.is_empty() {
            url.query_pairs_mut()
                .append_pair("title", &format!("^{}", s));
        }
        let r = self.client.get(url).send().await?.error_for_status()?;
        let catalog: BookResponse = crate::network::json_limited(r, 8 * 1024 * 1024).await?;
        Ok(catalog
            .books
            .into_iter()
            .filter(|b| validate_url(&b.url_rss, false).is_ok())
            .map(|b| CatalogBook {
                id: b.id,
                title: b.title,
                author: b
                    .authors
                    .into_iter()
                    .map(|a| {
                        format!("{} {}", a.first_name, a.last_name)
                            .trim()
                            .to_owned()
                    })
                    .collect::<Vec<_>>()
                    .join(", "),
                language: b.language,
                feed_url: b.url_rss,
                cover: b.coverart_jpg,
            })
            .collect())
    }
    pub async fn feed(&self, url: &str, kind: MediaKind) -> Result<(String, Vec<Media>)> {
        let bytes = text_limited(&self.client, url, 4 * 1024 * 1024).await?;
        parse_feed(&bytes, url, kind)
    }
    pub async fn podcast_chapters(
        &self,
        feed: &str,
        enclosure: &str,
    ) -> Result<Vec<crate::library::EmbeddedChapter>> {
        let bytes = text_limited(&self.client, feed, 4 * 1024 * 1024).await?;
        let url = podcast_chapter_url(&bytes, feed, enclosure)?
            .ok_or_else(|| anyhow::anyhow!("This episode does not publish a chapters URL"))?;
        let bytes = text_limited(&self.client, &url, 1024 * 1024).await?;
        parse_podcast_chapters(&bytes)
    }
    pub async fn podcasts(&self, search: &str) -> Result<Vec<CatalogBook>> {
        let term = if search.trim().is_empty() {
            "podcast"
        } else {
            search.trim()
        };
        let mut url = url::Url::parse("https://itunes.apple.com/search")?;
        url.query_pairs_mut().extend_pairs([
            ("term", term),
            ("media", "podcast"),
            ("entity", "podcast"),
            ("limit", "50"),
        ]);
        if let Some(id) = podcast_genre_id(search.trim()) {
            url.query_pairs_mut().append_pair("genreId", id);
        }
        let data: serde_json::Value = serde_json::from_slice(
            &text_limited(&self.client, url.as_str(), 4 * 1024 * 1024).await?,
        )?;
        Ok(data["results"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| {
                let feed = p["feedUrl"].as_str()?;
                validate_url(feed, false).ok()?;
                Some(CatalogBook {
                    id: stable_id("podcast-directory", feed),
                    title: p["collectionName"].as_str().unwrap_or("Podcast").into(),
                    author: p["artistName"].as_str().unwrap_or("").into(),
                    language: "Podcast".into(),
                    feed_url: feed.into(),
                    cover: p["artworkUrl600"]
                        .as_str()
                        .or_else(|| p["artworkUrl100"].as_str())
                        .map(str::to_owned),
                })
            })
            .collect())
    }
    /// Resolve chart IDs through Apple's lookup API to obtain subscribable RSS URLs.
    pub async fn podcast_chart(&self, country: &str) -> Result<Vec<CatalogBook>> {
        if country.len() != 2 || !country.bytes().all(|c| c.is_ascii_lowercase()) {
            bail!("Use a two-letter lowercase country code");
        }
        let chart = format!(
            "https://rss.marketingtools.apple.com/api/v2/{country}/podcasts/top/50/podcasts.json"
        );
        let bytes = text_limited(&self.client, &chart, 2 * 1024 * 1024).await?;
        let data: serde_json::Value = serde_json::from_slice(&bytes)?;
        let ids = data["feed"]["results"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| row["id"].as_str())
            .take(50)
            .map(str::to_owned)
            .collect::<Vec<_>>();
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut url = url::Url::parse("https://itunes.apple.com/lookup")?;
        url.query_pairs_mut().extend_pairs([
            ("id", ids.join(",")),
            ("country", country.to_owned()),
            ("entity", "podcast".to_owned()),
        ]);
        let bytes = text_limited(&self.client, url.as_str(), 4 * 1024 * 1024).await?;
        let data: serde_json::Value = serde_json::from_slice(&bytes)?;
        let mut by_id = std::collections::HashMap::new();
        for row in data["results"].as_array().into_iter().flatten() {
            let Some(id) = row["collectionId"]
                .as_u64()
                .or_else(|| row["trackId"].as_u64())
            else {
                continue;
            };
            let Some(feed) = row["feedUrl"].as_str() else {
                continue;
            };
            if validate_url(feed, false).is_err() {
                continue;
            }
            by_id.insert(
                id.to_string(),
                CatalogBook {
                    id: stable_id("podcast-directory", feed),
                    title: row["collectionName"].as_str().unwrap_or("Podcast").into(),
                    author: row["artistName"].as_str().unwrap_or("").into(),
                    language: "Podcast".into(),
                    feed_url: feed.into(),
                    cover: row["artworkUrl600"]
                        .as_str()
                        .or_else(|| row["artworkUrl100"].as_str())
                        .map(str::to_owned),
                },
            );
        }
        Ok(ids.into_iter().filter_map(|id| by_id.remove(&id)).collect())
    }
    pub async fn lyrics(&self, m: &Media) -> Result<String> {
        if m.artist.trim().is_empty() {
            bail!("Artist metadata is required for matching lyrics");
        }
        let r = self
            .client
            .get("https://lrclib.net/api/get")
            .query(&[
                ("track_name", m.title.as_str()),
                ("artist_name", m.artist.as_str()),
                ("album_name", m.album.as_str()),
                ("duration", &(m.duration_ms / 1000).to_string()),
            ])
            .send()
            .await?
            .error_for_status()?;
        let r: Lyrics = crate::network::json_limited(r, 8 * 1024 * 1024).await?;
        r.synced_lyrics
            .or(r.plain_lyrics)
            .ok_or_else(|| anyhow::anyhow!("No lyrics available for this recording"))
    }
}
#[derive(Deserialize)]
struct RadioRecord {
    stationuuid: String,
    name: String,
    url_resolved: String,
    #[serde(default)]
    country: String,
    #[serde(default)]
    language: String,
    #[serde(default)]
    tags: String,
    #[serde(default)]
    favicon: String,
}
#[derive(Deserialize)]
struct RadioCountRecord {
    name: String,
    #[serde(default)]
    stationcount: u64,
}

pub fn book_genres() -> &'static [(&'static str, &'static str)] {
    &[
        ("20", "Literary Fiction"),
        ("1", "Action & Adventure"),
        ("4", "Children's Fiction"),
        ("6", "Crime & Mystery"),
        ("16", "Historical Fiction"),
        ("25", "Poetry"),
        ("27", "Romance"),
        ("30", "Science Fiction"),
        ("31", "Short Stories"),
        ("32", "Suspense & Thrillers"),
        ("56", "Biography & Autobiography"),
        ("67", "History"),
        ("79", "Philosophy"),
        ("84", "Science"),
        ("87", "Travel & Exploration"),
        ("101", "Humor"),
        ("107", "Mythology & Fairy Tales"),
        ("123", "Plays & Drama"),
    ]
}

fn podcast_genre_id(name: &str) -> Option<&'static str> {
    match name {
        "Arts" => Some("1301"),
        "Business" => Some("1321"),
        "Comedy" => Some("1303"),
        "Education" => Some("1304"),
        "Fiction" => Some("1483"),
        "Health & Fitness" => Some("1512"),
        "History" => Some("1487"),
        "Kids & Family" => Some("1305"),
        "Music" => Some("1310"),
        "News" => Some("1489"),
        "Science" => Some("1533"),
        "Society & Culture" => Some("1324"),
        "Sports" => Some("1545"),
        "Technology" => Some("1318"),
        "True Crime" => Some("1488"),
        "TV & Film" => Some("1309"),
        _ => None,
    }
}
pub fn podcast_genres() -> &'static [&'static str] {
    &[
        "News",
        "Technology",
        "Comedy",
        "True Crime",
        "Business",
        "Science",
        "History",
        "Sports",
        "Health & Fitness",
        "Society & Culture",
        "Arts",
        "Education",
        "Music",
        "Fiction",
        "Kids & Family",
        "TV & Film",
    ]
}
#[derive(Deserialize)]
struct BookResponse {
    #[serde(default)]
    books: Vec<BookRecord>,
}
#[derive(Deserialize)]
struct BookRecord {
    id: String,
    title: String,
    #[serde(default)]
    authors: Vec<Author>,
    #[serde(default)]
    language: String,
    url_rss: String,
    #[serde(default)]
    coverart_jpg: Option<String>,
}
#[derive(Deserialize)]
struct Author {
    #[serde(default)]
    first_name: String,
    #[serde(default)]
    last_name: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Lyrics {
    synced_lyrics: Option<String>,
    plain_lyrics: Option<String>,
}

pub fn parse_feed(bytes: &[u8], url: &str, kind: MediaKind) -> Result<(String, Vec<Media>)> {
    let feed = feed_rs::parser::parse(bytes)?;
    let title = feed
        .title
        .as_ref()
        .map(|s| s.content.clone())
        .unwrap_or_else(|| "Audio feed".into());
    let group = stable_id("feed", url);
    let art = feed.logo.or(feed.icon).map(|i| i.uri);
    let mut items = Vec::new();
    for (i, entry) in feed.entries.into_iter().enumerate() {
        let enclosure = entry
            .links
            .iter()
            .find(|l| l.rel.as_deref() == Some("enclosure"))
            .map(|l| l.href.clone())
            .or_else(|| {
                entry
                    .media
                    .iter()
                    .flat_map(|m| m.content.iter())
                    .find_map(|c| c.url.as_ref().map(|u| u.to_string()))
            });
        let Some(source) = enclosure else {
            continue;
        };
        if validate_url(&source, false).is_err() {
            continue;
        }
        let name = entry
            .title
            .map(|t| t.content)
            .unwrap_or_else(|| format!("Episode {}", i + 1));
        let mut m = Media::new(
            kind,
            if kind == MediaKind::Audiobook {
                "librivox"
            } else {
                "rss"
            },
            &source,
            &name,
        );
        m.id = stable_id(&group, &entry.id);
        m.group_id = group.clone();
        m.album = title.clone();
        m.artist = entry
            .authors
            .first()
            .and_then(|a| a.name.clone())
            .unwrap_or_default();
        m.artwork = art.clone();
        m.track_number = i as u32 + 1;
        m.duration_ms = entry
            .media
            .iter()
            .filter_map(|m| m.duration)
            .next()
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        items.push(m);
        if items.len() >= 500 {
            break;
        }
    }
    if items.is_empty() {
        bail!("This feed contains no playable audio enclosures");
    }
    Ok((title, items))
}

/// A provider must supply capabilities and explicit playback authorization.
/// There is intentionally no fabricated YouTube Music endpoint.
pub trait MusicProvider: Send + Sync {
    fn id(&self) -> &str;
    fn search<'a>(
        &'a self,
        query: &'a str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Vec<Media>>> + Send + 'a>>;
}

pub fn export_opml(feeds: &[(String, String, MediaKind)]) -> String {
    fn escape(s: &str) -> String {
        s.replace('&', "&amp;")
            .replace('"', "&quot;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    }
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><opml version=\"2.0\"><head><title>Auvemir subscriptions</title></head><body>",
    );
    for (url, title, kind) in feeds {
        if *kind == MediaKind::Podcast {
            out.push_str(&format!(
                "<outline type=\"rss\" text=\"{}\" xmlUrl=\"{}\"/>",
                escape(title),
                escape(url)
            ));
        }
    }
    out.push_str("</body></opml>");
    out
}
pub fn import_opml(text: &str) -> Result<Vec<String>> {
    let mut reader = quick_xml::Reader::from_str(text);
    let mut urls = Vec::new();
    loop {
        match reader.read_event()? {
            quick_xml::events::Event::Empty(e) | quick_xml::events::Event::Start(e)
                if e.name().as_ref() == "outline" =>
            {
                for a in e.attributes() {
                    let a = a?;
                    if a.key.as_ref() == "xmlUrl" {
                        let url = a
                            .normalized_value(quick_xml::XmlVersion::Implicit1_0)?
                            .into_owned();
                        validate_url(&url, false)?;
                        urls.push(url);
                    }
                }
            }
            quick_xml::events::Event::Eof => break,
            _ => {}
        }
    }
    urls.sort();
    urls.dedup();
    Ok(urls)
}

/// Find the chapter resource belonging to the selected enclosure in RSS or Atom.
pub fn podcast_chapter_url(bytes: &[u8], feed: &str, enclosure: &str) -> Result<Option<String>> {
    use quick_xml::events::Event;
    let base = url::Url::parse(feed)?;
    let wanted = url::Url::parse(enclosure)?;
    let mut reader = quick_xml::Reader::from_reader(bytes);
    let mut in_entry = false;
    let mut audio = None;
    let mut chapters = None;
    loop {
        let event = reader.read_event()?;
        match event {
            Event::Start(ref e) if matches!(e.local_name().as_ref(), "item" | "entry") => {
                in_entry = true;
                audio = None;
                chapters = None;
            }
            Event::Start(ref e) | Event::Empty(ref e) if in_entry => {
                let name = e.local_name();
                let mut url = None;
                let mut href = None;
                let mut rel = None;
                for attr in e.attributes() {
                    let attr = attr?;
                    let value = attr
                        .normalized_value(quick_xml::XmlVersion::Implicit1_0)?
                        .into_owned();
                    match attr.key.as_ref() {
                        "url" => url = Some(value),
                        "href" => href = Some(value),
                        "rel" => rel = Some(value),
                        _ => {}
                    }
                }
                if name.as_ref() == "enclosure" {
                    audio = url.and_then(|u| base.join(&u).ok());
                } else if name.as_ref() == "link" && rel.as_deref() == Some("enclosure") {
                    audio = href.and_then(|u| base.join(&u).ok());
                } else if name.as_ref() == "chapters" {
                    chapters = url.and_then(|u| base.join(&u).ok());
                }
            }
            Event::End(ref e)
                if in_entry && matches!(e.local_name().as_ref(), "item" | "entry") =>
            {
                if audio.as_ref() == Some(&wanted)
                    && let Some(url) = chapters
                {
                    validate_url(url.as_str(), false)?;
                    return Ok(Some(url.to_string()));
                }
                in_entry = false;
                audio = None;
                chapters = None;
            }
            Event::Eof => return Ok(None),
            _ => {}
        }
    }
}
pub fn parse_podcast_chapters(bytes: &[u8]) -> Result<Vec<crate::library::EmbeddedChapter>> {
    anyhow::ensure!(bytes.len() <= 1024 * 1024, "Chapter file exceeds 1 MiB");
    let data: serde_json::Value = serde_json::from_slice(bytes)?;
    let entries = data
        .get("chapters")
        .and_then(|v| v.as_array())
        .ok_or_else(|| anyhow::anyhow!("Invalid podcast chapter file"))?;
    let mut chapters = Vec::new();
    for entry in entries.iter().take(500) {
        let Some(time) = entry
            .get("startTime")
            .and_then(|v| v.as_f64().or_else(|| v.as_str()?.parse().ok()))
        else {
            continue;
        };
        if !time.is_finite() || !(0.0..=604800.0).contains(&time) {
            continue;
        }
        let title = entry
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .chars()
            .filter(|c| !c.is_control())
            .take(256)
            .collect();
        chapters.push(crate::library::EmbeddedChapter {
            title,
            position_ms: (time * 1000.) as u64,
        });
    }
    chapters.sort_by_key(|c| c.position_ms);
    chapters.dedup_by_key(|c| c.position_ms);
    Ok(chapters)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn radio_sort_orders_are_whitelisted() {
        assert_eq!(RadioOrder::Name.query(), ("name", "false"));
        assert_eq!(RadioOrder::Trending.query(), ("clicktrend", "true"));
        assert_eq!(RadioOrder::Bitrate.query(), ("bitrate", "true"));
    }

    #[test]
    fn test_genres_defined() {
        let books = book_genres();
        assert!(!books.is_empty());
        assert!(
            books
                .iter()
                .any(|(id, name)| *id == "30" && *name == "Science Fiction")
        );

        let podcasts = podcast_genres();
        assert!(!podcasts.is_empty());
        assert!(podcasts.contains(&"Technology"));
    }
}
