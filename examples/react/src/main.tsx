import { useEffect, useRef, useState } from "react";
import type { ChangeEvent } from "react";
import { createRoot } from "react-dom/client";
import init, { Model, WorksheetRenderer } from "iron-canvas-wasm";
import "./style.css";

const sampleName = "Example workbook";

interface WorkbookHost {
  model: Model;
  renderer: WorksheetRenderer;
  workbookId: bigint;
  revision: bigint;
}

function sampleWorkbook() {
  const model = new Model(sampleName, "en", "UTC", "en");
  try {
    const rows = [
      ["Quarter", "Revenue", "Status"],
      ["Q1", "128", "On track"],
      ["Q2", "146", "On track"],
      ["Q3", "139", "Review"],
      ["Q4", "171", "On track"],
    ];
    rows.forEach((row, r) => {
      row.forEach((value, c) => model.setUserInput(0, r + 1, c + 1, value));
    });
    model.newSheet();
    model.setUserInput(1, 1, 1, "Load an .xlsx workbook to view its sheets.");
    model.setSelectedSheet(0);
    return model;
  } catch (error) {
    model.free();
    throw error;
  }
}

function readWorkbook(model: Model) {
  const sheets: { index: number; name: string }[] = [];
  for (let index = 0; index < model.sheetCount(); index += 1) {
    if (model.sheetIsVisible(index)) sheets.push({ index, name: model.sheetName(index) });
  }
  return { sheets, selectedSheet: model.selectedSheet(), name: model.name() };
}

function drawWorkbook(host: WorkbookHost) {
  host.renderer.renderView(host.model, host.workbookId, host.revision);
}

function scrollWorkbook(host: WorkbookHost, canvas: HTMLCanvasElement, event: WheelEvent) {
  // Leave browser zoom available for the wheel and trackpad.
  if (event.ctrlKey || event.metaKey) return;
  event.preventDefault();

  const mode = event.deltaMode;
  const linePixels = 24;
  const xScale = mode === WheelEvent.DOM_DELTA_PAGE ? canvas.clientWidth :
    mode === WheelEvent.DOM_DELTA_LINE ? linePixels : 1;
  const yScale = mode === WheelEvent.DOM_DELTA_PAGE ? canvas.clientHeight : xScale;
  const dx = event.shiftKey ? event.deltaX || event.deltaY : event.deltaX;
  const dy = event.shiftKey ? 0 : event.deltaY;
  host.renderer.scrollBy(host.model, host.workbookId, host.revision, dx * xScale, dy * yScale);
}

