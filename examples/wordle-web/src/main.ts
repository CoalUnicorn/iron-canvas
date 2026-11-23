import init, {
  Model,
  WorksheetRenderer,
} from "../../../bindings/wasm/pkg/iron_canvas_wasm.js";
import workbookUrl from "../../games/wordle.xlsx?url";
import "./style.css";

const firstRow = 4;
const lastRow = 9;
const firstColumn = 4;
const lastColumn = 8;
const letter = /^[A-Za-z]$/;
const arrowOffsets = new Map<string, readonly [row: number, column: number]>([
  ["ArrowLeft", [0, -1]],
  ["ArrowRight", [0, 1]],
  ["ArrowUp", [-1, 0]],
  ["ArrowDown", [1, 0]],
]);

interface GuessCell {
  row: number;
  column: number;
  input: HTMLInputElement;
  value: string;
}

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
  const resetGame = requireElement("#reset-game", HTMLButtonElement);

  const [response] = await Promise.all([fetch(workbookUrl), init()]);
  if (!response.ok) throw new Error(`Workbook request failed (${response.status})`);

  const bytes = new Uint8Array(await response.arrayBuffer());
  let model = loadWorkbook(bytes);
  const sheet = model.selectedSheet();
  const renderer = new WorksheetRenderer(canvas);
  const dpr = window.devicePixelRatio;
  let workbookId = 1n;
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

  const cells: GuessCell[] = [];

  function focusCell(row: number, column: number): void {
    cells.find((cell) => cell.row === row && cell.column === column)?.input.focus();
  }

  function showResults(): void {
    const status = model.formattedCellValue(sheet, 11, firstColumn);
    if (result.textContent !== status) result.textContent = status;

    // R:V and W:AA contain the flags that the workbook uses to colour D4:H9.
    for (const { row, column, input, value } of cells) {
      if (!value) {
        input.removeAttribute("aria-description");
        continue;
      }
      const correct = model.formattedCellValue(sheet, row, column + 14) === "TRUE";
      const present = model.formattedCellValue(sheet, row, column + 19) === "TRUE";
      const description = correct ? "Right place" : present ? "Wrong place" : "Absent";
      input.setAttribute("aria-description", description);
    }
  }

  // Create edit controls only for D4:H9. Each handler writes its own cell.
  for (let row = firstRow; row <= lastRow; row += 1) {
    for (let column = firstColumn; column <= lastColumn; column += 1) {
      const { left, top, width, height } = getCellRect(renderer, row, column);
      const address = `${String.fromCharCode(64 + column)}${row}`;
      const input = document.createElement("input");
      input.type = "text";
      input.autocomplete = "off";
      input.autocapitalize = "characters";
      input.spellcheck = false;
      input.setAttribute("aria-label", address);
      input.style.left = percent(left - bodyLeft, bodyWidth);
      input.style.top = percent(top - bodyTop, bodyHeight);
      input.style.width = percent(width, bodyWidth);
      input.style.height = percent(height, bodyHeight);

      const cell: GuessCell = {
        row,
        column,
        input,
        value: model.formattedCellValue(sheet, row, column),
      };
      input.value = cell.value;
      cells.push(cell);
      guessCells.append(input);

      function commit(text: string): void {
        if (text !== "" && !letter.test(text)) {
          input.value = cell.value;
          input.select();
          return;
        }
        const value = text.toUpperCase();
        try {
          // A browser can report the same value at compositionend and input.
          if (value !== cell.value) {
            model.setUserInput(sheet, row, column, value);
            cell.value = value;
            revision += 1n;
          }
          input.value = value;
          renderer.renderView(model, workbookId, revision);
          showResults();
          load.hidden = true;
          if (value && document.activeElement === input) {
            if (column < lastColumn) focusCell(row, column + 1);
            else focusCell(row + 1, firstColumn);
          }
        } catch (error) {
          input.value = cell.value;
          reportError("The worksheet could not update. Try again.", error);
        }
      }

      input.addEventListener("focus", () => {
        input.select();
        try {
          renderer.goToCell(model, workbookId, revision, row, column);
        } catch (error) {
          reportError("The worksheet could not select this cell. Try again.", error);
        }
      });
      input.addEventListener("click", () => input.select());
      input.addEventListener("input", (event) => {
        if (event instanceof InputEvent && event.isComposing) return;
        commit(input.value);
      });
      input.addEventListener("compositionend", () => commit(input.value));
      input.addEventListener("paste", (event) => {
        event.preventDefault();
        const text = event.clipboardData?.getData("text/plain");
        if (text) commit(text);
      });
      input.addEventListener("drop", (event) => event.preventDefault());
      input.addEventListener("keydown", (event) => {
        if (event.isComposing || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) {
          return;
        }
        if (event.key === "Backspace" || event.key === "Delete") {
          event.preventDefault();
          if (cell.value) commit("");
          return;
        }
        const offset = arrowOffsets.get(event.key);
        if (offset === undefined) return;
        event.preventDefault();
        const [rowOffset, columnOffset] = offset;
        focusCell(row + rowOffset, column + columnOffset);
      });
    }
  }

  resetGame.addEventListener("click", () => {
    // Reload from the original bytes to reset the guesses and results together.
    try {
      const next = loadWorkbook(bytes);
      let nextGuesses: { cell: GuessCell; value: string }[];
      try {
        nextGuesses = cells.map((cell) => ({
          cell,
          value: next.formattedCellValue(sheet, cell.row, cell.column),
        }));
        renderer.renderView(next, workbookId + 1n, 0n);
      } catch (error) {
        next.free();
        throw error;
      }
      model.free();
      model = next;
      workbookId += 1n;
      revision = 0n;

      for (const { cell, value } of nextGuesses) {
        cell.value = value;
        cell.input.value = value;
      }
      showResults();
      load.hidden = true;
      focusCell(firstRow, firstColumn);
    } catch (error) {
      reportError("The worksheet could not reset. Try again.", error);
    }
  });

  showResults();
  worksheet.hidden = false;
  legend.hidden = false;
  load.hidden = true;
  resetGame.disabled = false;
}

openWorksheet().catch((error: unknown) => {
  reportError("The worksheet could not open. Reload the page to try again.", error);
});
