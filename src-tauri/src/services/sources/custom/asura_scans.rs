use crate::models::{ChapterMetadata, ChapterPagesResult, MangaMetadata, PageImage};
use crate::services::safe_http::{safe_fetch, SafeFetchOptions};
use crate::services::sources::types::MangaSource;
use crate::utils::{clean_text, format_canonical_chapter_number, strip_asura_rotating_hash};
use async_trait::async_trait;
use once_cell::sync::Lazy;
use regex::Regex;
use scraper::{ElementRef, Html, Node, Selector};
use serde_json::Value;
use std::collections::HashSet;
use url::Url;

const SOURCE_HOST: &str = "asurascans.com";
const IMAGE_HOST: &str = "cdn.asurascans.com";
const PAGE_IMAGE_HOSTS: &[&str] = &[SOURCE_HOST, IMAGE_HOST];
const USER_AGENT: &str = "MangaX/1.0 (+desktop manga library)";

static MANGA_SLUG_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)^/comics/([a-z\d-]+)/?$").unwrap());
static CHAPTER_PATH_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)^/comics/([a-z\d-]+)/chapter/([a-z\d.-]+)/?$").unwrap());
static CHAPTER_NUM_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\bchapter\s*#?\s*(\d+(?:\.\d+)?)").unwrap());
static ALT_CHAPTER_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\bchapter\s*#?\s*([\d.]+)").unwrap());
static DATE_TEXT_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?i)^(?:today|yesterday|last\s+(?:week|month|year)|\d+\s+(?:seconds?|minutes?|hours?|days?|weeks?|months?|years?)\s+ago|(?:jan|feb|mar|apr|may|jun|jul|aug|sep|oct|nov|dec)[a-z]*\s+\d{1,2},?\s+\d{4})$",
    )
    .unwrap()
});
static CHAPTER_COUNT_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)^(\d+)\s+chapters?$").unwrap());
static BARE_SLUG_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^[a-z\d-]+$").unwrap());
static DIGITS_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^\d+$").unwrap());

fn exact_url(raw_value: &str, base_url: &str, allowed_hosts: &[&str]) -> Option<String> {
    let trimmed = raw_value.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("data:") {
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
    let host = url.host_str()?.to_ascii_lowercase();
    if !allowed_hosts.iter().any(|allowed| host == *allowed) {
        return None;
    }
    url.set_fragment(None);
    Some(url.to_string())
}

fn manga_slug(url: &Url) -> Option<String> {
    MANGA_SLUG_RE
        .captures(url.path())
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
}

fn canonical_chapter_id(
    slug: &str,
    chapter_number: Option<f64>,
    chapter_segment: &str,
) -> String {
    let base_slug = strip_asura_rotating_hash(slug);
    let token = chapter_number
        .map(format_canonical_chapter_number)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| chapter_segment.trim().to_ascii_lowercase());
    format!("asura:{base_slug}:ch:{token}")
}

fn chapter_url(raw_value: &str, base_url: &str, expected_slug: Option<&str>) -> Option<String> {
    let resolved = exact_url(raw_value, base_url, &[SOURCE_HOST])?;
    let parsed = Url::parse(&resolved).ok()?;
    let caps = CHAPTER_PATH_RE.captures(parsed.path())?;
    let slug = caps.get(1)?.as_str();
    if let Some(expected) = expected_slug {
        if !strip_asura_rotating_hash(slug).eq_ignore_ascii_case(&strip_asura_rotating_hash(expected))
        {
            return None;
        }
    }
    Some(parsed.to_string())
}

fn parse_chapter_number(text: &str) -> Option<f64> {
    CHAPTER_NUM_RE
        .captures(text)
        .and_then(|c| c.get(1))
        .and_then(|m| m.as_str().parse::<f64>().ok())
        .filter(|n| n.is_finite())
}

fn is_date_text(text: &str) -> bool {
    DATE_TEXT_RE.is_match(text)
}

fn has_element_children(el: ElementRef<'_>) -> bool {
    el.children().any(|c| matches!(c.value(), Node::Element(_)))
}

fn collect_text_excluding_dates(el: ElementRef<'_>, out: &mut String) {
    for child in el.children() {
        match child.value() {
            Node::Text(t) => out.push_str(t),
            Node::Element(_) => {
                if let Some(child_el) = ElementRef::wrap(child) {
                    if !has_element_children(child_el) {
                        let txt = clean_text(&child_el.text().collect::<String>());
                        if is_date_text(&txt) {
                            continue;
                        }
                    }
                    collect_text_excluding_dates(child_el, out);
                    out.push(' ');
                }
            }
            _ => {}
        }
    }
}

