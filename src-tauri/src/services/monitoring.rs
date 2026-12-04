use crate::database::Database;
use crate::models::{MonitorRunResult, MonitoringStatus};
use crate::services::sources::SourceRegistry;
use crate::utils::{normalize_chapter_url_identity, now_millis, short_id, stable_url_hash};
use futures::stream::{self, StreamExt};
use rusqlite::{params, OptionalExtension};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Emitter};
use tauri_plugin_notification::NotificationExt;
use tokio::sync::Notify;
use tokio::time::{sleep, Duration};

#[derive(Debug, Clone)]
pub struct MonitorConfig {
    pub check_interval_minutes: i64,
    pub concurrency_limit: i64,
    pub notifications_enabled: bool,
}

#[derive(Debug, Clone)]
struct ActiveSourceRow {
    id: String,
    manga_id: String,
    name: String,
    url: String,
    manga_title: String,
    last_known_chapter_number: Option<f64>,
}

pub struct MonitoringService {
    db: Arc<Database>,
    registry: Arc<SourceRegistry>,
    is_running: AtomicBool,
    is_checking: AtomicBool,
    last_run_time: AtomicI64, // 0 means None
    reschedule: Notify,
}

impl MonitoringService {
    pub fn new(db: Arc<Database>, registry: Arc<SourceRegistry>) -> Self {
        Self {
            db,
            registry,
            is_running: AtomicBool::new(false),
            is_checking: AtomicBool::new(false),
            last_run_time: AtomicI64::new(0),
            reschedule: Notify::new(),
        }
    }

    pub fn start_background_loop(self: &Arc<Self>, app_handle: AppHandle) {
        if self.is_running.swap(true, Ordering::SeqCst) {
            return;
        }
        let service = Arc::clone(self);
        tauri::async_runtime::spawn(async move {
            // Initial check 10 seconds after startup (matching Express behavior)
            tokio::select! {
                _ = sleep(Duration::from_secs(10)) => {
                    let _ = service.run_verification_cycle(None, Some(&app_handle)).await;
                }
                _ = service.reschedule.notified() => {}
            }

            while service.is_running.load(Ordering::SeqCst) {
                let config = service.get_config();
                let wait_secs = (config.check_interval_minutes.max(1) as u64) * 60;
                tokio::select! {
                    _ = sleep(Duration::from_secs(wait_secs)) => {
                        let _ = service.run_verification_cycle(None, Some(&app_handle)).await;
                    }
                    _ = service.reschedule.notified() => {
                        // Reschedule loop immediately with new interval
                    }
                }
            }
        });
    }

    pub fn get_config(&self) -> MonitorConfig {
        let query_key = |key: &str| -> Option<String> {
            self.db
                .with_conn(|conn| {
                    conn.query_row(
                        "SELECT value FROM monitor_config WHERE key = ?1",
                        params![key],
                        |row| row.get::<_, String>(0),
                    )
                    .optional()
                })
                .ok()
                .flatten()
        };

        let check_interval_minutes = query_key("check_interval_minutes")
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(30)
            .clamp(1, 1440);
        let concurrency_limit = query_key("concurrency_limit")
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(3)
            .clamp(1, 10);
        let notifications_enabled = query_key("notifications_enabled")
            .map(|v| v == "1")
            .unwrap_or(true);

        MonitorConfig {
            check_interval_minutes,
            concurrency_limit,
            notifications_enabled,
        }
    }

    pub fn update_config(
        &self,
        interval_minutes: i64,
        concurrency: i64,
        notifications_enabled: bool,
    ) -> Result<(), String> {
        let interval = interval_minutes.clamp(1, 1440);
        let conc = concurrency.clamp(1, 10);
        let notif_val = if notifications_enabled { "1" } else { "0" };

        self.db.with_transaction(|tx| {
            tx.execute(
                "INSERT OR REPLACE INTO monitor_config (key, value) VALUES ('check_interval_minutes', ?1)",
                params![interval.to_string()],
            )?;
            tx.execute(
                "INSERT OR REPLACE INTO monitor_config (key, value) VALUES ('concurrency_limit', ?1)",
                params![conc.to_string()],
            )?;
            tx.execute(
                "INSERT OR REPLACE INTO monitor_config (key, value) VALUES ('notifications_enabled', ?1)",
                params![notif_val],
            )?;
            Ok(())
        })?;

        self.reschedule.notify_one();
        Ok(())
    }

