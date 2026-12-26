//! Lightweight Win32 translation panel. All exports run on the same message thread.
//! Network work and credentials remain in the host. No pointers cross posted messages.
use std::cell::{Cell, OnceCell, RefCell};
use std::mem::{size_of, zeroed};
use std::ptr::null_mut;
use windows_sys::core::w;
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
};

type Callback = extern "system" fn(i32, i32, i32, i32, *const u16) -> i32;
const INK: u32 = 0x362113;
const MUTED: u32 = 0x907564;
const BLUE: u32 = 0xe55d32;
const GREEN: u32 = 0x738709;
const RED: u32 = 0x483cca;
const WHITE: u32 = 0xffffff;
const BG: u32 = 0xfaf6f4;
const LINE: u32 = 0xefe6df;
const SOFT: u32 = 0xffefe6;
const WM_MOUSELEAVE: u32 = 0x02a3;
const CLOSE: usize = 1;
const PIN: usize = 2;
const GO: usize = 3;
const ENGINE: usize = 4;
const SOURCE: usize = 5;
const SWAP: usize = 6;
const TARGET: usize = 7;
const COPY: usize = 8;
const MAX_ENGINES: usize = 8;
const MAX_FIELDS: usize = MAX_ENGINES + 1;
const BUTTONS: usize = COPY + MAX_FIELDS;
const AUTO: usize = 0;
const BAIDU: usize = 1;
const MS: usize = 2;
const BOTH: usize = 3;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
unsafe fn string(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut len = 0;
    while *p.add(len) != 0 {
        len += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, len))
}
unsafe fn text(h: HWND) -> Vec<u16> {
    let mut buf = vec![0; GetWindowTextLengthW(h) as usize + 1];
    GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32);
    buf
}
unsafe fn set(h: HWND, s: &str) {
    let value = wide(&s.replace("\r\n", "\n").replace('\n', "\r\n"));
    SetWindowTextW(h, value.as_ptr());
    SendMessageW(h, 0xb1, 0, 0);
}
fn rect(x: i32, y: i32, r: i32, b: i32) -> RECT {
    RECT {
        left: x,
        top: y,
        right: r,
        bottom: b,
    }
}
unsafe fn rounded(dc: HDC, r: RECT, fill: u32, edge: u32, radius: i32) {
    let brush = CreateSolidBrush(fill);
    let pen = CreatePen(PS_SOLID, 1, edge);
    let old = SelectObject(dc, brush);
    let oldpen = SelectObject(dc, pen);
    RoundRect(dc, r.left, r.top, r.right, r.bottom, radius, radius);
    SelectObject(dc, old);
    SelectObject(dc, oldpen);
    DeleteObject(brush);
    DeleteObject(pen);
}
unsafe fn label(dc: HDC, mut r: RECT, s: &str, font: HFONT, color: u32, center: bool) {
    SelectObject(dc, font);
    SetTextColor(dc, color);
    DrawTextW(
        dc,
        wide(s).as_ptr(),
        -1,
        &mut r,
        DT_SINGLELINE
            | DT_VCENTER
            | DT_NOPREFIX
            | DT_END_ELLIPSIS
            | if center { DT_CENTER } else { DT_LEFT },
    );
}

thread_local! { static PANEL: OnceCell<Panel> = const { OnceCell::new() }; }

