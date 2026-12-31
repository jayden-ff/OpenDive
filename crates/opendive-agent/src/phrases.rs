//! Everyday commands in any word order: "Mach mal bitte den Dunkelmodus an", "Dunkelmodus an", "kannst du
//! den Dunkelmodus einschalten".
//!
//! A command names the words it needs and those it may have. If one word is left over, the model decides.

use crate::everyday::Action;
use opendive_core::german::fold;
use serde_json::json;

const WINDOWS: bool = cfg!(any(windows, test));

/// Never changes what is meant.
const SMALL: &[&str] = &[
    "der", "die", "das", "den", "dem", "des", "ein", "eine", "einen", "einem", "einer", "n", "ne", "nen", "mein", "meine", "meinen", "meinem", "meiner", "es",
    "the", "a", "an", "my", "it", "this", "diese", "diesen", "dieses", "diesem", "dieser", "aktuelle", "aktuellen", "current", "du", "you", "uns", "fur", "to",
    "von", "vom", "of", "am", "im", "in", "auf", "on", "mit", "with", "dich", "etwas", "ganze", "ganzen", "whole", "wurdest", "konntest", "kannst",
];
const DO: &str = "mach mache machen machst make do schalt schalte schalten schaltest stell stelle stellen turn switch set setz setze setzen wechsel wechsle wechseln gib geben tu tun aktivier aktiviere aktivieren activate";
const SHOW: &str = "offne offnen offnest open zeig zeige zeigen show geh gehe gehen go ruf rufe aufrufen mach mache aufmachen starte starten start launch anzeigen anschauen sehen see hin zu zum zur nach auf";
const ON: &str = "an ein on anmachen einschalten anschalten aktivieren aktivier aktiviere enable starten";
const OFF: &str = "aus off ausmachen ausschalten abschalten deaktivieren deaktivier deaktiviere disable weg beenden";
const DARK: &str = "dunkelmodus darkmode dunkelmodus dunklen_modus dunkler_modus dark_mode nachtdesign dunkles_design dark_theme";
const LIGHT: &str = "hellmodus lightmode hellen_modus heller_modus light_mode helles_design light_theme";
const WINDOW: &str = "fenster window programm app";
const SCREEN: &str = "bildschirm screen monitor display";
const DRAG: &str = "schieb schiebe schieben verschieb verschiebe verschieben pack packe zieh ziehe leg lege bring bringe mach mache setz setze move put snap send schick schicke";

