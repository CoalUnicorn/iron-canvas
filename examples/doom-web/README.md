# Doom worksheet on the web

This example runs the workbook in a browser worker. Leptos handles the
file picker and keyboard. IronCalc recalculates the workbook, and Iron
Canvas draws the `Screen` worksheet in the worker.

## Run locally

Install Trunk and the Rust Wasm target. From this directory, run
`trunk serve --locked`. Open the URL printed by Trunk in a browser that
supports `OffscreenCanvas`.

Choose your local copy of `Doom.cf-formula.xlsx`. Use **WASD** to move,
**Q** to turn left, **E** to turn right, **Space** to shoot, and **R** to
reload. Hold a key to repeat its action. Press **R** once for each reload.
Click the game screen if it loses keyboard focus.

Add `?timings=1` to the page URL to log workbook, render, and input-to-reply
times in milliseconds. The game reads the workbook in the browser.

## GitHub Pages

```sh
trunk build --release --locked --public-url /iron-canvas/doom/
```

The **Publish Doom worksheet** workflow builds the page and worker.
Set GitHub Pages to use GitHub Actions, then run the workflow manually to
publish this example at `/iron-canvas/doom/`. The artifact is a complete
project site with a link to the demo at its root.

The site uses a local file picker. If you have permission to redistribute
the workbook, you can add it to a future build as a static asset.

## Local verification

The release build ran in headless Chromium at `/iron-canvas/doom/`.
The check used `Doom.cf-formula.xlsx` and verified all eight actions,
visible frame changes, held-key repeat, release, focus loss, and one
reload per press.
