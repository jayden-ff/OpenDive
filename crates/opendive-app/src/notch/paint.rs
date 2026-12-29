//! Draws the notch: the mark on the left, one line of text, the microphone and Stop on the right.
//! The detailed view adds three rows below, the reply opens as a drawer.
use super::*;
use opendive_cursor::typography::{fit, measure_text, ui_font};
use tiny_skia::{Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Stroke, Transform};

pub(super) const LINE_PX: f32 = 14.0;
pub(super) const REPLY_PX: f32 = 13.0;
/// The docked notch flares out where it meets the edge of the screen.
const FLARE: f32 = 7.0;
/// Where text starts in the compact and in the detailed view.
const TEXT_X: f32 = 49.0;
const DETAIL_X: f32 = 68.0;

pub(super) fn stop_x(width: f32) -> f32 {
    width - 25.0
}

pub(super) fn mic_x(width: f32, stop: bool) -> f32 {
    if stop { width - 52.0 } else { width - 25.0 }
}

pub(super) fn compact_hide_button_bounds(lw: f32) -> (f32, f32, f32, f32) {
    let x1 = lw - 14.0;
    let y0 = COMPACT_H as f32 + 4.0;
    (x1 - 40.0, y0, x1, y0 + 22.0)
}

fn stoppable(rows: &NotchRows<'_>) -> bool {
    rows.running || rows.listening || rows.speaking
}

fn typing(rows: &NotchRows<'_>) -> bool {
    rows.typing_active || !rows.draft.is_empty()
}

pub(super) fn pose(rows: &NotchRows<'_>, expanded: bool) -> Pose {
    if !expanded || typing(rows) {
        return Pose::Rest;
    }
    match resolve_compact_phase(rows).0 {
        CompactPhase::StartingCli => Pose::Start,
        CompactPhase::NetworkAlert => Pose::Trouble,
        CompactPhase::Speaking => Pose::Listen,
        CompactPhase::Listening if rows.listening => Pose::Listen,
        CompactPhase::Listening | CompactPhase::Done => Pose::Rest,
        CompactPhase::Thinking => Pose::Think,
        CompactPhase::Verifying => Pose::Check,
        CompactPhase::Acting => Pose::Act,
        CompactPhase::Reading | CompactPhase::Watching => Pose::Look,
    }
}

/// The line, whether its end must stay in view, and whether it is bold. Spoken words are set
/// regular, what OpenDive says about itself is bold.
pub(super) fn headline(rows: &NotchRows<'_>) -> (String, bool, bool) {
    if typing(rows) {
        return (String::new(), false, false);
    }
    if !rows.compact {
        let spoken = rows.speech.trim();
        if !spoken.is_empty() && (rows.running || rows.listening) {
            return (spoken.into(), true, false);
        }
    }
    match resolve_compact_phase(rows) {
        (CompactPhase::Speaking, _, words) if !words.is_empty() => (words, true, false),
        (_, label, _) => (label.trim().into(), false, true),
    }
}

/// The word at the end of the first row in the detailed view.
fn phase_word<'a>(rows: &'a NotchRows<'a>) -> &'a str {
    if let Some(net) = rows.network_badge.filter(|s| s.starts_with("Offline - retrying")) {
        return net;
    }
    if rows.running {
        return match rows.activity {
            Activity::StartingCli => rows.cli_startup.unwrap_or("Starting CLI…"),
            Activity::Thinking => "Thinking",
            Activity::Verifying => "Checking",
            Activity::Reading => "Reading",
            Activity::Acting => "Acting",
            Activity::Watching => "Watching",
            Activity::Idle => "Working",
        };
    }
    if let Some(label) = rows.cli_startup.or(rows.network_badge) {
        return label;
    }
    if rows.listening { "Listening" } else { "" }
}

fn correcting<'a>(rows: &'a NotchRows<'a>) -> &'a str {
    if rows.compact && rows.running && rows.listening { rows.partial } else { "" }
}

