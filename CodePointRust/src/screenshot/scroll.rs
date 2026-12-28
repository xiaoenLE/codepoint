//! Downward scrolling capture. Match sampled rows, but append original BGRA pixels.
use super::*;

pub(super) const START: i32 = 10;
const PAUSE: i32 = 11;
const TIMER: usize = 23;
const WIDTH: i32 = 220;
const HEIGHT: i32 = 320;
const MAX_PIXELS: usize = 24_000_000;
const MAX_HEIGHT: usize = 30_000;

#[derive(Debug, PartialEq)]
enum Alignment {
    Same,
    Moved(usize, usize),
    Lost,
}

fn fingerprints(image: &Picture) -> Vec<u64> {
    let width = image.w as usize;
    let margin = (width / 12).min(24);
    image
        .pixels
        .chunks_exact(width * 4)
        .map(|row| {
            let mut hash = 0u64;
            for n in 0..96 {
                let x = margin + (width - 2 * margin) * n / 96;
                let p = &row[x * 4..];
                let color = u32::from_le_bytes([p[0], p[1], p[2], 0]) & 0xf8f8f8;
                hash = hash.wrapping_mul(16777619) ^ u64::from(color);
            }
            hash
        })
        .collect()
}

fn align(old: &[u64], new: &[u64]) -> Alignment {
    let h = old.len();
    if old == new {
        return Alignment::Same;
    }
    // Fixed toolbars and footers remain in place. Limit the amount we can trim
    // so that a mostly empty page cannot produce an arbitrary scroll distance.
    let same = |i: &usize| old[*i] == new[*i];
    let header = (0..h / 4).take_while(same).count();
    let footer = (h - h / 4..h).rev().take_while(same).count();
    let end = h - footer;
    let min_overlap = (h / 5).max(24);
    let mut best = None;
    let mut best_score = 0;
    let mut runner_up = 0;
    for shift in 1..=end.saturating_sub(header + min_overlap) {
        let overlap = end - shift - header;
        let mut errors = 0;
        let mut score = 0;
        for y in header..end - shift {
            if old[y + shift] != new[y] {
                errors += 1;
                if errors * 10 > overlap {
                    break;
                }
            } else if y > header && new[y - 1] != new[y] {
                score += 1;
            }
        }
        if errors * 10 > overlap || score < 6 {
            continue;
        }
        if score > best_score {
            runner_up = best_score;
            best_score = score;
            best = Some(shift);
        } else {
            runner_up = runner_up.max(score);
        }
    }
    match best {
        Some(shift) if runner_up * 10 < best_score * 9 => Alignment::Moved(shift, footer),
        _ => Alignment::Lost,
    }
}

pub(super) struct Scroll {
    area: RECT,
    pixels: Vec<u8>,
    rows: Vec<u64>,
    paused: bool,
    status: &'static str,
    panel: RECT,
    offset: i32,
}

impl Scroll {
    fn new(area: RECT, frame: Picture) -> Self {
        Self {
            area,
            pixels: frame.pixels.to_vec(),
            rows: fingerprints(&frame),
            paused: false,
            status: "在选区内缓慢向下滚动",
            panel: rect(0, 0, WIDTH, HEIGHT),
            offset: 0,
        }
    }

    fn width(&self) -> usize {
        (self.area.right - self.area.left) as usize
    }

    fn height(&self) -> usize {
        self.pixels.len() / (self.width() * 4)
    }

    pub(super) fn picture(&self) -> Picture {
        Picture {
            w: self.width() as i32,
            h: self.height() as i32,
            pixels: self.pixels.as_slice().into(),
        }
    }

