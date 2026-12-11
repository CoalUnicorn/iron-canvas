#!/usr/bin/env bash
# Run from the repository root after the selected web example builds.
set -euo pipefail

example=${1:?Select wordle, doom, or both.}
destination=${2:?Specify an empty output directory.}
case "$example" in
  wordle) examples=(wordle); link_filter='s/data-game="doom"/hidden data-game="doom"/' ;;
  doom) examples=(doom); link_filter='s/data-game="wordle"/hidden data-game="wordle"/' ;;
  both) examples=(wordle doom); link_filter='' ;;
  *) echo "Unknown example: $example" >&2; exit 1 ;;
esac

for example in "${examples[@]}"; do
  test -f "examples/$example-web/dist/index.html"
done
mkdir -p "$destination"
if [[ -n "$(ls -A -- "$destination")" ]]; then
  echo "Select an empty output directory." >&2
  exit 1
fi

# Pull request builds can include only one game. Hide the link to the other game.
# Map the local workbook paths to downloads inside the published site.
sed -e "$link_filter" \
  -e 's|href="\.\./wordle-web/assets/wordle\.xlsx"|href="./workbooks/wordle.xlsx"|' \
  -e 's|href="\.\./doom-web/assets/Doom\.xlsx"|href="./workbooks/Doom.xlsx"|' \
  examples/pages/index.html > "$destination/index.html"
mkdir -p "$destination/workbooks"
cp examples/wordle-web/assets/wordle.xlsx examples/doom-web/assets/Doom.xlsx "$destination/workbooks/"
cp examples/pages/gallery.css "$destination/"
cp -R examples/pages/previews "$destination/"
cp crates/iron-canvas-export/assets/OFL.txt "$destination/previews/"
for example in "${examples[@]}"; do
  cp -R "examples/$example-web/dist" "$destination/$example"
done
