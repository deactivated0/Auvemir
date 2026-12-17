//! HLS audio for public or explicitly configured radio URLs.
//! Playlist and segment requests use the application's validated HTTP client.
//! Optional FFmpeg receives bytes through a pipe and has no network protocols.
use anyhow::{Context, Result, ensure};
use rodio::Source;
use std::{
    io::{BufReader, Read},
    num::{NonZeroU16, NonZeroU32},
    process::{Child, ChildStdout, Command, Stdio},
    time::Duration,
};
use tokio::sync::mpsc;
use url::Url;

struct Playlist {
    variant: Option<Url>,
    sequence: u64,
    target: u64,
    init: Option<Url>,
    segments: Vec<Url>,
    ended: bool,
}
fn attribute(line: &str, name: &str) -> Option<String> {
    let value = line.split_once(':')?.1;
    value.split(',').find_map(|part| {
        let (key, value) = part.trim().split_once('=')?;
        (key == name).then(|| value.trim_matches('"').to_owned())
    })
}
fn parse(text: &str, base: &Url, local: bool) -> Result<Playlist> {
    ensure!(
        text.len() <= 256 * 1024 && text.trim_start().starts_with("#EXTM3U"),
        "Invalid HLS playlist"
    );
    let resolve = |value: &str| -> Result<Url> {
        let url = base.join(value)?;
        auvemir_core::network::validate_url(url.as_str(), local)
    };
    let mut p = Playlist {
        variant: None,
        sequence: 0,
        target: 6,
        init: None,
        segments: vec![],
        ended: false,
    };
    let mut variant = false;
    let mut best_bandwidth = u64::MAX;
    let mut bandwidth = u64::MAX;
    for line in text.lines().map(str::trim).filter(|s| !s.is_empty()) {
        if line.starts_with("#EXT-X-KEY:") {
            ensure!(
                attribute(line, "METHOD").as_deref() == Some("NONE"),
                "Encrypted HLS requires an unsupported key method"
            );
        } else if line.starts_with("#EXT-X-BYTERANGE") {
            anyhow::bail!("HLS byte ranges are not supported");
        } else if line.starts_with("#EXT-X-MEDIA-SEQUENCE:") {
            p.sequence = line
                .split_once(':')
                .and_then(|(_, v)| v.parse().ok())
                .unwrap_or(0);
        } else if line.starts_with("#EXT-X-TARGETDURATION:") {
            p.target = line
                .split_once(':')
                .and_then(|(_, v)| v.parse::<u64>().ok())
                .unwrap_or(6)
                .clamp(1, 60);
        } else if line.starts_with("#EXT-X-MAP:") {
            ensure!(
                !line.contains("BYTERANGE"),
                "HLS initialization byte ranges are not supported"
            );
            p.init = Some(resolve(
                &attribute(line, "URI").context("Missing HLS initialization URL")?,
            )?);
        } else if line.starts_with("#EXT-X-STREAM-INF:") {
            variant = true;
            bandwidth = attribute(line, "BANDWIDTH")
                .and_then(|s| s.parse().ok())
                .unwrap_or(u64::MAX);
        } else if line == "#EXT-X-ENDLIST" {
            p.ended = true;
        } else if !line.starts_with('#') {
            if variant {
                if p.variant.is_none() || bandwidth < best_bandwidth {
                    p.variant = Some(resolve(line)?);
                    best_bandwidth = bandwidth;
                }
                variant = false;
            } else {
                ensure!(p.segments.len() < 5000, "Too many HLS segments");
                p.segments.push(resolve(line)?);
            }
        }
    }
    Ok(p)
}
async fn playlist(client: &reqwest::Client, url: Url, local: bool) -> Result<(Url, Playlist)> {
    let mut current = url;
    for _ in 0..5 {
        let mut response = client.get(current).send().await?.error_for_status()?;
        let base = response.url().clone();
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            ensure!(
                chunk.len() <= (256 * 1024usize).saturating_sub(bytes.len()),
                "HLS playlist exceeds limit"
            );
            bytes.extend_from_slice(&chunk);
        }
        let parsed = parse(std::str::from_utf8(&bytes)?, &base, local)?;
        if let Some(next) = parsed.variant {
            current = next;
        } else {
            ensure!(
                !parsed.segments.is_empty(),
                "HLS playlist contains no segments"
            );
            return Ok((base, parsed));
        }
    }
    anyhow::bail!("HLS playlist nesting exceeds limit")
}
async fn send_segment(
    client: &reqwest::Client,
    url: Url,
    tx: &mpsc::Sender<Vec<u8>>,
) -> Result<()> {
    let mut response = client.get(url).send().await?.error_for_status()?;
    let mut size = 0usize;
    while let Some(chunk) = response.chunk().await? {
        size = size.saturating_add(chunk.len());
        ensure!(size <= 32 * 1024 * 1024, "HLS segment exceeds 32 MiB");
        tx.send(chunk.to_vec())
            .await
            .map_err(|_| anyhow::anyhow!("Radio stopped"))?;
    }
    Ok(())
}
pub struct HlsAudio {
    child: Child,
    output: BufReader<ChildStdout>,
}
impl Iterator for HlsAudio {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        let mut bytes = [0; 4];
        self.output.read_exact(&mut bytes).ok()?;
        let sample = f32::from_le_bytes(bytes);
        Some(if sample.is_finite() {
            sample.clamp(-1., 1.)
        } else {
            0.
        })
    }
}
impl Source for HlsAudio {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> NonZeroU16 {
        NonZeroU16::new(2).unwrap()
    }
    fn sample_rate(&self) -> NonZeroU32 {
        NonZeroU32::new(48000).unwrap()
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}
impl Drop for HlsAudio {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
pub async fn open(client: reqwest::Client, url: Url, local: bool) -> Result<HlsAudio> {
    let (base, initial) = playlist(&client, url, local).await?;
    let (tx, mut rx) = mpsc::channel::<Vec<u8>>(8);
    let mut child =
        Command::new(std::env::var("AUVEMIR_FFMPEG").unwrap_or_else(|_| "ffmpeg".into()))
            .args([
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-protocol_whitelist",
                "pipe",
                "-i",
                "pipe:0",
                "-vn",
                "-f",
                "f32le",
                "-acodec",
                "pcm_f32le",
                "-ac",
                "2",
                "-ar",
                "48000",
                "pipe:1",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("HLS playback requires FFmpeg on PATH")?;
    let mut input = child
        .stdin
        .take()
        .context("Cannot open HLS decoder input")?;
    let output = BufReader::with_capacity(
        65536,
        child
            .stdout
            .take()
            .context("Cannot open HLS decoder output")?,
    );
    std::thread::Builder::new()
        .name("hls-input".into())
        .spawn(move || {
            use std::io::Write;
            while let Some(bytes) = rx.blocking_recv() {
                if input.write_all(&bytes).is_err() {
                    break;
                }
            }
        })?;
    tokio::spawn(async move {
        let mut list = initial;
        let mut next = if list.ended {
            list.sequence
        } else {
            list.sequence + list.segments.len().saturating_sub(3) as u64
        };
        let mut last_init = None;
        loop {
            if let Some(init) = &list.init
                && last_init.as_ref() != Some(init)
            {
                if let Err(error) = send_segment(&client, init.clone(), &tx).await {
                    tracing::debug!(%error, "HLS initialization failed");
                    break;
                }
                last_init = Some(init.clone());
            }
            for (i, segment) in list.segments.iter().enumerate() {
                let sequence = list.sequence.saturating_add(i as u64);
                if sequence < next {
                    continue;
                }
                if let Err(error) = send_segment(&client, segment.clone(), &tx).await {
                    tracing::debug!(%error, "HLS segment failed");
                    return;
                }
                next = sequence.saturating_add(1);
            }
            if list.ended || tx.is_closed() {
                break;
            }
            tokio::time::sleep(Duration::from_secs((list.target / 2).max(1))).await;
            match playlist(&client, base.clone(), local).await {
                Ok((_, updated)) => {
                    if updated.sequence + (updated.segments.len() as u64) < next {
                        next = updated.sequence;
                    }
                    list = updated;
                }
                Err(error) => {
                    tracing::debug!(%error, "HLS refresh failed");
                    break;
                }
            }
        }
    });
    Ok(HlsAudio { child, output })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_live_master_and_rejects_unsafe_segments() {
        let base = Url::parse("https://example.com/live/index.m3u8").unwrap();
        let master = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=200000\nhigh.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=64000\nlow.m3u8";
        assert_eq!(
            parse(master, &base, false).unwrap().variant.unwrap().path(),
            "/live/low.m3u8"
        );
        let live = "#EXTM3U\n#EXT-X-TARGETDURATION:5\n#EXT-X-MEDIA-SEQUENCE:12\n#EXTINF:5,\na.ts";
        let p = parse(live, &base, false).unwrap();
        assert_eq!(p.sequence, 12);
        assert_eq!(p.segments.len(), 1);
        assert!(parse("#EXTM3U\nhttp://127.0.0.1/a", &base, false).is_err());
        assert!(parse("#EXTM3U\n#EXT-X-KEY:METHOD=AES-128", &base, false).is_err());
    }
}
