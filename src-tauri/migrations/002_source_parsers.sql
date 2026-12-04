-- Migration 2: Historical source_parsers table (retired in migration 6)
CREATE TABLE IF NOT EXISTS source_parsers (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  version INTEGER NOT NULL,
  base_url TEXT NOT NULL,
  domains_json TEXT NOT NULL,
  config_json TEXT NOT NULL,
  enabled INTEGER NOT NULL DEFAULT 1,
  validation_status TEXT NOT NULL DEFAULT 'valid',
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_source_parsers_enabled ON source_parsers(enabled);
