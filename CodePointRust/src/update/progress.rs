//! One UI-thread progress window. Worker threads only update the shared status.
use crate::win::*;
use std::{
    cell::RefCell,
    ptr::{null, null_mut},
    sync::{Arc, Mutex},
    time::Instant,
};
use windows_sys::{
    core::w,
    Win32::{Foundation::*, Graphics::Gdi::*, UI::WindowsAndMessaging::*},
};

const CLASS: *const u16 = w!("CodePointUpdateProgress");
struct Status {
    message: String,
    cancelled: bool,
    applying: bool,
}

pub struct Task {
    start: Instant,
    status: Mutex<Status>,
    install: bool,
}
struct Active {
    task: Arc<Task>,
    hwnd: HWND,
    manual: bool,
}
thread_local! {static ACTIVE:RefCell<Option<Active>>=const{RefCell::new(None)};}

impl Task {
    pub fn new(install: bool) -> Arc<Self> {
        Arc::new(Self {
            start: Instant::now(),
            install,
            status: Mutex::new(Status {
                message: if install {
                    "正在获取安装包信息…"
                } else {
                    "正在连接 GitHub…"
                }
                .into(),
                cancelled: false,
                applying: false,
            }),
        })
    }
    pub fn status(&self, message: &str) -> Result<(), String> {
        let mut s = self.status.lock().unwrap();
        if s.cancelled {
            return Err("更新已取消".into());
        }
        s.message = message.into();
        Ok(())
    }
    pub fn applying(&self) -> Result<(), String> {
        let mut s = self.status.lock().unwrap();
        if s.cancelled {
            return Err("更新已取消".into());
        }
        s.applying = true;
        s.message = "正在自检，完成后自动重启…".into();
        Ok(())
    }
    pub unsafe fn focus_active() -> bool {
        let hwnd = ACTIVE.with_borrow(|slot| slot.as_ref().map(|active| active.hwnd));
        if let Some(hwnd) = hwnd.filter(|h| !h.is_null()) {
            foreground(hwnd);
            return true;
        }
        false
    }

    pub unsafe fn begin(manual: bool, install: bool) -> Option<Arc<Self>> {
        let (new, existing) = ACTIVE.with_borrow_mut(|slot| {
            if let Some(active) = slot {
                active.manual |= manual;
                (None, active.hwnd)
            } else {
                let task = Self::new(install);
                *slot = Some(Active {
                    task: task.clone(),
                    hwnd: null_mut(),
                    manual,
                });
                (Some(task), null_mut())
            }
        });
        if manual {
            if !existing.is_null() {
                foreground(existing);
            } else {
                class(CLASS, Some(proc), IDC_ARROW);
                let hwnd = CreateWindowExW(
                    WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                    CLASS,
                    w!("码点助手 · 在线更新"),
                    WS_CAPTION | WS_SYSMENU,
                    0,
                    0,
                    432,
                    192,
                    null_mut(),
                    null_mut(),
                    instance(),
                    null(),
                );
                if !hwnd.is_null() {
                    ACTIVE.with_borrow_mut(|s| {
                        if let Some(a) = s {
                            a.hwnd = hwnd;
                        }
                    });
                    center(hwnd, 432, 192);
                    SetTimer(hwnd, 1, 60, None);
                    foreground(hwnd);
                    UpdateWindow(hwnd);
                }
            }
        }
        new
    }
    pub unsafe fn finish(self: &Arc<Self>) -> Option<bool> {
        let active = ACTIVE.with_borrow_mut(|slot| {
            if slot.as_ref().is_some_and(|a| Arc::ptr_eq(&a.task, self)) {
                slot.take()
            } else {
                None
            }
        })?;
        if !active.hwnd.is_null() {
            DestroyWindow(active.hwnd);
        }
        Some(active.manual)
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let Some(task) = ACTIVE.with_borrow(|s| {
        s.as_ref()
            .filter(|s| s.hwnd == hwnd)
            .map(|s| s.task.clone())
    }) else {
        return DefWindowProcW(hwnd, msg, wp, lp);
    };
    match msg {
        WM_TIMER => {
            InvalidateRect(hwnd, null(), 0);
        }
        WM_ERASEBKGND => return 1,
        WM_PAINT => paint(hwnd, |dc, r| {
            let elapsed = task.start.elapsed();
            let (message, applying) = {
                let s = task.status.lock().unwrap();
                (s.message.clone(), s.applying)
            };
            let face = font(14, 400, w!("Microsoft YaHei UI"), 96);
            let heading = font(18, 600, w!("Microsoft YaHei UI"), 96);
            let w = r.right - 44;
            let flags = DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS;
            fill(dc, r, WHITE);
            label(
                dc,
                rect(22, 12, w, 31),
                if task.install {
                    "正在更新码点助手"
                } else {
                    "正在检查更新"
                },
                heading,
                INK,
                flags,
            );
            label(dc, rect(22, 47, w, 25), &message, face, INK, flags);
            round(dc, rect(22, 83, w, 6), PAPER, PAPER, 6);
            let wave = (elapsed.as_millis() / 5 % 600) as i32;
            let offset = (w - 74) * (300 - (wave - 300).abs()) / 300;
            round(dc, rect(22 + offset, 83, 74, 6), BLUE, BLUE, 6);
            let note = if applying {
                "请稍候，正在准备安装"
            } else {
                "关闭窗口或按 Esc 取消"
            };
            label(
                dc,
                rect(22, 103, w, 26),
                &format!("已用 {} 秒    ·    {note}", elapsed.as_secs()),
                face,
                MUTED,
                flags,
            );
            DeleteObject(face);
            DeleteObject(heading);
        }),
        WM_KEYDOWN if wp == 27 => {
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        }
        WM_CLOSE => {
            {
                let mut s = task.status.lock().unwrap();
                if s.applying {
                    return 0;
                }
                s.cancelled = true;
            }
            task.finish();
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    0
}
