//! Closing things, sound, window sizes and music, however loosely they are worded: "okay super, jetzt
//! mach mal bitte Chrome zu", "good job, now close all the tabs".
//!
//! Every word must be understood. If one is left over, the model decides.

use crate::everyday::Action;
use opendive_core::german::fold;
use opendive_cursor::AppCatalog;
use serde_json::{Value, json};

/// Words that carry no meaning next to an instruction.
const IDLE: &[&str] = &[
    "ah", "ahm", "eh", "ehm", "hm", "hmm", "mh", "uh", "um", "uhm", "erm", "oh", "mal", "bitte", "halt", "so", "einfach", "kurz", "jetzt", "doch",
    "schon", "gerne", "gern", "eben", "ja", "ok", "okay", "also", "erstmal", "noch", "gleich", "auch", "direkt", "schnell", "nun", "dann", "danach",
    "please", "just", "now", "then", "hey", "yeah", "yes", "wieder", "bisschen", "sofort", "quickly", "real", "quick", "super", "danke", "perfekt", "cool",
    "great", "thanks", "nice", "alright", "genau", "gut", "for", "me", "mir", "right", "again",
];
/// Said before the instruction.
const PRAISE: &[&str] = &["good job", "gut gemacht", "well done", "thank you", "danke schon", "alles klar", "great job", "nice job", "sehr gut", "good work"];
const ASKS: &[&str] = &["kannst du", "konntest du", "kannst", "can you", "could you", "would you", "i want you to", "ich will dass du", "ich mochte dass du"];
const ARTICLES: &[&str] = &[
    "der", "die", "das", "den", "dem", "the", "my", "mein", "meine", "meinen", "this", "that", "diesen", "dieses", "diese", "aktuelle", "aktuellen", "current",
    "app", "programm",
];
const EVERY: &[&str] = &["alle", "alles", "allen", "samtliche", "all", "every", "everything", "of"];
const SOUND: &[&str] = &["musik", "ton", "sound", "video", "lautstarke", "volume", "music", "laptop", "pc", "computer", "song", "lied", "it", "es"];
/// These name no page: "close the other tabs", "schließ den letzten Tab".
const VAGUE: &[&str] = &["other", "others", "last", "first", "second", "next", "left", "right", "old", "open", "new", "anderen", "andere", "restlichen",
    "letzten", "letzte", "ersten", "erste", "zweiten", "nachsten", "linken", "rechten", "alten", "offenen", "neuen", "chrome", "edge", "browser",
    "two", "three", "zwei", "drei", "ausser", "except", "but", "und", "and", "nicht", "not"];
const BROWSERS: &[&str] = &["chrome", "edge", "firefox", "brave", "opera", "browser", "vivaldi", "google chrome", "microsoft edge"];

/// `raw` keeps the spelling, `fold` is what is compared.
struct Said<'a> {
    raw: &'a str,
    fold: String,
}

pub(crate) fn is_idle(word: &str) -> bool {
    IDLE.contains(&word)
}

/// Nothing but "okay super danke".
pub(crate) fn says_nothing(text: &str) -> bool {
    said(text).is_empty()
}

/// The words without fillers and polite beginnings.
fn said(text: &str) -> Vec<Said<'_>> {
    let mut words = asked(text);
    words.retain(|w| !is_idle(&w.fold));
    words
}

/// The words from where the instruction begins.
fn asked(text: &str) -> Vec<Said<'_>> {
    let mut words: Vec<Said> = text.split_whitespace()
        .map(|raw| raw.trim_matches(|c: char| !c.is_alphanumeric() && c != '%'))
        .map(|raw| Said { raw, fold: fold(raw) }).filter(|w| !w.fold.is_empty()).collect();
    loop {
        let before = words.len();
        for lead in PRAISE.iter().chain(ASKS) {
            let lead: Vec<&str> = lead.split(' ').collect();
            if words.len() >= lead.len() && lead.iter().zip(&words).all(|(l, w)| *l == w.fold) {
                words.drain(..lead.len());
            }
        }
        while words.first().is_some_and(|w| is_idle(&w.fold)) { words.remove(0); }
        if words.len() == before { return words; }
    }
}

