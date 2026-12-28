use crate::{
    config::Settings,
    forms::{self, FormKind, Program},
    translate,
    win::*,
};
use serde_json::{json, Value};
use std::{
    cell::RefCell,
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::{Dwm::DwmSetWindowAttribute, Gdi::*},
        UI::{
            Controls::Dialogs::*,
            Controls::*,
            Input::KeyboardAndMouse::{GetFocus, SetFocus},
            Shell::{DefSubclassProc, SetWindowSubclass, ShellExecuteW},
            WindowsAndMessaging::*,
        },
    },
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Home,
    General,
    Translate,
    Rules,
    Snippets,
    Targets,
    Ai,
    Completion,
    Help,
}
const PAGES: [(Page, &str, &str); 8] = [
    (Page::Home, "程序列表", "\u{e8fd}"),
    (Page::General, "常规设置", "\u{e713}"),
    (Page::Translate, "截图与翻译", "\u{e722}"),
    (Page::Rules, "标点符号", "\u{e8d2}"),
    (Page::Snippets, "快捷输入", "\u{e945}"),
    (Page::Targets, "适用程序", "\u{e71d}"),
    (Page::Ai, "AI 补全", "\u{e950}"),
    (Page::Help, "使用帮助", "\u{e897}"),
];
const AI_SERVICES: [(&str, &str, &str); 7] = [
    ("本地演练", "", ""),
    (
        "MiMo（小米）",
        "https://api.xiaomimimo.com/v1",
        "mimo-v2.6-flash",
    ),
    (
        "llama.cpp（本机）",
        "http://127.0.0.1:8080/v1",
        "qwen2.5-coder-1.5b",
    ),
    (
        "Ollama（本机）",
        "http://127.0.0.1:11434/v1",
        "qwen2.5-coder:1.5b",
    ),
    (
        "CodeGeeX（智谱）",
        "https://open.bigmodel.cn/api/paas/v4",
        "codegeex-4",
    ),
    ("DeepSeek", "https://api.deepseek.com/v1", "deepseek-chat"),
    ("自定义 OpenAI 兼容", "", ""),
];
const NAV: i32 = 213;
#[derive(Clone, Copy)]
enum Kind {
    Text,
    Password,
    Hotkey,
    Color,
    Slider,
    Preset,
    Check,
    Number,
    Enum(&'static [&'static str], &'static [&'static str]),
}
#[derive(Clone, Copy)]
struct Field(&'static str, &'static str, Kind);
const GENERAL: &[Field] = &[
    Field("toggle_hotkey", "暂停与恢复", Kind::Hotkey),
    Field("clipboard_history_hotkey", "剪贴板历史", Kind::Hotkey),
    Field("screenshot_hotkey", "截图快捷键", Kind::Hotkey),
    Field("translation_hotkey", "划词翻译", Kind::Hotkey),
    Field("pin_hotkey", "剪贴板贴图", Kind::Hotkey),
    Field("pins_toggle_hotkey", "显示或隐藏贴图", Kind::Hotkey),
    Field("ocr_hotkey", "框选识字", Kind::Hotkey),
    Field("copy_ocr_hotkey", "框选复制文字", Kind::Hotkey),
    Field("save_screen_hotkey", "保存当前屏幕", Kind::Hotkey),
    Field(
        "capture_keys_enabled",
        "启用快存、贴图与识字热键",
        Kind::Check,
    ),
    Field("clipboard_history_enabled", "记录剪贴板历史", Kind::Check),
    Field("enable_clipboard_replace", "粘贴时净化标点", Kind::Check),
    Field("screenshot_hotkey_enabled", "启用截图快捷键", Kind::Check),
    Field(
        "translation_hotkey_enabled",
        "启用划词翻译快捷键",
        Kind::Check,
    ),
    Field("enable_auto_startup", "开机启动", Kind::Check),
    Field("start_hidden", "启动时收进托盘", Kind::Check),
    Field("minimize_to_tray", "关闭窗口时收进托盘", Kind::Check),
    Field("check_update", "启动时静默检查更新", Kind::Check),
    Field("global_enabled", "启用码点助手", Kind::Check),
];
const OCR_LABELS: &[&str] = &[
    "Windows OCR",
    #[cfg(rapidocr_bundle)]
    "RapidOCR（离线）",
    "OCR.Space（云端）",
];
const OCR_VALUES: &[&str] = &[
    "windows",
    #[cfg(rapidocr_bundle)]
    "rapidocr",
    "ocr_space",
];
const SERVICE: &[Field] = &[
    Field("ai", translate::ENGINES[0], Kind::Check),
    Field("baidu", translate::ENGINES[1], Kind::Check),
    Field("free", translate::ENGINES[2], Kind::Check),
    Field("edge", translate::ENGINES[3], Kind::Check),
    Field("volc", translate::ENGINES[4], Kind::Check),
    Field("lara_web", translate::ENGINES[5], Kind::Check),
    Field("youdao_web", translate::ENGINES[6], Kind::Check),
    Field(
        "ocr_engine",
        "截图识别引擎",
        Kind::Enum(OCR_LABELS, OCR_VALUES),
    ),
    #[cfg(rapidocr_bundle)]
    Field(
        "ocr_memory_mode",
        "模型内存",
        Kind::Enum(
            &["智能模式（5 / 15 秒）", "节省内存（立即释放）", "性能优先（30 秒）"],
            &["smart", "release", "performance"],
        ),
    ),
    Field("ocr_space_api_key", "OCR.Space Key", Kind::Password),
    Field("baidu_appid", "百度 APP ID", Kind::Text),
    Field("baidu_secret_key", "百度密钥", Kind::Password),
    Field("screenshot_directory", "截图保存目录", Kind::Text),
];
const AI_SETTINGS: &[Field] = &[
    Field("ai_provider", "AI 服务", Kind::Preset),
    Field("ai_base_url", "API 地址", Kind::Text),
    Field("ai_model", "模型名称", Kind::Text),
    Field("ai_api_key", "API 密钥", Kind::Password),
    Field("ai_hotkey", "补全快捷键", Kind::Hotkey),
    Field("ai_timeout", "请求超时（秒）", Kind::Number),
    Field("ai_context_lines", "光标前的行数", Kind::Number),
    Field("ai_max_tokens", "最大输出 Token", Kind::Number),
    Field("ai_temperature", "温度", Kind::Number),
    Field("ai_enabled", "启用 AI 补全", Kind::Check),
    Field("ai_card_enabled", "显示补全预览", Kind::Check),
    Field("ai_scope_limited", "仅在适用程序中启用", Kind::Check),
    Field("ai_disable_thinking", "关闭思考模式", Kind::Check),
];
const COMPLETION_SETTINGS: &[Field] = &[
    Field("ai_card_bg", "背景色", Kind::Color),
    Field("ai_card_fg", "文字颜色", Kind::Color),
    Field("ai_card_alpha", "预览不透明度", Kind::Slider),
    Field("ai_card_font_size", "预览字号", Kind::Number),
    Field(
        "ai_insert_mode",
        "插入方式",
        Kind::Enum(&["直接粘贴", "逐字符写入"], &["paste", "type"]),
    ),
    Field("ai_card_width", "预览最大宽度", Kind::Number),
    Field("ai_card_max_lines", "预览最多行数", Kind::Number),
    Field("ai_card_timeout", "预览关闭秒数", Kind::Number),
];
const AI_MORE: &[Field] = &[
    Field(
        "ai_fim_strategy",
        "FIM 策略",
        Kind::Enum(
            &["自动", "服务端补全", "模型标记"],
            &["auto", "server", "token"],
        ),
    ),
    Field("ai_suffix_lines", "光标后的行数", Kind::Number),
    Field("ai_prefix_max_chars", "前文上限", Kind::Number),
    Field("ai_suffix_max_chars", "后文上限", Kind::Number),
    Field(
        "ai_fim_tokens",
        "FIM 模型标记",
        Kind::Enum(
            &[
                "按模型识别",
                "Qwen",
                "CodeGemma",
                "DeepSeek",
                "CodeLlama",
                "StarCoder",
            ],
            &[
                "auto",
                "qwen",
                "codegemma",
                "deepseek",
                "codellama",
                "starcoder",
            ],
        ),
    ),
    Field("ai_fim_enabled", "启用中间补全", Kind::Check),
];
const RULES: &[Field] = &[
    Field("require_ime", "仅在中文输入法下转换", Kind::Check),
    Field("smart_guard_compose", "输入法组字时跳过", Kind::Check),
];
const SHORTCUTS: &[Field] = &[
    Field("quick_action_enabled", "启用快捷输入", Kind::Check),
    Field("indicator_enabled", "匹配时显示提示", Kind::Check),
];
const TARGETS: &[Field] = &[Field(
    "match_mode",
    "生效范围",
    Kind::Enum(
        &["仅列表内程序", "所有程序（列表为排除项）"],
        &["whitelist", "all"],
    ),
)];
fn fields(page: Page, more: bool) -> &'static [Field] {
    match page {
        Page::General => GENERAL,
        Page::Translate => SERVICE,
        Page::Ai => {
            if more {
                AI_MORE
            } else {
                AI_SETTINGS
            }
        }
        Page::Completion => COMPLETION_SETTINGS,
        Page::Rules => RULES,
        Page::Snippets => SHORTCUTS,
        Page::Targets => TARGETS,
        _ => &[],
    }
}
fn array(page: Page) -> Option<&'static str> {
    match page {
        Page::Rules => Some("punctuation_rules"),
        Page::Snippets => Some("quick_actions"),
        Page::Targets => Some("app_items"),
        _ => None,
    }
}

