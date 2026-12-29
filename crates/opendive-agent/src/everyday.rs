//! Everyday requests that need no model: sound, windows, settings, timers, sums and the clock.
//!
//! Only whole phrases count. Whatever is worded differently goes to the model.

use chrono::{Datelike, Local, Timelike};
use opendive_core::german::fold;
use serde_json::{Value, json};

/// What the computer itself can do here. The rest only uses keys and web addresses.
const SYSTEM: bool = cfg!(any(windows, test));

pub(crate) type Action = (&'static str, Value);

fn plain(raw: &str) -> String {
    let words: Vec<String> = raw.split(|c: char| c.is_whitespace() || matches!(c, '-' | '‑'))
        .map(|w| fold(w.trim_matches(|c: char| !c.is_alphanumeric() && c != '%')))
        .filter(|w| !w.is_empty() && !matches!(w.as_str(), "bitte" | "please" | "doch" | "jetzt" | "gerade" | "eben" | "schnell" | "now"))
        .collect();
    let text = words.join(" ");
    let text = ["kannst du ", "konntest du ", "kannst du mir ", "can you ", "could you "].iter()
        .rev().find_map(|p| text.strip_prefix(p)).unwrap_or(&text);
    text.strip_prefix("mal ").unwrap_or(text).replace(" mal den ", " den ").replace(" mal die ", " die ").replace(" mal das ", " das ")
}

/// The original words after the first `skip` ones, with their spelling.
fn after(raw: &str, start: &str) -> Option<String> {
    let words: Vec<&str> = raw.split_whitespace().filter(|w| !matches!(fold(w).trim_matches(','), "bitte" | "please")).collect();
    let want: Vec<&str> = start.split(' ').collect();
    let hit = words.len() > want.len()
        && want.iter().zip(&words).all(|(a, b)| fold(b.trim_matches(|c: char| !c.is_alphanumeric())) == *a);
    hit.then(|| words[want.len()..].join(" ").trim_end_matches(['.', '!', '?']).trim().to_string()).filter(|r| !r.is_empty())
}

pub(crate) fn action(raw: &str) -> Option<Action> {
    let text = plain(raw);
    let text = text.as_str();
    keys(text).or_else(|| SYSTEM.then(|| system(text)).flatten()).or_else(|| web(raw)).or_else(|| answer(text))
}


fn keys(text: &str) -> Option<Action> {
    let combo = match text {
        "pause" | "pausiere" | "pausieren" | "play" | "spiel weiter" | "weiterspielen" | "musik weiter" | "musik pausieren" | "pausiere die musik"
        | "mach pause" | "halt die musik an" | "stopp die musik" | "stoppe die musik" | "musik aus" | "mach die musik aus" | "pause the music"
        | "pause music" | "resume" | "stop the music" => "media_play_pause",
        "vollbild" | "mach vollbild" | "vollbildmodus" | "vollbild an" | "vollbild aus" | "full screen" | "fullscreen" => "f11",
        "mach das groser" | "mach es groser" | "groser" | "make it bigger" => "ctrl++",
        "mach das kleiner" | "mach es kleiner" | "kleiner" | "make it smaller" => "ctrl+-",
        _ if !cfg!(any(windows, test)) => return None,
        "zeig den desktop" | "zeige den desktop" | "zeig mir den desktop" | "desktop anzeigen" | "minimiere alle fenster" | "minimiere alles"
        | "alle fenster minimieren" | "show the desktop" | "show desktop" | "minimize all windows" | "minimize everything" => "win+d",
        "mach einen screenshot" | "mach ein screenshot" | "mach einen bildschirmfoto" | "mach ein bildschirmfoto" | "screenshot"
        | "take a screenshot" => "win+printscreen",
        "mach einen ausschnitt" | "bildschirmausschnitt" | "screenshot vom ausschnitt" | "take a snippet" => "win+shift+s",
        "emoji" | "emojis" | "zeig emojis" | "offne die emojis" => "win+.",
        "zeig die zwischenablage" | "offne die zwischenablage" | "zwischenablage" | "clipboard history" => "win+v",
        "zeig alle fenster" | "zeige alle fenster" | "show all windows" => "win+tab",
        _ => return side(text).map(|keys| ("hotkey", json!({"keys": keys}))),
    };
    Some(("hotkey", json!({"keys": combo})))
}

/// "Schieb das Fenster nach links"
fn side(text: &str) -> Option<&'static str> {
    let rest = ["schieb das fenster ", "schiebe das fenster ", "mach das fenster ", "pack das fenster ", "setz das fenster ", "fenster ",
        "snap the window ", "snap window ", "move the window ", "put the window "].iter().find_map(|p| text.strip_prefix(p))?;
    match rest.trim_start_matches("nach ").trim_start_matches("auf die ").trim_start_matches("to the ").trim_start_matches("on the ") {
        "links" | "linke seite" | "linke halfte" | "left" => Some("win+left"),
        "rechts" | "rechte seite" | "rechte halfte" | "right" => Some("win+right"),
        _ => None,
    }
}