/// Needed groups, words that may be there, keys. An underscore joins words that belong together.
const KEYS: &[(&[&str], &[&str], &str)] = &[
    // Editing
    (&["kopier kopiere kopieren copy"], &["text auswahl markierung markierte markierten selection that hier"], "ctrl+c"),
    (&["einfugen paste"], &["text hier zwischenablage inhalt here kopierte kopierten"], "ctrl+v"),
    (&["fug fuge", "ein"], &["text hier zwischenablage inhalt kopierte kopierten"], "ctrl+v"),
    (&["ausschneiden cut"], &["text auswahl markierung markierten"], "ctrl+x"),
    (&["markier markiere markieren select", "alles all everything ganzen_text ganze_seite"], &["text hier"], "ctrl+a"),
    (&["speicher speichere speichern abspeichern save"], &["ab datei dokument file document arbeit"], "ctrl+s"),
    (&["druck drucke drucken ausdrucken print"], &["seite dokument datei page document file"], "ctrl+p"),
    (&["druck drucke", "aus"], &["seite dokument datei"], "ctrl+p"),
    (&["druckdialog druckvorschau"], &[SHOW], "ctrl+p"),
    // The browser
    (&["neuer neuen neues new", "tab"], &[DO, SHOW], "ctrl+t"),
    (&["schlies schliese schliess schliesen schliessen close", "tab"], &[], "ctrl+w"),
    (&["geschlossenen geschlossener letzten_geschlossenen closed", "tab"], &[SHOW, "wieder wiederherstellen reopen zuletzt restore letzten last zuruck hol hole"], "ctrl+shift+t"),
    (&["nachster nachsten nachste next", "tab"], &[SHOW, DO, "wechseln springen spring springe"], "ctrl+tab"),
    (&["voriger vorigen vorheriger vorherigen previous", "tab"], &[SHOW, DO, "zuruck back"], "ctrl+shift+tab"),
    (&["ersten erster first", "tab"], &[SHOW, DO, "spring springe"], "ctrl+1"),
    (&["zweiten zweiter second", "tab"], &[SHOW, DO, "spring springe"], "ctrl+2"),
    (&["dritten dritter third", "tab"], &[SHOW, DO, "spring springe"], "ctrl+3"),
    (&["vierten vierter fourth", "tab"], &[SHOW, DO, "spring springe"], "ctrl+4"),
    (&["funften funfter fifth", "tab"], &[SHOW, DO, "spring springe"], "ctrl+5"),
    (&["ganz_letzten hintersten very_last", "tab"], &[SHOW, DO, "spring springe"], "ctrl+9"),
    (&["neu reload refresh aktualisier aktualisiere aktualisieren", "seite page webseite website tab"], &["lad lade laden"], "ctrl+r"),
    (&["verlauf browserverlauf chronik browser_verlauf history"], &[SHOW, "browser browsers"], "ctrl+h"),
    (&["download_liste downloadliste letzten_downloads recent_downloads"], &[SHOW, "browser"], "ctrl+j"),
    (&["lesezeichen bookmark favoriten", "speicher speichere speichern setz setze setzen hinzufugen hinzu fug fuge add save als zu"], &["seite page", "fug fuge hinzu hinzufugen as zu"], "ctrl+d"),
    (&["adresszeile adressleiste address_bar"], &[SHOW, "klick klicke klicken spring springe click"], "ctrl+l"),
    (&["seite page webseite", "durchsuche durchsuchen durchsuch"], &[], "ctrl+f"),
    // Size
    (&["groser vergroser vergrosere vergrosern bigger larger zoom_in reinzoomen naher_ran"], &[DO, "seite schrift text page alles inhalt"], "ctrl++"),
    (&["zoom zoome", "rein ran naher in"], &["naher weiter seite"], "ctrl++"),
    (&["kleiner verkleiner verkleinere verkleinern smaller zoom_out rauszoomen"], &[DO, "seite schrift text page alles inhalt"], "ctrl+-"),
    (&["zoom zoome", "raus out"], &["weiter seite"], "ctrl+-"),
    (&["normale_grose originalgrose normal_size 100_prozent_zoom zoom_normal"], &[DO, SHOW, "wieder"], "ctrl+0"),
    (&["vollbild vollbildmodus full_screen fullscreen"], &[DO, ON, OFF, "modus wieder verlasse verlassen leave exit enter geh gehe raus aus in"], "f11"),
    // Music
    (&["pausier pausiere pausieren pause"], &[DO, "musik music video song lied kurz wiedergabe spotify youtube"], "media_play_pause"),
    (&["musik music wiedergabe video song lied", "weiter fortsetzen resume continue stopp stoppe stoppen stop anhalten halt weiterspielen abspielen"], &["spiel spiele lass laufen an setz setze fort mach mache"], "media_play_pause"),
    (&["musik music", "aus off ausmachen ausschalten"], &["mach mache schalt schalte turn"], "media_play_pause"),
    (&["nachstes nachster nachsten nachste next", "lied song titel track musik stuck"], &["spiel spiele spring springe mach mache play zum skip abspielen"], "media_next"),
    (&["uberspring uberspringe uberspringen skip"], &["lied song titel track"], "media_next"),
    (&["lied song titel track", "weiter vor"], &["eins ein"], "media_next"),
    (&["voriges vorheriges vorheriger vorherigen letztes letzten previous last", "lied song titel track stuck"], &["spiel spiele spring springe mach mache play zum zuruck nochmal abspielen"], "media_prev"),
    (&["lied song titel track", "zuruck back"], &["eins ein spring springe geh gehe go"], "media_prev"),
];

