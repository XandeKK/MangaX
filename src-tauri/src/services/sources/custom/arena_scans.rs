use crate::models::{ChapterMetadata, ChapterPagesResult, MangaMetadata, PageImage};
use crate::services::safe_http::{safe_fetch, SafeFetchOptions};
use crate::services::sources::types::MangaSource;
use crate::utils::clean_text;
use async_trait::async_trait;
use once_cell::sync::Lazy;
use regex::Regex;
use scraper::{Html, Selector};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use url::Url;

const SOURCE_HOST: &str = "arenascan.com";
const IMAGE_HOST: &str = "cdn.arenascan.com";
const USER_AGENT: &str = "MangaX/1.0 (+desktop manga library)";

const NON_CHAPTER_SLUGS: &[&str] = &[
    "manga",
    "bookmarks",
    "genre",
    "genres",
    "blog",
    "contact",
    "privacy-policy",
    "dmca",
    "wp-admin",
    "wp-login",
    "wp-json",
];

static MANGA_SLUG_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)^/manga/([a-z\d-]+)/?$").unwrap());
static CHAPTER_SLUG_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)^/([a-z\d][a-z\d-]*)/?$").unwrap());
static BARE_SLUG_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^[a-z\d-]+$").unwrap());
static PLACEHOLDER_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)^(?:n/?a|unknown|updating|none|-|\?)$").unwrap());
static DIRECT_NUM_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^(\d+(?:\.\d+)?)$").unwrap());
static LABELED_NUM_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\b(?:chapter|ch\.?)\s*#?\s*(\d+(?:\.\d+)?)").unwrap());
static TRAILING_NUM_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?:^|\s)(\d+(?:\.\d+)?)$").unwrap());
static SLUG_NUM_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)(?:-chapter-|-)?(\d+(?:-\d+)?)$").unwrap());

fn exact_url(raw_value: &str, base_url: &str, allowed_hosts: &[&str]) -> Option<String> {
    let trimmed = raw_value.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("data:") {
        return None;
    }
    let base = Url::parse(base_url).ok()?;
    let mut resolved = base.join(trimmed).ok()?;
    if !matches!(resolved.scheme(), "http" | "https")
        || !resolved.username().is_empty()
        || resolved.password().is_some()
    {
        return None;
    }
    let host = resolved.host_str()?.to_ascii_lowercase();
    if !allowed_hosts.iter().any(|allowed| host == *allowed) {
        return None;
    }
    resolved.set_fragment(None);
    Some(resolved.to_string())
}

fn manga_slug(url: &Url) -> Option<String> {
    MANGA_SLUG_RE
        .captures(url.path())
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
}

fn chapter_url(raw_value: &str, base_url: &str) -> Option<String> {
    let resolved = exact_url(raw_value, base_url, &[SOURCE_HOST])?;
    let parsed = Url::parse(&resolved).ok()?;
    let caps = CHAPTER_SLUG_RE.captures(parsed.path())?;
    let slug = caps.get(1)?.as_str().to_ascii_lowercase();
    if NON_CHAPTER_SLUGS.contains(&slug.as_str()) {
        return None;
    }
    Some(parsed.to_string())
}

fn useful_metadata(value: Option<&str>) -> Option<String> {
    let cleaned = clean_text(value.unwrap_or(""));
    if cleaned.is_empty() || PLACEHOLDER_RE.is_match(&cleaned) {
        None
    } else {
        Some(cleaned)
    }
}

fn parse_chapter_number(text: &str) -> Option<f64> {
    let cleaned = clean_text(text);
    if let Some(caps) = DIRECT_NUM_RE.captures(&cleaned) {
        return caps
            .get(1)
            .and_then(|m| m.as_str().parse::<f64>().ok())
            .filter(|n| n.is_finite());
    }
    LABELED_NUM_RE
        .captures(&cleaned)
        .and_then(|c| c.get(1))
        .and_then(|m| m.as_str().parse::<f64>().ok())
        .filter(|n| n.is_finite())
}

