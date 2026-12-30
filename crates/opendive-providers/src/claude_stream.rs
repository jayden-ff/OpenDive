//! Warm Claude Code processes: one conversation, and spare ones that plan ahead.

use crate::discovery::{account_env, command_for_provider, resolve_executable, spawn_cli_command};
use crate::types::{ChatImage, TurnDelta, TurnRequest, TurnResponse};
use anyhow::{anyhow, Context, Result};
use opendive_core::{ProviderKind, ReasoningEffort};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin};
use tokio::sync::{mpsc, oneshot, Mutex};

/// Shell-safe single-line base system prompt (no quotes/pipes/newlines so Windows `cmd.exe`
/// `.cmd` shims pass it verbatim while replacing Claude Code's heavy coding prompt).
pub(crate) fn compact_base_prompt() -> String {
    format!("You are OpenDive, a fast {} desktop automation planner. Reply only with one raw JSON object. Never call built-in CLI tools.", opendive_core::paths::OS)
}

/// Quick requests go to the fastest model. The harness names another one when a task needs it.
pub(crate) fn claude_model(model: &str) -> &str {
    match model.trim() {
        opendive_core::AUTO_MODEL => opendive_core::CLAUDE_MODELS[0],
        named => named,
    }
}

/// Matches the harness, which starts a new session after this many turns.
const MAX_CLAUDE_HISTORY_TURNS: usize = 10;
const MAX_SPARES: usize = 3;

/// A request and its reply. The reply is `None` when the turn was cancelled or failed.
type PastTurn = (String, Option<String>);

#[derive(Debug)]
struct ClaudeTurnDone {
    is_error: bool,
    result_text: String,
    fallback_text: String,
}

struct ActiveClaudeTurn {
    delta_tx: mpsc::UnboundedSender<TurnDelta>,
    fallback_text: String,
    done_tx: Option<oneshot::Sender<ClaudeTurnDone>>,
}

struct LiveClaudeProcess {
    model: String,
    effort: ReasoningEffort,
    stdin: Arc<Mutex<ChildStdin>>,
    active_turn: Arc<Mutex<Option<ActiveClaudeTurn>>>,
    child: Arc<Mutex<Option<Child>>>,
    turns_sent: usize,
    last_system_prompt: String,
    /// What it has to know about its latest replies before the next request.
    before: Option<&'static str>,
}

impl LiveClaudeProcess {
    async fn spawn(
        client: &WarmClaudeClient,
        model: &str,
        effort: ReasoningEffort,
    ) -> Result<Self> {
        let cwd = std::env::temp_dir().join("opendive-claude-cwd");
        let _ = std::fs::create_dir_all(&cwd);

        // Hooks of the user run for every request and can take longer than the model. They are made for
        // coding, like CLAUDE.md, whose text would come along each time. Login and network settings stay.
        let settings = cwd.join("opendive-settings.json");
        const NO_HOOKS: &str = r#"{"disableAllHooks":true}"#;
        // Another Claude may be reading it at this moment.
        if std::fs::read_to_string(&settings).ok().as_deref() != Some(NO_HOOKS) {
            let new = cwd.join(format!("{}.json", uuid::Uuid::new_v4()));
            let _ = std::fs::write(&new, NO_HOOKS).and_then(|_| std::fs::rename(&new, &settings));
        }

        let exe = &client.exe;
        let mut args = build_claude_stream_args(model, effort);
        args.extend(["--settings".into(), settings.to_string_lossy().into_owned()]);
        let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let mut cmd = spawn_cli_command(exe, &arg_refs);
        if client.isolated {
            cmd.arg("--safe-mode");
        }
        cmd.current_dir(&cwd)
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if client.use_env {
            cmd.env_clear()
                .envs(account_env(&ProviderKind::Claude, client.account)?);
        }
        cmd.env("CLAUDE_CODE_DISABLE_CLAUDE_MDS", "1");
        if effort == ReasoningEffort::None {
            cmd.env("MAX_THINKING_TOKENS", "0");
        }
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW

        let mut child = cmd
            .spawn()
            .with_context(|| format!("failed to spawn {} stream-json", exe.display()))?;
        let stdin = Arc::new(Mutex::new(child.stdin.take().unwrap()));
        let stdout = child.stdout.take().unwrap();
        let active_turn: Arc<Mutex<Option<ActiveClaudeTurn>>> = Arc::new(Mutex::new(None));
        let active_bg = Arc::clone(&active_turn);

        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let trimmed = line.trim();
                if !trimmed.starts_with('{') {
                    continue;
                }
                let Ok(evt) = serde_json::from_str::<Value>(trimmed) else {
                    continue;
                };
                match parse_claude_stream_line(&evt) {
                    ClaudeStreamEvent::ThinkingDelta(th) => {
                        let guard = active_bg.lock().await;
                        if let Some(active) = guard.as_ref() {
                            let _ = active.delta_tx.send(TurnDelta::Thought(th));
                        }
                    }
                    ClaudeStreamEvent::TextDelta(tx) => {
                        let guard = active_bg.lock().await;
                        if let Some(active) = guard.as_ref() {
                            let _ = active.delta_tx.send(TurnDelta::Text(tx));
                        }
                    }
                    ClaudeStreamEvent::AssistantFallback(txt) => {
                        let mut guard = active_bg.lock().await;
                        if let Some(active) = guard.as_mut() {
                            if !txt.is_empty() {
                                active.fallback_text = txt;
                            }
                        }
                    }
                    ClaudeStreamEvent::Result { is_error, text } => {
                        let finished = active_bg.lock().await.take();
                        if let Some(mut active) = finished {
                            if let Some(done_tx) = active.done_tx.take() {
                                let _ = done_tx.send(ClaudeTurnDone {
                                    is_error,
                                    result_text: text,
                                    fallback_text: active.fallback_text,
                                });
                            }
                        }
                    }
                    ClaudeStreamEvent::Other => {}
                }
            }

