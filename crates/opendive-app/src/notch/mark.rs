//! The logo as the status light of the notch. The ring is the listener: it bends with the voice and
//! turns while a model thinks. The arrow is the hand: it only shows, in orange, while something is
//! being done. Every change runs through a spring, so one state flows into the next.
use super::{Spring, CREAM, ORANGE, WARN};
use std::f32::consts::{PI, TAU};
use tiny_skia::{Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};

/// The opening of the ring in the logo, in radians.
const OPENING: f32 = 0.92;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) enum Pose {
    /// The logo as it is: at rest or done.
    #[default]
    Rest,
    /// The microphone is on. The arrow makes room for the voice.
    Listen,
    Think,
    Act,
    Look,
    Check,
    Start,
    Trouble,
}

#[derive(Clone, Copy)]
pub(super) struct Mark {
    /// 0 is the landed arrow of the logo, 1 is out of the ring and invisible.
    away: Spring,
    opening: Spring,
    turn: f32,
    pace: Spring,
    voice: Spring,
    trouble: Spring,
    clock: f32,
    pose: Pose,
}

impl Default for Mark {
    fn default() -> Self {
        Self {
            away: Spring::default(),
            opening: Spring { value: OPENING, velocity: 0. },
            turn: 0.,
            pace: Spring::default(),
            voice: Spring::default(),
            trouble: Spring::default(),
            clock: 0.,
            pose: Pose::Rest,
        }
    }
}

impl Mark {
    /// Moves on by `dt` seconds. Returns true once nothing moves any more.
    pub fn advance(&mut self, pose: Pose, dt: f32, reduced: bool) -> bool {
        if pose != self.pose {
            self.pose = pose;
            self.clock = 0.;
        }
        self.clock += dt;
        let t = self.clock;
        let (away, opening, pace) = match pose {
            Pose::Rest => (0., OPENING, 0.),
            Pose::Listen => (1., OPENING, 0.),
            Pose::Think => (1., 1.7, 5.2),
            // Dives in, stays a moment, pulls back for the next one.
            Pose::Act if reduced => (0., OPENING, 0.),
            Pose::Act => (if (t % 0.95) < 0.6 { 0. } else { 0.62 }, OPENING, 0.),
            Pose::Look => (1., 1.25, 2.4 * (t * 2.6).cos()),
            Pose::Check => (1., 0.12, 0.),
            Pose::Start => (1., 3.9, 4.2),
            Pose::Trouble => (1., 2.2, 0.),
        };
        let mut still = self.away.advance(away, dt, reduced);
        still &= self.opening.advance(opening, dt, reduced);
        still &= self.voice.advance(if pose == Pose::Listen { 1. } else { 0. }, dt, reduced);
        still &= self.trouble.advance(if pose == Pose::Trouble { 1. } else { 0. }, dt, reduced);
        self.pace.advance(if reduced { 0. } else { pace }, dt, reduced);
        if pace != 0. && !reduced {
            self.turn = (self.turn + self.pace.value * dt).rem_euclid(TAU);
        } else if self.turn != 0. {
            // Finish the turn the short way, so the opening meets the arrow again.
            let goal = if self.turn > PI { TAU } else { 0. };
            self.turn += (goal - self.turn) * (1. - (-13. * dt).exp());
            if reduced || (goal - self.turn).abs() < 0.004 {
                self.turn = 0.;
            }
        }
        still && self.turn == 0. && matches!(pose, Pose::Rest | Pose::Listen | Pose::Check | Pose::Trouble)
    }

    /// The end state of a pose, for still pictures.
    pub fn settled(pose: Pose) -> Self {
        let mut mark = Self::default();
        for _ in 0..70 {
            mark.advance(pose, 1. / 60., false);
        }
        mark
    }

