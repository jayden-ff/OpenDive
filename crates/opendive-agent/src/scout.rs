//! Finds the harmless first moves in a sentence as people really speak: "geh auf Chrome, such mal nach
//! Infos zum Eiffelturm und äh dann gehe auf Paint und mal ihn".
//!
//! `chain` needs to understand every part. This only picks out programs and sites to open and things to
//! look up, wherever they are, and leaves the rest to the model. No part waits for another one.

use crate::chain::{LINKS, NEGATIONS, SITES, VERBS, search_address, word};
use opendive_cursor::AppCatalog;
use opendive_providers::PlannedStep;
use serde_json::json;

/// Words that carry no meaning of their own.
const FILLERS: &[&str] = &[
    "ah", "ahm", "eh", "ehm", "hm", "mh", "uh", "um", "uhm", "mal", "bitte", "halt", "so", "einfach", "kurz", "jetzt", "doch",
    "schon", "gerne", "gern", "eben", "ja", "ok", "okay", "also", "erstmal", "erst", "noch", "gleich", "direkt", "schnell", "dir",
    "mir", "uns", "dich", "du", "kannst", "konntest", "zuerst", "nun", "please", "just", "now", "can", "could", "you", "me", "hey",
];
/// "Geh dann auf Wikipedia", "öffne danach noch Paint".
pub(crate) const AFTERWARDS: &[&str] = &["dann", "danach", "anschliesend", "anschliessend", "noch", "auch", "then", "also"];
const ARTICLES: &[&str] = &[
    "der", "die", "das", "den", "dem", "des", "ein", "eine", "einen", "einem", "einer", "meinen", "meine", "mein", "meinem", "the", "a", "an", "my",
    "app", "programm", "seite", "website",
];
const GOES: &[&str] = &["geh", "gehe", "geht", "gehst", "wechsel", "wechsle", "navigier", "navigiere", "go", "switch"];
const OPENS: &[&str] = &["offne", "offnet", "offnest", "oeffne", "starte", "startet", "open", "launch"];
const LOOKS: &[&str] = &["such", "suche", "sucht", "suchst", "schau", "guck", "search", "look", "find", "finde", "hol", "hole"];
const GOOGLES: &[&str] = &["google", "googel", "googele", "recherchier", "recherchiere"];
/// What someone wants who looks something up on the web.
const FINDINGS: &[&str] = &[
    "info", "infos", "information", "informationen", "fakten", "daten", "details", "artikel", "etwas", "was", "wissenswertes", "facts",
    "something", "bilder", "bildern", "bild", "fotos", "foto", "pictures", "images", "photos",
];
const PICTURES: &[&str] = &["bilder", "bildern", "bild", "fotos", "foto", "pictures", "images", "photos"];
const ABOUT: &[&str] = &["nach", "zu", "zum", "zur", "uber", "ubers", "von", "vom", "for", "about", "of", "on"];
/// German puts the verb last: "kannst du YouTube öffnen", "dass du nach Rezepten suchst". What it stands for.
const LAST_VERBS: &[(&str, &str)] = &[
    ("offnen", "offne"), ("offnest", "offne"), ("aufmachen", "offne"), ("aufmachst", "offne"), ("aufrufen", "offne"), ("aufrufst", "offne"),
    ("starten", "starte"), ("startest", "starte"), ("gehen", "geh"), ("gehst", "geh"),
    ("suchen", "suche"), ("suchst", "suche"), ("raussuchen", "suche"), ("raussuchst", "suche"), ("heraussuchen", "suche"),
    ("heraussuchst", "suche"), ("nachschauen", "suche"), ("nachschaust", "suche"), ("googeln", "google"), ("googelst", "google"), ("googlen", "google"),
    ("recherchieren", "recherchiere"), ("recherchierst", "recherchiere"),
];
/// Such a verb is only an instruction next to one of these.
const ASKS: &[&str] = &[
    "du", "kannst", "konntest", "wurdest", "sollst", "solltest", "musst", "bitte", "will", "mochte", "hatte", "lass",
];
/// Told, asked about, or not wanted.
const TELLS: &[&str] = &["wollte", "wollten", "wie", "warum", "wieso", "wann", "wo", "wer", "was", "ob", "um", "ohne", "statt", "hast", "hab", "habe", "hat", "war", "gestern", "immer"];
/// Something is made in a program: "schreib mir im Editor eine Liste".
const MAKES: &[&str] = &[
    "schreib", "schreibe", "schreibst", "schreiben", "mal", "male", "malst", "malen", "zeichne", "zeichnest", "zeichnen", "erstell", "erstelle", "erstellst",
    "erstellen", "mach", "mache", "machst", "machen", "write", "draw", "make", "create",
];
const EDITORS: &[&str] = &["paint", "word", "excel", "powerpoint", "editor", "notepad", "outlook", "onenote", "wordpad"];
/// The computer itself is searched, not the web.
const LOCAL: &[&str] = &[
    "datei", "dateien", "ordner", "mail", "mails", "email", "emails", "nachricht", "nachrichten", "tab", "tabs", "fenster", "button", "knopf",
    "hier", "explorer", "einstellungen", "laptop", "pc", "computer", "dokument", "dokumente", "file", "files", "folder", "here", "chat",
];
/// These name a part of the program, not the program.
const PARTS_OF: &[&str] = &["tab", "tabs", "fenster", "datei", "ordner", "kanal", "video", "icon", "symbol", "window", "file", "folder", "channel", "chat", "datei", "button"];
/// What follows depends on something, or is only told.
const DEPENDS: &[&str] = &["wenn", "falls", "sobald", "bevor", "nachdem", "if", "when", "before", "after", "unless", "ob", "whether"];
const SUBJECTS: &[&str] = &["ich", "er", "sie", "es", "wir", "man", "ihr", "i", "he", "she", "we", "they", "it", "zu", "to"];
const DICTATES: &[&str] = &[
    "schreib", "schreibe", "schreibt", "schreibst", "tippe", "tipp", "diktier", "diktiere", "antworte", "sag", "sage", "schick", "schicke", "schickst", "sende",
    "ubersetz", "ubersetze", "write", "type", "dictate", "reply", "tell", "say", "send", "translate",
];
const COMPOSED: &[&str] = &["ein", "eine", "einen", "einem", "einer", "a", "an"];
/// Clearly a new instruction, even without "und" before it.
const NEW_PART: &[&str] = &[
    "offne", "offnet", "oeffne", "geh", "gehe", "geht", "starte", "such", "suche", "sucht", "male", "zeichne", "schreib", "schreibe", "mach", "mache", "macht",
    "erstell", "erstelle", "klick", "klicke", "zeig", "zeige", "spiel", "spiele", "schlies", "schliese", "schliess", "schliesse", "kopier", "kopiere", "google", "googel",
];
/// A search for these needs to know what they stand for.
const POINTS_BACK: &[&str] = &["ihn", "ihm", "ihr", "ihnen", "dem", "das", "dazu", "davon", "daruber", "it", "him", "her", "them", "that", "this", "es", "sie"];

