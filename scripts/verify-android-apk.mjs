#!/usr/bin/env node
/**
 * Verifies signed Android release APKs using Android SDK's `apksigner`
 * and checks for Google Play release AAB bundles.
 *
 * Usage:
 *   node scripts/verify-android-apk.mjs [--apk path/to/app.apk] [--install]
 */

import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import process from 'node:process';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const REPO_ROOT = path.resolve(__dirname, '..');

const OUTPUTS_ROOT = path.join(
  REPO_ROOT,
  'src-tauri',
  'gen',
  'android',
  'app',
  'build',
  'outputs',
);

function findExecutableInPath(name) {
  const isWin = process.platform === 'win32';
  const candidates = isWin ? [`${name}.bat`, `${name}.exe`, name] : [name];
  const pathDirs = (process.env.PATH || '').split(path.delimiter).filter(Boolean);
  for (const dir of pathDirs) {
    for (const candidate of candidates) {
      const full = path.join(dir, candidate);
      if (fs.existsSync(full)) return full;
    }
  }
  return null;
}

function findApksigner() {
  const fromPath = findExecutableInPath('apksigner');
  if (fromPath) return fromPath;

  const sdkRoots = [
    process.env.ANDROID_HOME,
    process.env.ANDROID_SDK_ROOT,
    path.join(os.homedir(), 'Android', 'Sdk'),
    path.join(os.homedir(), 'Library', 'Android', 'sdk'),
  ].filter(Boolean);

  const binName = process.platform === 'win32' ? 'apksigner.bat' : 'apksigner';

  for (const sdkRoot of sdkRoots) {
    const buildToolsDir = path.join(sdkRoot, 'build-tools');
    if (!fs.existsSync(buildToolsDir)) continue;
    const versions = fs
      .readdirSync(buildToolsDir, { withFileTypes: true })
      .filter((entry) => entry.isDirectory())
      .map((entry) => entry.name)
      .sort((a, b) => b.localeCompare(a, undefined, { numeric: true }));

    for (const ver of versions) {
      const candidate = path.join(buildToolsDir, ver, binName);
      if (fs.existsSync(candidate)) return candidate;
    }
  }

  return null;
}

function walkFiles(dir, ext) {
  const found = [];
  if (!fs.existsSync(dir)) return found;
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      found.push(...walkFiles(full, ext));
    } else if (entry.isFile() && entry.name.endsWith(ext)) {
      found.push(full);
    }
  }
  return found;
}

function main() {
  const args = process.argv.slice(2);
  const apkFlagIdx = args.indexOf('--apk');
  const shouldInstall = args.includes('--install');

  let targetApks = [];
  if (apkFlagIdx !== -1 && args[apkFlagIdx + 1]) {
    const explicit = path.resolve(args[apkFlagIdx + 1]);
    if (!fs.existsSync(explicit)) {
      console.error(`[verify-apk] APK not found: ${explicit}`);
      process.exit(1);
    }
    targetApks = [explicit];
  } else {
    const allApks = walkFiles(path.join(OUTPUTS_ROOT, 'apk'), '.apk');
    const signedReleaseApks = allApks.filter(
      (p) => p.includes(`${path.sep}release${path.sep}`) && !path.basename(p).includes('unsigned'),
    );
    const unsignedReleaseApks = allApks.filter(
      (p) => p.includes(`${path.sep}release${path.sep}`) && path.basename(p).includes('unsigned'),
    );

    if (signedReleaseApks.length === 0) {
      if (unsignedReleaseApks.length > 0) {
        console.error('[verify-apk] Found ONLY unsigned release APK(s):');
        for (const apk of unsignedReleaseApks) {
          console.error(`  - ${path.relative(REPO_ROOT, apk)}`);
        }
        console.error('[verify-apk] Run `npm run tauri:android:signing` and configure your keystore credentials, then rebuild.');
      } else {
        console.error(`[verify-apk] No release APKs found under ${path.relative(REPO_ROOT, OUTPUTS_ROOT)}.`);
        console.error('[verify-apk] Build first with `npm run tauri:android:build:apk`.');
      }
      process.exit(1);
    }

    // Prefer universal release APK first if present
    signedReleaseApks.sort((a, b) => {
      const aUni = a.includes(`${path.sep}universal${path.sep}`) ? 0 : 1;
      const bUni = b.includes(`${path.sep}universal${path.sep}`) ? 0 : 1;
      return aUni - bUni || a.localeCompare(b);
    });
    targetApks = signedReleaseApks;
  }

  const apksigner = findApksigner();
  if (!apksigner) {
    console.error('[verify-apk] Could not locate `apksigner` in PATH or $ANDROID_HOME/build-tools.');
    console.error('[verify-apk] Set ANDROID_HOME to your Android SDK directory or add build-tools to PATH.');
    process.exit(1);
  }

  console.log(`[verify-apk] Using apksigner: ${apksigner}`);

  for (const apk of targetApks) {
    console.log(`\n[verify-apk] Verifying: ${path.relative(REPO_ROOT, apk)}`);
    const result = spawnSync(apksigner, ['verify', '--verbose', '--print-certs', apk], {
      stdio: 'inherit',
    });
    if (result.status !== 0) {
      console.error(`[verify-apk] Signature verification FAILED for ${apk}`);
      process.exit(result.status ?? 1);
    }
    console.log(`[verify-apk] Signature VERIFIED: ${path.basename(apk)}`);
  }

  // Also report any signed release AABs built for Google Play
  const releaseAabs = walkFiles(path.join(OUTPUTS_ROOT, 'bundle'), '.aab').filter((p) =>
    p.toLowerCase().includes('release'),
  );
  if (releaseAabs.length > 0) {
    console.log('\n[verify-apk] Release Android App Bundle(s) ready for Google Play:');
    for (const aab of releaseAabs) {
      console.log(`  - ${path.relative(REPO_ROOT, aab)}`);
    }
  }

  const primaryApk = targetApks[0];
  if (shouldInstall) {
    const adb = findExecutableInPath('adb');
    if (!adb) {
      console.error('\n[verify-apk] Could not locate `adb` in PATH to install the APK.');
      process.exit(1);
    }
    console.log(`\n[verify-apk] Installing via ADB: ${path.relative(REPO_ROOT, primaryApk)}`);
    const installRes = spawnSync(adb, ['install', '-r', primaryApk], { stdio: 'inherit' });
    if (installRes.status !== 0) {
      process.exit(installRes.status ?? 1);
    }
  } else {
    console.log('\n[verify-apk] Ready to install on a connected device:');
    console.log(`  adb install -r "${path.relative(REPO_ROOT, primaryApk)}"`);
  }
}

main();
