import { afterEach, describe, expect, it } from 'vitest';
import { execFileSync, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

interface WorkflowViolation {
  rule: string;
  file: string;
  line: number;
  message: string;
}

interface WorkflowCheckOptions {
  rootDir?: string;
  isCi?: boolean;
  branch?: string;
  gitDir?: string;
  gitCommonDir?: string;
  isWorktreeFile?: boolean;
  changedFiles?: string[];
}

interface WorkflowCheckResult {
  ok: boolean;
  skipped: string[];
  violations: WorkflowViolation[];
}

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const SCRIPT_PATH = path.join(REPO_ROOT, 'scripts', 'check-dev-workflow.mjs');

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

const COMPLIANT_AGENTS_MD = `# mini-sub-tran Agent Index

- UI standards & tokens: \`docs/ui-design-system.md\`
- Development workflow & worktree gates: \`docs/development-workflow.md\`
- Verification scripts: \`scripts/verify.ps1\`, \`scripts/verify.sh\`
`;

function createValidSpecAndPlan(rootDir: string): void {
  writeFixtureFile(rootDir, 'docs/superpowers/specs/2026-12-03-ui-redesign-design.md', '# Spec\n');
  writeFixtureFile(rootDir, 'docs/superpowers/plans/2026-12-03-ui-redesign.md', '# Plan\n');
}

async function loadRunDevWorkflowCheck(): Promise<
  (options?: WorkflowCheckOptions) => WorkflowCheckResult
> {
  const mod = (await import(pathToFileURL(SCRIPT_PATH).href)) as {
    runDevWorkflowCheck: (options?: WorkflowCheckOptions) => WorkflowCheckResult;
  };
  return mod.runDevWorkflowCheck;
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  }
});