const SETTINGS: &[(&str, &[&str])] = &[
    ("network-wifi", &["wlan", "wifi", "wi fi"]), ("bluetooth", &["bluetooth"]), ("display", &["bildschirm", "anzeige", "display"]),
    ("sound", &["sound", "ton", "audio", "lautstarke"]), ("windowsupdate", &["update", "updates", "windows update"]),
    ("batterysaver", &["akku", "battery"]), ("notifications", &["benachrichtigungs", "benachrichtigungen", "notification", "notifications"]),
    ("appsfeatures", &["app", "apps"]), ("personalization-background", &["hintergrund", "hintergrundbild", "wallpaper", "background"]),
    ("defaultapps", &["standardapps", "standard apps", "default apps"]), ("network-vpn", &["vpn"]), ("printers", &["drucker", "printer"]),
    ("storagesense", &["speicher", "storage"]), ("dateandtime", &["datum", "uhrzeit", "date and time"]),
    ("easeofaccess", &["barrierefreiheits", "barrierefreiheit", "accessibility"]), ("privacy", &["datenschutz", "privacy"]),
    ("mousetouchpad", &["maus", "mouse", "touchpad"]), ("regionlanguage", &["sprach", "sprache", "language"]),
    ("nightlight", &["nachtmodus", "nachtlicht", "night light"]),
];

