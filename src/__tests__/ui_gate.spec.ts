import { afterEach, describe, expect, it } from 'vitest';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

interface UiViolation {
  rule: string;
  file: string;
  line: number;
  message: string;
}

interface UiCheckResult {
  ok: boolean;
  violations: UiViolation[];
}

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const SCRIPT_PATH = path.join(REPO_ROOT, 'scripts', 'check-ui-standards.mjs');

const tempDirs: string[] = [];

function createTempDir(prefix: string): string {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), prefix));
  tempDirs.push(dir);
  return dir;
}

function writeFixtureFile(rootDir: string, relPath: string, content: string): void {
  const fullPath = path.join(rootDir, ...relPath.split('/'));
  fs.mkdirSync(path.dirname(fullPath), { recursive: true });
  fs.writeFileSync(fullPath, content, 'utf8');
}

const REQUIRED_THEME_CSS = `
:root {
  --bg-app: #ffffff;
  --bg-sidebar: #f5f5f7;
  --bg-surface: #ffffff;
  --bg-surface-muted: #f2f2f7;
  --bg-input: #f9f9fb;
  --bg-hover: rgba(0, 0, 0, 0.04);
  --active-bg: rgba(0, 122, 255, 0.11);
  --active-fg: #0066d6;
  --accent-text: #0066d6;
  --border-hairline: rgba(0, 0, 0, 0.08);
  --border-soft: rgba(0, 0, 0, 0.05);
  --shadow-tab: 0 1px 3px rgba(0, 0, 0, 0.10);
}

@media (prefers-reduced-motion: reduce) {
  *, *::before, *::after {
    animation-duration: 0.01ms !important;
    transition-duration: 0.01ms !important;
  }
}
`;

async function loadRunUiStandardsCheck(): Promise<(rootDir: string) => UiCheckResult> {
  const mod = (await import(pathToFileURL(SCRIPT_PATH).href)) as {
    runUiStandardsCheck: (rootDir: string) => UiCheckResult;
  };
  return mod.runUiStandardsCheck;
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  }
});