/// Only on Windows.
const WINDOWS_KEYS: &[(&[&str], &[&str], &str)] = &[
    (&["desktop schreibtisch"], &["zeig zeige zeigen show anzeigen geh gehe go zum zu mir"], "win+d"),
    (&["minimier minimiere minimieren minimize", "alles alle everything all"], &["fenster windows programme apps"], "win+d"),
    (&["mach mache", "alle", "fenster programme", "klein zu_klein runter"], &[], "win+d"),
    (&["screenshot bildschirmfoto bildschirmaufnahme_foto screen_shot"], &["mach mache machen mach_mal take make erstell erstelle erstellen nimm auf bildschirm screen"], "win+printscreen"),
    (&["ausschnitt bildschirmausschnitt snippet teilscreenshot"], &["mach mache machen take screenshot erstell erstelle bildschirm bildschirms bereich foto"], "win+shift+s"),
    (&["screenshot", "bereich teil area"], &["mach mache machen take"], "win+shift+s"),
    (&["emoji emojis smileys smiley emoji_auswahl"], &[SHOW, "liste einfugen auswahl"], "win+."),
    (&["zwischenablage zwischenablageverlauf clipboard"], &[SHOW, "verlauf history"], "win+v"),
    (&["alle all offenen open", "fenster windows"], &["zeig zeige zeigen show anzeigen mir offenen", "ubersicht"], "win+tab"),
    (&["fensterubersicht taskansicht task_view aktive_anwendungen"], &[SHOW], "win+tab"),
    (&["anderen anderes andere nachstes nachsten vorherigen vorheriges letztes letzten other next previous last", WINDOW], &["wechsel wechsle wechseln switch geh gehe go zum zu ins zuruck back"], "alt+tab"),
    (&["wechsel wechsle switch", WINDOW], &["windows"], "alt+tab"),
    (&[WINDOW, "links linke linken left"], &[DRAG, "seite halfte side half nach rand bildschirm bildschirms"], "win+left"),
    (&[WINDOW, "rechts rechte rechten right"], &[DRAG, "seite halfte side half nach rand bildschirm bildschirms"], "win+right"),
    (&["anderen zweiten anderer nachsten other second next", SCREEN], &[DRAG, WINDOW, "zum ruber rubernehmen over hin nach"], "win+shift+right"),
    (&["fensterlayout fenster_anordnen fenster_anordnung snap_layout layouts"], &[SHOW], "win+z"),
    (&["neuer neuen new", "virtueller virtuellen virtual desktop", "desktop"], &[DO, SHOW, "erstell erstelle erstellen create"], "win+ctrl+d"),
    (&["neuer neuen new", "desktop"], &[DO, SHOW, "erstell erstelle erstellen create"], "win+ctrl+d"),
    (&["nachster nachsten next", "desktop"], &[SHOW, DO], "win+ctrl+right"),
    (&["voriger vorigen vorheriger vorherigen previous", "desktop"], &[SHOW, DO, "zuruck"], "win+ctrl+left"),
    (&["schnelleinstellungen quick_settings kontrollzentrum control_center"], &[SHOW], "win+a"),
    (&["benachrichtigungen mitteilungen benachrichtigungszentrale notifications mitteilungszentrale"], &["zeig zeige show offne open anzeigen mir"], "win+n"),
    (&["startmenu start_menu"], &[SHOW], "win"),
    (&["widgets"], &[SHOW], "win+w"),
    (&["windows_suche suchleiste windowssuche windows_search"], &[SHOW], "win+s"),
    (&["ausfuhren_dialog ausfuhren_fenster run_dialog"], &[SHOW], "win+r"),
    (&["bildschirm_projizieren bildschirm_erweitern bildschirm_duplizieren beamer projektor project_screen"], &[SHOW, "verbinde verbinden modus"], "win+p"),
    (&["bildschirmtastatur on_screen_keyboard"], &[SHOW, DO, ON], "win+ctrl+o"),
    (&["game_bar gamebar spieleleiste"], &[SHOW, "xbox"], "win+g"),
    (&["taskmanager task_manager"], &[SHOW], "ctrl+shift+esc"),
    (&["live_untertitel live_captions liveuntertitel"], &[SHOW, DO, ON, OFF], "win+ctrl+l"),
];

