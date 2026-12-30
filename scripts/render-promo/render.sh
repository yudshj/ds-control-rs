#!/bin/bash
# Build docs/media/promo.mp4 and docs/media/demo.gif on the 112-core XRB host; nothing heavy runs locally.
#   ./scripts/render-promo/render.sh                    full render
#   ./scripts/render-promo/render.sh at 1200 3600       stills only, copied to /tmp/promo-still/
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd -P)"
ROOT="$(cd "$HERE/../.." && pwd -P)"
HOST="${XRB_USER:-hanyd}@${XRB_TS:-100.88.88.88}"
DIR="${REMOTE_DIR:-/tmp/ds-control-promo}"

ssh -o BatchMode=yes -o ConnectTimeout=8 "$HOST" "mkdir -p '$DIR'"
rsync -az "$HERE/promo.html" "$HERE/render.mjs" "$ROOT/docs/media/preview-overview.png" "$ROOT/src-tauri/icons/icon.png" "$HOST:$DIR/"

ssh -o BatchMode=yes "$HOST" bash -s -- "$DIR" "$@" <<'REMOTE'
set -euo pipefail
cd "$1"; shift
if [ ! -x chrome-headless-shell-linux64/chrome-headless-shell ]; then
  V="${CHROME_VERSION:-159.0.8154.112}"
  curl -fsSL -o chs.zip "https://storage.googleapis.com/chrome-for-testing-public/$V/linux64/chrome-headless-shell-linux64.zip"
  unzip -qo chs.zip && rm chs.zip
fi
if [ ! -x gifsicle-1.96/src/gifsicle ]; then
  curl -fsSL https://www.lcdf.org/gifsicle/gifsicle-1.96.tar.gz | tar xz
  (cd gifsicle-1.96 && ./configure --disable-gifview --disable-gifdiff && make -j16) </dev/null >/dev/null 2>&1
fi
[ -s Inter.woff2 ] || curl -fsSL -o Inter.woff2 https://rsms.me/inter/font-files/InterVariable.woff2

if [ "${1:-}" = at ]; then
  rm -rf still; node render.mjs still "$@"; exit
fi

# Each output gets frames at its own rate, so neither has uneven motion from resampling.
rm -rf f30 f20
node render.mjs f30 30
node render.mjs f20 20

ffmpeg -nostdin -v error -y -framerate 30 -i f30/%04d.png \
  -vf "scale=1280:720:flags=lanczos:out_color_matrix=bt709:out_range=tv,format=yuv420p" \
  -c:v libx264 -preset veryslow -crf 16 -maxrate 4M -bufsize 6M -aq-mode 3 -profile:v high \
  -colorspace bt709 -color_primaries bt709 -color_trc bt709 -movflags +faststart promo.mp4

S="scale=960:540:flags=lanczos"
ffmpeg -nostdin -v error -y -framerate 20 -i f20/%04d.png -vf "$S,palettegen=max_colors=256:stats_mode=full" palette.png
ffmpeg -nostdin -v error -y -framerate 20 -i f20/%04d.png -i palette.png \
  -lavfi "${S}[x];[x][1:v]paletteuse=dither=${GIF_DITHER:-bayer:bayer_scale=4}:diff_mode=rectangle" -loop 0 raw.gif
# Light LZW loss roughly halves the file with no visible change; GitHub proxies small GIFs faster.
gifsicle-1.96/src/gifsicle -O3 --lossy=20 raw.gif -o demo.gif
rm -rf f30 f20 raw.gif palette.png
ls -l promo.mp4 demo.gif
REMOTE

if [ "${1:-}" = at ]; then
  mkdir -p /tmp/promo-still && rsync -a --delete "$HOST:$DIR/still/" /tmp/promo-still/
else
  rsync -a "$HOST:$DIR/promo.mp4" "$HOST:$DIR/demo.gif" "$ROOT/docs/media/"
  ls -l "$ROOT/docs/media/promo.mp4" "$ROOT/docs/media/demo.gif"
fi
