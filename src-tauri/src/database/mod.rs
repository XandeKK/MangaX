use crate::models::{
    AdjacentChapter, Chapter, CheckLog, ListMangasFilter, Manga, NotificationItem,
    ReaderPreferences, Source,
};
use crate::utils::{
    canonical_chapter_key, now_millis, parse_json_string_array, short_id, stable_url_hash,
};
use rusqlite::{params, Connection, OptionalExtension, Row, Transaction};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const MIGRATION_001: &str = include_str!("../../migrations/001_initial_schema.sql");
const MIGRATION_002: &str = include_str!("../../migrations/002_source_parsers.sql");
const MIGRATION_003: &str = include_str!("../../migrations/003_manga_genres_alt_titles.sql");
const MIGRATION_004: &str = include_str!("../../migrations/004_parser_test_columns.sql");
const MIGRATION_005: &str = include_str!("../../migrations/005_nullable_chapter_number.sql");
const MIGRATION_006: &str = include_str!("../../migrations/006_retire_parser_configs.sql");
const MIGRATION_007: &str = include_str!("../../migrations/007_chapter_canonical_key.sql");
const MIGRATION_008: &str = include_str!("../../migrations/008_local_sync.sql");

#[derive(Debug, Clone)]
pub struct UpsertChapterParams<'a> {
    pub manga_id: &'a str,
    pub source_id: &'a str,
    pub source_type: Option<&'a str>,
    pub adapter_chapter_id: Option<&'a str>,
    pub title: &'a str,
    pub chapter_number: Option<f64>,
    pub chapter_number_text: &'a str,
    pub volume: Option<&'a str>,
    pub url: &'a str,
    pub release_date: Option<&'a str>,
    pub detected_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpsertChapterResult {
    pub inserted: bool,
    pub chapter_id: String,
    pub canonical_key: String,
}

#[derive(Debug, Clone)]
struct ChapterDedupRow {
    id: String,
    manga_id: String,
    source_id: String,
    source_type: Option<String>,
    title: Option<String>,
    chapter_number: Option<f64>,
    chapter_number_text: String,
    volume: Option<String>,
    url: String,
    release_date: Option<String>,
    detected_at: i64,
    is_read: i64,
    read_at: Option<i64>,
    last_page_read: i64,
    total_pages: i64,
    canonical_key: Option<String>,
}

pub struct Database {
    conn: Mutex<Connection>,
    data_dir: PathBuf,
}

impl Database {
    pub fn open(data_dir: PathBuf) -> Result<Self, String> {
        fs::create_dir_all(&data_dir)
            .map_err(|e| format!("Failed to create app data directory: {e}"))?;
        let covers_dir = data_dir.join("covers");
        fs::create_dir_all(&covers_dir)
            .map_err(|e| format!("Failed to create covers directory: {e}"))?;

        let db_path = data_dir.join("manga_x.sqlite");
        Self::migrate_legacy_data_if_present(&data_dir, &db_path);

        let conn = Connection::open(&db_path)
            .map_err(|e| format!("Failed to open SQLite database: {e}"))?;

        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA journal_mode = WAL;
             PRAGMA busy_timeout = 5000;",
        )
        .map_err(|e| format!("Failed to configure SQLite pragmas: {e}"))?;

        let db = Self {
            conn: Mutex::new(conn),
            data_dir,
        };
        db.apply_migrations()?;
        db.seed_initial_data()?;
        Ok(db)
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn covers_dir(&self) -> PathBuf {
        self.data_dir.join("covers")
    }

    pub fn page_cache_dir(&self) -> PathBuf {
        self.data_dir.join("page_cache")
    }

    /// Preserve existing `./data/manga_x.sqlite` and `./data/covers/*` when upgrading from the web app.
    fn migrate_legacy_data_if_present(target_dir: &Path, target_db_path: &Path) {
        if target_db_path.exists() {
            return;
        }
        let Ok(cwd) = std::env::current_dir() else {
            return;
        };
        let legacy_dir = cwd.join("data");
        if legacy_dir == target_dir {
            return;
        }
        let legacy_db = legacy_dir.join("manga_x.sqlite");
        if legacy_db.is_file() {
            let _ = fs::copy(&legacy_db, target_db_path);
        }
        let legacy_covers = legacy_dir.join("covers");
        if legacy_covers.is_dir() {
            let target_covers = target_dir.join("covers");
            let _ = fs::create_dir_all(&target_covers);
            if let Ok(entries) = fs::read_dir(&legacy_covers) {
                for entry in entries.flatten() {
                    let src = entry.path();
                    if src.is_file() {
                        if let Some(name) = src.file_name() {
                            let dest = target_covers.join(name);
                            if !dest.exists() {
                                let _ = fs::copy(&src, &dest);
                            }
                        }
                    }
                }
            }
        }
    }

    pub fn with_conn<F, R>(&self, f: F) -> Result<R, String>
    where
        F: FnOnce(&Connection) -> Result<R, rusqlite::Error>,
    {
        let guard = self
            .conn
            .lock()
            .map_err(|_| "Database lock poisoned".to_string())?;
        f(&guard).map_err(|e| e.to_string())
    }

