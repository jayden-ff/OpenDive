//! Runs the parts of a sentence that need no model, one after the other, while it is still being
//! spoken: "Öffne YouTube | und such nach Katzenvideos | und dann öffne den Rechner".
//!
//! A part runs as soon as the next one has begun. What cannot be taken back or read in two ways
//! (keys that edit or save) waits for the end of the sentence. Anything this file does not
//! understand completely goes to the model, together with what has been done so far.

use opendive_core::german::fold;
use opendive_cursor::AppCatalog;
use serde_json::{Value, json};

#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    /// The words this step came from, folded. Compared when the recognizer changes its mind.
    pub clause: String,
    pub tool: &'static str,
    pub args: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Next {
    Run(Step),
    /// The current part is not finished yet.
    Wait,
    /// The rest needs the model.
    Planner,
    Finished,
}

#[derive(Debug, Clone, PartialEq)]
struct Clause<'a> {
    text: &'a str,
    /// Another part follows, so no more words will be added to this one.
    closed: bool,
}

pub(crate) const LINKS: &[&str] = &[
    "und", "dann", "danach", "anschliesend", "anschliessend", "and", "then", "afterwards",
];

/// Words that start a new instruction after a link.
pub(crate) const VERBS: &[&str] = &[
    "offne", "starte", "such", "suche", "google", "googel", "googele", "schreib", "schreibe", "tippe", "tipp", "scroll",
    "scrolle", "geh", "gehe", "mach", "mache", "klick", "klicke", "druck", "drucke", "schlies", "schliese", "schliess",
    "schliesse", "ruf", "rufe", "spiel", "spiele", "rechne", "berechne", "lies", "zeig", "zeige", "schick", "schicke", "sende",
    "speicher", "speichere", "losch", "losche", "kopier", "kopiere", "fug", "fuge", "stell", "stelle", "wechsel", "wechsle",
    "minimiere", "maximiere", "lade", "erstell", "erstelle", "zeichne", "mal", "male", "fass", "fasse", "sag", "sage",
    "sperr", "sperre", "ubersetz", "ubersetze", "navigier", "navigiere", "schieb", "schiebe", "erinner", "erinnere", "pausier", "pausiere",
    "setz", "setze", "schalt", "schalte", "diktier", "diktiere", "set", "mute", "lock", "turn", "take", "translate", "remind", "navigate",
    "markier", "markiere", "nimm", "wahl", "wahle", "gib", "trag", "trage", "antworte",
    "open", "start", "launch", "search", "type", "write", "click", "press", "close", "go", "play", "calculate", "read",
    "show", "send", "save", "delete", "copy", "paste", "switch", "minimize", "maximize", "make", "create", "draw", "tell",
    "select", "pick", "reply", "find", "download", "put",
    "finde", "recherchier", "recherchiere", "vergleich", "vergleiche", "erklar", "erklare", "beschreib", "beschreibe", "analysier", "analysiere",
    "programmier", "programmiere", "bestell", "bestelle", "beantworte", "bearbeite", "korrigier", "korrigiere", "sortier", "sortiere", "formatier",
    "formatiere", "skizzier", "skizziere", "entwirf", "gestalte", "verfass", "verfasse", "ersetz", "ersetze", "entfern", "entferne",
    "bau", "baue", "full", "fulle", "bastel", "bastle", "fill", "build",
    "spul", "spule", "spring", "springe", "uberspring", "uberspringe", "minimier", "maximier", "verschieb", "verschiebe", "dreh", "drehe", "bring", "bringe", "leg", "lege",
    "aktivier", "aktiviere", "deaktivier", "deaktiviere", "beende", "skip", "rewind", "pause", "resume",
    "explain", "describe", "compare", "summarize", "analyze", "paint", "sketch", "add", "remove", "replace",
];

pub(crate) const NEGATIONS: &[&str] = &["nicht", "kein", "keine", "keinen", "nie", "not", "don't", "dont", "never", "no", "nein"];

pub(crate) fn word(raw: &str) -> String {
    fold(raw.trim_matches(|c: char| !c.is_alphanumeric()))
}

/// The words alone. The recognizer adds and removes full stops while it listens.
fn plain(clause: &str) -> String {
    let mut words: Vec<String> = clause.split_whitespace().map(word).filter(|w| !w.is_empty()).collect();
    // "Mach Chrome zu" has already run when "bitte" follows.
    while words.len() > 1 && words.last().is_some_and(|w| crate::loose::is_idle(w)) { words.pop(); }
    words.join(" ")
}

/// Byte ranges of the words in `text`.
fn words(text: &str) -> Vec<(usize, usize)> {
    text.split_whitespace()
        .map(|w| {
            let start = w.as_ptr() as usize - text.as_ptr() as usize;
            (start, start + w.len())
        })
        .collect()
}

pub(crate) fn dictates(clause: &str) -> bool {
    clause.split_whitespace().map(word).find(|w| w != "bitte")
        .is_some_and(|w| matches!(w.as_str(), "schreib" | "schreibe" | "tippe" | "tipp" | "type" | "write"))
}

fn searches(clause: &str) -> bool {
    clause.split_whitespace().map(word).find(|w| w != "bitte")
        .is_some_and(|w| matches!(w.as_str(), "such" | "suche" | "search" | "google" | "googel" | "googele"))
}

/// Goes on with the text that is being written: "schreib Oma und sag ihr, dass …".
const RETELLS: &[&str] = &["sag", "sage", "tell", "erklar", "erklare", "explain", "beschreib", "beschreibe", "describe"];

/// Leads somewhere or looks something up. That is planned for all parts at once while the user speaks, so nobody
/// has to wait for the end of a part.
const LOOKS: &[&str] = &[
    "offne", "starte", "such", "suche", "google", "googel", "googele", "geh", "gehe", "zeig", "zeige", "lies", "sag", "sage", "finde",
    "recherchier", "recherchiere", "vergleich", "vergleiche", "erklar", "erklare", "beschreib", "beschreibe", "navigier", "navigiere", "wechsel", "wechsle",
    "open", "start", "launch", "search", "go", "show", "find", "read", "tell", "switch", "navigate", "explain", "describe", "compare", "take", "nimm",
];

/// Work that is said at the end: "kannst du ihn malen", "dass du ihn malst".
const MAKES_LAST: &[&str] = &[
    "malen", "malst", "zeichnen", "zeichnest", "schreiben", "schreibst", "machen", "machst", "erstellen", "erstellst", "berechnen", "rechnen", "ausrechnen",
    "ausfullen", "eintragen", "speichern", "speicherst", "abspeichern", "bauen", "programmieren", "losen", "hinzufugen", "einfugen", "eintippen", "tippen",
    "klicken", "anklicken", "loschen", "kopieren", "bearbeiten", "formatieren", "sortieren", "zusammenfassen", "ubersetzen",
];

