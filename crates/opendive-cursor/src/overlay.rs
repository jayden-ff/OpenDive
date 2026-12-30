//! The arrow that shows where OpenDive acts.

use crate::annotate::Ink;
use crate::panel::{escape_down, pump_messages, Panel};
use anyhow::Result;
use opendive_core::SteeringHub;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use crate::flier::{self, Look, Mood, Trail};
use crate::stage::{Picture, Stage};
use crate::lens::MonitorBinding;
use tiny_skia::Pixmap;

#[derive(Debug, Clone)]
pub struct CursorState {
    pub x: i32,
    pub y: i32,
    pub label: String,
    pub visible: bool,
}

type MoodSource = Box<dyn Fn() -> Mood + Send>;

enum CursorCmd {
    GlideTo {
        x: i32,
        y: i32,
        duration_ms: u64,
        ripple: bool,
    },
    Follow(i32, i32),
    Trace(Vec<Ink>),
    Watch(MoodSource),
    Hide,
    Shutdown,
}

/// Click-through flying logo that points at what the agent uses. Status text belongs in the notch.
#[derive(Clone)]
pub struct CursorAnimator {
    tx: mpsc::Sender<CursorCmd>,
    hub: SteeringHub,
}

impl CursorAnimator {
    pub fn start(hub: SteeringHub, human_override: bool) -> Result<Self> {
        let (tx, rx) = mpsc::channel::<CursorCmd>();

        let worker = hub.clone();
        std::thread::Builder::new()
            .name("opendive-cursor-overlay".into())
            .spawn(move || {
                if let Err(e) = run_overlay_loop(rx, worker, human_override) {
                    tracing::warn!("Cursor overlay thread ended: {e:#}");
                }
            })?;

        Ok(Self { tx, hub })
    }

    /// Presentation runs independently. Never put animation on the input path.
    pub fn glide_to(
        &self,
        x: i32,
        y: i32,
        duration_ms: u64,
        _label: impl Into<String>,
        ripple: bool,
    ) -> bool {
        if self.hub.is_cancelled() || is_escape_pressed() {
            self.hub.request_cancel();
            return false;
        }
        let _ = self.tx.send(CursorCmd::GlideTo {
            x,
            y,
            duration_ms,
            ripple,
        });
        true
    }

    /// Track submitted gesture samples. The renderer coalesces them at frame rate.
    pub fn follow(&self, x: i32, y: i32) {
        let _ = self.tx.send(CursorCmd::Follow(x, y));
    }

    pub(crate) fn trace(&self, ink: Vec<Ink>) {
        let _ = self.tx.send(CursorCmd::Trace(ink));
    }

    /// Lets the logo float on screen while `mood` says that OpenDive listens or works.
    pub fn watch(&self, mood: impl Fn() -> Mood + Send + 'static) {
        let _ = self.tx.send(CursorCmd::Watch(Box::new(mood)));
    }

    pub fn hide(&self) {
        let _ = self.tx.send(CursorCmd::Hide);
    }

    pub fn shutdown(&self) {
        let _ = self.tx.send(CursorCmd::Shutdown);
    }
}

type Point = (f32, f32);

pub(crate) struct Motion {
    pub start: Instant,
    pub from: Point,
    pub to: Point,
    pub velocity: Point,
    pub duration: f32,
    pub ripple: bool,
    pub tracking: bool,
    pub initial_alpha: f32,
    /// How far the way bends to the side: as a share of the distance, and at most in pixels.
    pub bow: Point,
}

const BOW: Point = (0.07, 42.);

pub(crate) struct Sample {
    pub pos: Point,
    pub velocity: Point,
    pub pulse: f32,
    pub alpha: f32,
}

