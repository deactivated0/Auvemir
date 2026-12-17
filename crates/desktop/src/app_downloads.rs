use super::*;
use crate::download_queue::State;

impl Worker {
    pub(super) fn download_network_allowed(&self) -> bool {
        self.allow_metered_downloads || crate::platform::network_unmetered()
    }

    pub(super) fn download_budget(&self, id: &str) -> Result<u64> {
        const GIB: u64 = 1024 * 1024 * 1024;
        let limit = [1, 2, 5, 10, 20, 50][self.download_quota_index] * GIB;
        let dir = self.base.join("downloads");
        let key = auvemir_core::model::stable_id("download", id);
        let mut used = 0u64;
        if dir.exists() {
            for entry in std::fs::read_dir(&dir)? {
                let entry = entry?;
                let path = entry.path();
                let metadata = std::fs::symlink_metadata(&path)?;
                if !metadata.is_file() || path.file_stem().and_then(|s| s.to_str()) == Some(&key) {
                    continue;
                }
                if matches!(
                    path.extension().and_then(|s| s.to_str()),
                    Some("audio" | "part")
                ) {
                    used = used.saturating_add(metadata.len());
                }
            }
        }
        Ok(limit.saturating_sub(used).min(2 * GIB))
    }

    fn save_download_queue(&self) -> Result<()> {
        self.db.set(
            "download-queue-v1",
            &serde_json::to_string(&self.download_queue)?,
        )
    }

    pub(super) fn enqueue_download(&mut self, media: Media) -> Result<()> {
        anyhow::ensure!(
            media.kind.long_form() && media.is_remote(),
            "Only remote podcasts and audiobooks can be queued"
        );
        if self.db.download_path(&media.id)?.is_some() {
            self.status = "This audio is already downloaded.".into();
            return Ok(());
        }
        if self.db.get(&media.id)?.is_none() {
            self.db.upsert(std::slice::from_ref(&media))?;
        }
        if !self.download_queue.enqueue(&media.id, &media.title) {
            self.status = "This audio is already queued, or the queue is full.".into();
            return Ok(());
        }
        self.save_download_queue()?;
        self.status = "Download queued.".into();
        self.next_download_check = Instant::now();
        if self.download_queue_view {
            self.show_download_queue()?;
        }
        Ok(())
    }

    pub(super) fn start_queued_download(&mut self) -> Result<()> {
        if !self.download_network_allowed() {
            // Preserve the requested queue when the network changes.
            if let Some(cancel) = &self.download_cancel {
                let _ = cancel.send(true);
            }
            if let Some(cancel) = &self.automatic_cancel {
                let _ = cancel.send(true);
            }
            return Ok(());
        }
        if self.download_active.is_some() || self.automatic_busy {
            return Ok(());
        }
        while let Some(id) = self.download_queue.next().map(str::to_owned) {
            let Some(media) = self.db.get(&id)? else {
                self.download_queue.set(
                    &id,
                    State::Failed("Audio is no longer in the library".into()),
                );
                continue;
            };
            if self.db.download_path(&id)?.is_some() {
                self.download_queue.remove(&id);
                continue;
            }
            let budget = self.download_budget(&id)?;
            if budget < 1024 * 1024 {
                self.download_queue
                    .set(&id, State::Failed("Download storage limit reached".into()));
                continue;
            }
            let setup = (|| -> Result<_> {
                let client = self.providers()?.client;
                let server = self
                    .servers
                    .iter()
                    .find(|s| media.provider == format!("server:{}", s.id))
                    .cloned();
                let secret = server
                    .as_ref()
                    .map(|s| crate::credentials::load(&s.id))
                    .transpose()?;
                Ok((client, server, secret))
            })();
            let (client, server, secret) = match setup {
                Ok(value) => value,
                Err(error) => {
                    self.download_queue
                        .set(&id, State::Failed(error.to_string()));
                    continue;
                }
            };
            let dir = self.base.join("downloads");
            let (cancel, rx) = tokio::sync::watch::channel(false);
            self.download_cancel = Some(cancel);
            self.download_active = Some(id.clone());
            self.download_progress = None;
            self.status = "Downloading authorized audio…".into();
            let tx = self.tx.clone();
            let job_id = id.clone();
            self.job(async move {
                let result = async {
                    let (source, mut downloader) =
                        if let (Some(server), Some(secret)) = (server, secret) {
                            let resolved = server.resolve(&secret, &media).await?;
                            let mut source = media.clone();
                            source.location = resolved.location;
                            (source, Downloader::personal_server(resolved.client))
                        } else {
                            (media, Downloader::new(client))
                        };
                    downloader.max_bytes = budget;
                    downloader
                        .download(&source, &dir, rx, move |progress| {
                            let _ = tx.try_send(Command::DownloadProgress(
                                job_id.clone(),
                                progress.received,
                                progress.total,
                            ));
                        })
                        .await
                }
                .await
                .map_err(|error| error.to_string());
                Ok(Command::DownloadResult(id, result))
            });
            break;
        }
        self.save_download_queue()?;
        if self.download_queue_view {
            self.show_download_queue()?;
        }
        Ok(())
    }

