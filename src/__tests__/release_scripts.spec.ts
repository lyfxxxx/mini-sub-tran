import { afterEach, describe, expect, it } from 'vitest';
import { spawnSync } from 'node:child_process';
import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const VERIFY_MANIFEST_SCRIPT = path.join(REPO_ROOT, 'scripts', 'verify-manifest.mjs');
const CHECK_BUNDLE_SIZE_SCRIPT = path.join(REPO_ROOT, 'scripts', 'check-bundle-size.mjs');
const EXAMPLE_MANIFEST_PATH = path.join(REPO_ROOT, 'assets', 'manifest.example.json');

interface ManifestAsset {
  id: string;
  kind: 'ffmpeg' | 'whisper_cli' | 'whisper_model';
  platform: string;
  arch: string;
  backend: string;
  url: string;
  sha256: string;
  size_bytes: number;
}

interface ManifestDocument {
  version: string;
  assets: ManifestAsset[];
}

const tempDirs: string[] = [];

function createTempDir(prefix: string): string {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), prefix));
  tempDirs.push(dir);
  return dir;
}

function createSparseFile(filePath: string, sizeBytes: number): void {
  fs.mkdirSync(path.dirname(filePath), { recursive: true });
  const fd = fs.openSync(filePath, 'w');
  try {
    fs.ftruncateSync(fd, sizeBytes);
  } finally {
    fs.closeSync(fd);
  }
}

function runNodeScript(scriptPath: string, args: string[]) {
  return spawnSync(process.execPath, [scriptPath, ...args], {
    cwd: REPO_ROOT,
    encoding: 'utf8',
  });
}

function sha256Hex(content: Buffer | string): string {
  return crypto.createHash('sha256').update(content).digest('hex');
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  }
});

