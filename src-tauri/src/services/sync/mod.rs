pub mod crypto;
pub mod merge;
pub mod protocol;

use crate::database::Database;
use crate::services::cover_storage::resolve_local_cover_path;
use crate::services::sync::crypto::{
    compute_mac, decode_key_hex, decrypt_payload, derive_pairing_key, derive_session_key,
    detect_local_ipv4_addresses, encrypt_payload, generate_pairing_token, key_fingerprint,
    normalize_pairing_token, random_bytes_32, read_encrypted_message, read_json_frame, sha256_hex,
    validate_local_ip_host, verify_mac_hex, write_encrypted_message, write_json_frame,
};
use crate::services::sync::merge::{apply_remote_delta, build_delta_since};
use crate::services::sync::protocol::{
    CoverBlobPayload, DiscoveredPeer, DiscoveryBeacon, DiscoveryProbe, HandshakeClientHello,
    HandshakeServerHello, PairWithDeviceInput, PairedDeviceInfo, PairedDeviceRecord,
    PairingQrPayload, SyncDeviceIdentity, SyncHistoryEntry, SyncProgressEvent, SyncRunSummary,
    SyncStatusResponse, SyncWireMessage, UpdateSyncSettingsInput, DEFAULT_SYNC_PORT,
    DISCOVERY_MAGIC, DISCOVERY_UDP_PORT, MAX_COVERS_PER_SYNC, MAX_COVER_BLOB_BYTES,
    PAIRING_TOKEN_TTL_MS, SYNC_PROTOCOL_VERSION,
};
use crate::utils::{now_millis, short_id};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use rusqlite::{params, OptionalExtension};
use std::collections::HashMap;
use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::{watch, Mutex as AsyncMutex};
use tokio::time::{sleep, timeout};

const MAX_PAIRING_ATTEMPTS: u32 = 5;
const AAD_CLIENT_TO_SERVER: &str = "mangax-sync-c2s-v1";
const AAD_SERVER_TO_CLIENT: &str = "mangax-sync-s2c-v1";

#[derive(Debug, Clone)]
struct ActivePairingSession {
    token: String,
    normalized_token: String,
    expires_at: i64,
    failed_attempts: u32,
}

#[derive(Default)]
struct HostRuntimeState {
    is_hosting: bool,
    bound_port: u16,
    shutdown_tx: Option<watch::Sender<bool>>,
    pairing_session: Option<ActivePairingSession>,
}

#[derive(Default, Clone)]
struct SyncRuntimeStatus {
    is_syncing: bool,
    active_progress: Option<SyncProgressEvent>,
    last_error: Option<String>,
    last_summary: Option<SyncRunSummary>,
}

pub struct SyncService {
    db: Arc<Database>,
    host_state: Mutex<HostRuntimeState>,
    runtime_status: Mutex<SyncRuntimeStatus>,
    sync_lock: AsyncMutex<()>,
    app_handle: Mutex<Option<AppHandle>>,
    auto_sync_loop_started: AtomicBool,
}

impl SyncService {
    pub fn new(db: Arc<Database>) -> Self {
        Self {
            db,
            host_state: Mutex::new(HostRuntimeState::default()),
            runtime_status: Mutex::new(SyncRuntimeStatus::default()),
            sync_lock: AsyncMutex::new(()),
            app_handle: Mutex::new(None),
            auto_sync_loop_started: AtomicBool::new(false),
        }
    }

    pub fn attach_app_handle(&self, handle: AppHandle) {
        if let Ok(mut guard) = self.app_handle.lock() {
            *guard = Some(handle);
        }
    }

    fn emit_progress(&self, event: SyncProgressEvent) {
        if let Ok(mut status) = self.runtime_status.lock() {
            status.active_progress = Some(event.clone());
        }
        if let Ok(guard) = self.app_handle.lock() {
            if let Some(ref handle) = *guard {
                let _ = handle.emit("sync-progress", &event);
            }
        }
    }

    fn emit_completed(&self, summary: &SyncRunSummary) {
        if let Ok(guard) = self.app_handle.lock() {
            if let Some(ref handle) = *guard {
                let _ = handle.emit("sync-completed", summary);
            }
        }
    }

    // ==================== DEVICE IDENTITY & PAIRED DEVICES ====================

    pub fn get_device_identity(&self) -> Result<SyncDeviceIdentity, String> {
        self.db.with_conn(|conn| {
            conn.query_row(
                "SELECT device_id, device_name, platform, COALESCE(auto_sync_enabled, 0), COALESCE(sync_port, ?1)
                 FROM sync_device_state WHERE id = 1",
                params![DEFAULT_SYNC_PORT as i64],
                |row| {
                    Ok(SyncDeviceIdentity {
                        device_id: row.get(0)?,
                        device_name: row.get(1)?,
                        platform: row.get(2)?,
                        auto_sync_enabled: row.get::<_, i64>(3)? != 0,
                        sync_port: row.get::<_, i64>(4)?.clamp(1024, 65535) as u16,
                    })
                },
            )
        })
    }

    pub fn update_settings(&self, input: UpdateSyncSettingsInput) -> Result<SyncStatusResponse, String> {
        if let Some(ref name) = input.device_name {
            let trimmed = name.trim();
            if trimmed.is_empty() || trimmed.chars().count() > 48 {
                return Err("O nome do dispositivo deve ter entre 1 e 48 caracteres.".to_string());
            }
            self.db.with_conn(|conn| {
                conn.execute(
                    "UPDATE sync_device_state SET device_name = ?1 WHERE id = 1",
                    params![trimmed],
                )?;
                Ok(())
            })?;
        }

        if let Some(auto_enabled) = input.auto_sync_enabled {
            let val: i64 = if auto_enabled { 1 } else { 0 };
            self.db.with_conn(|conn| {
                conn.execute(
                    "UPDATE sync_device_state SET auto_sync_enabled = ?1 WHERE id = 1",
                    params![val],
                )?;
                Ok(())
            })?;
        }

        if let Some(port) = input.sync_port {
            if port < 1024 {
                return Err("Escolha uma porta local entre 1024 e 65535.".to_string());
            }
            self.db.with_conn(|conn| {
                conn.execute(
                    "UPDATE sync_device_state SET sync_port = ?1 WHERE id = 1",
                    params![port as i64],
                )?;
                Ok(())
            })?;
        }

        if let Some(peer_toggle) = input.peer_auto_sync {
            let val: i64 = if peer_toggle.enabled { 1 } else { 0 };
            self.db.with_conn(|conn| {
                conn.execute(
                    "UPDATE sync_paired_devices SET auto_sync_enabled = ?1 WHERE device_id = ?2",
                    params![val, peer_toggle.device_id],
                )?;
                Ok(())
            })?;
        }

        self.get_status()
    }