describe('G3-UI static source gate (scripts/check-ui-standards.mjs)', () => {
  it('detects UI-Q1 through UI-Q6 violations accurately', async () => {
    const runUiStandardsCheck = await loadRunUiStandardsCheck();
    const dir = createTempDir('ui-gate-fail-');

    writeFixtureFile(dir, 'src/styles/theme.css', ':root {\n  --bg-app: #ffffff;\n}\n');
    writeFixtureFile(
      dir,
      'src/styles/extra.css',
      '.tiny { @apply text-[9px]; transition: all 150ms ease; }\n',
    );
    writeFixtureFile(
      dir,
      'src/components/BadCard.vue',
      `<template>
  <div class="text-[10px] transition-all uppercase tracking-wider">
    <span class="text-[11.5px]">sub</span>
  </div>
</template>
`,
    );
    writeFixtureFile(
      dir,
      'src/components/SidebarNav.vue',
      `<template>
  <button :style="{ backgroundColor: 'var(--accent)' }">Nav</button>
</template>
`,
    );
    writeFixtureFile(
      dir,
      'src/views/TabsSample.vue',
      `<template>
  <button role="tab" :style="{ backgroundColor: 'var(--accent)' }">Tab</button>
</template>
`,
    );
    writeFixtureFile(
      dir,
      'src/components/PipelineStepList.vue',
      `<template>
  <span>{{ node.kind }}</span>
</template>
`,
    );
    writeFixtureFile(
      dir,
      'src/views/WorkflowPresetsView.vue',
      `<template>
  <span>{{ node.kind }}</span>
</template>
`,
    );
    writeFixtureFile(
      dir,
      'src/locales/zh-CN.json',
      JSON.stringify({ models: { hint: '模拟模式可留空' } }, null, 2),
    );
    writeFixtureFile(
      dir,
      'src/locales/en-US.json',
      JSON.stringify({ models: { hint: 'Optional in mock mode' } }, null, 2),
    );

    const result = runUiStandardsCheck(dir);
    expect(result.ok).toBe(false);

    const rules = new Set(result.violations.map((v) => v.rule));
    expect(rules.has('UI-Q1')).toBe(true);
    expect(rules.has('UI-Q2')).toBe(true);
    expect(rules.has('UI-Q3')).toBe(true);
    expect(rules.has('UI-Q4')).toBe(true);
    expect(rules.has('UI-Q5')).toBe(true);
    expect(rules.has('UI-Q6')).toBe(true);

    expect(
      result.violations.filter((v) => v.rule === 'UI-Q5').map((v) => v.file),
    ).toEqual(expect.arrayContaining(['src/components/SidebarNav.vue', 'src/views/TabsSample.vue']));
    expect(
      result.violations.filter((v) => v.rule === 'UI-Q6').map((v) => v.file),
    ).toEqual(
      expect.arrayContaining([
        'src/components/PipelineStepList.vue',
        'src/views/WorkflowPresetsView.vue',
        'src/locales/zh-CN.json',
        'src/locales/en-US.json',
      ]),
    );
  });

  it('passes compliant theme.css, valid font sizes, and ui-gate-allow hex-uppercase exemptions', async () => {
    const runUiStandardsCheck = await loadRunUiStandardsCheck();
    const dir = createTempDir('ui-gate-pass-');

    writeFixtureFile(dir, 'src/styles/theme.css', REQUIRED_THEME_CSS);
    writeFixtureFile(
      dir,
      'src/components/SidebarNav.vue',
      `<template>
  <button class="btn-accent">New Task</button>
  <button class="bg-active-bg text-active-fg text-[13px] transition-[background-color,color]">Presets</button>
</template>
<script setup lang="ts">
const label = 'uppercase helper in script should not trigger template rule';
</script>
`,
    );
    writeFixtureFile(
      dir,
      'src/views/SettingsView.vue',
      `<template>
  <div class="text-[12px] text-[13px] transition-[width]">
    <input class="font-mono uppercase" /> <!-- ui-gate-allow: hex-uppercase -->
    <!-- ui-gate-allow: hex-uppercase -->
    <input class="font-mono uppercase" />
    <button role="tab" class="bg-surface shadow-tab">Light</button>
  </div>
</template>
`,
    );
    writeFixtureFile(
      dir,
      'src/components/PipelineStepList.vue',
      `<template>
  <span>{{ stepLabel }}</span>
</template>
<script setup lang="ts">
const isAsr = (node: { kind: string }) => node.kind === 'asr';
</script>
`,
    );
    writeFixtureFile(
      dir,
      'src/views/WorkflowPresetsView.vue',
      `<template>
  <span>{{ translateKind(node.kind) }}</span>
</template>
`,
    );
    writeFixtureFile(
      dir,
      'src/locales/zh-CN.json',
      JSON.stringify({ models: { hint: '留空跳过校验' } }, null, 2),
    );

    const result = runUiStandardsCheck(dir);
    expect(result.violations).toEqual([]);
    expect(result.ok).toBe(true);
  });

  it('normalizes Windows backslash root paths and returned file paths consistently', async () => {
    const runUiStandardsCheck = await loadRunUiStandardsCheck();
    const dir = createTempDir('ui-gate-win-');

    writeFixtureFile(dir, 'src/styles/theme.css', REQUIRED_THEME_CSS);
    writeFixtureFile(
      dir,
      'src/components/SidebarNav.vue',
      `<template>
  <button :style="{ backgroundColor: 'var(--accent)' }">Nav</button>
</template>
`,
    );

    const backslashRoot = dir.replace(/\//g, '\\');
    const result = runUiStandardsCheck(backslashRoot);
    expect(result.ok).toBe(false);
    expect(result.violations).toHaveLength(1);
    expect(result.violations[0]).toMatchObject({
      rule: 'UI-Q5',
      file: 'src/components/SidebarNav.vue',
      line: 2,
    });
    expect(result.violations[0].file).not.toContain('\\');
  });

  it('CLI exits 0 on compliant directory and 1 on violations', () => {
    const okDir = createTempDir('ui-gate-cli-ok-');
    writeFixtureFile(okDir, 'src/styles/theme.css', REQUIRED_THEME_CSS);

    const okRes = spawnSync(process.execPath, [SCRIPT_PATH, okDir], {
      cwd: REPO_ROOT,
      encoding: 'utf8',
    });
    expect(okRes.status, `stderr: ${okRes.stderr}\nstdout: ${okRes.stdout}`).toBe(0);

    const badDir = createTempDir('ui-gate-cli-bad-');
    writeFixtureFile(badDir, 'src/styles/theme.css', ':root {}\n');
    const badRes = spawnSync(process.execPath, [SCRIPT_PATH, badDir], {
      cwd: REPO_ROOT,
      encoding: 'utf8',
    });
    expect(badRes.status).toBe(1);
    expect(badRes.stdout + badRes.stderr).toContain('UI-Q4');
  });
});
