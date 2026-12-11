# mini-sub-tran UI 动效系统与物理曲线升级 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 在 `main@394cdc9`（已完成 Layout v2、算费校准、5+1 就绪度与引导向导及 `UX-G1 ~ UX-G6`）基础上，按 [motion-design-system.md](file:///d:/workspace/mini-sub-tran/docs/motion-design-system.md)（v2.0）落地物理采样 CSS `linear()` 弹簧曲线、4 个零依赖共享动效原语及 8 大场景克制微交互，并保持全量 UI/UX/Readiness 门禁 100% 通过。

**Architecture:** 采用「物理采样 CSS `linear()` 曲线 + `@supports` 渐进回退 + 4 个极薄 Vue 3 原语」路线：在 `src/styles/theme.css` 已有 `--dur-instant/fast/normal` 与 `--ease-out-expo` 基础上，新增 `src/styles/motion.css` 声明增量时长、3 组离线求解的阻尼谐振 `linear(...)` 弹簧曲线与标准工具类；落地 `AccordionPanel.vue`、`SegmentedControl.vue`、`NumericTick.vue` 与增强版 `ToastBanner.vue`；分步接入 8 大场景并扩展 `M-Q1 ~ M-Q6` 门禁。

**Tech Stack:** Vue 3, TypeScript, Tailwind CSS 3.4, Pinia, Lucide Vue Next, Vitest, Playwright (`@axe-core/playwright`), Node.js ESM (`scripts/*.mjs`).