#[derive(Clone)]
struct Word<'a> {
    raw: &'a str,
    fold: String,
    /// Ends with a mark that closes a part.
    stop: bool,
    /// The verb came after it, so nothing more belongs to it.
    ends: bool,
}

#[derive(Debug, Default, PartialEq)]
pub struct Findings {
    pub steps: Vec<PlannedStep>,
    /// Nothing else was asked for.
    pub complete: bool,
}

fn step(tool: &str, args: serde_json::Value) -> PlannedStep {
    PlannedStep { tool: tool.into(), args }
}

fn has(list: &[&str], word: &Word) -> bool {
    list.contains(&word.fold.as_str())
}

/// Everything in `text` that can be opened or looked up right away, in the order it was said.
pub fn scout(text: &str, is_final: bool, apps: Option<&AppCatalog>) -> Findings {
    let words: Vec<Word> = text.split_whitespace()
        .map(|raw| Word { raw, fold: word(raw), stop: raw.ends_with(['.', ',', ';', '!', '?', ':']), ends: false })
        .filter(|w| !w.fold.is_empty()).collect();
    let words = verbs_first(words);
    let mut found = Findings { steps: Vec::new(), complete: is_final };
    let mut at = 0;
    while at < words.len() {
        let w = &words[at];
        if has(FILLERS, w) || has(LINKS, w) {
            at += 1;
            continue;
        }
        if has(DEPENDS, w) {
            found.complete = false;
            return found;
        }
        // The text to write may sound like an instruction. "Schreib einen Steckbrief" is one.
        if has(DICTATES, w) {
            found.complete = false;
            let next = words[at + 1..].iter().find(|w| !has(FILLERS, w));
            if !next.is_some_and(|n| has(COMPOSED, n)) { return found; }
            at += 1;
            continue;
        }
        let told = at > 0 && has(SUBJECTS, &words[at - 1]);
        let part = if told { None } else { opening(&words, at, is_final, apps).or_else(|| lookup(&words, at, is_final, &found.steps))
            .or_else(|| workplace(&words, at, is_final, apps)) };
        match part {
            Some((end, step, all)) => {
                found.complete &= all;
                let refused = words[at..end].iter().chain(words.get(end)).any(|w| has(NEGATIONS, w));
                if refused {
                    found.complete = false;
                } else if !found.steps.contains(&step) {
                    found.steps.push(step);
                }
                at = end;
            }
            None => {
                found.complete = false;
                at += 1;
            }
        }
    }
    found.complete &= !found.steps.is_empty();
    found
}

