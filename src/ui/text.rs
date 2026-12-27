//! Cached UI text shaping on top of `cosmic-text`, sharing the terminal's
//! `FontSystem` and `GlyphAtlas`.

use std::borrow::Borrow;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use cosmic_text::fontdb::{self, Family, Style, Weight};
use cosmic_text::{Attrs, Buffer, Metrics, Shaping, Wrap};

use crate::fast_hash::FastMap;
use crate::renderer::FontSet;
use crate::ui::icons::ICON_FAMILY;

/// Maximum cached shaped strings before the oldest quarter is evicted.
const MAX_CACHE_ENTRIES: usize = 2048;
/// Number of least-recently-used entries evicted when the cache is full.
const EVICT_BATCH: usize = MAX_CACHE_ENTRIES / 4;

/// Font family category for UI text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
// Variants used across topbar, statusbar, tooltips and toasts.
pub enum UiFont {
    /// System sans-serif font (`Family::SansSerif`).
    Sans,
    /// The same, in italics.
    Italic,
    /// User's configured terminal monospace font.
    Mono,
    /// Embedded Lucide icon font (`assets/icons/lucide-subset.ttf`).
    Icon,
    /// The font picker's preview family (`FontSet::set_preview_family`,
    /// SPEC 10). The cache key does not hold the family: changing it calls
    /// [`TextCache::forget_font`] for this variant.
    Preview,
}

/// One shaped glyph positioned relative to the text run's top-left corner.
/// Positions are whole physical pixels (SPEC 11), so text drawn at a whole
/// pixel origin keeps every glyph and its baseline on the pixel grid.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PositionedGlyph {
    pub font_id: fontdb::ID,
    pub glyph_id: u16,
    /// Pen X offset from the text origin, in whole physical pixels.
    pub x: f32,
    /// Baseline Y offset from the text origin, in whole physical pixels.
    pub y: f32,
    /// Font size in physical pixels.
    pub size_px: f32,
    /// Part of an emoji: drawn in the colors its font gives it, if any.
    pub emoji: bool,
}

/// Result of shaping one line of UI text.
#[derive(Debug, Clone)]
pub struct ShapedText {
    pub width: f32,
    // Used by UI vertical centering in Steps 5–7.
    pub height: f32,
    pub glyphs: Arc<[PositionedGlyph]>,
    // Used by tests and tooltip truncation checks.
    pub truncated: bool,
}

#[derive(Debug, Clone)]
struct TextKey {
    text: String,
    font: UiFont,
    size_bits: u32,
    weight: u16,
    max_width_bits: Option<u32>,
}

struct BorrowedTextKey<'a> {
    text: &'a str,
    font: UiFont,
    size_bits: u32,
    weight: u16,
    max_width_bits: Option<u32>,
}

/// Borrowed lookup view so [`TextCache::shape`] never allocates a `String` on
/// cache hits.
trait TextKeyRef {
    fn parts(&self) -> (&str, UiFont, u32, u16, Option<u32>);
}

impl TextKeyRef for TextKey {
    fn parts(&self) -> (&str, UiFont, u32, u16, Option<u32>) {
        (
            self.text.as_str(),
            self.font,
            self.size_bits,
            self.weight,
            self.max_width_bits,
        )
    }
}

impl TextKeyRef for BorrowedTextKey<'_> {
    fn parts(&self) -> (&str, UiFont, u32, u16, Option<u32>) {
        (
            self.text,
            self.font,
            self.size_bits,
            self.weight,
            self.max_width_bits,
        )
    }
}

impl PartialEq for TextKey {
    fn eq(&self, other: &Self) -> bool {
        self.parts() == other.parts()
    }
}

impl Eq for TextKey {}

impl Hash for TextKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.parts().hash(state);
    }
}

impl PartialEq for dyn TextKeyRef + '_ {
    fn eq(&self, other: &Self) -> bool {
        self.parts() == other.parts()
    }
}

impl Eq for dyn TextKeyRef + '_ {}

impl Hash for dyn TextKeyRef + '_ {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.parts().hash(state);
    }
}

impl<'a> Borrow<dyn TextKeyRef + 'a> for TextKey {
    fn borrow(&self) -> &(dyn TextKeyRef + 'a) {
        self
    }
}

#[derive(Debug, Clone)]
struct CacheEntry {
    shaped: ShapedText,
    last_used: u64,
}

/// Cache of shaped single-line UI strings, invalidated on scale/DPI or font
/// changes.
#[derive(Debug, Default)]
pub struct TextCache {
    entries: FastMap<TextKey, CacheEntry>,
    clock: u64,
    scale_bits: u32,
    /// Glyphs shaped so far, for `--bench interact` (SPEC 43).
    shaped_glyphs: u64,
    #[cfg(test)]
    shape_calls: usize,
}

