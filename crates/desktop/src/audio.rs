//! Decoders and network readers run outside the audio callback. Both encoded
//! streaming storage and decoded PCM queues have fixed limits.
use anyhow::{Context, Result};
use auvemir_core::model::Media;
use crossbeam_channel::{Receiver, TryRecvError};
use rodio::{Decoder, DeviceSinkBuilder, MixerDeviceSink, Player, Source};
use std::{
    collections::HashMap,
    fs::File,
    num::{NonZeroU16, NonZeroU32, NonZeroUsize},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};
use stream_download::{
    Settings, StreamDownload,
    http::HttpStream,
    storage::{bounded::BoundedStorageProvider, memory::MemoryStorageProvider},
};

pub struct Prepared {
    pub source: Box<dyn Source + Send>,
    pub duration_ms: u64,
    pub settings: Arc<crate::dsp::Settings>,
    pub radio_title: Option<Arc<std::sync::Mutex<Option<String>>>>,
}

pub async fn prepare(media: Media, offset_ms: u64, looping: bool) -> Result<Prepared> {
    prepare_config(
        media,
        offset_ms,
        looping,
        None,
        Arc::new(crate::dsp::Settings::default()),
    )
    .await
}
pub async fn prepare_config(
    media: Media,
    offset_ms: u64,
    looping: bool,
    custom_client: Option<reqwest::Client>,
    settings: Arc<crate::dsp::Settings>,
) -> Result<Prepared> {
    if media.is_remote() {
        let local = media.provider == "custom-radio" || custom_client.is_some();
        let url = auvemir_core::network::validate_url(&media.location, local)?;
        let client = match custom_client {
            Some(c) => c,
            None => auvemir_core::network::client(local)?,
        };
        let url = if media.kind == auvemir_core::model::MediaKind::Radio {
            auvemir_core::radio::resolve_stream(&client, url, local).await?
        } else {
            url
        };
        if media.kind == auvemir_core::model::MediaKind::Radio
            && (url.path().to_ascii_lowercase().ends_with(".m3u8")
                || url.path().to_ascii_lowercase().ends_with(".m3u"))
        {
            let source = crate::hls::open(client, url, local).await?;
            return tokio::task::spawn_blocking(move || buffer(source, 0, false, settings, 1.))
                .await?;
        }
        if media.kind == auvemir_core::model::MediaKind::Radio {
            let (reader, title) = crate::radio_stream::open(client, url).await?;
            return tokio::task::spawn_blocking(move || {
                use std::io::BufRead;
                let mut reader = std::io::BufReader::new(reader);
                let header = reader.fill_buf()?;
                let decoder: Box<dyn Source + Send> = if header.starts_with(b"OggS")
                    && header.windows(8).take(128).any(|s| s == b"OpusHead")
                {
                    Box::new(crate::opus_audio::OpusAudio::open(reader)?)
                } else {
                    Box::new(
                        Decoder::builder()
                            .with_data(reader)
                            .with_seekable(false)
                            .build()
                            .context("Unsupported radio stream codec")?,
                    )
                };
                let mut prepared = buffer(decoder, 0, false, settings, 1.)?;
                prepared.radio_title = Some(title);
                Ok(prepared)
            })
            .await?;
        }
        let stream = HttpStream::new(client, url).await?;
        let reader = StreamDownload::from_stream(
            stream,
            BoundedStorageProvider::new(
                MemoryStorageProvider,
                NonZeroUsize::new(1024 * 1024).unwrap(),
            ),
            Settings::default().prefetch_bytes(64 * 1024),
        )
        .await?;
        tokio::task::spawn_blocking(move || {
            use std::io::BufRead;
            let mut reader=std::io::BufReader::new(reader);
            let header=reader.fill_buf()?;
            let decoder:Box<dyn Source+Send>=if header.starts_with(b"OggS") && header.windows(8).take(128).any(|s|s==b"OpusHead") {
                Box::new(crate::opus_audio::OpusAudio::open(reader)?)
            }else{Box::new(Decoder::builder().with_data(reader).with_seekable(media.kind.long_form()).build().context("Stream codec is unsupported or the URL is a playlist rather than audio")?)};
            {let mut p=buffer(decoder,offset_ms,false,settings,1.)?;if p.duration_ms==0{p.duration_ms=media.duration_ms;}Ok(p)}
        }).await?
    } else {
        tokio::task::spawn_blocking(move || {
            let path = std::path::Path::new(&media.location);
            let gain = if media.kind == auvemir_core::model::MediaKind::LocalMusic {
                auvemir_core::library::replay_gain(path).unwrap_or(1.)
            } else {
                1.
            };
            let decoder = decode_file(path)?;
            let mut prepared = buffer(decoder, offset_ms, looping, settings, gain)?;
            if prepared.duration_ms == 0 {
                prepared.duration_ms = media.duration_ms;
            }
            Ok(prepared)
        })
        .await?
    }
}

