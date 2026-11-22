use std::collections::HashMap;

use iron_canvas::{CanvasSession, RenderBackend, SheetIndex};
use iron_canvas_core::CellCoord;
use iron_canvas_ironcalc::{LAST_COLUMN, LAST_ROW, WorksheetViewport};
use ironcalc::import::load_from_xlsx_bytes;
use ironcalc_base::{
    Model, UserModel,
    cell::CellValue,
    cf_types::{CfRule, Cfvo},
    expressions::{
        lexer::{Lexer, LexerMode},
        token::TokenType,
        types::Area,
    },
    language::get_language,
    locale::get_locale,
};

pub const WORKBOOK_FILE: &str = "crates/iron-canvas/examples/doom/Doom_array.xlsx";
const SCREEN_ROWS: i32 = 62;
const SCREEN_COLUMNS: i32 = 101;
#[path = "controls.rs"]
mod controls;
pub use controls::ACTION_KEYS;

struct ActionRanges {
    new_position: Area,
    sources: HashMap<&'static str, Area>,
}

impl ActionRanges {
    fn read(workbook: &UserModel<'_>, displacements: u32) -> Result<Self, String> {
        let names = workbook.get_defined_name_list();
        let locale = get_locale(&workbook.get_locale())?;
        let language = get_language(&workbook.get_language())?;
        let resolve = |name: &str| {
            let (_, _, formula) = names
                .iter()
                .find(|(defined, scope, _)| scope.is_none() && defined.eq_ignore_ascii_case(name))
                .ok_or_else(|| format!("Missing workbook name {name}."))?;
            let formula = formula.trim();
            let mut lexer = Lexer::new(
                formula.strip_prefix('=').unwrap_or(formula),
                LexerMode::A1,
                locale,
                language,
            );
            let invalid =
                || format!("The name {name} needs a fixed, single-column range on Displacements.");
            // Read one complete range so a formula or a list of ranges
            // cannot supply part of the paste area.
            let TokenType::Range {
                sheet: Some(sheet),
                left,
                right,
            } = lexer.next_token()
            else {
                return Err(invalid());
            };
            let first = left.row.min(right.row);
            let last = left.row.max(right.row);
            if lexer.next_token() != TokenType::EOF
                || !sheet.eq_ignore_ascii_case("Displacements")
                || !(left.absolute_row
                    && right.absolute_row
                    && left.absolute_column
                    && right.absolute_column)
                || left.column != right.column
                || !(1..=LAST_COLUMN).contains(&left.column)
                || first < 1
                || last > LAST_ROW
                || (first == 1 && last == LAST_ROW)
            {
                return Err(invalid());
            }
            Ok(Area {
                sheet: displacements,
                row: first,
                column: left.column,
                width: 1,
                height: last - first + 1,
            })
        };

        let new_position = resolve("NewPosition")?;
        let mut sources = HashMap::new();
        for (_, name) in ACTION_KEYS {
            let area = resolve(name)?;
            if area.height != new_position.height {
                return Err(format!(
                    "The ranges {name} and NewPosition need the same height."
                ));
            }
            sources.insert(name, area);
        }
        Ok(Self {
            new_position,
            sources,
        })
    }
}

pub struct Game {
    pub workbook: UserModel<'static>,
    actions: ActionRanges,
    pub screen: SheetIndex,
}

impl Game {
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let mut workbook = load_from_xlsx_bytes(bytes, WORKBOOK_FILE, "en", "UTC")
            .map_err(|error| error.to_string())?;
        let sheet_index = |name| {
            workbook
                .worksheets
                .iter()
                .position(|sheet| sheet.name == name)
                .map(|index| index as u32)
                .ok_or_else(|| format!("The workbook has no {name} sheet."))
        };
        let screen = SheetIndex::new(sheet_index("Screen")?);
        let displacements = sheet_index("Displacements")?;

