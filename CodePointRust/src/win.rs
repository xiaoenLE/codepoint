use std::{
    ffi::c_void,
    mem::{size_of, zeroed},
    path::PathBuf,
    ptr::{null, null_mut},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{Controls::Dialogs::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};
pub const NAVY: u32 = rgb(23, 37, 59);
pub const INK: u32 = rgb(34, 50, 73);
pub const MUTED: u32 = rgb(86, 105, 131);
pub const PAPER: u32 = rgb(245, 248, 252);
pub const LINE: u32 = rgb(222, 230, 240);
pub const WHITE: u32 = rgb(255, 255, 255);
pub const BLUE: u32 = rgb(45, 85, 227);
pub const SKY: u32 = rgb(226, 238, 255);

pub const fn rgb(r: u32, g: u32, b: u32) -> u32 {
    r | g << 8 | b << 16
}
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16()
        .filter(|v| *v != 0)
        .chain(Some(0))
        .collect()
}
pub fn rect(x: i32, y: i32, w: i32, h: i32) -> RECT {
    RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}
pub fn contains(r: RECT, x: i32, y: i32) -> bool {
    x >= r.left && y >= r.top && x < r.right && y < r.bottom
}
pub fn point(lp: LPARAM) -> (i32, i32) {
    (lp as i16 as i32, (lp >> 16) as i16 as i32)
}
pub unsafe fn instance() -> HINSTANCE {
    GetModuleHandleW(null())
}
pub unsafe fn dpi(hwnd: HWND) -> i32 {
    windows_sys::Win32::UI::HiDpi::GetDpiForWindow(hwnd).max(96) as i32
}
pub unsafe fn text(hwnd: HWND) -> String {
    let mut value = vec![0; (GetWindowTextLengthW(hwnd).clamp(0, 1_500_000) + 1) as usize];
    let len = GetWindowTextW(hwnd, value.as_mut_ptr(), value.len() as i32);
    String::from_utf16_lossy(&value[..len as usize])
}
pub unsafe fn set(hwnd: HWND, value: &str) {
    let value = value.replace("\r\n", "\n").replace('\n', "\r\n");
    SetWindowTextW(hwnd, wide(&value).as_ptr());
}
pub unsafe fn class(name: *const u16, handler: WNDPROC, cursor: *const u16) {
    let icon = LoadIconW(instance(), 1 as *const u16);
    RegisterClassW(&WNDCLASSW {
        style: CS_DBLCLKS | CS_DROPSHADOW,
        lpfnWndProc: handler,
        hInstance: instance(),
        hCursor: LoadCursorW(null_mut(), cursor),
        hIcon: icon,
        lpszClassName: name,
        ..zeroed()
    });
}
pub unsafe fn owner_box(hwnd: HWND, title: &str, body: &str, flags: u32) -> i32 {
    MessageBoxW(hwnd, wide(body).as_ptr(), wide(title).as_ptr(), flags)
}
pub unsafe fn foreground(hwnd: HWND) {
    if IsIconic(hwnd) != 0 {
        ShowWindow(hwnd, SW_RESTORE);
    }
    ShowWindow(hwnd, SW_SHOW);
    SetForegroundWindow(hwnd);
}
pub unsafe fn work_area() -> RECT {
    let mut cursor: POINT = zeroed();
    GetCursorPos(&mut cursor);
    work_area_at(cursor)
}
pub unsafe fn work_area_at(cursor: POINT) -> RECT {
    let mut monitor: MONITORINFO = zeroed();
    monitor.cbSize = size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(
        MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST),
        &mut monitor,
    ) != 0
    {
        return monitor.rcWork;
    }
    rect(
        0,
        0,
        GetSystemMetrics(SM_CXSCREEN),
        GetSystemMetrics(SM_CYSCREEN),
    )
}
pub unsafe fn center(hwnd: HWND, width: i32, height: i32) {
    let r = work_area();
    let w = width.min(r.right - r.left);
    let h = height.min(r.bottom - r.top);
    SetWindowPos(
        hwnd,
        null_mut(),
        r.left + (r.right - r.left - w) / 2,
        r.top + (r.bottom - r.top - h) / 2,
        w,
        h,
        SWP_NOACTIVATE | SWP_NOZORDER,
    );
}
pub unsafe fn child(hwnd: HWND, class: *const u16, id: usize, style: u32, name: &str) -> HWND {
    CreateWindowExW(
        0,
        class,
        wide(name).as_ptr(),
        WS_CHILD | WS_VISIBLE | style,
        0,
        0,
        0,
        0,
        hwnd,
        id as HMENU,
        instance(),
        null(),
    )
}
pub unsafe fn place(hwnd: HWND, r: RECT) {
    MoveWindow(hwnd, r.left, r.top, r.right - r.left, r.bottom - r.top, 1);
}
pub unsafe fn file_dialog(owner: HWND, save: bool, png: bool) -> Option<PathBuf> {
    let mut name = [0u16; 32768];
    let mut args: OPENFILENAMEW = zeroed();
    args.lStructSize = size_of::<OPENFILENAMEW>() as u32;
    args.hwndOwner = owner;
    args.lpstrFile = name.as_mut_ptr();
    args.nMaxFile = name.len() as u32;
    let filter = if png {
        "PNG 图片\0*.png\0\0"
    } else {
        "JSON 配置\0*.json\0\0"
    };
    let filter: Vec<u16> = filter.encode_utf16().collect();
    args.lpstrFilter = filter.as_ptr();
    args.lpstrDefExt = if png { w!("png") } else { w!("json") };
    args.Flags = OFN_NOCHANGEDIR
        | OFN_PATHMUSTEXIST
        | if save {
            OFN_OVERWRITEPROMPT
        } else {
            OFN_FILEMUSTEXIST
        };
    let ok = if save {
        GetSaveFileNameW(&mut args)
    } else {
        GetOpenFileNameW(&mut args)
    };
    (ok != 0).then(|| {
        PathBuf::from(String::from_utf16_lossy(
            &name[..name.iter().position(|&n| n == 0).unwrap_or(0)],
        ))
    })
}

