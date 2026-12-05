use crate::database::{Database, UpsertChapterParams};
use crate::models::{
    AddSourceInput, CheckLog, CoverSyncResult, CreateMangaInput, CreateMangaResponse,
    DiagnosticResponse, ListMangasFilter, Manga, MangaDetailResponse, MarkPreviousResponse,
    MonitorConfigInput, MonitorRunResult, MonitoringStatus, NotificationItem, PreviewUrlResponse,
    ProbeReaderInput, ReaderChapterResponse, ReaderPreferences, ReaderProbeResponse,
    RegisteredSourceInfo, SearchResultItem, SetReadResponse, UpdateMangaInput,
    UpdatePreferencesInput,
};
use crate::services::cover_storage::{
    cache_existing_remote_covers, delete_local_cover_if_unused, ensure_local_cover,
    import_local_cover_file, save_cover_bytes,
};
use crate::services::monitoring::MonitoringService;
use crate::services::page_cache::{clear_cache, get_cache_stats as read_cache_stats, CacheStats};
use crate::services::safe_http::{safe_fetch, SafeFetchOptions};
use crate::services::security::{SecurityService, BLOCKED_AD_DOMAINS};
use crate::services::sources::mangadex::MangaDexSource;
use crate::services::sources::SourceRegistry;
use crate::services::sync::merge::normalize_sync_url;
use crate::services::sync::protocol::{
    DiscoveredPeer, PairWithDeviceInput, PairedDeviceInfo, SyncHistoryEntry, SyncRunSummary,
    SyncStatusResponse, UpdateSyncSettingsInput,
};
use crate::services::sync::SyncService;
use crate::utils::{
    canonical_chapter_key, normalize_http_url, normalize_input_url, now_millis, short_id,
};
use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use tauri::{AppHandle, State};

const DEFAULT_FALLBACK_COVER: &str =
    "https://images.unsplash.com/photo-1578632767115-351597cf2477?w=600&auto=format&fit=crop&q=80";

pub struct AppState {
    pub db: Arc<Database>,
    pub registry: Arc<SourceRegistry>,
    pub security: Arc<SecurityService>,
    pub monitoring: Arc<MonitoringService>,
    pub sync: Arc<SyncService>,
}

#[derive(Debug, Serialize)]
pub struct SuccessResponse {
    pub success: bool,
}

#[derive(Debug, Serialize)]
pub struct UpdateMangaResponse {
    pub success: bool,
    pub manga: Manga,
}

