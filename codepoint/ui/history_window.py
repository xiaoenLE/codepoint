"""全局热键打开的剪贴板选择窗。"""

from __future__ import annotations

import time
import tkinter as tk
from tkinter import ttk

from . import theme, widgets


class HistoryWindow(tk.Toplevel):
    def __init__(self, root, history, finish, area=None):
        super().__init__(root, bg=theme.BG)
        self.withdraw()
        self.title("剪贴板历史 · 码点助手")
        self.attributes("-toolwindow", True)
        self.attributes("-topmost", True)
        self.resizable(False, False)
        self._history = history
        self._finish = finish
        self._items = []
        self._photo = None
        self.protocol("WM_DELETE_WINDOW", self.cancel)

        left, top_y, w, h = area or (0, 0, self.winfo_screenwidth(), self.winfo_screenheight())
        width, height = min(742, w-16), min(475, h - 48)
        self._kind = "全部"
        self._shown = None
        top = tk.Frame(self, bg=theme.BG)
        top.pack(fill="x", padx=18, pady=(15, 12))
        tk.Label(top, text="\ue77f", font=("Segoe MDL2 Assets", 16), bg=theme.BG,
                 fg=theme.PRIMARY).pack(side="left", padx=(0, 7))
        tk.Label(top, text="剪贴板历史", font=theme.F_BRAND, bg=theme.BG,
                 fg=theme.TEXT).pack(side="left")
        self._count = tk.Label(top, font=theme.F_SMALL, bg=theme.BG, fg=theme.TEXT_MUTED)
        self._count.pack(side="left", padx=(6, 0))
        field = tk.Frame(top, bg=theme.SUNKEN)
        field.pack(side="right", fill="x", expand=True, padx=(24, 0))
        tk.Label(field, text="\ue721", bg=theme.SUNKEN, fg=theme.TEXT_MUTED,
                 font=("Segoe MDL2 Assets", 11)).pack(side="left", padx=(10, 6))
        self._query = tk.StringVar(self)
        self.search = tk.Entry(field, textvariable=self._query, font=theme.F_BODY,
                               bg=theme.SUNKEN, fg=theme.TEXT, relief="flat", width=8,
                               highlightthickness=0, insertbackground=theme.PRIMARY)
        self._clear = tk.Label(field, text="\ue711", font=("Segoe MDL2 Assets", 9),
                               bg=theme.SUNKEN, fg=theme.TEXT_MUTED, cursor="hand2")
        self._clear.bind("<Button-1>", lambda _: self._query.set(""))
        self.search.pack(fill="x", ipady=8)
        self._placeholder = tk.Label(self.search, text="搜索复制内容", fg=theme.TEXT_MUTED,
                                     bg=theme.SUNKEN, font=theme.F_BODY, cursor="xterm")
        self._placeholder.bind("<Button-1>", lambda _: self.search.focus_set())
        self._trace = self._query.trace_add("write", lambda *_: self.refresh())

        bottom = tk.Frame(self, bg=theme.BG)
        bottom.pack(side="bottom", fill="x", padx=18, pady=14)
        self._paste = ttk.Button(bottom, text="粘贴   Enter", style="Tool.TButton", command=self.paste)
        self._paste.pack(side="right")
        self._remove = ttk.Button(bottom, text="删除", style="Ghost.TButton", command=self.remove)
        self._remove.pack(side="right", padx=8)
        tk.Label(bottom, text="↑ ↓  选择      Esc  关闭", font=theme.F_SMALL,
                 bg=theme.BG, fg=theme.TEXT_MUTED).pack(side="left")
        tk.Frame(self, bg=theme.BORDER, height=1).pack(side="bottom", fill="x")

        filters = tk.Frame(self, bg=theme.BG)
        filters.pack(fill="x", padx=18, pady=(0, 10))
        self._filters = {}
        for kind in ("全部", "文本", "图片", "文件"):
            label = tk.Label(filters, text=kind, font=theme.F_BODY, cursor="hand2",
                             padx=13, pady=4)
            label.pack(side="left", padx=(0, 5))
            label.bind("<Button-1>", lambda e, k=kind: self._filter(k))
            self._filters[kind] = label

        body = tk.Frame(self, bg=theme.BG)
        body.pack(fill="both", expand=True, padx=16, pady=(0, 12))
        compact = width < 595
        box = tk.Frame(body, bg=theme.WORKSPACE, width=int(width*.38), height=110)
        box.pack(side="bottom" if compact else "right", fill="x" if compact else "y",
                 padx=(0 if compact else 12, 0))
        box.pack_propagate(False)
        self._meta = tk.Label(box, font=theme.F_SMALL, bg=theme.WORKSPACE, fg=theme.TEXT_MUTED)
        self._meta.pack(anchor="w", padx=12, pady=(10, 4))
        self._preview = tk.Text(box, font=theme.F_BODY, bg=theme.WORKSPACE, fg=theme.TEXT_BODY,
                                relief="flat", wrap="char", spacing1=2, spacing3=2,
                                padx=12, pady=4, highlightthickness=0, cursor="arrow")
        self._preview.pack(fill="both", expand=True)
        self._preview.tag_configure("center", justify="center")
        self._preview.bind("<Down>", lambda _: self._move(1))
        self._preview.bind("<Up>", lambda _: self._move(-1))

        panel = tk.Frame(body, bg=theme.BG)
        panel.pack(fill="both", expand=True)
        self.tree = ttk.Treeview(panel, style="Data.Treeview", show="", selectmode="browse",
                                 columns=("kind", "content", "time"), takefocus=True)
        self.tree.column("kind", width=62, stretch=False, anchor="center")
        self.tree.column("content", width=100, minwidth=60)
        self.tree.column("time", width=60, stretch=False, anchor="center")
        scroll = widgets.AutoScrollbar(panel, self.tree.yview)
        self.tree.configure(yscrollcommand=scroll.set)
        self.tree.pack(fill="both", expand=True)
        self._empty = tk.Label(panel, bg=theme.BG, fg=theme.TEXT_MUTED, font=theme.F_BODY)
        self.tree.tag_configure("图片", foreground=theme.SUCCESS_HOVER)
        self.tree.tag_configure("文件", foreground=theme.VIOLET)
        self.tree.bind("<<TreeviewSelect>>", self._show_preview)
        self.tree.bind("<Double-1>", self._double_click)
        self.tree.bind("<Delete>", self.remove)
        self.search.bind("<Down>", lambda _: self._move(1))
        self.search.bind("<Up>", lambda _: self._move(-1))
        self.bind("<Return>", self.paste)
        self.bind("<Escape>", self.cancel)
        self.bind("<FocusOut>", self._check_focus)
        x, y = left + (w - width) // 2, top_y + (h - height) // 2
        self.geometry(f"{width}x{height}+{x}+{y}")
        self.deiconify()
        self.lift()
        self.update_idletasks()
        self._filter("全部")
        self.search.focus_force()

    def _filter(self, kind):
        self._kind = kind
        for name, label in self._filters.items():
            label.configure(fg=theme.PRIMARY if kind == name else theme.TEXT_BODY,
                            bg=theme.PRIMARY_SOFT if kind == name else theme.BG)
        self.refresh()
        self.search.focus_set()

    def _check_focus(self, _event):
        self.after_idle(self._dismiss_if_outside)

    def _dismiss_if_outside(self):
        widget = self.focus_displayof()
        if widget is None or widget.winfo_toplevel() != self:
            self.destroy()

    def refresh(self, index=0, *, preserve=False):
        selected = self.tree.selection()
        previous = self._items[int(selected[0])] if preserve and selected else None
        term = self._query.get().casefold().strip()
        if self._query.get():
            self._placeholder.place_forget()
            self._clear.pack(side="right", before=self.search, padx=8)
        else:
            self._clear.pack_forget()
            self._placeholder.place(x=4, rely=.5, anchor="w")
        self._items = [
            item for item in self._history.snapshot()
            if (self._kind == "全部" or item.kind == self._kind
                or self._kind == "文本" and item.kind == "富文本")
            and (not term or term in item.preview.casefold() or term in item.kind)]
        self.tree.delete(*self.tree.get_children())
        self._count.configure(text=f"{len(self._items)} 条")
        available = self.tree.column("content", "width") - 15
        for i, item in enumerate(self._items):
            if item is previous:
                index = i
            summary = " ".join(item.preview[:250].split()) or "（空白字符）"
            stamp = time.strftime("%H:%M", time.localtime(item.created))
            summary = widgets.ellipsize(self.tree, summary, available, 10)
            self.tree.insert("", "end", iid=str(i), values=(item.kind, summary, stamp),
                             tags=(item.kind,))
        state = "normal" if self._items else "disabled"
        self._paste.configure(state=state)
        self._remove.configure(state=state)
        if self._items:
            self._empty.place_forget()
            self._select(min(index, len(self._items) - 1))
        else:
            self._empty.configure(text="没有匹配的记录" if term or self._kind != "全部" else "暂无历史记录")
            self._empty.place(relx=.5, rely=.45, anchor="center")
        self._show_preview()

    def _select(self, index):
        key = str(index)
        self.tree.selection_set(key)
        self.tree.focus(key)
        self.tree.see(key)

    def _move(self, delta):
        if self._items:
            index = int(self.tree.focus() or 0)
            self._select(max(0, min(index + delta, len(self._items) - 1)))
        return "break"

    def _show_preview(self, _event=None):
        selected = self.tree.selection()
        item = self._items[int(selected[0])] if selected else None
        if item is self._shown and item is not None:
            return
        self._shown = item
        self._photo = None
        view = self._preview
        view.configure(state="normal")
        view.delete("1.0", "end")
        self._meta.configure(text="内容预览")
        if item:
            stamp = time.strftime("%m/%d   %H:%M:%S", time.localtime(item.created))
            self._meta.configure(text=f"{item.kind}    ·    {stamp}")
            if item.thumbnail:
                self._photo = tk.PhotoImage(master=self, data=item.thumbnail, format="PPM")
                if self._photo.width() > view.master.winfo_reqwidth()-24:
                    self._photo = self._photo.subsample(2)
                view.image_create("end", image=self._photo)
                view.insert("end", "\n" + item.preview)
                view.tag_add("center", "1.0", "end")
            else:
                view.insert("end", item.preview.replace("\r\n", "\n"))
        view.configure(state="disabled")

    def _double_click(self, event):
        if self.tree.identify_row(event.y):
            self.paste()
        return "break"

    def remove(self, _event=None):
        if self.tree.selection():
            index = int(self.tree.selection()[0])
            self._history.remove(self._items[index])
            self.refresh(index)
        return "break"

    def paste(self, _event=None):
        if self.tree.selection():
            self._finish(self._items[int(self.tree.selection()[0])])
            self.destroy()
        return "break"

    def cancel(self, _event=None):
        self._finish(None)
        self.destroy()
        return "break"

    def destroy(self):
        self._query.trace_remove("write", self._trace)
        self._items.clear()
        self._shown = self._photo = None
        super().destroy()
