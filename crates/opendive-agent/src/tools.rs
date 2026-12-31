//! Finished tools that do in one step what would take many clicks: whole documents and work on files.

use anyhow::{Result, anyhow, bail, ensure};
use opendive_cursor::AppCatalog;
use serde_json::{Value, json};
use std::path::{Component, Path, PathBuf};

struct Section<'a> {
    heading: &'a str,
    text: &'a str,
    bullets: Vec<&'a str>,
    table: Vec<Vec<String>>,
}

fn sections(args: &Value) -> Vec<Section<'_>> {
    args["sections"].as_array().into_iter().flatten().map(|s| Section {
        heading: s["heading"].as_str().unwrap_or("").trim(),
        text: s["text"].as_str().or(s.as_str()).unwrap_or("").trim(),
        bullets: s["bullets"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::trim).filter(|b| !b.is_empty()).collect(),
        table: s["table"].as_array().into_iter().flatten().filter_map(Value::as_array)
            .map(|row| row.iter().map(|c| c.as_str().map_or_else(|| c.to_string(), str::to_string)).collect()).collect(),
    }).filter(|s| !(s.heading.is_empty() && s.text.is_empty() && s.bullets.is_empty() && s.table.is_empty())).collect()
}

fn escaped(text: &str) -> String {
    text.chars().filter(|c| *c >= ' ' || matches!(c, '\n' | '\t')).fold(String::new(), |mut out, c| {
        match c { '&' => out.push_str("&amp;"), '<' => out.push_str("&lt;"), '>' => out.push_str("&gt;"), '"' => out.push_str("&quot;"), c => out.push(c) }
        out
    })
}

/// Writes the document and returns where it is. Word gets a .docx, everyone else a page for the browser.
pub fn document(args: &Value, word: bool, folder: &Path) -> Result<PathBuf> {
    let title = args["title"].as_str().unwrap_or("").trim();
    let sections = sections(args);
    ensure!(!sections.is_empty(), "document needs 'sections' with text");
    let name = file_name(if title.is_empty() { "Document" } else { title });
    std::fs::create_dir_all(folder)?;
    let path = free_name(&folder.join(format!("{name}.{}", if word { "docx" } else { "html" })));
    std::fs::write(&path, if word { docx(title, &sections) } else { page(title, &sections).into_bytes() })?;
    Ok(path)
}

fn page(title: &str, sections: &[Section]) -> String {
    let mut body = format!("<h1>{}</h1>", escaped(title));
    for s in sections {
        if !s.heading.is_empty() { body += &format!("<h2>{}</h2>", escaped(s.heading)); }
        for p in s.text.split('\n').filter(|p| !p.trim().is_empty()) { body += &format!("<p>{}</p>", escaped(p.trim())); }
        if !s.bullets.is_empty() { body += &format!("<ul>{}</ul>", s.bullets.iter().map(|b| format!("<li>{}</li>", escaped(b))).collect::<String>()); }
        if !s.table.is_empty() {
            let row = |(n, row): (usize, &Vec<String>)| {
                let tag = if n == 0 { "th" } else { "td" };
                format!("<tr>{}</tr>", row.iter().map(|c| format!("<{tag}>{}</{tag}>", escaped(c))).collect::<String>())
            };
            body += &format!("<table>{}</table>", s.table.iter().enumerate().map(row).collect::<String>());
        }
    }
    format!("<!doctype html><meta charset=\"utf-8\"><title>{}</title><style>body{{font:17px/1.6 Calibri,'Segoe UI',sans-serif;max-width:44rem;margin:3rem auto;padding:0 1.5rem;color:#1c2529}}\
h1{{font-size:2.1rem;line-height:1.2}}h2{{font-size:1.35rem;margin-top:2rem}}table{{border-collapse:collapse;width:100%}}th,td{{border:1px solid #c5ccce;padding:.4rem .6rem;text-align:left}}\
th{{background:#eef1f1}}@media print{{body{{margin:0}}}}</style>{body}", escaped(title))
}

