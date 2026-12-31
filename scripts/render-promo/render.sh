#!/bin/bash
# Build the English and Chinese promo (docs/media/promo.mp4, promo-zh.mp4, demo.gif, demo-zh.gif) on the XRB host; nothing heavy runs locally.
#   ./scripts/render-promo/render.sh                 everything
#   ./scripts/render-promo/render.sh at 0 6.5 18.6   stills in both languages, copied to /tmp/promo-still/
#   ./scripts/render-promo/render.sh encode          mix and encode again from the frames already on the host
#   ./scripts/render-promo/render.sh youtube         English film at 2560x1440 and a 1280x720 thumbnail, copied to dist/
# AUDIO_DIR must hold timeline.json, en/scene1..4.wav and zh/scene1..4.wav (48 kHz mono s16 voice-over). ui/dist must be built.
# GPU=<n> picks the NVIDIA card (default 1); GPU= renders with SwiftShader on the CPU cores instead.
# The English interface picture comes from shot-en.mjs, which runs on the Mac.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd -P)"
ROOT="$(cd "$HERE/../.." && pwd -P)"
AUDIO_DIR="${AUDIO_DIR:-/tmp/promo-audio}"
HOST="${XRB_USER:-hanyd}@${XRB_TS:-100.88.88.88}"
DIR="${REMOTE_DIR:-/tmp/ds-control-promo}"

ssh -o BatchMode=yes -o ConnectTimeout=8 "$HOST" "mkdir -p '$DIR'"
rsync -az "$HERE"/{film.html,film.js,stage.js,cues.js,chrome.mjs,render.mjs,mix.mjs} "$ROOT"/docs/media/{preview-overview.png,preview-overview-en.png,dualsense.glb} "$HOST:$DIR/"
rsync -az --delete "$ROOT/ui/dist/" "$HOST:$DIR/ui/"
rsync -az --delete "$AUDIO_DIR/" "$HOST:$DIR/audio/"

ssh -o BatchMode=yes "$HOST" bash -s -- "$DIR" "${GPU-1}" "${WORKERS:-12}" "${SAMPLES:-48}" "$@" <<'REMOTE'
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
if [ ! -x gifsicle-1.96/src/gifsicle ]; then
  curl -fsSL https://www.lcdf.org/gifsicle/gifsicle-1.96.tar.gz | tar xz
  (cd gifsicle-1.96 && ./configure --disable-gifview --disable-gifdiff && make -j16) </dev/null >/dev/null 2>&1
fi
{ printf 'globalThis.TIMELINE='; cat audio/timeline.json; } > data.js

if [ "${1:-}" = at ]; then shift; rm -rf still; for L in en zh; do node render.mjs still $L "$@"; done; exit; fi

