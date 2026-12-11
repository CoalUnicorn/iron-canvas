use std::{cell::RefCell, rc::Rc};

use doom_workbook::controls;
use js_sys::Array;
use wasm_bindgen::prelude::*;
use web_sys::{
    Document, ErrorEvent, Event, HtmlCanvasElement, HtmlElement, KeyboardEvent, MessageEvent,
    Window, Worker, WorkerOptions, WorkerType,
};

struct Input {
    worker: Option<Worker>,
    ready: bool,
    held: Vec<(String, &'static str)>,
    pending: Option<(&'static str, f64)>,
    in_flight: Option<(&'static str, f64, bool)>,
    screen: HtmlCanvasElement,
    status: HtmlElement,
}

impl Input {
    fn new(screen: HtmlCanvasElement, status: HtmlElement) -> Self {
        Self {
            worker: None,
            ready: false,
            held: Vec::new(),
            pending: None,
            in_flight: None,
            screen,
            status,
        }
    }

    fn clear_keys(&mut self) {
        self.held.clear();
        self.pending = None;
    }

    fn report(&self, message: impl Into<String>) {
        let message = message.into();
        self.status.set_text_content(Some(&message));
    }

    fn dispatch(&mut self) {
        if !self.ready || self.in_flight.is_some() {
            return;
        }
        let next = self
            .pending
            .take()
            .map(|(action, start)| (action, start, false))
            .or_else(|| {
                self.held
                    .iter()
                    .rev()
                    .find(|(_, action)| *action != "Reload")
                    .map(|(_, action)| (*action, now(), true))
            });
        let Some((action, start, repeat)) = next else {
            return;
        };
        match self.post("action", &action.into(), None) {
            Ok(()) => self.in_flight = Some((action, start, repeat)),
            Err(error) => {
                self.clear_keys();
                self.report(message_text(error));
            }
        }
    }

    fn post(
        &self,
        command: &str,
        value: &JsValue,
        transfer: Option<&Array>,
    ) -> Result<(), JsValue> {
        let worker = self
            .worker
            .as_ref()
            .ok_or_else(|| JsValue::from_str("The game worker is unavailable."))?;
        let message = Array::of2(&command.into(), value);
        match transfer {
            Some(transfer) => worker.post_message_with_transfer(&message, transfer),
            None => worker.post_message(&message),
        }
    }
}

fn now() -> f64 {
    web_sys::window()
        .and_then(|window| window.performance())
        .map_or(0.0, |clock| clock.now())
}

fn message_text(error: JsValue) -> String {
    error.as_string().unwrap_or_else(|| format!("{error:?}"))
}

fn action_name(event: &KeyboardEvent) -> Option<&'static str> {
    if event.ctrl_key() || event.alt_key() || event.meta_key() {
        return None;
    }
    // Accept only single-character keys: "W", "w", " ".
    let name = event.key();
    let mut chars = name.chars();
    let key = chars.next()?.to_ascii_lowercase();
    if chars.next().is_some() {
        return None;
    }
    controls::ACTION_KEYS
        .iter()
        .find_map(|&(binding, action)| (binding == key).then_some(action))
}

fn start_worker(screen: &HtmlCanvasElement, input: &Rc<RefCell<Input>>) -> Result<(), JsValue> {
    let offscreen = screen.transfer_control_to_offscreen()?;
    let options = WorkerOptions::new();
    options.set_type(WorkerType::Module);
    let worker = Worker::new_with_options("doom-worker-v2_loader.js", &options)?;
    let timings = web_sys::window()
        .and_then(|window| window.location().search().ok())
        .is_some_and(|query| {
            query
                .trim_start_matches('?')
                .split('&')
                .any(|field| matches!(field, "timings" | "timings=1"))
        });

    let state = Rc::clone(input);
    let messages = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
        let data = Array::from(&event.data());
        match data.get(0).as_string().as_deref() {
            Some("started") => {
                // The worker installs its message handler before it sends
                // this reply. Send the canvas only after that reply.
                let input = state.borrow();
                input.report("Loading Doom.xlsx…");
                let transfer = Array::of1(offscreen.as_ref());
                if let Err(error) = input.post("start", offscreen.as_ref(), Some(&transfer)) {
                    input.report(format!(
                        "Could not attach the canvas. {}",
                        message_text(error)
                    ));
                }
            }
            Some("loaded") => {
                let mut input = state.borrow_mut();
                input.ready = true;
                input.report("Game ready.");
                input.screen.set_hidden(false);
                let _ = input.screen.focus();
                if timings {
                    log_timings("load", "workbook", &data, None);
                }
            }
            Some("frame") => {
                let mut input = state.borrow_mut();
                if let Some((action, start, repeat)) = input.in_flight.take() {
                    if timings {
                        let source = if repeat { "repeat" } else { "press" };
                        log_timings(source, action, &data, Some(now() - start));
                    }
                    input.dispatch();
                }
            }
            Some("error") => {
                let mut input = state.borrow_mut();
                input.clear_keys();
                input.in_flight = None;
                input.report(
                    data.get(1)
                        .as_string()
                        .unwrap_or_else(|| "The game worker stopped.".into()),
                );
            }
            _ => {}
        }
    });
    worker.set_onmessage(Some(messages.as_ref().unchecked_ref()));
    messages.forget();

