# Worksheet gallery

The [landing page](index.html) shows a preview of each workbook. Select a
preview to open the full SVG (Scalable Vector Graphics) image. The page
works without JavaScript.

Select **Animate preview** on either card. Wordle shows one guess at a
time. Doom moves forward, turns, and returns. Clear the checkbox to
show the still image. Select the image to open the current preview at full size.

| Example | Preview range | Preview content |
| --- | --- | --- |
| [Wordle](../wordle-web/README.md) | `Wordle!B4:K15` | Four sample guesses, the result, and the worksheet keyboard |
| [Doom](../doom-web/README.md) | `Screen!A1:CW62` | The first game frame and a short walk through the maze |

Each publish workflow includes both previews. Each workflow adds a play
link for its own game. Both workflows use the same GitHub Pages site.
The last deployment determines which game visitors can play.

## Update the previews

Build the IronCalc Python binding from the sibling IronCalc checkout.
Install Maturin and the `rsvg-convert` tool from librsvg.
Run these commands from the iron-canvas repository root.

```sh
python3 -m venv target/gallery-python/venv
maturin build --locked --manifest-path ../IronCalc/bindings/python/Cargo.toml \
  --target-dir target/gallery-python/build --out target/gallery-python/wheels \
  --interpreter target/gallery-python/venv/bin/python
target/gallery-python/venv/bin/python -m pip install --no-index --force-reinstall \
  target/gallery-python/wheels/ironcalc-*.whl
target/gallery-python/venv/bin/python examples/pages/export_previews.py
```

The Python binding sets the puzzle date and the guesses in memory.
It calculates each board and saves a temporary workbook. Iron Canvas
exports each board as an SVG. The animated SVG shows the empty board,
then each guess. It holds the solved board before it repeats. The Doom
preview uses the movement formulas from the bundled workbook. The script
copies each move into `NewPosition` and calculates the next game frame.
It draws each frame at its native size and embeds the resulting PNG images
in one animated SVG. This keeps the cell edges clean at thumbnail size.
[Iron Canvas workbook exporter](../../crates/iron-canvas/examples/export_workbook.rs)

## Open the page

Open `examples/pages/index.html` in a browser to inspect both previews.

To check a play link, first build the web example. Run these commands
from the repository root. Use an empty output directory.

```sh
bash examples/pages/assemble.sh wordle target/gallery/iron-canvas
python3 -m http.server --directory target/gallery
```

Open `http://localhost:8000/iron-canvas/`. For Doom, use the public URL
`/iron-canvas/doom/` for the Trunk build. Pass `doom` to the assembly script.
