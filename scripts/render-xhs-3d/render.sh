#!/bin/bash
# Build dist/ds-control-rs-xhs-3d.mp4 (1080x1920, 30 fps) and its 3:4 cover on the XRB host; nothing heavy runs locally.
#   ./scripts/render-xhs-3d/render.sh                full render
#   ./scripts/render-xhs-3d/render.sh at 0 6.6 13.7  stills only, copied to /tmp/xhs-3d-still/
#   ./scripts/render-xhs-3d/render.sh cover          cover only
# AUDIO_DIR must hold timeline.json, scene2_envelope.json and scene1..5.wav (48 kHz mono s16 voice-over).
# GPU=<n> picks the NVIDIA card (default 1); GPU= renders with SwiftShader on the CPU cores instead.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd -P)"
ROOT="$(cd "$HERE/../.." && pwd -P)"
AUDIO_DIR="${AUDIO_DIR:-/tmp/xhs-3d-audio}"
HOST="${XRB_USER:-hanyd}@${XRB_TS:-100.88.88.88}"
DIR="${REMOTE_DIR:-/tmp/ds-control-xhs-3d}"
NAME=ds-control-rs-xhs-3d

ssh -o BatchMode=yes -o ConnectTimeout=8 "$HOST" "mkdir -p '$DIR/audio'"
rsync -az "$HERE"/{film.html,film.js,stage.js,cues.js,mix.mjs,render.mjs} "$ROOT"/docs/media/{preview-overview.png,dualsense.glb} "$HOST:$DIR/"
rsync -az "$AUDIO_DIR"/{timeline.json,scene2_envelope.json,scene[1-5].wav} "$HOST:$DIR/audio/"

ssh -o BatchMode=yes "$HOST" bash -s -- "$DIR" "${GPU-1}" "${WORKERS:-14}" "${SAMPLES:-32}" "$@" <<'REMOTE'
set -euo pipefail
cd "$1"; export WORKERS="$3" SAMPLES="$4"; [ -z "$2" ] || export GPU="$2"; shift 4
if [ ! -x chrome-headless-shell-linux64/chrome-headless-shell ]; then
  V="${CHROME_VERSION:-159.0.8154.112}"
  curl -fsSL -o chs.zip "https://storage.googleapis.com/chrome-for-testing-public/$V/linux64/chrome-headless-shell-linux64.zip"
  unzip -qo chs.zip && rm chs.zip
fi
# Same release as docs/vendor/three (r188), plus the WebGL renderer build that the site does not ship.
[ -d package/build ] || curl -fsSL https://registry.npmjs.org/three/-/three-0.188.0.tgz | tar xz
[ -s Inter.woff2 ] || curl -fsSL -o Inter.woff2 https://rsms.me/inter/font-files/InterVariable.woff2
[ -s NotoSansSC.ttf ] || curl -fsSL -o NotoSansSC.ttf 'https://github.com/google/fonts/raw/main/ofl/notosanssc/NotoSansSC%5Bwght%5D.ttf'
{ printf 'globalThis.TIMELINE='; cat audio/timeline.json; printf ';globalThis.ENVELOPE='; cat audio/scene2_envelope.json; } > data.js

if [ "${1:-}" = at ]; then rm -rf still; node render.mjs still "$@"; exit; fi
SCALE=2 SAMPLES=64 node render.mjs cover cover
[ "${1:-}" != cover ] || exit 0

# Sound: tidy the voice, add effects untouched by the compressor, then one static gain and a peak limiter.
node mix.mjs audio .
MIX="[0:a]highpass=f=70,equalizer=f=3000:t=q:w=1.2:g=1.5,acompressor=threshold=-21dB:ratio=2.5:attack=8:release=120:makeup=1[v];[v][1:a][2:a]amix=inputs=3:normalize=0:duration=longest"
lufs() { ffmpeg -nostdin -hide_banner -i "$1" -af ebur128=peak=true -f null - 2>&1 | awk '/I: /{i=$2} /Peak: /{p=$2} END{print i, p}'; }
VG=5
for _ in 1 2 3 4 5; do
  ffmpeg -nostdin -v error -y -i voice.wav -i sfx.wav -i bed.wav \
    -filter_complex "${MIX/\[v\];/,volume=${VG}dB[v];},aresample=192000,alimiter=limit=-2dB:attack=2:release=60:level=false,aresample=48000" -c:a pcm_s24le mix.wav
  read -r I P < <(lufs mix.wav)
  echo "voice gain $VG dB -> $I LUFS, true peak $P dBTP"
  VG=$(awk "BEGIN{print $VG + (-14 - ($I))}")
done
[ "${1:-}" != audio ] || exit 0

rm -rf frames; node render.mjs frames
[ "$(ls frames | wc -l)" = "$(node -p 'Math.round(JSON.parse(fs.readFileSync("audio/timeline.json")).total_duration*30)')" ]
ffmpeg -nostdin -v error -y -framerate 30 -i frames/%04d.png -i mix.wav \
  -vf "scale=out_color_matrix=bt709:out_range=tv,format=yuv420p" \
  -c:v libx264 -preset slower -crf 15 -maxrate 12M -bufsize 18M -aq-mode 3 -g 60 -profile:v high \
  -colorspace bt709 -color_primaries bt709 -color_trc bt709 \
  -c:a aac -b:a 192k -ar 48000 -ac 2 -movflags +faststart out.mp4
REMOTE

mkdir -p "$ROOT/dist"
case "${1:-}" in
  at) mkdir -p /tmp/xhs-3d-still && rsync -a --delete "$HOST:$DIR/still/" /tmp/xhs-3d-still/ ;;
  cover) rsync -a "$HOST:$DIR/cover/cover.png" "$ROOT/dist/$NAME-cover.png" ;;
  audio) rsync -a "$HOST:$DIR/mix.wav" /tmp/xhs-3d-mix.wav ;;
  *) rsync -a "$HOST:$DIR/out.mp4" "$ROOT/dist/$NAME.mp4"; rsync -a "$HOST:$DIR/cover/cover.png" "$ROOT/dist/$NAME-cover.png"; ls -l "$ROOT/dist/$NAME"* ;;
esac
