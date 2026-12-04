use once_cell::sync::Lazy;
use regex::Regex;
use std::time::{SystemTime, UNIX_EPOCH};
use url::Url;

pub static MANGADEX_UUID_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$").unwrap()
});

pub fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn clean_text(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn normalize_input_url(input: &str) -> String {
    let value = input.trim();
    if MANGADEX_UUID_RE.is_match(value) {
        return format!("https://mangadex.org/title/{value}");
    }
    if value.starts_with("mangadex.org/") {
        return format!("https://{value}");
    }
    value.to_string()
}

pub fn normalize_http_url(value: &str) -> Result<String, String> {
    let mut parsed =
        Url::parse(value).map_err(|_| "The source adapter returned an invalid URL.".to_string())?;
    if !matches!(parsed.scheme(), "http" | "https")
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return Err("Source URLs must use credential-free HTTP or HTTPS.".to_string());
    }
    parsed.set_fragment(None);
    let path = parsed.path().to_string();
    if path.len() > 1 && path.ends_with('/') {
        let trimmed = path.trim_end_matches('/');
        parsed.set_path(if trimmed.is_empty() { "/" } else { trimmed });
    }
    Ok(parsed.to_string())
}

pub fn normalize_chapter_url_identity(raw_url: &str) -> String {
    let Ok(mut parsed) = Url::parse(raw_url) else {
        return String::new();
    };
    parsed.set_fragment(None);
    if let Some(host) = parsed.host_str().map(|h| h.to_ascii_lowercase()) {
        let _ = parsed.set_host(Some(&host));
    }
    let path = parsed.path().to_string();
    if path.len() > 1 && path.ends_with('/') {
        let trimmed = path.trim_end_matches('/');
        parsed.set_path(if trimmed.is_empty() { "/" } else { trimmed });
    }
    parsed.to_string()
}

/// FNV-1a 32-bit hash formatted in base-36 (matches existing JS stableUrlHash for chapter IDs).
pub fn stable_url_hash(value: &str) -> String {
    let mut hash: u32 = 2_166_136_261;
    for unit in value.encode_utf16() {
        hash = (hash ^ (unit as u32)).wrapping_mul(16_777_619);
    }
    format_radix36(hash)
}

fn format_radix36(mut value: u32) -> String {
    if value == 0 {
        return "0".to_string();
    }
    const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut buf = Vec::new();
    while value > 0 {
        buf.push(DIGITS[(value % 36) as usize] as char);
        value /= 36;
    }
    buf.into_iter().rev().collect()
}

pub fn short_id(prefix: &str) -> String {
    let raw = uuid::Uuid::new_v4().simple().to_string();
    format!("{prefix}-{}-{}", now_millis(), &raw[..6])
}

pub fn parse_json_string_array(raw: Option<&str>) -> Vec<String> {
    let Some(text) = raw else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<String>>(text)
        .map(|items| {
            items
                .into_iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}