struct Fonts {
    body: HFONT,
    strong: HFONT,
    heading: HFONT,
    icon: HFONT,
    small_icon: HFONT,
    small: HFONT,
    mono: HFONT,
}
impl Fonts {
    unsafe fn new(scale: i32) -> Self {
        let text = w!("Microsoft YaHei UI");
        Self {
            body: font(15, 400, text, scale),
            strong: font(15, 700, text, scale),
            heading: font(28, 700, text, scale),
            icon: font(20, 400, GLYPHS, scale),
            small_icon: font(12, 400, GLYPHS, scale),
            small: font(13, 500, text, scale),
            mono: font(13, 500, w!("Cascadia Mono"), scale),
        }
    }
}
impl Drop for Fonts {
    fn drop(&mut self) {
        unsafe {
            for f in [
                self.body,
                self.strong,
                self.heading,
                self.icon,
                self.small_icon,
                self.small,
                self.mono,
            ] {
                DeleteObject(f);
            }
        }
    }
}
#[derive(Clone, Copy)]
struct Hit {
    id: u16,
    area: RECT,
}
struct Dashboard {
    hwnd: HWND,
    page: Page,
    return_page: Page,
    scale: i32,
    fonts: Fonts,
    settings: Settings,
    more: bool,
    controls: Vec<(Field, HWND)>,
    list: HWND,
    row_height_images: HIMAGELIST,
    brush: HBRUSH,
    buttons: Vec<Hit>,
    active_hover: u16,
    busy: bool,
    last_program: Option<Program>,
    last_window: usize,
    test_pending: bool,
    home_offset: usize,
}
impl Drop for Dashboard {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.brush);
            if self.row_height_images != 0 {
                if IsWindow(self.list) != 0 {
                    SendMessageW(self.list, LVM_SETIMAGELIST, LVSIL_SMALL as usize, 0);
                }
                ImageList_Destroy(self.row_height_images);
            }
        }
    }
}
thread_local! {static DASH:RefCell<Option<Dashboard>>=const{RefCell::new(None)};}
const HOME_HISTORY: u16 = 201;
const HOME_SNIP: u16 = 202;
const HOME_TRANSLATE: u16 = 203;
const TEST_AI: u16 = 210;
const IMPORT: u16 = 211;
const EXPORT: u16 = 212;
const MORE: u16 = 213;
const ADD: u16 = 214;
const EDIT: u16 = 215;
const DELETE: u16 = 216;
const RESET: u16 = 217;
const ADD_CURRENT: u16 = 218;
const CLEAR_HISTORY: u16 = 219;
const OPEN_FOLDER: u16 = 220;
const COMPLETION_STYLE: u16 = 221;
const COMPLETION_BACK: u16 = 222;
const CHECK_UPDATE: u16 = 223;
const UPDATE_BADGE: u16 = 224;
const COPY_SNIPPET: u16 = 225;
const APPLY_CONTROL: u32 = WM_APP + 81;
const REFRESH_FIELDS: u32 = WM_APP + 82;
const INVALIDATE_TABLE: u32 = WM_APP + 84;
const ROW_TOGGLE: u32 = WM_APP + 83;
const HOME_TOGGLE: u16 = 400;
const HOME_EDIT: u16 = 650;
const GLOBAL_TOGGLE: u16 = 2150;

impl Dashboard {
    fn d(&self, v: i32) -> i32 {
        v * self.scale / 96
    }
    fn r(&self, x: i32, y: i32, w: i32, h: i32) -> RECT {
        rect(self.d(x), self.d(y), self.d(w), self.d(h))
    }
    fn width(&self) -> i32 {
        let mut r = self.r(0, 0, 0, 0);
        unsafe {
            GetClientRect(self.hwnd, &mut r);
        };
        r.right * 96 / self.scale
    }
    unsafe fn make_fields(&mut self) {
        self.busy = true;
        for (_, h) in self.controls.drain(..) {
            DestroyWindow(h);
        }
        if !self.list.is_null() {
            SendMessageW(self.list, LVM_SETIMAGELIST, LVSIL_SMALL as usize, 0);
            DestroyWindow(self.list);
            self.list = null_mut();
        }
        if self.row_height_images != 0 {
            ImageList_Destroy(self.row_height_images);
            self.row_height_images = 0;
        }
        for field in fields(self.page, self.more) {
            if field.0 == "ocr_memory_mode" && self.settings.text("ocr_engine") != "rapidocr" {
                continue;
            }
            if field.0 == "ocr_space_api_key" && self.settings.text("ocr_engine") != "ocr_space" {
                continue;
            }
            if self.page == Page::Translate
                && matches!(field.0, "baidu_appid" | "baidu_secret_key")
                && translate::engine_mask(&self.settings) & (1 << 1) == 0
            {
                continue;
            }
            if self.page == Page::Ai
                && !self.more
                && self.settings.text("ai_provider") == "mock"
                && ["ai_base_url", "ai_model", "ai_api_key"].contains(&field.0)
            {
                continue;
            }
            let Field(name, label, kind) = *field;
            let id = 1000 + self.controls.len();
            let h = match kind {
                Kind::Check => {
                    let h = child(
                        self.hwnd,
                        w!("BUTTON"),
                        id,
                        WS_TABSTOP | BS_AUTOCHECKBOX as u32,
                        label,
                    );
                    let checked = if self.page == Page::Translate {
                        translation_bit(name)
                            .is_some_and(|bit| translate::engine_mask(&self.settings) & bit != 0)
                    } else {
                        self.settings.on(name)
                    };
                    SendMessageW(h, BM_SETCHECK, usize::from(checked), 0);
                    h
                }
                Kind::Hotkey | Kind::Color => {
                    let caption = if matches!(kind, Kind::Hotkey) {
                        format!("{}     录制…", self.settings.text(name))
                    } else {
                        format!("{}     选色…", self.settings.text(name))
                    };
                    child(
                        self.hwnd,
                        w!("BUTTON"),
                        id,
                        WS_TABSTOP | BS_PUSHBUTTON as u32,
                        &caption,
                    )
                }
                Kind::Slider => {
                    let h = child(
                        self.hwnd,
                        w!("msctls_trackbar32"),
                        id,
                        WS_TABSTOP | TBS_AUTOTICKS | TBS_NOTICKS,
                        "",
                    );
                    SendMessageW(h, TBM_SETRANGE, 1, (20 | (100 << 16)) as isize);
                    SendMessageW(
                        h,
                        TBM_SETPOS,
                        1,
                        (self.settings.number(name) * 100.).round() as isize,
                    );
                    h
                }
                Kind::Preset => {
                    let h = child(
                        self.hwnd,
                        w!("COMBOBOX"),
                        id,
                        WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST as u32,
                        "",
                    );
                    for (name, _, _) in AI_SERVICES {
                        SendMessageW(h, CB_ADDSTRING, 0, wide(name).as_ptr() as isize);
                    }
                    let i = if self.settings.text("ai_provider") == "mock" {
                        0
                    } else {
                        AI_SERVICES
                            .iter()
                            .position(|(_, url, _)| {
                                !url.is_empty()
                                    && url.trim_end_matches('/')
                                        == self.settings.text("ai_base_url").trim_end_matches('/')
                            })
                            .unwrap_or(AI_SERVICES.len() - 1)
                    };
                    SendMessageW(h, CB_SETCURSEL, i, 0);
                    h
                }
                Kind::Enum(labels, values) => {
                    let h = child(
                        self.hwnd,
                        w!("COMBOBOX"),
                        id,
                        WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST as u32,
                        "",
                    );
                    for v in labels {
                        SendMessageW(h, CB_ADDSTRING, 0, wide(v).as_ptr() as isize);
                    }
                    let selected = values
                        .iter()
                        .position(|v| *v == self.settings.text(name))
                        .unwrap_or(0);
                    SendMessageW(h, CB_SETCURSEL, selected, 0);
                    h
                }
                _ => {
                    let flags = if matches!(kind, Kind::Password) {
                        ES_PASSWORD
                    } else {
                        0
                    };
                    let h = child(
                        self.hwnd,
                        w!("EDIT"),
                        id,
                        WS_TABSTOP | (ES_AUTOHSCROLL | flags) as u32,
                        "",
                    );
                    SendMessageW(h, 0xd3, 3, 7 | (7 << 16));
                    let val = if matches!(kind, Kind::Number) {
                        self.settings.values[name].to_string()
                    } else {
                        self.settings.text(name).to_owned()
                    };
                    set(h, &val);
                    h
                }
            };
            SendMessageW(h, WM_SETFONT, self.fonts.body as usize, 0);
            match kind {
                Kind::Check => skin(
                    h,
                    if self.page == Page::Translate {
                        ButtonSkin::Checkbox
                    } else {
                        ButtonSkin::Toggle
                    },
                ),
                Kind::Hotkey => skin(h, ButtonSkin::Record),
                Kind::Color => skin(h, ButtonSkin::Color),
                _ => {}
            }
            self.controls.push((*field, h));
        }
        if array(self.page).is_some() {
            self.list = child(
                self.hwnd,
                w!("SysListView32"),
                999,
                WS_TABSTOP | LVS_REPORT | LVS_SINGLESEL | LVS_SHOWSELALWAYS | LVS_NOCOLUMNHEADER,
                "",
            );
            SetWindowSubclass(self.list, Some(table_proc), 1, self.hwnd as usize);
            SendMessageW(self.list, WM_SETFONT, self.fonts.body as usize, 0);
            let styles =
                LVS_EX_CHECKBOXES | LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER | LVS_EX_LABELTIP;
            SendMessageW(
                self.list,
                LVM_SETEXTENDEDLISTVIEWSTYLE,
                styles as usize,
                styles as isize,
            );
            self.row_height_images = ImageList_Create(1, self.d(38), ILC_COLOR32, 1, 1);
            if self.row_height_images != 0 {
                SendMessageW(
                    self.list,
                    LVM_SETIMAGELIST,
                    LVSIL_SMALL as usize,
                    self.row_height_images as isize,
                );
            }
            SendMessageW(self.list, LVM_SETBKCOLOR, 0, WHITE as isize);
            SendMessageW(self.list, LVM_SETTEXTBKCOLOR, 0, WHITE as isize);
            SendMessageW(
                self.list,
                LVM_SETEXTENDEDLISTVIEWSTYLE,
                LVS_EX_LABELTIP as usize,
                0,
            );
            let cols = self.titles();
            for (i, name) in cols.iter().enumerate() {
                let name = wide(name);
                let mut col: LVCOLUMNW = zeroed();
                col.mask = LVCF_TEXT | LVCF_WIDTH;
                col.pszText = name.as_ptr().cast_mut();
                col.cx = self.d(64);
                SendMessageW(
                    self.list,
                    LVM_INSERTCOLUMNW,
                    i,
                    (&col as *const LVCOLUMNW) as isize,
                );
            }
        }
        self.layout();
        if !self.list.is_null() {
            self.fill_list(0);
            // ListView only knows the scrollbar-adjusted client width after
            // the first rows have been installed at the actual viewport size.
            self.layout();
        }
        self.busy = false;
        if !self.list.is_null() {
            InvalidateRect(self.list, null(), 0);
        }
    }
    fn titles(&self) -> &'static [&'static str] {
        match self.page {
            Page::Rules => &["启用", "输入标点", "替换为", "操作"],
            Page::Snippets => &["启用", "触发词", "匹配方式", "补全内容", "操作"],
            _ => &["启用", "程序", "路径 / 窗口标题", "操作"],
        }
    }
    fn table_y(&self) -> i32 {
        if self.page == Page::Targets {
            217
        } else {
            126
        }
    }
    fn cols(&self, width: i32) -> Vec<i32> {
        let content = width.max(self.d(400));
        let first = self.d(60);
        let action = self.d(if self.page == Page::Snippets { 110 } else { 78 });
        let usable = content - first - action;
        match self.page {
            Page::Rules => vec![0, first, first + usable / 3, content - action, content],
            Page::Snippets => vec![
                0,
                first,
                first + usable * 26 / 100,
                first + usable * 46 / 100,
                content - action,
                content,
            ],
            _ => vec![
                0,
                first,
                first + usable * 33 / 100,
                content - action,
                content,
            ],
        }
    }
    unsafe fn table_columns(&self) -> Vec<i32> {
        let mut r: RECT = zeroed();
        GetClientRect(self.list, &mut r);
        self.cols(r.right)
    }
    unsafe fn selected(&self) -> Option<usize> {
        let index = SendMessageW(
            self.list,
            LVM_GETNEXTITEM,
            usize::MAX,
            LVNI_SELECTED as isize,
        );
        (index >= 0).then_some(index as usize)
    }
    unsafe fn fill_list(&self, index: usize) {
        let Some(rows) = array(self.page).and_then(|a| self.settings.values[a].as_array()) else {
            return;
        };
        SendMessageW(self.list, LVM_DELETEALLITEMS, 0, 0);
        for (i, row) in rows.iter().enumerate() {
            let val = |key: &str| row[key].as_str().unwrap_or("");
            let enabled = row["enabled"].as_bool().unwrap_or(true);
            let name = val("display_name");
            let name = if name.is_empty() {
                val("process_name")
            } else {
                name
            };
            let mode = if val("detect_mode") == "char" {
                "单字符"
            } else {
                "整词检测"
            };
            let path = if val("path").is_empty() {
                val("window_title")
            } else {
                val("path")
            };
            let cols: Vec<&str> = match self.page {
                Page::Rules => vec![val("fullwidth"), val("fullwidth"), val("halfwidth"), "删除"],
                Page::Snippets => vec![
                    val("trigger"),
                    val("trigger"),
                    mode,
                    val("content").lines().next().unwrap_or(""),
                    "复制、编辑或删除",
                ],
                _ => vec![name, name, path, "编辑或删除"],
            };
            for (c, value) in cols.iter().enumerate() {
                let val = wide(value);
                let mut item: LVITEMW = zeroed();
                item.mask = LVIF_TEXT;
                item.iItem = i as i32;
                item.iSubItem = c as i32;
                item.pszText = val.as_ptr().cast_mut();
                SendMessageW(
                    self.list,
                    if c == 0 {
                        LVM_INSERTITEMW
                    } else {
                        LVM_SETITEMTEXTW
                    },
                    i,
                    (&item as *const LVITEMW) as isize,
                );
            }
            let mut state: LVITEMW = zeroed();
            state.stateMask = LVIS_STATEIMAGEMASK;
            state.state = (if enabled { 2 } else { 1 }) << 12;
            SendMessageW(
                self.list,
                LVM_SETITEMSTATE,
                i,
                (&state as *const LVITEMW) as isize,
            );
        }
        if !rows.is_empty() {
            let mut state: LVITEMW = zeroed();
            state.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
            state.state = state.stateMask;
            SendMessageW(
                self.list,
                LVM_SETITEMSTATE,
                index.min(rows.len() - 1),
                (&state as *const LVITEMW) as isize,
            );
            SendMessageW(self.list, LVM_ENSUREVISIBLE, index.min(rows.len() - 1), 0);
        }
        InvalidateRect(self.list, null(), 0);
    }
    fn preference_split(&self) -> Option<usize> {
        match self.page {
            Page::General => Some(10),
            Page::Completion => Some(4),
            Page::Translate => Some(translate::ENGINES.len()),
            Page::Ai => Some((self.controls.len() + 1) / 2),
            _ => None,
        }
    }
    fn preference_body(&self, width: i32) -> (i32, i32) {
        let total = width - NAV - 55;
        (NAV + 27, (total - 14) / 2)
    }
    fn preference_step(&self) -> i32 {
        if self.page == Page::General {
            43
        } else {
            48
        }
    }
    fn preference_rect(&self, width: i32, index: usize, split: usize) -> (i32, i32, i32) {
        let (x, span) = self.preference_body(width);
        if index < split {
            (x, 143 + index as i32 * self.preference_step(), span)
        } else {
            (
                x + span + 14,
                143 + (index - split) as i32 * self.preference_step(),
                span,
            )
        }
    }
    fn shortcut_footer(&self, width: i32, height: i32, index: usize) -> (i32, i32, i32) {
        let span = (width - NAV - 55 - 20) / 3;
        (NAV + 27 + index as i32 * (span + 10), height - 47, span)
    }
    unsafe fn layout(&self) {
        let width = self.width();
        let cell = (width - NAV - 108) / 2;
        for (i, (Field(_, _, kind), hwnd)) in self.controls.iter().enumerate() {
            let x = NAV + 39 + ((i % 2) as i32) * (cell + 20);
            let y = if matches!(self.page, Page::Rules | Page::Snippets) {
                (coords_height(self.hwnd) * 96 / self.scale - 45).max(130)
            } else {
                120 + ((i / 2) as i32) * 60
            };
            let r = if self.page == Page::Snippets {
                let (x, y, w) =
                    self.shortcut_footer(width, coords_height(self.hwnd) * 96 / self.scale, i);
                self.r(x + 8, y + 6, w - 16, 29)
            } else if let Some(split) = self.preference_split() {
                let (x, y, w) = self.preference_rect(width, i, split);
                let label_width = if self.page == Page::Translate {
                    108
                } else {
                    125
                };
                match kind {
                    Kind::Check => self.r(x + 11, y + 8, w - 22, 31),
                    Kind::Enum(..) | Kind::Preset => {
                        self.r(x + label_width, y + 11, w - label_width - 15, 205)
                    }
                    Kind::Hotkey | Kind::Color | Kind::Slider => {
                        self.r(x + label_width, y + 9, w - label_width - 15, 30)
                    }
                    _ => self.r(x + label_width + 4, y + 13, w - label_width - 23, 24),
                }
            } else {
                match kind {
                    Kind::Check => self.r(x + 7, y + 7, cell - 13, 31),
                    Kind::Enum(..) | Kind::Preset => self.r(x + 6, y + 23, cell - 12, 235),
                    Kind::Hotkey | Kind::Color => self.r(x + 7, y + 23, cell - 14, 25),
                    Kind::Slider => self.r(x + 7, y + 23, cell - 14, 26),
                    _ => self.r(x + 7, y + 26, cell - 14, 24),
                }
            };
            place(*hwnd, r);
        }
        if !self.list.is_null() {
            let mut r = self.r(0, 0, 0, 0);
            GetClientRect(self.hwnd, &mut r);
            let top = self.table_y();
            place(
                self.list,
                self.r(
                    NAV + 32,
                    top,
                    width - NAV - 65,
                    (r.bottom * 96 / self.scale - top - 57).max(71),
                ),
            );
            let columns = self.table_columns();
            for (i, pair) in columns.windows(2).enumerate() {
                SendMessageW(
                    self.list,
                    LVM_SETCOLUMNWIDTH,
                    i,
                    (pair[1] - pair[0]).max(1) as isize,
                );
            }
        }
    }
}