fn skip(words: &[Word], mut at: usize, lists: &[&[&str]]) -> usize {
    while at < words.len() && lists.iter().any(|l| has(l, &words[at])) { at += 1; }
    // "zum Beispiel"
    if at + 1 < words.len() && words[at].fold == "zum" && words[at + 1].fold == "beispiel" {
        return skip(words, at + 2, lists);
    }
    at
}

/// Puts verbs that come last where an instruction has them: "dass du YouTube aufmachst" becomes "offne YouTube".
fn verbs_first(mut words: Vec<Word>) -> Vec<Word> {
    let mut at = 0;
    while at < words.len() {
        let Some((_, verb)) = LAST_VERBS.iter().find(|v| v.0 == words[at].fold) else { at += 1; continue };
        // "suchst du nach …" already has the verb in front.
        if at == 0 || words[at - 1].stop || has(LINKS, &words[at - 1]) || words.get(at + 1).is_some_and(|w| w.fold == "du") { at += 1; continue; }
        let part = words[..at].iter().rposition(|w| w.stop || has(LINKS, w)).map_or(0, |i| i + 1);
        let from = words[part..at].iter().rposition(|w| has(FILLERS, w) || has(ASKS, w) || matches!(w.fold.as_str(), "ich" | "dass" | "das")).map_or(part, |i| part + i + 1);
        let clause = &words[part..at];
        // "… dass du mir YouTube aufmachst und nach Rezepten suchst" asks once for both.
        let asked = clause.iter().any(|w| has(ASKS, w)) || words[..part].iter().any(|w| has(ASKS, w));
        if from == at || !asked || clause.iter().any(|w| has(TELLS, w) || has(NEGATIONS, w) || has(DEPENDS, w)) { at += 1; continue; }
        words[at - 1].ends = true;
        let stop = words[at].stop;
        words[at - 1].stop |= stop;
        let mut moved = words.remove(at);
        moved.fold = verb.to_string();
        moved.stop = false;
        words.insert(from, moved);
        at += 1;
    }
    words
}

