//! Text colours that stay readable on the app's own palette.
//!
//! egui's weak text is the text colour at 60% alpha: on egui's dark panel that is about 2.7:1, under
//! the 4.5:1 WCAG AA asks of body text. The panel cannot know each app's palette in advance, so it
//! measures: a colour is painted over the panel's fill and, when it falls short, moved toward the
//! palette's strong text colour just enough to reach the ratio (egui's normal text is itself about
//! 4.2:1 on the warning box of its dark theme). On a palette that already passes, nothing changes.

use egui::{Color32, Rgba};

/// WCAG AA for text under 18 points.
pub const AA_TEXT: f32 = 4.5;

/// The WCAG contrast ratio between two opaque colours (1 to 21).
pub fn ratio(a: Color32, b: Color32) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    let (light, dark) = if la >= lb { (la, lb) } else { (lb, la) };
    (light + 0.05) / (dark + 0.05)
}

/// The relative luminance of an opaque colour (WCAG 2: linear sRGB, weighted).
fn luminance(color: Color32) -> f32 {
    let linear = Rgba::from(color.to_opaque());
    0.2126 * linear.r() + 0.7152 * linear.g() + 0.0722 * linear.b()
}

/// `color` as it looks painted over `background` (egui's colours are premultiplied).
pub fn over(color: Color32, background: Color32) -> Color32 {
    let keep = 1.0 - f32::from(color.a()) / 255.0;
    let mix = |front: u8, back: u8| (f32::from(front) + f32::from(back) * keep).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgb(mix(color.r(), background.r()), mix(color.g(), background.g()), mix(color.b(), background.b()))
}

/// egui's weak text, readable on `background` (the panel's or the dialog's fill).
pub fn quiet(visuals: &egui::Visuals, background: Color32) -> Color32 {
    readable(visuals.weak_text_color(), background, visuals.strong_text_color(), AA_TEXT)
}

/// The warning colour, readable on `background`: the light theme's orange is about 2.9:1 on white.
pub fn warning(visuals: &egui::Visuals, background: Color32) -> Color32 {
    readable(visuals.warn_fg_color, background, visuals.strong_text_color(), AA_TEXT)
}

/// `color` painted on `background`, moved toward `toward` (the palette's strong text) by the least
/// step that reaches `wanted`; `toward` itself when nothing short of it does.
pub fn readable(color: Color32, background: Color32, toward: Color32, wanted: f32) -> Color32 {
    let start = over(color, background);
    if ratio(start, background) >= wanted {
        return start;
    }
    let end = over(toward, background);
    for step in 1..=20 {
        let mixed = start.lerp_to_gamma(end, step as f32 / 20.0);
        if ratio(mixed, background) >= wanted {
            return mixed;
        }
    }
    end
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ratio_is_wcags() {
        assert!((ratio(Color32::BLACK, Color32::WHITE) - 21.0).abs() < 0.01);
        assert!((ratio(Color32::WHITE, Color32::WHITE) - 1.0).abs() < 0.01);
        // #767676 on white is the classic 4.54:1.
        assert!((ratio(Color32::from_gray(0x76), Color32::WHITE) - 4.54).abs() < 0.02);
    }

    #[test]
    fn a_colour_that_passes_is_left_alone_and_one_that_fails_is_lifted() {
        let background = Color32::from_gray(27);
        let text = Color32::from_gray(140);
        assert_eq!(readable(text, background, text, AA_TEXT), text);
        let weak = text.gamma_multiply(0.6);
        assert!(ratio(over(weak, background), background) < AA_TEXT, "egui's weak text is under AA on its own dark panel");
        let lifted = readable(weak, background, text, AA_TEXT);
        assert!(ratio(lifted, background) >= AA_TEXT, "{lifted:?}");
        assert_ne!(lifted, text, "lifted by the least step, still weaker than the text");
    }
}
