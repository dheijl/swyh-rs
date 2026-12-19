//! Stereo RMS level meter widget.
//!
//! A custom-drawn [`Frame`] showing the left and right channel RMS levels on a
//! dBFS scale from [`DB_FLOOR`] to 0 dBFS, with green/yellow/red zones and a
//! peak-hold marker per channel.
//!
//! The levels live in atomics so the RMS monitor thread can update them
//! without touching any widget state; the draw callback (main thread) only
//! reads them.

#![cfg(feature = "gui")]
use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering},
};

use fltk::{draw, enums::Color, frame::Frame, prelude::*};

/// lowest level shown on the meter (empty bar)
pub const DB_FLOOR: f32 = -60.0;
/// green → yellow zone boundary
const DB_YELLOW: f32 = -12.0;
/// yellow → red zone boundary
const DB_RED: f32 = -3.0;
/// peak-hold time in meter updates (10 Hz → 1.5 s)
const PEAK_HOLD_UPDATES: u8 = 15;
/// peak fall-back speed after the hold time, in dB per update (10 Hz → 20 dB/s)
const PEAK_DECAY_DB: f32 = 2.0;

const GREEN: Color = Color::from_rgb(0x20, 0xd0, 0x20);
const YELLOW: Color = Color::from_rgb(0xe8, 0xd0, 0x20);
const RED: Color = Color::from_rgb(0xf0, 0x30, 0x20);
/// share of the zone color in the unlit ("dim") part of a bar on a black
/// background, the rest is the theme background color
const DIM_WEIGHT_DARK: f32 = 0.25;
/// same on a white background: light themes need a stronger tint
const DIM_WEIGHT_LIGHT: f32 = 0.40;
/// share of black blended into the lit green and yellow on light backgrounds:
/// as-is they are about as light as e.g. the Gray theme background
const LIT_DARKEN_LIGHT: f32 = 0.15;
/// background luminance range over which the lit darkening ramps in
const LIT_DARKEN_FROM: f32 = 0.4;
const LIT_DARKEN_TO: f32 = 0.6;
/// scale ticks drawn across both bars
const TICKS_DB: [f32; 6] = [-50.0, -40.0, -30.0, -20.0, -10.0, -3.0];

/// convert a linear RMS value (full scale = 1.0) to dBFS, clamped to [`DB_FLOOR`]
#[must_use]
pub fn rms_to_dbfs(rms: f32) -> f32 {
    if rms > 0.0 {
        (20.0 * rms.log10()).clamp(DB_FLOOR, 0.0)
    } else {
        DB_FLOOR
    }
}

/// position of a dBFS value on the meter, 0.0 (floor) ..= 1.0 (0 dBFS)
#[must_use]
pub fn db_to_fraction(db: f32) -> f32 {
    ((db - DB_FLOOR) / -DB_FLOOR).clamp(0.0, 1.0)
}

/// peak-hold state for one channel, owned by the RMS monitor thread
#[derive(Debug, Clone, Copy)]
pub struct PeakHold {
    peak_db: f32,
    hold_left: u8,
}

impl Default for PeakHold {
    fn default() -> Self {
        Self {
            peak_db: DB_FLOOR,
            hold_left: 0,
        }
    }
}

