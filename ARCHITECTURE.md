> Implementation update, 2026-11-11: each request prepares and draws a complete
> frame from the current workbook. Caches, retained pixel planning, compiler
> reuse, stored axes, and resumable axis construction are removed. The
> committed frame owns query data without drawing commands. Overlay selection
> uses checked snapshots. See the
> [reset plan](docs/plans/2026-11-09-minimal-renderer-reset.md).

<!-- last-verified-against: minimal renderer reset (2026-11-11) -->
<!-- covers: iron-canvas/crates/ iron-canvas/Cargo.toml -->

# iron-canvas architecture

`iron-canvas` renders spreadsheets read only from `ironcalc_base::UserModel`.
The worksheet is lowered into an owned, backend-independent **resolved grid
scene** for each request. Every backend draws that complete scene, and the
session publishes pixels and query metadata together. There is no legacy
model-trait adapter, second renderer, or reuse path.

The crate keeps a strict split:

- **core** owns generic geometry, text layout, paint primitives, the scene
  contract, grid/pane geometry, and engine-independent scroll arithmetic. It has
  no IronCalc or browser types.
- **iron-canvas-ironcalc** owns worksheet compilation and spreadsheet semantics
  (styles, conditional formatting, borders, links, merges, auto-fit), plus bulk
  axis sizes over stored worksheet records.
- **iron-canvas-navigation** owns per-view scroll state, fractional input,
  reveal, and engine mirroring. It reads current dimensions for each operation.
  It does not depend on the render session.
- **iron-canvas** owns the render session: request, one complete-frame
  preparation and publication path, host queries, overlays, and selection
  algebra.
- **iron-canvas-export** owns SVG/PDF backends plus workbook loading, range
  selection, and export orchestration; it delegates worksheet compilation to
  `iron-canvas-ironcalc`.
- **rendering backends** own rasterization or document painting, not workbook
  semantics.

## Crates and dependency direction

```mermaid
flowchart TD
    Host["Host: RustyCalc playground / native app"] --> API["iron-canvas: CanvasSession"]
    Host --> Nav["iron-canvas-navigation: view state"]
    API --> IC["iron-canvas-ironcalc: worksheet compiler"]
    API --> Core["iron-canvas-core: geometry + scene"]
    Nav --> IC
    Nav --> Core
    Nav --> Engine["ironcalc_base"]
    IC --> Engine
    IC --> Core
    Export["iron-canvas-export: workbook / SVG / PDF"] --> IC
    Export --> Import["ironcalc: XLSX import"]
    Export --> Core
    Host --> C2D["iron-canvas-canvas2d"]
    Host --> Native["iron-canvas-native"]
    Host --> Export
    C2D --> Core
    Native --> Core
    Export --> Core
```

| Crate | Owns | Must not own |
| --- | --- | --- |
| `iron-canvas-core` | Coordinates, bounds, canvas metrics, axis sampling, pane geometry and fragments, hit/resize geometry, text layout, resolved paint primitives and scene execution, grid theme defaults | `UserModel`, CF enums, workbook themes, formula references, browser or Cairo calls |
| `iron-canvas-ironcalc` | Direct immutable IronCalc reads, worksheet preparation, style/CF/border/text lowering, merge and link semantics, the CF glyph catalogue, auto-fit measurement, bulk row and column sizes | Workbook writes, backends, host event loop |
| `iron-canvas-navigation` | Accepted scroll position per view, fractional pixel input, pane end clamps, inline reveal, merge expansion, engine origin mirroring, current dimension reads | Rendering, DOM or window input, backend drawing |
| `iron-canvas` | `CanvasSession` request and complete-frame publication, committed-frame queries and host intents, spreadsheet overlay composition, selection algebra | Formula evaluation, duplicate engine getters, backend drawing |
| `iron-canvas-canvas2d` | Browser `<canvas>` surfaces, the Canvas2D painter, current text measurement, the CSS-var theme bridge, the scene backend | IronCalc, workbook scheduling |
| `iron-canvas-native` | Cairo/Pango metrics and raster primitives, staged image surfaces | Window ownership, workbook access |
| `iron-canvas-export` | SVG and PDF painters and their scene backends, font resources, document assembly, XLSX loading, sheet/range selection, export orchestration | A separate worksheet renderer or CF resolver |

