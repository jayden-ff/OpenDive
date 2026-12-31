//! Command line, start of all parts, and `opendive speak`.

mod app_control;
mod dependencies;
mod updates;
mod package;
mod art;
mod confirm;
mod connect;
mod install;
mod tasks;
mod companion;
mod instance;
mod mcp;
mod shortcuts;
mod notch;
mod startup;
#[cfg(target_os = "linux")]
mod voice_route;

use anyhow::Result;
use opendive_agent::{
    run_dive_arena, run_sandbox_deterministic_tests, run_sandbox_window_process, run_test_case,
    AgentHarness, TestMode, ToolExecutor,
};
use opendive_core::{
    AppConfig, NetworkMonitor, ProviderKind, ReasoningEffort, SteerEvent, SteerSignal, SteeringHub,
    TraceStore,
};
use opendive_cursor::{AppCatalog, CursorAnimator, Mood};
use opendive_providers::{probe_all_providers, ProviderEngine};
use opendive_uia::{UiaEngine, UiaEventWatcher};
use opendive_voice::{TranscribeEngine, VoiceEngine};
use clap::{Parser, Subcommand};
use parking_lot::RwLock;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

#[derive(Parser)]
#[command(
    name = "opendive",
    version,
    about = "OpenDive: Ultra-fast pure-Rust computer-use agent"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Control the running companion from a Linux desktop shortcut
    #[cfg(target_os = "linux")]
    Control {
        #[arg(value_parser = ["toggle-mic", "lens", "stop"])]
        action: String,
    },
    /// Launch Dynamic Notch + Full Companion Observability App (default)
    Gui {
        /// Start silently in the system tray with Dynamic Notch active (used for login startup)
        #[arg(long)]
        background: bool,
    },
    /// Run a live desktop task and print the full observability trace + timings
    Run {
        goal: String,
        #[arg(long)]
        provider: Option<String>,
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        effort: Option<String>,
        /// Request Codex Fast mode for this run. May use more credits.
        #[arg(long)]
        fast: bool,
        /// Enable Dive 5 Real-time mode (0 ms cursor glide, steps-first streaming, Effort=Off if unset).
        #[arg(long)]
        realtime: bool,
        /// Enable Tier 0.5 Local Reflex (`Dive-Reflex-0.6B` CPU) before cloud LLM calls.
        #[arg(long)]
        local_reflex: bool,
        #[arg(long)]
        no_cursor: bool,
        /// Simulate a mid-flight 3-word voice steer after N milliseconds
        #[arg(long)]
        steer_after: Option<String>,
        #[arg(long, default_value_t = 1200)]
        steer_delay_ms: u64,
        #[arg(long)]
        trace_out: Option<String>,
    },
    /// Hear a sentence word by word, as if it was spoken, and show when each action started
    Speak {
        #[arg(default_value = "")]
        text: String,
        /// Play this recording into the speech recognition instead, at normal speed
        #[arg(long)]
        wav: Option<String>,
        /// How fast to speak. Normal speech is 130 to 170 words per minute
        #[arg(long, default_value_t = 150)]
        words_per_minute: u64,
        #[arg(long)]
        provider: Option<String>,
        #[arg(long)]
        model: Option<String>,
        /// Do not wait for the end of the sentence before typing, and do not ask
        #[arg(long)]
        at_once: bool,
    },
    /// Work through 30 everyday requests on this desktop and show how well each went
    Tasks {
        /// Another list, written like scripts/tasks.json
        #[arg(long)]
        file: Option<String>,
        /// Only these, such as "3-7,12"
        #[arg(long)]
        only: Option<String>,
        #[arg(long, default_value_t = 150)]
        words_per_minute: u64,
        #[arg(long)]
        provider: Option<String>,
        #[arg(long)]
        model: Option<String>,
    },
    /// Inspect foreground window accessibility DOM + estimated token count
    UiaDump {
        #[arg(long, default_value_t = 60)]
        max_nodes: usize,
    },
    /// Probe all BYOS subscription CLIs and models
    Providers {
        #[arg(long)]
        discover: bool,
    },
    /// Verify local streaming STT (transcribe.cpp + Moonshine Medium / Nemotron GGUF, optional --wav real speech test)
    TestStt {
        #[arg(long)]
        wav: Option<String>,
        #[arg(long)]
        model: Option<String>,
    },
    /// Benchmark local sub-1B CPU reflex model (`Dive-Reflex-0.6B`) against the live foreground window
    TestReflex {
        goal: String,
        /// Simulate mid-sentence partial speech instead of a final utterance
        #[arg(long)]
        partial: bool,
    },
    /// Install or benchmark local offline `OneJev-0.8B` multimodal judge (voice aside/nav + visual verification)
    TestOnejev {
        #[arg(default_value = "open youtube and search mrbeast")]
        goal: String,
        /// Download & SHA-256 verify the pinned 751 MB OneJev-0.8B pack if not already installed
        #[arg(long)]
        install: bool,
        /// Run a live 640x360 screenshot verification (`done` / `loading` / `blocker`) in addition to text tests
        #[arg(long)]
        vision: bool,
    },
    /// Probe the default microphone + 16 kHz resampler + VAD levels
    TestMic {
        #[arg(long, default_value_t = 1500)]
        ms: u64,
    },
    /// Run built-in Sandbox & Live Computer benchmark suite
    TestSuite {
        #[arg(long, default_value = "sandbox")]
        mode: String,
        #[arg(long)]
        provider: Option<String>,
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        effort: Option<String>,
        /// Request Codex Fast mode for this run. May use more credits.
        #[arg(long)]
        fast: bool,
    },
    /// Run deterministic Dive Arena replay benchmark suite and optional local Win32 sandbox fixture check
    #[cfg_attr(target_os = "linux", command(about = "Run deterministic Dive Arena replay benchmark suite and optional local desktop sandbox fixture check"))]
    Arena {
        #[arg(long, default_value_t = 15)]
        trials: usize,
        /// Also run the real out-of-process Win32 accessible sandbox fixture suite
        #[cfg_attr(target_os = "linux", arg(help = "Also run the real out-of-process accessible sandbox fixture suite"))]
        #[arg(long)]
        live: bool,
    },
    /// Probe internet reachability & latency to distinguish weak Wi-Fi from slow AI providers
    NetCheck,
    /// Internal: run the out-of-process UIA helper bound to a supervisor job
    UiaHelper,
    /// Internal: run the out-of-process accessible sandbox target window
    SandboxWindow {
        #[arg(long)]
        state_file: String,
    },
    /// Run built-in MCP server (stdio by default, or `--http 127.0.0.1:8787` Streamable HTTP)
    Mcp {
        /// Optional Streamable HTTP bind address (e.g. `127.0.0.1:8787`); omits for stdio
        #[arg(long, num_args = 0..=1, default_missing_value = "127.0.0.1:8787")]
        http: Option<String>,
    },
    /// Run a saved shortcut without a model, or list all shortcuts when no name is given
    Shortcut {
        name: Option<String>,
        /// Text for the shortcut's placeholders, such as `customer=Mia`
        values: Vec<String>,
        /// Delete the shortcut instead of running it
        #[arg(long)]
        delete: bool,
    },
    /// Register OpenDive MCP server in Claude Code, Codex, Antigravity, Cursor, or OpenCode
    Connect {
        /// Target client: claude, claude-desktop, codex, antigravity, cursor, opencode, or all
        #[arg(default_value = "all")]
        client: String,
        /// Print config updates without writing to disk
        #[arg(long)]
        dry_run: bool,
    },
    /// Generate an offline Ed25519 release signing keypair (keep the private key OFF GitHub!)
    ReleaseKeygen {
        /// Destination file for the PKCS#8 Ed25519 private key (outside the repo)
        #[arg(long)]
        out: String,
    },
    /// Sign a built Windows installer offline with your Ed25519 key to produce `OpenDive-Setup.exe.sig`
    SignRelease {
        /// Path to the offline PKCS#8 Ed25519 private key file
        #[arg(long)]
        key: String,
        /// Exact GitHub release tag (e.g. `v3.0.0`)
        #[arg(long)]
        tag: String,
        /// Path to the built installer (`target/release/OpenDive-Setup.exe`)
        #[arg(long)]
        file: String,
        /// Optional output path for the `.sig` file (defaults to `<file>.sig`)
        #[arg(long)]
        out: Option<String>,
    },
    /// Render the Rune UI headlessly to a PNG screenshot for visual inspection
    Snap {
        #[arg(long, default_value = "opendive-ui.png")]
        out: String,
        #[arg(long, default_value = "timeline")]
        tab: String,
    },
}

