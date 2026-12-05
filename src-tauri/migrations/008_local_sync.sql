-- Local network bidirectional synchronization metadata, paired devices, tombstones, and history.
-- Note: additive updated_at / read_updated_at columns on existing tables are ensured programmatically
-- in Database::apply_migrations using PRAGMA table_info checks so upgrades remain idempotent.

CREATE TABLE IF NOT EXISTS sync_device_state (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  device_id TEXT NOT NULL,
  device_name TEXT NOT NULL,
  platform TEXT NOT NULL,
  auto_sync_enabled INTEGER NOT NULL DEFAULT 0,
  sync_port INTEGER NOT NULL DEFAULT 47831,
  created_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS sync_paired_devices (
  device_id TEXT PRIMARY KEY,
  device_name TEXT NOT NULL,
  platform TEXT NOT NULL,
  shared_key_hex TEXT NOT NULL,
  key_fingerprint TEXT NOT NULL,
  last_host TEXT,
  last_port INTEGER,
  paired_at INTEGER NOT NULL,
  last_sync_at INTEGER,
  last_remote_watermark INTEGER NOT NULL DEFAULT 0,
  last_local_watermark INTEGER NOT NULL DEFAULT 0,
  auto_sync_enabled INTEGER NOT NULL DEFAULT 1,
  revoked INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS sync_tombstones (
  entity_type TEXT NOT NULL,
  entity_id TEXT NOT NULL,
  canonical_ref TEXT,
  deleted_at INTEGER NOT NULL,
  device_id TEXT NOT NULL,
  PRIMARY KEY (entity_type, entity_id)
);

CREATE TABLE IF NOT EXISTS sync_history (
  id TEXT PRIMARY KEY,
  peer_device_id TEXT NOT NULL,
  peer_name TEXT NOT NULL,
  direction TEXT NOT NULL,
  status TEXT NOT NULL,
  started_at INTEGER NOT NULL,
  finished_at INTEGER NOT NULL,
  sent_count INTEGER NOT NULL DEFAULT 0,
  received_count INTEGER NOT NULL DEFAULT 0,
  merged_count INTEGER NOT NULL DEFAULT 0,
  conflicts_resolved INTEGER NOT NULL DEFAULT 0,
  covers_transferred INTEGER NOT NULL DEFAULT 0,
  error_message TEXT
);

CREATE INDEX IF NOT EXISTS idx_sync_tombstones_deleted_at ON sync_tombstones(deleted_at);
CREATE INDEX IF NOT EXISTS idx_sync_history_started_at ON sync_history(started_at DESC);
