//! Keeps typing out of places the model has not seen: a document that came up with old content, or
//! a window that moved to the front by itself.

use opendive_uia::{UiNode, UiSnapshot, WindowInfo};
use serde_json::Value;
use std::collections::HashSet;

/// Editors at least this high hold a document. Lower ones are single fields.
const DOCUMENT_HEIGHT: i32 = 100;

fn keys(tool: &str, args: &Value) -> Option<String> {
    match tool {
        "escape" => Some("escape".into()),
        "hotkey" | "press" | "press_key" | "keypress" | "key" => {
            Some(crate::executor::extract_hotkey_string(args).to_lowercase().replace(' ', ""))
        }
        _ => None,
    }
}

fn has_target(args: &Value) -> bool {
    ["id", "name"].iter().any(|k| args[*k].as_str().is_some_and(|t| !t.trim().is_empty()))
}

/// Whether the step sends keys to whatever has the focus.
pub fn types_blindly(tool: &str, args: &Value) -> bool {
    match tool {
        "type_text" => !has_target(args),
        "whiteboard" | "picture" => true,
        "clipboard_write" | "clipboard_copy_files" => args["paste"] == true,
        "hold_key" => true,
        _ => keys(tool, args).is_some_and(|k| !switches_window(tool, args) && k != "escape"),
    }
}

/// Whether the step is meant to bring another program to the front.
pub fn switches_window(tool: &str, args: &Value) -> bool {
    matches!(tool, "open_app" | "open_url" | "open_path" | "switch_tab" | "close_tab" | "window_control" | "focus_window" | "app_control" | "document" | "video" | "music" | "file")
        || keys(tool, args).is_some_and(|k| {
            k.split('+').any(|p| matches!(p, "win" | "super" | "meta" | "cmd" | "command")) || k.starts_with("alt+")
        })
}

/// Keys that only move or edit inside the focused control, so nothing needs to be watched between them.
pub fn stays_in_control(tool: &str, args: &Value) -> bool {
    match keys(tool, args) {
        Some(k) => {
            let mut parts: Vec<&str> = k.split('+').collect();
            let key = parts.pop().unwrap_or("");
            let plain = parts.iter().all(|p| matches!(*p, "ctrl" | "control" | "shift"));
            let edit = matches!(key, "left" | "right" | "up" | "down" | "home" | "end" | "backspace" | "delete" | "del");
            plain && (edit || (parts == ["ctrl"] && matches!(key, "a" | "c" | "x" | "v" | "z" | "y" | "b" | "i" | "u")))
        }
        None => tool == "type_text" && !has_target(args) && args["press_enter"] != true,
    }
}

/// File dialogs can belong to a helper process of the program that opened them.
fn is_dialog_helper(process: &str) -> bool {
    let p = process.to_lowercase();
    p.contains("pickerhost") || p.contains("portal")
}

/// Why blind keys must not go to `front`, when the steps so far were working in `expected`.
pub fn wrong_window(expected: Option<&str>, front: &WindowInfo) -> Option<String> {
    let expected = expected?;
    (!expected.eq_ignore_ascii_case(&front.process_name) && !is_dialog_helper(&front.process_name) && !is_dialog_helper(expected))
        .then(|| format!("\"{}\" ({}) is in front now instead of {expected}, so nothing was typed", front.title, front.process_name))
}

/// Follows one batch of steps and stops it before it changes a document the model has not seen.
#[derive(Default)]
pub struct DocumentGuard {
    /// Windows whose document was empty, or already on the screen the batch was planned on.
    cleared: HashSet<isize>,
    asked_for_new: bool,
    /// A document or a new window was opened. On a slow computer the old one can still be in front.
    opened: bool,
}

/// The title of the page in front if the keyboard belongs to the page itself or to a link in it. Words typed
/// there are lost or trigger its shortcuts. Drawing boards and online editors take keys anywhere.
fn page_without_field(now: &UiSnapshot) -> Option<&str> {
    const TAKES_KEYS: &[&str] = &["excalidraw", "docs.google", "figma", "canva", "miro", "tldraw", "office", "sharepoint", "onedrive", "notion", "draw.io", "diagrams.net",
        "monkeytype", "github.dev", "vscode", "overleaf"];
    let page = now.nodes.iter().find(|n| n.role == "doc")?;
    let place = format!("{} {}", now.window.title, page.value.as_deref().unwrap_or("")).to_lowercase();
    let focus = now.nodes.iter().rfind(|n| n.has_focus)?;
    let on_page = focus.role == "link" || focus.role == "doc" && focus.value.as_deref().is_some_and(|v| v.starts_with("http"));
    (on_page && !TAKES_KEYS.iter().any(|t| place.contains(t))).then_some(now.window.title.as_str())
}

