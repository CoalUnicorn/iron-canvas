export interface GuessCell {
  row: number;
  column: number;
  input: HTMLInputElement;
  value: string;
}

interface GuessControls {
  onSubmit(): void;
  onEdit(): void;
}

export function bindGuessRow(row: GuessCell[], controls: GuessControls): void {
  for (const [index, cell] of row.entries()) {
    const { input } = cell;
    function edit(text: string): void {
      if (input.readOnly || (text !== "" && !/^[A-Za-z]$/.test(text))) {
        input.value = cell.value;
        input.select();
        return;
      }
      cell.value = text.toUpperCase();
      input.value = cell.value;
      controls.onEdit();
      if (cell.value) row[index + 1]?.input.focus();
    }

    input.addEventListener("focus", () => input.select());
    input.addEventListener("click", () => input.select());
    input.addEventListener("input", (event) => {
      if (event instanceof InputEvent && event.isComposing) return;
      edit(input.value);
    });
    input.addEventListener("compositionend", () => edit(input.value));
    input.addEventListener("paste", (event) => {
      event.preventDefault();
      const text = event.clipboardData?.getData("text/plain");
      if (!text || input.readOnly) return;
      if (/^[A-Za-z]{5}$/.test(text)) {
        row.forEach((target, column) => {
          target.value = text[column]!.toUpperCase();
          target.input.value = target.value;
        });
        controls.onEdit();
        row.at(-1)?.input.focus();
      } else {
        edit(text);
      }
    });
    input.addEventListener("drop", (event) => event.preventDefault());
    input.addEventListener("keydown", (event) => {
      if (input.readOnly || event.isComposing || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) {
        return;
      }
      if (event.key === "Enter") {
        event.preventDefault();
        if (!event.repeat) controls.onSubmit();
      } else if (event.key === "Backspace" || event.key === "Delete") {
        event.preventDefault();
        if (cell.value) edit("");
        else if (event.key === "Backspace") row[index - 1]?.input.focus();
      } else if (event.key === "ArrowLeft" || event.key === "ArrowRight") {
        event.preventDefault();
        row[event.key === "ArrowLeft" ? index - 1 : index + 1]?.input.focus();
      }
    });
  }
}
