#!/usr/bin/env bash
cd "$(dirname "$0")"
command -v node >/dev/null || { echo "Node.js belum terpasang (https://nodejs.org)"; exit 1; }
# Cache dan berkas sementara npm ikut tersimpan di folder instalasi ini.
mkdir -p .cache/tmp
export TMPDIR="$PWD/.cache/tmp" npm_config_cache="$PWD/.cache/npm"
[ -d node_modules ] || npm install --omit=dev
exec node server/index.js --open
