//! The beat panel's llama, drawn from code: round shapes for the woolly
//! body, legs, tail and long neck, rasterised to pixels, and a head drawn by
//! hand pixel by pixel in three poses. 15 frames, from resting (0) to
//! standing tall with the head thrown back, singing (14). It faces right;
//! the panel mirrors it for the other one.
//!
//! The art is original to Gamp and shares the repository's MIT license.

use std::sync::OnceLock;

pub const W: usize = 48;
pub const H: usize = 48;
pub const FRAMES: usize = 15;

/// What a pixel is painted with; the panel tints these with the skin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ink {
    None,
    /// The far legs and ear, hooves, the nose, the belly's shade.
    Dark,
    /// The body.
    Mid,
    /// Where light falls on the wool.
    Light,
}

type P = (f32, f32);

#[derive(Clone, Copy)]
enum Shape {
    Disc(P, f32),
    Ellipse(P, f32, f32),
    /// A line from one point to another, `r` thick on each side.
    Capsule(P, P, f32),
}

impl Shape {
    fn inside(self, (x, y): P) -> bool {
        match self {
            Shape::Disc((cx, cy), r) => (x - cx).powi(2) + (y - cy).powi(2) <= r * r,
            Shape::Ellipse((cx, cy), rx, ry) => ((x - cx) / rx).powi(2) + ((y - cy) / ry).powi(2) <= 1.0,
            Shape::Capsule((ax, ay), (bx, by), r) => {
                let (dx, dy) = (bx - ax, by - ay);
                let len = dx * dx + dy * dy;
                let t = if len > 0.0 { (((x - ax) * dx + (y - ay) * dy) / len).clamp(0.0, 1.0) } else { 0.0 };
                let (px, py) = (ax + dx * t, ay + dy * t);
                (x - px).powi(2) + (y - py).powi(2) <= r * r
            }
        }
    }
}

/// `p` turned about `o` by `a` radians; positive turns the top toward the
/// tail (a llama facing right looks up and back).
fn turn(p: P, o: P, a: f32) -> P {
    let (x, y) = (p.0 - o.0, p.1 - o.1);
    let (s, c) = a.sin_cos();
    (o.0 + x * c + y * s, o.1 - x * s + y * c)
}

/// What a shape paints: an ink, or a hole (the eye, the open mouth).
#[derive(Clone, Copy, PartialEq)]
enum Paint {
    Ink(Ink),
    Hole,
}

/// The shapes of frame `n`, back to front.
fn shapes(n: usize) -> (Vec<(Shape, Paint)>, Head) {
    use Paint::Ink as I;
    let t = n.min(FRAMES - 1) as f32 / (FRAMES - 1) as f32;
    // Standing taller and throwing the head back as the music gets louder.
    let lift = 2.5 * t;
    let neck_a = t * 40f32.to_radians();
    let ground = 45.6;
    let body_y = 31.0 - lift;
    let mut s = Vec::new();
    let leg = |x: f32, lean: f32, ink| {
        [
            (Shape::Capsule((x, body_y + 2.0), (x + lean * 0.5, body_y + 8.0), 1.25), I(ink)),
            (Shape::Capsule((x + lean * 0.5, body_y + 8.0), (x + lean, ground - 0.6), 0.95), I(ink)),
            (Shape::Capsule((x + lean - 0.2, ground), (x + lean + 0.9, ground), 0.85), I(Ink::Dark)),
        ]
    };
    // The far legs, behind.
    s.extend(leg(14.0, 0.8, Ink::Dark));
    s.extend(leg(24.5, 0.6, Ink::Dark));
    // The tail, a puff held up.
    s.push((Shape::Disc((6.8, body_y - 4.0), 2.3), I(Ink::Mid)));
    s.push((Shape::Disc((5.6, body_y - 2.2), 1.6), I(Ink::Mid)));
    // The woolly body: an oval with curls along its back and belly.
    s.push((Shape::Ellipse((18.0, body_y), 11.0, 5.6), I(Ink::Mid)));
    // (x, y, size): uneven, like real wool.
    for (x, y, r) in [(8.4, -3.6, 2.3), (12.0, -4.9, 2.6), (16.4, -4.4, 2.4), (20.6, -5.0, 2.7), (24.6, -4.3, 2.3)] {
        s.push((Shape::Disc((x, body_y + y), r), I(Ink::Mid)));
    }
    for (x, y, r) in [(9.8, 4.0, 2.1), (13.8, 4.8, 2.2), (18.2, 4.5, 2.4), (22.4, 4.9, 2.1)] {
        s.push((Shape::Disc((x, body_y + y), r), I(Ink::Mid)));
    }
    // The chest.
    s.push((Shape::Disc((26.0, body_y - 0.6), 4.4), I(Ink::Mid)));
    // The near legs.
    s.extend(leg(10.5, -0.4, Ink::Mid));
    s.extend(leg(27.5, 0.3, Ink::Mid));
    // The long neck, from the shoulders.
    let base = (27.0, body_y - 3.0);
    let top = turn((29.5, body_y - 14.5), base, neck_a);
    s.push((Shape::Capsule(base, top, 2.5), I(Ink::Mid)));
    // Shaggy wool down the front of the neck.
    for k in 1..4 {
        let f = k as f32 / 4.0;
        let p = (base.0 + (top.0 - base.0) * f, base.1 + (top.1 - base.1) * f);
        s.push((Shape::Disc(turn((p.0 + 1.9, p.1), p, neck_a), 1.4), I(Ink::Mid)));
    }
    (s, Head { at: top, pose: n.min(FRAMES - 1) / 5 })
}