#[derive(Debug, Serialize)]
pub struct AddSourceResponse {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Serialize)]
pub struct RegisteredSourcesResponse {
    pub sources: Vec<RegisteredSourceInfo>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportCoverResponse {
    pub cover_url: String,
}

fn sanitize_string_list(items: Option<Vec<String>>) -> Vec<String> {
    items
        .unwrap_or_default()
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

// ==================== MANGAS & BIBLIOTECA ====================

#[tauri::command]
pub fn list_mangas(
    state: State<'_, AppState>,
    filter: Option<ListMangasFilter>,
) -> Result<Vec<Manga>, String> {
    let f = filter.unwrap_or_default();
    state.db.list_mangas(&f)
}

#[tauri::command]
pub fn get_manga(state: State<'_, AppState>, id: String) -> Result<MangaDetailResponse, String> {
    let manga = state
        .db
        .get_manga_by_id(&id)?
        .ok_or_else(|| "Obra não encontrada".to_string())?;
    let sources = state.db.get_sources_for_manga(&manga.id)?;
    let chapters = state.db.get_chapters_for_manga(&manga.id)?;
    let preferences = state
        .db
        .get_reader_preferences(&manga.id)?
        .unwrap_or_else(|| ReaderPreferences {
            manga_id: manga.id.clone(),
            reading_mode: if manga.manga_type == "webtoon" {
                "webtoon".to_string()
            } else {
                "single".to_string()
            },
            direction: if manga.manga_type == "webtoon" {
                "vertical".to_string()
            } else {
                "rtl".to_string()
            },
            night_filter: "none".to_string(),
            scroll_snap: 0,
            fit_mode: "fit_width".to_string(),
            auto_mark_read: 1,
            last_page: 1,
        });

    Ok(MangaDetailResponse {
        manga,
        sources,
        chapters,
        preferences,
    })
}

#[tauri::command]
pub async fn create_manga(
    state: State<'_, AppState>,
    input: CreateMangaInput,
) -> Result<CreateMangaResponse, String> {
    let raw_url = input.url.as_deref().unwrap_or("").trim();
    let url = if !raw_url.is_empty() {
        normalize_input_url(raw_url)
    } else {
        String::new()
    };
    let now = now_millis();

    let mut manga_title = input.title.unwrap_or_default().trim().to_string();
    let mut manga_desc = input.description.unwrap_or_default();
    let mut manga_cover = input.cover_url.unwrap_or_default().trim().to_string();
    let mut manga_type = input.manga_type.unwrap_or_default().trim().to_string();
    let mut manga_status = input.status.unwrap_or_default().trim().to_string();
    let mut manga_author = input.author.unwrap_or_default();
    let mut manga_artist = input.artist.unwrap_or_default();
    let mut manga_genres = sanitize_string_list(input.genres);
    let mut manga_alt_titles = sanitize_string_list(input.alt_titles);
    let mut main_url = if !url.is_empty() {
        normalize_http_url(&url)?
    } else {
        format!("custom://{now}")
    };

    let mut extracted_chapters = Vec::new();
    let mut source_name = "Manual".to_string();
    let mut source_type = "custom".to_string();

    if !url.is_empty() {
        if let Some((existing_id, existing_title)) = state.db.find_manga_by_main_url(&main_url)? {
            let chapters_count = state.db.count_chapters_for_manga(&existing_id)?;
            return Ok(CreateMangaResponse {
                id: existing_id,
                title: existing_title,
                chapters_count,
                existing: Some(true),
            });
        }

        let extractor = state.registry.get_source_for_url(&url)?;
        source_name = extractor.name().to_string();
        source_type = extractor.id().to_string();

        let extracted = extractor.extract_manga(&url).await.map_err(|e| {
            format!(
                "The {} adapter could not extract manga details: {e}",
                extractor.name()
            )
        })?;

        let candidate_main = if extracted.main_url.is_empty() {
            url.clone()
        } else {
            extracted.main_url.clone()
        };
        main_url = normalize_http_url(&candidate_main)?;
        if state.registry.get_source_for_url(&main_url)?.id() != extractor.id() {
            return Err(
                "The adapter returned a canonical manga URL for a different registered source."
                    .to_string(),
            );
        }

        if manga_title.is_empty() {
            manga_title = extracted.title;
        }
        if manga_desc.is_empty() {
            manga_desc = extracted.description.unwrap_or_default();
        }
        if manga_cover.is_empty() {
            manga_cover = extracted.cover_url.unwrap_or_default();
        }
        if manga_type.is_empty() {
            manga_type = extracted.manga_type.unwrap_or_default();
        }
        if manga_status.is_empty() {
            manga_status = extracted.status.unwrap_or_default();
        }
        if manga_author.is_empty() {
            manga_author = extracted.author.unwrap_or_default();
        }
        if manga_artist.is_empty() {
            manga_artist = extracted.artist.unwrap_or_default();
        }
        if let Some(g) = extracted.genres {
            if !g.is_empty() {
                manga_genres = g;
            }
        }
        if let Some(alts) = extracted.alt_titles {
            if !alts.is_empty() {
                manga_alt_titles = alts;
            }
        }

        if let Some((existing_id, existing_title)) = state.db.find_manga_by_main_url(&main_url)? {
            let chapters_count = state.db.count_chapters_for_manga(&existing_id)?;
            return Ok(CreateMangaResponse {
                id: existing_id,
                title: existing_title,
                chapters_count,
                existing: Some(true),
            });
        }

        extracted_chapters = extractor.extract_chapters(&url).await.map_err(|e| {
            format!(
                "The {} adapter could not extract chapters: {e}",
                extractor.name()
            )
        })?;
    }

    if manga_title.is_empty() {
        return Err("Título é obrigatório.".to_string());
    }

    if manga_type.is_empty() {
        manga_type = "manga".to_string();
    }
    if manga_status.is_empty() {
        manga_status = "ongoing".to_string();
    }
    if manga_cover.is_empty() {
        manga_cover = DEFAULT_FALLBACK_COVER.to_string();
    }

    let covers_dir = state.db.covers_dir();
    manga_cover = ensure_local_cover(&covers_dir, &state.security, Some(&manga_cover)).await;

    let mut normalized_chapters = Vec::new();
    let mut chapter_key_set = HashSet::new();
    for mut ch in extracted_chapters {
        let ch_url = normalize_http_url(&ch.url)?;
        if state.registry.get_source_for_url(&ch_url)?.id() != source_type {
            return Err(format!(
                "The {source_name} adapter returned a chapter URL belonging to a different source."
            ));
        }
        let key = canonical_chapter_key(
            Some(&source_type),
            Some(&ch.id),
            &ch_url,
            ch.chapter_number,
        );
        if chapter_key_set.insert(key) {
            ch.url = ch_url;
            normalized_chapters.push(ch);
        }
    }

    let manga_id = short_id("manga");
    let source_id = format!("src-{manga_id}");
    let mut max_chapter_number: Option<f64> = None;
    for ch in &normalized_chapters {
        if let Some(n) = ch.chapter_number {
            if max_chapter_number.map(|m| n > m).unwrap_or(true) {
                max_chapter_number = Some(n);
            }
        }
    }

    let genres_json = serde_json::to_string(&manga_genres).unwrap_or_else(|_| "[]".to_string());
    let alt_json = serde_json::to_string(&manga_alt_titles).unwrap_or_else(|_| "[]".to_string());
    let chapters_count = normalized_chapters.len();

    state.db.with_transaction(|tx| {
        tx.execute(
            "INSERT INTO mangas (id, title, description, cover_url, type, status, main_url, author, artist, genres_json, alt_titles_json, last_known_chapter_number, unread_count, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
            params![
                manga_id,
                manga_title,
                manga_desc,
                manga_cover,
                manga_type,
                manga_status,
                main_url,
                manga_author,
                manga_artist,
                genres_json,
                alt_json,
                max_chapter_number,
                chapters_count as i64,
                now,
                now
            ],
        )?;

        tx.execute(
            "INSERT INTO sources (id, manga_id, source_type, name, url, is_active, check_interval_minutes, last_checked_at, last_status, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 1, 30, ?6, 'ok', ?7, ?7)",
            params![source_id, manga_id, source_type, source_name, main_url, now, now],
        )?;

        let (mode, direction) = if manga_type == "webtoon" {
            ("webtoon", "vertical")
        } else {
            ("single", "rtl")
        };
        tx.execute(
            "INSERT INTO reader_preferences (manga_id, reading_mode, direction, night_filter, scroll_snap, fit_mode, auto_mark_read, last_page, updated_at)
             VALUES (?1, ?2, ?3, 'none', 0, 'fit_width', 1, 1, ?4)",
            params![manga_id, mode, direction, now],
        )?;

        for ch in &normalized_chapters {
            let title = if ch.title.is_empty() {
                &ch.chapter_number_text
            } else {
                &ch.title
            };
            Database::upsert_chapter_in_tx(
                tx,
                &UpsertChapterParams {
                    manga_id: &manga_id,
                    source_id: &source_id,
                    source_type: Some(&source_type),
                    adapter_chapter_id: Some(&ch.id),
                    title,
                    chapter_number: ch.chapter_number,
                    chapter_number_text: &ch.chapter_number_text,
                    volume: ch.volume.as_deref(),
                    url: &ch.url,
                    release_date: ch.release_date.as_deref(),
                    detected_at: now,
                },
            )?;
        }

        Ok(())
    })?;

    Ok(CreateMangaResponse {
        id: manga_id,
        title: manga_title,
        chapters_count,
        existing: None,
    })
}

#[tauri::command]
pub async fn update_manga(
    state: State<'_, AppState>,
    id: String,
    input: UpdateMangaInput,
) -> Result<UpdateMangaResponse, String> {
    let existing = state
        .db
        .get_manga_by_id(&id)?
        .ok_or_else(|| "Obra não encontrada".to_string())?;

    let updated_title = input
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| existing.title.clone());
    let updated_desc = input.description.unwrap_or_else(|| existing.description.clone());
    let raw_cover = input
        .cover_url
        .as_deref()
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| existing.cover_url.clone());

