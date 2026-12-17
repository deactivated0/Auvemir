//! Bounded ICY metadata demultiplexing for live radio streams.
use anyhow::Result;
use std::{
    io::{self, Read, Seek, SeekFrom},
    sync::{Arc, Mutex},
};
use tokio::sync::mpsc;

type Title = Arc<Mutex<Option<String>>>;
enum Phase {
    Audio(usize),
    Length,
    Metadata(usize),
}
struct Icy {
    interval: usize,
    phase: Phase,
    metadata: Vec<u8>,
    title: Title,
}
impl Icy {
    fn new(interval: usize, title: Title) -> Self {
        Self {
            interval,
            phase: Phase::Audio(interval),
            metadata: Vec::new(),
            title,
        }
    }
    fn push(&mut self, mut input: &[u8]) -> Vec<u8> {
        let mut audio = Vec::with_capacity(input.len());
        while !input.is_empty() {
            match self.phase {
                Phase::Audio(n) => {
                    let take = n.min(input.len());
                    audio.extend_from_slice(&input[..take]);
                    input = &input[take..];
                    self.phase = if n == take {
                        Phase::Length
                    } else {
                        Phase::Audio(n - take)
                    };
                }
                Phase::Length => {
                    let length = input[0] as usize * 16;
                    input = &input[1..];
                    self.metadata.clear();
                    self.phase = if length == 0 {
                        Phase::Audio(self.interval)
                    } else {
                        Phase::Metadata(length)
                    };
                }
                Phase::Metadata(n) => {
                    let take = n.min(input.len());
                    self.metadata.extend_from_slice(&input[..take]);
                    input = &input[take..];
                    if take == n {
                        let text = String::from_utf8_lossy(&self.metadata);
                        if let Some(title) = text
                            .split_once("StreamTitle='")
                            .and_then(|(_, rest)| rest.split_once("';").map(|(s, _)| s))
                        {
                            let title = title
                                .chars()
                                .filter(|c| !c.is_control())
                                .take(256)
                                .collect::<String>();
                            if !title.is_empty()
                                && let Ok(mut value) = self.title.lock()
                            {
                                *value = Some(title);
                            }
                        }
                        self.phase = Phase::Audio(self.interval);
                    } else {
                        self.phase = Phase::Metadata(n - take);
                    }
                }
            }
        }
        audio
    }
}
pub struct RadioReader {
    rx: mpsc::Receiver<Vec<u8>>,
    chunk: Vec<u8>,
    offset: usize,
}
impl Read for RadioReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        while self.offset == self.chunk.len() {
            let Some(chunk) = self.rx.blocking_recv() else {
                return Ok(0);
            };
            self.chunk = chunk;
            self.offset = 0;
        }
        let n = buf.len().min(self.chunk.len() - self.offset);
        buf[..n].copy_from_slice(&self.chunk[self.offset..self.offset + n]);
        self.offset += n;
        Ok(n)
    }
}
impl Seek for RadioReader {
    fn seek(&mut self, _: SeekFrom) -> io::Result<u64> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Live radio cannot seek",
        ))
    }
}
pub async fn open(client: reqwest::Client, url: url::Url) -> Result<(RadioReader, Title)> {
    let mut response = client
        .get(url)
        .header("Icy-MetaData", "1")
        .send()
        .await?
        .error_for_status()?;
    let interval = response
        .headers()
        .get("icy-metaint")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|v| (1..=16 * 1024 * 1024).contains(v));
    let title: Title = Default::default();
    let mut icy = interval.map(|n| Icy::new(n, title.clone()));
    let (tx, rx) = mpsc::channel(8);
    tokio::spawn(async move {
        while let Ok(Some(chunk)) = response.chunk().await {
            let bytes = if let Some(icy) = &mut icy {
                icy.push(&chunk)
            } else {
                chunk.to_vec()
            };
            if !bytes.is_empty() && tx.send(bytes).await.is_err() {
                break;
            }
        }
    });
    let reader = RadioReader {
        rx,
        chunk: Vec::new(),
        offset: 0,
    };
    Ok((reader, title))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn metadata_can_span_network_chunks() {
        let title: Title = Default::default();
        let mut icy = Icy::new(3, title.clone());
        let metadata = b"StreamTitle='Hi';";
        let mut bytes = b"abc".to_vec();
        bytes.push(2);
        bytes.extend_from_slice(metadata);
        bytes.resize(36, 0);
        bytes.extend_from_slice(b"def");
        let mut audio = Vec::new();
        for chunk in bytes.chunks(2) {
            audio.extend(icy.push(chunk));
        }
        assert_eq!(audio, b"abcdef");
        assert_eq!(title.lock().unwrap().as_deref(), Some("Hi"));
    }
}
