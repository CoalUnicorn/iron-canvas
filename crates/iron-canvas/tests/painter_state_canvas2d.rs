#![cfg(target_arch = "wasm32")]

//! Check painter state and frame output in a browser.

use iron_canvas::{CanvasSession, RenderRequest, RevisionToken, SheetIndex};
use iron_canvas_canvas2d::{
    Canvas2dSceneBackend, CanvasPainter, OffscreenSceneBackend, WorkerRasterizer,
};
use iron_canvas_core::{
    CanvasMetrics, CanvasSize, CanvasTheme, CellCoord, PixelRect, Point,
    geometry::{Line, PointF, Span},
    painter::{Painter, TextAlign, TextBaseline, TextMetrics},
    scene::{
        FrameChange, FrameScene, GridScene, RenderBackend, SceneBuilder,
        worker::{WorkerFrame, WorkerLayers},
    },
};
use iron_canvas_ironcalc::WorksheetViewport;
use ironcalc_base::UserModel;
use wasm_bindgen::{JsCast, JsValue, prelude::wasm_bindgen};
use wasm_bindgen_test::*;
use web_sys::{
    CanvasRenderingContext2d, Event, HtmlCanvasElement, ImageBitmap, OffscreenCanvas, js_sys,
};

wasm_bindgen_test_configure!(run_in_browser);

fn context() -> CanvasRenderingContext2d {
    let canvas = web_sys::window()
        .unwrap()
        .document()
        .unwrap()
        .create_element("canvas")
        .unwrap()
        .dyn_into::<HtmlCanvasElement>()
        .unwrap();
    canvas.set_width(8);
    canvas.set_height(8);
    canvas
        .get_context("2d")
        .unwrap()
        .unwrap()
        .dyn_into()
        .unwrap()
}

fn rect() -> PixelRect {
    PixelRect {
        top_left: Point::default(),
        width: 8,
        height: 8,
    }
}

fn pixel(ctx: &CanvasRenderingContext2d) -> Vec<u8> {
    ctx.get_image_data(2.0, 2.0, 1.0, 1.0).unwrap().data().0
}

fn fill_scene(bounds: PixelRect, color: &str) -> GridScene {
    let mut builder = SceneBuilder::default();
    builder.rect_fill(bounds, color);
    GridScene {
        clip: rect(),
        passes: vec![builder.finish()],
    }
}

fn draw_bitmap(ctx: &CanvasRenderingContext2d, bitmap: ImageBitmap) {
    ctx.set_global_composite_operation("copy").unwrap();
    ctx.draw_image_with_image_bitmap(&bitmap, 0.0, 0.0).unwrap();
    bitmap.close();
}

#[wasm_bindgen_test]
fn unmatched_painter_pop_preserves_external_canvas_state() {
    let ctx = context();
    let painter = CanvasPainter::new(ctx.clone());
    ctx.save();
    ctx.set_global_alpha(0.5);
    painter.pop_clip();
    assert_eq!(ctx.global_alpha(), 0.5);

    painter.push_clip(rect());
    ctx.set_global_alpha(0.25);
    drop(painter);
    assert_eq!(ctx.global_alpha(), 0.5);
    ctx.restore();
    assert_eq!(ctx.global_alpha(), 1.0);
}

#[wasm_bindgen_test]
fn backends_reject_unbalanced_clip_commands_before_replay() {
    let metrics = CanvasMetrics::new(CanvasSize { w: 8.0, h: 8.0 }, 1.0).unwrap();
    let mut html = Canvas2dSceneBackend::new(context().canvas().unwrap(), metrics).unwrap();
    let mut offscreen = OffscreenSceneBackend::new(metrics).unwrap();
    let grid = fill_scene(rect(), "red");
    let mut unmatched_end = SceneBuilder::default();
    unmatched_end.pop_clip();
    let bad_grid = GridScene {
        clip: rect(),
        passes: vec![unmatched_end.finish()],
    };
    assert!(html.stage_frame(&bad_grid).is_err());
    assert!(offscreen.stage_frame(&bad_grid).is_err());

    let mut unclosed_clip = SceneBuilder::default();
    unclosed_clip.push_clip(rect());
    let overlay = GridScene {
        clip: PixelRect { width: 4, ..rect() },
        passes: vec![unclosed_clip.finish()],
    };
    let frame = FrameScene {
        grid: &grid,
        overlay: &overlay,
    };
    assert!(html.stage_layers(&frame, FrameChange::Full).is_err());
    assert!(offscreen.stage_layers(&frame, FrameChange::Full).is_err());
}