    pub fn get_status(&self) -> Result<MonitoringStatus, String> {
        let config = self.get_config();
        let (total_tracked_mangas, total_sources, last_check_summary) = self.db.with_conn(|conn| {
            let mangas_count: i64 =
                conn.query_row("SELECT COUNT(*) FROM mangas", [], |r| r.get(0))?;
            let sources_count: i64 = conn.query_row(
                "SELECT COUNT(*) FROM sources WHERE is_active = 1",
                [],
                |r| r.get(0),
            )?;
            let last_msg: Option<String> = conn
                .query_row(
                    "SELECT message FROM check_logs ORDER BY timestamp DESC LIMIT 1",
                    [],
                    |r| r.get(0),
                )
                .optional()?;
            Ok((
                mangas_count,
                sources_count,
                last_msg.unwrap_or_else(|| "Nenhuma verificação executada ainda.".to_string()),
            ))
        })?;

        let raw_last = self.last_run_time.load(Ordering::SeqCst);
        let last_run_timestamp = if raw_last > 0 { Some(raw_last) } else { None };
        let next_run_timestamp = Some(match last_run_timestamp {
            Some(ts) => ts + config.check_interval_minutes * 60 * 1000,
            None => now_millis() + 10_000,
        });

        Ok(MonitoringStatus {
            is_running: self.is_running.load(Ordering::SeqCst),
            is_checking: self.is_checking.load(Ordering::SeqCst),
            last_run_timestamp,
            next_run_timestamp,
            total_tracked_mangas,
            total_sources,
            check_interval_minutes: config.check_interval_minutes,
            concurrency_limit: config.concurrency_limit,
            last_check_summary,
        })
    }

    pub async fn run_verification_cycle(
        &self,
        target_manga_id: Option<&str>,
        app_handle: Option<&AppHandle>,
    ) -> MonitorRunResult {
        if self
            .is_checking
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return MonitorRunResult {
                checked_count: 0,
                new_chapters_count: 0,
                errors: vec!["Uma verificação já está em andamento.".to_string()],
            };
        }

        self.last_run_time.store(now_millis(), Ordering::SeqCst);

        let sources = match self.load_active_sources(target_manga_id) {
            Ok(list) => list,
            Err(err) => {
                self.is_checking.store(false, Ordering::SeqCst);
                return MonitorRunResult {
                    checked_count: 0,
                    new_chapters_count: 0,
                    errors: vec![err],
                };
            }
        };

        let config = self.get_config();
        let concurrency = config.concurrency_limit.max(1) as usize;
        let notifications_enabled = config.notifications_enabled;

        let results: Vec<Result<(usize, usize, String), String>> = stream::iter(sources)
            .map(|source| async move {
                let start = now_millis();
                match self.check_single_source(&source, notifications_enabled).await {
                    Ok((new_count, total_found)) => {
                        let msg = if new_count > 0 {
                            format!(
                                "Detectado(s) {new_count} novo(s) capítulo(s) para \"{}\".",
                                source.manga_title
                            )
                        } else {
                            format!(
                                "Verificação OK para \"{}\" ({total_found} capítulos catalogados).",
                                source.manga_title
                            )
                        };
                        let status = if new_count > 0 {
                            "new_chapters"
                        } else {
                            "success"
                        };
                        let now = now_millis();
                        let _ = self.db.with_conn(|conn| {
                            conn.execute(
                                "INSERT INTO check_logs (id, manga_id, source_id, timestamp, status, chapters_found, new_chapters_count, message, duration_ms)
                                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                                params![
                                    short_id("log"),
                                    source.manga_id,
                                    source.id,
                                    now,
                                    status,
                                    total_found as i64,
                                    new_count as i64,
                                    msg,
                                    now - start
                                ],
                            )?;
                            conn.execute(
                                "UPDATE sources SET last_checked_at = ?1, last_status = 'ok', error_message = NULL WHERE id = ?2",
                                params![now, source.id],
                            )?;
                            Ok(())
                        });
                        Ok((new_count, total_found, source.manga_title))
                    }
                    Err(err_msg) => {
                        let now = now_millis();
                        let _ = self.db.with_conn(|conn| {
                            conn.execute(
                                "INSERT INTO check_logs (id, manga_id, source_id, timestamp, status, chapters_found, new_chapters_count, message, duration_ms)
                                 VALUES (?1, ?2, ?3, ?4, 'error', 0, 0, ?5, ?6)",
                                params![
                                    short_id("log"),
                                    source.manga_id,
                                    source.id,
                                    now,
                                    format!("Falha: {err_msg}"),
                                    now - start
                                ],
                            )?;
                            conn.execute(
                                "UPDATE sources SET last_checked_at = ?1, last_status = 'error', error_message = ?2 WHERE id = ?3",
                                params![now, err_msg, source.id],
                            )?;
                            Ok(())
                        });
                        Err(format!("{}: {err_msg}", source.manga_title))
                    }
                }
            })
            .buffer_unordered(concurrency)
            .collect()
            .await;

        let mut checked_count = 0usize;
        let mut total_new_chapters = 0usize;
        let mut errors = Vec::new();
        let mut updated_titles = Vec::new();

        for item in results {
            match item {
                Ok((new_count, _, title)) => {
                    checked_count += 1;
                    total_new_chapters += new_count;
                    if new_count > 0 {
                        updated_titles.push((title, new_count));
                    }
                }
                Err(e) => errors.push(e),
            }
        }

        self.is_checking.store(false, Ordering::SeqCst);

        if total_new_chapters > 0 {
            if let Some(handle) = app_handle {
                let _ = handle.emit("notifications-updated", total_new_chapters);
                if notifications_enabled {
                    let body = if updated_titles.len() == 1 {
                        format!(
                            "{} novo(s) capítulo(s) em {}",
                            updated_titles[0].1, updated_titles[0].0
                        )
                    } else {
                        format!(
                            "{total_new_chapters} novo(s) capítulo(s) em {} obras.",
                            updated_titles.len()
                        )
                    };
                    let _ = handle
                        .notification()
                        .builder()
                        .title("MangaX — Novos capítulos")
                        .body(body)
                        .show();
                }
            }
        }

