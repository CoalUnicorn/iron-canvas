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
    use std::{
        cell::RefCell,
        fs,
        path::PathBuf,
        rc::Rc,
        time::{Duration, Instant},
    };

    use clap::Parser;
    use gtk4::{
        Application, ApplicationWindow, DrawingArea, EventControllerKey, Label, Orientation,
        PropagationPhase, cairo, gdk, gio, glib, prelude::*,
    };
    use iron_canvas::{CanvasSession, RenderRequest, RevisionToken, SheetIndex};
    use iron_canvas_core::CanvasTheme;
    use iron_canvas_native::NativeSceneBackend;
    use ironcalc_base::UserModel;

    use doom_workbook::{
        controls::ACTION_KEYS,
        workbook::{Game, screen_viewport},
    };

    const WORKBOOK_FILE: &str = "crates/iron-canvas/examples/doom/Doom_array.xlsx";

    #[derive(Parser)]
    struct Args {
        #[arg(default_value = WORKBOOK_FILE)]
        workbook: PathBuf,
        /// Print input and drawing times to the console.
        #[arg(long)]
        timings: bool,
    }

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

    struct ActionInput {
        name: &'static str,
        pressed_at: Option<Instant>,
    }

    #[derive(Default)]
    struct HeldKeys {
        keys: Vec<(u32, &'static str)>,
        pending: Option<ActionInput>,
    }

    impl HeldKeys {
        fn press(&mut self, code: u32, action: &'static str) -> bool {
            if self.keys.iter().any(|&(key, _)| key == code) {
                return false;
            }
            self.keys.push((code, action));
            // Keep the latest new press while an action runs. The held keys
            // supply repeats, so key repeat events never add work.
            self.pending = Some(ActionInput {
                name: action,
                pressed_at: Some(Instant::now()),
            });
            true
        }

        fn release(&mut self, code: u32) {
            self.keys.retain(|&(key, _)| key != code);
        }

        fn next_action(&mut self) -> Option<ActionInput> {
            self.pending.take().or_else(|| {
                self.keys.iter().rev().find_map(|&(_, name)| {
                    (name != "Reload").then_some(ActionInput {
                        name,
                        pressed_at: None,
                    })
                })
            })
        }
    }

    struct GameScreen {
        session: CanvasSession<NativeSceneBackend>,
        request: RenderRequest,
    }

    impl GameScreen {
        fn new(workbook: &UserModel<'_>, sheet: SheetIndex) -> Result<Self, String> {
            let backend = NativeSceneBackend::new(1.0).map_err(|error| error.to_string())?;
            let mut session = CanvasSession::new(backend);
            session.set_show_headers(false);
            let viewport = screen_viewport(workbook, sheet)?;
            let mut screen = Self {
                session,
                request: RenderRequest {
                    sheet,
                    revision: RevisionToken {
                        workbook_id: 1,
                        revision: 0,
                    },
                    viewport,
                    theme: CanvasTheme::light(),
                    overlays: Default::default(),
                },
            };
            screen.update(workbook)?;
            Ok(screen)
        }

        fn update(&mut self, workbook: &UserModel<'_>) -> Result<(), String> {
            self.request.revision.revision += 1;
            self.session
                .render(workbook, &self.request)
                .map_err(|error| error.to_string())?;
            Ok(())
        }

        fn draw(&self, context: &cairo::Context, width: i32, height: i32) -> Result<(), String> {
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

    struct PlayState {
        game: Option<Game>,
        keys: HeldKeys,
        frame: GameScreen,
        timings: bool,
        pending_draw: Option<DrawTiming>,
    }

    struct DrawTiming {
        frame: u64,
        input_at: Instant,
        ready_at: Instant,
    }

    fn milliseconds(duration: Duration) -> f64 {
        duration.as_secs_f64() * 1_000.0
    }

    async fn run_actions(
        state: Rc<RefCell<PlayState>>,
        screen: glib::WeakRef<DrawingArea>,
        mut game: Game,
    ) {
        let timings = state.borrow().timings;
        loop {
            let input = state.borrow_mut().keys.next_action();
            let Some(ActionInput { name, pressed_at }) = input else {
                break;
            };
            let submitted_at = Instant::now();
            // The worker owns the workbook during recalculation. GTK can
            // process releases and draw the last frame while it runs.
            let update = gio::spawn_blocking(move || {
                let started_at = Instant::now();
                let result = game.apply_action(name);
                (game, result, started_at, Instant::now())
            })
            .await;
            let Ok((next_game, result, started_at, finished_at)) = update else {
                eprintln!("The workbook action stopped unexpectedly.");
                return;
            };
            game = next_game;

            let Some(screen) = screen.upgrade() else {
                return;
            };
            {
                let mut state = state.borrow_mut();
                let render_at = Instant::now();
                let result = result.and_then(|()| state.frame.update(&game.workbook));
                if let Err(error) = result {
                    eprintln!("Could not apply {name}. {error}");
                    break;
                }
                if timings {
                    let ready_at = Instant::now();
                    let frame = state.frame.request.revision.revision;
                    // A repeat has no new key event. Measure it from dispatch.
                    let input_at = pressed_at.unwrap_or(submitted_at);
                    let source = if pressed_at.is_some() {
                        "press"
                    } else {
                        "repeat"
                    };
                    eprintln!(
                        "input frame={frame} action={name} source={source} input_wait_ms={:.2} worker_wait_ms={:.2} workbook_ms={:.2} worker_return_ms={:.2} render_ms={:.2} ready_ms={:.2}",
                        milliseconds(submitted_at - input_at),
                        milliseconds(started_at - submitted_at),
                        milliseconds(finished_at - started_at),
                        milliseconds(render_at - finished_at),
                        milliseconds(ready_at - render_at),
                        milliseconds(ready_at - input_at),
                    );
                    // GTK can combine draw requests. Track only the frame it
                    // will draw next, and report an input line for each action.
                    state.pending_draw = Some(DrawTiming {
                        frame,
                        input_at,
                        ready_at,
                    });
                }
            }
            screen.queue_draw();
            // Give GTK time to display this frame before submitting another action.
            glib::timeout_future(Duration::from_millis(16)).await;
        }
        state.borrow_mut().game = Some(game);
    }

    pub(super) fn run() -> Result<(), String> {
        let args = Args::parse();
        let game = fs::read(&args.workbook)
            .map_err(|error| error.to_string())
            .and_then(|bytes| Game::from_bytes(&bytes))
            .map_err(|error| format!("Could not open {}. {error}", args.workbook.display()))?;
        let frame = GameScreen::new(&game.workbook, game.screen)?;
        let state = Rc::new(RefCell::new(PlayState {
            game: Some(game),
            keys: HeldKeys::default(),
            frame,
            timings: args.timings,
            pending_draw: None,
        }));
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
                "WASD Move     Q Turn left     E Turn right     Space Shoot     R Reload",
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

            let draw_state = Rc::clone(&state);
            screen.set_draw_func(move |_, context, width, height| {
                let mut state = draw_state.borrow_mut();
                let timing = state.pending_draw.take();
                let draw_at = timing.as_ref().map(|_| Instant::now());
                if let Err(error) = state.frame.draw(context, width, height) {
                    eprintln!("Could not draw Screen. {error}");
                    return;
                }
                if let Some((timing, draw_at)) = timing.zip(draw_at) {
                    let finished_at = Instant::now();
                    eprintln!(
                        "draw frame={} gtk_wait_ms={:.2} draw_ms={:.2} total_ms={:.2}",
                        timing.frame,
                        milliseconds(draw_at - timing.ready_at),
                        milliseconds(finished_at - draw_at),
                        milliseconds(finished_at - timing.input_at),
                    );
                }
            });
            let keys = EventControllerKey::new();
            keys.set_propagation_phase(PropagationPhase::Capture);
            let key_state = Rc::clone(&state);
            let action_screen = screen.downgrade();
            keys.connect_key_pressed(move |_, key, code, modifiers| {
                let Some(name) = action_name(key, modifiers) else {
                    return glib::Propagation::Proceed;
                };
                let mut state = key_state.borrow_mut();
                if state.keys.press(code, name)
                    && let Some(game) = state.game.take()
                {
                    glib::spawn_future_local(run_actions(
                        Rc::clone(&key_state),
                        action_screen.clone(),
                        game,
                    ));
                }
                glib::Propagation::Stop
            });
            let release_state = Rc::clone(&state);
            keys.connect_key_released(move |_, _, code, _| {
                release_state.borrow_mut().keys.release(code);
            });
            let focus_state = Rc::clone(&state);
            window.connect_is_active_notify(move |window| {
                if !window.is_active() {
                    focus_state.borrow_mut().keys = HeldKeys::default();
                }
            });
            window.add_controller(keys);
            window.present();
        });

        // The example reads its arguments. Pass only the program name to GTK.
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
        fn held_keys_repeat_in_press_order_until_release() {
            let mut keys = HeldKeys::default();
            assert!(keys.press(25, "Forward"));
            let press = keys.next_action().unwrap();
            assert_eq!(press.name, "Forward");
            assert!(press.pressed_at.is_some());
            let repeat = keys.next_action().unwrap();
            assert_eq!(repeat.name, "Forward");
            assert!(repeat.pressed_at.is_none());

            assert!(keys.press(24, "TLeft"));
            assert!(!keys.press(25, "Forward"));
            assert_eq!(keys.next_action().map(|input| input.name), Some("TLeft"));
            assert_eq!(keys.next_action().map(|input| input.name), Some("TLeft"));
            keys.release(24);
            assert_eq!(keys.next_action().map(|input| input.name), Some("Forward"));
            keys.release(25);
            assert!(keys.next_action().is_none());
        }

        #[test]
        fn reload_and_quick_taps_run_once() {
            let mut keys = HeldKeys::default();
            assert!(keys.press(25, "Forward"));
            assert_eq!(keys.next_action().map(|input| input.name), Some("Forward"));
            assert!(keys.press(27, "Reload"));
            assert_eq!(keys.next_action().map(|input| input.name), Some("Reload"));
            assert!(!keys.press(27, "Reload"));
            assert_eq!(keys.next_action().map(|input| input.name), Some("Forward"));
            keys.release(25);
            assert!(keys.next_action().is_none());

            assert!(keys.press(65, "Shoot"));
            keys.release(65);
            assert_eq!(keys.next_action().map(|input| input.name), Some("Shoot"));
            assert!(keys.next_action().is_none());
        }

        #[test]
        fn workbook_actions_copy_values_and_refresh_screen() {
            let mut game = Game::from_bytes(include_bytes!("doom/Doom_array.xlsx")).unwrap();
            let mut frame = GameScreen::new(&game.workbook, game.screen).unwrap();
            let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, 740, 460).unwrap();
            let draw = |frame: &GameScreen| {
                // Use a fresh context so each draw starts with the same clip and scale.
                let context = cairo::Context::new(&surface).unwrap();
                frame.draw(&context, 740, 460).unwrap();
                let mut pixels = Vec::new();
                surface
                    .with_data(|data| pixels.extend_from_slice(data))
                    .unwrap();
                pixels
            };
            let first_frame = draw(&frame);
            let sheet = game
                .workbook
                .get_model()
                .parse_reference("Displacements!U19")
                .unwrap()
                .sheet;
            for (key, expected_action, column) in [
                (gdk::Key::q, "TLeft", 10),
                (gdk::Key::E, "TRight", 11),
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
                    frame.update(&game.workbook).unwrap();
                    assert_ne!(draw(&frame), first_frame);
                }
            }
        }
    }
}
