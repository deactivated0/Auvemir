# Platform and package status

Current verification and remaining release work are recorded in [TRANSFORMATION.md](TRANSFORMATION.md). Historical internal run identifiers are intentionally omitted from this public document.

| Platform | Source and build support | Release validation still required |
| --- | --- | --- |
| Linux x86_64 | Native Rust/Slint release build, workspace checks, real codec fixtures and responsive UI verification; portable/DEB/RPM/Arch/AppImage packaging scripts | Physical audio and microphone, portal dialogs, secure-store/media-key integration, supported-distribution installation |
| Linux ARM64 | Shared native sources and release workflow matrix | Current-source native build and physical hardware checks |
| Windows x86_64 | Public quality CI passed for the final application source; MSVC build, static CRT release, portable ZIP and NSIS installer scripts | Interactive installation, WASAPI/SMTC/dialog/capture devices, signing |
| Windows ARM64 | Native CI and ZIP/NSIS package workflow | Current-source build, interactive installation and device validation |
| macOS Intel/ARM64 | Native sources and app ZIP/DMG scripts; public macOS ARM64 quality CI passed for the final application source | Current-source Intel release build, physical Core Audio/Keychain/microphone/media controls, signing/notarization |
| Android ARM64/ARMv7/x86_64 | Java host, native audio worker, foreground service, secure storage and APK signature/alignment checks | Current-source native build, lifecycle/touch/audio/storage/route checks on devices |
| iOS device/simulator | Swift host, Rust sources, Keychain, AirPlay/CarPlay integration and build scripts | Current-source Apple SDK build, provisioning, installation and physical AVAudioSession/Files/Keychain/AirPlay/CarPlay checks |
| Web | Separate Slint WebAssembly target with browser audio, local file selection, direct URLs, queue and search | Browser interaction and WebGL validation; native integrations and persistence remain unavailable |
| Flatpak | Verified-binary packager and installed-runtime checks in source | Actual current-source builder/runtime execution; no Flathub publication claimed |

Linux packages built on Ubuntu 24.04 require glibc 2.39+. AppImage scripts bundle selected replaceable native libraries, excluding glibc, graphics drivers and session services. Flatpak targets the Freedesktop runtime and reuses a hash-verified native executable.

Desktop/mobile implementation and compilation do not establish physical-device readiness. Development APKs are not production identities. iOS installation requires an appropriate Apple signing identity and provisioning profile. No private keys, account secrets or profiles are included.

## Physical validation

For each supported device and OS version, record the build version, architecture,
result and any reproducible failure. Keep account details and device identifiers
out of public reports.

- Install and launch the matching package, then confirm upgrade behavior with
  the intended signing identity.
- Play, pause, seek and resume local and authorized remote audio. Disconnect and
  reconnect the output, then check position and paused state.
- Test microphone permission denial, recording, pause, resume and export.
- Check media keys, Bluetooth routes, interruptions and background behavior.
- On mobile, switch between metered and unmetered networks during a download
  and confirm the configured policy and resume behavior.
- Verify secure storage, file pickers, accessibility and reduced motion.
- Exercise AirPlay and CarPlay on compatible Apple hardware when available.

Android instrumentation and the iOS simulator tests cover only their available
virtual environments. They do not establish physical hardware certification.
