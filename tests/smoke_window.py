# -*- coding: utf-8 -*-
"""启动冒烟：打开 exe，等页面加载，用 PrintWindow 抓窗口画面存 PNG 后结束进程。
只验证“能加载出界面、不是拒绝网络连接”，不做点击（本环境无法把窗口变前台）。"""
import ctypes, subprocess, time, sys, os
import ctypes.wintypes as wt
from PIL import Image

EXE = sys.argv[1] if len(sys.argv) > 1 else r"F:\新建文件夹 (2)\新建文件夹\2026-12-19-12-01-05\截屏标注工具\output\screen-annotator-全功能版.exe"
OUT_PNG = sys.argv[2] if len(sys.argv) > 2 else os.path.join(os.path.dirname(EXE), "smoke-全功能版.png")
try:
    fn = ctypes.windll.user32.SetProcessDpiAwarenessContext
    fn.argtypes = [ctypes.c_void_p]
    fn.restype = ctypes.c_int
    fn(ctypes.c_void_p(-4))
except Exception:
    pass
u = ctypes.windll.user32
g = ctypes.windll.gdi32

def find_window(pid):
    EP = ctypes.WINFUNCTYPE(ctypes.c_bool, wt.HWND, wt.LPARAM)
    found = []
    def cb(h, l):
        p = wt.DWORD(); u.GetWindowThreadProcessId(h, ctypes.byref(p))
        if p.value == pid and u.IsWindowVisible(h):
            ln = u.GetWindowTextLengthW(h); b = ctypes.create_unicode_buffer(ln + 1)
            u.GetWindowTextW(h, b, ln + 1)
            if b.value.strip(): found.append((h, b.value))
        return True
    u.EnumWindows(EP(cb), 0)
    return found[0] if found else None

def grab(hwnd):
    r = wt.RECT(); u.GetWindowRect(hwnd, ctypes.byref(r))
    w, ht = r.right - r.left, r.bottom - r.top
    hdc = u.GetWindowDC(hwnd); mem = g.CreateCompatibleDC(hdc)
    bmp = g.CreateCompatibleBitmap(hdc, w, ht); g.SelectObject(mem, bmp)
    u.PrintWindow(hwnd, mem, 2)
    class BI(ctypes.Structure):
        _fields_ = [('biSize', wt.DWORD), ('biWidth', wt.LONG), ('biHeight', wt.LONG),
                    ('biPlanes', wt.WORD), ('biBitCount', wt.WORD), ('biCompression', wt.DWORD),
                    ('biSizeImage', wt.DWORD), ('biXPelsPerMeter', wt.LONG), ('biYPelsPerMeter', wt.LONG),
                    ('biClrUsed', wt.DWORD), ('biClrImportant', wt.DWORD)]
    bi = BI(); bi.biSize = ctypes.sizeof(BI); bi.biWidth = w; bi.biHeight = -ht
    bi.biPlanes = 1; bi.biBitCount = 32; bi.biCompression = 0
    buf = ctypes.create_string_buffer(w * ht * 4)
    g.GetDIBits(mem, bmp, 0, ht, buf, ctypes.byref(bi), 0)
    img = Image.frombuffer('RGB', (w, ht), buf, 'raw', 'BGRX', 0, 1).copy()
    g.DeleteObject(bmp); g.DeleteDC(mem); u.ReleaseDC(hwnd, hdc)
    return r, img

p = subprocess.Popen([EXE], cwd=os.path.dirname(EXE))
print("PID", p.pid)
time.sleep(8)
w = find_window(p.pid)
if not w:
    print("FAIL 未找到窗口"); p.terminate(); sys.exit(1)
hwnd, title = w
r, img = grab(hwnd)
img.save(OUT_PNG, "PNG")
print("窗口:", title.encode('unicode_escape').decode(), "尺寸:", img.size, "已存:", OUT_PNG.encode('unicode_escape').decode())
ctypes.windll.kernel32.TerminateProcess(ctypes.windll.kernel32.OpenProcess(0x0001, False, p.pid), 0)
time.sleep(0.5)
print("DONE")
