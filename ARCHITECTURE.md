> Implementation update, 2026-11-10: the session prepares and draws a complete
> frame for every request. Session caches, retained pixel planning, compiler
> reuse, cached text layout, painter caches, and scene string interning are removed.
> Related sections below describe the previous implementation. Prepared axes
> and committed scene ownership remain for later steps. See the
> [reset plan](docs/plans/2026-11-09-minimal-renderer-reset.md),
> [session record](docs/plans/2026-11-10-minimal-renderer-step2.md),
> [compiler record](docs/plans/2026-11-10-minimal-renderer-step3.md), and
> [painter record](docs/plans/2026-11-10-minimal-renderer-step4.md).

<!-- last-verified-against: M4 completion (2026-10-06) -->
<!-- working-tree-verified: P2 cache sections, 2026-10-17 -->
<!-- working-tree-verified: P6 stage 0 text cache, 2026-10-17 -->
<!-- working-tree-verified: P6 stage 1 text spill, 2026-10-17 -->
<!-- working-tree-verified: P6 stage 2 Unicode wrap and font metrics, 2026-10-17 -->
<!-- working-tree-verified: continuous scrolling, prepared axes, block cache, selection, 2026-11-03 -->
<!-- covers: iron-canvas/crates/ iron-canvas/Cargo.toml -->

# iron-canvas architecture

`iron-canvas` renders spreadsheets read only from `ironcalc_base::UserModel`.
The worksheet is lowered once into an owned, backend-independent **resolved
grid scene**; every backend draws that scene, and the session publishes pixels
and query metadata together. There is no legacy model-trait adapter and no
second renderer: M4 deleted them.

The crate keeps a strict split:

- **core** owns generic geometry, text layout, paint primitives, the scene
  contract, grid/pane geometry, and engine-independent scroll arithmetic. It has
  no IronCalc or browser types.
- **iron-canvas-ironcalc** owns worksheet compilation and spreadsheet semantics
  (styles, conditional formatting, borders, links, merges, auto-fit), plus bulk
  axis sizes over stored worksheet records.
- **iron-canvas-navigation** owns per-view scroll state, fractional input,
  reveal, and engine mirroring. It does not depend on the render session.
- **iron-canvas** owns the render session: request, reuse, frame publication,
  host queries, overlays, selection algebra, and the shared worksheet cache.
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
| `iron-canvas-core` | Coordinates, bounds, canvas metrics, axis sampling, pane geometry and fragments, hit/resize geometry, text layout, resolved paint primitives and scene execution, retained-pixel fingerprints and damage bands, grid theme defaults | `UserModel`, CF enums, workbook themes, formula references, browser or Cairo calls |
| `iron-canvas-ironcalc` | Direct immutable IronCalc reads, worksheet preparation, style/CF/border/text lowering, merge and link semantics, the CF glyph catalogue, auto-fit measurement, bulk row and column sizes | Workbook writes, backends, host event loop |
| `iron-canvas-navigation` | Accepted scroll position per view, fractional pixel input, pane end clamps, inline reveal, merge expansion, engine origin mirroring | Rendering, DOM or window input, backend drawing |
| `iron-canvas` | Shared `WorksheetCache`, `CanvasSession` state and invalidation, request/frame planning, prepare/stage/commit coordination, committed-frame queries and host intents, spreadsheet overlay composition, selection algebra | Formula evaluation, duplicate engine getters, backend drawing |
| `iron-canvas-canvas2d` | Browser `<canvas>` surfaces, the Canvas2D painter, text metrics and memo, the CSS-var theme bridge, the scene backend | IronCalc, workbook scheduling |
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
remainder, and the newest axes revision per view. It applies `Scroll`,
`Navigate`, and `Reveal` commands in input order, reveals inline, and mirrors
the primary view origin through a short mutable model borrow. It never draws.
`Reveal` rejects a target outside the sheet, a reversed range, or a focus
outside the range. Scoped axes for another workbook or sheet, or an older
revision, are rejected. Unscoped axes stay available for tests and exports.
A view generation starts at 0. A first `attach` that normalizes the origin
reports generation 1. An aligned attach stays at 0.

### Paint contract

- `painter::{Painter, TextMetrics}`, plus `PaintColor`, `StrokeStyle`,
  `TextAlign`, `TextBaseline`, `LineCap`, `LineJoin`. Backends implement both
  traits; nothing above them draws.
