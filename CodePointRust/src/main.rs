#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod clipboard;
mod completion_card;
mod config;
mod dashboard;
mod forms;
mod input;
mod ocr_space;
#[cfg(rapidocr_bundle)]
mod rapidocr;
mod screenshot;
mod surface;
mod translate;
mod update;
mod win;

mod panel;

use clipboard::Entry;
use completion_card::Kind as CompletionKind;
use config::Settings;
use input::{Context, Focus};
use std::{
    cell::RefCell,
    mem::{size_of, zeroed},
    path::PathBuf,
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Sender},
        Arc,
    },
    time::{Duration, Instant},
};
use win::*;
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        System::{DataExchange::*, Threading::*},
        UI::{
            Controls::{
                InitCommonControlsEx, ICC_BAR_CLASSES, ICC_LISTVIEW_CLASSES, ICC_STANDARD_CLASSES,
                INITCOMMONCONTROLSEX,
            },
            Input::KeyboardAndMouse::*,
            Shell::*,
            WindowsAndMessaging::*,
        },
    },
};

const CLASS: *const u16 = w!("CodePointRustMessage");
const WAKE: u32 = WM_APP + 1;
const RESTORE: u32 = WM_APP + 2;
const TRAY: u32 = WM_APP + 3;
const DISMISS_AI: u32 = WM_APP + 4;
const HOTKEYS: [(i32, &str, &str); 10] = [
    (1, "toggle_hotkey", ""),
    (2, "clipboard_history_hotkey", "clipboard_history_enabled"),
    (3, "screenshot_hotkey", "screenshot_hotkey_enabled"),
    (4, "translation_hotkey", "translation_hotkey_enabled"),
    (5, "ai_hotkey", "ai_enabled"),
    (6, "pin_hotkey", "capture_keys_enabled"),
    (7, "pins_toggle_hotkey", "capture_keys_enabled"),
    (8, "ocr_hotkey", "capture_keys_enabled"),
    (9, "copy_ocr_hotkey", "capture_keys_enabled"),
    (10, "save_screen_hotkey", "capture_keys_enabled"),
];
static SELECTING: AtomicBool = AtomicBool::new(false);
static OCR_RUNNING: AtomicBool = AtomicBool::new(false);
static OCR_CANCELLED: AtomicBool = AtomicBool::new(false);

enum Event {
    Selection(Focus, Result<String, clipboard::CopyError>),
    Translation(u64, usize, Result<(String, usize), String>, i32),
    Ocr(u64, Result<screenshot::Ocr, String>),
    Ai(u64, Focus, Option<Result<String, String>>),
    AiDelta(u64, Focus, String),
    Insert(Focus, String, usize, bool, bool),
    Normalize(Focus),
    QuickHint,
    ConnectionTest(Result<String, String>),
    Update(Arc<update::Task>, Result<update::Latest, String>),
    Install(Arc<update::Task>, Result<(), String>),
    Saved(Result<PathBuf, String>),
    InsertionFailed,
    PasteFailed(clipboard::PasteError),
}
type Worker = (Sender<Event>, usize);
struct App {
    hwnd: HWND,
    settings: Settings,
    available_update: Option<update::Latest>,
    sender: Sender<Event>,
    receiver: mpsc::Receiver<Event>,
    hook: HHOOK,
    taskbar: u32,
    panel: HWND,
    generation: u64,
    ocr_generation: u64,
    ocr_destination: Option<OcrDestination>,
    ai_generation: u64,
    ai_origin: Option<Focus>,
    ai_cancellation: Option<Arc<AtomicBool>>,
    translation_origin: usize,
    translation_is_ocr: bool,
    overlay_text: String,
    overlay_pending: u32,
    history: Vec<Entry>,
    saved: Vec<(i32, u32, u32)>,
    conflicts: Vec<String>,
    clipboard_sequence: u32,
    clipboard_retries: u8,
    tray: bool,
    pending_ai: Option<String>,
    hotkeys_suspended: bool,
}
thread_local! {static APP:RefCell<Option<App>>=const{RefCell::new(None)};}
fn with_app<T>(f: impl FnOnce(&App) -> T) -> Option<T> {
    APP.with(|a| a.try_borrow().ok().and_then(|a| a.as_ref().map(f)))
}
fn update<T>(f: impl FnOnce(&mut App) -> T) -> Option<T> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f)))
}
fn with_settings<T>(f: impl FnOnce(&Settings) -> T) -> Option<T> {
    with_app(|a| f(&a.settings))
}
fn host() -> HWND {
    with_app(|a| a.hwnd).unwrap_or(null_mut())
}
fn settings() -> Option<Settings> {
    with_settings(Clone::clone)
}
fn worker() -> Option<Worker> {
    with_app(|a| (a.sender.clone(), a.hwnd as usize))
}
fn post(worker: &Worker, event: Event) {
    if worker.0.send(event).is_ok() {
        unsafe {
            PostMessageW(hwnd(worker.1), WAKE, 0, 0);
        }
    }
}
pub unsafe fn show_error(error: &str) {
    let owner = dashboard::handle();
    owner_box(owner, "码点助手", error, MB_OK | MB_ICONINFORMATION);
}
fn tooltip(text: &str) -> [u16; 128] {
    let mut out = [0; 128];
    for (i, c) in text.encode_utf16().take(127).enumerate() {
        out[i] = c;
    }
    out
}
unsafe fn notify(body: &str) {
    let Some((window, visible)) = with_app(|a| (a.hwnd, a.tray)) else {
        return;
    };
    if !visible {
        return;
    }
    let mut icon: NOTIFYICONDATAW = zeroed();
    icon.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    icon.hWnd = window;
    icon.uID = 1;
    icon.uFlags = NIF_INFO;
    for (i, c) in body.encode_utf16().take(255).enumerate() {
        icon.szInfo[i] = c;
    }
    for (i, c) in "码点助手".encode_utf16().enumerate() {
        icon.szInfoTitle[i] = c;
    }
    icon.dwInfoFlags = NIIF_INFO | NIIF_RESPECT_QUIET_TIME;
    Shell_NotifyIconW(NIM_MODIFY, &icon);
}
unsafe fn tray(add: bool) {
    let Some((hwnd, enabled)) = with_app(|a| (a.hwnd, a.settings.on("global_enabled"))) else {
        return;
    };
    let mut icon: NOTIFYICONDATAW = zeroed();
    icon.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    icon.hWnd = hwnd;
    icon.uID = 1;
    icon.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    icon.uCallbackMessage = TRAY;
    icon.hIcon = LoadIconW(instance(), 1 as *const u16);
    icon.szTip = tooltip(if enabled {
        "码点助手 2.1"
    } else {
        "码点助手 2.1（已暂停）"
    });
    let ok = Shell_NotifyIconW(if add { NIM_ADD } else { NIM_MODIFY }, &icon) != 0;
    update(|a| a.tray = ok);
}
unsafe fn tray_menu(hwnd: HWND) {
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }
    let active = with_settings(|s| s.on("global_enabled")).unwrap_or(false);
    for (id, title) in [
        (1, "打开码点助手"),
        (3, "剪贴板历史"),
        (4, "截图"),
        (7, "贴出剪贴板内容"),
        (8, "显示或隐藏全部贴图"),
        (5, "文本翻译"),
        (2, if active { "暂停" } else { "恢复" }),
        (6, "退出"),
    ] {
        AppendMenuW(menu, MF_STRING, id, wide(title).as_ptr());
    }
    let origin = input::focus();
    let mut p: POINT = zeroed();
    GetCursorPos(&mut p);
    SetForegroundWindow(hwnd);
    let id = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_NONOTIFY,
        p.x,
        p.y,
        0,
        hwnd,
        null(),
    );
    DestroyMenu(menu);
    PostMessageW(hwnd, WM_NULL, 0, 0);
    match id {
        1 => dashboard::show(),
        2 => toggle(),
        3 => history(origin),
        4 => screenshot::start(),
        5 => open_translation("", false, false, 0),
        6 => quit(),
        7 => screenshot::pin_clipboard(),
        8 => screenshot::toggle_pins(),
        _ => {}
    }
}
fn hotkey_specs(settings: &Settings) -> Result<Vec<(i32, u32, u32)>, String> {
    let mut result = Vec::new();
    for (id, name, enabled) in HOTKEYS {
        if !enabled.is_empty() && !settings.on(enabled) {
            continue;
        }
        let input = settings.text(name);
        if input.is_empty() && id == 1 {
            continue;
        }
        let (mods, key) =
            input::parse_hotkey(input).ok_or_else(|| format!("无法识别快捷键 {input}"))?;
        if mods & !MOD_NOREPEAT == MOD_CONTROL && matches!(key, 67 | 86 | 88)
            || result.iter().any(|&(_, m, k)| m == mods && k == key)
        {
            return Err(format!("快捷键 {input} 重复或与系统复制、粘贴冲突"));
        }
        result.push((id, mods, key));
    }
    Ok(result)
}
unsafe fn bind(hwnd: HWND, specs: &[(i32, u32, u32)]) -> (Vec<(i32, u32, u32)>, Vec<i32>) {
    let mut registered = Vec::new();
    let mut conflict = Vec::new();
    for &(id, mods, key) in specs {
        if RegisterHotKey(hwnd, id, mods, key) != 0 {
            registered.push((id, mods, key));
        } else {
            conflict.push(id);
        }
    }
    (registered, conflict)
}
fn valid_hotkeys(settings: &Settings) -> Vec<(i32, u32, u32)> {
    HOTKEYS
        .into_iter()
        .filter_map(|(id, key, enabled)| {
            if !enabled.is_empty() && !settings.on(enabled) {
                return None;
            }
            let (mods, vk) = input::parse_hotkey(settings.text(key))?;
            if mods & !MOD_NOREPEAT == MOD_CONTROL && matches!(vk, 67 | 86 | 88) {
                return None;
            }
            Some((id, mods, vk))
        })
        .collect()
}