    let covers_dir = state.db.covers_dir();
    let updated_cover = if !raw_cover.is_empty() && raw_cover != existing.cover_url {
        ensure_local_cover(&covers_dir, &state.security, Some(&raw_cover)).await
    } else {
        raw_cover
    };

    let updated_type = input
        .manga_type
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| existing.manga_type.clone());
    let updated_status = input
        .status
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| existing.status.clone());
    let updated_author = input
        .author
        .unwrap_or_else(|| existing.author.clone().unwrap_or_default());
    let updated_artist = input
        .artist
        .unwrap_or_else(|| existing.artist.clone().unwrap_or_default());

    let updated_genres_vec = match input.genres {
        Some(g) => sanitize_string_list(Some(g)),
        None => existing.genres.clone(),
    };
    let updated_alt_vec = match input.alt_titles {
        Some(a) => sanitize_string_list(Some(a)),
        None => existing.alt_titles.clone(),
    };

    let genres_json =
        serde_json::to_string(&updated_genres_vec).unwrap_or_else(|_| "[]".to_string());
    let alt_json = serde_json::to_string(&updated_alt_vec).unwrap_or_else(|_| "[]".to_string());

    state.db.with_conn(|conn| {
        conn.execute(
            "UPDATE mangas
             SET title = ?1, description = ?2, cover_url = ?3, type = ?4, status = ?5,
                 author = ?6, artist = ?7, genres_json = ?8, alt_titles_json = ?9, updated_at = ?10
             WHERE id = ?11",
            params![
                updated_title,
                updated_desc,
                updated_cover,
                updated_type,
                updated_status,
                updated_author,
                updated_artist,
                genres_json,
                alt_json,
                now_millis(),
                id
            ],
        )?;
        Ok(())
    })?;

    if !existing.cover_url.is_empty() && existing.cover_url != updated_cover {
        let db_ref = &state.db;
        delete_local_cover_if_unused(&covers_dir, Some(&existing.cover_url), |local_url| {
            db_ref.count_mangas_with_cover(local_url).unwrap_or(0) > 0
        });
    }

    let manga = state
        .db
        .get_manga_by_id(&id)?
        .ok_or_else(|| "Obra não encontrada após atualização".to_string())?;
    Ok(UpdateMangaResponse {
        success: true,
        manga,
    })
}