/// Room for the line in pixels.
pub(super) fn line_room(rows: &NotchRows<'_>, compact: bool, scale: f32, regular: Option<&Font>) -> f32 {
    let width = if compact { COMPACT_W } else { EXP_W } as f32;
    let right = mic_x(width, stoppable(rows)) - 16.0;
    if compact {
        let room = right - TEXT_X;
        return if correcting(rows).is_empty() { room } else { room * 0.5 } * scale;
    }
    let word = measure_text(phase_word(rows), 12.0 * scale, regular);
    (right - DETAIL_X) * scale - if word > 0. { word + 14.0 * scale } else { 0. }
}

fn colour(rgb: (u8, u8, u8), alpha: f32) -> Color {
    Color::from_rgba8(rgb.0, rgb.1, rgb.2, (255. * alpha.clamp(0., 1.)).round() as u8)
}

/// Text fades into the body of the notch, so its colour is mixed instead of made transparent.
fn on_night(rgb: (u8, u8, u8), alpha: f32) -> (u8, u8, u8) {
    let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * alpha.clamp(0., 1.)).round() as u8;
    (mix(NIGHT.0, rgb.0), mix(NIGHT.1, rgb.1), mix(NIGHT.2, rgb.2))
}

fn round(width: f32) -> Stroke {
    Stroke { width, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() }
}

struct Canvas {
    frame: Pixmap,
    scale: f32,
}

impl Canvas {
    fn fill(&mut self, path: Option<tiny_skia::Path>, colour: Color) {
        let mut paint = Paint { anti_alias: true, ..Default::default() };
        paint.set_color(colour);
        if let Some(path) = path {
            self.frame.fill_path(&path, &paint, FillRule::Winding, Transform::from_scale(self.scale, self.scale), None);
        }
    }

    fn stroke(&mut self, path: PathBuilder, width: f32, colour: Color) {
        let mut paint = Paint { anti_alias: true, ..Default::default() };
        paint.set_color(colour);
        if let Some(path) = path.finish() {
            self.frame.stroke_path(&path, &paint, &round(width), Transform::from_scale(self.scale, self.scale), None);
        }
    }

    fn text(&mut self, font: Option<&Font>, text: &str, px: f32, x: f32, baseline: f32, rgb: (u8, u8, u8), alpha: f32) {
        if let Some(font) = font.filter(|_| alpha > 0.02) {
            let at = |v: f32| (v * self.scale).round() as i32;
            let (x, y) = (at(x), at(baseline));
            draw_text(&mut self.frame, font, text, px * self.scale, x, y, on_night(rgb, alpha));
        }
    }

    fn mic(&mut self, x: f32, y: f32, on: bool, alpha: f32) {
        let ink = colour(if on { CREAM } else { DIM }, alpha);
        self.fill(rounded_rect(x - 2.4, y - 7., 4.8, 8.6, 2.4), ink);
        let mut path = PathBuilder::new();
        path.move_to(x - 4.8, y - 1.);
        path.cubic_to(x - 4.8, y + 6., x + 4.8, y + 6., x + 4.8, y - 1.);
        path.move_to(x, y + 4.3);
        path.line_to(x, y + 7.);
        if !on {
            path.move_to(x - 6., y - 6.);
            path.line_to(x + 6., y + 6.);
        }
        self.stroke(path, 1.5, ink);
    }

