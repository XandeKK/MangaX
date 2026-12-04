use crate::models::CoverSyncResult;
use crate::services::safe_http::{safe_fetch, SafeFetchOptions};
use crate::services::security::{SecurityService, BLOCKED_AD_DOMAINS};
use image::imageops::FilterType;
use image::{DynamicImage, GenericImageView, ImageFormat};
use once_cell::sync::Lazy;
use regex::Regex;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};

pub const COVER_WIDTH: u32 = 600;
pub const COVER_HEIGHT: u32 = 800;

const LOCAL_COVER_PREFIX: &str = "/api/covers/";
const MAX_COVER_DOWNLOAD_BYTES: usize = 15 * 1024 * 1024;
const MAX_COVER_INPUT_PIXELS: u64 = 40_000_000;

static SAFE_COVER_FILENAME_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)^[a-z0-9][a-z0-9_-]*\.webp$").unwrap());

pub fn extract_local_cover_filename(value: Option<&str>) -> Option<String> {
    let trimmed = value?.trim();
    let filename = trimmed.strip_prefix(LOCAL_COVER_PREFIX)?;
    if SAFE_COVER_FILENAME_RE.is_match(filename) {
        Some(filename.to_string())
    } else {
        None
    }
}

pub fn is_local_cover_url(value: Option<&str>) -> bool {
    extract_local_cover_filename(value).is_some()
}

pub fn resolve_local_cover_path(covers_dir: &Path, filename: &str) -> Option<PathBuf> {
    if !SAFE_COVER_FILENAME_RE.is_match(filename) {
        return None;
    }
    let canonical_base = fs::canonicalize(covers_dir).unwrap_or_else(|_| covers_dir.to_path_buf());
    let candidate = canonical_base.join(filename);
    if !candidate.starts_with(&canonical_base) || candidate.parent() != Some(canonical_base.as_path())
    {
        return None;
    }
    Some(candidate)
}

/// Resize any decoded cover image smoothly to 600x800 (3:4) WebP using Lanczos3,
/// anchoring crop to the top (object-top) so character faces and titles stay intact.
pub fn process_cover_bytes(input: &[u8]) -> Result<Vec<u8>, String> {
    let reader = image::ImageReader::new(Cursor::new(input))
        .with_guessed_format()
        .map_err(|e| format!("Unable to detect cover image format: {e}"))?;

    let mut decoder_limits = image::Limits::default();
    decoder_limits.max_image_width = Some(16_384);
    decoder_limits.max_image_height = Some(16_384);
    decoder_limits.max_alloc = Some(MAX_COVER_INPUT_PIXELS * 4);
    let mut reader = reader;
    reader.limits(decoder_limits);

    let img = reader
        .decode()
        .map_err(|e| format!("Failed to decode cover image: {e}"))?;

    let (src_w, src_h) = img.dimensions();
    if src_w == 0 || src_h == 0 || (src_w as u64) * (src_h as u64) > MAX_COVER_INPUT_PIXELS {
        return Err("Cover image dimensions are invalid or exceed safety limits.".to_string());
    }

    let resized = resize_cover_top(&img, COVER_WIDTH, COVER_HEIGHT);
    let mut output = Cursor::new(Vec::new());
    resized
        .write_to(&mut output, ImageFormat::WebP)
        .map_err(|e| format!("Failed to encode resized WebP cover: {e}"))?;
    Ok(output.into_inner())
}

fn resize_cover_top(img: &DynamicImage, target_w: u32, target_h: u32) -> DynamicImage {
    let (src_w, src_h) = img.dimensions();
    let target_ratio = target_w as f64 / target_h as f64;
    let src_ratio = src_w as f64 / src_h as f64;

    // Crop source to exact 3:4 aspect ratio anchored to the top horizontally centered,
    // then resample once at full precision using Lanczos3 to avoid double-resampling blur or serration.
    let cropped = if (src_ratio - target_ratio).abs() < 0.001 {
        img.clone()
    } else if src_ratio > target_ratio {
        // Wider than 3:4 -> crop left/right equally
        let crop_w = ((src_h as f64) * target_ratio).round().max(1.0) as u32;
        let crop_w = crop_w.min(src_w);
        let x = (src_w - crop_w) / 2;
        img.crop_imm(x, 0, crop_w, src_h)
    } else {
        // Taller than 3:4 -> keep top portion (position: top)
        let crop_h = ((src_w as f64) / target_ratio).round().max(1.0) as u32;
        let crop_h = crop_h.min(src_h);
        img.crop_imm(0, 0, src_w, crop_h)
    };

    cropped.resize_exact(target_w, target_h, FilterType::Lanczos3)
}

