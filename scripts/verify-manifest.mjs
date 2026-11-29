import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const GITHUB_WEB_PREFIX = 'https://github.com/';
const GITHUB_OBJECTS_PREFIX = 'https://objects.githubusercontent.com/';
const HUGGINGFACE_PREFIX = 'https://huggingface.co/';

const VALID_KINDS = new Set(['ffmpeg', 'whisper_cli', 'whisper_model']);
const VALID_PLATFORMS = new Set(['darwin', 'windows', 'linux', 'all']);
const VALID_ARCHS = new Set(['arm64', 'x64', 'all']);
const VALID_BACKENDS = new Set(['metal', 'vulkan', 'cpu', 'static', 'all']);

const REQUIRED_WHISPER_CLI_TARGETS = [
  'darwin-arm64-metal',
  'darwin-x64-cpu',
  'windows-x64-vulkan',
  'windows-x64-cpu',
  'linux-x64-vulkan',
  'linux-x64-cpu',
];

const REQUIRED_FFMPEG_TARGETS = [
  'darwin-arm64-static',
  'darwin-x64-static',
  'windows-x64-static',
  'linux-x64-static',
];

const SHA256_HEX_RE = /^[0-9a-f]{64}$/;

function nonEmptyTrimmed(raw) {
  if (typeof raw !== 'string') {
    return null;
  }
  const trimmed = raw.trim();
  return trimmed.length > 0 ? trimmed : null;
}

/**
 * Resolves an asset download URL using configured GitHub or Hugging Face mirrors,
 * matching `crates/core/src/downloader/manifest.rs::resolve_asset_url`.
 */
export function resolveAssetUrl(originalUrl, mirrors = {}) {
  const safeMirrors = mirrors ?? {};
  const trimmedUrl = typeof originalUrl === 'string' ? originalUrl.trim() : '';
  const githubPrefix = nonEmptyTrimmed(
    safeMirrors.githubMirrorPrefix ?? safeMirrors.github_mirror_prefix,
  );
  const hfBase = nonEmptyTrimmed(safeMirrors.hfMirrorBase ?? safeMirrors.hf_mirror_base);

  if (
    trimmedUrl.startsWith(GITHUB_WEB_PREFIX) ||
    trimmedUrl.startsWith(GITHUB_OBJECTS_PREFIX)
  ) {
    if (githubPrefix) {
      const cleanPrefix = githubPrefix.replace(/\/+$/, '');
      return `${cleanPrefix}/${trimmedUrl}`;
    }
    return originalUrl;
  }

  if (trimmedUrl.startsWith(HUGGINGFACE_PREFIX)) {
    const rest = trimmedUrl.slice(HUGGINGFACE_PREFIX.length);
    if (hfBase) {
      const cleanBase = hfBase.replace(/\/+$/, '');
      const cleanRest = rest.replace(/^\/+/, '');
      if (cleanRest.length === 0) {
        return cleanBase;
      }
      return `${cleanBase}/${cleanRest}`;
    }
    return originalUrl;
  }

  return originalUrl;
}

function isPlainObject(value) {
  return value !== null && typeof value === 'object' && !Array.isArray(value);
}

function extractUrlBasename(urlString) {
  let parsed;
  try {
    parsed = new URL(urlString);
  } catch {
    return null;
  }
  if (parsed.protocol !== 'https:' || parsed.pathname.endsWith('/')) {
    return null;
  }
  const base = path.posix.basename(parsed.pathname);
  if (!base || base === '.' || base === '..' || base === '/') {
    return null;
  }
  return base;
}

function verifyMirrorRewriting(assets) {
  const errors = [];

  const canonicalGh = 'https://github.com/org/repo/releases/download/v1/ffmpeg.zip';
  const canonicalGhObj =
    'https://objects.githubusercontent.com/github-production-release-asset/123/ffmpeg.zip';
  const canonicalHf =
    'https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base-q5_0.bin';
  const evilGh = 'https://github.com.evil.com/org/repo';
  const evilHf = 'https://huggingface.co.evil.com/model.bin';

  const ghMirrors = { githubMirrorPrefix: 'https://ghproxy.example/' };
  const hfMirrors = { hfMirrorBase: 'https://hf-mirror.com/' };

  if (resolveAssetUrl(canonicalGh, ghMirrors) !== `https://ghproxy.example/${canonicalGh}`) {
    errors.push('Mirror rewrite self-check failed for github.com URL');
  }
  if (resolveAssetUrl(canonicalGhObj, ghMirrors) !== `https://ghproxy.example/${canonicalGhObj}`) {
    errors.push('Mirror rewrite self-check failed for objects.githubusercontent.com URL');
  }
  if (
    resolveAssetUrl(canonicalHf, hfMirrors) !==
    'https://hf-mirror.com/ggerganov/whisper.cpp/resolve/main/ggml-base-q5_0.bin'
  ) {
    errors.push('Mirror rewrite self-check failed for huggingface.co URL');
  }
  if (resolveAssetUrl(evilGh, ghMirrors) !== evilGh) {
    errors.push('Mirror rewrite self-check erroneously rewrote lookalike GitHub domain');
  }
  if (resolveAssetUrl(evilHf, hfMirrors) !== evilHf) {
    errors.push('Mirror rewrite self-check erroneously rewrote lookalike Hugging Face domain');
  }

  for (const entry of assets) {
    const trimmed = entry.url.trim();
    if (trimmed.startsWith(GITHUB_WEB_PREFIX) || trimmed.startsWith(GITHUB_OBJECTS_PREFIX)) {
      const rewritten = resolveAssetUrl(trimmed, ghMirrors);
      if (rewritten !== `https://ghproxy.example/${trimmed}` || !extractUrlBasename(rewritten)) {
        errors.push(`Asset '${entry.id}' failed GitHub mirror rewrite check: ${rewritten}`);
      }
    } else if (trimmed.startsWith(HUGGINGFACE_PREFIX)) {
      const rewritten = resolveAssetUrl(trimmed, hfMirrors);
      const expectedSuffix = trimmed.slice(HUGGINGFACE_PREFIX.length).replace(/^\/+/, '');
      const expected = expectedSuffix
        ? `https://hf-mirror.com/${expectedSuffix}`
        : 'https://hf-mirror.com';
      if (rewritten !== expected || !extractUrlBasename(rewritten)) {
        errors.push(`Asset '${entry.id}' failed Hugging Face mirror rewrite check: ${rewritten}`);
      }
    }
  }

  return errors;
}

