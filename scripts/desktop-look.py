"""Open the real app on a real Windows desktop, take pictures of it and count the notch's frames.

python scripts/desktop-look.py path/to/opendive.exe results
"""
import ctypes
import hashlib
import os
import subprocess
import sys
import time

from PIL import ImageGrab

OUT = os.path.join(os.path.abspath(sys.argv[2]), "look")
os.makedirs(OUT, exist_ok=True)
user = ctypes.windll.user32
user.SetProcessDPIAware()
WIDTH = user.GetSystemMetrics(0)


def shot(name):
    ImageGrab.grab().save(os.path.join(OUT, name + ".png"))


def click(x, y):
    user.SetCursorPos(int(x), int(y))
    time.sleep(0.1)
    user.mouse_event(2, 0, 0, 0, 0)
    user.mouse_event(4, 0, 0, 0, 0)


def write(line):
    for ch in line:
        code = user.VkKeyScanW(ord(ch))
        shift = code >> 8 & 1
        if shift: user.keybd_event(16, 0, 0, 0)
        user.keybd_event(code & 255, 0, 0, 0)
        user.keybd_event(code & 255, 0, 2, 0)
        if shift: user.keybd_event(16, 0, 2, 0)
        time.sleep(0.05)


def frames(seconds, name):
    """Different pictures of the notch, and how many pictures were taken at all."""
    box = (WIDTH // 2 - 260, 0, WIDTH // 2 + 260, 60)
    seen, taken, last = 0, 0, None
    start = time.perf_counter()
    while time.perf_counter() - start < seconds:
        now = hashlib.md5(ImageGrab.grab(box).tobytes()).digest()
        taken += 1
        seen += now != last
        last = now
    print(f"{name}: {seen / seconds:.0f} different frames/s of {taken / seconds:.0f} taken/s", flush=True)


class Rect(ctypes.Structure):
    _fields_ = [(n, ctypes.c_long) for n in ("left", "top", "right", "bottom")]


ENV = dict(os.environ, OPENDIVE_CAPTURE_OVERLAYS="1", OPENDIVE_FRAMES="1")


class Video:
    """Everything on the screen, the arrows included, at 60 pictures a second."""

    def __init__(self, name):
        import imageio_ffmpeg
        self.path = os.path.join(OUT, name + ".mp4")
        self.log = open(os.path.join(OUT, name + ".txt"), "w")
        self.run = subprocess.Popen([imageio_ffmpeg.get_ffmpeg_exe(), "-y", "-f", "gdigrab", "-framerate", "60", "-draw_mouse", "1",
                                     "-i", "desktop", "-c:v", "libx264", "-preset", "ultrafast", "-crf", "17", "-pix_fmt", "yuv420p",
                                     self.path], stdin=subprocess.PIPE, stdout=self.log, stderr=self.log)
        time.sleep(1.5)

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.run.stdin.write(b"q")
        self.run.stdin.close()
        self.run.wait(30)


def clear_desk():
    subprocess.run(["powershell", "-NoProfile", "-Command", "(New-Object -ComObject Shell.Application).MinimizeAll()"])
    time.sleep(1)


def speak(name, sentence, film=True, *more):
    print("==", name, sentence, flush=True)
    def run():
        done = subprocess.run([sys.argv[1], "speak", sentence, *more], env=ENV, capture_output=True, encoding="utf-8", errors="replace", timeout=90)
        print(done.stdout[-1500:], "\n".join(l for l in done.stderr.splitlines() if l.startswith("frames")), flush=True)
    try:
        if film:
            with Video(name):
                run()
        else:
            run()
    except Exception as error:
        print("failed:", error, flush=True)


clear_desk()
speak("many-early", "Öffne den Rechner und dann öffne Wikipedia und such nach Berlin und dann scroll runter", False)
os.system("taskkill /f /im msedge.exe >nul 2>&1")
os.system("taskkill /f /im CalculatorApp.exe >nul 2>&1")
clear_desk()
speak("many", "Öffne den Rechner und dann öffne Wikipedia und such nach Berlin und dann scroll runter")
os.system("taskkill /f /im msedge.exe >nul 2>&1")
os.system("taskkill /f /im CalculatorApp.exe >nul 2>&1")
clear_desk()
speak("one-start", "Öffne den Rechner", False)
time.sleep(1)
os.system("taskkill /f /im CalculatorApp.exe >nul 2>&1")
os.system("taskkill /f /im win32calc.exe >nul 2>&1")
clear_desk()
speak("one", "Öffne den Rechner")
shot("0-calculator")
os.system("taskkill /f /im CalculatorApp.exe >nul 2>&1")
clear_desk()

log = open(os.path.join(OUT, "app.txt"), "w")
app = subprocess.Popen([sys.argv[1]], stdout=log, stderr=log, env=ENV)
for i in range(60):
    window = user.FindWindowW(None, "OpenDive")
    if window: break
    time.sleep(0.1)
print("found after", i / 10, "s, screen", WIDTH, user.GetSystemMetrics(1), flush=True)
for i in range(250):
    if "first frame took" in open(log.name, encoding="utf-8", errors="replace").read(): break
    time.sleep(0.1)
print("first picture after", i / 10, "s, visible", user.IsWindowVisible(window), "minimized", user.IsIconic(window), flush=True)
time.sleep(1.5)
shot("1-setup")
user.ShowWindow(window, 9)
user.SetForegroundWindow(window)
time.sleep(1)
shot("2-setup")
user.SetWindowPos(window, 0, 0, 40, 1020, 700, 0)
time.sleep(2)
shot("2-setup-small")
rect = Rect()
user.GetWindowRect(window, ctypes.byref(rect))
scale = user.GetDpiForWindow(window) / 96
print("window", rect.left, rect.top, rect.right, rect.bottom, "scale", scale, flush=True)
click(rect.right - 100 * scale, rect.bottom - 34 * scale)  # Skip setup
time.sleep(0.12)
shot("3-home-arriving")
time.sleep(1.5)
shot("4-home")
frames(1, "resting notch")
# Typing starts tasks live, as speech does. This one needs no model.
click(rect.left + 500 * scale, rect.bottom - 122 * scale)
time.sleep(0.3)
write("what is 128 times 46")
shot("5-typed")
user.keybd_event(13, 0, 0, 0)
user.keybd_event(13, 0, 2, 0)
frames(1.5, "working notch")
shot("6-ran")
time.sleep(2)
shot("7-ran-later")
for key in (0x12, 0x10, 0x20): user.keybd_event(key, 0, 0, 0)  # Alt+Shift+Space
for key in (0x20, 0x10, 0x12): user.keybd_event(key, 0, 2, 0)
frames(1.5, "listening notch")
shot("8-listening")
time.sleep(5)
with Video("app"):
    time.sleep(3)
print("still running:", app.poll() is None, flush=True)
app.kill()
log.close()
print("\n".join(l.strip() for l in open(log.name, encoding="utf-8", errors="replace") if l.startswith("frames")), flush=True)