fn extract_balanced_json_object(script_text: &str, marker: &str) -> Option<String> {
    let marker_idx = script_text.find(marker)?;
    let rest = &script_text[marker_idx + marker.len()..];
    let rel_start = rest.find('{')?;
    let slice = &rest[rel_start..];

    let mut depth: i32 = 0;
    let mut in_string = false;
    let mut escaped = false;

    for (idx, ch) in slice.char_indices() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(slice[..=idx].to_string());
                }
            }
            _ => {}
        }
    }
    None
}

fn parse_ts_reader_payload(doc: &Html) -> Option<Value> {
    let script_sel = Selector::parse("script").ok()?;
    for script in doc.select(&script_sel) {
        let text = script.inner_html();
        if !text.contains("ts_reader.run(") {
            continue;
        }
        if let Some(json_str) = extract_balanced_json_object(&text, "ts_reader.run(") {
            if let Ok(val) = serde_json::from_str::<Value>(&json_str) {
                if val.is_object() {
                    return Some(val);
                }
            }
        }
    }
    None
}

fn extract_images_from_ts_reader(payload: Option<&Value>, reader_url: &str) -> Vec<String> {
    let Some(sources) = payload.and_then(|p| p.get("sources")).and_then(Value::as_array) else {
        return Vec::new();
    };
    let default_source = payload
        .and_then(|p| p.get("defaultSource"))
        .and_then(Value::as_str);

    let preferred = default_source.and_then(|def| {
        sources.iter().find(|entry| {
            entry.get("source").and_then(Value::as_str) == Some(def)
                && entry
                    .get("images")
                    .and_then(Value::as_array)
                    .map(|a| !a.is_empty())
                    .unwrap_or(false)
        })
    });
    let active = preferred.or_else(|| {
        sources.iter().find(|entry| {
            entry
                .get("images")
                .and_then(Value::as_array)
                .map(|a| !a.is_empty())
                .unwrap_or(false)
        })
    });

    let Some(images) = active.and_then(|s| s.get("images")).and_then(Value::as_array) else {
        return Vec::new();
    };

    let mut urls = Vec::new();
    let mut seen = HashSet::new();
    for raw in images.iter().filter_map(Value::as_str) {
        if let Some(resolved) = exact_url(raw, reader_url, &[SOURCE_HOST, IMAGE_HOST]) {
            if seen.insert(resolved.clone()) {
                urls.push(resolved);
            }
        }
    }
    urls
}

fn collect_img_urls(doc: &Html, selector_str: &str, reader_url: &str) -> Vec<String> {
    let Ok(sel) = Selector::parse(selector_str) else {
        return Vec::new();
    };
    let mut urls = Vec::new();
    let mut seen = HashSet::new();
    for img in doc.select(&sel) {
        let el = img.value();
        let raw = el
            .attr("data-src")
            .or_else(|| el.attr("data-lazy-src"))
            .or_else(|| el.attr("data-original"))
            .or_else(|| el.attr("src"))
            .or_else(|| {
                el.attr("srcset").and_then(|ss| {
                    ss.split(',')
                        .filter_map(|c| c.trim().split_whitespace().next())
                        .next()
                })
            });
        if let Some(raw_url) = raw {
            if let Some(resolved) = exact_url(raw_url, reader_url, &[SOURCE_HOST, IMAGE_HOST]) {
                if seen.insert(resolved.clone()) {
                    urls.push(resolved);
                }
            }
        }
    }
    urls
}