#[wasm_bindgen(inline_js = "
export function reject_scaled_transforms() {
    const prototypes = [CanvasRenderingContext2D.prototype, OffscreenCanvasRenderingContext2D.prototype];
    const saved = prototypes.map(prototype => prototype.setTransform);
    prototypes.forEach((prototype, index) => {
        prototype.setTransform = function (a, ...rest) {
            if (a === 1.25) throw new Error('Test rejected canvas scale.');
            return saved[index].call(this, a, ...rest);
        };
    });
    return () => prototypes.forEach((prototype, index) => { prototype.setTransform = saved[index]; });
}

export function capture_offscreen_surfaces() {
    const canvases = [];
    const prototype = OffscreenCanvas.prototype;
    const saved = prototype.getContext;
    prototype.getContext = function (...args) {
        canvases.push(this);
        return saved.apply(this, args);
    };
    return () => {
        prototype.getContext = saved;
        return canvases;
    };
}
")]
extern "C" {
    fn reject_scaled_transforms() -> js_sys::Function;
    fn capture_offscreen_surfaces() -> js_sys::Function;
}

#[wasm_bindgen_test]
fn raster_setup_rejection_returns_an_error_from_both_backends() {
    let metrics = CanvasMetrics::new(CanvasSize { w: 8.0, h: 8.0 }, 1.25).unwrap();
    let mut html = Canvas2dSceneBackend::new(context().canvas().unwrap(), metrics).unwrap();
    let mut offscreen = OffscreenSceneBackend::new(metrics).unwrap();
    let scene = fill_scene(rect(), "red");
    let restore = reject_scaled_transforms();
    let html_result = html.stage_frame(&scene);
    let offscreen_result = offscreen.stage_frame(&scene);
    restore.call0(&JsValue::UNDEFINED).unwrap();
    assert!(html_result.is_err());
    assert!(offscreen_result.is_err());
    assert!(html.stage_frame(&scene).is_ok());
    assert!(offscreen.stage_frame(&scene).is_ok());
}

#[wasm_bindgen_test]
fn unchanged_request_repaints_after_context_restoration() {
    let ctx = context();
    let canvas = ctx.canvas().unwrap();
    let metrics = CanvasMetrics::new(CanvasSize { w: 200.0, h: 80.0 }, 1.0).unwrap();
    let mut session =
        CanvasSession::new(Canvas2dSceneBackend::new(canvas.clone(), metrics).unwrap());
    let workbook = UserModel::new_empty("context recovery", "en", "UTC", "en").unwrap();
    let request = worksheet_request();
    session.render(&workbook, &request).unwrap();
    let original = pixel(&ctx);
    let sequence = session.committed_frame().unwrap().sequence;

    // Event dispatch and a backing reset simulate loss without a GPU fault.
    canvas
        .dispatch_event(&Event::new("contextlost").unwrap())
        .unwrap();
    canvas.set_width(canvas.width());
    assert_eq!(pixel(&ctx), [0, 0, 0, 0]);
    assert!(session.render(&workbook, &request).is_err());
    assert_eq!(session.committed_frame().unwrap().sequence, sequence);

    canvas
        .dispatch_event(&Event::new("contextrestored").unwrap())
        .unwrap();
    let recovered = session.render(&workbook, &request).unwrap();
    assert!(recovered.grid_reused);
    assert_eq!(recovered.extended_style_reads, 0);
    assert_eq!(pixel(&ctx), original);
    assert!(!session.backend().needs_repaint());
}

