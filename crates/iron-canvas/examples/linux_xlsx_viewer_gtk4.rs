#[cfg(target_os = "linux")]
use std::{cell::RefCell, env, path::Path, process, rc::Rc};

#[cfg(target_os = "linux")]
use gtk4::{
    Application, ApplicationWindow, DrawingArea, EventControllerKey, EventControllerScroll,
    GestureClick, Label, Notebook, PositionType, gdk, glib, prelude::*,
};

#[cfg(target_os = "linux")]
use iron_canvas::{CanvasSession, RenderRequest, RevisionToken, SelectionSnapshot};

#[cfg(target_os = "linux")]
use iron_canvas_core::{CanvasTheme, CellCoord};

#[cfg(target_os = "linux")]
use iron_canvas_ironcalc::{SheetId, SheetIndex, WorksheetViewport};

#[cfg(target_os = "linux")]
use iron_canvas_navigation::{
    DispatchOutcome, GridCommand, GridInput, GridUpdate, KeyBinding, KeyInput,
    NavigationController, NavigationModifiers, Pane, SelectionReveal, ViewIdentity,
};

#[cfg(target_os = "linux")]
use iron_canvas_native::NativeSceneBackend;

#[cfg(target_os = "linux")]
use ironcalc::import::load_from_xlsx;

#[cfg(target_os = "linux")]
use ironcalc_base::UserModel;

#[cfg(target_os = "linux")]
struct ViewerState {
    workbook: UserModel<'static>,
    sheets: Vec<(SheetIndex, String)>,
    session: CanvasSession<NativeSceneBackend>,
    request: RenderRequest,
    navigation: NavigationController,
    active_view: Option<(ViewIdentity, Pane)>,
}

#[cfg(target_os = "linux")]
impl ViewerState {
    fn new(workbook: UserModel<'static>) -> Result<Self, gtk4::cairo::Error> {
        let properties = workbook.get_worksheets_properties();
        let sheets = properties
            .into_iter()
            .enumerate()
            .filter(|(_, sheet)| sheet.state == "visible")
            .map(|(index, sheet)| (SheetIndex::new(index as u32), sheet.name))
            .collect::<Vec<_>>();
        let first_sheet = sheets
            .first()
            .map_or(SheetIndex::new(0), |(index, _)| *index);
        Ok(Self {
            workbook,
            sheets,
            session: CanvasSession::new(NativeSceneBackend::new(1.0)?),
            request: RenderRequest {
                sheet: first_sheet,
                revision: RevisionToken {
                    workbook_id: 1,
                    revision: 1,
                },
                viewport: WorksheetViewport::aligned(CellCoord { row: 1, col: 1 }, 900, 620),
                theme: CanvasTheme::light(),
                overlays: Default::default(),
            },
            navigation: NavigationController::default(),
            active_view: None,
        })
    }

    fn prepare_view(
        &mut self,
        sheet: SheetIndex,
        width: i32,
        height: i32,
    ) -> Result<(ViewIdentity, Pane), String> {
        let worksheet = self.workbook.get_model().workbook.worksheet(sheet.get())?;
        let identity = ViewIdentity {
            workbook_id: self.request.revision.workbook_id,
            view_id: 0,
            sheet_id: SheetId::new(worksheet.sheet_id),
        };
        let pane =
            Pane::from(
                self.session
                    .scrollable_pane(&self.workbook, sheet, width, height)?,
            );
        if self.workbook.get_selected_sheet() != sheet.get() {
            self.workbook.set_selected_sheet(sheet.get())?;
        }
        if self.active_view.map(|(identity, _)| identity) != Some(identity) {
            self.navigation
                .attach_primary(&mut self.workbook, identity, pane)
                .map_err(|error| error.to_string())?;
        } else if self.active_view != Some((identity, pane)) {
            self.navigation
                .resize(&mut self.workbook, identity, pane)
                .map_err(|error| error.to_string())?;
        }
        self.active_view = Some((identity, pane));
        Ok((identity, pane))
    }

    fn dispatch(
        &mut self,
        sheet: SheetIndex,
        width: i32,
        height: i32,
        input: GridInput<'_>,
    ) -> Result<Option<GridUpdate>, String> {
        let (identity, pane) = self.prepare_view(sheet, width, height)?;
        let outcome = self.navigation.dispatch(
            &mut self.workbook,
            identity,
            pane,
            input,
            viewer_key_binding,
        );
        match outcome {
            DispatchOutcome::Handled(update) => Ok(Some(update)),
            DispatchOutcome::Unhandled => Ok(None),
            DispatchOutcome::Host(action) => match action {},
        }
    }
}

