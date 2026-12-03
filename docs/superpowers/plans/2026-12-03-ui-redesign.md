# mini-sub-tran UI 全面整改与可量化门禁体系 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 将 `mini-sub-tran` 前端完整重构为原生清透风（`native`）并关闭全部 18 项 UI 问题，同时定稿仓内 UI 规范与 Superpowers 开发流程文档，并在 `verify.{ps1,sh}`、Vitest 与 Playwright E2E 中接入可量化 UI 门禁（`G3-UI`）与本地开发流程门禁（`G3-WF`：强制新开 Worktree 与独立特性分支）。

**Architecture:** 采用「Token 驱动 + 极薄共享原语增量重构」路线：升级 `theme.css` / `tailwind.config.ts` / `useTheme.ts` 补齐语义分层与 WCAG AA `--accent-text` 派生；新增内嵌式 `WorkspaceHeader.vue`（保持各 View 独立 `mount()` 能力）与 `ToastBanner.vue`；最后将静态源码门禁 `scripts/check-ui-standards.mjs`（`pnpm check:ui`）与 E2E 运行时量化断言接入三端 CI 验证链路。

**Tech Stack:** Vue 3, TypeScript, Vite, Tailwind CSS 3.4, Pinia, `@tanstack/vue-virtual`, Lucide Vue Next, Vitest, Playwright, Node.js ESM (`scripts/*.mjs`).