    fn append(&mut self, frame: Picture) -> bool {
        if frame.w as usize != self.width() || frame.h as usize != self.rows.len() {
            return false;
        }
        let rows = fingerprints(&frame);
        let old_status = self.status;
        match align(&self.rows, &rows) {
            Alignment::Same => {
                self.status = "继续向下滚动或导出";
            }
            Alignment::Lost => {
                self.status = "未对齐，请往回滚一点";
            }
            Alignment::Moved(shift, footer) => {
                let height = self.height() + shift;
                let stride = self.width() * 4;
                if height > MAX_HEIGHT
                    || height * self.width() > MAX_PIXELS
                    || self.pixels.try_reserve(shift * stride).is_err()
                {
                    self.paused = true;
                    self.status = "达到长度上限，请导出";
                    return true;
                }
                self.pixels.truncate(self.pixels.len() - footer * stride);
                self.pixels
                    .extend_from_slice(&frame.pixels[(rows.len() - shift - footer) * stride..]);
                self.rows = rows;
                self.status = "已拼接，继续向下滚动";
                return true;
            }
        }
        self.status != old_status
    }

    fn buttons(&self) -> [(i32, &'static str); 6] {
        [
            (PAUSE, if self.paused { "继续" } else { "暂停" }),
            (5, "取消"),
            (COPY_OCR, "复制文字"),
            (1, "钉图"),
            (3, "保存"),
            (4, "复制长图"),
        ]
    }

    fn button(i: usize) -> RECT {
        rect(10 + (i % 2) as i32 * 104, 202 + (i / 2) as i32 * 38, 96, 32)
    }

    unsafe fn paint(&self, dc: HDC, font: HFONT) {
        fill(dc, rect(0, 0, WIDTH, HEIGHT), WHITE);
        let (w, h) = (self.width() as i32, self.height() as i32);
        label(
            dc,
            rect(12, 5, 196, 25),
            &format!("滚动截图   {w} × {h}"),
            font,
            INK,
            DT_SINGLELINE | DT_VCENTER,
        );
        fill(dc, rect(10, 34, 200, 130), PAPER);
        let scale = (196.0 / w as f64).min(126.0 / h as f64);
        let pw = ((w as f64 * scale) as i32).max(1);
        let ph = ((h as f64 * scale) as i32).max(1);
        SetStretchBltMode(dc, HALFTONE);
        StretchDIBits(
            dc,
            (WIDTH - pw) / 2,
            34 + (130 - ph) / 2,
            pw,
            ph,
            0,
            0,
            w,
            h,
            self.pixels.as_ptr().cast(),
            &bitmap_info(w, h),
            DIB_RGB_COLORS,
            SRCCOPY,
        );
        label(
            dc,
            rect(6, 165, 208, 33),
            if copying_ocr() {
                "正在识别…"
            } else {
                self.status
            },
            font,
            BLUE,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
        for (i, (id, name)) in self.buttons().into_iter().enumerate() {
            let r = Self::button(i);
            let bg = if id == 4 { BLUE } else { PAPER };
            round(dc, r, bg, bg, 9);
            label(
                dc,
                r,
                name,
                font,
                if id == 4 { WHITE } else { INK },
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        }
    }
}

pub(super) unsafe fn begin(hwnd: HWND) {
    let Some((mut area, marked)) = SNIP.with_borrow(|state| {
        let s = state.as_ref()?;
        Some((s.area?, !s.marks.is_empty()))
    }) else {
        return;
    };
    if marked {
        crate::notify("请先重选未标注的区域，再开始滚动截图。");
        return;
    }
    let (w, h) = (area.right - area.left, area.bottom - area.top);
    if w < 48 || !(80..=8192).contains(&h) || w as usize * h as usize > MAX_PIXELS {
        crate::notify("请框选至少 48 × 80 像素、且小于 2400 万像素的滚动区域。");
        return;
    }
    let mut origin = POINT { x: 0, y: 0 };
    ClientToScreen(hwnd, &mut origin);
    OffsetRect(&mut area, origin.x, origin.y);
    let bounds = work_area_at(POINT {
        x: area.left + w / 2,
        y: area.top + h / 2,
    });
    let x = if bounds.right - area.right >= WIDTH + 8 {
        area.right + 8
    } else if area.left - bounds.left >= WIDTH + 8 {
        area.left - WIDTH - 8
    } else {
        bounds.right - WIDTH
    };
    let y = area
        .top
        .clamp(bounds.top, (bounds.bottom - HEIGHT).max(bounds.top));
    let mut intersection = rect(0, 0, 0, 0);
    let overlaps = IntersectRect(&mut intersection, &area, &rect(x, y, WIDTH, HEIGHT)) != 0;
    if overlaps && SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) == 0 {
        crate::notify("请在选区旁预留 230 像素用于长截图预览。");
        return;
    }
    crate::cancel_ocr();
    KillTimer(hwnd, HINT_TIMER);
    ShowWindow(hwnd, SW_HIDE);
    if windows_sys::Win32::Graphics::Dwm::DwmFlush() < 0 {
        std::thread::sleep(std::time::Duration::from_millis(40));
    }
    let Some(first) = desktop(area) else {
        DestroyWindow(hwnd);
        crate::notify("无法读取滚动区域。");
        return;
    };
    SNIP.with_borrow_mut(|state| {
        if let Some(scene) = state {
            let mut scroll = Scroll::new(area, first);
            scroll.panel = rect(x, y, WIDTH, HEIGHT);
            scene.scroll = Some(scroll);
        }
    });
    SetWindowPos(
        hwnd,
        HWND_TOPMOST,
        x,
        y,
        WIDTH,
        HEIGHT,
        SWP_NOACTIVATE | SWP_SHOWWINDOW,
    );
    RegisterHotKey(hwnd, 23, MOD_NOREPEAT, VK_ESCAPE as u32);
    if SetTimer(hwnd, TIMER, 160, None) == 0 {
        DestroyWindow(hwnd);
        crate::notify("无法启动长截图计时器。");
    }
    InvalidateRect(hwnd, null(), 0);
}

// Use the same paused capture window at native scale. No second window,
// OCR run, or full-size copy of the stitched bitmap is needed.
pub(super) unsafe fn show_text_view() {
    let view = SNIP.with_borrow_mut(|s| {
        let scene = s.as_mut()?;
        let scroll = scene.scroll.as_mut()?;
        scroll.offset = 0;
        Some((scene.hwnd, scroll.area))
    });
    if let Some((hwnd, area)) = view {
        place(hwnd, area);
        foreground(hwnd);
    }
}

unsafe fn text_view(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let (x, y) = point(lp);
    if (msg == WM_HOTKEY && wp == 23)
        || (msg == WM_KEYDOWN && wp as u16 == VK_ESCAPE)
        || msg == WM_RBUTTONUP
    {
        let panel = SNIP.with_borrow_mut(|s| {
            let scene = s.as_mut()?;
            scene.text_layer = None;
            scene.drag = Drag::None;
            Some(scene.scroll.as_ref()?.panel)
        });
        if GetCapture() == hwnd {
            ReleaseCapture();
        }
        if let Some(panel) = panel {
            place(hwnd, panel);
        }
        InvalidateRect(hwnd, null(), 0);
        return 0;
    }
    match msg {
        WM_PAINT => paint(hwnd, |dc, _| {
            SNIP.with_borrow(|s| {
                let Some(scene) = s else { return };
                let (Some(scroll), Some(layer)) = (&scene.scroll, &scene.text_layer) else {
                    return;
                };
                let (w, h) = (scroll.width() as i32, scroll.height() as i32);
                let visible = scroll.area.bottom - scroll.area.top;
                StretchDIBits(
                    dc,
                    0,
                    0,
                    w,
                    visible,
                    0,
                    h - scroll.offset - visible,
                    w,
                    visible,
                    scroll.pixels.as_ptr().cast(),
                    &bitmap_info(w, h),
                    DIB_RGB_COLORS,
                    SRCCOPY,
                );
                layer.paint(dc, 0, -scroll.offset);
            });
        }),
        WM_ERASEBKGND => return 1,
        WM_LBUTTONDOWN | WM_LBUTTONUP | WM_LBUTTONDBLCLK | WM_MOUSEMOVE | WM_MOUSEWHEEL
        | WM_CAPTURECHANGED | WM_CANCELMODE => {
            let captured = GetCapture() == hwnd;
            let mut take_capture = false;
            let value = SNIP.with_borrow_mut(|s| {
                let scene = s.as_mut()?;
                let layer = scene.text_layer.as_mut()?;
                let scroll = scene.scroll.as_mut()?;
                let pos = y + scroll.offset;
                match msg {
                    WM_MOUSEWHEEL => {
                        let max = scroll.height() as i32 - (scroll.area.bottom - scroll.area.top);
                        scroll.offset = (scroll.offset - (wp >> 16) as i16 as i32).clamp(0, max);
                    }
                    WM_LBUTTONDOWN => {
                        take_capture = layer.start(x, pos);
                    }
                    WM_MOUSEMOVE => {
                        let cursor = if captured || layer.hit(x, pos) {
                            IDC_IBEAM
                        } else {
                            IDC_ARROW
                        };
                        SetCursor(LoadCursorW(null_mut(), cursor));
                        if captured {
                            layer.extend(x, pos);
                        }
                    }
                    WM_LBUTTONDBLCLK => return layer.select_line(x, pos),
                    WM_LBUTTONUP if captured => return layer.finish(x, pos, false),
                    WM_CANCELMODE | WM_CAPTURECHANGED => layer.cancel_drag(),
                    _ => {}
                }
                None
            });
            if take_capture {
                SetCapture(hwnd);
            }
            if captured && matches!(msg, WM_LBUTTONUP | WM_CANCELMODE) {
                ReleaseCapture();
            }
            if let Some(value) = value {
                crate::copy_ocr_text(&value);
            }
            if msg != WM_MOUSEMOVE || captured {
                InvalidateRect(hwnd, null(), 0);
            }
        }
        WM_KEYDOWN if wp == 79 && key_down(VK_CONTROL) => action(hwnd, COPY_OCR),
        WM_CLOSE => {
            DestroyWindow(hwnd);
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    0
}

pub(super) unsafe fn handle(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if SNIP.with_borrow(|s| s.as_ref().is_some_and(|scene| scene.text_layer.is_some())) {
        return text_view(hwnd, msg, wp, lp);
    }
    match msg {
        WM_PAINT => paint(hwnd, |dc, _| {
            SNIP.with_borrow(|state| {
                if let Some(s) = state {
                    if let Some(scroll) = &s.scroll {
                        scroll.paint(dc, s.font);
                    }
                }
            });
        }),
        WM_ERASEBKGND => return 1,
        WM_TIMER if wp == TIMER => {
            let area = SNIP.with_borrow(|state| {
                let scroll = state.as_ref()?.scroll.as_ref()?;
                (!scroll.paused).then_some(scroll.area)
            });
            if let Some(frame) = area.and_then(|area| desktop(area)) {
                let changed = SNIP.with_borrow_mut(|s| {
                    s.as_mut()
                        .and_then(|s| s.scroll.as_mut())
                        .is_some_and(|v| v.append(frame))
                });
                if changed {
                    InvalidateRect(hwnd, null(), 0);
                }
            }
        }
        WM_SETCURSOR => {
            SetCursor(LoadCursorW(null_mut(), IDC_ARROW));
            return 1;
        }
        WM_HOTKEY if wp == 23 => {
            DestroyWindow(hwnd);
        }
        WM_LBUTTONUP | WM_KEYDOWN => {
            let (x, y) = point(lp);
            let id = SNIP.with_borrow_mut(|s| {
                let scroll = s.as_mut()?.scroll.as_mut()?;
                let id = if msg == WM_KEYDOWN {
                    match wp as u16 {
                        VK_ESCAPE => 5,
                        VK_RETURN => 4,
                        83 if key_down(VK_CONTROL) => 3,
                        79 if key_down(VK_CONTROL) => COPY_OCR,
                        _ => return None,
                    }
                } else {
                    scroll
                        .buttons()
                        .into_iter()
                        .enumerate()
                        .find(|(i, _)| contains(Scroll::button(*i), x, y))?
                        .1
                         .0
                };
                scroll.paused = id != PAUSE || !scroll.paused;
                scroll.status = if scroll.paused {
                    "已暂停"
                } else {
                    "在选区内缓慢向下滚动"
                };
                Some(id)
            });
            if let Some(id) = id {
                InvalidateRect(hwnd, null(), 0);
                if id == PAUSE {
                    crate::cancel_ocr();
                } else {
                    action(hwnd, id);
                }
            }
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(offset: usize, header: usize, footer: usize) -> Picture {
        let pixels = (0..160)
            .flat_map(|i| {
                let row = if i < header || i >= 160 - footer {
                    i
                } else {
                    i + offset
                };
                (0..96).flat_map(move |x| {
                    [
                        ((row * 19 + x * 11) % 256) as u8,
                        (x * 3) as u8,
                        (row * 7) as u8,
                        255,
                    ]
                })
            })
            .collect::<Vec<u8>>();
        Picture {
            w: 96,
            h: 160,
            pixels: pixels.into(),
        }
    }

    #[test]
    fn stitches_original_pixels_without_repeating_fixed_sections() {
        for (header, footer) in [(0, 0), (17, 10)] {
            let first = frame(0, header, footer);
            let mut scroll = Scroll::new(first.area(), first.clone());
            scroll.append(first.clone());
            assert_eq!(scroll.height(), 160);
            for delta in [10, 43, 83, 123] {
                scroll.append(frame(delta, header, footer));
                assert_eq!(scroll.height(), 160 + delta);
                let result = scroll.picture();
                let stride = 4 * 96;
                let cut = (160 - footer) * stride;
                assert_eq!(result.pixels[..cut], first.pixels[..cut]);
                let last = frame(delta, header, footer);
                assert_eq!(
                    result.pixels[(delta + header) * stride..],
                    last.pixels[header * stride..]
                );
            }
        }
    }

    #[test]
    fn refuses_ambiguous_or_disconnected_scroll_frames_and_recovers() {
        assert_eq!(align(&[0; 160], &[0; 160]), Alignment::Same);
        assert_eq!(align(&[0; 160], &[1; 160]), Alignment::Lost);
        let rows = (0..160).map(|y| y % 4).collect::<Vec<_>>();
        let mut shifted = rows.clone();
        shifted.rotate_left(2);
        assert_eq!(align(&rows, &shifted), Alignment::Lost);
        let first = frame(0, 0, 0);
        let mut scroll = Scroll::new(first.area(), first.clone());
        scroll.append(frame(150, 0, 0));
        assert_eq!(scroll.picture().pixels, first.pixels);
        scroll.append(frame(72, 0, 0));
        assert_eq!(scroll.height(), 232);
    }

    #[test]
    fn long_image_ocr_preserves_line_positions_and_skips_blank_bands() {
        let image = Picture {
            w: 4,
            h: 6100,
            pixels: vec![0; 6100 * 4 * 4].into(),
        };
        let calls = std::cell::Cell::new(0);
        let ocr = recognize_bands(image, |part| {
            assert!(part.h <= 3000);
            let i = calls.get();
            calls.set(i + 1);
            if i == 1 {
                return Err("没有识别到文字".into());
            }
            Ok(Ocr {
                text: format!("line {i}"),
                lines: vec![LineBox {
                    top: 8,
                    bottom: 24,
                    ..Default::default()
                }],
                layout: Some(Layout {
                    top: 8,
                    bottom: 24,
                    ..Default::default()
                }),
            })
        })
        .unwrap();
        assert_eq!(ocr.text, "line 0\nline 2");
        assert_eq!(ocr.lines[1].top, 4104);
        assert_eq!(ocr.layout.unwrap().bottom, 4120);
    }
}