fn buffer(
    mut decoder: impl Source + Send + 'static,
    offset_ms: u64,
    looping: bool,
    settings: Arc<crate::dsp::Settings>,
    replay_gain: f32,
) -> Result<Prepared> {
    let channels = decoder.channels();
    let rate = decoder.sample_rate();
    let duration_ms = decoder
        .total_duration()
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    if offset_ms > 0 {
        decoder.try_seek(Duration::from_millis(offset_ms))?;
    }
    let source: Box<dyn Source + Send> = if looping {
        Box::new(decoder.repeat_infinite())
    } else {
        Box::new(decoder)
    };
    let (tx, rx) = crossbeam_channel::bounded::<Vec<f32>>(12);
    let (recycle_tx, recycle_rx) = crossbeam_channel::bounded::<Vec<f32>>(14);
    let chunk_size = 2048 * channels.get() as usize;
    for _ in 0..14 {
        recycle_tx.send(Vec::with_capacity(chunk_size))?;
    }
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = cancel.clone();
    let worker_settings = settings.clone();
    let pool_tx = recycle_tx.clone();
    std::thread::Builder::new()
        .name("auvemir-decode".into())
        .spawn(move || {
            let mut source = source;
            let mut processor = crate::dsp::Processor::new(channels.get() as usize, rate.get());
            let mut input = Vec::with_capacity(chunk_size);
            let mut finished = false;
            while !worker_cancel.load(Ordering::Relaxed) {
                input.clear();
                if !finished {
                    input.extend(source.by_ref().take(chunk_size));
                    if input.is_empty() {
                        finished = true;
                        processor.flush();
                    } else {
                        if replay_gain != 1. && worker_settings.replay_gain.load(Ordering::Relaxed)
                        {
                            for sample in &mut input {
                                *sample = (*sample * replay_gain).clamp(-1., 1.);
                            }
                        }
                        processor.process(&mut input, &worker_settings);
                    }
                }
                loop {
                    let mut output = loop {
                        match recycle_rx.recv_timeout(Duration::from_millis(50)) {
                            Ok(v) => break v,
                            Err(_) => {
                                if worker_cancel.load(Ordering::Relaxed) {
                                    return;
                                }
                            }
                        }
                    };
                    output.clear();
                    if processor.stretched() {
                        output.resize(chunk_size, 0.);
                        let n = processor.receive(&mut output);
                        output.truncate(n);
                    } else {
                        output.extend_from_slice(&input);
                    }
                    if output.is_empty() {
                        let _ = pool_tx.try_send(output);
                        if finished {
                            return;
                        }
                        break;
                    }
                    let mut pending = output;
                    loop {
                        match tx.send_timeout(pending, Duration::from_millis(50)) {
                            Ok(()) => break,
                            Err(crossbeam_channel::SendTimeoutError::Timeout(v)) => {
                                if worker_cancel.load(Ordering::Relaxed) {
                                    return;
                                }
                                pending = v;
                            }
                            Err(_) => return,
                        }
                    }
                    if !processor.stretched() {
                        break;
                    }
                }
            }
        })?;
    // Prime before attaching to the output mixer. No blocking reads occur in next().
    let first = rx
        .recv_timeout(Duration::from_secs(12))
        .context("Decoder produced no audio")?;
    Ok(Prepared {
        source: Box::new(BufferedAudio {
            rx,
            recycle: recycle_tx,
            chunk: first,
            index: 0,
            channels,
            rate,
            cancel,
            underruns: Arc::new(AtomicU64::new(0)),
        }),
        duration_ms,
        settings,
        radio_title: None,
    })
}