- `scene::{GridScene, SceneBuilder, Primitive, RenderBackend}`. A `GridScene`
  is a clip plus ordered passes of `Primitive` values (fills, gradients, paths,
  circles, lines, text, explicit clips). `SceneBuilder` interns color/font
  strings and owns the buffer; `GridScene::paint` executes the scene.
- `scene::retained` — `RenderStrategy` (`Fresh`/`Reuse`/`Damage`/`Blit`),
  `SceneUpdate`, `SceneFingerprint` (32-logical-pixel damage bands), and
  `translated_overlap_matches` for verified scroll blits.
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
- `text_shaper::{TextShaper, TextLayoutCache, TextMetricsKey}` caches line text
  and widths before placement. The default limits are 500 entries and 1 MiB
  of entry data. The cache removes the least recently used entry first.
  Metric identity, font, source text, usable width, wrap, and fallback width
  determine validity. Placement and clipping apply after lookup.
  Font metrics apply after lookup. The shaper does not predict widths.
- `theme::{CanvasTheme, ThemeVariables, FORMULA_REF_COLORS, FORMULA_REF_TINTS}`
  — grid paint defaults. The host derives `CanvasTheme` from CSS variables.

### RenderBackend

Every backend implements `scene::RenderBackend`:

```rust,ignore
type StagedFrame;
type Error;
fn metrics(&self) -> &dyn TextMetrics;
fn stage_frame(&mut self, scene: &GridScene) -> Result<Self::StagedFrame, Self::Error>;
fn commit_frame(&mut self, staged: Self::StagedFrame) -> Result<(), Self::Error>;

// Optional retained hooks:
fn invalidate_metrics(&mut self) {}
fn retained_scale(&self) -> Option<f64> { None }
fn supports_partial_updates(&self) -> bool { false }
fn stage_update(&mut self, scene: &GridScene, update: &SceneUpdate)
    -> Result<Self::StagedFrame, Self::Error> { self.stage_frame(scene) }
```

`commit_frame` publishes; a failed stage or commit must leave the previous
frame intact.

## IronCalc compiler

`WorksheetCompiler::prepare(context, viewport, metrics)` returns an owned `PreparedWorksheet`.
`WorksheetContext { workbook, sheet, theme }` borrows the workbook and theme.
Each compiler entry point takes this context by value.
Copying the context copies its references and sheet index.
`Attempt` holds the context only during compilation.
The prepared result retains no workbook or theme borrow:

```rust,ignore
pub struct PreparedWorksheet {
    pub scene: GridScene,
    /// Leading scene passes that contain worksheet content.
    pub model_passes: usize,
    pub geometry: Option<Rc<GridGeometry>>,
    pub frozen: FrozenAxes,
    pub merges: Rc<[MergedCell]>,
    pub links: Rc<[CellLinkView]>,
    pub extended_style_reads: usize,
}
```

`PreparedWorksheet::cells()` iterates placements without allocating a slice.
Regular viewports derive placements from geometry. `prepare_cells` keeps an
explicit placement list. Later scene passes after `model_passes` are host
overlays, so retained planning can compare model paint only.

- `WorksheetViewport { scroll: ScrollPosition, width, height }` selects the
  visible window. `WorksheetViewport::aligned(first_cell, width, height)` sets
  zero offsets. The compiler validates the origin and offset against live
  dimensions and rejects a stale position.
- `prepare_reusing_geometry` resamples dimensions but reuses a previous
  `GridGeometry` when `bounds`, `origin`, and bands are equal, so a revision
  change need not rebuild equal geometry.
- `prepare_with_shaper` accepts a shaper with caller-owned text storage.
  `WorksheetReuse` supplies optional geometry, metadata, and prepared axes independently.
  `prepare` and `prepare_reusing_geometry` use a temporary text cache.
- Complete viewport preparation plans text spill before painting each row.
  Eligible unwrapped text keeps its source anchor and uses a wider clip.
  Occupied cells, merges, hidden columns, pane boundaries, and conditional-formatting
  graphics stop spill. Fills and explicit borders permit spill from and through
  their cells. They paint before text, including borders shared with adjacent rows.
  Each direction has a 64-column limit. Offscreen source
  searches use the same limit. Offscreen sources do not add hit-test cells.
  Crossed vertical grid lines are omitted. Horizontal and explicit borders stay.
  `prepare_cells` keeps cell clips because arbitrary placements do not establish
  adjacent worksheet geometry. See the text design, sections 13-14, for limits.
