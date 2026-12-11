# Daily word worksheet

Vite example opens [the Wordle workbook](assets/wordle.xlsx).
IronCalc calculates the daily answer, letter results, and game status.
Iron Canvas draws the . The page uses the [existing WebAssembly binding](../../bindings/wasm/README.md).

Enter five letters in the active row, or paste a five-letter word. Press Enter
to submit it. The page converts letters to uppercase. A word that is missing
from the list stays in the row for correction. It shows no letter results and
does not advance the game. An accepted word shows its letter results and locks
the row. Play ends after a correct guess or six accepted guesses. Reload the
page to play the daily puzzle again. The daily answer uses Coordinated
Universal Time (UTC).

Each row in `Engine!M3:M8` joins the five letters from its guess row in
`Wordle!D4:H9`. The adjacent cell in `Engine!N3:N8` checks the word against
`Words!A2:A1000`. The result formulas in `Engine!A3:K8` return no letter
results until this check returns TRUE. The page draws the guess when this
check returns TRUE. The five flags in `Wordle!R:V` identify a correct guess.
The page clears the sample guesses in memory when a game starts.

## Run locally

Install Node.js 24, Rust, and `wasm-pack`. Add the Rust target
`wasm32-unknown-unknown`. Run these commands from the repository root.

```sh
rustup target add wasm32-unknown-unknown
cd examples/wordle-web
npm run dev
```

Open the address that Vite prints. Run `npm run build` to check the TypeScript
and build `dist/`. Run `npm run preview` to serve the build locally.
