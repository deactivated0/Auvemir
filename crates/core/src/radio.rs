//! Portable custom-station playlists. Audio resources are never opened during import.
use crate::model::{Station, stable_id};
use anyhow::{Result, ensure};

pub fn parse_m3u(text: &str) -> Result<Vec<Station>> {
    ensure!(
        text.len() <= 8 * 1024 * 1024,
        "Radio playlist exceeds 8 MiB"
    );
    let mut stations = Vec::new();
    let mut name = None;
    for line in text
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Some(info) = line.strip_prefix("#EXTINF:") {
            name = info.split_once(',').map(|(_, name)| name.trim().to_owned());
        } else if !line.starts_with('#') {
            ensure!(line.len() <= 8192, "Station URL is too long");
            let url = crate::network::validate_url(line, true)?;
            let name = name
                .take()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| url.host_str().unwrap_or("Radio").to_owned());
            ensure!(name.len() <= 8192, "Station name is too long");
            ensure!(
                stations.len() < 10_000,
                "Radio playlist exceeds 10,000 stations"
            );
            stations.push(Station {
                id: format!("custom:{}", stable_id("import-radio", line)),
                name,
                url: line.to_owned(),
                country: String::new(),
                language: String::new(),
                tags: String::new(),
                logo: None,
                custom: true,
                favorite: false,
            });
        }
    }
    Ok(stations)
}
pub fn write_m3u(stations: &[Station]) -> String {
    let mut out = String::from("#EXTM3U\n");
    for station in stations {
        out.push_str("#EXTINF:-1,");
        out.push_str(&station.name.replace(['\r', '\n'], " "));
        out.push('\n');
        out.push_str(&station.url.replace(['\r', '\n'], ""));
        out.push('\n');
    }
    out
}

/// Resolve ordinary M3U and PLS playlists without following file URLs.
pub fn stream_candidates(text: &str, base: &url::Url, allow_local: bool) -> Result<Vec<url::Url>> {
    ensure!(text.len() <= 256 * 1024, "Stream playlist exceeds 256 KiB");
    ensure!(
        !text.lines().any(|line| line.trim().starts_with("#EXT-X-")),
        "HLS streams require an HLS-capable decoder"
    );
    let mut urls = Vec::new();
    for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
        let value = if line.to_ascii_lowercase().starts_with("file") && line.contains('=') {
            let (key, value) = line.split_once('=').unwrap();
            if !key[4..].chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            value.trim()
        } else if line.is_empty()
            || line.starts_with('#')
            || line.starts_with('[')
            || line.to_ascii_lowercase().starts_with("title")
            || line.to_ascii_lowercase().starts_with("length")
            || line.to_ascii_lowercase().starts_with("numberofentries=")
            || line.to_ascii_lowercase().starts_with("version=")
        {
            continue;
        } else {
            line
        };
        if let Ok(joined) = base.join(value)
            && let Ok(url) = crate::network::validate_url(joined.as_str(), allow_local)
            && !urls.contains(&url)
        {
            urls.push(url);
            if urls.len() == 32 {
                break;
            }
        }
    }
    ensure!(!urls.is_empty(), "Playlist has no supported audio URLs");
    Ok(urls)
}

pub async fn resolve_stream(
    client: &reqwest::Client,
    mut url: url::Url,
    allow_local: bool,
) -> Result<url::Url> {
    for _ in 0..3 {
        let path = url.path().to_ascii_lowercase();
        if !path.ends_with(".m3u") && !path.ends_with(".pls") && !path.ends_with(".m3u8") {
            return Ok(url);
        }
        let mut response = client.get(url.clone()).send().await?.error_for_status()?;
        let base = response.url().clone();
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            ensure!(
                chunk.len() <= (256 * 1024usize).saturating_sub(bytes.len()),
                "Stream playlist exceeds 256 KiB"
            );
            bytes.extend_from_slice(&chunk);
        }
        let text = String::from_utf8_lossy(&bytes);
        if text.lines().any(|line| line.trim().starts_with("#EXT-X-")) {
            return Ok(base);
        }
        let candidates = stream_candidates(&text, &base, allow_local)?;
        url = candidates.into_iter().next().unwrap();
    }
    anyhow::bail!("Stream playlist nesting is too deep")
}

/// Check an explicitly selected stream without starting playback.
pub async fn test_stream(input: &str) -> Result<String> {
    let url = crate::network::validate_url(input, true)?;
    let client = crate::network::client(true)?;
    let resolved = resolve_stream(&client, url, true).await?;
    let mut response = tokio::time::timeout(
        std::time::Duration::from_secs(15),
        client
            .get(resolved.clone())
            .header("Icy-MetaData", "1")
            .send(),
    )
    .await??
    .error_for_status()?;
    let codec = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("unknown content type")
        .to_owned();
    let bytes =
        tokio::time::timeout(std::time::Duration::from_secs(15), response.chunk()).await??;
    ensure!(
        bytes.is_some_and(|b| !b.is_empty()),
        "Stream returned no data"
    );
    Ok(format!(
        "Stream responded successfully ({codec}). Playback decoding has not been verified."
    ))
}
