use crate::models::{ChapterMetadata, ChapterPagesResult, MangaMetadata, PageImage};
use crate::services::safe_http::{safe_fetch, SafeFetchOptions};
use crate::services::sources::types::MangaSource;
use crate::utils::clean_text;
use async_trait::async_trait;
use once_cell::sync::Lazy;
use regex::Regex;
use scraper::{ElementRef, Html, Node, Selector};
use std::collections::{HashMap, HashSet};
use url::Url;

use crate::services::security::BLOCKED_AD_DOMAINS;

const SOURCE_HOST: &str = "demonicscans.org";
const KNOWN_IMAGE_BASE_DOMAINS: &[&str] = &[
    "demoniclibs.com",
    "librarydm.com",
    "readermc.org",
    SOURCE_HOST,
];
const COVER_BASE_DOMAINS: &[&str] = &[
    SOURCE_HOST,
    "readermc.org",
    "demoniclibs.com",
    "librarydm.com",
];
const NON_READER_HOSTS: &[&str] = &[
    "upload.wikimedia.org",
    "wikimedia.org",
    "flaticon.com",
    "gravatar.com",
    "paypal.com",
    "paypalobjects.com",
    "discord.com",
    "discordapp.com",
    "patreon.com",
    "ko-fi.com",
    "buymeacoffee.com",
    "facebook.com",
    "twitter.com",
    "x.com",
    "instagram.com",
];
const USER_AGENT: &str = "Mozilla/5.0 (Linux; Android 14; Mobile) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Mobile Safari/537.36 MangaX/1.0";

static CHAPTER_NUM_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\b(?:chapter|ch\.?)[\s#-]*(\d+(?:\.\d+)?)").unwrap());
static ISO_DATE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^\d{4}-\d{2}-\d{2}$").unwrap());
static RELATIVE_DATE_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?i)^(?:today|yesterday|last\s+(?:week|month|year)|\d+\s+(?:seconds?|minutes?|hours?|days?|weeks?|months?|years?)\s+ago)$",
    )
    .unwrap()
});
static PLACEHOLDER_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)^(?:updating|unknown|n/?a|none)$").unwrap());
static SLUG_CHAPTER_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)/title/([^/]+)/chapter/([^/]+)").unwrap());
static CHAPTER_PATH_TOKEN_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)/chapter/([^/]+)").unwrap());
static EXTERNAL_ID_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^[a-z\d_-]+$").unwrap());
static CHAPTER_COUNT_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)(\d+)\s+chapters?\b").unwrap());
static PAGE_FILENAME_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)^(?:page[_-]?|p[_-]?|img[_-]?)?\d{1,4}(?:[_-]\d{1,3})?\.(?:jpe?g|png|webp|avif|gif)$")
        .unwrap()
});
static IMAGE_EXT_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\.(?:jpe?g|png|webp|avif|gif)(?:$|\?)").unwrap());
static CSS_DIM_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)(?:^|;)\s*(width|height)\s*:\s*(\d+(?:\.\d+)?)px").unwrap());

fn host_matches_domain(host: &str, domain: &str) -> bool {
    host == domain || host.ends_with(&format!(".{domain}"))
}

fn is_known_image_host(host: &str) -> bool {
    KNOWN_IMAGE_BASE_DOMAINS
        .iter()
        .any(|domain| host_matches_domain(host, domain))
}

fn is_blocked_or_non_reader_host(host: &str) -> bool {
    BLOCKED_AD_DOMAINS
        .iter()
        .any(|blocked| host_matches_domain(host, blocked))
        || NON_READER_HOSTS
            .iter()
            .any(|non_reader| host_matches_domain(host, non_reader))
}

fn resolve_http_url(raw_value: &str, base_url: &str) -> Option<Url> {
    let trimmed = raw_value.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('#')
        || trimmed.starts_with("data:")
        || trimmed.starts_with("javascript:")
        || trimmed.starts_with("blob:")
    {
        return None;
    }
    let base = Url::parse(base_url).ok()?;
    let mut url = base.join(trimmed).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    url.set_fragment(None);
    Some(url)
}

fn allowed_absolute_url(raw_value: &str, base_url: &str, allowed_domains: &[&str]) -> Option<String> {
    let url = resolve_http_url(raw_value, base_url)?;
    let host = url.host_str()?.to_ascii_lowercase();
    if !allowed_domains
        .iter()
        .any(|allowed| host_matches_domain(&host, allowed))
    {
        return None;
    }
    Some(url.to_string())
}

fn extract_image_raw_url<'a>(el: &'a scraper::node::Element) -> Option<&'a str> {
    for attr in [
        "data-src",
        "data-lazy-src",
        "data-original",
        "data-url",
        "data-img",
        "data-cfsrc",
        "src",
    ] {
        if let Some(val) = el.attr(attr).map(str::trim).filter(|v| !v.is_empty()) {
            if !val.starts_with("data:") && !val.starts_with('#') {
                return Some(val);
            }
        }
    }
    first_srcset_url(el.attr("data-srcset")).or_else(|| first_srcset_url(el.attr("srcset")))
}

