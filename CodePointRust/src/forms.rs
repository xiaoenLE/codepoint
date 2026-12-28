use crate::{input, win::*};
use serde_json::{json, Value};
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
    sync::mpsc,
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::Threading::*,
        UI::{
            Controls::{Dialogs::*, DRAWITEMSTRUCT, ODS_FOCUS, ODS_SELECTED},
            Input::KeyboardAndMouse::*,
            Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_SMALLICON},
            WindowsAndMessaging::*,
        },
    },
};

#[derive(Clone)]
pub struct Program {
    pub name: String,
    pub path: String,
    pub title: String,
    pub icon_window: usize,
}
impl Program {
    fn display(&self) -> &str {
        if self.title.trim().is_empty() {
            self.name.strip_suffix(".exe").unwrap_or(&self.name)
        } else {
            self.title.trim()
        }
    }
    pub fn item(&self) -> Value {
        let name = self.display();
        json!({"process_name":self.name,"path":self.path,"display_name":name,"window_title":"","enabled":true})
    }
}
pub unsafe fn program_of(window: HWND) -> Option<Program> {
    let mut pid = 0;
    GetWindowThreadProcessId(window, &mut pid);
    if pid == 0 || pid == GetCurrentProcessId() {
        return None;
    }
    let path = process_image_path(pid)?;
    let name = path.rsplit('\\').next()?.to_owned();
    Some(Program {
        name,
        path,
        title: text(window),
        icon_window: window as usize,
    })
}
unsafe fn programs() -> Vec<Program> {
    unsafe extern "system" fn visit(window: HWND, arg: LPARAM) -> BOOL {
        if IsWindowVisible(window) == 0
            || GetWindow(window, GW_OWNER) != null_mut()
            || GetWindowTextLengthW(window) == 0
        {
            return 1;
        }
        if let Some(item) = program_of(window) {
            let map = &mut *(arg as *mut BTreeMap<String, Program>);
            map.entry(item.name.to_lowercase()).or_insert(item);
        }
        1
    }
    let mut apps = BTreeMap::<String, Program>::new();
    EnumWindows(
        Some(visit),
        (&mut apps as *mut BTreeMap<String, Program>) as isize,
    );
    apps.into_values().collect()
}