/// A quick command is over before anyone looks, so its last action counts a little longer.
fn is_working(live: &opendive_agent::harness::LiveStatus) -> bool {
    live.running || live.acted_at.is_some_and(|t| t.elapsed() < Duration::from_millis(250))
}

/// What the arrows around the ring show.
fn working(live: &opendive_agent::harness::LiveStatus) -> Mood {
    Mood::Working { planned: opendive_agent::chain::parts(&live.goal), actions: live.actions }
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,winit=warn,eframe=warn,egui_glow=warn".into()),
        )
        .init();

    // Ensure DPI awareness on Windows so UIA rects, BitBlt screenshots, and cursor overlay align 1:1!
    #[cfg(windows)]
    unsafe {
        let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(
            windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        );
    }

    let cli = Cli::parse();
    #[cfg(windows)]
    if cli.command.is_none() {
        let path = std::env::current_exe()?;
        if package::is_setup(&path) {
            let result = package::setup(&path, true);
            if let Err(e) = &result { package::report_error(e); }
            return result;
        }
    }
    #[cfg(windows)]
    if matches!(&cli.command, None | Some(Commands::Gui { .. })) {
        // Explorer creates a private console for console-subsystem executables.
        // Keep CLI output and any terminal the user actually launched from.
        use windows::Win32::System::Console::{FreeConsole, GetConsoleProcessList};
        unsafe {
            if GetConsoleProcessList(&mut [0; 2]) == 1 { let _ = FreeConsole(); }
        }
    }
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;

    match cli.command.unwrap_or(Commands::Gui { background: false }) {
        #[cfg(target_os = "linux")]
        Commands::Control { action } => notch::control(&action),
        Commands::Gui { background } => run_gui(rt, background),
        Commands::Run {
            goal,
            provider,
            model,
            effort,
            fast,
            realtime,
            local_reflex,
            no_cursor,
            steer_after,
            steer_delay_ms,
            trace_out,
        } => run_desktop_task(&rt, run_cli_task(
            goal,
            provider,
            model,
            effort,
            fast,
            realtime,
            local_reflex,
            no_cursor,
            steer_after,
            steer_delay_ms,
            trace_out,
        )),
        Commands::Speak { text, wav, words_per_minute, provider, model, at_once } =>
            run_desktop_task(&rt, speak(text, wav, words_per_minute, provider, model, at_once)),
        Commands::Tasks { file, only, words_per_minute, provider, model } =>
            run_desktop_task(&rt, tasks::run(file, only, words_per_minute, provider, model)),
        Commands::UiaDump { max_nodes } => rt.block_on(run_uia_dump(max_nodes)),
        Commands::Providers { discover } => rt.block_on(run_providers_probe(discover)),
        Commands::TestStt { wav, model } => run_test_stt(wav, model),
        Commands::TestReflex { goal, partial } => rt.block_on(run_test_reflex(goal, partial)),
        Commands::TestOnejev { goal, install, vision } => {
            rt.block_on(run_test_onejev(goal, install, vision))
        }
        Commands::TestMic { ms } => {
            println!("{}", opendive_voice::probe_microphone(ms)?);
            Ok(())
        }
        Commands::TestSuite {
            mode,
            provider,
            model,
            effort,
            fast,
        } => run_desktop_task(&rt, run_test_suite(
            mode,
            provider,
            model,
            effort,
            fast,
        )),
        Commands::Arena { trials, live } => {
            let report = run_dive_arena(trials);
            println!("{}", report.to_markdown());
            anyhow::ensure!(report.all_gates_passed, "One or more Dive Arena gates failed");
            if live {
                println!("\n## Dive Arena Live {} Sandbox Fixtures\n", if cfg!(target_os = "linux") { "Desktop" } else { "Win32" });
                let uia = UiaEngine::start()?;
                let apps = AppCatalog::new_indexed();
                let exec = ToolExecutor::new(uia, None, apps);
                let harness = AgentHarness::new(
                    ProviderEngine::new(),
                    exec,
                    TraceStore::new(),
                    SteeringHub::new(),
                );
                let cfg = AppConfig::load();
                let results = rt.block_on(run_sandbox_deterministic_tests(&harness, &cfg));
                let mut all_ok = true;
                for r in &results {
                    println!(
                        "- **[{}]** {} ({}ms) — {}",
                        if r.passed { "PASS" } else { "FAIL" },
                        r.name,
                        r.duration_ms,
                        r.details
                    );
                    if !r.passed {
                        all_ok = false;
                    }
                }
                anyhow::ensure!(
                    all_ok,
                    "One or more live {} sandbox fixture tests failed",
                    if cfg!(target_os = "linux") { "desktop" } else { "Win32" }
                );
            }
            Ok(())
        }
        Commands::NetCheck => rt.block_on(async {
            let mon = NetworkMonitor::new();
            let snap = mon.probe(true).await;
            println!("Network status: {:?}", snap.status);
            if let Some(badge) = snap.notch_badge() {
                println!("Notch badge:    {}", badge);
            }
            if let Some(prompt) = snap.user_prompt() {
                println!("User prompt:    {}", prompt);
            }
            Ok(())
        }),
        Commands::UiaHelper => rt.block_on(opendive_uia::run_uia_helper_stdio()),
        Commands::SandboxWindow { state_file } => run_sandbox_window_process(Path::new(&state_file)),
        Commands::Mcp { http } => match http {
            Some(addr) => rt.block_on(mcp::run_http_server(&addr)),
            None => rt.block_on(mcp::run_stdio_server()),
        },
        Commands::Shortcut { name: None, .. } => {
            let all = shortcuts::load().map_err(anyhow::Error::msg)?;
            println!("{}", if all.is_empty() { "No saved shortcuts.".into() } else { shortcuts::summary(&all) });
            Ok(())
        }
        Commands::Shortcut { name: Some(name), delete: true, .. } => {
            anyhow::ensure!(shortcuts::remove(&name).map_err(anyhow::Error::msg)?, "There is no saved shortcut \"{name}\"");
            println!("Deleted \"{name}\".");
            Ok(())
        }
        Commands::Shortcut { name: Some(name), values, .. } => {
            let values = values.iter()
                .map(|v| v.split_once('=').map(|(k, v)| (k.trim().to_string(), v.into()))
                    .ok_or_else(|| anyhow::anyhow!("\"{v}\" is not name=value")))
                .collect::<Result<serde_json::Map<_, _>>>()?;
            run_desktop_task(&rt, mcp::run_shortcut(name, values.into()))
        }
        Commands::Connect { client, dry_run } => connect::run_connect(&client, dry_run),
        Commands::ReleaseKeygen { out } => {
            let pub_hex = updates::generate_signing_keypair(Path::new(&out))?;
            println!("Saved offline Ed25519 private key to {out}");
            println!("Keep that private key OFF GitHub. Embed this public key in builds:");
            println!("OPENDIVE_RELEASE_PUBKEY={pub_hex}");
            Ok(())
        }
        Commands::SignRelease { key, tag, file, out } => {
            let (sig_path, sha) = updates::sign_release_file(
                Path::new(&key),
                &tag,
                Path::new(&file),
                out.as_deref().map(Path::new),
            )?;
            println!("Signed {} (sha256: {}) -> {}", file, sha, sig_path.display());
            Ok(())
        }
        Commands::Snap { out, tab } => {
            if tab == "notch" { return notch::preview(&out); }
            if tab == "annotations" { return opendive_cursor::annotate::preview(&out); }
            let t = match tab.to_ascii_lowercase().as_str() {
                "models" => companion::ActiveTab::Models,
                "tests" => companion::ActiveTab::Tests,
                _ => companion::ActiveTab::Timeline,
            };
            companion::render_headless_snap(&out, t, &tab)?;
            println!("Rendered Rune UI snapshot to {}", out);
            Ok(())
        }
    }
}

