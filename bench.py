"""Compares speech recognizers for OpenDive: errors in German and English, wrong words while speaking, time."""
import csv, io, json, os, re, subprocess, sys, tarfile, time, unicodedata, urllib.request, wave
import numpy as np, soundfile as sf
import transcribe_cpp as tc

HF = "https://huggingface.co/"
G = HF + "handy-computer/%s-gguf/resolve/main/%s-%s.gguf"
def fetch(url, path):
    if not os.path.exists(path):
        for n in range(4):
            try: urllib.request.urlretrieve(url, path + ".part"); os.replace(path + ".part", path); break
            except Exception as e:
                if n == 3: raise
                time.sleep(5)
    return path

DE = """Öffne Wikipedia und suche nach Berlin.
Öffne den Rechner und rechne 128 mal 46.
Mach die Musik leiser und öffne Spotify.
Schreib in das Dokument, dass ich morgen später komme.
Geh auf YouTube und spiel das neueste Video von MrBeast ab.
Schließ das Fenster und öffne die Einstellungen.
Suche nach einem günstigen Flug von Hamburg nach Rom.
Erstelle einen neuen Ordner mit dem Namen Hausaufgaben.
Scroll nach unten und klick auf den zweiten Link.
Mach das rückgängig.
Öffne den Explorer und zeig mir die Downloads.
Starte Discord und schreib Max eine Nachricht.
Füge eine neue Folie in PowerPoint ein.
Kopiere den ersten Absatz und füge ihn unten wieder ein.
Übersetze den markierten Text ins Englische.
Stell die Helligkeit auf 50 Prozent.
Öffne GitHub und zeig mir die letzten Pull Requests.
Such auf Google nach Machine Learning für Anfänger.
Wechsle zum nächsten Tab und lade die Seite neu.
Speichere die Datei unter dem Namen Bewerbung.""".split("\n")
EN = """Open Wikipedia and search for Berlin.
Open the calculator and compute 128 times 46.
Turn the music down and open Spotify.
Write in the document that I will be late tomorrow.
Go to YouTube and play the newest video from MrBeast.
Close the window and open the settings.
Search for a cheap flight from London to Rome.
Create a new folder called homework.
Scroll down and click the second link.
Undo that.
Open the file explorer and show me the downloads.
Start Discord and send Max a message.
Insert a new slide in PowerPoint.
Copy the first paragraph and paste it at the bottom.
Translate the selected text into German.
Set the brightness to 50 percent.
Open GitHub and show me the latest pull requests.
Search Google for machine learning for beginners.
Switch to the next tab and reload the page.
Save the file as application letter.""".split("\n")
VOICES = {"de": ["de_DE-thorsten-medium", "de_DE-kerstin-low"], "en": ["en_US-lessac-medium", "en_GB-alan-medium"]}

