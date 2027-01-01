//! Formulas written as LaTeX, drawn.
//!
//! A formula is typeset by RaTeX, which lays out math the way KaTeX does
//! and carries KaTeX's fonts, so it looks here as it does on the web page.
//! It is made into a picture once, at the size and in the colour asked
//! for, and kept for as long as it goes on being shown.
//!
//! The formula is somebody else's to write. RaTeX holds what it reads to
//! limits of its own, on how deep it nests and how much it draws; what is
//! longer than [`LONGEST`] or would be drawn larger than [`LARGEST`] is
//! not typeset at all, and neither is what makes the typesetter give up.
//! All of that is shown as it was written.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use egui::{Color32, ColorImage, Context, Id, TextureHandle, TextureOptions, Vec2};
use ratex_layout::LayoutOptions;
use ratex_render::RenderOptions;
use ratex_types::color::Color;
use ratex_types::math_style::MathStyle;

/// The longest formula that is typeset, in bytes.
pub const LONGEST: usize = 4000;
/// The largest picture a formula is made into, in pixels.
const LARGEST: (f64, f64) = (8192.0, 4096.0);
/// Clear pixels around the formula in its picture: a slanted letter
/// reaches a little past the width it is counted as having.
const EDGE: f32 = 2.0;
/// How many frames a formula is kept for after it was last shown.
const KEPT_FOR: u64 = 600;

/// A formula as a picture.
pub struct Formula {
    pub texture: TextureHandle,
    /// How large it is drawn, in points, with the clear edge around it.
    pub size: Vec2,
    /// How far below the top of the picture the line it is written on
    /// runs, in points.
    pub baseline: f32,
    /// How wide the clear edge is, in points.
    pub edge: f32,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    tex: String,
    display: bool,
    /// The height of the text it stands in, in hundredths of a pixel.
    em: u32,
    color: Color32,
}

type Typeset = Result<Arc<Formula>, String>;

#[derive(Default)]
struct Kept {
    formulas: HashMap<Key, (u64, Typeset)>,
}

/// The picture of `tex`, for text `size` points tall in `color`: set as a
/// line of its own if `display`, and as part of a line of text if not. Or
/// why there is none.
pub fn formula(ctx: &Context, tex: &str, display: bool, size: f32, color: Color32) -> Typeset {
    let scale = ctx.pixels_per_point();
    let em = size * scale;
    let key = Key {
        tex: tex.to_owned(),
        display,
        em: (em * 100.0).round() as u32,
        color,
    };
    let kept = ctx.data_mut(|data| {
        data.get_temp_mut_or_default::<Arc<Mutex<Kept>>>(Id::NULL)
            .clone()
    });
    let mut kept = kept.lock().unwrap();
    let now = ctx.cumulative_frame_nr();
    kept.formulas
        .retain(|_, (shown, _)| now.saturating_sub(*shown) < KEPT_FOR);
    let (shown, typeset) = kept.formulas.entry(key).or_insert_with(|| {
        let typeset = picture(tex, display, em, color).map(|(image, baseline)| {
            let size = Vec2::new(image.width() as f32, image.height() as f32) / scale;
            let texture = ctx.load_texture("formula", image, TextureOptions::LINEAR);
            Arc::new(Formula {
                texture,
                size,
                baseline: baseline / scale,
                edge: EDGE / scale,
            })
        });
        (now, typeset)
    });
    *shown = now;
    typeset.clone()
}

/// Typesets `tex` with letters `em` pixels tall. Gives the picture and how
/// far below its top the baseline runs, in pixels.
pub fn picture(
    tex: &str,
    display: bool,
    em: f32,
    color: Color32,
) -> Result<(ColorImage, f32), String> {
    if tex.len() > LONGEST {
        return Err(format!("longer than {LONGEST} characters"));
    }
    if tex.trim().is_empty() {
        return Err("empty".to_owned());
    }
    let tex = tex.to_owned();
    // A formula that the typesetter cannot stand must not take the window
    // with it.
    std::panic::catch_unwind(move || typeset(&tex, display, em, color))
        .unwrap_or_else(|_| Err("it cannot be typeset".to_owned()))
}

/// Why the typesetter turned a formula down, in fewer of its own words.
fn reason(message: &str) -> String {
    match message.strip_prefix("Undefined control sequence: ") {
        Some(command) => format!("{command} is not a command"),
        None => message.to_owned(),
    }
}

fn typeset(tex: &str, display: bool, em: f32, color: Color32) -> Result<(ColorImage, f32), String> {
    let nodes = ratex_parser::parse(tex).map_err(|err| reason(&err.message))?;
    let [r, g, b, a] = color
        .to_srgba_unmultiplied()
        .map(|part| f32::from(part) / 255.0);
    let options = LayoutOptions {
        style: if display {
            MathStyle::Display
        } else {
            MathStyle::Text
        },
        color: Color::new(r, g, b, a),
        ..LayoutOptions::default()
    };
    let laid_out = ratex_layout::layout(&nodes, &options);
    ratex_layout::validate_layout(&laid_out)?;
    let list = ratex_layout::to_display_list(&laid_out);
    let em_wide = f64::from(em);
    if list.width * em_wide > LARGEST.0 || list.total_height() * em_wide > LARGEST.1 {
        return Err("too large to draw".to_owned());
    }
    let png = ratex_render::render_to_png(
        &list,
        &RenderOptions {
            font_size: em,
            padding: EDGE,
            background_color: Color::new(0.0, 0.0, 0.0, 0.0),
            font_dir: String::new(),
            device_pixel_ratio: 1.0,
        },
    )?;
    let drawn = image::load_from_memory_with_format(&png, image::ImageFormat::Png)
        .map_err(|err| err.to_string())?
        .into_rgba8();
    let size = [drawn.width() as usize, drawn.height() as usize];
    let image = ColorImage::from_rgba_unmultiplied(size, drawn.as_raw());
    Ok((image, EDGE + list.height as f32 * em))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inked(image: &ColorImage) -> usize {
        image.pixels.iter().filter(|pixel| pixel.a() > 0).count()
    }

    #[test]
    fn a_formula_is_drawn_in_the_colour_asked_for() {
        let color = Color32::from_rgb(200, 100, 50);
        let (image, baseline) = picture(r"x^2 + \frac{1}{2}", false, 32.0, color).unwrap();
        assert!(inked(&image) > 100);
        assert!(baseline > 0.0 && baseline < image.height() as f32);
        let solid = image.pixels.iter().find(|pixel| pixel.a() == 255).unwrap();
        assert_eq!((solid.r(), solid.g(), solid.b()), (200, 100, 50));
    }

    #[test]
    fn a_line_of_its_own_is_set_larger_than_part_of_a_line() {
        let tex = r"\sum_{i=1}^{n} \frac{1}{i}";
        let (in_line, _) = picture(tex, false, 32.0, Color32::WHITE).unwrap();
        let (alone, _) = picture(tex, true, 32.0, Color32::WHITE).unwrap();
        assert!(alone.height() > in_line.height());
    }

    #[test]
    fn what_cannot_be_typeset_says_why() {
        for tex in [
            r"\frac{1}{",
            r"\nosuchcommand{x}",
            "",
            "   ",
            &"x".repeat(LONGEST + 1),
            // Nested deeper than the typesetter follows.
            &format!("{}x{}", "{".repeat(200), "}".repeat(200)),
            // Wider than is drawn.
            r"\rule{9000em}{1em}",
        ] {
            let failed = picture(tex, false, 32.0, Color32::WHITE);
            assert!(failed.is_err(), "{tex:.40}");
            assert!(!failed.unwrap_err().is_empty());
        }
    }
}
