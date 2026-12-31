//! German command phrases, mapped onto the English ones the local matchers already know.
//!
//! A command must match a known phrase completely, so a negation or an extra word ("schließ den Tab
//! nicht") always leaves the sentence to the model. Only matchers use the result. The model always
//! receives the user's own words.

/// Phrases that mean the same thing as a whole utterance, already folded.
const PHRASES: &[(&str, &[&str])] = &[
    ("stop", &["stopp", "halt", "halt stopp", "stopp jetzt", "hor auf", "hor auf damit", "aufhoren", "anhalten", "sofort stoppen"]),
    ("cancel", &["abbrechen", "abbruch", "brich ab", "brich das ab"]),
    ("stop everything", &["alles stoppen", "stopp alles", "stoppe alles", "alles abbrechen", "brich alles ab"]),
    ("wait", &["warte", "warte mal", "warte kurz", "wart mal", "moment", "moment mal", "einen moment", "eine sekunde", "sekunde"]),
    ("scratch that", &["vergiss das", "vergiss es", "lass das", "lass es", "verwirf das"]),
    ("never mind", &["egal", "schon gut", "passt schon", "nicht so wichtig", "nicht mehr notig"]),
    ("cancel previous task", &["vergiss die letzte aufgabe", "vergiss die vorherige aufgabe", "brich die vorherige aufgabe ab"]),
    ("cancel first task", &["vergiss die erste aufgabe", "brich die erste aufgabe ab"]),
    ("continue", &["weiter", "mach weiter", "weitermachen", "fahr fort"]),
    ("yes", &["ja", "jawohl"]),
    ("no", &["nein", "ne", "nee"]),
    ("okay", &["in ordnung", "alles klar", "passt"]),
    ("go back", &["zuruck", "geh zuruck", "gehe zuruck", "eine seite zuruck", "geh eine seite zuruck", "gehe eine seite zuruck", "seite zuruck", "vorherige seite", "zur vorherigen seite", "geh zur vorherigen seite"]),
    ("go forward", &["vorwarts", "geh vor", "eine seite vor", "geh vorwarts"]),
    ("refresh page", &["neu laden", "seite neu laden", "lade die seite neu", "lad die seite neu", "aktualisieren", "seite aktualisieren", "aktualisiere die seite"]),
    ("close tab", &["tab schliesen", "schliese den tab", "schlies den tab", "schliese tab", "mach den tab zu", "tab zu"]),
    ("new tab", &["neuer tab", "neuen tab", "offne einen neuen tab", "offne neuen tab", "mach einen neuen tab auf", "neuen tab offnen"]),
    ("next tab", &["nachster tab", "nachsten tab", "zum nachsten tab"]),
    ("previous tab", &["vorheriger tab", "vorherigen tab", "letzter tab", "zum vorherigen tab"]),
    ("reopen closed tab", &["geschlossenen tab wieder offnen", "offne den geschlossenen tab wieder", "offne den letzten tab wieder"]),
    ("undo", &["ruckgangig", "ruckgangig machen", "mach das ruckgangig", "mach es ruckgangig", "mach das wieder ruckgangig",
        "mach die letzte aktion ruckgangig", "mach den letzten befehl ruckgangig", "nimm das zuruck"]),
    ("undo everything", &["mach alles ruckgangig", "mach alles wieder ruckgangig", "alles ruckgangig machen"]),
    ("redo", &["wiederholen", "wiederherstellen"]),
    ("copy", &["kopieren", "kopier das", "kopiere das"]),
    ("paste", &["einfugen", "fug das ein", "fuge das ein", "fug es ein"]),
    ("cut", &["ausschneiden", "schneid das aus", "schneide das aus"]),
    ("select all", &["alles markieren", "markier alles", "markiere alles", "alles auswahlen"]),
    ("save", &["speichern", "speicher das", "speichere das", "datei speichern", "speichere die datei"]),
    ("zoom in", &["reinzoomen", "zoom rein", "heranzoomen", "zoom ran", "vergrosern"]),
    ("zoom out", &["rauszoomen", "zoom raus", "herauszoomen", "verkleinern"]),
    ("reset zoom", &["zoom zurucksetzen", "setz den zoom zuruck", "normaler zoom"]),
    ("find on page", &["auf der seite suchen", "such auf der seite", "suche auf der seite"]),
    ("press enter", &["druck enter", "drucke enter", "enter drucken", "eingabetaste"]),
    ("press escape", &["druck escape", "drucke escape", "escape drucken"]),
    ("volume up", &["lauter", "mach lauter", "mach es lauter", "mach das lauter"]),
    ("volume down", &["leiser", "mach leiser", "mach es leiser", "mach das leiser"]),
    ("next track", &["nachstes lied", "nachster song", "nachster titel", "nachsten song"]),
    ("previous track", &["vorheriges lied", "voriges lied", "vorheriger song", "letztes lied"]),
    ("minimize window", &["fenster minimieren", "minimiere das fenster", "minimier das fenster", "minimieren"]),
    ("maximize window", &["fenster maximieren", "maximiere das fenster", "maximier das fenster", "maximieren"]),
    ("page down", &["eine seite runter", "eine seite nach unten"]),
    ("page up", &["eine seite hoch", "eine seite nach oben"]),
    ("scroll down", &["runter", "nach unten", "weiter runter", "weiter nach unten", "scroll weiter", "scrolle weiter", "scroll ein bisschen weiter"]),
    ("scroll up", &["hoch", "nach oben", "weiter hoch", "weiter nach oben"]),
];

