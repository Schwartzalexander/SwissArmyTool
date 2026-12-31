"""Exercise a disposable copy of the real EXE. Restores AC/DC display settings.

Run: python tests/windows_smoke.py path/to/SwissArmyTool.exe
"""
import ctypes as c
from ctypes import wintypes as w
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import time
import uuid

u = c.WinDLL("user32", use_last_error=True)
u.FindWindowW.argtypes = [w.LPCWSTR, w.LPCWSTR]
u.FindWindowW.restype = w.HWND
u.GetDlgItem.argtypes = [w.HWND, c.c_int]
u.GetDlgItem.restype = w.HWND
u.GetWindow.argtypes = [w.HWND, w.UINT]
u.GetWindow.restype = w.HWND
u.SendMessageW.argtypes = [w.HWND, w.UINT, w.WPARAM, w.LPARAM]
u.SendMessageW.restype = w.LPARAM
u.GetWindowRect.argtypes = [w.HWND, c.POINTER(w.RECT)]
u.GetWindowLongW.argtypes = [w.HWND, c.c_int]
callback = c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
u.CreateDesktopW.argtypes = [w.LPCWSTR, w.LPCWSTR, c.c_void_p, w.DWORD, w.DWORD, c.c_void_p]
u.CreateDesktopW.restype = w.HANDLE
u.EnumDesktopWindows.argtypes = [w.HANDLE, callback, w.LPARAM]
u.CloseDesktop.argtypes = [w.HANDLE]
u.GetWindowThreadProcessId.argtypes = [w.HWND, c.POINTER(w.DWORD)]
u.IsWindowVisible.argtypes = [w.HWND]

def windows(pid):
    found = []
    @callback
    def visit(hwnd, _):
        process = w.DWORD()
        u.GetWindowThreadProcessId(hwnd, c.byref(process))
        if process.value == pid:
            found.append(hwnd)
        return True
    u.EnumDesktopWindows(desktop, visit, 0)
    return found

def wait_for(predicate):
    deadline = time.monotonic() + 6
    while time.monotonic() < deadline:
        result = predicate()
        if result:
            return result
        time.sleep(0.05)
    details = ""
    if "process" in globals() and "class_name" in globals() and "value" in globals():
        details = f"; process={process.poll()}, windows={[(class_name(h), get_text(h)) for h in windows(process.pid)]}"
    raise AssertionError("Windows UI operation timed out" + details)

def rect(hwnd):
    r = w.RECT()
    assert u.GetWindowRect(hwnd, c.byref(r))
    return r.left, r.top, r.right, r.bottom

def command(hwnd, n):
    u.SendMessageW(hwnd, 0x0111, n, 0)

def get_text(hwnd):
    result = c.create_unicode_buffer(1024)
    u.SendMessageW(hwnd, 0x000D, len(result), c.addressof(result))  # WM_GETTEXT
    return result.value

