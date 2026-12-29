"""Drive the sandbox window through `opendive mcp` and compare one call per action with one batch.

Linux: dbus-run-session -- xvfb-run -a python3 scripts/bench-mcp.py target/release/opendive
"""

import json
import os
import statistics
import subprocess
import sys
import tempfile
import time


class Client:
    def __init__(self, exe):
        self.process = subprocess.Popen([exe, "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        self.last_id = 0
        self.request("initialize", {})

    def request(self, method, params):
        self.last_id += 1
        self.process.stdin.write(json.dumps(dict(jsonrpc="2.0", id=self.last_id, method=method, params=params)) + "\n")
        self.process.stdin.flush()
        reply = json.loads(self.process.stdout.readline())
        assert reply["id"] == self.last_id and "result" in reply, reply
        return reply["result"]

    def call(self, name, args):
        start = time.perf_counter()
        result = self.request("tools/call", dict(name=name, arguments=args))
        assert not result["isError"], result["content"][0]["text"]
        return (time.perf_counter() - start) * 1000, result


def main():
    exe = sys.argv[1]
    state_file = os.path.join(tempfile.mkdtemp(), "state.json")
    window = subprocess.Popen([exe, "sandbox-window", "--state-file", state_file])
    client = Client(exe)
    try:
        for _ in range(50):
            time.sleep(0.1)
            if os.path.exists(state_file) and "Sandbox Target" in client.call("desktop_observe", {})[1]["content"][0]["text"]:
                break
        observe = [client.call("desktop_observe", {})[0] for _ in range(10)]
        _, shot = client.call("desktop_observe", {"screenshot": True})
        assert any(c["type"] == "image" for c in shot["content"]), "no screenshot"

        def steps(n):
            return [
                dict(tool="type_text", args=dict(name="Query", text=f"run {n}", clear=True)),
                dict(tool="click", args=dict(name="Submit Query")),
                dict(tool="click", args=dict(name="Increment Counter")),
                dict(tool="toggle", args=dict(name="Enable Turbo")),
                dict(tool="click", args=dict(name="Increment Counter")),
            ]

        def check(n, count):
            with open(state_file) as file:
                state = json.load(file)
            assert state["submitted_text"] == f"run {n}" and state["counter"] == count, state

        single, batch, count = [], [], 0
        for n in range(6):
            count += 2
            if n % 2:
                single.append(sum(client.call("desktop_act", step)[0] for step in steps(n)))
            else:
                elapsed, result = client.call("desktop_run", dict(steps=steps(n)))
                batch.append(elapsed)
            check(n, count)
        print(f"observe: {statistics.median(observe):.0f} ms")
        print(f"5 actions, 5 calls: {statistics.median(single):.0f} ms on this computer, plus 5 model turns")
        print(f"5 actions, 1 call:  {statistics.median(batch):.0f} ms on this computer, plus 1 model turn")
        print(result["content"][0]["text"].split("Total")[0])
    finally:
        client.process.kill()
        window.kill()


main()
