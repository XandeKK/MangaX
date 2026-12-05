use crate::services::sync::protocol::{EncryptedWirePayload, MAX_FRAME_BYTES};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use hmac::{Hmac, Mac};
use rand::rngs::OsRng;
use rand::RngCore;
use serde::de::DeserializeOwned;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, UdpSocket};
use std::time::Duration;
use subtle::ConstantTimeEq;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::time::timeout;

type HmacSha256 = Hmac<Sha256>;

const IO_TIMEOUT: Duration = Duration::from_secs(30);

pub fn random_bytes_32() -> [u8; 32] {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    bytes
}

pub fn random_nonce_12() -> [u8; 12] {
    let mut bytes = [0u8; 12];
    OsRng.fill_bytes(&mut bytes);
    bytes
}

/// Generate a high-entropy 128-bit single-use pairing token formatted as uppercase hex chunks
/// (e.g. `A1B2-C3D4-E5F6-...`) so it can both be embedded in QR codes and typed manually.
pub fn generate_pairing_token() -> String {
    let mut bytes = [0u8; 16];
    OsRng.fill_bytes(&mut bytes);
    let raw = hex::encode_upper(bytes);
    raw.as_bytes()
        .chunks(4)
        .map(|chunk| std::str::from_utf8(chunk).unwrap_or(""))
        .collect::<Vec<_>>()
        .join("-")
}

/// Normalize a user-typed or QR-scanned pairing token by stripping whitespace/dashes and uppercasing.
pub fn normalize_pairing_token(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_hexdigit())
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

pub fn decode_key_hex(hex_str: &str) -> Result<[u8; 32], String> {
    let bytes = hex::decode(hex_str.trim()).map_err(|_| "Chave de pareamento inválida.".to_string())?;
    if bytes.len() != 32 {
        return Err("Comprimento da chave de pareamento inválido.".to_string());
    }
    let mut out = [0u8; 32];
    out.copy_from_slice(&bytes);
    Ok(out)
}

/// Derive a 256-bit domain-separated key using HMAC-SHA256.
pub fn derive_key(domain: &str, secret: &[u8], salt: &[u8]) -> [u8; 32] {
    let mut mac = <HmacSha256 as Mac>::new_from_slice(secret)
        .expect("HMAC accepts keys of any length");
    mac.update(domain.as_bytes());
    mac.update(&[0u8]);
    mac.update(salt);
    let result = mac.finalize().into_bytes();
    let mut out = [0u8; 32];
    out.copy_from_slice(&result);
    out
}

pub fn derive_pairing_key(normalized_token: &str) -> [u8; 32] {
    derive_key(
        "mangax-lan-sync-v1-pairing-key",
        normalized_token.as_bytes(),
        b"ephemeral-pairing",
    )
}

pub fn derive_session_key(
    shared_key: &[u8; 32],
    client_nonce: &[u8],
    server_nonce: &[u8],
) -> [u8; 32] {
    let mut salt = Vec::with_capacity(client_nonce.len() + server_nonce.len());
    salt.extend_from_slice(client_nonce);
    salt.extend_from_slice(server_nonce);
    derive_key("mangax-lan-sync-v1-session-key", shared_key, &salt)
}

pub fn key_fingerprint(key: &[u8; 32]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"mangax-key-fingerprint-v1:");
    hasher.update(key);
    let digest = hex::encode_upper(hasher.finalize());
    format!(
        "{}-{}-{}-{}",
        &digest[0..4],
        &digest[4..8],
        &digest[8..12],
        &digest[12..16]
    )
}

pub fn compute_mac(key: &[u8; 32], parts: &[&[u8]]) -> [u8; 32] {
    let mut mac = <HmacSha256 as Mac>::new_from_slice(key)
        .expect("HMAC accepts keys of any length");
    for part in parts {
        let len = (part.len() as u32).to_be_bytes();
        mac.update(&len);
        mac.update(part);
    }
    let result = mac.finalize().into_bytes();
    let mut out = [0u8; 32];
    out.copy_from_slice(&result);
    out
}

