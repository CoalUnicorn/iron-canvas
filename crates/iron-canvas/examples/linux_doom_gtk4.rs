#[cfg(target_os = "linux")]
fn main() {
    if let Err(error) = linux::run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("The linux_doom_gtk4 example runs on Linux.");
}

#[cfg(target_os = "linux")]
mod linux {
    use std::{cell::RefCell, collections::HashMap, env, fs, path::Path, rc::Rc};

    use gtk4::{
        Application, ApplicationWindow, DrawingArea, EventControllerKey, Label, Orientation,
        PropagationPhase, cairo, gdk, gio, glib, prelude::*,
    };
    use iron_canvas::{CanvasSession, RenderRequest, RevisionToken, SheetIndex};
    use iron_canvas_core::{CanvasTheme, CellCoord};
    use iron_canvas_ironcalc::{LAST_COLUMN, LAST_ROW, WorksheetViewport};
    use iron_canvas_native::NativeSceneBackend;
    use ironcalc::import::load_from_xlsx_bytes;
    use ironcalc_base::{
        Model, UserModel,
        cell::CellValue,
        cf_types::{CfRule, Cfvo},
        expressions::{
            lexer::{Lexer, LexerMode},
            token::TokenType,
            types::Area,
        },
        language::get_language,
        locale::get_locale,
    };

    const WORKBOOK_FILE: &str = "Doom.cf-formula.xlsx";
    const SCREEN_ROWS: i32 = 62;
    const SCREEN_COLUMNS: i32 = 101;
    const ACTION_KEYS: [(char, &str); 8] = [
        ('w', "Forward"),
        ('s', "Backward"),
        ('a', "StrafeLeft"),
        ('d', "StrafeRight"),
        ('e', "TLeft"),
        ('q', "TRight"),
        (' ', "Shoot"),
        ('r', "Reload"),
    ];

