#!/usr/bin/env node
/**
 * Idempotently configures Android release APK & AAB signing in Tauri 2's
 * generated Gradle script (src-tauri/gen/android/app/build.gradle.kts).
 *
 * - Reads signing credentials from environment variables first (recommended for CI/CD):
 *     ANDROID_KEYSTORE_PATH
 *     ANDROID_KEYSTORE_PASSWORD
 *     ANDROID_KEY_ALIAS
 *     ANDROID_KEY_PASSWORD
 * - Falls back to untracked src-tauri/gen/android/keystore.properties.
 * - Preserves debug signing, applicationId, namespace, and all Tauri settings.
 * - Fails fast during release tasks if signing credentials are missing so Gradle
 *   never silently emits an unsigned release APK.
 */

import fs from 'node:fs';
import path from 'node:path';
import process from 'node:process';
import { fileURLToPath } from 'node:url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const REPO_ROOT = path.resolve(__dirname, '..');

const DEFAULT_GRADLE_FILE = path.join(
  REPO_ROOT,
  'src-tauri',
  'gen',
  'android',
  'app',
  'build.gradle.kts',
);

const SIGNING_HELPERS_BLOCK = `// >>> MANGAX_ANDROID_SIGNING_CONFIG_START
val releaseKeystoreProperties = Properties().apply {
    val propFile = rootProject.file("keystore.properties")
    if (propFile.exists()) {
        propFile.inputStream().use { load(it) }
    }
}

fun resolveSigningValue(envName: String, propKey: String, fallbackPropKey: String? = null): String? {
    val envVal = providers.environmentVariable(envName).orNull?.trim()
    if (!envVal.isNullOrEmpty()) return envVal
    val propVal = releaseKeystoreProperties.getProperty(propKey)?.trim()
    if (!propVal.isNullOrEmpty()) return propVal
    if (fallbackPropKey != null) {
        val fallbackVal = releaseKeystoreProperties.getProperty(fallbackPropKey)?.trim()
        if (!fallbackVal.isNullOrEmpty()) return fallbackVal
    }
    return null
}

val releaseStoreFilePath = resolveSigningValue("ANDROID_KEYSTORE_PATH", "storeFile")
val releaseStorePassword = resolveSigningValue("ANDROID_KEYSTORE_PASSWORD", "storePassword", "password")
val releaseKeyAlias = resolveSigningValue("ANDROID_KEY_ALIAS", "keyAlias")
val releaseKeyPassword = resolveSigningValue("ANDROID_KEY_PASSWORD", "keyPassword", "password")
    ?: releaseStorePassword

val resolvedReleaseKeystoreFile = releaseStoreFilePath?.let { rawPath ->
    val userHome = providers.systemProperty("user.home").orNull.orEmpty()
    val normalizedPath = if (rawPath.startsWith("~/") && userHome.isNotEmpty()) {
        File(userHome, rawPath.removePrefix("~/")).path
    } else {
        rawPath
    }
    val rawFile = File(normalizedPath)
    if (rawFile.isAbsolute) rawFile else rootProject.file(normalizedPath)
}

val hasCompleteReleaseSigning =
    resolvedReleaseKeystoreFile != null &&
    resolvedReleaseKeystoreFile.exists() &&
    !releaseStorePassword.isNullOrEmpty() &&
    !releaseKeyAlias.isNullOrEmpty() &&
    !releaseKeyPassword.isNullOrEmpty()
// <<< MANGAX_ANDROID_SIGNING_CONFIG_END`;

const SIGNING_CONFIGS_BLOCK = `    // >>> MANGAX_ANDROID_SIGNING_BLOCK_START
    signingConfigs {
        create("release") {
            if (hasCompleteReleaseSigning) {
                storeFile = resolvedReleaseKeystoreFile
                storePassword = releaseStorePassword
                keyAlias = releaseKeyAlias
                keyPassword = releaseKeyPassword
                enableV1Signing = true
                enableV2Signing = true
                enableV3Signing = true
            }
        }
    }
    // <<< MANGAX_ANDROID_SIGNING_BLOCK_END`;

