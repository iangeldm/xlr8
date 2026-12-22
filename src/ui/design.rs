//! The design system (SPEC 12): spacing, radii, borders, state opacities,
//! elevation, type scale, icon sizes and chrome heights, in logical pixels.
//! Every surface reads its measures from here and its colors from
//! [`ResolvedUiTokens`]; `docs/design.md` describes them.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use crate::config::theme::{ResolvedUiTokens, Rgb};

use super::layout::rgba;
use super::text::UiFont;

/// Pure white and black, for text on a colored fill (whichever contrasts
/// more).
pub const WHITE: Rgb = Rgb(0xff, 0xff, 0xff);
pub const BLACK: Rgb = Rgb(0, 0, 0);
/// Strip of a destructive menu item and hover of a destructive icon: dark
/// enough for white text (5:1) in every theme.
pub const DANGER: Rgb = Rgb(0xc9, 0x31, 0x2b);

/// Spacing in logical pixels (base 4). `SPACE[4]` is 12 px.
pub const SPACE: [f32; 8] = [0.0, 2.0, 4.0, 8.0, 12.0, 16.0, 24.0, 32.0];

/// Base radii; `appearance.corner_radius` multiplies them ([`Shape`]).
const RADIUS_SM: f32 = 4.0;
const RADIUS_MD: f32 = 6.0;
const RADIUS_LG: f32 = 10.0;

/// Base size of the interface text (`appearance.ui_font_size`).
pub const UI_FONT_SIZE: f32 = 13.0;

/// Shape and density of the interface (SPEC 27), resolved when the
/// configuration loads.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shape {
    pub compact: bool,
    /// Multiplier of the radii.
    pub radius: f32,
    /// Base size of the interface text in logical pixels.
    pub font_size: f32,
}

impl Default for Shape {
    fn default() -> Self {
        Self {
            compact: false,
            radius: 1.0,
            font_size: UI_FONT_SIZE,
        }
    }
}

impl Shape {
    const fn pick(self, normal: f32, compact: f32) -> f32 {
        if self.compact { compact } else { normal }
    }

    pub const fn row_h(self) -> f32 {
        self.pick(ROW_H, 28.0)
    }

    pub const fn row_compact_h(self) -> f32 {
        self.pick(ROW_COMPACT_H, 24.0)
    }

    pub const fn control_h(self) -> f32 {
        self.pick(CONTROL_H, 24.0)
    }

    pub const fn input_h(self) -> f32 {
        self.pick(INPUT_H, 28.0)
    }

    pub const fn titlebar_h(self) -> f32 {
        self.pick(TITLEBAR_H, 36.0)
    }

    pub const fn statusbar_h(self) -> f32 {
        self.pick(STATUSBAR_H, 24.0)
    }

    /// Factor of every step of the type scale.
    pub fn text_scale(self) -> f32 {
        self.font_size / UI_FONT_SIZE
    }
}

// The active shape: written by the event loop when the configuration loads,
// read while drawing. Plain atomics, so a frame pays a load per measure.
static COMPACT: AtomicBool = AtomicBool::new(false);
static RADIUS_BITS: AtomicU32 = AtomicU32::new(1.0f32.to_bits());
static FONT_BITS: AtomicU32 = AtomicU32::new(UI_FONT_SIZE.to_bits());

pub fn set_shape(shape: Shape) {
    COMPACT.store(shape.compact, Ordering::Relaxed);
    RADIUS_BITS.store(shape.radius.to_bits(), Ordering::Relaxed);
    FONT_BITS.store(shape.font_size.to_bits(), Ordering::Relaxed);
}

pub fn shape() -> Shape {
    Shape {
        compact: COMPACT.load(Ordering::Relaxed),
        radius: f32::from_bits(RADIUS_BITS.load(Ordering::Relaxed)),
        font_size: f32::from_bits(FONT_BITS.load(Ordering::Relaxed)),
    }
}

pub fn radius_sm() -> f32 {
    RADIUS_SM * shape().radius
}

pub fn radius_md() -> f32 {
    RADIUS_MD * shape().radius
}

pub fn radius_lg() -> f32 {
    RADIUS_LG * shape().radius
}

pub fn metric_row_h() -> f32 {
    shape().row_h()
}

pub fn metric_row_compact_h() -> f32 {
    shape().row_compact_h()
}

