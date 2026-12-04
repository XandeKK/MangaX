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

static ASURA_ROTATING_HASH_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)-[0-9a-f]{8}$").unwrap());
static ASURA_CHAPTER_PATH_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)^/comics/([a-z\d-]+)/chapter/([a-z\d.-]+)/?$").unwrap());

/// Strip Asura Scans' rotating 8-character hex hash suffix (e.g. `-ab39de10`) from a comic slug.
pub fn strip_asura_rotating_hash(slug: &str) -> String {
    let trimmed = slug.trim().to_ascii_lowercase();
    let stripped = ASURA_ROTATING_HASH_RE.replace(&trimmed, "");
    if stripped.is_empty() {
        trimmed
    } else {
        stripped.into_owned()
    }
}

/// Format a numeric chapter number canonically (`177.0` -> `"177"`, `44.5` -> `"44.5"`).
pub fn format_canonical_chapter_number(num: f64) -> String {
    if !num.is_finite() {
        return String::new();
    }
    let normalized = if num == 0.0 { 0.0 } else { num };
    if normalized.fract() == 0.0 {
        format!("{}", normalized as i64)
    } else {
        let s = format!("{normalized}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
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
    // Sort query parameters deterministically so equivalent query strings normalize identically.
    if parsed.query().is_some() {
        let mut pairs: Vec<(String, String)> = parsed
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        pairs.sort();
        let mut qp = parsed.query_pairs_mut();
        qp.clear();
        for (k, v) in pairs {
            qp.append_pair(&k, &v);
        }
    }
    parsed.to_string()
}

/// Compute a stable, storage-level canonical key for a chapter within `(manga_id, source_id)`.
///
/// - For Asura Scans, ignores the rotating 8-hex slug hash and URL changes by keying on the
///   normalized numeric chapter number (or canonical hash-free slug + chapter segment for specials).
/// - For sources that emit non-URL stable IDs (e.g. MangaDex chapter UUIDs), uses that ID.
/// - For URL-identified sources (e.g. Demonic Scans, Arena Scans), uses the normalized chapter URL.
pub fn canonical_chapter_key(
    source_type: Option<&str>,
    adapter_chapter_id: Option<&str>,
    chapter_url: &str,
    chapter_number: Option<f64>,
) -> String {
    let parsed_url = Url::parse(chapter_url).ok();
    let is_asura = source_type
        .map(|s| s.eq_ignore_ascii_case("asura-scans"))
        .unwrap_or(false)
        || parsed_url
            .as_ref()
            .and_then(|u| u.host_str())
            .map(|h| {
                let low = h.to_ascii_lowercase();
                low == "asurascans.com"
                    || low.ends_with(".asurascans.com")
                    || low == "asuracomic.net"
                    || low.ends_with(".asuracomic.net")
            })
            .unwrap_or(false);

    if is_asura {
        let url_parts = parsed_url
            .as_ref()
            .and_then(|u| ASURA_CHAPTER_PATH_RE.captures(u.path()))
            .and_then(|caps| {
                Some((
                    caps.get(1)?.as_str().to_string(),
                    caps.get(2)?.as_str().to_ascii_lowercase(),
                ))
            });

        let resolved_num = chapter_number.or_else(|| {
            url_parts
                .as_ref()
                .and_then(|(_, ch)| ch.parse::<f64>().ok())
                .filter(|n| n.is_finite())
        });

        if let Some(num) = resolved_num {
            return format!("asura:ch:{}", format_canonical_chapter_number(num));
        }

        if let Some((slug, ch_seg)) = url_parts {
            let base_slug = strip_asura_rotating_hash(&slug);
            return format!("asura:{base_slug}:ch:{ch_seg}");
        }
    }

    let normalized_url = normalize_chapter_url_identity(chapter_url);
    if !normalized_url.is_empty() {
        return normalized_url;
    }

    if let Some(id) = adapter_chapter_id.map(str::trim).filter(|s| !s.is_empty()) {
        return id.to_ascii_lowercase();
    }

    if let Some(num) = chapter_number {
        return format!("num:{}", format_canonical_chapter_number(num));
    }

    chapter_url.trim().to_ascii_lowercase()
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
