"""Use real programs on a real Windows desktop through `opendive mcp`, and check the result on disk.

python scripts/desktop-test.py path/to/opendive.exe results
"""

import ctypes
import base64
import http.server
import json
import os
import re
import subprocess
import sys
import threading
import time
import traceback
import urllib.parse

OUT = os.path.abspath(sys.argv[2])
WORK = os.path.join(OUT, "work")
os.makedirs(WORK, exist_ok=True)
LOG = open(os.path.join(OUT, "log.txt"), "w", encoding="utf-8")


def say(*parts):
    text = " ".join(str(p) for p in parts)
    print(text.encode("ascii", "replace").decode(), flush=True)
    LOG.write(text + "\n")
    LOG.flush()


class Client:
    def __init__(self, exe):
        self.errors = open(os.path.join(OUT, "stderr.txt"), "w")
        self.process = subprocess.Popen([exe, "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                        stderr=self.errors, text=True, encoding="utf-8",
                                        env=dict(os.environ, RUST_LOG="warn,opendive_uia=debug"))
        self.last_id = self.shots = 0
        self.notes = []
        self.request("initialize", {})

    def request(self, method, params):
        self.last_id += 1
        self.process.stdin.write(json.dumps(dict(jsonrpc="2.0", id=self.last_id, method=method, params=params)) + "\n")
        self.process.stdin.flush()
        while not (line := self.process.stdout.readline()).startswith("{"):
            assert line, "OpenDive has ended"
            self.notes.append(line.strip())
        return json.loads(line)["result"]

    def call(self, name, args, title=""):
        start = time.perf_counter()
        result = self.request("tools/call", dict(name=name, arguments=args))
        took = (time.perf_counter() - start) * 1000
        text = ""
        for part in result["content"]:
            if part["type"] == "image":
                self.shots += 1
                ext = part["mimeType"].split("/")[-1]
                with open(os.path.join(OUT, f"{self.shots:02}-{title or name}.{ext}"), "wb") as f:
                    f.write(base64.b64decode(part["data"]))
            else:
                text += part["text"]
        say(f"--- {name} {title} {took:.0f} ms error={result['isError']}\n{text}\n")
        return took, text, result["isError"]

    def run(self, *steps, title=""):
        took, text, error = self.call("desktop_run", dict(steps=[dict(tool=t, args=a) for t, a in steps]), title)
        assert not error, text.split("SCREEN NOW")[0][-600:]
        return text

    def look(self, title):
        return self.call("desktop_observe", dict(screenshot=True), title)[1]


FORM = """<!doctype html><title>Order desk</title><h1>Order desk</h1>
<table><tr><th>Item<th>Price<th>Stock</tr><tr><td>Lamp<td>19.90<td>4</tr><tr><td>Chair<td>84.50<td>0</tr><tr><td>Desk<td>210.00<td>2</tr></table>
<form action=/order><label>Name <input name=who></label><br><label>Item <input name=item></label><br>
<label>Amount <input name=amount></label><br><label><input type=checkbox name=gift>Gift wrap</label><br>
<label>Note <textarea name=note></textarea></label><br><button>Place request</button></form>"""
ORDERS = []
VIDEO = """<!doctype html><title>Eiffel Tower - YouTube</title><h1>A film</h1>
<script>onkeydown = e => fetch('/key?' + encodeURIComponent(e.key))</script>"""
KEYS = []
GAME = """<!doctype html><title>Mental arithmetic</title><h1>Ready?</h1><form action=/order><button name=go value=1>Start the round</button></form>"""


class Pages(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        url = urllib.parse.urlparse(self.path)
        if url.path == "/order":
            ORDERS.append({k: v[0] for k, v in urllib.parse.parse_qs(url.query).items()})
            page = f"<!doctype html><title>Done</title><h1>Request number {4100 + len(ORDERS)}</h1>"
        elif url.path == "/key":
            KEYS.append(urllib.parse.unquote(url.query))
            page = ""
        elif url.path in ("/video", "/game"):
            page = VIDEO if url.path == "/video" else GAME
        elif url.path == "/page":
            page = f"<!doctype html><title>{urllib.parse.unquote(url.query)}</title><h1>{urllib.parse.unquote(url.query)}</h1>"
        else:
            page = FORM
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.end_headers()
        self.wfile.write(page.encode())

    def log_message(self, *args):
        pass


def read(path):
    with open(path, encoding="utf-8-sig") as f:
        return f.read()


def notepad(c):
    """Write a text with umlauts and save it through the save dialog, in one call."""
    path = os.path.join(WORK, "note.txt")
    c.run(("open_app", {"app": "notepad"}), ("type_text", {"text": "Grüße aus OpenDive\nZeile 2: äöüß €"}),
          ("hotkey", {"keys": "ctrl+s"}), ("type_text", {"text": path, "clear": True, "press_enter": True}), title="notepad")
    time.sleep(0.5)
    c.look("notepad-saved")
    assert read(path).split() == "Grüße aus OpenDive Zeile 2: äöüß €".split(), read(path)


def replace_text(c):
    """Use a menu and its dialog to replace a word."""
    c.run(("hotkey", {"keys": "ctrl+h"}), ("type_text", {"name": "Find what:", "text": "OpenDive", "clear": True}),
          ("type_text", {"name": "Replace with:", "text": "Berlin", "clear": True}), ("click", {"name": "Replace All"}),
          ("hotkey", {"keys": "escape"}), ("hotkey", {"keys": "ctrl+s"}), title="replace")
    time.sleep(0.5)
    c.look("replace")
    assert "Grüße aus Berlin" in read(os.path.join(WORK, "note.txt"))


ORDER = [("type_text", {"name": "Name", "text": "{{who}}"}), ("type_text", {"name": "Item", "text": "{{item}}"}),
         ("type_text", {"name": "Amount", "text": "{{amount}}"}), ("toggle", {"name": "Gift wrap"}),
         ("type_text", {"name": "Note", "text": "Bitte klingeln"}), ("click", {"name": "Place request"}),
         ("wait", {"wait_for": "Request number", "ms": 4000})]


def old_document(c):
    """Never type into a document that was already open, and stop when another program comes to the front."""
    path = os.path.join(WORK, "private.txt")
    with open(path, "w") as f:
        f.write("do not touch")
    for app in ("notepad",):
        _, text, error = c.call("desktop_run", dict(steps=[
            dict(tool="open_app", args=dict(app=app, args=path)), dict(tool="type_text", args=dict(text="Berlin"))]), "old-document")
        assert error and "content you have not seen" in text, text[:600]
    c.run(("hotkey", {"keys": "ctrl+n"}), ("type_text", {"text": "one"}), ("hotkey", {"keys": "enter"}), ("type_text", {"text": "two"}),
          ("hotkey", {"keys": "ctrl+home"}), ("hotkey", {"keys": "shift+end"}), ("hotkey", {"keys": "delete"}), title="new-document")
    # Another program takes the focus between two calls.
    subprocess.Popen(["mspaint"])
    for _ in range(40):
        time.sleep(0.5)
        # Asked from Windows itself, because OpenDive must not have seen Paint yet.
        title = ctypes.create_unicode_buffer(200)
        ctypes.windll.user32.GetWindowTextW(ctypes.windll.user32.GetForegroundWindow(), title, 200)
        if "Paint" in title.value:
            break
    time.sleep(0.5)
    _, text, error = c.call("desktop_run", dict(steps=[dict(tool="type_text", args=dict(text="Berlin"))]), "other-window")
    assert error and "in front now" in text, text[:600]
    assert read(path) == "do not touch"


def web_form(c):
    """Fill a web form in the browser with one call, send it, and save the steps as a shortcut."""
    c.run(("open_url", {"url": "http://127.0.0.1:8123/"}), ("wait", {"wait_for": "Order desk", "ms": 15000}), title="web-open")
    c.look("web")
    _, text, error = c.call("desktop_run", dict(steps=[dict(tool=t, args=a) for t, a in ORDER], save_as="Order",
                                                values=dict(who="Mia Schäfer", item="Lamp", amount="4")), "web-fill")
    c.look("web-done")
    assert not error and "Saved as" in text, text[:500]
    assert ORDERS[-1:] == [dict(who="Mia Schäfer", item="Lamp", amount="4", gift="on", note="Bitte klingeln")], ORDERS


def shortcut(c):
    """Replay the saved steps with other values, once through Claude's tool and once without any model."""
    c.run(("hotkey", {"keys": "alt+left"}), ("wait", {"wait_for": "Order desk", "ms": 4000}), title="shortcut-back")
    took, text, error = c.call("desktop_run", dict(shortcut="order", values=dict(who="Tom", item="Desk", amount="2")), "shortcut")
    assert not error, text[:500]
    assert ORDERS[-1]["who"] == "Tom" and ORDERS[-1]["amount"] == "2" and ORDERS[-1].get("gift") == "on", ORDERS
    c.run(("hotkey", {"keys": "alt+left"}), ("wait", {"wait_for": "Order desk", "ms": 4000}), title="shortcut-back")
    start = time.time()
    done = subprocess.run([sys.argv[1], "shortcut", "order", "who=Ida", "item=Chair", "amount=1"], capture_output=True, text=True,
                          encoding="utf-8", timeout=60)
    say(f"opendive shortcut: {time.time() - start:.2f} s\n{done.stdout}\n{done.stderr[-800:]}")
    assert done.returncode == 0 and ORDERS[-1]["who"] == "Ida", ORDERS


def two_programs(c):
    """Read a table in the browser, work with it, and save the result with Notepad."""
    c.run(("open_url", {"url": "http://127.0.0.1:8123/"}), ("wait", {"wait_for": "Order desk", "ms": 9000}), title="two-read")
    text = c.look("two-table")
    rows = {name: float(price) for name, price in re.findall(r'"(Lamp|Chair|Desk)"[\s\S]*?"(\d+\.\d\d)"', text)}
    assert rows == {"Lamp": 19.9, "Chair": 84.5, "Desk": 210.0}, rows
    path = os.path.join(WORK, "total.csv")
    c.run(("open_app", {"app": "notepad"}), ("hotkey", {"keys": "ctrl+n"}),
          ("type_text", {"text": f"total;{sum(rows.values()):.2f}"}), ("hotkey", {"keys": "ctrl+shift+s"}),
          ("type_text", {"text": path, "clear": True, "press_enter": True}), title="two-write")
    time.sleep(0.5)
    c.look("two-saved")
    assert "total;314.40" in read(path)


def explorer(c):
    """Make a folder and rename a file in Explorer."""
    c.run(("open_path", {"path": WORK}), ("wait", {"wait_for": "note", "ms": 9000}), title="explorer-open")
    c.look("explorer")
    c.run(("hotkey", {"keys": "ctrl+shift+n"}), ("wait", {"wait_for": "New folder", "ms": 3000}),
          ("type_text", {"text": "Rechnungen 2026", "press_enter": True}), title="explorer-folder")
    c.run(("click", {"name": "note"}), ("hotkey", {"keys": "f2"}), ("type_text", {"text": "Notiz", "press_enter": True}),
          title="explorer-rename")
    time.sleep(0.5)
    c.look("explorer-done")
    files = os.listdir(WORK)
    assert os.path.isdir(os.path.join(WORK, "Rechnungen 2026")) and "Notiz.txt" in files, files


def paint(c):
    c.run(("open_app", {"app": "paint"}), title="paint-open")
    time.sleep(2)
    c.look("paint")
    c.run(("draw_strokes", {"shapes": [{"type": "circle", "cx": 450, "cy": 420, "rx": 90, "ry": 90},
                                        {"type": "star", "cx": 700, "cy": 420, "r_outer": 90, "r_inner": 40, "tips": 5}]}),
          title="paint-draw")
    c.look("paint-drawn")


PICTURE = """<svg viewBox="0 0 1152 648"><rect width="1152" height="648" fill="#eaf4ff"/><circle cx="950" cy="120" r="60" fill="#ffd43b"/>
<rect y="480" width="1152" height="168" fill="#8ce99a"/><rect x="380" y="280" width="320" height="220" fill="#ffc078" stroke="#000" stroke-width="4"/>
<path d="M350 290 540 150 730 290z" fill="#e03131" stroke="#000" stroke-width="4"/><text x="420" y="600" font-size="48">Our house</text></svg>"""


def finished_content(c):
    """A picture in Paint and a whiteboard in Excalidraw go in with one step each. Look at the screenshots."""
    c.run(("open_app", {"app": "paint"}), title="picture-open")
    time.sleep(3)
    for name in ("picture", "picture-again"):
        c.run(("picture", {"svg": PICTURE, "clear": name != "picture"}), title=name)
        c.look(name)
    c.run(("open_url", {"url": "https://excalidraw.com/"}), title="board-open")
    time.sleep(8)
    cards = [{"heading": str(1931 + 20 * i), "text": "Die Schule bekommt ein neues Haus mit Bibliothek. " * (i % 3 + 1)} for i in range(5)]
    for layout in ("timeline", "mindmap"):
        c.run(("whiteboard", {"title": "100 Jahre Schule", "layout": layout, "cards": cards, "clear": True}), title=f"board-{layout}")
        time.sleep(1)
        c.look(f"board-{layout}")


def speak(sentence, *extra):
    done = subprocess.run([sys.argv[1], "speak", sentence, *extra], capture_output=True, text=True, encoding="utf-8", timeout=400)
    say(f"--- speak: {sentence}\n{done.stdout}\n{done.stderr[-600:]}")
    assert done.returncode == 0, done.stdout[-500:] + done.stderr[-300:]
    return done.stdout


def spoken_sum(c):
    """Two programs' worth of work from one spoken sentence, with no model."""
    out = speak("Öffne den Rechner und rechne 128 mal 46")
    assert "while speaking" in out, out
    time.sleep(0.5)
    text = c.look("spoken-sum")
    assert re.search(r"5[.,\s]?888", text), text[:900]


def typed_in_app(c):
    """A task typed into OpenDive's own window. That window is in front, so the calculator has to be brought there."""
    user = ctypes.windll.user32
    user.SetProcessDPIAware()

    def click(x, y):
        user.SetCursorPos(x, y)
        time.sleep(0.1)
        user.mouse_event(2, 0, 0, 0, 0)
        user.mouse_event(4, 0, 0, 0, 0)

    def keys(*codes):
        for k in codes:
            user.keybd_event(k, 0, 0, 0)
        for k in reversed(codes):
            user.keybd_event(k, 0, 2, 0)

    app = subprocess.Popen([sys.argv[1]], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        time.sleep(12)
        window = user.FindWindowW(None, "OpenDive")
        assert window, windows()
        user.SetWindowPos(window, 0, 0, 40, 1020, 670, 0)
        user.SetForegroundWindow(window)
        time.sleep(2)
        click(920, 676)  # Skip setup
        time.sleep(2.5)
        subprocess.run(["powershell", "-NoProfile", "-Command", "Set-Clipboard -Value 'Open the calculator and calculate 128 times 46'"])
        user.SetForegroundWindow(window)
        click(500, 577)
        time.sleep(0.4)
        keys(0x11, 0x56)
        time.sleep(0.4)
        keys(0x0D)
        time.sleep(7)
        text = c.look("typed-in-app")
        if not re.search(r"5[.,\s]?888", text):
            say(read(os.path.join(os.environ["APPDATA"], "OpenDive", "logs", "latest-trace.md"))[-7000:])
            raise AssertionError(text[:900])
    finally:
        app.kill()


def spoken_note(c):
    """Dictate into Notepad. The document that is already open must stay as it is."""
    path = os.path.join(WORK, "private.txt")
    with open(path, "w") as f:
        f.write("do not touch")
    subprocess.Popen(["notepad", path])
    time.sleep(2)
    out = speak("Öffne den Editor und schreib Schöne Grüße aus Berlin")
    assert "while speaking" in out, out
    text = c.look("spoken-note")
    assert "Schöne Grüße aus Berlin" in text and "do not touch" not in text, text[:900]
    assert read(path) == "do not touch"


def spoken_web(c):
    """Open a site, search it and scroll, while the sentence goes on."""
    out = speak("Öffne Wikipedia und such nach Berlin und dann scroll runter")
    assert out.count("while speaking") >= 2, out
    time.sleep(1)
    text = c.look("spoken-web")
    assert "Berlin" in text, text[:900]


def with_stand_in(*args):
    """Speak with a stand-in for Claude Code."""
    folder = os.path.join(OUT, "claude")
    os.makedirs(folder, exist_ok=True)
    script = os.path.join(os.path.dirname(os.path.abspath(__file__)), "mock-claude.py")
    with open(os.path.join(folder, "claude.cmd"), "w") as f:
        f.write(f'@"{sys.executable}" -u "{script}"\n')
    path, os.environ["PATH"] = os.environ["PATH"], folder + os.pathsep + os.environ["PATH"]
    try:
        return speak(*args, "--provider", "claude", "--model", "auto")
    finally:
        os.environ["PATH"] = path


def ahead(c):
    """A task only a model can plan. Its first part must be done before the sentence is over."""
    out = with_stand_in("Finde heraus wie hoch der Eiffelturm ist und zeig mir dann Hotels in der Nähe")
    assert "while speaking" in out and "hotels+eiffelturm" in out and "330 m" in out, out
    c.look("ahead")


TOWER = "Geh auf Chrome, suche nach Infos zum Eiffelturm und öffne Paint, male ihn und mache einen Steckbrief von ihm"


def starts(out):
    """When each thing was opened, and when the speech ended."""
    end = int(re.search(r"Speech ended after (\d+) ms", out)[1])
    return end, [(int(ms), args) for ms, args in re.findall(r"^ *(\d+) ms  \S+ · open_\w+  (.*)$", out, re.M)]


def loose(c):
    """What can be opened is opened while a long loose sentence goes on, part by part."""
    for says, wants in (
        (TOWER, ("eiffelturm", "paint")),
        ("Ja also ich hätte gern dass du mir erst mal YouTube aufmachst und danach suchst du bitte nach Rezepten für Lasagne "
         "und dann schreibst du mir einen Steckbrief im Editor über alles was du gefunden hast", ("youtube.com/", "lasagne", "notepad")),
        ("Kannst du mir bitte mal Infos zum Brandenburger Tor raussuchen und dann noch Wikipedia aufmachen und mir danach einen Steckbrief schreiben",
         ("brandenburger", "wikipedia")),
    ):
        out = with_stand_in(says)
        end, opened = starts(out)
        for want in wants:
            assert any(want in args.lower() and ms < end for ms, args in opened), (want, end, out)
        time.sleep(1)
    c.look("loose")


def parts(c):
    """The model works on each part of a long sentence as soon as the next one begins."""
    out = with_stand_in("Geh auf Chrome, suche nach Infos zum Eiffelturm und öffne Paint, male ihn und mache einen Steckbrief im Editor von ihm "
                        "und geh dann auf Wikipedia und such nach Paris")
    c.look("parts")
    end = starts(out)[0]
    at = {tool: int(ms) for ms, tool in re.findall(r"^ *(\d+) ms .*?(draw_strokes|type_text|wikipedia)", out, re.M)}
    # The profile is typed about at the end of the sentence, a slow computer needs a moment longer.
    assert at.get("draw_strokes", end) < end and at.get("type_text", end + 1500) < end + 1500 and "wikipedia" in at, (end, at, out)


def free_words(c):
    """The next part begins in words no list knows, so the model says where."""
    out = with_stand_in("Öffne Paint und male ihn ach und so nen Steckbrief im Editor fände ich auch ziemlich cool, vielleicht mit der Höhe und dem Ort")
    c.look("free-words")
    end = starts(out)[0]
    at = {tool: int(ms) for ms, tool in re.findall(r"^ *(\d+) ms .*?(draw_strokes|type_text)", out, re.M)}
    assert at.get("draw_strokes", end) < end and "type_text" in at, (end, at, out)


def closing(c):
    """Windows are closed by loose words and without a model, the first one while the sentence goes on."""
    def there(name):
        return [w["title"] for w in windows() if name in w["title"]]
    # Earlier tests leave their own Paint windows open, and "close Paint" closes one of them.
    for program in ("mspaint.exe", "CalculatorApp.exe"):
        subprocess.run(["taskkill", "/F", "/IM", program], capture_output=True)
    time.sleep(1)
    speak("Öffne Paint und öffne den Rechner")
    time.sleep(2)
    assert there("Paint") and there("Calculator"), windows()
    out = speak("Okay super, mach jetzt bitte mal Paint zu und äh schließ auch den Rechner")
    time.sleep(1.5)
    c.look("closing")
    assert "while speaking" in out and not there("Paint") and not there("Calculator"), (out, windows())
    assert "is not open" in speak("Mach Paint zu"), windows()


def tabs(c):
    """The open tabs are read in Chrome and Edge, and all of one site are closed at once."""
    subprocess.run(["taskkill", "/F", "/IM", "msedge.exe"], capture_output=True)
    for name, folder in (("chrome", "Google\\Chrome"), ("msedge", "Microsoft\\Edge")):
        subprocess.run(["taskkill", "/F", "/IM", f"{name}.exe"], capture_output=True)
        time.sleep(1)
        exe = next(p for p in (os.path.join(os.environ[v], folder, "Application", f"{name}.exe") for v in ("ProgramFiles", "ProgramFiles(x86)")) if os.path.exists(p))
        titles = ["Katzen - YouTube", "Wetter morgen", "Musik - YouTube", "Rezepte", "Hunde - YouTube"]
        subprocess.Popen([exe, "--no-first-run", "--no-default-browser-check", f"--user-data-dir={WORK}\\{name}", "--start-maximized",
                          *(f"http://127.0.0.1:8123/page?{urllib.parse.quote(t)}" for t in titles)])
        time.sleep(5)
        open_tabs = lambda title: re.findall(r"^TABS: (.*)$", c.look(title), re.M)
        before = open_tabs(f"tabs-{name}")
        say(*[line for line in c.notes if "browser tabs" in line][-2:])
        assert before and all(t in before[0] for t in titles), (name, before)
        out = speak("Schließ alle YouTube-Tabs")
        after = open_tabs(f"tabs-{name}-closed")
        assert after and "YouTube" not in after[0] and "Wetter" in after[0] and "Rezepte" in after[0], (name, after, out)
        assert "Rezepte" in speak("Schließ den Tab mit Rezepte"), name
        after = open_tabs(f"tabs-{name}-one")
        assert "Rezepte" not in after[0] and "Wetter" in after[0], (name, after)
        subprocess.run(["taskkill", "/F", "/IM", f"{name}.exe"], capture_output=True)


def stays_visible(c):
    """Going to another window leaves all of them visible, also when OpenDive is ended in the middle of it."""
    subprocess.run(["taskkill", "/F", "/IM", "chrome.exe"], capture_output=True)
    time.sleep(1)
    exe = next(p for p in (os.path.join(os.environ[v], "Google\\Chrome\\Application\\chrome.exe") for v in ("ProgramFiles", "ProgramFiles(x86)")) if os.path.exists(p))
    for folder, title in (("first", "Stundenplan"), ("second", "Tafel")):
        subprocess.Popen([exe, "--no-first-run", "--no-default-browser-check", f"--user-data-dir={WORK}\\{folder}", "--start-maximized",
                          f"http://127.0.0.1:8123/page?{title}"])
        time.sleep(5)
    seen = lambda: sorted(t for t in ("Stundenplan", "Tafel") if any(t in w["title"] for w in windows()))
    assert seen() == ["Stundenplan", "Tafel"], windows()
    for target in ("Stundenplan", "Tafel"):
        c.run(("switch_tab", {"target": target}), title=f"visible-{target}")
        assert seen() == ["Stundenplan", "Tafel"], (target, windows())
    for wait in (0.6, 1.2, 2, 3):
        for target in ("Stundenplan", "Tafel"):
            run = subprocess.Popen([sys.argv[1], "speak", f"Geh zurück zu {target}"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            time.sleep(wait)
            subprocess.run(["taskkill", "/PID", str(run.pid), "/T", "/F"], capture_output=True)
            time.sleep(0.5)
            assert seen() == ["Stundenplan", "Tafel"], (wait, target, windows())
    # A script or a shortcut can start OpenDive hidden. That must not spread to the windows it uses.
    hidden = subprocess.STARTUPINFO(dwFlags=subprocess.STARTF_USESHOWWINDOW, wShowWindow=subprocess.SW_HIDE)
    for target in ("Stundenplan", "Tafel"):
        subprocess.run([sys.argv[1], "speak", f"Geh zurück zu {target}"], capture_output=True, startupinfo=hidden, timeout=120)
        assert seen() == ["Stundenplan", "Tafel"], ("hidden", target, windows())
    subprocess.run(["taskkill", "/F", "/IM", "mspaint.exe"], capture_output=True)
    subprocess.run([sys.argv[1], "speak", "Öffne Paint"], capture_output=True, startupinfo=hidden, timeout=120)
    time.sleep(1)
    assert any("Paint" in w["title"] for w in windows()), windows()
    subprocess.run(["taskkill", "/F", "/IM", "mspaint.exe"], capture_output=True)
    subprocess.run(["taskkill", "/F", "/IM", "chrome.exe"], capture_output=True)


def pauses(c):
    """Pauses and remarks in between do not make it wait."""
    out = with_stand_in("Such nach Infos zum Eiffelturm und mach einen Steckbrief | ja und öffne Paint | beide ja | und geh auf Wikipedia und ergänze den Steckbrief")
    end, opened = starts(out)
    assert any("paint" in args and ms < end for ms, args in opened) and any("wikipedia" in args for ms, args in opened), out
    c.look("pauses")


def at_once(c):
    """Typing waits until its part of the sentence is over, unless the user has turned that off."""
    says = "Fass dich kurz und begrüß die Welt im Editor und zeig mir dann Hotels in der Nähe"
    for more in ((), ("--at-once",)):
        # Notepad would ask about an unsaved text of another test.
        subprocess.run(["taskkill", "/F", "/IM", "notepad.exe"], capture_output=True)
        c.run(("open_app", {"app": "notepad"}), title="at-once-start")
        out = with_stand_in(says, *more)
        assert "Hallo Welt" in out and "www.google.com/ma" in out, out
        assert ("chars, while speaking" in out) == bool(more), out


def undone(c):
    """What a command did can be taken back."""
    def editors():
        return [w["title"] for w in windows() if "Notepad" in w["title"]]
    before = editors()
    out = speak("Öffne den Editor und mach das rückgängig")
    time.sleep(2)
    assert "Undone" in out and len(editors()) == len(before), (out, before, editors())
    c.run(("open_app", {"app": "notepad"}), ("hotkey", {"keys": "ctrl+n"}), title="undo-start")
    out = speak("Diktiere Guten Morgen und mach das rückgängig")
    text = c.look("undo-typing")
    assert "Undone" in out and "Guten Morgen" not in text, (out, text[:900])


def tools(c):
    """Finished documents, files and the open video, each in one step."""
    home = os.path.expanduser("~")
    c.run(("document", {"title": "Eiffelturm Steckbrief", "sections": [{"heading": "Zahlen", "table": [["Höhe", "330 m"], ["Ort", "Paris"]]},
                                                                {"heading": "Geschichte", "text": "Gebaut für die Weltausstellung.", "bullets": ["1889 fertig"]}]}), title="document")
    time.sleep(3)
    text = c.look("document")
    assert "Eiffelturm Steckbrief" in text, text[:900]
    written = read(os.path.join(home, "Documents", "OpenDive", "Eiffelturm Steckbrief.html"))
    assert "330 m" in written and "Weltausstellung" in written, written
    folder = os.path.join(home, "Downloads", "Rechnungen Test")
    out = speak("Erstell in Downloads einen Ordner namens Rechnungen Test")
    assert os.path.isdir(folder), (out, os.listdir(os.path.join(home, "Downloads")))
    with open(os.path.join(home, "Downloads", "neu.txt"), "w") as f:
        f.write("the newest file")
    speak("Öffne die neueste Datei in Downloads")
    time.sleep(2)
    assert any("neu" in w["title"] for w in windows()), windows()
    c.look("newest-file")
    c.run(("open_url", {"url": "http://127.0.0.1:8123/video"}), ("wait", {"wait_for": "A film", "ms": 9000}), title="film")
    out = speak("Spul 20 Sekunden vor und mach das Video schneller")
    time.sleep(1)
    assert KEYS[:2] == ["l", "l"] and len(KEYS) > 2, (KEYS, out)


def remembered(c):
    """What the model did once runs without it the next time."""
    before = len(ORDERS)
    first = with_stand_in("Leg eine Runde Kopfrechnen los")
    assert len(ORDERS) == before + 1, (ORDERS, first)
    time.sleep(1)
    again = with_stand_in("Leg bitte mal eine Runde Kopfrechnen los")
    c.look("remembered")
    assert len(ORDERS) == before + 2 and "as last time" in again, (ORDERS, again)


def redirected(c):
    """A change of mind within the sentence."""
    subprocess.run(["taskkill", "/F", "/IM", "CalculatorApp.exe"], capture_output=True)
    speak("Öffne den Editor, nein, den Taschenrechner")
    time.sleep(2)
    assert any("Calculator" in w["title"] for w in windows()), windows()


def everyday_list(c):
    """The part of the 30 everyday requests that needs no model."""
    for program in ("CalculatorApp.exe", "win32calc.exe"):
        subprocess.run(["taskkill", "/F", "/IM", program], capture_output=True)
    done = subprocess.run([sys.argv[1], "tasks", "--only", "1-4,6,8,11,15-17,19,20,30"], capture_output=True, text=True, encoding="utf-8", timeout=600)
    say(done.stdout, done.stderr[-900:])
    c.look("everyday-list")
    good, of = map(int, re.search(r"(\d+) of (\d+) done", done.stdout).groups())
    # Pages on the internet may refuse a computer at GitHub. The list above shows which ones were missed.
    assert good >= of - 3, done.stdout


def windows():
    """Titles of all visible windows, from Windows itself."""
    found = []

    @ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)
    def each(hwnd, _):
        title = ctypes.create_unicode_buffer(300)
        if ctypes.windll.user32.IsWindowVisible(ctypes.c_void_p(hwnd)) and ctypes.windll.user32.GetWindowTextW(ctypes.c_void_p(hwnd), title, 300):
            found.append(dict(hwnd=hwnd, title=title.value))
        return True
    ctypes.windll.user32.EnumWindows(each, 0)
    return found


def everyday(c):
    """Everyday requests that need no model."""
    import winreg
    out = speak("Was ist 128 mal 46")
    assert "5888" in out, out
    out = speak("Mach den Dunkelmodus an und stell einen Timer auf 5 Minuten")
    with winreg.OpenKey(winreg.HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize") as key:
        assert winreg.QueryValueEx(key, "AppsUseLightTheme")[0] == 0, out
    speak("Mach den Dunkelmodus aus")
    out = speak("Öffne den Editor und schieb das Fenster nach links")
    text = c.look("snapped")
    assert "win+left" in out, out
    out = speak("Öffne die Bluetooth-Einstellungen")
    time.sleep(2)
    c.look("settings")
    out = speak("Spiel Bohemian Rhapsody auf YouTube")
    assert "youtube.com" in out, out
    time.sleep(4)
    c.look("video")


def logo(c):
    """The flying logo comes, dives to a target and leaves. It never takes the focus."""
    from PIL import ImageGrab
    c.run(("open_app", {"app": "notepad"}), title="logo-start")
    env = dict(os.environ, OPENDIVE_CAPTURE_OVERLAYS="1")
    talk = subprocess.Popen([sys.argv[1], "speak", "Öffne Wikipedia und such nach Berlin und dann scroll runter"], env=env,
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    begin, seen = time.time(), 0
    while talk.poll() is None and time.time() - begin < 60:
        picture = ImageGrab.grab(all_screens=True).convert("RGB")
        small = picture.resize((picture.width // 2, picture.height // 2), 0)
        orange = sum(1 for r, g, b in small.getdata() if r > 235 and 85 < g < 135 and 30 < b < 90)
        if orange > 12:
            seen += 1
            if seen % 4 == 1 and seen <= 60:
                picture.save(os.path.join(OUT, f"logo-{seen:02}-{int((time.time() - begin) * 1000)}.png"))
        time.sleep(0.05)
    say("frames with the logo:", seen)
    assert seen >= 3, "the logo was not visible"


def recording(name, sentence):
    """A German sentence as sound. Needs `pip install piper-tts` and the voice in VOICES."""
    path = os.path.join(WORK, name + ".wav")
    voice = os.environ.get("PIPER_VOICES")
    if not voice:
        raise RuntimeError("no voice installed")
    subprocess.run([sys.executable, "-X", "utf8", "-m", "piper", "-m", "de_DE-thorsten-medium", "--data-dir", voice, "-f", path, "--", sentence],
                   check=True, timeout=120)
    return path


def heard_web(c):
    """The same with real sound and the real speech recognition."""
    out = speak("", "--wav", recording("web", "Öffne Wikipedia und suche nach Berlin und dann öffne den Rechner."))
    assert "while speaking" in out, out
    c.look("heard-web")


def heard_sum(c):
    out = speak("", "--wav", recording("sum", "Öffne den Rechner und rechne 128 mal 46."))
    assert "while speaking" in out, out
    time.sleep(0.5)
    text = c.look("heard-sum")
    assert re.search(r"5[.,\s]?888", text), text[:900]


def heard_loose(c):
    """The long sentence with real sound and the real speech recognition."""
    out = with_stand_in("", "--wav", recording("loose", TOWER + "."))
    end, opened = starts(out)
    assert any("paint" in args.lower() and ms < end for ms, args in opened), out


# Three computers share these. Without a number, one does all of them.
PARTS = (
    (finished_content, notepad, replace_text, old_document, web_form, shortcut, two_programs, explorer, paint, spoken_sum, spoken_note, spoken_web, typed_in_app),
    (ahead, loose, parts, free_words, pauses, closing, tabs, stays_visible, at_once, undone, everyday),
    (logo, *(heard_web, heard_sum, heard_loose) * 3),  # what is heard differs each time
    (tools, remembered, redirected, everyday_list),
)


def main():
    tests = PARTS[int(sys.argv[3]) - 1] if len(sys.argv) > 3 else sum(PARTS, ())
    # Chrome opens many connections at once, and five waiting ones are the default limit.
    http.server.ThreadingHTTPServer.request_queue_size = 64
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 8123), Pages)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    c = Client(sys.argv[1])
    c.look("start")
    results = []
    for test in tests:
        start = time.time()
        try:
            test(c)
            results.append((test.__name__, "PASS", time.time() - start))
        except Exception as error:
            say(traceback.format_exc())
            results.append((test.__name__, f"FAIL {type(error).__name__}: {str(error)[:300]}", time.time() - start))
            c.look(f"{test.__name__}-failed")
    say("\n==== RESULTS")
    for name, result, took in results:
        say(f"{name}: {result} ({took:.1f} s)")
    c.process.kill()
    sys.exit(any(r[1] != "PASS" for r in results))


main()
