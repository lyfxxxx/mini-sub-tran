import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const REQUIRED_THEME_TOKENS = [
  '--bg-app',
  '--bg-sidebar',
  '--bg-surface',
  '--bg-surface-muted',
  '--bg-input',
  '--bg-hover',
  '--active-bg',
  '--active-fg',
  '--accent-text',
  '--border-hairline',
  '--border-soft',
  '--shadow-tab',
];

const REQUIRED_MOTION_TOKENS = [
  '--dur-smooth',
  '--dur-ambient',
  '--ease-in-out-std',
  '--ease-spring-snappy',
  '--ease-spring-soft',
  '--ease-spring-pop',
  '--scale-press',
];

const LINEAR_SUPPORTS_RE =
  /@supports\s*\(\s*transition-timing-function\s*:\s*linear\(\s*0(?:\.0+)?\s*,\s*1(?:\.0+)?\s*\)\s*\)/;
const MOTION_IMPORT_RE = /(?:import|@import)\s*\(?\s*['"][^'"]*styles\/motion\.css['"]/;

const TEXT_ARBITRARY_SIZE_RE = /(?:^|[\s"'`:])text-\[(\d+(?:\.\d+)?)(px|rem)\]/g;
const TRANSITION_ALL_CLASS_RE = /(?:^|[\s"'`:])transition-all(?=$|[\s"'`;,])/;
const TRANSITION_ALL_CSS_RE = /\btransition\s*:\s*all\b/i;
const UPPERCASE_CLASS_RE = /(?:^|[\s"'`:])uppercase(?=$|[\s"'`])/;
const TRACKING_WIDE_CLASS_RE = /(?:^|[\s"'`:])tracking-wide(?:r|st)?(?=$|[\s"'`])/;
const HEX_ALLOW_COMMENT = '<!-- ui-gate-allow: hex-uppercase -->';
const ROLE_TAB_RE = /\brole\s*=\s*["']tab["']/;
const ACCENT_BG_STYLE_RE =
  /backgroundColor\s*:\s*['"]var\(--accent\)['"]|background-color\s*:\s*var\(--accent\)/;
const NODE_KIND_MUSTACHE_RE = /\{\{\s*node\.kind\s*\}\}/;
const MOCK_MODE_RE = /模拟模式|mock mode/i;

function toPosixRelative(rootDir, fullPath) {
  return path.relative(rootDir, fullPath).replace(/\\/g, '/');
}

function collectFiles(dir, out = []) {
  if (!fs.existsSync(dir)) {
    return out;
  }
  const entries = fs.readdirSync(dir, { withFileTypes: true });
  for (const entry of entries) {
    if (entry.name === 'node_modules' || entry.name === 'dist' || entry.name === '.git') {
      continue;
    }
    const fullPath = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      collectFiles(fullPath, out);
    } else if (entry.isFile()) {
      out.push(fullPath);
    }
  }
  return out;
}

function getTemplateLineSet(lines) {
  const templateLines = new Set();
  let depth = 0;
  let inTemplate = false;

  for (let idx = 0; idx < lines.length; idx += 1) {
    const line = lines[idx];
    const openMatches = line.match(/<template\b[^>]*>/g) ?? [];
    const closeMatches = line.match(/<\/template>/g) ?? [];

    if (!inTemplate && openMatches.length > 0) {
      inTemplate = true;
    }

    if (inTemplate) {
      templateLines.add(idx + 1);
    }

    depth += openMatches.length;
    depth -= closeMatches.length;

    if (inTemplate && depth <= 0) {
      inTemplate = false;
      depth = 0;
    }
  }

  return templateLines;
}

function checkFontSizeAndTransition(relPath, lines, violations) {
  for (let idx = 0; idx < lines.length; idx += 1) {
    const lineNum = idx + 1;
    const line = lines[idx];

    TEXT_ARBITRARY_SIZE_RE.lastIndex = 0;
    let match = TEXT_ARBITRARY_SIZE_RE.exec(line);
    while (match !== null) {
      const value = Number(match[1]);
      const unit = match[2];
      const pxValue = unit === 'rem' ? value * 16 : value;
      if (Number.isFinite(pxValue) && pxValue < 12) {
        const classToken = match[0].replace(/^[\s"'`:]+/, '');
        violations.push({
          rule: 'UI-Q1',
          file: relPath,
          line: lineNum,
          message: `Forbidden font size < 12px (${classToken})`,
        });
      }
      match = TEXT_ARBITRARY_SIZE_RE.exec(line);
    }

    if (TRANSITION_ALL_CLASS_RE.test(line) || TRANSITION_ALL_CSS_RE.test(line)) {
      violations.push({
        rule: 'UI-Q2',
        file: relPath,
        line: lineNum,
        message: 'Forbidden transition-all / transition: all; use explicit transition properties',
      });
    }
  }
}

function checkVueTemplateRules(relPath, lines, templateLines, violations) {
  let hasRoleTab = false;
  for (const lineNum of templateLines) {
    if (ROLE_TAB_RE.test(lines[lineNum - 1])) {
      hasRoleTab = true;
      break;
    }
  }

  const isSidebarNav = relPath === 'src/components/SidebarNav.vue';
  const isNodeKindRestricted =
    relPath === 'src/components/PipelineStepList.vue' ||
    relPath === 'src/views/WorkflowPresetsView.vue';

  for (const lineNum of templateLines) {
    const line = lines[lineNum - 1];
    const prevLine = lineNum > 1 ? lines[lineNum - 2] : '';

    // UI-Q3: disallow uppercase & tracking-wide* unless explicitly allowed for hex input
    const isHexAllowed =
      line.includes(HEX_ALLOW_COMMENT) || prevLine.includes(HEX_ALLOW_COMMENT);
    if (!isHexAllowed) {
      const withoutComments = line.replace(/<!--[\s\S]*?-->/g, '');
      if (
        UPPERCASE_CLASS_RE.test(withoutComments) ||
        TRACKING_WIDE_CLASS_RE.test(withoutComments)
      ) {
        violations.push({
          rule: 'UI-Q3',
          file: relPath,
          line: lineNum,
          message:
            'Forbidden uppercase or tracking-wide* class in template (use Sentence case or explicit hex-uppercase allow comment)',
        });
      }
    }

    // UI-Q5: disallow solid var(--accent) background fill on SidebarNav and role="tab" templates
    if ((isSidebarNav || hasRoleTab) && ACCENT_BG_STYLE_RE.test(line)) {
      violations.push({
        rule: 'UI-Q5',
        file: relPath,
        line: lineNum,
        message:
          "Forbidden backgroundColor: 'var(--accent)' active fill in SidebarNav or role=\"tab\" template",
      });
    }

    // UI-Q6 (template): disallow raw {{ node.kind }}
    if (isNodeKindRestricted && NODE_KIND_MUSTACHE_RE.test(line)) {
      violations.push({
        rule: 'UI-Q6',
        file: relPath,
        line: lineNum,
        message: 'Forbidden raw {{ node.kind }} enum exposure in template',
      });
    }
  }
}

function checkThemeCss(resolvedRoot, violations) {
  const themeRelPath = 'src/styles/theme.css';
  const themeFullPath = path.join(resolvedRoot, 'src', 'styles', 'theme.css');
  if (!fs.existsSync(themeFullPath) || !fs.statSync(themeFullPath).isFile()) {
    violations.push({
      rule: 'UI-Q4',
      file: themeRelPath,
      line: 1,
      message: 'Missing src/styles/theme.css',
    });
    return;
  }

  const content = fs.readFileSync(themeFullPath, 'utf8');
  if (!/@media\s*\(\s*prefers-reduced-motion\s*:\s*reduce\s*\)/.test(content)) {
    violations.push({
      rule: 'UI-Q4',
      file: themeRelPath,
      line: 1,
      message: 'Missing @media (prefers-reduced-motion: reduce) in src/styles/theme.css',
    });
  }

  for (const token of REQUIRED_THEME_TOKENS) {
    const tokenRe = new RegExp(`${token}\\s*:`);
    if (!tokenRe.test(content)) {
      violations.push({
        rule: 'UI-Q4',
        file: themeRelPath,
        line: 1,
        message: `Missing required CSS token ${token} in src/styles/theme.css`,
      });
    }
  }
}

function checkMotionCss(resolvedRoot, violations) {
  const motionRelPath = 'src/styles/motion.css';
  const motionFullPath = path.join(resolvedRoot, 'src', 'styles', 'motion.css');

  if (!fs.existsSync(motionFullPath) || !fs.statSync(motionFullPath).isFile()) {
    violations.push({
      rule: 'M-Q1',
      file: motionRelPath,
      line: 1,
      message: 'Missing src/styles/motion.css (physical linear() spring layer)',
    });
  } else {
    const content = fs.readFileSync(motionFullPath, 'utf8');

    for (const token of REQUIRED_MOTION_TOKENS) {
      const tokenRe = new RegExp(`${token}\\s*:`);
      if (!tokenRe.test(content)) {
        violations.push({
          rule: 'M-Q1',
          file: motionRelPath,
          line: 1,
          message: `Missing required motion token ${token} in src/styles/motion.css`,
        });
      }
    }

    if (!LINEAR_SUPPORTS_RE.test(content)) {
      violations.push({
        rule: 'M-Q1',
        file: motionRelPath,
        line: 1,
        message:
          'Missing @supports (transition-timing-function: linear(0, 1)) progressive spring block',
      });
    }
  }

  const mainRelPath = 'src/main.ts';
  const mainFullPath = path.join(resolvedRoot, 'src', 'main.ts');
  if (!fs.existsSync(mainFullPath) || !MOTION_IMPORT_RE.test(fs.readFileSync(mainFullPath, 'utf8'))) {
    violations.push({
      rule: 'M-Q1',
      file: mainRelPath,
      line: 1,
      message: 'src/main.ts must import @/styles/motion.css after @/styles/theme.css',
    });
  }
}

function normalizeRootDir(rootDir) {
  const raw = String(rootDir ?? process.cwd());
  const direct = path.resolve(raw);
  if (fs.existsSync(direct) || !raw.includes('\\')) {
    return direct;
  }
  const slashCandidate = path.resolve(raw.replace(/\\/g, '/'));
  return fs.existsSync(slashCandidate) ? slashCandidate : direct;
}

/**
 * Runs G3-UI static source checks (`UI-Q1` through `UI-Q6`) under `rootDir`.
 */
export function runUiStandardsCheck(rootDir = process.cwd()) {
  const resolvedRoot = normalizeRootDir(rootDir);
  const violations = [];

  checkThemeCss(resolvedRoot, violations);
  checkMotionCss(resolvedRoot, violations);

  const srcDir = path.join(resolvedRoot, 'src');
  const allSrcFiles = collectFiles(srcDir)
    .map((fullPath) => ({
      fullPath,
      relPath: toPosixRelative(resolvedRoot, fullPath),
    }))
    .sort((a, b) => a.relPath.localeCompare(b.relPath));

  for (const { fullPath, relPath } of allSrcFiles) {
    const ext = path.extname(relPath).toLowerCase();
    if (ext === '.vue' || ext === '.css') {
      const content = fs.readFileSync(fullPath, 'utf8');
      const lines = content.split(/\r?\n/);
      checkFontSizeAndTransition(relPath, lines, violations);

      if (ext === '.vue') {
        const templateLines = getTemplateLineSet(lines);
        checkVueTemplateRules(relPath, lines, templateLines, violations);
      }
    } else if (/^src\/locales\/[^/]+\.json$/i.test(relPath)) {
      const content = fs.readFileSync(fullPath, 'utf8');
      const lines = content.split(/\r?\n/);
      for (let idx = 0; idx < lines.length; idx += 1) {
        if (MOCK_MODE_RE.test(lines[idx])) {
          violations.push({
            rule: 'UI-Q6',
            file: relPath,
            line: idx + 1,
            message: 'Forbidden dev/test phrasing (模拟模式 / mock mode) in locale file',
          });
        }
      }
    }
  }

  return {
    ok: violations.length === 0,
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

function main() {
  const targetDir = process.argv[2] ? path.resolve(process.argv[2]) : process.cwd();
  const result = runUiStandardsCheck(targetDir);

  if (!result.ok) {
    for (const v of result.violations) {
      console.error(`[FAIL] ${v.rule} ${v.file}:${v.line} - ${v.message}`);
    }
    console.error(`[FAIL] G3-UI static check found ${result.violations.length} violation(s)`);
    process.exit(1);
  }

  console.log('[PASS] G3-UI static UI standards check passed');
}

if (isMainModule()) {
  main();
}