    fn stop(&mut self, x: f32, y: f32, hovered: bool, flashing: bool, alpha: f32) {
        let (face, sign) = if flashing || hovered { (CREAM, NIGHT) } else { ((38, 56, 62), CREAM) };
        self.fill(PathBuilder::from_circle(x, y, 10.5), colour(face, alpha));
        self.fill(rounded_rect(x - 3.4, y - 3.4, 6.8, 6.8, 1.4), colour(sign, alpha));
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_notch(
    motion: NotchMotion,
    scale: f32,
    wave: &[f32; 16],
    rows: &NotchRows<'_>,
    expanded_row: Option<usize>,
    _hovered_row: Option<usize>,
    hovered_stop: bool,
    hovered_hide: bool,
    stop_flashing: bool,
    regular: Option<&Font>,
    bold: Option<&Font>,
    mark: &Mark,
    line: &Line,
) -> Option<Pixmap> {
    let open = motion.open.value.clamp(0., 1.);
    let detail = motion.detail.value.clamp(0., 1.);
    let drawer = motion.drawer.value.max(0.);
    let (lw, lh) = (motion.width(), motion.height());
    let (w, h) = ((lw * scale).round().max(1.0), (lh * scale).round().max(1.0));
    let mut c = Canvas { frame: Pixmap::new(w as u32, h as u32)?, scale };

    let flare = FLARE * (1. - motion.lift.value.clamp(0., 1.));
    let body = notch_path(lw, lh, 15. + 3. * open + (drawer / 40.).min(1.) * 2., motion.lift.value, flare);
    c.fill(body, colour(NIGHT, 1.));

    // One centre line for everything in the first row, in every state on the way.
    let bar = lh - drawer - (EXP_BASE_H - COMPACT_H) as f32 * detail;
    let cy = bar * 0.5 + 3. * detail;
    let mark_x = lw * 0.5 * (1. - open) + (29. + 4. * detail) * open;
    mark.draw(&mut c.frame, mark_x, cy - 0.5 * (1. - open), 7.4 + 0.8 * open, scale, wave);

    let alpha = reveal(open, 0.48);
    if alpha <= 0. {
        return Some(c.frame);
    }
    let stop = stoppable(rows);
    if stop {
        c.stop(stop_x(lw), cy, hovered_stop, stop_flashing, alpha);
    }
    c.mic(mic_x(lw, stop), cy, rows.listening, alpha);

    let text_x = TEXT_X + (DETAIL_X - TEXT_X) * detail;
    let baseline = cy + 4.8;
    let room = line_room(rows, rows.compact, scale, regular);
    if typing(rows) {
        let room = (mic_x(lw, stop) - 16. - text_x) * scale;
        let (shown, ink) = match regular {
            Some(_) if rows.draft.is_empty() => ("Type a task".to_string(), DIM),
            Some(f) => (truncate_tail(rows.draft, f, LINE_PX * scale, room - 4. * scale), CREAM),
            None => (rows.draft.to_string(), CREAM),
        };
        c.text(regular, &shown, LINE_PX, text_x, baseline, ink, alpha);
        if rows.typing_active {
            // The caret breathes instead of blinking.
            let glow = 0.35 + 0.65 * (0.5 + 0.5 * (rows.seconds * std::f32::consts::TAU * 0.9).cos());
            let end = if rows.draft.is_empty() { 0. } else { measure_text(&shown, LINE_PX * scale, regular) / scale };
            c.fill(rounded_rect(text_x + end + 1., cy - 8., 1.8, 16., 0.9), colour(CREAM, alpha * glow));
        }
    } else if !line.is_empty() {
        let (_, _, is_bold) = headline(rows);
        if let Some(face) = if is_bold { bold.or(regular) } else { regular.or(bold) } {
            let reach = line.draw(&mut c.frame, face, LINE_PX * scale, text_x * scale, baseline * scale, room, CREAM, alpha, scale) / scale;
            // What is said during a task, or a short note, follows in a quieter tone.
            let live = correcting(rows);
            let (phase, _, sub) = resolve_compact_phase(rows);
            let note = if !live.is_empty() {
                live
            } else if !rows.compact || phase == CompactPhase::Speaking {
                ""
            } else if phase == CompactPhase::Done {
                rows.clock
            } else {
                sub.trim()
            };
            let start = text_x + reach + 9.;
            let left = (mic_x(lw, stop) - 16. - start) * scale;
            if let Some(f) = regular.filter(|_| !note.is_empty() && left > 30. * scale) {
                let px = 12.5 * scale;
                let shown = if live.is_empty() { fit(note, px, Some(f), left) } else { truncate_tail(note, f, px, left) };
                c.text(regular, &shown, 12.5, start, baseline, MUTED, alpha);
            }
        }
    }

    if detail > 0.45 && !rows.compact {
        rows_below(&mut c, rows, lw, reveal(detail, 0.45) * alpha, baseline, expanded_row, drawer, regular, bold);
    }

    if drawer > 10. && rows.show_compact_output && !rows.output.trim().is_empty() {
        let alpha = ((drawer - 10.) / 18.).clamp(0., 1.) * alpha;
        let top = bar;
        let (x0, y0, x1, y1) = compact_hide_button_bounds(lw);
        if hovered_hide {
            c.fill(rounded_rect(x0, y0, x1 - x0, y1 - y0, 7.), colour((38, 56, 62), alpha));
        }
        let width = measure_text("Hide", 12. * scale, regular) / scale;
        c.text(regular, "Hide", 12., (x0 + x1 - width) * 0.5, (y0 + y1) * 0.5 + 4.2, if hovered_hide { CREAM } else { DIM }, alpha);
        for (i, line) in compact_output_lines(rows.output, regular, scale).iter().enumerate() {
            let y = top + COMPACT_OUT_PAD_TOP + 12.5 + i as f32 * COMPACT_OUT_LINE_H;
            if y + 4. > lh {
                break;
            }
            c.text(regular, line, REPLY_PX, 21., y, CREAM, alpha);
        }
    }
    Some(c.frame)
}

/// Plan, action and reply. They share the left edge of the line above.
#[allow(clippy::too_many_arguments)]
fn rows_below(c: &mut Canvas, rows: &NotchRows<'_>, lw: f32, alpha: f32, baseline: f32, expanded_row: Option<usize>, drawer: f32, regular: Option<&Font>, bold: Option<&Font>) {
    let scale = c.scale;
    let word = phase_word(rows);
    if !word.is_empty() {
        let width = measure_text(word, 12. * scale, regular) / scale;
        c.text(regular, word, 12., mic_x(lw, stoppable(rows)) - 16. - width, baseline, MUTED, alpha);
    }
    let active = match rows.activity {
        _ if !rows.running => 3,
        Activity::Reading | Activity::Acting | Activity::Watching => 2,
        _ => 1,
    };
    let g = compute_row_geometry(expanded_row, drawer);
    for (i, label, content) in [(1, "Plan", rows.thinking), (2, "Action", rows.tools), (3, "Reply", rows.output)] {
        let (y0, y1) = g.row_y[i];
        let y = (y0 + y1) * 0.5 + 4.;
        let on = i == active;
        c.text(if on { bold } else { regular }, label, 12., 21., y, if on { CREAM } else { DIM }, alpha);
        let clock = if i == 3 && !content.is_empty() { rows.clock } else { "" };
        let clock_w = measure_text(clock, 12. * scale, regular) / scale;
        if !clock.is_empty() {
            c.text(regular, clock, 12., lw - 21. - clock_w, y, DIM, alpha);
        }
        let flat = content.trim().replace('\n', "  ");
        let room = lw - 21. - DETAIL_X - if clock.is_empty() { 0. } else { clock_w + 12. };
        let shown = fit(&flat, 13. * scale, regular, room * scale);
        c.text(regular, &shown, 13., DETAIL_X, y, if on { CREAM } else { MUTED }, alpha);
    }
    if let Some(row) = expanded_row.filter(|_| drawer > 6.) {
        for (i, line) in expanded_detail_lines(row, rows, regular, scale).iter().enumerate() {
            let y = g.detail_y.0 + EXPAND_PAD_TOP + 12. + i as f32 * EXPAND_LINE_H;
            if y + 3. > g.detail_y.1 {
                break;
            }
            c.text(regular, line, 12.5, 21., y, CREAM, alpha);
        }
    }
}

/// `lift` 0 hangs from the edge of the screen with a flare on each side, 1 floats as a rounded bar.
fn notch_path(w: f32, h: f32, bottom_r: f32, lift: f32, flare: f32) -> Option<tiny_skia::Path> {
    let (l, r) = (flare, w - flare);
    let top = bottom_r.min(w * 0.5).min(h * 0.5) * lift;
    let b = bottom_r.min((r - l) * 0.5).min(h - flare).min(h - top);
    // How far a cubic's handles reach for a round corner.
    let k = 0.5523;
    let mut pb = PathBuilder::new();
    if flare > 0.01 {
        pb.move_to(0., 0.);
        pb.line_to(w, 0.);
        pb.cubic_to(w - flare * k, 0., r, flare * (1. - k), r, flare.max(top));
    } else {
        pb.move_to(l + top, 0.);
        pb.line_to(r - top, 0.);
        pb.cubic_to(r - top * (1. - k), 0., r, top * (1. - k), r, top);
    }
    pb.line_to(r, h - b);
    pb.cubic_to(r, h - b * (1. - k), r - b * (1. - k), h, r - b, h);
    pb.line_to(l + b, h);
    pb.cubic_to(l + b * (1. - k), h, l, h - b * (1. - k), l, h - b);
    if flare > 0.01 {
        pb.line_to(l, flare.max(top));
        pb.cubic_to(l, flare * (1. - k), flare * k, 0., 0., 0.);
    } else {
        pb.line_to(l, top);
        pb.cubic_to(l, top * (1. - k), l + top * (1. - k), 0., l + top, 0.);
    }
    pb.close();
    pb.finish()
}

pub(super) fn rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    let r = r.min(w * 0.5).min(h * 0.5);
    let k = r * 0.4477;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - k, y, x + w, y + k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - k, x + w - k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + k, y + h, x, y + h - k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + k, x + k, y, x + r, y);
    pb.close();
    pb.finish()
}

