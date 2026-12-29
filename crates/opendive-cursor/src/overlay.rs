use crate::annotate::Ink;
use crate::panel::{escape_down, pump_messages, Panel};
use anyhow::Result;
use opendive_core::SteeringHub;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use crate::flier::{self, Hover, Look, Mood, Trail};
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

struct Motion {
    start: Instant,
    from: Point,
    to: Point,
    velocity: Point,
    duration: f32,
    ripple: bool,
    tracking: bool,
    initial_alpha: f32,
}

struct Sample {
    pos: Point,
    velocity: Point,
    pulse: f32,
    alpha: f32,
}

impl Motion {
    fn sample(&self, now: Instant) -> Sample {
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
            16. * 0.07f32.min(42. / dx.hypot(dy).max(1.))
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
    trail: Trail,
    /// How visible the floating logo was when it left for a target.
    start_alpha: f32,
    scale: Option<f32>,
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
        let (vx, vy) = current.as_ref().map_or((0., 0.), |s| s.velocity);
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
            initial_alpha: current.map_or(std::mem::take(&mut self.start_alpha), |s| s.alpha),
        });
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

    fn sample(&self, now: Instant) -> Option<Sample> {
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

    /// The next flight starts at the floating logo.
    fn depart_from(&mut self, pos: Point, alpha: f32, now: Instant) {
        self.last = Some((pos, now));
        self.start_alpha = alpha;
    }

    /// Whether the target was reached and the wave after a click is over.
    fn has_landed(&self, now: Instant) -> bool {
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
        let look = Look::diving(sample.pulse, sample.velocity, self.scale.unwrap_or(1.));
        let (frame, tip) = flier::draw(look, &self.trail.tail())?;
        Some((
            (sample.pos.0 - tip.0).round() as i32,
            (sample.pos.1 - tip.1).round() as i32,
            frame,
            sample.alpha,
        ))
    }
}

/// Follows the floating logo between two targets.
#[derive(Default)]
struct Float {
    hover: Hover,
    trail: Trail,
    mood: Mood,
    /// Where the last target was, and when it was used.
    rest: Option<(Point, Instant)>,
    anchor: Option<Point>,
    looked: Option<Instant>,
    scale: f32,
    monitor: (i32, i32, i32, i32),
}

impl Float {
    /// The mouse and the voice are looked up 25 times a second, not with every frame.
    fn look_around(&mut self, now: Instant, mood: Option<&MoodSource>) {
        let pace = if self.mood == Mood::Away { 90 } else { 40 };
        if self.looked.is_some_and(|t| now.saturating_duration_since(t) < Duration::from_millis(pace)) {
            return;
        }
        self.looked = Some(now);
        self.mood = mood.map_or(Mood::Away, |m| m());
        if self.mood == Mood::Away { return; }
        // At work it stays where it was last needed. While listening it comes to the mouse.
        let stay = self.rest.filter(|(_, t)| self.mood == Mood::Working && now.saturating_duration_since(*t) < Duration::from_secs(6));
        let Some(near) = stay.map(|(p, _)| p).or_else(|| crate::input::cursor_pos().map(|(x, y)| (x as f32, y as f32))) else { return };
        let monitor = MonitorBinding::from_physical_point(near.0 as i32, near.1 as i32);
        (self.scale, self.monitor) = (monitor.scale, monitor.monitor_rect);
        self.anchor = Some(flier::beside(near, self.monitor, self.scale));
    }

    fn frame(&mut self, now: Instant) -> Option<(i32, i32, Pixmap, f32)> {
        let anchor = self.anchor?;
        // It comes out of the notch at the top of the screen.
        let entry = ((self.monitor.0 + self.monitor.2) as f32 / 2., self.monitor.1 as f32 + 30. * self.scale);
        let Some((pos, look, alpha)) = self.hover.step(now, self.mood, anchor, entry, self.scale) else {
            self.trail.clear();
            return None;
        };
        self.trail.push(pos, now);
        let (frame, tip) = flier::draw(look, &self.trail.tail())?;
        Some(((pos.0 - tip.0).round() as i32, (pos.1 - tip.1).round() as i32, frame, alpha))
    }
}