/// Pages of the Windows settings by what people call them. An underscore joins words.
const SETTINGS: &[(&str, &str)] = &[
    ("network-wifi", "wlan wifi wi_fi w_lan funknetz"), ("network-status", "netzwerk internet network lan"), ("network-vpn", "vpn"),
    ("network-airplanemode", "flugmodus flugzeugmodus airplane_mode airplane"), ("network-mobilehotspot", "hotspot mobiler_hotspot mobile_hotspot"),
    ("network-proxy", "proxy"), ("bluetooth", "bluetooth blue_tooth"), ("connecteddevices", "gerate devices"),
    ("display", "bildschirm anzeige display monitor bildschirmauflosung auflosung resolution skalierung"), ("nightlight", "nachtmodus nachtlicht night_light blaulichtfilter"),
    ("sound", "sound ton audio lautstarke mikrofon_lautstarke lautsprecher volume speaker"), ("windowsupdate", "update updates windows_update windows_updates"),
    ("batterysaver", "akku battery batterie energiesparmodus stromsparmodus"), ("powersleep", "energie energiespar strom ruhezustand power sleep standby"),
    ("notifications", "benachrichtigungs benachrichtigungen benachrichtigung notification notifications mitteilungs"), ("quiethours", "fokus nicht_storen focus do_not_disturb"),
    ("appsfeatures", "app apps installierte_apps programme programm installed_apps"), ("startupapps", "autostart startup startup_apps autostart_apps"),
    ("defaultapps", "standardapps standard_apps default_apps standardprogramme standardbrowser default_browser standard_browser"),
    ("personalization-background", "hintergrund hintergrundbild wallpaper background desktophintergrund"), ("personalization-colors", "farben farb farbe colors akzentfarbe"),
    ("lockscreen", "sperrbildschirm lock_screen"), ("themes", "design designs themes theme"), ("fonts", "schrift schriftarten schriftart fonts"),
    ("taskbar", "taskleiste taskleisten taskbar"), ("personalization", "personalisierung personalisierungs personalization"),
    ("printers", "drucker printer printers scanner"), ("mousetouchpad", "maus mouse mauszeiger zeiger"), ("devices-touchpad", "touchpad"),
    ("typing", "tastatur eingabe typing keyboard"), ("usb", "usb"), ("storagesense", "speicher storage speicherplatz festplatten festplatte"),
    ("multitasking", "multitasking"), ("clipboard", "zwischenablage zwischenablagen clipboard"), ("remotedesktop", "remotedesktop remote_desktop"),
    ("about", "system_info systeminfo info computer pc gerateinformationen"), ("dateandtime", "datum uhrzeit zeit datum_und_uhrzeit date time date_and_time"),
    ("regionlanguage", "sprach sprache sprachen language region"), ("speech", "spracheingabe spracherkennung speech"),
    ("yourinfo", "konto konten account accounts benutzerkonto benutzer profil"), ("signinoptions", "anmelde anmeldung anmeldeoptionen sign_in passwort pin"),
    ("easeofaccess", "barrierefreiheits barrierefreiheit accessibility"), ("easeofaccess-magnifier", "lupe bildschirmlupe magnifier"),
    ("easeofaccess-colorfilter", "farbfilter color_filter"), ("easeofaccess-closedcaptioning", "untertitel captions"), ("easeofaccess-narrator", "sprachausgabe narrator"),
    ("gaming-gamemode", "spiel spielmodus spiele gaming game_mode"), ("privacy", "datenschutz privacy"), ("privacy-microphone", "mikrofon mikro mic microphone"),
    ("privacy-webcam", "kamera webcam camera"), ("privacy-location", "standort location"), ("windowsdefender", "sicherheit sicherheits windows_sicherheit defender virenschutz security"),
    ("recovery", "wiederherstellung wiederherstellungs recovery zurucksetzen"), ("activation", "aktivierung aktivierungs activation"),
    ("troubleshoot", "problembehandlung problembehandlungs troubleshoot"), ("developers", "entwickler developer developers"),
];

/// What the words of a command mean on their own: articles and fillers are gone, compounds are split at hyphens.
fn words(raw: &str) -> Vec<String> {
    raw.split(|c: char| c.is_whitespace() || matches!(c, '-' | '‑'))
        .map(|w| fold(w.trim_matches(|c: char| !c.is_alphanumeric())))
        .filter(|w| !w.is_empty() && !crate::loose::is_idle(w)).collect()
}

fn takes(group: &str, words: &[String], used: &mut [bool]) -> bool {
    for option in group.split(' ') {
        let parts: Vec<&str> = option.split('_').collect();
        let hit = (0..(words.len() + 1).saturating_sub(parts.len()))
            .find(|&at| parts.iter().enumerate().all(|(n, p)| !used[at + n] && words[at + n] == *p));
        if let Some(at) = hit {
            used[at..at + parts.len()].fill(true);
            return true;
        }
    }
    false
}

fn matches(needs: &[&str], may: &[&str], words: &[String]) -> bool {
    let mut used = vec![false; words.len()];
    if !needs.iter().all(|group| takes(group, words, &mut used)) { return false; }
    words.iter().zip(&used).all(|(w, used)| *used || SMALL.contains(&w.as_str())
        || may.iter().any(|group| group.split([' ', '_']).any(|m| m == w)))
}

