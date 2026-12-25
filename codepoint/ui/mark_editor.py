"""截图内的多行文字编辑面板。"""

import tkinter as tk
from tkinter import ttk

from . import theme, widgets


class MarkEditor(tk.Toplevel):
    def __init__(self, parent, mark, colors, submit):
        super().__init__(parent, bg=theme.WORKSPACE)
        self.withdraw()
        self.title("文字标注 · 码点助手")
        self.transient(parent)
        self.attributes("-topmost", True)
        self.resizable(False, False)
        self._submit = submit
        self._size = mark.font_size or (22 if mark.tool == "译文" else 12+mark.width*3)
        self._color = mark.color
        title = "编辑译文" if mark.tool == "译文" else ("编辑文字" if mark.text else "添加文字")
        bar = tk.Frame(self, bg=theme.SIDEBAR_BG)
        bar.pack(fill="x")
        tk.Label(bar, text=title, bg=theme.SIDEBAR_BG, fg=theme.BG,
                 font=theme.F_H1).pack(side="left", padx=17, pady=12)
        self._palette = tk.Canvas(bar, bg=theme.SIDEBAR_BG, height=32, width=30*len(colors),
                                  highlightthickness=0, cursor="hand2")
        self._palette.pack(side="right", padx=12)
        self._colors = list(colors)
        self._palette.bind("<Button-1>", self._choose)
        controls = tk.Frame(self, bg=theme.WORKSPACE)
        controls.pack(fill="x", padx=18, pady=(13, 8))
        tk.Label(controls, text="字号", fg=theme.TEXT_BODY, font=theme.F_BODY,
                 bg=theme.WORKSPACE).pack(side="left", padx=(0, 12))
        ttk.Button(controls, text="−", style="Bare.TButton",
                   command=lambda: self._resize(-2)).pack(side="left")
        self._value = tk.Label(controls, bg=theme.BG, fg=theme.TEXT,
                               font=theme.F_BODY, width=6, pady=5)
        self._value.pack(side="left", padx=1)
        ttk.Button(controls, text="＋", style="Bare.TButton",
                   command=lambda: self._resize(2)).pack(side="left")
        self._count = tk.Label(controls, bg=theme.WORKSPACE, fg=theme.TEXT_MUTED, font=theme.F_SMALL)
        self._count.pack(side="right")
        holder = tk.Frame(self, bg=theme.BG, width=418, height=138)
        holder.pack(fill="x", padx=18)
        holder.pack_propagate(False)
        self.editor = tk.Text(holder, wrap="char", padx=12, pady=10, undo=True, relief="flat",
                              insertbackground=theme.PRIMARY, highlightthickness=1,
                              highlightbackground=theme.BORDER, highlightcolor=theme.PRIMARY)
        scroll = widgets.AutoScrollbar(holder, self.editor.yview)
        self.editor.configure(yscrollcommand=scroll.set)
        self.editor.pack(fill="both", expand=True)
        self.editor.insert("1.0", mark.text)
        self.editor.edit_reset()
        self.editor.bind("<<Modified>>", self._changed)
        row = tk.Frame(self, bg=theme.WORKSPACE)
        row.pack(fill="x", padx=18, pady=14)
        ttk.Button(row, text="确定   Ctrl+Enter", command=self._accept,
                   style="Tool.TButton").pack(side="right")
        ttk.Button(row, text="取消", command=self.destroy, style="Ghost.TButton").pack(
            side="right", padx=7)
        self._error = tk.Label(row, bg=theme.WORKSPACE, fg=theme.DANGER, font=theme.F_SMALL,
                               wraplength=205, justify="left")
        self._error.pack(side="left")
        self.bind("<Escape>", lambda _: self.destroy())
        self.editor.bind("<Control-Return>", self._accept)
        self._refresh()
        self.update_idletasks()
        ax, ay, aw, ah = parent._area
        x = parent.winfo_rootx()+ax+(aw-self.winfo_reqwidth())//2
        y = parent.winfo_rooty()+ay+(ah-self.winfo_reqheight())//2
        self.geometry(f"+{x}+{y}")
        self.deiconify()
        self.lift()
        self.grab_set()
        self.editor.focus_force()

    def _changed(self, event=None):
        self._count.configure(text=f'{len(self.editor.get("1.0", "end-1c"))} 字')
        self.editor.edit_modified(False)

    def _choose(self, event):
        self._color = self._colors[min(len(self._colors)-1, max(0, event.x//30))]
        self._refresh()

    def _resize(self, delta):
        self._size = max(10, min(96, self._size+delta))
        self._refresh()

    def _refresh(self):
        self._palette.delete("all")
        for i, color in enumerate(self._colors):
            x = i*30+15
            if self._color == color:
                self._palette.create_oval(x-11, 5, x+11, 27, outline=theme.BG, width=2)
            self._palette.create_oval(x-7, 9, x+7, 23, fill=color,
                                      outline=theme.SIDEBAR_MUTED if color == theme.TEXT else color)
        self._value.configure(text=f"{self._size} px")
        self.editor.configure(font=(theme.family(), -self._size), fg=self._color,
                              bg=theme.SIDEBAR_BG if self._color == theme.BG else theme.BG)
        self._changed()

    def _accept(self, event=None):
        value = self.editor.get("1.0", "end-1c")
        try:
            if not value.strip():
                raise ValueError("请输入文字。")
            if len(value) > 4000:
                raise ValueError("文字过长，请缩短至 4000 字以内。")
            self._submit(value, self._size, self._color)
        except ValueError as exc:
            self._error.configure(text=str(exc))
        else:
            self.destroy()
        return "break"