#[wasm_bindgen_test]
fn offscreen_grid_loss_requires_new_grid_commands() {
    let metrics = CanvasMetrics::new(CanvasSize { w: 8.0, h: 8.0 }, 1.0).unwrap();
    let mut offscreen = OffscreenSceneBackend::new(metrics).unwrap();
    let original_grid = fill_scene(rect(), "red");
    let stop_capture = capture_offscreen_surfaces();
    let staged = offscreen.stage_frame(&original_grid);
    let canvases: js_sys::Array = stop_capture
        .call0(&JsValue::UNDEFINED)
        .unwrap()
        .dyn_into()
        .unwrap();
    offscreen.commit_bitmap(staged.unwrap()).unwrap().close();

    let retained_grid = canvases.get(0).dyn_into::<OffscreenCanvas>().unwrap();
    retained_grid
        .dispatch_event(&Event::new("contextlost").unwrap())
        .unwrap();
    retained_grid
        .dispatch_event(&Event::new("contextrestored").unwrap())
        .unwrap();
    let overlay = original_grid.empty_like();
    assert!(offscreen.stage_overlay(&overlay).is_err());

    let replacement = fill_scene(rect(), "blue");
    let frame = FrameScene {
        grid: &replacement,
        overlay: &overlay,
    };
    let staged = offscreen
        .stage_layers(&frame, FrameChange::OverlayOnly)
        .unwrap();
    let ctx = context();
    draw_bitmap(&ctx, offscreen.commit_bitmap(staged).unwrap());
    assert_eq!(pixel(&ctx), [0, 0, 255, 255]);
}

#[wasm_bindgen_test]
fn worker_accepts_overlays_only_for_the_confirmed_grid() {
    let size = CanvasSize { w: 8.0, h: 8.0 };
    let metrics = CanvasMetrics::new(size, 1.25).unwrap();
    let mut rasterizer = WorkerRasterizer::new().unwrap();
    let grid = fill_scene(rect(), "red");
    let empty_overlay = grid.empty_like();
    let ctx = context();
    let page = Canvas2dSceneBackend::new(ctx.canvas().unwrap(), metrics).unwrap();
    let request = |attempt, grid_id, layers| {
        WorkerFrame {
            attempt,
            grid_id,
            size,
            dpr: 1.25,
            layers,
        }
        .encode()
        .unwrap()
    };
    let overlay = |attempt, grid_id| {
        request(
            attempt,
            grid_id,
            WorkerLayers::Overlay {
                overlay: empty_overlay.clone(),
            },
        )
    };
    assert!(rasterizer.render(&overlay(1, 1)).is_err());
    let full = request(
        2,
        2,
        WorkerLayers::Full {
            grid,
            overlay: empty_overlay.clone(),
        },
    );
    let (attempt, bitmap) = rasterizer.render(&full).unwrap();
    assert_eq!(attempt, 2);
    page.present_bitmap(&bitmap).unwrap();
    bitmap.close();
    assert_eq!(pixel(&ctx), [255, 0, 0, 255]);

    assert!(rasterizer.render(&overlay(3, 3)).is_err());
    let (attempt, bitmap) = rasterizer.render(&overlay(4, 2)).unwrap();
    assert_eq!(attempt, 4);
    page.present_bitmap(&bitmap).unwrap();
    bitmap.close();
    assert_eq!(pixel(&ctx), [255, 0, 0, 255]);
}

