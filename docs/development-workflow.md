# mini-sub-tran 渐进式开发流程与门禁规范（Progressive Workflow）

> 本文档定义 `mini-sub-tran` 仓库的渐进式本地开发规范（`L1 / L2 / L3`）、按需 Git Worktree 策略，以及 `G3-UI` / `G3-WF` 静态门禁执行与豁免规则。

---

## 1. 渐进式三级开发流程（L1 / L2 / L3）

开发流程根据任务的**难度、不确定性与影响范围**由轻到重分为三级；所有级别均须在规范特性分支上开发，禁止直接在 `main` 上改代码。

| 维度 | **L1 轻量直通（Light）** | **L2 标准计划（Standard）** | **L3 完整 Superpowers（Full）** |
| :--- | :--- | :--- | :--- |
| **定位** | 开分支 → 直接开发 → 最小闭环验证 | 开分支 → 先做计划 → 开发 → 独立验证 | 开分支 → 设计定稿 → 计划拆解 → TDD → 独立评审与全量验证 |
| **适用场景** | 单点 Bug 修复、样式/文案微调、单组件小改动、脚本/配置/文档维护，需求明确无方案争议 | 中等新功能、多组件联动 UI 改造、纯前端或纯 Rust 侧较复杂逻辑调整，需提前梳理改动边界 | 跨端/架构级变更（同时涉及 `crates/core`、`src-tauri`、`src/bindings.ts` 与前端）、大型 UI 重构、核心状态机/流水线改造、需求模糊或高风险改动 |
| **参考量化门槛** | 预计 `1~3` 文件；不涉及架构或 IPC 契约 | 预计 `3~10` 文件或跨 `2+` 模块；不改跨端契约 | 预计 `> 10` 文件、跨前后端契约变更，或存在多方案权衡与高不确定性 |
| **设计 / 计划产物** | **无需文档**（直接实现） | **轻量计划**：在对话或 Plan Mode 中明确改动文件、关键步骤与验收标准（无需强制落盘 `specs/`；较长计划可选落盘 `plans/`） | **必须落盘文档**：<br>• `docs/superpowers/specs/YYYY-MM-DD-<topic>-design.md`<br>• `docs/superpowers/plans/YYYY-MM-DD-<topic>.md` |
| **开发方式** | 直接实现并补充/更新对应测试 | 按计划分步实现并补齐对应单测 / E2E | 完整 Superpowers 链路：`brainstorming` → `writing-plans` → `test-driven-development` → `requesting-code-review` |
| **验证要求** | **按改动范围跑最小闭环**：<br>• 纯文档：`pnpm.cmd check:workflow`<br>• 前端：`check:ui` + `typecheck` + 相关 `test:unit`<br>• Rust：`cargo test -p <crate>` | **独立验证（与开发分离）**：<br>开发完成后按计划验收项独立执行对应全套检查（如 `verify.ps1 -Mode fast` 或前端/Rust 对应全套测试），必要时以独立视角/子代理复核 diff 与实测输出 | **全量门禁 + 独立 Review**：<br>• `scripts/verify.ps1 -Phase 3` / `-Phase all`（macOS/Linux 用 `scripts/verify.sh`）<br>• `verification-before-completion` + 代码评审<br>• `finishing-a-development-branch` |

### 各级别执行步骤

1. **L1 轻量直通（Light）**
   - 切出规范特性分支（如 `fix/typo-label`、`chore/bump-script`）。
   - 直接编写实现与必要测试，无需落盘设计/计划文档。
   - 按改动范围运行最小闭环命令确认通过即可收尾。
