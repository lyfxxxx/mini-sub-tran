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
  requireWorktree?: boolean;
  tier?: 'L1' | 'L2' | 'L3' | string;
}

interface WorkflowCheckResult {
  ok: boolean;
  tier: string;
  requireWorktree: boolean;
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
- Progressive dev workflow & gates: \`docs/development-workflow.md\`
- Verification scripts: \`scripts/verify.ps1\`, \`scripts/verify.sh\`
`;

function createValidSpecAndPlan(rootDir: string): void {
  writeFixtureFile(rootDir, 'docs/superpowers/specs/2026-12-03-ui-redesign-design.md', '# Spec\n');
  writeFixtureFile(rootDir, 'docs/superpowers/plans/2026-12-03-ui-redesign.md', '# Plan\n');
}

function createCleanCliEnv(overrides: Record<string, string> = {}): NodeJS.ProcessEnv {
  const env: NodeJS.ProcessEnv = { ...process.env };
  delete env.CI;
  delete env.GITHUB_ACTIONS;
  delete env.WORKFLOW_TIER;
  delete env.WORKFLOW_REQUIRE_WORKTREE;
  return { ...env, ...overrides };
}

function initGitRepoWithBranch(baseDir: string, branchName: string): { mainRepo: string; gitEnv: NodeJS.ProcessEnv } {
  const mainRepo = path.join(baseDir, 'repo');
  fs.mkdirSync(mainRepo, { recursive: true });
  const gitEnv: NodeJS.ProcessEnv = {
    ...process.env,
    GIT_AUTHOR_NAME: 'Test',
    GIT_AUTHOR_EMAIL: 'test@example.com',
    GIT_COMMITTER_NAME: 'Test',
    GIT_COMMITTER_EMAIL: 'test@example.com',
  };
  const git = (args: string[]) =>
    execFileSync('git', args, { cwd: mainRepo, env: gitEnv, encoding: 'utf8' });

  git(['init', '-b', 'main']);
  writeFixtureFile(mainRepo, 'AGENTS.md', COMPLIANT_AGENTS_MD);
  writeFixtureFile(mainRepo, 'src/App.vue', '<template><div /></template>\n');
  git(['add', 'AGENTS.md', 'src/App.vue']);
  git(['commit', '-m', 'init']);
  if (branchName !== 'main') {
    git(['switch', '-c', branchName]);
  }
  return { mainRepo, gitEnv };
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

describe('G3-WF progressive dev workflow gate (scripts/check-dev-workflow.mjs)', () => {
  it('enforces WF-Q1 and skips WF-Q2/WF-Q3 by default in local L1/L2 mode', async () => {
    const runDevWorkflowCheck = await loadRunDevWorkflowCheck();
    const dir = createTempDir('wf-gate-default-');
    writeFixtureFile(dir, 'AGENTS.md', COMPLIANT_AGENTS_MD);

    // Blocks main branch even without worktree requirement
    const mainRes = runDevWorkflowCheck({
      rootDir: dir,
      isCi: false,
      branch: 'main',
      gitDir: path.join(dir, '.git'),
      gitCommonDir: path.join(dir, '.git'),
      isWorktreeFile: false,
      changedFiles: ['src/App.vue'],
    });
    expect(mainRes.ok).toBe(false);
    expect(mainRes.tier).toBe('L1');
    expect(mainRes.requireWorktree).toBe(false);
    expect(mainRes.skipped).toEqual(['WF-Q2', 'WF-Q3']);
    expect(mainRes.violations.map((v) => v.rule)).toEqual(['WF-Q1']);

    // Blocks invalid branch prefix
    const badBranchRes = runDevWorkflowCheck({
      rootDir: dir,
      isCi: false,
      branch: 'random-branch',
      changedFiles: [],
    });
    expect(badBranchRes.ok).toBe(false);
    expect(badBranchRes.violations.map((v) => v.rule)).toEqual(['WF-Q1']);

    // Passes on valid feature branch in standard non-worktree checkout without specs/plans
    const passL2Res = runDevWorkflowCheck({
      rootDir: dir,
      isCi: false,
      tier: 'L2',
      branch: 'feat/progressive-test',
      gitDir: path.join(dir, '.git'),
      gitCommonDir: path.join(dir, '.git'),
      isWorktreeFile: false,
      changedFiles: ['src/App.vue'],
    });
    expect(passL2Res.ok).toBe(true);
    expect(passL2Res.tier).toBe('L2');
    expect(passL2Res.skipped).toEqual(['WF-Q2', 'WF-Q3']);
    expect(passL2Res.violations).toEqual([]);
  });

  it('enforces WF-Q2 only when requireWorktree is true', async () => {
    const runDevWorkflowCheck = await loadRunDevWorkflowCheck();
    const dir = createTempDir('wf-gate-worktree-');
    writeFixtureFile(dir, 'AGENTS.md', COMPLIANT_AGENTS_MD);

    const nonWorktree = runDevWorkflowCheck({
      rootDir: dir,
      isCi: false,
      requireWorktree: true,
      branch: 'feat/wt-test',
      gitDir: path.join(dir, '.git'),
      gitCommonDir: path.join(dir, '.git'),
      isWorktreeFile: false,
      changedFiles: [],
    });
    expect(nonWorktree.ok).toBe(false);
    expect(nonWorktree.requireWorktree).toBe(true);
    expect(nonWorktree.skipped).toEqual(['WF-Q3']);
    expect(nonWorktree.violations.map((v) => v.rule)).toEqual(['WF-Q2']);

    const inWorktree = runDevWorkflowCheck({
      rootDir: dir,
      isCi: false,
      requireWorktree: true,
      branch: 'feat/wt-test',
      gitDir: 'D:\\repo\\.git\\worktrees\\feat-wt-test',
      gitCommonDir: 'D:/repo/.git',
      isWorktreeFile: true,
      changedFiles: [],
    });
    expect(inWorktree.ok).toBe(true);
    expect(inWorktree.violations).toEqual([]);
  });

  it('enforces WF-Q3 in L3 mode when source files change without specs/plans', async () => {
    const runDevWorkflowCheck = await loadRunDevWorkflowCheck();
    const dir = createTempDir('wf-gate-l3-');
    writeFixtureFile(dir, 'AGENTS.md', COMPLIANT_AGENTS_MD);

    const missingArtifacts = runDevWorkflowCheck({
      rootDir: dir,
      isCi: false,
      tier: 'L3',
      branch: 'feat/ui-redesign',
      changedFiles: ['src\\App.vue'],
    });
    expect(missingArtifacts.ok).toBe(false);
    expect(missingArtifacts.tier).toBe('L3');
    expect(missingArtifacts.skipped).toEqual(['WF-Q2']);
    expect(missingArtifacts.violations.map((v) => v.rule)).toEqual(['WF-Q3']);

    // Docs-only changes without source changes do not trigger WF-Q3 even in L3
    const docsOnly = runDevWorkflowCheck({
      rootDir: dir,
      isCi: false,
      tier: 'L3',
      branch: 'docs/update-readme',
      changedFiles: ['README.md'],
    });
    expect(docsOnly.ok).toBe(true);

    // Passes once dated spec & plan exist
    createValidSpecAndPlan(dir);
    const withArtifacts = runDevWorkflowCheck({
      rootDir: dir,
      isCi: false,
      tier: 'L3',
      branch: 'feat/ui-redesign',
      changedFiles: ['src/styles/theme.css'],
    });
    expect(withArtifacts.ok).toBe(true);
    expect(withArtifacts.violations).toEqual([]);
  });

  it('detects unstaged first-line git status --porcelain changes ( M src/...) for WF-Q3 in L3', async () => {
    const runDevWorkflowCheck = await loadRunDevWorkflowCheck();
    const baseDir = createTempDir('wf-gate-porcelain-');
    const { mainRepo, gitEnv } = initGitRepoWithBranch(baseDir, 'feat/unstaged-src');

    // Unstaged modification on line 1 yields " M src/App.vue" (leading space in column 0)
    writeFixtureFile(mainRepo, 'src/App.vue', '<template><main /></template>\n');
    const statusOut = execFileSync('git', ['status', '--porcelain'], {
      cwd: mainRepo,
      env: gitEnv,
      encoding: 'utf8',
    });
    expect(statusOut.startsWith(' M src/App.vue')).toBe(true);

    const l1Res = runDevWorkflowCheck({ rootDir: mainRepo, isCi: false, tier: 'L1' });
    expect(l1Res.ok).toBe(true);

    const l3Res = runDevWorkflowCheck({ rootDir: mainRepo, isCi: false, tier: 'L3' });
    expect(l3Res.ok).toBe(false);
    expect(l3Res.violations.map((v) => v.rule)).toEqual(['WF-Q3']);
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
      changedFiles: [],
    });
    expect(inlineLocal.ok).toBe(false);
    expect(inlineLocal.violations.map((v) => v.rule)).toContain('WF-Q4');
  });

  it('skips WF-Q1..WF-Q3 in CI mode even with L3 and requireWorktree while enforcing WF-Q4', async () => {
    const runDevWorkflowCheck = await loadRunDevWorkflowCheck();
    const dir = createTempDir('wf-gate-ci-pass-');
    writeFixtureFile(dir, 'AGENTS.md', COMPLIANT_AGENTS_MD);

    const res = runDevWorkflowCheck({
      rootDir: dir,
      isCi: true,
      tier: 'L3',
      requireWorktree: true,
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

  it('rejects invalid workflow tiers in API and CLI', async () => {
    const runDevWorkflowCheck = await loadRunDevWorkflowCheck();
    const dir = createTempDir('wf-gate-invalid-tier-');
    writeFixtureFile(dir, 'AGENTS.md', COMPLIANT_AGENTS_MD);

    expect(() =>
      runDevWorkflowCheck({ rootDir: dir, isCi: false, tier: 'L9', branch: 'feat/x' }),
    ).toThrow(/Invalid workflow tier/);

    const cliRes = spawnSync(process.execPath, [SCRIPT_PATH, '--tier=L9'], {
      cwd: dir,
      env: createCleanCliEnv(),
      encoding: 'utf8',
    });
    expect(cliRes.status).toBe(2);
    expect(cliRes.stderr).toContain('Invalid workflow tier');
  });

  it('CLI supports CI=true, --require-worktree / WORKFLOW_REQUIRE_WORKTREE, and --tier=L3 / WORKFLOW_TIER', () => {
    // 1. CI=true skips WF-Q1..WF-Q3
    const ciDir = createTempDir('wf-gate-cli-ci-');
    writeFixtureFile(ciDir, 'AGENTS.md', COMPLIANT_AGENTS_MD);
    const ciRes = spawnSync(process.execPath, [SCRIPT_PATH], {
      cwd: ciDir,
      env: createCleanCliEnv({ CI: 'true' }),
      encoding: 'utf8',
    });
    expect(ciRes.status, `stderr: ${ciRes.stderr}\nstdout: ${ciRes.stdout}`).toBe(0);
    expect(ciRes.stdout).toContain('WF-Q1');

    // 2. Real git repo on feature branch (non-worktree) with unstaged src change
    const repoBase = createTempDir('wf-gate-cli-repo-');
    const { mainRepo } = initGitRepoWithBranch(repoBase, 'feat/cli-check');
    writeFixtureFile(mainRepo, 'src/App.vue', '<template><main /></template>\n');

    // Default L1/L2 passes without worktree or specs/plans
    const defaultRes = spawnSync(process.execPath, [SCRIPT_PATH], {
      cwd: mainRepo,
      env: createCleanCliEnv(),
      encoding: 'utf8',
    });
    expect(defaultRes.status, `stderr: ${defaultRes.stderr}\nstdout: ${defaultRes.stdout}`).toBe(0);
    expect(defaultRes.stdout).toContain('WF-Q2, WF-Q3');

    // --require-worktree fails with WF-Q2
    const wtFlagRes = spawnSync(process.execPath, [SCRIPT_PATH, '--', '--require-worktree'], {
      cwd: mainRepo,
      env: createCleanCliEnv(),
      encoding: 'utf8',
    });
    expect(wtFlagRes.status).toBe(1);
    expect(wtFlagRes.stderr).toContain('WF-Q2');

    // WORKFLOW_REQUIRE_WORKTREE=1 fails with WF-Q2
    const wtEnvRes = spawnSync(process.execPath, [SCRIPT_PATH], {
      cwd: mainRepo,
      env: createCleanCliEnv({ WORKFLOW_REQUIRE_WORKTREE: '1' }),
      encoding: 'utf8',
    });
    expect(wtEnvRes.status).toBe(1);
    expect(wtEnvRes.stderr).toContain('WF-Q2');

    // --tier=L3 fails with WF-Q3
    const l3FlagRes = spawnSync(process.execPath, [SCRIPT_PATH, '--tier=L3'], {
      cwd: mainRepo,
      env: createCleanCliEnv(),
      encoding: 'utf8',
    });
    expect(l3FlagRes.status).toBe(1);
    expect(l3FlagRes.stderr).toContain('WF-Q3');

    // WORKFLOW_TIER=L3 fails with WF-Q3
    const l3EnvRes = spawnSync(process.execPath, [SCRIPT_PATH], {
      cwd: mainRepo,
      env: createCleanCliEnv({ WORKFLOW_TIER: 'L3' }),
      encoding: 'utf8',
    });
    expect(l3EnvRes.status).toBe(1);
    expect(l3EnvRes.stderr).toContain('WF-Q3');
  });
});
