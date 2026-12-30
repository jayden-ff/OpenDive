//! The small panel on top of the screen and the tray icon.

use anyhow::{anyhow, Result};
use opendive_agent::{AgentHarness, harness::{Activity, LiveStatus}};
use opendive_core::{AppConfig, NotchMode, SteeringHub};
use opendive_voice::VoiceEngine;
use fontdue::Font;
use opendive_cursor::typography::{ui_font, char_advance, draw_text};
use parking_lot::RwLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tiny_skia::Pixmap;
mod line;
mod mark;
mod paint;
use line::Line;
use mark::{Mark, Pose};
use paint::{paint_still, compact_hide_button_bounds, headline, line_room, mic_x, paint_notch, pose, stop_x, REPLY_PX};
#[cfg(windows)]
#[path = "notch/windows.rs"]
mod platform;
#[cfg(target_os = "macos")]
#[path = "notch/macos.rs"]
mod platform;
#[cfg(target_os = "linux")]
#[path = "notch/linux.rs"]
mod platform;

#[cfg(unix)]
pub use platform::attach;
#[cfg(target_os = "linux")]
pub use platform::control;
pub use platform::{rebind, registered, release_shortcut, wake};
use platform::{ensure_timer, escape_down, hide, present, run_notch_window, Window};

// The colours of the logo. Cream is what you say, orange is what OpenDive does. Nothing else is
// orange, so one look at the notch tells whether something is happening on the computer.
const NIGHT: (u8, u8, u8) = (15, 27, 31);
const CREAM: (u8, u8, u8) = (245, 241, 230);
const MUTED: (u8, u8, u8) = (169, 184, 182);
const DIM: (u8, u8, u8) = (126, 146, 146);
const ORANGE: (u8, u8, u8) = (255, 107, 53);
const WARN: (u8, u8, u8) = (245, 197, 88);

/// Notch dimensions in points.
const IDLE_W: i32 = 60;
const FLOATING_GAP: f32 = 10.0;
const IDLE_H: i32 = 30;
const COMPACT_W: i32 = 342;
const COMPACT_H: i32 = 36;
const COMPACT_OUT_PAD_TOP: f32 = 7.0;
const COMPACT_OUT_LINE_H: f32 = 18.0;
const COMPACT_OUT_PAD_BOT: f32 = 12.0;
const COMPACT_OUT_MAX_LINES: usize = 5;
const EXP_W: i32 = 492;
const EXP_BASE_H: i32 = 114;
const ROW1_Y0: f32 = 6.0;
const ROW1_H: f32 = 28.0;
const ROW_H: f32 = 24.0;
const EXPAND_PAD_TOP: f32 = 4.0;
const EXPAND_LINE_H: f32 = 15.5;
const EXPAND_PAD_BOT: f32 = 10.0;
const MAX_EXPAND_LINES: usize = 7;

/// Keep notch gently visible for 14s after OpenDive finishes answering so the user can read Output!
const OUTPUT_HOLD_SECS: u64 = 14;

static LENS_REV: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
/// Whether the tray icon is up. Without it, a window hidden to the tray could not be reopened.
static TRAY_READY: AtomicBool = AtomicBool::new(false);

pub fn tray_ready() -> bool {
    TRAY_READY.load(Ordering::Acquire)
}

pub struct NotchShared {
    pub harness: AgentHarness,
    pub voice: VoiceEngine,
    pub hub: SteeringHub,
    pub config: Arc<RwLock<AppConfig>>,
    pub open_companion: Arc<AtomicBool>,
    pub quit: Arc<AtomicBool>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TrayCommand {
    Open,
    Quit,
}

impl TrayCommand {
    /// Menu item identifier. Windows reports 0 when the menu is dismissed.
    fn id(self) -> usize {
        match self {
            TrayCommand::Open => 1,
            TrayCommand::Quit => 2,
        }
    }

    fn from_id(id: usize) -> Option<Self> {
        [TrayCommand::Open, TrayCommand::Quit].into_iter().find(|c| c.id() == id)
    }

    /// Hands the request to the companion, which owns the app window and the exit path.
    fn signal(self, open_companion: &AtomicBool, quit: &AtomicBool) {
        match self {
            TrayCommand::Open => open_companion.store(true, Ordering::SeqCst),
            TrayCommand::Quit => quit.store(true, Ordering::SeqCst),
        }
    }
}

#[derive(Clone, Copy, Default)]
struct NotchRows<'a> {
    flash: Option<(&'a str, f32)>,
    activity: Activity,
    clock: &'a str,
    seconds: f32,
    speech: &'a str,
    partial: &'a str,
    thinking: &'a str,
    tools: &'a str,
    tool_history: &'a [String],
    output: &'a str,
    show_compact_output: bool,
    network_badge: Option<&'a str>,
    cli_startup: Option<&'a str>,
    speaking: bool,
    compact: bool,
    running: bool,
    listening: bool,
    typing_active: bool,
    draft: &'a str,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum NotchHit {
    Idle,
    None,
    Stop,
    Mic,
    TypeBox,
    HideOutput,
    ToggleMode,
}

#[derive(Clone, Copy, Default)]
struct RowGeometry {
    row_y: [(f32, f32); 4],
    detail_y: (f32, f32),
    total_h: f32,
}

#[derive(Clone, Copy, Default)]
struct Spring {
    value: f32,
    velocity: f32,
}

impl Spring {
    // Exact critically damped solution. Retarget without resetting the current velocity.
    fn advance(&mut self, target: f32, dt: f32, reduced: bool) -> bool {
        let rate = std::f32::consts::TAU / 0.31;
        let decay = (-rate * dt).exp();
        let offset = self.value - target;
        let slope = self.velocity + rate * offset;
        self.value = target + (offset + slope * dt) * decay;
        self.velocity = (self.velocity - rate * slope * dt) * decay;
        if reduced || ((self.value - target).abs() < 0.0005 && self.velocity.abs() < 0.01) {
            self.value = target;
            self.velocity = 0.;
            return true;
        }
        false
    }
}

#[derive(Clone, Copy, Default)]
struct NotchMotion {
    open: Spring,
    detail: Spring,
    drawer: Spring,
    lift: Spring,
    pressed: bool,
}

impl NotchMotion {
    fn new(floating: bool) -> Self {
        let lift = Spring { value: if floating { 1. } else { 0. }, velocity: 0. };
        Self { lift, ..Self::default() }
    }

    fn advance(&mut self, expanded: bool, compact: bool, extra: f32, dt: f32, reduced: bool) -> bool {
        // A held idle notch grows by about 22 x 3 points, below the content reveal.
        // Release retargets these same springs so even a quick tap carries its velocity.
        let (open_target, detail_target) = match (expanded, compact, self.pressed) {
            (false, _, true) => (0.062, 0.033),
            (false, _, false) => (0., 0.),
            (true, true, true) => (1., 0.06),
            (true, true, false) => (1., 0.),
            (true, false, _) => (1., 1.),
        };
        let open = self.open.advance(open_target, dt, reduced);
        let detail = self.detail.advance(detail_target, dt, reduced);
        let drawer = self.drawer.advance(extra, dt, reduced);
        open && detail && drawer
    }

    // Detailed mode extends the compact shell. Both contributions decay on collapse.
    fn width(self) -> f32 {
        IDLE_W as f32 + (COMPACT_W - IDLE_W) as f32 * self.open.value
            + (EXP_W - COMPACT_W) as f32 * self.detail.value
    }

