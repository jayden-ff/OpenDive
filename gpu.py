"""Is the graphics chip faster than the processor at recognizing speech? Works only in the folder it is given."""
import array, hashlib, os, statistics, subprocess, sys, threading, time, urllib.request, wave, zipfile
FILES = {
 "api.whl": ("https://files.pythonhosted.org/packages/a0/92/2350316ca99dde116d9e596161ad06df46899e982db027a5da379b22cb34/transcribe_cpp-0.6.0-py3-none-any.whl", "332a5bd73a62b6d63d6b2f06e4b52d9b3c2322de3674ba34609e75947cfae6b1"),
 "native.whl": ("https://files.pythonhosted.org/packages/c1/f5/ec28c26e2b922bf108620beff7526b222820f6ed9608ab3216de38f7cb8f/transcribe_cpp_native-0.6.0-py3-none-win_amd64.whl", "962831b15077339d2b2fbf3a70d8ade163e67941577f5ffbee3797e5a7d20d4f"),
 "cohere.gguf": ("https://huggingface.co/handy-computer/cohere-transcribe-2.0-nano-gguf/resolve/e964315c3683c5c767418452ccce0819f455ac11/cohere-transcribe-2.0-nano-Q4_K_M.gguf", "96685bb54510d43e6cd7c729d02931a232466721cc4de3cec5d5d4f3438bcf81"),
 "web.wav": ("https://raw.githubusercontent.com/jayden-ff/OpenDive/desktop-results/desktop-3/work/web.wav", None),
}
def prepare(d):
    os.makedirs(d, exist_ok=True)
    for name, (url, sha) in FILES.items():
        p = os.path.join(d, name)
        if not os.path.exists(p): urllib.request.urlretrieve(url, p)
        h = hashlib.sha256()
        with open(p, "rb") as f:
            for b in iter(lambda: f.read(1 << 20), b""): h.update(b)
        assert sha in (None, h.hexdigest()), name + " differs"
        if name.endswith("whl"): zipfile.ZipFile(p).extractall(os.path.join(d, "lib"))
def audio(d):
    with wave.open(os.path.join(d, "web.wav")) as w:
        sr = w.getframerate(); assert w.getsampwidth() == 2 and w.getnchannels() == 1
        x = array.array("h", w.readframes(w.getnframes()))
    n = int(len(x) * 16000 / sr); out = array.array("f")
    for i in range(n):
        p = i * sr / 16000; k = int(p); a = x[k]; b = x[min(k + 1, len(x) - 1)]; out.append((a + (b - a) * (p - k)) / 32768)
    return out
def measure(d, backend, threads):
    sys.path.insert(0, os.path.join(d, "lib")); import transcribe_cpp as tc
    if backend == "devices":
        for b in tc.backends(): print("device:", b)
        return
    pcm = audio(d); t = time.perf_counter(); m = tc.Model(os.path.join(d, "cohere.gguf"), backend=backend); s = m.session(n_threads=threads); load = time.perf_counter() - t
    def go(sec, ts="none"):
        t = time.perf_counter(); r = s.run(pcm[: int(sec * 16000)], timestamps=ts); return (time.perf_counter() - t) * 1000, r.text
    first = go(2)[0]; line = f"{backend} {threads}t load {load:.2f}s first {first:.0f}ms"
    for sec in (1, 2, 3, 4):
        v = [go(sec)[0] for _ in range(8)]; line += f" | {sec}s {statistics.median(v):.0f} max {max(v):.0f}"
    # A pause between runs, as between two sentences: does the chip have to wake up?
    v = []
    for _ in range(4): time.sleep(1.5); v.append(go(2)[0])
    line += f" | 2s after a pause {statistics.median(v):.0f} | 3s with times {statistics.median([go(3, 'auto')[0] for _ in range(5)]):.0f}"
    busy = [subprocess.Popen([sys.executable, "-c", "import time\ne=time.time()+15\nwhile time.time()<e: sum(range(10000))"]) for _ in range(os.cpu_count())]
    time.sleep(1); v = [go(3)[0] for _ in range(8)]
    for p in busy: p.kill()
    print(line + f" | 3s while busy {statistics.median(v):.0f} max {max(v):.0f} | {go(4)[1]}", flush=True)
if __name__ == "__main__":
    d = os.path.abspath(sys.argv[1])
    if len(sys.argv) > 2: measure(d, sys.argv[2], int(sys.argv[3]))
    else:
        prepare(d); print("cpus", os.cpu_count(), flush=True)
        # Each in its own process, so a graphics driver that crashes takes nothing else with it.
        for b, t in (("devices", 0), ("cpu", 4), ("vulkan", 4), ("cpu", 2), ("cpu", 3), ("vulkan", 2), ("cpu", 4)):
            r = subprocess.run([sys.executable, os.path.abspath(__file__), d, b, str(t)], capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=300)
            print(r.stdout.strip() or f"{b} failed {r.returncode}: {r.stderr[-400:]}", flush=True)
