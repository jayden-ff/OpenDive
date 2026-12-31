"""Stands in for the Claude Code program in tests: same stream, scripted plans, the delay of a real reply."""

import json
import re
import sys
import threading
import time

sys.stdin.reconfigure(encoding="utf-8")
DELAY = 0.9
# The first reply of a new process is slower.
FIRST = 1.0
SEARCH = "https://www.google.com/search?q=eiffelturm+hoehe"
GREETING = dict(tool="type_text", args=dict(text="Hallo Welt"))
HOTELS = "https://www.google.com/maps/search/hotels+eiffelturm"
lock = threading.Lock()
turn = 0


def send(event):
    with lock:
        print(json.dumps(event), flush=True)


def open_url(url):
    return dict(tool="open_url", args=dict(url=url))


def plan(text):
    goal = re.findall(r"GOAL: ([^\n]+)", text)
    goal = goal[-1].lower() if goal else ""
    done = text.split("LAST RESULT", 1)[-1] if "LAST RESULT" in text else ""
    steps = []
    if "eiffelturm" in goal and "q=eiffelturm" not in done.lower():
        steps.append(open_url(SEARCH))
    if "begrüß die welt" in goal and "Hallo Welt" not in done and "Typed 10" not in done:
        steps.append(GREETING)
    if "hotels" in goal and HOTELS not in done:
        steps.append(open_url(HOTELS))
        if goal.startswith("zeig mir hotels"):
            steps.append(dict(tool="done", args=dict(summary="Hotels sind auf der Karte.")))
    # Another instruction has begun, in words no list knows.
    free = re.search(r"^(.*male ihn) ach und so", goal)
    if free and "First check" in text:
        return json.dumps(dict(finished=free[1]))
    # Two steps that no word list knows, for what is remembered.
    if "runde kopfrechnen" in goal:
        if "Click" in done or "click" in done:
            return json.dumps(dict(done="Die Runde läuft."))
        return json.dumps(dict(steps=[open_url("http://127.0.0.1:8123/game"), dict(tool="wait", args=dict(wait_for="Start the round", ms=8000)),
                                      dict(tool="click", args=dict(name="Start the round"))]))
    # The first part of a long sentence is drawn while the rest is still being spoken.
    if "male ihn" in goal and "visual verif" in text.lower():
        return json.dumps(dict(done="Der Eiffelturm ist gemalt."))
    if "male ihn" in goal:
        if not re.search(r"draw_strokes \{|Drew |Drawn|Executed \d+ draw|stroke\(s\)", done):
            tower = [[[430, 600], [480, 430], [500, 280], [520, 430], [570, 600]], [[455, 520], [545, 520]], [[480, 430], [520, 430]]]
            steps.append(dict(tool="draw_strokes", args=dict(strokes=[dict(points=p) for p in tower])))
        elif not steps:
            return json.dumps(dict(done="Der Eiffelturm ist gemalt."))
    if "steckbrief im editor" in goal and "Höhe" not in done and "Typed" not in done:
        steps += [dict(tool="open_app", args=dict(app="notepad")), dict(tool="hotkey", args=dict(keys="ctrl+n")),
                  dict(tool="type_text", args=dict(text="Eiffelturm\nHöhe: 330 m\nOrt: Paris"))]
        # As the real one is told to: nothing is left after these, so it says so at once.
        steps.append(dict(tool="done", args=dict(summary="Der Steckbrief steht im Editor.")))
    if steps:
        plan = dict(sure=len(steps)) if "[DRAFT]" in text else {}
        return json.dumps(dict(plan, steps=steps))
    if "begrüß die welt" in goal and "hotels" not in goal and "[DRAFT]" not in text:
        return json.dumps(dict(done="Die Welt ist begrüßt."))
    if "hotels" in goal:
        return json.dumps(dict(done="Hotels sind auf der Karte." if "welt" in goal else "Der Eiffelturm ist 330 m hoch. Hotels sind auf der Karte."))
    # Long loose sentences: everything that can be opened is opened from the words alone.
    if "steckbrief" in goal and "[DRAFT]" not in text:
        return json.dumps(dict(done="Der Steckbrief ist fertig."))
    return json.dumps(dict(steps=[]))


def answer(text, mine):
    time.sleep(DELAY + FIRST * (mine == 1))
    reply = plan(text)
    for at in range(0, len(reply), 16):
        if turn != mine:
            return
        send(dict(type="stream_event", event=dict(delta=dict(type="text_delta", text=reply[at:at + 16]))))
        time.sleep(0.02)
    if turn == mine:
        send(dict(type="result", is_error=False, result=reply))


for line in sys.stdin:
    message = json.loads(line)
    turn += 1
    if message["type"] == "control_request":
        send(dict(type="result", is_error=True))
    else:
        threading.Thread(target=answer, args=(message["message"]["content"][-1]["text"], turn), daemon=True).start()
