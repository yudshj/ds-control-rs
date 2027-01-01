#!/bin/bash
# Build dist/ds-control-rs-youtube-shorts-en.mp4 (English, 1080x1920, 30 fps) on the XRB host; nothing heavy runs locally.
#   ./scripts/render-yt-shorts-en/render.sh                full render
#   ./scripts/render-yt-shorts-en/render.sh at 0 6.6 13.7  stills only, copied to /tmp/yt-shorts-en-still/
#   ./scripts/render-yt-shorts-en/render.sh audio          mix only, copied to /tmp/yt-shorts-en-mix.wav
#   ./scripts/render-yt-shorts-en/render.sh mux            new mix over the frames of the last full render
# AUDIO_DIR must hold timeline.json, scene2_envelope.json and scene1..5.wav (48 kHz mono s16 voice-over).
# GPU=<n> picks the NVIDIA card (default 1); GPU= renders with SwiftShader on the CPU cores instead.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd -P)"
ROOT="$(cd "$HERE/../.." && pwd -P)"
AUDIO_DIR="${AUDIO_DIR:-/tmp/yt-shorts-en-audio}"
HOST="${XRB_USER:-hanyd}@${XRB_TS:-100.88.88.88}"
DIR="${REMOTE_DIR:-/tmp/ds-control-yt-shorts-en}"
NAME=ds-control-rs-youtube-shorts-en

ssh -o BatchMode=yes -o ConnectTimeout=8 "$HOST" "mkdir -p '$DIR/audio'"
rsync -az "$HERE"/{film.html,film.js,silk.js,stage.js,cues.js,mix.mjs,render.mjs} "$ROOT"/docs/media/preview-overview-en.png "$HOST:$DIR/"
ssh -o BatchMode=yes "$HOST" "test -s '$DIR/dualsense.glb'" || rsync -az "$ROOT/docs/media/dualsense.glb" "$HOST:$DIR/"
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
{ printf 'globalThis.TIMELINE='; cat audio/timeline.json; printf ';globalThis.ENVELOPE='; cat audio/scene2_envelope.json; } > data.js

if [ "${1:-}" = at ]; then rm -rf still; node render.mjs still "$@"; exit; fi

# Sound: tidy the voice, add effects untouched by the compressor, then one static gain and a peak limiter.
node mix.mjs audio .
MIX="[0:a]highpass=f=70,equalizer=f=3000:t=q:w=1.2:g=1.5,acompressor=threshold=-21dB:ratio=2.5:attack=8:release=120:makeup=1[v];[v][1:a][2:a]amix=inputs=3:normalize=0:duration=longest"
lufs() { ffmpeg -nostdin -hide_banner -i "$1" -af ebur128=peak=true -f null - 2>&1 | awk '/I: /{i=$2} /Peak: /{p=$2} END{print i, p}'; }
# Both are measured on the encoded AAC: the encoder adds up to 1 dB of true peak to the limited master.
VG=5 LIM=-2
for _ in 1 2 3 4 5 6 7 8; do
  ffmpeg -nostdin -v error -y -i voice.wav -i sfx.wav -i bed.wav \
    -filter_complex "${MIX/\[v\];/,volume=${VG}dB[v];},aresample=192000,alimiter=limit=${LIM}dB:attack=2:release=60:level=false,aresample=48000" -c:a pcm_s24le mix.wav
  ffmpeg -nostdin -v error -y -i mix.wav -c:a aac -b:a 192k -ar 48000 -ac 2 mix.m4a
  read -r I P < <(lufs mix.m4a)
  echo "voice gain $VG dB, limit $LIM dB -> $I LUFS, true peak $P dBTP (AAC)"
  ! awk "BEGIN{exit !(($I) >= -14.05 && ($I) <= -13.95 && ($P) <= -1.85)}" || break
  VG=$(awk "BEGIN{print $VG + (-14 - ($I))}"); LIM=$(awk "BEGIN{d = -1.9 - ($P); print $LIM + (d < 0 ? d : 0)}")
done
awk "BEGIN{exit !(($I) >= -14.1 && ($I) <= -13.9 && ($P) <= -1.5)}" || { echo 'loudness target missed' >&2; exit 1; }
[ "${1:-}" != audio ] || exit 0

[ "${1:-}" = mux ] || { rm -rf frames; node render.mjs frames; }
[ "$(ls frames | wc -l)" = "$(node -p 'Math.round(JSON.parse(fs.readFileSync("audio/timeline.json")).total_duration*30)')" ]
ffmpeg -nostdin -v error -y -framerate 30 -i frames/%04d.png -i mix.m4a \
  -vf "scale=out_color_matrix=bt709:out_range=tv,format=yuv420p" \
  -c:v libx264 -preset slower -crf 15 -maxrate 12M -bufsize 18M -aq-mode 3 -g 60 -profile:v high \
  -colorspace bt709 -color_primaries bt709 -color_trc bt709 \
  -c:a copy -movflags +faststart out.mp4
REMOTE

mkdir -p "$ROOT/dist"
case "${1:-}" in
  at) mkdir -p /tmp/yt-shorts-en-still && rsync -a --delete "$HOST:$DIR/still/" /tmp/yt-shorts-en-still/ ;;
  audio) rsync -a "$HOST:$DIR/mix.wav" /tmp/yt-shorts-en-mix.wav ;;
  *) rsync -a "$HOST:$DIR/out.mp4" "$ROOT/dist/$NAME.mp4"; ls -l "$ROOT/dist/$NAME.mp4" ;;
esac
