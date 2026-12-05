use crate::database::Database;
use crate::services::cover_storage::{extract_local_cover_filename, resolve_local_cover_path};
use crate::services::sync::protocol::{
    MergeStats, SyncChapterRecord, SyncDeltaBundle, SyncMangaRecord, SyncMonitorConfigRecord,
    SyncNotificationRecord, SyncPreferenceRecord, SyncSourceRecord, SyncTombstoneRecord,
};
use crate::utils::{canonical_chapter_key, normalize_chapter_url_identity, now_millis};
use rusqlite::{params, OptionalExtension, Transaction};
use std::collections::{BTreeSet, HashMap, HashSet};

/// Small clock-skew overlap window (5 seconds) used on incremental sync so minor clock
/// differences between Desktop and Android never miss recently modified records.
const WATERMARK_OVERLAP_MS: i64 = 5_000;

const ALLOWED_MONITOR_CONFIG_KEYS: &[&str] = &[
    "check_interval_minutes",
    "concurrency_limit",
    "auto_mark_on_open",
    "auto_mark_threshold_percent",
    "notifications_enabled",
];

pub fn normalize_sync_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.starts_with("custom://") {
        return trimmed.to_string();
    }
    let normalized = normalize_chapter_url_identity(trimmed);
    if normalized.is_empty() {
        trimmed.to_ascii_lowercase()
    } else {
        normalized
    }
}

/// Build an incremental (or full when `since_watermark == 0`) sync delta bundle directly from
/// MangaX's persistent user-data SQLite tables.
///
/// Explicitly EXCLUDES device-local/temporary data: `check_logs`, `page_cache/`, `schema_migrations`,
/// and `sync_paired_devices` secrets.
pub fn build_delta_since(
    db: &Database,
    since_watermark: i64,
) -> Result<SyncDeltaBundle, String> {
    let effective_since = if since_watermark > 0 {
        (since_watermark - WATERMARK_OVERLAP_MS).max(0)
    } else {
        0
    };
    let generated_at = now_millis();

    db.with_conn(|conn| {
        let (device_id, device_name, platform): (String, String, String) = conn.query_row(
            "SELECT device_id, device_name, platform FROM sync_device_state WHERE id = 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;

        let mut chapters = Vec::new();
        {
            let mut stmt = conn.prepare(
                "SELECT id, manga_id, source_id, COALESCE(canonical_key, ''), COALESCE(title, ''),
                        chapter_number, chapter_number_text, volume, url, release_date, detected_at,
                        COALESCE(is_read, 0), read_at, COALESCE(last_page_read, 1), COALESCE(total_pages, 0),
                        COALESCE(updated_at, 0), COALESCE(read_updated_at, 0)
                 FROM chapters
                 WHERE (?1 = 0) OR (updated_at >= ?1) OR (read_updated_at >= ?1)",
            )?;
            let rows = stmt.query_map(params![effective_since], |row| {
                Ok(SyncChapterRecord {
                    id: row.get(0)?,
                    manga_id: row.get(1)?,
                    source_id: row.get(2)?,
                    canonical_key: row.get(3)?,
                    title: row.get(4)?,
                    chapter_number: row.get(5)?,
                    chapter_number_text: row.get(6)?,
                    volume: row.get(7)?,
                    url: row.get(8)?,
                    release_date: row.get(9)?,
                    detected_at: row.get(10)?,
                    is_read: row.get(11)?,
                    read_at: row.get(12)?,
                    last_page_read: row.get(13)?,
                    total_pages: row.get(14)?,
                    updated_at: row.get(15)?,
                    read_updated_at: row.get(16)?,
                })
            })?;
            for item in rows {
                chapters.push(item?);
            }
        }

        let mut preferences = Vec::new();
        {
            let mut stmt = conn.prepare(
                "SELECT manga_id, COALESCE(reading_mode, 'single'), COALESCE(direction, 'rtl'),
                        COALESCE(night_filter, 'none'), COALESCE(scroll_snap, 0),
                        COALESCE(fit_mode, 'fit_width'), COALESCE(auto_mark_read, 1),
                        COALESCE(last_page, 1), COALESCE(updated_at, 0)
                 FROM reader_preferences
                 WHERE (?1 = 0) OR (updated_at >= ?1)",
            )?;
            let rows = stmt.query_map(params![effective_since], |row| {
                Ok(SyncPreferenceRecord {
                    manga_id: row.get(0)?,
                    reading_mode: row.get(1)?,
                    direction: row.get(2)?,
                    night_filter: row.get(3)?,
                    scroll_snap: row.get(4)?,
                    fit_mode: row.get(5)?,
                    auto_mark_read: row.get(6)?,
                    last_page: row.get(7)?,
                    updated_at: row.get(8)?,
                })
            })?;
            for item in rows {
                preferences.push(item?);
            }
        }

        let mut notifications = Vec::new();
        {
            let mut stmt = conn.prepare(
                "SELECT id, manga_id, chapter_id, title, chapter_number_text, source_name,
                        detected_at, COALESCE(is_read, 0), COALESCE(updated_at, detected_at)
                 FROM notifications
                 WHERE (?1 = 0) OR (updated_at >= ?1) OR (detected_at >= ?1)
                 ORDER BY detected_at DESC
                 LIMIT 200",
            )?;
            let rows = stmt.query_map(params![effective_since], |row| {
                Ok(SyncNotificationRecord {
                    id: row.get(0)?,
                    manga_id: row.get(1)?,
                    chapter_id: row.get(2)?,
                    title: row.get(3)?,
                    chapter_number_text: row.get(4)?,
                    source_name: row.get(5)?,
                    detected_at: row.get(6)?,
                    is_read: row.get(7)?,
                    updated_at: row.get(8)?,
                })
            })?;
            for item in rows {
                notifications.push(item?);
            }
        }

        // Collect parent manga/source IDs referenced by delta children so FK resolution is always complete.
        let mut required_manga_ids: HashSet<String> = HashSet::new();
        let mut required_source_ids: HashSet<String> = HashSet::new();
        for ch in &chapters {
            required_manga_ids.insert(ch.manga_id.clone());
            required_source_ids.insert(ch.source_id.clone());
        }
        for pref in &preferences {
            required_manga_ids.insert(pref.manga_id.clone());
        }
        for notif in &notifications {
            required_manga_ids.insert(notif.manga_id.clone());
        }

        let mut sources = Vec::new();
        {
            let mut stmt = conn.prepare(
                "SELECT id, manga_id, source_type, name, url, COALESCE(is_active, 1),
                        COALESCE(check_interval_minutes, 30), created_at, COALESCE(updated_at, created_at)
                 FROM sources",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok(SyncSourceRecord {
                    id: row.get(0)?,
                    manga_id: row.get(1)?,
                    source_type: row.get(2)?,
                    name: row.get(3)?,
                    url: row.get(4)?,
                    is_active: row.get(5)?,
                    check_interval_minutes: row.get(6)?,
                    created_at: row.get(7)?,
                    updated_at: row.get(8)?,
                })
            })?;
            for item in rows {
                let src = item?;
                if effective_since == 0
                    || src.updated_at >= effective_since
                    || required_source_ids.contains(&src.id)
                {
                    required_manga_ids.insert(src.manga_id.clone());
                    sources.push(src);
                }
            }
        }

        let mut mangas = Vec::new();
        {
            let mut stmt = conn.prepare(
                "SELECT id, title, COALESCE(description, ''), COALESCE(cover_url, ''),
                        COALESCE(type, 'manga'), COALESCE(status, 'ongoing'), main_url,
                        author, artist, COALESCE(genres_json, '[]'), COALESCE(alt_titles_json, '[]'),
                        last_known_chapter_number, created_at, updated_at
                 FROM mangas",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok(SyncMangaRecord {
                    id: row.get(0)?,
                    title: row.get(1)?,
                    description: row.get(2)?,
                    cover_url: row.get(3)?,
                    manga_type: row.get(4)?,
                    status: row.get(5)?,
                    main_url: row.get(6)?,
                    author: row.get(7)?,
                    artist: row.get(8)?,
                    genres_json: row.get(9)?,
                    alt_titles_json: row.get(10)?,
                    last_known_chapter_number: row.get(11)?,
                    created_at: row.get(12)?,
                    updated_at: row.get(13)?,
                })
            })?;
            for item in rows {
                let m = item?;
                if effective_since == 0
                    || m.updated_at >= effective_since
                    || required_manga_ids.contains(&m.id)
                {
                    mangas.push(m);
                }
            }
        }

        let mut monitor_config = Vec::new();
        {
            let mut stmt = conn.prepare(
                "SELECT key, value, COALESCE(updated_at, 0)
                 FROM monitor_config
                 WHERE (?1 = 0) OR (updated_at >= ?1)",
            )?;
            let rows = stmt.query_map(params![effective_since], |row| {
                Ok(SyncMonitorConfigRecord {
                    key: row.get(0)?,
                    value: row.get(1)?,
                    updated_at: row.get(2)?,
                })
            })?;
            for item in rows {
                let cfg = item?;
                if ALLOWED_MONITOR_CONFIG_KEYS.contains(&cfg.key.as_str()) {
                    monitor_config.push(cfg);
                }
            }
        }

        let mut tombstones = Vec::new();
        {
            let mut stmt = conn.prepare(
                "SELECT entity_type, entity_id, canonical_ref, deleted_at, device_id
                 FROM sync_tombstones
                 WHERE (?1 = 0) OR (deleted_at >= ?1)",
            )?;
            let rows = stmt.query_map(params![effective_since], |row| {
                Ok(SyncTombstoneRecord {
                    entity_type: row.get(0)?,
                    entity_id: row.get(1)?,
                    canonical_ref: row.get(2)?,
                    deleted_at: row.get(3)?,
                    device_id: row.get(4)?,
                })
            })?;
            for item in rows {
                tombstones.push(item?);
            }
        }

        Ok(SyncDeltaBundle {
            device_id,
            device_name,
            platform,
            since_watermark,
            generated_at,
            mangas,
            sources,
            chapters,
            preferences,
            monitor_config,
            notifications,
            tombstones,
        })
    })
}

