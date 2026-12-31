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
burn = burn.replace("+5", "+8")
class Mem(ctypes.Structure): _fields_ = [("cb", ctypes.c_ulong), ("faults", ctypes.c_ulong)] + [(f"x{i}", ctypes.c_size_t) for i in range(8)]
def faults():
    m = Mem(); m.cb = ctypes.sizeof(m); ctypes.windll.psapi.GetProcessMemoryInfo(ctypes.c_void_p(k.GetCurrentProcess()), ctypes.byref(m), m.cb); return m.faults, m.x1 >> 20
k.VirtualAlloc.restype = ctypes.c_void_p; k.VirtualAlloc.argtypes = [ctypes.c_void_p, ctypes.c_size_t, ctypes.c_ulong, ctypes.c_ulong]; k.VirtualFree.argtypes = [ctypes.c_void_p, ctypes.c_size_t, ctypes.c_ulong]
def alloc():
    p = k.VirtualAlloc(None, 200 << 20, 0x3000, 4); assert p; ctypes.memset(p, 1, 200 << 20); k.VirtualFree(p, 0, 0x8000)
def cpu():
    e = time.thread_time() + 0.3
    while time.thread_time() < e: pass
def nothing(): time.sleep(0.05)
k.SetPriorityClass(ctypes.c_void_p(k.GetCurrentProcess()), ABOVE)
for label, work in (("cpu", cpu), ("sleep", nothing), ("alloc", alloc), ("run 1t", lambda: ses[1].run(pcm, timestamps="none")), ("run 2t", lambda: ses[2].run(pcm, timestamps="none")), ("run 1t after 1 s", lambda: ses[1].run(pcm, timestamps="none"))):
    for i in range(3):
        t0 = time.perf_counter()
        busy = [subprocess.Popen([sys.executable, "-c", burn], creationflags=NORMAL) for _ in range(os.cpu_count() * 2)]
        spawned = time.perf_counter() - t0
        if "after" in label: time.sleep(1)
        end = time.time() + 6; v = []
        while time.time() < end and len(v) < 12:
            a, b, f = time.perf_counter(), time.thread_time(), faults()[0]; work()
            v.append(f"{(time.perf_counter() - a) * 1000:.0f}/{(time.thread_time() - b) * 1000:.0f}/{faults()[0] - f}")
        for p in busy: p.kill(); p.wait()
        print(f"stall {label}: spawned in {spawned:.2f} s, wall/cpu/faults {v} working set {faults()[1]} MB", flush=True)