- Preparation caches cell records per attempt. After geometry, the compiler
  fetches bounded `CellsBlock` rectangles from consecutive pane samples.
  Hidden coordinate gaps and pane boundaries separate requests.
  The planner builds absolute 64-cell tiles when the alignment strips stay
  inside the attempt budget. It deduplicates and orders the tiles. A large or
  sparse pane keeps the exact visible plan.
  Tiles contain at most 64 by 64 cells. An attempt accepts at most 131,072
  block cells and 256 blocks. Remaining cells use individual reads.
  `CellRecords` owns validated blocks, compact covered-cell records, and
  individual records for offscreen cells and cells outside the block budget.
  `Attempt::load_visible` reads every visible cell once in pane order into a
  flat index. A cell uses a block slot or an index into the individual records.
  Paint, fill runs, and text spill use that slot. Offscreen spill sources and
  merge anchors keep the keyed path.
  Sorted row intervals find blocks. Dense text-slot indices find sparse text.
  Paint and spill code use a
  short-lived `CellView` that borrows style, cell type, and display text.
  The view keeps cell storage separate from mutable layout and paint caches.
  Stored cells determine occupancy even when display text is empty.
  Blocks do not enter the shared worksheet cache. `WorksheetBlockCache` can
  keep validated blocks across frames for one `BlockCacheIdentity`
  (workbook, revision) and the live stable sheet ID. It holds at most 131,072
  cells and 512 blocks. A new key clears it, and each frame retains only the
  blocks it used.
  The session owns one cache. `render_fresh` bypasses it.
  `extended_style_reads` counts block style entries plus individual style reads.
  At the pinned engine revision, each block style entry requires one internal
  `get_extended_cell_style` call. Ordinary covered cells use validated fill runs.
  Each `RectFillRun` stores one color and the sampled cell boundaries.
  Painting expands those boundaries into the original cell rectangles.
  This preserves fractional-scale pixels while reducing stored scene commands.
  Retained fingerprints expand the same rectangles, so grouping does not change
  damage or blit decisions. Uncovered cells and merged cells keep individual fills.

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
   workbook replacement even if the revision restarts at zero. Advance
   `revision` after cell, style, merge, link, dimension, or sheet-order changes.
   A missing advance can reuse stale content.
2. **Reuse** — content is reused without engine reads when the sheet,
   `workbook_id`, theme, revision, and viewport match. Overlay-only changes
   reuse prepared content and recompose overlays; a revision change recompiles
   all visible content (CF can depend on offscreen cells).
3. **Prepare** — `WorksheetCompiler` produces the candidate worksheet.
4. **Compose overlays** onto the candidate (`OverlayState`).
5. **Plan the update** — an unchanged frame behind a retained scale is `Reuse`.
   With a partial-update backend, changed 32-pixel bands are `Damage`, and a
   verified vertical scroll with integral device-pixel movement and identical
   translated paint is `Blit`. All other combinations use `Fresh`. Merges force
   `Fresh`.
6. **Stage** on the backend (`stage_update`), then **commit**. Only then are
   pixels, query geometry, base content, and fingerprints published together.
   Any preparation/stage/commit error keeps the previous frame and cache truth.
7. `RenderOutcome { sequence, sheet, revision, cell_count,
   extended_style_reads, content_cached, metadata_reused, reused_geometry,
   strategy }` reports the frame.

`render_fresh` bypasses content, text layout, block reuse, and pixel reuse for
reference comparisons. It repeats engine block reads.
`CanvasSession::invalidate` (and `backend_mut`) clears backend metric caches
and the session's text cache. It forces the next successful render to prepare.
This also bypasses shared
cache hits. A failed attempt keeps the invalidation pending. Call it after
fonts change. It keeps block data and prepared axes.
`invalidate_content` clears block data, prepared axes, and committed reuse after
a workbook write without a revision advance. Prefer advancing the request
revision: that also invalidates shared cache entries. A session cannot clear a
shared `WorksheetCache`. Target size and scale are fixed per backend instance.

