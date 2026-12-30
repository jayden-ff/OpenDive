//! Whether the task still gets anywhere, and what the model has seen already.

use super::*;

/// Only dispatch a contiguous prefix. A held step blocks everything behind it,
/// and the completed plan must still describe the actions we already attempted.
#[cfg(target_os = "linux")]
#[derive(Default)]
pub(super) struct EarlySteps {
    pub(super) sent: Vec<PlannedStep>,
    pub(super) failed: bool,
}

#[cfg(target_os = "linux")]
impl EarlySteps {
    pub(super) fn accepts(&self, seq: u64) -> bool {
        !self.failed && seq == self.sent.len() as u64 + 1
    }

    pub(super) fn agrees(&self, decision: &AgentDecision) -> bool {
        self.sent.is_empty() || (!self.failed && matches!(
            decision, AgentDecision::Steps { steps, .. } if steps.starts_with(&self.sent)
        ))
    }
}

/// Bound idle planning, including alternation between the same few actions.
/// A productive task can keep working across provider context rollovers.
#[derive(Default)]
pub(super) struct Progress {
    pub(super) goal: String,
    pub(super) idle: usize,
    pub(super) recent: std::collections::VecDeque<u64>,
    #[cfg(target_os = "linux")]
    pub(super) framing_granted: bool,
    #[cfg(target_os = "linux")]
    pub(super) recovery_granted: bool,
    #[cfg(target_os = "linux")]
    pub(super) input_since_capture: bool,
    #[cfg(target_os = "linux")]
    pub(super) last_capture: Option<((u32, u32), opendive_cursor::LumaFrame)>,
}

impl Progress {
    pub(super) fn stalled(&mut self, goal: &str) -> bool {
        if self.goal != goal {
            *self = Self { goal: goal.into(), ..Self::default() };
        }
        self.idle += 1;
        self.idle > 3
    }

    #[cfg(target_os = "linux")]
    pub(super) fn visual_input(tool: &str) -> bool {
        matches!(tool, "click" | "hotkey" | "key" | "press" | "press_key" | "keypress" | "hold_key")
    }

    #[cfg(target_os = "linux")]
    pub(super) fn observe_linux(
        &mut self, action: &PlannedStep, exec: &mut crate::executor::ExecutedAction, dom_changed: bool,
    ) -> bool {
        if exec.aborted_by_user {
            return false;
        }
        let frame = exec.image_meta.as_mut().and_then(|meta| {
            meta.progress_frame.take().map(|frame| ((meta.width, meta.height), frame))
        });
        // Scrolling has a stronger, panel-specific movement check.
        let effect = if action.tool == "scroll" { exec.observed_effect } else { dom_changed };
        self.observe_input(action, effect, exec.settled_visual_change, frame)
    }

    #[cfg(target_os = "linux")]
    pub(super) fn observe_input(
        &mut self, action: &PlannedStep, effect: bool, settled_pixels: bool,
        capture: Option<((u32, u32), opendive_cursor::LumaFrame)>,
    ) -> bool {
        let input = Self::visual_input(&action.tool);
        self.input_since_capture |= input;
        // Keyboard batches often end in a screenshot with no per-key observation.
        // Consume the input once so passive screenshots cannot sustain a task.
        let visual = if let Some((size, frame)) = capture {
            let changed = std::mem::take(&mut self.input_since_capture)
                && self.last_capture.as_ref().is_some_and(|(prev_size, prev)| {
                    if size != *prev_size || frame.hwnd == 0 || frame.hwnd != prev.hwnd || frame.bounds != prev.bounds {
                        return false;
                    }
                    // Ignore desktop chrome and isolated blinking pixels, while
                    // retaining small, high-contrast changes on a canvas.
                    use opendive_cursor::cv_watch::{CV_H, CV_W};
                    let body = CV_W * 5..CV_W * (CV_H - 2);
                    frame.luma[body.clone()].iter().zip(&prev.luma[body])
                        .filter(|(a, b)| a.abs_diff(**b) >= 32).take(6).count() == 6
                });
            self.last_capture = Some((size, frame));
            changed
        } else {
            false
        };
        let changed = visual || (input && settled_pixels) || (effect && is_mutating_desktop_tool(&action.tool));
        self.observe(action, changed);
        changed
    }

