use super::*;

pub(super) struct Recovery {
    media: Option<(String, u64, bool)>,
    layers: Vec<(String, f32)>,
    layers_playing: bool,
    pub(super) attempts: u8,
    pub(super) next: Option<Instant>,
}

impl Worker {
    pub(super) fn recover_audio_device(&mut self) -> Result<()> {
        if self.audio.take_device_error() {
            let media = self
                .current
                .as_ref()
                .filter(|_| self.audio.player.is_some())
                .map(|m| (m.id.clone(), self.position(), self.audio.playing()));
            let layers = self
                .audio
                .layer_ids()
                .into_iter()
                .map(|id| {
                    let gain = self.audio.layer_gain(&id);
                    (id, gain)
                })
                .collect();
            let layers_playing = self.audio.layers_playing();
            self.cancel_gapless();
            self.layer_generation = self.layer_generation.wrapping_add(1);
            self.audio.reset_device();
            self.device_recovery = Some(Recovery {
                media,
                layers,
                layers_playing,
                attempts: 0,
                next: Some(Instant::now() + Duration::from_secs(2)),
            });
            self.status = "Audio output disconnected. Waiting to reconnect.".into();
            self.render()?;
        }
        let due = self
            .device_recovery
            .as_ref()
            .and_then(|r| r.next)
            .is_some_and(|when| Instant::now() >= when);
        if !due {
            return Ok(());
        }
        let mut recovery = self.device_recovery.take().unwrap();
        let result = self
            .activate_output()
            .and_then(|_| self.audio.open_device());
        if let Err(error) = result {
            recovery.attempts += 1;
            let delays = [5, 10, 20, 30];
            if let Some(delay) = delays.get(usize::from(recovery.attempts - 1)) {
                recovery.next = Some(Instant::now() + Duration::from_secs(*delay));
                self.status = "Audio output unavailable. Retrying.".into();
            } else {
                recovery.next = None;
                self.status =
                    format!("Audio output unavailable: {error}. Retry in playback settings.");
            }
            self.device_recovery = Some(recovery);
            self.render()?;
            return Ok(());
        }
        if let Some((id, position, playing)) = recovery.media
            && self.queue.current().is_some_and(|m| m.id == id)
        {
            self.begin_play(Some(position))?;
            if !playing {
                self.recovery_paused_generation = Some(self.generation);
            }
        }
        if !recovery.layers.is_empty() {
            self.restore_mix(recovery.layers)?;
            if !recovery.layers_playing {
                self.transport.layers_paused = true;
                self.audio.pause_layers();
            }
        }
        self.status = "Audio output reconnected.".into();
        self.render()?;
        Ok(())
    }
}
