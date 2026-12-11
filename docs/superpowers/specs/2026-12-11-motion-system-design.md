# mini-sub-tran UI 动效系统与物理曲线升级设计规格（Design Spec）

> **日期**：2026-12-11  
> **状态**：已定稿（基于 `main@394cdc9`，待执行 Agent 按 `L3` 流程实施）  
> **参考依据**：
> - 权威动效规范：[motion-design-system.md](file:///d:/workspace/mini-sub-tran/docs/motion-design-system.md)
> - UI 视觉与布局基准：[ui-design-system.md](file:///d:/workspace/mini-sub-tran/docs/ui-design-system.md)、[ui-layout-spec.md](file:///d:/workspace/mini-sub-tran/docs/ui-layout-spec.md)
> - UX 交互与门禁基准：[ux-design-system.md](file:///d:/workspace/mini-sub-tran/docs/ux-design-system.md)
> - 开发流程基准：[development-workflow.md](file:///d:/workspace/mini-sub-tran/docs/development-workflow.md)
> - 外部参考输入：`D:\downloads\mini_sub_tran_ui (3).md`

---

## 1. 背景与意图（Intent & Why）

`mini-sub-tran` 在 `main@394cdc9` 已完成 PR #1（`native` 视觉重塑）、PR #3（`UX-G1 ~ UX-G6` 门禁与双栏校对快捷键/告警）、PR #4（UI 布局 v2：`1200px` 居中舞台 + `ResizableRightDock` + 4 段 Context Meter + 等比暗房 + 5 平级导出卡）、PR #5（算费校准）及 PR #6（5+1 就绪度引擎、模块化引擎配置与 5 步 `OnboardingWizard`）。

对照最新源码与动效设计目标，现行前端仍存在以下系统性动效缺口：
1. **展开、切页与模态框瞬切**：`ResizableRightDock` 开合、5 个模态框（含新增 `EngineImportModal.vue`）、`OnboardingWizard` 5 步切换、侧栏批量折叠与费用明细表均为 `v-if` 瞬切，缺少空间连续性。
2. **物理弹簧触感缺失**：虽然 `theme.css` 已引入 `--dur-instant/fast/normal` 与 `--ease-out-expo`，但 `.clarity-switch`、完成对勾、强调色勾选、计数角标与按钮按压仍使用线性或单一指数减速曲线，缺少原生桌面应用的物理阻尼回弹。
3. **运行态与异步反馈单薄**：全站 5 处进度条仍使用 `width` 布局属性过渡而非 GPU `scaleX()` + 运行态轻流光；`ToastBanner` 悬停时无法暂停自动消失计时；`OnboardingWizard` 与 `NewTaskView` 就绪度门检测状态仍用默认 `animate-pulse`；异步按钮缺少防宽度抖动占位。
4. **外部参考稿过设计与冲突项需裁剪**：JS 弹簧物理引擎、10 组 Wake Slider 刻度竖条、Web Audio 音效、全局 `--accent` 180ms 缓动、`ProofreadTable` 单元格 120ms 聚焦过渡及 `BatchView` 底部实心导出栏，均与 `UX-G2-1` / `UI-Q9` / 零后端红线冲突，或已被 `linear()` 物理采样曲线与 Layout v2 架构替代。

---

## 2. 目标、非目标与反目标

### 2.1 目标（Goals）
1. **确立 [motion-design-system.md](file:///d:/workspace/mini-sub-tran/docs/motion-design-system.md)（v2.0）为仓库权威动效规范**，完整对齐 `main@394cdc9` 布局与组件结构。
2. **引入零 JS 物理采样弹簧曲线**：在 `src/styles/motion.css` 通过阻尼谐振方程预采样的 CSS `linear(...)`（`snappy` / `soft` / `pop`）+ `@supports` `cubic-bezier` 渐进回退，零第三方依赖实现真物理弹簧阻尼。
3. **落地 4 个零依赖共享动效原语**：`AccordionPanel.vue`、`SegmentedControl.vue`、`NumericTick.vue` 与增强版 `ToastBanner.vue`（不重复造已内置的 Context Meter 与 `.clarity-switch`）。
4. **全站 8 大场景微交互闭环**：覆及壳层与侧栏、`OnboardingWizard`、`NewTaskView` 吸底结算与就绪度门、`TaskDetailView` + `ResizableRightDock` + `PipelineStepList`、零滞后 `ProofreadTable`、等比暗房 `StylePreviewPanel`、`BatchView`、模板与 `config-modules/*` 及 `SettingsView`。

### 2.2 非目标（Non-Goals）
- 不修改任何 Rust 后端代码（`crates/core`、`src-tauri`）及 `src/bindings.ts`。
- 不引入任何第三方动画库或运行时 JS 弹簧物理引擎（主安装包保持 `<= 25 MB`）。
- 不实现 Wake Slider、Web Audio API 界面音效、全局 `--accent` 180ms 颜色缓动，也不在 `BatchView` 底部弹出第二个 `.btn-accent` 主按钮。
- 不重复创建 `TokenBreakdownBar.vue`（直接增强 `PipelineStepList.vue` 既有 4 段 Context Meter）。

### 2.3 反目标（Anti-Goals）
- **绝不**在 `ProofreadTable.vue` 的 `[data-testid="cue-row"]` 或 4 个行内控件上添加任何 CSS `transition`（必须保持 `transitionDuration === '0s'`，`UX-G2-1`）。
- **绝不**在 `StylePreviewPanel.vue` 的实时叠加字幕节点上添加 CSS `transition`（必须保持 `0s`，`UX-G2-2`）。
- **绝不**在 `ResizableRightDock.vue` 拖拽调宽期间（`body.is-resizing`）施加宽度/位移过渡，以免拖慢 `ResizeObserver` 暗房重算。
- **绝不**将过冲型 `linear(...)` 曲线用于 `opacity`（仅允许用于 `transform`）。
- **绝不**使用 `transition-all` / `transition: all`（`UI-Q2`）或 `< 12px` 文字（`UI-Q1`）。

---

## 3. 工程与测试硬约束

必须 100% 保持以下既有契约与门禁：
1. **UI 契约 A–E**：`ACCENT_PRESETS` 6 色与 `--accent` 即时写入不变；`SidebarNav` 配置区在历史区之上且 6 个 View 支持独立 `mount()`；保留 `style-template-select`、5 个导出格式选项与 `export-submit-btn`、`task-cost-header`、`task-cache-hit-rate`；`TargetLanguageSelector` 选 `'__custom__'` 同步显框并 `emit('')`；`SettingsView` 保留即时并发保存与 `save-settings-btn` `.btn-accent`。
2. **Layout v2 契约**：`App.vue` 视图承载层保持 `overflow-hidden`，流式区使用 `.fluid-scroll`（`scrollbar-gutter: stable`），3 处 `ResizableRightDock` 宽度持久化与双击复原不变。
3. **UX 门禁 `UX-G1 ~ UX-G6`**：Axe `wcag22aa` 零 `critical/serious` 违规、`ProofreadTable` 万条 DOM `< 80` 且行与 4 子控件 `0s`、预览字幕 `0s`、`reducedMotion <= 1ms`、`1024×680` × 4 语种零溢出与顶栏 `<= 56px`、4 语种 JSON 键集 100% 一致。
4. **Readiness & Onboarding 契约（`e2e/readiness-onboarding.spec.ts`）**：5 步向导 `1024×680` 零溢出、Axe 合规、`wizard-finish-btn` 点击后 `wizard` 立即卸载。

---

## 4. 技术路线选型

| 方案 | 做法摘要 | 结论 |
| :--- | :--- | :--- |
| **方案一：物理采样 CSS `linear()` 曲线 + `@supports` 渐进增强 + 4 个极薄 Vue 原语（选定）** | 离线求解阻尼谐振方程并固化于 `src/styles/motion.css`，以 `@supports (transition-timing-function: linear(0, 1))` 启用真弹簧、`cubic-bezier` 兜底，搭配 4 个零依赖原语 | **采用**：真弹簧物理手感 + 0 JS 运行时 + 0 包体积负担 + 天然服从 `UX-G3-1` |
| 方案二：引入第三方 JS 弹簧库（如 `@vueuse/motion`） | 运行时 JS 计算帧插值 | **拒绝**：增加包体积与 jsdom/E2E 异步竞态 |
| 方案三：仅使用 `cubic-bezier` 近似 | 单次过冲，无阻尼回拉 | **升级替换**：`linear()` 仅增加 ~350B CSS 即可获得显著更真实的物理微振收尾 |

---

## 5. 验收门禁清单

实施完成后须全量通过：
- `pnpm.cmd check:ui`（含 `UI-Q1 ~ UI-Q6` 与 `M-Q1`）
- `pnpm.cmd check:workflow -- --tier=L3`（`WF-Q1 ~ WF-Q4`）
- `pnpm.cmd typecheck`
- `pnpm.cmd test:unit`（含 `motion_primitives.spec.ts`、`ui_gate.spec.ts`、`gate_components.spec.ts`、`onboarding.spec.ts`、`readiness.spec.ts`、`i18n.spec.ts`）
- `pnpm.cmd test:e2e`（覆盖 `e2e/gates.spec.ts`、`e2e/ux-gates.spec.ts`、`e2e/readiness-onboarding.spec.ts`）