            if let Some(mut active) = active_bg.lock().await.take() {
                if let Some(done_tx) = active.done_tx.take() {
                    let _ = done_tx.send(ClaudeTurnDone {
                        is_error: true,
                        result_text: "Claude stream-json process exited before result".into(),
                        fallback_text: active.fallback_text,
                    });
                }
            }
        });

        Ok(Self {
            model: model.to_string(),
            effort,
            stdin,
            active_turn,
            child: Arc::new(Mutex::new(Some(child))),
            turns_sent: 0,
            last_system_prompt: String::new(),
            before: None,
        })
    }

    /// Sends one message and collects the reply. `Err` leaves a process that must not be used again.
    async fn ask(&mut self, payload: &Value, delta_tx: Option<mpsc::UnboundedSender<TurnDelta>>) -> Result<(String, String)> {
        let (local_tx, mut local_rx) = mpsc::unbounded_channel::<TurnDelta>();
        let (done_tx, done_rx) = oneshot::channel::<ClaudeTurnDone>();
        *self.active_turn.lock().await = Some(ActiveClaudeTurn {
            delta_tx: local_tx,
            fallback_text: String::new(),
            done_tx: Some(done_tx),
        });
        let collector = tokio::spawn(async move {
            let (mut text, mut thoughts) = (String::new(), String::new());
            while let Some(d) = local_rx.recv().await {
                match &d {
                    TurnDelta::Thought(t) => thoughts.push_str(t),
                    TurnDelta::Text(t) => text.push_str(t),
                }
                if let Some(ref ext) = delta_tx {
                    let _ = ext.send(d);
                }
            }
            (text, thoughts)
        });
        self.write_line(payload).await?;
        let done = tokio::time::timeout(Duration::from_secs(45), done_rx).await
            .map_err(|_| anyhow!("Claude took more than 45 seconds to respond"))?
            .map_err(|_| anyhow!("Claude stream-json turn channel closed"))?;
        let (mut text, thoughts) = collector.await.unwrap_or_default();
        if text.trim().is_empty() {
            text = [&done.result_text, &done.fallback_text].into_iter()
                .find(|t| !t.trim().is_empty()).cloned().unwrap_or_default();
        }
        if done.is_error {
            let msg = Some(done.result_text).filter(|t| !t.trim().is_empty())
                .unwrap_or_else(|| "Claude returned an error result".into());
            return Err(anyhow!("Claude error: {msg}"));
        }
        Ok((text, thoughts))
    }

    async fn write_line(&self, payload: &Value) -> Result<()> {
        let mut stdin = self.stdin.lock().await;
        let line = format!("{payload}\n");
        tokio::time::timeout(Duration::from_secs(10), async {
            stdin.write_all(line.as_bytes()).await?;
            stdin.flush().await
        }).await.map_err(|_| anyhow!("Claude stdin write timed out"))??;
        Ok(())
    }

    /// Stops the reply in progress and keeps the process with its conversation. Starting a new one
    /// takes a second or more, this takes a few milliseconds.
    async fn interrupt(self) -> Option<Self> {
        let (done_tx, done_rx) = oneshot::channel();
        let busy = match self.active_turn.lock().await.as_mut() {
            Some(turn) => {
                turn.delta_tx = mpsc::unbounded_channel().0;
                turn.done_tx = Some(done_tx);
                true
            }
            None => false,
        };
        if busy {
            let id = uuid::Uuid::new_v4().to_string();
            let stop = json!({"type": "control_request", "request_id": id, "request": {"subtype": "interrupt"}});
            let stopped = self.write_line(&stop).await.is_ok()
                && tokio::time::timeout(Duration::from_millis(1500), done_rx).await.is_ok_and(|r| r.is_ok());
            if !stopped {
                self.shutdown().await;
                return None;
            }
        }
        if self.is_alive().await { Some(self) } else { None }
    }

    /// The prompt for this process: the instructions once, then only what is new.
    fn first_part(&mut self, system_prompt: &str) -> String {
        let send = !system_prompt.is_empty() && self.last_system_prompt != system_prompt;
        self.turns_sent += 1;
        if !send {
            return String::new();
        }
        self.last_system_prompt = system_prompt.to_string();
        format!("{system_prompt}\n\n")
    }

    /// Sends the instructions before anyone asks for something. The first reply of a process takes about
    /// a second longer than later ones, so it had better be one nobody waits for.
    async fn prime(&mut self, system_prompt: &str) -> Result<()> {
        let text = format!("{system_prompt}\n\nThese are your instructions. The first request comes with the next message. Reply {{}} now.");
        self.ask(&build_claude_user_message(&text, &[]), None).await?;
        self.last_system_prompt = system_prompt.to_string();
        Ok(())
    }

    async fn is_alive(&self) -> bool {
        let mut guard = self.child.lock().await;
        if let Some(child) = guard.as_mut() {
            matches!(child.try_wait(), Ok(None))
        } else {
            false
        }
    }

    async fn shutdown(&self) {
        if let Some(mut child) = self.child.lock().await.take() {
            let _ = child.kill().await;
        }
    }
}

type Coming = tokio::task::JoinHandle<Option<LiveClaudeProcess>>;
/// A process on its way back, and its model.
type Returning = (String, Coming);

/// A process for the next draft.
struct Spare {
    process: Coming,
    /// It has just been started and still reads the instructions.
    new: bool,
    /// It worked on an earlier task. One that has not is better.
    used: bool,
    /// It carried out the task before this one, so it knows best what the user is talking about.
    last: bool,
    model: String,
}

#[derive(Clone, PartialEq)]
struct WarmFor {
    model: String,
    effort: ReasoningEffort,
    system_prompt: String,
    count: usize,
}

