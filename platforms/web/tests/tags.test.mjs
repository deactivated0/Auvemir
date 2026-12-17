import test from "node:test";
import assert from "node:assert/strict";
globalThis.Audio = class extends EventTarget {};
globalThis.document = { body: { appendChild() {} }, createElement() { return new EventTarget(); } };
const { parse_audio_tags } = await import("../web_audio.js");
const ascii = s => [...new TextEncoder().encode(s)];
function frame(id, value) {
    const body = [3, ...ascii(value)], n = body.length;
    return [...ascii(id), 0, 0, 0, n, 0, 0, ...body];
}
test("reads ID3 title, artist, genre and year", () => {
    const data = [...frame("TIT2", "A song"), ...frame("TPE1", "Artist"), ...frame("TCON", "Jazz"), ...frame("TDRC", "2024-01-02")];
    const bytes = Uint8Array.from([...ascii("ID3"), 4, 0, 0, 0, 0, 0, data.length, ...data]);
    assert.deepEqual(parse_audio_tags(bytes), { title: "A song", artist: "Artist", genre: "Jazz", year: "2024" });
});
test("reads FLAC comments and tolerates truncated metadata", () => {
    const le = n => [n & 255, (n >> 8) & 255, (n >> 16) & 255, (n >> 24) & 255];
    const comments = ["TITLE=Track", "GENRE=Ambient", "DATE=1998"];
    const block = [...le(0), ...le(comments.length), ...comments.flatMap(s => [...le(s.length), ...ascii(s)])];
    const bytes = Uint8Array.from([...ascii("fLaC"), 0x84, 0, 0, block.length, ...block]);
    assert.deepEqual(parse_audio_tags(bytes), { title: "Track", genre: "Ambient", year: "1998" });
    assert.deepEqual(parse_audio_tags(bytes.slice(0, 10)), {});
});
