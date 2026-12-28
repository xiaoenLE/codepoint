use crate::{
    config::Settings,
    win::{key_down, wide, INTERNAL_INPUT_MARKER},
};
use std::{
    cell::RefCell,
    collections::HashSet,
    mem::{size_of, zeroed},
    ptr::null_mut,
};
use windows::{
    core::Interface,
    Win32::{System::Com::*, UI::Accessibility::*},
};
use windows_sys::Win32::{
    Foundation::*,
    System::{SystemInformation::GetLocalTime, Threading::*},
    UI::{
        Input::{Ime::*, KeyboardAndMouse::*},
        WindowsAndMessaging::*,
    },
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Focus {
    pub window: usize,
    pub control: usize,
    pub pid: u32,
}

pub unsafe fn focus() -> Focus {
    let window = GetForegroundWindow();
    let mut pid = 0;
    let thread = GetWindowThreadProcessId(window, &mut pid);
    let mut info: GUITHREADINFO = zeroed();
    info.cbSize = size_of::<GUITHREADINFO>() as u32;
    if thread == 0 {
        return Focus::default();
    }
    let have_info = GetGUIThreadInfo(thread, &mut info) != 0;
    if have_info && info.flags & 0x1e != 0 {
        return Focus::default();
    }
    Focus {
        window: window as usize,
        control: if have_info && !info.hwndFocus.is_null() {
            info.hwndFocus as usize
        } else {
            window as usize
        },
        pid,
    }
}
pub unsafe fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let len = GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    String::from_utf16_lossy(&buf[..len as usize])
}
unsafe fn edit(target: Focus) -> Option<Result<(String, String, String), ()>> {
    let hwnd = crate::win::hwnd(target.control);
    if !class_name(hwnd).eq_ignore_ascii_case("edit") {
        return None;
    }
    if GetWindowLongW(hwnd, GWL_STYLE) & ES_PASSWORD as i32 != 0 {
        return Some(Err(()));
    }
    let mut start = 0u32;
    let mut end = 0u32;
    let mut result = 0usize;
    let send = |msg, wp, lp, result: *mut usize| {
        SendMessageTimeoutW(hwnd, msg, wp, lp, SMTO_ABORTIFHUNG | SMTO_BLOCK, 80, result) != 0
    };
    if !send(
        0xb0,
        (&mut start as *mut u32) as usize,
        (&mut end as *mut u32) as isize,
        &mut result,
    ) || !send(WM_GETTEXTLENGTH, 0, 0, &mut result)
        || result > 1_000_000
    {
        return Some(Err(()));
    }
    let mut val = vec![0u16; result + 1];
    if !send(
        WM_GETTEXT,
        val.len(),
        val.as_mut_ptr() as isize,
        &mut result,
    ) {
        return Some(Err(()));
    }
    let actual = result.min(val.len());
    let start = (start as usize).min(actual);
    let end = (end as usize).clamp(start, actual);
    Some(Ok((
        String::from_utf16_lossy(&val[start..end]),
        String::from_utf16_lossy(&val[start.saturating_sub(6000)..start]),
        String::from_utf16_lossy(&val[end..actual.min(end + 6000)]),
    )))
}

pub enum Context {
    Text {
        selection: String,
        prefix: String,
        suffix: String,
    },
    Protected,
    Unavailable,
}
pub unsafe fn context(target: Focus, include_context: bool) -> Context {
    if target.window == 0 || target != focus() {
        return Context::Protected;
    }
    if let Some(result) = edit(target) {
        return match result {
            Ok((selection, prefix, suffix)) => Context::Text {
                selection,
                prefix,
                suffix,
            },
            Err(()) => Context::Protected,
        };
    }
    if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
        return Context::Unavailable;
    }
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe {
                CoUninitialize();
            }
        }
    }
    let _apartment = Apartment;
    let read = || -> windows::core::Result<Context> {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
        if let Ok(fast) = automation.cast::<IUIAutomation2>() {
            let _ = fast.SetConnectionTimeout(250);
            let _ = fast.SetTransactionTimeout(350);
        }
        let element = automation.GetFocusedElement()?;
        if element.CurrentIsPassword()?.as_bool() {
            return Ok(Context::Protected);
        }
        let pattern: IUIAutomationTextPattern = element.GetCurrentPatternAs(UIA_TextPatternId)?;
        let ranges = pattern.GetSelection()?;
        let mut selected = Vec::new();
        for i in 0..ranges.Length()?.min(12) {
            selected.push(ranges.GetElement(i)?.GetText(32000)?.to_string());
        }
        let (mut prefix, mut suffix) = (String::new(), String::new());
        if include_context && ranges.Length()? > 0 {
            let selection = ranges.GetElement(0)?;
            let left = selection.Clone()?;
            left.MoveEndpointByRange(
                TextPatternRangeEndpoint_End,
                &selection,
                TextPatternRangeEndpoint_Start,
            )?;
            left.MoveEndpointByUnit(TextPatternRangeEndpoint_Start, TextUnit_Character, -6000)?;
            prefix = left.GetText(6000)?.to_string();
            let right = selection.Clone()?;
            right.MoveEndpointByRange(
                TextPatternRangeEndpoint_Start,
                &selection,
                TextPatternRangeEndpoint_End,
            )?;
            right.MoveEndpointByUnit(TextPatternRangeEndpoint_End, TextUnit_Character, 6000)?;
            suffix = right.GetText(6000)?.to_string();
        }
        Ok(Context::Text {
            selection: selected.join("\n"),
            prefix,
            suffix,
        })
    };
    let result = read().unwrap_or(Context::Unavailable);
    if target == focus() {
        result
    } else {
        Context::Protected
    }
}
#[derive(Clone, Copy, Default)]
struct Scope {
    allowed: bool,
    copy_only: bool,
}

