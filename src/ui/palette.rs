//! Theme-aware accent colors shared by the GUI widgets.
//!
//! The level meter's green/yellow/red zones and the renderer controls (play
//! button light, volume slider) use the same accent colors, darkened a bit on
//! light theme backgrounds so they keep enough contrast. The caption frames
//! get a face that keeps contrast with the theme's foreground (label) color.

#![cfg(feature = "gui")]
use fltk::enums::Color;

pub const GREEN: Color = Color::from_rgb(0x20, 0xd0, 0x20);
pub const YELLOW: Color = Color::from_rgb(0xe8, 0xd0, 0x20);
pub const RED: Color = Color::from_rgb(0xf0, 0x30, 0x20);
/// share of black blended into the lit green and yellow on light backgrounds:
/// as-is they are about as light as e.g. the Gray theme background
const LIT_DARKEN_LIGHT: f32 = 0.15;
/// background luminance range over which the lit darkening ramps in
const LIT_DARKEN_FROM: f32 = 0.4;
const LIT_DARKEN_TO: f32 = 0.6;
/// share of white blended into a raised widget face on dark backgrounds, so
/// its thin frame shading stays visible
const FACE_LIFT_DARK: f32 = 0.12;

/// the caption frames' mint face, as used on light themes
const CAPTION_MINT: Color = Color::from_rgb(0xe6, 0xff, 0xf0);
/// share of accent green blended into the background for the caption face on
/// dark themes
const CAPTION_TINT_DARK: f32 = 0.18;

/// relative luminance (0.0 = black ..= 1.0 = white) of the current theme
/// background color
#[must_use]
pub fn background_luminance() -> f32 {
    // `Color::to_rgb()` looks indexed colors up in FLTK's *default* colormap,
    // ignoring theme changes; `color_average` uses the live colormap, so
    // "average" with weight 1.0 to resolve the background to its actual RGB
    let (r, g, b) = Color::color_average(Color::Background, Color::Black, 1.0).to_rgb();
    (0.2126 * f32::from(r) + 0.7152 * f32::from(g) + 0.0722 * f32::from(b)) / 255.0
}

/// lit color weight (share of the accent color, the rest is black) for a
/// background luminance: 1.0 (unchanged) on dark backgrounds, ramping down to
/// `1.0 - LIT_DARKEN_LIGHT` on light ones
#[must_use]
pub fn lit_weight(luminance: f32) -> f32 {
    1.0 - LIT_DARKEN_LIGHT * lightness_ramp(luminance)
}

/// 0.0 on dark backgrounds ..= 1.0 on light ones, ramping over the
/// [`LIT_DARKEN_FROM`]..[`LIT_DARKEN_TO`] luminance range
fn lightness_ramp(luminance: f32) -> f32 {
    ((luminance - LIT_DARKEN_FROM) / (LIT_DARKEN_TO - LIT_DARKEN_FROM)).clamp(0.0, 1.0)
}

/// raised-face weight (share of the background color, the rest is white) for
/// a background luminance: `1.0 - FACE_LIFT_DARK` on dark backgrounds, ramping
/// up to 1.0 (unchanged) on light ones
#[must_use]
pub fn face_weight(luminance: f32) -> f32 {
    1.0 - FACE_LIFT_DARK * (1.0 - lightness_ramp(luminance))
}

/// face color for raised widgets (buttons) for the current theme: the theme
/// background, lifted a bit on dark themes
#[must_use]
pub fn raised_face() -> Color {
    Color::color_average(
        Color::Background,
        Color::White,
        face_weight(background_luminance()),
    )
}

/// caption (title) frame face for the current theme: the pale mint on light
/// themes, a subtle green tint of the background on dark ones, so the theme's
/// foreground label color keeps its contrast
#[must_use]
pub fn caption_face() -> Color {
    caption_face_for(background_luminance())
}

/// caption frame face for the given background luminance
fn caption_face_for(luminance: f32) -> Color {
    let dark_face = Color::color_average(GREEN, Color::Background, CAPTION_TINT_DARK);
    Color::color_average(CAPTION_MINT, dark_face, lightness_ramp(luminance))
}

/// `color` darkened as needed for the given background luminance
#[must_use]
pub fn lit(color: Color, luminance: f32) -> Color {
    Color::color_average(color, Color::Black, lit_weight(luminance))
}

/// the accent green for the current theme
#[must_use]
pub fn accent_green() -> Color {
    lit(GREEN, background_luminance())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lit_weight_ramp() {
        // dark themes (Black, Dark, Shake: luminance <= ~0.38) are unchanged
        assert_eq!(lit_weight(0.0), 1.0);
        assert_eq!(lit_weight(96.0 / 255.0), 1.0);
        assert_eq!(lit_weight(LIT_DARKEN_FROM), 1.0);
        // light themes (Gray: ~0.75, Tan: ~0.83) get the full darkening
        assert_eq!(lit_weight(LIT_DARKEN_TO), 1.0 - LIT_DARKEN_LIGHT);
        assert_eq!(lit_weight(192.0 / 255.0), 1.0 - LIT_DARKEN_LIGHT);
        assert_eq!(lit_weight(1.0), 1.0 - LIT_DARKEN_LIGHT);
        let mid = lit_weight(0.5);
        assert!(mid < 1.0 && mid > 1.0 - LIT_DARKEN_LIGHT);
    }

    #[test]
    fn face_weight_ramp() {
        // dark themes get the full lift, light themes are unchanged
        assert_eq!(face_weight(0.0), 1.0 - FACE_LIFT_DARK);
        assert_eq!(face_weight(LIT_DARKEN_FROM), 1.0 - FACE_LIFT_DARK);
        assert_eq!(face_weight(LIT_DARKEN_TO), 1.0);
        assert_eq!(face_weight(1.0), 1.0);
        let mid = face_weight(0.5);
        assert!(mid > 1.0 - FACE_LIFT_DARK && mid < 1.0);
    }

    #[test]
    fn caption_face_light_themes_keep_mint() {
        let mint = CAPTION_MINT.to_rgb();
        assert_eq!(caption_face_for(LIT_DARKEN_TO).to_rgb(), mint);
        assert_eq!(caption_face_for(1.0).to_rgb(), mint);
        // dark themes get a darker face than the mint
        let (r, g, b) = caption_face_for(0.0).to_rgb();
        assert!(r < mint.0 && g < mint.1 && b < mint.2);
    }
}