/// Atomically merge a remote device's delta bundle into the local SQLite database.
///
/// Uses per-entity deduplication and domain-aware conflict resolution:
/// - **Mangas**: matched by `id` or normalized `main_url` (non-custom); LWW by `updated_at` with
///   deterministic device-id tie-breaker and non-empty field preservation; stats recomputed.
/// - **Sources**: matched by `id` or `(resolved_manga_id, normalized url)`; syncs user settings
///   without clobbering local runtime scrape status/errors.
/// - **Chapters**: matched by `(resolved_manga_id, resolved_source_id, canonical_key)`; preserves
///   explicit `read_updated_at` toggles and prefers union-read + furthest page when concurrent.
/// - **Reader Preferences**: per-manga LWW by `updated_at`.
/// - **Monitor Config**: allowlisted per-key LWW by `updated_at`.
/// - **Notifications**: matched by `id` or `(manga_id, chapter_id)`; monotonic read (`max(is_read)`).
/// - **Tombstones**: deletions win over records older than `deleted_at`; recreating/editing newer
///   records supersedes an older tombstone.
pub fn apply_remote_delta(
    db: &Database,
    local_device_id: &str,
    remote: &SyncDeltaBundle,
) -> Result<MergeStats, String> {
    let covers_dir = db.covers_dir();

    db.with_transaction(|tx| {
        let mut stats = MergeStats::default();
        let mut affected_mangas: HashSet<String> = HashSet::new();

        // 1. Apply and store remote tombstones first
        for tomb in &remote.tombstones {
            if !matches!(
                tomb.entity_type.as_str(),
                "manga" | "source" | "chapter" | "notification"
            ) {
                continue;
            }
            Database::record_tombstone_tx(
                tx,
                &tomb.entity_type,
                &tomb.entity_id,
                tomb.canonical_ref.as_deref(),
                tomb.deleted_at,
                &tomb.device_id,
            )?;

            match tomb.entity_type.as_str() {
                "manga" => {
                    if let Some((local_id, local_updated)) =
                        find_local_manga_for_tombstone(tx, &tomb.entity_id, tomb.canonical_ref.as_deref())?
                    {
                        if local_updated <= tomb.deleted_at {
                            tx.execute("DELETE FROM mangas WHERE id = ?1", params![local_id])?;
                            stats.tombstones_applied += 1;
                        } else {
                            stats.conflicts_resolved += 1;
                        }
                    }
                }
                "source" => {
                    if let Some((local_id, manga_id, local_updated)) =
                        find_local_source_for_tombstone(tx, &tomb.entity_id, tomb.canonical_ref.as_deref())?
                    {
                        if local_updated <= tomb.deleted_at {
                            tx.execute("DELETE FROM sources WHERE id = ?1", params![local_id])?;
                            affected_mangas.insert(manga_id);
                            stats.tombstones_applied += 1;
                        } else {
                            stats.conflicts_resolved += 1;
                        }
                    }
                }
                "notification" => {
                    let local_updated: Option<i64> = tx
                        .query_row(
                            "SELECT COALESCE(updated_at, detected_at) FROM notifications WHERE id = ?1",
                            params![tomb.entity_id],
                            |row| row.get(0),
                        )
                        .optional()?;
                    if let Some(lu) = local_updated {
                        if lu <= tomb.deleted_at {
                            tx.execute("DELETE FROM notifications WHERE id = ?1", params![tomb.entity_id])?;
                            stats.tombstones_applied += 1;
                        }
                    }
                }
                _ => {}
            }
        }

        // 2. Merge Mangas (building remote_manga_id -> local_manga_id map)
        let mut manga_id_map: HashMap<String, String> = HashMap::new();
        for rm in &remote.mangas {
            if rm.id.trim().is_empty() || rm.title.trim().is_empty() {
                continue;
            }
            let norm_url = normalize_sync_url(&rm.main_url);
            let canonical_ref = if !norm_url.is_empty() && !norm_url.starts_with("custom://") {
                Some(norm_url.as_str())
            } else {
                None
            };

            if is_tombstoned_newer(tx, "manga", &rm.id, canonical_ref, rm.updated_at)? {
                stats.conflicts_resolved += 1;
                continue;
            }

            let existing = find_local_manga(tx, &rm.id, canonical_ref)?;
            match existing {
                None => {
                    tx.execute(
                        "INSERT INTO mangas (
                            id, title, description, cover_url, type, status, main_url,
                            author, artist, genres_json, alt_titles_json,
                            last_known_chapter_number, unread_count, created_at, updated_at
                         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, 0, ?13, ?14)",
                        params![
                            rm.id,
                            rm.title,
                            rm.description,
                            rm.cover_url,
                            rm.manga_type,
                            rm.status,
                            rm.main_url,
                            rm.author,
                            rm.artist,
                            rm.genres_json,
                            rm.alt_titles_json,
                            rm.last_known_chapter_number,
                            rm.created_at,
                            rm.updated_at,
                        ],
                    )?;
                    manga_id_map.insert(rm.id.clone(), rm.id.clone());
                    affected_mangas.insert(rm.id.clone());
                    stats.mangas_merged += 1;
                }
                Some(local) => {
                    manga_id_map.insert(rm.id.clone(), local.id.clone());
                    let remote_wins = rm.updated_at > local.updated_at
                        || (rm.updated_at == local.updated_at
                            && remote.device_id.as_str() > local_device_id);

                    let changed = rm.title != local.title
                        || rm.description != local.description
                        || rm.cover_url != local.cover_url
                        || rm.manga_type != local.manga_type
                        || rm.status != local.status
                        || rm.author != local.author
                        || rm.artist != local.artist
                        || rm.genres_json != local.genres_json
                        || rm.alt_titles_json != local.alt_titles_json;

                    if changed {
                        if rm.updated_at != local.updated_at {
                            stats.conflicts_resolved += 1;
                        }
                        let (w, l) = if remote_wins { (rm, &local) } else { (&local, rm) };
                        let merged_title = non_empty_or(&w.title, &l.title);
                        let merged_desc = non_empty_or(&w.description, &l.description);
                        let merged_cover = pick_preferred_cover(&w.cover_url, &l.cover_url);
                        let merged_type = non_empty_or(&w.manga_type, &l.manga_type);
                        let merged_status = non_empty_or(&w.status, &l.status);
                        let merged_author = opt_non_empty_or(&w.author, &l.author);
                        let merged_artist = opt_non_empty_or(&w.artist, &l.artist);
                        let merged_genres = non_empty_json_array_or(&w.genres_json, &l.genres_json);
                        let merged_alts =
                            non_empty_json_array_or(&w.alt_titles_json, &l.alt_titles_json);
                        let merged_last_known = match (local.last_known_chapter_number, rm.last_known_chapter_number) {
                            (Some(a), Some(b)) => Some(a.max(b)),
                            (Some(a), None) => Some(a),
                            (None, Some(b)) => Some(b),
                            (None, None) => None,
                        };
                        let merged_updated = local.updated_at.max(rm.updated_at);
                        let merged_created = local.created_at.min(rm.created_at);

                        tx.execute(
                            "UPDATE mangas
                             SET title = ?1, description = ?2, cover_url = ?3, type = ?4, status = ?5,
                                 author = ?6, artist = ?7, genres_json = ?8, alt_titles_json = ?9,
                                 last_known_chapter_number = ?10, created_at = ?11, updated_at = ?12
                             WHERE id = ?13",
                            params![
                                merged_title,
                                merged_desc,
                                merged_cover,
                                merged_type,
                                merged_status,
                                merged_author,
                                merged_artist,
                                merged_genres,
                                merged_alts,
                                merged_last_known,
                                merged_created,
                                merged_updated,
                                local.id,
                            ],
                        )?;
                        affected_mangas.insert(local.id.clone());
                        stats.mangas_merged += 1;
                    }
                }
            }
        }

        // 3. Merge Sources (building remote_source_id -> local_source_id map)
        let mut source_id_map: HashMap<String, String> = HashMap::new();
        for rs in &remote.sources {
            if rs.id.trim().is_empty() || rs.url.trim().is_empty() {
                continue;
            }
            let Some(resolved_manga_id) = resolve_manga_id(tx, &manga_id_map, &rs.manga_id)? else {
                continue;
            };
            let norm_url = normalize_sync_url(&rs.url);
            let canonical_ref = if !norm_url.is_empty() {
                Some(norm_url.as_str())
            } else {
                None
            };
            if is_tombstoned_newer(tx, "source", &rs.id, canonical_ref, rs.updated_at)? {
                stats.conflicts_resolved += 1;
                continue;
            }

            let existing = find_local_source(tx, &rs.id, &resolved_manga_id, &norm_url)?;
            match existing {
                None => {
                    tx.execute(
                        "INSERT INTO sources (
                            id, manga_id, source_type, name, url, is_active,
                            check_interval_minutes, last_status, created_at, updated_at
                         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'ok', ?8, ?9)",
                        params![
                            rs.id,
                            resolved_manga_id,
                            rs.source_type,
                            rs.name,
                            rs.url,
                            rs.is_active,
                            rs.check_interval_minutes.clamp(1, 1440),
                            rs.created_at,
                            rs.updated_at,
                        ],
                    )?;
                    source_id_map.insert(rs.id.clone(), rs.id.clone());
                    affected_mangas.insert(resolved_manga_id);
                    stats.sources_merged += 1;
                }
                Some(local) => {
                    source_id_map.insert(rs.id.clone(), local.id.clone());
                    let remote_wins = rs.updated_at > local.updated_at
                        || (rs.updated_at == local.updated_at
                            && remote.device_id.as_str() > local_device_id);
                    if remote_wins
                        && (rs.source_type != local.source_type
                            || rs.name != local.name
                            || rs.url != local.url
                            || rs.is_active != local.is_active
                            || rs.check_interval_minutes != local.check_interval_minutes)
                    {
                        tx.execute(
                            "UPDATE sources
                             SET source_type = ?1, name = ?2, url = ?3, is_active = ?4,
                                 check_interval_minutes = ?5, updated_at = ?6
                             WHERE id = ?7",
                            params![
                                rs.source_type,
                                rs.name,
                                rs.url,
                                rs.is_active,
                                rs.check_interval_minutes.clamp(1, 1440),
                                rs.updated_at,
                                local.id,
                            ],
                        )?;
                        stats.sources_merged += 1;
                        stats.conflicts_resolved += 1;
                    }
                }
            }
        }

        // 4. Merge Chapters with reading-progress-safe conflict resolution
        let mut chapter_id_map: HashMap<String, String> = HashMap::new();
        for rc in &remote.chapters {
            if rc.id.trim().is_empty() || rc.url.trim().is_empty() {
                continue;
            }
            let Some(resolved_manga_id) = resolve_manga_id(tx, &manga_id_map, &rc.manga_id)? else {
                continue;
            };
            let Some(resolved_source_id) =
                resolve_source_id(tx, &source_id_map, &rc.source_id, &resolved_manga_id)?
            else {
                continue;
            };

            let source_type: Option<String> = tx
                .query_row(
                    "SELECT source_type FROM sources WHERE id = ?1",
                    params![resolved_source_id],
                    |row| row.get(0),
                )
                .optional()?;

            let mut canonical_key = rc.canonical_key.trim().to_string();
            if canonical_key.is_empty() {
                canonical_key = canonical_chapter_key(
                    source_type.as_deref(),
                    None,
                    &rc.url,
                    rc.chapter_number,
                );
            }
            if canonical_key.is_empty() {
                canonical_key = rc.url.trim().to_ascii_lowercase();
            }

            let existing = find_local_chapter(
                tx,
                &resolved_manga_id,
                &resolved_source_id,
                &canonical_key,
                &rc.id,
            )?;

            match existing {
                None => {
                    // Ensure no ID collision with a chapter belonging to another manga/source
                    let id_taken: bool = tx
                        .query_row(
                            "SELECT 1 FROM chapters WHERE id = ?1",
                            params![rc.id],
                            |_| Ok(true),
                        )
                        .optional()?
                        .unwrap_or(false);
                    let target_id = if id_taken {
                        crate::utils::short_id("ch-sync")
                    } else {
                        rc.id.clone()
                    };

                    tx.execute(
                        "INSERT INTO chapters (
                            id, manga_id, source_id, title, chapter_number, chapter_number_text,
                            volume, url, release_date, detected_at, is_read, read_at,
                            last_page_read, total_pages, canonical_key, updated_at, read_updated_at
                         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
                        params![
                            target_id,
                            resolved_manga_id,
                            resolved_source_id,
                            rc.title,
                            rc.chapter_number,
                            rc.chapter_number_text,
                            rc.volume,
                            rc.url,
                            rc.release_date,
                            rc.detected_at,
                            if rc.is_read != 0 { 1 } else { 0 },
                            rc.read_at,
                            rc.last_page_read.max(1),
                            rc.total_pages.max(0),
                            canonical_key,
                            rc.updated_at,
                            rc.read_updated_at,
                        ],
                    )?;
                    chapter_id_map.insert(rc.id.clone(), target_id);
                    affected_mangas.insert(resolved_manga_id);
                    stats.chapters_merged += 1;
                }
                Some(local) => {
                    chapter_id_map.insert(rc.id.clone(), local.id.clone());

                    // Domain-specific reading state merge:
                    // 1) If one device has a strictly newer explicit read toggle (`read_updated_at`),
                    //    honor that explicit user intent (supports intentional mark-as-unread).
                    // 2) If timestamps are equal or both represent reading progress, prefer read=1
                    //    and furthest page so reading progress is never lost across devices.
                    let (merged_is_read, merged_read_at, merged_last_page, merged_read_updated, read_conflict) =
                        merge_chapter_reading_state(&local, rc);

                    let meta_remote_wins = rc.updated_at > local.updated_at
                        || (rc.updated_at == local.updated_at
                            && remote.device_id.as_str() > local_device_id);
                    let merged_title = if meta_remote_wins {
                        non_empty_or(&rc.title, &local.title)
                    } else {
                        non_empty_or(&local.title, &rc.title)
                    };
                    let merged_ch_num = if meta_remote_wins {
                        rc.chapter_number.or(local.chapter_number)
                    } else {
                        local.chapter_number.or(rc.chapter_number)
                    };
                    let merged_ch_text = if meta_remote_wins {
                        non_empty_or(&rc.chapter_number_text, &local.chapter_number_text)
                    } else {
                        non_empty_or(&local.chapter_number_text, &rc.chapter_number_text)
                    };
                    let merged_vol = if meta_remote_wins {
                        opt_non_empty_or(&rc.volume, &local.volume)
                    } else {
                        opt_non_empty_or(&local.volume, &rc.volume)
                    };
                    let merged_url = if meta_remote_wins {
                        non_empty_or(&rc.url, &local.url)
                    } else {
                        non_empty_or(&local.url, &rc.url)
                    };
                    let merged_release = if meta_remote_wins {
                        opt_non_empty_or(&rc.release_date, &local.release_date)
                    } else {
                        opt_non_empty_or(&local.release_date, &rc.release_date)
                    };
                    let merged_detected_at = local.detected_at.min(rc.detected_at);
                    let merged_total_pages = local.total_pages.max(rc.total_pages).max(0);
                    let merged_updated_at = local.updated_at.max(rc.updated_at).max(merged_read_updated);

                    let changed = merged_is_read != local.is_read
                        || merged_read_at != local.read_at
                        || merged_last_page != local.last_page_read
                        || merged_read_updated != local.read_updated_at
                        || merged_title != local.title
                        || merged_ch_text != local.chapter_number_text
                        || merged_url != local.url
                        || merged_total_pages != local.total_pages;

                    if changed {
                        tx.execute(
                            "UPDATE chapters
                             SET title = ?1, chapter_number = ?2, chapter_number_text = ?3,
                                 volume = ?4, url = ?5, release_date = ?6, detected_at = ?7,
                                 is_read = ?8, read_at = ?9, last_page_read = ?10,
                                 total_pages = ?11, updated_at = ?12, read_updated_at = ?13
                             WHERE id = ?14",
                            params![
                                merged_title,
                                merged_ch_num,
                                merged_ch_text,
                                merged_vol,
                                merged_url,
                                merged_release,
                                merged_detected_at,
                                merged_is_read,
                                merged_read_at,
                                merged_last_page,
                                merged_total_pages,
                                merged_updated_at,
                                merged_read_updated,
                                local.id,
                            ],
                        )?;
                        affected_mangas.insert(resolved_manga_id);
                        stats.chapters_merged += 1;
                        if read_conflict {
                            stats.conflicts_resolved += 1;
                        }
                    }
                }
            }
        }

        // 5. Merge Reader Preferences (per-manga LWW)
        for rp in &remote.preferences {
            let Some(resolved_manga_id) = resolve_manga_id(tx, &manga_id_map, &rp.manga_id)? else {
                continue;
            };
            let local_updated: Option<i64> = tx
                .query_row(
                    "SELECT COALESCE(updated_at, 0) FROM reader_preferences WHERE manga_id = ?1",
                    params![resolved_manga_id],
                    |row| row.get(0),
                )
                .optional()?;

            let should_apply = match local_updated {
                None => true,
                Some(lu) => {
                    rp.updated_at > lu
                        || (rp.updated_at == lu && remote.device_id.as_str() > local_device_id)
                }
            };

            if should_apply {
                if local_updated.is_some() {
                    stats.conflicts_resolved += 1;
                }
                tx.execute(
                    "INSERT INTO reader_preferences (
                        manga_id, reading_mode, direction, night_filter, scroll_snap,
                        fit_mode, auto_mark_read, last_page, updated_at
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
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
                        resolved_manga_id,
                        sanitize_reading_mode(&rp.reading_mode),
                        sanitize_direction(&rp.direction),
                        sanitize_night_filter(&rp.night_filter),
                        if rp.scroll_snap != 0 { 1 } else { 0 },
                        sanitize_fit_mode(&rp.fit_mode),
                        if rp.auto_mark_read != 0 { 1 } else { 0 },
                        rp.last_page.max(1),
                        rp.updated_at,
                    ],
                )?;
                stats.preferences_merged += 1;
            }
        }

        // 6. Merge Monitor Config (allowlisted per-key LWW)
        for cfg in &remote.monitor_config {
            if !ALLOWED_MONITOR_CONFIG_KEYS.contains(&cfg.key.as_str()) {
                continue;
            }
            let local: Option<(String, i64)> = tx
                .query_row(
                    "SELECT value, COALESCE(updated_at, 0) FROM monitor_config WHERE key = ?1",
                    params![cfg.key],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;

            let should_apply = match local {
                None => true,
                Some((ref val, lu)) => {
                    val != &cfg.value
                        && (cfg.updated_at > lu
                            || (cfg.updated_at == lu
                                && remote.device_id.as_str() > local_device_id))
                }
            };

            if should_apply {
                if local.is_some() {
                    stats.conflicts_resolved += 1;
                }
                tx.execute(
                    "INSERT INTO monitor_config (key, value, updated_at)
                     VALUES (?1, ?2, ?3)
                     ON CONFLICT(key) DO UPDATE SET
                       value = excluded.value,
                       updated_at = excluded.updated_at",
                    params![cfg.key, cfg.value, cfg.updated_at],
                )?;
                stats.config_merged += 1;
            }
        }

        // 7. Merge Notifications (monotonic read: once read on either device, stays read)
        for rn in &remote.notifications {
            if rn.id.trim().is_empty() {
                continue;
            }
            if is_tombstoned_newer(tx, "notification", &rn.id, None, rn.updated_at)? {
                continue;
            }
            let Some(resolved_manga_id) = resolve_manga_id(tx, &manga_id_map, &rn.manga_id)? else {
                continue;
            };
            let resolved_chapter_id = chapter_id_map
                .get(&rn.chapter_id)
                .cloned()
                .unwrap_or_else(|| rn.chapter_id.clone());

            let existing: Option<(String, i64, i64)> = tx
                .query_row(
                    "SELECT id, COALESCE(is_read, 0), COALESCE(updated_at, detected_at)
                     FROM notifications
                     WHERE id = ?1 OR (manga_id = ?2 AND chapter_id = ?3)
                     LIMIT 1",
                    params![rn.id, resolved_manga_id, resolved_chapter_id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .optional()?;

            match existing {
                None => {
                    tx.execute(
                        "INSERT INTO notifications (
                            id, manga_id, chapter_id, title, chapter_number_text,
                            source_name, detected_at, is_read, updated_at
                         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                        params![
                            rn.id,
                            resolved_manga_id,
                            resolved_chapter_id,
                            rn.title,
                            rn.chapter_number_text,
                            rn.source_name,
                            rn.detected_at,
                            if rn.is_read != 0 { 1 } else { 0 },
                            rn.updated_at,
                        ],
                    )?;
                    stats.notifications_merged += 1;
                }
                Some((local_id, local_is_read, local_updated)) => {
                    let merged_read = if local_is_read != 0 || rn.is_read != 0 { 1 } else { 0 };
                    let merged_updated = local_updated.max(rn.updated_at);
                    if merged_read != local_is_read {
                        tx.execute(
                            "UPDATE notifications SET is_read = ?1, updated_at = ?2 WHERE id = ?3",
                            params![merged_read, merged_updated, local_id],
                        )?;
                        stats.notifications_merged += 1;
                    }
                }
            }
        }

        // 8. Recompute derived stats (`unread_count`, `last_read_*`, `last_known_chapter_number`)
        for manga_id in &affected_mangas {
            let exists: bool = tx
                .query_row(
                    "SELECT 1 FROM mangas WHERE id = ?1",
                    params![manga_id],
                    |_| Ok(true),
                )
                .optional()?
                .unwrap_or(false);
            if exists {
                Database::recompute_manga_stats_tx(tx, manga_id)?;
            }
        }

        // 9. Identify any local cover WebP files referenced by mangas that are missing on disk
        let mut missing_covers = BTreeSet::new();
        {
            let mut stmt = tx.prepare("SELECT cover_url FROM mangas WHERE cover_url LIKE '/api/covers/%'")?;
            let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
            for item in rows {
                let url = item?;
                if let Some(filename) = extract_local_cover_filename(Some(&url)) {
                    if let Some(path) = resolve_local_cover_path(&covers_dir, &filename) {
                        if !path.exists() {
                            missing_covers.insert(filename);
                        }
                    }
                }
            }
        }
        stats.missing_cover_filenames = missing_covers.into_iter().collect();

        Ok(stats)
    })
}

