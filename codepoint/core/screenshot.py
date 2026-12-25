"""虚拟桌面快照。选区以快照左上角为原点，右、下边界不包含在内。"""

from __future__ import annotations

import struct
from dataclasses import dataclass, field
from typing import Optional, Tuple

Box = Tuple[int, int, int, int]


@dataclass(frozen=True)
class DesktopFrame:
    left: int
    top: int
    width: int
    height: int
    rgb: bytes = field(repr=False)

    def selection(self, x1: int, y1: int, x2: int, y2: int) -> Optional[Box]:
        left, right = max(0, min(x1, x2)), min(self.width, max(x1, x2))
        top, bottom = max(0, min(y1, y2)), min(self.height, max(y1, y2))
        if left < right and top < bottom:
            return left, top, right, bottom
        return None

    def dib(self, box: Box) -> bytes:
        """RGB 转标准的自下而上、每行按 4 字节对齐的 24 位剪贴板位图。"""
        if self.selection(*box) != box:
            raise ValueError("无效截图范围")
        left, top, right, bottom = box
        w, h = right - left, bottom - top
        stride = (w * 3 + 3) & ~3
        data = bytearray(40 + stride * h)
        struct.pack_into("<IiiHHIIiiII", data, 0, 40, w, h, 1, 24, 0, stride * h, 0, 0, 0, 0)
        for row, y in enumerate(range(bottom - 1, top - 1, -1)):
            i = (y * self.width + left) * 3
            pixels = self.rgb[i:i + w * 3]
            pos = 40 + row * stride
            end = pos + w * 3
            data[pos:end:3] = pixels[2::3]
            data[pos + 1:end:3] = pixels[1::3]
            data[pos + 2:end:3] = pixels[::3]
        return bytes(data)
