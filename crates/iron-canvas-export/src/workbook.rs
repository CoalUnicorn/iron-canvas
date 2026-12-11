//! XLSX loading, worksheet-range preparation, and file export.
//!
//! Worksheet scenes are still compiled by `iron-canvas-ironcalc`; this module
//! sizes the requested range and sends that prepared scene to the SVG or PDF
//! backend.

use std::{
    error::Error,
    fmt, fs, io,
    path::{Path, PathBuf},
};

use iron_canvas_core::{CanvasTheme, CellCoord, scene::SceneClipError};
#[cfg(any(feature = "svg", feature = "pdf"))]
use iron_canvas_core::{painter::TextMetrics, scene::RenderBackend};
use iron_canvas_ironcalc::{
    LAST_COLUMN, LAST_ROW, SheetIndex, WorksheetCompileError, WorksheetContext,
};
#[cfg(any(feature = "svg", feature = "pdf"))]
use iron_canvas_ironcalc::{PreparedWorksheet, WorksheetCompiler, WorksheetViewport};
use ironcalc::{
    error::XlsxError,
    import::{load_from_xlsx, load_from_xlsx_bytes},
};
use ironcalc_base::{Model, UserModel};

#[cfg(any(feature = "svg", feature = "pdf"))]
const HEADER_HEIGHT: i32 = 24;
const MAX_VISIBLE_CELLS: i64 = 50_000;
#[cfg(any(feature = "svg", feature = "pdf"))]
const MAX_PAGE_DIMENSION: i32 = 20_000;
#[cfg(any(feature = "svg", feature = "pdf"))]
const MAX_PAGE_PIXELS: i64 = 100_000_000;

/// An inclusive rectangular worksheet selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellRange {
    first: CellCoord,
    last: CellCoord,
}

impl CellRange {
    /// Create a checked, inclusive cell range.
    pub fn new(first: CellCoord, last: CellCoord) -> Result<Self, String> {
        if !(1..=LAST_ROW).contains(&first.row)
            || !(1..=LAST_ROW).contains(&last.row)
            || !(1..=LAST_COLUMN).contains(&first.col)
            || !(1..=LAST_COLUMN).contains(&last.col)
        {
            return Err("cell range is outside worksheet bounds".to_owned());
        }
        if first.row > last.row || first.col > last.col {
            return Err("range start must be above and left of its end".to_owned());
        }
        let cells = (i64::from(last.row) - i64::from(first.row) + 1)
            * (i64::from(last.col) - i64::from(first.col) + 1);
        if cells > MAX_VISIBLE_CELLS {
            return Err(format!(
                "range contains more than {MAX_VISIBLE_CELLS} cells"
            ));
        }
        Ok(Self { first, last })
    }

    pub const fn first(self) -> CellCoord {
        self.first
    }

    pub const fn last(self) -> CellCoord {
        self.last
    }
}

impl std::str::FromStr for CellRange {
    type Err = String;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        parse_range(input)
    }
}

/// Errors raised while loading, compiling, or writing an XLSX export.
#[derive(Debug)]
pub enum WorkbookExportError {
    UnsupportedOutput(PathBuf),
    FeatureDisabled(&'static str),
    OpenWorkbook { path: PathBuf, message: String },
    SheetSelection(String),
    Viewport(String),
    Compile(WorksheetCompileError),
    Clip(SceneClipError),
    Backend(&'static str),
    Write { path: PathBuf, source: io::Error },
}

impl fmt::Display for WorkbookExportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedOutput(path) => {
                write!(
                    f,
                    "output path must end in .svg or .pdf: {}",
                    path.display()
                )
            }
            Self::FeatureDisabled(format) => {
                write!(f, "the {format} export feature is not enabled")
            }
            Self::OpenWorkbook { path, message } => {
                write!(f, "could not open {}: {message}", path.display())
            }
            Self::SheetSelection(message) | Self::Viewport(message) => f.write_str(message),
            Self::Compile(error) => write!(f, "could not compile worksheet: {error}"),
            Self::Clip(error) => write!(f, "could not export scene: {error}"),
            Self::Backend(message) => f.write_str(message),
            Self::Write { path, source } => {
                write!(f, "could not write {}: {source}", path.display())
            }
        }
    }
}