2. **L2 标准计划（Standard）**
   - 切出规范特性分支。
   - 先制定轻量计划（在对话或 Plan Mode 中列出目标文件、改动步骤、风险点与验收清单；无需强制写入 `docs/superpowers/specs/`，若计划较长可选落盘 `docs/superpowers/plans/`）。
   - 按计划分步实施并补齐单元测试或 E2E 测试。
   - **独立验证**：将验证与编码分离，对照计划验收项完整执行对应端门禁与测试（如 `pnpm.cmd check:workflow`、`pnpm.cmd check:ui`、`pnpm.cmd typecheck`、`pnpm.cmd test:unit`、`pnpm.cmd test:e2e` 或 `scripts/verify.ps1 -Mode fast` / Rust 对应测试），确认实测结果与 diff 无遗漏后再交付。
3. **L3 完整 Superpowers（Full）**
   - `superpowers:brainstorming`：明确需求、非目标、约束与验收标准，产出 `docs/superpowers/specs/YYYY-MM-DD-<topic>-design.md`。
   - `superpowers:writing-plans`：拆解可执行任务与量化验收项，产出 `docs/superpowers/plans/YYYY-MM-DD-<topic>.md`。
   - `superpowers:test-driven-development`：严格按 RED → GREEN → REFACTOR 小步推进并提交。
   - `superpowers:requesting-code-review` & `superpowers:verification-before-completion`：运行全量验证（`scripts/verify.ps1 -Phase 3` 或 `-Phase all`，macOS / Linux 使用 `scripts/verify.sh`）及 `pnpm.cmd check:workflow -- --tier=L3`。
   - `superpowers:finishing-a-development-branch`：全部门禁通过后合并分支（若启用了 Worktree 则一并清理）。

---

## 2. Git 分支与按需 Worktree 策略

1. **特性分支底线（全级别强制）**
   - 严禁在 `main` / `master` / detached `HEAD` 上直接编写或提交业务代码。
   - 允许的分支前缀：`feat/`、`fix/`、`refactor/`、`docs/`、`chore/`、`test/`、`ci/`，格式必须匹配 `^(feat|fix|refactor|docs|chore|test|ci)/[a-z0-9._-]+$`。
2. **Worktree 默认关闭（适配单人开发）**
   - **默认行为**：单人开发直接在当前主仓工作区切分支开发（`git switch -c <type>/<slug>`），**不强制**创建 `.worktrees/`。
   - **按需开启条件**：
     - 用户在提示词中**明确要求**使用 Worktree（例如“用 worktree 开发”、“开独立 worktree”）；或
     - 需要同时并行多个有代码改动的任务/子代理，且已确认需要工作区隔离。
   - 启用 Worktree 时，沿用 `.worktrees/<branch-slug>` 目录约定，任务合并后及时清理临时 Worktree。

---

## 3. 分级判定、指令覆盖与通用红线

1. **提示词显式指令优先**：若用户在提示词中明确指定流程级别或隔离方式（如“小改动直接修 / L1”、“先做计划 / L2”、“走完整 superpowers / L3”、“开 worktree 做”），Agent 无条件按指令执行。
2. **默认自动判定（就高不就低）**：未指定级别时，Agent 在动手前按第 1 节标准自动判定，并在回复开头用一行标明（例如 `[流程: L1 | 分支直改]` 或 `[流程: L2 | 先计划后独立验证]`）。若判定为 **L3**，先简述原因并等待用户确认后再进入完整头脑风暴。
3. **开发过程中允许中途升级**：
   - `L1 → L2`：实施中发现改动扩散至 `4+` 个文件、涉及多模块联动或边界不清时，暂停并先补出轻量计划再继续。
   - `L2 → L3`：规划或实施中发现必须改动跨端契约（`crates/core` / `src-tauri` / `src/bindings.ts`）或出现架构级分歧时，提示升级为完整 Superpowers 流程。
4. **全级别不可妥协的红线（Guardrails）**：
   - 严禁直接在 `main` 上改动代码；
   - **零后端越界约束**：纯前端/UI 任务严禁修改 `crates/core`、`src-tauri` 与 `src/bindings.ts`；
   - 涉及 UI 源码改动须通过 `pnpm.cmd check:ui`（`G3-UI`）；
   - 根目录 `AGENTS.md` 须保持 `<= 40` 行的渐进式披露索引。

