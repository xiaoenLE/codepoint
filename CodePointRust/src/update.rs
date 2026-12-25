//! 检查 GitHub 上 CodePoint 的最新 Release。
//! 用 releases.atom 而不是 api.github.com，避免共享出口 IP 被匿名 API 限流（403）。
use url::Url;

const FEED: &str = "https://github.com/xiaoenLE/codepoint/releases.atom";
const FALLBACK_URL: &str = "https://github.com/xiaoenLE/codepoint/releases";

#[derive(Clone)]
pub struct Latest {
    pub tag: String,
    pub url: String,
    pub newer: bool,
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
    let Some(start) = xml.find("<entry>") else {
        return Err("GitHub 还没有发布版本".into());
    };
    let entry = &xml[start..];
    let entry = entry.split("</entry>").next().unwrap_or(entry);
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
    let url = match href.as_deref() {
        Some(link) if link.starts_with("https://") => link.to_owned(),
        Some(link) if link.starts_with('/') => format!("https://github.com{link}"),
        _ => FALLBACK_URL.to_owned(),
    };
    Ok(Latest {
        newer: newer(&tag, current),
        tag,
        url,
    })
}

pub fn fetch() -> Result<Latest, String> {
    let url = Url::parse(FEED).map_err(|error| error.to_string())?;
    let bytes = crate::translate::request_raw(
        url,
        "Accept: application/atom+xml, application/xml\r\nUser-Agent: CodePointRust\r\n",
        8_000,
    )
    .map_err(|error| format!("无法读取 GitHub 发布页：{error}"))?;
    parse_atom(&String::from_utf8_lossy(&bytes), current())
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(
            latest.url,
            "https://github.com/xiaoenLE/codepoint/releases/tag/v2.0.18"
        );
        let latest = parse_atom(feed, "2.0.18").unwrap();
        assert!(!latest.newer);
        assert!(parse_atom("<feed></feed>", "2.0.17").is_err());
    }

    #[test]
    #[ignore]
    fn fetches_latest_release_from_github() {
        let latest = fetch().expect("github latest release");
        assert!(latest.tag.starts_with('v'));
        assert!(latest.url.starts_with("https://"));
        println!(
            "latest = {} newer = {} url = {}",
            latest.tag, latest.newer, latest.url
        );
    }
}