/// A process while it answers. When the turn is dropped, the reply is stopped and the process comes back.
struct Lease {
    process: Option<LiveClaudeProcess>,
    back: Arc<parking_lot::Mutex<Vec<Returning>>>,
}

impl Lease {
    fn finish(mut self) -> Option<LiveClaudeProcess> {
        self.process.take()
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        if let (Some(process), Ok(runtime)) = (self.process.take(), tokio::runtime::Handle::try_current()) {
            self.back.lock().push((process.model.clone(), runtime.spawn(process.interrupt())));
        }
    }
}

const NEW_DRAFT: &str = "[NEW DRAFT]: None of your earlier drafts here was carried out. Plan this request again from its beginning.\n";
/// For a process that already worked on another task.
const NEW_TASK: &str = "[NEXT MESSAGE]: The steps above are over, their element ids and drafts no longer count. What you read and found out there still does. Answer only what follows, in the usual form.\n";

/// A plan made before the user has finished speaking. Dropping it stops Claude.
pub struct AheadTurn {
    model: String,
    task: Option<tokio::task::JoinHandle<Result<TurnResponse>>>,
    ready: Arc<parking_lot::Mutex<Option<LiveClaudeProcess>>>,
    /// The process, if the reply had to be stopped.
    stopped: Arc<parking_lot::Mutex<Vec<Returning>>>,
    spares: Arc<parking_lot::Mutex<Vec<Spare>>>,
    request: String,
}

impl AheadTurn {
    /// Lets the next plan have the process of this one, if it has finished. The plan itself stays usable.
    pub fn lend(&self) {
        if let (Some(process), Ok(runtime)) = (self.ready.lock().take(), tokio::runtime::Handle::try_current()) {
            self.spares.lock().push(Spare { process: runtime.spawn(async move { Some(process) }), new: false, used: false, last: false, model: self.model.clone() });
        }
    }
}

impl Drop for AheadTurn {
    fn drop(&mut self) {
        let (Some(task), Ok(runtime)) = (self.task.take(), tokio::runtime::Handle::try_current()) else { return };
        task.abort();
        let (ready, stopped) = (Arc::clone(&self.ready), Arc::clone(&self.stopped));
        let process = runtime.spawn(async move {
            let _ = task.await;
            let finished = ready.lock().take();
            let stopped = stopped.lock().pop();
            match (finished, stopped) {
                (Some(process), _) => Some(process),
                (None, Some((_, returning))) => returning.await.ok().flatten(),
                _ => None,
            }
        });
        self.spares.lock().push(Spare { process, new: false, used: false, last: false, model: self.model.clone() });
    }
}

/// Persistent warm bidirectional NDJSON client for Claude Code CLI
/// (`claude -p --input-format stream-json --output-format stream-json`).
/// Keeps process + auth + multi-turn KV-cached conversation alive across steps,
/// supports native base64 image blocks (vision!), streams thoughts/text live,
/// and pre-warms a standby process while idle for 0ms Turn-1 boot!
pub struct WarmClaudeClient {
    exe: PathBuf,
    account: Option<uuid::Uuid>,
    use_env: bool,
    pub(crate) isolated: bool,
    active: Arc<Mutex<Option<LiveClaudeProcess>>>,
    /// The conversation lives in the process, which is killed when a turn is cancelled.
    /// Its replacement gets these turns.
    history: Mutex<Vec<PastTurn>>,
    /// The process of a turn that was dropped, on its way back.
    returning: Arc<parking_lot::Mutex<Vec<Returning>>>,
    /// Processes that planned ahead and are free again.
    spares: Arc<parking_lot::Mutex<Vec<Spare>>>,
    /// The model, effort and instructions the spares were started for.
    warm_for: Arc<parking_lot::Mutex<Option<WarmFor>>>,
}

impl WarmClaudeClient {
    pub fn new(account: Option<uuid::Uuid>) -> Result<Self> {
        let cmd_name = command_for_provider(&ProviderKind::Claude);
        let exe = resolve_executable(cmd_name)
            .ok_or_else(|| anyhow!("CLI '{}' not found in PATH", cmd_name))?;
        Ok(Self {
            exe,
            account,
            use_env: true,
            isolated: false,
            active: Arc::new(Mutex::new(None)),
            history: Mutex::new(Vec::new()),
            returning: Arc::default(),
            spares: Arc::default(),
            warm_for: Arc::default(),
        })
    }

    pub(crate) fn with_isolation(mut self, isolated: bool) -> Self {
        self.isolated = isolated;
        self
    }

    #[cfg(test)]
    fn for_test_exe(exe: PathBuf) -> Self {
        Self {
            exe,
            account: None,
            use_env: false,
            isolated: false,
            active: Arc::new(Mutex::new(None)),
            history: Mutex::new(Vec::new()),
            returning: Arc::default(),
            spares: Arc::default(),
            warm_for: Arc::default(),
        }
    }

    /// Starts Claude while nobody is speaking and gives it the instructions, so that the next command
    /// neither waits for the program nor for the slow first reply.
    pub fn prewarm_session(self: &Arc<Self>, model: &str, effort: ReasoningEffort, system_prompt: &str, count: usize) {
        let clean_model = claude_model(model);
        let wanted = Some(WarmFor { model: clean_model.to_string(), effort, system_prompt: system_prompt.to_string(), count });
        let mut spares = self.spares.lock();
        let mut warm = self.warm_for.lock();
        if *warm != wanted {
            // For another model or with other instructions they are of no use.
            spares.clear();
            *warm = wanted;
        }
        drop((spares, warm));
        self.refill();
    }

    /// Gets a process for another model ready, next to the ones that are there.
    pub fn also_prewarm(self: &Arc<Self>, model: &str, effort: ReasoningEffort, system_prompt: &str) {
        let model = claude_model(model);
        let mut spares = self.spares.lock();
        if !spares.iter().any(|s| s.model == model) {
            spares.push(self.start_primed(model, effort, system_prompt));
        }
    }

