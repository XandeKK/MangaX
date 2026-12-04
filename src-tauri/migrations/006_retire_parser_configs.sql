-- Migration 6: Retire source parser configuration without touching tracked titles or reading progress
UPDATE sources
  SET source_type = 'unsupported',
      last_status = 'error',
      error_message = 'No registered adapter supports this source URL.'
  WHERE source_type LIKE 'parser:%' OR source_type = 'generic-auto';
DROP INDEX IF EXISTS idx_source_parsers_enabled;
DROP TABLE IF EXISTS source_parsers;
