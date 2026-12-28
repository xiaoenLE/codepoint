use crate::{
    config::Settings,
    input::{self, Focus},
    win::*,
};
use std::{
    cell::RefCell,
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};

const CLASS: *const u16 = w!("CodePointRustCompletion");

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Quick(Instant),
    Waiting,
    Streaming,
    Ready,
    Error,
}
impl Kind {
    fn title(self) -> &'static str {
        match self {
            Self::Quick(_) => "快捷补全",
            Self::Waiting => "AI 补全中…",
            Self::Streaming => "AI 正在输出",
            Self::Ready => "AI 补全",
            Self::Error => "AI 补全未完成",
        }
    }
    fn is_ai(self) -> bool {
        !matches!(self, Self::Quick(_))
    }
}

struct Card {
    window: HWND,
    target: Focus,
    kind: Kind,
    content: String,
    lines: Vec<Vec<u16>>,
    first: usize,
    visible: usize,
    line_height: i32,
    scale: i32,
    mono: HFONT,
    background: u32,
    ink: u32,
    deadline: Option<Instant>,
    started: Instant,
    hint: String,
    copy_only: bool,
    caret: Option<(i32, i32, i32)>,
    dragging: bool,
    menu: bool,
}

impl Drop for Card {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.mono);
        }
    }
}

impl Card {
    fn unit(&self, logical: i32) -> i32 {
        logical * self.scale / 96
    }
    fn maximum_scroll(&self) -> usize {
        self.lines.len().saturating_sub(self.visible)
    }
    fn scrollbar(&self, width: i32, height: i32) -> Option<(RECT, RECT)> {
        let maximum = self.maximum_scroll();
        if maximum == 0 {
            return None;
        }
        let margin = self.unit(7);
        let track_height = height - 2 * margin;
        let track = rect(width - self.unit(8), margin, self.unit(4), track_height);
        let thumb = (track_height * self.visible as i32 / self.lines.len() as i32)
            .clamp(self.unit(16).min(track_height), track_height);
        let top = track.top + (track_height - thumb) * self.first as i32 / maximum as i32;
        Some((
            track,
            rect(track.left, top, track.right - track.left, thumb),
        ))
    }
    fn seek(&mut self, width: i32, height: i32, y: i32) {
        if let Some((track, thumb)) = self.scrollbar(width, height) {
            let size = thumb.bottom - thumb.top;
            self.first = ((y - track.top - size / 2).max(0) as usize * self.maximum_scroll()
                / (track.bottom - track.top - size).max(1) as usize)
                .min(self.maximum_scroll());
        }
    }
}

thread_local! {static CARD:RefCell<Option<Card>>=const{RefCell::new(None)};}

pub unsafe fn initialize() {
    class(CLASS, Some(proc), IDC_ARROW);
}
fn state() -> Option<(HWND, Focus, Kind)> {
    CARD.with_borrow(|slot| slot.as_ref().map(|c| (c.window, c.target, c.kind)))
}
pub unsafe fn hide() {
    if let Some((window, _, _)) = state() {
        DestroyWindow(window);
    }
}
pub unsafe fn hide_ai() {
    if let Some((window, _, kind)) = state() {
        if kind.is_ai() {
            DestroyWindow(window);
        }
    }
}
fn quick_allowed(settings: &Settings) -> bool {
    settings.on("global_enabled")
        && settings.on("quick_action_enabled")
        && settings.on("indicator_enabled")
}
pub fn timeout(settings: &Settings) -> Option<Duration> {
    let seconds = settings.number("ai_card_timeout");
    (seconds > 0.0).then(|| Duration::from_secs_f64(seconds.clamp(1.0, 120.0)))
}
fn hint_text(kind: Kind, started: Instant, deadline: Option<Instant>, copy_only: bool) -> String {
    if copy_only && matches!(kind, Kind::Quick(_) | Kind::Ready) {
        return "Tab 复制 · 原文保留 · Esc 取消".into();
    }
    match kind {
        Kind::Quick(_) => "Tab 补全 · Esc 取消".into(),
        Kind::Waiting | Kind::Streaming => {
            let elapsed = started.elapsed().as_secs();
            if elapsed > 0 {
                format!("AI 生成中，请稍候（已等 {elapsed}s）· Esc 取消")
            } else {
                "AI 生成中，请稍候 · Esc 取消".into()
            }
        }
        Kind::Ready => {
            let mut hint = String::from("已生成，按 Tab 写入 · Esc 取消");
            if let Some(deadline) = deadline {
                let seconds = deadline
                    .saturating_duration_since(Instant::now())
                    .as_secs_f64()
                    .ceil() as u64;
                hint.push_str(&format!(" · {seconds}s 后自动关"));
            }
            hint
        }
        Kind::Error => "未生成可写入内容 · Esc 关闭".into(),
    }
}
unsafe fn dismiss() {
    if let Some((_, target, kind)) = state() {
        if let Kind::Quick(since) = kind {
            input::cancel_shown_quick(target, since);
        } else {
            crate::clear_ai();
        }
        hide();
    }
}
fn color(value: &str, default: u32) -> u32 {
    value
        .strip_prefix('#')
        .and_then(|v| u32::from_str_radix(v, 16).ok())
        .map(|v| rgb(v >> 16, v >> 8 & 255, v & 255))
        .unwrap_or(default)
}
fn blend(background: u32, ink: u32, strength: u32) -> u32 {
    let channel = |shift: u32| {
        (((background >> shift) & 255) * (100 - strength) + ((ink >> shift) & 255) * strength) / 100
    };
    rgb(channel(0), channel(8), channel(16))
}

