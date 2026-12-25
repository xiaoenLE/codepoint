"""验证百度翻译、独立标注与钉图。使用本地合成图片和假响应。"""

import hashlib
import io
import json
import tempfile
import threading
import time
import tkinter as tk
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch
from urllib.parse import parse_qs

from PIL import Image

from codepoint.app import App
from codepoint.core.config import merge_with_defaults
from codepoint.core.portable import build_payload
from codepoint.core.screenshot import DesktopFrame
from codepoint.services import translation as tr
from codepoint.services.annotations import Mark, bounds, hit_test, positioned, render, shift, sprite
from codepoint.ui.mark_editor import MarkEditor
from codepoint.ui.pinned_window import PinnedWindow
from codepoint.ui.screenshot_window import ScreenshotWindow
from codepoint.ui.styles import install_styles
from codepoint.ui.translation_window import TranslationWindow
from codepoint.ui.ports import NullFacade


class BaiduTests(unittest.TestCase):
    def setUp(self):
        self.settings = merge_with_defaults({"translation_engine": "baidu", "baidu_appid": "123",
                                             "baidu_secret_key": "sample-key", "ai_api_key": "other-key"})

    def test_signature_and_multiline(self):
        text = "one & two\n你好+%"
        reply = {"trans_result": [{"dst": "你好"}, {"dst": "世界"}]}
        with patch.object(tr.request, "urlopen", return_value=io.BytesIO(json.dumps(reply).encode())) as url:
            self.assertEqual(tr.translate(text, "简体中文", tr.BAIDU, self.settings), "你好\n世界")
        req = url.call_args.args[0]
        self.assertEqual(req.get_method(), "POST")
        self.assertEqual(req.full_url, "https://fanyi-api.baidu.com/api/trans/vip/translate")
        self.assertEqual(tr.destination(self.settings, tr.BAIDU), "fanyi-api.baidu.com")
        params = parse_qs(req.data.decode())
        self.assertEqual(params["q"], [text])
        self.assertEqual(params["from"], ["auto"])
        self.assertEqual(params["to"], ["zh"])
        self.assertEqual(params["appid"], ["123"])
        raw = "123"+text+params["salt"][0]+"sample-key"
        self.assertEqual(params["sign"], [hashlib.md5(raw.encode()).hexdigest()])
        self.assertNotIn(b"sample-key", req.data)
        self.assertNotIn(b"other-key", req.data)

    def test_languages(self):
        for target, code in zip(tr.LANGUAGES, ("zh", "en", "jp", "kor", "de", "fra", "spa", "ru")):
            with patch.object(tr.request, "urlopen", return_value=io.BytesIO(
                    b'{"trans_result":[{"dst":"ok"}]}')) as url:
                tr.translate("word", target, tr.BAIDU, self.settings)
                self.assertEqual(parse_qs(url.call_args.args[0].data.decode())["to"], [code])

    def test_failure_does_not_retry_or_pass_on_text(self):
        with patch.object(tr.request, "urlopen", return_value=io.BytesIO(
                b'{"error_code":"54001","error_msg":"private data"}')) as url:
            with self.assertRaisesRegex(tr.TranslationError, "签名") as error:
                tr.translate("text", "英语", tr.BAIDU, self.settings)
            self.assertNotIn("private", str(error.exception))
            url.assert_called_once()

    def test_missing_secret_and_long_input(self):
        with patch.object(tr.request, "urlopen") as url:
            with self.assertRaises(tr.TranslationError):
                tr.translate("文"*2001, "英语", tr.BAIDU, self.settings)
            self.settings.baidu_secret_key = ""
            with self.assertRaisesRegex(tr.TranslationError, "APP ID"):
                tr.translate("ok", "英语", tr.BAIDU, self.settings)
            url.assert_not_called()

    def test_microsoft_post_and_detect(self):
        self.settings.microsoft_key = "azure-key"
        self.settings.microsoft_region = "eastasia"
        detected = []
        data = [{"detectedLanguage": {"language": "en"}, "translations": [{"text": "测试"}]}]
        with patch.object(tr.request, "urlopen", return_value=io.BytesIO(json.dumps(data).encode())) as url:
            result = tr.translate("test", "简体中文", tr.MICROSOFT, self.settings,
                                  detected=detected.append)
        req = url.call_args.args[0]
        self.assertEqual(req.full_url, "https://api.cognitive.microsofttranslator.com/translate?api-version=3.0&to=zh-Hans")
        self.assertEqual(json.loads(req.data), [{"Text": "test"}])
        self.assertEqual(req.get_header("Ocp-apim-subscription-key"), "azure-key")
        self.assertEqual(req.get_header("Ocp-apim-subscription-region"), "eastasia")
        self.assertNotIn("sample-key", str(req.header_items()))
        self.assertEqual(result, "测试")
        self.assertEqual(detected, ["en"])

    def test_global_microsoft_only_and_no_key(self):
        with patch.object(tr.request, "urlopen", return_value=io.BytesIO(
                b'[{"translations":[{"text":"ok"}]}]')) as url:
            with self.assertRaisesRegex(tr.TranslationError, "Azure"):
                tr.translate("测试", "英语", tr.MICROSOFT, self.settings)
            url.assert_not_called()
            self.settings.microsoft_key = "example"
            tr.translate("测试", "英语", tr.MICROSOFT, self.settings, source="简体中文")
            req = url.call_args.args[0]
            self.assertIn("from=zh-Hans", req.full_url)
            self.assertIsNone(req.get_header("Ocp-apim-subscription-region"))
            self.assertEqual(tr.providers(tr.MICROSOFT), (tr.MICROSOFT,))

    def test_storage_and_export(self):
        with tempfile.TemporaryDirectory() as directory:
            app = App(config_dir=directory)
            self.settings.microsoft_key = "azure-test-key"
            self.settings.microsoft_region = "eastasia"
            self.assertTrue(app.store.save(self.settings))
            saved = app.store.path.read_text(encoding="utf8")
            self.assertNotIn("sample-key", saved)
            self.assertNotIn("azure-test-key", saved)
            restored, error = app.store.load()
            self.assertIsNone(error)
            self.assertEqual(restored.baidu_secret_key, "sample-key")
            self.assertEqual(restored.microsoft_key, "azure-test-key")
            self.assertEqual(restored.microsoft_region, "eastasia")
            self.assertNotIn("azure-test-key", json.dumps(build_payload(restored)))
            self.assertEqual(restored.translation_engine, "baidu")
            self.assertEqual(restored.baidu_appid, "123")
            self.assertNotIn("sample-key", json.dumps(build_payload(restored)))
            app.shutdown()