    fn start_primed(self: &Arc<Self>, model: &str, effort: ReasoningEffort, system_prompt: &str) -> Spare {
        let (client, model, prompt, name) = (Arc::clone(self), model.to_string(), system_prompt.to_string(), model.to_string());
        let process = tokio::spawn(async move {
            let mut fresh = LiveClaudeProcess::spawn(&client, &model, effort).await.ok()?;
            if !prompt.is_empty() && let Err(e) = fresh.prime(&prompt).await {
                tracing::debug!("Claude did not take the instructions ahead: {e:#}");
                fresh.shutdown().await;
                return None;
            }
            Some(fresh)
        });
        Spare { process, new: true, used: false, last: false, model: name }
    }

    pub async fn send_turn(
        self: &Arc<Self>,
        req: &TurnRequest,
        delta_tx: Option<mpsc::UnboundedSender<TurnDelta>>,
    ) -> Result<TurnResponse> {
        let started = Instant::now();
        let clean_model = claude_model(&req.model);

        // Record the request before anything can cancel it.
        let earlier = {
            let mut history = self.history.lock().await;
            if req.new_session {
                history.clear();
            }
            let earlier = history.clone();
            let request = if req.images.is_empty() {
                req.prompt.clone()
            } else {
                format!("[{} screenshot(s) attached]\n{}", req.images.len(), req.prompt)
            };
            history.push((request, None));
            if history.len() > MAX_CLAUDE_HISTORY_TURNS {
                history.remove(0);
            }
            earlier
        };

        let proc = self.take_or_spawn_active(clean_model, req.effort, req.new_session).await?;
        let mut lease = Lease { process: Some(proc), back: Arc::clone(&self.returning) };
        let proc = lease.process.as_mut().expect("just set");

        // Include full SYSTEM_PROMPT once on turn 1 (or if system_prompt switched mid-session),
        // then omit on follow-up turns so Claude reuses its persistent KV-cached conversation!
        let fresh = proc.turns_sent == 0;
        let mut prompt_text = proc.first_part(&req.system_prompt);
        let before = proc.before.take();
        prompt_text.push_str(before.unwrap_or_default());
        if fresh || before.is_some() {
            prompt_text.push_str(&earlier_turns_block(&earlier));
        }
        prompt_text.push_str(&req.prompt);
        let payload = build_claude_user_message(&prompt_text, &req.images);
        let answer = proc.ask(&payload, delta_tx).await;
        let proc = lease.finish().expect("still set");
        let (text, thoughts) = match answer {
            Ok(a) => a,
            Err(e) => {
                proc.shutdown().await;
                return Err(e);
            }
        };

        if let Some(turn) = self.history.lock().await.last_mut() {
            turn.1 = Some(text.clone());
        }
        if proc.is_alive().await {
            *self.active.lock().await = Some(proc);
        } else {
            proc.shutdown().await;
        }

        Ok(TurnResponse {
            raw_text: text,
            thoughts,
            elapsed_ms: started.elapsed().as_millis() as u64,
        })
    }

    /// Starts planning on a process of its own. Nothing it plans is carried out by this call.
    pub fn think_ahead(self: &Arc<Self>, req: TurnRequest, deltas: mpsc::UnboundedSender<TurnDelta>) -> AheadTurn {
        let model = claude_model(&req.model).to_string();
        let ready = Arc::new(parking_lot::Mutex::new(None));
        let stopped: Arc<parking_lot::Mutex<Vec<Returning>>> = Arc::default();
        let (client, done, back, request) = (Arc::clone(self), Arc::clone(&ready), Arc::clone(&stopped), req.prompt.clone());
        let task = tokio::spawn(async move {
            let started = Instant::now();
            let proc = client.lane(claude_model(&req.model), req.effort, &req.system_prompt).await?;
            let mut lease = Lease { process: Some(proc), back };
            let proc = lease.process.as_mut().expect("just set");
            let mut prompt = proc.first_part(&req.system_prompt);
            prompt.push_str(proc.before.replace(NEW_DRAFT).unwrap_or_default());
            prompt.push_str(&req.prompt);
            let answer = proc.ask(&build_claude_user_message(&prompt, &req.images), Some(deltas)).await;
            let proc = lease.finish().expect("still set");
            match answer {
                Ok((raw_text, thoughts)) => {
                    *done.lock() = Some(proc);
                    Ok(TurnResponse { raw_text, thoughts, elapsed_ms: started.elapsed().as_millis() as u64 })
                }
                Err(e) => {
                    proc.shutdown().await;
                    Err(e)
                }
            }
        });
        AheadTurn { model, task: Some(task), ready, stopped, spares: Arc::clone(&self.spares), request }
    }

    /// Waits for a plan made ahead and goes on with its conversation.
    pub async fn adopt(&self, mut turn: AheadTurn) -> Result<TurnResponse> {
        let task = turn.task.as_mut().expect("only a drop takes it");
        let response = task.await.map_err(|e| anyhow!("planning ahead stopped: {e}"))??;
        turn.task = None;
        let mut process = turn.ready.lock().take();
        if let Some(process) = &mut process {
            process.before = None;
        }
        *self.history.lock().await = vec![(std::mem::take(&mut turn.request), Some(response.raw_text.clone()))];
        let old = std::mem::replace(&mut *self.active.lock().await, process);
        self.keep_for_later(old);
        Ok(response)
    }

    /// Ends the processes that are left over from planning ahead.
    pub fn drop_spares(&self) {
        self.spares.lock().clear();
    }

    /// The task is over. The next one goes on in the same conversation, also when it is planned ahead.
    pub async fn rest(&self) {
        let old = self.active.lock().await.take();
        self.keep_for_later(old);
    }

