use serde::{Deserialize, Serialize};

pub const SYNC_PROTOCOL_VERSION: u32 = 1;
pub const DEFAULT_SYNC_PORT: u16 = 47831;
pub const DISCOVERY_UDP_PORT: u16 = 47832;
pub const PAIRING_TOKEN_TTL_MS: i64 = 5 * 60 * 1000; // 5 minutes
pub const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024; // 16 MB
pub const MAX_COVER_BLOB_BYTES: usize = 5 * 1024 * 1024; // 5 MB per cover
pub const MAX_COVERS_PER_SYNC: usize = 64;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncDeviceIdentity {
    pub device_id: String,
    pub device_name: String,
    pub platform: String,
    pub auto_sync_enabled: bool,
    pub sync_port: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingQrPayload {
    pub v: u32,
    pub device_id: String,
    pub device_name: String,
    pub platform: String,
    pub hosts: Vec<String>,
    pub port: u16,
    pub token: String,
    pub expires_at: i64,
}

/// Internal DB row for a paired device including its 256-bit shared secret (never serialized to UI).
#[derive(Debug, Clone)]
pub struct PairedDeviceRecord {
    pub device_id: String,
    pub device_name: String,
    pub platform: String,
    pub shared_key_hex: String,
    pub key_fingerprint: String,
    pub last_host: Option<String>,
    pub last_port: Option<u16>,
    pub paired_at: i64,
    pub last_sync_at: Option<i64>,
    pub last_remote_watermark: i64,
    pub last_local_watermark: i64,
    pub auto_sync_enabled: bool,
    pub revoked: bool,
}

/// Frontend-safe paired device view (explicitly omits the raw shared secret).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairedDeviceInfo {
    pub device_id: String,
    pub device_name: String,
    pub platform: String,
    pub key_fingerprint: String,
    pub last_host: Option<String>,
    pub last_port: Option<u16>,
    pub paired_at: i64,
    pub last_sync_at: Option<i64>,
    pub auto_sync_enabled: bool,
}