Arrows mean compile-time dependencies. Dev-only edges from tests and examples are
not drawn. `iron-canvas` is generic over the backend contract and does not depend
on any concrete backend crate. No crate depends on `iron-canvas` except the host.

## Core: generic grid and drawing

### Geometry

- `geometry::{CanvasSize, CanvasMetrics, CanvasMetricError}` — logical size and
  validated size/DPR pair. `CanvasMetrics` is the only checked constructor.
- `geometry::pixel_rect::PixelRect`, `geometry::prim::{Point, Line, Span, Axis,
  Side, RectCorner}` — pixel- and axis-space primitives.
- `geometry::path` — painter path commands.
- `geometry::constants` — generic drawing constants shared by backends
  (`STANDARD_BORDER_WIDTH`, `DASHED_RECT_PATTERN`). Spreadsheet bounds and row
  or column defaults live in the compiler or the host, not here.

### Scene geometry

`scene_geometry` is model-independent:

- `CellCoord`, `GridRange` — 1-based cell coordinates and ranges.
- `sample_axis` / `sample_bands` / `AxisBand` — bounded axis sampling. Frozen
  bands are sampled first, then the scrolling band, both clamped to the
  viewport; `AxisBand::frozen` marks which is which. The `offset` argument
  shifts only the scrolling band. Frozen bands ignore it. A slot can start
  before zero when the offset is positive. A resize boundary must lie in the
  same visible band clip as the pointer.
- `GridGeometry` — the committed grid: `bounds`, `origin` (header offset),
  row/column bands, and the frozen×scroll `panes`. It answers:
  - `hit_test(point) -> GridHit` (`Cell`/`RowHeader`/`ColumnHeader`/`Corner`),
  - `fragments(range) -> Vec<RangeFragment>` (per-pane clipped rectangles with
    true-edge flags),
  - `cell_rect(row, col)`, `scroll_pane_rect()`, `autofill_handle(range)`,
    `resize_target(point, tolerance) -> GridResize`.

### Scroll arithmetic and navigation input

`scroll` is model-independent. The compiler and the navigation crate share it:

- `ScrollPosition { first_cell, offset_x, offset_y }` — a cell origin and the
  pixels removed from the start of that cell. A positive offset removes pixels.
  Positive input moves content left and up.
- `ScrollAxisWindow::after_frozen(frozen, last)` — the legal scrolling indices.
  An empty window means a frozen band covers the axis.
- `AxisExtents` — `extent`, `extent_before`, `total_extent`, and `locate`.
  Prefix sums use `i64`.
- `RunAxis::from_runs(default_extent, last_index, runs)` — contiguous rounded
  extents. It validates order, bounds, signs, and overflow, fills gaps with the
  default extent, and joins adjacent equal runs. Hidden cells have zero extent.
- `normalize_axis`, `move_axis`, `clamp_axis_end`, `normalize_position`,
  `move_position`, `scrolling_extent` — clamping, movement, and pane end limits.
  A zero pane keeps the position. A pane end clamp limits the escape distance to
  `max(0, content - pane)`.
- `navigation` — `NavigationIntent`, `NavigationKey`, `NavigationModifiers`,
  `BindingProfile`, and `classify_navigation`. `Extended` returns no intent
  until its engine gate passes.

The navigation state owner is `NavigationController` in
`iron-canvas-navigation`. It stores one accepted position, a signed fractional
remainder, and a view generation per view identity. It resolves the stable
sheet ID to the current index, reads row and column records for the current
sheet, converts them to rounded runs, and drops them before the operation
returns. It applies `Scroll`, `Navigate`, and `Reveal` commands in input order,
reveals inline, and mirrors the primary view origin through a short mutable
model borrow. It never draws.
`Reveal` rejects a target outside the sheet, a reversed range, or a focus
outside the range. A command for another selected sheet is rejected before an
engine write. A background view keeps its own origin.
A view generation starts at 0. A first `attach` that normalizes the origin
reports generation 1. An aligned attach stays at 0.