    pub fn list_paired_records(&self) -> Result<Vec<PairedDeviceRecord>, String> {
        self.db.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT device_id, device_name, platform, shared_key_hex, key_fingerprint,
                        last_host, last_port, paired_at, last_sync_at,
                        last_remote_watermark, last_local_watermark,
                        COALESCE(auto_sync_enabled, 1), COALESCE(revoked, 0)
                 FROM sync_paired_devices
                 WHERE COALESCE(revoked, 0) = 0
                 ORDER BY COALESCE(last_sync_at, paired_at) DESC",
            )?;
            let rows = stmt
                .query_map([], |row| {
                    Ok(PairedDeviceRecord {
                        device_id: row.get(0)?,
                        device_name: row.get(1)?,
                        platform: row.get(2)?,
                        shared_key_hex: row.get(3)?,
                        key_fingerprint: row.get(4)?,
                        last_host: row.get(5)?,
                        last_port: row.get::<_, Option<i64>>(6)?.map(|p| p as u16),
                        paired_at: row.get(7)?,
                        last_sync_at: row.get(8)?,
                        last_remote_watermark: row.get(9)?,
                        last_local_watermark: row.get(10)?,
                        auto_sync_enabled: row.get::<_, i64>(11)? != 0,
                        revoked: row.get::<_, i64>(12)? != 0,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    fn get_paired_record(&self, device_id: &str) -> Result<Option<PairedDeviceRecord>, String> {
        self.db.with_conn(|conn| {
            conn.query_row(
                "SELECT device_id, device_name, platform, shared_key_hex, key_fingerprint,
                        last_host, last_port, paired_at, last_sync_at,
                        last_remote_watermark, last_local_watermark,
                        COALESCE(auto_sync_enabled, 1), COALESCE(revoked, 0)
                 FROM sync_paired_devices
                 WHERE device_id = ?1",
                params![device_id],
                |row| {
                    Ok(PairedDeviceRecord {
                        device_id: row.get(0)?,
                        device_name: row.get(1)?,
                        platform: row.get(2)?,
                        shared_key_hex: row.get(3)?,
                        key_fingerprint: row.get(4)?,
                        last_host: row.get(5)?,
                        last_port: row.get::<_, Option<i64>>(6)?.map(|p| p as u16),
                        paired_at: row.get(7)?,
                        last_sync_at: row.get(8)?,
                        last_remote_watermark: row.get(9)?,
                        last_local_watermark: row.get(10)?,
                        auto_sync_enabled: row.get::<_, i64>(11)? != 0,
                        revoked: row.get::<_, i64>(12)? != 0,
                    })
                },
            )
            .optional()
        })
    }

    fn save_paired_record(
        &self,
        device_id: &str,
        device_name: &str,
        platform: &str,
        shared_key: &[u8; 32],
        last_host: Option<&str>,
        last_port: Option<u16>,
    ) -> Result<PairedDeviceInfo, String> {
        let now = now_millis();
        let key_hex = hex::encode(shared_key);
        let fingerprint = key_fingerprint(shared_key);
        self.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO sync_paired_devices (
                    device_id, device_name, platform, shared_key_hex, key_fingerprint,
                    last_host, last_port, paired_at, last_sync_at,
                    last_remote_watermark, last_local_watermark, auto_sync_enabled, revoked
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL, 0, 0, 1, 0)
                 ON CONFLICT(device_id) DO UPDATE SET
                   device_name = excluded.device_name,
                   platform = excluded.platform,
                   shared_key_hex = excluded.shared_key_hex,
                   key_fingerprint = excluded.key_fingerprint,
                   last_host = COALESCE(excluded.last_host, sync_paired_devices.last_host),
                   last_port = COALESCE(excluded.last_port, sync_paired_devices.last_port),
                   paired_at = excluded.paired_at,
                   last_remote_watermark = 0,
                   last_local_watermark = 0,
                   revoked = 0",
                params![
                    device_id,
                    device_name,
                    platform,
                    key_hex,
                    fingerprint,
                    last_host,
                    last_port.map(|p| p as i64),
                    now,
                ],
            )?;
            Ok(())
        })?;

        Ok(PairedDeviceInfo {
            device_id: device_id.to_string(),
            device_name: device_name.to_string(),
            platform: platform.to_string(),
            key_fingerprint: fingerprint,
            last_host: last_host.map(|s| s.to_string()),
            last_port,
            paired_at: now,
            last_sync_at: None,
            auto_sync_enabled: true,
        })
    }

    pub fn remove_paired_device(&self, device_id: &str) -> Result<(), String> {
        self.db.with_conn(|conn| {
            // Revoke and wipe the stored shared secret so any in-flight or future connection is rejected.
            conn.execute(
                "UPDATE sync_paired_devices
                 SET revoked = 1, shared_key_hex = '', auto_sync_enabled = 0
                 WHERE device_id = ?1",
                params![device_id],
            )?;
            Ok(())
        })
    }

    fn update_peer_sync_watermarks(
        &self,
        device_id: &str,
        device_name: &str,
        host: Option<&str>,
        port: Option<u16>,
        new_remote_watermark: i64,
        new_local_watermark: i64,
        synced_at: i64,
    ) -> Result<(), String> {
        self.db.with_conn(|conn| {
            conn.execute(
                "UPDATE sync_paired_devices
                 SET device_name = ?1,
                     last_host = COALESCE(?2, last_host),
                     last_port = COALESCE(?3, last_port),
                     last_sync_at = ?4,
                     last_remote_watermark = MAX(last_remote_watermark, ?5),
                     last_local_watermark = MAX(last_local_watermark, ?6)
                 WHERE device_id = ?7",
                params![
                    device_name,
                    host,
                    port.map(|p| p as i64),
                    synced_at,
                    new_remote_watermark,
                    new_local_watermark,
                    device_id,
                ],
            )?;
            Ok(())
        })
    }

    fn record_sync_history(
        &self,
        peer_device_id: &str,
        peer_name: &str,
        direction: &str,
        status: &str,
        started_at: i64,
        finished_at: i64,
        sent_count: usize,
        received_count: usize,
        merged_count: usize,
        conflicts_resolved: usize,
        covers_transferred: usize,
        error_message: Option<&str>,
    ) {
        let _ = self.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO sync_history (
                    id, peer_device_id, peer_name, direction, status, started_at, finished_at,
                    sent_count, received_count, merged_count, conflicts_resolved,
                    covers_transferred, error_message
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                params![
                    short_id("sync"),
                    peer_device_id,
                    peer_name,
                    direction,
                    status,
                    started_at,
                    finished_at,
                    sent_count as i64,
                    received_count as i64,
                    merged_count as i64,
                    conflicts_resolved as i64,
                    covers_transferred as i64,
                    error_message,
                ],
            )?;
            // Retain the 50 most recent sync history records
            conn.execute(
                "DELETE FROM sync_history
                 WHERE id NOT IN (SELECT id FROM sync_history ORDER BY started_at DESC LIMIT 50)",
                [],
            )?;
            Ok(())
        });
    }

    pub fn list_sync_history(&self) -> Result<Vec<SyncHistoryEntry>, String> {
        self.db.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, peer_device_id, peer_name, direction, status, started_at, finished_at,
                        sent_count, received_count, merged_count, conflicts_resolved,
                        covers_transferred, error_message
                 FROM sync_history
                 ORDER BY started_at DESC
                 LIMIT 30",
            )?;
            let rows = stmt
                .query_map([], |row| {
                    Ok(SyncHistoryEntry {
                        id: row.get(0)?,
                        peer_device_id: row.get(1)?,
                        peer_name: row.get(2)?,
                        direction: row.get(3)?,
                        status: row.get(4)?,
                        started_at: row.get(5)?,
                        finished_at: row.get(6)?,
                        sent_count: row.get(7)?,
                        received_count: row.get(8)?,
                        merged_count: row.get(9)?,
                        conflicts_resolved: row.get(10)?,
                        covers_transferred: row.get(11)?,
                        error_message: row.get(12)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn get_status(&self) -> Result<SyncStatusResponse, String> {
        let device = self.get_device_identity()?;
        let local_ips = detect_local_ipv4_addresses();
        let paired_devices: Vec<PairedDeviceInfo> = self
            .list_paired_records()?
            .iter()
            .map(PairedDeviceInfo::from)
            .collect();

        let (is_hosting, host_port, pairing) = {
            let mut guard = self
                .host_state
                .lock()
                .map_err(|_| "Sync host state lock poisoned".to_string())?;
            let now = now_millis();
            if let Some(ref session) = guard.pairing_session {
                if session.expires_at <= now || session.failed_attempts >= MAX_PAIRING_ATTEMPTS {
                    guard.pairing_session = None;
                }
            }
            let qr = if guard.is_hosting {
                guard.pairing_session.as_ref().map(|s| PairingQrPayload {
                    v: SYNC_PROTOCOL_VERSION,
                    device_id: device.device_id.clone(),
                    device_name: device.device_name.clone(),
                    platform: device.platform.clone(),
                    hosts: if local_ips.is_empty() {
                        vec!["127.0.0.1".to_string()]
                    } else {
                        local_ips.clone()
                    },
                    port: guard.bound_port,
                    token: s.token.clone(),
                    expires_at: s.expires_at,
                })
            } else {
                None
            };
            let port = if guard.is_hosting {
                guard.bound_port
            } else {
                device.sync_port
            };
            (guard.is_hosting, port, qr)
        };

        let runtime = self
            .runtime_status
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();

        Ok(SyncStatusResponse {
            device,
            is_hosting,
            host_port,
            local_ips,
            pairing,
            is_syncing: runtime.is_syncing,
            active_progress: runtime.active_progress,
            last_error: runtime.last_error,
            last_summary: runtime.last_summary,
            paired_devices,
        })
    }

    // ==================== HOST SERVER & PAIRING SESSION ====================

    pub async fn start_host(
        self: &Arc<Self>,
        port_override: Option<u16>,
    ) -> Result<SyncStatusResponse, String> {
        let already_hosting = self
            .host_state
            .lock()
            .map(|g| g.is_hosting)
            .unwrap_or(false);
        if already_hosting {
            return self.get_status();
        }

        let identity = self.get_device_identity()?;
        let requested_port = port_override.unwrap_or(identity.sync_port);

        let listener = TcpListener::bind(("0.0.0.0", requested_port))
            .await
            .map_err(|e| {
                format!(
                    "Não foi possível iniciar o servidor local na porta {requested_port}: {e}"
                )
            })?;
        let bound_port = listener
            .local_addr()
            .map_err(|e| format!("Falha ao consultar porta local: {e}"))?
            .port();

        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
        let token = generate_pairing_token();
        let session = ActivePairingSession {
            normalized_token: normalize_pairing_token(&token),
            token,
            expires_at: now_millis() + PAIRING_TOKEN_TTL_MS,
            failed_attempts: 0,
        };

        {
            let mut guard = self
                .host_state
                .lock()
                .map_err(|_| "Sync host state lock poisoned".to_string())?;
            guard.is_hosting = true;
            guard.bound_port = bound_port;
            guard.shutdown_tx = Some(shutdown_tx.clone());
            guard.pairing_session = Some(session);
        }

        // Spawn TCP connection accept loop
        let service_tcp = Arc::clone(self);
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = shutdown_rx.changed() => {
                        if *shutdown_rx.borrow() {
                            break;
                        }
                    }
                    accepted = listener.accept() => {
                        match accepted {
                            Ok((stream, peer_addr)) => {
                                let svc = Arc::clone(&service_tcp);
                                tokio::spawn(async move {
                                    svc.handle_incoming_connection(stream, peer_addr).await;
                                });
                            }
                            Err(_) => {
                                sleep(Duration::from_millis(100)).await;
                            }
                        }
                    }
                }
            }
        });

        // Spawn lightweight UDP LAN discovery responder (best-effort; skipped if port is already bound)
        let service_udp = Arc::clone(self);
        let mut udp_shutdown_rx = shutdown_tx.subscribe();
        tokio::spawn(async move {
            let Ok(socket) = UdpSocket::bind(("0.0.0.0", DISCOVERY_UDP_PORT)).await else {
                return;
            };
            let _ = socket.set_broadcast(true);
            let mut buf = [0u8; 2048];
            loop {
                tokio::select! {
                    _ = udp_shutdown_rx.changed() => {
                        if *udp_shutdown_rx.borrow() {
                            break;
                        }
                    }
                    recv = socket.recv_from(&mut buf) => {
                        if let Ok((len, src_addr)) = recv {
                            if !crypto::is_local_network_ip(src_addr.ip()) {
                                continue;
                            }
                            if let Ok(probe) = serde_json::from_slice::<DiscoveryProbe>(&buf[..len]) {
                                if probe.magic != DISCOVERY_MAGIC
                                    || probe.protocol_version != SYNC_PROTOCOL_VERSION
                                {
                                    continue;
                                }
                                if let Ok(ident) = service_udp.get_device_identity() {
                                    if probe.requester_device_id == ident.device_id {
                                        continue;
                                    }
                                    let (port, pairing_active) = service_udp
                                        .host_state
                                        .lock()
                                        .map(|g| {
                                            let active = g
                                                .pairing_session
                                                .as_ref()
                                                .map(|s| s.expires_at > now_millis() && s.failed_attempts < MAX_PAIRING_ATTEMPTS)
                                                .unwrap_or(false);
                                            (g.bound_port, active)
                                        })
                                        .unwrap_or((bound_port, false));
                                    let beacon = DiscoveryBeacon {
                                        magic: DISCOVERY_MAGIC.to_string(),
                                        protocol_version: SYNC_PROTOCOL_VERSION,
                                        device_id: ident.device_id,
                                        device_name: ident.device_name,
                                        platform: ident.platform,
                                        port,
                                        pairing_active,
                                    };
                                    if let Ok(bytes) = serde_json::to_vec(&beacon) {
                                        let _ = socket.send_to(&bytes, src_addr).await;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        });

        self.get_status()
    }

    pub fn stop_host(&self) -> Result<SyncStatusResponse, String> {
        {
            let mut guard = self
                .host_state
                .lock()
                .map_err(|_| "Sync host state lock poisoned".to_string())?;
            if let Some(tx) = guard.shutdown_tx.take() {
                let _ = tx.send(true);
            }
            guard.is_hosting = false;
            guard.pairing_session = None;
        }
        self.get_status()
    }

    pub fn refresh_pairing_token(&self) -> Result<SyncStatusResponse, String> {
        {
            let mut guard = self
                .host_state
                .lock()
                .map_err(|_| "Sync host state lock poisoned".to_string())?;
            if !guard.is_hosting {
                return Err(
                    "Inicie o servidor local de sincronização antes de gerar um novo código."
                        .to_string(),
                );
            }
            let token = generate_pairing_token();
            guard.pairing_session = Some(ActivePairingSession {
                normalized_token: normalize_pairing_token(&token),
                token,
                expires_at: now_millis() + PAIRING_TOKEN_TTL_MS,
                failed_attempts: 0,
            });
        }
        self.get_status()
    }

    /// Optional background auto-sync loop. Runs quietly and only attempts LAN sync when
    /// `sync_device_state.auto_sync_enabled == 1` and paired devices with auto-sync are reachable.
    pub fn start_auto_sync_loop(self: &Arc<Self>) {
        if self.auto_sync_loop_started.swap(true, Ordering::SeqCst) {
            return;
        }
        let service = Arc::clone(self);
        tauri::async_runtime::spawn(async move {
            // Wait briefly after app startup
            sleep(Duration::from_secs(20)).await;
            loop {
                sleep(Duration::from_secs(45)).await;
                let Ok(identity) = service.get_device_identity() else {
                    continue;
                };
                if !identity.auto_sync_enabled {
                    continue;
                }
                let Ok(peers) = service.list_paired_records() else {
                    continue;
                };
                let auto_peers: Vec<PairedDeviceRecord> = peers
                    .into_iter()
                    .filter(|p| p.auto_sync_enabled && !p.revoked)
                    .collect();
                if auto_peers.is_empty() {
                    continue;
                }

                // Refresh LAN addresses via quick UDP discovery if available
                let discovered_map: HashMap<String, (String, u16)> = service
                    .discover_peers()
                    .await
                    .unwrap_or_default()
                    .into_iter()
                    .map(|d| (d.device_id, (d.host, d.port)))
                    .collect();

                for peer in auto_peers {
                    let target = discovered_map.get(&peer.device_id).cloned().or_else(|| {
                        Some((peer.last_host.clone()?, peer.last_port?))
                    });
                    if let Some((host, port)) = target {
                        let _ = service
                            .sync_with_device(&peer.device_id, Some(host), Some(port))
                            .await;
                    }
                }
            }
        });
    }

    // ==================== UDP LOCAL NETWORK DISCOVERY ====================

    pub async fn discover_peers(&self) -> Result<Vec<DiscoveredPeer>, String> {
        let identity = self.get_device_identity()?;
        let paired_ids: std::collections::HashSet<String> = self
            .list_paired_records()?
            .into_iter()
            .map(|p| p.device_id)
            .collect();

        let socket = UdpSocket::bind("0.0.0.0:0")
            .await
            .map_err(|e| format!("Falha ao abrir descoberta local UDP: {e}"))?;
        let _ = socket.set_broadcast(true);

        let probe = DiscoveryProbe {
            magic: DISCOVERY_MAGIC.to_string(),
            protocol_version: SYNC_PROTOCOL_VERSION,
            requester_device_id: identity.device_id.clone(),
        };
        let payload = serde_json::to_vec(&probe)
            .map_err(|e| format!("Falha ao serializar probe de descoberta: {e}"))?;

        // Send broadcast to global LAN broadcast + /24 subnet broadcasts of active interfaces
        let mut broadcast_targets = vec![SocketAddr::new(
            IpAddr::V4(Ipv4Addr::BROADCAST),
            DISCOVERY_UDP_PORT,
        )];
        for ip_str in detect_local_ipv4_addresses() {
            if let Ok(v4) = ip_str.parse::<Ipv4Addr>() {
                let [a, b, c, _] = v4.octets();
                let subnet_bcast = Ipv4Addr::new(a, b, c, 255);
                broadcast_targets.push(SocketAddr::new(
                    IpAddr::V4(subnet_bcast),
                    DISCOVERY_UDP_PORT,
                ));
            }
        }
        for target in broadcast_targets {
            let _ = socket.send_to(&payload, target).await;
        }

        let mut peers: HashMap<String, DiscoveredPeer> = HashMap::new();
        let mut buf = [0u8; 2048];
        let deadline = tokio::time::Instant::now() + Duration::from_millis(1_100);

        while tokio::time::Instant::now() < deadline {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            match timeout(remaining, socket.recv_from(&mut buf)).await {
                Ok(Ok((len, src_addr))) => {
                    if !crypto::is_local_network_ip(src_addr.ip()) {
                        continue;
                    }
                    if let Ok(beacon) = serde_json::from_slice::<DiscoveryBeacon>(&buf[..len]) {
                        if beacon.magic != DISCOVERY_MAGIC
                            || beacon.protocol_version != SYNC_PROTOCOL_VERSION
                            || beacon.device_id == identity.device_id
                        {
                            continue;
                        }
                        let already_paired = paired_ids.contains(&beacon.device_id);
                        peers.insert(
                            beacon.device_id.clone(),
                            DiscoveredPeer {
                                device_id: beacon.device_id,
                                device_name: beacon.device_name,
                                platform: beacon.platform,
                                host: src_addr.ip().to_string(),
                                port: beacon.port,
                                pairing_active: beacon.pairing_active,
                                already_paired,
                                seen_at: now_millis(),
                            },
                        );
                    }
                }
                _ => break,
            }
        }

        let mut list: Vec<DiscoveredPeer> = peers.into_values().collect();
        list.sort_by(|a, b| b.already_paired.cmp(&a.already_paired).then_with(|| a.device_name.cmp(&b.device_name)));
        Ok(list)
    }

    // ==================== CLIENT: PAIRING ====================

    pub async fn pair_with_device(
        &self,
        input: PairWithDeviceInput,
    ) -> Result<PairedDeviceInfo, String> {
        let ip = validate_local_ip_host(&input.host)?;
        if input.port == 0 {
            return Err("Porta de conexão inválida.".to_string());
        }
        let normalized_token = normalize_pairing_token(&input.token);
        if normalized_token.len() < 16 {
            return Err("Código de pareamento incompleto ou inválido.".to_string());
        }

        let identity = self.get_device_identity()?;
        let pairing_key = derive_pairing_key(&normalized_token);
        let client_nonce = random_bytes_32();
        let token_proof = compute_mac(
            &pairing_key,
            &[
                b"pair-client-v1",
                identity.device_id.as_bytes(),
                &client_nonce,
            ],
        );

        let addr = SocketAddr::new(ip, input.port);
        let mut stream = timeout(Duration::from_secs(10), TcpStream::connect(addr))
            .await
            .map_err(|_| {
                "Tempo esgotado ao conectar ao dispositivo na rede local. Verifique Wi-Fi/Hotspot e firewall."
                    .to_string()
            })?
            .map_err(|e| format!("Não foi possível conectar a {ip}:{}: {e}", input.port))?;

        let hello = HandshakeClientHello {
            protocol_version: SYNC_PROTOCOL_VERSION,
            mode: "pair".to_string(),
            device_id: identity.device_id.clone(),
            device_name: identity.device_name.clone(),
            platform: identity.platform.clone(),
            client_nonce_hex: hex::encode(client_nonce),
            token_proof_hex: Some(hex::encode(token_proof)),
            auth_mac_hex: None,
        };
        write_json_frame(&mut stream, &hello).await?;

        let resp: HandshakeServerHello = read_json_frame(&mut stream).await?;
        if !resp.ok {
            return Err(resp
                .error
                .unwrap_or_else(|| "Pareamento recusado pelo dispositivo remoto.".to_string()));
        }
        if resp.protocol_version != SYNC_PROTOCOL_VERSION {
            return Err("Versão do protocolo de sincronização incompatível.".to_string());
        }
        if resp.device_id == identity.device_id {
            return Err("Não é possível parear o dispositivo com ele mesmo.".to_string());
        }
        if let Some(ref expected) = input.expected_device_id {
            if !expected.trim().is_empty() && expected.trim() != resp.device_id {
                return Err(
                    "Identidade do dispositivo remoto não corresponde ao QR Code escaneado."
                        .to_string(),
                );
            }
        }

        let server_nonce = hex::decode(resp.server_nonce_hex.trim())
            .map_err(|_| "Nonce do servidor inválido.".to_string())?;
        if server_nonce.len() != 32 {
            return Err("Nonce do servidor com tamanho inválido.".to_string());
        }

        let server_mac_ok = verify_mac_hex(
            &pairing_key,
            &[
                b"pair-server-v1",
                resp.device_id.as_bytes(),
                identity.device_id.as_bytes(),
                &client_nonce,
                &server_nonce,
            ],
            &resp.auth_mac_hex,
        );
        if !server_mac_ok {
            return Err(
                "Falha na autenticação mútua do pareamento. Gere um novo código e tente novamente."
                    .to_string(),
            );
        }

        let encrypted_key = resp
            .encrypted_shared_key
            .ok_or_else(|| "Servidor não enviou a chave compartilhada.".to_string())?;
        let ephemeral_wrap_key = derive_session_key(&pairing_key, &client_nonce, &server_nonce);
        let shared_key_vec =
            decrypt_payload(&ephemeral_wrap_key, 0, "pair-key-transfer", &encrypted_key)?;
        if shared_key_vec.len() != 32 {
            return Err("Chave compartilhada recebida com tamanho inválido.".to_string());
        }
        let mut shared_key = [0u8; 32];
        shared_key.copy_from_slice(&shared_key_vec);

        if let Some(ref expected_fp) = resp.key_fingerprint {
            if key_fingerprint(&shared_key) != *expected_fp {
                return Err("Impressão digital da chave de pareamento não confere.".to_string());
            }
        }

        let paired = self.save_paired_record(
            &resp.device_id,
            &resp.device_name,
            &resp.platform,
            &shared_key,
            Some(&ip.to_string()),
            Some(input.port),
        )?;

        Ok(paired)
    }

    // ==================== CLIENT: BIDIRECTIONAL SYNC ====================

    pub async fn sync_with_device(
        &self,
        peer_device_id: &str,
        host_override: Option<String>,
        port_override: Option<u16>,
    ) -> Result<SyncRunSummary, String> {
        let _guard = self.sync_lock.lock().await;
        let started_at = now_millis();

        let peer = self
            .get_paired_record(peer_device_id)?
            .filter(|p| !p.revoked)
            .ok_or_else(|| {
                "Dispositivo não pareado ou revogado. Faça o pareamento novamente.".to_string()
            })?;
        let shared_key = decode_key_hex(&peer.shared_key_hex)?;

        let host_str = host_override
            .or_else(|| peer.last_host.clone())
            .ok_or_else(|| {
                "Endereço IP local do dispositivo não conhecido. Informe o IP ou use a descoberta na rede local."
                    .to_string()
            })?;
        let port = port_override
            .or(peer.last_port)
            .unwrap_or(DEFAULT_SYNC_PORT);
        let ip = validate_local_ip_host(&host_str)?;

        if let Ok(mut st) = self.runtime_status.lock() {
            st.is_syncing = true;
            st.last_error = None;
        }

        let result = self
            .run_client_sync_session(&peer, &shared_key, ip, port, started_at)
            .await;

        match &result {
            Ok(summary) => {
                if let Ok(mut st) = self.runtime_status.lock() {
                    st.is_syncing = false;
                    st.active_progress = None;
                    st.last_error = None;
                    st.last_summary = Some(summary.clone());
                }
                self.record_sync_history(
                    &summary.peer_device_id,
                    &summary.peer_name,
                    &summary.direction,
                    "success",
                    summary.started_at,
                    summary.finished_at,
                    summary.sent_count,
                    summary.received_count,
                    summary.merged_count,
                    summary.conflicts_resolved,
                    summary.covers_transferred,
                    None,
                );
                self.emit_completed(summary);
            }
            Err(err) => {
                if let Ok(mut st) = self.runtime_status.lock() {
                    st.is_syncing = false;
                    st.active_progress = None;
                    st.last_error = Some(err.clone());
                }
                self.record_sync_history(
                    &peer.device_id,
                    &peer.device_name,
                    "bidirectional",
                    "error",
                    started_at,
                    now_millis(),
                    0,
                    0,
                    0,
                    0,
                    0,
                    Some(err),
                );
            }
        }

        result
    }

    async fn run_client_sync_session(
        &self,
        peer: &PairedDeviceRecord,
        shared_key: &[u8; 32],
        ip: IpAddr,
        port: u16,
        started_at: i64,
    ) -> Result<SyncRunSummary, String> {
        let identity = self.get_device_identity()?;
        self.emit_progress(SyncProgressEvent {
            peer_device_id: peer.device_id.clone(),
            peer_name: peer.device_name.clone(),
            phase: "connecting".to_string(),
            percent: 10,
            message: format!("Conectando a {} ({ip}:{port})...", peer.device_name),
        });

        let mut stream = timeout(Duration::from_secs(10), TcpStream::connect(SocketAddr::new(ip, port)))
            .await
            .map_err(|_| {
                format!(
                    "Tempo esgotado ao conectar a {} ({ip}:{port}). Verifique se o servidor local está ativo na mesma rede.",
                    peer.device_name
                )
            })?
            .map_err(|e| format!("Falha ao conectar a {ip}:{port}: {e}"))?;

        // 1. Mutual authenticated handshake
        let client_nonce = random_bytes_32();
        let client_mac = compute_mac(
            shared_key,
            &[
                b"sync-client-v1",
                identity.device_id.as_bytes(),
                &client_nonce,
            ],
        );
        let hello = HandshakeClientHello {
            protocol_version: SYNC_PROTOCOL_VERSION,
            mode: "sync".to_string(),
            device_id: identity.device_id.clone(),
            device_name: identity.device_name.clone(),
            platform: identity.platform.clone(),
            client_nonce_hex: hex::encode(client_nonce),
            token_proof_hex: None,
            auth_mac_hex: Some(hex::encode(client_mac)),
        };
        write_json_frame(&mut stream, &hello).await?;

        let resp: HandshakeServerHello = read_json_frame(&mut stream).await?;
        if !resp.ok {
            return Err(resp
                .error
                .unwrap_or_else(|| "Autenticação recusada pelo dispositivo remoto.".to_string()));
        }
        if resp.device_id != peer.device_id {
            return Err("O dispositivo conectado possui um ID diferente do dispositivo pareado.".to_string());
        }
        let server_nonce = hex::decode(resp.server_nonce_hex.trim())
            .map_err(|_| "Nonce do servidor inválido.".to_string())?;
        if server_nonce.len() != 32 {
            return Err("Nonce do servidor inválido.".to_string());
        }
        let server_mac_ok = verify_mac_hex(
            shared_key,
            &[
                b"sync-server-v1",
                resp.device_id.as_bytes(),
                identity.device_id.as_bytes(),
                &client_nonce,
                &server_nonce,
            ],
            &resp.auth_mac_hex,
        );
        if !server_mac_ok {
            return Err("Falha na verificação criptográfica do dispositivo remoto.".to_string());
        }

        let session_key = derive_session_key(shared_key, &client_nonce, &server_nonce);
        let mut c2s_seq: u64 = 0;
        let mut s2c_seq: u64 = 0;

        self.emit_progress(SyncProgressEvent {
            peer_device_id: peer.device_id.clone(),
            peer_name: resp.device_name.clone(),
            phase: "handshake".to_string(),
            percent: 25,
            message: "Canal criptografado estabelecido. Trocando marcadores...".to_string(),
        });

        // 2. Exchange incremental watermarks
        write_encrypted_message(
            &mut stream,
            &session_key,
            &mut c2s_seq,
            AAD_CLIENT_TO_SERVER,
            &SyncWireMessage::SyncInit {
                last_remote_watermark: peer.last_remote_watermark,
                local_watermark: peer.last_local_watermark,
            },
        )
        .await?;

        let host_last_remote_wm = match read_encrypted_message::<_, SyncWireMessage>(
            &mut stream,
            &session_key,
            &mut s2c_seq,
            AAD_SERVER_TO_CLIENT,
        )
        .await?
        {
            SyncWireMessage::SyncInitAck {
                host_last_remote_watermark,
                ..
            } => host_last_remote_watermark,
            SyncWireMessage::Error { message } => return Err(message),
            _ => return Err("Resposta inesperada ao iniciar sincronização.".to_string()),
        };

        // Use the conservative minimum watermark so any previously interrupted sync resumes safely
        let send_since = peer.last_local_watermark.min(host_last_remote_wm);

        self.emit_progress(SyncProgressEvent {
            peer_device_id: peer.device_id.clone(),
            peer_name: resp.device_name.clone(),
            phase: "sending".to_string(),
            percent: 45,
            message: "Enviando alterações locais criptografadas...".to_string(),
        });

        // 3. Build & send client delta
        let client_bundle = build_delta_since(&self.db, send_since)?;
        let sent_count = client_bundle.record_count();
        let client_generated_at = client_bundle.generated_at;
        write_encrypted_message(
            &mut stream,
            &session_key,
            &mut c2s_seq,
            AAD_CLIENT_TO_SERVER,
            &SyncWireMessage::SyncDelta {
                bundle: client_bundle,
            },
        )
        .await?;

        let (server_requested_covers, _server_ack_stats) = match read_encrypted_message::<_, SyncWireMessage>(
            &mut stream,
            &session_key,
            &mut s2c_seq,
            AAD_SERVER_TO_CLIENT,
        )
        .await?
        {
            SyncWireMessage::SyncDeltaAck {
                stats,
                requested_covers,
                ..
            } => (requested_covers, stats),
            SyncWireMessage::Error { message } => return Err(message),
            _ => return Err("Resposta inesperada após envio de alterações.".to_string()),
        };

        // 4. Send requested local cover blobs (if any)
        let mut covers_transferred = 0usize;
        if !server_requested_covers.is_empty() {
            let covers = self.load_cover_blobs(&server_requested_covers);
            write_encrypted_message(
                &mut stream,
                &session_key,
                &mut c2s_seq,
                AAD_CLIENT_TO_SERVER,
                &SyncWireMessage::CoverBatch { covers },
            )
            .await?;
            if let SyncWireMessage::CoverBatchAck { saved_count } =
                read_encrypted_message::<_, SyncWireMessage>(
                    &mut stream,
                    &session_key,
                    &mut s2c_seq,
                    AAD_SERVER_TO_CLIENT,
                )
                .await?
            {
                covers_transferred += saved_count;
            }
        }

        self.emit_progress(SyncProgressEvent {
            peer_device_id: peer.device_id.clone(),
            peer_name: resp.device_name.clone(),
            phase: "receiving".to_string(),
            percent: 70,
            message: "Recebendo e mesclando alterações do dispositivo remoto...".to_string(),
        });

        // 5. Receive & atomically merge server delta
        let server_bundle = match read_encrypted_message::<_, SyncWireMessage>(
            &mut stream,
            &session_key,
            &mut s2c_seq,
            AAD_SERVER_TO_CLIENT,
        )
        .await?
        {
            SyncWireMessage::SyncDelta { bundle } => bundle,
            SyncWireMessage::Error { message } => return Err(message),
            _ => return Err("Esperado pacote de alterações do dispositivo remoto.".to_string()),
        };

        let received_count = server_bundle.record_count();
        let server_generated_at = server_bundle.generated_at;
        let merge_stats = apply_remote_delta(&self.db, &identity.device_id, &server_bundle)?;
        let requested_from_server: Vec<String> = merge_stats
            .missing_cover_filenames
            .iter()
            .take(MAX_COVERS_PER_SYNC)
            .cloned()
            .collect();

        write_encrypted_message(
            &mut stream,
            &session_key,
            &mut c2s_seq,
            AAD_CLIENT_TO_SERVER,
            &SyncWireMessage::SyncDeltaAck {
                stats: merge_stats.clone(),
                new_watermark: server_generated_at,
                requested_covers: requested_from_server.clone(),
            },
        )
        .await?;

        // 6. Receive missing covers from server if requested
        if !requested_from_server.is_empty() {
            self.emit_progress(SyncProgressEvent {
                peer_device_id: peer.device_id.clone(),
                peer_name: resp.device_name.clone(),
                phase: "covers".to_string(),
                percent: 88,
                message: format!(
                    "Sincronizando {} capa(s) personalizada(s)...",
                    requested_from_server.len()
                ),
            });
            if let SyncWireMessage::CoverBatch { covers } =
                read_encrypted_message::<_, SyncWireMessage>(
                    &mut stream,
                    &session_key,
                    &mut s2c_seq,
                    AAD_SERVER_TO_CLIENT,
                )
                .await?
            {
                let saved = self.save_cover_blobs(&covers);
                covers_transferred += saved;
                write_encrypted_message(
                    &mut stream,
                    &session_key,
                    &mut c2s_seq,
                    AAD_CLIENT_TO_SERVER,
                    &SyncWireMessage::CoverBatchAck { saved_count: saved },
                )
                .await?;
            }
        }

        // 7. Final commit confirmation (watermarks advance ONLY after mutual completion!)
        write_encrypted_message(
            &mut stream,
            &session_key,
            &mut c2s_seq,
            AAD_CLIENT_TO_SERVER,
            &SyncWireMessage::SyncComplete { ok: true },
        )
        .await?;
        match read_encrypted_message::<_, SyncWireMessage>(
            &mut stream,
            &session_key,
            &mut s2c_seq,
            AAD_SERVER_TO_CLIENT,
        )
        .await?
        {
            SyncWireMessage::SyncComplete { ok: true } => {}
            SyncWireMessage::Error { message } => return Err(message),
            _ => return Err("Confirmação final da sincronização falhou.".to_string()),
        }

        let finished_at = now_millis();
        self.update_peer_sync_watermarks(
            &peer.device_id,
            &resp.device_name,
            Some(&ip.to_string()),
            Some(port),
            server_generated_at,
            client_generated_at,
            finished_at,
        )?;

        self.emit_progress(SyncProgressEvent {
            peer_device_id: peer.device_id.clone(),
            peer_name: resp.device_name.clone(),
            phase: "completed".to_string(),
            percent: 100,
            message: "Sincronização bidirecional concluída!".to_string(),
        });

        Ok(SyncRunSummary {
            peer_device_id: peer.device_id.clone(),
            peer_name: resp.device_name,
            direction: "bidirectional".to_string(),
            sent_count,
            received_count,
            merged_count: merge_stats.total_merged(),
            conflicts_resolved: merge_stats.conflicts_resolved,
            covers_transferred,
            started_at,
            finished_at,
        })
    }

    // ==================== HOST: INCOMING CONNECTION HANDLER ====================

    async fn handle_incoming_connection(&self, mut stream: TcpStream, peer_addr: SocketAddr) {
        if !crypto::is_local_network_ip(peer_addr.ip()) {
            return;
        }

        let Ok(hello) = read_json_frame::<_, HandshakeClientHello>(&mut stream).await else {
            return;
        };

        let Ok(identity) = self.get_device_identity() else {
            return;
        };

        if hello.protocol_version != SYNC_PROTOCOL_VERSION {
            let _ = write_json_frame(
                &mut stream,
                &HandshakeServerHello {
                    ok: false,
                    error: Some("Versão do protocolo incompatível.".to_string()),
                    protocol_version: SYNC_PROTOCOL_VERSION,
                    device_id: identity.device_id,
                    device_name: identity.device_name,
                    platform: identity.platform,
                    server_nonce_hex: String::new(),
                    auth_mac_hex: String::new(),
                    encrypted_shared_key: None,
                    key_fingerprint: None,
                },
            )
            .await;
            return;
        }

        match hello.mode.as_str() {
            "pair" => {
                self.handle_incoming_pairing(&mut stream, peer_addr, &identity, hello)
                    .await;
            }
            "sync" => {
                self.handle_incoming_sync(&mut stream, peer_addr, &identity, hello)
                    .await;
            }
            _ => {}
        }
    }

    async fn handle_incoming_pairing(
        &self,
        stream: &mut TcpStream,
        peer_addr: SocketAddr,
        identity: &SyncDeviceIdentity,
        hello: HandshakeClientHello,
    ) {
        let send_error = |msg: &str| HandshakeServerHello {
            ok: false,
            error: Some(msg.to_string()),
            protocol_version: SYNC_PROTOCOL_VERSION,
            device_id: identity.device_id.clone(),
            device_name: identity.device_name.clone(),
            platform: identity.platform.clone(),
            server_nonce_hex: String::new(),
            auth_mac_hex: String::new(),
            encrypted_shared_key: None,
            key_fingerprint: None,
        };

        if hello.device_id.trim().is_empty() || hello.device_id == identity.device_id {
            let _ = write_json_frame(stream, &send_error("Identidade do cliente inválida.")).await;
            return;
        }

        let Ok(client_nonce) = hex::decode(hello.client_nonce_hex.trim()) else {
            let _ = write_json_frame(stream, &send_error("Nonce do cliente inválido.")).await;
            return;
        };
        if client_nonce.len() != 32 {
            let _ = write_json_frame(stream, &send_error("Nonce do cliente inválido.")).await;
            return;
        }

        let Some(token_proof_hex) = hello.token_proof_hex.as_deref() else {
            let _ = write_json_frame(stream, &send_error("Prova de pareamento ausente.")).await;
            return;
        };

        // Validate and consume active pairing session atomically
        let pairing_key_res: Result<[u8; 32], String> = {
            let mut guard = match self.host_state.lock() {
                Ok(g) => g,
                Err(_) => return,
            };
            let now = now_millis();
            match guard.pairing_session.as_mut() {
                None => Err("Nenhuma sessão de pareamento ativa. Gere um novo QR Code.".to_string()),
                Some(session) if session.expires_at <= now => {
                    guard.pairing_session = None;
                    Err("O código de pareamento expirou. Gere um novo QR Code.".to_string())
                }
                Some(session) if session.failed_attempts >= MAX_PAIRING_ATTEMPTS => {
                    guard.pairing_session = None;
                    Err("Limite de tentativas excedido. Gere um novo código de pareamento.".to_string())
                }
                Some(session) => {
                    let pkey = derive_pairing_key(&session.normalized_token);
                    let ok = verify_mac_hex(
                        &pkey,
                        &[
                            b"pair-client-v1",
                            hello.device_id.as_bytes(),
                            &client_nonce,
                        ],
                        token_proof_hex,
                    );
                    if ok {
                        // Single-use token: consume immediately on success!
                        guard.pairing_session = None;
                        Ok(pkey)
                    } else {
                        session.failed_attempts += 1;
                        if session.failed_attempts >= MAX_PAIRING_ATTEMPTS {
                            guard.pairing_session = None;
                        }
                        Err("Código de pareamento incorreto.".to_string())
                    }
                }
            }
        };

        let pairing_key = match pairing_key_res {
            Ok(k) => k,
            Err(msg) => {
                let _ = write_json_frame(stream, &send_error(&msg)).await;
                return;
            }
        };

        let server_nonce = random_bytes_32();
        let shared_key = random_bytes_32();
        let fingerprint = key_fingerprint(&shared_key);
        let ephemeral_wrap_key = derive_session_key(&pairing_key, &client_nonce, &server_nonce);
        let Ok(encrypted_shared_key) =
            encrypt_payload(&ephemeral_wrap_key, 0, "pair-key-transfer", &shared_key)
        else {
            let _ = write_json_frame(stream, &send_error("Falha interna ao proteger chave.")).await;
            return;
        };
        let server_mac = compute_mac(
            &pairing_key,
            &[
                b"pair-server-v1",
                identity.device_id.as_bytes(),
                hello.device_id.as_bytes(),
                &client_nonce,
                &server_nonce,
            ],
        );

        let peer_ip = peer_addr.ip().to_string();
        if self
            .save_paired_record(
                &hello.device_id,
                &hello.device_name,
                &hello.platform,
                &shared_key,
                Some(&peer_ip),
                None,
            )
            .is_err()
        {
            let _ = write_json_frame(stream, &send_error("Falha ao salvar dispositivo pareado.")).await;
            return;
        }

        let _ = write_json_frame(
            stream,
            &HandshakeServerHello {
                ok: true,
                error: None,
                protocol_version: SYNC_PROTOCOL_VERSION,
                device_id: identity.device_id.clone(),
                device_name: identity.device_name.clone(),
                platform: identity.platform.clone(),
                server_nonce_hex: hex::encode(server_nonce),
                auth_mac_hex: hex::encode(server_mac),
                encrypted_shared_key: Some(encrypted_shared_key),
                key_fingerprint: Some(fingerprint),
            },
        )
        .await;

        if let Ok(guard) = self.app_handle.lock() {
            if let Some(ref handle) = *guard {
                let _ = handle.emit("sync-paired", &hello.device_id);
            }
        }
    }

    async fn handle_incoming_sync(
        &self,
        stream: &mut TcpStream,
        peer_addr: SocketAddr,
        identity: &SyncDeviceIdentity,
        hello: HandshakeClientHello,
    ) {
        let send_error = |msg: &str| HandshakeServerHello {
            ok: false,
            error: Some(msg.to_string()),
            protocol_version: SYNC_PROTOCOL_VERSION,
            device_id: identity.device_id.clone(),
            device_name: identity.device_name.clone(),
            platform: identity.platform.clone(),
            server_nonce_hex: String::new(),
            auth_mac_hex: String::new(),
            encrypted_shared_key: None,
            key_fingerprint: None,
        };

        let Ok(client_nonce) = hex::decode(hello.client_nonce_hex.trim()) else {
            let _ = write_json_frame(stream, &send_error("Nonce inválido.")).await;
            return;
        };
        if client_nonce.len() != 32 {
            let _ = write_json_frame(stream, &send_error("Nonce inválido.")).await;
            return;
        }

        let Some(auth_mac_hex) = hello.auth_mac_hex.as_deref() else {
            let _ = write_json_frame(stream, &send_error("Assinatura de autenticação ausente.")).await;
            return;
        };

        let Ok(Some(peer)) = self.get_paired_record(&hello.device_id) else {
            let _ = write_json_frame(
                stream,
                &send_error("Dispositivo não autorizado. Pareie o dispositivo novamente."),
            )
            .await;
            return;
        };
        if peer.revoked {
            let _ = write_json_frame(
                stream,
                &send_error("Acesso deste dispositivo foi revogado."),
            )
            .await;
            return;
        }
        let Ok(shared_key) = decode_key_hex(&peer.shared_key_hex) else {
            let _ = write_json_frame(stream, &send_error("Chave de dispositivo revogada.")).await;
            return;
        };

        let auth_ok = verify_mac_hex(
            &shared_key,
            &[
                b"sync-client-v1",
                hello.device_id.as_bytes(),
                &client_nonce,
            ],
            auth_mac_hex,
        );
        if !auth_ok {
            let _ = write_json_frame(
                stream,
                &send_error("Falha de autenticação. Dispositivo não autorizado."),
            )
            .await;
            return;
        }

        let _sync_guard = self.sync_lock.lock().await;
        let started_at = now_millis();

        let server_nonce = random_bytes_32();
        let server_mac = compute_mac(
            &shared_key,
            &[
                b"sync-server-v1",
                identity.device_id.as_bytes(),
                hello.device_id.as_bytes(),
                &client_nonce,
                &server_nonce,
            ],
        );

        if write_json_frame(
            stream,
            &HandshakeServerHello {
                ok: true,
                error: None,
                protocol_version: SYNC_PROTOCOL_VERSION,
                device_id: identity.device_id.clone(),
                device_name: identity.device_name.clone(),
                platform: identity.platform.clone(),
                server_nonce_hex: hex::encode(server_nonce),
                auth_mac_hex: hex::encode(server_mac),
                encrypted_shared_key: None,
                key_fingerprint: None,
            },
        )
        .await
        .is_err()
        {
            return;
        }

        let session_key = derive_session_key(&shared_key, &client_nonce, &server_nonce);
        let mut c2s_seq: u64 = 0;
        let mut s2c_seq: u64 = 0;

        if let Ok(mut st) = self.runtime_status.lock() {
            st.is_syncing = true;
            st.last_error = None;
        }

        let outcome = self
            .run_host_sync_exchange(
                stream,
                &peer,
                &hello.device_name,
                &peer_addr.ip().to_string(),
                identity,
                &session_key,
                &mut c2s_seq,
                &mut s2c_seq,
                started_at,
            )
            .await;

        match outcome {
            Ok(summary) => {
                if let Ok(mut st) = self.runtime_status.lock() {
                    st.is_syncing = false;
                    st.active_progress = None;
                    st.last_error = None;
                    st.last_summary = Some(summary.clone());
                }
                self.record_sync_history(
                    &summary.peer_device_id,
                    &summary.peer_name,
                    &summary.direction,
                    "success",
                    summary.started_at,
                    summary.finished_at,
                    summary.sent_count,
                    summary.received_count,
                    summary.merged_count,
                    summary.conflicts_resolved,
                    summary.covers_transferred,
                    None,
                );
                self.emit_completed(&summary);
            }
            Err(err) => {
                let _ = write_encrypted_message(
                    stream,
                    &session_key,
                    &mut s2c_seq,
                    AAD_SERVER_TO_CLIENT,
                    &SyncWireMessage::Error {
                        message: err.clone(),
                    },
                )
                .await;
                if let Ok(mut st) = self.runtime_status.lock() {
                    st.is_syncing = false;
                    st.active_progress = None;
                    st.last_error = Some(err.clone());
                }
                self.record_sync_history(
                    &peer.device_id,
                    &hello.device_name,
                    "bidirectional",
                    "error",
                    started_at,
                    now_millis(),
                    0,
                    0,
                    0,
                    0,
                    0,
                    Some(&err),
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_host_sync_exchange(
        &self,
        stream: &mut TcpStream,
        peer: &PairedDeviceRecord,
        peer_name: &str,
        peer_ip: &str,
        identity: &SyncDeviceIdentity,
        session_key: &[u8; 32],
        c2s_seq: &mut u64,
        s2c_seq: &mut u64,
        started_at: i64,
    ) -> Result<SyncRunSummary, String> {
        self.emit_progress(SyncProgressEvent {
            peer_device_id: peer.device_id.clone(),
            peer_name: peer_name.to_string(),
            phase: "handshake".to_string(),
            percent: 20,
            message: format!("Sincronizando com {peer_name}..."),
        });

        let client_last_remote_wm = match read_encrypted_message::<_, SyncWireMessage>(
            stream,
            session_key,
            c2s_seq,
            AAD_CLIENT_TO_SERVER,
        )
        .await?
        {
            SyncWireMessage::SyncInit {
                last_remote_watermark,
                ..
            } => last_remote_watermark,
            _ => return Err("Mensagem inicial de sincronização inválida.".to_string()),
        };

        write_encrypted_message(
            stream,
            session_key,
            s2c_seq,
            AAD_SERVER_TO_CLIENT,
            &SyncWireMessage::SyncInitAck {
                host_last_remote_watermark: peer.last_remote_watermark,
                host_local_watermark: peer.last_local_watermark,
            },
        )
        .await?;

        self.emit_progress(SyncProgressEvent {
            peer_device_id: peer.device_id.clone(),
            peer_name: peer_name.to_string(),
            phase: "receiving".to_string(),
            percent: 45,
            message: format!("Recebendo alterações de {peer_name}..."),
        });

        // Receive & atomically merge client delta
        let client_bundle = match read_encrypted_message::<_, SyncWireMessage>(
            stream,
            session_key,
            c2s_seq,
            AAD_CLIENT_TO_SERVER,
        )
        .await?
        {
            SyncWireMessage::SyncDelta { bundle } => bundle,
            _ => return Err("Esperado pacote de alterações do cliente.".to_string()),
        };

        let received_count = client_bundle.record_count();
        let client_generated_at = client_bundle.generated_at;
        let merge_stats = apply_remote_delta(&self.db, &identity.device_id, &client_bundle)?;
        let requested_covers: Vec<String> = merge_stats
            .missing_cover_filenames
            .iter()
            .take(MAX_COVERS_PER_SYNC)
            .cloned()
            .collect();

        write_encrypted_message(
            stream,
            session_key,
            s2c_seq,
            AAD_SERVER_TO_CLIENT,
            &SyncWireMessage::SyncDeltaAck {
                stats: merge_stats.clone(),
                new_watermark: client_generated_at,
                requested_covers: requested_covers.clone(),
            },
        )
        .await?;

        let mut covers_transferred = 0usize;
        if !requested_covers.is_empty() {
            if let SyncWireMessage::CoverBatch { covers } =
                read_encrypted_message::<_, SyncWireMessage>(
                    stream,
                    session_key,
                    c2s_seq,
                    AAD_CLIENT_TO_SERVER,
                )
                .await?
            {
                let saved = self.save_cover_blobs(&covers);
                covers_transferred += saved;
                write_encrypted_message(
                    stream,
                    session_key,
                    s2c_seq,
                    AAD_SERVER_TO_CLIENT,
                    &SyncWireMessage::CoverBatchAck { saved_count: saved },
                )
                .await?;
            }
        }

        self.emit_progress(SyncProgressEvent {
            peer_device_id: peer.device_id.clone(),
            peer_name: peer_name.to_string(),
            phase: "sending".to_string(),
            percent: 75,
            message: format!("Enviando alterações locais para {peer_name}..."),
        });

        // Build & send server delta using conservative minimum watermark
        let send_since = peer.last_local_watermark.min(client_last_remote_wm);
        let server_bundle = build_delta_since(&self.db, send_since)?;
        let sent_count = server_bundle.record_count();
        let server_generated_at = server_bundle.generated_at;

        write_encrypted_message(
            stream,
            session_key,
            s2c_seq,
            AAD_SERVER_TO_CLIENT,
            &SyncWireMessage::SyncDelta {
                bundle: server_bundle,
            },
        )
        .await?;

        let client_requested_covers = match read_encrypted_message::<_, SyncWireMessage>(
            stream,
            session_key,
            c2s_seq,
            AAD_CLIENT_TO_SERVER,
        )
        .await?
        {
            SyncWireMessage::SyncDeltaAck {
                requested_covers, ..
            } => requested_covers,
            SyncWireMessage::Error { message } => return Err(message),
            _ => return Err("Confirmação do cliente inválida.".to_string()),
        };

        if !client_requested_covers.is_empty() {
            let covers = self.load_cover_blobs(&client_requested_covers);
            write_encrypted_message(
                stream,
                session_key,
                s2c_seq,
                AAD_SERVER_TO_CLIENT,
                &SyncWireMessage::CoverBatch { covers },
            )
            .await?;
            if let SyncWireMessage::CoverBatchAck { saved_count } =
                read_encrypted_message::<_, SyncWireMessage>(
                    stream,
                    session_key,
                    c2s_seq,
                    AAD_CLIENT_TO_SERVER,
                )
                .await?
            {
                covers_transferred += saved_count;
            }
        }

        // Wait for client completion before advancing watermarks
        match read_encrypted_message::<_, SyncWireMessage>(
            stream,
            session_key,
            c2s_seq,
            AAD_CLIENT_TO_SERVER,
        )
        .await?
        {
            SyncWireMessage::SyncComplete { ok: true } => {}
            _ => return Err("Cliente não confirmou conclusão da sincronização.".to_string()),
        }

        write_encrypted_message(
            stream,
            session_key,
            s2c_seq,
            AAD_SERVER_TO_CLIENT,
            &SyncWireMessage::SyncComplete { ok: true },
        )
        .await?;

        let finished_at = now_millis();
        self.update_peer_sync_watermarks(
            &peer.device_id,
            peer_name,
            Some(peer_ip),
            None,
            client_generated_at,
            server_generated_at,
            finished_at,
        )?;

        Ok(SyncRunSummary {
            peer_device_id: peer.device_id.clone(),
            peer_name: peer_name.to_string(),
            direction: "bidirectional".to_string(),
            sent_count,
            received_count,
            merged_count: merge_stats.total_merged(),
            conflicts_resolved: merge_stats.conflicts_resolved,
            covers_transferred,
            started_at,
            finished_at,
        })
    }

    // ==================== SAFE LOCAL COVER TRANSFER ====================

    fn load_cover_blobs(&self, filenames: &[String]) -> Vec<CoverBlobPayload> {
        let covers_dir = self.db.covers_dir();
        let mut blobs = Vec::new();
        for name in filenames.iter().take(MAX_COVERS_PER_SYNC) {
            let Some(path) = resolve_local_cover_path(&covers_dir, name) else {
                continue;
            };
            let Ok(bytes) = fs::read(&path) else {
                continue;
            };
            if bytes.is_empty() || bytes.len() > MAX_COVER_BLOB_BYTES {
                continue;
            }
            blobs.push(CoverBlobPayload {
                filename: name.clone(),
                sha256_hex: sha256_hex(&bytes),
                data_base64: BASE64.encode(&bytes),
            });
        }
        blobs
    }

    fn save_cover_blobs(&self, blobs: &[CoverBlobPayload]) -> usize {
        let covers_dir = self.db.covers_dir();
        let _ = fs::create_dir_all(&covers_dir);
        let mut saved = 0usize;
        for blob in blobs.iter().take(MAX_COVERS_PER_SYNC) {
            if save_verified_cover_blob(&covers_dir, blob) {
                saved += 1;
            }
        }
        saved
    }
}

fn save_verified_cover_blob(covers_dir: &Path, blob: &CoverBlobPayload) -> bool {
    let Some(target) = resolve_local_cover_path(covers_dir, &blob.filename) else {
        return false;
    };
    if target.exists() {
        return false;
    }
    let Ok(bytes) = BASE64.decode(blob.data_base64.trim()) else {
        return false;
    };
    if bytes.is_empty() || bytes.len() > MAX_COVER_BLOB_BYTES {
        return false;
    }
    // Verify integrity hash and WebP magic header ("RIFF....WEBP")
    if sha256_hex(&bytes) != blob.sha256_hex.trim().to_ascii_lowercase() {
        return false;
    }
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WEBP" {
        return false;
    }
    let tmp = covers_dir.join(format!(
        ".sync-{}.{}.tmp",
        blob.filename,
        now_millis()
    ));
    if fs::write(&tmp, &bytes).is_err() {
        return false;
    }
    fs::rename(&tmp, &target).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::ListMangasFilter;
    use crate::services::cover_storage::save_cover_bytes;
    use crate::utils::canonical_chapter_key;
    use image::{DynamicImage, ImageBuffer, ImageFormat, Rgb};
    use std::io::Cursor;
    use tempfile::tempdir;

    fn make_sync_node() -> (tempfile::TempDir, Arc<Database>, Arc<SyncService>) {
        let dir = tempdir().unwrap();
        let db = Arc::new(Database::open(dir.path().to_path_buf()).unwrap());
        let svc = Arc::new(SyncService::new(Arc::clone(&db)));
        (dir, db, svc)
    }

    async fn pair_nodes(host: &Arc<SyncService>, client: &Arc<SyncService>) -> (u16, String, String) {
        let host_status = host.start_host(Some(0)).await.unwrap();
        let port = host_status.host_port;
        let qr = host_status.pairing.expect("pairing QR should be active");
        let paired = client
            .pair_with_device(PairWithDeviceInput {
                host: "127.0.0.1".to_string(),
                port,
                token: qr.token,
                expected_device_id: Some(qr.device_id.clone()),
            })
            .await
            .unwrap();
        assert_eq!(paired.device_id, host_status.device.device_id);
        let client_id = client.get_device_identity().unwrap().device_id;
        (port, host_status.device.device_id, client_id)
    }

    #[tokio::test]
    async fn full_bidirectional_sync_merges_all_entities_without_duplicates() {
        let (_d1, db_desktop, desktop) = make_sync_node();
        let (_d2, db_android, android) = make_sync_node();

        let (port, desktop_id, _android_id) = pair_nodes(&desktop, &android).await;
        let now = now_millis();

        // Desktop adds a new manga + local WebP cover + custom preference + monitor config
        let img = ImageBuffer::from_pixel(600, 800, Rgb([200u8, 120u8, 40u8]));
        let mut png_bytes = Cursor::new(Vec::new());
        DynamicImage::ImageRgb8(img)
            .write_to(&mut png_bytes, ImageFormat::Png)
            .unwrap();
        let local_cover_url = save_cover_bytes(&db_desktop.covers_dir(), png_bytes.get_ref()).unwrap();

        db_desktop
            .with_transaction(|tx| {
                tx.execute(
                    "INSERT INTO mangas (id, title, description, cover_url, type, status, main_url, author, artist, genres_json, alt_titles_json, last_known_chapter_number, unread_count, created_at, updated_at)
                     VALUES ('desk-m1', 'Omniscient Reader', 'Desktop synopsis', ?1, 'manhwa', 'ongoing', 'https://asurascans.com/comics/omniscient-reader', 'Sing Shong', 'Sleepy-C', '[\"Action\"]', '[\"ORV\"]', 10, 1, ?2, ?2)",
                    params![local_cover_url, now],
                )?;
                tx.execute(
                    "INSERT INTO sources (id, manga_id, source_type, name, url, is_active, check_interval_minutes, created_at, updated_at)
                     VALUES ('desk-s1', 'desk-m1', 'asura-scans', 'Asura Scans', 'https://asurascans.com/comics/omniscient-reader', 1, 20, ?1, ?1)",
                    params![now],
                )?;
                let ckey = canonical_chapter_key(
                    Some("asura-scans"),
                    None,
                    "https://asurascans.com/comics/omniscient-reader/chapter/10",
                    Some(10.0),
                );
                tx.execute(
                    "INSERT INTO chapters (id, manga_id, source_id, title, chapter_number, chapter_number_text, url, detected_at, is_read, read_at, last_page_read, total_pages, canonical_key, updated_at, read_updated_at)
                     VALUES ('desk-c10', 'desk-m1', 'desk-s1', 'Chapter 10', 10.0, 'Chapter 10', 'https://asurascans.com/comics/omniscient-reader/chapter/10', ?1, 1, ?1, 22, 22, ?2, ?1, ?1)",
                    params![now, ckey],
                )?;
                tx.execute(
                    "INSERT INTO reader_preferences (manga_id, reading_mode, direction, night_filter, scroll_snap, fit_mode, auto_mark_read, last_page, updated_at)
                     VALUES ('desk-m1', 'webtoon', 'vertical', 'sepia', 1, 'fit_width', 1, 22, ?1)",
                    params![now],
                )?;
                tx.execute(
                    "INSERT OR REPLACE INTO monitor_config (key, value, updated_at) VALUES ('check_interval_minutes', '15', ?1)",
                    params![now + 100],
                )?;
                // Device-local check_log should NOT be synced
                tx.execute(
                    "INSERT INTO check_logs (id, manga_id, source_id, timestamp, status, chapters_found, new_chapters_count, message, duration_ms)
                     VALUES ('desk-only-log', 'desk-m1', 'desk-s1', ?1, 'success', 1, 1, 'Local only', 120)",
                    params![now],
                )?;
                Ok(())
            })
            .unwrap();

        // Android adds a different manga AND reads a chapter of seeded Solo Leveling AND marks init notification read
        db_android
            .with_transaction(|tx| {
                tx.execute(
                    "INSERT INTO mangas (id, title, description, cover_url, type, status, main_url, last_known_chapter_number, unread_count, created_at, updated_at)
                     VALUES ('and-m1', 'Vagabond', 'Android manga', '', 'manga', 'hiatus', 'https://mangadex.org/title/vagabond-test', 327, 1, ?1, ?1)",
                    params![now],
                )?;
                tx.execute(
                    "UPDATE chapters SET is_read = 1, read_at = ?1, last_page_read = 18, updated_at = ?1, read_updated_at = ?1
                     WHERE id = 'sl-ch-02'",
                    params![now + 50],
                )?;
                tx.execute(
                    "UPDATE notifications SET is_read = 1, updated_at = ?1 WHERE id = 'notif-init-1'",
                    params![now + 50],
                )?;
                Ok(())
            })
            .unwrap();

        // Run bidirectional sync
        let summary = android
            .sync_with_device(&desktop_id, Some("127.0.0.1".to_string()), Some(port))
            .await
            .unwrap();
        assert!(summary.sent_count > 0);
        assert!(summary.received_count > 0);
        assert_eq!(summary.covers_transferred, 1);

        // Verify Android received Desktop's manga, chapter, preferences, config, AND local cover file
        let and_orv = db_android.get_manga_by_id("desk-m1").unwrap().unwrap();
        assert_eq!(and_orv.title, "Omniscient Reader");
        let and_prefs = db_android.get_reader_preferences("desk-m1").unwrap().unwrap();
        assert_eq!(and_prefs.reading_mode, "webtoon");
        assert_eq!(and_prefs.night_filter, "sepia");
        let cover_filename =
            crate::services::cover_storage::extract_local_cover_filename(Some(&local_cover_url)).unwrap();
        assert!(resolve_local_cover_path(&db_android.covers_dir(), &cover_filename)
            .unwrap()
            .exists());
        // Verify check_logs were NOT synced
        let and_logs = db_android.list_check_logs().unwrap();
        assert!(and_logs.iter().all(|l| l.id != "desk-only-log"));

        // Verify Desktop received Android's manga, Solo Leveling ch.2 read state, and notification read state
        assert!(db_desktop.get_manga_by_id("and-m1").unwrap().is_some());
        let desk_ch2 = db_desktop.get_chapter_by_id("sl-ch-02").unwrap().unwrap();
        assert_eq!(desk_ch2.is_read, 1);
        assert_eq!(desk_ch2.last_page_read, 18);
        let desk_notifs = db_desktop.list_notifications().unwrap();
        assert_eq!(
            desk_notifs.iter().find(|n| n.id == "notif-init-1").unwrap().is_read,
            1
        );

        // Repeated syncs must be idempotent with zero duplicates
        let count_before = db_desktop.list_mangas(&ListMangasFilter::default()).unwrap().len();
        for _ in 0..2 {
            android
                .sync_with_device(&desktop_id, Some("127.0.0.1".to_string()), Some(port))
                .await
                .unwrap();
        }
        assert_eq!(
            db_desktop.list_mangas(&ListMangasFilter::default()).unwrap().len(),
            count_before
        );
        assert_eq!(
            db_android.list_mangas(&ListMangasFilter::default()).unwrap().len(),
            count_before
        );

        let _ = desktop.stop_host();
    }

    #[tokio::test]
    async fn resolves_simultaneous_edits_and_deletions_via_tombstones() {
        let (_d1, db_desktop, desktop) = make_sync_node();
        let (_d2, db_android, android) = make_sync_node();
        let (port, desktop_id, _android_id) = pair_nodes(&desktop, &android).await;

        let t1 = now_millis() + 1_000;
        let t2 = t1 + 5_000;

        // Simultaneous edit on frieren-seed: Android edits description later (t2), Desktop edits earlier (t1)
        db_desktop
            .with_conn(|c| {
                c.execute(
                    "UPDATE mangas SET description = 'Older desktop edit', updated_at = ?1 WHERE id = 'frieren-seed'",
                    params![t1],
                )?;
                // Desktop deletes tower-of-god-seed and records tombstone
                let dev_id: String = c.query_row("SELECT device_id FROM sync_device_state WHERE id = 1", [], |r| r.get(0))?;
                c.execute(
                    "INSERT INTO sync_tombstones (entity_type, entity_id, canonical_ref, deleted_at, device_id)
                     VALUES ('manga', 'tower-of-god-seed', 'https://mangadex.org/title/077054a8-f5bc-4521-87a4-44b1c2be120e/tower-of-god', ?1, ?2)",
                    params![t2, dev_id],
                )?;
                c.execute("DELETE FROM mangas WHERE id = 'tower-of-god-seed'", [])?;
                Ok(())
            })
            .unwrap();

        db_android
            .with_conn(|c| {
                c.execute(
                    "UPDATE mangas SET description = 'Newer android edit', updated_at = ?1 WHERE id = 'frieren-seed'",
                    params![t2],
                )?;
                // Both devices add the exact same manga independently with different local IDs
                c.execute(
                    "INSERT INTO mangas (id, title, main_url, created_at, updated_at)
                     VALUES ('and-dup-1', 'Berserk', 'https://mangadex.org/title/berserk-same-url', ?1, ?1)",
                    params![t1],
                )?;
                Ok(())
            })
            .unwrap();
        db_desktop
            .with_conn(|c| {
                c.execute(
                    "INSERT INTO mangas (id, title, main_url, created_at, updated_at)
                     VALUES ('desk-dup-1', 'Berserk', 'https://mangadex.org/title/berserk-same-url', ?1, ?2)",
                    params![t1, t2],
                )?;
                Ok(())
            })
            .unwrap();

        android
            .sync_with_device(&desktop_id, Some("127.0.0.1".to_string()), Some(port))
            .await
            .unwrap();

        // Newer edit won on both devices
        assert_eq!(
            db_desktop.get_manga_by_id("frieren-seed").unwrap().unwrap().description,
            "Newer android edit"
        );
        assert_eq!(
            db_android.get_manga_by_id("frieren-seed").unwrap().unwrap().description,
            "Newer android edit"
        );

        // Tombstoned manga was deleted on Android as well
        assert!(db_android.get_manga_by_id("tower-of-god-seed").unwrap().is_none());

        // Independently added identical URL manga merged without creating duplicates
        let berserk_desktop = db_desktop
            .list_mangas(&ListMangasFilter::default())
            .unwrap()
            .into_iter()
            .filter(|m| m.title == "Berserk")
            .count();
        let berserk_android = db_android
            .list_mangas(&ListMangasFilter::default())
            .unwrap()
            .into_iter()
            .filter(|m| m.title == "Berserk")
            .count();
        assert_eq!(berserk_desktop, 1);
        assert_eq!(berserk_android, 1);

        let _ = desktop.stop_host();
    }

    #[tokio::test]
    async fn rejects_wrong_token_revoked_device_and_resumes_after_interruption() {
        let (_d1, _db_desktop, desktop) = make_sync_node();
        let (_d2, _db_android, android) = make_sync_node();

        let host_status = desktop.start_host(Some(0)).await.unwrap();
        let port = host_status.host_port;
        let desktop_id = host_status.device.device_id.clone();

        // Wrong token must be rejected
        let bad_pair = android
            .pair_with_device(PairWithDeviceInput {
                host: "127.0.0.1".to_string(),
                port,
                token: "0000-0000-0000-0000-0000-0000-0000-0000".to_string(),
                expected_device_id: None,
            })
            .await;
        assert!(bad_pair.is_err());

        // Pair with valid token
        let token = host_status.pairing.unwrap().token;
        android
            .pair_with_device(PairWithDeviceInput {
                host: "127.0.0.1".to_string(),
                port,
                token: token.clone(),
                expected_device_id: Some(desktop_id.clone()),
            })
            .await
            .unwrap();

        // Reusing the same single-use token must fail
        let reuse = android
            .pair_with_device(PairWithDeviceInput {
                host: "127.0.0.1".to_string(),
                port,
                token,
                expected_device_id: None,
            })
            .await;
        assert!(reuse.is_err());

        // Simulate stopped host (interrupted/unavailable network) then resume
        desktop.stop_host().unwrap();
        let offline_err = android
            .sync_with_device(&desktop_id, Some("127.0.0.1".to_string()), Some(port))
            .await;
        assert!(offline_err.is_err());

        // Restart host on a new port -> sync resumes cleanly!
        let restarted = desktop.start_host(Some(0)).await.unwrap();
        let resumed = android
            .sync_with_device(
                &desktop_id,
                Some("127.0.0.1".to_string()),
                Some(restarted.host_port),
            )
            .await;
        assert!(resumed.is_ok());

        // Revoke Android on Desktop -> subsequent sync must be rejected!
        let android_id = android.get_device_identity().unwrap().device_id;
        desktop.remove_paired_device(&android_id).unwrap();
        let revoked_err = android
            .sync_with_device(
                &desktop_id,
                Some("127.0.0.1".to_string()),
                Some(restarted.host_port),
            )
            .await;
        assert!(revoked_err.is_err());

        let _ = desktop.stop_host();
    }
}
