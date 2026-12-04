-- Migration 5: Allow NULL chapter_number for special chapters
PRAGMA foreign_keys = OFF;
CREATE TABLE chapters_v5 (
  id TEXT PRIMARY KEY,
  manga_id TEXT NOT NULL,
  source_id TEXT NOT NULL,
  title TEXT,
  chapter_number REAL,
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
INSERT INTO chapters_v5 (id, manga_id, source_id, title, chapter_number, chapter_number_text, volume, url, release_date, detected_at, is_read, read_at, last_page_read, total_pages)
  SELECT id, manga_id, source_id, title, chapter_number, chapter_number_text, volume, url, release_date, detected_at, is_read, read_at, last_page_read, total_pages FROM chapters;
DROP TABLE chapters;
ALTER TABLE chapters_v5 RENAME TO chapters;
CREATE INDEX IF NOT EXISTS idx_chapters_manga_num ON chapters(manga_id, chapter_number);
CREATE INDEX IF NOT EXISTS idx_chapters_unread ON chapters(manga_id, is_read);
PRAGMA foreign_keys = ON;