def screenshot(hwnd, name):
    if "--screenshots" not in sys.argv:
        return
    from PIL import Image
    g = c.WinDLL("gdi32", use_last_error=True)
    u.GetWindowDC.argtypes = [w.HWND]
    u.GetWindowDC.restype = w.HDC
    u.ReleaseDC.argtypes = [w.HWND, w.HDC]
    u.PrintWindow.argtypes = [w.HWND, w.HDC, w.UINT]
    g.CreateCompatibleDC.argtypes = [w.HDC]
    g.CreateCompatibleDC.restype = w.HDC
    g.CreateCompatibleBitmap.argtypes = [w.HDC, c.c_int, c.c_int]
    g.CreateCompatibleBitmap.restype = w.HBITMAP
    g.SelectObject.argtypes = [w.HDC, w.HANDLE]
    g.SelectObject.restype = w.HANDLE
    g.DeleteObject.argtypes = [w.HANDLE]
    g.DeleteDC.argtypes = [w.HDC]
    class HEADER(c.Structure):
        _fields_ = [("size", w.DWORD), ("width", w.LONG), ("height", w.LONG),
                    ("planes", w.WORD), ("bits", w.WORD), ("compression", w.DWORD),
                    ("imagesize", w.DWORD), ("x", w.LONG), ("y", w.LONG),
                    ("colors", w.DWORD), ("important", w.DWORD)]
    g.GetDIBits.argtypes = [w.HDC, w.HBITMAP, w.UINT, w.UINT, c.c_void_p, c.c_void_p, w.UINT]
    left, top, right, bottom = rect(hwnd)
    width, height = right - left, bottom - top
    source = u.GetWindowDC(hwnd)
    dc = g.CreateCompatibleDC(source)
    bitmap = g.CreateCompatibleBitmap(source, width, height)
    previous = g.SelectObject(dc, bitmap)
    try:
        assert u.PrintWindow(hwnd, dc, 0)
        g.SelectObject(dc, previous)
        header = HEADER(c.sizeof(HEADER), width, -height, 1, 32, 0, width*height*4, 0, 0, 0, 0)
        pixels = c.create_string_buffer(width*height*4)
        assert g.GetDIBits(dc, bitmap, 0, height, pixels, c.byref(header), 0)
        Image.frombuffer("RGB", (width, height), pixels, "raw", "BGRX", 0, 1).save(work / name)
    finally:
        g.SelectObject(dc, previous)
        g.DeleteObject(bitmap)
        g.DeleteDC(dc)
        u.ReleaseDC(hwnd, source)

def power(*args):
    return subprocess.check_output(["powercfg.exe", *args], creationflags=0x08000000)

old = re.findall(rb"0x([0-9a-fA-F]+)", power("/query", "SCHEME_CURRENT", "SUB_VIDEO", "VIDEOIDLE"))[-2:]
assert len(old) == 2
root = Path(os.environ["TEMP"]) / "opencode"
root.mkdir(exist_ok=True)
work = Path(tempfile.mkdtemp(prefix="swissarmytool-smoke-", dir=root))
exe = work / "SwissArmyTool.exe"
shutil.copy2(sys.argv[1], exe)
folders = [work / "ICA one", work / "ICA two"]
for folder in folders:
    folder.mkdir()
    (folder / "baseline.ica").write_text("[WFClient]\n")
    (folder / "keep.txt").write_text("not an ICA file")
    (folder / "nested").mkdir()
    (folder / "nested" / "keep.ica").write_text("[WFClient]\n")
(work / "config.json").write_text(json.dumps({
    "last_timer_minutes": 4321,
    "ica": {"enabled": False, "folders": [str(p) for p in folders],
            "max_age_seconds": 1, "delete_old": False, "delete_age_seconds": 2}
}), encoding="utf-8")
desktop_name = "SwissArmyToolTest" + uuid.uuid4().hex
desktop = u.CreateDesktopW(desktop_name, None, None, 0, 0x10000000, None)
assert desktop, c.get_last_error()
u.SetThreadDesktop.argtypes = [w.HANDLE]
assert u.SetThreadDesktop(desktop), c.get_last_error()
class STARTUPINFO(c.Structure):
    _fields_ = [
        ("cb", w.DWORD), ("reserved", w.LPWSTR), ("desktop", w.LPWSTR), ("title", w.LPWSTR),
        ("x", w.DWORD), ("y", w.DWORD), ("cx", w.DWORD), ("cy", w.DWORD),
        ("charsx", w.DWORD), ("charsy", w.DWORD), ("fill", w.DWORD), ("flags", w.DWORD),
        ("show", w.WORD), ("reservedsize", w.WORD), ("reservedbytes", c.c_void_p),
        ("stdin", w.HANDLE), ("stdout", w.HANDLE), ("stderr", w.HANDLE),
    ]
class PROCESS_INFORMATION(c.Structure):
    _fields_ = [("process", w.HANDLE), ("thread", w.HANDLE), ("pid", w.DWORD), ("tid", w.DWORD)]