pub fn save_cover_bytes(covers_dir: &Path, input: &[u8]) -> Result<String, String> {
    let processed = process_cover_bytes(input)?;
    let mut hasher = Sha256::new();
    hasher.update(&processed);
    let digest = hex::encode(hasher.finalize());
    let filename = format!("cover-{}.webp", &digest[..24]);

    fs::create_dir_all(covers_dir)
        .map_err(|e| format!("Failed to ensure covers directory: {e}"))?;
    let target_path = resolve_local_cover_path(covers_dir, &filename)
        .ok_or_else(|| "Could not resolve a safe local path for the cover image.".to_string())?;

    if !target_path.exists() {
        let tmp_path = covers_dir.join(format!(
            ".{filename}.{}.{}.tmp",
            std::process::id(),
            crate::utils::now_millis()
        ));
        fs::write(&tmp_path, &processed)
            .map_err(|e| format!("Failed to write temporary cover file: {e}"))?;
        fs::rename(&tmp_path, &target_path)
            .map_err(|e| format!("Failed to persist cover file: {e}"))?;
    }

    Ok(format!("{LOCAL_COVER_PREFIX}{filename}"))
}

pub fn import_local_cover_file(covers_dir: &Path, source_path: &Path) -> Result<String, String> {
    let metadata =
        fs::metadata(source_path).map_err(|e| format!("Cannot read selected image: {e}"))?;
    if !metadata.is_file() {
        return Err("Selected path is not a regular file.".to_string());
    }
    if metadata.len() as usize > MAX_COVER_DOWNLOAD_BYTES {
        return Err("Selected cover image exceeds the 15 MB limit.".to_string());
    }
    let bytes = fs::read(source_path).map_err(|e| format!("Failed to read cover file: {e}"))?;
    save_cover_bytes(covers_dir, &bytes)
}

pub async fn download_and_save_cover(
    covers_dir: &Path,
    security: &SecurityService,
    remote_url: &str,
) -> Result<String, String> {
    let check = security.is_url_allowed(remote_url);
    if !check.allowed {
        return Err(format!(
            "Cover URL blocked: {}",
            check.reason.unwrap_or_else(|| "Disallowed host".to_string())
        ));
    }

    let parsed = url::Url::parse(remote_url).map_err(|_| "Invalid cover URL.".to_string())?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("Cover URL must use HTTP or HTTPS.".to_string());
    }
    let origin = parsed.origin().ascii_serialization();

    let response = safe_fetch(
        remote_url,
        SafeFetchOptions {
            allowed_domains: None,
            allow_subdomains: true,
            blocked_domains: BLOCKED_AD_DOMAINS.iter().map(|s| s.to_string()).collect(),
            timeout_ms: 15_000,
            max_bytes: MAX_COVER_DOWNLOAD_BYTES,
            headers: vec![
                (
                    "User-Agent".to_string(),
                    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/122.0.0.0 Safari/537.36".to_string(),
                ),
                (
                    "Accept".to_string(),
                    "image/avif,image/webp,image/apng,image/*,*/*;q=0.8".to_string(),
                ),
                ("Referer".to_string(), origin),
            ],
        },
    )
    .await?;

    if !(200..300).contains(&response.status) {
        return Err(format!(
            "Upstream cover request returned HTTP {}.",
            response.status
        ));
    }
    let ct = response.content_type.to_ascii_lowercase();
    if !ct.is_empty() && !ct.starts_with("image/") {
        return Err(format!("Upstream cover response was not an image ({ct})."));
    }
    if response.body.is_empty() {
        return Err("Upstream cover response was empty.".to_string());
    }

    let covers_dir_owned = covers_dir.to_path_buf();
    let body = response.body;
    tokio::task::spawn_blocking(move || save_cover_bytes(&covers_dir_owned, &body))
        .await
        .map_err(|e| format!("Cover resize task failed: {e}"))?
}

