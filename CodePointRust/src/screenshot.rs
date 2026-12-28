mod scroll;
mod text_layer;
use text_layer::TextLayer;
use crate::{
    clipboard::{self, Entry},
    win::*,
};
use std::{
    cell::RefCell,
    io::BufWriter,
    mem::{size_of, zeroed},
    path::Path,
    ptr::{null, null_mut},
    sync::Arc,
};
use windows::{
    Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
    Media::Ocr::OcrEngine,
    Storage::Streams::DataWriter,
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::DataExchange::RegisterClipboardFormatW,
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};

#[derive(Clone)]
pub struct Picture {
    pub w: i32,
    pub h: i32,
    pub pixels: Arc<[u8]>,
}
impl Picture {
    pub unsafe fn draw(&self, dc: HDC, dest: RECT, source: RECT) {
        let info = bitmap_info(self.w, self.h);
        SetStretchBltMode(dc, HALFTONE);
        StretchDIBits(
            dc,
            dest.left,
            dest.top,
            dest.right - dest.left,
            dest.bottom - dest.top,
            source.left,
            self.h - source.bottom,
            source.right - source.left,
            source.bottom - source.top,
            self.pixels.as_ptr().cast(),
            &info,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
    }
    pub fn area(&self) -> RECT {
        rect(0, 0, self.w, self.h)
    }
    pub(crate) fn png(&self) -> Result<Vec<u8>, String> {
        let mut data = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut data, self.w as u32, self.h as u32);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
            let mut image = Vec::with_capacity(self.w as usize * self.h as usize * 3);
            for px in self.pixels.chunks_exact(4) {
                image.extend([px[2], px[1], px[0]]);
            }
            writer.write_image_data(&image).map_err(|e| e.to_string())?;
        }
        Ok(data)
    }
    pub(crate) fn ocr_png(mut self, max_bytes: usize) -> Result<(Vec<u8>, i32, i32), String> {
        let mut max_side = self.w.max(self.h).min(1600);
        for _ in 0..6 {
            let longest = self.w.max(self.h);
            if longest > max_side {
                let width = (self.w * max_side / longest).max(1);
                let height = (self.h * max_side / longest).max(1);
                self = unsafe {
                    render(width, height, |dc| {
                        self.draw(dc, rect(0, 0, width, height), self.area())
                    })
                }
                .ok_or("无法缩小截图")?;
            }
            let png = self.png()?;
            if png.len() <= max_bytes {
                return Ok((png, self.w, self.h));
            }
            max_side = (max_side * 3 / 4).max(1);
        }
        Err("选区超过 OCR.Space 的 1 MB 限制，请缩小选区后重试。".into())
    }
    pub(crate) fn dib(&self) -> Vec<u8> {
        let mut dib = Vec::with_capacity(self.pixels.len() + 40);
        let info = bitmap_info(self.w, self.h);
        unsafe {
            dib.extend(std::slice::from_raw_parts(
                (&info.bmiHeader as *const BITMAPINFOHEADER).cast::<u8>(),
                40,
            ));
        }
        dib.extend_from_slice(&self.pixels);
        dib
    }
    pub unsafe fn copy(&self, owner: HWND) -> Result<(), String> {
        let png = self.png()?;
        let entries = [
            Entry {
                format: RegisterClipboardFormatW(w!("PNG")),
                data: png.into(),
            },
            Entry {
                format: 8,
                data: self.dib().into(),
            },
        ];
        if clipboard::put(owner, &entries, None) {
            Ok(())
        } else {
            Err("剪贴板正在使用，请重试".into())
        }
    }
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let bytes = self.png()?;
        let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
        use std::io::Write;
        let mut writer = BufWriter::new(file);
        writer
            .write_all(&bytes)
            .and_then(|()| writer.flush())
            .map_err(|e| e.to_string())
    }
    pub fn from_entry(entry: &Entry) -> Option<Self> {
        if entry.format == 8 || entry.format == 17 {
            let b = entry.data.as_ref();
            if b.len() < 40 {
                return None;
            }
            let header = u32::from_le_bytes(b[..4].try_into().ok()?) as usize;
            let w = i32::from_le_bytes(b[4..8].try_into().ok()?);
            let height = i32::from_le_bytes(b[8..12].try_into().ok()?);
            let h = height.checked_abs()?;
            let depth = u16::from_le_bytes(b[14..16].try_into().ok()?);
            let compression = u32::from_le_bytes(b[16..20].try_into().ok()?);
            if w <= 0
                || h <= 0
                || !matches!(depth, 24 | 32)
                || !matches!(compression, 0 | 3)
                || w as i64 * h as i64 > 16_000_000
            {
                return None;
            }
            if compression == 3 {
                let masks = b.get(40..52)?;
                if masks != [0, 0, 255, 0, 0, 255, 0, 0, 255, 0, 0, 0] {
                    return None;
                }
            }
            let offset = header
                + if header == 40 && compression == 3 {
                    12
                } else {
                    0
                };
            let stride = ((w as usize * depth as usize + 31) / 32) * 4;
            let bytes = b.get(offset..offset + stride * h as usize)?;
            let mut pixels = Vec::with_capacity(w as usize * h as usize * 4);
            for y in 0..h as usize {
                let row = if height < 0 { y } else { h as usize - 1 - y };
                for x in 0..w as usize {
                    let p = row * stride + x * usize::from(depth / 8);
                    pixels.extend([bytes[p], bytes[p + 1], bytes[p + 2], 255]);
                }
            }
            return Some(Self {
                w,
                h,
                pixels: pixels.into(),
            });
        }
        let mut decoder = png::Decoder::new(entry.data.as_ref());
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let mut reader = decoder.read_info().ok()?;
        if reader.output_buffer_size() > 64_000_000 {
            return None;
        }
        let mut bytes = vec![0; reader.output_buffer_size()];
        let info = reader.next_frame(&mut bytes).ok()?;
        let mut pixels = Vec::with_capacity((info.width * info.height * 4) as usize);
        for p in bytes[..info.buffer_size()].chunks_exact(info.color_type.samples()) {
            let rgb = match info.color_type {
                png::ColorType::Rgb | png::ColorType::Rgba => [p[2], p[1], p[0], 255],
                png::ColorType::Grayscale | png::ColorType::GrayscaleAlpha => {
                    [p[0], p[0], p[0], 255]
                }
                _ => return None,
            };
            pixels.extend(rgb);
        }
        Some(Self {
            w: info.width as i32,
            h: info.height as i32,
            pixels: pixels.into(),
        })
    }
}

fn bitmap_info(w: i32, h: i32) -> BITMAPINFO {
    BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            ..unsafe { zeroed() }
        },
        ..unsafe { zeroed() }
    }
}
unsafe fn render(w: i32, h: i32, draw: impl FnOnce(HDC)) -> Option<Picture> {
    if w <= 0 || h <= 0 || i64::from(w) * i64::from(h) > 52_000_000 {
        return None;
    }
    let dc = CreateCompatibleDC(null_mut());
    if dc.is_null() {
        return None;
    }
    let mut bytes = null_mut();
    let bitmap = CreateDIBSection(
        dc,
        &bitmap_info(w, h),
        DIB_RGB_COLORS,
        &mut bytes,
        null_mut(),
        0,
    );
    let output = if bitmap.is_null() || bytes.is_null() {
        None
    } else {
        let old = SelectObject(dc, bitmap);
        draw(dc);
        GdiFlush();
        let pixels =
            std::slice::from_raw_parts(bytes.cast::<u8>(), (w as usize) * (h as usize) * 4).into();
        SelectObject(dc, old);
        Some(Picture { w, h, pixels })
    };
    if !bitmap.is_null() {
        DeleteObject(bitmap);
    }
    DeleteDC(dc);
    output
}
unsafe fn tint(dc: HDC, r: RECT, color: u32, alpha: u8) {
    let source = CreateCompatibleDC(dc);
    if source.is_null() {
        return;
    }
    let pixel = CreateCompatibleBitmap(dc, 1, 1);
    if !pixel.is_null() {
        let prior = SelectObject(source, pixel);
        SetPixelV(source, 0, 0, color);
        GdiAlphaBlend(
            dc,
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            source,
            0,
            0,
            1,
            1,
            BLENDFUNCTION {
                BlendOp: 0,
                BlendFlags: 0,
                SourceConstantAlpha: alpha,
                AlphaFormat: 0,
            },
        );
        SelectObject(source, prior);
        DeleteObject(pixel);
    }
    DeleteDC(source);
}
unsafe fn desktop(area: RECT) -> Option<Picture> {
    let screen = GetDC(null_mut());
    if screen.is_null() {
        return None;
    }
    let mut ok = false;
    let image = render(area.right - area.left, area.bottom - area.top, |dc| {
        ok = BitBlt(
            dc,
            0,
            0,
            area.right - area.left,
            area.bottom - area.top,
            screen,
            area.left,
            area.top,
            SRCCOPY | CAPTUREBLT,
        ) != 0;
    });
    ReleaseDC(null_mut(), screen);
    if ok {
        image
    } else {
        None
    }
}

#[derive(Clone, Copy, Default)]
pub struct Layout {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub line_height: i32,
}
#[derive(Clone, Copy, Default)]
pub struct LineBox {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}
pub struct Ocr {
    pub text: String,
    pub layout: Option<Layout>,
    pub lines: Vec<LineBox>,
}
pub fn median_height(mut heights: Vec<f32>) -> f32 {
    heights.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    heights.get(heights.len() / 2).copied().unwrap_or(0.0)
}
pub fn recognize_bands(
    image: Picture,
    mut engine: impl FnMut(Picture) -> Result<Ocr, String>,
) -> Result<Ocr, String> {
    if image.h <= 3000 {
        return engine(image);
    }
    let stride = image.w as usize * 4;
    let mut top = 0;
    let mut output = Ocr {
        text: String::new(),
        layout: None,
        lines: Vec::new(),
    };
    while top < image.h {
        if crate::OCR_CANCELLED.load(std::sync::atomic::Ordering::Acquire) {
            return Err("已取消识别".into());
        }
        // Prefer a quiet scanline between paragraphs over cutting through glyphs.
        let bottom = if image.h - top <= 3000 {
            image.h
        } else {
            (top + 1850..top + 2250)
                .min_by_key(|&y| {
                    let i = y as usize * stride;
                    let row = &image.pixels[i..i + stride];
                    let transitions = row
                        .chunks_exact(4)
                        .zip(row[4..].chunks_exact(4))
                        .filter(|(a, b)| (0..3).any(|c| a[c].abs_diff(b[c]) > 24))
                        .count();
                    (transitions, (y - top - 2048).abs())
                })
                .unwrap()
        };
        let band = Picture {
            w: image.w,
            h: bottom - top,
            pixels: image.pixels[top as usize * stride..bottom as usize * stride].into(),
        };
        match engine(band) {
            Ok(part) => {
                if !output.text.is_empty() {
                    output.text.push('\n');
                }
                output.text.push_str(&part.text);
                output.lines.extend(part.lines.into_iter().map(|mut line| {
                    line.top += top;
                    line.bottom += top;
                    line
                }));
                if let Some(mut layout) = part.layout {
                    layout.top += top;
                    layout.bottom += top;
                    if let Some(prev) = &mut output.layout {
                        prev.left = prev.left.min(layout.left);
                        prev.right = prev.right.max(layout.right);
                        prev.bottom = prev.bottom.max(layout.bottom);
                    } else {
                        output.layout = Some(layout);
                    }
                }
            }
            Err(e)
                if matches!(
                    e.as_str(),
                    "没有识别到文字" | "未识别到文字，请框选文字后重试。"
                ) =>
            {
                ()
            }
            Err(e) => return Err(e),
        }
        top = bottom;
    }
    if output.text.is_empty() {
        Err("没有识别到文字".into())
    } else {
        Ok(output)
    }
}

