//! The flying logo. It hovers while OpenDive listens or works, and dives to whatever is clicked:
//! the tip of its arrow is the exact spot, and the ring is open so the target stays visible.
use std::collections::VecDeque;
use std::f32::consts::{PI, TAU};
use std::time::{Duration, Instant};
use tiny_skia::{
    Color, FillRule, GradientStop, LineCap, LinearGradient, Paint, Path, PathBuilder, Pixmap, Point as SkPoint,
    SpreadMode, Stroke, Transform,
};

pub(crate) type Point = (f32, f32);

const ORANGE: (u8, u8, u8) = (255, 107, 53);
const CREAM: (u8, u8, u8) = (245, 241, 230);
const NIGHT: (u8, u8, u8) = (15, 27, 31);
/// Centre and radius of the ring, seen from the tip of the arrow.
const RING: (f32, f32, f32) = (7.5, -7.5, 15.6);
/// How far the logo can reach from the tip in any direction, turned or pulsing.
const REACH: f32 = 42.;
const TRAIL: Duration = Duration::from_millis(120);
const TRAIL_LENGTH: f32 = 150.;

/// What OpenDive is doing while the logo is not on its way to a target.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Mood {
    #[default]
    Away,
    /// How loud the voice is, from 0 to 1.
    Listening(f32),
    /// How many tasks are known so far, and how many actions were started for them.
    Working { planned: usize, actions: usize },
}