#[cfg(any(windows, target_os = "linux"))]
fn run_desktop_task(rt: &tokio::runtime::Runtime, task: impl Future<Output = Result<()>>) -> Result<()> {
    rt.block_on(task)
}

/// The main thread draws the overlays, so it has to run its loop while the task works.
#[cfg(target_os = "macos")]
fn run_desktop_task(
    rt: &tokio::runtime::Runtime,
    task: impl Future<Output = Result<()>> + Send + 'static,
) -> Result<()> {
    use objc2_core_foundation::CFRunLoop;
    anyhow::ensure!(opendive_uia::ax::request_access(), "{}", opendive_uia::ax::ACCESS_HELP);
    if !opendive_cursor::screenshot::request_screen_recording() {
        tracing::warn!("Screen Recording is off, so screenshots will fail. Enable it in System Settings > Privacy & Security.");
    }
    let mtm = objc2::MainThreadMarker::new().expect("called from main");
    objc2_app_kit::NSApplication::sharedApplication(mtm)
        .setActivationPolicy(objc2_app_kit::NSApplicationActivationPolicy::Accessory);
    let task = rt.spawn(task);
    let waiter = rt.spawn(async move {
        let result = task.await;
        opendive_cursor::panel::on_main(|_| {
            if let Some(main) = CFRunLoop::main() { main.stop(); }
        });
        result
    });
    CFRunLoop::run();
    rt.block_on(waiter)??
}

