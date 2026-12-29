//! Saved desktop_run batches. They replay without a model, so a repeated task takes one call or none.

use opendive_core::AppConfig;
use opendive_uia::UiSnapshot;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

/// Steps by lower-case name.
pub type Shortcuts = BTreeMap<String, Value>;

fn path() -> PathBuf {
    AppConfig::config_path().with_file_name("shortcuts.json")
}

pub fn load() -> Result<Shortcuts, String> {
    match std::fs::read_to_string(path()) {
        Ok(raw) => serde_json::from_str(&raw).map_err(|e| format!("{} can't be read: {e}", path().display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Shortcuts::new()),
        Err(e) => Err(e.to_string()),
    }
}

fn store(all: &Shortcuts) -> Result<(), String> {
    let path = path();
    let write = || -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let partial = path.with_extension("tmp");
        std::fs::write(&partial, serde_json::to_string_pretty(all)?)?;
        std::fs::rename(&partial, &path)
    };
    write().map_err(|e| e.to_string())
}

pub fn save(name: &str, steps: Value) -> Result<(), String> {
    let mut all = load()?;
    all.insert(name.trim().to_lowercase(), steps);
    store(&all)
}

pub fn remove(name: &str) -> Result<bool, String> {
    let mut all = load()?;
    let found = all.remove(&name.trim().to_lowercase()).is_some();
    if found {
        store(&all)?;
    }
    Ok(found)
}

/// Each name with its placeholders, such as `invoice(customer, amount)`.
pub fn summary(all: &Shortcuts) -> String {
    all.iter().map(|(name, steps)| {
        let mut keys = BTreeSet::new();
        placeholders(steps, &mut keys);
        if keys.is_empty() { name.clone() } else { format!("{name}({})", keys.into_iter().collect::<Vec<_>>().join(", ")) }
    }).collect::<Vec<_>>().join(", ")
}

/// Ids belong to one screen, so a saved step finds its control by name.
pub fn portable(steps: &Value, screen: Option<&UiSnapshot>) -> Result<Value, String> {
    let mut steps = steps.clone();
    for (i, step) in steps.as_array_mut().into_iter().flatten().enumerate() {
        let toggles = step["tool"] == "toggle";
        let Some(args) = step.get_mut("args").and_then(Value::as_object_mut) else { continue };
        let fail = |id: &str| format!("Step {} can't be saved: use the name of the control instead of {id}.", i + 1);
        for key in ["from_id", "to_id", "watch_id"] {
            if let Some(id) = args.get(key).and_then(Value::as_str) {
                return Err(fail(id));
            }
        }
        // "Tick the box" must not untick it the next time, when it is already ticked.
        if toggles && !args.contains_key("expect_checked") {
            let node = screen.and_then(|s| s.find_node(args.get("id").and_then(Value::as_str), args.get("name").and_then(Value::as_str)));
            let states = node.and_then(|n| n.state.as_deref()).unwrap_or("");
            if let Some(state) = states.split(',').find(|s| matches!(*s, "checked" | "unchecked")) {
                args.insert("expect_checked".into(), (state == "unchecked").into());
            }
        }
        let Some(id) = args.get("id").and_then(Value::as_str).map(str::to_string) else { continue };
        let named = |screen: &UiSnapshot| {
            let node = screen.nodes.iter().find(|n| n.id.eq_ignore_ascii_case(id.trim()))?;
            let only = screen.nodes.iter().filter(|n| n.name.eq_ignore_ascii_case(&node.name)).count() == 1;
            (only && !node.name.trim().is_empty()).then(|| node.name.clone())
        };
        let name = screen.and_then(named).ok_or_else(|| fail(&id))?;
        args.remove("id");
        args.insert("name".into(), name.into());
    }
    Ok(steps)
}

/// Fields may still hold the values of the last run, so the first text for each field replaces them.
pub fn replace_old_values(steps: &mut Value) {
    let mut seen = BTreeSet::new();
    for step in steps.as_array_mut().into_iter().flatten().filter(|s| s["tool"] == "type_text") {
        let Some(name) = step["args"]["name"].as_str().map(str::to_lowercase) else { continue };
        if seen.insert(name) && step["args"]["clear"].is_null() {
            step["args"]["clear"] = true.into();
        }
    }
}

/// The parts of `text` as (literal, placeholder) pairs.
fn split(text: &str) -> Vec<(&str, Option<&str>)> {
    let mut parts = Vec::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("{{") {
        let Some((key, tail)) = after.split_once("}}") else { break };
        parts.push((before, Some(key.trim())));
        rest = tail;
    }
    parts.push((rest, None));
    parts
}