fn merge_chapter_reading_state(
    local: &SyncChapterRecord,
    remote: &SyncChapterRecord,
) -> (i64, Option<i64>, i64, i64, bool) {
    let local_read = local.is_read != 0;
    let remote_read = remote.is_read != 0;
    let local_ts = local.read_updated_at;
    let remote_ts = remote.read_updated_at;

    // Both agree on read/unread -> keep furthest page & latest read_at
    if local_read == remote_read {
        let merged_read_at = match (local.read_at, remote.read_at) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        let merged_page = local.last_page_read.max(remote.last_page_read).max(1);
        let merged_ts = local_ts.max(remote_ts);
        return (
            if local_read { 1 } else { 0 },
            if local_read { merged_read_at } else { None },
            merged_page,
            merged_ts,
            false,
        );
    }

    // Disagreement between read and unread:
    // If one side has a strictly newer explicit toggle timestamp (`read_updated_at`), honor it.
    // Otherwise (both 0 or identical timestamps), prefer `is_read = 1` so reading progress isn't lost.
    if remote_ts > local_ts {
        let page = if remote_read {
            local.last_page_read.max(remote.last_page_read).max(1)
        } else {
            remote.last_page_read.max(1)
        };
        (
            if remote_read { 1 } else { 0 },
            if remote_read { remote.read_at.or(local.read_at) } else { None },
            page,
            remote_ts,
            true,
        )
    } else if local_ts > remote_ts {
        let page = if local_read {
            local.last_page_read.max(remote.last_page_read).max(1)
        } else {
            local.last_page_read.max(1)
        };
        (
            if local_read { 1 } else { 0 },
            if local_read { local.read_at.or(remote.read_at) } else { None },
            page,
            local_ts,
            true,
        )
    } else {
        // Equal timestamps: prefer read=1 and furthest page
        let merged_read_at = match (local.read_at, remote.read_at) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        (
            1,
            merged_read_at,
            local.last_page_read.max(remote.last_page_read).max(1),
            local_ts.max(remote_ts),
            true,
        )
    }
}

