#!/bin/bash
# Build dist/ds-control-rs-wechat-vertical.mp4 (1080x1920, 30 fps) on the 112-core XRB host; nothing heavy runs locally.
#   ./scripts/render-vertical/render.sh                full render
#   ./scripts/render-vertical/render.sh at 0 6.6 13.7  stills only, copied to /tmp/vertical-still/
# AUDIO_DIR must hold timeline.json, scene2_envelope.json and scene1..5.wav (48 kHz mono s16 voice-over).
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd -P)"
ROOT="$(cd "$HERE/../.." && pwd -P)"
AUDIO_DIR="${AUDIO_DIR:-/tmp/ds-vertical-audio}"
HOST="${XRB_USER:-hanyd}@${XRB_TS:-100.88.88.88}"
DIR="${REMOTE_DIR:-/tmp/ds-control-vertical}"
OUT="$ROOT/dist/ds-control-rs-wechat-vertical.mp4"

ssh -o BatchMode=yes -o ConnectTimeout=8 "$HOST" "mkdir -p '$DIR/audio'"
rsync -az "$HERE"/{vertical.html,cues.js,mix.mjs,render.mjs} "$ROOT"/docs/media/{preview-overview.png,hero-banner.svg,promo.mp4} "$ROOT/src-tauri/icons/icon.png" "$HOST:$DIR/"
rsync -az "$AUDIO_DIR"/{timeline.json,scene2_envelope.json,scene[1-5].wav} "$HOST:$DIR/audio/"

ssh -o BatchMode=yes "$HOST" bash -s -- "$DIR" "$@" <<'REMOTE'
set -euo pipefail
cd "$1"; shift
if [ ! -x chrome-headless-shell-linux64/chrome-headless-shell ]; then
  V="${CHROME_VERSION:-159.0.8154.112}"
  curl -fsSL -o chs.zip "https://storage.googleapis.com/chrome-for-testing-public/$V/linux64/chrome-headless-shell-linux64.zip"
  unzip -qo chs.zip && rm chs.zip
fi
[ -s Inter.woff2 ] || curl -fsSL -o Inter.woff2 https://rsms.me/inter/font-files/InterVariable.woff2

{ printf 'globalThis.TIMELINE='; cat audio/timeline.json; printf ';globalThis.ENVELOPE='; cat audio/scene2_envelope.json; } > data.js
# A frame around the banner lets its text use Inter, which an <img> SVG cannot load.
{ echo '<!doctype html><meta charset="utf-8"><style>@font-face{font-family:Inter;src:url(Inter.woff2);font-weight:100 900}body{margin:0;overflow:hidden}svg{display:block;font-family:Inter}</style>'; cat hero-banner.svg; } > banner.html
ffmpeg -nostdin -v error -y -ss 3.6 -i promo.mp4 -frames:v 1 demo.png

if [ "${1:-}" = at ]; then
  rm -rf still; node render.mjs still "$@"; exit
fi

# Sound: tidy the voice, add effects untouched by the compressor, then one static gain and a peak limiter.
node mix.mjs audio .
MIX="[0:a]highpass=f=70,equalizer=f=3000:t=q:w=1.2:g=1.5,acompressor=threshold=-21dB:ratio=2.5:attack=8:release=120:makeup=1[v];[v][1:a][2:a]amix=inputs=3:normalize=0:duration=longest"
lufs() { ffmpeg -nostdin -hide_banner -i "$1" -af ebur128=peak=true -f null - 2>&1 | awk '/I: /{i=$2} /Peak: /{p=$2} END{print i, p}'; }
VG=5
for _ in 1 2 3 4; do
  ffmpeg -nostdin -v error -y -i voice.wav -i sfx.wav -i bed.wav \
    -filter_complex "${MIX/\[v\];/,volume=${VG}dB[v];},aresample=192000,alimiter=limit=-1.6dB:attack=2:release=60:level=false,aresample=48000" -c:a pcm_s24le mix.wav
  read -r I P < <(lufs mix.wav)
  echo "voice gain $VG dB -> $I LUFS, true peak $P dBTP"
  VG=$(awk "BEGIN{print $VG + (-14 - ($I))}")
done

rm -rf frames; node render.mjs frames
[ "$(ls frames | wc -l)" = "$(node -p 'Math.round(JSON.parse(fs.readFileSync("audio/timeline.json")).total_duration*30)')" ]
ffmpeg -nostdin -v error -y -framerate 30 -i frames/%04d.png -i mix.wav \
  -vf "scale=1080:1920:flags=lanczos:out_color_matrix=bt709:out_range=tv,format=yuv420p" \
  -c:v libx264 -preset slower -crf 15 -maxrate 12M -bufsize 18M -aq-mode 3 -g 60 -profile:v high \
  -colorspace bt709 -color_primaries bt709 -color_trc bt709 \
  -c:a aac -b:a 192k -ar 48000 -ac 2 -movflags +faststart out.mp4
rm -rf frames
REMOTE

if [ "${1:-}" = at ]; then
  mkdir -p /tmp/vertical-still && rsync -a --delete "$HOST:$DIR/still/" /tmp/vertical-still/
else
  mkdir -p "$ROOT/dist" && rsync -a "$HOST:$DIR/out.mp4" "$OUT" && ls -l "$OUT"
fi