The session owns one `WorksheetBlockCache`. A normal render passes it to
`prepare_with_cache`. A new `BlockCacheIdentity` clears it. Invalidation keeps
block data because font and metric changes do not change engine cells. The host
advances the content revision after a cell or dimension change.

The session also holds optional prepared axes. `set_axes` replaces them. The
compiler checks their workbook, stable sheet ID, and revision on each attempt.
`render_fresh` ignores them. A stale set fails preparation instead of using old
extents.

`RenderError` is `#[non_exhaustive]`. It reports preparation, backend, sequence,
and `InvalidOverlay` failures. A failed attempt leaves the committed frame and
cache truth unchanged.

Each session retains measured lines across preparations with equal metrics.
An explicit metric key change clears those lines. A switch between local
metrics (`render`) and keyed metrics (`render_cached`) also clears them.
The session tracks this scope for each attempt, including failed attempts.
Measured lines contain no workbook state. A failed attempt can retain them
without publishing worksheet content or pixels.
Headers and auto-fit do not share this cache yet.

### Shared worksheet cache

`WorksheetCache::new(capacity)` holds one prepared viewport per workbook and
stable sheet ID. `render_cached(&mut cache, workbook, request, metrics_key)`
uses this content. Several sessions can borrow one cache in sequence. Each
session keeps its own surface and committed frame.

The key contains `workbook_id` and the live stable engine sheet ID. Revision,
viewport, canvas theme, and `TextMetricsKey` determine content validity. A revision or
viewport change can supply geometry to the compiler. The compiler resamples
and compares the axes before it accepts that geometry. A theme or metric key
change starts preparation without a geometry donor.

`TextMetricsKey::new(profile, generation)` identifies a metric environment.
Core owns this type. `iron-canvas` keeps its existing public export.
Equal keys promise equal measurements and font resolution. Use different
profiles for different backends unless equal metrics are proved. Advance the
generation after fonts change. Use checked counters. Clear shared entries and
invalidate every affected session after a shared font change.

The cache holds content before overlay composition. Fingerprints stay with
the session's composed frame. A return to another sheet can skip all engine
reads, but its pixel plan stays `Fresh`. The previous committed frame remains
the only source for retained pixel planning. Switching between `render` and
`render_cached` also disables previous-frame reuse until metric keys match.

Cache lookup leaves entries and use order unchanged. A successful frame commit
inserts or replaces the sheet entry and makes it the most recently used entry.
The cache removes the least recently used entries when it exceeds capacity.
`set_capacity` applies the limit immediately. Capacity zero disables shared
content reuse. `clear` releases all entries. Workbook replacement uses a new
identity and clears old entries.

`RenderOutcome::content_cached` is true only when the shared cache supplies
content without compilation. Zero style reads alone do not prove a cache hit.
An empty viewport can also report zero reads.

Metadata means the complete sheet lists of links and merged ranges.
The session can reuse these lists when it prepares a different viewport.
Metadata reuse requires the same workbook identity, sheet, and content revision.
It does not depend on viewport size, theme, or text metrics.
The previous committed base or a shared cache entry supplies the lists.
There is no separate metadata cache.
Capacity zero, `clear`, pending invalidation, and `render_fresh` retain their cache bypass rules.
The host advances the content revision after evaluation changes links or after merges change.
Sheet insertion, deletion, and reordering also require a new content revision.
Complete lists keep offscreen merge anchors and linked text spill available.
The compiler still validates and scans merges during preparation.

`PreparedWorksheet::metadata()` returns a borrowed `WorksheetMetadata` view.
Explicit cell preparation returns `None` because it does not collect merges.
`WorksheetCompiler::prepare_with_shaper` accepts `WorksheetReuse { geometry, metadata, axes }`.
Each field defaults to `None`. Geometry, metadata, and axes have separate validity rules.
Direct callers check workbook identity, sheet, and revision before reuse.
A supplied `WorksheetAxes` keeps its scope. The compiler rejects axes for
another workbook, sheet ID, or revision. The supplied axes replace the
per-index dimension getters for geometry and merge extents.
`CanvasSession::set_axes` supplies axes for `render` and `render_cached`.
`render_fresh` ignores them and reads dimensions from the model.
`prepare` and `prepare_reusing_geometry` collect fresh lists.

`axis_sizes` reads stored worksheet records into run-compressed sizes:

