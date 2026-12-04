use crate::models::{
    AdjacentChapter, Chapter, CheckLog, ListMangasFilter, Manga, NotificationItem,
    ReaderPreferences, Source,
};
use crate::utils::{now_millis, parse_json_string_array};
use rusqlite::{params, Connection, OptionalExtension, Row, Transaction};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const MIGRATION_001: &str = include_str!("../../migrations/001_initial_schema.sql");
const MIGRATION_002: &str = include_str!("../../migrations/002_source_parsers.sql");
const MIGRATION_003: &str = include_str!("../../migrations/003_manga_genres_alt_titles.sql");
const MIGRATION_004: &str = include_str!("../../migrations/004_parser_test_columns.sql");
const MIGRATION_005: &str = include_str!("../../migrations/005_nullable_chapter_number.sql");
const MIGRATION_006: &str = include_str!("../../migrations/006_retire_parser_configs.sql");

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
        Ok(())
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
                    "INSERT INTO sources (id, manga_id, source_type, name, url, is_active, check_interval_minutes, last_checked_at, last_status, created_at)
                     VALUES (?1, ?2, 'mangadex', 'MangaDex (Oficial)', ?3, 1, 30, ?4, 'ok', ?5)",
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
                tx.execute(
                    "INSERT INTO chapters (id, manga_id, source_id, title, chapter_number, chapter_number_text, url, release_date, detected_at, is_read, read_at)
                     VALUES (?1, 'solo-leveling-seed', 'src-solo-leveling-seed', ?2, ?3, ?4, ?5, '2024-01-10', ?6, ?7, ?8)",
                    params![
                        cid,
                        title,
                        num,
                        format!("Capítulo {}", num as i64),
                        url,
                        now - 86_400_000 * (5 - num as i64),
                        is_read,
                        read_at
                    ],
                )?;
            }

            let fr_chapters = [
                ("fr-ch-01", 1.0_f64, "Capítulo 1: O Fim da Aventura", "https://mangadex.org/chapter/sample-fr-1"),
                ("fr-ch-02", 2.0_f64, "Capítulo 2: A Mentira do Mago", "https://mangadex.org/chapter/sample-fr-2"),
                ("fr-ch-03", 3.0_f64, "Capítulo 3: Flores Lunares Azuis", "https://mangadex.org/chapter/sample-fr-3"),
            ];
            for (cid, num, title, url) in fr_chapters {
                tx.execute(
                    "INSERT INTO chapters (id, manga_id, source_id, title, chapter_number, chapter_number_text, url, release_date, detected_at, is_read, read_at)
                     VALUES (?1, 'frieren-seed', 'src-frieren-seed', ?2, ?3, ?4, ?5, '2024-02-15', ?6, 0, NULL)",
                    params![
                        cid,
                        title,
                        num,
                        format!("Capítulo {}", num as i64),
                        url,
                        now - 86_400_000 * (4 - num as i64)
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
                    "INSERT OR REPLACE INTO monitor_config (key, value) VALUES (?1, ?2)",
                    params![k, v],
                )?;
            }

            tx.execute(
                "INSERT INTO check_logs (id, manga_id, source_id, timestamp, status, chapters_found, new_chapters_count, message, duration_ms)
                 VALUES ('init-log-1', 'solo-leveling-seed', 'src-solo-leveling-seed', ?1, 'success', 4, 1, 'Verificação automática inicial concluída com êxito.', 420)",
                params![now - 1_800_000],
            )?;

            tx.execute(
                "INSERT INTO notifications (id, manga_id, chapter_id, title, chapter_number_text, source_name, detected_at, is_read)
                 VALUES ('notif-init-1', 'solo-leveling-seed', 'sl-ch-04', 'Solo Leveling (Only I Level Up)', 'Capítulo 4', 'MangaDex (Oficial)', ?1, 0)",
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
        assert_eq!(versions, 6);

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
}
