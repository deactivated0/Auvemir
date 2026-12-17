//! Import local CUE sheets into a managed playlist of independently playable tracks.
use anyhow::{Context, Result, ensure};
use auvemir_core::{
    library::read_media,
    model::{Media, MediaKind},
};
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[derive(Default, Debug)]
struct Track {
    file: String,
    title: String,
    performer: String,
    start: Option<u64>,
}
#[derive(Default, Debug)]
struct Sheet {
    title: String,
    performer: String,
    tracks: Vec<Track>,
}
fn value(s: &str) -> Result<String> {
    let s = s.trim();
    if let Some(rest) = s.strip_prefix('"') {
        let (v, _) = rest.split_once('"').context("Unclosed CUE quote")?;
        Ok(v.to_owned())
    } else {
        Ok(s.to_owned())
    }
}
fn frames(s: &str) -> Result<u64> {
    let parts = s
        .split(':')
        .map(str::parse::<u64>)
        .collect::<Result<Vec<_>, _>>()?;
    ensure!(
        parts.len() == 3 && parts[1] < 60 && parts[2] < 75,
        "Invalid CUE time"
    );
    parts[0]
        .checked_mul(60)
        .and_then(|n| n.checked_add(parts[1]))
        .and_then(|n| n.checked_mul(75))
        .and_then(|n| n.checked_add(parts[2]))
        .context("CUE time is too large")
}
fn parse(text: &str) -> Result<Sheet> {
    let mut sheet = Sheet::default();
    let mut file = String::new();
    for line in text.trim_start_matches('\u{feff}').lines() {
        let (command, rest) = line
            .trim()
            .split_once(char::is_whitespace)
            .unwrap_or(("", ""));
        let rest = rest.trim();
        match command.to_ascii_uppercase().as_str() {
            "FILE" => {
                file = if rest.starts_with('"') {
                    value(rest)?
                } else {
                    rest.split_whitespace().next().unwrap_or("").to_owned()
                };
                ensure!(!file.is_empty(), "CUE file name is missing");
            }
            "TRACK" => {
                let mut words = rest.split_whitespace();
                let number: usize = words.next().context("Missing track number")?.parse()?;
                ensure!(
                    number > 0
                        && number <= 500
                        && words
                            .next()
                            .is_some_and(|s| s.eq_ignore_ascii_case("audio"))
                        && !file.is_empty()
                        && sheet.tracks.len() < 500,
                    "Unsupported CUE track"
                );
                sheet.tracks.push(Track {
                    file: file.clone(),
                    ..Track::default()
                });
            }
            "TITLE" | "PERFORMER" => {
                let target = if let Some(track) = sheet.tracks.last_mut() {
                    if command.eq_ignore_ascii_case("TITLE") {
                        &mut track.title
                    } else {
                        &mut track.performer
                    }
                } else if command.eq_ignore_ascii_case("TITLE") {
                    &mut sheet.title
                } else {
                    &mut sheet.performer
                };
                *target = value(rest)?;
            }
            "INDEX" => {
                let mut words = rest.split_whitespace();
                if words.next() == Some("01") {
                    let time = words.next().context("Missing CUE index time")?;
                    let track = sheet.tracks.last_mut().context("CUE index has no track")?;
                    ensure!(track.start.is_none(), "Duplicate CUE index");
                    track.start = Some(frames(time)?);
                }
            }
            _ => {}
        }
    }
    ensure!(
        !sheet.tracks.is_empty() && sheet.tracks.iter().all(|t| t.start.is_some()),
        "Every CUE track needs an INDEX 01"
    );
    for pair in sheet.tracks.windows(2) {
        ensure!(
            pair[0].file != pair[1].file || pair[0].start < pair[1].start,
            "CUE indexes must increase within a file"
        );
    }
    Ok(sheet)
}
fn wav_slice(input: &Path, output: &Path, start: u64, end: Option<u64>) -> Result<()> {
    let mut reader = hound::WavReader::open(input)?;
    let spec = reader.spec();
    let frame = |n: u64| {
        n.checked_mul(u64::from(spec.sample_rate))
            .map(|v| v / 75)
            .context("CUE time is too large")
    };
    let first = frame(start)?;
    let last = end
        .map(frame)
        .transpose()?
        .unwrap_or(u64::from(reader.duration()))
        .min(u64::from(reader.duration()));
    ensure!(
        first < last && first <= u64::from(u32::MAX),
        "CUE index is outside the audio file"
    );
    reader.seek(first as u32)?;
    let count = (last - first)
        .checked_mul(u64::from(spec.channels))
        .context("Track too long")?;
    let mut writer = hound::WavWriter::create(output, spec)?;
    if spec.sample_format == hound::SampleFormat::Float {
        for sample in reader.samples::<f32>().take(count as usize) {
            writer.write_sample(sample?)?;
        }
    } else {
        for sample in reader.samples::<i32>().take(count as usize) {
            writer.write_sample(sample?)?;
        }
    }
    writer.finalize()?;
    Ok(())
}
fn ffmpeg_slice(input: &Path, output: &Path, start: u64, end: Option<u64>) -> Result<()> {
    let program = std::env::var("AUVEMIR_FFMPEG").unwrap_or_else(|_| "ffmpeg".into());
    let seconds = |frames: u64| format!("{:.6}", frames as f64 / 75.0);
    let mut command = Command::new(program);
    command
        .args([
            "-nostdin",
            "-hide_banner",
            "-loglevel",
            "error",
            "-n",
            "-protocol_whitelist",
            "file,pipe",
            "-ss",
        ])
        .arg(seconds(start))
        .arg("-i")
        .arg(input);
    if let Some(end) = end {
        command.arg("-t").arg(seconds(end - start));
    }
    let status = command
        .args(["-vn", "-c:a", "pcm_s24le"])
        .arg(output)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .context("Install FFmpeg to import CUE sheets with compressed audio")?;
    ensure!(status.success(), "FFmpeg could not extract the CUE track");
    Ok(())
}
pub fn import(path: &Path, destination: &Path) -> Result<(String, Vec<Media>)> {
    let path = path.canonicalize().context("Cannot open CUE sheet")?;
    ensure!(
        std::fs::metadata(&path)?.len() <= 1024 * 1024,
        "CUE sheet is too large"
    );
    let sheet = parse(&std::fs::read_to_string(&path)?)?;
    let parent = path.parent().context("CUE sheet has no folder")?;
    let mut sources = Vec::<PathBuf>::new();
    for track in &sheet.tracks {
        let source = parent
            .join(&track.file)
            .canonicalize()
            .context("CUE audio file was not found")?;
        ensure!(
            source.starts_with(parent) && source.is_file(),
            "CUE audio must be inside the sheet folder"
        );
        sources.push(source);
    }
    std::fs::create_dir_all(destination)?;
    let output = destination.join(format!("{:016x}", rand::random::<u64>()));
    std::fs::create_dir(&output)?;
    let result = (|| {
        let mut items = Vec::new();
        for (i, track) in sheet.tracks.iter().enumerate() {
            let start = track.start.context("Missing CUE index")?;
            let end = sheet
                .tracks
                .get(i + 1)
                .filter(|_| sources.get(i + 1) == Some(&sources[i]))
                .and_then(|t| t.start);
            if let Some(end) = end {
                ensure!(end > start, "CUE indexes must increase");
            }
            let target = output.join(format!("{:03}.wav", i + 1));
            if sources[i]
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("wav"))
            {
                wav_slice(&sources[i], &target, start, end)?;
            } else {
                ffmpeg_slice(&sources[i], &target, start, end)?;
            }
            let mut media = read_media(&target, MediaKind::LocalMusic)?;
            if !track.title.is_empty() {
                media.title = track.title.clone();
            }
            if !sheet.title.is_empty() {
                media.album = sheet.title.clone();
            }
            media.artist = if track.performer.is_empty() {
                sheet.performer.clone()
            } else {
                track.performer.clone()
            };
            media.track_number = (i + 1) as u32;
            items.push(media);
        }
        let name = if sheet.title.is_empty() {
            path.file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("CUE import")
                .to_owned()
        } else {
            sheet.title
        };
        Ok((name, items))
    })();
    if result.is_err() {
        let _ = std::fs::remove_dir_all(output);
    }
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn imports_pcm_segments_without_modifying_source() {
        let dir = std::env::temp_dir().join(format!("auvemir-cue-{:016x}", rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        let audio = dir.join("album.wav");
        let mut wav = hound::WavWriter::create(
            &audio,
            hound::WavSpec {
                channels: 1,
                sample_rate: 7500,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .unwrap();
        for i in 0..15000 {
            wav.write_sample(i as i16).unwrap();
        }
        wav.finalize().unwrap();
        let cue = dir.join("album.cue");
        std::fs::write(&cue, "TITLE \"Album\"\nPERFORMER \"Artist\"\nFILE \"album.wav\" WAVE\nTRACK 01 AUDIO\nTITLE \"One\"\nINDEX 01 00:00:00\nTRACK 02 AUDIO\nTITLE \"Two\"\nINDEX 01 00:01:00\n").unwrap();
        let (name, items) = import(&cue, &dir.join("out")).unwrap();
        assert_eq!(name, "Album");
        assert_eq!(items.len(), 2);
        assert_eq!(items[1].title, "Two");
        assert_eq!(items[0].duration_ms, 1000);
        assert_eq!(items[1].duration_ms, 1000);
        assert!(audio.is_file());
        assert!(parse("FILE \"a.wav\" WAVE\nTRACK 01 AUDIO\nINDEX 01 00:99:00").is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
