//! Runs one task: hears speech, asks the model, carries out its steps, checks the result. `run_part` is the loop.

use crate::agenda::{self, Change, Paused};
use crate::controller::{self, ControllerDecision, EvidenceNeed};
use crate::executor::ToolExecutor;
use crate::gate::{ActionKey, DispatchCheck, ExecutionGate, GateVerdict, WindowBinding};
use crate::lens_flow::resolve_lens_selection;
use crate::prepare::SessionPreparer;
use crate::speech::Speech;
use crate::task_record::{SendAuthVerdict, TaskRecord};
use crate::verify::VerificationTracker;
use anyhow::Result;
use opendive_core::{
    diagnose_provider_error, diagnose_slow_turn, fnv1a_64, AppConfig, AttemptOutcome, AttemptSpan,
    CorrelationIds, FailureDiagnosis, ImageSourceKind, ImageTelemetry, RunTrace, SteerEvent,
    SteerSource, SteeringHub, TraceEvent, TraceEventKind, TraceStore, VerificationState,
};
use opendive_cursor::{emergency_release_all_inputs, DiveLensStore};
use opendive_providers::{
    extract_decision, AgentDecision, ChatImage, PlannedStep, ProviderEngine, StreamParseEvent,
    StreamingActionParser, TurnDelta, TurnRequest,
};
use opendive_uia::{UiSnapshot, WindowInfo};
use parking_lot::RwLock;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

mod ahead;
mod heard;
mod canvas;
mod recall;
mod progress;
mod replies;
#[cfg(test)]
mod tests;

pub(crate) use ahead::*;
pub(crate) use heard::*;
pub(crate) use canvas::*;
pub(crate) use recall::*;
pub(crate) use progress::*;
pub(crate) use replies::*;

/// Presentation state is explicit so provider text cannot change the activity indicator.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Activity {
    #[default]
    Idle,
    /// Local subscription CLI (e.g. `agy acp`, `codex app-server`, `claude`) is booting for the first time.
    StartingCli,
    Reading,
    Thinking,
    Acting,
    Watching,
    Verifying,
}

#[derive(Debug, Clone, Default)]
pub struct LiveStatus {
    pub activity: Activity,
    pub output_clock: String,
    /// Short display caption. Keep execution logs and typed payloads out of the compact notch.
    pub tool_caption: Option<(Activity, Instant, String)>,
    pub action_flash: Option<(Instant, Instant, String)>,
    pub running: bool,
    pub offline_retry: Option<String>,
    pub step: usize,
    /// Actions started since the program runs, for the arrows that show them.
    pub actions: usize,
    pub acted_at: Option<Instant>,
    pub goal: String,
    pub status_text: String,
    pub last_run_id: Option<String>,
    /// Row 2 in Dynamic Notch: live streaming / latest reasoning thought
    pub thinking_text: String,
    /// Row 3 in Dynamic Notch: latest active tool call / action summary
    pub tool_text: String,
    /// Expanded Row 3 log: recent tool calls with timings in this session
    pub tool_history: Vec<String>,
    /// Row 4 in Dynamic Notch: latest response / answer transcript from OpenDive
    pub output_text: String,
    /// Timestamp when `output_text` was last updated (keeps notch gently open to read responses)
    pub output_updated_at: Option<Instant>,
    /// `output_text` only confirms something the user can already see.
    pub output_quiet: bool,
    /// The answer so far, while the model is still writing it. Not yet accepted as the reply.
    pub draft_text: String,
    /// Compact network warning badge shown in Notch & Companion when internet is degraded/offline
    pub network_badge: Option<String>,
    /// Actionable user-facing network guidance when internet health drops
    pub network_prompt: Option<String>,
}

impl LiveStatus {
    pub fn compact_tool(&self) -> Option<(Activity, &str)> {
        let (activity, at, text) = self.tool_caption.as_ref()?;
        // Keep a fast tool legible through the beginning of the next planning turn.
        let brief_hold = self.activity == Activity::Thinking && at.elapsed() < Duration::from_millis(440);
        (self.running && (self.activity == *activity || brief_hold)).then_some((*activity, text))
    }

    pub fn publish_reply(&mut self, text: &str) {
        #[cfg(target_os = "linux")]
        if silent_voice_reply(text, false) {
            self.output_text.clear();
            self.draft_text.clear();
            self.output_updated_at = None;
            self.output_quiet = true;
            return;
        }
        self.output_text = text.to_owned();
        self.output_clock = chrono::Local::now().format("%H:%M:%S").to_string();
        self.output_updated_at = Some(Instant::now());
        self.draft_text.clear();
        self.output_quiet = false;
    }

    fn begin_tool(&mut self, tool: &str, args: &serde_json::Value) {
        self.activity = match tool {
            "wait" | "watch_dom" => Activity::Watching,
            "inspect" | "screenshot" | "snippet" => Activity::Reading,
            _ => Activity::Acting,
        };
        if self.activity == Activity::Acting {
            self.actions += 1;
            self.acted_at = Some(Instant::now());
        }
        let label = crate::executor::action_caption(tool, args);
        let now = Instant::now();
        self.tool_caption = Some((self.activity, now, label.clone()));
        #[cfg(target_os = "linux")]
        if crate::executor::tool_cue(tool) == crate::executor::ToolCue::Keyboard {
            self.action_flash = None;
            self.tool_text.clear();
            return;
        }
        #[cfg(target_os = "linux")]
        if crate::executor::tool_cue(tool) == crate::executor::ToolCue::Passive {
            if self.activity != Activity::Watching {
                self.activity = Activity::Reading;
            }
            self.action_flash = None;
            self.tool_text.clear();
            return;
        }
        let start = self.action_flash.as_ref()
            .filter(|(_, last, _)| last.elapsed().as_millis() < 1400)
            .map_or(now, |(start, _, _)| *start);
        self.action_flash = (self.activity == Activity::Acting).then(|| (start, now, label.clone()));
        self.tool_text = format!("{label}…");
    }
}

#[derive(Debug, Clone)]
pub struct SessionTurn {
    pub goal: String,
    pub summary: String,
}

/// Watermarked summary generated asynchronously in the background before context rollover
/// so rotating to a fresh session swaps in compressed history + verbatim delta turns with 0ms stall.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CompactedMemory {
    pub summary: String,
    pub covered_turns: usize,
    pub covered_actions: usize,
    pub elapsed_ms: u64,
    /// Monotonic intent generation active when this background compaction snapshot was taken (D4.6).
    /// Any handoff whose watermark predates a later user correction is rejected cleanly!
    pub watermark_intent_generation: u64,
}

impl CompactedMemory {
    /// Returns true only when this compaction summary has not been invalidated by a newer correction.
    pub fn is_fresh_for_generation(&self, current_intent_generation: u64) -> bool {
        self.watermark_intent_generation >= current_intent_generation
    }
}

#[derive(Debug, Clone)]
pub struct AgentRunOutcome {
    pub run_id: String,
    pub latest_input: SteerEvent,
    pub used_provider: bool,
    pub provider_turns_in_session: usize,
    pub model_signature: String,
    pub model_label: String,
    pub history: Vec<SessionTurn>,
    pub total_history_turns: usize,
    pub compacted: Option<CompactedMemory>,
    pub recent_actions: Vec<String>,
    pub success: bool,
    pub summary: String,
    pub steps_taken: usize,
    pending_tasks: Vec<Paused>,
    cancel_epoch: u64,
    pub task_record: Option<TaskRecord>,
    pub total_ms: u64,
    /// Which parts of the last sentence are done.
    heard: crate::speech::Progress,
}

#[derive(Clone)]
pub struct AgentHarness {
    pub providers: ProviderEngine,
    pub executor: ToolExecutor,
    pub traces: TraceStore,
    pub hub: SteeringHub,
    pub live_status: Arc<RwLock<LiveStatus>>,
    pub dom_watch_flag: Option<Arc<std::sync::atomic::AtomicBool>>,
    pub preparer: SessionPreparer,
    pub verifier: VerificationTracker,
    pub lens: DiveLensStore,
    pub local_reflex: opendive_providers::LocalReflexClient,
    pub observer: crate::observer::ObservationRing,
    pub habits: Arc<crate::habits::Habits>,
    pub context_sync: Option<Arc<dyn Fn(&str, Vec<String>) + Send + Sync>>,
    /// Optional native confirmation hook for consequential actions (e.g. un-bypassable Win32 Confirm dialog).
    pub confirm_handler: Option<Arc<dyn Fn(&str, &str, &str) -> bool + Send + Sync>>,
}

/// Turns of one drawing that the stronger model may take. Most drawings need two or three.
const MAX_DRAWING_TURNS: usize = 6;

impl AgentHarness {
    pub fn new(
        providers: ProviderEngine,
        executor: ToolExecutor,
        traces: TraceStore,
        hub: SteeringHub,
    ) -> Self {
        Self {
            providers,
            executor,
            traces,
            hub,
            live_status: Arc::new(RwLock::new(LiveStatus::default())),
            dom_watch_flag: None,
            preparer: SessionPreparer::new(),
            verifier: VerificationTracker::new(),
            lens: DiveLensStore::new(),
            local_reflex: opendive_providers::LocalReflexClient::new(),
            observer: crate::observer::ObservationRing::new(),
            habits: Arc::default(),
            context_sync: None,
            confirm_handler: None,
        }
    }

    pub async fn shutdown_local_reflex(&self) {
        self.local_reflex.shutdown().await;
    }

    pub fn with_confirm_handler<F>(mut self, f: F) -> Self
    where
        F: Fn(&str, &str, &str) -> bool + Send + Sync + 'static,
    {
        self.confirm_handler = Some(Arc::new(f));
        self
    }

    pub fn with_dom_watch_flag(mut self, flag: Arc<std::sync::atomic::AtomicBool>) -> Self {
        self.dom_watch_flag = Some(flag);
        self
    }

    pub fn with_lens_store(mut self, lens: DiveLensStore) -> Self {
        self.lens = lens;
        self
    }

    /// Where to keep what has worked.
    pub fn with_habits(mut self, path: std::path::PathBuf) -> Self {
        self.habits = Arc::new(crate::habits::Habits::load(path));
        self
    }

    pub fn with_context_sync<F>(mut self, f: F) -> Self
    where
        F: Fn(&str, Vec<String>) + Send + Sync + 'static,
    {
        self.context_sync = Some(Arc::new(f));
        self
    }

    /// Concurrently prepares foreground UIA snapshot, network health, and coalesced provider
    /// readiness on mic activation or filler speech ("Uh, can you...") with zero planning turns.
    pub async fn prepare_for_activation(&self, cfg: &AppConfig) {
        let account = cfg.account_id(&cfg.provider);
        let providers = self.providers.for_account(account).with_cli_isolation(cfg.cli_isolation_enabled()).planning_ahead(cfg.think_ahead);
        let ctx = self
            .preparer
            .prepare_concurrent(
                &self.executor.uia,
                &providers,
                cfg,
                &self.hub,
                false,
                ready_reply,
            )
            .await;
        {
            let mut st = self.live_status.write();
            st.network_badge = ctx.network.notch_badge();
            st.network_prompt = ctx.network.user_prompt();
        }
        if let Some(ref snap) = ctx.snapshot {
            self.record_snapshot_visit(snap);
        }
        if cfg.local_reflex_enabled && opendive_providers::discover_dive_vision().has_vision() {
            self.observer.prewarm_visual_eyes_once(ctx.snapshot.as_ref());
        }
        self.read_along(ctx.prepared_ms).await;
    }

    /// Reads the window in front again and again from the first sound until the task starts, so that
    /// the task never begins with waiting for the screen.
    async fn read_along(&self, first_took: u64) {
        static READING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if READING.swap(true, std::sync::atomic::Ordering::SeqCst) { return; }
        let since = Instant::now();
        // A slow page is read less often, so that at most half of the time goes into it.
        let mut pause = first_took.clamp(150, 1200);
        while since.elapsed() < Duration::from_secs(8) {
            tokio::time::sleep(Duration::from_millis(pause)).await;
            if self.status().running { break; }
            let began = Instant::now();
            let Ok(snap) = self.executor.uia.snapshot_foreground(90).await else { break };
            // A task that has started meanwhile reads for itself.
            if self.status().running { break; }
            self.preparer.store_snapshot(snap);
            pause = (began.elapsed().as_millis() as u64).clamp(150, 1200);
        }
        READING.store(false, std::sync::atomic::Ordering::SeqCst);
    }

    /// The window in front as it was read last, unless another window has come to the front since.
    fn screen_now(&self) -> Option<UiSnapshot> {
        self.preparer.fresh_snapshot(Duration::from_millis(900))
            .filter(|s| opendive_cursor::foreground_window_rect().is_none_or(|front| front.0 == s.window.hwnd))
    }

    /// Probes internet reachability/RTT and updates (or clears) the live network status badge
    /// & actionable prompt in both Dynamic Notch and Companion App.
    pub async fn refresh_network_status(
        &self,
        cfg: &AppConfig,
        force: bool,
    ) -> opendive_core::NetworkSnapshot {
        let account = cfg.account_id(&cfg.provider);
        let providers = self.providers.for_account(account);
        let snap = if cfg.network_health_monitoring {
            providers.network_monitor().probe(force).await
        } else {
            providers.network_monitor().snapshot()
        };
        let mut st = self.live_status.write();
        if cfg.network_health_monitoring {
            st.network_badge = snap.notch_badge();
            st.network_prompt = snap.user_prompt();
        } else {
            st.network_badge = None;
            st.network_prompt = None;
        }
        snap
    }

    pub fn status(&self) -> LiveStatus {
        self.live_status.read().clone()
    }

    pub fn set_status_text(&self, text: impl Into<String>) {
        self.live_status.write().status_text = text.into();
    }

    async fn retry_offline(&self, attempt: u8, run_id: &str, step: usize) {
        let label = format!("Offline - retrying {attempt}/3");
        {
            let mut st = self.live_status.write();
            st.network_prompt = Some(label.clone());
            st.offline_retry = Some(label.clone());
            st.status_text = label.clone();
            st.thinking_text = label.clone();
        }
        self.traces.push_event(run_id, TraceEvent::new(
            step, TraceEventKind::StatusUpdate, "Offline retry", &label,
        ));
        tokio::select! {
            _ = self.hub.cancelled() => {}
            _ = tokio::time::sleep(Duration::from_secs(1 << (attempt - 1))) => {}
        }
        let mut st = self.live_status.write();
        st.offline_retry = None;
        st.network_prompt = None;
    }

    /// Run a desktop task with live speech and UIA steering.
    pub async fn run_task(
        &self,
        initial_goal: impl Into<String>,
        cfg: AppConfig,
        pinned_hwnd: Option<isize>,
    ) -> Result<AgentRunOutcome> {
        let mut events = self.hub.subscribe();
        let text = initial_goal.into();
        let initial = SteerEvent::text_final(&text, text.split_whitespace().count());
        self.run_with_events(initial, cfg, pinned_hwnd, None, &mut events).await
    }

    /// Carries out what the user says. A part of a long sentence is worked on as soon as the next one begins.
    pub async fn run_with_events(
        &self, input: SteerEvent, cfg: AppConfig, pinned_hwnd: Option<isize>,
        resume: Option<&AgentRunOutcome>, steer_rx: &mut tokio::sync::broadcast::Receiver<SteerEvent>,
    ) -> Result<AgentRunOutcome> {
        let mut speech = Speech::new(steer_rx, resume.map(|r| r.heard.clone()).unwrap_or_default());
        let Some(mut input) = speech.trim(input) else {
            // All of it has been done already.
            return resume.cloned().ok_or_else(|| anyhow::anyhow!("nothing was said"));
        };
        let mut before: Option<AgentRunOutcome> = None;
        loop {
            let epoch = self.hub.cancel_epoch();
            let mut outcome = self.run_part(input, cfg.clone(), pinned_hwnd, before.as_ref().or(resume), before.is_some(), &mut speech).await?;
            outcome.heard = speech.progress();
            match speech.next_part() {
                Some(next) if !self.hub.is_cancelled() && self.hub.cancel_epoch() == epoch => {
                    input = next;
                    before = Some(outcome);
                }
                _ => return Ok(outcome),
            }
        }
    }