    /// A process for planning ahead. When it was the last one, another gets ready in the background.
    async fn lane(self: &Arc<Self>, model: &str, effort: ReasoningEffort, system_prompt: &str) -> Result<LiveClaudeProcess> {
        let ready = self.take_spare(model, effort).await;
        {
            let mut spares = self.spares.lock();
            if !spares.iter().any(|s| s.model == model) {
                spares.push(self.start_primed(model, effort, system_prompt));
            }
        }
        self.refill();
        match ready {
            Some(proc) => Ok(proc),
            None => {
                tracing::info!("No started Claude is free, this takes longer");
                LiveClaudeProcess::spawn(self, model, effort).await
            }
        }
    }

    /// The process of a task that is over stays as a spare. Starting a new one takes seconds.
    fn keep_for_later(&self, old: Option<LiveClaudeProcess>) {
        let old = old.map(|process| (process.model.clone(), tokio::spawn(async move { Some(process) }), true));
        let mut spares = self.spares.lock();
        if old.is_some() { spares.iter_mut().for_each(|s| s.last = false); }
        let returning = std::mem::take(&mut *self.returning.lock());
        for (model, process, last) in returning.into_iter().map(|(model, process)| (model, process, false)).chain(old) {
            let process = tokio::spawn(async move {
                let mut process = process.await.ok().flatten()?;
                process.before = Some(NEW_TASK);
                Some(process)
            });
            spares.push(Spare { process, new: false, used: true, last, model });
        }
        // Each one needs memory.
        while spares.len() > MAX_SPARES && let Some(at) = spares.iter().position(|s| s.used) {
            spares.remove(at);
        }
    }

    /// Starts more in the background until there are as many as were asked for.
    fn refill(self: &Arc<Self>) {
        let mut spares = self.spares.lock();
        let Some(warm) = self.warm_for.lock().clone() else { return };
        while spares.iter().filter(|s| s.model == warm.model).count() < warm.count {
            spares.push(self.start_primed(&warm.model, warm.effort, &warm.system_prompt));
        }
    }

    async fn take_spare(self: &Arc<Self>, model: &str, effort: ReasoningEffort) -> Option<LiveClaudeProcess> {
        loop {
            let next = {
                let mut spares = self.spares.lock();
                // One that is still being stopped takes a moment, one that has just been started takes seconds.
                let at = (0..spares.len()).filter(|&at| spares[at].model == model)
                    .min_by_key(|&at| (!spares[at].last, !spares[at].process.is_finished(), spares[at].new, !spares[at].used, std::cmp::Reverse(at)))?;
                spares.remove(at)
            };
            let Ok(Some(proc)) = next.process.await else { continue };
            if proc.model == model && proc.effort == effort && proc.turns_sent < MAX_CLAUDE_HISTORY_TURNS && proc.is_alive().await {
                if proc.turns_sent + 3 == MAX_CLAUDE_HISTORY_TURNS && let Some(warm) = self.warm_for.lock().clone() {
                    // Soon it has heard too much, its successor starts now.
                    let next = self.start_primed(&warm.model, warm.effort, &warm.system_prompt);
                    self.spares.lock().push(next);
                }
                return Some(proc);
            }
            proc.shutdown().await;
        }
    }

    async fn take_or_spawn_active(
        self: &Arc<Self>,
        model: &str,
        effort: ReasoningEffort,
        new_session: bool,
    ) -> Result<LiveClaudeProcess> {
        let mut existing = self.active.lock().await.take();
        if new_session {
            self.keep_for_later(existing.take());
        }
        let returning = std::mem::take(&mut *self.returning.lock());
        for (_, process) in returning {
            if let Ok(Some(proc)) = process.await {
                existing = Some(proc);
            }
        }
        if let Some(proc) = existing {
            if proc.model == model
                && proc.effort == effort
                && proc.is_alive().await
            {
                return Ok(proc);
            }
            proc.shutdown().await;
        }

        let spare = self.take_spare(model, effort).await;
        self.refill();
        match spare {
            Some(proc) => Ok(proc),
            None => {
                tracing::info!("No started Claude is free, this takes longer");
                LiveClaudeProcess::spawn(self, model, effort).await
            }
        }
    }

    pub async fn cancel_active_turn(&self) {
        if let Some(proc) = self.active.lock().await.take() {
            tokio::spawn(async move {
                proc.shutdown().await;
            });
        }
    }

    pub async fn shutdown(&self) {
        self.drop_spares();
        self.returning.lock().clear();
        if let Some(proc) = self.active.lock().await.take() {
            proc.shutdown().await;
        }
    }
}

/// Tells a new process what happened before it started.
fn earlier_turns_block(turns: &[PastTurn]) -> String {
    if turns.is_empty() {
        return String::new();
    }
    let mut block = String::from("[EARLIER IN THIS SESSION: context only, do not repeat these actions]\n");
    for (request, reply) in turns {
        let reply = reply.as_deref().unwrap_or("(no reply recorded)");
        block.push_str(&format!("REQUEST: {request}\nYOUR REPLY: {reply}\n"));
    }
    block.push_str("[CURRENT REQUEST]\n");
    block
}

pub(crate) fn build_claude_stream_args(model: &str, effort: ReasoningEffort) -> Vec<String> {
    let mut args = vec![
        "-p".to_string(),
        "--input-format".into(),
        "stream-json".into(),
        "--output-format".into(),
        "stream-json".into(),
        "--verbose".into(),
        "--include-partial-messages".into(),
        "--tools".into(),
        "".into(),
        "--strict-mcp-config".into(),
        "--disable-slash-commands".into(),
        "--no-session-persistence".into(),
        "--system-prompt".into(),
        compact_base_prompt(),
        "--effort".into(),
        claude_effort_arg(effort).into(),
    ];
    if !model.is_empty() && model != "default" {
        args.push("--model".into());
        args.push(model.to_string());
    }
    args
}