/// The verb an instruction begins with, also in "und dann malst du ihn".
fn leading_verb(first: &str, next: Option<&str>) -> Option<String> {
    let stem = first.strip_suffix("st").filter(|_| next == Some("du")).unwrap_or(first);
    VERBS.contains(&stem).then(|| stem.to_string())
}

/// Goes on to something else, whatever comes next: "außerdem", "ach und", "und jetzt".
const MOVES_ON: &[&str] = &["dann", "danach", "anschliesend", "anschliessend", "auserdem", "ausserdem", "zudem", "jetzt", "then", "afterwards", "also", "plus", "now"];
const FILLS: &[&str] = &["ach", "okay", "ok", "ja", "oh", "jetzt", "noch", "auserdem", "ausserdem", "zudem", "also", "now", "plus", "after", "that", "this"];

/// A request that begins with asking instead of a verb: "könntest du", "and then I need".
fn asks(first: &str, next: &str, moves_on: bool) -> bool {
    match next {
        "du" => matches!(first, "kannst" | "konntest" | "wurdest" | "sollst" | "magst" | "musst"),
        "you" => matches!(first, "can" | "could" | "would" | "will"),
        // "Und ich möchte, dass es groß ist" may still be about the same thing.
        "ich" => moves_on && matches!(first, "hatte" | "mochte" | "brauche" | "brauch" | "brauchte" | "will" | "wunsche" | "hab" | "habe"),
        "want" | "need" => moves_on && first == "i",
        _ => moves_on && matches!(first, "i'd" | "id" | "i’d") && next == "like",
    }
}

/// The parts the user has finished, and the words of the one they are at. `None` unless a finished part
/// needs the model for more than opening something.
pub fn finished_part<'a>(text: &'a str, apps: Option<&AppCatalog>) -> Option<(&'a str, &'a str)> {
    let at = words(text);
    let folded: Vec<String> = at.iter().map(|&(a, b)| word(&text[a..b])).collect();
    let mut cut = None;
    let mut part = 0;
    let mut i = 1;
    while i < at.len() {
        let marked = text[..at[i - 1].1].ends_with([',', ';', '.', '!', '?', ':']);
        let mut next = i;
        let mut linked = false;
        let mut moves_on = false;
        while folded.get(next).is_some_and(|w| {
            let w = w.as_str();
            LINKS.contains(&w) || MOVES_ON.contains(&w) || FILLS.contains(&w) || (linked || marked) && crate::loose::is_idle(w)
        }) {
            // "Okay" and "noch" alone join nothing.
            let w = folded[next].as_str();
            linked |= LINKS.contains(&w) || matches!(w, "auserdem" | "ausserdem" | "zudem" | "plus");
            moves_on |= MOVES_ON.contains(&w);
            next += 1;
        }
        // One word alone is often a wrong first guess.
        if !(linked || marked) || next + 1 >= at.len() { i += 1; continue; }
        let verb = leading_verb(&folded[next], folded.get(next + 1).map(String::as_str));
        let said = &text[at[part].0..at[i - 1].1];
        let begins = match verb {
            Some(verb) => !(RETELLS.contains(&verb.as_str()) && writes(said)),
            // What is written may go on like this: "Schreib Oma, dass ich komme und dann will ich schlafen".
            None if asks(&folded[next], &folded[next + 1], moves_on || folded[next + 1] == "also")
                || folded[next + 1] == "also" && folded.get(next + 2).is_some_and(|w| asks(&folded[next], w, true)) => !folded[part..i].iter().any(|w| matches!(w.as_str(), "dass" | "ob" | "that" | "if")),
            None => linked && i - part >= 2 && MAKES_LAST.contains(&folded[i - 1].as_str()),
        };
        if begins {
            cut = Some((at[i - 1].1, at[next].0));
            part = next;
        }
        i = next.max(i) + 1;
    }
    let (end, begin) = cut?;
    let done = text[..end].trim();
    needs_model(done, apps, false).then(|| (done, text[begin..].trim()))
}

/// Whether the words ask for work that only the model can do. Without a known verb, `unknown` decides.
fn needs_model(done: &str, apps: Option<&AppCatalog>, unknown: bool) -> bool {
    let mut previous: Option<Step> = None;
    let mut asks_model = false;
    for c in split(done, true) {
        match compile(c.text, true, true, previous.as_ref(), apps) {
            Some(step) => previous = Some(step),
            None if crate::scout::scout(c.text, true, apps).complete => {}
            None => {
                let said: Vec<String> = c.text.split_whitespace().map(word).collect();
                let mut verbs = said.iter().enumerate().filter_map(|(n, w)| {
                    if MAKES_LAST.contains(&w.as_str()) { return Some(w.clone()); }
                    // "Dass du mir mal YouTube aufmachst" has nothing to do with painting.
                    if w == "mal" && !said[..n].iter().all(|w| crate::loose::is_idle(w)) { return None; }
                    leading_verb(w, said.get(n + 1).map(String::as_str))
                }).peekable();
                asks_model |= if verbs.peek().is_none() { unknown } else { verbs.any(|v| !LOOKS.contains(&v.as_str())) };
            }
        }
    }
    asks_model
}

/// Whether something may follow the first instruction, in any wording. Only then is it worth asking the model.
pub fn may_hold_parts(text: &str) -> bool {
    let words: Vec<&str> = text.split_whitespace().collect();
    (2..words.len().saturating_sub(1)).any(|i| {
        let w = word(words[i]);
        LINKS.contains(&w.as_str()) || MOVES_ON.contains(&w.as_str()) || matches!(w.as_str(), "ach" | "okay" | "ok" | "auch" | "noch")
            || words[i - 1].ends_with(['.', '!', '?', ',', ';'])
    })
}

/// The same split as `finished_part`, at the place the model has named by repeating the finished words.
pub fn named_part<'a>(text: &'a str, finished: &str, apps: Option<&AppCatalog>) -> Option<(&'a str, &'a str)> {
    let at = words(text);
    let folded: Vec<String> = at.iter().map(|&(a, b)| word(&text[a..b])).collect();
    let mut named: Vec<String> = finished.split_whitespace().map(word).filter(|w| !w.is_empty()).collect();
    while named.last().is_some_and(|w| LINKS.contains(&w.as_str())) { named.pop(); }
    if named.len() < 2 || !folded.starts_with(&named) { return None; }
    let mut next = named.len();
    while folded.get(next).is_some_and(|w| LINKS.contains(&w.as_str())) { next += 1; }
    let done = text[..at[named.len() - 1].1].trim();
    // One more word than the link shows that it goes on.
    (at.len() > next + 1 && needs_model(done, apps, true)).then(|| (done, text[at[next].0..].trim()))
}