### Paint contract

- `painter::{Painter, TextMetrics}`, plus `StrokeStyle`, `TextAlign`,
  `TextBaseline`, `LineCap`, `LineJoin`. Backends implement both traits; nothing
  above them draws.
- `scene::{GridScene, SceneBuilder, Primitive, RenderBackend, FrameScene,
  FrameChange}`. A `GridScene` is a clip plus ordered passes of `Primitive`
  values (fills, gradients, paths, circles, lines, text, explicit clips).
  `FrameScene` holds the grid layer and the overlay layer of one frame.
  `SceneBuilder` owns the command buffer and stores shared immutable color and
  font strings; `GridScene::paint` executes the scene.
- `shape::place` — generic placement and polygon emission used by the CF
  compiler (arrows, stars, glyph geometry).
- `text_layout` — generic wrapping and placement: `layout_text_into`,
  `layout_text_lines_into`, `TextLayoutOptions`, `TextLine`,
  `TextVerticalAlign`, `CELL_PADDING`, `LINE_HEIGHT_FACTOR`, `TEXT_V_INSET_PX`.
  Wrapping preserves spaces and uses Unicode line breaks. Long tokens break
  between grapheme clusters. Nonbreaking glue and protected punctuation stay
  together. The backend measures complete candidate runs.
  `TextLineMetrics` resolves optional `painter::FontMetrics` or the size fallback.
  Placement and auto-fit use the same font box, line gap, and vertical padding.
  Cell paint uses an alphabetic baseline with valid font metrics.
  Text centers use fractional coordinates for odd rectangle dimensions.
- `theme::{CanvasTheme, ThemeVariables, FORMULA_REF_COLORS, FORMULA_REF_TINTS}`
  — grid paint defaults. The host derives `CanvasTheme` from CSS variables.

### RenderBackend

Every backend implements `scene::RenderBackend`:

```rust,ignore
type StagedFrame;
type Error;
fn metrics(&self) -> &dyn TextMetrics;
fn stage_frame(&mut self, scene: &GridScene) -> Result<Self::StagedFrame, Self::Error>;
fn stage_layers(&mut self, frame: &FrameScene<'_>, change: FrameChange)
    -> Result<Self::StagedFrame, Self::Error>;
fn commit_frame(&mut self, staged: Self::StagedFrame) -> Result<(), Self::Error>;
```

`stage_frame` draws a complete scene into separate output. The session stages
each frame as a grid layer plus an overlay layer through `stage_layers`.
`FrameChange::OverlayOnly` tells a backend to keep its retained grid pixels and
draw only the overlay layer. The default implementation redraws the combined
scene. `commit_frame` publishes that output; a failed stage or commit must
leave the previous frame intact.

## IronCalc compiler

`WorksheetCompiler::prepare(context, viewport, metrics)` returns an owned
`PreparedWorksheet`. `WorksheetContext { workbook, sheet, theme }` borrows the
workbook and theme. `Attempt` holds these borrows only during compilation.
It also owns the viewport, the row-header width, and the axis-extent cache.
The result retains no workbook or theme borrow:

```rust,ignore
pub struct PreparedWorksheet {
    pub scene: GridScene,
    pub data: WorksheetQueryData,
    pub extended_style_reads: usize,
}
pub struct WorksheetQueryData {
    pub geometry: GridGeometry,
    pub frozen: FrozenAxes,
    pub merges: Vec<MergedCell>,
    pub links: Vec<CellLinkView>,
}
```

`WorksheetQueryData::cells()` derives placements from the committed geometry
without allocating a placement list. `cell_count()` counts visible placements.

Merges and links cover this viewport. The compiler reads both after geometry.
It validates every merge, then keeps the merges that intersect the visible
panes. It keeps links on visible cells, on spill sources inside the 64-column
search span, and on retained merge anchors. Offscreen metadata is not kept.