pub fn metric_control_h() -> f32 {
    shape().control_h()
}

pub fn metric_input_h() -> f32 {
    shape().input_h()
}

pub fn metric_titlebar_h() -> f32 {
    shape().titlebar_h()
}

pub fn metric_statusbar_h() -> f32 {
    shape().statusbar_h()
}

/// Opacity of the window's background while it is translucent
/// (`appearance.opacity`); `1.0` draws every surface as always.
static OPACITY_BITS: AtomicU32 = AtomicU32::new(1.0f32.to_bits());

pub fn set_window_opacity(opacity: f32) {
    OPACITY_BITS.store(opacity.to_bits(), Ordering::Relaxed);
}

pub fn window_opacity() -> f32 {
    f32::from_bits(OPACITY_BITS.load(Ordering::Relaxed))
}

/// Pill radius: half the height.
#[allow(dead_code)] // Kept in the radius scale.
pub fn radius_pill(height: f32) -> f32 {
    height * 0.5
}

pub const BORDER_HAIRLINE: f32 = 1.0;
pub const FOCUS_RING: f32 = 2.0;

/// Opacity of `foreground` mixed over a surface for each state.
pub struct StateAlpha;

impl StateAlpha {
    pub const HOVER: f32 = 0.10;
    pub const PRESSED: f32 = 0.16;
    pub const SELECTED: f32 = 0.14;
    /// Opacity of disabled text.
    #[allow(dead_code)] // Part of the scale; no control is disabled yet.
    pub const DISABLED_TEXT: f32 = 0.38;
}

/// Elevation level over the grid background (level 0).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)] // Levels 0 and 1 are drawn as plain surfaces; kept for SPEC 13.
pub enum Elevation {
    /// Level 0: the grid background; nothing is drawn.
    Base,
    /// Level 1 (`surface`): top bar, sidebar, status bar, selected block.
    /// No shadow; the hairline border only separates.
    Raised,
    /// Level 2 (`surface_elevated`): input editor, popups, menus, tooltips,
    /// toasts. Hairline border and a short shadow.
    Floating,
    /// Level 3 (`surface_overlay`): palette, statistics, welcome, settings
    /// dialogs. Hairline border, a long shadow and the scrim behind.
    Overlay,
}

/// Drop shadow, in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shadow {
    pub blur: f32,
    pub offset_y: f32,
    pub color: [f32; 4],
}

/// Opacity of the scrim behind level 3.
pub const SCRIM_ALPHA: f32 = 0.5;

/// Colors and shadow of one elevation level.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ElevationStyle {
    pub surface: [f32; 4],
    pub border: [f32; 4],
    pub shadow: Option<Shadow>,
    pub scrim: Option<[f32; 4]>,
}

/// A step of the type scale, at the base text size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TypeStyle {
    pub font: UiFont,
    /// Size in logical pixels.
    pub size: f32,
    pub weight: u16,
    /// Line height in logical pixels (a multiple of 4).
    pub line_height: f32,
}

impl TypeStyle {
    /// The line height at the active text size, in logical pixels.
    pub fn line(self) -> f32 {
        self.line_height * shape().text_scale()
    }
}

pub const WEIGHT_REGULAR: u16 = 400;
pub const WEIGHT_MEDIUM: u16 = 500;
pub const WEIGHT_SEMIBOLD: u16 = 600;