fn system(text: &str) -> Option<Action> {
    let run = |args| Some(("system", args));
    if let Some(rest) = ["offne die ", "offne das ", "offne den ", "offne ", "zeig die ", "zeig mir die ", "open the ", "open ", "geh in die ", "geh zu den "]
        .iter().find_map(|p| text.strip_prefix(p))
    {
        for end in [" einstellungen", "einstellungen", " settings"] {
            if let Some(page) = rest.strip_suffix(end).map(str::trim).and_then(|name| SETTINGS.iter().find(|(_, names)| names.contains(&name))) {
                return Some(("open_url", json!({"url": format!("ms-settings:{}", page.0)})));
            }
        }
        match rest {
            "papierkorb" | "recycle bin" | "trash" => return run(json!({"action": "recycle_bin"})),
            "task manager" | "taskmanager" => return Some(("hotkey", json!({"keys": "ctrl+shift+esc"}))),
            _ => {}
        }
    }
    match text {
        "sperr den computer" | "sperr den bildschirm" | "sperr den pc" | "sperr den laptop" | "sperre den computer" | "sperre den bildschirm"
        | "sperre den pc" | "sperre den laptop" | "computer sperren" | "bildschirm sperren" | "pc sperren" | "lock the computer" | "lock the screen"
        | "lock my computer" | "lock my pc" => return run(json!({"action": "lock"})),
        "mach den dunkelmodus an" | "schalte den dunkelmodus an" | "schalte den dunkelmodus ein" | "dunkelmodus an" | "dunkelmodus" | "dark mode"
        | "mach den hellen modus aus" | "turn on dark mode" | "dark mode on" | "wechsel in den dunkelmodus" => {
            return run(json!({"action": "theme", "dark": true}));
        }
        "mach den dunkelmodus aus" | "schalte den dunkelmodus aus" | "dunkelmodus aus" | "heller modus" | "mach den hellen modus an" | "light mode"
        | "turn off dark mode" | "turn on light mode" | "dark mode off" => return run(json!({"action": "theme", "dark": false})),
        "mach heller" | "mach den bildschirm heller" | "bildschirm heller" | "heller" | "brighter" | "make the screen brighter" => {
            return run(json!({"action": "brightness", "change": 20}));
        }
        "mach dunkler" | "mach den bildschirm dunkler" | "bildschirm dunkler" | "dunkler" | "dimmer" | "make the screen darker" => {
            return run(json!({"action": "brightness", "change": -20}));
        }
        "mute" | "stummschalten" | "stumm schalten" | "schalte stumm" | "stumm" | "ton aus" | "mach den ton aus" | "schalte den ton aus"
        | "mach stumm" | "mach es stumm" | "mute the sound" => return run(json!({"action": "mute", "on": true})),
        "unmute" | "ton an" | "mach den ton an" | "schalte den ton an" | "schalte den ton ein" | "mach den ton wieder an" | "unmute the sound" => {
            return run(json!({"action": "mute", "on": false}));
        }
        "timer abbrechen" | "brich den timer ab" | "losch den timer" | "losche den timer" | "stopp den timer" | "stoppe den timer"
        | "timer stoppen" | "cancel the timer" | "stop the timer" => return run(json!({"action": "timer", "cancel": true})),
        _ => {}
    }
    level(text).or_else(|| timer(text)).and_then(run)
}

fn number(word: &str) -> Option<f64> {
    let digits = word.trim_end_matches('%').replace(',', ".");
    if digits.starts_with(|c: char| c.is_ascii_digit()) {
        return digits.parse().ok();
    }
    const WORDS: &[(&str, f64)] = &[
        ("null", 0.), ("zero", 0.), ("ein", 1.), ("eine", 1.), ("einer", 1.), ("einen", 1.), ("one", 1.), ("a", 1.), ("zwei", 2.), ("two", 2.),
        ("drei", 3.), ("three", 3.), ("vier", 4.), ("four", 4.), ("funf", 5.), ("five", 5.), ("sechs", 6.), ("six", 6.), ("sieben", 7.),
        ("seven", 7.), ("acht", 8.), ("eight", 8.), ("neun", 9.), ("nine", 9.), ("zehn", 10.), ("ten", 10.), ("zwolf", 12.), ("twelve", 12.),
        ("funfzehn", 15.), ("fifteen", 15.), ("zwanzig", 20.), ("twenty", 20.), ("dreisig", 30.), ("thirty", 30.), ("vierzig", 40.),
        ("forty", 40.), ("funfzig", 50.), ("fifty", 50.), ("sechzig", 60.), ("sixty", 60.), ("siebzig", 70.), ("seventy", 70.),
        ("achtzig", 80.), ("eighty", 80.), ("neunzig", 90.), ("ninety", 90.), ("hundert", 100.), ("hundred", 100.),
    ];
    WORDS.iter().find(|(w, _)| *w == word).map(|(_, n)| *n)
}