    /// Draws the mark around `(cx, cy)` in points. `levels` is the voice, from 0 to 1 each.
    pub fn draw(&self, frame: &mut Pixmap, cx: f32, cy: f32, radius: f32, scale: f32, levels: &[f32; 16]) {
        let place = Transform::from_scale(scale, scale);
        let mut paint = Paint { anti_alias: true, ..Default::default() };
        let line = |width: f32| Stroke { width, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };

        let half = self.opening.value.clamp(0.02, 5.6) * 0.5;
        let from = -PI / 4. + self.turn + half;
        let sweep = TAU - 2. * half;
        let voice = self.voice.value.clamp(0., 1.);
        let mut ring = PathBuilder::new();
        let steps = 72;
        for i in 0..=steps {
            let u = i as f32 / steps as f32;
            // The levels run around the ring, mirrored, so its two ends move alike.
            let at = (1. - (2. * u - 1.).abs()) * 15.;
            let (a, b) = (levels[at as usize], levels[(at as usize + 1).min(15)]);
            let level = a + (b - a) * at.fract();
            let wave = (u * TAU * 7.).cos() * 0.5 + 0.5;
            let r = radius * (1. + voice * (0.05 + level * (0.10 + 0.34 * wave)));
            let (s, c) = (from + sweep * u).sin_cos();
            if i == 0 { ring.move_to(cx + r * c, cy + r * s) } else { ring.line_to(cx + r * c, cy + r * s) }
        }
        let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * self.trouble.value.clamp(0., 1.)) as u8;
        paint.set_color(Color::from_rgba8(mix(CREAM.0, WARN.0), mix(CREAM.1, WARN.1), mix(CREAM.2, WARN.2), 255));
        if let Some(ring) = ring.finish() {
            frame.stroke_path(&ring, &paint, &line(radius * 0.24), place, None);
        }

        let away = self.away.value;
        let alpha = (1. - (away - 0.62).max(0.) / 0.38).clamp(0., 1.);
        if alpha < 0.01 {
            return;
        }
        let at = |x: f32, y: f32| (cx + radius * (x + 1.25 * away), cy + radius * (y - 1.25 * away));
        paint.set_color(Color::from_rgba8(ORANGE.0, ORANGE.1, ORANGE.2, (255. * alpha) as u8));
        let mut shaft = PathBuilder::new();
        let (a, b) = (at(1.1, -1.1), at(-0.02, 0.02));
        shaft.move_to(a.0, a.1);
        shaft.line_to(b.0, b.1);
        if let Some(shaft) = shaft.finish() {
            frame.stroke_path(&shaft, &paint, &line(radius * 0.27), place, None);
        }
        let mut head = PathBuilder::new();
        for (i, (x, y)) in [(-0.48, 0.48), (-0.376, -0.288), (0.288, 0.376)].into_iter().enumerate() {
            let p = at(x, y);
            if i == 0 { head.move_to(p.0, p.1) } else { head.line_to(p.0, p.1) }
        }
        head.close();
        if let Some(head) = head.finish() {
            frame.fill_path(&head, &paint, FillRule::Winding, place, None);
        }
    }
}

#[test]
fn the_arrow_only_shows_while_something_is_done() {
    let orange = |pose| {
        let mut frame = Pixmap::new(80, 80).unwrap();
        Mark::settled(pose).draw(&mut frame, 20., 20., 8., 2., &[0.4; 16]);
        frame.pixels().iter().filter(|p| p.red() > 200 && p.green() < 150 && p.blue() < 90).count()
    };
    for pose in [Pose::Listen, Pose::Think, Pose::Look, Pose::Check, Pose::Start, Pose::Trouble] {
        assert_eq!(orange(pose), 0, "{pose:?}");
    }
    assert!(orange(Pose::Rest) > 40);
    assert!(orange(Pose::Act) > 20);
}

#[test]
fn a_change_of_state_never_jumps_and_comes_to_rest() {
    let mut mark = Mark::default();
    let mut last = mark;
    for (pose, frames) in [(Pose::Listen, 40), (Pose::Think, 50), (Pose::Act, 70), (Pose::Check, 9), (Pose::Rest, 120)] {
        for _ in 0..frames {
            mark.advance(pose, 1. / 120., false);
            assert!((mark.away.value - last.away.value).abs() < 0.12, "{pose:?}");
            assert!((mark.opening.value - last.opening.value).abs() < 0.35, "{pose:?}");
            last = mark;
        }
    }
    assert!(mark.advance(Pose::Rest, 1. / 120., false));
    assert_eq!((mark.turn, mark.away.value), (0., 0.));
}
