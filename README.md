# Iron Canvas

Spreadsheets renderer using IronCalc as engine.

## Overview

Worksheet viewport is composed trough [IronCalc](https://github.com/ironcalc/IronCalc) engine via  [compiler](crates/iron-canvas-ironcalc/src/compiler.rs).

To draw a worksheet in the browser, see [Canvas 2D on the page and in a worker](crates/iron-canvas-canvas2d/README.md).

## Examples

GTK4 workbook viewer.
``` sh
cargo run -r --example linux_xlsx_viewer_gtk4 <file.xlsx>
```

React workbook viewer.
```sh
cd examples/react
npm run build:wasm
npm install
npm run dev
```

[Daily word worksheet](examples/wordle-web/README.md) for GitHub Pages.

[Play the Doom worksheet in a browser](examples/doom-web/README.md).