impl Error for WorkbookExportError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Compile(error) => Some(error),
            Self::Clip(error) => Some(error),
            Self::Write { source, .. } => Some(source),
            _ => None,
        }
    }
}

/// Load an `.xlsx` workbook and export the selected worksheet range.
///
/// `sheet` accepts a case-insensitive worksheet name or a zero-based index.
/// An in-range index takes precedence. Use `name:0` to select a worksheet
/// named `0`. A number outside the index range can match a worksheet name.
/// When omitted, the first worksheet is exported. The output extension chooses
/// SVG or PDF; the workbook's frozen rows and columns remain visible.
/// A hidden first row or column moves the origin to the first visible cell.
/// A range with no visible rows or columns is an error.
/// Formulas are evaluated after import. Export does not use cached XLSX results.
///
/// Returns the zero-based index of the worksheet exported.
pub fn export_xlsx(
    input_path: impl AsRef<Path>,
    output_path: impl AsRef<Path>,
    sheet: Option<&str>,
    range: CellRange,
    theme: &CanvasTheme,
) -> Result<SheetIndex, WorkbookExportError> {
    let input_path = input_path.as_ref();
    let output_path = output_path.as_ref();
    let format = output_format(output_path)?;
    let mut workbook = load_workbook(input_path)
        .map(UserModel::from_model)
        .map_err(|error| WorkbookExportError::OpenWorkbook {
            path: input_path.to_owned(),
            message: error.to_string(),
        })?;
    workbook.evaluate();
    let sheet = resolve_sheet(&workbook, sheet).map_err(WorkbookExportError::SheetSelection)?;

    match format {
        OutputFormat::Svg => write_svg(
            WorksheetContext {
                workbook: &workbook,
                sheet,
                theme,
            },
            range,
            output_path,
        )?,
        OutputFormat::Pdf => write_pdf(
            WorksheetContext {
                workbook: &workbook,
                sheet,
                theme,
            },
            range,
            output_path,
        )?,
    }
    Ok(sheet)
}

fn load_workbook(path: &Path) -> Result<Model<'static>, XlsxError> {
    if let Some(path) = path.to_str() {
        return load_from_xlsx(path, "en", "UTC", "en");
    }

    // IronCalc accepts only UTF-8 paths. Open the native path before converting
    // the file stem to text for the workbook title.
    let bytes = fs::read(path)?;
    let title = path
        .file_stem()
        .ok_or_else(|| XlsxError::IO("Could not extract workbook name".to_owned()))?
        .to_string_lossy();
    let workbook = load_from_xlsx_bytes(&bytes, &title, "en", "UTC")?;
    Model::from_workbook(workbook, "en").map_err(XlsxError::Workbook)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutputFormat {
    Svg,
    Pdf,
}

fn output_format(path: &Path) -> Result<OutputFormat, WorkbookExportError> {
    match path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("svg") => Ok(OutputFormat::Svg),
        Some("pdf") => Ok(OutputFormat::Pdf),
        _ => Err(WorkbookExportError::UnsupportedOutput(path.to_owned())),
    }
}

#[cfg(feature = "svg")]
fn write_svg(
    context: WorksheetContext<'_, '_>,
    range: CellRange,
    output_path: &Path,
) -> Result<(), WorkbookExportError> {
    let document = render_worksheet_svg(context, range)?;
    write_output(output_path, document.as_bytes())
}

/// Render a range from a calculated workbook without reading or writing files.
#[cfg(feature = "svg")]
pub fn render_worksheet_svg(
    context: WorksheetContext<'_, '_>,
    range: CellRange,
) -> Result<String, WorkbookExportError> {
    let mut backend = crate::SvgSceneBackend::new();
    let prepared = prepare(context, range, backend.metrics())?;
    let staged = backend
        .stage_frame(&prepared.scene)
        .map_err(WorkbookExportError::Clip)?;
    backend
        .commit_frame(staged)
        .map_err(WorkbookExportError::Clip)?;
    backend
        .document()
        .map(str::to_owned)
        .ok_or(WorkbookExportError::Backend(
            "SVG backend did not produce a document",
        ))
}

