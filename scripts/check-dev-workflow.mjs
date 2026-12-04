import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const BRANCH_PATTERN = /^(feat|fix|refactor|docs|chore|test|ci)\/[a-z0-9._-]+$/;
const FORBIDDEN_BRANCHES = new Set(['main', 'master', 'HEAD', '']);
const SOURCE_DIR_PREFIX_RE = /^(?:src|crates|src-tauri|scripts)\//;
const DATE_DOC_RE = /^\d{4}-\d{2}-\d{2}-.+\.md$/;
const INLINE_CSS_VAR_DEF_RE = /--[a-z][a-z0-9-]*\s*:/i;
const VALID_TIERS = new Set(['L1', 'L2', 'L3']);

function runGit(cwd, args, { trim = true } = {}) {
  try {
    const out = execFileSync('git', args, {
      cwd,
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'pipe'],
    });
    return trim ? out.trim() : out;
  } catch {
    return '';
  }
}

function normalizeGitPath(rawPath, rootDir) {
  if (!rawPath) {
    return '';
  }
  const slashPath = rawPath.trim().replace(/\\/g, '/');
  const resolved = path.isAbsolute(slashPath) || /^[A-Za-z]:\//.test(slashPath)
    ? path.posix.normalize(slashPath)
    : path.resolve(rootDir, slashPath).replace(/\\/g, '/');
  const trimmed = resolved.replace(/\/+$/, '');
  return process.platform === 'win32' ? trimmed.toLowerCase() : trimmed;
}

function collectChangedFiles(rootDir) {
  const files = new Set();

  const statusOutput = runGit(rootDir, ['status', '--porcelain'], { trim: false });
  if (statusOutput) {
    for (const line of statusOutput.split(/\r?\n/)) {
      if (!line.trim() || line.length < 4) continue;
      const entry = line.slice(3).trim();
      const arrowIdx = entry.indexOf(' -> ');
      const target = arrowIdx >= 0 ? entry.slice(arrowIdx + 4) : entry;
      files.add(target.replace(/^"|"$/g, '').replace(/\\/g, '/'));
    }
  }

  for (const base of ['main', 'master', 'origin/main']) {
    const diffOutput = runGit(rootDir, ['diff', '--name-only', `${base}...HEAD`]);
    if (diffOutput) {
      for (const f of diffOutput.split(/\r?\n/)) {
        if (f.trim()) {
          files.add(f.trim().replace(/\\/g, '/'));
        }
      }
      break;
    }
  }

  return Array.from(files);
}

function hasDatedMarkdown(dirPath) {
  if (!fs.existsSync(dirPath) || !fs.statSync(dirPath).isDirectory()) {
    return false;
  }
  return fs
    .readdirSync(dirPath, { withFileTypes: true })
    .some((entry) => entry.isFile() && DATE_DOC_RE.test(entry.name));
}

function checkAgentsProgressiveDisclosure(rootDir, violations) {
  const agentsPath = path.join(rootDir, 'AGENTS.md');
  if (!fs.existsSync(agentsPath) || !fs.statSync(agentsPath).isFile()) {
    violations.push({
      rule: 'WF-Q4',
      file: 'AGENTS.md',
      line: 1,
      message: 'AGENTS.md is missing at repository root',
    });
    return;
  }

  const content = fs.readFileSync(agentsPath, 'utf8');
  const trimmedTrailing = content.replace(/\r?\n$/, '');
  const lines = trimmedTrailing.length === 0 ? [] : trimmedTrailing.split(/\r?\n/);

  if (lines.length === 0) {
    violations.push({
      rule: 'WF-Q4',
      file: 'AGENTS.md',
      line: 1,
      message: 'AGENTS.md must not be empty',
    });
    return;
  }

  if (lines.length > 40) {
    violations.push({
      rule: 'WF-Q4',
      file: 'AGENTS.md',
      line: 41,
      message: `AGENTS.md exceeds 40 lines (${lines.length} lines); keep progressive-disclosure index <= 40 lines`,
    });
  }

  if (!content.includes('docs/ui-design-system.md')) {
    violations.push({
      rule: 'WF-Q4',
      file: 'AGENTS.md',
      line: 1,
      message: 'AGENTS.md must index docs/ui-design-system.md',
    });
  }

  if (!content.includes('docs/development-workflow.md')) {
    violations.push({
      rule: 'WF-Q4',
      file: 'AGENTS.md',
      line: 1,
      message: 'AGENTS.md must index docs/development-workflow.md',
    });
  }

  for (let idx = 0; idx < lines.length; idx += 1) {
    const line = lines[idx];
    if (INLINE_CSS_VAR_DEF_RE.test(line)) {
      violations.push({
        rule: 'WF-Q4',
        file: 'AGENTS.md',
        line: idx + 1,
        message: 'AGENTS.md must not inline CSS token definitions; link to docs/ui-design-system.md instead',
      });
    }
    if (line.includes('```')) {
      violations.push({
        rule: 'WF-Q4',
        file: 'AGENTS.md',
        line: idx + 1,
        message: 'AGENTS.md must not contain fenced code blocks; keep it as a concise index',
      });
    }
  }
}

