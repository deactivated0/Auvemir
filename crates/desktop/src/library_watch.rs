use auvemir_core::model::MediaKind;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Root {
    pub path: PathBuf,
    pub kind: MediaKind,
}

pub fn load_roots(value: Option<String>) -> Vec<Root> {
    let values: Vec<(PathBuf, MediaKind)> = value
        .and_then(|v| serde_json::from_str(&v).ok())
        .unwrap_or_default();
    values
        .into_iter()
        .map(|(path, kind)| Root { path, kind })
        .collect()
}
pub fn save_roots(roots: &[Root]) -> anyhow::Result<String> {
    Ok(serde_json::to_string(
        &roots.iter().map(|r| (&r.path, r.kind)).collect::<Vec<_>>(),
    )?)
}
pub fn load_exclusions(value: Option<String>) -> Vec<PathBuf> {
    value
        .and_then(|v| serde_json::from_str(&v).ok())
        .unwrap_or_default()
}
pub fn absolute_path(path: &str) -> anyhow::Result<PathBuf> {
    let path = Path::new(path.trim());
    anyhow::ensure!(!path.as_os_str().is_empty(), "Enter a path first");
    Ok(if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    }
    .canonicalize()
    .unwrap_or_else(|_| {
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir().unwrap_or_default().join(path)
        }
    }))
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub struct Watcher {
    _watcher: notify::RecommendedWatcher,
}
#[cfg(not(any(target_os = "android", target_os = "ios")))]
impl Watcher {
    pub fn new(roots: &[Root], changed: impl Fn() + Send + 'static) -> anyhow::Result<Self> {
        use notify::Watcher as _;
        use std::{
            sync::{
                Arc,
                atomic::{AtomicBool, Ordering},
                mpsc,
            },
            time::Duration,
        };
        let (tx, rx) = mpsc::sync_channel(64);
        let overflow = Arc::new(AtomicBool::new(false));
        let flag = overflow.clone();
        let mut watcher =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                if event
                    .as_ref()
                    .map_or(true, |e| !matches!(e.kind, notify::EventKind::Access(_)))
                    && tx.try_send(()).is_err()
                {
                    flag.store(true, Ordering::Relaxed);
                }
            })?;
        for root in roots {
            if root.path.is_dir()
                && let Err(error) = watcher.watch(&root.path, notify::RecursiveMode::Recursive)
            {
                tracing::warn!(path = %root.path.display(), %error, "Could not watch library folder");
            }
        }
        std::thread::Builder::new()
            .name("library-watch".into())
            .spawn(move || {
                while rx.recv().is_ok() {
                    while rx.recv_timeout(Duration::from_millis(750)).is_ok() {}
                    overflow.store(false, Ordering::Relaxed);
                    changed();
                }
            })?;
        Ok(Self { _watcher: watcher })
    }
}
#[cfg(any(target_os = "android", target_os = "ios"))]
pub struct Watcher;
#[cfg(any(target_os = "android", target_os = "ios"))]
impl Watcher {
    pub fn new(_: &[Root], _: impl Fn() + Send + 'static) -> anyhow::Result<Self> {
        Ok(Self)
    }
}
