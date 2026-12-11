//! Build the worksheet gallery images from the bundled workbooks.

use std::{
    error::Error,
    fmt::Write as _,
    fs,
    io::Write as _,
    path::Path,
    process::{Command, Stdio},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use doom_workbook::workbook::Game;
use iron_canvas_core::CanvasTheme;
use iron_canvas_export::{CellRange, SheetIndex, render_worksheet_svg};
use iron_canvas_ironcalc::WorksheetContext;
use ironcalc::import::load_from_xlsx;
use ironcalc_base::{UserModel, expressions::types::Area};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn main() -> Result<()> {
    let pages = Path::new(env!("CARGO_MANIFEST_DIR"));
    let examples = pages.parent().ok_or("Missing examples directory.")?;
    let previews = pages.join("previews");
    fs::create_dir_all(&previews)?;

    export_wordle(&examples.join("wordle-web/assets/wordle.xlsx"), &previews)?;
    export_doom(&examples.join("doom-web/assets/Doom.xlsx"), &previews)?;
    Ok(())
}

fn export_wordle(source: &Path, previews: &Path) -> Result<()> {
    let path = source.to_str().ok_or("Wordle workbook path needs UTF-8.")?;
    let model = load_from_xlsx(path, "en", "UTC", "en")?;
    let sheet = SheetIndex::new(
        model
            .workbook
            .worksheets
            .iter()
            .position(|sheet| sheet.name == "Wordle")
            .ok_or("Missing Wordle worksheet.")? as u32,
    );
    let mut workbook = UserModel::from_model(model);
    workbook.pause_evaluation();

    // Fix the date so the same guesses produce the same results on each run.
    let formula = workbook
        .get_model()
        .get_cell_formula(sheet.get(), 2, 14)?
        .filter(|formula| formula.contains("TODAY()"))
        .ok_or("The daily answer formula in Wordle!N2 has changed.")?;
    let formula = formula.replace("TODAY()", "DATE(2024,1,24)");
    workbook.set_user_array_formula(sheet.get(), 2, 14, 1, 1, &formula)?;
    workbook.range_clear_contents(&Area {
        sheet: sheet.get(),
        row: 4,
        column: 4,
        width: 5,
        height: 6,
    })?;

    let range: CellRange = "B4:K15".parse()?;
    let mut frames = Vec::new();
    for (turn, guess) in ["", "WORLD", "SLATE", "CRANE", "PLANE"]
        .into_iter()
        .enumerate()
    {
        for (index, letter) in guess.chars().enumerate() {
            workbook.set_user_input(
                sheet.get(),
                3 + turn as i32,
                4 + index as i32,
                &letter.to_string(),
            )?;
        }
        workbook.evaluate();
        frames.push(render(&workbook, sheet, range)?);
    }

    let animation = animation(
        &frames[0],
        "Wordle sample guesses",
        6,
        frames.len(),
        |index, x| {
            // Each export starts its clip and gradient IDs at zero.
            let prefix = format!("frame{index}-");
            let frame = frames[index]
                .replace(" id=\"", &format!(" id=\"{prefix}"))
                .replace("url(#", &format!("url(#{prefix}"));
            let (opening, body) = frame.split_once('>').ok_or("Missing SVG root.")?;
            let mut body = body.to_owned();
            if index > 0
                && let Some(start) = body.find("<style>")
            {
                // Embed the common font once for all frames.
                let end = body[start..]
                    .find("</style>")
                    .ok_or("Missing SVG style end.")?;
                body.replace_range(start..start + end + "</style>".len(), "");
            }
            Ok(format!("{opening} x=\"{x}\">{body}"))
        },
    )?;
    fs::write(previews.join("wordle.svg"), &frames[frames.len() - 1])?;
    fs::write(previews.join("wordle-animated.svg"), animation)?;
    Ok(())
}

fn export_doom(source: &Path, previews: &Path) -> Result<()> {
    let mut game = Game::from_bytes(&fs::read(source)?)?;
    let range: CellRange = "A1:CW62".parse()?;
    let still = render(&game.workbook, game.screen, range)?;
    let mut frames = vec![rasterize(&still)?];
    for action in [
        "Forward", "Forward", "Forward", "Forward", "TRight", "TRight", "Forward", "Forward",
        "Forward", "Forward", "Shoot", "Shoot", "TRight", "Shoot", "Shoot", "Forward", "Forward",
    ] {
        game.apply_action(action)?;
        frames.push(rasterize(&render(&game.workbook, game.screen, range)?)?);
    }

    let width = svg_dimension(&still, "width")?;
    let height = svg_dimension(&still, "height")?;
    let animation = animation(&still, "Doom maze movement", 4, frames.len(), |index, x| {
        let png = STANDARD.encode(&frames[index]);
        Ok(format!(
            r#"<image x="{x}" width="{width}" height="{height}" href="data:image/png;base64,{png}"/>"#,
        ))
    })?;
    fs::write(previews.join("doom.svg"), still)?;
    fs::write(previews.join("doom-thumbnail.png"), &frames[0])?;
    fs::write(previews.join("doom-animated.svg"), animation)?;
    Ok(())
}

fn render(workbook: &UserModel<'_>, sheet: SheetIndex, range: CellRange) -> Result<String> {
    Ok(render_worksheet_svg(
        WorksheetContext {
            workbook,
            sheet,
            theme: &CanvasTheme::light(),
        },
        range,
    )?)
}

fn rasterize(svg: &str) -> Result<Vec<u8>> {
    // Draw at the original size so adjacent cell edges stay together.
    let mut child = Command::new("rsvg-convert")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let written = child
        .stdin
        .take()
        .ok_or("Missing SVG input pipe.")?
        .write_all(svg.as_bytes());
    let output = child.wait_with_output()?;
    if !output.status.success() {
        return Err(format!("rsvg-convert failed with {}.", output.status).into());
    }
    written?;
    Ok(output.stdout)
}

fn svg_dimension(svg: &str, name: &str) -> Result<i32> {
    let (opening, _) = svg.split_once('>').ok_or("Missing SVG root.")?;
    let (_, value) = opening
        .split_once(&format!(" {name}=\""))
        .ok_or("Missing SVG dimension.")?;
    Ok(value
        .split('"')
        .next()
        .ok_or("Missing SVG dimension value.")?
        .parse()?)
}

fn animation(
    canvas: &str,
    title: &str,
    seconds: u32,
    count: usize,
    mut frame_svg: impl FnMut(usize, i32) -> Result<String>,
) -> Result<String> {
    let (opening, _) = canvas.split_once('>').ok_or("Missing SVG root.")?;
    let width = svg_dimension(canvas, "width")?;
    let mut svg = format!(r#"{opening} overflow="hidden"><title>{title}</title><g>"#);
    let mut offsets = Vec::with_capacity(count + 1);

    // Move one complete frame into view. Hold the last frame for two intervals.
    for index in 0..count {
        let x = index as i32 * width;
        svg.push_str(&frame_svg(index, x)?);
        offsets.push(format!("{} 0", -x));
    }
    offsets.push(offsets.last().ok_or("No animation frames.")?.clone());
    write!(
        svg,
        r#"<animateTransform attributeName="transform" type="translate" calcMode="discrete" values="{}" dur="{seconds}s" repeatCount="indefinite"/></g></svg>"#,
        offsets.join(";"),
    )?;
    Ok(svg)
}
