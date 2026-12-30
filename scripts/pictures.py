"""Take the README's pictures of the real app on a real Windows desktop.

python scripts/pictures.py path/to/opendive.exe results
"""
import ctypes, os, subprocess, sys, time, wave
from PIL import ImageGrab

OUT = os.path.join(os.path.abspath(sys.argv[2]), "pictures")
os.makedirs(OUT, exist_ok=True)
user = ctypes.windll.user32
user.SetProcessDPIAware()
ENV = dict(os.environ, OPENDIVE_CAPTURE_OVERLAYS="1")

class Rect(ctypes.Structure):
    _fields_ = [(n, ctypes.c_long) for n in ("left", "top", "right", "bottom")]

def keys(*codes):
    for k in codes: user.keybd_event(k, 0, 0, 0)
    for k in reversed(codes): user.keybd_event(k, 0, 2, 0)

def click(x, y):
    user.SetCursorPos(int(x), int(y)); time.sleep(.1)
    user.mouse_event(2, 0, 0, 0, 0); user.mouse_event(4, 0, 0, 0, 0)

# Fetches the speech recognizer, so that the app does not ask for it.
with wave.open("silence.wav", "wb") as w:
    w.setnchannels(1); w.setsampwidth(2); w.setframerate(16000); w.writeframes(b"\0\0" * 32000)
print(subprocess.run([sys.argv[1], "speak", "hello", "--wav", "silence.wav"], capture_output=True, encoding="utf-8", errors="replace", timeout=400).stdout[-400:])
subprocess.run(["powershell", "-NoProfile", "-Command", "(New-Object -ComObject Shell.Application).MinimizeAll()"])
app = subprocess.Popen([sys.argv[1]], env=ENV, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, stdin=subprocess.DEVNULL)
time.sleep(12)
window = user.FindWindowW(None, "OpenDive")
user.ShowWindow(window, 9); user.SetForegroundWindow(window)
user.SetWindowPos(window, 0, 0, 40, 1020, 670, 0)
time.sleep(2)
r = Rect(); user.GetWindowRect(window, ctypes.byref(r))
def shot(name, whole=False):
    ImageGrab.grab(None if whole else (r.left, r.top, r.right, r.bottom)).save(os.path.join(OUT, name + ".png"))
shot("setup")
click(r.right - 100, r.bottom - 34)
time.sleep(2.5)
shot("home"); shot("home-whole", True)
def run(text, name, wait):
    subprocess.run(["powershell", "-NoProfile", "-Command", "Set-Clipboard -Value $env:SAY"], env=dict(os.environ, SAY=text))
    user.ShowWindow(window, 9); user.SetForegroundWindow(window); time.sleep(.5)
    click(r.left + 500, r.bottom - 115); time.sleep(.3)
    keys(0x11, 0x56); time.sleep(.2); keys(0x0D)
    time.sleep(1); shot(name + "-1", True); time.sleep(wait); shot(name + "-2", True)
    user.ShowWindow(window, 9); user.SetForegroundWindow(window); time.sleep(1); shot(name)
run("Open the calculator and calculate 128 times 46", "calculator", 4)
run("Open Wikipedia and search for Berlin and scroll down", "wikipedia", 6)
click(r.left + 80, r.top + 170); time.sleep(1.5); shot("settings")
app.kill()
