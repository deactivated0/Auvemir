use serde::Deserialize;
use slint::{ComponentHandle, ModelRc, VecModel};
use std::cell::RefCell;
use wasm_bindgen::{closure::Closure, prelude::*};

slint::include_modules!();

#[wasm_bindgen(module = "/web_audio.js")]
extern "C" {
    fn subscribe(listener: &js_sys::Function);
    fn pick_files();
    fn open_url(url: &str);
    fn play_index(index: i32);
    fn toggle_audio();
    fn previous_audio();
    fn next_audio();
    fn seek_audio(seconds: f32);
    fn volume_audio(volume: f32);
    fn clear_audio();
    fn set_persistence(enabled: bool);
    fn discover(kind: i32, query: &str, country: &str);
    fn clear_discovery();
    fn open_result(index: i32);
    fn follow_current();
}

#[derive(Deserialize)]
struct Track {
    index: i32,
    title: String,
    source: String,
    #[serde(default)]
    artist: String,
    #[serde(default)]
    album: String,
    #[serde(default)]
    genre: String,
    #[serde(default)]
    year: String,
}

#[derive(Deserialize)]
struct Snapshot {
    tracks: Vec<Track>,
    results: Vec<Track>,
    title: String,
    status: String,
    playing: bool,
    persistent: bool,
    #[serde(rename = "canFollow")]
    can_follow: bool,
    following: bool,
    position: f32,
    duration: f32,
}

thread_local! {
    static WINDOW: RefCell<Option<WebWindow>> = const { RefCell::new(None) };
    static TRACKS: RefCell<Vec<Track>> = const { RefCell::new(Vec::new()) };
    static RESULTS: RefCell<Vec<Track>> = const { RefCell::new(Vec::new()) };
}

fn update_list(ui: &WebWindow) {
    let query = ui.get_query().to_lowercase();
    let genre = ui.get_genre_filter().to_lowercase();
    let year = ui.get_year_filter();
    let rows = (if ui.get_mode() == 0 {
        &TRACKS
    } else {
        &RESULTS
    })
    .with(|tracks| {
        tracks
            .borrow()
            .iter()
            .filter(|track| {
                ui.get_mode() != 0
                    || ([
                        &track.title,
                        &track.artist,
                        &track.album,
                        &track.genre,
                        &track.year,
                    ]
                    .iter()
                    .any(|value| value.to_lowercase().contains(&query))
                        && track.genre.to_lowercase().contains(&genre)
                        && (year.is_empty() || track.year == year.as_str()))
            })
            .map(|track| WebTrack {
                index: track.index,
                title: track.title.clone().into(),
                source: track.source.clone().into(),
            })
            .collect::<Vec<_>>()
    });
    ui.set_tracks(ModelRc::new(VecModel::from(rows)));
}

#[wasm_bindgen(start)]
pub fn start() -> Result<(), JsValue> {
    let ui = WebWindow::new().map_err(|error| JsValue::from_str(&error.to_string()))?;
    ui.on_pick_files(|| pick_files());
    ui.on_open_url(|url| open_url(url.as_str()));
    let weak = ui.as_weak();
    ui.on_play(move |index| {
        if weak.upgrade().is_some_and(|ui| ui.get_mode() != 0) {
            open_result(index);
        } else {
            play_index(index);
        }
    });
    ui.on_follow_current(follow_current);
    ui.on_discover(move |kind, query, country| discover(kind, query.as_str(), country.as_str()));
    let weak = ui.as_weak();
    ui.on_change_mode(move || {
        clear_discovery();
        if let Some(ui) = weak.upgrade() {
            update_list(&ui);
        }
    });
    ui.on_toggle(|| toggle_audio());
    ui.on_previous(|| previous_audio());
    ui.on_next(|| next_audio());
    ui.on_seek(|seconds| seek_audio(seconds));
    ui.on_volume(|volume| volume_audio(volume));
    ui.on_clear(|| clear_audio());
    ui.on_set_persistence(set_persistence);
    let weak = ui.as_weak();
    ui.on_filter_changed(move || {
        if let Some(ui) = weak.upgrade() {
            update_list(&ui);
        }
    });
    let weak = ui.as_weak();
    let listener = Closure::<dyn FnMut(String)>::new(move |json: String| {
        let Some(ui) = weak.upgrade() else { return };
        let Ok(snapshot) = serde_json::from_str::<Snapshot>(&json) else {
            return;
        };
        let changed = TRACKS.with(|tracks| {
            let mut tracks = tracks.borrow_mut();
            let changed = tracks.len() != snapshot.tracks.len()
                || tracks.iter().zip(&snapshot.tracks).any(|(a, b)| {
                    a.index != b.index
                        || a.title != b.title
                        || a.source != b.source
                        || a.genre != b.genre
                        || a.year != b.year
                });
            if changed {
                *tracks = snapshot.tracks;
            }
            changed
        });
        let results_changed = RESULTS.with(|results| {
            let mut results = results.borrow_mut();
            let changed = results.len() != snapshot.results.len()
                || results.iter().zip(&snapshot.results).any(|(a, b)| {
                    a.index != b.index
                        || a.title != b.title
                        || a.source != b.source
                        || a.genre != b.genre
                        || a.year != b.year
                });
            if changed {
                *results = snapshot.results;
            }
            changed
        });
        if changed || results_changed {
            update_list(&ui);
        }
        ui.set_now_title(snapshot.title.into());
        ui.set_status(snapshot.status.into());
        ui.set_playing(snapshot.playing);
        ui.set_persistent(snapshot.persistent);
        ui.set_can_follow(snapshot.can_follow);
        ui.set_following(snapshot.following);
        ui.set_progress(snapshot.position);
        ui.set_duration(snapshot.duration);
    });
    subscribe(listener.as_ref().unchecked_ref());
    listener.forget();
    ui.show()
        .map_err(|error| JsValue::from_str(&error.to_string()))?;
    WINDOW.with(|window| *window.borrow_mut() = Some(ui));
    slint::run_event_loop().map_err(|error| JsValue::from_str(&error.to_string()))
}
