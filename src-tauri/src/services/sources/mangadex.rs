use crate::models::{ChapterMetadata, ChapterPagesResult, MangaMetadata, PageImage, SearchResultItem};
use crate::services::safe_http::{safe_fetch, SafeFetchOptions};
use crate::services::sources::types::MangaSource;
use crate::utils::MANGADEX_UUID_RE;
use async_trait::async_trait;
use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::Value;
use std::collections::HashMap;
use url::Url;

const API_BASE: &str = "https://api.mangadex.org";

static PATH_UUID_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)(?:title|chapter)/([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})")
        .unwrap()
});

pub struct MangaDexSource;

impl MangaDexSource {
    fn extract_id_from_url(raw: &str) -> Result<String, String> {
        let trimmed = raw.trim();
        if MANGADEX_UUID_RE.is_match(trimmed) {
            return Ok(trimmed.to_string());
        }
        if let Some(caps) = PATH_UUID_RE.captures(trimmed) {
            if let Some(m) = caps.get(1) {
                return Ok(m.as_str().to_string());
            }
        }
        Err("URL inválida do MangaDex. Não foi possível identificar o UUID da obra.".to_string())
    }

    async fn fetch_json(url: &str) -> Result<Value, String> {
        let response = safe_fetch(
            url,
            SafeFetchOptions {
                allowed_domains: Some(vec!["api.mangadex.org".to_string()]),
                allow_subdomains: false,
                blocked_domains: Vec::new(),
                timeout_ms: 12_000,
                max_bytes: 8 * 1024 * 1024,
                headers: vec![
                    ("Accept".into(), "application/json".into()),
                    (
                        "User-Agent".into(),
                        "MangaX/1.0 (+desktop manga library)".into(),
                    ),
                ],
            },
        )
        .await?;

        if !(200..300).contains(&response.status) {
            return Err(format!("MangaDex API returned HTTP {}.", response.status));
        }
        serde_json::from_slice(&response.body)
            .map_err(|_| "MangaDex API returned invalid JSON.".to_string())
    }

    fn pick_localized(obj: &Value, fallback: &str) -> String {
        if let Some(map) = obj.as_object() {
            for key in ["pt-br", "en", "ja-ro"] {
                if let Some(val) = map.get(key).and_then(Value::as_str) {
                    if !val.trim().is_empty() {
                        return val.to_string();
                    }
                }
            }
            for val in map.values() {
                if let Some(s) = val.as_str() {
                    if !s.trim().is_empty() {
                        return s.to_string();
                    }
                }
            }
        }
        fallback.to_string()
    }

    pub async fn search_titles(query: &str) -> Result<Vec<SearchResultItem>, String> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        let encoded = urlencoding::encode(trimmed);
        let url = format!("{API_BASE}/manga?title={encoded}&limit=6&includes[]=cover_art");
        let data = Self::fetch_json(&url).await?;
        let mut results = Vec::new();

        if let Some(items) = data.get("data").and_then(Value::as_array) {
            for item in items {
                let Some(id) = item.get("id").and_then(Value::as_str) else {
                    continue;
                };
                let attr = item.get("attributes").unwrap_or(&Value::Null);
                let rels = item.get("relationships").and_then(Value::as_array);
                let title = Self::pick_localized(attr.get("title").unwrap_or(&Value::Null), "Sem Título");
                let description = attr
                    .get("description")
                    .and_then(|d| d.get("en"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();

                let cover_file = rels
                    .and_then(|list| {
                        list.iter().find(|r| r.get("type").and_then(Value::as_str) == Some("cover_art"))
                    })
                    .and_then(|r| r.get("attributes"))
                    .and_then(|a| a.get("fileName"))
                    .and_then(Value::as_str);

                let cover_url = cover_file
                    .map(|f| format!("https://uploads.mangadex.org/covers/{id}/{f}.256.jpg"))
                    .unwrap_or_default();

                let orig_lang = attr.get("originalLanguage").and_then(Value::as_str).unwrap_or("");
                let manga_type = if orig_lang == "ko" { "manhwa" } else { "manga" }.to_string();

                results.push(SearchResultItem {
                    id: id.to_string(),
                    title,
                    description,
                    cover_url,
                    manga_type,
                    url: format!("https://mangadex.org/title/{id}"),
                });
            }
        }
        Ok(results)
    }
}

#[async_trait]
impl MangaSource for MangaDexSource {
    fn id(&self) -> &'static str {
        "mangadex"
    }

