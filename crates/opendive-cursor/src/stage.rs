//! Ring and arrow apart. The ring stays where it is and listens on, the arrow flies to the target,
//! strikes and comes back like a boomerang. With several tasks the arrow divides into small ones,
//! one for each task, and they join again when everything is done.
use crate::flier::{self, Arrow, Hover, Look, Mood, Trail, DOCK};
use crate::overlay::{Motion, PointerMotion};
use std::f32::consts::{PI, TAU};
use std::time::{Duration, Instant};
use tiny_skia::Pixmap;

type Point = (f32, f32);

/// More small arrows than this can't be told apart.
const CREW: usize = 5;
/// Arrows that may still be finishing their strike while the next one leaves.
const OTHERS: usize = 3;
/// An action without a place on the screen is known only after this long without a flight.
const PATIENCE: Duration = Duration::from_millis(140);

pub(crate) type Picture = (i32, i32, Pixmap, f32);

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// The same angle, at most half a turn away from zero.
fn nearest(angle: f32) -> f32 {
    (angle + PI).rem_euclid(TAU) - PI
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Task {
    Waiting,
    Out,
    Done,
}

struct Member {
    task: Task,
    arrow: Arrow,
    /// Speed of the arrow away from the ring.
    push: f32,
}

/// The small arrows around the ring.
#[derive(Default)]
struct Crew {
    members: Vec<Member>,
    turned: f32,
    /// Actions counted so far, and the ones that have not shown up as a flight yet.
    seen: usize,
    due: Vec<Instant>,
    /// The last flight whose action has not been counted yet. Both are noticed in either order.
    ahead: Option<Instant>,
}

impl Crew {
    fn is_out(&self) -> bool {
        self.members.iter().any(|m| m.task == Task::Out)
    }

    /// The arrow that takes the next target.
    fn next(&self) -> Option<usize> {
        let find = |task| self.members.iter().position(|m| m.task == task);
        find(Task::Waiting).or_else(|| find(Task::Done))
    }

    /// Moves on by `dt`. Returns true when the arrows have just become one again.
    fn step(&mut self, now: Instant, dt: f32, work: Option<(usize, usize)>) -> bool {
        // A command that is done at once ends before its action is due. It still gets its flight.
        if let Some((planned, actions)) = work {
            self.seen = self.seen.min(actions);
            for _ in self.seen..actions.min(self.seen + CREW) {
                if self.ahead.take().is_none_or(|t| now.saturating_duration_since(t) > PATIENCE) {
                    self.due.push(now + PATIENCE);
                }
            }
            self.seen = actions;
            if planned >= 2 {
                while self.members.len() < planned.min(CREW) {
                    // It divides: a new arrow starts as a copy of its neighbour.
                    let arrow = self.members.last().map_or(DOCK, |m| m.arrow);
                    self.members.push(Member { task: Task::Waiting, arrow, push: 0. });
                }
            }
        }
        if self.members.is_empty() { return false; }
        let gather = work.is_none() && !self.is_out();
        let count = self.members.len() as f32;
        self.turned = (self.turned + 0.55 * dt) % TAU;
        let ease = 1. - (-(if gather { 13. } else { 9. }) * dt).exp();
        for (i, m) in self.members.iter_mut().enumerate() {
            let (angle, away, size, alpha) = match m.task {
                _ if gather => (DOCK.angle, DOCK.away, DOCK.size, 1.),
                Task::Waiting => (DOCK.angle + self.turned + i as f32 * TAU / count, 42., 0.52, 0.62),
                _ => (DOCK.angle + self.turned + i as f32 * TAU / count, 44., 0.62, 1.),
            };
            m.arrow.angle += nearest(angle - m.arrow.angle) * ease;
            m.arrow.size += (size - m.arrow.size) * ease;
            m.arrow.alpha += (alpha - m.arrow.alpha) * ease;
            // A spring with a little overshoot on the way out, none on the way in.
            let (omega, damping) = if gather { (17., 1.) } else { (15., 0.62) };
            for _ in 0..4 {
                let h = dt / 4.;
                m.push += (omega * omega * (away - m.arrow.away) - 2. * damping * omega * m.push) * h;
                m.arrow.away += m.push * h;
            }
        }
        let together = |m: &Member| (m.arrow.away - DOCK.away).abs() < 0.8
            && nearest(m.arrow.angle - DOCK.angle).abs() < 0.04 && m.arrow.size > 0.96;
        if gather && self.members.iter().all(together) {
            self.members.clear();
            self.turned = 0.;
            return true;
        }
        false
    }
}

/// An arrow on its way back to the ring.
struct Homing {
    motion: Motion,
    turn: f32,
    size: f32,
    member: Option<usize>,
    trail: Trail,
}

#[derive(Default)]
pub(crate) struct Stage {
    /// The arrow that takes the next target. Without a ring on screen it is the whole logo.
    pub lead: PointerMotion,
    others: Vec<PointerMotion>,
    back: Vec<Homing>,
    crew: Crew,
    pub hover: Hover,
    pub mood: Mood,
    pub anchor: Option<Point>,
    pub scale: f32,
    pub monitor: (i32, i32, i32, i32),
    stepped: Option<Instant>,
    /// The lead points at a window that may still change, not at a click.
    glance: bool,
}

impl Stage {
    pub fn is_moving(&self) -> bool {
        self.lead.is_flying() || self.hover.is_visible()
    }

    /// Whether an arrow has left the ring. The ring keeps its place until it is back.
    pub fn is_apart(&self) -> bool {
        self.lead.alone && self.lead.is_flying() || !self.others.is_empty() || !self.back.is_empty()
    }

    /// Puts an arrow on its way before the next target is set. Costs nothing on the input path.
    pub fn launch(&mut self, now: Instant, to: Point, tracking: bool) {
        if self.crew.due.is_empty() { self.crew.ahead = Some(now); } else { self.crew.due.remove(0); }
        self.leave(now, to, tracking);
    }

    /// Whether an action was started that no flight has shown.
    pub fn is_due(&self, now: Instant) -> bool {
        self.crew.due.first().is_some_and(|t| now >= *t)
    }

    /// While a program opens, no window is in front for a moment. That is worth a short wait.
    pub fn can_wait(&self, now: Instant) -> bool {
        self.crew.due.first().is_some_and(|t| now < *t + Duration::from_millis(500))
    }

    /// An action without a click, such as a key or a program: the arrow flies to the window it
    /// belongs to. Without one it only jumps up in its place.
    pub fn show_action(&mut self, now: Instant, window: Option<Point>) {
        if self.crew.due.is_empty() { return; }
        self.crew.due.remove(0);
        if self.hover.pos.is_none() || (self.lead.is_flying() && self.crew.members.is_empty()) { return; }
        if let Some(to) = window {
            self.leave(now, to, false);
            self.lead.scale = Some(self.scale);
            self.lead.target(now, to.0 as i32, to.1 as i32, 260, false);
            self.glance = true;
        } else if let Some(i) = self.crew.next() {
            self.crew.members[i].task = Task::Done;
            self.crew.members[i].push = 620.;
        } else if let Some((x, y)) = self.hover.pos {
            // A short leap, so the action can still be seen.
            let to = (x - 90. * self.scale, y - 70. * self.scale);
            self.leave(now, to, false);
            self.lead.scale = Some(self.scale);
            self.lead.target(now, to.0 as i32, to.1 as i32, 200, false);
        }
    }

    /// Follows a window that opened after the arrow had left for the one before.
    pub fn window_changed(&mut self, now: Instant, window: Option<Point>) {
        let (Some((x, y)), Some(old)) = (window, self.lead.destination()) else { return };
        if (x - old.0).hypot(y - old.1) > 24. {
            self.lead.target(now, x as i32, y as i32, 220, false);
        }
    }

    pub fn is_glancing(&self) -> bool {
        self.glance && self.lead.is_flying()
    }

    fn leave(&mut self, now: Instant, to: Point, tracking: bool) {
        self.glance = false;
        let Some(ring) = self.hover.pos else { return };
        let crowd = !self.crew.members.is_empty() && !tracking;
        if self.lead.is_flying() {
            if !self.lead.alone || !crowd || self.others.len() >= OTHERS { return; }
            self.others.push(std::mem::take(&mut self.lead));
        }
        let k = self.scale;
        let member = crowd.then(|| self.crew.next()).flatten();
        self.lead.alone = true;
        self.lead.member = member;
        self.lead.size = if crowd { 0.8 } else { 1. };
        if let Some(i) = member {
            let m = &mut self.crew.members[i];
            m.task = Task::Out;
            let (tip, turn) = m.arrow.place(k);
            self.lead.depart_from((ring.0 + tip.0, ring.1 + tip.1), (0., 0.), turn, m.arrow.size, now);
        } else if let Some(i) = self.back.iter().rposition(|h| h.member.is_none()) {
            let h = self.back.remove(i);
            let s = h.motion.sample(now);
            let (turn, size) = h.pose(now, 0., 1.);
            self.lead.depart_from(s.pos, s.velocity, nearest(turn), size, now);
        } else {
            self.lead.depart_from(ring, (0., 0.), 0., 1., now);
        }
        let (dx, dy) = (to.0 - ring.0, to.1 - ring.1);
        let far = dx.hypot(dy).max(1.);
        // The ring feels the start, and never covers what is about to be used.
        self.hover.velocity.0 -= dx / far * 90. * k;
        self.hover.velocity.1 -= dy / far * 90. * k;
        if far < 74. * k {
            self.anchor = Some(flier::beside(to, self.monitor, k));
        }
    }

    /// Sends the leading arrow home, or takes it away where there is no ring.
    pub fn recall(&mut self, now: Instant) {
        if self.hover.pos.is_some() && self.lead.alone {
            let lead = std::mem::take(&mut self.lead);
            self.send_home(lead, now);
        } else {
            self.lead.hide();
        }
    }

    pub fn cancel(&mut self) {
        self.lead = PointerMotion::default();
        self.others.clear();
        self.back.clear();
        self.crew = Crew::default();
    }

    fn send_home(&mut self, arrow: PointerMotion, now: Instant) {
        let (Some(ring), Some(s)) = (self.hover.pos, arrow.sample(now)) else { return };
        let (turn, size) = arrow.pose(now);
        let far = (ring.0 - s.pos.0).hypot(ring.1 - s.pos.1) / self.scale.max(0.5);
        let motion = Motion {
            start: now, from: s.pos, to: ring, velocity: s.velocity, duration: (330. + far * 0.28).min(640.),
            ripple: false, tracking: false, initial_alpha: 1., bow: (0.2, 130. * self.scale),
        };
        self.back.push(Homing { motion, turn, size, member: arrow.member, trail: arrow.trail });
    }

    /// Everything to show at `now`: the leading arrow, the ring with its crew, then the other arrows.
    pub fn pictures(&mut self, now: Instant) -> Vec<Option<Picture>> {
        let dt = self.stepped.map_or(0., |t| now.saturating_duration_since(t).as_secs_f32()).min(0.05);
        self.stepped = Some(now);
        if self.hover.pos.is_some() {
            if self.lead.alone && self.lead.has_landed(now) { self.recall(now); }
            for i in (0..self.others.len()).rev() {
                if self.others[i].has_landed(now) {
                    let arrow = self.others.remove(i);
                    self.send_home(arrow, now);
                }
            }
        }
        let work = if let Mood::Working { planned, actions } = self.mood { Some((planned, actions)) } else { None };
        if self.crew.step(now, dt, work) { self.hover.catch((0., 0.)); }
        // The ring waits for its arrows before it leaves.
        let busy = self.is_apart() || !self.crew.due.is_empty() || !self.crew.members.is_empty();
        let mood = if self.mood == Mood::Away && busy { Mood::Listening(0.) } else { self.mood };
        let monitor = self.monitor;
        // It comes out of the notch at the top of the screen.
        let entry = ((monitor.0 + monitor.2) as f32 / 2., monitor.1 as f32 + 30. * self.scale);
        let ring = self.anchor.and_then(|anchor| self.hover.step(now, mood, anchor, entry, self.scale));
        let lead = self.lead.frame(now);
        let mut rest: Vec<_> = self.others.iter_mut().map(|p| p.frame(now)).collect();
        if let Some((pos, ..)) = ring {
            for i in (0..self.back.len()).rev() {
                let (picture, home) = self.fly_home(i, pos, now);
                if home {
                    let h = self.back.remove(i);
                    if let Some(m) = h.member.and_then(|i| self.crew.members.get_mut(i)) { m.task = Task::Done; }
                    let (dx, dy) = (pos.0 - h.motion.from.0, pos.1 - h.motion.from.1);
                    let far = dx.hypot(dy).max(1.);
                    self.hover.catch((dx / far * 110. * self.scale, dy / far * 110. * self.scale));
                } else {
                    rest.push(picture);
                }
            }
        }
        let docked = self.crew.members.is_empty() && !self.is_apart();
        let around: Vec<Arrow> = self.crew.members.iter().filter(|m| m.task != Task::Out).map(|m| m.arrow).collect();
        let home = ring.and_then(|(pos, mut look, alpha)| {
            look.arrow = docked;
            self.hover.trail.push(pos, now);
            let tail = if docked { self.hover.trail.tail() } else { Vec::new() };
            flier::picture(look, pos, &tail, &around, alpha)
        });
        let mut all = vec![lead, home];
        all.append(&mut rest);
        all
    }

    /// One arrow on its way back, and whether the ring has caught it.
    fn fly_home(&mut self, i: usize, ring: Point, now: Instant) -> (Option<Picture>, bool) {
        let k = self.scale;
        let h = &mut self.back[i];
        let (to, turn, size) = match h.member.and_then(|i| self.crew.members.get(i)) {
            Some(m) => {
                let (tip, turn) = m.arrow.place(k);
                ((ring.0 + tip.0, ring.1 + tip.1), turn, m.arrow.size)
            }
            None => (ring, 0., 1.),
        };
        // The ring moves on while the arrow flies.
        h.motion.to = to;
        let s = h.motion.sample(now);
        h.trail.push(s.pos, now);
        let (turn, size) = h.pose(now, turn, size);
        let look = Look { ring: false, turn, size, tumbling: true, ..Look::diving(0., (0., 0.), k) };
        let home = now.saturating_duration_since(h.motion.start).as_secs_f32() * 1000. >= h.motion.duration;
        (flier::picture(look, s.pos, &h.trail.tail(), &[], 1.), home)
    }
}

impl Homing {
    /// Turned once around itself by the time it is back.
    fn pose(&self, now: Instant, turn: f32, size: f32) -> (f32, f32) {
        let u = smooth(now.saturating_duration_since(self.motion.start).as_secs_f32() * 1000. / self.motion.duration);
        (self.turn + (nearest(turn - self.turn) - TAU) * u, mix(self.size, size, u))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stage() -> Stage {
        Stage { scale: 1., monitor: (0, 0, 1920, 1080), anchor: Some((600., 500.)), ..Default::default() }
    }

    fn run(stage: &mut Stage, start: Instant, from: u64, to: u64) -> usize {
        (from..to).step_by(16).map(|ms| stage.pictures(start + Duration::from_millis(ms)).iter().flatten().count()).max().unwrap_or(0)
    }

    #[test]
    fn the_ring_stays_while_the_arrow_strikes_and_comes_back() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut s = stage();
        s.mood = Mood::Listening(0.4);
        assert_eq!(run(&mut s, start, 0, 1500), 1);
        s.launch(at(1500), (1400., 300.), false);
        s.lead.target(at(1500), 1400, 300, 180, true);
        assert_eq!(run(&mut s, start, 1500, 1600), 2, "ring and arrow");
        // The tip is on the target as early as before.
        assert_eq!(s.lead.sample(at(1860)).unwrap().pos, (1400., 300.));
        run(&mut s, start, 1600, 1900);
        let ring = s.hover.pos.unwrap();
        assert!((ring.0 - 600.).abs() < 25. && (ring.1 - 500.).abs() < 25., "{ring:?}");
        assert!(s.is_apart());
        run(&mut s, start, 1900, 3200);
        assert!(!s.is_apart(), "caught");
        assert_eq!(run(&mut s, start, 3200, 3300), 1);
        s.mood = Mood::Away;
        run(&mut s, start, 3300, 4300);
        assert!(!s.is_moving());
    }

    #[test]
    fn several_tasks_get_an_arrow_each_and_end_as_one() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut s = stage();
        s.mood = Mood::Working { planned: 1, actions: 0 };
        run(&mut s, start, 0, 800);
        assert!(s.crew.members.is_empty());
        s.mood = Mood::Working { planned: 3, actions: 0 };
        run(&mut s, start, 800, 1500);
        assert_eq!(s.crew.members.len(), 3);
        assert!(s.crew.members.iter().all(|m| (m.arrow.away - 42.).abs() < 1.));
        for (ms, x) in [(1500, 200), (1560, 900), (1620, 1500)] {
            s.launch(at(ms), (x as f32, 200.), false);
            s.lead.target(at(ms), x, 200, 55, true);
        }
        assert_eq!(run(&mut s, start, 1620, 1700), 4, "three arrows and the ring");
        s.mood = Mood::Away;
        run(&mut s, start, 1700, 2600);
        assert!(s.hover.is_visible(), "the ring waits for them");
        run(&mut s, start, 2600, 5000);
        assert!(s.crew.members.is_empty() && !s.is_moving());
    }

    #[test]
    fn an_action_without_a_target_moves_an_arrow_and_a_click_only_counts_once() {
        let start = Instant::now();
        let mut s = stage();
        s.mood = Mood::Working { planned: 2, actions: 0 };
        run(&mut s, start, 0, 800);
        let done = |s: &Stage| s.crew.members.iter().filter(|m| m.task == Task::Done).count();
        s.mood = Mood::Working { planned: 2, actions: 1 };
        run(&mut s, start, 800, 1000);
        assert!(s.is_due(start + Duration::from_millis(1000)));
        s.show_action(start + Duration::from_millis(1000), None);
        assert_eq!(done(&s), 1);
        s.mood = Mood::Working { planned: 2, actions: 2 };
        s.pictures(start + Duration::from_millis(1010));
        s.launch(start + Duration::from_millis(1020), (100., 100.), false);
        s.lead.target(start + Duration::from_millis(1020), 100, 100, 100, true);
        run(&mut s, start, 1020, 1300);
        assert!(!s.is_due(start + Duration::from_millis(1300)));
        assert_eq!((done(&s), s.crew.is_out()), (1, true));
    }

    #[test]
    fn a_click_noticed_before_its_action_is_shown_once() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut s = stage();
        s.mood = Mood::Working { planned: 1, actions: 0 };
        run(&mut s, start, 0, 800);
        s.launch(at(800), (100., 100.), false);
        s.lead.target(at(800), 100, 100, 100, true);
        s.mood = Mood::Working { planned: 1, actions: 1 };
        run(&mut s, start, 816, 1200);
        assert!(!s.is_due(at(1200)));
        s.mood = Mood::Working { planned: 1, actions: 2 };
        run(&mut s, start, 1200, 1400);
        assert!(s.is_due(at(1400)));
    }

    #[test]
    fn a_command_that_is_done_at_once_still_gets_its_flight() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut s = stage();
        for (n, ms) in [(1, 800), (2, 3000)] {
            s.mood = Mood::Listening(0.3);
            run(&mut s, start, ms - 800, ms);
            s.mood = Mood::Working { planned: 1, actions: n };
            run(&mut s, start, ms, ms + 32);
            s.mood = Mood::Listening(0.);
            run(&mut s, start, ms + 32, ms + 160);
            assert!(s.is_due(at(ms + 160)), "command {n}");
            s.show_action(at(ms + 160), Some((200., 200.)));
            assert!(s.is_apart());
            run(&mut s, start, ms + 160, ms + 1300);
            assert!(!s.is_apart());
        }
    }

    #[test]
    fn it_flies_to_the_window_of_an_action_and_follows_a_new_one() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut s = stage();
        s.mood = Mood::Working { planned: 1, actions: 0 };
        run(&mut s, start, 0, 800);
        s.mood = Mood::Working { planned: 1, actions: 1 };
        run(&mut s, start, 800, 1000);
        s.show_action(at(1000), Some((1500., 300.)));
        run(&mut s, start, 1000, 1100);
        let before = s.lead.sample(at(1100)).unwrap();
        s.window_changed(at(1100), Some((300., 200.)));
        let after = s.lead.sample(at(1100)).unwrap();
        assert_eq!(before.pos, after.pos, "no jump");
        assert_eq!(s.lead.sample(at(1500)).unwrap().pos, (300., 200.));
        run(&mut s, start, 1100, 2600);
        assert!(!s.is_apart());
        s.mood = Mood::Working { planned: 1, actions: 2 };
        run(&mut s, start, 2600, 2800);
        assert!(s.can_wait(at(2800)) && !s.can_wait(at(3300)));
        s.show_action(at(3300), None);
        assert!(s.is_apart(), "without a window it leaps");
    }

    #[test]
    fn a_target_beside_the_ring_makes_it_step_aside() {
        let start = Instant::now();
        let mut s = stage();
        s.mood = Mood::Listening(0.);
        run(&mut s, start, 0, 1500);
        let ring = s.hover.pos.unwrap();
        s.launch(start + Duration::from_millis(1500), (ring.0 + 10., ring.1), false);
        let anchor = s.anchor.unwrap();
        assert!((anchor.0 - ring.0 - 10.).hypot(anchor.1 - ring.1) > 45.);
    }

    /// Draws a scene as raw RGBA pictures, 60 a second, to look at the arrows without a desktop.
    /// OPENDIVE_PREVIEW is the file to write, OPENDIVE_SCENE "one" or "many", OPENDIVE_BACK a picture.
    #[test]
    #[ignore = "Writes raw video for looking at"]
    fn preview() {
        use std::io::Write;
        let back = Pixmap::load_png(std::env::var("OPENDIVE_BACK").unwrap()).unwrap();
        let mut out = std::fs::File::create(std::env::var("OPENDIVE_PREVIEW").unwrap()).unwrap();
        let many = std::env::var("OPENDIVE_SCENE").is_ok_and(|s| s == "many");
        let start = Instant::now();
        let (w, h) = (back.width() as i32, back.height() as i32);
        let mut s = Stage { scale: 1.3, monitor: (0, 0, w, h), anchor: Some((w as f32 * 0.62, h as f32 * 0.42)), ..Default::default() };
        // Time, place and speed of each click.
        let clicks: &[(u64, f32, f32)] = if many {
            &[(2700, 0.289, 0.491), (3150, 0.038, 0.287), (4100, 0.259, 0.967)]
        } else {
            &[(1500, 0.136, 0.388), (3300, 0.25, 0.429), (3700, 0.289, 0.491)]
        };
        let (mut next, mut spent, mut worst) = (0, Duration::ZERO, Duration::ZERO);
        let frames = 60 * 7;
        for i in 0..frames {
            let ms = i * 1000 / 60;
            let now = start + Duration::from_micros(i * 1_000_000 / 60);
            let actions = next + usize::from(many && ms >= 3700);
            s.mood = match ms {
                0..=199 => Mood::Away,
                200..=1199 => Mood::Listening((ms as f32 / 130.).sin().abs() * 0.8),
                1200..=4999 if many => Mood::Working { planned: 1 + usize::from(ms > 1400) + usize::from(ms > 1900) + usize::from(ms > 2400), actions },
                5000..=5999 => Mood::Listening((ms as f32 / 130.).sin().abs() * 0.5),
                6000.. => Mood::Away,
                _ => Mood::Working { planned: 1, actions },
            };
            if let Some((_, x, y)) = clicks.get(next).filter(|c| ms >= c.0) {
                let (x, y) = (w as f32 * x, h as f32 * y);
                s.launch(now, (x, y), false);
                s.lead.scale = Some(1.3);
                s.lead.target(now, x as i32, y as i32, 180, true);
                next += 1;
            }
            if s.is_due(now) { s.show_action(now, Some((w as f32 * 0.212, h as f32 * 0.25))); }
            let t = Instant::now();
            let pictures = s.pictures(now);
            let took = t.elapsed();
            spent += took;
            worst = worst.max(took);
            let mut page = back.clone();
            for (x, y, frame, alpha) in pictures.into_iter().flatten() {
                let how = tiny_skia::PixmapPaint { opacity: alpha, ..Default::default() };
                page.draw_pixmap(x, y, frame.as_ref(), &how, Default::default(), None);
            }
            out.write_all(page.data()).unwrap();
        }
        println!("{:.2} ms a picture, {:.2} ms at worst", spent.as_secs_f32() * 1000. / frames as f32, worst.as_secs_f32() * 1000.);
    }
}