pub fn verify_mac_hex(key: &[u8; 32], parts: &[&[u8]], candidate_hex: &str) -> bool {
    let Ok(candidate) = hex::decode(candidate_hex.trim()) else {
        return false;
    };
    if candidate.len() != 32 {
        return false;
    }
    let expected = compute_mac(key, parts);
    expected.as_slice().ct_eq(candidate.as_slice()).into()
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

pub fn encrypt_payload(
    key: &[u8; 32],
    seq: u64,
    aad_context: &str,
    plaintext: &[u8],
) -> Result<EncryptedWirePayload, String> {
    let cipher = ChaCha20Poly1305::new_from_slice(key)
        .map_err(|_| "Chave de criptografia inválida.".to_string())?;
    let nonce_bytes = random_nonce_12();
    let nonce = Nonce::from_slice(&nonce_bytes);
    let mut aad = Vec::with_capacity(aad_context.len() + 8);
    aad.extend_from_slice(aad_context.as_bytes());
    aad.extend_from_slice(&seq.to_be_bytes());

    let ciphertext = cipher
        .encrypt(
            nonce,
            Payload {
                msg: plaintext,
                aad: &aad,
            },
        )
        .map_err(|_| "Falha ao criptografar pacote de sincronização.".to_string())?;

    Ok(EncryptedWirePayload {
        seq,
        nonce_hex: hex::encode(nonce_bytes),
        ciphertext_b64: BASE64.encode(ciphertext),
    })
}

pub fn decrypt_payload(
    key: &[u8; 32],
    expected_seq: u64,
    aad_context: &str,
    envelope: &EncryptedWirePayload,
) -> Result<Vec<u8>, String> {
    if envelope.seq != expected_seq {
        return Err("Sequência de pacote criptografado fora de ordem (possível replay).".to_string());
    }
    let nonce_bytes = hex::decode(envelope.nonce_hex.trim())
        .map_err(|_| "Nonce de criptografia inválido.".to_string())?;
    if nonce_bytes.len() != 12 {
        return Err("Tamanho de nonce inválido.".to_string());
    }
    let ciphertext = BASE64
        .decode(envelope.ciphertext_b64.trim())
        .map_err(|_| "Payload criptografado corrompido.".to_string())?;

    let mut aad = Vec::with_capacity(aad_context.len() + 8);
    aad.extend_from_slice(aad_context.as_bytes());
    aad.extend_from_slice(&expected_seq.to_be_bytes());

    let cipher = ChaCha20Poly1305::new_from_slice(key)
        .map_err(|_| "Chave de criptografia inválida.".to_string())?;
    cipher
        .decrypt(
            Nonce::from_slice(&nonce_bytes),
            Payload {
                msg: &ciphertext,
                aad: &aad,
            },
        )
        .map_err(|_| "Falha na autenticação/descriptografia da mensagem (chave inválida ou dados adulterados).".to_string())
}

// ==================== FRAMED ASYNC STREAM I/O ====================

pub async fn write_json_frame<W, T>(writer: &mut W, value: &T) -> Result<(), String>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    let payload = serde_json::to_vec(value)
        .map_err(|e| format!("Falha ao serializar mensagem de sync: {e}"))?;
    if payload.len() > MAX_FRAME_BYTES {
        return Err("Mensagem excede o limite máximo de 16 MB.".to_string());
    }
    let len_bytes = (payload.len() as u32).to_be_bytes();
    timeout(IO_TIMEOUT, async {
        writer.write_all(&len_bytes).await?;
        writer.write_all(&payload).await?;
        writer.flush().await
    })
    .await
    .map_err(|_| "Tempo esgotado ao enviar dados pela rede local.".to_string())?
    .map_err(|e| format!("Erro de rede ao enviar dados: {e}"))
}

