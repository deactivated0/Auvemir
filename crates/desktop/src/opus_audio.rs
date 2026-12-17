//! Incremental Ogg Opus decoding, including chained streams and family 1 downmix.
use anyhow::{Context, Result, bail, ensure};
use rodio::Source;
use std::{
    io::{Read, Seek},
    num::{NonZeroU16, NonZeroU32},
    time::Duration,
};

enum Decoder {
    Single(opus::Decoder),
    Multi(opus::MSDecoder),
}
impl Decoder {
    fn decode(&mut self, packet: &[u8], output: &mut [f32]) -> Result<usize> {
        Ok(match self {
            Self::Single(d) => d.decode_float(packet, output, false)?,
            Self::Multi(d) => d.decode_float(packet, output, false)?,
        })
    }
}
struct Stream {
    decoder: Decoder,
    serial: u32,
    channels: usize,
    skip: usize,
    frames: u64,
    gain: f32,
}
impl Stream {
    fn from_header(head: &ogg::Packet) -> Result<Self> {
        let data = &head.data;
        ensure!(
            data.len() >= 19 && &data[..8] == b"OpusHead" && data[8] <= 15,
            "Invalid Opus header"
        );
        let channels = data[9] as usize;
        ensure!(
            (1..=8).contains(&channels),
            "Unsupported Opus channel count"
        );
        let decoder = match data[18] {
            0 if channels <= 2 => Decoder::Single(opus::Decoder::new(
                48_000,
                if channels == 1 {
                    opus::Channels::Mono
                } else {
                    opus::Channels::Stereo
                },
            )?),
            1 if data.len() >= 21 + channels => {
                let streams = data[19];
                let coupled = data[20];
                ensure!(
                    streams > 0
                        && coupled <= streams
                        && (streams as usize + coupled as usize) <= 255,
                    "Invalid Opus stream mapping"
                );
                Decoder::Multi(opus::MSDecoder::new(
                    48_000,
                    streams,
                    coupled,
                    &data[21..21 + channels],
                )?)
            }
            _ => bail!("Unsupported Opus channel mapping"),
        };
        let gain_db = i16::from_le_bytes([data[16], data[17]]) as f32 / 256.;
        Ok(Self {
            decoder,
            serial: head.stream_serial(),
            channels,
            skip: u16::from_le_bytes([data[10], data[11]]) as usize,
            frames: 0,
            gain: 10f32.powf(gain_db.clamp(-60., 24.) / 20.),
        })
    }
}

