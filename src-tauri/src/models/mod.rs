use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manga {
    pub id: String,
    pub title: String,
    pub description: String,
    pub cover_url: String,
    #[serde(rename = "type")]
    pub manga_type: String,
    pub status: String,
    pub main_url: String,
    pub author: Option<String>,
    pub artist: Option<String>,
    pub genres: Vec<String>,
    pub alt_titles: Vec<String>,
    pub last_read_chapter_id: Option<String>,
    pub last_read_chapter_number: Option<f64>,
    pub last_known_chapter_number: Option<f64>,
    pub unread_count: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Source {
    pub id: String,
    pub manga_id: String,
    pub source_type: String,
    pub name: String,
    pub url: String,
    pub is_active: i64,
    pub check_interval_minutes: i64,
    pub last_checked_at: Option<i64>,
    pub last_status: String,
    pub error_message: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Chapter {
    pub id: String,
    pub manga_id: String,
    pub source_id: String,
    pub title: String,
    pub chapter_number: Option<f64>,
    pub chapter_number_text: String,
    pub volume: Option<String>,
    pub url: String,
    pub release_date: Option<String>,
    pub detected_at: i64,
    pub is_read: i64,
    pub read_at: Option<i64>,
    pub last_page_read: i64,
    pub total_pages: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReaderPreferences {
    pub manga_id: String,
    pub reading_mode: String,
    pub direction: String,
    pub night_filter: String,
    pub scroll_snap: i64,
    pub fit_mode: String,
    pub auto_mark_read: i64,
    pub last_page: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotificationItem {
    pub id: String,
    pub manga_id: String,
    pub chapter_id: String,
    pub title: String,
    pub chapter_number_text: String,
    pub source_name: String,
    pub detected_at: i64,
    pub is_read: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckLog {
    pub id: String,
    pub manga_id: Option<String>,
    pub source_id: Option<String>,
    pub timestamp: i64,
    pub status: String,
    pub chapters_found: i64,
    pub new_chapters_count: i64,
    pub message: String,
    pub duration_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitoringStatus {
    pub is_running: bool,
    pub is_checking: bool,
    pub last_run_timestamp: Option<i64>,
    pub next_run_timestamp: Option<i64>,
    pub total_tracked_mangas: i64,
    pub total_sources: i64,
    pub check_interval_minutes: i64,
    pub concurrency_limit: i64,
    pub last_check_summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MangaMetadata {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alt_titles: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover_url: Option<String>,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub manga_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    pub main_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub genres: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warnings: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChapterMetadata {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manga_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_id: Option<String>,
    pub title: String,
    pub chapter_number: Option<f64>,
    pub chapter_number_text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume: Option<String>,
    pub url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pages_count: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_position: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warnings: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageImage {
    pub index: usize,
    pub url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChapterPagesResult {
    pub chapter_id: String,
    pub pages: Vec<PageImage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chapter_number_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_chapter_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prev_chapter_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warnings: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisteredSourceInfo {
    pub id: String,
    pub name: String,
    pub domains: Vec<String>,
    pub allow_subdomains: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceHealthEntry {
    pub id: String,
    pub name: String,
    pub status: String,
    pub latency_ms: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockedLogEntry {
    pub timestamp: i64,
    pub url: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecurityStats {
    pub total_blocked: u64,
    pub recent_logs: Vec<BlockedLogEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticResponse {
    pub health: Vec<SourceHealthEntry>,
    pub security: SecurityStats,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MangaDetailResponse {
    pub manga: Manga,
    pub sources: Vec<Source>,
    pub chapters: Vec<Chapter>,
    pub preferences: ReaderPreferences,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateMangaResponse {
    pub id: String,
    pub title: String,
    pub chapters_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub existing: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetReadResponse {
    pub is_read: bool,
    pub unread_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarkPreviousResponse {
    pub success: bool,
    pub unread_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdjacentChapter {
    pub id: String,
    pub chapter_number: Option<f64>,
    pub chapter_number_text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReaderChapterResponse {
    pub chapter: Chapter,
    pub manga: Manga,
    pub preferences: Option<ReaderPreferences>,
    pub pages: Vec<PageImage>,
    pub next_chapter: Option<AdjacentChapter>,
    pub prev_chapter: Option<AdjacentChapter>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReaderProbeResponse {
    pub ok: bool,
    pub chapter_title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manga_title: Option<String>,
    pub chapter_url: String,
    pub source_name: String,
    pub pages_count: usize,
    pub latency_ms: i64,
    pub proxy_working: bool,
    pub first_page_preview_url: Option<String>,
    pub can_open_in_new_tab: bool,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewUrlResponse {
    pub metadata: Option<MangaMetadata>,
    pub chapters: Vec<ChapterMetadata>,
    pub chapters_count: usize,
    pub pages: Option<ChapterPagesResult>,
    pub health: HashMap<String, String>,
    pub warnings: Vec<String>,
    pub source_name: String,
    pub source_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorRunResult {
    pub checked_count: usize,
    pub new_chapters_count: usize,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoverSyncResult {
    pub migrated: usize,
    pub skipped: usize,
    pub failed: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResultItem {
    pub id: String,
    pub title: String,
    pub description: String,
    pub cover_url: String,
    #[serde(rename = "type")]
    pub manga_type: String,
    pub url: String,
}

// Command Input Payloads

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ListMangasFilter {
    #[serde(rename = "type")]
    pub manga_type: Option<String>,
    pub status: Option<String>,
    pub search: Option<String>,
    pub sort: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateMangaInput {
    pub url: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub cover_url: Option<String>,
    #[serde(rename = "type")]
    pub manga_type: Option<String>,
    pub status: Option<String>,
    pub author: Option<String>,
    pub artist: Option<String>,
    pub genres: Option<Vec<String>>,
    pub alt_titles: Option<Vec<String>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateMangaInput {
    pub title: Option<String>,
    pub description: Option<String>,
    pub cover_url: Option<String>,
    #[serde(rename = "type")]
    pub manga_type: Option<String>,
    pub status: Option<String>,
    pub author: Option<String>,
    pub artist: Option<String>,
    pub genres: Option<Vec<String>>,
    pub alt_titles: Option<Vec<String>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddSourceInput {
    pub name: Option<String>,
    pub url: String,
    pub check_interval: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdatePreferencesInput {
    pub reading_mode: Option<String>,
    pub direction: Option<String>,
    pub night_filter: Option<String>,
    pub scroll_snap: Option<bool>,
    pub fit_mode: Option<String>,
    pub auto_mark_read: Option<bool>,
    pub last_page: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeReaderInput {
    pub chapter_id: Option<String>,
    pub url: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorConfigInput {
    pub interval_minutes: i64,
    pub concurrency: i64,
    pub notifications_enabled: bool,
}