/// "Stell die Lautstärke auf 30 Prozent"
fn level(text: &str) -> Option<Value> {
    let (what, rest) = [
        ("volume", "stell die lautstarke auf "), ("volume", "stelle die lautstarke auf "), ("volume", "mach die lautstarke auf "),
        ("volume", "setz die lautstarke auf "), ("volume", "lautstarke auf "), ("volume", "lautstarke "), ("volume", "set the volume to "),
        ("volume", "set volume to "), ("volume", "volume to "), ("volume", "volume "),
        ("brightness", "stell die helligkeit auf "), ("brightness", "stelle die helligkeit auf "), ("brightness", "mach die helligkeit auf "),
        ("brightness", "helligkeit auf "), ("brightness", "helligkeit "), ("brightness", "set the brightness to "), ("brightness", "set brightness to "),
    ].iter().find_map(|(what, p)| text.strip_prefix(p).map(|r| (*what, r)))?;
    let rest = rest.trim_end_matches(" prozent").trim_end_matches(" percent").trim_end_matches(" %");
    let level = match rest {
        "maximum" | "max" | "voll" | "full" => 100.,
        "die halfte" | "halb" | "half" => 50.,
        n => number(n)?,
    };
    (0. ..=100.).contains(&level).then(|| json!({"action": what, "level": level.round() as u64}))
}

fn unit(word: &str) -> Option<f64> {
    match word {
        "sekunde" | "sekunden" | "second" | "seconds" => Some(1.),
        "minute" | "minuten" | "minutes" => Some(60.),
        "stunde" | "stunden" | "hour" | "hours" => Some(3600.),
        _ => None,
    }
}

/// "Stell einen Timer auf 5 Minuten", "Erinner mich in 10 Minuten an die Pizza"
fn timer(text: &str) -> Option<Value> {
    let words: Vec<&str> = text.split(' ').collect();
    let at = words.iter().position(|w| unit(w).is_some()).filter(|&i| i > 0)?;
    let (mut start, mut seconds) = (at - 1, unit(words[at])?);
    match words[at - 1] {
        "halbe" | "halben" | "half" => {
            seconds /= 2.;
            if at >= 2 && matches!(words[at - 2], "einer" | "eine" | "a" | "ne") { start -= 1; }
        }
        n => seconds *= number(n)?,
    }
    let before = words[..start].join(" ");
    let rest = words[at + 1..].join(" ");
    let label = match before.as_str() {
        "stell einen timer auf" | "stelle einen timer auf" | "stell einen timer fur" | "stelle einen timer fur" | "stell mir einen timer auf"
        | "stell den timer auf" | "starte einen timer fur" | "starte einen timer mit" | "mach einen timer auf" | "mach einen timer fur"
        | "timer auf" | "timer fur" | "timer" | "set a timer for" | "timer for" | "start a timer for" => {
            if !rest.is_empty() { return None; }
            String::new()
        }
        "erinner mich in" | "erinnere mich in" | "remind me in" => {
            ["an die ", "an das ", "an den ", "an ", "about the ", "about ", "to "].iter().find_map(|p| rest.strip_prefix(p))?.to_string()
        }
        _ => return None,
    };
    (1. ..=86_400.).contains(&seconds).then(|| json!({"action": "timer", "seconds": seconds.round() as u64, "label": label}))
}

fn languages(name: &str) -> Option<&'static str> {
    Some(match name {
        "englisch" | "english" => "en", "deutsch" | "german" => "de", "spanisch" | "spanish" => "es", "franzosisch" | "french" => "fr",
        "italienisch" | "italian" => "it", "turkisch" | "turkish" => "tr", "portugiesisch" | "portuguese" => "pt", "polnisch" | "polish" => "pl",
        "russisch" | "russian" => "ru", "ukrainisch" | "ukrainian" => "uk", "niederlandisch" | "dutch" => "nl", "japanisch" | "japanese" => "ja",
        "chinesisch" | "chinese" => "zh-CN", "arabisch" | "arabic" => "ar", "koreanisch" | "korean" => "ko", "latein" | "latin" => "la",
        "griechisch" | "greek" => "el", "schwedisch" | "swedish" => "sv", _ => return None,
    })
}

