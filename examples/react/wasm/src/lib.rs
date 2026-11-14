//! React example adapter that connects its workbook UI to Iron Canvas.
//!
//! This app-specific glue lives under `examples/react`; the reusable
//! WebAssembly binding in `bindings/wasm` only accepts Iron Canvas scenes.

use iron_canvas::{
    CanvasSession, OverlayState, RenderOutcome, RenderRequest, RevisionToken, SelectionSnapshot,
    SheetRef,
};
use iron_canvas_canvas2d::Canvas2dSceneBackend;
use iron_canvas_core::{CanvasMetrics, CanvasSize, CanvasTheme, CellCoord};
use iron_canvas_ironcalc::{LAST_COLUMN, LAST_ROW, SheetIndex, WorksheetViewport};
use ironcalc::import::load_from_xlsx_bytes;
use ironcalc_base::{Model, UserModel};
use wasm_bindgen::prelude::*;
use web_sys::HtmlCanvasElement;

#[wasm_bindgen]
pub struct SheetTab {
    index: u32,
    name: String,
}

#[wasm_bindgen]
impl SheetTab {
    #[wasm_bindgen(getter)]
    pub fn index(&self) -> u32 {
        self.index
    }

    #[wasm_bindgen(getter)]
    pub fn name(&self) -> String {
        self.name.clone()
    }
}

#[wasm_bindgen]
pub struct Workbook {
    workbook: UserModel<'static>,
    metrics: CanvasMetrics,
    session: CanvasSession<Canvas2dSceneBackend>,
    workbook_id: u64,
    revision: u64,
}

#[wasm_bindgen]
impl Workbook {
    #[wasm_bindgen(constructor)]
    pub fn new(canvas: HtmlCanvasElement) -> Result<Workbook, JsValue> {
        let metrics = metrics_for(0.0, 0.0, 1.0)?;
        let session = CanvasSession::new(Canvas2dSceneBackend::new(canvas, metrics)?);
        let workbook = sample_workbook()?;
        Ok(Workbook {
            workbook,
            metrics,
            session,
            workbook_id: 1,
            revision: 0,
        })
    }

    #[wasm_bindgen(js_name = resize)]
    pub fn resize(&mut self, width: f64, height: f64, dpr: f64) -> Result<(), JsValue> {
        let metrics = metrics_for(width, height, dpr)?;
        if metrics != self.metrics {
            // Backend construction clears the target when its dimensions change.
            // Start a new session so its queries describe only the next full draw.
            let canvas = self.session.backend().canvas().clone();
            self.session = CanvasSession::new(Canvas2dSceneBackend::new(canvas, metrics)?);
            self.metrics = metrics;
        }
        self.render().map(|_| ())
    }

    /// Draw the worksheet again after browser fonts change.
    ///
    /// Font measurements change text layout for the same revision, so the
    /// retained grid layer is stale.
    #[wasm_bindgen(js_name = fontsChanged)]
    pub fn fonts_changed(&mut self) -> Result<(), JsValue> {
        self.session.invalidate_grid();
        self.render().map(|_| ())
    }

    #[wasm_bindgen(js_name = getSheets)]
    pub fn get_sheets(&self) -> Vec<SheetTab> {
        self.workbook
            .get_worksheets_properties()
            .into_iter()
            .enumerate()
            .filter(|(_, sheet)| sheet.state == "visible")
            .map(|(index, sheet)| SheetTab {
                index: index as u32,
                name: sheet.name,
            })
            .collect()
    }

    #[wasm_bindgen(js_name = selectedSheet)]
    pub fn selected_sheet(&self) -> u32 {
        self.workbook.get_selected_sheet()
    }

    #[wasm_bindgen(js_name = workbookName)]
    pub fn workbook_name(&self) -> String {
        self.workbook.get_name()
    }

    #[wasm_bindgen(js_name = selectSheet)]
    pub fn select_sheet(&mut self, index: u32) -> Result<(), JsValue> {
        self.workbook
            .set_selected_sheet(index)
            .map_err(|error| JsValue::from_str(&error))?;
        self.render().map(|_| ())
    }

    #[wasm_bindgen(js_name = scrollBy)]
    pub fn scroll_by(&mut self, row_delta: i32, column_delta: i32) -> Result<(), JsValue> {
        let view = self.workbook.get_selected_view();
        let top_row = view.top_row.saturating_add(row_delta).clamp(1, LAST_ROW);
        let left_column = view
            .left_column
            .saturating_add(column_delta)
            .clamp(1, LAST_COLUMN);
        if top_row == view.top_row && left_column == view.left_column {
            return Ok(());
        }

        self.workbook
            .set_top_left_visible_cell(top_row, left_column)
            .map_err(|error| JsValue::from_str(&error))?;
        self.render().map(|_| ())
    }

    #[wasm_bindgen(js_name = addSheet)]
    pub fn add_sheet(&mut self) -> Result<(), JsValue> {
        let revision = self
            .revision
            .checked_add(1)
            .ok_or_else(|| JsValue::from_str("workbook revision exhausted"))?;
        self.workbook
            .new_sheet()
            .map_err(|error| JsValue::from_str(&error))?;
        self.revision = revision;

        self.render().map(|_| ())
    }