fn writes(clause: &str) -> bool {
    clause.split_whitespace().map(word).any(|w| matches!(w.as_str(),
        "schreib" | "schreibe" | "tippe" | "tipp" | "type" | "write" | "antworte" | "reply" | "schick" | "schicke" | "sende" | "send" | "verfass" | "verfasse" | "ruf" | "rufe"))
}

/// How many instructions the sentence holds so far.
pub fn parts(text: &str) -> usize {
    split(text, true).len()
}

fn split(text: &str, is_final: bool) -> Vec<Clause<'_>> {
    let words = words(text);
    let mut out: Vec<Clause> = Vec::new();
    let mut start = 0;
    let mut i = 0;
    // "öffne YouTube, Spotify und den Rechner": the verb counts for the whole list.
    let mut list = false;
    while i < words.len() {
        let first_link = i;
        while i < words.len() && LINKS.contains(&word(&text[words[i].0..words[i].1]).as_str()) {
            i += 1;
        }
        let linked = i > first_link;
        let after_mark = first_link > 0 && text[..words[first_link - 1].1].ends_with([',', ';', '.', '!', '?', ':']);
        if !linked && !after_mark {
            i += 1;
            continue;
        }
        // "And, uh, close Chrome": nothing may be left of the part when a link is followed by another mark.
        let head = text.get(start..if first_link == 0 { 0 } else { words[first_link - 1].1 }).unwrap_or("")
            .trim_end_matches([',', ';', '.', '!', '?', ' ']);
        if head.is_empty() {
            start = words.get(i).map_or(text.len(), |w| w.0);
            i += usize::from(!linked);
            continue;
        }
        // "Mach dann mal …" is one instruction.
        if VERBS.contains(&word(head).as_str()) && !head.contains(' ') && !head.is_empty() && !after_mark {
            i += usize::from(!linked);
            continue;
        }
        let payload = dictates(head) || searches(head);
        let listing = !payload && (opens(head) || list);
        // "… und äh jetzt mach …"
        let spoken = (i..words.len().min(i + 5)).find(|&n| !crate::loose::is_idle(&word(&text[words[n].0..words[n].1])));
        if let Some(n) = spoken.filter(|&n| VERBS.contains(&word(&text[words[n].0..words[n].1]).as_str())) { i = n; }
        match words.get(i) {
            Some(&(next, end)) => {
                let first = word(&text[next..end]);
                let begins = VERBS.contains(&first.as_str())
                    || (listing && !matches!(first.as_str(), "bitte" | "danke" | "please" | "mal"))
                    || (linked && (ends_with_opening(&text[next..]) || verb_last(head) && text[next..].split_whitespace().take(5).any(|w| is_verb_last(&word(w)))));
                if begins {
                    // "Okay super, danke" asks for nothing.
                    if !crate::loose::says_nothing(head) { out.push(Clause { text: head, closed: true }); }
                    start = next;
                    list = listing;
                }
                i += usize::from(!linked || begins);
            }
            // "Öffne YouTube und …": nothing can be added to YouTube any more. A search may go on after
            // "und", but not after "und dann". Dictation can always go on.
            None if !is_final && (!payload || (searches(head) && words[first_link..i].iter()
                .any(|w| !matches!(word(&text[w.0..w.1]).as_str(), "und" | "and")))) => {
                out.push(Clause { text: head, closed: true });
                start = text.len();
            }
            None => {}
        }
    }
    let tail = text[start..].trim();
    let rest = tail.trim_end_matches([',', ';', ' ']);
    if !rest.is_empty() && (out.is_empty() || !is_final || !crate::loose::says_nothing(rest)) {
        // "Öffne YouTube," goes on with something else.
        let closed = is_final || (rest.len() < tail.len() && (list || opens(rest)));
        out.push(Clause { text: rest, closed });
    }
    out
}

fn opens(clause: &str) -> bool {
    clause.split_whitespace().map(word).find(|w| w != "bitte" && w != "please")
        .is_some_and(|w| matches!(w.as_str(), "offne" | "starte" | "open" | "launch" | "start"))
}

fn strip_words<'a>(text: &'a str, prefixes: &[&str]) -> Option<&'a str> {
    prefixes.iter().find_map(|p| {
        let count = p.split_whitespace().count();
        let found = words(text);
        let matches = found.len() > count
            && p.split_whitespace().zip(&found).all(|(want, &(a, b))| word(&text[a..b]) == want);
        matches.then(|| &text[found[count].0..])
    })
}

fn strip_end<'a>(text: &'a str, suffixes: &[&str]) -> Option<&'a str> {
    suffixes.iter().find_map(|s| {
        let want: Vec<&str> = s.split_whitespace().collect();
        let found = words(text);
        let at = found.len().checked_sub(want.len()).filter(|&n| n > 0)?;
        want.iter().zip(&found[at..]).all(|(w, &(a, b))| word(&text[a..b]) == *w)
            .then(|| text[..found[at - 1].1].trim_end_matches(','))
    })
}

pub(crate) use opendive_core::names::SEARCH as SITES;

pub(crate) fn search_address(site: &str, query: &str, german: bool) -> Option<String> {
    let mut base = SITES.iter().find(|s| s.0 == site)?.2.to_string();
    if !german {
        base = base.replace("//de.", "//en.").replace("/de/de/", "/us/en/");
        for name in ["amazon", "ebay", "airbnb", "tripadvisor"] { base = base.replace(&format!("{name}.de/"), &format!("{name}.com/")); }
    }
    Some(opendive_core::names::search_address(&base, &crate::local::encode_query_param(query)))
}

