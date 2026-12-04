use serde::Serialize;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Maximum disk space reserved for cached reader page images (120 MB).
const MAX_CACHE_BYTES: u64 = 120 * 1024 * 1024;
const MAX_SINGLE_ENTRY_BYTES: usize = 15 * 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheStats {
    pub entry_count: usize,
    pub total_bytes: u64,
    pub max_bytes: u64,
}

#[derive(Debug, Clone)]
pub struct CachedPage {
    pub content_type: String,
    pub bytes: Vec<u8>,
}

fn cache_key(url: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(url.as_bytes());
    hex::encode(hasher.finalize())
}

fn entry_paths(cache_dir: &Path, url: &str) -> (PathBuf, PathBuf) {
    let key = cache_key(url);
    (
        cache_dir.join(format!("{key}.bin")),
        cache_dir.join(format!("{key}.ct")),
    )
}

pub fn read_cached_page(cache_dir: &Path, url: &str) -> Option<CachedPage> {
    let (data_path, ct_path) = entry_paths(cache_dir, url);
    let bytes = fs::read(&data_path).ok()?;
    if bytes.is_empty() {
        return None;
    }
    let content_type = fs::read_to_string(&ct_path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| s.to_ascii_lowercase().starts_with("image/"))
        .unwrap_or_else(|| "image/jpeg".to_string());
    Some(CachedPage {
        content_type,
        bytes,
    })
}

pub fn write_cached_page(cache_dir: &Path, url: &str, content_type: &str, bytes: &[u8]) {
    if bytes.is_empty() || bytes.len() > MAX_SINGLE_ENTRY_BYTES {
        return;
    }
    if fs::create_dir_all(cache_dir).is_err() {
        return;
    }

    let (data_path, ct_path) = entry_paths(cache_dir, url);
    let tmp_data = cache_dir.join(format!(
        ".{}.{}.tmp",
        cache_key(url),
        crate::utils::now_millis()
    ));

    if fs::write(&tmp_data, bytes).is_ok() {
        if fs::rename(&tmp_data, &data_path).is_ok() {
            let _ = fs::write(&ct_path, content_type.as_bytes());
            evict_if_over_budget(cache_dir, MAX_CACHE_BYTES);
        } else {
            let _ = fs::remove_file(&tmp_data);
        }
    }
}

pub fn get_cache_stats(cache_dir: &Path) -> CacheStats {
    let mut entry_count = 0usize;
    let mut total_bytes = 0u64;

    if let Ok(entries) = fs::read_dir(cache_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("bin") {
                if let Ok(meta) = entry.metadata() {
                    if meta.is_file() {
                        entry_count += 1;
                        total_bytes = total_bytes.saturating_add(meta.len());
                    }
                }
            }
        }
    }

    CacheStats {
        entry_count,
        total_bytes,
        max_bytes: MAX_CACHE_BYTES,
    }
}

pub fn clear_cache(cache_dir: &Path) -> Result<usize, String> {
    if !cache_dir.exists() {
        return Ok(0);
    }
    let mut removed = 0usize;
    let entries = fs::read_dir(cache_dir)
        .map_err(|e| format!("Failed to read page cache directory: {e}"))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() {
            let is_bin = path.extension().and_then(|e| e.to_str()) == Some("bin");
            if fs::remove_file(&path).is_ok() && is_bin {
                removed += 1;
            }
        }
    }
    Ok(removed)
}

fn evict_if_over_budget(cache_dir: &Path, max_bytes: u64) {
    let Ok(entries) = fs::read_dir(cache_dir) else {
        return;
    };

    let mut files: Vec<(PathBuf, u64, SystemTime)> = Vec::new();
    let mut total = 0u64;

    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("bin") {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let len = meta.len();
        let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        total = total.saturating_add(len);
        files.push((path, len, modified));
    }

    if total <= max_bytes {
        return;
    }

    // Evict oldest files first until cache drops below 80% of budget.
    files.sort_by_key(|(_, _, modified)| *modified);
    let target = (max_bytes * 4) / 5;
    for (bin_path, len, _) in files {
        if total <= target {
            break;
        }
        let ct_path = bin_path.with_extension("ct");
        let _ = fs::remove_file(&bin_path);
        let _ = fs::remove_file(&ct_path);
        total = total.saturating_sub(len);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn caches_reads_and_clears_reader_pages() {
        let dir = tempdir().unwrap();
        let cache_dir = dir.path().join("page_cache");
        let url = "https://cdn.example.com/ch1/page-01.webp";
        let payload = vec![0x52, 0x49, 0x46, 0x46, 0x10, 0x20, 0x30];

        assert!(read_cached_page(&cache_dir, url).is_none());
        write_cached_page(&cache_dir, url, "image/webp", &payload);

        let hit = read_cached_page(&cache_dir, url).unwrap();
        assert_eq!(hit.content_type, "image/webp");
        assert_eq!(hit.bytes, payload);

        let stats = get_cache_stats(&cache_dir);
        assert_eq!(stats.entry_count, 1);
        assert_eq!(stats.total_bytes, payload.len() as u64);

        let cleared = clear_cache(&cache_dir).unwrap();
        assert_eq!(cleared, 1);
        assert_eq!(get_cache_stats(&cache_dir).entry_count, 0);
    }
}
