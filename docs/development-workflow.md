# mini-sub-tran 开发流程与门禁规范（Superpowers Workflow）

> 本文档定义 `mini-sub-tran` 仓库的本地开发标准流程、Git Worktree 隔离要求，以及 `G3-UI` / `G3-WF` 静态门禁执行与豁免规则。

---

## 1. 本地标准开发流程

所有功能开发、UI 改造与缺陷修复均须遵循 **Superpowers 流程**，禁止直接在主仓 `main` 分支编写业务代码：

1. **头脑风暴与设计定稿（`superpowers:brainstorming`）**
   - 明确需求、非目标、约束与验收标准，产出日期前缀设计文档：
     `docs/superpowers/specs/YYYY-MM-DD-<topic>-design.md`
2. **实施计划拆解（`superpowers:writing-plans`）**
   - 将设计与可量化验收任务拆解为可执行计划：
     `docs/superpowers/plans/YYYY-MM-DD-<topic>.md`
3. **独立 Worktree 与特性分支（`superpowers:using-git-worktrees`）**
   - 必须从主仓创建独立 Git Worktree（推荐位于 `.worktrees/<branch-slug>`）并切出规范特性分支：
     - 允许分支前缀：`feat/`、`fix/`、`refactor/`、`docs/`、`chore/`、`test/`、`ci/`，格式为 `^(feat|fix|refactor|docs|chore|test|ci)/[a-z0-9._-]+$`。
     - 严禁在 `main` / `master` / detached `HEAD` 或主仓工作目录直接改动源码。
4. **TDD 实施与小步提交（`superpowers:test-driven-development`）**
   - 先写失败测试（RED）→ 验证失败 → 编写最小实现（GREEN）→ 回归与重构 → 提交。
   - **零后端越界约束**：纯前端/UI 任务严禁修改 `crates/core`、`src-tauri` 与 `src/bindings.ts`。
5. **本地门禁全量验证（`superpowers:verification-before-completion`）**
   - Windows 下统一使用 `pnpm.cmd`：
     - `pnpm.cmd check:ui`（`G3-UI` 静态源码门禁）
     - `pnpm.cmd check:workflow`（`G3-WF` 开发流程门禁）
     - `pnpm.cmd typecheck`
     - `pnpm.cmd test:unit`
     - `pnpm.cmd test:e2e`
     - 完整跨端验证脚本：`scripts/verify.ps1`（Windows）或 `scripts/verify.sh`（macOS / Linux）。
6. **分支收尾与合并（`superpowers:finishing-a-development-branch`）**
   - 全部门禁通过后按需合并回主分支并清理临时 Worktree。

---

## 2. 可量化开发流程门禁（`G3-WF`：`scripts/check-dev-workflow.mjs`）

运行命令：`pnpm.cmd check:workflow`（内部调用 `node scripts/check-dev-workflow.mjs`）。

| 规则 | 适用环境 | 检查内容 |
| :--- | :--- | :--- |
| `WF-Q1` | 本地强制（CI 自动跳过） | 当前分支不得为 `main` / `master` / detached `HEAD`，且须匹配 `^(feat|fix|refactor|docs|chore|test|ci)/[a-z0-9._-]+$` |
| `WF-Q2` | 本地强制（CI 自动跳过） | 必须处于独立 Git Worktree：`git rev-parse --git-dir` 与 `--git-common-dir` 规范路径不同，且工作区根 `.git` 为文件而非目录 |
| `WF-Q3` | 本地强制（CI 自动跳过） | 当分支改动涉及 `src/`、`crates/`、`src-tauri/` 或 `scripts/` 时，仓库须存在 `docs/superpowers/specs/YYYY-MM-DD-*.md` 与 `docs/superpowers/plans/YYYY-MM-DD-*.md` |
| `WF-Q4` | **本地与 CI 始终强制** | 根目录 `AGENTS.md` 必须存在、总行数 `<= 40` 行、包含 `docs/ui-design-system.md` 与 `docs/development-workflow.md` 索引，且禁止内联 CSS 变量定义或代码块 |

> **CI 兼容策略**：当检测到环境变量 `CI=true`（或 `CI=1` / `GITHUB_ACTIONS=true`）时，脚本自动跳过 `WF-Q1 ~ WF-Q3` 并在输出中显式记录跳过项，避免误杀标准单仓检出的 GitHub Actions CI，同时始终强制执行 `WF-Q4`。

---

## 3. UI 门禁与豁免规范（`G3-UI`）

- 权威规范与 `UI-Q1 ~ UI-Q11` 量化指标见 [ui-design-system.md](./ui-design-system.md)。
- 仅允许为十六进制色值输入框的 `uppercase` 使用单行豁免注释 `<!-- ui-gate-allow: hex-uppercase -->`（同行或紧邻上一行）。
- 其余 `UI-Q1`、`UI-Q2`、`UI-Q4`、`UI-Q5`、`UI-Q6` 均不设源码级豁免，须直接修正源码。

---

## 4. 可选：配置本地 Git Hook（`core.hooksPath`）

如需在每次 `git commit` 前自动运行静态流程与 UI 门禁，可在本机创建自定义钩子目录（例如 `.githooks/pre-commit`）并执行：

```bash
git config core.hooksPath .githooks
```

建议在 `pre-commit` 中调用 `pnpm check:workflow`（Windows 下 `pnpm.cmd check:workflow`）与 `pnpm check:ui`（`pnpm.cmd check:ui`），确保不合规的分支提交或 UI 违规在本地即被拦截。