pub async fn read_json_frame<R, T>(reader: &mut R) -> Result<T, String>
where
    R: AsyncRead + Unpin,
    T: DeserializeOwned,
{
    let mut len_buf = [0u8; 4];
    timeout(IO_TIMEOUT, reader.read_exact(&mut len_buf))
        .await
        .map_err(|_| "Tempo esgotado ao aguardar resposta do dispositivo.".to_string())?
        .map_err(|e| format!("Conexão interrompida durante sincronização: {e}"))?;

    let len = u32::from_be_bytes(len_buf) as usize;
    if len == 0 || len > MAX_FRAME_BYTES {
        return Err(format!("Tamanho de pacote inválido ({len} bytes)."));
    }

    let mut payload = vec![0u8; len];
    timeout(IO_TIMEOUT, reader.read_exact(&mut payload))
        .await
        .map_err(|_| "Tempo esgotado ao receber pacote de sincronização.".to_string())?
        .map_err(|e| format!("Conexão interrompida ao receber dados: {e}"))?;

    serde_json::from_slice(&payload)
        .map_err(|e| format!("Formato de mensagem de sincronização inválido: {e}"))
}

pub async fn write_encrypted_message<W, T>(
    writer: &mut W,
    session_key: &[u8; 32],
    seq: &mut u64,
    aad_context: &str,
    msg: &T,
) -> Result<(), String>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    let plaintext = serde_json::to_vec(msg)
        .map_err(|e| format!("Falha ao serializar payload de sincronização: {e}"))?;
    let current_seq = *seq;
    *seq = seq.saturating_add(1);
    let envelope = encrypt_payload(session_key, current_seq, aad_context, &plaintext)?;
    write_json_frame(writer, &envelope).await
}

pub async fn read_encrypted_message<R, T>(
    reader: &mut R,
    session_key: &[u8; 32],
    seq: &mut u64,
    aad_context: &str,
) -> Result<T, String>
where
    R: AsyncRead + Unpin,
    T: DeserializeOwned,
{
    let envelope: EncryptedWirePayload = read_json_frame(reader).await?;
    let expected_seq = *seq;
    *seq = seq.saturating_add(1);
    let plaintext = decrypt_payload(session_key, expected_seq, aad_context, &envelope)?;
    serde_json::from_slice(&plaintext)
        .map_err(|e| format!("Payload descriptografado inválido: {e}"))
}

// ==================== LOCAL NETWORK VALIDATION & IP DISCOVERY ====================

/// Validate that a target host is strictly a local/private network IP (Wi-Fi LAN, hotspot,
/// link-local, or loopback for local tests). Rejects public internet IPs and hostnames.
pub fn validate_local_ip_host(host: &str) -> Result<IpAddr, String> {
    let trimmed = host.trim().trim_matches(['[', ']']);
    if trimmed.eq_ignore_ascii_case("localhost") {
        return Ok(IpAddr::V4(Ipv4Addr::LOCALHOST));
    }
    let ip: IpAddr = trimmed.parse().map_err(|_| {
        "Informe um endereço IP local válido (ex: 192.168.1.15 ou 10.0.0.8).".to_string()
    })?;

    if !is_local_network_ip(ip) {
        return Err(
            "A sincronização é restrita à rede local (Wi-Fi/Hotspot). Endereços públicos da internet são bloqueados."
                .to_string(),
        );
    }
    Ok(ip)
}

pub fn is_local_network_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_local_ipv4(v4),
        IpAddr::V6(v6) => is_local_ipv6(v6),
    }
}

fn is_local_ipv4(ip: Ipv4Addr) -> bool {
    if ip.is_unspecified() || ip.is_broadcast() || ip.is_multicast() {
        return false;
    }
    let [a, b, _, _] = ip.octets();
    ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        // Shared Address Space (100.64.0.0/10) — commonly used by some local hotspots/mesh LANs
        || (a == 100 && (64..=127).contains(&b))
}

fn is_local_ipv6(ip: Ipv6Addr) -> bool {
    if ip.is_unspecified() || ip.is_multicast() {
        return false;
    }
    let seg0 = ip.segments()[0];
    ip.is_loopback()
        // Unique Local Addresses (fc00::/7)
        || (seg0 & 0xfe00) == 0xfc00
        // Link-Local (fe80::/10)
        || (seg0 & 0xffc0) == 0xfe80
}

