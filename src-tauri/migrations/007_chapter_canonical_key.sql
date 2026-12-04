-- Migration 7: Add canonical_key column to chapters for stable cross-scrape deduplication.
-- Backfill, read-status-preserving deduplication, and unique index creation run atomically in Database::apply_migrations.
ALTER TABLE chapters ADD COLUMN canonical_key TEXT;