fn hotkey_label(settings: &Settings, id: i32) -> Option<String> {
    let (_, key, _) = HOTKEYS.iter().find(|entry| entry.0 == id)?;
    Some(settings.text(key).to_owned())
}

unsafe fn recover_hotkeys() {
    let Some((window, current, specs)) = with_app(|a| {
        (!a.hotkeys_suspended).then(|| (a.hwnd, a.saved.clone(), valid_hotkeys(&a.settings)))
    })
    .flatten() else {
        return;
    };
    let pending: Vec<_> = specs
        .into_iter()
        .filter(|entry| !current.contains(entry))
        .collect();
    if pending.is_empty() {
        return;
    }
    let (added, failed) = bind(window, &pending);
    if !added.is_empty() {
        update(|a| {
            a.saved.extend(added);
            a.conflicts = failed
                .into_iter()
                .filter_map(|id| hotkey_label(&a.settings, id))
                .collect();
        });
    }
}
pub fn key_blocked(setting: &str) -> bool {
    with_app(|a| {
        HOTKEYS
            .iter()
            .find(|entry| entry.1 == setting)
            .is_some_and(|&(id, _, enabled)| {
                !a.hotkeys_suspended
                    && (enabled.is_empty() || a.settings.on(enabled))
                    && !a.settings.text(setting).is_empty()
                    && !a.saved.iter().any(|entry| entry.0 == id)
            })
    })
    .unwrap_or(false)
}
pub fn conflict_text() -> Option<String> {
    with_app(|a| (!a.conflicts.is_empty()).then(|| a.conflicts.join("、"))).flatten()
}
pub unsafe fn with_hotkeys_released<T>(run: impl FnOnce() -> T) -> T {
    let Some((window, registered, paused)) = update(|a| {
        (
            a.hwnd,
            a.saved.clone(),
            std::mem::replace(&mut a.hotkeys_suspended, true),
        )
    }) else {
        return run();
    };
    for &(id, _, _) in &registered {
        UnregisterHotKey(window, id);
    }
    let output = run();
    if host() == window {
        let (rebound, failed) = bind(window, &registered);
        update(|a| {
            a.saved = rebound;
            a.hotkeys_suspended = paused;
            for failed in failed {
                if let Some(name) = hotkey_label(&a.settings, failed) {
                    a.conflicts.push(name);
                }
            }
        });
    }
    output
}

