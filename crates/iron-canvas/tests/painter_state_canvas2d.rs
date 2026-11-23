#![cfg(target_arch = "wasm32")]

//! Check explicit painter state after clipping and external context changes.

use iron_canvas_canvas2d::{Canvas2dSceneBackend, CanvasPainter, OffscreenSceneBackend};
use iron_canvas_core::{
    CanvasMetrics, CanvasSize, PixelRect, Point,
    painter::{Painter, TextAlign, TextBaseline, TextMetrics},
    scene::{FrameChange, FrameScene, GridScene, RenderBackend, SceneBuilder},
};
use wasm_bindgen::JsCast;
use wasm_bindgen_test::*;
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement};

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
