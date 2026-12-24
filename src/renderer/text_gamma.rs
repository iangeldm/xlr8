//! Text coverage correction (SPEC 11), DirectWrite grayscale style: enhanced
//! contrast for dark text, then a gamma correction polynomial weighted by the
//! text color's luminance, so light-on-dark and dark-on-light text keep the
//! same visual weight on the non-sRGB surface.
//!
//! The shaders (`glyph.wgsl`, `ui_glyph.wgsl`) run the same function; the
//! constants reach them through the `Globals` uniform. Built-in drawing
//! characters skip it.

/// Gamma the correction targets (DirectWrite's grayscale default).
pub const TEXT_GAMMA: f32 = 1.8;

/// Grayscale enhanced contrast (DirectWrite's default).
pub const TEXT_ENHANCED_CONTRAST: f32 = 0.5;

/// DirectWrite's gamma-incorrect target ratios for gamma 1.0, 1.1, …, 2.2
/// (before the division by 4 that [`gamma_ratios`] applies).
const GAMMA_RATIOS: [[f32; 4]; 13] = [
    [0.0000, 0.0000, 0.0000, 0.0000],
    [0.0166, -0.0807, 0.2227, -0.0751],
    [0.0350, -0.1760, 0.4325, -0.1370],
    [0.0543, -0.2821, 0.6302, -0.1876],
    [0.0739, -0.3963, 0.8167, -0.2287],
    [0.0933, -0.5161, 0.9926, -0.2616],
    [0.1121, -0.6395, 1.1588, -0.2877],
    [0.1300, -0.7649, 1.3159, -0.3080],
    [0.1469, -0.8911, 1.4644, -0.3234],
    [0.1627, -1.0170, 1.6051, -0.3347],
    [0.1773, -1.1420, 1.7385, -0.3426],
    [0.1908, -1.2652, 1.8650, -0.3476],
    [0.2031, -1.3864, 1.9851, -0.3501],
];

/// Polynomial coefficients of the gamma correction for `gamma`, nearest
/// tenth in `[1.0, 2.2]`. Precomputed on the CPU and passed to the shaders.
pub fn gamma_ratios(gamma: f32) -> [f32; 4] {
    let i = ((gamma - 1.0) * 10.0).round().clamp(0.0, 12.0) as usize;
    GAMMA_RATIOS[i].map(|r| r / 4.0)
}

/// Luminance of a (normalized sRGB) text color, as DirectWrite weighs it.
#[cfg(test)]
pub fn luma(rgb: [f32; 3]) -> f32 {
    rgb[0] * 0.30 + rgb[1] * 0.59 + rgb[2] * 0.11
}

/// CPU copy of the shader's correction, for the tests: `coverage` of a glyph
/// pixel in text of luminance `fg_luma`, both in `[0, 1]`.
#[cfg(test)]
pub fn correct_coverage(coverage: f32, fg_luma: f32) -> f32 {
    let g = gamma_ratios(TEXT_GAMMA);
    // Light text gets no extra contrast.
    let k = TEXT_ENHANCED_CONTRAST * (4.0 * (0.75 - fg_luma)).clamp(0.0, 1.0);
    let a = coverage * (k + 1.0) / (coverage * k + 1.0);
    let f = fg_luma;
    (a + a * (1.0 - a) * ((g[0] * f + g[1]) * a + (g[2] * f + g[3]))).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LUMAS: [f32; 6] = [0.0, 0.2, 0.5, 0.75, 0.9, 1.0];

    #[test]
    fn ends_are_fixed() {
        for l in LUMAS {
            assert_eq!(correct_coverage(0.0, l), 0.0, "{l}");
            assert!((correct_coverage(1.0, l) - 1.0).abs() < 1e-6, "{l}");
        }
    }

    #[test]
    fn monotonic_in_coverage() {
        for l in LUMAS {
            let mut last = 0.0;
            for i in 1..=255 {
                let v = correct_coverage(i as f32 / 255.0, l);
                assert!(v >= last, "luma {l}, coverage {i}: {v} < {last}");
                last = v;
            }
        }
    }

    #[test]
    fn white_text_gets_less_coverage_than_black() {
        let white = correct_coverage(0.5, luma([1.0; 3]));
        let black = correct_coverage(0.5, luma([0.0; 3]));
        assert!(white < black, "{white} >= {black}");
    }

    #[test]
    fn ratios_follow_the_gamma() {
        assert_eq!(gamma_ratios(1.0), [0.0; 4]);
        assert_eq!(gamma_ratios(1.8), GAMMA_RATIOS[8].map(|r| r / 4.0));
        assert_eq!(gamma_ratios(9.0), GAMMA_RATIOS[12].map(|r| r / 4.0));
    }
}