fn is_tombstoned_newer(
    tx: &Transaction<'_>,
    entity_type: &str,
    entity_id: &str,
    canonical_ref: Option<&str>,
    record_updated_at: i64,
) -> Result<bool, rusqlite::Error> {
    let by_id: Option<i64> = tx
        .query_row(
            "SELECT deleted_at FROM sync_tombstones WHERE entity_type = ?1 AND entity_id = ?2",
            params![entity_type, entity_id],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(deleted_at) = by_id {
        if deleted_at >= record_updated_at {
            return Ok(true);
        }
    }
    if let Some(cref) = canonical_ref {
        if !cref.is_empty() {
            let by_ref: Option<i64> = tx
                .query_row(
                    "SELECT MAX(deleted_at) FROM sync_tombstones
                     WHERE entity_type = ?1 AND canonical_ref = ?2",
                    params![entity_type, cref],
                    |row| row.get(0),
                )
                .optional()?
                .flatten();
            if let Some(deleted_at) = by_ref {
                if deleted_at >= record_updated_at {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

fn find_local_manga_for_tombstone(
    tx: &Transaction<'_>,
    entity_id: &str,
    canonical_ref: Option<&str>,
) -> Result<Option<(String, i64)>, rusqlite::Error> {
    let by_id = tx
        .query_row(
            "SELECT id, updated_at FROM mangas WHERE id = ?1",
            params![entity_id],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
        )
        .optional()?;
    if by_id.is_some() {
        return Ok(by_id);
    }
    if let Some(cref) = canonical_ref {
        let mut stmt = tx.prepare("SELECT id, main_url, updated_at FROM mangas")?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })?;
        for item in rows {
            let (id, url, updated_at) = item?;
            if !url.starts_with("custom://") && normalize_sync_url(&url) == cref {
                return Ok(Some((id, updated_at)));
            }
        }
    }
    Ok(None)
}

fn find_local_source_for_tombstone(
    tx: &Transaction<'_>,
    entity_id: &str,
    canonical_ref: Option<&str>,
) -> Result<Option<(String, String, i64)>, rusqlite::Error> {
    let by_id = tx
        .query_row(
            "SELECT id, manga_id, COALESCE(updated_at, created_at) FROM sources WHERE id = ?1",
            params![entity_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    if by_id.is_some() {
        return Ok(by_id);
    }
    if let Some(cref) = canonical_ref {
        let mut stmt =
            tx.prepare("SELECT id, manga_id, url, COALESCE(updated_at, created_at) FROM sources")?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
            ))
        })?;
        for item in rows {
            let (id, manga_id, url, updated_at) = item?;
            if normalize_sync_url(&url) == cref {
                return Ok(Some((id, manga_id, updated_at)));
            }
        }
    }
    Ok(None)
}

fn find_local_manga(
    tx: &Transaction<'_>,
    remote_id: &str,
    canonical_url: Option<&str>,
) -> Result<Option<SyncMangaRecord>, rusqlite::Error> {
    let map_row = |row: &rusqlite::Row<'_>| {
        Ok(SyncMangaRecord {
            id: row.get(0)?,
            title: row.get(1)?,
            description: row.get(2)?,
            cover_url: row.get(3)?,
            manga_type: row.get(4)?,
            status: row.get(5)?,
            main_url: row.get(6)?,
            author: row.get(7)?,
            artist: row.get(8)?,
            genres_json: row.get(9)?,
            alt_titles_json: row.get(10)?,
            last_known_chapter_number: row.get(11)?,
            created_at: row.get(12)?,
            updated_at: row.get(13)?,
        })
    };

    let by_id = tx
        .query_row(
            "SELECT id, title, COALESCE(description, ''), COALESCE(cover_url, ''),
                    COALESCE(type, 'manga'), COALESCE(status, 'ongoing'), main_url,
                    author, artist, COALESCE(genres_json, '[]'), COALESCE(alt_titles_json, '[]'),
                    last_known_chapter_number, created_at, updated_at
             FROM mangas WHERE id = ?1",
            params![remote_id],
            map_row,
        )
        .optional()?;
    if by_id.is_some() {
        return Ok(by_id);
    }

    if let Some(cref) = canonical_url {
        let mut stmt = tx.prepare(
            "SELECT id, title, COALESCE(description, ''), COALESCE(cover_url, ''),
                    COALESCE(type, 'manga'), COALESCE(status, 'ongoing'), main_url,
                    author, artist, COALESCE(genres_json, '[]'), COALESCE(alt_titles_json, '[]'),
                    last_known_chapter_number, created_at, updated_at
             FROM mangas",
        )?;
        let rows = stmt.query_map([], map_row)?;
        for item in rows {
            let m = item?;
            if !m.main_url.starts_with("custom://") && normalize_sync_url(&m.main_url) == cref {
                return Ok(Some(m));
            }
        }
    }
    Ok(None)
}

fn find_local_source(
    tx: &Transaction<'_>,
    remote_id: &str,
    resolved_manga_id: &str,
    norm_url: &str,
) -> Result<Option<SyncSourceRecord>, rusqlite::Error> {
    let map_row = |row: &rusqlite::Row<'_>| {
        Ok(SyncSourceRecord {
            id: row.get(0)?,
            manga_id: row.get(1)?,
            source_type: row.get(2)?,
            name: row.get(3)?,
            url: row.get(4)?,
            is_active: row.get(5)?,
            check_interval_minutes: row.get(6)?,
            created_at: row.get(7)?,
            updated_at: row.get(8)?,
        })
    };

    let by_id = tx
        .query_row(
            "SELECT id, manga_id, source_type, name, url, COALESCE(is_active, 1),
                    COALESCE(check_interval_minutes, 30), created_at, COALESCE(updated_at, created_at)
             FROM sources WHERE id = ?1",
            params![remote_id],
            map_row,
        )
        .optional()?;
    if let Some(src) = by_id {
        if src.manga_id == resolved_manga_id {
            return Ok(Some(src));
        }
    }

    let mut stmt = tx.prepare(
        "SELECT id, manga_id, source_type, name, url, COALESCE(is_active, 1),
                COALESCE(check_interval_minutes, 30), created_at, COALESCE(updated_at, created_at)
         FROM sources WHERE manga_id = ?1",
    )?;
    let rows = stmt.query_map(params![resolved_manga_id], map_row)?;
    for item in rows {
        let src = item?;
        if normalize_sync_url(&src.url) == norm_url {
            return Ok(Some(src));
        }
    }
    Ok(None)
}