/// The head is drawn by hand, pixel by pixel, facing right, in three
/// poses: level, looking up, and thrown back singing. `d` is dark, `m`
/// wool, `L` light, `o` the eye and the open mouth (holes); `+` is where
/// the neck joins (wool too).
const HEADS: [&[&str]; 3] = [
    &[
        "..dd..mL......",
        "..dd..mm......",
        "..dd..mm......",
        "...d..mm......",
        "...dmmmm......",
        "..LmmmmmLL....",
        ".LmmmmmmmmLLL.",
        ".mmmmmommmmmmL",
        ".mmmmmmmmmmmmd",
        ".mmmmmmmmmmmmm",
        ".mmmmmmmddddm.",
        ".mmmmmmmmmm...",
        ".mmmmmmm......",
        ".mmm+mmm......",
    ],
    &[
        "....mL...........",
        "..ddmm...........",
        "..dd.mm..........",
        "..dd.mm..........",
        "...ddmmmLLLLLL...",
        "...dmmmmmmmmmmd..",
        "...mmmmommmmmmmm.",
        "...Lmmmmmmmmmmm..",
        "...mmmmmmmmmdd...",
        "...mmmmmmmmdm....",
        "....mmmmmmmm.....",
        "....mmmmmmmm.....",
        "....mmmmmmmm.....",
        ".....mmm+m.......",
    ],
    &[
        "..mm..........L...",
        "..mmm.......LLLd..",
        "...mmm...LLLmmmmm.",
        "dd..mmmmmmmmmmmm..",
        "ddd.mmmmmmmmmmmd..",
        ".dddmmmmommmmod...",
        "...ddmmmmmmmmom...",
        ".....Lmmmmmmmmm...",
        ".....Lmmmmmmmmm...",
        "......mmmmmmmmm...",
        ".......mmmmmmm....",
        "........mmmm+.....",
    ],
];

struct Head {
    /// Where the neck ends.
    at: P,
    pose: usize,
}

impl Head {
    /// What the head paints at `p`, if anything.
    fn paint(&self, p: P) -> Option<Paint> {
        let rows = HEADS[self.pose];
        let (jx, jy) = rows.iter().enumerate().find_map(|(y, r)| r.find('+').map(|x| (x, y)))?;
        // Whole pixels, so the drawing stays crisp: the `+` on the pixel
        // the neck ends in.
        let (x, y) = ((p.0 - self.at.0.floor() + jx as f32).floor(), (p.1 - self.at.1.floor() + jy as f32).floor());
        if x < 0.0 || y < 0.0 {
            return None;
        }
        match rows.get(y as usize)?.as_bytes().get(x as usize)? {
            b'd' => Some(Paint::Ink(Ink::Dark)),
            b'm' | b'+' => Some(Paint::Ink(Ink::Mid)),
            b'L' => Some(Paint::Ink(Ink::Light)),
            b'o' => Some(Paint::Hole),
            _ => None,
        }
    }
}