#[cfg(not(feature = "svg"))]
fn write_svg(
    _context: WorksheetContext<'_, '_>,
    _range: CellRange,
    _output_path: &Path,
) -> Result<(), WorkbookExportError> {
    Err(WorkbookExportError::FeatureDisabled("SVG"))
}

#[cfg(feature = "pdf")]
fn write_pdf(
    context: WorksheetContext<'_, '_>,
    range: CellRange,
    output_path: &Path,
) -> Result<(), WorkbookExportError> {
    let mut backend = crate::PdfSceneBackend::new();
    let prepared = prepare(context, range, backend.metrics())?;
    let staged = backend
        .stage_frame(&prepared.scene)
        .map_err(WorkbookExportError::Clip)?;
    backend
        .commit_frame(staged)
        .map_err(WorkbookExportError::Clip)?;
    let document = backend.document().ok_or(WorkbookExportError::Backend(
        "PDF backend did not produce a document",
    ))?;
    write_output(output_path, document)
}

#[cfg(not(feature = "pdf"))]
fn write_pdf(
    _context: WorksheetContext<'_, '_>,
    _range: CellRange,
    _output_path: &Path,
) -> Result<(), WorkbookExportError> {
    Err(WorkbookExportError::FeatureDisabled("PDF"))
}

#[cfg(any(feature = "svg", feature = "pdf"))]
fn write_output(output_path: &Path, document: &[u8]) -> Result<(), WorkbookExportError> {
    fs::write(output_path, document).map_err(|source| WorkbookExportError::Write {
        path: output_path.to_owned(),
        source,
    })
}

#[cfg(any(feature = "svg", feature = "pdf"))]
fn prepare(
    context: WorksheetContext<'_, '_>,
    range: CellRange,
    metrics: &dyn TextMetrics,
) -> Result<PreparedWorksheet, WorkbookExportError> {
    // Measure the fixed label once for the page size and the compiler.
    let measured_header_width = WorksheetCompiler::row_header_width(metrics);
    let viewport = viewport_for_range(
        context.workbook,
        context.sheet,
        range,
        measured_header_width,
    )
    .map_err(WorkbookExportError::Viewport)?;
    WorksheetCompiler::new()
        .prepare_with_header_width(context, viewport, metrics, measured_header_width)
        .map_err(WorkbookExportError::Compile)
}

#[cfg(any(feature = "svg", feature = "pdf"))]
fn viewport_for_range(
    workbook: &UserModel<'_>,
    sheet: SheetIndex,
    range: CellRange,
    measured_header_width: Option<i32>,
) -> Result<WorksheetViewport, String> {
    let frozen_rows = workbook
        .get_frozen_rows_count(sheet.get())
        .map_err(|error| format!("could not read frozen rows: {error}"))?;
    let frozen_columns = workbook
        .get_frozen_columns_count(sheet.get())
        .map_err(|error| format!("could not read frozen columns: {error}"))?;
    if !(0..=LAST_ROW).contains(&frozen_rows) || !(0..=LAST_COLUMN).contains(&frozen_columns) {
        return Err("workbook has invalid frozen pane bounds".to_owned());
    }

    let visible_rows = visible_axis_count(range.first.row, range.last.row, frozen_rows);
    let visible_columns = visible_axis_count(range.first.col, range.last.col, frozen_columns);
    if visible_rows * visible_columns > MAX_VISIBLE_CELLS {
        return Err(format!(
            "range expands to more than {MAX_VISIBLE_CELLS} visible cells (including frozen panes)"
        ));
    }

    let rows = summed_axis_extent(
        workbook,
        sheet,
        true,
        range.first.row,
        range.last.row,
        frozen_rows,
    )?;
    let columns = summed_axis_extent(
        workbook,
        sheet,
        false,
        range.first.col,
        range.last.col,
        frozen_columns,
    )?;
    // The compiler rejects an origin with zero extent. Move a hidden first
    // cell to the first visible cell in the requested range.
    let first_row = visible_export_origin(
        workbook,
        sheet,
        true,
        range.first.row,
        range.last.row,
        frozen_rows,
    )?;
    let first_column = visible_export_origin(
        workbook,
        sheet,
        false,
        range.first.col,
        range.last.col,
        frozen_columns,
    )?;
    // The compiler reserves the same header width. A shared width keeps the
    // complete last column inside the page bounds.
    let header_width = measured_header_width
        .ok_or_else(|| "text metrics returned an invalid row-header width".to_owned())?;
    let width = header_width
        .checked_add(columns)
        .ok_or_else(|| "page width overflows".to_owned())?;
    let height = HEADER_HEIGHT
        .checked_add(rows)
        .ok_or_else(|| "page height overflows".to_owned())?;
    if width <= 0
        || height <= 0
        || width > MAX_PAGE_DIMENSION
        || height > MAX_PAGE_DIMENSION
        || i64::from(width) * i64::from(height) > MAX_PAGE_PIXELS
    {
        return Err(format!(
            "requested page is {width}x{height}px; maximum is {MAX_PAGE_DIMENSION}x{MAX_PAGE_DIMENSION}px"
        ));
    }

    Ok(WorksheetViewport::aligned(
        CellCoord {
            row: first_row,
            col: first_column,
        },
        width,
        height,
    ))
}