const SCROLL_VERBS: &[&str] = &["scroll", "scrolle", "scrollen", "scroll mal", "geh", "gehe"];

const SCROLL: &[(&str, &[&str])] = &[
    ("scroll down", &["runter", "nach unten", "weiter runter", "weiter nach unten", "herunter", "abwarts"]),
    ("scroll down a bit", &["ein bisschen runter", "ein stuck runter", "etwas runter", "ein bisschen nach unten", "etwas nach unten", "ein stuck nach unten"]),
    ("scroll up", &["hoch", "nach oben", "weiter hoch", "weiter nach oben", "rauf", "aufwarts"]),
    ("scroll up a bit", &["ein bisschen hoch", "ein stuck hoch", "etwas hoch", "ein bisschen nach oben", "etwas nach oben", "ein stuck nach oben"]),
    ("scroll left", &["nach links"]),
    ("scroll right", &["nach rechts"]),
    ("scroll to the top", &["ganz nach oben", "ganz hoch", "zum anfang", "an den anfang", "bis ganz oben"]),
    ("scroll to the bottom", &["ganz nach unten", "ganz runter", "zum ende", "ans ende", "bis ganz unten"]),
];

const OPEN_VERBS: &[&str] = &["offne", "offnen", "starte", "geh auf", "gehe auf", "geh zu", "gehe zu"];

/// "Mach YouTube auf", "Ruf Gmail auf". The particle must close the sentence.
const SPLIT_OPEN: &[(&str, &str)] = &[("mach", "auf"), ("mache", "auf"), ("ruf", "auf"), ("rufe", "auf")];

const RETURN_VERBS: &[&str] = &[
    "geh zuruck zu", "gehe zuruck zu", "geh zuruck auf", "zuruck zu", "wechsel zu", "wechsle zu", "wechsel auf",
    "wechsle auf",
];

