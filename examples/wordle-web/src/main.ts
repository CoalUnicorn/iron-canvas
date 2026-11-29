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
  const model = Model.fromXlsx(bytes, "Daily word worksheet", "en", "UTC", "en");
  try {
    if (model.sheetName(model.selectedSheet()) !== "Wordle") {
      throw new Error("The selected sheet is not Wordle");
    }
    // The source workbook contains sample guesses. Start each game with empty input cells.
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

  // Use the cell bounds of B2:K15 to show only the board and its results.
  renderer.resize(800, 760, dpr);
  renderer.renderView(model, workbookId, revision);
  const firstCell = getCellRect(renderer, 2, 2);
  const lastCell = getCellRect(renderer, 15, 11);
  const canvasWidth = lastCell.left + lastCell.width;
  const canvasHeight = lastCell.top + lastCell.height;
  // The header divider extends one pixel into the first cell.
  const bodyLeft = firstCell.left + 1;
  const bodyTop = firstCell.top + 1;
  const bodyWidth = canvasWidth - bodyLeft;
  const bodyHeight = canvasHeight - bodyTop;
  renderer.resize(canvasWidth, canvasHeight, dpr);
  renderer.renderView(model, workbookId, revision);
  worksheet.style.aspectRatio = `${bodyWidth} / ${bodyHeight}`;
  canvas.style.left = percent(-bodyLeft, bodyWidth);
  canvas.style.top = percent(-bodyTop, bodyHeight);
  canvas.style.width = percent(canvasWidth, bodyWidth);
  canvas.style.height = percent(canvasHeight, bodyHeight);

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
    try {
      // M joins this row's letters. N checks the joined word against Words.
      // Render the row only after N accepts it. Keep a rejected draft in the inputs.
      let feedback: string[] | undefined;
      try {
        for (const cell of row) model.setUserInput(sheet, activeRow, cell.column, cell.value);
        const valid = model.formattedCellValue(engineSheet, activeRow - 1, 14);
        if (valid === "FALSE") {
          load.textContent = word + " is not in the word list. Try another word.";
          load.hidden = false;
          focusCell(activeRow, firstColumn);
          return;
        }
        if (valid !== "TRUE") throw new Error("Invalid word-list result: " + valid);
        feedback = row.map(({ column }) => {
          // R:V mark correct positions. W:AA mark letters in other positions.
          if (model.formattedCellValue(sheet, activeRow, column + 14) === "TRUE") return "Right place";
          return model.formattedCellValue(sheet, activeRow, column + 19) === "TRUE"
            ? "Wrong place" : "Absent";
        });
      } finally {
        if (!feedback) {
          for (const cell of row) model.setUserInput(sheet, activeRow, cell.column, "");
        }
      }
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
      input.style.left = percent(left - bodyLeft, bodyWidth);
      input.style.top = percent(top - bodyTop, bodyHeight);
      input.style.width = percent(width, bodyWidth);
      input.style.height = percent(height, bodyHeight);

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