class ShapeTests(unittest.TestCase):
    def test_hit_drag_and_sprite_match_output(self):
        size = (410, 240)
        for tool in ("方框", "椭圆", "箭头", "画笔", "文字", "译文"):
            with self.subTest(tool=tool):
                pts = ((20, 30), (80, 90)) if tool not in ("文字", "译文") else ((20, 30),)
                mark = Mark(tool, pts, "red", 4, "Test")
                self.assertEqual(hit_test([mark], size, (50, 60) if len(pts)>1 else (24, 35)), 0)
                moved = shift(mark, 40, 20)
                self.assertEqual(moved.points[0], (60, 50))
                self.assertIsNone(hit_test([moved], size, (20, 30)))
                rect = bounds(moved, size)
                layer = sprite(moved, size, rect)
                image = Image.new("RGB", size, "white")
                expected = render(image, [moved])
                image.paste(layer, rect[:2], layer)
                self.assertEqual(image.getbbox(), expected.getbbox())
                self.assertEqual(image.getpixel((70, 60)), expected.getpixel((70, 60)))

    def test_hit_order_and_empty_space(self):
        line = Mark("画笔", ((10, 10), (160, 160)), "black", 4)
        box = Mark("方框", ((35, 35), (200, 190)), "black", 2)
        size = (250, 200)
        self.assertIsNone(hit_test([line], size, (30, 140)))
        self.assertEqual(hit_test([line, box], size, (75, 75)), 0)
        self.assertEqual(hit_test([line, box], size, (35, 35)), 1)

    def test_position_near_edges(self):
        size = (180, 80)
        for kind in ("文字", "译文"):
            mark = positioned(Mark(kind, ((179, 78),), "red", 3, "test"), size)
            self.assertEqual(bounds(mark, size)[2:], size)