fn apply_settings(new: Settings) -> Result<(), String> {
    let specs = hotkey_specs(&new)?;
    let (window, registered, previous, test_mode) = with_app(|a| {
        (
            a.hwnd,
            a.saved.clone(),
            a.settings.clone(),
            a.hotkeys_suspended,
        )
    })
    .ok_or("应用正在退出")?;
    let old_specs = hotkey_specs(&previous).unwrap_or_default();
    let unchanged = specs == old_specs;
    let dropped: Vec<_> = registered
        .iter()
        .copied()
        .filter(|entry| !specs.contains(entry))
        .collect();
    let kept: Vec<_> = registered
        .iter()
        .copied()
        .filter(|entry| specs.contains(entry))
        .collect();
    let added: Vec<_> = specs
        .iter()
        .copied()
        .filter(|entry| !old_specs.contains(entry))
        .collect();
    unsafe {
        let (saved, bound) = if unchanged || test_mode {
            (registered.clone(), Vec::new())
        } else {
            for &(id, _, _) in &dropped {
                UnregisterHotKey(window, id);
            }
            let (bound, failures) = bind(window, &added);
            if let Some(&id) = failures.first() {
                for &(id, _, _) in &bound {
                    UnregisterHotKey(window, id);
                }
                let (restored, _) = bind(window, &dropped);
                update(|a| a.saved = kept.into_iter().chain(restored).collect());
                let key = HOTKEYS
                    .iter()
                    .find(|x| x.0 == id)
                    .map(|x| x.1)
                    .unwrap_or("");
                return Err(format!("{} 已被其他程序占用", new.text(key)));
            }
            (
                kept.iter().copied().chain(bound.iter().copied()).collect(),
                bound,
            )
        };
        if let Err(error) = new.save(None) {
            if !unchanged && !test_mode {
                for &(id, _, _) in &bound {
                    UnregisterHotKey(window, id);
                }
                let (restored, _) = bind(window, &dropped);
                update(|a| a.saved = kept.into_iter().chain(restored).collect());
            }
            return Err(error);
        }
        if new.on("enable_auto_startup") != previous.on("enable_auto_startup")
            && !input::autostart(new.on("enable_auto_startup"))
        {
            notify("开机启动设置写入失败，请检查账户权限。");
        }
        #[cfg(rapidocr_bundle)]
        rapidocr::configure(&new);
        let enables_history = new.on("clipboard_history_enabled");
        let enables_translation = new.on("translation_hotkey_enabled");
        let enabled = new.on("global_enabled");
        let engines = translate::engine_mask(&new);
        let engines_changed = engines != translate::engine_mask(&previous);
        update(|a| {
            if engines_changed {
                a.generation = a.generation.wrapping_add(1);
            }
            a.settings = new;
            a.saved = saved;
            if !enables_history {
                a.history.clear();
            }
            if !test_mode {
                a.conflicts = specs
                    .iter()
                    .filter(|entry| !a.saved.contains(entry))
                    .filter_map(|entry| {
                        HOTKEYS
                            .iter()
                            .find(|row| row.0 == entry.0)
                            .map(|row| a.settings.text(row.1).to_owned())
                    })
                    .collect();
            }
        });
        if !enabled || !enables_history {
            surface::hide_history();
        }
        if !enabled || !enables_translation {
            dismiss_translation();
        }
        if !enabled {
            completion_card::hide_ai();
            clear_ai();
        }
        input::invalidate_scope();
        if !enabled
            || with_settings(|s| {
                !s.on("quick_action_enabled")
                    || s.values["quick_actions"] != previous.values["quick_actions"]
                    || s.values["app_items"] != previous.values["app_items"]
                    || s.values["match_mode"] != previous.values["match_mode"]
            })
            .unwrap_or(true)
        {
            input::cancel_quick();
        }
        if engines_changed {
            panel::set_engines(engines as usize);
            if let Some(settings) = settings() {
                translation_notice(engines, &settings, false);
            }
        }
        completion_card::refresh();
        tray(false);
    }
    Ok(())
}
unsafe fn toggle() {
    if let Some(mut new) = settings() {
        new.set("global_enabled", !new.on("global_enabled"));
        if let Err(error) = apply_settings(new) {
            notify(&error);
        } else {
            dashboard::external_update();
        }
    }
}
pub unsafe fn quit() {
    PostMessageW(host(), WM_CLOSE, 0, 0);
}
pub fn ai_input_changed() {
    cancel_ai(None);
}
fn reset_ai(app: &mut App) -> u64 {
    app.ai_generation = app.ai_generation.wrapping_add(1);
    app.ai_origin = None;
    if let Some(cancelled) = app.ai_cancellation.take() {
        cancelled.store(true, Ordering::Release);
    }
    app.pending_ai = None;
    app.ai_generation
}
fn clear_ai() {
    update(reset_ai);
}
fn cancel_ai(target: Option<Focus>) -> bool {
    let generation = update(|app| {
        app.ai_origin
            .filter(|origin| target.is_none_or(|target| target == *origin))?;
        Some(reset_ai(app))
    })
    .flatten();
    if let Some(generation) = generation {
        unsafe { PostMessageW(host(), DISMISS_AI, generation as usize, 0) };
        true
    } else {
        false
    }
}
pub unsafe fn escape(target: Focus) -> bool {
    if cancel_ai(Some(target)) {
        return true;
    }
    if let Some((panel, origin)) = with_app(|a| (a.panel, a.translation_origin)) {
        if origin != 0 && origin == target.window && IsWindowVisible(panel) != 0 {
            PostMessageW(panel, WM_CLOSE, 0, 0);
            return true;
        }
    }
    if let Some(snip) = screenshot::window() {
        let panel = with_app(|a| a.panel).unwrap_or(null_mut());
        if target.window == snip as usize
            || (!panel.is_null() && target.window == panel as usize)
        {
            PostMessageW(snip, WM_KEYDOWN, VK_ESCAPE as usize, 0);
            return true;
        }
    }
    false
}
pub unsafe fn accept_ai(target: Focus) -> bool {
    let pending = update(|a| {
        if a.ai_origin != Some(target) {
            return None;
        }
        let text = a.pending_ai.take()?;
        let as_paste = a.settings.text("ai_insert_mode") == "paste";
        reset_ai(a);
        Some((text, as_paste))
    })
    .flatten();
    if let Some((text, as_paste)) = pending {
        completion_later(target, text, 0, as_paste, false);
        return true;
    }
    with_app(|a| a.ai_origin == Some(target) && a.ai_cancellation.is_some()).unwrap_or(false)
}
pub fn completion_later(
    target: Focus,
    text: String,
    erase: usize,
    as_paste: bool,
    preserve_shift: bool,
) {
    if let Some(worker) = worker() {
        post(
            &worker,
            Event::Insert(target, text, erase, as_paste, preserve_shift),
        );
    }
}
pub fn replace_key_later(target: Focus, text: String, preserve_shift: bool) {
    if let Some(worker) = worker() {
        post(
            &worker,
            Event::Insert(target, text, 0, false, preserve_shift),
        );
    }
}
pub fn test_connection() {
    let Some((settings, worker)) = settings().zip(worker()) else {
        return;
    };
    std::thread::spawn(move || {
        let result = if settings.text("ai_provider") == "mock" {
            Ok("本地演练可用".into())
        } else {
            translate::chat(&settings, "回答 OK。", "CodePoint connection test")
                .map(|_| "已连接到配置的 AI 服务".into())
        };
        post(&worker, Event::ConnectionTest(result));
    });
}
pub fn check_update(manual: bool) {
    let Some(worker) = worker() else {
        return;
    };
    let Some(task) = (unsafe { update::Task::begin(manual, false) }) else {
        return;
    };
    std::thread::spawn(move || {
        let result = update::fetch(&task);
        post(&worker, Event::Update(task, result));
    });
}
unsafe fn save_ignored_update(tag: &str) {
    let Some(mut s) = settings() else {
        return;
    };
    if s.text("ignored_update") == tag {
        return;
    }
    s.set("ignored_update", serde_json::json!(tag));
    if apply_settings(s).is_ok() {
        dashboard::external_update();
    }
}
pub fn has_available_update() -> bool {
    with_app(|a| a.available_update.is_some()).unwrap_or(false)
}

pub unsafe fn open_available_update() {
    if update::Task::focus_active() {
        return;
    }
    if let Some(latest) = with_app(|a| a.available_update.clone()).flatten() {
        confirm_update(latest);
    }
}

unsafe fn handle_update(manual: bool, result: Result<update::Latest, String>) {
    if let Ok(latest) = &result {
        update(|a| {
            a.available_update = latest
                .show_badge(a.settings.text("ignored_update"))
                .then(|| latest.clone());
        });
        dashboard::refresh_update_badge();
    }
    // A startup check must never create a dialog, activate a window or install.
    if !manual {
        return;
    }
    match result {
        Ok(latest) if latest.newer => confirm_update(latest),
        Ok(latest) => {
            let text = format!(
                "当前版本 {}，{}最新发布 {}。暂无可用更新。",
                update::current(),
                if latest.mirror {
                    "镜像显示的"
                } else {
                    "GitHub "
                },
                latest.tag
            );
            owner_box(
                host(),
                "检查更新",
                &text,
                MB_OK | MB_ICONINFORMATION | MB_TOPMOST,
            );
        }
        Err(error) => {
            let text = format!("检查更新失败：{error}");
            owner_box(
                host(),
                "检查更新",
                &text,
                MB_OK | MB_ICONWARNING | MB_TOPMOST,
            );
        }
    }
}