describe('G3-WF dev workflow gate (scripts/check-dev-workflow.mjs)', () => {
  it('blocks main/master/invalid branches (WF-Q1) and non-worktree main repo (WF-Q2) in local mode', async () => {
    const runDevWorkflowCheck = await loadRunDevWorkflowCheck();
    const dir = createTempDir('wf-gate-local-main-');
    writeFixtureFile(dir, 'AGENTS.md', COMPLIANT_AGENTS_MD);
    createValidSpecAndPlan(dir);

    const res = runDevWorkflowCheck({
      rootDir: dir,
      isCi: false,
      branch: 'main',
      gitDir: path.join(dir, '.git'),
      gitCommonDir: path.join(dir, '.git'),
      isWorktreeFile: false,
      changedFiles: [],
    });

    expect(res.ok).toBe(false);
    expect(res.skipped).toEqual([]);
    const rules = new Set(res.violations.map((v) => v.rule));
    expect(rules.has('WF-Q1')).toBe(true);
    expect(rules.has('WF-Q2')).toBe(true);

    const badBranchRes = runDevWorkflowCheck({
      rootDir: dir,
      isCi: false,
      branch: 'random-branch',
      gitDir: path.join(dir, '.git', 'worktrees', 'x'),
      gitCommonDir: path.join(dir, '.git'),
      isWorktreeFile: true,
      changedFiles: [],
    });
    expect(badBranchRes.ok).toBe(false);
    expect(badBranchRes.violations.map((v) => v.rule)).toEqual(['WF-Q1']);
  });

  it('requires Superpowers spec & plan (WF-Q3) when source files change in local mode', async () => {
    const runDevWorkflowCheck = await loadRunDevWorkflowCheck();
    const dir = createTempDir('wf-gate-no-spec-');
    writeFixtureFile(dir, 'AGENTS.md', COMPLIANT_AGENTS_MD);

    const res = runDevWorkflowCheck({
      rootDir: dir,
      isCi: false,
      branch: 'feat/ui-redesign',
      gitDir: 'D:/repo/.git/worktrees/feat-ui-redesign',
      gitCommonDir: 'D:/repo/.git',
      isWorktreeFile: true,
      changedFiles: ['src\\App.vue'],
    });

    expect(res.ok).toBe(false);
    expect(res.violations.map((v) => v.rule)).toEqual(['WF-Q3']);

    // Docs-only changes without source changes do not trigger WF-Q3
    const docsOnly = runDevWorkflowCheck({
      rootDir: dir,
      isCi: false,
      branch: 'docs/update-readme',
      gitDir: 'D:/repo/.git/worktrees/docs',
      gitCommonDir: 'D:/repo/.git',
      isWorktreeFile: true,
      changedFiles: ['README.md'],
    });
    expect(docsOnly.ok).toBe(true);
  });

  it('enforces AGENTS.md progressive disclosure (WF-Q4) in both local and CI modes', async () => {
    const runDevWorkflowCheck = await loadRunDevWorkflowCheck();

    // Missing AGENTS.md
    const missingDir = createTempDir('wf-gate-missing-agents-');
    createValidSpecAndPlan(missingDir);
    const missingCi = runDevWorkflowCheck({
      rootDir: missingDir,
      isCi: true,
      branch: 'main',
    });
    expect(missingCi.ok).toBe(false);
    expect(missingCi.skipped).toEqual(['WF-Q1', 'WF-Q2', 'WF-Q3']);
    expect(missingCi.violations.map((v) => v.rule)).toContain('WF-Q4');

    // Over 40 lines
    const bloatedDir = createTempDir('wf-gate-bloated-agents-');
    const lines41 = [
      '# Index',
      '- docs/ui-design-system.md',
      '- docs/development-workflow.md',
      ...Array.from({ length: 38 }, (_, i) => `- line ${i + 4}`),
    ].join('\n');
    writeFixtureFile(bloatedDir, 'AGENTS.md', lines41);
    const bloatedCi = runDevWorkflowCheck({
      rootDir: bloatedDir,
      isCi: true,
    });
    expect(bloatedCi.ok).toBe(false);
    expect(bloatedCi.violations.map((v) => v.rule)).toContain('WF-Q4');

    // Inline CSS variable definition or fenced code block
    const inlineDir = createTempDir('wf-gate-inline-agents-');
    writeFixtureFile(
      inlineDir,
      'AGENTS.md',
      `# Index
- docs/ui-design-system.md
- docs/development-workflow.md
--bg-app: #ffffff
\`\`\`css
.x {}
\`\`\`
`,
    );
    const inlineLocal = runDevWorkflowCheck({
      rootDir: inlineDir,
      isCi: false,
      branch: 'feat/ui-redesign',
      gitDir: 'D:/repo/.git/worktrees/feat-ui-redesign',
      gitCommonDir: 'D:/repo/.git',
      isWorktreeFile: true,
      changedFiles: [],
    });
    expect(inlineLocal.ok).toBe(false);
    expect(inlineLocal.violations.map((v) => v.rule)).toContain('WF-Q4');
  });

  it('passes in valid local worktree with feat/ui-redesign, spec/plan, and concise AGENTS.md', async () => {
    const runDevWorkflowCheck = await loadRunDevWorkflowCheck();
    const dir = createTempDir('wf-gate-valid-local-');
    writeFixtureFile(dir, 'AGENTS.md', COMPLIANT_AGENTS_MD);
    createValidSpecAndPlan(dir);

    const res = runDevWorkflowCheck({
      rootDir: dir,
      isCi: false,
      branch: 'feat/ui-redesign',
      gitDir: 'D:\\repo\\.git\\worktrees\\feat-ui-redesign',
      gitCommonDir: 'D:/repo/.git',
      isWorktreeFile: true,
      changedFiles: ['src/styles/theme.css'],
    });

    expect(res.violations).toEqual([]);
    expect(res.skipped).toEqual([]);
    expect(res.ok).toBe(true);
  });

  it('skips WF-Q1..WF-Q3 in CI mode while enforcing WF-Q4', async () => {
    const runDevWorkflowCheck = await loadRunDevWorkflowCheck();
    const dir = createTempDir('wf-gate-ci-pass-');
    writeFixtureFile(dir, 'AGENTS.md', COMPLIANT_AGENTS_MD);

    const res = runDevWorkflowCheck({
      rootDir: dir,
      isCi: true,
      branch: 'main',
      gitDir: path.join(dir, '.git'),
      gitCommonDir: path.join(dir, '.git'),
      isWorktreeFile: false,
      changedFiles: ['src/App.vue'],
    });

    expect(res.ok).toBe(true);
    expect(res.violations).toEqual([]);
    expect(res.skipped).toEqual(['WF-Q1', 'WF-Q2', 'WF-Q3']);
  });

  it('CLI respects CI=true env var and checks current directory', () => {
    const dir = createTempDir('wf-gate-cli-ci-');
    writeFixtureFile(dir, 'AGENTS.md', COMPLIANT_AGENTS_MD);

    const res = spawnSync(process.execPath, [SCRIPT_PATH], {
      cwd: dir,
      env: { ...process.env, CI: 'true' },
      encoding: 'utf8',
    });
    expect(res.status, `stderr: ${res.stderr}\nstdout: ${res.stdout}`).toBe(0);
    expect(res.stdout).toContain('WF-Q1');
  });

  it('detects unstaged first-line git status --porcelain changes ( M src/...) for WF-Q3', async () => {
    const runDevWorkflowCheck = await loadRunDevWorkflowCheck();
    const baseDir = createTempDir('wf-gate-porcelain-');
    const mainRepo = path.join(baseDir, 'repo');
    const worktreeDir = path.join(baseDir, 'wt-feat');

    fs.mkdirSync(mainRepo, { recursive: true });
    const gitEnv = {
      ...process.env,
      GIT_AUTHOR_NAME: 'Test',
      GIT_AUTHOR_EMAIL: 'test@example.com',
      GIT_COMMITTER_NAME: 'Test',
      GIT_COMMITTER_EMAIL: 'test@example.com',
    };
    const git = (cwd: string, args: string[]) =>
      execFileSync('git', args, { cwd, env: gitEnv, encoding: 'utf8' });

    git(mainRepo, ['init', '-b', 'main']);
    writeFixtureFile(mainRepo, 'AGENTS.md', COMPLIANT_AGENTS_MD);
    writeFixtureFile(mainRepo, 'src/App.vue', '<template><div /></template>\n');
    git(mainRepo, ['add', 'AGENTS.md', 'src/App.vue']);
    git(mainRepo, ['commit', '-m', 'init']);
    git(mainRepo, ['worktree', 'add', '-b', 'feat/unstaged-src', worktreeDir]);

    // Unstaged modification on line 1 yields " M src/App.vue" (leading space in column 0)
    writeFixtureFile(worktreeDir, 'src/App.vue', '<template><main /></template>\n');
    const statusOut = git(worktreeDir, ['status', '--porcelain']);
    expect(statusOut.startsWith(' M src/App.vue')).toBe(true);

    const res = runDevWorkflowCheck({ rootDir: worktreeDir, isCi: false });
    expect(res.ok).toBe(false);
    expect(res.violations.map((v) => v.rule)).toEqual(['WF-Q3']);
  });
});
