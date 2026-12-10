#![cfg(all(unix, any(feature = "svg", feature = "pdf")))]

use iron_canvas_core::CanvasTheme;
use iron_canvas_export::workbook::{WorkbookExportError, export_xlsx};
use ironcalc::export::save_xlsx_to_writer;
use ironcalc_base::UserModel;
use std::{ffi::OsStr, fs, os::unix::ffi::OsStrExt};

fn check_workbook_path(extension: &str, expected_text: &str) {
    let dir = std::env::temp_dir().join(format!(
        "iron-canvas-workbook-path-{}-{extension}",
        std::process::id()
    ));
    fs::create_dir(&dir).unwrap();
    let input = dir.join(OsStr::from_bytes(b"book-\xff.xlsx"));
    let other = dir.join("book-\u{fffd}.xlsx");
    let output = dir.join(format!("out.{extension}"));
    for (path, value) in [(&input, "FIRST"), (&other, "SECOND")] {
        let mut book = UserModel::new_empty("test", "en", "UTC", "en").unwrap();
        book.set_user_input(0, 1, 1, value).unwrap();
        save_xlsx_to_writer(book.get_model(), fs::File::create(path).unwrap()).unwrap();
    }

    let export = || {
        export_xlsx(
            &input,
            &output,
            None,
            "A1".parse().unwrap(),
            &CanvasTheme::light(),
        )
    };
    export().unwrap();
    let document = fs::read(&output).unwrap();
    fs::remove_file(&input).unwrap();
    let missing = export();
    fs::remove_dir_all(dir).unwrap();

    assert!(String::from_utf8_lossy(&document).contains(expected_text));
    assert!(
        matches!(missing, Err(WorkbookExportError::OpenWorkbook { path, .. }) if path == input)
    );
}

#[cfg(feature = "svg")]
#[test]
fn svg_opens_the_requested_unix_path() {
    check_workbook_path("svg", ">FIRST</text>");
}

#[cfg(feature = "pdf")]
#[test]
fn pdf_opens_the_requested_unix_path() {
    check_workbook_path("pdf", "(FIRST) Tj");
}