/// `ended` when no more words can be added. Before that only what cannot go on counts: "mach Chrome zu".
pub(crate) fn action(clause: &str, ended: bool, apps: Option<&AppCatalog>) -> Option<Action> {
    let words = said(clause);
    let folded: Vec<&str> = words.iter().map(|w| w.fold.as_str()).collect();
    if let Some((object, over)) = object_of_closing(&folded) {
        let (tool, mut args) = if ended || over { close(object, apps)? } else { return None };
        if tool == "close_tab" {
            // Titles are written with umlauts.
            let target = args["target"].as_str().unwrap_or("").split(' ')
                .map(|t| words.iter().flat_map(|w| w.raw.split('-')).find(|raw| fold(raw) == t).unwrap_or(t)).collect::<Vec<_>>().join(" ");
            args["target"] = json!(target);
        }
        return Some((tool, args));
    }
    if let Some((action, over)) = sound(&folded) {
        // "Mach etwas lauter" was already heard without "etwas".
        let little = clause.split_whitespace().any(|w| matches!(fold(w).as_str(), "bisschen" | "etwas" | "little" | "bit"));
        return (ended || over).then(|| volume(action, little));
    }
    if let Some((action, object, over)) = size(&folded) {
        if !ended && !over { return None; }
        return window(action, object, apps);
    }
    if !ended { return None; }
    if let Some(action) = side(&folded, apps) { return Some(action); }
    music(&asked(clause))
}

/// Whether the next words may still turn this into something from here, so that it is not given up yet.
pub(crate) fn may_become(clause: &str) -> bool {
    let words = said(clause);
    let folded: Vec<&str> = words.iter().map(|w| w.fold.as_str()).collect();
    match folded.as_slice() {
        ["geh" | "gehe" | "go", rest @ ..] => rest.len() <= 2,
        ["mach" | "mache" | "dreh" | "drehe" | "turn" | "stell" | "stelle" | "make", rest @ ..] =>
            rest.len() <= 3 && !rest.iter().any(|w| matches!(*w, "ein" | "eine" | "einen" | "a" | "an" | "draus" | "daraus" | "was")),
        ["schlies" | "schliese" | "schliess" | "schliesse" | "beende" | "close" | "quit" | "minimiere" | "maximiere" | "minimize" | "maximize", rest @ ..] => rest.len() <= 2,
        ["spiel" | "spiele" | "play"] => true,
        ["spiel" | "spiele" | "play", rest @ ..] => rest.len() <= 6
            && matches!(rest[0], "musik" | "music" | "etwas" | "was" | "das" | "the" | "some" | "ein" | "first" | "lied" | "song"),
        _ => false,
    }
}