#[tauri::command]
pub fn delete_manga(state: State<'_, AppState>, id: String) -> Result<SuccessResponse, String> {
    let existing = state.db.get_manga_by_id(&id)?;
    let existing_cover = existing.as_ref().map(|m| m.cover_url.clone());
    let canonical_ref = existing
        .as_ref()
        .map(|m| normalize_sync_url(&m.main_url))
        .filter(|u| !u.is_empty() && !u.starts_with("custom://"));
    let now = now_millis();

    state.db.with_transaction(|tx| {
        let device_id = Database::get_local_device_id_tx(tx)?;
        Database::record_tombstone_tx(
            tx,
            "manga",
            &id,
            canonical_ref.as_deref(),
            now,
            &device_id,
        )?;
        tx.execute("DELETE FROM mangas WHERE id = ?1", params![id])?;
        Ok(())
    })?;

    if let Some(cover) = existing_cover {
        if !cover.is_empty() {
            let covers_dir = state.db.covers_dir();
            let db_ref = &state.db;
            delete_local_cover_if_unused(&covers_dir, Some(&cover), |local_url| {
                db_ref.count_mangas_with_cover(local_url).unwrap_or(0) > 0
            });
        }
    }

    Ok(SuccessResponse { success: true })
}

#[tauri::command]
pub async fn refresh_manga(
    state: State<'_, AppState>,
    app_handle: AppHandle,
    id: String,
) -> Result<MonitorRunResult, String> {
    Ok(state
        .monitoring
        .run_verification_cycle(Some(&id), Some(&app_handle))
        .await)
}

// ==================== FONTES & REGISTRY ====================

#[tauri::command]
pub fn get_registered_sources(
    state: State<'_, AppState>,
) -> Result<RegisteredSourcesResponse, String> {
    Ok(RegisteredSourcesResponse {
        sources: state.registry.get_registered_sources(),
    })
}

#[tauri::command]
pub fn add_source(
    state: State<'_, AppState>,
    manga_id: String,
    input: AddSourceInput,
) -> Result<AddSourceResponse, String> {
    if input.url.trim().is_empty() {
        return Err("URL da fonte é obrigatória.".to_string());
    }
    let url = normalize_input_url(&input.url);
    let extractor = state.registry.get_source_for_url(&url)?;
    let source_id = short_id("src");
    let display_name = input
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| extractor.name().to_string());
    let interval = input.check_interval.unwrap_or(30).clamp(1, 1440);

    let now = now_millis();
    state.db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO sources (id, manga_id, source_type, name, url, is_active, check_interval_minutes, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6, ?7, ?7)",
            params![
                source_id,
                manga_id,
                extractor.id(),
                display_name,
                url,
                interval,
                now
            ],
        )?;
        Ok(())
    })?;

    Ok(AddSourceResponse {
        id: source_id,
        name: display_name,
    })
}