pub unsafe fn font(size: i32, weight: i32, face: *const u16, scale: i32) -> HFONT {
    CreateFontW(
        -size * scale / 96,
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
}
pub unsafe fn fill(dc: HDC, area: RECT, color: u32) {
    let brush = CreateSolidBrush(color);
    FillRect(dc, &area, brush);
    DeleteObject(brush);
}
pub unsafe fn round(dc: HDC, r: RECT, bg: u32, edge: u32, radius: i32) {
    let brush = CreateSolidBrush(bg);
    let pen = CreatePen(PS_SOLID, 1, edge);
    let old_brush = SelectObject(dc, brush);
    let old_pen = SelectObject(dc, pen);
    RoundRect(dc, r.left, r.top, r.right, r.bottom, radius, radius);
    SelectObject(dc, old_pen);
    SelectObject(dc, old_brush);
    DeleteObject(pen);
    DeleteObject(brush);
}
pub unsafe fn label(dc: HDC, mut r: RECT, val: &str, face: HFONT, color: u32, flags: u32) {
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, color);
    let old = SelectObject(dc, face);
    DrawTextW(dc, wide(val).as_ptr(), -1, &mut r, DT_NOPREFIX | flags);
    SelectObject(dc, old);
}
pub unsafe fn paint(hwnd: HWND, draw: impl FnOnce(HDC, RECT)) {
    let mut ps: PAINTSTRUCT = zeroed();
    let dc = BeginPaint(hwnd, &mut ps);
    let mut bounds = rect(0, 0, 0, 0);
    GetClientRect(hwnd, &mut bounds);
    let buffer = CreateCompatibleDC(dc);
    let bitmap = CreateCompatibleBitmap(dc, bounds.right, bounds.bottom);
    if buffer.is_null() || bitmap.is_null() {
        draw(dc, bounds);
    } else {
        let old = SelectObject(buffer, bitmap);
        draw(buffer, bounds);
        BitBlt(dc, 0, 0, bounds.right, bounds.bottom, buffer, 0, 0, SRCCOPY);
        SelectObject(buffer, old);
    }
    if !bitmap.is_null() {
        DeleteObject(bitmap);
    }
    if !buffer.is_null() {
        DeleteDC(buffer);
    }
    EndPaint(hwnd, &ps);
}
pub unsafe fn key_down(key: u16) -> bool {
    GetAsyncKeyState(key as i32) < 0
}
pub const INTERNAL_INPUT_MARKER: usize = 0x435054;