- `WorksheetViewport { scroll: ScrollPosition, width, height }` selects the
  visible window. `WorksheetViewport::aligned(first_cell, width, height)` sets
  zero offsets. The compiler validates the origin and offset against live
  dimensions and rejects a stale position.
- `prepare` is the only preparation method. It reads current dimensions and
  cells for every call. A cell block answers the visible cells directly. One
  owned record table holds only cells outside the blocks. One text line buffer
  serves the operation. No record or dimension survives preparation.
- One `get_cells_block` request covers each consecutive run of visible rows and
  columns in a pane. The block supplies the resolved style and the non-empty
  display text. A block plan over the budget keeps direct reads. A fetch or
  validation failure fails the preparation.
- Reads cover the visible panes. Additional reads cover merges and text
  overflow. A stored cell determines occupancy even when its displayed text is
  empty. An empty-result formula can still block neighboring text.
  The text-overflow search has a 64-column limit per direction.
  Offscreen sources do not add hit-test cells.
- Complete viewport preparation plans text spill before painting each row.
  Eligible unwrapped text keeps its source anchor and uses a wider clip.
  Occupied cells, merges, hidden columns, pane boundaries, and conditional-formatting
  graphics stop spill. Fills and explicit borders permit spill from and through
  their cells. They paint before text, including borders shared with adjacent rows.
  Crossed vertical grid lines are omitted. Horizontal and explicit borders stay.
- The fill policy emits one `RectFill` for each painted cell background.
  It keeps exact cell boundaries at fractional display scales and preserves
  grid-line suppression under fills. Merged cells paint after their contents.
- Pass order is fixed: background, CF graphics, grid borders, explicit borders,
  text, then merge composition. `CellReadOperation` and `WorksheetCompileError`
  report structured preparation failures (sheet, cell, operation, engine
  message).
- `autofit::{fit_width, fit_height, FIT_PADDING, FIT_SCAN_CAP, AutoFitError}`
  measure the widest formatted value / tallest wrapped block over an explicit
  used-range span with the backend's `TextMetrics`, using the same font-CSS
  rule as the text pass so measured equals painted. The span is capped at
  20,000 cells; an empty span is `Ok(None)`, a failed read is `Err`.
  Column fitting measures each explicit line and includes CF icon space.
  Row fitting uses the full column span of a merged anchor.
  `AutoFitError::RowExtent` and `MergedCells` report the added read failures.

## Rendering session

`CanvasSession<B: RenderBackend>` is the single publication boundary.

### Frame lifecycle (`render`)

1. **Request** carries sheet, `RevisionToken { workbook_id, revision }`,
   viewport, `CanvasTheme`, and `OverlayState`. `workbook_id` changes on
   workbook replacement even if the revision restarts at zero. The token is
   part of the grid key. A change to either field prepares the worksheet again.
   Keep the token unchanged for a change that affects only overlay paint.
2. **Grid key** — sheet, token, viewport, and `CanvasTheme::grid_key()`. A
   matching key reuses the retained grid layer. Otherwise
   `WorksheetCompiler::prepare` reads the current model and returns the
   candidate worksheet. The session measures the fixed row-header label once
   per text backend. It keeps that width until `invalidate_grid`, and stores
   it only after a successful commit.
3. **Overlay key** — `OverlayState` and `CanvasTheme::overlay_key()`. A matching
   overlay key with a matching grid key stages nothing.
4. **Compose overlay** — `OverlayState::compose` builds a transparent scene
   over the grid clip. It never repeats grid commands.
5. **Capture identity** — read the stable sheet ID from the live workbook
   before staging. A later sheet reorder cannot redirect queries for this frame.
6. **Stage** — `stage_layers` draws the changed layers. An overlay-only change
   keeps the backend's retained grid pixels.
7. **Commit** — `commit_frame` publishes the staged output. Only then does the
   session publish the candidate query data and advance the frame sequence.
8. `RenderOutcome { sequence, sheet, revision, cell_count,
   extended_style_reads, grid_reused }` reports the frame.