fn run_gui(rt: tokio::runtime::Runtime, start_in_background: bool) -> Result<()> {
    let Some(instance) = instance::claim(&AppConfig::config_path()).map(Arc::new) else {
        return Ok(());
    };
    updates::cleanup_stale();
    // Both calls show the system prompt once. The timeline reports a missing permission.
    #[cfg(target_os = "macos")]
    {
        opendive_uia::ax::request_access();
        opendive_cursor::screenshot::request_screen_recording();
    }
    let cfg = Arc::new(RwLock::new(AppConfig::load()));
    let hub = SteeringHub::new();
    let traces = TraceStore::new();
    let uia = UiaEngine::start()?;
    let apps = AppCatalog::new_indexed();
    let cursor = CursorAnimator::start(hub.clone(), cfg.read().human_override_enabled).ok();
    let providers = ProviderEngine::new();
    providers.set_startup_notify(|| notch::wake());
    let watcher = UiaEventWatcher::start(
        uia.clone(),
        hub.clone(),
        cfg.read().dom_debounce_ms,
        rt.handle().clone(),
    )
    .ok();
    let logo = cursor.clone();
    let mut executor = ToolExecutor::new(uia.clone(), cursor, apps.clone());
    if let Some(ref w) = watcher {
        executor = executor.with_uia_signal(w.change_signal());
    }
    let voice_hub = hub.clone();
    #[cfg(not(target_os = "linux"))]
    let voice_hub = voice_hub.with_short_pause(|text| opendive_agent::chain::is_complete(text) || opendive_agent::scout::scout(text, true, None).complete);
    #[cfg(target_os = "linux")]
    let voice_hub = voice_hub
        .with_short_pause(opendive_agent::controller::short_navigation_request)
        .with_early_navigation(opendive_agent::controller::early_navigation_request);
    let voice = VoiceEngine::start(cfg.read().voice.clone(), voice_hub);
    let confirm_cfg = Arc::clone(&cfg);
    let confirm_voice = voice.clone();
    let confirm_hub = hub.clone();
    let mut harness = AgentHarness::new(providers.clone(), executor, traces, hub.clone())
        .with_confirm_handler(move |action, target, detail| {
            // Respect live config toggle even if flipped mid-run via "Bypass all"
            if !confirm_cfg.read().confirm_dialog_enabled {
                return true;
            }
            match confirm::request_human_confirmation_live(
                &confirm::ConfirmRequest {
                    action: action.to_string(),
                    target: target.to_string(),
                    detail: detail.to_string(),
                },
                Some(confirm_voice.clone()),
                Some(confirm_hub.clone()),
            ) {
                confirm::ConfirmOutcome::Approved => true,
                confirm::ConfirmOutcome::BypassAll => {
                    let mut c = confirm_cfg.write();
                    c.confirm_dialog_enabled = false;
                    let _ = c.save();
                    true
                }
                confirm::ConfirmOutcome::Denied => false,
            }
        });
    if let Some(ref w) = watcher {
        harness = harness.with_dom_watch_flag(w.active_flag());
        let _guard = rt.enter();
        harness.observer.spawn_event_refresher(uia.clone(), w.change_signal());
    }
    let installed_names: Vec<String> = apps
        .search(None, 200)
        .into_iter()
        .map(|a| a.name)
        .collect();
    voice.corrector().set_installed_apps(installed_names);
    voice.corrector().set_own_words(&cfg.read().voice.own_words);
    harness = harness.with_habits(AppConfig::config_path().with_file_name("habits.json"));
    let speech_corrector = voice.corrector().clone();
    harness = harness.with_context_sync(move |title, labels| {
        speech_corrector.set_visible_labels(title, labels);
    });

    let status = Arc::clone(&harness.live_status);
    opendive_agent::system::on_timer(move |text| {
        status.write().publish_reply(text);
        notch::wake();
    });
    if let Some(logo) = logo {
        let (status, voice, cfg) = (Arc::clone(&harness.live_status), voice.clone(), Arc::clone(&cfg));
        logo.watch(move || {
            if !cfg.read().animate_cursor {
                Mood::Away
            } else if is_working(&status.read()) {
                working(&status.read())
            } else if voice.is_listening() {
                Mood::Listening((voice.ui_state().rms_level * 12.).min(1.))
            } else {
                Mood::Away
            }
        });
    }

    // Pre-warm active ACP provider + standby configured session in background for 0ms first-turn setup!
    let warm_cfg = cfg.read().clone();
    let reflex_warm = harness.local_reflex.clone();
    if warm_cfg.local_reflex_enabled && opendive_providers::discover_local_reflex().is_ready() {
        rt.spawn(async move {
            if let Err(e) = reflex_warm.warm_up().await {
                tracing::debug!("Local Reflex background warm-up skipped: {e:#}");
            } else {
                tracing::info!("Local Reflex (Dive-Reflex-0.6B) warm and KV-pinned");
            }
        });
    }
    let providers_warm = providers
        .for_account(warm_cfg.account_id(&warm_cfg.provider))
        .with_cli_isolation(warm_cfg.cli_isolation_enabled()).planning_ahead(warm_cfg.think_ahead);
    rt.spawn(async move {
        let prompt = opendive_agent::harness::standby_system_prompt(&warm_cfg);
        providers_warm.wake_local(&warm_cfg, &prompt).await;
        if let Err(e) = providers_warm
            .warm_up_session(
                warm_cfg.provider.clone(),
                &warm_cfg.model,
                warm_cfg.reasoning_effort,
                &prompt,
            )
            .await
        {
            tracing::warn!("Background warm-up for {:?} skipped: {e:#}", warm_cfg.provider);
        } else {
            tracing::info!(
                "Persistent warm session ready for {:?} ({})",
                warm_cfg.provider,
                warm_cfg.model
            );
        }
    });

    // Quiet background network health probe (every 30s when enabled) so weak/offline internet
    // surfaces proactively in Dynamic Notch and Companion App and clears automatically on recovery.
    let net_harness = harness.clone();
    let net_cfg = Arc::clone(&cfg);
    rt.spawn(async move {
        tokio::time::sleep(Duration::from_secs(2)).await;
        let mut last_badge: Option<String> = None;
        loop {
            let mut interval = 30;
            let snapshot_cfg = net_cfg.read().clone();
            if snapshot_cfg.network_health_monitoring {
                let snap = net_harness.refresh_network_status(&snapshot_cfg, false).await;
                if snap.is_offline() { interval = 5; }
                let badge = snap.notch_badge();
                if badge != last_badge {
                    last_badge = badge;
                    notch::wake();
                }
            }
            tokio::time::sleep(Duration::from_secs(interval)).await;
        }
    });

    // One receiver owns both dispatch and steering. Always stay in ONE single continuous session
    // across mute/unmute, Stop/Cancel, >90s idle gaps, or model switches so context is NEVER lost
    // and Recent never splits one session into multiple chats (unless user clicks "New").
    let mut events = hub.subscribe();
    // Speech Stop must release held keys/buttons even if the task is waiting
    // inside a tool and its event receiver is temporarily busy.
    #[cfg(target_os = "linux")]
    {
        let mut stops = hub.subscribe();
        let stop_hub = hub.clone();
        rt.spawn(async move {
            loop {
                match stops.recv().await {
                    Ok(ev) if ev.signal == SteerSignal::Stop && stop_hub.is_cancelled() => {
                        let _ = opendive_cursor::emergency_release_all_inputs();
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    _ => {}
                }
            }
        });
    }
    let runner = harness.clone();
    let settings = Arc::clone(&cfg);
    let new_session_signal = Arc::new(AtomicBool::new(false));
    let new_session_bg = Arc::clone(&new_session_signal);
    rt.spawn(async move {
        let mut active_session: Option<opendive_agent::AgentRunOutcome> = None;
        loop {
            let ev = match events.recv().await {
                #[cfg(target_os = "linux")]
                Ok(ev) if ev.queued_epoch.is_some_and(|epoch| epoch != runner.hub.cancel_epoch()) => continue,
                Ok(ev) if ev.signal == SteerSignal::PrepareSession => {
                    if !runner.status().running {
                        let prep_runner = runner.clone();
                        let prep_cfg = settings.read().clone();
                        tokio::spawn(async move {
                            prep_runner.prepare_for_activation(&prep_cfg).await;
                        });
                    }
                    continue;
                }
                Ok(ev) if ev.signal == SteerSignal::UtteranceEnd || !ev.text_changed => continue,
                Ok(ev) if ev.is_user_intent() => ev,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                _ => continue,
            };
            if runner.status().running { continue; }
            #[cfg(target_os = "linux")]
            {
                let enabled = settings.read().jev_voice_filter;
                if voice_route::skip(&ev, &runner.hub, enabled, opendive_providers::jev::is_aside(&ev.text)).await {
                    continue;
                }
            }
            if new_session_bg.swap(false, std::sync::atomic::Ordering::SeqCst) {
                active_session = None;
            }
            notch::wake();
            let config = settings.read().clone();
            let outcome = {
                let run = without_panic(runner.run_with_events(ev, config, None, active_session.as_ref(), &mut events));
                // A task that ignores Stop must not keep the next one from starting.
                let stopped = async {
                    runner.hub.cancelled().await;
                    tokio::time::sleep(Duration::from_secs(2)).await;
                };
                tokio::select! {
                    biased;
                    outcome = run => outcome,
                    _ = stopped => Err(anyhow::anyhow!("Stopped by user.")),
                }
            };
            match outcome {
                Ok(outcome) => {
                    active_session = Some(outcome);
                    notch::wake();
                }
                Err(e) => {
                    runner.set_status_text(format!("Error: {e:#}"));
                    notch::wake();
                }
            }
        }
    });

    let open_companion = Arc::new(AtomicBool::new(false));
    let quit = Arc::new(AtomicBool::new(false));
    let notch_shared = Arc::new(notch::NotchShared {
        harness: harness.clone(),
        voice: voice.clone(),
        hub: hub.clone(),
        config: Arc::clone(&cfg),
        open_companion: Arc::clone(&open_companion),
        quit: Arc::clone(&quit),
    });
    app_control::spawn(&rt, &hub, voice.clone(), Arc::clone(&cfg), Arc::clone(&open_companion));
    notch::spawn_dynamic_notch(notch_shared)?;

    let harness_shutdown = harness.clone();
    let deps = Arc::new(companion::AppDeps {
        harness,
        voice: voice.clone(),
        hub,
        config: cfg,
        runtime: rt.handle().clone(),
        open_companion_signal: open_companion,
        quit_signal: quit,
        instance: Arc::clone(&instance),
        new_session_signal,
        start_in_background,
    });

    companion::run_rune_companion(deps);
    tracing::info!("Companion exited cleanly; running shutdown and pending update finish");

    notch::release_shortcut();
    instance.release();
    voice.shutdown();
    let _ = rt.block_on(async {
        tokio::time::timeout(Duration::from_secs(3), async {
            harness_shutdown.shutdown_local_reflex().await;
            opendive_providers::jev::shutdown_local().await;
            providers.shutdown_all().await;
        })
        .await
    });
    rt.shutdown_timeout(Duration::from_secs(1));
    let result = updates::finish();
    if let Err(e) = &result {
        tracing::error!("Update finish failed: {e:#}");
        package::report_error(e);
    }
    result
}

fn enable_codex_fast(cfg: &mut AppConfig) -> Result<()> {
    anyhow::ensure!(cfg.provider == ProviderKind::Codex, "--fast requires the Codex provider");
    cfg.codex_fast = true;
    Ok(())
}

async fn run_test_onejev(goal: String, do_install: bool, vision: bool) -> Result<()> {
    let mut status = opendive_providers::discover_onejev();
    println!("OneJev-0.8B status: {}", status.summary());
    if do_install && !status.is_installed() {
        println!(
            "Downloading pinned OneJev-0.8B pack ({} MB) with SHA-256 verification...",
            crate::install::onejev_download_mb()
        );
        let dir = crate::install::download_onejev(|p| {
            if p % 10 == 0 {
                println!("  OneJev-0.8B install: {p}%");
            }
        })
        .await?;
        println!("Installed OneJev-0.8B into {}", dir.display());
        status = opendive_providers::discover_onejev();
    }
    anyhow::ensure!(
        status.is_ready(),
        "OneJev-0.8B not ready: {} (run with --install or click Install OneJev-0.8B in Settings -> Model)",
        status.summary()
    );
    let t0 = std::time::Instant::now();
    let aside = opendive_providers::jev::is_aside(&goal).await;
    println!(
        "[Text Aside]  {} ms | \"{goal}\" -> is_aside={aside}",
        t0.elapsed().as_millis()
    );
    let t1 = std::time::Instant::now();
    let nav = opendive_providers::jev::navigation(&goal).await;
    println!(
        "[Text Nav]    {} ms | \"{goal}\" -> nav={nav:?}",
        t1.elapsed().as_millis()
    );
    if vision {
        let shot = opendive_cursor::screenshot::capture_screenshot(
            opendive_cursor::screenshot::ScreenResolution::P360,
            opendive_cursor::screenshot::ScreenshotScope::Window,
            &[],
        )?;
        let res = opendive_providers::onejev::shared_onejev()
            .verify_visual_outcome(&goal, "captured live window", &shot.base64_data)
            .await?;
        println!(
            "[Vision P360] {} ms | done={:.2} loading={:.2} blocker={} (conf={:.2})",
            res.elapsed_ms, res.done_prob, res.loading_prob, res.blocker, res.blocker_confidence
        );
    }
    opendive_providers::jev::shutdown_local().await;
    Ok(())
}

async fn run_test_reflex(goal: String, partial: bool) -> Result<()> {
    let status = opendive_providers::discover_local_reflex();
    println!("Local Reflex status: {}", status.summary());
    anyhow::ensure!(
        status.is_ready(),
        "Local Reflex not ready: {}",
        status.summary()
    );
    let uia = UiaEngine::start()?;
    let snap = uia.snapshot_foreground(60).await?;
    let dom = snap.to_compact_prompt(40);
    let client = opendive_providers::LocalReflexClient::new();
    // Warm call #1 (loads model + populates system KV cache)
    let r1 = client.infer(&goal, !partial, &[], &dom).await?;
    println!("[Cold/Load]  {} ms | {} -> {:?}", r1.elapsed_ms, r1.raw_ril, r1.decision);
    // Warm call #2 (measures true pinned-KV CPU turn latency!)
    let r2 = client.infer(&goal, !partial, &[], &dom).await?;
    println!("[Warm CPU]   {} ms | {} -> {:?}", r2.elapsed_ms, r2.raw_ril, r2.decision);
    client.shutdown().await;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn run_cli_task(
    goal: String,
    provider: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    fast: bool,
    realtime: bool,
    local_reflex: bool,
    no_cursor: bool,
    steer_after: Option<String>,
    steer_delay_ms: u64,
    trace_out: Option<String>,
) -> Result<()> {
    let mut cfg = AppConfig::load();
    if let Some(p) = provider.and_then(|s| ProviderKind::from_id(&s)) {
        cfg.provider = p;
    }
    if fast {
        enable_codex_fast(&mut cfg)?;
    }
    if realtime {
        cfg.realtime_mode = true;
        cfg.cursor_glide_ms = 0;
        if effort.is_none() {
            cfg.reasoning_effort = ReasoningEffort::None;
        }
    }
    if local_reflex {
        cfg.local_reflex_enabled = true;
    }
    if let Some(m) = model {
        cfg.model = m;
    }
    if let Some(e) = effort.and_then(|s| ReasoningEffort::from_str_loose(&s)) {
        cfg.reasoning_effort = e;
    }
    if no_cursor {
        cfg.animate_cursor = false;
    }

    let hub = SteeringHub::new();
    let traces = TraceStore::new();
    let uia = UiaEngine::start()?;
    let apps = AppCatalog::new_indexed();
    let cursor = if cfg.animate_cursor {
        CursorAnimator::start(hub.clone(), cfg.human_override_enabled).ok()
    } else {
        None
    };
    let providers = ProviderEngine::new();
    let mut executor = ToolExecutor::new(uia.clone(), cursor, apps);
    let watcher = UiaEventWatcher::start(
        uia,
        hub.clone(),
        cfg.dom_debounce_ms,
        tokio::runtime::Handle::current(),
    )
    .ok();
    if let Some(ref w) = watcher {
        executor = executor.with_uia_signal(w.change_signal());
        w.set_task_active(true);
    }
    let harness = AgentHarness::new(providers.clone(), executor, traces.clone(), hub.clone());

    let mut events = hub.subscribe();
    let initial_event = if let Some(extra_steer) = steer_after {
        let hub_s = hub.clone();
        let initial_goal = goal.clone();
        let session = 1u64;
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(steer_delay_ms)).await;
            let full = if extra_steer
                .trim()
                .to_ascii_lowercase()
                .starts_with(&initial_goal.trim().to_ascii_lowercase())
            {
                extra_steer.trim().to_string()
            } else {
                format!("{} {}", initial_goal.trim(), extra_steer.trim())
            };
            let words = full.split_whitespace().count();
            println!(">>> [SIMULATED 3-WORD MID-FLIGHT STEER @ {}ms]: \"{}\"", steer_delay_ms, full);
            hub_s.send(SteerEvent::voice_final(full, words).in_session(session).in_utterance(1));
        });
        let wc = goal.split_whitespace().count();
        SteerEvent::voice_partial(&goal, &goal, wc).in_session(1).in_utterance(1)
    } else {
        let wc = goal.split_whitespace().count();
        SteerEvent::text_final(&goal, wc)
    };

    println!(
        "=== OpenDive Run ===\nProvider: {} | Model: {} ({})\nGoal: {}\n",
        cfg.provider.display_name(),
        cfg.model,
        cfg.reasoning_effort.label(),
        goal
    );

    let outcome = harness
        .run_with_events(initial_event, cfg, None, None, &mut events)
        .await?;
    drop(watcher);

    if let Some(run) = traces.get_run(&outcome.run_id) {
        let md = run.to_markdown();
        println!("{}", md);
        if let Some(path) = trace_out {
            std::fs::write(&path, &md)?;
            println!("Saved trace to {}", path);
        }
    }

    providers.shutdown_all().await;
    anyhow::ensure!(outcome.success, "{}", outcome.summary);
    Ok(())
}