pub fn swatch(value: &str, default: u32, under: u32, opacity: u32) -> u32 {
    blend(under, color(value, default), opacity.min(100))
}

unsafe fn measure(dc: HDC, text: &[u16]) -> i32 {
    let mut size = zeroed();
    GetTextExtentPoint32W(dc, text.as_ptr(), text.len() as i32, &mut size);
    size.cx
}

unsafe fn wrap(dc: HDC, source: &[Vec<u16>], width: i32) -> Vec<Vec<u16>> {
    let mut output = Vec::new();
    for line in source {
        if line.is_empty() {
            output.push(Vec::new());
            continue;
        }
        let mut rest = line.as_slice();
        while !rest.is_empty() {
            let mut fit = 0;
            let mut size = zeroed();
            GetTextExtentExPointW(
                dc,
                rest.as_ptr(),
                rest.len().min(512) as i32,
                width,
                &mut fit,
                null_mut(),
                &mut size,
            );
            let mut fit = (fit as usize).clamp(1, rest.len());
            if fit < rest.len() && (0xdc00..=0xdfff).contains(&rest[fit]) {
                fit += 1;
            }
            output.push(rest[..fit].to_vec());
            rest = &rest[fit..];
        }
    }
    output
}
unsafe fn caret(target: Focus) -> Option<(i32, i32, i32)> {
    let thread = GetWindowThreadProcessId(hwnd(target.window), null_mut());
    let mut info: GUITHREADINFO = zeroed();
    info.cbSize = size_of::<GUITHREADINFO>() as u32;
    if thread == 0
        || GetGUIThreadInfo(thread, &mut info) == 0
        || info.hwndCaret.is_null()
        || info.rcCaret.bottom <= info.rcCaret.top
    {
        return None;
    }
    let mut at = POINT {
        x: info.rcCaret.left,
        y: info.rcCaret.top,
    };
    if ClientToScreen(info.hwndCaret, &mut at) == 0 {
        return None;
    }
    Some((at.x, at.y, info.rcCaret.bottom - info.rcCaret.top))
}
unsafe fn anchor(target: Focus, point: Option<(i32, i32, i32)>) -> (POINT, i32) {
    if let Some((x, y, h)) = point {
        return (POINT { x, y }, h);
    }
    let mut area: RECT = zeroed();
    let control = if target.control != 0 {
        hwnd(target.control)
    } else {
        hwnd(target.window)
    };
    let mut cursor: POINT = zeroed();
    GetCursorPos(&mut cursor);
    if GetWindowRect(control, &mut area) != 0 {
        if contains(area, cursor.x, cursor.y) {
            return (cursor, 16);
        }
        return (
            POINT {
                x: area.left + 18,
                y: area.top + 18,
            },
            16,
        );
    }
    (cursor, 16)
}

