#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
auvemir_version="$(python3 -c 'import tomllib; print(tomllib.load(open("Cargo.toml","rb"))["workspace"]["package"]["version"])')"
auvemir_arch="$(uname -m)"
mkdir -p dist/Auvemir.app/Contents/MacOS dist/Auvemir.app/Contents/Resources
cp target/release/auvemir dist/Auvemir.app/Contents/MacOS/
cp LICENSE README.md THIRD_PARTY_NOTICES.md dist/Auvemir.app/Contents/Resources/
python3 - "$auvemir_version" <<'PY'
from pathlib import Path
import plistlib, sys
data={"CFBundleExecutable":"auvemir","CFBundleIdentifier":"org.auvemir.Auvemir","CFBundleName":"Auvemir","CFBundleDisplayName":"Auvemir","CFBundlePackageType":"APPL","CFBundleShortVersionString":sys.argv[1],"CFBundleVersion":sys.argv[1],"LSMinimumSystemVersion":"13.0","NSMicrophoneUsageDescription":"Auvemir records voice only when you choose Record voice.","NSHighResolutionCapable":True,"CFBundleIconFile":"Auvemir"}
Path('dist/Auvemir.app/Contents/Info.plist').write_bytes(plistlib.dumps(data))
PY
auvemir_icons="$(mktemp -d)/Auvemir.iconset"
mkdir -p "$auvemir_icons"
for auvemir_size in 16 32 128 256 512; do
  sips -z "$auvemir_size" "$auvemir_size" packaging/icons/auvemir.png --out "$auvemir_icons/icon_${auvemir_size}x${auvemir_size}.png" >/dev/null
done
iconutil -c icns "$auvemir_icons" -o dist/Auvemir.app/Contents/Resources/Auvemir.icns
auvemir_dmg="dist/Auvemir-${auvemir_version}-macos-${auvemir_arch}.dmg"
auvemir_zip="dist/Auvemir-${auvemir_version}-macos-${auvemir_arch}.zip"
if [[ -n "${AUVEMIR_MAC_CERT_BASE64:-}${AUVEMIR_MAC_CERT_PASSWORD:-}${AUVEMIR_MAC_SIGN_IDENTITY:-}${AUVEMIR_APPLE_ID:-}${AUVEMIR_APPLE_TEAM_ID:-}${AUVEMIR_APPLE_APP_PASSWORD:-}" ]]; then
  python3 packaging/apple_signing.py macos dist/Auvemir.app "$auvemir_dmg" "$auvemir_zip"
else
  codesign --force --deep --sign - dist/Auvemir.app
  hdiutil create -volname Auvemir -srcfolder dist/Auvemir.app -ov -format UDZO "$auvemir_dmg"
  ditto -c -k --sequesterRsrc --keepParent dist/Auvemir.app "$auvemir_zip"
fi