#[wasm_bindgen_test]
fn offscreen_bitmap_matches_page_composition_for_layer_updates() {
    let mut grid = SceneBuilder::default();
    grid.rect_fill(PixelRect { width: 7, ..rect() }, "rgba(16,33,117,0.1)");
    grid.stroke_line(
        Line::V {
            x: 6,
            span: Span { from: 1, to: 6 },
        },
        "navy",
        1.0,
    );
    grid.fill_text(
        "a",
        PointF::new(2.5, 5.5),
        "6px monospace",
        "black",
        TextAlign::Center,
        TextBaseline::Alphabetic,
    );
    let grid = GridScene {
        clip: rect(),
        passes: vec![grid.finish()],
    };
    let mut overlay = SceneBuilder::default();
    overlay.rect_fill(rect(), "rgba(5,12,75,0.32)");
    overlay.rect_fill(rect(), "rgba(10,15,18,0.21)");
    let overlay = GridScene {
        clip: PixelRect {
            width: 4,
            height: 4,
            ..rect()
        },
        passes: vec![overlay.finish()],
    };
    let mut fractional_clip_overlay = overlay.clone();
    fractional_clip_overlay.clip.width = 5;
    fractional_clip_overlay.clip.height = 5;
    let updated_overlay = fill_scene(
        PixelRect {
            height: 3,
            ..rect()
        },
        "rgba(225,0,20,0.5)",
    );
    let empty_overlay = grid.empty_like();

    for dpr in [1.0, 1.25, 1.5] {
        let metrics = CanvasMetrics::new(CanvasSize { w: 8.0, h: 8.0 }, dpr).unwrap();
        let page_context = context();
        let mut page = Canvas2dSceneBackend::new(page_context.canvas().unwrap(), metrics).unwrap();
        let bitmap_context = context();
        let (width, height) = metrics.backing_size();
        let canvas = bitmap_context.canvas().unwrap();
        canvas.set_width(width);
        canvas.set_height(height);
        let mut offscreen = OffscreenSceneBackend::new(metrics).unwrap();

        for (change, overlay) in [
            (FrameChange::Full, &overlay),
            (FrameChange::OverlayOnly, &fractional_clip_overlay),
            (FrameChange::OverlayOnly, &updated_overlay),
            (FrameChange::OverlayOnly, &empty_overlay),
        ] {
            let frame = FrameScene {
                grid: &grid,
                overlay,
            };
            let staged = page.stage_layers(&frame, change).unwrap();
            page.commit_frame(staged).unwrap();
            let staged = offscreen.stage_layers(&frame, change).unwrap();
            let bitmap = offscreen.commit_bitmap(staged).unwrap();
            assert_eq!((bitmap.width(), bitmap.height()), (width, height));
            draw_bitmap(&bitmap_context, bitmap);

            let read_pixels = |ctx: &CanvasRenderingContext2d| {
                ctx.get_image_data(0.0, 0.0, f64::from(width), f64::from(height))
                    .unwrap()
                    .data()
                    .0
            };
            let pixels = read_pixels(&bitmap_context);
            let expected = read_pixels(&page_context);
            for (index, (bitmap, page)) in pixels
                .as_chunks::<4>()
                .0
                .iter()
                .zip(expected.as_chunks::<4>().0)
                .enumerate()
            {
                let x = index as u32 % width;
                let y = index as u32 / width;
                assert_eq!(bitmap, page, "DPR {dpr}, {change:?}, pixel ({x}, {y})");
            }
        }
    }
}

fn worksheet_request() -> RenderRequest {
    RenderRequest {
        sheet: SheetIndex::new(0),
        revision: RevisionToken {
            workbook_id: 1,
            revision: 0,
        },
        viewport: WorksheetViewport::aligned(CellCoord { row: 1, col: 1 }, 200, 80),
        theme: CanvasTheme::light(),
        overlays: Default::default(),
    }
}

// The worker loads a second instance of this test module.
#[wasm_bindgen]
pub fn render_worker_test_frame(bytes: &[u8]) -> Result<ImageBitmap, JsValue> {
    let (_, bitmap) = WorkerRasterizer::new()?.render(bytes)?;
    Ok(bitmap)
}

#[wasm_bindgen(module = "/tests/browser/canvas2d-worker.js")]
extern "C" {
    fn render_in_worker(bytes: &[u8], module: JsValue) -> js_sys::Promise;
}

