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
}

struct BorrowedTextKey<'a> {
    text: &'a str,
    font: UiFont,
    size_bits: u32,
    weight: u16,
}

/// Borrowed lookup view so [`TextCache::shape`] never allocates a `String` on
/// cache hits.
trait TextKeyRef {
    fn parts(&self) -> (&str, UiFont, u32, u16);
}

impl TextKeyRef for TextKey {
    fn parts(&self) -> (&str, UiFont, u32, u16) {
        (self.text.as_str(), self.font, self.size_bits, self.weight)
    }
}

impl TextKeyRef for BorrowedTextKey<'_> {
    fn parts(&self) -> (&str, UiFont, u32, u16) {
        (self.text, self.font, self.size_bits, self.weight)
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
    /// All of the text.
    shaped: ShapedText,
    /// What it was cut to, oldest first.
    cuts: Vec<Cut>,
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
        self.shape_cut(fonts, text, font, size_px, weight, max_width, CutAt::End)
    }

    /// [`Self::shape`], with the ellipsis where `at` says.
    #[allow(clippy::too_many_arguments)]
    pub fn shape_cut(
        &mut self,
        fonts: &mut FontSet,
        text: &str,
        font: UiFont,
        size_px: f32,
        weight: u16,
        max_width: Option<f32>,
        at: CutAt,
    ) -> &ShapedText {
        let size_bits = size_px.to_bits();
        let probe = BorrowedTextKey {
            text,
            font,
            size_bits,
            weight,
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
            let shaped = Shaper::new(fonts, font, size_px, weight).shape(text);
            self.shaped_glyphs += shaped.glyphs.len() as u64;
            let key = TextKey {
                text: text.to_owned(),
                font,
                size_bits,
                weight,
            };
            self.entries.insert(
                key,
                CacheEntry {
                    shaped,
                    cuts: Vec::new(),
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
        let Some(max_w) = max_width.filter(|&w| entry.shaped.width > w && !text.is_empty()) else {
            return &entry.shaped;
        };
        // A few pixels more or less rarely let another letter in.
        let fits = |cut: &Cut| cut.at == at && cut.fits(max_w);
        let known = entry.cuts.iter().position(fits);
        let index = known.unwrap_or_else(|| {
            #[cfg(test)]
            {
                self.shape_calls += 1;
            }
            let mut shaper = Shaper::new(fonts, font, size_px, weight);
            let cut = shaper.cut(text, entry.shaped.width, max_w, at, &entry.cuts);
            self.shaped_glyphs += cut.shaped.glyphs.len() as u64;
            if entry.cuts.len() == MAX_CUTS {
                entry.cuts.remove(0);
            }
            entry.cuts.push(cut);
            entry.cuts.len() - 1
        });
        &entry.cuts[index].shaped
    }
}

/// Cuts kept of a text: the ones a divider goes through, there and back.
const MAX_CUTS: usize = 32;

/// Where a text that does not fit loses its letters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CutAt {
    End,
    Middle,
}

impl CutAt {
    /// `text`, whose characters start at `starts`, with only `keep` of them.
    fn cut(self, text: &str, starts: &[usize], keep: usize) -> String {
        let head = match self {
            Self::End => keep,
            Self::Middle => keep / 2,
        };
        let start = |i: usize| starts.get(i).copied().unwrap_or(text.len());
        let tail = start(starts.len() - (keep - head));
        format!("{}…{}", &text[..start(head)], &text[tail..])
    }
}

/// A text that did not fit, with its ellipsis.
#[derive(Debug, Clone)]
struct Cut {
    at: CutAt,
    /// Letters it has.
    keep: usize,
    shaped: ShapedText,
    /// The same for every width from this one to `under`, where one letter
    /// more fits.
    from: f32,
    under: f32,
}

impl Cut {
    fn fits(&self, max_w: f32) -> bool {
        (self.from..self.under).contains(&max_w)
    }
}

/// Shapes texts of a font, a size and a weight.
struct Shaper<'a> {
    fonts: &'a mut FontSet,
    font: UiFont,
    size_px: f32,
    line_height: f32,
    weight: u16,
    mono_family: String,
}

impl<'a> Shaper<'a> {
    fn new(fonts: &'a mut FontSet, font: UiFont, size_px: f32, weight: u16) -> Self {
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
        Self {
            fonts,
            font,
            size_px,
            line_height,
            weight,
            mono_family,
        }
    }

    fn shape(&mut self, text: &str) -> ShapedText {
        let family = match self.font {
            UiFont::Sans | UiFont::Italic => Family::SansSerif,
            UiFont::Mono | UiFont::Preview => Family::Name(&self.mono_family),
            UiFont::Icon => Family::Name(ICON_FAMILY),
        };
        let mut attrs = Attrs::new().family(family).weight(Weight(self.weight));
        if self.font == UiFont::Italic {
            attrs = attrs.style(Style::Italic);
        }
        shape_raw(self.fonts, text, &attrs, self.size_px, self.line_height)
    }

