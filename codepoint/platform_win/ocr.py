"""使用 Windows 本机 OCR 语言包。只接收选区像素，不生成临时图片。"""

from __future__ import annotations

import re

from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from PIL import Image


def recognize(image: Image.Image) -> str:
    from PIL import Image
    import winrt.runtime as runtime
    from winrt.windows.graphics.imaging import BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap
    from winrt.windows.media.ocr import OcrEngine
    from winrt.windows.storage.streams import DataWriter

    runtime.init_apartment(runtime.MTA)
    try:
        engine = OcrEngine.try_create_from_user_profile_languages()
        if not engine and OcrEngine.available_recognizer_languages:
            engine = OcrEngine.try_create_from_language(OcrEngine.available_recognizer_languages[0])
        if not engine:
            raise ValueError("请在 Windows 的语言选项中安装 OCR 语言包。")
        limit = min(OcrEngine.max_image_dimension, 4096)
        scale = min(2, limit / max(image.size))
        if scale != 1:
            image = image.resize(tuple(max(1, round(n * scale)) for n in image.size),
                                 Image.Resampling.LANCZOS)
        writer = DataWriter()
        writer.write_bytes(image.convert("RGBA").tobytes("raw", "BGRA"))
        bitmap = SoftwareBitmap.create_copy_with_alpha_from_buffer(
            writer.detach_buffer(), BitmapPixelFormat.BGRA8, *image.size, BitmapAlphaMode.IGNORE)
        try:
            result = engine.recognize_async(bitmap).get()
            text = "\n".join(line.text for line in result.lines)
            return re.sub(r"(?<=[\u3400-\u9fff]) +(?=[\u3400-\u9fff])", "", text).strip()
        finally:
            bitmap.close()
    finally:
        runtime.uninit_apartment()