pub(crate) fn action(raw: &str) -> Option<Action> {
    let words = words(raw);
    if words.is_empty() || words.len() > 14 || words.iter().any(|w| crate::chain::NEGATIONS.contains(&w.as_str())) { return None; }
    if let Some(action) = video(&words).or_else(|| files(raw, &words)).or_else(|| tab(raw)) { return Some(action); }
    let find = |table: &[(&[&str], &[&str], &'static str)]| table.iter().find(|(needs, may, _)| matches(needs, may, &words)).map(|t| t.2);
    if let Some(keys) = pressed(&words) { return Some(("hotkey", json!({"keys": keys}))); }
    if WINDOWS {
        let system = |args| Some(("system", args));
        let is = |needs: &[&str], may: &[&str]| matches(needs, may, &words);
        if is(&[DARK], &[DO, ON, "design modus"]) || is(&[LIGHT, OFF], &[DO]) { return system(json!({"action": "theme", "dark": true})); }
        if is(&[LIGHT], &[DO, ON, "design modus"]) || is(&[DARK, OFF], &[DO]) { return system(json!({"action": "theme", "dark": false})); }
        if is(&["stumm stummschalten mute lautlos stumm_schalten"], &[DO, "ton sound pc computer laptop"]) || is(&["ton sound", OFF], &[DO, "pc computer laptops"]) {
            return system(json!({"action": "mute", "on": true}));
        }
        if is(&["ton sound", ON], &[DO]) || is(&["unmute stummschaltung_aufheben stummschaltung_aus lautlos_aus"], &[DO, "ton sound"]) {
            return system(json!({"action": "mute", "on": false}));
        }
        if is(&["heller brighter helligkeit_hoch helligkeit_erhohen helligkeit_hoher"], &[DO, SCREEN, "dreh drehe helligkeit erhohe"]) { return system(json!({"action": "brightness", "change": 20})); }
        if is(&["dunkler darker dimmer helligkeit_runter helligkeit_verringern helligkeit_senken dimm dimme"], &[DO, SCREEN, "dreh drehe helligkeit"]) { return system(json!({"action": "brightness", "change": -20})); }
        if is(&["sperr sperre sperren lock", "computer pc laptop rechner bildschirm screen windows"], &[]) { return system(json!({"action": "lock"})); }
        if is(&["papierkorb recycle_bin"], &[SHOW]) { return system(json!({"action": "recycle_bin"})); }
        if is(&["timer wecker stoppuhr", "abbrechen cancel losch losche loschen stopp stoppe stoppen stop beenden brich ausmachen aus"], &["ab mach mache"]) {
            return system(json!({"action": "timer", "cancel": true}));
        }
        if is(&["akku akkustand battery batterie"], &["wie viel habe hab ich noch voll ist prozent wieviel hat laptop how much do i have left is full stand level zeig what"]) {
            return system(json!({"action": "battery"}));
        }
        if let Some(url) = settings(&words) { return Some(("open_url", json!({"url": url}))); }
        if let Some(keys) = find(WINDOWS_KEYS) { return Some(("hotkey", json!({"keys": keys}))); }
    }
    if let Some(path) = folder(&words) { return Some(("open_path", json!({"path": path}))); }
    find(KEYS).map(|keys| ("hotkey", json!({"keys": if cfg!(target_os = "macos") { keys.replace("ctrl+", "cmd+") } else { keys.into() }})))
}

/// "Öffne die WLAN-Einstellungen", "zeig mir die Einstellungen für den Drucker", "Bluetoothmenü".
fn settings(words: &[String]) -> Option<String> {
    let mut split = Vec::new();
    for word in words {
        match ["einstellungen", "einstellung", "settings"].iter().find_map(|end| word.strip_suffix(end)) {
            Some(name) => { if !name.is_empty() { split.push(name.to_string()); } split.push("settings".into()); }
            None => split.push(word.clone()),
        }
    }
    SETTINGS.iter().find(|(_, names)| matches(&["settings", names], &[SHOW, "windows seite"], &split)).map(|(page, _)| format!("ms-settings:{page}"))
}

/// "Spul 30 Sekunden vor", "mach das Video schneller", "Untertitel an".
fn video(words: &[String]) -> Option<Action> {
    const IT: &str = "video clip film youtube folge wiedergabe";
    let go = |action: &str| Some(("video", json!({"action": action})));
    let is = |needs: &[&str], may: &[&str]| matches(needs, may, words);
    // How far, with the unit taken out.
    let mut rest = words.to_vec();
    let mut seconds = None;
    if let Some(at) = rest.iter().position(|w| matches!(w.as_str(), "sekunden" | "seconds" | "minute" | "minuten" | "minutes")).filter(|at| *at > 0) {
        seconds = Some(crate::everyday::number(&rest[at - 1])? * if rest[at].starts_with("min") { 60. } else { 1. });
        rest.drain(at - 1..=at);
    }
    for (action, needs) in [("back", ["spul spule spulen skip rewind spring springe geh gehe go", "zuruck back"]), ("forward", ["spul spule spulen skip spring springe geh gehe go", "vor weiter forward ahead vorwarts"])] {
        let spools = words.iter().any(|w| matches!(w.as_str(), "spul" | "spule" | "spulen" | "rewind"));
        if (seconds.is_some() || spools) && matches(&needs, &[IT, "nach stuck stuckchen"], &rest) {
            return Some(("video", json!({"action": action, "seconds": seconds.unwrap_or(10.)})));
        }
    }
    if is(&["vorspulen fast_forward"], &[IT]) { return go("forward"); }
    if is(&["zuruckspulen rewind"], &[IT]) { return go("back"); }
    if is(&["untertitel subtitles captions"], &[DO, ON, OFF, IT]) { return go("captions"); }
    if is(&["schneller faster", IT], &[DO, "lass laufen spiel spiele ab"]) { return go("faster"); }
    if is(&["langsamer slower", IT], &[DO, "lass laufen spiel spiele ab"]) { return go("slower"); }
    if is(&["vollbild gros full_screen fullscreen bildschirmfullend", IT], &[DO, SHOW, "modus"]) { return go("fullscreen"); }
    if is(&["nachstes nachste next", "video folge"], &[DO, SHOW, "spiel spiele play ab zum"]) { return go("next"); }
    if is(&["von_vorne neu neustarten from_the_start restart", IT], &[DO, "starte start spiel spiele play"]) { return go("restart"); }
    None
}

/// "Öffne den letzten Download", "mach einen neuen Ordner namens Schule auf dem Desktop".
fn files(raw: &str, words: &[String]) -> Option<Action> {
    if matches(&["letzten letzte letztes neuesten neueste neuestes zuletzt last latest newest", "download downloads heruntergeladene heruntergeladenen downloaded"], &[SHOW, "datei file"], words) {
        return Some(("file", json!({"action": "newest", "in": "Downloads"})));
    }
    if matches(&["letzten letzte neuesten neueste last latest newest", "screenshot screenshots bildschirmfoto"], &[SHOW], words) {
        return Some(("file", json!({"action": "newest", "in": "Pictures/Screenshots"})));
    }
    const NEW: &str = "neuer neuen new mach mache machen make erstell erstelle erstellen create leg lege anlegen";
    if matches(&[NEW, "ordner folder"], &[NEW, "an hier here"], words) { return Some(("file", json!({"action": "folder"}))); }
    let said: Vec<&str> = raw.split_whitespace().collect();
    let at = said.iter().position(|w| matches!(fold(w).as_str(), "namens" | "called" | "named"))?;
    let mut before = self::words(&said[..at].join(" "));
    let mut name: Vec<&str> = said[at + 1..].to_vec();
    const PLACES: [(&str, &str); 5] = [("auf dem desktop", "Desktop"), ("on the desktop", "Desktop"), ("in den dokumenten", "Documents"), ("in dokumente", "Documents"), ("in downloads", "Downloads")];
    // "Erstell in Downloads einen Ordner namens …"
    let first = PLACES.iter().find_map(|(words, place)| {
        let words: Vec<&str> = words.split(' ').collect();
        let from = before.windows(words.len()).position(|w| w == words)?;
        before.drain(from..from + words.len());
        Some((0, *place))
    });
    let place = PLACES.iter()
        .find_map(|(end, place)| {
            let end: Vec<&str> = end.split(' ').collect();
            let cut = name.len().checked_sub(end.len()).filter(|&n| n > 0)?;
            end.iter().zip(&name[cut..]).all(|(e, w)| fold(w.trim_matches(['.', '!'])) == *e).then_some((cut, *place))
        });
    if let Some((cut, _)) = place { name.truncate(cut); }
    if name.last().is_some_and(|w| matches!(fold(w).trim_matches('.'), "an" | "bitte")) { name.pop(); }
    let name = name.join(" ");
    let name = name.trim_matches(['.', '!', '"', '„', '“', ' ']);
    (matches(&[NEW, "ordner folder"], &[NEW, "an desktop"], &before) && !name.is_empty() && name.split(' ').count() <= 5)
        .then(|| ("file", json!({"action": "folder", "name": name, "in": place.or(first).map_or("Desktop", |p| p.1)})))
}

/// "Geh zum YouTube-Tab", "zeig mir den Tab mit Wikipedia".
fn tab(raw: &str) -> Option<Action> {
    let said: Vec<(&str, String)> = raw.split(|c: char| c.is_whitespace() || c == '-').map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|w| !w.is_empty()).map(|w| (w, fold(w))).filter(|w| !crate::loose::is_idle(&w.1) && !SMALL.contains(&w.1.as_str())).collect();
    let (verb, rest) = said.split_first()?;
    if !matches!(verb.1.as_str(), "geh" | "gehe" | "zeig" | "zeige" | "offne" | "wechsel" | "wechsle" | "spring" | "springe" | "go" | "switch" | "show") { return None; }
    let rest: Vec<_> = rest.iter().filter(|w| !matches!(w.1.as_str(), "zum" | "zu" | "zuruck" | "back" | "ins" | "wieder")).collect();
    let tab = rest.iter().position(|w| w.1 == "tab")?;
    if tab != 0 && tab != rest.len() - 1 { return None; }
    let name: Vec<&str> = rest.iter().filter(|w| w.1 != "tab").map(|w| w.0).collect();
    const VAGUE: &str = "neuen neuer new letzten letzte last ersten erste first zweiten second dritten third anderen other nachsten nachster next vorigen vorherigen previous geschlossenen closed linken rechten left right vierten funften";
    let vague = name.iter().any(|w| VAGUE.split(' ').any(|v| v == fold(w)));
    (!name.is_empty() && name.len() <= 3 && !vague).then(|| ("switch_tab", json!({"target": name.join(" ")})))
}

/// "Zeig mir meine Downloads"
fn folder(words: &[String]) -> Option<&'static str> {
    [("Downloads", "downloads download_ordner downloadordner heruntergeladenen_dateien heruntergeladene_dateien"), ("Documents", "dokumente eigene_dateien eigenen_dateien dokumentenordner dokumente_ordner documents"),
        ("Pictures", "bilder_ordner bilderordner fotos_ordner fotoordner pictures_folder meine_bilder meine_fotos"), ("Music", "musik_ordner musikordner music_folder"),
        ("Videos", "videos_ordner videoordner video_ordner videos_folder meine_videos"), ("Pictures/Screenshots", "screenshots screenshot_ordner screenshotordner")]
        .iter().find(|(_, names)| words.iter().any(|w| SHOW.split(' ').any(|s| s == w)) && matches(&[names], &[SHOW, "ordner folder"], words)).map(|(path, _)| *path)
}