unsafe fn confirm_update(latest: update::Latest) {
    let was_ignored = with_settings(|s| s.text("ignored_update").trim() == latest.tag)
        .unwrap_or(false);
    let text = format!(
        "发现新版本 {}（当前 {}）。请先保存工作，更新会关闭截图和钉图窗口。\n\n是(Y)：自动下载、校验、安装并重启\n否(N)：忽略此版本，不再提示\n取消：稍后再说",
        latest.tag,
        update::current()
    );
    match owner_box(
        dashboard::handle(),
        "发现新版本",
        &text,
        MB_YESNOCANCEL | MB_ICONINFORMATION | MB_TOPMOST | MB_SETFOREGROUND,
    ) {
        IDYES => {
            if was_ignored {
                save_ignored_update("");
            }
            if let Some(worker) = worker() {
                let Some(task) = update::Task::begin(true, true) else {
                    return;
                };
                std::thread::spawn(move || {
                    let result = update::install(&latest, &task);
                    post(&worker, Event::Install(task, result));
                });
            }
        }
        IDNO => {
            save_ignored_update(&latest.tag);
            update(|a| a.available_update = None);
            dashboard::refresh_update_badge();
        }
        _ => {}
    }
}
pub fn quick_hint() {
    if let Some(worker) = worker() {
        post(&worker, Event::QuickHint);
    }
}
pub fn queue_normalize(target: Focus) -> bool {
    // Only intercept if the current clipboard contains editable text.
    if unsafe { IsClipboardFormatAvailable(13) } == 0 {
        return false;
    }
    if let Some(worker) = worker() {
        post(&worker, Event::Normalize(target));
        true
    } else {
        false
    }
}
pub unsafe fn copy_text(value: &str) -> bool {
    clipboard::put(host(), &[Entry::text(value)], None)
}
unsafe fn copy_only_target(origin: Focus) -> bool {
    origin.pid != 0 && with_settings(|s| input::copy_only(s, origin)).unwrap_or(true)
}

unsafe fn history(origin: Focus) {
    let Some(entries) = with_app(|a| {
        a.settings
            .on("clipboard_history_enabled")
            .then(|| a.history.clone())
    })
    .flatten() else {
        return;
    };
    let origin = if copy_only_target(origin) { Focus::default() } else { origin };
    surface::show_history(entries, origin);
}
unsafe fn capture_history(hwnd: HWND) {
    let sequence = GetClipboardSequenceNumber();
    let enabled = with_app(|app| {
        sequence != app.clipboard_sequence
            && app.settings.on("clipboard_history_enabled")
            && app.settings.on("global_enabled")
    })
    .unwrap_or(false);
    if !enabled {
        return;
    }
    if clipboard::restored_sequence(sequence)
        || SELECTING.load(Ordering::Acquire)
        || (clipboard::temporary() && GetClipboardOwner() == hwnd)
    {
        update(|app| app.clipboard_sequence = sequence);
        return;
    }
    let Some(entry) = clipboard::capture(hwnd) else {
        // Some writers still hold the clipboard when the notification arrives.
        let retry = update(|app| {
            let retry = app.clipboard_retries > 0;
            app.clipboard_retries = app.clipboard_retries.saturating_sub(1);
            retry
        })
        .unwrap_or(false);
        if retry {
            SetTimer(hwnd, 4, 40, None);
        }
        return;
    };
    update(|app| {
        app.clipboard_sequence = sequence;
        clipboard::push(&mut app.history, entry);
    });
    surface::sync_history();
}