function messageFromError(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function App() {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const fileInputRef = useRef<HTMLInputElement>(null);
  const hostRef = useRef<WorkbookHost | null>(null);
  const [loading, setLoading] = useState(false);
  const [workbookState, setWorkbookState] = useState<ReturnType<typeof readWorkbook> | null>(null);
  const [error, setError] = useState<string | null>(null);
  const ready = workbookState !== null;
  const { name: workbookName, selectedSheet, sheets } = workbookState ?? {
    name: sampleName,
    selectedSheet: 0,
    sheets: [],
  };

  const changeWorkbook = (host: WorkbookHost, change: () => void) => {
    try {
      change();
      setWorkbookState(readWorkbook(host.model));
      drawWorkbook(host);
      setError(null);
    } catch (workbookError) {
      setError(messageFromError(workbookError));
    }
  };

  useEffect(() => {
    let cancelled = false;
    let renderer: WorksheetRenderer | undefined;
    let cleanupCanvas: (() => void) | undefined;

    const start = async () => {
      try {
        await init();
        const canvas = canvasRef.current;
        if (cancelled || !canvas) return;

        renderer = new WorksheetRenderer(canvas);
        const host: WorkbookHost = {
          model: sampleWorkbook(),
          renderer,
          workbookId: 1n,
          revision: 0n,
        };
        hostRef.current = host;
        setWorkbookState(readWorkbook(host.model));

        const resizeCanvas = () => {
          if (cancelled) return;
          try {
            const { width, height } = canvas.getBoundingClientRect();
            host.renderer.resize(width, height, window.devicePixelRatio || 1);
            drawWorkbook(host);
          } catch (resizeError) {
            setError(messageFromError(resizeError));
          }
        };
        const onFontsLoaded = () => {
          if (cancelled) return;
          try {
            host.renderer.fontsChanged();
            drawWorkbook(host);
          } catch (fontError) {
            setError(messageFromError(fontError));
          }
        };
        let restorationFrame: number | undefined;
        const onContextRestored = () => {
          if (restorationFrame !== undefined) return;
          // A resize can register a new backend listener after this listener.
          // Wait until all restoration listeners have run before drawing.
          restorationFrame = requestAnimationFrame(() => {
            restorationFrame = undefined;
            if (cancelled) return;
            try {
              drawWorkbook(host);
            } catch (restoreError) {
              setError(messageFromError(restoreError));
            }
          });
        };
        const onWheel = (event: WheelEvent) => {
          try {
            scrollWorkbook(host, canvas, event);
            setError(null);
          } catch (scrollError) {
            setError(messageFromError(scrollError));
          }
        };
        const onKeyDown = (event: KeyboardEvent) => {
          // Tab moves focus between controls. F4 is a shortcut of this example.
          if (event.key === "Tab" || event.isComposing || event.getModifierState("AltGraph")) return;
          try {
            if (event.key === "F4" && !event.ctrlKey && !event.metaKey && !event.altKey && !event.shiftKey) {
              event.preventDefault();
              host.renderer.goToCell(host.model, host.workbookId, host.revision, 1, 1);
            } else if (host.renderer.keyDown(host.model, host.workbookId, host.revision, event)) {
              event.preventDefault();
            } else {
              return;
            }
            setError(null);
          } catch (keyError) {
            setError(messageFromError(keyError));
          }
        };

        const observer = new ResizeObserver(resizeCanvas);
        observer.observe(canvas);
        window.addEventListener("resize", resizeCanvas);
        document.fonts.addEventListener("loadingdone", onFontsLoaded);
        document.fonts.addEventListener("loadingerror", onFontsLoaded);
        canvas.addEventListener("contextrestored", onContextRestored);
        canvas.addEventListener("wheel", onWheel, { passive: false });
        canvas.addEventListener("keydown", onKeyDown);
        cleanupCanvas = () => {
          observer.disconnect();
          window.removeEventListener("resize", resizeCanvas);
          document.fonts.removeEventListener("loadingdone", onFontsLoaded);
          document.fonts.removeEventListener("loadingerror", onFontsLoaded);
          canvas.removeEventListener("contextrestored", onContextRestored);
          if (restorationFrame !== undefined) cancelAnimationFrame(restorationFrame);
          canvas.removeEventListener("wheel", onWheel);
          canvas.removeEventListener("keydown", onKeyDown);
        };
        resizeCanvas();
      } catch (initializationError) {
        setError(messageFromError(initializationError));
      }
    };

    void start();
    return () => {
      cancelled = true;
      cleanupCanvas?.();
      const host = hostRef.current;
      hostRef.current = null;
      host?.model.free();
      renderer?.free();
    };
  }, []);

  const openWorkbook = async (event: ChangeEvent<HTMLInputElement>) => {
    const input = event.currentTarget;
    const file = input.files?.[0];
    const host = hostRef.current;
    if (!file || !host) return;

    setError(null);
    setLoading(true);
    let imported: Model | undefined;
    try {
      const bytes = new Uint8Array(await file.arrayBuffer());
      if (hostRef.current !== host) return;

      imported = Model.fromXlsx(bytes, file.name, "en", "UTC", "en");
      const state = readWorkbook(imported);
      const firstVisible = state.sheets[0];
      if (!firstVisible) throw new Error("Workbook has no visible sheets.");
      imported.setSelectedSheet(firstVisible.index);

      const previous = host.model;
      host.model = imported;
      host.workbookId += 1n;
      host.revision = 0n;
      imported = undefined;
      previous.free();

      setWorkbookState({ ...state, selectedSheet: firstVisible.index });
      drawWorkbook(host);
    } catch (loadError) {
      if (hostRef.current === host) setError(messageFromError(loadError));
    } finally {
      imported?.free();
      if (hostRef.current === host) {
        setLoading(false);
        input.value = "";
      }
    }
  };

  const selectSheet = (index: number) => {
    const host = hostRef.current;
    if (!host) return;
    changeWorkbook(host, () => host.model.setSelectedSheet(index));
  };

  const addSheet = () => {
    const host = hostRef.current;
    if (!host) return;
    changeWorkbook(host, () => {
      host.model.newSheet();
      host.revision += 1n;
    });
  };

  return (
    <main className="app-shell">
      <header className="app-header">
        <div className="brand">
          <span className="brand-mark" aria-hidden="true">
            IC
          </span>
          <div>
            <h1>Iron Canvas</h1>
            <p>React grid example</p>
          </div>
        </div>
        <div className="header-actions">
          <span className="workbook-name" title={workbookName}>
            {workbookName}
          </span>
          <input
            ref={fileInputRef}
            className="file-input"
            type="file"
            accept=".xlsx,application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
            aria-label="Choose an Excel workbook"
            onChange={(event) => void openWorkbook(event)}
          />
          <button
            className="load-button"
            type="button"
            disabled={!ready || loading}
            onClick={() => fileInputRef.current?.click()}
          >
            {loading ? "Loading…" : "Load workbook"}
          </button>
        </div>
      </header>

      {error && (
        <div className="error-banner" role="alert">
          {error}
        </div>
      )}

      <section className="grid-region" aria-label="Worksheet grid">
        <canvas
          ref={canvasRef}
          tabIndex={0}
          aria-label={`${workbookName} worksheet`}
        />
      </section>

      <nav className="sheet-bar" aria-label="Workbook sheets">
        <button
          className="add-sheet"
          type="button"
          aria-label="Add sheet"
          title="Add sheet"
          disabled={!ready}
          onClick={addSheet}
        >
          +
        </button>
        <div className="sheet-tabs" role="tablist" aria-label="Worksheets">
          {sheets.map((sheet) => (
            <button
              key={sheet.index}
              className={`sheet-tab${sheet.index === selectedSheet ? " selected" : ""}`}
              type="button"
              role="tab"
              aria-selected={sheet.index === selectedSheet}
              onClick={() => selectSheet(sheet.index)}
            >
              {sheet.name}
            </button>
          ))}
        </div>
        <span className="sheet-count">
          {sheets.length} {sheets.length === 1 ? "sheet" : "sheets"}
        </span>
      </nav>
    </main>
  );
}

createRoot(document.getElementById("root")!).render(<App />);
