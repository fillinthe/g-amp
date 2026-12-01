//! The beat visualization: a small panel docked under the main window with
//! two level meters, left and right, that light up from the middle out with
//! the music. It is coloured from the skin (the main window's face, the
//! visualizer's colours, the text font), so it suits any skin.
//!
//! Click it to turn it off and on. Hold Ctrl+Alt+Shift and click the dot in
//! the middle for two llamas who nod along instead.

use gamp_skin::Skin;

use crate::frame::{Frame, argb};
use crate::library_window::mix;
use crate::llama::{self, Ink};

pub const WIDTH: u32 = 275;
pub const HEIGHT: u32 = 62;
/// Each meter has this many frames: 0 (quiet) to 14 (loud).
pub const FRAMES: u8 = 15;
/// The meters fall back one frame every this many milliseconds.
pub const STEP_MS: u64 = 10;

/// The display inside the frame: x, y, width, height.
pub const DISPLAY: (i32, i32, i32, i32) = (11, 7, 253, 49);
/// The dot between the meters.
pub const DOT: (i32, i32) = (DISPLAY.0 + DISPLAY.2 / 2, DISPLAY.1 + DISPLAY.3 / 2);

/// Segments in each meter (frame `n` lights `n` of them).
const SEGMENTS: i32 = FRAMES as i32 - 1;
const SEG_W: i32 = 6;
const SEG_STEP: i32 = 8;
/// From the dot to the first segment.
const SEG_GAP: i32 = 14;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hot {
    /// The frame around the display: drags the window.
    TitleBar,
    Display,
    Dot,
}

#[derive(Clone, Debug, Default)]
pub struct View {
    pub focused: bool,
    /// Turned off by a click: nothing moves.
    pub off: bool,
    /// Llamas instead of meters.
    pub llama: bool,
    /// The frames shown, 0..=14.
    pub left: u8,
    pub right: u8,
    pub pressed: Option<Hot>,
}

/// The frame for a level (0..=255).
pub fn frame_for(level: u8) -> u8 {
    (level / 16).min(FRAMES - 1)
}

impl View {
    /// `steps` ticks of STEP_MS have passed and `vu` is the loudest each
    /// side was meanwhile: a meter jumps up to a louder level at once and
    /// falls back one frame a tick. Whether anything changed.
    pub fn step(&mut self, vu: (u8, u8), steps: u32) -> bool {
        let before = (self.left, self.right);
        let (l, r) = if self.off { (0, 0) } else { (frame_for(vu.0), frame_for(vu.1)) };
        let fall = |shown: u8, now: u8| now.max(shown.saturating_sub(steps.min(255) as u8));
        self.left = fall(self.left, l);
        self.right = fall(self.right, r);
        (self.left, self.right) != before
    }

    /// A click let go on `h`. The dot with Ctrl+Alt+Shift swaps meters and
    /// llamas; any other click on the display turns it off or on.
    pub fn click(&mut self, h: Hot, ctrl: bool, alt: bool, shift: bool) {
        match h {
            Hot::Dot if ctrl && alt && shift => {
                self.llama = !self.llama;
                self.off = false;
            }
            Hot::Dot | Hot::Display => {
                self.off = !self.off;
                if self.off {
                    (self.left, self.right) = (0, 0);
                }
            }
            Hot::TitleBar => {}
        }
    }
}

fn inside((x, y, w, h): (i32, i32, i32, i32), px: i32, py: i32) -> bool {
    px >= x && py >= y && px < x + w && py < y + h
}

/// What's under `(x, y)`.
pub fn hit(x: i32, y: i32) -> Option<Hot> {
    if !inside((0, 0, WIDTH as i32, HEIGHT as i32), x, y) {
        None
    } else if (x - DOT.0).abs() <= 3 && (y - DOT.1).abs() <= 3 {
        Some(Hot::Dot)
    } else if inside(DISPLAY, x, y) {
        Some(Hot::Display)
    } else {
        Some(Hot::TitleBar)
    }
}

fn rgb(p: image::Rgba<u8>) -> [u8; 3] {
    [p.0[0], p.0[1], p.0[2]]
}

fn luma(c: [u8; 3]) -> i32 {
    (c[0] as i32 * 3 + c[1] as i32 * 6 + c[2] as i32) / 10
}

/// The frame: the main window's face, its edges and its shading top to
/// bottom, squeezed to this height.
fn face(frame: &mut Frame, skin: &Skin) -> [u8; 3] {
    let (w, h) = (WIDTH as i32, HEIGHT as i32);
    let fallback = [42, 41, 64];
    let Some((img, r)) = skin.sprite("MAIN_WINDOW_BACKGROUND") else {
        frame.fill(0, 0, w, h, argb(fallback));
        return fallback;
    };
    let (sw, sh) = (r.width as i32, r.height as i32);
    for y in 0..h {
        // The top and bottom few rows as they are, the middle stretched.
        let sy = if y < 3 {
            y
        } else if y >= h - 3 {
            sh - (h - y)
        } else {
            3 + (y - 3) * (sh - 6) / (h - 6)
        };
        for x in 0..w {
            let sx = if x < 4 { x } else if x >= w - 4 { sw - (w - x) } else { 6 };
            let p = img.get_pixel(r.x + sx.clamp(0, sw - 1) as u32, r.y + sy.clamp(0, sh - 1) as u32);
            frame.put(x, y, argb(rgb(*p)));
        }
    }
    rgb(*img.get_pixel(r.x + 6, r.y + (sh / 2) as u32))
}