fn search(clause: &str, previous: Option<&Step>) -> Option<Value> {
    let (rest, german) = strip_words(clause, &["such mal", "such bitte", "suche bitte", "such", "suche"]).map(|r| (r, true))
        .or_else(|| strip_words(clause, &["google nach", "googel nach", "googele nach", "googel", "googele"]).map(|r| (r, true)))
        .or_else(|| strip_words(clause, &["search"]).map(|r| (r, false)))
        .or_else(|| strip_words(clause, &["google"]).map(|r| (r, false)))?;
    let googles = word(clause.split_whitespace().next()?).starts_with("goog");
    let mut site = googles.then_some("google");
    let mut query = rest;
    for &(name, ..) in SITES {
        let (front, back) = (
            [format!("auf {name} nach"), format!("bei {name} nach"), format!("in {name} nach"), format!("{name} for"), format!("on {name} for")],
            [format!("auf {name}"), format!("bei {name}"), format!("on {name}")],
        );
        if let Some(q) = strip_words(rest, &front.each_ref().map(String::as_str))
            .or_else(|| strip_end(rest, &back.each_ref().map(String::as_str)))
        {
            site = Some(name);
            query = q;
            // "google maps" also ends like "google".
            if name != "google" { break; }
        }
    }
    if site.is_none() {
        if let Some(q) = strip_words(rest, &["im internet nach", "im netz nach", "im web nach", "online nach", "the web for", "online for"])
            .or_else(|| strip_end(rest, &["im internet", "im netz", "im web", "online"]))
        {
            site = Some("google");
            query = q;
        }
    }
    let query = strip_words(query, &["nach", "for", "da nach", "dort nach", "da mal nach", "dort mal nach", "mal nach", "bitte nach", "there for"]).unwrap_or(query);
    if matches!(word(query).as_str(), "nach" | "for" | "mal" | "bitte") {
        return None;
    }
    let site = match site {
        Some(s) => s,
        // A bare "such nach …" belongs to what was just opened.
        None => {
            let previous = previous?;
            let place = previous.args["url"].as_str().or(previous.args["fallback_url"].as_str()).unwrap_or("");
            SITES.iter().rev().find(|s| place.contains(s.1)).map(|s| s.0)?
        }
    };
    let query = query.trim().trim_matches(['"', '„', '“', '”', '\'', '.', '!', '?']).trim();
    (query.chars().count() >= 2).then(|| ())?;
    Some(json!({"url": search_address(site, query, german)?}))
}

/// Words that ask for something to be written instead of dictating it.
const COMPOSES: &[&str] = &[
    "ein", "eine", "einen", "einem", "einer", "den", "die", "das", "dem", "der", "mir", "uns", "ihm", "ihr", "was", "etwas", "uber",
    "an", "auf", "in", "zu", "kurz", "deine", "deinen", "dein", "meine", "meinen", "mein", "alles", "alle", "jeweils",
    "a", "an", "the", "me", "about", "something", "to", "some", "my", "your", "zwei", "drei", "vier", "funf", "zehn", "two", "three",
    "five", "ten",
];

fn dictation(clause: &str) -> Option<String> {
    let rest = strip_words(clause, &["schreib bitte", "schreibe bitte", "schreib", "schreibe", "tippe bitte", "tippe", "tipp", "type", "write"])?;
    let quoted = rest.trim_end_matches(['.', '!']).trim();
    if let Some(inner) = [('"', '"'), ('„', '“'), ('„', '”'), ('“', '”')].iter()
        .find_map(|&(a, b)| quoted.strip_prefix(a)?.strip_suffix(b))
    {
        return (!inner.trim().is_empty()).then(|| inner.to_string());
    }
    let rest = strip_end(rest, &["da rein", "dort rein", "rein", "hinein"]).unwrap_or(rest);
    let first = word(rest.split_whitespace().next()?);
    if COMPOSES.contains(&first.as_str()) || first.is_empty() || first.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    // The recognizer ends every sentence with a full stop. Keep it only between sentences.
    let body = rest.trim();
    let body = body.strip_suffix('.').filter(|b| !b.contains(['.', '!', '?'])).unwrap_or(body);
    (!body.is_empty()).then(|| body.to_string())
}

/// "Diktiere …" writes where the text cursor is.
fn dictation_here(clause: &str) -> Option<String> {
    let rest = strip_words(clause, &["diktiere bitte", "diktiere", "schreib hier rein", "schreibe hier rein", "schreib hier", "schreibe hier",
        "tippe hier", "tipp hier", "dictate", "type here", "write here"])?;
    let body = rest.trim();
    let body = body.strip_suffix('.').filter(|b| !b.contains(['.', '!', '?']) && !b.contains(' ')).unwrap_or(body);
    (!body.is_empty()).then(|| body.to_string())
}

/// "128 mal 46" as keys for the calculator.
fn sum(clause: &str) -> Option<String> {
    let rest = strip_words(clause, &["rechne bitte", "rechne mal", "rechne", "berechne", "calculate", "gib ein", "tippe", "type"])?;
    let rest = strip_end(rest, &["aus", "ein"]).unwrap_or(rest);
    let mut keys = String::new();
    let mut wants_number = true;
    let mut parts = rest.split_whitespace().peekable();
    while let Some(part) = parts.next() {
        let clean = part.trim_end_matches(['.', '?', '!', '=']);
        if clean.is_empty() { continue; }
        let mut token = String::new();
        for c in clean.chars() {
            token.push(match c { '×' | '·' => '*', '÷' | ':' => '/', '−' | '–' => '-', c => c });
        }
        if wants_number {
            // "12*3" may arrive as one word.
            let valid = token.starts_with(|c: char| c.is_ascii_digit()) && token.ends_with(|c: char| c.is_ascii_digit())
                && token.chars().all(|c| c.is_ascii_digit() || matches!(c, ',' | '.' | '*' | '/' | '-' | '+' | 'x'));
            if !valid { return None; }
            keys.push_str(&token.replace('x', "*"));
            wants_number = false;
        } else {
            keys.push(match word(&token).as_str() {
                "mal" | "x" | "times" => '*',
                "plus" | "und" => '+',
                "minus" => '-',
                "durch" => '/',
                "geteilt" | "divided" => {
                    parts.next().filter(|w| matches!(word(w).as_str(), "durch" | "by"))?;
                    '/'
                }
                _ => match token.as_str() { "*" => '*', "+" => '+', "-" => '-', "/" => '/', _ => return None },
            });
            wants_number = true;
        }
    }
    (!wants_number && keys.contains(['*', '+', '-', '/'])).then_some(keys)
}

fn is_app(step: Option<&Step>, names: &[&str]) -> bool {
    step.is_some_and(|s| s.tool == "open_app"
        && s.args["app"].as_str().is_some_and(|a| names.contains(&a.to_lowercase().as_str())))
}