thread_local! { static SCOPE:RefCell<Option<(Focus,std::time::Instant,Scope)>>=const{RefCell::new(None)}; }
pub fn invalidate_scope() {
    SCOPE.replace(None);
}
pub unsafe fn in_scope(settings: &Settings, target: Focus) -> bool {
    scope(settings, target).allowed
}

pub unsafe fn copy_only(settings: &Settings, target: Focus) -> bool {
    scope(settings, target).copy_only
}

unsafe fn scope(settings: &Settings, target: Focus) -> Scope {
    SCOPE.with_borrow_mut(|cache| {
        if let Some((last, time, policy)) = *cache {
            if last == target && time.elapsed().as_millis() < 650 {
                return policy;
            }
        }
        let policy = match_scope(settings, target);
        *cache = Some((target, std::time::Instant::now(), policy));
        policy
    })
}
unsafe fn match_scope(settings: &Settings, target: Focus) -> Scope {
    if target.pid == 0 || target.pid == GetCurrentProcessId() {
        return Scope::default();
    }
    let window = crate::win::hwnd(target.window);
    let mut focused_pid = 0;
    GetWindowThreadProcessId(crate::win::hwnd(target.control), &mut focused_pid);
    let mut owner_pid = 0;
    GetWindowThreadProcessId(GetAncestor(window, GA_ROOTOWNER), &mut owner_pid);
    let title = crate::win::text(window).to_lowercase();
    let mut inspected = false;
    let mut hit = false;
    let mut copy_only = false;
    for (i, pid) in [target.pid, focused_pid, owner_pid].into_iter().enumerate() {
        if pid == 0 || i > 0 && pid == target.pid || i == 2 && pid == focused_pid {
            continue;
        }
        let Some(path) = crate::win::process_image_path(pid) else {
            continue;
        };
        let path = path.to_lowercase();
        let name = path.rsplit('\\').next().unwrap_or("");
        inspected = true;
        let matched = listed_app(settings, name, &path, &title);
        hit |= matched.is_some();
        if matched == Some(true) {
            copy_only = true;
            break;
        }
    }
    Scope {
        allowed: inspected && (hit != (settings.text("match_mode") == "all")),
        copy_only,
    }
}
pub fn configured_scope(settings: &Settings, name: &str, path: &str, title: &str) -> bool {
    let hit = listed_app(
        settings,
        &name.to_lowercase(),
        &path.to_lowercase(),
        &title.to_lowercase(),
    );
    hit.is_some() != (settings.text("match_mode") == "all")
}
// None means no matching rule. A copy-only rule wins over broader matching rules.
fn listed_app(settings: &Settings, name: &str, path: &str, title: &str) -> Option<bool> {
    settings.values["app_items"]
        .as_array()?
        .iter()
        .filter(|item| app_matches(item, name, path, title))
        .map(|item| item["copy_only"] == true)
        .max()
}
fn app_matches(item: &serde_json::Value, name: &str, path: &str, title: &str) -> bool {
    let field = |key: &str| item[key].as_str().unwrap_or("").trim().to_lowercase();
    let process = field("process_name");
    let caption = field("window_title");
    let display_path = field("path");
    if !item["enabled"].as_bool().unwrap_or(true) {
        return false;
    }
    if process.is_empty() && caption.is_empty() {
        return !display_path.is_empty() && display_path == path;
    }
    // Older releases match by process name and window title. The stored path
    // can point to a previous installation or the launcher of a Store app.
    (process.is_empty() || process == name) && (caption.is_empty() || title.contains(&caption))
}
pub fn normalize(settings: &Settings, text: &str) -> String {
    let mut rules = std::collections::HashMap::new();
    if let Some(items) = settings.values["punctuation_rules"].as_array() {
        for rule in items {
            let Some(source) = rule["fullwidth"].as_str() else {
                continue;
            };
            let mut chars = source.chars();
            if let (Some(ch), None) = (chars.next(), chars.next()) {
                // An explicit disabled rule also overrides built-in conversions.
                let replacement = rule["halfwidth"]
                    .as_str()
                    .filter(|_| rule["enabled"].as_bool().unwrap_or(true));
                rules.entry(ch).or_insert(replacement);
            }
        }
    }
    let mut output = String::with_capacity(text.len());
    for ch in text.chars() {
        match rules.get(&ch) {
            Some(Some(value)) => output.push_str(value),
            Some(None) => output.push(ch),
            None => output.push(match ch {
                '！'..='～' => char::from_u32(ch as u32 - 0xfee0).unwrap(),
                '。' => '.',
                '、' => ',',
                '《' => '<',
                '》' => '>',
                '“' | '”' => '"',
                '‘' | '’' => '\'',
                '—' => '-',
                _ => ch,
            }),
        }
    }
    output
}
const KEY_NAMES: &[(u16, &str)] = &[
    (VK_BACK, "Backspace"),
    (VK_TAB, "Tab"),
    (VK_RETURN, "Enter"),
    (VK_ESCAPE, "Esc"),
    (VK_SPACE, "Space"),
    (VK_INSERT, "Insert"),
    (VK_DELETE, "Delete"),
    (VK_HOME, "Home"),
    (VK_END, "End"),
    (VK_PRIOR, "PageUp"),
    (VK_NEXT, "PageDown"),
    (VK_LEFT, "Left"),
    (VK_UP, "Up"),
    (VK_RIGHT, "Right"),
    (VK_DOWN, "Down"),
    (VK_OEM_1, ";"),
    (VK_OEM_PLUS, "="),
    (VK_OEM_COMMA, ","),
    (VK_OEM_MINUS, "-"),
    (VK_OEM_PERIOD, "."),
    (VK_OEM_2, "/"),
    (VK_OEM_3, "\x60"),
    (VK_OEM_4, "["),
    (VK_OEM_5, "\\"),
    (VK_OEM_6, "]"),
    (VK_OEM_7, "'"),
];

