"""Rust 划词面板单独使用 Win32 消息线程，窗口关闭后丢弃迟到的网络响应。"""

from __future__ import annotations

import ctypes as ct
import logging
import sys
import threading
import time
from pathlib import Path

from ..services import translation as tr
from . import clipboard, foreground, screen
from .winapi import user32, WM_CLOSE
from .message_loop import MessageWindow

_Callback = ct.WINFUNCTYPE(ct.c_int, ct.c_int, ct.c_int, ct.c_int, ct.c_int, ct.c_wchar_p)
_ENGINES = (tr.AI, tr.BAIDU, tr.MICROSOFT, tr.COMPARE, tr.FREE, tr.LIBRE)
_LANGS = ("自动识别", *tr.LANGUAGES)
log = logging.getLogger(__name__)


def _library():
    if getattr(sys, "frozen", False):
        path = Path(sys._MEIPASS) / "native" / "translation.dll"
    else:
        path = Path(__file__).resolve().parents[2] / "build/native/target/release/translation.dll"
    dll = ct.WinDLL(str(path))
    word, size, string = ct.c_int, ct.c_size_t, ct.c_wchar_p
    dll.cp_init.argtypes = [_Callback, string, string]
    dll.cp_init.restype = ct.c_void_p
    dll.cp_present.argtypes = [string, size, size, word, word, word, word]
    dll.cp_result.argtypes = [size, string, word, word, size]
    dll.cp_notice.argtypes = [string]
    dll.cp_dispose.argtypes = []
    for fn in (dll.cp_present, dll.cp_result, dll.cp_notice, dll.cp_dispose):
        fn.restype = None
    return dll


class TranslationPanel:
    def __init__(self, settings):
        self._settings = settings
        self._dll = _library()
        self._callback = _Callback(self._action)
        self._generation = 0
        self._thread = MessageWindow("CodePointTranslate")
        self._hwnd = None
        self._closed = False
        self._origin = 0
        if not self._thread.start():
            raise OSError("无法创建翻译线程")
        try:
            self._hwnd = self._thread.call(lambda: self._dll.cp_init(
                self._callback, "|".join(_ENGINES), "|".join(_LANGS)))
            if not self._hwnd:
                raise OSError("无法创建翻译面板")
        except Exception:
            self._thread.stop()
            raise

    def show(self, text, current):
        # 在显示面板前再次验证目标。重复唤起时旧的请求会失效。
        def present():
            if self._closed or not current():
                return
            engine = tr.ENGINES[self._settings().translation_engine]
            self._origin = foreground.foreground_hwnd()
            self._dll.cp_present(text, _ENGINES.index(engine), _LANGS.index(tr.target_for(text)),
                                 *screen.work_area())
        self._thread.call(present)

    def dismiss_from_origin(self):
        # 没有抢焦点时，Esc 只在取词的那个应用里关闭面板。
        if self._origin and foreground.foreground_hwnd() == self._origin:
            return self.dismiss()
        return False

    def dismiss(self):
        if not self._closed and user32.IsWindowVisible(self._hwnd):
            return bool(user32.PostMessageW(self._hwnd, WM_CLOSE, 0, 0))
        return False

    def _action(self, action, engine_index, source, target, text):
        try:
            if action == 0:
                self._origin = 0
                self._generation += 1
                return 1
            if action == 2:
                return int(clipboard.set_text(text))
            engine = _ENGINES[engine_index]
            settings = self._settings()
            self._dll.cp_notice(f"原文发送至 {tr.destination(settings, engine)}")
            if action == 1:
                self._generation += 1
                for index, provider in enumerate(tr.providers(engine), 1):
                    args = (self._generation, index, text.strip(), _LANGS[source], _LANGS[target],
                            provider, settings)
                    threading.Thread(target=self._translate, args=args, daemon=True,
                                     name="codepoint-translation").start()
            return 1
        except Exception:
            log.error("划词翻译操作失败")
            return 0

    def _translate(self, generation, index, text, source, target, engine, settings):
        started = time.perf_counter()
        detected = []
        try:
            value = tr.translate(text, target, engine, settings, source=source, detected=detected.append)
            error = False
        except tr.TranslationError as exc:
            value, error = str(exc), True
        except Exception:
            value, error = "翻译失败，请检查服务配置。", True
        elapsed = round((time.perf_counter() - started) * 1000)
        language = next((i for i, code in enumerate(tr.LANGUAGES.values(), 1)
                         if detected and code == detected[0]), 0)

        def finish():
            if not self._closed and generation == self._generation:
                self._dll.cp_result(index, value, error, elapsed, language)

        if not self._closed:
            self._thread.post(finish)

    def close(self):
        if not self._closed:
            self._closed = True
            try:
                self._thread.call(self._dll.cp_dispose, timeout=1)
            finally:
                self._thread.stop(timeout=1)