/// "Drück Steuerung C", "drücke die Leertaste", "press alt tab".
fn pressed(words: &[String]) -> Option<String> {
    let rest = match words {
        [verb, rest @ ..] if matches!(verb.as_str(), "druck" | "drucke" | "press" | "hit") => rest,
        [rest @ .., verb] if verb == "drucken" => rest,
        _ => return None,
    };
    let (mut held, mut key) = (Vec::new(), None);
    let mut i = 0;
    while i < rest.len() {
        let word = rest[i].as_str();
        i += 1;
        if matches!(word, "die" | "den" | "das" | "taste" | "plus" | "und" | "and" | "the" | "key" | "auf" | "tastenkombination" | "gleichzeitig") { continue; }
        let modifier = match word {
            "strg" | "steuerung" | "control" | "ctrl" | "stg" => Some("ctrl"),
            "alt" => Some("alt"),
            "shift" | "umschalt" | "umschalttaste" | "hochstelltaste" => Some("shift"),
            "windows" | "win" | "windowstaste" => Some("win"),
            _ => None,
        };
        if key.is_some() { return None; }
        match modifier {
            Some(name) => held.push(name.to_string()),
            None => key = Some(key_name(word)?),
        }
    }
    let key = key.or_else(|| (held == ["win"]).then(|| "win".to_string()).inspect(|_| held.clear()))?;
    held.push(key);
    Some(held.join("+"))
}