pub(crate) fn claude_effort_arg(effort: ReasoningEffort) -> &'static str {
    match effort {
        ReasoningEffort::None => "low",
        other => other.as_str(),
    }
}

pub(crate) fn build_claude_user_message(prompt_text: &str, images: &[ChatImage]) -> Value {
    let mut content = Vec::with_capacity(images.len() + 1);
    for img in images {
        content.push(json!({
            "type": "image",
            "source": {
                "type": "base64",
                "media_type": img.mime_type,
                "data": img.base64_data
            }
        }));
    }
    content.push(json!({
        "type": "text",
        "text": prompt_text
    }));
    json!({
        "type": "user",
        "message": {
            "role": "user",
            "content": content
        }
    })
}

enum ClaudeStreamEvent {
    ThinkingDelta(String),
    TextDelta(String),
    AssistantFallback(String),
    Result { is_error: bool, text: String },
    Other,
}

fn parse_claude_stream_line(evt: &Value) -> ClaudeStreamEvent {
    let etype = evt.get("type").and_then(|v| v.as_str()).unwrap_or("");
    match etype {
        "stream_event" => {
            if let Some(delta) = evt.pointer("/event/delta") {
                let dtype = delta.get("type").and_then(|v| v.as_str()).unwrap_or("");
                if dtype == "thinking_delta" {
                    if let Some(th) = delta.get("thinking").and_then(|v| v.as_str()) {
                        if !th.is_empty() {
                            return ClaudeStreamEvent::ThinkingDelta(th.to_string());
                        }
                    }
                } else if dtype == "text_delta" {
                    if let Some(tx) = delta.get("text").and_then(|v| v.as_str()) {
                        if !tx.is_empty() {
                            return ClaudeStreamEvent::TextDelta(tx.to_string());
                        }
                    }
                }
            }
            ClaudeStreamEvent::Other
        }
        "assistant" => {
            let mut out = String::new();
            if let Some(arr) = evt.pointer("/message/content").and_then(|v| v.as_array()) {
                for block in arr {
                    if block.get("type").and_then(|v| v.as_str()) == Some("text") {
                        if let Some(t) = block.get("text").and_then(|v| v.as_str()) {
                            out.push_str(t);
                        }
                    }
                }
            }
            ClaudeStreamEvent::AssistantFallback(out)
        }
        "result" => {
            let is_error = evt
                .get("is_error")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
                || evt.get("subtype").and_then(|v| v.as_str()) == Some("error_during_execution");
            let text = evt
                .get("result")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            ClaudeStreamEvent::Result { is_error, text }
        }
        _ => ClaudeStreamEvent::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// Wraps a Python script in something that can be started like the Claude CLI.
    fn python_shim(script: &Path) -> PathBuf {
        #[cfg(windows)]
        {
            let shim = script.with_extension("cmd");
            std::fs::write(&shim, format!("@echo off\r\npython \"{}\" %*\r\n", script.display())).unwrap();
            shim
        }
        #[cfg(not(windows))]
        {
            use std::os::unix::fs::PermissionsExt;
            let shim = script.with_extension("sh");
            std::fs::write(&shim, format!("#!/bin/sh\nexec python3 \"{}\" \"$@\"\n", script.display())).unwrap();
            std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755)).unwrap();
            shim
        }
    }

    #[test]
    fn builds_stream_json_args_and_multimodal_user_messages() {
        let args = build_claude_stream_args("claude-sonnet-5-6", ReasoningEffort::XHigh);
        assert!(args.contains(&"--input-format".to_string()));
        assert!(args.contains(&"--strict-mcp-config".to_string()));
        assert!(args.contains(&"--disable-slash-commands".to_string()));
        assert!(args.contains(&"xhigh".to_string()));
        assert!(args.contains(&"claude-sonnet-5-6".to_string()));
        let off_args = build_claude_stream_args("claude-sonnet-5-6", ReasoningEffort::None);
        assert!(off_args.windows(2).any(|w| w == ["--effort", "low"]));

        let msg = build_claude_user_message(
            "Click Send",
            &[ChatImage {
                mime_type: "image/jpeg".into(),
                base64_data: "abc123".into(),
            }],
        );
        assert_eq!(msg["type"], "user");
        assert_eq!(msg["message"]["role"], "user");
        assert_eq!(msg["message"]["content"][0]["type"], "image");
        assert_eq!(msg["message"]["content"][0]["source"]["media_type"], "image/jpeg");
        assert_eq!(msg["message"]["content"][0]["source"]["data"], "abc123");
        assert_eq!(msg["message"]["content"][1]["type"], "text");
        assert_eq!(msg["message"]["content"][1]["text"], "Click Send");
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn linux_isolation_applies_to_standby_and_replacement_processes() {
        let dir = std::env::temp_dir().join(format!("opendive-claude-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("mock_claude.py");
        std::fs::write(&script, r#"import json, sys
for line in sys.stdin:
    print(json.dumps({"type":"result", "result":json.dumps(sys.argv[1:])}), flush=True)
"#).unwrap();
        let exe = python_shim(&script);
        for isolated in [false, true] {
            let client = Arc::new(WarmClaudeClient::for_test_exe(exe.clone()).with_isolation(isolated));
            client.prewarm_session("sonnet", ReasoningEffort::Low, "", 1);
            for model in ["sonnet", "opus"] {
                let request = TurnRequest {
                    system_prompt: String::new(),
                    prompt: "Check arguments".into(),
                    images: vec![],
                    model: model.into(),
                    effort: ReasoningEffort::Low,
                    codex_fast: false,
                    new_session: true,
                };
                let reply = client.send_turn(&request, None).await.unwrap();
                let args: Vec<String> = serde_json::from_str(&reply.raw_text).unwrap();
                let mut expected = build_claude_stream_args(model, request.effort);
                let settings = std::env::temp_dir().join("opendive-claude-cwd/opendive-settings.json");
                assert_eq!(std::fs::read_to_string(&settings).unwrap(), r#"{"disableAllHooks":true}"#);
                expected.extend(["--settings".into(), settings.to_string_lossy().into_owned()]);
                if isolated {
                    expected.push("--safe-mode".into());
                }
                assert_eq!(args, expected);
            }
            client.shutdown().await;
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn instructions_arrive_before_the_first_request_and_only_once() {
        let dir = std::env::temp_dir().join(format!("opendive-prime-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("mock_claude.py");
        std::fs::write(&script, r#"import json, sys
turn = 0
for line in sys.stdin:
    turn += 1
    text = json.loads(line)["message"]["content"][-1]["text"]
    print(json.dumps({"type":"result", "result":f"turn={turn} rules={'RULES' in text}"}), flush=True)
"#).unwrap();
        let client = Arc::new(WarmClaudeClient::for_test_exe(python_shim(&script)));
        for _ in 0..3 {
            client.prewarm_session("haiku", ReasoningEffort::Low, "RULES", 1);
        }
        assert_eq!(client.spares.lock().len(), 1, "asking again does not start more");
        let request = TurnRequest {
            system_prompt: "RULES".into(), prompt: "go".into(), images: vec![], model: "haiku".into(),
            effort: ReasoningEffort::Low, codex_fast: false, new_session: true,
        };
        assert_eq!(client.send_turn(&request, None).await.unwrap().raw_text, "turn=2 rules=False");
        client.shutdown().await;
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn persistent_warm_claude_reuses_process_streams_deltas_and_caches_system_prompt() {
        // Spawn a mock Python script speaking Claude Code's exact stream-json NDJSON protocol
        let dir = std::env::temp_dir().join(format!("opendive-mock-claude-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let py_script = dir.join("mock_claude.py");
        std::fs::write(
            &py_script,
            r#"import sys, json, os
turn = 0
for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    msg = json.loads(line)
    turn += 1
    blocks = msg["message"]["content"]
    has_img = any(b.get("type") == "image" for b in blocks)
    txt = next((b.get("text", "") for b in blocks if b.get("type") == "text"), "")
    has_sys = "SYS_CONTRACT" in txt
    print(json.dumps({"type":"stream_event","event":{"delta":{"type":"thinking_delta","thinking":f"t{turn}"}}}), flush=True)
    out = json.dumps({"done": f"pid={os.getpid()} turn={turn} img={has_img} sys={has_sys}"})
    print(json.dumps({"type":"stream_event","event":{"delta":{"type":"text_delta","text":out}}}), flush=True)
    print(json.dumps({"type":"result","is_error":False,"result":out}), flush=True)
"#,
        )
        .unwrap();
        let client = Arc::new(WarmClaudeClient::for_test_exe(python_shim(&py_script)));
        let (tx, mut rx) = mpsc::unbounded_channel();

        // Turn 1: sends SYS_CONTRACT + image
        let r1 = client
            .send_turn(
                &TurnRequest {
                    system_prompt: "SYS_CONTRACT".into(),
                    prompt: "Step 1".into(),
                    images: vec![ChatImage {
                        mime_type: "image/jpeg".into(),
                        base64_data: "AAAA".into(),
                    }],
                    model: "claude-sonnet-5-6".into(),
                    effort: ReasoningEffort::Low,
                    codex_fast: false,
                    new_session: true,
                },
                Some(tx.clone()),
            )
            .await
            .unwrap();
        assert!(r1.raw_text.contains("turn=1"), "r1={}", r1.raw_text);
        assert!(r1.raw_text.contains("img=True"), "r1={}", r1.raw_text);
        assert!(r1.raw_text.contains("sys=True"), "r1={}", r1.raw_text);
        assert_eq!(r1.thoughts, "t1");

        // Turn 2: reuses the EXACT SAME warm process (turn=2, same PID!) and skips re-sending SYS_CONTRACT!
        let r2 = client
            .send_turn(
                &TurnRequest {
                    system_prompt: "SYS_CONTRACT".into(),
                    prompt: "Step 2".into(),
                    images: vec![],
                    model: "claude-sonnet-5-6".into(),
                    effort: ReasoningEffort::Low,
                    codex_fast: false,
                    new_session: false,
                },
                Some(tx),
            )
            .await
            .unwrap();
        assert!(r2.raw_text.contains("turn=2"), "r2={}", r2.raw_text);
        assert!(r2.raw_text.contains("img=False"), "r2={}", r2.raw_text);
        assert!(r2.raw_text.contains("sys=False"), "r2={}", r2.raw_text);
        assert_eq!(r2.thoughts, "t2");

        // Verify live deltas streamed through the channel
        let mut got_thought = false;
        while let Ok(d) = rx.try_recv() {
            if matches!(d, TurnDelta::Thought(_)) {
                got_thought = true;
            }
        }
        assert!(got_thought);

        client.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Correcting the user's request mid-turn stops the reply. Process and conversation stay.
    #[tokio::test]
    async fn a_cancelled_turn_does_not_lose_the_earlier_steps() {
        let dir = std::env::temp_dir().join(format!("opendive-mock-claude-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("mock_claude.py");
        // Replies with everything it was sent, except to a prompt containing HANG.
        std::fs::write(
            &script,
            r#"import sys, json
for line in sys.stdin:
    line = json.loads(line)
    if line["type"] == "control_request":
        print(json.dumps({"type":"result","subtype":"error_during_execution","is_error":True}), flush=True)
        continue
    text = line["message"]["content"][-1]["text"]
    print(json.dumps({"type":"stream_event","event":{"delta":{"type":"thinking_delta","thinking":"received"}}}), flush=True)
    if "HANG" not in text.split("CURRENT:")[-1]:
        print(json.dumps({"type":"result","is_error":False,"result":"REPLY<" + text + ">"}), flush=True)
"#,
        )
        .unwrap();
        let client = Arc::new(WarmClaudeClient::for_test_exe(python_shim(&script)));
        let request = |prompt: &str, new_session| TurnRequest {
            system_prompt: "SYS_CONTRACT".into(),
            prompt: format!("CURRENT:{prompt}"),
            images: vec![],
            model: "claude-sonnet-5-6".into(),
            effort: ReasoningEffort::Low,
            codex_fast: false,
            new_session,
        };

        client.send_turn(&request("open mail", true), None).await.unwrap();

        // The user corrects the request while Claude is still working on it.
        let (tx, mut rx) = mpsc::unbounded_channel();
        let interrupted = request("HANG write to Bob", false);
        tokio::select! {
            _ = client.send_turn(&interrupted, Some(tx)) => panic!("the mock never answers this"),
            received = rx.recv() => assert!(received.is_some()),
        }
        let r = client.send_turn(&request("write to Ann", false), None).await.unwrap().raw_text;
        assert_eq!(r, "REPLY<CURRENT:write to Ann>", "the process still knows the rest");

        // If the process is lost, a new one is told everything once.
        client.cancel_active_turn().await;
        let r = client.send_turn(&request("and to Eve", false), None).await.unwrap().raw_text;
        assert!(r.contains("SYS_CONTRACT") && r.contains("open mail") && r.contains("write to Bob"), "{r}");
        assert!(r.ends_with("CURRENT:and to Eve>"), "{r}");
        let r = client.send_turn(&request("send it", false), None).await.unwrap().raw_text;
        assert_eq!(r, "REPLY<CURRENT:send it>");

        // A new session starts without them.
        client.cancel_active_turn().await;
        let r = client.send_turn(&request("open maps", true), None).await.unwrap().raw_text;
        assert!(!r.contains("mail") && !r.contains("Ann"), "{r}");

        client.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Starting Claude takes seconds, so the process of a task that is over goes on with the next one.
    #[tokio::test]
    async fn new_tasks_never_wait_for_a_new_process() {
        let dir = std::env::temp_dir().join(format!("opendive-mock-claude-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("mock_claude.py");
        std::fs::write(&script, r#"import sys, json, time
time.sleep(1)
for line in sys.stdin:
    text = json.loads(line)["message"]["content"][-1]["text"]
    print(json.dumps({"type":"result","is_error":False,"result":text}), flush=True)
"#).unwrap();
        let client = Arc::new(WarmClaudeClient::for_test_exe(python_shim(&script)));
        client.prewarm_session("m", ReasoningEffort::Low, "SYS", 2);
        tokio::time::sleep(Duration::from_millis(2500)).await;
        for task in 0..6 {
            let request = TurnRequest {
                system_prompt: "SYS".into(), prompt: format!("task {task}"), images: vec![], model: "m".into(),
                effort: ReasoningEffort::Low, codex_fast: false, new_session: true,
            };
            let reply = client.send_turn(&request, None).await.unwrap();
            assert!(reply.elapsed_ms < 700, "task {task} took {} ms", reply.elapsed_ms);
            assert!(!reply.raw_text.contains("SYS"), "{}", reply.raw_text);
            let used = reply.raw_text.contains("NEXT MESSAGE");
            assert_eq!(used, task > 0, "the last one goes on: {}", reply.raw_text);
            assert!(client.spares.lock().len() <= MAX_SPARES);
        }
        client.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn plans_ahead_on_two_processes_and_goes_on_from_the_right_plan() {
        let dir = std::env::temp_dir().join(format!("opendive-mock-claude-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("mock_claude.py");
        std::fs::write(&script, r#"import sys, json, os
for line in sys.stdin:
    line = json.loads(line)
    if line["type"] == "control_request":
        print(json.dumps({"type":"result","is_error":True}), flush=True)
        continue
    text = line["message"]["content"][-1]["text"]
    print(json.dumps({"type":"stream_event","event":{"delta":{"type":"thinking_delta","thinking":"received"}}}), flush=True)
    if "HANG" not in text:
        print(json.dumps({"type":"result","is_error":False,"result":str(os.getpid()) + "|" + text}), flush=True)
"#).unwrap();
        let client = Arc::new(WarmClaudeClient::for_test_exe(python_shim(&script)));
        let request = |prompt: &str, new_session| TurnRequest {
            system_prompt: "SYS".into(), prompt: prompt.into(), images: vec![], model: "m".into(),
            effort: ReasoningEffort::Low, codex_fast: false, new_session,
        };
        let pid = |r: &str| r.split('|').next().unwrap().to_string();
        let (tx, mut hears) = mpsc::unbounded_channel();
        let stuck = client.think_ahead(request("HANG open", true), tx.clone());
        assert!(hears.recv().await.is_some());
        let plan = client.think_ahead(request("open mail", true), tx.clone());
        // The first is dropped while it is answering. Its process is free again for the next draft.
        drop(stuck);
        let next = client.think_ahead(request("open mail now", true), tx);
        let plan = client.adopt(plan).await.unwrap().raw_text;
        assert!(plan.ends_with("open mail"), "{plan}");
        let next = client.adopt(next).await.unwrap().raw_text;
        assert!(next.ends_with("open mail now"), "{next}");
        // One of them took over the first process, the other one had been given the instructions ahead.
        assert_eq!([&plan, &next].iter().filter(|r| r.contains("NEW DRAFT")).count(), 1, "{plan} {next}");
        assert!(!plan.contains("SYS") && !next.contains("SYS"), "{plan} {next}");
        assert_ne!(pid(&plan), pid(&next));
        let on = client.send_turn(&request("go on", false), None).await.unwrap().raw_text;
        assert_eq!(on, format!("{}|go on", pid(&next)));
        client.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }
}
