#[path = "../../../../crates/iron-canvas/examples/doom/controls.rs"]
mod controls;

use std::{cell::RefCell, rc::Rc};

use js_sys::Array;
use leptos::{
    ev, html,
    leptos_dom::helpers::{request_animation_frame, window_event_listener},
    prelude::*,
};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    ErrorEvent, HtmlInputElement, KeyboardEvent, MessageEvent, Worker, WorkerOptions, WorkerType,
};

#[derive(Default)]
struct Input {
    worker: Option<Worker>,
    ready: bool,
    held: Vec<(String, &'static str)>,
    pending: Option<(&'static str, f64)>,
    in_flight: Option<(&'static str, f64, bool)>,
}

impl Input {
    fn clear_keys(&mut self) {
        self.held.clear();
        self.pending = None;
    }

    fn dispatch(&mut self) -> Result<(), JsValue> {
        if !self.ready || self.in_flight.is_some() {
            return Ok(());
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
        if let Some((action, start, repeat)) = next {
            self.post("action", &action.into(), None)?;
            self.in_flight = Some((action, start, repeat));
        }
        Ok(())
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
    window().performance().map_or(0.0, |clock| clock.now())
}

fn message_text(error: JsValue) -> String {
    error.as_string().unwrap_or_else(|| format!("{error:?}"))
}

fn action_name(event: &KeyboardEvent) -> Option<&'static str> {
    if event.ctrl_key() || event.alt_key() || event.meta_key() {
        return None;
    }
    let name = event.key();
    controls::ACTION_KEYS.iter().find_map(|&(key, action)| {
        let mut bytes = [0; 4];
        name.eq_ignore_ascii_case(key.encode_utf8(&mut bytes))
            .then_some(action)
    })
}

#[component]
fn App() -> impl IntoView {
    let canvas = NodeRef::<html::Canvas>::new();
    let input = Rc::new(RefCell::new(Input::default()));
    let can_choose = RwSignal::new(false);
    let show_screen = RwSignal::new(false);
    let status = RwSignal::new(String::from("Starting the game worker…"));

    let startup = input.clone();
    canvas.on_load(move |element| {
        let start = || -> Result<(), JsValue> {
            let screen = element.transfer_control_to_offscreen()?;
            let options = WorkerOptions::new();
            options.set_type(WorkerType::Module);
            let worker = Worker::new_with_options("doom-worker_loader.js", &options)?;
            let timings = window().location().search().is_ok_and(|query| {
                query
                    .trim_start_matches('?')
                    .split('&')
                    .any(|field| matches!(field, "timings" | "timings=1"))
            });

            let state = startup.clone();
            let messages = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
                let data = Array::from(&event.data());
                match data.get(0).as_string().as_deref() {
                    Some("started") => {
                        // Wait for the worker to install its message handler
                        // before sending the canvas through the transfer list.
                        let transfer = Array::of1(screen.as_ref());
                        if let Err(error) =
                            state
                                .borrow()
                                .post("attach", screen.as_ref(), Some(&transfer))
                        {
                            status.set(format!(
                                "Could not attach the canvas. {}",
                                message_text(error)
                            ));
                        }
                    }
                    Some("attached") => {
                        status.set("Choose Doom.cf-formula.xlsx to play.".into());
                        can_choose.set(true);
                    }
                    Some("loaded") => {
                        state.borrow_mut().ready = true;
                        show_screen.set(true);
                        can_choose.set(true);
                        status.set("Game ready.".into());
                        request_animation_frame(move || {
                            if let Some(element) = canvas.get_untracked() {
                                let _ = element.focus();
                            }
                        });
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
                            if let Err(error) = input.dispatch() {
                                input.clear_keys();
                                status.set(message_text(error));
                            }
                        }
                    }
                    Some("error") => {
                        let command = data.get(1).as_string();
                        let mut input = state.borrow_mut();
                        // A reply to the last action of the old game can arrive
                        // while a new workbook loads.
                        if command.as_deref() != Some("action") || input.in_flight.take().is_some()
                        {
                            input.clear_keys();
                            status.set(
                                data.get(2)
                                    .as_string()
                                    .unwrap_or_else(|| "The game worker stopped.".into()),
                            );
                            if command.as_deref() == Some("load") {
                                can_choose.set(true);
                            }
                        }
                    }
                    _ => {}
                }
            });
            worker.set_onmessage(Some(messages.as_ref().unchecked_ref()));
            messages.forget();
            let state = startup.clone();
            let errors = Closure::<dyn FnMut(ErrorEvent)>::new(move |event: ErrorEvent| {
                let mut input = state.borrow_mut();
                input.clear_keys();
                input.ready = false;
                status.set(format!("The game worker stopped. {}", event.message()));
            });
            worker.set_onerror(Some(errors.as_ref().unchecked_ref()));
            errors.forget();

            startup.borrow_mut().worker = Some(worker);
            Ok(())
        };
        if let Err(error) = start() {
            status.set(format!("Could not start the game. {}", message_text(error)));
        }
    });

    let focus = input.clone();
    window_event_listener(ev::blur, move |_| focus.borrow_mut().clear_keys());
    let visibility = input.clone();
    window_event_listener(ev::visibilitychange, move |_| {
        if document().hidden() {
            visibility.borrow_mut().clear_keys();
        }
    });

    let load_state = input.clone();
    let load = move |event: web_sys::Event| {
        let Some(picker) = event
            .target()
            .and_then(|target| target.dyn_into::<HtmlInputElement>().ok())
        else {
            return;
        };
        let Some(file) = picker.files().and_then(|files| files.get(0)) else {
            return;
        };
        picker.set_value("");
        can_choose.set(false);
        {
            let mut input = load_state.borrow_mut();
            input.clear_keys();
            input.ready = false;
            input.in_flight = None;
        }
        status.set(format!("Loading {}…", file.name()));
        let state = load_state.clone();
        spawn_local(async move {
            let result = JsFuture::from(file.array_buffer()).await.and_then(|bytes| {
                state
                    .borrow()
                    .post("load", &bytes, Some(&Array::of1(&bytes)))
            });
            if let Err(error) = result {
                status.set(format!(
                    "Could not load the workbook. {}",
                    message_text(error)
                ));
                can_choose.set(true);
            }
        });
    };

    let presses = input.clone();
    let keydown = move |event: KeyboardEvent| {
        let Some(action) = action_name(&event) else {
            return;
        };
        event.prevent_default();
        let mut input = presses.borrow_mut();
        let code = event.code();
        if input.ready && !event.repeat() && !input.held.iter().any(|(held, _)| *held == code) {
            input.held.push((code, action));
            input.pending = Some((action, now()));
            if let Err(error) = input.dispatch() {
                input.clear_keys();
                status.set(message_text(error));
            }
        }
    };
    let releases = input.clone();
    let keyup = move |event: KeyboardEvent| {
        let code = event.code();
        releases.borrow_mut().held.retain(|(held, _)| *held != code);
    };

    view! {
        <main>
            <h1>"Doom worksheet"</h1>
            <label>
                "Workbook"
                <input type="file" accept=".xlsx" prop:disabled=move || !can_choose.get() on:change=load />
            </label>
            <p role="status">{move || status.get()}</p>
            <canvas
                node_ref=canvas
                tabindex="0"
                aria-label="Doom game screen"
                hidden=move || !show_screen.get()
                on:keydown=keydown
                on:keyup=keyup
                on:blur=move |_| input.borrow_mut().clear_keys()
            ></canvas>
            <p>
                <kbd>"WASD"</kbd>" Move · "<kbd>"Q"</kbd>" Turn left · "
                <kbd>"E"</kbd>" Turn right · "<kbd>"Space"</kbd>" Shoot · "<kbd>"R"</kbd>" Reload"
            </p>
        </main>
    }
}

fn log_timings(source: &str, action: &str, data: &Array, total: Option<f64>) {
    let workbook = data.get(1).as_f64().unwrap_or_default();
    let render = data.get(2).as_f64().unwrap_or_default();
    let total = total.map_or_else(String::new, |total| format!(" reply_ms={total:.2}"));
    web_sys::console::log_1(&format!(
        "doom source={source} action={action} workbook_ms={workbook:.2} render_ms={render:.2}{total}"
    ).into());
}

fn main() {
    mount_to_body(App);
}
