#!/bin/bash
# Builds the CoreAudio HAL plug-in bundle DSControlNextAudio.driver into the given directory.
# Usage: build-audio-plugin.sh <output dir> [version] [build stamp] [arm64|universal]
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd -P)"
out="${1:?output dir required}"
version="${2:-1.0.0}"
build="${3:-$(date -u +%Y%m%d%H%M%S)}"
architectures="${4:-arm64}"

src="$root/Drivers/BluetoothAudio"
bundle="$out/DSControlNextAudio.driver"
rm -rf "$bundle"
mkdir -p "$bundle/Contents/MacOS" "$bundle/Contents/Resources"

arch_flags=(-arch arm64)
if [ "$architectures" = "universal" ]; then
  arch_flags+=(-arch x86_64)
fi

clang -bundle -O2 -std=c11 -Wall -Werror -fvisibility=hidden -mmacosx-version-min=14.0 "${arch_flags[@]}" \
  -I "$src/shared/include" \
  "$src/plugin/ds5_plugin.c" \
  "$src/shared/ds5_port.c" \
  "$src/shared/ds5_shm.c" \
  "$src/shared/ds5_ring.c" \
  "$src/shared/ds5_protocol.c" \
  -framework CoreAudio -framework CoreFoundation \
  -o "$bundle/Contents/MacOS/DSControlNextAudio"

sed -e "s/@VERSION@/$version/" -e "s/@BUILD@/$build/" "$src/plugin/Info.plist" > "$bundle/Contents/Info.plist"
plutil -lint "$bundle/Contents/Info.plist" >/dev/null
cp "$src/LICENSE" "$bundle/Contents/Resources/LICENSE.txt"
nm -gU "$bundle/Contents/MacOS/DSControlNextAudio" | grep -q "_DSControlNextAudio_Create" || {
  echo "factory symbol _DSControlNextAudio_Create missing" >&2
  exit 1
}
echo "$bundle"