/// The recognizer needs about this long until a spoken word arrives as text.
const RECOGNITION_MS: u64 = 300;

/// Turns a panic inside a task into an error, so that the app goes on taking commands.
async fn without_panic<T>(run: impl std::future::Future<Output = Result<T>>) -> Result<T> {
    let mut run = std::pin::pin!(run);
    std::future::poll_fn(|cx| {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run.as_mut().poll(cx)))
            .unwrap_or_else(|_| std::task::Poll::Ready(Err(anyhow::anyhow!("The task failed unexpectedly. You can go on speaking."))))
    }).await
}

/// The pause where the text for `speak` has a "|". Long enough to end the utterance.
const BREATH: Duration = Duration::from_millis(1500);

/// Sends one utterance word by word, as the recognizer would.
async fn say(hub: &opendive_core::SteeringHub, words: &[String], begins: std::time::Instant, gap: Duration, utterance: u64) {
    let mut steerer = opendive_voice::steerer::IncrementalWordSteerer::new(3);
    let mut hear = |heard: &str| {
        while let (opendive_voice::steerer::SteerDecision::EmitPartial { full, delta, word_count, .. }, signal) =
            steerer.on_partial_adaptive(heard, false)
        {
            hub.send(SteerEvent::voice_partial(full, delta, word_count).in_session(1).in_utterance(utterance)
                .with_revision(steerer.revision()).with_signal(signal));
        }
    };
    let at = |ms: u64, words: usize| tokio::time::sleep_until((begins + gap * words as u32 + Duration::from_millis(ms)).into());
    for n in 1..=words.len() {
        let heard = words[..n].join(" ");
        // The recognizer reports several times per word.
        at(RECOGNITION_MS, n).await;
        hear(&heard);
        if gap > Duration::from_millis(160) {
            at(RECOGNITION_MS + 160, n).await;
            hear(&heard);
        }
    }
    let full = words.join(" ");
    // The recognizer hears the last words again before it is sure that the sentence is over.
    at(RECOGNITION_MS + 60, words.len()).await;
    hear(&full);
    at(if opendive_agent::chain::is_complete(&full) || opendive_agent::scout::scout(&full, true, None).complete { 416 } else { 780 }, words.len()).await;
    if let Some(end) = steerer.finalize_utterance(&full) {
        let ev = if end.text_changed { SteerEvent::voice_final(end.full, end.word_count) }
            else { SteerEvent::utterance_end(end.full, end.word_count, end.revision) };
        hub.send(ev.in_session(1).in_utterance(utterance).with_revision(end.revision));
    }
}

