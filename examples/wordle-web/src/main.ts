import init, {
  Model,
  WorksheetRenderer,
} from "../../../bindings/wasm/pkg/iron_canvas_wasm.js";
import workbookUrl from "../assets/wordle.xlsx?url";
import { bindGuessRow, type GuessCell } from "./guess-inputs";
import "./style.css";

const firstRow = 4;
const lastRow = 9;
const firstColumn = 4;
const lastColumn = 8;

// Engine Column N checks the joined row against the word list.
const wordListColumn = 14;
// Wordle Columns R:V mark right place. Columns W:AA mark wrong place.
const rightPlaceOffset = 14;
const wrongPlaceOffset = 19;

type LetterFeedback = "Right place" | "Wrong place" | "Absent";

function requireElement<T extends HTMLElement>(selector: string, type: { new (): T }): T {
  const element = document.querySelector(selector);
  if (!(element instanceof type)) throw new Error(`Missing element: ${selector}`);
  return element;
}

function reportError(message: string, error: unknown): void {
  const status = document.querySelector("#load");
  if (status instanceof HTMLElement) {
    status.textContent = message;
    status.hidden = false;
  }
  console.error(error);
}

function getCellRect(renderer: WorksheetRenderer, row: number, column: number) {
  const [left, top, width, height] = renderer.cellRect(row, column) ?? [];
  if (left === undefined || top === undefined || width === undefined || height === undefined) {
    throw new Error(`Missing geometry for row ${row}, column ${column}`);
  }
  return { left, top, width, height };
}

function percent(value: number, total: number): string {
  return `${100 * value / total}%`;
}

function loadWorkbook(bytes: Uint8Array): Model {
  const model = Model.fromXlsx(bytes, "Xlsx Wordle", "en", "UTC", "en");
  try {
    if (model.sheetName(model.selectedSheet()) !== "Wordle") {
      throw new Error("The selected sheet is not Wordle");
    }
    // Start each game with empty input cells, even if the workbook has sample guesses.
    const sheet = model.selectedSheet();
    for (let row = firstRow; row <= lastRow; row += 1) {
      for (let column = firstColumn; column <= lastColumn; column += 1) {
        if (model.formattedCellValue(sheet, row, column) !== "") {
          model.setUserInput(sheet, row, column, "");
        }
      }
    }
    model.evaluate();
    model.setTopLeftVisibleCell(2, 2);
    return model;
  } catch (error) {
    model.free();
    throw error;
  }
}

