"""截图和划词翻译只接收文本，每次只访问选定的引擎。"""

from __future__ import annotations

import html
import json
import re
from urllib import parse, request
from urllib.error import HTTPError

from .ai_provider import (AiConfigurationError, AiOutputIncomplete, OpenAiCompleter,
                          create_completer)

AI = "AI 翻译"
FREE = "MyMemory（免费）"
LIBRE = "LibreTranslate"
BAIDU = "百度翻译 API"
MICROSOFT = "微软翻译"
COMPARE = "百度 + 微软"
ENGINES = {"ai": AI, "baidu": BAIDU, "microsoft": MICROSOFT, "compare": COMPARE,
           "free": FREE, "libre": LIBRE}
LANGUAGES = {"简体中文": "zh", "英语": "en", "日语": "ja", "韩语": "ko",
             "德语": "de", "法语": "fr", "西班牙语": "es", "俄语": "ru", "土耳其语": "tr"}


class TranslationError(ValueError):
    pass


def target_for(text):
    if re.search(r"[\u3040-\u30ff\uac00-\ud7af]", text):
        return "简体中文"
    return "英语" if len(re.findall(r"[\u3400-\u9fff]", text)) > len(text.strip()) / 3 else "简体中文"


def providers(engine):
    return (BAIDU, MICROSOFT) if engine == COMPARE else (engine,)


def destination(settings, engine):
    if engine == MICROSOFT:
        return "api.cognitive.microsofttranslator.com"
    if engine == COMPARE:
        return "百度与微软两家翻译服务"
    if engine == BAIDU:
        return "fanyi-api.baidu.com"
    if engine == FREE:
        return "api.mymemory.translated.net"
    address = settings.ai_base_url if engine == AI else settings.libretranslate_url
    try:
        return parse.urlsplit(address).hostname or "地址未配置"
    except ValueError:
        return "地址无效"


def _microsoft(text, target, settings, source, detected):
    key = settings.microsoft_key.strip()
    region = settings.microsoft_region.strip().lower()
    if not key:
        raise TranslationError("请在「截图与翻译」中填写 Azure Translator 密钥。")
    if region and not re.fullmatch("[a-z0-9-]+", region):
        raise TranslationError("Azure 区域格式无效，例如 eastasia。")
    def code(lang):
        return "zh-Hans" if lang == "zh" else lang
    params = {"api-version": "3.0", "to": code(target)}
    if source:
        params["from"] = code(source)
    url = "https://api.cognitive.microsofttranslator.com/translate?" + parse.urlencode(params)
    req = request.Request(url, data=json.dumps([{"Text": text}], ensure_ascii=False).encode("utf-8"),
                          headers={"Content-Type": "application/json; charset=UTF-8"})
    req.add_unredirected_header("Ocp-Apim-Subscription-Key", key)
    if region and region != "global":
        req.add_unredirected_header("Ocp-Apim-Subscription-Region", region)
    try:
        with request.urlopen(req, timeout=15) as response:
            payload = json.load(response)
    except HTTPError as exc:
        if exc.code in (401, 403):
            raise TranslationError("请检查微软密钥、Azure 区域和服务额度。") from exc
        raise
    if not isinstance(payload, list) or not payload or not payload[0].get("translations"):
        raise TranslationError("微软翻译未返回有效译文。")
    lang = payload[0].get("detectedLanguage", {}).get("language")
    if detected and lang:
        detected("zh" if lang.startswith("zh") else lang)
    return payload[0]["translations"][0]["text"]