The session keeps the backend, the last successfully published
`CommittedFrame`, the next sequence, and the retained grid scene with its query
data. `committed_frame`, `backend`, and `backend_mut` expose the published
state and backend. `invalidate_grid` drops the retained grid layer after a font
or display-scale change. The committed frame and its queries stay available.

`RenderError` is `#[non_exhaustive]`. It reports preparation, backend, sequence,
and `InvalidOverlay` failures. A failed preparation, stage, or commit leaves the
published pixels, query data, and sequence unchanged.

### Axis sizes

`axis_sizes` reads stored worksheet records into run-compressed sizes:

- `get_row_sizes` and `get_column_sizes` return `AxisSizes { default_size,
  runs: Vec<SizeRun> }` in unrounded logical pixels. A hidden dimension returns
  zero. The first matching record wins.
- The engine rules are kept here and checked against the pinned revision:
  default row 25, default column 90, row factor 1.5625, column factor 9.0.
  A visible stored column uses its width only with `custom_width`.
- Construction reads all stored records in one operation. An ordered boundary
  sweep resolves first-record precedence, default-size masks, hidden
  dimensions, custom widths, unit conversion, and rounding. Record and output
  counts are bounded by `CONSTRUCTION_LIMIT`. Sizes are validated, and prefix
  sums are checked.
- `WorksheetAxes { rows: RunAxis, cols: RunAxis }` holds rounded axes for one
  operation. It has no scope, revision, or cache validity rule.
  `from_model` reads both axes from the current model. `from_sizes` converts
  and validates existing size records.
- One core `Axis` enum serves both crates. `AxisRun` is a core re-export.

Navigation reads current row and column records inside each operation and
drops the runs before returning. The record-count limit does not bound elapsed
time. A large record list can delay an input operation.

### Queries and host intents

Committed-frame queries read only published data:

`hit_test`, `display_cell_at`, `visible_fragments`, `link_at`,
`pointer_intent(Point, PointerAction) -> HostIntent`,
`resize_intent(Point, pixels) -> HostIntent`, `resize_target`,
`cell_rect`, `scroll_pane_rect`, `scroll_origin`, `scroll_to_show(&UserModel,
row, col)`, `autofill_handle`/`autofill_handle_rect`, `fit_column_width`,
`fit_row_height`, `committed_viewport`, `committed_frame`.

`HostIntent` (`Select`, `ActivateLink`, `ResizeRow`, `ResizeColumn`) is a
request; only the host applies writes.
`resize_intent` expects an exact header divider. A drag with a hit tolerance
retains the target returned by `resize_target`.
Sampled bands retain hidden indices at their visible boundary, including when
visible cells exactly fill the viewport. This preserves selection edges and
the autofill corner without giving hidden cells a hit rectangle.

## Overlays

`OverlayState` carries host decoration that is composed onto the candidate
scene and therefore shares the frame's commit:

```rust,ignore
pub struct OverlayState {
    pub selection_snapshot: Option<SelectionSnapshot>,
    pub clipboard: Option<GridRange>,
    pub formula_references: Vec<FormulaOverlay>, // { sheet, range, color_index }
}
```

A selection snapshot supplies selection and active-cell paint input.
The session rejects a snapshot for another workbook or sheet.
`SelectionSnapshot` carries workbook, sheet, revision, areas, the active area,
the active cell, and the mode. `propose_selection` applies replace, add, extend,
subtract, activate, and mode operations. The algebra enforces area, piece, ID,
and revision limits. The session re-exports it.

Selection fill and outline are edge-aware per fragment. The fill omits the
active cell's logical range, including a merged block, so the grid layer
supplies that content. Header highlights follow the selection kind and stay in
their strips. Overlay commands use the grid clip and never repeat grid
commands. An empty `OverlayState` gives a content-only export.

## Backends

### Canvas2D (`iron-canvas-canvas2d`)