class EditingTests(unittest.TestCase):
    def setUp(self):
        try:
            self.root = tk.Tk()
        except tk.TclError as exc:
            self.skipTest(str(exc))
        self.root.withdraw()
        self.addCleanup(self.root.destroy)
        install_styles(self.root)
        self.frame = DesktopFrame(4800, 4800, 900, 460, b"\x23\x45\x67" * (900*460))
        self.copied = []

    def make_shot(self):
        shot = ScreenshotWindow(self.root, self.frame, (4800, 4800, 900, 460),
                                lambda f, b: self.copied.append(f) or True, lambda: None, None)
        shot._draw((20, 20, 420, 270))
        shot._toolbar()
        shot.update()
        return shot

    @staticmethod
    def mouse(shot, x, y):
        return SimpleNamespace(widget=shot.region, x_root=shot.winfo_rootx()+shot.box[0]+x,
                               y_root=shot.winfo_rooty()+shot.box[1]+y)

    def test_drag_undo_delete(self):
        shot = self.make_shot()
        original = Mark("文字", ((24, 35),), "red", 4, "hello")
        shot._redraw_marks([original])
        shot._press(self.mouse(shot, 27, 38))
        shot._drag(self.mouse(shot, 55, 61))
        shot._release(self.mouse(shot, 67, 78))
        self.assertEqual(shot._marks[0].points, ((64, 75),))
        self.assertEqual(shot.box, (20, 20, 420, 270))
        shot.delete_selected()
        self.assertFalse(shot._marks)
        shot.undo()
        self.assertEqual(shot._marks[0].points, ((64, 75),))
        shot.undo()
        self.assertEqual(shot._marks, [original])
        shot.undo()
        self.assertFalse(shot._marks)

    def test_dialog_multiline_and_color(self):
        shot = self.make_shot()
        result = []
        shot._saving = True
        dialog = MarkEditor(shot, Mark("文字", ((0, 0),), "red", 4),
                            ("red", "green"), lambda *values: result.append(values))
        dialog._accept()
        self.assertFalse(result)
        dialog.editor.insert("1.0", "one\ntwo")
        dialog._resize(2)
        dialog._choose(SimpleNamespace(x=40))
        dialog._accept()
        self.assertEqual(result, [("one\ntwo", 26, "green")])

    def test_two_independent_translations_and_ocr_consent(self):
        facade = NullFacade()
        facade.get_settings().translation_engine = "compare"
        facade.recognize_screenshot = lambda _: "hello"
        parent = self.make_shot()
        parent._saving = True
        applied = []
        both = threading.Barrier(2, timeout=2)
        def simulate(text, target, provider, settings, **kw):
            both.wait()
            if provider == tr.BAIDU:
                raise tr.TranslationError("百度测试错误")
            return "微软结果"
        def wait(panel):
            end = time.monotonic() + 3
            while panel._pending and time.monotonic() < end:
                self.root.update()
                time.sleep(.01)
            self.assertFalse(panel._pending)
        with patch.object(tr, "translate", side_effect=simulate) as translate:
            panel = TranslationWindow(parent, facade, Image.new("RGB", (4, 4)), applied.append)
            wait(panel)
            translate.assert_not_called()
            self.assertEqual(panel.source.get("1.0", "end-1c"), "hello")
            panel.translate()
            wait(panel)
            self.assertEqual(translate.call_count, 2)
            self.assertEqual(panel.output.get("1.0", "end-1c"), "百度测试错误")
            panel.apply(0)
            self.assertFalse(applied)
            panel.apply(1)
            self.assertEqual(applied, ["微软结果"])

    def test_three_pins_independent_and_original_pixels_survive_zoom(self):
        for i in range(3):
            shot = self.make_shot()
            shot._add_translation(f"Line {i}")
            expected = shot._composite.rgb
            shot.pin()
            self.root.update()
        pins = [child for child in self.root.winfo_children() if isinstance(child, PinnedWindow)]
        self.assertEqual(len(pins), 3)
        self.assertTrue(all(pin.attributes("-topmost") for pin in pins))
        pin = pins[-1]
        pin._zoom(SimpleNamespace(x_root=4850, y_root=4850, delta=-120))
        pin.update()
        self.assertLess(pin.winfo_width(), pins[0].winfo_width())
        pin.copy()
        self.assertEqual(self.copied[-1].rgb, expected)
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "pin.png"
            with patch("codepoint.ui.pinned_window.filedialog.asksaveasfilename", return_value=path):
                pin.save()
            with Image.open(path) as img:
                self.assertEqual(img.tobytes(), expected)
        pins[0].destroy()
        self.assertTrue(pin.winfo_exists())
        with patch("codepoint.ui.pinned_window.messagebox.askokcancel", return_value=True):
            pin._close_all()
        self.assertFalse(self.root.winfo_children())