fn web(raw: &str) -> Option<Action> {
    let encode = crate::local::encode_query_param;
    let page = |url: String| Some(("open_url", json!({"url": url})));
    let text = plain(raw);
    let new = match text.as_str() {
        "neue mail" | "neue e mail"  | "neue email" | "schreib eine neue mail" | "schreib eine neue e mail"
        | "new email" | "new mail" => Some("mailto:"),
        "neues dokument" | "neues google dokument" | "offne ein neues google dokument" | "offne ein neues dokument" | "new document"
        | "new google doc" => Some("https://docs.new"),
        "neue tabelle" | "neue google tabelle" | "offne eine neue tabelle" | "new spreadsheet" => Some("https://sheets.new"),
        "neue prasentation" | "offne eine neue prasentation" | "new presentation" => Some("https://slides.new"),
        "wie wird das wetter" | "wie ist das wetter" | "wetter" | "das wetter" | "zeig mir das wetter" | "how is the weather" | "weather"
        | "what's the weather" => return page(format!("https://www.google.com/search?q={}", if text.contains("weather") { "weather" } else { "wetter" })),
        _ => None,
    };
    if let Some(url) = new { return page(url.into()); }
    for (start, word) in [("wie wird das wetter", "wetter"), ("wie ist das wetter", "wetter"), ("wetter", "wetter"), ("weather", "weather"),
        ("how is the weather", "weather")]
    {
        if let Some(rest) = after(raw, start).filter(|r| r.split_whitespace().count() <= 5) {
            return page(format!("https://www.google.com/search?q={word}+{}", encode(&rest)));
        }
    }
    for start in ["route nach", "zeig mir den weg nach", "zeig mir die route nach", "zeig die route nach", "navigiere nach", "navigier nach",
        "wie komme ich nach", "directions to", "show me the way to", "navigate to"]
    {
        if let Some(place) = after(raw, start) {
            return page(format!("https://www.google.com/maps/dir/?api=1&destination={}", encode(&place)));
        }
    }
    for start in ["ubersetze", "ubersetz", "translate"] {
        let Some(rest) = after(raw, start) else { continue };
        let words: Vec<&str> = rest.split_whitespace().collect();
        let [text @ .., link, language] = words.as_slice() else { continue };
        if text.is_empty() || !matches!(fold(link).as_str(), "auf" | "ins" | "in" | "to" | "into") { continue; }
        // "Übersetze das …" means something on the screen.
        if matches!(fold(text[0]).as_str(), "das" | "die" | "den" | "diesen" | "diese" | "dieses" | "this" | "that" | "the" | "it") { continue; }
        let Some(code) = languages(&fold(language)) else { continue };
        return page(format!("https://translate.google.com/?sl=auto&tl={code}&op=translate&text={}", encode(&text.join(" "))));
    }
    for start in ["spiel mir", "spiele mir", "spiel", "spiele", "play"] {
        let Some(rest) = after(raw, start) else { continue };
        let folded = fold(&rest);
        for end in [" auf youtube", " bei youtube", " on youtube"] {
            if folded.ends_with(end) {
                let title: String = rest.chars().take(rest.chars().count() - end.chars().count()).collect();
                if title.trim().chars().count() >= 2 {
                    return Some(("play_video", json!({"query": title.trim()})));
                }
            }
        }
    }
    // "Öffne spiegel.de"
    for start in ["offne die seite", "offne", "geh auf", "gehe auf", "geh zu", "open", "go to"] {
        if let Some(host) = after(raw, start).filter(|h| is_host(h)) {
            return page(format!("https://{}", host.to_lowercase()));
        }
    }
    None
}

fn is_host(raw: &str) -> bool {
    let Some((name, end)) = raw.rsplit_once('.') else { return false };
    !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '.'))
        && matches!(end.to_lowercase().as_str(), "de" | "com" | "org" | "net" | "io" | "at" | "ch" | "eu" | "tv" | "app" | "dev" | "ai" | "co" | "info" | "me")
}

