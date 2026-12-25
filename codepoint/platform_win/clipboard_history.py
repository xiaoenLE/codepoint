"""只复制可按字节还原的标准格式。文件只保存路径，绝不回放剪切标记。"""

from __future__ import annotations

import ctypes
import struct
from typing import Optional

from ..core.clip import Clip, MAX_CLIP_BYTES
from . import clipboard
from .winapi import CF_UNICODETEXT, GMEM_MOVEABLE, kernel32, user32

_CF_DIB, _CF_HDROP, _CF_DIBV5 = 8, 15, 17
_PNG = user32.RegisterClipboardFormatW("PNG")
_HTML = user32.RegisterClipboardFormatW("HTML Format")
_RTF = user32.RegisterClipboardFormatW("Rich Text Format")
_EXCLUDE = user32.RegisterClipboardFormatW("ExcludeClipboardContentFromMonitorProcessing")
_ALLOW = user32.RegisterClipboardFormatW("CanIncludeInClipboardHistory")
_SECRET = user32.RegisterClipboardFormatW("Clipboard Viewer Ignore")
_GMEM_ZEROINIT = 0x40


def _read(fmt: int, budget: int) -> bytes:
    if not fmt or not user32.IsClipboardFormatAvailable(fmt):
        return b""
    handle = user32.GetClipboardData(fmt)
    size = kernel32.GlobalSize(handle) if handle else 0
    if not 0 < size <= budget:
        return b""
    ptr = kernel32.GlobalLock(handle)
    if not ptr:
        return b""
    try:
        return ctypes.string_at(ptr, size)
    finally:
        kernel32.GlobalUnlock(handle)


def _file_preview(data: bytes) -> str:
    if len(data) < 20:
        return ""
    offset, _, _, _, wide = struct.unpack_from("<IiiII", data)
    if not 20 <= offset < len(data):
        return ""
    names = data[offset:offset + 16384].decode("utf-16-le" if wide else "mbcs", "replace")
    return names.split("\0\0", 1)[0].replace("\0", "\n")


def _thumbnail(dib: bytes) -> bytes:
    """常见无压缩 BGR 位图按行采样成 Tk 可读的 PPM。"""
    if len(dib) < 40:
        return b""
    offset, w, h, planes, bits, compression = struct.unpack_from("<IiiHHI", dib)
    if (offset not in (40, 108, 124) or planes != 1 or bits not in (24, 32)
            or compression not in (0, 3) or w <= 0 or not h):
        return b""
    if offset == 40 and compression == 3:
        offset += 12
    stride = (w * bits + 31) // 32 * 4
    if offset + stride * abs(h) > len(dib):
        return b""
    scale = max(1, w / 238, abs(h) / 170)
    width, height = max(1, int(w / scale)), max(1, int(abs(h) / scale))
    pixels = bytearray(f"P6\n{width} {height}\n255\n".encode())
    columns = [int(x * scale) * (bits // 8) for x in range(width)]
    for y in range(height):
        row = int(y * scale)
        start = offset + (h - row - 1 if h > 0 else row) * stride
        for column in columns:
            i = start + column
            pixels.extend(dib[i:i + 3][::-1])
    return bytes(pixels)


def capture(expected_sequence: Optional[int] = None) -> Optional[Clip]:
    if not clipboard._open_clipboard():
        return None
    try:
        if expected_sequence is not None and clipboard.sequence_number() != expected_sequence:
            return None
        if (user32.IsClipboardFormatAvailable(_EXCLUDE)
                or user32.IsClipboardFormatAvailable(_SECRET)
                or (user32.IsClipboardFormatAvailable(_ALLOW)
                    and _read(_ALLOW, 64)[:4] != b"\x01\0\0\0")):
            return None
        formats = []
        remaining = MAX_CLIP_BYTES
        for fmt in (_CF_HDROP, CF_UNICODETEXT, _HTML, _RTF, _PNG, _CF_DIBV5, _CF_DIB):
            data = _read(fmt, remaining)
            if not data:
                continue
            if fmt == CF_UNICODETEXT:
                # GlobalSize 常含分配器补齐的尾部字节，去掉以便准确去重。
                # 截止第一个 UTF-16 NUL，不保留缓冲区中无关的尾部内容。
                end = data.find(b"\0\0")
                while end >= 0 and end % 2:
                    end = data.find(b"\0\0", end + 1)
                if end <= 0:
                    continue
                data = data[:end + 2]
            formats.append((fmt, data))
            remaining -= len(data)
            if fmt in (_CF_HDROP, _CF_DIBV5):
                break
    finally:
        user32.CloseClipboard()

    if not formats:
        return None
    first, raw = formats[0]
    if first == _CF_HDROP:
        names = _file_preview(raw)
        return Clip("文件", names, tuple(formats)) if names else None
    if first == CF_UNICODETEXT:
        preview = raw[:16384].decode("utf-16-le", "replace").split("\0", 1)[0]
        return Clip("文本", preview, tuple(formats))
    if first in (_HTML, _RTF):
        return Clip("富文本", raw[:512].decode("utf-8", "replace"), tuple(formats))
    dib = next((buf for fmt, buf in formats if fmt in (_CF_DIB, _CF_DIBV5)), b"")
    if len(dib) >= 12:
        w, h = struct.unpack_from("<ii", dib, 4)
    elif first == _PNG and len(raw) >= 24:
        w, h = struct.unpack_from(">II", raw, 16)
    else:
        return None
    return Clip("图片", f"{w} × {abs(h)} 像素", tuple(formats), thumbnail=_thumbnail(dib))


def screenshot_clip(dib: bytes) -> Clip:
    width, height = struct.unpack_from("<ii", dib, 4)
    return Clip("图片", f"{width} × {height} 像素", ((_CF_DIB, dib),), thumbnail=_thumbnail(dib))


def restore(item: Clip, owner: int, on_written, *, expected_sequence=None) -> Optional[int]:
    """分配完毕才清空系统剪贴板。成功提交的句柄归系统所有。"""
    handles = {}
    try:
        for fmt, data in item.raw_formats():
            handle = kernel32.GlobalAlloc(GMEM_MOVEABLE | _GMEM_ZEROINIT, len(data))
            if not handle:
                return None
            handles[fmt] = handle
            ptr = kernel32.GlobalLock(handle)
            if not ptr:
                return None
            try:
                ctypes.memmove(ptr, data, len(data))
            finally:
                kernel32.GlobalUnlock(handle)
        if not handles or not clipboard._open_clipboard(owner=owner):
            return None
        try:
            if expected_sequence is not None and clipboard.sequence_number() != expected_sequence:
                return None
            if not user32.EmptyClipboard():
                return None
            for fmt, _ in item.formats:
                if user32.SetClipboardData(fmt, handles[fmt]):
                    del handles[fmt]
                elif fmt == item.formats[0][0]:
                    return None
        finally:
            user32.CloseClipboard()
        return clipboard._notify_written(on_written)
    finally:
        for handle in handles.values():
            kernel32.GlobalFree(handle)
