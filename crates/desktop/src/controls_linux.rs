//! MPRIS service for Linux. The application owns playback and publishes its state.
use super::{MediaControlEvent as Event, MediaPosition, SeekDirection};
use auvemir_core::model::{Media, stable_id};
use std::{
    cell::RefCell,
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::watch;
use zbus::zvariant::{ObjectPath, Value};

const PATH: &str = "/org/mpris/MediaPlayer2";
type Handler = Arc<Mutex<dyn Fn(Event) + Send>>;

#[derive(Clone, Default, PartialEq)]
struct State {
    media: Option<Media>,
    playing: bool,
    position: u64,
    volume: f64,
    speed: f64,
    seek: bool,
}

struct Root(Handler);
#[zbus::interface(name = "org.mpris.MediaPlayer2")]
impl Root {
    fn raise(&self) {
        (self.0.lock().unwrap())(Event::Raise);
    }
    fn quit(&self) {
        (self.0.lock().unwrap())(Event::Quit);
    }
    #[zbus(property)]
    fn can_quit(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_raise(&self) -> bool {
        true
    }
    #[zbus(property, name = "HasTrackList")]
    fn has_track_list(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn identity(&self) -> &str {
        "Auvemir"
    }
    #[zbus(property)]
    fn desktop_entry(&self) -> &str {
        "auvemir"
    }
    #[zbus(property)]
    fn supported_uri_schemes(&self) -> Vec<&str> {
        vec![]
    }
    #[zbus(property)]
    fn supported_mime_types(&self) -> Vec<&str> {
        vec![]
    }
}

struct Player {
    state: State,
    handler: Handler,
}
impl Player {
    fn track_path(&self) -> String {
        match &self.state.media {
            Some(media) => format!(
                "/org/mpris/MediaPlayer2/track/{}",
                stable_id("mpris", &media.id)
            ),
            None => "/org/mpris/MediaPlayer2/TrackList/NoTrack".into(),
        }
    }
    fn send(&self, event: Event) {
        (self.handler.lock().unwrap())(event);
    }
}
#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl Player {
    fn next(&self) {
        self.send(Event::Next);
    }
    fn previous(&self) {
        self.send(Event::Previous);
    }
    fn play(&self) {
        self.send(Event::Play);
    }
    fn pause(&self) {
        self.send(Event::Pause);
    }
    fn play_pause(&self) {
        self.send(Event::Toggle);
    }
    fn stop(&self) {
        self.send(Event::Stop);
    }
    fn seek(&self, offset: i64) {
        if self.state.seek && offset != 0 {
            let direction = if offset > 0 {
                SeekDirection::Forward
            } else {
                SeekDirection::Backward
            };
            self.send(Event::SeekBy(
                direction,
                Duration::from_micros(offset.unsigned_abs()),
            ));
        }
    }
    fn set_position(&self, track_id: ObjectPath<'_>, position: i64) {
        if self.state.seek && position >= 0 && track_id.as_str() == self.track_path() {
            let micros = position as u64;
            let within = self.state.media.as_ref().is_some_and(|m| {
                m.duration_ms == 0 || micros <= m.duration_ms.saturating_mul(1000)
            });
            if within {
                self.send(Event::SetPosition(MediaPosition(Duration::from_micros(
                    micros,
                ))));
            }
        }
    }
    #[zbus(property)]
    fn playback_status(&self) -> &str {
        if self.state.media.is_none() {
            "Stopped"
        } else if self.state.playing {
            "Playing"
        } else {
            "Paused"
        }
    }
    #[zbus(property)]
    fn metadata(&self) -> HashMap<&str, Value<'static>> {
        let mut values = HashMap::new();
        if let Some(media) = &self.state.media {
            if let Ok(path) = ObjectPath::try_from(self.track_path()) {
                values.insert("mpris:trackid", Value::from(path));
            }
            if media.duration_ms > 0 {
                values.insert(
                    "mpris:length",
                    Value::from(media.duration_ms.saturating_mul(1000).min(i64::MAX as u64) as i64),
                );
            }
            values.insert("xesam:title", Value::from(media.title.clone()));
            values.insert("xesam:album", Value::from(media.album.clone()));
            values.insert("xesam:artist", Value::from(vec![media.artist.clone()]));
            if let Some(cover) = media
                .artwork
                .as_deref()
                .filter(|p| !p.starts_with("http"))
                .and_then(|p| url::Url::from_file_path(p).ok())
            {
                values.insert("mpris:artUrl", Value::from(cover.to_string()));
            }
        }
        values
    }
    #[zbus(property)]
    fn volume(&self) -> f64 {
        self.state.volume
    }
    #[zbus(property)]
    fn set_volume(&self, value: f64) {
        if value.is_finite() {
            self.send(Event::SetVolume(value.clamp(0.0, 1.0)));
        }
    }
    #[zbus(property(emits_changed_signal = "false"))]
    fn position(&self) -> i64 {
        self.state
            .position
            .saturating_mul(1000)
            .min(i64::MAX as u64) as i64
    }
    #[zbus(property)]
    fn rate(&self) -> f64 {
        self.state.speed.max(0.5)
    }
    #[zbus(property)]
    fn minimum_rate(&self) -> f64 {
        0.5
    }
    #[zbus(property)]
    fn maximum_rate(&self) -> f64 {
        2.0
    }
    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_play(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_pause(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_seek(&self) -> bool {
        self.state.seek
    }
    #[zbus(property)]
    fn can_control(&self) -> bool {
        true
    }
}

thread_local! {
    static UPDATES: RefCell<Option<watch::Sender<State>>> = const { RefCell::new(None) };
}

async fn serve(handler: Handler, mut updates: watch::Receiver<State>) -> zbus::Result<()> {
    let connection = zbus::connection::Builder::session()?
        .serve_at(PATH, Root(handler.clone()))?
        .serve_at(
            PATH,
            Player {
                state: State::default(),
                handler,
            },
        )?
        .name("org.mpris.MediaPlayer2.auvemir")?
        .build()
        .await?;
    let player = connection
        .object_server()
        .interface::<_, Player>(PATH)
        .await?;
    while updates.changed().await.is_ok() {
        let state = updates.borrow_and_update().clone();
        let mut interface = player.get_mut().await;
        let previous = std::mem::replace(&mut interface.state, state);
        let current = &interface.state;
        let metadata = previous.media != current.media;
        let playback = previous.playing != current.playing
            || previous.media.is_some() != current.media.is_some();
        let volume = previous.volume != current.volume;
        let rate = previous.speed != current.speed;
        if metadata {
            interface.metadata_changed(player.signal_emitter()).await?;
        }
        if playback {
            interface
                .playback_status_changed(player.signal_emitter())
                .await?;
        }
        if volume {
            interface.volume_changed(player.signal_emitter()).await?;
        }
        if rate {
            interface.rate_changed(player.signal_emitter()).await?;
        }
        if previous.seek != interface.state.seek {
            interface.can_seek_changed(player.signal_emitter()).await?;
        }
    }
    Ok(())
}

pub fn init(_: &slint::Window, handler: impl Fn(Event) + Send + 'static) {
    if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() {
        return;
    }
    let (tx, rx) = watch::channel(State::default());
    let handler: Handler = Arc::new(Mutex::new(handler));
    std::thread::spawn(move || {
        let result = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(anyhow::Error::from)
            .and_then(|runtime| {
                runtime
                    .block_on(serve(handler, rx))
                    .map_err(anyhow::Error::from)
            });
        if let Err(error) = result {
            tracing::warn!("Linux media controls unavailable: {error}");
        }
    });
    UPDATES.with(|slot| *slot.borrow_mut() = Some(tx));
}

pub fn update(
    media: Option<&Media>,
    playing: bool,
    position: u64,
    volume: f32,
    speed: f32,
    can_seek: bool,
) {
    UPDATES.with(|slot| {
        if let Some(tx) = slot.borrow().as_ref() {
            tx.send_if_modified(|previous| {
                let next = State {
                    media: media.cloned(),
                    playing,
                    position,
                    volume: volume.into(),
                    speed: speed.into(),
                    seek: can_seek,
                };
                if *previous == next {
                    false
                } else {
                    *previous = next;
                    true
                }
            });
        }
    });
}

pub fn shutdown() {
    UPDATES.with(|slot| {
        slot.borrow_mut().take();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    // Run in a private session with dbus-run-session and AUVEMIR_TEST_MPRIS=1.
    #[tokio::test]
    async fn mpris_session_round_trip() {
        if std::env::var_os("AUVEMIR_TEST_MPRIS").is_none() {
            return;
        }
        let (events, received) = std::sync::mpsc::channel();
        let handler: Handler = Arc::new(Mutex::new(move |event| {
            let _ = events.send(event);
        }));
        let (updates, receiver) = watch::channel(State::default());
        let service = tokio::spawn(serve(handler, receiver));
        let connection = zbus::Connection::session().await.unwrap();
        let proxy = zbus::proxy::Builder::<zbus::Proxy<'_>>::new(&connection)
            .destination("org.mpris.MediaPlayer2.auvemir")
            .unwrap()
            .path(PATH)
            .unwrap()
            .interface("org.mpris.MediaPlayer2.Player")
            .unwrap()
            .cache_properties(zbus::proxy::CacheProperties::No)
            .build()
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if proxy.get_property::<String>("PlaybackStatus").await.is_ok() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .unwrap();
        let media = Media::new(
            auvemir_core::model::MediaKind::LocalMusic,
            "test",
            "/test/song.flac",
            "Test song",
        );
        updates
            .send(State {
                media: Some(media),
                playing: true,
                position: 1234,
                volume: 0.5,
                speed: 1.25,
                seek: true,
            })
            .unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(
            proxy
                .get_property::<String>("PlaybackStatus")
                .await
                .unwrap(),
            "Playing"
        );
        assert_eq!(
            proxy.get_property::<i64>("Position").await.unwrap(),
            1_234_000
        );
        proxy.call::<_, _, ()>("Pause", &()).await.unwrap();
        assert!(matches!(received.try_recv(), Ok(Event::Pause)));
        proxy.call::<_, _, ()>("Seek", &(-500_i64,)).await.unwrap();
        assert!(
            matches!(received.try_recv(), Ok(Event::SeekBy(SeekDirection::Backward, d)) if d == Duration::from_micros(500))
        );
        proxy.set_property("Volume", 0.25_f64).await.unwrap();
        assert!(matches!(received.try_recv(), Ok(Event::SetVolume(v)) if v == 0.25));
        let metadata = proxy
            .get_property::<HashMap<String, zbus::zvariant::OwnedValue>>("Metadata")
            .await
            .unwrap();
        assert!(metadata.contains_key("mpris:trackid"));
        assert!(metadata.contains_key("xesam:title"));
        drop(updates);
        service.await.unwrap().unwrap();
    }
}
