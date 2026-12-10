# Doom worksheet on the web

Open the page to play the bundled Doom workbook. IronCalc calculates each
move in a browser worker. Iron Canvas draws the `Screen` worksheet.
The web and GTK examples use the same controls and workbook rules from
the [Doom workbook package](game/src/workbook.rs).

## Run locally

Install Trunk and add the Rust target for WebAssembly (Wasm). Run these
commands from the repository root.

```sh
rustup target add wasm32-unknown-unknown
cd examples/doom-web
trunk serve --locked
```

Cargo uses the Iron Canvas crates in this checkout.
Open the address that Trunk prints. Use a browser that supports module
workers and `OffscreenCanvas`. Click the game screen to give it keyboard focus.

| Key | Action |
| --- | --- |
| W, S | Move forward or backward |
| A, D | Move left or right |
| Q, E | Turn left or right |
| Space | Shoot |
| R | Reload once per press |

Hold a movement key or Space to repeat the action.
Add `?timings=1` to the page address to print calculation and drawing
times in the browser console.

## Worker

The page waits for the worker to install its message handler. It then
transfers the game canvas to the worker. The worker opens the bundled
workbook and draws the first frame. The page enables the controls when
it receives the first frame confirmation.

The page sends one action at a time. The worker updates the workbook and
draws the result before it confirms the action. This limits the number
of requests when a player holds a key.

## Build the site

From this directory, run the following command for a site under
`/iron-canvas/doom/`. Change the public URL to match the deployment path.

```sh
trunk build --release --locked --public-url /iron-canvas/doom/
```

Serve the contents of `dist/` at that path. The worker includes the
[game workbook](assets/Doom.xlsx). The site needs only a static HTTP server.
The **Publish Doom worksheet** workflow builds and publishes this site
when you run it from GitHub Actions.