#[cfg(target_os = "linux")]
fn main() {
    let Some(path) = env::args_os().nth(1) else {
        eprintln!(
            "Usage: cargo run -p iron-canvas --example linux_xlsx_viewer_gtk4 -- <file.xlsx>"
        );
        process::exit(2);
    };
    let path = Path::new(&path);
    let workbook_path = path.to_string_lossy();
    let workbook = match load_from_xlsx(&workbook_path, "en", "UTC", "en") {
        Ok(workbook) => UserModel::from_model(workbook),
        Err(error) => {
            eprintln!("Could not open {}: {error}", path.display());
            process::exit(1);
        }
    };
    let state = match ViewerState::new(workbook) {
        Ok(state) => Rc::new(RefCell::new(state)),
        Err(error) => {
            eprintln!("Could not initialize the Cairo renderer: {error}");
            process::exit(1);
        }
    };

    let application = Application::builder()
        .application_id("org.ironcanvas.XlsxViewer")
        .build();
    let workbook_name = path
        .file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned();
    application.connect_activate(move |application| {
        build_window(application, state.clone(), &workbook_name);
    });

    // The workbook path is handled above. Do not let GTK parse it as an
    // application option or attempt to open it as a second application file.
    let program = env::args()
        .next()
        .unwrap_or_else(|| String::from("linux_xlsx_viewer_gtk4"));
    let _ = application.run_with_args(&[program.as_str()]);
}

#[cfg(target_os = "linux")]
fn build_window(application: &Application, state: Rc<RefCell<ViewerState>>, workbook_name: &str) {
    let window = ApplicationWindow::builder()
        .application(application)
        .title(format!("Iron Canvas — {workbook_name}"))
        .default_width(1050)
        .default_height(720)
        .build();

    let notebook = Notebook::new();
    notebook.set_tab_pos(PositionType::Bottom);
    notebook.set_scrollable(true);
    notebook.set_show_border(false);
    notebook.set_vexpand(true);
    notebook.set_hexpand(true);

    let sheets = state.borrow().sheets.clone();
    for (sheet_index, sheet_name) in &sheets {
        let sheet_index = *sheet_index;
        let drawing_area = DrawingArea::new();
        drawing_area.set_content_width(900);
        drawing_area.set_content_height(620);
        drawing_area.set_hexpand(true);
        drawing_area.set_vexpand(true);
        drawing_area.set_focusable(true);
        let click = GestureClick::new();
        click.connect_pressed(|gesture, _, _, _| {
            if let Some(widget) = gesture.widget() {
                widget.grab_focus();
            }
        });
        drawing_area.add_controller(click);

        let draw_state = state.clone();
        drawing_area.set_draw_func(move |_area, context, width, height| {
            if let Ok(mut state) = draw_state.try_borrow_mut() {
                draw_frame(&mut state, sheet_index, context, width, height);
            }
        });

        let scroll = EventControllerScroll::new(gtk4::EventControllerScrollFlags::BOTH_AXES);
        let scroll_state = state.clone();
        scroll.connect_scroll(move |controller, mut dx, mut dy| {
            if controller
                .current_event_state()
                .contains(gdk::ModifierType::SHIFT_MASK)
            {
                if dx == 0.0 {
                    dx = dy;
                }
                dy = 0.0;
            }
            // GDK uses surface pixels for a trackpad and steps for a wheel.
            let scale = if controller.unit() == gdk::ScrollUnit::Wheel {
                48.0
            } else {
                1.0
            };
            let input = GridInput::Command(GridCommand::Scroll {
                dx: dx * scale,
                dy: dy * scale,
            });
            dispatch_input(&scroll_state, controller, sheet_index, input)
        });
        drawing_area.add_controller(scroll);

        let keys = EventControllerKey::new();
        let key_state = state.clone();
        keys.connect_key_pressed(move |controller, key, _, modifiers| {
            let Some(name) = key.name() else {
                return glib::Propagation::Proceed;
            };
            let key = match name.as_str() {
                "Left" => "ArrowLeft",
                "Right" => "ArrowRight",
                "Up" => "ArrowUp",
                "Down" => "ArrowDown",
                "Page_Up" | "Prior" => "PageUp",
                "Page_Down" | "Next" => "PageDown",
                "Return" => "Enter",
                "space" => " ",
                "Tab" | "ISO_Left_Tab" => return glib::Propagation::Proceed,
                _ => name.as_str(),
            };
            dispatch_input(
                &key_state,
                controller,
                sheet_index,
                GridInput::Key(KeyInput {
                    key,
                    modifiers: NavigationModifiers {
                        primary: modifiers.contains(gdk::ModifierType::CONTROL_MASK),
                        shift: modifiers.contains(gdk::ModifierType::SHIFT_MASK),
                        alt: modifiers.contains(gdk::ModifierType::ALT_MASK),
                        alt_graph: false,
                    },
                }),
            )
        });
        drawing_area.add_controller(keys);

        notebook.append_page(&drawing_area, Some(&Label::new(Some(sheet_name))));
    }

    let active = state.borrow().request.sheet;
    notebook.set_current_page(
        sheets
            .iter()
            .position(|(sheet, _)| *sheet == active)
            .map(|page| page as u32),
    );

    window.set_child(Some(&notebook));
    window.present();
}