async function openWorksheet(): Promise<void> {
  const worksheet = requireElement("#worksheet", HTMLDivElement);
  const canvas = requireElement("#worksheet canvas", HTMLCanvasElement);
  const guessCells = requireElement("#guess-cells", HTMLDivElement);
  const load = requireElement("#load", HTMLParagraphElement);
  const result = requireElement("#result", HTMLParagraphElement);
  const legend = requireElement("#legend", HTMLUListElement);

  const [response] = await Promise.all([fetch(workbookUrl), init()]);
  if (!response.ok) throw new Error(`Workbook request failed (${response.status})`);

  const bytes = new Uint8Array(await response.arrayBuffer());
  const model = loadWorkbook(bytes);
  const sheet = model.selectedSheet();
  const renderer = new WorksheetRenderer(canvas);
  const dpr = window.devicePixelRatio;
  const workbookId = 1n;
  let revision = 0n;

  // Show range B2:K19 for game area.
  renderer.setShowHeaders(false);
  renderer.resize(800, 760, dpr);
  renderer.renderView(model, workbookId, revision);
  const gameArea = getCellRect(renderer, 19, 11);
  const canvasWidth = gameArea.left + gameArea.width;
  const canvasHeight = gameArea.top + gameArea.height;
  renderer.resize(canvasWidth, canvasHeight, dpr);
  renderer.renderView(model, workbookId, revision);

  const guessRows: GuessCell[][] = [];
  const engine = Array.from({ length: model.sheetCount() }, (_, index) => index)
    .find((index) => model.sheetName(index) === "Engine");
  if (engine === undefined) throw new Error("Missing Engine worksheet");
  const engineSheet = engine;
  let activeRow = firstRow;

  function enableActiveRow(): void {
    for (const cell of guessRows.flat()) {
      cell.input.readOnly = cell.row !== activeRow;
      cell.input.tabIndex = cell.row === activeRow ? 0 : -1;
    }
  }

  function writeRow(row: GuessCell[]): void {
    for (const cell of row) model.setUserInput(sheet, cell.row, cell.column, cell.value);
  }

  function clearRow(row: GuessCell[]): void {
    for (const cell of row) model.setUserInput(sheet, cell.row, cell.column, "");
  }

  function readFeedback(row: GuessCell[]): LetterFeedback[] {
    return row.map(({ row: guessRow, column }) => {
      if (model.formattedCellValue(sheet, guessRow, column + rightPlaceOffset) === "TRUE") {
        return "Right place";
      }
      if (model.formattedCellValue(sheet, guessRow, column + wrongPlaceOffset) === "TRUE") {
        return "Wrong place";
      }
      return "Absent";
    });
  }

  function submitGuess(): void {
    if (activeRow > lastRow) return;
    const row = guessRows[activeRow - firstRow]!;
    const word = row.map((cell) => cell.value).join("");
    if (!/^[A-Z]{5}$/.test(word)) {
      load.textContent = "Enter five letters.";
      load.hidden = false;
      row.find((cell) => !cell.value)?.input.focus();
      return;
    }

    let accepted = false;
    try {
      writeRow(row);
      // Engine Column M joins this row's letters. Column N checks the word
      // against Words. The workbook hides the letter results until N accepts it.
      const valid = model.formattedCellValue(engineSheet, activeRow - 1, wordListColumn);
      if (valid === "FALSE") {
        load.textContent = word + " is not in the word list. Try another word.";
        load.hidden = false;
        focusCell(activeRow, firstColumn);
        return;
      }
      if (valid !== "TRUE") throw new Error("Invalid word-list result: " + valid);
      const feedback = readFeedback(row);
      accepted = true;
      row.forEach((cell, index) => cell.input.setAttribute("aria-description", feedback[index]!));
      const won = feedback.every((description) => description === "Right place");
      activeRow = won ? lastRow + 1 : activeRow + 1;
      enableActiveRow();
      revision += 1n;
      renderer.renderView(model, workbookId, revision);
      showGameStatus();
      load.hidden = true;
      if (activeRow <= lastRow) focusCell(activeRow, firstColumn);
    } catch (error) {
      reportError("The worksheet could not update.", error);
    } finally {
      // A rejected or failed draft stays in the browser inputs for correction.
      // Clear the sheet row so the status count includes accepted rows only.
      if (!accepted) clearRow(row);
    }
  }

  function focusCell(row: number, column: number): void {
    guessRows[row - firstRow]?.[column - firstColumn]?.input.focus();
  }

  function showGameStatus(): void {
    const status = model.formattedCellValue(sheet, 11, firstColumn);
    if (result.textContent !== status) result.textContent = status;
  }

  // Keep draft letters in the active row until the player submits the word.
  for (let row = firstRow; row <= lastRow; row += 1) {
    const rowCells: GuessCell[] = [];
    guessRows.push(rowCells);
    for (let column = firstColumn; column <= lastColumn; column += 1) {
      const { left, top, width, height } = getCellRect(renderer, row, column);
      const address = `${String.fromCharCode(64 + column)}${row}`;
      const input = document.createElement("input");
      input.type = "text";
      input.enterKeyHint = "enter";
      input.autocomplete = "off";
      input.autocapitalize = "characters";
      input.spellcheck = false;
      input.setAttribute("aria-label", address);
      input.style.left = percent(left, canvasWidth);
      input.style.top = percent(top, canvasHeight);
      input.style.width = percent(width, canvasWidth);
      input.style.height = percent(height, canvasHeight);

      const cell: GuessCell = { row, column, input, value: "" };
      rowCells.push(cell);
      guessCells.append(input);
    }
    bindGuessRow(rowCells, {
      onSubmit: submitGuess,
      onEdit: () => { load.hidden = true; },
    });
  }

  enableActiveRow();
  showGameStatus();
  worksheet.hidden = false;
  legend.hidden = false;
  load.hidden = true;
}

openWorksheet().catch((error: unknown) => {
  reportError("The worksheet could not open. Reload the page to try again.", error);
});