pub struct OpusAudio<R: Read + Seek> {
    reader: ogg::reading::PacketReader<R>,
    stream: Stream,
    output_channels: u16,
    emitted: u64,
    raw: Vec<f32>,
    buffer: Vec<f32>,
    index: usize,
    done: bool,
}
impl<R: Read + Seek> OpusAudio<R> {
    pub fn open(reader: R) -> Result<Self> {
        let mut reader = ogg::reading::PacketReader::new(reader);
        let head = reader.read_packet()?.context("Missing Opus header")?;
        let stream = Stream::from_header(&head)?;
        Self::read_tags(&mut reader, stream.serial)?;
        let output_channels = if stream.channels == 1 { 1 } else { 2 };
        Ok(Self {
            reader,
            stream,
            output_channels,
            emitted: 0,
            raw: Vec::new(),
            buffer: Vec::new(),
            index: 0,
            done: false,
        })
    }
    fn read_tags(reader: &mut ogg::reading::PacketReader<R>, serial: u32) -> Result<()> {
        let tags = reader.read_packet()?.context("Missing Opus tags")?;
        ensure!(
            tags.stream_serial() == serial && tags.data.starts_with(b"OpusTags"),
            "Invalid Opus tags"
        );
        Ok(())
    }
    fn packet(&mut self) -> Result<bool> {
        let packet = loop {
            let Some(packet) = self.reader.read_packet()? else {
                return Ok(false);
            };
            if packet.stream_serial() == self.stream.serial {
                break packet;
            }
            self.stream = Stream::from_header(&packet)?;
            Self::read_tags(&mut self.reader, self.stream.serial)?;
        };
        ensure!(packet.data.len() <= 65_536, "Opus packet is too large");
        let channels = self.stream.channels;
        self.raw.resize(5760 * channels, 0.);
        let frames = self.stream.decoder.decode(&packet.data, &mut self.raw)?;
        let usable = if packet.last_in_stream() {
            packet
                .absgp_page()
                .saturating_sub(self.stream.frames)
                .min(frames as u64) as usize
        } else {
            frames
        };
        self.stream.frames += frames as u64;
        let skip = self.stream.skip.min(usable);
        self.stream.skip -= skip;
        self.buffer.clear();
        for frame in self.raw[skip * channels..usable * channels].chunks_exact(channels) {
            let (left, right) = downmix(frame);
            let gain = self.stream.gain;
            if self.output_channels == 1 {
                self.buffer
                    .push(((left + right) * 0.5 * gain).clamp(-1., 1.));
            } else {
                self.buffer.push((left * gain).clamp(-1., 1.));
                self.buffer.push((right * gain).clamp(-1., 1.));
            }
        }
        self.index = 0;
        Ok(true)
    }
}
// Mapping family 1 uses Vorbis channel order. Normalize each side to avoid clipping.
fn downmix(frame: &[f32]) -> (f32, f32) {
    const C: f32 = 0.70710677;
    let weights: &[(f32, f32)] = match frame.len() {
        1 => &[(1., 1.)],
        2 => &[(1., 0.), (0., 1.)],
        3 => &[(1., 0.), (C, C), (0., 1.)],
        4 => &[(1., 0.), (0., 1.), (C, 0.), (0., C)],
        5 => &[(1., 0.), (C, C), (0., 1.), (C, 0.), (0., C)],
        6 => &[(1., 0.), (C, C), (0., 1.), (C, 0.), (0., C), (0.5, 0.5)],
        7 => &[
            (1., 0.),
            (C, C),
            (0., 1.),
            (C, 0.),
            (0., C),
            (C, C),
            (0.5, 0.5),
        ],
        8 => &[
            (1., 0.),
            (C, C),
            (0., 1.),
            (C, 0.),
            (0., C),
            (C, 0.),
            (0., C),
            (0.5, 0.5),
        ],
        _ => return (0., 0.),
    };
    let (mut l, mut r, mut lw, mut rw) = (0., 0., 0f32, 0f32);
    for (sample, (a, b)) in frame.iter().zip(weights) {
        l += sample * a;
        r += sample * b;
        lw += a;
        rw += b;
    }
    (l / lw.max(1.), r / rw.max(1.))
}
impl<R: Read + Seek> Iterator for OpusAudio<R> {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        while self.index >= self.buffer.len() {
            if self.done {
                return None;
            }
            match self.packet() {
                Ok(true) => {}
                Ok(false) => {
                    self.done = true;
                    return None;
                }
                Err(e) => {
                    tracing::warn!("Opus decode failed: {e}");
                    self.done = true;
                    return None;
                }
            }
        }
        let sample = self.buffer[self.index];
        self.index += 1;
        self.emitted += 1;
        Some(sample)
    }
}
impl<R: Read + Seek> Source for OpusAudio<R> {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> NonZeroU16 {
        NonZeroU16::new(self.output_channels).unwrap()
    }
    fn sample_rate(&self) -> NonZeroU32 {
        NonZeroU32::new(48000).unwrap()
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
    fn try_seek(&mut self, pos: Duration) -> Result<(), rodio::source::SeekError> {
        let target = (pos.as_secs_f64() * 48000. * self.output_channels as f64) as u64;
        if target < self.emitted {
            return Err(rodio::source::SeekError::NotSupported {
                underlying_source: "Ogg Opus backward seek",
            });
        }
        for _ in self.emitted..target {
            if self.next().is_none() {
                break;
            }
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::downmix;
    #[test]
    fn downmix_preserves_center_and_bounds_full_scale() {
        let (l, r) = downmix(&[0., 1., 0., 0., 0., 0.]);
        assert!(l > 0. && (l - r).abs() < 0.0001);
        for n in 1..=8 {
            let (l, r) = downmix(&vec![1.; n]);
            assert!(l <= 1.00001 && r <= 1.00001);
        }
    }
}
