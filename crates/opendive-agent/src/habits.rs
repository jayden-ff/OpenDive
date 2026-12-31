//! Remembers how a request was carried out, so that the same words work without a model the next time.
//!
//! Only what can be repeated blindly is kept: opening, clicking by name, typing what was said. The file stays on
//! this computer next to the settings.

use crate::undo::Did;
use opendive_core::german::fold;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::PathBuf;

const KEPT: usize = 300;
const MOST_STEPS: usize = 8;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub tool: String,
    pub args: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Habit {
    words: String,
    steps: Vec<Step>,
}

#[derive(Default)]
pub struct Habits {
    path: Option<PathBuf>,
    list: Mutex<Vec<Habit>>,
    /// The words of the request before. "Nein" and "undo" are about it.
    latest: Mutex<Option<String>>,
}

/// What was asked, without filler words, so that "mach mal bitte …" is the same as "mach …".
fn words(goal: &str) -> Vec<String> {
    goal.split(|c: char| c.is_whitespace() || c == '-').map(|w| fold(w.trim_matches(|c: char| !c.is_alphanumeric())))
        .filter(|w| !w.is_empty() && !crate::loose::is_idle(w)).collect()
}

/// These depend on what is on the screen, on the day or on what was said before.
const POINTS: &[&str] = &[
    "das", "dies", "diese", "diesen", "dieses", "dieser", "diesem", "es", "ihn", "ihm", "ihr", "sie", "hier", "dort", "da", "davon", "dazu", "darauf", "dafur", "damit", "daraus", "nochmal", "nochmals",
    "wieder", "weiter", "andere", "anderen", "anderes", "letzte", "letzten", "letztes", "vorherige", "vorherigen", "nachste", "nachsten", "nachstes", "neueste", "neuesten", "neuestes", "neuste", "neusten",
    "aktuell", "aktuelle", "aktuellen", "heute", "gestern", "morgen", "ubermorgen", "gerade", "eben", "vorhin", "selbe", "gleiche", "oben", "unten", "ersten", "erste", "erstes", "zweite", "zweiten",
    "this", "that", "these", "those", "it", "him", "her", "them", "here", "there", "again", "other", "last", "previous", "next", "latest", "newest", "current", "today", "yesterday", "tomorrow", "first", "second",
];
/// An answer changes, and what is written, drawn or sent should be new every time.
const ASKS: &[&str] = &[
    "was", "wie", "wer", "wo", "wann", "warum", "wieso", "welche", "welcher", "welches", "wieviel", "ist", "sind", "gibt", "hat", "erklar", "erklare", "fass", "fasse", "lies", "ubersetz", "ubersetze", "vergleich", "vergleiche",
    "zeichne", "mal", "male", "schick", "schicke", "sende", "antworte", "kauf", "kaufe", "bestell", "bestelle", "buch", "buche", "losch", "losche", "steckbrief", "whiteboard", "zusammenfassung", "aufsatz",
    "what", "how", "who", "where", "when", "why", "which", "is", "are", "does", "explain", "summarize", "read", "translate", "compare", "draw", "send", "reply", "buy", "order", "book", "delete", "essay", "nicht", "kein", "not", "don't",
];

fn repeatable(words: &[String]) -> bool {
    (2..=16).contains(&words.len()) && !words.iter().any(|w| POINTS.contains(&w.as_str()) || ASKS.contains(&w.as_str()))
}