fn key_event(vk: u16, scan: u16, flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: INTERNAL_INPUT_MARKER,
            },
        },
    }
}
pub unsafe fn ctrl_key(key: u16) -> bool {
    let events = [
        key_event(VK_CONTROL, 0, 0),
        key_event(key, 0, 0),
        key_event(key, 0, KEYEVENTF_KEYUP),
        key_event(VK_CONTROL, 0, KEYEVENTF_KEYUP),
    ];
    SendInput(
        events.len() as u32,
        events.as_ptr(),
        size_of::<INPUT>() as i32,
    ) == events.len() as u32
}
pub unsafe fn process_image_path(pid: u32) -> Option<String> {
    use windows_sys::Win32::System::Threading::*;
    let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
    if process.is_null() {
        return None;
    }
    let mut path = [0u16; 2048];
    let mut count = path.len() as u32;
    let ok = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut count) != 0;
    CloseHandle(process);
    ok.then(|| String::from_utf16_lossy(&path[..count as usize]))
}

fn removal_keys(backspaces: usize, preserve_shift: bool) -> Vec<INPUT> {
    let mut events = Vec::new();
    if preserve_shift {
        // Tell the IME that Shift was part of a combination.
        events.extend([key_event(0xe8, 0, 0), key_event(0xe8, 0, KEYEVENTF_KEYUP)]);
    }
    for _ in 0..backspaces {
        events.extend([
            key_event(VK_BACK, 0, 0),
            key_event(VK_BACK, 0, KEYEVENTF_KEYUP),
        ]);
    }
    events
}

pub unsafe fn ime_shift_guard() {
    let events = removal_keys(0, true);
    SendInput(
        events.len() as u32,
        events.as_ptr(),
        size_of::<INPUT>() as i32,
    );
}

pub unsafe fn paste_keys(backspaces: usize) -> bool {
    let mut events = removal_keys(backspaces, false);
    events.extend([
        key_event(VK_CONTROL, 0, 0),
        key_event(b'V' as u16, 0, 0),
        key_event(b'V' as u16, 0, KEYEVENTF_KEYUP),
        key_event(VK_CONTROL, 0, KEYEVENTF_KEYUP),
    ]);
    SendInput(
        events.len() as u32,
        events.as_ptr(),
        size_of::<INPUT>() as i32,
    ) == events.len() as u32
}

pub unsafe fn type_keys(value: &str, backspaces: usize, preserve_shift: bool) -> bool {
    let mut events = removal_keys(backspaces, preserve_shift);
    for ch in value.replace("\r\n", "\n").encode_utf16() {
        if ch == 10 || ch == 9 {
            let key = if ch == 10 { VK_RETURN } else { VK_TAB };
            events.extend([key_event(key, 0, 0), key_event(key, 0, KEYEVENTF_KEYUP)]);
        } else {
            events.extend([
                key_event(0, ch, KEYEVENTF_UNICODE),
                key_event(0, ch, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP),
            ]);
        }
    }
    events.chunks(256).all(|chunk| {
        SendInput(
            chunk.len() as u32,
            chunk.as_ptr(),
            size_of::<INPUT>() as i32,
        ) == chunk.len() as u32
    })
}
pub fn hwnd(raw: usize) -> HWND {
    raw as *mut c_void
}

pub const TEAL: u32 = rgb(13, 160, 128);
pub const VIOLET: u32 = rgb(115, 77, 207);
pub const GLYPHS: windows_sys::core::PCWSTR = w!("Segoe MDL2 Assets");

