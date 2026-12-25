"""在选区原图上依次绘制标注。预览、复制和 PNG 使用同一渲染结果。"""

from __future__ import annotations

from dataclasses import dataclass, replace
from functools import lru_cache
import math
import os
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont


@dataclass(frozen=True)
class Mark:
    tool: str
    points: tuple
    color: str
    width: int
    text: str = ""
    font_size: int = 0


def crop(frame, box):
    x, y, right, bottom = box
    data = b"".join(frame.rgb[(j * frame.width + x) * 3:(j * frame.width + right) * 3]
                    for j in range(y, bottom))
    return Image.frombytes("RGB", (right - x, bottom - y), data)


@lru_cache(maxsize=32)
def font(size):
    for name in ("msyh.ttc", "simsun.ttc", "arial.ttf"):
        try:
            return ImageFont.truetype(str(Path(os.environ.get("WINDIR", "C:/Windows")) / "Fonts" / name),
                                      size=size)
        except OSError:
            pass
    return ImageFont.load_default(size=size)


def _fit(text, size, max_width, max_height):
    if len(text) > 4000:
        raise ValueError("译文过长，请缩短内容或复制文字。")
    for n in range(size, 9, -2):
        face = font(n)
        widths = {}
        rows, line, width = [], "", 0
        for ch in text:
            if ch not in widths:
                widths[ch] = face.getlength(ch)
            advance = widths[ch]
            if ch == "\n" or (line and width + advance > max_width):
                rows.append(line)
                line, width = "", 0
                if ch == "\n":
                    continue
            line += ch
            width += advance
        if (len(rows) + 1) * (sum(face.getmetrics()) + 2) <= max_height:
            return "\n".join(rows + [line]), face
    raise ValueError("选区太小，放不下全部译文。请缩短译文或复制文字。")


def shift(mark, dx, dy):
    return replace(mark, points=tuple((x + dx, y + dy) for x, y in mark.points))


def _arrow(mark):
    x0, y0 = mark.points[0]
    x, y = mark.points[-1]
    angle = math.atan2(y - y0, x - x0)
    length = min(5 * mark.width, math.hypot(y - y0, x - x0) * .55)
    return [(x, y)] + [(round(x - length * math.cos(angle + a)),
                        round(y - length * math.sin(angle + a))) for a in (-.45, .45)]


def _layout(mark, size):
    # 文字的锚点即外接框左上角。绘制、选取和拖动共享同一套排版。
    if mark.tool == "译文":
        text, face = _fit(mark.text, mark.font_size or 22, size[0]-16, size[1]-16)
        pad, stroke = 8, 0
    else:
        text, face = mark.text, font(mark.font_size or 12 + mark.width * 3)
        pad, stroke = 0, 1
    draw = ImageDraw.Draw(Image.new("L", (1, 1)))
    left, top, right, bottom = draw.multiline_textbbox(
        (0, 0), text, font=face, spacing=2, stroke_width=stroke)
    w, h = right-left+2*pad, bottom-top+2*pad
    if w > size[0] or h > size[1]:
        raise ValueError("文字超出选区，请减小字号、换行或缩短内容。")
    return text, face, (pad-left, pad-top), (w, h)


def bounds(mark, size):
    """选区内像素坐标，右边和下边不包含在内。"""
    if mark.tool in ("文字", "译文"):
        x, y = mark.points[-1]
        w, h = _layout(mark, size)[3]
        return x, y, x + w, y + h
    points = mark.points
    if mark.tool == "箭头":
        points += tuple(_arrow(mark))
    xs, ys = zip(*points)
    pad = mark.width // 2 if mark.tool in ("画笔", "箭头") else 0
    return min(xs)-pad, min(ys)-pad, max(xs)+pad+1, max(ys)+pad+1


def clamp_delta(rect, size, dx, dy):
    x, y, right, bottom = rect
    return (max(-x, min(dx, size[0]-right)), max(-y, min(dy, size[1]-bottom)))


def positioned(mark, size):
    return shift(mark, *clamp_delta(bounds(mark, size), size, 0, 0))


def _near_segment(point, a, b, radius):
    dx, dy = b[0]-a[0], b[1]-a[1]
    x, y = point[0]-a[0], point[1]-a[1]
    t = max(0, min(1, (x*dx+y*dy) / max(1, dx*dx+dy*dy)))
    return math.hypot(x-t*dx, y-t*dy) <= radius


def hit_test(marks, size, point):
    """优先选择最上层可见笔迹，空心图形的内部也可拖动。"""
    x, y = point
    inside = None
    for i in reversed(range(len(marks))):
        mark = marks[i]
        left, top, right, bottom = bounds(mark, size)
        if not (left-5 <= x <= right+5 and top-5 <= y <= bottom+5):
            continue
        if mark.tool in ("文字", "译文"):
            return i
        if mark.tool in ("方框", "椭圆"):
            distance = min(x-left, y-top, right-x, bottom-y)
            if mark.tool == "椭圆":
                rx, ry = (right-left)/2, (bottom-top)/2
                distance = (1-math.hypot((x-left-rx)/rx, (y-top-ry)/ry))*min(rx, ry)
            if -5 <= distance <= mark.width+5:
                return i
            if distance > 0 and inside is None:
                inside = i
        else:
            points = mark.points
            if mark.tool == "箭头":
                points += tuple(_arrow(mark))
            if any(_near_segment(point, a, b, 5+mark.width/2)
                   for a, b in zip(points, points[1:] or points)):
                return i
    return inside


def _paint(draw, mark, size):
    points, color, width = mark.points, mark.color, mark.width
    x0, y0 = points[0]
    x, y = points[-1]
    if mark.tool == "画笔":
        draw.line(points, color, width=width, joint="curve")
        radius = width // 2
        for px, py in (points[0], points[-1]):
            draw.ellipse((px-radius, py-radius, px+radius, py+radius), fill=color)
    elif mark.tool in ("方框", "椭圆"):
        box = (min(x0, x), min(y0, y), max(x0, x), max(y0, y))
        shape = draw.rectangle if mark.tool == "方框" else draw.ellipse
        shape(box, outline=color, width=width)
    elif mark.tool == "箭头":
        draw.line((x0, y0, x, y), color, width)
        draw.polygon(_arrow(mark), color)
    elif mark.tool in ("文字", "译文"):
        text, face, (ox, oy), (w, h) = _layout(mark, size)
        if mark.tool == "译文":
            draw.rectangle((x, y, x+w-1, y+h-1), fill="black" if color.lower() == "#ffffff" else "white")
        draw.multiline_text((x+ox, y+oy), text, font=face, fill=color, spacing=2,
                            stroke_width=int(mark.tool == "文字"),
                            stroke_fill="black" if color.lower() == "#ffffff" else "white")


def sprite(mark, size, rect):
    """只为正在移动的标注生成一次透明图层。"""
    left, top, right, bottom = rect
    layer = Image.new("RGBA", (max(1, right-left), max(1, bottom-top)))
    _paint(ImageDraw.Draw(layer), shift(mark, -left, -top), size)
    return layer


def render(image, marks):
    output = image.copy()
    draw = ImageDraw.Draw(output)
    for mark in marks:
        _paint(draw, mark, image.size)
    return output