/// The step in a form that still works tomorrow, when the numbers of the controls have changed.
fn portable(did: &Did, goal: &str) -> Option<Step> {
    let args = &did.args;
    let text = |key: &str| args[key].as_str().map(str::trim).filter(|t| !t.is_empty());
    let step = |tool: &str, args: Value| Some(Step { tool: tool.into(), args });
    match did.tool.as_str() {
        "open_app" | "open_path" | "open_url" | "switch_tab" | "video" | "music" | "system" => step(&did.tool, args.clone()),
        "window_control" if matches!(args["action"].as_str(), Some("focus" | "maximize" | "minimize" | "left" | "right")) => step(&did.tool, args.clone()),
        "scroll" if text("id").is_none() && args["x"].is_null() => step("scroll", args.clone()),
        "hotkey" => {
            let keys = crate::executor::extract_hotkey_string(args).to_lowercase().replace(' ', "");
            let harmless = matches!(keys.as_str(), "escape" | "tab" | "home" | "end" | "pagedown" | "pageup" | "f" | "k" | "f11" | "ctrl+t" | "ctrl+l" | "ctrl+f" | "ctrl+tab" | "ctrl+n");
            (harmless && args["x"].is_null()).then(|| step("hotkey", json!({"keys": keys})))?
        }
        "click" | "select" | "toggle" | "expand" => {
            // The control itself must have a name of its own, not a place on the screen.
            let name = did.name.as_deref().map(str::trim).filter(|n| (2..=60).contains(&n.chars().count()))?;
            // The model may click by name before the window was read.
            let role = did.control.as_ref().map_or("btn", |(role, _)| role.as_str());
            // What sends, buys or deletes is decided anew each time.
            (crate::consent::risk(role, &[name], false).is_none() && args["double"] != true && args["right"] != true && !name.chars().all(|c| c.is_ascii_digit())
                && matches!(role, "btn" | "link" | "tab" | "menu" | "item" | "chk" | "rad" | "radio" | "edit" | "combo")).then(|| {
                let mut kept = json!({"name": name});
                if args["expect_checked"].is_boolean() { kept["expect_checked"] = args["expect_checked"].clone(); }
                step(&did.tool, kept)
            })?
        }
        "type_text" => {
            // Only what the user said themselves.
            let typed = text("text")?;
            let (said, typed_words) = (words(goal).join(" "), words(typed).join(" "));
            if typed_words.is_empty() || !format!(" {said} ").contains(&format!(" {typed_words} ")) { return None; }
            let mut kept = json!({"text": typed});
            if let Some(name) = did.name.as_deref().map(str::trim).filter(|n| !n.is_empty() && n.chars().count() <= 60) { kept["name"] = json!(name); }
            if args["clear"] == true { kept["clear"] = json!(true); }
            if args["press_enter"] == true || typed.contains('\n') {
                // Enter in a search field searches. Elsewhere it may send a message.
                let field = did.name.as_deref().map(fold)?;
                if !["such", "search", "adress", "address", "url"].iter().any(|w| field.contains(w)) { return None; }
                kept["press_enter"] = json!(true);
            }
            step("type_text", kept)
        }
        _ => None,
    }
}

fn opens(step: &Step) -> bool {
    matches!(step.tool.as_str(), "open_app" | "open_url" | "open_path" | "music" | "system" | "video")
        || step.tool == "switch_tab" && step.args["fallback_url"].is_string()
}

/// The names of all steps that are kept.
pub(crate) fn tool_name(tool: &str) -> Option<&'static str> {
    ["open_app", "open_path", "open_url", "switch_tab", "video", "music", "system", "window_control", "scroll", "hotkey", "click", "select", "toggle", "expand", "type_text"]
        .into_iter().find(|t| *t == tool)
}

impl Habits {
    pub fn load(path: PathBuf) -> Self {
        let list = std::fs::read(&path).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
        Self { path: Some(path), list: Mutex::new(list), latest: Mutex::default() }
    }

    fn save(&self, list: &[Habit]) {
        let Some(path) = &self.path else { return };
        let write = || -> anyhow::Result<()> {
            if let Some(folder) = path.parent() { std::fs::create_dir_all(folder)?; }
            let new = path.with_extension("tmp");
            std::fs::write(&new, serde_json::to_vec(list)?)?;
            std::fs::rename(new, path)?;
            Ok(())
        };
        if let Err(e) = write() { tracing::warn!("Could not save what worked: {e:#}"); }
    }

    /// Notes what a request that worked has done. Returns whether it is known from now on.
    pub fn learn(&self, goal: &str, did: &[Did]) -> bool {
        let said = words(goal);
        let paints = goal.split_whitespace().next().is_some_and(|w| fold(w) == "mal");
        if goal.contains('?') || paints || !repeatable(&said) || did.is_empty() || did.len() > MOST_STEPS { return false; }
        let Some(steps) = did.iter().map(|d| portable(d, goal)).collect::<Option<Vec<Step>>>() else { return false };
        // Without it, the steps would land in whatever is in front.
        if !opens(&steps[0]) { return false; }
        let words = said.join(" ");
        let mut list = self.list.lock();
        list.retain(|h| h.words != words);
        list.push(Habit { words: words.clone(), steps });
        let extra = list.len().saturating_sub(KEPT);
        list.drain(..extra);
        self.save(&list);
        *self.latest.lock() = Some(words);
        true
    }

    /// The steps for these words, if they have worked before.
    pub fn steps(&self, goal: &str) -> Option<Vec<Step>> {
        let words = words(goal).join(" ");
        self.list.lock().iter().find(|h| h.words == words).map(|h| h.steps.clone())
    }

    /// Whether the user seems to be saying something that is known.
    pub fn may_become(&self, partial: &str) -> bool {
        let words = words(partial);
        if words.len() < 2 { return false; }
        // The last word may not be finished.
        let start = words.join(" ");
        self.list.lock().iter().any(|h| h.words.starts_with(&start))
    }

    pub fn forget(&self, goal: &str) {
        let words = words(goal).join(" ");
        self.drop(&words);
    }

    fn drop(&self, words: &str) {
        let mut list = self.list.lock();
        let before = list.len();
        list.retain(|h| h.words != words);
        if list.len() != before { self.save(&list); }
    }

