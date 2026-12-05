#![cfg(feature = "svg")]

use iron_canvas_core::CanvasTheme;
use iron_canvas_export::export_xlsx;
use ironcalc::export::save_xlsx_to_writer;
use ironcalc_base::UserModel;
use std::fs;

#[test]
fn formula_with_control_characters_exports_as_valid_svg() {
    let stem = format!("iron-canvas-svg-formula-text-{}", std::process::id());
    let input = std::env::temp_dir().join(format!("{stem}.xlsx"));
    let output = input.with_extension("svg");
    let mut workbook = UserModel::new_empty("formula-text", "en", "UTC", "en").unwrap();
    // Save a valid cached value. The export recalculates the formula with B1 set to 7.
    workbook.set_user_input(0, 1, 2, "65").unwrap();
    workbook
        .set_user_input(0, 1, 1, r#"="A"&CHAR(B1)&"<&"&CHAR(B1-6)&"B""#)
        .unwrap();
    workbook.pause_evaluation();
    workbook.set_user_input(0, 1, 2, "7").unwrap();
    save_xlsx_to_writer(workbook.get_model(), fs::File::create(&input).unwrap()).unwrap();

    export_xlsx(
        &input,
        &output,
        None,
        "A1".parse().unwrap(),
        &CanvasTheme::light(),
    )
    .unwrap();
    let svg = fs::read_to_string(&output).unwrap();
    fs::remove_file(input).unwrap();
    fs::remove_file(output).unwrap();

    let document = roxmltree::Document::parse(&svg).expect("exported SVG must be valid XML");
    assert!(document.descendants().any(|node| {
        node.has_tag_name(("http://www.w3.org/2000/svg", "text"))
            && node.text() == Some("A\u{fffd}<&\u{fffd}B")
    }));
}
