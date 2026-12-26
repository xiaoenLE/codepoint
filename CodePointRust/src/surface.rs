use crate::{clipboard::Entry, input::Focus, screenshot::Picture, win::*};
use std::{
    cell::RefCell,
    mem::zeroed,
    ptr::{null, null_mut},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        UI::{
            Input::KeyboardAndMouse::*,
            Shell::{DefSubclassProc, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    },
};

pub unsafe fn initialize() {
    class(w!("CodePointRustHistory"), Some(history_proc), IDC_ARROW);
    class(w!("CodePointRustPrompt"), Some(prompt_proc), IDC_ARROW);
}
unsafe fn popup(name: *const u16, title: &str, width: i32, height: i32, owner: HWND) -> HWND {
    let hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
        name,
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
    if !hwnd.is_null() {
        let d = dpi(hwnd);
        center(hwnd, width * d / 96, height * d / 96);
    }
    hwnd
}
struct Fonts {
    body: HFONT,
    title: HFONT,
    small: HFONT,
    brush: HBRUSH,
}
impl Fonts {
    unsafe fn new(hwnd: HWND) -> Self {
        let d = dpi(hwnd);
        Self {
            body: font(15, 400, w!("Microsoft YaHei UI"), d),
            title: font(21, 700, w!("Microsoft YaHei UI"), d),
            small: font(13, 500, w!("Microsoft YaHei UI"), d),
            brush: CreateSolidBrush(WHITE),
        }
    }
    unsafe fn ink(&self, dc: HDC) -> LRESULT {
        SetBkColor(dc, WHITE);
        SetTextColor(dc, INK);
        self.brush as isize
    }
}
impl Drop for Fonts {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.body);
            DeleteObject(self.title);
            DeleteObject(self.small);
            DeleteObject(self.brush);
        }
    }
}
unsafe fn edit(hwnd: HWND, id: usize, area: RECT, f: &Fonts, multiline: bool) -> HWND {
    let style = if multiline {
        (ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32 | WS_VSCROLL
    } else {
        ES_AUTOHSCROLL as u32
    };
    let control = child(hwnd, w!("EDIT"), id, WS_TABSTOP | style, "");
    SendMessageW(control, WM_SETFONT, f.body as usize, 0);
    SendMessageW(control, 0xd3, 3, 8 | (8 << 16)); // EM_SETMARGINS
    place(control, area);
    control
}
unsafe fn caption(hwnd: HWND, lp: LPARAM, close_width: i32) -> LRESULT {
    let (x, y) = point(lp);
    let mut p = POINT { x, y };
    ScreenToClient(hwnd, &mut p);
    let mut r = rect(0, 0, 0, 0);
    GetClientRect(hwnd, &mut r);
    let d = dpi(hwnd);
    if p.y < 48 * d / 96 && p.x < r.right - close_width * d / 96 {
        HTCAPTION as isize
    } else {
        HTCLIENT as isize
    }
}
struct History {
    hwnd: HWND,
    search: HWND,
    normalize: HWND,
    converted: Option<Entry>,
    preview: HWND,
    list: HWND,
    fonts: Fonts,
    all: Vec<Entry>,
    filtered: Vec<usize>,
    origin: Focus,
    image: Option<Picture>,
    category: usize,
}
thread_local! { static HISTORY:RefCell<Option<History>>=const{RefCell::new(None)}; }
fn history_rows(
    entries: &[Entry],
    category: usize,
    query: &str,
    previous: Option<&Entry>,
) -> (Vec<usize>, Option<usize>) {
    let mut filtered = Vec::new();
    let mut retained = None;
    for (index, entry) in entries.iter().enumerate() {
        if category != 0 && entry.label() != ["全部", "文本", "图片", "文件"][category] {
            continue;
        }
        if !query.is_empty()
            && !entry.label().contains(query)
            && !entry.preview().to_lowercase().contains(query)
        {
            continue;
        }
        if previous == Some(entry) {
            retained = Some(filtered.len());
        }
        filtered.push(index);
    }
    (filtered, retained)
}

#[cfg(test)]
mod history_tests {
    use super::*;

    #[test]
    fn live_updates_keep_query_category_and_selected_entry() {
        let selected = Entry::text("old CODE");
        let mut entries = vec![selected.clone()];
        let rows = |entries: &[Entry]| history_rows(entries, 1, "code", Some(&selected));
        crate::clipboard::push(&mut entries, Entry::text("code two"));
        crate::clipboard::push(&mut entries, Entry::text("unrelated"));
        assert_eq!(rows(&entries), (vec![1, 2], Some(1)));
        crate::clipboard::push(&mut entries, selected.clone());
        assert_eq!(rows(&entries), (vec![0, 2], Some(0)));
        assert_eq!(
            history_rows(&entries, 2, "", Some(&selected)),
            (vec![], None)
        );
        entries.remove(0);
        assert_eq!(rows(&entries), (vec![1], None));
    }
}

impl History {
    unsafe fn selected(&self) -> Option<&Entry> {
        self.filtered
            .get(SendMessageW(self.list, LB_GETCURSEL, 0, 0) as usize)
            .and_then(|i| self.all.get(*i))
    }
    unsafe fn output(&self) -> Option<&Entry> {
        self.converted.as_ref().or_else(|| self.selected())
    }
    unsafe fn refresh(&mut self, previous: Option<&Entry>) {
        let query = text(self.search).trim().to_lowercase();
        let (filtered, retained) = history_rows(&self.all, self.category, &query, previous);
        self.filtered = filtered;
        let showing_latest = SendMessageW(self.list, LB_GETTOPINDEX, 0, 0) == 0;
        SendMessageW(self.list, LB_RESETCONTENT, 0, 0);
        for index in &self.filtered {
            let entry = &self.all[*index];
            let sample = entry.sample();
            let line = format!("  {}  ·  {}", entry.label(), sample);
            SendMessageW(self.list, LB_ADDSTRING, 0, wide(&line).as_ptr() as isize);
        }
        if !self.filtered.is_empty() {
            SendMessageW(self.list, LB_SETCURSEL, retained.unwrap_or(0), 0);
            if showing_latest {
                SendMessageW(self.list, LB_SETTOPINDEX, 0, 0);
            }
        }
        if retained.is_none() {
            self.select();
        } else {
            // Keep the preview's selection/scroll position and any converted text.
            InvalidateRect(self.hwnd, null(), 0);
        }
        InvalidateRect(self.list, null(), 0);
    }
    unsafe fn select(&mut self) {
        let item = self.selected().cloned();
        let text_selected = item.as_ref().is_some_and(Entry::is_text);
        ShowWindow(
            self.normalize,
            if text_selected { SW_SHOWNA } else { SW_HIDE },
        );
        self.converted = None;
        if let Some(item) = item {
            self.image = Picture::from_entry(&item);
            if self.image.is_none() {
                let mut preview = item.preview();
                if text_selected && SendMessageW(self.normalize, BM_GETCHECK, 0, 0) == 1 {
                    if let Some(value) =
                        crate::with_settings(|s| crate::input::normalize(s, &preview))
                    {
                        if value != preview {
                            self.converted = Some(Entry::text(&value));
                            preview = value;
                        }
                    }
                }
                set(self.preview, &preview);
            }
        } else {
            self.image = None;
            set(self.preview, "");
        }
        ShowWindow(
            self.preview,
            if self.image.is_some() {
                SW_HIDE
            } else {
                SW_SHOWNA
            },
        );
        InvalidateRect(self.hwnd, null(), 0);
    }
}
pub unsafe fn sync_history() {
    HISTORY.with_borrow_mut(|state| {
        if let Some(history) = state {
            let selected = history.selected().cloned();
            let Some(entries) = crate::with_app(|app| app.history.clone()) else {
                return;
            };
            history.all = entries;
            history.refresh(selected.as_ref());
        }
    });
}

pub unsafe fn show_history(entries: Vec<Entry>, origin: Focus) {
    hide_history();
    let hwnd = popup(
        w!("CodePointRustHistory"),
        "剪贴板历史",
        782,
        495,
        null_mut(),
    );
    if hwnd.is_null() {
        return;
    }
    let f = Fonts::new(hwnd);
    let d = dpi(hwnd);
    let s = |v| v * d / 96;
    let search = edit(hwnd, 90, rect(s(27), s(72), s(274), s(28)), &f, false);
    SendMessageW(search, 0x1501, 1, w!("搜索文本、图片或文件") as isize); // EM_SETCUEBANNER
    let list = child(
        hwnd,
        w!("LISTBOX"),
        91,
        WS_TABSTOP
            | WS_VSCROLL
            | (LBS_NOTIFY | LBS_NOINTEGRALHEIGHT | LBS_OWNERDRAWFIXED | LBS_HASSTRINGS) as u32,
        "",
    );
    SendMessageW(list, WM_SETFONT, f.body as usize, 0);
    SendMessageW(list, LB_SETITEMHEIGHT, 0, s(45) as isize);
    place(list, rect(s(26), s(157), s(276), s(271)));
    let preview = edit(hwnd, 92, rect(s(345), s(128), s(405), s(295)), &f, true);
    SendMessageW(preview, 0xcf, 1, 0);
    let normalize = child(
        hwnd,
        w!("BUTTON"),
        93,
        WS_TABSTOP | BS_AUTOCHECKBOX as u32,
        "转半角",
    );
    SendMessageW(normalize, WM_SETFONT, f.body as usize, 0);
    skin(normalize, ButtonSkin::Checkbox);
    place(normalize, rect(s(656), s(76), s(96), s(32)));
    for control in [search, list, preview, normalize] {
        SetWindowSubclass(control, Some(history_keys), 1, hwnd as usize);
    }
    HISTORY.replace(Some(History {
        hwnd,
        search,
        normalize,
        converted: None,
        preview,
        list,
        fonts: f,
        all: entries,
        filtered: Vec::new(),
        origin,
        image: None,
        category: 0,
    }));
    HISTORY.with_borrow_mut(|h| {
        if let Some(h) = h {
            h.refresh(None);
        }
    });
    foreground(hwnd);
    SetFocus(search);
}
unsafe extern "system" fn history_keys(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    parent: usize,
) -> LRESULT {
    if msg == WM_KEYDOWN {
        let parent = crate::win::hwnd(parent);
        if wp == VK_ESCAPE as usize {
            PostMessageW(parent, WM_CLOSE, 0, 0);
            return 0;
        }
        if wp == VK_F2 as usize {
            let can_convert = HISTORY.with_borrow(|state| {
                state
                    .as_ref()
                    .and_then(|h| h.selected())
                    .is_some_and(Entry::is_text)
            });
            if can_convert && lp & (1 << 30) == 0 {
                SendMessageW(GetDlgItem(parent, 93), BM_CLICK, 0, 0);
            }
            return 0;
        }
        if wp == VK_RETURN as usize {
            PostMessageW(parent, WM_APP + 21, 0, 0);
            return 0;
        }
        if wp == VK_DELETE as usize
            && HISTORY.with_borrow(|h| h.as_ref().is_some_and(|h| h.list == hwnd))
        {
            PostMessageW(parent, WM_APP + 22, 0, 0);
            return 0;
        }
        if wp == VK_DOWN as usize {
            if let Some(list) =
                HISTORY.with_borrow(|h| h.as_ref().filter(|h| h.search == hwnd).map(|h| h.list))
            {
                SetFocus(list);
                return 0;
            }
        }
    }
    if msg == WM_CHAR && matches!(wp, 13 | 27) {
        return 0;
    }
    DefSubclassProc(hwnd, msg, wp, lp)
}
pub unsafe fn hide_history() {
    let hwnd = HISTORY.with_borrow(|p| p.as_ref().map(|p| p.hwnd));
    if let Some(hwnd) = hwnd {
        DestroyWindow(hwnd);
    }
}
unsafe fn select_history() {
    let item = HISTORY.with_borrow(|h| {
        h.as_ref()
            .and_then(|h| h.output().map(|e| (e.clone(), h.origin)))
    });
    if let Some((entry, origin)) = item {
        hide_history();
        crate::paste_history(entry, origin);
    }
}
unsafe fn remove_history() {
    let Some(entry) = HISTORY.with_borrow(|s| s.as_ref().and_then(|h| h.selected()).cloned())
    else {
        return;
    };
    crate::remove_history_entry(&entry);
    sync_history();
}
unsafe fn draw_history_item(draw: &windows_sys::Win32::UI::Controls::DRAWITEMSTRUCT) {
    if draw.CtlID != 91 {
        return;
    }
    fill(draw.hDC, draw.rcItem, WHITE);
    HISTORY.with(|state| {
        let Ok(state) = state.try_borrow() else {
            return;
        };
        let Some(h) = state.as_ref() else {
            return;
        };
        let Some(entry) = h
            .filtered
            .get(draw.itemID as usize)
            .and_then(|i| h.all.get(*i))
        else {
            return;
        };
        let scale = dpi(h.hwnd);
        let s = |v| v * scale / 96;
        let r = draw.rcItem;
        let focused = draw.itemState & windows_sys::Win32::UI::Controls::ODS_SELECTED as u32 != 0;
        if focused {
            let selected = rect(
                r.left + s(1),
                r.top + s(2),
                r.right - r.left - s(5),
                r.bottom - r.top - s(4),
            );
            round(draw.hDC, selected, SKY, SKY, s(12));
        }
        let badge = rect(r.left + s(10), r.top + s(10), s(44), s(25));
        round(
            draw.hDC,
            badge,
            if focused { WHITE } else { PAPER },
            if focused { WHITE } else { PAPER },
            s(9),
        );
        label(
            draw.hDC,
            badge,
            &entry.label(),
            h.fonts.small,
            if focused { BLUE } else { MUTED },
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
        let mut buf = [0u16; 128];
        let length = SendMessageW(
            h.list,
            LB_GETTEXT,
            draw.itemID as usize,
            buf.as_mut_ptr() as isize,
        );
        if length >= 0 {
            let line = String::from_utf16_lossy(&buf[..length as usize]);
            let text = line.split_once("· ").map_or(line.as_str(), |(_, v)| v);
            label(
                draw.hDC,
                rect(
                    r.left + s(64),
                    r.top,
                    r.right - r.left - s(77),
                    r.bottom - r.top,
                ),
                text,
                h.fonts.body,
                INK,
                DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
            );
        }
    });
}

unsafe extern "system" fn history_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => caption(hwnd, lp, 54),
        WM_DRAWITEM => {
            draw_history_item(&*(lp as *const windows_sys::Win32::UI::Controls::DRAWITEMSTRUCT));
            1
        }
        WM_ERASEBKGND => 1,
        WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC | WM_CTLCOLORLISTBOX => HISTORY.with(|state| {
            state
                .try_borrow()
                .ok()
                .and_then(|h| h.as_ref().map(|h| h.fonts.ink(wp as HDC)))
                .unwrap_or_else(|| GetStockObject(WHITE_BRUSH) as isize)
        }),
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            HISTORY.replace(None);
            0
        }
        m if m == WM_APP + 22 => {
            remove_history();
            0
        }
        m if m == WM_APP + 21 => {
            select_history();
            0
        }
        WM_COMMAND => {
            match (wp & 0xffff, (wp >> 16) & 0xffff) {
                (90, 0x300) => {
                    let _ = HISTORY.try_with(|h| {
                        if let Ok(mut h) = h.try_borrow_mut() {
                            if let Some(h) = h.as_mut() {
                                h.refresh(None);
                            }
                        }
                    });
                }
                (91, 1) | (93, 0) => HISTORY.with_borrow_mut(|h| {
                    if let Some(h) = h {
                        h.select();
                    }
                }),
                (91, 2) => select_history(),
                _ => {}
            };
            0
        }
        WM_LBUTTONUP => {
            let (x, y) = point(lp);
            let d = dpi(hwnd);
            let (x, y) = (x * 96 / d, y * 96 / d);
            if x > 730 && y < 55 {
                DestroyWindow(hwnd);
            }
            if (28..288).contains(&x) && (116..150).contains(&y) {
                HISTORY.with_borrow_mut(|s| {
                    if let Some(h) = s {
                        h.category = ((x - 28) / 65) as usize;
                        h.refresh(None);
                    }
                });
            }
            if (563..643).contains(&x) && (441..486).contains(&y) {
                remove_history();
            }
            if (652..=760).contains(&x) && (440..487).contains(&y) {
                select_history();
            }
            0
        }
        WM_PAINT => {
            paint(hwnd, |dc, r| {
                HISTORY.with_borrow(|h| {
                    let Some(h) = h else {
                        return;
                    };
                    let scale = dpi(hwnd);
                    let d = |v| v * scale / 96;
                    fill(dc, r, PAPER);
                    label(
                        dc,
                        rect(d(22), 0, d(450), d(58)),
                        "剪贴板历史",
                        h.fonts.title,
                        INK,
                        DT_VCENTER | DT_SINGLELINE,
                    );
                    label(
                        dc,
                        rect(r.right - d(45), 0, d(34), d(54)),
                        "×",
                        h.fonts.title,
                        MUTED,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                    );
                    round(dc, rect(d(20), d(63), d(287), d(45)), WHITE, LINE, d(13));
                    round(dc, rect(d(20), d(117), d(287), d(319)), WHITE, LINE, d(16));
                    round(dc, rect(d(330), d(63), d(437), d(373)), WHITE, LINE, d(16));
                    for (i, name) in ["全部", "文本", "图片", "文件"].iter().enumerate() {
                        let tab = rect(d(28 + i as i32 * 65), d(121), d(62), d(27));
                        if i == h.category {
                            round(dc, tab, SKY, SKY, d(10));
                        }
                        label(
                            dc,
                            tab,
                            name,
                            h.fonts.small,
                            if i == h.category { BLUE } else { MUTED },
                            DT_CENTER | DT_SINGLELINE | DT_VCENTER,
                        );
                    }
                    let del = rect(d(563), d(444), d(80), d(36));
                    round(dc, del, WHITE, LINE, d(13));
                    label(
                        dc,
                        del,
                        "删除",
                        h.fonts.body,
                        INK,
                        DT_CENTER | DT_SINGLELINE | DT_VCENTER,
                    );
                    label(
                        dc,
                        rect(d(347), d(76), d(180), d(32)),
                        if h.filtered.is_empty() {
                            "暂无条目"
                        } else {
                            "内容预览"
                        },
                        h.fonts.body,
                        INK,
                        DT_VCENTER | DT_SINGLELINE,
                    );
                    label(
                        dc,
                        rect(d(21), d(445), d(430), d(39)),
                        &format!(
                            "{} 条记录   ·   双击或按 Enter {}{}",
                            h.filtered.len(),
                            if h.origin.window == 0 {
                                "复制"
                            } else {
                                "粘贴"
                            },
                            if h.selected().is_some_and(Entry::is_text) {
                                "   ·   F2 转半角"
                            } else {
                                ""
                            }
                        ),
                        h.fonts.small,
                        MUTED,
                        DT_VCENTER | DT_SINGLELINE,
                    );
                    let button = rect(d(652), d(444), d(115), d(36));
                    round(dc, button, BLUE, BLUE, d(13));
                    label(
                        dc,
                        button,
                        if h.origin.window == 0 {
                            "复制"
                        } else {
                            "粘贴"
                        },
                        h.fonts.body,
                        WHITE,
                        DT_VCENTER | DT_CENTER | DT_SINGLELINE,
                    );
                    if let Some(image) = &h.image {
                        let scale =
                            (d(397) as f64 / image.w as f64).min(d(286) as f64 / image.h as f64);
                        let (w, h) = (
                            (image.w as f64 * scale) as i32,
                            (image.h as f64 * scale) as i32,
                        );
                        image.draw(
                            dc,
                            rect(d(347) + (d(397) - w) / 2, d(122) + (d(286) - h) / 2, w, h),
                            image.area(),
                        );
                    }
                })
            });
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

struct Prompt {
    edit: HWND,
    title: String,
    fonts: Fonts,
    preview_font: HFONT,
    dark: HBRUSH,
    color: usize,
    size: i32,
    error: String,
    result: Option<(String, usize, i32)>,
    done: bool,
}
impl Drop for Prompt {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.preview_font);
            DeleteObject(self.dark);
        }
    }
}
thread_local! {static PROMPT:RefCell<Option<Prompt>>=const{RefCell::new(None)};}