#[cfg(any(feature = "svg", feature = "pdf"))]
fn visible_export_origin(
    workbook: &UserModel<'_>,
    sheet: SheetIndex,
    rows: bool,
    first: i32,
    last: i32,
    frozen: i32,
) -> Result<i32, String> {
    for index in first..=last {
        let extent = if rows {
            workbook.get_row_height(sheet.get(), index)
        } else {
            workbook.get_column_width(sheet.get(), index)
        }
        .map_err(|error| {
            let axis = if rows { "row height" } else { "column width" };
            format!("could not read {axis} for index {index}: {error}")
        })?;
        if !extent.is_finite() || extent < 0.0 || extent.round() > f64::from(i32::MAX) {
            return Err(format!("invalid worksheet extent at index {index}"));
        }
        if extent.round() > 0.0 {
            // An aligned origin inside the frozen band stays accepted. Outside
            // the band, move the origin to this first visible cell.
            return Ok(if first <= frozen { first } else { index });
        }
    }
    let axis = if rows { "rows" } else { "columns" };
    Err(format!("requested range has no visible {axis}"))
}

#[cfg(any(feature = "svg", feature = "pdf"))]
fn visible_axis_count(first: i32, last: i32, frozen: i32) -> i64 {
    let frozen_count = i64::from(frozen);
    let scrolling_first = first.max(frozen.saturating_add(1));
    let scrolling_count = if scrolling_first <= last {
        i64::from(last) - i64::from(scrolling_first) + 1
    } else {
        0
    };
    frozen_count + scrolling_count
}

#[cfg(any(feature = "svg", feature = "pdf"))]
fn summed_axis_extent(
    workbook: &UserModel<'_>,
    sheet: SheetIndex,
    rows: bool,
    first: i32,
    last: i32,
    frozen: i32,
) -> Result<i32, String> {
    let mut total = 0_i32;
    if frozen > 0 {
        total = sum_extent(workbook, sheet, rows, 1, frozen)?;
    }
    let scrolling_first = first.max(frozen.saturating_add(1));
    if scrolling_first <= last {
        total = total
            .checked_add(sum_extent(workbook, sheet, rows, scrolling_first, last)?)
            .ok_or_else(|| "worksheet dimensions overflow".to_owned())?;
    }
    Ok(total)
}

#[cfg(any(feature = "svg", feature = "pdf"))]
fn sum_extent(
    workbook: &UserModel<'_>,
    sheet: SheetIndex,
    rows: bool,
    first: i32,
    last: i32,
) -> Result<i32, String> {
    let mut total = 0_i32;
    for index in first..=last {
        let extent = if rows {
            workbook.get_row_height(sheet.get(), index)
        } else {
            workbook.get_column_width(sheet.get(), index)
        }
        .map_err(|error| {
            let axis = if rows { "row height" } else { "column width" };
            format!("could not read {axis} for index {index}: {error}")
        })?;
        if !extent.is_finite() || extent < 0.0 || extent.round() > f64::from(i32::MAX) {
            return Err(format!("invalid worksheet extent at index {index}"));
        }
        total = total
            .checked_add(extent.round() as i32)
            .ok_or_else(|| "worksheet dimensions overflow".to_owned())?;
    }
    Ok(total)
}

