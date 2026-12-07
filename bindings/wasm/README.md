# WebAssembly binding

This `wasm-bindgen` crate packs the IronCalc engine and the Iron Canvas
renderer into one module. It has no separate JavaScript bridge for workbook
data.

## Build

Build the package from the repository root:

```sh
wasm-pack build bindings/wasm --target web
```

The React example uses `bindings/wasm/pkg` as a local npm package. Build the
package before you run `npm install` in the example.

## JavaScript API

Initialize the module before you create a workbook or a renderer. This example
uses a canvas with the ID `grid`.

```js
import init, { Model, WorksheetRenderer } from "./pkg/iron_canvas_wasm.js";

await init();
const canvas = document.querySelector("#grid");
const model = new Model("Workbook", "en", "UTC", "en");
model.setUserInput(0, 1, 1, "Hello");

const renderer = new WorksheetRenderer(canvas);
renderer.resize(640, 400, window.devicePixelRatio);
renderer.render(model, 1n, 0n);
```

`Model` holds the workbook. `WorksheetRenderer` borrows the model for each
draw. Change `workbookId` when you replace the model. Increase `revision` after
a change to the workbook contents. Draw again after `resize`, because a size
change clears the canvas. Call `fontsChanged` and draw again after a font
loads. Use the same draw method for each redraw.

Call `renderer.setShowHeaders(false)` to hide the row numbers and column
letters. Draw again to use the full canvas for cells. The setting stays in
effect after `resize`. New renderers show headers by default.

Call `renderer.setRangeMarks(marks)` to set passive inspection marks for each
later draw. Each mark has this shape:

```js
{
  sheet: 0,        // worksheet index
  firstRow: 1,     // inclusive cell coordinate
  firstCol: 1,
  lastRow: 3,
  lastCol: 3,
  style: "tint",   // "outline" or "tint"
  colorIndex: 0,   // inspection palette entry, 0 to 5
}
```

Use `"outline"` to keep cell colours readable. Use `"tint"` for stronger
emphasis. A mark draws only on its own sheet. An empty array clears all marks.
The draw fails if a sheet index or range is outside the workbook. A failed draw
keeps the previous frame.

Use `render(model, workbookId, revision)` for a cell-aligned view. It reads
the first visible cell and the active cell from the model. It draws with zero
pixel offsets and shows only the active cell as the selection.

Use `renderView(model, workbookId, revision)` for an interactive canvas. It
uses the navigation controller's pixel offsets and selection. It restores
the saved scroll position when the selected sheet changes. To move
the current view to a cell, call `model.setTopLeftVisibleCell(row, column)`
and then `renderView`. An axis with the same first cell keeps its pixel offset.
Call `scrollBy(model, workbookId, revision, dx, dy)` with deltas in CSS pixels.
After the host handles its shortcuts, pass remaining keyboard events to
`keyDown(model, workbookId, revision, event)`. It returns `true` when the
grid uses the key. Use `goToCell` to select and reveal a cell from a host
shortcut. These input methods draw when the view or selection changes.

Listen for `contextrestored` on the canvas. In the listener, use
`requestAnimationFrame` to draw the current workbook after all restoration
listeners run. Use `renderView` for an interactive canvas or `render` for a
cell-aligned view. Use the current workbook ID and revision. Remove the
listener and cancel any pending draw before you free the renderer.

`Model.fromXlsx(bytes, name, locale, timezone, language)` loads an `.xlsx`
workbook. `model.free()` and `renderer.free()` release the WebAssembly memory.

## Tests

Run the browser tests from the repository root. The runner version must match
the `wasm-bindgen` version in `Cargo.lock`.

```sh
CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUNNER=wasm-bindgen-test-runner \
  cargo test -p iron-canvas-wasm --target wasm32-unknown-unknown --lib --locked
```