fn find_local_chapter(
    tx: &Transaction<'_>,
    manga_id: &str,
    source_id: &str,
    canonical_key: &str,
    remote_id: &str,
) -> Result<Option<SyncChapterRecord>, rusqlite::Error> {
    let map_row = |row: &rusqlite::Row<'_>| {
        Ok(SyncChapterRecord {
            id: row.get(0)?,
            manga_id: row.get(1)?,
            source_id: row.get(2)?,
            canonical_key: row.get(3)?,
            title: row.get(4)?,
            chapter_number: row.get(5)?,
            chapter_number_text: row.get(6)?,
            volume: row.get(7)?,
            url: row.get(8)?,
            release_date: row.get(9)?,
            detected_at: row.get(10)?,
            is_read: row.get(11)?,
            read_at: row.get(12)?,
            last_page_read: row.get(13)?,
            total_pages: row.get(14)?,
            updated_at: row.get(15)?,
            read_updated_at: row.get(16)?,
        })
    };

    let by_key = tx
        .query_row(
            "SELECT id, manga_id, source_id, COALESCE(canonical_key, ''), COALESCE(title, ''),
                    chapter_number, chapter_number_text, volume, url, release_date, detected_at,
                    COALESCE(is_read, 0), read_at, COALESCE(last_page_read, 1), COALESCE(total_pages, 0),
                    COALESCE(updated_at, 0), COALESCE(read_updated_at, 0)
             FROM chapters
             WHERE manga_id = ?1 AND source_id = ?2 AND canonical_key = ?3",
            params![manga_id, source_id, canonical_key],
            map_row,
        )
        .optional()?;
    if by_key.is_some() {
        return Ok(by_key);
    }

    tx.query_row(
        "SELECT id, manga_id, source_id, COALESCE(canonical_key, ''), COALESCE(title, ''),
                chapter_number, chapter_number_text, volume, url, release_date, detected_at,
                COALESCE(is_read, 0), read_at, COALESCE(last_page_read, 1), COALESCE(total_pages, 0),
                COALESCE(updated_at, 0), COALESCE(read_updated_at, 0)
         FROM chapters
         WHERE id = ?1 AND manga_id = ?2",
        params![remote_id, manga_id],
        map_row,
    )
    .optional()
}

