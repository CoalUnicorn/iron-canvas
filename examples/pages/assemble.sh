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
# Map the local workbook paths to downloads inside the published site.
sed -e "s/hidden data-game=\"$game\"/data-game=\"$game\"/" \
  -e 's|href="\.\./wordle-web/assets/wordle\.xlsx"|href="./workbooks/wordle.xlsx"|' \
  -e 's|href="\.\./doom-web/assets/Doom\.xlsx"|href="./workbooks/Doom.xlsx"|' \
  examples/pages/index.html > "$destination/index.html"
mkdir -p "$destination/workbooks"
cp examples/wordle-web/assets/wordle.xlsx examples/doom-web/assets/Doom.xlsx "$destination/workbooks/"
cp examples/pages/gallery.css "$destination/"
cp -R examples/pages/previews "$destination/"
cp crates/iron-canvas-export/assets/OFL.txt "$destination/previews/"
cp -R "$dist" "$destination/$game"
