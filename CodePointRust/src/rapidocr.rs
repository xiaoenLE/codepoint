//! PP-OCRv6 tiny via the pinned RapidOCRLite 5.0.0a18 C ABI.
use crate::screenshot::{median_height, Layout, LineBox, Ocr, Picture};
use serde_json::json;
use std::{
    ffi::{c_char, c_void, CStr},
    fs,
    io::{BufWriter, Read, Write},
    mem::{size_of, zeroed},
    os::windows::{ffi::OsStrExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::{FreeLibrary, HMODULE},
    System::{
        LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32},
        Threading::CREATE_NO_WINDOW,
    },
};

pub const ARG: &str = "--rapidocr-worker";
const DLL: &str = "rapidocrlite.dll";
const MAX_SIDE: i32 = 1600;
const ASSETS: [(&str, &[u8]); 5] = [
    (
        DLL,
        include_bytes!(concat!(
            env!("CODEPOINT_RAPIDOCR_BUNDLE"),
            "/rapidocrlite.dll"
        )),
    ),
    (
        "det.onnx",
        include_bytes!(concat!(env!("CODEPOINT_RAPIDOCR_BUNDLE"), "/det.onnx")),
    ),
    (
        "rec.onnx",
        include_bytes!(concat!(env!("CODEPOINT_RAPIDOCR_BUNDLE"), "/rec.onnx")),
    ),
    (
        "dict.txt",
        include_bytes!(concat!(env!("CODEPOINT_RAPIDOCR_BUNDLE"), "/dict.txt")),
    ),
    (
        "LICENSE.txt",
        include_bytes!(concat!(env!("CODEPOINT_RAPIDOCR_BUNDLE"), "/LICENSE")),
    ),
];

fn bundle_dir() -> Result<PathBuf, String> {
    let folder = std::env::var_os("LOCALAPPDATA").ok_or("找不到本地应用数据目录")?;
    Ok(PathBuf::from(folder).join("CodePointRust/ocr/ppocr-v6-tiny-a18"))
}

fn same_file(path: &Path, bytes: &[u8]) -> bool {
    let Ok(mut file) = fs::File::open(path) else {
        return false;
    };
    let mut buffer = [0; 32 * 1024];
    file.metadata()
        .is_ok_and(|meta| meta.len() == bytes.len() as u64)
        && bytes.chunks(buffer.len()).all(|chunk| {
            let target = &mut buffer[..chunk.len()];
            file.read_exact(target).is_ok() && target == chunk
        })
}

fn prepare_bundle(folder: &Path) -> std::io::Result<()> {
    fs::create_dir_all(folder)?;
    for (name, bytes) in ASSETS {
        let path = folder.join(name);
        if same_file(&path, bytes) {
            continue;
        }
        let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
        if let Err(error) = fs::write(&temporary, bytes).and_then(|_| fs::rename(&temporary, &path))
        {
            let _ = fs::remove_file(temporary);
            if !same_file(&path, bytes) {
                return Err(error);
            }
        }
    }
    Ok(())
}

