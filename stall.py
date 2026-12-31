"""Other programs suddenly use every core. How long does one recognition then take?"""
import ctypes, os, subprocess, sys, time
import gpu
d = os.path.abspath(sys.argv[1]); gpu.prepare(d); sys.path.insert(0, os.path.join(d, "lib"))
import transcribe_cpp as tc
pcm = gpu.audio(d)[:48000]; m = tc.Model(os.path.join(d, "cohere.gguf"), backend="cpu"); ses = {t: m.session(n_threads=t) for t in (1, 2, 4)}
for s in ses.values(): s.run(pcm, timestamps="none")
k = ctypes.windll.kernel32; k.GetCurrentProcess.restype = ctypes.c_void_p
NORMAL, ABOVE, HIGH = 0x20, 0x8000, 0x80
burn = "import time\ne=time.time()+5\nwhile time.time()<e: sum(range(10000))"
class Throttle(ctypes.Structure): _fields_ = [("v", ctypes.c_ulong), ("control", ctypes.c_ulong), ("state", ctypes.c_ulong)]
k.SetProcessInformation(ctypes.c_void_p(k.GetCurrentProcess()), 4, ctypes.byref(Throttle(1, 1, 0)), 12)
for t, s in ses.items():
    v = []
    for _ in range(6): a = time.perf_counter(); s.run(pcm, timestamps="none"); v.append((time.perf_counter() - a) * 1000)
    print(f"idle {t}t: {sorted(v)[3]:.0f}", flush=True)
for label, mine, theirs in (("above", ABOVE, NORMAL), ("above, rivals above", ABOVE, ABOVE), ("high, rivals above", HIGH, ABOVE)):
    for t, s in ses.items():
        worst, all_ = [], []
        for _ in range(3):
            assert k.SetPriorityClass(ctypes.c_void_p(k.GetCurrentProcess()), mine)
            busy = [subprocess.Popen([sys.executable, "-c", burn], creationflags=theirs) for _ in range(os.cpu_count() * 2)]
            end = time.time() + 3; v = []
            while time.time() < end:
                a = time.perf_counter(); s.run(pcm, timestamps="none"); v.append((time.perf_counter() - a) * 1000)
            for p in busy: p.kill(); p.wait()
            all_ += v; worst.append(max(v))
        all_.sort(); print(f"stall {label} {t}t: median {all_[len(all_)//2]:.0f} worst per try {[round(w) for w in worst]}", flush=True)