pub unsafe fn refresh() {
    let target = input::focus();
    let offer = crate::with_settings(|s| quick_allowed(s))
        .unwrap_or(false)
        .then(|| input::quick_match(target))
        .flatten();
    let Some(offer) = offer else {
        if let Some((window, _, Kind::Quick(_))) = state() {
            DestroyWindow(window);
        }
        return;
    };
    let kind = Kind::Quick(offer.since);
    if state().is_some_and(|(_, current, previous)| current == target && previous == kind) {
        return;
    }
    if let Some(settings) = crate::settings() {
        show(
            target,
            &input::preview_text(&offer.content),
            kind,
            &settings,
        );
    }
}

pub unsafe fn show(target: Focus, text: &str, kind: Kind, settings: &Settings) -> bool {
    let current = state();
    let reuse =
        current.filter(|&(_, owner, previous)| owner == target && previous.is_ai() && kind.is_ai());
    if reuse.is_none() && current.is_some() {
        hide();
    }
    let window = if let Some((window, _, _)) = reuse {
        window
    } else {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_LAYERED,
            CLASS,
            wide(kind.title()).as_ptr(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            instance(),
            null(),
        )
    };
    if window.is_null() {
        return false;
    }
    let scale = dpi(hwnd(target.window));
    let unit = |n| n * scale / 96;
    let at = caret(target);
    let (anchor, h) = anchor(target, at);
    let area = work_area_at(anchor);
    let size = settings.number("ai_card_font_size").clamp(9.0, 22.0) as i32 + 3;
    let line_height = unit(size + 6);
    let now = Instant::now();
    let deadline = matches!(kind, Kind::Ready | Kind::Error)
        .then(|| timeout(settings))
        .flatten()
        .map(|limit| now + limit);
    let started = if reuse.is_some() {
        CARD.with_borrow(|slot| slot.as_ref().map(|c| c.started))
            .unwrap_or(now)
    } else {
        now
    };
    let copy_only = input::copy_only(settings, target);
    let hint = hint_text(kind, started, deadline, copy_only);
    let hint_reserve = match kind {
        Kind::Waiting | Kind::Streaming => hint_text(
            kind,
            now.checked_sub(Duration::from_secs(999)).unwrap_or(now),
            None,
            copy_only,
        ),
        _ => hint.clone(),
    };
    let mono = font(size, 400, w!("Cascadia Mono"), scale);
    let raw = if kind == Kind::Waiting {
        kind.title()
    } else {
        text
    };
    let source: Vec<Vec<u16>> = raw
        .split('\n')
        .map(|line| {
            line.trim_end_matches('\r')
                .replace('\t', "    ")
                .encode_utf16()
                .collect()
        })
        .collect();
    let dc = GetDC(null_mut());
    if dc.is_null() {
        DeleteObject(mono);
        DestroyWindow(window);
        return false;
    }
    let old = SelectObject(dc, mono);
    let width_limit = unit(settings.number("ai_card_width").clamp(240.0, 830.0) as i32)
        .min((area.right - area.left - 16).max(80));
    let text_width = source
        .iter()
        .map(|line| measure(dc, &line[..line.len().min(512)]))
        .max()
        .unwrap_or(0)
        + unit(28);
    let hint_width = measure(dc, &hint_reserve.encode_utf16().collect::<Vec<_>>()) + unit(24);
    let width = text_width
        .max(hint_width)
        .clamp(unit(118).min(width_limit), width_limit);
    let mut lines = wrap(dc, &source, width - unit(24));
    let visible_limit = (settings.number("ai_card_max_lines").clamp(1.0, 20.0) as usize).min(
        (((area.bottom - area.top - unit(40)) / line_height) - 1).max(1) as usize,
    );
    if lines.len() > visible_limit {
        lines = wrap(dc, &source, width - unit(33));
    }
    SelectObject(dc, old);
    ReleaseDC(null_mut(), dc);
    let visible = lines.len().min(visible_limit).max(1);
    let mut first = 0;
    if reuse.is_some() {
        CARD.with_borrow(|slot| {
            if let Some(current) = slot.as_ref() {
                let maximum = lines.len().saturating_sub(visible);
                first = if current.maximum_scroll() > 0 && current.first == current.maximum_scroll()
                {
                    maximum
                } else {
                    current.first.min(maximum)
                };
            }
        });
    }
    let height = unit(14) + visible as i32 * line_height + line_height;
    let x = (anchor.x - unit(7)).clamp(area.left + 7, (area.right - width - 7).max(area.left + 7));
    let below = anchor.y + h + unit(7);
    let y = if below + height <= area.bottom - 7 {
        below
    } else {
        (anchor.y - height - unit(8)).max(area.top + 7)
    };
    CARD.replace(Some(Card {
        window,
        target,
        kind,
        content: text.to_owned(),
        lines,
        first,
        visible,
        line_height,
        scale,
        mono,
        background: color(settings.text("ai_card_bg"), rgb(248, 250, 255)),
        ink: color(settings.text("ai_card_fg"), rgb(35, 53, 77)),
        deadline,
        started,
        hint,
        copy_only,
        caret: at,
        dragging: false,
        menu: false,
    }));
    SetWindowTextW(window, wide(kind.title()).as_ptr());
    let alpha = settings.number("ai_card_alpha").clamp(0.2, 1.0);
    SetLayeredWindowAttributes(window, 0, (alpha * 255.0).round() as u8, LWA_ALPHA);
    let region = CreateRoundRectRgn(0, 0, width + 1, height + 1, unit(12), unit(12));
    if SetWindowRgn(window, region, 0) == 0 {
        DeleteObject(region);
    }
    SetWindowPos(
        window,
        HWND_TOPMOST,
        x,
        y,
        width,
        height,
        SWP_NOACTIVATE | SWP_SHOWWINDOW,
    );
    SetTimer(window, 1, 90, None);
    InvalidateRect(window, null(), 0);
    true
}

