// Browser-owned audio keeps decoding and file access within browser permissions.
const audio = new Audio();
audio.preload = "metadata";
let tracks = [];
let current = -1;
let persistent = false;
let database = null;
let modifiedBeforeRestore = false;

function transaction(mode, action) {
    return new Promise((resolve, reject) => {
        if (!database) { reject(new Error("Browser storage is unavailable.")); return; }
        const tx = database.transaction(["library", "settings"], mode);
        let result;
        try { result = action(tx); } catch (error) { reject(error); return; }
        tx.oncomplete = () => resolve(result?.result);
        tx.onerror = () => reject(tx.error || new Error("Browser storage failed."));
        tx.onabort = () => reject(tx.error || new Error("Browser storage was aborted."));
    });
}

const ready = new Promise(resolve => {
    if (!globalThis.indexedDB) { resolve(); return; }
    const request = indexedDB.open("auvemir-browser", 1);
    request.onupgradeneeded = () => {
        request.result.createObjectStore("library", { keyPath: "id" });
        request.result.createObjectStore("settings");
    };
    request.onerror = () => resolve();
    request.onsuccess = async () => {
        database = request.result;
        database.onversionchange = () => { database.close(); database = null; };
        try {
            const enabled = await transaction("readonly", tx => tx.objectStore("settings").get("persistent"));
            if (enabled && !modifiedBeforeRestore) {
                const saved = await transaction("readonly", tx => tx.objectStore("library").getAll());
                for (const item of saved ?? []) {
                    tracks.push({ ...item, url: item.file ? URL.createObjectURL(item.file) : item.url, object: !!item.file });
                }
                persistent = true;
                status = "Saved library restored.";
                publish();
            }
        } catch (error) {
            status = "Could not restore browser storage: " + error.message;
            publish();
        }
        resolve();
    };
});

function stored(track) {
    return { id: track.id, title: track.title, source: track.source,
        file: track.file ?? null, url: track.file ? null : track.url };
}
function makeId() {
    return globalThis.crypto?.randomUUID?.() ?? Date.now() + "-" + Math.random().toString(36).slice(2);
}
async function saveTracks() {
    await ready;
    if (!persistent) return;
    try {
        if (tracks.length > 500) throw new Error("The saved library is limited to 500 items.");
        if (tracks.reduce((total, track) => total + (track.file?.size ?? 0), 0) > 1024 ** 3)
            throw new Error("The saved library is limited to 1 GiB.");
        await transaction("readwrite", tx => {
            const store = tx.objectStore("library");
            store.clear();
            for (const track of tracks) store.put(stored(track));
            tx.objectStore("settings").put(true, "persistent");
        });
    } catch (error) {
        status = "Could not save the library: " + error.message;
        publish();
        throw error;
    }
}
export async function set_persistence(enabled) {
    await ready;
    modifiedBeforeRestore = true;
    if (enabled) {
        persistent = true;
        try { await saveTracks(); status = "Library saved for offline use."; }
        catch (_) { persistent = false; }
    } else {
        try {
            await transaction("readwrite", tx => {
                tx.objectStore("library").clear();
                tx.objectStore("settings").delete("persistent");
            });
            persistent = false;
            status = "Saved browser library removed.";
        } catch (error) { status = "Could not remove saved library: " + error.message; }
    }
    publish();
}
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
        persistent,
        position: Number.isFinite(audio.currentTime) ? audio.currentTime : 0,
        duration: Number.isFinite(audio.duration) ? audio.duration : 0,
    }));
}

export function subscribe(callback) {
    listener = callback;
    publish();
    void ready.then(publish);
}

export function pick_files() {
    picker.click();
}

picker.addEventListener("change", () => {
    for (const file of picker.files ?? []) {
        tracks.push({ id: makeId(), title: file.name, source: "Local file", file, url: URL.createObjectURL(file), object: true });
    }
    picker.value = "";
    modifiedBeforeRestore = true;
    status = persistent ? "Local files added to the saved library." : "Local files are available until this page is closed.";
    if (persistent) void saveTracks().catch(() => {});
    publish();
});

export function open_url(value) {
    try {
        const url = new URL(value);
        if (!["https:", "http:"].includes(url.protocol) || url.username || url.password) {
            throw new Error("Use an HTTP or HTTPS audio URL without embedded credentials.");
        }
        tracks.push({ id: makeId(), title: decodeURIComponent(url.pathname.split("/").pop() || url.hostname),
            source: url.hostname, url: url.href, object: false });
        modifiedBeforeRestore = true;
        if (persistent) void saveTracks().catch(() => {});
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
    modifiedBeforeRestore = true;
    status = "Queue cleared.";
    if (persistent) void saveTracks().catch(() => {});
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