const RELEASE_SIGNING_ASSIGNMENT_BLOCK = `            // >>> MANGAX_ANDROID_RELEASE_SIGNING_START
            if (hasCompleteReleaseSigning) {
                signingConfig = signingConfigs.getByName("release")
            }
            // <<< MANGAX_ANDROID_RELEASE_SIGNING_END`;

const TASK_GRAPH_GUARD_BLOCK = `// >>> MANGAX_ANDROID_SIGNING_VERIFY_START
gradle.taskGraph.whenReady {
    val isReleaseBuildRequested = allTasks.any { task ->
        val name = task.name
        name.contains("Release", ignoreCase = false) &&
            (name.startsWith("assemble") || name.startsWith("bundle") || name.startsWith("package"))
    }
    if (isReleaseBuildRequested && !hasCompleteReleaseSigning) {
        val missing = mutableListOf<String>()
        if (releaseStoreFilePath.isNullOrEmpty()) {
            missing.add("ANDROID_KEYSTORE_PATH (or storeFile in src-tauri/gen/android/keystore.properties)")
        } else if (resolvedReleaseKeystoreFile == null || !resolvedReleaseKeystoreFile.exists()) {
            missing.add("keystore file not found at: \${resolvedReleaseKeystoreFile?.absolutePath ?: releaseStoreFilePath}")
        }
        if (releaseStorePassword.isNullOrEmpty()) {
            missing.add("ANDROID_KEYSTORE_PASSWORD (or storePassword in keystore.properties)")
        }
        if (releaseKeyAlias.isNullOrEmpty()) {
            missing.add("ANDROID_KEY_ALIAS (or keyAlias in keystore.properties)")
        }
        if (releaseKeyPassword.isNullOrEmpty()) {
            missing.add("ANDROID_KEY_PASSWORD (or keyPassword in keystore.properties)")
        }
        throw GradleException(
            "Android release signing is not configured; refusing to produce an unsigned release APK/AAB.\\n" +
                "Missing or invalid configuration:\\n - " + missing.joinToString("\\n - ") + "\\n" +
                "See README.md (Android Release Signing) to generate a keystore and configure credentials."
        )
    }
}
// <<< MANGAX_ANDROID_SIGNING_VERIFY_END`;

function replaceMarkedSection(content, startMarker, endMarker, replacement) {
  const startIdx = content.indexOf(startMarker);
  const endIdx = content.indexOf(endMarker);
  if (startIdx !== -1 && endIdx !== -1 && endIdx > startIdx) {
    // Preserve indentation before startMarker by stripping leading spaces on the marker line
    const lineStart = content.lastIndexOf('\n', startIdx) + 1;
    const afterEnd = endIdx + endMarker.length;
    return content.slice(0, lineStart) + replacement + content.slice(afterEnd);
  }
  return null;
}