fn is_small_ui_image(el: &scraper::node::Element) -> bool {
    for attr in ["width", "height"] {
        if let Some(raw) = el.attr(attr) {
            if let Ok(px) = raw.trim().trim_end_matches("px").parse::<f64>() {
                if px > 0.0 && px <= 120.0 {
                    return true;
                }
            }
        }
    }
    if let Some(style) = el.attr("style") {
        for cap in CSS_DIM_RE.captures_iter(style) {
            if let Some(val) = cap.get(2).and_then(|m| m.as_str().parse::<f64>().ok()) {
                if val > 0.0 && val <= 120.0 {
                    return true;
                }
            }
        }
    }
    false
}

fn is_inside_excluded_ancestor(el: ElementRef<'_>) -> bool {
    for ancestor in el.ancestors() {
        let Some(anc_el) = ElementRef::wrap(ancestor) else {
            continue;
        };
        let tag = anc_el.value().name();
        if matches!(tag, "header" | "nav" | "footer" | "aside") {
            return true;
        }
        let classes = anc_el.value().attr("class").unwrap_or("").to_ascii_lowercase();
        if classes.contains("payment")
            || classes.contains("navbar")
            || classes.contains("footer")
            || classes.contains("sidebar")
            || classes.contains("comment")
            || classes.contains("recommend")
            || classes.contains("related")
        {
            return true;
        }
        if tag == "a" {
            let href = anc_el.value().attr("href").unwrap_or("").to_ascii_lowercase();
            if href.contains("premium")
                || href.contains("paypal")
                || href.contains("noads")
                || href.contains("discord")
                || href.contains("patreon")
                || href.contains("ko-fi")
            {
                return true;
            }
        }
    }
    false
}

fn is_non_reader_asset_url(url: &Url, alt: &str) -> bool {
    let host = url.host_str().unwrap_or("").to_ascii_lowercase();
    if host.is_empty() || is_blocked_or_non_reader_host(&host) {
        return true;
    }

    let decoded_path = urlencoding::decode(url.path())
        .map(|c| c.into_owned())
        .unwrap_or_else(|_| url.path().to_string())
        .to_ascii_lowercase();

    if decoded_path.ends_with(".svg") || decoded_path.ends_with(".ico") {
        return true;
    }

    // Site UI / promo / ad assets hosted under demonicscans.org/img/...
    if host_matches_domain(&host, SOURCE_HOST)
        && (decoded_path.starts_with("/img/") || decoded_path.starts_with("/images/"))
    {
        return true;
    }

    let banned_path_tokens = [
        "free_ads",
        "no-ads",
        "noads",
        "demon-logo",
        "demon-title",
        "/logo",
        "favicon",
        "paypal",
        "credit-card",
        "discord",
        "patreon",
        "ko-fi",
        "kofi",
        "donate",
        "sponsor",
        "banner",
        "/ads/",
        "/ad/",
        "advert",
        "avatar",
        "/icons/",
        "/icon/",
        "emoji",
        "spinner",
        "loader",
        "loading.",
        "placeholder",
        "thumbnail",
        "/thumb/",
    ];
    if banned_path_tokens.iter().any(|tok| decoded_path.contains(tok)) {
        return true;
    }

    let alt_lower = alt.to_ascii_lowercase();
    if alt_lower.contains("paypal")
        || alt_lower.contains("credit card")
        || alt_lower.contains("discord")
        || alt_lower.contains("patreon")
        || alt_lower.contains("logo")
        || alt_lower.contains("advertisement")
    {
        return true;
    }

    false
}

fn url_matches_chapter_token(url: &Url, chapter_token: &str) -> bool {
    let token = chapter_token.trim().to_ascii_lowercase();
    if token.is_empty() {
        return false;
    }
    let token_dot = format!("{token}.");
    let token_num = token.parse::<f64>().ok();

    for seg in url.path().split('/').filter(|s| !s.is_empty()) {
        let decoded = urlencoding::decode(seg)
            .map(|c| c.into_owned())
            .unwrap_or_else(|_| seg.to_string())
            .to_ascii_lowercase();
        let trimmed = decoded.trim();
        if trimmed == token || trimmed == token_dot {
            return true;
        }
        if let Some(target_num) = token_num {
            let stripped = trimmed.trim_end_matches('.');
            if let Ok(seg_num) = stripped.parse::<f64>() {
                if (seg_num - target_num).abs() < f64::EPSILON {
                    return true;
                }
            }
            if let Some(parsed_ch) = parse_number(trimmed) {
                if (parsed_ch - target_num).abs() < f64::EPSILON {
                    return true;
                }
            }
        }
    }
    false
}

