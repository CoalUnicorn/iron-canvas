#!/usr/bin/env bash
# Run from the repository root after the selected web example builds.
set -euo pipefail

game=${1:?Select wordle or doom.}
destination=${2:?Specify an empty output directory.}
case "$game" in
  wordle|doom) ;;
  *) echo "Unknown example: $game" >&2; exit 1 ;;
esac

dist="examples/$game-web/dist"
test -f "$dist/index.html"
mkdir -p "$destination"
if [[ -n "$(ls -A -- "$destination")" ]]; then
  echo "Select an empty output directory." >&2
  exit 1
fi

# The two workflows publish different games at the same site root.
# Enable the play link only when this build includes its destination.
sed "s/hidden data-game=\"$game\"/data-game=\"$game\"/" \
  examples/pages/index.html > "$destination/index.html"
cp examples/pages/gallery.css "$destination/"
cp -R examples/pages/previews "$destination/"
cp crates/iron-canvas-export/assets/OFL.txt "$destination/previews/"
cp -R "$dist" "$destination/$game"