fn docx(title: &str, sections: &[Section]) -> Vec<u8> {
    let run = |text: &str| text.split('\n').map(|line| format!("<w:t xml:space=\"preserve\">{}</w:t>", escaped(line))).collect::<Vec<_>>().join("<w:br/>");
    let paragraph = |style: &str, text: &str| format!("<w:p><w:pPr><w:pStyle w:val=\"{style}\"/></w:pPr><w:r>{}</w:r></w:p>", run(text));
    let mut body = if title.is_empty() { String::new() } else { paragraph("Title", title) };
    for s in sections {
        if !s.heading.is_empty() { body += &paragraph("Heading1", s.heading); }
        for p in s.text.split("\n\n").flat_map(|p| p.split('\n')).filter(|p| !p.trim().is_empty()) { body += &paragraph("Normal", p.trim()); }
        for b in &s.bullets { body += &format!("<w:p><w:pPr><w:pStyle w:val=\"Point\"/></w:pPr><w:r><w:t>•</w:t><w:tab/>{}</w:r></w:p>", run(b)); }
        let width = s.table.iter().map(Vec::len).max().unwrap_or(0);
        if width > 0 {
            let each = 9000 / width;
            let line = ["top", "left", "bottom", "right", "insideH", "insideV"].iter()
                .map(|side| format!("<w:{side} w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"A0A8AA\"/>")).collect::<String>();
            body += &format!("<w:tbl><w:tblPr><w:tblW w:w=\"9000\" w:type=\"dxa\"/><w:tblBorders>{line}</w:tblBorders></w:tblPr><w:tblGrid>{}</w:tblGrid>",
                format!("<w:gridCol w:w=\"{each}\"/>").repeat(width));
            for (n, row) in s.table.iter().enumerate() {
                body += "<w:tr>";
                for i in 0..width {
                    let bold = if n == 0 { "<w:rPr><w:b/></w:rPr>" } else { "" };
                    body += &format!("<w:tc><w:tcPr><w:tcW w:w=\"{each}\" w:type=\"dxa\"/></w:tcPr><w:p><w:r>{bold}{}</w:r></w:p></w:tc>", run(row.get(i).map_or("", String::as_str)));
                }
                body += "</w:tr>";
            }
            body += "</w:tbl><w:p/>";
        }
    }
    const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
    const MAIN: &str = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"";
    const KIND: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml";
    const RELATION: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let style = |id: &str, name: &str, default: &str, paragraph: &str, run: &str| format!(
        "<w:style w:type=\"paragraph\"{default} w:styleId=\"{id}\"><w:name w:val=\"{name}\"/><w:pPr>{paragraph}</w:pPr><w:rPr>{run}</w:rPr></w:style>");
    let styles = format!("{HEAD}<w:styles {MAIN}><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii=\"Calibri\" w:hAnsi=\"Calibri\" w:cs=\"Calibri\"/><w:sz w:val=\"22\"/></w:rPr></w:rPrDefault></w:docDefaults>{}{}{}{}</w:styles>",
        style("Normal", "Normal", " w:default=\"1\"", "<w:spacing w:after=\"140\" w:line=\"276\" w:lineRule=\"auto\"/>", ""),
        style("Title", "Title", "", "<w:spacing w:after=\"240\"/>", "<w:b/><w:sz w:val=\"44\"/>"),
        style("Heading1", "heading 1", "", "<w:keepNext/><w:spacing w:before=\"320\" w:after=\"100\"/><w:outlineLvl w:val=\"0\"/>", "<w:b/><w:sz w:val=\"28\"/>"),
        style("Point", "List Bullet", "", "<w:tabs><w:tab w:val=\"left\" w:pos=\"360\"/></w:tabs><w:spacing w:after=\"80\"/><w:ind w:left=\"360\" w:hanging=\"360\"/>", ""));
    zip(&[
        ("[Content_Types].xml", format!("{HEAD}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/word/document.xml\" ContentType=\"{KIND}.document.main+xml\"/><Override PartName=\"/word/styles.xml\" ContentType=\"{KIND}.styles+xml\"/></Types>")),
        ("_rels/.rels", format!("{HEAD}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"{RELATION}/officeDocument\" Target=\"word/document.xml\"/></Relationships>")),
        ("word/_rels/document.xml.rels", format!("{HEAD}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"{RELATION}/styles\" Target=\"styles.xml\"/></Relationships>")),
        ("word/styles.xml", styles),
        ("word/document.xml", format!("{HEAD}<w:document {MAIN}><w:body>{body}<w:sectPr><w:pgSz w:w=\"11906\" w:h=\"16838\"/><w:pgMar w:top=\"1417\" w:right=\"1417\" w:bottom=\"1134\" w:left=\"1417\" w:header=\"708\" w:footer=\"708\" w:gutter=\"0\"/></w:sectPr></w:body></w:document>")),
    ])
}