#[cfg(target_os = "linux")]
fn viewer_key_binding(key: KeyInput<'_>) -> KeyBinding<std::convert::Infallible> {
    if key.key == "F4" && key.modifiers == NavigationModifiers::default() {
        let cell = CellCoord { row: 1, col: 1 };
        return KeyBinding::Grid(GridCommand::Select {
            anchor: cell,
            focus: cell,
            reveal: SelectionReveal::RevealFocus,
        });
    }
    KeyBinding::UseDefault
}

#[cfg(target_os = "linux")]
fn dispatch_input(
    state: &RefCell<ViewerState>,
    controller: &impl IsA<gtk4::EventController>,
    sheet: SheetIndex,
    input: GridInput<'_>,
) -> glib::Propagation {
    let Some(area) = controller.widget() else {
        return glib::Propagation::Proceed;
    };
    let Ok(mut state) = state.try_borrow_mut() else {
        return glib::Propagation::Proceed;
    };
    match state.dispatch(sheet, area.width(), area.height(), input) {
        Ok(Some(update)) => {
            if update.selection_changed || update.viewport_changed {
                area.queue_draw();
            }
            if let Err(error) = update.result {
                eprintln!("Could not apply grid input: {error}");
            }
            glib::Propagation::Stop
        }
        Ok(None) => glib::Propagation::Proceed,
        Err(error) => {
            eprintln!("Could not prepare grid input: {error}");
            glib::Propagation::Proceed
        }
    }
}

#[cfg(target_os = "linux")]
fn draw_frame(
    state: &mut ViewerState,
    sheet: SheetIndex,
    context: &gtk4::cairo::Context,
    width: i32,
    height: i32,
) {
    if width <= 0 || height <= 0 {
        return;
    }

    let (identity, _) = match state.prepare_view(sheet, width, height) {
        Ok(view) => view,
        Err(error) => {
            draw_message(
                context,
                &format!("Could not prepare worksheet view: {error}"),
            );
            return;
        }
    };
    let Some(view) = state.navigation.view_state(&state.workbook, identity) else {
        return;
    };
    state.request.sheet = sheet;
    state.request.viewport = WorksheetViewport {
        scroll: view.position,
        width,
        height,
    };
    state.request.overlays.selection_snapshot = view.selection.and_then(|selection| {
        SelectionSnapshot::for_single_area(
            state.request.sheet_ref(),
            state.request.revision.revision,
            selection.range,
            selection.active_cell,
        )
        .ok()
    });
    let ViewerState {
        workbook,
        session,
        request,
        ..
    } = state;
    match session.render(workbook, request) {
        Ok(outcome) => eprintln!(
            "sheet={} extended_style_reads={}",
            outcome.sheet, outcome.extended_style_reads,
        ),
        Err(error) => {
            draw_message(context, &format!("Could not render worksheet: {error}"));
            return;
        }
    }

    if let Some(surface) = session.backend().surface() {
        if let Err(error) = context.set_source_surface(surface, 0.0, 0.0) {
            draw_message(context, &format!("Could not display worksheet: {error}"));
            return;
        }
        if let Err(error) = context.paint() {
            draw_message(context, &format!("Could not display worksheet: {error}"));
        }
    }
}

