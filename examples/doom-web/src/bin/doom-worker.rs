use doom_workbook::workbook::{Game, screen_viewport};
use iron_canvas::{CanvasSession, RenderRequest, RevisionToken};
use iron_canvas_canvas2d::OffscreenSceneBackend;
use iron_canvas_core::{CanvasMetrics, CanvasSize, CanvasTheme};
use js_sys::Array;
use wasm_bindgen::prelude::*;
use web_sys::{
    DedicatedWorkerGlobalScope, MessageEvent, OffscreenCanvas, OffscreenCanvasRenderingContext2d,
};

struct Player {
    game: Game,
    session: CanvasSession<OffscreenSceneBackend>,
    request: RenderRequest,
    canvas: OffscreenCanvas,
    context: OffscreenCanvasRenderingContext2d,
}

impl Player {
    fn new(game: Game, canvas: OffscreenCanvas) -> Result<Self, JsValue> {
        let viewport = screen_viewport(&game.workbook, game.screen)
            .map_err(|error| JsValue::from_str(&error))?;
        let metrics = CanvasMetrics::new(
            CanvasSize {
                w: f64::from(viewport.width),
                h: f64::from(viewport.height),
            },
            1.0,
        )
        .map_err(|error| JsValue::from_str(&error.to_string()))?;
        let mut session = CanvasSession::new(OffscreenSceneBackend::new(metrics)?);
        session.set_show_headers(false);
        let context = canvas
            .get_context("2d")?
            .ok_or_else(|| JsValue::from_str("Canvas 2D is unavailable."))?
            .dyn_into::<OffscreenCanvasRenderingContext2d>()?;
        let sheet = game.screen;
        Ok(Self {
            game,
            session,
            canvas,
            context,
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
        })
    }

    fn draw(&mut self) -> Result<(), JsValue> {
        self.request.revision.revision += 1;
        self.session
            .render(&self.game.workbook, &self.request)
            .map_err(|error| JsValue::from_str(&format!("{error:?}")))?;
        let surface = self
            .session
            .backend()
            .surface()
            .ok_or_else(|| JsValue::from_str("The screen image is unavailable."))?;
        let width = surface.width();
        let height = surface.height();
        if self.canvas.width() != width || self.canvas.height() != height {
            self.canvas.set_width(width);
            self.canvas.set_height(height);
        }
        // A dimension write resets the context drawing state.
        self.context.set_global_composite_operation("copy")?;
        self.context
            .draw_image_with_offscreen_canvas(surface, 0.0, 0.0)
    }
}

#[derive(Default)]
struct State {
    game: Option<Player>,
}

impl State {
    fn handle(
        &mut self,
        frame: &Array,
        command: &str,
        scope: &DedicatedWorkerGlobalScope,
    ) -> Result<(), JsValue> {
        let clock = scope
            .performance()
            .ok_or_else(|| JsValue::from_str("The worker clock is unavailable."))?;
        let started = clock.now();
        match command {
            "start" => {
                if self.game.is_some() {
                    return Err(JsValue::from_str("The game already started."));
                }
                let canvas = frame.get(1).dyn_into::<OffscreenCanvas>()?;
                let game = Game::from_bytes(include_bytes!("../../assets/Doom.xlsx"))
                    .map_err(|error| JsValue::from_str(&error))?;
                let mut player = Player::new(game, canvas)?;
                let render_at = clock.now();
                player.draw()?;
                self.game = Some(player);
                scope.post_message(&Array::of3(
                    &"loaded".into(),
                    &(render_at - started).into(),
                    &(clock.now() - render_at).into(),
                ))
            }
            "action" => {
                let name = frame
                    .get(1)
                    .as_string()
                    .ok_or_else(|| JsValue::from_str("The action name is missing."))?;
                let player = self
                    .game
                    .as_mut()
                    .ok_or_else(|| JsValue::from_str("Load the workbook before playing."))?;
                player
                    .game
                    .apply_action(&name)
                    .map_err(|error| JsValue::from_str(&error))?;
                let render_at = clock.now();
                player.draw()?;
                scope.post_message(&Array::of3(
                    &"frame".into(),
                    &(render_at - started).into(),
                    &(clock.now() - render_at).into(),
                ))
            }
            _ => Err(JsValue::from_str("Unknown worker command.")),
        }
    }
}

fn main() {
    let scope = js_sys::global().unchecked_into::<DedicatedWorkerGlobalScope>();
    let mut state = State::default();
    let messages = {
        let scope = scope.clone();
        Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
            let data = Array::from(&event.data());
            let command = data.get(0).as_string().unwrap_or_default();
            if let Err(error) = state.handle(&data, &command, &scope) {
                let message = error.as_string().unwrap_or_else(|| format!("{error:?}"));
                let _ = scope.post_message(&Array::of2(&"error".into(), &message.into()));
            }
        })
    };
    scope.set_onmessage(Some(messages.as_ref().unchecked_ref()));
    messages.forget();
    let _ = scope.post_message(&Array::of1(&"started".into()));
}