pub unsafe fn recorded_hotkey(key: u16) -> Option<String> {
    let mut modifiers = Vec::new();
    for (keys, name) in [
        ([VK_LCONTROL, VK_RCONTROL], "Ctrl"),
        ([VK_LMENU, VK_RMENU], "Alt"),
        ([VK_LSHIFT, VK_RSHIFT], "Shift"),
        ([VK_LWIN, VK_RWIN], "Win"),
    ] {
        if keys
            .into_iter()
            .any(|k| key_down(k) || GetKeyState(k as i32) < 0)
        {
            modifiers.push(name);
        }
    }
    let name = match key {
        48..=57 | 65..=90 => char::from_u32(key as u32)?.to_string(),
        VK_F1..=VK_F24 => format!("F{}", key - VK_F1 + 1),
        _ => KEY_NAMES.iter().find(|&&(vk, _)| vk == key)?.1.to_owned(),
    };
    modifiers.push(&name);
    let chord = modifiers.join("+");
    parse_hotkey(&chord).map(|_| chord)
}

pub fn parse_hotkey(input: &str) -> Option<(u32, u32)> {
    let mut mask = 0;
    let mut key = None;
    for component in input.split('+').map(|s| s.trim().to_ascii_uppercase()) {
        let modifier = match component.as_str() {
            "CTRL" | "CONTROL" => MOD_CONTROL,
            "ALT" => MOD_ALT,
            "SHIFT" => MOD_SHIFT,
            "WIN" => MOD_WIN,
            _ => 0,
        };
        if modifier != 0 {
            if mask & modifier != 0 {
                return None;
            }
            mask |= modifier;
        } else {
            if key.is_some() {
                return None;
            }
            key = if component.len() == 1 && component.as_bytes()[0].is_ascii_alphanumeric() {
                Some(component.as_bytes()[0] as u32)
            } else if let Some(num) = component
                .strip_prefix('F')
                .and_then(|v| v.parse::<u32>().ok())
                .filter(|n| (1..=24).contains(n))
            {
                Some(0x6f + num)
            } else {
                KEY_NAMES
                    .iter()
                    .find(|&&(_, name)| name.eq_ignore_ascii_case(&component))
                    .map(|&(vk, _)| vk as u32)
                    .or_else(|| {
                        Some(match component.as_str() {
                            "ESCAPE" => 27,
                            "RETURN" => 13,
                            "SPACEBAR" => 32,
                            "PGUP" => 33,
                            "PGDN" => 34,
                            "DEL" => 46,
                            "INS" => 45,
                            _ => return None,
                        })
                    })
            };
        }
    }
    (mask != 0 || key.is_some_and(|k| (0x70..=0x87).contains(&k)))
        .then_some((mask | MOD_NOREPEAT, key?))
}

#[derive(Clone)]
pub struct QuickMatch {
    pub trigger: String,
    pub content: String,
    pub since: std::time::Instant,
    timeout: Option<std::time::Duration>,
}
impl QuickMatch {
    fn active(&self) -> bool {
        self.timeout
            .is_none_or(|timeout| self.since.elapsed() < timeout)
    }
}

