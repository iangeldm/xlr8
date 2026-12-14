//! SVG (SPEC 23): rasterized on `media-worker` at the size it is shown.

use std::sync::{Arc, OnceLock};

use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::{self, fontdb};

use super::DecodedImage;
use super::raster::fitted;

static SYSTEM_FONTS: OnceLock<Arc<fontdb::Database>> = OnceLock::new();

/// The fonts of the system, loaded at most once per process and shared across
/// SVG viewing, remote SVG badges, and Mermaid diagrams.
pub fn system_fonts() -> Arc<fontdb::Database> {
    Arc::clone(SYSTEM_FONTS.get_or_init(|| {
        let mut fonts = fontdb::Database::new();
        fonts.load_system_fonts();
        Arc::new(fonts)
    }))
}

/// Draws `source` at `scale` pixels per unit, within `max_side` and
/// `max_bytes`. Also gives the size of the drawing, in whole units.
pub fn rasterize(
    source: &str,
    scale: f32,
    fonts: &Arc<fontdb::Database>,
    max_side: u32,
    max_bytes: u64,
) -> Result<(DecodedImage, (u32, u32)), String> {
    let options = usvg::Options {
        fontdb: Arc::clone(fonts),
        ..usvg::Options::default()
    };
    let tree = usvg::Tree::from_str(source, &options).map_err(|err| err.to_string())?;
    let size = tree.size();
    let natural = (size.width().ceil() as u32, size.height().ceil() as u32);
    let side = |units: f32| ((units * scale).ceil() as u32).max(1);
    let (width, height) = fitted(side(size.width()), side(size.height()), max_side, max_bytes);
    let mut pixmap =
        Pixmap::new(width, height).ok_or_else(|| "The drawing is too large".to_owned())?;
    let transform =
        Transform::from_scale(width as f32 / size.width(), height as f32 / size.height());
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    // tiny-skia's pixels are premultiplied RGBA already.
    let image = DecodedImage {
        width,
        height,
        pixels: pixmap.take().into(),
    };
    Ok((image, natural))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="3">
        <rect width="4" height="3" fill="red" opacity="0.5"/></svg>"#;

    fn draw(source: &str, scale: f32) -> Result<(DecodedImage, (u32, u32)), String> {
        let fonts = Arc::new(fontdb::Database::new());
        rasterize(source, scale, &fonts, 1000, 1 << 20)
    }

    #[test]
    fn it_is_drawn_at_the_asked_scale_premultiplied() {
        let (image, natural) = draw(RED, 2.0).unwrap();
        assert_eq!(natural, (4, 3));
        assert_eq!((image.width, image.height), (8, 6));
        let [r, g, b, a] = image.pixels[..4] else {
            panic!("no pixels");
        };
        assert!(r.abs_diff(128) <= 1 && a.abs_diff(128) <= 1 && g == 0 && b == 0);
    }

    #[test]
    fn a_huge_zoom_stays_within_a_texture() {
        let (image, _) = draw(RED, 10_000.0).unwrap();
        assert!(image.width <= 1000 && image.byte_len() <= 1 << 20);
    }

    #[test]
    fn a_broken_drawing_says_why() {
        assert!(draw("<svg", 1.0).is_err());
    }
}
