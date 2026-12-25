"""划词、翻译请求及截图标注。全部使用合成内容，不请求外部接口。"""

import io
import json
import tempfile
import unittest
from unittest.mock import Mock, patch

from PIL import Image

from codepoint.app import App
from codepoint.core.config import merge_with_defaults
from codepoint.core.events import WindowInfo
from codepoint.platform_win import editor_context, focus_state
from codepoint.services import translation as tr
from codepoint.services.annotations import Mark, render
from codepoint.ui.bridge import UiBridge


class TestAnnotation(unittest.TestCase):
    def test_shape_and_undo_do_not_modify_original(self):
        original = Image.new("RGB", (160, 80), "white")
        points = ((10, 10), (70, 60))
        for name in ("画笔", "方框", "椭圆", "箭头", "文字", "译文"):
            with self.subTest(name=name):
                image = render(original, [Mark(name, points, "red", 3, "Test")])
                self.assertNotEqual(image.tobytes(), original.tobytes())
                self.assertEqual(image.size, original.size)
        self.assertEqual(render(original, []).tobytes(), bytes([255]) * 160 * 80 * 3)

    def test_translation_must_fit(self):
        with self.assertRaises(ValueError):
            render(Image.new("RGB", (12, 12)), [Mark("译文", ((0, 0),), "black", 1, "too long")])


class TestTranslation(unittest.TestCase):
    def test_upgrade_and_roundtrip(self):
        settings = merge_with_defaults({"screenshot_hotkey": "Ctrl+Shift+A"})
        self.assertEqual(settings.translation_hotkey, "Ctrl+Alt+T")
        self.assertEqual(settings.screenshot_hotkey, "Ctrl+Shift+A")
        settings.translation_engine = "libre"
        settings.translation_hotkey_enabled = False
        settings.translation_hotkey = "Ctrl+Shift+H"
        settings.libretranslate_url = "http://localhost:8001"
        loaded = merge_with_defaults(settings.to_dict())
        self.assertEqual(loaded.translation_engine, "libre")
        self.assertFalse(loaded.translation_hotkey_enabled)
        self.assertEqual(loaded.translation_hotkey, "Ctrl+Shift+H")
        self.assertEqual(loaded.libretranslate_url, settings.libretranslate_url)

    def test_direction(self):
        self.assertEqual(tr.target_for("按下启动按钮"), "英语")
        self.assertEqual(tr.target_for("Start the motor."), "简体中文")
        self.assertEqual(tr.target_for("日本語の文章です"), "简体中文")

    def test_ai_sends_only_text(self):
        settings = merge_with_defaults({"ai_provider": "openai", "ai_model": "test",
                                        "ai_base_url": "http://localhost:8123/v1"})
        response = {"choices": [{"message": {"content": "第一行\n第二行"}}]}
        with patch("codepoint.services.ai_provider._post_json", return_value=response) as post:
            self.assertEqual(tr.translate("example", "简体中文", tr.AI, settings), "第一行\n第二行")
        messages = post.call_args.args[1]["messages"]
        self.assertEqual(messages[1:], [{"role": "user", "content": "example"}])
        self.assertIn("简体中文", messages[0]["content"])

    def test_failed_free_request_does_not_fallback(self):
        settings = merge_with_defaults({})
        with patch.object(tr.request, "urlopen", side_effect=OSError) as request:
            with self.assertRaises(tr.TranslationError):
                tr.translate("hello", "简体中文", tr.FREE, settings)
            request.assert_called_once()
            self.assertIn("langpair=en%7Czh-CN", request.call_args.args[0])

    def test_libre_no_ai_credentials(self):
        settings = merge_with_defaults({"ai_api_key": "test-key", "libretranslate_url": "http://localhost:5000"})
        with patch.object(tr.request, "urlopen", return_value=io.BytesIO(b'{"translatedText":"Hi"}')) as call:
            self.assertEqual(tr.translate("你好", "英语", tr.LIBRE, settings), "Hi")
            req = call.call_args.args[0]
            self.assertEqual(req.full_url, "http://localhost:5000/translate")
            self.assertNotIn("Authorization", req.headers)
            self.assertEqual(json.loads(req.data)["q"], "你好")


class TestSelectedText(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.app = App(config_dir=directory.name)
        self.focus = focus_state.FocusState(123, 321, "Edit")

    def test_key_conflicts(self):
        self.app._hotkeys = Mock()
        for key in ["Ctrl+C", "Alt+Ctrl+S", "Ctrl+Alt+V", "Ctrl+Alt+G", "Ctrl+Alt+A"]:
            self.assertFalse(self.app.set_translation_hotkey(key))
        self.assertFalse(self.app.set_screenshot_hotkey("Ctrl+Alt+T"))
        self.assertFalse(self.app.set_history_hotkey("Ctrl+Alt+T"))
        self.assertTrue(self.app.set_translation_hotkey("Ctrl+Shift+F6"))

    def _run(self, selected, after):
        with patch("codepoint.app.foreground.query", return_value=WindowInfo(hwnd=123, pid=90001)), \
                patch("codepoint.app.input_simulator.wait_modifiers_released", return_value=True), \
                patch.object(focus_state, "query", side_effect=[self.focus, after]), \
                patch.object(editor_context, "read", return_value=editor_context.EditorContext(
                    selection=selected, prefix="hidden", suffix="secret")), \
                patch.object(self.app, "_copy_for_translation") as copy:
            self.app._translate_selection(self.focus)
            copy.assert_not_called()
            return self.app.bridge.poll()

    def test_only_selection_passed_to_window(self):
        event, = self._run(" selected ", self.focus)
        self.assertEqual(event.kind, UiBridge.TRANSLATE_SELECTION)
        self.assertEqual(event.get("text"), "selected")

    def test_empty_or_changed_focus_never_sent(self):
        self.assertEqual(self._run("", self.focus), [])
        self.assertEqual(self._run("selected", focus_state.FocusState(456, 789, "Edit")), [])

    def test_no_copy_from_wrong_owner(self):
        with patch("codepoint.app.history_io.capture"), \
                patch("codepoint.app.clipboard_io.sequence_number", side_effect=[100, 101]), \
                patch("codepoint.app.input_simulator.modifiers_pressed", return_value=False), \
                patch("codepoint.app.input_simulator.copy_selection"), \
                patch("codepoint.app.clipboard_io.selected_from", return_value=None), \
                patch("codepoint.app.history_io.restore") as restore:
            self.assertEqual(self.app._copy_for_translation(3, lambda: True), "")
            restore.assert_not_called()