async function computeFileSha256Hex(filePath) {
  return new Promise((resolve, reject) => {
    const hash = crypto.createHash('sha256');
    const stream = fs.createReadStream(filePath);
    stream.on('data', (chunk) => hash.update(chunk));
    stream.on('error', reject);
    stream.on('end', () => resolve(hash.digest('hex')));
  });
}

/**
 * Validates manifest schema, required targets, mirror URL rewriting, and optional local files.
 */
export async function verifyManifest(manifest, options = {}) {
  const errors = [];

  if (!isPlainObject(manifest)) {
    return ['Manifest root must be a JSON object'];
  }
  if (!nonEmptyTrimmed(manifest.version)) {
    errors.push('Manifest "version" must be a non-empty string');
  }
  if (!Array.isArray(manifest.assets) || manifest.assets.length === 0) {
    errors.push('Manifest "assets" must be a non-empty array');
    return errors;
  }

  const seenIds = new Set();
  const validEntries = [];

  manifest.assets.forEach((entry, index) => {
    const label = `assets[${index}]`;
    if (!isPlainObject(entry)) {
      errors.push(`${label} must be a JSON object`);
      return;
    }

    const id = nonEmptyTrimmed(entry.id);
    if (!id) {
      errors.push(`${label}.id must be a non-empty string`);
    } else if (seenIds.has(id)) {
      errors.push(`Duplicate asset id '${id}' at ${label}`);
    } else {
      seenIds.add(id);
    }

    const entryName = id ?? label;
    if (!VALID_KINDS.has(entry.kind)) {
      errors.push(
        `Asset '${entryName}' has invalid kind '${String(entry.kind)}' (expected ffmpeg, whisper_cli, or whisper_model)`,
      );
    }
    if (!VALID_PLATFORMS.has(entry.platform)) {
      errors.push(`Asset '${entryName}' has invalid platform '${String(entry.platform)}'`);
    }
    if (!VALID_ARCHS.has(entry.arch)) {
      errors.push(`Asset '${entryName}' has invalid arch '${String(entry.arch)}'`);
    }
    if (!VALID_BACKENDS.has(entry.backend)) {
      errors.push(`Asset '${entryName}' has invalid backend '${String(entry.backend)}'`);
    }
    if (typeof entry.url !== 'string' || !entry.url.startsWith('https://')) {
      errors.push(`Asset '${entryName}' url must start with 'https://'`);
    } else if (!extractUrlBasename(entry.url)) {
      errors.push(`Asset '${entryName}' url is malformed or lacks a file basename: '${entry.url}'`);
    }
    if (typeof entry.sha256 !== 'string' || !SHA256_HEX_RE.test(entry.sha256)) {
      errors.push(
        `Asset '${entryName}' sha256 must be exactly 64 lowercase hex characters (got '${String(entry.sha256)}')`,
      );
    }
    if (!Number.isSafeInteger(entry.size_bytes) || entry.size_bytes <= 0) {
      errors.push(
        `Asset '${entryName}' size_bytes must be a positive integer (got ${String(entry.size_bytes)})`,
      );
    }

    if (
      id &&
      VALID_KINDS.has(entry.kind) &&
      VALID_PLATFORMS.has(entry.platform) &&
      VALID_ARCHS.has(entry.arch) &&
      VALID_BACKENDS.has(entry.backend) &&
      typeof entry.url === 'string' &&
      extractUrlBasename(entry.url) &&
      typeof entry.sha256 === 'string' &&
      SHA256_HEX_RE.test(entry.sha256) &&
      Number.isSafeInteger(entry.size_bytes) &&
      entry.size_bytes > 0
    ) {
      validEntries.push(entry);
    }
  });

  if (errors.length > 0) {
    return errors;
  }

  const whisperTargets = new Set(
    validEntries
      .filter((e) => e.kind === 'whisper_cli')
      .map((e) => `${e.platform}-${e.arch}-${e.backend}`),
  );
  for (const target of REQUIRED_WHISPER_CLI_TARGETS) {
    if (!whisperTargets.has(target)) {
      errors.push(`Missing required whisper_cli target '${target}'`);
    }
  }

  const ffmpegTargets = new Set(
    validEntries
      .filter((e) => e.kind === 'ffmpeg')
      .map((e) => `${e.platform}-${e.arch}-${e.backend}`),
  );
  for (const target of REQUIRED_FFMPEG_TARGETS) {
    if (!ffmpegTargets.has(target)) {
      errors.push(`Missing required ffmpeg target '${target}'`);
    }
  }

  errors.push(...verifyMirrorRewriting(validEntries));

  if (options.checkFilesDir) {
    const dir = options.checkFilesDir;
    if (!fs.existsSync(dir) || !fs.statSync(dir).isDirectory()) {
      errors.push(`--check-files directory does not exist or is not a directory: ${dir}`);
      return errors;
    }

    for (const entry of validEntries) {
      const basename = extractUrlBasename(entry.url);
      const filePath = path.join(dir, basename);
      if (!fs.existsSync(filePath)) {
        errors.push(`Missing asset file for '${entry.id}': ${filePath}`);
        continue;
      }
      const stat = fs.statSync(filePath);
      if (!stat.isFile()) {
        errors.push(`Asset path for '${entry.id}' is not a regular file: ${filePath}`);
        continue;
      }
      if (stat.size !== entry.size_bytes) {
        errors.push(
          `Size mismatch for '${entry.id}' (${basename}): expected ${entry.size_bytes} bytes, got ${stat.size} bytes`,
        );
        continue;
      }
      const actualSha256 = await computeFileSha256Hex(filePath);
      if (actualSha256 !== entry.sha256) {
        errors.push(
          `SHA-256 mismatch for '${entry.id}' (${basename}): expected ${entry.sha256}, got ${actualSha256}`,
        );
      }
    }
  }

  return errors;
}