    fn height(self) -> f32 {
        IDLE_H as f32 + (COMPACT_H - IDLE_H) as f32 * self.open.value
            + (EXP_BASE_H - COMPACT_H) as f32 * self.detail.value + self.drawer.value
    }

    #[cfg(any(target_os = "macos", test))]
    fn moving(self) -> bool {
        self.open.velocity != 0. || self.detail.velocity != 0. || self.drawer.velocity != 0.
            || self.lift.velocity != 0.
    }
}

struct NotchWindowState {
    shared: Arc<NotchShared>,
    font_bold: Option<&'static Font>,
    font_reg: Option<&'static Font>,
    expanded: bool,
    motion: NotchMotion,
    press_origin: Option<NotchHit>,
    expanded_row: Option<usize>,
    hovered_row: Option<usize>,
    hovered_stop: bool,
    hovered_hide: bool,
    tracking_mouse: bool,
    dismissed_output_at: Option<Instant>,
    animation_origin: Instant,
    mic_until: Option<Instant>,
    last_tick: Instant,
    scale: f32,
    wave: [f32; 16],
    mark: Mark,
    line: Line,
    timer_running: bool,
    stop_flash_until: Option<Instant>,
    typing_active: bool,
    draft: String,
    text_session: u64,
    /// When the reply last written on the screen was published.
    #[cfg(unix)]
    caption: Option<Instant>,
    /// How much of an unfinished answer has been sent to the screen.
    #[cfg(unix)]
    drafted: usize,
}

static NOTCH_STATE: OnceLock<Arc<parking_lot::Mutex<Option<NotchWindowState>>>> = OnceLock::new();

fn state_slot() -> &'static Arc<parking_lot::Mutex<Option<NotchWindowState>>> {
    NOTCH_STATE.get_or_init(|| Arc::new(parking_lot::Mutex::new(None)))
}

/// Spawns the native MacBook Pro–style Dynamic Notch overlay on a dedicated UI thread.
/// Uses zero idle CPU/GPU when collapsed and idle.
pub fn spawn_dynamic_notch(shared: Arc<NotchShared>) -> Result<()> {
    *state_slot().lock() = Some(NotchWindowState {
        shared: Arc::clone(&shared),
        font_bold: ui_font(true),
        font_reg: ui_font(false),
        expanded: false,
        motion: NotchMotion::new(shared.config.read().floating_notch),
        press_origin: None,
        expanded_row: None,
        hovered_row: None,
        hovered_stop: false,
        hovered_hide: false,
        tracking_mouse: false,
        dismissed_output_at: None,
        animation_origin: Instant::now(),
        mic_until: None,
        last_tick: Instant::now(),
        scale: 1.0,
        wave: [0.0; 16],
        mark: Mark::default(),
        line: Line::default(),
        timer_running: false,
        stop_flash_until: None,
        typing_active: false,
        draft: String::new(),
        text_session: opendive_voice::next_session(),
        #[cfg(unix)]
        caption: None,
        #[cfg(unix)]
        drafted: 0,
    });

    std::thread::Builder::new()
        .name("opendive-dynamic-notch".into())
        .spawn(move || {
            if let Err(e) = run_notch_window(shared) {
                tracing::warn!("Dynamic Notch thread exited: {e:#}");
            }
        })?;
    Ok(())
}

fn start_animation(hwnd: Window, st: &mut NotchWindowState) {
    if !st.timer_running {
        st.last_tick = Instant::now();
        ensure_timer(hwnd, st, true);
    }
}

fn toggle_mic(hwnd: Window) {
    if let Some(st) = state_slot().lock().as_mut() {
        let on = st.shared.voice.toggle_listening();
        st.mic_until = Some(Instant::now() + Duration::from_millis(1400));
        if on {
            // DIVE2 §1: Trigger concurrent UIA, readiness, and network preparation on mic activation!
            st.shared.hub.send(opendive_core::SteerEvent::prepare_session(""));
        } else {
            st.expanded_row = None;
        }
        start_animation(hwnd, st);
    }
}

fn trigger_dive_lens_point(hwnd: Window) {
    let Some((x, y)) = opendive_cursor::cursor_pos() else { return };
    if let Some(st) = state_slot().lock().as_mut() {
        let rev = LENS_REV.fetch_add(1, Ordering::Relaxed);
        let sel = st.shared.harness.lens.append_gesture(
            opendive_cursor::LensGesture::Point { x, y },
            opendive_cursor::LensMode::ShowMe,
            rev,
        );
        let _ = sel.show_preview();
        st.shared
            .harness
            .set_status_text("Dive Lens pinned · ask or act (Esc to clear)");
        st.shared
            .hub
            .send(opendive_core::SteerEvent::prepare_session(""));
        if !st.shared.voice.is_listening() && st.shared.voice.ui_state().ready {
            st.shared.voice.start_listening();
        }
        start_animation(hwnd, st);
    }
}

fn toggle_notch_mode(hwnd: Window) {
    let mut guard = state_slot().lock();
    let Some(st) = guard.as_mut() else { return };
    let next_mode = {
        let mut cfg = st.shared.config.write();
        cfg.notch_mode = cfg.notch_mode.toggled();
        let _ = cfg.save();
        cfg.notch_mode
    };
    if next_mode == NotchMode::Compact {
        st.expanded_row = None;
    }
    start_animation(hwnd, st);
    drop(guard);
    render_and_present(hwnd);
}

fn is_effective_compact(st: &NotchWindowState, running: bool, listening: bool, output_fresh: bool, cli_booting: bool) -> bool {
    let pref_compact = st.shared.config.read().notch_mode == NotchMode::Compact;
    // Always use the sleek compact pill for passive background CLI cold-starts when idle!
    st.typing_active || !st.draft.is_empty() || pref_compact || (cli_booting && !running && !listening && !output_fresh)
}

/// The agent's status as the notch shows it. A reply written on the screen doesn't hold the notch open.
fn live_status(st: &NotchWindowState) -> LiveStatus {
    let mut live = st.shared.harness.status();
    if st.shared.config.read().shows_answers_on_screen() {
        live.output_updated_at = None;
    }
    live
}

/// Writes each reply on the screen as it arrives, and clears it when the next task starts.
#[cfg(unix)]
fn update_caption(st: &mut NotchWindowState) {
    let live = st.shared.harness.status();
    let on = st.shared.config.read().shows_answers_on_screen();
    let draft = live.draft_text.trim();
    if on && !draft.is_empty() {
        if draft.len() != st.drafted {
            st.drafted = draft.len();
            opendive_cursor::stream_caption(draft);
        }
        return;
    }
    let text = live.output_text.trim();
    let latest = live.output_updated_at.filter(|_| on && !text.is_empty() && !live.output_quiet);
    if latest == st.caption && st.drafted == 0 {
        return;
    }
    // A draft that ends without a new reply was withdrawn, so it is cleared.
    let new = latest.filter(|_| latest != st.caption);
    (st.caption, st.drafted) = (latest, 0);
    match new {
        Some(_) => opendive_cursor::show_caption(text, opendive_cursor::reading_time(text)),
        None => opendive_cursor::clear_caption(),
    }
}

/// Returns whether the agent's latest output should be shown in the compact output drawer.
/// Stays visible once emitted until the user clicks Hide (or Stop); any newer output automatically
/// replaces an unhidden one or re-expands the notch height when previously hidden.
/// Never pops open for user-triggered cancel notices (`"Cancelled by user."`).
fn is_compact_output_visible(
    output_text: &str,
    output_updated_at: Option<Instant>,
    dismissed_output_at: Option<Instant>,
) -> bool {
    let trimmed = output_text.trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("Cancelled by user.")
        || trimmed.eq_ignore_ascii_case("Stopped by user.")
    {
        return false;
    }
    output_updated_at.is_some_and(|at| dismissed_output_at != Some(at))
}