#[wasm_bindgen_test]
async fn dedicated_worker_matches_the_page_at_fractional_scale() {
    let size = CanvasSize { w: 200.0, h: 80.0 };
    let metrics = CanvasMetrics::new(size, 1.25).unwrap();
    let ctx = context();
    let mut session =
        CanvasSession::new(Canvas2dSceneBackend::new(ctx.canvas().unwrap(), metrics).unwrap());
    let mut workbook = UserModel::new_empty("worker", "en", "UTC", "en").unwrap();
    workbook.set_user_input(0, 1, 1, "A1").unwrap();
    let request = worksheet_request();
    let read = || ctx.get_image_data(0.0, 0.0, 250.0, 100.0).unwrap().data().0;
    session.render(&workbook, &request).unwrap();
    let expected = read();
    assert!(expected.iter().any(|value| *value != 0));

    session.invalidate_output();
    let candidate = session.prepare_frame(&workbook, &request).unwrap();
    let (scene, _) = candidate.layers().unwrap();
    let bytes = WorkerFrame {
        attempt: 1,
        grid_id: 1,
        size,
        dpr: metrics.dpr(),
        layers: WorkerLayers::Full {
            grid: scene.grid.clone(),
            overlay: scene.overlay.clone(),
        },
    }
    .encode()
    .unwrap();
    let bitmap =
        wasm_bindgen_futures::JsFuture::from(render_in_worker(&bytes, wasm_bindgen::module()))
            .await
            .unwrap()
            .dyn_into::<ImageBitmap>()
            .unwrap();
    let result = session.present_external_frame(candidate, |page| page.present_bitmap(&bitmap));
    bitmap.close();
    result.unwrap();
    let actual = read();
    let (width, _) = metrics.backing_size();
    for (index, (worker, page)) in actual
        .as_chunks::<4>()
        .0
        .iter()
        .zip(expected.as_chunks::<4>().0)
        .enumerate()
    {
        let x = index as u32 % width;
        let y = index as u32 / width;
        assert_eq!(worker, page, "Worker and page differ at pixel ({x}, {y})");
    }
}

#[wasm_bindgen_test]
fn page_renders_when_offscreen_canvas_is_unavailable() {
    let global = js_sys::global();
    let name = JsValue::from_str("OffscreenCanvas");
    let original = js_sys::Reflect::get(&global, &name).unwrap();
    let ctx = context();
    let metrics = CanvasMetrics::new(CanvasSize { w: 8.0, h: 8.0 }, 1.25).unwrap();
    js_sys::Reflect::set(&global, &name, &JsValue::UNDEFINED).unwrap();
    let result = Canvas2dSceneBackend::new(ctx.canvas().unwrap(), metrics);
    js_sys::Reflect::set(&global, &name, &original).unwrap();
    let mut page = result.unwrap();
    let grid = fill_scene(rect(), "red");
    let overlay = fill_scene(rect(), "blue");
    let staged = page.stage_frame(&grid).unwrap();
    page.commit_frame(staged).unwrap();
    assert_eq!(pixel(&ctx), [255, 0, 0, 255]);
    let staged = page
        .stage_layers(
            &FrameScene {
                grid: &grid,
                overlay: &overlay,
            },
            FrameChange::OverlayOnly,
        )
        .unwrap();
    page.commit_frame(staged).unwrap();
    assert_eq!(pixel(&ctx), [0, 0, 255, 255]);
}

#[wasm_bindgen_test]
fn unchanged_offscreen_session_returns_a_complete_bitmap_after_each_transfer() {
    let metrics = CanvasMetrics::new(CanvasSize { w: 200.0, h: 80.0 }, 1.0).unwrap();
    let mut session = CanvasSession::new(OffscreenSceneBackend::new(metrics).unwrap());
    let workbook = UserModel::new_empty("surface", "en", "UTC", "en").unwrap();
    let request = worksheet_request();
    let ctx = context();
    let canvas = ctx.canvas().unwrap();
    canvas.set_width(200);
    canvas.set_height(80);
    let read = || ctx.get_image_data(0.0, 0.0, 200.0, 80.0).unwrap().data().0;

    session.render(&workbook, &request).unwrap();
    let snapshot = |session: &CanvasSession<OffscreenSceneBackend>| {
        draw_bitmap(
            &ctx,
            session
                .backend()
                .surface()
                .unwrap()
                .transfer_to_image_bitmap()
                .unwrap(),
        );
        read()
    };
    let first = snapshot(&session);
    assert!(first.iter().any(|value| *value != 0));
    let next = session.render(&workbook, &request).unwrap();
    assert!(next.grid_reused);
    assert_eq!(snapshot(&session), first);
    assert_eq!(snapshot(&session), first);
}