fn answer(text: &str) -> Option<Action> {
    let reply = |text: String| Some(("answer", json!({"text": text})));
    let now = Local::now();
    match text {
        "wie spat ist es" | "wie viel uhr ist es" | "wieviel uhr ist es" | "uhrzeit" => {
            return reply(format!("Es ist {}:{:02} Uhr.", now.hour(), now.minute()));
        }
        "what time is it" | "what's the time" | "whats the time" => return reply(format!("It is {}.", now.format("%H:%M"))),
        "welcher tag ist heute" | "welches datum ist heute" | "welches datum haben wir" | "welchen tag haben wir" | "der wievielte ist heute" => {
            const DAYS: [&str; 7] = ["Montag", "Dienstag", "Mittwoch", "Donnerstag", "Freitag", "Samstag", "Sonntag"];
            const MONTHS: [&str; 12] = ["Januar", "Februar", "März", "April", "Mai", "Juni", "Juli", "August", "September", "Oktober", "November", "Dezember"];
            return reply(format!("Heute ist {}, der {}. {} {}.", DAYS[now.weekday().num_days_from_monday() as usize], now.day(),
                MONTHS[now.month0() as usize], now.year()));
        }
        "what day is it" | "what's the date" | "what is the date" | "what day is it today" => return reply(format!("Today is {}.", now.format("%A, %B %-d, %Y"))),
        _ => {}
    }
    let (sum, german) = [("was ist ", true), ("was sind ", true), ("wie viel ist ", true), ("wieviel ist ", true), ("was macht ", true), ("rechne ", true), ("berechne ", true), ("calculate ", false),
        ("what is ", false), ("what's ", false), ("how much is ", false)].iter().find_map(|(p, g)| text.strip_prefix(p).map(|r| (r, *g)))?;
    let value = calculate(sum)?;
    let mut shown = format!("{}", (value * 1e6).round() / 1e6);
    if german { shown = shown.replace('.', ","); }
    reply(format!("{shown}"))
}

/// Numbers with plus, minus, times and divided by, and "15 Prozent von 80".
fn calculate(text: &str) -> Option<f64> {
    let words: Vec<&str> = text.split(' ').filter(|w| !matches!(*w, "gleich" | "equals")).collect();
    let mut at = 0;
    let mut sum = 0.;
    let mut sign = 1.;
    let mut operations = 0;
    loop {
        let mut product = factor(&words, &mut at, &mut operations)?;
        loop {
            match words.get(at).copied() {
                Some("mal" | "x" | "times") => { at += 1; product *= factor(&words, &mut at, &mut operations)?; }
                Some("durch" | "geteilt" | "divided") => {
                    at += 1;
                    if matches!(words.get(at), Some(&("durch" | "by"))) { at += 1; }
                    let by = factor(&words, &mut at, &mut operations)?;
                    if by == 0. { return None; }
                    product /= by;
                }
                _ => break,
            }
            operations += 1;
        }
        sum += sign * product;
        match words.get(at).copied() {
            Some("plus") => sign = 1.,
            Some("minus") => sign = -1.,
            None => break,
            _ => return None,
        }
        at += 1;
        operations += 1;
    }
    (operations > 0 && sum.is_finite()).then_some(sum)
}