    #[cfg(target_os = "linux")]
    pub(super) fn input_failed(&mut self, tool: &str) {
        self.input_since_capture = false;
        // Let the planner see the error once, without retrying the input here.
        if Self::visual_input(tool) && self.idle == 3 && !self.recovery_granted {
            self.recovery_granted = true;
            self.idle -= 1;
        }
    }

    pub(super) fn observe(&mut self, action: &PlannedStep, changed: bool) {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut h = DefaultHasher::new();
        action.tool.hash(&mut h);
        action.args.hash(&mut h);
        let key = h.finish();
        let passive = matches!(action.tool.as_str(), "wait" | "watch_dom" | "inspect" | "screenshot" | "snippet");
        #[cfg(target_os = "linux")]
        if changed {
            self.framing_granted = false;
            self.recovery_granted = false;
        } else if self.idle == 3 && !self.framing_granted && !self.recovery_granted
            && matches!(action.tool.as_str(), "screenshot" | "snippet") && !self.recent.contains(&key)
        {
            // A new crop at the idle limit gets one chance to inform an input.
            self.framing_granted = true;
            self.idle -= 1;
        }
        if changed || (!passive && action.tool != "scroll" && !self.recent.contains(&key)) {
            self.idle = 0;
        }
        if self.recent.len() == 64 { self.recent.pop_front(); }
        self.recent.push_back(key);
    }
}

// All three dispatch paths require motion inside the requested region.
pub(super) fn track_scroll(
    record: &mut TaskRecord,
    action: &mut crate::executor::ExecutedAction,
    before: Option<&UiSnapshot>,
    args: &serde_json::Value,
    generation: u64,
) {
    use crate::verify::PanelScrollOutcome;
    if action.tool != "scroll" { return; }
    action.observed_effect = false;
    let (Some(old), Some(new), Some(rect), Some((x,y))) =
        (before, action.new_snapshot.as_ref(), action.scroll_panel_rect, action.scroll_point)
    else {
        record.invalidate_scroll_target();
        action.output.push_str(" [scroll unverified: missing panel evidence]");
        return;
    };
    let direction = args["direction"].as_str().unwrap_or("down");
    let url = new.nodes.iter().find(|n| n.role == "doc").and_then(|n| n.value.clone());
    let prior = record.active_scroll_target(new.window.hwnd, url.as_deref(), panel_clock_ms(), 30_000)
        .filter(|t| t.rect() == rect && t.last_direction == direction);
    let outcome = crate::verify::verify_panel_scroll(old, new, rect, direction,
        prior.is_some(), prior.map_or(0, |t| t.consecutive_unchanged));
    match outcome {
        PanelScrollOutcome::Moved { after_rows, .. } if !action.aborted_by_user => {
            action.observed_effect = true;
            action.output.push_str(" [verified row movement]");
            record.record_verified_scroll(crate::task_record::VerifiedScrollTarget {
                hwnd:new.window.hwnd, document_url:url, left:rect.left, top:rect.top,
                right:rect.right, bottom:rect.bottom, point_x:x, point_y:y,
                last_direction:direction.to_string(), visible_rows:after_rows, opener_name:None,
                generation, verified_at_ms:panel_clock_ms(), consecutive_unchanged:0,
            });
        }
        PanelScrollOutcome::AtBoundary { .. } => {
            action.output.push_str(" [unchanged at probable boundary, do not repeat]");
        }
        _ => {
            if prior.is_some() {
                if let Some(t) = record.verified_scroll.as_mut() { t.consecutive_unchanged += 1; }
            } else { record.invalidate_scroll_target(); }
            action.output.push_str(" [movement unconfirmed. Check the panel before repeating.]");
        }
    }
}

/// Limit the optimization to an explicitly planned image after bare keys.
/// A shortcut, target, expectation, explicit wait, or saved capture needs
/// the normal barriers even if adjacent keys happen to be directional.
#[cfg(target_os = "linux")]
pub(super) fn keys_then_frame(steps: &[PlannedStep]) -> bool {
    let Some((frame, keys)) = steps.split_last() else { return false; };
    if keys.is_empty() || frame.tool != "screenshot"
        || frame.args.get("save_path").is_some()
        || frame.args["copy_to_clipboard"].as_bool() == Some(true)
        || !crate::plan_guard::StepExpectation::from_step(frame).is_empty()
    {
        return false;
    }
    keys.iter().all(|step| {
        if !matches!(step.tool.as_str(), "hotkey" | "press" | "press_key" | "keypress" | "key")
            || !step.args.as_object().is_some_and(|args| args.len() == 1)
        {
            return false;
        }
        let key = crate::executor::extract_hotkey_string(&step.args).to_ascii_lowercase();
        matches!(key.as_str(), "left" | "right" | "up" | "down" | "space")
            || (key.len() == 1 && key.as_bytes()[0].is_ascii_alphanumeric())
    })
}

