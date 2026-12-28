//! 检查 GitHub 上 CodePoint 的最新 Release。
//! 用 releases.atom 而不是 api.github.com，避免共享出口 IP 被匿名 API 限流（403）。
mod manifest;
mod progress;
pub use progress::Task;
use url::Url;

const FEED: &str = "https://github.com/xiaoenLE/codepoint/releases.atom";
const FALLBACK_URL: &str = "https://github.com/xiaoenLE/codepoint/releases";

#[derive(Clone)]
pub struct Latest {
    pub tag: String,
    pub newer: bool,
    pub mirror: bool,
}

impl Latest {
    pub fn show_badge(&self, ignored: &str) -> bool {
        self.newer && self.tag != ignored.trim()
    }
}

pub fn current() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

fn numbers(version: &str) -> Option<[u64; 4]> {
    let trimmed = version.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next().unwrap_or("").trim();
    if core.is_empty() {
        return None;
    }
    let mut parts = [0u64; 4];
    let mut count = 0;
    for (i, piece) in core.split('.').enumerate() {
        if i >= 4 {
            return None;
        }
        let digits: String = piece.chars().take_while(|c| c.is_ascii_digit()).collect();
        if digits.is_empty() {
            if i == 0 {
                return None;
            }
            break;
        }
        parts[i] = digits.parse().ok()?;
        count = i + 1;
    }
    (count > 0).then_some(parts)
}