/// The colour (out of the skin's 24 visualizer colours) at `i`.
fn vis(skin: &Skin, i: usize) -> [u8; 3] {
    skin.viscolors.get(i).copied().unwrap_or([0, 255, 0])
}

pub fn draw(frame: &mut Frame, skin: &Skin, v: &View) {
    frame.resize(WIDTH, HEIGHT);
    let body = face(frame, skin);
    let (dx, dy, dw, dh) = DISPLAY;
    // The display, set into the face.
    let shadow = mix(body, [0, 0, 0], 0.55);
    let light = mix(body, [255, 255, 255], 0.22);
    frame.fill(dx - 1, dy - 1, dw + 2, 1, argb(shadow));
    frame.fill(dx - 1, dy - 1, 1, dh + 2, argb(shadow));
    frame.fill(dx - 1, dy + dh, dw + 2, 1, argb(light));
    frame.fill(dx + dw, dy - 1, 1, dh + 2, argb(light));
    let bg = vis(skin, 0);
    frame.fill(dx, dy, dw, dh, argb(bg));

    let dim = vis(skin, 1);
    if !v.off {
        if v.llama {
            llamas(frame, skin, v, bg);
        } else {
            meters(frame, skin, v, dim);
        }
    }
    // The dot, lit while it's on (and pressed in when held).
    let dot = if v.pressed == Some(Hot::Dot) || v.off { dim } else { vis(skin, 23) };
    let (cx, cy) = DOT;
    frame.fill(cx - 1, cy, 3, 1, argb(dot));
    frame.fill(cx, cy - 1, 1, 3, argb(dot));
}

/// Two meters of stacked segments, short by the dot and taller outward,
/// lit from the middle out in the analyzer's colours (low to high).
fn meters(frame: &mut Frame, skin: &Skin, v: &View, dim: [u8; 3]) {
    let (cx, cy) = DOT;
    for (side, lit) in [(-1, v.left), (1, v.right)] {
        for i in 0..SEGMENTS {
            let x = if side < 0 { cx - SEG_GAP - i * SEG_STEP - SEG_W + 1 } else { cx + SEG_GAP + i * SEG_STEP };
            // Cells of 2 pixels and a gap, 2 of them by the dot up to 15.
            let cells = 2 + i;
            let h = cells * 3 - 1;
            let top = cy - h / 2;
            let c = if i < lit as i32 { vis(skin, 17 - (i * 15 / (SEGMENTS - 1)) as usize) } else { dim };
            for k in 0..cells {
                frame.fill(x, top + k * 3, SEG_W, 2, argb(c));
            }
        }
    }
    // The skin's own letters for the two sides.
    frame.text(skin, "L", cx - 9, cy - 8, 5, 0);
    frame.text(skin, "R", cx + 5, cy - 8, 5, 0);
}