const TARGETS: &[(&str, &[&str])] = &[
    ("calculator", &["rechner", "taschenrechner"]),
    ("notepad", &["notepad", "editor", "texteditor"]),
    ("explorer", &["explorer", "datei explorer", "dateiexplorer", "windows explorer"]),
    ("settings", &["einstellungen", "windows einstellungen"]),
    ("terminal", &["terminal"]),
    ("paint", &["paint"]),
    ("blender", &["blender"]),
    ("spotify", &["spotify"]),
    ("discord", &["discord"]),
    ("browser", &["browser"]),
    ("chrome", &["chrome", "google chrome"]),
    ("firefox", &["firefox"]),
    ("edge", &["edge", "microsoft edge"]),
    ("word", &["word", "microsoft word"]),
    ("excel", &["excel", "microsoft excel"]),
    ("powerpoint", &["powerpoint", "power point", "microsoft powerpoint"]),
    ("outlook", &["outlook"]),
    ("telegram", &["telegram"]),
    ("steam", &["steam"]),
    ("vlc", &["vlc"]),
    ("visual studio code", &["visual studio code", "vs code"]),
    ("downloads", &["downloads", "download ordner", "downloads ordner"]),
    ("documents", &["dokumente", "dokumente ordner"]),
    ("desktop", &["desktop"]),
    // Require the word "Ordner": "öffne Bilder ..." usually goes on with "von gestern".
    ("pictures", &["bilder ordner", "bilderordner"]),
    ("videos", &["video ordner", "videos ordner", "videoordner"]),
    ("music", &["musik ordner", "musikordner"]),
    ("youtube", &["youtube", "you tube"]),
    ("google", &["google"]),
    ("google docs", &["google docs"]),
    ("google sheets", &["google sheets", "google tabellen"]),
    ("google slides", &["google slides", "google prasentationen"]),
    ("google drive", &["google drive"]),
    ("google calendar", &["google kalender", "google calendar", "kalender"]),
    ("google maps", &["google maps"]),
    ("gmail", &["gmail"]),
    ("github", &["github"]),
    ("whatsapp", &["whatsapp", "whats app"]),
    ("wikipedia", &["wikipedia"]),
    ("instagram", &["instagram"]),
    ("netflix", &["netflix"]),
    ("chatgpt", &["chatgpt", "chat gpt"]),
    ("geogebra", &["geogebra", "geo gebra"]),
    ("excalidraw", &["excalidraw", "excali draw"]),
    ("desmos", &["desmos"]),
    ("zetamac", &["zetamac", "zeta mac"]),
];

/// Openings that decide how the rest of the sentence relates to the running task. Longer ones first.
const LEADS: &[(&str, &str)] = &[
    ("in der zwischenzeit", "in the meantime"),
    ("wahrenddessen", "in the meantime"),
    ("und danach", "and then"),
    ("und dann", "and then"),
    ("danach", "and then"),
    ("dann", "then"),
    ("nein, warte", "no, wait"),
    ("nein warte", "no wait"),
    ("vergiss das", "scratch that"),
    ("vergiss es", "scratch that"),
    ("lass das", "scratch that"),
    ("nicht das", "not that"),
    ("mach das nicht", "don't do that"),
    ("nein,", "no,"),
    ("nein", "no"),
    ("warte", "wait"),
    ("eigentlich", "actually"),
    ("doch lieber", "instead"),
    ("stattdessen", "instead"),
    ("ich meinte", "i meant"),
    ("ich meine", "i mean"),
    ("mach es", "make it"),
    ("mach ihn", "make it"),
    ("mach sie", "make it"),
    ("andere", "change the"),
    ("verwende", "use"),
    ("benutze", "use"),
    ("nimm", "use"),
    ("jetzt", "now"),
    ("auserdem", "also"),
    ("und", "and"),
    ("aber", "but"),
    ("mit", "with"),
];

/// Dropped from the start of a command. "also" and "so" are left out: they mean something in English.
const FILLERS: &[&str] = &[
    "ahm", "ah", "hey", "hallo", "ok", "okay", "bitte", "kannst du", "konntest du", "kannst du bitte",
    "konntest du bitte", "mal", "bitte mal", "schnell",
];

const TAILS: &[&str] = &[" bitte", " mal", " jetzt", " danke", " schnell", " kurz"];

const ARTICLES: &[&str] = &["den ", "die ", "das ", "der ", "meinen ", "meine ", "mein ", "mal ", "bitte ", "mir "];

const WEAK_WORDS: &[&str] = &["ahm", "bitte", "kannst", "konntest", "du", "mal", "hallo", "mir", "halt", "eben"];

const BARE_VERBS: &[&str] = &[
    "offne", "offnen", "starte", "schliese", "schlies", "zeichne", "male", "erstelle", "schreib", "schreibe", "tippe",
    "suche", "such", "finde", "zeig", "zeige", "klick", "klicke", "drucke", "scrolle", "schick", "schicke", "spiele",
    "losche", "verschiebe", "kopiere", "lade", "installiere", "mach", "mache",
];

