"""截图的裁剪、热键、剪贴板和历史。测试只使用合成像素。"""

import struct
import tempfile
import unittest
from unittest.mock import patch, Mock

from codepoint.app import App, CMD_SCREENSHOT, HOTKEY_SCREENSHOT
from codepoint.core.config import merge_with_defaults
from codepoint.core.screenshot import DesktopFrame
from codepoint.platform_win import clipboard_history, screenshot
from codepoint.ui.bridge import UiBridge

FRAME = DesktopFrame(-3, -1, 3, 2, bytes(range(18)))


class TestFrame(unittest.TestCase):
    def test_reversed_and_clipped_drag(self):
        self.assertEqual(FRAME.selection(5, 1, 1, -6), (1, 0, 3, 1))
        self.assertEqual(FRAME.selection(-1, -1, 4, 4), (0, 0, 3, 2))
        self.assertIsNone(FRAME.selection(-4, 0, -1, 2))
        self.assertIsNone(FRAME.selection(1, 0, 1, 2))

    def test_invalid_box(self):
        with self.assertRaises(ValueError):
            FRAME.dib((-1, 0, 3, 2))

    def test_dib_is_bottom_up_bgr_with_padded_rows(self):
        dib = FRAME.dib((1, 0, 3, 2))
        self.assertEqual(struct.unpack_from("<IiiHHII", dib), (40, 2, 2, 1, 24, 0, 16))
        self.assertEqual(dib[40:], bytes([14, 13, 12, 17, 16, 15, 0, 0,
                                          5, 4, 3, 8, 7, 6, 0, 0]))
        clip = clipboard_history.screenshot_clip(dib)
        self.assertEqual(clip.formats, ((8, dib),))
        self.assertEqual(clip.thumbnail, b"P6\n2 2\n255\n" + FRAME.rgb[3:9] + FRAME.rgb[12:])

    def test_resources_released_on_capture_error(self):
        with patch.object(screenshot, "user32") as user, patch.object(screenshot, "gdi32") as gdi:
            user.GetSystemMetrics.side_effect = [-3, -1, 3, 2]
            user.GetDC.return_value = 101
            gdi.CreateCompatibleDC.return_value = 102
            gdi.CreateDIBSection.return_value = 0
            with self.assertRaises(OSError):
                screenshot.capture_desktop()
            gdi.DeleteDC.assert_called_once_with(102)
            user.ReleaseDC.assert_called_once_with(None, 101)


class TestScreenshotApp(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.app = App(config_dir=directory.name)
        self.app._hotkeys = Mock()
        self.app._message_window = Mock(hwnd=123)

    def test_upgrade_and_round_trip(self):
        settings = merge_with_defaults({"clipboard_history_hotkey": "Ctrl+Shift+V"})
        self.assertTrue(settings.screenshot_hotkey_enabled)
        self.assertEqual(settings.screenshot_hotkey, "Ctrl+Alt+S")
        settings.screenshot_hotkey_enabled = False
        settings.screenshot_hotkey = "Ctrl+Alt+P"
        back = merge_with_defaults(settings.to_dict())
        self.assertFalse(back.screenshot_hotkey_enabled)
        self.assertEqual(back.screenshot_hotkey, "Ctrl+Alt+P")
        self.assertEqual(back.clipboard_history_hotkey, "Ctrl+Shift+V")

    def test_conflicts_and_failed_registration(self):
        for key in ("Ctrl+C", "Ctrl+V", "Ctrl+X", "Alt+Ctrl+G", "Ctrl+Alt+A", "Ctrl+Alt+V", "S"):
            self.assertFalse(self.app.set_screenshot_hotkey(key))
        self.assertFalse(self.app.set_history_hotkey("Ctrl+Alt+S"))
        self.app._hotkeys.register.return_value = False
        self.assertFalse(self.app.set_screenshot_hotkey("Ctrl+Alt+H"))
        self.assertEqual(self.app.settings.screenshot_hotkey, "Ctrl+Alt+S")

    def test_hotkey_and_tray_queue_without_capturing(self):
        with patch.object(screenshot, "capture_desktop") as capture:
            self.app._on_hotkey(HOTKEY_SCREENSHOT)
            self.app.settings.screenshot_hotkey_enabled = False
            self.app._on_hotkey(HOTKEY_SCREENSHOT)
            self.app._on_tray_command(CMD_SCREENSHOT)
            self.app.settings.global_enabled = False
            self.app._on_tray_command(CMD_SCREENSHOT)
            events = self.app.bridge.poll()
            self.assertEqual([e.kind for e in events], [UiBridge.SCREENSHOT]*2)
            self.assertTrue(events[-1].get("from_tray"))
            capture.assert_not_called()

    def test_copy_requires_successful_clipboard_write(self):
        with patch.object(clipboard_history, "restore", side_effect=[None, 42]) as restore:
            self.assertFalse(self.app.copy_screenshot(FRAME, (0, 0, 2, 2)))
            self.assertFalse(self.app.history.snapshot())
            self.assertTrue(self.app.copy_screenshot(FRAME, (0, 0, 2, 2)))
            item, = self.app.history.snapshot()
            self.assertEqual(item.preview, "2 × 2 像素")
            restore.assert_called_with(item, 123, self.app._suppress_clipboard_listener)

    def test_can_copy_without_history(self):
        self.app.settings.clipboard_history_enabled = False
        with patch.object(clipboard_history, "restore", return_value=10):
            self.assertTrue(self.app.copy_screenshot(FRAME, (0, 0, 1, 1)))
        self.assertEqual(self.app.history.snapshot(), [])


if __name__ == "__main__":
    unittest.main()
