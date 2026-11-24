//! Own the workbook and expose its operations to JavaScript.

use ironcalc_base::{
    UserModel,
    types::{SheetState, Worksheet},
};
use wasm_bindgen::prelude::*;

use crate::js_error;

/// A workbook owned by the WebAssembly module.
#[wasm_bindgen]
pub struct Model {
    inner: UserModel<'static>,
}

#[wasm_bindgen]
impl Model {
    #[wasm_bindgen(constructor)]
    pub fn new(name: &str, locale: &str, timezone: &str, language: &str) -> Result<Model, JsValue> {
        // The engine borrows the language from its static tables. Pass the
        // static language ID and set the remaining owned settings after
        // construction, so the model never borrows a JavaScript string.
        let mut model =
            ironcalc_base::Model::new_empty("", "en", "UTC", Self::language_code(language)?)
                .map_err(|error| JsValue::from_str(&error))?;
        model.workbook.name = name.to_owned();
        model
            .set_locale(locale)
            .map_err(|error| JsValue::from_str(&error))?;
        model
            .set_timezone(timezone)
            .map_err(|error| JsValue::from_str(&error))?;
        Ok(Self {
            inner: UserModel::from_model(model),
        })
    }

    /// Load a workbook from the bytes of an `.xlsx` file.
    #[wasm_bindgen(js_name = "fromXlsx")]
    pub fn from_xlsx(
        bytes: &[u8],
        name: &str,
        locale: &str,
        timezone: &str,
        language: &str,
    ) -> Result<Model, JsValue> {
        let workbook = ironcalc::import::load_from_xlsx_bytes(bytes, name, locale, timezone)
            .map_err(|error| JsValue::from_str(&error.to_string()))?;
        let model = ironcalc_base::Model::from_workbook(workbook, Self::language_code(language)?)
            .map_err(|error| JsValue::from_str(&error))?;
        Ok(Self {
            inner: UserModel::from_model(model),
        })
    }

    #[wasm_bindgen(js_name = "setUserInput")]
    pub fn set_user_input(
        &mut self,
        sheet: u32,
        row: i32,
        column: i32,
        value: &str,
    ) -> Result<(), JsValue> {
        self.inner
            .set_user_input(sheet, row, column, value)
            .map_err(|error| JsValue::from_str(&error))
    }

    /// Recalculate the workbook, including volatile formulas such as TODAY.
    pub fn evaluate(&mut self) {
        self.inner.evaluate();
    }

    #[wasm_bindgen(js_name = "formattedCellValue")]
    pub fn formatted_cell_value(
        &self,
        sheet: u32,
        row: i32,
        column: i32,
    ) -> Result<String, JsValue> {
        self.inner
            .get_formatted_cell_value(sheet, row, column)
            .map_err(js_error)
    }

    /// Add a sheet and select it.
    #[wasm_bindgen(js_name = "newSheet")]
    pub fn new_sheet(&mut self) -> Result<(), JsValue> {
        self.inner
            .new_sheet()
            .map_err(|error| JsValue::from_str(&error))
    }

    #[wasm_bindgen(js_name = "selectedSheet")]
    pub fn selected_sheet(&self) -> u32 {
        self.inner.get_selected_sheet()
    }

    #[wasm_bindgen(js_name = "setSelectedSheet")]
    pub fn set_selected_sheet(&mut self, sheet: u32) -> Result<(), JsValue> {
        self.inner
            .set_selected_sheet(sheet)
            .map_err(|error| JsValue::from_str(&error))
    }

    #[wasm_bindgen(js_name = "name")]
    pub fn name(&self) -> String {
        self.inner.get_name()
    }

    #[wasm_bindgen(js_name = "sheetCount")]
    pub fn sheet_count(&self) -> usize {
        self.user_model().get_model().workbook.worksheets.len()
    }

    #[wasm_bindgen(js_name = "sheetName")]
    pub fn sheet_name(&self, index: usize) -> Result<String, JsValue> {
        Ok(self.worksheet(index)?.get_name())
    }

    #[wasm_bindgen(js_name = "sheetIsVisible")]
    pub fn sheet_is_visible(&self, index: usize) -> Result<bool, JsValue> {
        Ok(self.worksheet(index)?.state == SheetState::Visible)
    }

    #[wasm_bindgen(js_name = "topRow")]
    pub fn top_row(&self) -> i32 {
        self.inner.get_selected_view().top_row
    }

    #[wasm_bindgen(js_name = "leftColumn")]
    pub fn left_column(&self) -> i32 {
        self.inner.get_selected_view().left_column
    }

    #[wasm_bindgen(js_name = "setTopLeftVisibleCell")]
    pub fn set_top_left_visible_cell(&mut self, row: i32, column: i32) -> Result<(), JsValue> {
        self.inner
            .set_top_left_visible_cell(row, column)
            .map_err(|error| JsValue::from_str(&error))
    }
}

impl Model {
    fn language_code(language: &str) -> Result<&'static str, JsValue> {
        let language = ironcalc_base::language::get_language(language)
            .map_err(|error| JsValue::from_str(&error))?;
        Ok(language.code.as_str())
    }

    pub(super) fn user_model(&self) -> &UserModel<'static> {
        &self.inner
    }

    pub(super) fn user_model_mut(&mut self) -> &mut UserModel<'static> {
        &mut self.inner
    }

    fn worksheet(&self, index: usize) -> Result<&Worksheet, JsValue> {
        self.user_model()
            .get_model()
            .workbook
            .worksheets
            .get(index)
            .ok_or_else(|| JsValue::from_str(&format!("Invalid sheet index: {index}")))
    }
}