pub fn recognize(image: Picture) -> Result<Ocr, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let longest = image.w.max(image.h);
    let scale = f64::from(MAX_SIDE.min(longest)) / f64::from(longest);
    let width = (f64::from(image.w) * scale).round().max(1.0) as i32;
    let height = (f64::from(image.h) * scale).round().max(1.0) as i32;
    let mut child = Command::new(exe)
        .arg(ARG)
        .env("PPOCR_BENCH_THREADS", "2")
        .env("PPOCR_USE_CLS", "0")
        .env("PPOCR_REC_FAST", "0")
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("无法启动 RapidOCR · {e}"))?;
    let sent = (|| -> std::io::Result<()> {
        let mut input = BufWriter::new(child.stdin.take().expect("piped OCR input"));
        input.write_all(&width.to_le_bytes())?;
        input.write_all(&height.to_le_bytes())?;
        let mut row = vec![0; width as usize * 3];
        for y in 0..height {
            let source = y * image.h / height * image.w;
            for (x, rgb) in (0..width).zip(row.chunks_exact_mut(3)) {
                let at = ((source + x * image.w / width) * 4) as usize;
                let pixel = &image.pixels[at..at + 4];
                rgb.copy_from_slice(&[pixel[2], pixel[1], pixel[0]]);
            }
            input.write_all(&row)?;
        }
        input.flush()
    })();
    let (original_w, original_h) = (image.w, image.h);
    drop(image);
    let output = child.wait_with_output().map_err(|e| e.to_string())?;
    let result: serde_json::Value = serde_json::from_slice(&output.stdout)
        .map_err(|_| format!("RapidOCR 识别进程退出 · {}", output.status))?;
    if let Some(error) = result["error"].as_str() {
        return Err(error.into());
    }
    sent.map_err(|e| e.to_string())?;
    result["text"]
        .as_str()
        .filter(|text| !text.trim().is_empty())
        .map(str::to_owned)
        .ok_or_else(|| "未识别到文字，请框选文字后重试。".into())
        .map(|text| {
            let sx = f64::from(original_w) / f64::from(width);
            let sy = f64::from(original_h) / f64::from(height);
            let layout = (|| {
                let l = &result["layout"];
                Some(Layout {
                    left: (l["left"].as_f64()? * sx).round() as i32,
                    top: (l["top"].as_f64()? * sy).round() as i32,
                    right: (l["right"].as_f64()? * sx).round() as i32,
                    bottom: (l["bottom"].as_f64()? * sy).round() as i32,
                    line_height: ((l["line_height"].as_f64()? * sy).round() as i32).max(1),
                })
            })();
            let lines = result["lines"]
                .as_array()
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| {
                            Some(LineBox {
                                left: (item["left"].as_f64()? * sx).round() as i32,
                                top: (item["top"].as_f64()? * sy).round() as i32,
                                right: (item["right"].as_f64()? * sx).round() as i32,
                                bottom: (item["bottom"].as_f64()? * sy).round() as i32,
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            Ocr {
                text,
                layout,
                lines,
            }
        })
}

#[repr(C)]
struct Options {
    size: i32,
    backend: i32,
    det_threshold: f32,
    det_box_threshold: f32,
    det_unclip_ratio: f32,
    det_limit_side_len: i32,
    rec_height: i32,
    rec_max_width: i32,
    rec_batch_size: i32,
    rec_batch_width_bucket: i32,
    rec_parallelism: i32,
    hybrid_graph_parallelism: i32,
    det_batch_size: i32,
    batch_preprocess_parallelism: i32,
    image_batch_parallelism: i32,
    det_limit_type: i32,
    det_mean: [f32; 3],
    det_std: [f32; 3],
    rec_mean: [f32; 3],
    rec_std: [f32; 3],
    det_use_dilation: i32,
    det_max_candidates: i32,
    vulkan_device_index: i32,
    rec_fast_mode: i32,
    model_type: i32,
    use_cls: i32,
    cls_thresh: f32,
    cls_batch_size: i32,
    cls_height: i32,
    cls_width: i32,
    cls_crop_long_lines: i32,
    cls_model: *const c_char,
}

#[repr(C)]
struct RgbImage {
    width: i32,
    height: i32,
    rgb: *const u8,
}

#[repr(C)]
struct TextBox {
    text: *const c_char,
    confidence: f32,
    bounds: [i32; 4],
    corners: [[f32; 2]; 4],
}

#[repr(C)]
struct Results {
    items: *const TextBox,
    count: usize,
}

struct Library(HMODULE);

impl Drop for Library {
    fn drop(&mut self) {
        unsafe { FreeLibrary(self.0) };
    }
}

unsafe fn read_text(
    folder: &Path,
    image: &RgbImage,
) -> Result<(String, Option<Layout>, Vec<LineBox>), String> {
    let path: Vec<_> = folder
        .join(DLL)
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect();
    let module = LoadLibraryExW(path.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
    if module.is_null() {
        return Err(format!(
            "无法加载 RapidOCR · {}",
            std::io::Error::last_os_error()
        ));
    }
    let lib = Library(module);
    macro_rules! symbol {
        ($name:literal, $ty:ty) => {{
            let address = GetProcAddress(lib.0, concat!($name, "\0").as_ptr())
                .ok_or(concat!("RapidOCR 接口缺失 · ", $name))?;
            std::mem::transmute::<unsafe extern "system" fn() -> isize, $ty>(address)
        }};
    }
    let init = symbol!(
        "rpocr_options_init_ex",
        unsafe extern "C" fn(*mut Options, usize)
    );
    let create = symbol!(
        "rpocr_create",
        unsafe extern "C" fn(
            *const c_char,
            *const c_char,
            *const c_char,
            *const Options,
        ) -> *mut c_void
    );
    let infer = symbol!(
        "rpocr_recognize",
        unsafe extern "C" fn(*mut c_void, *const RgbImage, *mut Results) -> i32
    );
    let free = symbol!("rpocr_result_free", unsafe extern "C" fn(*mut Results));
    let destroy = symbol!("rpocr_destroy", unsafe extern "C" fn(*mut c_void));
    let last_error = symbol!("rpocr_last_error", unsafe extern "C" fn() -> *const c_char);
    let error = || {
        let message = last_error();
        if message.is_null() {
            "RapidOCR 识别失败".into()
        } else {
            format!(
                "RapidOCR 识别失败 · {}",
                CStr::from_ptr(message).to_string_lossy()
            )
        }
    };
    let mut options: Options = zeroed();
    init(&mut options, size_of::<Options>());
    options.backend = 0; // RPOCR_BACKEND_CPU
    options.det_limit_side_len = MAX_SIDE;
    options.rec_batch_size = 2;
    options.rec_parallelism = 1;
    options.use_cls = 0;
    let engine = create(
        c"det.onnx".as_ptr(),
        c"rec.onnx".as_ptr(),
        c"dict.txt".as_ptr(),
        &options,
    );
    if engine.is_null() {
        return Err(error());
    }
    let mut results: Results = zeroed();
    let output = if infer(engine, image, &mut results) != 0 {
        Err(error())
    } else if results.items.is_null() || results.count == 0 {
        Ok((String::new(), None, Vec::new()))
    } else {
        let lines = std::slice::from_raw_parts(results.items, results.count);
        let mut output = Vec::new();
        let mut boxes = Vec::new();
        let mut union: Option<(f32, f32, f32, f32)> = None;
        let mut heights = Vec::new();
        for line in lines {
            if line.text.is_null() {
                continue;
            }
            let text = CStr::from_ptr(line.text).to_string_lossy();
            if text.trim().is_empty() {
                continue;
            }
            output.push(text.into_owned());
            let (mut l, mut t, mut r, mut b) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
            for corner in line.corners {
                l = l.min(corner[0]);
                t = t.min(corner[1]);
                r = r.max(corner[0]);
                b = b.max(corner[1]);
            }
            if r <= 1.5 && b <= 1.5 && l >= 0.0 && t >= 0.0 {
                l *= image.width as f32;
                r *= image.width as f32;
                t *= image.height as f32;
                b *= image.height as f32;
            }
            if l < r && t < b {
                heights.push(b - t);
                union = Some(match union {
                    Some((ul, ut, ur, ub)) => (ul.min(l), ut.min(t), ur.max(r), ub.max(b)),
                    None => (l, t, r, b),
                });
                boxes.push(LineBox {
                    left: l.round() as i32,
                    top: t.round() as i32,
                    right: r.round() as i32,
                    bottom: b.round() as i32,
                });
            } else {
                boxes.push(LineBox::default());
            }
        }
        let layout = union.map(|(l, t, r, b)| Layout {
            left: l.round() as i32,
            top: t.round() as i32,
            right: r.round() as i32,
            bottom: b.round() as i32,
            line_height: median_height(heights).round().max(1.0) as i32,
        });
        Ok((output.join("\n"), layout, boxes))
    };
    free(&mut results);
    destroy(engine);
    output
}

pub fn worker() -> i32 {
    fn run() -> Result<(String, Option<Layout>, Vec<LineBox>), String> {
        let folder = bundle_dir()?;
        let mut input = std::io::stdin().lock();
        let mut header = [0; 8];
        input.read_exact(&mut header).map_err(|e| e.to_string())?;
        let width = i32::from_le_bytes(header[..4].try_into().unwrap());
        let height = i32::from_le_bytes(header[4..].try_into().unwrap());
        if !(1..=MAX_SIDE).contains(&width) || !(1..=MAX_SIDE).contains(&height) {
            return Err("截图尺寸超出 OCR 范围".into());
        }
        let mut rgb = vec![0; (width * height * 3) as usize];
        input.read_exact(&mut rgb).map_err(|e| e.to_string())?;
        prepare_bundle(&folder).map_err(|e| format!("无法准备本地 OCR 模型 · {e}"))?;
        std::env::set_current_dir(&folder).map_err(|e| e.to_string())?;
        unsafe {
            read_text(
                &folder,
                &RgbImage {
                    width,
                    height,
                    rgb: rgb.as_ptr(),
                },
            )
        }
    }
    let result = match run() {
        Ok((text, layout, lines)) => {
            let boxes: Vec<_> = lines
                .iter()
                .map(|line| {
                    json!({
                        "left": line.left,
                        "top": line.top,
                        "right": line.right,
                        "bottom": line.bottom,
                    })
                })
                .collect();
            match layout {
                Some(l) => json!({
                    "text": text,
                    "layout": {
                        "left": l.left,
                        "top": l.top,
                        "right": l.right,
                        "bottom": l.bottom,
                        "line_height": l.line_height,
                    },
                    "lines": boxes,
                }),
                None => json!({"text": text, "lines": boxes}),
            }
        }
        Err(error) => json!({"error": error}),
    };
    if serde_json::to_writer(std::io::stdout().lock(), &result).is_ok() {
        0
    } else {
        1
    }
}
