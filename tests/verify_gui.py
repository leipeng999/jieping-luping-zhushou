# -*- coding: utf-8 -*-
"""GUI 链路验证：用 AttachThreadInput 强制前置窗口后真实点击。
用法: python verify_gui.py <exe路径>
"""
import ctypes, subprocess, time, sys, os, glob
import ctypes.wintypes as wt
from PIL import Image, ImageChops

EXE = sys.argv[1] if len(sys.argv) > 1 else r"F:\新建文件夹 (2)\新建文件夹\2026-12-19-12-01-05\截屏标注工具\output\screen-annotator-真实链路版.exe"
OUT = r"F:\新建文件夹 (2)\新建文件夹\2026-12-19-12-01-05\截屏标注工具\output"
CAP = os.path.join(os.path.expanduser("~"), "Pictures", "截屏标注工具", "captures")

u = ctypes.windll.user32
g = ctypes.windll.gdi32
k = ctypes.windll.kernel32

def force_foreground(hwnd):
    """AttachThreadInput 强制前置"""
    fg = u.GetForegroundWindow()
    tid_fg = u.GetWindowThreadProcessId(fg, None)
    tid_me = u.GetWindowThreadProcessId(hwnd, None)
    tid_cur = k.GetCurrentThreadId()
    u.AttachThreadInput(tid_cur, tid_fg, True)
    u.AttachThreadInput(tid_cur, tid_me, True)
    u.BringWindowToTop(hwnd)
    u.SetForegroundWindow(hwnd)
    u.SetActiveWindow(hwnd)
    u.AttachThreadInput(tid_cur, tid_fg, False)
    u.AttachThreadInput(tid_cur, tid_me, False)
    time.sleep(0.8)
    return u.GetForegroundWindow() == hwnd

def find_window(pid):
    EP = ctypes.WINFUNCTYPE(ctypes.c_bool, wt.HWND, wt.LPARAM)
    found = []
    def cb(h, l):
        p = wt.DWORD(); u.GetWindowThreadProcessId(h, ctypes.byref(p))
        if p.value == pid and u.IsWindowVisible(h):
            ln = u.GetWindowTextLengthW(h); b = ctypes.create_unicode_buffer(ln+1)
            u.GetWindowTextW(h, b, ln+1)
            if b.value.strip(): found.append(h)
        return True
    u.EnumWindows(EP(cb), 0)
    return found[0] if found else None

def grab(hwnd):
    r = wt.RECT(); u.GetWindowRect(hwnd, ctypes.byref(r))
    w, ht = r.right-r.left, r.bottom-r.top
    hdc = u.GetWindowDC(hwnd); mem = g.CreateCompatibleDC(hdc)
    bmp = g.CreateCompatibleBitmap(hdc, w, ht); g.SelectObject(mem, bmp)
    u.PrintWindow(hwnd, mem, 2)
    class BI(ctypes.Structure):
        _fields_ = [('biSize',wt.DWORD),('biWidth',wt.LONG),('biHeight',wt.LONG),
                    ('biPlanes',wt.WORD),('biBitCount',wt.WORD),('biCompression',wt.DWORD),
                    ('biSizeImage',wt.DWORD),('biXPelsPerMeter',wt.LONG),('biYPelsPerMeter',wt.LONG),
                    ('biClrUsed',wt.DWORD),('biClrImportant',wt.DWORD)]
    bi = BI(); bi.biSize=ctypes.sizeof(BI); bi.biWidth=w; bi.biHeight=-ht
    bi.biPlanes=1; bi.biBitCount=32; bi.biCompression=0
    buf = ctypes.create_string_buffer(w*ht*4)
    g.GetDIBits(mem, bmp, 0, ht, buf, ctypes.byref(bi), 0)
    img = Image.frombuffer('RGB',(w,ht),buf,'raw','BGRX',0,1).copy()
    g.DeleteObject(bmp); g.DeleteDC(mem); u.ReleaseDC(hwnd, hdc)
    return r, img

def click(x, y):
    u.SetCursorPos(x, y); time.sleep(0.2)
    u.mouse_event(0x0002,0,0,0,0); time.sleep(0.08); u.mouse_event(0x0004,0,0,0,0)

def drag(x1,y1,x2,y2):
    u.SetCursorPos(x1,y1); time.sleep(0.2); u.mouse_event(0x0002,0,0,0,0); time.sleep(0.2)
    for i in range(1,9):
        u.SetCursorPos(int(x1+(x2-x1)*i/8), int(y1+(y2-y1)*i/8)); time.sleep(0.06)
    u.mouse_event(0x0004,0,0,0,0)

before = set(glob.glob(os.path.join(CAP, "annot_*.png")))
p = subprocess.Popen([EXE], cwd=OUT); print("PID", p.pid)
time.sleep(6)
h = find_window(p.pid)
if not h: print("FAIL 无窗口"); sys.exit(1)
ok = force_foreground(h)
print("强制前置:", ok, "当前前台:", u.GetForegroundWindow()==h)
if not ok:
    print("WARN 仍非前台，尝试继续")

r, img0 = grab(h)
# 截屏按钮 (160,113)
click(r.left+160, r.top+113); time.sleep(3)
_, img1 = grab(h)
d1 = ImageChops.difference(img0.convert('RGB'), img1.convert('RGB')).getbbox()
print("截屏后变化:", d1 is not None)
if d1:
    img1.save(os.path.join(OUT, "_v_shot.png"))
# 马赛克 (635,113) + 拖动
click(r.left+635, r.top+113); time.sleep(0.5)
drag(r.left+300, r.top+300, r.left+470, r.top+420); time.sleep(1)
_, img2 = grab(h)
d2 = ImageChops.difference(img1.convert('RGB'), img2.convert('RGB')).getbbox()
print("打码后变化:", d2 is not None)
if d2: img2.save(os.path.join(OUT, "_v_mosaic.png"))
# 保存按钮：工具栏右侧，先用 Ctrl+S（如果绑了）; 否则尝试点最右
u.keybd_event(0x11,0,0,0); u.keybd_event(0x53,0,0,0); u.keybd_event(0x53,0,2,0); u.keybd_event(0x11,0,2,0)
time.sleep(2)
after = set(glob.glob(os.path.join(CAP, "annot_*.png")))
new = after - before
print("保存新增文件:", [os.path.basename(x) for x in new])
if new: print("字节:", os.path.getsize(list(new)[0]))

k.TerminateProcess(k.OpenProcess(0x0001,False,p.pid), 0)
print("=== 判定:", "PASS" if (d1 and d2 and new) else "PARTIAL", "===")