pub fn recognize(image: Picture) -> Result<Ocr, String> {
    unsafe {
        windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_MULTITHREADED,
        )
        .ok()
        .map_err(|e| format!("初始化 Windows OCR 失败 · {e}"))?;
    }
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe {
                windows::Win32::System::Com::CoUninitialize();
            }
        }
    }
    let _apartment = Apartment;
    let run = || -> windows::core::Result<(String, Option<Layout>, Vec<LineBox>)> {
        let engine = OcrEngine::TryCreateFromUserProfileLanguages()?;
        let max = OcrEngine::MaxImageDimension()? as i32;
        let scale = (max as f64 / image.w.max(image.h) as f64).min(1.0);
        let width = (image.w as f64 * scale).max(1.0) as i32;
        let height = (image.h as f64 * scale).max(1.0) as i32;
        let writer = DataWriter::new()?;
        if scale < 1.0 {
            let mut resized = Vec::with_capacity((width * height * 4) as usize);
            for y in 0..height {
                for x in 0..width {
                    let i = (((y as f64 / scale) as i32) * image.w + (x as f64 / scale) as i32)
                        as usize
                        * 4;
                    resized.extend_from_slice(&image.pixels[i..i + 4]);
                }
            }
            writer.WriteBytes(&resized)?;
        } else {
            writer.WriteBytes(&image.pixels)?;
        }
        let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
            &writer.DetachBuffer()?,
            BitmapPixelFormat::Bgra8,
            width,
            height,
        )?;
        let result = engine.RecognizeAsync(&bitmap)?.get()?;
        let lines = result.Lines()?;
        let mut output = Vec::new();
        let mut boxes = Vec::new();
        let mut union: Option<(f32, f32, f32, f32)> = None;
        let mut heights = Vec::new();
        let to = |v: f32| (f64::from(v) / scale).round() as i32;
        for index in 0..lines.Size()? {
            let line = lines.GetAt(index)?;
            let words = line.Words()?;
            let mut text = line.Text()?.to_string();
            let mut join = Vec::new();
            let mut next = 0;
            let (mut l, mut t, mut r, mut b) =
                (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
            for word in 0..words.Size()? {
                let word = words.GetAt(word)?;
                let rect = word.BoundingRect()?;
                // Windows OCR often inserts a space between every Han character.
                // Keep real column gaps and spaces around Latin text.
                let token = word.Text()?.to_string();
                let han = |c| matches!(c, '\u{3400}'..='\u{9fff}' | '\u{20000}'..='\u{2ffff}');
                if let Some(gap) = text[next..].find(&token) {
                    if gap == 1 && text[next..].starts_with(' ')
                        && text[..next].ends_with(han) && token.starts_with(han)
                        && rect.X - r < rect.Height * 0.25
                    {
                        join.push(next);
                    }
                    next += gap + token.len();
                }
                l = l.min(rect.X);
                t = t.min(rect.Y);
                r = r.max(rect.X + rect.Width);
                b = b.max(rect.Y + rect.Height);
            }
            for index in join.into_iter().rev() {
                text.remove(index);
            }
            output.push(text);
            if l < r && t < b {
                heights.push(b - t);
                union = Some(match union {
                    Some((ul, ut, ur, ub)) => (ul.min(l), ut.min(t), ur.max(r), ub.max(b)),
                    None => (l, t, r, b),
                });
                boxes.push(LineBox {
                    left: to(l),
                    top: to(t),
                    right: to(r),
                    bottom: to(b),
                });
            } else {
                boxes.push(LineBox::default());
            }
        }
        let layout = union.map(|(l, t, r, b)| Layout {
            left: to(l),
            top: to(t),
            right: to(r),
            bottom: to(b),
            line_height: to(median_height(heights)).max(1),
        });
        Ok((output.join("\n"), layout, boxes))
    };
    let (text, layout, lines) =
        run().map_err(|e| format!("Windows 识字失败，请检查系统 OCR 语言包。\n{e}"))?;
    if text.trim().is_empty() {
        Err("没有识别到文字".into())
    } else {
        Ok(Ocr {
            text,
            layout,
            lines,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Move,
    Pen,
    Box,
    Ellipse,
    Arrow,
    Text,
    Mosaic,
}
#[derive(Clone, Copy)]
struct Cover {
    bg: u32,
    dx: i32,
    dy: i32,
    w: i32,
    h: i32,
}
#[derive(Clone)]
struct Mark {
    tool: Tool,
    points: Vec<(i32, i32)>,
    text: String,
    color: u32,
    width: i32,
    font_size: i32,
    cover: Option<Cover>,
    overlay: bool,
}
impl Mark {
    fn invalidate_ocr(&self) {
        if !self.overlay {
            crate::cancel_ocr();
        }
    }

    fn bounds(&self) -> RECT {
        if self.tool == Tool::Text {
            let (x, y) = self.points[0];
            let lines = self.text.lines().count().max(1) as i32;
            let width = self
                .text
                .lines()
                .map(|l| l.chars().count())
                .max()
                .unwrap_or(1) as i32
                * self.font_size;
            let mut r = rect(x, y, width.max(36), lines * (self.font_size + 4) + 5);
            if let Some(cover) = self.cover {
                let c = rect(x + cover.dx, y + cover.dy, cover.w, cover.h);
                r.left = r.left.min(c.left);
                r.top = r.top.min(c.top);
                r.right = r.right.max(c.right);
                r.bottom = r.bottom.max(c.bottom);
            }
            return r;
        }
        let mut r = box_between(self.points[0], *self.points.last().unwrap());
        if self.tool == Tool::Pen {
            for &(x, y) in &self.points {
                r.left = r.left.min(x);
                r.right = r.right.max(x);
                r.top = r.top.min(y);
                r.bottom = r.bottom.max(y);
            }
        }
        r
    }
    unsafe fn draw(&self, dc: HDC, image: &Picture) {
        let (x, y) = self.points[0];
        let (u, v) = *self.points.last().unwrap();
        let area = self.bounds();
        let pen = CreatePen(PS_SOLID, self.width, self.color);
        let prior = SelectObject(dc, pen);
        let brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
        match self.tool {
            Tool::Pen => {
                MoveToEx(dc, x, y, null_mut());
                for &(p, q) in &self.points[1..] {
                    LineTo(dc, p, q);
                }
            }
            Tool::Box => {
                Rectangle(dc, area.left, area.top, area.right, area.bottom);
            }
            Tool::Ellipse => {
                Ellipse(dc, area.left, area.top, area.right, area.bottom);
            }
            Tool::Arrow => {
                MoveToEx(dc, x, y, null_mut());
                LineTo(dc, u, v);
                let angle = ((v - y) as f64).atan2((u - x) as f64);
                for delta in [-0.55, 0.55] {
                    MoveToEx(dc, u, v, null_mut());
                    LineTo(
                        dc,
                        u - ((angle + delta).cos() * 17.0) as i32,
                        v - ((angle + delta).sin() * 17.0) as i32,
                    );
                }
            }
            Tool::Text => {
                if let Some(cover) = self.cover {
                    fill(
                        dc,
                        rect(x + cover.dx, y + cover.dy, cover.w, cover.h),
                        cover.bg,
                    );
                }
                let face = font(self.font_size, 500, w!("Microsoft YaHei UI"), 96);
                label(
                    dc,
                    rect(x, y, 3000, 2000),
                    &self.text,
                    face,
                    self.color,
                    DT_LEFT | DT_TOP,
                );
                DeleteObject(face);
            }
            Tool::Mosaic => {
                for y in (area.top.max(0)..area.bottom.min(image.h)).step_by(12) {
                    for x in (area.left.max(0)..area.right.min(image.w)).step_by(12) {
                        let cx = (x + 5).min(image.w - 1);
                        let cy = (y + 5).min(image.h - 1);
                        let i = (cy as usize * image.w as usize + cx as usize) * 4;
                        let b = &image.pixels[i..i + 3];
                        fill(
                            dc,
                            rect(x, y, 12.min(area.right - x), 12.min(area.bottom - y)),
                            rgb(b[2] as u32, b[1] as u32, b[0] as u32),
                        );
                    }
                }
            }
            Tool::Move => {}
        }
        SelectObject(dc, brush);
        SelectObject(dc, prior);
        DeleteObject(pen);
    }
}
fn box_between(a: (i32, i32), b: (i32, i32)) -> RECT {
    rect(
        a.0.min(b.0),
        a.1.min(b.1),
        (a.0 - b.0).abs(),
        (a.1 - b.1).abs(),
    )
}
const TOOLS: [(Tool, &str); 7] = [
    (Tool::Move, "选择与移动"),
    (Tool::Box, "方框"),
    (Tool::Ellipse, "椭圆"),
    (Tool::Arrow, "箭头"),
    (Tool::Pen, "画笔"),
    (Tool::Mosaic, "马赛克"),
    (Tool::Text, "文字"),
];
pub const COLORS: [u32; 6] = [
    rgb(244, 66, 97),
    rgb(53, 101, 240),
    rgb(21, 174, 137),
    rgb(255, 148, 50),
    WHITE,
    NAVY,
];
const TEXT_TRANSLATION: i32 = 8;
const COPY_OCR: i32 = 9;
const TOOLBAR_W: i32 = 289 + COMMANDS.len() as i32 * 32 + 5;
const TOOLBAR_H: i32 = 44;
const PALETTE_W: i32 = 304;
const PALETTE_H: i32 = 36;
const BAR_EDGE: u32 = rgb(220, 227, 239);
const BAR_HOVER: u32 = rgb(241, 245, 253);
const BAR_ACTIVE: u32 = rgb(228, 237, 255);
const HANDLE: u32 = rgb(65, 124, 241);
const STYLE_GAP: i32 = 8;
const HINT_TIMER: usize = 1;
const WM_MOUSELEAVE: u32 = 0x02a3;
const WIDTHS: [i32; 3] = [2, 4, 7];
const SWATCHES: [usize; 6] = [0, 3, 2, 1, 5, 4];
const COLOR_NAMES: [&str; 6] = ["红色", "蓝色", "绿色", "橙色", "白色", "深蓝"];
const COMMANDS: [(i32, &str, &str); 11] = [
    (6, "重选", "\u{e72c}"),
    (7, "全屏  Ctrl+A", "\u{e740}"),
    (2, "识字翻译", "\u{e8c1}"),
    (scroll::START, "向下滚动截图  Ctrl+L", ""),
    (COPY_OCR, "识别并复制文字  Ctrl+O", ""),
    (TEXT_TRANSLATION, "文本翻译  Ctrl+T", ""),
    (1, "钉图  Ctrl+P", "\u{e718}"),
    (0, "撤销  Ctrl+Z", "\u{e7a7}"),
    (3, "保存 PNG  Ctrl+S", "\u{e74e}"),
    (5, "取消  Esc", "\u{e711}"),
    (4, "复制  Enter", "\u{e73e}"),
];

fn centered(r: RECT, size: i32) -> RECT {
    rect(
        (r.left + r.right - size) / 2,
        (r.top + r.bottom - size) / 2,
        size,
        size,
    )
}

unsafe fn capture_icon(dc: HDC, r: RECT, id: i32) {
    let r = centered(r, 18);
    let pen = CreatePen(PS_SOLID, 1, INK);
    let old = SelectObject(dc, pen);
    let line = |path: &[(i32, i32)]| {
        let points = path
            .iter()
            .map(|&(x, y)| POINT {
                x: r.left + x,
                y: r.top + y,
            })
            .collect::<Vec<_>>();
        Polyline(dc, points.as_ptr(), points.len() as i32);
    };
    match id {
        scroll::START => {
            line(&[(2, 6), (2, 2), (15, 2), (15, 6)]);
            line(&[(2, 11), (2, 15), (15, 15), (15, 11)]);
            line(&[(9, 5), (9, 12)]);
            line(&[(6, 9), (9, 12), (12, 9)]);
        }
        COPY_OCR => {
            for (x, y, dx, dy) in [
                (2, 2, 3, 3),
                (15, 2, -3, 3),
                (2, 15, 3, -3),
                (15, 15, -3, -3),
            ] {
                line(&[(x + dx, y), (x, y), (x, y + dy)]);
            }
            line(&[(5, 7), (5, 5), (12, 5), (12, 7)]);
            line(&[(9, 5), (9, 12)]);
            line(&[(7, 12), (11, 12)]);
        }
        TEXT_TRANSLATION => {
            line(&[
                (3, 2),
                (14, 2),
                (16, 4),
                (16, 11),
                (14, 13),
                (9, 13),
                (5, 16),
                (5, 13),
                (3, 13),
                (1, 11),
                (1, 4),
                (3, 2),
            ]);
            line(&[(6, 11), (9, 5), (12, 11)]);
            line(&[(7, 9), (11, 9)]);
        }
        _ => {}
    }
    SelectObject(dc, old);
    DeleteObject(pen);
}

unsafe fn tool_icon(dc: HDC, r: RECT, tool: Tool, ink: u32) {
    let r = centered(r, 18);
    let (x, y) = (r.left, r.top);
    let pen = CreatePen(PS_SOLID, 1, ink);
    let old_pen = SelectObject(dc, pen);
    let old_brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
    let stroke = |path: &[(i32, i32)]| {
        let points: Vec<_> = path
            .iter()
            .map(|&(a, b)| POINT { x: x + a, y: y + b })
            .collect();
        Polyline(dc, points.as_ptr(), points.len() as i32);
    };
    match tool {
        Tool::Move => stroke(&[
            (4, 2),
            (4, 15),
            (8, 12),
            (11, 17),
            (13, 16),
            (10, 11),
            (15, 11),
            (4, 2),
        ]),
        Tool::Box => {
            RoundRect(dc, x + 2, y + 2, x + 16, y + 16, 3, 3);
        }
        Tool::Ellipse => {
            Ellipse(dc, x + 2, y + 2, x + 16, y + 16);
        }
        Tool::Arrow => {
            stroke(&[(3, 14), (14, 3)]);
            stroke(&[(7, 3), (14, 3), (14, 10)]);
        }
        Tool::Pen => {
            stroke(&[(2, 15), (4, 10), (12, 2), (15, 5), (7, 13), (2, 15)]);
            stroke(&[(10, 4), (13, 7)]);
        }
        Tool::Mosaic => {
            RoundRect(dc, x + 2, y + 2, x + 16, y + 16, 3, 3);
            fill(dc, rect(x + 4, y + 4, 5, 5), ink);
            fill(dc, rect(x + 9, y + 9, 5, 5), ink);
        }
        Tool::Text => {
            stroke(&[(3, 5), (3, 3), (15, 3), (15, 5)]);
            stroke(&[(9, 3), (9, 15)]);
            stroke(&[(6, 15), (12, 15)]);
        }
    }
    SelectObject(dc, old_brush);
    SelectObject(dc, old_pen);
    DeleteObject(pen);
}

fn handles(r: RECT) -> [((i32, i32), (i32, i32)); 8] {
    let mid_x = r.left + (r.right - r.left) / 2;
    let mid_y = r.top + (r.bottom - r.top) / 2;
    [
        ((r.left, r.top), (-1, -1)),
        ((r.right, r.top), (1, -1)),
        ((r.left, r.bottom), (-1, 1)),
        ((r.right, r.bottom), (1, 1)),
        ((mid_x, r.top), (0, -1)),
        ((mid_x, r.bottom), (0, 1)),
        ((r.left, mid_y), (-1, 0)),
        ((r.right, mid_y), (1, 0)),
    ]
}

fn handle_at(r: RECT, x: i32, y: i32) -> Option<(i32, i32)> {
    handles(r)
        .into_iter()
        .find(|&((u, v), _)| (x - u).abs() <= 6 && (y - v).abs() <= 6)
        .map(|(_, side)| side)
}

fn resized(r: RECT, side: (i32, i32), (x, y): (i32, i32)) -> RECT {
    let bounds = |side, v: i32, lo: i32, hi: i32| {
        let fixed = if side < 0 { hi } else { lo };
        if side != 0 && (v - fixed).abs() >= 4 {
            (v.min(fixed), v.max(fixed))
        } else {
            (lo, hi)
        }
    };
    let (left, right) = bounds(side.0, x, r.left, r.right);
    let (top, bottom) = bounds(side.1, y, r.top, r.bottom);
    RECT {
        left,
        top,
        right,
        bottom,
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Tool(usize),
    Color(usize),
    Weight(usize),
    Style,
    Run(i32),
    Grip,
}
#[derive(Default, Clone, Copy)]
enum Drag {
    #[default]
    None,
    Region((i32, i32)),
    SelectText,
    Draw,
    Move(usize, (i32, i32)),
    Toolbar(i32, i32),
    Command(i32),
    Resize {
        side: (i32, i32),
        original: RECT,
    },
}
struct Snip {
    scroll: Option<scroll::Scroll>,
    auto_ocr: Option<crate::OcrDestination>,
    cursor: Option<(i32, i32)>,
    hwnd: HWND,
    image: Picture,
    area: Option<RECT>,
    tool: Tool,
    marks: Vec<Mark>,
    redo: Vec<Mark>,
    drag: Drag,
    selected: Option<usize>,
    color: usize,
    line_width: i32,
    toolbar_at: Option<(i32, i32)>,
    hover: Option<Action>,
    show_hint: bool,
    styles_open: bool,
    layout: Option<(RECT, Layout, Vec<LineBox>)>,
    text_layer: Option<TextLayer>,
    font: HFONT,
    icons: HFONT,
}
impl Drop for Snip {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.font);
            DeleteObject(self.icons);
        }
    }
}
impl Snip {
    fn choose_region(&mut self, full_screen: bool) {
        self.area = full_screen.then(|| self.image.area());
        self.layout = None;
        self.text_layer = None;
        self.selected = None;
        self.drag = Drag::None;
        self.toolbar_at = None;
        self.hover = None;
        self.show_hint = false;
        self.styles_open = false;
        if !full_screen {
            self.tool = Tool::Move;
            self.marks.clear();
            self.redo.clear();
        }
    }