/// A pause after one of these comes before the object: "Zeichne ein... Haus".
const DANGLING: &[&str] = &["ein", "eine", "einen", "den", "die", "das", "nach", "auf", "mit", "fur", "von", "mir"];

/// Lower case without umlauts, one character for one, so positions still match the original text.
pub fn fold(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'ä' | 'Ä' => 'a',
            'ö' | 'Ö' => 'o',
            'ü' | 'Ü' => 'u',
            'ß' | 'ẞ' => 's',
            _ => c.to_lowercase().next().unwrap_or(c),
        })
        .collect()
}

/// "schließ", "schliess" and "schlies" are the same word here.
fn words(folded: &str) -> Vec<String> {
    folded
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| match w {
            "schliess" => "schlies".into(),
            "schliesse" => "schliese".into(),
            "schliessen" => "schliesen".into(),
            "oeffne" => "offne".into(),
            "zurueck" => "zuruck".into(),
            "hoer" => "hor".into(),
            _ => w.to_string(),
        })
        .collect()
}

/// `rest` of `text` after the whole word or phrase `prefix`.
fn after<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    text.strip_prefix(prefix).filter(|rest| !rest.starts_with(|c: char| c.is_alphanumeric() || c == '-'))
}

fn lookup(table: &[(&'static str, &[&str])], text: &str) -> Option<&'static str> {
    table.iter().find(|(_, forms)| forms.contains(&text)).map(|(english, _)| *english)
}

fn without_fillers(mut text: &str) -> &str {
    loop {
        let before = text;
        if let Some(rest) = FILLERS.iter().find_map(|f| after(text, f)).map(str::trim_start).filter(|r| !r.is_empty()) {
            text = rest;
        }
        for tail in TAILS {
            text = text.strip_suffix(tail).unwrap_or(text);
        }
        if text == before {
            return text;
        }
    }
}

fn target(text: &str) -> Option<&'static str> {
    let mut text = text.trim();
    while let Some(rest) = ARTICLES.iter().find_map(|a| text.strip_prefix(a)) {
        text = rest;
    }
    let text = ["app ", "programm ", "ordner "].iter().find_map(|p| text.strip_prefix(p)).unwrap_or(text);
    lookup(TARGETS, text).or_else(|| crate::names::page(text).map(|(name, _)| name))
}

/// "heise.de" keeps its dots. Leave full URLs alone: their case matters.
fn web_address(raw: &str) -> Option<String> {
    let last = raw.split_whitespace().next_back()?.trim_end_matches(['.', '!', '?', ',', '…']);
    let (name, end) = last.rsplit_once('.')?;
    let valid = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.'));
    (valid(name) && (2..=6).contains(&end.len()) && end.chars().all(|c| c.is_ascii_alphabetic()))
        .then(|| last.to_ascii_lowercase())
}

/// The English command for a complete German one: "Öffne bitte den Rechner." -> "open calculator".
/// `None` when the text is not German or not a known command.
pub fn command(raw: &str) -> Option<String> {
    let mut all = words(&fold(raw));
    // "Stopp, stopp!"
    all.dedup();
    let joined = all.join(" ");
    if let Some(english) = lookup(PHRASES, &joined) {
        return Some(english.into());
    }
    let text = without_fillers(&joined);
    if let Some(english) = lookup(PHRASES, text) {
        return Some(english.into());
    }
    if let Some(english) = SCROLL_VERBS.iter().find_map(|v| lookup(SCROLL, after(text, v)?.trim_start())) {
        return Some(english.into());
    }
    if let Some(name) = RETURN_VERBS.iter().find_map(|v| target(after(text, v)?)) {
        return Some(format!("go back to {name}"));
    }
    if let Some(name) = SPLIT_OPEN
        .iter()
        .find_map(|(verb, particle)| target(after(text, verb)?.strip_suffix(particle)?.strip_suffix(' ')?))
    {
        return Some(format!("open {name}"));
    }
    let rest = OPEN_VERBS.iter().find_map(|v| after(text, v))?.trim_start();
    if let Some(name) = target(rest) {
        return Some(format!("open {name}"));
    }
    let address = web_address(raw)?;
    // Nothing else may stand between the verb and the address.
    (words(&address).join(" ") == rest).then(|| format!("open {address}"))
}

/// "Öffne Obsidian", "Mach Obsidian auf" or "Kannst du Obsidian öffnen" -> "open Obsidian". The name
/// is unknown here, so the caller must check that such an app or site exists.
pub fn open_request(raw: &str) -> Option<String> {
    let clean = raw.trim().trim_end_matches(['.', '!', '?', ',', '…']);
    let mut rest: Vec<&str> = clean.split_whitespace().collect();
    let is = |w: Option<&&str>, any: &[&str]| w.is_some_and(|w| any.contains(&fold(w.trim_matches(',')).as_str()));
    while is(rest.first(), &["bitte", "kannst", "konntest", "du", "mal", "mir", "ok", "okay", "hey"]) {
        rest.remove(0);
    }
    while is(rest.last(), &["bitte", "mal", "danke"]) {
        rest.pop();
    }
    if is(rest.first(), &["offne", "starte"]) {
        rest.remove(0);
    } else if is(rest.last(), &["offnen", "starten", "aufmachen"]) {
        rest.pop();
    } else if is(rest.first(), &["mach", "mache", "ruf", "rufe"]) && is(rest.last(), &["auf"]) {
        rest.remove(0);
        rest.pop();
    } else {
        return None;
    }
    while is(rest.first(), &["den", "die", "das", "der", "meinen", "meine", "mein", "mal", "bitte", "mir", "app", "programm"]) {
        rest.remove(0);
    }
    if rest.is_empty() {
        return None;
    }
    let name = rest.join(" ");
    Some(format!("open {}", target(&words(&fold(&name)).join(" ")).unwrap_or(&name)))
}

/// Whether the whole text stops, pauses or drops the task. "Ja" and "Passt" can be a dictated reply.
pub fn is_control(raw: &str) -> bool {
    command(raw).is_some_and(|c| {
        matches!(c.as_str(), "stop" | "cancel" | "stop everything" | "wait" | "scratch that" | "never mind"
            | "cancel previous task" | "cancel first task")
    })
}

/// Translate only the opening of a longer sentence: "Mach es rot" -> "make it rot".
pub fn lead(raw: &str) -> Option<String> {
    let clean = raw.trim().trim_end_matches(['.', '!', '?', ',', '…']).to_lowercase();
    let folded = fold(&clean);
    let (rest, english) = LEADS.iter().find_map(|(german, english)| {
        let rest = if german.ends_with(',') { folded.strip_prefix(german) } else { after(&folded, german) }?;
        // An opening needs something after it.
        (!rest.trim_matches([' ', ',']).is_empty()).then_some((rest, *english))
    })?;
    // "und öffne ..." starts another task, "und füge ... hinzu" refines this one.
    if english == "and" {
        if let Some(tail) = OPEN_VERBS.iter().find_map(|v| after(rest.trim_start(), v)) {
            return Some(format!("{english} open{tail}"));
        }
    }
    let start = folded.chars().count().checked_sub(rest.chars().count())?;
    let tail: String = clean.chars().skip(start).collect();
    Some(format!("{english}{tail}"))
}

/// The command, or failing that the sentence with a translated opening.
pub fn interpret(raw: &str) -> Option<String> {
    command(raw).or_else(|| lead(raw))
}

/// Words that carry no request of their own.
pub fn is_filler(word: &str) -> bool {
    WEAK_WORDS.contains(&fold(word).as_str())
}

/// Verbs that need an object before there is anything to do.
pub fn is_bare_verb(word: &str) -> bool {
    words(&fold(word)).first().is_some_and(|w| BARE_VERBS.contains(&w.as_str()))
}

/// The speaker paused before naming the object.
pub fn is_unfinished(text: &str) -> bool {
    let words = words(&fold(text));
    let Some((last, before)) = words.split_last() else {
        return false;
    };
    let is_verb = |w: &String| BARE_VERBS.contains(&w.as_str());
    (is_verb(last) || (DANGLING.contains(&last.as_str()) && before.iter().any(is_verb))) && command(text).is_none()
}

/// "Öffne Einstellungen" may continue with "... von Chrome". Wait for the end of the phrase.
pub fn may_continue(raw: &str) -> bool {
    command(raw)
        .is_some_and(|c| ["settings", "documents", "downloads", "desktop"].iter().any(|t| c.ends_with(t)))
}

const REFUSALS: &[&str] = &[
    "nein", "ne", "nee", "nicht", "stopp", "halt", "abbrechen", "abbruch", "warte", "lass", "nie", "niemals", "kein",
    "keinen", "keine", "vergiss", "ablehnen",
];
const APPROVALS: &[&str] = &[
    "ja", "jawohl", "klar", "sicher", "naturlich", "bestatigen", "bestatige", "bestatigt", "genehmigt", "einverstanden",
];
/// Allowed next to an approval, but not an answer on their own.
const POLITE: &[&str] = &["bitte", "danke", "gerne", "gern", "mach", "das", "es", "ok", "okay", "jetzt", "ruhig"];

/// The answer to a yes or no question. One refusal is enough, but an approval must contain nothing
/// else, because "ja" also starts ordinary sentences: "Ja was macht das denn?"
pub fn answer(raw: &str) -> Option<bool> {
    let words = words(&fold(raw));
    if words.iter().any(|w| REFUSALS.contains(&w.as_str())) {
        return Some(false);
    }
    let known = |w: &String| APPROVALS.contains(&w.as_str()) || POLITE.contains(&w.as_str());
    (words.iter().any(|w| APPROVALS.contains(&w.as_str())) && words.iter().all(known)).then_some(true)
}

const COMMIT_WORDS: &[&str] = &[
    "senden", "absenden", "abschicken", "versenden", "veröffentlichen", "posten", "kommentieren", "kaufen", "bestellen",
    "bezahlen", "zahlen", "löschen", "entfernen", "überweisen", "spenden", "deinstallieren", "formatieren",
];

/// Whether a German control label sends, publishes, buys or deletes something. German puts the verb
/// last ("Nachricht senden", "Jetzt kostenpflichtig bestellen"), so the first and last words count.
pub fn is_consequential_label(label: &str) -> bool {
    let low = label.to_lowercase();
    // These reorder shapes in drawing apps.
    if low.contains("hintergrund") || low.contains("nach hinten") {
        return false;
    }
    let mut words = low.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty());
    let first = words.next();
    let last = words.next_back().or(first);
    first.is_some_and(|w| COMMIT_WORDS.contains(&w))
        || last.is_some_and(|w| COMMIT_WORDS.contains(&w))
        || matches!(low.trim(), "kauf abschließen" | "bestellung abschließen" | "kauf bestätigen" | "zahlung bestätigen")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn complete_commands_map_to_known_english_ones() {
        for (de, en) in [
            ("Stopp!", "stop"),
            ("Stopp, stopp!", "stop"),
            ("Hör auf.", "stop"),
            ("Abbrechen", "cancel"),
            ("Warte mal", "wait"),
            ("Vergiss es", "scratch that"),
            ("Öffne den Taschenrechner.", "open calculator"),
            ("Öffne bitte den Rechner", "open calculator"),
            ("Kannst du bitte YouTube öffnen", ""),
            ("Mach YouTube auf", "open youtube"),
            ("Mach mal bitte Spotify auf", "open spotify"),
            ("Ruf Gmail auf", "open gmail"),
            ("Starte Visual Studio Code", "open visual studio code"),
            ("Geh auf heise.de", "open heise.de"),
            ("Öffne die Einstellungen", "open settings"),
            ("Scroll runter", "scroll down"),
            ("Scrolle ein bisschen nach oben.", "scroll up a bit"),
            ("Scroll ganz nach unten", "scroll to the bottom"),
            ("Geh zurück", "go back"),
            ("Geh zurück zu YouTube", "go back to youtube"),
            ("Schließ den Tab", "close tab"),
            ("Schließe den Tab", "close tab"),
            ("Schliesse den Tab", "close tab"),
            ("Neuer Tab", "new tab"),
            ("Mach das rückgängig", "undo"),
            ("Mach lauter", "volume up"),
            ("Seite neu laden", "refresh page"),
        ] {
            assert_eq!(command(de).as_deref(), Some(en).filter(|e| !e.is_empty()), "{de}");
        }
    }

    #[test]
    fn everything_else_is_left_to_the_model() {
        for text in [
            "", "...", "stop", "Stop the music", "open calculator", "No", "Hör nicht auf", "Stopp die Musik",
            "Schließ den Tab nicht", "Schließe das Fenster", "Öffne das Dokument von gestern", "Öffne den Rechner nicht",
            "Öffne YouTube und such nach Katzen", "Öffne die Einstellungen von Chrome", "Mach das Licht auf",
            "Öffne https://example.com/Path", "Warte bis die Seite geladen ist", "Lösch die Datei",
        ] {
            assert_eq!(command(text), None, "{text}");
        }
    }

    #[test]
    fn openings_keep_the_rest_of_the_sentence() {
        for (de, en) in [
            ("Mach es größer.", "make it größer"),
            ("Und öffne YouTube", "and open youtube"),
            ("Und füge eine Tür hinzu", "and füge eine tür hinzu"),
            ("Nein, rot", "no, rot"),
            ("Eigentlich, nimm Chrome", "actually, nimm chrome"),
            ("Vergiss das, öffne Paint", "scratch that, öffne paint"),
            ("Und dann öffne die Post", "and then öffne die post"),
            ("Ändere Farbe", "change the farbe"),
        ] {
            assert_eq!(lead(de).as_deref(), Some(en), "{de}");
        }
        for text in ["Machete", "Undine", "also draw a tree", "So make it red", "Dann", "make it red"] {
            assert_eq!(lead(text), None, "{text}");
        }
    }

    #[test]
    fn incomplete_speech_waits_for_its_object() {
        for text in ["Öffne", "Zeichne ein", "Such nach", "Schreib mir"] {
            assert!(is_unfinished(text), "{text}");
        }
        for text in ["Zeichne ein Haus", "Stopp", "", "Search for me"] {
            assert!(!is_unfinished(text), "{text}");
        }
        assert!(may_continue("Öffne die Einstellungen") && !may_continue("Öffne den Rechner"));
        assert!(is_bare_verb("öffne") && is_bare_verb("Schließ") && !is_bare_verb("open"));
    }

    #[test]
    fn a_refusal_wins_and_an_approval_must_stand_alone() {
        for text in ["Nein", "Ja, nicht senden", "Mach das nicht", "Stopp", "Halt!", "Auf keinen Fall", "Okay, warte"] {
            assert_eq!(answer(text), Some(false), "{text}");
        }
        for text in ["Ja", "Ja, bitte.", "Ja, mach das", "Klar", "Okay ja", "Einverstanden"] {
            assert_eq!(answer(text), Some(true), "{text}");
        }
        for text in ["", "Ja was macht das denn?", "Bitte", "Mach das", "Yes", "Go ahead", "Stop asking"] {
            assert_eq!(answer(text), None, "{text}");
        }
    }

    #[test]
    fn german_buttons_that_send_buy_or_delete_are_recognised() {
        for label in [
            "Senden", "Nachricht senden", "Löschen", "LÖSCHEN", "Endgültig löschen", "🗑 Löschen", "Löschen…",
            "Jetzt kaufen", "Zahlungspflichtig bestellen", "Kauf abschließen", "Veröffentlichen", "Überweisen",
        ] {
            assert!(is_consequential_label(label), "{label}");
        }
        for label in ["Abbrechen", "In den Hintergrund senden", "Gesendet", "Einkaufen gehen", "Weiter", "", "Send", "Speichern"] {
            assert!(!is_consequential_label(label), "{label}");
        }
    }
}