pub async fn ensure_local_cover(
    covers_dir: &Path,
    security: &SecurityService,
    cover_url: Option<&str>,
) -> String {
    let trimmed = cover_url.unwrap_or("").trim();
    if trimmed.is_empty() {
        return String::new();
    }

    if let Some(filename) = extract_local_cover_filename(Some(trimmed)) {
        if let Some(path) = resolve_local_cover_path(covers_dir, &filename) {
            if path.exists() {
                return format!("{LOCAL_COVER_PREFIX}{filename}");
            }
        }
        return trimmed.to_string();
    }

    if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
        return trimmed.to_string();
    }

    match download_and_save_cover(covers_dir, security, trimmed).await {
        Ok(local_url) => local_url,
        Err(_) => trimmed.to_string(),
    }
}

pub fn delete_local_cover_if_unused<F>(
    covers_dir: &Path,
    cover_url: Option<&str>,
    is_still_referenced: F,
) -> bool
where
    F: FnOnce(&str) -> bool,
{
    let Some(filename) = extract_local_cover_filename(cover_url) else {
        return false;
    };
    let canonical = format!("{LOCAL_COVER_PREFIX}{filename}");
    if is_still_referenced(&canonical) {
        return false;
    }
    let Some(target) = resolve_local_cover_path(covers_dir, &filename) else {
        return false;
    };
    if !target.exists() {
        return false;
    }
    fs::remove_file(target).is_ok()
}

pub async fn cache_existing_remote_covers<G, U>(
    covers_dir: &Path,
    security: &SecurityService,
    get_rows: G,
    update_cover: U,
) -> CoverSyncResult
where
    G: FnOnce() -> Result<Vec<(String, Option<String>)>, String>,
    U: Fn(&str, &str) -> Result<(), String>,
{
    let Ok(rows) = get_rows() else {
        return CoverSyncResult {
            migrated: 0,
            skipped: 0,
            failed: 0,
        };
    };

    let mut migrated = 0;
    let mut skipped = 0;
    let mut failed = 0;

    for (id, cover_url) in rows {
        let current = cover_url.unwrap_or_default();
        let trimmed = current.trim();
        if trimmed.is_empty()
            || is_local_cover_url(Some(trimmed))
            || (!trimmed.starts_with("http://") && !trimmed.starts_with("https://"))
        {
            skipped += 1;
            continue;
        }

        match download_and_save_cover(covers_dir, security, trimmed).await {
            Ok(local_url) => {
                if update_cover(&id, &local_url).is_ok() {
                    migrated += 1;
                } else {
                    failed += 1;
                }
            }
            Err(_) => {
                failed += 1;
            }
        }
    }

    CoverSyncResult {
        migrated,
        skipped,
        failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgb};
    use tempfile::tempdir;

    #[test]
    fn resizes_deduplicates_confines_and_cleans_up_covers() {
        let dir = tempdir().unwrap();
        let covers_dir = dir.path().join("covers");
        fs::create_dir_all(&covers_dir).unwrap();

        let img = ImageBuffer::from_pixel(1200, 1000, Rgb([42u8, 84u8, 140u8]));
        let mut png_bytes = Cursor::new(Vec::new());
        DynamicImage::ImageRgb8(img)
            .write_to(&mut png_bytes, ImageFormat::Png)
            .unwrap();

        let local_url = save_cover_bytes(&covers_dir, png_bytes.get_ref()).unwrap();
        assert!(is_local_cover_url(Some(&local_url)));

        let dup_url = save_cover_bytes(&covers_dir, png_bytes.get_ref()).unwrap();
        assert_eq!(dup_url, local_url);

        let filename = extract_local_cover_filename(Some(&local_url)).unwrap();
        let saved_path = resolve_local_cover_path(&covers_dir, &filename).unwrap();
        assert!(saved_path.exists());

        let decoded = image::open(&saved_path).unwrap();
        assert_eq!(decoded.dimensions(), (COVER_WIDTH, COVER_HEIGHT));

        assert!(resolve_local_cover_path(&covers_dir, "../secret.webp").is_none());
        assert!(resolve_local_cover_path(&covers_dir, "bad.png").is_none());

        assert!(!delete_local_cover_if_unused(&covers_dir, Some(&local_url), |_| true));
        assert!(saved_path.exists());
        assert!(delete_local_cover_if_unused(&covers_dir, Some(&local_url), |_| false));
        assert!(!saved_path.exists());
    }
}