#[derive(Default)]
struct Typing {
    target: Focus,
    buffer: String,
    pending: Option<QuickMatch>,
    swallowed: HashSet<(u16, u32)>,
}
thread_local! { static TYPING: RefCell<Typing> = RefCell::new(Typing::default()); }
impl Typing {
    fn push(&mut self, ch: char) {
        // Keep the preceding word boundary and triggers spanning a buffer rollover.
        if self.buffer.len() >= 384 {
            let mut start = self.buffer.len() - 192;
            while !self.buffer.is_char_boundary(start) {
                start -= 1;
            }
            self.buffer.drain(..start);
        }
        self.buffer.push(ch);
    }

    fn clear_match(&mut self) {
        if self.pending.take().is_some() {
            crate::quick_hint();
        }
    }
}
pub fn quick_match(target: Focus) -> Option<QuickMatch> {
    TYPING.with(|typing| {
        let typing = typing.try_borrow().ok()?;
        (typing.target == target)
            .then_some(typing.pending.as_ref()?)
            .filter(|offer| offer.active())
            .cloned()
    })
}
pub fn quick_still_current(target: Focus, since: std::time::Instant) -> bool {
    TYPING.with(|typing| {
        typing.try_borrow().ok().is_some_and(|typing| {
            typing.target == target
                && typing
                    .pending
                    .as_ref()
                    .is_some_and(|offer| offer.since == since && offer.active())
        })
    })
}
pub fn cancel_quick() {
    TYPING.with(|typing| {
        if let Ok(mut typing) = typing.try_borrow_mut() {
            typing.clear_match();
            typing.buffer.clear();
        }
    });
}

pub fn cancel_shown_quick(target: Focus, since: std::time::Instant) {
    TYPING.with(|slot| {
        if let Ok(mut typing) = slot.try_borrow_mut() {
            if typing.target == target
                && typing
                    .pending
                    .as_ref()
                    .is_some_and(|offer| offer.since == since)
            {
                typing.clear_match();
                typing.buffer.clear();
            }
        }
    });
}
pub fn preview_text(content: &str) -> String {
    expand(content)
}