impl Motion {
    pub(crate) fn sample(&self, now: Instant) -> Sample {
        let ms = now.saturating_duration_since(self.start).as_secs_f32() * 1000.;
        let t = (ms / self.duration).min(1.);
        let (dx, dy) = (self.to.0 - self.from.0, self.to.1 - self.from.1);
        // Cubic Hermite interpolation carries momentum through a change of target.
        // The perpendicular offset and its slope both vanish at each end.
        let u = t * t * (3. - 2. * t);
        let du = 6. * t * (1. - t) / self.duration;
        let carry = t * (1. - t).powi(2) * self.duration;
        let dc = (1. - t) * (1. - 3. * t);
        let arc = if self.tracking {
            0.
        } else {
            16. * self.bow.0.min(self.bow.1 / dx.hypot(dy).max(1.))
        };
        let bend = arc * t * t * (1. - t).powi(2);
        let db = 2. * arc * t * (1. - t) * (1. - 2. * t) / self.duration;
        let (vx, vy) = self.velocity;
        let arrival = ms - self.duration;
        let fade_in = self.initial_alpha + (1. - self.initial_alpha) * (ms / 65.).min(1.);
        Sample {
            pos: (
                self.from.0 + dx * u + vx * carry - dy * bend,
                self.from.1 + dy * u + vy * carry + dx * bend,
            ),
            velocity: (dx * du + vx * dc - dy * db, dy * du + vy * dc + dx * db),
            pulse: if self.ripple {
                (arrival / 310.).clamp(0., 1.)
            } else {
                0.
            },
            alpha: fade_in * ((630. - arrival) / 175.).clamp(0., 1.),
        }
    }
}

/// Time-based presentation used by the live overlay and deterministic captures.
#[derive(Default)]
pub struct PointerMotion {
    motion: Option<Motion>,
    last: Option<(Point, Instant)>,
    ink: Vec<Ink>,
    pub(crate) trail: Trail,
    pub(crate) scale: Option<f32>,
    /// The arrow without the ring, which stays behind.
    pub(crate) alone: bool,
    /// Its place among the small arrows.
    pub(crate) member: Option<usize>,
    /// How large the arrow is at its target.
    pub(crate) size: f32,
    /// Speed, turn and size with which it left. `None` when it appears at the target.
    left: Option<(Point, f32, f32)>,
}

impl PointerMotion {
    pub fn target(&mut self, now: Instant, x: i32, y: i32, ms: u64, ripple: bool) {
        self.retarget(now, (x as f32, y as f32), ms, ripple, false);
    }

    fn retarget(&mut self, now: Instant, to: Point, ms: u64, ripple: bool, tracking: bool) {
        let current = self.sample(now);
        self.ink.clear();
        let previous = self
            .last
            .filter(|(_, at)| now.saturating_duration_since(*at) < Duration::from_secs(5));
        let from = current
            .as_ref()
            .filter(|s| s.alpha > 0.)
            .map(|s| s.pos)
            .or_else(|| previous.map(|(pt, _)| pt))
            .unwrap_or(to);
        let distance = (to.0 - from.0).hypot(to.1 - from.1);
        let duration = if distance < 1. {
            1.
        } else if tracking {
            29.
        } else {
            let base = ms.clamp(75, 340) as f32;
            (base * (0.54 + distance.sqrt() / 47.).min(1.32)).clamp(62., 360.)
        };
        let pose = self.pose(now);
        let left = self.left.take();
        let (vx, vy) = current.as_ref().map(|s| s.velocity).or(left.map(|l| l.0)).unwrap_or((0., 0.));
        // Limit overshoot when an abrupt reversal is very close to the old target.
        let gain = (distance * 1.6 / (duration * vx.hypot(vy)).max(0.001)).min(1.);
        self.motion = Some(Motion {
            start: now,
            from,
            to,
            duration,
            ripple,
            tracking,
            velocity: (vx * gain, vy * gain),
            initial_alpha: current.map_or(if left.is_some() { 1. } else { 0. }, |s| s.alpha),
            bow: BOW,
        });
        if self.alone { self.left = Some(((0., 0.), pose.0, pose.1)); }
    }

    pub fn trace(&mut self, strokes: Vec<Ink>) {
        let Some(ink) = strokes.first() else { return };
        let (x, y) = ink.sample(0.).1;
        self.target(ink.start, x, y, ink.approach.as_millis() as u64, false);
        if let Some(m) = &mut self.motion {
            m.duration = (ink.approach.as_secs_f32() * 1000.).max(1.);
        }
        self.ink = strokes;
    }

