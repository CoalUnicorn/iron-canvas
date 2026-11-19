//! WebAssembly binding that renders an IronCalc workbook to an HTML canvas.
//!
//! The binding packs the IronCalc engine and the Iron Canvas renderer into one
//! module. JavaScript callers edit a [`Model`] and pass it to
//! [`WorksheetRenderer::render`]. The renderer borrows the model, so the cells
//! and the drawn frame always use the same workbook state.

use iron_canvas::{
    CanvasSession, OverlayState, RenderOutcome, RenderRequest, RevisionToken, SelectionSnapshot,
    SheetRef,
};
use iron_canvas_canvas2d::Canvas2dSceneBackend;
use iron_canvas_core::{CanvasMetrics, CanvasSize, CanvasTheme, CellCoord};
use iron_canvas_ironcalc::{SheetIndex, WorksheetViewport};
use ironcalc_base::UserModel;
use self_cell::self_cell;
use wasm_bindgen::prelude::*;
use web_sys::HtmlCanvasElement;

/// Strings that the engine borrows for the workbook lifetime.
struct ModelStrings {
    name: String,
    locale: String,
    timezone: String,
    language: String,
}

self_cell!(
    struct OwnedModel {
        owner: Box<ModelStrings>,

        #[covariant]
        dependent: UserModel,
    }
);

/// A workbook owned by the WebAssembly module.
#[wasm_bindgen]
pub struct Model {
    inner: OwnedModel,
}

#[wasm_bindgen]
impl Model {
    #[wasm_bindgen(constructor)]
    pub fn new(name: &str, locale: &str, timezone: &str, language: &str) -> Result<Model, JsValue> {
        let strings = Box::new(ModelStrings {
            name: name.to_owned(),
            locale: locale.to_owned(),
            timezone: timezone.to_owned(),
            language: language.to_owned(),
        });
        let inner = OwnedModel::try_new(strings, |strings| {
            UserModel::new_empty(
                &strings.name,
                &strings.locale,
                &strings.timezone,
                &strings.language,
            )
        })
        .map_err(|error| JsValue::from_str(&error))?;
        Ok(Self { inner })
    }

    /// Load a workbook from the bytes of an `.xlsx` file.
    #[wasm_bindgen(js_name = "fromXlsx")]
    pub fn from_xlsx(
        bytes: &[u8],
        name: &str,
        locale: &str,
        timezone: &str,
        language: &str,
    ) -> Result<Model, JsValue> {
        let workbook = ironcalc::import::load_from_xlsx_bytes(bytes, name, locale, timezone)
            .map_err(|error| JsValue::from_str(&error.to_string()))?;
        let strings = Box::new(ModelStrings {
            name: name.to_owned(),
            locale: locale.to_owned(),
            timezone: timezone.to_owned(),
            language: language.to_owned(),
        });
        let inner = OwnedModel::try_new(strings, |strings| {
            let model = ironcalc_base::Model::from_workbook(workbook, &strings.language)?;
            Ok::<_, String>(UserModel::from_model(model))
        })
        .map_err(|error| JsValue::from_str(&error))?;
        Ok(Self { inner })
    }

    #[wasm_bindgen(js_name = "setUserInput")]
    pub fn set_user_input(
        &mut self,
        sheet: u32,
        row: i32,
        column: i32,
        value: &str,
    ) -> Result<(), JsValue> {
        self.inner
            .with_dependent_mut(|_owner, inner| inner.set_user_input(sheet, row, column, value))
            .map_err(|error| JsValue::from_str(&error))
    }

    /// Add a sheet and select it.
    #[wasm_bindgen(js_name = "newSheet")]
    pub fn new_sheet(&mut self) -> Result<(), JsValue> {
        self.inner
            .with_dependent_mut(|_owner, inner| inner.new_sheet())
            .map_err(|error| JsValue::from_str(&error))
    }

    #[wasm_bindgen(js_name = "selectedSheet")]
    pub fn selected_sheet(&self) -> u32 {
        self.inner.borrow_dependent().get_selected_sheet()
    }

    #[wasm_bindgen(js_name = "setSelectedSheet")]
    pub fn set_selected_sheet(&mut self, sheet: u32) -> Result<(), JsValue> {
        self.inner
            .with_dependent_mut(|_owner, inner| inner.set_selected_sheet(sheet))
            .map_err(|error| JsValue::from_str(&error))
    }

    #[wasm_bindgen(js_name = "name")]
    pub fn name(&self) -> String {
        self.inner.borrow_dependent().get_name()
    }

    #[wasm_bindgen(js_name = "sheetCount")]
    pub fn sheet_count(&self) -> usize {
        self.inner
            .borrow_dependent()
            .get_worksheets_properties()
            .len()
    }