/// A zip file without compression, which is all a .docx needs.
fn zip(files: &[(&str, String)]) -> Vec<u8> {
    let (mut out, mut index) = (Vec::new(), Vec::new());
    for (name, content) in files {
        let (at, size) = (out.len() as u32, content.len() as u32);
        let mut head = Vec::new();
        for n in [20u16, 0x0800, 0, 0, 0x21] { head.extend(n.to_le_bytes()); }
        for n in [crc32(content.as_bytes()), size, size] { head.extend(n.to_le_bytes()); }
        for n in [name.len() as u16, 0] { head.extend(n.to_le_bytes()); }
        out.extend(0x0403_4b50u32.to_le_bytes());
        out.extend(&head);
        out.extend(name.bytes().chain(content.bytes()));
        index.extend(0x0201_4b50u32.to_le_bytes());
        index.extend(20u16.to_le_bytes());
        index.extend(&head);
        index.extend([0u8; 10]);
        index.extend(at.to_le_bytes());
        index.extend(name.bytes());
    }
    let (start, count) = (out.len() as u32, files.len() as u16);
    out.extend(&index);
    out.extend(0x0605_4b50u32.to_le_bytes());
    for n in [0u16, 0, count, count] { out.extend(n.to_le_bytes()); }
    for n in [index.len() as u32, start] { out.extend(n.to_le_bytes()); }
    out.extend([0u8; 2]);
    out
}

fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0u32, |crc, b| (0..8).fold(crc ^ u32::from(*b), |c, _| if c & 1 == 1 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 }))
}

/// Without what Windows does not allow in a name.
fn file_name(raw: &str) -> String {
    let clean: String = raw.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { ' ' } else { c }).collect();
    let clean: String = clean.split_whitespace().collect::<Vec<_>>().join(" ").trim_matches(['.', ' ']).chars().take(80).collect();
    if clean.is_empty() { "Document".into() } else { clean }
}

/// "Brief.docx", then "Brief 2.docx". Nothing is ever overwritten.
fn free_name(path: &Path) -> PathBuf {
    let (stem, end) = (path.file_stem().unwrap_or_default().to_string_lossy(), path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default());
    (1..).map(|n| if n == 1 { path.to_path_buf() } else { path.with_file_name(format!("{stem} {n}{end}")) }).find(|p| !p.exists()).unwrap_or_else(|| path.into())
}