#[wasm_bindgen_test]
fn offscreen_reuses_the_committed_grid_after_surface_and_bitmap_transfers() {
    let metrics = CanvasMetrics::new(CanvasSize { w: 8.0, h: 8.0 }, 1.0).unwrap();
    let mut offscreen = OffscreenSceneBackend::new(metrics).unwrap();
    let grid = fill_scene(rect(), "red");
    let empty = grid.empty_like();
    let staged = offscreen.stage_frame(&grid).unwrap();
    assert!(offscreen.stage_overlay(&empty).is_err());
    offscreen.commit_frame(staged).unwrap();
    let canvas = context();
    draw_bitmap(
        &canvas,
        offscreen
            .surface()
            .unwrap()
            .transfer_to_image_bitmap()
            .unwrap(),
    );
    assert_eq!(pixel(&canvas), [255, 0, 0, 255]);

    // A full frame staged for later can neither replace the retained grid
    // nor make an overlay-only frame replay the supplied grid commands.
    let other_grid = fill_scene(rect(), "blue");
    let _uncommitted = offscreen.stage_frame(&other_grid).unwrap();
    let frame = FrameScene {
        grid: &other_grid,
        overlay: &empty,
    };
    let staged = offscreen
        .stage_layers(&frame, FrameChange::OverlayOnly)
        .unwrap();
    draw_bitmap(&canvas, offscreen.commit_bitmap(staged).unwrap());
    assert!(offscreen.surface().is_none());
    assert_eq!(pixel(&canvas), [255, 0, 0, 255]);

    let staged = offscreen.stage_overlay(&empty).unwrap();
    draw_bitmap(&canvas, offscreen.commit_bitmap(staged).unwrap());
    assert_eq!(pixel(&canvas), [255, 0, 0, 255]);
}

#[wasm_bindgen_test]
fn offscreen_commit_rejects_a_frame_for_different_metrics() {
    let size = CanvasSize { w: 8.0, h: 8.0 };
    let mut source = OffscreenSceneBackend::new(CanvasMetrics::new(size, 1.0).unwrap()).unwrap();
    let mut target = OffscreenSceneBackend::new(CanvasMetrics::new(size, 1.25).unwrap()).unwrap();
    let grid = fill_scene(rect(), "red");
    let staged = source.stage_frame(&grid).unwrap();
    assert!(target.commit_bitmap(staged).is_err());
    assert!(target.stage_overlay(&grid.empty_like()).is_err());
}

#[wasm_bindgen_test]
fn overlay_only_rejects_a_mismatched_grid_viewport_with_an_empty_overlay() {
    let ctx = context();
    let metrics = CanvasMetrics::new(CanvasSize { w: 8.0, h: 8.0 }, 1.0).unwrap();
    let mut backend = Canvas2dSceneBackend::new(ctx.canvas().unwrap(), metrics).unwrap();
    let mut grid = fill_scene(rect(), "red");
    let staged = backend.stage_frame(&grid).unwrap();
    backend.commit_frame(staged).unwrap();

    grid.clip.width = 4;
    let overlay = grid.empty_like();
    let frame = FrameScene {
        grid: &grid,
        overlay: &overlay,
    };
    assert!(
        backend
            .stage_layers(&frame, FrameChange::OverlayOnly)
            .is_err()
    );
    assert_eq!(pixel(&ctx), [255, 0, 0, 255]);
}

#[wasm_bindgen_test]
fn commit_restores_the_presentation_context() {
    let ctx = context();
    let metrics = CanvasMetrics::new(CanvasSize { w: 8.0, h: 8.0 }, 1.0).unwrap();
    let mut backend = Canvas2dSceneBackend::new(ctx.canvas().unwrap(), metrics).unwrap();
    for (color, expected) in [("red", [255, 0, 0, 255]), ("blue", [0, 0, 255, 255])] {
        let staged = backend.stage_frame(&fill_scene(rect(), color)).unwrap();
        ctx.begin_path();
        ctx.rect(0.0, 0.0, 1.0, 1.0);
        ctx.clip();
        ctx.translate(1.0, 1.0).unwrap();
        ctx.set_global_alpha(0.5);
        ctx.set_global_composite_operation("source-over").unwrap();

        backend.commit_frame(staged).unwrap();
        assert_eq!(pixel(&ctx), expected);
    }
}