    pub(crate) fn sample(&self, now: Instant) -> Option<Sample> {
        let m = self.motion.as_ref()?;
        let count = self.ink.partition_point(|s| now >= s.start);
        if count == 0 {
            return Some(m.sample(now));
        }
        let ink = &self.ink[count - 1];
        if now < ink.start + ink.approach {
            if count == 1 {
                return Some(m.sample(now));
            }
            let (x, y) = self.ink[count - 2].sample(1.).1;
            let (tx, ty) = ink.sample(0.).1;
            let transition = Motion {
                start: ink.start,
                from: (x as f32, y as f32),
                to: (tx as f32, ty as f32),
                duration: ink.approach.as_secs_f32() * 1000.,
                velocity: (0., 0.),
                ripple: false,
                tracking: false,
                initial_alpha: 1.,
                bow: BOW,
            };
            return Some(transition.sample(now));
        }
        let (x, y) = ink.sample(ink.progress(now)).1;
        let elapsed = now.saturating_duration_since(ink.end()).as_secs_f32();
        Some(Sample {
            pos: (x as f32, y as f32),
            velocity: (0., 0.),
            pulse: 0.,
            alpha: ((0.43 - elapsed) / 0.18).clamp(0., 1.),
        })
    }

    /// The next flight starts here.
    pub(crate) fn depart_from(&mut self, pos: Point, velocity: Point, turn: f32, size: f32, now: Instant) {
        self.last = Some((pos, now));
        self.left = Some((velocity, turn, size));
    }

    pub(crate) fn destination(&self) -> Option<Point> {
        self.motion.as_ref().map(|m| m.to)
    }

    pub(crate) fn is_flying(&self) -> bool {
        self.motion.is_some()
    }

    /// Turn and size of an arrow on its own. It always strikes as drawn in the logo.
    pub(crate) fn pose(&self, now: Instant) -> (f32, f32) {
        let Some((_, turn, size)) = self.left else { return (0., 1.) };
        let Some(m) = &self.motion else { return (turn, size) };
        let t = (now.saturating_duration_since(m.start).as_secs_f32() * 1000. / m.duration).min(1.);
        let ease = |t: f32| t * t * (3. - 2. * t);
        (turn * (1. - ease((t / 0.7).min(1.))), size + (self.size - size) * ease(t))
    }

    /// Whether the target was reached and the wave after a click is over.
    pub(crate) fn has_landed(&self, now: Instant) -> bool {
        if let Some(ink) = self.ink.last() {
            return now > ink.end() + Duration::from_millis(120);
        }
        self.motion.as_ref().is_some_and(|m| {
            let rest = if m.ripple { 300. } else { 160. };
            now.saturating_duration_since(m.start).as_secs_f32() * 1000. > m.duration + rest
        })
    }

    pub fn hide(&mut self) {
        self.motion = None;
        self.ink.clear();
        self.trail.clear();
    }

    pub fn frame(&mut self, now: Instant) -> Option<(i32, i32, Pixmap, f32)> {
        let m = self.motion.as_ref()?;
        let sample = self.sample(now)?;
        if sample.alpha == 0. && now > m.start {
            self.hide();
            return None;
        }
        self.last = Some((sample.pos, now));
        self.trail.push(sample.pos, now);
        let mut look = Look::diving(sample.pulse, sample.velocity, self.scale.unwrap_or(1.));
        if self.alone {
            look.ring = false;
            (look.turn, look.size) = self.pose(now);
        }
        flier::picture(look, sample.pos, &self.trail.tail(), &[], sample.alpha)
    }
}

/// Microseconds for one picture where the screen can't say when it needs the next: 60 a second.
const PICTURE: u64 = 16_666;