pub unsafe fn initialize() {
    class(w!("CodePointRustDashboard"), Some(proc), IDC_ARROW);
}
pub unsafe fn show() {
    let previous = GetForegroundWindow();
    if let Some(hwnd) = DASH.with_borrow(|s| s.as_ref().map(|d| d.hwnd)) {
        remember_foreground(previous);
        foreground(hwnd);
        return;
    }
    let Some(settings) = crate::settings() else {
        return;
    };
    let hwnd = CreateWindowExW(
        0,
        w!("CodePointRustDashboard"),
        w!("码点助手"),
        (WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN) & !WS_MAXIMIZEBOX,
        0,
        0,
        1010,
        700,
        null_mut(),
        null_mut(),
        instance(),
        null(),
    );
    if hwnd.is_null() {
        return;
    }
    let scale = dpi(hwnd);
    let color = NAVY;
    DwmSetWindowAttribute(hwnd, 35, (&color as *const u32).cast(), 4);
    let light = WHITE;
    DwmSetWindowAttribute(hwnd, 36, (&light as *const u32).cast(), 4);
    center(hwnd, 1010 * scale / 96, 701 * scale / 96);
    DASH.replace(Some(Dashboard {
        hwnd,
        page: Page::Home,
        return_page: Page::Snippets,
        scale,
        fonts: Fonts::new(scale),
        settings,
        more: false,
        controls: Vec::new(),
        list: null_mut(),
        row_height_images: 0,
        brush: CreateSolidBrush(WHITE),
        buttons: Vec::new(),
        active_hover: 0,
        busy: false,
        last_program: None,
        last_window: 0,
        test_pending: false,
        home_offset: 0,
    }));
    remember_foreground(previous);
    SetTimer(hwnd, 4, 280, None);
    foreground(hwnd);
}
pub fn handle() -> HWND {
    DASH.with_borrow(|d| d.as_ref().map(|d| d.hwnd).unwrap_or(null_mut()))
}
pub unsafe fn refresh_update_badge() {
    // Repaint only the navigation row. Never show a hidden dashboard or rebuild fields.
    DASH.with(|state| {
        if let Ok(d) = state.try_borrow() {
            if let Some(d) = d.as_ref() {
                InvalidateRect(d.hwnd, &d.r(13, 96, 187, 43), 0);
            }
        }
    });
}