/// A still picture in which every animation has come to rest.
pub(super) fn paint_still(motion: NotchMotion, scale: f32, wave: &[f32; 16], rows: &NotchRows<'_>, expanded_row: Option<usize>) -> Option<Pixmap> {
    let (text, follow, _) = headline(rows);
    let mut line = Line::settled(&text);
    let (regular, bold) = (ui_font(false), ui_font(true));
    let room = line_room(rows, rows.compact, scale, regular);
    line.advance(&text, follow, regular, LINE_PX * scale, room, 0., true);
    let mark = Mark::settled(pose(rows, motion.open.value > 0.01));
    paint_notch(motion, scale, wave, rows, expanded_row, None, false, false, false, regular, bold, &mark, &line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_docked_notch_flares_and_the_floating_one_is_round() {
        for (lift, flare) in [(0., FLARE), (1., 0.)] {
            for (w, h, r) in [(166., 26., 13.), (720., 240., 44.)] {
                let mut c = Canvas { frame: Pixmap::new(w as u32, h as u32).unwrap(), scale: 1. };
                c.fill(notch_path(w, h, r, lift, flare), Color::BLACK);
                let alpha = |x: f32, y: f32| c.frame.pixel(x as u32, y as u32).unwrap().alpha();
                for x in [3., w - 4.] {
                    assert_eq!(alpha(x, 0.) > 0, lift == 0.);
                }
                for x in [0., w - 1.] {
                    assert_eq!(alpha(x, h - 1.), 0);
                }
                assert_eq!(alpha(w / 2., 0.), 255);
                assert_eq!(alpha(w / 2., h - 1.), 255);
            }
        }
    }

    #[test]
    fn a_resting_notch_is_the_logo_on_a_clear_background() {
        let rows = NotchRows::default();
        let frame = paint_still(NotchMotion::default(), 2., &[0.; 16], &rows, None).unwrap();
        assert_eq!((frame.width(), frame.height()), (IDLE_W as u32 * 2, IDLE_H as u32 * 2));
        assert_eq!(frame.pixel(0, 59).unwrap().alpha(), 0);
        assert_eq!(frame.pixel(60, 0).unwrap(), colour(NIGHT, 1.).to_color_u8().premultiply());
        assert!(frame.pixels().iter().any(|p| p.red() > 200 && p.blue() < 120));
    }

    #[test]
    fn a_frame_is_cheap() {
        let rows = NotchRows { compact: true, listening: true, speaking: true, speech: "open youtube and play the newest video", ..Default::default() };
        let mut motion = NotchMotion::new(false);
        motion.advance(true, true, 0., 0., true);
        let started = Instant::now();
        for _ in 0..60 {
            paint_still(motion, 2., &[0.5; 16], &rows, None).unwrap();
        }
        println!("{:?} per frame", started.elapsed() / 60);
    }
}