#[tauri::command]
pub fn delete_source(state: State<'_, AppState>, id: String) -> Result<SuccessResponse, String> {
    let now = now_millis();
    state.db.with_transaction(|tx| {
        let existing: Option<(String, String)> = tx
            .query_row(
                "SELECT manga_id, url FROM sources WHERE id = ?1",
                params![id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let device_id = Database::get_local_device_id_tx(tx)?;
        let canonical_ref = existing
            .as_ref()
            .map(|(_, url)| normalize_sync_url(url))
            .filter(|u| !u.is_empty());
        Database::record_tombstone_tx(
            tx,
            "source",
            &id,
            canonical_ref.as_deref(),
            now,
            &device_id,
        )?;
        tx.execute("DELETE FROM sources WHERE id = ?1", params![id])?;
        if let Some((manga_id, _)) = existing {
            let _ = Database::recompute_manga_stats_tx(tx, &manga_id);
        }
        Ok(())
    })?;
    Ok(SuccessResponse { success: true })
}

#[tauri::command]
pub async fn preview_url(
    state: State<'_, AppState>,
    url: String,
) -> Result<PreviewUrlResponse, String> {
    if url.trim().is_empty() {
        return Err("URL é obrigatória".to_string());
    }
    let normalized = normalize_input_url(&url);
    let extractor = state
        .registry
        .get_source_for_url(&normalized)
        .map_err(|e| format!("Falha na extração de metadados: {e}"))?;

    let (meta_res, ch_res) = tokio::join!(
        extractor.extract_manga(&normalized),
        extractor.extract_chapters(&normalized)
    );

    let mut warnings = Vec::new();
    let metadata = match meta_res {
        Ok(m) => {
            if let Some(ref w) = m.warnings {
                warnings.extend(w.iter().cloned());
            }
            Some(m)
        }
        Err(e) => {
            warnings.push(e);
            None
        }
    };

    let (chapters, chapters_failed) = match ch_res {
        Ok(list) => {
            for ch in &list {
                if let Some(ref w) = ch.warnings {
                    warnings.extend(w.iter().cloned());
                }
            }
            (list, false)
        }
        Err(e) => {
            warnings.push(e);
            (Vec::new(), true)
        }
    };

    let mut pages = None;
    let mut image_load_error: Option<String> = None;

    if let Some(sample_ch) = chapters.first() {
        match extractor.extract_pages(&sample_ch.url).await {
            Ok(p) => {
                if let Some(ref w) = p.warnings {
                    warnings.extend(w.iter().cloned());
                }
                if let Some(first_page) = p.pages.first() {
                    match safe_fetch(
                        &first_page.url,
                        SafeFetchOptions {
                            allowed_domains: None,
                            allow_subdomains: true,
                            blocked_domains: BLOCKED_AD_DOMAINS
                                .iter()
                                .map(|s| s.to_string())
                                .collect(),
                            timeout_ms: 8_000,
                            max_bytes: 6 * 1024 * 1024,
                            headers: vec![
                                ("Accept".into(), "image/*".into()),
                                ("User-Agent".into(), "MangaX/1.0 (+source health check)".into()),
                            ],
                        },
                    )
                    .await
                    {
                        Ok(img) => {
                            if !(200..300).contains(&img.status)
                                || !img.content_type.to_ascii_lowercase().starts_with("image/")
                            {
                                image_load_error = Some(format!(
                                    "First reader URL did not return an image (HTTP {}, {}).",
                                    img.status,
                                    if img.content_type.is_empty() {
                                        "unknown content type"
                                    } else {
                                        &img.content_type
                                    }
                                ));
                            }
                        }
                        Err(e) => image_load_error = Some(e),
                    }
                }
                pages = Some(p);
            }
            Err(e) => {
                warnings.push(e);
            }
        }
    }

    if let Some(ref e) = image_load_error {
        warnings.push(e.clone());
    }

    let sequence: Vec<f64> = chapters.iter().filter_map(|c| c.chapter_number).collect();
    let monotonic = sequence.len() < 2
        || sequence.windows(2).all(|w| w[1] >= w[0])
        || sequence.windows(2).all(|w| w[1] <= w[0]);

    let pages_len = pages.as_ref().map(|p| p.pages.len()).unwrap_or(0);
    let mut health = HashMap::new();
    health.insert(
        "metadata".to_string(),
        if metadata.as_ref().map(|m| !m.title.is_empty()).unwrap_or(false) {
            "working"
        } else if metadata.is_none() {
            "failed"
        } else {
            "needs-attention"
        }
        .to_string(),
    );
    health.insert(
        "cover".to_string(),
        if metadata
            .as_ref()
            .and_then(|m| m.cover_url.as_ref())
            .is_some()
        {
            "working"
        } else {
            "needs-attention"
        }
        .to_string(),
    );
    health.insert(
        "chapters".to_string(),
        if !chapters.is_empty() {
            "working"
        } else if chapters_failed {
            "failed"
        } else {
            "needs-attention"
        }
        .to_string(),
    );
    health.insert(
        "chapterNumbers".to_string(),
        if !chapters.is_empty() {
            "working"
        } else if chapters_failed {
            "failed"
        } else {
            "not-tested"
        }
        .to_string(),
    );
    health.insert(
        "chapterOrdering".to_string(),
        if sequence.len() > 1 {
            if monotonic { "working" } else { "needs-attention" }
        } else if !chapters.is_empty() {
            "needs-attention"
        } else {
            "not-tested"
        }
        .to_string(),
    );
    health.insert(
        "readerImages".to_string(),
        if pages_len > 0 {
            "working"
        } else if !chapters.is_empty() {
            "failed"
        } else {
            "not-tested"
        }
        .to_string(),
    );
    health.insert(
        "imageLoading".to_string(),
        if pages_len > 0 {
            if image_load_error.is_some() {
                "failed"
            } else {
                "working"
            }
        } else {
            "not-tested"
        }
        .to_string(),
    );
    health.insert(
        "imageOrdering".to_string(),
        if pages_len > 1 {
            "working"
        } else if pages_len == 1 {
            "needs-attention"
        } else {
            "not-tested"
        }
        .to_string(),
    );

    let chapters_count = chapters.len();
    Ok(PreviewUrlResponse {
        metadata,
        chapters,
        chapters_count,
        pages,
        health,
        warnings,
        source_name: extractor.name().to_string(),
        source_id: extractor.id().to_string(),
    })
}

#[tauri::command]
pub async fn search_mangadex(query: String) -> Result<Vec<SearchResultItem>, String> {
    MangaDexSource::search_titles(&query).await
}

// ==================== CONTROLE DE LEITURA ====================

#[tauri::command]
pub fn set_chapter_read(
    state: State<'_, AppState>,
    id: String,
    is_read: Option<bool>,
    last_page_read: Option<i64>,
) -> Result<SetReadResponse, String> {
    let chapter = state
        .db
        .get_chapter_by_id(&id)?
        .ok_or_else(|| "Capítulo não encontrado".to_string())?;

    let new_read_state: i64 = match is_read {
        Some(v) => {
            if v { 1 } else { 0 }
        }
        None => {
            if chapter.is_read != 0 { 0 } else { 1 }
        }
    };
    let now = now_millis();
    let read_at = if new_read_state == 1 { Some(now) } else { None };
    let page = last_page_read.unwrap_or_else(|| chapter.last_page_read.max(1));

    let unread_count = state.db.with_transaction(|tx| {
        tx.execute(
            "UPDATE chapters
             SET is_read = ?1, read_at = ?2, last_page_read = ?3, updated_at = ?4, read_updated_at = ?4
             WHERE id = ?5",
            params![new_read_state, read_at, page, now, chapter.id],
        )?;

        if new_read_state == 1 {
            tx.execute(
                "UPDATE mangas SET updated_at = ?1 WHERE id = ?2",
                params![now, chapter.manga_id],
            )?;
        }

        Database::recompute_manga_stats_tx(tx, &chapter.manga_id)
    })?;

    Ok(SetReadResponse {
        is_read: new_read_state == 1,
        unread_count,
    })
}

#[tauri::command]
pub fn mark_previous_as_read(
    state: State<'_, AppState>,
    id: String,
) -> Result<MarkPreviousResponse, String> {
    let chapter = state
        .db
        .get_chapter_by_id(&id)?
        .ok_or_else(|| "Capítulo não encontrado".to_string())?;
    let ordered = state.db.get_ordered_chapters_asc(&chapter.manga_id)?;
    let now = now_millis();

    let previous_ids: Vec<String> = match ordered.iter().position(|c| c.id == chapter.id) {
        Some(boundary) => ordered[..=boundary].iter().map(|c| c.id.clone()).collect(),
        None => Vec::new(),
    };

    let unread_count = state.db.with_transaction(|tx| {
        for prev_id in &previous_ids {
            tx.execute(
                "UPDATE chapters
                 SET is_read = 1, read_at = ?1, updated_at = ?1, read_updated_at = ?1
                 WHERE id = ?2",
                params![now, prev_id],
            )?;
        }

        tx.execute(
            "UPDATE mangas SET updated_at = ?1 WHERE id = ?2",
            params![now, chapter.manga_id],
        )?;

        Database::recompute_manga_stats_tx(tx, &chapter.manga_id)
    })?;

    Ok(MarkPreviousResponse {
        success: true,
        unread_count,
    })
}

#[tauri::command]
pub fn update_preferences(
    state: State<'_, AppState>,
    manga_id: String,
    input: UpdatePreferencesInput,
) -> Result<SuccessResponse, String> {
    let reading_mode = input.reading_mode.unwrap_or_else(|| "single".to_string());
    let direction = input.direction.unwrap_or_else(|| "rtl".to_string());
    let night_filter = input.night_filter.unwrap_or_else(|| "none".to_string());
    let scroll_snap: i64 = if input.scroll_snap.unwrap_or(false) { 1 } else { 0 };
    let fit_mode = input.fit_mode.unwrap_or_else(|| "fit_width".to_string());
    let auto_mark_read: i64 = if input.auto_mark_read.unwrap_or(true) { 1 } else { 0 };
    let last_page = input.last_page.unwrap_or(1).max(1);

    state.db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO reader_preferences (manga_id, reading_mode, direction, night_filter, scroll_snap, fit_mode, auto_mark_read, last_page, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(manga_id) DO UPDATE SET
               reading_mode = excluded.reading_mode,
               direction = excluded.direction,
               night_filter = excluded.night_filter,
               scroll_snap = excluded.scroll_snap,
               fit_mode = excluded.fit_mode,
               auto_mark_read = excluded.auto_mark_read,
               last_page = excluded.last_page,
               updated_at = excluded.updated_at",
            params![
                manga_id,
                reading_mode,
                direction,
                night_filter,
                scroll_snap,
                fit_mode,
                auto_mark_read,
                last_page,
                now_millis()
            ],
        )?;
        Ok(())
    })?;

    Ok(SuccessResponse { success: true })
}