impl Mood {
    pub fn is_working(self) -> bool {
        matches!(self, Self::Working { .. })
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Look {
    pub scale: f32,
    /// The dark disc behind the ring: solid while hovering, gone over a target.
    pub disc: f32,
    /// How far the opening of the ring has turned, in radians.
    pub spin: f32,
    /// The ring grows a little with the voice.
    pub swell: f32,
    /// Progress of the wave after a click, from 0 to 1.
    pub pulse: f32,
    pub velocity: Point,
    pub ring: bool,
    pub arrow: bool,
    /// The arrow alone can turn around its middle and be smaller than in the logo.
    pub turn: f32,
    pub size: f32,
    /// A turning arrow pulls its trail from the middle, not from the tip.
    pub tumbling: bool,
}

/// A small arrow that points away from the ring. Lengths are at a scale of 1.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Arrow {
    pub angle: f32,
    /// From the centre of the ring to the tip.
    pub away: f32,
    pub size: f32,
    pub alpha: f32,
}

/// The arrow as it sits in the logo.
pub(crate) const DOCK: Arrow = Arrow { angle: 0.75 * PI, away: 10.6066, size: 1., alpha: 1. };
/// From the tip of the arrow to its middle.
const MIDDLE: Point = (12.4, -12.4);

impl Arrow {
    /// Where to put the tip and how far to turn an arrow that turns around its middle, seen from the
    /// tip of the logo.
    pub fn place(&self, scale: f32) -> (Point, f32) {
        let turn = self.angle - DOCK.angle;
        let tip = (RING.0 + self.away * self.angle.cos(), RING.1 + self.away * self.angle.sin());
        // The middle stays while the arrow turns, so the tip of an unturned one lies elsewhere.
        let (s, c) = turn.sin_cos();
        let (mx, my) = (MIDDLE.0 * self.size, MIDDLE.1 * self.size);
        let at = (tip.0 + mx * c - my * s - mx, tip.1 + mx * s + my * c - my);
        ((at.0 * scale, at.1 * scale), turn)
    }
}

impl Look {
    pub fn diving(pulse: f32, velocity: Point, scale: f32) -> Self {
        Self { scale, disc: 0., spin: 0., swell: 0., pulse, velocity, ring: true, arrow: true, turn: 0., size: 1., tumbling: false }
    }
}

fn colour((r, g, b): (u8, u8, u8), alpha: f32) -> Color {
    Color::from_rgba8(r, g, b, (255. * alpha.clamp(0., 1.)) as u8)
}

fn arc(cx: f32, cy: f32, radius: f32, from: f32, sweep: f32) -> Option<Path> {
    let mut path = PathBuilder::new();
    let steps = (sweep.abs() / 0.12).ceil().max(2.) as usize;
    for i in 0..=steps {
        let (s, c) = (from + sweep * i as f32 / steps as f32).sin_cos();
        let (x, y) = (cx + radius * c, cy + radius * s);
        if i == 0 { path.move_to(x, y) } else { path.line_to(x, y) }
    }
    path.finish()
}

/// Turns the arrow towards the direction of flight. It always lands as drawn in the logo.
fn lean((vx, vy): Point) -> f32 {
    let speed = vx.hypot(vy); // pixels per millisecond
    if speed < 0.05 {
        return 0.;
    }
    let mut turn = vy.atan2(vx) - 0.75 * PI;
    while turn < -PI { turn += TAU }
    while turn > PI { turn -= TAU }
    // A flight straight against the arrow has no better side to lean to.
    let ease = (PI - turn.abs()).min(1.);
    turn.clamp(-0.7, 0.7) * (speed / 2.5).min(1.) * ease
}

/// The picture for a window with the tip at `pos`. The part of the position below one pixel goes into
/// the drawing, so slow movements glide instead of stepping from pixel to pixel.
pub(crate) fn picture(look: Look, pos: Point, trail: &[(Point, f32)], around: &[Arrow], alpha: f32) -> Option<(i32, i32, Pixmap, f32)> {
    let whole = (pos.0.floor(), pos.1.floor());
    let (frame, tip) = draw(look, trail, around, (pos.0 - whole.0, pos.1 - whole.1))?;
    Some((whole.0 as i32 - tip.0 as i32, whole.1 as i32 - tip.1 as i32, frame, alpha))
}

/// The arrow with a dark edge, which keeps it readable on white windows.
fn arrow(frame: &mut Pixmap, pose: Transform, size: f32, alpha: f32) -> Option<()> {
    // A small arrow has a stronger shaft, or it would look like a hair.
    let strong = size.clamp(0.3, 1.).powf(-0.45);
    let mut paint = Paint { anti_alias: true, ..Default::default() };
    let line = |width: f32| Stroke { width, line_cap: LineCap::Round, ..Default::default() };
    let mut shaft = PathBuilder::new();
    shaft.move_to(24.8, -24.8);
    shaft.line_to(6.6, -6.6);
    let shaft = shaft.finish()?;
    let mut head = PathBuilder::new();
    head.move_to(0., 0.);
    head.line_to(1.6, -12.);
    head.line_to(12., -1.6);
    head.close();
    let head = head.finish()?;
    paint.set_color(colour(NIGHT, 0.75 * alpha));
    frame.stroke_path(&shaft, &paint, &line(4.6 * strong + 1.8), pose, None);
    frame.stroke_path(&head, &paint, &line(1.8), pose, None);
    let shine = Color::from_rgba8(255, 158, 102, (255. * alpha.clamp(0., 1.)) as u8);
    paint.shader = LinearGradient::new(
        SkPoint::from_xy(24.8, -24.8),
        SkPoint::from_xy(0., 0.),
        vec![GradientStop::new(0., shine), GradientStop::new(1., colour(ORANGE, alpha))],
        SpreadMode::Pad,
        Transform::identity(),
    )?;
    frame.stroke_path(&shaft, &paint, &line(4.6 * strong), pose, None);
    frame.fill_path(&head, &paint, FillRule::Winding, pose, None);
    Some(())
}

/// Draws the logo and returns it with the position of the arrow's tip inside the picture. `around` are
/// the small arrows of several tasks, `shift` is added to the position.
pub(crate) fn draw(look: Look, trail: &[(Point, f32)], around: &[Arrow], shift: Point) -> Option<(Pixmap, Point)> {
    let k = look.scale;
    let reach = around.iter().map(|a| a.away + 14.).fold(REACH, f32::max) * k;
    let pad = if look.tumbling { 16. * k } else { 3. * k };
    let (mut left, mut top, mut right, mut bottom) = (reach, reach, reach, reach);
    for ((x, y), _) in trail {
        left = left.max(pad - x);
        top = top.max(pad - y);
        right = right.max(x + pad);
        bottom = bottom.max(y + pad);
    }
    let (left, top) = (left.ceil(), top.ceil());
    let mut frame = Pixmap::new((left + right.ceil()) as u32 + 1, (top + bottom.ceil()) as u32 + 1)?;
    let mut paint = Paint { anti_alias: true, ..Default::default() };
    let line = |width: f32| Stroke { width, line_cap: LineCap::Round, ..Default::default() };

    let at = Transform::from_translate(left + shift.0, top + shift.1);
    let drag = if look.tumbling { at.pre_translate(MIDDLE.0 * look.size * k, MIDDLE.1 * look.size * k) } else { at };
    for pair in trail.windows(2) {
        let ((a, _), (b, age)) = (pair[0], pair[1]);
        let mut path = PathBuilder::new();
        path.move_to(a.0, a.1);
        path.line_to(b.0, b.1);
        let young = 1. - age;
        paint.set_color(colour(ORANGE, 0.75 * young));
        if let Some(path) = path.finish() {
            frame.stroke_path(&path, &paint, &line((0.6 + 4. * young) * k), drag, None);
        }
    }

    if look.pulse > 0. && look.pulse < 1. {
        let circle = PathBuilder::from_circle(0., 0., 5. + 29. * (1. - (1. - look.pulse).powi(2)))?;
        let fade = (1. - look.pulse).powi(2);
        let place = at.pre_scale(k, k);
        paint.set_color(colour(ORANGE, 0.26 * fade));
        frame.fill_path(&circle, &paint, FillRule::Winding, place, None);
        for (width, rgb) in [(4., NIGHT), (2., ORANGE)] {
            paint.set_color(colour(rgb, 0.8 * fade));
            frame.stroke_path(&circle, &paint, &line(width), place, None);
        }
    }

    let press = ((look.pulse * 2.6).min(1.) * PI).sin();
    let size = k * (1. - 0.12 * press);
    let pose = at.pre_rotate(lean(look.velocity).to_degrees()).pre_scale(size, size);
    let (cx, cy, radius) = RING;
    let radius = radius + 1.6 * look.swell;

    if look.disc > 0. {
        let disc = PathBuilder::from_circle(cx, cy, 22. + 1.6 * look.swell)?;
        paint.set_color(colour(NIGHT, 0.92 * look.disc));
        frame.fill_path(&disc, &paint, FillRule::Winding, pose, None);
        paint.set_color(colour(ORANGE, look.disc * (0.16 + 0.6 * look.swell)));
        frame.stroke_path(&disc, &paint, &line(1.2), pose, None);
    }

    if look.ring {
        // The ring opens towards the upper right, where the arrow comes in.
        let ring = arc(cx, cy, radius, look.spin - 0.3, TAU - 0.98)?;
        for (width, rgb, alpha) in [(5.6, NIGHT, 0.75), (3.8, CREAM, 1.)] {
            paint.set_color(colour(rgb, alpha));
            frame.stroke_path(&ring, &paint, &line(width), pose, None);
        }
    }
    for one in around {
        let ((x, y), turn) = one.place(1.);
        let pose = pose.pre_translate(x, y).pre_scale(one.size, one.size)
            .pre_concat(Transform::from_rotate_at(turn.to_degrees(), MIDDLE.0, MIDDLE.1));
        arrow(&mut frame, pose, one.size, one.alpha)?;
    }
    if look.arrow {
        let pose = pose.pre_scale(look.size, look.size)
            .pre_concat(Transform::from_rotate_at(look.turn.to_degrees(), MIDDLE.0, MIDDLE.1));
        arrow(&mut frame, pose, look.size, 1.)?;
    }
    Some((frame, (left, top)))
}

/// Where the logo was in the last moments, newest first when drawn.
#[derive(Default)]
pub(crate) struct Trail(VecDeque<(Point, Instant)>);

impl Trail {
    pub fn push(&mut self, at: Point, now: Instant) {
        self.0.push_front((at, now));
        while self.0.back().is_some_and(|(_, t)| now.saturating_duration_since(*t) > TRAIL) {
            self.0.pop_back();
        }
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// Points relative to the newest one, each with its age from 0 to 1. Long flights are cut short.
    pub fn tail(&self) -> Vec<(Point, f32)> {
        let Some(&(head, now)) = self.0.front() else { return Vec::new() };
        let mut out: Vec<(Point, f32)> = Vec::with_capacity(self.0.len());
        let mut length = 0.;
        for (p, t) in &self.0 {
            let here = (p.0 - head.0, p.1 - head.1);
            let last = out.last().map_or((0., 0.), |(q, _)| *q);
            let step = (here.0 - last.0).hypot(here.1 - last.1);
            let by_time = now.saturating_duration_since(*t).as_secs_f32() / TRAIL.as_secs_f32();
            if length + step > TRAIL_LENGTH {
                let part = (TRAIL_LENGTH - length) / step;
                out.push(((last.0 + (here.0 - last.0) * part, last.1 + (here.1 - last.1) * part), 1.));
                length = TRAIL_LENGTH;
                break;
            }
            length += step;
            out.push((here, by_time.max(length / TRAIL_LENGTH).min(1.)));
        }
        if length < 6. { Vec::new() } else { out }
    }
}

/// The logo while it floats: it follows softly, bobs a little and fades when it is not needed.
#[derive(Default)]
pub(crate) struct Hover {
    pub pos: Option<Point>,
    pub velocity: Point,
    pub alpha: f32,
    disc: f32,
    swell: f32,
    spin: f32,
    clock: f32,
    quiet: f32,
    /// The ring gives a little when an arrow arrives.
    caught: f32,
    pub trail: Trail,
    last: Option<Instant>,
}

impl Hover {
    /// An arrow has come back with this speed.
    pub fn catch(&mut self, (vx, vy): Point) {
        self.caught = 1.;
        self.velocity = (self.velocity.0 + vx, self.velocity.1 + vy);
    }