pub unsafe fn annotation(
    owner: HWND,
    title: &str,
    value: &str,
    color: usize,
    size: i32,
) -> Option<(String, usize, i32)> {
    if PROMPT.with_borrow(|p| p.is_some()) {
        return None;
    }
    let hwnd = popup(w!("CodePointRustPrompt"), title, 492, 337, owner);
    if hwnd.is_null() {
        return None;
    }
    let f = Fonts::new(hwnd);
    let scale = dpi(hwnd);
    let d = |n| n * scale / 96;
    let input = edit(hwnd, 11, rect(d(29), d(114), d(434), d(138)), &f, true);
    set(input, value);
    SendMessageW(input, 0xc5, 4000, 0);
    SendMessageW(input, 0xb1, 0, -1);
    SetWindowSubclass(input, Some(prompt_keys), 1, hwnd as usize);
    let preview_font = font(size, 500, w!("Microsoft YaHei UI"), scale);
    SendMessageW(input, WM_SETFONT, preview_font as usize, 0);
    for (id, caption, x, y, w, ht, style) in [
        (
            1,
            "确认   Ctrl+Enter",
            305,
            284,
            160,
            35,
            ButtonSkin::Primary,
        ),
        (2, "取消", 218, 284, 75, 35, ButtonSkin::Normal),
        (31, "−", 69, 67, 31, 30, ButtonSkin::Normal),
        (32, "+", 172, 67, 31, 30, ButtonSkin::Normal),
    ] {
        let button = child(
            hwnd,
            w!("BUTTON"),
            id,
            WS_TABSTOP | BS_PUSHBUTTON as u32,
            caption,
        );
        SendMessageW(button, WM_SETFONT, f.body as usize, 0);
        place(button, rect(d(x), d(y), d(w), d(ht)));
        skin(button, style);
    }
    PROMPT.replace(Some(Prompt {
        edit: input,
        title: title.into(),
        fonts: f,
        preview_font,
        dark: CreateSolidBrush(NAVY),
        color: color.min(crate::screenshot::COLORS.len() - 1),
        size,
        error: String::new(),
        result: None,
        done: false,
    }));
    EnableWindow(owner, 0);
    foreground(hwnd);
    SetFocus(input);
    let mut msg: MSG = zeroed();
    while PROMPT.with_borrow(|p| p.as_ref().is_some_and(|p| !p.done)) {
        let status = GetMessageW(&mut msg, null_mut(), 0, 0);
        if status <= 0 {
            if status == 0 {
                PostQuitMessage(msg.wParam as i32);
            }
            break;
        }
        if (msg.hwnd == hwnd || IsChild(hwnd, msg.hwnd) != 0) && msg.message == WM_KEYDOWN {
            if msg.wParam == VK_ESCAPE as usize {
                complete(hwnd, false);
                continue;
            }
            if msg.wParam == VK_TAB as usize && IsDialogMessageW(hwnd, &msg) != 0 {
                continue;
            }
        }
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    EnableWindow(owner, 1);
    let result = PROMPT.take().and_then(|mut p| p.result.take());
    DestroyWindow(hwnd);
    if IsWindow(owner) != 0 {
        foreground(owner);
    }
    result
}
unsafe fn complete(hwnd: HWND, ok: bool) {
    PROMPT.with_borrow_mut(|p| {
        if let Some(p) = p {
            if !ok {
                p.done = true;
                return;
            }
            let value = text(p.edit);
            if value.trim().is_empty() {
                p.error = "请输入标注文字".into();
                return;
            }
            p.result = Some((value, p.color, p.size));
            p.done = true;
        }
    });
    InvalidateRect(hwnd, null(), 0);
}
unsafe extern "system" fn prompt_keys(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    parent: usize,
) -> LRESULT {
    if msg == WM_KEYDOWN
        && wp == VK_RETURN as usize
        && (key_down(VK_CONTROL) || GetKeyState(VK_CONTROL as i32) < 0)
    {
        PostMessageW(crate::win::hwnd(parent), WM_COMMAND, 1, 0);
        return 0;
    }
    if msg == WM_CHAR && matches!(wp, 10 | 27) {
        return 0;
    }
    let result = DefSubclassProc(hwnd, msg, wp, lp);
    if matches!(
        msg,
        WM_SETTEXT | WM_CHAR | WM_PASTE | WM_CUT | WM_CLEAR | WM_UNDO
    ) {
        InvalidateRect(crate::win::hwnd(parent), null(), 0);
    }
    result
}
unsafe extern "system" fn prompt_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => {
            let (x, y) = point(lp);
            let mut pos = POINT { x, y };
            ScreenToClient(hwnd, &mut pos);
            if pos.y < 54 * dpi(hwnd) / 96 && pos.x < 237 * dpi(hwnd) / 96 {
                HTCAPTION as isize
            } else {
                HTCLIENT as isize
            }
        }
        WM_ERASEBKGND => 1,
        WM_CTLCOLOREDIT => PROMPT.with(|s| {
            s.try_borrow()
                .ok()
                .and_then(|s| {
                    s.as_ref().map(|p| {
                        let ink = crate::screenshot::COLORS[p.color];
                        SetTextColor(wp as HDC, ink);
                        SetBkColor(wp as HDC, if ink == WHITE { NAVY } else { WHITE });
                        if ink == WHITE {
                            p.dark as isize
                        } else {
                            p.fonts.brush as isize
                        }
                    })
                })
                .unwrap_or_else(|| GetStockObject(WHITE_BRUSH) as isize)
        }),
        WM_CLOSE => {
            complete(hwnd, false);
            0
        }
        WM_COMMAND => {
            match (wp & 0xffff, wp >> 16 & 0xffff) {
                (1, 0) => complete(hwnd, true),
                (2, 0) => complete(hwnd, false),
                (31 | 32, 0) => {
                    let (edit, selected) = PROMPT.with_borrow_mut(|s| {
                        if let Some(p) = s {
                            p.size =
                                (p.size + if wp & 0xffff == 31 { -2 } else { 2 }).clamp(10, 96);
                            let next = font(p.size, 500, w!("Microsoft YaHei UI"), dpi(hwnd));
                            DeleteObject(std::mem::replace(&mut p.preview_font, next));
                            (p.edit, p.preview_font)
                        } else {
                            (null_mut(), null_mut())
                        }
                    });
                    if !edit.is_null() {
                        SendMessageW(edit, WM_SETFONT, selected as usize, 1);
                        SetFocus(edit);
                    }
                }
                _ => {}
            }
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_LBUTTONUP => {
            let (x, y) = point(lp);
            let scale = dpi(hwnd);
            let (x, y) = (x * 96 / scale, y * 96 / scale);
            if x > 453 && y < 55 {
                complete(hwnd, false);
            } else if (243..432).contains(&x) && (11..47).contains(&y) {
                let edit = PROMPT.with_borrow_mut(|s| {
                    s.as_mut().map(|p| {
                        p.color = ((x - 243) / 32) as usize;
                        p.edit
                    })
                });
                if let Some(edit) = edit {
                    InvalidateRect(edit, null(), 1);
                    SetFocus(edit);
                }
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_PAINT => {
            paint(hwnd, |dc, r| {
                PROMPT.with_borrow(|s| {
                    let Some(p) = s else {
                        return;
                    };
                    let scale = dpi(hwnd);
                    let d = |n| n * scale / 96;
                    round(dc, r, PAPER, LINE, d(10));
                    fill(dc, rect(1, 1, r.right - 2, d(54)), NAVY);
                    label(
                        dc,
                        rect(d(20), 0, d(202), d(55)),
                        &p.title,
                        p.fonts.title,
                        WHITE,
                        DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
                    );
                    label(
                        dc,
                        rect(d(451), 0, d(33), d(55)),
                        "×",
                        p.fonts.title,
                        WHITE,
                        DT_CENTER | DT_SINGLELINE | DT_VCENTER,
                    );
                    for (i, ink) in crate::screenshot::COLORS.into_iter().enumerate() {
                        let x = 243 + i as i32 * 32;
                        if i == p.color {
                            round(dc, rect(d(x), d(16), d(25), d(25)), WHITE, WHITE, d(28));
                        }
                        round(
                            dc,
                            rect(d(x + 3), d(19), d(19), d(19)),
                            ink,
                            if ink == NAVY { LINE } else { ink },
                            d(22),
                        );
                    }
                    label(
                        dc,
                        rect(d(24), d(65), d(45), d(33)),
                        "字号",
                        p.fonts.small,
                        MUTED,
                        DT_SINGLELINE | DT_VCENTER,
                    );
                    label(
                        dc,
                        rect(d(101), d(65), d(69), d(33)),
                        &format!("{} px", p.size),
                        p.fonts.body,
                        INK,
                        DT_CENTER | DT_SINGLELINE | DT_VCENTER,
                    );
                    label(
                        dc,
                        rect(d(343), d(65), d(125), d(33)),
                        &format!("{} 字", text(p.edit).chars().count()),
                        p.fonts.small,
                        MUTED,
                        DT_RIGHT | DT_SINGLELINE | DT_VCENTER,
                    );
                    let bg = if crate::screenshot::COLORS[p.color] == WHITE {
                        NAVY
                    } else {
                        WHITE
                    };
                    round(
                        dc,
                        rect(d(22), d(105), d(448), d(156)),
                        bg,
                        if GetFocus() == p.edit { BLUE } else { LINE },
                        d(12),
                    );
                    label(
                        dc,
                        rect(d(25), d(285), d(180), d(34)),
                        &p.error,
                        p.fonts.small,
                        rgb(195, 55, 80),
                        DT_SINGLELINE | DT_VCENTER,
                    );
                })
            });
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