fn resolve_manga_id(
    tx: &Transaction<'_>,
    map: &HashMap<String, String>,
    remote_manga_id: &str,
) -> Result<Option<String>, rusqlite::Error> {
    if let Some(mapped) = map.get(remote_manga_id) {
        return Ok(Some(mapped.clone()));
    }
    tx.query_row(
        "SELECT id FROM mangas WHERE id = ?1",
        params![remote_manga_id],
        |row| row.get(0),
    )
    .optional()
}

fn resolve_source_id(
    tx: &Transaction<'_>,
    map: &HashMap<String, String>,
    remote_source_id: &str,
    resolved_manga_id: &str,
) -> Result<Option<String>, rusqlite::Error> {
    if let Some(mapped) = map.get(remote_source_id) {
        return Ok(Some(mapped.clone()));
    }
    let exact: Option<String> = tx
        .query_row(
            "SELECT id FROM sources WHERE id = ?1 AND manga_id = ?2",
            params![remote_source_id, resolved_manga_id],
            |row| row.get(0),
        )
        .optional()?;
    if exact.is_some() {
        return Ok(exact);
    }
    // Fallback to primary source of the resolved manga if the source was merged earlier
    tx.query_row(
        "SELECT id FROM sources WHERE manga_id = ?1 ORDER BY created_at ASC LIMIT 1",
        params![resolved_manga_id],
        |row| row.get(0),
    )
    .optional()
}

