mod web;

use crate::{config::Settings, win::wide};
use serde_json::{json, Value};
use std::{
    borrow::Cow,
    ffi::c_void,
    ptr::{null, null_mut},
    time::{SystemTime, UNIX_EPOCH},
};
use url::Url;
use windows_sys::{core::w, Win32::Networking::WinHttp::*};

pub const ENGINES: [&str; 7] = [
    "AI 翻译",
    "百度翻译 API",
    "MyMemory（免费）",
    "微软 Edge（免费）",
    "火山网页版",
    "Lara 网页版",
    "有道网页词典",
];
pub const ENGINE_IDS: [&str; ENGINES.len()] = [
    "ai",
    "baidu",
    "free",
    "edge",
    "volc",
    "lara_web",
    "youdao_web",
];
pub const ENGINE_MASK: u32 = (1 << ENGINES.len()) - 1;
pub const LANGUAGES: [&str; 10] = [
    "自动识别",
    "简体中文",
    "英语",
    "日语",
    "韩语",
    "德语",
    "法语",
    "西班牙语",
    "俄语",
    "土耳其语",
];
const CODES: [&str; LANGUAGES.len()] = ["", "zh", "en", "ja", "ko", "de", "fr", "es", "ru", "tr"];

pub fn engine_mask(settings: &Settings) -> u32 {
    let Some(items) = settings.values["translation_engines"].as_array() else {
        return 0;
    };
    ENGINE_IDS.iter().enumerate().fold(0, |mask, (index, id)| {
        if items.iter().any(|value| value.as_str() == Some(*id)) {
            mask | (1 << index)
        } else {
            mask
        }
    })
}

pub fn enabled_ids(mask: u32) -> Value {
    json!(ENGINE_IDS
        .iter()
        .enumerate()
        .filter_map(|(index, id)| (mask & (1 << index) != 0).then_some(id))
        .collect::<Vec<_>>())
}
pub fn target(input: &str) -> usize {
    if input
        .chars()
        .any(|c| ('\u{3040}'..='\u{30ff}').contains(&c) || ('\u{ac00}'..='\u{d7af}').contains(&c))
    {
        return 1;
    }
    if input
        .chars()
        .filter(|c| ('\u{3400}'..='\u{9fff}').contains(c))
        .count()
        * 3
        > input.chars().count()
    {
        2
    } else {
        1
    }
}
pub fn destination(engine: usize, s: &Settings) -> String {
    if let Some(host) = engine
        .checked_sub(web::FIRST)
        .and_then(|index| web::HOSTS.get(index))
    {
        return (*host).into();
    }
    match engine {
        1 => "fanyi-api.baidu.com".into(),
        2 => "api.mymemory.translated.net".into(),
        _ => Url::parse(s.text("ai_base_url"))
            .ok()
            .and_then(|u| u.host_str().map(str::to_owned))
            .unwrap_or_else(|| "未配置服务".into()),
    }
}
struct Http(*mut c_void);
impl Http {
    fn new(handle: *mut c_void) -> Result<Self, String> {
        if handle.is_null() {
            Err(format!("连接失败 · {}", std::io::Error::last_os_error()))
        } else {
            Ok(Self(handle))
        }
    }
}
impl Drop for Http {
    fn drop(&mut self) {
        unsafe {
            WinHttpCloseHandle(self.0);
        }
    }
}

fn receive(
    url: Url,
    headers: &str,
    body: Option<&[u8]>,
    timeout: i32,
    on_bytes: impl FnMut(bool, &[u8]) -> Result<bool, String>,
) -> Result<(), String> {
    receive_inner(url, headers, body, timeout, false, on_bytes)
}