    pub fn with_transaction<F, R>(&self, f: F) -> Result<R, String>
    where
        F: FnOnce(&Transaction<'_>) -> Result<R, rusqlite::Error>,
    {
        let mut guard = self
            .conn
            .lock()
            .map_err(|_| "Database lock poisoned".to_string())?;
        let tx = guard
            .transaction()
            .map_err(|e| format!("Failed to begin SQLite transaction: {e}"))?;
        let result = f(&tx).map_err(|e| e.to_string())?;
        tx.commit()
            .map_err(|e| format!("Failed to commit SQLite transaction: {e}"))?;
        Ok(result)
    }

    fn apply_migrations(&self) -> Result<(), String> {
        let mut guard = self
            .conn
            .lock()
            .map_err(|_| "Database lock poisoned".to_string())?;

        guard
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS schema_migrations (
                   version INTEGER PRIMARY KEY,
                   applied_at INTEGER NOT NULL
                 );",
            )
            .map_err(|e| format!("Failed to ensure schema_migrations table: {e}"))?;

        let current_version: i64 = guard
            .query_row(
                "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
                [],
                |row| row.get(0),
            )
            .unwrap_or(0);

        let migrations: &[(i64, &str)] = &[
            (1, MIGRATION_001),
            (2, MIGRATION_002),
            (3, MIGRATION_003),
            (4, MIGRATION_004),
            (5, MIGRATION_005),
            (6, MIGRATION_006),
        ];

        for &(version, sql) in migrations {
            if current_version < version {
                if version == 5 {
                    // Migration 5 toggles PRAGMA foreign_keys = OFF which must run outside a transaction.
                    guard
                        .execute_batch(sql)
                        .map_err(|e| format!("Migration {version} failed: {e}"))?;
                    guard
                        .execute(
                            "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, ?2)",
                            params![version, now_millis()],
                        )
                        .map_err(|e| format!("Recording migration {version} failed: {e}"))?;
                } else {
                    let tx = guard
                        .transaction()
                        .map_err(|e| format!("Migration {version} transaction failed: {e}"))?;
                    tx.execute_batch(sql)
                        .map_err(|e| format!("Migration {version} failed: {e}"))?;
                    tx.execute(
                        "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, ?2)",
                        params![version, now_millis()],
                    )
                    .map_err(|e| format!("Recording migration {version} failed: {e}"))?;
                    tx.commit()
                        .map_err(|e| format!("Commit migration {version} failed: {e}"))?;
                }
            }
        }

        if current_version < 7 {
            let tx = guard
                .transaction()
                .map_err(|e| format!("Migration 7 transaction failed: {e}"))?;
            let has_canonical_col = {
                let mut stmt = tx
                    .prepare("PRAGMA table_info(chapters)")
                    .map_err(|e| format!("Migration 7 schema check failed: {e}"))?;
                let cols = stmt
                    .query_map([], |row| row.get::<_, String>(1))
                    .map_err(|e| format!("Migration 7 schema query failed: {e}"))?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|e| format!("Migration 7 schema read failed: {e}"))?;
                cols.iter().any(|c| c == "canonical_key")
            };
            if !has_canonical_col {
                tx.execute_batch(MIGRATION_007)
                    .map_err(|e| format!("Migration 7 failed: {e}"))?;
            }
            Self::backfill_and_deduplicate_chapters_tx(&tx)
                .map_err(|e| format!("Migration 7 deduplication failed: {e}"))?;
            tx.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (7, ?1)",
                params![now_millis()],
            )
            .map_err(|e| format!("Recording migration 7 failed: {e}"))?;
            tx.commit()
                .map_err(|e| format!("Commit migration 7 failed: {e}"))?;
        }

        if current_version < 8 {
            let now = now_millis();
            let tx = guard
                .transaction()
                .map_err(|e| format!("Migration 8 transaction failed: {e}"))?;
            tx.execute_batch(MIGRATION_008)
                .map_err(|e| format!("Migration 8 failed: {e}"))?;

            Self::ensure_column_tx(&tx, "sources", "updated_at", "INTEGER NOT NULL DEFAULT 0")
                .map_err(|e| format!("Migration 8 sources.updated_at failed: {e}"))?;
            Self::ensure_column_tx(&tx, "chapters", "updated_at", "INTEGER NOT NULL DEFAULT 0")
                .map_err(|e| format!("Migration 8 chapters.updated_at failed: {e}"))?;
            Self::ensure_column_tx(
                &tx,
                "chapters",
                "read_updated_at",
                "INTEGER NOT NULL DEFAULT 0",
            )
            .map_err(|e| format!("Migration 8 chapters.read_updated_at failed: {e}"))?;
            Self::ensure_column_tx(
                &tx,
                "monitor_config",
                "updated_at",
                "INTEGER NOT NULL DEFAULT 0",
            )
            .map_err(|e| format!("Migration 8 monitor_config.updated_at failed: {e}"))?;
            Self::ensure_column_tx(
                &tx,
                "notifications",
                "updated_at",
                "INTEGER NOT NULL DEFAULT 0",
            )
            .map_err(|e| format!("Migration 8 notifications.updated_at failed: {e}"))?;

            tx.execute(
                "UPDATE sources SET updated_at = COALESCE(created_at, ?1) WHERE updated_at = 0",
                params![now],
            )
            .map_err(|e| format!("Migration 8 backfill sources failed: {e}"))?;
            tx.execute(
                "UPDATE chapters
                 SET updated_at = CASE
                       WHEN COALESCE(read_at, 0) > COALESCE(detected_at, 0) THEN COALESCE(read_at, 0)
                       ELSE COALESCE(detected_at, ?1)
                     END,
                     read_updated_at = COALESCE(read_at, 0)
                 WHERE updated_at = 0",
                params![now],
            )
            .map_err(|e| format!("Migration 8 backfill chapters failed: {e}"))?;
            tx.execute(
                "UPDATE monitor_config SET updated_at = ?1 WHERE updated_at = 0",
                params![now],
            )
            .map_err(|e| format!("Migration 8 backfill monitor_config failed: {e}"))?;
            tx.execute(
                "UPDATE notifications SET updated_at = COALESCE(detected_at, ?1) WHERE updated_at = 0",
                params![now],
            )
            .map_err(|e| format!("Migration 8 backfill notifications failed: {e}"))?;

            Self::ensure_sync_device_state_tx(&tx, now)
                .map_err(|e| format!("Migration 8 device state init failed: {e}"))?;

            tx.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (8, ?1)",
                params![now],
            )
            .map_err(|e| format!("Recording migration 8 failed: {e}"))?;
            tx.commit()
                .map_err(|e| format!("Commit migration 8 failed: {e}"))?;
        } else {
            // Ensure local sync device identity always exists even on older/copied databases
            let tx = guard
                .transaction()
                .map_err(|e| format!("Sync identity transaction failed: {e}"))?;
            Self::ensure_sync_device_state_tx(&tx, now_millis())
                .map_err(|e| format!("Sync identity check failed: {e}"))?;
            tx.commit()
                .map_err(|e| format!("Commit sync identity failed: {e}"))?;
        }
        Ok(())
    }

    fn ensure_column_tx(
        tx: &Transaction<'_>,
        table: &str,
        column: &str,
        definition: &str,
    ) -> Result<(), rusqlite::Error> {
        let mut stmt = tx.prepare(&format!("PRAGMA table_info({table})"))?;
        let cols = stmt
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<Result<Vec<_>, _>>()?;
        if !cols.iter().any(|c| c == column) {
            tx.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} {definition};"))?;
        }
        Ok(())
    }

    fn ensure_sync_device_state_tx(
        tx: &Transaction<'_>,
        now: i64,
    ) -> Result<(), rusqlite::Error> {
        let existing: Option<String> = tx
            .query_row(
                "SELECT device_id FROM sync_device_state WHERE id = 1",
                [],
                |row| row.get(0),
            )
            .optional()?;
        if existing.is_none() {
            let device_id = uuid::Uuid::new_v4().to_string();
            let (platform, default_name) = if cfg!(target_os = "android") {
                ("android", "Android MangaX")
            } else if cfg!(target_os = "ios") {
                ("ios", "iPhone MangaX")
            } else {
                ("desktop", "Desktop MangaX")
            };
            tx.execute(
                "INSERT INTO sync_device_state (id, device_id, device_name, platform, auto_sync_enabled, sync_port, created_at)
                 VALUES (1, ?1, ?2, ?3, 0, 47831, ?4)",
                params![device_id, default_name, platform, now],
            )?;
        }
        Ok(())
    }

    pub fn get_local_device_id_tx(tx: &Transaction<'_>) -> Result<String, rusqlite::Error> {
        tx.query_row(
            "SELECT device_id FROM sync_device_state WHERE id = 1",
            [],
            |row| row.get(0),
        )
    }

    pub fn record_tombstone_tx(
        tx: &Transaction<'_>,
        entity_type: &str,
        entity_id: &str,
        canonical_ref: Option<&str>,
        deleted_at: i64,
        device_id: &str,
    ) -> Result<(), rusqlite::Error> {
        tx.execute(
            "INSERT INTO sync_tombstones (entity_type, entity_id, canonical_ref, deleted_at, device_id)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(entity_type, entity_id) DO UPDATE SET
               canonical_ref = COALESCE(excluded.canonical_ref, sync_tombstones.canonical_ref),
               deleted_at = MAX(sync_tombstones.deleted_at, excluded.deleted_at),
               device_id = CASE
                 WHEN excluded.deleted_at >= sync_tombstones.deleted_at THEN excluded.device_id
                 ELSE sync_tombstones.device_id
               END",
            params![entity_type, entity_id, canonical_ref, deleted_at, device_id],
        )?;
        Ok(())
    }

    /// Recompute derived manga columns (`unread_count`, `last_known_chapter_number`,
    /// `last_read_chapter_id`, `last_read_chapter_number`) directly from the `chapters` table.
    pub fn recompute_manga_stats_tx(
        tx: &Transaction<'_>,
        manga_id: &str,
    ) -> Result<i64, rusqlite::Error> {
        let unread_count: i64 = tx.query_row(
            "SELECT COUNT(*) FROM chapters WHERE manga_id = ?1 AND is_read = 0",
            params![manga_id],
            |row| row.get(0),
        )?;

        let max_chapter_number: Option<f64> = tx
            .query_row(
                "SELECT MAX(chapter_number) FROM chapters WHERE manga_id = ?1 AND chapter_number IS NOT NULL",
                params![manga_id],
                |row| row.get(0),
            )
            .optional()?
            .flatten();

        let last_read: Option<(String, Option<f64>)> = tx
            .query_row(
                "SELECT id, chapter_number
                 FROM chapters
                 WHERE manga_id = ?1 AND is_read = 1
                 ORDER BY COALESCE(read_at, 0) DESC,
                          CASE WHEN chapter_number IS NULL THEN 1 ELSE 0 END,
                          chapter_number DESC
                 LIMIT 1",
                params![manga_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;

        let (last_read_id, last_read_num) = match last_read {
            Some((cid, cnum)) => (Some(cid), cnum),
            None => (None, None),
        };

        tx.execute(
            "UPDATE mangas
             SET unread_count = ?1,
                 last_known_chapter_number = COALESCE(?2, last_known_chapter_number),
                 last_read_chapter_id = ?3,
                 last_read_chapter_number = ?4
             WHERE id = ?5",
            params![
                unread_count,
                max_chapter_number,
                last_read_id,
                last_read_num,
                manga_id
            ],
        )?;

        Ok(unread_count)
    }

    /// Upsert a scraped chapter using its stable canonical key scoped to `(manga_id, source_id)`.
    ///
    /// If an existing chapter matches, updates volatile metadata (`url`, `title`, `chapter_number_text`,
    /// `release_date`, `volume`) in place while preserving user read progress (`is_read`, `read_at`,
    /// `last_page_read`, `total_pages`) and original `detected_at`.
    pub fn upsert_chapter_in_tx(
        tx: &Transaction<'_>,
        p: &UpsertChapterParams<'_>,
    ) -> Result<UpsertChapterResult, rusqlite::Error> {
        let mut canonical_key = canonical_chapter_key(
            p.source_type,
            p.adapter_chapter_id,
            p.url,
            p.chapter_number,
        );
        if canonical_key.is_empty() {
            canonical_key = p.url.trim().to_ascii_lowercase();
        }

        let existing_id: Option<String> = tx
            .query_row(
                "SELECT id FROM chapters
                 WHERE manga_id = ?1 AND source_id = ?2 AND canonical_key = ?3",
                params![p.manga_id, p.source_id, canonical_key],
                |row| row.get(0),
            )
            .optional()?;

        let now = now_millis();
        if let Some(chapter_id) = existing_id {
            tx.execute(
                "UPDATE chapters
                 SET title = ?1,
                     chapter_number = COALESCE(?2, chapter_number),
                     chapter_number_text = ?3,
                     volume = COALESCE(?4, volume),
                     url = ?5,
                     release_date = COALESCE(?6, release_date),
                     updated_at = ?7
                 WHERE id = ?8",
                params![
                    p.title,
                    p.chapter_number,
                    p.chapter_number_text,
                    p.volume,
                    p.url,
                    p.release_date,
                    now,
                    chapter_id,
                ],
            )?;
            return Ok(UpsertChapterResult {
                inserted: false,
                chapter_id,
                canonical_key,
            });
        }

        let candidate_id = format!(
            "ch-{}-{}",
            p.manga_id,
            stable_url_hash(&format!("{}:{}", p.source_id, canonical_key))
        );
        let id_taken: bool = tx
            .query_row(
                "SELECT 1 FROM chapters WHERE id = ?1",
                params![candidate_id],
                |_| Ok(true),
            )
            .optional()?
            .unwrap_or(false);
        let chapter_id = if id_taken {
            short_id(&format!("ch-{}", p.manga_id))
        } else {
            candidate_id
        };

        tx.execute(
            "INSERT INTO chapters (
                id, manga_id, source_id, title, chapter_number, chapter_number_text,
                volume, url, release_date, detected_at, is_read, canonical_key, updated_at, read_updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 0, ?11, ?12, 0)
             ON CONFLICT(manga_id, source_id, canonical_key) DO UPDATE SET
                title = excluded.title,
                chapter_number = COALESCE(excluded.chapter_number, chapters.chapter_number),
                chapter_number_text = excluded.chapter_number_text,
                volume = COALESCE(excluded.volume, chapters.volume),
                url = excluded.url,
                release_date = COALESCE(excluded.release_date, chapters.release_date),
                updated_at = excluded.updated_at",
            params![
                chapter_id,
                p.manga_id,
                p.source_id,
                p.title,
                p.chapter_number,
                p.chapter_number_text,
                p.volume,
                p.url,
                p.release_date,
                p.detected_at,
                canonical_key,
                now,
            ],
        )?;

        Ok(UpsertChapterResult {
            inserted: true,
            chapter_id,
            canonical_key,
        })
    }

    /// Safely backfill `canonical_key` and deduplicate existing chapter rows in a single transaction,
    /// preserving `is_read`, `read_at`, and furthest reading progress whenever any duplicate was read.
    pub fn deduplicate_existing_chapters(&self) -> Result<usize, String> {
        self.with_transaction(Self::backfill_and_deduplicate_chapters_tx)
    }

    fn backfill_and_deduplicate_chapters_tx(
        tx: &Transaction<'_>,
    ) -> Result<usize, rusqlite::Error> {
        let rows: Vec<ChapterDedupRow> = {
            let mut stmt = tx.prepare(
                "SELECT c.id, c.manga_id, c.source_id, s.source_type,
                        c.title, c.chapter_number, c.chapter_number_text, c.volume,
                        c.url, c.release_date, c.detected_at,
                        COALESCE(c.is_read, 0), c.read_at,
                        COALESCE(c.last_page_read, 1), COALESCE(c.total_pages, 0),
                        c.canonical_key
                 FROM chapters c
                 LEFT JOIN sources s ON s.id = c.source_id",
            )?;
            let mapped = stmt
                .query_map([], |row| {
                    Ok(ChapterDedupRow {
                        id: row.get(0)?,
                        manga_id: row.get(1)?,
                        source_id: row.get(2)?,
                        source_type: row.get(3)?,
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
                        canonical_key: row.get(15)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            mapped
        };

        let mut groups: HashMap<(String, String, String), Vec<ChapterDedupRow>> = HashMap::new();
        for row in rows {
            let mut key = canonical_chapter_key(
                row.source_type.as_deref(),
                None,
                &row.url,
                row.chapter_number,
            );
            if key.is_empty() {
                key = row.id.clone();
            }
            groups
                .entry((row.manga_id.clone(), row.source_id.clone(), key))
                .or_default()
                .push(row);
        }

        let mut removed_count = 0usize;
        let mut affected_mangas: HashSet<String> = HashSet::new();

        for ((manga_id, _source_id, key), mut group) in groups {
            if group.len() == 1 {
                let only = &group[0];
                if only.canonical_key.as_deref() != Some(key.as_str()) {
                    tx.execute(
                        "UPDATE chapters SET canonical_key = ?1 WHERE id = ?2",
                        params![key, only.id],
                    )?;
                }
                continue;
            }

            // Pick the freshest scraped row as survivor for URL/title/release_date metadata.
            group.sort_by(|a, b| {
                b.detected_at
                    .cmp(&a.detected_at)
                    .then_with(|| b.is_read.cmp(&a.is_read))
                    .then_with(|| b.read_at.unwrap_or(0).cmp(&a.read_at.unwrap_or(0)))
                    .then_with(|| a.id.cmp(&b.id))
            });

            let survivor = group[0].clone();
            let merged_is_read: i64 = if group.iter().any(|r| r.is_read != 0) { 1 } else { 0 };
            let merged_read_at: Option<i64> = group.iter().filter_map(|r| r.read_at).max();
            let merged_last_page: i64 = group
                .iter()
                .map(|r| r.last_page_read)
                .max()
                .unwrap_or(1)
                .max(1);
            let merged_total_pages: i64 = group
                .iter()
                .map(|r| r.total_pages)
                .max()
                .unwrap_or(0)
                .max(0);
            let merged_detected_at: i64 = group
                .iter()
                .map(|r| r.detected_at)
                .min()
                .unwrap_or(survivor.detected_at);
            let merged_chapter_number: Option<f64> = survivor
                .chapter_number
                .or_else(|| group.iter().filter_map(|r| r.chapter_number).next());
            let merged_volume: Option<String> = survivor
                .volume
                .clone()
                .or_else(|| group.iter().filter_map(|r| r.volume.clone()).next());
            let merged_release_date: Option<String> = survivor
                .release_date
                .clone()
                .or_else(|| group.iter().filter_map(|r| r.release_date.clone()).next());

            for dup in group.iter().skip(1) {
                tx.execute(
                    "UPDATE mangas SET last_read_chapter_id = ?1 WHERE last_read_chapter_id = ?2",
                    params![survivor.id, dup.id],
                )?;
                tx.execute(
                    "UPDATE notifications SET chapter_id = ?1 WHERE chapter_id = ?2",
                    params![survivor.id, dup.id],
                )?;
                tx.execute("DELETE FROM chapters WHERE id = ?1", params![dup.id])?;
                removed_count += 1;
            }

            tx.execute(
                "UPDATE chapters
                 SET title = ?1,
                     chapter_number = ?2,
                     chapter_number_text = ?3,
                     volume = ?4,
                     url = ?5,
                     release_date = ?6,
                     detected_at = ?7,
                     is_read = ?8,
                     read_at = ?9,
                     last_page_read = ?10,
                     total_pages = ?11,
                     canonical_key = ?12
                 WHERE id = ?13",
                params![
                    survivor.title,
                    merged_chapter_number,
                    survivor.chapter_number_text,
                    merged_volume,
                    survivor.url,
                    merged_release_date,
                    merged_detected_at,
                    merged_is_read,
                    merged_read_at,
                    merged_last_page,
                    merged_total_pages,
                    key,
                    survivor.id,
                ],
            )?;

            affected_mangas.insert(manga_id);
        }

        for manga_id in &affected_mangas {
            // Collapse duplicate notifications now pointing at the same surviving chapter_id.
            tx.execute(
                "DELETE FROM notifications
                 WHERE manga_id = ?1
                   AND rowid NOT IN (
                       SELECT MIN(rowid)
                       FROM notifications
                       WHERE manga_id = ?1
                       GROUP BY manga_id, chapter_id
                   )",
                params![manga_id],
            )?;
            tx.execute(
                "UPDATE mangas
                 SET unread_count = (
                     SELECT COUNT(*) FROM chapters WHERE manga_id = ?1 AND is_read = 0
                 )
                 WHERE id = ?1",
                params![manga_id],
            )?;
        }

        tx.execute_batch(
            "CREATE UNIQUE INDEX IF NOT EXISTS idx_chapters_unique_canonical
             ON chapters(manga_id, source_id, canonical_key);",
        )?;

        Ok(removed_count)
    }

    fn seed_initial_data(&self) -> Result<(), String> {
        let count: i64 = self.with_conn(|conn| {
            conn.query_row("SELECT COUNT(*) FROM mangas", [], |row| row.get(0))
        })?;
        if count > 0 {
            return Ok(());
        }

        let now = now_millis();
        self.with_transaction(|tx| {
            let seeds = [
                (
                    "solo-leveling-seed",
                    "Solo Leveling (Only I Level Up)",
                    "Em um mundo onde caçadores despertam com poderes mágicos, Sung Jin-woo é conhecido como o caçador mais fraco da humanidade. Após uma expedição quase fatal, ele acorda em um hospital com uma interface misteriosa que só ele pode ver.",
                    "https://images.unsplash.com/photo-1578632767115-351597cf2477?w=600&auto=format&fit=crop&q=80",
                    "manhwa",
                    "completed",
                    "https://mangadex.org/title/32d76d19-8a05-4db0-9fc2-e0b0648fe9d0/solo-leveling",
                    "Chugong",
                    "DUBU (REDICE Studio)",
                    Some("sl-ch-01"),
                    Some(1.0_f64),
                    179.0_f64,
                    3_i64,
                ),
                (
                    "frieren-seed",
                    "Sousou no Frieren (Frieren: Beyond Journey's End)",
                    "A maga elfa Frieren e seus corajosos companheiros derrotaram o Rei Demônio e trouxeram paz à terra. Para os elfos imortais, uma década é um piscar de olhos; Frieren embarca em uma nova jornada para compreender a efemeridade humana.",
                    "https://images.unsplash.com/photo-1534447677768-be436bb09401?w=600&auto=format&fit=crop&q=80",
                    "manga",
                    "ongoing",
                    "https://mangadex.org/title/b0b721ff-c388-4486-aa0f-c8b0e95152b0/sousou-no-frieren",
                    "Yamada Kanehito",
                    "Abe Tsukasa",
                    None,
                    None,
                    132.0_f64,
                    5_i64,
                ),
                (
                    "tower-of-god-seed",
                    "Tower of God (Kami no Tou)",
                    "O que você mais deseja? Dinheiro e riquezas? Glória e honra? Poder e autoridade? Vingança? Ou algo que transcende tudo isso? Seja o que for, você pode conseguir no topo da Torre.",
                    "https://images.unsplash.com/photo-1607604276583-eef5d076aa5f?w=600&auto=format&fit=crop&q=80",
                    "webtoon",
                    "ongoing",
                    "https://mangadex.org/title/077054a8-f5bc-4521-87a4-44b1c2be120e/tower-of-god",
                    "SIU",
                    "SIU",
                    None,
                    None,
                    615.0_f64,
                    4_i64,
                ),
            ];

            for (
                id,
                title,
                desc,
                cover,
                mtype,
                status,
                main_url,
                author,
                artist,
                last_ch_id,
                last_ch_num,
                last_known,
                unread,
            ) in seeds
            {
                tx.execute(
                    "INSERT INTO mangas (id, title, description, cover_url, type, status, main_url, author, artist, last_read_chapter_id, last_read_chapter_number, last_known_chapter_number, unread_count, created_at, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
                    params![
                        id, title, desc, cover, mtype, status, main_url, author, artist,
                        last_ch_id, last_ch_num, last_known, unread, now, now
                    ],
                )?;

                let source_id = format!("src-{id}");
                tx.execute(
                    "INSERT INTO sources (id, manga_id, source_type, name, url, is_active, check_interval_minutes, last_checked_at, last_status, created_at, updated_at)
                     VALUES (?1, ?2, 'mangadex', 'MangaDex (Oficial)', ?3, 1, 30, ?4, 'ok', ?5, ?5)",
                    params![source_id, id, main_url, now, now],
                )?;

                let (mode, direction) = if mtype == "webtoon" {
                    ("webtoon", "vertical")
                } else {
                    ("single", "rtl")
                };
                tx.execute(
                    "INSERT INTO reader_preferences (manga_id, reading_mode, direction, night_filter, scroll_snap, fit_mode, auto_mark_read, last_page, updated_at)
                     VALUES (?1, ?2, ?3, 'none', 0, 'fit_width', 1, 1, ?4)",
                    params![id, mode, direction, now],
                )?;
            }

            let sl_chapters = [
                ("sl-ch-01", 1.0_f64, "Capítulo 1: O Caçador Mais Fraco", "https://mangadex.org/chapter/sample-1", 1_i64),
                ("sl-ch-02", 2.0_f64, "Capítulo 2: O Covil Duplo", "https://mangadex.org/chapter/sample-2", 0_i64),
                ("sl-ch-03", 3.0_f64, "Capítulo 3: Os Mandamentos da Estátua", "https://mangadex.org/chapter/sample-3", 0_i64),
                ("sl-ch-04", 4.0_f64, "Capítulo 4: Despertar Secreto", "https://mangadex.org/chapter/sample-4", 0_i64),
            ];
            for (cid, num, title, url, is_read) in sl_chapters {
                let read_at = if is_read == 1 { Some(now - 3_600_000) } else { None };
                let read_updated_at = read_at.unwrap_or(0);
                let detected_at = now - 86_400_000 * (5 - num as i64);
                let updated_at = read_updated_at.max(detected_at);
                let ckey = canonical_chapter_key(Some("mangadex"), None, url, Some(num));
                tx.execute(
                    "INSERT INTO chapters (id, manga_id, source_id, title, chapter_number, chapter_number_text, url, release_date, detected_at, is_read, read_at, canonical_key, updated_at, read_updated_at)
                     VALUES (?1, 'solo-leveling-seed', 'src-solo-leveling-seed', ?2, ?3, ?4, ?5, '2024-01-10', ?6, ?7, ?8, ?9, ?10, ?11)",
                    params![
                        cid,
                        title,
                        num,
                        format!("Capítulo {}", num as i64),
                        url,
                        detected_at,
                        is_read,
                        read_at,
                        ckey,
                        updated_at,
                        read_updated_at
                    ],
                )?;
            }

            let fr_chapters = [
                ("fr-ch-01", 1.0_f64, "Capítulo 1: O Fim da Aventura", "https://mangadex.org/chapter/sample-fr-1"),
                ("fr-ch-02", 2.0_f64, "Capítulo 2: A Mentira do Mago", "https://mangadex.org/chapter/sample-fr-2"),
                ("fr-ch-03", 3.0_f64, "Capítulo 3: Flores Lunares Azuis", "https://mangadex.org/chapter/sample-fr-3"),
            ];
            for (cid, num, title, url) in fr_chapters {
                let detected_at = now - 86_400_000 * (4 - num as i64);
                let ckey = canonical_chapter_key(Some("mangadex"), None, url, Some(num));
                tx.execute(
                    "INSERT INTO chapters (id, manga_id, source_id, title, chapter_number, chapter_number_text, url, release_date, detected_at, is_read, read_at, canonical_key, updated_at, read_updated_at)
                     VALUES (?1, 'frieren-seed', 'src-frieren-seed', ?2, ?3, ?4, ?5, '2024-02-15', ?6, 0, NULL, ?7, ?6, 0)",
                    params![
                        cid,
                        title,
                        num,
                        format!("Capítulo {}", num as i64),
                        url,
                        detected_at,
                        ckey
                    ],
                )?;
            }

            for (k, v) in [
                ("check_interval_minutes", "30"),
                ("concurrency_limit", "3"),
                ("auto_mark_on_open", "0"),
                ("auto_mark_threshold_percent", "85"),
                ("notifications_enabled", "1"),
            ] {
                tx.execute(
                    "INSERT OR REPLACE INTO monitor_config (key, value, updated_at) VALUES (?1, ?2, ?3)",
                    params![k, v, now],
                )?;
            }

            tx.execute(
                "INSERT INTO check_logs (id, manga_id, source_id, timestamp, status, chapters_found, new_chapters_count, message, duration_ms)
                 VALUES ('init-log-1', 'solo-leveling-seed', 'src-solo-leveling-seed', ?1, 'success', 4, 1, 'Verificação automática inicial concluída com êxito.', 420)",
                params![now - 1_800_000],
            )?;

            tx.execute(
                "INSERT INTO notifications (id, manga_id, chapter_id, title, chapter_number_text, source_name, detected_at, is_read, updated_at)
                 VALUES ('notif-init-1', 'solo-leveling-seed', 'sl-ch-04', 'Solo Leveling (Only I Level Up)', 'Capítulo 4', 'MangaDex (Oficial)', ?1, 0, ?1)",
                params![now - 1_800_000],
            )?;

            Ok(())
        })
    }

    // ==================== CRUD QUERIES ====================

    pub fn list_mangas(&self, filter: &ListMangasFilter) -> Result<Vec<Manga>, String> {
        self.with_conn(|conn| {
            let mut sql = String::from(
                "SELECT id, title, description, cover_url, type, status, main_url, author, artist,
                        genres_json, alt_titles_json, last_read_chapter_id, last_read_chapter_number,
                        last_known_chapter_number, unread_count, created_at, updated_at
                 FROM mangas WHERE 1=1",
            );
            let mut values: Vec<rusqlite::types::Value> = Vec::new();

            if let Some(mtype) = filter.manga_type.as_deref() {
                if mtype == "unread" {
                    sql.push_str(" AND unread_count > 0");
                } else if !mtype.is_empty() && mtype != "all" {
                    sql.push_str(" AND type = ?");
                    values.push(rusqlite::types::Value::Text(mtype.to_string()));
                }
            }

            if let Some(status) = filter.status.as_deref() {
                if !status.is_empty() && status != "all" {
                    sql.push_str(" AND status = ?");
                    values.push(rusqlite::types::Value::Text(status.to_string()));
                }
            }

            if let Some(search) = filter.search.as_deref().map(str::trim) {
                if !search.is_empty() {
                    sql.push_str(
                        " AND (title LIKE ? OR description LIKE ? OR author LIKE ? OR genres_json LIKE ? OR alt_titles_json LIKE ?)",
                    );
                    let term = format!("%{search}%");
                    for _ in 0..5 {
                        values.push(rusqlite::types::Value::Text(term.clone()));
                    }
                }
            }

            match filter.sort.as_deref() {
                Some("title") => sql.push_str(" ORDER BY title ASC"),
                Some("unread") => sql.push_str(" ORDER BY unread_count DESC, updated_at DESC"),
                Some("latest_chapter") => sql.push_str(" ORDER BY last_known_chapter_number DESC"),
                _ => sql.push_str(" ORDER BY updated_at DESC"),
            }

            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt
                .query_map(rusqlite::params_from_iter(values.iter()), row_to_manga)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn get_manga_by_id(&self, id: &str) -> Result<Option<Manga>, String> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT id, title, description, cover_url, type, status, main_url, author, artist,
                        genres_json, alt_titles_json, last_read_chapter_id, last_read_chapter_number,
                        last_known_chapter_number, unread_count, created_at, updated_at
                 FROM mangas WHERE id = ?1",
                params![id],
                row_to_manga,
            )
            .optional()
        })
    }

    pub fn find_manga_by_main_url(&self, main_url: &str) -> Result<Option<(String, String)>, String> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT id, title FROM mangas WHERE main_url = ?1",
                params![main_url],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
        })
    }

    pub fn count_chapters_for_manga(&self, manga_id: &str) -> Result<usize, String> {
        self.with_conn(|conn| {
            let count: i64 = conn.query_row(
                "SELECT COUNT(*) FROM chapters WHERE manga_id = ?1",
                params![manga_id],
                |row| row.get(0),
            )?;
            Ok(count as usize)
        })
    }

    pub fn count_mangas_with_cover(&self, cover_url: &str) -> Result<i64, String> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM mangas WHERE cover_url = ?1",
                params![cover_url],
                |row| row.get(0),
            )
        })
    }

    pub fn list_manga_covers(&self) -> Result<Vec<(String, Option<String>)>, String> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare("SELECT id, cover_url FROM mangas")?;
            let rows = stmt
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn update_manga_cover(&self, id: &str, cover_url: &str) -> Result<(), String> {
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE mangas SET cover_url = ?1, updated_at = ?2 WHERE id = ?3",
                params![cover_url, now_millis(), id],
            )?;
            Ok(())
        })
    }

    pub fn get_sources_for_manga(&self, manga_id: &str) -> Result<Vec<Source>, String> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, manga_id, source_type, name, url, is_active, check_interval_minutes,
                        last_checked_at, last_status, error_message, created_at
                 FROM sources WHERE manga_id = ?1 ORDER BY created_at ASC",
            )?;
            let rows = stmt
                .query_map(params![manga_id], row_to_source)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn get_chapters_for_manga(&self, manga_id: &str) -> Result<Vec<Chapter>, String> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, manga_id, source_id, title, chapter_number, chapter_number_text, volume,
                        url, release_date, detected_at, is_read, read_at, last_page_read, total_pages
                 FROM chapters WHERE manga_id = ?1
                 ORDER BY CASE WHEN chapter_number IS NULL THEN 1 ELSE 0 END,
                          chapter_number DESC, release_date DESC, url DESC",
            )?;
            let rows = stmt
                .query_map(params![manga_id], row_to_chapter)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn get_chapter_by_id(&self, id: &str) -> Result<Option<Chapter>, String> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT id, manga_id, source_id, title, chapter_number, chapter_number_text, volume,
                        url, release_date, detected_at, is_read, read_at, last_page_read, total_pages
                 FROM chapters WHERE id = ?1",
                params![id],
                row_to_chapter,
            )
            .optional()
        })
    }

    pub fn get_ordered_chapters_asc(&self, manga_id: &str) -> Result<Vec<AdjacentChapter>, String> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, chapter_number, chapter_number_text
                 FROM chapters WHERE manga_id = ?1
                 ORDER BY CASE WHEN chapter_number IS NULL THEN 1 ELSE 0 END,
                          chapter_number ASC, url ASC",
            )?;
            let rows = stmt
                .query_map(params![manga_id], |row| {
                    Ok(AdjacentChapter {
                        id: row.get(0)?,
                        chapter_number: row.get(1)?,
                        chapter_number_text: row.get(2)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn get_reader_preferences(
        &self,
        manga_id: &str,
    ) -> Result<Option<ReaderPreferences>, String> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT manga_id, reading_mode, direction, night_filter, scroll_snap, fit_mode, auto_mark_read, last_page
                 FROM reader_preferences WHERE manga_id = ?1",
                params![manga_id],
                |row| {
                    Ok(ReaderPreferences {
                        manga_id: row.get(0)?,
                        reading_mode: row.get::<_, Option<String>>(1)?.unwrap_or_else(|| "single".to_string()),
                        direction: row.get::<_, Option<String>>(2)?.unwrap_or_else(|| "rtl".to_string()),
                        night_filter: row.get::<_, Option<String>>(3)?.unwrap_or_else(|| "none".to_string()),
                        scroll_snap: row.get::<_, Option<i64>>(4)?.unwrap_or(0),
                        fit_mode: row.get::<_, Option<String>>(5)?.unwrap_or_else(|| "fit_width".to_string()),
                        auto_mark_read: row.get::<_, Option<i64>>(6)?.unwrap_or(1),
                        last_page: row.get::<_, Option<i64>>(7)?.unwrap_or(1),
                    })
                },
            )
            .optional()
        })
    }

    pub fn list_notifications(&self) -> Result<Vec<NotificationItem>, String> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, manga_id, chapter_id, title, chapter_number_text, source_name, detected_at, is_read
                 FROM notifications ORDER BY detected_at DESC LIMIT 50",
            )?;
            let rows = stmt
                .query_map([], |row| {
                    Ok(NotificationItem {
                        id: row.get(0)?,
                        manga_id: row.get(1)?,
                        chapter_id: row.get(2)?,
                        title: row.get(3)?,
                        chapter_number_text: row.get(4)?,
                        source_name: row.get(5)?,
                        detected_at: row.get(6)?,
                        is_read: row.get::<_, Option<i64>>(7)?.unwrap_or(0),
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn list_check_logs(&self) -> Result<Vec<CheckLog>, String> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, manga_id, source_id, timestamp, status, chapters_found, new_chapters_count, message, duration_ms
                 FROM check_logs ORDER BY timestamp DESC LIMIT 60",
            )?;
            let rows = stmt
                .query_map([], |row| {
                    Ok(CheckLog {
                        id: row.get(0)?,
                        manga_id: row.get(1)?,
                        source_id: row.get(2)?,
                        timestamp: row.get(3)?,
                        status: row.get(4)?,
                        chapters_found: row.get::<_, Option<i64>>(5)?.unwrap_or(0),
                        new_chapters_count: row.get::<_, Option<i64>>(6)?.unwrap_or(0),
                        message: row.get::<_, Option<String>>(7)?.unwrap_or_default(),
                        duration_ms: row.get::<_, Option<i64>>(8)?.unwrap_or(0),
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }
}

fn row_to_manga(row: &Row<'_>) -> Result<Manga, rusqlite::Error> {
    let genres_raw: Option<String> = row.get(9)?;
    let alt_raw: Option<String> = row.get(10)?;
    Ok(Manga {
        id: row.get(0)?,
        title: row.get(1)?,
        description: row.get::<_, Option<String>>(2)?.unwrap_or_default(),
        cover_url: row.get::<_, Option<String>>(3)?.unwrap_or_default(),
        manga_type: row.get::<_, Option<String>>(4)?.unwrap_or_else(|| "manga".to_string()),
        status: row.get::<_, Option<String>>(5)?.unwrap_or_else(|| "ongoing".to_string()),
        main_url: row.get(6)?,
        author: row.get(7)?,
        artist: row.get(8)?,
        genres: parse_json_string_array(genres_raw.as_deref()),
        alt_titles: parse_json_string_array(alt_raw.as_deref()),
        last_read_chapter_id: row.get(11)?,
        last_read_chapter_number: row.get(12)?,
        last_known_chapter_number: row.get(13)?,
        unread_count: row.get::<_, Option<i64>>(14)?.unwrap_or(0),
        created_at: row.get(15)?,
        updated_at: row.get(16)?,
    })
}

fn row_to_source(row: &Row<'_>) -> Result<Source, rusqlite::Error> {
    Ok(Source {
        id: row.get(0)?,
        manga_id: row.get(1)?,
        source_type: row.get(2)?,
        name: row.get(3)?,
        url: row.get(4)?,
        is_active: row.get::<_, Option<i64>>(5)?.unwrap_or(1),
        check_interval_minutes: row.get::<_, Option<i64>>(6)?.unwrap_or(30),
        last_checked_at: row.get(7)?,
        last_status: row.get::<_, Option<String>>(8)?.unwrap_or_else(|| "ok".to_string()),
        error_message: row.get(9)?,
        created_at: row.get(10)?,
    })
}

fn row_to_chapter(row: &Row<'_>) -> Result<Chapter, rusqlite::Error> {
    Ok(Chapter {
        id: row.get(0)?,
        manga_id: row.get(1)?,
        source_id: row.get(2)?,
        title: row.get::<_, Option<String>>(3)?.unwrap_or_default(),
        chapter_number: row.get(4)?,
        chapter_number_text: row.get(5)?,
        volume: row.get(6)?,
        url: row.get(7)?,
        release_date: row.get(8)?,
        detected_at: row.get(9)?,
        is_read: row.get::<_, Option<i64>>(10)?.unwrap_or(0),
        read_at: row.get(11)?,
        last_page_read: row.get::<_, Option<i64>>(12)?.unwrap_or(1),
        total_pages: row.get::<_, Option<i64>>(13)?.unwrap_or(0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn initializes_migrations_and_seeds_once() {
        let dir = tempdir().unwrap();
        let db = Database::open(dir.path().to_path_buf()).unwrap();

        let versions: i64 = db
            .with_conn(|c| c.query_row("SELECT MAX(version) FROM schema_migrations", [], |r| r.get(0)))
            .unwrap();
        assert_eq!(versions, 8);

        let parsers_table: i64 = db
            .with_conn(|c| {
                c.query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'source_parsers'",
                    [],
                    |r| r.get(0),
                )
            })
            .unwrap();
        assert_eq!(parsers_table, 0);

        let mangas = db.list_mangas(&ListMangasFilter::default()).unwrap();
        assert_eq!(mangas.len(), 3);

        // Re-opening preserves existing data without duplicating seeds
        drop(db);
        let db2 = Database::open(dir.path().to_path_buf()).unwrap();
        assert_eq!(db2.list_mangas(&ListMangasFilter::default()).unwrap().len(), 3);
    }

    #[test]
    fn upsert_updates_rotated_asura_chapter_in_place_without_duplicates() {
        let dir = tempdir().unwrap();
        let db = Database::open(dir.path().to_path_buf()).unwrap();
        let now = now_millis();

        db.with_transaction(|tx| {
            tx.execute(
                "INSERT INTO mangas (id, title, main_url, created_at, updated_at)
                 VALUES ('asura-m1', 'The Novel’s Extra', 'https://asurascans.com/comics/the-novels-extra-remake-ab39de10', ?1, ?1)",
                params![now],
            )?;
            tx.execute(
                "INSERT INTO sources (id, manga_id, source_type, name, url, is_active, created_at)
                 VALUES ('src-asura-m1', 'asura-m1', 'asura-scans', 'Asura Scans', 'https://asurascans.com/comics/the-novels-extra-remake-ab39de10', 1, ?1)",
                params![now],
            )?;

            let first = Database::upsert_chapter_in_tx(
                tx,
                &UpsertChapterParams {
                    manga_id: "asura-m1",
                    source_id: "src-asura-m1",
                    source_type: Some("asura-scans"),
                    adapter_chapter_id: Some("asura:the-novels-extra-remake:ch:177"),
                    title: "Chapter 177",
                    chapter_number: Some(177.0),
                    chapter_number_text: "Chapter 177",
                    volume: None,
                    url: "https://asurascans.com/comics/the-novels-extra-remake-ab39de10/chapter/177",
                    release_date: Some("3 hours ago"),
                    detected_at: now - 10_000,
                },
            )?;
            assert!(first.inserted);
            assert_eq!(first.canonical_key, "asura:ch:177");

            // Mark chapter as read by user
            tx.execute(
                "UPDATE chapters SET is_read = 1, read_at = ?1, last_page_read = 14 WHERE id = ?2",
                params![now - 5_000, first.chapter_id],
            )?;

            // Re-scrape after Asura rotates its 8-hex suffix and relative date changes
            let second = Database::upsert_chapter_in_tx(
                tx,
                &UpsertChapterParams {
                    manga_id: "asura-m1",
                    source_id: "src-asura-m1",
                    source_type: Some("asura-scans"),
                    adapter_chapter_id: Some("asura:the-novels-extra-remake:ch:177"),
                    title: "Chapter 177",
                    chapter_number: Some(177.0),
                    chapter_number_text: "Chapter 177",
                    volume: None,
                    url: "https://asurascans.com/comics/the-novels-extra-remake-9f02a1cc/chapter/177",
                    release_date: Some("6 days ago"),
                    detected_at: now,
                },
            )?;
            assert!(!second.inserted);
            assert_eq!(second.chapter_id, first.chapter_id);
            Ok(())
        })
        .unwrap();

        let chapters = db.get_chapters_for_manga("asura-m1").unwrap();
        assert_eq!(chapters.len(), 1);
        assert_eq!(
            chapters[0].url,
            "https://asurascans.com/comics/the-novels-extra-remake-9f02a1cc/chapter/177"
        );
        assert_eq!(chapters[0].release_date.as_deref(), Some("6 days ago"));
        assert_eq!(chapters[0].is_read, 1);
        assert_eq!(chapters[0].read_at, Some(now - 5_000));
        assert_eq!(chapters[0].last_page_read, 14);

        // Storage-level unique constraint blocks raw duplicate inserts with same canonical_key
        let raw_dup = db.with_conn(|c| {
            c.execute(
                "INSERT INTO chapters (id, manga_id, source_id, title, chapter_number, chapter_number_text, url, detected_at, is_read, canonical_key)
                 VALUES ('raw-dup-id', 'asura-m1', 'src-asura-m1', 'Chapter 177', 177.0, 'Chapter 177', 'https://asurascans.com/comics/the-novels-extra-remake-deadbeef/chapter/177', ?1, 0, 'asura:ch:177')",
                params![now],
            )
        });
        assert!(raw_dup.is_err());
    }

    #[test]
    fn deduplicates_existing_asura_chapters_preserving_read_status() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("manga_x.sqlite");
        let now = now_millis();

        // Build a pre-Migration-7 (v6) database containing duplicate Asura chapters
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "PRAGMA foreign_keys = ON;
                 CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_at INTEGER NOT NULL);",
            )
            .unwrap();
            for (v, sql) in [
                (1, MIGRATION_001),
                (2, MIGRATION_002),
                (3, MIGRATION_003),
                (4, MIGRATION_004),
                (5, MIGRATION_005),
                (6, MIGRATION_006),
            ] {
                conn.execute_batch(sql).unwrap();
                conn.execute(
                    "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, ?2)",
                    params![v, now],
                )
                .unwrap();
            }

            conn.execute(
                "INSERT INTO mangas (id, title, main_url, last_read_chapter_id, unread_count, created_at, updated_at)
                 VALUES ('m-asura', 'The Novel’s Extra', 'https://asurascans.com/comics/the-novels-extra-remake-ab39de10', 'dup-read', 3, ?1, ?1)",
                params![now],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO sources (id, manga_id, source_type, name, url, is_active, created_at)
                 VALUES ('src-asura', 'm-asura', 'asura-scans', 'Asura Scans', 'https://asurascans.com/comics/the-novels-extra-remake-ab39de10', 1, ?1)",
                params![now],
            )
            .unwrap();

            // 3 duplicate rows for Chapter 177 with rotated hashes & different relative dates
            conn.execute(
                "INSERT INTO chapters (id, manga_id, source_id, title, chapter_number, chapter_number_text, url, release_date, detected_at, is_read, read_at, last_page_read, total_pages)
                 VALUES ('dup-old', 'm-asura', 'src-asura', 'Chapter 177', 177.0, 'Chapter 177',
                         'https://asurascans.com/comics/the-novels-extra-remake-1111aaaa/chapter/177', '3 hours ago', ?1, 0, NULL, 1, 17)",
                params![now - 300_000],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO chapters (id, manga_id, source_id, title, chapter_number, chapter_number_text, url, release_date, detected_at, is_read, read_at, last_page_read, total_pages)
                 VALUES ('dup-read', 'm-asura', 'src-asura', 'Chapter 177', 177.0, 'Chapter 177',
                         'https://asurascans.com/comics/the-novels-extra-remake-ab39de10/chapter/177', '6 days ago', ?1, 1, ?2, 12, 17)",
                params![now - 200_000, now - 150_000],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO chapters (id, manga_id, source_id, title, chapter_number, chapter_number_text, url, release_date, detected_at, is_read, read_at, last_page_read, total_pages)
                 VALUES ('dup-newest', 'm-asura', 'src-asura', 'Chapter 177', 177.0, 'Chapter 177',
                         'https://asurascans.com/comics/the-novels-extra-remake-9f02a1cc/chapter/177', 'last week', ?1, 0, NULL, 1, 0)",
                params![now - 10_000],
            )
            .unwrap();
            // Plus 1 distinct unread chapter 178
            conn.execute(
                "INSERT INTO chapters (id, manga_id, source_id, title, chapter_number, chapter_number_text, url, release_date, detected_at, is_read)
                 VALUES ('ch-178', 'm-asura', 'src-asura', 'Chapter 178', 178.0, 'Chapter 178',
                         'https://asurascans.com/comics/the-novels-extra-remake-9f02a1cc/chapter/178', '3 hours ago', ?1, 0)",
                params![now - 5_000],
            )
            .unwrap();

            // Duplicate notifications for the duplicate rows
            conn.execute(
                "INSERT INTO notifications (id, manga_id, chapter_id, title, chapter_number_text, source_name, detected_at, is_read)
                 VALUES ('n1', 'm-asura', 'dup-old', 'The Novel’s Extra', 'Chapter 177', 'Asura Scans', ?1, 0),
                        ('n2', 'm-asura', 'dup-newest', 'The Novel’s Extra', 'Chapter 177', 'Asura Scans', ?2, 0)",
                params![now - 300_000, now - 10_000],
            )
            .unwrap();
        }

        // Opening Database automatically runs Migration 7 deduplication
        let db = Database::open(dir.path().to_path_buf()).unwrap();
        let chapters = db.get_chapters_for_manga("m-asura").unwrap();
        assert_eq!(chapters.len(), 2);

        let ch177 = chapters.iter().find(|c| c.chapter_number == Some(177.0)).unwrap();
        assert_eq!(ch177.id, "dup-newest");
        assert_eq!(ch177.is_read, 1);
        assert_eq!(ch177.read_at, Some(now - 150_000));
        assert_eq!(ch177.last_page_read, 12);
        assert_eq!(ch177.total_pages, 17);
        assert_eq!(ch177.detected_at, now - 300_000);
        assert_eq!(
            ch177.url,
            "https://asurascans.com/comics/the-novels-extra-remake-9f02a1cc/chapter/177"
        );
        assert_eq!(ch177.release_date.as_deref(), Some("last week"));

        // Manga metadata repointed and unread_count recalculated (only ch 178 is unread)
        let manga = db.get_manga_by_id("m-asura").unwrap().unwrap();
        assert_eq!(manga.last_read_chapter_id.as_deref(), Some("dup-newest"));
        assert_eq!(manga.unread_count, 1);

        // Duplicate notifications collapsed to 1
        let notifs = db.list_notifications().unwrap();
        assert_eq!(notifs.len(), 1);
        assert_eq!(notifs[0].chapter_id, "dup-newest");
    }
}