pub unsafe extern "system" fn hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code < 0 {
        return CallNextHookEx(null_mut(), code, wp, lp);
    }
    let event = &*(lp as *const KBDLLHOOKSTRUCT);
    // Remote input and accessibility keyboards can also set LLKHF_INJECTED.
    // Skip our own output to prevent a replacement from feeding back into the hook.
    if event.dwExtraInfo == INTERNAL_INPUT_MARKER || event.flags & LLKHF_LOWER_IL_INJECTED != 0 {
        return CallNextHookEx(null_mut(), code, wp, lp);
    }
    let virtual_key = event.vkCode as u16;
    let packet = virtual_key == VK_PACKET;
    let key_id = (virtual_key, if packet { event.scanCode } else { 0 });
    let key = match (packet, event.scanCode) {
        (true, 8) => VK_BACK,
        (true, 9) => VK_TAB,
        (true, 27) => VK_ESCAPE,
        _ => virtual_key,
    };
    let down = wp == WM_KEYDOWN as usize || wp == WM_SYSKEYDOWN as usize;
    if TYPING.with(|state| {
        let Ok(mut typing) = state.try_borrow_mut() else {
            return false;
        };
        if !down {
            return typing.swallowed.remove(&key_id);
        }
        let target = focus();
        // 菜单模式/焦点瞬态取不到前台窗口时，不要把它当成“切换了窗口”而清空
        // 已经敲进去的触发串，否则 /// 这类连续触发会时好时坏。
        if target.window == 0 {
            return false;
        }
        if target != typing.target {
            typing.target = target;
            typing.buffer.clear();
            typing.clear_match();
        }
        if key == VK_ESCAPE {
            let was_pending = typing.pending.as_ref().is_some_and(QuickMatch::active);
            typing.clear_match();
            typing.buffer.clear();
            if crate::escape(target) || was_pending {
                typing.swallowed.insert(key_id);
                return true;
            }
        }
        if key == VK_TAB
            && ![VK_CONTROL, VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN]
                .into_iter()
                .any(|modifier| key_down(modifier))
            && crate::accept_ai(target)
        {
            typing.clear_match();
            typing.buffer.clear();
            typing.swallowed.insert(key_id);
            return true;
        }
        if matches!(
            key,
            VK_SHIFT
                | VK_LSHIFT
                | VK_RSHIFT
                | VK_CONTROL
                | VK_LCONTROL
                | VK_RCONTROL
                | VK_MENU
                | VK_LMENU
                | VK_RMENU
        ) {
            return false;
        }
        if !matches!(key, VK_ESCAPE | VK_TAB) {
            crate::ai_input_changed();
        }
        let ctrl = key_down(VK_CONTROL);
        let plain = !ctrl && !key_down(VK_MENU) && !key_down(VK_LWIN) && !key_down(VK_RWIN);
        crate::with_settings(|settings| {
            let policy = if settings.on("global_enabled") {
                scope(settings, target)
            } else {
                Scope::default()
            };
            if !policy.allowed {
                typing.buffer.clear();
                typing.clear_match();
                return false;
            }
            let manual = policy.copy_only;
            if ctrl
                && !manual
                && key == b'V' as u16
                && settings.on("enable_clipboard_replace")
                && !key_down(VK_MENU)
                && !key_down(VK_SHIFT)
                && crate::queue_normalize(target)
            {
                typing.clear_match();
                typing.buffer.clear();
                typing.swallowed.insert(key_id);
                return true;
            }
            if plain && !key_down(VK_SHIFT) && key == VK_TAB && settings.on("quick_action_enabled")
            {
                if let Some(offer) = typing.pending.take() {
                    crate::quick_hint();
                    if offer.active() {
                        crate::completion_later(
                            target,
                            expand(&offer.content),
                            offer.trigger.chars().count(),
                            settings.text("ai_insert_mode") == "paste",
                            false,
                        );
                        typing.buffer.clear();
                        typing.swallowed.insert(key_id);
                        return true;
                    }
                }
                typing.buffer.clear();
            }
            typing.clear_match();
            if !plain {
                typing.buffer.clear();
                return false;
            }
            let control = crate::win::hwnd(target.control);
            if control.is_null()
                || class_name(control).eq_ignore_ascii_case("edit")
                    && GetWindowLongW(control, GWL_STYLE) & ES_PASSWORD as i32 != 0
            {
                return false;
            }
            if key == VK_BACK {
                typing.buffer.pop();
                return false;
            }
            let character = if packet {
                char::from_u32(event.scanCode).filter(|ch| !ch.is_control())
            } else {
                keyboard_char(target, key, event.scanCode)
            };
            let Some(ch) = character else {
                typing.buffer.clear();
                return false;
            };
            // Do not swallow a character or intercept a real Ctrl+V when no
            // synthetic input is allowed for this program.
            let rule = if manual { None } else { punctuation_rule(settings, ch, packet) };
            let guard = settings.on("smart_guard_compose");
            let ime = if rule.is_some() || guard && settings.on("quick_action_enabled") {
                ime_state(target, guard)
            } else {
                ImeState::default()
            };
            if guard && ime.composing {
                typing.buffer.clear();
                return false;
            }
            let replacement = rule.filter(|_| {
                let require_ime = settings.on("require_ime");
                packet && !require_ime || ime.replace(require_ime)
            });
            let effective = replacement
                .and_then(|value| value.chars().next())
                .unwrap_or(ch);
            typing.push(effective);
            if settings.on("quick_action_enabled") {
                if let Some(rules) = settings.values["quick_actions"].as_array() {
                    let mut best: Option<(&str, &str, bool)> = None;
                    for rule in rules {
                        if !rule["enabled"].as_bool().unwrap_or(true) {
                            continue;
                        }
                        let trigger = rule["trigger"].as_str().unwrap_or("");
                        let content = rule["content"].as_str().unwrap_or("");
                        let single = rule["detect_mode"] == "char";
                        if manual && single {
                            continue;
                        }
                        if trigger.is_empty()
                            || content.is_empty()
                            || best.is_some_and(|(current, _, _)| current.len() >= trigger.len())
                        {
                            continue;
                        }
                        let single_match = single
                            && trigger.chars().count() == 1
                            && trigger.chars().next() == Some(effective);
                        if single_match || !single && matches_trigger(&typing.buffer, trigger) {
                            best = Some((trigger, content, single));
                        }
                    }
                    if let Some((trigger, content, single)) = best {
                        if single {
                            let shift = key_down(VK_SHIFT);
                            if shift {
                                crate::win::ime_shift_guard();
                            }
                            crate::completion_later(
                                target,
                                expand(content),
                                0,
                                settings.text("ai_insert_mode") == "paste",
                                shift,
                            );
                            typing.buffer.clear();
                            typing.swallowed.insert(key_id);
                            return true;
                        }
                        typing.pending = Some(QuickMatch {
                            trigger: trigger.to_owned(),
                            content: content.to_owned(),
                            since: std::time::Instant::now(),
                            timeout: crate::completion_card::timeout(settings),
                        });
                        if settings.on("indicator_enabled") {
                            crate::quick_hint();
                        }
                    }
                }
            }
            if let Some(value) = replacement {
                let shift = key_down(VK_SHIFT);
                // 守卫键必须趁 Shift 还按着立刻发给输入法；放到异步线程里
                // 等 Shift 抬起后再发就晚了，输入法已经把 Shift 当单击切了中英文。
                if shift {
                    crate::win::ime_shift_guard();
                }
                crate::replace_key_later(target, value.to_owned(), shift);
                typing.swallowed.insert(key_id);
                return true;
            }
            false
        })
        .unwrap_or(false)
    }) {
        1
    } else {
        CallNextHookEx(null_mut(), code, wp, lp)
    }
}

#[derive(Default)]
struct ImeState {
    open: Option<bool>,
    cjk: bool,
    layout_cjk: bool,
    composing: bool,
}

impl ImeState {
    fn replace(&self, require_ime: bool) -> bool {
        // 键盘布局本身就是中日韩输入法时，规则命中的标点一律换成半角：
        // 即使 IMM 状态在 Win11 的 TSF 应用里读不准（报成“未打开/非中文”），
        // 注入半角的结果也和输入法自己打出的半角一致，不会误伤。
        if self.cjk || self.layout_cjk {
            return true;
        }
        if require_ime {
            false
        } else {
            self.open != Some(false)
        }
    }
}