pub(crate) fn release_binary(
    url: Url,
    mut progress: impl FnMut(usize) -> Result<(), String>,
) -> Result<Vec<u8>, String> {
    if !crate::update::allowed_asset(&url) {
        return Err("更新地址不匹配".into());
    }
    let manifest = url.path().ends_with(".json");
    let mut result = Vec::new();
    let start = std::time::Instant::now();
    receive_inner(
        url,
        "Accept: application/octet-stream\r\n",
        None,
        if manifest { 6000 } else { 15000 },
        true,
        |_, bytes| {
            if start.elapsed().as_secs() > (if manifest { 15 } else { 180 }) {
                return Err("下载更新超时".into());
            }
            if manifest && result.len() + bytes.len() > 32768 {
                return Err("更新清单过大".into());
            }
            result.extend_from_slice(bytes);
            progress(result.len())?;
            Ok(true)
        },
    )?;
    Ok(result)
}

fn receive_inner(
    url: Url,
    headers: &str,
    body: Option<&[u8]>,
    timeout: i32,
    release: bool,
    mut on_bytes: impl FnMut(bool, &[u8]) -> Result<bool, String>,
) -> Result<(), String> {
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("请检查翻译服务地址".into());
    }
    let host = url.host_str().ok_or("服务地址缺少主机名")?;
    let mut path = url.path().to_owned();
    if let Some(query) = url.query() {
        path.push('?');
        path.push_str(query);
    }
    let port = url.port_or_known_default().ok_or("无效服务端口")?;
    unsafe {
        let session = Http::new(WinHttpOpen(
            w!("CodePoint/2.0"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            0,
        ))?;
        WinHttpSetTimeouts(session.0, 6000, 6000, timeout, timeout);
        let connection = Http::new(WinHttpConnect(session.0, wide(host).as_ptr(), port, 0))?;
        let operation = Http::new(WinHttpOpenRequest(
            connection.0,
            if body.is_some() {
                w!("POST")
            } else {
                w!("GET")
            },
            wide(&path).as_ptr(),
            null(),
            null(),
            null(),
            if url.scheme() == "https" {
                WINHTTP_FLAG_SECURE
            } else {
                0
            },
        ))?;
        let disable = WINHTTP_DISABLE_REDIRECTS;
        // Only the public release asset GET may follow GitHub's CDN redirect.
        if !release
            && WinHttpSetOption(
                operation.0,
                WINHTTP_OPTION_DISABLE_FEATURE,
                (&disable as *const u32).cast(),
                4,
            ) == 0
        {
            return Err("无法初始化 HTTP 请求".into());
        }
        let data = body.unwrap_or_default();
        let headers = wide(headers);
        if WinHttpSendRequest(
            operation.0,
            headers.as_ptr(),
            (headers.len() - 1) as u32,
            data.as_ptr().cast(),
            data.len() as u32,
            data.len() as u32,
            0,
        ) == 0
            || WinHttpReceiveResponse(operation.0, null_mut()) == 0
        {
            return Err(format!("请求失败 · {}", std::io::Error::last_os_error()));
        }
        let mut status = 0u32;
        let mut bytes = 4u32;
        if WinHttpQueryHeaders(
            operation.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&mut status as *mut u32).cast(),
            &mut bytes,
            null_mut(),
        ) == 0
        {
            return Err("无法读取服务的 HTTP 状态".into());
        }
        if !(200..300).contains(&status) {
            return Err(match status {
                401 => "服务认证失败（HTTP 401）。请检查 API 密钥和服务地址是否匹配。".into(),
                402 => "服务余额不足（HTTP 402）。".into(),
                403 => "服务拒绝访问（HTTP 403）。请检查密钥或模型权限。".into(),
                429 => "服务请求超限（HTTP 429）。请稍后重试或检查剩余额度。".into(),
                _ => format!("服务返回 HTTP {status}，请检查服务地址和请求配置。"),
            });
        }
        let mut content_type = [0u16; 128];
        let mut length = (content_type.len() * 2) as u32;
        let is_event_stream = WinHttpQueryHeaders(
            operation.0,
            WINHTTP_QUERY_CONTENT_TYPE,
            null(),
            content_type.as_mut_ptr().cast(),
            &mut length,
            null_mut(),
        ) != 0
            && String::from_utf16_lossy(
                &content_type[..(length as usize / 2).min(content_type.len())],
            )
            .to_ascii_lowercase()
            .starts_with("text/event-stream");

        let mut total = 0;
        let mut chunk = [0u8; 8192];
        let mut remaining = 0;
        loop {
            if is_event_stream
                && remaining == 0
                && WinHttpQueryDataAvailable(operation.0, &mut remaining) == 0
            {
                return Err("读取模型响应失败".into());
            }
            let capacity = if is_event_stream && remaining != 0 {
                remaining.min(chunk.len() as u32)
            } else {
                chunk.len() as u32
            };
            let mut count = 0;
            if WinHttpReadData(operation.0, chunk.as_mut_ptr().cast(), capacity, &mut count) == 0 {
                return Err("读取服务响应失败".into());
            }
            if count == 0 {
                break;
            }
            remaining = remaining.saturating_sub(count);
            total += count as usize;
            if total > (if release { 96 } else { 2 }) * 1024 * 1024 {
                return Err("服务响应过长".into());
            }
            if !on_bytes(is_event_stream, &chunk[..count as usize])? {
                break;
            }
        }
        Ok(())
    }
}

