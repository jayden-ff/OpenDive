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


log = open(os.path.join(OUT, "app.txt"), "w")
app = subprocess.Popen([sys.argv[1]], stdout=log, stderr=log)
for i in range(60):
    window = user.FindWindowW(None, "OpenDive")
    if window: break
    time.sleep(0.1)
print("window after", i / 10, "s, screen", WIDTH, user.GetSystemMetrics(1), flush=True)
for i in range(6):
    shot(f"1-setup-{i}")
    time.sleep(0.15)
time.sleep(2)
shot("2-setup")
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
print("still running:", app.poll() is None, flush=True)
app.kill()