unsafe fn layout_is_cjk(target: Focus) -> bool {
    let thread = GetWindowThreadProcessId(crate::win::hwnd(target.window), null_mut());
    let layout = GetKeyboardLayout(thread) as usize as u32;
    matches!(layout & 0x3ff, 0x04 | 0x11 | 0x12)
}

unsafe fn ime_state(target: Focus, guard: bool) -> ImeState {
    // 输入法上下文按线程挂在焦点窗口上。Win11 的新版记事本、WinUI / Electron
    // 等 TSF 应用里，子控件的 ImmGetContext 经常拿不到上下文或状态不准，
    // 所以把焦点控件、前台窗口逐个问一遍，任一窗口报告中文态就算中文态。
    let layout_cjk = layout_is_cjk(target);
    let mut seen = [0usize; 3];
    let mut any_context = false;
    let mut open = false;
    let mut cjk = false;
    let mut composing = false;
    for (index, raw) in [target.control, target.window, GetForegroundWindow() as usize]
        .into_iter()
        .enumerate()
    {
        if raw == 0 || seen[..index].contains(&raw) {
            continue;
        }
        seen[index] = raw;
        let window = crate::win::hwnd(raw);
        let context = ImmGetContext(window);
        if context.is_null() {
            continue;
        }
        any_context = true;
        let is_open = ImmGetOpenStatus(context) != 0;
        let mut conversion = 0;
        let mut sentence = 0;
        let conversion_ok = ImmGetConversionStatus(context, &mut conversion, &mut sentence) != 0;
        open |= is_open;
        cjk |= is_open
            && conversion_ok
            && conversion
                & (IME_CMODE_NATIVE | IME_CMODE_FULLSHAPE | IME_CMODE_SYMBOL | IME_CMODE_KATAKANA)
                != 0;
        if guard && ImmGetCompositionStringW(context, GCS_COMPSTR, null_mut(), 0) > 0 {
            composing = true;
        }
        ImmReleaseContext(window, context);
    }
    if any_context {
        return ImeState {
            open: Some(open),
            cjk,
            layout_cjk,
            composing,
        };
    }
    // 所有窗口都拿不到输入法上下文时，靠键盘布局语言兜底判断中文态，
    // 避免“仅在中文输入法下转换”直接失效。
    ImeState {
        open: None,
        cjk: false,
        layout_cjk,
        composing: false,
    }
}

fn rule_output(rule: &serde_json::Value) -> Option<&str> {
    let output = rule["halfwidth"].as_str()?;
    (rule["enabled"].as_bool().unwrap_or(true) && output.chars().count() == 1).then_some(output)
}

fn punctuation_rule(settings: &Settings, key: char, committed: bool) -> Option<&str> {
    let rules = settings.values["punctuation_rules"].as_array()?;
    let exact = |symbol: char| {
        rules.iter().find(|rule| {
            rule["fullwidth"]
                .as_str()
                .is_some_and(|source| source.chars().count() == 1 && source.starts_with(symbol))
        })
    };
    if committed {
        let rule = exact(key).or_else(|| match key {
            '。' => exact('．'),
            '、' => exact('，'),
            _ => None,
        })?;
        return rule_output(rule).filter(|output| !output.starts_with(key));
    }
    rules.iter().find_map(|rule| {
        let output = rule_output(rule)?;
        let source = rule["fullwidth"].as_str()?;
        let mut symbols = source.chars();
        let symbol = symbols.next()?;
        if symbols.next().is_some() {
            return None;
        }
        let physical = match symbol {
            '！'..='～' => char::from_u32(symbol as u32 - 0xfee0),
            '。' => Some('.'),
            '、' => Some('/'),
            _ => None,
        };
        (symbol == key || physical.map_or_else(|| output.starts_with(key), |ch| ch == key))
            .then_some(output)
    })
}