/// Files are only touched below the user's own folder. A name alone is looked for on the desktop, in downloads and in documents.
fn find(raw: &str, home: &Path) -> Result<PathBuf> {
    let raw = raw.trim().trim_matches('"');
    ensure!(!raw.is_empty(), "no file was named");
    let (first, rest) = raw.split_once(['/', '\\']).unwrap_or((raw, ""));
    let known = |name: &str| matches!(name.to_lowercase().as_str(), "desktop" | "downloads" | "documents" | "pictures" | "videos" | "music");
    let path = if known(first) && !rest.is_empty() { AppCatalog::resolve_known_path(first).join(rest) } else { AppCatalog::resolve_known_path(raw) };
    let path = if path.is_absolute() { path } else {
        ["desktop", "downloads", "documents", "pictures"].iter().map(|f| AppCatalog::resolve_known_path(f).join(raw)).find(|p| p.exists())
            .ok_or_else(|| anyhow!("there is no '{raw}' on the desktop, in downloads or documents. Use list_files first"))?
    };
    allowed(&path, home)?;
    ensure!(path.exists(), "'{}' does not exist", path.display());
    Ok(path)
}

fn allowed(path: &Path, home: &Path) -> Result<()> {
    let inside = path.strip_prefix(home).ok().filter(|rest| rest.components().all(|c| matches!(c, Component::Normal(_))));
    // Settings and keys of programs live in hidden folders and in AppData.
    let own = inside.and_then(|r| r.components().next()).is_some_and(|c| {
        let name = c.as_os_str().to_string_lossy().to_lowercase();
        !name.starts_with('.') && name != "appdata" && name != "library"
    });
    ensure!(own, "only files in the user's own folders can be changed");
    Ok(())
}

/// What `file` did, and the step that takes it back.
pub struct Changed {
    pub said: String,
    pub back: Option<Value>,
    /// Shown afterwards.
    pub open: Option<PathBuf>,
}

pub fn file(args: &Value, home: &Path) -> Result<Changed> {
    let text = |key: &str| args[key].as_str().unwrap_or("").trim();
    let show = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().to_string();
    match text("action") {
        "newest" => {
            let place = if text("in").is_empty() { "Downloads" } else { text("in") };
            let kind = text("kind").trim_start_matches('.').to_lowercase();
            let (_, files) = AppCatalog::list_files_sorted(Some(place), None, 80, true)?;
            let newest = files.iter().filter(|f| !f.is_dir).find(|f| {
                let end = f.name.rsplit('.').next().unwrap_or("").to_lowercase();
                !matches!(end.as_str(), "crdownload" | "part" | "tmp" | "ini") && (kind.is_empty() || end == kind)
            }).ok_or_else(|| anyhow!("there is no such file in {place}"))?;
            Ok(Changed { said: format!("Opened {}", newest.name), back: None, open: Some(PathBuf::from(&newest.path)) })
        }
        "folder" => {
            let place = AppCatalog::resolve_known_path(if text("in").is_empty() { "Desktop" } else { text("in") });
            let path = free_name(&place.join(file_name(if text("name").is_empty() { "New folder" } else { text("name") })));
            allowed(&path, home)?;
            std::fs::create_dir_all(&path)?;
            Ok(Changed { said: format!("Made the folder {} in {}", show(&path), show(&place)), back: Some(json!({"action": "remove_empty", "path": path})), open: None })
        }
        // Only to take back a new folder. It fails if something is in it by now.
        "remove_empty" => {
            let path = PathBuf::from(text("path"));
            allowed(&path, home)?;
            std::fs::remove_dir(&path)?;
            Ok(Changed { said: format!("Removed the empty folder {}", show(&path)), back: None, open: None })
        }
        "rename" => {
            let from = find(text("path"), home)?;
            let mut name = file_name(text("to"));
            // "Nenn sie Rechnung" does not change what kind of file it is.
            if let Some(end) = from.extension().filter(|_| from.is_file()).map(|e| e.to_string_lossy().to_string())
                && !name.to_lowercase().ends_with(&format!(".{}", end.to_lowercase())) { name = format!("{name}.{end}"); }
            let to = from.with_file_name(&name);
            ensure!(!to.exists(), "there is already a '{name}'");
            std::fs::rename(&from, &to)?;
            Ok(Changed { said: format!("Renamed {} to {name}", show(&from)), back: Some(json!({"action": "rename", "path": to, "to": show(&from)})), open: None })
        }
        action @ ("move" | "copy") => {
            let from: Vec<PathBuf> = match args["paths"].as_array() {
                Some(list) => list.iter().filter_map(Value::as_str).map(|p| find(p, home)).collect::<Result<_>>()?,
                None => vec![find(text("path"), home)?],
            };
            ensure!(!from.is_empty(), "no file was named");
            let to = AppCatalog::resolve_known_path(text("to"));
            let to = if to.is_absolute() { to } else { find(text("to"), home)? };
            ensure!(!text("to").is_empty() && to.is_dir(), "'{}' is not a folder. Make it first with action \"folder\"", text("to"));
            allowed(&to.join("x"), home)?;
            let mut moved = Vec::new();
            for path in &from {
                let target = free_name(&to.join(path.file_name().unwrap_or_default()));
                if action == "copy" {
                    ensure!(path.is_file(), "only files can be copied, '{}' is a folder", show(path));
                    std::fs::copy(path, &target)?;
                } else {
                    std::fs::rename(path, &target)?;
                    moved.push((path, target));
                }
            }
            let what = if from.len() == 1 { show(&from[0]) } else { format!("{} files", from.len()) };
            // They go back together only if they came from one folder and kept their names.
            let parent = from[0].parent().map(Path::to_path_buf);
            let back = (!moved.is_empty() && moved.iter().all(|(f, t)| f.parent() == parent.as_deref() && f.file_name() == t.file_name()))
                .then(|| json!({"action": "move", "paths": moved.iter().map(|m| &m.1).collect::<Vec<_>>(), "to": parent}));
            Ok(Changed { said: format!("{} {what} to {}", if action == "copy" { "Copied" } else { "Moved" }, show(&to)), back, open: None })
        }
        other => bail!("unknown file action '{other}' (newest, folder, rename, move, copy)"),
    }
}

