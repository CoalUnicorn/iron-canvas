use std::{cell::Cell, rc::Rc};

use js_sys::{Function, Reflect};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use web_sys::{Event, EventTarget};

use super::layers::RasterImage;

#[derive(Clone, Copy, Default)]
struct State {
    unavailable: bool,
    pixels_lost: bool,
}

/// Track loss even if the context recovers between two render requests.
pub(super) struct ContextHealth {
    target: EventTarget,
    context: JsValue,
    probe: Option<Function>,
    state: Rc<Cell<State>>,
    listener: Closure<dyn FnMut(Event)>,
}

impl ContextHealth {
    pub(super) fn new(target: &EventTarget, context: &JsValue) -> Result<Self, JsValue> {
        // Some browsers provide the events without the synchronous query.
        let probe = Reflect::get(context, &JsValue::from_str("isContextLost"))?
            .dyn_into::<Function>()
            .ok();
        let state = Rc::new(Cell::new(State::default()));
        let event_state = Rc::clone(&state);
        let listener = Closure::new(move |event: Event| {
            event_state.set(State {
                unavailable: event.type_() == "contextlost",
                pixels_lost: true,
            });
        });
        let health = Self {
            target: target.clone(),
            context: context.clone(),
            probe,
            state,
            listener,
        };
        for event in ["contextlost", "contextrestored"] {
            target.add_event_listener_with_callback(
                event,
                health.listener.as_ref().unchecked_ref(),
            )?;
        }
        health.check_available()?;
        Ok(health)
    }

    pub(super) fn check_available(&self) -> Result<(), JsValue> {
        let mut state = self.state.get();
        if state.unavailable
            || self
                .probe
                .as_ref()
                .map(|probe| probe.call0(&self.context))
                .transpose()?
                .is_some_and(|value| value.as_bool() == Some(true))
        {
            state.pixels_lost = true;
            self.state.set(state);
            return Err(JsValue::from_str("The canvas context is lost."));
        }
        Ok(())
    }

    pub(super) fn check_pixels(&self) -> Result<(), JsValue> {
        self.check_available()?;
        if self.state.get().pixels_lost {
            return Err(JsValue::from_str(
                "The canvas pixels are no longer available.",
            ));
        }
        Ok(())
    }

    pub(super) fn mark_presented(&self) -> Result<(), JsValue> {
        self.check_available()?;
        self.state.set(State::default());
        Ok(())
    }
}

impl Drop for ContextHealth {
    fn drop(&mut self) {
        for event in ["contextlost", "contextrestored"] {
            let _ = self
                .target
                .remove_event_listener_with_callback(event, self.listener.as_ref().unchecked_ref());
        }
    }
}

/// Keep the context watcher alive while an image can be published or reused.
#[derive(Clone)]
pub(super) struct CanvasImage<C> {
    pub(super) canvas: C,
    health: Rc<ContextHealth>,
}

impl<C> CanvasImage<C> {
    pub(super) fn new(canvas: C, health: ContextHealth) -> Self {
        Self {
            canvas,
            health: Rc::new(health),
        }
    }
}

impl<C: Clone> RasterImage for CanvasImage<C> {
    fn check_pixels(&self) -> Result<(), JsValue> {
        self.health.check_pixels()
    }
}