LANGS="en zh"; [ "${1:-}" != youtube ] || LANGS=en
FRAMES=$(node -p 'Math.round(JSON.parse(fs.readFileSync("audio/timeline.json")).total_duration*30)')
lufs() { ffmpeg -nostdin -hide_banner -i "$1" -af ebur128=peak=true -f null - 2>&1 | awk '/I: /{i=$2} /Peak: /{p=$2} END{print i, p}'; }
for L in $LANGS; do
  [ $L = en ] && S= || S=-zh
  if [ "${1:-}" != encode ]; then rm -rf "frames-$L"; node render.mjs "frames-$L" $L; fi
  [ "$(ls "frames-$L" | wc -l)" = "$FRAMES" ]

  # Sound: tidy the voice, add effects untouched by the compressor, then one static gain and a peak limiter.
  mkdir -p "mix-$L"; node mix.mjs $L "mix-$L"
  VG=5
  for _ in 1 2 3 4 5; do
    ffmpeg -nostdin -v error -y -i "mix-$L/voice.wav" -i "mix-$L/sfx.wav" -i "mix-$L/bed.wav" -filter_complex \
      "[0:a]highpass=f=70,equalizer=f=3000:t=q:w=1.2:g=1.5,acompressor=threshold=-21dB:ratio=2.5:attack=8:release=120:makeup=1,volume=${VG}dB[v];[v][1:a][2:a]amix=inputs=3:normalize=0:duration=longest,aresample=192000,alimiter=limit=-2dB:attack=2:release=60:level=false,aresample=48000" \
      -c:a pcm_s24le "mix-$L/mix.wav"
    read -r I P < <(lufs "mix-$L/mix.wav")
    echo "$L voice gain $VG dB -> $I LUFS, true peak $P dBTP"
    VG=$(awk "BEGIN{print $VG + (-14 - ($I))}")
  done

  # YouTube re-encodes every upload, so give it the full-size frames at near-lossless quality, and a picture without captions.
  if [ "${1:-}" = youtube ]; then
    ffmpeg -nostdin -v error -y -framerate 30 -i "frames-$L/%04d.png" -i "mix-$L/mix.wav" \
      -vf "scale=2560:1440:flags=lanczos:out_color_matrix=bt709:out_range=tv,format=yuv420p" -colorspace bt709 -color_primaries bt709 -color_trc bt709 \
      -c:v libx264 -preset slow -crf 14 -g 15 -bf 2 -profile:v high -c:a aac -aac_coder twoloop -b:a 384k -ar 48000 -ac 2 -movflags +faststart youtube.mp4
    echo "youtube.mp4: $(lufs youtube.mp4) (LUFS, dBTP)"
    rm -rf thumb; THUMB=1 node render.mjs thumb en 2.9
    ffmpeg -nostdin -v error -y -i thumb/02.90-en.png -vf scale=1280:720:flags=lanczos -q:v 2 youtube-thumbnail.jpg
    exit
  fi

  # Two passes at a fixed budget: about 3.2 MB with the 192 kbps sound. Key frames sit on the chapter starts the site jumps to.
  X=(-c:v libx264 -preset veryslow -b:v "${VKBPS:-1050}k" -maxrate 4M -bufsize 6M -aq-mode 3 -profile:v high -force_key_frames "0,3.833334,8.233334,13.866667" -passlogfile "mix-$L/x264"
    -vf "scale=1280:720:flags=lanczos:out_color_matrix=bt709:out_range=tv,format=yuv420p" -colorspace bt709 -color_primaries bt709 -color_trc bt709)
  ffmpeg -nostdin -v error -y -framerate 30 -i "frames-$L/%04d.png" "${X[@]}" -pass 1 -an -f null -
  ffmpeg -nostdin -v error -y -framerate 30 -i "frames-$L/%04d.png" -i "mix-$L/mix.wav" "${X[@]}" -pass 2 -c:a aac -aac_coder twoloop -b:a 192k -ar 48000 -ac 2 -movflags +faststart "promo$S.mp4"
  # The default "fast" AAC coder once overshot to +0.9 dBTP, so measure the finished file too.
  read -r I P < <(lufs "promo$S.mp4")
  echo "promo$S.mp4: $I LUFS, true peak $P dBTP"
  awk "BEGIN{exit !($P <= -1)}"

  # GIF: no dithering (it turns into streaks under LZW loss), one shared palette, then light LZW loss until the file fits in 5.8 MB.
  G="fps=${GIF_FPS:-10},scale=${GIF_W:-640}:-2:flags=lanczos,hqdn3d=4:3:12:10"
  ffmpeg -nostdin -v error -y -i "promo$S.mp4" -vf "$G,palettegen=max_colors=${GIF_COLORS:-256}:stats_mode=full" "mix-$L/palette.png"
  ffmpeg -nostdin -v error -y -i "promo$S.mp4" -i "mix-$L/palette.png" -lavfi "${G}[x];[x][1:v]paletteuse=dither=none:diff_mode=rectangle" -loop 0 "mix-$L/raw.gif"
  for LOSS in 20 30 40 50 60 80 110; do
    gifsicle-1.96/src/gifsicle -O3 --lossy=$LOSS "mix-$L/raw.gif" -o "demo$S.gif" 2>/dev/null
    [ "$(stat -c %s "demo$S.gif")" -gt 5800000 ] || break
  done
  echo "demo$S.gif: lossy $LOSS"
done
ls -l promo*.mp4 demo*.gif
REMOTE

if [ "${1:-}" = at ]; then
  mkdir -p /tmp/promo-still && rsync -a --delete "$HOST:$DIR/still/" /tmp/promo-still/
elif [ "${1:-}" = youtube ]; then
  mkdir -p "$ROOT/dist"
  rsync -a "$HOST:$DIR/youtube.mp4" "$ROOT/dist/ds-control-rs-youtube-en.mp4"
  rsync -a "$HOST:$DIR/youtube-thumbnail.jpg" "$ROOT/dist/ds-control-rs-youtube-thumbnail.jpg"
  ls -l "$ROOT"/dist/ds-control-rs-youtube*
else
  rsync -a "$HOST:$DIR/"{promo.mp4,promo-zh.mp4,demo.gif,demo-zh.gif} "$ROOT/docs/media/"
  ls -l "$ROOT"/docs/media/{promo,demo}*
fi
