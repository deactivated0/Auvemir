# Auvemir Web

The browser target uses Slint and WebAssembly for its interface and the browser's
audio element for decoding and playback. It supports local file selection,
direct audio URLs, queue navigation, search, and seeking when the source permits it.
Radio Browser station search and Apple podcast directory search are available
on demand. Podcast charts and followed shows are also available. ID3v2 and FLAC tags support
local artist, album, genre and year searches. Followed shows persist when offline
storage is enabled. Podcast feeds and streams must allow browser access. Search and
feed failures are displayed in the player status.

Build with `wasm-pack build --release --target web --out-dir pkg` from this
directory, then serve the directory over HTTP or HTTPS. Use HTTPS for deployment.
Local files and URL entries can be saved by enabling offline library storage.
IndexedDB is limited to 500 entries and 1 GiB of local files, subject to browser
quota and eviction. The service worker caches the application shell on HTTPS or
localhost after the first visit. Remote streams still require a connection.
Clearing the queue also clears its saved entries. Direct
streams must be playable by the browser and may be blocked by mixed-content
or server policies. Native integrations, offline persistence, and the full
desktop catalog and audio processing features are not yet available here.
Slint's canvas backend has limited screen-reader accessibility on the web.
