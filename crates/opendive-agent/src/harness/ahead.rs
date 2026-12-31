//! Acting while the user is still speaking: `run_chain` without a model, `think_ahead` with plans by Claude.

use super::*;

pub(super) enum ChainEnd {
    Finished,
    Planner,
    Cancelled,
    Change(Change),
}

/// What came of planning while the user was speaking.
pub(super) struct ThinkAhead {
    pub(super) log: Vec<String>,
    pub(super) action_ms: u64,
    pub(super) first_dispatch: Option<Instant>,
    pub(super) plans: usize,
    pub(super) draft: Option<ReadyPlan>,
    /// The conversation goes on from the plan, all of which is done.
    pub(super) adopted: bool,
    /// Every part of the sentence was carried out from the words alone.
    pub(super) covered: bool,
    pub(super) end: ChainEnd,
}

/// The plan for the finished sentence, without the steps that were done meanwhile.
pub(super) struct ReadyPlan {
    pub(super) words: String,
    pub(super) turn: opendive_providers::AheadTurn,
    pub(super) rest: String,
    /// The screen it was made for.
    pub(super) screen: Option<UiSnapshot>,
}

pub(super) fn done_while_speaking(log: &[String]) -> String {
    format!("Already carried out while the user was speaking:\n- {}\nDo not repeat it. Continue with the rest of the request, or finish with done if nothing is left.\n", log.join("\n- "))
}

pub(super) struct ChainRun {
    pub(super) log: Vec<String>,
    pub(super) action_ms: u64,
    pub(super) first_dispatch: Option<Instant>,
    pub(super) end: ChainEnd,
}

