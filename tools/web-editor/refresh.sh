#!/bin/sh
# Build in isolation so --check cannot rewrite the lock, sources or committed assets.
set -eu
export LC_ALL=C
src=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
case ${1-} in ''|--check) ;; *) echo 'usage: refresh.sh [--check]' >&2; exit 2 ;; esac
cd "$src"
node -e 'if (process.versions.node !== require("./package.json").engines.node) throw Error("use the Node version in package.json")'
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/tools/web-editor"
cp -R package.json package-lock.json build.mjs notices.mjs check-fences.mjs src licenses "$tmp/tools/web-editor/"
cd "$tmp/tools/web-editor"
npm ci --ignore-scripts --no-audit --no-fund
node check-fences.mjs
node build.mjs
node notices.mjs
assets=../../crates/noted-server/assets
shasum -a 256 "$assets"/editor.js "$assets"/editor.js.gz "$assets"/editor.js.br package.json package-lock.json build.mjs notices.mjs check-fences.mjs bundled.txt src/* licenses/two-face/* > bundle.sha256
for file in "$assets"/editor.js* bundle.sha256 bundled.txt ../../THIRD_PARTY_NOTICES; do
  if [ "${1-}" = --check ]; then cmp "$file" "$src/$file"; else cp "$file" "$src/$file"; fi
done