k = c.WinDLL("kernel32", use_last_error=True)
k.CreateProcessW.argtypes = [w.LPCWSTR, w.LPWSTR, c.c_void_p, c.c_void_p, w.BOOL, w.DWORD, c.c_void_p, w.LPCWSTR, c.POINTER(STARTUPINFO), c.POINTER(PROCESS_INFORMATION)]
k.WaitForSingleObject.argtypes = [w.HANDLE, w.DWORD]
k.GetExitCodeProcess.argtypes = [w.HANDLE, c.POINTER(w.DWORD)]
k.TerminateProcess.argtypes = [w.HANDLE, w.UINT]
k.CloseHandle.argtypes = [w.HANDLE]
info = STARTUPINFO()
info.cb = c.sizeof(info)
info.desktop = desktop_name
proc = PROCESS_INFORMATION()
assert k.CreateProcessW(str(exe), None, None, None, False, 0, None, str(work), c.byref(info), c.byref(proc)), c.get_last_error()
class Process:
    pid = proc.pid
    @property
    def returncode(self):
        return self.poll()
    def poll(self):
        code = w.DWORD()
        k.GetExitCodeProcess(proc.process, c.byref(code))
        return None if code.value == 259 else code.value
    def wait(self, timeout):
        if k.WaitForSingleObject(proc.process, int(timeout*1000)) != 0:
            raise subprocess.TimeoutExpired(str(exe), timeout)
        return self.poll()
    def terminate(self):
        k.TerminateProcess(proc.process, 1)
