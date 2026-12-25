use crate::win::{ctrl_key, wide};
use std::{
    mem::{size_of, zeroed},
    ptr::{copy_nonoverlapping, null, null_mut},
    sync::atomic::{AtomicBool, AtomicU32, Ordering},
    time::{Duration, Instant},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{DataExchange::*, Memory::*, Ole::*},
        UI::WindowsAndMessaging::*,
    },
};
const MAX_BYTES: usize = 40 * 1024 * 1024;
const MAX_PASTE_BACKUP: usize = 128 * 1024 * 1024;

#[derive(Clone, PartialEq, Eq)]
pub struct Entry {
    pub format: u32,
    pub data: std::sync::Arc<[u8]>,
}
impl Entry {
    pub fn text(text: &str) -> Self {
        let bytes = wide(text)
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        Self {
            format: CF_UNICODETEXT as u32,
            data: bytes.into(),
        }
    }
    pub fn as_text(&self) -> Option<String> {
        (self.format == CF_UNICODETEXT as u32).then(|| decode(&self.data))
    }
    pub fn label(&self) -> String {
        match self.format {
            f if f == CF_UNICODETEXT as u32 => "文本".into(),
            f if f == CF_HDROP as u32 => "文件".into(),
            _ => "图片".into(),
        }
    }
    pub fn preview(&self) -> String {
        if let Some(text) = self.as_text() {
            return text;
        }
        if self.format == CF_HDROP as u32 && self.data.len() >= 20 {
            let offset = u32::from_le_bytes(self.data[..4].try_into().unwrap()) as usize;
            if let Some(bytes) = self.data.get(offset..) {
                let unicode = self.data[16..20] != [0, 0, 0, 0];
                return if unicode {
                    let units: Vec<u16> = bytes
                        .chunks_exact(2)
                        .map(|p| u16::from_le_bytes([p[0], p[1]]))
                        .collect();
                    String::from_utf16_lossy(&units)
                } else {
                    String::from_utf8_lossy(bytes).into_owned()
                }
                .trim_end_matches('\0')
                .replace('\0', "\r\n");
            }
        }
        format!("{} KB · 图片", self.data.len() / 1024)
    }
}
fn decode(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|n| *n != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

struct Open;
impl Open {
    unsafe fn acquire(owner: HWND) -> Option<Self> {
        (OpenClipboard(owner) != 0).then_some(Self)
    }
}
impl Drop for Open {
    fn drop(&mut self) {
        unsafe {
            CloseClipboard();
        }
    }
}

unsafe fn read(format: u32) -> Option<Entry> {
    let handle = GetClipboardData(format);
    if handle.is_null() {
        return None;
    }
    let size = GlobalSize(handle);
    if size == 0 || size > MAX_BYTES {
        return None;
    }
    let ptr = GlobalLock(handle);
    if ptr.is_null() {
        return None;
    }
    let data = std::slice::from_raw_parts(ptr.cast::<u8>(), size).into();
    GlobalUnlock(handle);
    Some(Entry { format, data })
}
pub unsafe fn capture(owner: HWND) -> Option<Entry> {
    let _open = Open::acquire(owner)?;
    [
        CF_HDROP as u32,
        RegisterClipboardFormatW(wide("PNG").as_ptr()),
        CF_DIBV5 as u32,
        CF_DIB as u32,
        CF_UNICODETEXT as u32,
    ]
    .into_iter()
    .filter(|f| *f != 0)
    .find_map(|f| read(f))
}
unsafe fn backup() -> Option<Vec<Entry>> {
    let _open = Open::acquire(null_mut())?;
    let mut result = Vec::new();
    let mut size = 0;
    let mut format = EnumClipboardFormats(0);
    while format != 0 {
        // Windows can recreate the device bitmap from an equivalent DIB.
        if format == CF_BITMAP as u32
            && (read(CF_DIB as u32).is_some() || read(CF_DIBV5 as u32).is_some())
        {
            format = EnumClipboardFormats(format);
            continue;
        }
        // Device contexts, palettes and owner-rendered formats cannot be copied as HGLOBAL.
        if [
            CF_BITMAP as u32,
            CF_PALETTE as u32,
            CF_METAFILEPICT as u32,
            CF_ENHMETAFILE as u32,
            CF_OWNERDISPLAY as u32,
        ]
        .contains(&format)
        {
            return None;
        }
        let entry = match read(format) {
            Some(entry) => entry,
            // Windows synthesizes matching legacy text formats from Unicode.
            // A delayed or unavailable synthetic alias does not block backup
            // when its lossless source can be preserved.
            None if [CF_TEXT as u32, CF_OEMTEXT as u32].contains(&format)
                && read(CF_UNICODETEXT as u32).is_some() =>
            {
                format = EnumClipboardFormats(format);
                continue;
            }
            None if [CF_DIB as u32, CF_DIBV5 as u32].contains(&format)
                && read(if format == CF_DIB as u32 {
                    CF_DIBV5 as u32
                } else {
                    CF_DIB as u32
                })
                .is_some() =>
            {
                format = EnumClipboardFormats(format);
                continue;
            }
            None => return None,
        };
        size += entry.data.len();
        if size > MAX_BYTES {
            return None;
        }
        result.push(entry);
        format = EnumClipboardFormats(format);
    }
    Some(result)
}
struct Payload {
    format: u32,
    handle: HANDLE,
}

impl Payload {
    unsafe fn from_entry(entry: &Entry) -> Option<Self> {
        let handle = GlobalAlloc(GMEM_MOVEABLE, entry.data.len());
        if handle.is_null() {
            return None;
        }
        let contents = GlobalLock(handle);
        if contents.is_null() {
            GlobalFree(handle);
            return None;
        }
        copy_nonoverlapping(entry.data.as_ptr(), contents.cast(), entry.data.len());
        GlobalUnlock(handle);
        Some(Self {
            format: entry.format,
            handle,
        })
    }

    unsafe fn transfer(&mut self) -> bool {
        if SetClipboardData(self.format, self.handle).is_null() {
            return false;
        }
        self.handle = null_mut();
        true
    }
}

impl Drop for Payload {
    fn drop(&mut self) {
        if self.handle.is_null() {
            return;
        }
        unsafe {
            match self.format as u16 {
                CF_BITMAP | CF_PALETTE | CF_DSPBITMAP => {
                    DeleteObject(self.handle);
                }
                CF_ENHMETAFILE | CF_DSPENHMETAFILE => {
                    DeleteEnhMetaFile(self.handle);
                }
                CF_METAFILEPICT | CF_DSPMETAFILEPICT => {
                    let picture: *mut METAFILEPICT = GlobalLock(self.handle).cast();
                    if !picture.is_null() {
                        DeleteMetaFile((*picture).hMF);
                        GlobalUnlock(self.handle);
                    }
                    GlobalFree(self.handle);
                }
                _ => {
                    GlobalFree(self.handle);
                }
            }
        }
    }
}

impl Open {
    unsafe fn replace(&self, payloads: &mut [Payload]) -> Option<bool> {
        if EmptyClipboard() == 0 {
            return None;
        }
        let mut ok = true;
        for payload in payloads {
            ok &= payload.transfer();
        }
        Some(ok)
    }

    unsafe fn snapshot_for_paste(&self) -> Option<Vec<Payload>> {
        let mut saved = Vec::new();
        let mut total = 0;
        let mut format = 0;
        let has_dib = IsClipboardFormatAvailable(CF_DIB as u32) != 0
            || IsClipboardFormatAvailable(CF_DIBV5 as u32) != 0;
        loop {
            SetLastError(0);
            format = EnumClipboardFormats(format);
            if format == 0 {
                return (GetLastError() == 0).then_some(saved);
            }
            let kind = format as u16;
            if kind == CF_OWNERDISPLAY || (CF_PRIVATEFIRST..=CF_PRIVATELAST).contains(&kind) {
                return None;
            }
            // Windows lists a synthesized CF_BITMAP next to the DIB. Asking for
            // it can fail even though the DIB is intact; the DIB is what gets
            // saved and restores the bitmap, so skip the device bitmap.
            if has_dib && matches!(kind, CF_BITMAP | CF_DSPBITMAP) {
                format = EnumClipboardFormats(format);
                continue;
            }
            let handle = GetClipboardData(format);
            if handle.is_null() {
                format = EnumClipboardFormats(format);
                continue;
            }
            let size = match kind {
                CF_BITMAP | CF_DSPBITMAP => {
                    let mut bitmap: BITMAP = zeroed();
                    if GetObjectW(
                        handle,
                        size_of::<BITMAP>() as i32,
                        (&mut bitmap as *mut BITMAP).cast(),
                    ) == 0
                    {
                        return None;
                    }
                    (bitmap.bmWidthBytes.unsigned_abs() as usize)
                        .checked_mul(bitmap.bmHeight.unsigned_abs() as usize)?
                        .checked_mul(bitmap.bmPlanes as usize)?
                }
                CF_PALETTE => {
                    GetPaletteEntries(handle, 0, 0, null_mut()) as usize * size_of::<PALETTEENTRY>()
                }
                CF_ENHMETAFILE | CF_DSPENHMETAFILE => {
                    GetEnhMetaFileBits(handle, 0, null_mut()) as usize
                }
                CF_METAFILEPICT | CF_DSPMETAFILEPICT => {
                    let picture: *const METAFILEPICT = GlobalLock(handle).cast();
                    if picture.is_null() {
                        return None;
                    }
                    let size = GetMetaFileBitsEx((*picture).hMF, 0, null_mut()) as usize;
                    GlobalUnlock(handle);
                    size
                }
                _ => GlobalSize(handle),
            };
            if size == 0 || size > MAX_PASTE_BACKUP - total {
                return None;
            }
            total += size;
            let copied = match kind {
                CF_ENHMETAFILE | CF_DSPENHMETAFILE => CopyEnhMetaFileW(handle, null()),
                _ => {
                    let storage_kind = match kind {
                        CF_DSPBITMAP => CF_BITMAP,
                        CF_DSPMETAFILEPICT => CF_METAFILEPICT,
                        _ => kind,
                    };
                    OleDuplicateData(handle, storage_kind, GMEM_MOVEABLE)
                }
            };
            if copied.is_null() {
                return None;
            }
            saved.push(Payload {
                format,
                handle: copied,
            });
        }
    }
}

unsafe fn png_format() -> u32 {
    RegisterClipboardFormatW(wide("PNG").as_ptr())
}
// History stores a single clipboard format per entry. When an image entry is
// put back, publish both PNG and CF_DIB so editors that only accept a DIB
// (or only a PNG) receive the same picture from history.
unsafe fn expand_entries(entries: &[Entry]) -> Vec<Entry> {
    let png = png_format();
    let is_image =
        |format: u32| format == png || format == CF_DIB as u32 || format == CF_DIBV5 as u32;
    let Some(source) = entries.iter().find(|entry| is_image(entry.format)) else {
        return entries.to_vec();
    };
    let has_png = entries.iter().any(|entry| entry.format == png);
    let has_dib = entries.iter().any(|entry| entry.format == CF_DIB as u32);
    if has_png && has_dib {
        return entries.to_vec();
    }
    let Some(picture) = crate::screenshot::Picture::from_entry(source) else {
        return entries.to_vec();
    };
    let mut result = entries.to_vec();
    if !has_png {
        if let Ok(data) = picture.png() {
            result.push(Entry {
                format: png,
                data: data.into(),
            });
        }
    }
    if !has_dib {
        result.push(Entry {
            format: CF_DIB as u32,
            data: picture.dib().into(),
        });
    }
    result
}
pub unsafe fn put(owner: HWND, entries: &[Entry], expected: Option<u32>) -> bool {
    let entries = expand_entries(entries);
    let Some(mut payloads) = entries
        .iter()
        .map(|entry| Payload::from_entry(entry))
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    let Some(open) = Open::acquire(owner) else {
        return false;
    };
    if expected.is_some_and(|sequence| GetClipboardSequenceNumber() != sequence) {
        return false;
    }
    open.replace(&mut payloads) == Some(true)
}
#[derive(Debug, Clone, Copy)]
pub enum CopyError {
    FocusChanged,
    ClipboardUnavailable,
    Denied,
    NoText,
    OtherWriter,
}
pub unsafe fn copy_selection(
    owner: HWND,
    origin: crate::input::Focus,
) -> Result<String, CopyError> {
    if crate::input::focus() != origin {
        return Err(CopyError::FocusChanged);
    }
    let before = Instant::now();
    while [0x10, 0x11, 0x12, 0x5b, 0x5c]
        .into_iter()
        .any(|k| crate::win::key_down(k))
    {
        if crate::input::focus() != origin {
            return Err(CopyError::FocusChanged);
        }
        if before.elapsed() > Duration::from_millis(900) {
            return Err(CopyError::Denied);
        }
        std::thread::sleep(Duration::from_millis(8));
    }
    let _temporary = Temporary::claim(origin).map_err(|_| {
        if crate::input::focus() == origin {
            CopyError::ClipboardUnavailable
        } else {
            CopyError::FocusChanged
        }
    })?;
    let prior = GetClipboardSequenceNumber();
    let mut entries = backup();
    for _ in 0..3 {
        if entries.is_some() || GetClipboardSequenceNumber() != prior {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
        entries = backup();
    }
    let entries = entries.ok_or(CopyError::ClipboardUnavailable)?;
    if crate::input::focus() != origin {
        return Err(CopyError::FocusChanged);
    }
    if GetClipboardSequenceNumber() != prior {
        return Err(CopyError::OtherWriter);
    }
    if !ctrl_key(b'C' as u16) {
        return Err(CopyError::Denied);
    }
    let target = crate::win::hwnd(origin.window);
    let deadline = Instant::now() + Duration::from_millis(650);
    while Instant::now() < deadline {
        if GetForegroundWindow() != target {
            return Err(CopyError::FocusChanged);
        }
        let sequence = GetClipboardSequenceNumber();
        if sequence != prior {
            let mut writer = 0;
            GetWindowThreadProcessId(GetClipboardOwner(), &mut writer);
            if origin.pid != writer {
                if writer == 0 {
                    std::thread::sleep(Duration::from_millis(8));
                    continue;
                }
                return Err(CopyError::OtherWriter);
            }
            let (text, after_read) = if let Some(_opened) = Open::acquire(owner) {
                let text = read(CF_UNICODETEXT as u32).and_then(|e| e.as_text());
                (text, GetClipboardSequenceNumber())
            } else {
                std::thread::sleep(Duration::from_millis(8));
                continue;
            };
            // Delayed rendering may update the sequence while we read the target's data.
            // Use the latest sequence only if the writer is still the original process.
            let mut current_writer = 0;
            GetWindowThreadProcessId(GetClipboardOwner(), &mut current_writer);
            if current_writer == origin.pid {
                for _ in 0..4 {
                    if GetClipboardSequenceNumber() != after_read
                        || put(owner, &entries, Some(after_read))
                    {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(8));
                }
            }
            return text
                .filter(|s| !s.trim().is_empty())
                .ok_or(CopyError::NoText);
        }
        std::thread::sleep(Duration::from_millis(8));
    }
    Err(CopyError::NoText)
}

pub fn push(history: &mut Vec<Entry>, entry: Entry) {
    history.retain(|other| other != &entry);
    history.insert(0, entry);
    let mut size = 0;
    let keep = history
        .iter()
        .take(100)
        .take_while(|item| {
            size += item.data.len();
            size <= 60 * 1024 * 1024
        })
        .count();
    history.truncate(keep);
}

static TEMPORARY: AtomicBool = AtomicBool::new(false);

pub fn temporary() -> bool {
    TEMPORARY.load(Ordering::Acquire)
}

struct Temporary;
impl Temporary {
    unsafe fn claim(origin: crate::input::Focus) -> Result<Self, PasteError> {
        let deadline = Instant::now() + Duration::from_millis(650);
        while crate::input::focus() == origin {
            if TEMPORARY
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                return Ok(Self);
            }
            if Instant::now() >= deadline {
                return Err(PasteError::Busy);
            }
            std::thread::sleep(Duration::from_millis(8));
        }
        Err(PasteError::FocusChanged)
    }
}
impl Drop for Temporary {
    fn drop(&mut self) {
        TEMPORARY.store(false, Ordering::Release);
    }
}

#[derive(Clone, Copy, Debug)]
pub enum PasteError {
    FocusChanged,
    Busy,
    CannotBackup,
    SendFailed,
    RestoreFailed,
}

impl PasteError {
    pub fn message(self) -> Option<&'static str> {
        match self {
            Self::FocusChanged => None,
            Self::Busy => Some("剪贴板正在使用，请稍后重试粘贴。"),
            Self::CannotBackup => Some("当前剪贴板内容无法安全备份，补全未插入。"),
            Self::SendFailed => Some("目标程序未接受粘贴，请检查窗口权限。"),
            Self::RestoreFailed => Some("原剪贴板恢复失败，请检查是否有应用正在锁定剪贴板。"),
        }
    }
}