fn parse_response(bytes: &[u8]) -> Result<Value, String> {
    serde_json::from_slice(bytes).map_err(|_| "服务返回了无法读取的结果".into())
}

fn request(url: Url, headers: &str, body: Option<String>, timeout: i32) -> Result<Value, String> {
    request_bytes(url, headers, body.as_deref().map(str::as_bytes), timeout)
}

pub(crate) fn request_bytes(
    url: Url,
    headers: &str,
    body: Option<&[u8]>,
    timeout: i32,
) -> Result<Value, String> {
    let mut response = Vec::new();
    receive(url, headers, body, timeout, |_, bytes| {
        response.extend_from_slice(bytes);
        Ok(true)
    })?;
    parse_response(&response)
}

pub(crate) fn request_raw(url: Url, headers: &str, timeout: i32) -> Result<Vec<u8>, String> {
    let mut response = Vec::new();
    receive(url, headers, None, timeout, |_, bytes| {
        response.extend_from_slice(bytes);
        Ok(true)
    })?;
    Ok(response)
}

fn header(value: &str) -> Result<&str, String> {
    let value = value.trim();
    if value.is_empty() || value.contains(['\r', '\n', '\0']) {
        return Err("请填写有效的服务密钥".into());
    }
    Ok(value)
}
const JSON: &str = "Content-Type: application/json; charset=utf-8\r\n";

fn ai_endpoint(base: &str, route: &str) -> Result<Url, String> {
    let mut url = Url::parse(base.trim()).map_err(|_| "请检查 AI 服务地址")?;
    if url.query().is_some() || url.fragment().is_some() {
        return Err("服务地址不能包含查询参数或锚点".into());
    }
    let path = url.path().trim_end_matches('/');
    let base = path
        .strip_suffix("/chat/completions")
        .or_else(|| path.strip_suffix("/completions"))
        .unwrap_or(path);
    let base = if base.is_empty() { "/v1" } else { base };
    url.set_path(&format!("{base}{route}"));
    Ok(url)
}

fn is_mimo(url: &Url, model: &str) -> bool {
    model.to_ascii_lowercase().starts_with("mimo-")
        || matches!(
            url.host_str(),
            Some(
                "api.xiaomimimo.com"
                    | "token-plan-cn.xiaomimimo.com"
                    | "token-plan-sgp.xiaomimimo.com"
                    | "token-plan-ams.xiaomimimo.com"
            )
        )
}

fn ai_headers(settings: &Settings) -> Result<String, String> {
    let key = settings.text("ai_api_key").trim();
    if key.is_empty() {
        Ok(JSON.into())
    } else {
        Ok(format!("{JSON}Authorization: Bearer {}\r\n", header(key)?))
    }
}

type Progress<'a> = &'a mut dyn FnMut(&str) -> bool;

#[derive(Default)]
struct StreamResponse {
    pending: Vec<u8>,
    data: Vec<u8>,
    output: String,
    complete: bool,
}