- `get_row_sizes` and `get_column_sizes` return `AxisSizes { default_size,
  runs: Vec<SizeRun> }` in unrounded logical pixels. A hidden dimension returns
  zero. The first matching record wins.
- The engine rules are kept here and checked against the pinned revision:
  default row 25, default column 90, row factor 1.5625, column factor 9.0.
  A visible stored column uses its width only with `custom_width`.
- `AxisSizeBuilder::step` advances a bounded slice and reports
  `AxisSizeProgress`. The synchronous getters run the same builder to
  completion. The step budget covers record reads, interval lookups, each moved
  cover entry, each sort copy, and each emitted interval. Emission includes the
  duplicate check. Ordered input skips sorting. Other input uses a resumable
  merge sort. Cover replacement uses two binary searches and moves its suffix
  in limited slices. The constructor reserves vector capacity from the record
  count. Steps do not grow buffers. This limits algorithm work, not elapsed
  time. Constructor allocation and `AxisSizes::to_run_axis` remain synchronous.
- `WorksheetAxes { rows: RunAxis, cols: RunAxis, scope }` holds rounded axes.
  `from_sizes` converts and validates. `with_scope` attaches workbook, stable
  sheet ID, and revision.
- One core `Axis` enum serves both crates. `AxisRun` is a core re-export.

GTK uses one cache with a fixed Pango metric profile. It prints cache hits and
style reads for each draw. React sizes its cache from visible sheets. Sheet
selection and scrolling keep the content revision. Sheet insertion advances
the revision with a checked counter. Workbook replacement advances the workbook
identity. Browser font events clear the cache, advance the metric generation,
and invalidate the session.

### Retained rendering

Core hashes every resolved primitive and its effective clip into 32-pixel
bands in one traversal. A backend that reports a retained scale can receive
`Reuse` or `Fresh`. `Damage` and `Blit` require `supports_partial_updates`.
The backend rounds repair clips outward to device pixels, clears their union,
and repaints intersecting commands.