fn get_chapter_text(entry: ElementRef<'_>) -> (String, Option<String>) {
    let all_sel = Selector::parse("*").unwrap();
    let date_values: Vec<String> = entry
        .select(&all_sel)
        .map(|el| clean_text(&el.text().collect::<String>()))
        .filter(|t| is_date_text(t))
        .collect();

    let span_sel = Selector::parse("span").unwrap();
    let title_parts: Vec<String> = entry
        .select(&span_sel)
        .filter(|el| el.select(&span_sel).next().is_none())
        .map(|el| clean_text(&el.text().collect::<String>()))
        .filter(|t| !t.is_empty() && !is_date_text(t))
        .collect();

    let title = if !title_parts.is_empty() {
        clean_text(&title_parts.join(" "))
    } else {
        let mut buf = String::new();
        collect_text_excluding_dates(entry, &mut buf);
        clean_text(&buf)
    };

    (title, date_values.into_iter().next())
}

fn structured_comic(doc: &Html) -> Option<Value> {
    let sel = Selector::parse(r#"script[type="application/ld+json"]"#).unwrap();
    for script in doc.select(&sel) {
        let raw = script.text().collect::<String>();
        let Ok(parsed) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        let candidates: Vec<&Value> = if let Some(arr) = parsed.as_array() {
            arr.iter().collect()
        } else if let Some(graph) = parsed.get("@graph").and_then(Value::as_array) {
            graph.iter().collect()
        } else {
            vec![&parsed]
        };
        if let Some(comic) = candidates
            .into_iter()
            .find(|item| item.get("@type").and_then(Value::as_str) == Some("ComicSeries"))
        {
            return Some(comic.clone());
        }
    }
    None
}

fn person_name(value: Option<&Value>) -> Option<String> {
    let val = value?;
    if let Some(s) = val.as_str() {
        let cleaned = clean_text(s);
        return if cleaned.is_empty() { None } else { Some(cleaned) };
    }
    if let Some(name) = val.get("name").and_then(Value::as_str) {
        let cleaned = clean_text(name);
        return if cleaned.is_empty() { None } else { Some(cleaned) };
    }
    None
}

fn cover_value(value: Option<&Value>) -> Option<String> {
    let val = value?;
    if let Some(s) = val.as_str() {
        return Some(s.to_string());
    }
    if let Some(u) = val.get("url").and_then(Value::as_str) {
        return Some(u.to_string());
    }
    None
}

fn type_value(value: &str) -> Option<String> {
    let normalized = clean_text(value).to_ascii_lowercase();
    match normalized.as_str() {
        "manga" | "manhwa" | "manhua" | "webtoon" => Some(normalized),
        _ => None,
    }
}

fn status_value(value: &str) -> Option<String> {
    let normalized = clean_text(value).to_ascii_lowercase();
    match normalized.as_str() {
        "ongoing" => Some("ongoing".to_string()),
        "completed" | "complete" => Some("completed".to_string()),
        "hiatus" => Some("hiatus".to_string()),
        _ => None,
    }
}

fn labeled_stat(doc: &Html, label: &str) -> Option<String> {
    let div_sel = Selector::parse("div").unwrap();
    let label_node = doc.select(&div_sel).find(|el| {
        !has_element_children(*el) && clean_text(&el.text().collect::<String>()) == label
    })?;
    let parent = label_node.parent().and_then(ElementRef::wrap)?;
    let mut text = String::new();
    for child in parent.children() {
        if child.id() == label_node.id() {
            continue;
        }
        if let Some(el) = ElementRef::wrap(child) {
            text.push_str(&el.text().collect::<String>());
            text.push(' ');
        }
    }
    let cleaned = clean_text(&text);
    if cleaned.is_empty() { None } else { Some(cleaned) }
}

fn chapter_count(doc: &Html) -> Option<usize> {
    let h2_sel = Selector::parse("h2").unwrap();
    for h2 in doc.select(&h2_sel) {
        let text = clean_text(&h2.text().collect::<String>());
        if let Some(caps) = CHAPTER_COUNT_RE.captures(&text) {
            if let Some(num) = caps.get(1).and_then(|m| m.as_str().parse::<usize>().ok()) {
                return Some(num);
            }
        }
    }
    None
}

fn chapter_path(url: &str) -> Option<(String, String)> {
    let parsed = Url::parse(url).ok()?;
    let caps = CHAPTER_PATH_RE.captures(parsed.path())?;
    Some((caps.get(1)?.as_str().to_string(), caps.get(2)?.as_str().to_string()))
}

fn page_index(value: Option<&str>) -> Option<usize> {
    let v = value?;
    if !DIGITS_RE.is_match(v) {
        return None;
    }
    v.parse::<usize>().ok()
}

fn first_srcset_url(srcset: Option<&str>) -> Option<&str> {
    srcset?
        .split(',')
        .filter_map(|candidate| candidate.trim().split_whitespace().next())
        .find(|s| !s.is_empty())
}

pub struct AsuraScansSource;

impl AsuraScansSource {
    async fn fetch_html(&self, url: &str) -> Result<(String, Html), String> {
        if !self.can_handle(url) {
            return Err("Asura Scans URLs must use the exact asurascans.com host.".to_string());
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
        .map_err(|reason| format!("Asura Scans could not load the requested page: {reason}"))?;

        if !(200..300).contains(&response.status) {
            return Err(format!(
                "Asura Scans returned HTTP {} for {}.",
                response.status, response.url
            ));
        }
        let ct = response.content_type.to_ascii_lowercase();
        if !ct.is_empty() && !ct.contains("text/html") && !ct.contains("application/xhtml+xml") {
            return Err(format!(
                "Asura Scans returned an unexpected content type for {}.",
                response.url
            ));
        }
        let html = String::from_utf8_lossy(&response.body).into_owned();
        Ok((response.url, Html::parse_document(&html)))
    }

    pub fn parse_manga_html(final_url: &str, doc: &Html) -> Result<MangaMetadata, String> {
        let parsed = Url::parse(final_url).map_err(|_| format!("Invalid URL: {final_url}"))?;
        let slug = manga_slug(&parsed)
            .ok_or_else(|| format!("Asura Scans manga URLs must use /comics/{{slug}}: {final_url}"))?;
        let comic = structured_comic(doc);

        let h1_sel = Selector::parse("h1").unwrap();
        let title = doc
            .select(&h1_sel)
            .next()
            .map(|el| clean_text(&el.text().collect::<String>()))
            .filter(|t| !t.is_empty())
            .or_else(|| {
                comic
                    .as_ref()
                    .and_then(|c| c.get("name"))
                    .and_then(Value::as_str)
                    .map(clean_text)
                    .filter(|t| !t.is_empty())
            })
            .ok_or_else(|| {
                format!(
                    "Asura Scans could not find the manga title in {final_url} (h1 or ComicSeries JSON-LD)."
                )
            })?;

        let canonical_sel = Selector::parse(r#"link[rel="canonical"]"#).unwrap();
        let main_url = doc
            .select(&canonical_sel)
            .next()
            .and_then(|el| el.value().attr("href"))
            .and_then(|href| exact_url(href, final_url, &[SOURCE_HOST]))
            .unwrap_or_else(|| final_url.to_string());

        let mobile_cover_sel = Selector::parse("img#mobile-cover-img").unwrap();
        let og_img_sel = Selector::parse(r#"meta[property="og:image"]"#).unwrap();
        let cover_candidate = cover_value(comic.as_ref().and_then(|c| c.get("image")))
            .or_else(|| {
                doc.select(&mobile_cover_sel)
                    .next()
                    .and_then(|el| el.value().attr("src"))
                    .map(str::to_string)
            })
            .or_else(|| {
                doc.select(&og_img_sel)
                    .next()
                    .and_then(|el| el.value().attr("content"))
                    .map(str::to_string)
            });
        let cover_url = cover_candidate
            .as_deref()
            .and_then(|c| exact_url(c, final_url, &[IMAGE_HOST, SOURCE_HOST]));

        let clamp_sel = Selector::parse(".line-clamp-3").unwrap();
        let description = doc
            .select(&clamp_sel)
            .next()
            .map(|el| clean_text(&el.text().collect::<String>()))
            .filter(|d| !d.is_empty())
            .or_else(|| {
                comic
                    .as_ref()
                    .and_then(|c| c.get("description"))
                    .and_then(Value::as_str)
                    .map(clean_text)
                    .filter(|d| !d.is_empty())
            });

        let mut alt_seen = HashSet::new();
        let alt_titles: Vec<String> = match comic.as_ref().and_then(|c| c.get("alternateName")) {
            Some(Value::String(s)) => s
                .split('•')
                .map(clean_text)
                .filter(|v| !v.is_empty() && !v.eq_ignore_ascii_case(&title))
                .filter(|v| alt_seen.insert(v.clone()))
                .collect(),
            Some(Value::Array(arr)) => arr
                .iter()
                .filter_map(Value::as_str)
                .map(clean_text)
                .filter(|v| !v.is_empty() && !v.eq_ignore_ascii_case(&title))
                .filter(|v| alt_seen.insert(v.clone()))
                .collect(),
            _ => Vec::new(),
        };

        let mut genre_seen = HashSet::new();
        let genres: Vec<String> = match comic.as_ref().and_then(|c| c.get("genre")) {
            Some(Value::Array(arr)) => arr
                .iter()
                .filter_map(Value::as_str)
                .map(clean_text)
                .filter(|g| !g.is_empty() && genre_seen.insert(g.clone()))
                .collect(),
            Some(Value::String(s)) => {
                let g = clean_text(s);
                if g.is_empty() { Vec::new() } else { vec![g] }
            }
            _ => Vec::new(),
        };

        let author = person_name(comic.as_ref().and_then(|c| c.get("author")));
        let artist = person_name(
            comic
                .as_ref()
                .and_then(|c| c.get("illustrator").or_else(|| c.get("artist"))),
        );
        let status = labeled_stat(doc, "Status").and_then(|s| status_value(&s));
        let manga_type = labeled_stat(doc, "Type").and_then(|t| type_value(&t));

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
        let slug = manga_slug(&parsed).ok_or_else(|| {
            format!("Asura Scans did not return a /comics/{{slug}} page: {final_url}")
        })?;

        let expected_base_slug = strip_asura_rotating_hash(&slug);
        let link_sel = Selector::parse("a.group[href]").unwrap();
        let links: Vec<_> = doc
            .select(&link_sel)
            .filter(|el| {
                let href = el.value().attr("href").unwrap_or("");
                let text = clean_text(&el.text().collect::<String>());
                let Some(resolved) = chapter_url(href, final_url, Some(&expected_base_slug)) else {
                    return false;
                };
                let _ = resolved;
                text.to_ascii_lowercase().starts_with("chapter")
            })
            .collect();

        if links.is_empty() {
            return Err(format!(
                "Asura Scans chapter list was not found in {final_url} (a.group[href*=\"/chapter/\"])."
            ));
        }

        let mut chapters = Vec::new();
        let mut seen = HashSet::new();

        for (source_position, link) in links.into_iter().enumerate() {
            let href = link.value().attr("href").unwrap_or("");
            let Some(resolved) = chapter_url(href, final_url, Some(&expected_base_slug)) else {
                continue;
            };
            let Some((link_slug, chapter_segment)) = chapter_path(&resolved) else {
                continue;
            };
            let (visible_title, release_date) = get_chapter_text(link);
            let chapter_number = parse_chapter_number(&visible_title).or_else(|| {
                chapter_segment
                    .parse::<f64>()
                    .ok()
                    .filter(|n| n.is_finite())
            });
            let stable_id = canonical_chapter_id(&link_slug, chapter_number, &chapter_segment);
            if !seen.insert(stable_id.clone()) {
                continue;
            }
            let aria_label = clean_text(link.value().attr("aria-label").unwrap_or(""));
            let title = if !visible_title.is_empty() {
                visible_title
            } else if !aria_label.is_empty() {
                aria_label
            } else {
                "Chapter".to_string()
            };

            chapters.push(ChapterMetadata {
                id: stable_id,
                manga_id: None,
                source_id: None,
                title: title.clone(),
                chapter_number,
                chapter_number_text: title,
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
                "Asura Scans chapter rows had no valid URLs in {final_url}."
            ));
        }

        if let Some(reported) = chapter_count(doc) {
            if reported > chapters.len() {
                return Err(format!(
                    "Asura Scans reports {reported} chapters but only {} chapter links were extracted from {final_url}; the list may be incomplete or its markup may have changed.",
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
        let (slug, chapter_str) = chapter_path(input_url).ok_or_else(|| {
            format!("Asura Scans reader URL must use /comics/{{slug}}/chapter/{{number}}: {input_url}")
        })?;

        let img_sel = Selector::parse("img").unwrap();
        let mut candidates: Vec<(String, Option<usize>, usize)> = Vec::new();
        let mut seen = HashSet::new();

        for (source_position, image) in doc.select(&img_sel).enumerate() {
            let el = image.value();
            let raw_url = el
                .attr("data-src")
                .or_else(|| el.attr("data-lazy-src"))
                .or_else(|| el.attr("data-original"))
                .or_else(|| el.attr("src"))
                .or_else(|| first_srcset_url(el.attr("srcset")));
            let Some(raw_url) = raw_url else {
                continue;
            };
            let Some(image_url) = exact_url(raw_url, reader_url, PAGE_IMAGE_HOSTS) else {
                continue;
            };
            if seen.contains(&image_url) {
                continue;
            }
            let Ok(parsed_img) = Url::parse(&image_url) else {
                continue;
            };
            let segments: Vec<String> = parsed_img
                .path()
                .split('/')
                .filter(|s| !s.is_empty())
                .map(|seg| {
                    urlencoding::decode(seg)
                        .map(|c| c.into_owned())
                        .unwrap_or_else(|_| seg.to_string())
                })
                .collect();

            if segments.get(0).map(String::as_str) != Some("asura-images")
                || segments.get(1).map(String::as_str) != Some("chapters")
                || segments.get(3).map(String::as_str) != Some(chapter_str.as_str())
            {
                continue;
            }

            let alt = clean_text(el.attr("alt").unwrap_or(""));
            if let Some(alt_ch) = ALT_CHAPTER_RE
                .captures(&alt)
                .and_then(|c| c.get(1))
                .map(|m| m.as_str())
            {
                if alt_ch != chapter_str {
                    continue;
                }
            }

            seen.insert(image_url.clone());
            candidates.push((
                image_url,
                page_index(el.attr("data-page-index")),
                source_position,
            ));
        }

        if candidates.is_empty() {
            return Err(format!(
                "Asura Scans found no reader pages for chapter {chapter_str} at {reader_url} (img[data-page-index] on {IMAGE_HOST})."
            ));
        }

        if candidates.iter().all(|(_, idx, _)| idx.is_some()) {
            candidates.sort_by_key(|(_, idx, pos)| (idx.unwrap_or(usize::MAX), *pos));
        }

        let canonical_reader_url = chapter_url(reader_url, reader_url, Some(&slug))
            .or_else(|| chapter_url(input_url, input_url, Some(&slug)))
            .unwrap_or_else(|| reader_url.to_string());
        let chapter_text = format!("Chapter {chapter_str}");

        let nav_sel = Selector::parse(r#"a[href*="/chapter/"]"#).unwrap();
        let nav_links: Vec<_> = doc.select(&nav_sel).collect();
        let find_nav = |label: &str| -> Option<String> {
            nav_links
                .iter()
                .find(|el| clean_text(&el.text().collect::<String>()).eq_ignore_ascii_case(label))
                .and_then(|el| el.value().attr("href"))
                .and_then(|href| chapter_url(href, reader_url, Some(&slug)))
        };

        let prev_chapter_id = find_nav("Prev");
        let next_chapter_id = find_nav("Next");

        Ok(ChapterPagesResult {
            chapter_id: canonical_reader_url,
            pages: candidates
                .into_iter()
                .enumerate()
                .map(|(idx, (url, _, _))| PageImage {
                    index: idx + 1,
                    url,
                    width: None,
                    height: None,
                })
                .collect(),
            title: Some(chapter_text.clone()),
            chapter_number_text: Some(chapter_text),
            next_chapter_id,
            prev_chapter_id,
            warnings: None,
        })
    }
}

#[async_trait]
impl MangaSource for AsuraScansSource {
    fn id(&self) -> &'static str {
        "asura-scans"
    }

    fn name(&self) -> &'static str {
        "Asura Scans"
    }

    fn base_url(&self) -> &'static str {
        "https://asurascans.com"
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
            format!("https://{SOURCE_HOST}/comics/{trimmed}")
        } else {
            return Err(
                "Asura Scans chapter extraction requires a manga URL or its comic slug."
                    .to_string(),
            );
        };
        if !self.can_handle(&manga_url) {
            return Err("Asura Scans chapter extraction requires a URL on asurascans.com.".to_string());
        }
        let (final_url, doc) = self.fetch_html(&manga_url).await?;
        Self::parse_chapters_html(&final_url, &doc)
    }

    async fn extract_pages(&self, chapter_url_or_id: &str) -> Result<ChapterPagesResult, String> {
        let input = chapter_url_or_id.trim();
        if !self.can_handle(input) {
            return Err(
                "Asura Scans reader extraction requires a chapter URL on asurascans.com."
                    .to_string(),
            );
        }
        if chapter_path(input).is_none() {
            return Err(format!(
                "Asura Scans reader URL must use /comics/{{slug}}/chapter/{{number}}: {input}"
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
    fn parses_asura_fixtures_accurately() {
        let manga_html = include_str!("../../../../../tests/fixtures/asura-manga.html");
        let reader_html = include_str!("../../../../../tests/fixtures/asura-reader-177.html");
        let manga_url = "https://asurascans.com/comics/the-novels-extra-remake-ab39de10";
        let ch177_url = "https://asurascans.com/comics/the-novels-extra-remake-ab39de10/chapter/177";

        let manga =
            AsuraScansSource::parse_manga_html(manga_url, &Html::parse_document(manga_html))
                .unwrap();
        assert_eq!(manga.title, "The Novel’s Extra");
        assert_eq!(manga.external_id.as_deref(), Some("the-novels-extra-remake-ab39de10"));
        assert_eq!(manga.author.as_deref(), Some("Jee Gab Song"));
        assert_eq!(manga.artist.as_deref(), Some("CARROTOON"));
        assert_eq!(manga.status.as_deref(), Some("ongoing"));
        assert_eq!(manga.manga_type.as_deref(), Some("manhwa"));
        assert_eq!(
            manga.genres.as_deref(),
            Some(&[
                "Action".to_string(),
                "Adventure".to_string(),
                "Fantasy".to_string(),
                "School Life".to_string()
            ][..])
        );

        let chapters =
            AsuraScansSource::parse_chapters_html(manga_url, &Html::parse_document(manga_html))
                .unwrap();
        assert_eq!(chapters.len(), 4);
        assert_eq!(chapters[1].id, "asura:the-novels-extra-remake:ch:177");
        assert_eq!(chapters[1].url, ch177_url);
        assert_eq!(chapters[1].title, "Chapter 177");
        assert_eq!(chapters[1].release_date.as_deref(), Some("last week"));
        assert_eq!(chapters[2].title, "Chapter 144 S4 Start");

        // Rotating hash suffix + updated relative date must yield the exact same canonical ID
        let rotated_url = "https://asurascans.com/comics/the-novels-extra-remake-9f02a1cc";
        let rotated_html = manga_html
            .replace("ab39de10", "9f02a1cc")
            .replace("last week", "2 weeks ago");
        let rotated_chapters = AsuraScansSource::parse_chapters_html(
            rotated_url,
            &Html::parse_document(&rotated_html),
        )
        .unwrap();
        assert_eq!(rotated_chapters.len(), 4);
        assert_eq!(rotated_chapters[1].id, chapters[1].id);
        assert_eq!(
            rotated_chapters[1].url,
            "https://asurascans.com/comics/the-novels-extra-remake-9f02a1cc/chapter/177"
        );
        assert_eq!(rotated_chapters[1].release_date.as_deref(), Some("2 weeks ago"));

        let err = AsuraScansSource::parse_chapters_html(
            manga_url,
            &Html::parse_document(&manga_html.replace("4 Chapters", "5 Chapters")),
        )
        .unwrap_err();
        assert!(err.contains("reports 5 chapters"));

        let reader =
            AsuraScansSource::parse_pages_html(ch177_url, ch177_url, &Html::parse_document(reader_html))
                .unwrap();
        assert_eq!(reader.pages.len(), 17);
        assert_eq!(reader.title.as_deref(), Some("Chapter 177"));
        assert_eq!(
            reader.prev_chapter_id.as_deref(),
            Some("https://asurascans.com/comics/the-novels-extra-remake-ab39de10/chapter/176")
        );
        assert_eq!(
            reader.next_chapter_id.as_deref(),
            Some("https://asurascans.com/comics/the-novels-extra-remake-ab39de10/chapter/178")
        );
    }
}
