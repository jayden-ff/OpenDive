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
k.GetCurrentThread.restype = ctypes.c_void_p; av = ctypes.windll.avrt; av.AvSetMmThreadCharacteristicsW.restype = ctypes.c_void_p
burn = burn.replace("+5", "+3")
def mm(on):
    global h
    if on: h = av.AvSetMmThreadCharacteristicsW("Pro Audio", ctypes.byref(ctypes.c_ulong(0))); assert h; av.AvSetMmThreadPriority(ctypes.c_void_p(h), 2)
    else: av.AvRevertMmThreadCharacteristics(ctypes.c_void_p(h))
def crit(on): assert k.SetThreadPriority(ctypes.c_void_p(k.GetCurrentThread()), 15 if on else 0)
for label, mine, extra, threads in (("above", ABOVE, None, (1, 2, 4)), ("above critical", ABOVE, crit, (1, 2)), ("above mmcss", ABOVE, mm, (1, 2)), ("high", HIGH, None, (1, 2, 4)), ("high critical", HIGH, crit, (1, 2))):
    for t in threads:
        s, worst, why = ses[t], [], []
        k.SetPriorityClass(ctypes.c_void_p(k.GetCurrentProcess()), mine)
        for _ in range(6):
            busy = [subprocess.Popen([sys.executable, "-c", burn], creationflags=NORMAL) for _ in range(os.cpu_count() * 2)]
            if extra: extra(True)
            end = time.time() + 2; v = []
            while time.time() < end:
                a, b, c = time.perf_counter(), time.thread_time(), time.process_time(); s.run(pcm, timestamps="none")
                v.append(((time.perf_counter() - a) * 1000, len(v), round((time.thread_time() - b) * 1000), round((time.process_time() - c) * 1000)))
            if extra: extra(False)
            for p in busy: p.kill(); p.wait()
            worst.append(max(v)[0]); why += [max(v)[1:]] if max(v)[0] > 1500 else []
        print(f"stall {label} {t}t: {[round(w) for w in worst]} (which, thread cpu, process cpu) {why}", flush=True)
