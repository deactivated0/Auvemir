use super::*;

impl Worker {
    pub(super) fn restart_library_watcher(&mut self) -> Result<()> {
        self.library_watcher.take();
        let tx = self.tx.clone();
        self.library_watcher = Some(crate::library_watch::Watcher::new(
            &self.library_roots,
            move || {
                let _ = tx.send(Command::LibraryChanged);
            },
        )?);
        Ok(())
    }
    pub(super) fn start_watch_scan(&mut self) -> Result<()> {
        if self.watch_busy || self.scanning {
            self.watch_pending = true;
            return Ok(());
        }
        self.watch_pending = false;
        if self.library_roots.is_empty() {
            return Ok(());
        }
        let roots = self.library_roots.clone();
        let exclusions = self.library_exclusions.clone();
        let known = self.db.fingerprints()?;
        let artwork = self.base.join("artwork");
        let tx = self.tx.clone();
        self.watch_busy = true;
        self.job(async move {
            let result = tokio::task::spawn_blocking(move || -> Result<()> {
                for root in roots {
                    if !root.path.is_dir() {
                        continue;
                    }
                    auvemir_core::library::scan_batched_excluding(
                        &root.path,
                        root.kind,
                        &known,
                        Arc::new(AtomicBool::new(false)),
                        Some(&artwork),
                        &exclusions,
                        |scan| {
                            tx.send(Command::WatchScanned(scan))
                                .map_err(|_| anyhow::anyhow!("Library worker stopped"))
                        },
                    )?;
                }
                Ok(())
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r.map_err(|e| e.to_string()));
            Ok(Command::WatchFinished(result))
        });
        Ok(())
    }
}
