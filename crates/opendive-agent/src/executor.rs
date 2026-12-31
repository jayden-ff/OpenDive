//! Carries out single steps on the desktop. `run_step` holds one arm for each tool.

use anyhow::{anyhow, Result};
use opendive_core::{AppCommand, AppConfig, MemoryStore, SteeringHub};
use opendive_cursor::{
    apply_set_of_mark, candidates_to_number_annotations, capture_cv_region, capture_screenshot,
    capture_screenshot_with_som, capture_snippet, capture_snippet_sized, clear_screen_annotations,
    clipboard_read,
    clipboard_write_files, clipboard_write_image_file, clipboard_write_text,
    emergency_release_all_inputs, ensure_foreground_pointer_allowed, focus_for_keys, focus_window_by_hwnd,
    foreground_window_rect, format_som_legend, generate_arc_points, generate_ellipse_points,
    generate_star_points, hold_key, hover_point, manage_window_hwnd, mouse_click,
    mouse_drag_cancellable, mouse_scroll, relative_move, send_hotkey, show_screen_annotations,
    type_unicode_text, wait_for_visual_transition, wait_for_visual_transition_cancellable,
    AnnotationItem, AppCatalog, BatchCursorScope, ClipboardContent, CursorAnimator, DragOptions,
    EaseCurve, MouseButton, ScreenResolution, ScreenshotScope, WindowAction,
};
use opendive_cursor::input::{mouse_drag_drop_tracked, mouse_multi_drag_drop_tracked, draw_paced};
use opendive_providers::ChatImage;
use opendive_uia::{BrowserTab, UiNode, UiSnapshot, UiaChangeSignal, UiaEngine, WindowInfo};
use serde_json::Value;
use crate::undo::{Back, Did};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[cfg(target_os = "linux")]
#[path = "repeat_game.rs"]
mod repeat_game;
#[cfg(target_os = "linux")]
pub(crate) use repeat_game::{game_window as cookie_window, repeat_game_requested, repeat_game_target};

mod browser;
mod drawing;
mod view;
mod watch;
mod target;
#[cfg(test)]
mod tests;

pub(crate) use browser::*;
pub(crate) use drawing::*;
pub(crate) use view::*;
pub(crate) use watch::*;
pub(crate) use target::*;

#[derive(Debug, Clone)]
pub struct ExecutedImageMeta {
    #[cfg(target_os = "linux")]
    pub(crate) progress_frame: Option<opendive_cursor::LumaFrame>,
    pub width: u32,
    pub height: u32,
    pub encode_ms: u64,
    pub encoded_bytes: u64,
    pub is_snippet: bool,
}

#[derive(Debug, Clone)]
pub struct ExecutedAction {
    #[cfg(target_os = "linux")]
    pub(crate) opened_fallback: bool,
    pub tool: String,
    pub summary: String,
    pub output: String,
    pub duration_ms: u64,
    /// Offset from `execute_observed` start right before native OS dispatch began (D4.0).
    pub dispatched_at_offset_ms: u64,
    /// Time spent observing post-action visual/DOM settle (`cv_watch` + UIA refresh).
    pub observation_ms: u64,
    /// True only when real evidence confirmed an effect (DOM diff, CV change, watch hit, or direct read-only output).
    pub observed_effect: bool,
    pub cv_checked: bool,
    /// Multi-frame visual transition on one window, distinct from a moving animation.
    #[cfg(target_os = "linux")]
    pub(crate) settled_visual_change: bool,
    pub uia_full_snapshots: usize,
    pub image_meta: Option<ExecutedImageMeta>,
    /// Resolved panel bounds and target point when `tool == "scroll"` (used by D4.3 panel verification).
    pub scroll_panel_rect: Option<opendive_uia::Rect>,
    pub scroll_point: Option<(i32, i32)>,
    pub new_snapshot: Option<UiSnapshot>,
    pub attached_image: Option<ChatImage>,
    pub aborted_by_user: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ShotTransform {
    pub orig_left: i32,
    pub orig_top: i32,
    pub orig_width: i32,
    pub orig_height: i32,
    pub img_width: i32,
    pub img_height: i32,
}

impl ShotTransform {
    pub fn to_screen_point(self, ix: f64, iy: f64) -> (i32, i32) {
        let iw = self.img_width.max(1) as f64;
        let ih = self.img_height.max(1) as f64;
        let x = self.orig_left + ((ix * self.orig_width as f64) / iw).round() as i32;
        let y = self.orig_top + ((iy * self.orig_height as f64) / ih).round() as i32;
        (x, y)
    }

    pub fn to_screen_rect(self, ix1: f64, iy1: f64, ix2: f64, iy2: f64) -> (i32, i32, i32, i32) {
        let (x1, y1) = self.to_screen_point(ix1.min(ix2), iy1.min(iy2));
        let (x2, y2) = self.to_screen_point(ix1.max(ix2), iy1.max(iy2));
        (x1, y1, (x2 - x1).abs().max(16), (y2 - y1).abs().max(16))
    }
}

#[derive(Clone)]
pub struct ToolExecutor {
    pub uia: UiaEngine,
    pub cursor: Option<CursorAnimator>,
    pub apps: AppCatalog,
    pub memory: MemoryStore,
    pub uia_signal: Option<UiaChangeSignal>,
    pub numbers: Arc<crate::numbers::NumberOverlayStore>,
    pub undo_log: Arc<crate::undo::UndoLog>,
    pub(crate) last_shot: Arc<parking_lot::Mutex<Option<ShotTransform>>>,
}

/// Linux only moves the overlay for an action with an actual screen target.
/// A tool that hasn't specified a location can update the notch instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToolCue {
    Passive,
    Keyboard,
    Status,
    Spatial,
}

pub(crate) fn tool_cue(tool: &str) -> ToolCue {
    match tool {
        "hotkey" | "hold_key" | "escape" | "press" | "press_key" | "keypress" | "key"
        | "type_text" => ToolCue::Keyboard,
        "click" | "click_number" | "toggle" | "select" | "expand" | "scroll"
        | "drag" | "drag_drop" | "draw_strokes" | "whiteboard" | "picture" | "highlight" | "annotate_screen" => ToolCue::Spatial,
        "inspect" | "screenshot" | "snippet" | "wait" | "watch_dom" | "list_windows"
        | "list_apps" | "list_files" | "read_file" | "memory_search" | "memory_read"
        | "clipboard_read" => ToolCue::Passive,
        _ => ToolCue::Status,
    }
}

/// Short verbs for the notch and overlay. Never expose clipboard or typed content here.
pub(crate) fn action_label(tool: &str) -> &'static str {
    match tool {
        "open_app" => "Opening app",
        "open_url" => "Opening link",
        "switch_tab" => "Switching tab",
        "close_tab" => "Closing tab",
        "open_path" => "Opening file or folder",
        "list_apps" => "Finding apps",
        "list_files" => "Listing files",
        "read_file" => "Reading file",
        "list_windows" => "Finding windows",
        "window_control" => "Managing window",
        "focus_window" => "Switching windows",
        "click" => "Clicking",
        "type_text" => "Typing",
        "toggle" => "Toggling",
        "select" => "Selecting",
        "expand" => "Updating menu",
        "hotkey" | "press" | "press_key" | "keypress" | "key" => "Sending shortcut",
        "scroll" => "Scrolling",
        "drag" => "Dragging",
        "drag_drop" => "Dragging and dropping",
        "hold_key" => "Holding key",
        "relative_move" => "Moving pointer",
        "clipboard_copy_files" => "Copying files",
        "clipboard_read" => "Reading clipboard",
        "clipboard_write" => "Copying to clipboard",
        "draw_strokes" | "picture" => "Drawing",
        "whiteboard" => "Building the whiteboard",
        "snippet" => "Capturing region",
        "screenshot" => "Capturing screen",
        "annotate_screen" | "highlight" => "Highlighting",
        "undo" => "Undoing",
        "clear_annotations" => "Clearing highlights",
        "show_numbers" => "Showing numbers",
        "hide_numbers" => "Hiding numbers",
        "click_number" => "Clicking number",
        "app_control" => "Updating OpenDive",
        "system" => "Changing a setting",
        "document" => "Writing a document",
        "file" => "Working on files",
        "video" => "Controlling the video",
        "music" => "Finding music",
        "inspect" => "Reading controls",
        "wait" | "watch_dom" => "Watching for changes",
        "memory_save" => "Saving memory",
        "memory_search" => "Searching memory",
        "memory_read" => "Reading memory",
        _ => "Working",
    }
}