impl TextCache {
    /// Drops every cached string shaped with `font` (the preview family
    /// changed).
    pub fn forget_font(&mut self, font: UiFont) {
        self.entries.retain(|key, _| key.font != font);
    }

    // Used by App/UI in subsequent steps.
    pub fn new() -> Self {
        Self::default()
    }

    /// Updates the active UI scale (`ui_scale * window_scale`). Clears the
    /// cache when the scale changes.
    // Used on scale/config changes.
    pub fn set_scale(&mut self, effective_scale: f32) {
        let bits = effective_scale.to_bits();
        if self.scale_bits != bits {
            self.scale_bits = bits;
            self.entries.clear();
        }
    }

    pub fn shaped_glyphs(&self) -> u64 {
        self.shaped_glyphs
    }

    /// Drops all cached shaped runs (e.g. when the monospace font changes).
    // Used on config reload.
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Evicts the least-recently-used quarter of entries instead of clearing
    /// the entire cache.
    fn evict_lru(&mut self) {
        if self.entries.len() < EVICT_BATCH {
            return;
        }
        let mut stamps: Vec<u64> = self.entries.values().map(|e| e.last_used).collect();
        let (_, &mut cutoff, _) = stamps.select_nth_unstable(EVICT_BATCH);
        self.entries.retain(|_, e| e.last_used >= cutoff);
    }

    /// Shapes `text` (or returns the cached [`ShapedText`]). When `max_width`
    /// is `Some(w)` and the text overflows `w`, truncates at character
    /// boundaries with an ellipsis (`…`).
    // Used by UI widgets in Steps 4–7.
    pub fn shape(
        &mut self,
        fonts: &mut FontSet,
        text: &str,
        font: UiFont,
        size_px: f32,
        weight: u16,
        max_width: Option<f32>,
    ) -> &ShapedText {
        let size_bits = size_px.to_bits();
        let max_width_bits = max_width.map(f32::to_bits);
        let probe = BorrowedTextKey {
            text,
            font,
            size_bits,
            weight,
            max_width_bits,
        };
        let probe_ref: &dyn TextKeyRef = &probe;
        self.clock = self.clock.wrapping_add(1);
        let tick = self.clock;
        if !self.entries.contains_key(probe_ref) {
            if self.entries.len() >= MAX_CACHE_ENTRIES {
                self.evict_lru();
            }
            #[cfg(test)]
            {
                self.shape_calls += 1;
            }
            let shaped = shape_line(fonts, text, font, size_px, weight, max_width);
            self.shaped_glyphs += shaped.glyphs.len() as u64;
            let key = TextKey {
                text: text.to_owned(),
                font,
                size_bits,
                weight,
                max_width_bits,
            };
            self.entries.insert(
                key,
                CacheEntry {
                    shaped,
                    last_used: tick,
                },
            );
        }
        let entry = self
            .entries
            .get_mut(probe_ref)
            // Inserted right above when it was missing.
            .expect("entry just inserted or confirmed present");
        entry.last_used = tick;
        &entry.shaped
    }
}

fn shape_line(
    fonts: &mut FontSet,
    text: &str,
    font: UiFont,
    size_px: f32,
    weight: u16,
    max_width: Option<f32>,
) -> ShapedText {
    let size_px = size_px.max(1.0);
    let line_height = match font {
        UiFont::Icon => size_px.round().max(1.0),
        UiFont::Sans | UiFont::Italic | UiFont::Mono | UiFont::Preview => {
            (size_px * 1.3).round().max(size_px)
        }
    };
    let mono_family = match font {
        UiFont::Preview => fonts.preview_family().to_owned(),
        _ => fonts.primary_family().to_owned(),
    };
    let family = match font {
        UiFont::Sans | UiFont::Italic => Family::SansSerif,
        UiFont::Mono | UiFont::Preview => Family::Name(&mono_family),
        UiFont::Icon => Family::Name(ICON_FAMILY),
    };
    let mut attrs = Attrs::new().family(family).weight(Weight(weight));
    if font == UiFont::Italic {
        attrs = attrs.style(Style::Italic);
    }
    let full = shape_raw(fonts, text, &attrs, size_px, line_height);

    let Some(max_w) = max_width else {
        return full;
    };
    if full.width <= max_w || text.is_empty() {
        return full;
    }

    // Truncate with an ellipsis using binary search over char boundaries.
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut lo = 0usize;
    let mut hi = chars.len();
    let mut best: Option<ShapedText> = None;

    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let byte_end = if mid < chars.len() {
            chars[mid].0
        } else {
            text.len()
        };
        let mut candidate = String::with_capacity(byte_end + 3);
        candidate.push_str(&text[..byte_end]);
        candidate.push('…');
        let shaped = shape_raw(fonts, &candidate, &attrs, size_px, line_height);
        if shaped.width <= max_w {
            best = Some(shaped);
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }

    let mut out = best.unwrap_or_else(|| {
        let ellipsis = shape_raw(fonts, "…", &attrs, size_px, line_height);
        if ellipsis.width <= max_w {
            ellipsis
        } else {
            ShapedText {
                width: 0.0,
                height: line_height,
                glyphs: Arc::from([]),
                truncated: true,
            }
        }
    });
    out.truncated = true;
    out
}