unsafe fn keyboard_char(target: Focus, key: u16, scan: u32) -> Option<char> {
    let shift = key_down(VK_SHIFT);
    let caps = GetKeyState(VK_CAPITAL as i32) & 1 != 0;
    let mut state = [0u8; 256];
    state[VK_SHIFT as usize] = u8::from(shift) * 128;
    state[VK_CAPITAL as usize] = u8::from(caps);
    state[key.min(255) as usize] |= 128;
    let layout = GetKeyboardLayout(GetWindowThreadProcessId(
        crate::win::hwnd(target.control),
        null_mut(),
    ));
    let scan = if scan == 0 {
        MapVirtualKeyW(key as u32, 0)
    } else {
        scan
    };
    let mut out = [0u16; 8];
    let result = ToUnicodeEx(
        key as u32,
        scan,
        state.as_ptr(),
        out.as_mut_ptr(),
        8,
        4,
        layout,
    );
    if result < 0 {
        return None;
    }
    let unicode = (result == 1)
        .then(|| char::from_u32(out[0] as u32))
        .flatten()
        .filter(|c| !c.is_control());
    if unicode.is_some_and(|ch| ch.is_ascii()) {
        return unicode;
    }
    match key {
        65..=90 => Some(if shift ^ caps {
            key as u8 as char
        } else {
            (key as u8).to_ascii_lowercase() as char
        }),
        48..=57 if shift => Some(b")!@#$%^&*("[(key - 48) as usize] as char),
        48..=57 => Some(key as u8 as char),
        VK_SPACE => Some(' '),
        _ => {
            let Some((_, normal, uppercase)) = [
                (VK_OEM_1, ';', ':'),
                (VK_OEM_PLUS, '=', '+'),
                (VK_OEM_COMMA, ',', '<'),
                (VK_OEM_MINUS, '-', '_'),
                (VK_OEM_PERIOD, '.', '>'),
                (VK_OEM_2, '/', '?'),
                (VK_OEM_3, '\x60', '~'),
                (VK_OEM_4, '[', '{'),
                (VK_OEM_5, '\\', '|'),
                (VK_OEM_6, ']', '}'),
                (VK_OEM_7, '\'', '"'),
            ]
            .into_iter()
            .find(|r| r.0 == key) else {
                return unicode;
            };
            Some(if shift { uppercase } else { normal })
        }
    }
}
fn matches_trigger(buffer: &str, trigger: &str) -> bool {
    let Some(start) = buffer.len().checked_sub(trigger.len()) else {
        return false;
    };
    let Some(tail) = buffer.get(start..) else {
        return false;
    };
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    if trigger.chars().all(word) {
        tail.eq_ignore_ascii_case(trigger) && !buffer[..start].chars().next_back().is_some_and(word)
    } else {
        tail == trigger
    }
}

fn expand(raw: &str) -> String {
    let mut time: SYSTEMTIME = unsafe { zeroed() };
    unsafe {
        GetLocalTime(&mut time);
    }
    let date = format!("{:04}-{:02}-{:02}", time.wYear, time.wMonth, time.wDay);
    let clock = format!("{:02}:{:02}:{:02}", time.wHour, time.wMinute, time.wSecond);
    let author = std::env::var("USERNAME").unwrap_or_default();
    let host = std::env::var("COMPUTERNAME").unwrap_or_default();
    let datetime = format!("{date} {clock}");
    let year = format!("{:04}", time.wYear);
    let month = format!("{:02}", time.wMonth);
    let day = format!("{:02}", time.wDay);
    let hour = format!("{:02}", time.wHour);
    let minute = format!("{:02}", time.wMinute);
    let second = format!("{:02}", time.wSecond);
    let mut output = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(pos) = rest.find('$') {
        output.push_str(&rest[..pos]);
        rest = &rest[pos + 1..];
        if let Some(tail) = rest.strip_prefix('$') {
            output.push('$');
            rest = tail;
            continue;
        }
        if let Some(end) = rest.strip_prefix('{').and_then(|s| s.find('}')) {
            let name = &rest[1..1 + end];
            let value = match name.to_ascii_lowercase().as_str() {
                "datetime" | "日期时间" | "now" | "现在" => &datetime,
                "date" | "日期" | "today" | "今天" => &date,
                "time" | "时间" => &clock,
                "year" | "年" | "yyyy" => &year,
                "month" | "月" => &month,
                "day" | "日" | "天" => &day,
                "hour" | "时" | "小时" => &hour,
                "minute" | "分" | "分钟" => &minute,
                "second" | "秒" => &second,
                "author" | "作者" | "user" | "用户" | "username" | "用户名" => &author,
                "pc" | "电脑" | "computer" | "计算机" | "计算机名" | "host" | "hostname"
                | "主机" | "主机名" => &host,
                _ => {
                    output.push('$');
                    continue;
                }
            };
            output.push_str(value);
            rest = &rest[end + 2..];
        } else {
            output.push('$');
        }
    }
    output.push_str(rest);
    output
}

pub fn autostart_enabled() -> bool {
    use windows_sys::core::w;
    use windows_sys::Win32::System::Registry::*;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run"),
            w!("CodePointRust"),
            RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
            null_mut(),
            null_mut(),
            &mut 0,
        ) == 0
    }
}

pub fn autostart(enabled: bool) -> bool {
    use windows_sys::core::w;
    use windows_sys::Win32::System::Registry::*;
    if enabled && std::env::current_exe().is_err() {
        return false;
    }
    unsafe {
        let mut key = null_mut();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run"),
            0,
            KEY_SET_VALUE,
            &mut key,
        ) != 0
        {
            return false;
        }
        let result = if enabled {
            let exe = std::env::current_exe().unwrap();
            let command = wide(&format!("\"{}\" --autostart", exe.display()));
            RegSetValueExW(
                key,
                w!("CodePointRust"),
                0,
                REG_SZ,
                command.as_ptr().cast(),
                (command.len() * 2) as u32,
            )
        } else {
            RegDeleteValueW(key, w!("CodePointRust"))
        };
        RegCloseKey(key);
        result == 0 || (!enabled && result == 2)
    }
}