impl StreamResponse {
    fn update(
        &mut self,
        bytes: &[u8],
        progress: &mut dyn FnMut(&str) -> bool,
    ) -> Result<bool, String> {
        self.pending.extend_from_slice(bytes);
        let mut offset = 0;
        let before = self.output.len();
        while let Some(end) = self.pending[offset..].iter().position(|&b| b == b'\n') {
            let newline = offset + end;
            let line = &self.pending[offset..newline];
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            offset = newline + 1;
            if let Some(data) = line.strip_prefix(b"data:") {
                if !self.data.is_empty() {
                    self.data.push(b'\n');
                }
                self.data
                    .extend_from_slice(data.strip_prefix(b" ").unwrap_or(data));
            } else if line.is_empty() && !self.data.is_empty() {
                if self.data == b"[DONE]" {
                    self.complete = true;
                    self.data.clear();
                    break;
                }
                let event = parse_response(&self.data)?;
                self.data.clear();
                if !event["error"].is_null() {
                    return Err("模型报告生成失败，请重试。".into());
                }
                let choice = &event["choices"][0];
                let piece = choice["delta"]["content"]
                    .as_str()
                    .or_else(|| choice["text"].as_str());
                if let Some(piece) = piece {
                    self.output.push_str(piece);
                }
                if let Some(reason) = choice["finish_reason"].as_str() {
                    check_finish(reason)?;
                    self.complete = true;
                }
            }
        }
        self.pending.drain(..offset);
        if self.output.len() != before && !progress(&self.output) {
            return Err("补全已取消".into());
        }
        Ok(!self.complete)
    }
}

fn check_finish(reason: &str) -> Result<(), String> {
    match reason {
        "length" => Err("模型输出被截断，请缩短输入或提高最大输出 Token。".into()),
        "content_filter" | "cancelled" | "error" => Err("模型提前结束了生成，请重试。".into()),
        _ => Ok(()),
    }
}

fn generated_text(text: Option<&str>) -> Result<String, String> {
    text.filter(|v| !v.trim().is_empty())
        .map(str::to_owned)
        .ok_or("模型未返回有效文本".into())
}

fn ai_request(
    url: Url,
    headers: &str,
    mut body: Value,
    timeout: i32,
    chat_mode: bool,
    progress: Option<Progress<'_>>,
) -> Result<String, String> {
    let result = if let Some(progress) = progress {
        if !progress("") {
            return Err("补全已取消".into());
        }
        body["stream"] = json!(true);
        let stream_headers = format!("{headers}Accept: text/event-stream, application/json\r\n");
        let mut stream = StreamResponse::default();
        let mut raw = Vec::new();
        let mut is_stream = false;
        let payload = body.to_string();
        let piped = receive(
            url.clone(),
            &stream_headers,
            Some(payload.as_bytes()),
            timeout,
            |sse, chunk| {
                if !progress("") {
                    return Err("补全已取消".into());
                }
                if sse {
                    is_stream = true;
                    stream.update(chunk, progress)
                } else {
                    raw.extend_from_slice(chunk);
                    Ok(true)
                }
            },
        );
        if let Err(error) = piped {
            let rejected_format =
                error.starts_with("服务返回 HTTP 400") || error.starts_with("服务返回 HTTP 422");
            if is_stream || !rejected_format || !progress("") {
                return Err(error);
            }
            body.as_object_mut().unwrap().remove("stream");
            request(url, headers, Some(body.to_string()), timeout)?
        } else if is_stream {
            if !stream.complete {
                stream.update(b"\n\n", progress)?;
            }
            if !stream.complete {
                return Err("模型连接提前关闭，请重试。".into());
            }
            return generated_text(Some(&stream.output));
        } else {
            parse_response(&raw)?
        }
    } else {
        request(url, headers, Some(body.to_string()), timeout)?
    };
    let choice = &result["choices"][0];
    check_finish(choice["finish_reason"].as_str().unwrap_or(""))?;
    generated_text(if chat_mode {
        choice["message"]["content"].as_str()
    } else {
        choice["text"].as_str()
    })
}

pub fn chat(settings: &Settings, system: &str, input: &str) -> Result<String, String> {
    chat_inner(settings, system, input, None)
}