/// The mouse and the voice are looked up 25 times a second, not with every frame.
fn look_around(stage: &mut Stage, looked: &mut Option<Instant>, now: Instant, mood: Option<&MoodSource>) {
    let pace = if stage.mood == Mood::Away { 90 } else { 40 };
    if looked.is_some_and(|t| now.saturating_duration_since(t) < Duration::from_millis(pace)) {
        return;
    }
    *looked = Some(now);
    // On other systems the question for the window takes too long to ask it during a flight.
    if cfg!(windows) && stage.is_glancing() { stage.window_changed(now, used_window()); }
    stage.mood = mood.map_or(Mood::Away, |m| m());
    // While listening it comes to the mouse. At work, and until every arrow is back, it stays.
    let stay = stage.hover.is_visible() && (stage.mood.is_working() || stage.is_apart());
    if stage.mood == Mood::Away || stay { return; }
    let Some((x, y)) = crate::input::cursor_pos() else { return };
    let monitor = MonitorBinding::from_physical_point(x, y);
    (stage.scale, stage.monitor) = (monitor.scale, monitor.monitor_rect);
    stage.anchor = Some(flier::beside((x as f32, y as f32), stage.monitor, stage.scale));
}

/// Where an action without a click shows: the upper middle of the window in front.
fn used_window() -> Option<Point> {
    let (_, l, t, r, b) = crate::input::foreground_window_rect()?;
    Some(((l + r) as f32 / 2., t as f32 + (b - t) as f32 * 0.38))
}

/// One window for each thing that moves. A single picture would span the whole flight.
struct Panels(Vec<(Panel, bool)>);

impl Panels {
    fn show(&mut self, pictures: Vec<Option<Picture>>) -> Result<()> {
        for (i, picture) in pictures.iter().enumerate() {
            let Some((x, y, frame, alpha)) = picture else { continue };
            while self.0.len() <= i {
                let class = if self.0.is_empty() { "OpenDiveCursorOverlayClass" } else { "OpenDiveArrowOverlayClass" };
                self.0.push((Panel::new(class, "OpenDive Cursor")?, false));
            }
            let (panel, visible) = &mut self.0[i];
            panel.present(*x, *y, frame, *alpha);
            if !std::mem::replace(visible, true) {
                panel.raise();
                panel.set_visible(true);
            }
        }
        for (i, (panel, visible)) in self.0.iter_mut().enumerate() {
            if *visible && pictures.get(i).is_none_or(Option::is_none) {
                panel.set_visible(false);
                *visible = false;
            }
        }
        Ok(())
    }
}

