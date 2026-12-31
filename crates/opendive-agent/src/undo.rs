//! Taking back what OpenDive did, as far as that is possible.

use opendive_uia::{UiSnapshot, WindowInfo};
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

/// Older actions stay. By then the user has usually gone on working with the result.
const FRESH: Duration = Duration::from_secs(5 * 60);
const KEPT: usize = 60;

/// One action and what it found before.
#[derive(Debug, Clone)]
pub struct Did {
    pub tool: String,
    pub args: Value,
    pub caption: String,
    /// The window it worked in, or the one in front before something was opened.
    pub window: Option<WindowInfo>,
    /// All windows there were before something was opened.
    pub windows: Vec<WindowInfo>,
    /// Role and content of the control before.
    pub control: Option<(String, Option<String>)>,
    /// What the control is called.
    pub name: Option<String>,
    /// The `system` arguments that bring back the earlier setting.
    pub setting: Option<Value>,
    command: u64,
    at: Instant,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Back {
    Keys(&'static str),
    /// Take back typing until the control has this content again.
    Text(Option<String>),
    /// Close what came up.
    Close,
    /// Go back one page, if the click led to another one.
    Page,
    /// Bring the earlier window to the front.
    Front,
    Step(&'static str, Value),
    Nothing,
}

impl Did {
    pub fn new(tool: &str, args: &Value, caption: String, snap: Option<&UiSnapshot>) -> Option<Self> {
        let waits = matches!(tool, "wait" | "watch_dom" | "inspect" | "screenshot" | "snippet" | "undo" | "done" | "answer" | "clear_annotations"
            | "annotate_screen" | "highlight" | "show_numbers" | "hide_numbers" | "clipboard_read" | "app_control")
            || tool.starts_with("list_") || tool.starts_with("read_") || tool.starts_with("memory_");
        if waits {
            return None;
        }
        let node = snap.and_then(|s| {
            let (id, name) = (args["id"].as_str(), args["name"].as_str());
            if id.is_some() || name.is_some() { s.find_node(id, name) } else { s.nodes.iter().rfind(|n| n.has_focus) }
        });
        Some(Self {
            tool: tool.into(), args: args.clone(), caption, window: snap.map(|s| s.window.clone()), windows: Vec::new(),
            control: node.map(|n| (n.role.clone(), n.value.clone())), name: node.map(|n| n.name.clone()).or_else(|| args["name"].as_str().map(str::to_string)), setting: None, command: 0, at: Instant::now(),
        })
    }

    pub fn opens(&self) -> bool {
        matches!(self.tool.as_str(), "open_app" | "open_url" | "open_path" | "document") || self.tool == "file" && self.args["action"] == "newest"
    }

    /// How to take it back.
    pub fn back(&self) -> Back {
        let role = self.control.as_ref().map_or("", |(role, _)| role.as_str());
        match self.tool.as_str() {
            "open_app" | "open_url" | "open_path" | "document" => Back::Close,
            "file" if self.args["action"] == "newest" => Back::Close,
            "file" => self.setting.clone().map_or(Back::Nothing, |args| Back::Step("file", args)),
            "video" => match self.args["action"].as_str().unwrap_or("") {
                action @ ("forward" | "back" | "faster" | "slower") => {
                    let other = match action { "forward" => "back", "back" => "forward", "faster" => "slower", _ => "faster" };
                    Back::Step("video", json!({"action": other, "seconds": self.args["seconds"]}))
                }
                "fullscreen" | "captions" | "theater" | "play_pause" | "mute" => Back::Step("video", self.args.clone()),
                _ => Back::Nothing,
            },
            "music" => Back::Keys("media_play_pause"),
            // What was sent with Enter does not come back by editing the field.
            "type_text" if self.args["press_enter"] == true => Back::Nothing,
            "type_text" => Back::Text(self.control.as_ref().and_then(|(_, value)| value.clone())),
            "whiteboard" | "picture" => Back::Keys("ctrl+z"),
            "clipboard_write" | "clipboard_copy_files" if self.args["paste"] == true => Back::Keys("ctrl+z"),
            "toggle" => {
                let mut args = self.args.clone();
                if let Some(on) = args["expect_checked"].as_bool() { args["expect_checked"] = json!(!on); }
                Back::Step("toggle", args)
            }
            "click" if role == "chk" => Back::Step("click", self.args.clone()),
            "click" if role == "link" => Back::Page,
            "scroll" => {
                let other = match self.args["direction"].as_str().unwrap_or("down") {
                    "down" => "up", "up" => "down", "left" => "right", "right" => "left",
                    _ => return Back::Nothing,
                };
                let mut args = self.args.clone();
                args["direction"] = json!(other);
                Back::Step("scroll", args)
            }
            "switch_tab" | "focus_window" => Back::Front,
            "close_tab" if self.args["all"] != true => Back::Keys("ctrl+shift+t"),
            "window_control" => match self.args["action"].as_str().unwrap_or("focus") {
                "focus" => Back::Front,
                "minimize" | "maximize" | "left" | "right" => Back::Step("window_control", json!({"action": "restore"})),
                "close" if self.args["app"].is_string() => Back::Step("open_app", json!({"app": self.args["app"]})),
                _ => Back::Nothing,
            },
            "system" => self.setting.clone().map_or(Back::Nothing, |args| Back::Step("system", args)),
            "hotkey" | "press" | "press_key" | "keypress" | "key" => {
                match crate::executor::extract_hotkey_string(&self.args).to_lowercase().replace(' ', "").as_str() {
                    "ctrl+z" => Back::Keys("ctrl+y"),
                    "ctrl+y" | "ctrl+v" | "ctrl+x" | "backspace" | "delete" | "ctrl+b" | "ctrl+i" | "ctrl+u" => Back::Keys("ctrl+z"),
                    "ctrl+t" => Back::Keys("ctrl+w"),
                    "ctrl+w" => Back::Keys("ctrl+shift+t"),
                    "ctrl+tab" => Back::Keys("ctrl+shift+tab"),
                    "ctrl+shift+tab" => Back::Keys("ctrl+tab"),
                    "alt+left" => Back::Keys("alt+right"),
                    "alt+right" => Back::Keys("alt+left"),
                    "ctrl++" => Back::Keys("ctrl+-"),
                    "ctrl+-" => Back::Keys("ctrl++"),
                    "win+d" => Back::Keys("win+d"),
                    "win+left" => Back::Keys("win+right"),
                    "win+right" => Back::Keys("win+left"),
                    "volume_up" => Back::Keys("volume_down"),
                    "volume_down" => Back::Keys("volume_up"),
                    _ => Back::Nothing,
                }
            }
            _ => Back::Nothing,
        }
    }
}

/// The latest actions, grouped by the command they belong to.
#[derive(Default)]
pub struct UndoLog(Mutex<(u64, Vec<Did>)>);

impl UndoLog {
    /// What follows belongs to a new command.
    pub fn begin(&self) {
        self.0.lock().0 += 1;
    }

    pub fn add(&self, mut did: Did) {
        let mut log = self.0.lock();
        did.command = log.0;
        did.at = Instant::now();
        log.1.push(did);
        let extra = log.1.len().saturating_sub(KEPT);
        log.1.drain(..extra);
    }

    /// What the current command has done so far.
    pub fn current(&self) -> Vec<Did> {
        let log = self.0.lock();
        log.1.iter().filter(|d| d.command == log.0).cloned().collect()
    }

    /// Takes the actions of the last command, or all recent ones, the newest first.
    pub fn take(&self, all: bool) -> Vec<Did> {
        let mut log = self.0.lock();
        log.1.retain(|d| d.at.elapsed() < FRESH);
        let Some(last) = log.1.last().map(|d| d.command) else { return Vec::new() };
        let from = if all { 0 } else { log.1.iter().position(|d| d.command == last).unwrap_or(0) };
        let mut taken: Vec<Did> = log.1.drain(from..).collect();
        taken.reverse();
        taken
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn did(tool: &str, args: Value) -> Did {
        Did::new(tool, &args, tool.into(), None).unwrap()
    }

    #[test]
    fn knows_the_way_back_and_when_there_is_none() {
        assert_eq!(did("open_app", json!({"name": "Paint"})).back(), Back::Close);
        assert_eq!(did("type_text", json!({"text": "Hallo"})).back(), Back::Text(None));
        assert_eq!(did("type_text", json!({"text": "Hallo", "press_enter": true})).back(), Back::Nothing);
        assert_eq!(did("scroll", json!({"direction": "down", "amount": 3})).back(), Back::Step("scroll", json!({"direction": "up", "amount": 3})));
        assert_eq!(did("toggle", json!({"name": "WLAN", "expect_checked": true})).back(), Back::Step("toggle", json!({"name": "WLAN", "expect_checked": false})));
        assert_eq!(did("hotkey", json!({"keys": "Ctrl+W"})).back(), Back::Keys("ctrl+shift+t"));
        assert_eq!(did("click", json!({"name": "Senden"})).back(), Back::Nothing);
        assert!(Did::new("wait", &json!({}), String::new(), None).is_none());
    }

    #[test]
    fn takes_back_one_command_at_a_time() {
        let log = UndoLog::default();
        log.begin();
        log.add(did("open_app", json!({"name": "Paint"})));
        log.begin();
        log.add(did("open_url", json!({"url": "a"})));
        log.add(did("scroll", json!({"direction": "down"})));
        log.begin(); // The request to undo is a command itself.
        let names = |all| log.take(all).iter().map(|d| d.tool.clone()).collect::<Vec<_>>();
        assert_eq!(names(false), ["scroll", "open_url"]);
        assert_eq!(names(false), ["open_app"]);
        assert!(names(false).is_empty());
    }
}