def resample(x, sr):
    if sr == 16000: return x.astype(np.float32)
    import scipy.signal as s
    from math import gcd
    g = gcd(sr, 16000)
    return s.resample_poly(x, 16000 // g, sr // g).astype(np.float32)

def commands():
    from piper import PiperVoice
    out = []
    for lang, texts in (("de", DE), ("en", EN)):
        for v in VOICES[lang]:
            subprocess.run([sys.executable, "-m", "piper.download_voices", v, "--data-dir", "voices"], check=True)
            voice = PiperVoice.load(f"voices/{v}.onnx")
            for t in texts:
                b = io.BytesIO()
                with wave.open(b, "wb") as w: voice.synthesize_wav(t, w)
                b.seek(0); x, sr = sf.read(b)
                out.append((lang, t, resample(x, sr)))
    return out

def fleurs(lang, folder, n):
    base = HF + "datasets/google/fleurs/resolve/main/data/" + folder
    tsv = fetch(base + "/test.tsv", folder + ".tsv"); tar = fetch(base + "/audio/test.tar.gz", folder + ".tgz")
    text = {}
    for r in csv.reader(open(tsv, encoding="utf8"), delimiter="\t", quoting=csv.QUOTE_NONE): text[r[1]] = r[2]
    pick = set(sorted(text)[:: max(1, len(text) // n)][:n]); out = []
    with tarfile.open(tar) as t:
        for m in t:
            name = os.path.basename(m.name)
            if name in pick:
                x, sr = sf.read(io.BytesIO(t.extractfile(m).read())); out.append((lang, text[name], resample(x, sr)))
    return out

ONES = {}
def norm(s):
    s = unicodedata.normalize("NFKC", s).lower().replace("ß", "ss").replace("%", " prozent " )
    s = re.sub(r"(?<=\d)[.,](?=\d{3})", "", s)
    return re.sub(r"[^\w ]", " ", s.replace("-", " ").replace("'", "").replace("’", "")).split()
def errors(ref, hyp):
    d = list(range(len(hyp) + 1))
    for i, r in enumerate(ref, 1):
        p, d[0] = d[0], i
        for j, h in enumerate(hyp, 1): p, d[j] = d[j], min(d[j] + 1, d[j - 1] + 1, p + (r != h))
    return d[-1]
def prefix_errors(ref, hyp):
    """Wrong words so far. The newest word may be unfinished, so it does not count."""
    hyp = hyp[:-1]
    if not hyp: return 0, 0
    return min(errors(ref[:k], hyp) for k in range(len(ref) + 1)), len(hyp)

def noisy(x, rng, snr=10):
    white = np.fft.rfft(rng.standard_normal(len(x))); f = np.arange(len(white)) + 1.0
    n = np.fft.irfft(white / np.sqrt(f), len(x)); n *= np.sqrt(np.mean(x**2) / np.mean(n**2) / 10 ** (snr / 10))
    return (x + n).astype(np.float32)

MODELS = {  # name: repo, quant, hint style ("" = the model hears the language itself)
    "nano-q4": ("cohere-transcribe-2.0-nano", "Q4_K_M", ""), "nano-q4-hint": ("cohere-transcribe-2.0-nano", "Q4_K_M", "short"),
    "nano-q4-notime": ("cohere-transcribe-2.0-nano", "Q4_K_M", "notime"), "nano-q8-notime-hint": ("cohere-transcribe-2.0-nano", "Q8_0", "short notime"),
    "nano-q8": ("cohere-transcribe-2.0-nano", "Q8_0", ""),
    "cohere-2.0-q4": ("cohere-transcribe-2.0", "Q4_K_M", ""),
    "ultra-q4": ("parakeet-ultra", "Q4_K_M", ""), "ultra-q8": ("parakeet-ultra", "Q8_0", ""),
    "primeline-q8": ("parakeet-primeline", "Q8_0", ""),
    "gigaam-ml-q8": ("gigaam-multilingual-v2-e2e-rnnt", "Q8_0", ""),
    "unified-q8": ("nemotron-labs-unified-asr-0.6b", "Q8_0", ""),
    "unified-q8-stream": ("nemotron-labs-unified-asr-0.6b", "Q8_0", "stream"),
    "nemotron35-q8-stream": ("nemotron-3.5-asr-streaming-0.6b", "Q8_0", "long stream"),
}
def opener(name, threads):
    repo, q, style = MODELS[name]
    model = tc.Model(fetch(G % (repo, repo, q), f"{repo}-{q}.gguf"), backend="cpu")
    return model, model.session(n_threads=threads), style
def hint(style, lang):
    if "long" in style: return {"language": {"de": "de-DE", "en": "en-US"}[lang]}
    return ({"language": lang} if "short" in style else {}) | ({"timestamps": "none"} if "notime" in style else {})
def run(s, x, kw):
    t = time.perf_counter()
    try: text = s.run(x, **kw).text
    except tc.TranscribeError as e: text = getattr(getattr(e, "partial_result", None), "text", "") or ""
    return text, (time.perf_counter() - t) * 1000

def stream(s, x, name, kw):
    fam = tc.ParakeetStreamOptions(att_context_right=3) if "35" in name else tc.ParakeetBufferedStreamOptions(left_ms=5600, chunk_ms=240, right_ms=320)
    times, partials = [], []
    with s.stream(family=fam, **kw) as st:
        for i in range(0, len(x), 3840):
            t = time.perf_counter(); st.feed(x[i:i + 3840]); times.append((time.perf_counter() - t) * 1000)
            tx = st.text(); partials.append((tx.committed or "") + (tx.tentative or ""))
        t = time.perf_counter(); st.finalize(); end = (time.perf_counter() - t) * 1000
        return st.text().committed + (st.text().tentative or ""), times, partials, end

def main(name):
    threads = 4; res = {"model": name, "native": tc.native_version()}
    cmds = commands(); rng = np.random.default_rng(1)
    noise = [(l, t, noisy(x, rng)) for l, t, x in cmds]
    sets = {"commands": cmds, "commands noisy": noise, "fleurs": fleurs("de", "de_de", 100) + fleurs("en", "en_us", 100)}
    base_model, base, _ = opener("nano-q4", threads)
    clip = np.concatenate([x for l, t, x in sets["fleurs"][:2]])
    def speed(s, kw):
        out = {}
        for sec in (1, 2, 3, 5, 8):
            y = clip[: sec * 16000]; run(s, y, kw); out[sec] = round(float(np.median([run(s, y, kw)[1] for _ in range(7)])), 1)
        return out
    res["baseline ms"] = speed(base, {}); del base, base_model
    model, s, style = opener(name, threads)
    streaming = "stream" in style
    if not streaming: res["ms"] = speed(s, hint(style, "de"))
    samples = []
    for part, clips in sets.items():
        for lang in ("de", "en"):
            e = n = pe = pn = perfect = c = 0; audio = took = 0.0; ft, feeds = [], []
            for l, ref, x in clips:
                if l != lang: continue
                kw = hint(style, lang); r = norm(ref); c += 1; audio += len(x) / 16
                if streaming:
                    hyp, tm, parts, end = stream(s, np.concatenate([x, np.zeros(8000, np.float32)]), name, kw); took += sum(tm) + end; feeds += tm
                else:
                    hyp, ms = run(s, x, kw); took += ms
                    parts = [run(s, x[:k], kw)[0] for k in range(8000, len(x), 8000)] if part.startswith("commands") else []
                k = errors(r, norm(hyp)); e += k; n += len(r); perfect += k == 0
                if k and part == "commands": samples.append([ref, hyp])
                for p in parts:
                    a, b = prefix_errors(r, norm(p)); pe += a; pn += b
            res[f"{part} {lang}"] = {"wer": round(100 * e / n, 2), "perfect": f"{perfect}/{c}", "speedup": round(audio / took, 1),
                **({"wrong words while speaking %": round(100 * pe / pn, 2)} if pn else {}),
                **({"feed ms median/p95": [round(float(np.percentile(feeds, q)), 1) for q in (50, 95)]} if feeds else {})}
            print(part, lang, res[f"{part} {lang}"], flush=True)
    res["mistakes"] = samples
    os.makedirs("out", exist_ok=True); json.dump(res, open(f"out/{name}.json", "w", encoding="utf8"), ensure_ascii=False, indent=1)
if __name__ == "__main__": main(sys.argv[1])