fn non_empty_or(primary: &str, fallback: &str) -> String {
    if !primary.trim().is_empty() {
        primary.to_string()
    } else {
        fallback.to_string()
    }
}

fn opt_non_empty_or(primary: &Option<String>, fallback: &Option<String>) -> Option<String> {
    match primary {
        Some(v) if !v.trim().is_empty() => Some(v.clone()),
        _ => fallback.clone(),
    }
}

fn non_empty_json_array_or(primary: &str, fallback: &str) -> String {
    let trimmed = primary.trim();
    if !trimmed.is_empty() && trimmed != "[]" {
        trimmed.to_string()
    } else if !fallback.trim().is_empty() {
        fallback.trim().to_string()
    } else {
        "[]".to_string()
    }
}

fn pick_preferred_cover(primary: &str, fallback: &str) -> String {
    if !primary.trim().is_empty() {
        primary.trim().to_string()
    } else {
        fallback.trim().to_string()
    }
}

fn sanitize_reading_mode(v: &str) -> &str {
    match v {
        "single" | "double" | "webtoon" => v,
        _ => "single",
    }
}

fn sanitize_direction(v: &str) -> &str {
    match v {
        "rtl" | "ltr" | "vertical" => v,
        _ => "rtl",
    }
}

fn sanitize_night_filter(v: &str) -> &str {
    match v {
        "none" | "sepia" | "dark" | "dim" => v,
        _ => "none",
    }
}

fn sanitize_fit_mode(v: &str) -> &str {
    match v {
        "fit_width" | "fit_height" | "original" => v,
        _ => "fit_width",
    }
}