/// "male in Paint einen Turm", "schreib mir eine Liste im Editor".
fn workplace(words: &[Word], at: usize, is_final: bool, apps: Option<&AppCatalog>) -> Option<(usize, PlannedStep, bool)> {
    if !matches!(words[at].fold.as_str(), "in" | "im" | "mit") { return None; }
    let name = words.get(at + 1).filter(|w| has(EDITORS, w))?;
    if words.get(at + 2).is_none() && !is_final && !name.stop && !name.ends { return None; }
    let part = words[..at].iter().rposition(|w| has(LINKS, w)).map_or(0, |i| i + 1);
    if !words[part..at].iter().chain(words.get(at + 2)).any(|w| has(MAKES, w)) { return None; }
    let (tool, args) = place(name.raw.trim_matches(|c: char| !c.is_alphanumeric()), apps)?;
    Some((at + 2, step(tool, args), false))
}

/// "geh mal auf Wikipedia", "öffne äh Paint", "mach den Rechner auf".
fn opening(words: &[Word], at: usize, is_final: bool, apps: Option<&AppCatalog>) -> Option<(usize, PlannedStep, bool)> {
    let goes = has(GOES, &words[at]);
    let turns_on = matches!(words[at].fold.as_str(), "mach" | "mache" | "ruf" | "rufe");
    if !goes && !turns_on && !has(OPENS, &words[at]) { return None; }
    let mut name = skip(words, at + 1, &[FILLERS, AFTERWARDS]);
    if goes {
        if !matches!(words.get(name)?.fold.as_str(), "auf" | "zu" | "zum" | "zur" | "in" | "ins" | "to" | "on" | "onto") { return None; }
        name += 1;
    }
    name = skip(words, name, &[FILLERS, ARTICLES]);
    for length in (1..=3).rev() {
        let end = name + length;
        // A mark inside belongs to another part.
        if end > words.len() || words[name..end - 1].iter().any(|w| w.stop) { continue; }
        let said = words[name..end].iter().map(|w| w.raw.trim_matches(|c: char| !c.is_alphanumeric())).collect::<Vec<_>>().join(" ");
        let Some((tool, args)) = place(&said, apps) else { continue };
        if goes && tool == "open_path" { return None; }
        let next = words.get(end);
        if next.is_some_and(|n| has(PARTS_OF, n)) { return None; }
        if turns_on {
            return next.filter(|n| n.fold == "auf").map(|_| (end + 1, step(tool, args), true));
        }
        // "Google" may still become "Google Maps".
        if next.is_none() && !is_final && !words[end - 1].stop && !words[end - 1].ends { return None; }
        return Some((end, step(tool, args), true));
    }
    None
}

/// A page that can be searched, and how many words its name has.
fn site_at(words: &[Word]) -> Option<(&'static str, usize)> {
    [2, 1].into_iter().find_map(|count| {
        let name = words.get(..count)?.iter().map(|w| w.fold.as_str()).collect::<Vec<_>>().join(" ");
        SITES.iter().find(|s| s.0 == name).map(|s| (s.0, count))
    })
}

fn place(name: &str, apps: Option<&AppCatalog>) -> Option<(&'static str, serde_json::Value)> {
    let request = opendive_core::german::open_request(&format!("öffne {name}"))?;
    crate::local::launch_with_catalog_state(&request, true, apps).filter(|(tool, _)| matches!(*tool, "open_app" | "open_url" | "open_path"))
}

