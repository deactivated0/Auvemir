use super::*;

impl Worker {
    pub(super) fn next_local_music(&self) -> Option<Media> {
        let current = self.current.as_ref()?;
        if self.cast.is_some()
            || self.rooms.following
            || current.kind != MediaKind::LocalMusic
            || self.queue.current()?.id != current.id
            || self.queue.repeat == auvemir_core::queue::Repeat::One
        {
            return None;
        }
        let next = self.queue.items.get(self.queue.cursor + 1).or_else(|| {
            (self.queue.repeat == auvemir_core::queue::Repeat::All && self.queue.items.len() > 1)
                .then(|| self.queue.items.first())
                .flatten()
        })?;
        (next.kind == MediaKind::LocalMusic && next.provider == "local" && !next.is_remote())
            .then(|| next.clone())
    }
    pub(super) fn cancel_gapless(&mut self) {
        self.next_token = self.next_token.wrapping_add(1);
        self.next_preparing = false;
        self.next_ready = None;
        if self.fading_media.take().is_some() {
            self.audio.cancel_crossfade();
        }
        if let Some((_, state, _, _)) = self.gapless.take() {
            state.store(2, Ordering::Release);
        }
    }
    pub(super) fn promote_gapless(&mut self) -> Result<()> {
        if !self
            .gapless
            .as_ref()
            .is_some_and(|(_, state, _, _)| state.load(Ordering::Acquire) == 1)
        {
            return Ok(());
        }
        let (media, _, duration, settings) = self.gapless.take().unwrap();
        self.listen_tick();
        self.persist()?;
        anyhow::ensure!(
            self.queue.advance(true) && self.queue.current().is_some_and(|m| m.id == media.id),
            "Queued track changed"
        );
        self.audio.promote_next(duration, settings);
        self.current = Some(media.clone());
        self.listen = Some(auvemir_core::scrobble::Listen {
            media_id: media.id.clone(),
            title: media.title.clone(),
            artist: media.artist.clone(),
            album: media.album.clone(),
            duration_ms: duration.max(media.duration_ms),
            started_at: auvemir_core::scrobble::now(),
            listened_ms: 0,
        });
        self.listen_queued = false;
        self.last_tick = Instant::now();
        self.last_save = Instant::now();
        self.db.played(&media.id)?;
        self.persist_queue()?;
        self.announce_now_playing();
        self.display_lyrics(String::new())?;
        self.status = format!("Playing {}", media.title);
        self.render()?;
        Ok(())
    }
    pub(super) fn preload_gapless(&mut self) {
        if !self.playing()
            || self.next_preparing
            || self.gapless.is_some()
            || self.next_ready.is_some()
            || self.fading_media.is_some()
            || self
                .next_retry
                .is_some_and(|deadline| Instant::now() < deadline)
        {
            return;
        }
        let Some(media) = self.next_local_music() else {
            return;
        };
        self.next_token = self.next_token.wrapping_add(1);
        let token = self.next_token;
        self.next_preparing = true;
        let dsp = self.audio.dsp.clone();
        self.job(async move {
            let result = audio::prepare_config(media.clone(), 0, false, None, dsp)
                .await
                .map_err(|e| e.to_string());
            Ok(Command::NextPrepared(token, media, result))
        });
    }
    pub(super) fn update_crossfade(&mut self) -> Result<()> {
        if let Some(media) = self.fading_media.clone() {
            let duration = self.crossfade_seconds.saturating_mul(1000).max(1);
            let remaining = self.audio.duration_ms.saturating_sub(self.position());
            let mix = (1. - remaining as f32 / duration as f32).clamp(0., 1.);
            self.audio.set_crossfade(mix);
            if mix >= 1. {
                self.listen_tick();
                self.persist()?;
                anyhow::ensure!(
                    self.queue.advance(true)
                        && self.queue.current().is_some_and(|m| m.id == media.id),
                    "Queued track changed"
                );
                self.audio.finish_crossfade()?;
                self.fading_media = None;
                self.current = Some(media.clone());
                self.listen = Some(auvemir_core::scrobble::Listen {
                    media_id: media.id.clone(),
                    title: media.title.clone(),
                    artist: media.artist.clone(),
                    album: media.album.clone(),
                    duration_ms: self.audio.duration_ms.max(media.duration_ms),
                    started_at: auvemir_core::scrobble::now(),
                    listened_ms: 0,
                });
                self.listen_queued = false;
                self.last_tick = Instant::now();
                self.last_save = Instant::now();
                self.db.played(&media.id)?;
                self.persist_queue()?;
                self.announce_now_playing();
                self.display_lyrics(String::new())?;
                self.status = format!("Playing {}", media.title);
                self.render()?;
            }
        } else if self.playing() && self.next_ready.is_some() {
            let remaining = self.audio.duration_ms.saturating_sub(self.position());
            if remaining <= self.crossfade_seconds.saturating_mul(1000) {
                let (media, prepared) = self.next_ready.take().unwrap();
                if remaining < 250 {
                    let state = Arc::new(std::sync::atomic::AtomicU8::new(0));
                    let (duration, settings) = self.audio.append_next(prepared, state.clone())?;
                    self.gapless = Some((media, state, duration, settings));
                } else {
                    self.audio.begin_crossfade(prepared)?;
                    self.fading_media = Some(media);
                }
            }
        }
        Ok(())
    }
}