    pub fn is_visible(&self) -> bool {
        self.pos.is_some()
    }

    /// Moves on to `now`. `anchor` is the place to float at, `entry` where a new logo comes from.
    pub fn step(&mut self, now: Instant, mood: Mood, anchor: Point, entry: Point, scale: f32) -> Option<(Point, Look, f32)> {
        if self.pos.is_none() {
            if mood == Mood::Away { return None; }
            *self = Self { pos: Some(entry), last: Some(now), ..Default::default() };
        }
        let mut pos = self.pos?;
        let dt = self.last.map_or(0., |t| now.saturating_duration_since(t).as_secs_f32()).min(0.05);
        self.last = Some(now);
        self.clock += dt;
        let ease = |rate: f32| 1. - (-rate * dt).exp();
        let voice = if let Mood::Listening(v) = mood { v.clamp(0., 1.) } else { 0. };
        self.quiet = if matches!(mood, Mood::Listening(_)) && voice < 0.08 { self.quiet + dt } else { 0. };
        let alpha = match mood {
            Mood::Away => 0.,
            // Nobody has spoken for a while, so it steps back.
            Mood::Listening(_) if self.quiet > 5. => 0.4,
            _ => 1.,
        };
        self.alpha += (alpha - self.alpha) * ease(if alpha > self.alpha { 14. } else { 9. });
        self.swell += (voice - self.swell) * ease(18.);
        self.caught -= self.caught * ease(9.);
        self.disc += (1. - self.disc) * ease(10.);
        if mood.is_working() {
            self.spin = (self.spin + 5.6 * dt) % TAU;
        } else if self.spin != 0. {
            // Finish the turn, so the opening meets the arrow again.
            self.spin += 7. * dt;
            if self.spin >= TAU { self.spin = 0.; }
        }
        if mood == Mood::Away {
            // It lifts off.
            self.velocity.1 -= 900. * dt;
            self.velocity.0 += 500. * dt;
            if self.alpha < 0.03 {
                *self = Self::default();
                return None;
            }
        } else {
            let bob = (2.5 * scale * (self.clock * 1.7).sin(), 4. * scale * (self.clock * 2.6).sin());
            let (tx, ty) = (anchor.0 + bob.0, anchor.1 + bob.1);
            // A spring that does not overshoot, in small steps so it stays calm at a low frame rate.
            let (omega, parts) = (9., 4);
            for _ in 0..parts {
                let h = dt / parts as f32;
                self.velocity.0 += (omega * omega * (tx - pos.0) - 2. * omega * self.velocity.0) * h;
                self.velocity.1 += (omega * omega * (ty - pos.1) - 2. * omega * self.velocity.1) * h;
                pos = (pos.0 + self.velocity.0 * h, pos.1 + self.velocity.1 * h);
            }
        }
        if mood == Mood::Away {
            pos = (pos.0 + self.velocity.0 * dt, pos.1 + self.velocity.1 * dt);
        }
        self.pos = Some(pos);
        let look = Look {
            disc: self.disc,
            spin: self.spin,
            swell: self.swell + 1.3 * self.caught,
            ..Look::diving(0., (self.velocity.0 / 1000., self.velocity.1 / 1000.), scale)
        };
        Some((pos, look, self.alpha))
    }
}

/// Beside a point, without leaving the monitor and without covering what is there.
pub(crate) fn beside((x, y): Point, monitor: (i32, i32, i32, i32), scale: f32) -> Point {
    let (l, t, r, b) = (monitor.0 as f32, monitor.1 as f32, monitor.2 as f32, monitor.3 as f32);
    let (dx, dy, room) = (40. * scale, 34. * scale, 48. * scale);
    let px = if x + dx + room > r { x - dx - 24. * scale } else { x + dx };
    let py = if y - dy - room < t { y + dy + 24. * scale } else { y - dy };
    (px.clamp(l + room, (r - room).max(l + room)), py.clamp(t + room, (b - room).max(t + room)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(start: Instant, ms: u64) -> Instant {
        start + Duration::from_millis(ms)
    }

    #[test]
    fn it_flies_in_settles_and_leaves() {
        let start = Instant::now();
        let mut hover = Hover::default();
        assert!(hover.step(start, Mood::Away, (0., 0.), (0., 0.), 1.).is_none(), "nothing to show");
        let mut last = (0., 0.);
        for ms in (0..1500).step_by(16) {
            let (pos, _, alpha) = hover.step(at(start, ms), Mood::Listening(0.5), (600., 400.), (900., 0.), 1.).unwrap();
            assert!((0. ..=1.).contains(&alpha));
            last = pos;
        }
        assert!((last.0 - 600.).abs() < 6. && (last.1 - 400.).abs() < 9., "{last:?}");
        let gone = (1500..3000).step_by(16).find(|ms| hover.step(at(start, *ms), Mood::Away, (600., 400.), (0., 0.), 1.).is_none());
        assert!(gone.is_some_and(|ms| ms < 2200), "{gone:?}");
        assert!(!hover.is_visible());
    }

    #[test]
    fn it_steps_back_when_nobody_speaks() {
        let start = Instant::now();
        let mut hover = Hover::default();
        let mut alpha = 0.;
        for ms in (0..8000).step_by(33) {
            alpha = hover.step(at(start, ms), Mood::Listening(0.), (50., 50.), (0., 0.), 1.).unwrap().2;
        }
        assert!((alpha - 0.4).abs() < 0.02);
        for ms in (8000..8400).step_by(33) {
            alpha = hover.step(at(start, ms), Mood::Listening(0.6), (50., 50.), (0., 0.), 1.).unwrap().2;
        }
        assert!(alpha > 0.9);
    }

    #[test]
    fn it_never_hides_the_target_or_leaves_the_monitor() {
        let (frame, tip) = draw(Look::diving(0., (0., 0.), 1.), &[], &[], (0., 0.)).unwrap();
        // Inside the ring, next to the tip, the target shows through.
        let alpha = |dx: f32, dy: f32| frame.pixel((tip.0 + dx) as u32, (tip.1 + dy) as u32).unwrap().alpha();
        assert_eq!(alpha(4., 3.), 0);
        assert_eq!(alpha(-3., -4.), 0);
        assert!(alpha(14., -14.) > 200, "the arrow");
        let monitor = (-1920, 0, 0, 1080);
        for p in [(-1920., 0.), (-1., 0.), (-1., 1079.), (-1920., 1079.), (-900., 500.)] {
            let (x, y) = beside(p, monitor, 1.5);
            assert!(x > -1920. && x < 0. && y > 0. && y < 1080., "{p:?} {x} {y}");
            assert!((x - p.0).hypot(y - p.1) > 40., "{p:?} {x} {y}");
        }
    }

    #[test]
    fn a_long_jump_leaves_a_short_trail() {
        let start = Instant::now();
        let mut trail = Trail::default();
        for i in 0..6 {
            trail.push((i as f32 * 400., 0.), at(start, i * 14));
        }
        let tail = trail.tail();
        assert!(tail.iter().all(|((x, _), age)| *x >= -TRAIL_LENGTH - 0.1 && *age <= 1.));
        let (frame, tip) = draw(Look::diving(0., (3., 0.), 1.), &tail, &[], (0., 0.)).unwrap();
        assert!(frame.width() < 220 && tip.0 >= TRAIL_LENGTH);
        trail.push((2000., 0.), at(start, 900));
        assert!(trail.tail().is_empty(), "a rest clears it");
    }
}
