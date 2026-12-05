use std::borrow::Cow;

/// Formula reference outline and fill colors in reference order.
pub const FORMULA_REF_PALETTE: [(&str, &str); 10] = [
    ("#59B9BC", "rgba(89,185,188,0.08)"),
    ("#EC5753", "rgba(236,87,83,0.08)"),
    ("#3358B7", "rgba(51,88,183,0.08)"),
    ("#F0C419", "rgba(240,196,25,0.08)"),
    ("#28A745", "rgba(40,167,69,0.08)"),
    ("#8B5CF6", "rgba(139,92,246,0.08)"),
    ("#9B2335", "rgba(155,35,53,0.08)"),
    ("#8DB600", "rgba(141,182,0,0.08)"),
    ("#E53E3E", "rgba(229,62,62,0.08)"),
    ("#0B9A8A", "rgba(11,154,138,0.08)"),
];

/// Outline colors for formula references.
pub const FORMULA_REF_COLORS: &[&str] = &formula_ref_colors(false);

/// Fill colors for formula references.
pub const FORMULA_REF_TINTS: &[&str] = &formula_ref_colors(true);

const fn formula_ref_colors(fill: bool) -> [&'static str; FORMULA_REF_PALETTE.len()] {
    let mut colors = [""; FORMULA_REF_PALETTE.len()];
    let mut index = 0;
    while index < colors.len() {
        let (outline, tint) = FORMULA_REF_PALETTE[index];
        colors[index] = if fill { tint } else { outline };
        index += 1;
    }
    colors
}

/// Inspection has its own palette; indices have no formula-reference meaning.
pub const INSPECTION_PALETTE_SIZE: usize = 6;

/// Resolved color palette consumed by the renderer.
///
/// Fields are `Cow<'static, str>` so a built-in theme (`LIGHT` / `DARK`) uses
/// borrowed strings without allocation, while a host-page theme can ship owned
/// `String`s through `Cow::Owned`.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasTheme {
    pub grid_color: Cow<'static, str>,
    pub grid_separator_color: Cow<'static, str>,
    pub header_bg: Cow<'static, str>,
    pub header_border_color: Cow<'static, str>,
    pub header_text_color: Cow<'static, str>,
    pub header_selected_bg: Cow<'static, str>,
    pub header_selected_color: Cow<'static, str>,
    pub default_text_color: Cow<'static, str>,
    /// Text color for cells whose value is an error (`#VALUE!`, `#DIV/0!`,
    /// `#REF!`, etc.).
    pub error_text_color: Cow<'static, str>,
    pub selection_color: Cow<'static, str>,
    pub cell_bg: Cow<'static, str>,
    pub pointing: Cow<'static, str>,
    /// rgba() string for the semi-transparent range selection fill.
    pub selection_fill: Cow<'static, str>,
    /// 8% alpha tint of `pointing`, used as the point-mode range fill.
    pub pointing_tint: Cow<'static, str>,
    pub inspection_colors: [Cow<'static, str>; INSPECTION_PALETTE_SIZE],
    pub inspection_tints: [Cow<'static, str>; INSPECTION_PALETTE_SIZE],
}

impl CanvasTheme {
    /// Built-in light palette.
    pub fn light() -> Self {
        LIGHT
    }

    /// Built-in dark palette.
    pub fn dark() -> Self {
        DARK
    }

    /// Colours that affect worksheet grid commands.
    ///
    /// A change to any other field leaves prepared grid content valid.
    pub fn grid_key(&self) -> GridThemeKey {
        GridThemeKey {
            grid_color: self.grid_color.clone(),
            grid_separator_color: self.grid_separator_color.clone(),
            header_bg: self.header_bg.clone(),
            header_border_color: self.header_border_color.clone(),
            header_text_color: self.header_text_color.clone(),
            default_text_color: self.default_text_color.clone(),
            error_text_color: self.error_text_color.clone(),
            cell_bg: self.cell_bg.clone(),
        }
    }

    /// Colours that affect overlay commands.
    pub fn overlay_key(&self) -> OverlayThemeKey {
        OverlayThemeKey {
            selection_color: self.selection_color.clone(),
            selection_fill: self.selection_fill.clone(),
            inspection_colors: self.inspection_colors.clone(),
            inspection_tints: self.inspection_tints.clone(),
        }
    }
}

/// Grid-relevant colours of a [`CanvasTheme`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GridThemeKey {
    pub grid_color: Cow<'static, str>,
    pub grid_separator_color: Cow<'static, str>,
    pub header_bg: Cow<'static, str>,
    pub header_border_color: Cow<'static, str>,
    pub header_text_color: Cow<'static, str>,
    pub default_text_color: Cow<'static, str>,
    pub error_text_color: Cow<'static, str>,
    pub cell_bg: Cow<'static, str>,
}

