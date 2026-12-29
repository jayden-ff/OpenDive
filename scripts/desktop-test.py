"""Use real programs on a real Windows desktop through `opendive mcp`, and check the result on disk.

python scripts/desktop-test.py path/to/opendive.exe results
"""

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
                                        stderr=self.errors, text=True, encoding="utf-8")
        self.last_id = self.shots = 0
        self.request("initialize", {})

    def request(self, method, params):
        self.last_id += 1
        self.process.stdin.write(json.dumps(dict(jsonrpc="2.0", id=self.last_id, method=method, params=params)) + "\n")
        self.process.stdin.flush()
        return json.loads(self.process.stdout.readline())["result"]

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


class Pages(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        url = urllib.parse.urlparse(self.path)
        if url.path == "/order":
            ORDERS.append({k: v[0] for k, v in urllib.parse.parse_qs(url.query).items()})
            page = f"<!doctype html><title>Done</title><h1>Request number {4100 + len(ORDERS)}</h1>"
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
    """Write a text with umlauts and save it through the save dialog."""
    path = os.path.join(WORK, "note.txt")
    c.run(("open_app", {"app": "notepad"}), title="notepad-open")
    c.look("notepad")
    c.run(("type_text", {"text": "Grüße aus OpenDive\nZeile 2: äöüß €"}), ("hotkey", {"keys": "ctrl+s"}), title="notepad-type")
    c.look("notepad-save")
    c.run(("type_text", {"text": path, "clear": True, "press_enter": True}), title="notepad-save")
    time.sleep(1)
    c.look("notepad-saved")
    assert read(path).split() == "Grüße aus OpenDive Zeile 2: äöüß €".split(), read(path)


def web_form(c):
    """Fill a web form in the browser with one call and send it."""
    c.run(("open_url", {"url": "http://127.0.0.1:8123/"}), title="web-open")
    time.sleep(2)
    c.look("web")
    c.run(("type_text", {"name": "Name", "text": "Mia Schäfer"}), ("type_text", {"name": "Item", "text": "Lamp"}),
          ("type_text", {"name": "Amount", "text": "4"}), ("toggle", {"name": "Gift wrap"}),
          ("type_text", {"name": "Note", "text": "Bitte klingeln"}), ("click", {"name": "Place request"}),
          ("wait", {"wait_for": "Request number", "ms": 4000}), title="web-fill")
    c.look("web-done")
    assert ORDERS and ORDERS[-1] == dict(who="Mia Schäfer", item="Lamp", amount="4", gift="on", note="Bitte klingeln"), ORDERS


def two_programs(c):
    """Take a number from the browser and save it with Notepad."""
    text = c.look("result-page")
    number = re.search(r"Request number (\d+)", text).group(1)
    path = os.path.join(WORK, "number.csv")
    c.run(("open_app", {"app": "notepad"}), ("hotkey", {"keys": "ctrl+n"}),
          ("type_text", {"text": f"request;{number}"}), ("hotkey", {"keys": "ctrl+shift+s"}), title="two-type")
    c.look("two-dialog")
    c.run(("type_text", {"text": path, "clear": True, "press_enter": True}), title="two-save")
    time.sleep(1)
    c.look("two-saved")
    assert number in read(path)


def paint(c):
    c.run(("open_app", {"app": "paint"}), title="paint-open")
    time.sleep(2)
    c.look("paint")
    c.run(("draw_strokes", {"shapes": [{"type": "circle", "cx": 450, "cy": 420, "rx": 90, "ry": 90},
                                        {"type": "star", "cx": 700, "cy": 420, "r_outer": 90, "r_inner": 40, "tips": 5}]}),
          title="paint-draw")
    c.look("paint-drawn")


def explorer(c):
    """Make and name a folder in Explorer."""
    c.run(("open_path", {"path": WORK}), title="explorer-open")
    time.sleep(2)
    c.look("explorer")
    c.run(("hotkey", {"keys": "ctrl+shift+n"}), ("wait", {"ms": 700}), ("type_text", {"text": "Rechnungen 2026", "press_enter": True}),
          title="explorer-folder")
    time.sleep(1)
    c.look("explorer-done")
    assert os.path.isdir(os.path.join(WORK, "Rechnungen 2026")), os.listdir(WORK)


def main():
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 8123), Pages)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    c = Client(sys.argv[1])
    c.look("start")
    results = []
    for test in (notepad, web_form, two_programs, explorer, paint):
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