/// Two llamas facing each other over the dot, each nodding to its side.
fn llamas(frame: &mut Frame, skin: &Skin, v: &View, bg: [u8; 3]) {
    // One colour from the skin, bright enough to see on the display.
    let tint = [vis(skin, 18), skin.playlist.normal, vis(skin, 23)].into_iter().find(|c| (luma(*c) - luma(bg)).abs() >= 70).unwrap_or([255, 255, 255]);
    let ink = |i: Ink| match i {
        Ink::None => None,
        Ink::Dark => Some(argb(mix(tint, bg, 0.6))),
        Ink::Mid => Some(argb(mix(tint, bg, 0.28))),
        Ink::Light => Some(argb(tint)),
    };
    let (cx, _) = DOT;
    let (_, dy, _, dh) = DISPLAY;
    let y0 = dy + dh - llama::H as i32;
    // The ground they stand on.
    frame.fill(cx - 70, dy + dh - 2, 141, 1, argb(vis(skin, 1)));
    for (flip, level, x0) in [(false, v.left, cx - 7 - llama::W as i32), (true, v.right, cx + 8)] {
        let px = llama::frame(level as usize);
        for y in 0..llama::H {
            for x in 0..llama::W {
                let sx = if flip { llama::W - 1 - x } else { x };
                if let Some(c) = ink(px[y * llama::W + sx]) {
                    frame.put(x0 + x as i32, y0 + y as i32, c);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lit(f: &Frame, x0: i32, x1: i32, skin: &Skin) -> usize {
        let (_, dy, _, dh) = DISPLAY;
        let bg = argb(vis(skin, 0));
        let dim = argb(vis(skin, 1));
        (dy..dy + dh).flat_map(|y| (x0..x1).map(move |x| (x, y))).filter(|(x, y)| ![bg, dim].contains(&f.pixels[(*y as u32 * f.width + *x as u32) as usize])).count()
    }

    #[test]
    fn levels_pick_frames_and_fall_one_frame_a_tick() {
        assert_eq!((frame_for(0), frame_for(15), frame_for(16), frame_for(120), frame_for(240), frame_for(255)), (0, 0, 1, 7, 14, 14));
        let mut v = View::default();
        assert!(v.step((255, 120), 1));
        assert_eq!((v.left, v.right), (14, 7));
        // Quieter: down one frame a tick, never below what's playing now.
        assert!(v.step((0, 100), 1));
        assert_eq!((v.left, v.right), (13, 6));
        v.step((0, 0), 3);
        assert_eq!((v.left, v.right), (10, 3));
        v.step((0, 0), 1000);
        assert_eq!((v.left, v.right), (0, 0));
        assert!(!v.step((0, 0), 1), "nothing changed");
        // Off: it stays down whatever plays.
        v.off = true;
        assert!(!v.step((255, 255), 1));
    }

    #[test]
    fn the_dot_and_the_display_are_hit() {
        assert_eq!(hit(DOT.0, DOT.1), Some(Hot::Dot));
        assert_eq!(hit(DOT.0 + 3, DOT.1 - 3), Some(Hot::Dot));
        assert_eq!(hit(DOT.0 + 4, DOT.1), Some(Hot::Display));
        assert_eq!(hit(40, 30), Some(Hot::Display));
        assert_eq!(hit(3, 30), Some(Hot::TitleBar));
        assert_eq!(hit(140, 2), Some(Hot::TitleBar));
        assert_eq!(hit(140, HEIGHT as i32 - 2), Some(Hot::TitleBar));
        assert_eq!(hit(-1, 10), None);
        assert_eq!(hit(WIDTH as i32, 10), None);
    }

    #[test]
    fn only_ctrl_alt_shift_on_the_dot_brings_the_llamas() {
        let mut v = View::default();
        for (c, a, s) in [(true, true, false), (true, false, true), (false, true, true), (false, false, false)] {
            v.click(Hot::Dot, c, a, s);
            assert!(!v.llama, "{c} {a} {s}");
            // (Those clicks turned it off and on.)
        }
        assert!(!v.off);
        v.click(Hot::Display, true, true, true);
        assert!(!v.llama && v.off, "not on the dot: just off");
        v.click(Hot::Dot, true, true, true);
        assert!(v.llama && !v.off, "llamas, and on");
        v.click(Hot::Dot, true, true, true);
        assert!(!v.llama, "and back to the meters");
        v.click(Hot::TitleBar, true, true, true);
        assert!(!v.llama && !v.off);
    }

    #[test]
    fn louder_lights_more() {
        let skin = Skin::default_skin();
        for llama in [false, true] {
            let mut f = Frame::new(1, 1);
            let mut counts = Vec::new();
            for level in [0u8, 7, 14] {
                draw(&mut f, &skin, &View { llama, left: level, right: level, ..Default::default() });
                assert_eq!((f.width, f.height), (WIDTH, HEIGHT));
                counts.push((lit(&f, DISPLAY.0, DOT.0 - 2, &skin), lit(&f, DOT.0 + 3, DISPLAY.0 + DISPLAY.2, &skin)));
            }
            if llama {
                // Llamas are there at any level, and mirror each other.
                assert!(counts.iter().all(|(l, r)| *l > 300 && l == r), "{counts:?}");
                assert_ne!(counts[0], counts[2]);
            } else {
                // Only the letters when quiet, then more and more segments.
                assert!(counts[0].0 < 40 && counts[0].0 < counts[1].0 && counts[1].0 < counts[2].0, "{counts:?}");
                // The two sides alike (but for the letters L and R).
                assert!(counts.iter().all(|(l, r)| l.abs_diff(*r) < 20), "{counts:?}");
            }
            // Off: an empty display.
            draw(&mut f, &skin, &View { llama, off: true, left: 14, right: 14, ..Default::default() });
            assert_eq!(lit(&f, DISPLAY.0, DOT.0 - 2, &skin), 0);
        }
        // One side at a time.
        let mut f = Frame::new(1, 1);
        draw(&mut f, &skin, &View { left: 14, ..Default::default() });
        assert!(lit(&f, DISPLAY.0, DOT.0 - 2, &skin) > lit(&f, DOT.0 + 3, DISPLAY.0 + DISPLAY.2, &skin) + 200);
    }

    #[test]
    fn draws() {
        let skin = Skin::default_skin();
        let mut f = Frame::new(1, 1);
        for llama in [false, true] {
            for level in [0u8, 120, 255] {
                let n = frame_for(level);
                draw(&mut f, &skin, &View { llama, left: n, right: n, ..Default::default() });
                if let Ok(dir) = std::env::var("GAMP_SNAPSHOTS") {
                    f.to_image().save(format!("{dir}/beat-{}-{level}.png", if llama { "llamas" } else { "bars" })).unwrap();
                }
            }
        }
    }
}
