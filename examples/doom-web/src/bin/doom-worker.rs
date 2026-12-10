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
}

impl Player {
    fn new(game: Game) -> Result<Self, JsValue> {
        let viewport = screen_viewport(&game.workbook, game.screen)
            .map_err(|error| JsValue::from_str(&error))?;
        let mut session = CanvasSession::new(OffscreenSceneBackend::new(metrics(
            viewport.width,
            viewport.height,
        )?)?);
        session.set_show_headers(false);
        let sheet = game.screen;
        Ok(Self {
            game,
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
        })
    }

    fn draw(&mut self, canvas: &OffscreenCanvas) -> Result<(), JsValue> {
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
        if canvas.width() != width || canvas.height() != height {
            canvas.set_width(width);
            canvas.set_height(height);
        }
        let context = canvas
            .get_context("2d")?
            .ok_or_else(|| JsValue::from_str("Canvas 2D is unavailable."))?
            .dyn_into::<OffscreenCanvasRenderingContext2d>()?;
        context.set_global_composite_operation("copy")?;
        context.draw_image_with_offscreen_canvas(surface, 0.0, 0.0)
    }
}

fn metrics(width: i32, height: i32) -> Result<CanvasMetrics, JsValue> {
    CanvasMetrics::new(
        CanvasSize {
            w: f64::from(width),
            h: f64::from(height),
        },
        1.0,
    )
    .map_err(|error| JsValue::from_str(&error.to_string()))
}

#[derive(Default)]
struct State {
    game: Option<(Player, OffscreenCanvas)>,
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
                let mut player = Player::new(game)?;
                let render_at = clock.now();
                player.draw(&canvas)?;
                self.game = Some((player, canvas));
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
                let (player, canvas) = self
                    .game
                    .as_mut()
                    .ok_or_else(|| JsValue::from_str("Load the workbook before playing."))?;
                player
                    .game
                    .apply_action(&name)
                    .map_err(|error| JsValue::from_str(&error))?;
                let render_at = clock.now();
                player.draw(canvas)?;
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