/// Overlay-relevant colours of a [`CanvasTheme`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OverlayThemeKey {
    pub inspection_colors: [Cow<'static, str>; INSPECTION_PALETTE_SIZE],
    pub inspection_tints: [Cow<'static, str>; INSPECTION_PALETTE_SIZE],
    pub selection_color: Cow<'static, str>,
    pub selection_fill: Cow<'static, str>,
}

pub const LIGHT: CanvasTheme = CanvasTheme {
    grid_color: Cow::Borrowed("#E0E0E0"),
    grid_separator_color: Cow::Borrowed("#E0E0E0"),
    header_bg: Cow::Borrowed("#FFF"),
    header_border_color: Cow::Borrowed("#E0E0E0"),
    header_text_color: Cow::Borrowed("#333"),
    header_selected_bg: Cow::Borrowed("#EEEEEE"),
    header_selected_color: Cow::Borrowed("#333"),
    default_text_color: Cow::Borrowed("#2E414D"),
    error_text_color: Cow::Borrowed("#CC0000"),
    selection_color: Cow::Borrowed("#17A2D3"),
    cell_bg: Cow::Borrowed("#FFFFFF"),
    pointing: Cow::Borrowed("#1E6FD9"),
    selection_fill: Cow::Borrowed("rgba(23,162,211,0.12)"),
    pointing_tint: Cow::Borrowed("rgba(30,111,217,0.08)"),
    inspection_colors: [
        Cow::Borrowed("#2563EB"),
        Cow::Borrowed("#9333EA"),
        Cow::Borrowed("#B45309"),
        Cow::Borrowed("#15803D"),
        Cow::Borrowed("#DC2626"),
        Cow::Borrowed("#0E7490"),
    ],
    inspection_tints: [
        Cow::Borrowed("rgba(37,99,235,0.08)"),
        Cow::Borrowed("rgba(147,51,234,0.08)"),
        Cow::Borrowed("rgba(180,83,9,0.08)"),
        Cow::Borrowed("rgba(21,128,61,0.08)"),
        Cow::Borrowed("rgba(220,38,38,0.08)"),
        Cow::Borrowed("rgba(14,116,144,0.08)"),
    ],
};

pub const DARK: CanvasTheme = CanvasTheme {
    grid_color: Cow::Borrowed("#3A3A3A"),
    grid_separator_color: Cow::Borrowed("#3A3A3A"),
    header_bg: Cow::Borrowed("#1E1E1E"),
    header_border_color: Cow::Borrowed("#3A3A3A"),
    header_text_color: Cow::Borrowed("#CCC"),
    header_selected_bg: Cow::Borrowed("#2D2D2D"),
    header_selected_color: Cow::Borrowed("#CCC"),
    default_text_color: Cow::Borrowed("#D4D4D4"),
    error_text_color: Cow::Borrowed("#FF6B6B"),
    selection_color: Cow::Borrowed("#17A2D3"),
    cell_bg: Cow::Borrowed("#121212"),
    pointing: Cow::Borrowed("#1E6FD9"),
    selection_fill: Cow::Borrowed("rgba(23,162,211,0.18)"),
    pointing_tint: Cow::Borrowed("rgba(30,111,217,0.08)"),
    inspection_colors: [
        Cow::Borrowed("#93C5FD"),
        Cow::Borrowed("#D8B4FE"),
        Cow::Borrowed("#FCD34D"),
        Cow::Borrowed("#86EFAC"),
        Cow::Borrowed("#FCA5A5"),
        Cow::Borrowed("#67E8F9"),
    ],
    inspection_tints: [
        Cow::Borrowed("rgba(147,197,253,0.14)"),
        Cow::Borrowed("rgba(216,180,254,0.14)"),
        Cow::Borrowed("rgba(252,211,77,0.14)"),
        Cow::Borrowed("rgba(134,239,172,0.14)"),
        Cow::Borrowed("rgba(252,165,165,0.14)"),
        Cow::Borrowed("rgba(103,232,249,0.14)"),
    ],
};

/// Host-page input shape for a `CanvasTheme`. Each field is `Option<String>`;
/// any field left `None` falls back to `CanvasTheme::light()` when converted.
/// Set the fields you need directly, or use
/// [`ThemeVariables::with_primary`].
///
/// Bridges IronCalc upstream's CSS-var contract (`--palette-sheet-*`,
/// `--palette-primary-main`, etc.) to the renderer's resolved palette.
/// `from_css_reader` (and the wasm32 `iron_canvas_canvas2d::theme_from_element`
/// helpers that wrap it) populate these fields from a DOM element's computed
/// style; the `From<ThemeVariables> for CanvasTheme` impl performs the
/// per-field fallback to `LIGHT`.
///
/// # Derived fields
///
/// Most fields read a single matching CSS var, but the "selection blue" group
/// has no dedicated keys — one `--palette-primary-main` lookup fans out to all
/// four:
///
/// - `selection_color`, `pointing` from `--palette-primary-main`.
/// - `selection_fill` from `--palette-primary-main` at ~12% alpha.
/// - `pointing_tint` from `--palette-primary-main` at ~8% alpha.
#[derive(Default, Clone, Debug)]
pub struct ThemeVariables {
    pub grid_color: Option<String>,
    pub grid_separator_color: Option<String>,
    pub header_bg: Option<String>,
    pub header_border_color: Option<String>,
    pub header_text_color: Option<String>,
    pub header_selected_bg: Option<String>,
    pub header_selected_color: Option<String>,
    pub default_text_color: Option<String>,
    pub error_text_color: Option<String>,
    pub selection_color: Option<String>,
    pub cell_bg: Option<String>,
    pub pointing: Option<String>,
    pub selection_fill: Option<String>,
    pub pointing_tint: Option<String>,
    pub inspection_colors: [Option<String>; INSPECTION_PALETTE_SIZE],
    pub inspection_tints: [Option<String>; INSPECTION_PALETTE_SIZE],
}

impl ThemeVariables {
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the four fields IronCalc upstream derives from `--palette-primary-main`
    /// in one call: `selection_color`, `pointing`, `selection_fill` (12% alpha),
    /// `pointing_tint` (8% alpha). Mirrors `from_css_reader`'s primary-main path
    /// so a builder-driven theme matches a CSS-reader-driven one.
    ///
    /// Non-hex inputs (`rgb(...)`, named colors) propagate verbatim to
    /// `selection_color` / `pointing` but leave the alpha tints unset, matching
    /// the reader's `malformed_primary_main_skips_alpha_derivation` behavior.
    /// Set `selection_fill` or `pointing_tint` after this call to override
    /// them.
    pub fn with_primary(mut self, v: impl Into<String>) -> Self {
        let v = v.into();
        self.selection_fill = derive_rgba(&v, 0.12);
        self.pointing_tint = derive_rgba(&v, 0.08);
        self.selection_color = Some(v.clone());
        self.pointing = Some(v);
        self
    }

    pub fn build(self) -> CanvasTheme {
        self.into()
    }

    /// Build `ThemeVariables` from an opaque CSS-var reader.
    ///
    /// `reader` is invoked once per upstream `--palette-*` key. Returning
    /// `None` (or an empty string after trim, which the helper treats as
    /// `None`) leaves the corresponding field unset; the `From` impl then
    /// falls back to `CanvasTheme::light()`. The DOM-bridge wrapper
    /// (`iron_canvas_canvas2d::theme_from_element::from_element`)
    /// closes over a `CssStyleDeclaration::get_property_value` call; tests pass an
    /// in-memory `HashMap` lookup so the derivation logic stays
    /// host-testable.
    ///
    /// Derivation: a single `--palette-primary-main` lookup populates
    /// `selection_color`, `pointing`, and (via `derive_rgba`)
    /// `selection_fill` (12% alpha) and `pointing_tint` (8% alpha). This
    /// matches IronCalc upstream's contract — primary-main is the only
    /// "selection blue" key consumers are expected to set.
    pub fn from_css_reader(reader: impl Fn(&str) -> Option<String>) -> Self {
        let read = |key: &str| reader(key).filter(|s| !s.trim().is_empty());

        let primary = read("--palette-primary-main");
        let variables = Self {
            grid_color: read("--palette-sheet-grid-color"),
            grid_separator_color: read("--palette-sheet-grid-separator-color"),
            header_bg: read("--palette-sheet-header-background"),
            header_border_color: read("--palette-sheet-header-border-color"),
            header_text_color: read("--palette-sheet-header-text-color"),
            header_selected_bg: read("--palette-sheet-header-selected-background"),
            header_selected_color: read("--palette-sheet-header-selected-color"),
            default_text_color: read("--palette-sheet-default-text-color"),
            error_text_color: read("--palette-error-main"),
            cell_bg: read("--palette-common-white"),
            inspection_colors: std::array::from_fn(|index| {
                read(&format!("--palette-inspection-{}", index + 1))
            }),
            inspection_tints: std::array::from_fn(|index| {
                read(&format!("--palette-inspection-tint-{}", index + 1))
            }),
            ..Self::default()
        };
        match primary {
            Some(color) => variables.with_primary(color),
            None => variables,
        }
    }
}

/// Hex `#RRGGBB` (or `#RGB`) -> `rgba(r,g,b,alpha)`. Returns `None` for any
/// input that isn't a recognized hex literal (`rgb()`, `hsl()`, named colors,
/// or a malformed string), so the caller falls back to the LIGHT default
/// instead of synthesising a broken fill string.
fn derive_rgba(hex: &str, alpha: f64) -> Option<String> {
    // Check the digits before slicing. The radix parser also accepts a plus sign.
    let hex = hex.trim().strip_prefix('#')?;
    if !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let (r, g, b) = match hex.len() {
        3 => (
            u8::from_str_radix(&hex[0..1].repeat(2), 16).ok()?,
            u8::from_str_radix(&hex[1..2].repeat(2), 16).ok()?,
            u8::from_str_radix(&hex[2..3].repeat(2), 16).ok()?,
        ),
        6 => (
            u8::from_str_radix(&hex[0..2], 16).ok()?,
            u8::from_str_radix(&hex[2..4], 16).ok()?,
            u8::from_str_radix(&hex[4..6], 16).ok()?,
        ),
        _ => return None,
    };
    Some(format!("rgba({},{},{},{:.2})", r, g, b, alpha))
}

impl From<ThemeVariables> for CanvasTheme {
    fn from(v: ThemeVariables) -> Self {
        let light = CanvasTheme::light();
        let inspection_colors = std::array::from_fn(|index| {
            v.inspection_colors[index]
                .as_ref()
                .map(|color| Cow::Owned(color.clone()))
                .unwrap_or_else(|| light.inspection_colors[index].clone())
        });
        let inspection_tints = std::array::from_fn(|index| {
            v.inspection_tints[index]
                .as_ref()
                .map(|color| Cow::Owned(color.clone()))
                .or_else(|| {
                    v.inspection_colors[index]
                        .as_deref()
                        .and_then(|color| derive_rgba(color, 0.08))
                        .map(Cow::Owned)
                })
                .unwrap_or_else(|| light.inspection_tints[index].clone())
        });
        // Each `Some(s)` becomes `Cow::Owned`; missing fields keep the
        // `Cow::Borrowed` from `light` so built-in colors stay allocation-free.
        // Comments below pin each canvas field to its upstream CSS-var key.
        CanvasTheme {
            inspection_colors,
            inspection_tints,
            // `--palette-sheet-grid-color`
            grid_color: v.grid_color.map(Cow::Owned).unwrap_or(light.grid_color),
            // `--palette-sheet-grid-separator-color`
            grid_separator_color: v
                .grid_separator_color
                .map(Cow::Owned)
                .unwrap_or(light.grid_separator_color),
            // `--palette-sheet-header-background`
            header_bg: v.header_bg.map(Cow::Owned).unwrap_or(light.header_bg),
            // `--palette-sheet-header-border-color`
            header_border_color: v
                .header_border_color
                .map(Cow::Owned)
                .unwrap_or(light.header_border_color),
            // `--palette-sheet-header-text-color`
            header_text_color: v
                .header_text_color
                .map(Cow::Owned)
                .unwrap_or(light.header_text_color),
            // `--palette-sheet-header-selected-background`
            header_selected_bg: v
                .header_selected_bg
                .map(Cow::Owned)
                .unwrap_or(light.header_selected_bg),
            // `--palette-sheet-header-selected-color`
            header_selected_color: v
                .header_selected_color
                .map(Cow::Owned)
                .unwrap_or(light.header_selected_color),
            // `--palette-sheet-default-text-color`
            default_text_color: v
                .default_text_color
                .map(Cow::Owned)
                .unwrap_or(light.default_text_color),
            // `--palette-error-main`
            error_text_color: v
                .error_text_color
                .map(Cow::Owned)
                .unwrap_or(light.error_text_color),
            // `--palette-primary-main`
            selection_color: v
                .selection_color
                .map(Cow::Owned)
                .unwrap_or(light.selection_color),
            // `--palette-common-white` (background-default)
            cell_bg: v.cell_bg.map(Cow::Owned).unwrap_or(light.cell_bg),
            // `--palette-primary-main`
            pointing: v.pointing.map(Cow::Owned).unwrap_or(light.pointing),
            // `--palette-primary-main` × 12% alpha (derived by
            // `from_css_reader` / `with_primary`; this impl is pass-through).
            selection_fill: v
                .selection_fill
                .map(Cow::Owned)
                .unwrap_or(light.selection_fill),
            // `--palette-primary-main` × 8% alpha (derived by
            // `from_css_reader` / `with_primary`; this impl is pass-through).
            pointing_tint: v
                .pointing_tint
                .map(Cow::Owned)
                .unwrap_or(light.pointing_tint),
        }
    }
}