fn resolve_sheet(workbook: &UserModel<'_>, selector: Option<&str>) -> Result<SheetIndex, String> {
    let sheets = workbook.get_worksheets_properties();
    if sheets.is_empty() {
        return Err("workbook has no worksheets".to_owned());
    }
    let Some(selector) = selector else {
        return Ok(SheetIndex::new(0));
    };

    // A worksheet name cannot contain a colon. The prefix can therefore
    // select a numeric name without changing what an existing index selects.
    let (name, index) = match selector.strip_prefix("name:") {
        Some(name) => (name, None),
        None => (selector, selector.parse::<usize>().ok()),
    };
    let selected = index
        .filter(|&index| index < sheets.len())
        .or_else(|| sheets.iter().position(|sheet| sheet.name == name))
        .or_else(|| {
            // IronCalc compares worksheet names using Unicode uppercase.
            let uppercase = name.to_uppercase();
            sheets
                .iter()
                .position(|sheet| sheet.name.to_uppercase() == uppercase)
        });
    match (selected, index) {
        (Some(selected), _) => u32::try_from(selected)
            .map(SheetIndex::new)
            .map_err(|_| "worksheet index is too large".to_owned()),
        (None, Some(index)) => Err(format!(
            "worksheet index {index} is out of range; workbook has {} sheets",
            sheets.len()
        )),
        (None, None) => {
            let available = sheets
                .iter()
                .map(|properties| properties.name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            Err(format!(
                "worksheet {name:?} was not found; available sheets: {available}"
            ))
        }
    }
}

fn parse_range(input: &str) -> Result<CellRange, String> {
    let mut endpoints = input.split(':');
    let first = endpoints
        .next()
        .ok_or_else(|| format!("invalid range: {input}"))?;
    let last = endpoints.next().unwrap_or(first);
    if endpoints.next().is_some() {
        return Err(format!("invalid range {input:?}; expected A1 or A1:B5"));
    }
    CellRange::new(parse_cell(first)?, parse_cell(last)?)
}

fn parse_cell(input: &str) -> Result<CellCoord, String> {
    let first_digit = input
        .find(|character: char| character.is_ascii_digit())
        .ok_or_else(|| format!("invalid cell reference {input:?}; expected a value like B12"))?;
    let (column_label, row_label) = input.split_at(first_digit);
    if column_label.is_empty()
        || !column_label.bytes().all(|byte| byte.is_ascii_alphabetic())
        || row_label.is_empty()
        || !row_label.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err(format!(
            "invalid cell reference {input:?}; expected a value like B12"
        ));
    }

    let mut col = 0_i32;
    for byte in column_label.bytes() {
        let digit = i32::from(byte.to_ascii_uppercase() - b'A' + 1);
        col = col
            .checked_mul(26)
            .and_then(|value| value.checked_add(digit))
            .ok_or_else(|| format!("column is out of bounds in cell reference {input:?}"))?;
    }
    let row = row_label
        .parse::<i32>()
        .map_err(|_| format!("row is out of bounds in cell reference {input:?}"))?;
    if !(1..=LAST_ROW).contains(&row) || !(1..=LAST_COLUMN).contains(&col) {
        return Err(format!(
            "cell reference {input:?} is outside worksheet bounds"
        ));
    }
    Ok(CellCoord { row, col })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "svg")]
    use ironcalc::export::save_to_xlsx;

    #[cfg(any(feature = "svg", feature = "pdf"))]
    struct FixedMetrics;
    #[cfg(any(feature = "svg", feature = "pdf"))]
    impl TextMetrics for FixedMetrics {
        fn measure_text_width(&self, _: &str, _: &str) -> f64 {
            50.0
        }
    }

    fn empty_model() -> UserModel<'static> {
        UserModel::new_empty("export-origin", "en", "UTC", "en").expect("create workbook")
    }

    #[test]
    fn sheet_selector_matches_unicode_names() {
        let mut workbook = empty_model();
        workbook.rename_sheet(0, "Été").unwrap();
        workbook.new_sheet().unwrap();
        workbook.rename_sheet(1, "Straße").unwrap();

        assert_eq!(
            resolve_sheet(&workbook, Some("été")).unwrap(),
            SheetIndex::new(0)
        );
        assert_eq!(
            resolve_sheet(&workbook, Some("STRASSE")).unwrap(),
            SheetIndex::new(1)
        );
    }

    #[test]
    fn sheet_selector_resolves_numeric_names_and_keeps_valid_indices() {
        let mut workbook = empty_model();
        workbook.rename_sheet(0, "2026").unwrap();
        workbook.new_sheet().unwrap();
        workbook.rename_sheet(1, "0").unwrap();

        for (selector, expected) in [
            (Some("2026"), 0),
            (Some("0"), 0),
            (Some("name:0"), 1),
            (None, 0),
        ] {
            assert_eq!(
                resolve_sheet(&workbook, selector).unwrap(),
                SheetIndex::new(expected)
            );
        }
        assert!(
            resolve_sheet(&workbook, Some("2"))
                .unwrap_err()
                .contains("index 2 is out of range")
        );
        assert!(
            resolve_sheet(&workbook, Some("name:1"))
                .unwrap_err()
                .contains("was not found")
        );
    }

    #[cfg(any(feature = "svg", feature = "pdf"))]
    fn range(first_row: i32, first_col: i32, last_row: i32, last_col: i32) -> CellRange {
        CellRange::new(
            CellCoord {
                row: first_row,
                col: first_col,
            },
            CellCoord {
                row: last_row,
                col: last_col,
            },
        )
        .expect("valid range")
    }

    #[cfg(any(feature = "svg", feature = "pdf"))]
    fn assert_last_column_fits(metrics: &dyn TextMetrics) {
        let model = empty_model();
        let range = range(1, 1, 1, 1);
        let prepared = prepare(
            WorksheetContext {
                workbook: &model,
                sheet: SheetIndex::new(0),
                theme: &CanvasTheme::light(),
            },
            range,
            metrics,
        )
        .expect("prepare export");
        let geometry = &prepared.data.geometry;
        let cell = prepared
            .data
            .cells()
            .find(|placement| placement.coordinate == CellCoord { row: 1, col: 1 })
            .expect("A1 placement");
        assert_eq!(cell.bounds.right(), geometry.bounds.width);
        assert_eq!(cell.bounds.bottom(), geometry.bounds.height);
        assert!(cell.bounds.width > 0);
        assert!(cell.bounds.height > 0);
    }

    #[cfg(feature = "svg")]
    #[test]
    fn svg_page_covers_the_complete_last_column() {
        let backend = crate::SvgSceneBackend::new();
        assert_last_column_fits(backend.metrics());
    }

    #[cfg(feature = "pdf")]
    #[test]
    fn pdf_page_covers_the_complete_last_column() {
        let backend = crate::PdfSceneBackend::new();
        assert_last_column_fits(backend.metrics());
    }

    #[cfg(any(feature = "svg", feature = "pdf"))]
    #[test]
    fn hidden_first_row_moves_the_export_origin() {
        let mut model = empty_model();
        model.set_rows_hidden(0, 1, 1, true).expect("hide row");
        let requested = range(1, 1, 3, 3);
        let viewport = viewport_for_range(
            &model,
            SheetIndex::new(0),
            requested,
            WorksheetCompiler::row_header_width(&FixedMetrics),
        )
        .expect("normalize hidden row");
        assert_eq!(viewport.scroll.first_cell, CellCoord { row: 2, col: 1 });
        assert_eq!(viewport.scroll.offset_y, 0);
        prepare(
            WorksheetContext {
                workbook: &model,
                sheet: SheetIndex::new(0),
                theme: &CanvasTheme::light(),
            },
            requested,
            &FixedMetrics,
        )
        .expect("compile hidden row export");
    }

    #[cfg(any(feature = "svg", feature = "pdf"))]
    #[test]
    fn hidden_first_column_moves_the_export_origin() {
        let mut model = empty_model();
        model
            .set_columns_hidden(0, 1, 1, true)
            .expect("hide column");
        let requested = range(1, 1, 3, 3);
        let viewport = viewport_for_range(
            &model,
            SheetIndex::new(0),
            requested,
            WorksheetCompiler::row_header_width(&FixedMetrics),
        )
        .expect("normalize hidden column");
        assert_eq!(viewport.scroll.first_cell, CellCoord { row: 1, col: 2 });
        assert_eq!(viewport.scroll.offset_x, 0);
        prepare(
            WorksheetContext {
                workbook: &model,
                sheet: SheetIndex::new(0),
                theme: &CanvasTheme::light(),
            },
            requested,
            &FixedMetrics,
        )
        .expect("compile hidden column export");
    }

    #[cfg(any(feature = "svg", feature = "pdf"))]
    #[test]
    fn fully_hidden_export_ranges_are_rejected() {
        let mut rows_hidden = empty_model();
        rows_hidden
            .set_rows_hidden(0, 1, 3, true)
            .expect("hide rows");
        let error = viewport_for_range(
            &rows_hidden,
            SheetIndex::new(0),
            range(1, 1, 3, 3),
            WorksheetCompiler::row_header_width(&FixedMetrics),
        )
        .expect_err("reject fully hidden rows");
        assert!(error.contains("no visible rows"), "{error}");

        let mut columns_hidden = empty_model();
        columns_hidden
            .set_columns_hidden(0, 1, 3, true)
            .expect("hide columns");
        let error = viewport_for_range(
            &columns_hidden,
            SheetIndex::new(0),
            range(1, 1, 3, 3),
            WorksheetCompiler::row_header_width(&FixedMetrics),
        )
        .expect_err("reject fully hidden columns");
        assert!(error.contains("no visible columns"), "{error}");
    }

    #[test]
    fn parses_single_cells_and_ranges_case_insensitively() {
        let range = "b3:J28".parse::<CellRange>().expect("valid range");
        assert_eq!(range.first(), CellCoord { row: 3, col: 2 });
        assert_eq!(range.last(), CellCoord { row: 28, col: 10 });

        let last_cell = "XFD1048576".parse::<CellRange>().expect("valid cell");
        assert_eq!(
            last_cell.first(),
            CellCoord {
                row: LAST_ROW,
                col: LAST_COLUMN
            }
        );
        assert_eq!(last_cell.last(), last_cell.first());
    }

    #[test]
    fn rejects_reversed_and_out_of_bounds_ranges() {
        assert!("B4:A1".parse::<CellRange>().is_err());
        assert!("XFE1".parse::<CellRange>().is_err());
        assert!("A0".parse::<CellRange>().is_err());
        assert!("A1:B2:C3".parse::<CellRange>().is_err());
    }

    #[test]
    fn infers_format_from_output_extension() {
        assert_eq!(
            output_format(Path::new("out.SVG")).unwrap(),
            OutputFormat::Svg
        );
        assert_eq!(
            output_format(Path::new("out.pdf")).unwrap(),
            OutputFormat::Pdf
        );
        assert!(output_format(Path::new("out.png")).is_err());
    }

    #[cfg(feature = "svg")]
    #[test]
    fn xlsx_export_recalculates_stale_formula_results() {
        let stem = format!("iron-canvas-formula-export-{}", std::process::id());
        let input = std::env::temp_dir().join(format!("{stem}.xlsx"));
        let output = std::env::temp_dir().join(format!("{stem}.svg"));
        let _ = fs::remove_file(&input);
        let _ = fs::remove_file(&output);

        let mut source =
            UserModel::new_empty("formula-export", "en", "UTC", "en").expect("create workbook");
        source
            .set_user_input(0, 1, 2, "1")
            .expect("set initial formula input");
        source
            .set_user_input(0, 1, 1, "=B1*2")
            .expect("set formula");
        source.pause_evaluation();
        source
            .set_user_input(0, 1, 2, "3")
            .expect("change formula input without evaluating");
        assert_eq!(
            source
                .get_formatted_cell_value(0, 1, 1)
                .expect("read stale result"),
            "2"
        );
        save_to_xlsx(source.get_model(), &input.to_string_lossy()).expect("save stale cache");

        export_xlsx(
            &input,
            &output,
            None,
            CellRange::new(CellCoord { row: 1, col: 1 }, CellCoord { row: 1, col: 1 })
                .expect("valid range"),
            &CanvasTheme::light(),
        )
        .expect("export workbook");
        let svg = fs::read_to_string(&output).expect("read exported SVG");

        let _ = fs::remove_file(&input);
        let _ = fs::remove_file(&output);
        assert!(
            svg.contains(">6</text>"),
            "recalculated formula result is missing"
        );
    }
}
