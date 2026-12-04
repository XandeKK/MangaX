-- Migration 1: Core MangaX schema
CREATE TABLE IF NOT EXISTS mangas (
  id TEXT PRIMARY KEY,
  title TEXT NOT NULL,
  description TEXT,
  cover_url TEXT,
  type TEXT NOT NULL DEFAULT 'manga',
  status TEXT NOT NULL DEFAULT 'ongoing',
  main_url TEXT NOT NULL,
  author TEXT,
  artist TEXT,
  last_read_chapter_id TEXT,
  last_read_chapter_number REAL,
  last_known_chapter_number REAL,
  unread_count INTEGER DEFAULT 0,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS sources (
  id TEXT PRIMARY KEY,
  manga_id TEXT NOT NULL,
  source_type TEXT NOT NULL,
  name TEXT NOT NULL,
  url TEXT NOT NULL,
  is_active INTEGER DEFAULT 1,
  check_interval_minutes INTEGER DEFAULT 30,
  last_checked_at INTEGER,
  last_status TEXT DEFAULT 'ok',
  error_message TEXT,
  created_at INTEGER NOT NULL,
  FOREIGN KEY (manga_id) REFERENCES mangas(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS chapters (
  id TEXT PRIMARY KEY,
  manga_id TEXT NOT NULL,
  source_id TEXT NOT NULL,
  title TEXT,
  chapter_number REAL NOT NULL,
  chapter_number_text TEXT NOT NULL,
  volume TEXT,
  url TEXT NOT NULL,
  release_date TEXT,
  detected_at INTEGER NOT NULL,
  is_read INTEGER DEFAULT 0,
  read_at INTEGER,
  last_page_read INTEGER DEFAULT 1,
  total_pages INTEGER DEFAULT 0,
  FOREIGN KEY (manga_id) REFERENCES mangas(id) ON DELETE CASCADE,
  FOREIGN KEY (source_id) REFERENCES sources(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS reader_preferences (
  manga_id TEXT PRIMARY KEY,
  reading_mode TEXT DEFAULT 'single',
  direction TEXT DEFAULT 'rtl',
  night_filter TEXT DEFAULT 'none',
  scroll_snap INTEGER DEFAULT 0,
  fit_mode TEXT DEFAULT 'fit_width',
  auto_mark_read INTEGER DEFAULT 1,
  last_page INTEGER DEFAULT 1,
  updated_at INTEGER NOT NULL,
  FOREIGN KEY (manga_id) REFERENCES mangas(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS monitor_config (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS check_logs (
  id TEXT PRIMARY KEY,
  manga_id TEXT,
  source_id TEXT,
  timestamp INTEGER NOT NULL,
  status TEXT NOT NULL,
  chapters_found INTEGER DEFAULT 0,
  new_chapters_count INTEGER DEFAULT 0,
  message TEXT,
  duration_ms INTEGER DEFAULT 0
);

CREATE TABLE IF NOT EXISTS notifications (
  id TEXT PRIMARY KEY,
  manga_id TEXT NOT NULL,
  chapter_id TEXT NOT NULL,
  title TEXT NOT NULL,
  chapter_number_text TEXT NOT NULL,
  source_name TEXT NOT NULL,
  detected_at INTEGER NOT NULL,
  is_read INTEGER DEFAULT 0
);

CREATE INDEX IF NOT EXISTS idx_chapters_manga_num ON chapters(manga_id, chapter_number);
CREATE INDEX IF NOT EXISTS idx_chapters_unread ON chapters(manga_id, is_read);
CREATE INDEX IF NOT EXISTS idx_sources_manga ON sources(manga_id);
CREATE INDEX IF NOT EXISTS idx_notifications_read ON notifications(is_read);
CREATE INDEX IF NOT EXISTS idx_check_logs_time ON check_logs(timestamp);
