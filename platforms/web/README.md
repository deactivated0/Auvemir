# Auvemir Web

The browser target uses Slint and WebAssembly for its interface and the browser's
audio element for decoding and playback. It supports local file selection,
direct audio URLs, queue navigation, search, and seeking when the source permits it.

Build with `wasm-pack build --release --target web --out-dir pkg` from this
directory, then serve the directory over HTTP or HTTPS. Use HTTPS for deployment.
Browser files and their object URLs last for the current page session. Direct
streams must be playable by the browser and may be blocked by mixed-content
or server policies. Native integrations, offline persistence, and the full
desktop catalog and audio processing features are not yet available here.
Slint's canvas backend has limited screen-reader accessibility on the web.
