"""剪贴板快照。原始格式只在当前会话内回放，不写进配置。"""

from __future__ import annotations

import time
import zlib
from dataclasses import dataclass, field, replace
from typing import Tuple


MAX_CLIP_BYTES = 32 * 1024 * 1024


@dataclass(frozen=True, repr=False)
class Clip:
    kind: str
    preview: str
    formats: Tuple[Tuple[int, bytes], ...]
    created: float = field(default_factory=time.time)
    thumbnail: bytes = b""

    _compressed: Tuple[int, ...] = ()

    def compact(self) -> Clip:
        """只压缩本进程保存的大位图。先试压一小段，跳过噪声和已经压缩的图片。"""
        if self.kind != "图片" or self._compressed:
            return self
        formats, compressed = [], []
        for fmt, data in self.formats:
            if len(data) >= 256 * 1024 and len(zlib.compress(data[:32768], 1)) < 30000:
                packed = zlib.compress(data, 1)
                if len(packed) < len(data) * .9:
                    compressed.append(fmt)
                    data = packed
            formats.append((fmt, data))
        if not compressed:
            return self
        return replace(self, formats=tuple(formats), _compressed=tuple(compressed))

    def raw_formats(self):
        for fmt, data in self.formats:
            yield fmt, zlib.decompress(data) if fmt in self._compressed else data

    @property
    def size(self) -> int:
        return sum(len(data) for _, data in self.formats)