fn has_page_like_filename(url: &Url) -> bool {
    let filename = url
        .path_segments()
        .and_then(|mut s| s.next_back())
        .unwrap_or("");
    let decoded = urlencoding::decode(filename)
        .map(|c| c.into_owned())
        .unwrap_or_else(|_| filename.to_string());
    PAGE_FILENAME_RE.is_match(decoded.trim())
}

fn normalize_chapter_url(raw_value: &str, base_url: &str) -> Option<String> {
    let resolved = allowed_absolute_url(raw_value, base_url, &[SOURCE_HOST])?;
    let mut url = Url::parse(&resolved).ok()?;
    if !url.path().ends_with("/chaptered.php") {
        return None;
    }
    let mut pairs: Vec<(String, String)> = url
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    let has_chapter = pairs
        .iter()
        .any(|(k, v)| k == "chapter" && !v.is_empty());
    let has_manga = pairs.iter().any(|(k, v)| k == "manga" && !v.is_empty());
    if !has_chapter || !has_manga {
        return None;
    }
    pairs.sort_by(|a, b| a.0.cmp(&b.0));
    {
        let mut qp = url.query_pairs_mut();
        qp.clear();
        for (k, v) in pairs {
            qp.append_pair(&k, &v);
        }
    }
    Some(url.to_string())
}

fn chapter_identity(url: &str) -> Option<(String, String)> {
    let parsed = Url::parse(url).ok()?;
    let mut query_manga = None;
    let mut query_chapter = None;
    for (k, v) in parsed.query_pairs() {
        if k == "manga" && !v.is_empty() {
            query_manga = Some(v.into_owned());
        } else if k == "chapter" && !v.is_empty() {
            query_chapter = Some(v.into_owned());
        }
    }
    if let (Some(m), Some(c)) = (query_manga, query_chapter) {
        return Some((m, c));
    }
    SLUG_CHAPTER_RE
        .captures(parsed.path())
        .and_then(|c| Some((c.get(1)?.as_str().to_string(), c.get(2)?.as_str().to_string())))
}

fn parse_number(text: &str) -> Option<f64> {
    CHAPTER_NUM_RE
        .captures(text)
        .and_then(|c| c.get(1))
        .and_then(|m| m.as_str().parse::<f64>().ok())
        .filter(|n| n.is_finite())
}

fn is_date_or_relative_date(text: &str) -> bool {
    ISO_DATE_RE.is_match(text) || RELATIVE_DATE_RE.is_match(text)
}

fn has_element_children(el: ElementRef<'_>) -> bool {
    el.children().any(|child| matches!(child.value(), Node::Element(_)))
}

fn collect_text_excluding_leaf_dates(el: ElementRef<'_>, out: &mut String) {
    for child in el.children() {
        match child.value() {
            Node::Text(t) => {
                out.push_str(t);
            }
            Node::Element(_) => {
                if let Some(child_el) = ElementRef::wrap(child) {
                    if !has_element_children(child_el) {
                        let text = clean_text(&child_el.text().collect::<String>());
                        if is_date_or_relative_date(&text) {
                            continue;
                        }
                    }
                    collect_text_excluding_leaf_dates(child_el, out);
                    out.push(' ');
                }
            }
            _ => {}
        }
    }
}

fn chapter_title(entry: ElementRef<'_>) -> (String, Option<String>) {
    let all_sel = Selector::parse("*").unwrap();
    let dates: Vec<String> = entry
        .select(&all_sel)
        .map(|node| clean_text(&node.text().collect::<String>()))
        .filter(|text| is_date_or_relative_date(text))
        .collect();

    let mut buf = String::new();
    collect_text_excluding_leaf_dates(entry, &mut buf);
    let title = clean_text(&buf);
    let iso_date = dates.into_iter().find(|v| ISO_DATE_RE.is_match(v));
    (title, iso_date)
}

fn status_from_text(text: &str) -> Option<String> {
    let normalized = text.to_ascii_lowercase();
    if normalized.contains("ongoing") {
        Some("ongoing".to_string())
    } else if normalized.contains("completed") || normalized.contains("complete") {
        Some("completed".to_string())
    } else if normalized.contains("hiatus") {
        Some("hiatus".to_string())
    } else {
        None
    }
}

fn useful_metadata(text: Option<&str>) -> Option<String> {
    let value = clean_text(text.unwrap_or(""));
    if value.is_empty() || PLACEHOLDER_RE.is_match(&value) {
        None
    } else {
        Some(value)
    }
}