fn compact_output_lines(output: &str, font: Option<&Font>, scale: f32) -> Vec<String> {
    let trimmed = output.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let max_w = (COMPACT_W as f32 - 92.0) * scale;
    let px = REPLY_PX * scale;
    wrap_text_lines(trimmed, font, px, max_w, COMPACT_OUT_MAX_LINES)
}

fn compact_output_target_h(output: &str, show: bool, font: Option<&Font>, scale: f32) -> f32 {
    if !show {
        return 0.0;
    }
    let lines = compact_output_lines(output, font, scale);
    if lines.is_empty() {
        return 0.0;
    }
    let n = lines.len().clamp(1, COMPACT_OUT_MAX_LINES) as f32;
    (COMPACT_OUT_PAD_TOP + n * COMPACT_OUT_LINE_H + COMPACT_OUT_PAD_BOT).max(34.0)
}

fn stop_icon_bounds(motion: NotchMotion, compact: bool) -> (f32, f32, f32, f32) {
    let w = motion.width();
    if compact {
        let cx = stop_x(w);
        let cy = (motion.height() - motion.drawer.value) * 0.5;
        return (cx - 17.0, cy - 17.0, cx + 17.0, cy + 17.0);
    }
    // Compact 24x24 circular stop icon button on top-right (Row 1), with generous click target
    let cx = stop_x(w);
    let cy = ROW1_Y0 + ROW1_H * 0.5;
    (cx - 20.0, cy - 17.0, cx + 20.0, cy + 17.0)
}

fn compute_row_geometry(expanded_row: Option<usize>, extra_h: f32) -> RowGeometry {
    let mut g = RowGeometry::default();
    let mut y = ROW1_Y0;
    for r in 0..4 {
        let rh = if r == 0 { ROW1_H } else { ROW_H };
        g.row_y[r] = (y, y + rh);
        y += rh;
        if expanded_row == Some(r) && extra_h > 1.0 {
            g.detail_y = (y, y + extra_h);
            y += extra_h;
        }
    }
    g.total_h = (EXP_BASE_H as f32) + extra_h;
    g
}

fn hit_test_expanded(st: &NotchWindowState, client_x: i32, client_y: i32) -> NotchHit {
    if st.motion.open.value < 0.75 {
        return NotchHit::None;
    }
    let live = live_status(st);
    let listening = st.shared.voice.is_listening();
    let active_provider = st.shared.config.read().provider.clone();
    let cli_booting = st
        .shared
        .harness
        .providers
        .startup_status_for(&active_provider)
        .is_some()
        || live.activity == Activity::StartingCli;
    let compact_out = is_compact_output_visible(
        &live.output_text,
        live.output_updated_at,
        st.dismissed_output_at,
    );
    let detailed_out = live.output_updated_at.is_some_and(|at| {
        st.dismissed_output_at != Some(at)
            && !live.output_text.trim().is_empty()
            && at.elapsed() < Duration::from_secs(OUTPUT_HOLD_SECS)
    });
    let compact = is_effective_compact(
        st,
        live.running,
        listening,
        compact_out || detailed_out,
        cli_booting,
    );
    let lx = client_x as f32 / st.scale.max(0.5);
    let ly = client_y as f32 / st.scale.max(0.5);
    // Always show / hit-test the Stop kill-switch button whenever a task is running OR mic is listening!
    if live.running || listening {
        let (sx0, sy0, sx1, sy1) = stop_icon_bounds(st.motion, compact);
        if lx >= sx0 && lx <= sx1 && ly >= sy0 && ly <= sy1 {
            return NotchHit::Stop;
        }
    }
    if compact {
        let lw = st.motion.width();
        let total_h = st.motion.height();
        if compact_out && st.motion.drawer.value > 12.0 {
            let (hx0, hy0, hx1, hy1) = compact_hide_button_bounds(lw);
            if lx >= hx0 - 4.0 && lx <= hx1 + 4.0 && ly >= hy0 - 3.0 && ly <= hy1 + 4.0 {
                return NotchHit::HideOutput;
            }
        }
        if lx >= 0.0 && lx <= lw && ly >= 0.0 && ly <= total_h {
            if ly <= COMPACT_H as f32 {
                let stop_active = live.running || listening;
                let mic_cx = mic_x(lw, stop_active);
                if (lx - mic_cx).abs() <= 13.0 {
                    return NotchHit::Mic;
                }
                return if cfg!(windows) { NotchHit::TypeBox } else { NotchHit::ToggleMode };
            }
            return NotchHit::ToggleMode;
        }
        return NotchHit::None;
    }
    let g = compute_row_geometry(st.expanded_row, st.motion.drawer.value);
    if lx >= 0.0 && lx <= EXP_W as f32 && ly >= 0.0 && ly <= g.total_h {
        return NotchHit::ToggleMode;
    }
    NotchHit::None
}

fn update_hover(st: &mut NotchWindowState, client_x: i32, client_y: i32) {
    if !st.expanded {
        st.hovered_row = None;
        st.hovered_stop = false;
        st.hovered_hide = false;
        return;
    }
    let hit = hit_test_expanded(st, client_x, client_y);
    st.hovered_stop = hit == NotchHit::Stop;
    st.hovered_hide = hit == NotchHit::HideOutput;
    st.hovered_row = (hit == NotchHit::ToggleMode).then_some(0);
}

fn inside_notch(st: &NotchWindowState, x: i32, y: i32) -> bool {
    x >= 0 && y >= 0 && x < (st.motion.width() * st.scale).round() as i32
        && y < (st.motion.height() * st.scale).round() as i32
}

fn drag_preview(hwnd: Window, st: &mut NotchWindowState, inside: bool) {
    if st.press_origin.is_some() && st.motion.pressed != inside {
        st.motion.pressed = inside;
        start_animation(hwnd, st);
    }
}

#[derive(Clone, Copy)]
enum ButtonPhase { Down, Up, Cancel }

// Stop and Hide act immediately. A release can only activate the original target.
fn press_action(origin: &mut Option<NotchHit>, phase: ButtonPhase, hit: NotchHit) -> NotchHit {
    match phase {
        ButtonPhase::Down => {
            *origin = matches!(hit, NotchHit::Idle | NotchHit::ToggleMode).then_some(hit);
            if origin.is_some() { NotchHit::None } else { hit }
        }
        ButtonPhase::Up => origin.take().filter(|old| *old == hit).unwrap_or(NotchHit::None),
        ButtonPhase::Cancel => {
            *origin = None;
            NotchHit::None
        }
    }
}