A `Blit` copies a verified interior overlap and repaints exposed strips. It is
eligible for a vertical scroll with integral device-pixel movement, one row
band, one column band, and no merges. Overlay paint is excluded from the copy:
old overlay bounds shift by the scroll delta, old and new bounds form one hole,
and the planner copies the largest remaining piece. Everything else repaints,
so translucent overlay ink cannot double paint. Canvas2D paints one
rectangular clip per blit repair region. Damage updates keep the union clip.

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
    pub selection: Vec<GridRange>,
    pub active_cell: Option<CellCoord>,
    pub clipboard: Option<GridRange>,
    pub formula_references: Vec<FormulaOverlay>, // { sheet, range, color_index }
}
```

A selection snapshot replaces legacy selection and active-cell paint input.
The session rejects a snapshot for another workbook or sheet. Legacy ranges keep
the same limits before paint.
`SelectionSnapshot` carries workbook, sheet, revision, areas, the active area,
the active cell, and the mode. `propose_selection` applies replace, add, extend,
subtract, activate, and mode operations. The algebra enforces area, piece, ID,
and revision limits. The session re-exports it.

Selection fill and outline are edge-aware per fragment. Active-cell
restoration replays prepared content under fragment clips (no engine reads), so
CF and merged content reappear under the selection. Header highlights follow the
selection kind and stay in their strips. An empty `OverlayState` gives a
content-only export.

## Backends

### Canvas2D (`iron-canvas-canvas2d`)

`Canvas2dSceneBackend` owns a detached staging canvas, implements
`RenderBackend` (retained scale, partial updates, `stage_update`), and recycles
its staging surface only after successful presentation. `CanvasPainter` draws
primitives; text metrics are memoized (`measure_cache`); `theme_from_element`
reads the CSS-var palette into a `CanvasTheme`. Fixed size and scale per
instance.
`commit_frame` restores the target's `copy` composite mode before publication.
Transparent staged pixels replace the old pixels.

### Native (`iron-canvas-native`)

`NativeSceneBackend` rasterizes with Cairo/Pango into staged image surfaces;
the host owns the window and presentation. Native builds need Cairo and Pango
headers plus `pkg-config` (for example `libcairo2-dev`, `libpango1.0-dev`).
The crate is empty on `wasm32`. Native reuse renders unchanged frames but
partial Cairo repaint stays disabled (a text-edge mismatch in pixel tests);
its Pango width cache is bounded and clears on `invalidate_metrics`.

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

The RustyCalc playground (`../RustyCalc-canvas-next`) is the reference host.
It owns the model and one `NavigationController` per view. Grid input goes
through `attach`, `command`, `sync`, and `resize`. The accepted
`ScrollPosition` becomes the `WorksheetViewport` scroll value of the next
`RenderRequest`. Pointer, hover, resize, auto-fit, and link activation read the
committed frame through the session's query surface. The host applies
`HostIntent` values; the library never writes the workbook. The host supplies
one prepared `WorksheetAxes` per scope through `CanvasSession::set_axes`.

The GTK and React host trees use the same controller surface. They live outside
this branch. The workspace here carries the library crates only.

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

## Source map

| Path | Contents |
| --- | --- |
| `iron-canvas-core/src/geometry/` | `extent` (size/metrics), `pixel_rect`, `prim`, `path`, `constants` |
| `iron-canvas-core/src/scene_geometry.rs`, `scene_geometry/` | axis sampling, `GridGeometry`, hits, fragments, pane math |
| `iron-canvas-core/src/scroll.rs` | `ScrollPosition`, `AxisExtents`, `RunAxis`, movement and clamping |
| `iron-canvas-core/src/navigation.rs` | key classification and `NavigationIntent` |
| `iron-canvas-core/src/scene.rs`, `scene/` | `GridScene`, `SceneBuilder`, `Primitive`, `RenderBackend`, retained fingerprints |
| `iron-canvas-core/src/painter/`, `text_layout.rs`, `theme.rs`, `shape/` | paint contract, wrapping, palette, shape placement |
| `iron-canvas-ironcalc/src/compiler.rs`, `compiler/` | worksheet preparation, style/CF/border/text/merge lowering, glyph catalogue, block cache |
| `iron-canvas-ironcalc/src/axis_sizes.rs` | bulk row and column sizes, engine dimension rules, prepared axes |
| `iron-canvas-ironcalc/src/autofit.rs` | auto-fit measurement |
| `iron-canvas-navigation/src/lib.rs` | view identity, commands, outcomes, errors, engine adapter |
| `iron-canvas-navigation/src/scroll.rs` | per-view state, fractional input, reveal, engine mirroring |
| `iron-canvas/src/lib.rs` | `CanvasSession`, request/outcome/error, frame publication, selection re-export |
| `iron-canvas/src/cache.rs` | `WorksheetCache`, `TextMetricsKey`, content validity and use order |
| `iron-canvas/src/interaction.rs` | committed queries and `HostIntent` |
| `iron-canvas/src/overlays.rs` | `OverlayState` composition |
| `iron-canvas/src/selection.rs` | selection snapshot algebra and limits |
| `iron-canvas/src/retained.rs` | overlay-aware scroll-blit planning |
| `iron-canvas/examples/` | host tools: `linux_xlsx_viewer_gtk4` (GTK4), `scroll_perf` benchmark, and the `export_workbook` Clap CLI |
| `bindings/wasm/` | `wasm-bindgen` adapter used by browser hosts |
| `examples/react/` | minimal React + WebAssembly browser host |
| `iron-canvas-canvas2d/src/` | `CanvasPainter`, `Canvas2dSceneBackend`, metric memo, theme bridge |
| `iron-canvas-native/src/` | Cairo/Pango painter and `NativeSceneBackend` |
| `iron-canvas-export/src/{svg,pdf,common}/` | painters, scene backends, document assembly |
| `iron-canvas-export/src/workbook.rs` | workbook-to-file export API (`export_xlsx`) |

## Verification

- `cargo test --workspace --locked` — unit + integration tests.
- `cargo check -p iron-canvas-core --locked` and
  `cargo check --workspace --target wasm32-unknown-unknown --locked`.
- `cargo clippy --workspace --all-targets --locked -- -D warnings`.
- `cargo fmt --all -- --check`.
- Browser pixel proof: `cargo test -p iron-canvas --target
  wasm32-unknown-unknown --test cf_fixture_canvas2d` (needs a
  `wasm-bindgen-test-runner` whose schema matches the workspace's pinned
  `wasm-bindgen` version, and ChromeDriver).