pub unsafe fn external_update() {
    let Some(s) = crate::settings() else {
        return;
    };
    let hwnd = DASH.with(|state| {
        let mut state = state.try_borrow_mut().ok()?;
        let dashboard = state.as_mut()?;
        dashboard.settings = s;
        dashboard.make_fields();
        Some(dashboard.hwnd)
    });
    if let Some(hwnd) = hwnd {
        RedrawWindow(hwnd, null(), null_mut(), RDW_INVALIDATE | RDW_ALLCHILDREN);
    }
}
pub unsafe fn remember_foreground(window: HWND) {
    if window.is_null() {
        return;
    }
    DASH.with(|state| {
        if let Ok(mut state) = state.try_borrow_mut() {
            if let Some(d) = state.as_mut() {
                if d.last_window != window as usize {
                    d.last_window = window as usize;
                    if let Some(program) = forms::program_of(window) {
                        d.last_program = Some(program);
                        if d.page == Page::Home {
                            InvalidateRect(d.hwnd, null(), 0);
                        }
                    }
                }
            }
        }
    });
}
fn translation_bit(id: &str) -> Option<u32> {
    translate::ENGINE_IDS
        .iter()
        .position(|&engine| engine == id)
        .map(|index| 1 << index)
}
unsafe fn button(d: &mut Dashboard, dc: HDC, id: u16, r: RECT, label_text: &str, primary: bool) {
    let active = d.active_hover == id;
    let color = if primary {
        if active {
            rgb(33, 71, 203)
        } else {
            BLUE
        }
    } else if active {
        SKY
    } else {
        WHITE
    };
    round(dc, r, color, if primary { color } else { LINE }, d.d(13));
    label(
        dc,
        r,
        label_text,
        d.fonts.strong,
        if primary { WHITE } else { INK },
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );
    d.buttons.push(Hit { id, area: r });
}
unsafe fn coords_height(hwnd: HWND) -> i32 {
    let mut r: RECT = zeroed();
    GetClientRect(hwnd, &mut r);
    r.bottom
}
unsafe fn draw_toggle(dc: HDC, r: RECT, enabled: bool, pad: i32) {
    let color = if enabled { TEAL } else { rgb(190, 202, 219) };
    let size = r.bottom - r.top;
    round(dc, r, color, color, size);
    let knob = rect(
        if enabled {
            r.right - size + pad
        } else {
            r.left + pad
        },
        r.top + pad,
        size - pad * 2,
        size - pad * 2,
    );
    round(dc, knob, WHITE, WHITE, size);
}
unsafe fn paint_dashboard(d: &mut Dashboard, dc: HDC, r: RECT) {
    let width = r.right * 96 / d.scale;
    let height = r.bottom * 96 / d.scale;
    d.buttons.clear();
    fill(dc, r, PAPER);
    fill(dc, d.r(0, 0, NAV, height), NAVY);
    round(dc, d.r(24, 26, 40, 40), BLUE, BLUE, d.d(12));
    label(
        dc,
        d.r(24, 26, 40, 40),
        "CP",
        d.fonts.strong,
        WHITE,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );
    label(
        dc,
        d.r(76, 18, 132, 33),
        "码点助手",
        d.fonts.strong,
        WHITE,
        DT_VCENTER | DT_SINGLELINE,
    );
    label(
        dc,
        d.r(77, 47, NAV - 81, 20),
        concat!("CodePoint ", env!("CARGO_PKG_VERSION")),
        d.fonts.mono,
        rgb(154, 177, 208),
        DT_VCENTER | DT_SINGLELINE,
    );
    for (i, (page, title, icon)) in PAGES.iter().enumerate() {
        let area = d.r(13, 96 + i as i32 * 50, 187, 43);
        let id = i as u16 + 1;
        let selected = d.page == *page || d.page == Page::Completion && d.return_page == *page;
        if selected || d.active_hover == id {
            let bg = if selected { BLUE } else { rgb(32, 52, 83) };
            round(dc, area, bg, bg, d.d(12));
        }
        label(
            dc,
            d.r(31, 96 + i as i32 * 50, 24, 43),
            icon,
            d.fonts.icon,
            if selected { WHITE } else { rgb(164, 194, 247) },
            DT_VCENTER | DT_SINGLELINE,
        );
        label(
            dc,
            d.r(66, 96 + i as i32 * 50, 123, 43),
            title,
            d.fonts.body,
            if selected { WHITE } else { rgb(202, 216, 236) },
            DT_VCENTER | DT_SINGLELINE,
        );
        if *page == Page::Home && crate::has_available_update() {
            let badge = d.r(138, 106, 54, 23);
            let bg = if d.active_hover == UPDATE_BADGE {
                rgb(255, 213, 148)
            } else {
                rgb(255, 235, 201)
            };
            round(dc, badge, bg, bg, d.d(12));
            label(
                dc,
                badge,
                "有新版",
                d.fonts.small,
                rgb(137, 65, 8),
                DT_SINGLELINE | DT_CENTER | DT_VCENTER,
            );
            // Hit testing uses the first match, so the badge precedes the row.
            d.buttons.push(Hit { id: UPDATE_BADGE, area: badge });
        }
        d.buttons.push(Hit { id, area });
    }
    let enabled = crate::with_settings(|settings| settings.on("global_enabled")).unwrap_or(false);
    fill(dc, d.r(21, height - 60, NAV - 43, 1), rgb(50, 68, 97));
    label(
        dc,
        d.r(25, height - 49, 105, 30),
        if enabled { "已开启" } else { "已暂停" },
        d.fonts.small,
        if enabled {
            rgb(107, 223, 194)
        } else {
            rgb(188, 206, 235)
        },
        DT_SINGLELINE | DT_VCENTER,
    );
    draw_toggle(dc, d.r(NAV - 65, height - 42, 40, 20), enabled, d.d(2));
    d.buttons.push(Hit {
        id: GLOBAL_TOGGLE,
        area: d.r(20, height - 56, NAV - 40, 49),
    });
    let page_name = if d.page == Page::Completion {
        "补全外观与插入"
    } else {
        PAGES
            .iter()
            .find(|p| p.0 == d.page)
            .map(|p| p.1)
            .unwrap_or("")
    };
    label(
        dc,
        d.r(NAV + 28, 24, width - NAV - 60, 56),
        page_name,
        d.fonts.heading,
        INK,
        DT_VCENTER | DT_SINGLELINE,
    );
    fill(dc, d.r(NAV + 27, 88, width - NAV - 53, 1), LINE);
    let x = NAV + 27;
    let span = width - NAV - 54;
    match d.page {
        Page::Home => {
            let items = [
                (
                    "剪贴板历史",
                    "clipboard_history_hotkey",
                    "clipboard_history_enabled",
                    HOME_HISTORY,
                    "\u{e8c8}",
                    BLUE,
                    SKY,
                ),
                (
                    "截图标注",
                    "screenshot_hotkey",
                    "screenshot_hotkey_enabled",
                    HOME_SNIP,
                    "\u{e722}",
                    TEAL,
                    rgb(226, 248, 240),
                ),
                (
                    "划词翻译",
                    "translation_hotkey",
                    "translation_hotkey_enabled",
                    HOME_TRANSLATE,
                    "\u{e8c1}",
                    VIOLET,
                    rgb(238, 231, 255),
                ),
            ];
            button(
                d,
                dc,
                ADD,
                d.r(width - 150, 36, 123, 34),
                "+ 添加程序",
                true,
            );
            let tile = (span - 26) / 3;
            for (i, (title, key, toggle, id, icon, ink, tint)) in items.iter().enumerate() {
                let left = x + i as i32 * (tile + 13);
                let hit = d.r(left, 109, tile, 77);
                round(
                    dc,
                    hit,
                    WHITE,
                    if d.active_hover == *id { *ink } else { LINE },
                    d.d(16),
                );
                let tile_icon = d.r(left + 14, 127, 41, 41);
                round(dc, tile_icon, *tint, *tint, d.d(12));
                label(
                    dc,
                    tile_icon,
                    icon,
                    d.fonts.icon,
                    *ink,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
                label(
                    dc,
                    d.r(left + 65, 120, tile - 91, 24),
                    title,
                    d.fonts.strong,
                    INK,
                    DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
                label(
                    dc,
                    d.r(left + 65, 147, tile - 91, 22),
                    if d.settings.on(toggle) {
                        d.settings.text(key)
                    } else {
                        "已关闭"
                    },
                    d.fonts.small,
                    MUTED,
                    DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
                label(
                    dc,
                    d.r(left + tile - 28, 121, 21, 51),
                    "›",
                    d.fonts.strong,
                    MUTED,
                    DT_VCENTER | DT_SINGLELINE,
                );
                d.buttons.push(Hit { id: *id, area: hit });
            }
            let who = d
                .last_program
                .as_ref()
                .map(|p| p.name.as_str())
                .unwrap_or("等待切换到其他程序");
            round(dc, d.r(x, 205, span, 45), SKY, SKY, d.d(13));
            label(
                dc,
                d.r(x + 17, 205, span - 136, 44),
                &format!(
                    "当前程序  ·  {who}{}",
                    d.last_program
                        .as_ref()
                        .map(|program| if !enabled {
                            "  ·  已暂停"
                        } else if crate::input::configured_scope(
                            &d.settings,
                            &program.name,
                            &program.path,
                            &program.title
                        ) {
                            "  ·  在生效范围内"
                        } else {
                            "  ·  不在生效范围内"
                        })
                        .unwrap_or("")
                ),
                d.fonts.small,
                MUTED,
                DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
            );
            button(
                d,
                dc,
                ADD_CURRENT,
                d.r(x + span - 109, 212, 97, 30),
                "加入列表",
                true,
            );
            let apps = d.settings.values["app_items"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            if apps.is_empty() {
                label(
                    dc,
                    d.r(x, 273, span, 55),
                    "暂无适用程序",
                    d.fonts.body,
                    MUTED,
                    DT_SINGLELINE | DT_VCENTER | DT_CENTER,
                );
            }
            let visible = (height - 326).max(62) / 63;
            for (i, item) in apps
                .iter()
                .enumerate()
                .skip(d.home_offset)
                .take(visible as usize)
            {
                if i >= 250 {
                    break;
                }
                let top = 265 + (i - d.home_offset) as i32 * 63;
                let name = item["display_name"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .or_else(|| item["process_name"].as_str())
                    .unwrap_or("");
                let name = if item["copy_only"] == true {
                    format!("{name}  ·  仅复制")
                } else {
                    name.to_owned()
                };
                let detail = item["path"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .or_else(|| item["process_name"].as_str())
                    .unwrap_or("");
                let state = item["enabled"].as_bool().unwrap_or(true);
                let area = d.r(x, top, span, 54);
                round(
                    dc,
                    area,
                    WHITE,
                    if d.active_hover == HOME_EDIT + i as u16 {
                        SKY
                    } else {
                        LINE
                    },
                    d.d(13),
                );
                let chip = d.r(x + 12, top + 10, 34, 34);
                let colors = [BLUE, TEAL, VIOLET];
                round(
                    dc,
                    chip,
                    colors[i % colors.len()],
                    colors[i % colors.len()],
                    d.d(10),
                );
                label(
                    dc,
                    chip,
                    &name
                        .chars()
                        .next()
                        .map(|ch| ch.to_uppercase().collect::<String>())
                        .unwrap_or_else(|| "?".into()),
                    d.fonts.strong,
                    WHITE,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
                label(
                    dc,
                    d.r(x + 57, top + 5, span - 129, 23),
                    &name,
                    d.fonts.strong,
                    INK,
                    DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
                );
                label(
                    dc,
                    d.r(x + 57, top + 27, span - 129, 20),
                    detail,
                    d.fonts.small,
                    MUTED,
                    DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
                );
                draw_toggle(dc, d.r(x + span - 54, top + 17, 39, 20), state, d.d(2));
                d.buttons.push(Hit {
                    id: HOME_TOGGLE + i as u16,
                    area: d.r(x + span - 67, top, 67, 54),
                });
                d.buttons.push(Hit {
                    id: HOME_EDIT + i as u16,
                    area: d.r(x, top, span - 67, 54),
                });
            }
            button(
                d,
                dc,
                IMPORT,
                d.r(x, height - 55, 112, 32),
                "导入配置",
                false,
            );
            button(
                d,
                dc,
                EXPORT,
                d.r(x + 122, height - 55, 112, 32),
                "导出配置",
                false,
            );
            label(
                dc,
                d.r(x + 250, height - 54, 150, 31),
                &format!("{} 个程序", apps.len()),
                d.fonts.small,
                MUTED,
                DT_SINGLELINE | DT_VCENTER,
            );
        }
        Page::Help => {
            round(dc, d.r(x, 113, span, 427), WHITE, LINE, d.d(18));
            for (i,(heading,body)) in [
                ("剪贴板历史","按热键打开列表。搜索后按 Enter 或双击粘贴，图片和文件也可回贴。"),
                ("截图与钉图","框选后 Ctrl+L 滚动拼接，Ctrl+P 钉图，Ctrl+S 保存。贴图滚轮缩放，双击恢复原大小。"),
                ("识字与翻译","Ctrl+O 复制文字，Ctrl+T 文本翻译。选用 OCR.Space 时识字会上传选区。"),
                ("快捷输入与 AI 补全","按 Tab 插入，Esc 取消。受限软件可在「适用程序」编辑时勾选「仅复制」，按 Tab 复制后自行粘贴。"),
                ("配置文件","导入后先预览规则数量。导出的 JSON 不含服务密钥。")
            ].iter().enumerate(){
                let y=125+i as i32*80;
                label(dc,d.r(x+20,y,span-45,27),heading,d.fonts.strong,INK,DT_VCENTER|DT_SINGLELINE);
                label(dc,d.r(x+20,y+33,span-45,42),body,d.fonts.body,MUTED,DT_WORDBREAK);
            }
            button(d, dc, CHECK_UPDATE, d.r(x, 552, 118, 32), "检查更新", false);
            let ignored = d.settings.text("ignored_update").trim().to_owned();
            let mut note = format!("当前版本 {}", env!("CARGO_PKG_VERSION"));
            if !ignored.is_empty() {
                note.push_str(&format!(" · 已忽略 {ignored}（点「检查更新」可重新选择）"));
            }
            label(
                dc,
                d.r(x + 130, 552, span - 140, 32),
                &note,
                d.fonts.small,
                MUTED,
                DT_SINGLELINE | DT_VCENTER,
            );
        }
        _ => {
            if let Some(split) = d.preference_split() {
                let (x, group) = d.preference_body(width);
                let headings = match d.page {
                    Page::General => ["全局快捷键", "运行与功能"],
                    Page::Translate => ["勾选翻译引擎", "截图识别与服务"],
                    Page::Ai if d.more => ["中间补全", "上下文"],
                    Page::Completion => ["浮窗外观", "插入与显示"],
                    _ => ["模型服务", "补全行为"],
                };
                for (side, title) in headings.into_iter().enumerate() {
                    let count = if side == 0 {
                        split
                    } else {
                        d.controls.len().saturating_sub(split)
                    };
                    if count == 0 {
                        continue;
                    }
                    let gx = x + (side as i32) * (group + 14);
                    round(
                        dc,
                        d.r(gx, 106, group, 49 + count as i32 * d.preference_step()),
                        WHITE,
                        LINE,
                        d.d(15),
                    );
                    label(
                        dc,
                        d.r(gx + 16, 109, group - 32, 34),
                        title,
                        d.fonts.strong,
                        INK,
                        DT_SINGLELINE | DT_VCENTER,
                    );
                }
                for (index, (Field(key, name, kind), _)) in d.controls.iter().enumerate() {
                    let (gx, y, w) = d.preference_rect(width, index, split);
                    if index != 0 && index != split {
                        fill(dc, d.r(gx + 16, y, w - 32, 1), LINE);
                    }
                    if !matches!(kind, Kind::Check) {
                        let field_size = if d.page == Page::Translate { 108 } else { 125 };
                        label(
                            dc,
                            d.r(gx + 16, y, field_size - 19, 47),
                            name,
                            d.fonts.small,
                            if matches!(kind, Kind::Hotkey) && crate::key_blocked(key) {
                                rgb(163, 97, 20)
                            } else {
                                INK
                            },
                            DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
                        );
                        if matches!(kind, Kind::Text | Kind::Password | Kind::Number) {
                            round(
                                dc,
                                d.r(gx + field_size, y + 9, w - field_size - 15, 30),
                                WHITE,
                                LINE,
                                d.d(9),
                            );
                        }
                    }
                }
            } else if d.page == Page::Snippets {
                for i in 0..d.controls.len() {
                    let (x, y, w) = d.shortcut_footer(width, height, i);
                    round(dc, d.r(x, y, w, 42), WHITE, LINE, d.d(11));
                }
                let (fx, fy, fw) = d.shortcut_footer(width, height, 2);
                button(
                    d,
                    dc,
                    COMPLETION_STYLE,
                    d.r(fx, fy, fw, 42),
                    "补全外观与插入",
                    false,
                );
            } else {
                let cell = (width - NAV - 108) / 2;
                for (i, (Field(_, name, kind), _)) in d.controls.iter().enumerate() {
                    let px = NAV + 39 + (i % 2) as i32 * (cell + 20);
                    let py = if matches!(d.page, Page::Rules | Page::Snippets) {
                        (height - 45).max(130)
                    } else {
                        120 + (i / 2) as i32 * 60
                    };
                    let card_h = if matches!(d.page, Page::Rules | Page::Snippets) {
                        39
                    } else {
                        53
                    };
                    round(dc, d.r(px, py, cell, card_h), WHITE, LINE, d.d(12));
                    if !matches!(kind, Kind::Check) {
                        label(
                            dc,
                            d.r(px + 11, py + 2, cell - 23, 21),
                            name,
                            d.fonts.small,
                            MUTED,
                            DT_VCENTER | DT_SINGLELINE,
                        );
                    }
                }
            }
            if array(d.page).is_some() {
                let top = d.table_y();
                round(
                    dc,
                    d.r(x, top - 33, span, (height - top - 18).max(128)),
                    WHITE,
                    LINE,
                    d.d(11),
                );
                let cols = d.table_columns();
                for (i, name) in d.titles().iter().enumerate() {
                    let margin = if i == 0 { d.d(8) } else { d.d(11) };
                    label(
                        dc,
                        rect(
                            d.d(NAV + 32) + cols[i] + margin,
                            d.d(top - 31),
                            (cols[i + 1] - cols[i] - margin * 2).max(1),
                            d.d(29),
                        ),
                        name,
                        d.fonts.small,
                        MUTED,
                        DT_SINGLELINE | DT_VCENTER,
                    );
                }
                fill(dc, d.r(NAV + 32, top - 1, span - 12, 1), LINE);
                if matches!(d.page, Page::Rules | Page::Snippets) {
                    button(
                        d,
                        dc,
                        RESET,
                        d.r(width - 228, 36, 88, 34),
                        "恢复默认",
                        false,
                    );
                }
                button(
                    d,
                    dc,
                    ADD,
                    d.r(width - 132, 36, 105, 34),
                    if d.page == Page::Targets {
                        "+ 添加程序"
                    } else {
                        "+ 添加规则"
                    },
                    true,
                );
            }
            if d.page == Page::Completion {
                button(
                    d,
                    dc,
                    COMPLETION_BACK,
                    d.r(width - 126, 36, 99, 34),
                    "返回",
                    false,
                );
                let (gx, group) = d.preference_body(width);
                let alpha = d
                    .controls
                    .iter()
                    .find(|(field, _)| field.0 == "ai_card_alpha")
                    .map_or(94, |(_, slider)| SendMessageW(*slider, WM_USER, 0, 0));
                let sample_bg = crate::completion_card::swatch(
                    d.settings.text("ai_card_bg"),
                    rgb(248, 250, 255),
                    PAPER,
                    alpha as u32,
                );
                let sample_fg = crate::completion_card::swatch(
                    d.settings.text("ai_card_fg"),
                    rgb(35, 53, 77),
                    PAPER,
                    alpha as u32,
                );
                round(dc, d.r(gx, 373, group, 82), sample_bg, LINE, d.d(12));
                label(
                    dc,
                    d.r(gx + 15, 381, group - 28, 28),
                    "value := value + 1;",
                    d.fonts.mono,
                    sample_fg,
                    DT_SINGLELINE | DT_VCENTER,
                );
                label(
                    dc,
                    d.r(gx + 15, 409, group - 28, 26),
                    &format!("预览 · {alpha}%"),
                    d.fonts.small,
                    sample_fg,
                    DT_SINGLELINE | DT_VCENTER,
                );
            }
            if d.page == Page::Ai {
                button(
                    d,
                    dc,
                    COMPLETION_STYLE,
                    d.r(width - 175, 36, 148, 34),
                    "补全外观与插入",
                    false,
                );
                button(
                    d,
                    dc,
                    MORE,
                    d.r(x, height - 65, 146, 34),
                    if d.more {
                        "基础设置"
                    } else {
                        "高级模型设置"
                    },
                    false,
                );
                if !d.more {
                    button(
                        d,
                        dc,
                        TEST_AI,
                        d.r(width - 155, height - 65, 126, 34),
                        if d.test_pending {
                            "正在连接…"
                        } else {
                            "测试连接"
                        },
                        true,
                    );
                }
            }
            if d.page == Page::Targets {
                button(
                    d,
                    dc,
                    ADD_CURRENT,
                    d.r(x, height - 47, 128, 30),
                    "加入当前程序",
                    false,
                );
            }
            if d.page == Page::General {
                if let Some(conflicts) = crate::conflict_text() {
                    let banner = d.r(x, 588, span, 31);
                    round(dc, banner, rgb(255, 243, 222), rgb(243, 222, 181), d.d(12));
                    label(
                        dc,
                        d.r(x + 13, 588, span - 25, 31),
                        &format!("快捷键被占用 · {conflicts}。退出仍在运行的旧版，或重新录制。"),
                        d.fonts.small,
                        rgb(119, 76, 19),
                        DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                    );
                }
            }
            if d.page == Page::General {
                button(
                    d,
                    dc,
                    CLEAR_HISTORY,
                    d.r(x, height - 65, 124, 34),
                    "清空历史",
                    false,
                );
                button(
                    d,
                    dc,
                    OPEN_FOLDER,
                    d.r(x + 136, height - 65, 126, 34),
                    "打开配置目录",
                    false,
                );
            }
        }
    }
}
unsafe extern "system" fn table_proc(
    list: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    owner: usize,
) -> LRESULT {
    if msg == WM_LBUTTONDOWN {
        let (x, y) = point(lp);
        if x >= 0 && x < 60 * dpi(list) / 96 {
            let mut hit = LVHITTESTINFO {
                pt: POINT { x: 5, y },
                ..zeroed()
            };
            let index = SendMessageW(
                list,
                LVM_HITTEST,
                0,
                (&mut hit as *mut LVHITTESTINFO) as isize,
            );
            if index >= 0 {
                let masked = SendMessageW(
                    list,
                    LVM_GETITEMSTATE,
                    index as usize,
                    LVIS_STATEIMAGEMASK as isize,
                );
                let next = if masked == 2 << 12 { 1 } else { 2 };
                let state = LVITEMW {
                    stateMask: LVIS_STATEIMAGEMASK,
                    state: next << 12,
                    ..zeroed()
                };
                SetFocus(list);
                SendMessageW(
                    list,
                    LVM_SETITEMSTATE,
                    index as usize,
                    (&state as *const LVITEMW) as isize,
                );
                return 0;
            }
        }
    }
    if msg == WM_PAINT {
        let ready = DASH.with(|state| state.try_borrow().is_ok());
        if !ready {
            let mut ps: PAINTSTRUCT = zeroed();
            BeginPaint(list, &mut ps);
            EndPaint(list, &ps);
            PostMessageW(crate::win::hwnd(owner), INVALIDATE_TABLE, 0, list as isize);
            return 0;
        }
        paint(list, |dc, bounds| {
            fill(dc, bounds, WHITE);
            DASH.with_borrow(|state| {
                if let Some(d) = state.as_ref().filter(|d| d.list == list) {
                    let scroll = (SendMessageW(list, LVM_GETTOPINDEX, 0, 0).max(0) as usize)
                        .saturating_sub(1);
                    let visible = SendMessageW(list, LVM_GETCOUNTPERPAGE, 0, 0).max(0) as usize + 3;
                    let cols = d.cols(bounds.right);
                    let Some(rows) =
                        array(d.page).and_then(|key| d.settings.values[key].as_array())
                    else {
                        return;
                    };
                    for (index, row) in rows.iter().enumerate().skip(scroll).take(visible) {
                        let mut r: RECT = zeroed();
                        r.left = LVIR_BOUNDS as i32;
                        if SendMessageW(
                            list,
                            LVM_GETITEMRECT,
                            index,
                            (&mut r as *mut RECT) as isize,
                        ) != 0
                        {
                            r.left = 0;
                            r.right = bounds.right;
                            let selected = SendMessageW(
                                list,
                                LVM_GETITEMSTATE,
                                index,
                                (LVIS_FOCUSED | LVIS_SELECTED) as isize,
                            ) as u32;
                            paint_table_row(
                                d,
                                dc,
                                r,
                                row,
                                &cols,
                                selected & LVIS_FOCUSED != 0 && GetFocus() == list,
                            );
                        }
                    }
                }
            });
        });
        return 0;
    }
    if msg == WM_ERASEBKGND {
        return 1;
    }
    let result = DefSubclassProc(list, msg, wp, lp);
    if matches!(
        msg,
        WM_MOUSEWHEEL
            | WM_VSCROLL
            | WM_KEYDOWN
            | WM_LBUTTONDOWN
            | WM_LBUTTONUP
            | WM_SETFOCUS
            | WM_KILLFOCUS
    ) {
        InvalidateRect(list, null(), 0);
    }
    result
}
unsafe fn paint_table_row(
    d: &Dashboard,
    dc: HDC,
    r: RECT,
    row: &Value,
    cols: &[i32],
    focused: bool,
) {
    let enabled = row["enabled"].as_bool().unwrap_or(true);
    let ink = if enabled { INK } else { rgb(115, 134, 160) };
    fill(dc, r, if focused { rgb(241, 246, 255) } else { WHITE });
    fill(
        dc,
        rect(r.left + d.d(4), r.bottom - 1, r.right - r.left - d.d(8), 1),
        LINE,
    );
    let mid = r.top + (r.bottom - r.top) / 2;
    let check = rect(r.left + d.d(4), mid - d.d(7), d.d(15), d.d(15));
    round(
        dc,
        check,
        if enabled { BLUE } else { WHITE },
        if enabled { BLUE } else { rgb(173, 189, 211) },
        d.d(4),
    );
    if enabled {
        let pen = CreatePen(PS_SOLID, d.d(2).max(1), WHITE);
        let prior = SelectObject(dc, pen);
        MoveToEx(dc, check.left + d.d(3), mid, null_mut());
        LineTo(dc, check.left + d.d(6), mid + d.d(3));
        LineTo(dc, check.left + d.d(11), mid - d.d(3));
        SelectObject(dc, prior);
        DeleteObject(pen);
    }
    let val = |key: &str| row[key].as_str().unwrap_or("");
    let mode = if val("detect_mode") == "char" {
        "单字符"
    } else {
        "整词检测"
    };
    let short: String = val("content")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let app_name = if val("display_name").is_empty() { val("process_name") } else { val("display_name") };
    let app_name = if row["copy_only"] == true { format!("{app_name} · 仅复制") } else { app_name.to_owned() };
    let fields: Vec<&str> = match d.page {
        Page::Rules => vec![val("fullwidth"), val("halfwidth")],
        Page::Snippets => vec![val("trigger"), mode, &short],
        _ => vec![
            &app_name,
            if val("path").is_empty() {
                val("window_title")
            } else {
                val("path")
            },
        ],
    };
    for (i, v) in fields.iter().enumerate() {
        label(
            dc,
            rect(
                r.left + cols[i + 1] + d.d(11),
                r.top,
                (cols[i + 2] - cols[i + 1] - d.d(18)).max(1),
                r.bottom - r.top,
            ),
            v,
            if i == 0 && matches!(d.page, Page::Rules | Page::Snippets) {
                d.fonts.mono
            } else {
                d.fonts.body
            },
            ink,
            DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
        );
    }
    let right = r.left + *cols.last().unwrap_or(&r.right);
    let del = rect(right - d.d(39), mid - d.d(12), d.d(25), d.d(25));
    if d.page == Page::Rules {
        round(dc, del, rgb(222, 61, 91), rgb(222, 61, 91), d.d(8));
        label(
            dc,
            del,
            "×",
            d.fonts.strong,
            WHITE,
            DT_CENTER | DT_SINGLELINE | DT_VCENTER,
        );
    } else {
        if d.page == Page::Snippets {
            let copy = rect(right - d.d(103), mid - d.d(12), d.d(25), d.d(25));
            round(dc, copy, rgb(226, 248, 240), rgb(226, 248, 240), d.d(8));
            label(dc, copy, "\u{e8c8}", d.fonts.small_icon, TEAL,
                DT_CENTER | DT_SINGLELINE | DT_VCENTER);
        }
        let edit = rect(right - d.d(71), mid - d.d(12), d.d(25), d.d(25));
        round(dc, edit, SKY, SKY, d.d(8));
        round(dc, del, rgb(255, 235, 239), rgb(255, 235, 239), d.d(8));
        label(
            dc,
            edit,
            "\u{e70f}",
            d.fonts.small_icon,
            BLUE,
            DT_CENTER | DT_SINGLELINE | DT_VCENTER,
        );
        label(
            dc,
            del,
            "\u{e74d}",
            d.fonts.small_icon,
            rgb(206, 47, 78),
            DT_CENTER | DT_SINGLELINE | DT_VCENTER,
        );
    }
}

unsafe fn navigate(hwnd: HWND, page: Page) {
    if DASH.with_borrow(|d| d.as_ref().is_some_and(|d| d.page == page)) {
        return;
    }
    SetFocus(hwnd);
    DASH.with_borrow_mut(|d| {
        if let Some(d) = d {
            if page == Page::Completion {
                d.return_page = d.page;
            }
            d.page = page;
            d.more = false;
            d.make_fields();
        }
    });
    RedrawWindow(
        hwnd,
        null(),
        null_mut(),
        RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_UPDATENOW,
    );
}
unsafe fn commit(hwnd: HWND, new: Settings, rebuild: bool, row: Option<usize>) -> bool {
    if let Err(error) = crate::apply_settings(new.clone()) {
        external_update();
        owner_box(hwnd, "设置未保存", &error, MB_OK | MB_ICONWARNING);
        return false;
    }
    DASH.with_borrow_mut(|s| {
        if let Some(d) = s.as_mut() {
            d.settings = new;
            if rebuild {
                d.make_fields();
            } else if let Some(index) = row {
                d.busy = true;
                d.fill_list(index);
                d.busy = false;
            }
        }
    });
    RedrawWindow(hwnd, null(), null_mut(), RDW_INVALIDATE | RDW_ALLCHILDREN);
    true
}
unsafe fn append_program(rows: &mut Vec<Value>, entry: Value) -> usize {
    let key = |value: &Value, k: &str| value[k].as_str().unwrap_or("").to_lowercase();
    if let Some(i) = rows.iter().position(|r| {
        key(r, "process_name") == key(&entry, "process_name")
            && key(r, "window_title") == key(&entry, "window_title")
    }) {
        let row = &mut rows[i];
        for field in ["path", "display_name"] {
            if row[field].as_str().unwrap_or("").is_empty() {
                row[field] = entry[field].clone();
            }
        }
        row["enabled"] = json!(true);
        return i;
    }
    rows.push(entry);
    rows.len() - 1
}
unsafe fn edit_row(hwnd: HWND, which: u16, clicked: Option<usize>) {
    let context = DASH.with_borrow(|s| {
        let d = s.as_ref()?;
        Some((
            d.page,
            array(d.page)?,
            clicked.or_else(|| d.selected()),
            d.last_program.clone(),
        ))
    });
    let (Some((page, key, index, foreground)), Some(mut settings)) = (context, crate::settings())
    else {
        return;
    };
    let Some(rows) = settings.values[key].as_array_mut() else {
        return;
    };
    match which {
        COPY_SNIPPET => {
            if page == Page::Snippets {
                if let Some(text) = index.and_then(|i| rows.get(i)).and_then(|r| r["content"].as_str()) {
                    crate::copy_snippet(&crate::input::preview_text(text));
                }
            }
        }
        RESET => {
            if owner_box(
                hwnd,
                "恢复默认",
                "将当前列表恢复为默认条目？",
                MB_YESNO | MB_ICONQUESTION,
            ) != IDYES
            {
                return;
            }
            let defaults: Value =
                serde_json::from_str(include_str!("../defaults.json")).expect("embedded defaults");
            settings.values[key] = defaults[key].clone();
            commit(hwnd, settings, false, Some(0));
        }
        DELETE => {
            let Some(i) = index.filter(|&i| i < rows.len()) else {
                return;
            };
            if owner_box(
                hwnd,
                "删除条目",
                "删除选中的这条记录？",
                MB_YESNO | MB_ICONQUESTION,
            ) != IDYES
            {
                return;
            }
            rows.remove(i);
            commit(hwnd, settings, false, Some(i));
        }
        ADD_CURRENT => {
            let Some(entry) = foreground else {
                owner_box(
                    hwnd,
                    "加入当前程序",
                    "先切换到需要加入的程序，再返回此页。",
                    MB_OK | MB_ICONINFORMATION,
                );
                return;
            };
            let i = append_program(rows, entry.item());
            commit(hwnd, settings, false, Some(i));
        }
        ADD | EDIT => {
            let selected = index.filter(|&i| i < rows.len());
            if which == EDIT && selected.is_none() {
                return;
            }
            let blank = Value::Null;
            let value = if which == EDIT {
                &rows[selected.unwrap()]
            } else {
                &blank
            };
            let (form, title) = match (page, which) {
                (Page::Rules, ADD) => (FormKind::Rule, "添加标点"),
                (Page::Rules, _) => (FormKind::Rule, "编辑标点"),
                (Page::Snippets, ADD) => (FormKind::Snippet, "添加快捷输入"),
                (Page::Snippets, _) => (FormKind::Snippet, "编辑快捷输入"),
                (_, ADD) => (FormKind::Picker, "选择正在运行的程序"),
                _ => (FormKind::Program, "编辑适用程序"),
            };
            let Some(item) = forms::show(hwnd, form, title, value) else {
                return;
            };
            let i = if which == EDIT {
                let i = selected.unwrap();
                rows[i] = item;
                i
            } else if page == Page::Targets {
                append_program(rows, item)
            } else {
                rows.push(item);
                rows.len() - 1
            };
            commit(hwnd, settings, false, Some(i));
        }
        _ => {}
    }
}
unsafe fn color_picker(owner: HWND, value: &str) -> Option<String> {
    let current = value.trim_start_matches('#');
    let mut color = 0;
    if let Ok(hex) = u32::from_str_radix(current, 16) {
        color = rgb(hex >> 16 & 255, hex >> 8 & 255, hex & 255);
    }
    let mut swatches = [WHITE; 16];
    let mut config: CHOOSECOLORW = zeroed();
    config.lStructSize = size_of::<CHOOSECOLORW>() as u32;
    config.hwndOwner = owner;
    config.rgbResult = color;
    config.lpCustColors = swatches.as_mut_ptr();
    config.Flags = CC_RGBINIT | CC_FULLOPEN;
    if ChooseColorW(&mut config) == 0 {
        return None;
    }
    let c = config.rgbResult;
    Some(format!(
        "#{:02X}{:02X}{:02X}",
        c & 255,
        c >> 8 & 255,
        c >> 16 & 255
    ))
}
unsafe fn apply_control(hwnd: HWND, control: HWND, notification: u16) {
    let field = DASH.with(|s| {
        s.try_borrow().ok().and_then(|s| {
            s.as_ref().filter(|d| !d.busy).and_then(|d| {
                d.controls
                    .iter()
                    .find(|(_, h)| *h == control)
                    .map(|(f, _)| *f)
            })
        })
    });
    let (Some(Field(key, label, kind)), Some(mut settings)) = (field, crate::settings()) else {
        return;
    };
    let mut rebuild = false;
    let value = match kind {
        Kind::Check if notification == 0 => {
            let checked = SendMessageW(control, BM_GETCHECK, 0, 0) == 1;
            if let Some(bit) = translation_bit(key) {
                let mask = translate::engine_mask(&settings);
                let mask = if checked { mask | bit } else { mask & !bit };
                settings.set("translation_engines", translate::enabled_ids(mask));
                commit(hwnd, settings, key == "baidu", None);
                return;
            }
            json!(checked)
        }
        Kind::Hotkey if notification == 0 => {
            let Some(key) = forms::record(hwnd, settings.text(key)) else {
                return;
            };
            rebuild = true;
            json!(key)
        }
        Kind::Color if notification == 0 => {
            let Some(color) = color_picker(hwnd, settings.text(key)) else {
                return;
            };
            rebuild = true;
            json!(color)
        }
        Kind::Preset if notification == 1 => {
            let i = SendMessageW(control, CB_GETCURSEL, 0, 0) as usize;
            let Some(&(_, url, model)) = AI_SERVICES.get(i) else {
                return;
            };
            if !url.is_empty() {
                if settings.text("ai_base_url").trim_end_matches('/') != url.trim_end_matches('/') {
                    settings.set("ai_api_key", "");
                }
                settings.set("ai_base_url", url);
                settings.set("ai_model", model);
            }
            rebuild = true;
            json!(if i == 0 { "mock" } else { "openai" })
        }
        Kind::Slider if notification == 5 && key == "ai_card_alpha" => {
            // Display the live slider value. Save once when the pointer is released.
            InvalidateRect(hwnd, null(), 0);
            return;
        }
        Kind::Slider if notification <= 8 => {
            json!(SendMessageW(control, WM_USER, 0, 0) as f64 / 100.0)
        }
        Kind::Enum(_, values) if notification == 1 => {
            let Some(&value) = values.get(SendMessageW(control, CB_GETCURSEL, 0, 0) as usize)
            else {
                return;
            };
            rebuild = key == "ocr_engine";
            json!(value)
        }
        Kind::Text | Kind::Password if notification == 0x200 => json!(text(control).trim()),
        Kind::Number if notification == 0x200 => {
            let Some(n) = text(control)
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|n| n.is_finite() && *n >= 0.0)
            else {
                set(control, &settings.values[key].to_string());
                owner_box(
                    hwnd,
                    "数值无效",
                    &format!("「{label}」需要填写有效数字。"),
                    MB_OK | MB_ICONWARNING,
                );
                return;
            };
            json!(n)
        }
        _ => return,
    };
    if value == settings.values[key] && !matches!(kind, Kind::Preset) {
        return;
    }
    settings.set(key, value);
    commit(hwnd, settings, rebuild, None);
}
pub unsafe fn connection_result(result: Result<String, String>) {
    DASH.with_borrow_mut(|s| {
        if let Some(d) = s.as_mut() {
            d.test_pending = false;
            InvalidateRect(d.hwnd, null(), 0);
        }
    });
    let owner = handle();
    if owner.is_null() {
        return;
    }
    match result {
        Ok(message) => {
            owner_box(owner, "连接测试通过", &message, MB_OK | MB_ICONINFORMATION);
        }
        Err(error) => {
            owner_box(owner, "连接失败", &error, MB_OK | MB_ICONWARNING);
        }
    }
}
fn rows_len(value: &Value) -> usize {
    value.as_array().map_or(0, Vec::len)
}
unsafe fn command(hwnd: HWND, id: u16) {
    if (1..=PAGES.len() as u16).contains(&id) {
        navigate(hwnd, PAGES[id as usize - 1].0);
        return;
    }
    if id == GLOBAL_TOGGLE {
        crate::toggle();
        return;
    }
    if (HOME_TOGGLE..HOME_EDIT + 250).contains(&id) {
        let toggle = id < HOME_EDIT;
        let index = (id - if toggle { HOME_TOGGLE } else { HOME_EDIT }) as usize;
        if let Some(mut settings) = crate::settings() {
            if let Some(items) = settings.values["app_items"].as_array_mut() {
                if let Some(item) = items.get_mut(index) {
                    if toggle {
                        item["enabled"] = json!(!item["enabled"].as_bool().unwrap_or(true));
                    } else {
                        if owner_box(
                            hwnd,
                            "移除程序",
                            "将此程序从适用程序列表中移除？",
                            MB_YESNO | MB_ICONQUESTION,
                        ) != IDYES
                        {
                            return;
                        }
                        items.remove(index);
                    }
                    commit(hwnd, settings, false, None);
                }
            }
        }
        return;
    }
    if matches!(id, ADD | ADD_CURRENT)
        && DASH.with_borrow(|s| s.as_ref().is_some_and(|d| d.page == Page::Home))
    {
        let last = DASH.with_borrow(|s| s.as_ref().and_then(|d| d.last_program.clone()));
        let entry = if id == ADD {
            forms::show(hwnd, FormKind::Picker, "选择正在运行的程序", &Value::Null)
        } else {
            last.map(|p| p.item()).or_else(|| {
                owner_box(
                    hwnd,
                    "加入当前程序",
                    "先切换到目标程序，再回来点「加入列表」。",
                    MB_OK | MB_ICONINFORMATION,
                );
                None
            })
        };
        if let (Some(entry), Some(mut s)) = (entry, crate::settings()) {
            if let Some(items) = s.values["app_items"].as_array_mut() {
                append_program(items, entry);
                commit(hwnd, s, false, None);
            }
        }
        return;
    }
    match id {
        HOME_HISTORY => crate::history_from_settings(),
        CHECK_UPDATE => crate::check_update(true),
        UPDATE_BADGE => crate::open_available_update(),
        HOME_SNIP => {
            ShowWindow(hwnd, SW_HIDE);
            DwmFlush();
            crate::screenshot::start();
        }
        HOME_TRANSLATE => crate::open_translation("", false, false, 0),
        COMPLETION_STYLE => navigate(hwnd, Page::Completion),
        COMPLETION_BACK => {
            let page = DASH.with_borrow(|d| d.as_ref().map(|d| d.return_page));
            if let Some(page) = page {
                navigate(hwnd, page);
            }
        }
        MORE => {
            DASH.with_borrow_mut(|d| {
                if let Some(d) = d {
                    d.more = !d.more;
                    d.make_fields();
                }
            });
            InvalidateRect(hwnd, null(), 0);
        }
        TEST_AI => {
            let start = DASH.with_borrow_mut(|s| {
                if let Some(d) = s {
                    if !d.test_pending {
                        d.test_pending = true;
                        return true;
                    }
                    false
                } else {
                    false
                }
            });
            if start {
                crate::test_connection();
                InvalidateRect(hwnd, null(), 0);
            }
        }
        CLEAR_HISTORY => {
            if crate::history_count() > 0
                && owner_box(
                    hwnd,
                    "清空历史",
                    "清空本次会话的剪贴板历史？",
                    MB_YESNO | MB_ICONQUESTION,
                ) == IDYES
            {
                crate::clear_history();
            }
        }
        OPEN_FOLDER => {
            if let Some(settings) = crate::settings() {
                if let Some(folder) = settings.path.parent() {
                    if let Err(error) = std::fs::create_dir_all(folder) {
                        crate::show_error(&error.to_string());
                    } else {
                        ShellExecuteW(
                            hwnd,
                            w!("open"),
                            wide(&folder.to_string_lossy()).as_ptr(),
                            null(),
                            null(),
                            SW_SHOWNORMAL,
                        );
                    }
                }
            }
        }
        ADD | EDIT | DELETE | RESET | ADD_CURRENT => edit_row(hwnd, id, None),
        IMPORT => {
            if let Some(path) = file_dialog(hwnd, false, false) {
                match Settings::read(&path) {
                    Ok(mut value) => {
                        let label = format!(
                            "导入 {} 条标点规则、{} 条快捷输入和 {} 个适用程序？",
                            rows_len(&value["punctuation_rules"]),
                            rows_len(&value["quick_actions"]),
                            rows_len(&value["app_items"])
                        );
                        if owner_box(hwnd, "导入配置", &label, MB_YESNO | MB_ICONQUESTION) == IDYES
                        {
                            if let Some(mut current) = crate::settings() {
                                current.merge(&mut value);
                                if let Err(error) = crate::apply_settings(current) {
                                    crate::show_error(&error);
                                } else {
                                    external_update();
                                }
                            }
                        }
                    }
                    Err(e) => crate::show_error(&e),
                }
            }
        }
        EXPORT => {
            if let Some(path) = file_dialog(hwnd, true, false) {
                if let Some(s) = crate::settings() {
                    if let Err(e) = s.save(Some(&path)) {
                        crate::show_error(&e);
                    }
                }
            }
        }
        _ => {}
    }
}
use windows_sys::Win32::Graphics::Dwm::DwmFlush;
unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_GETMINMAXINFO => {
            let min = &mut *(lp as *mut MINMAXINFO);
            min.ptMinTrackSize.x = 905 * dpi(hwnd) / 96;
            min.ptMinTrackSize.y = 695 * dpi(hwnd) / 96;
            0
        }
        WM_SIZE => {
            DASH.with(|s| {
                if let Ok(s) = s.try_borrow() {
                    if let Some(d) = s.as_ref() {
                        d.layout();
                    }
                }
            });
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_PAINT => {
            paint(hwnd, |dc, r| {
                DASH.with(|s| {
                    if let Ok(mut s) = s.try_borrow_mut() {
                        if let Some(d) = s.as_mut() {
                            paint_dashboard(d, dc, r);
                        }
                    }
                })
            });
            0
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX | WM_CTLCOLORBTN => {
            SetBkColor(wp as HDC, WHITE);
            SetTextColor(wp as HDC, INK);
            DASH.with(|s| {
                s.try_borrow()
                    .ok()
                    .and_then(|s| s.as_ref().map(|s| s.brush as isize))
                    .unwrap_or_else(|| GetStockObject(WHITE_BRUSH) as isize)
            })
        }
        WM_MOUSEWHEEL => {
            let moved = DASH.with_borrow_mut(|s| {
                let Some(d) = s.as_mut().filter(|d| d.page == Page::Home) else {
                    return false;
                };
                let count = d.settings.values["app_items"]
                    .as_array()
                    .map_or(0, Vec::len);
                let rows = ((coords_height(hwnd) * 96 / d.scale - 326).max(62) / 63) as usize;
                let amount = (wp >> 16) as i16 / 120;
                let next = d
                    .home_offset
                    .saturating_add_signed(-isize::from(amount))
                    .min(count.saturating_sub(rows));
                if next == d.home_offset {
                    return false;
                }
                d.home_offset = next;
                true
            });
            if moved {
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_MOUSEMOVE => {
            let (x, y) = point(lp);
            DASH.with_borrow_mut(|s| {
                if let Some(s) = s {
                    let id = s
                        .buttons
                        .iter()
                        .find(|b| contains(b.area, x, y))
                        .map_or(0, |b| b.id);
                    if id != s.active_hover {
                        s.active_hover = id;
                        InvalidateRect(hwnd, null(), 0);
                    }
                    if id != 0 {
                        SetCursor(LoadCursorW(null_mut(), IDC_HAND));
                    }
                }
            });
            0
        }
        WM_LBUTTONUP => {
            let (x, y) = point(lp);
            let id = DASH.with_borrow(|s| {
                s.as_ref().and_then(|s| {
                    s.buttons
                        .iter()
                        .find(|b| contains(b.area, x, y))
                        .map(|b| b.id)
                })
            });
            if let Some(id) = id {
                SetFocus(hwnd);
                command(hwnd, id);
            }
            0
        }
        WM_TIMER if wp == 4 => {
            if IsWindowVisible(hwnd) != 0 {
                remember_foreground(GetForegroundWindow());
            }
            0
        }
        WM_COMMAND => {
            let id = wp & 0xffff;
            let code = (wp >> 16) as u16;
            if id >= 1000 && lp != 0 && (code == 0 || code == 1 || code == 0x200) {
                if code == 0x200 {
                    apply_control(hwnd, lp as HWND, code);
                } else {
                    PostMessageW(hwnd, APPLY_CONTROL, code as usize, lp);
                }
            }
            0
        }
        APPLY_CONTROL => {
            apply_control(hwnd, lp as HWND, wp as u16);
            0
        }
        WM_HSCROLL if lp != 0 => {
            apply_control(hwnd, lp as HWND, (wp & 0xffff) as u16);
            0
        }
        INVALIDATE_TABLE => {
            let list = lp as HWND;
            if DASH.with_borrow(|s| s.as_ref().is_some_and(|d| d.list == list)) {
                InvalidateRect(list, null(), 0);
            }
            0
        }
        WM_NOTIFY => {
            let head = &*(lp as *const NMHDR);
            if head.idFrom != 999 {
                return 0;
            }
            let list_active = DASH.with(|s| {
                s.try_borrow().ok().is_some_and(|d| {
                    d.as_ref()
                        .is_some_and(|d| !d.busy && d.list == head.hwndFrom)
                })
            });
            if !list_active {
                return 0;
            }
            if head.code == LVN_ITEMCHANGED {
                let event = &*(lp as *const NMLISTVIEW);
                let mask = LVIS_STATEIMAGEMASK;
                if event.iItem >= 0
                    && event.uOldState & mask != event.uNewState & mask
                    && event.uNewState & mask != 0
                {
                    PostMessageW(
                        hwnd,
                        ROW_TOGGLE,
                        event.iItem as usize,
                        event.uNewState as isize & mask as isize,
                    );
                }
            } else if head.code == NM_CLICK || head.code == NM_DBLCLK {
                let event = &*(lp as *const NMITEMACTIVATE);
                if event.iItem >= 0 {
                    let action = DASH.with_borrow(|state| {
                        state.as_ref().and_then(|d| {
                            let cols = d.table_columns();
                            let right = *cols.last()?;
                            let x = event.ptAction.x;
                            if x >= right - d.d(44) && x <= right - d.d(6) {
                                Some(DELETE)
                            } else if d.page != Page::Rules
                                && x >= right - d.d(77)
                                && x < right - d.d(44)
                            {
                                Some(EDIT)
                            } else if d.page == Page::Snippets
                                && x >= right - d.d(109)
                                && x < right - d.d(77)
                            {
                                Some(COPY_SNIPPET)
                            } else if d.page == Page::Rules && x >= d.d(57) && x < right - d.d(78)
                                || head.code == NM_DBLCLK && x >= d.d(57)
                            {
                                Some(EDIT)
                            } else {
                                None
                            }
                        })
                    });
                    if let Some(action) = action {
                        PostMessageW(
                            hwnd,
                            REFRESH_FIELDS,
                            action as usize,
                            event.iItem as isize + 1,
                        );
                    }
                }
            } else if head.code == LVN_KEYDOWN {
                let key = (*(lp as *const NMLVKEYDOWN)).wVKey;
                if key == 0x0d || key == 0x2e {
                    PostMessageW(
                        hwnd,
                        REFRESH_FIELDS,
                        if key == 0x0d { EDIT } else { DELETE } as usize,
                        0,
                    );
                }
            }
            0
        }
        REFRESH_FIELDS => {
            edit_row(
                hwnd,
                wp as u16,
                (lp > 0).then_some(lp.saturating_sub(1) as usize),
            );
            0
        }
        ROW_TOGGLE => {
            let row_count = DASH.with_borrow(|s| s.as_ref().and_then(|d| array(d.page)));
            if let (Some(array), Some(mut settings)) = (row_count, crate::settings()) {
                if let Some(row) = settings.values[array]
                    .as_array_mut()
                    .and_then(|r| r.get_mut(wp))
                {
                    let set = lp == (2 << 12);
                    if row["enabled"].as_bool().unwrap_or(true) != set {
                        row["enabled"] = json!(set);
                        commit(hwnd, settings, false, None);
                        if let Some(list) = DASH.with_borrow(|s| s.as_ref().map(|d| d.list)) {
                            InvalidateRect(list, null(), 0);
                        }
                    }
                }
            }
            0
        }
        WM_CLOSE => {
            if crate::with_settings(|s| s.on("minimize_to_tray")).unwrap_or(true) {
                ShowWindow(hwnd, SW_HIDE);
            } else {
                crate::quit();
            }
            0
        }
        WM_DESTROY => {
            DASH.replace(None);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