/// What to close, and whether the verb came last.
fn object_of_closing<'a>(words: &'a [&'a str]) -> Option<(&'a [&'a str], bool)> {
    match words {
        ["schlies" | "schliese" | "schliess" | "schliesse" | "beende" | "beend" | "close" | "quit" | "exit", rest @ ..] if !rest.is_empty() => Some((rest, false)),
        ["mach" | "mache", rest @ .., "zu"] if !rest.is_empty() => Some((rest, true)),
        [rest @ .., "schliesen" | "schliessen" | "zumachen" | "beenden" | "schliest" | "zumachst"] if !rest.is_empty() => Some((rest, true)),
        _ => None,
    }
}

fn close(object: &[&str], apps: Option<&AppCatalog>) -> Option<Action> {
    let all = object.iter().any(|w| EVERY.contains(w));
    let rest: Vec<&str> = object.iter().copied().filter(|w| !EVERY.contains(w) && !ARTICLES.contains(w))
        // "YouTube-Tabs"
        .flat_map(|w| if w.ends_with("-tab") || w.ends_with("-tabs") { w.split('-').collect() } else { vec![w] }).collect();
    let control = |action: &str, title: &str| Some(("window_control", json!({"action": action, "title": title})));
    match rest.as_slice() {
        ["tab"] | ["browser", "tab"] | ["chrome", "tab"] if !all => Some(("hotkey", json!({"keys": if cfg!(target_os = "macos") { "cmd+w" } else { "ctrl+w" }}))),
        ["tab" | "tabs"] | ["browser" | "chrome", "tabs"] if all => named("close", "browser", apps),
        ["fenster" | "window"] if !all => control("close", ""),
        // "Schließ alles", "close all windows"
        [] | ["fenster" | "windows" | "window" | "apps" | "programme" | "programs" | "anwendungen"] if all => control("close_all", ""),
        // "Schließ das Programm", "close this app"
        [] if object.iter().any(|w| matches!(*w, "app" | "programm")) => control("close", ""),
        [] => None,
        // "alle YouTube-Tabs", "the YouTube tab", "every tab with Netflix"
        [name @ .., "tab" | "tabs"] | ["tab" | "tabs", "mit" | "von" | "with" | "from", name @ ..] if !name.is_empty() && name.len() <= 3 && !name.iter().any(|w| VAGUE.contains(w)) =>
            Some(("close_tab", json!({"target": name.join(" "), "all": all || rest.contains(&"tabs")}))),
        name if !all => named("close", &name.join(" "), apps),
        _ => None,
    }
}

/// Only for programs that are installed, so that a misheard name closes nothing.
fn named(action: &str, name: &str, apps: Option<&AppCatalog>) -> Option<Action> {
    if BROWSERS.contains(&name) {
        let title = name.rsplit(' ').next().unwrap_or(name);
        return Some(("window_control", json!({"action": action, "title": title, "app": if title == "browser" { "chrome" } else { title }})));
    }
    let request = opendive_core::german::open_request(&format!("öffne {name}"))?;
    let (tool, args) = crate::local::launch_with_catalog_state(&request, true, apps)?;
    let app = args["app"].as_str().filter(|_| tool == "open_app")?;
    Some(("window_control", json!({"action": action, "title": name, "app": app})))
}

/// By how many percent the volume changes, and whether that is all.
fn sound(words: &[&str]) -> Option<(i64, bool)> {
    let bare: Vec<&str> = words.iter().copied()
        .filter(|w| !SOUND.contains(w) && !ARTICLES.contains(w) && !matches!(*w, "etwas" | "a" | "little" | "bit" | "ein")).collect();
    let much = bare.iter().any(|w| matches!(*w, "viel" | "deutlich" | "much" | "way" | "lot"));
    let bare: Vec<&str> = bare.into_iter().filter(|w| !matches!(*w, "viel" | "deutlich" | "much" | "way" | "lot")).collect();
    let about_sound = words.iter().any(|w| SOUND.contains(w));
    let up = match bare.as_slice() {
        ["lauter"] | ["mach" | "mache" | "stell" | "stelle" | "dreh" | "drehe", "lauter"] | ["louder"] | ["make", "louder"] | ["lauter", "machen" | "stellen"] => true,
        ["leiser"] | ["mach" | "mache" | "stell" | "stelle" | "dreh" | "drehe", "leiser"] | ["quieter"] | ["make", "quieter"] | ["leiser", "machen" | "stellen"] => false,
        ["turn", "up"] | ["dreh" | "drehe" | "mach" | "mache", "auf" | "hoch"] if about_sound => true,
        ["turn", "down"] | ["dreh" | "drehe" | "mach" | "mache", "runter"] if about_sound => false,
        _ => return None,
    };
    let by = if much { 30 } else { 12 };
    Some((if up { by } else { -by }, !words.contains(&"turn")))
}

fn volume(by: i64, little: bool) -> Action {
    if cfg!(any(windows, test)) {
        return ("system", json!({"action": "volume", "change": if little { by / 2 } else { by }}));
    }
    ("hotkey", json!({"keys": if by > 0 { "volume_up" } else { "volume_down" }}))
}

fn size<'a>(words: &'a [&'a str]) -> Option<(&'static str, &'a [&'a str], bool)> {
    Some(match words {
        ["mach" | "mache", rest @ .., "klein"] => ("minimize", rest, true),
        ["mach" | "mache", rest @ .., "fenster", "groser"] => ("maximize", &words[1..rest.len() + 2], true),
        ["mach" | "mache", rest @ .., "gros"] => ("maximize", rest, true),
        ["minimiere" | "minimier" | "minimize", rest @ ..] => ("minimize", rest, false),
        ["maximiere" | "maximier" | "maximize", rest @ ..] => ("maximize", rest, false),
        [rest @ .., "minimieren"] => ("minimize", rest, true),
        [rest @ .., "maximieren"] => ("maximize", rest, true),
        _ => return None,
    })
}