fn notch_button(hwnd: Window, phase: ButtonPhase, x: i32, y: i32) {
    let mut guard = state_slot().lock();
    let Some(st) = guard.as_mut() else { return };
    let hit = if matches!(phase, ButtonPhase::Cancel) || !inside_notch(st, x, y) {
        NotchHit::None
    } else if st.expanded {
        hit_test_expanded(st, x, y)
    } else {
        NotchHit::Idle
    };
    let action = press_action(&mut st.press_origin, phase, hit);
    if st.motion.pressed != st.press_origin.is_some() {
        st.motion.pressed = st.press_origin.is_some();
        start_animation(hwnd, st);
    }
    match action {
        NotchHit::Idle => {
            if cfg!(windows) {
                st.typing_active = true;
                st.expanded = true;
                start_animation(hwnd, st);
                drop(guard);
                #[cfg(windows)]
                platform::activate_focus(hwnd);
                render_and_present(hwnd);
            } else {
                drop(guard);
                toggle_mic(hwnd);
            }
        }
        NotchHit::Mic => {
            drop(guard);
            toggle_mic(hwnd);
        }
        NotchHit::TypeBox => {
            st.typing_active = true;
            st.expanded = true;
            start_animation(hwnd, st);
            drop(guard);
            #[cfg(windows)]
            platform::activate_focus(hwnd);
            render_and_present(hwnd);
        }
        NotchHit::Stop => {
            let live = live_status(st);
            let _ = opendive_cursor::emergency_release_all_inputs();
            st.shared.hub.request_cancel();
            st.shared.voice.stop_listening();
            st.shared.harness.lens.clear();
            st.expanded_row = None;
            st.hovered_stop = false;
            st.dismissed_output_at = live.output_updated_at;
            if live.running {
                st.shared.harness.set_status_text("Stopping…");
            }
            st.stop_flash_until = Some(Instant::now() + Duration::from_millis(240));
            start_animation(hwnd, st);
            drop(guard);
            render_and_present(hwnd);
        }
        NotchHit::HideOutput => {
            let live = live_status(st);
            st.dismissed_output_at = live.output_updated_at;
            st.hovered_hide = false;
            start_animation(hwnd, st);
            drop(guard);
            render_and_present(hwnd);
        }
        NotchHit::ToggleMode => {
            let live = live_status(st);
            let listening = st.shared.voice.is_listening();
            let has_out = is_compact_output_visible(
                &live.output_text,
                live.output_updated_at,
                st.dismissed_output_at,
            );
            // If only passively showing first-time CLI boot while idle, clicking starts mic
            if !live.running && !listening && !has_out {
                drop(guard);
                toggle_mic(hwnd);
                return;
            }
            // Click toggles cleanly between Compact and Full Original Detailed Notch!
            {
                let mut cfg = st.shared.config.write();
                cfg.notch_mode = cfg.notch_mode.toggled();
                let _ = cfg.save();
            }
            st.expanded_row = None;
            st.hovered_hide = false;
            start_animation(hwnd, st);
            drop(guard);
            render_and_present(hwnd);
        }
        NotchHit::None => {}
    }
}

#[cfg(windows)]
pub(super) fn handle_notch_char(hwnd: Window, ch: char) {
    let mut guard = state_slot().lock();
    let Some(st) = guard.as_mut() else { return };
    if !st.typing_active {
        return;
    }
    match ch {
        '\r' | '\n' => {
            let text = st.draft.trim().to_string();
            st.draft.clear();
            st.typing_active = false;
            let hub = st.shared.hub.clone();
            let session = st.text_session;
            st.text_session = opendive_voice::next_session();
            start_animation(hwnd, st);
            drop(guard);
            platform::deactivate_focus(hwnd);
            if !text.is_empty() {
                if let Some(commands) = opendive_core::app_command::parse(&text) {
                    hub.send_app_commands(&commands);
                } else {
                    let words = text.split_whitespace().count();
                    hub.send(opendive_core::SteerEvent::text_final(text, words).in_session(session));
                }
            }
            render_and_present(hwnd);
        }
        '\x08' => {
            st.draft.pop();
            st.last_tick = Instant::now();
            drop(guard);
            render_and_present(hwnd);
        }
        '\x1b' => {
            if !st.draft.is_empty() {
                st.draft.clear();
            } else {
                st.typing_active = false;
                start_animation(hwnd, st);
                drop(guard);
                platform::deactivate_focus(hwnd);
                render_and_present(hwnd);
                return;
            }
            st.last_tick = Instant::now();
            drop(guard);
            render_and_present(hwnd);
        }
        c if !c.is_control() => {
            st.draft.push(c);
            st.last_tick = Instant::now();
            drop(guard);
            render_and_present(hwnd);
        }
        _ => {}
    }
}

#[cfg(windows)]
pub(super) fn handle_notch_kill_focus(hwnd: Window) {
    let mut guard = state_slot().lock();
    let Some(st) = guard.as_mut() else { return };
    if st.typing_active {
        st.typing_active = false;
        start_animation(hwnd, st);
        drop(guard);
        render_and_present(hwnd);
    }
}

#[test]
fn release_requires_a_matching_press_and_controls_fire_once() {
    use ButtonPhase::*;
    use NotchHit::{Idle, ToggleMode, Stop, HideOutput};
    let mut origin = None;
    for target in [Idle, ToggleMode] {
        assert_eq!(press_action(&mut origin, Down, target), NotchHit::None);
        assert_eq!(origin, Some(target));
        assert_eq!(press_action(&mut origin, Up, target), target);
        assert_eq!(press_action(&mut origin, Up, target), NotchHit::None);
        for other in [NotchHit::None, Stop, HideOutput] {
            press_action(&mut origin, Down, target);
            assert_eq!(press_action(&mut origin, Up, other), NotchHit::None);
        }
        press_action(&mut origin, Down, target);
        press_action(&mut origin, Cancel, target);
        assert_eq!(press_action(&mut origin, Up, target), NotchHit::None);
    }
    for control in [Stop, HideOutput] {
        assert_eq!(press_action(&mut origin, Down, control), control);
        assert_eq!(press_action(&mut origin, Up, control), NotchHit::None);
    }
}

fn expanded_detail_lines(
    row_idx: usize,
    rows: &NotchRows<'_>,
    font: Option<&Font>,
    scale: f32,
) -> Vec<String> {
    let max_w = (EXP_W as f32 - 36.0) * scale;
    let font_px = 11.5 * scale;
    let source = match row_idx {
        0 => rows.speech.to_string(),
        1 => rows.thinking.to_string(),
        2 => {
            if rows.tool_history.is_empty() {
                rows.tools.to_string()
            } else {
                rows.tool_history
                    .iter()
                    .rev()
                    .take(MAX_EXPAND_LINES)
                    .rev()
                    .map(|item| format!("· {}", item))
                    .collect::<Vec<_>>()
                    .join("\n")
            }
        }
        _ => rows.output.to_string(),
    };
    let trimmed = source.trim();
    if trimmed.is_empty() {
        return vec!["(empty)".to_string()];
    }
    wrap_text_lines(trimmed, font, font_px, max_w, MAX_EXPAND_LINES)
}

fn target_extra_height(
    expanded_row: Option<usize>,
    rows: &NotchRows<'_>,
    font: Option<&Font>,
    scale: f32,
) -> f32 {
    let Some(r) = expanded_row else {
        return 0.0;
    };
    let lines = expanded_detail_lines(r, rows, font, scale);
    let n = lines.len().clamp(1, MAX_EXPAND_LINES) as f32;
    EXPAND_PAD_TOP + n * EXPAND_LINE_H + EXPAND_PAD_BOT
}

fn reveal(progress: f32, start: f32) -> f32 {
    let t = ((progress - start) / (1. - start)).clamp(0., 1.);
    t * t * (3. - 2. * t)
}

