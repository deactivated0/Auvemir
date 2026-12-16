// Browser-owned audio keeps decoding and file access within browser permissions.
const audio = new Audio();
audio.preload = "metadata";
let tracks = [];
let current = -1;
let listener = () => {};
let status = "Choose local files or add a direct audio URL.";
const picker = document.createElement("input");
picker.type = "file";
picker.accept = "audio/*,.flac,.opus,.m4b";
picker.multiple = true;
picker.hidden = true;
document.body.appendChild(picker);

function publish() {
    listener(JSON.stringify({
        tracks: tracks.map((track, index) => ({ index, title: track.title, source: track.source })),
        title: tracks[current]?.title ?? "Nothing playing",
        status,
        playing: !audio.paused && !audio.ended,
        position: Number.isFinite(audio.currentTime) ? audio.currentTime : 0,
        duration: Number.isFinite(audio.duration) ? audio.duration : 0,
    }));
}

export function subscribe(callback) {
    listener = callback;
    publish();
}

export function pick_files() {
    picker.click();
}

picker.addEventListener("change", () => {
    for (const file of picker.files ?? []) {
        tracks.push({ title: file.name, source: "Local file", url: URL.createObjectURL(file), object: true });
    }
    picker.value = "";
    status = "Local files are available until this page is closed.";
    publish();
});

export function open_url(value) {
    try {
        const url = new URL(value);
        if (!["https:", "http:"].includes(url.protocol) || url.username || url.password) {
            throw new Error("Use an HTTP or HTTPS audio URL without embedded credentials.");
        }
        tracks.push({ title: decodeURIComponent(url.pathname.split("/").pop() || url.hostname),
            source: url.hostname, url: url.href, object: false });
        status = "URL added to the queue.";
    } catch (error) {
        status = String(error.message || error);
    }
    publish();
}

export function play_index(index) {
    if (!tracks[index]) return;
    current = index;
    audio.src = tracks[index].url;
    status = "Loading audio…";
    audio.play().catch(error => {
        status = "Playback failed: " + error.message;
        publish();
    });
    publish();
}

export function toggle_audio() {
    if (current < 0) { play_index(0); return; }
    if (audio.paused) {
        audio.play().catch(error => { status = "Playback failed: " + error.message; publish(); });
    } else audio.pause();
}

export function previous_audio() {
    if (current > 0) play_index(current - 1);
    else if (current >= 0) seek_audio(0);
}

export function next_audio() {
    if (current + 1 < tracks.length) play_index(current + 1);
}

export function seek_audio(seconds) {
    if (Number.isFinite(audio.duration)) audio.currentTime = Math.max(0, Math.min(audio.duration, seconds));
}

export function volume_audio(volume) {
    audio.volume = Math.max(0, Math.min(1, volume));
}

export function clear_audio() {
    audio.pause();
    audio.removeAttribute("src");
    audio.load();
    for (const track of tracks) if (track.object) URL.revokeObjectURL(track.url);
    tracks = [];
    current = -1;
    status = "Queue cleared.";
    publish();
}

audio.addEventListener("ended", () => {
    if (current + 1 < tracks.length) next_audio();
    else { status = "End of queue."; publish(); }
});
for (const event of ["timeupdate", "play", "pause", "loadedmetadata", "durationchange"]) {
    audio.addEventListener(event, () => {
        if (event === "play") status = "Playing.";
        publish();
    });
}
audio.addEventListener("error", () => {
    if (current >= 0) { status = "The browser could not play this audio source."; publish(); }
});