fn run_overlay_loop(
    rx: mpsc::Receiver<CursorCmd>,
    hub: SteeringHub,
    _human_override: bool,
) -> Result<()> {
    let mut panels = Panels(vec![(Panel::new("OpenDiveCursorOverlayClass", "OpenDive Cursor")?, false)]);
    let mut stage = Stage::default();
    stage.scale = 1.;
    let mut looked = None;
    let mut meter = crate::pace::Meter::new("arrows");
    let mut mood: Option<MoodSource> = None;
    let mut next_frame = Instant::now();
    let mut pending = None;
    'worker: loop {
        pump_messages();
        let timeout = if stage.is_moving() || pending.is_some() {
            next_frame.saturating_duration_since(Instant::now())
        } else {
            Duration::from_millis(100)
        };
        match rx.recv_timeout(timeout) {
            Err(mpsc::RecvTimeoutError::Disconnected) | Ok(CursorCmd::Shutdown) => break,
            Ok(first) => {
                for cmd in std::iter::once(first).chain(rx.try_iter().take(256)) {
                    let now = Instant::now();
                    match cmd {
                        CursorCmd::Shutdown => break 'worker,
                        CursorCmd::Watch(source) => mood = Some(source),
                        CursorCmd::Hide => {
                            stage.recall(now);
                            pending = None;
                        }
                        CursorCmd::GlideTo {
                            x,
                            y,
                            duration_ms,
                            ripple,
                        } => {
                            stage.launch(now, (x as f32, y as f32), false);
                            stage.lead.scale = Some(MonitorBinding::from_physical_point(x, y).scale);
                            stage.lead.target(now, x, y, duration_ms, ripple);
                            pending = None;
                        }
                        CursorCmd::Trace(ink) => {
                            if let Some((x, y)) = ink.first().map(|i| i.sample(0.).1) {
                                stage.launch(now, (x as f32, y as f32), true);
                            }
                            stage.lead.trace(ink);
                            pending = None;
                        }
                        CursorCmd::Follow(x, y) => pending = Some((x as f32, y as f32)),
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if stage.lead.is_flying() && is_escape_pressed() {
            hub.request_cancel();
        }
        let now = Instant::now();
        if hub.is_cancelled() {
            stage.cancel();
            pending = None;
        }
        look_around(&mut stage, &mut looked, now, mood.as_ref());
        if now < next_frame {
            continue;
        }
        if let Some(target) = pending.take() {
            stage.launch(now, target, true);
            stage.lead.retarget(now, target, 0, false, true);
        }
        if stage.is_due(now) {
            let window = used_window();
            if window.is_some() || !stage.can_wait(now) { stage.show_action(now, window); }
        }
        next_frame = now + Duration::from_micros(PICTURE);
        panels.show(stage.pictures(now))?;
        if stage.is_moving() { meter.count(); } else { meter.rest(); }
        // Whatever moves shows every picture the screen can take.
        if stage.is_moving() && crate::pace::wait_for_screen() {
            next_frame = Instant::now();
        }
    }
    Ok(())
}

#[test]
fn glide_reaches_target_before_pulse_and_fades_even_without_hide() {
    let start = Instant::now();
    let m = Motion {
        start,
        from: (10., 20.),
        to: (-600., 90.),
        duration: 180.,
        ripple: true,
        tracking: false,
        velocity: (0., 0.),
        initial_alpha: 1.,
        bow: BOW,
    };
    assert_eq!(m.sample(start).pos, m.from);
    assert_eq!(m.sample(start + Duration::from_millis(180)).pos, m.to);
    assert!(m.sample(start + Duration::from_millis(250)).pulse > 0.);
    assert_eq!(m.sample(start + Duration::from_millis(1100)).alpha, 0.);
}

fn is_escape_pressed() -> bool {
    !crate::input::is_synthetic_escape_active() && escape_down()
}

#[test]
fn pointer_preserves_position_and_momentum_when_redirected() {
    let mut p = PointerMotion::default();
    let start = Instant::now();
    p.target(start, 50, 80, 180, true);
    assert_eq!(p.motion.as_ref().unwrap().from, (50., 80.));
    let at = |ms| start + Duration::from_millis(ms);
    p.target(at(100), 320, 200, 180, false);
    let before = p.motion.as_ref().unwrap().sample(at(155));
    p.target(at(155), -730, 400, 180, true);
    let after = p.motion.as_ref().unwrap().sample(at(155));
    assert_eq!(before.pos, after.pos);
    assert_eq!(before.velocity, after.velocity);
    assert!(p.frame(at(540)).is_some());
    assert!(p.frame(at(1500)).is_none());
    p.target(at(1700), 240, 200, 100, false);
    assert_eq!(p.motion.as_ref().unwrap().from, (-730., 400.));
    p.hide();
    assert!(p.frame(at(1800)).is_none());
    p.target(at(9000), 80, 40, 0, false);
    assert_eq!(p.motion.as_ref().unwrap().from, (80., 40.));
}

#[test]
fn pen_lifts_between_marks_without_drawing_a_connector() {
    use crate::annotate::{annotation_frame, AnnotationItem};
    let line = |x| AnnotationItem::Line {
        points: vec![(x, 50), (x + 100, 50)],
        color: None,
        width: None,
    };
    let items = [line(0), line(500)];
    let start = Instant::now();
    let strokes = Ink::sequence(&items, start, 150);
    let mut pointer = PointerMotion::default();
    pointer.trace(strokes.clone());
    let between = strokes[1].start + strokes[1].approach / 2;
    let position = pointer.sample(between).unwrap().pos;
    assert!(position.0 > 100. && position.0 < 500.);
    let (x, _, pm) = annotation_frame(&items, &strokes, between).unwrap();
    assert!(x + (pm.width() as i32) < 500);
    assert_eq!(pointer.sample(strokes[1].end()).unwrap().pos, (600., 50.));
    pointer.hide();
    assert!(pointer.frame(between).is_none());
}