pub fn newer(latest: &str, current: &str) -> bool {
    match (numbers(latest), numbers(current)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

fn attr(tag: &str, name: &str) -> Option<String> {
    let start = tag.find(&format!("{name}=\""))? + name.len() + 2;
    let rest = &tag[start..];
    rest.find('"').map(|end| rest[..end].to_owned())
}

fn normalize_tag(tag: &str) -> String {
    let tag = tag.trim().trim_end_matches('/');
    if tag.starts_with(['v', 'V']) {
        tag.to_owned()
    } else {
        format!("v{tag}")
    }
}

fn parse_atom(xml: &str, current: &str) -> Result<Latest, String> {
    xml.split("<entry>")
        .skip(1)
        .filter_map(|section| parse_entry(section.split_once("</entry>")?.0, current).ok())
        .filter(|entry| stable(&entry.tag).is_some())
        .max_by_key(|entry| numbers(&entry.tag))
        .ok_or_else(|| "GitHub 还没有发布稳定版本".into())
}

fn parse_entry(entry: &str, current: &str) -> Result<Latest, String> {
    let href = entry
        .find("<link")
        .map(|pos| &entry[pos..])
        .and_then(|link| attr(link, "href"));
    let id_tag = entry
        .find("<id>")
        .map(|pos| &entry[pos + 4..])
        .and_then(|rest| rest.split("</id>").next())
        .and_then(|id| id.rsplit('/').next())
        .map(str::trim)
        .filter(|tag| !tag.is_empty());
    let tag = href
        .as_deref()
        .and_then(|link| link.split("/releases/tag/").nth(1))
        .or(id_tag)
        .ok_or("GitHub 发布源里没有版本号")?;
    let tag = normalize_tag(tag);
    Ok(Latest {
        newer: newer(&tag, current),
        mirror: false,
        tag,
    })
}

const SOURCES: [(&str, &str); 3] = [
    ("GitHub", ""),
    ("镜像 gh-proxy.com", "https://gh-proxy.com/"),
    ("镜像 ghproxy.net", "https://ghproxy.net/"),
];

pub(crate) fn allowed_asset(url: &Url) -> bool {
    SOURCES.iter().any(|(_, prefix)| {
        url.as_str()
            .starts_with(&format!("{prefix}{FALLBACK_URL}/download/"))
    })
}

fn feed(prefix: &str) -> Result<Latest, String> {
    let url = Url::parse(&format!("{prefix}{FEED}")).map_err(|e| e.to_string())?;
    let bytes = crate::translate::request_raw(
        url,
        "Accept: application/atom+xml, application/xml\r\nUser-Agent: CodePointRust\r\n",
        6000,
    )?;
    let mut latest = parse_atom(&String::from_utf8_lossy(&bytes), current())?;
    latest.mirror = !prefix.is_empty();
    Ok(latest)
}
pub fn fetch(task: &Task) -> Result<Latest, String> {
    task.status("正在连接 GitHub，检查版本…")?;
    if let Ok(latest) = feed("") {
        return Ok(latest);
    }
    task.status("直连失败，正在连接镜像 gh-proxy.com…")?;
    feed(SOURCES[1].1).map_err(|e| format!("GitHub 和版本镜像都无法访问。请检查网络后重试。\n{e}"))
}

fn stable(tag: &str) -> Option<&str> {
    let v = tag.strip_prefix('v')?;
    if v.split('.').count() == 3
        && v.split('.').all(|s| {
            !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) && s.parse::<u16>().is_ok()
        })
    {
        Some(v)
    } else {
        None
    }
}

fn asset_name(version: &str, lite: bool, installed: bool) -> String {
    let edition = if lite { "-Lite" } else { "" };
    let kind = if installed { "Setup" } else { "Portable" };
    format!("CodePoint-{version}{edition}-{kind}-x64.exe")
}

fn digest(html: &str, name: &str) -> Option<String> {
    let expected = format!("Copy to clipboard digest for {name}");
    html.split("<clipboard-copy ").skip(1).find_map(|node| {
        let tag = node.split_once('>')?.0;
        if attr(tag, "aria-label")? != expected {
            return None;
        }
        let value = attr(tag, "value")?;
        let hash = value.strip_prefix("sha256:")?;
        (hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| hash.to_ascii_lowercase())
    })
}

fn sha256(bytes: &[u8]) -> Result<[u8; 32], String> {
    use windows_sys::{core::w, Win32::Security::Cryptography::CryptHashCertificate2};
    let mut hash = [0u8; 32];
    let mut size = 32;
    let ok = unsafe {
        CryptHashCertificate2(
            w!("SHA256"),
            0,
            std::ptr::null(),
            bytes.as_ptr(),
            bytes.len() as u32,
            hash.as_mut_ptr(),
            &mut size,
        )
    };
    if ok == 0 || size != 32 {
        return Err("无法计算 SHA-256".into());
    }
    Ok(hash)
}
fn verify(bytes: &[u8], expected: &str) -> Result<(), String> {
    let hash = sha256(bytes)?;
    if !bytes.starts_with(b"MZ")
        || hash.iter().map(|v| format!("{v:02x}")).collect::<String>() != expected
    {
        return Err("更新文件不完整或 SHA-256 校验不符，已停止安装。".into());
    }
    Ok(())
}

fn asset(tag: &str, name: &str, source: usize, task: &Task) -> Result<Vec<u8>, String> {
    let (label, prefix) = SOURCES[source];
    let url = Url::parse(&format!("{prefix}{FALLBACK_URL}/download/{tag}/{name}"))
        .map_err(|e| e.to_string())?;
    let action = if name.ends_with(".json") {
        "获取签名清单"
    } else {
        "下载安装包"
    };
    task.status(&format!("正在通过 {label} {action}…"))?;
    let mut prev = usize::MAX;
    crate::translate::release_binary(url, |n| {
        if n / 65536 != prev {
            prev = n / 65536;
            task.status(&format!(
                "{label}  ·  {action}  {:.2} MB",
                n as f64 / 1048576.0
            ))?;
        }
        Ok(())
    })
}

fn official_digest(tag: &str, name: &str) -> Result<String, String> {
    let assets =
        Url::parse(&format!("{FALLBACK_URL}/expanded_assets/{tag}")).map_err(|e| e.to_string())?;
    let page = crate::translate::request_raw(assets, "Accept-Language: en-US\r\n", 6500)?;
    digest(&String::from_utf8_lossy(&page), name).ok_or("缺少官方摘要".into())
}

fn download(latest: &Latest, name: &str, task: &Task) -> Result<(Vec<u8>, String), String> {
    let tag = &latest.tag;
    let version = stable(tag).ok_or("版本号无效")?;
    let first = usize::from(latest.mirror);
    let mut hash = None;
    if !latest.mirror {
        task.status("正在从 GitHub 获取文件校验信息…")?;
        hash = official_digest(tag, name).ok();
    }
    // A mirror never supplies its own trust root. Use the direct HTTPS digest
    // when available, otherwise require a release signed by the build key.
    if hash.is_none() {
        let manifest = format!("CodePoint-{version}-update.json");
        for source in first..SOURCES.len() {
            if let Ok(data) = asset(tag, &manifest, source, task) {
                hash = manifest::read(&data, tag, name);
                if hash.is_some() {
                    break;
                }
            }
        }
    }
    let hash = hash
        .ok_or_else(|| format!("无法验证 {name}。未获取到官方摘要或有效签名清单，已停止更新。"))?;
    let mut reason = String::new();
    for source in first..SOURCES.len() {
        match asset(tag, name, source, task) {
            Ok(bytes) => {
                task.status("正在校验安装包 SHA-256…")?;
                match verify(&bytes, &hash) {
                    Ok(()) => return Ok((bytes, hash)),
                    Err(e) => reason = e,
                }
            }
            Err(e) => reason = e,
        }
    }
    Err(format!("可用下载源均失败。请稍后重试。\n{reason}"))
}

pub fn install(latest: &Latest, task: &Task) -> Result<(), String> {
    let tag = &latest.tag;
    use base64::Engine;
    use std::{fs, io::Write, os::windows::process::CommandExt, process::Command, time::Duration};
    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
    let version = stable(tag)
        .filter(|_| newer(tag, current()))
        .ok_or("更新版本号无效")?;
    let target = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = target.parent().ok_or("找不到当前程序目录")?;
    let installed = target
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("CodePoint.exe"))
        && dir.join("unins000.exe").is_file();
    let name = asset_name(version, !cfg!(rapidocr_bundle), installed);
    let (bytes, hash) = download(latest, &name, task)?;
    task.applying()?;
    let pid = std::process::id();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let stage = dir.join(format!(".codepoint-{pid}-{stamp}"));
    fs::create_dir(&stage).map_err(|e| format!("更新目录不可写 · {e}"))?;
    let payload = stage.join("update.exe");
    let ready = stage.join("ready");
    let result = (|| -> Result<(), String> {
        let mut file = fs::File::create_new(&payload).map_err(|e| e.to_string())?;
        file.write_all(&bytes)
            .and_then(|()| file.sync_all())
            .map_err(|e| e.to_string())?;
        drop(file);
        drop(bytes);
        let args: Vec<String> = std::env::args().collect();
        let mut restart = String::new();
        if let Some(config) = args.windows(2).find(|a| a[0] == "--config").map(|a| &a[1]) {
            let config = std::path::absolute(config).map_err(|e| e.to_string())?;
            restart = format!("--config \"{}\" ", config.display());
        }
        if args
            .iter()
            .any(|s| s == "--minimized" || s == "--autostart")
        {
            restart.push_str("--minimized");
        }
        let system = std::env::var_os("SystemRoot").ok_or("找不到 Windows 目录")?;
        let ps = std::path::PathBuf::from(system)
            .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        let script = include_str!("apply_update.ps1")
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        let mut helper = Command::new(ps)
            .args(["-NoProfile", "-NonInteractive", "-EncodedCommand"])
            .arg(base64::engine::general_purpose::STANDARD.encode(script))
            .env("CP_ARGS", restart)
            .env("CP_PID", pid.to_string())
            .env("CP_TARGET", &target)
            .env("CP_STAGE", &stage)
            .env("CP_SHA256", hash)
            .env("CP_VERSION", version)
            .env("CP_SETUP", if installed { "1" } else { "0" })
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("无法启动更新程序 · {e}"))?;
        for _ in 0..400 {
            if helper.try_wait().map_err(|e| e.to_string())?.is_some() {
                return Err("更新包版本、自检或更新环境检查失败，已保留当前版本。".into());
            }
            if ready.is_file() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = helper.kill();
        let _ = helper.wait();
        Err("等待更新程序超时。".into())
    })();
    if result.is_err() {
        let _ = fs::remove_file(payload);
        let _ = fs::remove_file(ready);
        let _ = fs::remove_dir(stage);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matches_exact_release_channel_and_skips_previews() {
        assert_eq!(
            asset_name("2.1.0", true, true),
            "CodePoint-2.1.0-Lite-Setup-x64.exe"
        );
        assert_eq!(
            asset_name("2.1.0", false, false),
            "CodePoint-2.1.0-Portable-x64.exe"
        );
        assert_eq!(
            asset_name("2.1.0", true, false),
            "CodePoint-2.1.0-Lite-Portable-x64.exe"
        );
        assert_eq!(
            asset_name("2.1.0", false, true),
            "CodePoint-2.1.0-Setup-x64.exe"
        );
        for bad in [
            "v3.0.0-rc1",
            "v3.0.0/a",
            "v3.0.0?",
            "v3.0",
            "v3.0.0.5",
            "v3.0.0%00",
        ] {
            assert_eq!(stable(bad), None);
        }
        let latest = parse_atom(
            "<entry><id>repo/v4.0.0-rc1</id></entry><entry><id>repo/v3.0.0</id></entry>",
            "2.0.0",
        )
        .unwrap();
        assert_eq!(latest.tag, "v3.0.0");
    }

    #[test]
    fn badge_only_for_newer_non_ignored_releases() {
        let feed = "<entry><id>repo/v2.1.4</id></entry>";
        let latest = parse_atom(feed, "2.1.3").unwrap();
        assert!(latest.show_badge(""));
        assert!(latest.show_badge("v2.1.2"));
        assert!(!latest.show_badge(" v2.1.4 "));
        assert!(!parse_atom(feed, "2.1.4").unwrap().show_badge(""));
        assert!(!parse_atom(feed, "2.2.0").unwrap().show_badge(""));
    }

    #[test]
    fn rejects_incomplete_or_wrong_assets() {
        let expected = "36250ca6ac2478e6e8c96f8ce070914615f88cde17e426f2b24d8c6dcb9f1efe";
        let page = format!(
            r#"<clipboard-copy aria-label="Copy to clipboard digest for a.exe" value="sha256:{expected}">"#
        );
        assert_eq!(digest(&page, "a.exe").as_deref(), Some(expected));
        assert!(digest(&page, "b.exe").is_none());
        assert!(digest(&page.replace(expected, "bad"), "a.exe").is_none());
        verify(b"MZ1234", expected).unwrap();
        assert!(verify(b"MZ12", expected).is_err());
        assert!(verify(b"MZ1235", expected).is_err());
        assert!(crate::translate::release_binary(
            Url::parse("https://example.org/download").unwrap(),
            |_| Ok(())
        )
        .is_err());
    }

    #[test]
    #[ignore = "Downloads a real public release for hash verification only"]
    fn verifies_published_asset_without_running_it() {
        let name = asset_name("2.0.19", false, false);
        let latest = Latest {
            tag: "v2.0.19".into(),
            mirror: false,
            newer: false,
        };
        let (payload, _) = download(&latest, &name, &Task::new(true)).unwrap();
        assert!(payload.len() > 100_000);
    }

    #[test]
    #[ignore = "Check release mirror feed and binary against GitHub"]
    fn verifies_release_mirror() {
        let latest = feed(SOURCES[1].1).expect("mirror Atom");
        assert!(latest.mirror);
        let name = asset_name("2.0.19", false, false);
        let expected = official_digest("v2.0.19", &name).unwrap();
        let task = Task::new(true);
        let payload = asset("v2.0.19", &name, 1, &task).unwrap();
        verify(&payload, &expected).unwrap();
    }

    #[test]
    fn compares_release_versions_numerically() {
        assert!(newer("v2.0.18", "2.0.17"));
        assert!(newer("2.0.10", "2.0.9"));
        assert!(newer("v2.1", "2.0.17"));
        assert!(!newer("v2.0.17", "2.0.17"));
        assert!(!newer("v2.0.16", "2.0.17"));
        assert!(!newer("not-a-version", "2.0.17"));
    }

    #[test]
    fn parses_latest_entry_from_releases_atom() {
        let feed = r#"<?xml version="1.0"?><feed>
<entry>
  <id>tag:github.com,2008:Repository/1/v2.0.18</id>
  <link rel="alternate" type="text/html" href="https://github.com/xiaoenLE/codepoint/releases/tag/v2.0.18"/>
  <title>v2.0.18</title>
</entry>
<entry>
  <id>tag:github.com,2008:Repository/1/v2.0.17</id>
  <link rel="alternate" type="text/html" href="https://github.com/xiaoenLE/codepoint/releases/tag/v2.0.17"/>
  <title>v2.0.17</title>
</entry>
</feed>"#;
        let latest = parse_atom(feed, "2.0.17").unwrap();
        assert!(latest.newer);
        assert_eq!(latest.tag, "v2.0.18");
        assert_eq!(stable(&latest.tag), Some("2.0.18"));
        let latest = parse_atom(feed, "2.0.18").unwrap();
        assert!(!latest.newer);
        assert!(parse_atom("<feed></feed>", "2.0.17").is_err());
    }

    #[test]
    #[ignore]
    fn fetches_latest_release_from_github() {
        let latest = fetch(&Task::new(false)).expect("github latest release");
        assert!(latest.tag.starts_with('v'));
        assert!(stable(&latest.tag).is_some());
    }
}