// ==================== READER & COVERS ====================

#[tauri::command]
pub async fn get_chapter_pages(
    state: State<'_, AppState>,
    id: String,
) -> Result<ReaderChapterResponse, String> {
    let chapter = state
        .db
        .get_chapter_by_id(&id)?
        .ok_or_else(|| "Capítulo não encontrado".to_string())?;
    let manga = state
        .db
        .get_manga_by_id(&chapter.manga_id)?
        .ok_or_else(|| "Obra não encontrada".to_string())?;
    let preferences = state.db.get_reader_preferences(&chapter.manga_id)?;

    let ordered = state.db.get_ordered_chapters_asc(&chapter.manga_id)?;
    let idx = ordered.iter().position(|c| c.id == chapter.id);
    let prev_chapter = idx.and_then(|i| if i > 0 { Some(ordered[i - 1].clone()) } else { None });
    let next_chapter = idx.and_then(|i| {
        if i + 1 < ordered.len() {
            Some(ordered[i + 1].clone())
        } else {
            None
        }
    });

    let extractor = state.registry.get_source_for_url(&chapter.url)?;
    let target = if chapter.url.is_empty() {
        &chapter.id
    } else {
        &chapter.url
    };
    let result = extractor
        .extract_pages(target)
        .await
        .map_err(|e| format!("Erro ao carregar páginas: {e}"))?;

    if !result.pages.is_empty() {
        let count = result.pages.len() as i64;
        let now = now_millis();
        let _ = state.db.with_conn(|conn| {
            conn.execute(
                "UPDATE chapters SET total_pages = ?1, updated_at = ?2 WHERE id = ?3",
                params![count, now, chapter.id],
            )?;
            Ok(())
        });
    }

    Ok(ReaderChapterResponse {
        chapter,
        manga,
        preferences,
        pages: result.pages,
        next_chapter,
        prev_chapter,
    })
}