unsafe fn tick(window: HWND) {
    let Some((_, target, kind)) = state() else {
        return;
    };
    let mut cursor = zeroed();
    GetCursorPos(&mut cursor);
    let mut bounds = zeroed();
    GetWindowRect(window, &mut bounds);
    let invalid = CARD.with_borrow(|slot| {
        let Some(card) = slot.as_ref() else {
            return false;
        };
        !card.menu
            && (target != input::focus()
                || card
                    .deadline
                    .is_some_and(|deadline| Instant::now() >= deadline)
                || !card.dragging && key_down(VK_LBUTTON) && !contains(bounds, cursor.x, cursor.y))
    });
    if invalid {
        dismiss();
        return;
    }
    if let Kind::Quick(since) = kind {
        if !input::quick_still_current(target, since) {
            hide();
            return;
        }
        if since.elapsed().as_millis() < 300 {
            let now = caret(target);
            let movement = CARD.with_borrow_mut(|slot| {
                let card = slot.as_mut()?;
                let before = card.caret?;
                let current = now?;
                card.caret = now;
                (before != current).then_some((
                    current.0 - before.0,
                    current.1 + current.2 - before.1 - before.2,
                ))
            });
            if let Some((dx, dy)) = movement {
                let area = work_area_at(POINT {
                    x: bounds.left,
                    y: bounds.top,
                });
                let x = (bounds.left + dx).clamp(
                    area.left,
                    (area.right - (bounds.right - bounds.left)).max(area.left),
                );
                let y = (bounds.top + dy).clamp(
                    area.top,
                    (area.bottom - (bounds.bottom - bounds.top)).max(area.top),
                );
                SetWindowPos(
                    window,
                    null_mut(),
                    x,
                    y,
                    0,
                    0,
                    SWP_NOZORDER | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }
    let changed = CARD.with_borrow_mut(|slot| {
        let card = slot.as_mut()?;
        let next = hint_text(card.kind, card.started, card.deadline, card.copy_only);
        if card.hint == next {
            None
        } else {
            card.hint = next;
            Some(card.window)
        }
    });
    if let Some(window) = changed {
        InvalidateRect(window, null(), 0);
    }
}

unsafe fn menu(window: HWND) {
    let info = CARD.with_borrow_mut(|slot| {
        let card = slot.as_mut()?;
        card.menu = true;
        Some((card.target, card.kind, card.content.clone()))
    });
    let Some((target, kind, value)) = info else {
        return;
    };
    let menu = CreatePopupMenu();
    let ready = matches!(kind, Kind::Ready | Kind::Quick(_));
    if ready {
        AppendMenuW(menu, MF_STRING, 1, w!("复制补全"));
    }
    if kind == Kind::Ready && !crate::copy_only_target(target) {
        AppendMenuW(menu, MF_STRING, 2, w!("插入补全"));
    }
    AppendMenuW(menu, MF_STRING, 3, w!("关闭"));
    let mut cursor = zeroed();
    GetCursorPos(&mut cursor);
    let choice = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
        cursor.x,
        cursor.y,
        0,
        window,
        null(),
    );
    DestroyMenu(menu);
    CARD.with_borrow_mut(|slot| {
        if let Some(card) = slot.as_mut() {
            card.menu = false;
        }
    });
    match choice {
        1 => {
            crate::copy_text(&value);
        }
        2 => {
            crate::accept_ai(target);
        }
        3 => dismiss(),
        _ => (),
    }
}

unsafe extern "system" fn proc(window: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_MOUSEACTIVATE => MA_NOACTIVATE as isize,
        WM_TIMER => {
            tick(window);
            0
        }
        WM_MOUSEWHEEL => {
            let delta = (wp >> 16) as i16 / 120;
            CARD.with_borrow_mut(|slot| {
                if let Some(c) = slot.as_mut() {
                    c.first = (c.first as i32 - i32::from(delta) * 3)
                        .clamp(0, c.maximum_scroll() as i32) as usize;
                }
            });
            InvalidateRect(window, null(), 0);
            0
        }
        WM_LBUTTONDOWN | WM_MOUSEMOVE => {
            let (x, y) = point(lp);
            let mut bounds = zeroed();
            GetClientRect(window, &mut bounds);
            let grab = CARD.with_borrow_mut(|slot| {
                let Some(c) = slot.as_mut() else {
                    return false;
                };
                if msg == WM_LBUTTONDOWN && c.maximum_scroll() > 0 && x >= bounds.right - c.unit(14)
                {
                    c.dragging = true;
                }
                if !c.dragging {
                    return false;
                }
                c.seek(bounds.right, bounds.bottom, y);
                true
            });
            if grab {
                if msg == WM_LBUTTONDOWN {
                    SetCapture(window);
                }
                InvalidateRect(window, null(), 0);
            }
            0
        }
        WM_LBUTTONUP | WM_CAPTURECHANGED => {
            CARD.with_borrow_mut(|slot| {
                if let Some(c) = slot.as_mut() {
                    c.dragging = false;
                }
            });
            if msg == WM_LBUTTONUP && GetCapture() == window {
                ReleaseCapture();
            }
            0
        }
        WM_RBUTTONUP => {
            menu(window);
            0
        }
        WM_CLOSE => {
            dismiss();
            0
        }
        WM_PAINT => {
            paint(window, |dc, bounds| {
                CARD.with_borrow(|slot| {
                    let Some(c) = slot.as_ref() else {
                        return;
                    };
                    let margin = c.unit(7);
                    let outline = blend(
                        c.background,
                        c.ink,
                        if c.kind == Kind::Error { 35 } else { 16 },
                    );
                    fill(dc, bounds, c.background);
                    round(dc, bounds, c.background, outline, c.unit(12));
                    let old = SelectObject(dc, c.mono);
                    SetBkMode(dc, TRANSPARENT as i32);
                    SetTextColor(dc, c.ink);
                    for (i, line) in c.lines.iter().skip(c.first).take(c.visible).enumerate() {
                        TextOutW(
                            dc,
                            c.unit(12),
                            margin + i as i32 * c.line_height + c.unit(1),
                            line.as_ptr(),
                            line.len() as i32,
                        );
                    }
                    SetTextColor(dc, blend(c.background, c.ink, 58));
                    let hint: Vec<u16> = c.hint.encode_utf16().collect();
                    TextOutW(
                        dc,
                        c.unit(12),
                        margin + c.visible as i32 * c.line_height + c.unit(1),
                        hint.as_ptr(),
                        hint.len() as i32,
                    );
                    SelectObject(dc, old);
                    if let Some((track, thumb)) = c.scrollbar(bounds.right, bounds.bottom) {
                        let radius = c.unit(4);
                        let track_color = blend(c.background, c.ink, 10);
                        let thumb_color = blend(c.background, c.ink, 41);
                        round(dc, track, track_color, track_color, radius);
                        round(dc, thumb, thumb_color, thumb_color, radius);
                    }
                })
            });
            0
        }
        WM_DESTROY => {
            CARD.replace(None);
            0
        }
        _ => DefWindowProcW(window, msg, wp, lp),
    }
}