/// Titles of panels and dialogs.
pub const TITLE: TypeStyle = TypeStyle {
    font: UiFont::Sans,
    size: 16.0,
    weight: WEIGHT_SEMIBOLD,
    line_height: 24.0,
};
/// Rows, options, content.
pub const BODY: TypeStyle = TypeStyle {
    font: UiFont::Sans,
    size: 14.0,
    weight: WEIGHT_REGULAR,
    line_height: 20.0,
};
/// Tabs, buttons, block headers.
pub const LABEL: TypeStyle = TypeStyle {
    font: UiFont::Sans,
    size: 13.0,
    weight: WEIGHT_MEDIUM,
    line_height: 20.0,
};
/// Metadata, shortcuts, status bar.
pub const CAPTION: TypeStyle = TypeStyle {
    font: UiFont::Sans,
    size: 12.0,
    weight: WEIGHT_REGULAR,
    line_height: 16.0,
};
/// `BODY` in medium and semibold: row labels, emphasized values.
pub const BODY_MEDIUM: TypeStyle = TypeStyle {
    weight: WEIGHT_MEDIUM,
    ..BODY
};
pub const BODY_STRONG: TypeStyle = TypeStyle {
    weight: WEIGHT_SEMIBOLD,
    ..BODY
};
/// `LABEL` in semibold: small headings.
pub const LABEL_STRONG: TypeStyle = TypeStyle {
    weight: WEIGHT_SEMIBOLD,
    ..LABEL
};
/// `CAPTION` in semibold: group names of the tab strip.
pub const CAPTION_STRONG: TypeStyle = TypeStyle {
    weight: WEIGHT_SEMIBOLD,
    ..CAPTION
};
/// `CAPTION` in the monospace font: JSON keys, shortcuts, small values.
pub const CAPTION_MONO: TypeStyle = TypeStyle {
    font: UiFont::Mono,
    ..CAPTION
};
/// Page headings of full-window screens (settings).
pub const HEADING: TypeStyle = TypeStyle {
    font: UiFont::Sans,
    size: 22.0,
    weight: WEIGHT_SEMIBOLD,
    line_height: 28.0,
};
/// Commands, paths, values.
pub const MONO: TypeStyle = TypeStyle {
    font: UiFont::Mono,
    size: 14.0,
    weight: WEIGHT_REGULAR,
    line_height: 20.0,
};

/// Lucide icon sizes: chips and captions, buttons and rows, empty states.
pub const ICON_SM: f32 = 14.0;
pub const ICON_MD: f32 = 16.0;
/// File and folder icons of the trees.
pub const ICON_FILE: f32 = 16.0;
pub const ICON_LG: f32 = 32.0;

/// Base chrome heights (normal density); read them through `metric_*`.
const TITLEBAR_H: f32 = 40.0;
const STATUSBAR_H: f32 = 28.0;
const ROW_H: f32 = 32.0;
const ROW_COMPACT_H: f32 = 28.0;
const CONTROL_H: f32 = 28.0;
const INPUT_H: f32 = 32.0;

/// Tabs of the title bar (compact, v0.17.0): narrowest, widest and height.
pub const TAB_MIN_W: f32 = 72.0;
pub const TAB_MAX_W: f32 = 140.0;
pub const TAB_H: f32 = 22.0;
/// Session row of the sidebar: a [`LABEL`] title and a [`CAPTION`] line
/// with 8 px above and below.
pub const SIDEBAR_ITEM_H: f32 = 52.0;
/// Header of a command block: 8 px, the metadata row (20), 4 px, the
/// command line (20) and 4 px.
pub const BLOCK_HEADER_H: f32 = 56.0;
/// Banner of a block whose output left the scrollback.
pub const BLOCK_BANNER_H: f32 = 24.0;

/// Icon button inside a floating actions capsule (block actions).
pub const ACTION_BUTTON: f32 = 24.0;

/// Active tab / session indicator thickness.
pub const INDICATOR: f32 = 2.0;
/// Background activity dot.
pub const ACTIVITY_DOT: f32 = 6.0;
/// Session logo slot in the Sessions panel and the logo drawn in it (the
/// tool's own artwork, no disc around it).
pub const AVATAR: f32 = 28.0;
pub const AVATAR_ICON: f32 = 20.0;
/// The xlr8 logo on the welcome screen.
pub const LOGO_HERO: f32 = 64.0;

/// The design system resolved for the active theme and scale; rebuilt when
/// either changes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Design {
    /// Effective scale: `ui_scale` × the window's scale factor.
    pub scale: f32,
    pub tokens: ResolvedUiTokens,
}

impl Design {
    pub fn new(scale: f32, tokens: ResolvedUiTokens) -> Self {
        Self { scale, tokens }
    }

    /// `logical` in physical pixels.
    #[allow(dead_code)] // Part of the model; painters use `Painter::s`.
    pub fn px(&self, logical: f32) -> f32 {
        logical * self.scale
    }