function parseArgs(argv) {
  let manifestPath = null;
  let checkFilesDir = null;

  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === '--check-files') {
      const next = argv[i + 1];
      if (!next || next.startsWith('-')) {
        throw new Error('--check-files requires a directory argument');
      }
      checkFilesDir = next;
      i += 1;
    } else if (arg.startsWith('--check-files=')) {
      const value = arg.slice('--check-files='.length);
      if (!value) {
        throw new Error('--check-files requires a non-empty directory argument');
      }
      checkFilesDir = value;
    } else if (arg.startsWith('-')) {
      throw new Error(`Unknown flag: ${arg}`);
    } else if (!manifestPath) {
      manifestPath = arg;
    } else {
      throw new Error(`Unexpected positional argument: ${arg}`);
    }
  }

  if (!manifestPath) {
    throw new Error('Usage: node scripts/verify-manifest.mjs <manifest_path> [--check-files <dir>]');
  }

  return { manifestPath, checkFilesDir };
}

function isMainModule() {
  if (!process.argv[1]) {
    return false;
  }
  try {
    const entryReal = fs.realpathSync(path.resolve(process.argv[1]));
    const selfReal = fs.realpathSync(fileURLToPath(import.meta.url));
    if (process.platform === 'win32') {
      return entryReal.toLowerCase() === selfReal.toLowerCase();
    }
    return entryReal === selfReal;
  } catch {
    return false;
  }
}

async function main() {
  let parsedArgs;
  try {
    parsedArgs = parseArgs(process.argv.slice(2));
  } catch (err) {
    console.error(`[FAIL] ${err instanceof Error ? err.message : String(err)}`);
    process.exit(1);
  }

  const resolvedManifest = path.resolve(parsedArgs.manifestPath);
  if (!fs.existsSync(resolvedManifest)) {
    console.error(`[FAIL] Manifest file not found: ${resolvedManifest}`);
    process.exit(1);
  }

  let manifest;
  try {
    const raw = fs.readFileSync(resolvedManifest, 'utf8');
    manifest = JSON.parse(raw);
  } catch (err) {
    console.error(
      `[FAIL] Failed to parse manifest JSON (${resolvedManifest}): ${err instanceof Error ? err.message : String(err)}`,
    );
    process.exit(1);
  }

  const errors = await verifyManifest(manifest, {
    checkFilesDir: parsedArgs.checkFilesDir ? path.resolve(parsedArgs.checkFilesDir) : null,
  });

  if (errors.length > 0) {
    for (const msg of errors) {
      console.error(`[FAIL] ${msg}`);
    }
    process.exit(1);
  }

  const fileSuffix = parsedArgs.checkFilesDir
    ? ` and matched local files in ${path.resolve(parsedArgs.checkFilesDir)}`
    : '';
  console.log(
    `[PASS] Verified ${manifest.assets.length} manifest assets (v${manifest.version}), all required targets, and mirror URL rewriting${fileSuffix}`,
  );
}

if (isMainModule()) {
  await main();
}
