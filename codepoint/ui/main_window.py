"""侧栏导航、按需创建的工作区与后台事件分发。"""

from __future__ import annotations

from functools import partial
from pathlib import Path
import tkinter as tk
from typing import Callable, Dict, Optional, Tuple

from .. import APP_DISPLAY_NAME
from . import theme, widgets
from ..core import window_geom as geom
from .bridge import UiBridge
from .history_window import HistoryWindow
from .translation_window import TranslationWindow
from .card import CardLook, CardWindow
from .pages.about_page import AboutPage
from .pages.base import Page
from .pages.general_page import GeneralPage
from .pages.home_page import HomePage
from .pages.quick_page import QuickActionPage
from .pages.rules_page import PunctuationPage
from .ports import AppFacade
from .styles import install_styles

# 导航项 = 页面（顺序即侧栏顺序）
PAGE_HOME = "home"
PAGE_RULES = "rules"
PAGE_QUICK = "quick"
PAGE_GENERAL = "general"
PAGE_TOOLS = "tools"
PAGE_AI = "ai"
PAGE_ABOUT = "about"

NAV_ITEMS = (
    (PAGE_HOME, "程序列表"),
    (PAGE_RULES, "标点符号"),
    (PAGE_QUICK, "快捷输入"),
    (PAGE_GENERAL, "常规设置"),
    (PAGE_TOOLS, "截图与翻译"),
    (PAGE_AI, "AI 补全"),
    (PAGE_ABOUT, "使用帮助"),
)

_PAGE_FACTORIES = {
    PAGE_HOME: HomePage,
    PAGE_RULES: partial(PunctuationPage, title="标点符号"),
    PAGE_QUICK: partial(QuickActionPage, title="快捷输入"),
    PAGE_GENERAL: GeneralPage,
    PAGE_TOOLS: partial(GeneralPage, section=PAGE_TOOLS),
    PAGE_AI: partial(GeneralPage, section=PAGE_AI),
    PAGE_ABOUT: AboutPage,
}

_PUMP_INTERVAL_MS = 30
_SYNC_INTERVAL_MS = 4000