`Canvas2dSceneBackend` creates a separate staging canvas for each render
attempt. `CanvasPainter` draws primitives and measures text with the current
canvas context. `theme_from_element` reads the CSS-var palette into a
`CanvasTheme`. Size and scale stay fixed per instance. The backend keeps the
grid canvas of the last committed frame. An overlay-only update draws the
overlay canvas and composites it over the grid canvas, so grid commands and
grid rasterization do not repeat. `commit_frame` restores the target's `copy`
composite mode and copies the one composite image. Transparent staged pixels
replace the old pixels.

### Native (`iron-canvas-native`)

`NativeSceneBackend` rasterizes with Cairo/Pango into staged image surfaces;
the host owns the window and presentation. Native builds need Cairo and Pango
headers plus `pkg-config` (for example `libcairo2-dev`, `libpango1.0-dev`).
The crate is empty on `wasm32`. Each render rasterizes the changed layers and
composites the overlay surface over the retained grid surface into one image.
An overlay-only update does not rasterize grid commands. Text measurement uses
the current Pango context.

### SVG and PDF (`iron-canvas-export`)

`SvgSceneBackend` and `PdfSceneBackend` render complete documents from the
same scene (`svg::SvgPainter`, `pdf::PdfPainter`, `pdf::PdfDocument`).
`common/` holds shared color, escaping, and metrics helpers. PDF keeps the
font and opaque-color limits; the scene backends do not read the workbook.
SVG emits bold/italic attributes and preserves text whitespace with
`xml:space="preserve"`. SVG paths establish an arc's start point before `A`.
PDF uses the regular, bold, oblique, or bold-oblique Helvetica face with
WinAnsi encoding. Unsupported characters become `?`.
`HelveticaFace` selects the font resource and the matching AFM advance table.
Measurement and placement use the WinAnsi bytes emitted by the serializer,
including the `?` replacement. Oblique advances share the regular table;
bold-oblique advances share the bold table. The source notice is
`crates/iron-canvas-export/assets/HELVETICA-NOTICE.txt`.
PDF metrics do not add kerning or glyph overhang bounds. SVG embeds Inter Regular and uses
regular-face advances; it does not embed separate bold or italic fonts.
`workbook::export_xlsx` loads and evaluates the workbook, resolves the sheet and cell range,
uses `WorksheetCompiler` to prepare a scene, then writes it through the
selected scene backend.
This API exports evaluated formulas. It does not preserve cached XLSX results.

## Host integration

The RustyCalc playground (`../RustyCalc-canvas-next`) is an external reference
host. It owns the model and one `NavigationController` per view. Grid input goes
through `attach`, `command`, `sync`, and `resize`. The accepted
`ScrollPosition` becomes the `WorksheetViewport` scroll value of the next
`RenderRequest`. The controller reads current dimensions during each operation;
the host supplies no axes. Pointer, hover, resize, auto-fit, and link activation
read the committed frame through the session's query surface. The host applies
`HostIntent` values.

The GTK viewer and React example live in this workspace and use the same
session and controller surface. The React adapter uses
`CanvasSession<Canvas2dSceneBackend>` directly. The generic Wasm binding accepts
a complete scene and uses the same staging and publication contract.
External hosts that used removed reuse or axes methods need their own migration.

## History

The migration is recorded milestone by milestone; each review states its
validation and limits.

- M0 baseline — `docs/m0-baseline.md` is absent from this checkout.
- M1 scene path — [review](docs/reviews/2026-10-04-m1-grid-core.md).
- M2 worksheet composition — [review](docs/reviews/2026-10-05-m2-worksheet-composition.md).
- M3 measured reuse — [review and measurements](docs/reviews/2026-10-05-m3-measured-optimizations.md).
- M4 replace the playground integration and delete the old path —
  [migration map](docs/reviews/2026-10-05-m4-migration-map.md). M4 deleted the
  legacy `CanvasModel`/`Orchestrator` renderer, the `iron-canvas-web` wasm
  facade, the IronCalc adapter/converters, the one-shot export path, and the
  `iron-canvas-recorder` crate; core builds with no features and exposes no
  legacy symbols.
