# React grid example

This example hosts the Iron Canvas renderer in React, with a worksheet tab bar
and browser-side `.xlsx` loading. The example has no Rust crate. It uses the
`iron-canvas-wasm` package from `bindings/wasm/pkg`.

## Run

Install the WebAssembly target and `wasm-pack`. Then run these commands from
the Iron Canvas checkout:

```sh
cd examples/react
npm run build:wasm
npm install
npm run dev
```

`npm run build:wasm` builds `bindings/wasm/pkg`. `npm install` links that
directory as the local `iron-canvas-wasm` package. `npm run dev` rebuilds the
package and starts Vite.

The demo opens with a small sample workbook. Use **Load workbook** to choose an
`.xlsx` file; visible worksheets are shown as tabs along the bottom. Scroll over
the grid to move by pixel. Hold Shift for horizontal wheel scrolling. Each
sheet keeps its scroll position when you change tabs.

Focus the grid to use the arrow keys. Hold Shift to extend the selection.
Press F4 to go to A1. Use `+` to add a worksheet.

`npm run build` rebuilds the WebAssembly package, checks the TypeScript types,
and creates the production bundle.

## Tests

The workbook renderer tests are in `bindings/wasm`. Run them from the Iron
Canvas checkout with a browser test runner that matches the `wasm-bindgen`
version in `Cargo.lock`.

```sh
CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUNNER=wasm-bindgen-test-runner \
  cargo test -p iron-canvas-wasm --target wasm32-unknown-unknown --lib --locked
```