fn extract_images_from_dom(doc: &Html, reader_url: &str) -> Vec<String> {
    let direct = collect_img_urls(doc, "#readerarea img", reader_url);
    if !direct.is_empty() {
        return direct;
    }
    let Ok(ns_sel) = Selector::parse("#readerarea noscript") else {
        return Vec::new();
    };
    let noscript_html: String = doc
        .select(&ns_sel)
        .map(|node| {
            let text: String = node.text().collect();
            if text.trim().is_empty() {
                node.inner_html()
            } else {
                text
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    if noscript_html.trim().is_empty() {
        return Vec::new();
    }
    let fragment = Html::parse_fragment(&noscript_html);
    collect_img_urls(&fragment, "img", reader_url)
}

pub struct ArenaScansSource;

impl ArenaScansSource {
    async fn fetch_html(&self, url: &str) -> Result<(String, Html), String> {
        if !self.can_handle(url) {
            return Err("Arena Scans URLs must use the exact arenascan.com host.".to_string());
        }
        let response = safe_fetch(
            url,
            SafeFetchOptions {
                allowed_domains: Some(self.domains()),
                allow_subdomains: false,
                blocked_domains: Vec::new(),
                timeout_ms: 15_000,
                max_bytes: 8 * 1024 * 1024,
                headers: vec![
                    ("Accept".into(), "text/html,application/xhtml+xml".into()),
                    ("User-Agent".into(), USER_AGENT.into()),
                ],
            },
        )
        .await
        .map_err(|reason| format!("Arena Scans could not load the requested page: {reason}"))?;

        if !(200..300).contains(&response.status) {
            return Err(format!(
                "Arena Scans returned HTTP {} for {}.",
                response.status, response.url
            ));
        }
        let ct = response.content_type.to_ascii_lowercase();
        if !ct.is_empty() && !ct.contains("text/html") && !ct.contains("application/xhtml+xml") {
            return Err(format!(
                "Arena Scans returned an unexpected content type for {}.",
                response.url
            ));
        }
        let html = String::from_utf8_lossy(&response.body).into_owned();
        Ok((response.url, Html::parse_document(&html)))
    }

    pub fn parse_manga_html(final_url: &str, doc: &Html) -> Result<MangaMetadata, String> {
        let parsed = Url::parse(final_url).map_err(|_| format!("Invalid URL: {final_url}"))?;
        let slug = manga_slug(&parsed)
            .ok_or_else(|| format!("Arena Scans manga URLs must use /manga/{{slug}}/: {final_url}"))?;

        let h1_entry = Selector::parse("h1.entry-title").unwrap();
        let h1_any = Selector::parse("h1").unwrap();
        let title = doc
            .select(&h1_entry)
            .next()
            .map(|el| clean_text(&el.text().collect::<String>()))
            .filter(|t| !t.is_empty())
            .or_else(|| {
                doc.select(&h1_any)
                    .next()
                    .map(|el| clean_text(&el.text().collect::<String>()))
            })
            .filter(|t| !t.is_empty())
            .ok_or_else(|| {
                format!("Arena Scans could not find the manga title in {final_url} (h1.entry-title).")
            })?;

        let canonical_sel = Selector::parse(r#"link[rel="canonical"]"#).unwrap();
        let main_url = doc
            .select(&canonical_sel)
            .next()
            .and_then(|el| el.value().attr("href"))
            .and_then(|href| exact_url(href, final_url, &[SOURCE_HOST]))
            .unwrap_or_else(|| final_url.to_string());

        let thumb_sel = Selector::parse(".thumb img").unwrap();
        let og_img_sel = Selector::parse(r#"meta[property="og:image"]"#).unwrap();
        let raw_cover = doc
            .select(&thumb_sel)
            .next()
            .and_then(|img| {
                let el = img.value();
                el.attr("data-src")
                    .or_else(|| el.attr("data-lazy-src"))
                    .or_else(|| el.attr("data-original"))
                    .or_else(|| el.attr("src"))
            })
            .or_else(|| {
                doc.select(&og_img_sel)
                    .next()
                    .and_then(|el| el.value().attr("content"))
            });
        let cover_url = raw_cover.and_then(|c| exact_url(c, final_url, &[SOURCE_HOST, IMAGE_HOST]));

        let desc_prop_sel = Selector::parse(r#".entry-content[itemprop="description"]"#).unwrap();
        let desc_any_sel = Selector::parse(".entry-content").unwrap();
        let raw_desc = doc
            .select(&desc_prop_sel)
            .next()
            .or_else(|| doc.select(&desc_any_sel).next())
            .map(|el| el.text().collect::<String>());
        let description = useful_metadata(raw_desc.as_deref());

        let imptdt_sel = Selector::parse(".imptdt").unwrap();
        let val_sel = Selector::parse("a, i").unwrap();
        let mut fields = HashMap::new();
        for item in doc.select(&imptdt_sel) {
            let value = item
                .select(&val_sel)
                .next()
                .map(|el| clean_text(&el.text().collect::<String>()))
                .unwrap_or_default();
            let full = clean_text(&item.text().collect::<String>());
            let label = if !value.is_empty() && full.ends_with(&value) {
                clean_text(&full[..full.len() - value.len()]).to_ascii_lowercase()
            } else {
                full.to_ascii_lowercase()
            };
            if !label.is_empty() && !value.is_empty() {
                fields.insert(label, value);
            }
        }

        let author = useful_metadata(fields.get("author").map(String::as_str));
        let artist = useful_metadata(fields.get("artist").map(String::as_str));
        let status = fields.get("status").and_then(|s| {
            let low = s.to_ascii_lowercase();
            if low.contains("ongoing") {
                Some("ongoing".to_string())
            } else if low.contains("complete") {
                Some("completed".to_string())
            } else if low.contains("hiatus") {
                Some("hiatus".to_string())
            } else {
                None
            }
        });
        let manga_type = fields.get("type").and_then(|t| {
            let low = clean_text(t).to_ascii_lowercase();
            match low.as_str() {
                "manga" | "manhwa" | "manhua" | "webtoon" => Some(low),
                _ => None,
            }
        });

        let alt_sel = Selector::parse(".alternative").unwrap();
        let alt_raw = doc
            .select(&alt_sel)
            .next()
            .map(|el| el.text().collect::<String>());
        let mut alt_seen = HashSet::new();
        let alt_titles: Vec<String> = useful_metadata(alt_raw.as_deref())
            .map(|raw| {
                raw.split(|c| matches!(c, ',' | ';' | '|' | '/' | '\n' | '•'))
                    .map(clean_text)
                    .filter(|v| !v.is_empty() && !v.eq_ignore_ascii_case(&title))
                    .filter(|v| alt_seen.insert(v.clone()))
                    .collect()
            })
            .unwrap_or_default();

        let genre_sel = Selector::parse(".mgen a").unwrap();
        let mut genre_seen = HashSet::new();
        let genres: Vec<String> = doc
            .select(&genre_sel)
            .map(|el| clean_text(&el.text().collect::<String>()))
            .filter(|g| !g.is_empty() && genre_seen.insert(g.clone()))
            .collect();

        Ok(MangaMetadata {
            id: None,
            title,
            alt_titles: if alt_titles.is_empty() { None } else { Some(alt_titles) },
            description,
            cover_url,
            manga_type,
            status,
            author,
            artist,
            main_url,
            external_id: Some(slug),
            genres: if genres.is_empty() { None } else { Some(genres) },
            warnings: None,
        })
    }

    pub fn parse_chapters_html(final_url: &str, doc: &Html) -> Result<Vec<ChapterMetadata>, String> {
        let parsed = Url::parse(final_url).map_err(|_| format!("Invalid URL: {final_url}"))?;
        if manga_slug(&parsed).is_none() {
            return Err(format!(
                "Arena Scans did not return a /manga/{{slug}}/ page: {final_url}"
            ));
        }
        let container_sel = Selector::parse("#chapterlist").unwrap();
        let container = doc.select(&container_sel).next().ok_or_else(|| {
            format!("Arena Scans chapter list container was not found in {final_url} (#chapterlist).")
        })?;

        let li_sel = Selector::parse("li").unwrap();
        let a_sel = Selector::parse("a[href]").unwrap();
        let num_sel = Selector::parse(".chapternum").unwrap();
        let date_sel = Selector::parse(".chapterdate").unwrap();

        let items: Vec<_> = container.select(&li_sel).collect();
        if items.is_empty() {
            return Err(format!(
                "Arena Scans found no chapter entries in {final_url} (#chapterlist li)."
            ));
        }

        let mut chapters = Vec::new();
        let mut seen = HashSet::new();

        for (source_position, item) in items.into_iter().enumerate() {
            let Some(link) = item.select(&a_sel).next() else {
                continue;
            };
            let Some(href) = link.value().attr("href") else {
                continue;
            };
            let Some(resolved) = chapter_url(href, final_url) else {
                continue;
            };
            if !seen.insert(resolved.clone()) {
                continue;
            }

            let raw_label = item
                .select(&num_sel)
                .next()
                .map(|el| clean_text(&el.text().collect::<String>()))
                .unwrap_or_default();
            let release_date = item
                .select(&date_sel)
                .next()
                .map(|el| clean_text(&el.text().collect::<String>()))
                .filter(|d| !d.is_empty());

            let label = if !raw_label.is_empty() {
                raw_label
            } else {
                let mut fallback = clean_text(&link.text().collect::<String>());
                if let Some(ref d) = release_date {
                    fallback = clean_text(&fallback.replace(d, ""));
                }
                fallback
            };

            let data_num = clean_text(item.value().attr("data-num").unwrap_or(""));
            let chapter_number = parse_chapter_number(&data_num).or_else(|| parse_chapter_number(&label));
            let display_title = if !label.is_empty() {
                label
            } else if let Some(n) = chapter_number {
                format!("Chapter {n}")
            } else {
                "Special Chapter".to_string()
            };

            chapters.push(ChapterMetadata {
                id: resolved.clone(),
                manga_id: None,
                source_id: None,
                title: display_title.clone(),
                chapter_number,
                chapter_number_text: display_title,
                volume: None,
                url: resolved,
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
                "Arena Scans chapter rows had no valid chapter URLs in {final_url} (#chapterlist li a[href])."
            ));
        }
        Ok(chapters)
    }

    pub fn parse_pages_html(input_url: &str, reader_url: &str, doc: &Html) -> Result<ChapterPagesResult, String> {
        let payload = parse_ts_reader_payload(doc);
        let mut pages = extract_images_from_ts_reader(payload.as_ref(), reader_url);
        if pages.is_empty() {
            pages = extract_images_from_dom(doc, reader_url);
        }
        if pages.is_empty() {
            return Err(format!(
                "Arena Scans found no reader pages at {reader_url} (expected ts_reader.run images or #readerarea images on {IMAGE_HOST})."
            ));
        }

        let canonical_sel = Selector::parse(r#"link[rel="canonical"]"#).unwrap();
        let chapter_id = doc
            .select(&canonical_sel)
            .next()
            .and_then(|el| el.value().attr("href"))
            .and_then(|href| chapter_url(href, reader_url))
            .or_else(|| chapter_url(reader_url, reader_url))
            .or_else(|| chapter_url(input_url, input_url))
            .unwrap_or_else(|| reader_url.to_string());

        let prev_btn_sel = Selector::parse("a.ch-prev-btn").unwrap();
        let next_btn_sel = Selector::parse("a.ch-next-btn").unwrap();

        let prev_candidate = payload
            .as_ref()
            .and_then(|p| p.get("prevUrl"))
            .and_then(Value::as_str)
            .or_else(|| {
                doc.select(&prev_btn_sel)
                    .next()
                    .and_then(|el| el.value().attr("href"))
            })
            .unwrap_or("");
        let next_candidate = payload
            .as_ref()
            .and_then(|p| p.get("nextUrl"))
            .and_then(Value::as_str)
            .or_else(|| {
                doc.select(&next_btn_sel)
                    .next()
                    .and_then(|el| el.value().attr("href"))
            })
            .unwrap_or("");

        let prev_chapter_id = chapter_url(prev_candidate, reader_url);
        let next_chapter_id = chapter_url(next_candidate, reader_url);

        let h1_entry = Selector::parse("h1.entry-title").unwrap();
        let h1_any = Selector::parse("h1").unwrap();
        let heading = doc
            .select(&h1_entry)
            .next()
            .or_else(|| doc.select(&h1_any).next())
            .map(|el| clean_text(&el.text().collect::<String>()))
            .unwrap_or_default();

        let label = if !heading.is_empty() {
            if let Some(caps) = LABELED_NUM_RE.captures(&heading) {
                Some(format!("Chapter {}", &caps[1]))
            } else if let Some(caps) = TRAILING_NUM_RE.captures(&heading) {
                Some(format!("Chapter {}", &caps[1]))
            } else {
                Some(heading)
            }
        } else {
            Url::parse(reader_url).ok().and_then(|u| {
                let slug = u.path().trim_matches('/');
                SLUG_NUM_RE
                    .captures(slug)
                    .and_then(|c| c.get(1))
                    .map(|m| format!("Chapter {}", m.as_str().replace('-', ".")))
            })
        };

        Ok(ChapterPagesResult {
            chapter_id,
            pages: pages
                .into_iter()
                .enumerate()
                .map(|(i, url)| PageImage {
                    index: i + 1,
                    url,
                    width: None,
                    height: None,
                })
                .collect(),
            title: label.clone(),
            chapter_number_text: label,
            next_chapter_id,
            prev_chapter_id,
            warnings: None,
        })
    }
}

#[async_trait]
impl MangaSource for ArenaScansSource {
    fn id(&self) -> &'static str {
        "arena-scans"
    }

    fn name(&self) -> &'static str {
        "Arena Scans"
    }

    fn base_url(&self) -> &'static str {
        "https://arenascan.com"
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
        let manga_url = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            trimmed.to_string()
        } else if BARE_SLUG_RE.is_match(trimmed) {
            format!("https://{SOURCE_HOST}/manga/{trimmed}/")
        } else {
            return Err("Arena Scans chapter extraction requires a manga URL or its manga slug.".to_string());
        };
        if !self.can_handle(&manga_url) {
            return Err("Arena Scans chapter extraction requires a URL on arenascan.com.".to_string());
        }
        let (final_url, doc) = self.fetch_html(&manga_url).await?;
        Self::parse_chapters_html(&final_url, &doc)
    }

    async fn extract_pages(&self, chapter_url_or_id: &str) -> Result<ChapterPagesResult, String> {
        let input = chapter_url_or_id.trim();
        if !self.can_handle(input) {
            return Err("Arena Scans reader extraction requires a chapter URL on arenascan.com.".to_string());
        }
        if chapter_url(input, input).is_none() {
            return Err(format!(
                "Arena Scans reader URL must be a chapter page on arenascan.com: {input}"
            ));
        }
        let (reader_url, doc) = self.fetch_html(input).await?;
        Self::parse_pages_html(input, &reader_url, &doc)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_arena_fixtures_accurately() {
        let manga_html = include_str!("../../../../../tests/fixtures/arena-manga.html");
        let reader_html = include_str!("../../../../../tests/fixtures/arena-reader-165.html");
        let manga_url = "https://arenascan.com/manga/clever-cleaning-life-of-the-returned-genius-hunter/";
        let ch165_url = "https://arenascan.com/clever-cleaning-life-of-the-returned-genius-hunter-chapter-165/";

        let manga = ArenaScansSource::parse_manga_html(manga_url, &Html::parse_document(manga_html)).unwrap();
        assert_eq!(manga.title, "Clever Cleaning Life Of The Returned Genius Hunter");
        assert_eq!(manga.author, None);
        assert_eq!(manga.artist.as_deref(), Some("Studio Clean"));
        assert_eq!(manga.status.as_deref(), Some("ongoing"));
        assert_eq!(manga.manga_type.as_deref(), Some("manhwa"));

        let chapters = ArenaScansSource::parse_chapters_html(manga_url, &Html::parse_document(manga_html)).unwrap();
        assert_eq!(chapters.len(), 4);
        assert_eq!(chapters[0].chapter_number, Some(165.0));
        assert_eq!(chapters[1].chapter_number, Some(44.5));
        assert_eq!(chapters[2].chapter_number, Some(1.0));
        assert_eq!(chapters[3].chapter_number, None);

        let reader = ArenaScansSource::parse_pages_html(ch165_url, ch165_url, &Html::parse_document(reader_html)).unwrap();
        assert_eq!(reader.pages.len(), 3);
        assert_eq!(reader.title.as_deref(), Some("Chapter 165"));
        assert_eq!(
            reader.prev_chapter_id.as_deref(),
            Some("https://arenascan.com/clever-cleaning-life-of-the-returned-genius-hunter-chapter-164/")
        );
    }
}