fn placeholders(value: &Value, keys: &mut BTreeSet<String>) {
    match value {
        Value::String(text) => keys.extend(split(text).into_iter().filter_map(|(_, key)| key).map(String::from)),
        Value::Array(items) => items.iter().for_each(|v| placeholders(v, keys)),
        Value::Object(map) => map.values().for_each(|v| placeholders(v, keys)),
        _ => {}
    }
}

/// Puts the values in place of the placeholders. A value is only ever text, never a new step.
pub fn fill(steps: &Value, values: &Value) -> Result<Value, String> {
    let mut keys = BTreeSet::new();
    placeholders(steps, &mut keys);
    let text_of = |key: &str| match &values[key] {
        Value::String(text) => Some(text.clone()),
        Value::Null => None,
        other => Some(other.to_string()),
    };
    // Without values the braces are ordinary text, for example in a template language.
    if !values.is_object() {
        return Ok(steps.clone());
    }
    let missing: Vec<_> = keys.into_iter().filter(|key| text_of(key).is_none()).collect();
    if !missing.is_empty() {
        return Err(format!("Missing values: {}", missing.join(", ")));
    }
    fn walk(value: &Value, text_of: &dyn Fn(&str) -> Option<String>) -> Value {
        match value {
            Value::String(text) => split(text).into_iter()
                .map(|(before, key)| format!("{before}{}", key.and_then(text_of).unwrap_or_default()))
                .collect::<String>().into(),
            Value::Array(items) => items.iter().map(|v| walk(v, text_of)).collect(),
            Value::Object(map) => map.iter().map(|(k, v)| (k.clone(), walk(v, text_of))).collect::<Map<_, _>>().into(),
            other => other.clone(),
        }
    }
    Ok(walk(steps, &text_of))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_run_does_not_depend_on_what_the_first_one_left() {
        use opendive_uia::UiNode;
        let screen = UiSnapshot {
            nodes: vec![UiNode { id: "e1".into(), role: "chk".into(), name: "Gift".into(), state: Some("unchecked".into()), ..Default::default() }],
            ..Default::default()
        };
        let steps = serde_json::json!([{"tool": "toggle", "args": {"name": "Gift"}}, {"tool": "type_text", "args": {"name": "To", "text": "a"}},
            {"tool": "type_text", "args": {"name": "to", "text": "b"}}, {"tool": "type_text", "args": {"text": "c"}}]);
        let mut saved = portable(&steps, Some(&screen)).unwrap();
        assert_eq!(saved[0]["args"]["expect_checked"], true);
        replace_old_values(&mut saved);
        assert_eq!(saved[1]["args"]["clear"], true);
        assert!(saved[2]["args"]["clear"].is_null() && saved[3]["args"]["clear"].is_null());
    }
    use opendive_uia::UiNode;
    use serde_json::json;

    #[test]
    fn placeholders_are_filled_once_and_must_all_have_a_value() {
        let steps = json!([{"tool": "type_text", "args": {"name": "To", "text": "Hi {{ who }}, {{amount}} €", "clear": true}}]);
        let filled = fill(&steps, &json!({"who": "{{amount}}", "amount": 5})).unwrap();
        assert_eq!(filled[0]["args"], json!({"name": "To", "text": "Hi {{amount}}, 5 €", "clear": true}));
        assert_eq!(fill(&steps, &json!({"who": "Mia"})).unwrap_err(), "Missing values: amount");
        assert_eq!(fill(&steps, &Value::Null).unwrap(), steps);
        assert_eq!(summary(&Shortcuts::from([("mail".into(), steps)])), "mail(amount, who)");
    }

    #[test]
    fn a_saved_step_names_its_control_or_is_refused() {
        let node = |id: &str, name: &str| UiNode { id: id.into(), name: name.into(), ..Default::default() };
        let screen = UiSnapshot { nodes: vec![node("e1", "Save"), node("e2", "Row"), node("e3", "Row"), node("e4", "")], ..Default::default() };
        let click = |id: &str| json!([{"tool": "click", "args": {"id": id}}]);
        assert_eq!(portable(&click("e1"), Some(&screen)).unwrap()[0]["args"], json!({"name": "Save"}));
        for id in ["e2", "e4", "e9"] {
            assert!(portable(&click(id), Some(&screen)).is_err(), "{id}");
        }
        assert!(portable(&click("e1"), None).is_err());
        assert!(portable(&json!([{"tool": "drag_drop", "args": {"from_id": "e1"}}]), Some(&screen)).is_err());
    }
}