- Minimal renderer reset — [plan](docs/plans/2026-11-09-minimal-renderer-reset.md).
  The reset replaced cached and retained paths with one complete-frame render
  path. It removed session caches, retained pixel planning, compiler reuse,
  stored text and painter caches, stored axes, and resumable axis construction.
  The committed frame keeps query data only.

## Source map

| Path | Contents |
| --- | --- |
| `iron-canvas-core/src/geometry/` | `extent` (size/metrics), `pixel_rect`, `prim`, `path`, `constants` |
| `iron-canvas-core/src/scene_geometry.rs`, `scene_geometry/` | axis sampling, `GridGeometry`, hits, fragments, pane math |
| `iron-canvas-core/src/scroll.rs` | `ScrollPosition`, `AxisExtents`, `RunAxis`, movement and clamping |
| `iron-canvas-core/src/navigation.rs` | key classification and `NavigationIntent` |
| `iron-canvas-core/src/scene.rs`, `scene/` | `GridScene`, `SceneBuilder`, `Primitive`, `RenderBackend` |
| `iron-canvas-core/src/painter/`, `text_layout.rs`, `theme.rs`, `shape/` | paint contract, wrapping, palette, shape placement |
| `iron-canvas-ironcalc/src/compiler.rs`, `compiler/` | worksheet preparation, style/CF/border/text/merge lowering, glyph catalogue |
| `iron-canvas-ironcalc/src/axis_sizes.rs` | bulk row and column sizes, engine dimension rules, `WorksheetAxes` |
| `iron-canvas-ironcalc/src/autofit.rs` | auto-fit measurement |
| `iron-canvas-navigation/src/lib.rs` | view identity, commands, outcomes, errors, engine adapter |
| `iron-canvas-navigation/src/scroll.rs` | per-view state, fractional input, reveal, current axes, engine mirroring |
| `iron-canvas/src/lib.rs` | Public crate exports |
| `iron-canvas/src/session.rs` | `CanvasSession`, retained grid, and frame publication |
| `iron-canvas/src/session/frame.rs` | Render requests, candidates, committed frames, outcomes, and errors |
| `iron-canvas/src/interaction.rs` | committed queries and `HostIntent` |
| `iron-canvas/src/overlays.rs` | `OverlayState` composition |
| `iron-canvas/src/selection.rs` | selection snapshot algebra and limits |
| `iron-canvas/examples/` | host tools: `linux_xlsx_viewer_gtk4` (GTK4), `scroll_perf` benchmark, and the `export_workbook` Clap CLI |
| `bindings/wasm/` | `wasm-bindgen` adapter used by browser hosts |
| `examples/react/` | React + WebAssembly browser host |
| `iron-canvas-canvas2d/src/` | `CanvasPainter`, `Canvas2dSceneBackend`, text measurement, theme bridge |
| `iron-canvas-native/src/` | Cairo/Pango painter and `NativeSceneBackend` |
| `iron-canvas-export/src/{svg,pdf,common}/` | painters, scene backends, document assembly |
| `iron-canvas-export/src/workbook.rs` | workbook-to-file export API (`export_xlsx`) |

## Tests

Tests run as crate-private `#[cfg(test)]` modules.
Shared fixtures live in `src/test_utils.rs`: deterministic text metrics,
viewport construction, range and link builders, and preparation helpers.
Suites live under `src/test/`. Tests that need private compiler state stay
beside that module in `src/compiler/cells_tests.rs` and
`src/compiler/cells_fill_tests.rs`.
Workbook fixtures stay in `tests/fixtures/`.
The crate has no separate integration-test targets.

## Verification

- `cargo test --workspace --all-targets --all-features --locked` — unit and
  integration tests.
- `cargo test --workspace --doc --all-features --locked` — documentation tests.
- `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`.
- `cargo fmt --all -- --check`.
- `cargo check --workspace --target wasm32-unknown-unknown --locked`.
- `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --all-features --no-deps --locked`.
- Browser pixel proofs: `cf_fixture_canvas2d` and `painter_state_canvas2d` need a
  `wasm-bindgen-test-runner` whose schema matches the workspace's pinned
  `wasm-bindgen` version, and ChromeDriver.