    fn finish_drag(&mut self, point: (i32, i32), canceled: bool) -> Option<i32> {
        let (x, y) = (
            point.0.clamp(0, self.image.w),
            point.1.clamp(0, self.image.h),
        );
        let drag = std::mem::take(&mut self.drag);
        match drag {
            Drag::Command(id) if !canceled && contains(self.tool_rect(Action::Run(id)), x, y) => {
                return Some(id)
            }
            Drag::Region(start) => {
                let r = box_between(start, (x, y));
                self.area =
                    (!canceled && r.right - r.left >= 4 && r.bottom - r.top >= 4).then_some(r);
                if self.area.is_some() {
                    LAST_REGION.set(self.area);
                }
            }
            Drag::Resize { side, original } => {
                self.area = Some(if canceled {
                    original
                } else {
                    resized(original, side, (x, y))
                });
                if !canceled {
                    LAST_REGION.set(self.area);
                }
            }
            Drag::Draw if canceled => {
                self.marks.pop();
            }
            _ => {}
        }
        None
    }

    fn toolbar(&self) -> RECT {
        let Some(r) = self.area else {
            return rect(0, 0, 0, 0);
        };
        let width = TOOLBAR_W.min(self.image.w);
        let full_height = TOOLBAR_H + STYLE_GAP + PALETTE_H;
        let (x, y) = self.toolbar_at.unwrap_or_else(|| {
            let below = self.image.h - r.bottom - 10;
            let above = r.top - 10;
            let y = if below >= full_height || below >= above {
                r.bottom + 10
            } else {
                r.top - TOOLBAR_H - 10
            };
            (r.right - width, y)
        });
        rect(
            x.clamp(0, self.image.w - width),
            y.clamp(0, (self.image.h - TOOLBAR_H).max(0)),
            width,
            TOOLBAR_H,
        )
    }

    fn palette(&self) -> RECT {
        let bar = self.toolbar();
        let width = PALETTE_W.min(self.image.w);
        let below = bar.bottom + STYLE_GAP;
        let above = bar.top - STYLE_GAP - PALETTE_H;
        let fits_below = below + PALETTE_H <= self.image.h;
        let under_crop = self.area.is_some_and(|area| bar.top >= area.bottom);
        let y = if fits_below && (under_crop || above < 0) {
            below
        } else if above >= 0 {
            above
        } else {
            below.min((self.image.h - PALETTE_H).max(0))
        };
        rect(bar.left, y, width, PALETTE_H)
    }

