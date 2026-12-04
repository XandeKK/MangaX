-- Migration 3: Add genres_json and alt_titles_json to mangas
ALTER TABLE mangas ADD COLUMN genres_json TEXT NOT NULL DEFAULT '[]';
ALTER TABLE mangas ADD COLUMN alt_titles_json TEXT NOT NULL DEFAULT '[]';