/// Everything that is needed to work on this desktop without the window of the app.
struct Desk {
    cfg: AppConfig,
    hub: SteeringHub,
    traces: TraceStore,
    providers: ProviderEngine,
    harness: AgentHarness,
}

impl Desk {
    async fn set_up(at_once: bool, provider: Option<String>, model: Option<String>) -> Result<Self> {
        let mut cfg = AppConfig::load();
        cfg.confirm_dialog_enabled &= !at_once;
        if let Some(p) = provider.and_then(|s| ProviderKind::from_id(&s)) {
            cfg.provider = p;
        }
        if let Some(m) = model {
            cfg.model = m;
        }
        if cfg.model.trim().is_empty() {
            cfg.model = "local".into();
        }
        let hub = SteeringHub::new();
        let traces = TraceStore::new();
        let uia = UiaEngine::start()?;
        let providers = ProviderEngine::new();
        let logo = cfg.animate_cursor.then(|| CursorAnimator::start(hub.clone(), false).ok()).flatten();
        let executor = ToolExecutor::new(uia, logo.clone(), AppCatalog::new_indexed());
        let harness = AgentHarness::new(providers.clone(), executor, traces.clone(), hub.clone())
            .with_habits(AppConfig::config_path().with_file_name("habits.json"));
        if let Some(logo) = logo {
            let status = Arc::clone(&harness.live_status);
            logo.watch(move || if is_working(&status.read()) { working(&status.read()) } else { Mood::Listening(0.5) });
        }
        // The companion does the same as soon as it runs.
        let prompt = opendive_agent::harness::standby_system_prompt(&cfg);
        let _ = providers.for_account(cfg.account_id(&cfg.provider)).with_cli_isolation(cfg.cli_isolation_enabled()).planning_ahead(cfg.think_ahead)
            .warm_up_session(cfg.provider.clone(), &cfg.model, cfg.reasoning_effort, &prompt).await;
        providers.for_account(cfg.account_id(&cfg.provider)).wake_local(&cfg, &prompt).await;
        if ProviderEngine::can_think_ahead(&cfg.provider) {
            // It reads the instructions in the background, long before someone speaks.
            tokio::time::sleep(Duration::from_secs(4)).await;
        }
        Ok(Self { cfg, hub, traces, providers, harness })
    }

    /// Hears a text word by word. "|" is a pause. Returns the runs, when it began and how long speaking took.
    async fn hear(&self, text: &str, words_per_minute: u64, before: Option<&opendive_agent::AgentRunOutcome>)
        -> Result<(Vec<opendive_agent::AgentRunOutcome>, std::time::Instant, Duration)>
    {
        let sentences: Vec<Vec<String>> = text.split('|').map(|s| s.split_whitespace().map(String::from).collect::<Vec<_>>()).filter(|s| !s.is_empty()).collect();
        anyhow::ensure!(!sentences.is_empty(), "say something");
        let gap = Duration::from_millis(60_000 / words_per_minute.clamp(30, 600));
        let speech_end = gap * sentences.iter().map(Vec::len).sum::<usize>() as u32 + BREATH * (sentences.len() - 1) as u32;
        // Numbers go on, so that nothing is taken for a repetition of the task before.
        static UTTERANCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let first = UTTERANCE.fetch_add(sentences.len() as u64, std::sync::atomic::Ordering::SeqCst);
        let events = self.hub.subscribe();
        // The microphone reports the first sound, and the screen is read from then on.
        let (harness, cfg) = (self.harness.clone(), self.cfg.clone());
        tokio::spawn(async move { harness.prepare_for_activation(&cfg).await });
        let started = std::time::Instant::now();
        let hub = self.hub.clone();
        let says = tokio::spawn(async move {
            let mut begins = started;
            for (utterance, words) in (first..).zip(sentences) {
                say(&hub, &words, begins, gap, utterance).await;
                begins += gap * words.len() as u32 + BREATH;
            }
        });
        Ok((self.work(says, events, before).await?, started, speech_end))
    }

    /// One run per utterance, unless a later one still finds the earlier one at work.
    async fn work(&self, mut says: tokio::task::JoinHandle<()>, mut events: tokio::sync::broadcast::Receiver<SteerEvent>,
        before: Option<&opendive_agent::AgentRunOutcome>) -> Result<Vec<opendive_agent::AgentRunOutcome>>
    {
        let mut runs: Vec<opendive_agent::AgentRunOutcome> = Vec::new();
        loop {
            let next = async {
                loop {
                    let ev = events.recv().await?;
                    if ev.is_user_intent() && has_words(&ev) && ev.signal != opendive_core::SteerSignal::UtteranceEnd { return anyhow::Ok(ev); }
                }
            };
            let first = tokio::select! {
                biased;
                ev = next => ev?,
                _ = &mut says, if !says.is_finished() || runs.is_empty() => {
                    match events.try_recv() {
                        Ok(ev) if ev.is_user_intent() && has_words(&ev) && ev.signal != opendive_core::SteerSignal::UtteranceEnd => ev,
                        _ if runs.is_empty() => anyhow::bail!("no words were recognized"),
                        _ => break,
                    }
                }
                else => break,
            };
            runs.push(self.harness.run_with_events(first, self.cfg.clone(), None, runs.last().or(before), &mut events).await?);
            if says.is_finished() { break; }
        }
        Ok(runs)
    }
}

async fn speak(text: String, wav: Option<String>, words_per_minute: u64, provider: Option<String>, model: Option<String>, at_once: bool) -> Result<()> {
    let desk = Desk::set_up(at_once, provider, model).await?;
    let (runs, started, speech_end) = if let Some(path) = wav {
        let events = desk.hub.subscribe();
        let voice = installed_voice(&desk.cfg).await?;
        let mut recognizer = TranscribeEngine::load_for_voice(&voice)?;
        let (samples, ..) = load_pcm16_wav_resampled(&path)?;
        let loud = samples.iter().rposition(|s| s.abs() > 0.02).unwrap_or(samples.len());
        // The first decode after loading is slow. The companion has long been running when someone speaks.
        recognizer.begin_stream()?;
        for frame in samples.chunks(512).take(60) { let _ = recognizer.feed_voiced(frame, true); }
        recognizer.reset();
        let started = std::time::Instant::now();
        let hub = desk.hub.clone();
        let says = tokio::task::spawn_blocking(move || {
            if let Err(e) = play_recording(&samples, recognizer, &voice, &hub, started) { eprintln!("{e:#}"); }
        });
        (desk.work(says, events, None).await?, started, Duration::from_millis(loud as u64 / 16))
    } else {
        desk.hear(&text, words_per_minute, None).await?
    };
    let outcome = runs.last().cloned().ok_or_else(|| anyhow::anyhow!("nothing was said"))?;
    println!("Speech ended after {} ms", speech_end.as_millis());
    let origin = chrono::Utc::now() - chrono::Duration::from_std(started.elapsed()).unwrap_or_default();
    let mut shown: Vec<&str> = Vec::new();
    // Everything that happened, not only what was done.
    let all = std::env::var_os("OPENDIVE_SPEAK_ALL").is_some();
    for done in &runs {
        // A run that is continued keeps its id.
        if shown.contains(&done.run_id.as_str()) { continue; }
        shown.push(&done.run_id);
        let Some(run) = desk.traces.get_run(&done.run_id) else { continue };
        for event in run.events.iter().filter(|e| all || matches!(e.kind, opendive_core::TraceEventKind::ToolCall | opendive_core::TraceEventKind::ToolResult | opendive_core::TraceEventKind::Error)) {
            println!("{:>6} ms  {}  {}", (event.timestamp - origin).num_milliseconds(), event.title,
                event.tool_args.as_ref().map(|a| a.to_string()).unwrap_or_default());
        }
    }
    println!("Finished after {} ms: {}", started.elapsed().as_millis(), outcome.summary);
    // The arrows fly home before a recording ends.
    if std::env::var_os("OPENDIVE_CAPTURE_OVERLAYS").is_some() { tokio::time::sleep(Duration::from_millis(2500)).await; }
    desk.providers.shutdown_all().await;
    anyhow::ensure!(outcome.success, "{}", outcome.summary);
    Ok(())
}