#[cfg(test)]
mod interaction_tests {
    use super::*;
    #[test]
    fn trigger_survives_buffer_rollover_without_creating_word_boundaries() {
        for prefix in 0..800 {
            let mut typing = Typing::default();
            for ch in "中".repeat(prefix).chars().chain("///".chars()) {
                typing.push(ch);
            }
            assert!(matches_trigger(&typing.buffer, "///"));
            typing.buffer = "x".repeat(prefix + 1);
            typing.push('i');
            typing.push('f');
            assert!(!matches_trigger(&typing.buffer, "if"));
        }
    }

    #[test]
    fn copy_only_is_limited_to_matching_enabled_apps() {
        let s = Settings {
            values: serde_json::json!({"match_mode":"whitelist","app_items":[
                {"process_name":"edit.exe"},
                {"process_name":"edit.exe","window_title":"remote","copy_only":true},
                {"process_name":"other.exe","copy_only":true,"enabled":false}
            ]}),
            path: Default::default(),
        };
        assert_eq!(listed_app(&s,"edit.exe","","local"),Some(false));
        assert_eq!(listed_app(&s,"edit.exe","","remote project"),Some(true));
        assert_eq!(listed_app(&s,"other.exe","","remote"),None);
        assert!(configured_scope(&s,"EDIT.EXE","","Remote"));
        assert!(!configured_scope(&s,"other.exe","",""));
    }

    #[test]
    fn normalization_preserves_disabled_rules_and_multiline_code() {
        let settings = Settings {
            values: serde_json::json!({"punctuation_rules": [
                {"fullwidth":"，","halfwidth":"·"},
                {"fullwidth":"！","halfwidth":"!","enabled":false}
            ]}),
            path: Default::default(),
        };
        assert_eq!(
            normalize(&settings, "Ａ，Ｂ！\r\n\t中文🙂（１２）；"),
            "A·B！\r\n\t中文🙂(12);"
        );
    }

    #[test]
    fn matches_legacy_shortcuts_and_template_aliases() {
        assert!(matches_trigger("  For", "for"));
        assert!(!matches_trigger("Before", "for"));
        assert!(matches_trigger("call ///", "///"));
        assert!(matches_trigger("call {if", "{if"));
        let same = serde_json::json!({"process_name":"notepad.exe","path":"c:/old/notepad.exe","enabled":true});
        assert!(app_matches(
            &same,
            "notepad.exe",
            "c:/new/notepad.exe",
            "Untitled"
        ));
        assert_eq!(
            expand("$${日期}|${计算机名}|${未知}"),
            format!(
                "${{日期}}|{}|${{未知}}",
                std::env::var("COMPUTERNAME").unwrap_or_default()
            )
        );
        assert_eq!(
            parse_hotkey("Ctrl+Alt+;"),
            Some((MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, VK_OEM_1 as u32))
        );
    }

    #[test]
    fn punctuation_matching_respects_enabled_rules_and_custom_outputs() {
        let mut settings = Settings::load(None);
        settings.values["punctuation_rules"] = serde_json::json!([
            {"fullwidth":"，","halfwidth":"·","enabled":true},
            {"fullwidth":"！","halfwidth":"!","enabled":false},
            {"fullwidth":"；","halfwidth":";","enabled":true},
            {"fullwidth":"．","halfwidth":".","enabled":true},
            {"fullwidth":"、","halfwidth":";","enabled":false}
        ]);
        assert_eq!(punctuation_rule(&settings, ',', false), Some("·"));
        assert_eq!(punctuation_rule(&settings, '，', false), Some("·"));
        assert_eq!(punctuation_rule(&settings, '!', false), None);
        assert_eq!(punctuation_rule(&settings, ';', false), Some(";"));
        assert_eq!(punctuation_rule(&settings, '·', false), None);
        assert_eq!(punctuation_rule(&settings, '，', true), Some("·"));
        assert_eq!(punctuation_rule(&settings, ',', true), None);
        assert_eq!(punctuation_rule(&settings, '。', true), Some("."));
        assert_eq!(punctuation_rule(&settings, '、', true), None);
        assert_eq!(punctuation_rule(&settings, '！', true), None);
    }

    #[test]
    fn punctuation_only_requires_confirmed_ime_in_strict_mode() {
        let unknown = ImeState::default();
        let closed = ImeState {
            open: Some(false),
            ..ImeState::default()
        };
        let chinese = ImeState {
            open: Some(true),
            cjk: true,
            ..ImeState::default()
        };
        assert!(unknown.replace(false));
        assert!(!unknown.replace(true));
        assert!(!closed.replace(false));
        assert!(chinese.replace(false));
        assert!(chinese.replace(true));
        // 布局本身就是中日韩输入法时，即使 IMM 状态读不到/读偏也照常替换
        let cjk_layout = ImeState {
            layout_cjk: true,
            ..ImeState::default()
        };
        assert!(cjk_layout.replace(false));
        assert!(cjk_layout.replace(true));
    }
}