/**
 * Runs G3-WF development workflow checks (`WF-Q1` through `WF-Q4`).
 * In CI (`CI=true` / `GITHUB_ACTIONS=true`), skips `WF-Q1..WF-Q3` and enforces `WF-Q4`.
 * Locally, `WF-Q1` and `WF-Q4` are always enforced; `WF-Q2` (worktree) and `WF-Q3` (L3 specs/plans)
 * are opt-in via `requireWorktree` / `--require-worktree` and `tier: 'L3'` / `--tier=L3`.
 */
export function runDevWorkflowCheck(options = {}) {
  const rootDir = path.resolve(options.rootDir ?? process.cwd());
  const isCi =
    typeof options.isCi === 'boolean'
      ? options.isCi
      : process.env.CI === 'true' ||
        process.env.CI === '1' ||
        process.env.GITHUB_ACTIONS === 'true';

  const requireWorktree =
    typeof options.requireWorktree === 'boolean'
      ? options.requireWorktree
      : process.env.WORKFLOW_REQUIRE_WORKTREE === '1' ||
        process.env.WORKFLOW_REQUIRE_WORKTREE === 'true';

  const rawTier =
    typeof options.tier === 'string'
      ? options.tier
      : (process.env.WORKFLOW_TIER ?? 'L1');
  const tier = rawTier.trim().toUpperCase() || 'L1';
  if (!VALID_TIERS.has(tier)) {
    throw new Error(`Invalid workflow tier "${rawTier}". Expected one of: L1, L2, L3`);
  }

  const skipped = [];
  const violations = [];

  if (isCi) {
    skipped.push('WF-Q1', 'WF-Q2', 'WF-Q3');
  } else {
    // WF-Q1: non-main feature branch (always enforced locally)
    const branch =
      typeof options.branch === 'string'
        ? options.branch.trim()
        : runGit(rootDir, ['rev-parse', '--abbrev-ref', 'HEAD']);
    if (FORBIDDEN_BRANCHES.has(branch) || !BRANCH_PATTERN.test(branch)) {
      violations.push({
        rule: 'WF-Q1',
        file: '.git/HEAD',
        line: 1,
        message: `Branch "${branch || '(unknown)'}" must not be main/master/detached HEAD and must match ^(feat|fix|refactor|docs|chore|test|ci)/[a-z0-9._-]+$`,
      });
    }

    // WF-Q2: isolated git worktree (opt-in)
    if (requireWorktree) {
      const rawGitDir =
        typeof options.gitDir === 'string'
          ? options.gitDir
          : runGit(rootDir, ['rev-parse', '--git-dir']);
      const rawGitCommonDir =
        typeof options.gitCommonDir === 'string'
          ? options.gitCommonDir
          : runGit(rootDir, ['rev-parse', '--git-common-dir']);
      const dotGitPath = path.join(rootDir, '.git');
      const isWorktreeFile =
        typeof options.isWorktreeFile === 'boolean'
          ? options.isWorktreeFile
          : fs.existsSync(dotGitPath) && fs.statSync(dotGitPath).isFile();

      const normGitDir = normalizeGitPath(rawGitDir, rootDir);
      const normGitCommonDir = normalizeGitPath(rawGitCommonDir, rootDir);

      if (!normGitDir || !normGitCommonDir || normGitDir === normGitCommonDir || !isWorktreeFile) {
        violations.push({
          rule: 'WF-Q2',
          file: '.git',
          line: 1,
          message:
            'Opt-in worktree check failed: must run inside an isolated Git worktree (.git file pointing to .git/worktrees/*)',
        });
      }
    } else {
      skipped.push('WF-Q2');
    }

    // WF-Q3: Superpowers spec & plan required when touching source dirs in L3
    if (tier === 'L3') {
      const changedFiles = Array.isArray(options.changedFiles)
        ? options.changedFiles.map((f) => String(f).replace(/\\/g, '/'))
        : collectChangedFiles(rootDir);
      const touchesSource = changedFiles.some((f) => SOURCE_DIR_PREFIX_RE.test(f));

      if (touchesSource) {
        const specsOk = hasDatedMarkdown(path.join(rootDir, 'docs', 'superpowers', 'specs'));
        const plansOk = hasDatedMarkdown(path.join(rootDir, 'docs', 'superpowers', 'plans'));
        if (!specsOk || !plansOk) {
          violations.push({
            rule: 'WF-Q3',
            file: 'docs/superpowers',
            line: 1,
            message:
              'L3 source changes require dated Superpowers artifacts under docs/superpowers/specs/YYYY-MM-DD-*.md and docs/superpowers/plans/YYYY-MM-DD-*.md',
          });
        }
      }
    } else {
      skipped.push('WF-Q3');
    }
  }

  // WF-Q4: AGENTS.md progressive disclosure (always enforced in local & CI)
  checkAgentsProgressiveDisclosure(rootDir, violations);

  return {
    ok: violations.length === 0,
    tier,
    requireWorktree,
    skipped,
    violations,
  };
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

function parseCliArgs(argv) {
  let targetDir = process.cwd();
  let hasTargetDir = false;
  let requireWorktree;
  let tier;

  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === '--') {
      continue;
    }
    if (arg === '--require-worktree') {
      requireWorktree = true;
      continue;
    }
    if (arg.startsWith('--tier=')) {
      tier = arg.slice('--tier='.length);
      continue;
    }
    if (arg === '--tier') {
      if (i + 1 >= argv.length) {
        throw new Error('Missing value for --tier. Expected one of: L1, L2, L3');
      }
      tier = argv[i + 1];
      i += 1;
      continue;
    }
    if (arg.startsWith('-')) {
      throw new Error(`Unknown option "${arg}". Supported options: --tier=<L1|L2|L3>, --require-worktree`);
    }
    if (!hasTargetDir) {
      targetDir = path.resolve(arg);
      hasTargetDir = true;
    }
  }

  return { targetDir, requireWorktree, tier };
}