/// Whether `cluster` shows as an emoji by default, or because a variant
/// selector or a keycap says so. Signs like `✓`, `⚠` or `→` are text.
fn is_emoji(cluster: &str) -> bool {
    let mut chars = cluster.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    let shown_so = matches!(first,
        '\u{1F000}'..='\u{1FAFF}'
        | '\u{231A}' | '\u{231B}' | '\u{23E9}'..='\u{23EC}' | '\u{23F0}' | '\u{23F3}'
        | '\u{25FD}' | '\u{25FE}' | '\u{2614}' | '\u{2615}' | '\u{2648}'..='\u{2653}'
        | '\u{267F}' | '\u{2693}' | '\u{26A1}' | '\u{26AA}' | '\u{26AB}' | '\u{26BD}'
        | '\u{26BE}' | '\u{26C4}' | '\u{26C5}' | '\u{26CE}' | '\u{26D4}' | '\u{26EA}'
        | '\u{26F2}' | '\u{26F3}' | '\u{26F5}' | '\u{26FA}' | '\u{26FD}' | '\u{2705}'
        | '\u{270A}' | '\u{270B}' | '\u{2728}' | '\u{274C}' | '\u{274E}'
        | '\u{2753}'..='\u{2755}' | '\u{2757}' | '\u{2795}'..='\u{2797}' | '\u{27B0}'
        | '\u{27BF}' | '\u{2B1B}' | '\u{2B1C}' | '\u{2B50}' | '\u{2B55}');
    match chars.next() {
        // Asked for as text.
        Some('\u{FE0E}') => false,
        Some('\u{FE0F}' | '\u{20E3}') => true,
        _ => shown_so,
    }
}