export function patchGradleSigning(originalContent) {
  let content = originalContent.replace(/\r\n/g, '\n');

  // 1. Ensure java.io.File and java.util.Properties are imported
  //    (Avoids `java.io.File` colliding with Gradle's `Project.java: JavaPluginExtension` property)
  if (!/^import\s+java\.io\.File\b/m.test(content)) {
    content = `import java.io.File\n${content}`;
  }
  if (!/^import\s+java\.util\.Properties\b/m.test(content)) {
    content = `import java.util.Properties\n${content}`;
  }

  // 2. Insert or update top-level signing credential resolver right before `android {`
  const updatedHelpers = replaceMarkedSection(
    content,
    '// >>> MANGAX_ANDROID_SIGNING_CONFIG_START',
    '// <<< MANGAX_ANDROID_SIGNING_CONFIG_END',
    SIGNING_HELPERS_BLOCK,
  );
  if (updatedHelpers !== null) {
    content = updatedHelpers;
  } else {
    const androidBlockMatch = content.match(/^android\s*\{/m);
    if (!androidBlockMatch || androidBlockMatch.index === undefined) {
      throw new Error('Could not locate `android {` block in app/build.gradle.kts');
    }
    const idx = androidBlockMatch.index;
    content = `${content.slice(0, idx)}${SIGNING_HELPERS_BLOCK}\n\n${content.slice(idx)}`;
  }

  // 3. Insert or update `signingConfigs { create("release") { ... } }` inside `android {` before `buildTypes {`
  const updatedSigningConfigs = replaceMarkedSection(
    content,
    '// >>> MANGAX_ANDROID_SIGNING_BLOCK_START',
    '// <<< MANGAX_ANDROID_SIGNING_BLOCK_END',
    SIGNING_CONFIGS_BLOCK,
  );
  if (updatedSigningConfigs !== null) {
    content = updatedSigningConfigs;
  } else {
    const buildTypesMatch = content.match(/^[ \t]*buildTypes\s*\{/m);
    if (!buildTypesMatch || buildTypesMatch.index === undefined) {
      throw new Error('Could not locate `buildTypes {` block in app/build.gradle.kts');
    }
    const idx = buildTypesMatch.index;
    content = `${content.slice(0, idx)}${SIGNING_CONFIGS_BLOCK}\n\n${content.slice(idx)}`;
  }

  // 4. Wire `signingConfig = signingConfigs.getByName("release")` inside `getByName("release") {`
  const updatedReleaseAssign = replaceMarkedSection(
    content,
    '// >>> MANGAX_ANDROID_RELEASE_SIGNING_START',
    '// <<< MANGAX_ANDROID_RELEASE_SIGNING_END',
    RELEASE_SIGNING_ASSIGNMENT_BLOCK,
  );
  if (updatedReleaseAssign !== null) {
    content = updatedReleaseAssign;
  } else {
    const releaseBuildTypeRegex = /(getByName\(\s*"release"\s*\)\s*\{)/;
    const releaseMatch = content.match(releaseBuildTypeRegex);
    if (!releaseMatch || releaseMatch.index === undefined) {
      throw new Error('Could not locate `getByName("release") {` inside buildTypes in app/build.gradle.kts');
    }
    const insertAt = releaseMatch.index + releaseMatch[0].length;
    content = `${content.slice(0, insertAt)}\n${RELEASE_SIGNING_ASSIGNMENT_BLOCK}${content.slice(insertAt)}`;
  }

  // 5. Append or update fail-fast release signing task-graph check
  const updatedGuard = replaceMarkedSection(
    content,
    '// >>> MANGAX_ANDROID_SIGNING_VERIFY_START',
    '// <<< MANGAX_ANDROID_SIGNING_VERIFY_END',
    TASK_GRAPH_GUARD_BLOCK,
  );
  if (updatedGuard !== null) {
    content = updatedGuard;
  } else {
    content = `${content.trimEnd()}\n\n${TASK_GRAPH_GUARD_BLOCK}\n`;
  }

  return content;
}

function main() {
  const args = process.argv.slice(2);
  const fileFlagIdx = args.indexOf('--file');
  const gradleFilePath =
    fileFlagIdx !== -1 && args[fileFlagIdx + 1]
      ? path.resolve(args[fileFlagIdx + 1])
      : DEFAULT_GRADLE_FILE;
  const checkOnly = args.includes('--check');

  if (!fs.existsSync(gradleFilePath)) {
    console.error(`[android-signing] Gradle file not found: ${gradleFilePath}`);
    console.error('[android-signing] Run `npm run tauri:android:init` first to generate the Android project.');
    process.exit(1);
  }

  const original = fs.readFileSync(gradleFilePath, 'utf8');
  const patched = patchGradleSigning(original);

  if (checkOnly) {
    if (original.replace(/\r\n/g, '\n') !== patched) {
      console.error('[android-signing] Android Gradle release signing is missing or out of date.');
      console.error('[android-signing] Run `npm run tauri:android:signing` to apply it.');
      process.exit(1);
    }
    console.log('[android-signing] Android Gradle release signing configuration is up to date.');
    return;
  }

  if (original.replace(/\r\n/g, '\n') === patched) {
    console.log(`[android-signing] Release signing already configured in ${path.relative(REPO_ROOT, gradleFilePath)}`);
  } else {
    fs.writeFileSync(gradleFilePath, patched, 'utf8');
    console.log(`[android-signing] Configured Android release signing in ${path.relative(REPO_ROOT, gradleFilePath)}`);
  }
}

if (process.argv[1] && path.resolve(process.argv[1]) === __filename) {
  main();
}