/// The voice settings, with the speech pack downloaded if it is missing.
async fn installed_voice(cfg: &AppConfig) -> Result<opendive_core::VoiceConfig> {
    if Path::new(&cfg.voice.stt_model_path).is_file() && Path::new(&cfg.voice.transcribe_dll_path).is_file() {
        return Ok(cfg.voice.clone());
    }
    let model = opendive_core::SpeechModel::Cohere2Nano;
    let dir = install::folder()?;
    println!("Downloading the speech pack ({} MB)", install::download_mb(model, false));
    install::download(&dir, model, |_| {}).await?;
    let mut voice = cfg.voice.clone();
    install::configure(&mut voice, &dir, model);
    Ok(voice)
}

/// Feeds a recording to the speech recognition at the speed it was spoken, like the microphone does.
fn play_recording(samples: &[f32], mut recognizer: TranscribeEngine, voice: &opendive_core::VoiceConfig, hub: &SteeringHub,
    started: std::time::Instant) -> Result<()> {
    use opendive_voice::{IncrementalWordSteerer, SteerDecision, VadEngine};
    let mut vad = VadEngine::load_or_fallback(Path::new(&voice.vad_model_path), voice.vad_silence_ms, 32);
    let mut steerer = IncrementalWordSteerer::new(voice.steer_word_stride);
    let (mut speaking, mut quiet, mut last, mut decode) = (false, 0, String::new(), 0);
    let mut confirmed_once = false;
    let silence = vec![0.0; 512];
    let mut lead: Vec<f32> = Vec::new();
    for n in 0.. {
        let frame = samples.get(n * 512..(n + 1) * 512).unwrap_or(&silence);
        let due = started + Duration::from_millis((n as u64 + 1) * 32);
        std::thread::sleep(due.saturating_duration_since(std::time::Instant::now()));
        let (voiced, ..) = vad.process(frame);
        if !speaking {
            lead.extend_from_slice(frame);
            if !voiced {
                lead.drain(..lead.len().saturating_sub(512 * 13));
                anyhow::ensure!(n < 1000, "no speech in the recording");
                continue;
            }
            recognizer.begin_stream()?;
            speaking = true;
            recognizer.feed_voiced(&lead, true)?;
            continue;
        }
        quiet = if voiced { 0 } else { quiet + 1 };
        let decoding = std::time::Instant::now();
        let text = recognizer.feed_voiced(frame, voiced)?;
        let decoding = decoding.elapsed().as_millis();
        let heard = text.trim();
        let confirmed = !confirmed_once && !heard.is_empty() && heard == last
            && (recognizer.heard_to_the_end() || recognizer.decodes().is_some_and(|d| d > decode));
        if !heard.is_empty() && (heard != last || confirmed) {
            confirmed_once = confirmed;
            decode = recognizer.decodes().unwrap_or(0);
            println!("{:>6} ms  heard: {heard}  (spoken until {} ms, recognized in {decoding} ms)",
                started.elapsed().as_millis(), (n + 1) * 32);
            last = heard.to_string();
            while let (SteerDecision::EmitPartial { full, delta, word_count, .. }, signal) = steerer.on_partial_adaptive(&text, false) {
                hub.send(SteerEvent::voice_partial(full, delta, word_count).in_session(1).in_utterance(1)
                    .with_revision(steerer.revision()).with_signal(signal));
            }
        }
        if quiet >= voice.vad_silence_ms as usize / 32 || (quiet == 13 && opendive_agent::chain::is_complete(&last)) {
            break;
        }
    }
    let mut full = recognizer.finalize()?;
    if full.trim().is_empty() { full = last; }
    println!("{:>6} ms  complete: {}", started.elapsed().as_millis(), full.trim());
    if let Some(end) = steerer.finalize_utterance(&full) {
        let ev = if end.text_changed { SteerEvent::voice_final(end.full, end.word_count) }
            else { SteerEvent::utterance_end(end.full, end.word_count, end.revision) };
        hub.send(ev.in_session(1).in_utterance(1).with_revision(end.revision));
    }
    Ok(())
}

fn has_words(ev: &SteerEvent) -> bool {
    !ev.text.trim().is_empty()
}

async fn run_uia_dump(max_nodes: usize) -> Result<()> {
    let uia = UiaEngine::start()?;
    let snap = uia.snapshot_foreground(max_nodes).await?;
    let compact = snap.to_compact_prompt(max_nodes);
    let est_tokens = (compact.len() as f32 / 4.0).ceil() as usize;
    println!("{}", compact);
    println!(
        "--- Summary: {} chars (~{} tokens), {} nodes, captured in {}ms ---",
        compact.len(),
        est_tokens,
        snap.nodes.len(),
        snap.captured_ms
    );
    Ok(())
}

async fn run_providers_probe(discover: bool) -> Result<()> {
    println!("Probing BYOS subscription CLIs (live_discover={})...", discover);
    let list = probe_all_providers(discover, &[]).await;
    for p in list {
        println!(
            "- {:22} | installed={:<5} | signed_in={:?} | protocol={:<18} | models={:<2} ({}) | {}",
            p.label,
            p.installed,
            p.signed_in,
            p.protocol,
            p.models.len(),
            p.source,
            p.executable_path.as_deref().unwrap_or(&p.login_command)
        );
        if let Some(old) = p.needs_update() {
            println!("    {}", old.message(p.kind.short_name()));
        }
        if discover && p.installed {
            let preview: Vec<&str> = p.models.iter().take(6).map(|m| m.id.as_str()).collect();
            println!("    sample models: {}", preview.join(", "));
        }
    }
    Ok(())
}

