#!/bin/bash
# Offload high-intensity ds-core / ds-coils fuzzing to the 112-core XRB-R750xa host.
#
# Prefers direct IPv6 and automatically falls back to Tailscale (100.88.88.88) if IPv6
# is unreachable. The stress profile runs multi-threaded deterministic PRNG fuzzing with
# millions of random iterations; no heavy fuzzing is executed on this machine.
#
# Usage:
#   ./scripts/xrb-fuzz.sh
#   DS_FUZZ_SCALE=2 DS_FUZZ_THREADS=96 ./scripts/xrb-fuzz.sh   # even more iterations
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd -P)"
XRB_V6="${XRB_V6:-2001:da8:201:1102:928d:6eff:feff:4141}"
XRB_TS="${XRB_TS:-100.88.88.88}"
XRB_USER="${XRB_USER:-hanyd}"
REMOTE_DIR="${REMOTE_DIR:-/tmp/ds-control-xrb-fuzz}"

HEAVY="${DS_FUZZ_HEAVY:-1}"
SCALE="${DS_FUZZ_SCALE:-1}"
THREADS="${DS_FUZZ_THREADS:-64}"
SEED="${DS_FUZZ_SEED:-0xD5C07A0120261212}"

pick_host() {
  if ssh -6 -o BatchMode=yes -o ConnectTimeout=3 "${XRB_USER}@${XRB_V6}" "true" 2>/dev/null; then
    SSH_CMD=(ssh -6 -o BatchMode=yes -o ConnectTimeout=8)
    SSH_TARGET="${XRB_USER}@${XRB_V6}"
    RSYNC_TARGET="${XRB_USER}@[${XRB_V6}]:${REMOTE_DIR}"
    RSYNC_SSH="ssh -6 -o BatchMode=yes -o ConnectTimeout=8"
    PICKED_HOST="IPv6 ${XRB_V6}"
  elif ssh -o BatchMode=yes -o ConnectTimeout=5 "${XRB_USER}@${XRB_TS}" "true" 2>/dev/null; then
    SSH_CMD=(ssh -o BatchMode=yes -o ConnectTimeout=8)
    SSH_TARGET="${XRB_USER}@${XRB_TS}"
    RSYNC_TARGET="${XRB_USER}@${XRB_TS}:${REMOTE_DIR}"
    RSYNC_SSH="ssh -o BatchMode=yes -o ConnectTimeout=8"
    PICKED_HOST="Tailscale ${XRB_TS}"
  else
    echo "Error: cannot reach XRB over IPv6 (${XRB_V6}) or Tailscale (${XRB_TS})." >&2
    exit 1
  fi
}

sync_up() {
  "${SSH_CMD[@]}" "${SSH_TARGET}" "mkdir -p '${REMOTE_DIR}'"
  rsync -az --delete \
    --exclude 'target/' \
    --exclude 'src-tauri/target/' \
    --exclude 'ui/node_modules/' \
    --exclude 'ui/dist/' \
    --exclude 'dist/' \
    --exclude '.git/' \
    --exclude 'logs/' \
    -e "${RSYNC_SSH}" \
    "${ROOT}/" "${RSYNC_TARGET}/"
}

pick_host
echo "[xrb-fuzz] target=${XRB_USER}@${PICKED_HOST} remote_dir=${REMOTE_DIR}"
echo "[xrb-fuzz] config heavy=${HEAVY} scale=${SCALE} threads=${THREADS} seed=${SEED}"
echo "[xrb-fuzz] syncing source (excluding target/)..."
sync_up
echo "[xrb-fuzz] sync complete; launching remote stress run..."

"${SSH_CMD[@]}" "${SSH_TARGET}" env \
  DS_FUZZ_HEAVY="${HEAVY}" \
  DS_FUZZ_SCALE="${SCALE}" \
  DS_FUZZ_THREADS="${THREADS}" \
  DS_FUZZ_SEED="${SEED}" \
  REMOTE_DIR="${REMOTE_DIR}" \
  bash -s <<'REMOTE'
set -uo pipefail
export PATH="$HOME/.cargo/bin:$PATH"
cd "$REMOTE_DIR" || exit 1
echo "[xrb-fuzz] host=$(hostname) cores=$(nproc) rustc=$(rustc --version) started=$(date -Is)"
echo "[xrb-fuzz] env DS_FUZZ_HEAVY=${DS_FUZZ_HEAVY} DS_FUZZ_SCALE=${DS_FUZZ_SCALE} DS_FUZZ_THREADS=${DS_FUZZ_THREADS} DS_FUZZ_SEED=${DS_FUZZ_SEED}"

core_start=$(date +%s)
echo "[xrb-fuzz] === cargo test --release -p ds-core --test fuzz_stress -- --nocapture ==="
cargo test --release -p ds-core --test fuzz_stress -- --nocapture
core_rc=$?
core_end=$(date +%s)
echo "[xrb-fuzz] ds-core fuzz_stress finished wall=$((core_end - core_start))s rc=${core_rc}"

coils_start=$(date +%s)
echo "[xrb-fuzz] === cargo test --release -p ds-coils --test protocol_fuzz -- --nocapture ==="
cargo test --release -p ds-coils --test protocol_fuzz -- --nocapture
coils_rc=$?
coils_end=$(date +%s)
echo "[xrb-fuzz] ds-coils protocol_fuzz finished wall=$((coils_end - coils_start))s rc=${coils_rc}"
echo "[xrb-fuzz] finished=$(date -Is) core_rc=${core_rc} coils_rc=${coils_rc}"
if [ "${core_rc}" -ne 0 ] || [ "${coils_rc}" -ne 0 ]; then
  exit 1
fi
REMOTE
