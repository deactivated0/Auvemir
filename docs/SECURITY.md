# Security and validation status

The security workflow runs `cargo audit --deny warnings` for the native
workspace and web target. It intentionally reports unmaintained dependencies
as failures. Check the latest workflow logs for the exact advisory database
results. An unmaintained advisory alone does not establish an exploitable flaw.

The Linux MPRIS adapter now uses the same zbus major version as the credential
store. This removes the old zbus 3 dependency chain and its derivative and
older zvariant dependencies. A private D-Bus integration test checks playback
properties and commands.

Remaining upstream maintenance warnings may include Bincode and Chrono through
Slint, Pin Utils through Slint's build tooling, Paste through Lofty, TTF Parser
through the window stack, and zbus related crates through the credential store.
These require compatible upstream updates or replacement of the affected
components. The audit is not suppressed. Review new advisories and the relevant
dependency paths on each release.

Public YouTube Data API authorization provides playlist metadata. It does not
grant a supported method to play protected audio. Auvemir does not bypass
provider restrictions.

Production signing requires owner controlled credentials. See the release guide.
Physical device and real account checks remain necessary. Record results without
including credentials, private media or device identifiers.
