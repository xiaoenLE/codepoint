"""独立的置顶截图。仅保留裁剪后的原图，缩放不改变复制或保存的像素。"""

from __future__ import annotations

import time
import tkinter as tk
from tkinter import filedialog, messagebox

from PIL import Image, ImageTk

from ..core.screenshot import DesktopFrame
from . import theme


class PinnedWindow(tk.Toplevel):
    def __init__(self, root, image, x, y, copy, area):
        super().__init__(root, bg=theme.SIDEBAR_BG)
        self.withdraw()
        self.title("钉图 · 码点助手")
        self.overrideredirect(True)
        self.attributes("-topmost", True)
        self._source = image
        self._copy = copy
        self._scale = 1.0
        self._drag = None
        self.canvas = tk.Canvas(self, highlightthickness=1, bd=0, cursor="fleur",
                                highlightbackground=theme.SIDEBAR_BG, highlightcolor=theme.PRIMARY)
        self.canvas.pack(fill="both", expand=True)
        self._picture = self.canvas.create_image(1, 1, anchor="nw")
        self._badge = tk.Label(self, bg=theme.SIDEBAR_BG, fg=theme.BG,
                               font=theme.F_SMALL, padx=7, pady=3, cursor="fleur")
        self._close = tk.Label(self, text="\ue711", bg=theme.SIDEBAR_BG, fg=theme.BG,
                               font=("Segoe MDL2 Assets", 10), padx=6, pady=6, cursor="hand2")
        self._close.bind("<Button-1>", lambda _: self.destroy())
        self._close.bind("<Enter>", lambda _: self._close.configure(bg=theme.DANGER))
        self._close.bind("<Leave>", lambda _: self._close.configure(bg=theme.SIDEBAR_BG))
        self._menu = tk.Menu(self, tearoff=False, font=theme.F_BODY)
        self._menu.add_command(label="复制原图", accelerator="Ctrl+C", command=self.copy)
        self._menu.add_command(label="保存 PNG", accelerator="Ctrl+S", command=self.save)
        self._menu.add_command(label="实际大小", accelerator="双击", command=self.actual_size)
        self._menu.add_separator()
        self._menu.add_command(label="关闭此图", accelerator="Esc", command=self.destroy)
        self._menu.add_command(label="关闭全部钉图", command=self._close_all)
        for surface in (self.canvas, self._badge):
            surface.bind("<ButtonPress-1>", self._press)
            surface.bind("<B1-Motion>", self._move)
            surface.bind("<ButtonRelease-1>", lambda _: self._release())
            surface.bind("<Double-Button-1>", self.actual_size)
        self.bind("<Button-3>", self._popup)
        self.bind("<MouseWheel>", self._zoom)
        self.bind("<Control-c>", self.copy)
        self.bind("<Control-s>", self.save)
        self.bind("<Escape>", lambda _: self.destroy())
        self.bind("<Enter>", self._show_controls)
        self.bind("<Leave>", self._hide_controls)
        self.protocol("WM_DELETE_WINDOW", self.destroy)
        ax, ay, aw, ah = area
        factor = min(1.0, (aw-4)/image.width, (ah-4)/image.height)
        if not (ax <= x < ax+aw and ay <= y < ay+ah):
            # 从另一块屏幕框选时保持原位置。
            factor = 1.0
        try:
            self._display(factor, x, y, 0, 0)
            self.deiconify()
            self.lift()
        except Exception:
            self.destroy()
            raise

    def _display(self, scale, x, y, fx, fy):
        source = self._source
        w, h = max(1, round(source.width*scale)), max(1, round(source.height*scale))
        resized = source if (w, h) == source.size else source.resize((w, h), Image.Resampling.BILINEAR)
        self._photo = ImageTk.PhotoImage(resized, master=self)
        self.canvas.itemconfigure(self._picture, image=self._photo)
        self._scale = scale
        self._badge.configure(text=f"{scale:.0%}")
        self.geometry(f"{w+2}x{h+2}+{round(x-fx*w)}+{round(y-fy*h)}")

    def _show_controls(self, event=None):
        if self._drag is None:
            if self.winfo_width() > 112 and self.winfo_height() > 52:
                self._badge.place(x=6, y=6)
            if self.winfo_width() > 40 and self.winfo_height() > 36:
                self._close.place(relx=1, x=-6, y=6, anchor="ne")

    def _hide_controls(self, event=None):
        self._badge.place_forget()
        self._close.place_forget()

    def _press(self, event):
        self.lift()
        self.focus_force()
        self._drag = event.x_root-self.winfo_rootx(), event.y_root-self.winfo_rooty()
        self._hide_controls()

    def _move(self, event):
        if self._drag:
            self.geometry(f"+{event.x_root-self._drag[0]}+{event.y_root-self._drag[1]}")

    def _release(self):
        self._drag = None
        self._show_controls()

    def _zoom(self, event):
        if self._drag:
            return
        # 以鼠标所在像素为中心缩放，控制超大截图的显示缓存。
        maximum = max(1, min(5, (12_000_000/(self._source.width*self._source.height))**.5))
        scale = min(maximum, max(.05, self._scale*(1.15 if event.delta > 0 else 1/1.15)))
        if scale == self._scale:
            return
        self._display(scale, event.x_root, event.y_root,
                      (event.x_root-self.winfo_rootx())/self.winfo_width(),
                      (event.y_root-self.winfo_rooty())/self.winfo_height())
        self._hide_controls()
        self._show_controls()

    def actual_size(self, event=None):
        self._display(1.0, self.winfo_rootx(), self.winfo_rooty(), 0, 0)

    def _popup(self, event):
        self.lift()
        self.focus_force()
        try:
            self._menu.tk_popup(event.x_root, event.y_root)
        finally:
            self._menu.grab_release()

    def copy(self, event=None):
        image = self._source
        frame = DesktopFrame(0, 0, image.width, image.height, image.tobytes())
        if not self._copy(frame, (0, 0, image.width, image.height)):
            messagebox.showwarning("复制失败", "请检查是否已暂停，或另存为 PNG。", parent=self)
        return "break"

    def save(self, event=None):
        path = filedialog.asksaveasfilename(
            parent=self, title="保存钉图", defaultextension=".png",
            initialfile=time.strftime("钉图-%Y%m%d-%H%M%S.png"), filetypes=[("PNG 图片", "*.png")])
        if path:
            try:
                self._source.save(path, format="PNG")
            except OSError:
                messagebox.showerror("保存失败", "请更换保存位置再试。", parent=self)
        return "break"

    def _close_all(self):
        pins = [w for w in self.master.winfo_children() if isinstance(w, PinnedWindow)]
        if len(pins) == 1 or messagebox.askokcancel(
                "关闭全部钉图", f"关闭这 {len(pins)} 张钉图？未保存的图片将丢失。", parent=self):
            for pin in pins:
                pin.destroy()

    def destroy(self):
        self._source = self._photo = None
        super().destroy()
