# Daily word worksheet

This Vite example opens [the Wordle workbook](assets/wordle.xlsx). IronCalc
calculates the daily answer, letter results, and game status. Iron Canvas
draws the board without row or column headers. The page uses the
[existing WebAssembly binding](../../bindings/wasm/README.md).

Enter five letters in the active row, or paste a five-letter word. Press Enter
or select **Submit guess**. The page converts letters to uppercase. If the
word is missing from the list, edit the same row and submit again. An
accepted guess locks the row. Play ends after a correct guess or six accepted
guesses. Select **Reset** to play the daily puzzle again. The daily answer
uses Coordinated Universal Time (UTC).

Each row in `Engine!M3:M8` joins the five letters from its guess row in
`Wordle!D4:H9`. The adjacent cell in `Engine!N3:N8` checks the word against
`Words!A2:A1000`. The page draws the guess when this check returns TRUE.
The five flags in `Wordle!R:V` identify a correct guess. The page clears
the sample guesses in memory when a game starts or resets.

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
