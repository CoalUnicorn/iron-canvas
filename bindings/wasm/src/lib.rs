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
use iron_canvas_navigation::{
    DispatchOutcome, GridCommand, GridInput, KeyInput, NavigationController, NavigationModifiers,
    Pane, SelectionReveal, SheetId, ViewIdentity, ViewSnapshot,
};
use ironcalc_base::{
    UserModel,
    types::{SheetState, Worksheet},
};
use wasm_bindgen::prelude::*;
use web_sys::{HtmlCanvasElement, KeyboardEvent};

/// A workbook owned by the WebAssembly module.
#[wasm_bindgen]
pub struct Model {
    inner: UserModel<'static>,
}

#[wasm_bindgen]
impl Model {
    #[wasm_bindgen(constructor)]
    pub fn new(name: &str, locale: &str, timezone: &str, language: &str) -> Result<Model, JsValue> {
        // The engine borrows the language from its static tables. Pass the
        // static language ID and set the remaining owned settings after
        // construction, so the model never borrows a JavaScript string.
        let mut model =
            ironcalc_base::Model::new_empty("", "en", "UTC", static_language(language)?)
                .map_err(|error| JsValue::from_str(&error))?;
        model.workbook.name = name.to_owned();
        model
            .set_locale(locale)
            .map_err(|error| JsValue::from_str(&error))?;
        model
            .set_timezone(timezone)
            .map_err(|error| JsValue::from_str(&error))?;
        Ok(Self {
            inner: UserModel::from_model(model),
        })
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
        let model = ironcalc_base::Model::from_workbook(workbook, static_language(language)?)
            .map_err(|error| JsValue::from_str(&error))?;
        Ok(Self {
            inner: UserModel::from_model(model),
        })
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
            .set_user_input(sheet, row, column, value)
            .map_err(|error| JsValue::from_str(&error))
    }

    /// Recalculate the workbook, including volatile formulas such as TODAY.
    pub fn evaluate(&mut self) {
        self.inner.evaluate();
    }

    #[wasm_bindgen(js_name = "formattedCellValue")]
    pub fn formatted_cell_value(
        &self,
        sheet: u32,
        row: i32,
        column: i32,
    ) -> Result<String, JsValue> {
        self.inner
            .get_formatted_cell_value(sheet, row, column)
            .map_err(js_error)
    }

    /// Add a sheet and select it.
    #[wasm_bindgen(js_name = "newSheet")]
    pub fn new_sheet(&mut self) -> Result<(), JsValue> {
        self.inner
            .new_sheet()
            .map_err(|error| JsValue::from_str(&error))
    }

    #[wasm_bindgen(js_name = "selectedSheet")]
    pub fn selected_sheet(&self) -> u32 {
        self.inner.get_selected_sheet()
    }

    #[wasm_bindgen(js_name = "setSelectedSheet")]
    pub fn set_selected_sheet(&mut self, sheet: u32) -> Result<(), JsValue> {
        self.inner
            .set_selected_sheet(sheet)
            .map_err(|error| JsValue::from_str(&error))
    }

    #[wasm_bindgen(js_name = "name")]
    pub fn name(&self) -> String {
        self.inner.get_name()
    }

    #[wasm_bindgen(js_name = "sheetCount")]
    pub fn sheet_count(&self) -> usize {
        self.user_model().get_model().workbook.worksheets.len()
    }

    #[wasm_bindgen(js_name = "sheetName")]
    pub fn sheet_name(&self, index: usize) -> Result<String, JsValue> {
        Ok(self.worksheet(index)?.get_name())
    }

    #[wasm_bindgen(js_name = "sheetIsVisible")]
    pub fn sheet_is_visible(&self, index: usize) -> Result<bool, JsValue> {
        Ok(self.worksheet(index)?.state == SheetState::Visible)
    }

    #[wasm_bindgen(js_name = "topRow")]
    pub fn top_row(&self) -> i32 {
        self.inner.get_selected_view().top_row
    }

    #[wasm_bindgen(js_name = "leftColumn")]
    pub fn left_column(&self) -> i32 {
        self.inner.get_selected_view().left_column
    }