process = Process()
try:
    hidden = wait_for(lambda: windows(process.pid))
    hidden = hidden[0]
    u.SendMessageW(hidden, 0x0401, 1, 0x0202)  # tray left-click
    popup = wait_for(lambda: next((h for h in windows(process.pid) if u.IsWindowVisible(h)), None))
    u.SetWindowPos.argtypes = [w.HWND, w.HWND, c.c_int, c.c_int, c.c_int, c.c_int, w.UINT]
    u.SetWindowPos(popup, None, 100, 100, 0, 0, 0x0015)
    before = rect(popup)
    screenshot(popup, "popup-de.png")
    edit = u.GetDlgItem(popup, 100)
    assert edit
    assert u.GetDlgItem(popup, 113) and u.GetDlgItem(popup, 114)
    assert get_text(u.GetDlgItem(popup, 113)) == "1 min"
    assert get_text(u.GetDlgItem(popup, 114)) == "10 min"
    u.GetDlgItemTextW.argtypes = [w.HWND, c.c_int, w.LPWSTR, c.c_int]
    u.SendMessageW(popup, 0x0111, 113, 0)
    display_timeouts = [int(value, 16) for value in re.findall(
        rb"0x([0-9a-fA-F]+)", power("/query", "SCHEME_CURRENT", "SUB_VIDEO", "VIDEOIDLE"))[-2:]]
    assert display_timeouts == [60, 60], display_timeouts
    screenshot(popup, "timeout-one-active.png")
    u.SendMessageW(popup, 0x0111, 114, 0)
    display_timeouts = [int(value, 16) for value in re.findall(
        rb"0x([0-9a-fA-F]+)", power("/query", "SCHEME_CURRENT", "SUB_VIDEO", "VIDEOIDLE"))[-2:]]
    assert display_timeouts == [600, 600], display_timeouts
    screenshot(popup, "timeout-default-active.png")
    power("/change", "monitor-timeout-ac", "5")
    power("/change", "monitor-timeout-dc", "5")
    time.sleep(1.2)  # App refreshes external power-plan changes while the popup is open.
    screenshot(popup, "timeout-other.png")
    if "--screenshots" in sys.argv:
        from PIL import Image
        one_image = Image.open(work / "timeout-one-active.png").convert("RGB")
        default_image = Image.open(work / "timeout-default-active.png").convert("RGB")
        other_image = Image.open(work / "timeout-other.png").convert("RGB")
        one_blue = one_image.getpixel((236, 173))
        default_blue = default_image.getpixel((312, 173))
        other_one = other_image.getpixel((236, 173))
        other_default = other_image.getpixel((312, 173))
        assert one_blue[2] > one_blue[0] + 60 and one_blue[2] > one_blue[1] + 50, one_blue
        assert default_blue[2] > default_blue[0] + 60 and default_blue[2] > default_blue[1] + 50, default_blue
        assert other_one[2] < other_one[0] + 60, other_one
        assert other_default[2] < other_default[0] + 60, other_default
    buffer = c.create_unicode_buffer(32)
    u.GetWindowTextW.argtypes = [w.HWND, w.LPWSTR, c.c_int]
    u.GetWindowTextW(edit, buffer, 32)
    assert buffer.value == "4321", buffer.value
    u.SendMessageW(edit, 0x00B1, 0, -1)  # EM_SETSEL: select all
    for ch in "47":
        u.SendMessageW(edit, 0x0102, ord(ch), 0)  # WM_CHAR: real edit notifications
    wait_for(lambda: json.loads((work / "config.json").read_text())["last_timer_minutes"] == 47)
    start = u.GetDlgItem(popup, 101)
    select = u.GetDlgItem(popup, 111)
    unit = u.GetDlgItem(popup, 112)
    frame = u.GetDlgItem(popup, 120)
    assert select and unit and frame
    assert u.SendMessageW(select, 0x0146, 0, 0) == 3  # CB_GETCOUNT
    assert u.SendMessageW(select, 0x0147, 0, 0) == 0  # default: Sleep
    row_rects = [rect(h) for h in (frame, unit, select, start)]
    assert len({r[1] for r in row_rects}) == 1, row_rects
    assert len({r[3] for r in row_rects}) == 1, row_rects
    assert rect(frame)[2] - rect(frame)[0] == 76
    g = c.WinDLL("gdi32", use_last_error=True)
    u.GetDC.argtypes = [w.HWND]
    u.GetDC.restype = w.HDC
    u.ReleaseDC.argtypes = [w.HWND, w.HDC]
    g.SelectObject.argtypes = [w.HDC, w.HANDLE]
    g.SelectObject.restype = w.HANDLE
    g.GetTextExtentPoint32W.argtypes = [w.HDC, w.LPCWSTR, c.c_int, c.POINTER(w.SIZE)]
    dc = u.GetDC(edit)
    old_font = g.SelectObject(dc, u.SendMessageW(edit, 0x0031, 0, 0))
    try:
        for label, available in (("10080", rect(edit)[2] - rect(edit)[0]),
                                 ("min", 32), ("Herunterfahren", 150 - 28), ("Starten", 76 - 8)):
            size = w.SIZE()
            assert g.GetTextExtentPoint32W(dc, label, len(label), c.byref(size))
            assert size.cx <= available, (label, size.cx, available)
    finally:
        g.SelectObject(dc, old_font)
        u.ReleaseDC(edit, dc)
    for index, name in enumerate(("sleep", "hibernate", "shutdown")):
        u.SendMessageW(select, 0x014E, index, 0)  # CB_SETCURSEL
        command(popup, 111 | (1 << 16))  # CBN_SELCHANGE
        assert json.loads((work / "config.json").read_text())["last_power_action"] == name
    # Reopening must restore the saved choice, without executing any power action.
    u.SendMessageW(popup, 0x0010, 0, 0)
    u.SendMessageW(hidden, 0x0401, 1, 0x0202)
    popup = wait_for(lambda: next((h for h in windows(process.pid) if u.IsWindowVisible(h)), None))
    u.SetWindowPos(popup, None, 100, 100, 0, 0, 0x0015)
    assert rect(popup) == before
    select = u.GetDlgItem(popup, 111)
    assert u.SendMessageW(select, 0x0147, 0, 0) == 2
    start = u.GetDlgItem(popup, 101)
    assert u.GetWindowLongW(start, -16) & 0xF == 0xB, "Button is not owner-drawn"
    # The actual painting is covered by the Rust GDI unit test.
    command(popup, 101)
    wait_for(lambda: u.GetDlgItem(popup, 102))
    assert rect(popup) == before, "Start changed position or size"
    assert not u.GetDlgItem(popup, 100), "Input remains visible"
    assert json.loads((work / "config.json").read_text())["last_timer_minutes"] == 47
    # Validate that the counter is updated without replacing the window.
    counter = u.GetDlgItem(popup, 110)
    u.GetWindowTextW(counter, buffer, 32)
    assert " bis Herunterfahren" in buffer.value, buffer.value
    initial_count = buffer.value
    def countdown_changed():
        u.GetWindowTextW(counter, buffer, 32)
        return initial_count != buffer.value
    wait_for(countdown_changed)
    command(popup, 102)
    wait_for(lambda: u.GetDlgItem(popup, 100))
    assert rect(popup) == before, "Stop changed position or size"
    u.GetWindowTextW(u.GetDlgItem(popup, 100), buffer, 32)
    assert buffer.value == "47", "Last timer value was lost"
    assert u.SendMessageW(u.GetDlgItem(popup, 111), 0x0147, 0, 0) == 2
    # TrackPopupMenu runs a nested message loop, so post rather than send.
    u.PostMessageW.argtypes = [w.HWND, w.UINT, w.WPARAM, w.LPARAM]
    u.GetClassNameW.argtypes = [w.HWND, w.LPWSTR, c.c_int]
    def class_name(hwnd):
        value = c.create_unicode_buffer(256)
        u.GetClassNameW(hwnd, value, len(value))
        return value.value
    u.PostMessageW(hidden, 0x0401, 1, 0x0205)
    menu_window = wait_for(lambda: next((h for h in windows(process.pid) if class_name(h) == "#32768"), None))
    menu = u.SendMessageW(menu_window, 0x01E1, 0, 0)  # MN_GETHMENU
    u.GetMenuStringW.argtypes = [w.HMENU, w.UINT, w.LPWSTR, c.c_int, w.UINT]
    menu_labels = []
    for index in range(2):
        value = c.create_unicode_buffer(128)
        u.GetMenuStringW(menu, index, value, len(value), 0x400)
        menu_labels.append(value.value)
    assert menu_labels == ["Einstellungen", "Beenden"], menu_labels
    u.PostMessageW(hidden, 0x001F, 0, 0)  # WM_CANCELMODE
    wait_for(lambda: not any(class_name(h) == "#32768" for h in windows(process.pid)))
    command(hidden, 106)
    settings = wait_for(lambda: next((h for h in windows(process.pid) if u.GetDlgItem(h, 130)), None))
    assert u.IsWindowVisible(settings)
    tabs = u.GetDlgItem(settings, 130)
    assert u.SendMessageW(tabs, 0x1304, 0, 0) == 3  # TCM_GETITEMCOUNT
    assert u.IsWindowVisible(u.GetDlgItem(settings, 107)), "General must be the first tab"
    settings_input = u.GetDlgItem(settings, 109)
    assert settings_input and not u.IsWindowVisible(settings_input), "SleepInX must be the second tab"
    screenshot(settings, "general-de.png")
    def tab(index):
        # Native mouse handling emits WM_NOTIFY inside the app process.
        # WM_NOTIFY itself cannot be sent across process boundaries.
        point = (20 << 16) | (100 + 200 * index)
        u.SendMessageW(tabs, 0x0201, 1, point)
        u.SendMessageW(tabs, 0x0202, 0, point)
        assert u.SendMessageW(tabs, 0x130B, 0, 0) == index
    # The settings window survives deactivation, unlike the tray popup.
    u.SendMessageW(settings, 0x0006, 0, 0)
    assert u.IsWindowVisible(settings)
    language = u.GetDlgItem(settings, 202)
    u.SendMessageW(language, 0x014E, 1, 0)
    command(settings, 202 | (1 << 16))
    assert get_text(settings) == "Swiss Army Tool – Settings"
    assert get_text(u.GetDlgItem(settings, 105)) == "Save"
    screenshot(settings, "general-en.png")
    assert json.loads((work / "config.json").read_text(encoding="utf-8"))["language"] == "english"
    tabs = u.GetDlgItem(settings, 130)  # rebuilt controls after language changes
    for index, name in [(2, "dark"), (1, "light"), (0, "system")]:
        theme = u.GetDlgItem(settings, 201)
        u.SendMessageW(theme, 0x014E, index, 0)
        command(settings, 201 | (1 << 16))
        assert json.loads((work / "config.json").read_text(encoding="utf-8"))["theme"] == name
        tabs = u.GetDlgItem(settings, 130)
        screenshot(settings, f"general-en-{name}.png")
    tab(1)
    assert u.IsWindowVisible(u.GetDlgItem(settings, 109))
    screenshot(settings, "sleepinx-en.png")
    tab(2)
    assert u.IsWindowVisible(u.GetDlgItem(settings, 240))
    u.IsWindowEnabled.argtypes = [w.HWND]
    assert not u.IsWindowEnabled(u.GetDlgItem(settings, 246))
    assert u.SendMessageW(u.GetDlgItem(settings, 241), 0x018B, 0, 0) == 2  # LB_GETCOUNT
    assert get_text(u.GetDlgItem(settings, 240)) == "Monitoring enabled"
    screenshot(settings, "ica-en.png")
    # Invalid numeric input must not close the window or overwrite saved settings.
    def set_text(hwnd, text):
        buffer = c.create_unicode_buffer(text)
        assert u.SendMessageW(hwnd, 0x000C, 0, c.addressof(buffer))  # WM_SETTEXT
        assert get_text(hwnd) == text, (text, get_text(hwnd), hwnd, class_name(hwnd))
    set_text(u.GetDlgItem(settings, 244), "0")
    u.SendMessageW(hidden, 0x001A, 0, 0)  # WM_SETTINGCHANGE preserves unsaved edits
    assert get_text(u.GetDlgItem(settings, 244)) == "0"
    u.PostMessageW(settings, 0x0111, 105, 0)
    warning = wait_for(lambda: next((h for h in windows(process.pid) if class_name(h) == "#32770"), None))
    assert get_text(warning) == "Invalid input"
    u.EnumChildWindows.argtypes = [w.HWND, callback, w.LPARAM]
    u.GetDlgCtrlID.argtypes = [w.HWND]
    dialog_children = []
    @callback
    def collect_dialog_children(hwnd, _):
        dialog_children.append((u.GetDlgCtrlID(hwnd), class_name(hwnd), get_text(hwnd)))
        return True
    u.EnumChildWindows(warning, collect_dialog_children, 0)
    ok_id = next(n for n, cls, label in dialog_children if cls == "Button" and label == "OK")
    u.PostMessageW(warning, 0x0111, ok_id, 0)
    wait_for(lambda: not any(class_name(h) == "#32770" for h in windows(process.pid)))
    assert u.IsWindowVisible(settings)
    assert json.loads((work / "config.json").read_text(encoding="utf-8"))["ica"]["max_age_seconds"] == 1
    set_text(u.GetDlgItem(settings, 244), "1")
    # Exercise the actual folder picker with a disposable folder; monitoring is off.
    added = work / "Picker test folder"
    added.mkdir()
    u.PostMessageW(settings, 0x0111, 242, 0)
    picker = wait_for(lambda: next((h for h in windows(process.pid) if class_name(h) == "#32770"), None))
    u.EnumChildWindows.argtypes = [w.HWND, callback, w.LPARAM]
    edits = []
    @callback
    def collect_edits(hwnd, _):
        if class_name(hwnd) == "Edit":
            edits.append(hwnd)
        return True
    def picker_ready():
        edits.clear()
        u.EnumChildWindows(picker, collect_edits, 0)
        return edits
    wait_for(picker_ready)
    assert edits, "Folder picker has no path entry"
    set_text(edits[0], str(added))
    u.PostMessageW(picker, 0x0111, 1, 0)
    wait_for(lambda: not any(class_name(h) == "#32770" for h in windows(process.pid)))
    saved_folders = json.loads((work / "config.json").read_text(encoding="utf-8"))["ica"]["folders"]
    assert len(saved_folders) == 3 and Path(saved_folders[-1]) == added, saved_folders
    # Remove the selected folder and ensure the list/config stay in sync.
    u.SendMessageW(u.GetDlgItem(settings, 241), 0x0186, 2, 0)  # LB_SETCURSEL
    command(settings, 243)
    assert len(json.loads((work / "config.json").read_text(encoding="utf-8"))["ica"]["folders"]) == 2
    u.SendMessageW(u.GetDlgItem(settings, 245), 0x00F1, 1, 0)
    command(settings, 245)
    assert u.IsWindowEnabled(u.GetDlgItem(settings, 246))
    # Toggle in settings; reopen popup while settings remain open.
    u.SendMessageW(u.GetDlgItem(settings, 240), 0x00F1, 1, 0)
    command(settings, 240)
    u.SendMessageW(hidden, 0x0401, 1, 0x0202)
    popup = wait_for(lambda: next((h for h in windows(process.pid) if u.GetDlgItem(h, 247)), None))
    assert u.SendMessageW(u.GetDlgItem(popup, 247), 0x00F0, 0, 0) == 1
    assert get_text(u.GetDlgItem(popup, 247)) == "Monitoring enabled"
    # Toggle in popup; the hidden settings tab must synchronize immediately too.
    u.SendMessageW(u.GetDlgItem(popup, 247), 0x00F1, 0, 0)
    command(popup, 247)
    assert u.SendMessageW(u.GetDlgItem(settings, 240), 0x00F0, 0, 0) == 0
    assert not json.loads((work / "config.json").read_text(encoding="utf-8"))["ica"]["enabled"]
    u.SendMessageW(popup, 0x0010, 0, 0)
    u.SendMessageW(u.GetDlgItem(settings, 240), 0x00F1, 1, 0)
    command(settings, 240)
    command(settings, 105)  # save and close; background cleanup continues
    wait_for(lambda: all(not (folder / "baseline.ica").exists() for folder in folders))
    for folder in folders:
        assert (folder / "keep.txt").exists()
        assert (folder / "nested" / "keep.ica").exists()
    # A newly arriving but stale file must be skipped, then cleaned up.
    stale = folders[0] / "new-but-stale.ICA"
    stale.write_text("[WFClient]\n")
    os.utime(stale, (time.time() - 7200, time.time() - 7200))
    wait_for(lambda: not stale.exists())
    # Verify persistence and translated settings after reopening.
    command(hidden, 106)
    settings = wait_for(lambda: next((h for h in windows(process.pid) if u.GetDlgItem(h, 130)), None))
    assert get_text(settings) == "Swiss Army Tool – Settings"
    tabs = u.GetDlgItem(settings, 130)
    tab(0)
    language = u.GetDlgItem(settings, 202)
    u.SendMessageW(language, 0x014E, 0, 0)
    command(settings, 202 | (1 << 16))
    assert get_text(settings) == "Swiss Army Tool – Einstellungen"
    assert get_text(u.GetDlgItem(settings, 240)) == "Überwachung aktiv"
    command(hidden, 104)
    process.wait(timeout=6)
    assert process.returncode == 0
    print("PASS: timer regression, native context menu, three tabs, persistent settings window, DE/EN, three themes, input validation, native folder picker/add/remove, synchronized ICA toggles, multi-folder background cleanup, safe exclusions, Exit")
    print("Disposable test directory:", work)
finally:
    if process.poll() is None:
        # Close only the disposable test instance, not the user's running app.
        for hwnd in windows(process.pid):
            u.SendMessageW(hwnd, 0x800A, 0, 0)
        try:
            process.wait(timeout=3)
        except subprocess.TimeoutExpired:
            process.terminate()
    for mode, value in zip(["ac", "dc"], old):
        power(f"/set{mode}valueindex", "SCHEME_CURRENT", "SUB_VIDEO", "VIDEOIDLE", str(int(value, 16)))
    power("/setactive", "SCHEME_CURRENT")
    u.CloseDesktop(desktop)
    k.CloseHandle(proc.thread)
    k.CloseHandle(proc.process)