/// `ended` when no more words can be added to the clause.
fn compile(clause: &str, ended: bool, is_final: bool, previous: Option<&Step>, apps: Option<&AppCatalog>) -> Option<Step> {
    let said: Vec<&str> = clause.split_whitespace().collect();
    let late = said.iter().skip(1).take_while(|w| crate::scout::AFTERWARDS.contains(&word(w).as_str())).count();
    if late > 0 && VERBS.contains(&word(said[0]).as_str()) {
        let direct = [&said[..1], &said[1 + late..]].concat().join(" ");
        return compile(&direct, ended, is_final, previous, apps).map(|step| Step { clause: plain(clause), ..step });
    }
    if clause.split_whitespace().any(|w| NEGATIONS.contains(&word(w).as_str())) {
        return None;
    }
    let make = |tool, args| Some(Step { clause: plain(clause), tool, args });
    if ended && let Some((tool, args)) = previous.and_then(|p| crate::loose::first_video(clause, p.args["url"].as_str()?)) {
        return make(tool, args);
    }
    if let Some((tool, args)) = crate::loose::action(clause, ended, apps) {
        return make(tool, args);
    }
    if ended {
        if is_app(previous, &["calculator", "calc"]) {
            if let Some(keys) = sum(clause) {
                return make("type_text", json!({"text": keys, "press_enter": true}));
            }
        }
        // Numbers and names are often misheard at first, so those wait for the end of the sentence.
        if let Some((tool, args)) = crate::everyday::action(clause)
            .filter(|(tool, args)| is_final || moves_only(tool, args) || (*tool == "system" && matches!(args["action"].as_str(), Some("mute" | "theme"))))
        {
            return make(tool, args);
        }
        if let Some(text) = dictation_here(clause).filter(|_| is_final) {
            return make("type_text", json!({"text": text, "here": true}));
        }
        if let Some(args) = search(clause, previous) {
            return make("open_url", args);
        }
        if is_app(previous, &["notepad"]) {
            if let Some(text) = dictation(clause) {
                return make("type_text", json!({"text": text}));
            }
        }
    }
    if dictates(clause) || searches(clause) {
        return None;
    }
    let loose = opendive_core::german::open_request(clause).filter(|_| ended);
    let named = previous.filter(|p| ended && matches!(p.tool, "open_app" | "open_url" | "switch_tab"))
        .map(|_| format!("öffne {clause}"));
    let (tool, args) = crate::local::launch_with_catalog_state(clause, ended, apps)
        .or_else(|| crate::local::launch_with_catalog_state(&loose?, true, apps))
        .or_else(|| {
            let named = named?;
            crate::local::launch_with_catalog_state(&named, true, apps)
                .or_else(|| crate::local::launch_with_catalog_state(&opendive_core::german::open_request(&named)?, true, apps))
        })?;
    // Keys that change something need the whole sentence: "… und schließ den Tab … nicht".
    if !is_final && !moves_only(tool, &args) {
        return None;
    }
    make(tool, args)
}

fn moves_only(tool: &str, args: &Value) -> bool {
    match tool {
        "open_app" | "open_url" | "open_path" | "switch_tab" | "scroll" | "video" => true,
        "file" => args["action"] == "newest",
        "window_control" => matches!(args["action"].as_str(), Some("focus" | "minimize" | "maximize" | "left" | "right")),
        "hotkey" => matches!(args["keys"].as_str(), Some("alt+left" | "alt+right" | "cmd+[" | "cmd+]" | "ctrl+tab" | "ctrl+shift+tab"
            | "ctrl+t" | "cmd+t" | "home" | "end" | "pagedown" | "pageup" | "ctrl++" | "ctrl+-" | "ctrl+0" | "ctrl+f"
            | "volume_up" | "volume_down" | "media_next" | "media_prev" | "win+left" | "win+right" | "win+d" | "win+tab")),
        _ => false,
    }
}

/// "Kannst du Chrome schließen und YouTube öffnen": both verbs come last.
fn verb_last(clause: &str) -> bool {
    clause.split_whitespace().last().is_some_and(|w| is_verb_last(&word(w)))
}

fn is_verb_last(word: &str) -> bool {
    matches!(word, "offnen" | "starten" | "aufmachen" | "zumachen" | "schliesen" | "schliessen" | "beenden" | "minimieren" | "maximieren")
}

/// "dann den Rechner öffnen": the verb comes last.
fn ends_with_opening(rest: &str) -> bool {
    let first = rest.split_whitespace().next().map(word).unwrap_or_default();
    matches!(first.as_str(), "den" | "die" | "das" | "der")
        && rest.split_whitespace().take(5).any(|w| matches!(word(w).as_str(), "offnen" | "starten" | "aufmachen"))
}

/// The next thing to do, given the steps already done for this sentence.
pub fn next(text: &str, is_final: bool, done: &[Step], apps: Option<&AppCatalog>) -> Next {
    if let Some((before, command)) = redirected(text).filter(|_| is_final) {
        let clause = plain(&command);
        // What was said first may already have run while the user was still speaking.
        let (seen, finished) = match done.last() {
            Some(last) if last.clause == clause => (&done[..done.len() - 1], true),
            _ => (done, false),
        };
        if seen.is_empty() || seen.len() == 1 && seen[0].clause == plain(before) {
            if finished { return Next::Finished; }
            if let Some(step) = compile(&command, true, true, None, apps) { return Next::Run(Step { clause, ..step }); }
        }
    }
    let clauses = split(text, is_final);
    // A changed beginning means the recognizer corrected a part that has already run.
    if done.len() > clauses.len() || done.iter().zip(&clauses).any(|(d, c)| d.clause != plain(c.text)) {
        return if is_final { Next::Planner } else { Next::Wait };
    }
    let Some(clause) = clauses.get(done.len()) else {
        return if is_final { Next::Finished } else { Next::Wait };
    };
    let previous = done.last();
    if let Some(step) = compile(clause.text, clause.closed, is_final, previous, apps) {
        if step.tool == "type_text" && !is_final {
            // Dictated text may contain "und dann". Type it once the next part is clearly an instruction.
            let follows = clauses.get(done.len() + 1).is_some_and(|c| compile(c.text, c.closed, is_final, Some(&step), apps).is_some());
            if !follows { return Next::Wait; }
        }
        return Next::Run(step);
    }
    if is_final {
        return Next::Planner;
    }
    // "rechne 108 und" is often the first guess for "rechne 128 mal 46".
    if sum_begins(clause.text) && clause.text.split_whitespace().count() <= 3 {
        return Next::Wait;
    }
    let could_be_ours = compile(clause.text, true, true, previous, apps).is_some()
        || clause.text.split_whitespace().count() < 2
        || dictates(clause.text) || searches(clause.text) || opens(clause.text) || sum_begins(clause.text)
        || crate::loose::may_become(clause.text);
    if could_be_ours && (!clause.closed || compile(clause.text, true, true, previous, apps).is_some()) { Next::Wait } else { Next::Planner }
}