#[wasm_bindgen_test]
fn commit_rejects_a_changed_backing_size() {
    let ctx = context();
    let canvas = ctx.canvas().unwrap();
    let metrics = CanvasMetrics::new(CanvasSize { w: 8.0, h: 8.0 }, 1.0).unwrap();
    let mut backend = Canvas2dSceneBackend::new(canvas.clone(), metrics).unwrap();
    let staged = backend.stage_frame(&fill_scene(rect(), "red")).unwrap();

    canvas.set_width(4);
    assert!(backend.commit_frame(staged).is_err());
    assert_eq!(canvas.width(), 4);
    assert_eq!(pixel(&ctx), [0, 0, 0, 0]);
}

#[wasm_bindgen_test]
fn both_backends_reject_an_empty_backing_dimension() {
    for (w, h) in [(0.0, 8.0), (8.0, 0.0), (0.5, 8.0), (8.0, 0.5)] {
        let metrics = CanvasMetrics::new(CanvasSize { w, h }, 1.0).unwrap();
        let mut html = Canvas2dSceneBackend::new(context().canvas().unwrap(), metrics).unwrap();
        let mut offscreen = OffscreenSceneBackend::new(metrics).unwrap();
        let (width, height) = metrics.logical_extent();
        let scene = GridScene {
            clip: PixelRect {
                width,
                height,
                ..rect()
            },
            passes: Vec::new(),
        };
        assert!(html.stage_frame(&scene).is_err());
        assert!(offscreen.stage_frame(&scene).is_err());
        assert!(offscreen.surface().is_none());
    }
}

#[wasm_bindgen_test]
fn removing_an_overlay_restores_transparent_grid_pixels() {
    let ctx = context();
    let metrics = CanvasMetrics::new(CanvasSize { w: 8.0, h: 8.0 }, 1.0).unwrap();
    let mut backend = Canvas2dSceneBackend::new(ctx.canvas().unwrap(), metrics).unwrap();
    let grid = fill_scene(
        PixelRect {
            width: 1,
            height: 1,
            ..rect()
        },
        "blue",
    );
    let overlay = fill_scene(rect(), "red");
    let staged = backend
        .stage_layers(
            &FrameScene {
                grid: &grid,
                overlay: &overlay,
            },
            FrameChange::Full,
        )
        .unwrap();
    backend.commit_frame(staged).unwrap();
    assert_eq!(pixel(&ctx), [255, 0, 0, 255]);

    let empty_overlay = overlay.empty_like();
    let staged = backend
        .stage_layers(
            &FrameScene {
                grid: &grid,
                overlay: &empty_overlay,
            },
            FrameChange::OverlayOnly,
        )
        .unwrap();
    backend.commit_frame(staged).unwrap();
    assert_eq!(pixel(&ctx), [0, 0, 0, 0]);
    assert_eq!(
        ctx.get_image_data(0.0, 0.0, 1.0, 1.0).unwrap().data().0,
        [0, 0, 255, 255]
    );
}

#[wasm_bindgen_test]
fn retained_canvas_keeps_the_overlay_clip() {
    let ctx = context();
    let metrics = CanvasMetrics::new(CanvasSize { w: 8.0, h: 8.0 }, 1.0).unwrap();
    let mut backend = Canvas2dSceneBackend::new(ctx.canvas().unwrap(), metrics).unwrap();
    let mut grid = SceneBuilder::default();
    grid.rect_fill(rect(), "#ffffff");
    let grid = GridScene {
        clip: rect(),
        passes: vec![grid.finish()],
    };
    let mut overlay = SceneBuilder::default();
    overlay.rect_fill(rect(), "#ff0000");
    let overlay = GridScene {
        clip: PixelRect {
            top_left: Point { x: 1, y: 1 },
            width: 3,
            height: 3,
        },
        passes: vec![overlay.finish()],
    };
    let staged = backend.stage_frame(&grid).unwrap();
    backend.commit_frame(staged).unwrap();
    let frame = FrameScene {
        grid: &grid,
        overlay: &overlay,
    };
    let staged = backend
        .stage_layers(&frame, FrameChange::OverlayOnly)
        .unwrap();
    backend.commit_frame(staged).unwrap();

    assert_eq!(pixel(&ctx), [255, 0, 0, 255]);
    let outside = ctx.get_image_data(4.0, 2.0, 1.0, 1.0).unwrap().data().0;
    assert_eq!(outside, [255, 255, 255, 255]);
}