pub(super) fn needs_input_settle(static_canvas: bool, tool: &str) -> bool {
    !(static_canvas && matches!(tool, "drag" | "draw_strokes"))
}

pub(super) fn should_retarget_scroll(
    before: Option<&UiSnapshot>,
    after: Option<&UiSnapshot>,
    point: Option<(i32, i32)>,
    region: Option<opendive_uia::Rect>,
) -> bool {
    let (Some(old), Some(new), Some((x,y)), Some(previous)) = (before,after,point,region) else { return false };
    let url = |snap: &UiSnapshot| snap.nodes.iter().find(|n| n.role == "doc").and_then(|n| n.value.clone());
    if old.window.hwnd != new.window.hwnd || url(old) != url(new) { return false; }
    let Ok((_, _, panel)) = crate::executor::resolve_scroll_target_detailed(new,None,None,None,true,None)
        else { return false };
    if x >= panel.left && x < panel.right && y >= panel.top && y < panel.bottom { return false; }
    let rows = crate::verify::visible_panel_rows(new, panel);
    // Don't repeat after a late animation, while replacing the panel, or at a possible boundary.
    rows.len() >= 2 && rows == crate::verify::visible_panel_rows(old, panel)
        && crate::verify::visible_panel_rows(old, previous) == crate::verify::visible_panel_rows(new, previous)
}

#[derive(Default)]
pub(super) struct LastObservation {
    pub(super) seq: u64,
    pub(super) latest: Option<(Instant, crate::verify::ActionObservationTag)>,
}

impl LastObservation {
    pub(super) fn note(&mut self, action: &crate::executor::ExecutedAction, args: &serde_json::Value) {
        if !is_mutating_desktop_tool(&action.tool) || action.aborted_by_user { return; }
        self.seq += 1;
        let expected = match action.tool.as_str() {
            "scroll" => "panel rows move",
            "toggle" => "requested state",
            "open_url" | "switch_tab" => "destination document",
            "type_text" => "editor content changes",
            "click" => "target reacts",
            _ => "visible effect",
        };
        let tag = crate::verify::ActionObservationTag {
            action_id:self.seq, tool:action.tool.clone(),
            target:args.get("name").or_else(|| args.get("id")).and_then(|v| v.as_str())
                .unwrap_or("").chars().take(64).collect(),
            dt_ms:action.duration_ms.saturating_sub(action.dispatched_at_offset_ms),
            expected:expected.into(),
            state:if action.observed_effect { VerificationState::Verified } else { VerificationState::Checking },
        };
        self.latest = Some((Instant::now(),tag));
    }

    pub(super) fn for_prompt(&self) -> Option<String> {
        let (observed,tag) = self.latest.as_ref()?;
        let mut tag = tag.clone();
        tag.dt_ms = tag.dt_ms.saturating_add(observed.elapsed().as_millis() as u64);
        Some(tag.format_prompt_tag())
    }
}

#[derive(Default)]
pub(super) struct ViewBaseline {
    pub(super) delivered: Option<(String, opendive_cursor::cv_watch::LumaFrame)>,
    pub(super) queued: Option<(String, opendive_cursor::cv_watch::LumaFrame)>,
}

impl ViewBaseline {
    pub(super) fn clear(&mut self) {
        self.delivered = None;
        self.queued = None;
    }

    pub(super) fn queue(&mut self, view: Option<(String, opendive_cursor::cv_watch::LumaFrame)>) {
        if view.is_some() {
            self.queued = view;
        }
    }

    pub(super) fn take_for_turn(
        &mut self,
        reset_session: bool,
    ) -> Option<(String, opendive_cursor::cv_watch::LumaFrame)> {
        if reset_session {
            self.delivered = None;
        }
        self.queued.take()
    }

    pub(super) fn commit_delivered(&mut self, sent: Option<(String, opendive_cursor::cv_watch::LumaFrame)>) {
        if sent.is_some() {
            self.delivered = sent;
        }
    }

    pub(super) fn delivered(&self) -> Option<&(String, opendive_cursor::cv_watch::LumaFrame)> {
        self.delivered.as_ref()
    }
}
