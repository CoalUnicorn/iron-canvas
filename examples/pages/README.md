# Worksheet gallery

The [landing page](index.html) shows a preview of each workbook. Select a
preview to open the full SVG (Scalable Vector Graphics) image. The page
works without JavaScript.

| Example | Preview range | Preview content |
| --- | --- | --- |
| [Wordle](../wordle-web/README.md) | `Wordle!D4:H7` | Three sample guesses and one empty row |
| [Doom](../doom-web/README.md) | `Screen!A1:CW62` | The first game frame |

Each publish workflow includes both previews. Each workflow adds a play
link for its own game. Both workflows use the same GitHub Pages site.
The last deployment determines which game visitors can play.

## Update the previews

Run this command from the repository root.

```sh
python3 examples/pages/export_previews.py
```

The script uses the [workbook exporter](../../crates/iron-canvas/examples/export_workbook.rs).
It sets the puzzle date and the sample guesses in a temporary copy of
the Wordle workbook. It reads the first frame from the bundled Doom workbook.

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