/// "Schieb Chrome nach links"
fn side(words: &[&str], apps: Option<&AppCatalog>) -> Option<Action> {
    let (name, side) = match words {
        ["schieb" | "schiebe" | "pack" | "packe" | "mach" | "mache" | "setz" | "setze" | "zieh" | "ziehe" | "move" | "put" | "snap" | "leg" | "lege", name @ .., side] => (name, *side),
        _ => return None,
    };
    let name = name.strip_suffix(&["nach"]).or(name.strip_suffix(&["to", "the"])).or(name.strip_suffix(&["on", "the"])).or(name.strip_suffix(&["to"])).unwrap_or(name);
    let action = match side { "links" | "left" => "left", "rechts" => "right", _ => return None };
    let name: Vec<&str> = name.iter().copied().filter(|w| !ARTICLES.contains(w)).collect();
    if name.is_empty() || name.len() > 3 || !cfg!(any(windows, test)) { return None; }
    named(action, &name.join(" "), apps)
}

fn window(action: &str, object: &[&str], apps: Option<&AppCatalog>) -> Option<Action> {
    if object.iter().any(|w| EVERY.contains(w)) { return None; }
    let rest: Vec<&str> = object.iter().copied().filter(|w| !ARTICLES.contains(w)).collect();
    match rest.as_slice() {
        ["fenster" | "window"] => Some(("window_control", json!({"action": action, "title": ""}))),
        [] => (object.is_empty() || object.iter().any(|w| matches!(*w, "app" | "programm" | "this"))).then(|| ("window_control", json!({"action": action, "title": ""}))),
        name => named(action, &name.join(" "), apps),
    }
}

/// "Spiel Musik von Coldplay ab", "play some music by Queen".
fn music(words: &[Said]) -> Option<Action> {
    let folded: Vec<&str> = words.iter().map(|w| w.fold.as_str()).collect();
    if !matches!(folded.first(), Some(&("spiel" | "spiele" | "play"))) { return None; }
    let mut end = words.len();
    while end > 1 && matches!(folded[end - 1], "ab" | "bitte" | "please" | "danke") { end -= 1; }
    const VAGUE: &[&str] = &["auf", "on", "in", "bei", "vorhin", "gestern", "ihm", "ihr", "ihnen", "him", "her", "them", "dem", "der", "playlist", "nochmal", "zuletzt", "und", "and", "das", "es", "it",
        "erste", "ersten", "zweite", "neueste", "neuste", "neuesten", "letzte", "letztes", "latest", "newest", "first", "last", "that", "this", "mein", "meine", "my", "weiter", "gegen", "mit", "with", "spiel", "game", "runde"];
    let vague = |at: usize| words[at..end].iter().any(|w| VAGUE.contains(&w.fold.as_str()));
    let title = |words: &[Said]| Some(("play_video", json!({"query": words.iter().map(|w| w.raw).collect::<Vec<_>>().join(" ")})));
    let first = folded[1..end].iter().position(|w| !matches!(*w, "mir" | "me" | "mal" | "bitte" | "uns" | "etwas" | "some" | "ein" | "bisschen") && !is_idle(w)).map_or(end, |n| n + 1);
    if first < end && end - first <= 9 && !vague(first) {
        // "Spiel Lofi Musik"
        if end - first >= 2 && matches!(folded[end - 1], "musik" | "music") { return title(&words[first..end]); }
        // "Spiel Blinding Lights von The Weeknd"
        if let Some(by) = folded[first..end].iter().position(|w| matches!(*w, "von" | "by")).map(|n| n + first)
            && by > first && by + 1 < end && !matches!(folded[by - 1], "musik" | "music" | "lied" | "lieder" | "song" | "songs" | "titel" | "video" | "videos" | "was")
        {
            return Some(("play_video", json!({"query": words[first..end].iter().enumerate().filter(|(n, _)| first + n != by).map(|(_, w)| w.raw).collect::<Vec<_>>().join(" ")})));
        }
    }
    let mut at = 1;
    let mut kind = false;
    while at < end && matches!(folded[at], "etwas" | "was" | "ein" | "einen" | "das" | "den" | "die" | "paar" | "some" | "a" | "the" | "musik" | "music" | "lied"
        | "lieder" | "song" | "songs" | "titel" | "video" | "something" | "neue" | "neues" | "new" | "bisschen" | "mir" | "me" | "mal" | "bitte" | "jetzt" | "uns" | "ah" | "ahm" | "uh" | "um") {
        kind |= matches!(folded[at], "musik" | "music" | "lied" | "lieder" | "song" | "songs" | "titel" | "video" | "was" | "etwas" | "something");
        at += 1;
    }
    if at < end && matches!(folded[at], "von" | "vom" | "by" | "from" | "uber" | "about" | "zu") { at += 1; } else if !matches!(folded[at - 1], "lied" | "song" | "titel" | "video") { return None; }
    let rest = &words[at.min(end)..end];
    // "… auf Spotify", "das Lied von eben"
    let unclear = |w: &Said| matches!(w.fold.as_str(), "auf" | "on" | "in" | "bei" | "vorhin" | "gestern" | "ihm" | "ihr" | "ihnen" | "him" | "her" | "them" | "dem" | "der"
        | "playlist" | "nochmal" | "zuletzt" | "und" | "and");
    if !kind || rest.is_empty() || rest.len() > 6 || rest.iter().any(unclear) { return None; }
    let query = rest.iter().map(|w| w.raw).collect::<Vec<_>>().join(" ");
    (query.chars().count() >= 2).then(|| ("play_video", json!({"query": query})))
}

