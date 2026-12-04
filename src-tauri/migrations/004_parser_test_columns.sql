-- Migration 4: Historical source_parsers test columns
ALTER TABLE source_parsers ADD COLUMN last_test_at INTEGER;
ALTER TABLE source_parsers ADD COLUMN last_test_status TEXT;
ALTER TABLE source_parsers ADD COLUMN last_successful_test_at INTEGER;