/// How to take back the latest change to a file, until it is noted for "undo".
pub(crate) static BACK: parking_lot::Mutex<Option<Value>> = parking_lot::Mutex::new(None);

/// The keys YouTube listens to.
pub fn video_keys(args: &Value) -> Result<Vec<&'static str>> {
    let seconds = args["seconds"].as_f64().unwrap_or(10.).clamp(5., 600.);
    let jump = |far, near| {
        let steps = (seconds / 5.).round() as usize;
        let mut keys = vec![far; steps / 2];
        if steps % 2 == 1 { keys.push(near); }
        keys
    };
    Ok(match args["action"].as_str().unwrap_or("") {
        "forward" => jump("l", "right"),
        "back" => jump("j", "left"),
        "play_pause" => vec!["k"],
        "restart" => vec!["0"],
        "fullscreen" => vec!["f"],
        "theater" => vec!["t"],
        "captions" => vec!["c"],
        "mute" => vec!["m"],
        "faster" => vec![">"],
        "slower" => vec!["<"],
        "next" => vec!["shift+n"],
        other => bail!("unknown video action '{other}' (forward, back, play_pause, restart, fullscreen, captions, faster, slower, next)"),
    })
}

/// The button that plays what was searched for: "Play Coldplay", "Coldplay abspielen".
pub fn plays(name: &str, query: &str) -> bool {
    let fold = |s: &str| opendive_core::german::fold(s);
    let name = fold(name);
    let words: Vec<&str> = name.split(|c: char| !c.is_alphanumeric()).collect();
    let verb = words.iter().any(|w| matches!(*w, "play" | "abspielen" | "wiedergeben" | "wiedergabe" | "spielen"));
    verb && fold(query).split(|c: char| !c.is_alphanumeric()).any(|w| w.len() > 2 && words.contains(&w))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);
    impl Folder {
        fn new() -> Self {
            static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let path = std::env::temp_dir().join(format!("opendive-tools-{}-{}", std::process::id(), NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); }
    }

    fn essay() -> Value {
        json!({"title": "Der Eiffelturm: Steckbrief", "sections": [
            {"heading": "Überblick", "text": "Er steht in Paris & ist 330 m hoch.\nZweiter Absatz.", "bullets": ["Gebaut 1889", "Aus Eisen <echt>"]},
            {"heading": "Daten", "table": [["Höhe", "330 m"], ["Baujahr", 1889]]}]})
    }

    #[test]
    fn a_document_is_a_file_word_can_open() {
        let dir = Folder::new();
        let path = document(&essay(), true, &dir.0).unwrap();
        assert!(path.ends_with("Der Eiffelturm Steckbrief.docx"));
        assert_eq!(document(&essay(), true, &dir.0).unwrap().file_name().unwrap(), "Der Eiffelturm Steckbrief 2.docx");
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        if let Ok(out) = std::process::Command::new("python3").args(["-I", "-c",
            "import sys,zipfile,xml.dom.minidom as m\nz=zipfile.ZipFile(sys.argv[1])\nassert z.testzip() is None\nfor n in z.namelist(): m.parseString(z.read(n))\nprint(len(z.namelist()))"]).arg(&path).output() {
            assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "5", "{}", String::from_utf8_lossy(&out.stderr));
        }
        let html = std::fs::read_to_string(document(&essay(), false, &dir.0).unwrap()).unwrap();
        assert!(html.contains("<li>Aus Eisen &lt;echt&gt;</li>") && html.contains("<td>1889</td>"));
        assert!(document(&json!({"title": "x"}), true, &dir.0).is_err());
    }

    #[test]
    fn files_can_be_changed_and_changed_back() {
        let home = Folder::new();
        let docs = home.0.join("Documents");
        std::fs::create_dir_all(&docs).unwrap();
        let bill = docs.join("scan.pdf");
        std::fs::write(&bill, "x").unwrap();
        let run = |args: Value| file(&args, &home.0);
        let named = run(json!({"action": "rename", "path": bill, "to": "Rechnung"})).unwrap();
        assert!(docs.join("Rechnung.pdf").exists());
        run(named.back.unwrap()).unwrap();
        assert!(bill.exists());
        let folder = run(json!({"action": "folder", "name": "Steuer 2026", "in": docs})).unwrap();
        let moved = run(json!({"action": "move", "path": bill, "to": docs.join("Steuer 2026")})).unwrap();
        assert!(!bill.exists());
        assert!(run(folder.back.clone().unwrap()).is_err(), "a folder with something in it stays");
        run(moved.back.unwrap()).unwrap();
        run(folder.back.unwrap()).unwrap();
        assert!(bill.exists() && !docs.join("Steuer 2026").exists());
        // Never over something else, never outside.
        std::fs::write(docs.join("a.pdf"), "a").unwrap();
        assert!(run(json!({"action": "rename", "path": bill, "to": "a"})).is_err());
        assert!(run(json!({"action": "move", "path": bill, "to": "/"})).is_err());
        assert!(run(json!({"action": "folder", "name": "x", "in": home.0.join(".ssh")})).is_err());
        assert!(run(json!({"action": "folder", "name": "x", "in": home.0.join("Documents/../../y")})).is_err());
        assert!(run(json!({"action": "delete", "path": bill})).is_err());
    }

    #[test]
    fn videos_and_songs() {
        let keys = |args| video_keys(&args).unwrap();
        assert_eq!(keys(json!({"action": "forward", "seconds": 25})), ["l", "l", "right"]);
        assert_eq!(keys(json!({"action": "back"})), ["j"]);
        assert!(video_keys(&json!({"action": "explode"})).is_err());
        assert!(plays("Play Coldplay", "Coldplay") && plays("Yellow von Coldplay abspielen", "yellow"));
        assert!(!plays("Play", "Coldplay") && !plays("Coldplay", "Coldplay") && !plays("Play Queen", "Coldplay"));
    }
}