/// The video the current part asks for as heard so far, so that it can be looked up early.
pub fn upcoming_video(text: &str, done: &[Step]) -> Option<String> {
    let clauses = split(text, false);
    let step = compile(clauses.get(done.len())?.text, true, true, done.last(), None)?;
    (step.tool == "play_video").then(|| step.args["query"].as_str().map(str::to_string))?
}

/// "Öffne Paint, nein, den Editor": what was said first, and what is meant instead as a whole command.
fn redirected(text: &str) -> Option<(&str, String)> {
    let spans = words(text);
    let all: Vec<String> = spans.iter().map(|(a, b)| word(&text[*a..*b])).collect();
    let no = all.iter().position(|w| matches!(w.as_str(), "nein" | "nee" | "ne" | "quatsch" | "no")).filter(|at| *at >= 2)?;
    if all.iter().skip(no + 1).any(|w| NEGATIONS.contains(&w.as_str())) { return None; }
    let mut end = no;
    while end > 0 && matches!(all[end - 1].as_str(), "oder" | "ach" | "ah" | "ahm" | "warte" | "halt" | "or" | "wait" | "oh") { end -= 1; }
    let mut from = no + 1;
    while all.get(from).is_some_and(|w| matches!(w.as_str(), "lieber" | "doch" | "warte" | "ich" | "meinte" | "meine" | "besser" | "i" | "meant" | "mean" | "wait" | "sorry" | "quatsch")) { from += 1; }
    if end == 0 || from >= all.len() { return None; }
    let before = text[..spans[end - 1].1].trim_end_matches([',', '.', '-', ' ']);
    let tail = text[spans[from].0..].trim();
    // A title may contain the word.
    let marked = end < no || from > no + 1 || text[..spans[no].0].trim_end().ends_with([',', '.', '-', '?']);
    if dictates(before) || !marked && searches(before) || split(before, true).len() != 1 || split(tail, true).len() != 1 || all.len() - from > 8 { return None; }
    if compile(tail, true, true, None, None).is_some() || VERBS.contains(&all[from].as_str()) { return Some((before, tail.to_string())); }
    // Without a verb of its own it takes over the first one, with its preposition.
    let verb = all[..end].iter().position(|w| VERBS.contains(&w.as_str()))?;
    if verb > 2 { return None; }
    let small = |w: &str| matches!(w, "auf" | "nach" | "zu" | "zum" | "zur" | "in" | "to" | "for");
    let lead = if all.get(verb + 1).is_some_and(|w| small(w)) && !small(&all[from]) { verb + 1 } else { verb };
    if lead + 1 >= end { return None; }
    Some((before, format!("{} {tail}", &text[spans[verb].0..spans[lead].1])))
}

fn sum_begins(clause: &str) -> bool {
    clause.split_whitespace().next().map(word).is_some_and(|w| matches!(w.as_str(), "rechne" | "berechne" | "calculate"))
}

/// Whether the first part can start without a model, while more parts follow or may still follow.
pub fn begins(text: &str, is_final: bool, apps: Option<&AppCatalog>) -> bool {
    split(text, is_final).first().is_some_and(|c| c.closed || !is_final) && matches!(next(text, is_final, &[], apps), Next::Run(_))
}

/// Whether the rest of a sentence can go on without a model after `done`, for example once a
/// misheard part was corrected.
pub fn resumes(text: &str, is_final: bool, done: &[Step], apps: Option<&AppCatalog>) -> bool {
    !done.is_empty() && next(text, is_final, done, apps) != Next::Planner
}

/// Whether the part being spoken has grown long without making sense here. Then waiting for its end gains nothing.
pub fn is_lost(text: &str, done: &[Step], apps: Option<&AppCatalog>) -> bool {
    next(text, true, done, apps) == Next::Planner
        && split(text, false).get(done.len()).is_some_and(|c| c.text.split_whitespace()
            .filter(|w| !crate::loose::is_idle(&word(w))).count() >= 6)
}

