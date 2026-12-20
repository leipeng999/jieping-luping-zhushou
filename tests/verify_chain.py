# -*- coding: utf-8 -*-
"""自动验证：截屏 -> 打码 -> 保存 真实链路。
用法：python verify_chain.py <exe路径>
依赖：Pillow（已装）。通过 PrintWindow 抓窗口，不用管前台。
"""
import ctypes, subprocess, time, sys, os, glob
import ctypes.wintypes as wt
from PIL import Image, ImageChops

EXE = sys.argv[1] if len(sys.argv) > 1 else r"F:\新建文件夹 (2)\新建文件夹\2026-12-19-12-01-05\截屏标注工具\output\screen-annotator-真实链路版.exe"
OUT = r"F:\新建文件夹 (2)\新建文件夹\2026-12-19-12-01-05\截屏标注工具\output"
CAP_DIR = os.path.join(os.path.expanduser("~"), "Pictures", "截屏标注工具", "captures")

user32 = ctypes.windll.user32
gdi32 = ctypes.windll.gdi32

def grab(hwnd):
    r = wt.RECT(); user32.GetWindowRect(hwnd, ctypes.byref(r))
    w, ht = r.right - r.left, r.bottom - r.top
    hdc = user32.GetWindowDC(hwnd); mem = gdi32.CreateCompatibleDC(hdc)
    bmp = gdi32.CreateCompatibleBitmap(hdc, w, ht); gdi32.SelectObject(mem, bmp)
    user32.PrintWindow(hwnd, mem, 2)
    class BI(ctypes.Structure):
        _fields_ = [('biSize', wt.DWORD), ('biWidth', wt.LONG), ('biHeight', wt.LONG),
                    ('biPlanes', wt.WORD), ('biBitCount', wt.WORD), ('biCompression', wt.DWORD),
                    ('biSizeImage', wt.DWORD), ('biXPelsPerMeter', wt.LONG), ('biYPelsPerMeter', wt.LONG),
                    ('biClrUsed', wt.DWORD), ('biClrImportant', wt.DWORD)]
    bi = BI(); bi.biSize = ctypes.sizeof(BI); bi.biWidth = w; bi.biHeight = -ht
    bi.biPlanes = 1; bi.biBitCount = 32; bi.biCompression = 0
    buf = ctypes.create_string_buffer(w * ht * 4)
    gdi32.GetDIBits(mem, bmp, 0, ht, buf, ctypes.byref(bi), 0)
    img = Image.frombuffer('RGB', (w, ht), buf, 'raw', 'BGRX', 0, 1).copy()
    gdi32.DeleteObject(bmp); gdi32.DeleteDC(mem); user32.ReleaseDC(hwnd, hdc)
    return r, img

def find_window(pid):
    EP = ctypes.WINFUNCTYPE(ctypes.c_bool, wt.HWND, wt.LPARAM)
    found = []
    def cb(h, l):
        p = wt.DWORD(); user32.GetWindowThreadProcessId(h, ctypes.byref(p))
        if p.value == pid and user32.IsWindowVisible(h):
            ln = user32.GetWindowTextLengthW(h); buf = ctypes.create_unicode_buffer(ln + 1)
            user32.GetWindowTextW(h, buf, ln + 1)
            if buf.value.strip(): found.append(h)
        return True
    user32.EnumWindows(EP(cb), 0)
    return found[0] if found else None

def click(sx, sy):
    user32.SetCursorPos(sx, sy); time.sleep(0.2)
    user32.mouse_event(0x0002, 0, 0, 0, 0); time.sleep(0.08)
    user32.mouse_event(0x0004, 0, 0, 0, 0)

def drag(x1, y1, x2, y2):
    user32.SetCursorPos(x1, y1); time.sleep(0.2)
    user32.mouse_event(0x0002, 0, 0, 0, 0); time.sleep(0.2)
    steps = 8
    for i in range(1, steps + 1):
        user32.SetCursorPos(int(x1 + (x2 - x1) * i / steps), int(y1 + (y2 - y1) * i / steps))
        time.sleep(0.05)
    user32.mouse_event(0x0004, 0, 0, 0, 0)

# 记录保存前的 annot_ 文件
before_annot = set(glob.glob(os.path.join(CAP_DIR, "annot_*.png")))

p = subprocess.Popen([EXE], cwd=OUT)
print("启动 PID", p.pid)
time.sleep(6)
h = find_window(p.pid)
if not h:
    print("FAIL: 未找到窗口"); p.terminate(); sys.exit(1)
r, img0 = grab(h)
print("窗口", r.left, r.top, r.right - r.left, r.bottom - r.top)

# 1) 点截屏按钮（工具栏最左"截屏"，相对窗口 x≈160,y≈113）
click(r.left + 160, r.top + 113)
time.sleep(3)
_, img1 = grab(h)
d1 = ImageChops.difference(img0.convert('RGB'), img1.convert('RGB')).getbbox()
print("截屏后画面变化:", d1 is not None)
if d1 is None:
    print("FAIL: 点截屏后画面无变化"); p.terminate(); sys.exit(1)

# 2) 选马赛克工具（工具栏第8个"田字格"，相对窗口 x≈635,y≈113），再在画布上拖一块
click(r.left + 635, r.top + 113)
time.sleep(0.5)
drag(r.left + 300, r.top + 300, r.left + 460, r.top + 400)
time.sleep(1)
_, img2 = grab(h)
d2 = ImageChops.difference(img1.convert('RGB'), img2.convert('RGB')).getbbox()
print("打码后画面变化:", d2 is not None)

# 3) 点保存（工具栏最右第二个，约 x=1010 相对窗口）
click(r.left + 1010, r.top + 100)
time.sleep(2)
after_annot = set(glob.glob(os.path.join(CAP_DIR, "annot_*.png")))
new = after_annot - before_annot
print("保存后新增文件:", [os.path.basename(x) for x in new])
if new:
    f = list(new)[0]
    print("文件字节:", os.path.getsize(f))

# 收尾
ctypes.windll.kernel32.TerminateProcess(ctypes.windll.kernel32.OpenProcess(0x0001, False, p.pid), 0)
print("=== 判定 ===")
ok = d1 is not None and d2 is not None and len(new) > 0
print("PASS" if ok else "FAIL")
sys.exit(0 if ok else 1)