def _baidu(text, target, settings, source, detected):
    import hashlib
    import secrets

    appid = settings.baidu_appid.strip()
    secret = settings.baidu_secret_key.strip()
    if not appid or not secret:
        raise TranslationError("请在「截图与翻译」选择百度翻译 API，填写 APP ID 和密钥。")
    if len(text.encode("utf-8")) > 6000:
        raise TranslationError("原文超过 6000 字节，请分段翻译。")
    codes = {"ja": "jp", "ko": "kor", "fr": "fra", "es": "spa"}
    salt = str(secrets.randbelow(2**31))
    signature = hashlib.md5((appid + text + salt + secret).encode("utf-8")).hexdigest()
    fields = {"appid": appid, "q": text, "from": codes.get(source, source or "auto"),
              "to": codes.get(target, target),
              "salt": salt, "sign": signature}
    req = request.Request("https://fanyi-api.baidu.com/api/trans/vip/translate",
                          data=parse.urlencode(fields).encode("ascii"),
                          headers={"Content-Type": "application/x-www-form-urlencoded"})
    with request.urlopen(req, timeout=15) as response:
        data = json.load(response)
    if data.get("error_code"):
        code = str(data["error_code"])
        errors = {
            "52001": "请求超时，请稍后重试。",
            "52003": "请检查 APP ID 并确认已开通通用文本翻译。",
            "54001": "签名验证失败，请核对 APP ID 和密钥。",
            "54003": "请求过于频繁，请稍后重试。",
            "54004": "账户余额不足，请检查百度翻译额度。",
            "54005": "长文本请求过于频繁，请稍后重试。",
            "58001": "不支持此语言组合，请更换目标语言。",
            "58002": "服务已关闭，请检查百度翻译账户。",
            "90107": "认证未通过，请检查百度翻译开发者认证。",
        }
        detail = errors.get(code, "请检查百度翻译服务配置。")
        raise TranslationError(f"百度翻译 {code} · {detail}" if code.isdecimal() else detail)
    if detected and data.get("from"):
        lang = data["from"]
        detected({v: k for k, v in codes.items()}.get(lang, lang))
    rows = data["trans_result"]
    if not isinstance(rows, list):
        raise TranslationError("百度翻译未返回有效译文。")
    return "\n".join(row["dst"] for row in rows)


def _public(text, target):
    if len(text.encode("utf-8")) > 500:
        raise TranslationError("免费接口单次限 500 字节，请缩短原文或切换引擎。")
    source = "zh-CN" if re.search(r"[\u3400-\u9fff]", text) else "en"
    if re.search(r"[\u3040-\u30ff]", text):
        source = "ja"
    if re.search(r"[\uac00-\ud7af]", text):
        source = "ko"
    target = "zh-CN" if target == "zh" else target
    if source == target:
        raise TranslationError("检测到原文与目标语言相同，请更换目标语言或使用 AI 翻译。")
    query = parse.urlencode({"q": text, "langpair": f"{source}|{target}"})
    with request.urlopen("https://api.mymemory.translated.net/get?" + query, timeout=12) as response:
        data = json.load(response)
    if str(data.get("responseStatus")) != "200" or data.get("quotaFinished"):
        raise TranslationError("免费接口额度不足或不支持此语言，请换用其他引擎。")
    return html.unescape(data["responseData"]["translatedText"])


def _libre(text, target, address):
    url = address.strip().rstrip("/")
    parts = parse.urlsplit(url)
    if parts.scheme not in ("http", "https") or not parts.hostname or parts.query or parts.fragment:
        raise TranslationError("请在「截图与翻译」中填写 LibreTranslate 服务地址。")
    body = {"q": text, "source": "auto", "target": target, "format": "text"}
    req = request.Request(url if url.endswith("/translate") else url + "/translate",
                          data=json.dumps(body).encode(), headers={"Content-Type": "application/json"})
    with request.urlopen(req, timeout=25) as response:
        return json.load(response)["translatedText"]


def translate(text, target, engine, settings, *, source=None, detected=None):
    text = text.strip()
    if not text or target not in LANGUAGES:
        raise TranslationError("请先输入原文并选择目标语言。")
    try:
        if engine == AI:
            provider = create_completer(settings)
            if not isinstance(provider, OpenAiCompleter):
                raise TranslationError("请在「AI 补全」中选择真实的 AI 服务并填写模型。")
            result = provider.translate(text, target)
        elif engine == BAIDU:
            result = _baidu(text, LANGUAGES[target], settings, LANGUAGES.get(source), detected)
        elif engine == MICROSOFT:
            result = _microsoft(text, LANGUAGES[target], settings, LANGUAGES.get(source), detected)
        elif engine == LIBRE:
            result = _libre(text, LANGUAGES[target], settings.libretranslate_url)
        elif engine == FREE:
            result = _public(text, LANGUAGES[target])
        else:
            raise TranslationError("请选择翻译引擎。")
        if not isinstance(result, str) or not result.strip():
            raise TranslationError("没有收到译文，请重试。")
        return result.strip()
    except TranslationError:
        raise
    except AiConfigurationError as exc:
        raise TranslationError("请检查「AI 补全」中的 AI 服务地址和模型。") from exc
    except AiOutputIncomplete as exc:
        raise TranslationError("译文太长，请分段翻译。") from exc
    except HTTPError as exc:
        msg = "请求受限，请稍后重试或更换引擎。" if exc.code == 429 else "请检查翻译服务配置。"
        raise TranslationError(f"HTTP {exc.code} · {msg}") from exc
    except (OSError, ValueError, KeyError, TypeError, AttributeError, IndexError) as exc:
        raise TranslationError("无法连接翻译服务或响应无效，请检查网络与服务设置。") from exc