    let state = Rc::clone(input);
    let errors = Closure::<dyn FnMut(ErrorEvent)>::new(move |event: ErrorEvent| {
        let mut input = state.borrow_mut();
        input.clear_keys();
        input.ready = false;
        input.report(format!("The game worker stopped. {}", event.message()));
    });
    worker.set_onerror(Some(errors.as_ref().unchecked_ref()));
    errors.forget();

    input.borrow_mut().worker = Some(worker);
    Ok(())
}

fn connect_keys(screen: &HtmlCanvasElement, input: &Rc<RefCell<Input>>) -> Result<(), JsValue> {
    let presses = Rc::clone(input);
    let keydown = Closure::<dyn FnMut(KeyboardEvent)>::new(move |event: KeyboardEvent| {
        let Some(action) = action_name(&event) else {
            return;
        };
        event.prevent_default();
        let mut input = presses.borrow_mut();
        let code = event.code();
        if input.ready && !event.repeat() && !input.held.iter().any(|(held, _)| *held == code) {
            input.held.push((code, action));
            input.pending = Some((action, now()));
            input.dispatch();
        }
    });
    screen.add_event_listener_with_callback("keydown", keydown.as_ref().unchecked_ref())?;
    keydown.forget();

    let releases = Rc::clone(input);
    let keyup = Closure::<dyn FnMut(KeyboardEvent)>::new(move |event: KeyboardEvent| {
        let code = event.code();
        releases.borrow_mut().held.retain(|(held, _)| *held != code);
    });
    screen.add_event_listener_with_callback("keyup", keyup.as_ref().unchecked_ref())?;
    keyup.forget();

    let focus = Rc::clone(input);
    let blur = Closure::<dyn FnMut(Event)>::new(move |_| focus.borrow_mut().clear_keys());
    screen.add_event_listener_with_callback("blur", blur.as_ref().unchecked_ref())?;
    blur.forget();
    Ok(())
}

fn setup(
    window: &Window,
    document: &Document,
    screen: &HtmlCanvasElement,
    input: &Rc<RefCell<Input>>,
) -> Result<(), JsValue> {
    start_worker(screen, input)?;
    connect_keys(screen, input)?;

    let focus = Rc::clone(input);
    let blur = Closure::<dyn FnMut(Event)>::new(move |_| focus.borrow_mut().clear_keys());
    window.add_event_listener_with_callback("blur", blur.as_ref().unchecked_ref())?;
    blur.forget();

    let visibility = Rc::clone(input);
    let page = document.clone();
    let visibilitychange = Closure::<dyn FnMut(Event)>::new(move |_| {
        if page.hidden() {
            visibility.borrow_mut().clear_keys();
        }
    });
    document.add_event_listener_with_callback(
        "visibilitychange",
        visibilitychange.as_ref().unchecked_ref(),
    )?;
    visibilitychange.forget();
    Ok(())
}

fn run() -> Result<(), JsValue> {
    let window =
        web_sys::window().ok_or_else(|| JsValue::from_str("The page window is unavailable."))?;
    let document = window
        .document()
        .ok_or_else(|| JsValue::from_str("The page document is unavailable."))?;
    let screen: HtmlCanvasElement = document
        .query_selector("#screen")?
        .ok_or_else(|| JsValue::from_str("The game screen is missing."))?
        .dyn_into()?;
    let status: HtmlElement = document
        .query_selector("#status")?
        .ok_or_else(|| JsValue::from_str("The status line is missing."))?
        .dyn_into()?;

    let input = Rc::new(RefCell::new(Input::new(screen.clone(), status)));
    if let Err(error) = setup(&window, &document, &screen, &input) {
        input
            .borrow()
            .report(format!("Could not start the game. {}", message_text(error)));
    }
    Ok(())
}

fn log_timings(source: &str, action: &str, data: &Array, total: Option<f64>) {
    let workbook = data.get(1).as_f64().unwrap_or_default();
    let render = data.get(2).as_f64().unwrap_or_default();
    let total = total.map_or_else(String::new, |total| format!(" reply_ms={total:.2}"));
    web_sys::console::log_1(
        &format!(
            "doom source={source} action={action} workbook_ms={workbook:.2} render_ms={render:.2}{total}"
        )
        .into(),
    );
}

fn main() {
    if let Err(error) = run() {
        web_sys::console::error_1(&message_text(error).into());
    }
}
