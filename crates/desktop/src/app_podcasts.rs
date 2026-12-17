use super::*;

impl Worker {
    pub(super) fn refresh_podcasts_in_background(&mut self) -> Result<()> {
        if self.podcast_refresh_busy {
            return Ok(());
        }
        let feeds = self
            .db
            .subscriptions()?
            .into_iter()
            .filter(|(_, _, kind)| *kind == MediaKind::Podcast)
            .map(|(url, _, _)| url)
            .collect::<Vec<_>>();
        self.next_podcast_refresh = Instant::now() + Duration::from_secs(6 * 3600);
        if feeds.is_empty() {
            return Ok(());
        }
        let providers = self.providers()?;
        self.podcast_refresh_busy = true;
        self.job(async move {
            let mut results = Vec::new();
            for url in feeds {
                let result = providers
                    .feed(&url, MediaKind::Podcast)
                    .await
                    .map_err(|e| e.to_string());
                results.push((url, result));
            }
            Ok(Command::PodcastsRefreshed(results))
        });
        Ok(())
    }
    pub(super) fn start_automatic_download(&mut self) -> Result<()> {
        if self.automatic_busy
            || self.download_active.is_some()
            || !self.podcast_auto_download
            || !self.download_network_allowed()
        {
            return Ok(());
        }
        while let Some(media) = self.automatic_queue.pop_front() {
            if self.db.download_path(&media.id)?.is_some() {
                continue;
            }
            let existing = self.db.automatic_downloads()?;
            if existing
                .iter()
                .filter(|(_, _, group, _)| group == &media.group_id)
                .count()
                >= 10
            {
                continue;
            }
            let bytes: u64 = existing
                .iter()
                .filter_map(|(_, path, _, _)| std::fs::metadata(path).ok().map(|m| m.len()))
                .sum();
            let remaining = (2u64 * 1024 * 1024 * 1024).saturating_sub(bytes);
            if remaining < 1024 * 1024 {
                self.automatic_queue.clear();
                break;
            }
            let client = self.providers()?.client;
            let mut downloader = Downloader::new(client);
            downloader.max_bytes = remaining
                .min(512 * 1024 * 1024)
                .min(self.download_budget(&media.id)?);
            if downloader.max_bytes < 1024 * 1024 {
                self.automatic_queue.clear();
                break;
            }
            let dir = self.base.join("downloads");
            let (cancel, rx) = tokio::sync::watch::channel(false);
            self.automatic_cancel = Some(cancel);
            self.automatic_busy = true;
            self.job(async move {
                let result = downloader
                    .download(&media, &dir, rx, |_| {})
                    .await
                    .map_err(|e| e.to_string());
                Ok(Command::AutomaticDownload(media.id, result))
            });
            break;
        }
        Ok(())
    }
}