    #[wasm_bindgen(js_name = "sheetName")]
    pub fn sheet_name(&self, index: usize) -> Result<String, JsValue> {
        let properties = self.inner.borrow_dependent().get_worksheets_properties();
        let sheet = properties
            .get(index)
            .ok_or_else(|| JsValue::from_str(&format!("Invalid sheet index: {index}")))?;
        Ok(sheet.name.clone())
    }

    #[wasm_bindgen(js_name = "sheetIsVisible")]
    pub fn sheet_is_visible(&self, index: usize) -> Result<bool, JsValue> {
        let properties = self.inner.borrow_dependent().get_worksheets_properties();
        let sheet = properties
            .get(index)
            .ok_or_else(|| JsValue::from_str(&format!("Invalid sheet index: {index}")))?;
        Ok(sheet.state == "visible")
    }

    #[wasm_bindgen(js_name = "topRow")]
    pub fn top_row(&self) -> i32 {
        self.inner.borrow_dependent().get_selected_view().top_row
    }

    #[wasm_bindgen(js_name = "leftColumn")]
    pub fn left_column(&self) -> i32 {
        self.inner
            .borrow_dependent()
            .get_selected_view()
            .left_column
    }

    #[wasm_bindgen(js_name = "setTopLeftVisibleCell")]
    pub fn set_top_left_visible_cell(&mut self, row: i32, column: i32) -> Result<(), JsValue> {
        self.inner
            .with_dependent_mut(|_owner, inner| inner.set_top_left_visible_cell(row, column))
            .map_err(|error| JsValue::from_str(&error))
    }
}

impl Model {
    fn user_model(&self) -> &UserModel<'_> {
        self.inner.borrow_dependent()
    }
}

/// Draw one worksheet of a [`Model`] into an HTML canvas.
#[wasm_bindgen]
pub struct WorksheetRenderer {
    metrics: CanvasMetrics,
    session: CanvasSession<Canvas2dSceneBackend>,
}

#[wasm_bindgen]
impl WorksheetRenderer {
    #[wasm_bindgen(constructor)]
    pub fn new(canvas: HtmlCanvasElement) -> Result<WorksheetRenderer, JsValue> {
        let metrics = CanvasMetrics::new(CanvasSize { w: 0.0, h: 0.0 }, 1.0)
            .map_err(|error| JsValue::from_str(&error.to_string()))?;
        let session = CanvasSession::new(Canvas2dSceneBackend::new(canvas, metrics)?);
        Ok(Self { metrics, session })
    }

    pub fn resize(&mut self, width: f64, height: f64, dpr: f64) -> Result<(), JsValue> {
        let metrics = CanvasMetrics::new(
            CanvasSize {
                w: width,
                h: height,
            },
            dpr,
        )
        .map_err(|error| JsValue::from_str(&error.to_string()))?;
        if metrics != self.metrics {
            // The new backend clears the target. Drop the frame queries for the old target.
            let canvas = self.session.backend().canvas().clone();
            self.session = CanvasSession::new(Canvas2dSceneBackend::new(canvas, metrics)?);
            self.metrics = metrics;
        }
        Ok(())
    }

    #[wasm_bindgen(js_name = "fontsChanged")]
    pub fn fonts_changed(&mut self) {
        self.session.invalidate_grid();
    }

    /// Draw the current view. Change the ID for a new model and the revision
    /// for a change to the workbook contents.
    pub fn render(
        &mut self,
        model: &Model,
        workbook_id: u64,
        revision: u64,
    ) -> Result<(), JsValue> {
        self.draw(
            model,
            RevisionToken {
                workbook_id,
                revision,
            },
        )
        .map(|_| ())
    }
}

impl WorksheetRenderer {
    fn draw(
        &mut self,
        model: &Model,
        revision: RevisionToken,
    ) -> Result<Option<RenderOutcome>, JsValue> {
        let (width, height) = self.metrics.logical_extent();
        if width == 0 || height == 0 {
            return Ok(None);
        }

        let workbook = model.user_model();
        let view = workbook.get_selected_view();
        let sheet = SheetIndex::new(view.sheet);
        let selection = SelectionSnapshot::for_active_cell(
            SheetRef::new(revision.workbook_id, sheet),
            revision.revision,
            CellCoord {
                row: view.row,
                col: view.column,
            },
        )
        .map_err(|error| JsValue::from_str(&error.to_string()))?;

        self.session
            .render(
                workbook,
                &RenderRequest {
                    sheet,
                    revision,
                    viewport: WorksheetViewport::aligned(
                        CellCoord {
                            row: view.top_row,
                            col: view.left_column,
                        },
                        width,
                        height,
                    ),
                    theme: CanvasTheme::light(),
                    overlays: OverlayState {
                        selection_snapshot: Some(selection),
                        ..OverlayState::default()
                    },
                },
            )
            .map(Some)
            .map_err(|error| JsValue::from_str(&format!("{error:?}")))
    }
}