#[tauri::command]
pub async fn probe_reader(
    state: State<'_, AppState>,
    input: ProbeReaderInput,
) -> Result<ReaderProbeResponse, String> {
    let mut chapter_url = input.url.unwrap_or_default().trim().to_string();
    let mut chapter_title = "Reader probe".to_string();
    let mut manga_title: Option<String> = None;

    if let Some(ch_id) = input.chapter_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let chapter = state
            .db
            .get_chapter_by_id(ch_id)?
            .ok_or_else(|| "Chapter not found.".to_string())?;
        chapter_url = chapter.url.clone();
        chapter_title = if !chapter.chapter_number_text.is_empty() {
            chapter.chapter_number_text.clone()
        } else if !chapter.title.is_empty() {
            chapter.title.clone()
        } else {
            chapter_title
        };
        manga_title = state.db.get_manga_by_id(&chapter.manga_id)?.map(|m| m.title);
    }

    if chapter_url.is_empty() {
        return Err("A chapter URL or chapter ID is required.".to_string());
    }

    let started_at = now_millis();
    let extractor = state.registry.get_source_for_url(&chapter_url)?;
    let result = extractor.extract_pages(&chapter_url).await?;
    let first_page = result.pages.first().map(|p| p.url.clone());

    let mut proxy_working = false;
    if let Some(ref fp) = first_page {
        if let Ok(image) = safe_fetch(
            fp,
            SafeFetchOptions {
                allowed_domains: None,
                allow_subdomains: true,
                blocked_domains: BLOCKED_AD_DOMAINS.iter().map(|s| s.to_string()).collect(),
                timeout_ms: 8_000,
                max_bytes: 3 * 1024 * 1024,
                headers: vec![("User-Agent".into(), "MangaX/1.0 (+reader probe)".into())],
            },
        )
        .await
        {
            proxy_working = (200..300).contains(&image.status)
                && image.content_type.to_ascii_lowercase().starts_with("image/");
        }
    }

    let pages_count = result.pages.len();
    let message = if pages_count > 0 {
        format!("{pages_count} reader pages detected.")
    } else {
        "The selected source adapter returned no reader pages.".to_string()
    };

    Ok(ReaderProbeResponse {
        ok: pages_count > 0 && proxy_working,
        chapter_title,
        manga_title,
        chapter_url,
        source_name: extractor.name().to_string(),
        pages_count,
        latency_ms: now_millis() - started_at,
        proxy_working,
        first_page_preview_url: first_page,
        can_open_in_new_tab: true,
        message,
    })
}

#[tauri::command]
pub async fn sync_local_covers(state: State<'_, AppState>) -> Result<CoverSyncResult, String> {
    let covers_dir = state.db.covers_dir();
    let db_ref = &state.db;
    Ok(cache_existing_remote_covers(
        &covers_dir,
        &state.security,
        || db_ref.list_manga_covers(),
        |id, local_url| db_ref.update_manga_cover(id, local_url),
    )
    .await)
}

#[tauri::command]
pub async fn import_local_cover(
    state: State<'_, AppState>,
    file_path: String,
) -> Result<ImportCoverResponse, String> {
    let trimmed = file_path.trim();
    if trimmed.is_empty() {
        return Err("Caminho do arquivo de capa é obrigatório.".to_string());
    }
    let covers_dir = state.db.covers_dir();
    let source = PathBuf::from(trimmed);
    let local_url = tokio::task::spawn_blocking(move || import_local_cover_file(&covers_dir, &source))
        .await
        .map_err(|e| format!("Falha ao processar imagem local: {e}"))??;

    Ok(ImportCoverResponse {
        cover_url: local_url,
    })
}

#[tauri::command]
pub async fn import_local_cover_bytes(
    state: State<'_, AppState>,
    bytes: Vec<u8>,
) -> Result<ImportCoverResponse, String> {
    if bytes.is_empty() {
        return Err("Arquivo de imagem vazio.".to_string());
    }
    if bytes.len() > 15 * 1024 * 1024 {
        return Err("A imagem selecionada excede o limite de 15 MB.".to_string());
    }
    let covers_dir = state.db.covers_dir();
    let local_url = tokio::task::spawn_blocking(move || save_cover_bytes(&covers_dir, &bytes))
        .await
        .map_err(|e| format!("Falha ao processar imagem: {e}"))??;

    Ok(ImportCoverResponse {
        cover_url: local_url,
    })
}

#[tauri::command]
pub fn get_cache_stats(state: State<'_, AppState>) -> Result<CacheStats, String> {
    Ok(read_cache_stats(&state.db.page_cache_dir()))
}