    fn action_name(key: gdk::Key, modifiers: gdk::ModifierType) -> Option<&'static str> {
        if modifiers.intersects(
            gdk::ModifierType::CONTROL_MASK
                | gdk::ModifierType::ALT_MASK
                | gdk::ModifierType::SUPER_MASK
                | gdk::ModifierType::META_MASK,
        ) {
            return None;
        }
        let key = key.to_unicode()?.to_ascii_lowercase();
        ACTION_KEYS
            .iter()
            .find_map(|&(binding, name)| (key == binding).then_some(name))
    }

    struct ActionRanges {
        new_position: Area,
        sources: HashMap<&'static str, Area>,
    }

    impl ActionRanges {
        fn read(workbook: &UserModel<'_>, displacements: u32) -> Result<Self, String> {
            let names = workbook.get_defined_name_list();
            let locale = get_locale(&workbook.get_locale())?;
            let language = get_language(&workbook.get_language())?;
            let resolve = |name: &str| {
                let (_, _, formula) = names
                    .iter()
                    .find(|(defined, scope, _)| {
                        scope.is_none() && defined.eq_ignore_ascii_case(name)
                    })
                    .ok_or_else(|| format!("Missing workbook name {name}."))?;
                let formula = formula.trim();
                let mut lexer = Lexer::new(
                    formula.strip_prefix('=').unwrap_or(formula),
                    LexerMode::A1,
                    locale,
                    language,
                );
                let invalid = || {
                    format!("The name {name} needs a fixed, single-column range on Displacements.")
                };
                // Read one complete range so a formula or a list of ranges
                // cannot supply part of the paste area.
                let TokenType::Range {
                    sheet: Some(sheet),
                    left,
                    right,
                } = lexer.next_token()
                else {
                    return Err(invalid());
                };
                let first = left.row.min(right.row);
                let last = left.row.max(right.row);
                if lexer.next_token() != TokenType::EOF
                    || !sheet.eq_ignore_ascii_case("Displacements")
                    || !(left.absolute_row
                        && right.absolute_row
                        && left.absolute_column
                        && right.absolute_column)
                    || left.column != right.column
                    || !(1..=LAST_COLUMN).contains(&left.column)
                    || first < 1
                    || last > LAST_ROW
                    || (first == 1 && last == LAST_ROW)
                {
                    return Err(invalid());
                }
                Ok(Area {
                    sheet: displacements,
                    row: first,
                    column: left.column,
                    width: 1,
                    height: last - first + 1,
                })
            };

            let new_position = resolve("NewPosition")?;
            let mut sources = HashMap::new();
            for (_, name) in ACTION_KEYS {
                let area = resolve(name)?;
                if area.height != new_position.height {
                    return Err(format!(
                        "The ranges {name} and NewPosition need the same height."
                    ));
                }
                sources.insert(name, area);
            }
            Ok(Self {
                new_position,
                sources,
            })
        }
    }

    struct Game {
        workbook: UserModel<'static>,
        actions: ActionRanges,
        session: CanvasSession<NativeSceneBackend>,
        request: RenderRequest,
    }

    impl Game {
        fn open(path: &Path) -> Result<Self, String> {
            let bytes =
                fs::read(path).map_err(|error| format!("Could not read the file. {error}"))?;
            let mut workbook = load_from_xlsx_bytes(&bytes, WORKBOOK_FILE, "en", "UTC")
                .map_err(|error| error.to_string())?;
            let sheet_index = |name| {
                workbook
                    .worksheets
                    .iter()
                    .position(|sheet| sheet.name == name)
                    .map(|index| index as u32)
                    .ok_or_else(|| format!("The workbook has no {name} sheet."))
            };
            let screen = SheetIndex::new(sheet_index("Screen")?);
            let displacements = sheet_index("Displacements")?;

            // The engine scans the full range on each recalculation. Limit this
            // rule to the game screen before the model calculates its first frame.
            // Formula thresholds give the same colour for a cell in either range.
            let screen_sheet = workbook.worksheet_mut(screen.get())?;
            for rule in &mut screen_sheet.conditional_formatting {
                if rule.range == "A1:CW1048576"
                    && let CfRule::ColorScale { thresholds } = &rule.cf_rule
                    && thresholds
                        .iter()
                        .all(|stop| matches!(stop.cfvo, Cfvo::Formula(_)))
                {
                    rule.range = format!("A1:CW{SCREEN_ROWS}");
                }
            }

            let mut workbook = UserModel::from_model(Model::from_workbook(workbook, "en")?);
            let actions = ActionRanges::read(&workbook, displacements)?;
            workbook.evaluate();
            // The paste operation needs the selected cell inside its target
            // range. The render request specifies Screen separately.
            let target = &actions.new_position;
            workbook.set_selected_sheet(target.sheet)?;
            workbook.set_selected_cell(target.row, target.column)?;

            let backend = NativeSceneBackend::new(1.0).map_err(|error| error.to_string())?;
            let mut session = CanvasSession::new(backend);
            let mut width = 0;
            for column in 1..=SCREEN_COLUMNS {
                width += workbook.get_column_width(screen.get(), column)?.round() as i32;
            }
            let mut height = 0;
            for row in 1..=SCREEN_ROWS {
                height += workbook.get_row_height(screen.get(), row)?.round() as i32;
            }
            // Give the headers space on the render surface. Present only the
            // worksheet area in GTK.
            let pane = session.scrollable_pane(&workbook, screen, width, height)?;
            let viewport = WorksheetViewport::aligned(
                CellCoord { row: 1, col: 1 },
                width + (width - pane.width),
                height + (height - pane.height),
            );
            Ok(Self {
                workbook,
                actions,
                session,
                request: RenderRequest {
                    sheet: screen,
                    revision: RevisionToken {
                        workbook_id: 1,
                        revision: 1,
                    },
                    viewport,
                    theme: CanvasTheme::light(),
                    overlays: Default::default(),
                },
            })
        }

        fn apply_action(&mut self, name: &str) -> Result<(), String> {
            let source = self
                .actions
                .sources
                .get(name)
                .ok_or_else(|| format!("Unknown action {name}."))?;
            // Read all results before changing NewPosition. The source
            // formulas read NewPosition when the workbook recalculates.
            let mut paste = String::new();
            for row in source.row..source.row + source.height {
                let value = self.workbook.get_model().get_cell_value_by_index(
                    source.sheet,
                    row,
                    source.column,
                )?;
                match value {
                    CellValue::Number(value) if value.is_finite() => {
                        paste.push_str(&value.to_string());
                    }
                    // The stats row contains numbers with semicolons between
                    // them. Copy it as text in one field of the paste.
                    CellValue::String(value)
                        if value.contains(';') && !value.contains(['\t', '\n', '\r', '"']) =>
                    {
                        paste.push('\'');
                        paste.push_str(&value);
                    }
                    _ => {
                        return Err(format!("Invalid value in {name} at row {row}."));
                    }
                }
                paste.push('\n');
            }

            // One paste writes the range and runs one recalculation.
            self.workbook
                .paste_csv_string(&self.actions.new_position, &paste)?;
            self.request.revision.revision += 1;
            Ok(())
        }

        fn draw(
            &mut self,
            context: &cairo::Context,
            width: i32,
            height: i32,
        ) -> Result<(), String> {
            self.session
                .render(&self.workbook, &self.request)
                .map_err(|error| error.to_string())?;
            let screen = self.session.scroll_pane_rect().ok_or("No screen area.")?;
            let surface = self.session.backend().surface().ok_or("No screen image.")?;
            if width <= 0 || height <= 0 || screen.width <= 0 || screen.height <= 0 {
                return Ok(());
            }
            let screen_width = f64::from(screen.width);
            let screen_height = f64::from(screen.height);
            let scale = (f64::from(width) / screen_width).min(f64::from(height) / screen_height);
            context.set_source_rgb(0.0, 0.0, 0.0);
            context.paint().map_err(|error| error.to_string())?;
            context.translate(
                (f64::from(width) - screen_width * scale) / 2.0,
                (f64::from(height) - screen_height * scale) / 2.0,
            );
            context.scale(scale, scale);
            context.rectangle(0.0, 0.0, screen_width, screen_height);
            context.clip();
            context
                .set_source_surface(surface, -f64::from(screen.left()), -f64::from(screen.top()))
                .map_err(|error| error.to_string())?;
            context.source().set_filter(cairo::Filter::Nearest);
            context.paint().map_err(|error| error.to_string())
        }
    }

    pub(super) fn run() -> Result<(), String> {
        let path = env::args_os()
            .nth(1)
            .unwrap_or_else(|| WORKBOOK_FILE.into());
        let path = Path::new(&path);
        let game = Game::open(path)
            .map_err(|error| format!("Could not open {}. {error}", path.display()))?;
        let game = Rc::new(RefCell::new(game));
        let application = Application::builder()
            .application_id("org.ironcanvas.Doom")
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build();
        application.connect_activate(move |application| {
            let screen = DrawingArea::builder()
                .hexpand(true)
                .vexpand(true)
                .focusable(true)
                .build();
            let controls = Label::new(Some(
                "WASD Move     Q Turn right     E Turn left     Space Shoot     R Reload",
            ));
            let content = gtk4::Box::new(Orientation::Vertical, 6);
            content.append(&screen);
            content.append(&controls);
            let window = ApplicationWindow::builder()
                .application(application)
                .title("Iron Canvas — Doom")
                .default_width(1100)
                .default_height(730)
                .child(&content)
                .focus_widget(&screen)
                .build();

            let draw_game = Rc::clone(&game);
            screen.set_draw_func(move |_, context, width, height| {
                if let Err(error) = draw_game.borrow_mut().draw(context, width, height) {
                    eprintln!("Could not draw Screen. {error}");
                }
            });
            let keys = EventControllerKey::new();
            keys.set_propagation_phase(PropagationPhase::Capture);
            let key_game = Rc::clone(&game);
            keys.connect_key_pressed(move |_, key, _, modifiers| {
                let Some(name) = action_name(key, modifiers) else {
                    return glib::Propagation::Proceed;
                };
                match key_game.borrow_mut().apply_action(name) {
                    Ok(()) => screen.queue_draw(),
                    Err(error) => eprintln!("Could not apply the action. {error}"),
                }
                glib::Propagation::Stop
            });
            window.add_controller(keys);
            window.present();
        });

        // The example reads the path. Pass only the program name to GTK.
        let status = application.run_with_args(&["linux_doom_gtk4"]);
        if status != glib::ExitCode::SUCCESS {
            return Err(format!("GTK exited with status {}.", status.value()));
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn action_names_follow_moved_ranges_and_check_their_height() {
            let mut workbook = UserModel::new_empty("actions", "en", "UTC", "en").unwrap();
            workbook.rename_sheet(0, "Displacements").unwrap();
            workbook
                .new_defined_name("NewPosition", None, "Displacements!$X$70:$X$71")
                .unwrap();
            for (_, name) in ACTION_KEYS {
                workbook
                    .new_defined_name(name, None, "Displacements!$D$35:$D$36")
                    .unwrap();
            }
            let ranges = ActionRanges::read(&workbook, 0).unwrap();
            let source = &ranges.sources["Forward"];
            let target = &ranges.new_position;
            assert_eq!((source.row, source.column, source.height), (35, 4, 2));
            assert_eq!((target.row, target.column, target.height), (70, 24, 2));

            workbook
                .update_defined_name(
                    "Forward",
                    None,
                    "Forward",
                    None,
                    "Displacements!$D$35:$D$37",
                )
                .unwrap();
            let result = ActionRanges::read(&workbook, 0);
            assert_eq!(
                result.err().as_deref(),
                Some("The ranges Forward and NewPosition need the same height.")
            );
        }

        #[test]
        #[ignore = "requires Doom.cf-formula.xlsx in the repository root"]
        fn workbook_actions_copy_values_and_refresh_screen() {
            let path = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join(WORKBOOK_FILE);
            let mut game = Game::open(&path).unwrap();
            let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, 740, 460).unwrap();
            let draw = |game: &mut Game| {
                // Use a fresh context so each draw starts with the same clip and scale.
                let context = cairo::Context::new(&surface).unwrap();
                game.draw(&context, 740, 460).unwrap();
                let mut pixels = Vec::new();
                surface
                    .with_data(|data| pixels.extend_from_slice(data))
                    .unwrap();
                pixels
            };
            let first_frame = draw(&mut game);
            let sheet = game.actions.new_position.sheet;
            for (key, expected_action, column) in [
                (gdk::Key::q, "TRight", 11),
                (gdk::Key::E, "TLeft", 10),
                (gdk::Key::w, "Forward", 6),
                (gdk::Key::a, "StrafeLeft", 8),
                (gdk::Key::s, "Backward", 7),
                (gdk::Key::d, "StrafeRight", 9),
                (gdk::Key::space, "Shoot", 12),
                (gdk::Key::r, "Reload", 13),
            ] {
                let action = action_name(key, gdk::ModifierType::empty()).unwrap();
                assert_eq!(action, expected_action);
                let expected = (19..=24)
                    .map(|row| {
                        game.workbook
                            .get_model()
                            .get_cell_value_by_index(sheet, row, column)
                            .unwrap()
                    })
                    .collect::<Vec<_>>();
                game.apply_action(action).unwrap();
                let model = game.workbook.get_model();
                let actual = (19..=24)
                    .map(|row| model.get_cell_value_by_index(sheet, row, 21).unwrap())
                    .collect::<Vec<_>>();
                assert_eq!(actual, expected, "wrong values for {key:?}");
                if key == gdk::Key::q {
                    assert_ne!(draw(&mut game), first_frame);
                }
            }
        }
    }
}