        MonitorRunResult {
            checked_count,
            new_chapters_count: total_new_chapters,
            errors,
        }
    }

    fn load_active_sources(
        &self,
        target_manga_id: Option<&str>,
    ) -> Result<Vec<ActiveSourceRow>, String> {
        self.db.with_conn(|conn| {
            let map_row = |row: &rusqlite::Row<'_>| -> Result<ActiveSourceRow, rusqlite::Error> {
                Ok(ActiveSourceRow {
                    id: row.get(0)?,
                    manga_id: row.get(1)?,
                    name: row.get(2)?,
                    url: row.get(3)?,
                    manga_title: row.get(4)?,
                    last_known_chapter_number: row.get(5)?,
                })
            };

            if let Some(manga_id) = target_manga_id {
                let mut stmt = conn.prepare(
                    "SELECT s.id, s.manga_id, s.name, s.url, m.title, m.last_known_chapter_number
                     FROM sources s JOIN mangas m ON s.manga_id = m.id
                     WHERE s.is_active = 1 AND NOT (s.source_type = 'custom' AND s.url LIKE 'custom://%')
                       AND s.manga_id = ?1",
                )?;
                let rows = stmt
                    .query_map(params![manga_id], map_row)?
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(rows)
            } else {
                let mut stmt = conn.prepare(
                    "SELECT s.id, s.manga_id, s.name, s.url, m.title, m.last_known_chapter_number
                     FROM sources s JOIN mangas m ON s.manga_id = m.id
                     WHERE s.is_active = 1 AND NOT (s.source_type = 'custom' AND s.url LIKE 'custom://%')",
                )?;
                let rows = stmt
                    .query_map([], map_row)?
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(rows)
            }
        })
    }

    async fn check_single_source(
        &self,
        source: &ActiveSourceRow,
        notifications_enabled: bool,
    ) -> Result<(usize, usize), String> {
        let extractor = self.registry.get_source_for_url(&source.url)?;
        let chapters = extractor.extract_chapters(&source.url).await?;
        if chapters.is_empty() {
            return Ok((0, 0));
        }

        let total_found = chapters.len();
        let existing_urls: Vec<String> = self.db.with_conn(|conn| {
            let mut stmt = conn.prepare("SELECT url FROM chapters WHERE manga_id = ?1")?;
            let rows = stmt
                .query_map(params![source.manga_id], |row| row.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })?;

        let mut existing_url_set: HashSet<String> = existing_urls
            .iter()
            .map(|u| normalize_chapter_url_identity(u))
            .filter(|u| !u.is_empty())
            .collect();

        let mut new_count = 0usize;
        let mut max_found_number = source.last_known_chapter_number.unwrap_or(0.0);
        let now = now_millis();

        self.db.with_transaction(|tx| {
            for chapter in &chapters {
                if let Some(num) = chapter.chapter_number {
                    if num > max_found_number {
                        max_found_number = num;
                    }
                }
                let normalized_url = normalize_chapter_url_identity(&chapter.url);
                if !normalized_url.is_empty() && existing_url_set.insert(normalized_url.clone()) {
                    new_count += 1;
                    let chapter_id =
                        format!("ch-{}-{}", source.manga_id, stable_url_hash(&normalized_url));
                    let title = if chapter.title.is_empty() {
                        &chapter.chapter_number_text
                    } else {
                        &chapter.title
                    };

                    tx.execute(
                        "INSERT OR IGNORE INTO chapters (id, manga_id, source_id, title, chapter_number, chapter_number_text, volume, url, release_date, detected_at, is_read)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 0)",
                        params![
                            chapter_id,
                            source.manga_id,
                            source.id,
                            title,
                            chapter.chapter_number,
                            chapter.chapter_number_text,
                            chapter.volume,
                            chapter.url,
                            chapter.release_date,
                            now
                        ],
                    )?;

                    if notifications_enabled {
                        tx.execute(
                            "INSERT INTO notifications (id, manga_id, chapter_id, title, chapter_number_text, source_name, detected_at, is_read)
                             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0)",
                            params![
                                short_id("notif"),
                                source.manga_id,
                                chapter_id,
                                source.manga_title,
                                chapter.chapter_number_text,
                                source.name,
                                now
                            ],
                        )?;
                    }
                }
            }

            let unread_count: i64 = tx.query_row(
                "SELECT COUNT(*) FROM chapters WHERE manga_id = ?1 AND is_read = 0",
                params![source.manga_id],
                |row| row.get(0),
            )?;

            tx.execute(
                "UPDATE mangas SET last_known_chapter_number = ?1, unread_count = ?2, updated_at = ?3 WHERE id = ?4",
                params![max_found_number, unread_count, now, source.manga_id],
            )?;

            Ok(())
        })?;

        Ok((new_count, total_found))
    }
}
