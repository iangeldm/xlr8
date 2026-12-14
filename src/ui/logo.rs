//! The xlr8 logo: the window icon and the mark drawn in the interface.
//!
//! The interface draws through a one-channel glyph atlas, so the logo is
//! kept as color layers: `assets/logo/xlr8-mark.bin` is the logo at 256 px
//! with a 64-color palette (an index and an alpha per pixel). Each layer is
//! the coverage of one palette color, scaled down with a box filter to the
//! drawn size and drawn as a mask in its color, back to front.
//!
//! Format: `XLB1` (RLE-compressed layered icon, same format as `ui::brands`
//! and `ui::files::file_icons`, SPEC 20).

use crate::config::theme::Rgb;

const MARK: &[u8] = include_bytes!("../../assets/logo/xlr8-mark.bin");
/// The logo at 64 × 64, straight RGBA, for the window icon.
const WINDOW_ICON: &[u8] = include_bytes!("../../assets/logo/xlr8-64.rgba");
const WINDOW_ICON_SIDE: u32 = 64;

/// Largest size the mark is drawn at (its source side).
pub const MAX_SIZE: u16 = 256;

/// The window and taskbar icon (Windows and X11; macOS takes the bundle's).
pub fn window_icon() -> Option<winit::window::Icon> {
    winit::window::Icon::from_rgba(WINDOW_ICON.to_vec(), WINDOW_ICON_SIDE, WINDOW_ICON_SIDE)
        .map_err(|err| log::warn!("window icon: {err}"))
        .ok()
}

fn mark() -> Option<PackedXlb1> {
    decode_xlb1(MARK, false)
}

/// One color layer of the mark at a size: its palette slot, color and
/// `size * size` coverage mask.
pub struct Layer {
    pub slot: u8,
    pub color: Rgb,
    pub mask: Vec<u8>,
}

/// The non-empty layers of the mark at `size` px (`1..=MAX_SIZE`), in
/// palette order.
pub fn layers(size: u16) -> Vec<Layer> {
    let Some(mark) = mark() else {
        log::warn!("logo: malformed mark data");
        return Vec::new();
    };
    let size = size.clamp(1, MAX_SIZE);
    layers_of(
        usize::from(mark.side),
        &mark.palette,
        &mark.index,
        &mark.alpha,
        size,
    )
}

/// The non-empty color layers of a paletted image (`side` × `side`, an
/// index and an alpha per pixel) scaled to `size` px with a box filter, in
/// palette order. Shared with the tool logos (`ui::brands`).
pub fn layers_of(
    side: usize,
    palette: &[Rgb],
    index: &[u8],
    alpha: &[u8],
    size: u16,
) -> Vec<Layer> {
    let size = usize::from(size.max(1)).min(side.max(1));
    let n = side;
    let k = palette.len();
    if n == 0 || k == 0 || index.len() < n * n || alpha.len() < n * n {
        return Vec::new();
    }
    // Box filter: every source pixel adds its alpha to its layer in the
    // target pixel it falls in; the sums are divided by the pixel count.
    let mut sums = vec![0u32; k * size * size];
    let mut counts = vec![0u32; size * size];
    for sy in 0..n {
        let ty = sy * size / n;
        for sx in 0..n {
            let tx = sx * size / n;
            let src = sy * n + sx;
            let dst = ty * size + tx;
            counts[dst] += 1;
            let layer = usize::from(index[src]).min(k - 1);
            sums[layer * size * size + dst] += u32::from(alpha[src]);
        }
    }
    // The layers are drawn back to front with `over`, so a layer's alpha is
    // its coverage divided by what the layers above leave visible: the
    // result equals the coverage-weighted sum, without the background
    // showing through the seams between colors.
    let mut above = vec![0.0f32; size * size];
    let mut out: Vec<Layer> = (0..k)
        .rev()
        .filter_map(|layer| {
            let sums = &sums[layer * size * size..(layer + 1) * size * size];
            if sums.iter().all(|&s| s == 0) {
                return None;
            }
            let mask = sums
                .iter()
                .zip(&counts)
                .zip(above.iter_mut())
                .map(|((&s, &c), above)| {
                    let cov = s as f32 / (c.max(1) as f32 * 255.0);
                    let visible = 1.0 - *above;
                    *above += cov;
                    let a = if visible <= f32::EPSILON {
                        0.0
                    } else {
                        cov / visible
                    };
                    (a.clamp(0.0, 1.0) * 255.0).round() as u8
                })
                .collect();
            Some(Layer {
                slot: layer as u8,
                color: palette[layer],
                mask,
            })
        })
        .collect();
    out.reverse();
    out
}