impl DocumentGuard {
    /// `seen` is the screen the batch was planned on, `now` the current one.
    pub fn check(&mut self, seen: Option<&UiSnapshot>, now: &UiSnapshot, tool: &str, args: &Value) -> Result<(), String> {
        if switches_window(tool, args) {
            self.cleared.clear();
            self.asked_for_new = false;
            self.opened = match tool {
                "open_path" => true,
                "open_app" => args["args"].is_string() || !crate::executor::is_reuse_window_app(&args["app"].as_str().unwrap_or("").to_lowercase()),
                _ => false,
            };
            return Ok(());
        }
        let pressed = keys(tool, args);
        if let Some(k) = &pressed {
            if matches!(k.as_str(), "ctrl+n" | "ctrl+t" | "ctrl+shift+n") {
                self.cleared.clear();
                self.asked_for_new = true;
                self.opened = false;
                return Ok(());
            }
            if matches!(k.as_str(), "ctrl+tab" | "ctrl+shift+tab" | "ctrl+pageup" | "ctrl+pagedown") {
                self.cleared.clear();
                return Ok(());
            }
        }
        let edits = matches!(tool, "type_text") || (tool == "clipboard_write" && args["paste"] == true)
            || (tool == "clipboard_copy_files" && args["paste"] == true)
            || pressed.as_ref().is_some_and(|k| {
                let key = k.rsplit('+').next().unwrap_or("");
                matches!(key, "delete" | "del" | "backspace" | "enter" | "return")
                    || matches!(k.as_str(), "ctrl+x" | "ctrl+v" | "ctrl+z" | "ctrl+y" | "ctrl+s")
            });
        if !edits {
            return Ok(());
        }
        if crate::executor::is_chromium_or_browser(&now.window.process_name) {
            return match page_without_field(now).filter(|_| !has_target(args) && !matches!(pressed.as_deref(), Some("enter" | "return" | "ctrl+s"))) {
                Some(page) => Err(format!("The page \"{page}\" is in front and none of its text fields is active, so nothing was typed. Switch to the right tab first, or click the field")),
                None => Ok(()),
            };
        }
        if self.cleared.contains(&now.window.hwnd) {
            return Ok(());
        }
        let title = |s: &UiSnapshot| s.window.title.trim_start_matches(['*', '●', '•', ' ']).to_string();
        if !self.opened && seen.is_some_and(|s| s.window.hwnd == now.window.hwnd && title(s) == title(now)) {
            self.cleared.insert(now.window.hwnd);
            return Ok(());
        }
        let document = |n: &&UiNode| matches!(n.role.as_str(), "edit" | "doc") && n.rect.height() >= DOCUMENT_HEIGHT;
        let target = if has_target(args) {
            now.find_field(args["id"].as_str(), args["name"].as_str())
        } else {
            now.nodes.iter().rfind(|n| n.has_focus && matches!(n.role.as_str(), "edit" | "doc" | "combo"))
                .or_else(|| now.nodes.iter().find(document))
        };
        let Some(node) = target.filter(document) else { return Ok(()) };
        let empty = match node.value.as_deref() {
            Some(text) => text.trim().is_empty(),
            None => self.asked_for_new,
        };
        if !empty {
            return Err(format!(
                "\"{}\" is open with content you have not seen, so nothing was changed. For new text press ctrl+n first",
                now.window.title
            ));
        }
        self.cleared.insert(now.window.hwnd);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opendive_uia::Rect;
    use serde_json::json;

    fn editor(hwnd: isize, title: &str, value: Option<&str>, height: i32) -> UiSnapshot {
        UiSnapshot {
            window: WindowInfo { hwnd, title: title.into(), process_name: "notepad.exe".into(), ..Default::default() },
            nodes: vec![UiNode {
                id: "e2".into(), role: "doc".into(), name: "Text editor".into(), value: value.map(Into::into), has_focus: true,
                is_enabled: true, rect: Rect { left: 0, top: 0, right: 500, bottom: height }, ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn text_never_goes_to_a_page_without_an_active_field() {
        let mut page = editor(5, "Our history - Google Chrome", Some("https://school.example/history"), 700);
        page.window.process_name = "chrome.exe".into();
        let text = json!({"text": "1931"});
        let check = |s: &UiSnapshot, args: &Value| DocumentGuard::default().check(Some(s), s, "type_text", args);
        assert!(check(&page, &text).is_err());
        assert!(check(&page, &json!({"text": "1931", "id": "e9"})).is_ok());
        assert!(DocumentGuard::default().check(None, &page, "switch_tab", &json!({"target": "Excalidraw"})).is_ok());
        let mut board = page.clone();
        board.nodes[0].value = Some("https://excalidraw.com/".into());
        assert!(check(&board, &text).is_ok());
        // An editor inside the page has no address of its own.
        page.nodes[0].value = Some("Dear".into());
        assert!(check(&page, &text).is_ok());
    }

    #[test]
    fn typing_after_opening_a_document_waits_until_it_is_in_front() {
        let old = editor(5, "note - Notepad", Some("mine"), 400);
        let berlin = json!({"text": "Berlin"});
        let mut guard = DocumentGuard::default();
        assert!(guard.check(Some(&old), &old, "type_text", &berlin).is_ok());
        assert!(guard.check(Some(&old), &old, "open_app", &json!({"app": "notepad", "args": "private.txt"})).is_ok());
        assert!(guard.check(Some(&old), &old, "type_text", &berlin).is_err());
        let new = editor(6, "Untitled - Notepad", Some(""), 400);
        assert!(guard.check(Some(&old), &new, "type_text", &berlin).is_ok());
    }

    #[test]
    fn a_batch_never_edits_a_document_that_came_up_with_old_content() {
        let old = editor(5, "keybindings.json - Notepad", Some("{"), 400);
        let typed = json!({"text": "Berlin"});
        let mut guard = DocumentGuard::default();
        assert!(guard.check(None, &old, "type_text", &typed).unwrap_err().contains("keybindings.json"));
        assert!(guard.check(None, &old, "type_text", &json!({"name": "Text editor", "text": "a"})).is_err());
        assert!(guard.check(None, &old, "hotkey", &json!({"keys": "delete"})).is_err());
        assert!(guard.check(None, &editor(5, "x", None, 400), "type_text", &typed).is_err(), "unknown content");
        // Looking for text, a file name field, or a document the model saw is fine.
        assert!(guard.check(None, &old, "hotkey", &json!({"keys": "ctrl+f"})).is_ok());
        assert!(guard.check(None, &editor(6, "Save as", Some("*.txt"), 24), "type_text", &typed).is_ok());
        assert!(guard.check(Some(&old), &editor(5, "*keybindings.json - Notepad", Some("{a"), 400), "type_text", &typed).is_ok());
    }

    #[test]
    fn a_batch_keeps_writing_in_its_own_new_document_until_it_switches() {
        let mut guard = DocumentGuard::default();
        let typed = json!({"text": "Berlin"});
        assert!(guard.check(None, &editor(5, "Untitled", Some(""), 400), "type_text", &typed).is_ok());
        assert!(guard.check(None, &editor(5, "*Untitled", Some("Berlin"), 400), "type_text", &typed).is_ok());
        assert!(guard.check(None, &editor(5, "*Untitled", Some("Berlin"), 400), "open_app", &json!({"app": "notepad"})).is_ok());
        assert!(guard.check(None, &editor(5, "old", Some("text"), 400), "type_text", &typed).is_err());
        assert!(guard.check(None, &editor(5, "old", Some("text"), 400), "hotkey", &json!({"keys": "ctrl+n"})).is_ok());
        assert!(guard.check(None, &editor(5, "Untitled", None, 400), "type_text", &typed).is_ok());
    }

    #[test]
    fn blind_keys_need_the_same_program_in_front() {
        let front = |process: &str| WindowInfo { title: "T".into(), process_name: process.into(), ..Default::default() };
        assert!(wrong_window(Some("notepad.exe"), &front("claude.exe")).is_some());
        assert!(wrong_window(Some("notepad.exe"), &front("Notepad.exe")).is_none());
        assert!(wrong_window(Some("notepad.exe"), &front("PickerHost.exe")).is_none());
        assert!(wrong_window(None, &front("claude.exe")).is_none());
        assert!(types_blindly("hotkey", &json!({"keys": "ctrl+home"})) && !types_blindly("hotkey", &json!({"keys": "alt+tab"})));
        assert!(!types_blindly("type_text", &json!({"name": "To", "text": "a"})) && !types_blindly("click", &json!({"name": "To"})));
        let stays = |k: &str| stays_in_control("hotkey", &json!({"keys": k}));
        assert!(stays("shift+down") && stays("ctrl+a") && !stays("ctrl+s") && !stays("enter") && !stays("alt+left"));
    }
}