    /// Colors and shadow of elevation `e`, shadows in physical pixels.
    pub fn elevation(&self, e: Elevation) -> ElevationStyle {
        let t = &self.tokens;
        match e {
            Elevation::Base => ElevationStyle {
                surface: [0.0; 4],
                border: [0.0; 4],
                shadow: None,
                scrim: None,
            },
            Elevation::Raised => ElevationStyle {
                surface: rgba(t.surface, 1.0),
                border: rgba(t.border, 1.0),
                shadow: None,
                scrim: None,
            },
            // Elevation is declared once: by a hairline border on a lighter
            // surface. On the near-black default a shadow does not read, and
            // a border under a wide soft shadow is a ghost card.
            Elevation::Floating => ElevationStyle {
                surface: rgba(t.surface_elevated, 1.0),
                border: rgba(t.border, 1.0),
                shadow: None,
                scrim: None,
            },
            Elevation::Overlay => ElevationStyle {
                surface: rgba(t.surface_overlay, 1.0),
                border: rgba(t.border, 1.0),
                shadow: None,
                scrim: Some(rgba(t.scrim, SCRIM_ALPHA)),
            },
        }
    }
}

// ---------------------------------------------------------------------------
// Component measures (SPEC 12): every surface reads its sizes from here.

/// Resize border of a custom title bar window, on every side.
pub const RESIZE_BORDER: f32 = 6.0;
/// Width of each window button (the Windows size).
pub const WINDOW_BUTTON_W: f32 = 46.0;
/// Free drag zone always kept right of the `+` button.
pub const MIN_DRAG_ZONE: f32 = 48.0;
/// `Tab` completion popup width limits.
pub const COMPLETION_MIN_W: f32 = 224.0;
pub const COMPLETION_MAX_W: f32 = 560.0;
/// `Ctrl+R` popup width.
pub const HISTORY_MAX_W: f32 = 720.0;
/// Height of the empty state of the palette and `Ctrl+R`.
pub const LIST_EMPTY_H: f32 = 160.0;
/// Palette width.
pub const PALETTE_W: f32 = 600.0;
/// Profile menu width.
pub const MENU_W: f32 = 224.0;
/// Control column of a settings row.
pub const SETTINGS_CONTROL_W: f32 = 280.0;
/// Settings screen grid: header, category column, search field, content.
pub const SETTINGS_HEADER_H: f32 = 56.0;
pub const SETTINGS_CATEGORY_W: f32 = 200.0;
pub const SETTINGS_SEARCH_W: f32 = 320.0;
pub const SETTINGS_CONTENT_MAX_W: f32 = 760.0;
/// Height of the empty settings search results.
pub const SETTINGS_EMPTY_H: f32 = 200.0;
/// Theme gallery card and its preview.
pub const THEME_CARD_W: f32 = 232.0;
pub const THEME_CARD_H: f32 = 204.0;
pub const THEME_PREVIEW_H: f32 = 112.0;
/// Stats view: navigation column, widest page, chart height.
pub const STATS_NAV_W: f32 = 220.0;
pub const STATS_CONTENT_MAX_W: f32 = 1120.0;
pub const STATS_CHART_H: f32 = 112.0;
/// Narrowest content the Stats modules share rows in.
pub const STATS_GRID_MIN_W: f32 = 720.0;
/// One day of the Stats heatmap: it grows up to the second one with room.
pub const HEATMAP_CELL: f32 = 10.0;
pub const HEATMAP_CELL_MAX: f32 = 16.0;
/// The number of a Stats module and the main one of a section, with their
/// line heights.
pub const STATS_FIGURE: f32 = 26.0;
pub const STATS_FIGURE_LINE: f32 = 32.0;
pub const STATS_FIGURE_BIG: f32 = 44.0;
pub const STATS_FIGURE_BIG_LINE: f32 = 52.0;
/// Toast width.
pub const TOAST_W: f32 = 360.0;
/// Left margin kept on macOS for the system traffic lights.
#[cfg(target_os = "macos")]
pub const MACOS_TRAFFIC_LIGHT_INSET: f32 = 78.0;
/// Welcome card width.
pub const WELCOME_W: f32 = 480.0;
/// Switch size.
pub const SWITCH_W: f32 = 36.0;
pub const SWITCH_H: f32 = 20.0;
/// Widest tooltip.
pub const TOOLTIP_MAX_W: f32 = 360.0;
/// Band of a scrollbar that takes the pointer.
pub const SCROLLBAR_HIT_W: f32 = 8.0;
/// Scrollbar width, the same scrolling and under the pointer, and its
/// shortest thumb.
pub const SCROLLBAR_W: f32 = 4.0;
pub const SCROLLBAR_MIN_THUMB: f32 = 24.0;
/// Narrowest text column (labels, names, tooltips).
pub const MIN_TEXT_W: f32 = 80.0;
/// Narrowest popup, toast or list.
pub const MIN_POPUP_W: f32 = 120.0;
/// Narrowest dialog, and the smallest dialog height.
pub const MIN_DIALOG_W: f32 = 240.0;
#[allow(dead_code)] // Part of the scale; Stats no longer uses it.
pub const MIN_DIALOG_H: f32 = 160.0;
/// Number field with its steppers; also the room kept for a shortcut name.
pub const NUMBER_FIELD_W: f32 = 160.0;
/// Status bar: widest profile name and branch.
pub const STATUS_NAME_MAX_W: f32 = 160.0;
pub const STATUS_BRANCH_MAX_W: f32 = 180.0;
/// Font picker, shortcut filter and settings search result widths.
pub const FONT_PICKER_MIN_W: f32 = 320.0;
pub const KEY_FILTER_W: f32 = 360.0;
pub const SEARCH_ROW_MAX_W: f32 = 420.0;
/// Theme editor: hex field and preview.
pub const HEX_FIELD_W: f32 = 112.0;
pub const THEME_EDITOR_PREVIEW_H: f32 = 152.0;
/// Shortest `config.json` editor.
pub const JSON_EDITOR_MIN_H: f32 = 120.0;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::theme::{Theme, Variant, resolve_ui};

    fn design(scale: f32) -> Design {
        Design::new(scale, resolve_ui(&Theme::base(Variant::Dark)))
    }

    #[test]
    fn spacing_is_on_the_4_px_grid_and_line_heights_on_4() {
        assert!(SPACE[3..].iter().all(|s| s % 4.0 == 0.0));
        assert_eq!(SPACE[4], 12.0);
        for t in [TITLE, BODY, LABEL, CAPTION, MONO, HEADING] {
            assert_eq!(t.line_height % 4.0, 0.0, "{t:?}");
            assert!(t.line_height > t.size, "{t:?}");
        }
        assert_eq!(MONO.font, UiFont::Mono);
        assert_eq!(radius_pill(CONTROL_H), 14.0);
    }

    #[test]
    fn shape_picks_the_density_heights_and_scales_the_text() {
        let normal = Shape::default();
        let compact = Shape {
            compact: true,
            font_size: 15.0,
            ..normal
        };
        let heights = |s: Shape| {
            [
                s.row_h(),
                s.row_compact_h(),
                s.control_h(),
                s.input_h(),
                s.titlebar_h(),
                s.statusbar_h(),
            ]
        };
        assert_eq!(heights(normal), [32.0, 28.0, 28.0, 32.0, 40.0, 28.0]);
        assert_eq!(heights(compact), [28.0, 24.0, 24.0, 28.0, 36.0, 24.0]);
        assert_eq!(normal.text_scale(), 1.0);
        assert_eq!(compact.text_scale(), 15.0 / 13.0);
    }

    #[test]
    fn px_scales_logical_pixels() {
        assert_eq!(design(1.5).px(TITLEBAR_H), 60.0);
        assert_eq!(design(1.0).px(SPACE[3]), 8.0);
    }

    #[test]
    fn elevation_is_a_border_and_only_overlay_has_a_scrim() {
        let d = design(2.0);
        let t = d.tokens;
        let base = d.elevation(Elevation::Base);
        assert_eq!(base.surface[3], 0.0);
        assert!(base.scrim.is_none());
        let raised = d.elevation(Elevation::Raised);
        assert_eq!(raised.surface, rgba(t.surface, 1.0));
        let floating = d.elevation(Elevation::Floating);
        assert_eq!(floating.surface, rgba(t.surface_elevated, 1.0));
        assert_eq!(floating.border, rgba(t.border, 1.0));
        assert!(floating.scrim.is_none() && floating.shadow.is_none());
        let overlay = d.elevation(Elevation::Overlay);
        assert_eq!(overlay.surface, rgba(t.surface_overlay, 1.0));
        assert_eq!(overlay.scrim, Some(rgba(t.scrim, SCRIM_ALPHA)));
        assert!(overlay.shadow.is_none());
    }
}