fn external_manga_id(doc: &Html) -> Option<String> {
    let sel = Selector::parse(r#"#read-first, a[href*="manga="]"#).unwrap();
    let base = Url::parse(&format!("https://{SOURCE_HOST}")).ok()?;
    for el in doc.select(&sel) {
        let Some(href) = el.value().attr("href") else {
            continue;
        };
        let Ok(url) = base.join(href) else {
            continue;
        };
        if let Some((_, val)) = url.query_pairs().find(|(k, _)| k == "manga") {
            let v = val.into_owned();
            if EXTERNAL_ID_RE.is_match(&v) {
                return Some(v);
            }
        }
    }
    None
}

fn chapter_count(doc: &Html) -> Option<usize> {
    let sel = Selector::parse("#chapters-container h2").unwrap();
    let text = doc.select(&sel).next()?.text().collect::<String>();
    CHAPTER_COUNT_RE
        .captures(&text)
        .and_then(|c| c.get(1))
        .and_then(|m| m.as_str().parse::<usize>().ok())
}

fn chapter_token_from_url(url: &str) -> Option<String> {
    let parsed = Url::parse(url).ok()?;
    if let Some((_, val)) = parsed.query_pairs().find(|(k, _)| k == "chapter") {
        if !val.is_empty() {
            return Some(val.into_owned());
        }
    }
    CHAPTER_PATH_TOKEN_RE
        .captures(parsed.path())
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
}

fn chapter_url_from_reader(doc: &Html, reader_url: &str, input_url: &str) -> Option<String> {
    if let Some(direct) = normalize_chapter_url(input_url, input_url) {
        return Some(direct);
    }
    let chapter_ref =
        chapter_token_from_url(reader_url).or_else(|| chapter_token_from_url(input_url))?;
    let a_sel = Selector::parse("a").unwrap();
    let manga_ref = doc
        .select(&a_sel)
        .filter_map(|link| normalize_chapter_url(link.value().attr("href").unwrap_or(""), reader_url))
        .filter_map(|u| chapter_identity(&u).map(|(m, _)| m))
        .next()?;

    let base = Url::parse(reader_url).ok()?;
    let mut query_url = base.join("/chaptered.php").ok()?;
    query_url
        .query_pairs_mut()
        .append_pair("manga", &manga_ref)
        .append_pair("chapter", &chapter_ref);
    normalize_chapter_url(query_url.as_str(), reader_url)
}

fn first_srcset_url(srcset: Option<&str>) -> Option<&str> {
    srcset?
        .split(',')
        .filter_map(|candidate| candidate.trim().split_whitespace().next())
        .find(|s| !s.is_empty())
}

fn format_chapter_token(num: f64) -> String {
    if num.fract() == 0.0 {
        format!("{}", num as i64)
    } else {
        num.to_string()
    }
}

pub struct DemonicScansSource;

impl DemonicScansSource {
    async fn fetch_html(&self, url: &str) -> Result<(String, Html), String> {
        if !self.can_handle(url) {
            return Err("Demonic Scans URLs must use the exact demonicscans.org host.".to_string());
        }
        let response = safe_fetch(
            url,
            SafeFetchOptions {
                allowed_domains: Some(self.domains()),
                allow_subdomains: false,
                blocked_domains: Vec::new(),
                timeout_ms: 15_000,
                max_bytes: 4 * 1024 * 1024,
                headers: vec![
                    ("Accept".into(), "text/html,application/xhtml+xml".into()),
                    ("User-Agent".into(), USER_AGENT.into()),
                ],
            },
        )
        .await
        .map_err(|reason| format!("Demonic Scans could not load the requested page: {reason}"))?;

        if !(200..300).contains(&response.status) {
            return Err(format!(
                "Demonic Scans returned HTTP {} for {}.",
                response.status, response.url
            ));
        }
        let ct = response.content_type.to_ascii_lowercase();
        if !ct.is_empty() && !ct.contains("text/html") && !ct.contains("application/xhtml+xml") {
            return Err(format!(
                "Demonic Scans returned an unexpected content type for {}.",
                response.url
            ));
        }
        let html = String::from_utf8_lossy(&response.body).into_owned();
        Ok((response.url, Html::parse_document(&html)))
    }

    pub fn parse_manga_html(final_url: &str, doc: &Html) -> Result<MangaMetadata, String> {
        let title_sel = Selector::parse("#manga-info-rightColumn h1.big-fat-titles").unwrap();
        let title = doc
            .select(&title_sel)
            .next()
            .map(|el| clean_text(&el.text().collect::<String>()))
            .filter(|t| !t.is_empty())
            .ok_or_else(|| {
                format!(
                    "Demonic Scans could not find the manga title in {final_url} (#manga-info-rightColumn h1.big-fat-titles)."
                )
            })?;

        let cover_sel = Selector::parse("#manga-page img[src], #manga-page img[data-src]").unwrap();
        let cover_url = doc
            .select(&cover_sel)
            .next()
            .and_then(|el| extract_image_raw_url(el.value()))
            .and_then(|src| allowed_absolute_url(src, final_url, COVER_BASE_DOMAINS));

        let desc_sel = Selector::parse("#manga-info-rightColumn .white-font").unwrap();
        let description = doc
            .select(&desc_sel)
            .next()
            .map(|el| el.text().collect::<String>())
            .and_then(|t| useful_metadata(Some(&t)));

        let genres_sel =
            Selector::parse("#manga-info-rightColumn .genres-list li, #manga-info-rightColumn .genres-list a")
                .unwrap();
        let mut genre_seen = HashSet::new();
        let genres: Vec<String> = doc
            .select(&genres_sel)
            .map(|el| clean_text(&el.text().collect::<String>()))
            .filter(|g| !g.is_empty() && genre_seen.insert(g.clone()))
            .collect();

        let stats_row_sel = Selector::parse("#manga-info-stats .flex.flex-row").unwrap();
        let li_sel = Selector::parse("li").unwrap();
        let mut stats = HashMap::new();
        for row in doc.select(&stats_row_sel) {
            let cells: Vec<_> = row.select(&li_sel).collect();
            if cells.len() >= 2 {
                let key = clean_text(&cells[0].text().collect::<String>()).to_ascii_lowercase();
                let val = clean_text(&cells[1].text().collect::<String>());
                stats.insert(key, val);
            }
        }

        let author = useful_metadata(stats.get("author").map(String::as_str));
        let artist = useful_metadata(stats.get("artist").map(String::as_str));
        let alt_titles = useful_metadata(stats.get("alternatives").map(String::as_str)).map(|raw| {
            raw.split(|c| matches!(c, ',' | ';' | '|'))
                .map(clean_text)
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
        });
        let status = stats.get("status").and_then(|s| status_from_text(s));
        let external_id = external_manga_id(doc);

        let og_sel = Selector::parse(r#"meta[property="og:image"]"#).unwrap();
        let resolved_cover = cover_url.or_else(|| {
            doc.select(&og_sel)
                .next()
                .and_then(|el| el.value().attr("content"))
                .and_then(|c| allowed_absolute_url(c, final_url, COVER_BASE_DOMAINS))
        });

        Ok(MangaMetadata {
            id: None,
            title,
            alt_titles: alt_titles.filter(|v| !v.is_empty()),
            description,
            cover_url: resolved_cover,
            manga_type: None,
            status,
            author,
            artist,
            main_url: final_url.to_string(),
            external_id,
            genres: if genres.is_empty() { None } else { Some(genres) },
            warnings: None,
        })
    }

    pub fn parse_chapters_html(final_url: &str, doc: &Html) -> Result<Vec<ChapterMetadata>, String> {
        let list_sel = Selector::parse("#chapters-list").unwrap();
        if doc.select(&list_sel).next().is_none() {
            return Err(format!(
                "Demonic Scans chapter list container was not found in {final_url} (#chapters-list)."
            ));
        }

        let link_sel = Selector::parse("#chapters-list a.chplinks").unwrap();
        let links: Vec<_> = doc.select(&link_sel).collect();
        if links.is_empty() {
            return Err(format!(
                "Demonic Scans found no chapter entries in {final_url} (#chapters-list a.chplinks)."
            ));
        }

        let mut chapters = Vec::new();
        let mut seen = HashSet::new();

        for (source_position, link) in links.into_iter().enumerate() {
            let Some(raw_url) = link.value().attr("href") else {
                continue;
            };
            let Some(chapter_url) = normalize_chapter_url(raw_url, final_url) else {
                continue;
            };
            if chapter_identity(&chapter_url).is_none() || !seen.insert(chapter_url.clone()) {
                continue;
            }
            let (visible_title, release_date) = chapter_title(link);
            let number = parse_number(&visible_title);
            let attr_title = clean_text(link.value().attr("title").unwrap_or(""));
            let label = if !visible_title.is_empty() {
                visible_title
            } else if !attr_title.is_empty() {
                attr_title
            } else if let Some(n) = number {
                format!("Chapter {}", format_chapter_token(n))
            } else {
                "Special Chapter".to_string()
            };

            chapters.push(ChapterMetadata {
                id: chapter_url.clone(),
                manga_id: None,
                source_id: None,
                title: label.clone(),
                chapter_number: number,
                chapter_number_text: label,
                volume: None,
                url: chapter_url,
                release_date,
                language: None,
                pages_count: None,
                subtitle: None,
                source_position: Some(source_position),
                warnings: None,
            });
        }

        if chapters.is_empty() {
            return Err(format!(
                "Demonic Scans chapter entries had no valid chapter URLs in {final_url} (#chapters-list a.chplinks[href])."
            ));
        }

        if let Some(reported) = chapter_count(doc) {
            if reported > chapters.len() {
                return Err(format!(
                    "Demonic Scans reported {reported} chapters but only {} valid chapter links were extracted from {final_url}; the list may be incomplete or its markup may have changed.",
                    chapters.len()
                ));
            }
        }

        Ok(chapters)
    }

    pub fn parse_pages_html(
        input_url: &str,
        reader_url: &str,
        doc: &Html,
    ) -> Result<ChapterPagesResult, String> {
        let info_h2_sel = Selector::parse(".chapter-info h2").unwrap();
        let h2_sel = Selector::parse("h2").unwrap();

        let heading = doc
            .select(&info_h2_sel)
            .next()
            .map(|el| clean_text(&el.text().collect::<String>()))
            .filter(|t| !t.is_empty())
            .or_else(|| {
                doc.select(&h2_sel)
                    .map(|el| clean_text(&el.text().collect::<String>()))
                    .find(|t| t.to_ascii_lowercase().starts_with("chapter"))
            })
            .unwrap_or_default();

        let chapter_number = parse_number(&heading);
        let route_token =
            chapter_token_from_url(reader_url).or_else(|| chapter_token_from_url(input_url));
        let chapter_token = chapter_number
            .map(format_chapter_token)
            .or(route_token)
            .ok_or_else(|| {
                format!("Demonic Scans could not identify the chapter number from {reader_url}.")
            })?;

        // Stage 1: Check known reader image selectors (not limited to .imgholder)
        let primary_sel = Selector::parse(
            "img.imgholder, .imgholder img, #readerarea img, .reading-content img, .reader-area img, .chapter-content img, .container-chapter-reader img, .page-break img",
        )
        .unwrap();

        let mut candidates: Vec<(String, usize)> = Vec::new();
        let mut seen = HashSet::new();

        let evaluate_candidates = |selector: &Selector,
                                   strict_fallback: bool,
                                   out: &mut Vec<(String, usize)>,
                                   seen_urls: &mut HashSet<String>| {
            for (source_position, image) in doc.select(selector).enumerate() {
                if is_inside_excluded_ancestor(image) {
                    continue;
                }
                let el = image.value();
                if is_small_ui_image(el) {
                    continue;
                }
                let Some(raw_url) = extract_image_raw_url(el) else {
                    continue;
                };
                let Some(parsed_url) = resolve_http_url(raw_url, reader_url) else {
                    continue;
                };
                let alt = clean_text(el.attr("alt").unwrap_or(""));
                if is_non_reader_asset_url(&parsed_url, &alt) {
                    continue;
                }

                let host = parsed_url
                    .host_str()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let alt_chapter_number = parse_number(&alt);
                if let (Some(target_ch), Some(alt_ch)) = (chapter_number, alt_chapter_number) {
                    if (alt_ch - target_ch).abs() > f64::EPSILON {
                        continue;
                    }
                }
                let chapter_label_matches =
                    chapter_number.is_some() && alt_chapter_number == chapter_number;
                let url_belongs_to_chapter = url_matches_chapter_token(&parsed_url, &chapter_token);
                let known_cdn = is_known_image_host(&host);
                let page_like = has_page_like_filename(&parsed_url);
                let has_image_ext = IMAGE_EXT_RE.is_match(parsed_url.as_str());

                let is_valid = if strict_fallback {
                    // Document-wide fallback: require clear chapter association or known comic CDN + image file
                    (chapter_label_matches && (has_image_ext || known_cdn))
                        || (url_belongs_to_chapter && (page_like || known_cdn || has_image_ext))
                        || (known_cdn && page_like)
                } else {
                    // Inside reader selectors (.imgholder, #readerarea, .reading-content, etc.)
                    chapter_label_matches
                        || url_belongs_to_chapter
                        || (known_cdn && (has_image_ext || page_like))
                        || page_like
                };

                if !is_valid {
                    continue;
                }

                let page_url = parsed_url.to_string();
                if seen_urls.insert(page_url.clone()) {
                    out.push((page_url, source_position));
                }
            }
        };

        evaluate_candidates(&primary_sel, false, &mut candidates, &mut seen);

        // Stage 2: Broad document fallback in case Demonic Scans changes reader container classes
        if candidates.is_empty() {
            let fallback_sel = Selector::parse("body img").unwrap();
            evaluate_candidates(&fallback_sel, true, &mut candidates, &mut seen);
        }

        if candidates.is_empty() {
            let label_desc = if heading.is_empty() {
                format!("chapter {chapter_token}")
            } else {
                heading.clone()
            };
            return Err(format!(
                "Demonic Scans não encontrou páginas válidas para {label_desc} em {reader_url}. O site pode estar indisponível ou mudou a estrutura do leitor."
            ));
        }

        candidates.sort_by_key(|(_, pos)| *pos);
        let chapter_id =
            chapter_url_from_reader(doc, reader_url, input_url).unwrap_or_else(|| reader_url.to_string());

        let prev_sel = Selector::parse(".prevchap").unwrap();
        let next_sel = Selector::parse(".nextchap").unwrap();
        let prev_chapter_id = doc
            .select(&prev_sel)
            .next()
            .and_then(|el| el.value().attr("href"))
            .and_then(|href| normalize_chapter_url(href, reader_url));
        let next_chapter_id = doc
            .select(&next_sel)
            .next()
            .and_then(|el| el.value().attr("href"))
            .and_then(|href| normalize_chapter_url(href, reader_url));

        let chapter_text = if heading.is_empty() { None } else { Some(heading) };

        Ok(ChapterPagesResult {
            chapter_id,
            pages: candidates
                .into_iter()
                .enumerate()
                .map(|(idx, (url, _))| PageImage {
                    index: idx + 1,
                    url,
                    width: None,
                    height: None,
                })
                .collect(),
            title: chapter_text.clone(),
            chapter_number_text: chapter_text,
            next_chapter_id,
            prev_chapter_id,
            warnings: None,
        })
    }
}

#[async_trait]
impl MangaSource for DemonicScansSource {
    fn id(&self) -> &'static str {
        "demonic-scans"
    }

    fn name(&self) -> &'static str {
        "Demonic Scans"
    }

    fn base_url(&self) -> &'static str {
        "https://demonicscans.org"
    }

    fn domains(&self) -> Vec<String> {
        vec![SOURCE_HOST.to_string()]
    }

    fn can_handle(&self, url: &str) -> bool {
        let Ok(parsed) = Url::parse(url) else {
            return false;
        };
        matches!(parsed.scheme(), "http" | "https")
            && parsed.username().is_empty()
            && parsed.password().is_none()
            && parsed
                .host_str()
                .map(|h| h.eq_ignore_ascii_case(SOURCE_HOST))
                .unwrap_or(false)
    }

    async fn extract_manga(&self, url: &str) -> Result<MangaMetadata, String> {
        let (final_url, doc) = self.fetch_html(url).await?;
        Self::parse_manga_html(&final_url, &doc)
    }

    async fn extract_chapters(&self, url_or_external_id: &str) -> Result<Vec<ChapterMetadata>, String> {
        let trimmed = url_or_external_id.trim();
        if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
            return Err("Demonic Scans chapter extraction requires the manga page URL; a numeric external ID is not enough to identify its page.".to_string());
        }
        let (final_url, doc) = self.fetch_html(trimmed).await?;
        Self::parse_chapters_html(&final_url, &doc)
    }

    async fn extract_pages(&self, chapter_url_or_id: &str) -> Result<ChapterPagesResult, String> {
        let input = chapter_url_or_id.trim();
        if !self.can_handle(input) {
            return Err(
                "Demonic Scans reader extraction requires a chapter URL on demonicscans.org."
                    .to_string(),
            );
        }
        let (reader_url, doc) = self.fetch_html(input).await?;
        Self::parse_pages_html(input, &reader_url, &doc)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_demonic_fixtures_accurately() {
        let manga_html = include_str!("../../../../../tests/fixtures/demonic-manga.html");
        let reader_html = include_str!("../../../../../tests/fixtures/demonic-reader-77.html");
        let manga_url = "https://demonicscans.org/title/A-Test-Manga";
        let reader_url =
            "https://demonicscans.org/title/The-Genius-Wants-to-be-Ordinary%2521/chapter/77/1";

        let manga =
            DemonicScansSource::parse_manga_html(manga_url, &Html::parse_document(manga_html))
                .unwrap();
        assert_eq!(manga.title, "A Test Manga");
        assert_eq!(manga.cover_url.as_deref(), Some("https://readermc.org/images/cover.jpg"));
        assert_eq!(manga.description.as_deref(), Some("A short synopsis."));
        assert_eq!(manga.author, None);
        assert_eq!(manga.artist.as_deref(), Some("A. Artist"));
        assert_eq!(manga.status.as_deref(), Some("ongoing"));
        assert_eq!(manga.external_id.as_deref(), Some("12914"));

        let chapters =
            DemonicScansSource::parse_chapters_html(manga_url, &Html::parse_document(manga_html))
                .unwrap();
        assert_eq!(chapters.len(), 6);
        assert_eq!(chapters[0].chapter_number, Some(77.0));
        assert_eq!(chapters[0].title, "Chapter 77");
        assert_eq!(
            chapters[0].url,
            "https://demonicscans.org/chaptered.php?chapter=77&manga=12914"
        );
        assert_eq!(chapters[0].release_date.as_deref(), Some("2026-10-21"));
        assert_eq!(chapters[1].title, "Chapter 76");
        assert_eq!(chapters[5].chapter_number, None);

        let mismatch_err = DemonicScansSource::parse_chapters_html(
            manga_url,
            &Html::parse_document(&manga_html.replace("6 Chapters Available", "7 Chapters Available")),
        )
        .unwrap_err();
        assert!(mismatch_err.contains("reported 7 chapters"));

        let pages = DemonicScansSource::parse_pages_html(
            &chapters[0].url,
            reader_url,
            &Html::parse_document(reader_html),
        )
        .unwrap();
        assert_eq!(pages.chapter_id, chapters[0].id);
        assert_eq!(pages.pages.len(), 29);
        assert!(!pages.pages.iter().any(|p| p.url.contains("free_ads") || p.url.contains("/76.")));
        assert!(pages.pages.last().unwrap().url.contains("cdn2.librarydm.com"));
        assert_eq!(
            pages.prev_chapter_id.as_deref(),
            Some("https://demonicscans.org/chaptered.php?chapter=76&manga=12914")
        );
        assert_eq!(
            pages.next_chapter_id.as_deref(),
            Some("https://demonicscans.org/chaptered.php?chapter=78&manga=12914")
        );

        let pages_canonical = DemonicScansSource::parse_pages_html(
            reader_url,
            reader_url,
            &Html::parse_document(reader_html),
        )
        .unwrap();
        assert_eq!(pages_canonical.chapter_id, chapters[0].id);
    }

    #[test]
    fn parses_demonic_chapter_20_root_cdn_and_filters_promos() {
        let html = r#"
        <html><body>
          <header>
            <img src="/img/demon-logo-sm.png" style="width: 40px; height: 40px;">
            <img src="/img/demon-title-sm.png" style="width: 160px; height: 36px;">
          </header>
          <div class="chapter-info"><h2>Chapter 20</h2></div>
          <a class="prevchap" href="/chaptered.php?manga=12431&chapter=19">Prev</a>
          <a class="nextchap" href="/chaptered.php?manga=12431&chapter=21">Next</a>
          <a href="/premium.php?return_to=ch20"><img class="imgholder" src="/img/free_ads.jpg"></a>
          <div class="payment-icons">
            <img src="https://upload.wikimedia.org/wikipedia/commons/b/b5/PayPal.svg" alt="PayPal Icon">
            <img src="https://cdn-icons-png.flaticon.com/512/633/633611.png" alt="General Credit Card Icon">
          </div>
          <img alt="My Ruined Academy Chapter 20 1" class="imgholder" src="https://demoniclibs.com/My Ruined Academy/20/1.jpg">
          <img alt="My Ruined Academy Chapter 20 2" class="imgholder" src="https://demoniclibs.com/My Ruined Academy/20/2.jpg">
          <img alt="My Ruined Academy Chapter 20 3" class="imgholder" src="https://demoniclibs.com/My Ruined Academy/20/3.jpg">
        </body></html>
        "#;
        let url = "https://demonicscans.org/title/My-Ruined-Academy/chapter/20/1";
        let res = DemonicScansSource::parse_pages_html(url, url, &Html::parse_document(html)).unwrap();
        assert_eq!(res.pages.len(), 3);
        assert_eq!(res.pages[0].url, "https://demoniclibs.com/My%20Ruined%20Academy/20/1.jpg");
        assert_eq!(res.pages[1].url, "https://demoniclibs.com/My%20Ruined%20Academy/20/2.jpg");
        assert_eq!(res.pages[2].url, "https://demoniclibs.com/My%20Ruined%20Academy/20/3.jpg");
    }

    #[test]
    fn parses_alternate_cdn_lazy_attributes_and_non_imgholder_containers() {
        let html = r#"
        <html><body>
          <div class="chapter-info"><h2>Chapter 42</h2></div>
          <div class="reading-content">
            <img data-src="https://librarydm.com/Some%20Manga/42/0.webp" alt="Page 0">
            <img data-lazy-src="https://img-mirror.example.net/comics/42/1.jpg" alt="Chapter 42 Page 1">
            <img src="https://cdn3.demoniclibs.com/Some%20Manga/42/2.png?v=99" alt="Chapter 42 Page 2">
            <img src="https://doubleclick.net/ads/42/banner.jpg" alt="Ad">
          </div>
        </body></html>
        "#;
        let url = "https://demonicscans.org/title/Some-Manga/chapter/42/1";
        let res = DemonicScansSource::parse_pages_html(url, url, &Html::parse_document(html)).unwrap();
        assert_eq!(res.pages.len(), 3);
        assert_eq!(res.pages[0].url, "https://librarydm.com/Some%20Manga/42/0.webp");
        assert_eq!(res.pages[1].url, "https://img-mirror.example.net/comics/42/1.jpg");
        assert_eq!(res.pages[2].url, "https://cdn3.demoniclibs.com/Some%20Manga/42/2.png?v=99");
    }
}