**Spec:** [2026-12-03-ui-redesign-design.md](file:///d:/workspace/mini-sub-tran/docs/superpowers/specs/2026-12-03-ui-redesign-design.md)

## Global Constraints

- 前端技术栈固定为 Vue 3 + TypeScript + Vite + Tailwind CSS + Pinia + `@tanstack/vue-virtual`，不引入新第三方 UI 库。
- 零后端改动：严禁修改 `crates/core`、`src-tauri` 与 `src/bindings.ts`。
- Windows 下统一使用 `pnpm.cmd`（`pnpm.cmd check:ui`、`pnpm.cmd typecheck`、`pnpm.cmd test:unit`、`pnpm.cmd test:e2e`）。
- 浅色模式面色分层锁定为原版 macOS 清透分层：侧栏 `#F5F5F7`、主画布 `#FFFFFF`、卡片 `#FFFFFF`（`1px rgba(0,0,0,0.08)`）、输入框 `#F9F9FB`。
- 字号严格收敛为 3+1 档（`16px` / `14px` / `13px` / `12px`，`<h1>` 独立 `20px`），零 `text-[10px]` / `text-[11px]`，零 `uppercase tracking-wide*`（Hex 输入框单行显式豁免除外）。
- 零 `transition-all` / `transition: all`，必须声明 `@media (prefers-reduced-motion: reduce)`；WCAG AA 对比度 `>= 4.5:1`（`--accent-fg` 与 `--accent-text`）。
- 必须保持 5 条既有测试契约：`ACCENT_PRESETS` 6 色与 `--accent` 原值不变；`SidebarNav` 配置区在历史区之上且各 View 支持独立 `mount()`；保留 `style-template-select`、5 个导出按钮 `data-testid`、`task-cost-header`、`task-cache-hit-rate`；`TargetLanguageSelector` 选 `__custom__` 显框并 emit `''`；`SettingsView` 保留即时并发锁与 `save-settings-btn` `.btn-accent`；4 语言 JSON 键集 100% 对齐。
- `AGENTS.md` 必须坚持**渐进式披露（Progressive Disclosure）**：严格控制在 `<= 40` 行，只做「任务场景 → 具体文档路径」的按需索引，严禁内联 Token、字号表或门禁细则。
- **Pre-Flight（执行 Task 1 前强制步骤）**：执行本计划前，必须先调用 `superpowers:using-git-worktrees` 新开独立 Git Worktree 与特性分支（如 `feat/ui-redesign`），严禁在主仓 `main` 分支直接修改任何代码。

## Review Focus

1. 亮色/极浅强调色（`#FACC15`、`#34C759`、`#FF9500`）在白底与暗色卡片（`#2C2C2E`）上 `--accent-text` 对比度跌破 `4.5:1` → pinned in Task 2 (`src/__tests__/theme.spec.ts`).
2. 云端 ASR 提供商列表为空时右侧空表单仍渲染可点击的「设为当前启用」并写入空 ID → pinned in Task 6 (`src/__tests__/gate_components.spec.ts`).
3. `StylePreviewPanel` 初始挂载或 jsdom 下 `ResizeObserver` 报 `width = 0` 或 `media_probe` 为空时动态缩放算出 `0` / `NaN` 导致预览字幕不可见 → pinned in Task 5 (`src/__tests__/gate_components.spec.ts`).
4. 独立挂载单 View 单测（不经 `App.vue`）找不到顶栏标题或 `save-settings-btn` → pinned in Task 3–6 (`src/__tests__/gate_components.spec.ts`).
5. `scripts/check-ui-standards.mjs` 在 Windows `\` 路径或合法豁免标记（如 Hex 输入框 `uppercase`）下产生误报/漏报 → pinned in Task 1 (`src/__tests__/ui_gate.spec.ts`).
6. `scripts/check-dev-workflow.mjs` 在本地必须拦截主仓/`main` 分支编码，但在 CI (`CI=true`/`GITHUB_ACTIONS=true`) 下必须跳过本地 worktree/分支校验同时仍强制校验 `WF-Q4`（`AGENTS.md` `<= 40` 行渐进式披露），避免误杀三端 GitHub Actions CI → pinned in Task 1 (`src/__tests__/workflow_gate.spec.ts`).

---

## File Structure

- Create: `docs/development-workflow.md` — Superpowers 本地开发流（含 Worktree/分支规范）、UI 自查与 `G3-UI`/`G3-WF` 豁免规范
- Create: `AGENTS.md` — 渐进式披露的仓内文档索引（`<= 40` 行，仅映射任务场景到 `docs/ui-design-system.md`、`docs/development-workflow.md`、`scripts/verify.{ps1,sh}` 等具体文档，不内联细则）
- Create: `scripts/check-ui-standards.mjs` — `G3-UI` 静态源码门禁（`UI-Q1 ~ UI-Q6`，导出 `runUiStandardsCheck(rootDir)` 供 CLI 与单测复用）
- Create: `scripts/check-dev-workflow.mjs` — `G3-WF` 本地开发流程门禁（`WF-Q1 ~ WF-Q4`，导出 `runDevWorkflowCheck(options)`；CI 下自动跳过 `WF-Q1~Q3` 并强制 `WF-Q4`）
- Create: `src/__tests__/ui_gate.spec.ts` — `check-ui-standards.mjs` 正反样本与 Windows 路径/豁免自测
- Create: `src/__tests__/workflow_gate.spec.ts` — `check-dev-workflow.mjs` 本地拦截与 CI 放行自测
- Create: `src/components/WorkspaceHeader.vue` — 统一 `48px` 吸顶工作区顶栏原语
- Create: `src/components/ToastBanner.vue` — `2500ms` 自动消失且可手动关闭的轻提示组件
- Modify: `docs/ui-design-system.md` — 增补「可量化门禁指标与豁免规则」定稿章节
- Modify: `package.json` — 新增 `"check:ui"` 与 `"check:workflow"` 脚本
- Modify: `src/styles/theme.css`, `tailwind.config.ts`, `src/composables/useTheme.ts`, `src/__tests__/theme.spec.ts` — 原生清透 Token、`--accent-text` 派生与 AA 单测
- Modify: `src/components/SidebarNav.vue`, `src/composables/useI18n.ts`, `index.html`, `src/locales/{zh-CN,zh-TW,en-US,ja-JP}.json`, `src/__tests__/i18n.spec.ts` — 侧栏降噪、`<html lang>` 同步与多语言词典
- Modify: `src/components/TargetLanguageSelector.vue`, `src/views/NewTaskView.vue`, `src/views/BatchView.vue`, `src/views/SettingsView.vue` — 表单对齐、去套娃与设置脏状态提示
- Modify: `src/views/TaskDetailView.vue`, `src/components/PipelineStepList.vue`, `src/components/ProofreadTable.vue`, `src/components/StylePreviewPanel.vue` — 单任务工作台、合并费用汇总、自适应高密度校对表与 `sticky` 动态预览
- Modify: `src/views/WorkflowPresetsView.vue`, `src/views/ModelsEnginesView.vue`, `src/__tests__/gate_components.spec.ts` — 模板/引擎页排版、空态修复与组件门禁扩展
- Modify: `scripts/verify.ps1`, `scripts/verify.sh`, `e2e/gates.spec.ts` — 接入 `check:ui` 与 `check:workflow` 到 `Phase 3` / `fast` 门禁及 E2E 运行时量化检查（`UI-Q9 ~ UI-Q11`）

---

### Task 1: UI 规范定稿、开发流程文档与静态门禁脚本（`G3-UI` & `G3-WF`）

**Files:**
- Create: `docs/development-workflow.md`
- Create: `AGENTS.md`
- Create: `scripts/check-ui-standards.mjs`
- Create: `scripts/check-dev-workflow.mjs`
- Create: `src/__tests__/ui_gate.spec.ts`
- Create: `src/__tests__/workflow_gate.spec.ts`
- Modify: `docs/ui-design-system.md`
- Modify: `package.json`

**Interfaces:**
- Produces:
  - `runUiStandardsCheck(rootDir: string): { ok: boolean; violations: Array<{ rule: string; file: string; line: number; message: string }> }` exported from `scripts/check-ui-standards.mjs`; CLI `pnpm.cmd check:ui`.
  - `runDevWorkflowCheck(options?: { rootDir?: string; isCi?: boolean; branch?: string; gitDir?: string; gitCommonDir?: string; isWorktreeFile?: boolean; changedFiles?: string[] }): { ok: boolean; skipped: string[]; violations: Array<{ rule: string; file: string; line: number; message: string }> }` exported from `scripts/check-dev-workflow.mjs`; CLI `pnpm.cmd check:workflow`.

> **Note:** 本任务仅新增 `package.json` 的 `check:ui` 与 `check:workflow` 脚本并校验门禁脚本自身单测（`ui_gate.spec.ts` / `workflow_gate.spec.ts`），**暂不**接入 `verify.ps1` / `verify.sh`（留待 Task 7 全部 UI 整改清零基线违规后再接入，确保 Tasks 1–6 全程门禁可跑）。

- [ ] **Step 1: Write failing unit tests in `src/__tests__/ui_gate.spec.ts` and `src/__tests__/workflow_gate.spec.ts`**

1. `src/__tests__/ui_gate.spec.ts`（`runUiStandardsCheck`）：
   - 在临时目录写入含 `text-[10px]`、`transition-all`、`uppercase`、`{{ node.kind }}`、`backgroundColor: 'var(--accent)'`（在 `SidebarNav.vue`）及 `模拟模式`（在 `zh-CN.json`）的违规样本，断言 `ok === false` 且 `violations` 精准命中 `UI-Q1` ~ `UI-Q6`；
   - 写入合规 `theme.css`（含全部必需 Token 与 `prefers-reduced-motion`）及带 `<!-- ui-gate-allow: hex-uppercase -->` 的 Hex 输入框样本，断言 `ok === true` 且 `violations` 为空；
   - 验证 Windows 反斜杠路径归一化后规则匹配一致。
2. `src/__tests__/workflow_gate.spec.ts`（`runDevWorkflowCheck`）：
   - 本地模式（`isCi: false`）处于 `main` 分支或非 worktree 主仓时，断言 `ok === false` 并命中 `WF-Q1` / `WF-Q2`；
   - 本地模式处于独立 worktree + `feat/ui-redesign` 分支、有 `src/` 改动但缺少 `docs/superpowers/specs/*.md` 或 `plans/*.md` 时，断言命中 `WF-Q3`；
   - `AGENTS.md` 超过 40 行或包含 `--bg-app:` 内联定义时，无论本地还是 CI 模式（`isCi: true`）均命中 `WF-Q4`；
   - 本地合法 worktree + `feat/ui-redesign` + 存在 spec/plan + 精简 `AGENTS.md` 时，`ok === true`；
   - CI 模式（`isCi: true`）处于 `main` 非 worktree 且 `AGENTS.md` 合规时，`ok === true` 且 `skipped` 包含 `WF-Q1` ~ `WF-Q3`。

- [ ] **Step 2: Run tests to verify they fail**

Run: `pnpm.cmd test:unit src/__tests__/ui_gate.spec.ts src/__tests__/workflow_gate.spec.ts`
Expected: FAIL（`scripts/check-ui-standards.mjs` 与 `scripts/check-dev-workflow.mjs` 尚未存在）。

- [ ] **Step 3: Implement `scripts/check-ui-standards.mjs`, `scripts/check-dev-workflow.mjs`, `package.json`, `docs/ui-design-system.md`, `docs/development-workflow.md`, and `AGENTS.md`**

1. 在 `scripts/check-ui-standards.mjs` 实现并导出 `runUiStandardsCheck(rootDir)`，检查 `UI-Q1` ~ `UI-Q6`。
2. 在 `scripts/check-dev-workflow.mjs` 实现并导出 `runDevWorkflowCheck(options)`，检查 `WF-Q1` ~ `WF-Q4`（支持 `CI=true` / `GITHUB_ACTIONS=true` 自动跳过 `WF-Q1 ~ WF-Q3`，始终强制 `WF-Q4`）。
3. 在 `package.json` `scripts` 中添加 `"check:ui": "node scripts/check-ui-standards.mjs"` 与 `"check:workflow": "node scripts/check-dev-workflow.mjs"`。
4. 在 `docs/ui-design-system.md` 末尾新增「8. 可量化门禁指标与豁免规则（G3-UI）」章节（列出 `UI-Q1` ~ `UI-Q11` 及 `ui-gate-allow` 豁免格式）。
5. 创建 `docs/development-workflow.md`（Superpowers 标准开发流程：`brainstorming` → `specs` → `writing-plans` → `using-git-worktrees` 新开 Worktree 与分支 → TDD → `verify` → `finishing-a-development-branch`，含可选本地 git hook `core.hooksPath` 配置与 `G3-UI`/`G3-WF` 规则）与根目录 `AGENTS.md`（**严格渐进式披露，`<= 40` 行**，仅提供「开发场景 → 对应规范/流程文档与验证脚本路径」索引表，不拷贝任何具体规则或 Token）。

- [ ] **Step 4: Run tests to verify `ui_gate.spec.ts` and `workflow_gate.spec.ts` pass**

Run: `pnpm.cmd test:unit src/__tests__/ui_gate.spec.ts src/__tests__/workflow_gate.spec.ts`
Expected: PASS。

- [ ] **Step 5: Commit**

```powershell
git add docs/ui-design-system.md docs/development-workflow.md AGENTS.md package.json scripts/check-ui-standards.mjs scripts/check-dev-workflow.mjs src/__tests__/ui_gate.spec.ts src/__tests__/workflow_gate.spec.ts
git commit -m "docs,chore(ui): formalize UI standards, Superpowers workflow docs, and G3-UI/G3-WF gates"
```

---

### Task 2: 原生清透主题 Token 升级与 WCAG AA `--accent-text` 派生引擎

**Files:**
- Modify: `src/styles/theme.css`
- Modify: `tailwind.config.ts`
- Modify: `src/composables/useTheme.ts`
- Modify: `src/__tests__/theme.spec.ts`

**Interfaces:**
- Consumes: 现有 `ACCENT_PRESETS`, `normalizeHexColor`, `hexToRgb`, `contrastRatio`, `computeAccessibleForeground`, `computeAccentSoft`.
- Produces: `computeAccessibleAccentText(hex: string, resolved: 'light' | 'dark'): string` exported from `src/composables/useTheme.ts`; CSS vars `--bg-input`, `--bg-hover`, `--border-soft`, `--shadow-tab`, `--active-bg`, `--active-fg`, `--accent-text`; Tailwind utilities `bg-input-bg`, `bg-hover-bg`, `bg-active-bg`, `text-active-fg`, `text-accent-text`, `border-border-soft`, `shadow-tab`.

- [ ] **Step 1: Add failing WCAG AA `--accent-text` & Token tests in `src/__tests__/theme.spec.ts`**

在 `src/__tests__/theme.spec.ts` 追加断言：
1. `computeAccessibleAccentText` 对全部 6 个 `ACCENT_PRESETS` 与极端色（`#FACC15`、`#E5E7EB`、`#FFFFFF`、`#000000`）在 `'light'` 下相对 `'#FFFFFF'` 对比度 `>= 4.5`，在 `'dark'` 下相对 `'#2C2C2E'` 对比度 `>= 4.5`；
2. `applyTheme('dark', '#FACC15')` 保持 `--accent` 为 `'#FACC15'`、`--accent-fg` 为 `'#111827'`，同时写入 `--accent-text`、`--active-fg`（对比 `#2C2C2E` `>= 4.5`）与 `--active-bg`（`rgba(250, 204, 21, 0.2)`）；
3. `applyTheme('light', '#34C759')` 写入的 `--accent-text` 相对 `'#FFFFFF'` 对比度 `>= 4.5` 且 `--active-bg` 为 `rgba(52, 199, 89, 0.11)`。

- [ ] **Step 2: Run test to verify it fails**

Run: `pnpm.cmd test:unit src/__tests__/theme.spec.ts`
Expected: FAIL（`computeAccessibleAccentText` 尚未导出）。

- [ ] **Step 3: Implement `useTheme.ts`, `theme.css`, and `tailwind.config.ts`**

1. `src/composables/useTheme.ts`：实现 RGB↔HSL 转换与 `computeAccessibleAccentText(hex, resolved)`（Light 逐步降亮、Dark 逐步提亮至目标底色对比度 `>= 4.5`），并在 `writeThemeToDom` 写入 `--accent-text`、`--active-fg`、`--active-bg`。
2. `src/styles/theme.css`：按 Spec §5.1 更新 Light（`--bg-app: #ffffff`、`--bg-sidebar: #f5f5f7`、`--bg-input: #f9f9fb` 等）与 Dark Token，新增 `.thin-scroll` 与 `@media (prefers-reduced-motion: reduce)`；`.btn-accent` 过渡改为显式 `transition-[filter,opacity,transform] duration-[150ms] ease-[cubic-bezier(0.22,1,0.36,1)]`。
3. `tailwind.config.ts`：新增 `input-bg`、`hover-bg`、`active-bg`、`active-fg`、`accent-text`、`border-soft`、`shadow-tab` 映射。

- [ ] **Step 4: Run tests to verify they pass**

Run: `pnpm.cmd test:unit src/__tests__/theme.spec.ts`
Expected: PASS（全部现有与新增用例通过）。

- [ ] **Step 5: Commit**

```powershell
git add src/styles/theme.css tailwind.config.ts src/composables/useTheme.ts src/__tests__/theme.spec.ts
git commit -m "feat(theme): add macOS native surface tokens and WCAG AA accent-text derivation"
```

---

### Task 3: 共享原语组件（`WorkspaceHeader` / `ToastBanner`）、侧边栏降噪与全局 i18n/语言标记

**Files:**
- Create: `src/components/WorkspaceHeader.vue`
- Create: `src/components/ToastBanner.vue`
- Modify: `src/components/SidebarNav.vue`
- Modify: `src/composables/useI18n.ts`
- Modify: `index.html`
- Modify: `src/locales/zh-CN.json`
- Modify: `src/locales/zh-TW.json`
- Modify: `src/locales/en-US.json`
- Modify: `src/locales/ja-JP.json`
- Modify: `src/__tests__/gate_components.spec.ts`
- Modify: `src/__tests__/i18n.spec.ts`

**Interfaces:**
- Produces:
  - `WorkspaceHeader.vue`: props `{ title: string; subtitle?: string }`, slots `meta`, `actions`.
  - `ToastBanner.vue`: props `{ message: string | null; tone?: 'success' | 'info' | 'warning'; durationMs?: number }`, emits `close`.
  - `useI18n().setUiLanguage(lang)` updates `document.documentElement.lang`.

- [ ] **Step 1: Write failing tests in `gate_components.spec.ts` and `i18n.spec.ts`**

1. 在 `gate_components.spec.ts` 新增用例：
   - 挂载 `SidebarNav`，激活 `presets` 视图时，断言 `[data-testid="nav-presets"]` **不使用**内联 `backgroundColor: var(--accent)`（改用 `bg-active-bg` / `text-active-fg` 类），且不存在静态「就绪」装饰胶囊；`nav-config-section` 仍在 `nav-history-section` 之前；
   - 挂载 `ToastBanner`，断言传入 `message` 后 `2500ms`（fake timers）自动触发 `close` 事件；
   - 调用 `useI18n().setUiLanguage('ja-JP')` 与 `'zh-CN'`，断言 `document.documentElement.lang` 同步更新为 `'ja'` / `'zh-CN'`。
2. 在 `i18n.spec.ts` 确认 4 语言新增 UI key（`models.emptyAsrProviders`、`models.advancedSha256`、`models.encoders.*`、`settings.unsavedChanges`、`proofread.nextToStyle` 等）对齐且无 `模拟模式` / `mock mode` 字样。

- [ ] **Step 2: Run tests to verify failure**

Run: `pnpm.cmd test:unit src/__tests__/i18n.spec.ts src/__tests__/gate_components.spec.ts`
Expected: FAIL。

- [ ] **Step 3: Implement `WorkspaceHeader.vue`, `ToastBanner.vue`, `SidebarNav.vue`, `useI18n.ts`, `index.html`, and 4 locale files**

1. 创建 `WorkspaceHeader.vue`（`h-12 sticky top-0 z-20 px-6 bg-app/95 backdrop-blur-sm border-b border-hairline flex items-center justify-between gap-4`）与 `ToastBanner.vue`（2.5s 自动关闭 timer + 手动关闭按钮）。
2. 改造 `SidebarNav.vue`：宽 `w-[236px]`；移除左上角静态 `statusReady` 胶囊与 `+ 新建任务` 激活态 `ring-2`；配置区与历史列表选中态改用 `bg-active-bg text-active-fg font-medium`；历史条目状态改为 `8px` 实心圆点 + `sr-only` 状态文；移除 `uppercase tracking-wider` 与 `< 12px` 字号。
3. 更新 `useI18n.ts` 同步 `document.documentElement.lang`；更新 `index.html` 默认 `lang="zh-CN"`；同步补齐 4 个 locale 文件的新增 key 并统一 `zh-CN.json` `estimatedRange` 为 `{min}–{max}`，清除测试文案 `模拟模式`。

- [ ] **Step 4: Run tests to verify they pass**

Run: `pnpm.cmd test:unit src/__tests__/i18n.spec.ts src/__tests__/gate_components.spec.ts`
Expected: PASS。

- [ ] **Step 5: Commit**

```powershell
git add index.html src/components/WorkspaceHeader.vue src/components/ToastBanner.vue src/components/SidebarNav.vue src/composables/useI18n.ts src/locales/ src/__tests__/i18n.spec.ts src/__tests__/gate_components.spec.ts
git commit -m "feat(ui): add WorkspaceHeader/ToastBanner, refine SidebarNav, and sync locale/html-lang"
```

---

### Task 4: 新建任务、批量任务与设置页重构（壳层对齐、去套娃与表单修复）

**Files:**
- Modify: `src/components/TargetLanguageSelector.vue`
- Modify: `src/views/NewTaskView.vue`
- Modify: `src/views/BatchView.vue`
- Modify: `src/views/SettingsView.vue`
- Modify: `src/__tests__/gate_components.spec.ts`

**Interfaces:**
- Consumes: `WorkspaceHeader.vue`, `ToastBanner.vue`, Tailwind `input-bg` / `accent-text` / `shadow-tab`.
- Preserves: `TargetLanguageSelector` `regression 2` 契约；`SettingsView` `regression 3` 并发保存锁与 `[data-testid="save-settings-btn"]` `.btn-accent`。

- [ ] **Step 1: Add failing component tests in `src/__tests__/gate_components.spec.ts`**

追加断言：
1. `TargetLanguageSelector` 在 `modelValue="zh-CN"`（非自定义）时**不渲染** `[data-testid="target-custom"]`，选为 `'__custom__'` 后立即渲染；
2. `SettingsView` 独立挂载时渲染 `WorkspaceHeader`，且修改 `default_export_format` 后显示未保存变更提示（`[data-testid="settings-unsaved-hint"]`），点击 `save-settings-btn` 后消失；外观模式按钮使用 Segmented 浮起滑块而非实心 `--accent`。

- [ ] **Step 2: Run test to verify failure**

Run: `pnpm.cmd test:unit src/__tests__/gate_components.spec.ts`
Expected: FAIL。

- [ ] **Step 3: Refactor `TargetLanguageSelector.vue`, `NewTaskView.vue`, `BatchView.vue`, and `SettingsView.vue`**

1. `TargetLanguageSelector.vue`：自定义 `<input>` 添加 `v-if="isCustomSelected"`，背景改 `bg-input-bg` 并补齐 `focus-visible` 环。
2. `NewTaskView.vue`：顶部接入 `<WorkspaceHeader>`，内容区统一 `max-w-5xl mx-auto p-6`；已选文件列表与流程预览改用 `divide-y divide-border-soft` 无边框轻量行消除套娃；固定步骤右侧改用弱化文本；`editNodes` 链接改用 `text-accent-text`；消除 `< 12px` 字号。
3. `BatchView.vue`：接入 `<WorkspaceHeader>`（主 CTA `batch-export-btn` 置顶栏右侧），内容区 `max-w-7xl mx-auto p-6`，导出通知改用 `<ToastBanner>`，消除 `< 12px` 字号。
4. `SettingsView.vue`：接入 `<WorkspaceHeader>`（`save-settings-btn` 置顶栏右侧并保留 `.btn-accent`），内容区 `max-w-5xl mx-auto p-6`；外观模式改为 Segmented 浮起卡片；新增 `hasUnsavedChanges` 追踪导出/并发/汇率/托盘字段；自定义取色触发器改为圆形色块包裹隐藏 `<input type="color">`；Hex 输入框若保留 `uppercase` 须在同行附加 `<!-- ui-gate-allow: hex-uppercase -->` 注释；保存成功改用 `<ToastBanner>`。

- [ ] **Step 4: Run tests to verify they pass**

Run: `pnpm.cmd test:unit src/__tests__/gate_components.spec.ts`
Expected: PASS（含全部既有 `regression 2` / `regression 3` 与新增测试）。

- [ ] **Step 5: Commit**

```powershell
git add src/components/TargetLanguageSelector.vue src/views/NewTaskView.vue src/views/BatchView.vue src/views/SettingsView.vue src/__tests__/gate_components.spec.ts
git commit -m "feat(ui): refactor NewTask, Batch, Settings views and on-demand TargetLanguageSelector"
```

---

### Task 5: 单任务核心工作台重构（顶栏 Tabs、单费用汇总、高密度校对表与粘性动态预览）

**Files:**
- Modify: `src/views/TaskDetailView.vue`
- Modify: `src/components/PipelineStepList.vue`
- Modify: `src/components/ProofreadTable.vue`
- Modify: `src/components/StylePreviewPanel.vue`
- Modify: `src/__tests__/gate_components.spec.ts`

**Interfaces:**
- Consumes: `WorkspaceHeader.vue`, `ToastBanner.vue`, `CostSummaryPopover.vue` (or merged into `PipelineStepList`).
- Preserves: `task-cost-header`, `task-cache-hit-rate`, `style-template-select`, `export-{srt,ass,soft-mkv,soft-mp4,hard-mp4}-btn`, `proofread-scroll-container` & `cue-row` virtualized DOM bound (`< 80` rows for 10k cues).
- Note on Review Focus #3: `StylePreviewPanel` 的 `previewScale` 计算必须做 `Math.max(0.25, ...)` 下限钳制，防止 `ResizeObserver` 在初始挂载或 jsdom `width = 0` 时把字幕字号算成 `0px`。

- [ ] **Step 1: Add failing tests in `src/__tests__/gate_components.spec.ts`**

追加断言：
1. `TaskDetailView` 的 3 个 `role="tab"` 选中时使用 `shadow-tab` 浮起样式而非内联实心 `var(--accent)`；
2. `PipelineStepList` 中仅存在 1 个费用汇总容器（`[data-testid="task-cost-header"]` 内含 `task-cache-hit-rate` 与分步展开按钮），且不渲染 `extract_audio` / `llm_transform` 枚举胶囊；
3. `ProofreadTable` 工具栏包含 `[data-testid="proofread-next-style-btn"]` 且点击后向上触发 `next-step`（`TaskDetailView` 随之切至 `style` Tab）；万条字幕 DOM 行数仍 `< 80`；
4. `StylePreviewPanel` 在 jsdom 容器宽度为 `0` 时仍能渲染有效的 `preview-primary-line` 字号（`> 8px`），不渲染重复的 `style-template-pill-*` 按钮，仅保留 `style-template-select` 与 5 个导出按钮。

- [ ] **Step 2: Run test to verify failure**

Run: `pnpm.cmd test:unit src/__tests__/gate_components.spec.ts`
Expected: FAIL。

- [ ] **Step 3: Refactor `TaskDetailView.vue`, `PipelineStepList.vue`, `ProofreadTable.vue`, and `StylePreviewPanel.vue`**

1. `TaskDetailView.vue`：接入 `<WorkspaceHeader>`，将任务标题、返回批量按钮、语言对/时长、暂停/继续按钮及 Segmented 浮起 Tabs 整合进顶栏区；`proofread` Tab 下外层使用 `flex-1 min-h-0 flex flex-col` 撑满视口；监听 `ProofreadTable` 的 `@next-step` 切换至 `'style'`。
2. `PipelineStepList.vue`：将顶部 3 卡与 `CostSummaryPopover` 合并为单一可展开 `data-testid="task-cost-header"` 卡片；移除 `node.kind` 胶囊；消除 `< 12px` 字号；保存提示改用 `<ToastBanner>`。
3. `ProofreadTable.vue`：移除 `h-[600px]` 改为 `flex-1 min-h-[360px]`；`ROW_HEIGHT = 64`；编辑框默认透明/轻底，Hover/Focus 显边；去掉 `uppercase tracking-wide`；增加 `proofread-next-style-btn`。
4. `StylePreviewPanel.vue`：左侧预览列 `lg:sticky lg:top-16 lg:self-start`；`ResizeObserver` 监听 `[data-testid="style-preview-stage"]` 宽度并基于 `media_probe?.width || 1920` 计算 `previewScale`（下限 `0.25`）；移除 `style-template-pill-*` 胶囊仅保留 `style-template-select`；导出区分为 2 列次级输出 + 全宽 `export-hard-mp4-btn` 主 CTA；progress bar `transition-all` 改为 `transition-[width]`；移除 `uppercase tracking-wide` 与 `< 12px` 字号；颜色选择器与滑块 `items-center` 对齐。

- [ ] **Step 4: Run tests to verify they pass**

Run: `pnpm.cmd test:unit src/__tests__/gate_components.spec.ts`
Expected: PASS。

- [ ] **Step 5: Commit**

```powershell
git add src/views/TaskDetailView.vue src/components/PipelineStepList.vue src/components/ProofreadTable.vue src/components/StylePreviewPanel.vue src/__tests__/gate_components.spec.ts
git commit -m "feat(ui): streamline TaskDetail workspace, ProofreadTable density, and sticky StylePreviewPanel"
```

---

### Task 6: 工作流模板与模型引擎页重构（空态 Bug、排版齐平与文案净化）

**Files:**
- Modify: `src/views/WorkflowPresetsView.vue`
- Modify: `src/views/ModelsEnginesView.vue`
- Modify: `src/__tests__/gate_components.spec.ts`

**Interfaces:**
- Consumes: `WorkspaceHeader.vue`, `ToastBanner.vue`, localized encoder & node labels.
- Note on Review Focus #2: `ModelsEnginesView` 在 `asrProviders` 为空且 `!asrDraft.isNew` 时，不得渲染「设为当前启用」按钮，需渲染空状态提示与引导。

- [ ] **Step 1: Add failing tests in `src/__tests__/gate_components.spec.ts`**

追加断言：
1. `ModelsEnginesView` 在 `asrProviders = []` 时切换到 `cloud_asr` Tab：不渲染「设为当前启用」按钮，展示空态引导提示；点击「新增提供商」后进入新建表单；
2. `ModelsEnginesView` 的 `engines` Tab 中渲染友好编码器名称（不含裸 `software_libx264`）且不存在 `模拟模式` 文本；
3. `WorkflowPresetsView` 不渲染 `{{ node.kind }}` 枚举胶囊，内置模板列表选中项使用 `bg-active-bg text-active-fg`。

- [ ] **Step 2: Run test to verify failure**

Run: `pnpm.cmd test:unit src/__tests__/gate_components.spec.ts`
Expected: FAIL。

- [ ] **Step 3: Refactor `WorkflowPresetsView.vue` and `ModelsEnginesView.vue`**

1. `WorkflowPresetsView.vue`：接入 `<WorkspaceHeader>`（`create-preset-btn` 置顶栏右侧），内容区 `max-w-5xl mx-auto p-6`；左侧模板选中态改为 `bg-active-bg text-active-fg`；移除 `node.kind` 胶囊；内置节点名走 `translateBuiltinName`；可展开节点行补齐 `ChevronDown`/`ChevronUp`；保存提示改用 `<ToastBanner>`；消除嵌套卡片与 `< 12px` 字号。
2. `ModelsEnginesView.vue`：接入 `<WorkspaceHeader>`，内容区 `max-w-5xl mx-auto p-6`；4 页签改为 Segmented 浮起卡片；LLM/ASR 列表选中态改用 `bg-active-bg text-active-fg`；修复云端 ASR 空态守卫（`v-if="!asrDraft.isNew && asrDraft.id"` + 空态引导）；LLM 模型单价 4 列独立成行；镜像三列标签行统一 `h-5 flex items-center justify-between`；编码器枚举映射为友好名称；SHA-256 折叠为「高级：手动校验 SHA-256」；补齐 FFmpeg/FFprobe `:title`；进度条 `transition-all` 改为 `transition-[width]`；全表单补齐 `focus-visible` 焦点环；消除 `< 12px` 字号。

- [ ] **Step 4: Run tests to verify they pass**

Run: `pnpm.cmd test:unit src/__tests__/gate_components.spec.ts`
Expected: PASS。

- [ ] **Step 5: Commit**

```powershell
git add src/views/WorkflowPresetsView.vue src/views/ModelsEnginesView.vue src/__tests__/gate_components.spec.ts
git commit -m "feat(ui): fix Cloud ASR empty state, align Models/Presets layouts, and sanitize internal labels"
```

---

### Task 7: 接入开发流程自动化门禁（`verify.ps1` / `verify.sh` / CI）与 E2E 运行时量化门禁收口

**Files:**
- Modify: `scripts/verify.ps1`
- Modify: `scripts/verify.sh`
- Modify: `e2e/gates.spec.ts`

**Interfaces:**
- Consumes: `pnpm check:ui` (`scripts/check-ui-standards.mjs`), `pnpm check:workflow` (`scripts/check-dev-workflow.mjs`), `scripts/verify.ps1`, `scripts/verify.sh`, `.github/workflows/ci.yml`.
- Produces: 三端 CI 与本地强制执行的 `G3-UI` + `G3-WF` 静态门禁及 Playwright E2E 运行时量化门禁（`UI-Q9 ~ UI-Q11`）。

- [ ] **Step 1: Add failing runtime UI gate assertions (`UI-Q9 ~ UI-Q11`) in `e2e/gates.spec.ts`**

在 `e2e/gates.spec.ts` 现有用例中或新增 `e2e_ui_standards_quantified_gates` 用例，断言：
1. `UI-Q9`（Accent Budget）：在 `new-task`、`settings`、`presets`、`models`、`task-detail` 视图下，`main .btn-accent:visible` 计数 `<= 1`；
2. `UI-Q10`（Zero Horizontal Overflow）：在 `1280×800` 与 `1920×1080` 视口下，`document.documentElement.scrollWidth <= window.innerWidth`；
3. `UI-Q11`（`<html lang>` & 可读字号）：切换 `zh-CN` / `en-US` / `ja-JP` 时 `document.documentElement.lang` 同步为 `zh-CN` / `en` / `ja`，且可见常规文本计算字号 `>= 12px`。

- [ ] **Step 2: Wire `pnpm check:ui` and `pnpm check:workflow` into `scripts/verify.ps1` and `scripts/verify.sh`**

1. `scripts/verify.ps1`：在 `Invoke-Phase3` 中 `pnpm typecheck` 之前加入 `Invoke-GateStep "G3-UI check:ui" { & pnpm.cmd check:ui }` 与 `Invoke-GateStep "G3-WF check:workflow" { & pnpm.cmd check:workflow }`，并在 `$Mode -eq "fast"` 分支同步加入。
2. `scripts/verify.sh`：在 `run_phase3` 与 `fast` 分支同步加入 `run_step "G3-UI check:ui" pnpm check:ui` 与 `run_step "G3-WF check:workflow" pnpm check:workflow`。

- [ ] **Step 3: Run full verification suite**

Run sequentially:
```powershell
pnpm.cmd check:ui
pnpm.cmd check:workflow
pnpm.cmd typecheck
pnpm.cmd test:unit
pnpm.cmd test:e2e
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\verify.ps1 -Phase 3
```
Expected: 全部 PASS，零报错、零违规。

- [ ] **Step 4: Commit**

```powershell
git add scripts/verify.ps1 scripts/verify.sh e2e/gates.spec.ts
git commit -m "ci,test(ui): wire G3-UI and G3-WF gates into verify scripts and E2E"
```
