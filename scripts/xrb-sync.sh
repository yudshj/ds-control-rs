#!/bin/bash
# Offload CPU-intensive Rust core checks/tests and frontend builds to 112-core XRB-R750xa.
# Prefers direct IPv6 and automatically falls back to Tailscale (100.88.88.88) if IPv6 times out.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd -P)"
XRB_V6="${XRB_V6:-2001:da8:201:1102:928d:6eff:feff:4141}"
XRB_TS="${XRB_TS:-100.88.88.88}"
XRB_USER="${XRB_USER:-hanyd}"
REMOTE_DIR="${REMOTE_DIR:-/tmp/ds-control-xrb}"

pick_host() {
  if ssh -6 -o BatchMode=yes -o ConnectTimeout=3 "${XRB_USER}@${XRB_V6}" "true" 2>/dev/null; then
    SSH_CMD=(ssh -6 -o BatchMode=yes -o ConnectTimeout=8)
    SSH_TARGET="${XRB_USER}@${XRB_V6}"
    RSYNC_TARGET="${XRB_USER}@[${XRB_V6}]:${REMOTE_DIR}"
    RSYNC_SSH="ssh -6 -o BatchMode=yes -o ConnectTimeout=8"
  elif ssh -o BatchMode=yes -o ConnectTimeout=5 "${XRB_USER}@${XRB_TS}" "true" 2>/dev/null; then
    SSH_CMD=(ssh -o BatchMode=yes -o ConnectTimeout=8)
    SSH_TARGET="${XRB_USER}@${XRB_TS}"
    RSYNC_TARGET="${XRB_USER}@${XRB_TS}:${REMOTE_DIR}"
    RSYNC_SSH="ssh -o BatchMode=yes -o ConnectTimeout=8"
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
    -e "${RSYNC_SSH}" \
    "${ROOT}/" "${RSYNC_TARGET}/"
}

pick_host
cmd="${1:-core}"
case "$cmd" in
  core)
    sync_up
    "${SSH_CMD[@]}" "${SSH_TARGET}" "
      set -euo pipefail
      export PATH=\"\$HOME/.cargo/bin:\$PATH\"
      cd '${REMOTE_DIR}'
      cargo test -p ds-core --all-targets
      cargo clippy -p ds-core --all-targets -- -D warnings
    "
    ;;
  ui)
    sync_up
    "${SSH_CMD[@]}" "${SSH_TARGET}" "
      set -euo pipefail
      export NODE_OPTIONS='--dns-result-order=ipv4first --no-network-family-autoselection'
      cd '${REMOTE_DIR}/ui'
      if [ ! -d node_modules ] || [ package.json -nt node_modules ]; then
        npm install --no-audit --no-fund
      fi
      npm run typecheck
      npm run build
    "
    mkdir -p "${ROOT}/ui/dist"
    rsync -az --delete \
      -e "${RSYNC_SSH}" \
      "${RSYNC_TARGET}/ui/dist/" "${ROOT}/ui/dist/"
    echo "Pulled ui/dist from XRB (${SSH_TARGET}) successfully."
    ;;
  *)
    echo "Usage: $0 [core|ui]" >&2
    exit 64
    ;;
esac