impl From<&PairedDeviceRecord> for PairedDeviceInfo {
    fn from(r: &PairedDeviceRecord) -> Self {
        Self {
            device_id: r.device_id.clone(),
            device_name: r.device_name.clone(),
            platform: r.platform.clone(),
            key_fingerprint: r.key_fingerprint.clone(),
            last_host: r.last_host.clone(),
            last_port: r.last_port,
            paired_at: r.paired_at,
            last_sync_at: r.last_sync_at,
            auto_sync_enabled: r.auto_sync_enabled,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredPeer {
    pub device_id: String,
    pub device_name: String,
    pub platform: String,
    pub host: String,
    pub port: u16,
    pub pairing_active: bool,
    pub already_paired: bool,
    pub seen_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncProgressEvent {
    pub peer_device_id: String,
    pub peer_name: String,
    pub phase: String,
    pub percent: u8,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct MergeStats {
    pub mangas_merged: usize,
    pub sources_merged: usize,
    pub chapters_merged: usize,
    pub preferences_merged: usize,
    pub config_merged: usize,
    pub notifications_merged: usize,
    pub tombstones_applied: usize,
    pub conflicts_resolved: usize,
    pub missing_cover_filenames: Vec<String>,
}

impl MergeStats {
    pub fn total_merged(&self) -> usize {
        self.mangas_merged
            + self.sources_merged
            + self.chapters_merged
            + self.preferences_merged
            + self.config_merged
            + self.notifications_merged
            + self.tombstones_applied
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncRunSummary {
    pub peer_device_id: String,
    pub peer_name: String,
    pub direction: String,
    pub sent_count: usize,
    pub received_count: usize,
    pub merged_count: usize,
    pub conflicts_resolved: usize,
    pub covers_transferred: usize,
    pub started_at: i64,
    pub finished_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncHistoryEntry {
    pub id: String,
    pub peer_device_id: String,
    pub peer_name: String,
    pub direction: String,
    pub status: String,
    pub started_at: i64,
    pub finished_at: i64,
    pub sent_count: i64,
    pub received_count: i64,
    pub merged_count: i64,
    pub conflicts_resolved: i64,
    pub covers_transferred: i64,
    pub error_message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncStatusResponse {
    pub device: SyncDeviceIdentity,
    pub is_hosting: bool,
    pub host_port: u16,
    pub local_ips: Vec<String>,
    pub pairing: Option<PairingQrPayload>,
    pub is_syncing: bool,
    pub active_progress: Option<SyncProgressEvent>,
    pub last_error: Option<String>,
    pub last_summary: Option<SyncRunSummary>,
    pub paired_devices: Vec<PairedDeviceInfo>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairWithDeviceInput {
    pub host: String,
    pub port: u16,
    pub token: String,
    pub expected_device_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSyncSettingsInput {
    pub device_name: Option<String>,
    pub auto_sync_enabled: Option<bool>,
    pub sync_port: Option<u16>,
    pub peer_auto_sync: Option<PeerAutoSyncToggle>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerAutoSyncToggle {
    pub device_id: String,
    pub enabled: bool,
}

// ==================== RECORD-LEVEL SYNC PAYLOADS ====================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncMangaRecord {
    pub id: String,
    pub title: String,
    pub description: String,
    pub cover_url: String,
    pub manga_type: String,
    pub status: String,
    pub main_url: String,
    pub author: Option<String>,
    pub artist: Option<String>,
    pub genres_json: String,
    pub alt_titles_json: String,
    pub last_known_chapter_number: Option<f64>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncSourceRecord {
    pub id: String,
    pub manga_id: String,
    pub source_type: String,
    pub name: String,
    pub url: String,
    pub is_active: i64,
    pub check_interval_minutes: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncChapterRecord {
    pub id: String,
    pub manga_id: String,
    pub source_id: String,
    pub canonical_key: String,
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
    pub updated_at: i64,
    pub read_updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncPreferenceRecord {
    pub manga_id: String,
    pub reading_mode: String,
    pub direction: String,
    pub night_filter: String,
    pub scroll_snap: i64,
    pub fit_mode: String,
    pub auto_mark_read: i64,
    pub last_page: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncMonitorConfigRecord {
    pub key: String,
    pub value: String,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncNotificationRecord {
    pub id: String,
    pub manga_id: String,
    pub chapter_id: String,
    pub title: String,
    pub chapter_number_text: String,
    pub source_name: String,
    pub detected_at: i64,
    pub is_read: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncTombstoneRecord {
    pub entity_type: String,
    pub entity_id: String,
    pub canonical_ref: Option<String>,
    pub deleted_at: i64,
    pub device_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SyncDeltaBundle {
    pub device_id: String,
    pub device_name: String,
    pub platform: String,
    pub since_watermark: i64,
    pub generated_at: i64,
    pub mangas: Vec<SyncMangaRecord>,
    pub sources: Vec<SyncSourceRecord>,
    pub chapters: Vec<SyncChapterRecord>,
    pub preferences: Vec<SyncPreferenceRecord>,
    pub monitor_config: Vec<SyncMonitorConfigRecord>,
    pub notifications: Vec<SyncNotificationRecord>,
    pub tombstones: Vec<SyncTombstoneRecord>,
}

impl SyncDeltaBundle {
    pub fn record_count(&self) -> usize {
        self.mangas.len()
            + self.sources.len()
            + self.chapters.len()
            + self.preferences.len()
            + self.monitor_config.len()
            + self.notifications.len()
            + self.tombstones.len()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CoverBlobPayload {
    pub filename: String,
    pub sha256_hex: String,
    pub data_base64: String,
}

// ==================== WIRE HANDSHAKE & ENCRYPTED MESSAGES ====================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HandshakeClientHello {
    pub protocol_version: u32,
    pub mode: String, // "pair" | "sync"
    pub device_id: String,
    pub device_name: String,
    pub platform: String,
    pub client_nonce_hex: String,
    /// For "pair" mode: HMAC(pairing_key, "pair-client" || device_id || client_nonce)
    pub token_proof_hex: Option<String>,
    /// For "sync" mode: HMAC(shared_key, "sync-client-hello" || device_id || client_nonce)
    pub auth_mac_hex: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HandshakeServerHello {
    pub ok: bool,
    pub error: Option<String>,
    pub protocol_version: u32,
    pub device_id: String,
    pub device_name: String,
    pub platform: String,
    pub server_nonce_hex: String,
    pub auth_mac_hex: String,
    /// For "pair" mode: ChaCha20-Poly1305 encrypted 32-byte persistent shared key
    pub encrypted_shared_key: Option<EncryptedWirePayload>,
    pub key_fingerprint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EncryptedWirePayload {
    pub seq: u64,
    pub nonce_hex: String,
    pub ciphertext_b64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SyncWireMessage {
    SyncInit {
        last_remote_watermark: i64,
        local_watermark: i64,
    },
    SyncInitAck {
        host_last_remote_watermark: i64,
        host_local_watermark: i64,
    },
    SyncDelta {
        bundle: SyncDeltaBundle,
    },
    SyncDeltaAck {
        stats: MergeStats,
        new_watermark: i64,
        requested_covers: Vec<String>,
    },
    CoverBatch {
        covers: Vec<CoverBlobPayload>,
    },
    CoverBatchAck {
        saved_count: usize,
    },
    SyncComplete {
        ok: bool,
    },
    Error {
        message: String,
    },
}

// ==================== UDP LAN DISCOVERY BEACONS ====================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveryProbe {
    pub magic: String,
    pub protocol_version: u32,
    pub requester_device_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveryBeacon {
    pub magic: String,
    pub protocol_version: u32,
    pub device_id: String,
    pub device_name: String,
    pub platform: String,
    pub port: u16,
    pub pairing_active: bool,
}

pub const DISCOVERY_MAGIC: &str = "MANGAX_LAN_SYNC_V1";
