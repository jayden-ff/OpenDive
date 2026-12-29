"""Stands in for the Claude Code program in tests: same stream, scripted plans, the delay of a real reply."""

import json
import re
import sys
import threading
import time

DELAY = 0.9
SEARCH = "https://www.google.com/search?q=eiffelturm+hoehe"
HOTELS = "https://www.google.com/maps/search/hotels+eiffelturm"
lock = threading.Lock()
turn = 0


def send(event):
    with lock:
        print(json.dumps(event), flush=True)


def plan(text):
    goal = re.findall(r"GOAL: ([^\n]+)", text)
    goal = goal[-1].lower() if goal else ""
    done = text.split("LAST RESULT", 1)[-1] if "LAST RESULT" in text else ""
    steps = []
    if "eiffelturm" in goal and SEARCH not in done:
        steps.append(SEARCH)
    if "hotels" in goal and HOTELS not in done:
        steps.append(HOTELS)
    if steps:
        plan = dict(sure=len(steps)) if "[DRAFT]" in text else {}
        return json.dumps(dict(plan, steps=[dict(tool="open_url", args=dict(url=url)) for url in steps]))
    if "hotels" in goal:
        return json.dumps(dict(done="Der Eiffelturm ist 330 m hoch. Hotels sind auf der Karte."))
    return json.dumps(dict(steps=[]))


def answer(text, mine):
    time.sleep(DELAY)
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