/// "Spiel das erste Video" after a search on YouTube looks for the same thing.
pub(crate) fn first_video(clause: &str, searched: &str) -> Option<Action> {
    let words = said(clause);
    let folded: Vec<&str> = words.iter().map(|w| w.fold.as_str())
        .filter(|w| !matches!(*w, "das" | "davon" | "ab" | "an" | "the" | "one" | "auf" | "on" | "da")).collect();
    let first = matches!(folded.as_slice(),
        ["spiel" | "spiele" | "starte" | "offne" | "klick" | "klicke" | "nimm" | "play" | "open" | "click" | "start", "erste" | "erstes" | "first"]
        | ["spiel" | "spiele" | "starte" | "offne" | "klick" | "klicke" | "nimm" | "play" | "open" | "click" | "start", "erste" | "erstes" | "first", "video" | "lied" | "ergebnis" | "result" | "song"]
        | ["spiel" | "spiele" | "starte" | "play", "video" | "es" | "it"]);
    let query = searched.split_once("youtube.com/results?search_query=")?.1.split('&').next()?;
    let query = decode(query);
    (first && !query.is_empty()).then(|| ("play_video", json!({"query": query})))
}

pub(crate) fn decode(query: &str) -> String {
    let (bytes, mut out, mut at) = (query.as_bytes(), Vec::new(), 0);
    while at < bytes.len() {
        match (bytes[at], query.get(at + 1..at + 3).and_then(|hex| u8::from_str_radix(hex, 16).ok())) {
            (b'%', Some(byte)) => { out.push(byte); at += 2; }
            (b'+', _) => out.push(b' '),
            (byte, _) => out.push(byte),
        }
        at += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Whether the steps close something, which cannot fail just because it is already closed.
pub(crate) fn closes(args: &Value) -> bool {
    args["action"] == "close" && args["app"].is_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closes_the_tabs_of_a_page() {
        for (text, wanted) in [
            ("schließ alle YouTube-Tabs", "YouTube true"), ("Okay, mach mal alle YouTube Tabs zu", "YouTube true"),
            ("close all the YouTube tabs", "YouTube true"), ("close the Netflix tab", "Netflix false"),
            ("schließ den Tab mit Wikipedia", "Wikipedia false"), ("schließ alle Tabs von Bücher Köln", "Bücher Köln true"),
            ("close the other tabs", "model"), ("schließ alle Tabs außer YouTube", "model"), ("close the last tab", "model"),
        ] {
            assert_eq!(run(text), wanted, "{text}");
        }
    }

    fn run(text: &str) -> String {
        action(text, true, None).map_or("model".into(), |(tool, args)| match tool {
            "window_control" => format!("{} {}", args["action"].as_str().unwrap(), args["title"].as_str().unwrap()).trim().to_string(),
            "hotkey" => args["keys"].as_str().unwrap().to_string(),
            "close_tab" => format!("{} {}", args["target"].as_str().unwrap(), args["all"]),
            "system" => format!("{} {}", args["action"].as_str().unwrap(), args["change"]),
            _ => format!("{tool} {}", args["query"].as_str().unwrap_or("?")),
        })
    }

    #[test]
    fn closing() {
        for (text, wants) in [
            ("close Chrome.", "close chrome"), ("uh, close Chrome", "close chrome"), ("mach bitte mal Chrome zu", "close chrome"),
            ("Kannst du Google Chrome schließen?", "close chrome"), ("schließ den Browser", "close browser"),
            ("good job now close all the tabs", "close browser"), ("schließ alle Tabs", "close browser"),
            ("mach den Tab zu", "ctrl+w"), ("close this tab please", "ctrl+w"), ("okay super danke, jetzt mach das Fenster zu", "close"),
            ("schließ alle Fenster", "close_all"), ("mach alles zu", "close_all"), ("close everything", "close_all"),
            ("schließ den Rechner", "close rechner"), ("mach Paint zu", "close paint"),
            ("schließ alle Fenster außer Chrome", "model"), ("schließ YouTube", "model"), ("schließ das", "model"), ("schließ die Datei", "model"),
            ("mach die Tür zu", "model"), ("schließ den zweiten Tab", "model"),
        ] {
            assert_eq!(run(text), wants, "{text}");
        }
        assert_eq!(action("mach Chrome zu", false, None).unwrap().0, "window_control");
        // "close Chrome tab" may still follow.
        assert!(action("close Chrome", false, None).is_none());
        assert!(action("mach Chrome", false, None).is_none());
    }

    #[test]
    fn sound_and_windows() {
        for (text, wants) in [
            ("mach mal lauter", "volume 12"), ("mach bitte die Musik ein bisschen leiser", "volume -6"), ("dreh den Ton mal auf", "volume 12"),
            ("turn it up a bit", "volume 6"), ("make it louder", "volume 12"), ("viel lauter", "volume 30"), ("turn the volume down", "volume -12"),
            ("mach das Fenster klein", "minimize"), ("minimiere Chrome", "minimize chrome"), ("mach mal das Fenster groß", "maximize"),
            ("schieb Chrome mal nach links", "left chrome"), ("pack Paint nach rechts", "right paint"),
            ("mach das Bild kleiner", "model"), ("mach Paint auf", "model"), ("mach das Licht an", "model"), ("turn it off", "model"),
        ] {
            assert_eq!(run(text), wants, "{text}");
        }
    }

    #[test]
    fn songs() {
        for (text, wants) in [
            ("spiel mir mal Musik von Coldplay ab", "play_video Coldplay"), ("play some music by Queen", "play_video Queen"),
            ("spiel das Lied Bohemian Rhapsody", "play_video Bohemian Rhapsody"), ("spiel was von Max Raabe", "play_video Max Raabe"),
            ("spiel Musik von Coldplay auf Spotify", "model"), ("spiel mal bisschen Lofi Musik", "play_video Lofi Musik"),
            ("spiel Blinding Lights von The Weeknd", "play_video Blinding Lights The Weeknd"), ("spiel ein Video über Quantenphysik", "play_video Quantenphysik"),
            ("spiel das neueste Video von MrBeast", "model"), ("spiel Schach mit mir", "model"), ("spiel das Spiel von eben", "model"), ("spiel Queen", "model"), ("spiel das Lied von vorhin", "model"), ("spiel Musik", "model"),
        ] {
            assert_eq!(run(text), wants, "{text}");
        }
        let results = "https://www.youtube.com/results?search_query=lofi+musik";
        assert_eq!(first_video("spiel das erste Video ab", results), Some(("play_video", json!({"query": "lofi musik"}))));
        assert_eq!(first_video("spiel das zweite Video", results), None);
    }

    #[test]
    fn knows_when_nothing_was_said() {
        assert!(says_nothing("okay super danke") && says_nothing("Good job.") && !says_nothing("öffne"));
    }
}