impl PeakHold {
    /// feed a new level, returns the peak marker level to display
    pub fn update(&mut self, db: f32) -> f32 {
        if db >= self.peak_db {
            self.peak_db = db;
            self.hold_left = PEAK_HOLD_UPDATES;
        } else if self.hold_left > 0 {
            self.hold_left -= 1;
        } else {
            self.peak_db = (self.peak_db - PEAK_DECAY_DB).max(db);
        }
        self.peak_db
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// stereo level meter: a [`Frame`] plus the shared levels it draws
#[derive(Clone)]
pub struct LevelMeter {
    frame: Frame,
    /// f32 dBFS bit patterns: [rms L, rms R, peak L, peak R]
    levels: Arc<[AtomicU32; 4]>,
}

impl LevelMeter {
    #[must_use]
    pub fn new(w: i32, h: i32) -> Self {
        let floor = DB_FLOOR.to_bits();
        let levels = Arc::new([
            AtomicU32::new(floor),
            AtomicU32::new(floor),
            AtomicU32::new(floor),
            AtomicU32::new(floor),
        ]);
        let mut frame = Frame::new(0, 0, w, h, "");
        frame.draw({
            let levels = levels.clone();
            move |f| draw_meter(f, &levels)
        });
        Self { frame, levels }
    }

    #[must_use]
    pub fn widget(&self) -> &Frame {
        &self.frame
    }

    /// set RMS and peak levels (dBFS) and schedule a redraw
    /// callable from any thread; the caller is expected to `app::awake()`
    pub fn set_levels(&mut self, rms_db: [f32; 2], peak_db: [f32; 2]) {
        for (slot, db) in self.levels.iter().zip(rms_db.iter().chain(peak_db.iter())) {
            slot.store(db.to_bits(), Ordering::Relaxed);
        }
        self.frame.redraw();
    }

    /// clear the meter (all levels at the floor)
    pub fn reset(&mut self) {
        self.set_levels([DB_FLOOR; 2], [DB_FLOOR; 2]);
    }

    /// true if anything above the floor is currently shown
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.levels
            .iter()
            .any(|l| f32::from_bits(l.load(Ordering::Relaxed)) > DB_FLOOR)
    }
}

/// x offset (pixels from the left edge) for a dBFS value on a bar of width `w`
fn db_to_x(db: f32, w: i32) -> i32 {
    (db_to_fraction(db) * w as f32).round() as i32
}

/// fill the part of zone `[z0, z1)` (pixel offsets) that lies below `lit` in
/// the bright color, the rest in the dim color
/// `bar` is the (x, y, height) of the bar
fn draw_zone(bar: (i32, i32, i32), z0: i32, z1: i32, lit: i32, on: Color, off: Color) {
    let (x, y, h) = bar;
    let split = lit.clamp(z0, z1);
    if split > z0 {
        draw::draw_rect_fill(x + z0, y, split - z0, h, on);
    }
    if z1 > split {
        draw::draw_rect_fill(x + split, y, z1 - split, h, off);
    }
}

/// relative luminance (0.0 = black ..= 1.0 = white) of the current theme
/// background color
fn background_luminance() -> f32 {
    // `Color::to_rgb()` looks indexed colors up in FLTK's *default* colormap,
    // ignoring theme changes; `color_average` uses the live colormap, so
    // "average" with weight 1.0 to resolve the background to its actual RGB
    let (r, g, b) = Color::color_average(Color::Background, Color::Black, 1.0).to_rgb();
    (0.2126 * f32::from(r) + 0.7152 * f32::from(g) + 0.0722 * f32::from(b)) / 255.0
}

/// unlit-zone tint weight for a background luminance, interpolated between
/// [`DIM_WEIGHT_DARK`] and [`DIM_WEIGHT_LIGHT`]
fn dim_weight(luminance: f32) -> f32 {
    DIM_WEIGHT_DARK + (DIM_WEIGHT_LIGHT - DIM_WEIGHT_DARK) * luminance.clamp(0.0, 1.0)
}

/// lit-zone color weight (share of the zone color, the rest is black) for a
/// background luminance: 1.0 (unchanged) on dark backgrounds, ramping down to
/// `1.0 - LIT_DARKEN_LIGHT` on light ones
fn lit_weight(luminance: f32) -> f32 {
    let t = ((luminance - LIT_DARKEN_FROM) / (LIT_DARKEN_TO - LIT_DARKEN_FROM)).clamp(0.0, 1.0);
    1.0 - LIT_DARKEN_LIGHT * t
}

fn draw_meter(f: &mut Frame, levels: &[AtomicU32; 4]) {
    let (x, y, w, h) = (f.x(), f.y(), f.w(), f.h());
    // follow the current theme: background is FLTK's (theme-set) background
    // color, unlit zones are the zone colors blended into it
    let bg = Color::Background;
    draw::draw_rect_fill(x, y, w, h, bg);
    let luminance = background_luminance();
    let weight = dim_weight(luminance);
    let dim = |c: Color| Color::color_average(c, bg, weight);
    // green and yellow need some darkening to stand out on light backgrounds,
    // red is dark enough; unlit zones keep using the undarkened colors
    let lit_w = lit_weight(luminance);
    let green = Color::color_average(GREEN, Color::Black, lit_w);
    let yellow = Color::color_average(YELLOW, Color::Black, lit_w);
    let level = |i: usize| f32::from_bits(levels[i].load(Ordering::Relaxed));

    // 1 px border, 1 px gap between the two bars
    let bx = x + 1;
    let bw = w - 2;
    let bar_h = (h - 3) / 2;
    if bw <= 0 || bar_h <= 0 {
        return;
    }
    let z_yellow = db_to_x(DB_YELLOW, bw);
    let z_red = db_to_x(DB_RED, bw);

    for ch in 0..2 {
        let by = y + 1 + ch as i32 * (bar_h + 1);
        let lit = db_to_x(level(ch), bw);
        let bar = (bx, by, bar_h);
        draw_zone(bar, 0, z_yellow, lit, green, dim(GREEN));
        draw_zone(bar, z_yellow, z_red, lit, yellow, dim(YELLOW));
        draw_zone(bar, z_red, bw, lit, RED, dim(RED));

        // peak-hold marker, 2 px wide, in the color of its zone
        let peak = level(ch + 2);
        if peak > DB_FLOOR {
            let px = db_to_x(peak, bw).clamp(2, bw) - 2;
            let color = if peak >= DB_RED {
                RED
            } else if peak >= DB_YELLOW {
                yellow
            } else {
                green
            };
            draw::draw_rect_fill(bx + px, by, 2, bar_h, color);
        }
    }

    // scale ticks
    for db in TICKS_DB {
        draw::draw_rect_fill(bx + db_to_x(db, bw), y + 1, 1, h - 2, bg.darker());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dbfs_conversion() {
        assert_eq!(rms_to_dbfs(1.0), 0.0);
        assert!((rms_to_dbfs(0.1) + 20.0).abs() < 1e-4);
        assert!((rms_to_dbfs(std::f32::consts::FRAC_1_SQRT_2) + 3.0103).abs() < 1e-3);
        assert_eq!(rms_to_dbfs(0.0), DB_FLOOR);
        assert_eq!(rms_to_dbfs(1e-9), DB_FLOOR);
        assert_eq!(rms_to_dbfs(2.0), 0.0);
        assert_eq!(rms_to_dbfs(f32::NAN), DB_FLOOR);
    }

    #[test]
    fn fraction_mapping() {
        assert_eq!(db_to_fraction(DB_FLOOR), 0.0);
        assert_eq!(db_to_fraction(-100.0), 0.0);
        assert_eq!(db_to_fraction(0.0), 1.0);
        assert!((db_to_fraction(-20.0) - 2.0 / 3.0).abs() < 1e-6);
        assert_eq!(db_to_x(-30.0, 300), 150);
    }

    #[test]
    fn dim_weight_interpolation() {
        assert_eq!(dim_weight(0.0), DIM_WEIGHT_DARK);
        assert_eq!(dim_weight(1.0), DIM_WEIGHT_LIGHT);
        assert_eq!(dim_weight(2.0), DIM_WEIGHT_LIGHT);
        let mid = dim_weight(0.5);
        assert!(mid > DIM_WEIGHT_DARK && mid < DIM_WEIGHT_LIGHT);
    }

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
    fn peak_hold_then_decay() {
        let mut p = PeakHold::default();
        assert_eq!(p.update(-10.0), -10.0);
        // held for PEAK_HOLD_UPDATES updates
        for _ in 0..PEAK_HOLD_UPDATES {
            assert_eq!(p.update(-40.0), -10.0);
        }
        // then decays, but never below the current level
        assert_eq!(p.update(-40.0), -10.0 - PEAK_DECAY_DB);
        for _ in 0..100 {
            p.update(-40.0);
        }
        assert_eq!(p.update(-40.0), -40.0);
        // a new higher level restarts the hold
        assert_eq!(p.update(-5.0), -5.0);
        p.reset();
        assert_eq!(p.update(DB_FLOOR), DB_FLOOR);
    }
}