fn tick_notch_animation(hwnd: Window) {
    {
        let mut guard = state_slot().lock();
        let Some(st) = guard.as_mut() else { return };
        let dt = st.last_tick.elapsed().as_secs_f32().min(0.05);
        st.last_tick = Instant::now();
        let voice = st.shared.voice.ui_state();
        #[cfg(unix)]
        update_caption(st);
        let live = live_status(st);
        if live.running
            && !opendive_cursor::is_synthetic_escape_active()
            && escape_down()
        {
            let _ = opendive_cursor::emergency_release_all_inputs();
            st.shared.harness.lens.clear();
            st.shared.hub.request_cancel();
        }
        let listening = st.shared.voice.is_listening();
        let active_provider = st.shared.config.read().provider.clone();
        let cli_startup = st
            .shared
            .harness
            .providers
            .startup_status_for(&active_provider);
        let cli_booting = cli_startup.is_some() || live.activity == Activity::StartingCli;
        let compact_output_visible = is_compact_output_visible(
            &live.output_text,
            live.output_updated_at,
            st.dismissed_output_at,
        );
        let detailed_output_fresh = live.output_updated_at.is_some_and(|at| {
            st.dismissed_output_at != Some(at)
                && !live.output_text.trim().is_empty()
                && at.elapsed() < Duration::from_secs(OUTPUT_HOLD_SECS)
        });
        let pref_compact = st.shared.config.read().notch_mode == NotchMode::Compact;
        let output_active = if pref_compact {
            compact_output_visible
        } else {
            detailed_output_fresh
        };
        let compact = is_effective_compact(st, live.running, listening, output_active, cli_booting);
        #[cfg(target_os = "linux")]
        let speaking = listening && voice.last_voice_frame.is_some_and(|t| t.elapsed() < Duration::from_millis(250));
        #[cfg(not(target_os = "linux"))]
        let speaking = listening
            && (!voice.partial_transcript.trim().is_empty()
                || voice.rms_level > 0.014
                || st.wave.iter().any(|&v| v > 0.18));
        let mic_feedback = st.mic_until.is_some_and(|end| Instant::now() < end);
        let typing = st.typing_active || !st.draft.is_empty();
        st.expanded = typing || mic_feedback || listening || live.running || output_active || cli_booting || st.expanded_row.is_some();
        let speech_str = resolve_speech_text(&voice, &live, st.stop_flash_until);
        let rows = NotchRows {
            speech: &speech_str,
            flash: None,
            activity: live.activity,
            clock: &live.output_clock,
            seconds: st.animation_origin.elapsed().as_secs_f32() % 60.0,
            thinking: &live.thinking_text,
            tools: &live.tool_text,
            tool_history: &live.tool_history,
            output: &live.output_text,
            show_compact_output: compact && compact_output_visible,
            partial: voice.partial_transcript.trim(),
            network_badge: live.offline_retry.as_deref().or(live.network_badge.as_deref()),
            cli_startup: cli_startup.as_deref(),
            speaking,
            compact,
            running: live.running,
            listening,
            typing_active: st.typing_active,
            draft: &st.draft,
        };
        let target_extra = if !st.expanded {
            0.0
        } else if compact {
            compact_output_target_h(&live.output_text, compact_output_visible, st.font_reg, st.scale)
        } else {
            target_extra_height(st.expanded_row, &rows, st.font_reg, st.scale)
        };
        #[cfg(not(target_os = "linux"))]
        let reduced = platform::REDUCE_MOTION.load(Ordering::Relaxed);
        #[cfg(target_os = "linux")]
        let reduced = false;
        let lift_target = if st.shared.config.read().floating_notch { 1. } else { 0. };
        let lift_settled = st.motion.lift.advance(lift_target, dt, reduced);
        let shape_settled = st.motion.advance(st.expanded, compact, target_extra, dt, reduced);
        let mark_settled = st.mark.advance(pose(&rows, st.expanded), dt, reduced);
        let (text, follow, bold) = headline(&rows);
        let face = if bold { st.font_bold } else { st.font_reg };
        let line_settled = if st.expanded {
            let room = line_room(&rows, compact, st.scale, st.font_reg);
            st.line.advance(&text, follow, face, paint::LINE_PX * st.scale, room, dt, reduced)
        } else {
            if st.motion.open.value < 0.01 { st.line = Line::default(); }
            true
        };
        let settled = shape_settled && mark_settled && line_settled;

        for (bar, level) in st.wave.iter_mut().zip(voice.waveform) {
            *bar += (level - *bar) * (1.0 - (-22.0 * dt).exp());
        }

        #[cfg(windows)]
        platform::set_calm(shape_settled && lift_settled);
        if settled && lift_settled {
            let keep_ticking = st.typing_active || mic_feedback || live.running
                || listening
                || cli_booting
                || st.stop_flash_until.is_some_and(|u| Instant::now() < u)
                || (!pref_compact && detailed_output_fresh);
            if !st.expanded || !keep_ticking {
                ensure_timer(hwnd, st, false);
            }
        }
    }
    render_and_present(hwnd);
}

fn resolve_speech_text(
    voice: &opendive_voice::VoiceUiState,
    live: &opendive_agent::LiveStatus,
    stop_flash_until: Option<Instant>,
) -> String {
    if stop_flash_until.is_some_and(|until| Instant::now() < until) {
        return "Stopped".to_string();
    }
    if !voice.partial_transcript.is_empty() {
        voice.partial_transcript.clone()
    } else if live.running && !live.goal.is_empty() {
        live.goal.clone()
    } else if !voice.last_heard.is_empty() {
        voice.last_heard.clone()
    } else if !live.goal.is_empty() {
        live.goal.clone()
    } else if voice.listening {
        "Listening…".to_string()
    } else {
        String::new()
    }
}

fn flash_strength(since_start: f32, since_last: f32) -> f32 {
    let t = (since_start / 0.18).min((1.95 - since_last) / 0.33).clamp(0., 1.);
    t * t * (3. - 2. * t)
}

