"""一次性截取虚拟桌面，释放 GDI 资源后再由用户选区。"""

from __future__ import annotations

import ctypes
from contextlib import contextmanager

from ..core.screenshot import DesktopFrame
from .winapi import BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, gdi32, user32


@contextmanager
def physical_pixels():
    """仅抓屏及创建截图窗口时切换 DPI 上下文，保持主窗口的缩放策略。"""
    set_context = getattr(user32, "SetThreadDpiAwarenessContext", None)
    previous = set_context(-4) if set_context else None  # PER_MONITOR_AWARE_V2
    try:
        yield
    finally:
        if previous:
            set_context(previous)


def capture_desktop() -> DesktopFrame:
    # SM_X/Y/CX/CYVIRTUALSCREEN。左侧或上方的副屏会带来负坐标。
    x, y, w, h = (user32.GetSystemMetrics(index) for index in (76, 77, 78, 79))
    if w <= 0 or h <= 0:
        raise OSError("无法读取桌面尺寸")
    info = BITMAPINFO()
    info.bmiHeader.biSize = ctypes.sizeof(BITMAPINFOHEADER)
    info.bmiHeader.biWidth = w
    info.bmiHeader.biHeight = -h
    info.bmiHeader.biPlanes = 1
    info.bmiHeader.biBitCount = 32
    ptr = ctypes.c_void_p()
    desktop = user32.GetDC(None)
    memory = bitmap = previous = None
    try:
        if not desktop:
            raise ctypes.WinError()
        memory = gdi32.CreateCompatibleDC(desktop)
        if not memory:
            raise ctypes.WinError()
        bitmap = gdi32.CreateDIBSection(desktop, ctypes.byref(info), DIB_RGB_COLORS,
                                       ctypes.byref(ptr), None, 0)
        if not bitmap or not ptr.value:
            raise ctypes.WinError()
        previous = gdi32.SelectObject(memory, bitmap)
        if not previous:
            raise ctypes.WinError()
        # SRCCOPY | CAPTUREBLT，包含分层窗口。
        if not gdi32.BitBlt(memory, 0, 0, w, h, desktop, x, y, 0x40CC0020):
            raise ctypes.WinError()
        gdi32.GdiFlush()
        bgrx = ctypes.string_at(ptr, w * h * 4)
    finally:
        if previous:
            gdi32.SelectObject(memory, previous)
        if bitmap:
            gdi32.DeleteObject(bitmap)
        if memory:
            gdi32.DeleteDC(memory)
        if desktop:
            user32.ReleaseDC(None, desktop)
    rgb = bytearray(w * h * 3)
    rgb[::3], rgb[1::3], rgb[2::3] = bgrx[2::4], bgrx[1::4], bgrx[::4]
    return DesktopFrame(x, y, w, h, bytes(rgb))