---

## 4. 可量化开发流程门禁（`G3-WF`：`scripts/check-dev-workflow.mjs`）

运行命令：`pnpm.cmd check:workflow`（Windows）或 `pnpm check:workflow`（macOS / Linux）。

| 规则 | 适用环境与触发条件 | 检查内容 |
| :--- | :--- | :--- |
| `WF-Q1` | 本地默认强制（CI 自动跳过） | 当前分支不得为 `main` / `master` / detached `HEAD`，且须匹配 `^(feat|fix|refactor|docs|chore|test|ci)/[a-z0-9._-]+$` |
| `WF-Q2` | **按需开启**（`--require-worktree` 或 `WORKFLOW_REQUIRE_WORKTREE=1`；默认与 CI 自动跳过） | 必须处于独立 Git Worktree：`git rev-parse --git-dir` 与 `--git-common-dir` 规范路径不同，且工作区根 `.git` 为文件而非目录 |
| `WF-Q3` | **L3 按需开启**（`--tier=L3` 或 `WORKFLOW_TIER=L3`；L1/L2 与 CI 自动跳过） | 当分支改动涉及 `src/`、`crates/`、`src-tauri/` 或 `scripts/` 时，仓库须存在 `docs/superpowers/specs/YYYY-MM-DD-*.md` 与 `docs/superpowers/plans/YYYY-MM-DD-*.md` |
| `WF-Q4` | **本地与 CI 始终强制** | 根目录 `AGENTS.md` 必须存在、总行数 `<= 40` 行、包含 `docs/ui-design-system.md` 与 `docs/development-workflow.md` 索引，且禁止内联 CSS 变量定义或代码块 |

### 常用门禁命令示例（Windows 下使用 `pnpm.cmd`）

- 日常 `L1 / L2` 默认检查（校验 `WF-Q1` + `WF-Q4`，跳过 `WF-Q2` / `WF-Q3`）：
  - `pnpm.cmd check:workflow`
- `L3` 任务严格检查（启用 `WF-Q3` 校验设计/计划文档）：
  - `pnpm.cmd check:workflow -- --tier=L3`（或设置环境变量 `WORKFLOW_TIER=L3`）
- 启用 Worktree 隔离时校验（启用 `WF-Q2`）：
  - `pnpm.cmd check:workflow -- --require-worktree`（或设置环境变量 `WORKFLOW_REQUIRE_WORKTREE=1`）
- 两者同时启用：
  - `pnpm.cmd check:workflow -- --tier=L3 --require-worktree`

> **CI 兼容策略**：当检测到环境变量 `CI=true`（或 `CI=1` / `GITHUB_ACTIONS=true`）时，脚本自动跳过 `WF-Q1 ~ WF-Q3` 并在输出中显式记录跳过项，同时始终强制执行 `WF-Q4`。

---

## 5. UI 门禁与豁免规范（`G3-UI`）

- 权威规范与 `UI-Q1 ~ UI-Q11` 量化指标见 [ui-design-system.md](./ui-design-system.md)。
- 仅允许为十六进制色值输入框的 `uppercase` 使用单行豁免注释 `<!-- ui-gate-allow: hex-uppercase -->`（同行或紧邻上一行）。
- 其余 `UI-Q1`、`UI-Q2`、`UI-Q4`、`UI-Q5`、`UI-Q6` 均不设源码级豁免，须直接修正源码。

---

## 6. 可选：配置本地 Git Hook（`core.hooksPath`）

如需在每次 `git commit` 前自动运行静态流程与 UI 门禁，可在本机创建自定义钩子目录（例如 `.githooks/pre-commit`）并执行：

```bash
git config core.hooksPath .githooks
```

建议在 `pre-commit` 中调用 `pnpm check:workflow`（Windows 下 `pnpm.cmd check:workflow`）与 `pnpm check:ui`（`pnpm.cmd check:ui`），确保不合规的分支提交或 UI 违规在本地即被拦截。