    #[wasm_bindgen(js_name = loadXlsx)]
    pub fn load_xlsx(&mut self, bytes: &[u8], file_name: &str) -> Result<(), JsValue> {
        let workbook = load_from_xlsx_bytes(bytes, file_name, "en", "UTC")
            .map_err(|error| JsValue::from_str(&error.to_string()))?;
        let model =
            Model::from_workbook(workbook, "en").map_err(|error| JsValue::from_str(&error))?;

        let workbook_id = self
            .workbook_id
            .checked_add(1)
            .ok_or_else(|| JsValue::from_str("workbook identity exhausted"))?;
        self.workbook = UserModel::from_model(model);
        self.workbook_id = workbook_id;

        self.revision = 0;
        self.render().map(|_| ())
    }
}

impl Workbook {
    fn render(&mut self) -> Result<Option<RenderOutcome>, JsValue> {
        let (width, height) = self.metrics.size().to_logical_extent();
        if width == 0 || height == 0 {
            return Ok(None);
        }

        let view = self.workbook.get_selected_view();
        let selection = SelectionSnapshot::for_active_cell(
            SheetRef::new(self.workbook_id, SheetIndex::new(view.sheet)),
            self.revision,
            CellCoord {
                row: view.row.max(1),
                col: view.column.max(1),
            },
        )
        .map_err(|error| JsValue::from_str(&error.to_string()))?;
        let request = RenderRequest {
            sheet: SheetIndex::new(view.sheet),
            revision: RevisionToken {
                workbook_id: self.workbook_id,
                revision: self.revision,
            },
            viewport: WorksheetViewport::aligned(
                CellCoord {
                    row: view.top_row.max(1),
                    col: view.left_column.max(1),
                },
                width,
                height,
            ),
            theme: CanvasTheme::light(),
            overlays: OverlayState {
                selection_snapshot: Some(selection),
                ..OverlayState::default()
            },
        };

        self.session
            .render(&self.workbook, &request)
            .map(Some)
            .map_err(|error| JsValue::from_str(&format!("{error:?}")))
    }
}

fn metrics_for(width: f64, height: f64, dpr: f64) -> Result<CanvasMetrics, JsValue> {
    CanvasMetrics::new(
        CanvasSize {
            w: width,
            h: height,
        },
        dpr,
    )
    .map_err(|error| JsValue::from_str(&error.to_string()))
}

fn sample_workbook() -> Result<UserModel<'static>, JsValue> {
    let mut workbook = UserModel::new_empty("Example workbook", "en", "UTC", "en")
        .map_err(|error| JsValue::from_str(&error))?;
    let first_sheet = [
        (1, 1, "Quarter"),
        (1, 2, "Revenue"),
        (1, 3, "Status"),
        (2, 1, "Q1"),
        (2, 2, "128"),
        (2, 3, "On track"),
        (3, 1, "Q2"),
        (3, 2, "146"),
        (3, 3, "On track"),
        (4, 1, "Q3"),
        (4, 2, "139"),
        (4, 3, "Review"),
        (5, 1, "Q4"),
        (5, 2, "171"),
        (5, 3, "On track"),
    ];
    for (row, column, value) in first_sheet {
        workbook
            .set_user_input(0, row, column, value)
            .map_err(|error| JsValue::from_str(&error))?;
    }

    workbook
        .new_sheet()
        .map_err(|error| JsValue::from_str(&error))?;
    workbook
        .set_user_input(1, 1, 1, "Load an .xlsx workbook to view its sheets.")
        .map_err(|error| JsValue::from_str(&error))?;
    workbook
        .set_selected_sheet(0)
        .map_err(|error| JsValue::from_str(&error))?;
    Ok(workbook)
}

#[cfg(all(test, target_arch = "wasm32"))]
mod tests {
    use super::*;
    use wasm_bindgen::JsCast;
    use wasm_bindgen_test::*;

    wasm_bindgen_test_configure!(run_in_browser);

    fn host() -> Workbook {
        let canvas = web_sys::window()
            .unwrap()
            .document()
            .unwrap()
            .create_element("canvas")
            .unwrap()
            .dyn_into()
            .unwrap();
        let mut host = Workbook::new(canvas).unwrap();
        host.resize(640.0, 400.0, 1.0).unwrap();
        host
    }