pub const VARIABLES: [(&str, &str); 11] = [
    ("日期时间", "datetime"),
    ("日期", "date"),
    ("时间", "time"),
    ("年", "year"),
    ("月", "month"),
    ("日", "day"),
    ("时", "hour"),
    ("分", "minute"),
    ("秒", "second"),
    ("用户名", "author"),
    ("计算机名", "pc"),
];
#[derive(Clone, Copy, Eq, PartialEq)]
pub enum FormKind {
    Hotkey,
    Rule,
    Snippet,
    Program,
    Picker,
}
// Store the owned icon as an integer while crossing the worker-thread channel.
struct ProgramIcon(usize);
impl Drop for ProgramIcon {
    fn drop(&mut self) {
        unsafe {
            DestroyIcon(self.0 as HICON);
        }
    }
}
fn load_icons(programs: Vec<Program>) -> mpsc::Receiver<(String, ProgramIcon)> {
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        for app in programs.into_iter().take(75) {
            unsafe {
                let window = hwnd(app.icon_window);
                let mut icon = 0;
                // Prefer the icon of the particular window, including Store apps hosted by a shell process.
                for variant in [2usize, 0] {
                    if SendMessageTimeoutW(
                        window,
                        WM_GETICON,
                        variant,
                        0,
                        SMTO_ABORTIFHUNG | SMTO_BLOCK,
                        32,
                        &mut icon,
                    ) != 0
                        && icon != 0
                    {
                        break;
                    }
                }
                let icon = if icon != 0 {
                    CopyIcon(icon as HICON)
                } else if !app.path.starts_with("\\\\") {
                    let mut shell: SHFILEINFOW = zeroed();
                    SHGetFileInfoW(
                        wide(&app.path).as_ptr(),
                        0,
                        &mut shell,
                        size_of::<SHFILEINFOW>() as u32,
                        SHGFI_ICON | SHGFI_SMALLICON,
                    );
                    shell.hIcon
                } else {
                    null_mut()
                };
                if !icon.is_null() && sender.send((app.path, ProgramIcon(icon as usize))).is_err() {
                    break;
                }
            }
        }
    });
    receiver
}
struct Form {
    kind: FormKind,
    title: String,
    controls: Vec<HWND>,
    heading: HFONT,
    body: HFONT,
    small: HFONT,
    strong: HFONT,
    glyph: HFONT,
    picker_icons: HashMap<String, ProgramIcon>,
    icon_receiver: Option<mpsc::Receiver<(String, ProgramIcon)>>,
    brush: HBRUSH,
    search_brush: HBRUSH,
    scale: i32,
    done: bool,
    result: Option<Value>,
    recorded: Option<String>,
    warning: String,
    apps: Vec<Program>,
    filtered: Vec<usize>,
}
impl Drop for Form {
    fn drop(&mut self) {
        unsafe {
            for f in [
                self.heading,
                self.body,
                self.small,
                self.strong,
                self.glyph,
                self.brush,
                self.search_brush,
            ] {
                DeleteObject(f);
            }
        }
    }
}
thread_local! {static FORM:RefCell<Option<Form>>=const{RefCell::new(None)};}
type FieldBox = (&'static str, i32, i32, i32, i32);
const RULE_FIELDS: &[FieldBox] = &[
    ("中文标点（全角）", 27, 65, 365, 34),
    ("英文标点（半角）", 27, 139, 365, 34),
];
const SNIPPET_FIELDS: &[FieldBox] = &[
    ("检测字符串", 27, 66, 265, 34),
    ("检测方式", 311, 66, 194, 34),
    ("补全内容", 27, 141, 478, 186),
];
const PROGRAM_FIELDS: &[FieldBox] = &[
    ("程序文件名", 27, 64, 224, 32),
    ("显示名称", 273, 64, 224, 32),
    ("程序路径", 27, 133, 386, 32),
    ("窗口标题包含（可选）", 27, 204, 470, 32),
];
fn fields(kind: FormKind) -> &'static [FieldBox] {
    match kind {
        FormKind::Rule => RULE_FIELDS,
        FormKind::Snippet => SNIPPET_FIELDS,
        FormKind::Program => PROGRAM_FIELDS,
        _ => &[],
    }
}
const OK: usize = 1;
const CANCEL: usize = 2;
const ENABLED: usize = 25;
const BROWSE: usize = 26;
const REFRESH: usize = 27;
const SEARCH: usize = 28;
const PROGRAMS: usize = 29;
const CAPTURED: usize = 30;
const COPY_ONLY: usize = 31;

