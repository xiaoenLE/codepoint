use crate::{
    screenshot::{LineBox, Ocr, Picture},
    translate::request_bytes,
};
use serde_json::Value;
use url::Url;

const MAX_IMAGE_BYTES: usize = 1_000_000;
const ENDPOINT: &str = "https://api.ocr.space/parse/image";
const BOUNDARY: &str = "CodePointOcrSpaceScreenshotPart";

pub fn api_key(key: &str) -> Result<&str, String> {
    let key = key.trim();
    if key.is_empty() {
        return Err("请在「截图与翻译」填写 OCR.Space Key。".into());
    }
    if !key.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("OCR.Space Key 格式有误，请重新粘贴。".into());
    }
    Ok(key)
}

fn multipart(png: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(png.len() + 512);
    for (field, value) in [
        ("OCREngine", "2"),
        ("language", "auto"),
        ("isOverlayRequired", "true"),
    ] {
        body.extend_from_slice(
            format!("--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{field}\"\r\n\r\n{value}\r\n")
                .as_bytes(),
        );
    }
    body.extend_from_slice(
        format!("--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"capture.png\"\r\nContent-Type: image/png\r\n\r\n")
            .as_bytes(),
    );
    body.extend_from_slice(png);
    body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
    body
}

fn parse_text(response: &Value) -> Result<String, String> {
    let code = |value: &Value| value.as_i64().or_else(|| value.as_str()?.parse().ok());
    if matches!(code(&response["OCRExitCode"]), Some(1 | 2))
        && response["IsErroredOnProcessing"] != true
    {
        let pages = response["ParsedResults"]
            .as_array()
            .ok_or("OCR.Space 响应缺少识别结果，请重试。")?;
        let mut text = String::new();
        for page in pages {
            if let (Some(1), Some(line)) = (
                code(&page["FileParseExitCode"]),
                page["ParsedText"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty()),
            ) {
                if !text.is_empty() {
                    text.push('\n');
                }
                text.push_str(line);
            }
        }
        if !text.is_empty() {
            return Ok(text);
        }
        if pages
            .iter()
            .any(|page| code(&page["FileParseExitCode"]) == Some(-20))
        {
            return Err("OCR.Space 识别超时，请重试。".into());
        }
        if pages.is_empty()
            || pages
                .iter()
                .any(|page| code(&page["FileParseExitCode"]) == Some(1))
        {
            return Err("OCR.Space 未识别到文字，请重新框选。".into());
        }
    }
    Err("OCR.Space 识别失败，请检查 Key、剩余额度或缩小选区。".into())
}

// Never associate a cloud box with a different line of the copied text.
// If the provider omits the overlay or changes reading order, keep full copy.
fn line_boxes(response: &Value, text: &str, sx: f64, sy: f64) -> Vec<LineBox> {
    let mut boxes = Vec::new();
    let mut lines = text.lines();
    for line in response["ParsedResults"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|p| p["TextOverlay"]["Lines"].as_array().into_iter().flatten())
    {
        let Some(label) = line["LineText"].as_str() else {
            return Vec::new();
        };
        let Some(value) = lines.find(|line| !line.trim().is_empty()) else {
            return Vec::new();
        };
        if !label.split_whitespace().eq(value.split_whitespace()) {
            return Vec::new();
        }
        let mut b = LineBox {
            left: i32::MAX,
            top: i32::MAX,
            ..LineBox::default()
        };
        for word in line["Words"].as_array().into_iter().flatten() {
            let (Some(x), Some(y), Some(w), Some(h)) = (
                word["Left"].as_f64(),
                word["Top"].as_f64(),
                word["Width"].as_f64(),
                word["Height"].as_f64(),
            ) else {
                continue;
            };
            if x < 0.0 || y < 0.0 || w <= 0.0 || h <= 0.0 || x + w > 1601.0 || y + h > 1601.0 {
                continue;
            }
            b.left = b.left.min((x * sx).round() as i32);
            b.top = b.top.min((y * sy).round() as i32);
            b.right = b.right.max(((x + w) * sx).round() as i32);
            b.bottom = b.bottom.max(((y + h) * sy).round() as i32);
        }
        boxes.push(b);
    }
    let mut boxes = boxes.into_iter();
    text.lines()
        .map(|l| {
            if l.trim().is_empty() {
                LineBox::default()
            } else {
                boxes.next().unwrap_or_default()
            }
        })
        .collect()
}

