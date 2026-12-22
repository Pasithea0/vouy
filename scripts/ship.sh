#!/usr/bin/env bash
# Ships a Vouy release one step at a time. Each step stops if something is wrong.
#   scripts/ship.sh push     push the commits on main
#   scripts/ship.sh build    build macOS, Windows and Linux on GitHub, then download them
#   scripts/ship.sh release  create the GitHub release from those builds
#   scripts/ship.sh live     put the files on vo.uy and turn on auto-update
set -euo pipefail
cd "$(dirname "$0")/.."
REPO=mohameodo/vouy
V=$(sed -n 's/^version = "\(.*\)"/\1/p' app/Cargo.toml | head -1)
DIR="app/dist/release-$V"
FILES=(Vouy.app.zip Vouy.dmg Vouy.AppImage VouySetup.exe vouy-app.exe vouy-linux-x86_64.tar.gz vouy-linux-aarch64.tar.gz vouy-macos-aarch64.tar.gz vouy-macos-x86_64.tar.gz vouy-windows-x86_64.zip)

die() { echo "Stopped: $*" >&2; exit 1; }
notes() { awk -v v="## [$V]" 'index($0, v) == 1 {on = 1; next} on && /^## \[/ {exit} on' CHANGELOG.md; }
check_files() { for f in "${FILES[@]}" SHA256SUMS; do [ -s "$DIR/$f" ] || die "$DIR/$f is missing. Run: scripts/ship.sh build"; done; (cd "$DIR" && shasum -a 256 -c --quiet SHA256SUMS); }

case "${1:-}" in
push)
  [ "$(git branch --show-current)" = main ] || die "you are not on main"
  git fetch --quiet origin main
  if git log origin/main..HEAD --format=%B | grep -iE '^co-authored-by:.*(claude|anthropic)|generated with.*claude'; then die "a commit names Claude"; fi
  git diff --quiet HEAD || die "some changes are not committed yet"
  git log origin/main..HEAD --oneline
  git push origin main
  ;;
build)
  git fetch --quiet origin main
  SHA=$(git rev-parse HEAD)
  [ "$SHA" = "$(git rev-parse origin/main)" ] || die "push first: scripts/ship.sh push"
  LAST=$(gh run list --repo $REPO --workflow build.yml --limit 1 --json databaseId -q '.[0].databaseId // 0')
  gh workflow run build.yml --repo $REPO --ref main -f platform=all
  RUN=$LAST
  for _ in $(seq 30); do
    sleep 3
    RUN=$(gh run list --repo $REPO --workflow build.yml --commit "$SHA" --event workflow_dispatch --limit 1 --json databaseId -q '.[0].databaseId // 0')
    [ "$RUN" -gt "$LAST" ] && break
  done
  [ "$RUN" -gt "$LAST" ] || die "GitHub did not start the build. See https://github.com/$REPO/actions"
  echo "Watch it at https://github.com/$REPO/actions/runs/$RUN"
  gh run watch "$RUN" --repo $REPO --exit-status --interval 30 || die "a build failed. See: gh run view $RUN --repo $REPO --log-failed"
  rm -rf "$DIR"; mkdir -p "$DIR/raw"
  gh run download "$RUN" --repo $REPO --dir "$DIR/raw"
  get() { local f; f=$(find "$DIR/raw" -type f -name "$1" | head -1); [ -n "$f" ] || die "$1 was not built"; cp "$f" "$DIR/$2"; }
  get Vouy-macos-arm64.dmg Vouy.dmg
  get Vouy-x86_64.AppImage Vouy.AppImage
  for f in VouySetup.exe vouy-app.exe vouy-linux-x86_64.tar.gz vouy-linux-aarch64.tar.gz vouy-macos-aarch64.tar.gz vouy-macos-x86_64.tar.gz vouy-windows-x86_64.zip; do get "$f" "$f"; done
  M=$(mktemp -d)
  hdiutil attach -quiet -nobrowse -readonly -mountpoint "$M" "$DIR/Vouy.dmg"
  ditto -c -k --sequesterRsrc --keepParent "$M/Vouy.app" "$DIR/Vouy.app.zip"
  hdiutil detach -quiet "$M"
  rm -rf "$DIR/raw"
  (cd "$DIR" && shasum -a 256 "${FILES[@]}" > SHA256SUMS)
  echo "$SHA" > "$DIR/COMMIT"
  check_files; ls -lh "$DIR"
  ;;
release)
  check_files
  notes > "$DIR/NOTES.md"; [ -s "$DIR/NOTES.md" ] || die "CHANGELOG.md has no entry for $V"
  gh release create "v$V" --repo $REPO --target "$(cat "$DIR/COMMIT")" --title "Vouy $V" --notes-file "$DIR/NOTES.md" "${FILES[@]/#/$DIR/}" "$DIR/SHA256SUMS"
  ;;
live)
  check_files
  NOTE=${2:-"Desktop pets, a new Crew with chat, clothes to mix, undo for any turn, side panel pages and chat titles that work."}
  D=$(cd "$DIR" && pwd)
  for f in "${FILES[@]}" SHA256SUMS; do
    (cd wiki && bunx wrangler r2 object put "vouy-desktop-releases/releases/$V/$f" --file "$D/$f" --remote)
  done
  for f in Vouy.app.zip vouy-app.exe Vouy.AppImage; do
    [ "$(curl -fsSL "https://vo.uy/releases/$V/$f" | shasum -a 256 | cut -d' ' -f1)" = "$(shasum -a 256 "$D/$f" | cut -d' ' -f1)" ] || die "$f on vo.uy does not match"
  done
  python3 - "$V" "$NOTE" "$D/SHA256SUMS" <<'PY'
import json, pathlib, sys
v, note, sums = sys.argv[1:]
sha = {l.split()[1]: l.split()[0] for l in open(sums)}
files = {"macos-aarch64": "Vouy.app.zip", "windows-x86_64": "vouy-app.exe", "linux-x86_64": "Vouy.AppImage"}
text = json.dumps({"version": v, "notes": note, "files": {k: {"url": f"https://vo.uy/releases/{v}/{f}", "sha256": sha[f]} for k, f in files.items()}}, indent=2) + "\n"
old = json.load(open("wiki/out/agents/latest.json"))["version"]
for p in pathlib.Path("wiki/out").glob("**/*download*"):
    for q in [p] if p.is_file() else p.glob("*.txt"):
        t = q.read_text()
        q.write_text(t.replace(f"/releases/{old}/", f"/releases/{v}/").replace(f">{old}<", f">{v}<").replace(f'"{old}"', f'"{v}"').replace(f'\\"{old}\\"', f'\\"{v}\\"'))
open("wiki/out/agents/latest.json", "w").write(text)
PY
  (cd wiki && bunx wrangler deploy)
  curl -fsS "https://vo.uy/agents/latest.json?t=$(date +%s)" | grep '"version"'
  ;;
*) sed -n '2,6p' "$0"; exit 1 ;;
esac
