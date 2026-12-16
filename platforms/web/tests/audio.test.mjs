import test from "node:test";
import assert from "node:assert/strict";

class FakeAudio extends EventTarget {
    paused = true;
    ended = false;
    currentTime = 0;
    duration = 120;
    volume = 1;
    play() {
        this.paused = false;
        this.dispatchEvent(new Event("play"));
        return Promise.resolve();
    }
    pause() {
        this.paused = true;
        this.dispatchEvent(new Event("pause"));
    }
    removeAttribute() {}
    load() {}
}

globalThis.Audio = FakeAudio;
globalThis.document = {
    body: { appendChild() {} },
    createElement() { return new EventTarget(); },
};
const audio = await import("../web_audio.js");

test("queue validates URLs and advances playback", () => {
    let state;
    audio.subscribe(json => { state = JSON.parse(json); });
    audio.open_url("file:///etc/passwd");
    assert.equal(state.tracks.length, 0);
    audio.open_url("https://example.org/one.mp3");
    audio.open_url("https://example.org/two.mp3");
    assert.equal(state.tracks.length, 2);
    audio.play_index(0);
    assert.equal(state.title, "one.mp3");
    assert.equal(state.playing, true);
    audio.next_audio();
    assert.equal(state.title, "two.mp3");
    audio.previous_audio();
    assert.equal(state.title, "one.mp3");
    audio.toggle_audio();
    assert.equal(state.playing, false);
    audio.clear_audio();
    assert.equal(state.tracks.length, 0);
});