        // The engine scans the full range on each recalculation. Limit this
        // rule to the game screen before the model calculates its first frame.
        // Formula thresholds give the same colour for a cell in either range.
        let screen_sheet = workbook.worksheet_mut(screen.get())?;
        for rule in &mut screen_sheet.conditional_formatting {
            if rule.range == "A1:CW1048576"
                && let CfRule::ColorScale { thresholds } = &rule.cf_rule
                && thresholds
                    .iter()
                    .all(|stop| matches!(stop.cfvo, Cfvo::Formula(_)))
            {
                rule.range = format!("A1:CW{SCREEN_ROWS}");
            }
        }

        let mut workbook = UserModel::from_model(Model::from_workbook(workbook, "en")?);
        let actions = ActionRanges::read(&workbook, displacements)?;
        workbook.evaluate();
        // The paste operation needs the selected cell inside its target
        // range. The render request specifies Screen separately.
        let target = &actions.new_position;
        workbook.set_selected_sheet(target.sheet)?;
        workbook.set_selected_cell(target.row, target.column)?;

        Ok(Self {
            workbook,
            actions,
            screen,
        })
    }

    pub fn apply_action(&mut self, name: &str) -> Result<(), String> {
        let source = self
            .actions
            .sources
            .get(name)
            .ok_or_else(|| format!("Unknown action {name}."))?;
        // Read all results before changing NewPosition. The source
        // formulas read NewPosition when the workbook recalculates.
        let mut paste = String::new();
        for row in source.row..source.row + source.height {
            let value = self.workbook.get_model().get_cell_value_by_index(
                source.sheet,
                row,
                source.column,
            )?;
            match value {
                CellValue::Number(value) if value.is_finite() => {
                    paste.push_str(&value.to_string());
                }
                // The stats row contains numbers with semicolons between
                // them. Copy it as text in one field of the paste.
                CellValue::String(value)
                    if value.contains(';') && !value.contains(['\t', '\n', '\r', '"']) =>
                {
                    paste.push('\'');
                    paste.push_str(&value);
                }
                _ => {
                    return Err(format!("Invalid value in {name} at row {row}."));
                }
            }
            paste.push('\n');
        }

        // One paste writes the range and runs one recalculation.
        self.workbook
            .paste_csv_string(&self.actions.new_position, &paste)
    }
}

pub fn screen_viewport<B: RenderBackend>(
    session: &mut CanvasSession<B>,
    workbook: &UserModel<'_>,
    sheet: SheetIndex,
) -> Result<WorksheetViewport, String> {
    let mut width = 0;
    for column in 1..=SCREEN_COLUMNS {
        width += workbook.get_column_width(sheet.get(), column)?.round() as i32;
    }
    let mut height = 0;
    for row in 1..=SCREEN_ROWS {
        height += workbook.get_row_height(sheet.get(), row)?.round() as i32;
    }
    // Give the headers space on the render surface. The host presents the worksheet area.
    let pane = session.scrollable_pane(workbook, sheet, width, height)?;
    Ok(WorksheetViewport::aligned(
        CellCoord { row: 1, col: 1 },
        width + (width - pane.width),
        height + (height - pane.height),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_names_follow_moved_ranges_and_check_their_height() {
        let mut workbook = UserModel::new_empty("actions", "en", "UTC", "en").unwrap();
        workbook.rename_sheet(0, "Displacements").unwrap();
        workbook
            .new_defined_name("NewPosition", None, "Displacements!$X$70:$X$71")
            .unwrap();
        for (_, name) in ACTION_KEYS {
            workbook
                .new_defined_name(name, None, "Displacements!$D$35:$D$36")
                .unwrap();
        }
        let ranges = ActionRanges::read(&workbook, 0).unwrap();
        let source = &ranges.sources["Forward"];
        let target = &ranges.new_position;
        assert_eq!((source.row, source.column, source.height), (35, 4, 2));
        assert_eq!((target.row, target.column, target.height), (70, 24, 2));

        workbook
            .update_defined_name(
                "Forward",
                None,
                "Forward",
                None,
                "Displacements!$D$35:$D$37",
            )
            .unwrap();
        let result = ActionRanges::read(&workbook, 0);
        assert_eq!(
            result.err().as_deref(),
            Some("The ranges Forward and NewPosition need the same height.")
        );
    }
}
