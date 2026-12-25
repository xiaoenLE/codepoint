"""剪贴板历史的配置、隐私、去重和原窗口粘贴。测试不改系统剪贴板。"""

import struct
import tempfile
import unittest
from unittest import mock

from codepoint.app import App, HOTKEY_HISTORY
from codepoint.core.clip import Clip
from codepoint.core.config import merge_with_defaults
from codepoint.platform_win import clipboard_history as io, focus_state, input_simulator
from codepoint.services.clipboard_history import ClipboardHistory
from codepoint.ui.bridge import UiBridge


def clip(value):
    return Clip("文本", value, ((13, value.encode()),))


class TestHistory(unittest.TestCase):
    def test_order_and_snapshot(self):
        history = ClipboardHistory(limit=2)
        first = clip("a")
        history.add(first)
        history.add(clip("b"))
        original = history.snapshot()
        new = clip("a")
        history.add(new)
        history.remove(first)
        self.assertEqual([new, original[0]], history.snapshot())
        history.add(clip("c"))
        self.assertEqual(["c", "a"], [item.preview for item in history.snapshot()])
        self.assertEqual([original[0], first], original)
        history.remove(new)
        self.assertEqual(1, len(history.snapshot()))

    def test_byte_limit(self):
        history = ClipboardHistory(budget=5)
        for text in ["a", "bb", "ccc", "123456"]:
            history.add(clip(text))
        self.assertEqual(["ccc", "bb"], [item.preview for item in history.snapshot()])

    def test_clear_during_capture(self):
        history = ClipboardHistory()
        old = history.generation
        history.clear()
        history.add(clip("old"), old)
        self.assertFalse(history.snapshot())

    def test_upgrade_and_config_round_trip(self):
        settings = merge_with_defaults({"toggle_hotkey": "Ctrl+Alt+F9"})
        self.assertTrue(settings.clipboard_history_enabled)
        self.assertEqual("Ctrl+Alt+V", settings.clipboard_history_hotkey)
        settings.clipboard_history_enabled = False
        settings.clipboard_history_hotkey = "Ctrl+Alt+H"
        back = merge_with_defaults(settings.to_dict())
        self.assertFalse(back.clipboard_history_enabled)
        self.assertEqual("Ctrl+Alt+H", back.clipboard_history_hotkey)


class TestFormats(unittest.TestCase):
    def capture(self, data):
        with mock.patch.object(io.clipboard, "_open_clipboard", return_value=True), \
                mock.patch.object(io.user32, "CloseClipboard"), \
                mock.patch.object(io.user32, "IsClipboardFormatAvailable", side_effect=data.__contains__), \
                mock.patch.object(io, "_read", side_effect=lambda fmt, _: data.get(fmt, b"")):
            return io.capture()

    def test_text_and_html(self):
        value = "Hello，世界🌏\r\n  "
        raw = (value + "\0").encode("utf-16-le")
        item = self.capture({13: raw + b"padding", io._HTML: b"<p>Hello</p>"})
        self.assertEqual(value, item.preview)
        self.assertEqual(raw, item.formats[0][1])
        self.assertEqual(io._HTML, item.formats[1][0])

    def test_privacy_flags(self):
        for fmt in (io._SECRET, io._EXCLUDE, io._ALLOW):
            with self.subTest(fmt=fmt):
                self.assertIsNone(self.capture({13: b"a\0\0\0", fmt: bytes(4)}))

    def test_files(self):
        data = struct.pack("<IiiII", 20, 0, 0, 0, 1) + "甲.txt\0乙.txt\0\0".encode("utf-16-le")
        item = self.capture({15: data, 13: b"a\0\0\0"})
        self.assertEqual("甲.txt\n乙.txt", item.preview)
        self.assertEqual(((15, data),), item.formats)

    def test_dib(self):
        header = struct.pack("<IiiHHIIiiII", 40, 1, 1, 1, 24, 0, 4, 0, 0, 0, 0)
        item = self.capture({8: header + bytes([1, 2, 3, 0])})
        self.assertEqual("图片", item.kind)
        self.assertTrue(item.thumbnail.endswith(bytes([3, 2, 1])))
        self.assertFalse(io._thumbnail(header))


class TestHistoryApp(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.app = App(config_dir=directory.name)
        self.app._clipboard_listener = mock.Mock()
        self.app._clipboard_listener.is_suppressed.return_value = False
        self.target = focus_state.FocusState(32, 57, "Edit")

    def test_record_independent_of_punctuation_and_scope(self):
        self.app._on_clipboard_changed()
        self.assertTrue(self.app._clipboard_ready.is_set())
        with mock.patch.object(io, "capture", return_value=clip("中文。")) as read:
            self.app._process_clipboard()
            self.app._clipboard_listener.is_suppressed.return_value = True
            self.app._process_clipboard()
            read.assert_called_once()
        self.assertEqual("中文。", self.app.history.snapshot()[0].preview)
        self.assertNotIn("中文。", self.app._fingerprint())
        self.app.clear_history()
        self.assertFalse(self.app.history.snapshot())

    def test_paused_disabled_and_ai(self):
        self.app.set_global_enabled(False)
        self.app._on_clipboard_changed()
        self.app.set_global_enabled(True)
        self.app._grab_without_history(self.app._on_clipboard_changed)
        self.app.settings.clipboard_history_enabled = False
        self.app._on_clipboard_changed()
        self.assertFalse(self.app._clipboard_ready.is_set())

    def test_hotkey_conflict(self):
        self.app._hotkeys = mock.Mock()
        for key in ("Ctrl+C", "Ctrl+X", "Ctrl+V", "Alt+Ctrl+A", "Ctrl+Alt+G", "Z"):
            self.assertFalse(self.app.set_history_hotkey(key))
        self.assertEqual("Ctrl+Alt+V", self.app.settings.clipboard_history_hotkey)
        self.assertTrue(self.app.set_history_hotkey("Ctrl+Shift+H"))
        self.assertEqual("Ctrl+Shift+H", self.app.settings.clipboard_history_hotkey)

    def test_hotkey_routes_to_ui(self):
        with mock.patch.object(focus_state, "query", return_value=self.target):
            self.app._on_hotkey(HOTKEY_HISTORY)
            event, = self.app.bridge.poll()
            self.assertEqual(UiBridge.HISTORY_SHOW, event.kind)
            self.assertTrue(event.get("current")())

    def _paste(self, after, seq):
        with mock.patch.object(input_simulator, "wait_modifiers_released", return_value=True), \
                mock.patch.object(input_simulator, "modifiers_pressed", return_value=False), \
                mock.patch.object(input_simulator, "send_ctrl_key") as send, \
                mock.patch.object(focus_state, "query", side_effect=[self.target, after]), \
                mock.patch.object(io, "restore", return_value=19), \
                mock.patch.object(io.clipboard, "sequence_number", return_value=seq):
            self.app._paste_history(self.target, clip("demo"))
            return send

    def test_paste_only_into_original_focus(self):
        self._paste(self.target, 19).assert_called_once_with(input_simulator.VK_V)
        self._paste(focus_state.FocusState(32, 58, "Edit"), 19).assert_not_called()
        self._paste(self.target, 20).assert_not_called()


if __name__ == "__main__":
    unittest.main()