    fn tool_rect(&self, action: Action) -> RECT {
        let (bar, base, x, y, w, h) = match action {
            Action::Color(n) => {
                let i = SWATCHES.iter().position(|&color| color == n).unwrap_or(0) as i32;
                (self.palette(), PALETTE_W, 115 + i * 30, 4, 28, 28)
            }
            Action::Weight(n) => (self.palette(), PALETTE_W, 8 + n as i32 * 30, 4, 28, 28),
            Action::Tool(n) => (self.toolbar(), TOOLBAR_W, 27 + n as i32 * 32, 6, 30, 32),
            Action::Style => (self.toolbar(), TOOLBAR_W, 251, 6, 30, 32),
            Action::Run(id) => {
                let i = COMMANDS.iter().position(|cmd| cmd.0 == id).unwrap_or(0) as i32;
                (self.toolbar(), TOOLBAR_W, 289 + 32 * i, 6, 30, 32)
            }
            Action::Grip => (self.toolbar(), TOOLBAR_W, 4, 6, 20, 32),
        };
        let scale = |n| n * (bar.right - bar.left) / base;
        rect(bar.left + scale(x), bar.top + y, scale(w), h)
    }

    fn in_toolbar(&self, x: i32, y: i32) -> bool {
        contains(self.toolbar(), x, y) || self.styles_open && contains(self.palette(), x, y)
    }

    fn action_at(&self, x: i32, y: i32) -> Option<Action> {
        if self.area.is_none() || matches!(self.drag, Drag::Region(_) | Drag::Resize { .. }) {
            return None;
        }
        if self.styles_open && contains(self.palette(), x, y) {
            return (0..COLORS.len())
                .map(Action::Color)
                .chain((0..WIDTHS.len()).map(Action::Weight))
                .find(|&a| contains(self.tool_rect(a), x, y));
        }
        if !contains(self.toolbar(), x, y) {
            return None;
        }
        (0..TOOLS.len())
            .map(Action::Tool)
            .chain([Action::Style, Action::Grip])
            .chain(COMMANDS.into_iter().map(|(id, _, _)| Action::Run(id)))
            .find(|&a| contains(self.tool_rect(a), x, y))
    }

    unsafe fn highlight(&self, dc: HDC, action: Action, active: bool) -> RECT {
        let r = self.tool_rect(action);
        if active || self.hover == Some(action) {
            let bg = if active { BAR_ACTIVE } else { BAR_HOVER };
            round(dc, r, bg, bg, 8);
        }
        r
    }