unsafe fn wait_for_clipboard(owner: HWND, limit: Duration) -> Option<Open> {
    let deadline = Instant::now() + limit;
    loop {
        if let Some(open) = Open::acquire(owner) {
            return Some(open);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(8));
    }
}

pub unsafe fn paste_text(
    owner: HWND,
    origin: crate::input::Focus,
    value: &str,
    erase: usize,
    preserve_shift: bool,
) -> Result<(), PasteError> {
    let focused = || crate::input::focus() == origin;
    if !focused() {
        return Err(PasteError::FocusChanged);
    }
    if preserve_shift && crate::win::key_down(0x10) {
        crate::win::ime_shift_guard();
    }
    let release = Instant::now() + Duration::from_millis(650);
    while [0x10, 0x11, 0x12, 0x5b, 0x5c]
        .into_iter()
        .any(|key| crate::win::key_down(key))
    {
        if !focused() {
            return Err(PasteError::FocusChanged);
        }
        if Instant::now() >= release {
            return Err(PasteError::SendFailed);
        }
        std::thread::sleep(Duration::from_millis(8));
    }

    let _temporary = Temporary::claim(origin)?;
    let marker = RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing"));
    if marker == 0 {
        return Err(PasteError::CannotBackup);
    }
    static SERIAL: AtomicU32 = AtomicU32::new(0);
    let token = SERIAL.fetch_add(1, Ordering::Relaxed).to_le_bytes();
    let plain = value.replace("\r\n", "\n").replace('\n', "\r\n");
    let mut paste = [
        Payload::from_entry(&Entry::text(&plain)).ok_or(PasteError::CannotBackup)?,
        Payload::from_entry(&Entry {
            format: marker,
            data: token.to_vec().into(),
        })
        .ok_or(PasteError::CannotBackup)?,
    ];

    let mut previous = {
        let open = wait_for_clipboard(owner, Duration::from_millis(350)).ok_or(PasteError::Busy)?;
        let mut snapshot = open.snapshot_for_paste().ok_or(PasteError::CannotBackup)?;
        if !focused() {
            return Err(PasteError::FocusChanged);
        }
        match open.replace(&mut paste) {
            Some(true) => (),
            Some(false) => {
                if open.replace(&mut snapshot) != Some(true) {
                    return Err(PasteError::RestoreFailed);
                }
                return Err(PasteError::SendFailed);
            }
            None => return Err(PasteError::SendFailed),
        }
        snapshot
    };

    let is_ours = || {
        GetClipboardOwner() == owner
            && read(marker).is_some_and(|entry| entry.data.starts_with(&token))
    };
    let can_paste = {
        let open = wait_for_clipboard(owner, Duration::from_millis(350));
        open.is_some_and(|_open| is_ours())
    };
    let result = if !focused() {
        Err(PasteError::FocusChanged)
    } else if !can_paste || !crate::win::paste_keys(erase) {
        Err(PasteError::SendFailed)
    } else {
        std::thread::sleep(Duration::from_millis(200));
        Ok(())
    };
    let open =
        wait_for_clipboard(owner, Duration::from_millis(900)).ok_or(PasteError::RestoreFailed)?;
    // The token survives synthesized format reads, but is lost on any new copy.
    if is_ours() && open.replace(&mut previous) != Some(true) {
        return Err(PasteError::RestoreFailed);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screenshot::Picture;

    #[test]
    fn image_entries_expand_to_png_and_dib_when_restored() {
        let picture = Picture {
            w: 2,
            h: 2,
            pixels: vec![255u8; 16].into(),
        };
        let png = unsafe { png_format() };
        let png_only = Entry {
            format: png,
            data: picture.png().unwrap().into(),
        };
        let expanded = unsafe { expand_entries(std::slice::from_ref(&png_only)) };
        assert!(expanded.iter().any(|entry| entry.format == png));
        let dib = expanded
            .iter()
            .find(|entry| entry.format == CF_DIB as u32)
            .expect("DIB companion");
        let decoded = Picture::from_entry(dib).expect("DIB decodes");
        assert_eq!((decoded.w, decoded.h), (2, 2));

        let dib_only = Entry {
            format: CF_DIB as u32,
            data: picture.dib().into(),
        };
        let expanded = unsafe { expand_entries(std::slice::from_ref(&dib_only)) };
        let png_entry = expanded
            .iter()
            .find(|entry| entry.format == png)
            .expect("PNG companion");
        assert!(Picture::from_entry(png_entry).is_some());

        let text = [Entry::text("hello")];
        assert_eq!(unsafe { expand_entries(&text) }.len(), 1);
    }

    #[test]
    #[ignore]
    fn snapshot_survives_synthesized_bitmap_from_image_clipboard() {
        let picture = Picture {
            w: 4,
            h: 4,
            pixels: vec![255u8; 4 * 4 * 4].into(),
        };
        let png = unsafe { png_format() };
        let entry = Entry {
            format: png,
            data: picture.png().unwrap().into(),
        };
        unsafe {
            assert!(put(null_mut(), &[entry], None));
            let open = Open::acquire(null_mut()).expect("open clipboard");
            let mut snapshot = open
                .snapshot_for_paste()
                .expect("image clipboard must be backed up");
            assert!(open.replace(&mut snapshot) == Some(true));
        }
    }
}