pub fn history_count() -> usize {
    with_app(|a| a.history.len()).unwrap_or(0)
}
pub fn remove_history_entry(entry: &Entry) {
    update(|a| a.history.retain(|item| item != entry));
}
pub fn clear_history() {
    update(|a| a.history.clear());
    unsafe {
        surface::hide_history();
    }
}
pub unsafe fn history_from_settings() {
    history(Focus::default());
}
pub unsafe fn paste_history(entry: Entry, origin: Focus) {
    let owner = host();
    if origin.window == 0 || origin.pid == GetCurrentProcessId() || copy_only_target(origin) {
        if clipboard::put(owner, &[entry], None) {
            notify("已复制到系统剪贴板。");
        } else {
            notify("剪贴板正在使用，复制失败，请重试。");
        }
        return;
    }
    let window = hwnd(origin.window);
    SetForegroundWindow(window);
    let Some(worker) = worker() else {
        return;
    };
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(55));
        unsafe {
            if input::focus() != origin {
                if clipboard::put(hwnd(worker.1), &[entry], None) {
                    PostMessageW(hwnd(worker.1), WM_APP + 6, 0, 0);
                } else {
                    post(&worker, Event::PasteFailed(clipboard::PasteError::Busy));
                }
            } else if let Err(error) = clipboard::paste_history(hwnd(worker.1), origin, entry) {
                post(&worker, Event::PasteFailed(error));
            }
        }
    });
}
pub unsafe fn open_translation(text: &str, automatic: bool, ocr: bool, origin: usize) {
    let Some(s) = settings() else {
        return;
    };
    let area = work_area();
    update(|a| {
        a.translation_origin = origin;
        a.translation_is_ocr = ocr;
        a.overlay_pending = 0;
        a.generation = a.generation.wrapping_add(1);
    });
    let engines = translate::engine_mask(&s);
    translation_notice(engines, &s, false);
    panel::open(
        wide(text).as_ptr(),
        engines as usize,
        translate::target(text),
        area,
        automatic,
        ocr,
    );
}
unsafe fn translation_notice(mask: u32, settings: &Settings, sent: bool) {
    let notice = match mask.count_ones() {
        0 => "请先勾选翻译引擎".into(),
        n => {
            let verb = if sent {
                "原文发送至"
            } else {
                "翻译时发送至"
            };
            if n == 1 {
                let host = translate::destination(mask.trailing_zeros() as usize, settings);
                format!("{verb} {host}")
            } else {
                format!("{verb} {n} 个已启用的翻译服务")
            }
        }
    };
    panel::cp_notice(wide(&notice).as_ptr());
}
unsafe fn dismiss_translation() {
    if let Some(panel) = with_app(|a| a.panel) {
        if IsWindowVisible(panel) != 0 {
            PostMessageW(panel, WM_CLOSE, 0, 0);
        }
    }
}
unsafe fn read_selection(origin: Focus) {
    if origin.pid == 0
        || origin.pid == GetCurrentProcessId()
        || SELECTING.swap(true, Ordering::AcqRel)
    {
        return;
    }
    let Some(worker) = worker() else {
        SELECTING.store(false, Ordering::Release);
        return;
    };
    let manual = copy_only_target(origin);
    std::thread::spawn(move || {
        let value = unsafe {
            match input::context(origin, false) {
                Context::Text { selection, .. } if !selection.trim().is_empty() => Ok(selection),
                Context::Protected => Err(clipboard::CopyError::FocusChanged),
                _ if manual => Err(clipboard::CopyError::Denied),
                _ => {
                    let class = input::class_name(hwnd(origin.control));
                    let root = input::class_name(hwnd(origin.window));
                    if class.contains("Console")
                        || class.contains("CASCADIA")
                        || root.contains("Console")
                        || root.contains("CASCADIA")
                    {
                        Err(clipboard::CopyError::Denied)
                    } else {
                        clipboard::copy_selection(hwnd(worker.1), origin)
                    }
                }
            }
        };
        SELECTING.store(false, Ordering::Release);
        post(
            &worker,
            Event::Selection(origin, value.map(|text| text.trim().to_owned())),
        );
    });
}
extern "system" fn panel_event(
    action: i32,
    engine: i32,
    source: i32,
    target: i32,
    value: *const u16,
) -> i32 {
    unsafe {
        let get_text = || {
            if value.is_null() {
                return String::new();
            }
            let mut len = 0;
            while *value.add(len) != 0 && len < 1000000 {
                len += 1;
            }
            String::from_utf16_lossy(std::slice::from_raw_parts(value, len))
        };
        match action {
            0 => {
                update(|a| {
                    a.translation_origin = 0;
                    a.generation = a.generation.wrapping_add(1);
                });
                1
            }
            2 => i32::from(copy_text(&get_text())),
            4 => {
                if screenshot::is_open() {
                    screenshot::remove_overlay();
                    screenshot::apply_overlay(get_text());
                    1
                } else {
                    0
                }
            }
            3 => {
                let Some(mut s) = settings() else {
                    return 0;
                };
                let mask = engine as u32 & translate::ENGINE_MASK;
                s.set("translation_engines", translate::enabled_ids(mask));
                match apply_settings(s) {
                    Ok(()) => {
                        dashboard::external_update();
                        1
                    }
                    Err(error) => {
                        notify(&error);
                        0
                    }
                }
            }
            1 => {
                let Some((worker, (s, generation))) = worker().zip(update(|a| {
                    a.generation = a.generation.wrapping_add(1);
                    (Arc::new(a.settings.clone()), a.generation)
                })) else {
                    return 0;
                };
                let mask = engine as u32 & translate::engine_mask(&s);
                let value: Arc<str> = get_text().into();
                if mask == 0 || value.trim().is_empty() {
                    return 0;
                }
                translation_notice(mask, &s, true);
                for index in 0..translate::ENGINES.len() {
                    if mask & (1 << index) == 0 {
                        continue;
                    }
                    let (worker, s, value) = (worker.clone(), s.clone(), value.clone());
                    std::thread::spawn(move || {
                        let started = Instant::now();
                        let result = translate::translate(
                            &value,
                            index,
                            source as usize,
                            target as usize,
                            &s,
                        );
                        post(
                            &worker,
                            Event::Translation(
                                generation,
                                index,
                                result,
                                started.elapsed().as_millis() as i32,
                            ),
                        );
                    });
                }
                1
            }
            _ => 0,
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum OcrDestination {
    Overlay,
    Panel,
    Read,
    Copy,
}

unsafe fn deliver_ocr(destination: OcrDestination, text: &str) {
    match destination {
        OcrDestination::Panel => open_translation(text, true, true, 0),
        OcrDestination::Read => open_translation(text, false, true, 0),
        OcrDestination::Overlay => start_overlay_translation(text),
        OcrDestination::Copy => {
            screenshot::enable_text_selection(text);
            copy_ocr_text(text);
        }
    }
}

unsafe fn copy_snippet(text: &str) {
    if text.is_empty() {
        return;
    }
    let plain = text.replace("\r\n", "\n").replace('\n', "\r\n");
    if !copy_text(&plain) {
        notify("剪贴板正在使用，请重试复制。");
    }
}

unsafe fn copy_ocr_text(text: &str) {
    copy_snippet(text);
}

unsafe fn request_ocr(destination: OcrDestination) {
    // A second click during recognition changes where the same result goes.
    let pending = update(|app| {
        if app.ocr_destination.is_some() {
            app.ocr_destination = Some(destination);
            return true;
        }
        false
    })
    .unwrap_or(false);
    if pending {
        return;
    }
    if let Some(text) = with_app(|app| app.overlay_text.clone()).filter(|text| !text.is_empty()) {
        deliver_ocr(destination, &text);
        return;
    }
    let Some(image) = screenshot::ocr_image() else {
        return;
    };
    let Some(worker) = worker() else {
        return;
    };
    enum Engine {
        Windows,
        #[cfg(rapidocr_bundle)]
        Rapid,
        Space(String),
    }
    let engine = with_settings(|s| match s.text("ocr_engine") {
        #[cfg(rapidocr_bundle)]
        "rapidocr" => Ok(Engine::Rapid),
        "ocr_space" => {
            ocr_space::api_key(s.text("ocr_space_api_key")).map(|key| Engine::Space(key.to_owned()))
        }
        _ => Ok(Engine::Windows),
    });
    let engine = match engine {
        Some(Ok(engine)) => engine,
        Some(Err(error)) => {
            unsafe { notify(&error) };
            return;
        }
        None => return,
    };
    if OCR_RUNNING.swap(true, Ordering::AcqRel) {
        unsafe { notify("正在识别，请稍候。") };
        return;
    }
    let generation = update(|a| {
        a.generation = a.generation.wrapping_add(1);
        a.overlay_pending = 0;
        OCR_CANCELLED.store(false, Ordering::Release);
        a.ocr_destination = Some(destination);
        a.ocr_generation = a.ocr_generation.wrapping_add(1);
        a.ocr_generation
    })
    .unwrap_or(0);
    if destination == OcrDestination::Copy {
        screenshot::refresh();
    } else {
        notify(match &engine {
            Engine::Windows => "Windows OCR 正在识别…",
            #[cfg(rapidocr_bundle)]
            Engine::Rapid => "RapidOCR 正在识别…",
            Engine::Space(_) => "正在上传选区到 OCR.Space 识别…",
        });
    }
    std::thread::spawn(move || {
        let result = match engine {
            Engine::Windows => screenshot::recognize_bands(image, screenshot::recognize),
            #[cfg(rapidocr_bundle)]
            Engine::Rapid => rapidocr::recognize(image),
            Engine::Space(key) => ocr_space::recognize(image, &key),
        };
        OCR_RUNNING.store(false, Ordering::Release);
        post(&worker, Event::Ocr(generation, result));
    });
}
fn start_overlay_translation(text: &str) {
    let Some((worker, (s, generation))) = worker().zip(update(|a| {
        a.generation = a.generation.wrapping_add(1);
        a.overlay_pending = 0;
        (Arc::new(a.settings.clone()), a.generation)
    })) else {
        return;
    };
    let mask = translate::engine_mask(&s);
    let value: Arc<str> = text.into();
    if mask == 0 || value.trim().is_empty() {
        unsafe { open_translation(text, false, true, 0) };
        return;
    }
    update(|a| a.overlay_pending = mask.count_ones());
    let target = translate::target(text);
    for index in 0..translate::ENGINES.len() {
        if mask & (1 << index) == 0 {
            continue;
        }
        let (worker, s, value) = (worker.clone(), s.clone(), value.clone());
        std::thread::spawn(move || {
            let started = Instant::now();
            let result = translate::translate(&value, index, 0, target, &s);
            post(
                &worker,
                Event::Translation(
                    generation,
                    index,
                    result,
                    started.elapsed().as_millis() as i32,
                ),
            );
        });
    }
}
pub fn cancel_ocr() {
    OCR_CANCELLED.store(true, Ordering::Release);
    update(|a| {
        a.ocr_generation = a.ocr_generation.wrapping_add(1);
        a.ocr_destination = None;
        a.overlay_text.clear();
        if a.overlay_pending > 0 {
            a.generation = a.generation.wrapping_add(1);
            a.overlay_pending = 0;
        }
    });
    if with_app(|a| a.translation_is_ocr).unwrap_or(false) {
        unsafe {
            dismiss_translation();
        }
    }
}
unsafe fn ai(origin: Focus) {
    let Some(settings) = settings() else {
        return;
    };
    if origin.pid == GetCurrentProcessId()
        || origin.pid == 0
        || settings.on("ai_scope_limited") && !input::in_scope(&settings, origin)
    {
        return;
    }
    let Some(worker) = worker() else {
        return;
    };
    completion_card::hide();
    input::cancel_quick();
    let cancelled = Arc::new(AtomicBool::new(false));
    let generation = update(|a| {
        let generation = reset_ai(a);
        a.ai_origin = Some(origin);
        a.ai_cancellation = Some(cancelled.clone());
        generation
    })
    .unwrap_or(0);
    completion_card::show(origin, "", CompletionKind::Waiting, &settings);
    std::thread::spawn(move || {
        let context = unsafe { input::context(origin, true) };
        let mut last_update = None::<Instant>;
        let mut progress = |text: &str| {
            if cancelled.load(Ordering::Acquire) {
                return false;
            }
            if !text.is_empty()
                && last_update.is_none_or(|at| at.elapsed() >= Duration::from_millis(42))
            {
                last_update = Some(Instant::now());
                post(&worker, Event::AiDelta(generation, origin, text.to_owned()));
            }
            true
        };
        if !progress("") {
            return;
        }
        let result = match context {
            Context::Text {
                selection,
                prefix,
                suffix,
            } => Some(if !selection.trim().is_empty() {
                if settings.text("ai_provider") == "mock" {
                    Ok(selection.trim().to_owned())
                } else {
                    translate::chat_stream(&settings,"按用户选中的文本或需求补全或改写代码。只输出可直接插入的内容，不使用 Markdown 代码围栏。",&selection,&mut progress)
                }
            } else if settings.number("ai_context_lines") < 1.0 || prefix.trim().is_empty() {
                Err("未读到光标前的文字，请先选中代码。".into())
            } else if settings.text("ai_provider") == "mock" {
                Ok("\n// CodePoint AI 补全预览".into())
            } else {
                let n = settings.number("ai_context_lines").clamp(1.0, 30.0) as usize;
                let lines: Vec<&str> = prefix.lines().collect();
                let kept = lines[lines.len().saturating_sub(n)..].join("\n");
                let max = settings.number("ai_prefix_max_chars").clamp(0.0, 6000.0) as usize;
                let start = kept
                    .char_indices()
                    .rev()
                    .nth(max.saturating_sub(1))
                    .map(|(i, _)| i)
                    .unwrap_or(0);
                let tail: String = suffix
                    .lines()
                    .take(settings.number("ai_suffix_lines").clamp(0.0, 20.0) as usize)
                    .collect::<Vec<_>>()
                    .join("\n")
                    .chars()
                    .take(settings.number("ai_suffix_max_chars").clamp(0.0, 6000.0) as usize)
                    .collect();
                if settings.on("ai_fim_enabled") {
                    translate::complete(&settings, &kept[start..], &tail, &mut progress)
                } else {
                    translate::chat(
                        &settings,
                        "续写光标前的代码。只返回需要插入的新代码，保留缩进。",
                        &kept[start..],
                    )
                }
            }),
            Context::Protected => None,
            Context::Unavailable => Some(Err("无法读取此编辑器的上下文。".into())),
        };
        post(&worker, Event::Ai(generation, origin, result));
    });
}
fn ai_current(generation: u64, origin: Focus) -> bool {
    with_app(|a| a.ai_generation == generation && a.ai_origin == Some(origin)).unwrap_or(false)
}
unsafe fn drain() {
    while let Some(event) = with_app(|a| a.receiver.try_recv().ok()).flatten() {
        match event {
            Event::Selection(origin, result) => {
                let active = input::focus();
                if active.window != origin.window
                    || active.pid != origin.pid
                    || !with_settings(|s| {
                        s.on("global_enabled") && s.on("translation_hotkey_enabled")
                    })
                    .unwrap_or(false)
                {
                    continue;
                }
                match result {
                    Ok(text) => open_translation(&text, true, false, origin.window),
                    Err(clipboard::CopyError::Denied) if copy_only_target(origin) => {
                        open_translation("", false, false, origin.window)
                    }
                    Err(clipboard::CopyError::ClipboardUnavailable) => {
                        notify("剪贴板暂时无法安全备份。可用截图识字翻译这段文字。")
                    }
                    Err(clipboard::CopyError::FocusChanged | clipboard::CopyError::OtherWriter) => {
                    }
                    Err(_) => notify("当前软件没有通过取词接口或复制返回文字。可用截图识字翻译。"),
                }
            }
            Event::Translation(generation, index, result, elapsed) => {
                if !with_app(|a| a.generation == generation).unwrap_or(false) {
                    continue;
                }
                if with_app(|a| a.overlay_pending > 0).unwrap_or(false) {
                    let translated = match result {
                        Ok((value, _)) if !value.trim().is_empty() => Some(value),
                        _ => None,
                    };
                    if let Some(value) = translated {
                        update(|a| {
                            a.overlay_pending = 0;
                            a.generation = a.generation.wrapping_add(1);
                        });
                        if screenshot::is_open() {
                            screenshot::apply_overlay(value);
                        }
                    } else {
                        let fallback = update(|a| {
                            if a.overlay_pending == 0 {
                                return None;
                            }
                            a.overlay_pending -= 1;
                            (a.overlay_pending == 0).then(|| a.overlay_text.clone())
                        })
                        .flatten();
                        if let Some(text) = fallback {
                            if screenshot::is_open() {
                                open_translation(&text, false, true, 0);
                            }
                        }
                    }
                    continue;
                }
                let (error, value, language) = match result {
                    Ok((value, language)) => (0, value, language),
                    Err(error) => (1, error, 0),
                };
                panel::result_multi(index, &value, error != 0, elapsed, language);
            }
            Event::Ocr(generation, result) => {
                if !with_app(|a| a.ocr_generation == generation).unwrap_or(false)
                    || !screenshot::is_open()
                {
                    continue;
                }
                let Some(destination) = update(|a| a.ocr_destination.take()).flatten() else {
                    continue;
                };
                match result {
                    Ok(ocr) => {
                        screenshot::set_layout(ocr.layout, ocr.lines);
                        update(|a| a.overlay_text = ocr.text.clone());
                        deliver_ocr(destination, &ocr.text);
                    }
                    Err(error) => {
                        screenshot::refresh();
                        notify(&error);
                    }
                }
            }
            Event::AiDelta(generation, origin, value) => {
                if ai_current(generation, origin) && origin == input::focus() {
                    if let Some(s) = settings() {
                        completion_card::show(origin, &value, CompletionKind::Streaming, &s);
                    }
                }
            }
            Event::Ai(generation, origin, result) => {
                if !ai_current(generation, origin) {
                    continue;
                }
                update(|a| a.ai_cancellation = None);
                let Some((s, result)) = settings().zip(result).filter(|_| origin == input::focus())
                else {
                    completion_card::hide_ai();
                    clear_ai();
                    continue;
                };
                match result {
                    Ok(value) if s.on("ai_card_enabled") || input::copy_only(&s, origin) => {
                        if completion_card::show(origin, &value, CompletionKind::Ready, &s) {
                            update(|a| a.pending_ai = Some(value));
                        } else {
                            clear_ai();
                        }
                    }
                    Ok(value) => {
                        completion_card::hide_ai();
                        clear_ai();
                        inject(origin, value, 0, s.text("ai_insert_mode") == "paste", false);
                    }
                    Err(error) => {
                        if !completion_card::show(origin, &error, CompletionKind::Error, &s) {
                            clear_ai();
                        }
                    }
                }
            }
            Event::Insert(origin, text, erase, as_paste, preserve_shift) => {
                completion_card::hide_ai();
                if copy_only_target(origin) {
                    if input::focus() == origin {
                        copy_snippet(&text);
                    }
                } else {
                    inject(origin, text, erase, as_paste, preserve_shift);
                }
            }
            Event::Normalize(origin) => {
                if copy_only_target(origin) {
                    continue;
                }
                let Some((worker, s)) = worker().zip(settings()) else {
                    continue;
                };
                std::thread::spawn(move || unsafe {
                    if let Err(error) = clipboard::paste_normalized(hwnd(worker.1), origin, &s) {
                        post(&worker, Event::PasteFailed(error));
                    }
                });
            }
            Event::InsertionFailed => {
                notify("输入未完成，请先检查原文。可在「适用程序」为该程序启用「仅复制」。")
            }
            Event::PasteFailed(error) => {
                if let Some(message) = error.message() {
                    notify(message);
                }
            }
            Event::QuickHint => completion_card::refresh(),
            Event::ConnectionTest(result) => dashboard::connection_result(result),
            Event::Update(task, result) => {
                if let Some(manual) = task.finish() {
                    handle_update(manual, result);
                }
            }
            Event::Saved(Ok(path)) => notify(&format!("截图已保存到 {}", path.display())),
            Event::Saved(Err(e)) => notify(&format!("截图保存失败 · {e}")),
            Event::Install(task, result) => {
                if task.finish().is_some() {
                    match result {
                        Ok(()) => quit(),
                        Err(e) => show_error(&format!("更新未安装，当前版本仍可使用。\n{e}")),
                    }
                }
            }
        }
    }
}
struct Insertion {
    target: Focus,
    text: String,
    erase: usize,
    as_paste: bool,
    preserve_shift: bool,
}

// SendInput can synchronously wait for the low-level hook. A single worker
// leaves the hook thread free and preserves the order of intercepted keys and Tab.
fn inject(target: Focus, text: String, erase: usize, as_paste: bool, preserve_shift: bool) {
    static QUEUE: std::sync::OnceLock<mpsc::Sender<Insertion>> = std::sync::OnceLock::new();
    let Some(worker) = worker() else {
        return;
    };
    let sender = QUEUE.get_or_init(|| {
        let (sender, receiver) = mpsc::channel::<Insertion>();
        std::thread::spawn(move || unsafe {
            for job in receiver {
                if input::focus() != job.target {
                    continue;
                }
                let shift = job.preserve_shift && key_down(VK_SHIFT);
                if job.as_paste {
                    if let Err(error) = clipboard::paste_text(
                        hwnd(worker.1),
                        job.target,
                        &job.text,
                        job.erase,
                        shift,
                    ) {
                        post(&worker, Event::PasteFailed(error));
                    }
                } else if !type_keys(job.target, &job.text, job.erase, shift) {
                    post(&worker, Event::InsertionFailed);
                }
            }
        });
        sender
    });
    let _ = sender.send(Insertion {
        target,
        text,
        erase,
        as_paste,
        preserve_shift,
    });
}
unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WAKE => {
            drain();
            0
        }
        RESTORE => {
            recover_hotkeys();
            dashboard::show();
            0
        }
        TRAY => {
            match lp as u32 & 0xffff {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => dashboard::show(),
                WM_RBUTTONUP | WM_CONTEXTMENU => tray_menu(hwnd),
                _ => {}
            };
            0
        }
        WM_HOTKEY => {
            if wp == 1 {
                toggle();
                return 0;
            }
            if with_settings(|s| s.on("global_enabled")).unwrap_or(false) {
                let target = input::focus();
                match wp {
                    2 => history(target),
                    3 => screenshot::start(),
                    4 => read_selection(target),
                    5 => ai(target),
                    6 => screenshot::pin_clipboard(),
                    7 => screenshot::toggle_pins(),
                    8 => screenshot::start_for_ocr(OcrDestination::Read),
                    9 => screenshot::start_for_ocr(OcrDestination::Copy),
                    10 => screenshot::quick_save(),
                    _ => {}
                }
            };
            0
        }
        WM_CLIPBOARDUPDATE => {
            KillTimer(hwnd, 4);
            update(|app| app.clipboard_retries = 5);
            capture_history(hwnd);
            0
        }
        WM_TIMER if wp == 4 => {
            KillTimer(hwnd, 4);
            capture_history(hwnd);
            0
        }
        WM_TIMER if wp == 3 => {
            KillTimer(hwnd, 3);
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
            0
        }
        WM_TIMER => {
            if wp == 2 {
                if conflict_text().is_some() {
                    let before = conflict_text();
                    recover_hotkeys();
                    if before != conflict_text() && !dashboard::handle().is_null() {
                        windows_sys::Win32::Graphics::Gdi::InvalidateRect(
                            dashboard::handle(),
                            null(),
                            0,
                        );
                    }
                }
                return 0;
            }
            if wp == 1 && with_app(|a| !a.hotkeys_suspended).unwrap_or(false) {
                let next = SetWindowsHookExW(WH_KEYBOARD_LL, Some(input::hook), instance(), 0);
                if !next.is_null() {
                    if let Some(old) = update(|a| std::mem::replace(&mut a.hook, next)) {
                        if !old.is_null() {
                            UnhookWindowsHookEx(old);
                        }
                    }
                }
                if with_app(|a| !a.tray).unwrap_or(false) {
                    tray(true);
                }
            }
            0
        }
        DISMISS_AI => {
            if with_app(|a| a.ai_generation as usize == wp).unwrap_or(false) {
                completion_card::hide_ai();
            }
            0
        }
        m if m == WM_APP + 6 => {
            notify("没有切回原窗口，内容已复制到剪贴板。");
            0
        }
        WM_CLOSE => {
            if clipboard::temporary() {
                SetTimer(hwnd, 3, 35, None);
                return 0;
            }
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            completion_card::hide();
            #[cfg(rapidocr_bundle)]
            rapidocr::shutdown();
            RemoveClipboardFormatListener(hwnd);
            if let Some(a) = APP.take() {
                for (id, _, _) in a.saved {
                    UnregisterHotKey(hwnd, id);
                }
                if !a.hook.is_null() {
                    UnhookWindowsHookEx(a.hook);
                }
            }
            let mut tray: NOTIFYICONDATAW = zeroed();
            tray.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
            tray.hWnd = hwnd;
            tray.uID = 1;
            Shell_NotifyIconW(NIM_DELETE, &tray);
            panel::cp_dispose();
            PostQuitMessage(0);
            0
        }
        _ if with_app(|a| a.taskbar == msg).unwrap_or(false) => {
            tray(true);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
unsafe fn run(args: &[String]) -> i32 {
    let check = args.iter().any(|x| x == "--selftest");
    let ui_only = args.iter().any(|x| x == "--preview");
    let standalone = ui_only || check;
    let path = args
        .iter()
        .position(|a| a == "--config")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from)
        .and_then(|p| std::path::absolute(p).ok());
    let profile = path.as_ref().map(|path| {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut hash = DefaultHasher::new();
        path.to_string_lossy().to_lowercase().hash(&mut hash);
        format!("{:016x}", hash.finish())
    });
    let mutex_name = wide(&profile.as_ref().map_or_else(
        || "Local\\CodePointRust.Singleton".to_owned(),
        |id| format!("Local\\CodePointRust.Singleton.{id}"),
    ));
    let title = wide(&profile.as_ref().map_or_else(
        || "CodePoint Rust".to_owned(),
        |id| format!("CodePoint Rust {id}"),
    ));
    let mutex = if standalone {
        null_mut()
    } else {
        CreateMutexW(null(), 0, mutex_name.as_ptr())
    };
    if !standalone && mutex.is_null() {
        return 1;
    }
    if !standalone && GetLastError() == ERROR_ALREADY_EXISTS {
        let window = FindWindowW(CLASS, title.as_ptr());
        if !window.is_null() {
            let mut pid = 0;
            GetWindowThreadProcessId(window, &mut pid);
            AllowSetForegroundWindow(pid);
            PostMessageW(window, RESTORE, 0, 0);
        }
        CloseHandle(mutex);
        return 0;
    }
    let common = INITCOMMONCONTROLSEX {
        dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_STANDARD_CLASSES | ICC_LISTVIEW_CLASSES | ICC_BAR_CLASSES,
    };
    InitCommonControlsEx(&common);
    class(CLASS, Some(proc), IDC_ARROW);
    dashboard::initialize();
    forms::initialize();
    surface::initialize();
    completion_card::initialize();
    screenshot::initialize();
    let hwnd = CreateWindowExW(
        0,
        CLASS,
        title.as_ptr(),
        0,
        0,
        0,
        0,
        0,
        null_mut(),
        null_mut(),
        instance(),
        null(),
    );
    if hwnd.is_null() {
        if !mutex.is_null() {
            CloseHandle(mutex);
        }
        return 2;
    }
    let mut settings = Settings::load(path);
    if !standalone {
        let autostart = input::autostart_enabled();
        if autostart {
            // The portable exe moves between folders and upgrades replace it;
            // point the Run entry at the copy that is running now so it never
            // keeps a missing or stale path after a move or upgrade.
            input::autostart(true);
        }
        settings.set("enable_auto_startup", autostart);
    }
    let panel = panel::init_multi(
        panel_event,
        wide(&translate::ENGINES.join("|")).as_ptr(),
        wide(&translate::LANGUAGES.join("|")).as_ptr(),
    );
    if panel.is_null() {
        if !mutex.is_null() {
            CloseHandle(mutex);
        }
        return 3;
    }
    let (sender, receiver) = mpsc::channel();
    let (saved, conflicts) = if standalone {
        (Vec::new(), Vec::new())
    } else {
        bind(hwnd, &valid_hotkeys(&settings))
    };
    let conflicts = conflicts
        .into_iter()
        .filter_map(|id| {
            HOTKEYS
                .iter()
                .find(|x| x.0 == id)
                .map(|x| settings.text(x.1).to_string())
        })
        .collect::<Vec<_>>();
    #[cfg(rapidocr_bundle)]
    rapidocr::configure(&settings);
    APP.replace(Some(App {
        hwnd,
        settings,
        available_update: None,
        sender,
        receiver,
        hook: null_mut(),
        taskbar: RegisterWindowMessageW(w!("TaskbarCreated")),
        panel,
        generation: 0,
        ocr_generation: 0,
        ocr_destination: None,
        ai_generation: 0,
        ai_origin: None,
        ai_cancellation: None,
        translation_origin: 0,
        translation_is_ocr: false,
        overlay_text: String::new(),
        overlay_pending: 0,
        history: Vec::new(),
        saved,
        conflicts,
        clipboard_sequence: 0,
        clipboard_retries: 0,
        tray: false,
        pending_ai: None,
        hotkeys_suspended: standalone,
    }));
    if ui_only && args.iter().any(|arg| arg == "--demo-history") {
        update(|a| {
            a.history = vec![
                Entry::text("项目笔记\n接口地址已更新，下午验证截图翻译和剪贴板回贴。"),
                Entry::text("IF motor_ready AND safety_ok THEN\n    StartMotor();\nEND_IF"),
                Entry::text("The quick brown fox jumps over the lazy dog."),
            ];
        });
    }
    if check {
        let success = input::parse_hotkey("Ctrl+Shift+D")
            == Some((MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT, 68))
            && IsWindow(panel) != 0
            && with_settings(|s| s.values["punctuation_rules"].is_array()).unwrap_or(false);
        DestroyWindow(hwnd);
        return if success { 0 } else { 4 };
    }
    if !standalone {
        AddClipboardFormatListener(hwnd);
        let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(input::hook), instance(), 0);
        update(|a| a.hook = hook);
        SetTimer(hwnd, 1, 3000, None);
        SetTimer(hwnd, 2, 3000, None);
        tray(true);
    }
    if !standalone && with_settings(|s| s.on("check_update")).unwrap_or(false) {
        check_update(false);
    }
    let minimized = args.iter().any(|a| a == "--minimized")
        || args.iter().any(|a| a == "--autostart")
            && with_settings(|s| s.on("start_hidden")).unwrap_or(true);
    if ui_only || !minimized || !with_app(|a| a.tray).unwrap_or(false) {
        dashboard::show();
    }
    if let Some(msg) = with_app(|a| {
        (!a.conflicts.is_empty())
            .then(|| format!("{} 已被占用，在设置中可更换。", a.conflicts.join("、")))
    })
    .flatten()
    {
        notify(&msg);
    }
    let mut message: MSG = zeroed();
    loop {
        let status = GetMessageW(&mut message, null_mut(), 0, 0);
        if status <= 0 {
            break;
        }
        let control = GetAncestor(message.hwnd, GA_ROOT);
        if control == dashboard::handle()
            && message.message == WM_KEYDOWN
            && message.wParam == VK_TAB as usize
            && IsDialogMessageW(control, &message) != 0
        {
            continue;
        }
        TranslateMessage(&message);
        DispatchMessageW(&message);
    }
    if !mutex.is_null() {
        CloseHandle(mutex);
    }
    0
}
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(rapidocr_bundle)]
    if args.first().is_some_and(|arg| arg == rapidocr::ARG) {
        std::process::exit(rapidocr::worker());
    }
    std::process::exit(unsafe { run(&args) });
}
