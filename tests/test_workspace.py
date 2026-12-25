"""托盘唤醒、页面缓存、历史预览与截图的隔离回归测试。"""

import tempfile
import unittest
from unittest.mock import patch

from codepoint.app import App
from codepoint.core.clip import Clip
from codepoint.core.screenshot import DesktopFrame
from codepoint.services.clipboard_history import ClipboardHistory
from codepoint.ui.bridge import UiBridge


class TrayTests(unittest.TestCase):
    def test_wait_for_first_visual_event(self):
        for kind in (UiBridge.SHOW_WINDOW, UiBridge.CARD_SHOW, UiBridge.SCREENSHOT,
                     UiBridge.HISTORY_SHOW, UiBridge.TRANSLATE_SELECTION, UiBridge.QUIT):
            with self.subTest(kind=kind):
                bridge = UiBridge()
                bridge.publish(UiBridge.HISTORY_CHANGED)
                bridge.publish(UiBridge.SETTINGS_CHANGED)
                bridge.publish(kind, token=42)
                bridge.publish(UiBridge.HIDE_WINDOW)
                event = bridge.wait_for_window()
                self.assertEqual((event.kind, event.get("token")), (kind, 42))
                self.assertEqual([e.kind for e in bridge.poll()], [UiBridge.HIDE_WINDOW])

    def test_quit_without_tk(self):
        with tempfile.TemporaryDirectory() as path:
            app = App(config_dir=path, start_hidden=True)
            app._waiting_for_ui = True
            app.quit()
            self.assertEqual(app.run(), 0)
            self.assertIsNone(app._window)
            self.assertTrue(app._stop.is_set())

    def test_open_while_waiting(self):
        with tempfile.TemporaryDirectory() as path:
            app = App(config_dir=path, start_hidden=True)
            app._waiting_for_ui = True
            app.show_window()
            app.quit()
            with patch("codepoint.ui.main_window.MainWindow") as window:
                self.assertEqual(app.run(), 0)
                first, = window.return_value.run.call_args.args
                self.assertEqual(first.kind, UiBridge.SHOW_WINDOW)
                self.assertEqual(app.bridge.poll()[0].kind, UiBridge.QUIT)

    def test_history_compacts_large_images_losslessly(self):
        history = ClipboardHistory()
        raw = ((8, b"RGB" * 200000), (17, b"extra"))
        clip = Clip("图片", "图", raw, thumbnail=b"small")
        history.add(clip)
        history.add(clip)
        stored, = history.snapshot()
        self.assertLess(stored.size, clip.size / 10)
        self.assertEqual(tuple(stored.raw_formats()), raw)
        self.assertEqual(stored.thumbnail, clip.thumbnail)
        history.remove(stored)
        self.assertFalse(history.snapshot())


class WorkspaceTests(unittest.TestCase):
    def setUp(self):
        import tkinter as tk
        from codepoint.ui.main_window import MainWindow
        from codepoint.ui.ports import NullFacade
        self.app = NullFacade()
        try:
            self.win = MainWindow(self.app, UiBridge(), start_hidden=True)
        except tk.TclError as exc:
            if "display" in str(exc).lower():
                self.skipTest(str(exc))
            raise
        self.addCleanup(self.win.destroy)
        self.root = self.win.root
        self.root.geometry("720x520+5000+5000")

    def test_first_show_small_window_and_reuse(self):
        self.assertFalse(self.win._pages)
        self.win.show()
        self.root.update()
        self.assertTrue(all(b.winfo_height() >= 40 for b in self.win._nav.values()))
        self.win.show_page("general")
        general = self.win._pages["general"]
        self.win.show_page("tools")
        tools = self.win._pages["tools"]
        tools._on_engine("LibreTranslate")
        self.assertEqual(self.app.get_settings().translation_engine, "libre")
        self.win.show_page("general")
        self.win.show_page("home")
        old = general.content.winfo_children()
        self.win.show_page("general")
        self.assertEqual(general.content.winfo_children(), old)
        self.app.get_settings().require_ime = not self.app.get_settings().require_ime
        self.win.refresh_all()
        self.assertNotEqual(general.content.winfo_children(), old)

    def test_filter_search_and_choose(self):
        from codepoint.ui.history_window import HistoryWindow
        history = self.app.history
        a = Clip("文件", "file.txt", ((15, b"A"),))
        b = Clip("文本", "Text", ((13, b"B"),))
        history.add(a)
        history.add(b)
        chosen = []
        box = HistoryWindow(self.root, history, chosen.append, (5000, 5000, 720, 600))
        box._filter("文件")
        self.assertEqual(box._items, [a])
        box._query.set("test")
        self.assertEqual(box._items, [])
        box._query.set("FILE")
        self.assertEqual(box._items, [a])
        box._filter("全部")
        box._query.set("")
        box._move(1)
        box.paste()
        self.assertEqual(chosen, [a])

    def test_screenshot_toolbar_and_undo(self):
        from codepoint.ui.screenshot_window import ScreenshotWindow
        frame = DesktopFrame(5000, 5000, 800, 360, b"RGB" * (800*360))
        copied = []
        shot = ScreenshotWindow(self.root, frame, (5000, 5000, 800, 360),
                                lambda *args: copied.append(args) or True, lambda: None, self.app)
        shot.select_all()
        self.assertLessEqual(shot.tools.winfo_reqwidth(), frame.width)
        shot._pick("方框")
        shot._points = [(20, 20), (130, 60)]
        shot._annotate()
        self.assertTrue(shot._composite)
        shot.undo()
        self.assertIsNone(shot._composite)
        shot.copy()
        self.assertEqual(copied, [(frame, (0, 0, 800, 360))])
