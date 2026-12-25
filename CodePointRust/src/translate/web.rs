use super::{request, value, CODES, JSON};
use serde_json::{json, Value};
use url::Url;

pub const FIRST: usize = 3;
const EDGE: usize = 3;
const VOLC: usize = 4;
const LARA: usize = 5;
const YOUDAO: usize = 6;
pub const LAST: usize = YOUDAO;
pub const HOSTS: [&str; LAST - FIRST + 1] = [
    "edge.microsoft.com",
    "translate.volcengine.com",
    "webapi.laratranslate.com",
    "dict.youdao.com",
];
const LARA_CODES: [&str; CODES.len()] = [
    "", "zh-CN", "en-US", "ja-JP", "ko-KR", "de-DE", "fr-FR", "es-ES", "ru-RU", "tr-TR",
];

fn url(base: &str, params: &[(&str, &str)]) -> Url {
    let mut url = Url::parse(base).expect("translation endpoint");
    if !params.is_empty() {
        url.query_pairs_mut().extend_pairs(params.iter().copied());
    }
    url
}

fn index(code: &Value) -> usize {
    let code = code
        .as_str()
        .unwrap_or("")
        .split(['-', '_'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    CODES.iter().position(|&value| value == code).unwrap_or(0)
}

fn chinese(input: &str) -> bool {
    input
        .chars()
        .any(|ch| matches!(ch, '\u{3400}'..='\u{9fff}'))
}

fn youdao(result: &Value, text: &str, target: usize) -> Result<String, String> {
    let fits = |candidate: &str| chinese(candidate) == (target == 1);
    if let Some(output) = result["fanyi"]["tran"]
        .as_str()
        .filter(|s| fits(s) && !s.trim().is_empty())
    {
        return Ok(output.trim().to_owned());
    }
    if let Some(output) = result["web_trans"]["web-translation"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| {
            entry["key"]
                .as_str()
                .is_some_and(|key| key.trim().eq_ignore_ascii_case(text))
        })
        .flat_map(|entry| entry["trans"].as_array().into_iter().flatten())
        .filter_map(|entry| entry["value"].as_str())
        .find(|output| fits(output) && !output.trim().is_empty())
    {
        return Ok(output.trim().to_owned());
    }
    let dictionary = &result[if target == 1 { "ec" } else { "ce" }]["word"];
    let words = dictionary
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_else(|| std::slice::from_ref(dictionary));
    let lines: Vec<String> = words
        .iter()
        .flat_map(|word| word["trs"].as_array().into_iter().flatten())
        .flat_map(|entry| entry["tr"].as_array().into_iter().flatten())
        .filter_map(|entry| {
            let field = &entry["l"]["i"];
            let term = match field {
                Value::String(term) => term.to_owned(),
                Value::Array(parts) => parts
                    .iter()
                    .filter_map(|part| part.as_str().or_else(|| part["#text"].as_str()))
                    .collect(),
                _ => return None,
            };
            (fits(&term) && !term.trim().is_empty()).then(|| term.trim().to_owned())
        })
        .take(5)
        .collect();
    if lines.is_empty() {
        Err("有道网页词典未返回这段文字的中英译文。".into())
    } else {
        Ok(lines.join("\n"))
    }
}

pub fn translate(
    engine: usize,
    text: &str,
    source: usize,
    target: usize,
) -> Result<(String, usize), String> {
    let max = if engine == YOUDAO { 1500 } else { 8000 };
    if text.chars().count() > max {
        return Err(format!("此服务单次最多处理 {max} 个字符，请分段翻译。"));
    }
    let from = CODES[source];
    let to = CODES[target];
    let timeout = 12_000;
    match engine {
        EDGE => {
            let lang = |language: usize| {
                if language == 1 {
                    "zh-Hans"
                } else {
                    CODES[language]
                }
            };
            let address = url(
                "https://edge.microsoft.com/translate/translatetext",
                &[
                    ("from", lang(source)),
                    ("to", lang(target)),
                    ("isEnterpriseClient", "false"),
                ],
            );
            let response = request(address, JSON, Some(json!([text]).to_string()), timeout)?;
            Ok((
                value(&response[0]["translations"][0]["text"])?,
                index(&response[0]["detectedLanguage"]["language"]),
            ))
        }
        VOLC => {
            let mut body = json!({"target_language":to,"text":text});
            if source != 0 {
                body["source_language"] = json!(from);
            }
            let response = request(
                Url::parse("https://translate.volcengine.com/crx/translate/v1/").unwrap(),
                JSON,
                Some(body.to_string()),
                timeout,
            )?;
            if response["base_resp"]["status_code"] != 0 {
                return Err("火山翻译暂不可用或拒绝了当前语言组合。".into());
            }
            Ok((
                value(&response["translation"])?,
                index(&response["detected_language"]),
            ))
        }
        LARA => {
            let mut body = json!({"target":LARA_CODES[target],"q":text});
            if source != 0 {
                body["source"] = json!(LARA_CODES[source]);
            }
            let response = request(
                Url::parse("https://webapi.laratranslate.com/translate/segmented").unwrap(),
                &format!("{JSON}X-Lara-Client: Webapp\r\n"),
                Some(body.to_string()),
                timeout,
            )?;
            let content = &response["content"];
            if content["limit"]["overquota"].as_bool() == Some(true) {
                return Err("Lara 网页版当天的免费额度已用完。".into());
            }
            let translated = content["translations"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|segment| segment["translation"].as_str())
                .collect::<Vec<_>>()
                .join("\n");
            Ok((translated, index(&content["source_language"])))
        }
        YOUDAO => {
            let input = if source == 0 {
                if chinese(text) {
                    1
                } else {
                    2
                }
            } else {
                source
            };
            if !matches!((input, target), (1, 2) | (2, 1)) {
                return Err("有道网页词典支持中英互译，请选择简体中文或英语。".into());
            }
            let address = url(
                "https://dict.youdao.com/jsonapi_s",
                &[("q", text), ("le", "en"), ("t", "auto")],
            );
            let response = request(address, "", None, timeout)?;
            Ok((youdao(&response, text, target)?, input))
        }
        _ => Err("请选择翻译引擎。".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "contacts the public translation services using sample text"]
    fn free_public_endpoints() {
        let jobs: Vec<_> = (FIRST..=LAST)
            .map(|engine| {
                std::thread::spawn(move || {
                    let (output, _) = translate(engine, "Hello world", 0, 1)
                        .unwrap_or_else(|error| panic!("{}: {error}", HOSTS[engine - FIRST]));
                    assert!(
                        !output.trim().is_empty() && output != "Hello world",
                        "{} did not translate",
                        HOSTS[engine - FIRST]
                    );
                    eprintln!("{}: {}", HOSTS[engine - FIRST], output);
                })
            })
            .collect();
        let outcomes: Vec<_> = jobs.into_iter().map(|job| job.join()).collect();
        assert!(outcomes.into_iter().all(|outcome| outcome.is_ok()));
    }
}