struct BufferedAudio {
    rx: Receiver<Vec<f32>>,
    recycle: crossbeam_channel::Sender<Vec<f32>>,
    chunk: Vec<f32>,
    index: usize,
    channels: NonZeroU16,
    rate: NonZeroU32,
    cancel: Arc<AtomicBool>,
    underruns: Arc<AtomicU64>,
}
impl Iterator for BufferedAudio {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        if self.index == self.chunk.len() {
            match self.rx.try_recv() {
                Ok(c) => {
                    let previous = std::mem::replace(&mut self.chunk, c);
                    let _ = self.recycle.try_send(previous);
                    self.index = 0;
                }
                Err(TryRecvError::Disconnected) => return None,
                Err(TryRecvError::Empty) => {
                    self.underruns.fetch_add(1, Ordering::Relaxed);
                    return Some(0.0);
                }
            }
        }
        let sample = self.chunk[self.index];
        self.index += 1;
        Some(sample)
    }
}
impl Source for BufferedAudio {
    fn current_span_len(&self) -> Option<usize> {
        Some(self.chunk.len().saturating_sub(self.index).max(1))
    }
    fn channels(&self) -> NonZeroU16 {
        self.channels
    }
    fn sample_rate(&self) -> NonZeroU32 {
        self.rate
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}
impl Drop for BufferedAudio {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

pub struct Audio {
    device: Option<MixerDeviceSink>,
    device_error: Arc<AtomicBool>,
    output_id: Option<String>,
    pub player: Option<Player>,
    pub duration_ms: u64,
    pub offset_ms: u64,
    pub volume: f32,
    fade: f32,
    pub speed: f32,
    layers: HashMap<String, Player>,
    layer_volumes: HashMap<String, f32>,
    pub dsp: Arc<crate::dsp::Settings>,
    active_dsp: Option<Arc<crate::dsp::Settings>>,
    speed_origin: u64,
    crossfade: Option<(Player, u64, Arc<crate::dsp::Settings>)>,
    crossfade_mix: f32,
    radio_title: Option<Arc<std::sync::Mutex<Option<String>>>>,
}
impl Audio {
    pub fn new() -> Self {
        Self {
            device: None,
            device_error: Arc::new(AtomicBool::new(false)),
            output_id: None,
            player: None,
            duration_ms: 0,
            offset_ms: 0,
            volume: 0.8,
            fade: 1.,
            speed: 1.0,
            layers: HashMap::new(),
            layer_volumes: HashMap::new(),
            dsp: Arc::new(crate::dsp::Settings::default()),
            active_dsp: None,
            speed_origin: 0,
            crossfade: None,
            crossfade_mix: 0.,
            radio_title: None,
        }
    }
    pub fn radio_title(&self) -> Option<String> {
        self.radio_title.as_ref()?.lock().ok()?.clone()
    }
    pub fn output_devices() -> Result<Vec<(String, String)>> {
        use cpal::traits::{DeviceTrait, HostTrait};
        let devices = cpal::default_host().output_devices()?;
        Ok(devices
            .filter_map(|device| {
                let id = device.id().ok()?.to_string();
                let name = device.description().ok()?.name().to_owned();
                Some((id, name))
            })
            .collect())
    }
    pub fn restore_output(&mut self, id: Option<String>) {
        self.output_id = id;
    }
    pub fn set_output(&mut self, id: Option<String>) -> Result<()> {
        anyhow::ensure!(
            self.player.is_none() && self.layers.is_empty(),
            "Stop playback and ambient audio before changing output"
        );
        if let Some(id) = &id {
            anyhow::ensure!(
                Self::output_devices()?
                    .iter()
                    .any(|(device, _)| device == id),
                "Audio output is unavailable"
            );
        }
        self.device = None;
        self.output_id = id;
        Ok(())
    }
    fn mixer(&mut self) -> Result<&rodio::mixer::Mixer> {
        if self.device.is_none() {
            use cpal::traits::{DeviceTrait, HostTrait};
            let error = self.device_error.clone();
            let callback = move |err: cpal::Error| {
                use cpal::ErrorKind;
                match err.kind() {
                    ErrorKind::Xrun | ErrorKind::DeviceChanged | ErrorKind::RealtimeDenied => {}
                    _ => {
                        tracing::warn!(%err, "Audio output stream failed");
                        error.store(true, Ordering::Release);
                    }
                }
            };
            self.device = Some(if let Some(id) = &self.output_id {
                let device = cpal::default_host()
                    .output_devices()?
                    .find(|device| device.id().is_ok_and(|value| value.to_string() == *id))
                    .context("Selected audio output is unavailable")?;
                DeviceSinkBuilder::from_device(device)?
                    .with_error_callback(callback)
                    .open_stream()?
            } else {
                DeviceSinkBuilder::from_default_device()?
                    .with_error_callback(callback)
                    .open_stream()
                    .context("No usable audio output device")?
            });
        }
        Ok(self.device.as_ref().unwrap().mixer())
    }
    pub fn take_device_error(&self) -> bool {
        self.device_error.swap(false, Ordering::AcqRel)
    }
    pub fn reset_device(&mut self) {
        self.stop_all();
        self.device = None;
        // A late callback from the old stream cannot invalidate the new one.
        self.device_error = Arc::new(AtomicBool::new(false));
    }
    pub fn open_device(&mut self) -> Result<()> {
        self.mixer()?;
        Ok(())
    }
    pub fn play(&mut self, p: Prepared, offset_ms: u64) -> Result<()> {
        self.play_state(p, offset_ms, true)
    }
    pub fn play_state(&mut self, p: Prepared, offset_ms: u64, playing: bool) -> Result<()> {
        let player = Player::connect_new(self.mixer()?);
        if !playing {
            player.pause();
        }
        player.set_volume(self.volume * self.fade);
        p.settings.set_tempo(self.speed);
        for (i, g) in self.dsp.gains().iter().enumerate() {
            p.settings.set_gain(i, *g);
        }
        self.active_dsp = Some(p.settings.clone());
        let radio_title = p.radio_title.clone();
        player.append(p.source);
        self.stop();
        self.player = Some(player);
        self.radio_title = radio_title;
        self.duration_ms = p.duration_ms;
        self.offset_ms = offset_ms;
        self.speed_origin = 0;
        Ok(())
    }
    pub fn toggle(&self) {
        if let Some(p) = &self.player {
            if p.is_paused() { p.play() } else { p.pause() }
        }
    }
    pub fn pause(&self) {
        if let Some(p) = &self.player {
            p.pause();
        }
    }
    pub fn resume(&self) {
        if let Some(p) = &self.player {
            p.play();
        }
    }
    pub fn stop(&mut self) {
        self.cancel_crossfade();
        self.radio_title = None;
        self.offset_ms = self.position();
        if let Some(p) = self.player.take() {
            p.stop();
        }
    }
    pub fn stop_all(&mut self) {
        self.stop();
        for (_, p) in self.layers.drain() {
            p.stop();
        }
    }
    pub fn playing(&self) -> bool {
        self.player
            .as_ref()
            .is_some_and(|p| !p.is_paused() && !p.empty())
    }
    pub fn ended(&self) -> bool {
        self.player.as_ref().is_some_and(|p| p.empty())
    }
    pub fn position(&self) -> u64 {
        self.offset_ms
            + self
                .player
                .as_ref()
                .map(|p| {
                    ((p.get_pos().as_millis() as u64).saturating_sub(self.speed_origin) as f64
                        * self.speed as f64) as u64
                })
                .unwrap_or(0)
    }
    pub fn set_fade(&mut self, fade: f32) {
        let fade = fade.clamp(0., 1.);
        if self.fade == fade || ((self.fade - fade).abs() < 0.01 && fade != 0. && fade != 1.) {
            return;
        }
        self.fade = fade;
        self.set_volume(self.volume);
    }
    pub fn set_volume(&mut self, v: f32) {
        self.volume = v.clamp(0.0, 1.0);
        if let Some(p) = &self.player {
            p.set_volume(self.volume * self.fade * (1. - self.crossfade_mix));
        }
        if let Some((p, _, _)) = &self.crossfade {
            p.set_volume(self.volume * self.fade * self.crossfade_mix);
        }
        for (id, p) in &self.layers {
            p.set_volume(
                self.volume * self.fade * self.layer_volumes.get(id).copied().unwrap_or(0.25),
            );
        }
    }
    pub fn set_speed(&mut self, v: f32) {
        self.offset_ms = self.position();
        self.speed_origin = self
            .player
            .as_ref()
            .map(|p| p.get_pos().as_millis() as u64)
            .unwrap_or(0);
        self.speed = v.clamp(0.5, 2.0);
        self.dsp.set_tempo(self.speed);
        if let Some(settings) = &self.active_dsp {
            settings.set_tempo(self.speed);
        }
    }
    pub fn layer_volume(&mut self, id: &str, value: f32) {
        self.layer_volumes.insert(id.into(), value.clamp(0., 1.));
        if let Some(p) = self.layers.get(id) {
            p.set_volume(self.volume * value.clamp(0., 1.));
        }
    }
    pub fn layer_ids(&self) -> Vec<String> {
        self.layers.keys().cloned().collect()
    }
    pub fn layer_gain(&self, id: &str) -> f32 {
        self.layer_volumes.get(id).copied().unwrap_or(0.25)
    }
    pub fn has_layer(&self, id: &str) -> bool {
        self.layers.contains_key(id)
    }
    pub fn has_layers(&self) -> bool {
        !self.layers.is_empty()
    }
    pub fn layers_playing(&self) -> bool {
        self.layers.values().any(|p| !p.is_paused() && !p.empty())
    }
    pub fn pause_layers(&self) {
        for player in self.layers.values() {
            player.pause();
        }
    }
    pub fn resume_layers(&self) {
        for player in self.layers.values() {
            player.play();
        }
    }
    pub fn stop_layers(&mut self) {
        for (_, p) in self.layers.drain() {
            p.stop();
        }
    }
    pub fn eq(&mut self, index: usize, value: f32) {
        self.dsp.set_gain(index, value);
        if let Some(active) = &self.active_dsp {
            active.set_gain(index, value);
        }
    }
    pub fn layer(&mut self, id: String, p: Prepared, playing: bool) -> Result<()> {
        if let Some(old) = self.layers.remove(&id) {
            old.stop();
            return Ok(());
        }
        let player = Player::connect_new(self.mixer()?);
        if !playing {
            player.pause();
        }
        player.set_volume(
            self.volume * self.fade * self.layer_volumes.get(&id).copied().unwrap_or(0.25),
        );
        player.append(p.source);
        self.layers.insert(id, player);
        Ok(())
    }
    pub fn noise(&mut self, kind: &str) -> Result<bool> {
        if let Some(p) = self.layers.remove(kind) {
            p.stop();
            return Ok(false);
        }
        let player = Player::connect_new(self.mixer()?);
        player.set_volume(
            self.volume * self.fade * self.layer_volumes.get(kind).copied().unwrap_or(0.25),
        );
        player.append(Noise {
            seed: 0xa1b2c3d4,
            kind: kind.to_owned(),
            brown: 0.0,
            pink: 0.0,
        });
        self.layers.insert(kind.to_owned(), player);
        Ok(true)
    }
}
struct Noise {
    seed: u64,
    kind: String,
    brown: f32,
    pink: f32,
}
impl Iterator for Noise {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        let white = ((self.seed >> 40) as f32 / 8388608.0) - 1.0;
        self.brown = (self.brown + white * 0.02).clamp(-0.8, 0.8) * 0.998;
        self.pink = 0.97 * self.pink + 0.03 * white;
        Some(
            match self.kind.as_str() {
                "brown" => self.brown,
                "pink" => self.pink * 4.0,
                _ => white * 0.35,
            }
            .clamp(-1.0, 1.0),
        )
    }
}
impl Source for Noise {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> NonZeroU16 {
        NonZeroU16::new(1).unwrap()
    }
    fn sample_rate(&self) -> NonZeroU32 {
        NonZeroU32::new(44100).unwrap()
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

/// Content probing remains primary; the filename is only a hint.
pub fn decode_file(path: &std::path::Path) -> Result<Box<dyn Source + Send>> {
    let file = File::open(path)?;
    let len = file.metadata()?.len();
    let mut builder = Decoder::builder()
        .with_data(file)
        .with_byte_len(len)
        .with_seekable(true);
    if let Some(ext) = path.extension().and_then(|s| s.to_str()) {
        builder = builder.with_hint(ext);
    }
    match builder.build() {
        Ok(d) => Ok(Box::new(d)),
        Err(original) => {
            match crate::opus_audio::OpusAudio::open(std::io::BufReader::new(File::open(path)?)) {
                Ok(d) => Ok(Box::new(d)),
                Err(_) => {
                    let _ = original;
                    Ok(Box::new(crate::ffmpeg_audio::FfmpegAudio::open(path)?))
                }
            }
        }
    }
}

/// Marks the first sample of a queued track. A canceled track is skipped before
/// it can produce audio, even if the mixer has already picked it up.
struct BoundarySource {
    source: Box<dyn Source + Send>,
    state: Arc<std::sync::atomic::AtomicU8>,
}
impl Iterator for BoundarySource {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        use std::sync::atomic::Ordering;
        if self.state.load(Ordering::Acquire) == 2 {
            return None;
        }
        let sample = self.source.next()?;
        if self.state.load(Ordering::Acquire) == 0
            && self
                .state
                .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
            && self.state.load(Ordering::Acquire) == 2
        {
            return None;
        }
        Some(sample)
    }
}
impl Source for BoundarySource {
    fn current_span_len(&self) -> Option<usize> {
        self.source.current_span_len()
    }
    fn channels(&self) -> NonZeroU16 {
        self.source.channels()
    }
    fn sample_rate(&self) -> NonZeroU32 {
        self.source.sample_rate()
    }
    fn total_duration(&self) -> Option<Duration> {
        self.source.total_duration()
    }
}
impl Audio {
    pub fn begin_crossfade(&mut self, prepared: Prepared) -> Result<()> {
        let player = Player::connect_new(self.mixer()?);
        player.set_volume(0.);
        prepared.settings.set_tempo(self.speed);
        for (i, gain) in self.dsp.gains().iter().enumerate() {
            prepared.settings.set_gain(i, *gain);
        }
        player.append(prepared.source);
        self.crossfade = Some((player, prepared.duration_ms, prepared.settings));
        self.crossfade_mix = 0.;
        Ok(())
    }
    pub fn set_crossfade(&mut self, mix: f32) {
        self.crossfade_mix = mix.clamp(0., 1.);
        self.set_volume(self.volume);
    }
    pub fn cancel_crossfade(&mut self) {
        if let Some((player, _, _)) = self.crossfade.take() {
            player.stop();
        }
        self.crossfade_mix = 0.;
        self.set_volume(self.volume);
    }
    pub fn finish_crossfade(&mut self) -> Result<()> {
        let (player, duration, settings) =
            self.crossfade.take().context("No crossfade is active")?;
        let elapsed = (player.get_pos().as_millis() as f64 * self.speed as f64) as u64;
        if let Some(old) = self.player.replace(player) {
            old.stop();
        }
        self.duration_ms = duration;
        self.offset_ms = elapsed;
        self.speed_origin = self
            .player
            .as_ref()
            .map(|p| p.get_pos().as_millis() as u64)
            .unwrap_or(0);
        self.active_dsp = Some(settings);
        self.crossfade_mix = 0.;
        self.set_volume(self.volume);
        Ok(())
    }
    pub fn append_next(
        &self,
        prepared: Prepared,
        state: Arc<std::sync::atomic::AtomicU8>,
    ) -> Result<(u64, Arc<crate::dsp::Settings>)> {
        let player = self.player.as_ref().context("No active audio player")?;
        prepared.settings.set_tempo(self.speed);
        for (i, gain) in self.dsp.gains().iter().enumerate() {
            prepared.settings.set_gain(i, *gain);
        }
        let info = (prepared.duration_ms, prepared.settings);
        player.append(BoundarySource {
            source: prepared.source,
            state,
        });
        Ok(info)
    }
    pub fn promote_next(&mut self, duration: u64, settings: Arc<crate::dsp::Settings>) {
        // The player's clock spans the entire queue. Convert its origin to the
        // beginning of the new track while preserving the current speed.
        let remaining = self.duration_ms.saturating_sub(self.offset_ms);
        self.speed_origin = self
            .speed_origin
            .saturating_add((remaining as f64 / self.speed as f64) as u64);
        self.offset_ms = 0;
        self.duration_ms = duration;
        self.active_dsp = Some(settings);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn noise_is_bounded_and_non_silent() {
        for kind in ["white", "pink", "brown"] {
            let mut n = Noise {
                seed: 42,
                kind: kind.into(),
                brown: 0.0,
                pink: 0.0,
            };
            let samples: Vec<_> = n.by_ref().take(44100).collect();
            assert!(samples.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
            assert!(samples.iter().any(|s| s.abs() > 0.01));
        }
    }
}