fn render_and_present(hwnd: Window) {
    let mut guard = state_slot().lock();
    let Some(st) = guard.as_mut() else { return };
    // Presenting would show the window again. The animation tick still runs while hidden,
    // because it is also what watches for Esc during a task.
    if st.shared.config.read().hide_notch {
        st.press_origin = None;
        st.motion.pressed = false;
        st.tracking_mouse = false;
        st.hovered_row = None;
        st.hovered_stop = false;
        st.hovered_hide = false;
        drop(guard);
        hide(hwnd);
        return;
    }
    let voice = st.shared.voice.ui_state();
    let live = live_status(st);
    let listening = st.shared.voice.is_listening();
    let active_provider = st.shared.config.read().provider.clone();
    let cli_startup = st
        .shared
        .harness
        .providers
        .startup_status_for(&active_provider)
        .or_else(|| voice.reloading.then(|| "Loading speech model…".to_string()));
    let cli_booting = cli_startup.is_some() || live.activity == Activity::StartingCli;
    let compact_output_visible = is_compact_output_visible(
        &live.output_text,
        live.output_updated_at,
        st.dismissed_output_at,
    );
    let detailed_output_fresh = live.output_updated_at.is_some_and(|at| {
        st.dismissed_output_at != Some(at)
            && !live.output_text.trim().is_empty()
            && at.elapsed() < Duration::from_secs(OUTPUT_HOLD_SECS)
    });
    let pref_compact = st.shared.config.read().notch_mode == NotchMode::Compact;
    let output_active = if pref_compact {
        compact_output_visible
    } else {
        detailed_output_fresh
    };
    // Keep the outgoing compact layout while a passive startup pill closes.
    let compact = if !st.expanded && st.motion.open.value > 0. {
        st.motion.detail.value < st.motion.open.value * 0.5
    } else {
        is_effective_compact(st, live.running, listening, output_active, cli_booting)
    };
    #[cfg(target_os = "linux")]
    let speaking = listening && voice.last_voice_frame.is_some_and(|t| t.elapsed() < Duration::from_millis(250));
    #[cfg(not(target_os = "linux"))]
    let speaking = listening
        && (!voice.partial_transcript.trim().is_empty()
            || voice.rms_level > 0.014
            || st.wave.iter().any(|&v| v > 0.18));
    let speech = resolve_speech_text(&voice, &live, st.stop_flash_until);
    let (activity, tools) = if compact {
        live.compact_tool().unwrap_or((live.activity, ""))
    } else {
        (live.activity, live.tool_text.as_str())
    };
    let rows = NotchRows {
        speech: &speech,
        flash: live.action_flash.as_ref().and_then(|(start, last, label)| {
            let strength = flash_strength(start.elapsed().as_secs_f32(), last.elapsed().as_secs_f32());
            (strength > 0. && matches!(live.activity, Activity::Acting | Activity::Idle)
                && !st.tracking_mouse && st.expanded_row.is_none()
                && !st.shared.hub.is_cancelled()).then_some((label.as_str(), strength))
        }),
        activity,
        clock: &live.output_clock,
        seconds: st.animation_origin.elapsed().as_secs_f32() % 60.0,
        thinking: &live.thinking_text,
        tools,
        tool_history: &live.tool_history,
        output: &live.output_text,
        show_compact_output: compact && compact_output_visible,
        partial: voice.partial_transcript.trim(),
        network_badge: live.offline_retry.as_deref().or(live.network_badge.as_deref()),
        cli_startup: cli_startup.as_deref(),
        speaking,
        compact,
        running: live.running,
        listening,
        typing_active: st.typing_active,
        draft: &st.draft,
    };
    let flashing = st.stop_flash_until.is_some_and(|until| Instant::now() < until);
    if let Some(frame) = paint_notch(
        st.motion,
        st.scale,
        &st.wave,
        &rows,
        st.expanded_row,
        st.hovered_row,
        st.hovered_stop,
        st.hovered_hide,
        flashing,
        st.font_reg,
        st.font_bold,
        &st.mark,
        &st.line,
    ) {
        present(hwnd, &frame, st.scale, if st.motion.open.value < 0.01 { 0.0 } else { st.motion.lift.value });
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CompactPhase {
    StartingCli,
    NetworkAlert,
    Speaking,
    Listening,
    Thinking,
    Verifying,
    Acting,
    Reading,
    Watching,
    Done,
}

fn resolve_compact_phase<'a>(rows: &'a NotchRows<'a>) -> (CompactPhase, &'a str, String) {
    // Active execution (Thinking / Acting / Reading / Verifying / Watching) always takes priority
    // over any background warm-up so the user sees live progress immediately.
    if let Some(net) = rows.network_badge.filter(|s| s.starts_with("Offline - retrying")) {
        return (CompactPhase::NetworkAlert, net, String::new());
    }
    if rows.running {
        return match rows.activity {
            Activity::StartingCli => {
                let lbl = rows.cli_startup.unwrap_or_else(|| {
                    if rows.thinking.contains("agy") {
                        "Starting agy acp…"
                    } else if rows.thinking.contains("Codex") {
                        "Starting Codex CLI…"
                    } else if rows.thinking.contains("Claude") {
                        "Starting Claude CLI…"
                    } else {
                        "Starting CLI…"
                    }
                });
                (CompactPhase::StartingCli, lbl, "First start".into())
            }
            Activity::Thinking => {
                // Only the public, user-facing plan is published in LiveStatus.
                let plan = rows.thinking.lines().map(str::trim).find(|s| !s.is_empty())
                    .filter(|s| !s.starts_with("Planning the next step with ") && !s.starts_with("First-time CLI startup"));
                (CompactPhase::Thinking, plan.unwrap_or("Planning the next step"), String::new())
            }
            Activity::Verifying => (CompactPhase::Verifying, "Checking the result", String::new()),
            Activity::Acting | Activity::Reading | Activity::Watching => {
                let (phase, fallback) = match rows.activity {
                    Activity::Reading => (CompactPhase::Reading, "Reading the screen"),
                    Activity::Watching => (CompactPhase::Watching, "Watching for changes"),
                    _ => (CompactPhase::Acting, "Working"),
                };
                let label = rows.tools.trim().trim_end_matches('…');
                let label = if label.is_empty() { rows.flash.map_or(fallback, |(text, _)| text) } else { label };
                (phase, label, String::new())
            }
            Activity::Idle => (CompactPhase::Thinking, "Working", String::new()),
        };
    }
    if rows.speaking {
        #[cfg(target_os = "linux")]
        let sub = rows.partial.to_string();
        #[cfg(not(target_os = "linux"))]
        let sub = if !rows.speech.is_empty() && rows.speech != "Listening…" && rows.speech != "Stopped" {
            rows.speech.to_string()
        } else {
            String::new()
        };
        return (CompactPhase::Speaking, "Speaking", sub);
    }
    if let Some(cli) = rows.cli_startup {
        return (CompactPhase::StartingCli, cli, "First start".into());
    }
    if let Some(net) = rows.network_badge {
        return (CompactPhase::NetworkAlert, net, String::new());
    }
    if rows.listening {
        return (CompactPhase::Listening, "Listening", String::new());
    }
    if !rows.output.trim().is_empty() {
        return (CompactPhase::Done, "Done", rows.output.trim().replace('\n', " "));
    }
    (CompactPhase::Listening, "Muted", String::new())
}

#[test]
fn notch_press_previews_then_continues_or_cancels() {
    for compact in [false, true] {
        let mut motion = NotchMotion::new(false);
        motion.pressed = true;
        for _ in 0..4 {
            motion.advance(false, compact, 0., 1. / 60., false);
        }
        let mut quick_tap = motion;
        quick_tap.pressed = false;
        quick_tap.advance(true, compact, 0., 1. / 60., false);
        assert!(quick_tap.width() > motion.width() && quick_tap.height() > motion.height());

        for _ in 0..60 {
            motion.advance(false, compact, 0., 1. / 60., false);
        }
        assert!(!motion.moving());
        assert_eq!(motion.width().round(), IDLE_W as f32 + 22.);
        assert_eq!(motion.height().round(), IDLE_H as f32 + 3.);
        assert_eq!(reveal(motion.open.value, 0.48), 0.);

        motion.pressed = false;
        let mut canceled = motion;
        for _ in 0..60 {
            motion.advance(true, compact, 0., 1. / 60., false);
            canceled.advance(false, compact, 0., 1. / 60., false);
        }
        assert_eq!(motion.width(), if compact { COMPACT_W } else { EXP_W } as f32);
        assert_eq!(canceled.width(), IDLE_W as f32);
        assert_eq!(canceled.height(), IDLE_H as f32);
    }
}

#[test]
fn notch_reverses_from_live_velocity_and_settles_at_idle() {
    let mut motion = NotchMotion::default();
    motion.advance(true, false, 60., 0.05, false);
    let before = motion.width();
    motion.advance(false, false, 0., 0.001, false);
    assert!(motion.width() > before && motion.width() - before < 5.);
    for _ in 0..90 {
        motion.advance(false, false, 0., 1. / 120., false);
        assert!(motion.width() >= IDLE_W as f32 && motion.height() >= IDLE_H as f32);
    }
    assert!(!motion.moving());
    assert_eq!((motion.width(), motion.height()), (IDLE_W as f32, IDLE_H as f32));
}

#[test]
fn notch_mode_changes_are_continuous_and_frame_rate_independent() {
    let sample = |hz| {
        let mut motion = NotchMotion::default();
        motion.advance(true, true, 0., 0., true);
        for _ in 0..hz / 10 {
            motion.advance(true, false, 0., 1. / hz as f32, false);
        }
        assert!((COMPACT_W as f32..EXP_W as f32).contains(&motion.width()));
        assert!((COMPACT_H as f32..EXP_BASE_H as f32).contains(&motion.height()));
        motion
    };
    let mut motion = sample(60);
    let fast = sample(120);
    assert!((motion.width() - fast.width()).abs() < 0.001);
    assert!((motion.height() - fast.height()).abs() < 0.001);
    assert!(motion.advance(true, true, 35., 0., true));
    assert_eq!((motion.width(), motion.height()), (COMPACT_W as f32, COMPACT_H as f32 + 35.));
    assert!(!motion.moving());
}

#[test]
fn action_flash_holds_through_a_burst_and_fades_out() {
    assert_eq!(flash_strength(0., 0.), 0.);
    assert_eq!(flash_strength(0.5, 0.5), 1.);
    assert_eq!(flash_strength(4., 0.01), 1.);
    assert_eq!(flash_strength(4., 2.), 0.);
}

#[test]
fn compact_notch_prioritizes_cli_startup_speaking_and_active_phases() {
    let base = NotchRows {
        flash: None,
        activity: Activity::Idle,
        clock: "",
        seconds: 0.25,
        speech: "",
        thinking: "",
        tools: "",
        tool_history: &[],
        output: "",
        show_compact_output: false,
        partial: "",
        network_badge: None,
        cli_startup: None,
        speaking: false,
        compact: true,
        running: false,
        listening: true,
        typing_active: false,
        draft: "",
    };
    let (p, lbl, _) = resolve_compact_phase(&base);
    assert!(p == CompactPhase::Listening && lbl == "Listening");

    assert_eq!(resolve_compact_phase(&NotchRows { listening: false, ..base }).1, "Muted");
    let retry = NotchRows {
        running: true,
        activity: Activity::Thinking,
        network_badge: Some("Offline - retrying 1/3"),
        ..base
    };
    assert_eq!(resolve_compact_phase(&retry).1, "Offline - retrying 1/3");

    let speaking = NotchRows {
        speaking: true,
        #[cfg(not(target_os = "linux"))]
        speech: "open youtube",
        #[cfg(target_os = "linux")]
        speech: "earlier request",
        #[cfg(target_os = "linux")]
        partial: "open youtube",
        ..base
    };
    let (p, lbl, sub) = resolve_compact_phase(&speaking);
    assert!(p == CompactPhase::Speaking && lbl == "Speaking" && sub == "open youtube");
    #[cfg(target_os = "linux")]
    assert!(resolve_compact_phase(&NotchRows { partial: "", ..speaking }).2.is_empty());

    let cli_boot = NotchRows {
        cli_startup: Some("Starting agy acp…"),
        activity: Activity::StartingCli,
        ..base
    };
    let (p, lbl, sub) = resolve_compact_phase(&cli_boot);
    assert!(p == CompactPhase::StartingCli && lbl == "Starting agy acp…" && sub == "First start");

    let acting = NotchRows {
        running: true,
        activity: Activity::Acting,
        flash: Some(("Clicking Search", 1.0)),
        ..base
    };
    let (p, lbl, sub) = resolve_compact_phase(&acting);
    assert!(p == CompactPhase::Acting && lbl == "Clicking Search" && sub.is_empty());
    let reading = NotchRows { running: true, activity: Activity::Reading, tools: "Capturing screen", ..base };
    assert_eq!(resolve_compact_phase(&reading).1, "Capturing screen");
    let planning = NotchRows { activity: Activity::Thinking, thinking: "Find the controls tab.\nNext.", ..reading };
    assert_eq!(resolve_compact_phase(&planning).1, "Find the controls tab.");
}

#[test]
fn compact_output_drawer_expands_hides_and_reappears_on_new_output() {
    let t1 = Instant::now();
    // 1. Agent publishes first reply -> drawer expands
    assert!(is_compact_output_visible("Calculator shows 100.", Some(t1), None));
    assert!(compact_output_target_h("Calculator shows 100.", true, None, 1.0) >= 34.0);

    // 2. User reads and clicks Hide -> that output stays hidden
    assert!(!is_compact_output_visible("Calculator shows 100.", Some(t1), Some(t1)));
    assert_eq!(compact_output_target_h("Calculator shows 100.", false, None, 1.0), 0.0);

    // 3. Agent publishes a brand-new output -> drawer automatically re-expands with new output!
    let t2 = t1 + Duration::from_millis(50);
    assert!(is_compact_output_visible("Opened YouTube and navigated to MrBeast.", Some(t2), Some(t1)));
    // 4. Replacing an unhidden output stays visible immediately
    assert!(is_compact_output_visible("New replacement output.", Some(t2), None));
    // 5. Cancellation notices never pop open a sticky output drawer
    assert!(!is_compact_output_visible("Cancelled by user.", Some(t2), None));
}

fn truncate_tail(text: &str, f: &Font, size: f32, max_w: f32) -> String {
    let mut width = 0.0;
    let mut start = 0usize;
    for (idx, ch) in text.char_indices().rev() {
        width += char_advance(f, ch, size);
        if width > max_w {
            start = idx + ch.len_utf8();
            if let Some(boundary) = text[start..].find(char::is_whitespace) {
                if boundary < 16 {
                    start += boundary + 1;
                }
            }
            break;
        }
    }
    if start == 0 {
        text.to_string()
    } else {
        format!("…{}", text[start..].trim_start())
    }
}

fn wrap_text_lines(
    text: &str,
    font: Option<&Font>,
    size: f32,
    max_w: f32,
    max_lines: usize,
) -> Vec<String> {
    let measure = |s: &str| opendive_cursor::typography::measure_text(s, size, font);
    let mut out: Vec<String> = Vec::new();
    let push_capped = |out: &mut Vec<String>, s: String| -> bool {
        out.push(s);
        if out.len() >= max_lines {
            if let Some(last) = out.last_mut() {
                if !last.ends_with('…') {
                    last.push('…');
                }
            }
            return true;
        }
        false
    };
    for para in text.lines() {
        let words: Vec<&str> = para.split_whitespace().collect();
        if words.is_empty() {
            continue;
        }
        let mut line = String::new();
        for word in words {
            let candidate = if line.is_empty() {
                word.to_string()
            } else {
                format!("{} {}", line, word)
            };
            if measure(&candidate) <= max_w {
                line = candidate;
            } else {
                if !line.is_empty() {
                    if push_capped(&mut out, std::mem::take(&mut line)) {
                        return out;
                    }
                }
                if measure(word) <= max_w {
                    line = word.to_string();
                } else {
                    for ch in word.chars() {
                        let mut next = line.clone();
                        next.push(ch);
                        if !line.is_empty() && measure(&next) > max_w {
                            if push_capped(&mut out, std::mem::take(&mut line)) {
                                return out;
                            }
                        }
                        line.push(ch);
                    }
                }
            }
        }
        if !line.is_empty() {
            out.push(line);
            if out.len() >= max_lines {
                return out;
            }
        }
    }
    out
}

#[test]
fn floating_transition_reverses_without_resizing_the_notch() {
    let mut motion = NotchMotion::new(false);
    motion.advance(true, true, 35., 0., true);
    let size = (motion.width(), motion.height());
    assert!(!motion.lift.advance(1., 0.05, false));
    let halfway = motion.lift.value;
    assert!(halfway > 0. && halfway < 1. && motion.moving());
    motion.lift.advance(0., 0.001, false);
    assert!(motion.lift.value > halfway);
    for _ in 0..60 {
        motion.lift.advance(0., 1. / 60., false);
        assert!((0. ..=1.).contains(&motion.lift.value));
        assert_eq!(size, (motion.width(), motion.height()));
    }
    assert_eq!(motion.lift.value, 0.);
    assert!(!motion.moving());
    assert!(motion.lift.advance(1., 0., true));
    assert_eq!(motion.lift.value, 1.);
}

#[test]
fn tray_menu_opens_or_quits_and_ignores_dismissal() {
    let run = |id| {
        let (open, quit) = (AtomicBool::new(false), AtomicBool::new(false));
        if let Some(command) = TrayCommand::from_id(id) {
            command.signal(&open, &quit);
        }
        (open.into_inner(), quit.into_inner())
    };
    assert_eq!(run(TrayCommand::Open.id()), (true, false));
    assert_eq!(run(TrayCommand::Quit.id()), (false, true));
    assert_eq!(run(0), (false, false), "0 means the menu was dismissed");
}

pub fn preview(path: &str) -> Result<()> {
    let regular = ui_font(false);
    let levels = [
        0.1, 0.2, 0.45, 0.32, 0.9, 0.62, 0.25, 0.15, 0.72, 0.9, 0.52, 0.2, 0.16, 0.36, 0.21, 0.1,
    ];
    let history = vec![
        "Opening Paint".to_string(),
        "Drawing the roof and windows".to_string(),
    ];
    let rows = NotchRows {
        flash: None,
        activity: Activity::Idle,
        clock: "14:08:37",
        seconds: 0.35,
        speech: "Draw a house with a red roof",
        thinking: "Checking the roof and windows against the canvas.",
        tools: "Drawing the roof and windows",
        tool_history: &history,
        output: "Drew the house in Paint with a red roof and two windows.",
        show_compact_output: false,
        partial: "",
        network_badge: None,
        cli_startup: None,
        speaking: false,
        compact: false,
        running: false,
        listening: true,
        typing_active: false,
        draft: "",
    };
    let floating = AppConfig::load().floating_notch;
    let preview_motion = |compact, extra| {
        let mut motion = NotchMotion::new(floating);
        motion.advance(true, compact, extra, 0., true);
        motion
    };
    paint_still(preview_motion(false, 0.0), 1.5, &levels, &rows, None)
        .ok_or_else(|| anyhow!("Could not paint notch"))?
        .save_png(path)?;

    for (activity, name) in [(Activity::Thinking, "thinking"), (Activity::Acting, "acting"),
        (Activity::Verifying, "verifying"), (Activity::Watching, "watching")] {
        let sample = NotchRows {
            flash: (activity == Activity::Acting).then_some(("Drawing the house", 1.)),
            activity, running: true, output: "", clock: "", thinking: "",
            tools: if activity == Activity::Watching { "Watching for changes…" } else { "Drawing the house…" },
            ..rows
        };
        paint_still(preview_motion(false, 0.), 1.5, &levels, &sample, None).ok_or_else(|| anyhow!("Could not paint activity"))?
            .save_png(format!("{}-{name}.png", path.trim_end_matches(".png")))?;
    }

    // Render sleek monotone Compact Notch previews (including expandable/hideable output drawer!)
    let stem = path.trim_end_matches(".png");
    paint_still(NotchMotion::new(floating), 3.0, &levels, &NotchRows::default(), None).ok_or_else(|| anyhow!("Idle droplet render failed"))?
        .save_png(format!("{stem}-idle.png"))?;
    let compact_samples = [
        ("typing", NotchRows {
            compact: true, typing_active: true, listening: false,
            speech: "", output: "", draft: "Open my calendar", ..rows
        }, 0.0),
        (
            "compact-speaking",
            NotchRows {
                compact: true,
                speaking: true,
                listening: true,
                running: false,
                speech: "open youtube and go to mrbeast",
                output: "",
                ..rows
            },
            0.0,
        ),
        (
            "compact-listening",
            NotchRows {
                compact: true,
                speaking: false,
                listening: true,
                running: false,
                speech: "Listening…",
                output: "",
                ..rows
            },
            0.0,
        ),
        (
            "compact-starting-cli",
            NotchRows {
                compact: true,
                activity: Activity::StartingCli,
                cli_startup: Some("Starting agy acp…"),
                listening: false,
                running: false,
                output: "",
                ..rows
            },
            0.0,
        ),
        (
            "compact-offline",
            NotchRows {
                compact: true,
                running: true,
                listening: false,
                network_badge: Some("Offline - retrying 2/3"),
                ..rows
            },
            0.0,
        ),
        (
            "compact-thinking",
            NotchRows {
                listening: false,
                thinking: "Find the cursor controls",
                compact: true,
                activity: Activity::Thinking,
                running: true,
                output: "",
                ..rows
            },
            0.0,
        ),
        (
            "compact-acting",
            NotchRows {
                compact: true,
                activity: Activity::Acting,
                running: true,
                flash: Some(("Clicking Search", 1.0)),
                tools: "Clicking Search…",
                output: "",
                ..rows
            },
            0.0,
        ),
        (
            "compact-watching",
            NotchRows {
                compact: true,
                activity: Activity::Watching,
                running: true,
                tools: "Watching for changes…",
                output: "",
                ..rows
            },
            0.0,
        ),
        (
            "compact-output",
            NotchRows {
                compact: true,
                activity: Activity::Idle,
                running: false,
                listening: false,
                show_compact_output: true,
                output: "Calculator shows 25 × 4 = 100. Ready for your next command whenever you want.",
                ..rows
            },
            compact_output_target_h(
                "Calculator shows 25 × 4 = 100. Ready for your next command whenever you want.",
                true,
                regular,
                1.5,
            ),
        ),
    ];
    for (suffix, sample, eh) in compact_samples {
        paint_still(preview_motion(true, eh), 1.5, &levels, &sample, None)
            .ok_or_else(|| anyhow!("Could not paint {suffix}"))?
            .save_png(format!("{stem}-{suffix}.png"))?;
    }
    let extra = target_extra_height(Some(3), &rows, regular, 1.5);
    paint_still(preview_motion(false, extra), 1.5, &levels, &rows, Some(3))
        .ok_or_else(|| anyhow!("Could not paint expanded notch"))?
        .save_png(format!("{stem}-expanded.png"))?;
    Ok(())
}

/// Win32 uses physical pixels in a virtual desktop with a top-left origin.
#[cfg(any(windows, test))]
fn panel_origin(bounds: (i32, i32, i32, i32), width: i32, inset: i32) -> (i32, i32) {
    let (left, top, right, _) = bounds;
    (left + (right - left - width) / 2, top + inset)
}

#[test]
fn panel_tracks_equal_sized_displays_and_preserves_top_inset() {
    assert_eq!(panel_origin((0, 0, 1920, 1080), 166, 0), (877, 0));
    assert_eq!(panel_origin((-1920, 0, 0, 1080), 166, 0), (-1043, 0));
    assert_eq!(panel_origin((0, -1080, 1920, 0), 332, 20), (794, -1060));
    assert_eq!(panel_origin((1920, 120, 4480, 1560), 738, 15), (2831, 135));
}

#[cfg(test)]
#[path = "notch/walkthrough.rs"]
mod walkthrough;