/// Detect active local LAN IPv4 addresses without sending any network packets and without
/// requiring platform-specific C/FFI crates (works identically on Linux, Windows, macOS, Android).
pub fn detect_local_ipv4_addresses() -> Vec<String> {
    let mut ips = BTreeSet::new();
    // UDP connect() inspects the OS routing table without transmitting a single packet,
    // so it works 100% offline (even on a Wi-Fi router or hotspot with zero internet access).
    let probe_targets = [
        "192.168.255.255:9",
        "10.255.255.255:9",
        "172.31.255.255:9",
        "100.127.255.255:9",
        "169.254.255.255:9",
        "8.8.8.8:80",
    ];
    for target in probe_targets {
        if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
            if sock.connect(target).is_ok() {
                if let Ok(local_addr) = sock.local_addr() {
                    if let IpAddr::V4(v4) = local_addr.ip() {
                        if !v4.is_loopback() && !v4.is_unspecified() && is_local_ipv4(v4) {
                            ips.insert(v4.to_string());
                        }
                    }
                }
            }
        }
    }

    // Fallback: parse /proc/net/fib_trie on Linux/Android if routing probe missed secondary interfaces
    #[cfg(any(target_os = "linux", target_os = "android"))]
    if let Ok(content) = std::fs::read_to_string("/proc/net/fib_trie") {
        let lines: Vec<&str> = content.lines().collect();
        for idx in 0..lines.len() {
            if lines[idx].contains("/32 host LOCAL") && idx > 0 {
                let prev = lines[idx - 1].trim();
                if let Some(ip_str) = prev.split_whitespace().last() {
                    if let Ok(v4) = ip_str.parse::<Ipv4Addr>() {
                        if !v4.is_loopback() && !v4.is_unspecified() && is_local_ipv4(v4) {
                            ips.insert(v4.to_string());
                        }
                    }
                }
            }
        }
    }

    ips.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypts_and_rejects_tampered_or_replayed_payloads() {
        let key = random_bytes_32();
        let plaintext = b"{\"hello\":\"mangax\"}";
        let env = encrypt_payload(&key, 0, "sync-c2s", plaintext).unwrap();

        let decrypted = decrypt_payload(&key, 0, "sync-c2s", &env).unwrap();
        assert_eq!(decrypted, plaintext);

        // Wrong sequence number (replay/reorder) must fail
        assert!(decrypt_payload(&key, 1, "sync-c2s", &env).is_err());

        // Wrong direction AAD context must fail
        assert!(decrypt_payload(&key, 0, "sync-s2c", &env).is_err());

        // Wrong key must fail
        let wrong_key = random_bytes_32();
        assert!(decrypt_payload(&wrong_key, 0, "sync-c2s", &env).is_err());

        // Tampered ciphertext must fail
        let mut tampered = env.clone();
        let mut raw = BASE64.decode(&tampered.ciphertext_b64).unwrap();
        raw[0] ^= 0xff;
        tampered.ciphertext_b64 = BASE64.encode(raw);
        assert!(decrypt_payload(&key, 0, "sync-c2s", &tampered).is_err());
    }

    #[test]
    fn validates_only_local_network_ips() {
        assert!(validate_local_ip_host("192.168.1.42").is_ok());
        assert!(validate_local_ip_host("10.0.0.5").is_ok());
        assert!(validate_local_ip_host("172.16.4.9").is_ok());
        assert!(validate_local_ip_host("127.0.0.1").is_ok());
        assert!(validate_local_ip_host("localhost").is_ok());

        // Public internet IPs and hostnames must be rejected
        assert!(validate_local_ip_host("8.8.8.8").is_err());
        assert!(validate_local_ip_host("1.1.1.1").is_err());
        assert!(validate_local_ip_host("example.com").is_err());
    }

    #[test]
    fn normalizes_pairing_tokens_and_verifies_mac_constant_time() {
        let token = generate_pairing_token();
        let norm = normalize_pairing_token(&token);
        assert_eq!(norm.len(), 32);
        let key = derive_pairing_key(&norm);
        let mac = hex::encode(compute_mac(&key, &[b"pair", b"dev-1"]));
        assert!(verify_mac_hex(&key, &[b"pair", b"dev-1"], &mac));
        assert!(!verify_mac_hex(&key, &[b"pair", b"dev-2"], &mac));
    }
}