#[derive(Clone, Copy)]
#[repr(usize)]
pub enum ButtonSkin {
    Normal = 0,
    Primary = 1,
    Toggle = 2,
    Record = 3,
    Color = 4,
    Checkbox = 5,
}
pub unsafe fn skin(button: HWND, style: ButtonSkin) {
    windows_sys::Win32::UI::Shell::SetWindowSubclass(button, Some(skin_proc), 10, style as usize);
}
unsafe extern "system" fn skin_proc(
    button: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    style: usize,
) -> LRESULT {
    use windows_sys::Win32::UI::Shell::DefSubclassProc;
    match msg {
        WM_PAINT => {
            let checked = (style == ButtonSkin::Toggle as usize
                || style == ButtonSkin::Checkbox as usize)
                && SendMessageW(button, BM_GETCHECK, 0, 0) == 1;
            let focused = GetFocus() == button;
            let pressed = SendMessageW(button, BM_GETSTATE, 0, 0) & 4 != 0;
            let control_font = SendMessageW(button, WM_GETFONT, 0, 0) as HFONT;
            let label_text = text(button);
            let d = |n| n * dpi(button) / 96;
            paint(button, |dc, r| {
                fill(dc, r, WHITE);
                if style == ButtonSkin::Toggle as usize {
                    let track = rect(r.right - d(41), (r.bottom - d(19)) / 2, d(38), d(19));
                    let color = if checked { TEAL } else { rgb(190, 202, 219) };
                    round(dc, track, color, color, d(20));
                    let knob = rect(
                        if checked {
                            track.right - d(17)
                        } else {
                            track.left + d(2)
                        },
                        track.top + d(2),
                        d(15),
                        d(15),
                    );
                    round(dc, knob, WHITE, WHITE, d(17));
                    label(
                        dc,
                        rect(d(4), 0, r.right - d(56), r.bottom),
                        &label_text,
                        control_font,
                        INK,
                        DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                    );
                    if focused {
                        fill(dc, rect(d(4), r.bottom - d(2), r.right - d(8), d(1)), LINE);
                    }
                } else if style == ButtonSkin::Checkbox as usize {
                    let box_rect = rect(d(4), (r.bottom - d(17)) / 2, d(17), d(17));
                    let edge = if checked || focused {
                        BLUE
                    } else {
                        rgb(166, 184, 209)
                    };
                    round(dc, box_rect, if checked { BLUE } else { WHITE }, edge, d(5));
                    if checked {
                        let pen = CreatePen(PS_SOLID, d(2).max(1), WHITE);
                        let old = SelectObject(dc, pen);
                        MoveToEx(dc, box_rect.left + d(4), box_rect.top + d(8), null_mut());
                        LineTo(dc, box_rect.left + d(7), box_rect.top + d(11));
                        LineTo(dc, box_rect.left + d(13), box_rect.top + d(5));
                        SelectObject(dc, old);
                        DeleteObject(pen);
                    }
                    label(
                        dc,
                        rect(d(33), 0, r.right - d(37), r.bottom),
                        &label_text,
                        control_font,
                        INK,
                        DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
                    );
                } else if style == ButtonSkin::Record as usize
                    || style == ButtonSkin::Color as usize
                {
                    let small = rect(r.right - d(75), 0, d(75), r.bottom);
                    let ink = if pressed { SKY } else { PAPER };
                    round(dc, small, ink, if focused { BLUE } else { LINE }, d(10));
                    let (value, verb) = label_text
                        .split_once("     ")
                        .unwrap_or((&label_text, "选择…"));
                    label(
                        dc,
                        rect(d(4), 0, r.right - d(87), r.bottom),
                        value,
                        control_font,
                        INK,
                        DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
                    );
                    label(
                        dc,
                        small,
                        verb,
                        control_font,
                        BLUE,
                        DT_SINGLELINE | DT_VCENTER | DT_CENTER,
                    );
                } else {
                    let primary = style == ButtonSkin::Primary as usize;
                    let color = if primary {
                        if pressed {
                            rgb(35, 71, 199)
                        } else {
                            BLUE
                        }
                    } else if pressed {
                        SKY
                    } else {
                        PAPER
                    };
                    round(
                        dc,
                        r,
                        color,
                        if primary || focused { BLUE } else { LINE },
                        d(12),
                    );
                    label(
                        dc,
                        r,
                        &label_text,
                        control_font,
                        if primary { WHITE } else { INK },
                        DT_CENTER | DT_SINGLELINE | DT_VCENTER,
                    );
                }
            });
            0
        }
        WM_ERASEBKGND => 1,
        BM_SETCHECK | BM_SETSTATE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_SETFOCUS | WM_KILLFOCUS => {
            let value = DefSubclassProc(button, msg, wp, lp);
            InvalidateRect(button, null(), 0);
            value
        }
        _ => DefSubclassProc(button, msg, wp, lp),
    }
}