#[tauri::command]
pub fn clear_page_cache(state: State<'_, AppState>) -> Result<usize, String> {
    clear_cache(&state.db.page_cache_dir())
}

// ==================== MONITORAMENTO & LOGS ====================

#[tauri::command]
pub fn get_monitor_status(state: State<'_, AppState>) -> Result<MonitoringStatus, String> {
    state.monitoring.get_status()
}

#[tauri::command]
pub async fn run_monitor(
    state: State<'_, AppState>,
    app_handle: AppHandle,
) -> Result<MonitorRunResult, String> {
    Ok(state
        .monitoring
        .run_verification_cycle(None, Some(&app_handle))
        .await)
}

#[tauri::command]
pub fn get_monitor_logs(state: State<'_, AppState>) -> Result<Vec<CheckLog>, String> {
    state.db.list_check_logs()
}

#[tauri::command]
pub fn update_monitor_config(
    state: State<'_, AppState>,
    input: MonitorConfigInput,
) -> Result<SuccessResponse, String> {
    state.monitoring.update_config(
        input.interval_minutes,
        input.concurrency,
        input.notifications_enabled,
    )?;
    Ok(SuccessResponse { success: true })
}

// ==================== NOTIFICAÇÕES & DIAGNÓSTICO ====================

#[tauri::command]
pub fn get_notifications(state: State<'_, AppState>) -> Result<Vec<NotificationItem>, String> {
    state.db.list_notifications()
}

#[tauri::command]
pub fn mark_notification_read(
    state: State<'_, AppState>,
    id: String,
) -> Result<SuccessResponse, String> {
    let now = now_millis();
    state.db.with_conn(|conn| {
        conn.execute(
            "UPDATE notifications SET is_read = 1, updated_at = ?1 WHERE id = ?2",
            params![now, id],
        )?;
        Ok(())
    })?;
    Ok(SuccessResponse { success: true })
}

#[tauri::command]
pub fn clear_notifications(state: State<'_, AppState>) -> Result<SuccessResponse, String> {
    let now = now_millis();
    state.db.with_transaction(|tx| {
        let device_id = Database::get_local_device_id_tx(tx)?;
        let ids: Vec<String> = {
            let mut stmt = tx.prepare("SELECT id FROM notifications")?;
            let rows = stmt
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            rows
        };
        for nid in ids {
            Database::record_tombstone_tx(tx, "notification", &nid, None, now, &device_id)?;
        }
        tx.execute("DELETE FROM notifications", [])?;
        Ok(())
    })?;
    Ok(SuccessResponse { success: true })
}

#[tauri::command]
pub async fn get_diagnostics(state: State<'_, AppState>) -> Result<DiagnosticResponse, String> {
    let health = state.registry.test_source_health().await;
    let security = state.security.get_blocked_stats();
    Ok(DiagnosticResponse { health, security })
}

// ==================== SINCRONIZAÇÃO EM REDE LOCAL (P2P LAN) ====================

#[tauri::command]
pub fn get_sync_status(state: State<'_, AppState>) -> Result<SyncStatusResponse, String> {
    state.sync.get_status()
}

#[tauri::command]
pub async fn start_sync_host(
    state: State<'_, AppState>,
    port: Option<u16>,
) -> Result<SyncStatusResponse, String> {
    state.sync.start_host(port).await
}

#[tauri::command]
pub fn stop_sync_host(state: State<'_, AppState>) -> Result<SyncStatusResponse, String> {
    state.sync.stop_host()
}

#[tauri::command]
pub fn refresh_pairing_token(state: State<'_, AppState>) -> Result<SyncStatusResponse, String> {
    state.sync.refresh_pairing_token()
}

#[tauri::command]
pub async fn discover_sync_peers(
    state: State<'_, AppState>,
) -> Result<Vec<DiscoveredPeer>, String> {
    state.sync.discover_peers().await
}

#[tauri::command]
pub async fn pair_with_device(
    state: State<'_, AppState>,
    input: PairWithDeviceInput,
) -> Result<PairedDeviceInfo, String> {
    state.sync.pair_with_device(input).await
}

#[tauri::command]
pub async fn sync_with_device(
    state: State<'_, AppState>,
    device_id: String,
    host: Option<String>,
    port: Option<u16>,
) -> Result<SyncRunSummary, String> {
    state.sync.sync_with_device(&device_id, host, port).await
}

#[tauri::command]
pub fn remove_paired_device(
    state: State<'_, AppState>,
    device_id: String,
) -> Result<SuccessResponse, String> {
    state.sync.remove_paired_device(&device_id)?;
    Ok(SuccessResponse { success: true })
}

#[tauri::command]
pub fn update_sync_settings(
    state: State<'_, AppState>,
    input: UpdateSyncSettingsInput,
) -> Result<SyncStatusResponse, String> {
    state.sync.update_settings(input)
}

#[tauri::command]
pub fn get_sync_history(state: State<'_, AppState>) -> Result<Vec<SyncHistoryEntry>, String> {
    state.sync.list_sync_history()
}