pub fn chat_stream(
    settings: &Settings,
    system: &str,
    input: &str,
    progress: Progress<'_>,
) -> Result<String, String> {
    chat_inner(settings, system, input, Some(progress))
}

fn chat_inner(
    settings: &Settings,
    system: &str,
    input: &str,
    progress: Option<Progress<'_>>,
) -> Result<String, String> {
    if settings.text("ai_provider") != "openai" {
        return Err("请在设置中选择 OpenAI 兼容服务并填写模型。".into());
    }
    let model = settings.text("ai_model").trim();
    if model.is_empty() {
        return Err("请填写 AI 模型名".into());
    }
    let url = ai_endpoint(settings.text("ai_base_url"), "/chat/completions")?;
    let headers = ai_headers(settings)?;
    let mimo = is_mimo(&url, model);
    let mut body = json!({
        "model": model,
        "temperature": settings.number("ai_temperature").clamp(0.0, if mimo { 1.5 } else { 2.0 }),
        "messages": [{"role":"system","content":system},{"role":"user","content":input}],
    });
    let max_tokens = settings.number("ai_max_tokens");
    if mimo {
        body["max_completion_tokens"] = json!(max_tokens.clamp(1.0, 8192.0) as u32);
        if settings.on("ai_disable_thinking") {
            body["thinking"] = json!({"type":"disabled"});
        }
    } else {
        body["max_tokens"] = json!(max_tokens.clamp(32.0, 8192.0) as u32);
    }
    ai_request(
        url,
        &headers,
        body,
        (settings.number("ai_timeout").clamp(5.0, 120.0) * 1000.0) as i32,
        true,
        progress,
    )
}
fn value(v: &Value) -> Result<String, String> {
    v.as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or("没有收到有效译文".into())
}

fn translation_text(text: &str) -> Cow<'_, str> {
    let separators = ['_', '-', '＿', '－'];
    // Split a standalone identifier without rewriting filenames, paths, or prose.
    if text.contains(separators)
        && text.starts_with(|ch: char| ch.is_ascii_alphabetic())
        && text
            .split(separators)
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_alphanumeric()))
    {
        Cow::Owned(text.replace(separators, " "))
    } else {
        Cow::Borrowed(text)
    }
}