fn run_overlay_loop(
    rx: mpsc::Receiver<CursorCmd>,
    hub: SteeringHub,
    _human_override: bool,
) -> Result<()> {
    let panel = Panel::new("OpenDiveCursorOverlayClass", "OpenDive Cursor")?;
    let mut pointer = PointerMotion::default();
    let mut float = Float { scale: 1., ..Default::default() };
    let mut mood: Option<MoodSource> = None;
    let mut visible = false;
    let mut next_frame = Instant::now();
    let mut pending = None;
    'worker: loop {
        pump_messages();
        let timeout = if pointer.motion.is_some() || pending.is_some() || float.hover.is_visible() {
            next_frame.saturating_duration_since(Instant::now())
        } else {
            Duration::from_millis(100)
        };
        match rx.recv_timeout(timeout) {
            Err(mpsc::RecvTimeoutError::Disconnected) | Ok(CursorCmd::Shutdown) => break,
            Ok(first) => {
                for cmd in std::iter::once(first).chain(rx.try_iter().take(256)) {
                    let now = Instant::now();
                    if matches!(cmd, CursorCmd::GlideTo { .. } | CursorCmd::Trace(_) | CursorCmd::Follow(..)) {
                        if let Some(pos) = float.hover.pos {
                            pointer.depart_from(pos, float.hover.alpha, now);
                            float.hover = Hover::default();
                            float.trail.clear();
                        }
                    }
                    match cmd {
                        CursorCmd::Shutdown => break 'worker,
                        CursorCmd::Watch(source) => mood = Some(source),
                        CursorCmd::Hide => {
                            // At work the logo goes on floating instead of blinking away.
                            if float.mood != Mood::Away {
                                hand_over(&mut pointer, &mut float, now);
                            }
                            pointer.hide();
                            pending = None;
                        }
                        CursorCmd::GlideTo {
                            x,
                            y,
                            duration_ms,
                            ripple,
                        } => {
                            pointer.scale = Some(MonitorBinding::from_physical_point(x, y).scale);
                            pointer.target(now, x, y, duration_ms, ripple);
                            pending = None;
                        }
                        CursorCmd::Trace(ink) => {
                            pointer.trace(ink);
                            pending = None;
                        }
                        CursorCmd::Follow(x, y) => pending = Some((x as f32, y as f32)),
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if pointer.motion.is_some() && is_escape_pressed() {
            hub.request_cancel();
        }
        let now = Instant::now();
        if hub.is_cancelled() {
            pointer = PointerMotion::default();
            pending = None;
        }
        float.look_around(now, mood.as_ref());
        if now < next_frame {
            continue;
        }
        let picture = if pointer.motion.is_some() || pending.is_some() {
            if let Some(target) = pending.take() {
                pointer.retarget(now, target, 0, false, true);
            }
            next_frame = now + Duration::from_micros(13_889);
            if float.mood != Mood::Away && pointer.has_landed(now) {
                hand_over(&mut pointer, &mut float, now);
                pointer.hide();
                float.frame(now)
            } else {
                pointer.frame(now)
            }
        } else {
            let picture = float.frame(now);
            // Floating in place needs no full frame rate.
            next_frame = now + Duration::from_millis(if float.hover.is_flying() { 14 } else { 33 });
            picture
        };
        match picture {
            Some((x, y, frame, alpha)) => {
                panel.present(x, y, &frame, alpha);
                if !visible {
                    panel.raise();
                    panel.set_visible(true);
                    visible = true;
                }
            }
            None if visible => {
                panel.set_visible(false);
                visible = false;
            }
            None => {}
        }
        // A flight shows every picture the screen can take.
        if (pointer.motion.is_some() || float.hover.is_flying()) && crate::pace::wait_for_screen() {
            next_frame = Instant::now();
        }
    }
    Ok(())
}

/// The logo goes on floating from where the flight is right now.
fn hand_over(pointer: &mut PointerMotion, float: &mut Float, now: Instant) {
    if let Some(sample) = pointer.sample(now).filter(|s| s.alpha > 0.) {
        float.rest = Some((sample.pos, now));
        float.looked = None;
        float.hover.take_over(sample.pos, sample.velocity, sample.alpha, now);
        float.trail.clear();
    }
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

/// Draws a short flight as pictures, to look at the logo without a desktop.
#[test]
#[ignore = "Writes pictures to the folder in OPENDIVE_PREVIEW"]
fn preview() {
    let folder = std::path::PathBuf::from(std::env::var("OPENDIVE_PREVIEW").unwrap());
    let start = Instant::now();
    let (mut pointer, mut float) = (PointerMotion::default(), Float { scale: 1., monitor: (0, 0, 640, 360), ..Default::default() });
    let far = Some(start + Duration::from_secs(60)); // never look at the real mouse
    float.looked = far;
    for i in 0..330u64 {
        let ms = i * 1000 / 50;
        let now = start + Duration::from_millis(ms);
        for (at, x, y) in [(2300, 120, 262), (3300, 470, 120), (3700, 560, 280)] {
            if ms == at {
                if let Some(pos) = float.hover.pos {
                    pointer.depart_from(pos, float.hover.alpha, now);
                    float.hover = Hover::default();
                }
                pointer.target(now, x, y, 220, true);
                float.anchor = Some(flier::beside((x as f32, y as f32), float.monitor, 1.));
            }
        }
        float.mood = match ms {
            0..=199 => Mood::Away,
            200..=2299 => Mood::Listening((ms as f32 / 130.).sin().abs() * 0.8),
            2300..=5599 => Mood::Working,
            _ => Mood::Away,
        };
        if ms < 2300 { float.anchor = Some(flier::beside((300., 200.), float.monitor, 1.)); }
        let picture = if pointer.motion.is_some() {
            if pointer.has_landed(now) {
                hand_over(&mut pointer, &mut float, now);
                float.looked = far;
                pointer.hide();
                float.frame(now)
            } else { pointer.frame(now) }
        } else { float.frame(now) };
        let mut page = Pixmap::new(640, 360).unwrap();
        page.fill(tiny_skia::Color::from_rgba8(247, 247, 245, 255));
        let mut paint = tiny_skia::Paint::default();
        paint.set_color_rgba8(24, 28, 33, 255);
        page.fill_rect(tiny_skia::Rect::from_xywh(330., 0., 310., 360.).unwrap(), &paint, Default::default(), None);
        paint.set_color_rgba8(90, 130, 220, 255);
        for (x, y) in [(120., 262.), (470., 120.), (560., 280.)] {
            page.fill_rect(tiny_skia::Rect::from_xywh(x - 34., y - 11., 68., 22.).unwrap(), &paint, Default::default(), None);
        }
        if let Some((x, y, frame, alpha)) = picture {
            let how = tiny_skia::PixmapPaint { opacity: alpha, ..Default::default() };
            page.draw_pixmap(x, y, frame.as_ref(), &how, Default::default(), None);
        }
        page.save_png(folder.join(format!("{i:03}.png"))).unwrap();
    }
}