struct Panel {
    hwnd: HWND,
    fields: Vec<HWND>,
    fonts: [HFONT; 5],
    dpi: i32,
    cb: Callback,
    engines: Vec<String>,
    languages: Vec<String>,
    engine: Cell<usize>,
    multi: bool,
    enabled: Cell<u16>,
    viewport: Cell<RECT>,
    offset: Cell<i32>,
    max_offset: Cell<i32>,
    scroll_drag: Cell<bool>,
    source: Cell<usize>,
    target: Cell<usize>,
    detected: Cell<usize>,
    active: Cell<usize>,
    pending: Cell<u16>,
    errors: Cell<u16>,
    info: [RefCell<String>; MAX_FIELDS],
    notice: RefCell<String>,
    pinned: Cell<bool>,
    hover: Cell<usize>,
    overlay: Cell<bool>,
    buttons: Cell<[RECT; BUTTONS]>,
    cards: Cell<[RECT; MAX_FIELDS]>,
}
impl Panel {
    fn px(&self, x: i32) -> i32 {
        (x * self.dpi + 48) / 96
    }
    fn count(&self) -> usize {
        if self.multi {
            1 + self.enabled.get().count_ones() as usize
        } else if self.engine.get() == BOTH {
            3
        } else {
            2
        }
    }
    fn manual(&self) -> bool {
        self.multi || (BAIDU..=BOTH).contains(&self.engine.get()) || self.engine.get() >= 6
    }
    fn checked(&self, index: usize) -> bool {
        self.enabled.get() & (1 << index) != 0
    }
    fn row_engine(&self, field: usize) -> Option<usize> {
        if self.multi {
            (0..self.engines.len())
                .filter(|&i| self.checked(i))
                .nth(field.checked_sub(1)?)
        } else {
            Some(if self.engine.get() == BOTH {
                field
            } else {
                self.engine.get()
            })
        }
    }
    fn result_bit(&self, field: usize) -> u16 {
        if self.multi {
            self.row_engine(field).map_or(0, |engine| 1 << engine)
        } else {
            1 << field
        }
    }
    unsafe fn set_enabled(&self, mask: u16) {
        let mask = mask & ((1 << self.engines.len()) - 1);
        if self.enabled.replace(mask) == mask {
            return;
        }
        self.pending.set(0);
        self.clear_results();
        if IsWindowVisible(self.hwnd) != 0 {
            let mut bounds: RECT = zeroed();
            GetWindowRect(self.hwnd, &mut bounds);
            let mut screen: MONITORINFO = zeroed();
            screen.cbSize = size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(
                MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST),
                &mut screen,
            ) != 0
            {
                let work = screen.rcWork;
                let height = self.preferred_height().min(work.bottom - work.top);
                SetWindowPos(
                    self.hwnd,
                    null_mut(),
                    bounds.left,
                    bounds.top.min(work.bottom - height),
                    bounds.right - bounds.left,
                    height,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
            }
            self.layout();
        }
    }
    fn preferred_height(&self) -> i32 {
        self.px((248 + self.count().saturating_sub(1) as i32 * 112).max(340))
    }
    fn scrollbar(&self) -> Option<(RECT, RECT)> {
        let view = self.viewport.get();
        let maximum = self.max_offset.get();
        let length = view.bottom - view.top - self.px(8);
        if maximum == 0 || length <= 0 {
            return None;
        }
        let track = rect(
            view.right - self.px(6),
            view.top + self.px(4),
            view.right - self.px(2),
            view.bottom - self.px(4),
        );
        let thumb = ((length * length) / (length + maximum)).max(self.px(18).min(length));
        let top = track.top + (length - thumb) * self.offset.get() / maximum;
        Some((track, rect(track.left, top, track.right, top + thumb)))
    }
    unsafe fn scroll_to(&self, value: i32) {
        let next = value.clamp(0, self.max_offset.get());
        if self.offset.replace(next) != next {
            self.layout();
        }
    }
    unsafe fn seek_scrollbar(&self, y: i32) {
        if let Some((track, thumb)) = self.scrollbar() {
            let length = thumb.bottom - thumb.top;
            let available = (track.bottom - track.top - length).max(1);
            self.scroll_to((y - track.top - length / 2) * self.max_offset.get() / available);
        }
    }
    unsafe fn reveal(&self, field: usize) {
        if self.multi && field > 0 && field < self.count() {
            let view = self.viewport.get();
            let row = self.cards.get()[field];
            let delta = if row.top < view.top {
                row.top - view.top
            } else if row.bottom > view.bottom {
                row.bottom - view.bottom
            } else {
                0
            };
            self.scroll_to(self.offset.get() + delta);
        }
    }
    unsafe fn refresh(&self) {
        InvalidateRect(self.hwnd, null_mut(), 0);
    }
    unsafe fn layout(&self) {
        let mut client: RECT = zeroed();
        GetClientRect(self.hwnd, &mut client);
        let (w, h) = (client.right, client.bottom);
        let d = |x| self.px(x);
        let mut buttons: [RECT; BUTTONS] = zeroed();
        let mut cards: [RECT; MAX_FIELDS] = zeroed();
        buttons[CLOSE] = rect(w - d(43), d(8), w - d(11), d(40));
        buttons[PIN] = rect(w - d(81), d(8), w - d(49), d(40));
        let n = self.count();
        let height = if self.multi {
            ((h - d(160)) / 3).clamp(d(76), d(118))
        } else {
            (h - d(48 + 54 + 36) - if n == 3 { d(10) } else { 0 }) / n as i32
        };
        let y = d(48) + height + d(10);
        buttons[ENGINE] = rect(d(16), y, d(151), y + d(34));
        buttons[SOURCE] = rect(d(159), y, d(255), y + d(34));
        buttons[SWAP] = rect(d(258), y, d(291), y + d(34));
        buttons[TARGET] = rect(d(294), y, d(390), y + d(34));
        buttons[GO] = rect(w - d(109), y, w - d(16), y + d(34));

        let view = if self.multi {
            rect(d(16), y + d(44), w - d(16), (h - d(36)).max(y + d(45)))
        } else {
            client
        };
        self.viewport.set(view);
        let rows = n.saturating_sub(1) as i32;
        let row = if self.multi {
            ((view.bottom - view.top + d(8)) / rows.max(1)).clamp(d(112), d(190))
        } else {
            height
        };
        let content_height = (rows * row - d(8)).max(0);
        let maximum = if self.multi {
            (content_height - (view.bottom - view.top)).max(0)
        } else {
            0
        };
        let offset = self.offset.get().clamp(0, maximum);
        self.max_offset.set(maximum);
        self.offset.set(offset);
        for (i, &field) in self.fields.iter().enumerate() {
            if i >= n {
                ShowWindow(field, SW_HIDE);
                continue;
            }
            let (top, bottom, right) = if i == 0 {
                (d(48), d(48) + height, w - d(16))
            } else if self.multi {
                let top = view.top + (i as i32 - 1) * row - offset;
                (
                    top,
                    top + row - d(8),
                    view.right - if maximum != 0 { d(13) } else { 0 },
                )
            } else {
                let top = d(48) + i as i32 * height + d(if i == 1 { 54 } else { 64 });
                (
                    top,
                    if i == n - 1 { h - d(36) } else { top + height },
                    w - d(16),
                )
            };
            let card = rect(d(16), top, right, bottom);
            cards[i] = card;
            let copy = rect(right - d(74), top + d(5), right - d(9), top + d(33));
            if i == 0 || !self.multi || copy.top >= view.top && copy.bottom <= view.bottom {
                buttons[COPY + i] = copy;
            }
            let edit = rect(d(33), top + d(39), right - d(16), bottom - d(10));
            let clip = if i > 0 && self.multi { view } else { client };
            let part_top = edit.top.max(clip.top);
            let part_bottom = edit.bottom.min(clip.bottom);
            if part_bottom <= part_top {
                ShowWindow(field, SW_HIDE);
                continue;
            }
            let region = if part_top > edit.top || part_bottom < edit.bottom {
                CreateRectRgn(
                    0,
                    part_top - edit.top,
                    edit.right - edit.left,
                    part_bottom - edit.top,
                )
            } else {
                null_mut()
            };
            if SetWindowRgn(field, region, 0) == 0 && !region.is_null() {
                DeleteObject(region);
            }
            SetWindowPos(
                field,
                null_mut(),
                edit.left,
                edit.top,
                edit.right - edit.left,
                (edit.bottom - edit.top).max(d(20)),
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
        self.buttons.set(buttons);
        self.cards.set(cards);
        self.refresh();
    }
    unsafe fn paint(&self) {
        let mut ps: PAINTSTRUCT = zeroed();
        let dc = BeginPaint(self.hwnd, &mut ps);
        let mut rc: RECT = zeroed();
        GetClientRect(self.hwnd, &mut rc);
        let (w, h) = (rc.right, rc.bottom);
        let mem = CreateCompatibleDC(dc);
        let bitmap = CreateCompatibleBitmap(dc, w, h);
        let old = SelectObject(mem, bitmap);
        rounded(mem, rc, BG, LINE, 1);
        SetBkMode(mem, TRANSPARENT as i32);
        let d = |x| self.px(x);
        let [body, bold, small, icon, heading] = self.fonts;
        let buttons = self.buttons.get();
        let hover = self.hover.get();
        let active = self.pending.get() != 0;
        let brand = rect(d(17), d(11), d(44), d(38));
        rounded(mem, brand, BLUE, BLUE, d(14));
        label(mem, brand, "\u{e8c1}", icon, WHITE, true);
        label(
            mem,
            rect(d(54), 0, w - d(95), d(48)),
            "划词翻译",
            bold,
            INK,
            false,
        );
        for (key, glyph) in [(PIN, "\u{e718}"), (CLOSE, "\u{e711}")] {
            let highlighted = hover == key || (key == PIN && self.pinned.get());
            if highlighted {
                rounded(mem, buttons[key], SOFT, SOFT, d(12));
            }
            label(
                mem,
                buttons[key],
                glyph,
                icon,
                if highlighted { BLUE } else { MUTED },
                true,
            );
        }
        let cards = self.cards.get();
        for i in 0..self.count() {
            let card = cards[i];
            let saved = SaveDC(mem);
            let view = self.viewport.get();
            if i != 0 && self.multi {
                IntersectClipRect(mem, view.left, view.top, view.right, view.bottom);
            }
            rounded(mem, card, WHITE, LINE, d(20));
            let eng = self.row_engine(i).unwrap_or(0);
            let title = if i == 0 {
                "原文"
            } else {
                self.engines.get(eng).map_or("译文", String::as_str)
            };
            let color = if i == 0 {
                MUTED
            } else if !self.multi && eng == MS {
                GREEN
            } else {
                BLUE
            };
            let y = card.top + d(5);
            let x = d(33);
            let mut measure: SIZE = zeroed();
            SelectObject(mem, bold);
            let t = wide(title);
            GetTextExtentPoint32W(mem, t.as_ptr(), t.len() as i32 - 1, &mut measure);
            label(
                mem,
                rect(x, y, w - d(120), y + d(28)),
                title,
                bold,
                color,
                false,
            );
            label(
                mem,
                rect(x + measure.cx + d(13), y, w - d(95), y + d(28)),
                &self.info[i].borrow(),
                small,
                MUTED,
                false,
            );
            let copy = buttons[COPY + i];
            if copy.right > copy.left {
                if hover == COPY + i {
                    rounded(mem, copy, SOFT, SOFT, d(12));
                }
                label(
                    mem,
                    rect(copy.left, y, copy.left + d(26), y + d(28)),
                    "\u{e8c8}",
                    icon,
                    MUTED,
                    true,
                );
                label(
                    mem,
                    rect(copy.left + d(27), y, copy.right, y + d(28)),
                    "复制",
                    small,
                    MUTED,
                    false,
                );
            }
            RestoreDC(mem, saved);
        }
        if let Some((track, thumb)) = self.scrollbar() {
            rounded(mem, track, LINE, LINE, d(4));
            rounded(mem, thumb, 0xd2b99f, 0xd2b99f, d(4));
        }
        let engine_label = if self.multi {
            match self.enabled.get().count_ones() {
                0 => "选择翻译引擎".into(),
                1 => self.engines[self.enabled.get().trailing_zeros() as usize].clone(),
                n => format!("已启用 {n} 个引擎"),
            }
        } else {
            self.engines[self.engine.get()].clone()
        };
        for (key, value) in [
            (ENGINE, &engine_label),
            (SOURCE, &self.languages[self.source.get()]),
            (TARGET, &self.languages[self.target.get()]),
        ] {
            let r = buttons[key];
            let enabled = key != SOURCE || self.manual();
            rounded(
                mem,
                r,
                WHITE,
                if hover == key && enabled { BLUE } else { LINE },
                d(14),
            );
            label(
                mem,
                rect(r.left + d(11), r.top, r.right - d(22), r.bottom),
                value,
                body,
                if enabled { INK } else { MUTED },
                false,
            );
            if enabled {
                label(
                    mem,
                    rect(r.right - d(23), r.top, r.right, r.bottom),
                    "⌄",
                    body,
                    MUTED,
                    true,
                );
            }
        }
        label(
            mem,
            buttons[SWAP],
            "⇄",
            heading,
            if hover == SWAP { BLUE } else { MUTED },
            true,
        );
        let fill = if self.multi && self.enabled.get() == 0 {
            0xbfae9e
        } else if active {
            0xedd4b0
        } else if hover == GO {
            0xbe441c
        } else {
            BLUE
        };
        rounded(mem, buttons[GO], fill, fill, d(15));
        label(
            mem,
            buttons[GO],
            if active { "翻译中…" } else { "翻译" },
            bold,
            WHITE,
            true,
        );
        if self.overlay.get() {
            let button = rect(w - d(133), h - d(30), w - d(33), h - d(7));
            rounded(mem, button, SOFT, SOFT, d(10));
            label(mem, button, "贴到截图", small, BLUE, true);
        }
        label(
            mem,
            rect(
                d(20),
                h - d(36),
                w - d(if self.overlay.get() { 141 } else { 33 }),
                h,
            ),
            &self.notice.borrow(),
            small,
            MUTED,
            false,
        );
        label(
            mem,
            rect(w - d(28), h - d(32), w - d(4), h),
            "\u{e788}",
            icon,
            MUTED,
            true,
        );
        BitBlt(dc, 0, 0, w, h, mem, 0, 0, SRCCOPY);
        SelectObject(mem, old);
        DeleteObject(bitmap);
        DeleteDC(mem);
        EndPaint(self.hwnd, &ps);
    }
    unsafe fn clear_results(&self) {
        self.errors.set(0);
        self.active.set(1);
        self.detected.set(0);
        self.offset.set(0);
        for i in 0..self.fields.len() {
            self.info[i].borrow_mut().clear();
            if i > 0 {
                set(self.fields[i], "");
            }
            SendMessageW(self.fields[i], 0xcf, 0, 0); // EM_SETREADONLY
        }
    }
    unsafe fn translate(&self) {
        if self.pending.get() != 0 {
            return;
        }
        let input = text(self.fields[0]);
        if input.len() < 2 {
            SetFocus(self.fields[0]);
            return;
        }
        self.clear_results();
        let pending = if self.multi {
            self.enabled.get()
        } else if self.count() == 3 {
            6
        } else {
            2
        };
        if pending == 0 {
            *self.notice.borrow_mut() = "请先勾选翻译引擎".into();
            self.refresh();
            return;
        }
        self.pending.set(pending);
        if self.multi {
            self.layout();
        }
        for i in 0..self.count() {
            if i > 0 {
                *self.info[i].borrow_mut() = "翻译中…".into();
            }
            SendMessageW(self.fields[i], 0xcf, 1, 0);
        }
        if (self.cb)(
            1,
            if self.multi {
                i32::from(pending)
            } else {
                self.engine.get() as i32
            },
            self.source.get() as i32,
            self.target.get() as i32,
            input.as_ptr(),
        ) == 0
        {
            self.pending.set(0);
            self.clear_results();
            *self.info[1].borrow_mut() = "启动失败，请重试".into();
        }
        self.refresh();
    }
    unsafe fn hide(&self) {
        ShowWindow(self.hwnd, SW_HIDE);
        self.pending.set(0);
        (self.cb)(0, 0, 0, 0, null_mut());
        set(self.fields[0], "");
        self.clear_results();
    }
    fn hit(&self, x: i32, y: i32) -> usize {
        self.buttons
            .get()
            .iter()
            .position(|r| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
            .unwrap_or(0)
    }
    unsafe fn choose(&self, key: usize) {
        let (items, selected, skip) = match key {
            ENGINE => (&self.engines, &self.engine, 0),
            SOURCE => (&self.languages, &self.source, 0),
            _ => (&self.languages, &self.target, 1),
        };
        let menu = CreatePopupMenu();
        for (i, item) in items.iter().enumerate().skip(skip) {
            if key == ENGINE && i == 6 {
                AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            }
            AppendMenuW(
                menu,
                if key == ENGINE && self.multi && self.checked(i)
                    || !(key == ENGINE && self.multi) && selected.get() == i
                {
                    MF_CHECKED
                } else {
                    0
                },
                i + 1,
                wide(item).as_ptr(),
            );
        }
        let rect = self.buttons.get()[key];
        let mut pos = POINT {
            x: rect.left,
            y: rect.bottom,
        };
        ClientToScreen(self.hwnd, &mut pos);
        let chosen = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY,
            pos.x,
            pos.y,
            0,
            self.hwnd,
            null_mut(),
        );
        DestroyMenu(menu);
        if IsWindowVisible(self.hwnd) == 0
            || chosen <= 0
            || chosen as usize > items.len()
            || self.pending.get() != 0 && !(key == ENGINE && self.multi)
        {
            return;
        }
        if key == ENGINE && self.multi {
            let mask = self.enabled.get() ^ (1 << (chosen as usize - 1));
            if (self.cb)(3, i32::from(mask), 0, 0, null_mut()) == 1 {
                self.set_enabled(mask);
            }
            return;
        }
        let old_count = self.count();
        selected.set(chosen as usize - 1);
        if !self.manual() {
            self.source.set(AUTO);
        }
        if key == ENGINE {
            self.clear_results();
            (self.cb)(3, self.engine.get() as i32, 0, 0, null_mut());
            if self.count() > old_count {
                let mut r: RECT = zeroed();
                GetWindowRect(self.hwnd, &mut r);
                let mut monitor: MONITORINFO = zeroed();
                monitor.cbSize = size_of::<MONITORINFO>() as u32;
                if GetMonitorInfoW(
                    MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST),
                    &mut monitor,
                ) != 0
                {
                    let area = monitor.rcWork;
                    let h = (r.bottom - r.top)
                        .max(self.px(445))
                        .min(area.bottom - area.top);
                    SetWindowPos(
                        self.hwnd,
                        null_mut(),
                        r.left,
                        r.top.min(area.bottom - h),
                        r.right - r.left,
                        h,
                        SWP_NOACTIVATE | SWP_NOZORDER,
                    );
                }
            }
            self.layout();
        }
    }
    unsafe fn click(&self, key: usize) {
        match key {
            CLOSE => self.hide(),
            PIN => {
                self.pinned.set(!self.pinned.get());
                SetWindowPos(
                    self.hwnd,
                    if self.pinned.get() || self.overlay.get() {
                        HWND_TOPMOST
                    } else {
                        HWND_NOTOPMOST
                    },
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
            COPY..=16 => {
                let i = key - COPY;
                if (self.errors.get() | self.pending.get()) & self.result_bit(i) == 0 {
                    let data = text(self.fields[i]);
                    if data.len() > 1 && (self.cb)(2, 0, 0, 0, data.as_ptr()) == 1 {
                        if i > 0 {
                            self.active.set(i);
                        }
                        *self.info[i].borrow_mut() = "已复制".into();
                    }
                }
            }
            ENGINE if self.multi => self.choose(key),
            _ if self.pending.get() != 0 => return,
            GO => self.translate(),
            ENGINE | SOURCE | TARGET if key != SOURCE || self.manual() => self.choose(key),
            SWAP => {
                let previous = self.target.get();
                let lang = if self.source.get() == 0 {
                    self.detected.get()
                } else {
                    self.source.get()
                };
                self.target.set(if lang == 0 {
                    if previous == 1 {
                        2
                    } else {
                        1
                    }
                } else {
                    lang
                });
                if self.manual() {
                    self.source.set(previous);
                }
                let i = self.active.get();
                let current = text(self.fields[i]);
                if current.len() > 1 && self.errors.get() & self.result_bit(i) == 0 {
                    SetWindowTextW(self.fields[0], current.as_ptr());
                    self.clear_results();
                }
            }
            _ => {}
        }
        self.refresh();
    }
}

unsafe extern "system" fn edit_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    index: usize,
) -> LRESULT {
    if msg == WM_SETFOCUS && index != 0 {
        PANEL.with(|slot| {
            if let Some(ui) = slot.get() {
                ui.active.set(index)
            }
        });
    }
    if msg == WM_MOUSEWHEEL {
        let steps = (wp >> 16) as i16 as isize / 120;
        if steps != 0 {
            let before = SendMessageW(hwnd, 0xce, 0, 0);
            SendMessageW(hwnd, 0xb6, 0, -3 * steps);
            if index > 0 && before == SendMessageW(hwnd, 0xce, 0, 0) {
                PANEL.with(|slot| {
                    if let Some(ui) = slot.get().filter(|ui| ui.multi) {
                        ui.scroll_to(ui.offset.get() - (steps as i32) * ui.px(72));
                    }
                });
            }
            return 0;
        } // EM_LINESCROLL
    }
    if msg == WM_KEYDOWN {
        let ctrl = GetKeyState(17) < 0;
        if wp == 27 || (wp == 13 && ctrl) {
            PANEL.with(|slot| {
                if let Some(ui) = slot.get() {
                    if wp == 27 {
                        ui.hide()
                    } else {
                        ui.translate()
                    }
                }
            });
            return 0;
        }
        if wp == 65 && ctrl {
            SendMessageW(hwnd, 0xb1, 0, -1);
            return 0;
        }
        if wp == 9 {
            PANEL.with(|slot| {
                if let Some(ui) = slot.get() {
                    let next = (index + 1) % ui.count();
                    ui.reveal(next);
                    SetFocus(ui.fields[next]);
                }
            });
            return 0;
        }
    }
    if msg == WM_CHAR && matches!(wp, 1 | 9 | 10 | 27) {
        return 0;
    }
    DefSubclassProc(hwnd, msg, wp, lp)
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    PANEL.with(|slot| {
        let Some(ui) = slot.get() else {
            return DefWindowProcW(hwnd, msg, wp, lp);
        };
        let x = lp as i16 as i32;
        let y = (lp >> 16) as i16 as i32;
        match msg {
            WM_PAINT => {
                ui.paint();
                0
            }
            WM_ERASEBKGND => 1,
            WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => {
                let err = ui
                    .fields
                    .iter()
                    .position(|&f| f == lp as HWND)
                    .is_some_and(|i| ui.errors.get() & ui.result_bit(i) != 0);
                SetTextColor(wp as HDC, if err { RED } else { INK });
                SetBkColor(wp as HDC, WHITE);
                GetStockObject(WHITE_BRUSH) as isize
            }
            WM_CLOSE => {
                ui.hide();
                0
            }
            WM_SIZE => {
                if wp != SIZE_MINIMIZED as usize {
                    ui.layout();
                }
                0
            }
            WM_GETMINMAXINFO => {
                let info = &mut *(lp as *mut MINMAXINFO);
                info.ptMinTrackSize = POINT {
                    x: ui.px(515),
                    y: ui.px(if ui.count() == 3 { 390 } else { 320 }),
                };
                0
            }
            WM_NCHITTEST => {
                let mut pos = POINT { x, y };
                ScreenToClient(hwnd, &mut pos);
                let mut r: RECT = zeroed();
                GetClientRect(hwnd, &mut r);
                if pos.x >= r.right - ui.px(23) && pos.y >= r.bottom - ui.px(23) {
                    HTBOTTOMRIGHT as isize
                } else if pos.y < ui.px(48) && ui.hit(pos.x, pos.y) == 0 {
                    HTCAPTION as isize
                } else {
                    HTCLIENT as isize
                }
            }
            WM_MOUSEWHEEL if ui.multi => {
                let steps = (wp >> 16) as i16 / 120;
                ui.scroll_to(ui.offset.get() - i32::from(steps) * ui.px(72));
                0
            }
            WM_LBUTTONDOWN
                if ui.scrollbar().is_some_and(|(track, _)| {
                    y >= track.top
                        && y < track.bottom
                        && x >= track.left - ui.px(5)
                        && x < track.right + ui.px(3)
                }) =>
            {
                ui.scroll_drag.set(true);
                SetCapture(hwnd);
                ui.seek_scrollbar(y);
                0
            }
            WM_CAPTURECHANGED if ui.scroll_drag.replace(false) => 0,
            WM_MOUSEMOVE if ui.scroll_drag.get() => {
                ui.seek_scrollbar(y);
                0
            }
            WM_LBUTTONUP if ui.scroll_drag.replace(false) => {
                if GetCapture() == hwnd {
                    ReleaseCapture();
                }
                0
            }
            WM_MOUSEMOVE => {
                let key = ui.hit(x, y);
                if ui.hover.replace(key) != key {
                    ui.refresh();
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    TrackMouseEvent(&mut track);
                }
                if key != 0 {
                    SetCursor(LoadCursorW(null_mut(), IDC_HAND));
                }
                0
            }
            WM_MOUSELEAVE => {
                ui.hover.set(0);
                ui.refresh();
                0
            }
            WM_MOUSEACTIVATE => {
                let mut p: POINT = zeroed();
                GetCursorPos(&mut p);
                ScreenToClient(hwnd, &mut p);
                match ui.hit(p.x, p.y) {
                    CLOSE | PIN | COPY..=16 => MA_NOACTIVATE as isize,
                    _ => DefWindowProcW(hwnd, msg, wp, lp),
                }
            }
            WM_LBUTTONUP => {
                let mut r: RECT = zeroed();
                GetClientRect(hwnd, &mut r);
                if ui.overlay.get()
                    && x >= r.right - ui.px(133)
                    && x < r.right - ui.px(33)
                    && y >= r.bottom - ui.px(30)
                {
                    let available = |i| {
                        i < ui.count()
                            && (ui.pending.get() | ui.errors.get()) & ui.result_bit(i) == 0
                    };
                    let active = ui.active.get();
                    if let Some(i) = if available(active) {
                        Some(active)
                    } else {
                        (1..ui.count()).find(|&i| available(i))
                    } {
                        let data = text(ui.fields[i]);
                        if data.len() > 1 && (ui.cb)(4, 0, 0, 0, data.as_ptr()) == 1 {
                            ui.hide();
                        }
                    }
                } else {
                    ui.click(ui.hit(x, y));
                }
                0
            }
            WM_KEYDOWN if wp == 27 => {
                ui.hide();
                0
            }
            WM_NCLBUTTONDBLCLK => 0,
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    })
}

// The host keeps the callback alive until cp_dispose. All input strings are
// UTF-16, NUL-terminated, and valid for the duration of the synchronous call.
#[no_mangle]
pub unsafe extern "system" fn cp_init(
    cb: Callback,
    engines: *const u16,
    languages: *const u16,
) -> HWND {
    init(cb, engines, languages, false)
}

pub unsafe fn init_multi(cb: Callback, engines: *const u16, languages: *const u16) -> HWND {
    init(cb, engines, languages, true)
}

unsafe fn init(cb: Callback, engines: *const u16, languages: *const u16, multi: bool) -> HWND {
    let names: Vec<_> = string(engines).split('|').map(str::to_owned).collect();
    let langs: Vec<_> = string(languages).split('|').map(str::to_owned).collect();
    if names.len() < 4 || langs.len() < 3 || multi && names.len() > MAX_ENGINES {
        return null_mut();
    }
    let inst = GetModuleHandleW(null_mut());
    let class = w!("CodePointTranslationPanel");
    let wc = WNDCLASSW {
        style: CS_DROPSHADOW,
        lpfnWndProc: Some(wndproc),
        hInstance: inst,
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        lpszClassName: class,
        ..zeroed()
    };
    RegisterClassW(&wc);
    let hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
        class,
        w!("划词翻译 · 码点助手"),
        WS_POPUP | WS_CLIPCHILDREN,
        0,
        0,
        540,
        460,
        null_mut(),
        null_mut(),
        inst,
        null_mut(),
    );
    if hwnd.is_null() {
        return hwnd;
    }
    let dpi = GetDpiForWindow(hwnd).max(96) as i32;
    let font = |size: i32, weight, face| {
        CreateFontW(
            -(size * dpi / 96),
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            CLEARTYPE_QUALITY as u32,
            0,
            face,
        )
    };
    let family = w!("Microsoft YaHei UI");
    let fonts = [
        font(14, 400, family),
        font(14, 700, family),
        font(12, 400, family),
        font(15, 400, w!("Segoe MDL2 Assets")),
        font(16, 400, family),
    ];
    let mut fields = vec![null_mut(); if multi { names.len() + 1 } else { 3 }];
    for (i, edit) in fields.iter_mut().enumerate() {
        *edit = CreateWindowExW(
            0,
            w!("EDIT"),
            w!(""),
            WS_CHILD
                | WS_TABSTOP
                | (ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN | ES_NOHIDESEL) as u32,
            0,
            0,
            0,
            0,
            hwnd,
            (100 + i) as HMENU,
            inst,
            null_mut(),
        );
        if edit.is_null() || SetWindowSubclass(*edit, Some(edit_proc), 1, i) == 0 {
            DestroyWindow(hwnd);
            for f in fonts {
                DeleteObject(f);
            }
            return null_mut();
        }
        SendMessageW(*edit, WM_SETFONT, fonts[4] as usize, 0);
        SendMessageW(*edit, 0xc5, 1_000_000, 0);
    }
    let ui = Panel {
        hwnd,
        fields,
        fonts,
        dpi,
        cb,
        engines: names,
        languages: langs,
        engine: Cell::new(0),
        multi,
        enabled: Cell::new(0),
        viewport: Cell::new(zeroed()),
        offset: Cell::new(0),
        max_offset: Cell::new(0),
        scroll_drag: Cell::new(false),
        source: Cell::new(0),
        target: Cell::new(1),
        detected: Cell::new(0),
        active: Cell::new(1),
        pending: Cell::new(0),
        errors: Cell::new(0),
        info: Default::default(),
        notice: Default::default(),
        pinned: Cell::new(true),
        hover: Cell::new(0),
        overlay: Cell::new(false),
        buttons: Cell::new(zeroed()),
        cards: Cell::new(zeroed()),
    };
    PANEL.with(|slot| {
        let _ = slot.set(ui);
    });
    hwnd
}

#[no_mangle]
pub unsafe extern "system" fn cp_present(
    input: *const u16,
    engine: usize,
    target: usize,
    ax: i32,
    ay: i32,
    aw: i32,
    ah: i32,
) {
    open(
        input,
        engine,
        target,
        RECT {
            left: ax,
            top: ay,
            right: ax + aw,
            bottom: ay + ah,
        },
        true,
        false,
    );
}

pub unsafe fn open(
    input: *const u16,
    engine: usize,
    target: usize,
    area: RECT,
    automatic: bool,
    overlay: bool,
) {
    let RECT {
        left: ax,
        top: ay,
        right,
        bottom,
    } = area;
    let (aw, ah) = (right - ax, bottom - ay);
    PANEL.with(|slot| {
        if let Some(ui) = slot.get() {
            ui.overlay.set(overlay);
            if !ui.multi && engine >= ui.engines.len() || target >= ui.languages.len() {
                return;
            }
            if ui.multi {
                ui.set_enabled(engine as u16);
            } else {
                ui.engine.set(engine);
            }
            ui.target.set(target);
            ui.source.set(0);
            ui.pending.set(0);
            ui.offset.set(0);
            ui.hover.set(0);
            let content = string(input);
            let height = if ui.multi {
                ui.preferred_height() * 96 / ui.dpi
            } else if engine == BOTH {
                445
            } else {
                340
            };
            let w = ui.px(if ui.multi { 608 } else { 536 }).min(aw);
            let h = ui
                .px(if content.len() > 300 {
                    height + 130
                } else {
                    height
                })
                .min(ah);
            // Keep the selection in its original app. Activating an edit control here
            // would synchronously start the user's IME before the first paint.
            let mut r: RECT = zeroed();
            GetClientRect(ui.hwnd, &mut r);
            // The snipping canvas is topmost. Keep the OCR panel above it even
            // when the user has unpinned the regular translation window.
            let z = if ui.pinned.get() || overlay {
                HWND_TOPMOST
            } else {
                HWND_NOTOPMOST
            };
            SetWindowPos(
                ui.hwnd,
                z,
                ax + (aw - w) / 2,
                ay + (ah - h) / 2,
                w,
                h,
                SWP_NOACTIVATE,
            );
            if r.right == w && r.bottom == h {
                ui.layout();
            } // otherwise WM_SIZE did it
            set(ui.fields[0], &content);
            if automatic {
                ui.translate();
            } else {
                ui.clear_results();
            }
            ShowWindow(
                ui.hwnd,
                if automatic && !overlay {
                    SW_SHOWNOACTIVATE
                } else {
                    SW_SHOW
                },
            );
            if !automatic || overlay {
                SetForegroundWindow(ui.hwnd);
                SetFocus(ui.fields[0]);
            }
            RedrawWindow(
                ui.hwnd,
                null_mut(),
                null_mut(),
                RDW_INVALIDATE | RDW_UPDATENOW | RDW_ALLCHILDREN,
            );
        }
    });
}

#[no_mangle]
pub unsafe extern "system" fn cp_result(
    i: usize,
    output: *const u16,
    error: i32,
    ms: i32,
    language: usize,
) {
    PANEL.with(|slot| {
        if let Some(ui) = slot.get() {
            if i == 0 || i >= ui.count() {
                return;
            }
            ui.pending.set(ui.pending.get() & !(1 << i));
            if error != 0 {
                ui.errors.set(ui.errors.get() | (1 << i));
            }
            if language > 0 && language < ui.languages.len() && ui.source.get() == 0 {
                ui.detected.set(language);
                *ui.info[0].borrow_mut() = format!("识别为 {}", ui.languages[language]);
            }
            *ui.info[i].borrow_mut() = if error != 0 {
                "请求失败".into()
            } else {
                format!("{:.2} 秒", ms as f32 / 1000.)
            };
            set(ui.fields[i], &string(output));
            if error == 0 {
                SendMessageW(ui.fields[i], 0xcf, 0, 0);
            }
            if ui.pending.get() == 0 {
                SendMessageW(ui.fields[0], 0xcf, 0, 0);
            }
            ui.refresh();
        }
    });
}

pub unsafe fn set_engines(mask: usize) {
    PANEL.with(|slot| {
        if let Some(ui) = slot.get().filter(|ui| ui.multi) {
            ui.set_enabled(mask as u16);
        }
    });
}

pub unsafe fn result_multi(index: usize, output: &str, error: bool, ms: i32, language: usize) {
    PANEL.with(|slot| {
        let Some(ui) = slot.get().filter(|ui| ui.multi && index < ui.engines.len()) else {
            return;
        };
        let bit = 1 << index;
        if ui.pending.get() & bit == 0 {
            return;
        }
        ui.pending.set(ui.pending.get() & !bit);
        if error {
            ui.errors.set(ui.errors.get() | bit);
        }
        if language > 0
            && language < ui.languages.len()
            && ui.source.get() == 0
            && ui.detected.get() == 0
        {
            ui.detected.set(language);
            *ui.info[0].borrow_mut() = format!("识别为 {}", ui.languages[language]);
        }
        let field = 1 + (ui.enabled.get() & (bit - 1)).count_ones() as usize;
        *ui.info[field].borrow_mut() = if error {
            "请求失败".into()
        } else {
            format!("{:.2} 秒", ms as f32 / 1000.)
        };
        set(ui.fields[field], output);
        if !error {
            SendMessageW(ui.fields[field], 0xcf, 0, 0);
        }
        if ui.pending.get() == 0 {
            SendMessageW(ui.fields[0], 0xcf, 0, 0);
        }
        ui.refresh();
    });
}

#[no_mangle]
pub unsafe extern "system" fn cp_notice(notice: *const u16) {
    PANEL.with(|slot| {
        if let Some(ui) = slot.get() {
            *ui.notice.borrow_mut() = string(notice);
            ui.refresh();
        }
    });
}
#[no_mangle]
pub unsafe extern "system" fn cp_dispose() {
    PANEL.with(|slot| {
        if let Some(ui) = slot.get() {
            DestroyWindow(ui.hwnd);
            for f in ui.fonts {
                DeleteObject(f);
            }
            UnregisterClassW(
                w!("CodePointTranslationPanel"),
                GetModuleHandleW(null_mut()),
            );
        }
    });
}
