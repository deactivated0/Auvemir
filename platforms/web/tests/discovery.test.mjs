import test from "node:test";
import assert from "node:assert/strict";
class FakeAudio extends EventTarget {
    paused = true;
    ended = false;
    currentTime = 0;
    duration = 120;
    play() { this.paused = false; return Promise.resolve(); }
}
globalThis.Audio = FakeAudio;
globalThis.document = { body: { appendChild() {} }, createElement() { return new EventTarget(); } };
const audio = await import("../web_audio.js");
test("radio and podcast discovery validate and expose results", async () => {
    let state, requested;
    audio.subscribe(json => { state = JSON.parse(json); });
    globalThis.fetch = async url => {
        requested = new URL(url);
        return Response.json([{ name: "Station", country: "Iraq", url_resolved: "https://example.org/live" },
            { name: "Invalid", url_resolved: "file:///private" }]);
    };
    await audio.discover(1, "", "iq");
    assert.equal(requested.searchParams.get("countrycode"), "IQ");
    assert.equal(state.results.length, 1);
    await audio.open_result(0);
    assert.equal(state.tracks.length, 1);
    globalThis.fetch = async () => Response.json({ results: [{ collectionName: "Show", feedUrl: "https://example.org/feed" }] });
    await audio.discover(2, "technology", "us");
    assert.equal(state.results[0].title, "Show");
    await audio.discover(2, "technology", "invalid");
    assert.match(state.status, /two letter/);
    audio.clear_discovery();
    assert.equal(state.results.length, 0);
});