    /// `text`, `full` wide and wider than `max_w`, with an ellipsis: binary
    /// search over char boundaries, from what its `known` cuts measure.
    fn cut(&mut self, text: &str, full: f32, max_w: f32, at: CutAt, known: &[Cut]) -> Cut {
        let starts: Vec<usize> = text.char_indices().map(|(at, _)| at).collect();
        // Of characters: `lo` fit, and more than `hi` do not.
        let (mut lo, mut hi) = (0, starts.len() - 1);
        let mut best: Option<ShapedText> = None;
        let mut under = f32::INFINITY;
        for cut in known.iter().filter(|cut| cut.at == at && cut.keep > 0) {
            if cut.shaped.width > max_w {
                under = under.min(cut.shaped.width);
                hi = hi.min(cut.keep - 1);
            } else if cut.keep > lo {
                lo = cut.keep;
                best = Some(cut.shaped.clone());
            }
        }
        // What would fit if every letter were as wide, and around it.
        let guess = ((max_w - self.size_px).max(0.0) / full * starts.len() as f32) as usize;
        let mut near = [guess, guess + 1].into_iter();
        while lo < hi {
            let guess = near.next().filter(|g| (lo + 1..=hi).contains(g));
            let mid = guess.unwrap_or((lo + hi).div_ceil(2));
            let shaped = self.shape(&at.cut(text, &starts, mid));
            if shaped.width <= max_w {
                best = Some(shaped);
                lo = mid;
            } else {
                under = under.min(shaped.width);
                hi = mid - 1;
            }
        }
        // All of it plus the ellipsis is wider than all of it.
        let under = under.min(full);
        let mut shaped = best.unwrap_or_else(|| self.shape("…"));
        let mut from = shaped.width;
        let mut limit = under;
        if shaped.width > max_w {
            // Not even the ellipsis.
            limit = shaped.width;
            from = f32::NEG_INFINITY;
            shaped = ShapedText {
                width: 0.0,
                height: self.line_height,
                glyphs: Arc::from([]),
                truncated: true,
            };
        }
        shaped.truncated = true;
        Cut {
            at,
            keep: lo,
            shaped,
            from,
            under: limit,
        }
    }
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
    fn a_cut_text_is_kept_while_the_same_letters_fit() {
        let mut fonts = test_fonts();
        let (mut kept, text) = (TextCache::new(), "src/app/frame_panes_ui.rs — working tree");
        let glyphs = |cache: &mut TextCache, fonts: &mut FontSet, w: f32, at| {
            let shaped = cache.shape_cut(fonts, text, UiFont::Sans, 13.0, 400, Some(w), at);
            assert!(shaped.width <= w);
            (shaped.glyphs.to_vec(), shaped.truncated)
        };
        // Every width, as a divider being dragged does, there and back.
        for at in [CutAt::End, CutAt::Middle] {
            for w in (0..320).chain((0..320).rev()) {
                let w = w as f32;
                let fresh = glyphs(&mut TextCache::new(), &mut fonts, w, at);
                assert_eq!(glyphs(&mut kept, &mut fonts, w, at), fresh, "{at:?} {w}");
            }
        }
        // The whole one, and one cut for each letter and for none, each way.
        let most = 1 + 4 * (text.chars().count() + 2);
        assert!(kept.shape_calls <= most, "{}", kept.shape_calls);
        // Nothing to cut.
        let empty = kept.shape(&mut fonts, "", UiFont::Sans, 13.0, 400, Some(-1.0));
        assert!(!empty.truncated);
    }

    /// What a cut takes from its neighbors is what it would measure alone.
    #[test]
    fn cuts_are_the_same_whatever_was_cut_before() {
        let mut fonts = test_fonts();
        let text = "src/a long path/with—dashes/file.rs";
        for at in [CutAt::End, CutAt::Middle] {
            let mut dragged = TextCache::new();
            for width in (0..220).rev().step_by(3).chain((0..220).step_by(7)) {
                let mut cut = |cache: &mut TextCache| {
                    let width = Some(width as f32);
                    let cut = cache.shape_cut(&mut fonts, text, UiFont::Sans, 13.0, 400, width, at);
                    let glyphs = cut.glyphs.iter().map(|g| (g.glyph_id, g.x as i32));
                    (cut.width, cut.truncated, glyphs.collect::<Vec<_>>())
                };
                assert_eq!(
                    cut(&mut dragged),
                    cut(&mut TextCache::new()),
                    "{at:?} {width}"
                );
            }
        }
    }

    #[test]
    fn a_cut_in_the_middle_keeps_both_ends() {
        let text = "añb—cd";
        let starts: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
        let cut = |at: CutAt, keep| at.cut(text, &starts, keep);
        assert_eq!(cut(CutAt::Middle, 5), "añ…—cd");
        assert_eq!(cut(CutAt::Middle, 1), "…d");
        assert_eq!(cut(CutAt::End, 3), "añb…");
        assert_eq!(cut(CutAt::End, 0), "…");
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
