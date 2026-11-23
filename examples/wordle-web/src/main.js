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
const arrowOffsets = {
  ArrowLeft: [0, -1],
  ArrowRight: [0, 1],
  ArrowUp: [-1, 0],
  ArrowDown: [1, 0],
};

const worksheet = document.querySelector("#worksheet");
const canvas = worksheet.querySelector("canvas");
const guessCells = document.querySelector("#guess-cells");
const load = document.querySelector("#load");
const result = document.querySelector("#result");
const resetGame = document.querySelector("#reset-game");
const percent = (value, total) => `${100 * value / total}%`;

function loadWorkbook(bytes) {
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

async function openWorksheet() {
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
  const [firstLeft, firstTop] = renderer.cellRect(2, 2);
  const [lastLeft, lastTop, lastWidth, lastHeight] = renderer.cellRect(15, 11);
  const canvasWidth = lastLeft + lastWidth;
  const canvasHeight = lastTop + lastHeight;
  // The header divider extends one pixel into the first cell.
  const bodyLeft = firstLeft + 1;
  const bodyTop = firstTop + 1;
  const bodyWidth = canvasWidth - bodyLeft;
  const bodyHeight = canvasHeight - bodyTop;
  renderer.resize(canvasWidth, canvasHeight, dpr);
  renderer.renderView(model, workbookId, revision);
  worksheet.style.aspectRatio = `${bodyWidth} / ${bodyHeight}`;
  canvas.style.left = percent(-bodyLeft, bodyWidth);
  canvas.style.top = percent(-bodyTop, bodyHeight);
  canvas.style.width = percent(canvasWidth, bodyWidth);
  canvas.style.height = percent(canvasHeight, bodyHeight);

  const cells = [];
  const focusCell = (row, column) => {
    cells[row - firstRow]?.[column - firstColumn]?.input.focus();
  };

  function showResults() {
    const status = model.formattedCellValue(sheet, 11, firstColumn);
    if (result.textContent !== status) result.textContent = status;

    // R:V and W:AA contain the flags that the workbook uses to colour D4:H9.
    for (let row = firstRow; row <= lastRow; row += 1) {
      for (let column = firstColumn; column <= lastColumn; column += 1) {
        const { input, value } = cells[row - firstRow][column - firstColumn];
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
  }

  // All edits go through this check, including input from a mobile keyboard.
  function writeGuess(row, column, text) {
    if (row < firstRow || row > lastRow || column < firstColumn || column > lastColumn) {
      return null;
    }
    if (text !== "" && !letter.test(text)) return null;
    const value = text.toUpperCase();
    model.setUserInput(sheet, row, column, value);
    revision += 1n;
    return value;
  }

  for (let row = firstRow; row <= lastRow; row += 1) {
    const rowCells = [];
    cells.push(rowCells);
    for (let column = firstColumn; column <= lastColumn; column += 1) {
      const [left, top, cellWidth, cellHeight] = renderer.cellRect(row, column);
      const address = `${String.fromCharCode(64 + column)}${row}`;
      const input = document.createElement("input");
      input.type = "text";
      input.autocomplete = "off";
      input.autocapitalize = "characters";
      input.spellcheck = false;
      input.setAttribute("aria-label", address);
      input.style.left = percent(left - bodyLeft, bodyWidth);
      input.style.top = percent(top - bodyTop, bodyHeight);
      input.style.width = percent(cellWidth, bodyWidth);
      input.style.height = percent(cellHeight, bodyHeight);
      guessCells.append(input);

      const cell = { input, value: model.formattedCellValue(sheet, row, column) };
      input.value = cell.value;
      rowCells.push(cell);

      function commit(text) {
        try {
          const value = writeGuess(row, column, text);
          if (value === null) {
            input.value = cell.value;
            input.select();
            return;
          }
          cell.value = value;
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
          load.textContent = "The worksheet could not update. Try again.";
          load.hidden = false;
          console.error(error);
        }
      }

      input.addEventListener("focus", () => {
        renderer.goToCell(model, workbookId, revision, row, column);
        input.select();
      });
      input.addEventListener("click", () => input.select());
      input.addEventListener("input", (event) => {
        if (!event.isComposing) commit(input.value);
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
        const offset = arrowOffsets[event.key];
        if (!offset) return;
        event.preventDefault();
        focusCell(row + offset[0], column + offset[1]);
      });
    }
  }

  resetGame.addEventListener("click", () => {
    // Reload from the original bytes to reset the guesses and results together.
    try {
      const next = loadWorkbook(bytes);
      try {
        renderer.renderView(next, workbookId + 1n, 0n);
      } catch (error) {
        next.free();
        throw error;
      }
      model.free();
      model = next;
      workbookId += 1n;
      revision = 0n;

      for (let row = firstRow; row <= lastRow; row += 1) {
        for (let column = firstColumn; column <= lastColumn; column += 1) {
          const cell = cells[row - firstRow][column - firstColumn];
          cell.value = model.formattedCellValue(sheet, row, column);
          cell.input.value = cell.value;
        }
      }
      showResults();
      load.hidden = true;
      focusCell(firstRow, firstColumn);
    } catch (error) {
      load.textContent = "The worksheet could not reset. Try again.";
      load.hidden = false;
      console.error(error);
    }
  });

  showResults();
  worksheet.hidden = false;
  document.querySelector("#legend").hidden = false;
  load.hidden = true;
  resetGame.disabled = false;
}

openWorksheet().catch((error) => {
  load.textContent = "The worksheet could not open. Reload the page to try again.";
  console.error(error);
});
