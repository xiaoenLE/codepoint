"""截图识字、划词翻译与双引擎对照。仅主线程更新界面。"""

from __future__ import annotations

import queue
import threading
import time
import tkinter as tk
from tkinter import ttk

from ..services import translation as tr
from . import theme, widgets


_AUTO = "自动识别"


class TranslationWindow(tk.Toplevel):
    def __init__(self, parent, facade, image=None, apply_text=None, *, selection="", area=None):
        super().__init__(parent, bg=theme.WORKSPACE)
        self.withdraw()
        self.title("划词翻译 · 码点助手" if selection else "截图识字与翻译")
        self.overrideredirect(True)
        self.attributes("-topmost", True)
        self._apply_text = apply_text
        self._settings = facade.get_settings()
        self._results = queue.Queue()
        self._job = None
        self._pending = set()
        self._detected = ""
        self._active = 0
        self.bind("<Escape>", lambda _: self.destroy())
        self._notice = tk.StringVar(self)
        self._status = tk.StringVar(self)
        self._engine = tk.StringVar(self, tr.ENGINES[self._settings.translation_engine])
        self._language = tk.StringVar(self, _AUTO)
        self._target = tk.StringVar(self, "简体中文")
        heading = tk.Frame(self, bg=theme.WORKSPACE)
        heading.pack(fill="x")
        title = tk.Label(heading, text="划词翻译" if selection else "截图翻译",
                         font=theme.F_H1, bg=theme.WORKSPACE, fg=theme.TEXT)
        title.pack(side="left", padx=16, pady=(10, 0))
        ttk.Button(heading, text="×", style="Bare.TButton", width=3,
                   command=self.destroy).pack(side="right", padx=12, pady=(8, 0))
        status = tk.Label(heading, textvariable=self._status, bg=theme.WORKSPACE,
                          fg=theme.TEXT_MUTED, justify="right", font=theme.F_SMALL,
                          wraplength=350)
        status.pack(side="right", padx=6, pady=(10, 0))
        for part in (heading, title, status):
            part.bind("<ButtonPress-1>", self._begin_drag)
            part.bind("<B1-Motion>", self._drag)

        footer = tk.Frame(self, bg=theme.WORKSPACE)
        footer.pack(side="bottom", fill="x", padx=16, pady=(0, 10))
        ttk.Sizegrip(footer).pack(side="right", anchor="se")
        if apply_text:
            ttk.Button(footer, text="返回标注", style="Ghost.TButton",
                       command=self.destroy).pack(side="right")
        tk.Label(footer, textvariable=self._notice, font=theme.F_SMALL, wraplength=435,
                 fg=theme.TEXT_MUTED, bg=theme.WORKSPACE, justify="left").pack(side="left")

        self._body = tk.Frame(self, bg=theme.WORKSPACE)
        self._body.pack(fill="both", expand=True, padx=16, pady=12)
        self._body.columnconfigure(0, weight=1)
        self._body.rowconfigure(0, weight=1, uniform="text")
        self._body.rowconfigure(2, weight=1, uniform="text")
        self.source, _, _, self._source_info = self._editor(0, "原文")
        self.source.bind("<Control-Return>", self._submit)
        row = tk.Frame(self._body, bg=theme.WORKSPACE)
        row.grid(row=1, column=0, sticky="ew", pady=10)
        service = ttk.Combobox(row, textvariable=self._engine, state="readonly", width=17,
                               values=tuple(tr.ENGINES.values()))
        service.pack(side="left")
        service.bind("<<ComboboxSelected>>", self._endpoint)
        self._translate = ttk.Button(row, text="翻译", style="Tool.TButton", command=self.translate)
        self._translate.pack(side="right")
        self._from = ttk.Combobox(row, textvariable=self._language, state="readonly",
                                  width=9, values=(_AUTO, *tr.LANGUAGES))
        self._from.pack(side="left", padx=(12, 2))
        self._swap = ttk.Button(row, text="⇄", style="Bare.TButton", command=self._reverse)
        self._swap.pack(side="left", padx=2)
        target = ttk.Combobox(row, textvariable=self._target, width=9,
                              values=tuple(tr.LANGUAGES), state="readonly")
        target.pack(side="left", padx=2)
        self._selectors = (service, target, self._from)
        self._cards = [self._editor(2+i, "", i) for i in range(2)]
        self.output = self._cards[0][0]
        self._endpoint()
        if selection:
            x, y, w, h = area or (0, 0, parent.winfo_screenwidth(), parent.winfo_screenheight())
        else:
            x, y, w, h = parent._area
            x += parent.winfo_rootx()
            y += parent.winfo_rooty()
        width = min(604, w-16)
        height = min(500 if self._engine.get() == tr.COMPARE else 416, h-16)
        self.minsize(min(540, width), min(416, height))
        self.geometry(f"{width}x{height}+{x+(w-width)//2}+{y+(h-height)//2}")
        self.deiconify()
        self.lift()
        self.focus_force()
        if selection:
            self.source.insert("1.0", selection)
            self._target.set(tr.target_for(selection))
            self.translate()
        else:
            self.grab_set()
            self._start("ocr", lambda: facade.recognize_screenshot(image))

    def _begin_drag(self, event):
        self._offset = (event.x_root - self.winfo_x(), event.y_root - self.winfo_y())

    def _drag(self, event):
        dx, dy = self._offset
        self.geometry(f"+{event.x_root - dx}+{event.y_root - dy}")

    def _endpoint(self, _event=None):
        engine = self._engine.get()
        host = tr.destination(self._settings, engine)
        prompt = "点击翻译会将原文发至" if self._apply_text else "划词翻译发送至"
        self._notice.set(f"{prompt}{host}。")
        engines = tr.providers(engine)
        self._active = 0
        self._body.rowconfigure(3, weight=int(len(engines) == 2),
                                uniform="text" if len(engines) == 2 else "")
        for index, (editor, panel, title, info) in enumerate(self._cards):
            if index >= len(engines):
                panel.grid_remove()
                continue
            panel.grid()
            name = engines[index]
            title.configure(text=name, fg=theme.SUCCESS_HOVER if name == tr.MICROSOFT else theme.PRIMARY)
            info.configure(text="")
            editor.configure(state="normal", fg=theme.TEXT_BODY)
            editor.delete("1.0", "end")
            editor.edit_reset()
        self._set_controls()

    def _set_controls(self):
        busy = bool(self._pending)
        for widget in (self._translate, self._swap, self.source):
            widget.configure(state="disabled" if busy else "normal")
        for widget in self._selectors:
            widget.configure(state="disabled" if busy else "readonly")
        if self._engine.get() not in (tr.MICROSOFT, tr.BAIDU, tr.COMPARE):
            self._language.set(_AUTO)
            self._from.configure(state="disabled")

    def _editor(self, row, label, index=None):
        panel = tk.Frame(self._body, bg=theme.BG, highlightthickness=1,
                         highlightbackground=theme.BORDER)
        panel.grid(row=row, column=0, sticky="nsew", pady=(10 if row == 3 else 0, 0))
        bar = tk.Frame(panel, bg=theme.BG)
        bar.pack(fill="x", padx=11, pady=(5, 0))
        title = tk.Label(bar, text=label, bg=theme.BG, fg=theme.TEXT, font=theme.F_CARD_NAME)
        title.pack(side="left")
        info = tk.Label(bar, text="", font=theme.F_SMALL, fg=theme.TEXT_MUTED, bg=theme.BG)
        info.pack(side="left", padx=9)
        editor = tk.Text(panel, width=1, height=1, wrap="word", undo=True, bd=0,
                         relief="flat", bg=theme.BG, fg=theme.TEXT_BODY, highlightthickness=0,
                         padx=13, pady=7, font=(theme.family(), 11))
        scroll = widgets.AutoScrollbar(panel, editor.yview)
        editor.configure(yscrollcommand=scroll.set)
        editor.pack(fill="both", expand=True)
        if index is not None:
            editor.bind("<FocusIn>", lambda _: self._activate(index))
            if self._apply_text:
                ttk.Button(bar, text="贴到图上", style="Ghost.TButton",
                           command=lambda: self.apply(index)).pack(side="right", padx=(5, 0))
        ttk.Button(bar, text="复制", style="Bare.TButton",
                   command=lambda: self._copy(editor)).pack(side="right")
        return editor, panel, title, info

    def _activate(self, index):
        self._active = index

    def _copy(self, editor):
        text = editor.get("1.0", "end-1c")
        if text and (editor is self.source or editor.cget("state") == "normal"):
            self.clipboard_clear()
            self.clipboard_append(text)
            self._status.set("已复制文字")

    def _reverse(self):
        editor = self._cards[self._active][0]
        value = editor.get("1.0", "end-1c").strip() if editor.cget("state") == "normal" else ""
        language = self._language.get()
        if language == _AUTO:
            language = self._detected or ("英语" if self._target.get() == "简体中文" else "简体中文")
        if self._engine.get() in (tr.MICROSOFT, tr.BAIDU, tr.COMPARE):
            self._language.set(self._target.get())
        self._target.set(language)
        if value:
            self.source.delete("1.0", "end")
            self.source.insert("1.0", value)
            self._endpoint()
            self._status.set("已交换，请点击翻译。")

    def _start(self, kind, fn):
        self._pending.add(kind)
        self._set_controls()
        self._status.set("正在本机识字…" if kind == "ocr" else "正在翻译…")
        results = self._results

        def work():
            start = time.monotonic()
            try:
                value, error = fn(), ""
            except tr.TranslationError as exc:
                value, error = "", str(exc)
            except Exception:
                value = ""
                error = ("识字失败，请检查 Windows OCR 语言包。" if kind == "ocr"
                         else "翻译失败，请检查服务配置。")
            results.put((kind, value, error, time.monotonic()-start))

        threading.Thread(target=work, name=f"codepoint-translator-{kind}", daemon=True).start()
        if self._job is None:
            self._job = self.after(40, self._poll)

    def _poll(self):
        self._job = None
        while self._pending:
            try:
                kind, value, error, elapsed = self._results.get_nowait()
            except queue.Empty:
                self._job = self.after(40, self._poll)
                return
            self._pending.remove(kind)
            if kind == "ocr":
                self.source.configure(state="normal")
                self.source.insert("1.0", value)
                self._target.set(tr.target_for(value))
                self._status.set(error or ("请核对原文，再点击翻译。" if value else "未识别到文字，可手动输入。"))
            else:
                editor, _, _, info = self._cards[kind]
                editor.configure(state="normal")
                if error:
                    info.configure(text="请求失败", fg=theme.DANGER)
                    editor.configure(fg=theme.DANGER)
                    editor.insert("1.0", error)
                    editor.configure(state="disabled")
                else:
                    text, detected = value
                    if detected and not self._detected:
                        self._detected = next((name for name, code in tr.LANGUAGES.items()
                                               if code == detected), "")
                        if self._detected:
                            self._source_info.configure(text=f"识别为 {self._detected}")
                    info.configure(text=f"{elapsed:.2f} 秒", fg=theme.TEXT_MUTED)
                    editor.insert("1.0", text)
                    editor.edit_reset()
                if not self._pending:
                    self._status.set("")
        self._set_controls()

    def _submit(self, event):
        self.translate()
        return "break"

    def translate(self):
        if self._pending:
            return
        text = self.source.get("1.0", "end-1c").strip()
        if not text:
            self._status.set("请先输入原文")
            return
        self._source_info.configure(text="")
        self._detected = ""
        target, source = self._target.get(), self._language.get()
        engines, settings = tr.providers(self._engine.get()), self._settings
        for index, engine in enumerate(engines):
            editor, _, _, info = self._cards[index]
            editor.configure(state="normal", fg=theme.TEXT_BODY)
            editor.delete("1.0", "end")
            editor.configure(state="disabled")
            info.configure(text="翻译中…", fg=theme.TEXT_MUTED)

            def request(provider=engine):
                languages = []
                result = tr.translate(text, target, provider, settings,
                                      source=source, detected=languages.append)
                return result, languages[0] if languages else None
            self._start(index, request)

    def apply(self, index=0):
        editor = self._cards[index][0]
        value = editor.get("1.0", "end-1c").strip()
        if not value or editor.cget("state") == "disabled" or "ocr" in self._pending:
            self._status.set("请先翻译或填写译文。")
            return
        try:
            self._apply_text(value)
        except ValueError as exc:
            self._status.set(str(exc))
            return
        self.destroy()

    def destroy(self):
        if self._job:
            self.after_cancel(self._job)
            self._job = None
        super().destroy()
