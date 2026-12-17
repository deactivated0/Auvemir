# Implementation status

“Implemented” means connected source code, not validation on every platform or live account. This release does not complete the original product brief.

| Area | Implemented | Still required |
|---|---|---|
| Foundation | Rust core/desktop crates, Slint, SQLite migrations 1–10, bounded commands, lazy services | Stronger supervision/recovery and full lifecycle handling |
| Interface | Semantic dark/light desktop and phone layouts, animated navigation and interaction feedback with reduced motion, grouped settings, artwork-led home shelves, persistent/expanded player, real library views, labeled controls and shortcut guide | Full screen-reader/dynamic-text/device interaction tests and broader virtualization. Library artwork grid and local search filters for year, genre, duration and downloaded items are available. |
| Library | Incremental resilient imports, atomic metadata/fingerprint batches, progress/cancel, persistent stable sorting, tags, atomic tag editor, embedded/folder artwork, album/artist groups, favorites/literal search, genre/composer/year/decade indexing and browsing, full-text search | Folder detail and non UTF-8 path support remain limited. Desktop watched folders, exclusions and reviewed duplicate/missing-file cleanup are available. |
| Audio | CPAL, native decoding/Opus, bounded recycled PCM, producer-side EQ and pitch-preserving speed, seek/volume, optional local track ReplayGain and desktop output selection | Broad hardware profiling and automatic device recovery. Local music supports gapless transitions and optional crossfade. |
| Formats | 10 native fixtures plus four extended fixtures; optional FFmpeg | Device validation and a broader real-world corpus. Chained and family 1 multichannel Opus use stereo downmix. |
| Online music | Personal servers, authorized URLs, optional Invidious search/trending/direct AAC adapter | Native InnerTube extraction/accounts, full artist/album/playlists/recommendations, provider imports and sync |
| Servers | Subsonic/Navidrome songs, paged Subsonic/Audiobookshelf/WebDAV/Invidious results, nested WebDAV/Nextcloud folder browsing, Audiobookshelf catalog/book tracks/downloads and playback progress sync | Server bookmark sync, authenticated live validation |
| Books | Local folder grouping, LibriVox catalogs/RSS, chapter-file queues, embedded Nero/QuickTime chapters and seek, bookmarks, local resume, Audiobookshelf resume/progress sync, downloads, sleep timer and smart rewind | Broader narrator tag compatibility and seamless remote seeking |
| Podcasts | Directory search, country charts, category filters, RSS/Atom, subscriptions/manual refresh, episode progress/downloads, OPML | Silence skip and platform metered-network policy. RSS/Atom chapter URLs with bounded JSON parsing are available. Optional six-hour refresh and automatic downloads run while the app is active. Automatic downloads have a 2 GiB total cap and 10 per feed. Finished automatic downloads can be removed from the podcast page. |
| Radio | Radio Browser failover/search/trends, direct streams, bounded M3U/PLS resolution, reconnect attempts, custom stations/edit/delete, favorites and JSON/M3U import/export | Richer browse filters and explicit stream tests. ICY metadata and unencrypted HLS using optional FFmpeg are available. |
| Ambient | Generated noise/imported loops on shared mixer, per-layer volume, legacy and multiple named presets, OS media lifetime, mix pause/resume and focus restoration | Named-preset UI/device checks, licensed nature loops, battery tests |
| Capture | Explicit capture, pause/resume, level meter, buffer pool, writer, normal-exit finalization, recovery of interrupted WAV files, native file export and Android recording notification actions | Physical device tests, trash/share, waveform and interruption/device recovery |
| Lyrics | Embedded lyrics, LRCLIB/LRC/cache, virtualized timed lines, offset persistence, import/export, local editor, coalesced bounded lookups and tap-to-seek | Fresh native UI interaction checks and broader LRC corpus |
| Queue/playlists | Add/remove/reorder/play-next, shuffle/repeat/clear, restored queue, saved playlist management/M3U | Entry editor, CUE and remote playlist sync |
| Downloads | Pause/resume/entity checks, limits, free-space checks, BLAKE3 manifest verification and identity preservation | Queue UI, quotas/retention and mobile scheduling |
| Artwork | Bounded image decoding, local thumbnails, coalesced requests, four network slots and 128 MiB disk cache | Exact visible-row fetching, cancellation and full LRU behavior |
| History/scrobbling | Actual listening-time history/statistics, JSON backup/import, persistent retry queue, multi-service ListenBrainz/Last.fm/Libre.fm/Maloja adapters and now-playing submissions | Live accounts, Last.fm authorization UI, Live account checks. Artist, album and genre analytics are available. |
| OS | MPRIS/SMTC/macOS transport/metadata adapters, native audio and dialogs | Full platform/device verification, notifications, audio focus/routes and mobile background lifecycle |
| Web | Separate Slint/WebAssembly player with browser audio, local files, direct URLs, queue, search, seeking and volume | Desktop catalog parity, accessibility validation and browser/device testing. Opt-in IndexedDB storage supports offline playback |
| Security | No telemetry, opt-in connections, native credentials, URL/DNS checks, response bounds, redirect isolation, SQL parameters | Cast requires a manually verified SHA-256 TLS certificate fingerprint. Receiver certificates can rotate, requiring a new independent check. Google Cast device authentication and revocation validation remain unimplemented. Native credential-store device checks and comprehensive threat/recovery review remain pending. |
| Distribution | Public Linux/Windows/macOS quality CI; current Linux portable/DEB/RPM/Arch/AppImage extraction and executable verification; Android/iOS packaging sources and Flatpak build/runtime-check tooling | Current-source mobile/other-architecture release builds, actual Flatpak execution, clean-distribution installation, Apple SDK/device checks and release signing |

## Additional requested integrations

| Status | Integrations |
|---|---|
| Implemented, authenticated live checks pending | Last.fm, ListenBrainz, Maloja, compatible Koito/Multi-Scrobbler endpoints; WebDAV/Nextcloud; Navidrome/Subsonic; Audiobookshelf |
| Implemented, platform checks separately recorded | MPRIS, Windows SMTC, macOS Now Playing; supported OS media keys can forward Bluetooth transport events |
| Implemented, device validation pending | Chromecast discovery/control and local file streaming; iOS AirPlay route picker; Android foreground media service and paged media browser; Discord local IPC; encrypted cross-device metadata sync |
| Implemented, API credentials/live checks pending | MusicBrainz, AcoustID fingerprints, Genius metadata/links, Cover Art Archive, Fanart.tv, Spotify/Deezer metadata imports with persistent unmatched tracks, Libre.fm and now-playing submissions |
| Implemented | LRCLIB; offline scrobble queue; multi-service/custom scrobbling; artist listening-time analytics; JSON history backup/import |
| Implemented; device/API checks pending | Encrypted Listen Together rooms; compatible YouTube Music public-playlist metadata imports with a user API key |
| Source added; Apple SDK/provisioning checks pending | CarPlay paged library browsing and transport through the existing engine |

No accounts, commercial audio, example libraries, or fake integration controls are bundled. Live Radio Browser, LibriVox and podcast discovery are checked separately from mocks of authenticated protocols. User-supplied credentials, real devices, platform SDKs and further independent implementation are still necessary for the full brief.