impl Form {
    fn d(&self, n: i32) -> i32 {
        n * self.scale / 96
    }
    fn pos(&self, x: i32, y: i32, w: i32, h: i32) -> RECT {
        rect(self.d(x), self.d(y), self.d(w), self.d(h))
    }
    unsafe fn control(
        &mut self,
        window: HWND,
        class: *const u16,
        id: usize,
        style: u32,
        label: &str,
        bounds: (i32, i32, i32, i32),
    ) -> HWND {
        let h = child(window, class, id, WS_TABSTOP | style, label);
        SendMessageW(h, WM_SETFONT, self.body as usize, 0);
        let (x, y, w, ht) = bounds;
        place(h, self.pos(x, y, w, ht));
        if matches!(id, OK | CANCEL | ENABLED | BROWSE | REFRESH | 200..=210) {
            let style = if id == OK {
                ButtonSkin::Primary
            } else if id == ENABLED {
                ButtonSkin::Toggle
            } else {
                ButtonSkin::Normal
            };
            skin(h, style);
        }
        self.controls.push(h);
        h
    }
    unsafe fn filter_programs(&mut self, window: HWND) {
        let query = text(GetDlgItem(window, SEARCH as i32))
            .trim()
            .to_lowercase();
        let list = GetDlgItem(window, PROGRAMS as i32);
        let previous = self
            .filtered
            .get(SendMessageW(list, LB_GETCURSEL, 0, 0) as usize)
            .copied();
        SendMessageW(list, WM_SETREDRAW, 0, 0);
        SendMessageW(list, LB_RESETCONTENT, 0, 0);
        self.filtered.clear();
        for (i, p) in self.apps.iter().enumerate() {
            if !query.is_empty()
                && !p.name.to_lowercase().contains(&query)
                && !p.title.to_lowercase().contains(&query)
                && !p.path.to_lowercase().contains(&query)
            {
                continue;
            }
            self.filtered.push(i);
            let label = format!("{}   {}", p.display(), p.path);
            SendMessageW(list, LB_ADDSTRING, 0, wide(&label).as_ptr() as isize);
        }
        if !self.filtered.is_empty() {
            let selected = previous
                .and_then(|old| self.filtered.iter().position(|&i| i == old))
                .unwrap_or(0);
            SendMessageW(list, LB_SETCURSEL, selected, 0);
        }
        SendMessageW(list, WM_SETREDRAW, 1, 0);
        InvalidateRect(list, null(), 1);
        InvalidateRect(window, null(), 0);
    }
    unsafe fn collect(&self, window: HWND) -> Result<Value, &'static str> {
        let value = |i| text(GetDlgItem(window, 100 + i));
        let enabled = SendMessageW(GetDlgItem(window, ENABLED as i32), BM_GETCHECK, 0, 0) == 1;
        match self.kind {
            FormKind::Hotkey => self
                .recorded
                .as_deref()
                .map(|v| json!(v))
                .ok_or("请先按下一个组合键。"),
            FormKind::Rule => {
                let (full, half) = (value(0), value(1));
                if full.chars().count() != 1 || half.chars().count() != 1 {
                    return Err("中文标点和英文标点各填一个字符。");
                }
                if full == half {
                    return Err("中文标点和英文标点需要不同。");
                }
                Ok(json!({"fullwidth":full,"halfwidth":half,"enabled":enabled}))
            }
            FormKind::Snippet => {
                let trigger = value(0);
                let content = value(2).replace("\r\n", "\n");
                let single = SendMessageW(GetDlgItem(window, 101), CB_GETCURSEL, 0, 0) == 1;
                if trigger.is_empty() {
                    return Err("请填写检测字符串。");
                }
                if single && trigger.chars().count() != 1 {
                    return Err("单字符检测只接受一个字符。");
                }
                Ok(
                    json!({"trigger":trigger,"detect_mode":if single{"char"}else{"word"},"content":content,"enabled":enabled}),
                )
            }
            FormKind::Program => {
                let path = value(2).trim().to_owned();
                let name = value(0).trim().to_owned();
                let title = value(3).trim().to_owned();
                if name.is_empty() && path.is_empty() && title.is_empty() {
                    return Err("请选择程序或填写程序文件名。");
                }
                let copy_only = SendMessageW(GetDlgItem(window, COPY_ONLY as i32), BM_GETCHECK, 0, 0) == 1;
                Ok(
                    json!({"process_name":name,"path":path,"display_name":value(1).trim(),"window_title":title,"enabled":enabled,"copy_only":copy_only}),
                )
            }
            FormKind::Picker => {
                let index =
                    SendMessageW(GetDlgItem(window, PROGRAMS as i32), LB_GETCURSEL, 0, 0) as usize;
                self.filtered
                    .get(index)
                    .and_then(|&i| self.apps.get(i))
                    .map(Program::item)
                    .ok_or("请选择一个程序。")
            }
        }
    }
}
pub unsafe fn initialize() {
    class(w!("CodePointRustForm"), Some(proc), IDC_ARROW);
}
pub unsafe fn record(owner: HWND, current: &str) -> Option<String> {
    crate::with_hotkeys_released(|| show(owner, FormKind::Hotkey, "设置全局热键", &json!(current)))
        .and_then(|v| v.as_str().map(str::to_owned))
}
pub unsafe fn show(owner: HWND, kind: FormKind, title: &str, value: &Value) -> Option<Value> {
    if FORM.with_borrow(|f| f.is_some()) {
        return None;
    }
    let (width, height) = match kind {
        FormKind::Hotkey => (420, 224),
        FormKind::Rule => (420, 302),
        FormKind::Snippet => (532, 509),
        FormKind::Program => (524, 362),
        FormKind::Picker => (610, 570),
    };
    let h = CreateWindowExW(
        WS_EX_DLGMODALFRAME | WS_EX_CONTROLPARENT,
        w!("CodePointRustForm"),
        wide(title).as_ptr(),
        WS_POPUP | WS_CLIPCHILDREN,
        0,
        0,
        width,
        height,
        owner,
        null_mut(),
        instance(),
        null(),
    );
    if h.is_null() {
        return None;
    }
    let scale = dpi(h);
    let dims = |v| v * scale / 96;
    let mut bounds = rect(0, 0, dims(width), dims(height));
    AdjustWindowRectEx(
        &mut bounds,
        GetWindowLongW(h, GWL_STYLE) as u32,
        0,
        GetWindowLongW(h, GWL_EXSTYLE) as u32,
    );
    center(h, bounds.right - bounds.left, bounds.bottom - bounds.top);
    let mut f = Form {
        kind,
        title: title.into(),
        controls: Vec::new(),
        heading: font(23, 700, w!("Microsoft YaHei UI"), scale),
        body: font(15, 400, w!("Microsoft YaHei UI"), scale),
        small: font(13, 500, w!("Microsoft YaHei UI"), scale),
        brush: CreateSolidBrush(WHITE),
        search_brush: CreateSolidBrush(PAPER),
        strong: font(15, 700, w!("Microsoft YaHei UI"), scale),
        glyph: font(15, 400, GLYPHS, scale),
        picker_icons: HashMap::new(),
        icon_receiver: None,
        scale,
        done: false,
        result: None,
        recorded: None,
        warning: String::new(),
        apps: Vec::new(),
        filtered: Vec::new(),
    };
    for (i, (_, x, y, w, ht)) in fields(kind).iter().enumerate() {
        let keys: &[&str] = match kind {
            FormKind::Rule => &["fullwidth", "halfwidth"],
            FormKind::Snippet => &["trigger", "detect_mode", "content"],
            _ => &["process_name", "display_name", "path", "window_title"],
        };
        let initial = value[keys[i]].as_str().unwrap_or("");
        if kind == FormKind::Snippet && i == 1 {
            let select = f.control(
                h,
                w!("COMBOBOX"),
                101,
                CBS_DROPDOWNLIST as u32,
                "",
                (*x, *y, *w, 124),
            );
            for label in ["整词检测", "单字符"] {
                SendMessageW(select, CB_ADDSTRING, 0, wide(label).as_ptr() as isize);
            }
            SendMessageW(select, CB_SETCURSEL, usize::from(initial == "char"), 0);
        } else {
            let styles = if kind == FormKind::Snippet && i == 2 {
                WS_VSCROLL | (ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32
            } else {
                ES_AUTOHSCROLL as u32
            };
            let field = f.control(
                h,
                w!("EDIT"),
                100 + i,
                styles,
                "",
                (*x + 3, *y + 5, *w - 6, *ht - 9),
            );
            SendMessageW(field, 0xd3, 3, 8 | (8 << 16));
            set(field, initial);
        }
    }
    match kind {
        FormKind::Hotkey => {
            let capture = f.control(
                h,
                w!("EDIT"),
                CAPTURED,
                ES_READONLY as u32,
                "",
                (32, 106, 350, 25),
            );
            SendMessageW(capture, 0xd3, 3, 8 | (8 << 16));
            let current = value.as_str().unwrap_or("");
            set(
                capture,
                if current.is_empty() {
                    "等待录制…"
                } else {
                    current
                },
            );
        }
        FormKind::Picker => {
            f.apps = programs();
            let query = f.control(
                h,
                w!("EDIT"),
                SEARCH,
                ES_AUTOHSCROLL as u32,
                "",
                (54, 83, 520, 25),
            );
            SendMessageW(query, 0xd3, 3, 3 | (5 << 16));
            SendMessageW(query, 0x1501, 0, w!("搜索名称、窗口标题或路径") as isize);
            let list = f.control(
                h,
                w!("LISTBOX"),
                PROGRAMS,
                WS_VSCROLL
                    | (LBS_NOTIFY | LBS_NOINTEGRALHEIGHT | LBS_OWNERDRAWFIXED | LBS_HASSTRINGS)
                        as u32,
                "",
                (24, 124, 564, 379),
            );
            SendMessageW(list, LB_SETITEMHEIGHT, 0, f.d(62) as isize);
            f.filter_programs(h);
            f.icon_receiver = Some(load_icons(f.apps.clone()));
            SetTimer(h, 5, 24, None);
        }

        _ => {
            let y = match kind {
                FormKind::Rule => 200,
                FormKind::Snippet => 422,
                _ => 264,
            };
            let check = f.control(
                h,
                w!("BUTTON"),
                ENABLED,
                BS_AUTOCHECKBOX as u32,
                "启用此条目",
                (27, y, 170, 26),
            );
            SendMessageW(
                check,
                BM_SETCHECK,
                usize::from(value["enabled"].as_bool().unwrap_or(true)),
                0,
            );
            if kind == FormKind::Snippet {
                for (i, (label, _)) in VARIABLES.iter().enumerate() {
                    f.control(
                        h,
                        w!("BUTTON"),
                        200 + i,
                        BS_PUSHBUTTON as u32,
                        label,
                        (27 + (i % 6) as i32 * 80, 353 + (i / 6) as i32 * 31, 72, 27),
                    );
                }
            }
            if kind == FormKind::Program {
                let copy = f.control(
                    h,
                    w!("BUTTON"),
                    COPY_ONLY,
                    BS_AUTOCHECKBOX as u32,
                    "仅复制（不模拟按键）",
                    (199, y, 290, 26),
                );
                SendMessageW(copy, BM_SETCHECK, usize::from(value["copy_only"] == true), 0);
                f.control(
                    h,
                    w!("BUTTON"),
                    BROWSE,
                    BS_PUSHBUTTON as u32,
                    "浏览…",
                    (421, 133, 75, 32),
                );
            }
        }
    }
    let initial = f.controls.first().copied().unwrap_or(h);
    f.control(
        h,
        w!("BUTTON"),
        CANCEL,
        BS_PUSHBUTTON as u32,
        "取消",
        (width - 208, height - 52, 81, 33),
    );
    f.control(
        h,
        w!("BUTTON"),
        OK,
        BS_DEFPUSHBUTTON as u32,
        if kind == FormKind::Picker {
            "确认"
        } else {
            "确认"
        },
        (width - 116, height - 52, 89, 33),
    );
    FORM.replace(Some(f));
    EnableWindow(owner, 0);
    foreground(h);
    SetFocus(initial);
    if kind != FormKind::Picker {
        SendMessageW(initial, 0xb1, 0, -1);
    }
    let mut message: MSG = zeroed();
    let mut quit = None;
    while FORM.with_borrow(|s| s.as_ref().is_some_and(|f| !f.done)) {
        let status = GetMessageW(&mut message, null_mut(), 0, 0);
        if status <= 0 {
            if status == 0 {
                quit = Some(message.wParam as i32);
            }
            break;
        }
        if message.hwnd == h || IsChild(h, message.hwnd) != 0 {
            let key = message.wParam as u16;
            if matches!(message.message, WM_KEYDOWN | WM_SYSKEYDOWN) {
                let modified = [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN]
                    .into_iter()
                    .any(|key| key_down(key) || GetKeyState(key as i32) < 0);
                let capture =
                    kind == FormKind::Hotkey && message.hwnd == GetDlgItem(h, CAPTURED as i32);
                if key == VK_ESCAPE && !modified {
                    complete(h, false);
                    continue;
                }
                if capture && (modified || (VK_F1..=VK_F24).contains(&key)) {
                    if let Some(chord) = input::recorded_hotkey(key) {
                        FORM.with_borrow_mut(|s| {
                            if let Some(f) = s {
                                f.recorded = Some(chord.clone());
                                f.warning.clear();
                            }
                        });
                        set(message.hwnd, &chord);
                        InvalidateRect(h, null(), 0);
                    }
                    continue;
                }
                if capture && key != VK_RETURN && key != VK_TAB {
                    continue;
                }
                if key == VK_RETURN
                    && (message.hwnd != GetDlgItem(h, 102)
                        || kind != FormKind::Snippet
                        || key_down(VK_CONTROL))
                {
                    if message.hwnd != GetDlgItem(h, CANCEL as i32) {
                        complete(h, true);
                    } else {
                        complete(h, false);
                    }
                    continue;
                }
            }
            if (message.message == WM_KEYDOWN && message.wParam == VK_TAB as usize)
                && IsDialogMessageW(h, &message) != 0
            {
                continue;
            }
        }
        TranslateMessage(&message);
        DispatchMessageW(&message);
    }
    EnableWindow(owner, 1);
    let result = FORM.take().and_then(|mut f| f.result.take());
    DestroyWindow(h);
    foreground(owner);
    if let Some(code) = quit {
        PostQuitMessage(code);
    }
    result
}
unsafe fn complete(h: HWND, ok: bool) {
    FORM.with_borrow_mut(|s| {
        if let Some(f) = s {
            if ok {
                match f.collect(h) {
                    Ok(result) => {
                        f.result = Some(result);
                        f.done = true;
                    }
                    Err(e) => f.warning = e.into(),
                }
            } else {
                f.done = true;
            }
        }
    });
    InvalidateRect(h, null(), 0);
}
unsafe fn browse_exe(h: HWND) -> Option<String> {
    let mut dest = vec![0u16; 32768];
    let mut spec: OPENFILENAMEW = zeroed();
    spec.lStructSize = size_of::<OPENFILENAMEW>() as u32;
    spec.hwndOwner = h;
    spec.lpstrFilter = w!("应用程序 (*.exe)\0*.exe\0所有文件\0*.*\0\0");
    spec.lpstrFile = dest.as_mut_ptr();
    spec.nMaxFile = dest.len() as u32;
    spec.Flags = OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR;
    if GetOpenFileNameW(&mut spec) == 0 {
        return None;
    }
    Some(String::from_utf16_lossy(
        &dest[..dest.iter().position(|&x| x == 0)?],
    ))
}
unsafe fn picker_draw(draw: &DRAWITEMSTRUCT) {
    if draw.CtlID != PROGRAMS as u32 {
        return;
    }
    fill(draw.hDC, draw.rcItem, WHITE);
    FORM.with(|state| {
        let Ok(state) = state.try_borrow() else {
            return;
        };
        let Some(f) = state.as_ref() else {
            return;
        };
        let Some(app) = f
            .filtered
            .get(draw.itemID as usize)
            .and_then(|&i| f.apps.get(i))
        else {
            return;
        };
        let r = draw.rcItem;
        let dc = draw.hDC;
        let d = |v| f.d(v);
        let selected = draw.itemState & (ODS_SELECTED | ODS_FOCUS) as u32 != 0;
        let bg = if selected { rgb(235, 242, 255) } else { WHITE };
        let edge = if selected { rgb(137, 169, 249) } else { LINE };
        round(
            dc,
            rect(
                r.left,
                r.top + d(3),
                r.right - r.left - d(6),
                r.bottom - r.top - d(7),
            ),
            bg,
            edge,
            d(13),
        );
        let logo = rect(r.left + d(13), r.top + d(16), d(27), d(27));
        if let Some(icon) = f.picker_icons.get(&app.path) {
            DrawIconEx(
                dc,
                logo.left,
                logo.top,
                icon.0 as HICON,
                d(27),
                d(27),
                0,
                null_mut(),
                DI_NORMAL,
            );
        } else {
            round(dc, logo, SKY, SKY, d(8));
            let first = app
                .display()
                .chars()
                .next()
                .unwrap_or('?')
                .to_uppercase()
                .to_string();
            label(
                dc,
                logo,
                &first,
                f.strong,
                BLUE,
                DT_SINGLELINE | DT_CENTER | DT_VCENTER,
            );
        }
        let x = r.left + d(55);
        let span = r.right - x - d(19);
        label(
            dc,
            rect(x, r.top + d(9), span, d(25)),
            app.display(),
            f.strong,
            INK,
            DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
        );
        label(
            dc,
            rect(x, r.top + d(32), span, d(22)),
            &app.path,
            f.small,
            MUTED,
            DT_SINGLELINE | DT_VCENTER | DT_PATH_ELLIPSIS,
        );
    });
}
unsafe extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_DRAWITEM if lp != 0 => {
            picker_draw(&*(lp as *const DRAWITEMSTRUCT));
            1
        }
        WM_TIMER if wp == 5 => {
            FORM.with_borrow_mut(|s| {
                if let Some(f) = s.as_mut() {
                    if let Some(receiver) = &f.icon_receiver {
                        let mut changed = false;
                        loop {
                            match receiver.try_recv() {
                                Ok((path, icon)) => {
                                    f.picker_icons.insert(path, icon);
                                    changed = true;
                                }
                                Err(mpsc::TryRecvError::Empty) => break,
                                Err(mpsc::TryRecvError::Disconnected) => {
                                    KillTimer(h, 5);
                                    break;
                                }
                            }
                        }
                        if changed {
                            InvalidateRect(GetDlgItem(h, PROGRAMS as i32), null(), 0);
                        }
                    }
                }
            });
            0
        }
        WM_NCHITTEST => {
            let (x, y) = point(lp);
            let mut p = POINT { x, y };
            ScreenToClient(h, &mut p);
            let mut r: RECT = zeroed();
            GetClientRect(h, &mut r);
            if p.y < 45 * dpi(h) / 96 && p.x < r.right - 45 * dpi(h) / 96 {
                HTCAPTION as isize
            } else {
                HTCLIENT as isize
            }
        }
        WM_LBUTTONUP => {
            let (x, y) = point(lp);
            let mut r: RECT = zeroed();
            GetClientRect(h, &mut r);
            if x >= r.right - 46 * dpi(h) / 96 && y < 46 * dpi(h) / 96 {
                complete(h, false);
            }
            0
        }
        WM_CLOSE => {
            complete(h, false);
            0
        }
        WM_COMMAND => {
            let (id, code) = (wp & 0xffff, wp >> 16 & 0xffff);
            match (id, code) {
                (OK, 0) | (PROGRAMS, 2) => complete(h, true),
                (CANCEL, 0) => complete(h, false),
                (SEARCH, 0x300) | (REFRESH, 0) => {
                    FORM.with(|s| {
                        if let Ok(mut s) = s.try_borrow_mut() {
                            if let Some(f) = s.as_mut() {
                                if id == REFRESH {
                                    f.apps = programs();
                                }
                                f.filter_programs(h);
                            }
                        }
                    });
                }
                (BROWSE, 0) => {
                    if let Some(path) = browse_exe(h) {
                        set(GetDlgItem(h, 102), &path);
                        let filename = path.rsplit('\\').next().unwrap_or("");
                        set(GetDlgItem(h, 100), filename);
                        let label = GetDlgItem(h, 101);
                        if text(label).is_empty() {
                            set(label, filename.strip_suffix(".exe").unwrap_or(filename));
                        }
                    }
                }
                (200..=210, 0) => {
                    let editor = GetDlgItem(h, 102);
                    let token = format!("${{{}}}", VARIABLES[id - 200].1);
                    SendMessageW(editor, 0xc2, 1, wide(&token).as_ptr() as isize);
                    SetFocus(editor);
                }
                _ => {}
            }
            0
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            let search = msg == WM_CTLCOLOREDIT && lp as HWND == GetDlgItem(h, SEARCH as i32);
            SetBkColor(wp as HDC, if search { PAPER } else { WHITE });
            SetTextColor(wp as HDC, INK);
            FORM.with(|s| {
                s.try_borrow()
                    .ok()
                    .and_then(|s| {
                        s.as_ref().map(|f| {
                            if search {
                                f.search_brush as isize
                            } else {
                                f.brush as isize
                            }
                        })
                    })
                    .unwrap_or_else(|| GetStockObject(WHITE_BRUSH) as isize)
            })
        }
        WM_PAINT => {
            paint(h, |dc, r| {
                fill(dc, r, WHITE);
                FORM.with_borrow(|s| {
                    if let Some(f) = s {
                        round(
                            dc,
                            r,
                            if f.kind == FormKind::Picker {
                                WHITE
                            } else {
                                PAPER
                            },
                            LINE,
                            2,
                        );
                        let client_w = r.right * 96 / f.scale;
                        let client_h = r.bottom * 96 / f.scale;
                        label(
                            dc,
                            f.pos(client_w - 47, 3, 39, 39),
                            "×",
                            f.heading,
                            MUTED,
                            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                        );
                        label(
                            dc,
                            f.pos(27, 12, client_w - 54, 40),
                            &f.title,
                            f.heading,
                            INK,
                            DT_SINGLELINE | DT_VCENTER,
                        );
                        for (name, x, y, w, ht) in fields(f.kind) {
                            label(
                                dc,
                                f.pos(*x, *y - 21, *w, 20),
                                name,
                                f.small,
                                MUTED,
                                DT_SINGLELINE | DT_VCENTER,
                            );
                            round(dc, f.pos(*x, *y, *w, *ht), WHITE, LINE, f.d(12));
                        }
                        match f.kind {
                            FormKind::Hotkey => {
                                label(
                                    dc,
                                    f.pos(27, 64, 370, 25),
                                    "直接按下组合键，再点确认",
                                    f.body,
                                    MUTED,
                                    DT_SINGLELINE | DT_VCENTER,
                                );
                                round(dc, f.pos(27, 97, 366, 44), WHITE, LINE, f.d(13));
                            }
                            FormKind::Picker => {
                                label(
                                    dc,
                                    f.pos(25, 46, 340, 25),
                                    "搜索并选择要添加的程序",
                                    f.small,
                                    INK,
                                    DT_SINGLELINE | DT_VCENTER,
                                );
                                label(
                                    dc,
                                    f.pos(423, 45, 161, 25),
                                    &format!("共 {} 个程序", f.filtered.len()),
                                    f.small,
                                    MUTED,
                                    DT_SINGLELINE | DT_RIGHT | DT_VCENTER,
                                );
                                round(dc, f.pos(24, 77, 564, 36), PAPER, PAPER, f.d(9));
                                label(
                                    dc,
                                    f.pos(35, 77, 18, 36),
                                    "\u{e721}",
                                    f.glyph,
                                    MUTED,
                                    DT_SINGLELINE | DT_VCENTER,
                                );
                                if f.filtered.is_empty() {
                                    label(
                                        dc,
                                        f.pos(24, 510, 310, 30),
                                        "没有找到匹配的程序",
                                        f.small,
                                        MUTED,
                                        DT_SINGLELINE | DT_VCENTER,
                                    );
                                }
                            }
                            FormKind::Snippet => {
                                label(
                                    dc,
                                    f.pos(27, 329, 160, 23),
                                    "插入变量",
                                    f.small,
                                    MUTED,
                                    DT_VCENTER | DT_SINGLELINE,
                                );
                            }
                            _ => {}
                        }
                        label(
                            dc,
                            f.pos(27, client_h - 77, client_w - 54, 21),
                            &f.warning,
                            f.small,
                            rgb(185, 46, 71),
                            DT_SINGLELINE | DT_VCENTER,
                        );
                    }
                });
            });
            0
        }
        _ => DefWindowProcW(h, msg, wp, lp),
    }
}