fn key_name(word: &str) -> Option<String> {
    Some(match word {
        "enter" | "eingabe" | "eingabetaste" | "entertaste" | "return" => "enter", "escape" | "esc" | "escapetaste" => "escape",
        "tab" | "tabulator" | "tabtaste" => "tab", "leertaste" | "space" | "leerzeichen" | "spacebar" => "space", "backspace" | "rucktaste" | "loschtaste" => "backspace",
        "entf" | "entfernen" | "delete" | "entferntaste" => "delete", "pos1" | "home" => "home", "ende" | "end" => "end",
        "hoch" | "pfeiltaste_hoch" | "up" => "up", "runter" | "down" => "down", "links" | "left" => "left", "rechts" | "right" => "right",
        w if w.len() == 1 && w.chars().all(|c| c.is_ascii_alphanumeric()) => w,
        w if w.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()).is_some_and(|n| (1..=12).contains(&n)) => w,
        _ => return None,
    }.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str) -> String {
        action(text).map_or("model".into(), |(tool, args)| if matches!(tool, "video" | "file" | "switch_tab") { format!("{tool} {args}") } else { args["keys"].as_str().or(args["url"].as_str()).or(args["path"].as_str())
            .map_or_else(|| args.to_string(), str::to_string) })
    }

    #[test]
    fn videos_files_and_tabs() {
        for (text, wants) in [
            ("spul mal 30 Sekunden vor", r#"video {"action":"forward","seconds":30.0}"#), ("geh zwei Minuten zurück", r#"video {"action":"back","seconds":120.0}"#),
            ("spul ein Stück zurück", r#"video {"action":"back","seconds":10.0}"#), ("mach das Video schneller", r#"video {"action":"faster"}"#),
            ("mach bitte die Untertitel an", r#"video {"action":"captions"}"#), ("mach das Video groß", r#"video {"action":"fullscreen"}"#),
            ("öffne den letzten Download", r#"file {"action":"newest","in":"Downloads"}"#), ("mach einen neuen Ordner", r#"file {"action":"folder"}"#),
            ("erstell einen Ordner namens Mathe Klasse 10 auf dem Desktop", r#"file {"action":"folder","in":"Desktop","name":"Mathe Klasse 10"}"#),
            ("erstell in Downloads einen Ordner namens Mathe", r#"file {"action":"folder","in":"Downloads","name":"Mathe"}"#),
            ("geh zum YouTube-Tab", r#"switch_tab {"target":"YouTube"}"#), ("zeig mir den Tab mit Wikipedia", r#"switch_tab {"target":"Wikipedia"}"#),
            ("geh zurück", "model"), ("mach schneller", "model"), ("geh zum anderen Tab", "model"), ("spul zum Refrain vor", "model"),
            ("mach einen Ordner für jede Klasse", "model"), ("öffne die letzten Downloads von gestern", "model"),
        ] {
            assert_eq!(run(text), wants, "{text}");
        }
    }

    #[test]
    fn any_word_order() {
        for (text, wants) in [
            ("mach mal bitte den Dunkelmodus an", r#"{"action":"theme","dark":true}"#), ("Dunkelmodus einschalten", r#"{"action":"theme","dark":true}"#),
            ("kannst du den Dunkelmodus wieder ausschalten", r#"{"action":"theme","dark":false}"#), ("mach den Laptop stumm", r#"{"action":"mute","on":true}"#),
            ("mach den Bildschirm bitte etwas heller", r#"{"action":"brightness","change":20}"#), ("sperr mal den Rechner", r#"{"action":"lock"}"#),
            ("zeig mir die WLAN-Einstellungen", "ms-settings:network-wifi"), ("geh in die Einstellungen für Bluetooth", "ms-settings:bluetooth"),
            ("öffne die Druckereinstellungen", "ms-settings:printers"), ("open the taskbar settings", "ms-settings:taskbar"),
            ("schieb das Fenster auf den anderen Bildschirm", "win+shift+right"), ("pack das Fenster auf die linke Seite", "win+left"),
            ("wechsel das Fenster", "alt+tab"), ("zeig mir meine Downloads", "Downloads"), ("öffne den Screenshots Ordner", "Pictures/Screenshots"),
            ("drück Steuerung C", "ctrl+c"), ("drücke Alt und Tab", "alt+tab"), ("drück mal die Leertaste", "space"), ("drück F5", "f5"),
            ("kannst du das kopieren", "ctrl+c"), ("füg das hier ein", "ctrl+v"), ("druck die Seite aus", "ctrl+p"), ("geh zum dritten Tab", "ctrl+3"),
            ("mach einen neuen Tab auf", "ctrl+t"), ("speicher das ab", "ctrl+s"), ("überspring das Lied", "media_next"), ("nächster Song", "media_next"),
            ("mach die Musik aus", "media_play_pause"), ("öffne den Browserverlauf", "ctrl+h"), ("zoom ein bisschen näher ran", "ctrl++"),
            ("mach ein Screenshot vom Bildschirm", "win+printscreen"), ("zeig mir den Desktop", "win+d"), ("mach alle Fenster klein", "win+d"),
        ] {
            assert_eq!(run(text), wants, "{text}");
        }
    }

    #[test]
    fn one_word_too_many_is_for_the_model() {
        for text in [
            "mach den Dunkelmodus in Paint an", "kopier das Bild in den Ordner", "speicher das als PDF", "druck drei Seiten aus", "drück auf Senden",
            "mach das Bild größer als vorher", "mach den Ton nicht aus", "füg eine Tabelle ein", "schieb das Fenster nach oben links", "mach das Licht an",
            "öffne die Einstellungen von Chrome", "zeig mir die Nachrichten", "schneid das Video", "drück auf den Knopf", "screenshot an Tom schicken",
            "was ist ein Desktop", "lösch den Verlauf", "mach alles neu", "öffne die Datei", "mach das an", "mach aus", "auf der Seite",
        ] {
            assert_eq!(run(text), "model", "{text}");
        }
    }
}