#[cfg(target_os = "linux")]
fn draw_message(context: &gtk4::cairo::Context, message: &str) {
    context.set_source_rgb(0.75, 0.0, 0.0);
    context.move_to(12.0, 24.0);
    let _ = context.show_text(message);
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn tab_return_prepares_current_content() {
        let mut workbook = UserModel::new_empty("tabs", "en", "UTC", "en").unwrap();
        workbook.new_sheet().unwrap();
        workbook.new_sheet().unwrap();
        workbook.hide_sheet(1).unwrap();
        for sheet in [0, 2] {
            workbook
                .set_user_input(sheet, 1, 1, &format!("sheet {sheet}"))
                .unwrap();
        }
        let mut state = ViewerState::new(workbook).unwrap();
        assert_eq!(
            state
                .sheets
                .iter()
                .map(|(index, _)| index.get())
                .collect::<Vec<_>>(),
            vec![0, 2]
        );
        let surface =
            gtk4::cairo::ImageSurface::create(gtk4::cairo::Format::ARgb32, 900, 620).unwrap();
        let context = gtk4::cairo::Context::new(&surface).unwrap();
        for sheet in [0, 2, 0] {
            draw_frame(&mut state, SheetIndex::new(sheet), &context, 900, 620);
            let frame = state.session.committed_frame().unwrap();
            assert_eq!(frame.sheet, SheetIndex::new(sheet));
            assert!(frame.worksheet.cell_count() > 0);
        }
    }

    #[test]
    fn grid_input_restores_fractional_scroll_after_a_tab_switch() {
        let mut workbook = UserModel::new_empty("input", "en", "UTC", "en").unwrap();
        workbook.set_frozen_rows_count(0, 1).unwrap();
        workbook.set_frozen_columns_count(0, 1).unwrap();
        workbook.set_rows_hidden(0, 3, 3, true).unwrap();
        workbook.set_columns_hidden(0, 3, 3, true).unwrap();
        workbook.new_sheet().unwrap();
        let mut state = ViewerState::new(workbook).unwrap();
        let first = SheetIndex::new(0);
        let second = SheetIndex::new(1);
        let surface =
            gtk4::cairo::ImageSurface::create(gtk4::cairo::Format::ARgb32, 420, 280).unwrap();
        let context = gtk4::cairo::Context::new(&surface).unwrap();
        draw_frame(&mut state, first, &context, 420, 280);
        let (_, pane) = state.active_view.unwrap();
        let rect = state.session.scroll_pane_rect().unwrap();
        assert_eq!((pane.width, pane.height), (rect.width, rect.height));

        let dx = state.workbook.get_column_width(0, 2).unwrap().round() + 3.0;
        let dy = state.workbook.get_row_height(0, 2).unwrap().round() + 5.0;
        let input = GridInput::Command(GridCommand::Scroll { dx, dy });
        let update = state.dispatch(first, 420, 280, input).unwrap().unwrap();
        assert!(update.result.is_ok() && update.viewport_changed);
        assert!(!update.selection_changed);
        let position = update.view.unwrap().position;
        assert_eq!(position.first_cell, CellCoord { row: 4, col: 4 });
        assert_eq!((position.offset_x, position.offset_y), (3, 5));

        draw_frame(&mut state, second, &context, 420, 280);
        assert_ne!(
            state.session.committed_frame().unwrap().viewport.scroll,
            position
        );
        draw_frame(&mut state, first, &context, 360, 200);
        assert_eq!(
            state.session.committed_frame().unwrap().viewport.scroll,
            position
        );
    }

    #[test]
    fn viewer_uses_a_shared_key_and_its_own_shortcut() {
        let workbook = UserModel::new_empty("keys", "en", "UTC", "en").unwrap();
        let mut state = ViewerState::new(workbook).unwrap();
        for (key, row) in [("ArrowDown", 2), ("F4", 1)] {
            let input = GridInput::Key(KeyInput {
                key,
                modifiers: NavigationModifiers::default(),
            });
            let update = state
                .dispatch(SheetIndex::new(0), 420, 280, input)
                .unwrap()
                .unwrap();
            assert!(update.result.is_ok() && update.selection_changed);
            assert_eq!(state.workbook.get_selected_cell(), (0, row, 1));
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("The linux_xlsx_viewer_gtk4 example is only available on Linux.");
}