describe('release gates: verify-manifest.mjs and check-bundle-size.mjs', () => {
  it('verify-manifest accepts valid assets/manifest.example.json covering all required targets', () => {
    const res = runNodeScript(VERIFY_MANIFEST_SCRIPT, [EXAMPLE_MANIFEST_PATH]);
    expect(res.status, `stderr: ${res.stderr}\nstdout: ${res.stdout}`).toBe(0);

    const parsed = JSON.parse(fs.readFileSync(EXAMPLE_MANIFEST_PATH, 'utf8')) as ManifestDocument;
    expect(parsed.version.length).toBeGreaterThan(0);

    const whisperTargets = new Set(
      parsed.assets
        .filter((a) => a.kind === 'whisper_cli')
        .map((a) => `${a.platform}-${a.arch}-${a.backend}`),
    );
    for (const required of [
      'darwin-arm64-metal',
      'darwin-x64-cpu',
      'windows-x64-vulkan',
      'windows-x64-cpu',
      'linux-x64-vulkan',
      'linux-x64-cpu',
    ]) {
      expect(whisperTargets.has(required), `missing whisper_cli target ${required}`).toBe(true);
    }

    const ffmpegTargets = new Set(
      parsed.assets
        .filter((a) => a.kind === 'ffmpeg')
        .map((a) => `${a.platform}-${a.arch}-${a.backend}`),
    );
    for (const target of [
      'darwin-arm64-static',
      'darwin-x64-static',
      'windows-x64-static',
      'linux-x64-static',
    ]) {
      expect(ffmpegTargets.has(target), `missing ffmpeg target ${target}`).toBe(true);
    }

    expect(
      parsed.assets.some(
        (a) => a.kind === 'whisper_model' && a.url.startsWith('https://huggingface.co/'),
      ),
    ).toBe(true);
  });

  it('verify-manifest rejects missing required target, missing ffmpeg platform, duplicate id, trailing-slash url, bad flags, or invalid sha256', () => {
    const base = JSON.parse(fs.readFileSync(EXAMPLE_MANIFEST_PATH, 'utf8')) as ManifestDocument;
    const dir = createTempDir('manifest-invalid-');

    const missingLinuxCpu: ManifestDocument = {
      ...base,
      assets: base.assets.filter(
        (a) => !(a.kind === 'whisper_cli' && a.platform === 'linux' && a.arch === 'x64' && a.backend === 'cpu'),
      ),
    };
    const missingTargetPath = path.join(dir, 'missing-target.json');
    fs.writeFileSync(missingTargetPath, JSON.stringify(missingLinuxCpu, null, 2));
    const missingTargetRes = runNodeScript(VERIFY_MANIFEST_SCRIPT, [missingTargetPath]);
    expect(missingTargetRes.status).toBe(1);
    expect(missingTargetRes.stderr).toMatch(/linux-x64-cpu/);

    const badShaManifest: ManifestDocument = {
      ...base,
      assets: base.assets.map((a, idx) => (idx === 0 ? { ...a, sha256: 'a'.repeat(63) } : a)),
    };
    const badShaPath = path.join(dir, 'bad-sha.json');
    fs.writeFileSync(badShaPath, JSON.stringify(badShaManifest, null, 2));
    const badShaRes = runNodeScript(VERIFY_MANIFEST_SCRIPT, [badShaPath]);
    expect(badShaRes.status).toBe(1);
    expect(badShaRes.stderr).toMatch(/sha256/i);

    const missingFfmpegWin: ManifestDocument = {
      ...base,
      assets: base.assets.filter((a) => !(a.kind === 'ffmpeg' && a.platform === 'windows')),
    };
    const missingFfmpegPath = path.join(dir, 'missing-ffmpeg.json');
    fs.writeFileSync(missingFfmpegPath, JSON.stringify(missingFfmpegWin, null, 2));
    const missingFfmpegRes = runNodeScript(VERIFY_MANIFEST_SCRIPT, [missingFfmpegPath]);
    expect(missingFfmpegRes.status).toBe(1);
    expect(missingFfmpegRes.stderr).toMatch(/ffmpeg.*windows-x64-static/i);

    const missingFfmpegDarwinX64: ManifestDocument = {
      ...base,
      assets: base.assets.filter(
        (a) => !(a.kind === 'ffmpeg' && a.platform === 'darwin' && a.arch === 'x64'),
      ),
    };
    const missingDarwinX64Path = path.join(dir, 'missing-ffmpeg-darwin-x64.json');
    fs.writeFileSync(missingDarwinX64Path, JSON.stringify(missingFfmpegDarwinX64, null, 2));
    const missingDarwinX64Res = runNodeScript(VERIFY_MANIFEST_SCRIPT, [missingDarwinX64Path]);
    expect(missingDarwinX64Res.status).toBe(1);
    expect(missingDarwinX64Res.stderr).toMatch(/darwin-x64-static/i);

    const duplicateId: ManifestDocument = {
      ...base,
      assets: base.assets.map((a, idx) => (idx === 1 ? { ...a, id: base.assets[0].id } : a)),
    };
    const duplicateIdPath = path.join(dir, 'dup-id.json');
    fs.writeFileSync(duplicateIdPath, JSON.stringify(duplicateId, null, 2));
    const duplicateIdRes = runNodeScript(VERIFY_MANIFEST_SCRIPT, [duplicateIdPath]);
    expect(duplicateIdRes.status).toBe(1);
    expect(duplicateIdRes.stderr).toMatch(/Duplicate asset id/i);

    const trailingSlashUrl: ManifestDocument = {
      ...base,
      assets: base.assets.map((a, idx) =>
        idx === 0
          ? { ...a, url: 'https://github.com/mini-sub-tran/mini-sub-tran/releases/download/assets-v1/' }
          : a,
      ),
    };
    const trailingSlashPath = path.join(dir, 'trailing-slash.json');
    fs.writeFileSync(trailingSlashPath, JSON.stringify(trailingSlashUrl, null, 2));
    const trailingSlashRes = runNodeScript(VERIFY_MANIFEST_SCRIPT, [trailingSlashPath]);
    expect(trailingSlashRes.status).toBe(1);
    expect(trailingSlashRes.stderr).toMatch(/basename|malformed/i);

    const badFlagRes = runNodeScript(VERIFY_MANIFEST_SCRIPT, [
      EXAMPLE_MANIFEST_PATH,
      '--check-files',
      '-x',
    ]);
    expect(badFlagRes.status).toBe(1);
    expect(badFlagRes.stderr).toMatch(/--check-files requires a directory/i);
  });

  it('verify-manifest --check-files verifies file presence, byte size, and sha256 checksums', () => {
    const dir = createTempDir('manifest-files-');
    const filesDir = path.join(dir, 'files');
    fs.mkdirSync(filesDir, { recursive: true });

    const specs: Array<{
      id: string;
      kind: ManifestAsset['kind'];
      platform: string;
      arch: string;
      backend: string;
      url: string;
      filename: string;
    }> = [
      {
        id: 'whisper-darwin-arm64-metal',
        kind: 'whisper_cli',
        platform: 'darwin',
        arch: 'arm64',
        backend: 'metal',
        url: 'https://github.com/mini-sub-tran/mini-sub-tran/releases/download/v1/whisper-darwin-arm64-metal.tar.gz',
        filename: 'whisper-darwin-arm64-metal.tar.gz',
      },
      {
        id: 'whisper-darwin-x64-cpu',
        kind: 'whisper_cli',
        platform: 'darwin',
        arch: 'x64',
        backend: 'cpu',
        url: 'https://github.com/mini-sub-tran/mini-sub-tran/releases/download/v1/whisper-darwin-x64-cpu.tar.gz',
        filename: 'whisper-darwin-x64-cpu.tar.gz',
      },
      {
        id: 'whisper-windows-x64-vulkan',
        kind: 'whisper_cli',
        platform: 'windows',
        arch: 'x64',
        backend: 'vulkan',
        url: 'https://github.com/mini-sub-tran/mini-sub-tran/releases/download/v1/whisper-windows-x64-vulkan.zip',
        filename: 'whisper-windows-x64-vulkan.zip',
      },
      {
        id: 'whisper-windows-x64-cpu',
        kind: 'whisper_cli',
        platform: 'windows',
        arch: 'x64',
        backend: 'cpu',
        url: 'https://github.com/mini-sub-tran/mini-sub-tran/releases/download/v1/whisper-windows-x64-cpu.zip',
        filename: 'whisper-windows-x64-cpu.zip',
      },
      {
        id: 'whisper-linux-x64-vulkan',
        kind: 'whisper_cli',
        platform: 'linux',
        arch: 'x64',
        backend: 'vulkan',
        url: 'https://github.com/mini-sub-tran/mini-sub-tran/releases/download/v1/whisper-linux-x64-vulkan.tar.gz',
        filename: 'whisper-linux-x64-vulkan.tar.gz',
      },
      {
        id: 'whisper-linux-x64-cpu',
        kind: 'whisper_cli',
        platform: 'linux',
        arch: 'x64',
        backend: 'cpu',
        url: 'https://github.com/mini-sub-tran/mini-sub-tran/releases/download/v1/whisper-linux-x64-cpu.tar.gz',
        filename: 'whisper-linux-x64-cpu.tar.gz',
      },
      {
        id: 'ffmpeg-darwin-arm64-static',
        kind: 'ffmpeg',
        platform: 'darwin',
        arch: 'arm64',
        backend: 'static',
        url: 'https://github.com/mini-sub-tran/mini-sub-tran/releases/download/v1/ffmpeg-darwin-arm64-static.tar.gz',
        filename: 'ffmpeg-darwin-arm64-static.tar.gz',
      },
      {
        id: 'ffmpeg-darwin-x64-static',
        kind: 'ffmpeg',
        platform: 'darwin',
        arch: 'x64',
        backend: 'static',
        url: 'https://github.com/mini-sub-tran/mini-sub-tran/releases/download/v1/ffmpeg-darwin-x64-static.tar.gz',
        filename: 'ffmpeg-darwin-x64-static.tar.gz',
      },
      {
        id: 'ffmpeg-windows-x64-static',
        kind: 'ffmpeg',
        platform: 'windows',
        arch: 'x64',
        backend: 'static',
        url: 'https://github.com/mini-sub-tran/mini-sub-tran/releases/download/v1/ffmpeg-windows-x64-static.zip',
        filename: 'ffmpeg-windows-x64-static.zip',
      },
      {
        id: 'ffmpeg-linux-x64-static',
        kind: 'ffmpeg',
        platform: 'linux',
        arch: 'x64',
        backend: 'static',
        url: 'https://github.com/mini-sub-tran/mini-sub-tran/releases/download/v1/ffmpeg-linux-x64-static.tar.gz',
        filename: 'ffmpeg-linux-x64-static.tar.gz',
      },
      {
        id: 'ggml-base-q5_1',
        kind: 'whisper_model',
        platform: 'all',
        arch: 'all',
        backend: 'all',
        url: 'https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base-q5_1.bin',
        filename: 'ggml-base-q5_1.bin',
      },
    ];

    const assets: ManifestAsset[] = specs.map((spec) => {
      const payload = Buffer.from(`payload-for-${spec.id}`, 'utf8');
      fs.writeFileSync(path.join(filesDir, spec.filename), payload);
      return {
        id: spec.id,
        kind: spec.kind,
        platform: spec.platform,
        arch: spec.arch,
        backend: spec.backend,
        url: spec.url,
        sha256: sha256Hex(payload),
        size_bytes: payload.byteLength,
      };
    });

    const manifestPath = path.join(dir, 'manifest.json');
    fs.writeFileSync(manifestPath, JSON.stringify({ version: '1.0.0', assets }, null, 2));

    const okRes = runNodeScript(VERIFY_MANIFEST_SCRIPT, [manifestPath, '--check-files', filesDir]);
    expect(okRes.status, `stderr: ${okRes.stderr}\nstdout: ${okRes.stdout}`).toBe(0);

    // Mutate one byte while keeping exact size_bytes -> sha256 mismatch must fail
    const targetFile = path.join(filesDir, 'whisper-linux-x64-cpu.tar.gz');
    const tampered = Buffer.from(fs.readFileSync(targetFile));
    tampered[0] = tampered[0] ^ 0xff;
    fs.writeFileSync(targetFile, tampered);

    const mismatchRes = runNodeScript(VERIFY_MANIFEST_SCRIPT, [
      manifestPath,
      '--check-files',
      filesDir,
    ]);
    expect(mismatchRes.status).toBe(1);
    expect(mismatchRes.stderr).toMatch(/sha256|checksum|mismatch/i);
  });

  it('verify-manifest resolveAssetUrl matches Rust China mirror rewriting rules', () => {
    const scriptUrl = pathToFileURL(VERIFY_MANIFEST_SCRIPT).href;
    const probe = `
      import assert from 'node:assert/strict';
      import { resolveAssetUrl } from ${JSON.stringify(scriptUrl)};

      const gh = 'https://github.com/org/repo/releases/download/v1/ffmpeg.zip';
      const ghObj = 'https://objects.githubusercontent.com/github-production-release-asset/123/ffmpeg.zip';
      const hf = 'https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base-q5_0.bin';

      assert.equal(resolveAssetUrl(gh, null), gh);
      assert.equal(resolveAssetUrl(hf, undefined), hf);
      assert.equal(
        resolveAssetUrl(gh, { githubMirrorPrefix: 'https://ghproxy.example/' }),
        'https://ghproxy.example/' + gh,
      );
      assert.equal(
        resolveAssetUrl(ghObj, { githubMirrorPrefix: 'https://ghproxy.example' }),
        'https://ghproxy.example/' + ghObj,
      );
      assert.equal(
        resolveAssetUrl(hf, { hfMirrorBase: 'https://hf-mirror.com/' }),
        'https://hf-mirror.com/ggerganov/whisper.cpp/resolve/main/ggml-base-q5_0.bin',
      );
      assert.equal(
        resolveAssetUrl('https://huggingface.co.evil.com/model.bin', { hfMirrorBase: 'https://hf-mirror.com' }),
        'https://huggingface.co.evil.com/model.bin',
      );
      assert.equal(
        resolveAssetUrl('https://github.com.evil.com/org/repo', { githubMirrorPrefix: 'https://ghproxy.example/' }),
        'https://github.com.evil.com/org/repo',
      );
    `;
    const res = spawnSync(process.execPath, ['--input-type=module', '-e', probe], {
      cwd: REPO_ROOT,
      encoding: 'utf8',
    });
    expect(res.status, `stderr: ${res.stderr}\nstdout: ${res.stdout}`).toBe(0);
  });

  it('check-bundle-size enforces max-mb limit across msi/exe/dmg/AppImage/deb and rejects invalid inputs', () => {
    const overDir = createTempDir('bundle-over-');
    createSparseFile(path.join(overDir, 'msi', 'mini-sub-tran_0.1.0_x64_en-US.msi'), 26 * 1024 * 1024);

    const overRes = runNodeScript(CHECK_BUNDLE_SIZE_SCRIPT, [overDir, '--max-mb', '25']);
    expect(overRes.status).toBe(1);
    expect(overRes.stderr).toMatch(/exceed/i);

    const overUnixDir = createTempDir('bundle-over-unix-');
    createSparseFile(path.join(overUnixDir, 'appimage', 'mini-sub-tran_0.1.0_amd64.AppImage'), 27 * 1024 * 1024);
    const overAppImageRes = runNodeScript(CHECK_BUNDLE_SIZE_SCRIPT, [overUnixDir, '--max-mb', '25']);
    expect(overAppImageRes.status).toBe(1);
    expect(overAppImageRes.stderr).toMatch(/exceed/i);

    const okDir = createTempDir('bundle-ok-');
    createSparseFile(path.join(okDir, 'msi', 'mini-sub-tran_0.1.0_x64_en-US.msi'), 12 * 1024 * 1024);
    createSparseFile(path.join(okDir, 'nsis', 'mini-sub-tran_0.1.0_x64-setup.exe'), 14 * 1024 * 1024);
    createSparseFile(path.join(okDir, 'dmg', 'mini-sub-tran_0.1.0_aarch64.dmg'), 13 * 1024 * 1024);
    createSparseFile(path.join(okDir, 'appimage', 'mini-sub-tran_0.1.0_amd64.AppImage'), 15 * 1024 * 1024);
    createSparseFile(path.join(okDir, 'deb', 'mini-sub-tran_0.1.0_amd64.deb'), 11 * 1024 * 1024);
    // Helper files (.sig / .json) larger than max-mb must be ignored
    createSparseFile(path.join(okDir, 'msi', 'mini-sub-tran.msi.sig'), 40 * 1024 * 1024);
    fs.writeFileSync(path.join(okDir, 'latest.json'), '{"version":"0.1.0"}');

    const okRes = runNodeScript(CHECK_BUNDLE_SIZE_SCRIPT, [okDir, '--max-mb', '25']);
    expect(okRes.status, `stderr: ${okRes.stderr}\nstdout: ${okRes.stdout}`).toBe(0);
    expect(okRes.stdout).toContain('.AppImage');
    expect(okRes.stdout).toContain('.dmg');

    // Empty directory (zero installers) must fail
    const emptyDir = createTempDir('bundle-empty-');
    const emptyRes = runNodeScript(CHECK_BUNDLE_SIZE_SCRIPT, [emptyDir, '--max-mb', '25']);
    expect(emptyRes.status).toBe(1);
    expect(emptyRes.stderr).toMatch(/No installer artifacts/i);

    // Invalid --max-mb values must fail cleanly
    for (const badMax of ['0', '-5', 'abc']) {
      const badMaxRes = runNodeScript(CHECK_BUNDLE_SIZE_SCRIPT, [okDir, '--max-mb', badMax]);
      expect(badMaxRes.status).toBe(1);
      expect(badMaxRes.stderr).toMatch(/--max-mb must be a positive number/i);
    }
  });
});