    async fn run_part(
        &self, mut input: SteerEvent, cfg: AppConfig, pinned_hwnd: Option<isize>,
        resume: Option<&AgentRunOutcome>, same_sentence: bool, steer_rx: &mut Speech<'_>,
    ) -> Result<AgentRunOutcome> {
        let started = Instant::now();
        input.text = input.text.trim().to_string();
        {
            let mut status = self.live_status.write();
            anyhow::ensure!(!status.running, "Another task is already active");
            self.hub.reset_for_run();
            #[cfg(target_os = "linux")]
            {
                anyhow::ensure!(
                    input.queued_epoch.is_none_or(|epoch| epoch == self.hub.cancel_epoch()),
                    "Cancelled by user."
                );
                self.hub.set_task_active(true);
            }
            status.running = true;
            status.activity = Activity::Reading;
            status.output_text.clear();
            status.draft_text.clear();
            status.output_clock.clear();
            status.tool_caption = None;
            status.action_flash = None;
            status.output_updated_at = None;
        }
        // RAII guard guarantees `live_status.running` ALWAYS resets to `false` and any open
        // D4.0 attempt span is closed explicitly as `Incomplete` on ANY early return, error,
        // cancel, or unwind — the Notch Stop button and trace span can NEVER get stuck!
        struct RunActiveGuard {
            #[cfg(target_os = "linux")]
            hub: SteeringHub,
            live_status: Arc<RwLock<LiveStatus>>,
            dom_watch_flag: Option<Arc<std::sync::atomic::AtomicBool>>,
            traces: TraceStore,
            run_id: Arc<RwLock<Option<String>>>,
            started: Instant,
        }
        impl Drop for RunActiveGuard {
            fn drop(&mut self) {
                #[cfg(target_os = "linux")]
                self.hub.set_task_active(false);
                let mut st = self.live_status.write();
                st.running = false;
                st.draft_text.clear();
                st.offline_retry = None;
                st.activity = Activity::Idle;
                if let Some(ref flag) = self.dom_watch_flag {
                    flag.store(false, std::sync::atomic::Ordering::SeqCst);
                }
                if let Some(ref id) = *self.run_id.read() {
                    self.traces.close_open_attempts(
                        id,
                        AttemptOutcome::Incomplete,
                        self.started.elapsed().as_millis() as u64,
                        "run exited with open attempt span",
                    );
                }
            }
        }
        let guard_run_id: Arc<RwLock<Option<String>>> = Arc::new(RwLock::new(None));
        let _run_guard = RunActiveGuard {
            #[cfg(target_os = "linux")]
            hub: self.hub.clone(),
            live_status: Arc::clone(&self.live_status),
            dom_watch_flag: self.dom_watch_flag.clone(),
            traces: self.traces.clone(),
            run_id: Arc::clone(&guard_run_id),
            started,
        };
        if let Some(ref flag) = self.dom_watch_flag {
            flag.store(cfg.dom_event_steering, std::sync::atomic::Ordering::SeqCst);
        }

        let (run_id, offset) = resume.and_then(|prior| {
            let id = &prior.run_id;
            self.traces.resume(id, &input.text).map(|step| {
                self.traces.update_model_info(id, cfg.provider.id(), &cfg.model, cfg.reasoning_effort.as_str());
                (id.to_string(), step)
            })
        }).unwrap_or_else(|| (self.traces.start_run(RunTrace::new(
            &input.text, cfg.provider.id(), &cfg.model, cfg.reasoning_effort.as_str(),
        )), 0));
        *guard_run_id.write() = Some(run_id.clone());
        // "Undo that" means the whole sentence.
        if !same_sentence {
            self.executor.undo_log.begin();
            self.habits.begin(&input.text);
        }
        // Whether the steps of this run belong to one request, said once, and all of them worked.
        let mut straight = !same_sentence;
        let attempt_id = self.traces.start_attempt(
            &run_id,
            CorrelationIds {
                session_id: input.session,
                utterance_id: input.utterance,
                transcript_revision: Some(input.revision),
                intent_generation: Some(self.hub.intent_generation()),
                ..Default::default()
            },
        );
        self.traces.update_attempt(&run_id, attempt_id, |s| {
            if let Some(onset) = input.speech_onset_ms {
                AttemptSpan::record_earliest(&mut s.audio_cue_ms, onset);
            }
            if let Some(lv) = input.last_voiced_ms {
                s.last_voiced_ms = Some(lv);
            }
            if input.is_final {
                AttemptSpan::record_earliest(&mut s.final_received_ms, started.elapsed().as_millis() as u64);
            } else {
                AttemptSpan::record_earliest(&mut s.partial_emitted_ms, started.elapsed().as_millis() as u64);
                AttemptSpan::record_earliest(&mut s.usable_intent_ms, started.elapsed().as_millis() as u64);
            }
        });

        {
            let mut st = self.live_status.write();
            st.running = true;
            st.step = 0;
            st.goal = input.text.clone();
            st.status_text = format!("Starting: {}", input.text);
            st.thinking_text.clear();
            st.tool_text.clear();
            st.last_run_id = Some(run_id.clone());
        }

        let continuation = resume.filter(|prev| prev.run_id == run_id && input.extends(&prev.latest_input));
        let event = if continuation.is_some() {
            TraceEvent::new(offset, TraceEventKind::WordSteer,
                format!("Live continuation ({} words)", input.word_count), format!("Full: \"{}\"", input.text))
        } else {
            TraceEvent::new(offset, TraceEventKind::RunStarted,
                format!("Started ({} · {})", cfg.provider.short_name(), cfg.model), format!("Goal: {}", input.text))
        };
        self.traces.push_event(&run_id, event);

        // Capture initial foreground (or pinned sandbox) UIA DOM (reusing fresh SessionPreparer cache!)
        // Race against `hub.cancelled()` so pressing Stop during a heavy browser UIA scan aborts in <1ms!
        let mut last_snap: Option<UiSnapshot> = match pinned_hwnd {
            None if crate::local::early_launch(&input, Some(&self.executor.apps)).is_some()
                || crate::chain::begins(&input.text, input.is_final, Some(&self.executor.apps)) => {
                self.screen_now()
            }
            Some(hwnd) => {
                let _ = self.executor.focus_hwnd(hwnd);
                tokio::select! {
                    biased;
                    _ = self.hub.cancelled() => None,
                    snap = async {
                        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
                        self.executor.uia.snapshot_window(hwnd, 90).await.ok()
                    } => snap,
                }
            }
            None => match self.screen_now() {
                Some(cached) => Some(cached),
                None => tokio::select! {
                    biased;
                    _ = self.hub.cancelled() => None,
                    snap = self.executor.uia.snapshot_foreground(90) => snap.ok(),
                },
            },
        };

        // Structured TaskRecord preserving constraints, target bindings, pending draft slots,
        // and recent canvas shape geometry across consecutive turns in the same session!
        let mut task_record = match resume.and_then(|p| p.task_record.clone()) {
            Some(mut prev_rec) if resume.is_some_and(|p| p.run_id == run_id) => {
                if prev_rec.try_fill_pending_draft(&input) {
                    self.traces.push_event(
                        &run_id,
                        TraceEvent::new(
                            offset,
                            TraceEventKind::LocalDecision,
                            "Filled pending draft slot",
                            prev_rec.status_report(),
                        ),
                    );
                } else {
                    prev_rec.ingest_utterance(&input);
                }
                prev_rec
            }
            Some(prev_rec) => {
                let mut fresh = TaskRecord::from_utterance(&input);
                if last_snap.as_ref().is_some_and(is_canvas_app_snap) {
                    fresh.canvas_shapes = prev_rec.canvas_shapes;
                }
                fresh
            }
            _ => TaskRecord::from_utterance(&input),
        };
        let mut active_canvas_tool = String::from("Shape");
        let mut last_canvas_click_xy: Option<(i32, i32)> = None;
        let mut last_hotkey_was_select_all = false;
        if let Some(onset) = input.speech_onset_ms {
            self.traces.update_metrics(&run_id, |m| {
                m.speech_onset_ms = Some(onset);
                if input.is_final {
                    m.final_transcript_ms = Some(started.elapsed().as_millis() as u64);
                } else {
                    m.first_intent_ms = Some(started.elapsed().as_millis() as u64);
                }
            });
        }
        let mut exec_gate = ExecutionGate::new();
        if last_snap.is_some() {
            exec_gate.note_dom_refreshed();
        }
        let mut first_dispatch_recorded = false;
        let mut first_effect_recorded = false;
        let mut exec_total_ms = 0u64;
        let mut verify_total_ms = 0u64;
        let mut model_calls_count = 0usize;
        let mut model_executed_actions = 0usize;
        let mut non_nav_actions_executed = 0usize;
        let mut annotation_succeeded = false;
        let mut unexecuted_done_rejects = 0usize;
        // How often the model was sent back to work after it had given up.
        let mut sent_back = 0usize;
        let mut answered_for_draft = false;
        let mut premature_done_rejects = 0usize;
        let mut missing_visual_checks = 0usize;
        let mut saw_visual_on_last_turn: bool;
        let mut local_actions_count = 0usize;
        let mut streamed_actions_count = 0usize;
        let mut started_before_speech_end = false;
        let mut verification_state = VerificationState::Executed;
        let mut full_uia_count = 0usize;
        let mut targeted_uia_count = 0usize;
        let mut local_cv_checks = 0usize;
        let mut observation_wait_ms = 0u64;
        let mut observation = LastObservation::default();
        let mut image_dedup = crate::verify::ImageDeduplicator::new();
        let account_scope_key = format!(
            "{}:{:?}",
            cfg.provider.id(),
            cfg.account_id(&cfg.provider)
        );
        let mut active_lens_prompt: Option<String> = None;
        let mut pending_images: Vec<ChatImage> = Vec::new();
        let mut view_baseline = ViewBaseline::default();
        if last_snap.is_some() {
            full_uia_count += 1;
        }

        // Resolve any active Dive Lens visual selection ONCE (ShowMe / AssistMe / DoIt)
        if let Some(sel) = self.lens.current() {
            let resolved = resolve_lens_selection(&self.executor.uia, &sel).await;
            self.traces.push_event(
                &run_id,
                TraceEvent::new(
                    offset,
                    TraceEventKind::LensSelection,
                    format!("Dive Lens ({:?})", sel.mode),
                    &resolved.prompt_block,
                ),
            );
            active_lens_prompt = Some(resolved.prompt_block);
            if let Some(crop) = resolved.crop_image {
                let encoded = crop.base64_data.len() as u64;
                self.traces.record_image_telemetry(
                    &run_id,
                    ImageTelemetry {
                        source: ImageSourceKind::LensCrop,
                        step: offset,
                        width: 0,
                        height: 0,
                        encoded_bytes: encoded,
                        request_bytes: None,
                        hash_fnv64: fnv1a_64(crop.base64_data.as_bytes()),
                        encode_ms: 0,
                        provider_delivered: false,
                        monotonic_ms: Some(started.elapsed().as_millis() as u64),
                    },
                );
                pending_images.push(crop);
            }
        }

        if let Some(ref snap) = last_snap {
            self.record_snapshot_visit(snap);
            self.traces.push_event(
                &run_id,
                TraceEvent::new(
                    offset,
                    TraceEventKind::DomSnapshot,
                    format!("Initial UIA DOM ({} nodes)", snap.nodes.len()),
                    snap.to_compact_prompt(90),
                )
                .with_duration(snap.captured_ms),
            );
        }
        let mut verification_frame = false;
        let mut parse_failures = 0;
        let mut provider_blocked = false;
        let mut reminded_renderer = false;
        let mut reminded_annotate = false;
        let mut task_created_at = Instant::now();
        let mut last_action_report = String::new();
        let mut retargeted_scroll = None;
        let mut last_tool_sig = String::new();
        let mut repeat_count = 0usize;
        let mut recovery_note = String::new();
        let mut needs_visual_verify = false;
        let mut verify_passes = 0usize;
        const MAX_VISUAL_VERIFY_PASSES: usize = 2;
        let mut final_success = false;
        let mut final_quiet = false;
        #[cfg(target_os = "linux")]
        let mut silent = false;
        #[cfg(not(target_os = "linux"))]
        let silent = false;
        let mut final_summary = String::new();
        let mut steps_taken = 0usize;
        let mut task_actions_taken = 0usize;
        let mut committed_prefix = String::new();

        let mut cfg = cfg;
        // Which of the Claude models works on this task. It only ever gets a stronger one.
        let mut picked = cfg.picks_model().then_some(0);
        if picked.is_some() {
            cfg.pick_model(0);
        }
        if cfg.realtime_mode {
            cfg.cursor_glide_ms = 0;
        }
        struct ObserverGuard(crate::observer::ObservationRing);
        impl Drop for ObserverGuard {
            fn drop(&mut self) {
                self.0.set_active(false);
            }
        }
        self.observer.set_active(true);
        self.observer.set_visual_eyes_active(
            cfg.local_reflex_enabled
                && pinned_hwnd.is_none()
                && opendive_providers::discover_dive_vision().has_vision(),
            &input.text,
        );
        let _observer_guard = ObserverGuard(self.observer.clone());

        let account = cfg.account_id(&cfg.provider);
        let providers = self.providers.for_account(account).with_cli_isolation(cfg.cli_isolation_enabled()).planning_ahead(cfg.think_ahead);
        let model_signature = format!(
            "{}:{}:{}:{account:?}",
            cfg.provider.id(),
            cfg.model,
            cfg.reasoning_effort.as_str()
        );
        let model_label = cfg.model_pill_label();
        // Roll over the underlying ACP LLM context every 10 turns (or on model switch) so turn #92
        // stays just as fast as turn #1 (~2s instead of 14s!). At turn 7 (70% full), fire an async
        // background sidecar pre-compactor + standby session pre-warm so Turn 10 swaps with 0ms stall!
        const MAX_ACP_TURNS_BEFORE_ROLLOVER: usize = 10;
        const PRECOMPACT_TRIGGER_TURN: usize = 7;
        let switched_model = resume.filter(|p| p.run_id == run_id && p.model_signature != model_signature);
        let same_acp_context = resume.is_some_and(|p| {
            p.used_provider
                && p.run_id == run_id
                && p.model_signature == model_signature
                && p.provider_turns_in_session < MAX_ACP_TURNS_BEFORE_ROLLOVER
        });
        let mut needs_session = !same_acp_context;
        if needs_session && cfg.provider == opendive_core::ProviderKind::Claude { providers.rest().await; }
        let mut used_provider = same_acp_context;
        let mut provider_turns_in_session = if same_acp_context {
            resume.map_or(0, |p| p.provider_turns_in_session)
        } else {
            0
        };
        let mut prior_history: Vec<SessionTurn> = resume
            .map(|p| p.history.clone())
            .unwrap_or_default();
        let mut total_history_turns: usize = resume
            .map(|p| p.total_history_turns.max(p.history.len()))
            .unwrap_or(0);
        let mut compacted_memory: Option<CompactedMemory> = resume
            .filter(|p| p.run_id == run_id)
            .and_then(|p| p.compacted.clone());
        let precompact_slot: Arc<RwLock<Option<CompactedMemory>>> = Arc::new(RwLock::new(None));
        let mut precompact_launched = false;
        let mut recent_actions: Vec<String> = resume
            .map(|p| p.recent_actions.clone())
            .unwrap_or_default();
        let mut total_actions_count: usize = recent_actions.len();

        // T3-style Provider Context Handoff when user switches provider/model mid-session!
        let mut handoff_packet: Option<String> = None;
        if let Some(prev) = switched_model {
            let mut packet = format!(
                "[PROVIDER CONTEXT HANDOFF]\nSwitched from {} to {} inside the SAME continuous session.\nContinue seamlessly from the current desktop state without repeating already completed work.\n",
                prev.model_label, model_label
            );
            if !prev.history.is_empty() {
                packet.push_str("Prior completed turns handed off:\n");
                for (i, h) in prev.history.iter().rev().take(6).rev().enumerate() {
                    packet.push_str(&format!("{}. User: \"{}\" -> {}\n", i + 1, h.goal, h.summary));
                }
            }
            if !prev.recent_actions.is_empty() {
                packet.push_str("Recent actions already executed:\n");
                for act in prev.recent_actions.iter().rev().take(8).rev() {
                    packet.push_str(&format!("- {}\n", act));
                }
            }
            let mem = self.executor.memory.compact_prompt_context(1100);
            if !mem.is_empty() {
                packet.push_str(&mem);
            }
            let visible_note = format!(
                "Handed off {} turn(s) and {} action(s) from {} -> {}",
                prev.history.len(),
                prev.recent_actions.len(),
                prev.model_label,
                model_label
            );
            self.traces.push_event(
                &run_id,
                TraceEvent::new(
                    offset,
                    TraceEventKind::ContextHandoff,
                    format!("Handoff · {} → {}", prev.model_label, model_label),
                    visible_note,
                ),
            );
            handoff_packet = Some(packet);
        }
        // Keep a separate checkpoint for each unfinished task. Never queue stale model
        // steps or screen coordinates: resumption always starts from a fresh observation.
        let cancel_epoch = self.hub.cancel_epoch();
        let mut pending = resume.filter(|p| p.run_id == run_id && p.cancel_epoch == cancel_epoch)
            .map(|p| p.pending_tasks.clone()).unwrap_or_default();
        let mut transition: Option<Change> = None;
        let mut round = 0usize;
        // What the words themselves have done so far, before any model took over.
        let mut chain_done: Vec<crate::chain::Step> = Vec::new();
        let mut chain_log: Vec<String> = Vec::new();
        let mut actions_before = total_actions_count;
        let mut streamed_before = 0;
        // A plan that was made while the user was still speaking.
        let mut foreseen: Option<ReadyPlan> = None;
        let mut offline_attempts = 0u8;
        let linux_independent = cfg!(target_os = "linux") && cfg.pointer_independent_mode;
        let readiness_ttl = Duration::from_secs(cfg.readiness_ttl_secs.max(15));
        let mut model_ready = cfg.saves_model_requests() || providers.is_ready_cached(
            &cfg.provider,
            cfg.api(),
            &cfg.model,
            cfg.reasoning_effort,
            cfg.codex_fast_enabled(),
            readiness_ttl,
        );
        #[cfg(target_os = "linux")]
        let mut jev_hint = None;
        #[cfg(target_os = "linux")]
        let mut tried_jev = false;
        let mut bot_game: Option<crate::bot::Game> = None;
        let mut progress = Progress::default();
        #[cfg(target_os = "linux")]
        let mut cookie_opened = false;

        let mut escalation = crate::model_profile::EscalationTracker::new(2);
        let mut planned_ahead = false;
        let mut drawing_turns = 0;
        let mut strong_plan = String::new();
        let app_notes = opendive_core::AppNotesStore::load();
        // Only while more of the sentence is expected.
        let stream_early = cfg.streaming_execution;
        // The words at which planning ahead gave up. More words are a new chance.
        let mut gave_up_at: Option<String> = None;
        // What was opened and looked up for this task from the words alone.
        let mut scouted: Vec<opendive_providers::PlannedStep> = continuation.filter(|prev| input.extends(&prev.latest_input))
            .map(|prev| crate::scout::scout(&prev.latest_input.text, true, Some(&self.executor.apps)).steps).unwrap_or_default();
        'planning: loop {
            if cfg.model.trim().is_empty() {
                final_summary = "No model selected. Choose a model in Settings.".into();
                self.traces.push_event(&run_id, TraceEvent::new(offset,TraceEventKind::Error,"Model required",&final_summary));
                break;
            }
            if self.hub.is_cancelled() {
                let cancel_t0 = Instant::now();
                let _ = emergency_release_all_inputs();
                exec_gate.on_cancel();
                let ack_ms = cancel_t0.elapsed().as_millis() as u64;
                self.traces.update_metrics(&run_id, |m| m.cancel_ack_ms = Some(ack_ms));
                final_success = false;
                final_summary = "Cancelled by user.".into();
                break;
            }
            if let Some(change) = transition.take() {
                straight = false;
                bot_game = None;
                #[cfg(target_os = "linux")]
                { cookie_opened = false; }
                let step = offset + steps_taken;
                let log = |title: &str, detail: &str| self.traces.push_event(&run_id,
                    TraceEvent::new(step, TraceEventKind::StatusUpdate, title, detail));
                if let Some(ref flag) = self.dom_watch_flag {
                    flag.store(cfg.dom_event_steering, std::sync::atomic::Ordering::SeqCst);
                }
                let mut restore = None;
                if let Change::Interrupt(next) | Change::Replace(next) = &change {
                    if next.is_final {
                        pending.retain(|old| {
                            !agenda::retires_game(&old.input.text, &next.text)
                                && !agenda::retires_closed_app(&old.input.text, &next.text)
                        });
                    }
                }
                match change {
                    Change::Stop => {
                        let cancel_t0 = Instant::now();
                        let _ = emergency_release_all_inputs();
                        exec_gate.on_cancel();
                        self.hub.request_cancel();
                        let ack_ms = cancel_t0.elapsed().as_millis() as u64;
                        self.traces.update_metrics(&run_id, |m| m.cancel_ack_ms = Some(ack_ms));
                        final_summary = "Cancelled by user.".into();
                        break;
                    }
                    Change::DropPrevious | Change::DropOriginal => {
                        if !pending.is_empty() {
                            let index = if matches!(change, Change::DropOriginal) { 0 } else { pending.len() - 1 };
                            log("Discarded paused task", &pending.remove(index).input.text);
                        }
                        recovery_note = "Continue the current task only. Check progress before acting.".into();
                        continue;
                    }
                    Change::Discard | Change::Finished => {
                        let finished = matches!(change, Change::Finished);
                        if silent {
                            // Restore the paused task without publishing or saving a reply.
                            final_summary.clear();
                        } else if final_success {
                            prior_history.push(SessionTurn { goal: input.text.clone(), summary: final_summary.clone() });
                            total_history_turns += 1;
                            log("Interruption completed", &final_summary);
                            self.live_status.write().publish_reply(&final_summary);
                        } else {
                            log("Discarded current task", &input.text);
                            remember_unfinished(&mut prior_history, &mut total_history_turns, &input.text, &recent_actions);
                        }
                        let mut next_restore = None;
                        // Someone who asks for something new has moved on. Only a remark in between, or words
                        // such as "and then go on", lead back to the interrupted task.
                        if !silent && !agenda::goes_back_after(&input.text) {
                            for old in pending.drain(..) {
                                log("Left interrupted task", &old.input.text);
                            }
                        }
                        while let Some(old) = pending.pop() {
                            if agenda::retires_game(&old.input.text, &input.text) {
                                log("Retired stopped game", &old.input.text);
                                continue;
                            }
                            if agenda::retires_closed_app(&old.input.text, &input.text) {
                                log("Retired closed-app paused task", &old.input.text);
                                continue;
                            }
                            if old.created_at.elapsed() > Duration::from_secs(35)
                                || agenda::is_ephemeral_paused_goal(&old.input.text)
                            {
                                log("Retired stale paused task", &old.input.text);
                                continue;
                            }
                            if last_snap
                                .as_ref()
                                .is_some_and(|s| crate::local::navigation_reached(&old.input.text, s))
                            {
                                log("Retired completed paused navigation", &old.input.text);
                                continue;
                            }
                            next_restore = Some(old);
                            break;
                        }
                        let Some(old) = next_restore else {
                            if silent { break; }
                            if finished {
                                self.traces.push_event(
                                    &run_id,
                                    TraceEvent::new(step, TraceEventKind::RunCompleted, "Done", &final_summary),
                                );
                            } else {
                                final_summary = "Discarded the current task.".into();
                            }
                            break;
                        };
                        if final_success && !silent {
                            self.executor.memory.append_session_turn(&input.text, &final_summary);
                        }
                        restore = Some(old);
                    }
                    Change::Interrupt(next) => {
                        // What "it" and "try again" refer to, even though it never finished.
                        remember_unfinished(&mut prior_history, &mut total_history_turns, &input.text, &recent_actions);
                        // D4.2: Never stash a destructive, completed, closed-app, or stale task onto the paused stack!
                        if agenda::clears_pending_on_replace(&next.text) {
                            for old in pending.drain(..) {
                                log("Retired abandoned paused task", &old.input.text);
                            }
                        } else if last_snap.as_ref().is_some_and(|s| crate::local::navigation_reached(&input.text, s)) {
                            log("Retired completed navigation", &input.text);
                        } else if agenda::retires_closed_app(&input.text, &next.text) {
                            log("Retired closed-app task before detour", &input.text);
                        } else if agenda::is_destructive_goal(&input.text) {
                            log("Dropped destructive goal before detour (never auto-resumed)", &input.text);
                        } else if agenda::is_ephemeral_paused_goal(&input.text)
                            || task_created_at.elapsed() > Duration::from_secs(35)
                        {
                            log("Dropped ephemeral task before detour", &input.text);
                        } else {
                            log("Paused task", &input.text);
                            pending.push(Paused {
                                input: input.clone(),
                                prefix: std::mem::take(&mut committed_prefix),
                                actions: std::mem::take(&mut recent_actions),
                                last_result: std::mem::take(&mut last_action_report),
                                window: last_snap.as_ref().map(|s| s.window.clone()),
                                verify: needs_visual_verify, passes: verify_passes, round,
                                created_at: task_created_at,
                            });
                            // Keep at most 2 paused tasks so nested detours resume cleanly while
                            // 35s TTL + ephemeral/closed-app filters prevent zombie task stacks.
                            while pending.len() > 2 {
                                pending.remove(0);
                            }
                        }
                        // Switching to an explicit detour invalidates inherited edit/send bindings!
                        task_record.reset_for_unrelated_task(&next);
                        task_created_at = Instant::now();
                        input = next;
                    }
                    Change::Replace(next) => {
                        log("Replaced task", &input.text);
                        let is_consecutive_scroll = crate::local::is_scroll_command(&input.text)
                            && crate::local::is_scroll_command(&next.text);
                        if !is_consecutive_scroll {
                            remember_unfinished(&mut prior_history, &mut total_history_turns, &input.text, &recent_actions);
                        }
                        if !is_consecutive_scroll {
                            if agenda::clears_pending_on_replace(&next.text) {
                                for old in pending.drain(..) {
                                    log("Retired abandoned paused task", &old.input.text);
                                }
                            } else {
                                pending.retain(|old| {
                                    let keep = old.created_at.elapsed() <= Duration::from_secs(35)
                                        && !agenda::is_ephemeral_paused_goal(&old.input.text)
                                        && !agenda::retires_closed_app(&old.input.text, &next.text);
                                    if !keep {
                                        log("Retired stale paused task", &old.input.text);
                                    }
                                    keep
                                });
                            }
                        }
                        if is_consecutive_scroll {
                            task_record.ingest_utterance(&next);
                        } else {
                            task_record.reset_for_unrelated_task(&next);
                        }
                        task_created_at = Instant::now();
                        input = next;
                    }
                }
                pending_images.clear();
                observation.latest = None;
                view_baseline.clear();
                verification_frame = false;
                parse_failures = 0;
                reminded_renderer = false;
                reminded_annotate = false;
                progress = Progress::default();
                last_tool_sig.clear();
                repeat_count = 0;
                handoff_packet = None;
                needs_session = true;
                provider_turns_in_session = 0;
                precompact_launched = false;
                final_success = false;
                final_summary.clear();
                #[cfg(target_os = "linux")]
                {
                    silent = false;
                    final_quiet = false;
                }
                if let Some(old) = restore {
                    input = old.input;
                    committed_prefix = old.prefix;
                    recent_actions = old.actions;
                    task_actions_taken = recent_actions.len();
                    last_action_report = old.last_result;
                    needs_visual_verify = old.verify;
                    verify_passes = old.passes;
                    round = old.round.saturating_sub(1);
                    task_created_at = old.created_at;
                    log("Resuming task", &input.text);
                    let mut window_note = String::new();
                    if let Some(win) = old.window {
                        // Never auto-refocus OpenDive's own companion window when resuming a task!
                        if !opendive_uia::is_self_window(&win) {
                            window_note = format!("Previously active window: {} ({}).", win.title, win.process_name);
                            // Check identity before restoring focus. A handle may have been recycled.
                            if pinned_hwnd.is_none() && win.hwnd != 0 && !win.process_name.is_empty()
                                && self.executor.uia.list_windows().await.is_ok_and(|wins|
                                    wins.iter().any(|w| w.hwnd == win.hwnd && w.process_name == win.process_name
                                        && w.title == win.title)) && !self.hub.is_cancelled() {
                                let _ = self.executor.focus_hwnd(win.hwnd);
                            }
                        }
                    }
                    recovery_note = format!(
                        "[RESUMED TASK] {window_note} Check the current window and restore the right app/tab before acting. Continue unfinished work only. Never repeat completed actions or use old element IDs. Recent progress:\n{}",
                        recent_actions.join("\n"));
                    if last_action_report.is_empty() && !recent_actions.is_empty() {
                        last_action_report = recent_actions.join("\n");
                    }
                } else {
                    log("New active task", &input.text);
                    scouted.clear();
                    gave_up_at = None;
                    foreseen = None;
                    // The new task may run without a model and starts with the quick one, like any other.
                    chain_done.clear();
                    chain_log.clear();
                    actions_before = total_actions_count;
                    streamed_before = streamed_actions_count;
                    if picked.is_some() {
                        picked = Some(0);
                        cfg.pick_model(0);
                    }
                    round = 0;
                    task_actions_taken = 0;
                    non_nav_actions_executed = 0;
                    annotation_succeeded = false;
                    premature_done_rejects = 0;
                    needs_visual_verify = false;
                    verify_passes = 0;
                    committed_prefix.clear();
                    recent_actions.clear();
                    last_action_report.clear();
                    recovery_note.clear();
                }
                self.traces.update_goal(&run_id, &input.text);
                {
                    let mut st = self.live_status.write();
                    st.goal = input.text.clone();
                    st.activity = Activity::Reading;
                    st.action_flash = None;
                    st.tool_caption = None;
                    st.thinking_text.clear();
                    st.tool_text.clear();
                    st.status_text = format!("{} · {} paused", input.text, pending.len());
                }
                last_snap = match pinned_hwnd {
                    Some(hwnd) => tokio::select! {
                        biased;
                        _ = self.hub.cancelled() => None,
                        snap = self.executor.uia.snapshot_window(hwnd, 90) => snap.ok(),
                    },
                    None if crate::local::is_scroll_command(&input.text)
                        && last_snap.as_ref().is_some_and(|s| opendive_cursor::foreground_window_rect()
                            .is_some_and(|w| w.0 == s.window.hwnd)) => last_snap.take(),
                    None if last_action_report.is_empty() && crate::local::early_launch(&input, Some(&self.executor.apps)).is_some() => None,
                    None => tokio::select! {
                        biased;
                        _ = self.hub.cancelled() => None,
                        snap = self.executor.uia.snapshot_foreground(90) => snap.ok(),
                    },
                };
                if self.hub.is_cancelled() { continue; }
            }
            let demand = crate::model_profile::demand_in(&input.text, &prior_history.iter().map(|t| t.goal.clone()).collect::<Vec<_>>());
            if picked.is_some_and(|now| demand > now) {
                picked = Some(demand);
                cfg.pick_model(demand);
                self.traces.push_event(&run_id, TraceEvent::new(offset + steps_taken, TraceEventKind::StatusUpdate,
                    format!("Demanding task → {}", cfg.model_display_name()), "Chosen automatically"));
            }
            round += 1;
            let continuous_mode = is_continuous_until_stop_goal(&input.text);
            if !continuous_mode && cfg.max_steps > 0 && round > cfg.max_steps {
                break;
            }
            steps_taken += 1;
            let step = offset + steps_taken;
            if self.hub.is_cancelled() {
                final_summary = "Cancelled by user.".into();
                self.traces.push_event(
                    &run_id,
                    TraceEvent::new(step, TraceEventKind::RunCancelled, "Run Cancelled", &final_summary),
                );
                break;
            }

            // Background watermarked pre-compaction + standby session pre-warm at 70% of rollover
            // budget (turn 7 of 10). Runs concurrently on an isolated sidecar session so turns 8-10
            // execute with ZERO interruption, and Turn 10 swaps in the compressed memory + verbatim
            // delta turns with 0ms stall!
            if provider_turns_in_session >= PRECOMPACT_TRIGGER_TURN
                && provider_turns_in_session < MAX_ACP_TURNS_BEFORE_ROLLOVER
                && !precompact_launched
                && used_provider
            {
                precompact_launched = true;
                // 1) Pre-warm the NEXT standby session so Turn 10 rollover skips ~1.2s session/new!
                let warm_providers = providers.clone();
                let warm_kind = cfg.provider.clone();
                let warm_model = cfg.model.clone();
                let warm_effort = cfg.reasoning_effort;
                let prompt = standby_system_prompt(&cfg);
                tokio::spawn(async move {
                    let _ = warm_providers
                        .warm_up_session(warm_kind, &warm_model, warm_effort, &prompt)
                        .await;
                });

                // 2) Compact older turns/actions in the background if there is real state to distill
                if let Some(digest_prompt) = build_precompaction_input(
                    compacted_memory.as_ref(),
                    &prior_history,
                    total_history_turns,
                    &recent_actions,
                    total_actions_count,
                    &input.text,
                ) {
                    let slot = Arc::clone(&precompact_slot);
                    let bg_providers = providers.clone();
                    let bg_kind = cfg.provider.clone();
                    let bg_byok = cfg.api().clone();
                    let bg_model = cfg.model.clone();
                    let snap_turns = total_history_turns;
                    let snap_actions = total_actions_count;
                    let snap_intent_gen = self.hub.intent_generation();
                    tokio::spawn(async move {
                        let t0 = Instant::now();
                        if let Ok(Some(summary)) = bg_providers
                            .compact_context(
                                &bg_kind,
                                &bg_byok,
                                &bg_model,
                                crate::prompt::compaction_prompt(),
                                &digest_prompt,
                            )
                            .await
                        {
                            let clean = summary.trim();
                            if !clean.is_empty() && clean.len() <= 1400 {
                                *slot.write() = Some(CompactedMemory {
                                    summary: clean.to_string(),
                                    covered_turns: snap_turns,
                                    covered_actions: snap_actions,
                                    elapsed_ms: t0.elapsed().as_millis() as u64,
                                    watermark_intent_generation: snap_intent_gen,
                                });
                            }
                        }
                    });
                }
            }

            // In long-running sessions, roll over the underlying ACP session every 10 turns so
            // turn #100 stays just as fast (~2s) as turn #1 without overflowing provider context!
            // Never block waiting for background pre-compaction: swap instantaneously if ready!
            if provider_turns_in_session >= MAX_ACP_TURNS_BEFORE_ROLLOVER {
                needs_session = true;
                provider_turns_in_session = 0;
                precompact_launched = false;
                if let Some(ready) = precompact_slot.write().take() {
                    if ready.is_fresh_for_generation(self.hub.intent_generation()) {
                        let detail = format!(
                            "Swapped pre-compacted summary (0ms main-loop stall · background {}ms · covered {} turns, {} actions)",
                            ready.elapsed_ms, ready.covered_turns, ready.covered_actions
                        );
                        self.traces.push_event(
                            &run_id,
                            TraceEvent::new(
                                step,
                                TraceEventKind::ContextHandoff,
                                "Pre-compacted context swapped (0ms stall)",
                                detail,
                            ),
                        );
                        compacted_memory = Some(ready);
                    } else {
                        self.traces.push_event(
                            &run_id,
                            TraceEvent::new(
                                step,
                                TraceEventKind::StatusUpdate,
                                "Rejected stale compaction watermark",
                                format!(
                                    "Discarded background compaction from intent gen {} (current gen {})",
                                    ready.watermark_intent_generation,
                                    self.hub.intent_generation()
                                ),
                            ),
                        );
                    }
                }
            }

            self.live_status.write().step = step;

            let pending_launch = if round == 1 && pinned_hwnd.is_none() {
                crate::local::early_launch(&input, Some(&self.executor.apps))
                    .map(|action| (input.clone(), action))
            } else { None };
            // Drain any queued 3-word user steers & coalesce DOM-change steers (keep latest 2!)
            let mut steer_notes = Vec::new();
            let mut dom_steers = Vec::new();
            while let Ok(ev) = steer_rx.try_recv() {
                if ev.source == SteerSource::DomChange {
                    dom_steers.push(ev);
                } else {
                    if agenda::is_stale_revision(&input, &ev) {
                        continue;
                    }
                    if let Some(change) = agenda::route(&input, &ev) {
                        self.hub.bump_intent_generation();
                        transition = Some(change);
                        continue 'planning;
                    }
                    self.apply_steer_event(&run_id, step, &ev, &mut input, &mut committed_prefix, &mut steer_notes);
                }
            }
            // Also after the model was asked about words that were misheard at first and corrected since,
            // as long as nothing but this sentence has acted.
            let by_voice = matches!(input.source, SteerSource::VoiceFinal | SteerSource::VoicePartial);
            let only_chain = streamed_actions_count == streamed_before && total_actions_count == actions_before + chain_done.len();
            let starts = (round == 1 || by_voice) && only_chain && chain_done.is_empty() && last_action_report.is_empty()
                && (self.is_known(&cfg, &input) || crate::chain::begins(&input.text, input.is_final, Some(&self.executor.apps)));
            let resumes = by_voice && only_chain
                && crate::chain::resumes(&input.text, input.is_final, &chain_done, Some(&self.executor.apps));
            if (starts || resumes) && pinned_hwnd.is_none() && !cfg.controller_observation_mode
            {
                let before_end = !input.is_final;
                if !model_ready && !crate::chain::is_complete(&input.text) {
                    self.warm_planner(&cfg);
                }
                let ran = self.run_chain(&run_id, step, &cfg, cancel_epoch, &mut exec_gate, &mut chain_done, &mut input,
                    &mut committed_prefix, &mut steer_notes, steer_rx).await;
                task_record.ingest_utterance(&input);
                let count = ran.log.len();
                local_actions_count += count;
                total_actions_count += count;
                task_actions_taken += count;
                exec_total_ms += ran.action_ms;
                if let Some(first) = ran.first_dispatch {
                    first_dispatch_recorded = true;
                    started_before_speech_end |= before_end;
                    let ms = first.saturating_duration_since(started).as_millis() as u64;
                    self.traces.update_metrics(&run_id, |m| {
                        m.first_dispatch_ms.get_or_insert(ms);
                        m.started_before_speech_end |= started_before_speech_end;
                    });
                }
                recent_actions.extend(ran.log.iter().cloned());
                chain_log.extend(ran.log);
                match ran.end {
                    ChainEnd::Cancelled => continue 'planning,
                    ChainEnd::Change(change) => {
                        transition = Some(change);
                        continue 'planning;
                    }
                    ChainEnd::Finished => {
                        final_success = true;
                        verification_state = VerificationState::Executed;
                        // An answer must be read. Everything else is visible anyway.
                        let answers: Vec<&str> = chain_done.iter().filter(|s| s.tool == "answer").filter_map(|s| s.args["text"].as_str()).collect();
                        // What could not be taken back must be read as well.
                        let kept = chain_log.iter().rfind(|line| line.contains("Cannot be undone"));
                        final_quiet = answers.is_empty() && kept.is_none();
                        final_summary = match kept {
                            Some(line) => line.rsplit_once(" (").map_or(line.as_str(), |(said, _)| said).to_string(),
                            None if answers.is_empty() => chain_log.join("\n"),
                            None => answers.join("\n"),
                        };
                        self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::RunCompleted,
                            "Done", &final_summary).with_duration(started.elapsed().as_millis() as u64));
                        if !pending.is_empty() {
                            transition = Some(Change::Finished);
                            continue 'planning;
                        }
                        break 'planning;
                    }
                    ChainEnd::Planner => {
                        if !chain_log.is_empty() {
                            last_action_report = format!(
                                "These parts of the request were already carried out while the user was speaking:\n{}\nDo not repeat them. Continue with the rest of the request.",
                                chain_log.join("\n"));
                            tokio::select! {
                                biased;
                                _ = self.hub.cancelled() => continue 'planning,
                                snap = self.executor.uia.snapshot_foreground(90) => last_snap = snap.ok(),
                            }
                            exec_gate.note_dom_refreshed();
                        }
                    }
                }
            }
            // Wait locally for a missing object instead of sending an incomplete drawing
            // prompt and burning model turns inspecting an unchanged window.
            // Planning ahead copes with half a sentence, and what is clear from it should not wait.
            let copes = !input.is_final && cfg.think_ahead && stream_early && pinned_hwnd.is_none() && !continuous_mode
                && !cfg.controller_observation_mode && ProviderEngine::can_think_ahead(&cfg.provider);
            while !copes && matches!(input.source, SteerSource::VoiceFinal | SteerSource::VoicePartial)
                && (agenda::unfinished_request(&input.text)
                    || (!input.is_final && last_snap.as_ref().is_some_and(|s|
                        crate::local::competing_menu_scopes(&input.text, s)))) {
                self.live_status.write().activity = Activity::Watching;
                tokio::select! {
                    biased;
                    _ = self.hub.cancelled() => continue 'planning,
                    Some(ev) = next_user_intent(steer_rx, &input) => {
                        if let Some(change) = agenda::route(&input, &ev) {
                            transition = Some(change);
                            continue 'planning;
                        }
                        self.apply_steer_event(&run_id, step, &ev, &mut input, &mut committed_prefix, &mut steer_notes);
                    }
                    _ = tokio::time::sleep(std::time::Duration::from_millis(3000)) => {
                        if !input.is_final && last_snap.as_ref().is_some_and(|s|
                            crate::local::competing_menu_scopes(&input.text, s)) {
                            final_summary = "Which of the matching controls should I open?".into();
                            break 'planning;
                        }
                        break;
                    },
                }
            }
            let dom_len = dom_steers.len();
            for ev in dom_steers.into_iter().skip(dom_len.saturating_sub(2)) {
                self.apply_steer_event(&run_id, step, &ev, &mut input, &mut committed_prefix, &mut steer_notes);
            }

            if last_action_report.is_empty() && pinned_hwnd.is_none() {
                // DIVE3 §3.3: Zero-LLM `"Show numbers"` / `"Hide numbers"` / `"Click number 7"`
                // voice fast-path (<20 ms). Malformed/out-of-range numbers cancel cleanly.
                if input.is_final {
                    if let Some(num_cmd) = crate::numbers::parse_number_command(
                        &input.text,
                        self.executor.numbers.is_active(),
                    ) {
                        match num_cmd {
                            crate::numbers::NumberVoiceCommand::Invalid => {
                                let _ = self
                                    .executor
                                    .execute_observed(
                                        "hide_numbers",
                                        &serde_json::json!({}),
                                        last_snap.as_ref(),
                                        &cfg,
                                        false,
                                        Some(self.hub.clone()),
                                    )
                                    .await;
                                final_success = false;
                                final_summary =
                                    "Cancelled number selection (number out of range 1..48)."
                                        .into();
                                self.traces.push_event(
                                    &run_id,
                                    TraceEvent::new(
                                        step,
                                        TraceEventKind::LocalDecision,
                                        "Cancelled invalid number command",
                                        &final_summary,
                                    ),
                                );
                                break;
                            }
                            other => {
                                let (tool, args) = match other {
                                    crate::numbers::NumberVoiceCommand::Show => {
                                        ("show_numbers", serde_json::json!({}))
                                    }
                                    crate::numbers::NumberVoiceCommand::Hide => {
                                        ("hide_numbers", serde_json::json!({}))
                                    }
                                    crate::numbers::NumberVoiceCommand::Click(n) => {
                                        ("click_number", serde_json::json!({"number": n}))
                                    }
                                    crate::numbers::NumberVoiceCommand::Invalid => unreachable!(),
                                };
                                local_actions_count += 1;
                                self.live_status.write().begin_tool(tool, &args);
                                match self
                                    .executor
                                    .execute_observed(
                                        tool,
                                        &args,
                                        last_snap.as_ref(),
                                        &cfg,
                                        tool == "click_number",
                                        Some(self.hub.clone()),
                                    )
                                    .await
                                {
                                    Ok(exec) => {
                                        exec_total_ms += exec.duration_ms;
                                        if let Some(s) = exec.new_snapshot {
                                            self.record_snapshot_visit(&s);
                                        }
                                        final_success = true;
                                        final_quiet = true;
                                        final_summary = exec.summary.clone();
                                        self.traces.push_event(
                                            &run_id,
                                            TraceEvent::new(
                                                step,
                                                TraceEventKind::LocalDecision,
                                                format!("Local number · {tool}"),
                                                &exec.output,
                                            )
                                            .with_duration(exec.duration_ms),
                                        );
                                    }
                                    Err(err) => {
                                        final_success = false;
                                        final_summary = err.to_string();
                                        self.traces.push_event(
                                            &run_id,
                                            TraceEvent::new(
                                                step,
                                                TraceEventKind::Error,
                                                format!("Local number failed · {tool}"),
                                                &final_summary,
                                            ),
                                        );
                                    }
                                }
                                break;
                            }
                        }
                    }
                }

                // GS1-inspired deterministic controller: handles status queries ("What's left?"),
                // contextual verified-panel "more down", unique open-menu links ("my profile"),
                // filler prep, missing-composer targeted UIA escalation, consequential auth checks,
                // and fast local actions before touching the cloud planner!
                let live_hwnd = last_snap.as_ref().map_or(0, |s| s.window.hwnd);
                let live_doc_url = last_snap.as_ref().and_then(|s| {
                    s.nodes
                        .iter()
                        .find(|n| n.role == "doc")
                        .and_then(|n| n.value.as_deref())
                });
                let active_scroll = task_record.active_scroll_target(
                    live_hwnd,
                    live_doc_url,
                    panel_clock_ms(),
                    30_000,
                );
                let ctrl_decision = controller::decide_with_context(
                    &input,
                    last_snap.as_ref(),
                    Some(&self.executor.apps),
                    active_scroll,
                );
                match &ctrl_decision {
                    ControllerDecision::Stop => {
                        self.hub.request_cancel();
                        let _ = emergency_release_all_inputs();
                        final_summary = "Cancelled by user.".into();
                        break;
                    }
                    ControllerDecision::AnswerStatus => {
                        final_success = true;
                        final_summary = task_record.status_report();
                        self.traces.push_event(
                            &run_id,
                            TraceEvent::new(step, TraceEventKind::LocalDecision, "Status report", &final_summary),
                        );
                        break;
                    }
                    ControllerDecision::Hold { reason } => {
                        task_record.hold_outgoing_draft();
                        self.hub.set_paused(true);
                        self.traces.push_event(
                            &run_id,
                            TraceEvent::new(step, TraceEventKind::LocalDecision, "Holding pending actions", reason),
                        );
                        final_success = true;
                        final_summary = format!("Paused and held pending actions. {}", task_record.status_report());
                        break;
                    }
                    ControllerDecision::RequireAuthorization { verb, reason, .. } => {
                        let live_hwnd = last_snap.as_ref().map_or(0, |s| s.window.hwnd);
                        let live_entity = last_snap.as_ref().map(|s| s.window.title.as_str());
                        let auth = task_record.authorize_standalone_send(live_hwnd, live_entity);
                        self.traces.push_event(
                            &run_id,
                            TraceEvent::new(
                                step,
                                TraceEventKind::LocalDecision,
                                format!("Consequential gate: {verb}"),
                                format!("{reason} Verdict: {auth:?}"),
                            ),
                        );
                        if let SendAuthVerdict::TargetInvalidated { expected, actual } = auth {
                            final_success = false;
                            final_summary = format!(
                                "Stopped before sending: active conversation changed from '{}' to '{}'. Confirm the right chat first.",
                                expected, actual
                            );
                            verification_state = VerificationState::Blocked;
                            break;
                        }
                    }
                    ControllerDecision::GatherEvidence {
                        need: EvidenceNeed::TargetedUia { roles, name_hint, reason },
                        ..
                    } => {
                        self.traces.push_event(
                            &run_id,
                            TraceEvent::new(step, TraceEventKind::LocalDecision, "Targeted UIA escalation", reason),
                        );
                        let hwnd = last_snap.as_ref().map_or(0, |s| s.window.hwnd);
                        targeted_uia_count += 1;
                        if let Ok(extra_nodes) = self
                            .executor
                            .uia
                            .query_controls(hwnd, roles.clone(), name_hint.clone(), 16)
                            .await
                        {
                            if let Some(ref mut snap) = last_snap {
                                for n in extra_nodes {
                                    if !snap.nodes.iter().any(|e| e.rect == n.rect && e.role == n.role) {
                                        snap.nodes.push(n);
                                    }
                                }
                                exec_gate.note_dom_refreshed();
                            }
                        }
                    }
                    _ => {}
                }

                #[cfg(target_os = "linux")]
                let live_board = crate::linux_gameplay::blocks_requested(&input)
                    && last_snap.as_ref().is_some_and(|s| crate::linux_gameplay::eligible(s, &cfg));
                #[cfg(not(target_os = "linux"))]
                let live_board = false;
                let prefix = pending_launch.filter(|(first, _)| input.extends(first)
                    && !agenda::revises_plan(first, &input));
                let has_more = prefix.is_some();
                let direct = prefix
                    .map(|(_, action)| action)
                    .or_else(|| {
                        if !cfg.controller_observation_mode {
                            match &ctrl_decision {
                                ControllerDecision::ExecuteLocal {
                                    tool,
                                    args,
                                    has_trailing_clause,
                                    ..
                                } => Some(crate::local::LocalLaunch {
                                    tool,
                                    args: args.clone(),
                                    has_trailing_clause: *has_trailing_clause,
                                }),
                                _ => None,
                            }
                        } else {
                            None
                        }
                    })
                    .or_else(|| crate::local::early_launch(&input, Some(&self.executor.apps)))
                    .or_else(|| {
                        crate::local::point_out(&input.text, last_snap.as_ref()?)
                    })
                    .or_else(|| {
                        crate::local::playback(&input.text, last_snap.as_ref()?).map(|(tool, args)| {
                            crate::local::LocalLaunch {
                                tool,
                                args,
                                has_trailing_clause: false,
                            }
                        })
                    })
                    .or_else(|| {
                        input
                            .is_final
                            .then(|| crate::local::click_visible_button(&input.text, last_snap.as_ref()?))
                            .flatten()
                    });
                // Only classify an unresolved, complete request. Cache the hint over
                // the one cold-readiness retry, never over a change of intent.
                #[cfg(target_os = "linux")]
                let (direct, jev_route) = if direct.is_none() && cfg.jev_navigation
                    && round == 1 && !first_dispatch_recorded && !cfg.controller_observation_mode
                    && matches!(ctrl_decision, ControllerDecision::ConsultPlanner { .. })
                    && pending.is_empty() && steer_notes.is_empty() && recovery_note.is_empty()
                {
                    if !tried_jev && steer_rx.is_empty() {
                        tried_jev = true;
                        let began = Instant::now();
                        jev_hint = crate::jev_navigation::classify(&input, &cfg, last_snap.as_ref(), &self.hub).await;
                        if let Some(hint) = &jev_hint {
                            self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::LocalDecision,
                                "Jev navigation", hint.launch.tool).with_duration(began.elapsed().as_millis() as u64));
                        }
                        if self.hub.is_cancelled() || !steer_rx.is_empty() {
                            round = round.saturating_sub(1);
                            continue 'planning;
                        }
                    }
                    match jev_hint.as_ref().filter(|h| h.applies(&input, &self.hub)) {
                        Some(h) if self.executor.approval_label(h.launch.tool, &h.launch.args, last_snap.as_ref()).is_none()
                            => (Some(h.launch.clone()), true),
                        _ => (None, false),
                    }
                } else { (direct, false) };
                #[cfg(not(target_os = "linux"))]
                let jev_route = false;
                // An action found without a model does not wait for one. The model gets ready meanwhile.
                if !model_ready && direct.as_ref().is_some_and(|d| d.has_trailing_clause) {
                    self.warm_planner(&cfg);
                }
                if !model_ready
                    && (live_board || jev_route
                        || crate::bot::requested(&input.text)
                        || crate::tictactoe::requested(&input.text))
                {
                    // Scoped ReadinessCache with single-flight coalescing (DIVE2.md §1):
                    // Reuses verified session readiness in 0ms; when unknown, holds desktop actions
                    // until the live probe succeeds and diagnoses network vs provider accurately!
                    let check = Instant::now();
                    let cli_cold = !providers.is_cli_warm(&cfg.provider).await;
                    let cli_boot_label = cli_cold
                        .then(|| ProviderEngine::cli_startup_label(&cfg.provider))
                        .flatten();
                    {
                        let mut st = self.live_status.write();
                        if let Some(lbl) = cli_boot_label {
                            st.activity = Activity::StartingCli;
                            st.status_text = lbl.to_string();
                            st.thinking_text = format!("First-time CLI startup · {lbl}");
                        } else {
                            st.thinking_text = format!("Checking {model_label}…");
                        }
                    }
                    let result = tokio::select! {
                        biased;
                        _ = self.hub.cancelled() => {
                            let cancel_t0 = Instant::now();
                            let _ = emergency_release_all_inputs();
                            exec_gate.on_cancel();
                            let bg_p = providers.clone();
                            let bg_k = cfg.provider.clone();
                            tokio::spawn(async move {
                                bg_p.cancel_inflight(&bg_k).await;
                            });
                            let ack_ms = cancel_t0.elapsed().as_millis() as u64;
                            self.traces.update_metrics(&run_id, |m| m.cancel_ack_ms = Some(ack_ms));
                            final_summary = "Cancelled by user.".into();
                            break;
                        }
                        res = providers.ensure_ready(
                            &cfg.provider,
                            cfg.api(),
                            &cfg.model,
                            cfg.reasoning_effort,
                            cfg.codex_fast_enabled(),
                            readiness_ttl,
                            ready_reply,
                        ) => res,
                    };
                    match result {
                        Ok((ms, cached)) => {
                            let check_ms = if cached { ms } else { check.elapsed().as_millis() as u64 };
                            self.traces.update_metrics(&run_id, |m| {
                                m.readiness_ms.get_or_insert(check_ms);
                                m.readiness_cached.get_or_insert(cached);
                            });
                            self.traces.update_attempt(&run_id, attempt_id, |s| {
                                s.readiness_cached.get_or_insert(cached);
                                AttemptSpan::record_earliest(&mut s.readiness_ms, check_ms);
                            });
                            self.traces.push_event(
                                &run_id,
                                TraceEvent::new(
                                    step,
                                    TraceEventKind::ReadinessCheck,
                                    if cached {
                                        "Model ready (cached)"
                                    } else if cli_boot_label.is_some() {
                                        "CLI cold start & model ready"
                                    } else {
                                        "Model ready"
                                    },
                                    if let Some(lbl) = cli_boot_label {
                                        format!("{model_label} ({lbl} finished in {check_ms}ms)")
                                    } else {
                                        model_label.clone()
                                    },
                                )
                                .with_duration(check_ms),
                            );
                            // Only a live readiness probe overwrote the active provider session;
                            // a cached hit must keep reusing the existing session!
                            if !cached {
                                needs_session = true;
                            }
                            model_ready = true;
                            self.live_status.write().thinking_text.clear();
                            if direct.is_some() && needs_session && !jev_route {
                                // Overlap SYSTEM_PROMPT thread/session warm-up with local app/URL launch
                                // only when a fresh session is actually needed, using the exact turn prompt!
                                let warm_p = providers.clone();
                                let warm_kind = cfg.provider.clone();
                                let warm_model = cfg.model.clone();
                                let warm_effort = cfg.reasoning_effort;
                                let warm_prompt = build_turn_system_prompt(&cfg, &warm_model, warm_effort);
                                tokio::spawn(async move {
                                    let _ = warm_p
                                        .warm_up_session(
                                            warm_kind,
                                            &warm_model,
                                            warm_effort,
                                            &warm_prompt,
                                        )
                                        .await;
                                });
                            }
                            if !cached && (last_snap.is_some() || !steer_rx.is_empty()) {
                                if last_snap.is_some() {
                                    last_snap = self.executor.uia.snapshot_foreground(90).await.ok();
                                    exec_gate.note_dom_refreshed();
                                }
                                round = round.saturating_sub(1);
                                continue;
                            }
                        }
                        Err(raw_err) => {
                            let net = if cfg.network_health_monitoring {
                                providers.network_monitor().probe(true).await
                            } else {
                                providers.network_monitor().snapshot()
                            };
                            let (diag, msg) = diagnose_provider_error(
                                &raw_err,
                                &model_label,
                                cfg.provider.display_name(),
                                &net,
                            );
                            {
                                let mut st = self.live_status.write();
                                st.network_badge = net.notch_badge();
                                st.network_prompt = net.user_prompt();
                            }
                            // Only restart an untouched first turn. Re-enter planning to drain
                            // new speech and rebuild the request, never replay a committed tool.
                            if cfg.network_health_monitoring && retry_initial_turn(
                                &diag, offline_attempts, round, local_actions_count + streamed_actions_count,
                            ) {
                                offline_attempts += 1;
                                providers.invalidate_readiness(&cfg.provider);
                                model_ready = false;
                                self.retry_offline(offline_attempts, &run_id, step).await;
                                if pinned_hwnd.is_none() { last_snap = None; }
                                round -= 1;
                                continue 'planning;
                            }
                            final_summary = msg;
                            self.traces.push_event(
                                &run_id,
                                TraceEvent::new(
                                    step,
                                    TraceEventKind::Error,
                                    "Model unavailable",
                                    &final_summary,
                                )
                                .with_duration(check.elapsed().as_millis() as u64),
                            );
                            break;
                        }
                    }
                }
                if let Some(launch) = direct {
                    let tool = launch.tool;
                    let mut args = launch.args;
                    if tool == "type_text" {
                        if let Some(snap) = &last_snap {
                            if let Err(reason) = controller::bind_reply_draft(&input.text, snap, &mut args) {
                                final_summary = reason.into();
                                verification_state = VerificationState::Blocked;
                                break 'planning;
                            }
                        }
                    }
                    let has_trailing = has_more || launch.has_trailing_clause;
                    let verify_navigation = tool == "click" && args["name"] == "Go to video insights";
                    // Resolve the wheel surface before committing a dispatch. On an interrupted
                    // menu task a 110ms miss used to discard the popup and scroll the page.
                    if tool == "scroll" && last_snap.is_none() {
                        full_uia_count += 1;
                        last_snap = tokio::select! {
                            biased;
                            _ = self.hub.cancelled() => continue 'planning,
                            res = tokio::time::timeout(Duration::from_millis(800),
                                self.executor.uia.snapshot_foreground(90)) => res.ok().and_then(Result::ok),
                        };
                        if last_snap.is_some() { exec_gate.note_dom_refreshed(); }
                        if !steer_rx.is_empty() && last_snap.is_some() {
                            round = round.saturating_sub(1);
                            continue 'planning;
                        }
                        if last_snap.is_none() {
                            final_summary = "Could not locate the active scroll surface. No wheel input sent.".into();
                            verification_state = VerificationState::Blocked;
                            break;
                        }
                    }
                    #[cfg(target_os = "linux")]
                    let (bound, current) = if jev_route {
                        let hint = jev_hint.take().expect("only accepted hints are dispatched");
                        let current = if let Some(bound) = &hint.window {
                            let live = tokio::select! {
                                biased;
                                _ = self.hub.cancelled() => continue 'planning,
                                res = tokio::time::timeout(Duration::from_millis(150),
                                    self.executor.uia.foreground_window_info()) => res.ok().and_then(Result::ok),
                            };
                            let live = live.filter(|w| w.is_foreground && w.hwnd == bound.hwnd
                                && w.process_name == bound.process_name && w.title == bound.title
                                && !cfg.is_app_excluded(&w.process_name, &w.title));
                            let Some(w) = live else {
                                final_summary = "The active window changed before navigation.".into();
                                verification_state = VerificationState::Blocked;
                                break 'planning;
                            };
                            Some(WindowBinding { hwnd: w.hwnd, process_name: w.process_name, title: w.title })
                        } else { None };
                        if !hint.applies(&input, &self.hub) || !steer_rx.is_empty() {
                            round = round.saturating_sub(1);
                            continue 'planning;
                        }
                        (hint.window, current)
                    } else { (None, None) };
                    #[cfg(not(target_os = "linux"))]
                    let (bound, current): (Option<WindowBinding>, Option<WindowBinding>) = (None, None);
                    let local_intent_gen = self.hub.intent_generation();
                    let local_rev = exec_gate.next_plan_revision();
                    let local_key = ActionKey {
                        run_id: run_id.clone(),
                        plan_revision: local_rev,
                        seq: 1,
                    };
                    if exec_gate.check_intent_generation(local_intent_gen, self.hub.intent_generation())
                        != GateVerdict::Allow
                    {
                        continue;
                    }
                    let verdict = exec_gate.check_and_commit(&DispatchCheck {
                        key: local_key,
                        action_cancel_generation: cancel_epoch,
                        current_cancel_generation: self.hub.cancel_epoch(),
                        action_dom_generation: exec_gate.dom_generation(),
                        provider_ready: model_ready || !jev_route,
                        tool,
                        args: &args,
                        bound_window: bound.as_ref(),
                        current_window: current.as_ref(),
                        consequential_authorized: false,
                    });
                    if verdict != GateVerdict::Allow {
                        continue;
                    }
                    if !first_dispatch_recorded {
                        first_dispatch_recorded = true;
                        if !input.is_final {
                            started_before_speech_end = true;
                        }
                        let d_ms = started.elapsed().as_millis() as u64;
                        self.traces.update_metrics(&run_id, |m| {
                            m.first_dispatch_ms.get_or_insert(d_ms);
                            m.started_before_speech_end |= started_before_speech_end;
                        });
                        self.traces.update_attempt(&run_id, attempt_id, |s| {
                            AttemptSpan::record_earliest(&mut s.gate_decision_ms, d_ms);
                            AttemptSpan::record_earliest(&mut s.native_input_ms, d_ms);
                        });
                    }
                    local_actions_count += 1;
                    {
                        let mut st = self.live_status.write();
                        st.begin_tool(tool, &args);
                        st.tool_history.push(format!("local · {}", tool));
                        if st.tool_history.len() > 10 {
                            st.tool_history.remove(0);
                        }
                    }
                    self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::ToolCall,
                        format!("Local · {tool}"), "").with_tool(tool, args.clone()));
                    // Standalone local mini-actions (scroll, pause/play, hotkey, direct click with no
                    // trailing clause) don't need a 400-700ms post-action CV+UIA capture — finish in ~15-35ms!
                    // Race against live Stop or mid-action hard interruption (Discard/Replace/Interrupt)
                    // so interrupting even a 1.2s browser/app launch responds in <5ms!
                    #[cfg(target_os = "linux")]
                    let started_on_partial = !input.is_final;
                    #[cfg(target_os = "linux")]
                    let early_navigation = !copes && started_on_partial
                        && input.source == SteerSource::VoicePartial
                        && input.signal == opendive_core::SteerSignal::DirectLocal
                        && ((tool == "window_control" && args["action"] == "workspace")
                            || (tool == "open_url" && controller::early_navigation_request(&input.text)));
                    let mut local_steered_in_flight = false;
                    let local_started = Instant::now();
                    let local_res = {
                        let local_exec_fut = self.executor.execute_observed(
                            tool,
                            &args,
                            last_snap.as_ref(),
                            &cfg,
                            has_trailing || tool == "scroll" || verify_navigation || tool == "toggle",
                            Some(self.hub.clone()),
                        );
                        tokio::pin!(local_exec_fut);
                        loop {
                            tokio::select! {
                                biased;
                                _ = self.hub.cancelled() => {
                                    let cancel_t0 = Instant::now();
                                    let _ = emergency_release_all_inputs();
                                    exec_gate.on_cancel();
                                    let ack_ms = cancel_t0.elapsed().as_millis() as u64;
                                    self.traces.update_metrics(&run_id, |m| m.cancel_ack_ms = Some(ack_ms));
                                    final_summary = "Cancelled by user.".into();
                                    break None;
                                }
                                Some(ev) = next_user_intent(steer_rx, &input) => {
                                    #[cfg(target_os = "linux")]
                                    if consume_unchanged_end(&mut input, &ev) {
                                        continue;
                                    }
                                    if let Some(change) = agenda::route(&input, &ev) {
                                        let _ = emergency_release_all_inputs();
                                        transition = Some(change);
                                        continue 'planning;
                                    }
                                    if is_explicit_correction(&ev.text) {
                                        let _ = emergency_release_all_inputs();
                                        self.apply_steer_event(&run_id, step, &ev, &mut input, &mut committed_prefix, &mut steer_notes);
                                        task_record.ingest_utterance(&input);
                                        recovery_note = format!(
                                            "User redirected mid-action to: \"{}\". Act immediately on this updated goal.",
                                            input.text
                                        );
                                        continue 'planning;
                                    }
                                    self.apply_steer_event(&run_id, step, &ev, &mut input, &mut committed_prefix, &mut steer_notes);
                                    task_record.ingest_utterance(&input);
                                    local_steered_in_flight = true;
                                }
                                res = &mut local_exec_fut => break Some(res),
                            }
                        }
                    };
                    let Some(local_res) = local_res else {
                        break;
                    };
                    match local_res {
                        Ok(mut action) => {
                            #[cfg(target_os = "linux")]
                            crate::linux_gameplay::track_origin(&mut cookie_opened, tool, &args, action.opened_fallback);
                            track_scroll(&mut task_record, &mut action, last_snap.as_ref(), &args, exec_gate.dom_generation());
                            if !self
                                .settle_delayed_toggle(
                                    &mut action,
                                    last_snap.as_ref(),
                                    &args,
                                    local_started,
                                    &mut full_uia_count,
                                )
                                .await
                            {
                                continue 'planning;
                            }
                            observation.note(&action, &args);
                            exec_total_ms += action.duration_ms;
                            observation_wait_ms += action.observation_ms;
                            full_uia_count += action.uia_full_snapshots;
                            if action.cv_checked {
                                local_cv_checks += 1;
                            }
                            if action.observed_effect && !first_effect_recorded {
                                first_effect_recorded = true;
                                let eff_ms = started.elapsed().as_millis() as u64;
                                self.traces.update_metrics(&run_id, |m| { m.first_effect_ms.get_or_insert(eff_ms); });
                                self.traces.update_attempt(&run_id, attempt_id, |s| {
                                    AttemptSpan::record_earliest(&mut s.first_effect_ms, eff_ms);
                                });
                            }
                            task_record.record_effect(step, tool, &action.summary, VerificationState::Executed);
                            {
                                let mut st = self.live_status.write();
                                st.tool_text = format!("{} ({}ms)", action.summary, action.duration_ms);
                                if let Some(last) = st.tool_history.last_mut() {
                                    *last = format!("{} ({}ms)", action.summary, action.duration_ms);
                                }
                            }
                            self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::ToolResult,
                                &action.summary, &action.output).with_duration(action.duration_ms));
                            recent_actions.push(format!("{}: {}", action.summary, action.output.chars().take(120).collect::<String>()));
                            total_actions_count += 1;
                            task_actions_taken += 1;
                            scouted.push(opendive_providers::PlannedStep { tool: tool.into(), args: args.clone() });
                            if recent_actions.len() > 10 { recent_actions.remove(0); }
                            let retry_panel = tool == "scroll" && !action.observed_effect
                                && should_retarget_scroll(last_snap.as_ref(), action.new_snapshot.as_ref(),
                                    action.scroll_point, action.scroll_panel_rect);
                            last_action_report = action.output;
                            if let Some(ref s) = action.new_snapshot {
                                self.record_snapshot_visit(s);
                                exec_gate.note_dom_refreshed();
                            }
                            last_snap = action.new_snapshot;
                            if self.hub.is_cancelled() || action.aborted_by_user {
                                let _ = emergency_release_all_inputs();
                                final_summary = "Cancelled by user.".into();
                                break;
                            }
                            if tool == "toggle" && args["expect_checked"].is_boolean() && !action.observed_effect {
                                verification_state = VerificationState::Uncertain;
                                final_summary = "Could not confirm the requested toggle state. No second click was sent.".into();
                                break;
                            }
                            let verified_scroll = tool == "scroll" && action.observed_effect;
                            let occurrence = (input.session, input.utterance);
                            if retry_panel && !local_steered_in_flight && crate::local::is_scroll_command(&input.text)
                                && retargeted_scroll != Some(occurrence) && !args["require_panel"].as_bool().unwrap_or(false)
                            {
                                // Start a normal gated attempt against the new tree. Drain corrections
                                // before committing it and never replay the old coordinates.
                                retargeted_scroll = Some(occurrence);
                                self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::LocalDecision,
                                    "Retarget scroll", "The active popup excludes the original point. Trying its live rows once."));
                                last_action_report.clear();
                                continue 'planning;
                            }
                            if verify_navigation && !last_snap.as_ref()
                                .is_some_and(|s| crate::local::navigation_reached(&input.text, s)) {
                                // The invocation can return before the browser updates its document.
                                // Re-read once without replaying the stale button.
                                full_uia_count += 1;
                                last_snap = tokio::select! {
                                    _ = self.hub.cancelled() => continue 'planning,
                                    snap = self.executor.uia.snapshot_foreground(90) => snap.ok(),
                                };
                                exec_gate.note_dom_refreshed();
                                if !last_snap.as_ref().is_some_and(|s| crate::local::navigation_reached(&input.text,s)) {
                                    recovery_note = "Video link invoked. Verify the new document before any further click.".into();
                                    continue 'planning;
                                }
                            }
                            // Motion has already happened. Wait for the rest of this utterance
                            // locally rather than asking the planner to perform it again.
                            let wait_for_end = verified_scroll;
                            let timeout = Duration::from_millis(1600);
                            #[cfg(target_os = "linux")]
                            let (wait_for_end, timeout) = if early_navigation {
                                // Capture caps an utterance at 900 × 32 ms. Do not start
                                // a planner turn for an already executed first clause.
                                (true, Duration::from_secs(30))
                            } else { (wait_for_end, timeout) };
                            if wait_for_end && !input.is_final && !local_steered_in_flight {
                                match await_pending_speech_or_cancel(steer_rx, &input, &self.hub, timeout).await {
                                    PendingSpeechWake::Cancelled => continue 'planning,
                                    PendingSpeechWake::Event(ev) => {
                                        if let Some(change) = agenda::route(&input, &ev) {
                                            transition = Some(change);
                                            continue 'planning;
                                        }
                                        self.apply_steer_event(&run_id, step, &ev, &mut input, &mut committed_prefix, &mut steer_notes);
                                        task_record.ingest_utterance(&input);
                                    }
                                    #[cfg(target_os = "linux")]
                                    PendingSpeechWake::LostStream if early_navigation => {
                                        final_quiet = true;
                                        final_summary = std::mem::take(&mut last_action_report);
                                        break 'planning;
                                    }
                                    PendingSpeechWake::LostStream => {}
                                }
                            }
                            #[cfg(not(target_os = "linux"))]
                            let mut redirected = if verified_scroll {
                                !crate::local::is_scroll_command(&input.text)
                            } else { has_trailing || local_steered_in_flight || tool == "scroll" };
                            #[cfg(target_os = "linux")]
                            let mut redirected = false;
                            while let Ok(ev) = steer_rx.try_recv() {
                                if ev.is_user_intent() {
                                    #[cfg(target_os = "linux")]
                                    if consume_unchanged_end(&mut input, &ev) {
                                        continue;
                                    }
                                    if let Some(change) = agenda::route(&input, &ev) {
                                        transition = Some(change);
                                        continue 'planning;
                                    }
                                    self.apply_steer_event(&run_id, step, &ev, &mut input, &mut committed_prefix, &mut steer_notes);
                                    task_record.ingest_utterance(&input);
                                    redirected = true;
                                }
                            }
                            #[cfg(target_os = "linux")]
                            {
                                // Partial launches conservatively assume more speech will follow.
                                // Only retire that assumption if the finalized command is exactly
                                // the single action we already performed.
                                let confirmed_launch = started_on_partial && input.is_final && !has_more
                                    && !local_steered_in_flight && !redirected
                                    && crate::local::early_launch(&input, Some(&self.executor.apps))
                                        .is_some_and(|a| !a.has_trailing_clause && a.tool == tool && a.args == args);
                                redirected |= if verified_scroll {
                                    !jev_route && !crate::local::is_scroll_command(&input.text)
                                } else {
                                    (has_trailing && !confirmed_launch) || local_steered_in_flight || tool == "scroll"
                                };
                            }
                            if redirected {
                                #[cfg(target_os = "linux")]
                                if early_navigation && tool == "open_url" {
                                    // A cumulative final still names the opening action. Keep
                                    // the completed dispatch recorded even for an empty result.
                                    last_action_report.push_str("\nThe initial site was opened during speech. Continue with the remaining request without reopening that page.");
                                }
                                if last_snap.is_none() {
                                    last_snap = self.executor.uia.snapshot_foreground(90).await.ok();
                                    if last_snap.is_some() { exec_gate.note_dom_refreshed(); }
                                }
                                continue;
                            }
                            final_success = true;
                            verification_state = if action.observed_effect { VerificationState::Verified }
                                else { VerificationState::Executed };
                            // Opening, switching and highlighting are visible.
                            final_quiet = true;
                            final_summary = std::mem::take(&mut last_action_report);
                            if !pending.is_empty() {
                                transition = Some(Change::Finished);
                                continue;
                            }
                            self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::RunCompleted,
                                "Done", &final_summary).with_duration(started.elapsed().as_millis() as u64));
                            break;
                        }
                        Err(e) => {
                            self.live_status.write().action_flash = None;
                            self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::Error,
                                "Local action failed", e.to_string()).with_duration(local_started.elapsed().as_millis() as u64));
                            last_snap = self.executor.uia.snapshot_foreground(90).await.ok();
                            if last_snap.is_some() { exec_gate.note_dom_refreshed(); }
                        }
                    }
                }
            }

            if last_snap.is_none() && pinned_hwnd.is_none() {
                last_snap = self.executor.uia.snapshot_foreground(90).await.ok();
            }

            #[cfg(target_os = "linux")]
            if pinned_hwnd.is_none() && model_ready && crate::linux_gameplay::blocks_requested(&input)
                && let Some(snap) = last_snap.as_ref()
                && crate::linux_gameplay::eligible(snap, &cfg)
            {
                let moves = tokio::select! {
                    biased;
                    _ = self.hub.cancelled() => {
                        exec_gate.on_cancel();
                        final_summary = "Cancelled by user.".into();
                        break 'planning;
                    }
                    Some(ev) = crate::linux_gameplay::next_instruction(steer_rx) => {
                        transition = agenda::route(&input, &ev);
                        if transition.is_none() {
                            self.apply_steer_event(&run_id, step, &ev, &mut input, &mut committed_prefix, &mut steer_notes);
                        }
                        last_snap = None;
                        pending_images.clear();
                        continue 'planning;
                    }
                    outcome = crate::linux_gameplay::play(&self.executor, &self.hub, &cfg, snap, model_ready,
                        &mut exec_gate, &run_id, || {
                            self.set_status_text("Playing · Stop to interrupt");
                            self.traces.update_metrics(&run_id, |m| {
                                m.first_dispatch_ms.get_or_insert(started.elapsed().as_millis() as u64);
                            });
                        }) => outcome,
                };
                match moves {
                    Ok(0) => {} // Menus and unfamiliar boards still need the planner.
                    Ok(n) => {
                        local_actions_count += n;
                        last_action_report = format!("Played {n} keys locally. The board stopped responding or changed. Check the current screen before acting. Do not restart a finished game.");
                        self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::ToolResult,
                            "Local game controls", &last_action_report));
                        pending_images.clear();
                        last_snap = self.executor.uia.snapshot_foreground(90).await.ok();
                        if last_snap.is_some() { exec_gate.note_dom_refreshed(); }
                    }
                    Err(e) => {
                        final_summary = format!("Stopped game controls. {e}");
                        break 'planning;
                    }
                }
            }

            // Near-instant local Google Tic-Tac-Toe player (0 LLM calls per move, ~2s full game!)
            if input.is_final
                && pinned_hwnd.is_none()
                && !cfg.pointer_independent_mode
                && crate::tictactoe::requested(&input.text)
                && last_snap
                    .as_ref()
                    .is_some_and(crate::tictactoe::is_tictactoe_window)
            {
                let target_hwnd = last_snap.as_ref().map(|s| s.window.hwnd).unwrap_or(0);
                let cursor_ref = self
                    .executor
                    .cursor
                    .as_ref()
                    .filter(|_| cfg.animate_cursor);
                let traces_ref = &self.traces;
                let run_id_ref = &run_id;
                let live_ref = &self.live_status;
                if let Some(res) = crate::tictactoe::play_fast_google_game(
                    target_hwnd,
                    &self.hub,
                    cursor_ref,
                    |ply, cell_name, (cx, cy)| {
                        let args = serde_json::json!({"square": cell_name, "x": cx, "y": cy, "ply": ply});
                        live_ref.write().begin_tool("tictactoe_move", &args);
                        traces_ref.push_event(
                            run_id_ref,
                            TraceEvent::new(
                                step,
                                TraceEventKind::ToolCall,
                                format!("Local · Tic-Tac-Toe {cell_name}"),
                                "",
                            )
                            .with_tool("click", args),
                        );
                    },
                )
                .await
                {
                    exec_total_ms += res.elapsed_ms;
                    local_actions_count += res.moves_played.len();
                    final_success = res.won;
                    final_quiet = false;
                    final_summary = res.summary;
                    self.traces.push_event(
                        &run_id,
                        TraceEvent::new(
                            step,
                            TraceEventKind::RunCompleted,
                            if final_success { "Done" } else { "Stopped" },
                            &final_summary,
                        )
                        .with_duration(res.elapsed_ms),
                    );
                    if final_success && !pending.is_empty() {
                        transition = Some(Change::Finished);
                        continue;
                    }
                    break;
                }
            }

            // Route verified computer games before screenshot capture or provider startup.
            if input.is_final && pinned_hwnd.is_none() && !cfg.pointer_independent_mode && crate::bot::requested(&input.text) {
                if bot_game.is_none() {
                    // The normal 90-node budget reserves 40 slots for inputs and controls,
                    // which can silently drop the newest moves even when Resign is visible.
                    if last_snap.as_ref().is_some_and(is_chess_snap) {
                        last_snap = self.executor.uia.snapshot_foreground(240).await.ok();
                    }
                    if let Some(snap) = &last_snap {
                        bot_game = crate::bot::Game::start(snap, &self.executor.uia).await;
                    }
                }
                if let Some(game) = bot_game.as_mut() {
                    if let Some(ref flag) = self.dom_watch_flag {
                        flag.store(false, std::sync::atomic::Ordering::SeqCst);
                    }
                    let begin = Instant::now();
                    let mv = game.next();
                    let label = mv.map(|m| game.label(m)).unwrap_or_else(|| "Awaiting opponent".into());
                    let args = serde_json::json!({"move":label, "ply":game.moves.len(), "search_ms":begin.elapsed().as_millis()});
                    self.live_status.write().begin_tool("computer_chess", &args);
                    self.set_status_text(format!("Computer chess · {label}"));
                    self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::ToolCall,
                        format!("Local · {label}"), "").with_tool("computer_chess", args));
                    let result = tokio::select! {
                        biased;
                        _ = self.hub.cancelled() => {
                            final_summary = "Cancelled by user.".into();
                            break;
                        }
                        Some(ev) = next_user_intent(steer_rx, &input) => {
                            bot_game = None;
                            last_snap = None;
                            if let Some(ref flag) = self.dom_watch_flag {
                                flag.store(cfg.dom_event_steering, std::sync::atomic::Ordering::SeqCst);
                            }
                            transition = agenda::route(&input, &ev);
                            if transition.is_none() {
                                self.apply_steer_event(&run_id, step, &ev, &mut input, &mut committed_prefix, &mut steer_notes);
                            }
                            continue 'planning;
                        }
                        result = game.play(mv, &self.executor.uia, self.executor.cursor.as_ref().filter(|_| cfg.animate_cursor)) => result,
                    };
                    let elapsed = begin.elapsed().as_millis() as u64;
                    match result {
                        Ok((fresh, end)) => {
                            last_action_report = format!("Recorded {label}. Latest moves: {}",
                                game.moves[game.moves.len().saturating_sub(6)..].join(" "));
                            self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::ToolResult,
                                "Checked computer board", &last_action_report).with_duration(elapsed));
                            last_snap = Some(fresh);
                            if let Some(won) = end {
                                final_success = won;
                                final_quiet = false;
                                final_summary = if won {format!("Checkmate verified after {label}.")}
                                    else {"Game ended without a verified checkmate by our side.".into()};
                                if won && !pending.is_empty() {
                                    transition = Some(Change::Finished);
                                    continue;
                                }
                                self.traces.push_event(&run_id, TraceEvent::new(step,
                                    if won {TraceEventKind::RunCompleted} else {TraceEventKind::Error},
                                    "Computer game ended", &final_summary));
                                break;
                            }
                            continue;
                        }
                        Err(e) => {
                            final_summary = e.to_string();
                            self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::Error,
                                "Stopped computer game", &final_summary).with_duration(elapsed));
                            break;
                        }
                    }
                }
            } else {
                bot_game = None;
            }

            // Nothing local matched, so the model is next. Let the sentence end first.
            if cfg.saves_model_requests() && !input.is_final {
                self.live_status.write().activity = Activity::Watching;
                match await_pending_speech_or_cancel(steer_rx, &input, &self.hub, Duration::from_secs(4)).await {
                    PendingSpeechWake::Cancelled => {}
                    PendingSpeechWake::Event(ev) if agenda::is_stale_revision(&input, &ev) => {}
                    PendingSpeechWake::Event(ev) => {
                        transition = agenda::route(&input, &ev);
                        if transition.is_some() {
                            self.hub.bump_intent_generation();
                        } else {
                            // The newest note already holds the whole sentence.
                            steer_notes.retain(|note| !note.starts_with("[LIVE USER STEER]"));
                            self.apply_steer_event(&run_id, step, &ev, &mut input, &mut committed_prefix, &mut steer_notes);
                        }
                    }
                    PendingSpeechWake::LostStream => input.is_final = true,
                }
                round = round.saturating_sub(1);
                continue 'planning;
            }

            // The user is at the next part, so the ones before it can be done now.
            if by_voice && stream_early && pinned_hwnd.is_none() && !continuous_mode
                && steer_rx.take_finished_part(&mut input, Some(&self.executor.apps))
            {
                steer_notes.retain(|note| !note.starts_with("[LIVE USER STEER]"));
                self.note_part(&run_id, step, &input);
            }

            // Claude plans while the user goes on speaking.
            for step in chain_done.iter().map(|s| opendive_providers::PlannedStep { tool: s.tool.into(), args: s.args.clone() }) {
                if !scouted.contains(&step) { scouted.push(step); }
            }
            let has_words_to_act_on = !input.is_final && gave_up_at.as_deref() != Some(crate::foresight::words(&input.text).as_str())
                || crate::scout::scout(&input.text, input.is_final, Some(&self.executor.apps)).steps.iter().any(|s| !scouted.contains(s));
            if by_voice && has_words_to_act_on && foreseen.is_none() && cfg.think_ahead && stream_early
                && ProviderEngine::can_think_ahead(&cfg.provider) && pinned_hwnd.is_none() && !continuous_mode && !cfg.controller_observation_mode
            {
                self.live_status.write().activity = Activity::Thinking;
                // Plans made ahead go by the names of the controls. Pictures of a canvas come later.
                let drafts = pending_images.is_empty() && !needs_visual_verify && handoff_packet.is_none()
                    && !last_snap.as_ref().is_some_and(|s| is_canvas_app_snap(s) || is_chess_snap(s) || keyboard_window(s));
                let mut context = self.executor.memory.compact_prompt_context(1400);
                context.push_str(&format_session_memory_block(compacted_memory.as_ref(), &prior_history, total_history_turns,
                    &recent_actions, total_actions_count, true));
                if let Some(prev) = continuation.filter(|prev| prev.success && input.extends(&prev.latest_input)) {
                    context.push_str(&format!("Already executed during this sentence: {}. Do not repeat it.\n", prev.summary));
                }
                let ahead = self.think_ahead(&run_id, step, &cfg, &providers, cancel_epoch, &mut exec_gate, &mut input,
                    &mut committed_prefix, &mut steer_notes, steer_rx, &context, &last_action_report, &mut last_snap, picked, drafts, &mut scouted).await;
                task_record.ingest_utterance(&input);
                let count = ahead.log.len();
                if count > 0 {
                    streamed_actions_count += count;
                    total_actions_count += count;
                    task_actions_taken += count;
                    model_executed_actions += count;
                    exec_total_ms += ahead.action_ms;
                    started_before_speech_end = true;
                    model_ready = true;
                    recent_actions.extend(ahead.log.iter().cloned());
                    last_action_report = [std::mem::take(&mut last_action_report), done_while_speaking(&ahead.log)].concat();
                    if let Some(first) = ahead.first_dispatch {
                        first_dispatch_recorded = true;
                        let ms = first.saturating_duration_since(started).as_millis() as u64;
                        self.traces.update_metrics(&run_id, |m| {
                            m.first_dispatch_ms.get_or_insert(ms);
                            m.started_before_speech_end = true;
                        });
                    }
                }
                model_calls_count += ahead.plans;
                foreseen = ahead.draft;
                if ahead.adopted {
                    needs_session = false;
                    used_provider = true;
                    provider_turns_in_session = 1;
                }
                match ahead.end {
                    ChainEnd::Change(change) => transition = Some(change),
                    ChainEnd::Planner | ChainEnd::Finished => {
                        if count == 0 { round = round.saturating_sub(1); }
                        if ahead.covered {
                            // Nothing was asked for that the words alone did not answer.
                            final_success = true;
                            final_quiet = true;
                            verification_state = VerificationState::Executed;
                            final_summary = ahead.log.iter().map(|line| line.split_once("}: ").map_or(line.as_str(), |(_, said)| said)).collect::<Vec<_>>().join("\n");
                            if !pending.is_empty() {
                                last_action_report.clear();
                                transition = Some(Change::Finished);
                                continue 'planning;
                            }
                            self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::RunCompleted,
                                "Done", &final_summary).with_duration(started.elapsed().as_millis() as u64));
                            break 'planning;
                        }
                        if !input.is_final && matches!(ahead.end, ChainEnd::Planner) { gave_up_at = Some(crate::foresight::words(&input.text)); }
                    }
                    ChainEnd::Cancelled => {}
                }
                continue 'planning;
            }

            if !continuous_mode && progress.stalled(&input.text) {
                final_summary = "Stopped after three turns without progress. Check the active window or give a more specific instruction.".into();
                self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::Error,
                    "No progress", &final_summary));
                break;
            }
            // Skydive-style hybrid vision-DOM:
            // - After a visual creation/drawing batch (`needs_visual_verify`), auto-capture a crisp
            //   360p verification frame so the model inspects its own artwork for seams/gaps/defects
            //   (coding-agent Build -> Verify -> Polish loop).
            // - Otherwise, auto-attach a blazing-fast 240p GDI StretchBlt frame (~15ms, ~12KB!)
            //   directly into this turn when the app is sparse-UIA (<= 8 interactive nodes, e.g.
            //   Blender/Paint/games), a browser/native visual canvas (Excalidraw, Figma, Miro,
            //   Tldraw, Canva), or a Turn-1 spatial drawing/annotation request.
            let mut auto_shot_note = String::new();
            let mut paper = None;
            if pending_images.is_empty()
                && needs_visual_verify
                && verify_passes < MAX_VISUAL_VERIFY_PASSES
            {
                self.live_status.write().activity = Activity::Verifying;
                verify_passes += 1;
                needs_visual_verify = false;
                if let Some(ref c) = self.executor.cursor {
                    c.hide();
                }
                tokio::time::sleep(std::time::Duration::from_millis(120)).await;
                if let Some((img, w, h, enc_ms, note, detail)) =
                    capture_visual_verify_frame(verify_passes, MAX_VISUAL_VERIFY_PASSES)
                {
                    let encoded = img.base64_data.len() as u64;
                    self.traces.record_image_telemetry(
                        &run_id,
                        ImageTelemetry {
                            source: ImageSourceKind::AutoVisualVerify,
                            step,
                            width: w,
                            height: h,
                            encoded_bytes: encoded,
                            request_bytes: None,
                            hash_fnv64: fnv1a_64(img.base64_data.as_bytes()),
                            encode_ms: enc_ms,
                            provider_delivered: false,
                            monotonic_ms: Some(started.elapsed().as_millis() as u64),
                        },
                    );
                    verification_frame = true;
                    auto_shot_note = format!("{}\n", note);
                    pending_images.push(img);
                    self.set_status_text(format!(
                        "Step {} · Visual verify ({}/{})",
                        step, verify_passes, MAX_VISUAL_VERIFY_PASSES
                    ));
                    self.traces.push_event(
                        &run_id,
                        TraceEvent::new(
                            step,
                            TraceEventKind::StatusUpdate,
                            format!("Visual Verify (360p · {}/{})", verify_passes, MAX_VISUAL_VERIFY_PASSES),
                            detail,
                        ),
                    );
                }
            }
            #[cfg(target_os = "linux")]
            let visual_board = last_snap.as_ref().filter(|s| is_chess_snap(s)
                && s.window.is_foreground && !s.window.rect.is_empty()
                && !cfg.is_app_excluded(&s.window.process_name, &s.window.title)
                && !opendive_uia::is_self_window(&s.window))
                .and_then(|s| {
                    let r = s.window.rect;
                    if opendive_cursor::foreground_window_rect()? != (s.window.hwnd, r.left, r.top, r.right, r.bottom) {
                        return None;
                    }
                    if let Some(c) = &self.executor.cursor { c.hide(); }
                    let frame = opendive_cursor::capture_raw_bgra_frame(
                        opendive_cursor::ScreenResolution::P720, opendive_cursor::ScreenshotScope::Region {
                            left:r.left, top:r.top, width:r.width(), height:r.height(),
                        }).ok()?;
                    crate::linux_board::detect(&frame)
                });
            #[cfg(not(target_os = "linux"))]
            let visual_board: Option<opendive_uia::Rect> = None;
            // A plan that is ready does without a picture, unless the task is about what is on it.
            let plan_ready = foreseen.as_ref().is_some_and(|plan| plan.words == crate::foresight::words(&input.text))
                && !last_snap.as_ref().is_some_and(is_canvas_app_snap);
            if pending_images.is_empty() && !plan_ready {
                if let Some(ref snap) = last_snap {
                    let is_self = opendive_uia::is_self_process(&snap.window.process_name);
                    if !is_self && needs_canvas_vision(snap, &input.text, round) {
                        #[cfg(target_os = "linux")]
                        if let Some(c) = &self.executor.cursor { c.hide(); }
                        let is_paint_draw = snap.window.process_name.eq_ignore_ascii_case("mspaint.exe")
                            && (drawing_request(&input.text) || drawing_follow_up(&input.text));
                        let is_chess = is_chess_snap(snap);
                        #[cfg(target_os = "linux")]
                        let cookie_game = crate::executor::cookie_window(snap) && crate::executor::repeat_game_requested(&input.text);
                        #[cfg(not(target_os = "linux"))]
                        let cookie_game = false;
                        let res = if cfg!(target_os = "linux") && (is_chess || keyboard_game(snap) || cookie_game) {
                            if visual_board.is_some() && round > 1 {
                                opendive_cursor::ScreenResolution::P480
                            } else {
                                opendive_cursor::ScreenResolution::P720
                            }
                        } else if is_paint_draw || is_chess {
                            opendive_cursor::ScreenResolution::P360
                        } else {
                            opendive_cursor::ScreenResolution::P240
                        };
                        // On Chess.com / Lichess, crop directly to the 8x8 square board so pieces
                        // are 2x sharper at half the JPEG size (~12KB 360x360) for lightning-fast moves!
                        // Keep the surrounding controls visible on first inspection.
                        let scope = if is_chess && (!cfg!(target_os = "linux") || round > 1) {
                            visual_board.or_else(|| chess_board_rect(snap))
                                .map(|br| opendive_cursor::ScreenshotScope::Region {
                                    left: br.left,
                                    top: br.top,
                                    width: br.width(),
                                    height: br.height(),
                                })
                                .unwrap_or(opendive_cursor::ScreenshotScope::Window)
                        } else {
                            opendive_cursor::ScreenshotScope::Window
                        };
                        let cap_t0 = Instant::now();
                        if let Ok(shot) = opendive_cursor::capture_screenshot(res, scope, &[]) {
                            let enc_ms = cap_t0.elapsed().as_millis() as u64;
                            if is_paint_draw {
                                paper = shot.blank_paper();
                            }
                            auto_shot_note = format!(
                                "[AUTO-VISION {} FRAME ({}x{}, {}KB)]: Screen origin=({},{}), original size={}x{}. Convert image pixel (ix,iy) to screen coords: x = {} + ix*{}/{}, y = {} + iy*{}/{}.\n",
                                res.label(),
                                shot.img_width,
                                shot.img_height,
                                (shot.size_bytes + 512) / 1024,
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
                            );
                            let encoded = shot.base64_data.len() as u64;
                            self.traces.record_image_telemetry(
                                &run_id,
                                ImageTelemetry {
                                    source: ImageSourceKind::AutoCanvasFrame,
                                    step,
                                    width: shot.img_width,
                                    height: shot.img_height,
                                    encoded_bytes: encoded,
                                    request_bytes: None,
                                    hash_fnv64: fnv1a_64(shot.base64_data.as_bytes()),
                                    encode_ms: enc_ms,
                                    provider_delivered: false,
                                    monotonic_ms: Some(started.elapsed().as_millis() as u64),
                                },
                            );
                            pending_images.push(ChatImage {
                                mime_type: shot.mime_type,
                                base64_data: shot.base64_data,
                            });
                        }
                    }
                }
            }

            if let Some([l,t,r,b]) = paper {
                auto_shot_note.push_str(&format!("Blank Paint canvas: SCREEN pixels x={l}..{r}, y={t}..{b}. Center artwork at ({},{}). Leave a margin on all sides.\n", (l+r)/2, (t+b)/2));
            }
            if let Some(ref snap) = last_snap {
                if snap.window.process_name.eq_ignore_ascii_case("mspaint.exe") {
                    if let Some(palette) = paint_palette_hint(snap) {
                        auto_shot_note.push_str(&palette);
                    }
                }
                if let Some(chess_hint) = visual_board.map(|r| board_hint(snap, r)).or_else(|| chess_board_hint(snap)) {
                    auto_shot_note.push_str(&chess_hint);
                    #[cfg(target_os = "linux")]
                    auto_shot_note.push_str("Verify orientation, active side and any blocking dialog. On an active computer board play directly at the square centers. Do not use page Find or leave a game to look for Play. Verify the move before continuing.\n");
                }
                if let Some(blender_hint) = blender_workspace_hint(snap) {
                    auto_shot_note.push_str(&blender_hint);
                }
                if let Some(excal_hint) = excalidraw_canvas_hint(snap) {
                    auto_shot_note.push_str(&excal_hint);
                }
            }

            // Build compact prompt for this step
            let mut turn_prompt = String::with_capacity(2048);
            let spoken = cfg!(target_os = "linux")
                && matches!(input.source, SteerSource::VoiceFinal | SteerSource::VoicePartial);
            #[cfg(target_os = "linux")]
            let check_audience = spoken && input.is_final && round == 1
                && !opendive_voice::audience::addressed(&input.text);
            #[cfg(target_os = "linux")]
            if check_audience {
                turn_prompt.push_str(r#"This is live microphone speech. Natural requests, corrections, extra details, and follow-ups to earlier tasks are for you even without a name. Only for clear background conversation or speech to someone else, return exactly {"ignore":true} without a message or tools.
"#);
            }
            if let Some(tag) = observation.for_prompt() {
                turn_prompt.push_str(&tag);
                turn_prompt.push('\n');
            }
            if pending_images.is_empty() && cfg.local_reflex_enabled {
                let fg_hwnd = last_snap.as_ref().map_or(0, |s| s.window.hwnd);
                if let Some(eyes) = self
                    .observer
                    .fresh_visual_eyes(fg_hwnd, Duration::from_secs(5))
                {
                    turn_prompt.push_str(&format!(
                        "[LIVE EYES (Dive-Vision · {}ms ago, {}ms infer)]: {}\n",
                        eyes.captured_at.elapsed().as_millis(),
                        eyes.infer_ms,
                        eyes.summary,
                    ));
                }
            }
            if cfg!(windows) && cfg.pointer_independent_mode {
                turn_prompt.push_str("Keep the user's mouse free. Prefer named UIA controls, set_value, select, toggle and accessible scroll. Use drags, drawing and clicks by coordinates only when no control does the job.\n");
            }
            if linux_independent {
                turn_prompt.push_str("Use named controls when available. For visual targets use click with screen x,y alone. Linux can use an independent touch tap on supported native Hyprland windows without moving the mouse. Avoid dragging, drawing and hover gestures. If a tap is unavailable, do not repeat it or guess using Tab, Enter or Find.\n");
            }
            #[cfg(target_os = "linux")]
            if last_snap.as_ref().is_some_and(keyboard_game) {
                turn_prompt.push_str("When asked to play, try the requested game immediately. Slow reactions alone are no reason to ask again. For a moving board, use one short batch of plain game keys followed by a screenshot of the playfield in that same batch. Reassess the new piece before the next batch. Never search the page, navigate away or restart an active game.\n");
            }
            #[cfg(target_os = "linux")]
            if input.is_final && crate::executor::repeat_game_requested(&input.text)
                && std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some_and(|s| !s.is_empty())
            {
                turn_prompt.push_str("OpenDive has built-in adaptive tapping for Cookie Clicker. Use it for this request. Do not search for an auto-clicker app. Use a single click with only x and y at the center of the big cookie to start.\n");
                if last_snap.as_ref().is_some_and(|s| crate::executor::cookie_window(s)
                    && crate::linux_gameplay::cookie_origin(s, cookie_opened)) {
                    turn_prompt.push_str("The score-bearing game is open. When the big cookie is visible and unobstructed, send one click with only screen x,y at its center. BUA can repeat a verified tap locally while the score advances. Clear menus first. Do not batch clicks or buy upgrades.\n");
                } else if !cookie_opened {
                    turn_prompt.push_str("Use open_url with https://orteil.dashnet.org/cookieclicker/ to establish the game target, then inspect the loaded game.\n");
                }
            }
            #[cfg(target_os = "linux")]
            if crate::linux_gameplay::blocks_requested(&input) && last_snap.as_ref().is_some_and(keyboard_game) {
                turn_prompt.push_str("Emit steps first. Send each directional hotkey as a complete object immediately, with one key per step. No introductory text.\n");
            }
            if let Some(packet) = handoff_packet.take() {
                turn_prompt.push_str(&packet);
                turn_prompt.push('\n');
            }
            if round == 1 {
                turn_prompt.push_str(&format!("USER GOAL: {}\n", input.text));
            } else {
                turn_prompt.push_str(&format!("GOAL: {}\n", input.text));
                if !last_action_report.is_empty() {
                    turn_prompt.push_str(&format!("LAST RESULT:\n{}\n", last_action_report));
                }
            }
            if pinned_hwnd.is_none() && (round == 1 || needs_session) {
                let mem_ctx = self.executor.memory.compact_prompt_context(1400);
                if !mem_ctx.is_empty() {
                    turn_prompt.push_str(&mem_ctx);
                }
            }
            if crate::local::location_query(&input.text).is_some() {
                turn_prompt.push_str("[LOCATE] Point out the requested file, control or text with annotate_screen. Use a visible UIA id, or inspect a screenshot and box the exact region if needed. Do not open or activate the target unless asked. If ambiguous, ask which one. Never claim to have highlighted an unseen target.\n");
            }
            if !pending.is_empty() {
                turn_prompt.push_str("[ACTIVE GOAL ONLY] The user interrupted an earlier task with this goal. Do not go on with the earlier one. Return done for this goal alone.\n");
            }
            if needs_session && !strong_plan.is_empty() {
                turn_prompt.push_str(&format!("[PLAN FROM A STRONGER MODEL]: {strong_plan}\n"));
            }
            if (round == 1 || needs_session) && switched_model.is_none() {
                // Promote any completed background pre-compaction even if rollover was triggered
                // by a task transition or cross-turn continuation!
                if needs_session {
                    if let Some(ready) = precompact_slot.write().take() {
                        if ready.is_fresh_for_generation(self.hub.intent_generation()) {
                            compacted_memory = Some(ready);
                        }
                    }
                }
                let session_mem = format_session_memory_block(
                    compacted_memory.as_ref(),
                    &prior_history,
                    total_history_turns,
                    &recent_actions,
                    total_actions_count,
                    needs_session || continuous_mode,
                );
                if !session_mem.is_empty() {
                    turn_prompt.push_str(&session_mem);
                }
            }
            if let Some(prev) = continuation.filter(|prev| prev.success && input.extends(&prev.latest_input)) {
                turn_prompt.push_str(&format!(
                    "Already executed during this sentence: {}. Continue from the current screen without repeating it.\n",
                    prev.summary
                ));
            }
            if !input.is_final {
                turn_prompt.push_str("[LIVE PARTIAL SPEECH — USER IS STILL SPEAKING MID-SENTENCE]: Infer ONLY clear, unambiguous prerequisite actions (open named app/URL, click named button, or draw on an active canvas). CRITICAL: NEVER type the user's spoken filler, narration, or meta-speech (e.g. 'You know what...', 'this is what I'm talking about', 'bro') into any search bar or text box! NEVER launch random apps or Google-search incomplete fragments! On a canvas (Paint/Excalidraw/Blender), batch tool select + color + draw together. Do NOT call done until speech finishes.\n");
            }
            if continuous_mode {
                turn_prompt.push_str("[CONTINUOUS MODE — RUN FOREVER UNTIL USER SAYS STOP]: Do NOT call done! Keep the conversation/task going continuously. After sending a message or completing a turn, call wait({\"ms\":15000,\"until_change\":true}) so CV passively watches for the next reply/update (0 wasted turns, instant cancel when user says 'stop'), then respond again.\n");
            }
            let task_block = task_record.to_prompt_block();
            if !task_block.is_empty() {
                turn_prompt.push_str(&task_block);
            }
            if let Some(lens_block) = active_lens_prompt.take() {
                turn_prompt.push_str(&lens_block);
            }
            if !steer_notes.is_empty() {
                turn_prompt.push_str(&steer_notes.join("\n"));
                turn_prompt.push('\n');
            }
            if !recovery_note.is_empty() {
                if recovery_note.starts_with('[') {
                    turn_prompt.push_str(&recovery_note);
                    turn_prompt.push('\n');
                } else {
                    turn_prompt.push_str(&format!("[RECOVERY]: {}\n", recovery_note));
                }
                recovery_note.clear();
            }
            if !auto_shot_note.is_empty() {
                turn_prompt.push_str(&auto_shot_note);
            }
            if let Some(ref snap) = last_snap {
                if let Some(notes_ctx) =
                    app_notes.context_for_app(&snap.window.process_name, &snap.window.title)
                {
                    turn_prompt.push_str(&notes_ctx);
                    turn_prompt.push('\n');
                }
                turn_prompt.push_str("\nCURRENT SCREEN UIA DOM:\n");
                turn_prompt.push_str(&snap.to_compact_prompt(90));
            }
            turn_prompt.push_str(REPLY_NOW);

            // Dive 5 Phase D5.2b — Tier 0.5 Local Sub-1B CPU Reflex Bridge (`Dive-Reflex-0.6B`).
            // Strictly gated by `reflex_guard`: pre-bypasses complex/conversational/self-window
            // turns in 0 ms and deterministically verifies every returned action is grounded in
            // both user speech AND live interactive UIA controls; ANY ungrounded output escalates
            // cleanly to the configured Cloud LLM without touching the screen!
            if cfg.local_reflex_enabled
                && pending_images.is_empty()
                && !continuous_mode
                && pinned_hwnd.is_none()
                && opendive_providers::discover_local_reflex().is_ready()
            {
                if let Some(ref snap) = last_snap {
                    self.observer.record(snap.clone());
                    match crate::reflex_guard::should_attempt_local_reflex(
                        &input.text,
                        input.is_final,
                        snap,
                        task_actions_taken,
                    ) {
                        Err(why) => {
                            self.traces.push_event(
                                &run_id,
                                TraceEvent::new(
                                    step,
                                    TraceEventKind::LocalDecision,
                                    "Local Reflex bypassed -> Cloud LLM",
                                    why,
                                ),
                            );
                        }
                        Ok(()) => {
                            let unified_vision_ready = opendive_providers::discover_dive_vision().has_vision();
                            let uia_blind = crate::reflex_guard::is_uia_blind_window(snap);
                            let mut vision_target_rect: Option<(i32, i32, i32, i32)> = None;
                            let mut used_vision_mode = false;

                            let reflex_res = if unified_vision_ready && uia_blind {
                                // Mode B (`Dive-Vision-0.8B` local eyes): UIA-blind window (game/emulator/canvas)
                                // -> capture one crisp 480p frame and ground `click!x,y` / `annotate!x,y` locally!
                                if let Ok(shot) = opendive_cursor::capture_screenshot(
                                    opendive_cursor::ScreenResolution::P480,
                                    opendive_cursor::ScreenshotScope::Window,
                                    &[],
                                ) {
                                    let rect = (
                                        shot.orig_left,
                                        shot.orig_top,
                                        shot.orig_left + shot.orig_width,
                                        shot.orig_top + shot.orig_height,
                                    );
                                    vision_target_rect = Some(rect);
                                    used_vision_mode = true;
                                    tokio::time::timeout(
                                        Duration::from_millis(2200),
                                        opendive_providers::shared_onejev().infer_vision_ril(
                                            &input.text,
                                            input.is_final,
                                            &shot.base64_data,
                                            rect,
                                        ),
                                    )
                                    .await
                                } else {
                                    Ok(Err(anyhow::anyhow!("window screenshot unavailable")))
                                }
                            } else {
                                let dom_compact = crate::reflex_guard::build_reflex_dom(snap, &input.text, 16);
                                let mut first = tokio::time::timeout(
                                    Duration::from_millis(1200),
                                    self.local_reflex.infer(&input.text, input.is_final, &recent_actions, &dom_compact),
                                )
                                .await;
                                // If Mode A DOM Reflex asks for visual grounding (`find!"..."`) and unified
                                // `Dive-Vision-0.8B` is installed, resolve it immediately via Mode B locally!
                                if unified_vision_ready {
                                    if let Ok(Ok(ref r)) = first {
                                        if matches!(r.decision, opendive_providers::ReflexDecision::FindVisual(_)) {
                                            if let Ok(shot) = opendive_cursor::capture_screenshot(
                                                opendive_cursor::ScreenResolution::P480,
                                                opendive_cursor::ScreenshotScope::Window,
                                                &[],
                                            ) {
                                                let rect = (
                                                    shot.orig_left,
                                                    shot.orig_top,
                                                    shot.orig_left + shot.orig_width,
                                                    shot.orig_top + shot.orig_height,
                                                );
                                                vision_target_rect = Some(rect);
                                                used_vision_mode = true;
                                                first = tokio::time::timeout(
                                                    Duration::from_millis(2200),
                                                    opendive_providers::shared_onejev().infer_vision_ril(
                                                        &input.text,
                                                        input.is_final,
                                                        &shot.base64_data,
                                                        rect,
                                                    ),
                                                )
                                                .await;
                                            }
                                        }
                                    }
                                }
                                first
                            };

                            match reflex_res {
                                Ok(Ok(reply)) => {
                                    let validation = if let Some(rect) = vision_target_rect {
                                        crate::reflex_guard::validate_vision_reflex_decision(
                                            &reply.decision,
                                            &input.text,
                                            input.is_final,
                                            rect,
                                        )
                                    } else {
                                        crate::reflex_guard::validate_reflex_decision(
                                            &reply.decision,
                                            &input.text,
                                            input.is_final,
                                            snap,
                                        )
                                    };
                                    let label = if used_vision_mode { "Local Dive-Vision" } else { "Local Reflex" };
                                    if let Err(reject_reason) = validation {
                                        self.traces.push_event(
                                            &run_id,
                                            TraceEvent::new(
                                                step,
                                                TraceEventKind::LocalDecision,
                                                format!("{label} rejected ({} ms) -> Cloud LLM", reply.elapsed_ms),
                                                format!("{} | reason: {reject_reason}", reply.raw_ril),
                                            ),
                                        );
                                    } else {
                                        self.traces.update_attempt(&run_id, attempt_id, |s| {
                                            s.local_reflex_used = true;
                                            AttemptSpan::record_earliest(&mut s.first_complete_action_ms, reply.elapsed_ms);
                                        });
                                        self.traces.push_event(
                                            &run_id,
                                            TraceEvent::new(
                                                step,
                                                TraceEventKind::LocalDecision,
                                                format!("{label} ({} ms)", reply.elapsed_ms),
                                                reply.raw_ril.clone(),
                                            ),
                                        );
                                        match reply.decision {
                                            opendive_providers::ReflexDecision::WaitSpeech => {
                                                // Never terminate an active run on local `wait_speech!`;
                                                // fall through cleanly so speech continues uninterrupted.
                                            }
                                            opendive_providers::ReflexDecision::Noop => {
                                                final_success = true;
                                                final_summary = "Ready".into();
                                                break;
                                            }
                                            opendive_providers::ReflexDecision::Stop => {
                                                self.hub.request_cancel();
                                                final_summary = "Stopped".into();
                                                break;
                                            }
                                            opendive_providers::ReflexDecision::Done(summary) => {
                                                final_success = true;
                                                final_summary = summary;
                                                break;
                                            }
                                            opendive_providers::ReflexDecision::Actions { steps: reflex_steps, done_summary } => {
                                                let mut all_ok = true;
                                                let mut last_out = String::new();
                                                for sa in reflex_steps {
                                                    if sa.is_consequential && cfg.confirm_dialog_enabled {
                                                        let approved = self.confirm_handler.as_ref().is_some_and(|h| {
                                                            h(&sa.step.tool, &sa.step.args.to_string(), &input.text)
                                                        });
                                                        if !approved {
                                                            all_ok = false;
                                                            final_summary = "Action cancelled by user".into();
                                                            break;
                                                        }
                                                    }
                                                    match self
                                                        .executor
                                                        .execute_observed(
                                                            &sa.step.tool,
                                                            &sa.step.args,
                                                            last_snap.as_ref(),
                                                            &cfg,
                                                            true,
                                                            Some(self.hub.clone()),
                                                        )
                                                        .await
                                                    {
                                                        Ok(exec) => {
                                                            steps_taken += 1;
                                                            task_actions_taken += 1;
                                                            if is_non_nav_interaction_tool(&sa.step.tool) {
                                                                non_nav_actions_executed += 1;
                                                            }
                                                            if matches!(sa.step.tool.as_str(), "annotate_screen" | "highlight") {
                                                                annotation_succeeded = true;
                                                            }
                                                            self.traces.push_event(
                                                                &run_id,
                                                                TraceEvent::new(
                                                                    step,
                                                                    TraceEventKind::ToolCall,
                                                                    format!("Reflex · {}", sa.step.tool),
                                                                    serde_json::to_string_pretty(&sa.step.args).unwrap_or_default(),
                                                                )
                                                                .with_tool(&sa.step.tool, sa.step.args.clone()),
                                                            );
                                                            self.traces.push_event(
                                                                &run_id,
                                                                TraceEvent::new(
                                                                    step,
                                                                    TraceEventKind::ToolResult,
                                                                    format!("Reflex · {}", exec.summary),
                                                                    &exec.output,
                                                                )
                                                                .with_duration(exec.duration_ms),
                                                            );
                                                            last_out = exec.summary.clone();
                                                            recent_actions.push(format!("{} -> {}", sa.step.tool, exec.summary));
                                                            if let Some(ns) = exec.new_snapshot {
                                                                self.observer.record(ns.clone());
                                                                last_snap = Some(ns);
                                                            }
                                                        }
                                                        Err(err) => {
                                                            all_ok = false;
                                                            recovery_note = format!("[LOCAL REFLEX RETRY]: {err:#}");
                                                            break;
                                                        }
                                                    }
                                                }
                                                if all_ok {
                                                    final_success = true;
                                                    final_summary = done_summary.unwrap_or_else(|| {
                                                        if last_out.is_empty() { "Done".into() } else { last_out }
                                                    });
                                                    break;
                                                }
                                            }
                                            opendive_providers::ReflexDecision::Confirm(sa) => {
                                                let approved = !cfg.confirm_dialog_enabled
                                                    || self.confirm_handler.as_ref().is_some_and(|h| {
                                                        h(&sa.step.tool, &sa.step.args.to_string(), &input.text)
                                                    });
                                                if approved {
                                                    if let Ok(exec) = self
                                                        .executor
                                                        .execute_observed(
                                                            &sa.step.tool,
                                                            &sa.step.args,
                                                            last_snap.as_ref(),
                                                            &cfg,
                                                            true,
                                                            Some(self.hub.clone()),
                                                        )
                                                        .await
                                                    {
                                                        steps_taken += 1;
                                                        final_success = true;
                                                        final_summary = exec.summary;
                                                        if let Some(ns) = exec.new_snapshot {
                                                            self.observer.record(ns);
                                                        }
                                                        break;
                                                    }
                                                } else {
                                                    final_summary = "Cancelled consequential action".into();
                                                    break;
                                                }
                                            }
                                            opendive_providers::ReflexDecision::FindVisual(target) => {
                                                turn_prompt.push_str(&format!(
                                                    "\n[LOCAL REFLEX VISUAL TARGET]: Locate and act on \"{target}\" visually.\n"
                                                ));
                                            }
                                            opendive_providers::ReflexDecision::Escalate { kind, reason } => {
                                                tracing::debug!("Local Reflex escalated ({kind:?}): {reason}");
                                            }
                                        }
                                    }
                                }
                                Ok(Err(e)) => {
                                    tracing::debug!("Local Reflex unavailable ({e:#}); routing directly to Cloud LLM");
                                }
                                Err(_) => {
                                    self.traces.push_event(
                                        &run_id,
                                        TraceEvent::new(
                                            step,
                                            TraceEventKind::LocalDecision,
                                            "Local Reflex timed out (>900 ms) -> Cloud LLM",
                                            "Escalated immediately to avoid blocking fast Cloud LLM.",
                                        ),
                                    );
                                }
                            }
                        }
                    }
                }
            }

            let cli_cold_turn = !providers.is_cli_warm(&cfg.provider).await;
            let cli_boot_turn_label = cli_cold_turn
                .then(|| ProviderEngine::cli_startup_label(&cfg.provider))
                .flatten();
            {
                let mut st = self.live_status.write();
                // A canvas preview gives the planner context. Only a post-action check is verification.
                st.activity = if std::mem::take(&mut verification_frame) {
                    Activity::Verifying
                } else if cli_boot_turn_label.is_some() {
                    Activity::StartingCli
                } else {
                    Activity::Thinking
                };
                st.action_flash = None;
                st.thinking_text = if st.activity == Activity::Verifying {
                    "Checking the result against your request…".into()
                } else if let Some(lbl) = cli_boot_turn_label {
                    format!("First-time CLI startup · {lbl}")
                } else {
                    format!("Planning the next step with {model_label}…")
                };
                st.status_text = if let Some(lbl) = cli_boot_turn_label {
                    lbl.to_string()
                } else {
                    format!("Step {step} · {:?}", st.activity)
                };
            }

            let paint_plan = matches!(cfg.provider, opendive_core::ProviderKind::Codex)
                && last_snap.as_ref().is_some_and(|s| s.window.process_name.eq_ignore_ascii_case("mspaint.exe"))
                && (drawing_request(&input.text) || drawing_follow_up(&input.text));
            let reviewing_paint = paint_plan && verify_passes > 0 && !pending_images.is_empty();
            if reviewing_paint {
                turn_prompt = format!("Review only. Goal: {}\nExecuted: {}\n{}\nReturn one JSON object. Do not repeat the drawing.",
                    input.text, last_action_report, auto_shot_note.lines().next().unwrap_or(""));
            }
            // Smart Adaptive Effort in Ultra-Fast mode:
            // Keep instant zero-think `Off` ONLY for short, single-step, unambiguous DOM turns
            // (0 prior actions in THIS task, <=8 words, no images/dictation/drawing/highlight/games).
            // Automatically use `Low` on multi-step, visual, dictation, correction, highlight,
            // drawing, game, or recovery turns so intelligence stays razor-sharp!
            let needs_smart_reasoning = {
                let low = input.text.trim().to_ascii_lowercase();
                let wc = low.split_whitespace().count();
                wc > 8
                    || !pending_images.is_empty()
                    || crate::plan_guard::goal_is_highlight_only(&input.text)
                    || drawing_request(&input.text)
                    || drawing_follow_up(&input.text)
                    || [
                        "write ", "type ", "say ", "reply ", "send ", "message ", "color ",
                        "colour ", "chess", "play ", "not ", "no,", "wrong", "instead",
                        "highlight", "annotate", "screenshot", "snippet", " and ", " then ",
                    ]
                    .iter()
                    .any(|kw| low.contains(kw))
            };
            let adaptive_effort_bump = cfg.ultra_fast_mode
                && cfg.reasoning_effort == opendive_core::ReasoningEffort::None
                && (!recovery_note.is_empty()
                    || repeat_count > 0
                    || parse_failures > 0
                    || task_actions_taken >= 1
                    || needs_smart_reasoning);
            let turn_effort = if adaptive_effort_bump {
                self.traces.push_event(
                    &run_id,
                    TraceEvent::new(
                        step,
                        TraceEventKind::LocalDecision,
                        "Adaptive effort → Low",
                        format!(
                            "Ultra-Fast stepped up Off → Low (task_actions={}, smart={}, recovery={}, repeats={}) to preserve accuracy.",
                            task_actions_taken,
                            needs_smart_reasoning,
                            !recovery_note.is_empty(),
                            repeat_count
                        ),
                    ),
                );
                opendive_core::ReasoningEffort::Low
            } else {
                cfg.reasoning_effort
            };
            let native_form = pending_images.is_empty() && last_snap.as_ref().is_some_and(|snap| {
                    let goal = input.text.to_ascii_lowercase();
                    !snap.nodes.iter().any(|n| n.role == "doc")
                        && snap.nodes.iter().any(|n| matches!(n.role.as_str(), "edit"|"chk"|"combo"))
                        && ["type ", "click ", "toggle ", "select "].iter().any(|v|goal.contains(v))
                        && !["open ", "launch ", "switch ", "draw ", "paste ", "file ", "search "]
                            .iter().any(|v|goal.contains(v))
                });
            let strong_model = cfg.strong_model();
            let drawing = drawing_request(&input.text);
            let draws = drawing && input.is_final && cfg.saves_model_requests() && drawing_turns < MAX_DRAWING_TURNS;
            let plans_ahead = !drawing && !planned_ahead && input.is_final && cfg.saves_model_requests()
                && crate::model_profile::complex_task(&input.text);
            if draws {
                drawing_turns += 1;
                escalation.arm();
            } else if plans_ahead {
                planned_ahead = true;
                escalation.arm();
            }
            let (turn_model_ref, is_escalated_turn) =
                escalation.select_turn_model(&cfg.model, strong_model);
            let turn_model = turn_model_ref.to_string();
            if is_escalated_turn && plans_ahead {
                turn_prompt.push_str("[PLAN AHEAD]: Do the first steps now. A faster model finishes the task and sees only your `thought`, so list the remaining steps there in order.\n");
                self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::StatusUpdate,
                    format!("Complex task → {turn_model}"), format!("{} continues after the plan.", cfg.model)));
            } else if is_escalated_turn && draws {
                self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::StatusUpdate,
                    format!("Drawing → {turn_model}"), "The stronger model draws."));
            } else if is_escalated_turn {
                self.traces.push_event(
                    &run_id,
                    TraceEvent::new(
                        step,
                        TraceEventKind::StatusUpdate,
                        format!("Escalated 1 turn → {turn_model}"),
                        format!(
                            "Stuck streak detected; running one recovery turn on {} before returning to {}.",
                            turn_model, cfg.model
                        ),
                    ),
                );
            }
            let model_profile = crate::model_profile::ModelPromptProfile::for_model(
                &cfg.provider,
                &turn_model,
                turn_effort,
            );
            // Only a successful, persistent turn can supply a previous frame.
            let persistent = matches!(cfg.provider, opendive_core::ProviderKind::Antigravity | opendive_core::ProviderKind::Codex);
            let reset_visual_session = needs_session || is_escalated_turn || !persistent;
            if reset_visual_session {
                image_dedup = crate::verify::ImageDeduplicator::new();
            }
            let mut next_images = image_dedup.clone();
            let requested_view = view_baseline.take_for_turn(reset_visual_session);
            let context = last_snap.as_ref().map_or(0, |snap| {
                let url = snap.nodes.iter().find(|n| n.role == "doc").and_then(|n| n.value.as_deref());
                fnv1a_64(format!("{}|{}|{:?}|{}|{}",snap.window.hwnd,snap.window.title,url,
                    snap.nodes.len(),input.text).as_bytes())
            });
            let requested = pending_images.len();
            pending_images.retain(|img| {
                let hash = fnv1a_64(img.base64_data.as_bytes());
                if !next_images.should_send(&account_scope_key, context, hash) { return false; }
                self.traces.update_metrics(&run_id, |m| m.mark_image_requested(hash));
                true
            });
            if requested > pending_images.len() {
                turn_prompt.push_str("\nAn identical frame was omitted. Reuse the previous image in this context.\n");
            }
            saw_visual_on_last_turn = requested > 0;
            let lazy_addendum = if !native_form && !paint_plan && !reviewing_paint {
                let (p, t) = last_snap
                    .as_ref()
                    .map(|s| (s.window.process_name.as_str(), s.window.title.as_str()))
                    .unwrap_or(("", ""));
                crate::prompt::lazy_app_addendum(p, t, &input.text)
            } else {
                String::new()
            };
            if !lazy_addendum.is_empty() {
                turn_prompt.push('\n');
                turn_prompt.push_str(&lazy_addendum);
                turn_prompt.push('\n');
            }
            let req = TurnRequest {
                system_prompt: if native_form {
                    crate::prompt::controls_prompt().to_string()
                } else if reviewing_paint {
                    crate::prompt::PAINT_REVIEW.to_string()
                } else if paint_plan {
                    crate::prompt::PAINT_PLAN.to_string()
                } else {
                    let base = model_profile.build_system_prompt(crate::prompt::core_system_prompt());
                    if cfg.shows_answers_on_screen() { base + crate::prompt::ON_SCREEN_ANSWERS } else { base }
                },
                prompt: turn_prompt,
                images: std::mem::take(&mut pending_images),
                model: turn_model,
                effort: turn_effort,
                codex_fast: cfg.codex_fast_enabled(),
                new_session: needs_session || is_escalated_turn,
            };

            // Use the plan made for exactly these words. Anything else on it is out of date.
            let foreseen = foreseen.take().filter(|plan| plan.words == crate::foresight::words(&input.text)
                && req.images.is_empty() && !native_form && !paint_plan && !reviewing_paint && !is_escalated_turn
                && req.model == cfg.model && req.effort == cfg.reasoning_effort);
            if foreseen.is_some() {
                provider_turns_in_session = 0;
                self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::StatusUpdate,
                    "Plan was ready", "Made while you were speaking"));
            }
            needs_session = is_escalated_turn;
            used_provider = true;
            provider_turns_in_session += 1;
            model_calls_count += 1;
            let planner_req_ms = started.elapsed().as_millis() as u64;
            self.traces.update_attempt(&run_id, attempt_id, |s| {
                AttemptSpan::record_earliest(&mut s.planner_request_ms, planner_req_ms);
            });
            let turn_plan_rev = exec_gate.next_plan_revision();
            let stream_enabled = cfg.streaming_execution
                && ProviderEngine::capabilities(&cfg.provider).supports_streaming_actions;
            // Do not dispatch speculative tools for ambiguous microphone speech.
            #[cfg(target_os = "linux")]
            let stream_enabled = stream_enabled
                && (!check_audience || opendive_voice::audience::direct_request(&input.text));
            let (delta_tx, mut delta_rx) = mpsc::unbounded_channel::<TurnDelta>();
            let status_arc = Arc::clone(&self.live_status);
            let traces_stream = self.traces.clone();
            let run_id_stream = run_id.clone();
            let stream_started = started;
            let stream_attempt_id = attempt_id;
            status_arc.write().draft_text.clear();
            // Only stream answers that will not be held back for more speech or a game still in play.
            let stream_answer = !spoken && cfg.shows_answers_on_screen() && input.is_final && !continuous_mode
                && !last_snap.as_ref().is_some_and(|s| should_reject_premature_chess_done(s, &input.text));
            let (stream_act_tx, mut stream_act_rx) = mpsc::unbounded_channel::<opendive_providers::StreamedAction>();
            // CLI providers stream `{"steps":[...]}` directly; BYOK providers support both
            // NDJSON `{"seq":1,"op":...}` and `{"thought":...,"steps":[...]}` via `StreamingActionParser::new()`.
            let steps_first = matches!(
                cfg.provider,
                opendive_core::ProviderKind::Codex
                    | opendive_core::ProviderKind::Claude
                    | opendive_core::ProviderKind::Antigravity
            );
            #[cfg(target_os = "linux")]
            let mut preflight = last_snap.as_ref().filter(|s| stream_enabled && steps_first && model_ready
                && pinned_hwnd.is_none() && crate::linux_gameplay::blocks_requested(&input)
                && crate::linux_gameplay::eligible(s, &cfg)).map(|s| s.window.clone());
            #[cfg(target_os = "linux")]
            let directions = Arc::new(std::sync::atomic::AtomicBool::new(preflight.is_some()));
            #[cfg(target_os = "linux")]
            let directions_bg = Arc::clone(&directions);
            let snap_for_spec = last_snap.clone();
            let cursor_for_spec = self.executor.cursor.clone().filter(|_| cfg.animate_cursor);
            let spec_glide_ms = if cfg.realtime_mode { 0 } else { cfg.cursor_glide_ms.min(120) };
            let allow_thought_nav = cfg.speculative_thought_nav && stream_enabled && pinned_hwnd.is_none();
            let thought_nav_dedup: Arc<parking_lot::Mutex<Option<String>>> = Arc::new(parking_lot::Mutex::new(None));
            let thought_nav_dedup_bg = Arc::clone(&thought_nav_dedup);
            let no_think_expected = turn_effort == opendive_core::ReasoningEffort::None;
            let step_for_stream = step;
            let stream_watcher = tokio::spawn(async move {
                let mut json = String::new();
                let mut answer = String::new();
                let mut parser = if steps_first { StreamingActionParser::steps_first() } else { StreamingActionParser::new() };
                let mut thought_spec = crate::thought_spec::ThoughtSpeculator::new(allow_thought_nav);
                let mut thinking_start: Option<Instant> = None;
                let mut thinking_chars: usize = 0;
                let mut stall_logged = false;
                let mut first_out = false;
                let mut first_cmd = false;
                while let Some(d) = delta_rx.recv().await {
                    if status_arc.read().activity == Activity::StartingCli {
                        status_arc.write().activity = Activity::Thinking;
                    }
                    // A reasoning event can overlap a read-only focus check with generation,
                    // drive zero-risk cursor pre-glide (Tier A), and optionally dispatch
                    // strictly reversible non-hedged navigation (Tier B).
                    #[cfg(target_os = "linux")]
                    if matches!(&d, TurnDelta::Thought(_)) && let Some(expected) = preflight.take() {
                        let valid = Arc::clone(&directions_bg);
                        tokio::task::spawn_blocking(move || {
                            if !opendive_uia::foreground_window().is_some_and(|w| crate::linux_gameplay::same_window(&expected, &w)) {
                                valid.store(false, std::sync::atomic::Ordering::Release);
                            }
                        });
                    }
                    if let TurnDelta::Thought(ref th) = d {
                        let t_start = *thinking_start.get_or_insert_with(Instant::now);
                        thinking_chars = thinking_chars.saturating_add(th.len());
                        let t_ms = t_start.elapsed().as_millis() as u64;
                        if no_think_expected && !first_out && !stall_logged && t_ms > 1500 {
                            stall_logged = true;
                            traces_stream.update_attempt(&run_id_stream, stream_attempt_id, |s| {
                                s.thinking_stall = true;
                                s.thinking_ms = Some(t_ms);
                                s.thinking_chars = thinking_chars;
                            });
                            traces_stream.push_event(
                                &run_id_stream,
                                TraceEvent::new(
                                    step_for_stream,
                                    TraceEventKind::StatusUpdate,
                                    format!("Thinking stall in Off mode ({t_ms} ms)"),
                                    "Provider emitted >1.5s of reasoning despite Effort=Off.",
                                ),
                            );
                        }
                        if !first_out {
                            for hint in thought_spec.push_thought(th, snap_for_spec.as_ref()) {
                                match hint {
                                    crate::thought_spec::SpeculativeHint::PreGlide { name, x, y, .. } => {
                                        if let Some(ref cur) = cursor_for_spec {
                                            let lbl = if name.is_empty() {
                                                "Targeting…".to_string()
                                            } else {
                                                format!("Looking at {name}…")
                                            };
                                            cur.glide_to(x, y, spec_glide_ms, lbl, false);
                                            traces_stream.update_attempt(&run_id_stream, stream_attempt_id, |s| {
                                                s.speculative_prefetches += 1;
                                            });
                                        }
                                    }
                                    crate::thought_spec::SpeculativeHint::ReversibleNav { dedup_key, step } => {
                                        *thought_nav_dedup_bg.lock() = Some(dedup_key);
                                        let _ = stream_act_tx.send(opendive_providers::StreamedAction {
                                            seq: 9001,
                                            step,
                                            invalidates_elements: true,
                                            is_consequential: false,
                                        });
                                    }
                                }
                            }
                        }
                    }
                    if let TurnDelta::Text(t) = d {
                        if !first_out && !t.trim().is_empty() {
                            first_out = true;
                            let ms = stream_started.elapsed().as_millis() as u64;
                            let t_ms = thinking_start.map(|s| s.elapsed().as_millis() as u64);
                            traces_stream.update_metrics(&run_id_stream, |m| {
                                m.first_output_ms.get_or_insert(ms);
                            });
                            traces_stream.update_attempt(&run_id_stream, stream_attempt_id, |s| {
                                AttemptSpan::record_earliest(&mut s.first_token_ms, ms);
                                if let Some(tm) = t_ms {
                                    s.thinking_ms = Some(tm);
                                    s.thinking_chars = thinking_chars;
                                }
                            });
                        }
                        if stream_answer && answer.len() <= 16_384 {
                            answer.push_str(&t);
                            if let Some(text) = partial_answer(&answer) {
                                status_arc.write().draft_text = text;
                            }
                        }
                        if json.len() <= 4096 {
                            json.push_str(&t);
                            if let Some(plan) = public_plan(&json) {
                                status_arc.write().thinking_text = plan;
                            }
                        }
                        if stream_enabled && !parser.has_failed() {
                            let records = parser.push_chunk(&t);
                            #[cfg(target_os = "linux")]
                            if parser.has_failed() { continue; }
                            for ev in records {
                                match ev {
                                    StreamParseEvent::Thought(th) => {
                                        status_arc.write().thinking_text = th;
                                    }
                                    StreamParseEvent::Action(act) => {
                                        if !first_cmd {
                                            first_cmd = true;
                                            let ms = stream_started.elapsed().as_millis() as u64;
                                            traces_stream.update_metrics(&run_id_stream, |m| {
                                                m.first_valid_command_ms.get_or_insert(ms);
                                            });
                                            traces_stream.update_attempt(&run_id_stream, stream_attempt_id, |s| {
                                                AttemptSpan::record_earliest(&mut s.first_complete_action_ms, ms);
                                            });
                                        }
                                        let _ = stream_act_tx.send(act);
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                }
            });

            // Race model turn against live user-steer interrupt, cancel, and validated streamed actions!
            let turn_started_final = input.is_final;
            let turn_started_words = input.word_count;
            let planned_for = input.clone();
            let turn_intent_gen = self.hub.intent_generation();
            let mut plan_revised = false;
            let turn_is_verify = self.live_status.read().activity == Activity::Verifying;
            // DIVE3 §3.4: Speculatively score the top pressable UIA candidate while the planner streams
            // so matching non-risky clicks clear the gate with 0ms extra analysis.
            let first_press_prefetch = last_snap
                .as_ref()
                .and_then(|s| crate::plan_guard::guess_first_press(&input.text, s));
            let asked_on = foreseen.as_ref().and_then(|plan| plan.screen.clone()).or_else(|| last_snap.clone());
            let turn_future = async {
                match foreseen {
                    Some(plan) => {
                        let _ = delta_tx.send(TurnDelta::Text(plan.rest.clone()));
                        let mut response = providers.adopt(plan.turn).await?;
                        response.raw_text = plan.rest;
                        Ok(response)
                    }
                    None => providers.send_turn(&cfg.provider, cfg.api(), &req, Some(delta_tx)).await,
                }
            };
            tokio::pin!(turn_future);

            let mut interrupted_by_steer: Option<SteerEvent> = None;
            let mut restarted_for_steer = false;
            let mut dom_changed_mid_turn = false;
            let mut streamed_batch_reports: Vec<String> = Vec::new();
            let mut last_streamed_sig: Option<String> = None;
            const MAX_STREAMED_CHAIN: usize = 4;
            let mut streamed_in_turn = 0usize;
            let mut stream_order_held = false;
            #[cfg(target_os = "linux")]
            let mut early = EarlySteps::default();
            let mut stream_guard = crate::plan_guard::WindowPinnedStreamGuard::new(
                last_snap.as_ref().map_or(0, |s| s.window.hwnd),
            );
            // Documents that come up later may hold something the model has not seen.
            let planned_on = if cfg.confirm_dialog_enabled { None } else { last_snap.clone() };
            let provider_started = Instant::now();
            let slow_turn = tokio::time::sleep(std::time::Duration::from_secs(6));
            tokio::pin!(slow_turn);
            let mut slow_shown = false;
            let turn_res = loop {
                if self.hub.is_cancelled() {
                    let cancel_t0 = Instant::now();
                    let _ = emergency_release_all_inputs();
                    exec_gate.on_cancel();
                    let bg_p = providers.clone();
                    let bg_k = cfg.provider.clone();
                    tokio::spawn(async move {
                        bg_p.cancel_inflight(&bg_k).await;
                    });
                    let ack_ms = cancel_t0.elapsed().as_millis() as u64;
                    self.traces.update_metrics(&run_id, |m| m.cancel_ack_ms = Some(ack_ms));
                    break None;
                }
                tokio::select! {
                    biased;
                    _ = self.hub.cancelled() => {
                        let cancel_t0 = Instant::now();
                        let _ = emergency_release_all_inputs();
                        exec_gate.on_cancel();
                        let bg_p = providers.clone();
                        let bg_k = cfg.provider.clone();
                        tokio::spawn(async move {
                            bg_p.cancel_inflight(&bg_k).await;
                        });
                        let ack_ms = cancel_t0.elapsed().as_millis() as u64;
                        self.traces.update_metrics(&run_id, |m| m.cancel_ack_ms = Some(ack_ms));
                        break None;
                    }
                    res = &mut turn_future => break Some(res),
                    Some(mut s_act) = stream_act_rx.recv(), if stream_enabled && pinned_hwnd.is_none() => {
                        crate::plan_guard::follow_control(&mut s_act.step, asked_on.as_ref(), last_snap.as_ref());
                        #[cfg(target_os = "linux")]
                        if !early.accepts(s_act.seq) || dom_changed_mid_turn || plan_revised {
                            continue;
                        }
                        // Never execute a later step (`seq > held`) out of order during streaming
                        // once an earlier non-speculative step in the same batch has been held
                        // (e.g. holding `click("Account menu")` #1 must NOT let `scroll` #7 run first!).
                        if s_act.seq != 9001 && stream_order_held {
                            continue;
                        }
                        #[cfg(target_os = "linux")]
                        let game_direction = directions.load(std::sync::atomic::Ordering::Acquire)
                            && s_act.is_game_direction() && early.sent.iter().all(|s| s.tool == "hotkey")
                            && !self.hub.is_paused() && steer_rx.is_empty();
                        #[cfg(not(target_os = "linux"))]
                        let game_direction = false;
                        let at_once = !cfg.confirm_dialog_enabled && input.is_final && model_ready
                            && last_snap.as_ref().is_some_and(|now| crate::guard::DocumentGuard::default()
                                .check(planned_on.as_ref(), now, &s_act.step.tool, &s_act.step.args).is_ok());
                        if s_act.is_consequential && !at_once
                            || streamed_in_turn >= MAX_STREAMED_CHAIN
                            || crate::plan_guard::against_the_goal(
                                &input.text,
                                &s_act.step,
                                last_snap.as_ref(),
                            )
                            .is_some()
                            || !game_direction && !if at_once {
                                crate::plan_guard::can_act_at_once(&s_act.step, last_snap.as_ref())
                            } else {
                                crate::plan_guard::is_safe_early_stream_action(&s_act.step, last_snap.as_ref())
                            }
                            || stream_guard.should_hold_stream_step(&s_act.step)
                        {
                            if s_act.seq != 9001 {
                                stream_order_held = true;
                            }
                            continue;
                        }
                        // Deduplicate identical consecutive streamed actions (e.g. duplicate switch_tab
                        // or a reversible nav already dispatched speculatively from the thought stream!).
                        if s_act.seq != 9001 {
                            if let Some(dk) = crate::thought_spec::reversible_nav_dedup_key(
                                &s_act.step.tool,
                                &s_act.step.args,
                            ) {
                                if thought_nav_dedup.lock().as_deref() == Some(dk.as_str()) {
                                    continue;
                                }
                            }
                        }
                        let s_sig = format!("{}:{}", s_act.step.tool, s_act.step.args);
                        if !game_direction && last_streamed_sig.as_deref() == Some(s_sig.as_str()) {
                            continue;
                        }
                        // Safe early streaming dispatch (DIVE2.md §3): executes validated complete
                        // safe navigation/discovery actions as tokens stream in, deduplicated by
                        // (run_id, plan_rev, seq) so the final full response NEVER replays them!
                        let skey = ActionKey {
                            run_id: run_id.clone(),
                            plan_revision: turn_plan_rev,
                            seq: s_act.seq,
                        };
                        #[cfg(target_os = "linux")]
                        let (ready, bound, current) = if is_mutating_desktop_tool(&s_act.step.tool) {
                            if !model_ready || (cfg.confirm_dialog_enabled && self.executor
                                .approval_label(&s_act.step.tool, &s_act.step.args, last_snap.as_ref()).is_some()) {
                                continue;
                            }
                            let Some(snap) = last_snap.as_ref() else { continue; };
                            let expected = WindowBinding {
                                hwnd: snap.window.hwnd,
                                process_name: snap.window.process_name.clone(),
                                title: snap.window.title.clone(),
                            };
                            if expected.hwnd == 0 || expected.hwnd != stream_guard.pinned_hwnd()
                                || task_record.bound_target.as_ref().filter(|t| t.valid)
                                    .is_some_and(|t| !t.to_window_binding().matches(&expected)) {
                                continue;
                            }
                            let Ok(Ok(w)) = tokio::time::timeout(
                                Duration::from_millis(150), self.executor.uia.foreground_window_info()
                            ).await else { continue; };
                            if game_direction && (!directions.load(std::sync::atomic::Ordering::Acquire)
                                || !crate::linux_gameplay::same_window(&snap.window, &w)
                                || opendive_cursor::confirm_dialog_hwnd() != 0
                                || self.hub.is_paused() || !steer_rx.is_empty()) {
                                continue;
                            }
                            let live = WindowBinding { hwnd: w.hwnd, process_name: w.process_name, title: w.title };
                            if self.hub.is_cancelled() || live.hwnd == 0 || !expected.matches(&live) {
                                continue;
                            }
                            (model_ready, Some(expected), Some(live))
                        } else {
                            // A complete read-only discovery request can establish first-turn readiness.
                            (true, None, None)
                        };
                        #[cfg(not(target_os = "linux"))]
                        let (ready, bound, current): (bool, Option<WindowBinding>, Option<WindowBinding>) = (true, None, None);
                        // D4.1 §4: Re-check intent generation right before streamed native dispatch!
                        if plan_revised
                            || exec_gate.check_intent_generation(
                                turn_intent_gen,
                                self.hub.intent_generation(),
                            ) != GateVerdict::Allow
                        {
                            continue;
                        }
                        let verdict = exec_gate.check_and_commit(&DispatchCheck {
                            key: skey,
                            action_cancel_generation: cancel_epoch,
                            current_cancel_generation: self.hub.cancel_epoch(),
                            action_dom_generation: exec_gate.dom_generation(),
                            provider_ready: ready,
                            tool: &s_act.step.tool,
                            args: &s_act.step.args,
                            bound_window: bound.as_ref(),
                            current_window: current.as_ref(),
                            consequential_authorized: at_once,
                        });
                        if verdict == GateVerdict::Allow {
                            last_streamed_sig = Some(s_sig);
                            streamed_in_turn += 1;
                            #[cfg(target_os = "linux")]
                            early.sent.push(s_act.step.clone());
                            stream_guard.note_dispatched(&s_act.step);
                            streamed_actions_count += 1;
                            if !first_dispatch_recorded {
                                first_dispatch_recorded = true;
                                let d_ms = started.elapsed().as_millis() as u64;
                                self.traces.update_metrics(&run_id, |m| { m.first_dispatch_ms.get_or_insert(d_ms); });
                                self.traces.update_attempt(&run_id, attempt_id, |s| {
                                    AttemptSpan::record_earliest(&mut s.gate_decision_ms, d_ms);
                                    AttemptSpan::record_earliest(&mut s.native_input_ms, d_ms);
                                });
                            }
                            self.traces.push_event(
                                &run_id,
                                TraceEvent::new(
                                    step,
                                    TraceEventKind::StreamAction,
                                    format!("Streamed #{} · {}", s_act.seq, s_act.step.tool),
                                    "",
                                )
                                .with_tool(&s_act.step.tool, s_act.step.args.clone()),
                            );
                            let stream_started = Instant::now();
                            let streamed = self
                                .executor
                                .execute_batch_step(
                                    &s_act.step.tool,
                                    &s_act.step.args,
                                    last_snap.as_ref(),
                                    &cfg,
                                    !game_direction,
                                    Some(self.hub.clone()),
                                    #[cfg(target_os = "linux")]
                                    game_direction,
                                )
                                .await;
                            if let Ok(mut exec) = streamed {
                                #[cfg(target_os = "linux")]
                                if exec.aborted_by_user {
                                    self.hub.request_cancel();
                                    continue;
                                }
                                #[cfg(target_os = "linux")]
                                crate::linux_gameplay::track_origin(&mut cookie_opened, &s_act.step.tool, &s_act.step.args, exec.opened_fallback);
                                track_scroll(&mut task_record, &mut exec, last_snap.as_ref(), &s_act.step.args,
                                    exec_gate.dom_generation());
                                self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::ToolResult,
                                    format!("Stream · {}", exec.summary), &exec.output).with_duration(exec.duration_ms));
                                total_actions_count += 1;
                                task_actions_taken += 1;
                                observation.note(&exec, &s_act.step.args);
                                #[cfg(target_os = "linux")]
                                if !exec.aborted_by_user {
                                    let changed = exec.new_snapshot.as_ref().zip(last_snap.as_ref())
                                        .is_some_and(|(new, old)| new.diff_from(old).is_some());
                                    if progress.observe_linux(&s_act.step, &mut exec, changed) {
                                        repeat_count = 0;
                                        escalation.record_progress();
                                    }
                                }
                                #[cfg(not(target_os = "linux"))]
                                progress.observe(&s_act.step, exec.observed_effect);
                                exec_total_ms += exec.duration_ms;
                                observation_wait_ms += exec.observation_ms;
                                full_uia_count += exec.uia_full_snapshots;
                                if exec.cv_checked {
                                    local_cv_checks += 1;
                                }
                                if is_mutating_desktop_tool(&exec.tool) {
                                    verification_state = if exec.observed_effect { VerificationState::Verified }
                                        else { VerificationState::Executed };
                                    model_executed_actions += 1;
                                }
                                if is_non_nav_interaction_tool(&exec.tool) {
                                    non_nav_actions_executed += 1;
                                }
                                if matches!(exec.tool.as_str(), "annotate_screen" | "highlight") {
                                    annotation_succeeded = true;
                                }
                                if exec.observed_effect && !first_effect_recorded {
                                    first_effect_recorded = true;
                                    let e_ms = started.elapsed().as_millis() as u64;
                                    self.traces.update_metrics(&run_id, |m| { m.first_effect_ms.get_or_insert(e_ms); });
                                    self.traces.update_attempt(&run_id, attempt_id, |s| {
                                        AttemptSpan::record_earliest(&mut s.first_effect_ms, e_ms);
                                    });
                                }
                                streamed_batch_reports.push(format!("- {}: {}", exec.tool, exec.output));
                                task_record.record_effect(step, &exec.tool, &exec.summary, VerificationState::Executed);
                                if let Some(s) = exec.new_snapshot {
                                    self.record_snapshot_visit(&s);
                                    exec_gate.note_dom_refreshed();
                                    stream_guard.on_fresh_observation(s.window.hwnd);
                                    let url = s.nodes.iter().find(|n| n.role == "doc").and_then(|n| n.value.as_deref());
                                    task_record.observe_live_context(s.window.hwnd, None, url, Some(&s.window.title), None);
                                    last_snap = Some(s);
                                }
                            } else if let Err(err) = streamed {
                                #[cfg(target_os = "linux")]
                                {
                                    early.failed = true;
                                    progress.input_failed(&s_act.step.tool);
                                }
                                self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::Error,
                                    "Stream action failed", err.to_string())
                                    .with_duration(stream_started.elapsed().as_millis() as u64));
                                streamed_batch_reports.push(format!("- {} failed: {err}. Refresh before retrying.", s_act.step.tool));
                                plan_revised = true;
                            }
                        }
                    }
                    _ = &mut slow_turn, if !slow_shown => {
                        slow_shown = true;
                        let net = if cfg.network_health_monitoring {
                            providers.network_monitor().probe(false).await
                        } else {
                            providers.network_monitor().snapshot()
                        };
                        let slow_msg = diagnose_slow_turn(
                            provider_started.elapsed().as_millis() as u64,
                            &model_label,
                            &net,
                        );
                        let mut status = self.live_status.write();
                        status.network_badge = net.notch_badge();
                        status.network_prompt = net.user_prompt();
                        status.status_text = slow_msg.clone();
                        status.thinking_text = slow_msg;
                    }
                    ev_res = steer_rx.recv() => {
                        if self.hub.is_cancelled() {
                            let _ = tokio::time::timeout(
                                std::time::Duration::from_millis(800),
                                providers.cancel_inflight(&cfg.provider),
                            )
                            .await;
                            break None;
                        }
                        if let Ok(ev) = ev_res {
                            if ev.is_user_intent() {
                                if agenda::is_stale_revision(&input, &ev) {
                                    continue;
                                }
                                // D4.2: Standalone courtesy phrases ("Thank you.", "Nice") never
                                // interrupt, append to the goal, or restart an active planner turn
                                // unless an open draft slot is explicitly awaiting dictated text!
                                if agenda::is_standalone_acknowledgment(&ev.text)
                                    && !task_record.draft.as_ref().is_some_and(|d| d.awaiting_body)
                                {
                                    continue;
                                }
                                // Repeating the same pending intent (e.g. "my profile" 4 times while
                                // the link is still pending) reuses the active in-flight turn!
                                if agenda::is_same_pending_intent(&input.text, &ev.text)
                                    && ev.utterance != input.utterance
                                {
                                    continue;
                                }
                                #[cfg(target_os = "linux")]
                                let unchanged_end = {
                                    let was_final = input.is_final;
                                    let end = consume_unchanged_end(&mut input, &ev);
                                    if end && (was_final || !input.is_final) {
                                        continue;
                                    }
                                    end
                                };
                                #[cfg(not(target_os = "linux"))]
                                let unchanged_end = false;
                                let correction = !unchanged_end && is_explicit_correction(&ev.text);
                                let same_session = ev.session.is_some() && ev.session == input.session;
                                if let Some(change) = agenda::route(&input, &ev) {
                                    // D4.1 §4: Publish latest intent generation BEFORE awaiting provider cancel!
                                    self.hub.bump_intent_generation();
                                    transition = Some(change);
                                    let _ = tokio::time::timeout(std::time::Duration::from_millis(800),
                                        providers.cancel_inflight(&cfg.provider)).await;
                                    break None;
                                }
                                let revised_now = agenda::revises_plan(&planned_for, &ev);
                                if revised_now || correction {
                                    self.hub.bump_intent_generation();
                                }
                                plan_revised |= revised_now;
                                // An end marker can unlock a final-only local command. It
                                // must never invalidate a usable answer or replay a tool.
                                if !unchanged_end {
                                    self.apply_steer_event(&run_id, step, &ev, &mut input, &mut committed_prefix, &mut steer_notes);
                                    interrupted_by_steer = Some(input.clone());
                                }
                                // Streamed actions already ran, so keep this turn and its reports.
                                let restart_for_revision = plan_revised && streamed_batch_reports.is_empty();
                                let obsolete_tiny_partial = !turn_started_final
                                    && turn_started_words <= 5
                                    && ev.is_final
                                    && input.word_count >= turn_started_words + 4;
                                // If the updated utterance now matches an instant <20ms local fast-path
                                // (e.g. "But can you open LinkedIn" / "Cool so can you go to chess.com")
                                // before Turn 1 has executed anything, preempt the slow LLM call immediately!
                                let preempt_for_local = last_action_report.is_empty()
                                    && streamed_batch_reports.is_empty() && pinned_hwnd.is_none()
                                    && (crate::local::early_launch(&input, Some(&self.executor.apps)).is_some()
                                        || (input.is_final
                                            && (crate::local::location_query(&input.text).is_some()
                                                || last_snap.as_ref().is_some_and(|s| {
                                                    crate::local::latest_video_insights(&input.text, s).is_some()
                                                }))))
                                    // More to open came along. It should not wait for this reply.
                                    || (cfg.think_ahead && stream_early && by_voice && streamed_batch_reports.is_empty() && pinned_hwnd.is_none()
                                        && !continuous_mode && !cfg.controller_observation_mode && ProviderEngine::can_think_ahead(&cfg.provider)
                                        && crate::scout::scout(&input.text, input.is_final, Some(&self.executor.apps)).steps.iter()
                                            .any(|s| !scouted.contains(s)));
                                if correction || restart_for_revision || obsolete_tiny_partial || preempt_for_local || (!ev.extends(&input) && !same_session && ev.text_changed) {
                                    // Publish generation before awaiting cancel so queued streamed actions fail!
                                    self.hub.bump_intent_generation();
                                    let _ = tokio::time::timeout(
                                        std::time::Duration::from_millis(800),
                                        providers.cancel_inflight(&cfg.provider),
                                    )
                                    .await;
                                    restarted_for_steer = true;
                                    break None;
                                }
                                // Continuous speech or multi-clause follow-up in the same mic session:
                                // let the current plan finish and execute progressive steps immediately!
                                continue;
                            } else if ev.source == SteerSource::DomChange {
                                dom_changed_mid_turn = true;
                                self.traces.push_event(
                                    &run_id,
                                    TraceEvent::new(step, TraceEventKind::DomChangeSteer, "DOM Changed (mid-turn)", &ev.text),
                                );
                            }
                        }
                    }
                }
            };
            stream_watcher.abort();
            if let Some(note) = providers.take_handover() {
                self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::StatusUpdate,
                    format!("Another model took over from {}", req.model), note));
            }
            if transition.is_some() { continue; }

            if restarted_for_steer && !self.hub.is_cancelled() {
                #[cfg(target_os = "linux")]
                if !streamed_batch_reports.is_empty() {
                    last_action_report = streamed_batch_reports.join("\n");
                }
                if let Some(st_ev) = interrupted_by_steer.take() {
                    recovery_note = format!(
                        "User updated goal mid-flight to: \"{}\". Act immediately on this updated goal.",
                        st_ev.text
                    );
                }
                continue;
            }

            if self.hub.is_cancelled() {
                final_summary = "Cancelled by user.".into();
                self.traces.push_event(
                    &run_id,
                    TraceEvent::new(step, TraceEventKind::RunCancelled, "Run Cancelled", &final_summary),
                );
                break;
            }

            let resp = match turn_res {
                Some(Ok(mut r)) => {
                    image_dedup = next_images;
                    view_baseline.commit_delivered(requested_view);
                    r.elapsed_ms = provider_started.elapsed().as_millis() as u64;
                    if turn_is_verify {
                        verify_total_ms += r.elapsed_ms;
                    }
                    // Clear stale network warning once a real provider turn succeeds cleanly
                    {
                        let mut st = self.live_status.write();
                        st.network_badge = None;
                        st.network_prompt = None;
                    }
                    r
                }
                Some(Err(e)) => {
                    let error = format!("{e:#}");
                    let net = if cfg.network_health_monitoring {
                        providers.network_monitor().probe(true).await
                    } else {
                        providers.network_monitor().snapshot()
                    };
                    let (diag, msg) = diagnose_provider_error(
                        &error,
                        &model_label,
                        cfg.provider.display_name(),
                        &net,
                    );
                    if matches!(
                        diag,
                        FailureDiagnosis::QuotaExceeded
                            | FailureDiagnosis::AuthRequired
                            | FailureDiagnosis::InvalidModel
                    ) {
                        providers.invalidate_readiness(&cfg.provider);
                    }
                    // Only restart an untouched first turn. Re-enter planning to drain
                    // new speech and rebuild the request, never replay a committed tool.
                    if cfg.network_health_monitoring && retry_initial_turn(
                        &diag, offline_attempts, round, local_actions_count + streamed_actions_count,
                    ) {
                        offline_attempts += 1;
                        providers.invalidate_readiness(&cfg.provider);
                        model_ready = false;
                        self.retry_offline(offline_attempts, &run_id, step).await;
                        if pinned_hwnd.is_none() { last_snap = None; }
                        round -= 1;
                        continue 'planning;
                    }
                    // The rest of the sentence may need no model at all, so hear it out before giving up.
                    if !input.is_final && input.source == SteerSource::VoicePartial
                        && streamed_actions_count == 0 && total_actions_count == actions_before + chain_done.len()
                    {
                        match await_pending_speech_or_cancel(steer_rx, &input, &self.hub, Duration::from_secs(4)).await {
                            PendingSpeechWake::Cancelled => continue 'planning,
                            PendingSpeechWake::Event(ev) => {
                                if !agenda::is_stale_revision(&input, &ev) {
                                    if let Some(change) = agenda::route(&input, &ev) {
                                        self.hub.bump_intent_generation();
                                        transition = Some(change);
                                        continue 'planning;
                                    }
                                    self.apply_steer_event(&run_id, step, &ev, &mut input, &mut committed_prefix, &mut steer_notes);
                                }
                                round -= 1;
                                continue 'planning;
                            }
                            PendingSpeechWake::LostStream => {}
                        }
                    }
                    provider_blocked = matches!(diag, FailureDiagnosis::QuotaExceeded);
                    {
                        let mut st = self.live_status.write();
                        st.network_badge = net.notch_badge();
                        st.network_prompt = net.user_prompt();
                    }
                    self.traces.push_event(
                        &run_id,
                        TraceEvent::new(step, TraceEventKind::Error, "Provider Error", &msg)
                            .with_duration(provider_started.elapsed().as_millis() as u64),
                    );
                    final_summary = msg;
                    break;
                }
                None => break,
            };

            if !resp.thoughts.trim().is_empty() {

                self.traces.push_event(
                    &run_id,
                    TraceEvent::new(
                        step,
                        TraceEventKind::ModelThought,
                        format!("Model Reasoning ({}ms)", resp.elapsed_ms),
                        resp.thoughts.trim(),
                    )
                    .with_duration(resp.elapsed_ms),
                );
            }

            let decision = match extract_decision(&resp.raw_text)
                .or_else(|e| plain_answer(&input.text, &resp.raw_text).filter(|_| streamed_batch_reports.is_empty()
                    && provider_limit(&resp.raw_text, cfg.provider.display_name()).is_none())
                    .map(|summary| AgentDecision::Done { thought: None, summary, quiet: false }).ok_or(e))
            {
                Ok(d) => {
                    model_ready = true;
                    providers.mark_ready(
                        &cfg.provider,
                        cfg.api(),
                        &cfg.model,
                        cfg.reasoning_effort,
                        cfg.codex_fast_enabled(),
                        resp.elapsed_ms,
                    );
                    parse_failures = 0;
                    d
                }
                Err(e) => {
                    // ACP can return a quota warning as a successful text completion.
                    if let Some(msg) = provider_limit(&resp.raw_text, cfg.provider.display_name()) {
                        provider_blocked = true;
                        providers.invalidate_readiness(&cfg.provider);
                        self.traces.push_event(&run_id, TraceEvent::new(
                            step, TraceEventKind::Error, "Provider limit", &msg,
                        ).with_duration(resp.elapsed_ms));
                        final_summary = msg;
                        break;
                    }
                    // The question about finished parts belonged to a plan made while the user was speaking.
                    if resp.raw_text.trim_start().starts_with("{\"finished\"") && !resp.raw_text.contains("\"steps\"") && streamed_batch_reports.is_empty() && !answered_for_draft {
                        answered_for_draft = true;
                        recovery_note = "The question about finished parts is over. The user has finished speaking. Now carry out the goal with {\"steps\":[...]}.".into();
                        continue;
                    }
                    parse_failures += 1;
                    escalation.record_stuck(strong_model);
                    if parse_failures >= 2 {
                        final_summary = format!("{} returned two unreadable plans. Try again or switch models.", cfg.provider.display_name());
                        self.traces.push_event(&run_id, TraceEvent::new(
                            step, TraceEventKind::Error, "Invalid model response", &final_summary,
                        ).with_duration(resp.elapsed_ms));
                        break;
                    }
                    self.traces.push_event(
                        &run_id,
                        TraceEvent::new(
                            step,
                            TraceEventKind::Error,
                            "Parse Recovery",
                            format!("{e}\nRaw output:\n{}", resp.raw_text),
                        )
                        .with_duration(resp.elapsed_ms),
                    );
                    if !streamed_batch_reports.is_empty() {
                        // D4.5 §3: Preserve already-executed streamed steps on parse failure
                        // and recover ONLY for unexecuted remainder from fresh state!
                        last_action_report = streamed_batch_reports.join("\n");
                        recovery_note = format!(
                            "Your last streamed response became malformed after {} safe step(s) already ran. Do NOT repeat them; continue from the current screen with ONE valid JSON object.",
                            streamed_batch_reports.len()
                        );
                    } else {
                        recovery_note =
                            "Your last response was not valid JSON. Reply ONLY with {\"tool\":\"...\",\"args\":{...}} or {\"done\":\"...\"}."
                                .into();
                    }
                    continue;
                }
            };

            #[cfg(target_os = "linux")]
            if !early.agrees(&decision) {
                last_action_report = streamed_batch_reports.join("\n");
                recovery_note = "An early step failed or the completed plan changed. Verify the current screen before continuing. Do not repeat completed actions.".into();
                continue 'planning;
            }

            // A CLI may mistake the absence of an in-process canvas for a missing
            // renderer. Recover once, without repeating any already executed action.
            if paint_plan && verify_passes == 0 && !reminded_renderer
                && matches!(&decision, AgentDecision::Done { summary, .. } if missing_draw_tool(summary)) {
                reminded_renderer = true;
                recovery_note = "Return JSON coordinates for the external Rust renderer. The renderer accepts draw_strokes directly. No local tool invocation is needed.".into();
                self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::StatusUpdate,
                    "Requesting drawing geometry", &recovery_note));
                continue;
            }
            // Tool counts cover the entire run, including paused tasks. They
            // cannot determine whether this particular utterance needs a reply.
            #[cfg(target_os = "linux")]
            if matches!(decision, AgentDecision::Ignore)
                || matches!(&decision, AgentDecision::Done { summary, .. }
                    if silent_voice_reply(summary, spoken))
            {
                if !spoken {
                    final_summary = "No response received for the typed request.".into();
                    break;
                }
                silent = true;
                final_success = true;
                final_quiet = true;
                final_summary.clear();
                if !pending.is_empty() {
                    transition = Some(Change::Discard);
                    continue 'planning;
                }
                break;
            }
            match decision {
                #[cfg(target_os = "linux")]
                AgentDecision::Ignore => unreachable!("handled before dispatch"),
                AgentDecision::Done { thought, summary, quiet } => {
                    if let Some(th) = thought {
                        self.traces.push_event(
                            &run_id,
                            TraceEvent::new(step, TraceEventKind::ModelThought, "Plan Thought", th),
                        );
                    }
                    // Reject empty/ellipsis placeholder done responses (e.g. model echoing "...")
                    // so they NEVER pollute session history or skip requested actions!
                    if is_placeholder_done(&summary) {
                        self.traces.push_event(
                            &run_id,
                            TraceEvent::new(
                                step,
                                TraceEventKind::StatusUpdate,
                                "Rejected placeholder done",
                                format!("Raw: {}", resp.raw_text.chars().take(240).collect::<String>()),
                            ),
                        );
                        recovery_note = format!(
                            "Invalid placeholder summary '{}'. You MUST execute the remaining tool actions for goal \"{}\" (e.g. snippet, switch_tab, click, type_text) and only return a real verified summary once ALL parts of the goal are finished.",
                            summary.trim(),
                            input.text
                        );
                        continue;
                    }
                    // Reject unverified "Highlighted ..." claims when the user asked to highlight/annotate
                    // and `annotate_screen` was NOT actually executed in this task!
                    if !annotation_succeeded
                        && !reminded_annotate
                        && crate::plan_guard::goal_is_highlight_only(&input.text)
                    {
                        reminded_annotate = true;
                        self.traces.push_event(
                            &run_id,
                            TraceEvent::new(
                                step,
                                TraceEventKind::StatusUpdate,
                                "Rejected unexecuted highlight claim",
                                format!("Summary claimed '{}' without calling annotate_screen.", summary.trim()),
                            ),
                        );
                        recovery_note = format!(
                            "[VERIFY]: You have NOT called `annotate_screen` yet for \"{}\"! NEVER claim to have highlighted something without drawing it. Call `annotate_screen` on the matching UIA `id` (or take a `screenshot` first if not in UIA) right now.",
                            input.text
                        );
                        continue;
                    }
                    // Reject premature "checkmate/won" claims on Chess.com/Lichess when the live
                    // DOM still shows an active game (no Rematch / Checkmate / Game Over popup)!
                    if !is_clarification_or_incomplete(&summary)
                        && last_snap
                            .as_ref()
                            .is_some_and(|s| should_reject_premature_chess_done(s, &input.text))
                    {
                        self.traces.push_event(
                            &run_id,
                            TraceEvent::new(
                                step,
                                TraceEventKind::StatusUpdate,
                                "Rejected premature chess done",
                                &summary,
                            ),
                        );
                        recovery_note = "[GAME NOT OVER]: The Chess game is STILL ACTIVE (no Rematch / Checkmate / Game Over popup in DOM yet)! Do NOT claim checkmate early — inspect the live board image & move list and play your next move IMMEDIATELY!".into();
                        continue;
                    }
                    // If a new user voice/text steer arrived during this turn, don't finish early!
                    if let Some(st_ev) = interrupted_by_steer.take() {
                        recovery_note = format!(
                            "User just added more instruction mid-flight: \"{}\". Continue fulfilling the updated goal.",
                            st_ev.text
                        );
                        continue;
                    }
                    // D4.2: Replace the fixed 900ms partial-completion sleep with an event-driven
                    // pending-speech wait woken immediately by new text, UtteranceEnd, Stop, or a
                    // bounded lost-stream timeout (marking lost streams explicitly as Incomplete!).
                    if !input.is_final {
                        match await_pending_speech_or_cancel(
                            steer_rx,
                            &input,
                            &self.hub,
                            std::time::Duration::from_millis(1500),
                        )
                        .await
                        {
                            PendingSpeechWake::Cancelled => {
                                final_summary = "Cancelled by user.".into();
                                break;
                            }
                            PendingSpeechWake::Event(ev) => {
                                if !agenda::is_stale_revision(&input, &ev) {
                                    if let Some(change) = agenda::route(&input, &ev) {
                                        self.hub.bump_intent_generation();
                                        transition = Some(change);
                                        continue 'planning;
                                    }
                                    let was_unchanged_end = is_unchanged_end(&ev);
                                    self.apply_steer_event(
                                        &run_id,
                                        step,
                                        &ev,
                                        &mut input,
                                        &mut committed_prefix,
                                        &mut steer_notes,
                                    );
                                    if !was_unchanged_end {
                                        recovery_note = format!(
                                            "User finished speaking: \"{}\". Continue fulfilling the full goal.",
                                            input.text
                                        );
                                        continue;
                                    }
                                }
                            }
                            PendingSpeechWake::LostStream => {
                                self.traces.finish_attempt(
                                    &run_id,
                                    attempt_id,
                                    AttemptOutcome::Incomplete,
                                    started.elapsed().as_millis() as u64,
                                    Some("speech stream ended without final transcript".into()),
                                );
                                self.traces.push_event(
                                    &run_id,
                                    TraceEvent::new(
                                        step,
                                        TraceEventKind::StatusUpdate,
                                        "Lost speech stream",
                                        "Marked pending partial speech as incomplete after timeout.",
                                    ),
                                );
                            }
                        }
                    }
                    // In continuous "until I say stop" mode, keep monitoring passively instead of
                    // ending early (unless the model genuinely needs clarification from the user!).
                    if continuous_mode
                        && !self.hub.is_cancelled()
                        && !is_clarification_or_incomplete(&summary)
                    {
                        self.traces.push_event(
                            &run_id,
                            TraceEvent::new(
                                step,
                                TraceEventKind::StatusUpdate,
                                "Continuous mode active · watching for next reply",
                                &summary,
                            ),
                        );
                        {
                            let mut st = self.live_status.write();
                            st.publish_reply(&summary);
                            st.begin_tool("watch_dom", &serde_json::Value::Null);
                        }
                        let args = serde_json::json!({"ms": 15000, "until_change": true});
                        let watched = tokio::select! {
                            biased;
                            _ = self.hub.cancelled() => continue,
                            Some(ev) = next_user_intent(steer_rx, &input) => {
                                transition = agenda::route(&input, &ev);
                                if transition.is_none() {
                                    self.apply_steer_event(&run_id, step, &ev, &mut input, &mut committed_prefix, &mut steer_notes);
                                }
                                continue;
                            }
                            result = self.executor.execute_observed("wait", &args, last_snap.as_ref(), &cfg,
                                true, Some(self.hub.clone())) => result,
                        };
                        if let Ok(exec) = watched {
                            last_action_report = exec.output;
                            if let Some(s) = exec.new_snapshot {
                                last_snap = Some(s);
                            }
                            if exec.aborted_by_user || self.hub.is_cancelled() {
                                final_summary = "Stopped by user.".into();
                                break;
                            }
                        }
                        recovery_note = "Continuous mode is still active until the user says stop. Check the latest messages/screen and continue replying or call wait({\"ms\":15000,\"until_change\":true}) if still waiting.".into();
                        continue;
                    }
                    if needs_visual_verify
                        && verify_passes < MAX_VISUAL_VERIFY_PASSES
                        && !self.hub.is_cancelled()
                        && !is_clarification_or_incomplete(&summary)
                    {
                        self.live_status.write().activity = Activity::Verifying;
                        verify_passes += 1;
                        needs_visual_verify = false;
                        if let Some(ref c) = self.executor.cursor {
                            c.hide();
                        }
                        tokio::time::sleep(std::time::Duration::from_millis(120)).await;
                        if let Some((img, w, h, enc_ms, note, detail)) =
                            capture_visual_verify_frame(verify_passes, MAX_VISUAL_VERIFY_PASSES)
                        {
                            let encoded = img.base64_data.len() as u64;
                            self.traces.record_image_telemetry(
                                &run_id,
                                ImageTelemetry {
                                    source: ImageSourceKind::AutoVisualVerify,
                                    step,
                                    width: w,
                                    height: h,
                                    encoded_bytes: encoded,
                                    request_bytes: None,
                                    hash_fnv64: fnv1a_64(img.base64_data.as_bytes()),
                                    encode_ms: enc_ms,
                                    provider_delivered: false,
                                    monotonic_ms: Some(started.elapsed().as_millis() as u64),
                                },
                            );
                            pending_images.clear();
                            pending_images.push(img);
                            verification_frame = true;
                            recovery_note = note;
                            self.set_status_text(format!(
                                "Step {} · Visual verify ({}/{})",
                                step, verify_passes, MAX_VISUAL_VERIFY_PASSES
                            ));
                            self.traces.push_event(
                                &run_id,
                                TraceEvent::new(
                                    step,
                                    TraceEventKind::StatusUpdate,
                                    format!(
                                        "Visual Verify (360p · {}/{})",
                                        verify_passes, MAX_VISUAL_VERIFY_PASSES
                                    ),
                                    detail,
                                ),
                            );
                            continue;
                        }
                    }
                    if input.is_final && sent_back < 2 && !self.hub.is_cancelled() && gives_up(&input.text, &summary) {
                        sent_back += 1;
                        recovery_note = GO_ON.into();
                        self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::LocalDecision, "Not finished, going on", &summary));
                        continue;
                    }
                    if model_executed_actions == 0
                        && unexecuted_done_rejects == 0
                        && !self.hub.is_cancelled()
                        && should_reject_unexecuted_done(&input.text, &summary)
                    {
                        unexecuted_done_rejects += 1;
                        recovery_note = "You have NOT executed any UI actions yet (0 clicks/scrolls/pastes/edits ran). NEVER claim actions were completed without calling the tools first — emit the actual tool calls for the user's goal now!".into();
                        self.traces.push_event(
                            &run_id,
                            TraceEvent::new(
                                step,
                                TraceEventKind::LocalDecision,
                                "Rejected 0-action hallucinated done",
                                &recovery_note,
                            ),
                        );
                        continue;
                    }
                    if non_nav_actions_executed == 0
                        && (model_executed_actions > 0 || local_actions_count > 0)
                        && premature_done_rejects == 0
                        && !self.hub.is_cancelled()
                        && should_reject_nav_only_done(&input.text, &summary)
                    {
                        premature_done_rejects += 1;
                        recovery_note = "[PREMATURE DONE REJECTED]: You only navigated/opened the page so far — the remaining user actions (typing, clicking, scrolling, highlighting, drawing, or dragging) have NOT executed yet! Execute them on the live screen now before calling done.".into();
                        self.traces.push_event(
                            &run_id,
                            TraceEvent::new(
                                step,
                                TraceEventKind::LocalDecision,
                                "Rejected nav-only premature done",
                                &recovery_note,
                            ),
                        );
                        continue;
                    }
                    if !annotation_succeeded
                        && premature_done_rejects < 2
                        && !self.hub.is_cancelled()
                        && should_reject_missing_highlight_done(&input.text, &summary)
                    {
                        premature_done_rejects += 1;
                        recovery_note = "[HIGHLIGHT NOT DRAWN YET]: The user explicitly asked to highlight/annotate on screen, and no `annotate_screen` call has succeeded yet! Call `annotate_screen` with an actual UIA `id`/`name` or converted screen coordinates `(x,y,width,height)` inside `WIN` bounds now before calling done.".into();
                        self.traces.push_event(
                            &run_id,
                            TraceEvent::new(
                                step,
                                TraceEventKind::LocalDecision,
                                "Rejected done before successful annotate_screen",
                                &recovery_note,
                            ),
                        );
                        continue;
                    }
                    // Anti-false-"not on screen" check: before letting the model claim a requested
                    // document/file/control is missing when it only saw truncated UIA text, grab ONE
                    // fast ~35ms 360p Set-of-Mark screenshot + deep 160-node UIA scan to verify visually!
                    if missing_visual_checks == 0
                        && !saw_visual_on_last_turn
                        && pinned_hwnd.is_none()
                        && !self.hub.is_cancelled()
                        && should_visually_verify_missing_claim(&summary)
                    {
                        missing_visual_checks += 1;
                        #[cfg(target_os = "linux")]
                        if let Some(c) = &self.executor.cursor { c.hide(); }
                        if let Ok(deep) = self.executor.uia.snapshot_foreground(160).await {
                            last_snap = Some(deep);
                        }
                        let cands = last_snap
                            .as_ref()
                            .map(crate::numbers::build_som_candidates)
                            .unwrap_or_default();
                        let cap_t0 = Instant::now();
                        if let Ok((shot, applied)) = opendive_cursor::capture_screenshot_with_som(
                            opendive_cursor::ScreenResolution::P360,
                            opendive_cursor::ScreenshotScope::Window,
                            &[],
                            &cands,
                        ) {
                            let enc_ms = cap_t0.elapsed().as_millis() as u64;
                            let legend = if !applied.is_empty() {
                                if let Some(ref s) = last_snap {
                                    self.executor.numbers.set(s.window.hwnd, applied.clone());
                                }
                                format!(" {}", opendive_cursor::format_som_legend(&applied))
                            } else {
                                String::new()
                            };
                            let encoded = shot.base64_data.len() as u64;
                            self.traces.record_image_telemetry(
                                &run_id,
                                ImageTelemetry {
                                    source: ImageSourceKind::MissingVisualCheck,
                                    step,
                                    width: shot.img_width,
                                    height: shot.img_height,
                                    encoded_bytes: encoded,
                                    request_bytes: None,
                                    hash_fnv64: fnv1a_64(shot.base64_data.as_bytes()),
                                    encode_ms: enc_ms,
                                    provider_delivered: false,
                                    monotonic_ms: Some(started.elapsed().as_millis() as u64),
                                },
                            );
                            pending_images.clear();
                            pending_images.push(ChatImage {
                                mime_type: shot.mime_type,
                                base64_data: shot.base64_data,
                            });
                            recovery_note = format!(
                                "[VISUAL CHECK BEFORE CLAIMING MISSING]: You claimed a requested document or control was not on screen without checking the live pixels. Inspect this 360p screenshot ({}x{}, origin=({},{}), orig={}x{}) and the refreshed 160-node DOM{}. If the item IS visible on screen, click/download it now using its UIA id, Set-of-Mark number, or exact coordinates!",
                                shot.img_width,
                                shot.img_height,
                                shot.orig_left,
                                shot.orig_top,
                                shot.orig_width,
                                shot.orig_height,
                                legend
                            );
                            self.traces.push_event(
                                &run_id,
                                TraceEvent::new(
                                    step,
                                    TraceEventKind::LocalDecision,
                                    "Visual check before accepting 'not on screen'",
                                    format!("Attached 360p SoM screenshot ({}KB) + 160-node deep UIA refresh", (shot.size_bytes + 512) / 1024),
                                ),
                            );
                            continue;
                        }
                    }
                    final_success = !is_clarification_or_incomplete(&summary);
                    final_quiet = quiet;
                    final_summary = summary;
                    if final_success && !pending.is_empty() {
                        transition = Some(Change::Finished);
                        continue;
                    }
                    self.traces.push_event(
                        &run_id,
                        TraceEvent::new(
                            step,
                            if final_success {
                                TraceEventKind::RunCompleted
                            } else {
                                TraceEventKind::StatusUpdate
                            },
                            if final_success { "Done" } else { "Needs Input" },
                            &final_summary,
                        )
                        .with_duration(started.elapsed().as_millis() as u64),
                    );
                    break;
                }

                AgentDecision::Steps { thought, steps } if steps.is_empty() => {
                    self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::StatusUpdate,
                        "No action yet", thought.unwrap_or_default()).with_duration(resp.elapsed_ms));
                    if !input.is_final {
                        match await_pending_speech_or_cancel(
                            steer_rx,
                            &input,
                            &self.hub,
                            std::time::Duration::from_millis(1500),
                        )
                        .await
                        {
                            PendingSpeechWake::Cancelled => {
                                final_summary = "Cancelled by user.".into();
                                break;
                            }
                            PendingSpeechWake::Event(ev) => {
                                if !agenda::is_stale_revision(&input, &ev) {
                                    transition = agenda::route(&input, &ev);
                                    if transition.is_none() {
                                        self.apply_steer_event(&run_id, step, &ev, &mut input, &mut committed_prefix, &mut steer_notes);
                                    }
                                }
                            }
                            PendingSpeechWake::LostStream => {
                                input.is_final = true;
                                self.traces.finish_attempt(
                                    &run_id,
                                    attempt_id,
                                    AttemptOutcome::Incomplete,
                                    started.elapsed().as_millis() as u64,
                                    Some("speech stream timed out on empty plan".into()),
                                );
                            }
                        }
                    }
                    if input.is_final {
                        recovery_note = "Your last plan had no steps and the user has finished speaking. Act on the full goal now, or ask what they mean with {\"done\":\"...\"}.".into();
                    }
                    continue;
                }

                AgentDecision::Steps { thought, steps } => {
                    if reviewing_paint {
                        let small_stroke_fix = steps.len() == 1
                            && steps[0].tool == "draw_strokes"
                            && crate::executor::parse_draw_strokes_args(&steps[0].args)
                                .is_ok_and(|lines| {
                                    lines.len() <= 5
                                        && lines.iter().map(Vec::len).sum::<usize>() <= 48
                                });
                        let fill_color_fix = !steps.is_empty()
                            && steps.len() <= 24
                            && steps
                                .iter()
                                .all(|s| matches!(s.tool.as_str(), "click" | "snippet" | "done"));
                        let post_export = !steps.is_empty()
                            && steps.len() <= 6
                            && steps.iter().all(|s| {
                                matches!(
                                    s.tool.as_str(),
                                    "snippet" | "hotkey" | "switch_tab" | "window_control" | "done"
                                )
                            });
                        if !post_export
                            && ((!small_stroke_fix && !fill_color_fix)
                                || verify_passes >= MAX_VISUAL_VERIFY_PASSES)
                        {
                            final_summary = "Drawing made. Verification requested another redraw, so I stopped to preserve the canvas.".into();
                            self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::Error,
                                "Prevented repeated drawing", &final_summary));
                            break;
                        }
                    }
                    if let Some(th) = thought {
                        if plans_ahead {
                            strong_plan = th.clone();
                        }
                        self.live_status.write().thinking_text = th.clone();
                        self.traces.push_event(
                            &run_id,
                            TraceEvent::new(step, TraceEventKind::ModelThought, "Plan Thought", th)
                                .with_duration(resp.elapsed_ms),
                        );
                    }

                    let mut batch_reports = streamed_batch_reports;
                    let mut aborted = false;

                    // Pre-resolve IDs against the snapshot this batch was planned on so mid-batch
                    // DOM insertions (like Calculator's Expression label) never cause ID shifts!
                    // Execute the ENTIRE planned step sequence through to completion without any
                    // arbitrary step cap (like a coding agent completing the full edit, then verifying once).
                    let pre_batch_snap = last_snap.clone();
                    let mut document_guard = crate::guard::DocumentGuard::default();
                    #[cfg(target_os = "linux")]
                    let rewrite_allowed = early.sent.is_empty();
                    #[cfg(not(target_os = "linux"))]
                    let rewrite_allowed = true;
                    let mut batch_steps = if rewrite_allowed && pre_batch_snap.as_ref().and_then(excalidraw_canvas_hint).is_some()
                        && !steps.iter().any(|s| matches!(s.tool.as_str(),"switch_tab"|"open_url"|"focus_window"|"open_app")) {
                        crate::shapes::native(steps, &input.text)
                    } else {steps};
                    let mut deferred_premature_done: Option<String> = None;
                    if premature_done_rejects < 2 {
                        if let Some(reason) = should_strip_premature_batch_done(
                            &batch_steps,
                            &input.text,
                            non_nav_actions_executed > 0,
                        ) {
                            batch_steps.pop();
                            premature_done_rejects += 1;
                            self.traces.push_event(
                                &run_id,
                                TraceEvent::new(
                                    step,
                                    TraceEventKind::LocalDecision,
                                    "Deferred premature inline done",
                                    &reason,
                                ),
                            );
                            deferred_premature_done = Some(reason);
                        }
                    }
                    let batch_len = batch_steps.len();
                    // Don't transform outlines independently of subsequent bucket fills.
                    if batch_steps.iter().skip_while(|s| s.tool != "draw_strokes").skip(1)
                        .any(|s| matches!(s.tool.as_str(), "click" | "drag" | "draw_strokes")) {
                        paper = None;
                    }
                    let in_static_canvas = pre_batch_snap
                        .as_ref()
                        .is_some_and(|s| is_canvas_app_snap(s));
                    let in_chess_game = pre_batch_snap
                        .as_ref()
                        .is_some_and(is_chess_snap);
                    let batch_has_draw_strokes = batch_steps.iter().any(|s| s.tool == "draw_strokes");
                    let batch_needs_verify = !in_chess_game
                        && is_visual_creation_batch(&batch_steps, in_static_canvas, &input.text)
                        && verify_passes < MAX_VISUAL_VERIFY_PASSES;
                    // For short runs of unmodified keys with a requested image,
                    // the image is the observation. Moving scenes may never settle.
                    #[cfg(target_os = "linux")]
                    let key_frame_batch = !in_static_canvas && !batch_needs_verify
                        && pre_batch_snap.as_ref().is_some_and(|s| s.window.hwnd != 0
                            && s.window.is_foreground
                            && !s.nodes.iter().any(|n| n.has_focus && (n.is_protected
                                || matches!(n.role.as_str(), "edit" | "combo" | "password"))))
                        && keys_then_frame(&batch_steps);
                    #[cfg(not(target_os = "linux"))]
                    let key_frame_batch = false;
                    let step_needs_observe: Vec<bool> = (0..batch_len)
                        .map(|i| {
                            if i + 1 == batch_len {
                                true
                            } else {
                                let next = &batch_steps[i + 1];
                                if next.tool == "done" && input.is_final {
                                    // Batch terminates immediately on the next step — never waste
                                    // 450–1950ms on a CV + UIA snapshot that gets discarded!
                                    return false;
                                }
                                let curr_is_plain_sleep = batch_steps[i].tool == "wait"
                                    && !crate::executor::has_semantic_dom_watch(&batch_steps[i].args)
                                    && !batch_steps[i]
                                        .args
                                        .get("until_change")
                                        .and_then(|v| v.as_bool())
                                        .unwrap_or(false);
                                let curr_navigates = !curr_is_plain_sleep
                                    && matches!(
                                        batch_steps[i].tool.as_str(),
                                        "open_url"
                                            | "switch_tab"
                                            | "open_app"
                                            | "open_path"
                                            | "window_control"
                                            | "focus_window"
                                            | "wait"
                                            | "watch_dom"
                                            | "inspect"
                                    );
                                // Inside Paint/Excalidraw/Figma/Blender, toolbar buttons stay fixed
                                // across clicks/draws — execute the entire drawing + fill batch in
                                // ONE fluid sweep and observe/verify ONCE at the end!
                                if in_static_canvas
                                    && !curr_navigates
                                    && !matches!(next.tool.as_str(), "screenshot" | "snippet")
                                {
                                    return false;
                                }
                                if !crate::plan_guard::StepExpectation::from_step(&batch_steps[i])
                                    .is_empty()
                                {
                                    return true;
                                }
                                if crate::plan_guard::is_download_or_popup_trigger(
                                    &batch_steps[i],
                                    pre_batch_snap.as_ref(),
                                ) {
                                    // Never skip post-action observation on download icons, dropdowns,
                                    // or raw browser (x,y) clicks — a Downloads flyout or layout shift
                                    // can cover or move the next click immediately!
                                    return true;
                                }
                                if crate::plan_guard::can_quick_click_next(
                                    &batch_steps[i],
                                    next,
                                    pre_batch_snap.as_ref(),
                                ) {
                                    return false;
                                }
                                let next_needs_dom = next.args.get("id").is_some()
                                    || next.args.get("one_of").is_some()
                                    || next.args.get("name").is_some()
                                    || matches!(next.tool.as_str(), "screenshot" | "snippet");
                                next_needs_dom || curr_navigates
                            }
                        })
                        .collect();

                    // Pause background DOM event snapshots while tools execute so they NEVER queue
                    // ahead of `uia.invoke`/`uia.focus`/`snapshot_foreground` on Chromium's STA thread!
                    if let Some(ref flag) = self.dom_watch_flag {
                        flag.store(false, std::sync::atomic::Ordering::SeqCst);
                    }
                    // Do NOT wrap the whole batch in BatchCursorScope: each atomic click (<2ms),
                    // scroll (<0.1ms), and Blender hotkey (~25ms) saves & restores the user's
                    // physical cursor immediately so the user keeps full independent cursor control!
                    for (idx, mut planned) in batch_steps.into_iter().enumerate() {
                        // Never replay an action that already executed incrementally during streaming!
                        let step_seq = (idx + 1) as u64;
                        let step_key = ActionKey {
                            run_id: run_id.clone(),
                            plan_revision: turn_plan_rev,
                            seq: step_seq,
                        };
                        if exec_gate.already_executed(&step_key) {
                            continue;
                        }
                        if planned.tool != "done" {
                            let cur_win = last_snap.as_ref().map(|s| WindowBinding {
                                hwnd: s.window.hwnd,
                                process_name: s.window.process_name.clone(),
                                title: s.window.title.clone(),
                            });
                            let bound_win = task_record
                                .bound_target
                                .as_ref()
                                .filter(|t| t.valid)
                                .map(|t| t.to_window_binding());
                            let verdict = if exec_gate.check_intent_generation(
                                turn_intent_gen,
                                self.hub.intent_generation(),
                            ) != GateVerdict::Allow
                            {
                                GateVerdict::RejectStaleIntentGeneration {
                                    expected: self.hub.intent_generation(),
                                    got: turn_intent_gen,
                                }
                            } else {
                                exec_gate.check_and_commit(&DispatchCheck {
                                    key: step_key,
                                    action_cancel_generation: cancel_epoch,
                                    current_cancel_generation: self.hub.cancel_epoch(),
                                    action_dom_generation: exec_gate.dom_generation(),
                                    provider_ready: model_ready,
                                    tool: &planned.tool,
                                    args: &planned.args,
                                    bound_window: bound_win.as_ref(),
                                    current_window: cur_win.as_ref(),
                                    consequential_authorized: task_record
                                        .draft
                                        .as_ref()
                                        .map_or(true, |d| !d.held_by_user),
                                })
                            };
                            match verdict {
                                GateVerdict::Allow => {
                                    // Only use speculative first_press when the page/tab has NOT
                                    // changed via an earlier streamed navigation or DOM update!
                                    if idx == 0
                                        && streamed_in_turn == 0
                                        && !dom_changed_mid_turn
                                        && planned.tool == "click"
                                    {
                                        if let Some(ref pf) = first_press_prefetch {
                                            let id_hit = planned.args.get("id").and_then(|v| v.as_str()) == Some(pf.element_id.as_str());
                                            let name_hit = planned.args.get("name").and_then(|v| v.as_str())
                                                .is_some_and(|n| n.eq_ignore_ascii_case(&pf.name));
                                            if (id_hit || name_hit) && !pf.is_consequential && !pf.is_protected {
                                                self.traces.push_event(
                                                    &run_id,
                                                    TraceEvent::new(
                                                        step,
                                                        TraceEventKind::LocalDecision,
                                                        "Speculative first_press hit (0ms gate)",
                                                        format!("Matched prefetched safe target {} \"{}\"", pf.element_id, pf.name),
                                                    ),
                                                );
                                            }
                                        }
                                    }
                                }
                                GateVerdict::RejectStaleGeneration { .. }
                                | GateVerdict::RejectStaleIntentGeneration { .. } => {
                                    aborted = true;
                                    break;
                                }
                                GateVerdict::RejectDuplicate(_) => continue,
                                GateVerdict::HoldNavigationBarrier { reason }
                                | GateVerdict::HoldAuthorizationRequired { reason }
                                | GateVerdict::HoldUncertainDelivery { reason } => {
                                    recovery_note = reason;
                                    break;
                                }
                                GateVerdict::RejectWindowChanged { expected, actual } => {
                                    recovery_note = format!(
                                        "Active window changed from '{}' to '{}'; inspect current screen before acting.",
                                        expected, actual
                                    );
                                    break;
                                }
                                GateVerdict::HoldReadinessUnknown => {
                                    aborted = true;
                                    break;
                                }
                            }
                        }
                        let mut hard_redirect = false;
                        while let Ok(ev) = steer_rx.try_recv() {
                            if ev.is_user_intent() {
                                if agenda::is_stale_revision(&input, &ev) {
                                    continue;
                                }
                                // D4.2: Standalone courtesy phrases ("Thank you.", "Nice") never
                                // interrupt, append to the goal, or restart an active planner turn
                                // unless an open draft slot is explicitly awaiting dictated text!
                                if agenda::is_standalone_acknowledgment(&ev.text)
                                    && !task_record.draft.as_ref().is_some_and(|d| d.awaiting_body)
                                {
                                    continue;
                                }
                                // Repeating the same pending intent (e.g. "my profile" 4 times while
                                // the link is still pending) reuses the active in-flight turn!
                                if agenda::is_same_pending_intent(&input.text, &ev.text)
                                    && ev.utterance != input.utterance
                                {
                                    continue;
                                }
                                #[cfg(target_os = "linux")]
                                if consume_unchanged_end(&mut input, &ev) {
                                    continue;
                                }
                                if is_explicit_correction(&ev.text) {
                                    hard_redirect = true;
                                    self.hub.bump_intent_generation();
                                }
                                if let Some(change) = agenda::route(&input, &ev) {
                                    self.hub.bump_intent_generation();
                                    transition = Some(change);
                                    continue 'planning;
                                }
                                let revised_now = agenda::revises_plan(&planned_for, &ev);
                                if revised_now {
                                    self.hub.bump_intent_generation();
                                }
                                plan_revised |= revised_now;
                                self.apply_steer_event(&run_id, step, &ev, &mut input, &mut committed_prefix, &mut steer_notes);
                                interrupted_by_steer = Some(input.clone());
                            }
                        }
                        if hard_redirect {
                            break;
                        }
                        if plan_revised {
                            recovery_note = format!(
                                "The user changed the request, so the last {} planned steps were not run. Updated goal: \"{}\". Plan again from the current screen, without repeating finished steps.",
                                batch_len - idx, input.text
                            );
                            // Queued steps may have skipped observation, so look again before planning.
                            if pinned_hwnd.is_none() { last_snap = None; }
                            break;
                        }
                        if interrupted_by_steer.is_some() || !input.is_final {
                            // Never type unstable half-heard ASR text mid-sentence into diagram boxes
                            // or compositors! Wait briefly for speech to finalize before typing labels.
                            if !input.is_final
                                && planned.tool == "type_text"
                                && last_snap.as_ref().is_some_and(is_canvas_app_snap)
                            {
                                if let Ok(Ok(ev)) = tokio::time::timeout(
                                    std::time::Duration::from_millis(450),
                                    steer_rx.recv(),
                                )
                                .await
                                {
                                    if ev.is_user_intent() {
                                        if let Some(change) = agenda::route(&input, &ev) {
                                            transition = Some(change);
                                            continue 'planning;
                                        }
                                        self.apply_steer_event(&run_id, step, &ev, &mut input, &mut committed_prefix, &mut steer_notes);
                                    }
                                }
                                recovery_note = format!(
                                    "Wait until speech finishes before typing canvas text labels so half-heard words aren't typed. Latest cumulative goal: \"{}\".",
                                    input.text
                                );
                                break;
                            }
                            if planned.tool == "done" {
                                recovery_note = format!(
                                    "The user is still speaking. Cumulative goal so far: \"{}\". Do NOT call done yet; act on the latest chunk or continue.",
                                    input.text
                                );
                                break;
                            }
                            if planned.tool == "wait" {
                                if let Ok(Ok(ev)) = tokio::time::timeout(
                                    std::time::Duration::from_millis(140),
                                    steer_rx.recv(),
                                )
                                .await
                                {
                                    if ev.is_user_intent() {
                                        if let Some(change) = agenda::route(&input, &ev) {
                                            transition = Some(change);
                                            continue 'planning;
                                        }
                                        self.apply_steer_event(&run_id, step, &ev, &mut input, &mut committed_prefix, &mut steer_notes);
                                    }
                                }
                                recovery_note = format!(
                                    "Do NOT use wait while the user is speaking! Act immediately on what they've said so far (focus/click/screenshot 144p/type completed clause): \"{}\"",
                                    input.text
                                );
                                break;
                            }
                        }
                        // If the DOM already changed mid-turn, convert ONLY a standalone (`idx == 0`)
                        // non-semantic `wait` into instant `inspect {}`. NEVER convert a chained
                        // post-action `wait` (`idx > 0`, e.g. `type_text -> wait_for`) or any
                        // semantic `wait_for`/`wait_gone`/`watch_*` trigger!
                        if should_convert_mid_turn_wait(dom_changed_mid_turn, idx, &planned) {
                            planned.tool = "inspect".into();
                            planned.args = serde_json::json!({});
                            dom_changed_mid_turn = false;
                        }
                        if self.hub.is_cancelled() {
                            aborted = true;
                            break;
                        }
                        if planned.tool == "done" {
                            if continuous_mode && !self.hub.is_cancelled() {
                                recovery_note = "Continuous mode is active until the user says stop — do NOT call done; call wait({\"ms\":15000,\"until_change\":true}) to watch for the next reply!".into();
                                break;
                            }
                            if last_snap
                                .as_ref()
                                .is_some_and(|s| should_reject_premature_chess_done(s, &input.text))
                            {
                                recovery_note = "[GAME NOT OVER]: The Chess game is STILL ACTIVE (no Rematch / Checkmate / Game Over popup in DOM yet)! Inspect the live board and play your next move IMMEDIATELY!".into();
                                break;
                            }
                            if needs_visual_verify
                                && verify_passes < MAX_VISUAL_VERIFY_PASSES
                                && !self.hub.is_cancelled()
                            {
                                self.live_status.write().activity = Activity::Verifying;
                                verify_passes += 1;
                                needs_visual_verify = false;
                                if let Some(ref c) = self.executor.cursor {
                                    c.hide();
                                }
                                tokio::time::sleep(std::time::Duration::from_millis(120)).await;
                                if let Some((img, w, h, enc_ms, note, detail)) = capture_visual_verify_frame(
                                    verify_passes,
                                    MAX_VISUAL_VERIFY_PASSES,
                                ) {
                                    let encoded = img.base64_data.len() as u64;
                                    self.traces.record_image_telemetry(
                                        &run_id,
                                        ImageTelemetry {
                                            source: ImageSourceKind::AutoVisualVerify,
                                            step,
                                            width: w,
                                            height: h,
                                            encoded_bytes: encoded,
                                            request_bytes: None,
                                            hash_fnv64: fnv1a_64(img.base64_data.as_bytes()),
                                            encode_ms: enc_ms,
                                            provider_delivered: false,
                                            monotonic_ms: Some(started.elapsed().as_millis() as u64),
                                        },
                                    );
                                    pending_images.clear();
                                    pending_images.push(img);
                                    verification_frame = true;
                                    recovery_note = note;
                                    self.set_status_text(format!(
                                        "Step {} · Visual verify ({}/{})",
                                        step, verify_passes, MAX_VISUAL_VERIFY_PASSES
                                    ));
                                    self.traces.push_event(
                                        &run_id,
                                        TraceEvent::new(
                                            step,
                                            TraceEventKind::StatusUpdate,
                                            format!(
                                                "Visual Verify (360p · {}/{})",
                                                verify_passes, MAX_VISUAL_VERIFY_PASSES
                                            ),
                                            detail,
                                        ),
                                    );
                                    break;
                                }
                            }
                            final_summary = planned
                                .args
                                .get("summary")
                                .and_then(|v| v.as_str())
                                .unwrap_or("Completed.")
                                .to_string();
                            #[cfg(target_os = "linux")]
                            if silent_voice_reply(&final_summary, spoken) {
                                silent = true;
                                final_summary.clear();
                                final_success = true;
                                final_quiet = true;
                                if !pending.is_empty() {
                                    transition = Some(Change::Discard);
                                    continue 'planning;
                                }
                                break 'planning;
                            }
                            // Reject hallucinated 0-action `done` on cheap low-reasoning models when
                            // the user explicitly asked for interactive UI actions (click/scroll/type/
                            // draw/paste/copy) and the model has executed ZERO desktop actions yet.
                            if input.is_final && sent_back < 2 && !self.hub.is_cancelled() && gives_up(&input.text, &final_summary) {
                                sent_back += 1;
                                recovery_note = GO_ON.into();
                                self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::LocalDecision, "Not finished, going on", &final_summary));
                                break;
                            }
                            if model_executed_actions == 0
                                && unexecuted_done_rejects == 0
                                && !self.hub.is_cancelled()
                                && should_reject_unexecuted_done(&input.text, &final_summary)
                            {
                                unexecuted_done_rejects += 1;
                                recovery_note = "You have NOT executed any UI actions yet (0 clicks/scrolls/edits ran). NEVER claim actions were completed without calling the tools first — emit the actual tool calls for the user's goal now!".into();
                                break;
                            }
                            // If a canvas visual review admits an uncolored/unfinished part while we still
                            // have polish budget left, reject premature `done` and finish it cleanly!
                            let admits_unfinished = {
                                let low = final_summary.to_ascii_lowercase();
                                ["remains uncolored", "still uncolored", "uncolored", "not yet colored", "still unfilled", "half finished", "still missing"]
                                    .iter()
                                    .any(|p| low.contains(p))
                            };
                            if admits_unfinished
                                && last_snap.as_ref().is_some_and(is_canvas_app_snap)
                                && verify_passes < MAX_VISUAL_VERIFY_PASSES
                                && !self.hub.is_cancelled()
                            {
                                recovery_note = format!(
                                    "You reported an unfinished part ('{}'). Finish coloring/fixing that remaining part in ONE clean batch now before calling done!",
                                    final_summary
                                );
                                break;
                            }
                            final_success = !is_clarification_or_incomplete(&final_summary);
                            final_quiet = planned.args.get("quiet").and_then(|v| v.as_bool()) == Some(true);
                            if final_success && !pending.is_empty() && !is_placeholder_done(&final_summary) {
                                transition = Some(Change::Finished);
                                continue 'planning;
                            }
                            self.traces.push_event(
                                &run_id,
                                TraceEvent::new(step, TraceEventKind::RunCompleted, if final_success { "Done" } else { "Needs Input" }, &final_summary),
                            );
                            aborted = true;
                            break;
                        }

                        // The ids are those of the screen the model saw. By now they may belong to others.
                        crate::plan_guard::follow_control(&mut planned, asked_on.as_ref(), last_snap.as_ref());

                        // Block accidental click on highlight-only / "not click" goals (e.g. clicking
                        // "Unstar" when the user asked "highlight how many stars it has").
                        if let Some(block_reason) = crate::plan_guard::against_the_goal(
                            &input.text,
                            &planned,
                            last_snap.as_ref(),
                        ) {
                            self.traces.push_event(
                                &run_id,
                                TraceEvent::new(
                                    step,
                                    TraceEventKind::LocalDecision,
                                    "Blocked click on highlight goal",
                                    &block_reason,
                                ),
                            );
                            recovery_note = block_reason;
                            break;
                        }
                        // Catch empty `click {}` hallucinations cleanly before executor dispatch.
                        if planned.tool == "click" {
                            let has_any_target = planned.args.get("id").and_then(|v| v.as_str()).is_some_and(|s| !s.trim().is_empty())
                                || planned.args.get("name").and_then(|v| v.as_str()).is_some_and(|s| !s.trim().is_empty())
                                || planned.args.get("one_of").and_then(|v| v.as_str()).is_some_and(|s| !s.trim().is_empty())
                                || planned.args.get("number").is_some()
                                || (planned.args.get("x").is_some() && planned.args.get("y").is_some())
                                || (planned.args.get("ix").is_some() && planned.args.get("iy").is_some());
                            if !has_any_target {
                                recovery_note = "Empty click {} is invalid. Pass an exact UIA id (e.g. \"e53\"), button name, or (x,y) coordinates from the latest screen.".into();
                                break;
                            }
                        }

                        // A watch may resolve to different buttons on the final round.
                        // Bind only after the watch, never to an ID from before submission.
                        if planned.tool == "click" {
                            if let Some(names) = planned.args.get("one_of").and_then(|v| v.as_str()) {
                                let target = last_snap.as_ref().filter(|snap| {
                                    pre_batch_snap.as_ref().is_some_and(|pre| pre.window.hwnd == snap.window.hwnd)
                                }).and_then(|snap| crate::executor::enabled_button(snap, names));
                                let Some(node) = target else {
                                    batch_reports.push(format!("No unique enabled button for {names}. Inspect the current UI."));
                                    break;
                                };
                                planned.args = serde_json::json!({"id":node.id, "name":node.name});
                            }
                        }

                        if planned.tool == "draw_strokes" {
                            if let Some(bounds) = paper {
                                crate::executor::fit_paper(&mut planned.args, bounds);
                            }
                        }
                        // Loop guard check (allow repeated passive `wait`/`watch_dom` monitors in continuous mode)
                        let is_passive_watch = continuous_mode
                            && matches!(planned.tool.as_str(), "wait" | "watch_dom")
                            && (planned.args.get("until_change").and_then(|v| v.as_bool()).unwrap_or(false)
                                || planned.args.get("watch_text").is_some()
                                || planned.args.get("wait_for").is_some()
                                || planned.args.get("wait_gone").is_some()
                                || planned.args.get("watch_id").is_some()
                                || planned.args.get("watch_name").is_some());
                        let sig = format!("{}:{}", planned.tool, planned.args);
                        if sig == last_tool_sig && !is_passive_watch && !key_frame_batch {
                            repeat_count += 1;
                            if repeat_count >= 2 {
                                escalation.record_stuck(strong_model);
                                recovery_note = format!(
                                    "Repeated '{}' with no progress. Try a different element, hotkey, coordinate click, or screenshot(resolution=\"480p\").",
                                    planned.tool
                                );
                            }
                        } else if !is_passive_watch {
                            last_tool_sig = sig;
                            repeat_count = 0;
                        }

                        if planned.tool == "type_text" {
                            if let Some(snap) = &last_snap {
                                if let Err(reason) = controller::bind_reply_draft(&input.text, snap, &mut planned.args) {
                                    final_summary = reason.into();
                                    verification_state = VerificationState::Blocked;
                                    break 'planning;
                                }
                            }
                        }
                        // Only compress repeat observation requests in a persistent session.
                        // Never substitute a user capture, saved file, marked region or canvas review.
                        let mut dirty_crop = false;
                        let mut view = None;
                        if planned.tool == "screenshot" && !key_frame_batch && persistent && !needs_session
                            && !in_static_canvas && pending_images.is_empty()
                            && crate::verify::can_crop_recheck(&planned.args, &input.text)
                        {
                            #[cfg(target_os = "linux")]
                            if let Some(c) = &self.executor.cursor { c.hide(); }
                            if let Some(snap) = last_snap.as_ref().filter(|s|
                                !cfg.is_app_excluded(&s.window.process_name, &s.window.title)
                                && opendive_cursor::foreground_window_rect().is_some_and(|w| w.0 == s.window.hwnd))
                            {
                                let url = snap.nodes.iter().find(|n| n.role == "doc").and_then(|n| n.value.as_deref());
                                let key = format!("{account_scope_key}|{}|{:?}|{}", snap.window.title, url, input.text);
                                if let Ok(frame) = opendive_cursor::cv_watch::capture_cv_frame(Some(snap.window.hwnd)) {
                                    if let Some((x,y,w,height)) = view_baseline.delivered()
                                        .filter(|(k,_)| k == &key)
                                        .and_then(|(_,old)| crate::verify::recheck_region(old, &frame))
                                    {
                                        planned.args["region"] = serde_json::json!([x,y,w,height]);
                                        planned.args["scope"] = serde_json::json!("change crop");
                                        dirty_crop = true;
                                    } else {
                                        view = Some((key,frame));
                                    }
                                }
                            }
                        }
                        // Ask only now that the arguments are final, so the dialog names the control
                        // that will really be clicked.
                        #[cfg(target_os = "linux")]
                        let repeat_game = planned.tool == "click" && input.is_final && model_ready
                            && pinned_hwnd.is_none() && crate::executor::repeat_game_requested(&input.text)
                            && std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some_and(|s| !s.is_empty())
                            && last_snap.as_ref().is_some_and(|s| {
                                !cfg.is_app_excluded(&s.window.process_name, &s.window.title)
                                    && crate::linux_gameplay::cookie_origin(s, cookie_opened)
                                    && crate::executor::repeat_game_target(&planned.args, s)
                            });
                        let approval = if cfg.confirm_dialog_enabled && pinned_hwnd.is_none() {
                            self.executor.approval_label(&planned.tool, &planned.args, last_snap.as_ref())
                        } else {
                            None
                        };
                        #[cfg(target_os = "linux")]
                        let approval = if repeat_game && approval.is_some() {
                            if self.confirm_handler.is_none() {
                                final_summary = "Repeated taps need confirmation.".into();
                                break 'planning;
                            }
                            Some("Repeat taps on the big cookie while the game responds, until Stop".to_owned())
                        } else { approval };
                        if let Some(label) = approval {
                            if let Some(ref handler) = self.confirm_handler {
                                let h = Arc::clone(handler);
                                let mut shown = planned.args.clone();
                                shown["name"] = label.into();
                                let action_lbl = crate::executor::action_caption(&planned.tool, &shown);
                                let win_title = last_snap
                                    .as_ref()
                                    .map(|s| s.window.title.clone())
                                    .unwrap_or_default();
                                let detail = shown.to_string();
                                let approved = tokio::task::spawn_blocking(move || {
                                    h(&action_lbl, &win_title, &detail)
                                })
                                .await
                                .unwrap_or(false);
                                if !approved {
                                    verification_state = VerificationState::Blocked;
                                    final_success = false;
                                    final_summary = format!(
                                        "Blocked consequential action '{}' — denied in Confirm dialog.",
                                        planned.tool
                                    );
                                    self.traces.push_event(
                                        &run_id,
                                        TraceEvent::new(
                                            step,
                                            TraceEventKind::LocalDecision,
                                            "Confirm dialog denied",
                                            &final_summary,
                                        ),
                                    );
                                    aborted = true;
                                    break;
                                }
                            }
                        }
                        self.set_status_text(format!("Step {} · {}", step, planned.tool));
                        {
                            let mut st = self.live_status.write();
                            st.begin_tool(&planned.tool, &planned.args);
                        }
                        self.traces.push_event(
                            &run_id,
                            TraceEvent::new(
                                step,
                                TraceEventKind::ToolCall,
                                format!("Tool: {}", planned.tool),
                                "",
                            )
                            .with_tool(&planned.tool, planned.args.clone()),
                        );

                        // Pinned test actions must not follow a foreground switch, including
                        // one that happened while the provider was still planning.
                        if let Some(hwnd) = pinned_hwnd {
                            if opendive_cursor::foreground_window_rect().map(|w|w.0) != Some(hwnd) {
                                let _ = self.executor.focus_hwnd(hwnd);
                                if opendive_cursor::foreground_window_rect().map(|w|w.0) != Some(hwnd) {
                                    final_summary = "Sandbox lost focus. Stopped before sending input.".into();
                                    aborted = true;
                                    break;
                                }
                            }
                        }
                        // Record first_dispatch_ms JUST BEFORE native execution starts (D4.0)!
                        if !first_dispatch_recorded {
                            first_dispatch_recorded = true;
                            let d_ms = started.elapsed().as_millis() as u64;
                            self.traces.update_metrics(&run_id, |m| { m.first_dispatch_ms.get_or_insert(d_ms); });
                            self.traces.update_attempt(&run_id, attempt_id, |s| {
                                AttemptSpan::record_earliest(&mut s.gate_decision_ms, d_ms);
                                AttemptSpan::record_earliest(&mut s.native_input_ms, d_ms);
                            });
                        }
                        #[cfg(target_os = "linux")]
                        if repeat_game {
                            self.set_status_text("Tapping the cookie · Stop to interrupt");
                            let repeated = tokio::select! {
                                biased;
                                _ = self.hub.cancelled() => {
                                    exec_gate.on_cancel();
                                    final_summary = "Cancelled by user.".into();
                                    break 'planning;
                                }
                                Some(ev) = crate::linux_gameplay::next_instruction(steer_rx) => {
                                    transition = agenda::route(&input, &ev);
                                    if transition.is_none() {
                                        self.apply_steer_event(&run_id, step, &ev, &mut input, &mut committed_prefix, &mut steer_notes);
                                    }
                                    last_snap = None;
                                    pending_images.clear();
                                    continue 'planning;
                                }
                                result = self.executor.repeat_game_click(&input.text, &planned.args, last_snap.as_ref(), &self.hub) => result,
                            };
                            match repeated {
                                Some(Ok(n)) => {
                                    local_actions_count += n;
                                    final_summary = format!("Stopped after {n} taps because the cookie count stopped changing.");
                                }
                                Some(Err(e)) => final_summary = format!("Stopped tapping. {e}"),
                                None => final_summary = "The game target changed.".into(),
                            }
                            self.traces.push_event(&run_id, TraceEvent::new(step, TraceEventKind::ToolResult,
                                "Game taps ended", &final_summary));
                            break 'planning;
                        }
                        let observe_after = step_needs_observe[idx];
                        let is_watch_tool = matches!(planned.tool.as_str(), "wait" | "watch_dom");
                        let action_started = Instant::now();
                        let exec_res = {
                            let mut unseen = last_snap.as_ref().and_then(|now| {
                                document_guard.check(pre_batch_snap.as_ref(), now, &planned.tool, &planned.args).err()
                            });
                            // A click just before may have put the cursor into a field since.
                            if unseen.is_some() && idx > 0 && last_snap.as_ref().is_some_and(|s| crate::executor::is_chromium_or_browser(&s.window.process_name))
                                && let Ok(now) = self.executor.uia.snapshot_foreground(90).await
                            {
                                unseen = document_guard.check(pre_batch_snap.as_ref(), &now, &planned.tool, &planned.args).err();
                            }
                            let exec_fut = async {
                                if let Some(reason) = unseen {
                                    anyhow::bail!(reason);
                                }
                                self.executor.execute_batch_step(
                                    &planned.tool,
                                    &planned.args,
                                    last_snap.as_ref(),
                                    &cfg,
                                    observe_after,
                                    Some(self.hub.clone()),
                                    #[cfg(target_os = "linux")]
                                    (key_frame_batch && idx + 1 < batch_len),
                                ).await
                            };
                            tokio::pin!(exec_fut);
                            loop {
                                tokio::select! {
                                    biased;
                                    _ = self.hub.cancelled() => {
                                        let cancel_t0 = Instant::now();
                                        let _ = emergency_release_all_inputs();
                                        exec_gate.on_cancel();
                                        let ack_ms = cancel_t0.elapsed().as_millis() as u64;
                                        self.traces.update_metrics(&run_id, |m| m.cancel_ack_ms = Some(ack_ms));
                                        aborted = true;
                                        final_summary = "Cancelled by user.".into();
                                        break None;
                                    }
                                    Some(ev) = next_user_intent(steer_rx, &input) => {
                                        #[cfg(target_os = "linux")]
                                        if consume_unchanged_end(&mut input, &ev) {
                                            continue;
                                        }
                                        if is_watch_tool {
                                            transition = agenda::route(&input, &ev);
                                            if transition.is_none() {
                                                self.apply_steer_event(&run_id, step, &ev, &mut input, &mut committed_prefix, &mut steer_notes);
                                                if let Some(ref flag) = self.dom_watch_flag {
                                                    flag.store(cfg.dom_event_steering, std::sync::atomic::Ordering::SeqCst);
                                                }
                                            }
                                            continue 'planning;
                                        }
                                        if let Some(change) = agenda::route(&input, &ev) {
                                            let _ = emergency_release_all_inputs();
                                            transition = Some(change);
                                            continue 'planning;
                                        }
                                        if is_explicit_correction(&ev.text) {
                                            let _ = emergency_release_all_inputs();
                                            self.apply_steer_event(&run_id, step, &ev, &mut input, &mut committed_prefix, &mut steer_notes);
                                            recovery_note = format!(
                                                "User redirected mid-action to: \"{}\". Act immediately on this updated goal.",
                                                input.text
                                            );
                                            continue 'planning;
                                        }
                                        // Additive mid-sentence continuation while an action runs: record it
                                        // without dropping the in-flight tool, then stop after this step if needed.
                                        plan_revised |= agenda::revises_plan(&planned_for, &ev);
                                        self.apply_steer_event(&run_id, step, &ev, &mut input, &mut committed_prefix, &mut steer_notes);
                                        interrupted_by_steer = Some(input.clone());
                                    }
                                    r = &mut exec_fut => break Some(r),
                                }
                            }
                        };
                        let Some(exec_res) = exec_res else {
                            break;
                        };
                        match exec_res {
                            Ok(mut exec) => {
                                #[cfg(target_os = "linux")]
                                crate::linux_gameplay::track_origin(&mut cookie_opened, &planned.tool, &planned.args, exec.opened_fallback);
                                track_scroll(&mut task_record, &mut exec, last_snap.as_ref(), &planned.args,
                                    exec_gate.dom_generation());
                                if !self
                                    .settle_delayed_toggle(
                                        &mut exec,
                                        last_snap.as_ref(),
                                        &planned.args,
                                        action_started,
                                        &mut full_uia_count,
                                    )
                                    .await
                                {
                                    let _ = emergency_release_all_inputs();
                                    aborted = true;
                                    final_summary = "Cancelled by user.".into();
                                    break;
                                }
                                observation.note(&exec, &planned.args);
                                exec_total_ms += exec.duration_ms;
                                observation_wait_ms += exec.observation_ms;
                                full_uia_count += exec.uia_full_snapshots;
                                if exec.cv_checked {
                                    local_cv_checks += 1;
                                }
                                if is_mutating_desktop_tool(&exec.tool) {
                                    verification_state = if exec.observed_effect { VerificationState::Verified }
                                        else { VerificationState::Executed };
                                    model_executed_actions += 1;
                                }
                                if is_non_nav_interaction_tool(&exec.tool) {
                                    non_nav_actions_executed += 1;
                                }
                                if matches!(exec.tool.as_str(), "annotate_screen" | "highlight") {
                                    annotation_succeeded = true;
                                }
                                if exec.observed_effect && !first_effect_recorded {
                                    first_effect_recorded = true;
                                    let e_ms = started.elapsed().as_millis() as u64;
                                    self.traces.update_metrics(&run_id, |m| { m.first_effect_ms.get_or_insert(e_ms); });
                                    self.traces.update_attempt(&run_id, attempt_id, |s| {
                                        AttemptSpan::record_earliest(&mut s.first_effect_ms, e_ms);
                                    });
                                }
                                task_record.record_effect(
                                    step,
                                    &exec.tool,
                                    &exec.summary,
                                    VerificationState::Executed,
                                );
                                // Track exact canvas shape geometry & labels across turns (100% general
                                // across Excalidraw, Figma, Paint, Slides, Miro, etc.)!
                                if last_snap.as_ref().is_some_and(is_canvas_app_snap) {
                                    match exec.tool.as_str() {
                                        "click" => {
                                            if let Some(n) = planned.args.get("name").and_then(|v| v.as_str()) {
                                                let nl = n.to_ascii_lowercase();
                                                if matches!(
                                                    nl.as_str(),
                                                    "rectangle" | "diamond" | "ellipse" | "oval" | "circle"
                                                        | "arrow" | "line" | "draw" | "text" | "sticky note"
                                                ) {
                                                    active_canvas_tool = n.to_string();
                                                }
                                            }
                                            if let (Some(x), Some(y)) = (
                                                planned.args.get("x").and_then(|v| v.as_i64()),
                                                planned.args.get("y").and_then(|v| v.as_i64()),
                                            ) {
                                                last_canvas_click_xy = Some((x as i32, y as i32));
                                            }
                                        }
                                        "drag" => {
                                            if let (Some(fx), Some(fy), Some(tx), Some(ty)) = (
                                                planned.args.get("from_x").and_then(|v| v.as_i64()),
                                                planned.args.get("from_y").and_then(|v| v.as_i64()),
                                                planned.args.get("to_x").and_then(|v| v.as_i64()),
                                                planned.args.get("to_y").and_then(|v| v.as_i64()),
                                            ) {
                                                task_record.record_canvas_drag(
                                                    &active_canvas_tool,
                                                    fx as i32,
                                                    fy as i32,
                                                    tx as i32,
                                                    ty as i32,
                                                );
                                            }
                                        }
                                        "type_text" => {
                                            if let Some(txt) = planned.args.get("text").and_then(|v| v.as_str()) {
                                                task_record.attach_canvas_label(last_canvas_click_xy, txt);
                                            }
                                        }
                                        "hotkey" => {
                                            let k = planned
                                                .args
                                                .get("keys")
                                                .and_then(|v| v.as_str())
                                                .unwrap_or("")
                                                .to_ascii_lowercase();
                                            if matches!(k.as_str(), "ctrl+a" | "cmd+a") {
                                                last_hotkey_was_select_all = true;
                                            } else if matches!(k.as_str(), "delete" | "backspace")
                                                && last_hotkey_was_select_all
                                            {
                                                task_record.clear_canvas_shapes();
                                                last_hotkey_was_select_all = false;
                                            } else {
                                                last_hotkey_was_select_all = false;
                                            }
                                        }
                                        _ => {}
                                    }
                                }
                                if let Some(ref img) = exec.attached_image {
                                    view_baseline.queue(view);
                                    let img_hash = fnv1a_64(img.base64_data.as_bytes());
                                    let (w, h, enc_ms, enc_bytes, src_kind) = match &exec.image_meta {
                                        Some(meta) => (
                                            meta.width,
                                            meta.height,
                                            meta.encode_ms,
                                            meta.encoded_bytes,
                                            if dirty_crop {
                                                ImageSourceKind::DirtyCrop
                                            } else if meta.is_snippet {
                                                ImageSourceKind::Snippet
                                            } else {
                                                ImageSourceKind::ExplicitScreenshot
                                            },
                                        ),
                                        None => (
                                            0,
                                            0,
                                            0,
                                            img.base64_data.len() as u64,
                                            ImageSourceKind::ExplicitScreenshot,
                                        ),
                                    };
                                    self.traces.record_image_telemetry(
                                        &run_id,
                                        ImageTelemetry {
                                            source: src_kind,
                                            step,
                                            width: w,
                                            height: h,
                                            encoded_bytes: enc_bytes,
                                            request_bytes: None,
                                            hash_fnv64: img_hash,
                                            encode_ms: enc_ms,
                                            provider_delivered: false,
                                            monotonic_ms: Some(started.elapsed().as_millis() as u64),
                                        },
                                    );
                                }
                                if let Some(ref snap) = exec.new_snapshot {
                                    exec_gate.note_dom_refreshed();
                                    self.verifier.note_scene_mutated(snap.window.hwnd, exec.duration_ms);
                                }
                                if !observe_after && !key_frame_batch && needs_input_settle(in_static_canvas, &exec.tool) {
                                    // Retain focus/shortcut barriers, skip them after completed pointer strokes.
                                    tokio::select! {
                                        _ = self.hub.cancelled() => { let _ = emergency_release_all_inputs(); }
                                        _ = tokio::time::sleep(Duration::from_millis(30)) => {}
                                    }
                                }
                                {
                                    let mut st = self.live_status.write();
                                    let entry = format!("{} ({}ms)", exec.summary, exec.duration_ms);
                                    st.status_text = exec.summary.clone();
                                    st.tool_text = entry.clone();
                                    st.tool_history.push(entry);
                                    if st.tool_history.len() > 10 {
                                        st.tool_history.remove(0);
                                    }
                                }
                                self.traces.push_event(
                                    &run_id,
                                    TraceEvent::new(
                                        step,
                                        TraceEventKind::ToolResult,
                                        format!("{} ({}ms)", exec.summary, exec.duration_ms),
                                        &exec.output,
                                    )
                                    .with_duration(exec.duration_ms),
                                );
                                let changed = exec.new_snapshot.as_ref().zip(last_snap.as_ref())
                                    .is_some_and(|(new, old)| new.diff_from(old).is_some());
                                #[cfg(target_os = "linux")]
                                let made_progress = progress.observe_linux(&planned, &mut exec, changed);
                                #[cfg(target_os = "linux")]
                                if made_progress {
                                    repeat_count = 0;
                                    escalation.record_progress();
                                }
                                #[cfg(not(target_os = "linux"))]
                                progress.observe(&planned, if exec.tool == "scroll" { exec.observed_effect } else { changed });
                                #[cfg(not(target_os = "linux"))]
                                if changed {
                                    escalation.record_progress();
                                }
                                let is_filter_or_dropdown_change = changed
                                    && (matches!(planned.tool.as_str(), "select" | "expand")
                                        || (planned.tool == "click"
                                            && last_snap
                                                .as_ref()
                                                .and_then(|s| {
                                                    s.find_node(
                                                        planned.args.get("id").and_then(|v| v.as_str()),
                                                        planned.args.get("name").and_then(|v| v.as_str()),
                                                    )
                                                })
                                                .is_some_and(|n| {
                                                    matches!(n.role.as_str(), "combo" | "menu" | "item" | "tab")
                                                })));
                                if is_filter_or_dropdown_change {
                                    batch_reports.push(
                                        "- [LAYOUT CHANGED]: Dropdown/filter changed — do NOT reuse old (x,y) click coordinates from earlier turns; re-read fresh UIA IDs/positions (or take a 360p screenshot) for shifted icons!".into(),
                                    );
                                }
                                batch_reports.push(format!("- {}: {}", exec.tool, exec.output));
                                recent_actions.push(format!("{}: {}", exec.summary, exec.output.chars().take(120).collect::<String>()));
                                total_actions_count += 1;
                                task_actions_taken += 1;
                                if recent_actions.len() > 10 {
                                    recent_actions.remove(0);
                                }

                                if let Some(img) = exec.attached_image {
                                    pending_images.push(img);
                                    if needs_visual_verify
                                        && matches!(planned.tool.as_str(), "screenshot" | "snippet")
                                    {
                                        needs_visual_verify = false;
                                        verification_frame = true;
                                        self.live_status.write().activity = Activity::Verifying;
                                        verify_passes += 1;
                                        if recovery_note.is_empty() {
                                            recovery_note = format!(
                                                "[VISUAL VERIFY CHECKPOINT (PASS {}/{})]: Closely inspect the screenshot you just captured for unfilled gaps, seams, asymmetry, or missing details. Fix ALL visible defects in ONE polish batch now, or reply with {{\"done\":\"<verified summary>\"}} only if it visually looks clean and complete!",
                                                verify_passes, MAX_VISUAL_VERIFY_PASSES
                                            );
                                        }
                                    }
                                } else if batch_needs_verify
                                    && (!batch_has_draw_strokes
                                        || matches!(planned.tool.as_str(), "draw_strokes" | "drag"))
                                    && !matches!(
                                        planned.tool.as_str(),
                                        "screenshot"
                                            | "snippet"
                                            | "inspect"
                                            | "wait"
                                            | "app_control"
                                            | "memory_save"
                                            | "memory_read"
                                            | "memory_search"
                                    )
                                {
                                    needs_visual_verify = true;
                                }
                                let observed = match (pinned_hwnd, exec.new_snapshot) {
                                    (Some(hwnd), Some(ref snap)) if snap.window.hwnd != hwnd => {
                                        match self.executor.uia.snapshot_window(hwnd, 90).await {
                                            Ok(pinned) => Some(pinned),
                                            Err(_) => {
                                                final_summary = "Sandbox window no longer available.".into();
                                                aborted = true;
                                                break;
                                            }
                                        }
                                    }
                                    (_, fresh) => fresh,
                                };
                                if let Some(new_snap) = observed {
                                    self.record_snapshot_visit(&new_snap);
                                    // D4.2: Observe live browser URL/tab/window so switching tabs or
                                    // sites inside the same browser HWND immediately invalidates
                                    // inherited draft/edit/send bindings!
                                    let live_doc_url = new_snap
                                        .nodes
                                        .iter()
                                        .find(|n| n.role == "doc")
                                        .and_then(|n| n.value.as_deref());
                                    task_record.observe_live_context(
                                        new_snap.window.hwnd,
                                        None,
                                        live_doc_url,
                                        Some(new_snap.window.title.as_str()),
                                        None,
                                    );
                                    let post_verdict = crate::plan_guard::verify_step_postcondition(
                                        &planned,
                                        last_snap.as_ref(),
                                        &new_snap,
                                        idx + 1 == batch_len,
                                    );
                                    if idx + 1 == batch_len {
                                        if let Some(ref prev) = last_snap {
                                            if let Some(diff) = new_snap.diff_from(prev) {
                                                self.traces.push_event(
                                                    &run_id,
                                                    TraceEvent::new(
                                                        step,
                                                        TraceEventKind::DomSnapshot,
                                                        format!("Post-action DOM Diff ({} nodes)", new_snap.nodes.len()),
                                                        diff,
                                                    )
                                                    .with_duration(new_snap.captured_ms),
                                                );
                                            }
                                        }
                                    }
                                    last_snap = Some(new_snap);
                                    if let crate::plan_guard::PlanStepVerdict::Halt { reason } = post_verdict {
                                        self.traces.push_event(
                                            &run_id,
                                            TraceEvent::new(
                                                step,
                                                TraceEventKind::StatusUpdate,
                                                "Step Postcondition Halt",
                                                &reason,
                                            ),
                                        );
                                        recovery_note = format!(
                                            "Halted remaining batch steps after '{}': {}. Inspect the current UI and continue cleanly.",
                                            planned.tool, reason
                                        );
                                        break;
                                    }
                                }
                                if exec.aborted_by_user {
                                    aborted = true;
                                    final_summary = "Paused/cancelled by user override.".into();
                                    break;
                                }
                            }
                            Err(err) => {
                                #[cfg(target_os = "linux")]
                                progress.input_failed(&planned.tool);
                                escalation.record_stuck(strong_model);
                                straight = false;
                                self.live_status.write().action_flash = None;
                                let emsg = format!("Error in {}: {err:#}", planned.tool);
                                self.traces.push_event(
                                    &run_id,
                                    TraceEvent::new(step, TraceEventKind::Error, "Tool Error", &emsg)
                                        .with_duration(action_started.elapsed().as_millis() as u64),
                                );
                                batch_reports.push(format!("- {} ERROR: {err:#}", planned.tool));
                                if verify_passes > 0 && last_snap.as_ref().is_some_and(is_canvas_app_snap) {
                                    // Don't burn a visual verification pass on a coordinate/tool error —
                                    // retry the polish fix cleanly!
                                    needs_visual_verify = true;
                                    verify_passes = verify_passes.saturating_sub(1);
                                }
                                break;
                            }
                        }
                    }

                    if let Some(ref flag) = self.dom_watch_flag {
                        flag.store(cfg.dom_event_steering, std::sync::atomic::Ordering::SeqCst);
                    }
                    if let Some(reason) = deferred_premature_done {
                        if recovery_note.is_empty() && !aborted {
                            recovery_note = format!(
                                "[CONTINUE]: {reason} Inspect the updated screen/output above and execute the remaining steps of the user's goal before calling done!"
                            );
                        }
                    }
                    if !batch_reports.is_empty() {
                        last_action_report = batch_reports.join("\n");
                    }
                    if aborted {
                        break;
                    }
                }
            }
        }

        if self.hub.is_cancelled() && final_summary.is_empty() {
            final_summary = "Cancelled by user.".into();
        }
        if !silent && final_summary.is_empty() {
            final_summary = format!("Reached max steps ({}).", cfg.max_steps);
        }

        // The action cue fades independently, even for tasks shorter than one frame.
        if let Some(ref flag) = self.dom_watch_flag {
            flag.store(false, std::sync::atomic::Ordering::SeqCst);
        }

        let total_ms = started.elapsed().as_millis() as u64;
        // D4.4 §1: NEVER blindly promote Executed -> Verified merely from a model summary!
        // Only mark Verified when an actual observed effect confirmed the mutation (or when
        // no mutating desktop action occurred, e.g. read-only answers / list_apps).
        if final_success
            && verification_state == VerificationState::Executed
            && model_executed_actions == 0 && local_actions_count == 0
        {
            verification_state = VerificationState::Verified;
        }
        let attempt_outcome = if self.hub.is_cancelled() {
            AttemptOutcome::Cancelled
        } else if verification_state == VerificationState::Blocked {
            AttemptOutcome::Blocked
        } else if final_success {
            AttemptOutcome::Completed
        } else {
            AttemptOutcome::Failed
        };
        self.traces.finish_attempt(
            &run_id,
            attempt_id,
            attempt_outcome,
            total_ms,
            Some(final_summary.clone()),
        );
        let gstats = exec_gate.stats();
        self.traces.update_metrics(&run_id, |m| {
            m.execution_ms = Some(m.execution_ms.unwrap_or(0).saturating_add(exec_total_ms));
            if verify_total_ms > 0 {
                m.verification_ms = Some(m.verification_ms.unwrap_or(0).saturating_add(verify_total_ms));
            }
            m.model_calls += model_calls_count;
            m.local_actions += local_actions_count;
            m.streamed_actions += streamed_actions_count;
            m.full_uia_count += full_uia_count;
            m.targeted_uia_count += targeted_uia_count;
            m.local_cv_checks += local_cv_checks;
            m.observation_wait_ms += observation_wait_ms;
            m.stale_rejected += gstats.stale_rejected;
            m.duplicate_rejected += gstats.duplicate_rejected;
            m.started_before_speech_end |= started_before_speech_end;
            m.verification_state = verification_state;
        });
        self.traces.finish_run(&run_id, final_success, &final_summary);
        {
            let mut st = self.live_status.write();
            st.running = false;
            st.offline_retry = None;
            st.activity = Activity::Idle;
            if !final_success { st.action_flash = None; }
            if silent || (cfg!(target_os = "linux") && self.hub.is_cancelled()) {
                st.draft_text.clear();
                st.thinking_text.clear();
                st.output_text.clear();
                st.output_updated_at = None;
                st.action_flash = None;
            } else {
                st.publish_reply(&final_summary);
            }
            let stopped = matches!(final_summary.as_str(), "Cancelled by user." | "Stopped by user.");
            st.output_quiet = stopped || (final_success && final_quiet && !mentions_problem(&final_summary));
            st.status_text = if silent {
                String::new()
            } else if final_success {
                format!("Done ({}ms): {}", total_ms, final_summary)
            } else {
                final_summary.clone()
            };
        }

        // What runs without a model anyway need not be remembered.
        if final_success && cfg.learn_routines && pinned_hwnd.is_none() && !crate::chain::is_complete(&input.text) {
            let whole = straight && committed_prefix.is_empty() && input.is_final;
            let learned = whole && self.habits.learn(&input.text, &self.executor.undo_log.current());
            tracing::debug!(learned, straight, whole, "Request that may run without the model next time");
        }

        // Persist a compact turn record to session-log.md for 1M+ token recall via memory_search!
        if !input.text.trim().is_empty() && !final_summary.trim().is_empty() && !self.hub.is_cancelled() {
            self.executor.memory.append_session_turn(&input.text, &final_summary);
        }

        // Publish only after both status and total duration are committed, so a
        // local task shorter than a UI frame cannot leave the UI showing Running.
        self.traces.push_event(&run_id, TraceEvent::new(offset + steps_taken,
            TraceEventKind::StatusUpdate, "Ready", "").with_duration(total_ms));

        if provider_blocked {
            used_provider = false;
        }
        // Preserve the active session between short commands (issue #25).
        let prewarm = used_provider
            && should_prewarm_standby_session(provider_turns_in_session, PRECOMPACT_TRIGGER_TURN);
        // Stop detaches the Codex thread. Replenish it while idle on Linux.
        #[cfg(target_os = "linux")]
        let prewarm = prewarm || (used_provider && replenish_stopped_codex(&cfg.provider, self.hub.is_cancelled()));
        if prewarm {
            let bg_providers = providers.clone();
            let bg_provider = cfg.provider.clone();
            if picked.is_some() {
                // The next task starts with the quick model again.
                cfg.pick_model(0);
            }
            let bg_model = cfg.model.clone();
            let bg_effort = cfg.reasoning_effort;
            let bg_prompt = build_turn_system_prompt(&cfg, &bg_model, bg_effort);
            tokio::spawn(async move {
                let _ = bg_providers
                    .warm_up_session(bg_provider, &bg_model, bg_effort, &bg_prompt)
                    .await;
            });
        }

        // Promote any background pre-compaction that completed before the run ended so the NEXT
        // utterance in this continuous session inherits it immediately!
        if let Some(ready) = precompact_slot.write().take() {
            if ready.is_fresh_for_generation(self.hub.intent_generation()) {
                compacted_memory = Some(ready);
            }
        }

        let mut history = prior_history;
        if !input.text.trim().is_empty()
            && !final_summary.trim().is_empty()
            && !is_placeholder_done(&final_summary)
        {
            match history.last_mut().filter(|last| last.goal == input.text) {
                // Said again, or already noted when the task before it was dropped.
                Some(last) if final_success => last.summary = final_summary.clone(),
                Some(_) => {}
                None => {
                    history.push(SessionTurn { goal: input.text.clone(), summary: final_summary.clone() });
                    total_history_turns += 1;
                }
            }
            if history.len() > 14 {
                let drop_n = history.len() - 14;
                history.drain(0..drop_n);
            }
        }

        Ok(AgentRunOutcome {
            latest_input: input,
            run_id,
            used_provider,
            provider_turns_in_session,
            model_signature,
            model_label,
            history,
            total_history_turns,
            compacted: compacted_memory,
            recent_actions,
            success: final_success,
            summary: final_summary,
            steps_taken,
            cancel_epoch,
            pending_tasks: if self.hub.is_cancelled() { Vec::new() } else { pending },
            task_record: if self.hub.is_cancelled() { None } else { Some(task_record) },
            total_ms,
            heard: Default::default(),
        })
    }

    fn record_snapshot_visit(&self, snap: &UiSnapshot) {
        if opendive_uia::is_self_window(&snap.window) || snap.window.title.trim().is_empty() {
            return;
        }
        let doc_url = snap
            .nodes
            .iter()
            .find(|n| n.role == "doc")
            .and_then(|n| n.value.as_deref())
            .filter(|v| v.contains("://"));
        let active_tab = snap
            .browser_tabs
            .iter()
            .find(|t| t.is_selected)
            .map(|t| t.title.as_str())
            .unwrap_or("");
        self.executor.memory.record_visit(
            doc_url,
            active_tab,
            &snap.window.title,
            &snap.window.process_name,
        );
        if let Some(ref sync) = self.context_sync {
            let mut labels = Vec::with_capacity(48);
            for w in snap.open_windows.iter().take(10) {
                if !w.title.trim().is_empty() {
                    labels.push(w.title.clone());
                }
                let proc_clean = w
                    .process_name
                    .strip_suffix(".exe")
                    .or_else(|| w.process_name.strip_suffix(".EXE"))
                    .unwrap_or(&w.process_name);
                if !proc_clean.is_empty() {
                    labels.push(proc_clean.to_string());
                }
            }
            for t in snap.browser_tabs.iter().take(12) {
                if !t.title.trim().is_empty() {
                    labels.push(t.title.clone());
                }
            }
            for n in snap.nodes.iter().take(24) {
                if !n.name.trim().is_empty() {
                    labels.push(n.name.clone());
                }
            }
            sync(&snap.window.title, labels);
        }
    }

    async fn settle_delayed_toggle(
        &self,
        action: &mut crate::executor::ExecutedAction,
        fallback_snap: Option<&UiSnapshot>,
        args: &serde_json::Value,
        action_started: Instant,
        full_uia_count: &mut usize,
    ) -> bool {
        if action.tool != "toggle" {
            return true;
        }
        let (Some(wanted), Some(name)) = (args["expect_checked"].as_bool(), args["name"].as_str()) else {
            return true;
        };
        const SETTLE_BUDGET_MS: u64 = 900;
        loop {
            let elapsed_ms = action_started.elapsed().as_millis() as u64;
            let snap = action.new_snapshot.as_ref().or(fallback_snap);
            let check = match snap {
                Some(s) => crate::verify::verify_delayed_toggle(s, name, wanted, elapsed_ms, SETTLE_BUDGET_MS),
                None => crate::verify::VerificationCheck::uncertain(
                    "Toggle state is unavailable. Do not re-click.",
                ),
            };
            match check.state {
                VerificationState::Verified => {
                    action.observed_effect = true;
                    return true;
                }
                VerificationState::Checking if elapsed_ms < SETTLE_BUDGET_MS => {
                    let wait_ms = (SETTLE_BUDGET_MS - elapsed_ms).min(150);
                    tokio::select! {
                        biased;
                        _ = self.hub.cancelled() => return false,
                        _ = tokio::time::sleep(Duration::from_millis(wait_ms)) => {}
                    }
                    *full_uia_count += 1;
                    let next_snap = tokio::select! {
                        biased;
                        _ = self.hub.cancelled() => return false,
                        snap = self.executor.uia.snapshot_foreground(90) => snap.ok(),
                    };
                    if next_snap.is_some() {
                        action.new_snapshot = next_snap;
                    }
                }
                _ => {
                    action.observed_effect = false;
                    return true;
                }
            }
        }
    }

    fn note_part(&self, run_id: &str, step: usize, part: &SteerEvent) {
        self.traces.update_goal(run_id, &part.text);
        self.live_status.write().goal = part.text.clone();
        self.traces.push_event(run_id, TraceEvent::new(step, TraceEventKind::WordSteer,
            "Working on this part while the user goes on", &part.text));
    }

    fn apply_steer_event(
        &self,
        run_id: &str,
        step: usize,
        ev: &SteerEvent,
        input: &mut SteerEvent,
        committed_prefix: &mut String,
        notes: &mut Vec<String>,
    ) {
        match ev.source {
            SteerSource::VoicePartial
            | SteerSource::VoiceFinal
            | SteerSource::TextPartial
            | SteerSource::TextFinal => {
                // D4.1 §3: Unchanged UtteranceEnd marks speech final without duplicating goal/notes!
                #[cfg(target_os = "linux")]
                if consume_unchanged_end(input, ev) {
                    return;
                }
                #[cfg(not(target_os = "linux"))]
                if is_unchanged_end(ev) {
                    input.is_final = true;
                    input.revision = ev.revision.max(input.revision);
                    return;
                }
                // D4.2: Never append standalone courtesy acknowledgments ("Thank you.", "Nice")
                // to an active goal!
                if agenda::is_standalone_acknowledgment(&ev.text) {
                    return;
                }
                apply_cumulative_voice_update(input, committed_prefix, ev);
                self.traces.update_goal(run_id, &input.text);
                self.live_status.write().goal = input.text.clone();
                let label = if ev.is_final {
                    "Final Utterance Steer"
                } else {
                    "Live 3-Word Steer"
                };
                self.traces.push_event(
                    run_id,
                    TraceEvent::new(
                        step,
                        TraceEventKind::WordSteer,
                        format!("{} ({} words)", label, input.word_count),
                        format!(
                            "Full: \"{}\"{}",
                            input.text,
                            ev.delta
                                .as_deref()
                                .map(|d| format!(" | New: \"{}\"", d))
                                .unwrap_or_default()
                        ),
                    ),
                );
                notes.push(format!("[LIVE USER STEER]: Full cumulative goal is now: \"{}\"", input.text));
            }
            SteerSource::DomChange => {
                self.traces.push_event(
                    run_id,
                    TraceEvent::new(step, TraceEventKind::DomChangeSteer, "Live UIA DOM Change", &ev.text),
                );
                notes.push(format!("[DOM CHANGED]:\n{}", ev.text));
            }
            SteerSource::SystemRecovery => {
                notes.push(format!("[SYSTEM]: {}", ev.text));
            }
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod linux_progress_tests {
    use super::*;
    use opendive_cursor::cv_watch::{CV_H, CV_W, LumaFrame};

    fn step(tool: &str) -> PlannedStep {
        PlannedStep { tool: tool.into(), args: serde_json::json!({}) }
    }

    fn frame(x: usize) -> ((u32, u32), LumaFrame) {
        let mut pixels = vec![0; CV_W * CV_H];
        for y in 20..24 {
            pixels[y * CV_W + x..y * CV_W + x + 3].fill(180);
        }
        ((640, 360), LumaFrame::from_luma(7, (40, 10, 640, 360), pixels))
    }

    #[test]
    fn repeated_key_batches_with_visual_effect_survive_static_dom() {
        let mut progress = Progress::default();
        let (key, wait, shot) = (step("hotkey"), step("wait"), step("screenshot"));
        assert!(!progress.stalled("play"));
        progress.observe_input(&shot, false, false, Some(frame(20)));
        for turn in 1..=140 {
            assert!(!progress.stalled("play"));
            for i in 1..=6 {
                progress.observe_input(&key, false, false, None);
                if turn % 2 == 0 && (i == 2 || i == 6) {
                    progress.observe_input(&wait, false, true, None);
                }
            }
            assert!(progress.observe_input(&shot, false, false, Some(frame(20 + turn % 30))));
        }
        for _ in 0..3 {
            assert!(!progress.stalled("play"));
            progress.observe_input(&key, false, false, None);
            assert!(!progress.observe_input(&shot, false, false, Some(frame(40))));
        }
        assert!(progress.stalled("play"));
    }

    #[test]
    fn passive_animation_and_changed_crop_do_not_reset_the_guard() {
        let mut progress = Progress::default();
        let shot = step("screenshot");
        assert!(!progress.stalled("play"));
        progress.observe_input(&shot, false, false, Some(frame(20)));
        progress.observe_input(&step("hotkey"), false, false, None);
        let mut moved = frame(40);
        moved.1.bounds.0 += 8;
        assert!(!progress.observe_input(&shot, false, false, Some(moved)));
        for i in 0..3 {
            assert!(!progress.stalled("play"));
            assert!(!progress.observe_input(&step("wait"), true, true, None));
            assert!(!progress.observe_input(&shot, false, false, Some(frame(20 + i))));
        }
        assert!(progress.stalled("play"));
    }

    #[test]
    fn blocked_input_after_three_views_gets_one_recovery_turn() {
        let mut progress = Progress::default();
        for args in [
            serde_json::json!({"scope":"window","resolution":"480p"}),
            serde_json::json!({"region":[10,20,600,400],"resolution":"480p"}),
            serde_json::json!({"region":[10,20,600,400],"resolution":"360p"}),
        ] {
            assert!(!progress.stalled("play"));
            progress.observe_input(&PlannedStep { tool: "screenshot".into(), args }, false, false, Some(frame(20)));
        }
        assert!(!progress.stalled("play"));
        progress.input_failed("click");
        assert!(!progress.stalled("play"));
        progress.input_failed("click");
        assert!(progress.stalled("play"));
    }
}

/// Match the normal turn instructions so the first turn can reuse the standby thread.
pub fn standby_system_prompt(cfg: &AppConfig) -> String {
    build_turn_system_prompt(cfg, &cfg.model, cfg.reasoning_effort)
}

/// The end of every request.
const REPLY_NOW: &str = "\nReply with ONE JSON object. If your steps complete the request, the last of them is {\"tool\":\"done\",\"args\":{\"summary\":\"...\"}}. If the result above already shows it is complete, reply {\"done\":\"<summary>\"}:";

fn build_turn_system_prompt(cfg: &AppConfig, model: &str, effort: opendive_core::ReasoningEffort) -> String {
    // The same text as for the model it starts with, so Claude can be given it ahead.
    let model = if cfg.picks_model() && model == opendive_core::AUTO_MODEL { opendive_core::CLAUDE_MODELS[0] } else { model };
    let base = crate::model_profile::ModelPromptProfile::for_model(&cfg.provider, model, effort)
        .build_system_prompt(crate::prompt::core_system_prompt());
    let own: String = cfg.voice.own_words.trim().chars().filter(|c| !c.is_control()).take(600).collect();
    let base = if own.is_empty() { base } else { format!("{base}\nNAMES THE USER OFTEN SAYS (speech recognition may misspell them): {own}\n") };
    if cfg.shows_answers_on_screen() {
        base + crate::prompt::ON_SCREEN_ANSWERS
    } else {
        base
    }
}

#[cfg(target_os = "linux")]
fn replenish_stopped_codex(provider: &opendive_core::ProviderKind, stopped: bool) -> bool {
    stopped && *provider == opendive_core::ProviderKind::Codex
}

fn should_prewarm_standby_session(turns_in_session: usize, precompact_trigger_turn: usize) -> bool {
    turns_in_session + 1 >= precompact_trigger_turn
}

fn panel_clock_ms() -> u64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}
