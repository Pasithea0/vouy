#!/bin/sh
# Build one self-contained `vouy-hermes` with node's own single-executable support, for machines where
# bun will not run (it needs SSE4.2) or is not installed. Output: hermes/bin/vouy-hermes-<os>-<arch>.
#
# The blob is node + the bundle; postject slides it into a copy of the node binary.
set -e
here=$(cd "$(dirname "$0")/.." && pwd)
work=${TMPDIR:-/tmp}/vouy-hermes-sea
out=$here/bin/vouy-hermes-$(uname -s | tr '[:upper:]' '[:lower:]')-$(uname -m)
mkdir -p "$work" "$here/bin"

esbuild=$(command -v esbuild || true)
postject=$(command -v postject || true)
if [ -z "$esbuild" ] || [ -z "$postject" ]; then
  echo "build-sea: needs esbuild and postject on PATH (npm i -g esbuild postject)" >&2
  exit 1
fi

"$esbuild" "$here/src/main.ts" --bundle --platform=node --format=cjs --target=node22 \
  --log-level=warning --outfile="$work/main.cjs"

cat > "$work/sea-config.json" <<'JSON'
{"main":"main.cjs","output":"sea-prep.blob","disableExperimentalSEAWarning":true,"useSnapshot":false,"useCodeCache":false}
JSON

(cd "$work" && node --experimental-sea-config sea-config.json)
cp "$(command -v node)" "$out"
if [ "$(uname -s)" = "Darwin" ]; then
  codesign --remove-signature "$out" 2>/dev/null || true
fi
"$postject" "$out" NODE_SEA_BLOB "$work/sea-prep.blob" --sentinel-fuse NODE_SEA_FUSE_fce680ab2cc467b6e072b8b5df1996b2 >/dev/null
if [ "$(uname -s)" = "Darwin" ]; then
  codesign --sign - "$out"
fi
chmod +x "$out"
echo "built $out ($(wc -c < "$out") bytes)"
