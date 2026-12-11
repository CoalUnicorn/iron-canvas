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

Install the `rsvg-convert` tool from librsvg.
Run this command from the iron-canvas repository root.

```sh
cargo run --locked -p iron-canvas-gallery
```

The Rust generator loads each workbook once. It sets the Wordle date
and guesses in memory. It uses the Doom game's movement code to calculate
the Doom frames. Iron Canvas exports each frame directly from the calculated
workbook. The generator draws the Doom frames as PNG images at their
original size and puts them in one animated SVG. This keeps the cell
edges clean at thumbnail size.
[Rust generator](src/main.rs)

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
