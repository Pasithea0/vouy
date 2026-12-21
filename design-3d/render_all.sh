#!/bin/bash
# Renders every loop used in the app. OUT defaults to ./frames
set -u; cd "$(dirname "$0")"; OUT=${1:-frames}; B=${BLENDER:-/Applications/Blender.app/Contents/MacOS/Blender}
{ for a in wave idle happy; do echo "vouy $a 576 20 $([ $a = idle ] && echo 2 || echo 1)"; done
  for l in scout maker critic tester writer keeper; do echo "$l work 288 16 2"; echo "$l idle 288 16 3"; done; } |
xargs -P 2 -L 1 bash -c '"$0" -b --python vouy_character.py -- --look $2 --action $3 --size $4 --samples $5 --step $6 --out "$1" 2>&1 | grep -E "Error|DONE" | sed "s/^/$2 $3 /"' "$B" "$OUT"
# The working loop and lighter copies for small sizes, then: python3 pack.py OUT
"$B" -b --python vouy_character.py -- --look vouy --action work --size 288 --samples 24 --step 2 --out "$OUT" >/dev/null
for f in "$OUT"/vouy-{idle,wave,happy}-[0-9]*.png; do n=$(basename "$f" .png); sips -Z 288 "$f" --out "$OUT/${n%-*}-small-${n##*-}.png" >/dev/null; done