/// Rasterises frame `n`: each pixel takes what covers most of it (4×4
/// samples); the wool on top catches the light and the belly is in shade.
fn render(n: usize) -> Vec<Ink> {
    let (shapes, head) = shapes(n);
    let mut px = vec![Ink::None; W * H];
    // Pixels of the hand-drawn head keep their own light and shade.
    let mut drawn = vec![false; W * H];
    for y in 0..H {
        for x in 0..W {
            // None, Dark, Mid, Light, hole.
            let mut count = [0u8; 5];
            let mut from_head = 0;
            for sy in 0..4 {
                for sx in 0..4 {
                    let p = (x as f32 + (sx as f32 + 0.5) / 4.0, y as f32 + (sy as f32 + 0.5) / 4.0);
                    let mut paint = head.paint(p);
                    if paint.is_some() {
                        from_head += 1;
                    } else {
                        paint = shapes.iter().rev().find(|(s, _)| s.inside(p)).map(|(_, i)| *i);
                    }
                    count[match paint {
                        None => 0,
                        Some(Paint::Ink(i)) => i as usize,
                        Some(Paint::Hole) => 4,
                    }] += 1;
                }
            }
            // A hole shows even when small: it's an eye.
            if count[0] < 8 && count[4] < 4 {
                let best = (1..4).max_by_key(|i| (count[*i], *i)).unwrap();
                px[y * W + x] = [Ink::None, Ink::Dark, Ink::Mid, Ink::Light][best];
                drawn[y * W + x] = from_head >= 8;
            }
        }
    }
    let at = |x: i32, y: i32| if x < 0 || y < 0 || x >= W as i32 || y >= H as i32 { Ink::None } else { px[y as usize * W + x as usize] };
    let out: Vec<Ink> = (0..W * H)
        .map(|i| {
            let (x, y) = ((i % W) as i32, (i / W) as i32);
            match px[i] {
                me if drawn[i] => me,
                Ink::Mid if at(x, y - 1) == Ink::None => Ink::Light,
                Ink::Mid if at(x, y + 1) == Ink::None && at(x, y + 2) == Ink::None && y < H as i32 - 4 => Ink::Dark,
                me => me,
            }
        })
        .collect();
    out
}

/// Frame `n` (0..=14), `W`×`H` pixels, row by row.
pub fn frame(n: usize) -> &'static [Ink] {
    static FRAMES_: OnceLock<Vec<Vec<Ink>>> = OnceLock::new();
    &FRAMES_.get_or_init(|| (0..FRAMES).map(render).collect())[n.min(FRAMES - 1)]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn top(n: usize) -> usize {
        frame(n).iter().position(|i| *i != Ink::None).unwrap() / W
    }

    #[test]
    fn every_frame_is_a_llama_that_fits() {
        for n in 0..FRAMES {
            let f = frame(n);
            let inked = f.iter().filter(|i| **i != Ink::None).count();
            assert!((350..900).contains(&inked), "frame {n}: {inked} pixels");
            // Nothing cut at the edges, feet on the ground.
            assert!((0..H).all(|y| f[y * W] == Ink::None && f[y * W + W - 1] == Ink::None), "frame {n}");
            assert!(f[..W].iter().all(|i| *i == Ink::None), "frame {n}");
            assert!(f[(H - 3) * W..(H - 2) * W].iter().any(|i| *i != Ink::None), "frame {n} stands on the ground");
            // It has an eye.
            assert!(f.iter().any(|i| *i == Ink::Light) && f.iter().any(|i| *i == Ink::Dark));
        }
    }

    #[test]
    fn the_head_goes_back_as_it_gets_louder() {
        // Where the snout is: the rightmost inked column in the top third.
        let snout = |n: usize| (0..H / 3).flat_map(|y| (0..W).map(move |x| (x, y))).filter(|(x, y)| frame(n)[y * W + x] != Ink::None).map(|(x, _)| x).max().unwrap_or(0);
        assert!(snout(14) < snout(0), "thrown back: {} vs {}", snout(14), snout(0));
        assert_ne!(frame(0), frame(7));
        assert_ne!(frame(7), frame(14));
        assert!(top(0) <= 6, "{}", top(0));
    }

    #[test]
    fn strip() {
        // All the frames side by side, for looking at.
        if let Ok(dir) = std::env::var("GAMP_SNAPSHOTS") {
            let img = image::RgbaImage::from_fn((W * FRAMES) as u32, H as u32, |x, y| {
                let v = match frame(x as usize / W)[y as usize * W + x as usize % W] {
                    Ink::None => 0,
                    Ink::Dark => 100,
                    Ink::Mid => 180,
                    Ink::Light => 255,
                };
                image::Rgba([v, v, v, 255])
            });
            img.save(format!("{dir}/llama-frames.png")).unwrap();
        }
    }
}