    pub fn used(&self, goal: &str) {
        *self.latest.lock() = Some(words(goal).join(" "));
    }

    /// Before each request. "Nein, das andere" and "mach das rückgängig" mean that the last one was wrong.
    pub fn begin(&self, goal: &str) {
        let Some(latest) = self.latest.lock().take() else { return };
        if rejects(goal) { self.drop(&latest); }
    }

    pub fn clear(&self) {
        let mut list = self.list.lock();
        list.clear();
        self.save(&list);
    }

    pub fn count(&self) -> usize {
        self.list.lock().len()
    }
}

fn rejects(goal: &str) -> bool {
    let all: Vec<String> = goal.split_whitespace().map(|w| fold(w.trim_matches(|c: char| !c.is_alphanumeric()))).filter(|w| !w.is_empty()).collect();
    matches!(all.first().map(String::as_str), Some("nein" | "ne" | "nee" | "falsch" | "no" | "nope" | "wrong" | "undo" | "quatsch" | "nicht"))
        || all.iter().take(5).any(|w| matches!(w.as_str(), "ruckgangig" | "falsch" | "falsche" | "falschen" | "meinte" | "wrong" | "meant"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn did(tool: &str, args: Value, control: Option<(&str, &str)>) -> Did {
        let mut did = Did::new(tool, &args, tool.into(), None).unwrap();
        did.control = control.map(|(role, _)| (role.into(), None));
        did.name = control.map(|(_, name)| name.to_string());
        did
    }

    fn zetamac() -> Vec<Did> {
        vec![did("open_url", json!({"url": "https://arithmetic.zetamac.com/"}), None), did("click", json!({"id": "e14"}), Some(("btn", "Start")))]
    }

    #[test]
    fn the_same_words_need_no_model_the_next_time() {
        let habits = Habits::default();
        assert!(habits.learn("Starte eine Runde Zetamac", &zetamac()));
        let steps = habits.steps("Okay, starte bitte mal eine Runde Zetamac.").unwrap();
        assert_eq!(steps[1], Step { tool: "click".into(), args: json!({"name": "Start"}) });
        assert!(habits.may_become("starte eine Ru") && !habits.may_become("starte Paint"));
        assert_eq!(habits.steps("Starte eine Runde Zetamac mit Tom"), None);
        habits.begin("öffne Paint");
        habits.begin("nein, das andere");
        assert!(habits.steps("starte eine Runde Zetamac").is_some(), "the no was about Paint");
        habits.used("starte eine Runde Zetamac");
        habits.begin("Nein, das andere");
        assert_eq!(habits.count(), 0);
    }

    #[test]
    fn only_what_can_be_repeated_blindly_is_kept() {
        let habits = Habits::default();
        for goal in ["Starte das", "Öffne die neueste Folge von Dark", "Was ist Zetamac", "Starte Zetamac?", "Mal einen Hund", "Zetamac"] {
            assert!(!habits.learn(goal, &zetamac()), "{goal}");
        }
        let goal = "Schreib Hallo Welt in den Editor";
        let editor = || did("open_app", json!({"app": "notepad"}), None);
        assert!(habits.learn(goal, &[editor(), did("type_text", json!({"text": "Hallo Welt", "id": "e3"}), Some(("doc", "Text editor")))]));
        for step in [
            did("type_text", json!({"text": "Etwas Eigenes"}), None), did("click", json!({"x": 10, "y": 20}), None), did("click", json!({"id": "e9"}), Some(("btn", "7"))),
            did("hotkey", json!({"keys": "ctrl+w"}), None), did("hotkey", json!({"keys": "enter"}), None), did("click", json!({"id": "e9"}), Some(("btn", "Senden"))),
            did("type_text", json!({"text": "Hallo Welt", "press_enter": true}), Some(("edit", "Nachricht an Tom"))), did("whiteboard", json!({"cards": []}), None), did("drag", json!({}), None),
        ] {
            assert!(!habits.learn(goal, &[editor(), step.clone()]), "{} {}", step.tool, step.args);
        }
        assert!(habits.learn(goal, &[editor(), did("type_text", json!({"text": "Hallo Welt", "press_enter": true}), Some(("edit", "Suche")))]));
        assert!(!habits.learn(goal, &zetamac()[1..]), "nothing opens the page");
        assert!(!habits.learn(goal, &vec![editor(); 9]));
    }

    #[test]
    fn it_is_still_known_after_a_restart() {
        let path = std::env::temp_dir().join(format!("opendive-habits-{}.json", std::process::id()));
        Habits::load(path.clone()).learn("Starte eine Runde Zetamac", &zetamac());
        let again = Habits::load(path.clone());
        assert_eq!(again.count(), 1);
        again.clear();
        assert_eq!(Habits::load(path.clone()).count(), 0);
        std::fs::remove_file(path).unwrap();
    }
}
