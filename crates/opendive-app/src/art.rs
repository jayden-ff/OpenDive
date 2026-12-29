//! The mark, drawn as vectors so it stays sharp at every size.
//! The ring is the listener, the arrow is the hand. They are separate layers, so they can move apart.
use rune::{canvas_with, el, Color, El, LineCap, Path, Pixels, Shape, Spring};
use std::sync::OnceLock;
use tiny_skia::Pixmap;

/// Everything the arrow does follows this diagonal, from the upper right to its tip.
const DIAGONAL: f32 = std::f32::consts::FRAC_1_SQRT_2;
/// Half of the opening the arrow comes through, in radians.
const OPENING: f32 = 0.46;

/// Transparent mark, with the same aspect ratio as the source artwork.
pub fn sidebar_mark(height: f32) -> El {
    static MARK: OnceLock<(Pixels, f32)> = OnceLock::new();
    let (mark, aspect) = MARK.get_or_init(|| {
        let image = Pixmap::decode_png(include_bytes!("../../../assets/cursor.png"))
            .expect("bundled cursor artwork");
        let aspect = image.width() as f32 / image.height() as f32;
        let rgba = image.pixels().iter().flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        }).collect();
        (Pixels::from_rgba(image.width(), image.height(), rgba), aspect)
    });
    el().size(height * aspect, height).pixels(mark)
}

fn ring(radius: f32, width: f32, color: Color) -> El {
    let side = radius * 2. + width;
    canvas_with(move |[w, h], _| {
        let (start, sweep) = (OPENING - std::f32::consts::FRAC_PI_4, std::f32::consts::TAU - 2. * OPENING);
        // One filled outline. A stroked arc would show gaps between its segments at this width.
        let steps = ((radius * 0.6) as usize).clamp(48, 240);
        let edge = |r: f32, i: usize| {
            let (sin, cos) = (start + sweep * i as f32 / steps as f32).sin_cos();
            [w / 2. + r * cos, h / 2. + r * sin]
        };
        let (outer, inner) = (radius + width / 2., radius - width / 2.);
        let points: Vec<[f32; 2]> = (0..=steps).map(|i| edge(outer, i))
            .chain((0..=steps).rev().map(|i| edge(inner, i))).collect();
        Shape::new().fill(points, color)
    }).size(side, side).a11y_hidden()
}

fn arrow(radius: f32, color: Color) -> El {
    let side = radius * 2.4;
    canvas_with(move |[w, h], _| {
        let at = |x: f32, y: f32| [w / 2. + x * radius, h / 2. + y * radius];
        let head = Path::new().move_to(at(-0.48, 0.48)).line_to(at(-0.376, -0.288))
            .line_to(at(0.288, 0.376)).close();
        Shape::new()
            .line(at(1.1, -1.1), at(-0.1, 0.1), 0.27 * radius, LineCap::Butt, color)
            .fill_path(&head, color)
    }).size(side, side).a11y_hidden()
}

#[derive(Clone, Copy)]
pub struct Hero {
    /// Voice level from 0 to 1 while the microphone is on.
    pub voice: Option<f32>,
    /// How far the arrow still is from its place, from 1 to 0.
    pub away: f32,
    pub motion: bool,
    pub calm: Color,
    pub lit: Color,
    pub hand: Color,
}

/// The mark as large scenery in a box of the given size. It is cropped on the right, so the arrow
/// comes in from the edge of the screen and points at the place where commands are written.
pub fn hero(spec: Hero, (width, height): (f32, f32)) -> El {
    let radius = spec.radius(width, height);
    let side = radius * 3.6;
    scene(spec, radius).absolute(width - radius * 0.62 - side / 2., radius * 1.2 - side / 2.)
}

impl Hero {
    pub fn radius(&self, width: f32, height: f32) -> f32 {
        // In a narrow window it stays above the words instead of beside them.
        if width < 560. { height * 0.15 } else { (width * 0.30).min(height * 0.335) }
    }
}

fn scene(spec: Hero, radius: f32) -> El {
    let Hero { voice, away, motion, calm, lit, hand } = spec;
    let settle = if motion { Spring::new(0.55, 0.12) } else { Spring::NONE };
    let follow = if motion { Spring::new(0.22, 0.) } else { Spring::NONE };
    let level = if motion { voice.unwrap_or(0.) } else { 0. };
    let on = voice.is_some();
    let side = radius * 3.6;
    let place = |inner: El, size: f32| inner.absolute((side - size) / 2., (side - size) / 2.);
    let width = 0.24 * radius;
    let ring_side = radius * 2. + width;
    // The arrow steps back along its own line to make room for the voice.
    let back = if on { 0.62 } else { 0. } + away * 2.2;
    let shift = back * radius * DIAGONAL;
    let mut scene = el().size(side, side).min_w(side).inert()
        .child(place(ring(radius, width, calm).key("mark-ring"), ring_side))
        .child(place(ring(radius, width, lit).key("mark-lit")
            .opacity(if on { 1. } else { 0. }).opacity_motion(settle)
            .scale(1. - 0.10 * level).scale_motion(follow), ring_side));
    if on {
        let thin = 0.035 * radius;
        let outer = radius * 1.17;
        scene = scene.child(place(ring(outer, thin, lit).key("voice-level")
            .opacity(0.25 + 0.75 * level).opacity_motion(follow)
            .scale(1. + 0.10 * level).scale_motion(follow), outer * 2. + thin));
    }
    scene.child(place(arrow(radius, hand).key("mark-arrow")
        .offset(shift, -shift).offset_motion(settle), radius * 2.4))
}
