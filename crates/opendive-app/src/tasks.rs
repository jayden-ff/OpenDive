//! `opendive tasks`: 30 everyday requests, spoken one after another, and what became of each.
//!
//! The same list before every release shows whether OpenDive got better or worse. It works on the real desktop, so
//! nothing private should be open.

use super::*;
use serde::Deserialize;

/// What counts as done. Everything that is given must hold.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Task {
    say: String,
    /// One of these is in the title of an open window.
    #[serde(default)]
    window: Vec<String>,
    #[serde(default)]
    gone: Vec<String>,
    /// One of these can be read in the window in front.
    #[serde(default)]
    shows: Vec<String>,
    /// One of these is in the answer.
    #[serde(default)]
    says: Vec<String>,
    /// One of these is in the answer or in a window.
    #[serde(default)]
    either: Vec<String>,
    /// One of these tools did something.
    #[serde(default)]
    used: Vec<String>,
    #[serde(default)]
    worked: bool,
    /// Needs no model, so it is done this many seconds after the last word.
    within: Option<f64>,
}

fn list(path: Option<&str>) -> Result<Vec<Task>> {
    let text = match path {
        Some(path) => std::fs::read_to_string(path)?,
        None => include_str!("../../../scripts/tasks.json").to_string(),
    };
    Ok(serde_json::from_str(&text)?)
}

struct Seen {
    success: bool,
    answer: String,
    windows: Vec<String>,
    front: String,
    tools: Vec<String>,
    /// Seconds from the last word to the end.
    after: f64,
}

fn has(text: &str, any: &[String]) -> bool {
    let text = text.to_lowercase();
    any.iter().any(|a| text.contains(&a.to_lowercase()))
}

/// What is missing. Empty means that the task was done.
fn missing(task: &Task, seen: &Seen) -> Vec<String> {
    let titles = seen.windows.join("\n");
    let mut wrong = Vec::new();
    let mut check = |ok: bool, what: String| if !ok { wrong.push(what); };
    check(!task.worked || seen.success, "it did not work".into());
    check(task.window.is_empty() || has(&titles, &task.window), format!("no window with {}", task.window.join(" or ")));
    check(task.gone.is_empty() || !has(&titles, &task.gone), format!("{} is still open", task.gone[..task.gone.len().min(1)].join("")));
    check(task.shows.is_empty() || has(&seen.front, &task.shows), format!("the window does not show {}", task.shows.join(" or ")));
    check(task.says.is_empty() || has(&seen.answer, &task.says), format!("the answer lacks {}", task.says.join(" or ")));
    check(task.either.is_empty() || has(&format!("{titles}\n{}\n{}", seen.front, seen.answer), &task.either), format!("nothing shows {}", task.either.join(" or ")));
    check(task.used.is_empty() || seen.tools.iter().any(|t| task.used.contains(t)), format!("none of {} was used", task.used.join(", ")));
    check(task.within.is_none_or(|most| seen.after <= most), format!("took {:.1} s", seen.after));
    wrong
}

