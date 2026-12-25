//! The mark of browser nodes: part of the Pyodide logo (see the licence in the
//! file), in the colors of the theme.

use egui::{Color32, ColorImage, Context, Id, TextureFilter, TextureHandle, TextureOptions};
use resvg::{tiny_skia, usvg};

const SVG: &str = include_str!("../assets/pyodide-icon.svg");
/// Pixels of a side: enough when zoomed in, and scaled down with mipmaps.
const SIZE: u32 = 96;

/// The icon with letters in the color `letters`.
fn render(letters: Color32) -> Option<ColorImage> {
    let [r, g, b, _] = letters.to_array();
    let svg = SVG.replace("#000000", &format!("#{r:02x}{g:02x}{b:02x}"));
    let tree = usvg::Tree::from_str(
        &svg,
        &usvg::Options::default(),
        &usvg::Resolvers::default(),
    )
    .ok()?;
    let mut pixmap = tiny_skia::Pixmap::new(SIZE, SIZE)?;
    let scale = SIZE as f32 / tree.size().width();
    let transform = tiny_skia::Transform::from_scale(scale, scale);
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    let size = [SIZE as usize; 2];
    Some(ColorImage::from_rgba_premultiplied(size, pixmap.data()))
}

/// The icon as a texture, drawn once per color of the letters.
pub(crate) fn texture(ctx: &Context, letters: Color32) -> Option<TextureHandle> {
    let id = Id::unique(("pyodide-icon", letters));
    if let Some(texture) = ctx.data(|d| d.get_temp::<TextureHandle>(id)) {
        return Some(texture);
    }
    let options = TextureOptions {
        mipmap_mode: Some(TextureFilter::Linear),
        ..TextureOptions::LINEAR
    };
    let texture = ctx.load_texture("pyodide-icon", render(letters)?, options);
    ctx.data_mut(|d| d.insert_temp(id, texture.clone()));
    Some(texture)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_the_letters_in_the_given_color_and_the_badge_in_purple() {
        let image = render(Color32::from_rgb(0, 200, 0)).unwrap();
        let has = |color| image.pixels().contains(&color);
        assert!(has(Color32::from_rgb(0, 200, 0)));
        assert!(has(Color32::from_rgb(0x65, 0x4f, 0xf0)));
        assert!(!has(Color32::BLACK));
    }
}
