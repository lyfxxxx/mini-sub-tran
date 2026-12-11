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

const REQUIRED_MOTION_CSS = `
:root {
  --dur-smooth: 300ms;
  --dur-ambient: 1400ms;
  --ease-in-out-std: cubic-bezier(0.4, 0, 0.2, 1);
  --ease-spring-snappy: cubic-bezier(0.22, 1.12, 0.36, 1);
  --ease-spring-soft: cubic-bezier(0.22, 1.18, 0.36, 1);
  --ease-spring-pop: cubic-bezier(0.34, 1.56, 0.64, 1);
  --scale-press: 0.97;
}

@supports (transition-timing-function: linear(0, 1)) {
  :root {
    --ease-spring-snappy: linear(0, 0.5, 1.01, 1);
  }
}
`;

const REQUIRED_MAIN_TS = `import { createApp } from 'vue';
import '@/styles/theme.css';
import '@/styles/motion.css';

createApp({}).mount('#app');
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
    writeFixtureFile(dir, 'src/styles/motion.css', REQUIRED_MOTION_CSS);
    writeFixtureFile(dir, 'src/main.ts', REQUIRED_MAIN_TS);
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
    writeFixtureFile(dir, 'src/styles/motion.css', REQUIRED_MOTION_CSS);
    writeFixtureFile(dir, 'src/main.ts', REQUIRED_MAIN_TS);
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
    writeFixtureFile(okDir, 'src/styles/motion.css', REQUIRED_MOTION_CSS);
    writeFixtureFile(okDir, 'src/main.ts', REQUIRED_MAIN_TS);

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

  it('enforces M-Q1 motion tokens, linear() @supports block, and main.ts import', async () => {
    const runUiStandardsCheck = await loadRunUiStandardsCheck();

    const mq1Messages = (result: UiCheckResult) =>
      result.violations.filter((v) => v.rule === 'M-Q1').map((v) => v.message);

    // 1) Missing src/styles/motion.css entirely.
    const noMotion = createTempDir('motion-gate-missing-');
    writeFixtureFile(noMotion, 'src/styles/theme.css', REQUIRED_THEME_CSS);
    writeFixtureFile(noMotion, 'src/main.ts', REQUIRED_MAIN_TS);
    const noMotionResult = runUiStandardsCheck(noMotion);
    expect(noMotionResult.ok).toBe(false);
    expect(mq1Messages(noMotionResult)).toEqual(
      expect.arrayContaining([expect.stringContaining('src/styles/motion.css')]),
    );

    // 2) motion.css exists but omits the incremental tokens.
    const partialTokens = createTempDir('motion-gate-tokens-');
    writeFixtureFile(partialTokens, 'src/styles/theme.css', REQUIRED_THEME_CSS);
    writeFixtureFile(partialTokens, 'src/main.ts', REQUIRED_MAIN_TS);
    writeFixtureFile(
      partialTokens,
      'src/styles/motion.css',
      ':root {\n  --dur-smooth: 300ms;\n}\n',
    );
    const partialResult = runUiStandardsCheck(partialTokens);
    expect(partialResult.ok).toBe(false);
    const partialMessages = mq1Messages(partialResult).join('\n');
    for (const token of [
      '--dur-ambient',
      '--ease-in-out-std',
      '--ease-spring-snappy',
      '--ease-spring-soft',
      '--ease-spring-pop',
      '--scale-press',
    ]) {
      expect(partialMessages).toContain(token);
    }

    // 3) All tokens present but the @supports linear(0, 1) progressive block is missing.
    const noSupports = createTempDir('motion-gate-supports-');
    writeFixtureFile(noSupports, 'src/styles/theme.css', REQUIRED_THEME_CSS);
    writeFixtureFile(noSupports, 'src/main.ts', REQUIRED_MAIN_TS);
    writeFixtureFile(
      noSupports,
      'src/styles/motion.css',
      REQUIRED_MOTION_CSS.replace(
        /@supports \(transition-timing-function: linear\(0, 1\)\)[\s\S]*\n}\n?$/,
        '',
      ),
    );
    const noSupportsResult = runUiStandardsCheck(noSupports);
    expect(noSupportsResult.ok).toBe(false);
    expect(mq1Messages(noSupportsResult).join('\n')).toContain('@supports');

    // 4) motion.css complete but src/main.ts never imports it.
    const noImport = createTempDir('motion-gate-import-');
    writeFixtureFile(noImport, 'src/styles/theme.css', REQUIRED_THEME_CSS);
    writeFixtureFile(noImport, 'src/styles/motion.css', REQUIRED_MOTION_CSS);
    writeFixtureFile(noImport, 'src/main.ts', "import '@/styles/theme.css';\n");
    const noImportResult = runUiStandardsCheck(noImport);
    expect(noImportResult.ok).toBe(false);
    expect(mq1Messages(noImportResult).join('\n')).toContain('src/main.ts');

    // 5) Fully compliant motion layer passes.
    const compliant = createTempDir('motion-gate-pass-');
    writeFixtureFile(compliant, 'src/styles/theme.css', REQUIRED_THEME_CSS);
    writeFixtureFile(compliant, 'src/styles/motion.css', REQUIRED_MOTION_CSS);
    writeFixtureFile(compliant, 'src/main.ts', REQUIRED_MAIN_TS);
    const compliantResult = runUiStandardsCheck(compliant);
    expect(compliantResult.violations).toEqual([]);
    expect(compliantResult.ok).toBe(true);
  });
});