class MainWindow:
    """主窗口。构造后调用 ``run()`` 进入消息循环。"""

    def __init__(
        self,
        facade: AppFacade,
        bridge: UiBridge,
        *,
        positioner: Optional[Callable[[], Tuple[int, int]]] = None,
        icon_path: Optional[str] = None,
        start_hidden: bool = False,
        area_fn: Optional[Callable[[], Tuple[int, int, int, int]]] = None,
    ) -> None:
        self._facade = facade
        self._bridge = bridge
        self._positioner = positioner
        self._start_hidden = start_hidden or facade.get_settings().start_hidden
        # 主窗口该放哪儿：由组装根注入一个"当前工作区矩形"，居中和夹取
        # 用 core.window_geom 的纯函数算（可单测）。
        # **绝不能拿呼吸灯那个 positioner 来定位主窗口** —— 它返回的是
        # 光标/插入符坐标，窗口会跟着鼠标跑到屏幕角落，甚至被算到可视区外
        # （用户报障原话："到右下角，有时不能拖出来"）。
        self._area_fn = area_fn
        self._card: Optional[CardWindow] = None
        self._history: Optional[HistoryWindow] = None
        self._screenshot: Optional[ScreenshotWindow] = None
        self._translation: Optional[TranslationWindow] = None
        self._screenshot_job = None
        self._pump_job: Optional[str] = None
        self._sync_job: Optional[str] = None
        self._nav: Dict[str, _NavButton] = {}
        self._pages: Dict[str, Page] = {}
        self._page = PAGE_HOME

        self.root = tk.Tk()
        if self._start_hidden:
            self.root.withdraw()
        self.root.title(APP_DISPLAY_NAME)
        theme.apply(self.root)                 # 选字体（必须在建控件之前）
        self.root.configure(bg=theme.BG)
        self.root.minsize(720, 520)
        self._geometry()
        self._set_icon(icon_path)

        install_styles(self.root)
        if not self._start_hidden:
            self.show_page(PAGE_HOME)

        self.root.protocol("WM_DELETE_WINDOW", self._on_close)
        self.root.bind("<Control-q>", lambda _e: self._facade.quit())

    # ------------------------------------------------------------ 窗口

    def _geometry(self) -> None:
        """把窗口放到**鼠标所在那块屏幕的正中间**，并夹进工作区。

        - 居中目标用 ``area_fn`` 问出来的显示器工作区，不用
          ``winfo_screenwidth``（那个只报主屏且不减任务栏）；
        - 位置和尺寸一律过一遍夹取：比工作区大就缩小，越界就拉回来。
          "窗口不见了 / 拖不出来"全是漏了这一步的结果。
        """
        w, h = 1040, 720
        area = self._area()
        if area is not None:
            x, y, w, h = geom.centered(area, w, h)
            self.root.geometry(f"{w}x{h}+{x}+{y}")
            return
        # 兜底：按 tkinter 知道的那块屏居中（单显示器下也够用）
        sw = self.root.winfo_screenwidth()
        sh = self.root.winfo_screenheight()
        w, h = min(w, sw), min(h, sh)
        x, y = max(0, (sw - w) // 2), max(0, (sh - h) // 3)
        self.root.geometry(f"{w}x{h}+{x}+{y}")

    def _area(self):
        """当前工作区矩形，问不到就 None。"""
        if self._area_fn is None:
            return None
        try:
            x, y, w, h = self._area_fn()
            return (int(x), int(y), int(w), int(h))
        except Exception:      # noqa: BLE001
            return None

    def ensure_visible(self) -> None:
        """窗口已经被挪到可视区外时，把它拉回工作区中间。

        ``show()`` 之前调一次即可 —— 用户自己拖到哪儿都尊重，
        只有当它**快看不见了**才出手（否则"拖不出来"只能靠结束进程解决）。
        """
        area = self._area()
        if area is None:
            return
        try:
            self.root.update_idletasks()
            x = int(self.root.winfo_x())
            y = int(self.root.winfo_y())
            w = max(geom.MIN_WIDTH, int(self.root.winfo_width()))
            h = max(geom.MIN_HEIGHT, int(self.root.winfo_height()))
        except Exception:      # noqa: BLE001
            return
        if geom.is_visible_enough(area, x, y, w, h):
            return
        nx, ny, nw, nh = geom.centered(area, w, h)
        self.root.geometry(f"{nw}x{nh}+{nx}+{ny}")

    def _set_icon(self, icon_path: Optional[str]) -> None:
        if not icon_path:
            return
        try:
            self.root.iconbitmap(icon_path)
        except Exception:      # noqa: BLE001
            pass

    # ------------------------------------------------------------ 构建

    def _build(self) -> None:
        bg = theme.SIDEBAR_BG
        rail = tk.Frame(self.root, bg=bg, width=196)
        rail.pack(side="left", fill="y")
        rail.pack_propagate(False)
        brand = tk.Frame(rail, bg=bg)
        brand.pack(fill="x", padx=20, pady=(24, 22))
        self._logo = tk.PhotoImage(file=str(Path(__file__).with_name("brand.png")))
        tk.Label(brand, image=self._logo, bg=bg, bd=0).pack(side="left", padx=(0, 11))
        tk.Label(brand, text=APP_DISPLAY_NAME, font=theme.F_BRAND, bg=bg,
                 fg=theme.BG).pack(anchor="w")
        tk.Label(brand, text="CodePoint", font=("Segoe UI", 9), bg=bg,
                 fg=theme.SIDEBAR_MUTED).pack(anchor="w")

        state = tk.Frame(rail, bg=bg)
        state.pack(side="bottom", fill="x", padx=22, pady=(16, 22))
        self.switch = widgets.ToggleSwitch(state, value=self._facade.is_global_enabled(),
                                            command=self._on_global_switch, bg=bg)
        self.switch.pack(side="right")
        self.switch_label = tk.Label(state, bg=bg, font=theme.F_BODY)
        self.switch_label.pack(side="left")
        tk.Frame(rail, bg=theme.SIDEBAR_LINE, height=1).pack(side="bottom", fill="x", padx=18)
        glyphs = {PAGE_HOME: "\ue71d", PAGE_RULES: "\ue8d2", PAGE_QUICK: "\ue945",
                  PAGE_GENERAL: "\ue713", PAGE_TOOLS: "\ue722", PAGE_AI: "\ue950",
                  PAGE_ABOUT: "\ue897"}
        for key, text in NAV_ITEMS:
            if key in (PAGE_HOME, PAGE_GENERAL):
                tk.Label(rail, text="工作区" if key == PAGE_HOME else "偏好设置",
                         font=theme.F_SMALL, fg=theme.SIDEBAR_MUTED, bg=bg).pack(
                             anchor="w", padx=25, pady=(16 if key == PAGE_GENERAL else 0, 6))
            btn = _NavButton(rail, text=text, glyph=glyphs[key],
                             command=lambda k=key: self.show_page(k))
            if key == PAGE_ABOUT:
                btn.pack(side="bottom", fill="x", padx=12, pady=(0, 8))
            else:
                btn.pack(fill="x", padx=12, pady=2)
            self._nav[key] = btn

        self.stage = tk.Frame(self.root, bg=theme.WORKSPACE)
        self.stage.pack(fill="both", expand=True)
        self._column = tk.Frame(self.stage, bg=theme.WORKSPACE)
        self._column.place(relx=.5, anchor="n", relheight=1)
        self.stage.bind("<Configure>", lambda e: self._column.place_configure(
            width=min(e.width, theme.CONTENT_MAX_WIDTH)))
        self._compact = False
        self.root.bind("<Configure>", lambda e: self._resize(rail, brand, state, e))

    def _resize(self, rail, brand, state, event):
        if event.widget is self.root:
            width = 164 if event.width < 880 else 196
            if int(rail["width"]) != width:
                rail.configure(width=width)
            compact = event.height < 590
            if self._compact != compact:
                self._compact = compact
                brand.pack_configure(pady=(8, 6) if compact else (24, 22))
                state.pack_configure(pady=7 if compact else (16, 22))
                for key, button in self._nav.items():
                    if key != PAGE_ABOUT:
                        button.pack_configure(pady=0 if compact else 2)

    def show_page(self, page: str) -> None:
        if not self._nav:
            self._build()
        if page not in _PAGE_FACTORIES:
            page = PAGE_HOME
        previous = self._pages.get(self._page)
        target = self._pages.get(page)
        if target is None:
            options = {"open_tools": lambda: self.show_page(PAGE_TOOLS)} if page == PAGE_HOME else {}
            target = self._pages[page] = _PAGE_FACTORIES[page](self._column, self._facade, **options)
        self._page = page
        for key, btn in self._nav.items():
            btn.set_active(key == page)

        if previous is not None and previous is not target:
            self.root.focus_set()
            previous.place_forget()
            if isinstance(previous, HomePage):
                previous.stop()
        target.place(relx=0, rely=0, relwidth=1, relheight=1)
        self.refresh_all()

    def refresh_all(self) -> None:
        page = self._pages.get(self._page)
        if page is not None and self.root.state() != "withdrawn":
            try:
                page.refresh()
            except Exception:      # noqa: BLE001
                pass
        self._sync_switch()

    # ------------------------------------------------------------ 开关

    def _on_global_switch(self, value: bool) -> None:
        self._facade.set_global_enabled(value)
        self._facade.get_settings().global_enabled = value
        self._facade.save()
        self._sync_switch()

    def _sync_switch(self) -> None:
        if not self._nav:
            return
        value = self._facade.is_global_enabled()
        self.switch.set_value(value)
        self.switch_label.configure(text="已开启" if value else "已暂停",
                                    fg=theme.SIDEBAR_ON if value else theme.SIDEBAR_MUTED)

    # ------------------------------------------------------------ 生命周期

    def run(self, first=None) -> None:
        self._pump(first)
        self._periodic_sync()
        self.root.mainloop()

    def show(self) -> None:
        """把窗口显示出来并顶到最前。

        用户可能通过三种方式把它叫回来：点托盘图标、再双击一次程序、
        点托盘菜单的"打开"。三种都走这里。
        """
        try:
            was_hidden = self.root.state() == "withdrawn"
            self.ensure_visible()          # 先确认它还看得见，再谈置顶
            self.root.deiconify()
            if was_hidden:
                self.show_page(self._page)
            if self.root.state() == "iconic":
                self.root.state("normal")
            self.root.lift()
            # Windows 会拦住"后台进程抢焦点"，短暂置顶一下最稳（200ms 后撤掉，
            # 不然后面正常切窗口时它会一直压着别人）
            self.root.attributes("-topmost", True)
            self.root.after(200, self._drop_topmost)
            self.root.focus_force()
        except Exception:      # noqa: BLE001
            pass

    def _drop_topmost(self) -> None:
        try:
            self.root.attributes("-topmost", False)
        except Exception:      # noqa: BLE001
            pass

    def hide(self) -> None:
        try:
            self.root.withdraw()
            home = self._pages.get(PAGE_HOME)
            if isinstance(home, HomePage):
                home.stop()
        except Exception:      # noqa: BLE001
            pass

    def destroy(self) -> None:
        for job in (self._pump_job, self._sync_job, self._screenshot_job):
            if job:
                try:
                    self.root.after_cancel(job)
                except Exception:      # noqa: BLE001
                    pass
        home = self._pages.get(PAGE_HOME)
        if isinstance(home, HomePage):
            home.stop()
        try:
            self.root.destroy()
        except Exception:      # noqa: BLE001
            pass

    def _pump(self, first=None) -> None:
        events = self._bridge.poll()
        if first is not None:
            events.insert(0, first)
        for event in events:
            try:
                self._handle_event(event)
            except Exception:      # noqa: BLE001
                pass
        try:
            self._pump_job = self.root.after(_PUMP_INTERVAL_MS, self._pump)
        except Exception:      # noqa: BLE001
            self._pump_job = None

    def _periodic_sync(self) -> None:
        """定期把界面开关和后台实际状态对齐（例如热键改了开关）。"""
        self._sync_switch()
        try:
            self._sync_job = self.root.after(_SYNC_INTERVAL_MS, self._periodic_sync)
        except Exception:      # noqa: BLE001
            self._sync_job = None

    def _handle_event(self, event) -> None:
        kind = event.kind
        if kind == UiBridge.CARD_SHOW:
            self._show_card(event.get("card"))
        elif kind == UiBridge.CARD_STREAM:
            if self._card is not None:
                self._card.update_stream(
                    event.get("body", ""),
                    label=event.get("label", ""),
                )
        elif kind == UiBridge.CARD_HIDE:
            self._hide_card()
        elif kind == UiBridge.TRANSLATE_SELECTION:
            if self.root.grab_current() is None and event.get("current")():
                if self._translation and self._translation.winfo_exists():
                    self._translation.destroy()
                self._translation = TranslationWindow(self.root, self._facade,
                                                      selection=event.get("text"), area=self._area())
        elif kind == UiBridge.SCREENSHOT:
            if self._screenshot and self._screenshot.winfo_exists():
                self._screenshot.cancel()
            elif not self._screenshot_job and self.root.grab_current() is None:
                # 让托盘菜单的消失动画结束后再抓屏。
                if event.get("from_tray"):
                    self._screenshot_job = self.root.after(200, self._start_screenshot, event)
                else:
                    self._start_screenshot(event)
        elif kind == UiBridge.SCREENSHOT_HIDE:
            if self._screenshot_job:
                self.root.after_cancel(self._screenshot_job)
                self._screenshot_job = None
            if self._screenshot and self._screenshot.winfo_exists():
                self._screenshot.destroy()
        elif kind == UiBridge.HISTORY_SHOW:
            if self._screenshot and self._screenshot.winfo_exists():
                return
            if self._history and self._history.winfo_exists():
                self._history.cancel()
            elif event.get("current")() and self.root.grab_current() is None:
                self._history = HistoryWindow(self.root, self._facade.history,
                                              event.get("finish"), self._area())
        elif kind == UiBridge.HISTORY_CHANGED:
            if self._history and self._history.winfo_exists():
                self._history.refresh(preserve=True)
        elif kind == UiBridge.HISTORY_HIDE:
            if self._history and self._history.winfo_exists():
                self._history.destroy()
        elif kind == UiBridge.SETTINGS_CHANGED:
            self.refresh_all()
        elif kind == UiBridge.SHOW_WINDOW:
            # 托盘图标、托盘菜单、或者第二次启动的实例发来的：
            # 把窗口显示出来，别让用户以为程序没了
            self.show()
        elif kind == UiBridge.HIDE_WINDOW:
            self.hide()
        elif kind == UiBridge.QUIT:
            self.destroy()

    def _start_screenshot(self, event) -> None:
        self._screenshot_job = None
        if not self._facade.is_global_enabled():
            return
        try:
            from .screenshot_window import ScreenshotWindow
            with event.get("capture")() as (frame, area):
                self._screenshot = ScreenshotWindow(self.root, frame, area,
                                                     self._facade.copy_screenshot,
                                                     event.get("restore"), self._facade)
        except (OSError, MemoryError, tk.TclError):
            self._facade.notify("截图失败", "无法获取桌面，请关闭受保护的窗口或稍后重试。")

    # ------------------------------------------------------------ 补全预览窗

    def _show_card(self, card) -> None:
        if card is None:
            return
        settings = self._facade.get_settings()
        # ⚠ 这里**不能**再看「Tab 补全提示（呼吸灯）」开关 —— 它只管快捷输入的
        # 提示（已在 IndicatorNotifier.show 里挡掉）。以前这里也挡一道，结果
        # 关掉呼吸灯时 AI 预览窗一起消失，而结果还挂在那等 Tab —— 用户看到
        # "关了就什么都不显示"，按个键这份结果还作废（用户报障）。
        # 要不要弹预览由「显示预览窗」（ai_card_enabled）在 app 里决定。
        if self._card is None:
            self._card = CardWindow(self.root, positioner=self._positioner,
                                    on_expire=self._on_card_expired)
        # 外观每次显示都重读一遍：用户在设置页改完颜色/透明度，
        # 下一次触发就该看到新样子，不用重启。
        self._card.set_look(CardLook.from_settings(settings))
        self._card.show_with(card)

    def _hide_card(self) -> None:
        if self._card is not None:
            self._card.hide()

    def _on_card_expired(self) -> None:
        """倒计时到点了：把挂起的结果作废，别让它还能被 Tab 插进去。"""
        try:
            self._facade.cancel_pending()
        except Exception:      # noqa: BLE001
            pass

    # ------------------------------------------------------------ 关闭

    def _on_close(self) -> None:
        if self._facade.get_settings().minimize_to_tray:
            self._facade.hide_to_tray()
            # 一定要说一声"我还活着，在托盘里" —— 否则用户看到窗口消失、
            # 又找不到托盘图标（Win11 默认把新图标折叠起来），
            # 只能再双击一次程序，然后被告知"已经在运行了"，彻底懵
            self._facade.notify("码点助手仍在运行",
                                "窗口已收到托盘区。再双击一次本程序，"
                                "或点托盘图标即可重新打开。")
        else:
            self._facade.quit()


# ------------------------------------------------------------------ 部件


class _NavButton(tk.Canvas):
    """侧栏入口。"""

    def __init__(self, master, *, text, glyph, command):
        super().__init__(master, height=42, width=1, highlightthickness=0, bd=0,
                         bg=theme.SIDEBAR_BG, cursor="hand2", takefocus=True)
        self._active = self._hover = False
        self._text, self._glyph = text, glyph
        self.bind("<Configure>", self._draw)
        for sequence in ("<Button-1>", "<Return>", "<space>"):
            self.bind(sequence, lambda e: command())
        self.bind("<Enter>", lambda e: self._highlight(True))
        self.bind("<Leave>", lambda e: self._highlight(False))
        self.bind("<FocusIn>", self._draw)
        self.bind("<FocusOut>", self._draw)

    def _highlight(self, on):
        self._hover = on
        self._draw()

    def set_active(self, active):
        if self._active != active:
            self._active = active
            self._draw()

    def _draw(self, event=None):
        self.delete("all")
        focus = self.focus_get() is self
        if self._active or self._hover or focus:
            color = theme.PRIMARY if self._active else theme.SIDEBAR_HOVER
            widgets.rounded_rect(self, 1, 1, self.winfo_width()-1, 41, 9,
                                 fill=color, outline=theme.SIDEBAR_TEXT if focus else color)
        fg = theme.BG if self._active or self._hover else theme.SIDEBAR_TEXT
        self.create_text(24, 21, text=self._glyph, font=("Segoe MDL2 Assets", 13), fill=fg)
        self.create_text(46, 21, text=self._text, font=theme.F_NAV, anchor="w", fill=fg)


__all__ = ["MainWindow", "NAV_ITEMS", "PAGE_HOME", "PAGE_RULES", "PAGE_QUICK",
           "PAGE_GENERAL", "PAGE_TOOLS", "PAGE_AI", "PAGE_ABOUT"]
