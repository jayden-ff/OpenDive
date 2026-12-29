"""Same machine, same audio: what makes the current recognizer faster? Settings take turns, so noise hits all alike."""
import ctypes, json, multiprocessing as mp, sys, time, numpy as np
import transcribe_cpp as tc
from bench import MODELS, G, fetch, fleurs
def burn(stop):
    x = np.random.rand(300, 300)
    while not stop.is_set(): x = x @ x; x /= x.max()
def main():
    clip = np.concatenate([x for _, _, x in fleurs("de", "de_de", 4)[:2]])
    models = {q: tc.Model(fetch(G % ("cohere-transcribe-2.0-nano", "cohere-transcribe-2.0-nano", q), q + ".gguf"), backend="cpu") for q in ("Q4_K_M", "Q8_0")}
    ultra = tc.Model(fetch(G % ("parakeet-ultra", "parakeet-ultra", "Q8_0"), "ultra.gguf"), backend="cpu")
    conf = {f"{q[:2]} {ts} {n}t": (models[q].session(n_threads=n), {"timestamps": ts}) for q in models for ts in ("auto", "none") for n in (2, 3, 4)}
    conf["ultra-Q8 none 4t"] = (ultra.session(n_threads=4), {"timestamps": "none"})
    out = {}
    def rounds(label, secs, n):
        got = {c: {s: [] for s in secs} for c in conf}
        for _ in range(n):
            for c, (s, kw) in conf.items():
                for sec in secs:
                    t = time.perf_counter(); s.run(clip[: int(sec * 16000)], **kw); got[c][sec].append((time.perf_counter() - t) * 1000)
        out[label] = {c: {s: [round(float(np.percentile(v, q))) for q in (50, 90, 100)] for s, v in g.items()} for c, g in got.items()}
        for c, g in out[label].items(): print(label, c, g, flush=True)
    rounds("idle", (1, 2, 3, 5), 6)
    k = ctypes.windll.kernel32; k.GetCurrentProcess.restype = ctypes.c_void_p
    stop = mp.Event(); ps = [mp.Process(target=burn, args=(stop,)) for _ in range(4)]
    for p in ps: p.start()
    time.sleep(3)
    for name, cls in (("busy normal", 0x20), ("busy above", 0x8000), ("busy high", 0x80)):
        assert k.SetPriorityClass(ctypes.c_void_p(k.GetCurrentProcess()), cls)
        rounds(name, (3,), 6)
    stop.set(); [p.join() for p in ps]
if __name__ == "__main__": main()