#[wasm_bindgen_test]
fn colors_distinguish_static_prefixes_and_changed_borrowed_values() {
    let ctx = context();
    let painter = CanvasPainter::new(ctx.clone());
    let full: &'static str = "#123456";
    let short: &'static str = &full[..4];
    for (color, expected) in [
        (full, [0x12, 0x34, 0x56, 255]),
        (short, [0x11, 0x22, 0x33, 255]),
        (full, [0x12, 0x34, 0x56, 255]),
    ] {
        painter.rect_fill(rect(), color);
        assert_eq!(pixel(&ctx), expected);
    }
    let mut color = String::from(full);
    painter.rect_fill(rect(), &color);
    assert_eq!(pixel(&ctx), [0x12, 0x34, 0x56, 255]);
    color.clear();
    color.push_str("#abcdef");
    painter.rect_fill(rect(), &color);
    assert_eq!(pixel(&ctx), [0xab, 0xcd, 0xef, 255]);

    // A gradient replaces the context fill without storing a string.
    // The same color after the gradient needs a new context binding.
    painter.rect_fill_hgradient(rect(), "red", "blue");
    painter.rect_fill(rect(), &color);
    assert_eq!(pixel(&ctx), [0xab, 0xcd, 0xef, 255]);
}

fn paint_state(painter: &CanvasPainter, color: &str, font: &str) {
    painter.rect_fill(rect(), color);
    painter.rect_stroke(rect(), color, 1.0);
    painter.fill_text(
        "",
        iron_canvas_core::geometry::path::PointF::new(0.0, 0.0),
        font,
        color,
        TextAlign::Start,
        TextBaseline::Top,
    );
}

fn assert_green_state(ctx: &CanvasRenderingContext2d) {
    assert_eq!(ctx.fill_style().as_string().unwrap(), "#00ff00");
    assert_eq!(ctx.stroke_style().as_string().unwrap(), "#00ff00");
    assert_eq!(ctx.font(), "30px serif");
    assert_eq!(pixel(ctx), [0, 255, 0, 255]);
}

#[wasm_bindgen_test]
fn restored_context_rebinds_fill_stroke_and_font() {
    let ctx = context();
    let painter = CanvasPainter::new(ctx.clone());
    paint_state(&painter, "#ff0000", "10px serif");
    painter.push_clip(rect());
    paint_state(&painter, "#0000ff", "20px serif");
    painter.push_clip(rect());
    paint_state(&painter, "#00ff00", "30px serif");

    // Each restore changes the browser state. Set each requested value again.
    for _ in 0..2 {
        painter.pop_clip();
        paint_state(&painter, "#00ff00", "30px serif");
        assert_green_state(&ctx);
    }

    ctx.set_fill_style_str("red");
    ctx.set_stroke_style_str("red");
    ctx.set_font("10px serif");
    paint_state(&painter, "#00ff00", "30px serif");
    assert_green_state(&ctx);
}

#[wasm_bindgen_test]
fn measurements_use_the_requested_font_after_context_changes() {
    let ctx = context();
    let painter = CanvasPainter::new(ctx.clone());
    let narrow = painter.measure_text_width("iiiiWW", "10px monospace");
    assert!(narrow > 0.0);
    ctx.set_font("40px serif");
    assert_eq!(
        painter.measure_text_width("iiiiWW", "10px monospace"),
        narrow
    );
    assert_eq!(ctx.font(), "10px monospace");
    let wide = painter.measure_text_width("iiiiWW", "20px monospace");
    assert!(wide > narrow * 1.9);

    ctx.set_text_baseline("top");
    let small = painter
        .font_metrics("10px monospace")
        .expect("browser font metrics");
    ctx.set_font("40px serif");
    let repeated = painter
        .font_metrics("10px monospace")
        .expect("browser font metrics");
    assert_eq!(small, repeated);
    assert_eq!(ctx.font(), "10px monospace");
    assert_eq!(ctx.text_baseline(), "top");
    let large = painter
        .font_metrics("20px monospace")
        .expect("browser font metrics");
    assert!(large.ascent + large.descent > small.ascent + small.descent);
}
