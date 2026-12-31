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
import glob, threading
spare = m.session(n_threads=1); spare.run(pcm, timestamps="none")
cdb = glob.glob(r"C:\Program Files*\Windows Kits\10\Debuggers\x64\cdb.exe"); print("stall debugger", cdb, flush=True)
state = dict(since=None, dumped=0)
def watch():
    while True:
        time.sleep(0.05); since = state["since"]
        if since and time.perf_counter() - since > 1.5:
            a = time.perf_counter(); spare.run(pcm, timestamps="none"); print(f"stall second session: {(time.perf_counter() - a) * 1000:.0f} ms while the first one was stuck: {state['since'] == since}", flush=True)
            if cdb and state["dumped"] < 3 and state["since"] == since:
                state["dumped"] += 1
                out = subprocess.run([cdb[0], "-pv", "-y", "srv*C:\\sym*https://msdl.microsoft.com/download/symbols", "-p", str(os.getpid()), "-c", "!runaway 7;~*k 30;q"], capture_output=True, text=True, errors="replace", creationflags=HIGH, timeout=120).stdout
                print("\n".join("stall dump " + l for l in out.splitlines()[-260:]), flush=True)
            while state["since"] == since: time.sleep(0.05)
threading.Thread(target=watch, daemon=True).start()
burn = burn.replace("+8", "+20" )
for t in (1, 2, 1, 2, 1, 2, 1, 2):
    busy = [subprocess.Popen([sys.executable, "-c", burn], creationflags=NORMAL) for _ in range(os.cpu_count() * 2)]
    end = time.time() + 9; v = []
    while time.time() < end:
        a = time.perf_counter(); state["since"] = a; ses[t].run(pcm, timestamps="none"); state["since"] = None; v.append(round((time.perf_counter() - a) * 1000))
    for p in busy: p.kill(); p.wait()
    print(f"stall {t}t: {v}", flush=True)
