# Daily word worksheet

This Vite example opens [the Wordle workbook](../games/wordle.xlsx). IronCalc
calculates the daily answer, letter results, and game status. Iron Canvas
draws the board without row or column headers. The page uses the
[existing WebAssembly binding](../../bindings/wasm/README.md).

The page has text controls for `Wordle!D4:H9`. Each cell accepts one letter
from A to Z. The page converts lowercase input to uppercase. Backspace and
Delete clear a cell. The page uses Coordinated Universal Time (UTC) for the
daily answer. Select **Reset** to clear the guesses for the daily puzzle.

The workbook gives feedback after each letter. Its status counts entries in
column D. On the last row, it can show the answer as soon as you fill D9.
You can continue to edit all 30 guess cells.

## Run locally

Install Node.js 24, Rust, and `wasm-pack`. Add the Rust target
`wasm32-unknown-unknown`. Run these commands from the repository root.

```sh
rustup target add wasm32-unknown-unknown
cd examples/wordle-web
npm ci
npm run dev
```

Open the address that Vite prints. Run `npm run build` to check the TypeScript
and build `dist/`. Run `npm run preview` to serve the build locally.

## Publish to GitHub Pages

Add the example, workflow, and source workbook to the default branch. In the
repository settings, open **Pages**. Select **GitHub Actions** as the source.
Run **Publish daily word worksheet** from the Actions tab. The workflow uses
this example as the complete Pages site. It shows the site URL after
deployment. [GitHub Pages publishing settings](https://docs.github.com/en/pages/getting-started-with-github-pages/configuring-a-publishing-source-for-your-github-pages-site#publishing-with-a-custom-github-actions-workflow)

The build includes the original XLSX file. Visitors can download it from the
site assets. The browser loads it to calculate the puzzle.