    pub(super) fn finish_download(
        &mut self,
        id: String,
        result: std::result::Result<PathBuf, String>,
    ) -> Result<()> {
        if self.download_active.as_deref() != Some(&id) {
            return Ok(());
        }
        let canceled = self
            .download_cancel
            .take()
            .is_some_and(|sender| *sender.borrow());
        self.download_active = None;
        self.download_progress = None;
        match result {
            Ok(path) => {
                self.db
                    .attach_download(&id, path.to_str().context("Download path is not UTF-8")?)?;
                self.download_queue.remove(&id);
                self.rooms.missing = None;
                self.status = "Download complete.".into();
            }
            Err(error) if canceled => {
                // A user pause sets Paused before cancellation. A network pause stays Queued.
                let _ = error;
                self.status = "Download paused.".into();
            }
            Err(error) => {
                self.download_queue.set(&id, State::Failed(error.clone()));
                self.status = format!("Download failed: {error}");
            }
        }
        self.save_download_queue()?;
        self.next_download_check = Instant::now();
        if self.download_queue_view {
            self.show_download_queue()?;
        } else {
            self.refresh()?;
        }
        Ok(())
    }

    pub(super) fn show_download_queue(&mut self) -> Result<()> {
        self.download_queue_view = true;
        self.download_queue_selected = None;
        self.page = 9;
        self.playlist_filter = None;
        self.recommendations_view = false;
        self.view.clear();
        self.view_dirty = true;
        self.collections = self
            .download_queue
            .entries
            .iter()
            .map(|entry| {
                let status = if self.download_active.as_deref() == Some(&entry.id) {
                    self.download_progress
                        .map(|(n, total)| match total {
                            Some(total) if total > 0 => {
                                format!("Downloading {:.0}%", n as f64 * 100.0 / total as f64)
                            }
                            _ => format!("Downloading {:.1} MiB", n as f64 / 1048576.0),
                        })
                        .unwrap_or_else(|| "Starting".into())
                } else {
                    match &entry.state {
                        State::Queued => "Queued".into(),
                        State::Paused => "Paused".into(),
                        State::Failed(error) => format!("Failed: {error}"),
                    }
                };
                (format!("dl-job:{}", entry.id), entry.title.clone(), status)
            })
            .collect();
        self.status = if self.download_queue.entries.is_empty() {
            "Download queue is empty. Use the download button on a podcast or audiobook.".into()
        } else {
            "Select a download to manage it.".into()
        };
        Ok(())
    }

    pub(super) fn remove_download(&mut self, id: &str) -> Result<()> {
        anyhow::ensure!(
            self.deleting_download.is_none(),
            "Another offline copy is being removed"
        );
        anyhow::ensure!(
            !self.current.as_ref().is_some_and(|m| m.id == id),
            "Stop playing this audio before removing it"
        );
        let path = PathBuf::from(
            self.db
                .download_path(id)?
                .context("No offline copy exists")?,
        );
        let dir = self.base.join("downloads");
        let id = id.to_owned();
        self.deleting_download = Some(id.clone());
        self.collections.clear();
        self.status = "Verifying and removing the managed offline copy.".into();
        self.job(async move {
            let result = auvemir_core::downloads::remove_automatic_download(&dir, &path, &id)
                .await
                .map_err(|error| error.to_string());
            Ok(Command::DownloadDeleted(id, result))
        });
        Ok(())
    }

    pub(super) fn download_collection(&mut self, id: &str) -> Result<bool> {
        if id == "dl-back" {
            self.show_download_queue()?;
        } else if let Some(id) = id.strip_prefix("dl-job:") {
            self.download_queue_selected = Some(id.into());
            let entry = self
                .download_queue
                .entries
                .iter()
                .find(|entry| entry.id == id)
                .context("Download is no longer queued")?;
            self.collections = if self.download_active.as_deref() == Some(id) {
                vec![(
                    format!("dl-pause:{id}"),
                    "Pause".into(),
                    entry.title.clone(),
                )]
            } else {
                let mut actions = Vec::new();
                if entry.state != State::Queued {
                    actions.push((
                        format!("dl-resume:{id}"),
                        "Resume".into(),
                        entry.title.clone(),
                    ));
                } else {
                    actions.push((
                        format!("dl-pause:{id}"),
                        "Pause".into(),
                        entry.title.clone(),
                    ));
                }
                actions.push((
                    format!("dl-remove:{id}"),
                    "Remove from queue".into(),
                    "Delete any partial download for this item".into(),
                ));
                actions
            };
            self.collections
                .push(("dl-back".into(), "Back to queue".into(), String::new()));
            self.status = entry.title.clone();
        } else if let Some(id) = id.strip_prefix("dl-pause:") {
            self.download_queue.set(id, State::Paused);
            if self.download_active.as_deref() == Some(id)
                && let Some(cancel) = &self.download_cancel
            {
                let _ = cancel.send(true);
            }
            self.save_download_queue()?;
            self.show_download_queue()?;
        } else if let Some(id) = id.strip_prefix("dl-resume:") {
            self.download_queue.set(id, State::Queued);
            self.save_download_queue()?;
            self.next_download_check = Instant::now();
            self.show_download_queue()?;
        } else if let Some(id) = id.strip_prefix("dl-remove:") {
            anyhow::ensure!(
                self.download_active.as_deref() != Some(id),
                "Pause the active download first"
            );
            auvemir_core::downloads::remove_partial_download(&self.base.join("downloads"), id)?;
            self.download_queue.remove(id);
            self.save_download_queue()?;
            self.show_download_queue()?;
        } else {
            self.download_queue_view = false;
            return Ok(false);
        }
        Ok(true)
    }
}
