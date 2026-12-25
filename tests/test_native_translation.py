"""Exercise the actual Windows DLL with local test data, without global hotkeys or HTTP."""

import ctypes as ct
import sys
import threading
import time
import unittest
from pathlib import Path
from unittest.mock import patch

from codepoint.core.config import build_default_settings
from codepoint.services import translation as tr

DLL = Path(__file__).resolve().parents[1] / "build/native/target/release/translation.dll"


@unittest.skipUnless(sys.platform == "win32" and DLL.exists(), "Build the Rust panel first")
class NativePanelTests(unittest.TestCase):
    def setUp(self):
        from codepoint.platform_win.translation_panel import TranslationPanel
        from codepoint.platform_win.winapi import user32
        self.u = user32
        self.settings = build_default_settings()
        self.settings.translation_engine = "compare"
        self.panel = TranslationPanel(lambda: self.settings)
        self.addCleanup(self.panel.close)
        self.hwnd = self.panel._hwnd
        self.translate = self.enterContext(patch.object(tr, "translate"))

    def field(self, index):
        hwnd = ct.windll.user32.GetDlgItem(ct.c_void_p(self.hwnd), 100 + index)
        self.assertTrue(hwnd)
        buf = ct.create_unicode_buffer(512)
        self.u.GetWindowTextW(hwnd, buf, len(buf))
        return buf.value

    def wait_for(self, predicate):
        deadline = time.monotonic() + 3
        while not predicate():
            if time.monotonic() > deadline:
                self.fail("Timed out waiting for panel")
            time.sleep(.01)

    def test_focus_changed_before_show(self):
        self.panel.show("do not send", lambda: False)
        self.assertFalse(self.u.IsWindowVisible(self.hwnd))
        self.translate.assert_not_called()

    def test_two_providers_and_close(self):
        def result(text, target, engine, settings, *, source, detected):
            detected("zh")
            return engine + " " + target
        self.translate.side_effect = result
        self.panel.show("试试看。", lambda: True)
        self.assertTrue(self.u.IsWindowVisible(self.hwnd))
        self.assertEqual(self.field(0), "试试看。")
        self.wait_for(lambda: self.field(1) and self.field(2))
        self.assertEqual(self.field(1), tr.BAIDU + " 英语")
        self.assertEqual(self.field(2), tr.MICROSOFT + " 英语")
        self.assertTrue(self.panel.dismiss())
        self.panel._thread.call(lambda: None)
        self.assertFalse(self.u.IsWindowVisible(self.hwnd))
        self.assertFalse(any(self.field(i) for i in range(3)))

    def test_copy_source_without_changing_system_clipboard(self):
        self.translate.return_value = "translated"
        self.panel.show("copy source", lambda: True)
        dpi = ct.windll.user32.GetDpiForWindow(ct.c_void_p(self.hwnd))
        point = (480 * dpi // 96) | ((66 * dpi // 96) << 16)
        with patch("codepoint.platform_win.clipboard.set_text", return_value=True) as copy:
            self.u.SendMessageW(self.hwnd, 0x0202, 0, point)  # WM_LBUTTONUP
            copy.assert_called_once_with("copy source")

    def test_outdated_response_never_replaces_new_result(self):
        self.settings.translation_engine = "baidu"
        release = threading.Event()
        started = threading.Event()
        first = []

        def result(text, *args, **kwargs):
            if text == "first":
                first.append(threading.current_thread())
                started.set()
                release.wait(3)
            return "result " + text

        self.translate.side_effect = result
        self.addCleanup(release.set)
        self.panel.show("first", lambda: True)
        self.assertTrue(started.wait(2))
        self.panel.show("second", lambda: True)
        self.wait_for(lambda: self.field(1) == "result second")
        release.set()
        first[0].join(2)
        self.panel._thread.call(lambda: None)
        self.assertEqual(self.field(1), "result second")

    def test_error_does_not_trigger_another_service(self):
        self.settings.translation_engine = "microsoft"
        self.translate.side_effect = tr.TranslationError("test error")
        self.panel.show("hello", lambda: True)
        self.wait_for(lambda: self.field(1) == "test error")
        self.translate.assert_called_once()
        self.assertEqual(self.translate.call_args.args[2], tr.MICROSOFT)
