//! Draw workbook views and apply interactive input.

use iron_canvas::{
    CanvasSession, OverlayState, RenderError, RenderOutcome, RenderRequest, RevisionToken,
    SelectionSnapshot, SheetRef,
};
use iron_canvas_canvas2d::Canvas2dSceneBackend;
use iron_canvas_core::{CanvasMetrics, CanvasSize, CanvasTheme, CellCoord};
use iron_canvas_ironcalc::{SheetIndex, WorksheetViewport};
use iron_canvas_navigation::{
    DispatchOutcome, GridCommand, GridInput, KeyInput, NavigationController, NavigationModifiers,
    Pane, SelectionReveal, SheetId, ViewIdentity, ViewSnapshot,
};
use wasm_bindgen::prelude::*;
use web_sys::{HtmlCanvasElement, KeyboardEvent};

use crate::{Model, js_error};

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
        let metrics = CanvasMetrics::new(CanvasSize { w: 0.0, h: 0.0 }, 1.0).map_err(js_error)?;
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
        .map_err(js_error)?;
        if metrics != self.metrics {
            // The new backend clears the target. Drop the frame queries for the old target.
            let canvas = self.session.backend().canvas().clone();
            let mut session = CanvasSession::new(Canvas2dSceneBackend::new(canvas, metrics)?);
            session.set_show_headers(self.session.show_headers());
            self.session = session;
            self.metrics = metrics;
        }
        Ok(())
    }

    /// Set whether the next render draws row and column headers. The default is true.
    #[wasm_bindgen(js_name = "setShowHeaders")]
    pub fn set_show_headers(&mut self, show: bool) {
        self.session.set_show_headers(show);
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

    /// Draw the cell-aligned model view. Read the first cell and active cell
    /// from the model. Use zero pixel offsets.
    ///
    /// Change the workbook ID when you replace the model. Increase the revision
    /// after a change to workbook contents.
    pub fn render(
        &mut self,
        model: &Model,
        workbook_id: u64,
        revision: u64,
    ) -> Result<(), JsValue> {
        self.draw_model_view(
            model,
            RevisionToken {
                workbook_id,
                revision,
            },
        )
        .map(|_| ())
    }

    /// Draw the interactive view with the controller's scroll position and selection.
    /// Restore the saved position when the selected sheet changes.
    #[wasm_bindgen(js_name = "renderView")]
    pub fn render_view(
        &mut self,
        model: &mut Model,
        workbook_id: u64,
        revision: u64,
    ) -> Result<(), JsValue> {
        if let Some((identity, _)) = self.prepare_view(model, workbook_id)? {
            let view = self.navigation.view_state(model.user_model(), identity);
            self.draw_with_snapshot(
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
            .user_model()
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
                .scrollable_pane(model.user_model(), SheetIndex::new(sheet), width, height)
                .map_err(js_error)?,
        );
        let previous = self.active_view;
        if previous.map(|(identity, _)| identity) != Some(identity) {
            if previous.is_some_and(|(identity, _)| identity.workbook_id != workbook_id) {
                self.navigation.reset();
                self.active_view = None;
            }
            self.navigation
                .attach_primary(model.user_model_mut(), identity, pane)
                .map_err(js_error)?;
        } else {
            let view = model.user_model().get_selected_view();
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
                    .sync(model.user_model(), identity, pane)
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
                    .resize(model.user_model_mut(), identity, pane)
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
            .dispatch_default(model.user_model_mut(), identity, pane, input)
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
                    self.draw_with_snapshot(model, revision, update.view)?;
                }
                update.result.map_err(js_error)?;
                Ok(true)
            }
        }
    }

    fn draw_model_view(
        &mut self,
        model: &Model,
        revision: RevisionToken,
    ) -> Result<Option<RenderOutcome>, JsValue> {
        self.draw_with_snapshot(model, revision, None)
    }

    fn draw_with_snapshot(
        &mut self,
        model: &Model,
        revision: RevisionToken,
        snapshot: Option<ViewSnapshot>,
    ) -> Result<Option<RenderOutcome>, JsValue> {
        let Some((width, height)) = self.drawable_extent() else {
            return Ok(None);
        };

        let workbook = model.user_model();
        let view = workbook.get_selected_view();
        let sheet = SheetIndex::new(view.sheet);
        let sheet_ref = SheetRef::new(revision.workbook_id, sheet);
        let selection = match snapshot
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
        if let Some(view) = snapshot {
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
            .map_err(|error| match error {
                RenderError::Backend(value) => value,
                error => JsValue::from_str(&format!("{error:?}")),
            })
    }
}

#[cfg(all(test, target_arch = "wasm32"))]
mod tests;