#[cfg(all(test, target_arch = "wasm32"))]
mod tests {
    use super::*;
    use wasm_bindgen::JsCast;
    use wasm_bindgen_test::*;

    wasm_bindgen_test_configure!(run_in_browser);

    const INITIAL: RevisionToken = RevisionToken {
        workbook_id: 1,
        revision: 0,
    };

    fn renderer() -> WorksheetRenderer {
        let canvas = web_sys::window()
            .unwrap()
            .document()
            .unwrap()
            .create_element("canvas")
            .unwrap()
            .dyn_into()
            .unwrap();
        let mut renderer = WorksheetRenderer::new(canvas).unwrap();
        renderer.resize(640.0, 400.0, 1.0).unwrap();
        renderer
    }

    #[wasm_bindgen_test]
    fn draws_the_same_model_that_ironcalc_edits() {
        let mut renderer = renderer();
        let mut model = Model::new("Workbook", "en", "UTC", "en").unwrap();
        renderer.render(&model, 1, 0).unwrap();
        let canvas = renderer.session.backend().canvas().clone();
        let original = canvas.to_data_url().unwrap();
        assert!(renderer.draw(&model, INITIAL).unwrap().unwrap().grid_reused);

        model.set_user_input(0, 1, 1, "Edited").unwrap();
        renderer.render(&model, 1, 1).unwrap();
        assert_ne!(canvas.to_data_url().unwrap(), original);

        model.new_sheet().unwrap();
        renderer.render(&model, 1, 2).unwrap();
        assert_eq!(renderer.session.committed_frame().unwrap().sheet.get(), 1);
        model.set_top_left_visible_cell(3, 2).unwrap();
        assert!(
            !renderer
                .draw(
                    &model,
                    RevisionToken {
                        workbook_id: 1,
                        revision: 2,
                    }
                )
                .unwrap()
                .unwrap()
                .grid_reused
        );
    }

    #[wasm_bindgen_test]
    fn renders_an_imported_model_with_a_new_identity() {
        const XLSX: &[u8] =
            include_bytes!("../../../crates/iron-canvas-ironcalc/tests/fixtures/cf_tests.xlsx");
        let mut renderer = renderer();
        let initial = Model::new("Workbook", "en", "UTC", "en").unwrap();
        renderer.render(&initial, 1, 0).unwrap();
        let canvas = renderer.session.backend().canvas().clone();
        let original = canvas.to_data_url().unwrap();

        let imported = Model::from_xlsx(XLSX, "Imported", "en", "UTC", "en").unwrap();
        renderer.render(&imported, 2, 0).unwrap();
        assert_ne!(canvas.to_data_url().unwrap(), original);
    }

    #[wasm_bindgen_test]
    fn font_invalidation_and_failed_draw_preserve_the_committed_frame() {
        let mut renderer = renderer();
        let model = Model::new("Workbook", "en", "UTC", "en").unwrap();
        renderer.render(&model, 1, 0).unwrap();
        let canvas = renderer.session.backend().canvas().clone();
        let pixels = canvas.to_data_url().unwrap();
        let frame = renderer.session.committed_frame().cloned();
        let metrics = renderer.metrics;

        renderer.fonts_changed();
        renderer.metrics = CanvasMetrics::new(CanvasSize { w: 320.0, h: 200.0 }, 1.0).unwrap();
        assert!(renderer.render(&model, 1, 0).is_err());
        assert_eq!(renderer.session.committed_frame(), frame.as_ref());
        assert_eq!(canvas.to_data_url().unwrap(), pixels);

        renderer.metrics = metrics;
        assert!(!renderer.draw(&model, INITIAL).unwrap().unwrap().grid_reused);
        assert!(renderer.draw(&model, INITIAL).unwrap().unwrap().grid_reused);
    }

    #[wasm_bindgen_test]
    fn resize_draws_to_the_new_surface() {
        let mut renderer = renderer();
        let model = Model::new("Workbook", "en", "UTC", "en").unwrap();
        renderer.render(&model, 1, 0).unwrap();
        assert!(renderer.resize(-1.0, 200.0, 1.0).is_err());
        assert!(renderer.session.committed_frame().is_some());

        renderer.resize(320.0, 200.0, 1.25).unwrap();
        let canvas = renderer.session.backend().canvas();
        assert_eq!((canvas.width(), canvas.height()), (400, 250));
        assert!(renderer.session.committed_frame().is_none());
        renderer.render(&model, 1, 0).unwrap();
        let frame = renderer.session.committed_frame().unwrap();
        assert_eq!(frame.sequence, 1);
        assert_eq!(frame.sheet.get(), model.selected_sheet());
    }
}
