"""剪贴板线程负责收录，UI 线程按快照选择和删除。"""

from __future__ import annotations

import threading
from typing import List

from ..core.clip import Clip, MAX_CLIP_BYTES


class ClipboardHistory:
    def __init__(self, limit: int = 100, budget: int = 128 * 1024 * 1024):
        self._limit = limit
        self._budget = budget
        self._items: List[Clip] = []
        self._lock = threading.Lock()
        self.generation = 0

    def add(self, item: Clip, generation=None) -> None:
        if not 0 < item.size <= min(self._budget, MAX_CLIP_BYTES):
            return
        item = item.compact()
        with self._lock:
            if generation is not None and generation != self.generation:
                return
            self._items = [old for old in self._items if old.formats != item.formats]
            self._items.insert(0, item)
            total = sum(old.size for old in self._items)
            while len(self._items) > self._limit or total > self._budget:
                total -= self._items.pop().size

    def snapshot(self) -> List[Clip]:
        with self._lock:
            return self._items.copy()

    def remove(self, item: Clip) -> None:
        with self._lock:
            self._items = [old for old in self._items if old is not item]

    def clear(self) -> None:
        with self._lock:
            self.generation += 1
            self._items.clear()
