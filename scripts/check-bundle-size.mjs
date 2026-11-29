import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const INSTALLER_EXTENSIONS = new Set(['.msi', '.exe', '.dmg', '.appimage', '.deb']);
const DEFAULT_MAX_MB = 25;

function collectInstallerArtifacts(rootDir, currentDir = rootDir, found = []) {
  const entries = fs.readdirSync(currentDir, { withFileTypes: true });
  for (const entry of entries) {
    const fullPath = path.join(currentDir, entry.name);
    if (entry.isDirectory()) {
      collectInstallerArtifacts(rootDir, fullPath, found);
    } else if (entry.isFile()) {
      const ext = path.extname(entry.name).toLowerCase();
      if (INSTALLER_EXTENSIONS.has(ext)) {
        const stat = fs.statSync(fullPath);
        found.push({
          relativePath: path.relative(rootDir, fullPath).replace(/\\/g, '/'),
          sizeBytes: stat.size,
        });
      }
    }
  }
  return found;
}

/**
 * Checks all installer artifacts inside `bundleDir` against `maxMb` (default 25 MB).
 */
export function checkBundleSize(bundleDir, maxMb = DEFAULT_MAX_MB) {
  if (!Number.isFinite(maxMb) || maxMb <= 0) {
    throw new Error(`--max-mb must be a positive number (got ${String(maxMb)})`);
  }
  if (!fs.existsSync(bundleDir) || !fs.statSync(bundleDir).isDirectory()) {
    throw new Error(`Bundle directory does not exist or is not a directory: ${bundleDir}`);
  }

  const artifacts = collectInstallerArtifacts(bundleDir).sort((a, b) =>
    a.relativePath.localeCompare(b.relativePath),
  );
  if (artifacts.length === 0) {
    throw new Error(
      `No installer artifacts (.msi, .exe, .dmg, .AppImage, .deb) found under ${bundleDir}`,
    );
  }

  const maxBytes = maxMb * 1024 * 1024;
  const results = artifacts.map((item) => ({
    ...item,
    sizeMb: item.sizeBytes / (1024 * 1024),
    exceeds: item.sizeBytes > maxBytes,
  }));

  return {
    maxMb,
    maxBytes,
    results,
    passed: results.every((item) => !item.exceeds),
  };
}

function parseArgs(argv) {
  let bundleDir = null;
  let maxMb = DEFAULT_MAX_MB;

  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === '--max-mb') {
      const next = argv[i + 1];
      if (!next) {
        throw new Error('--max-mb requires a numeric argument');
      }
      maxMb = Number(next);
      i += 1;
    } else if (arg.startsWith('--max-mb=')) {
      maxMb = Number(arg.slice('--max-mb='.length));
    } else if (arg.startsWith('-')) {
      throw new Error(`Unknown flag: ${arg}`);
    } else if (!bundleDir) {
      bundleDir = arg;
    } else {
      throw new Error(`Unexpected positional argument: ${arg}`);
    }
  }

  if (!bundleDir) {
    throw new Error('Usage: node scripts/check-bundle-size.mjs <bundle_dir> [--max-mb 25]');
  }
  if (!Number.isFinite(maxMb) || maxMb <= 0) {
    throw new Error(`--max-mb must be a positive number (got ${String(maxMb)})`);
  }

  return { bundleDir, maxMb };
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

function main() {
  let parsed;
  try {
    parsed = parseArgs(process.argv.slice(2));
  } catch (err) {
    console.error(`[FAIL] ${err instanceof Error ? err.message : String(err)}`);
    process.exit(1);
  }

  const resolvedDir = path.resolve(parsed.bundleDir);
  let report;
  try {
    report = checkBundleSize(resolvedDir, parsed.maxMb);
  } catch (err) {
    console.error(`[FAIL] ${err instanceof Error ? err.message : String(err)}`);
    process.exit(1);
  }

  for (const item of report.results) {
    const tag = item.exceeds ? 'FAIL' : 'OK';
    console.log(
      `[${tag}] ${item.relativePath}: ${item.sizeMb.toFixed(2)} MB (${item.sizeBytes} bytes; limit ${report.maxMb.toFixed(2)} MB)`,
    );
  }

  if (!report.passed) {
    console.error(
      `[FAIL] One or more installer artifacts exceed the ${report.maxMb} MB (${report.maxBytes} bytes) bundle size limit`,
    );
    process.exit(1);
  }

  console.log(
    `[PASS] Checked ${report.results.length} installer artifact(s) under ${resolvedDir} (all <= ${report.maxMb} MB)`,
  );
}

if (isMainModule()) {
  main();
}