pub fn translate(
    input: &str,
    engine: usize,
    source: usize,
    target: usize,
    s: &Settings,
) -> Result<(String, usize), String> {
    let text = input.trim();
    if text.is_empty() || target == 0 || target >= CODES.len() || source >= CODES.len() {
        return Err("请填写原文并选择目标语言".into());
    }
    let request_text = translation_text(text);
    let text = request_text.as_ref();
    let src = CODES[source];
    let dst = CODES[target];
    let mut detected = 0;
    let output = match engine {
        0 => chat(
            s,
            &format!(
                "将用户提供的文字翻译为{}。只返回译文，保留段落和格式。",
                LANGUAGES[target]
            ),
            text,
        )?,
        1 => {
            let appid = s.text("baidu_appid").trim();
            let key = s.text("baidu_secret_key").trim();
            if appid.is_empty() || key.is_empty() {
                return Err("在设置中填写百度 APP ID 和密钥".into());
            }
            if text.len() > 6000 {
                return Err("百度接口单次最多 6000 字节".into());
            }
            let salt = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
                .to_string();
            let sign = format!("{:x}", md5::compute(format!("{appid}{text}{salt}{key}")));
            fn code(s: &str) -> &str {
                match s {
                    "" => "auto",
                    "ja" => "jp",
                    "ko" => "kor",
                    "fr" => "fra",
                    "es" => "spa",
                    _ => s,
                }
            }
            let form: String = url::form_urlencoded::Serializer::new(String::new())
                .extend_pairs([
                    ("appid", appid),
                    ("q", text),
                    ("from", code(src)),
                    ("to", code(dst)),
                    ("salt", &salt),
                    ("sign", &sign),
                ])
                .finish();
            let result = request(
                Url::parse("https://fanyi-api.baidu.com/api/trans/vip/translate").unwrap(),
                "Content-Type: application/x-www-form-urlencoded\r\n",
                Some(form),
                15000,
            )?;
            if let Some(error) = result.get("error_code") {
                return Err(format!("百度翻译错误 {error}，请检查配置或额度"));
            }
            detected = CODES
                .iter()
                .position(|s| Some(code(s)) == result["from"].as_str())
                .unwrap_or(0);
            result["trans_result"]
                .as_array()
                .ok_or("百度未返回译文")?
                .iter()
                .filter_map(|r| r["dst"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        }
        2 => {
            if text.len() > 500 {
                return Err("免费接口单次最多 500 字节".into());
            }
            let input = if source > 0 {
                src
            } else if text.chars().any(|c| ('\u{3040}'..='\u{30ff}').contains(&c)) {
                "ja"
            } else if text.chars().any(|c| ('\u{ac00}'..='\u{d7af}').contains(&c)) {
                "ko"
            } else if crate::translate::target(text) == 2 {
                "zh"
            } else {
                "en"
            };
            let code = |v| if v == "zh" { "zh-CN" } else { v };
            let mut url = Url::parse("https://api.mymemory.translated.net/get").unwrap();
            url.query_pairs_mut()
                .append_pair("q", text)
                .append_pair("langpair", &format!("{}|{}", code(input), code(dst)));
            let result = request(url, "", None, 15000)?;
            if result["responseStatus"].as_u64().is_some_and(|s| s != 200) {
                return Err("免费接口暂不可用或已达到限额".into());
            }
            value(&result["responseData"]["translatedText"])?
                .replace("&amp;", "&")
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&quot;", "\"")
                .replace("&#39;", "'")
        }
        web::FIRST..=web::LAST => {
            let (translation, source) = web::translate(engine, text, source, target)?;
            detected = source;
            translation
        }
        _ => return Err("请选择翻译引擎".into()),
    };
    if output.trim().is_empty() {
        return Err("没有收到译文".into());
    }
    Ok((output, detected))
}

pub fn complete(
    settings: &Settings,
    prefix: &str,
    suffix: &str,
    progress: Progress<'_>,
) -> Result<String, String> {
    if suffix.is_empty() {
        return chat_stream(
            settings,
            "续写始于光标前的代码。只返回需要插入的新代码，保留缩进。",
            prefix,
            progress,
        );
    }
    let url = ai_endpoint(settings.text("ai_base_url"), "/completions")?;
    if is_mimo(&url, settings.text("ai_model").trim()) {
        let context = json!({"before_cursor": prefix, "after_cursor": suffix});
        return chat_stream(
            settings,
            "根据 before_cursor 和 after_cursor 补全光标位置。只返回需要插入的文字，保留缩进和换行。不要重复已有内容，不要加 Markdown 代码围栏。",
            &context.to_string(),
            progress,
        );
    }
    let headers = ai_headers(settings)?;
    let mode = settings.text("ai_fim_strategy");
    let family = settings.text("ai_fim_tokens");
    let model = settings.text("ai_model").to_ascii_lowercase();
    let family = if family == "auto" {
        ["qwen", "codegemma", "deepseek", "codellama", "starcoder"]
            .into_iter()
            .find(|family| model.contains(family))
            .unwrap_or("starcoder")
    } else {
        family
    };
    let (begin, hole, end) = match family {
        "qwen" | "codegemma" => ("<|fim_prefix|>", "<|fim_suffix|>", "<|fim_middle|>"),
        "deepseek" => ("<fim_begin>", "<fim_hole>", "<fim_end>"),
        "codellama" => ("<PRE>", "<SUF>", "<MID>"),
        _ => ("<fim_prefix>", "<fim_suffix>", "<fim_middle>"),
    };
    let mut invoke = |prompt: &str, tail: Option<&str>| {
        let mut body = json!({"model":settings.text("ai_model"),"prompt":prompt,
            "temperature":settings.number("ai_temperature").clamp(0.,2.),
            "max_tokens":settings.number("ai_max_tokens").clamp(32.,8192.) as u32});
        if let Some(tail) = tail {
            body["suffix"] = json!(tail);
        }
        ai_request(
            url.clone(),
            &headers,
            body,
            (settings.number("ai_timeout").clamp(5., 120.) * 1000.) as i32,
            false,
            Some(progress),
        )
    };
    if mode != "token" {
        let result = invoke(prefix, Some(suffix));
        if mode == "server"
            || !result.as_ref().err().is_some_and(|error| {
                ["HTTP 400", "HTTP 404", "HTTP 422"]
                    .iter()
                    .any(|code| error.contains(code))
            })
        {
            return result;
        }
    }
    invoke(&format!("{begin}{prefix}{hole}{suffix}{end}"), None)
}

#[cfg(test)]
mod translation_tests {
    use super::*;

    #[test]
    fn splits_only_standalone_identifiers() {
        for (input, expected) in [
            ("default_model_slug", "default model slug"),
            ("MAX_RETRY_COUNT", "MAX RETRY COUNT"),
            ("api_v2_endpoint", "api v2 endpoint"),
            ("default-model-slug", "default model slug"),
            ("api-v2_endpoint", "api v2 endpoint"),
            ("default＿model－slug", "default model slug"),
        ] {
            assert_eq!(translation_text(input), expected);
        }
        for input in [
            "default model slug",
            "Use default_model_slug here.",
            "default_model_slug\nmax_retry_count",
            "config.default_model_slug",
            "default-model-slug.json",
            "https://example.com/default_model_slug",
            "config/default-model-slug",
            "--default-model-slug",
            "default--model",
            "__init__",
        ] {
            assert_eq!(translation_text(input), input);
        }
    }
}

#[cfg(test)]
mod ai_tests {
    use super::*;

    #[test]
    fn ai_endpoints_accept_base_and_complete_urls() {
        for base in [
            "https://api.xiaomimimo.com",
            "https://api.xiaomimimo.com/v1/",
            "https://api.xiaomimimo.com/v1/chat/completions",
        ] {
            let url = ai_endpoint(base, "/chat/completions").unwrap();
            assert_eq!(url.path(), "/v1/chat/completions");
            assert!(is_mimo(&url, "custom-alias"));
        }
        let url = ai_endpoint("http://127.0.0.1:8080/v1/chat/completions", "/completions").unwrap();
        assert_eq!(url.path(), "/v1/completions");
        assert!(!is_mimo(&url, "qwen2.5-coder-1.5b"));
        assert!(ai_endpoint("https://example.com/v1?key=bad", "/completions").is_err());
    }

    #[test]
    fn ai_auth_headers_are_well_formed_for_chat_and_fim() {
        let mut settings = Settings {
            path: Default::default(),
            values: json!({"ai_api_key": "  test-secret  "}),
        };
        let headers = ai_headers(&settings).unwrap();
        assert_eq!(
            headers,
            format!("{JSON}Authorization: Bearer test-secret\r\n")
        );
        settings.set("ai_api_key", "test\r\nX-Injected: anything");
        assert!(ai_headers(&settings).is_err());
        settings.set("ai_api_key", "");
        assert_eq!(ai_headers(&settings).unwrap(), JSON);
    }

    #[test]
    fn streams_visible_text_across_fragmented_utf8_and_sse_frames() {
        let mut stream = StreamResponse::default();
        let mut visible = Vec::new();
        let mut progress = |text: &str| {
            visible.push(text.to_owned());
            true
        };
        let first = "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"hidden\"}}]}\r\n\r\n\
                     data: {\"choices\":[{\"delta\":{\"content\":\"你好\"}}]}\r\n\r\n";
        for chunk in first.as_bytes().chunks(3) {
            assert!(stream.update(chunk, &mut progress).unwrap());
        }
        assert!(!stream.update(b"data: {\"choices\":[{\"delta\":{\"content\":\"!\"},\"finish_reason\":\"stop\"}]}\n\n", &mut progress).unwrap());
        assert_eq!(visible, ["你好", "你好!"]);
        assert_eq!(stream.output, "你好!");
    }
}