fn shape_raw(
    fonts: &mut FontSet,
    text: &str,
    attrs: &Attrs<'_>,
    size_px: f32,
    line_height: f32,
) -> ShapedText {
    if text.is_empty() {
        return ShapedText {
            width: 0.0,
            height: line_height,
            glyphs: Arc::from([]),
            truncated: false,
        };
    }
    let system = fonts.font_system_mut();
    let mut buffer = Buffer::new(system, Metrics::new(size_px, line_height));
    buffer.set_wrap(system, Wrap::None);
    buffer.set_size(system, None, None);
    buffer.set_text(system, text, attrs, Shaping::Advanced);
    buffer.shape_until_scroll(system, false);

    let plain = text.is_ascii();
    let mut width = 0.0_f32;
    let mut glyphs = Vec::new();
    for run in buffer.layout_runs() {
        width = width.max(run.line_w);
        for g in run.glyphs {
            glyphs.push(PositionedGlyph {
                font_id: g.font_id,
                glyph_id: g.glyph_id,
                x: g.x.round(),
                y: (run.line_y + g.y).round(),
                size_px,
                emoji: !plain && is_emoji(&run.text[g.start..g.end]),
            });
        }
    }
    ShapedText {
        width,
        height: line_height,
        glyphs: glyphs.into(),
        truncated: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::renderer::FontParams;
    use crate::ui::icons::Icon;

    fn test_fonts() -> FontSet {
        FontSet::new(1.0, &FontParams::default())
    }

    #[test]
    fn cache_hits_avoid_reshaping() {
        let mut fonts = test_fonts();
        let mut cache = TextCache::new();
        cache.set_scale(1.0);

        let w1 = cache
            .shape(&mut fonts, "hello world", UiFont::Sans, 13.0, 400, None)
            .width;
        assert!(w1 > 0.0);
        assert_eq!(cache.shape_calls, 1);

        let w2 = cache
            .shape(&mut fonts, "hello world", UiFont::Sans, 13.0, 400, None)
            .width;
        assert_eq!(w1, w2);
        assert_eq!(cache.shape_calls, 1);
    }

    #[test]
    fn truncates_with_ellipsis_when_exceeding_max_width() {
        let mut fonts = test_fonts();
        let mut cache = TextCache::new();
        let full_w = cache
            .shape(
                &mut fonts,
                "a very long directory path name",
                UiFont::Sans,
                13.0,
                400,
                None,
            )
            .width;
        let limit = (full_w * 0.4).max(20.0);
        let truncated = cache.shape(
            &mut fonts,
            "a very long directory path name",
            UiFont::Sans,
            13.0,
            400,
            Some(limit),
        );
        assert!(truncated.truncated);
        assert!(truncated.width <= limit + 0.5);
        assert!(!truncated.glyphs.is_empty());
    }

    #[test]
    fn only_emoji_are_marked_as_such() {
        for emoji in ["🚀", "👍🏽", "❤️", "1️⃣", "🇲🇽", "✅", "⚡"] {
            assert!(is_emoji(emoji), "{emoji}");
        }
        for text in ["a", "✓", "⚠", "→", "™", "❤", "❤\u{FE0E}", "\u{E0A0}", ""] {
            assert!(!is_emoji(text), "{text}");
        }
        let mut fonts = test_fonts();
        let mut cache = TextCache::new();
        let mut marks = |text| -> Vec<bool> {
            let shaped = cache.shape(&mut fonts, text, UiFont::Sans, 14.0, 400, None);
            shaped.glyphs.iter().map(|g| g.emoji).collect()
        };
        assert_eq!(marks("ab"), [false, false]);
        assert_eq!(marks("é✅b"), [false, true, false]);
    }

    #[test]
    fn scale_change_invalidates_cache() {
        let mut fonts = test_fonts();
        let mut cache = TextCache::new();
        cache.set_scale(1.0);
        cache.shape(&mut fonts, "main", UiFont::Sans, 13.0, 400, None);
        assert_eq!(cache.shape_calls, 1);

        cache.set_scale(1.5);
        cache.shape(&mut fonts, "main", UiFont::Sans, 13.0, 400, None);
        assert_eq!(cache.shape_calls, 2);
    }

    #[test]
    fn glyphs_and_baseline_are_whole_pixels() {
        let mut fonts = test_fonts();
        let mut cache = TextCache::new();
        // 13.75 px: fractional advances and line height (scale 1.25).
        for font in [UiFont::Sans, UiFont::Mono, UiFont::Icon] {
            let shaped = cache.shape(&mut fonts, "Wil fx 01", font, 13.75, 400, None);
            for g in shaped.glyphs.iter() {
                assert_eq!(g.x, g.x.round(), "{font:?}");
                assert_eq!(g.y, g.y.round(), "{font:?}");
            }
        }
    }

    #[test]
    fn embedded_lucide_icon_shapes_to_a_glyph() {
        let mut fonts = test_fonts();
        let mut cache = TextCache::new();
        let mut buf = [0u8; 4];
        let s = Icon::GitBranch.codepoint().encode_utf8(&mut buf);
        let shaped = cache.shape(&mut fonts, s, UiFont::Icon, 14.0, 400, None);
        assert_eq!(shaped.glyphs.len(), 1);
        assert!(shaped.width > 0.0);
    }

    #[test]
    fn lru_eviction_preserves_recent_entries() {
        let mut fonts = test_fonts();
        let mut cache = TextCache::new();
        cache.set_scale(1.0);

        // Fill the cache to capacity.
        for i in 0..MAX_CACHE_ENTRIES {
            let label = format!("item-{i}");
            cache.shape(&mut fonts, &label, UiFont::Sans, 13.0, 400, None);
        }
        assert_eq!(cache.entries.len(), MAX_CACHE_ENTRIES);
        assert_eq!(cache.shape_calls, MAX_CACHE_ENTRIES);

        // Touch the very first entry so it becomes most-recently-used.
        cache.shape(&mut fonts, "item-0", UiFont::Sans, 13.0, 400, None);
        assert_eq!(cache.shape_calls, MAX_CACHE_ENTRIES);

        // One more miss triggers partial LRU eviction (not a full clear).
        cache.shape(&mut fonts, "overflow", UiFont::Sans, 13.0, 400, None);
        assert_eq!(cache.shape_calls, MAX_CACHE_ENTRIES + 1);
        assert!(
            cache.entries.len() >= MAX_CACHE_ENTRIES - EVICT_BATCH,
            "expected partial eviction, got {} entries",
            cache.entries.len()
        );

        // Both the touched entry (`item-0`) and the latest entries stay cached.
        let calls_before = cache.shape_calls;
        cache.shape(&mut fonts, "item-0", UiFont::Sans, 13.0, 400, None);
        cache.shape(
            &mut fonts,
            &format!("item-{}", MAX_CACHE_ENTRIES - 1),
            UiFont::Sans,
            13.0,
            400,
            None,
        );
        assert_eq!(cache.shape_calls, calls_before);
    }
}
