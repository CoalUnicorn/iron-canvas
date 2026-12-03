# Daily word worksheet

This Vite example opens [the Wordle workbook](assets/wordle.xlsx). IronCalc
calculates the daily answer, letter results, and game status. Iron Canvas
draws the board without row or column headers. The page uses the
[existing WebAssembly binding](../../bindings/wasm/README.md).

Enter five letters in the active row, or paste a five-letter word. Press Enter
to submit it. The page converts letters to uppercase. If the
word is missing from the list, edit the same row and submit again. An
accepted guess locks the row. Play ends after a correct guess or six accepted
guesses. Reload the page to play the daily puzzle again. The daily answer
uses Coordinated Universal Time (UTC).

Each row in `Engine!M3:M8` joins the five letters from its guess row in
`Wordle!D4:H9`. The adjacent cell in `Engine!N3:N8` checks the word against
`Words!A2:A1000`. The page draws the guess when this check returns TRUE.
The five flags in `Wordle!R:V` identify a correct guess. The page clears
the sample guesses in memory when a game starts.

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
Run **Publish worksheet examples** from the Actions tab.

After deployment, open [Wordle](https://coalunicorn.github.io/iron-canvas/wordle/)
or the [worksheet list](https://coalunicorn.github.io/iron-canvas/).
To publish another example, add its build to a separate folder in `_site/` in
the same workflow. Add its link to the [worksheet list](../pages/index.html).

The build includes an adapted copy of the
[Wordle workbook from IronCalc](https://github.com/ironcalc/IronCalc/blob/main/xlsx/tests/templates/wordle.xlsx).
The browser loads this copy to calculate the puzzle.