impl AgentHarness {
    /// Carries out the parts of the sentence that need no model, while the rest is still being spoken.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn run_chain(
        &self, run_id: &str, step: usize, cfg: &AppConfig, cancel_epoch: u64, exec_gate: &mut ExecutionGate,
        done: &mut Vec<crate::chain::Step>, input: &mut SteerEvent, committed_prefix: &mut String, notes: &mut Vec<String>,
        steer_rx: &mut Speech<'_>,
    ) -> ChainRun {
        use crate::chain::{self, Next};
        let mut run = ChainRun { log: Vec::new(), action_ms: 0, first_dispatch: None, end: ChainEnd::Planner };
        let mut before_open: Option<WindowInfo> = None;
        run.end = 'chain: loop {
            let mut heard = Vec::new();
            while let Ok(ev) = steer_rx.try_recv() {
                heard.push(ev);
            }
            if heard.is_empty() {
                let mut next = chain::next(&input.text, input.is_final, done, Some(&self.executor.apps));
                if cfg.learn_routines && next == Next::Planner {
                    if !input.is_final && self.habits.may_become(&input.text) {
                        next = Next::Wait;
                    } else if let Some(steps) = self.habits.steps(&input.text).filter(|_| input.is_final) {
                        break self.run_habit(run_id, step, cfg, cancel_epoch, exec_gate, done, &steps, input, &mut run, &mut before_open).await;
                    }
                }
                match next {
                    Next::Finished => break ChainEnd::Finished,
                    Next::Planner => break ChainEnd::Planner,
                    Next::Wait => {
                        // Loose words are understood elsewhere, and there they need not wait for their end.
                        if !input.is_final && !(cfg.learn_routines && self.habits.may_become(&input.text)) && cfg.think_ahead && ProviderEngine::can_think_ahead(&cfg.provider)
                            && (chain::is_lost(&input.text, done, Some(&self.executor.apps))
                                || chain::next(&input.text, true, done, Some(&self.executor.apps)) == Next::Planner
                                    && crate::scout::scout(&input.text, false, Some(&self.executor.apps)).steps.iter()
                                        .any(|s| !done.iter().any(|d| d.tool == s.tool && d.args == s.args)))
                        {
                            break ChainEnd::Planner;
                        }
                        if let Some(query) = chain::upcoming_video(&input.text, done) {
                            tokio::spawn(async move { opendive_providers::web::first_video(&query).await });
                        }
                        match await_pending_speech_or_cancel(steer_rx, input, &self.hub, Duration::from_secs(4)).await {
                        PendingSpeechWake::Cancelled => break ChainEnd::Cancelled,
                        PendingSpeechWake::LostStream => break ChainEnd::Planner,
                        PendingSpeechWake::Event(ev) => heard.push(ev),
                        }
                    }
                    Next::Run(next) => {
                        let began = Instant::now();
                        run.first_dispatch.get_or_insert(began);
                        let result = tokio::select! {
                            biased;
                            _ = self.hub.cancelled() => {
                                let _ = emergency_release_all_inputs();
                                exec_gate.on_cancel();
                                break ChainEnd::Cancelled;
                            }
                            result = self.chain_step(run_id, step, cfg, cancel_epoch, exec_gate, &next, done.last(), &mut before_open) => result,
                        };
                        let took = began.elapsed().as_millis() as u64;
                        run.action_ms += took;
                        match result {
                            Ok(summary) => {
                                let when = if input.is_final { "" } else { ", while speaking" };
                                self.traces.push_event(run_id, TraceEvent::new(step, TraceEventKind::ToolResult,
                                    format!("{summary}{when}"), &next.clause).with_duration(took));
                                run.log.push(format!("{summary} ({took} ms{when})"));
                                done.push(next);
                            }
                            Err(e) => {
                                self.traces.push_event(run_id, TraceEvent::new(step, TraceEventKind::Error,
                                    "Local action failed", e.to_string()).with_duration(took));
                                run.log.push(format!("Not done: \"{}\" ({e})", next.clause));
                                break ChainEnd::Planner;
                            }
                        }
                    }
                }
            }
            for ev in heard.into_iter().filter(SteerEvent::is_user_intent) {
                if agenda::is_stale_revision(input, &ev) {
                    continue;
                }
                if !ev.extends(input) {
                    if let Some(change) = agenda::route(input, &ev) {
                        self.hub.bump_intent_generation();
                        break 'chain ChainEnd::Change(change);
                    }
                }
                self.apply_steer_event(run_id, step, &ev, input, committed_prefix, notes);
            }
        };
        run
    }

    /// Whether these words have worked before, or may become words that have.
    pub(super) fn is_known(&self, cfg: &AppConfig, input: &SteerEvent) -> bool {
        cfg.learn_routines && if input.is_final { self.habits.steps(&input.text).is_some() } else { self.habits.may_become(&input.text) }
    }

    /// Repeats what has worked for these words before. If something is different this time, the model goes on.
    #[allow(clippy::too_many_arguments)]
    async fn run_habit(
        &self, run_id: &str, step: usize, cfg: &AppConfig, cancel_epoch: u64, exec_gate: &mut ExecutionGate, done: &mut Vec<crate::chain::Step>,
        steps: &[crate::habits::Step], input: &SteerEvent, run: &mut ChainRun, before_open: &mut Option<WindowInfo>,
    ) -> ChainEnd {
        self.habits.used(&input.text);
        // The first parts may have run while they were being said.
        let already = done.iter().zip(steps).take_while(|(d, s)| d.tool == s.tool && d.args == s.args).count();
        if already < done.len() { return ChainEnd::Planner; }
        for next in &steps[already..] {
            let Some(tool) = crate::habits::tool_name(&next.tool) else { return ChainEnd::Planner };
            let next = crate::chain::Step { clause: input.text.clone(), tool, args: next.args.clone() };
            let began = Instant::now();
            run.first_dispatch.get_or_insert(began);
            let result = tokio::select! {
                biased;
                _ = self.hub.cancelled() => {
                    let _ = emergency_release_all_inputs();
                    exec_gate.on_cancel();
                    return ChainEnd::Cancelled;
                }
                result = self.chain_step(run_id, step, cfg, cancel_epoch, exec_gate, &next, done.last(), before_open) => result,
            };
            let took = began.elapsed().as_millis() as u64;
            run.action_ms += took;
            match result {
                Ok(summary) => {
                    self.traces.push_event(run_id, TraceEvent::new(step, TraceEventKind::ToolResult, format!("{summary}, as last time"), &next.clause).with_duration(took));
                    run.log.push(format!("{summary} ({took} ms, as last time)"));
                    done.push(next);
                }
                Err(e) => {
                    self.habits.forget(&input.text);
                    self.traces.push_event(run_id, TraceEvent::new(step, TraceEventKind::Error, "It worked differently last time", e.to_string()).with_duration(took));
                    run.log.push(format!("Not done: {} {} ({e})", next.tool, next.args));
                    return ChainEnd::Planner;
                }
            }
        }
        ChainEnd::Finished
    }

    /// Waits until the control with this name can be used.
    async fn control_named(&self, name: &str) -> anyhow::Result<UiSnapshot> {
        let until = Instant::now() + Duration::from_secs(6);
        loop {
            let now = self.executor.uia.snapshot_foreground(200).await?;
            if now.nodes.iter().any(|n| n.name.trim() == name && n.is_enabled) { return Ok(now); }
            anyhow::ensure!(Instant::now() < until, "there is no \"{name}\"");
            tokio::time::sleep(Duration::from_millis(120)).await;
        }
    }

    /// Lets the model plan the sentence while it is being spoken. Harmless steps that are certain run at once,
    /// and the plan for the finished sentence comes back.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn think_ahead(
        &self, run_id: &str, step: usize, cfg: &AppConfig, providers: &ProviderEngine, cancel_epoch: u64, exec_gate: &mut ExecutionGate,
        input: &mut SteerEvent, committed_prefix: &mut String, notes: &mut Vec<String>,
        steer_rx: &mut Speech<'_>, context: &str, done_before: &str, snap: &mut Option<UiSnapshot>,
        picked: Option<usize>, drafts: bool, scouted: &mut Vec<opendive_providers::PlannedStep>,
    ) -> ThinkAhead {
        use crate::foresight::{Draft, Foresight, Move, same_step};
        let mut run = ThinkAhead { log: Vec::new(), action_ms: 0, first_dispatch: None, plans: 0, draft: None, adopted: false, covered: false, end: ChainEnd::Planner };
        let mut plans = Foresight::new(ProviderEngine::plans_for(&cfg.provider, cfg.api()));
        let mut done: Vec<opendive_providers::PlannedStep> = Vec::new();
        // Steps of a plan, with the words it was made for.
        let mut searched: Vec<(String, opendive_providers::PlannedStep)> = Vec::new();
        // Steps that must not run ahead, because they could change or send something.
        let mut held: Vec<opendive_providers::PlannedStep> = Vec::new();
        let give_up = Duration::from_secs(4);
        let seen = snap.clone();
        let mut warmed = picked;
        let mut failed = false;
        run.end = 'speech: loop {
            // What is clear from the words alone does not wait for a plan, nor for the parts before it.
            let clear = crate::scout::scout(&input.text, input.is_final, Some(&self.executor.apps));
            if let Some(next) = clear.steps.iter().find(|s| !scouted.contains(s)) {
                scouted.push(next.clone());
                // A plan has already done it in its own words.
                if done.iter().any(|d| crate::foresight::replaces(d, next))
                    || searched.iter().any(|(planned, d)| crate::foresight::looked_up(planned, d, next)) { continue; }
                let began = Instant::now();
                let result = tokio::select! {
                    biased;
                    _ = self.hub.cancelled() => {
                        let _ = emergency_release_all_inputs();
                        exec_gate.on_cancel();
                        break ChainEnd::Cancelled;
                    }
                    result = self.foreseen_step(run_id, step, cfg, cancel_epoch, exec_gate, next, &input.text, seen.as_ref(), snap) => result,
                };
                let took = began.elapsed().as_millis() as u64;
                match result {
                    Ok(Some(summary)) => {
                        run.first_dispatch.get_or_insert(began);
                        run.action_ms += took;
                        let when = if input.is_final { "" } else { ", while speaking" };
                        self.traces.push_event(run_id, TraceEvent::new(step, TraceEventKind::ToolResult,
                            format!("{summary}{when}"), &input.text).with_duration(took));
                        run.log.push(format!("{} {}: {summary}", next.tool, next.args));
                        done.push(next.clone());
                    }
                    Ok(None) => failed = true,
                    Err(e) => {
                        failed = true;
                        self.traces.push_event(run_id, TraceEvent::new(step, TraceEventKind::Error, "Early step failed", e.to_string()));
                    }
                }
                continue;
            }
            if clear.complete && !failed && !run.log.is_empty() {
                run.covered = true;
                break ChainEnd::Finished;
            }
            // Harder work goes to a stronger model once the sentence is over. Until then the quick one still
            // finds the first steps.
            let demand = crate::model_profile::demand(&input.text);
            if warmed.is_some_and(|w| demand > w) {
                warmed = Some(demand);
                let (providers, mut cfg) = (providers.clone(), cfg.clone());
                cfg.pick_model(demand);
                tokio::spawn(async move {
                    let prompt = build_turn_system_prompt(&cfg, &cfg.model, cfg.reasoning_effort);
                    providers.also_warm_up(&cfg.provider, &cfg.model, cfg.reasoning_effort, &prompt).await;
                });
            }
            // The model has heard that the user is at something else by now, however they said it.
            let finished = plans.finished_part().filter(|_| !input.is_final);
            if finished.is_some_and(|words| steer_rx.take_named_part(input, &words, Some(&self.executor.apps))) {
                notes.retain(|note| !note.starts_with("[LIVE USER STEER]"));
                self.note_part(run_id, step, input);
                plans.changed = Instant::now();
                if !drafts || drawing_request(&input.text) || picked.is_some_and(|p| crate::model_profile::demand(&input.text) > p) {
                    plans.stop_all();
                } else {
                    plans.settle_on(&input.text);
                }
                continue;
            }
            let for_later = !drafts || warmed != picked || drawing_request(&input.text);
            let next = if input.is_final || !drafts && !crate::chain::may_hold_parts(&input.text) { Move::Wait } else { plans.next_move(&input.text) };
            if next != Move::Wait {
                if next == Move::Replace {
                    plans.stop_oldest();
                }
                plans.lend();
                let report = if run.log.is_empty() { done_before.to_string() } else { [done_before, &done_while_speaking(&run.log)].concat() };
                let part = if input.is_final { &input.text } else { crate::foresight::complete_part(&input.text) };
                let request = if drafts {
                    self.draft_request(cfg, part, context, &report, plans.latest_step(), snap.as_ref())
                } else {
                    parts_request(cfg, part)
                };
                let (tx, deltas) = mpsc::unbounded_channel();
                match providers.think_ahead(&cfg.provider, cfg.api(), request, tx).await {
                    Ok(turn) => plans.add(Draft::new(part, done.len(), turn, deltas, snap.clone())),
                    Err(_) => break ChainEnd::Planner,
                }
            }
            let ripe = if input.is_final { plans.next_step(&done) } else { plans.agreed(&input.text, &done) };
            if let Some(ripe) = ripe.filter(|s| !held.iter().any(|h| same_step(h, s))) {
                let began = Instant::now();
                let mut now = ripe.clone();
                crate::plan_guard::follow_control(&mut now, plans.screen_for(&ripe), snap.as_ref());
                let result = tokio::select! {
                    biased;
                    _ = self.hub.cancelled() => {
                        let _ = emergency_release_all_inputs();
                        exec_gate.on_cancel();
                        break ChainEnd::Cancelled;
                    }
                    result = self.foreseen_step(run_id, step, cfg, cancel_epoch, exec_gate, &now, &input.text, seen.as_ref(), snap) => result,
                };
                match result {
                    Ok(Some(summary)) => {
                        let took = began.elapsed().as_millis() as u64;
                        run.first_dispatch.get_or_insert(began);
                        run.action_ms += took;
                        let when = if input.is_final { "" } else { ", while speaking" };
                        self.traces.push_event(run_id, TraceEvent::new(step, TraceEventKind::ToolResult,
                            format!("{summary}{when}"), &input.text).with_duration(took));
                        run.log.push(format!("{} {}: {summary}", ripe.tool, ripe.args));
                        searched.push((plans.planned_words().to_string(), ripe.clone()));
                        done.push(ripe);
                    }
                    Ok(None) => held.push(ripe),
                    Err(e) => {
                        self.traces.push_event(run_id, TraceEvent::new(step, TraceEventKind::Error, "Early step failed", e.to_string()));
                        run.log.push(format!("{} {} failed: {e}", ripe.tool, ripe.args));
                        break ChainEnd::Planner;
                    }
                }
                continue;
            }
            if input.is_final && plans.finished() {
                break ChainEnd::Planner;
            }
            let mut heard = Vec::new();
            while let Ok(ev) = steer_rx.try_recv() {
                heard.push(ev);
            }
            if heard.is_empty() {
                let quiet = plans.changed.elapsed();
                if quiet >= give_up {
                    break ChainEnd::Planner;
                }
                tokio::select! {
                    biased;
                    _ = self.hub.cancelled() => break ChainEnd::Cancelled,
                    ev = next_user_intent(steer_rx, input) => match ev {
                        Some(ev) => heard.push(ev),
                        None => break ChainEnd::Planner,
                    },
                    _ = plans.read() => {}
                    // The rules for a pause depend on the time alone.
                    _ = tokio::time::sleep(Duration::from_millis(50)) => {}
                }
            }
            for ev in heard.into_iter().filter(SteerEvent::is_user_intent) {
                if agenda::is_stale_revision(input, &ev) {
                    continue;
                }
                if !ev.extends(input) {
                    if let Some(change) = agenda::route(input, &ev) {
                        self.hub.bump_intent_generation();
                        break 'speech ChainEnd::Change(change);
                    }
                }
                let before = crate::foresight::words(&input.text);
                self.apply_steer_event(run_id, step, &ev, input, committed_prefix, notes);
                // The user is at the next part. A plan for the ones before it may be ready.
                if steer_rx.take_finished_part(input, Some(&self.executor.apps)) {
                    notes.retain(|note| !note.starts_with("[LIVE USER STEER]"));
                    self.note_part(run_id, step, input);
                }
                if crate::foresight::words(&input.text) != before {
                    plans.changed = Instant::now();
                    // The words may turn out to need no model at all.
                    if run.log.is_empty() && done_before.is_empty()
                        && (self.is_known(cfg, input)
                            || crate::chain::begins(&input.text, input.is_final, Some(&self.executor.apps))
                            || crate::local::early_launch(input, Some(&self.executor.apps)).is_some())
                    {
                        break 'speech ChainEnd::Finished;
                    }
                }
                if input.is_final {
                    // Without a plan for these words, the loop ends once what is clear from them is done.
                    if for_later || drawing_request(&input.text) || picked.is_some_and(|p| crate::model_profile::demand(&input.text) > p) {
                        plans.stop_all();
                    } else {
                        plans.settle_on(&input.text);
                    }
                }
            }
        };
        run.plans = plans.count;
        if matches!(run.end, ChainEnd::Planner) && input.is_final && plans.finished() {
            if let Some(plan) = plans.take() {
                match plan.rest(&done) {
                    Some(rest) => run.draft = Some(ReadyPlan { words: plan.words.clone(), rest, screen: plan.screen.clone(), turn: plan.into_turn() }),
                    // Everything in it is done. The model only has to look at the result.
                    None => { let _ = providers.adopt(plan.into_turn()).await; run.adopted = true; }
                }
            }
        }
        run
    }

    /// Asks for a plan as if the user had finished speaking.
    pub(super) fn draft_request(
        &self, cfg: &AppConfig, text: &str, context: &str, done: &str, earlier: Option<&opendive_providers::PlannedStep>,
        snap: Option<&UiSnapshot>,
    ) -> TurnRequest {
        let mut prompt = String::with_capacity(2048);
        #[cfg(target_os = "linux")]
        if !opendive_voice::audience::addressed(text) {
            prompt.push_str("This is live microphone speech. Only for clear background conversation or speech to someone else, return exactly {\"ignore\":true}.\n");
        }
        prompt.push_str(&format!("USER GOAL: {}\n", text));
        prompt.push_str("[DRAFT]: The user may still be speaking. Plan the words above as a complete request, all steps in order. If they are not a request yet, reply {\"steps\":[]}. Begin a plan with \"sure\": how many of its first steps stay exactly right no matter how the sentence goes on, 0 if more words could still change the first one. Example: {\"sure\":1,\"steps\":[...]}. If the steps complete the request, the last one is done.\n");
        if crate::chain::may_hold_parts(text) {
            prompt.push_str(FINISHED_PART);
        }
        if let Some(step) = earlier {
            prompt.push_str(&format!("The previous draft began with {{\"tool\":\"{}\",\"args\":{}}}. If that is still right, use exactly the same step again.\n", step.tool, step.args));
        }
        if !done.is_empty() {
            prompt.push_str(&format!("LAST RESULT:\n{done}\n"));
        }
        prompt.push_str(context);
        if cfg!(windows) && cfg.pointer_independent_mode {
            prompt.push_str("Keep the user's mouse free. Prefer named UIA controls, set_value, select, toggle and accessible scroll. Use drags, drawing and clicks by coordinates only when no control does the job.\n");
        }
        if let Some(snap) = snap {
            if let Some(notes) = opendive_core::AppNotesStore::load().context_for_app(&snap.window.process_name, &snap.window.title) {
                prompt.push_str(&notes);
                prompt.push('\n');
            }
            prompt.push_str("\nCURRENT SCREEN UIA DOM:\n");
            prompt.push_str(&snap.to_compact_prompt(90));
        }
        prompt.push_str(REPLY_NOW);
        let (process, title) = snap.map_or(("", ""), |s| (s.window.process_name.as_str(), s.window.title.as_str()));
        let addendum = crate::prompt::lazy_app_addendum(process, title, text);
        if !addendum.is_empty() {
            prompt.push_str(&format!("\n{addendum}\n"));
        }
        TurnRequest {
            system_prompt: standby_system_prompt(cfg), prompt, images: Vec::new(), model: cfg.model.clone(),
            effort: cfg.reasoning_effort, codex_fast: false, new_session: true,
        }
    }

    /// Carries out a step two plans agree on, or nothing if it could change or send something.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn foreseen_step(
        &self, run_id: &str, step: usize, cfg: &AppConfig, cancel_epoch: u64, exec_gate: &mut ExecutionGate,
        next: &opendive_providers::PlannedStep, goal: &str, seen: Option<&UiSnapshot>, snap: &mut Option<UiSnapshot>,
    ) -> anyhow::Result<Option<String>> {
        let at_once = !cfg.confirm_dialog_enabled && snap.as_ref().is_none_or(|now| {
            crate::guard::DocumentGuard::default().check(seen, now, &next.tool, &next.args).is_ok()
        });
        let allowed = if at_once {
            crate::plan_guard::can_act_at_once(next, snap.as_ref())
        } else {
            crate::plan_guard::is_safe_early_stream_action(next, snap.as_ref())
                && self.executor.approval_label(&next.tool, &next.args, snap.as_ref()).is_none()
        };
        if !allowed || crate::plan_guard::against_the_goal(goal, next, snap.as_ref()).is_some() {
            return Ok(None);
        }
        if is_mutating_desktop_tool(&next.tool) && !crate::guard::switches_window(&next.tool, &next.args) && next.tool != "scroll" {
            // The control was chosen on this window.
            let now = self.executor.uia.foreground_window_info().await?;
            if snap.as_ref().is_none_or(|s| s.window.hwnd != now.hwnd || s.window.title != now.title) {
                return Ok(None);
            }
        }
        let key = ActionKey { run_id: run_id.to_string(), plan_revision: exec_gate.next_plan_revision(), seq: 1 };
        let verdict = exec_gate.check_and_commit(&DispatchCheck {
            key,
            action_cancel_generation: cancel_epoch, current_cancel_generation: self.hub.cancel_epoch(),
            action_dom_generation: exec_gate.dom_generation(), provider_ready: true, tool: &next.tool, args: &next.args,
            bound_window: None, current_window: None, consequential_authorized: at_once,
        });
        if verdict != GateVerdict::Allow {
            return Ok(None);
        }
        self.live_status.write().begin_tool(&next.tool, &next.args);
        self.traces.push_event(run_id, TraceEvent::new(step, TraceEventKind::ToolCall,
            format!("Ahead · {}", next.tool), "").with_tool(&next.tool, next.args.clone()));
        let action = self.executor.execute_observed(&next.tool, &next.args, snap.as_ref(), cfg, false, Some(self.hub.clone())).await?;
        anyhow::ensure!(!action.aborted_by_user, "stopped by the user");
        *snap = match action.new_snapshot {
            Some(new) => Some(new),
            None => self.executor.uia.snapshot_foreground(90).await.ok(),
        };
        exec_gate.note_dom_refreshed();
        Ok(Some(if action.output.is_empty() { action.summary } else { action.output }))
    }

    /// Starts the model's session in the background, so it is ready when the first part is done.
    pub(super) fn warm_planner(&self, cfg: &AppConfig) {
        let (providers, cfg) = (self.providers.clone(), cfg.clone());
        tokio::spawn(async move {
            let prompt = build_turn_system_prompt(&cfg, &cfg.model, cfg.reasoning_effort);
            let _ = providers.warm_up_session(cfg.provider.clone(), &cfg.model, cfg.reasoning_effort, &prompt).await;
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn chain_step(
        &self, run_id: &str, step: usize, cfg: &AppConfig, cancel_epoch: u64, exec_gate: &mut ExecutionGate,
        next: &crate::chain::Step, previous: Option<&crate::chain::Step>, before_open: &mut Option<WindowInfo>,
    ) -> anyhow::Result<String> {
        if next.tool == "answer" {
            return Ok(next.args["text"].as_str().unwrap_or("").to_string());
        }
        let mut tool = next.tool;
        let mut args = next.args.clone();
        if tool == "play_video" {
            let query = args["query"].as_str().unwrap_or("").to_string();
            // Without the video itself at least its search results come up.
            let url = opendive_providers::web::first_video(&query).await.unwrap_or_else(|e| {
                tracing::debug!("No direct video: {e:#}");
                format!("https://www.youtube.com/results?search_query={}", crate::local::encode_query_param(&query))
            });
            (tool, args) = ("open_url", serde_json::json!({"url": url}));
        }
        let opens = matches!(tool, "open_app" | "open_url" | "open_path" | "switch_tab");
        let mut snap = None;
        if opens {
            *before_open = self.executor.uia.foreground_window_info().await.ok();
        } else if let Some(name) = args["name"].as_str().filter(|_| matches!(tool, "click" | "select" | "toggle" | "expand" | "type_text")) {
            snap = Some(self.control_named(name).await?);
        } else if tool == "type_text" && args["here"] == true {
            let here = self.executor.uia.snapshot_foreground(90).await?;
            let writable = here.nodes.iter().any(|n| matches!(n.role.as_str(), "edit" | "doc") && n.has_focus);
            anyhow::ensure!(writable, "no text field is active");
            snap = Some(here);
        } else if tool == "type_text" {
            let app = previous.and_then(|p| p.args["app"].as_str()).unwrap_or("").to_lowercase();
            snap = Some(self.ready_to_type(&app, cfg).await?);
        } else if let Some(before) = before_open.take() {
            // The program opened a moment ago must be in front before it is scrolled.
            let since = Instant::now();
            while since.elapsed() < Duration::from_millis(1500) {
                if let Ok(now) = self.executor.uia.foreground_window_info().await {
                    if now.hwnd != before.hwnd || now.title != before.title { break; }
                }
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        }
        if tool == "scroll" && snap.is_none() {
            snap = self.executor.uia.snapshot_foreground(90).await.ok();
        }
        if cfg.confirm_dialog_enabled && self.executor.approval_label(tool, &args, snap.as_ref()).is_some() {
            anyhow::bail!("this needs a confirmation first");
        }
        let key = ActionKey { run_id: run_id.to_string(), plan_revision: exec_gate.next_plan_revision(), seq: 1 };
        let verdict = exec_gate.check_and_commit(&DispatchCheck {
            key, action_cancel_generation: cancel_epoch, current_cancel_generation: self.hub.cancel_epoch(),
            action_dom_generation: exec_gate.dom_generation(),
            // Nothing here comes from a model, so there is no reason to wait for one.
            provider_ready: true,
            tool: tool, args: &args, bound_window: None, current_window: None, consequential_authorized: false,
        });
        anyhow::ensure!(verdict == GateVerdict::Allow, "the action was not allowed");
        {
            let mut st = self.live_status.write();
            st.begin_tool(tool, &args);
            st.tool_history.push(format!("local · {}", tool));
            if st.tool_history.len() > 10 { st.tool_history.remove(0); }
        }
        self.traces.push_event(run_id, TraceEvent::new(step, TraceEventKind::ToolCall,
            format!("Local · {}", tool), "").with_tool(tool, args.clone()));
        let action = self.executor.execute_observed(tool, &args, snap.as_ref(), cfg, false, Some(self.hub.clone())).await?;
        anyhow::ensure!(!action.aborted_by_user, "stopped by the user");
        exec_gate.note_dom_refreshed();
        self.live_status.write().tool_text = format!("{} ({}ms)", action.summary, action.duration_ms);
        Ok(action.summary)
    }

    /// Waits for the program this sentence opened, and finds an empty place in it. Never types anywhere else.
    pub(super) async fn ready_to_type(&self, app: &str, cfg: &AppConfig) -> anyhow::Result<UiSnapshot> {
        let calculator = app.starts_with("calc");
        let belongs = |w: &WindowInfo| {
            let (process, title) = (w.process_name.to_lowercase(), w.title.to_lowercase());
            if calculator {
                process.contains("calc") || (process.contains("applicationframehost") && (title.contains("calc") || title.contains("rechner")))
            } else {
                process.contains("notepad")
            }
        };
        let since = Instant::now();
        let mut guard = crate::guard::DocumentGuard::default();
        let type_args = serde_json::json!({"text": "a"});
        let mut asked = false;
        let mut brought = 0;
        loop {
            if let Ok(snap) = self.executor.uia.snapshot_foreground(90).await {
                if belongs(&snap.window) {
                    let key = |keys: &str| serde_json::json!({"keys": keys});
                    if calculator {
                        if snap.nodes.iter().filter(|n| n.role == "btn").count() >= 10 {
                            // Clears a number that is still being entered.
                            self.executor.execute_observed("hotkey", &key("escape"), Some(&snap), cfg, false, Some(self.hub.clone())).await?;
                            return Ok(snap);
                        }
                    } else if snap.nodes.iter().any(|n| matches!(n.role.as_str(), "edit" | "doc") && n.has_focus) {
                        match guard.check(None, &snap, "type_text", &type_args) {
                            Ok(()) => return Ok(snap),
                            Err(reason) if asked => anyhow::bail!("{reason}"),
                            // An old document came up. Ask for a new one instead of changing it.
                            Err(_) => {
                                asked = true;
                                let new = key("ctrl+n");
                                let _ = guard.check(None, &snap, "hotkey", &new);
                                self.executor.execute_observed("hotkey", &new, Some(&snap), cfg, false, Some(self.hub.clone())).await?;
                                let old = snap.window;
                                let wait = Instant::now();
                                while wait.elapsed() < Duration::from_millis(1500) {
                                    if let Ok(now) = self.executor.uia.foreground_window_info().await {
                                        if now.hwnd != old.hwnd || now.title != old.title { break; }
                                    }
                                    tokio::time::sleep(Duration::from_millis(20)).await;
                                }
                            }
                        }
                    }
                }
            }
            // A task typed into OpenDive's own window leaves that in front, and Windows lets the program only blink.
            if since.elapsed() > Duration::from_millis(500) * (brought + 1) {
                brought += 1;
                let open = self.executor.uia.list_windows().await.unwrap_or_default();
                if open.iter().find(|w| w.is_foreground).is_none_or(opendive_uia::is_self_window)
                    && let Some(window) = open.iter().find(|w| belongs(w))
                {
                    let _ = opendive_cursor::manage_window_hwnd(window.hwnd, opendive_cursor::WindowAction::Focus);
                }
            }
            anyhow::ensure!(since.elapsed() < Duration::from_secs(6), "the program did not get ready for typing");
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }
}

pub(super) enum PendingSpeechWake {
    Event(SteerEvent),
    Cancelled,
    LostStream,
}

pub(super) async fn await_pending_speech_or_cancel(
    rx: &mut Speech<'_>,
    input: &SteerEvent,
    hub: &SteeringHub,
    timeout: Duration,
) -> PendingSpeechWake {
    tokio::select! {
        biased;
        _ = hub.cancelled() => PendingSpeechWake::Cancelled,
        ev = next_user_intent(rx, input) => match ev {
            Some(e) => PendingSpeechWake::Event(e),
            None => PendingSpeechWake::LostStream,
        },
        _ = tokio::time::sleep(timeout) => PendingSpeechWake::LostStream,
    }
}

pub(super) async fn next_user_intent(
    rx: &mut Speech<'_>,
    input: &SteerEvent,
) -> Option<SteerEvent> {
    loop {
        match rx.recv().await {
            Ok(ev) if ev.is_user_intent() => {
                if cfg!(target_os = "linux") && is_unchanged_end(&ev) && !confirms_partial(input, &ev) {
                    continue;
                }
                return Some(ev);
            }
            Err(tokio::sync::broadcast::error::RecvError::Closed) => return None,
            _ => {}
        }
    }
}

/// Lets the model hear where one instruction ends and the next begins. No list of verbs covers how people speak.
pub(super) const FINISHED_PART: &str = "First check, for this message only: do the words hold a complete instruction to make, write, draw, fill in or change something, and has the user already gone on to a separate request with words of its own that you can see here, in whatever wording (\"and then I'd also like\", \"ach und so nen\")? Then don't plan. Reply only {\"finished\":\"<the words up to the end of the last complete instruction, copied exactly from the first word>\"}. It is not separate if it adds a detail, a correction, another item of the same list or more of the text to be written or sent. Never end it in the middle of a phrase, and never repeat all the words. Instructions that only open, search or look something up don't count.\n";

/// Asks nothing but that, where a plan would first need a picture of the screen.
pub(super) fn parts_request(cfg: &AppConfig, text: &str) -> TurnRequest {
    TurnRequest {
        system_prompt: standby_system_prompt(cfg),
        prompt: format!("USER GOAL: {text}\n[DRAFT]: The user is still speaking. {FINISHED_PART}In all other cases reply {{\"steps\":[]}}. Reply with ONE JSON object:"),
        images: Vec::new(), model: cfg.model.clone(), effort: cfg.reasoning_effort, codex_fast: false, new_session: true,
    }
}