pub(crate) fn action_caption(tool: &str, args: &Value) -> String {
    let arg = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or("").trim();
    let (verb, target) = match tool {
        "open_url" => ("Opening", arg("url").split_once("://").map_or(arg("url"), |(_, s)| s)
            .split(['/', '?', '#']).next().unwrap_or("").rsplit('@').next().unwrap_or("").trim_start_matches("www.")),
        "open_app" => ("Opening", arg("app")),
        "close_tab" => ("Closing", arg("target")),
        "switch_tab" => (
            "Switching to",
            args.get("target")
                .or_else(|| args.get("query"))
                .or_else(|| args.get("title"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim(),
        ),
        "annotate_screen" | "highlight" => {
            let item = args["items"].get(0).unwrap_or(args);
            let label = item["label"].as_str().unwrap_or("").trim();
            match item["type"].as_str().unwrap_or("") {
                "line" | "polyline" | "stroke" | "freehand" => return "Drawing on screen".into(),
                "arrow" if label.is_empty() => return "Drawing an arrow".into(),
                "circle" | "oval" | "ellipse" if !label.is_empty() => ("Circling", label),
                _ => ("Highlighting", label),
            }
        }
        "scroll" => ("Scrolling", arg("direction")),
        "hotkey" | "press" | "press_key" | "keypress" | "key" => ("Pressing", arg("keys")),
        "click" | "select" | "toggle" => (action_label(tool), arg("name")),
        "document" => ("Writing", arg("title")),
        "music" => ("Playing", arg("query")),
        "clipboard_write" | "clipboard_copy_files" if args["paste"] == true => return "Pasting".into(),
        _ => return action_label(tool).into(),
    };
    if target.is_empty() { action_label(tool).into() } else { format!("{verb} {}", short_label(target, 30)) }
}

/// Hands a command for OpenDive itself to the app and says what happens next.
fn app_control(args: &Value, hub: Option<&SteeringHub>) -> Result<&'static str> {
    let action = args["action"].as_str().unwrap_or("");
    let command = AppCommand::from_id(action).ok_or_else(|| anyhow!("unknown app_control action '{action}'"))?;
    anyhow::ensure!(hub.is_some_and(|hub| hub.send_app_commands(&[command])), "OpenDive's window and notch are not running");
    Ok(match command {
        AppCommand::StopListening => "Listening stops when the user finishes this sentence.",
        AppCommand::HideNotch => "Hid the notch.",
        AppCommand::ShowNotch => "The notch is visible.",
        AppCommand::OpenWindow => "Opened the OpenDive window.",
    })
}

impl ToolExecutor {
    pub fn new(uia: UiaEngine, cursor: Option<CursorAnimator>, apps: AppCatalog) -> Self {
        Self {
            uia,
            cursor,
            apps,
            memory: MemoryStore::new_default(),
            uia_signal: None,
            numbers: Arc::new(crate::numbers::NumberOverlayStore::new()),
            undo_log: Arc::default(),
            last_shot: Arc::new(parking_lot::Mutex::new(None)),
        }
    }

    pub fn with_uia_signal(mut self, signal: UiaChangeSignal) -> Self {
        self.uia_signal = Some(signal);
        self
    }

    /// What the user must approve before `execute` runs this action: the label of a control that
    /// sends, publishes, buys or deletes, or a note that the control has none.
    pub fn approval_label(&self, tool: &str, args: &Value, last_snap: Option<&UiSnapshot>) -> Option<String> {
        let number = args.get("number").and_then(|v| v.as_u64()).and_then(|n| self.numbers.resolve(n as usize));
        crate::consent::approval_label(tool, args, last_snap, number.as_ref().map(|(_, badge)| badge))
    }

    pub async fn execute(
        &self,
        tool: &str,
        args: &Value,
        last_snap: Option<&UiSnapshot>,
        cfg: &AppConfig,
    ) -> Result<ExecutedAction> {
        self.execute_observed(tool, args, last_snap, cfg, true, None).await
    }

    /// Like `execute`, but Stop and Esc on `hub` interrupt it. Without `observe_after` it returns as
    /// soon as the input is sent, and the caller must check the screen before the next action.
    pub async fn execute_cancellable(
        &self, tool: &str, args: &Value, last_snap: Option<&UiSnapshot>, cfg: &AppConfig,
        observe_after: bool, hub: SteeringHub,
    ) -> Result<ExecutedAction> {
        self.execute_observed(tool, args, last_snap, cfg, observe_after, Some(hub)).await
    }

    pub(crate) async fn execute_observed(
        &self, tool: &str, args: &Value, last_snap: Option<&UiSnapshot>, cfg: &AppConfig,
        observe_after: bool, cancel_hub: Option<SteeringHub>,
    ) -> Result<ExecutedAction> {
        self.execute_batch_step(
            tool, args, last_snap, cfg, observe_after, cancel_hub,
            #[cfg(target_os = "linux")]
            false,
        ).await
    }

    pub(crate) async fn execute_batch_step(
        &self, tool: &str, args: &Value, last_snap: Option<&UiSnapshot>, cfg: &AppConfig,
        observe_after: bool, cancel_hub: Option<SteeringHub>,
        #[cfg(target_os = "linux")] frame_follows_keys: bool,
    ) -> Result<ExecutedAction> {
        if tool == "undo" {
            return self.undo(args["all"] == true, cfg, cancel_hub).await;
        }
        let mut did = Did::new(tool, args, action_caption(tool, args), last_snap);
        if let Some(did) = did.as_mut().filter(|_| tool == "system") {
            did.setting = crate::system::earlier(args);
        }
        let run = self.run_step(tool, args, last_snap, cfg, observe_after, cancel_hub, #[cfg(target_os = "linux")] frame_follows_keys);
        let action = if did.as_ref().is_some_and(Did::opens) {
            // Looked up next to the action, so that it costs no time.
            let (windows, action) = tokio::join!(self.uia.list_windows(), run);
            if let Some(did) = &mut did {
                did.windows = windows.unwrap_or_default();
                did.window = did.windows.iter().find(|w| w.is_foreground).cloned().or(did.window.take());
            }
            action?
        } else {
            run.await?
        };
        if let Some(mut did) = did.filter(|_| !action.aborted_by_user) {
            if tool == "file" { did.setting = crate::tools::BACK.lock().take(); }
            self.undo_log.add(did);
        }
        Ok(action)
    }

    /// Takes back the last command, or everything of the last minutes, and says what could not be taken back.
    async fn undo(&self, all: bool, cfg: &AppConfig, hub: Option<SteeringHub>) -> Result<ExecutedAction> {
        let list = self.undo_log.take(all);
        if list.is_empty() {
            // Nothing of ours, so it is about the user's own work.
            return self.run_step("hotkey", &serde_json::json!({"keys": local_keys("ctrl+z")}), None, cfg, false, hub,
                #[cfg(target_os = "linux")] false).await;
        }
        let started = Instant::now();
        let (mut undone, mut left) = (Vec::new(), Vec::new());
        for did in &list {
            anyhow::ensure!(!hub.as_ref().is_some_and(|hub| hub.is_cancelled()), "Cancelled by user");
            match self.take_back(did, cfg, hub.clone()).await {
                Ok(true) => undone.push(did.caption.clone()),
                Ok(false) => left.push(did.caption.clone()),
                Err(e) => {
                    tracing::warn!("Could not take back {}: {e:#}", did.caption);
                    left.push(did.caption.clone());
                }
            }
        }
        let mut text = Vec::new();
        if !undone.is_empty() { text.push(format!("Undone: {}", undone.join(", "))); }
        if !left.is_empty() { text.push(format!("Cannot be undone: {}", left.join(", "))); }
        let mut action = self.run_step("list_apps", &serde_json::json!({"query": "-"}), None, cfg, false, hub,
            #[cfg(target_os = "linux")] false).await?;
        action.tool = "undo".into();
        action.summary = text.join(". ");
        action.output = action.summary.clone();
        action.duration_ms = started.elapsed().as_millis() as u64;
        action.observed_effect = !undone.is_empty();
        Ok(action)
    }

    /// Whether the action could be taken back.
    async fn take_back(&self, did: &Did, cfg: &AppConfig, hub: Option<SteeringHub>) -> Result<bool> {
        let pause = || tokio::time::sleep(Duration::from_millis(120));
        let windows = self.uia.list_windows().await?;
        let front = windows.iter().find(|w| w.is_foreground);
        let ours = did.window.as_ref().and_then(|w| windows.iter().find(|now| now.hwnd == w.hwnd));
        let back = did.back();
        if matches!(back, Back::Keys(_) | Back::Text(_) | Back::Page | Back::Step("click" | "toggle" | "scroll" | "window_control", _)) {
            // The window may be gone by now. Keys must not go anywhere else.
            let Some(ours) = ours else { return Ok(did.window.is_none() && matches!(back, Back::Keys(_)) && {
                send_hotkey(&local_keys(match back { Back::Keys(keys) => keys, _ => "" }))?;
                true
            }) };
            if front.is_none_or(|f| f.hwnd != ours.hwnd) {
                manage_window_hwnd(ours.hwnd, WindowAction::Focus)?;
                pause().await;
            }
        }
        match back {
            Back::Nothing => return Ok(false),
            Back::Keys(keys) => send_hotkey(&local_keys(keys))?,
            Back::Front => match ours {
                Some(ours) => manage_window_hwnd(ours.hwnd, WindowAction::Focus)?,
                None => return Ok(false),
            },
            Back::Page => {
                if ours.map(|w| &w.title) == did.window.as_ref().map(|w| &w.title) {
                    return Ok(false);
                }
                send_hotkey(if cfg!(target_os = "macos") { "cmd+[" } else { "alt+left" })?;
            }
            Back::Text(before) => {
                let content = async || -> Option<String> {
                    let now = self.uia.snapshot_foreground(90).await.ok()?;
                    now.nodes.iter().rfind(|n| n.has_focus).and_then(|n| n.value.clone())
                };
                let mut last = content().await;
                // Programs split typing into several steps.
                for _ in 0..12 {
                    if before.is_some() && last == before { break; }
                    send_hotkey(&local_keys("ctrl+z"))?;
                    pause().await;
                    let now = content().await;
                    if before.is_none() { break; }
                    if now == last { return Ok(false); }
                    last = now;
                }
                return Ok(before.is_none() || last == before);
            }
            Back::Close => {
                let known = |w: &&WindowInfo| did.windows.iter().any(|old| old.hwnd == w.hwnd);
                let new: Vec<_> = windows.iter().filter(|w| !known(w) && !opendive_uia::is_self_window(w)).collect();
                if let Some(new) = new.iter().find(|w| w.is_foreground).or(new.first()) {
                    // Asks first if there is something to save.
                    manage_window_hwnd(new.hwnd, WindowAction::Close)?;
                } else if let Some(front) = front.filter(|f| did.tool == "open_url" && is_chromium_or_browser(&f.process_name)
                    && did.windows.iter().any(|old| old.hwnd == f.hwnd && old.title != f.title))
                {
                    focus_for_keys(front.hwnd)?;
                    send_hotkey(&local_keys("ctrl+w"))?;
                } else if let Some(ours) = ours.filter(|w| front.is_some_and(|f| f.hwnd != w.hwnd)) {
                    // It was open already and only came to the front.
                    manage_window_hwnd(ours.hwnd, WindowAction::Focus)?;
                } else {
                    return Ok(false);
                }
                pause().await;
            }
            Back::Step(tool, args) => {
                let snap = if matches!(tool, "click" | "toggle" | "scroll") { self.uia.snapshot_foreground(90).await.ok() } else { None };
                self.run_step(tool, &args, snap.as_ref(), cfg, false, hub, #[cfg(target_os = "linux")] false).await?;
            }
        }
        Ok(true)
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_step(
        &self, tool: &str, args: &Value, last_snap: Option<&UiSnapshot>, cfg: &AppConfig,
        observe_after: bool, cancel_hub: Option<SteeringHub>,
        #[cfg(target_os = "linux")] frame_follows_keys: bool,
    ) -> Result<ExecutedAction> {
        #[cfg(not(target_os = "linux"))]
        let frame_follows_keys = false;
        let independent = cfg.pointer_independent_mode;
        let check_cancel = || -> Result<()> {
            anyhow::ensure!(!cancel_hub.as_ref().is_some_and(|hub| hub.is_cancelled()), "Cancelled by user");
            Ok(())
        };
        let check_pointer_fallback = || -> Result<()> {
            ensure_foreground_pointer_allowed(cfg.pointer_independent_mode, tool)?;
            check_cancel()
        };
        check_cancel()?;
        let started = Instant::now();
        let cursor = self.cursor.as_ref().filter(|_| cfg.animate_cursor);
        let cursor = {
            // End the previous animation before capture, even if a wait has
            // a pre-watch delay or cursor animation has just been disabled.
            if cursor.is_none() || tool_cue(tool) != ToolCue::Spatial {
                if let Some(c) = &self.cursor { c.hide(); }
                None
            } else {
                cursor
            }
        };
        let mut attached_image: Option<ChatImage> = None;
        let mut image_meta: Option<ExecutedImageMeta> = None;
        #[cfg(target_os = "linux")]
        let mut opened_fallback = false;
        let mut need_dom_refresh = false;
        let mut settle_ms: u64 = 24;
        let mut refresh_budget = 0;
        let mut wait_until_change = false;
        let mut dom_watch_spec: Option<DomWatchSpec> = None;
        let mut aborted_by_user = false;
        let mut cv_checked = false;
        let mut cv_saw_change = false;
        #[cfg(target_os = "linux")]
        let mut settled_visual_change = false;
        let mut uia_full_snapshots = 0usize;
        let mut dom_watch_hit = false;
        let mut scroll_panel_rect: Option<opendive_uia::Rect> = None;
        let mut scroll_point: Option<(i32, i32)> = None;
        let summary: String;
        let mut output: String;
        // Subscribe BEFORE dispatch so event-driven DOM waits wake immediately on real WinEvents!
        let mut uia_rev_rx = self.uia_signal.as_ref().map(|s| s.subscribe());

        let window = last_snap.map_or(0, |s| s.window.hwnd);
        let has_dom_watch_args = matches!(tool, "wait" | "watch_dom")
            && parse_dom_watch_spec(args, last_snap).is_some();
        let wait_until_change_arg = matches!(tool, "wait" | "watch_dom")
            && args
                .get("until_change")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
        // Optional pre-watch delay on `wait(until_change:true, delay_ms:450)` so an immediately
        // preceding click/move animation (e.g. our own chess piece sliding) finishes settling
        // BEFORE capturing `cv_baseline` — preventing false wakeups before the opponent replies!
        if observe_after && matches!(tool, "wait" | "watch_dom") && !has_dom_watch_args {
            if let Some(delay) = args.get("delay_ms").and_then(|v| v.as_u64()) {
                let clamped = delay.min(1500);
                if clamped > 0 {
                    tokio::time::sleep(Duration::from_millis(clamped)).await;
                }
            }
        }
        // Optional screen-space CV watch crop: explicit `region:[x,y,w,h]` on `wait`, or automatic
        // 8x8 board crop on Chess.com/Lichess so background YouTube PiP videos or ads in the same
        // browser window NEVER trigger false CV wakeups!
        let cv_region = if matches!(tool, "wait" | "watch_dom") && wait_until_change_arg {
            parse_explicit_cv_region(args)
                .or_else(|| last_snap.and_then(chess_board_cv_region))
        } else {
            None
        };
        // Capture a 96x54 luma+edge baseline (~3-5ms) before visual UI actions so the pure-Rust
        // temporal CV watcher can detect exact transition onset & settle immediately after.
        // Skip CV baseline when watching a semantic parsed-DOM predicate (zero false pixel wakeups!)
        // or if GPU readback is slow (>85ms, e.g. 4K OpenGL Blender).
        let native_workspace_check = cfg!(target_os = "linux") && tool == "window_control"
            && args.get("action").and_then(Value::as_str) == Some("workspace")
            && (std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some_and(|s| !s.is_empty())
                || std::env::var_os("NIRI_SOCKET").is_some_and(|s| !s.is_empty()));
        let cv_baseline = if observe_after && !native_workspace_check && !frame_follows_keys
            && !has_dom_watch_args
            && matches!(
                tool,
                "click"
                    | "select"
                    | "toggle"
                    | "expand"
                    | "hotkey"
                    | "scroll"
                    | "open_url"
                    | "switch_tab"
                    | "open_app"
                    | "open_path"
                    | "window_control"
                    | "focus_window"
                    | "wait"
            ) {
            let t0 = Instant::now();
            let frame = capture_cv_region((window != 0).then_some(window), cv_region).ok();
            if t0.elapsed() > Duration::from_millis(85) && tool != "wait" {
                None
            } else {
                frame
            }
        } else {
            None
        };
        let cue = |target: Option<(i32, i32)>, label: &str, ripple: bool| -> Result<()> {
            if let Some(c) = cursor {
                let Some((x, y)) = target else {
                    c.hide();
                    return Ok(());
                };
                anyhow::ensure!(c.glide_to(x, y, cfg.cursor_glide_ms, label, ripple), "Cancelled by user");
            }
            Ok(())
        };
        // Record exact monotonic offset right before the native tool operation runs (D4.0).
        #[cfg(target_os = "linux")]
        check_cancel()?;
        let dispatched_at_offset_ms = started.elapsed().as_millis() as u64;
        match tool {
            "open_url" => {
                let url = args.get("url").and_then(|v| v.as_str()).unwrap_or("").trim();
                if url.is_empty() {
                    return Err(anyhow!("open_url requires non-empty 'url'"));
                }
                let incognito = args
                    .get("incognito")
                    .or_else(|| args.get("private"))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let prev_title = last_snap.map(|s| s.window.title.clone()).unwrap_or_default();
                let reused_tab = if !incognito {
                    if let Some(site_key) = reusable_tab_query_for_url(url, args) {
                        self.try_activate_existing_tab(&site_key, Some(url)).await
                    } else {
                        None
                    }
                } else {
                    None
                };

                if let Some((win, tab)) = reused_tab {
                    summary = format!("Switched to {}", short_label(&tab.title, 22));
                    output = format!(
                        "Switched to already-open tab \"{}\" in {} (avoided duplicate tab for {})",
                        tab.title, win.process_name, url
                    );
                    need_dom_refresh = true;
                    settle_ms = 65;
                } else {
                    summary = if incognito {
                        format!("Opening {} (incognito)", short_label(url, 20))
                    } else {
                        format!("Opening {}", short_label(url, 26))
                    };
                    output = if incognito {
                        AppCatalog::open_url_incognito(url)?
                    } else {
                        AppCatalog::open_url(url)?
                    };
                    if observe_after {
                        // Wait briefly until the browser opens/switches to the new window or tab
                        let wait_ms = if incognito { 2200 } else { 1200 };
                        let deadline = Instant::now() + Duration::from_millis(wait_ms);
                        while Instant::now() < deadline {
                            if cancel_hub.as_ref().is_some_and(|h| h.is_cancelled()) {
                                break;
                            }
                            tokio::time::sleep(Duration::from_millis(160)).await;
                            if let Ok(wins) = self.uia.list_windows().await {
                                if let Some(fg) = wins.iter().find(|w| w.is_foreground) {
                                    if !prev_title.is_empty() && fg.title != prev_title {
                                        break;
                                    }
                                }
                            }
                        }
                    }
                    need_dom_refresh = true;
                    settle_ms = 85;
                }
            }

            "switch_tab" => {
                let raw_target = args
                    .get("target")
                    .or_else(|| args.get("query"))
                    .or_else(|| args.get("title"))
                    .or_else(|| args.get("tab"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim();
                if raw_target.is_empty() {
                    return Err(anyhow!("switch_tab requires 'target' (or 'query')"));
                }
                let target_low = raw_target.to_ascii_lowercase();
                if is_self_target_query(&target_low) {
                    return Err(anyhow!(
                        "Never switch to OpenDive's own window; target the user's browser tab or app instead"
                    ));
                }
                let fallback_url = args
                    .get("fallback_url")
                    .or_else(|| args.get("url"))
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let fallback_app = args
                    .get("fallback_app")
                    .or_else(|| args.get("app"))
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty());

                // 1. First check ALL open browser windows for an already-open matching tab!
                if let Some((win, tab)) = self
                    .try_activate_existing_tab(raw_target, fallback_url)
                    .await
                {
                    summary = format!("Switched to {}", short_label(&tab.title, 22));
                    output = format!(
                        "Switched to existing browser tab \"{}\" in {}",
                        tab.title, win.process_name
                    );
                    need_dom_refresh = true;
                    settle_ms = 65;
                } else {
                    // 2. Check open non-self desktop windows (e.g. Paint, Blender, File Explorer, T3 Code)
                    let wins = self.uia.list_windows().await.unwrap_or_default();
                    let matched_win = wins.iter().find(|w| {
                        !opendive_uia::is_self_window(w) && window_matches_query(w, &target_low)
                    });
                    if let Some(win) = matched_win {
                        manage_window_hwnd(win.hwnd, WindowAction::Focus)?;
                        self.memory
                            .record_visit(None, &win.title, &win.title, &win.process_name);
                        summary = format!("Focused {}", short_label(&win.title, 22));
                        output = format!("Focused already-open window \"{}\"", win.title);
                        need_dom_refresh = true;
                        settle_ms = 45;
                    } else if let Some(url) = fallback_url {
                        #[cfg(target_os = "linux")]
                        { opened_fallback = true; }
                        // 3. No open tab/window found -> open fallback URL cleanly and wait for
                        // the browser to take foreground so subsequent Ctrl+V/hotkeys never hit the old app!
                        let prev_title = last_snap.map(|s| s.window.title.clone()).unwrap_or_default();
                        summary = format!("Opening {}", short_label(raw_target, 22));
                        output = format!(
                            "No open '{}' tab found; {}",
                            raw_target,
                            AppCatalog::open_url(url)?
                        );
                        if observe_after {
                            let deadline = Instant::now() + Duration::from_millis(1600);
                            while Instant::now() < deadline {
                                if cancel_hub.as_ref().is_some_and(|h| h.is_cancelled()) {
                                    break;
                                }
                                tokio::time::sleep(Duration::from_millis(140)).await;
                                if let Ok(wins) = self.uia.list_windows().await {
                                    if let Some(fg) = wins.iter().find(|w| w.is_foreground) {
                                        if opendive_uia::is_browser_process(&fg.process_name)
                                            && (prev_title.is_empty() || fg.title != prev_title)
                                        {
                                            break;
                                        }
                                    }
                                }
                            }
                        }
                        need_dom_refresh = true;
                        settle_ms = 100;
                    } else if let Some(app) = fallback_app {
                        // 4. Launch desktop app fallback
                        summary = format!("Opening {}", short_label(app, 22));
                        output = format!(
                            "No open '{}' window found; {}",
                            raw_target,
                            self.apps.launch_app(app, None)?
                        );
                        need_dom_refresh = true;
                        settle_ms = 85;
                    } else {
                        // Return all currently open browser tabs & windows so the LLM can pick immediately!
                        let mut open_tabs = Vec::new();
                        for w in wins.iter().filter(|w| opendive_uia::is_browser_process(&w.process_name)) {
                            if let Ok(tabs) = self.uia.list_browser_tabs(w.hwnd).await {
                                for t in tabs.into_iter().take(12) {
                                    open_tabs.push(format!("\"{}\"", short_label(&t.title, 32)));
                                }
                            }
                        }
                        let open_wins: Vec<String> = wins
                            .iter()
                            .take(8)
                            .map(|w| format!("\"{}\"", short_label(&w.title, 32)))
                            .collect();
                        return Err(anyhow!(
                            "No open tab or window matching '{}'. Open browser tabs: [{}]. Open windows: [{}].",
                            raw_target,
                            open_tabs.join(", "),
                            open_wins.join(", ")
                        ));
                    }
                }
            }

            "open_app" => {
                let app = args.get("app").and_then(|v| v.as_str()).unwrap_or("").trim();
                let extra_args = args.get("args").and_then(|v| v.as_str());
                if app.is_empty() {
                    return Err(anyhow!("open_app requires 'app'"));
                }
                let app_low = app.to_ascii_lowercase();
                if is_self_target_query(&app_low) {
                    return Err(anyhow!(
                        "OpenDive is already running as the overlay agent — never launch or focus OpenDive's own window; target the user's app or browser instead"
                    ));
                }
                let reuse_existing = extra_args.is_none() && is_reuse_window_app(&app_low);
                let existing_win = if reuse_existing {
                    self.uia.list_windows().await.ok().and_then(|wins| {
                        wins.into_iter().find(|w| {
                            !w.title.is_empty()
                                && (w.title.to_ascii_lowercase().contains(&app_low)
                                    || w.process_name.to_ascii_lowercase().contains(&app_low))
                        })
                    })
                } else {
                    None
                };
                if let Some(existing) = existing_win {
                    let _ = manage_window_hwnd(existing.hwnd, WindowAction::Focus);
                    summary = format!("Focused {}", short_label(&existing.title, 22));
                    output = format!(
                        "Focused already-open '{}' ({})",
                        existing.title, existing.process_name
                    );
                } else {
                    summary = format!("Opening {}", short_label(app, 22));
                    output = self.apps.launch_app(app, extra_args)?;
                    if observe_after {
                        let wait_budget_ms = if is_slow_launch_app(&app_low) { 4500 } else { 1500 };
                        let settle_after_ms = if is_slow_launch_app(&app_low) { 500 } else { 120 };
                        let deadline = Instant::now() + Duration::from_millis(wait_budget_ms);
                        while Instant::now() < deadline {
                            if cancel_hub.as_ref().is_some_and(|h| h.is_cancelled()) {
                                break;
                            }
                            tokio::time::sleep(Duration::from_millis(60)).await;
                            if let Ok(wins) = self.uia.list_windows().await {
                                if let Some(launched) = wins.into_iter().find(|w| {
                                    !w.title.is_empty()
                                        && (w.title.to_ascii_lowercase().contains(&app_low)
                                            || w.process_name.to_ascii_lowercase().contains(&app_low))
                                }) {
                                    let _ = manage_window_hwnd(launched.hwnd, WindowAction::Focus);
                                    tokio::time::sleep(Duration::from_millis(settle_after_ms)).await;
                                    break;
                                }
                            }
                        }
                    }
                }
                need_dom_refresh = true;
                settle_ms = 85;
            }

            "list_apps" => {
                let query = args.get("query").and_then(|v| v.as_str());
                let list = self.apps.search(query, 24);
                summary = format!("Listed {} installed apps", list.len());
                if list.is_empty() {
                    output = "No matching installed apps found.".into();
                } else {
                    output = list
                        .into_iter()
                        .map(|a| format!("- {} ({})", a.name, a.source))
                        .collect::<Vec<_>>()
                        .join("\n");
                }
            }

            "open_path" => {
                let path = args.get("path").and_then(|v| v.as_str()).unwrap_or("");
                summary = format!("Opening {}", short_label(path, 22));
                output = AppCatalog::open_path(path)?;
                need_dom_refresh = true;
                settle_ms = 85;
            }

            "list_files" => {
                let path = args.get("path").and_then(|v| v.as_str());
                let query = args.get("query").and_then(|v| v.as_str());
                let sort_newest = args
                    .get("sort")
                    .and_then(|v| v.as_str())
                    .map(|s| {
                        let l = s.to_ascii_lowercase();
                        l == "newest" || l == "recent" || l == "modified"
                    })
                    .unwrap_or_else(|| {
                        path.is_some_and(|p| p.trim().eq_ignore_ascii_case("downloads"))
                    });
                let (root, entries) = AppCatalog::list_files_sorted(path, query, 30, sort_newest)?;
                summary = format!("Listed {} items in {}", entries.len(), root.display());
                if entries.is_empty() {
                    output = format!("No matching files in {}", root.display());
                } else {
                    let lines: Vec<String> = entries
                        .into_iter()
                        .map(|e| {
                            if e.is_dir {
                                format!("[DIR] {} ({})", e.name, e.path)
                            } else {
                                format!("[FILE {}B] {} ({})", e.size_bytes, e.name, e.path)
                            }
                        })
                        .collect();
                    output = format!(
                        "Dir: {}{}\n{}",
                        root.display(),
                        if sort_newest { " (newest first)" } else { "" },
                        lines.join("\n")
                    );
                }
            }

            "read_file" => {
                let path = args.get("path").and_then(|v| v.as_str()).unwrap_or("");
                let max_chars = args.get("max_chars").and_then(|v| v.as_u64()).unwrap_or(1500) as usize;
                summary = format!("Reading {}", short_label(path, 22));
                output = AppCatalog::read_file_preview(path, max_chars)?;
            }

            "list_windows" => {
                let wins = self.uia.list_windows().await?;
                summary = format!("Listed {} windows", wins.len());
                output = wins
                    .into_iter()
                    .take(20)
                    .map(|w| {
                        let flag = if w.is_foreground { "*FG* " } else if w.is_minimized { "[min] " } else { "" };
                        format!("{}\"{}\" ({})", flag, w.title, w.process_name)
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
            }

            #[cfg(target_os = "linux")]
            "window_control"
                if !matches!(
                    args.get("action")
                        .and_then(Value::as_str)
                        .unwrap_or("focus")
                        .to_ascii_lowercase()
                        .as_str(),
                    "focus" | "minimize" | "maximize" | "restore" | "close" | "close_all"
                ) =>
            {
                anyhow::ensure!(
                    opendive_cursor::confirm_dialog_hwnd() == 0,
                    "Confirmation pending"
                );
                if let Some(keys) = opendive_uia::desktop_action(args)? {
                    send_hotkey(&keys)?;
                }
                summary = format!("Desktop {}", args["action"].as_str().unwrap_or_default());
                need_dom_refresh = true;
                if native_workspace_check {
                    let compositor = if std::env::var_os("NIRI_SOCKET").is_some_and(|s| !s.is_empty()) {
                        "Niri"
                    } else {
                        "Hyprland"
                    };
                    output = format!("{compositor} confirmed workspace {} is active.", args["workspace"]);
                    settle_ms = 0;
                } else {
                    output = format!("{summary} requested. Verify the new desktop state.");
                    settle_ms = 180;
                }
            }

            "close_tab" => {
                let target = args["target"].as_str().unwrap_or("").trim();
                anyhow::ensure!(!target.is_empty(), "close_tab requires 'target'");
                let closed = self.close_tabs(target, args["all"] == true, cancel_hub.as_ref()).await?;
                summary = match closed.as_slice() {
                    [] => format!("No open tab for {}", short_label(target, 22)),
                    [one] => format!("Closed {}", short_label(one, 26)),
                    more => format!("Closed {} {} tabs", more.len(), short_label(target, 22)),
                };
                output = summary.clone();
                need_dom_refresh = true;
                settle_ms = 24;
            }

            "window_control" if args["action"] == "close_all" => {
                let mut closed = 0;
                for window in self.uia.list_windows().await? {
                    // Without a title it is a part of the desktop.
                    if window.title.trim().is_empty() || opendive_uia::is_self_window(&window) { continue; }
                    manage_window_hwnd(window.hwnd, WindowAction::Close)?;
                    closed += 1;
                }
                summary = format!("Closed {closed} window(s)");
                output = format!("{summary}. Programs with unsaved work ask first.");
                need_dom_refresh = true;
                settle_ms = 24;
            }

            "window_control" | "focus_window" => {
                let action_str = args
                    .get("action")
                    .and_then(|v| v.as_str())
                    .unwrap_or("focus");
                let title_q = args
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase();
                let is_minimize_or_close = matches!(
                    action_str.to_ascii_lowercase().as_str(),
                    "minimize" | "close"
                );
                if is_self_target_query(&title_q) && !is_minimize_or_close {
                    return Err(anyhow!(
                        "Cannot focus/open OpenDive's own window — focus the user's browser or target app instead"
                    ));
                }
                let is_generic_browser = matches!(
                    title_q.as_str(),
                    "browser" | "my browser" | "the browser" | "web browser"
                );
                let wins = self.uia.list_windows().await?;
                let target_opt = if title_q.is_empty() {
                    wins.into_iter().find(|w| w.is_foreground).or_else(|| {
                        // Allow minimizing/closing if OpenDive's companion window happens to be foreground
                        // and the user explicitly said "minimize this app" with empty title.
                        is_minimize_or_close
                            .then(|| last_snap.map(|s| s.window.clone()))
                            .flatten()
                            .filter(|w| w.hwnd != 0)
                    })
                } else if is_generic_browser {
                    best_browser_window(wins)
                } else {
                    // "Rechner" is also "calculator".
                    let app = args["app"].as_str().unwrap_or("").to_lowercase();
                    [title_q.as_str(), app.as_str()].iter().find_map(|name| wins.iter().find(|w| {
                        !opendive_uia::is_self_window(w) && window_matches_query(w, name)
                    })).cloned()
                };

                if target_opt.is_none() && crate::loose::closes(args) {
                    summary = format!("{title_q} is not open");
                    output = summary.clone();
                } else if target_opt.is_none() && is_generic_browser && action_str.eq_ignore_ascii_case("focus") {
                    summary = "Opening default browser".into();
                    output = AppCatalog::open_url("https://www.google.com/")?;
                    need_dom_refresh = true;
                    settle_ms = 120;
                } else {
                    let target = target_opt
                        .ok_or_else(|| anyhow!("no open window matching '{}'", title_q))?;
                    let action = match action_str.to_ascii_lowercase().as_str() {
                        "minimize" => WindowAction::Minimize,
                        "maximize" => WindowAction::Maximize,
                        "restore" => WindowAction::Restore,
                        "close" => WindowAction::Close,
                        _ => WindowAction::Focus,
                    };
                    // Guard against accidentally closing an entire multi-tab browser window on an
                    // ambiguous ASR typo (e.g. "close main" misheard from "close paint" matching
                    // Dia's "Main: ..." title!). Require an explicit browser name when >1 tab is open.
                    if matches!(action, WindowAction::Close)
                        && opendive_uia::is_browser_process(&target.process_name)
                        && !title_q.is_empty()
                    {
                        let proc_stem = target
                            .process_name
                            .trim_end_matches(".exe")
                            .to_ascii_lowercase();
                        let explicit_browser = is_generic_browser
                            || [
                                "dia", "chrome", "edge", "firefox", "brave", "opera", "vivaldi",
                                "arc", "browser", "window",
                            ]
                            .iter()
                            .any(|b| title_q.contains(b))
                            || (!proc_stem.is_empty() && title_q.contains(&proc_stem));
                        if !explicit_browser {
                            let tab_count = self
                                .uia
                                .list_browser_tabs(target.hwnd)
                                .await
                                .map(|t| t.len())
                                .unwrap_or(0);
                            if tab_count > 1 {
                                return Err(anyhow!(
                                    "Blocked closing multi-tab browser '{}' ({tab_count} open tabs) on ambiguous query '{}'. Name the browser explicitly or close a specific tab/app instead.",
                                    target.title,
                                    title_q
                                ));
                            }
                        }
                    }
                    manage_window_hwnd(target.hwnd, action)?;
                    if matches!(action_str, "left" | "right") {
                        focus_for_keys(target.hwnd)?;
                        send_hotkey(if action_str == "left" { "win+left" } else { "win+right" })?;
                        // Windows offers the other windows for the free half. The user has not asked for that.
                        tokio::time::sleep(Duration::from_millis(350)).await;
                        send_hotkey("escape")?;
                    }
                    if is_generic_browser && action_str.eq_ignore_ascii_case("focus") {
                        let deadline = Instant::now() + Duration::from_millis(200);
                        while foreground_window_rect().map(|w| w.0) != Some(target.hwnd) {
                            if Instant::now() >= deadline || cancel_hub.as_ref().is_some_and(|h| h.is_cancelled()) {
                                return Err(anyhow!("Browser focus was not confirmed"));
                            }
                            tokio::time::sleep(Duration::from_millis(12)).await;
                        }
                    }
                    summary = format!("{} \"{}\"", action_str, short_label(&target.title, 20));
                    output = format!("Window action '{}' applied to \"{}\"", action_str, target.title);
                    need_dom_refresh = true;
                    settle_ms = 24;
                }
            }

            "click" => {
                let id = args.get("id").and_then(|v| v.as_str());
                let name = args.get("name").and_then(|v| v.as_str());
                let visual = args
                    .get("visual")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let double = args.get("double").and_then(|v| v.as_bool()).unwrap_or(false);
                let right = args.get("right").and_then(|v| v.as_bool()).unwrap_or(false);
                let mut explicit_xy = match (
                    args.get("x").and_then(|v| v.as_i64()),
                    args.get("y").and_then(|v| v.as_i64()),
                ) {
                    (Some(x), Some(y)) => Some((x.try_into()?, y.try_into()?)),
                    _ => match (
                        args.get("ix").and_then(|v| v.as_f64()),
                        args.get("iy").and_then(|v| v.as_f64()),
                    ) {
                        (Some(ix), Some(iy)) => {
                            let shot = *self.last_shot.lock();
                            shot.map(|tr| tr.to_screen_point(ix, iy))
                        }
                        _ => None,
                    },
                };

                let mut matched_node: Option<&UiNode> = last_snap.and_then(|s| s.find_node(id, name));
                let number_hit = if matched_node.is_none() {
                    args.get("number")
                        .and_then(|v| v.as_u64())
                        .and_then(|n| self.numbers.resolve(n as usize))
                } else {
                    None
                };
                if matched_node.is_none() {
                    if let Some((_, ref cand)) = number_hit {
                        matched_node = last_snap.and_then(|s| s.find_node(Some(&cand.element_id), None));
                    }
                }
                explicit_xy = explicit_xy.or_else(|| number_hit.as_ref().map(|(_, c)| c.center()));
                // Dive-Vision 2-Stage Foveated Local Hands: when `visual` is requested (or a `name`
                // isn't in UIA) and local `Dive-Vision-0.8B` has vision ready, ground via 480p
                // coarse + 1:1 native 448x448 crop zoom locally with zero cloud screenshot upload!
                if matched_node.is_none()
                    && explicit_xy.is_none()
                    && cfg.local_reflex_enabled
                    && opendive_providers::discover_dive_vision().has_vision()
                {
                    if let Some(vis_desc) = visual.or(name) {
                        let win_rect = last_snap
                            .map(|s| (s.window.rect.left, s.window.rect.top, s.window.rect.right, s.window.rect.bottom))
                            .filter(|r| r.2 > r.0 && r.3 > r.1);
                        if let Some((pt, _ms, _zoomed)) = ground_visual_foveated(vis_desc, win_rect).await {
                            explicit_xy = Some(pt);
                            if let Some(snap) = last_snap {
                                matched_node = snap
                                    .nodes
                                    .iter()
                                    .filter(|n| {
                                        n.is_enabled
                                            && !n.is_protected
                                            && n.is_interactive()
                                            && n.rect.contains_point(pt.0, pt.1)
                                    })
                                    .min_by_key(|n| n.rect.area());
                            }
                        }
                    }
                }
                #[cfg(windows)]
                if independent && matched_node.is_none() && !right && !double
                    && id.is_none() && name.is_none() && args.get("number").is_none()
                {
                    if let (Some(snap), Some((x, y))) = (last_snap, explicit_xy) {
                        // Only resolve within the observed window. verify_target below
                        // must still confirm the control before any UIA action.
                        matched_node = independent_target(&snap.nodes, x, y)?;
                    }
                }
                // Resolve the agent cursor against live accessibility bounds. A virtual
                // mouse device on the user's Wayland seat would move their pointer.
                #[cfg(target_os = "linux")]
                let hits;
                #[cfg(target_os = "linux")]
                if independent && matched_node.is_none() && !right && !double {
                    if let Some((x, y)) = explicit_xy {
                        anyhow::ensure!(window != 0, "No target window for independent click");
                        let point = opendive_uia::Rect { left: x, top: y, right: x, bottom: y };
                        hits = self.uia.query_region(window, point, 64).await?;
                        matched_node = independent_target(&hits, x, y)?;
                        if matched_node.is_none() {
                            anyhow::ensure!(id.is_none() && name.is_none() && args.get("number").is_none(),
                                "Stale named target. Refresh controls before clicking.");
                            anyhow::ensure!(!last_snap.is_some_and(|s| s.nodes.iter().any(|n|
                                n.rect.contains_point(x,y) && (n.is_protected || (!n.is_enabled && n.is_interactive())))),
                                "Protected or disabled target");
                        }
                    }
                }
                let target_label = matched_node
                    .map(|n| if !n.name.is_empty() { n.name.clone() } else { n.id.clone() })
                    .or_else(|| name.map(|s| s.to_string()))
                    .or_else(|| visual.map(|s| s.to_string()))
                    .or_else(|| id.map(|s| s.to_string()))
                    .unwrap_or_else(|| {
                        explicit_xy
                            .map(|(x, y)| format!("({},{})", x, y))
                            .unwrap_or_else(|| "target".into())
                    });
                summary = format!("Clicking \"{}\"", short_label(&target_label, 20));

                let coords = matched_node
                    .filter(|n| !n.rect.is_empty())
                    .map(|n| n.center()).or(explicit_xy);
                if let Some((cx, cy)) = coords {
                    if cfg.animate_cursor {
                        if let Some(animator) = cursor {
                            let glide_ms = if observe_after {
                                cfg.cursor_glide_ms
                            } else {
                                cfg.cursor_glide_ms.min(55)
                            };
                            let ok = animator.glide_to(cx, cy, glide_ms, &summary, true);
                            if !ok {
                                aborted_by_user = true;
                            }
                        }
                    }
                }

                if aborted_by_user {
                    output = "Aborted by user override.".into();
                } else if let Some(node) = matched_node {
                    if node.is_protected {
                        return Err(anyhow!(
                            "Blocked: '{}' is a protected password field",
                            node.name
                        ));
                    }
                    // DIVE3 §3.1: Re-verify live UIA properties right before clicking so
                    // moving/reordering lists or morphed destructive labels abort safely.
                    let mut live_center = node.center();
                    let verification = self.uia.verify_target(&node.id, &node.role, &node.name, node.rect).await;
                    if independent && matches!(&verification, Err(_) | Ok(opendive_uia::TargetVerification::NotCached)) {
                        return Err(anyhow!("Stale accessibility target. Refresh controls before clicking."));
                    }
                    if let Ok(ver) = verification {
                        match ver {
                            opendive_uia::TargetVerification::Matched { center } => {
                                live_center = center;
                            }
                            opendive_uia::TargetVerification::StaleTarget { reason } => {
                                // Chromium/Dia popup menus (e.g. YouTube "Switch account") often
                                // rebuild transient UIA element handles on minor ticks while the
                                // exact control is still visible in the same window. Attempt one
                                // fast live exact-(role,name) re-resolution before failing!
                                let mut rescued = None;
                                if !independent && !node.name.trim().is_empty() {
                                    if let Ok(fresh) = self.uia.snapshot_foreground(80).await {
                                        let same_win = last_snap.map_or(true, |s| {
                                            s.window.hwnd == fresh.window.hwnd
                                                || s.window.process_name.eq_ignore_ascii_case(&fresh.window.process_name)
                                        });
                                        if same_win {
                                            let matches: Vec<&opendive_uia::UiNode> = fresh
                                                .nodes
                                                .iter()
                                                .filter(|n| {
                                                    n.is_enabled
                                                        && n.role == node.role
                                                        && n.name.eq_ignore_ascii_case(&node.name)
                                                        && !n.is_protected
                                                        && !n.rect.is_empty()
                                                })
                                                .collect();
                                            if matches.len() == 1 {
                                                rescued = Some(matches[0].center());
                                            }
                                        }
                                    }
                                }
                                if let Some(center) = rescued {
                                    live_center = center;
                                } else {
                                    return Err(anyhow!(
                                        "stale_target: {reason}; refresh controls before clicking"
                                    ));
                                }
                            }
                            opendive_uia::TargetVerification::ProtectedField { name } => {
                                return Err(anyhow!(
                                    "Blocked: '{}' is a protected password field",
                                    name
                                ));
                            }
                            opendive_uia::TargetVerification::NotCached => {}
                        }
                    }
                    // Chromium/Dia web apps (WhatsApp Web, Slack, Discord, Gmail) expose stub
                    // LegacyIAccessible.DoDefaultAction on `item`/`group`/`text`/`custom` rows
                    // that report S_OK without firing React onClick — use hardware mouse_click!
                    #[cfg(target_os = "linux")]
                    check_cancel()?;
                    let is_explorer_file_item = last_snap.is_some_and(|s| {
                        s.window.process_name.eq_ignore_ascii_case("explorer.exe")
                            && matches!(node.role.as_str(), "item" | "edit" | "group")
                    });
                    let prefer_hw_click = double
                        || right
                        || (!independent && is_explorer_file_item)
                        || !independent && last_snap.is_some_and(|s| {
                            is_chromium_or_browser(&s.window.process_name)
                                && !matches!(
                                    node.role.as_str(),
                                    "btn" | "link" | "tab" | "menu" | "chk" | "rad"
                                )
                        });
                    if !prefer_hw_click {
                        // Prefer instant UIA pattern first, fall back cleanly to a real hardware click.
                        // CRITICAL: On Chromium/Electron React apps (T3 Code, VS Code, Dia, Chrome, Discord),
                        // `LegacyIAccessible.DoDefaultAction` often returns S_OK without firing React's
                        // pointer `onClick` (e.g. "Show full message") — always use verified `mouse_click`
                        // whenever invoke only fell back to `LegacyIAccessible`!
                        let is_chromium = last_snap
                            .is_some_and(|s| is_chromium_or_browser(&s.window.process_name));
                        let activation = if independent && node.role == "edit" {
                            self.uia.focus(&node.id).await
                        } else if independent && node.actions.contains(&opendive_uia::UiAction::Select)
                            // Invoking a file opens it. One click only selects it.
                            && (is_explorer_file_item || !node.actions.contains(&opendive_uia::UiAction::Invoke))
                        {
                            self.uia.select(&node.id).await
                        } else {
                            self.uia.invoke(&node.id).await
                        };
                        match activation {
                            Ok(res)
                                if res.used_pattern
                                    && !(is_chromium && res.message.contains("LegacyIAccessible")) =>
                            {
                                output = format!("{} (\"{}\")", res.message, node.name);
                            }
                            _ => {
                                ensure_foreground_pointer_allowed(cfg.pointer_independent_mode, "click fallback")?;
                                let (cx, cy) = live_center;
                                mouse_click(window, cx, cy, false, false)?;
                                output = format!("Sent click to \"{}\" at ({},{})", node.name, cx, cy);
                            }
                        }
                    } else {
                        ensure_foreground_pointer_allowed(cfg.pointer_independent_mode, "pointer click")?;
                        let (cx, cy) = live_center;
                        mouse_click(window, cx, cy, right, double)?;
                        output = format!("Sent click to \"{}\" at ({},{})", node.name, cx, cy);
                    }
                } else if let Some((cx, cy)) = explicit_xy {
                    #[cfg(target_os = "linux")]
                    let touch = independent && !right && !double;
                    #[cfg(not(target_os = "linux"))]
                    let touch = false;
                    if touch {
                        #[cfg(target_os = "linux")]
                        {
                            let target = &last_snap.ok_or_else(|| anyhow!("No window for independent tap"))?.window;
                            opendive_cursor::input::independent_tap(target, cx, cy, || check_cancel().is_err())
                                .await.map_err(|e| anyhow!("No accessible control. Independent tap unavailable ({e}). Do not repeat blind clicks or search the page for a control."))?;
                        }
                        output = format!("Sent independent touch at ({cx},{cy}). Verify the result visually.");
                    } else {
                        // Safety guard (multi-monitor sign-drop protection): block raw `(x, y)`
                        // coordinate clicks that fall far outside the active window bounds (e.g.
                        // dropping a minus sign `y=+1085` when active window is on an upper monitor
                        // at `y=-2171..-61`, which would otherwise click the desktop and select files!).
                        if let Some(win) = last_snap.map(|s| s.window.rect).filter(|r| !r.is_empty()) {
                            let margin = 120;
                            let dropped_y_sign = win.bottom < 0 && cy > 0;
                            let dropped_x_sign = win.right < 0 && cx > 0;
                            let way_outside = cx < win.left - margin
                                || cx > win.right + margin
                                || cy < win.top - margin
                                || cy > win.bottom + margin;
                            if dropped_y_sign || dropped_x_sign || way_outside {
                                return Err(anyhow!(
                                    "Blocked off-window click at ({cx},{cy}): active window is [{},{}..{},{}] — check coordinate signs (upper/left monitors use negative coords!) and stay inside WIN bounds!",
                                    win.left, win.top, win.right, win.bottom
                                ));
                            }
                        }
                        ensure_foreground_pointer_allowed(cfg.pointer_independent_mode, "coordinate click")?;
                        mouse_click(window, cx, cy, right, double)?;
                        output = format!("Sent click to ({},{})", cx, cy);
                    }
                } else {
                    return Err(anyhow!(
                        "click target not found (id={:?}, name={:?}); check latest UIA IDs or pass (x,y)",
                        id,
                        name
                    ));
                }
                need_dom_refresh = !aborted_by_user;
                settle_ms = 24;
            }

            "type_text" => {
                let text = args.get("text").and_then(|v| v.as_str()).unwrap_or("");
                let id = args.get("id").and_then(|v| v.as_str());
                let name = args.get("name").and_then(|v| v.as_str());
                let clear = args.get("clear").and_then(|v| v.as_bool()).unwrap_or(false);
                let press_enter = args.get("press_enter").and_then(|v| v.as_bool()).unwrap_or(false);

                summary = format!("Typing \"{}\"", short_label(text, 18));
                let matched_node = last_snap.and_then(|s| s.find_field(id, name));

                if let Some(node) = matched_node.filter(|n| n.role == "edit" && n.name.to_lowercase().contains("comment")) {
                    if !matches!(self.uia.verify_target(&node.id,&node.role,&node.name,node.rect).await,
                        Ok(opendive_uia::TargetVerification::Matched { center }) if center == node.center()) {
                        return Err(anyhow!("Comment editor moved or expired. Refresh the thread before typing."));
                    }
                }
                let mut value_set = false;
                if let Some(node) = matched_node {
                    if node.is_protected {
                        return Err(anyhow!(
                            "Blocked: '{}' is a protected password field; enter credentials manually",
                            node.name
                        ));
                    }
                    let (cx, cy) = node.center();
                    if !aborted_by_user {
                        // NEVER use UIA `ValuePattern::SetValue` on Chromium/Electron/browser editors
                        // (WhatsApp Web Lexical, Slack, Discord, Docs, Gmail) — Chromium returns S_OK
                        // without firing React/Lexical input events, leaving the box visually blank!
                        let is_browser_editor = last_snap
                            .is_some_and(|s| is_chromium_or_browser(&s.window.process_name));
                        if clear && node.role == "edit" && !press_enter && !is_browser_editor {
                            value_set = self.uia.set_value(&node.id, text).await?.used_pattern;
                        }
                        if !value_set {
                            if window != 0 {
                                focus_for_keys(window)?;
                            }
                            let focused = self.uia.focus(&node.id).await;
                            #[cfg(target_os = "linux")]
                            check_cancel()?;
                            if independent {
                                anyhow::ensure!(focused?.used_pattern, "Unable to focus the requested field");
                            } else {
                                let _ = mouse_click(window, cx, cy, false, false);
                            }
                            tokio::time::sleep(Duration::from_millis(if cfg!(windows) { 4 } else { 25 })).await;
                            if cfg!(windows) {
                                self.wait_for_focus(node).await?;
                            }
                        }
                    }
                } else if id.is_some() || name.is_some() {
                    return Err(anyhow!("Typing target missing from the observed window"));
                } else {
                    focus_for_keys(window)?;
                }

                if aborted_by_user {
                    output = "Aborted by user override.".into();
                } else {
                    #[cfg(target_os = "linux")]
                    check_cancel()?;
                    if clear && !value_set {
                        send_hotkey(SELECT_ALL)?;
                        if text.is_empty() { send_hotkey("backspace")?; }
                    }
                    if !value_set && !text.is_empty() {
                        #[cfg(target_os = "linux")]
                        check_cancel()?;
                        let formula = last_snap.is_some_and(|s| formula_editor(s)) && text.contains(['^', '/', '_', '(']);
                        if formula {
                            // Typed one by one, "^" and "/" open a box of their own, and the rest lands inside it.
                            clipboard_write_text(text)?;
                            send_hotkey(PASTE)?;
                            tokio::time::sleep(Duration::from_millis(150)).await;
                        } else {
                            type_unicode_text(text)?;
                        }
                        // Browsers handle keys late. Without this the next step could move the focus
                        // while the last characters are still on their way.
                        if cfg!(windows) && !formula && matched_node.is_some() && !text.contains(['\n', '\t'])
                            && last_snap.is_some_and(|s| is_chromium_or_browser(&s.window.process_name))
                        {
                            self.wait_for_typed(text).await;
                        }
                    }
                    if press_enter {
                        #[cfg(target_os = "linux")]
                        check_cancel()?;
                        send_hotkey("enter")?;
                    }
                    output = format!(
                        "Typed {} chars{}",
                        text.chars().count(),
                        if press_enter { " + Enter" } else { "" }
                    );
                }
                need_dom_refresh = !aborted_by_user;
                settle_ms = if press_enter { 50 } else { 16 };
            }

            "toggle" => {
                let id = args.get("id").and_then(|v| v.as_str());
                let name = args.get("name").and_then(|v| v.as_str());
                let node = last_snap
                    .and_then(|s| s.find_node(id, name))
                    .ok_or_else(|| anyhow!("toggle target not found"))?;
                let wanted = args["expect_checked"].as_bool();
                let current = node.state.as_deref().and_then(crate::verify::checked_value);
                let already_set = wanted.is_some() && wanted == current;
                if wanted.is_some() && current.is_none() {
                    return Err(anyhow!("Cannot verify current toggle state. Refresh before changing it."));
                }
                summary = format!("Toggling \"{}\"", short_label(&node.name, 20));
                if !already_set && cfg.animate_cursor {
                    if let Some(animator) = cursor.filter(|_| !node.rect.is_empty()) {
                        let (cx, cy) = node.center();
                        if !animator.glide_to(cx, cy, cfg.cursor_glide_ms, &summary, true) {
                            aborted_by_user = true;
                        }
                    }
                }
                if aborted_by_user {
                    output = "Aborted by user override.".into();
                } else {
                    if already_set {
                        output = format!("{} is already in the requested state", node.name);
                    } else {
                        match self.uia.toggle(&node.id).await {
                            Ok(res) if res.used_pattern => output = res.message,
                            _ => {
                                let (cx, cy) = node.center();
                                check_pointer_fallback()?;
                                mouse_click(window, cx, cy, false, false)?;
                                output = format!("Clicked to toggle \"{}\"", node.name);
                            }
                        }
                    }
                }
                need_dom_refresh = !aborted_by_user && !already_set;
                settle_ms = 24;
            }

            "select" => {
                let id = args.get("id").and_then(|v| v.as_str());
                let name = args.get("name").and_then(|v| v.as_str());
                let node = last_snap
                    .and_then(|s| s.find_node(id, name))
                    .ok_or_else(|| anyhow!("select target not found"))?;
                summary = format!("Selecting \"{}\"", short_label(&node.name, 20));
                cue((!node.rect.is_empty()).then(|| node.center()), &summary, true)?;
                match self.uia.select(&node.id).await {
                    Ok(res) if res.used_pattern => output = res.message,
                    _ => {
                        let (cx, cy) = node.center();
                        check_pointer_fallback()?;
                        mouse_click(window, cx, cy, false, false)?;
                        output = format!("Clicked to select \"{}\"", node.name);
                    }
                }
                need_dom_refresh = true;
                settle_ms = 24;
            }

            "expand" => {
                let id = args.get("id").and_then(|v| v.as_str());
                let name = args.get("name").and_then(|v| v.as_str());
                let expand = args.get("expand").and_then(|v| v.as_bool()).unwrap_or(true);
                let node = last_snap
                    .and_then(|s| s.find_node(id, name))
                    .ok_or_else(|| anyhow!("expand target not found"))?;
                summary = format!("{} \"{}\"", if expand { "Expanding" } else { "Collapsing" }, short_label(&node.name, 18));
                cue((!node.rect.is_empty()).then(|| node.center()), &summary, true)?;
                match self.uia.expand(&node.id, expand).await {
                    Ok(res) if res.used_pattern => output = res.message,
                    _ => {
                        let (cx, cy) = node.center();
                        check_pointer_fallback()?;
                        mouse_click(window, cx, cy, false, false)?;
                        output = format!("Clicked to toggle expand \"{}\"", node.name);
                    }
                }
                need_dom_refresh = true;
                settle_ms = 24;
            }

            "hotkey" | "escape" | "press" | "press_key" | "keypress" | "key" => {
                let keys_owned = if tool == "escape" {
                    "escape".to_string()
                } else {
                    extract_hotkey_string(args)
                };
                let keys = keys_owned.as_str();
                let explicit_hover = match (
                    args.get("x").and_then(|v| v.as_i64()),
                    args.get("y").and_then(|v| v.as_i64()),
                ) {
                    (Some(x), Some(y)) => Some((x.try_into()?, y.try_into()?)),
                    _ => None,
                };
                // Hover-routed apps (Blender GHOST 3D viewport, Krita, Excalidraw, Figma, etc.)
                // route shortcuts to whichever panel the pointer is hovering over — automatically
                // hover the active viewport center inside BatchCursorScope if no explicit (x,y) was given.
                let hover_xy = explicit_hover.or_else(|| {
                    last_snap.and_then(|snap| viewport_hover_point(snap))
                });
                summary = format!("Pressing {}", keys);
                #[cfg(target_os = "linux")]
                if frame_follows_keys {
                    // Never steal focus to continue a rapid sequence after a
                    // switch. Revalidate each key against the live foreground.
                    let live = self.uia.foreground_window_info().await?;
                    anyhow::ensure!(window != 0 && live.hwnd == window
                        && !cfg.is_app_excluded(&live.process_name, &live.title)
                        && !opendive_uia::is_self_window(&live),
                        "Active window changed before keyboard input");
                    check_cancel()?;
                }
                if !frame_follows_keys {
                    focus_for_keys(window)?;
                }
                if let Some((hx, hy)) = hover_xy.filter(|_| !independent) {
                    let _scope = BatchCursorScope::enter();
                    let _ = hover_point(window, hx, hy);
                    send_hotkey(keys)?;
                } else {
                    send_hotkey(keys)?;
                }
                if last_snap.is_some_and(is_3d_viewport_app) {
                    let kl = keys.trim().to_ascii_lowercase();
                    let extra_ms = match kl.as_str() {
                        "ctrl+pageup" | "ctrl+pagedown" | "alt+p" => 240,
                        "alt+n" | "z" | "escape" | "esc" => 120,
                        _ => 0,
                    };
                    if extra_ms > 0 {
                        tokio::time::sleep(Duration::from_millis(extra_ms)).await;
                    }
                }
                output = format!("Sent hotkey '{}'", keys);
                need_dom_refresh = true;
                // Preserve the key-down/up interval and the final accessibility
                // refresh. The requested frame replaces the additional CV poll.
                settle_ms = if frame_follows_keys { 0 } else { 24 };
            }

            "scroll" => {
                let dir = args
                    .get("direction")
                    .and_then(|v| v.as_str())
                    .unwrap_or("down");
                let raw_amount = args.get("amount").and_then(|v| v.as_i64()).unwrap_or(3) as i32;
                let amount = normalize_scroll_ticks(raw_amount);
                let id = args.get("id").and_then(|v| v.as_str());
                let name = args.get("name").and_then(|v| v.as_str());
                let explicit_xy = args
                    .get("x")
                    .and_then(|v| v.as_i64())
                    .zip(args.get("y").and_then(|v| v.as_i64()))
                    .map(|(x, y)| (x as i32, y as i32));
                let require_panel = args
                    .get("require_panel")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                summary = format!("Scrolling {}", dir);
                if let Some(snap) = last_snap {
                    let (point, target_kind, panel_rect) = resolve_scroll_target_detailed(
                        snap,
                        id,
                        name,
                        explicit_xy,
                        require_panel,
                        None,
                    )?;
                    scroll_panel_rect = Some(panel_rect);
                    scroll_point = Some(point);
                    // An inferred viewport center is not a visible target.
                    cue((explicit_xy.is_some() || id.is_some() || name.is_some()).then_some(point), &summary, false)?;
                    // Chromium/Electron UIA ScrollPattern frequently reports success without moving
                    // web scrollers (e.g. LinkedIn/YouTube/Dia). Use hardware SendInput wheel at target
                    // directly for browser/Electron hosts, and UIA ScrollPattern for native Win32 lists.
                    let accessible = if independent {
                        id.or_else(|| snap.find_node(None, name).map(|n| n.id.as_str()))
                            .or_else(|| {
                                if explicit_xy.is_none() && !require_panel {
                                    snap.nodes
                                        .iter()
                                        .filter(|n| {
                                            n.is_enabled
                                                && n.actions.contains(&opendive_uia::UiAction::Scroll)
                                                && n.rect.contains_point(point.0, point.1)
                                        })
                                        .min_by_key(|n| n.rect.area())
                                        .map(|n| n.id.as_str())
                                } else {
                                    None
                                }
                            })
                    } else {
                        id.filter(|_| explicit_xy.is_none() && !is_chromium_or_browser(&snap.window.process_name))
                    };
                    let scrolled = if let Some(elem_id) = accessible {
                        self.uia.scroll(elem_id, dir).await.ok().filter(|res| res.used_pattern)
                    } else { None };
                    if let Some(res) = scrolled {
                        output = res.message;
                    } else if cfg!(target_os = "linux") && independent && id.is_none() && name.is_none()
                        && explicit_xy.is_none() && !require_panel && snap.window.is_foreground
                        && matches!(dir, "up" | "down")
                    {
                        // Only unscoped page navigation can safely use keyboard scrolling.
                        #[cfg(target_os = "linux")]
                        check_cancel()?;
                        send_hotkey(if dir == "down" { "pagedown" } else { "pageup" })?;
                        output = format!("Sent page {dir} to the active window");
                    } else {
                        check_pointer_fallback()?;
                        mouse_scroll(window, point, dir, amount)?;
                        output = format!("Sent scroll {} x{} at ({},{}) [{}]",
                            dir, amount, point.0, point.1, target_kind);
                    }
                } else if require_panel {
                    return Err(anyhow!("panel_unresolved: missing foreground tree"));
                } else if id.is_none() && name.is_none() {
                    let (fg_hwnd, l, t, r, b) = foreground_window_rect()
                        .ok_or_else(|| anyhow!("Scroll requires an active foreground window"))?;
                    let center = explicit_xy.unwrap_or(((l + r) / 2, (t + b) / 2));
                    cue(None, &summary, false)?;
                    ensure_foreground_pointer_allowed(cfg.pointer_independent_mode, tool)?;
                    mouse_scroll(fg_hwnd, center, dir, amount)?;
                    output = format!("Sent scroll {} x{} at ({},{})", dir, amount, center.0, center.1);
                } else {
                    return Err(anyhow!("Scroll by element id/name requires an observed window"));
                }
                need_dom_refresh = true;
                settle_ms = 24;
            }

            "drag" => {
                ensure_foreground_pointer_allowed(cfg.pointer_independent_mode, "drag")?;
                let req = parse_drag_request(args, last_snap)?;
                let mod_prefix = req
                    .modifiers
                    .as_deref()
                    .filter(|m| !m.is_empty())
                    .map(|m| format!("{m}+"))
                    .unwrap_or_default();
                summary = if req.button != MouseButton::Left || !mod_prefix.is_empty() {
                    format!(
                        "{}{} drag ({},{})->({},{})",
                        mod_prefix,
                        req.button.label(),
                        req.fx,
                        req.fy,
                        req.tx,
                        req.ty
                    )
                } else {
                    format!("Dragging ({},{})->({},{})", req.fx, req.fy, req.tx, req.ty)
                };
                let opts = DragOptions {
                    button: Some(req.button),
                    modifiers: req.modifiers.as_deref(),
                    hold_ms: req.hold_ms,
                    step_ms: req.step_ms,
                    steps: req.steps,
                    duration_ms: args.get("duration_ms").and_then(|v| v.as_u64()),
                    easing: args
                        .get("easing")
                        .and_then(|v| v.as_str())
                        .map(EaseCurve::from_str_loose)
                        .unwrap_or_default(),
                    relative: req.relative,
                };
                cue(Some((req.fx, req.fy)), &format!("{} drag", req.button.label()), false)?;
                let res = mouse_drag_cancellable(window, req.fx, req.fy, req.tx, req.ty, &opts, cursor, || {
                    cancel_hub.as_ref().is_some_and(|h| h.is_cancelled())
                });
                if res.is_err() {
                    let _ = emergency_release_all_inputs();
                }
                res?;
                output = summary.clone();
                need_dom_refresh = true;
                settle_ms = if req.is_3d { 48 } else { 24 };
            }

            "hold_key" => {
                let key = args
                    .get("key")
                    .or_else(|| args.get("keys"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim();
                if key.is_empty() {
                    return Err(anyhow!("hold_key requires non-empty 'key'"));
                }
                let duration_ms = args
                    .get("duration_ms")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(300)
                    .clamp(20, 5000);
                summary = format!("Holding '{}' ({}ms)", key, duration_ms);
                let res = hold_key(window, key, duration_ms, || {
                    cancel_hub.as_ref().is_some_and(|h| h.is_cancelled())
                });
                if res.is_err() {
                    let _ = emergency_release_all_inputs();
                }
                let held_ms = res?;
                output = format!("Held '{}' for {}ms and released cleanly.", key, held_ms);
                need_dom_refresh = true;
                settle_ms = 20;
            }

            "relative_move" => {
                ensure_foreground_pointer_allowed(cfg.pointer_independent_mode, "relative_move")?;
                let dx = args.get("dx").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                let dy = args.get("dy").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                let duration_ms = args
                    .get("duration_ms")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(160)
                    .clamp(16, 4000);
                let easing = args
                    .get("easing")
                    .and_then(|v| v.as_str())
                    .map(EaseCurve::from_str_loose)
                    .unwrap_or(EaseCurve::EaseInOut);
                summary = format!("Moving pointer ({:+},{:+})", dx, dy);
                relative_move(window, dx, dy, duration_ms, easing, || {
                    cancel_hub.as_ref().is_some_and(|h| h.is_cancelled())
                })?;
                output = format!("Moved pointer relatively by ({:+},{:+}) over {}ms.", dx, dy, duration_ms);
                need_dom_refresh = false;
                settle_ms = 16;
            }

            "drag_drop" => {
                ensure_foreground_pointer_allowed(cfg.pointer_independent_mode, "drag_drop")?;
                // Support dragging ONE OR MULTIPLE files/items natively without copy/paste!
                let mut src_points: Vec<(i32, i32)> = Vec::new();
                let mut src_labels: Vec<String> = Vec::new();
                if let Some(arr) = args.get("from_ids").and_then(|v| v.as_array()) {
                    for v in arr {
                        if let Some(id) = v.as_str() {
                            if let Some(n) = last_snap.and_then(|s| s.find_node(Some(id), None)) {
                                src_points.push(n.center());
                                src_labels.push(short_label(&n.name, 14));
                            }
                        }
                    }
                }
                if let Some(arr) = args.get("from_names").and_then(|v| v.as_array()) {
                    for v in arr {
                        if let Some(nm) = v.as_str() {
                            if let Some(n) = last_snap.and_then(|s| s.find_node(None, Some(nm))) {
                                let pt = n.center();
                                if !src_points.contains(&pt) {
                                    src_points.push(pt);
                                    src_labels.push(short_label(&n.name, 14));
                                }
                            }
                        }
                    }
                }
                if let Some(arr) = args.get("from_points").and_then(|v| v.as_array()) {
                    for v in arr {
                        if let Some(pair) = v.as_array() {
                            if let (Some(x), Some(y)) = (
                                pair.first().and_then(|n| n.as_i64()),
                                pair.get(1).and_then(|n| n.as_i64()),
                            ) {
                                src_points.push((x as i32, y as i32));
                            }
                        }
                    }
                }
                if src_points.is_empty() {
                    let from_id = args.get("from_id").or_else(|| args.get("id")).and_then(|v| v.as_str());
                    let from_name = args.get("from_name").or_else(|| args.get("name")).and_then(|v| v.as_str());
                    let from_node = last_snap.and_then(|s| s.find_node(from_id, from_name));
                    let (fx, fy) = if let Some(n) = from_node {
                        src_labels.push(short_label(&n.name, 16));
                        n.center()
                    } else {
                        let x = args.get("from_x").and_then(|v| v.as_i64()).ok_or_else(|| {
                            anyhow!("drag_drop requires from_id/from_ids/from_name/from_names or from_x/from_y")
                        })? as i32;
                        let y = args.get("from_y").and_then(|v| v.as_i64()).ok_or_else(|| {
                            anyhow!("drag_drop requires from_id/from_ids/from_name/from_names or from_x/from_y")
                        })? as i32;
                        (x, y)
                    };
                    src_points.push((fx, fy));
                }
                let (fx, fy) = src_points[0];

                let to_window_q = args
                    .get("to_window")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_ascii_lowercase())
                    .filter(|s| !s.is_empty());

                let (dst_hwnd, default_dst_xy) = if let Some(ref q) = to_window_q {
                    let wins = self.uia.list_windows().await?;
                    let is_generic_browser = matches!(q.as_str(), "browser" | "my browser" | "web browser");
                    let other_win = wins
                        .iter()
                        .find(|w| {
                            w.hwnd != window
                                && (if is_generic_browser {
                                    is_chromium_or_browser(&w.process_name)
                                } else {
                                    window_matches_query(w, q)
                                })
                        })
                        .cloned();
                    if let Some(target_win) = other_win {
                        (Some(target_win.hwnd), Some(target_win.rect.center()))
                    } else if wins.iter().any(|w| {
                        w.hwnd == window
                            && (if is_generic_browser {
                                is_chromium_or_browser(&w.process_name)
                            } else {
                                window_matches_query(w, q)
                            })
                    }) {
                        // Model passed `to_window` naming the CURRENT active window (same-window
                        // drag, e.g. dragging files into a folder inside the same File Explorer
                        // window) — treat cleanly as same-window drag!
                        (None, None)
                    } else {
                        let open_list: Vec<String> = wins
                            .iter()
                            .filter(|w| w.hwnd != window && !w.title.is_empty())
                            .take(6)
                            .map(|w| format!("\"{}\"", short_label(&w.title, 28)))
                            .collect();
                        return Err(anyhow!(
                            "no destination window matching '{}' (open windows: {})",
                            q,
                            open_list.join(", ")
                        ));
                    }
                } else {
                    (None, None)
                };

                let to_id = args.get("to_id").and_then(|v| v.as_str());
                let to_name = args.get("to_name").and_then(|v| v.as_str());
                let to_node = last_snap.and_then(|s| s.find_node(to_id, to_name));
                let (tx, ty) = if let (Some(x), Some(y)) = (
                    args.get("to_x").and_then(|v| v.as_i64()),
                    args.get("to_y").and_then(|v| v.as_i64()),
                ) {
                    (x as i32, y as i32)
                } else if let Some(n) = to_node {
                    n.center()
                } else if let Some(xy) = default_dst_xy {
                    xy
                } else {
                    return Err(anyhow!(
                        "drag_drop requires to_window, to_id/to_name, or to_x/to_y"
                    ));
                };

                let src_label = if src_points.len() > 1 {
                    format!("{} items", src_points.len())
                } else {
                    src_labels
                        .first()
                        .cloned()
                        .unwrap_or_else(|| format!("({fx},{fy})"))
                };
                let dst_label = to_window_q
                    .as_deref()
                    .map(|q| short_label(q, 16))
                    .or_else(|| to_node.map(|n| short_label(&n.name, 16)))
                    .unwrap_or_else(|| format!("({tx},{ty})"));
                summary = format!("Dropping {} -> {}", src_label, dst_label);
                cue(Some((fx, fy)), "Dragging to destination", false)?;
                if src_points.len() > 1 {
                    mouse_multi_drag_drop_tracked(window, &src_points, dst_hwnd, tx, ty, cursor)?;
                    output = format!(
                        "Multi-selected {} item(s) and dragged them directly onto {} at ({},{}) without copy/paste.",
                        src_points.len(), dst_label, tx, ty
                    );
                } else {
                    mouse_drag_drop_tracked(window, fx, fy, dst_hwnd, tx, ty, cursor)?;
                    output = format!(
                        "Dragged {} from ({},{}) and dropped onto {} at ({},{}).",
                        src_label, fx, fy, dst_label, tx, ty
                    );
                }
                need_dom_refresh = true;
                settle_ms = 60;
            }

            "clipboard_copy_files" => {
                let mut paths: Vec<String> = Vec::new();
                if let Some(arr) = args.get("paths").and_then(|v| v.as_array()) {
                    for p in arr {
                        if let Some(s) = p.as_str().filter(|s| !s.trim().is_empty()) {
                            paths.push(s.to_string());
                        }
                    }
                } else if let Some(single) = args.get("path").and_then(|v| v.as_str()) {
                    if !single.trim().is_empty() {
                        paths.push(single.to_string());
                    }
                }
                let paste = args.get("paste").and_then(|v| v.as_bool()).unwrap_or(false);
                let as_image = args.get("as_image").and_then(|v| v.as_bool()).unwrap_or(false);
                let single_img = paths.len() == 1 && {
                    let low = paths[0].to_ascii_lowercase();
                    low.ends_with(".png") || low.ends_with(".jpg") || low.ends_with(".jpeg")
                };
                if as_image && single_img {
                    let (p, w, h) = clipboard_write_image_file(&paths[0])?;
                    summary = if paste {
                        format!("Pasting image ({w}x{h})")
                    } else {
                        format!("Copied image ({w}x{h})")
                    };
                    if paste {
                        if window != 0 {
                            let _ = focus_window_by_hwnd(window);
                        }
                        send_hotkey(PASTE)?;
                        need_dom_refresh = true;
                        settle_ms = 50;
                    }
                    output = format!(
                        "Copied image pixels ({w}x{h}) from {} to clipboard{}.",
                        p.display(),
                        if paste { " and pasted" } else { "" }
                    );
                } else {
                    let resolved = clipboard_write_files(&paths)?;
                    summary = if paste {
                        format!("Pasting {} file(s)", resolved.len())
                    } else {
                        format!("Copied {} file(s)", resolved.len())
                    };
                    if paste {
                        if window != 0 {
                            let _ = focus_window_by_hwnd(window);
                        }
                        send_hotkey(PASTE)?;
                        need_dom_refresh = true;
                        settle_ms = 50;
                    }
                    let names: Vec<String> = resolved
                        .iter()
                        .map(|p| p.display().to_string())
                        .collect();
                    output = format!(
                        "Placed {} file(s) on the clipboard{}: {}",
                        resolved.len(),
                        if paste { " and pasted" } else { "" },
                        names.join(", ")
                    );
                }
            }

            "whiteboard" | "picture" => {
                // The whole content goes in with one paste, laid out by OpenDive.
                let snap = last_snap.ok_or_else(|| anyhow!("no window to paste into"))?;
                let page = snap.nodes.iter().filter(|n| n.role == "doc").max_by_key(|n| n.rect.width() as i64 * n.rect.height() as i64);
                let clear = args["clear"] == true;
                let board = tool == "whiteboard";
                if board {
                    let address = page.and_then(|n| n.value.as_deref()).unwrap_or("");
                    anyhow::ensure!(snap.window.title.to_lowercase().contains("excalidraw") || address.contains("excalidraw.com"),
                        "\"{}\" is in front, not Excalidraw. Call switch_tab {{\"target\":\"excalidraw\",\"fallback_url\":\"https://excalidraw.com/\"}} first", snap.window.title);
                }
                let paint = snap.window.process_name.to_lowercase().contains("mspaint");
                if board {
                    clipboard_write_text(&crate::board::whiteboard(args)?)?;
                    summary = "Building the whiteboard".into();
                } else {
                    // Paint shows the size of its paper, "1152 × 648px".
                    let paper = snap.nodes.iter().filter(|_| paint).find_map(|n| crate::board::paper_size(&n.name)
                        .or_else(|| n.value.as_deref().and_then(crate::board::paper_size)));
                    let (w, h, pixels) = crate::board::picture(args["svg"].as_str().unwrap_or(""), paper.unwrap_or((1100, 620)))?;
                    opendive_cursor::clipboard_write_image_rgba(w as usize, h as usize, pixels)?;
                    summary = "Drawing the picture".into();
                }
                focus_for_keys(window)?;
                let stopped = || cancel_hub.as_ref().is_some_and(|hub| hub.is_cancelled());
                let pause = |ms| tokio::time::sleep(Duration::from_millis(ms));
                if let Some(rect) = page.map(|n| n.rect).filter(|_| board) {
                    // The keys belong to the board, not to the address bar or a text that is still open.
                    send_hotkey("escape")?;
                    mouse_click(window, (rect.left + rect.right) / 2, rect.bottom - 12, false, false)?;
                    send_hotkey("1")?;
                    pause(40).await;
                }
                anyhow::ensure!(!stopped(), "Stopped");
                if clear && (board || paint) {
                    send_hotkey("ctrl+a")?;
                    pause(60).await;
                    send_hotkey("delete")?;
                    pause(80).await;
                }
                // The content counts as done only once it can be seen. A program that is still starting can miss the keys.
                let before = middle_of(&snap.window.rect);
                let mut arrived = false;
                for _ in 0..2 {
                    send_hotkey(PASTE)?;
                    pause(if board { 250 } else { 350 }).await;
                    let until = Instant::now() + Duration::from_millis(1500);
                    loop {
                        arrived = before.as_ref().zip(middle_of(&snap.window.rect)).is_none_or(|(a, b)| looks_changed(a, &b));
                        if arrived || stopped() || Instant::now() > until { break; }
                        pause(120).await;
                    }
                    if arrived || stopped() { break; }
                    focus_for_keys(window)?;
                }
                anyhow::ensure!(arrived, "Nothing appeared in \"{}\". Look at the screen, then try once more", snap.window.title);
                if board {
                    // Everything fits on the screen.
                    send_hotkey("shift+1")?;
                    pause(150).await;
                }
                if board || paint { send_hotkey("escape")?; }
                output = if board { "The whiteboard is on the page, laid out and fitted to the screen.".into() } else { "The picture is pasted.".into() };
                need_dom_refresh = true;
                settle_ms = 60;
            }

            "draw_strokes" => {
                ensure_foreground_pointer_allowed(cfg.pointer_independent_mode, "draw_strokes")?;
                let smooth = args.get("smooth").and_then(|v| v.as_bool()).unwrap_or(true);
                let strokes = parse_draw_strokes_args(args)?;
                summary = format!("Drawing {} stroke(s)", strokes.len());
                cue(strokes.iter().flatten().next().copied(), "Drawing", false)?;
                let browser = last_snap.is_some_and(|s| is_chromium_or_browser(&s.window.process_name));
                let drawn = draw_paced(window, &strokes, smooth, cursor, browser,
                    || cancel_hub.as_ref().is_some_and(|hub| hub.is_cancelled()))?;
                output = format!("Drew {} smooth stroke(s) on canvas.", drawn);
                need_dom_refresh = true;
                settle_ms = 24;
            }

            "clipboard_read" => {
                let max_chars = args
                    .get("max_chars")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(4000) as usize;
                summary = "Reading clipboard".into();
                output = match clipboard_read(max_chars)? {
                    ClipboardContent::Text(t) => {
                        format!("Clipboard text ({} chars):\n{}", t.chars().count(), t)
                    }
                    ClipboardContent::Image { width, height } => {
                        format!("Clipboard contains an image ({width}x{height} px).")
                    }
                    ClipboardContent::Empty => "Clipboard is empty.".into(),
                };
            }

            "clipboard_write" => {
                let text = args.get("text").and_then(|v| v.as_str()).unwrap_or("");
                let paste = args.get("paste").and_then(|v| v.as_bool()).unwrap_or(false);
                let hover_xy = match (
                    args.get("x").and_then(|v| v.as_i64()),
                    args.get("y").and_then(|v| v.as_i64()),
                ) {
                    (Some(x), Some(y)) => Some((x.try_into()?, y.try_into()?)),
                    _ => None,
                };
                summary = if paste {
                    format!("Pasting {} chars", text.chars().count())
                } else {
                    format!("Copied {} chars", text.chars().count())
                };
                clipboard_write_text(text)?;
                if paste {
                    focus_for_keys(window)?;
                    if let Some((hx, hy)) = hover_xy.filter(|_| !independent) {
                        let _scope = BatchCursorScope::enter();
                        let _ = hover_point(window, hx, hy);
                        send_hotkey(PASTE)?;
                        tokio::time::sleep(Duration::from_millis(120)).await;
                    } else {
                        send_hotkey(PASTE)?;
                    }
                    need_dom_refresh = true;
                    settle_ms = 24;
                    output = format!("Copied {} chars to clipboard and pasted.", text.chars().count());
                } else {
                    output = format!("Copied {} chars to the clipboard.", text.chars().count());
                }
            }

            "snippet" => {
                let res_str = args
                    .get("resolution")
                    .and_then(|v| v.as_str())
                    .unwrap_or("360p");
                let resolution = ScreenResolution::from_str_loose(res_str);
                let copy_to_clipboard = args
                    .get("copy_to_clipboard")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                let save_path = args.get("save_path").and_then(|v| v.as_str());
                let max_width = args
                    .get("max_width")
                    .and_then(|v| v.as_u64())
                    .map(|v| v.clamp(240, 1920) as u32)
                    .unwrap_or(1920);
                let attach = args
                    .get("attach")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                let crop_mode = args
                    .get("crop")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase();
                let target_window = args
                    .get("window")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty());

                // Optional `window` argument: cleanly focus the target app window or browser tab first!
                let mut focused_snap: Option<UiSnapshot> = None;
                if let Some(win_q) = target_window {
                    let q_low = win_q.to_ascii_lowercase();
                    if !is_self_target_query(&q_low) {
                        let mut switched = false;
                        if let Ok(wins) = self.uia.list_windows().await {
                            if let Some(w) = wins.into_iter().find(|w| {
                                !opendive_uia::is_self_window(w)
                                    && (w.title.to_ascii_lowercase().contains(&q_low)
                                        || w.process_name.to_ascii_lowercase().contains(&q_low))
                            }) {
                                let _ = manage_window_hwnd(w.hwnd, WindowAction::Focus);
                                switched = true;
                            }
                        }
                        if !switched {
                            let _ = self.try_activate_existing_tab(win_q, None).await;
                        }
                        tokio::time::sleep(Duration::from_millis(160)).await;
                        focused_snap = self.uia.snapshot_foreground(50).await.ok();
                    }
                }
                let active_snap = focused_snap.as_ref().or(last_snap);
                if let Some(snap) = active_snap {
                    if cfg.is_app_excluded(&snap.window.process_name, &snap.window.title) {
                        return Err(anyhow!(
                            "Blocked: '{}' is in privacy excluded_apps; snippet capture refused",
                            snap.window.process_name
                        ));
                    }
                }
                if let Ok(fg) = self.uia.foreground_window_info().await {
                    if cfg.is_app_excluded(&fg.process_name, &fg.title) {
                        return Err(anyhow!(
                            "Blocked: '{}' is in privacy excluded_apps; snippet capture refused",
                            fg.process_name
                        ));
                    }
                }
                let scope = if let Some(reg) = parse_region_scope(args, active_snap) {
                    reg
                } else if matches!(crop_mode.as_str(), "canvas" | "content" | "viewport") {
                    smart_content_crop_scope(active_snap).unwrap_or(ScreenshotScope::Window)
                } else {
                    ScreenshotScope::Window
                };

                let cap_t0 = Instant::now();
                let res = capture_snippet_sized(
                    resolution,
                    scope,
                    copy_to_clipboard,
                    save_path,
                    max_width,
                )?;
                let cap_ms = cap_t0.elapsed().as_millis() as u64;
                let shot = res.screenshot;
                summary = format!(
                    "Snippet {}x{}{}",
                    shot.orig_width,
                    shot.orig_height,
                    if res.copied_to_clipboard { " (copied)" } else { "" }
                );
                let mut extra = Vec::new();
                if res.copied_to_clipboard {
                    extra.push("Copied crisp PNG image to the clipboard (ready to paste).".to_string());
                }
                if let Some(p) = res.saved_path {
                    extra.push(format!("Saved PNG to {p}."));
                }
                *self.last_shot.lock() = Some(ShotTransform {
                    orig_left: shot.orig_left,
                    orig_top: shot.orig_top,
                    orig_width: shot.orig_width as i32,
                    orig_height: shot.orig_height as i32,
                    img_width: shot.img_width as i32,
                    img_height: shot.img_height as i32,
                });
                output = format!(
                    "Snippet captured ({}, {}x{}, {} bytes). Screen origin=({},{}), region={}x{}. EASIEST & EXACT (no math needed): pass image pixels directly as click {{\"ix\":X,\"iy\":Y}} or annotate_screen {{\"img_rect\":[x1,y1,x2,y2],\"label\":\"...\"}} — OpenDive converts automatically! (Or manual screen coords: x = {} + ix*{}/{}, y = {} + iy*{}/{}.) {}",
                    shot.resolution,
                    shot.img_width,
                    shot.img_height,
                    shot.size_bytes,
                    shot.orig_left,
                    shot.orig_top,
                    shot.orig_width,
                    shot.orig_height,
                    shot.orig_left,
                    shot.orig_width,
                    shot.img_width.max(1),
                    shot.orig_top,
                    shot.orig_height,
                    shot.img_height.max(1),
                    extra.join(" ")
                );
                if attach {
                    let b64_len = shot.base64_data.len() as u64;
                    image_meta = Some(ExecutedImageMeta {
                        #[cfg(target_os = "linux")]
                        progress_frame: shot.progress_frame,
                        width: shot.img_width,
                        height: shot.img_height,
                        encode_ms: cap_ms,
                        encoded_bytes: b64_len,
                        is_snippet: true,
                    });
                    attached_image = Some(ChatImage {
                        mime_type: shot.mime_type,
                        base64_data: shot.base64_data,
                    });
                }
            }

            "annotate_screen" | "highlight" => {
                let duration_ms = args
                    .get("duration_ms")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(9000);
                let append = args.get("append").and_then(|v| v.as_bool()).unwrap_or(false);
                let shot_tr = *self.last_shot.lock();
                // If `name` was requested and isn't in the capped 82-node `last_snap` (e.g. GitHub
                // right-sidebar "Releases"), do one fast <35ms deep live UIA lookup first!
                let mut enriched_snap: Option<UiSnapshot> = None;
                let direct_name = args
                    .get("name")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                if let Some(nm) = direct_name {
                    let missing = last_snap.is_none_or(|s| s.find_node(None, Some(nm)).is_none());
                    if missing && window != 0 {
                        if let Ok(found) = self
                            .uia
                            .query_controls(
                                window,
                                vec![
                                    "link".into(),
                                    "btn".into(),
                                    "text".into(),
                                    "group".into(),
                                    "item".into(),
                                    "tab".into(),
                                ],
                                Some(nm.to_string()),
                                12,
                            )
                            .await
                        {
                            if !found.is_empty() {
                                let mut s = last_snap.cloned().unwrap_or_default();
                                for n in found {
                                    if !n.rect.is_empty() {
                                        s.nodes.push(n);
                                    }
                                }
                                enriched_snap = Some(s);
                            }
                        }
                    }
                }
                let snap_for_parse = enriched_snap.as_ref().or(last_snap);
                let visual_target = args
                    .get("visual")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let mut items = match parse_annotation_args(args, snap_for_parse, shot_tr) {
                    Ok(parsed) => parsed,
                    Err(parse_err) => {
                        if cfg.local_reflex_enabled
                            && opendive_providers::discover_dive_vision().has_vision()
                        {
                            if let Some(vis_desc) = visual_target.or(direct_name) {
                                let win_rect = snap_for_parse
                                    .map(|s| (s.window.rect.left, s.window.rect.top, s.window.rect.right, s.window.rect.bottom))
                                    .filter(|r| r.2 > r.0 && r.3 > r.1);
                                if let Some(((gx, gy), _ms, _zoomed)) =
                                    ground_visual_foveated(vis_desc, win_rect).await
                                {
                                    let top_color = args
                                        .get("color")
                                        .and_then(|v| v.as_str())
                                        .map(|s| s.to_string())
                                        .or_else(|| Some("cyan".to_string()));
                                    let lbl = args
                                        .get("label")
                                        .or_else(|| args.get("text"))
                                        .and_then(|v| v.as_str())
                                        .map(|s| s.trim().to_string())
                                        .filter(|s| !s.is_empty())
                                        .unwrap_or_else(|| vis_desc.to_string());
                                    vec![AnnotationItem::Box {
                                        x: gx - 56,
                                        y: gy - 20,
                                        width: 112,
                                        height: 40,
                                        color: top_color,
                                        label: Some(lbl),
                                        fill_alpha: args
                                            .get("fill_alpha")
                                            .and_then(|v| v.as_u64())
                                            .map(|v| v as u8),
                                    }]
                                } else {
                                    return Err(parse_err);
                                }
                            } else {
                                return Err(parse_err);
                            }
                        } else {
                            return Err(parse_err);
                        }
                    }
                };

                // Precision UIA snap: when a visual highlight box carries a short UI label (like
                // "Releases" or "Releases (6)") that was past the 82-node snapshot cap, query live
                // UIA and snap the box to the exact real element rect if found nearby (<600px) so
                // LLM mental-math or 480p-grid offsets drop to 0 pixels!
                let used_explicit_uia = args.get("id").is_some() || direct_name.is_some();
                if !used_explicit_uia && window != 0 && items.len() == 1 {
                    if let AnnotationItem::Box {
                        ref mut x,
                        ref mut y,
                        ref mut width,
                        ref mut height,
                        ref label,
                        ..
                    } = items[0]
                    {
                        if let Some(kw) = label.as_deref().and_then(extract_annotation_uia_keyword) {
                            if let Ok(found) = self
                                .uia
                                .query_controls(
                                    window,
                                    vec![
                                        "link".into(),
                                        "btn".into(),
                                        "text".into(),
                                        "group".into(),
                                        "item".into(),
                                        "tab".into(),
                                    ],
                                    Some(kw.clone()),
                                    12,
                                )
                                .await
                            {
                                let box_cx = *x + *width / 2;
                                let box_cy = *y + *height / 2;
                                let kw_low = kw.to_ascii_lowercase();
                                // Prefer a matching control whose center is closest to the visual box
                                // (within 600px so we never jump to an unrelated link in a far header!).
                                if let Some(best) = found
                                    .into_iter()
                                    .filter(|n| {
                                        !n.rect.is_empty()
                                            && n.rect.width() >= 12
                                            && n.rect.height() >= 10
                                            && n.name.to_ascii_lowercase().contains(&kw_low)
                                    })
                                    .filter_map(|n| {
                                        let (nx, ny) = n.center();
                                        let dist = ((nx - box_cx) as f64).hypot((ny - box_cy) as f64);
                                        (dist <= 600.0).then_some((dist, n))
                                    })
                                    .min_by(|a, b| a.0.total_cmp(&b.0))
                                    .map(|(_, n)| n)
                                {
                                    let pad = 8;
                                    *x = best.rect.left - pad;
                                    *y = best.rect.top - pad;
                                    *width = (best.rect.width() + pad * 2).max(28);
                                    *height = (best.rect.height() + pad * 2).max(24);
                                }
                            }
                        }
                    }
                }
                let count = opendive_cursor::annotate::show_with_pointer(
                    items, duration_ms, append, cursor, cfg.cursor_glide_ms,
                )?;
                summary = format!("Highlighted {} item(s) on screen", count);
                output = if duration_ms == 0 {
                    format!("Drew {} persistent click-through annotation(s) on screen.", count)
                } else {
                    format!(
                        "Drew {} click-through annotation(s) on screen (auto-fades in {}s).",
                        count,
                        (duration_ms + 500) / 1000
                    )
                };
            }

            "clear_annotations" => {
                clear_screen_annotations()?;
                self.numbers.clear();
                summary = "Cleared screen annotations".into();
                output = "Cleared all on-screen highlights and drawings.".into();
            }

            "show_numbers" => {
                let snap = match last_snap {
                    Some(s) => s.clone(),
                    None => self.uia.snapshot_foreground(90).await?,
                };
                if cfg.is_app_excluded(&snap.window.process_name, &snap.window.title) {
                    return Err(anyhow!(
                        "Blocked: '{}' is in privacy excluded_apps",
                        snap.window.process_name
                    ));
                }
                let cands = crate::numbers::build_som_candidates(&snap);
                if cands.is_empty() {
                    self.numbers.clear();
                    summary = "No numbered controls found".into();
                    output = "No interactive controls available to number on this window.".into();
                } else {
                    let anns = candidates_to_number_annotations(&cands);
                    let count = show_screen_annotations(
                        anns,
                        crate::numbers::NUMBER_OVERLAY_TTL.as_millis() as u64,
                        false,
                    )?;
                    self.numbers.set(snap.window.hwnd, cands.clone());
                    summary = format!("Showing {} numbered controls", count);
                    output = format!(
                        "Displayed {} numbered badges (auto-clears in 20s). {}",
                        count,
                        format_som_legend(&cands)
                    );
                }
            }

            "hide_numbers" => {
                self.numbers.clear();
                let _ = clear_screen_annotations();
                summary = "Hid control numbers".into();
                output = "Cleared numbered control badges.".into();
            }

            "click_number" => {
                let num = args
                    .get("number")
                    .and_then(|v| v.as_u64())
                    .ok_or_else(|| anyhow!("click_number requires a positive integer 'number'"))?
                    as usize;
                let Some((badge_hwnd, cand)) = self.numbers.resolve(num) else {
                    self.numbers.clear();
                    let _ = clear_screen_annotations();
                    return Err(anyhow!(
                        "Number #{num} is not active or has expired. Say 'Show numbers' first."
                    ));
                };
                let (mut cx, mut cy) = cand.center();
                let expected_rect = opendive_uia::Rect {
                    left: cand.rect.0,
                    top: cand.rect.1,
                    right: cand.rect.2,
                    bottom: cand.rect.3,
                };
                if let Ok(ver) = self
                    .uia
                    .verify_target(&cand.element_id, &cand.role, &cand.name, expected_rect)
                    .await
                {
                    match ver {
                        opendive_uia::TargetVerification::Matched { center } => {
                            cx = center.0;
                            cy = center.1;
                        }
                        opendive_uia::TargetVerification::StaleTarget { reason } => {
                            self.numbers.clear();
                            let _ = clear_screen_annotations();
                            return Err(anyhow!(
                                "stale_target for #{num}: {reason}; say 'Show numbers' to refresh"
                            ));
                        }
                        opendive_uia::TargetVerification::ProtectedField { name } => {
                            return Err(anyhow!(
                                "Blocked: '{}' is a protected password field",
                                name
                            ));
                        }
                        opendive_uia::TargetVerification::NotCached => {}
                    }
                }
                self.numbers.clear();
                let _ = clear_screen_annotations();
                summary = format!("Clicking #{} \"{}\"", num, short_label(&cand.name, 18));
                cue(Some((cx, cy)), &summary, true)?;
                let is_chromium = last_snap
                    .is_some_and(|s| is_chromium_or_browser(&s.window.process_name));
                match self.uia.invoke(&cand.element_id).await {
                    Ok(res)
                        if res.used_pattern
                            && !(is_chromium && res.message.contains("LegacyIAccessible")) =>
                    {
                        output = format!("{} (#{} \"{}\")", res.message, num, cand.name);
                    }
                    _ => {
                        ensure_foreground_pointer_allowed(
                            cfg.pointer_independent_mode,
                            "click_number",
                        )?;
                        let target_hwnd = if badge_hwnd != 0 { badge_hwnd } else { window };
                        mouse_click(target_hwnd, cx, cy, false, false)?;
                        output = format!("Clicked #{} \"{}\" at ({},{})", num, cand.name, cx, cy);
                    }
                }
                need_dom_refresh = true;
                settle_ms = 24;
            }

            "system" => {
                output = crate::system::run(args).await?;
                summary = output.clone();
            }

            "document" => {
                let word = args["format"] != "page" && self.apps.search(Some("word"), 6).iter()
                    .any(|a| matches!(a.name.to_lowercase().as_str(), "word" | "microsoft word" | "word 2016" | "word 2019" | "word 2021" | "word 2024"))
                    || args["format"] != "page" && !self.apps.search(Some("libreoffice writer"), 1).is_empty();
                let path = crate::tools::document(args, word, &AppCatalog::resolve_known_path("documents").join("OpenDive"))?;
                check_cancel()?;
                AppCatalog::open_path(&path.to_string_lossy())?;
                summary = format!("Wrote {}", short_label(&path.file_stem().unwrap_or_default().to_string_lossy(), 30));
                output = format!("The finished document is saved as {} and opens now{}.", path.display(), if word { "" } else { " in the browser, because no Word was found" });
                need_dom_refresh = true;
                settle_ms = 85;
            }

            "file" => {
                let home = opendive_core::paths::home_dir().ok_or_else(|| anyhow!("no user folder"))?;
                // In the file manager a new folder belongs where the user is.
                let named = args["name"].as_str().is_some_and(|n| !n.trim().is_empty()) || args["in"].as_str().is_some_and(|n| !n.trim().is_empty());
                let explorer = last_snap.map(|s| &s.window).cloned().or(self.uia.foreground_window_info().await.ok())
                    .filter(|w| args["action"] == "folder" && !named && w.process_name.to_lowercase().starts_with("explorer") && !w.title.is_empty() && w.title != "Program Manager");
                if let Some(explorer) = explorer {
                    focus_for_keys(explorer.hwnd)?;
                    send_hotkey("ctrl+shift+n")?;
                    *crate::tools::BACK.lock() = None;
                    summary = "Made a new folder".into();
                    output = "Made a new folder in the open Explorer window. Its name can be typed now.".into();
                } else {
                    let done = crate::tools::file(args, &home)?;
                    *crate::tools::BACK.lock() = done.back;
                    if let Some(open) = done.open {
                        let path = open.to_string_lossy().to_string();
                        // A downloaded program is only shown.
                        let program = crate::consent::is_executable_path(&path);
                        let shown = if program { open.parent().map(|p| p.to_string_lossy().to_string()).unwrap_or(path) } else { path };
                        AppCatalog::open_path(&shown)?;
                        output = if program { format!("{} is a program, so only its folder was opened", open.file_name().unwrap_or_default().to_string_lossy()) } else { done.said.clone() };
                    } else {
                        output = done.said.clone();
                    }
                    summary = short_label(&done.said, 40).to_string();
                }
                need_dom_refresh = true;
                settle_ms = 85;
            }

            "video" => {
                let keys = crate::tools::video_keys(args)?;
                let on_youtube = |w: &WindowInfo| opendive_uia::is_browser_process(&w.process_name) && w.title.to_lowercase().contains("youtube");
                let mut front = self.uia.foreground_window_info().await?;
                if !on_youtube(&front) {
                    (front, _) = self.try_activate_existing_tab("youtube", None).await.ok_or_else(|| anyhow!("no YouTube video is open"))?;
                    tokio::time::sleep(Duration::from_millis(120)).await;
                }
                focus_for_keys(front.hwnd)?;
                for key in keys {
                    check_cancel()?;
                    send_hotkey(key)?;
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
                summary = format!("Video: {}", args["action"].as_str().unwrap_or("").replace('_', " "));
                output = format!("{summary}. Sent to \"{}\".", front.title);
                need_dom_refresh = true;
                settle_ms = 40;
            }

            "music" => {
                let query = args["query"].as_str().unwrap_or("").trim();
                let installed = self.apps.search(Some("spotify"), 3).iter().any(|a| a.name.eq_ignore_ascii_case("spotify"));
                let words = crate::local::encode_query_param(query).replace('+', "%20");
                let address = match (installed, query.is_empty()) {
                    (true, false) => format!("spotify:search:{words}"),
                    (true, true) => "spotify:".into(),
                    (false, false) => format!("https://open.spotify.com/search/{words}"),
                    (false, true) => "https://open.spotify.com/".into(),
                };
                output = AppCatalog::open_url(&address)?;
                if query.is_empty() {
                    summary = "Opening Spotify".into();
                } else {
                    // Spotify needs a moment to find it, and longer if it has to start.
                    let until = Instant::now() + Duration::from_secs(9);
                    let mut playing = false;
                    while !playing && Instant::now() < until {
                        tokio::time::sleep(Duration::from_millis(250)).await;
                        check_cancel()?;
                        let Ok(now) = self.uia.snapshot_foreground(220).await else { continue };
                        if !now.window.title.to_lowercase().contains("spotify") && !now.window.process_name.to_lowercase().contains("spotify") { continue; }
                        let Some(button) = now.nodes.iter().find(|n| n.role == "btn" && crate::tools::plays(&n.name, query)) else { continue };
                        let rect = button.rect;
                        mouse_click(now.window.hwnd, (rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2, false, false)?;
                        playing = true;
                    }
                    anyhow::ensure!(playing, "Spotify shows the results for \"{query}\", but nothing plays yet. Click the play button of the best result");
                    summary = format!("Playing {}", short_label(query, 26));
                    output = format!("Spotify plays the top result for \"{query}\".");
                }
                need_dom_refresh = true;
                settle_ms = 60;
            }

            "app_control" => {
                output = app_control(args, cancel_hub.as_ref())?.into();
                summary = output.clone();
            }

            "wait" | "watch_dom" => {
                dom_watch_spec = parse_dom_watch_spec(args, last_snap);
                wait_until_change = args
                    .get("until_change")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let has_watch = dom_watch_spec.is_some();
                let default_ms = if has_watch {
                    12_000
                } else if wait_until_change {
                    15_000
                } else {
                    500
                };
                let max_ms = if has_watch || wait_until_change {
                    30_000
                } else {
                    4_000
                };
                let ms = args
                    .get("ms")
                    .and_then(|v| v.as_u64())
                    .or_else(|| args.get("seconds").and_then(|v| v.as_u64()).map(|s| s * 1000))
                    .unwrap_or(default_ms)
                    .clamp(16, max_ms);
                summary = if let Some(ref spec) = dom_watch_spec {
                    format!("Watching DOM: {}", short_label(&spec.describe(), 24))
                } else if wait_until_change {
                    "Watching for next reply/update".into()
                } else {
                    "Waiting for state settle".into()
                };
                if !observe_after && !has_watch && !wait_until_change {
                    // Mid-batch mechanical settle sleep (e.g. menu open -> submenu hotkey):
                    // sleep exact requested duration without burning 350ms on an unused UIA DOM scan!
                    let sleep_ms = ms.min(2500);
                    if let Some(ref hub) = cancel_hub {
                        tokio::select! {
                            biased;
                            _ = hub.cancelled() => { aborted_by_user = true; }
                            _ = tokio::time::sleep(Duration::from_millis(sleep_ms)) => {}
                        }
                    } else {
                        tokio::time::sleep(Duration::from_millis(sleep_ms)).await;
                    }
                    need_dom_refresh = false;
                    settle_ms = 0;
                    output = format!("Slept {sleep_ms}ms for UI settle");
                } else {
                    need_dom_refresh = true;
                    settle_ms = ms.min(60);
                    output = if let Some(ref spec) = dom_watch_spec {
                        format!("Watching parsed DOM for {} (timeout {ms}ms)", spec.describe())
                    } else if wait_until_change {
                        format!("Monitored screen for new message/change (window {ms}ms)")
                    } else {
                        format!("Waited for visual settle (budget {ms}ms)")
                    };
                    refresh_budget = ms;
                }
            }

            "inspect" => {
                // Refresh errors are dropped below, and the model would plan against an empty screen.
                #[cfg(target_os = "macos")]
                anyhow::ensure!(opendive_uia::ax::trusted(), opendive_uia::ax::ACCESS_HELP);
                summary = "Inspecting UIA DOM".into();
                output = "Refreshed foreground UIA DOM.".into();
                need_dom_refresh = true;
                settle_ms = 0;
            }

            "screenshot" => {
                let res_str = args
                    .get("resolution")
                    .and_then(|v| v.as_str())
                    .unwrap_or("240p");
                let scope_str = args
                    .get("scope")
                    .and_then(|v| v.as_str())
                    .unwrap_or("window");
                let annotate = args
                    .get("annotate")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let copy_to_clipboard = args
                    .get("copy_to_clipboard")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let save_path = args.get("save_path").and_then(|v| v.as_str());
                let resolution = ScreenResolution::from_str_loose(res_str);
                if let Some(snap) = last_snap {
                    if cfg.is_app_excluded(&snap.window.process_name, &snap.window.title) {
                        return Err(anyhow!(
                            "Blocked: '{}' is in privacy excluded_apps; screenshot refused",
                            snap.window.process_name
                        ));
                    }
                }
                if let Ok(fg) = self.uia.foreground_window_info().await {
                    if cfg.is_app_excluded(&fg.process_name, &fg.title) {
                        return Err(anyhow!(
                            "Blocked: '{}' is in privacy excluded_apps; screenshot refused",
                            fg.process_name
                        ));
                    }
                }
                let scope = if let Some(reg) = parse_region_scope(args, last_snap) {
                    reg
                } else if scope_str.eq_ignore_ascii_case("screen") {
                    ScreenshotScope::Screen
                } else {
                    ScreenshotScope::Window
                };

                let want_som = args
                    .get("som")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(cfg.set_of_mark_enabled && !copy_to_clipboard && save_path.is_none());
                let som_cands = if want_som {
                    last_snap
                        .map(crate::numbers::build_som_candidates)
                        .unwrap_or_default()
                } else {
                    Vec::new()
                };

                let cap_t0 = Instant::now();
                let (shot, extra_note, applied_som) = if copy_to_clipboard || save_path.is_some() {
                    let snip = capture_snippet(resolution, scope, copy_to_clipboard, save_path)?;
                    let mut notes = Vec::new();
                    if snip.copied_to_clipboard {
                        notes.push("Copied image to the clipboard.".to_string());
                    }
                    if let Some(p) = snip.saved_path {
                        notes.push(format!("Saved PNG to {p}."));
                    }
                    let mut s = snip.screenshot;
                    let applied = if !som_cands.is_empty() {
                        apply_set_of_mark(&mut s, &som_cands, resolution.jpeg_quality())
                            .unwrap_or_default()
                    } else {
                        Vec::new()
                    };
                    (s, notes.join(" "), applied)
                } else {
                    let boxes: Vec<(i32, i32, i32, i32)> = if annotate {
                        last_snap
                            .map(|s| {
                                s.nodes
                                    .iter()
                                    .filter(|n| n.is_interactive())
                                    .map(|n| (n.rect.left, n.rect.top, n.rect.right, n.rect.bottom))
                                    .collect()
                            })
                            .unwrap_or_default()
                    } else {
                        Vec::new()
                    };
                    let (s, applied) =
                        capture_screenshot_with_som(resolution, scope, &boxes, &som_cands)?;
                    (s, String::new(), applied)
                };
                let som_note = if !applied_som.is_empty() {
                    if let Some(snap) = last_snap {
                        self.numbers.set(snap.window.hwnd, applied_som.clone());
                    }
                    format!(" {}", format_som_legend(&applied_som))
                } else {
                    String::new()
                };
                summary = format!(
                    "Captured {} {} ({}KB)",
                    shot.resolution,
                    scope_str,
                    (shot.size_bytes + 512) / 1024
                );
                *self.last_shot.lock() = Some(ShotTransform {
                    orig_left: shot.orig_left,
                    orig_top: shot.orig_top,
                    orig_width: shot.orig_width as i32,
                    orig_height: shot.orig_height as i32,
                    img_width: shot.img_width as i32,
                    img_height: shot.img_height as i32,
                });
                output = format!(
                    "Screenshot captured ({}, {}x{}, {} bytes). Screen origin=({},{}), original size={}x{}. EASIEST & EXACT (no math needed): pass image pixels directly as click {{\"ix\":X,\"iy\":Y}} or annotate_screen {{\"img_rect\":[x1,y1,x2,y2],\"label\":\"...\"}} — OpenDive converts automatically! (Or manual screen coords: x = {} + ix*{}/{}, y = {} + iy*{}/{}.){}{}",
                    shot.resolution,
                    shot.img_width,
                    shot.img_height,
                    shot.size_bytes,
                    shot.orig_left,
                    shot.orig_top,
                    shot.orig_width,
                    shot.orig_height,
                    shot.orig_left,
                    shot.orig_width,
                    shot.img_width.max(1),
                    shot.orig_top,
                    shot.orig_height,
                    shot.img_height.max(1),
                    if extra_note.is_empty() { String::new() } else { format!(" {extra_note}") },
                    som_note
                );
                let cap_ms = cap_t0.elapsed().as_millis() as u64;
                let b64_len = shot.base64_data.len() as u64;
                image_meta = Some(ExecutedImageMeta {
                    #[cfg(target_os = "linux")]
                    progress_frame: shot.progress_frame,
                    width: shot.img_width,
                    height: shot.img_height,
                    encode_ms: cap_ms,
                    encoded_bytes: b64_len,
                    is_snippet: false,
                });
                attached_image = Some(ChatImage {
                    mime_type: shot.mime_type,
                    base64_data: shot.base64_data,
                });
            }

            "memory_save" => {
                let kind = args
                    .get("kind")
                    .and_then(|v| v.as_str())
                    .unwrap_or("memory");
                let key = args.get("key").and_then(|v| v.as_str()).unwrap_or("");
                let content = args.get("content").and_then(|v| v.as_str()).unwrap_or("");
                summary = format!("Saved memory \"{}\"", short_label(key, 20));
                output = self.memory.save(kind, key, content)?;
            }

            "memory_search" => {
                let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
                let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(5) as usize;
                let hits = self.memory.search(query, limit)?;
                summary = format!("Memory search ({} hits)", hits.len());
                if hits.is_empty() {
                    output = format!("No markdown memory entries matched '{}'.", query);
                } else {
                    output = hits
                        .into_iter()
                        .map(|h| format!("[{}] {}\n{}", h.file, h.heading, h.snippet))
                        .collect::<Vec<_>>()
                        .join("\n---\n");
                }
            }

            "memory_read" => {
                let file = args
                    .get("file")
                    .and_then(|v| v.as_str())
                    .unwrap_or("scratchpad.md");
                let max_chars = args.get("max_chars").and_then(|v| v.as_u64()).unwrap_or(2400) as usize;
                summary = format!("Read {}", short_label(file, 20));
                output = self.memory.read(file, max_chars)?;
            }

            other => {
                return Err(anyhow!("unknown tool '{}'", other));
            }
        }

        let obs_t0 = Instant::now();
        let had_dom_watch_spec = dom_watch_spec.is_some();
        let new_snapshot = if let Some(spec) = dom_watch_spec.filter(|_| observe_after) {
            // Code-level parsed-DOM element-change trigger: polls UIA DOM in pure Rust with
            // zero LLM turns and triggers the EXACT millisecond the target element appears,
            // disappears, or changes from its baseline value (instantly cancellable via Stop!).
            let deadline = Instant::now() + Duration::from_millis(refresh_budget.max(100));
            let mut latest: Option<UiSnapshot> = None;
            let mut triggered_msg: Option<String> = None;
            loop {
                if cancel_hub.as_ref().is_some_and(|h| h.is_cancelled()) {
                    aborted_by_user = true;
                    break;
                }
                uia_full_snapshots += 1;
                if let Ok(snap) = self.uia.snapshot_foreground(90).await {
                    if let Some(hit) = eval_dom_watch_predicate(&spec, &snap, last_snap) {
                        triggered_msg = Some(hit);
                        dom_watch_hit = true;
                        latest = Some(snap);
                        break;
                    }
                    latest = Some(snap);
                }
                let now = Instant::now();
                if now >= deadline {
                    break;
                }
                let sleep_dur = Duration::from_millis(60).min(deadline - now);
                if let Some(ref hub) = cancel_hub {
                    if let Some(ref mut rev_rx) = uia_rev_rx {
                        tokio::select! {
                            biased;
                            _ = hub.cancelled() => {
                                aborted_by_user = true;
                                break;
                            }
                            _ = rev_rx.changed() => {}
                            _ = tokio::time::sleep(sleep_dur) => {}
                        }
                    } else {
                        tokio::select! {
                            biased;
                            _ = hub.cancelled() => {
                                aborted_by_user = true;
                                break;
                            }
                            _ = tokio::time::sleep(sleep_dur) => {}
                        }
                    }
                } else if let Some(ref mut rev_rx) = uia_rev_rx {
                    tokio::select! {
                        _ = rev_rx.changed() => {}
                        _ = tokio::time::sleep(sleep_dur) => {}
                    }
                } else {
                    tokio::time::sleep(sleep_dur).await;
                }
            }
            let elapsed_ms = started.elapsed().as_millis();
            if aborted_by_user {
                output = format!("DOM watch cancelled after {elapsed_ms}ms.");
            } else if let Some(hit) = triggered_msg {
                output = format!("[DOM TRIGGERED in {elapsed_ms}ms]: {hit}");
            } else {
                output = format!(
                    "[DOM WATCH TIMEOUT after {elapsed_ms}ms]: Condition ({}) did not trigger yet.",
                    spec.describe()
                );
            }
            latest
        } else if need_dom_refresh && observe_after {
            // Pure-Rust temporal CV transition watcher: exits the INSTANT the new screen state
            // paints and stabilizes instead of sleeping fixed multi-second delays!
            let cv_report = if let Some(base) = cv_baseline {
                let (onset_ms, settle_cap_ms, poll_ms) = match tool {
                    "open_url" | "open_app" | "open_path" => (750, 380, 24),
                    "window_control" | "focus_window" => (180, 140, 20),
                    "drag" | "draw_strokes" => (60, 100, 18),
                    "wait" if wait_until_change => (refresh_budget, 240, 50),
                    "wait" => (refresh_budget.clamp(220, 1000), refresh_budget, 36),
                    _ => (75, 135, 18),
                };
                let hub_for_cv = cancel_hub.clone();
                tokio::task::spawn_blocking(move || {
                    if let Some(hub) = hub_for_cv {
                        wait_for_visual_transition_cancellable(
                            &base,
                            onset_ms,
                            settle_cap_ms,
                            poll_ms,
                            move || hub.is_cancelled(),
                        )
                    } else {
                        wait_for_visual_transition(&base, onset_ms, settle_cap_ms, poll_ms)
                    }
                })
                .await
                .ok()
            } else {
                if settle_ms > 0 {
                    tokio::time::sleep(Duration::from_millis(settle_ms)).await;
                }
                None
            };
            if cancel_hub.as_ref().is_some_and(|h| h.is_cancelled()) {
                aborted_by_user = true;
            }
            if let Some(ref rep) = cv_report {
                cv_checked = true;
                cv_saw_change = rep.changed;
                #[cfg(target_os = "linux")]
                {
                    // A slow single-frame capture can be marked settled by the time cap.
                    settled_visual_change = rep.changed && rep.settled
                        && rep.frames_sampled >= 2 && !rep.window_switched;
                }
                output.push(' ');
                output.push_str(&rep.summary_tag());
            }
            // For static-chrome GPU apps (e.g. Blender / games exposing <=8 UIA nodes),
            // if the same HWND is still foreground after click/hotkey/drag/scroll/wait, reuse
            // `last_snap` in 0ms instead of stalling 400-2180ms re-walking an empty UIA tree!
            let same_sparse_gpu_window = last_snap.is_some_and(|s| {
                s.nodes.len() <= 8
                    && window != 0
                    && matches!(
                        tool,
                        "click" | "hotkey" | "drag" | "draw_strokes" | "scroll" | "wait"
                    )
                    && foreground_window_rect().is_some_and(|(fg, ..)| fg == window)
            });
            let mut fresh = if same_sparse_gpu_window {
                last_snap.cloned()
            } else {
                uia_full_snapshots += 1;
                self.uia.snapshot_foreground(90).await.ok()
            };
            // Browser navigation and sorting can briefly expose the old results.
            // Recheck locally only when needed (CV already settled normal clicks & waits!).
            let opened_url = if tool == "open_url" {
                args.get("url").and_then(|v| v.as_str()).unwrap_or("")
            } else {
                ""
            };
            let is_new_google_doc = opened_url.contains("docs.new")
                || opened_url.contains("sheets.new")
                || opened_url.contains("slides.new");
            let is_youtube_results = opened_url.contains("youtube.com/results?");
            let launched_app_q = if tool == "open_app" {
                args.get("app")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_ascii_lowercase())
            } else {
                None
            };
            let cv_already_settled = cv_report.as_ref().is_some_and(|r| r.changed && r.settled);
            let is_yt_sort_tab = matches!(tool, "click" | "select")
                && last_snap.is_some_and(|prev| {
                    is_channel(prev)
                        && prev.find_node(args["id"].as_str(), args["name"].as_str()).is_some_and(|n| {
                            n.role == "tab" && matches!(n.name.as_str(), "Oldest" | "Latest" | "Popular")
                        })
                });
            let budget = match tool {
                "open_url" if is_new_google_doc => 2800,
                "open_url" if is_youtube_results => 2200,
                "open_app" => 3200,
                // One more look at a page that is still empty costs less than another question to the model.
                "open_url" | "open_path" | "switch_tab" | "click" | "type_text" | "hotkey" if fresh.as_ref().is_some_and(page_is_empty) => 1900,
                "open_url" | "open_path" if cv_already_settled => 350,
                "open_url" | "open_path" => 1100,
                "click" | "select" if is_yt_sort_tab => 700,
                "wait" if wait_until_change || cv_already_settled => 0,
                "wait" => refresh_budget.min(600),
                _ => 0,
            };
            let mut tried_restore_existing = false;
            while started.elapsed() < Duration::from_millis(budget) {
                let Some(now) = fresh.as_ref() else { break; };
                let still_self = matches!(tool, "open_url" | "open_app" | "open_path")
                    && opendive_uia::is_self_process(&now.window.process_name);
                let app_ready = if let Some(ref q) = launched_app_q {
                    let q_key = match q.as_str() {
                        "calc" => "calculator",
                        "wt" | "terminal" => "terminal",
                        "vscode" | "vs code" => "visual studio code",
                        other => other,
                    };
                    now.window.title.to_ascii_lowercase().contains(q_key)
                        || now.window.process_name.to_ascii_lowercase().contains(q_key)
                } else {
                    true
                };
                // If an already-open minimized app (e.g. Notepad) didn't jump to foreground on launch,
                // automatically restore & focus its window instead of wasting 3 LLM turns!
                if !app_ready && !tried_restore_existing && started.elapsed() >= Duration::from_millis(450) {
                    if let Some(ref q) = launched_app_q {
                        let q_key = match q.as_str() {
                            "calc" => "calculator",
                            other => other,
                        };
                        if let Ok(wins) = self.uia.list_windows().await {
                            if let Some(found) = wins.into_iter().find(|w| {
                                w.title.to_ascii_lowercase().contains(q_key)
                                    || w.process_name.to_ascii_lowercase().contains(q_key)
                            }) {
                                tried_restore_existing = true;
                                if found.is_minimized {
                                    let _ = manage_window_hwnd(found.hwnd, WindowAction::Restore);
                                }
                                let _ = manage_window_hwnd(found.hwnd, WindowAction::Focus);
                            }
                        }
                    }
                }
                let doc_still_loading = is_new_google_doc
                    && !now.nodes.iter().any(|n| {
                        n.role == "doc"
                            && n.value.as_deref().is_some_and(|v| {
                                v.contains("docs.google.com/document/d/")
                                    || v.contains("docs.google.com/spreadsheets/d/")
                                    || v.contains("docs.google.com/presentation/d/")
                            })
                    });
                let yt_results_loading =
                    (is_youtube_results || is_youtube_search(now)) && first_video(now).is_none();
                let pending = if still_self || doc_still_loading || yt_results_loading || !app_ready || page_is_empty(now) {
                    true
                } else if let Some(prev) = last_snap {
                    match tool {
                        "wait" => !crate::settle::has_meaningful_ui_change(prev, now),
                        "open_url" | "open_app" | "open_path" => {
                            !crate::settle::has_meaningful_ui_change(prev, now)
                                || channel_loading(now)
                        }
                        "click" | "select" => {
                            let target = prev.find_node(args["id"].as_str(), args["name"].as_str());
                            target.is_some_and(|n| {
                                n.role == "tab"
                                    && matches!(n.name.as_str(), "Oldest" | "Latest" | "Popular")
                            }) && is_channel(prev)
                                && first_video(prev) == first_video(now)
                        }
                        _ => false,
                    }
                } else {
                    false
                };
                if !pending { break; }
                tokio::time::sleep(Duration::from_millis(65)).await;
                uia_full_snapshots += 1;
                fresh = self.uia.snapshot_foreground(90).await.ok();
            }
            fresh
        } else {
            None
        };
        let observation_ms = if observe_after && (need_dom_refresh || had_dom_watch_spec) {
            obs_t0.elapsed().as_millis() as u64
        } else {
            0
        };

        let dom_changed = new_snapshot
            .as_ref()
            .zip(last_snap)
            .is_some_and(|(new, old)| new.diff_from(old).is_some());
        let is_raw_xy_click = tool == "click"
            && args.get("id").is_none()
            && args.get("name").is_none()
            && args.get("x").is_some()
            && args.get("y").is_some();
        if is_raw_xy_click && observe_after {
            let cv_unchanged = output.contains("CV: unchanged") || !output.contains("CV: screen changed");
            if !dom_changed && cv_unchanged {
                output.push_str(
                    " [NO EFFECT — POSSIBLE STALE COORDS]: Clicking (x,y) produced zero visual or DOM change. Controls may have shifted after a filter/dropdown change or been covered by a popup — re-read live UIA IDs or capture a fresh 360p screenshot before clicking again.",
                );
            }
        }

        // Honest effect detection (D4.0): never infer desktop effect merely from returning Ok(()).
        // Read-only / capture / memory tools complete directly; mutating desktop actions require
        // observed DOM change, CV change, watch trigger, or verified pattern readback when observed.
        let is_read_only_tool = matches!(
            tool,
            "list_apps"
                | "list_files"
                | "read_file"
                | "list_windows"
                | "inspect"
                | "screenshot"
                | "snippet"
                | "clipboard_read"
                | "memory_save"
                | "memory_search"
                | "memory_read"
                | "annotate_screen"
                | "highlight"
                | "clear_annotations"
                | "show_numbers"
                | "hide_numbers"
        );
        let observed_effect = !aborted_by_user
            && (is_read_only_tool
                || dom_watch_hit
                || dom_changed
                || cv_saw_change);

        Ok(ExecutedAction {
            #[cfg(target_os = "linux")]
            opened_fallback,
            tool: tool.to_string(),
            summary,
            output,
            duration_ms: started.elapsed().as_millis() as u64,
            dispatched_at_offset_ms,
            observation_ms,
            observed_effect,
            cv_checked,
            #[cfg(target_os = "linux")]
            settled_visual_change,
            uia_full_snapshots,
            image_meta,
            scroll_panel_rect,
            scroll_point,
            new_snapshot,
            attached_image,
            aborted_by_user,
        })
    }

    /// Waits until the field really has the focus. Browsers move it after the call has returned, and
    /// keys sent before that go into the previous field.
    async fn wait_for_focus(&self, field: &UiNode) -> Result<()> {
        let started = Instant::now();
        let (x, y) = field.center();
        loop {
            let waited = started.elapsed().as_millis();
            match self.uia.query_focused().await {
                Ok(Some(now)) => {
                    let holds = now.rect.left <= x && x <= now.rect.right && now.rect.top <= y && y <= now.rect.bottom;
                    let (cx, cy) = now.center();
                    let part = field.rect.left <= cx && cx <= field.rect.right && field.rect.top <= cy && cy <= field.rect.bottom;
                    // A surrounding page can be all that is reported, but only after the field had time.
                    if now.rect == field.rect || part || (holds && waited > 250) {
                        return Ok(());
                    }
                }
                // Some programs never report the focus.
                _ if waited > 250 => return Ok(()),
                _ => {}
            }
            anyhow::ensure!(waited < 600, "\"{}\" did not take the keyboard focus, so nothing was typed", field.name);
            tokio::time::sleep(Duration::from_millis(8)).await;
        }
    }

    async fn wait_for_typed(&self, text: &str) {
        let started = Instant::now();
        while started.elapsed() < Duration::from_millis(250) {
            match self.uia.query_focused().await {
                // Long values are shortened, so they can't be compared.
                Ok(Some(now)) if now.value.as_deref().is_some_and(|v| v.contains(text) || v.ends_with('…')) => return,
                Ok(Some(now)) if now.value.is_some() => {}
                _ => return,
            }
            tokio::time::sleep(Duration::from_millis(8)).await;
        }
    }

    pub fn focus_hwnd(&self, hwnd: isize) -> Result<()> {
        focus_window_by_hwnd(hwnd)
    }

    /// Closes the tabs whose title fits, in every browser window. Returns their titles.
    /// Each one is brought to the front first, so that the keys never close another one.
    async fn close_tabs(&self, target: &str, all: bool, hub: Option<&SteeringHub>) -> Result<Vec<String>> {
        let (names, _) = self.build_tab_search_candidates(target, None);
        let mut closed = Vec::new();
        let mut windows = self.uia.list_windows().await?;
        windows.retain(|w| opendive_uia::is_browser_process(&w.process_name) && !opendive_uia::is_video_window(&w.title));
        windows.sort_by_key(|w| !w.is_foreground);
        let front = opendive_cursor::foreground_window_rect().map(|w| w.0);
        for window in windows {
            loop {
                if hub.is_some_and(|h| h.is_cancelled()) || closed.len() >= 60 { return Ok(closed); }
                let tabs = self.uia.list_browser_tabs(window.hwnd).await.unwrap_or_default();
                let fits = |tab: &&BrowserTab| opendive_uia::score_browser_tab_match(&tab.title, &names) > 0;
                // The one in front needs no switching.
                let Some(tab) = tabs.iter().filter(fits).max_by_key(|t| t.is_selected).cloned() else { break };
                if !tab.is_selected && self.uia.activate_browser_tab(window.hwnd, vec![tab.title.clone()]).await?.is_none() { break; }
                focus_for_keys(window.hwnd)?;
                let deadline = Instant::now() + Duration::from_millis(1200);
                loop {
                    let front = self.uia.list_browser_tabs(window.hwnd).await.unwrap_or_default().into_iter().find(|t| t.is_selected);
                    if front.is_some_and(|t| opendive_uia::score_browser_tab_match(&t.title, &names) > 0)
                        && foreground_window_rect().is_some_and(|w| w.0 == window.hwnd) { break; }
                    anyhow::ensure!(Instant::now() < deadline, "The tab \"{}\" did not come to the front", tab.title);
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                send_hotkey(&local_keys("ctrl+w"))?;
                let deadline = Instant::now() + Duration::from_millis(1500);
                // The window goes with its last tab.
                while self.uia.list_browser_tabs(window.hwnd).await.is_ok_and(|now| now.len() >= tabs.len()) {
                    anyhow::ensure!(Instant::now() < deadline, "The tab \"{}\" did not close, the page may be asking something", tab.title);
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                closed.push(tab.title);
                if !all { return Ok(closed); }
            }
        }
        // Another window was only visited.
        if let Some(front) = front.filter(|front| foreground_window_rect().is_some_and(|w| w.0 != *front))
            && self.uia.list_windows().await?.iter().any(|w| w.hwnd == front)
        {
            focus_for_keys(front)?;
        }
        Ok(closed)
    }

    /// Searches all open desktop browser windows (Dia/Arc/Chrome/Edge/Brave/Firefox) for an
    /// already-open tab matching `query`, known site aliases, or remembered `MemoryStore` tab titles.
    /// Direct tab-title & active-window-title matches ALWAYS take priority over memory-recalled aliases.
    /// If found, focuses/restores that browser window and activates that exact tab via UIA
    /// (`SelectionItemPattern::Select` / `InvokePattern::Invoke`) without opening a duplicate tab!
    async fn try_activate_existing_tab(
        &self,
        query: &str,
        url_hint: Option<&str>,
    ) -> Option<(WindowInfo, BrowserTab)> {
        let (direct_candidates, memory_candidates) =
            self.build_tab_search_candidates(query, url_hint);
        if direct_candidates.is_empty() && memory_candidates.is_empty() {
            return None;
        }
        let mut wins = self.uia.list_windows().await.ok()?;
        wins.retain(|w| opendive_uia::is_browser_process(&w.process_name));
        // Check foreground browser window first
        wins.sort_by_key(|w| !w.is_foreground);

        let mut all_tabs: Vec<(WindowInfo, BrowserTab)> = Vec::new();
        let mut fallback_title_win: Option<(usize, WindowInfo)> = None;
        for win in wins {
            // Also check the browser's live window title directly so even if an occluded/minimized
            // WinUI browser returns 0 tabs from `list_browser_tabs`, an active matching tab STILL matches!
            let wscore = opendive_uia::score_browser_tab_match(&win.title, &direct_candidates);
            if wscore > 0
                && fallback_title_win
                    .as_ref()
                    .is_none_or(|(bs, _)| wscore > *bs)
            {
                fallback_title_win = Some((wscore, win.clone()));
            }
            if let Ok(tabs) = self.uia.list_browser_tabs(win.hwnd).await {
                for tab in tabs {
                    all_tabs.push((win.clone(), tab));
                }
            }
        }

        // Pass 1: Direct match against live tab titles (or the active tab's browser window title,
        // e.g. Dia tab "(39) lofi music" whose window title is "Main: (39) lofi music - YouTube").
        let mut best: Option<(usize, WindowInfo, BrowserTab)> = None;
        for (win, tab) in &all_tabs {
            let mut score = opendive_uia::score_browser_tab_match(&tab.title, &direct_candidates);
            if score == 0 && tab.is_selected {
                let win_score =
                    opendive_uia::score_browser_tab_match(&win.title, &direct_candidates);
                if win_score > 0 {
                    score = win_score.min(72);
                }
            }
            if score > 0 && best.as_ref().is_none_or(|(bs, _, _)| score > *bs) {
                best = Some((score, win.clone(), tab.clone()));
            }
        }

        // Pass 2: Memory-recalled tab titles (e.g. "youtube" -> "(39) lofi music" from recent-tabs.json).
        // Require EXACT normalized key match (never loose substring like "Ali Sharjeel" matching
        // GitHub tab "AliSharjeell (Ali Sharjeel)") AND skip any tab whose latest recorded host
        // explicitly belongs to a DIFFERENT site brand!
        let mut matched_via_memory = false;
        let requested_brand = opendive_core::memory::detect_known_site_brand(query)
            .or_else(|| url_hint.and_then(opendive_core::memory::detect_known_site_brand));
        if best.is_none() && !memory_candidates.is_empty() {
            let mem_keys: Vec<String> = memory_candidates
                .iter()
                .map(|m| opendive_core::memory::normalize_tab_match_key(m))
                .filter(|k| k.len() >= 2)
                .collect();
            for (win, tab) in &all_tabs {
                let tab_key = opendive_core::memory::normalize_tab_match_key(&tab.title);
                if tab_key.len() < 2 {
                    continue;
                }
                if let Some(req_brand) = requested_brand {
                    if let Some(tab_brand) = opendive_core::memory::detect_known_site_brand(&tab.title)
                        .or_else(|| {
                            self.memory
                                .host_for_tab_title(&tab.title)
                                .as_deref()
                                .and_then(opendive_core::memory::detect_known_site_brand)
                        })
                    {
                        if tab_brand != req_brand {
                            continue;
                        }
                    }
                }
                if mem_keys.iter().any(|mk| mk == &tab_key) {
                    best = Some((60, win.clone(), tab.clone()));
                    matched_via_memory = true;
                    break;
                }
            }
        }

        // Pass 3: Fallback to browser window whose live title already matches (e.g. occluded Dia window)
        if best.is_none() {
            if let Some((wscore, win)) = fallback_title_win {
                let tab = BrowserTab {
                    title: win.title.clone(),
                    is_selected: true,
                    hwnd: win.hwnd,
                    process_name: win.process_name.clone(),
                };
                best = Some((wscore, win, tab));
            }
        }

        let (_, win, tab) = best?;
        let was_minimized = win.is_minimized;
        let _ = manage_window_hwnd(win.hwnd, WindowAction::Focus);
        if was_minimized {
            tokio::time::sleep(Duration::from_millis(80)).await;
        }
        if !tab.is_selected {
            let _ = self
                .uia
                .activate_browser_tab(win.hwnd, vec![tab.title.clone()])
                .await;
            tokio::time::sleep(Duration::from_millis(80)).await;
        }
        // Read the POST-switch window title so recent-tabs.json ALWAYS pairs `tab.title` with
        // its own live window title (e.g. "(39) lofi music" <-> "Main: (39) lofi music - YouTube")
        // and NEVER pollutes it with the previous tab's title!
        let fresh_win_title = self
            .uia
            .list_windows()
            .await
            .ok()
            .and_then(|ws| ws.into_iter().find(|w| w.hwnd == win.hwnd))
            .map(|w| w.title)
            .filter(|t| t != &win.title || tab.is_selected)
            .unwrap_or_else(|| tab.title.clone());
        self.memory.record_visit(
            if matched_via_memory { None } else { url_hint },
            &tab.title,
            &fresh_win_title,
            &win.process_name,
        );
        Some((win, tab))
    }

    fn build_tab_search_candidates(
        &self,
        query: &str,
        url_hint: Option<&str>,
    ) -> (Vec<String>, Vec<String>) {
        let mut direct: Vec<String> = Vec::new();
        let mut memory: Vec<String> = Vec::new();
        let push_unique = |list: &mut Vec<String>, s: &str| {
            let t = s.trim();
            if t.len() >= 2 && !list.iter().any(|x| x.eq_ignore_ascii_case(t)) {
                list.push(t.to_string());
            }
        };

        let q_low = query.trim().to_ascii_lowercase();
        push_unique(&mut direct, &q_low);
        for alias in site_tab_title_aliases(&q_low) {
            push_unique(&mut direct, alias);
        }
        for remembered in self.memory.lookup_recent_tab_titles(&q_low) {
            if !direct.iter().any(|d| d.eq_ignore_ascii_case(&remembered)) {
                push_unique(&mut memory, &remembered);
            }
        }
        if let Some(url) = url_hint {
            if let Some(site_key) = site_key_from_url(url) {
                push_unique(&mut direct, &site_key);
                for alias in site_tab_title_aliases(&site_key) {
                    push_unique(&mut direct, alias);
                }
                for remembered in self.memory.lookup_recent_tab_titles(&site_key) {
                    if !direct.iter().any(|d| d.eq_ignore_ascii_case(&remembered)) {
                        push_unique(&mut memory, &remembered);
                    }
                }
            }
            for remembered in self.memory.lookup_recent_tab_titles(url) {
                if !direct.iter().any(|d| d.eq_ignore_ascii_case(&remembered)) {
                    push_unique(&mut memory, &remembered);
                }
            }
        }
        (direct, memory)
    }
}

fn short_label(s: &str, max_chars: usize) -> String {
    let t = s.trim();
    if t.chars().count() <= max_chars {
        t.to_string()
    } else {
        format!("{}…", t.chars().take(max_chars.saturating_sub(1)).collect::<String>())
    }
}

const PASTE: &str = if cfg!(target_os = "macos") { "cmd+v" } else { "ctrl+v" };
fn local_keys(keys: &str) -> String {
    if cfg!(target_os = "macos") { keys.replace("ctrl+", "cmd+") } else { keys.into() }
}

const SELECT_ALL: &str = if cfg!(target_os = "macos") { "cmd+a" } else { "ctrl+a" };

/// The middle of a window as it is on the screen, small. The edges change on their own, by buttons and tabs.
fn middle_of(r: &opendive_uia::Rect) -> Option<Vec<u8>> {
    let (w, h) = (r.width(), r.height());
    let scope = ScreenshotScope::Region { left: r.left + w / 6, top: r.top + h / 4, width: w * 2 / 3, height: h * 13 / 20 };
    opendive_cursor::capture_raw_bgra_frame(ScreenResolution::P240, scope).ok().map(|f| f.bgra)
}

/// Whether more than a mouse pointer or a text cursor is different.
fn looks_changed(before: &[u8], after: &[u8]) -> bool {
    let changed = before.chunks_exact(4).zip(after.chunks_exact(4)).filter(|(a, b)| (0..3).any(|i| a[i].abs_diff(b[i]) > 24)).count();
    before.len() != after.len() || changed * 200 > before.len() / 4
}

#[cfg(test)]
mod paste_tests {
    use super::*;

    #[test]
    fn a_pasted_picture_is_told_from_a_blinking_cursor() {
        let empty = vec![255u8; 4 * 1000];
        let with = |dots: usize| { let mut p = empty.clone(); p[..4 * dots].fill(0); p };
        assert!(!looks_changed(&empty, &empty));
        assert!(!looks_changed(&empty, &with(4)));
        assert!(looks_changed(&empty, &with(40)));
    }
}