fn factor(words: &[&str], at: &mut usize, operations: &mut usize) -> Option<f64> {
    let word = *words.get(*at)?;
    let value = number(word)?;
    *at += 1;
    let percent = word.ends_with('%') || matches!(words.get(*at), Some(&("prozent" | "percent" | "%")));
    if !percent { return Some(value); }
    if !word.ends_with('%') { *at += 1; }
    if !matches!(words.get(*at), Some(&("von" | "of"))) { return None; }
    *at += 1;
    *operations += 1;
    Some(value / 100. * factor(words, at, operations)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str) -> String {
        action(text).map_or("model".into(), |(tool, args)| format!("{tool} {args}"))
    }

    #[test]
    fn sound_windows_and_settings() {
        assert_eq!(run("Mach den Ton aus."), r#"system {"action":"mute","on":true}"#);
        assert_eq!(run("Kannst du bitte mal den Ton ausmachen"), "model");
        assert_eq!(run("Pause"), r#"hotkey {"keys":"media_play_pause"}"#);
        assert_eq!(run("Schieb das Fenster nach links"), r#"hotkey {"keys":"win+left"}"#);
        assert_eq!(run("Snap window right"), r#"hotkey {"keys":"win+right"}"#);
        assert_eq!(run("Stell die Lautstärke auf 30 Prozent"), r#"system {"action":"volume","level":30}"#);
        assert_eq!(run("Lautstärke auf fünfzig"), r#"system {"action":"volume","level":50}"#);
        assert_eq!(run("Stell die Lautstärke auf 300"), "model");
        assert_eq!(run("Öffne die WLAN-Einstellungen"), r#"open_url {"url":"ms-settings:network-wifi"}"#);
        assert_eq!(run("Öffne die Bluetooth Einstellungen"), r#"open_url {"url":"ms-settings:bluetooth"}"#);
        assert_eq!(run("Öffne die Bildschirmeinstellungen"), r#"open_url {"url":"ms-settings:display"}"#);
        assert_eq!(run("Mach bitte den Dunkelmodus an"), r#"system {"action":"theme","dark":true}"#);
        assert_eq!(run("Sperr den Computer"), r#"system {"action":"lock"}"#);
    }

    #[test]
    fn timers() {
        assert_eq!(run("Stell einen Timer auf 5 Minuten"), r#"system {"action":"timer","label":"","seconds":300}"#);
        assert_eq!(run("Timer für eine halbe Stunde"), r#"system {"action":"timer","label":"","seconds":1800}"#);
        assert_eq!(run("Erinnere mich in zehn Minuten an die Pizza"), r#"system {"action":"timer","label":"pizza","seconds":600}"#);
        assert_eq!(run("Stell einen Timer auf 5 Minuten und 20"), "model");
        assert_eq!(run("Wie viele Sekunden hat eine Stunde"), "model");
    }

    #[test]
    fn pages() {
        assert_eq!(run("Öffne spiegel.de"), r#"open_url {"url":"https://spiegel.de"}"#);
        assert_eq!(run("Öffne notizen.txt"), "model");
        assert_eq!(run("Wie wird das Wetter morgen in Köln?"), r#"open_url {"url":"https://www.google.com/search?q=wetter+morgen+in+K%C3%B6ln"}"#);
        assert_eq!(run("Route nach Hamburg"), r#"open_url {"url":"https://www.google.com/maps/dir/?api=1&destination=Hamburg"}"#);
        assert_eq!(run("Übersetze Guten Morgen auf Spanisch"),
            r#"open_url {"url":"https://translate.google.com/?sl=auto&tl=es&op=translate&text=Guten+Morgen"}"#);
        assert_eq!(run("Übersetze das auf Englisch"), "model");
        assert_eq!(run("Spiel Bohemian Rhapsody auf YouTube"), r#"play_video {"query":"Bohemian Rhapsody"}"#);
        assert_eq!(run("Spiel Queen"), "model");
        assert_eq!(run("Schreib eine Mail an Tom"), "model");
    }

    #[test]
    fn sums() {
        assert_eq!(run("Was ist 128 mal 46?"), r#"answer {"text":"5888"}"#);
        assert_eq!(run("Was ist 15 Prozent von 80"), r#"answer {"text":"12"}"#);
        assert_eq!(run("Wie viel ist 2 plus 3 mal 4"), r#"answer {"text":"14"}"#);
        assert_eq!(run("Was ist 10 geteilt durch 4"), r#"answer {"text":"2,5"}"#);
        assert_eq!(run("What is 20% of 50"), r#"answer {"text":"10"}"#);
        assert_eq!(run("Was ist 5 durch 0"), "model");
        assert_eq!(run("Was ist 42"), "model");
        assert_eq!(run("Was ist ein Atom"), "model");
        assert!(run("Wie spät ist es?").contains("Uhr"));
        assert!(run("Welcher Tag ist heute?").contains("Heute ist"));
    }
}
