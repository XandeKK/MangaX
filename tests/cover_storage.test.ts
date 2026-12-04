import assert from 'node:assert/strict';
import fs from 'node:fs';
import { once } from 'node:events';
import express from 'express';
import sharp from 'sharp';
import {
  COVER_HEIGHT,
  COVER_WIDTH,
  deleteLocalCoverIfUnused,
  extractLocalCoverFilename,
  isLocalCoverUrl,
  resolveLocalCoverPath,
  saveCoverBuffer
} from '../src/server/services/cover-storage';
import { apiRouter } from '../src/server/routes';
import { proxiedImageUrl } from '../src/services/api';

// 1. High-resolution non-3:4 image is smoothly resized to exact 600x800 WebP and stored locally
const oversizedPng = await sharp({
  create: { width: 1400, height: 1200, channels: 3, background: { r: 42, g: 84, b: 140 } }
}).png().toBuffer();

const localUrl = await saveCoverBuffer(oversizedPng);
assert.equal(isLocalCoverUrl(localUrl), true, 'saved cover returns a canonical /api/covers/*.webp URL');
const filename = extractLocalCoverFilename(localUrl);
assert.ok(filename, 'filename is extracted from saved local cover URL');
const filePath = resolveLocalCoverPath(filename!);
assert.ok(filePath && fs.existsSync(filePath), 'resized cover exists on disk inside MANGAX_DATA_DIR/covers');

const meta = await sharp(filePath!).metadata();
assert.equal(meta.format, 'webp');
assert.equal(meta.width, COVER_WIDTH);
assert.equal(meta.height, COVER_HEIGHT);

// 2. Identical image deduplicates cleanly to the same local cover URL
const duplicateUrl = await saveCoverBuffer(oversizedPng);
assert.equal(duplicateUrl, localUrl, 'identical covers reuse the same local file');

// 3. Path traversal and invalid filenames are strictly rejected
assert.equal(resolveLocalCoverPath('../secret.webp'), null);
assert.equal(resolveLocalCoverPath('nested/cover.webp'), null);
assert.equal(resolveLocalCoverPath('cover.png'), null);
assert.equal(extractLocalCoverFilename('/api/covers/../secret.webp'), null);

// 4. Client URL helper passes local covers directly without hitting /api/proxy/image
assert.equal(proxiedImageUrl(localUrl), localUrl);
assert.equal(proxiedImageUrl('/api/covers/../escape.webp'), '');
assert.equal(proxiedImageUrl('javascript:alert(1)'), '');
assert.equal(
  proxiedImageUrl('https://cdn.arenascan.com/cover.jpg'),
  '/api/proxy/image?url=https%3A%2F%2Fcdn.arenascan.com%2Fcover.jpg'
);

// 5. HTTP serving route returns image/webp with nosniff and rejects traversal
const app = express();
app.use('/api', apiRouter);
const server = app.listen(0);
await once(server, 'listening');
const address = server.address();
if (!address || typeof address === 'string') throw new Error('Could not bind cover test server.');
const base = `http://127.0.0.1:${address.port}`;

try {
  const res = await fetch(`${base}${localUrl}`);
  assert.equal(res.status, 200);
  assert.equal(res.headers.get('content-type'), 'image/webp');
  assert.equal(res.headers.get('x-content-type-options'), 'nosniff');
  const servedBuffer = Buffer.from(await res.arrayBuffer());
  const servedMeta = await sharp(servedBuffer).metadata();
  assert.equal(servedMeta.width, COVER_WIDTH);
  assert.equal(servedMeta.height, COVER_HEIGHT);

  const missingRes = await fetch(`${base}/api/covers/cover-000000000000000000000000.webp`);
  assert.equal(missingRes.status, 404);

  const badExtRes = await fetch(`${base}/api/covers/cover.png`);
  assert.equal(badExtRes.status, 400);
} finally {
  server.close();
}

// 6. Cleanup deletes unreferenced local cover files but preserves referenced ones
assert.equal(deleteLocalCoverIfUnused(localUrl, () => true), false, 'referenced local cover is preserved');
assert.equal(fs.existsSync(filePath!), true);
assert.equal(deleteLocalCoverIfUnused(localUrl, () => false), true, 'unreferenced local cover is deleted');
assert.equal(fs.existsSync(filePath!), false);

console.log('[PASS] Local cover resizing (600x800 WebP), disk storage, path confinement, HTTP serving, and cleanup');