    #[wasm_bindgen_test]
    fn view_changes_keep_revision_and_prepare_current_content() {
        let mut host = host();
        let revision = host.revision;
        let sequence = host.session.committed_frame().unwrap().sequence;
        host.select_sheet(1).unwrap();
        host.select_sheet(0).unwrap();
        assert_eq!(host.revision, revision);
        assert_eq!(
            host.session.committed_frame().unwrap().sequence,
            sequence + 2
        );
        // An identical request keeps the retained grid layer.
        let reused = host.render().unwrap().unwrap();
        assert!(reused.grid_reused);
        assert_eq!(reused.extended_style_reads, 0);

        host.scroll_by(2, 1).unwrap();
        assert_eq!(host.revision, revision);
        let view = host.workbook.get_selected_view();
        assert_eq!((view.top_row, view.left_column), (3, 2));
        assert!(host.render().unwrap().unwrap().grid_reused);

        // A view change without a revision change prepares current content.
        host.workbook
            .set_user_input(0, 3, 2, "edited without revision")
            .unwrap();
        let before = host.session.backend().canvas().to_data_url().unwrap();
        host.select_sheet(1).unwrap();
        host.select_sheet(0).unwrap();
        assert_ne!(
            host.session.backend().canvas().to_data_url().unwrap(),
            before
        );
        assert_eq!(host.revision, revision);
        assert!(host.render().unwrap().unwrap().grid_reused);

        host.add_sheet().unwrap();
        assert_eq!(host.revision, revision + 1);

        host.select_sheet(0).unwrap();
        assert!(host.render().unwrap().unwrap().grid_reused);
    }

    #[wasm_bindgen_test]
    fn font_changes_recompile_content() {
        let mut host = host();
        host.select_sheet(1).unwrap();
        let revision = host.revision;
        let sequence = host.session.committed_frame().unwrap().sequence;
        host.fonts_changed().unwrap();

        assert_eq!(host.revision, revision);
        assert_eq!(
            host.session.committed_frame().unwrap().sequence,
            sequence + 1
        );

        // A font redraw replaces the retained grid layer. An identical request
        // then reuses the replacement.
        let reused = host.render().unwrap().unwrap();
        assert!(reused.grid_reused);
        assert_eq!(reused.extended_style_reads, 0);
        host.select_sheet(0).unwrap();
        assert!(host.render().unwrap().unwrap().grid_reused);
    }

    #[wasm_bindgen_test]
    fn failed_font_redraw_preserves_pixels_and_queries() {
        let mut host = host();
        let canvas = host.session.backend().canvas().clone();
        let before = canvas.to_data_url().unwrap();
        let frame = host.session.committed_frame().cloned();
        let metrics = host.metrics;

        // A mismatched draw size fails in the backend before publication.
        host.metrics = metrics_for(320.0, 200.0, 1.0).unwrap();
        assert!(host.fonts_changed().is_err());
        assert_eq!(host.session.committed_frame(), frame.as_ref());
        assert_eq!(canvas.to_data_url().unwrap(), before);

        host.metrics = metrics;
        host.fonts_changed().unwrap();
        assert_eq!(
            host.session.committed_frame().unwrap().sequence,
            frame.unwrap().sequence + 1
        );
        assert_eq!(canvas.to_data_url().unwrap(), before);
    }

    #[wasm_bindgen_test]
    fn resize_draws_the_new_surface_and_rejects_invalid_dimensions() {
        let mut host = host();
        let canvas = host.session.backend().canvas().clone();
        let before = canvas.to_data_url().unwrap();
        let frame = host.session.committed_frame().cloned();
        assert!(host.resize(-1.0, 200.0, 1.0).is_err());
        assert_eq!(host.session.committed_frame(), frame.as_ref());
        assert_eq!(canvas.to_data_url().unwrap(), before);

        host.resize(320.0, 200.0, 1.25).unwrap();
        assert_eq!((canvas.width(), canvas.height()), (400, 250));
        let frame = host.session.committed_frame().unwrap();
        assert_eq!(frame.sequence, 1);
        assert_eq!(frame.sheet, host.selected_sheet());

        host.resize(0.0, 0.0, 1.0).unwrap();
        assert!(host.session.committed_frame().is_none());
        assert!(host.render().unwrap().is_none());
        host.resize(640.0, 400.0, 1.0).unwrap();
        assert!(host.session.committed_frame().is_some());
    }

    #[wasm_bindgen_test]
    fn exhausted_revision_rejects_changes_before_model_changes() {
        let mut host = host();
        host.revision = u64::MAX;
        let sheets = host.get_sheets().len();
        assert!(host.add_sheet().is_err());
        assert_eq!(host.get_sheets().len(), sheets);
    }

    #[wasm_bindgen_test]
    fn workbook_replacement_changes_identity_and_content() {
        const XLSX: &[u8] =
            include_bytes!("../../../../crates/iron-canvas-ironcalc/tests/fixtures/cf_tests.xlsx");
        let mut host = host();
        host.select_sheet(1).unwrap();

        host.load_xlsx(XLSX, "replacement").unwrap();
        assert_eq!(host.workbook_id, 2);
        assert_eq!(host.revision, 0);

        let reused = host.render().unwrap().unwrap();
        assert!(reused.grid_reused);
        assert_eq!(reused.extended_style_reads, 0);

        host.workbook_id = u64::MAX;
        let before = host.workbook.to_bytes();
        let frame = host.session.committed_frame().cloned();
        assert!(host.load_xlsx(XLSX, "rejected").is_err());
        assert_eq!(host.workbook.to_bytes(), before);
        assert_eq!(host.session.committed_frame(), frame.as_ref());
    }
}