function main() {
  let parsed;
  let result;
  try {
    parsed = parseCliArgs(process.argv.slice(2));
    result = runDevWorkflowCheck({
      rootDir: parsed.targetDir,
      requireWorktree: parsed.requireWorktree,
      tier: parsed.tier,
    });
  } catch (err) {
    console.error(`[ERROR] ${err instanceof Error ? err.message : String(err)}`);
    process.exit(2);
  }

  if (result.skipped.includes('WF-Q1')) {
    console.log(
      `[SKIP] CI environment detected; skipped local checks: ${result.skipped.join(', ')}`,
    );
  } else if (result.skipped.length > 0) {
    console.log(
      `[INFO] Progressive workflow (tier=${result.tier}, requireWorktree=${result.requireWorktree}); skipped opt-in checks: ${result.skipped.join(', ')}`,
    );
  }

  if (!result.ok) {
    for (const v of result.violations) {
      console.error(`[FAIL] ${v.rule} ${v.file}:${v.line} - ${v.message}`);
    }
    console.error(`[FAIL] G3-WF workflow check found ${result.violations.length} violation(s)`);
    process.exit(1);
  }

  console.log(
    `[PASS] G3-WF development workflow check passed (tier=${result.tier}, requireWorktree=${result.requireWorktree})`,
  );
}

if (isMainModule()) {
  main();
}