/// "such mal nach Infos zum Eiffelturm", "google wie alt Berlin ist", "finde heraus, wie hoch er ist".
fn lookup(words: &[Word], at: usize, is_final: bool, before: &[PlannedStep]) -> Option<(usize, PlannedStep, bool)> {
    let googles = has(GOOGLES, &words[at]);
    let informs = matches!(words[at].fold.as_str(), "informier" | "informiere");
    if !googles && !informs && !has(LOOKS, &words[at]) { return None; }
    let mut i = skip(words, at + 1, &[FILLERS, AFTERWARDS]);
    let mut site = None;
    // Whether the web is meant for sure. "Such nach Schuhen" may be about the page in front.
    let mut web = googles || informs;
    let mut answers = false;
    let mut pictures = false;
    let mut about = false;
    while let Some(w) = words.get(i) {
        let next = words.get(i + 1).map_or("", |w| w.fold.as_str());
        if about && !has(FINDINGS, w) { break; }
        if matches!(w.fold.as_str(), "heraus" | "raus" | "out") {
            answers = words[at].fold.starts_with("find");
            web = true;
        } else if has(FINDINGS, w) {
            web = true;
            pictures |= has(PICTURES, w);
            about = false;
        } else if matches!((w.fold.as_str(), next), ("ein", "paar") | ("im", "internet" | "netz" | "web") | ("the", "web") | ("ein", "bisschen")) {
            web |= w.fold != "ein";
            i += 1;
        } else if matches!(w.fold.as_str(), "auf" | "bei" | "in" | "on") && let Some((name, count)) = site_at(&words[i + 1..]) {
            site = Some(name);
            web = true;
            i += count;
        } else if matches!(w.fold.as_str(), "online" | "some" | "up") {
            web = true;
        } else if matches!(w.fold.as_str(), "da" | "dort" | "there") && !before.is_empty() {
            // On the page that was opened just before.
        } else if has(ABOUT, w) {
            about = true;
        } else if !has(FILLERS, w) {
            break;
        }
        i += 1;
    }
    if !about && !googles && !answers && !(informs || words[at].fold == "look" && web) { return None; }
    if !about && !googles && !answers { return None; }
    let i = skip(words, i, &[FILLERS, if answers { &[] } else { ARTICLES }]);
    if words.get(i).is_some_and(|w| has(LINKS, w) || has(NEW_PART, w)) { return None; }
    // Where the subject ends.
    let mut end = i;
    let mut closed = false;
    while end < words.len() {
        let w = &words[end];
        let next = words.get(end + 1);
        if end > i && has(NEW_PART, w) { closed = true; break; }
        if has(LINKS, w) && end > i {
            let after = skip(words, end + 1, &[LINKS, FILLERS]);
            let begins = words.get(after).is_some_and(|w| has(VERBS, w) || has(NEW_PART, w));
            if begins || (after > end + 1 && after < words.len() && words[end + 1..after].iter().any(|w| has(LINKS, w))) { closed = true; break; }
            // "Eiffelturm und …": the next word decides.
            if after >= words.len() { break; }
        }
        end += 1;
        if w.ends { closed = true; break; }
        if w.stop && !answers && let Some(next) = next && !has(LINKS, next) && !w.raw.ends_with(',') { closed = true; break; }
        if w.raw.ends_with(',') && next.is_some_and(|n| has(VERBS, n) || has(NEW_PART, n)) { closed = true; break; }
    }
    if !closed && !is_final || end == i { return None; }
    let mut subject = &words[i..end];
    // "… auf Wikipedia"
    for count in [2, 1] {
        let Some(at) = subject.len().checked_sub(count + 1).filter(|&at| at > 0 && matches!(subject[at].fold.as_str(), "auf" | "bei" | "on")) else { continue };
        if let Some((name, _)) = site_at(&subject[at + 1..]).filter(|s| s.1 == count) {
            (site, web) = (Some(name), true);
            subject = &subject[..at];
            break;
        }
    }
    while let [rest @ .., last] = subject && has(FILLERS, last) { subject = rest; }
    let spoken: Vec<&str> = subject.iter().filter(|w| answers || !matches!(w.fold.as_str(), "ah" | "ahm" | "uh" | "um" | "mal" | "halt" | "heraus" | "raus"))
        .map(|w| w.raw.trim_matches(|c: char| !c.is_alphanumeric())).collect();
    if spoken.is_empty() || spoken.len() > 12 || subject.iter().any(|w| has(LOCAL, w)) || subject.len() == 1 && has(POINTS_BACK, &subject[0]) {
        return None;
    }
    // What this sentence opened last says where to look.
    let opened = before.iter().rev().find_map(|s| {
        let url = s.args["url"].as_str().unwrap_or("");
        let browser = s.args["app"].as_str().is_some_and(|a| ["chrome", "edge", "firefox", "browser", "opera", "brave"].iter().any(|b| a.to_lowercase().contains(b)));
        SITES.iter().rev().find(|s| url.contains(s.1)).map(|s| s.0).or(browser.then_some("google"))
    });
    if !web && opened.is_none() { return None; }
    let site = site.or(opened.filter(|_| !googles && !pictures)).unwrap_or("google");
    let german = !matches!(words[at].fold.as_str(), "search" | "look" | "find");
    let mut url = search_address(site, &spoken.join(" "), german)?;
    if pictures && site == "google" { url.push_str("&udm=2"); }
    Some((end, step("open_url", json!({"url": url})), !answers))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Speaks `text` word by word. Each find with the number of words heard by then, and whether that is all.
    fn speak(text: &str) -> (Vec<(usize, String)>, bool) {
        let all: Vec<&str> = text.split_whitespace().collect();
        let (mut done, mut log) = (Vec::new(), Vec::new());
        for n in 1..=all.len() + 1 {
            let found = scout(&all[..n.min(all.len())].join(" "), n > all.len(), None);
            for step in found.steps {
                if !done.contains(&step) {
                    log.push((n, step.args["url"].as_str().or(step.args["app"].as_str()).unwrap_or("?").to_string()));
                    done.push(step);
                }
            }
            if n > all.len() { return (log, found.complete); }
        }
        unreachable!()
    }

    fn finds(text: &str) -> Vec<String> {
        speak(text).0.into_iter().map(|(_, what)| what).collect()
    }

    const TOWER_AS_SAID: &str = "https://www.google.com/search?q=Eiffelturm";
    const TOWER: &str = "https://www.google.com/search?q=eiffelturm";

    #[test]
    fn the_sentence_this_was_made_for() {
        let (log, complete) = speak("geh auf chrome suche nach infos zum eiffelturm und öffne paint, male ihn und mache einen steckbrief von ihm");
        assert_eq!(log, [(4, "chrome".into()), (10, TOWER.into()), (11, "paint".into())]);
        assert!(!complete);
    }

    #[test]
    fn as_the_recognizer_really_heard_it() {
        // Every partial from the log of a real run, in order.
        let mut done: Vec<PlannedStep> = Vec::new();
        for heard in ["Geht so bad.", "Ich gehe zum Beispiel auf...", "Gehe zum Beispiel auf Wiki.", "Geht zum Beispiel auf Wikipedia.",
            "Geh zum Beispiel auf Wikipedia, such dir", "Geh zum Beispiel auf Wikipedia, such dir mal ein paar.",
            "Geh zum Beispiel auf Wikipedia, such dir mal ein paar. Infos raus.",
            "Geh zum Beispiel auf Wikipedia, such dir mal ein paar. Infos raus und äh dann",
            "Geh zum Beispiel auf Wikipedia, such dir mal ein paar. Infos raus und äh dann gehe auf Paint.",
            "Geh zum Beispiel auf Wikipedia, such dir mal ein paar. Infos raus und äh dann gehe auf Paint. Und mal mir äh so einen Steckbrief über den Eiffelturm."] {
            for step in scout(heard, false, None).steps {
                if !done.contains(&step) { done.push(step); }
            }
        }
        assert_eq!(done, [step("open_url", json!({"url": "https://www.wikipedia.org/"})), step("open_app", json!({"app": "paint"}))]);
    }

    #[test]
    fn loose_speech() {
        for (text, wants) in [
            ("Suche nach Infos über den Eiffelturm.", vec!["https://www.google.com/search?q=Eiffelturm"]),
            ("äh kannst du mal auf YouTube gehen", vec!["https://www.youtube.com/"]),
            ("ja also ich hätte gern dass du mir erst mal YouTube aufmachst und danach suchst du bitte nach Rezepten für Lasagne und dann schreibst du mir eine Einkaufsliste im Editor",
                vec!["https://www.youtube.com/", "https://www.youtube.com/results?search_query=Rezepten+f%C3%BCr+Lasagne", "notepad"]),
            ("ich möchte dass du Chrome öffnest und nach Flügen nach Rom suchst und dann ein Bild in Paint machst", vec!["chrome", "https://www.google.com/search?q=Fl%C3%BCgen+nach+Rom", "paint"]),
            ("kannst du mir bitte Infos zum Eiffelturm raussuchen und ein Bild davon in Paint malen", vec!["https://www.google.com/search?q=Eiffelturm", "paint"]),
            ("mal mir in Paint ein Haus", vec!["paint"]),
            ("okay geh mal kurz auf YouTube und such da nach Katzen", vec!["https://www.youtube.com/", "https://www.youtube.com/results?search_query=Katzen"]),
            ("geh auf YouTube such nach Katzen und dann mach mir ne Liste", vec!["https://www.youtube.com/", "https://www.youtube.com/results?search_query=Katzen"]),
            ("mach mal den Rechner auf und öffne Spotify", vec!["calculator", "spotify"]),
            ("such mir mal im Internet nach Schuhen in Größe 42 und öffne Paint", vec!["https://www.google.com/search?q=Schuhen+in+Gr%C3%B6%C3%9Fe+42", "paint"]),
            ("google wie alt Berlin ist und öffne den Editor", vec!["https://www.google.com/search?q=wie+alt+Berlin+ist", "notepad"]),
            ("such nach Infos zum Eiffelturm ja und öffne Paint", vec![TOWER_AS_SAID, "paint"]),
            ("such Bilder vom Eiffelturm und öffne Paint", vec!["https://www.google.com/search?q=Eiffelturm&udm=2", "paint"]),
            ("such auf Wikipedia nach Berlin und dann öffne YouTube", vec!["https://de.wikipedia.org/w/index.php?search=Berlin", "https://www.youtube.com/"]),
            ("finde heraus wie hoch der Eiffelturm ist und öffne Paint", vec!["https://www.google.com/search?q=wie+hoch+der+Eiffelturm+ist", "paint"]),
            ("ich brauch ne Einkaufsliste und dann öffne YouTube", vec!["https://www.youtube.com/"]),
            ("go on GeoGebra and draw me a heart", vec!["https://www.geogebra.org/calculator"]),
            ("open YouTube and then go to Wikipedia and draw a cat", vec!["https://www.youtube.com/", "https://www.wikipedia.org/"]),
        ] {
            assert_eq!(finds(text), wants, "{text}");
        }
    }

    #[test]
    fn what_is_not_an_instruction_opens_nothing() {
        for text in [
            "Öffne nicht YouTube sondern warte",
            "Ich gehe auf YouTube immer nach dem Essen",
            "Schreib Anna geh auf YouTube und such nach Katzen",
            "Wenn du fertig bist öffne Paint",
            "Geh auf den Claude Tab und schreib da was rein",
            "Such nach der Datei Rechnung und kopier sie",
            "Such nach Schuhen und klick auf das erste",
            "Geh zurück auf YouTube und mach weiter",
            "Such nach Infos zu ihm und mach eine Liste",
            "Gestern wollte ich YouTube öffnen",
            "Wie kann ich YouTube öffnen",
            "Um YouTube zu öffnen brauche ich Internet",
            "Ich muss noch nach Rom gehen",
            "kannst du bitte nicht YouTube öffnen",
        ] {
            assert!(finds(text).is_empty(), "{text}: {:?}", finds(text));
        }
    }

    #[test]
    fn knows_when_nothing_is_left_for_the_model() {
        for text in ["geh auf Chrome und such nach Infos zum Eiffelturm", "Okay, suche mal nach Infos über den Eiffelturm.", "geh mal auf YouTube"] {
            assert!(speak(text).1, "{text}");
        }
        for text in ["geh auf YouTube und mach das Licht an", "finde heraus wie hoch der Eiffelturm ist", "such nach Infos zum Eiffelturm und fass sie zusammen"] {
            assert!(!speak(text).1, "{text}");
        }
    }
}
