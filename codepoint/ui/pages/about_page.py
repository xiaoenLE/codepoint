"""集中展示快捷键、常用操作和运行诊断。"""

import tkinter as tk

from ... import APP_DISPLAY_NAME, __author__, __version__
from .. import theme
from .base import Page, PageHeader, Panel


class AboutPage(Page):
    def __init__(self, master, facade, **kw):
        super().__init__(master, **kw)
        self.facade = facade
        header = PageHeader(self.content, text="使用帮助")
        header.pack(fill="x", padx=self.pad, pady=(self.pad, 20))
        tk.Label(header.actions, text=f"{APP_DISPLAY_NAME}    v{__version__}    ·    {__author__}",
                 bg=self._bg, fg=theme.TEXT_MUTED, font=theme.F_BODY).pack()
        panel = Panel(self.content, "快捷键", self.pad)
        self._keys = []
        for label in ("查看剪贴板历史", "截图与标注", "划词翻译", "AI 补全",
                      "接受补全", "全局暂停 / 恢复", "退出程序（主窗口）"):
            row = tk.Frame(panel, bg=theme.BG)
            row.pack(fill="x", pady=4)
            tk.Label(row, text=label, bg=theme.BG, fg=theme.TEXT_BODY,
                     font=theme.F_BODY).pack(side="left")
            key = tk.Label(row, bg=theme.PRIMARY_SOFT, fg=theme.PRIMARY,
                           font=theme.F_BODY, padx=10, pady=3)
            key.pack(side="right")
            self._keys.append(key)

        self._guide("程序与输入", [
            "点「添加程序」选择正在运行的软件。在常规设置里可以切换列表的生效范围。",
            "点程序名可以移除程序。点标点表的输入或替换字符可以编辑规则。",
            "在「快捷输入」添加触发词和内容。整词命中后，按 Tab 接受补全。",
        ])
        self._guide("剪贴板历史", [
            "按历史快捷键，可按类型筛选或搜索。用方向键选择记录，按回车粘贴。",
            "最多保留 100 条，记录可能包含密码。关闭记录或退出程序会清空历史。",
        ])
        self._guide("截图与翻译", [
            "拖动框选后可标注。点击线宽切换粗细，拖动工具栏左下角的六个点可移动工具栏。",
            "用「移动」拖动标注，双击文字或译文重新编辑。按 Delete 删除选中的标注，Ctrl+Z 撤销。",
            "编辑文字时按 Enter 换行，Ctrl+Enter 确认。截图时按 Enter 复制，Ctrl+S 保存 PNG。",
            "点「钉图」或按 Ctrl+P 可同时置顶多张截图。拖动移动位置，滚轮缩放，双击恢复原始大小。",
            "右击钉图可以复制、保存或关闭。退出程序时钉图会全部关闭。",
        ])
        self._guide("翻译服务", [
            "点「识字翻译」在本机提取文字，校对后点翻译。译文可以复制或贴回截图。",
            "在其他软件中选中文字并按划词快捷键，选中文字会直接发送给所选引擎。",
            "选择「百度翻译 API」后，填写百度翻译开放平台通用文本翻译的 APP ID 和密钥。密钥由当前 Windows 账户加密保存，不随配置导出。",
            "微软翻译使用 Azure Translator 密钥，区域型资源还需填写区域。选「百度 + 微软」可同时向两家发送原文，对照译文并分别复制或贴图。",
            "在「截图与翻译」里切换引擎或录制快捷键。AI 翻译共用「AI 补全」里的模型服务。",
        ])
        self._guide("AI 补全", [
            "选择服务并填写模型和密钥，点击「测试连接」。使用远程模型会向服务发送代码上下文。",
            "预览自动关闭时间设为 0 可保持常驻。开启 FIM 后，模型可以结合光标前后的内容补全。",
        ])
        self._diagnosis = self._guide("运行诊断", [""])[0]
        self._sync()

    def _guide(self, title, lines):
        panel = Panel(self.content, title, self.pad)
        labels = []
        for line in lines:
            label = tk.Label(panel, text=line, font=theme.F_BODY, fg=theme.TEXT_BODY,
                             bg=theme.BG, anchor="w", justify="left", wraplength=640)
            label.pack(fill="x", pady=4)
            labels.append(label)

        def resize(event):
            for item in labels:
                item.configure(wraplength=max(200, event.width-12))
        panel.bind("<Configure>", resize)
        return labels

    def _sync(self):
        s = self.facade.get_settings()
        for label, value in zip(self._keys, (
                s.clipboard_history_hotkey if s.clipboard_history_enabled else "已关闭",
                s.screenshot_hotkey if s.screenshot_hotkey_enabled else "已关闭",
                s.translation_hotkey if s.translation_hotkey_enabled else "已关闭",
                s.ai_hotkey if s.ai_enabled else "已关闭", "Tab", s.toggle_hotkey, "Ctrl+Q")):
            label.configure(text=value or "未设置")
        self._diagnosis.configure(text=self.facade.stats_text() or "暂无运行数据")

    def refresh(self):
        self._sync()
        super().refresh()