pub(super) async fn run(file: Option<String>, only: Option<String>, words_per_minute: u64, provider: Option<String>, model: Option<String>) -> Result<()> {
    let tasks = list(file.as_deref())?;
    let chosen: Vec<usize> = match only.as_deref() {
        // "3-7,12"
        Some(only) => only.split(',').filter_map(|part| {
            let (a, b) = part.split_once('-').unwrap_or((part, part));
            Some(a.trim().parse::<usize>().ok()?..=b.trim().parse().ok()?)
        }).flatten().filter(|n| (1..=tasks.len()).contains(n)).collect(),
        None => (1..=tasks.len()).collect(),
    };
    let desk = Desk::set_up(true, provider, model).await?;
    let mut last: Option<opendive_agent::AgentRunOutcome> = None;
    // A run that goes on keeps its earlier events and counts.
    let mut asked_before: std::collections::HashMap<String, usize> = Default::default();
    let (mut good, mut firsts, mut totals) = (0, Vec::new(), Vec::new());
    println!(" No  done   first step   finished   model  request");
    for n in &chosen {
        let task = &tasks[n - 1];
        let (runs, started, spoken) = match tokio::time::timeout(Duration::from_secs(150), desk.hear(&task.say, words_per_minute, last.as_ref())).await {
            Ok(result) => result?,
            Err(_) => {
                desk.hub.request_cancel();
                println!("{n:>3}  no     took longer than 150 s                {}", task.say);
                last = None;
                tokio::time::sleep(Duration::from_secs(2)).await;
                continue;
            }
        };
        let total = started.elapsed();
        // A page needs a moment for its title.
        let mut wrong = Vec::new();
        let origin = chrono::Utc::now() - chrono::Duration::from_std(started.elapsed()).unwrap_or_default();
        let mut seen = Seen { success: runs.last().is_some_and(|r| r.success), answer: runs.iter().map(|r| r.summary.as_str()).collect::<Vec<_>>().join(" "),
            windows: Vec::new(), front: String::new(), tools: Vec::new(), after: total.as_secs_f64() - spoken.as_secs_f64() };
        let mut asked = 0;
        let (mut first, mut ids): (Option<i64>, Vec<&str>) = (None, Vec::new());
        for run in &runs {
            if ids.contains(&run.run_id.as_str()) { continue; }
            ids.push(&run.run_id);
            let Some(run) = desk.traces.get_run(&run.run_id) else { continue };
            let before = asked_before.insert(run.run_id.clone(), run.metrics.model_calls).unwrap_or(0);
            asked += run.metrics.model_calls.saturating_sub(before);
            for call in run.events.iter().filter(|e| matches!(e.kind, opendive_core::TraceEventKind::ToolCall | opendive_core::TraceEventKind::StreamAction)) {
                let at = (call.timestamp - origin).num_milliseconds();
                if at < 0 { continue; }
                first = Some(first.map_or(at, |f| f.min(at)));
                if let Some(tool) = &call.tool_name { seen.tools.push(tool.clone()); }
            }
        }
        for _ in 0..12 {
            seen.windows = desk.harness.executor.uia.list_windows().await.unwrap_or_default().into_iter().map(|w| w.title).collect();
            if !(task.shows.is_empty() && task.either.is_empty()) {
                seen.front = desk.harness.executor.uia.observe_foreground(200).await.map(|s| s.to_compact_prompt(200)).unwrap_or_default();
            }
            wrong = missing(task, &seen);
            if wrong.is_empty() { break; }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        let since_end = seen.after;
        good += usize::from(wrong.is_empty());
        if let Some(first) = first { firsts.push(first as f64 / 1000.0 - spoken.as_secs_f64()); }
        totals.push(since_end);
        println!("{n:>3}  {:<4}  {:>9}  {since_end:>+9.1}  {:>6}  {}{}", if wrong.is_empty() { "yes" } else { "no" },
            first.map_or("-".into(), |f| format!("{:+.1}", f as f64 / 1000.0 - spoken.as_secs_f64())), asked, task.say,
            if wrong.is_empty() { String::new() } else { format!("\n     {}", wrong.join(", ")) });
        last = runs.into_iter().last();
        tokio::time::sleep(Duration::from_millis(1200)).await;
    }
    let middle = |mut v: Vec<f64>| { v.sort_by(f64::total_cmp); v.get(v.len() / 2).copied().unwrap_or_default() };
    println!("{good} of {} done. In the middle, the first step came {:+.1} s and the end {:+.1} s after the last word.", chosen.len(), middle(firsts), middle(totals));
    desk.providers.shutdown_all().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_is_valid_and_every_task_can_be_checked() {
        let tasks = list(None).unwrap();
        assert_eq!(tasks.len(), 30);
        let nothing = Seen { success: false, answer: String::new(), windows: vec!["Rechner".into()], front: String::new(), tools: Vec::new(), after: 99.0 };
        for task in tasks.iter().filter(|t| t.window != ["Rechner", "Calculator"] || t.within.is_some()) {
            assert!(!missing(task, &nothing).is_empty(), "{} is always done", task.say);
        }
        let done = Seen { success: true, answer: String::new(), windows: vec!["Albert Einstein – Wikipedia".into()], front: String::new(), tools: Vec::new(), after: 0.4 };
        assert!(missing(&tasks[5], &done).is_empty());
    }
}
