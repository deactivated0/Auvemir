#[cfg(any(target_os = "windows", target_os = "macos"))]
#[path = "controls_desktop.rs"]
mod desktop;
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub use desktop::*;
#[cfg(target_os = "linux")]
#[path = "controls_linux.rs"]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::*;
#[cfg(any(target_os = "linux", target_os = "android", target_os = "ios"))]
mod mobile {
    use std::time::Duration;
    #[allow(dead_code)]
    #[derive(PartialEq, Eq)]
    pub enum SeekDirection {
        Forward,
        Backward,
    }
    pub struct MediaPosition(pub Duration);
    #[allow(dead_code)]
    pub enum MediaControlEvent {
        Play,
        Pause,
        Toggle,
        Next,
        Previous,
        Stop,
        SetVolume(f64),
        SetPosition(MediaPosition),
        Seek(SeekDirection),
        SeekBy(SeekDirection, Duration),
        OpenUri(String),
        Quit,
        Raise,
    }
    #[cfg(not(target_os = "linux"))]
    pub fn init(_: &slint::Window, _: impl Fn(MediaControlEvent) + Send + 'static) {}
    #[cfg(not(target_os = "linux"))]
    pub fn update(
        media: Option<&auvemir_core::model::Media>,
        playing: bool,
        position: u64,
        volume: f32,
        speed: f32,
        can_seek: bool,
    ) {
        crate::platform::now_playing(media, playing, position, volume, speed, can_seek);
    }
    #[cfg(not(target_os = "linux"))]
    pub fn shutdown() {}
}
#[cfg(any(target_os = "linux", target_os = "android", target_os = "ios"))]
pub use mobile::*;