**Spec:** [2026-12-11-motion-system-design.md](file:///d:/workspace/mini-sub-tran/docs/superpowers/specs/2026-12-11-motion-system-design.md)  
**Motion Design System:** [motion-design-system.md](file:///d:/workspace/mini-sub-tran/docs/motion-design-system.md)

---

## Global Constraints

- **零后端越界**：严禁修改 `crates/core`、`src-tauri` 与 `src/bindings.ts`。
- **零新增 npm 依赖**：不引入任何动画库或 JS 弹簧库，守住 `<= 25 MB` 安装包红线。
- **Windows 命令约定**：统一使用 `pnpm.cmd`（`pnpm.cmd check:ui`、`pnpm.cmd check:workflow -- --tier=L3`、`pnpm.cmd typecheck`、`pnpm.cmd test:unit`、`pnpm.cmd test:e2e`）。
- **分支与流程（`L3`）**：当前已在 `feat/motion-system`（`specs/` 与 `plans/` 文档已就绪）；验收须通过 `pnpm.cmd check:workflow -- --tier=L3`。
- **不重复造轮子**：`PipelineStepList.vue` 已内置 4 段式 Context Meter（不新建 `TokenBreakdownBar.vue`）；`theme.css` 已内置 `.clarity-switch` 与 `details.clarity-details`；`src/components/models/*` 已在 PR #6 迁移至 `src/components/config-modules/*`。
- **不可破坏的既有契约与门禁**：
  1. `ACCENT_PRESETS` 6 色与 `--accent` 即时写入不变，`--accent-fg` / `--accent-text` `>= 4.5:1`（`theme.spec.ts`）。
  2. `SidebarNav` 配置区在历史区之上，6 个 View 支持独立 `mount()`（`gate_components.spec.ts`）。
  3. 保留 `style-template-select`、5 个导出格式 `data-testid` 与 `export-submit-btn`、`task-cost-header`、`task-cache-hit-rate`（`e2e/gates.spec.ts`）。
  4. `TargetLanguageSelector` 选 `'__custom__'` 同步渲染 `customInputTestId` 并 `emit('')`。
  5. `SettingsView` 保持即时并发保存与 `save-settings-btn` `.btn-accent`。
  6. 保持 `UI-Q1 ~ UI-Q11`（零 `transition-all`、零 `< 12px`、单屏 `.btn-accent <= 1`）、`UX-G1 ~ UX-G6`（Axe `wcag22aa`、`ProofreadTable` 万条 `< 80` DOM 且行与 4 子控件 `0s`、预览字幕 `0s`、`reducedMotion <= 1ms`、`1024×680` × 4 语种零溢出、4 语种 JSON 键集一致）及 `e2e/readiness-onboarding.spec.ts` 全部断言。

## Review Focus

1. **`ProofreadTable` 零过渡红线（`UX-G2-1`）**：`[data-testid="cue-row"]` 及 `cue-start/end/source/target-*` 必须保持 `transitionDuration === '0s'`（聚焦环必须 `0ms` 即时样式），`TaskDetailView` `stage-fade` 禁止施加 `transform` → pinned in Task 4。
2. **`ResizableRightDock` 拖拽零延迟**：`body.is-resizing` / `dock.isResizing` 期间必须禁用宽度或位移过渡，开合后 `StylePreviewPanel` `ResizeObserver` 仍须正常重算暗房画布 → pinned in Task 4, 5。
3. **CSS `linear()` 过冲安全规则**：`--ease-spring-snappy / soft / pop` **仅可用于 `transform`**，`opacity` 一律使用 `ease` 或 `--ease-out-expo`，且 `linear(...)` 须置于 `@supports (transition-timing-function: linear(0, 1))` 块内保留 `cubic-bezier` 兜底 → pinned in Task 1。
4. **`NumericTick` 单文本节点契约**：必须只渲染唯一文本节点并保持 `.tabular-nums`（`gate 2`、`UX-G1-2`、`UX-G5-1`）→ pinned in Task 2, 3, 4。
5. **`SegmentedControl` 兼容 `UI-Q5`、`bg-surface shadow-tab`、圆点插槽与 `1024×680` 窄窗**：`whitespace-nowrap` 且不破坏 `ModelsEnginesView` 就绪圆点 → pinned in Task 2, 4, 5。
6. **`ToastBanner` 独立 `mount()` 与 5 个 Modal（含 `EngineImportModal`）**：保留 5 处局部 + `App.vue` `global-notice`，Modal 过渡 `<= 200ms` 且兼容 `useEscapeToClose` 与 Axe `wcag22aa` → pinned in Task 2, 4, 5。
7. **`OnboardingWizard` 5 步切步零溢出与即时卸载**：外包 `overflow-x-hidden` 防 `1024×680` 横向溢出，`wizard-finish-btn` 点击后 `wizard` 立即卸载（`toHaveCount(0)`）→ pinned in Task 3。

---

## File Structure

- Create: `src/styles/motion.css` — 增量时长、3 组物理采样 `linear(...)` 弹簧曲线（`@supports` 渐进增强）、工具类与 Vue `<Transition>` 类
- Create: `src/components/AccordionPanel.vue` — CSS Grid `0fr → 1fr` 手风琴原语
- Create: `src/components/SegmentedControl.vue` — 兼容 `UI-Q5`、`bg-surface shadow-tab` 与 `dotClass` 的分段控制器
- Create: `src/components/NumericTick.vue` — 单文本节点安全数字微弹刷新原语
- Create: `src/__tests__/motion_primitives.spec.ts` — 4 个原语单元测试（`M-Q4`）
- Modify: `src/styles/theme.css`, `tailwind.config.ts`, `src/main.ts` — 引入 `motion.css`、`.btn-accent` `:active` 与深色 hover、`.clarity-switch-track::before` 升级 `--ease-spring-snappy`
- Modify: `scripts/check-ui-standards.mjs`, `src/__tests__/ui_gate.spec.ts` — 增补 `M-Q1` 静态门禁
- Modify: `src/components/ToastBanner.vue`, `src/App.vue`, `src/components/SidebarNav.vue`, `src/views/OnboardingWizard.vue` — Toast 滑入与悬停暂停、错误条滑入、侧栏批量折叠与脉冲、向导切步与步骤圈微弹
- Modify: `src/views/NewTaskView.vue`, `src/components/CostSummaryPopover.vue`, `src/components/TargetLanguageSelector.vue` — 拖放磁吸、吸底结算 `NumericTick`、费用明细 `AccordionPanel`
- Modify: `src/views/TaskDetailView.vue`, `src/components/ResizableRightDock.vue`, `src/components/PipelineStepList.vue`, `src/components/ProofreadTable.vue` — `SegmentedControl`、纯 `opacity` `stage-fade`、`dock-panel` 与重置提示过渡、Context Meter 宽度重算、步骤完成 SVG 对勾、3 弹窗 `modal` 过渡、`ProofreadTable` 保存微弹（行内严格 `0s`）
- Modify: `src/components/StylePreviewPanel.vue`, `src/views/BatchView.vue`, `src/views/WorkflowPresetsView.vue`, `src/views/ModelsEnginesView.vue`, `src/components/config-modules/{BaseEnginesModule,AsrConfigModule,LlmConfigModule,DownloadChannelBar,EngineImportModal}.vue`, `src/views/SettingsView.vue` — `.range-native`、帧交叉淡入与按住对比、全站 5 处 `scaleX()` 流光进度条、批量选中高亮与计数角标、`EngineImportModal` `modal` 过渡、强调色圆点微弹
- Modify: `src/locales/{zh-CN,zh-TW,en-US,ja-JP}.json` — 仅增补 `styleExport.holdToCompareLive`（4 语种键集 100% 对齐）
- Modify: `src/__tests__/gate_components.spec.ts`, `src/__tests__/onboarding.spec.ts`, `e2e/ux-gates.spec.ts` — 回归单测与 `M-Q5` E2E 门禁扩展

---

### Task 1: 物理采样 CSS `linear()` 弹簧基建与 `M-Q1` 静态门禁

**Files:**
- Create: `src/styles/motion.css`
- Modify: `src/styles/theme.css`
- Modify: `tailwind.config.ts`
- Modify: `src/main.ts`
- Modify: `scripts/check-ui-standards.mjs`
- Modify: `src/__tests__/ui_gate.spec.ts`

- [ ] **Step 1: Write failing unit test in `src/__tests__/ui_gate.spec.ts`**
  - 在临时目录样本中验证 `runUiStandardsCheck` 的 `M-Q1` 校验：缺失 `src/styles/motion.css`、缺失 `--dur-smooth` / `--dur-ambient` / `--ease-spring-snappy` / `--ease-spring-soft` / `--ease-spring-pop` / `--scale-press`，或缺失 `@supports (transition-timing-function: linear(0, 1))` 时返回 `ok: false` 并命中 `M-Q1`；补齐后返回 `ok: true`。
- [ ] **Step 2: Run test to verify it fails**
  - Run: `pnpm.cmd test:unit src/__tests__/ui_gate.spec.ts`
  - Expected: FAIL。
- [ ] **Step 3: Implement `src/styles/motion.css`, update `theme.css`, `tailwind.config.ts`, `main.ts`, and `scripts/check-ui-standards.mjs`**
  1. 按 [motion-design-system.md](file:///d:/workspace/mini-sub-tran/docs/motion-design-system.md) §3.2–3.3 创建 `src/styles/motion.css`（含 3 组物理采样 `linear(...)` 曲线、`@supports` 回退及全部工具类与 `<Transition>` 类）。
  2. 在 `src/styles/theme.css`：为 `.btn-accent:active:not(:disabled)` 补齐 `transform: scale(var(--scale-press))` 与 `.dark .btn-accent:hover:not(:disabled)` `filter: brightness(1.06)`；将 `.clarity-switch-track::before` 的 `transition` 升级为 `transform var(--dur-smooth) var(--ease-spring-snappy)`。
  3. 在 `tailwind.config.ts` 扩展 `duration-smooth`、`ease-in-out-std`、`ease-spring-snappy`、`ease-spring-soft`、`ease-spring-pop`；在 `src/main.ts` 于 `theme.css` 之后引入 `@/styles/motion.css`。
  4. 在 `scripts/check-ui-standards.mjs` 新增 `checkMotionCss()`（`M-Q1`）。
- [ ] **Step 4: Run tests to verify pass**
  - Run: `pnpm.cmd check:ui` and `pnpm.cmd test:unit src/__tests__/ui_gate.spec.ts`
  - Expected: PASS。
- [ ] **Step 5: Commit**
  - `git add src/styles/motion.css src/styles/theme.css tailwind.config.ts src/main.ts scripts/check-ui-standards.mjs src/__tests__/ui_gate.spec.ts`
  - `git commit -m "feat(motion): add physical linear() spring tokens, CSS utilities, and M-Q1 gate"`

---

### Task 2: 4 个零依赖共享动效原语与单元测试（`M-Q4`）

**Files:**
- Create: `src/components/AccordionPanel.vue`
- Create: `src/components/SegmentedControl.vue`
- Create: `src/components/NumericTick.vue`
- Create: `src/__tests__/motion_primitives.spec.ts`
- Modify: `src/components/ToastBanner.vue`

- [ ] **Step 1: Write failing unit tests in `src/__tests__/motion_primitives.spec.ts`**
  - `AccordionPanel`: 切换 `open` 更新 `data-open="true|false"`；`unmountWhenClosed` 为 `true` 时关闭态不渲染内部 DOM。
  - `SegmentedControl`: 渲染 `role="tablist"` 与 `role="tab"`，保持 `aria-selected`、`:data-testid`，支持可选 `dotClass` 渲染圆点，选中态具备 `bg-surface` 与 `shadow-tab` 且不含 `var(--accent)` 内联填充。
  - `NumericTick`: 始终渲染**唯一文本节点**，更新 `value` 时 `textContent` 精确更新（含 `$0.01–$0.02` 区间），挂载 `.tabular-nums`。
  - `ToastBanner`: `vi.useFakeTimers()` 验证 `2500ms` 自动触发 `close`；`mouseenter` / `focusin` 暂停定时器，`mouseleave` / `focusout` 后恢复剩余时间关闭。
- [ ] **Step 2: Run test to verify it fails**
  - Run: `pnpm.cmd test:unit src/__tests__/motion_primitives.spec.ts`
  - Expected: FAIL。
- [ ] **Step 3: Implement the 3 new primitives and enhance `ToastBanner.vue`**
  - 实现上述 4 个组件（无 `< 12px` 字号，无 `transition-all`）。
- [ ] **Step 4: Run tests to verify pass**
  - Run: `pnpm.cmd test:unit src/__tests__/motion_primitives.spec.ts src/__tests__/gate_components.spec.ts` and `pnpm.cmd check:ui`
  - Expected: PASS。
- [ ] **Step 5: Commit**
  - `git add src/components/AccordionPanel.vue src/components/SegmentedControl.vue src/components/NumericTick.vue src/components/ToastBanner.vue src/__tests__/motion_primitives.spec.ts`
  - `git commit -m "feat(motion): add AccordionPanel, SegmentedControl, NumericTick, and hover-pause ToastBanner"`

---

### Task 3: 壳层、左侧导航、引导向导与新建任务动效接入

**Files:**
- Modify: `src/App.vue`
- Modify: `src/components/SidebarNav.vue`
- Modify: `src/views/OnboardingWizard.vue`
- Modify: `src/views/NewTaskView.vue`
- Modify: `src/components/CostSummaryPopover.vue`
- Modify: `src/components/TargetLanguageSelector.vue`
- Modify: `src/__tests__/gate_components.spec.ts`, `src/__tests__/onboarding.spec.ts`

- [ ] **Step 1: Add regression assertions in `gate_components.spec.ts` & `onboarding.spec.ts`**
  - `SidebarNav`: 批量折叠切换后 `nav-config-section` 仍在 `nav-history-section` 之上且运行态圆点使用 `.animate-status-pulse`。
  - `OnboardingWizard`: 5 步切换后外层容器保持 `overflow-x-hidden` 且完成时立即卸载。
  - `NewTaskView` / `CostSummaryPopover`: 吸底结算栏接入 `NumericTick` 后 `gate 2` 费用区间正则解析继续 100% 通过。
- [ ] **Step 2: Implement motion upgrades**
  1. `App.vue`: `global-error-banner` 与 `global-notice` 包裹 `<Transition name="toast-slide">`。
  2. `SidebarNav.vue`: 批量子列表改用 `AccordionPanel`，折叠箭头改用单 `<ChevronRight>` + `.chevron-rotate`，运行态圆点改用 `.animate-status-pulse`，按钮附加 `.interactive-press`。
  3. `OnboardingWizard.vue`: 步骤圆圈完成态加 `--ease-spring-pop` 微弹；预设卡附加 `.interactive-press`；5 步内容区外包 `overflow-x-hidden` + 方向切步过渡（`wizard-forward`/`wizard-back`，`180ms`）；`summary` 检测态使用 `.animate-status-pulse`。
  4. `NewTaskView.vue` / `CostSummaryPopover.vue` / `TargetLanguageSelector.vue`: 拖放区 `dragOver` 加 `scale-[0.992]`；吸底结算栏 `cost-total-range` & `cost-total-tokens` 接入 `NumericTick`；就绪度门检测态改用 `.animate-status-pulse`；`CostSummaryPopover` 明细改用 `AccordionPanel` + `NumericTick`；`TargetLanguageSelector` 保留同步 `v-if` 语义并加轻量展开过渡。
- [ ] **Step 3: Run tests**
  - Run: `pnpm.cmd check:ui` and `pnpm.cmd typecheck` and `pnpm.cmd test:unit`
  - Expected: PASS。
- [ ] **Step 4: Commit**
  - `git add src/App.vue src/components/SidebarNav.vue src/views/OnboardingWizard.vue src/views/NewTaskView.vue src/components/CostSummaryPopover.vue src/components/TargetLanguageSelector.vue src/__tests__/gate_components.spec.ts src/__tests__/onboarding.spec.ts`
  - `git commit -m "feat(motion): wire shell, sidebar, onboarding wizard, and new-task micro-interactions"`

---

### Task 4: 任务详情、贴边右栏、流水线微编排与双栏校对

**Files:**
- Modify: `src/views/TaskDetailView.vue`
- Modify: `src/components/ResizableRightDock.vue`
- Modify: `src/components/PipelineStepList.vue`
- Modify: `src/components/ProofreadTable.vue`
- Modify: `src/__tests__/gate_components.spec.ts`

- [ ] **Step 1: Add regression assertions in `gate_components.spec.ts`**
  - `PipelineStepList`: 步骤完成态渲染 SVG `.check-path` `[data-checked="true"]`；`task-cost-header` 仍保留 4 段 Context Meter 与 `task-cache-hit-rate`。
  - `ProofreadTable`: `[data-testid="cue-row"]` 及 4 个行内控件无 `transition-*` 类。
- [ ] **Step 2: Implement motion upgrades**
  1. `TaskDetailView.vue`: 3 步 Tab 接入 `SegmentedControl`（保持 `tab-pipeline`/`tab-proofread`/`tab-style` 与 `whitespace-nowrap`）；`KeepAlive` 外层使用纯 `opacity` `stage-fade`；`resume-overwrite-modal` 包裹 `<Transition name="modal">`。
  2. `ResizableRightDock.vue`: 开合增加 `dock-panel` 过渡（`dock.isResizing` 时禁用过渡）；`dock-reset-width-toast` 包裹 `<Transition name="toast-slide">`。
  3. `PipelineStepList.vue`: 既有 4 段 Context Meter 增补 `transition-[width,opacity]`、KPI 接入 `NumericTick`、明细表改用 `AccordionPanel`；步骤圆标完成态使用 SVG `.check-path` + `--ease-spring-pop`，运行态使用 `.animate-status-pulse`；右栏 2 Tab 接入 `SegmentedControl`；`proofread-overwrite-modal` 与 `save-as-preset-modal` 包裹 `<Transition name="modal">`。
  4. `ProofreadTable.vue`: 严守 `0s` 行内过渡（仅 `0ms` 即时 `focus:shadow-[0_0_0_2px_var(--accent-soft)]`）；`proofread-saved-badge` 包裹 `<Transition name="badge-pop">`；`proofread-quality-summary` 等顶部计数接入 `NumericTick`。
- [ ] **Step 3: Run tests**
  - Run: `pnpm.cmd check:ui` and `pnpm.cmd typecheck` and `pnpm.cmd test:unit`
  - Expected: PASS。
- [ ] **Step 4: Commit**
  - `git add src/views/TaskDetailView.vue src/components/ResizableRightDock.vue src/components/PipelineStepList.vue src/components/ProofreadTable.vue src/__tests__/gate_components.spec.ts`
  - `git commit -m "feat(motion): add dock, pipeline spring choreography, and zero-lag proofread feedback"`

---

### Task 5: 样式暗房预览、批量队列与模块化引擎/设置页打磨

**Files:**
- Modify: `src/components/StylePreviewPanel.vue`
- Modify: `src/views/BatchView.vue`
- Modify: `src/views/WorkflowPresetsView.vue`
- Modify: `src/views/ModelsEnginesView.vue`
- Modify: `src/components/config-modules/BaseEnginesModule.vue`
- Modify: `src/components/config-modules/AsrConfigModule.vue`
- Modify: `src/components/config-modules/LlmConfigModule.vue`
- Modify: `src/components/config-modules/DownloadChannelBar.vue`
- Modify: `src/components/config-modules/EngineImportModal.vue`
- Modify: `src/views/SettingsView.vue`
- Modify: `src/locales/{zh-CN,zh-TW,en-US,ja-JP}.json`
- Modify: `src/__tests__/gate_components.spec.ts`

- [ ] **Step 1: Add locale key & unit assertions**
  - 4 套语言包增补 `styleExport.holdToCompareLive`（「按住对比实时层」及繁/英/日翻译），校验 `i18n.spec.ts` 全绿。
  - 在 `gate_components.spec.ts` 验证：`BatchView` 仍仅 1 个 `.btn-accent`（`UI-Q9`）；`StylePreviewPanel` 预览字幕节点无 `transition` 类；`ModelsEnginesView`（3 Tab + `dotClass`）与 `SettingsView` 接入 `SegmentedControl` 后既有断言全绿。
- [ ] **Step 2: Implement motion upgrades**
  1. `StylePreviewPanel.vue`: 10 个原生 `<input type="range">` 挂载 `.range-native`；底层视频帧切换加 `140ms` 交叉淡入防黑闪；`libass` 精准帧淡入 + 仅精准帧激活时显示「按住对比实时层」按钮（`pointerdown/up` 瞬切）；5 张平级导出卡加 `.interactive-press`；导出进度条改为 `scaleX()` + `.progress-shimmer`。
  2. `BatchView.vue`: 表格行进度条改为 `scaleX()` + `.progress-shimmer`；勾选行加 `bg-active-bg/50`；顶栏 `batch-export-btn` 内嵌动态计数角标（`badge-pop`）；`batch-export-modal` 包裹 `<Transition name="modal">`；顶部 3 列指标接入 `NumericTick`。
  3. `WorkflowPresetsView.vue` / `ModelsEnginesView.vue` / `config-modules/*`: 横向资源卡与按钮加 `.interactive-press`；`ModelsEnginesView`（3 Tab + `dotClass`）接入 `SegmentedControl`；`BaseEnginesModule` 与 `AsrConfigModule`（×2）下载进度条升级为 `scaleX()` + `.progress-shimmer`；`EngineImportModal` 包裹 `<Transition name="modal">`；异步测连按钮加防宽度抖动 Loading 占位。
  4. `SettingsView.vue`: 外观切换接入 `SegmentedControl`；强调色圆点勾选态加 `--ease-spring-pop`（不加全局 `--accent` 180ms 缓动）；并发步进器加 `.interactive-press` & `NumericTick`。
- [ ] **Step 3: Run tests**
  - Run: `pnpm.cmd check:ui` and `pnpm.cmd typecheck` and `pnpm.cmd test:unit`
  - Expected: PASS。
- [ ] **Step 4: Commit**
  - `git add src/components/StylePreviewPanel.vue src/views/BatchView.vue src/views/WorkflowPresetsView.vue src/views/ModelsEnginesView.vue src/components/config-modules/*.vue src/views/SettingsView.vue src/locales/*.json src/__tests__/gate_components.spec.ts`
  - `git commit -m "feat(motion): polish style preview, batch table, modular config, and settings"`

---

### Task 6: E2E 动效稳定性门禁扩展与全量收口（`M-Q5` & 全量验证）

**Files:**
- Modify: `e2e/ux-gates.spec.ts`

- [ ] **Step 1: Extend `e2e/ux-gates.spec.ts` for `M-Q5`**
  - 断言 `batch-export-modal` 与 `proofread-overwrite-modal` 过渡时长 `<= 220ms`，且在 `ResizableRightDock` 拖拽期间（`isResizing`）右栏及暗房画布无过渡延迟；
  - 验证现有 `ux_g1_3`（Axe `wcag22aa`）、`ux_g2_1`（万条 `0s`）、`ux_g2_2`（预览 `0s`）、`ux_g3_1`（`reducedMotion <= 1ms`）、`ux_g6_1`（`1024×680` × 4 语种零溢出）与 `e2e/readiness-onboarding.spec.ts` 全部通过。
- [ ] **Step 2: Run full verification suite**
  - Run: `pnpm.cmd check:workflow -- --tier=L3`
  - Run: `pnpm.cmd check:ui`
  - Run: `pnpm.cmd typecheck`
  - Run: `pnpm.cmd test:unit`
  - Run: `pnpm.cmd test:e2e`
  - Run: `powershell -ExecutionPolicy Bypass -File scripts/verify.ps1 -Mode fast`
  - Expected: ALL PASS。
- [ ] **Step 3: Commit**
  - `git add e2e/ux-gates.spec.ts`
  - `git commit -m "test(e2e): add M-Q5 modal and dock resize motion gates"`
