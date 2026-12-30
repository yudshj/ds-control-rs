#!/bin/bash
# Local lightweight macOS packaging script for DS Control (Apple Silicon arm64).
# Assumes frontend ui/dist/ was already built on XRB via `./scripts/xrb-sync.sh ui`.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd -P)"
OUT="${1:-$ROOT/dist/DS Control.app}"
VERSION="$(tr -d '\r\n' < "$ROOT/VERSION")"
STAMP="$(date -u +%Y%m%d%H%M%S)"
JOBS="${CARGO_BUILD_JOBS:-4}"

# Unlock local non-interactive signing keychain if present
LOCAL_KC="$HOME/Library/Keychains/ds-control-sign.keychain-db"
if [ -f "$LOCAL_KC" ]; then
  security unlock-keychain -p "dscontrol-local-sign" "$LOCAL_KC" 2>/dev/null || true
fi

# Prefer local self-signed cert (zero Apple OCSP delay, stable TCC/XPC leaf pin), fallback to ad-hoc.
IDENTITY="${SIGN_IDENTITY:-$(security find-identity -p codesigning 2>/dev/null | grep -E "DS Control.*Self-Signed" | head -n 1 | awk '{print $2}' || true)}"
if [ -z "$IDENTITY" ]; then
  IDENTITY="-"
  echo "Warning: No 'DS Control ... Self-Signed' cert found; using ad-hoc signing."
else
  echo "Signing with: $IDENTITY"
fi

if [ ! -f "$ROOT/ui/dist/index.html" ]; then
  echo "ui/dist/index.html not found. Run ./scripts/xrb-sync.sh ui first." >&2
  exit 1
fi

echo "Building macOS binaries (jobs=$JOBS)..."
(cd "$ROOT" && CARGO_BUILD_JOBS="$JOBS" cargo build --release -p ds-audiod -p ds-coils -p ds-control-app)

rm -rf "$OUT"
mkdir -p "$OUT/Contents/MacOS" \
         "$OUT/Contents/Resources" \
         "$OUT/Contents/Library/Audio" \
         "$OUT/Contents/Helpers/DS Control Coils.app/Contents/MacOS"

cp "$ROOT/target/release/ds-control-app" "$OUT/Contents/MacOS/DS Control"
cp "$ROOT/target/release/ds-audiod" "$OUT/Contents/MacOS/ds-audiod"
cp "$ROOT/target/release/ds-coils" "$OUT/Contents/Helpers/DS Control Coils.app/Contents/MacOS/ds-coils"
cp "$ROOT/src-tauri/icons/icon.icns" "$OUT/Contents/Resources/icon.icns"
chmod 755 "$OUT/Contents/MacOS/DS Control" "$OUT/Contents/MacOS/ds-audiod" "$OUT/Contents/Helpers/DS Control Coils.app/Contents/MacOS/ds-coils"

# Build HAL audio driver plug-in
PLUGIN_STAMP="$( { cat "$ROOT"/Drivers/BluetoothAudio/plugin/* "$ROOT"/Drivers/BluetoothAudio/shared/*.c \
  "$ROOT"/Drivers/BluetoothAudio/shared/include/* "$ROOT/scripts/build-audio-plugin.sh"; echo "$VERSION arm64"; } \
  | shasum -a 256 | cut -c1-16)"
"$ROOT/scripts/build-audio-plugin.sh" "$OUT/Contents/Library/Audio" "$VERSION" "$PLUGIN_STAMP" arm64

# Coils helper Info.plist (separate bundle ID so macOS does not hijack AirPods)
cat > "$OUT/Contents/Helpers/DS Control Coils.app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleExecutable</key><string>ds-coils</string>
  <key>CFBundleIdentifier</key><string>com.hanyd.ds-control.coils</string>
  <key>CFBundleName</key><string>DS Control Coils</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${VERSION}</string>
  <key>CFBundleVersion</key><string>${STAMP}</string>
  <key>LSUIElement</key><true/>
</dict></plist>
EOF

# Main App Info.plist
cat > "$OUT/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleDisplayName</key><string>DS Control RS</string>
  <key>CFBundleExecutable</key><string>DS Control</string>
  <key>CFBundleIconFile</key><string>icon.icns</string>
  <key>CFBundleIdentifier</key><string>com.hanyd.ds-control</string>
  <key>CFBundleName</key><string>DS Control RS</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${VERSION}</string>
  <key>CFBundleVersion</key><string>${STAMP}</string>
  <key>DSControlBuild</key><string>${STAMP}</string>
  <key>LSMinimumSystemVersion</key><string>14.0</string>
  <key>NSMicrophoneUsageDescription</key><string>DS Control reads the DualSense microphone to drive voice-reactive lightbar effects.</string>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
EOF

# Sign nested components inside-out
ENTITLEMENTS_TMP="$(mktemp /tmp/ds-control-entitlements.XXXXXX.plist)"
trap 'rm -f "$ENTITLEMENTS_TMP"' EXIT
cat > "$ENTITLEMENTS_TMP" <<'ENT'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>com.apple.security.device.audio-input</key><true/>
</dict></plist>
ENT

BASE_SIGN=(--force --sign "$IDENTITY" --timestamp=none)
RUNTIME_SIGN=("${BASE_SIGN[@]}")
APP_SIGN=("${BASE_SIGN[@]}")
# Apple Development certs without an embedded provisioning profile cannot launch with hardened runtime + entitlements
# (AMFI rejects with POSIX 163). Only enable hardened runtime for Developer ID or non-Apple self-signed certs.
IS_APPLE_DEV=false
if [ "$IDENTITY" != "-" ] && security find-identity -v -p codesigning 2>/dev/null | grep -F "$IDENTITY" | grep -q "Apple Development:"; then
  IS_APPLE_DEV=true
fi
if [ "$IDENTITY" != "-" ] && [ "$IS_APPLE_DEV" = false ]; then
  RUNTIME_SIGN+=(--options runtime)
  APP_SIGN+=(--options runtime --entitlements "$ENTITLEMENTS_TMP")
fi

# HAL plug-in runs inside coreaudiod and must not enable hardened runtime
codesign "${BASE_SIGN[@]}" --identifier "com.hanyd.ds-control.audio.driver" "$OUT/Contents/Library/Audio/DSControlNextAudio.driver"
codesign "${RUNTIME_SIGN[@]}" --identifier "com.hanyd.ds-control.coils" "$OUT/Contents/Helpers/DS Control Coils.app"
codesign "${RUNTIME_SIGN[@]}" --identifier "com.hanyd.ds-control.audiod" "$OUT/Contents/MacOS/ds-audiod"
codesign "${APP_SIGN[@]}" --identifier "com.hanyd.ds-control" "$OUT"

echo "Packaged successfully: $OUT"