    fn name(&self) -> &'static str {
        "MangaDex (API Oficial)"
    }

    fn base_url(&self) -> &'static str {
        "https://mangadex.org"
    }

    fn domains(&self) -> Vec<String> {
        vec!["mangadex.org".to_string()]
    }

    fn allow_subdomains(&self) -> bool {
        true
    }

    fn can_handle(&self, url: &str) -> bool {
        if let Ok(parsed) = Url::parse(url) {
            if let Some(host) = parsed.host_str() {
                let h = host.to_ascii_lowercase();
                return h == "mangadex.org" || h.ends_with(".mangadex.org");
            }
            false
        } else {
            MANGADEX_UUID_RE.is_match(url.trim())
        }
    }

    async fn extract_manga(&self, url: &str) -> Result<MangaMetadata, String> {
        let manga_id = Self::extract_id_from_url(url)?;
        let data = Self::fetch_json(&format!(
            "{API_BASE}/manga/{manga_id}?includes[]=cover_art&includes[]=author&includes[]=artist"
        ))
        .await?;

        let attributes = data
            .get("data")
            .and_then(|d| d.get("attributes"))
            .ok_or_else(|| "MangaDex response was missing manga attributes.".to_string())?;
        let relationships = data
            .get("data")
            .and_then(|d| d.get("relationships"))
            .and_then(Value::as_array);

        let title = Self::pick_localized(attributes.get("title").unwrap_or(&Value::Null), "Sem Título");
        let description = Self::pick_localized(attributes.get("description").unwrap_or(&Value::Null), "");

        let cover_file = relationships
            .and_then(|list| {
                list.iter().find(|r| r.get("type").and_then(Value::as_str) == Some("cover_art"))
            })
            .and_then(|r| r.get("attributes"))
            .and_then(|a| a.get("fileName"))
            .and_then(Value::as_str);

        let cover_url = cover_file
            .map(|f| format!("https://uploads.mangadex.org/covers/{manga_id}/{f}.512.jpg"))
            .unwrap_or_else(|| {
                "https://images.unsplash.com/photo-1578632767115-351597cf2477?w=600&auto=format&fit=crop&q=80".to_string()
            });

        let author = relationships
            .and_then(|list| list.iter().find(|r| r.get("type").and_then(Value::as_str) == Some("author")))
            .and_then(|r| r.get("attributes"))
            .and_then(|a| a.get("name"))
            .and_then(Value::as_str)
            .map(ToString::to_string);

        let artist = relationships
            .and_then(|list| list.iter().find(|r| r.get("type").and_then(Value::as_str) == Some("artist")))
            .and_then(|r| r.get("attributes"))
            .and_then(|a| a.get("name"))
            .and_then(Value::as_str)
            .map(ToString::to_string);

        let orig_lang = attributes
            .get("originalLanguage")
            .and_then(Value::as_str)
            .unwrap_or("");
        let mut manga_type = match orig_lang {
            "ko" => "manhwa",
            "zh" | "zh-hk" => "manhua",
            _ => "manga",
        };

        let tags: Vec<String> = attributes
            .get("tags")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|t| {
                        t.get("attributes")
                            .and_then(|a| a.get("name"))
                            .and_then(|n| n.get("en"))
                            .and_then(Value::as_str)
                            .map(ToString::to_string)
                    })
                    .collect()
            })
            .unwrap_or_default();

        if tags.iter().any(|t| t == "Long Strip" || t == "Web Comic") {
            manga_type = if orig_lang == "ko" { "manhwa" } else { "webtoon" };
        }

        let status = match attributes.get("status").and_then(Value::as_str) {
            Some("completed") => "completed",
            Some("hiatus") => "hiatus",
            _ => "ongoing",
        };

        Ok(MangaMetadata {
            id: None,
            title,
            alt_titles: None,
            description: Some(description),
            cover_url: Some(cover_url),
            manga_type: Some(manga_type.to_string()),
            status: Some(status.to_string()),
            author,
            artist,
            main_url: format!("https://mangadex.org/title/{manga_id}"),
            external_id: Some(manga_id),
            genres: Some(tags.into_iter().take(5).collect()),
            warnings: None,
        })
    }

    async fn extract_chapters(&self, url_or_external_id: &str) -> Result<Vec<ChapterMetadata>, String> {
        let manga_id = Self::extract_id_from_url(url_or_external_id)?;
        let data = Self::fetch_json(&format!(
            "{API_BASE}/manga/{manga_id}/feed?translatedLanguage[]=pt-br&translatedLanguage[]=en&limit=100&order[chapter]=desc&order[volume]=desc&includes[]=scanlation_group"
        ))
        .await?;

        let mut chapters_map: HashMap<String, ChapterMetadata> = HashMap::new();
        if let Some(items) = data.get("data").and_then(Value::as_array) {
            for item in items {
                let Some(id) = item.get("id").and_then(Value::as_str) else {
                    continue;
                };
                if chapters_map.contains_key(id) {
                    continue;
                }
                let attr = item.get("attributes").unwrap_or(&Value::Null);
                let chapter_str = attr.get("chapter").and_then(Value::as_str);
                let chapter_number = chapter_str
                    .and_then(|s| s.parse::<f64>().ok())
                    .filter(|n| n.is_finite());
                let raw_title = attr.get("title").and_then(Value::as_str).unwrap_or("");
                let ch_text = if let Some(ch) = chapter_str {
                    format!("Capítulo {ch}")
                } else if !raw_title.is_empty() {
                    raw_title.to_string()
                } else {
                    "Capítulo Extra".to_string()
                };
                let full_title = if !raw_title.is_empty() {
                    format!("{ch_text}: {raw_title}")
                } else {
                    ch_text.clone()
                };
                let release_date = attr
                    .get("publishAt")
                    .and_then(Value::as_str)
                    .and_then(|s| s.split('T').next())
                    .map(ToString::to_string);

                chapters_map.insert(
                    id.to_string(),
                    ChapterMetadata {
                        id: id.to_string(),
                        manga_id: None,
                        source_id: None,
                        title: full_title,
                        chapter_number,
                        chapter_number_text: ch_text,
                        volume: attr.get("volume").and_then(Value::as_str).map(ToString::to_string),
                        url: format!("https://mangadex.org/chapter/{id}"),
                        release_date,
                        language: attr
                            .get("translatedLanguage")
                            .and_then(Value::as_str)
                            .map(ToString::to_string),
                        pages_count: attr.get("pages").and_then(Value::as_i64),
                        subtitle: None,
                        source_position: None,
                        warnings: None,
                    },
                );
            }
        }

        let mut chapters: Vec<ChapterMetadata> = chapters_map.into_values().collect();
        chapters.sort_by(|a, b| match (a.chapter_number, b.chapter_number) {
            (None, None) => a.url.cmp(&b.url),
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (Some(_), None) => std::cmp::Ordering::Less,
            (Some(x), Some(y)) => y
                .partial_cmp(&x)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.url.cmp(&b.url)),
        });
        Ok(chapters)
    }

    async fn extract_pages(&self, chapter_url_or_id: &str) -> Result<ChapterPagesResult, String> {
        let chapter_id = Self::extract_id_from_url(chapter_url_or_id)?;
        let json = Self::fetch_json(&format!("{API_BASE}/at-home/server/{chapter_id}")).await?;
        let base_url = json
            .get("baseUrl")
            .and_then(Value::as_str)
            .ok_or_else(|| "MangaDex at-home response missing baseUrl.".to_string())?;
        let hash = json
            .get("chapter")
            .and_then(|c| c.get("hash"))
            .and_then(Value::as_str)
            .ok_or_else(|| "MangaDex at-home response missing chapter hash.".to_string())?;
        let files = json
            .get("chapter")
            .and_then(|c| c.get("data"))
            .and_then(Value::as_array)
            .ok_or_else(|| "MangaDex at-home response missing chapter data.".to_string())?;

        let pages = files
            .iter()
            .filter_map(Value::as_str)
            .enumerate()
            .map(|(i, file_name)| PageImage {
                index: i + 1,
                url: format!("{base_url}/data/{hash}/{file_name}"),
                width: None,
                height: None,
            })
            .collect();

        Ok(ChapterPagesResult {
            chapter_id,
            pages,
            title: None,
            chapter_number_text: None,
            next_chapter_id: None,
            prev_chapter_id: None,
            warnings: None,
        })
    }
}