/// One unpacked variant of an `XLB1` layered icon (`scripts/brands.py`,
/// `scripts/file_icons.py`).
pub(crate) struct PackedXlb1 {
    pub side: u16,
    pub palette: Vec<Rgb>,
    pub index: Vec<u8>,
    pub alpha: Vec<u8>,
}

/// Unpacks the variant for a light (`light`) or dark background from an
/// `XLB1` buffer; artwork with one variant uses it for both. `None` when
/// malformed.
pub(crate) fn decode_xlb1(data: &[u8], light: bool) -> Option<PackedXlb1> {
    let rest = data.strip_prefix(b"XLB1")?;
    let (head, mut rest) = rest.split_at_checked(3)?;
    let side = u16::from_le_bytes([head[0], head[1]]);
    let variants = usize::from(head[2]);
    let want = if light && variants > 1 { 1 } else { 0 };
    let pixels = usize::from(side) * usize::from(side);
    for v in 0..variants {
        let (&k, tail) = rest.split_first()?;
        let k = usize::from(k);
        let (pal, tail) = tail.split_at_checked(k * 3)?;
        let (count, tail) = tail.split_at_checked(4)?;
        let runs = u32::from_le_bytes([count[0], count[1], count[2], count[3]]) as usize;
        let (body, tail) = tail.split_at_checked(runs.checked_mul(3)?)?;
        rest = tail;
        if v != want {
            continue;
        }
        let mut index = Vec::with_capacity(pixels);
        let mut alpha = Vec::with_capacity(pixels);
        for run in body.as_chunks::<3>().0 {
            let len = usize::from(run[0]);
            if usize::from(run[1]) >= k.max(1) {
                return None;
            }
            index.extend(std::iter::repeat_n(run[1], len));
            alpha.extend(std::iter::repeat_n(run[2], len));
        }
        if index.len() != pixels {
            return None;
        }
        return Some(PackedXlb1 {
            side,
            palette: pal
                .as_chunks::<3>()
                .0
                .iter()
                .map(|c| Rgb(c[0], c[1], c[2]))
                .collect(),
            index,
            alpha,
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mark_and_icon_decode() {
        let mark = mark().expect("valid mark data");
        assert_eq!(mark.side, MAX_SIZE);
        assert!(mark.palette.len() <= 64);
        assert_eq!(
            WINDOW_ICON.len(),
            (WINDOW_ICON_SIDE * WINDOW_ICON_SIDE * 4) as usize
        );
        assert!(window_icon().is_some());
    }

    #[test]
    fn layers_cover_the_logo_and_not_the_corners() {
        for size in [16u16, 20, 64, 256] {
            let layers = layers(size);
            assert!(!layers.is_empty());
            let s = usize::from(size);
            // Alpha of the layers composited with `over`.
            let coverage = |x: usize, y: usize| -> f32 {
                1.0 - layers
                    .iter()
                    .map(|l| 1.0 - f32::from(l.mask[y * s + x]) / 255.0)
                    .product::<f32>()
            };
            // Transparent corner, opaque center (within rounding).
            assert!(coverage(0, 0) < 0.01, "size {size}");
            assert!(coverage(s / 2, s / 2) > 0.98, "size {size}");
        }
    }
}
