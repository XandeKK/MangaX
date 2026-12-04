import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import sharp from 'sharp';
import { safeFetch } from './safe-http';
import { BLOCKED_AD_DOMAINS, securityService } from './security';

export const COVER_WIDTH = 600;
export const COVER_HEIGHT = 800;

const LOCAL_COVER_PREFIX = '/api/covers/';
const SAFE_COVER_FILENAME = /^[a-z0-9][a-z0-9_-]*\.webp$/i;
const MAX_COVER_DOWNLOAD_BYTES = 15 * 1024 * 1024;
const MAX_COVER_INPUT_PIXELS = 40_000_000;

export function getCoversDir(): string {
  const dataDir = path.resolve(process.env.MANGAX_DATA_DIR || path.resolve(process.cwd(), 'data'));
  return path.join(dataDir, 'covers');
}

export function extractLocalCoverFilename(value: string | null | undefined): string | null {
  if (!value || typeof value !== 'string') return null;
  const trimmed = value.trim();
  if (!trimmed.startsWith(LOCAL_COVER_PREFIX)) return null;
  const filename = trimmed.slice(LOCAL_COVER_PREFIX.length);
  if (!SAFE_COVER_FILENAME.test(filename)) return null;
  return filename;
}

export function isLocalCoverUrl(value: string | null | undefined): boolean {
  return extractLocalCoverFilename(value) !== null;
}

export function resolveLocalCoverPath(filename: string): string | null {
  if (!SAFE_COVER_FILENAME.test(filename)) return null;
  const baseDir = path.resolve(getCoversDir());
  const resolved = path.resolve(baseDir, filename);
  if (!resolved.startsWith(baseDir + path.sep)) return null;
  return resolved;
}

export async function processCoverBuffer(input: Uint8Array | Buffer): Promise<Buffer> {
  return sharp(Buffer.from(input), {
    limitInputPixels: MAX_COVER_INPUT_PIXELS,
    failOn: 'none'
  })
    .rotate()
    .resize(COVER_WIDTH, COVER_HEIGHT, {
      fit: 'cover',
      position: 'top',
      kernel: sharp.kernel.lanczos3,
      fastShrinkOnLoad: false
    })
    .webp({
      quality: 88,
      effort: 4,
      smartSubsample: true
    })
    .toBuffer();
}

export async function saveCoverBuffer(input: Uint8Array | Buffer): Promise<string> {
  const processed = await processCoverBuffer(input);
  const hash = crypto.createHash('sha256').update(processed).digest('hex').slice(0, 24);
  const filename = `cover-${hash}.webp`;
  const coversDir = getCoversDir();
  if (!fs.existsSync(coversDir)) {
    fs.mkdirSync(coversDir, { recursive: true });
  }
  const targetPath = resolveLocalCoverPath(filename);
  if (!targetPath) {
    throw new Error('Could not resolve a safe local path for the cover image.');
  }
  if (!fs.existsSync(targetPath)) {
    const tempPath = `${targetPath}.${process.pid}.${Date.now()}.tmp`;
    fs.writeFileSync(tempPath, processed);
    fs.renameSync(tempPath, targetPath);
  }
  return `${LOCAL_COVER_PREFIX}${filename}`;
}

export async function downloadAndSaveCover(remoteUrl: string): Promise<string> {
  const check = securityService.isUrlAllowed(remoteUrl);
  if (!check.allowed) {
    throw new Error(`Cover URL blocked: ${check.reason || 'Disallowed host'}`);
  }

  let origin: string;
  try {
    const parsed = new URL(remoteUrl);
    if (!['http:', 'https:'].includes(parsed.protocol)) {
      throw new Error('Cover URL must use HTTP or HTTPS.');
    }
    origin = parsed.origin;
  } catch {
    throw new Error('Invalid cover URL.');
  }

  const response = await safeFetch(remoteUrl, {
    blockedDomains: BLOCKED_AD_DOMAINS,
    timeoutMs: 15000,
    maxBytes: MAX_COVER_DOWNLOAD_BYTES,
    headers: {
      'User-Agent': 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/122.0.0.0 Safari/537.36',
      'Accept': 'image/avif,image/webp,image/apng,image/*,*/*;q=0.8',
      'Referer': origin
    }
  });

  if (response.status < 200 || response.status >= 300) {
    throw new Error(`Upstream cover request returned HTTP ${response.status}.`);
  }

  const contentType = (response.headers.get('content-type') || '').toLowerCase();
  if (contentType && !contentType.startsWith('image/')) {
    throw new Error(`Upstream cover response was not an image (${contentType}).`);
  }

  if (!response.body.byteLength) {
    throw new Error('Upstream cover response was empty.');
  }

  return saveCoverBuffer(response.body);
}

export async function ensureLocalCover(coverUrl: string | null | undefined): Promise<string> {
  const trimmed = (coverUrl || '').trim();
  if (!trimmed) return '';

  const localFilename = extractLocalCoverFilename(trimmed);
  if (localFilename) {
    const localPath = resolveLocalCoverPath(localFilename);
    if (localPath && fs.existsSync(localPath)) {
      return `${LOCAL_COVER_PREFIX}${localFilename}`;
    }
    return trimmed;
  }

  if (!/^https?:\/\//i.test(trimmed)) {
    return trimmed;
  }

  try {
    return await downloadAndSaveCover(trimmed);
  } catch (err: any) {
    console.warn(`[Covers] Could not cache remote cover locally (${err?.message || 'unknown error'}), keeping source URL.`);
    return trimmed;
  }
}

export function deleteLocalCoverIfUnused(
  coverUrl: string | null | undefined,
  isStillReferenced: (localUrl: string) => boolean
): boolean {
  const filename = extractLocalCoverFilename(coverUrl);
  if (!filename) return false;
  const canonicalLocalUrl = `${LOCAL_COVER_PREFIX}${filename}`;
  if (isStillReferenced(canonicalLocalUrl)) return false;

  const targetPath = resolveLocalCoverPath(filename);
  if (!targetPath || !fs.existsSync(targetPath)) return false;
  try {
    fs.unlinkSync(targetPath);
    return true;
  } catch {
    return false;
  }
}

export async function cacheExistingRemoteCovers(
  getMangasWithCovers: () => { id: string; cover_url: string | null }[],
  updateMangaCover: (id: string, localCoverUrl: string) => void
): Promise<{ migrated: number; skipped: number; failed: number }> {
  const rows = getMangasWithCovers();
  let migrated = 0;
  let skipped = 0;
  let failed = 0;

  for (const row of rows) {
    const current = (row.cover_url || '').trim();
    if (!current || isLocalCoverUrl(current) || !/^https?:\/\//i.test(current)) {
      skipped++;
      continue;
    }
    try {
      const localUrl = await downloadAndSaveCover(current);
      updateMangaCover(row.id, localUrl);
      migrated++;
    } catch (err: any) {
      failed++;
      console.warn(`[Covers] Failed to cache cover for manga ${row.id}: ${err?.message || 'unknown error'}`);
    }
  }

  return { migrated, skipped, failed };
}