fn run_test_stt(wav_path: Option<String>, model_override: Option<String>) -> Result<()> {
    let mut cfg = AppConfig::load();
    if let Some(m) = model_override {
        cfg.voice.stt_model_path = m;
    }
    println!("Loading transcribe.cpp: {}", cfg.voice.transcribe_dll_path);
    println!("Loading STT model:      {}", cfg.voice.stt_model_path);
    let started = std::time::Instant::now();
    let mut eng = TranscribeEngine::load_for_voice(&cfg.voice)?;
    println!(
        "Loaded {} (transcribe.cpp {}) in {}ms! ABI verified OK.",
        eng.model_label(),
        eng.version(),
        started.elapsed().as_millis()
    );

    if let Some(path) = wav_path {
        let (samples_16k, orig_rate, channels) = load_pcm16_wav_resampled(&path)?;
        println!(
            "Streaming WAV '{}' ({}Hz {}ch -> {} samples @ 16kHz, {:.2}s) in 32ms (512-sample) chunks...",
            path,
            orig_rate,
            channels,
            samples_16k.len(),
            samples_16k.len() as f32 / 16000.0
        );
        let mut steerer = opendive_voice::IncrementalWordSteerer::new(cfg.voice.steer_word_stride);
        let mut vad = opendive_voice::VadEngine::load_or_fallback(
            Path::new(&cfg.voice.vad_model_path),
            cfg.voice.vad_silence_ms,
            32,
        );
        println!("VAD engine: {}", vad.label());
        let mut stream_started = false;
        let mut pre_speech: std::collections::VecDeque<Vec<f32>> = std::collections::VecDeque::new();
        let t0 = std::time::Instant::now();
        let mut last = String::new();
        for (idx, chunk) in samples_16k.chunks(512).enumerate() {
            if chunk.len() < 512 {
                break;
            }
            let (voiced, _rms, prob, ended) = vad.process(chunk);
            if !stream_started {
                if voiced {
                    println!("  [@{:>4}ms audio] Silero VAD onset (prob={:.3})", (idx + 1) * 32, prob);
                    eng.begin_stream()?;
                    stream_started = true;
                    let mut lead = Vec::new();
                    while let Some(f) = pre_speech.pop_front() {
                        lead.extend_from_slice(&f);
                    }
                    if !lead.is_empty() {
                        let _ = eng.feed_voiced(&lead, true);
                    }
                } else {
                    if pre_speech.len() >= 12 {
                        pre_speech.pop_front();
                    }
                    pre_speech.push_back(chunk.to_vec());
                    continue;
                }
            }
            let text = eng.feed_voiced(chunk, voiced)?;
            if !text.is_empty() && text != last {
                let audio_ms = (idx + 1) * 32;
                println!("  [@{:>4}ms audio] partial: \"{}\"", audio_ms, text);
                while let opendive_voice::SteerDecision::EmitPartial {
                    full,
                    delta,
                    word_count,
                    is_initial,
                } = steerer.on_partial(&text, false)
                {
                    println!(
                        "  >>> [3-WORD STEER {} | {} words]: full=\"{}\" | new=\"{}\"",
                        if is_initial { "START" } else { "UPDATE" },
                        word_count,
                        full,
                        delta
                    );
                }
                last = text;
            }
            if ended {
                println!("  [@{:>4}ms audio] Silero VAD end-of-speech!", (idx + 1) * 32);
                break;
            }
        }
        let final_txt = if stream_started {
            eng.finalize()?
        } else {
            String::new()
        };
        let chosen = if final_txt.trim().is_empty() {
            last
        } else {
            final_txt
        };
        let dec = steerer.on_final(&chosen);
        println!(
            "Finalized in {}ms wall-clock | FINAL: \"{}\" | STEER: {:?}",
            t0.elapsed().as_millis(),
            chosen,
            dec
        );
        return Ok(());
    }

    eng.begin_stream()?;
    let silence = vec![0.0f32; 1600]; // 100ms @ 16kHz
    let t1 = std::time::Instant::now();
    let partial = eng.feed(&silence)?;
    let feed_ms = t1.elapsed().as_millis();
    let final_txt = eng.finalize()?;
    println!(
        "Streaming feed(100ms PCM) succeeded in {}ms | partial={:?} | final={:?}",
        feed_ms, partial, final_txt
    );
    Ok(())
}

/// Minimal RIFF/WAVE PCM16 loader piped through our exact `Resampler16k` (simulating 10ms WASAPI callbacks).
fn load_pcm16_wav_resampled(path: &str) -> Result<(Vec<f32>, u32, usize)> {
    let data = std::fs::read(path)?;
    if data.len() < 44 || &data[0..4] != b"RIFF" || &data[8..12] != b"WAVE" {
        anyhow::bail!("not a valid RIFF/WAVE file: {}", path);
    }
    let mut pos = 12usize;
    let mut sample_rate = 16000u32;
    let mut channels = 1usize;
    let mut bits_per_sample = 16u16;
    let mut pcm_bytes: &[u8] = &[];
    while pos + 8 <= data.len() {
        let id = &data[pos..pos + 4];
        let size = u32::from_le_bytes(data[pos + 4..pos + 8].try_into()?) as usize;
        pos += 8;
        if pos + size > data.len() {
            break;
        }
        if id == b"fmt " && size >= 16 {
            channels = u16::from_le_bytes(data[pos + 2..pos + 4].try_into()?) as usize;
            sample_rate = u32::from_le_bytes(data[pos + 4..pos + 8].try_into()?);
            bits_per_sample = u16::from_le_bytes(data[pos + 14..pos + 16].try_into()?);
        } else if id == b"data" {
            pcm_bytes = &data[pos..pos + size];
            break;
        }
        pos += size + (size % 2);
    }
    if bits_per_sample != 16 || pcm_bytes.is_empty() {
        anyhow::bail!("expected 16-bit PCM WAV (got {} bits)", bits_per_sample);
    }
    let floats: Vec<f32> = pcm_bytes
        .chunks_exact(2)
        .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0)
        .collect();
    let mut resampler = opendive_voice::Resampler16k::new(sample_rate, channels);
    let callback_elems = ((sample_rate as usize / 100) * channels).max(channels);
    let mut out = Vec::new();
    for chunk in floats.chunks(callback_elems) {
        out.extend(resampler.push_interleaved(chunk));
    }
    Ok((out, sample_rate, channels))
}

async fn run_test_suite(
    mode: String,
    provider: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    fast: bool,
) -> Result<()> {
    let mut cfg = AppConfig::load();
    if let Some(p) = provider.and_then(|s| ProviderKind::from_id(&s)) {
        cfg.provider = p;
    }
    if fast {
        enable_codex_fast(&mut cfg)?;
    }
    if let Some(m) = model {
        cfg.model = m;
    }
    if let Some(e) = effort.and_then(|s| ReasoningEffort::from_str_loose(&s)) {
        cfg.reasoning_effort = e;
    }
    let hub = SteeringHub::new();
    let traces = TraceStore::new();
    let uia = UiaEngine::start()?;
    let apps = AppCatalog::new_indexed();
    let cursor = CursorAnimator::start(hub.clone(), false).ok();
    let providers = ProviderEngine::new();
    let executor = ToolExecutor::new(uia, cursor, apps);
    let harness = AgentHarness::new(providers.clone(), executor, traces, hub);

    let mut results = Vec::new();
    if matches!(mode.as_str(), "native" | "sandbox" | "all") {
        results.extend(run_sandbox_deterministic_tests(&harness, &cfg).await);
    }
    if mode == "sandbox" || mode == "all" {
        results.push(
            run_test_case(
                &harness,
                &cfg,
                "Sandbox Agent End-to-End",
                "In the OpenDive Sandbox Target window, type 'OpenDive' into the edit box, click Submit Query, toggle Enable Turbo, and click Increment Counter, then call done.",
                TestMode::Sandbox,
            )
            .await,
        );
    }
    if mode == "live" || mode == "all" {
        results.push(
            run_test_case(
                &harness,
                &cfg,
                "Live Calculator 12 + 34",
                "Open Calculator and compute 12 + 34, then report the result.",
                TestMode::Live,
            )
            .await,
        );
    }

    println!("\n=== OpenDive Test Suite Report ({}) ===", cfg.model);
    let mut all_ok = true;
    for r in &results {
        if !r.passed {
            all_ok = false;
        }
        println!(
            "[{}] {} | {:?} | {} steps | {} ms | {}",
            if r.passed { "PASS" } else { "FAIL" },
            r.name,
            r.mode,
            r.steps,
            r.duration_ms,
            r.details
        );
    }
    providers.shutdown_all().await;
    if !all_ok {
        anyhow::bail!("One or more test suite cases failed");
    }
    Ok(())
}
