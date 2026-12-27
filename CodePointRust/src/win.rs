use crate::input::{focus, Focus};
use std::{
    ffi::c_void,
    mem::{size_of, zeroed},
    path::PathBuf,
    ptr::{null, null_mut},
    time::Duration,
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
    let directory = crate::with_settings(|s| s.text("screenshot_directory").trim().to_owned())
        .unwrap_or_default();
    let initial = wide(&directory);
    if png && save && !directory.is_empty() {
        args.lpstrInitialDir = initial.as_ptr();
    }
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
unsafe fn send_input(events: &[INPUT]) -> bool {
    !events.is_empty()
        && SendInput(
            events.len() as u32,
            events.as_ptr(),
            size_of::<INPUT>() as i32,
        ) == events.len() as u32
}

// 把同一个键的多次按下合进一次 SendInput，Windows 会把它们当成键盘自动重复
// 合并掉，目标程序只认到其中一次（退格 3 次只删掉 2 个字符就是这个原因）。
// 同一个键的每次按下必须单独调用 SendInput。
unsafe fn key_press(vk: u16) -> bool {
    let events = [vk_event(vk, 0), vk_event(vk, KEYEVENTF_KEYUP)];
    match SendInput(2, events.as_ptr(), size_of::<INPUT>() as i32) {
        2 => true,
        1 => {
            // Release a partially sent key, without repeating its action.
            release_key(vk);
            false
        }
        _ => false,
    }
}

// 带上虚拟键对应的扫描码：Win11 的新版记事本、WinUI / Electron 等 TSF 应用
// 会依赖扫描码识别组合键，只有 wVk 没有扫描码的 Ctrl 事件容易被当成没按下。
unsafe fn vk_event(vk: u16, flags: u32) -> INPUT {
    key_event(vk, MapVirtualKeyW(vk as u32, 0) as u16, flags)
}

// 所有修饰键之一仍处于按下状态时，Ctrl+V 会被拼成 Ctrl+Shift+V / Ctrl+Alt+V，
// 甚至把 V 当成普通字符打出来。粘贴前必须确认修饰键全部抬起。
pub unsafe fn modifiers_down() -> bool {
    [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN]
        .into_iter()
        .any(|key| key_down(key))
}

// 只发 key-up 可能被系统丢掉；Ctrl/Shift 这类单独按没有副作用的键，
// 补一对 down+up 才能把“残留在按下”的状态真正抬起来。
// Alt/Win 单独按下会打开菜单或开始菜单，永远只发 key-up。
unsafe fn release_key(vk: u16) -> bool {
    for attempt in 0..3 {
        if send_input(&[vk_event(vk, KEYEVENTF_KEYUP)]) {
            return true;
        }
        if attempt < 2 {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    if matches!(
        vk,
        VK_CONTROL | VK_SHIFT | VK_LCONTROL | VK_RCONTROL | VK_LSHIFT | VK_RSHIFT
    ) {
        let _ = send_input(&[vk_event(vk, 0)]);
        let _ = send_input(&[vk_event(vk, KEYEVENTF_KEYUP)]);
    }
    false
}

unsafe fn send_backspaces(origin: Focus, count: usize) -> bool {
    for _ in 0..count {
        // A held Ctrl turns Backspace into "delete word". Stop before the next key.
        if focus() != origin || modifiers_down() || !key_press(VK_BACK) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    true
}

pub unsafe fn ctrl_key(origin: Focus, key: u16) -> bool {
    if focus() != origin {
        return false;
    }
    // 四步必须分四次 SendInput：合批时 Windows 会把同类按键当自动重复合并，
    // Ctrl 变成“没按下”，Ctrl+V 就会在目标程序里落下一个字面量 V。
    if !send_input(&[vk_event(VK_CONTROL, 0)]) {
        return false;
    }
    std::thread::sleep(Duration::from_millis(10));
    let down = focus() == origin && send_input(&[vk_event(key, 0)]);
    std::thread::sleep(Duration::from_millis(8));
    let up = down && release_key(key);
    std::thread::sleep(Duration::from_millis(6));
    // 即使中途失败也要抬起 Ctrl，否则 Ctrl 卡在按下状态，后续热键全部失效。
    let released = release_key(VK_CONTROL);
    down && up && released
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

pub unsafe fn ime_shift_guard() {
    // 告诉输入法“这次 Shift 是组合键，不是单击”，避免吞掉 Shift+符号后
    // 输入法把 Shift 当单击而切换中英文。必须在 Shift 物理抬起之前发出。
    send_input(&[key_event(0xe8, 0, 0), key_event(0xe8, 0, KEYEVENTF_KEYUP)]);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasteKeys {
    /// 退格与 Ctrl+V 全部发送成功。
    Sent,
    /// 一个按键都没有发出去（修饰键还按着），可以安全地退回逐字符输入。
    NotSent,
    /// 已经退了一部分格或按下了 V，结果不完整，只报告不再重试。
    Partial,
}

pub unsafe fn paste_keys(origin: Focus, backspaces: usize) -> PasteKeys {
    if modifiers_down() || focus() != origin {
        return PasteKeys::NotSent;
    }
    if !send_backspaces(origin, backspaces) {
        // SendInput can deliver a key-down without its key-up.
        return PasteKeys::Partial;
    }
    if backspaces > 0 {
        std::thread::sleep(Duration::from_millis(6));
    }
    if !modifiers_down() && ctrl_key(origin, b'V' as u16) {
        PasteKeys::Sent
    } else {
        PasteKeys::Partial
    }
}

pub unsafe fn type_keys(
    origin: Focus,
    value: &str,
    backspaces: usize,
    preserve_shift: bool,
) -> bool {
    if focus() != origin {
        return false;
    }
    if preserve_shift && key_down(VK_SHIFT) {
        ime_shift_guard();
        std::thread::sleep(Duration::from_millis(4));
    }
    if !send_backspaces(origin, backspaces) {
        return false;
    }
    // Keep surrogate pairs in one batch. Recheck focus after every delay.
    let mut batch = Vec::with_capacity(16);
    let value = value.replace("\r\n", "\n").replace('\r', "\n");
    for ch in value.chars() {
        let special = matches!(ch, '\n' | '\t');
        if !batch.is_empty() && (special || batch.len() + ch.len_utf16() * 2 > 16) {
            if focus() != origin || !send_input(&batch) {
                return false;
            }
            batch.clear();
            std::thread::sleep(Duration::from_millis(2));
        }
        if special {
            let key = if ch == '\n' { VK_RETURN } else { VK_TAB };
            if focus() != origin || modifiers_down() || !key_press(key) {
                return false;
            }
            std::thread::sleep(Duration::from_millis(4));
        } else {
            for &unit in ch.encode_utf16(&mut [0; 2]).iter() {
                batch.extend([
                    key_event(0, unit, KEYEVENTF_UNICODE),
                    key_event(0, unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP),
                ]);
            }
        }
    }
    batch.is_empty() || (focus() == origin && send_input(&batch))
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
