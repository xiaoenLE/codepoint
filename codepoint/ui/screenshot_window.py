"""在静止的桌面快照上框选，工具条和遮罩不参与输出。"""

from __future__ import annotations

from dataclasses import replace
import time
import tkinter as tk
from tkinter import filedialog

from ..core.screenshot import DesktopFrame
from ..services.annotations import (Mark, bounds, clamp_delta, crop, hit_test, positioned,
                                    render, shift, sprite)
from .mark_editor import MarkEditor
from .pinned_window import PinnedWindow
from . import theme, widgets
from .translation_window import TranslationWindow

_SHADE = bytes(i * 56 // 100 for i in range(256))


def _photo_image(master, header, pixels):
    # 用 put 写入像素，避免 PhotoImage 的 -data 选项再持有整份 PPM 数据。
    image = tk.PhotoImage(master=master)
    image.tk.call(str(image), "put", header + pixels, "-format", "PPM")
    return image


class _Tool(tk.Canvas):
    """截图浮条中的图标、命令或颜色。"""

    def __init__(self, master, label, command, *, icon="", width=62, ink=None,
                 fill=None, height=34):
        super().__init__(master, width=width, height=height, bg=theme.SIDEBAR_BG,
                         bd=0, highlightthickness=0, cursor="hand2", takefocus=True)
        self.label, self.icon, self.ink = label, icon, ink
        self._width_px, self._height_px = width, height
        self._fill = fill
        self._active = self._hover = False
        self._enabled = True
        self._command = command
        self.bind("<Button-1>", self._invoke)
        self.bind("<space>", self._invoke)
        self.bind("<Enter>", lambda e: self._highlight(True))
        self.bind("<Leave>", lambda e: self._highlight(False))
        self.bind("<FocusIn>", self._draw)
        self.bind("<FocusOut>", self._draw)
        self._draw()

    def _invoke(self, event):
        if self._enabled:
            self._command()
        return "break"

    def _highlight(self, on):
        self._hover = on
        self._draw()

    def select(self, on):
        if self._active != on:
            self._active = on
            self._draw()

    def enable(self, on):
        self._enabled = on
        self.configure(cursor="hand2" if on else "arrow")
        self._draw()

    def _draw(self, event=None):
        self.delete("all")
        w, h = self._width_px, self._height_px
        x, y = w/2, h/2
        hot = (self._hover or self.focus_get() is self) and self._enabled
        if self.ink:
            if hot or self._active:
                self.create_oval(x-11, y-11, x+11, y+11, outline=theme.BG, width=2)
            self.create_oval(x-7, y-7, x+7, y+7, fill=self.ink,
                             outline=theme.SIDEBAR_MUTED if self.ink == theme.TEXT else self.ink)
            return
        bg = theme.PRIMARY if self._active else self._fill
        if hot:
            bg = theme.PRIMARY_HOVER if bg else theme.SIDEBAR_HOVER
        if bg:
            widgets.rounded_rect(self, 1, 1, w-1, h-1, 7, fill=bg, outline=bg)
        fg = theme.BG if self._enabled else theme.TEXT_MUTED
        if self.icon:
            ix = x-18 if self.label else x
            if self.label == "移动":
                self.create_line(ix-8, y, ix+8, y, fill=fg, arrow="both", arrowshape=(4, 4, 2))
                self.create_line(ix, y-8, ix, y+8, fill=fg, arrow="both", arrowshape=(4, 4, 2))
            elif self.icon in ("方框", "椭圆"):
                draw = self.create_rectangle if self.icon == "方框" else self.create_oval
                draw(ix-7, y-6, ix+7, y+6, outline=fg, width=1)
            elif self.icon == "箭头":
                self.create_line(ix-6, y+6, ix+6, y-6, fill=fg, arrow="last", width=2)
            else:
                self.create_text(ix, y, text=self.icon, font=("Segoe MDL2 Assets", 12), fill=fg)
        if self.label:
            self.create_text(x + (10 if self.icon else 0), y, text=self.label,
                             font=theme.F_BODY, fill=fg)


class ScreenshotWindow(tk.Toplevel):
    def __init__(self, root, frame: DesktopFrame, work_area, copy, restore, facade):
        super().__init__(root, bg=theme.TEXT)
        self.withdraw()
        self.frame = frame
        self._copy = copy
        self._facade = facade
        self._tool = "移动"
        self._ink = theme.DANGER
        self._marks = []
        self._undo_stack = []
        self._selected = self._drag_mark = self._ghost = None
        self._text_size = 24
        self._points = []
        self._composite = self._preview = None
        self._restore = restore
        self._saving = False
        self._start = None
        self._move_from = None
        self.box = None
        ax, ay, aw, ah = work_area
        self._area = ax - frame.left, ay - frame.top, aw, ah
        self.title("截图 · 码点助手")
        self.overrideredirect(True)
        self.attributes("-topmost", True)
        self.geometry(f"{frame.width}x{frame.height}+{frame.left}+{frame.top}")
        try:
            self._build()
            self.deiconify()
            self.lift()
            self.focus_force()
        except Exception:
            self.destroy()
            raise

    def _build(self):
        frame = self.frame
        header = f"P6\n{frame.width} {frame.height}\n255\n".encode()
        self._photo = _photo_image(self, header, frame.rgb)
        self._shade = _photo_image(self, header, frame.rgb.translate(_SHADE))
        self.back = tk.Canvas(self, highlightthickness=0, cursor="crosshair")
        self.back.pack(fill="both", expand=True)
        self.back.create_image(0, 0, anchor="nw", image=self._shade)
        # 用小画布裁出亮区，拖动时只改画布位置和大小，避免逐帧复制像素。
        self.region = tk.Canvas(self, highlightthickness=2, highlightbackground=theme.PRIMARY,
                                highlightcolor=theme.PRIMARY, cursor="fleur")
        self._image = self.region.create_image(0, 0, anchor="nw", image=self._photo)
        self.size = tk.Label(self, bg=theme.PRIMARY, fg=theme.TEXT_ON_PRIMARY,
                             font=theme.F_SMALL, padx=8, pady=3)
        bg = theme.SIDEBAR_BG
        self.tools = tk.Frame(self, bg=bg, padx=7, pady=6, highlightthickness=1,
                              highlightbackground=theme.SIDEBAR_LINE)
        self.edit = tk.Frame(self.tools, bg=bg)
        self.actions = tk.Frame(self.tools, bg=bg)
        self.actions.pack(fill="x")
        grip = tk.Label(self.actions, bg=bg, fg=theme.SIDEBAR_MUTED,
                        text="⠿", font=("Segoe UI Symbol", 13), cursor="fleur")
        grip.pack(side="left", padx=(0, 4))
        grip.bind("<ButtonPress-1>", self._grab_tools)
        grip.bind("<B1-Motion>", self._move_tools)

        self._buttons = {}
        for name, icon in (("移动", "\ue7c2"), ("画笔", "\ue70f"), ("箭头", "箭头"),
                           ("方框", "方框"), ("椭圆", "椭圆"), ("文字", "\ue8d2")):
            btn = _Tool(self.edit, name, lambda tool=name: self._pick(tool),
                        icon=icon, width=65 if self._area[2] >= 740 else 56)
            btn.pack(side="left", padx=1)
            self._buttons[name] = btn
        self._divider(self.edit)
        self._swatches = {}
        for color in (theme.DANGER, theme.PRIMARY, theme.SUCCESS, theme.WARNING, theme.BG, theme.TEXT):
            swatch = _Tool(self.edit, "", lambda ink=color: self._color(ink), ink=color, width=26)
            swatch.pack(side="left")
            self._swatches[color] = swatch
        self._width = tk.IntVar(self, 4)
        self._weight = _Tool(self.edit, "4 px", self._next_width, width=48, fill=theme.SIDEBAR_HOVER)
        self._weight.pack(side="left", padx=5)
        self._undo = _Tool(self.edit, "撤销", self.undo, icon="\ue7a7", width=62)
        self._undo.pack(side="left")
        self._pick("移动")
        self._swatches[self._ink].select(True)
        self.hint = tk.Label(self.actions, bg=bg, fg=theme.SIDEBAR_TEXT,
                             font=theme.F_BODY, padx=6)
        self.hint.pack(side="left")
        self.reset_button = _Tool(self.actions, "重选", self.reset)
        _Tool(self.actions, "全屏", self.select_all).pack(side="left")
        _Tool(self.actions, "取消", self.cancel).pack(side="left")
        self.pin_button = _Tool(self.actions, "钉图", self.pin, icon="\ue718", width=64,
                                fill=theme.SIDEBAR_HOVER)
        self.translate_button = _Tool(self.actions, "识字翻译", self.translate, width=94,
                                      fill=theme.VIOLET)
        self.save_button = _Tool(self.actions, "保存 PNG", self.save, width=94,
                                 fill=theme.SIDEBAR_HOVER)
        self.copy_button = _Tool(self.actions, "复制   Enter", self.copy, width=106,
                                 fill=theme.PRIMARY)
        self.rule = tk.Frame(self.tools, height=1, bg=theme.SIDEBAR_LINE)
        for surface in (self.back, self.region):
            surface.bind("<ButtonPress-1>", self._press)
            surface.bind("<B1-Motion>", self._drag)
            surface.bind("<ButtonRelease-1>", self._release)
        self.region.bind("<Double-Button-1>", self._double_click)
        self.bind("<Control-z>", self.undo)
        self.bind("<Delete>", self.delete_selected)
        self.bind("<Control-p>", self.pin)
        self.bind("<Control-a>", self.select_all)
        self.bind("<Control-s>", self.save)
        self.bind("<Control-c>", self.copy)
        self.bind("<Return>", self.copy)
        self.bind("<Escape>", self.cancel)
        self.bind("<Button-3>", self.cancel)
        self.bind("<FocusOut>", lambda _: self.after_idle(self._check_focus))
        self.protocol("WM_DELETE_WINDOW", self.cancel)
        self._toolbar()

    @staticmethod
    def _divider(parent):
        tk.Frame(parent, width=1, height=20, bg=theme.SIDEBAR_LINE).pack(side="left", padx=6)

    def _next_width(self):
        sizes = (2, 4, 6, 9)
        self._width.set(next((v for v in sizes if v > self._width.get()), sizes[0]))
        self._weight.label = f"{self._width.get()} px"
        self._weight._draw()
        if self._selected is not None:
            mark = self._marks[self._selected]
            if mark.tool not in ("文字", "译文"):
                self._replace_selected(replace(mark, width=self._width.get()))

    def _grab_tools(self, event):
        self._offset = event.x_root - self.tools.winfo_x(), event.y_root - self.tools.winfo_y()

    def _move_tools(self, event):
        x, y = event.x_root - self._offset[0], event.y_root - self._offset[1]
        self.tools.place(x=max(0, min(x, self.frame.width - self.tools.winfo_width())),
                         y=max(0, min(y, self.frame.height - self.tools.winfo_height())))

    def _pick(self, tool):
        self._select(None)
        self._tool = tool
        self.region.configure(cursor="fleur" if tool == "移动" else "crosshair")
        for name, button in self._buttons.items():
            button.select(name == tool)

    def _color(self, color):
        self._ink = color
        for ink, swatch in self._swatches.items():
            swatch.select(ink == color)
        if self._selected is not None:
            mark = self._marks[self._selected]
            self._replace_selected(replace(mark, color=color))
        elif self._tool == "移动":
            self._pick("画笔")

    def _size(self):
        left, top, right, bottom = self.box
        return right-left, bottom-top

    def _select(self, index):
        self._selected = index
        self.region.delete("selection")
        if index is None:
            return
        mark = self._marks[index]
        left, top, right, bottom = bounds(mark, self._size())
        self.region.create_rectangle(left-1, top-1, right+5, bottom+5, outline=theme.PRIMARY,
                                     dash=(5, 3), width=2, tags="selection")
        self._ink = mark.color
        for ink, button in self._swatches.items():
            button.select(ink == mark.color)
        if mark.tool not in ("文字", "译文"):
            self._width.set(mark.width)
            self._weight.label = f"{mark.width} px"
            self._weight._draw()

    def _double_click(self, event):
        if self._tool == "移动":
            index = hit_test(self._marks, self._size(), self._local(event))
            if index is None:
                return self.copy()
            self._select(index)
            if self._marks[index].tool in ("文字", "译文"):
                self._edit_text(self._marks[index], index)
            return "break"
        self._press(event)

    def _edit_text(self, mark, index=None):
        def submit(text, size, ink):
            edited = positioned(replace(mark, text=text, font_size=size, color=ink), self._size())
            if index is None:
                self._redraw_marks(self._marks + [edited])
            else:
                self._replace_selected(edited)
            if mark.tool == "文字":
                self._text_size = size
            self._pick("移动")
            self._select(len(self._marks)-1 if index is None else index)

        self._saving = True
        try:
            panel = MarkEditor(self, mark, tuple(self._swatches), submit)
            self.wait_window(panel)
        finally:
            self._saving = False
            if self.winfo_exists():
                self.focus_force()

    def _preview_marks(self, marks):
        if marks:
            result = render(crop(self.frame, self.box), marks)
            width, height = result.size
            header = f"P6\n{width} {height}\n255\n".encode()
            data = result.tobytes()
            self._preview = _photo_image(self, header, data)
            self._composite = DesktopFrame(0, 0, width, height, data)
        else:
            self._preview = self._composite = None
        self.region.itemconfigure(self._image, image=self._preview or self._photo)
        self._draw(self.box)

    def _redraw_marks(self, marks, *, remember=True):
        self._preview_marks(marks)
        if remember and marks != self._marks:
            # 仅记录不可变的标注对象，撤销栈不保留截图像素。
            self._undo_stack.append(self._marks)
            del self._undo_stack[:-100]
        self._marks = marks
        self._select(None)
        self._undo.enable(bool(self._undo_stack))

    def _replace_selected(self, mark):
        index = self._selected
        marks = self._marks.copy()
        marks[index] = mark
        self._redraw_marks(marks)
        self._select(index)

    def delete_selected(self, _event=None):
        index = self._selected
        if index is not None and self._drag_mark is None:
            self._redraw_marks(self._marks[:index] + self._marks[index+1:])
        return "break"

    def undo(self, _event=None):
        if self._undo_stack and not self._points and self._drag_mark is None and self._start is None:
            self._redraw_marks(self._undo_stack.pop(), remember=False)
        return "break"

    def _annotate(self):
        points, self._points = self._points, []
        self.region.delete("draft")
        if not points:
            return
        mark = Mark(self._tool, tuple(points), self._ink, self._width.get())
        self._redraw_marks(self._marks + [mark])

    def _drag_selected(self, event):
        from PIL import ImageTk

        origin, rect = self._drag_mark
        x, y = self._local(event)
        dx, dy = clamp_delta(rect, self._size(), x-origin[0], y-origin[1])
        if self._ghost is None and (dx or dy):
            index = self._selected
            layer = sprite(self._marks[index], self._size(), rect)
            self._ghost = ImageTk.PhotoImage(layer, master=self)
            self._preview_marks(self._marks[:index] + self._marks[index+1:])
            self.region.create_image(0, 0, image=self._ghost, anchor="nw", tags="moving")
        if self._ghost is not None:
            self.region.coords("moving", rect[0]+dx+2, rect[1]+dy+2)
            self.region.tag_raise("selection")
            self.region.coords("selection", rect[0]+dx-1, rect[1]+dy-1, rect[2]+dx+5, rect[3]+dy+5)
        return dx, dy

    def _local(self, event):
        x, y = self._point(event)
        left, top, right, bottom = self.box
        return max(0, min(x-left, right-left-1)), max(0, min(y-top, bottom-top-1))

    def _add_translation(self, text):
        mark = Mark("译文", ((0, self._size()[1]),), theme.TEXT, 1, text)
        self._redraw_marks(self._marks + [positioned(mark, self._size())])
        self._pick("移动")
        self._select(len(self._marks)-1)

    def translate(self):
        if not self._ready():
            return
        self._saving = True
        try:
            panel = TranslationWindow(self, self._facade, crop(self.frame, self.box),
                                      self._add_translation)
            self.wait_window(panel)
        finally:
            self._saving = False
            if self.winfo_exists():
                self.focus_force()

    def _check_focus(self):
        if self._saving:
            return
        try:
            widget = self.focus_displayof()
        except KeyError:
            return  # ttk 下拉列表有独立的 Tcl 窗口，没有对应的 tkinter 对象
        if widget is None or widget.winfo_toplevel() != self:
            self.destroy()

    def _point(self, event):
        return event.x_root - self.winfo_rootx(), event.y_root - self.winfo_rooty()

    def _press(self, event):
        if self.box and self._tool != "移动":
            if event.widget != self.region:
                return
            point = self._local(event)
            if self._tool == "文字":
                self._edit_text(Mark("文字", (point,), self._ink, self._width.get(),
                                     font_size=self._text_size))
            else:
                self._points = [point]
            return
        if self.box and event.widget == self.region:
            point = self._local(event)
            index = hit_test(self._marks, self._size(), point)
            self._select(index)
            if index is not None:
                self._drag_mark = point, bounds(self._marks[index], self._size())
                return
        if self._marks and event.widget == self.back:
            return
        self._start = self._point(event)
        if self._marks:
            self.region.itemconfigure(self._image, image=self._photo)
        self._move_from = self.box if event.widget == self.region else None
        self.tools.place_forget()
        if not self._move_from:
            self._undo_stack.clear()
            self._draw(None)

    def _drag(self, event):
        if self._drag_mark is not None:
            self._drag_selected(event)
            return
        if self._points:
            point = self._local(event)
            last = self._points[-1]
            if self._tool == "画笔":
                self._points.append(point)
            else:
                self.region.delete("draft")
                self._points = [self._points[0], point]
                last = self._points[0]
            xy = [v + 2 for v in last + point]
            opts = dict(width=int(self._width.get()), tags="draft")
            if self._tool in ("方框", "椭圆"):
                draw = self.region.create_rectangle if self._tool == "方框" else self.region.create_oval
                draw(*xy, outline=self._ink, **opts)
            else:
                arrow = "last" if self._tool == "箭头" else "none"
                self.region.create_line(*xy, fill=self._ink, arrow=arrow, **opts)
            return
        if self._start is None:
            return
        x, y = self._point(event)
        x0, y0 = self._start
        if self._move_from:
            left, top, right, bottom = self._move_from
            dx = min(max(-left, x - x0), self.frame.width - right)
            dy = min(max(-top, y - y0), self.frame.height - bottom)
            self._draw((left + dx, top + dy, right + dx, bottom + dy))
        else:
            self._draw(self.frame.selection(x0, y0, x, y))

    def _release(self, event):
        if self._drag_mark is not None:
            dx, dy = self._drag_selected(event)
            self._drag_mark = None
            if self._ghost is not None:
                self.region.delete("moving")
                self._ghost = None
                self._replace_selected(shift(self._marks[self._selected], dx, dy))
            return
        self._drag(event)
        if self._points:
            self._annotate()
            return
        if self._start is None:
            return
        self._start = None
        if self._marks:
            self._redraw_marks(self._marks)
        self._toolbar()

    def select_all(self, _event=None):
        if self._drag_mark is not None or self._points:
            return "break"
        self._start = None
        if self.box:
            dx, dy = self.box[:2]
            self._marks = [shift(m, dx, dy) for m in self._marks]
            self._undo_stack = [[shift(m, dx, dy) for m in group] for group in self._undo_stack]
        self.box = (0, 0, self.frame.width, self.frame.height)
        self._redraw_marks(self._marks, remember=False)
        self._toolbar()
        return "break"

    def reset(self):
        self._start = None
        self._undo_stack.clear()
        self._pick("移动")
        self._redraw_marks([], remember=False)
        self._draw(None)
        self._toolbar()

    def _draw(self, box):
        self.box = box
        if not box:
            self.region.place_forget()
            self.size.place_forget()
            return
        x, y, right, bottom = box
        w, h = right - x, bottom - y
        if self._preview and self._start is None:
            self.region.coords(self._image, 2, 2)
        else:
            self.region.coords(self._image, 2 - x, 2 - y)
        self.region.place(x=x - 2, y=y - 2, width=w + 4, height=h + 4)
        self.size.configure(text=f"{w} × {h}")
        self.size.place(x=min(x, self.frame.width - 125), y=y - 28 if y >= 28 else y + 4)

    def _toolbar(self):
        ax, ay, aw, ah = self._area
        if self.box:
            self.rule.pack(before=self.actions, fill="x", pady=5)
            self.edit.pack(before=self.rule, fill="x")
            self.hint.configure(text="")
            self._undo.enable(bool(self._undo_stack))
            self.reset_button.pack(side="left", after=self.hint)
            for button in (self.copy_button, self.save_button, self.translate_button, self.pin_button):
                button.pack(side="right", padx=(5, 0))
        else:
            self.hint.configure(text="拖动框选      Ctrl+A 全屏      Esc 取消")
            self.edit.pack_forget()
            self.rule.pack_forget()
            self.pin_button.pack_forget()
            self.translate_button.pack_forget()
            self.reset_button.pack_forget()
            self.save_button.pack_forget()
            self.copy_button.pack_forget()
        self.update_idletasks()
        w, h = self.tools.winfo_reqwidth(), self.tools.winfo_reqheight()
        x, y = ax + (aw - w) // 2, ay + 24
        if self.box:
            _, top, right, bottom = self.box
            x = max(ax, min(right - w, ax + aw - w))
            y = bottom + 10
            if y + h > ay + ah:
                y = top - h - 10 if top >= ay + h + 10 else ay + ah - h - 24
            y = max(ay, y)
        self.tools.place(x=x, y=y)

    def _ready(self):
        return (self.box and not self._saving and self._drag_mark is None
                and self._start is None and not self._points)

    def pin(self, _event=None):
        if not self._ready():
            return "break"
        self._saving = True
        try:
            from PIL import Image
            if self._composite:
                image = Image.frombytes("RGB", self._size(), self._composite.rgb)
            else:
                image = crop(self.frame, self.box)
            left, top = self.winfo_rootx(), self.winfo_rooty()
            ax, ay, aw, ah = self._area
            PinnedWindow(self.master, image, left+self.box[0], top+self.box[1],
                         self._copy, (left+ax, top+ay, aw, ah))
        except (OSError, MemoryError, tk.TclError):
            self.hint.configure(text="钉图失败")
            return "break"
        finally:
            self._saving = False
        self.cancel()
        return "break"

    def copy(self, _event=None):
        if self._ready():
            frame = self._composite or self.frame
            box = (0, 0, frame.width, frame.height) if self._composite else self.box
            if self._copy(frame, box):
                self.cancel()
            else:
                self.hint.configure(text="复制失败，请重试或另存")
        return "break"

    def save(self, _event=None):
        if not self._ready():
            return "break"
        self._saving = True
        try:
            path = filedialog.asksaveasfilename(
                parent=self, title="保存截图", defaultextension=".png",
                initialfile=time.strftime("截图-%Y%m%d-%H%M%S.png"),
                filetypes=[("PNG 图片", "*.png")])
            if not path:
                return "break"
            if self._preview:
                self._preview.write(path, format="png")
            else:
                self._photo.write(path, format="png", from_coords=self.box)
        except (OSError, tk.TclError):
            if self.winfo_exists():
                self.hint.configure(text="保存失败，请换个位置")
            return "break"
        finally:
            self._saving = False
        self.cancel()
        return "break"

    def cancel(self, _event=None):
        if not self._saving:
            self._restore()
            self.destroy()
        return "break"

    def destroy(self):
        self._marks.clear()
        self._undo_stack.clear()
        self._ghost = None
        self._composite = self._preview = None
        self.frame = self._photo = self._shade = None
        super().destroy()