    #[wasm_bindgen(js_name = "setTopLeftVisibleCell")]
    pub fn set_top_left_visible_cell(&mut self, row: i32, column: i32) -> Result<(), JsValue> {
        self.inner
            .set_top_left_visible_cell(row, column)
            .map_err(|error| JsValue::from_str(&error))
    }
}

impl Model {
    fn user_model(&self) -> &UserModel<'static> {
        &self.inner
    }

    fn worksheet(&self, index: usize) -> Result<&Worksheet, JsValue> {
        self.user_model()
            .get_model()
            .workbook
            .worksheets
            .get(index)
            .ok_or_else(|| JsValue::from_str(&format!("Invalid sheet index: {index}")))
    }
}

/// Draw one worksheet of a [`Model`] into an HTML canvas.
#[wasm_bindgen]
pub struct WorksheetRenderer {
    metrics: CanvasMetrics,
    session: CanvasSession<Canvas2dSceneBackend>,
    navigation: NavigationController,
    active_view: Option<(ViewIdentity, Pane)>,
}

#[wasm_bindgen]
impl WorksheetRenderer {
    #[wasm_bindgen(constructor)]
    pub fn new(canvas: HtmlCanvasElement) -> Result<WorksheetRenderer, JsValue> {
        let metrics = CanvasMetrics::new(CanvasSize { w: 0.0, h: 0.0 }, 1.0)
            .map_err(|error| JsValue::from_str(&error.to_string()))?;
        let session = CanvasSession::new(Canvas2dSceneBackend::new(canvas, metrics)?);
        Ok(Self {
            metrics,
            session,
            navigation: NavigationController::default(),
            active_view: None,
        })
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

    /// Return [left, top, width, height] in CSS pixels from the last drawn frame.
    #[wasm_bindgen(js_name = "cellRect")]
    pub fn cell_rect(&self, row: i32, column: i32) -> Option<Box<[i32]>> {
        let rect = self.session.cell_rect(row, column)?;
        Some(Box::new([rect.left(), rect.top(), rect.width, rect.height]))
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

    /// Draw the interactive view and restore its saved position on a sheet switch.
    #[wasm_bindgen(js_name = "renderView")]
    pub fn render_view(
        &mut self,
        model: &mut Model,
        workbook_id: u64,
        revision: u64,
    ) -> Result<(), JsValue> {
        if let Some((identity, _)) = self.prepare_view(model, workbook_id)? {
            let view = self.navigation.view_state(model.user_model(), identity);
            self.draw_with_view(
                model,
                RevisionToken {
                    workbook_id,
                    revision,
                },
                view,
            )?;
        }
        Ok(())
    }

    /// Apply wheel deltas in CSS pixels and draw if the viewport changes.
    #[wasm_bindgen(js_name = "scrollBy")]
    pub fn scroll_by(
        &mut self,
        model: &mut Model,
        workbook_id: u64,
        revision: u64,
        dx: f64,
        dy: f64,
    ) -> Result<(), JsValue> {
        self.apply_input(
            model,
            RevisionToken {
                workbook_id,
                revision,
            },
            GridInput::Command(GridCommand::Scroll { dx, dy }),
        )
        .map(|_| ())
    }

    /// Apply a key from the shared map. Return true when the grid uses the key.
    #[wasm_bindgen(js_name = "keyDown")]
    pub fn key_down(
        &mut self,
        model: &mut Model,
        workbook_id: u64,
        revision: u64,
        event: &KeyboardEvent,
    ) -> Result<bool, JsValue> {
        if event.is_composing() || event.get_modifier_state("AltGraph") {
            return Ok(false);
        }
        self.apply_input(
            model,
            RevisionToken {
                workbook_id,
                revision,
            },
            GridInput::Key(KeyInput {
                key: &event.key(),
                modifiers: NavigationModifiers {
                    primary: event.ctrl_key() || event.meta_key(),
                    shift: event.shift_key(),
                    alt: event.alt_key(),
                    alt_graph: false,
                },
            }),
        )
    }

    /// Select and reveal a cell from a host command such as a shortcut.
    #[wasm_bindgen(js_name = "goToCell")]
    pub fn go_to_cell(
        &mut self,
        model: &mut Model,
        workbook_id: u64,
        revision: u64,
        row: i32,
        col: i32,
    ) -> Result<(), JsValue> {
        let cell = CellCoord { row, col };
        self.apply_input(
            model,
            RevisionToken {
                workbook_id,
                revision,
            },
            GridInput::Command(GridCommand::Select {
                anchor: cell,
                focus: cell,
                reveal: SelectionReveal::RevealFocus,
            }),
        )
        .map(|_| ())
    }
}

impl WorksheetRenderer {
    fn drawable_extent(&self) -> Option<(i32, i32)> {
        // A fraction of a CSS pixel can round to zero in the backing image.
        let (width, height) = self.metrics.backing_size();
        (width > 0 && height > 0).then(|| self.metrics.logical_extent())
    }

    fn prepare_view(
        &mut self,
        model: &mut Model,
        workbook_id: u64,
    ) -> Result<Option<(ViewIdentity, Pane)>, JsValue> {
        let Some((width, height)) = self.drawable_extent() else {
            return Ok(None);
        };
        let sheet = model.selected_sheet();
        let worksheet = model
            .inner
            .get_model()
            .workbook
            .worksheet(sheet)
            .map_err(js_error)?;
        let identity = ViewIdentity {
            workbook_id,
            view_id: 0,
            sheet_id: SheetId::new(worksheet.sheet_id),
        };
        let pane = Pane::from(
            self.session
                .scrollable_pane(&model.inner, SheetIndex::new(sheet), width, height)
                .map_err(js_error)?,
        );
        let previous = self.active_view;
        if previous.map(|(identity, _)| identity) != Some(identity) {
            if previous.is_some_and(|(identity, _)| identity.workbook_id != workbook_id) {
                self.navigation.reset();
                self.active_view = None;
            }
            self.navigation
                .attach_primary(&mut model.inner, identity, pane)
                .map_err(js_error)?;
        } else {
            let view = model.inner.get_selected_view();
            let requested = CellCoord {
                row: view.top_row,
                col: view.left_column,
            };
            if self
                .navigation
                .view_position(identity)
                .is_some_and(|position| position.first_cell != requested)
            {
                let accepted = self
                    .navigation
                    .sync(&model.inner, identity, pane)
                    .map_err(js_error)?
                    .position
                    .first_cell;
                // Store the clamped origin so the next draw does not import
                // the same request again and clear a new offset.
                if accepted != requested {
                    model.set_top_left_visible_cell(accepted.row, accepted.col)?;
                }
            } else if previous != Some((identity, pane)) {
                self.navigation
                    .resize(&mut model.inner, identity, pane)
                    .map_err(js_error)?;
            }
        }
        self.active_view = Some((identity, pane));
        Ok(self.active_view)
    }

    fn apply_input(
        &mut self,
        model: &mut Model,
        revision: RevisionToken,
        input: GridInput<'_>,
    ) -> Result<bool, JsValue> {
        let Some((identity, pane)) = self.prepare_view(model, revision.workbook_id)? else {
            return Ok(false);
        };
        match self
            .navigation
            .dispatch_default(&mut model.inner, identity, pane, input)
        {
            DispatchOutcome::Unhandled => Ok(false),
            DispatchOutcome::Host(action) => match action {},
            DispatchOutcome::Handled(update) => {
                // View preparation can import a scroll before dispatch takes
                // its first snapshot. Compare with the displayed frame too.
                let scroll_changed = update.view.is_some_and(|view| {
                    self.session.committed_frame().is_some_and(|frame| {
                        frame.revision.workbook_id == identity.workbook_id
                            && frame.sheet_id == identity.sheet_id
                            && frame.viewport.scroll != view.position
                    })
                });
                if update.selection_changed || update.viewport_changed || scroll_changed {
                    self.draw_with_view(model, revision, update.view)?;
                }
                update.result.map_err(js_error)?;
                Ok(true)
            }
        }
    }

    fn draw(
        &mut self,
        model: &Model,
        revision: RevisionToken,
    ) -> Result<Option<RenderOutcome>, JsValue> {
        self.draw_with_view(model, revision, None)
    }

    fn draw_with_view(
        &mut self,
        model: &Model,
        revision: RevisionToken,
        interactive: Option<ViewSnapshot>,
    ) -> Result<Option<RenderOutcome>, JsValue> {
        let Some((width, height)) = self.drawable_extent() else {
            return Ok(None);
        };

        let workbook = model.user_model();
        let view = workbook.get_selected_view();
        let sheet = SheetIndex::new(view.sheet);
        let sheet_ref = SheetRef::new(revision.workbook_id, sheet);
        let selection = match interactive
            .and_then(|view| self.navigation.selection_snapshot(workbook, view.identity))
        {
            Some(selection) => selection,
            None => SelectionSnapshot::for_active_cell(
                sheet_ref,
                revision.revision,
                CellCoord {
                    row: view.row,
                    col: view.column,
                },
            )
            .map_err(js_error)?,
        };
        let mut viewport = WorksheetViewport::aligned(
            CellCoord {
                row: view.top_row,
                col: view.left_column,
            },
            width,
            height,
        );
        if let Some(view) = interactive {
            viewport.scroll = view.position;
        }

        self.session
            .render(
                workbook,
                &RenderRequest {
                    sheet,
                    revision,
                    viewport,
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

fn js_error(error: impl std::fmt::Display) -> JsValue {
    JsValue::from_str(&error.to_string())
}

fn static_language(language: &str) -> Result<&'static str, JsValue> {
    let language = ironcalc_base::language::get_language(language)
        .map_err(|error| JsValue::from_str(&error))?;
    Ok(language.code.as_str())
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
    fn sheet_properties_keep_workbook_indices_and_visibility() {
        let mut model = Model::new("Workbook", "en", "UTC", "en").unwrap();
        model.new_sheet().unwrap();
        model.new_sheet().unwrap();
        model.inner.rename_sheet(1, "Hidden").unwrap();
        model.inner.rename_sheet(2, "Visible").unwrap();
        model.inner.hide_sheet(1).unwrap();

        assert_eq!(model.sheet_count(), 3);
        assert_eq!(model.sheet_name(1).unwrap(), "Hidden");
        assert!(!model.sheet_is_visible(1).unwrap());
        assert_eq!(model.sheet_name(2).unwrap(), "Visible");
        assert!(model.sheet_is_visible(2).unwrap());

        let expected = Some("Invalid sheet index: 3".to_owned());
        assert_eq!(model.sheet_name(3).unwrap_err().as_string(), expected);
        assert_eq!(model.sheet_is_visible(3).unwrap_err().as_string(), expected);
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
    fn fractional_resize_waits_for_drawable_pixels() {
        let mut renderer = renderer();
        let mut model = Model::new("Workbook", "en", "UTC", "en").unwrap();
        for (width, height) in [(0.5, 80.0), (200.0, 0.5)] {
            renderer.resize(width, height, 1.0).unwrap();
            renderer.render(&model, 1, 0).unwrap();
            renderer.render_view(&mut model, 1, 0).unwrap();
            assert!(renderer.active_view.is_none());
            assert!(renderer.session.committed_frame().is_none());
        }
        renderer.resize(200.0, 80.0, 1.0).unwrap();
        renderer.render_view(&mut model, 1, 0).unwrap();
        assert!(renderer.active_view.is_some());
        assert!(renderer.session.committed_frame().is_some());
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

    #[wasm_bindgen_test]
    fn interactive_draw_imports_a_direct_scroll_origin_change() {
        let mut renderer = renderer();
        let mut model = Model::new("Workbook", "en", "UTC", "en").unwrap();
        renderer.render_view(&mut model, 1, 0).unwrap();
        renderer.scroll_by(&mut model, 1, 0, 3.0, 5.0).unwrap();

        model.set_top_left_visible_cell(20, 1).unwrap();
        renderer.render_view(&mut model, 1, 0).unwrap();
        let position = renderer.session.committed_frame().unwrap().viewport.scroll;
        assert_eq!(position.first_cell, CellCoord { row: 20, col: 1 });
        assert_eq!((position.offset_x, position.offset_y), (3, 0));
    }

    #[wasm_bindgen_test]
    fn interactive_input_draws_a_direct_scroll_origin_change() {
        let mut renderer = renderer();
        let mut model = Model::new("Workbook", "en", "UTC", "en").unwrap();
        renderer.render_view(&mut model, 1, 0).unwrap();

        model.set_top_left_visible_cell(20, 3).unwrap();
        renderer.scroll_by(&mut model, 1, 0, 0.0, 0.0).unwrap();
        assert_eq!(
            renderer.session.scroll_origin(),
            Some(CellCoord { row: 20, col: 3 })
        );
    }

    #[wasm_bindgen_test]
    fn interactive_resize_normalizes_a_direct_scroll_origin_change() {
        let mut renderer = renderer();
        let mut model = Model::new("Workbook", "en", "UTC", "en").unwrap();
        renderer.render_view(&mut model, 1, 0).unwrap();

        model.set_top_left_visible_cell(1_048_576, 16_384).unwrap();
        renderer.resize(480.0, 330.0, 1.0).unwrap();
        renderer.render_view(&mut model, 1, 0).unwrap();
        let frame = renderer.session.committed_frame().unwrap();
        let origin = frame.viewport.scroll.first_cell;
        assert!(origin.row > 1_048_500 && origin.col > 16_300);
        assert!(origin.row < 1_048_576 && origin.col < 16_384);
        assert_eq!(
            (model.top_row(), model.left_column()),
            (origin.row, origin.col)
        );
    }

    #[wasm_bindgen_test]
    fn interactive_view_scrolls_past_hidden_cells_and_restores_the_pane() {
        let mut renderer = renderer();
        let mut model = Model::new("Workbook", "en", "UTC", "en").unwrap();
        model.inner.set_frozen_rows_count(0, 1).unwrap();
        model.inner.set_frozen_columns_count(0, 1).unwrap();
        model.inner.set_rows_hidden(0, 3, 3, true).unwrap();
        model.inner.set_columns_hidden(0, 3, 3, true).unwrap();
        model.new_sheet().unwrap();
        model.set_selected_sheet(0).unwrap();
        renderer.render_view(&mut model, 1, 0).unwrap();
        let (_, pane) = renderer.active_view.unwrap();
        let rect = renderer.session.scroll_pane_rect().unwrap();
        assert_eq!((pane.width, pane.height), (rect.width, rect.height));
        let selection = model.inner.get_selected_cell();
        let dx = model.inner.get_column_width(0, 2).unwrap().round() + 3.0;
        let dy = model.inner.get_row_height(0, 2).unwrap().round() + 5.0;
        renderer.scroll_by(&mut model, 1, 0, dx, dy).unwrap();
        let position = renderer.session.committed_frame().unwrap().viewport.scroll;
        assert_eq!(position.first_cell, CellCoord { row: 4, col: 4 });
        assert_eq!((position.offset_x, position.offset_y), (3, 5));
        assert_eq!(model.inner.get_selected_cell(), selection);

        model.set_selected_sheet(1).unwrap();
        renderer.render_view(&mut model, 1, 0).unwrap();
        assert_ne!(
            renderer.session.committed_frame().unwrap().viewport.scroll,
            position
        );
        model.set_selected_sheet(0).unwrap();
        renderer.resize(480.0, 330.0, 1.25).unwrap();
        renderer.render_view(&mut model, 1, 0).unwrap();
        assert_eq!(
            renderer.session.committed_frame().unwrap().viewport.scroll,
            position
        );

        let mut new_model = Model::new("New", "en", "UTC", "en").unwrap();
        renderer.render_view(&mut new_model, 2, 0).unwrap();
        assert_eq!(
            renderer
                .session
                .committed_frame()
                .unwrap()
                .viewport
                .scroll
                .first_cell,
            CellCoord { row: 1, col: 1 }
        );
    }
}