pub fn recognize(image: Picture, key: &str) -> Result<Ocr, String> {
    let key = api_key(key)?;
    let (width, height) = (image.w, image.h);
    let (png, w, h) = image.ocr_png(MAX_IMAGE_BYTES)?;
    let body = multipart(&png);
    drop(png);
    let headers = format!(
        "apikey: {key}\r\nContent-Type: multipart/form-data; boundary={BOUNDARY}\r\nAccept: application/json\r\n"
    );
    let response = request_bytes(Url::parse(ENDPOINT).unwrap(), &headers, Some(&body), 15_000)
        .map_err(|error| format!("OCR.Space · {error}"))?;
    parse_text(&response).map(|text| Ocr {
        lines: line_boxes(
            &response,
            &text,
            width as f64 / w as f64,
            height as f64 / h as f64,
        ),
        text,
        layout: None,
    })
}

#[cfg(test)]
mod screenshot_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ocr_space_reduces_screenshots_to_the_free_upload_limit() {
        let mut sample = 1u32;
        let pixels: Vec<_> = (0..1024 * 768 * 4)
            .map(|_| {
                sample = sample.wrapping_mul(1664525).wrapping_add(1013904223);
                (sample >> 24) as u8
            })
            .collect();
        let large = Picture {
            w: 1024,
            h: 768,
            pixels: pixels.into(),
        };
        let (png, _, _) = large.ocr_png(MAX_IMAGE_BYTES).unwrap();
        assert!(png.len() <= MAX_IMAGE_BYTES);
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        let width = u32::from_be_bytes(png[16..20].try_into().unwrap());
        assert!(width < 1024);
        let body = multipart(&png);
        assert!(body.windows(png.len()).any(|part| part == png));
    }

    #[test]
    fn overlay_positions_follow_resized_image_and_preserve_blank_lines() {
        let data = json!({"ParsedResults":[{"TextOverlay":{"Lines":[
            {"LineText":"设备 PLC", "Words":[
                {"Left":3, "Top":20, "Width":24, "Height":13},
                {"Left":34, "Top":22, "Width":20, "Height":10}
            ]}
        ]}}]});
        let lines = line_boxes(&data, "\r\n设备 PLC", 2.0, 3.0);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].right, 0);
        let b = lines[1];
        assert_eq!((b.left, b.top, b.right, b.bottom), (6, 60, 108, 99));
        assert!(line_boxes(&data, "不同内容", 1.0, 1.0).is_empty());
    }

    #[test]
    fn ocr_space_parses_screenshot_response_and_handles_service_errors() {
        let response = |code, result| json!({"OCRExitCode":code,"IsErroredOnProcessing":false,"ParsedResults":[result]});
        assert_eq!(
            parse_text(&response(
                "1",
                json!({"FileParseExitCode":1,"ParsedText":" 设备状态\r\nPLC "})
            ))
            .unwrap(),
            "设备状态\r\nPLC",
        );
        assert!(parse_text(&response(
            "1",
            json!({"FileParseExitCode":"1","ParsedText":" "})
        ))
        .unwrap_err()
        .contains("未识别到文字"));
        assert!(parse_text(&response("2", json!({"FileParseExitCode":-20})))
            .unwrap_err()
            .contains("超时"));
        assert!(parse_text(
            &json!({"OCRExitCode":4,"IsErroredOnProcessing":true,"ErrorMessage":["invalid key"]})
        )
        .is_err());
        assert!(api_key("   ").is_err());
        assert!(api_key("unsafe\r\nheader").is_err());
    }
}