/// Whether every part can run without a model, so a short pause is enough to end the sentence.
pub fn is_complete(text: &str) -> bool {
    let mut done = Vec::new();
    loop {
        match next(text, true, &done, None) {
            Next::Run(step) => done.push(step),
            Next::Finished => return !done.is_empty() && !opendive_core::german::may_continue(text),
            _ => return false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_of_mind_within_the_sentence() {
        let run = |text: &str, mut done: Vec<Step>| { while let Next::Run(step) = next(text, true, &done, None) { done.push(step); } assert_eq!(next(text, true, &done, None), Next::Finished, "{text}"); done };
        for (text, tool, wanted) in [
            ("öffne Paint nein den Editor", "open_app", "notepad"), ("Öffne Paint, nein, öffne den Editor.", "open_app", "notepad"),
            ("öffne Paint oder nein lieber den Taschenrechner", "open_app", "calc"), ("geh auf YouTube, nein, auf Netflix", "open_url", "netflix"), ("Open Paint, no wait, Netflix", "switch_tab", "netflix"),
        ] {
            let done = run(text, Vec::new());
            assert_eq!((done.len(), done[0].tool), (1, tool), "{text}: {done:?}");
            assert!(done[0].args.to_string().contains(wanted), "{text}: {done:?}");
        }
        let Next::Run(paint) = next("öffne Paint", true, &[], None) else { panic!() };
        assert_eq!(run("öffne Paint, nein, den Editor", vec![paint]).len(), 2);
        for text in ["schreib ich sage nein danke", "such nach dem Lied Nein Mann"] {
            assert!(redirected(text).is_none(), "{text}");
        }
    }

    /// Which of the sentences in the file OPENDIVE_PHRASES still need the model.
    #[test]
    #[ignore]
    fn corpus() {
        for text in std::fs::read_to_string(std::env::var("OPENDIVE_PHRASES").unwrap()).unwrap().lines() {
            let mut done = Vec::new();
            while let Next::Run(step) = next(text, true, &done, None) { done.push(step); }
            let all = next(text, true, &done, None) == Next::Finished;
            let shown: Vec<String> = done.iter().map(|s| format!("{} {}", s.tool, s.args)).collect();
            println!("{} {text} -> {}", if all { "OK   " } else { "MODEL" }, shown.join(" | "));
        }
    }

    /// cargo test free_wording -- --ignored --nocapture, with the sentences in OPENDIVE_PHRASES and OPENDIVE_WHOLE.
    #[test]
    #[ignore]
    fn free_wording() {
        let read = |name| std::fs::read_to_string(std::env::var(name).unwrap()).unwrap();
        let first_cut = |text: &str| {
            let words: Vec<&str> = text.split_whitespace().collect();
            (2..=words.len()).find_map(|n| finished_part(&words[..n].join(" "), None).map(|(done, _)| (n, done.to_string())))
        };
        let (mut right, mut wrong, mut all) = (0, 0, 0);
        for line in read("OPENDIVE_PHRASES").lines() {
            let (text, want) = line.split_once('\t').unwrap();
            all += 1;
            match first_cut(text) {
                Some((_, done)) if done == want => right += 1,
                other => { wrong += usize::from(other.is_some()); println!("{text}\n   -> {other:?}"); }
            }
        }
        println!("{right} of {all} right, {wrong} cut elsewhere");
        for text in read("OPENDIVE_WHOLE").lines() {
            if let Some(cut) = first_cut(text) { println!("CUT {text}\n   -> {cut:?}"); }
        }
    }

    #[test]
    fn the_model_names_the_part_in_any_wording() {
        let text = "Mal den Eiffelturm ach und so nen Steckbrief dazu";
        assert!(finished_part(text, None).is_none() && may_hold_parts(text));
        assert_eq!(named_part(text, "mal den Eiffelturm", None), Some(("Mal den Eiffelturm", "ach und so nen Steckbrief dazu")));
        assert_eq!(named_part("Zeichne ein Herz und dann bitte daneben", "Zeichne ein Herz und dann", None), Some(("Zeichne ein Herz", "bitte daneben")));
        // Words nobody said, all of them, or a look-up that needs no split.
        assert_eq!(named_part(text, "Mal den Turm", None), None);
        assert_eq!(named_part(text, text, None), None);
        assert_eq!(named_part("Finde heraus wie hoch er ist und dann hätte ich gern Hotels", "Finde heraus wie hoch er ist", None), None);
        assert_eq!(finished_part("Ja also ich hätte gern dass du mir erst mal YouTube aufmachst und danach suchst du bitte", None), None);
        assert!(!may_hold_parts("Male einen großen roten Hund"));
        assert!(finished_part("Male einen Hund und kannst du", None).is_some());
        assert!(finished_part("Schreib Oma dass ich komme und dann will ich schlafen", None).is_none());
    }

    #[test]
    fn afterwards_may_come_after_the_verb() {
        let step = |text: &str| match next(text, true, &[], None) { Next::Run(step) => step.args["url"].as_str().unwrap_or("").to_string(), other => format!("{other:?}") };
        assert_eq!(step("Geh dann auf Wikipedia"), "https://www.wikipedia.org/");
        assert_eq!(step("Öffne danach noch YouTube"), step("Öffne YouTube"));
    }

    #[test]
    fn a_part_for_the_model_is_finished_once_the_next_one_begins() {
        let done = |text| finished_part(text, None).map(|(done, _)| done.to_string());
        assert_eq!(done("geh auf chrome suche nach infos zum eiffelturm und öffne paint, male ihn und mache einen").as_deref(),
            Some("geh auf chrome suche nach infos zum eiffelturm und öffne paint, male ihn"));
        assert_eq!(done("draw a house and then write a").as_deref(), Some("draw a house"));
        assert_eq!(done("öffne Paint und dann malst du ihn und machst du mir").as_deref(), Some("öffne Paint und dann malst du ihn"));
        assert_eq!(done("kannst du Paint öffnen und ihn malen und einen Steckbrief").as_deref(), Some("kannst du Paint öffnen und ihn malen"));
        assert_eq!(done("male einen Hund und äh dann bitte schreib was").as_deref(), Some("male einen Hund"));
        for going_on in [
            "male ihn", "male ihn und", "male ihn und mache", "male einen Hund und eine Katze", "male einen Hund und seine kleine Hütte",
            // Nothing here needs a model.
            "öffne YouTube und such nach Katzen und", "öffne YouTube und geh auf Wikipedia",
            // Planned together, because it only opens pages.
            "finde heraus wie hoch der Eiffelturm ist und zeig mir dann Hotels",
            // Only a remark so far.
            "okay also ich hab überlegt, mach mal den",
            "schreib Oma eine Nachricht und sag ihr dass",
        ] {
            assert_eq!(done(going_on), None, "{going_on}");
        }
    }

    /// Speaks `text` word by word and returns each action with the number of words heard by then.
    fn speak(text: &str) -> (Vec<(usize, String)>, Next) {
        let all: Vec<&str> = text.split_whitespace().collect();
        let mut done: Vec<Step> = Vec::new();
        let mut log = Vec::new();
        for n in 1..=all.len() + 1 {
            let heard = all[..n.min(all.len())].join(" ");
            let is_final = n > all.len();
            loop {
                match next(&heard, is_final, &done, None) {
                    Next::Run(step) => {
                        let what = ["url", "fallback_url", "app", "text", "keys", "direction", "path", "title"].iter()
                            .find_map(|k| step.args[*k].as_str()).unwrap_or("").to_string();
                        log.push((n, what));
                        done.push(step);
                    }
                    other if is_final => return (log, other),
                    _ => break,
                }
            }
        }
        unreachable!()
    }

    #[test]
    fn a_video_is_looked_up_before_the_sentence_ends() {
        let song = Some("Bohemian Rhapsody".to_string());
        assert_eq!(upcoming_video("Spiel Bohemian Rhapsody auf YouTube", &[]), song);
        assert_eq!(upcoming_video("Spiel Bohemian Rhapsody", &[]), None);
        let Next::Run(first) = next("Öffne den Rechner und spiel Bohemian", false, &[], None) else { panic!() };
        assert_eq!(upcoming_video("Öffne den Rechner und spiel Bohemian Rhapsody auf YouTube", &[first]), song);
    }

    fn actions(text: &str) -> Vec<String> {
        let (log, end) = speak(text);
        assert_eq!(end, Next::Finished, "{text}: {log:?}");
        log.into_iter().map(|(_, a)| a).collect()
    }

    #[test]
    fn german_parts_run_while_the_sentence_goes_on() {
        let text = "Öffne YouTube und such nach süßen Katzen und dann öffne den Rechner und rechne 128 mal 46";
        let (log, end) = speak(text);
        assert_eq!(end, Next::Finished);
        assert_eq!(log, [
            (2, "https://www.youtube.com/".into()),
            (9, "https://www.youtube.com/results?search_query=s%C3%BC%C3%9Fen+Katzen".into()),
            (12, "calculator".into()),
            (18, "128*46".to_string()),
        ]);
    }

    #[test]
    fn english_and_other_word_orders_work_too() {
        assert_eq!(actions("open calculator and calculate 12 times 3"), ["calculator", "12*3"]);
        assert_eq!(actions("Mach YouTube auf und scroll runter"), ["https://www.youtube.com/", "down"]);
        assert_eq!(actions("Kannst du bitte YouTube öffnen und dann den Rechner öffnen"), ["https://www.youtube.com/", "calculator"]);
        assert_eq!(actions("Öffne YouTube, Spotify und den Rechner").len(), 3);
        assert_eq!(actions("such auf Wikipedia nach Berlin und öffne YouTube")[0], "https://de.wikipedia.org/w/index.php?search=Berlin");
        assert_eq!(actions("such nach Hund und Katze auf Google Maps und öffne YouTube")[0], "https://www.google.com/maps/search/Hund+und+Katze");
    }

    #[test]
    fn dictation_keeps_its_words_and_waits_for_a_clear_end() {
        let (log, end) = speak("Öffne den Editor und schreib Hallo Welt und viele Grüße.");
        assert_eq!(end, Next::Finished);
        assert_eq!(log, [(3, "notepad".into()), (11, "Hallo Welt und viele Grüße".to_string())]);
        let (log, _) = speak("Öffne den Editor und schreib Hallo Welt und dann öffne YouTube");
        assert_eq!(log[1], (11, "Hallo Welt".into()));
    }

    #[test]
    fn real_work_goes_to_the_model_after_the_known_start() {
        for text in [
            "Öffne den Editor und schreib einen Aufsatz über Berlin",
            "Öffne den Editor und schreib mir drei Ideen",
            "Öffne Gmail und schick Anna eine Nachricht",
            "Öffne YouTube und klick auf das erste Video",
            "Öffne YouTube und öffne nicht den Rechner",
        ] {
            let (log, end) = speak(text);
            assert_eq!(end, Next::Planner, "{text}");
            assert_eq!(log.len(), 1, "{text}");
        }
        assert!(!begins("Öffne nicht YouTube und warte", true, None));
        assert!(!begins("schreib Anna und öffne YouTube", true, None), "typing needs a window this sentence opened");
    }

    #[test]
    fn closing_starts_once_its_part_is_over() {
        let (log, end) = speak("Öffne YouTube und schließ den Tab und scroll runter");
        assert_eq!(end, Next::Finished);
        assert_eq!(log.iter().map(|l| l.0).collect::<Vec<_>>(), [2, 7, 9]);
        let steps = |text: &str| speak(text).0;
        assert_eq!(steps("good job now close all the tabs and uh close chrome").iter().map(|l| l.0).collect::<Vec<_>>(), [8, 12]);
        assert_eq!(steps("okay super, mach bitte mal Chrome zu bitte und äh jetzt mach die Musik leiser").iter().map(|l| l.0).collect::<Vec<_>>(), [7, 15]);
        assert_eq!(steps("kannst du Chrome schließen und YouTube öffnen").len(), 2);
        assert_eq!(steps("such auf YouTube nach Lofi Musik und spiel das erste Video ab").len(), 2);
        assert_eq!(steps("mach Chrome zu und schreib Anna eine Mail").len(), 1);
        assert_eq!(steps("öffne YouTube und mach dann mal bitte den Tab zu").len(), 2);
        // Other keys that change something wait for the whole sentence.
        assert_eq!(steps("Öffne YouTube und kopier das und scroll runter")[1].0, 9);
    }

    #[test]
    fn a_corrected_beginning_is_not_run_again() {
        let done = match next("Öffne YouTube und", false, &[], None) { Next::Run(s) => vec![s], other => panic!("{other:?}") };
        assert_eq!(next("Öffne YouTube Music und", false, &done, None), Next::Wait);
        assert_eq!(next("Öffne YouTube Music und spiel Jazz", true, &done, None), Next::Planner);
    }

    #[test]
    fn a_first_part_can_start_before_anything_follows() {
        // As the real recognizer reported it, with its full stops and wrong numbers.
        let mut done = Vec::new();
        for (heard, runs) in [("Öffne den Rechner", true), ("Öffne den Rechner. und rechne", false), ("Öffne den Rechner und rechne 108.", false),
            ("Öffne den Rechner und rechne 108 und", false), ("Öffne den Rechner und rechne 128 mal 6 und", false)] {
            match next(heard, false, &done, None) {
                Next::Run(step) => { assert!(runs, "{heard}"); done.push(step); }
                other => assert!(!runs && other == Next::Wait, "{heard}: {other:?}"),
            }
        }
        assert!(matches!(next("Öffne den Rechner und rechne 128 mal 46.", true, &done, None), Next::Run(s) if s.args["text"] == "128*46"));
        assert!(begins("Öffne den Rechner", false, None));
    }

    #[test]
    fn marks_and_links_in_any_order_are_fine() {
        let words = ["and,", "And,", "uh,", "und", "dann.", "!", "close", "Chrome.", "öffne", "Paint,", "İ", "…"];
        for a in words { for b in words { for c in words { for d in words {
            let text = [a, b, c, d].join(" ");
            for is_final in [false, true] {
                next(&text, is_final, &[], None);
                crate::scout::scout(&text, is_final, None);
            }
        } } } }
        is_complete("and, uh, close Chrome.");
    }

    #[test]
    fn short_pauses_need_a_complete_request() {
        for yes in ["Öffne den Rechner", "Öffne YouTube und such nach Katzen", "scroll runter"] { assert!(is_complete(yes), "{yes}"); }
        for no in ["Öffne den", "Öffne YouTube und such nach", "Öffne Einstellungen", "schreib eine Mail", "Öffne YouTube und klick"] {
            assert!(!is_complete(no), "{no}");
        }
    }

    #[test]
    fn everyday_parts_mix_with_the_rest() {
        let (log, end) = speak("Mach den Ton aus und öffne YouTube und stell einen Timer auf 5 Minuten");
        assert_eq!(end, Next::Finished);
        assert_eq!(log.iter().map(|l| l.0).collect::<Vec<_>>(), [5, 7, 15], "{log:?}");
        let (log, _) = speak("Schieb das Fenster nach links und dann öffne den Rechner und rechne 5 mal 6");
        assert!(log[0].1.contains("win+left") && log[2].1.contains("5*6"), "{log:?}");
        let (log, _) = speak("Diktiere Hallo Tom, wir sehen uns um acht. Bis dann!");
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].1, "Hallo Tom, wir sehen uns um acht. Bis dann!");
        assert!(is_complete("Was ist 128 mal 46?") && is_complete("Pause"));
        assert!(!is_complete("Was ist die Hauptstadt von Peru?"));
    }
}