    unsafe fn paint_toolbar(&self, dc: HDC) {
        let bar = self.toolbar();
        round(dc, bar, WHITE, BAR_EDGE, 12);
        for (i, &(tool, _)) in TOOLS.iter().enumerate() {
            let active = tool == self.tool && self.text_layer.is_none();
            let r = self.highlight(dc, Action::Tool(i), active);
            tool_icon(dc, r, tool, if active { BLUE } else { INK });
        }
        let style = self.highlight(dc, Action::Style, self.styles_open);
        let grip = self.highlight(dc, Action::Grip, false);
        for (r, icon, ink) in [
            (style, "\u{e90e}", if self.styles_open { BLUE } else { INK }),
            (grip, "\u{e784}", MUTED),
        ] {
            label(
                dc,
                r,
                icon,
                self.icons,
                ink,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        }
        let commands = self.tool_rect(Action::Run(6));
        fill(dc, rect(commands.left - 4, bar.top + 12, 1, 20), BAR_EDGE);
        let active = if self.text_layer.is_some() || copying_ocr() { COPY_OCR } else { 4 };
        for (id, _, icon) in COMMANDS {
            let r = self.highlight(dc, Action::Run(id), id == active);
            if icon.is_empty() {
                capture_icon(dc, r, id);
            } else {
                label(
                    dc,
                    r,
                    icon,
                    self.icons,
                    if id == 4 { BLUE } else { INK },
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
            }
        }
        if self.styles_open {
            let palette = self.palette();
            round(dc, palette, WHITE, BAR_EDGE, 11);
            for (i, width) in WIDTHS.into_iter().enumerate() {
                let active = self.line_width == width;
                let r = self.highlight(dc, Action::Weight(i), active);
                let size = width + 4;
                let dot = centered(r, size);
                let ink = if active { BLUE } else { INK };
                round(dc, dot, ink, ink, size);
            }
            let colors = self.tool_rect(Action::Color(SWATCHES[0]));
            fill(dc, rect(colors.left - 7, palette.top + 8, 1, 20), BAR_EDGE);
            for (i, color) in COLORS.into_iter().enumerate() {
                let r = self.highlight(dc, Action::Color(i), i == self.color);
                round(
                    dc,
                    centered(r, 15),
                    color,
                    if color == WHITE { BAR_EDGE } else { color },
                    4,
                );
            }
        }
        if let Some(action) = self.hover.filter(|_| self.show_hint) {
            let title = match action {
                Action::Tool(i) => TOOLS[i].1,
                Action::Run(COPY_OCR) if self.text_layer.is_some() => "复制全文  Ctrl+O",
                Action::Run(2) if self.marks.iter().any(|m| m.overlay) => "撤销贴图",
                Action::Run(id @ (2 | TEXT_TRANSLATION | COPY_OCR))
                    if crate::with_app(|a| {
                        a.settings.text("ocr_engine") == "ocr_space"
                            && a.overlay_text.is_empty()
                            && a.ocr_destination.is_none()
                    })
                    .unwrap_or(false) =>
                {
                    if id == TEXT_TRANSLATION {
                        "文本翻译（上传选区识字）"
                    } else {
                        "云端识字（上传选区）"
                    }
                }
                Action::Run(id) => COMMANDS.iter().find(|a| a.0 == id).map_or("", |a| a.1),
                Action::Style => "颜色与线宽",
                Action::Grip => "拖动工具栏",
                Action::Color(i) => COLOR_NAMES[i],
                Action::Weight(i) => ["细线", "中线", "粗线"][i],
            };
            let r = self.tool_rect(action);
            let size = title
                .chars()
                .map(|c| if c.is_ascii() { 7 } else { 13 })
                .sum::<i32>()
                + 16;
            let palette = self.palette();
            let above = r.top - 32;
            let y = if above >= 1
                && !(self.styles_open && above < palette.bottom && r.top > palette.top)
            {
                above
            } else {
                let below = if self.styles_open && palette.top > r.top {
                    palette.bottom + 4
                } else {
                    r.bottom + 7
                };
                below.min((self.image.h - 26).max(0))
            };
            let bubble = rect(
                (r.left + (r.right - r.left - size) / 2).clamp(0, (self.image.w - size).max(0)),
                y,
                size,
                24,
            );
            round(dc, bubble, NAVY, NAVY, 7);
            label(
                dc,
                bubble,
                title,
                self.font,
                WHITE,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        }
    }

    fn color_at_cursor(&self) -> Option<String> {
        let (x, y) = self.cursor?;
        if self.area.is_some() || !contains(self.image.area(), x, y) {
            return None;
        }
        let i = (y as usize * self.image.w as usize + x as usize) * 4;
        let p = self.image.pixels.get(i..i + 3)?;
        Some(format!("#{:02X}{:02X}{:02X}", p[2], p[1], p[0]))
    }

    unsafe fn paint(&self, dc: HDC) {
        self.image.draw(dc, self.image.area(), self.image.area());
        tint(dc, self.image.area(), rgb(15, 24, 37), 102);
        if let Some(r) = self.area {
            if r.right > r.left && r.bottom > r.top {
                self.image.draw(dc, r, r);
            }
            let save = SaveDC(dc);
            IntersectClipRect(dc, r.left, r.top, r.right, r.bottom);
            for m in &self.marks {
                if !m.overlay || self.text_layer.is_none() {
                    m.draw(dc, &self.image);
                }
            }
            if let Some(layer) = &self.text_layer {
                layer.paint(dc, r.left, r.top);
            }
            if let Some(index) = self.selected {
                if let Some(m) = self.marks.get(index) {
                    let b = m.bounds();
                    let p = CreatePen(PS_DOT, 1, WHITE);
                    let old = SelectObject(dc, p);
                    let brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
                    Rectangle(dc, b.left - 5, b.top - 5, b.right + 5, b.bottom + 5);
                    SelectObject(dc, brush);
                    SelectObject(dc, old);
                    DeleteObject(p);
                }
            }
            RestoreDC(dc, save);
            let outline = CreatePen(PS_SOLID, 2, rgb(75, 143, 255));
            let old = SelectObject(dc, outline);
            let brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
            Rectangle(dc, r.left, r.top, r.right, r.bottom);
            SelectObject(dc, brush);
            SelectObject(dc, old);
            DeleteObject(outline);
            for ((x, y), _) in handles(r) {
                round(dc, rect(x - 4, y - 4, 8, 8), WHITE, HANDLE, 8);
            }
            if self.text_layer.is_none() && !copying_ocr() {
                let size = format!("{} × {}", r.right - r.left, r.bottom - r.top);
                let size_w = size.chars().count() as i32 * 7 + 16;
                let size_x = r.left.clamp(0, (self.image.w - size_w).max(0));
                let size_box = rect(size_x, (r.top - 27).max(2), size_w, 21);
                round(dc, size_box, NAVY, NAVY, 6);
                label(
                    dc,
                    size_box,
                    &size,
                    self.font,
                    WHITE,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
            }
            if !matches!(self.drag, Drag::Region(_) | Drag::Resize { .. }) {
                self.paint_toolbar(dc);
            }
        } else {
            if let (Some((x, y)), Some(hex)) = (self.cursor, self.color_at_cursor()) {
                let left = if x + 150 < self.image.w {
                    x + 20
                } else {
                    x - 150
                };
                let top = if y + 180 < self.image.h {
                    y + 20
                } else {
                    y - 180
                };
                fill(dc, rect(left, top, 130, 158), NAVY);
                SetStretchBltMode(dc, COLORONCOLOR);
                let sx = (x - 7).clamp(0, (self.image.w - 15).max(0));
                let sy = (y - 7).clamp(0, (self.image.h - 15).max(0));
                StretchDIBits(
                    dc,
                    left + 5,
                    top + 5,
                    120,
                    120,
                    sx,
                    self.image.h - sy - 15,
                    15,
                    15,
                    self.image.pixels.as_ptr().cast(),
                    &bitmap_info(self.image.w, self.image.h),
                    DIB_RGB_COLORS,
                    SRCCOPY,
                );
                let px = left + 5 + (x - sx) * 8;
                let py = top + 5 + (y - sy) * 8;
                let brush = CreateSolidBrush(BLUE);
                FrameRect(dc, &rect(px - 1, py - 1, 10, 10), brush);
                DeleteObject(brush);
                label(
                    dc,
                    rect(left, top + 125, 130, 33),
                    &format!("{hex}  C 复制"),
                    self.font,
                    WHITE,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
            }
            let b = rect((self.image.w - 410) / 2, 18, 410, 42);
            round(dc, b, NAVY, NAVY, 18);
            label(
                dc,
                b,
                if self.auto_ocr.is_some()
                    && crate::with_settings(|s| s.text("ocr_engine") == "ocr_space")
                        .unwrap_or(false)
                {
                    "松开后上传选区到 OCR.Space 识字       Esc 取消"
                } else {
                    "拖动框选     R 恢复上次选区     Ctrl+A 全屏     Esc 取消"
                },
                self.font,
                WHITE,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        }
    }
    unsafe fn result(&self, include_overlay: bool) -> Option<Picture> {
        if let Some(scroll) = &self.scroll {
            return Some(scroll.picture());
        }
        let area = self.area?;
        render(area.right - area.left, area.bottom - area.top, |dc| {
            self.image.draw(
                dc,
                rect(0, 0, area.right - area.left, area.bottom - area.top),
                area,
            );
            SetViewportOrgEx(dc, -area.left, -area.top, null_mut());
            for mark in self
                .marks
                .iter()
                .filter(|mark| !mark.overlay || (include_overlay && self.text_layer.is_none()))
            {
                mark.draw(dc, &self.image);
            }
        })
    }
}
thread_local! {static SNIP:RefCell<Option<Snip>>=const{RefCell::new(None)}; static PINS:RefCell<Vec<(HWND,Picture)>>=const{RefCell::new(Vec::new())};}
pub unsafe fn initialize() {
    class(w!("CodePointRustSnip"), Some(proc), IDC_CROSS);
    class(w!("CodePointRustPin"), Some(pin_proc), IDC_ARROW);
}
pub(super) unsafe fn start_for_ocr(destination: crate::OcrDestination) {
    if is_open() {
        return;
    }
    start();
    SNIP.with_borrow_mut(|s| {
        if let Some(s) = s {
            s.auto_ocr = Some(destination);
        }
    });
}

unsafe fn finish_auto_ocr() {
    let dest = SNIP.with_borrow_mut(|s| {
        let s = s.as_mut()?;
        s.area?;
        s.auto_ocr.take()
    });
    if let Some(dest) = dest {
        crate::request_ocr(dest);
    }
}

thread_local! {
    static LAST_REGION: std::cell::Cell<Option<RECT>> = const {std::cell::Cell::new(None)};
}
static SAVING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub unsafe fn quick_save() {
    use std::sync::atomic::Ordering;
    if is_open() || SAVING.load(Ordering::Acquire) {
        return;
    }
    let Some(worker) = crate::worker() else {
        return;
    };
    let mut cursor: POINT = zeroed();
    let mut monitor: MONITORINFO = zeroed();
    monitor.cbSize = size_of::<MONITORINFO>() as u32;
    if GetCursorPos(&mut cursor) == 0
        || GetMonitorInfoW(
            MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST),
            &mut monitor,
        ) == 0
    {
        crate::notify("找不到鼠标所在的显示器。");
        return;
    }
    let Some(image) = desktop(monitor.rcMonitor) else {
        crate::notify("无法捕获当前屏幕。");
        return;
    };
    let folder = crate::with_settings(|s| s.text("screenshot_directory").trim().to_owned())
        .unwrap_or_default();
    let path = if folder.is_empty() {
        let Some(path) = file_dialog(crate::host(), true, true) else {
            return;
        };
        path
    } else {
        let mut t: SYSTEMTIME = zeroed();
        windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t);
        Path::new(&folder).join(format!(
            "CodePoint-{:04}{:02}{:02}-{:02}{:02}{:02}-{:03}.png",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
        ))
    };
    SAVING.store(true, Ordering::Release);
    std::thread::spawn(move || {
        let result = if folder.is_empty() {
            image.save(&path)
        } else {
            image.png().and_then(|bytes| {
                use std::io::Write;
                std::fs::File::create_new(&path)
                    .and_then(|mut f| f.write_all(&bytes))
                    .map_err(|e| e.to_string())
            })
        };
        SAVING.store(false, Ordering::Release);
        crate::post(&worker, crate::Event::Saved(result.map(|_| path)));
    });
}

pub unsafe fn start() {
    if SNIP.with_borrow(|s| s.is_some()) {
        return;
    }
    let r = rect(
        GetSystemMetrics(SM_XVIRTUALSCREEN),
        GetSystemMetrics(SM_YVIRTUALSCREEN),
        GetSystemMetrics(SM_CXVIRTUALSCREEN),
        GetSystemMetrics(SM_CYVIRTUALSCREEN),
    );
    let Some(image) = desktop(r) else {
        crate::show_error("无法捕获桌面");
        return;
    };
    let hwnd = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
        w!("CodePointRustSnip"),
        w!("截图"),
        WS_POPUP,
        r.left,
        r.top,
        image.w,
        image.h,
        null_mut(),
        null_mut(),
        instance(),
        null(),
    );
    if hwnd.is_null() {
        return;
    }
    SNIP.replace(Some(Snip {
        hwnd,
        image,
        area: None,
        tool: Tool::Move,
        marks: Vec::new(),
        redo: Vec::new(),
        drag: Drag::None,
        selected: None,
        color: 0,
        line_width: 4,
        toolbar_at: None,
        hover: None,
        show_hint: false,
        styles_open: false,
        scroll: None,
        auto_ocr: None,
        cursor: None,
        layout: None,
        text_layer: None,
        icons: font(16, 400, GLYPHS, 96),
        font: font(13, 500, w!("Microsoft YaHei UI"), 96),
    }));
    foreground(hwnd);
}
pub unsafe fn ocr_image() -> Option<Picture> {
    SNIP.with_borrow(|s| s.as_ref()?.result(false))
}

pub fn set_layout(layout: Option<Layout>, lines: Vec<LineBox>) {
    SNIP.with_borrow_mut(|s| {
        if let Some(scene) = s.as_mut() {
            let area = scene.area;
            scene.layout = area.map(|area| (area, layout.unwrap_or_default(), lines));
        }
    });
}
fn copying_ocr() -> bool {
    crate::with_app(|a| a.ocr_destination == Some(crate::OcrDestination::Copy)).unwrap_or(false)
}

pub unsafe fn refresh() {
    if let Some(hwnd) = window() {
        InvalidateRect(hwnd, null(), 0);
    }
}

pub unsafe fn enable_text_selection(text: &str) {
    SNIP.with_borrow_mut(|state| {
        let Some(scene) = state else { return };
        let boxes = scene.layout.as_ref().map_or(&[][..], |(_, _, lines)| lines.as_slice());
        scene.text_layer = Some(TextLayer::new(text, boxes, scene.font));
        scene.selected = None;
        scene.tool = Tool::Move;
        scene.styles_open = false;
        scene.show_hint = false;
        scene.hover = None;
    });
    scroll::show_text_view();
    refresh();
}

fn same_area(a: RECT, b: RECT) -> bool {
    a.left == b.left && a.top == b.top && a.right == b.right && a.bottom == b.bottom
}
fn dominant_color(image: &Picture, region: RECT) -> u32 {
    use std::collections::HashMap;
    let left = region.left.clamp(0, image.w);
    let top = region.top.clamp(0, image.h);
    let right = region.right.clamp(0, image.w);
    let bottom = region.bottom.clamp(0, image.h);
    if right <= left || bottom <= top {
        return rgb(255, 255, 255);
    }
    let mut counts: HashMap<u32, usize> = HashMap::new();
    for y in top..bottom {
        for x in left..right {
            let i = ((y * image.w + x) * 4) as usize;
            let p = &image.pixels[i..i + 3];
            let key = (u32::from(p[2]) << 16) | (u32::from(p[1]) << 8) | u32::from(p[0]);
            *counts.entry(key).or_insert(0) += 1;
        }
    }
    counts
        .into_iter()
        .max_by_key(|&(_, n)| n)
        .map(|(v, _)| rgb((v >> 16) & 255, (v >> 8) & 255, v & 255))
        .unwrap_or_else(|| rgb(255, 255, 255))
}
fn contrast_ink(background: u32) -> u32 {
    let r = background & 255;
    let g = (background >> 8) & 255;
    let b = (background >> 16) & 255;
    if r * 299 + g * 587 + b * 114 >= 140_000 {
        rgb(24, 28, 36)
    } else {
        rgb(245, 247, 250)
    }
}
fn overlay_marks(
    value: &str,
    area: RECT,
    layout: Layout,
    lines: &[LineBox],
    image: &Picture,
    color: u32,
    line_width: i32,
) -> Vec<Mark> {
    let translated: Vec<&str> = value.lines().map(|l| l.trim_end_matches('\r')).collect();
    if !lines.is_empty() && translated.len() == lines.len() {
        let mut marks = Vec::new();
        for (text, line) in translated.iter().zip(lines) {
            if line.right <= line.left || line.bottom <= line.top || text.trim().is_empty() {
                continue;
            }
            let left = area.left + line.left;
            let top = area.top + line.top;
            let cover = RECT {
                left: (left - 2).max(area.left),
                top: (top - 2).max(area.top),
                right: (area.left + line.right + 2).min(area.right),
                bottom: (area.top + line.bottom + 2).min(area.bottom),
            };
            if cover.right <= cover.left || cover.bottom <= cover.top {
                continue;
            }
            let bg = dominant_color(image, cover);
            let font_size =
                ((f64::from(line.bottom - line.top) * 0.92).round() as i32).clamp(9, 40);
            marks.push(Mark {
                tool: Tool::Text,
                points: vec![(left, top)],
                text: (*text).to_owned(),
                color: contrast_ink(bg),
                width: line_width,
                font_size,
                cover: Some(Cover {
                    bg,
                    dx: cover.left - left,
                    dy: cover.top - top,
                    w: cover.right - cover.left,
                    h: cover.bottom - cover.top,
                }),
                overlay: true,
            });
        }
        if !marks.is_empty() {
            return marks;
        }
    }
    let (x, y, font_size) = if layout.right > layout.left && layout.bottom > layout.top {
        (
            area.left + layout.left,
            area.top + layout.top,
            ((f64::from(layout.line_height) * 0.92).round() as i32).clamp(9, 40),
        )
    } else {
        (area.left + 12, area.top + 12, 22)
    };
    vec![Mark {
        tool: Tool::Text,
        points: vec![(x, y)],
        text: value.to_owned(),
        color,
        width: line_width,
        font_size,
        cover: None,
        overlay: true,
    }]
}
pub fn remove_overlay() -> bool {
    SNIP.with_borrow_mut(|s| {
        let Some(scene) = s.as_mut() else {
            return false;
        };
        if !scene.marks.iter().any(|m| m.overlay) {
            return false;
        }
        let selected_overlay = scene
            .selected
            .and_then(|i| scene.marks.get(i))
            .is_some_and(|m| m.overlay);
        scene.marks.retain(|m| !m.overlay);
        scene.redo.retain(|m| !m.overlay);
        if selected_overlay || scene.selected.is_some_and(|i| i >= scene.marks.len()) {
            scene.selected = None;
        }
        let hwnd = scene.hwnd;
        unsafe {
            InvalidateRect(hwnd, null(), 0);
        }
        true
    })
}
pub unsafe fn apply_overlay(value: String) {
    let h = SNIP.with_borrow_mut(|s| {
        let scene = s.as_mut()?;
        let r = scene.area?;
        let layout = scene
            .layout
            .as_ref()
            .filter(|(area, layout, lines)| {
                same_area(*area, r)
                    && layout.right > layout.left
                    && layout.bottom > layout.top
                    && !lines.is_empty()
            })
            .map(|(_, layout, lines)| (*layout, lines.clone()));
        let marks = match layout {
            Some((layout, lines)) => overlay_marks(
                &value,
                r,
                layout,
                &lines,
                &scene.image,
                COLORS[scene.color],
                scene.line_width,
            ),
            None => overlay_marks(
                &value,
                r,
                Layout::default(),
                &[],
                &scene.image,
                COLORS[scene.color],
                scene.line_width,
            ),
        };
        let count = marks.len();
        scene.marks.extend(marks);
        if count > 0 && scene.text_layer.is_none() {
            scene.selected = Some(scene.marks.len() - 1);
        }
        Some(scene.hwnd)
    });
    if let Some(h) = h {
        InvalidateRect(h, null(), 0);
    }
}
pub fn is_open() -> bool {
    SNIP.with_borrow(|s| s.is_some())
}
pub fn window() -> Option<HWND> {
    SNIP.with_borrow(|s| s.as_ref().map(|s| s.hwnd))
}
fn selection(scene: &Snip, x: i32, y: i32) -> Option<usize> {
    scene.marks.iter().rposition(|m| {
        let r = m.bounds();
        contains(
            rect(
                r.left - 8,
                r.top - 8,
                r.right - r.left + 16,
                r.bottom - r.top + 16,
            ),
            x,
            y,
        )
    })
}
unsafe fn action(hwnd: HWND, button: i32) {
    if matches!(button, 0 | 2 | 6 | 7 | TEXT_TRANSLATION | scroll::START) {
        SNIP.with_borrow_mut(|s| {
            if let Some(s) = s {
                s.text_layer = None;
            }
        });
    }
    if button == 0 {
        SNIP.with_borrow_mut(|s| {
            if let Some(s) = s {
                if let Some(m) = s.marks.pop() {
                    m.invalidate_ocr();
                    s.redo.push(m);
                }
                s.selected = None;
            }
        });
        return;
    }
    if matches!(button, 6 | 7) {
        SNIP.with_borrow_mut(|s| {
            if let Some(s) = s {
                s.choose_region(button == 7);
            }
        });
        if GetCapture() == hwnd {
            ReleaseCapture();
        }
        crate::cancel_ocr();
        InvalidateRect(hwnd, null(), 0);
        if button == 7 {
            finish_auto_ocr();
        }
        return;
    }
    if button == 5 {
        DestroyWindow(hwnd);
        return;
    }
    if button == scroll::START {
        scroll::begin(hwnd);
        return;
    }
    if button == COPY_OCR {
        crate::request_ocr(crate::OcrDestination::Copy);
        return;
    }
    if button == TEXT_TRANSLATION {
        crate::request_ocr(crate::OcrDestination::Panel);
        return;
    }
    if button == 2 {
        if !remove_overlay() {
            crate::request_ocr(crate::OcrDestination::Overlay);
        }
        return;
    }
    let Some(image) = SNIP.with_borrow(|s| s.as_ref().and_then(|s| s.result(true))) else {
        return;
    };
    match button {
        1 => {
            pin(image);
            DestroyWindow(hwnd);
        }
        3 => {
            if let Some(path) = file_dialog(hwnd, true, true) {
                if let Err(e) = image.save(&path) {
                    crate::show_error(&e);
                } else {
                    DestroyWindow(hwnd);
                }
            }
        }
        4 => {
            if let Err(e) = image.copy(crate::host()) {
                crate::show_error(&e);
            } else {
                DestroyWindow(hwnd);
            }
        }
        _ => {}
    }
}
unsafe fn text_shortcut(hwnd: HWND, key: u16) -> bool {
    // Read Ctrl as it was when WM_KEYDOWN was queued, even on a fast key release.
    if !matches!(key, 65 | 67) || (GetKeyState(VK_CONTROL as i32) >= 0 && !key_down(VK_CONTROL)) {
        return false;
    }
    let mut value = None;
    let handled = SNIP.with_borrow_mut(|s| {
        let layer = s.as_mut()?.text_layer.as_mut()?;
        if key == 65 {
            layer.select_all();
        } else {
            value = Some(layer.copy_value().to_owned());
        }
        Some(())
    });
    if let Some(value) = value {
        crate::copy_ocr_text(&value);
    }
    if handled.is_some() {
        InvalidateRect(hwnd, null(), 0);
    }
    handled.is_some() || copying_ocr()
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_KEYDOWN && text_shortcut(hwnd, wp as u16) {
        return 0;
    }
    if msg != WM_DESTROY
        && SNIP.with(|s| {
            s.try_borrow()
                .ok()
                .is_some_and(|s| s.as_ref().is_some_and(|s| s.scroll.is_some()))
        })
    {
        return scroll::handle(hwnd, msg, wp, lp);
    }
    let (x, y) = point(lp);
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut dirty: RECT = zeroed();
            GetUpdateRect(hwnd, &mut dirty, 0);
            paint(hwnd, |dc, _| {
                let _clip = IntersectClipRect(dc, dirty.left, dirty.top, dirty.right, dirty.bottom);
                // paint() uses a memory DC. Limit the expensive dimming and
                // desktop blit to the cursor area on magnifier-only updates.
                SNIP.with_borrow(|s| {
                    if let Some(s) = s {
                        s.paint(dc)
                    }
                })
            });
            0
        }
        WM_LBUTTONDOWN => {
            let mut text_mark = None;
            SNIP.with_borrow_mut(|s| {
                let Some(s) = s.as_mut() else {
                    return;
                };
                s.show_hint = false;
                s.hover = None;
                KillTimer(hwnd, HINT_TIMER);
                if s.in_toolbar(x, y) {
                    match s.action_at(x, y) {
                        Some(Action::Tool(i)) => {
                            s.text_layer = None;
                            let tool = TOOLS[i].0;
                            s.styles_open = match tool {
                                Tool::Move | Tool::Mosaic => false,
                                _ => tool != s.tool || !s.styles_open,
                            };
                            s.tool = tool;
                            if s.tool != Tool::Move {
                                s.selected = None;
                            }
                        }
                        Some(Action::Style) => s.styles_open = !s.styles_open,
                        Some(Action::Color(i)) => {
                            s.color = i;
                            if let Some(mark) = s.selected.and_then(|i| s.marks.get_mut(i)) {
                                mark.invalidate_ocr();
                                mark.color = COLORS[i];
                            }
                        }
                        Some(Action::Weight(i)) => {
                            s.line_width = WIDTHS[i];
                            if let Some(mark) = s.selected.and_then(|i| s.marks.get_mut(i)) {
                                mark.invalidate_ocr();
                                mark.width = s.line_width;
                                if mark.tool == Tool::Text {
                                    mark.font_size = 12 + s.line_width * 3;
                                }
                            }
                        }
                        Some(Action::Run(id)) => s.drag = Drag::Command(id),
                        Some(Action::Grip) => {
                            let bar = s.toolbar();
                            s.drag = Drag::Toolbar(x - bar.left, y - bar.top);
                        }
                        None => {}
                    }
                    return;
                }
                if let Some(r) = s.area {
                    // Text close to the crop edge takes priority over resize handles.
                    if contains(r, x, y) && s.text_layer.as_mut().is_some_and(|layer| {
                        layer.start(x - r.left, y - r.top)
                    }) {
                        s.drag = Drag::SelectText;
                        return;
                    }
                    if let Some(side) = handle_at(r, x, y) {
                        crate::cancel_ocr();
                        s.layout = None;
                        s.text_layer = None;
                        s.drag = Drag::Resize { side, original: r };
                        return;
                    }
                }
                if s.area.is_none_or(|r| !contains(r, x, y)) {
                    crate::cancel_ocr();
                    s.choose_region(false);
                    s.area = Some(rect(x, y, 0, 0));
                    s.drag = Drag::Region((x, y));
                } else if s.text_layer.is_some() {
                    return;
                } else if s.tool == Tool::Move {
                    s.selected = selection(s, x, y);
                    if let Some(i) = s.selected {
                        s.marks[i].invalidate_ocr();
                        s.drag = Drag::Move(i, (x, y));
                    }
                } else if s.tool == Tool::Text {
                    text_mark = Some((x, y));
                } else {
                    s.selected = None;
                    crate::cancel_ocr();
                    s.redo.clear();
                    s.marks.push(Mark {
                        tool: s.tool,
                        points: vec![(x, y), (x, y)],
                        text: String::new(),
                        color: COLORS[s.color],
                        width: s.line_width,
                        font_size: 22,
                        cover: None,
                        overlay: false,
                    });
                    s.drag = Drag::Draw;
                }
            });
            if let Some(pos) = text_mark {
                let (color, size) = SNIP.with_borrow(|s| {
                    s.as_ref()
                        .map(|s| (s.color, (12 + s.line_width * 3).clamp(10, 96)))
                        .unwrap_or((0, 24))
                });
                if let Some((value, ink, size)) =
                    crate::surface::annotation(hwnd, "添加文字", "", color, size)
                {
                    SNIP.with_borrow_mut(|s| {
                        if let Some(s) = s {
                            crate::cancel_ocr();
                            s.marks.push(Mark {
                                tool: Tool::Text,
                                points: vec![pos],
                                text: value,
                                color: COLORS[ink],
                                width: s.line_width,
                                font_size: size,
                                cover: None,
                                overlay: false,
                            });
                            s.selected = Some(s.marks.len() - 1);
                        }
                    });
                }
            } else if SNIP
                .with_borrow(|s| s.as_ref().is_some_and(|s| !matches!(s.drag, Drag::None)))
            {
                SetCapture(hwnd);
            }
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_MOUSEMOVE => {
            SNIP.with_borrow_mut(|s| {
                let Some(s) = s.as_mut() else {
                    return;
                };
                let previous = s.cursor.replace((x, y));
                if s.area.is_none() && matches!(s.drag, Drag::None) {
                    for (px, py) in previous.into_iter().chain([(x, y)]) {
                        InvalidateRect(hwnd, &rect(px - 151, py - 181, 302, 362), 0);
                    }
                    SetCursor(LoadCursorW(null_mut(), IDC_CROSS));
                    return;
                }
                let (x, y) = (x.clamp(0, s.image.w), y.clamp(0, s.image.h));
                match s.drag {
                    Drag::SelectText => {
                        SetCursor(LoadCursorW(null_mut(), IDC_IBEAM));
                        if let (Some(layer), Some(r)) = (&mut s.text_layer, s.area) {
                            layer.extend(x - r.left, y - r.top);
                        }
                    }
                    Drag::Region(start) => s.area = Some(box_between(start, (x, y))),
                    Drag::Move(i, old) => {
                        if let Some(m) = s.marks.get_mut(i) {
                            for p in &mut m.points {
                                p.0 += x - old.0;
                                p.1 += y - old.1;
                            }
                            s.drag = Drag::Move(i, (x, y));
                        }
                    }
                    Drag::Draw => {
                        if let Some(m) = s.marks.last_mut() {
                            if m.tool == Tool::Pen {
                                if m.points.len() < 10000 {
                                    m.points.push((x, y));
                                }
                            } else {
                                m.points[1] = (x, y);
                            }
                        }
                    }
                    Drag::Toolbar(dx, dy) => s.toolbar_at = Some((x - dx, y - dy)),
                    Drag::Resize { side, original } => {
                        s.area = Some(resized(original, side, (x, y)));
                    }
                    Drag::None | Drag::Command(_) => {
                        let action = s.action_at(x, y);
                        let cursor = if action == Some(Action::Grip) {
                            IDC_SIZEALL
                        } else if action.is_some() {
                            IDC_HAND
                        } else if s.area.is_some_and(|r| contains(r, x, y)
                            && s.text_layer.as_ref().is_some_and(|l| l.hit(x - r.left, y - r.top))) {
                            IDC_IBEAM
                        } else {
                            match s.area.and_then(|r| handle_at(r, x, y)) {
                                Some((0, _)) => IDC_SIZENS,
                                Some((_, 0)) => IDC_SIZEWE,
                                Some((i, j)) if i == j => IDC_SIZENWSE,
                                Some(_) => IDC_SIZENESW,
                                None => IDC_CROSS,
                            }
                        };
                        SetCursor(LoadCursorW(null_mut(), cursor));
                        if action == s.hover {
                            return;
                        }
                        s.hover = action;
                        s.show_hint = false;
                        KillTimer(hwnd, HINT_TIMER);
                        if action.is_some() {
                            SetTimer(hwnd, HINT_TIMER, 500, None);
                            let mut track = TRACKMOUSEEVENT {
                                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                                dwFlags: TME_LEAVE,
                                hwndTrack: hwnd,
                                dwHoverTime: 0,
                            };
                            TrackMouseEvent(&mut track);
                        }
                    }
                }
                InvalidateRect(hwnd, null(), 0);
            });
            0
        }
        WM_TIMER if wp == HINT_TIMER => {
            KillTimer(hwnd, HINT_TIMER);
            SNIP.with_borrow_mut(|scene| {
                if let Some(s) = scene {
                    s.show_hint = s.hover.is_some() && matches!(s.drag, Drag::None);
                }
            });
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_MOUSELEAVE => {
            KillTimer(hwnd, HINT_TIMER);
            SNIP.with_borrow_mut(|scene| {
                if let Some(s) = scene {
                    s.hover = None;
                    s.show_hint = false;
                }
            });
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_MBUTTONUP => {
            action(hwnd, 1);
            0
        }
        WM_LBUTTONUP | WM_CAPTURECHANGED | WM_CANCELMODE => {
            let mut selected_text = None;
            let completed = SNIP.with_borrow_mut(|s| {
                let scene = s.as_mut()?;
                if matches!(scene.drag, Drag::SelectText) {
                    if let (Some(layer), Some(r)) = (&mut scene.text_layer, scene.area) {
                        selected_text = layer.finish(x - r.left, y - r.top, msg != WM_LBUTTONUP);
                    }
                }
                scene.finish_drag((x, y), msg != WM_LBUTTONUP)
            });
            if msg != WM_CAPTURECHANGED && GetCapture() == hwnd {
                ReleaseCapture();
            }
            if let Some(value) = selected_text {
                crate::copy_ocr_text(&value);
            } else if let Some(id) = completed {
                action(hwnd, id);
            } else if msg == WM_LBUTTONUP {
                finish_auto_ocr();
            }
            if IsWindow(hwnd) != 0 {
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_LBUTTONDBLCLK => {
            // A quick click following "重选" can still be delivered as a
            // double-click by Win32. Start the newly intended drag.
            if SNIP.with_borrow(|s| s.as_ref().is_some_and(|s| s.area.is_none())) {
                return proc(hwnd, WM_LBUTTONDOWN, wp, lp);
            }
            if GetCapture() == hwnd {
                ReleaseCapture();
            }
            if let Some(value) = SNIP.with_borrow_mut(|s| {
                let s = s.as_mut()?;
                let r = s.area?;
                if !contains(r, x, y) || s.in_toolbar(x, y) {
                    return None;
                }
                Some(s.text_layer.as_mut()?.select_line(x - r.left, y - r.top))
            }) {
                if let Some(value) = value {
                    crate::copy_ocr_text(&value);
                }
                InvalidateRect(hwnd, null(), 0);
                return 0;
            }
            let existing = SNIP.with_borrow(|s| {
                let s = s.as_ref()?;
                if !s.area.is_some_and(|r| contains(r, x, y)) || s.in_toolbar(x, y) {
                    return None;
                }
                let i = selection(s, x, y)?;
                let m = &s.marks[i];
                let ink = COLORS.iter().position(|&c| c == m.color).unwrap_or(0);
                (m.tool == Tool::Text).then(|| (i, m.text.clone(), ink, m.font_size))
            });
            if let Some((i, value, ink, size)) = existing {
                if let Some((value, ink, size)) =
                    crate::surface::annotation(hwnd, "编辑文字", &value, ink, size)
                {
                    SNIP.with_borrow_mut(|s| {
                        if let Some(m) = s.as_mut().and_then(|s| s.marks.get_mut(i)) {
                            m.invalidate_ocr();
                            m.text = value;
                            m.color = COLORS[ink];
                            m.font_size = size;
                        }
                    });
                }
            }
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_KEYDOWN => {
            match wp as u16 {
                VK_ESCAPE => {
                    if SNIP.with_borrow_mut(|s| s.as_mut().and_then(|s| s.text_layer.take()).is_some()) {
                        if GetCapture() == hwnd {
                            ReleaseCapture();
                        }
                    } else {
                        DestroyWindow(hwnd);
                        return 0;
                    }
                }
                VK_RETURN => {
                    action(hwnd, 4);
                }
                VK_DELETE => {
                    SNIP.with_borrow_mut(|s| {
                        if let Some(s) = s {
                            if let Some(i) = s.selected.take() {
                                s.marks[i].invalidate_ocr();
                                s.redo.push(s.marks.remove(i));
                            }
                        }
                    });
                }
                82 if !key_down(VK_CONTROL) => {
                    SNIP.with_borrow_mut(|s| {
                        if let Some(s) = s {
                            if s.area.is_none() && matches!(s.drag, Drag::None) {
                                s.area = LAST_REGION
                                    .get()
                                    .filter(|r| r.right <= s.image.w && r.bottom <= s.image.h);
                            }
                        }
                    });
                    finish_auto_ocr();
                }
                90 if key_down(VK_CONTROL) => action(hwnd, 0),
                89 if key_down(VK_CONTROL) => SNIP.with_borrow_mut(|s| {
                    if let Some(s) = s {
                        if let Some(m) = s.redo.pop() {
                            s.text_layer = None;
                            m.invalidate_ocr();
                            s.marks.push(m);
                        }
                    }
                }),
                67 if key_down(VK_CONTROL) => action(hwnd, 4),
                67 => {
                    let hex = SNIP.with_borrow(|s| s.as_ref().and_then(Snip::color_at_cursor));
                    if let Some(hex) = hex {
                        if clipboard::put(crate::host(), &[Entry::text(&hex)], None) {
                            DestroyWindow(hwnd);
                        } else {
                            crate::notify("剪贴板正忙，请重试。");
                        }
                    }
                    return 0;
                }
                65 if key_down(VK_CONTROL) => action(hwnd, 7),
                76 if key_down(VK_CONTROL) && lp & (1 << 30) == 0 => action(hwnd, scroll::START),
                79 if key_down(VK_CONTROL) && lp & (1 << 30) == 0 => action(hwnd, COPY_OCR),
                80 if key_down(VK_CONTROL) => action(hwnd, 1),
                83 if key_down(VK_CONTROL) => action(hwnd, 3),
                84 if key_down(VK_CONTROL) && lp & (1 << 30) == 0 => action(hwnd, TEXT_TRANSLATION),
                _ => {}
            }
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_RBUTTONUP | WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            UnregisterHotKey(hwnd, 23);
            KillTimer(hwnd, 23);
            SNIP.replace(None);
            crate::cancel_ocr();
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
pub unsafe fn toggle_pins() {
    let handles = PINS.with_borrow(|p| p.iter().map(|p| p.0).collect::<Vec<_>>());
    let visible = handles.iter().any(|&h| IsWindowVisible(h) != 0);
    for hwnd in handles {
        ShowWindow(hwnd, if visible { SW_HIDE } else { SW_SHOWNOACTIVATE });
    }
}

pub unsafe fn pin_clipboard() {
    let Some(entry) = clipboard::capture(crate::host()) else {
        crate::notify("剪贴板中没有可用的图片或文字。");
        return;
    };
    if let Some(text) = entry.as_text() {
        let content = wide(text.trim());
        if content.len() > 12000 {
            crate::notify("文字太长，请分段钉图。");
            return;
        }
        let dc = GetDC(null_mut());
        if dc.is_null() {
            return;
        }
        let face = font(18, 400, w!("Microsoft YaHei UI"), 96);
        let old = SelectObject(dc, face);
        let flags = DT_WORDBREAK | DT_NOPREFIX | DT_EDITCONTROL;
        let mut bounds = rect(0, 0, 540, 0);
        DrawTextW(dc, content.as_ptr(), -1, &mut bounds, flags | DT_CALCRECT);
        SelectObject(dc, old);
        ReleaseDC(null_mut(), dc);
        let (w, h) = (bounds.right.max(60) + 32, bounds.bottom + 32);
        let result = if w > 4096 || h > 8192 {
            None
        } else {
            render(w, h, |dc| {
                fill(dc, rect(0, 0, w, h), WHITE);
                label(
                    dc,
                    rect(16, 16, w - 32, h - 32),
                    text.trim(),
                    face,
                    INK,
                    flags,
                );
            })
        };
        DeleteObject(face);
        if let Some(image) = result {
            pin(image);
        } else {
            crate::notify("文字过长或无法生成贴图，请分段钉图。");
        }
    } else if let Some(image) = Picture::from_entry(&entry) {
        pin(image);
    } else {
        crate::notify("请复制图片或文字后再钉图。");
    }
}

unsafe fn pin(picture: Picture) {
    let area = work_area();
    let scale = (580.0 / picture.w as f64)
        .min((area.bottom - area.top - 64) as f64 / picture.h as f64)
        .min(1.0)
        .max(0.05);
    let x = area.left + 40 + PINS.with_borrow(|p| p.len() as i32 % 10) * 26;
    let hwnd = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
        w!("CodePointRustPin"),
        w!("钉图"),
        WS_POPUP | WS_THICKFRAME,
        x,
        area.top + 68,
        (picture.w as f64 * scale) as i32 + 8,
        (picture.h as f64 * scale) as i32 + 33,
        null_mut(),
        null_mut(),
        instance(),
        null(),
    );
    if hwnd.is_null() {
        return;
    }
    PINS.with_borrow_mut(|p| p.push((hwnd, picture)));
    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
}
unsafe fn pin_export(hwnd: HWND, save: bool) {
    let source = PINS.with_borrow(|p| {
        p.iter()
            .find(|(window, _)| *window == hwnd)
            .map(|(_, p)| p.clone())
    });
    if let Some(image) = source {
        let result = if save {
            let Some(path) = file_dialog(hwnd, true, true) else {
                return;
            };
            image.save(&path)
        } else {
            image.copy(crate::host())
        };
        if let Err(error) = result {
            crate::show_error(&error);
        }
    }
}
unsafe fn pin_size(hwnd: HWND, wheel: Option<i16>) {
    let Some((w, h)) = PINS.with_borrow(|p| {
        p.iter()
            .find(|(window, _)| *window == hwnd)
            .map(|(_, p)| (p.w, p.h))
    }) else {
        return;
    };
    let mut client: RECT = zeroed();
    GetClientRect(hwnd, &mut client);
    let scale = wheel.map_or(1., |delta| {
        (client.right as f64 / w as f64) * 1.12f64.powf(f64::from(delta) / 120.)
    });
    let scale = scale.clamp(0.12, 5.0);
    let w = (f64::from(w) * scale).round() as i32;
    let h = (f64::from(h) * scale).round() as i32;
    SetWindowPos(
        hwnd,
        null_mut(),
        0,
        0,
        w.max(82) + 8,
        h.max(20) + 33,
        SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER,
    );
    InvalidateRect(hwnd, null(), 0);
}
unsafe fn pin_menu(hwnd: HWND) {
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }
    for (id, title) in [
        (1, "复制图像"),
        (2, "保存 PNG…"),
        (3, "原始大小"),
        (4, "关闭钉图"),
    ] {
        AppendMenuW(menu, MF_STRING, id, wide(title).as_ptr());
    }
    let mut p: POINT = zeroed();
    GetCursorPos(&mut p);
    let selected = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_NONOTIFY,
        p.x,
        p.y,
        0,
        hwnd,
        null(),
    );
    DestroyMenu(menu);
    match selected {
        1 => pin_export(hwnd, false),
        2 => pin_export(hwnd, true),
        3 => pin_size(hwnd, None),
        4 => {
            DestroyWindow(hwnd);
        }
        _ => {}
    }
}
unsafe extern "system" fn pin_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint(hwnd, |dc, r| {
                PINS.with_borrow(|p| {
                    if let Some((_, image)) = p.iter().find(|(window, _)| *window == hwnd) {
                        fill(dc, r, NAVY);
                        let font = font(13, 500, w!("Microsoft YaHei UI"), 96);
                        label(
                            dc,
                            rect(10, 0, 60, 25),
                            "钉图",
                            font,
                            WHITE,
                            DT_VCENTER | DT_SINGLELINE,
                        );
                        label(
                            dc,
                            rect(r.right - 29, 0, 28, 25),
                            "×",
                            font,
                            WHITE,
                            DT_VCENTER | DT_SINGLELINE | DT_CENTER,
                        );
                        DeleteObject(font);
                        image.draw(dc, rect(0, 25, r.right, r.bottom - 25), image.area());
                    }
                })
            });
            0
        }
        WM_NCHITTEST => {
            let edge = DefWindowProcW(hwnd, msg, wp, lp);
            if edge != HTCLIENT as isize {
                return edge;
            }
            let (x, y) = point(lp);
            let mut p = POINT { x, y };
            ScreenToClient(hwnd, &mut p);
            let mut r = rect(0, 0, 0, 0);
            GetClientRect(hwnd, &mut r);
            (if p.y < 25 && p.x > r.right - 32 {
                HTCLIENT
            } else {
                HTCAPTION
            }) as isize
        }
        WM_LBUTTONUP => {
            DestroyWindow(hwnd);
            0
        }
        WM_RBUTTONUP | WM_NCRBUTTONUP => {
            pin_menu(hwnd);
            0
        }
        WM_NCLBUTTONDBLCLK | WM_LBUTTONDBLCLK => {
            pin_size(hwnd, None);
            0
        }
        WM_MOUSEWHEEL => {
            pin_size(hwnd, Some((wp >> 16) as i16));
            0
        }
        WM_KEYDOWN if wp == 67 && key_down(VK_CONTROL) => {
            pin_export(hwnd, false);
            0
        }
        WM_KEYDOWN if wp == 83 && key_down(VK_CONTROL) => {
            pin_export(hwnd, true);
            0
        }
        WM_KEYDOWN if wp == VK_ESCAPE as usize => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            PINS.with_borrow_mut(|p| p.retain(|(h, _)| *h != hwnd));
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crops_correct_scanlines_and_encodes_png() {
        let sample = Picture {
            w: 2,
            h: 4,
            pixels: vec![
                1, 2, 3, 255, 1, 2, 3, 255, 20, 30, 40, 255, 20, 30, 40, 255, 60, 70, 80, 255, 60,
                70, 80, 255, 100, 110, 120, 255, 100, 110, 120, 255,
            ]
            .into(),
        };
        let crop = unsafe {
            render(1, 1, |dc| {
                sample.draw(dc, rect(0, 0, 1, 1), rect(1, 1, 1, 1))
            })
        }
        .unwrap();
        assert_eq!(&crop.pixels[..3], &[20, 30, 40]);
        let data = crop.png().unwrap();
        let decoded = Picture::from_entry(&Entry {
            format: 45678,
            data: data.into(),
        })
        .unwrap();
        assert_eq!(&decoded.pixels[..3], &[20, 30, 40]);
    }

    #[test]
    fn ocr_reports_layout_for_overlay_placement() {
        let image = unsafe {
            render(700, 80, |dc| {
                fill(dc, rect(0, 0, 700, 80), WHITE);
                let f = font(14, 500, w!("Microsoft YaHei UI"), 96);
                label(
                    dc,
                    rect(10, 8, 680, 60),
                    "记事本 C:/Windows/System32/notepad.exe",
                    f,
                    INK,
                    DT_LEFT | DT_TOP | DT_SINGLELINE,
                );
                DeleteObject(f);
            })
        }
        .unwrap();
        let ocr = recognize(image).unwrap();
        let layout = ocr.layout.expect("ocr layout");
        assert!((layout.left - 10).abs() <= 4, "left {}", layout.left);
        assert!((layout.top - 8).abs() <= 6, "top {}", layout.top);
        assert!(
            (11..=20).contains(&layout.line_height),
            "line_height {}",
            layout.line_height
        );
        assert!(layout.right > 200 && layout.bottom > layout.top);
        assert_eq!(ocr.lines.len(), 1, "one recognized line");
        assert!((ocr.lines[0].left - 10).abs() <= 4, "line left {}", ocr.lines[0].left);
        assert!(ocr.lines[0].right > 200);
    }

    #[test]
    fn overlay_places_translation_line_by_line_with_background_cover() {
        let mut pixels = vec![255u8; 300 * 100 * 4];
        // 每个识别行里留一小块深色模拟原有文字
        for y in 12..16 {
            for x in 24..34 {
                let i = (y * 300 + x) * 4;
                pixels[i..i + 3].copy_from_slice(&[20, 20, 20]);
            }
        }
        let image = Picture {
            w: 300,
            h: 100,
            pixels: pixels.into(),
        };
        let area = rect(0, 0, 300, 100);
        let lines = [
            LineBox { left: 20, top: 10, right: 120, bottom: 22 },
            LineBox { left: 20, top: 40, right: 180, bottom: 54 },
        ];
        let layout = Layout { left: 20, top: 10, right: 180, bottom: 54, line_height: 13 };
        let marks = overlay_marks("你好\n世界", area, layout, &lines, &image, WHITE, 4);
        assert_eq!(marks.len(), 2);
        assert_eq!(marks[0].points[0], (20, 10));
        assert_eq!(marks[0].text, "你好");
        assert_eq!(marks[0].font_size, 11);
        let cover = marks[0].cover.expect("cover");
        assert_eq!(cover.bg, rgb(255, 255, 255));
        assert_eq!((cover.dx, cover.dy, cover.w, cover.h), (-2, -2, 104, 16));
        assert_eq!(marks[0].color, rgb(24, 28, 36));
        assert_eq!(marks[1].points[0], (20, 40));
        assert_eq!(marks[1].text, "世界");
        assert_eq!(marks[1].font_size, 13);
        // 译文行数与识别行数不一致时退回整块文字
        let single = overlay_marks("只有一行", area, layout, &lines, &image, WHITE, 4);
        assert_eq!(single.len(), 1);
        assert_eq!(single[0].points[0], (20, 10));
        assert_eq!(single[0].font_size, 12);
        assert!(single[0].cover.is_none());
    }

    #[test]
    fn recognizes_local_test_image() {
        let image = unsafe {
            render(440, 100, |dc| {
                fill(dc, rect(0, 0, 440, 100), WHITE);
                let font = font(32, 600, w!("Segoe UI"), 96);
                label(
                    dc,
                    rect(14, 8, 410, 76),
                    "CodePoint 123",
                    font,
                    INK,
                    DT_SINGLELINE | DT_VCENTER,
                );
                DeleteObject(font);
            })
        }
        .unwrap();
        let result = recognize(image).unwrap();
        assert!(result.text.to_lowercase().contains("codepoint"), "{}", result.text);
    }
}
