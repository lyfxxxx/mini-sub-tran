# mini-sub-tran UI 布局与交互重构实施方案（v2.1 Final）

> **权威布局规范**：`docs/ui-layout-spec.md`  
> **基准原型**：`docs/prototypes/ui-layout-v2.html`（已按审核结论完成修正与去演示化）  
> **基准代码**：`main@79bc07c`（含 PR #1 `native` 清透风 + `G3-UI`、PR #2 渐进式 `G3-WF`、PR #3 UX Wave 1–4 规范与 `@axe-core/playwright` 门禁）  
> **特性分支**：`refactor/ui-layout-v2`（严禁修改 `crates/core`、`src-tauri` 与 `src/bindings.ts`）

---

## 0. 对旧版草案的审核与修正摘要

相对早期草案（`mini_sub_tran_ui (4).md`），本最终方案已修正以下 7 类关键偏差，确保**零功能丢失、零门禁回归**：

1. **对齐最新代码基线**：纳入 PR #2 按需 Worktree 策略与 PR #3 已落地的 UX Wave 1–4 能力（`quality.rs` 同源告警与过滤、IME 安全快捷键、`1024×680` 四语种窄窗防溢出、`@axe-core/playwright`、`engine-archive-guide`、非 Windows 权限修复命令、GPU 回退非阻断 Toast、`App.vue` 全局错误换行与快捷跳转）。
2. **补齐原型遗漏的核心业务功能**：
   - `TaskDetailView` 顶栏保留「暂停 / 继续运行」按钮与 `resume-overwrite-modal` 覆盖确认弹窗；
   - `PipelineStepList` 保留任务级 `task-global-context` 编辑框、节点实时进度/报错与脱敏日志；
   - `ProofreadTable` 保留可编辑起止时间码校验、`14px` 多行 `<textarea>`、双色 `danger/warning` 后端同源告警与全套快捷键；
   - `ModelsEnginesView` 保留 `LocalWhisperTab` 文件/CPU 回退拾取按钮与 `auto | cpu_only` 真实枚举，保留 `EnginesMirrorTab` 刷新按钮、FFprobe 仅手动导入、压缩包引导、非 Windows 权限修复命令及可折叠手动路径导入行；
   - `StylePreviewPanel` 保留真实后台导出任务进度列表（`export-job-*`）与本地化编码器标签；
   - `NewTaskView` 保留常驻外层 `media-dropzone`（有文件时仍可继续拖入）与 `probeFilesIsolated` 容错隔离。
3. **规避照搬原型触发的 5 项门禁失败**：
   - 严禁设置 `html { font-size: 13px }`（保持 `1rem = 16px`，避免 `text-xs` 缩成 `9.75px` 触发 `UI-Q11` 与 `UX-G1-2` 失败）；
   - `SidebarNav` 品牌徽章使用 Tailwind 类 `bg-accent text-accent-fg` 而非内联 `style="background-color:var(--accent)"`（避免 `UI-Q5` 拦截）；
   - `WorkflowPresetsView` 顶栏「新建模板」保持次级按钮，避免双 `.btn-accent` 违反 `UI-Q9`；
   - Context Meter「输出」图例文字使用满足 WCAG AA 的 `text-sky-700 dark:text-sky-300`（替代 `#0284C7`）；
   - `App.vue` 主内容外包层由 `overflow-y-auto` 改为 `flex-1 min-h-0 flex flex-col overflow-hidden`，确保吸底栏与贴边右栏通底等高生效。
4. **补全全部受影响的测试契约更新矩阵**（覆盖 `NewTaskView`、`BatchView`、`StylePreviewPanel`、`SettingsView` 4 组用例）。
5. **窄窗 `1024×680` 四语种适配**：保留侧栏 `w-[212px] xl:w-[236px]`、右栏最大宽度按 `42%` 视口钳制、顶栏元信息与右栏开关文字 `< xl` 响隐、导出 5 卡自适应折行。
6. **补齐技术计算口径**：`NewTaskView` 跳过省钱提示采用前端缓存最近一次启用态估算映射；Context Meter 4 段严格扣除 `cached_tokens` 与 `reasoning_tokens` 重叠；`SettingsView` WCAG 徽章复用 `useTheme.ts`。
7. **剔除 4 处原型调试控件**：侧栏宽度切换器、`NewTaskView` 演示数据按钮、`StylePreviewPanel` 模拟宽高比下拉框、`CloudAsrTab` 测试空态按钮。

---

## 1. 工程前提与不可妥协的红线（Guardrails）

1. **流程分级与分支策略（依据 `docs/development-workflow.md`）**
   - 改动范围超过 10 个前端文件，属 **`L3` 大型纯前端重构**。
   - **禁止直接在 `main` 上编辑**；统一在特性分支 `refactor/ui-layout-v2` 推进。若当前工作区存在用户未提交的 Rust/Mock 改动，**严禁覆盖、丢弃或混入本重构提交**。
   - **按需 Worktree**：默认直接在主仓特性分支开发；仅在用户明确要求或并行代理需要隔离时启用 `.worktrees/refactor-ui-layout-v2`。
   - 保持根目录 `AGENTS.md` `<= 40` 行。
2. **零后端与零重依赖红线**
   - **严禁修改** `crates/core/**`、`src-tauri/**`、`src/bindings.ts`；不引入新的第三方 UI 库、字体包或音频文件，保持主安装包 `<= 25 MB`。
3. **全套既有门禁 100% 兼容**
   - **`UI-Q1 ~ UI-Q11`**：零 `< 12px` 字号类（严禁改 `html` 根字号）；零 `transition-all` / `transition: all`；零 `uppercase` / `tracking-wide*`（仅自定义 Hex 输入框允许 `<!-- ui-gate-allow: hex-uppercase -->`）；`src/styles/theme.css` 保留全部既有核心 Token、语义色与动效变量及 `@media (prefers-reduced-motion: reduce)`；`SidebarNav.vue` 及 `role="tab"` 模板零实心 `var(--accent)` 填充；严禁暴露 `{{ node.kind }}` 与 `模拟模式` / `mock mode`；单屏 `<main>` 内可见 `.btn-accent <= 1`；`1024×680`（4 语种）、`1280×800`、`1920×1080` 零水平溢出，顶栏单行 `<= 56px`；4 语言 JSON 键集 100% 对齐。
   - **`UX-G1 ~ UX-G6`**：`@axe-core/playwright`（`wcag22aa`）核心视图 `critical` 与 `serious` 违规 `= 0`；所有时间码/费用/Token/计数绑定 `.tabular-nums`，`ProofreadTable` 原文/译文 `<textarea>` 为 `14px`（`text-sm`）；`ProofreadTable` `10,000` 条字幕真实 DOM `< 80` 行且行内零 CSS transition（`0s`）；`StylePreviewPanel` 叠加层零 CSS transition（`0s`）；`prefers-reduced-motion: reduce` 下核心交互控件过渡 `<= 1ms`；全部模态框具备 `role="dialog"`、`aria-modal="true"`、`aria-labelledby` 并接入 `useEscapeToClose.ts`；6 个 View 保持脱离 `App.vue` 独立 `mount(View)` 可运行。

---

## 2. HTML 原型裁剪边界（严禁带入生产代码的演示项）

| 原型位置 | 演示控件 | 生产处理方式 |
| :--- | :--- | :--- |
| Sidebar 底部 | 居中上限宽度切换器（`1080 / 1200 / 1280`） | **移除**；`--stage-max-w: 1200px` 写死为系统 Token |
| `NewTaskView` 顶栏 & 空态 | `+ 演示批量 (3 文件)`、`加载单文件演示`、`加载批量 3 文件演示` | **移除**；仅保留真实的「选择文件」「清空列表」 |
| `StylePreviewPanel` 预览顶栏 | `#st-aspect-sel` 原视频比例模拟下拉框 | **移除**；真实分辨率完全读取 `effectiveTask.media_probe.width / height`（缺失时回退 `1920×1080`） |
| `CloudAsrTab` 顶部 | `测试空态 / 恢复示例配置` 切换按钮 | **移除**；由真实 `configStore.asrProviders.length === 0 && !asrDraft.isNew` 驱动 |

> **Sidebar 顶栏浅色/深色快捷切换按钮（`quick-theme-btn`）**：属于真实实用功能，**予以保留**！点击时在 `light` 与 `dark` 间切换（读取 `useTheme().resolvedTheme.value === 'dark' ? 'light' : 'dark'`），调用 `applyTheme` 并持久化 `configStore.saveSettings(...)`。

---

## 3. 共享架构原语与基础层改造

### 3.1 `src/styles/theme.css` 与 `src/composables/useTheme.ts`
- **保留全部既有 Token**（不可修改/重命名 `theme.spec.ts` 断言的每一项 Token 值），**严禁修改 `html` 根 `font-size`**。
- **增量追加**布局与控件原语（零 `transition: all`）：
  - `:root` 增加 `--stage-max-w: 1200px;`、`--accent-ring: rgba(0, 122, 255, 0.28);`、`--shadow-float: 0 12px 32px rgba(0, 0, 0, 0.12), 0 2px 6px rgba(0, 0, 0, 0.06);`（Dark 模式对应加深 `--accent-ring` 与 `--shadow-float`）。
  - `useTheme.ts` 的 `writeThemeToDom` 增量写入 `--accent-ring`（`computeAccentSoft(normalized, resolved === 'dark' ? 0.36 : 0.28)`），不修改 `computeAccessibleForeground` / `computeAccessibleAccentText`。
  - 追加统一原子类：`.stage-inner`、`.fluid-scroll`（`overflow-y: auto; scrollbar-gutter: stable;`）、`.dock-resizer`、`.is-resizing`、`.color-box-wrap`、`.clarity-table`、`.clarity-details`、`.clarity-switch`（内部 `<input type="checkbox" class="sr-only">` 确保单测 `setValue` 与键盘焦点环兼容）。

### 3.2 `src/App.vue`（关键壳层改造）
- 保留全局错误横幅（`global-error-banner`、`global-error-message` 自动换行无 `truncate`、`error-goto-models-btn` 快捷跳转）与全局通知横幅（`global-notice` GPU 回退 Toast），两者添加 `shrink-0`。
- 将第 99 行 `<div class="flex-1 min-h-0 overflow-y-auto">` 改为 `<div class="flex-1 min-h-0 flex flex-col overflow-hidden">`，由 6 个 View 各自承担内部 `.fluid-scroll` 滚动。

### 3.3 `src/components/WorkspaceHeader.vue`
- 保留全部既有 Props（`title`, `subtitle`, `titleTestId`, `fullTitle`）与 Slots（`leading`, `meta`, `actions`）。
- 新增可选 Prop：`centered?: boolean`（默认 `true`）。
  - `centered = true`（用于 `NewTaskView`、`BatchView`、`ModelsEnginesView`、`SettingsView`）：外层 `header` 占满全宽并绘制底边 `hairline`，内部包裹 `.stage-inner` 实现与正文卡片三线对齐。
  - `centered = false`（用于带贴边右栏的 `TaskDetailView`、`WorkflowPresetsView`）：内部全宽 `px-4 xl:px-5`，使右栏开关按钮落在右栏正上方。
- 严格保持 `h-12`（`48px <= 56px`）单行不换行。

### 3.4 新增 `src/composables/useResizableDock.ts` + `src/components/ResizableRightDock.vue`
- **Props**：`storageKey: string`、`open: boolean`、`defaultWidth?: number`（`390` 或 `400`）、`minWidth?: number`（`300` 或 `320`）、`maxWidth?: number`（`580`）。
- **Emits**：`width-change(width: number)`、`reset-width(width: number)`。
- **核心约束**：
  1. 宽度限制 `[minWidth, Math.min(maxWidth, Math.max(minWidth, Math.floor(window.innerWidth * 0.42)))]`（防 `1024×680` 窄窗挤压中栏溢出）。
  2. 支持鼠标、触摸与键盘方向键调节（`role="separator"`、`aria-orientation="vertical"`、`tabindex="0"`），持久化至 `localStorage`，`onBeforeUnmount` 清理全局事件与 `body.is-resizing`。
  3. 双击分割线恢复 `defaultWidth` 并 emit `reset-width`。
  4. **单入口折叠规则**：内部不放关闭按钮，完全由所在视图顶栏最右侧开关控制。

### 3.5 新增 `src/components/NodeParamsForm.vue`
- 抽离 `PipelineStepList.vue` 与 `WorkflowPresetsView.vue` 重复的 LLM 节点参数表单：
  - Props：`node: PipelineNode`、`readonly: boolean`、`allModels: Array<{ id: string; label: string }>`、`showBuiltinBanner?: boolean`、`canRestoreDefault?: boolean`、`promptTestId?: string`。
  - Emits：`duplicate-preset`、`restore-default`。
  - 上半区：只读 Banner（含复制按钮）、节点名称、读写模式 + 执行策略（2 列，`smart_split` 禁用）、模型覆盖、业务规则提示词（含恢复默认与 `presets.promptVariablesHint`）。
  - 下半区（`<details class="clarity-details">` 默认折叠）：Temperature、批大小、并发数、单行最大字符数、思考模式开关。

---

## 4. 逐页改造细则（零功能丢失 + HTML 布局 1:1 映射）

### 4.1 `SidebarNav.vue`
- 保留 `w-[212px] xl:w-[236px]`、`nav-config-section` 在 `nav-history-section` 之上的 DOM 与 Y 坐标顺序。
- 品牌顶栏左侧图标使用 `bg-accent text-accent-fg`（禁用内联 `var(--accent)` 避开 `UI-Q5`）+ `whitespace-nowrap` 标题；右侧新增 `quick-theme-btn`（Light/Dark 快捷切换并持久化）。
- 历史任务区改用扁平导航行（无套框边框），保留批量折叠（`toggle-batch-*`）、点击批次标题进入批量总览（`history-batch-*`）、点击子任务或独立任务进入详情（`history-task-*`），使用 `8px` 语义圆点 + 副行语言对（无 `opacity-75`）。移除原型宽度切换器。

### 4.2 `NewTaskView.vue`
- **布局**：`flex-1 min-h-0 flex flex-col overflow-hidden` → `WorkspaceHeader`（`centered`）→ `.fluid-scroll > .stage-inner py-5 space-y-5` → 底部 `h-16` 吸底结算栏（`new-task-cost-summary`）。
- **顶栏**：挂载隐藏 `media-file-input`，右侧「选择文件」（`browse-files-btn`）与「清空列表」（`clear-files-btn`）。
- **单元卡 1（媒体文件区）**：外层 `<section data-testid="media-dropzone">` 常驻包裹空态与有文件表格，保证 Tauri `onDragDropEvent` 与 HTML5 拖放在任意状态均可继续拖入（`regression 12`）。有文件时渲染 `.clarity-card` + `.clarity-table`（`#` / 文件名 / 时长与分辨率或格式 / 音轨选择（仅多音轨渲染 `<select>`，单音轨纯文本）/ 移除），`>= 2` 文件时卡片头右侧行内显示 `batch-name-input`；保留 `probeFilesIsolated`、`filesEpoch`、`estimateSeq`。
- **单元卡 2（任务参数卡）**：12 列 3 等分单行（源语言 4 / `TargetLanguageSelector` 4 / 工作流模板 4 + 「编辑模板 →」），底部 `<details>` 折叠「视频背景与术语表（可选）」及状态胶囊，内部保留 `global-context-input`。
- **单元卡 3（处理流程预览卡）**：卡片头显示 `已启用 X / Y 步` 与口径胶囊（`单文件预估` / `{N} 个文件合计预估`）；内部扁平 `divide-y` 步骤行（`preview-node-${node.id}`），右侧显示 `cost-step-${node.id}` 与拨动开关（`toggle-node-${node.id}`）。**关闭态 LLM 节点**读取前端缓存的最近一次启用态估算映射（`cachedEnabledStepCostById`），显示绿色 `已跳过（省 $min+）`。
- **底部 64px 吸底结算栏**：左侧渲染 `cost-total-range`（仅在 `costSummary` 非空时渲染，支持多币种、未定价、`local_free`；空态显示 `t('cost.noData')` 保持 `regression 1`）、ASR 轨道胶囊与总 Token 区间；右侧唯一 `.btn-accent` `start-tasks-btn`。保留 `CostSummaryPopover.vue` 文件不删（已有独立单测）。

### 4.3 `BatchView.vue`
- **布局**：`flex-1 min-h-0 flex flex-col overflow-hidden` → `WorkspaceHeader`（`centered`，右侧唯一 `.btn-accent` `batch-export-btn`）→ `.fluid-scroll > .stage-inner py-5 space-y-5`。
- **单元卡 1（`batch-cost-summary`）**：3 列等宽指标条（批次总预估 | 已产生实际费用 | 总 Token 消耗），保留多币种汇总。
- **ToastBanner**：保留 `batch-export-notice`。
- **单元卡 2（结构化任务表）**：卡片头融合已勾选统计、`batch-select-all-btn`、`batch-clear-selection-btn`；表体 `.clarity-table` 6 列（勾选 / 文件名与规格 / 语言对 / 进度条 `done/total` / 状态胶囊 / 查看详情 `batch-open-*` + 暂停 `batch-pause-*` / 重试 `batch-retry-*`）。
- **批量导出弹窗（`batch-export-modal`）**：保留 `role="dialog"`、`aria-modal`、`aria-labelledby`、`useEscapeToClose`、`styleApplies` 与 `batch-export-style-select`；导出格式升级为 5 张平级单选卡（`batch-export-format-srt` / `ass` / `soft_sub_mkv` / `soft_sub_mp4` / `hard_sub_mp4`）。

### 4.4 `TaskDetailView.vue` & `PipelineStepList.vue`
- **`TaskDetailView.vue` 顶栏（`WorkspaceHeader :centered="false"`）**：
  - 左侧：`back-to-batch-btn`（仅 `batch_id` 存在时）+ `truncateMiddleFilename(task.title)`（`task-detail-title` + `:full-title`）+ `task-detail-status` + 语言对与时长（`< xl` 隐藏防 `1024×680` 溢出）。
  - 右侧：3 步 Segmented Tabs（`tab-pipeline` / `tab-proofread` / `tab-style`）+ **保留暂停/继续按钮（`task-pause-btn` / `task-resume-btn` 及 `resume-overwrite-modal` / `flushPendingSnapshot`）** + **统一右栏伸缩按钮**（`task-dock-toggle-btn`，`proofread` 下自动隐藏，`< xl` 隐藏文字仅留图标与 `:title` / `:aria-label`）。
- **`PipelineStepList.vue`（左中栏 `.stage-inner` + 右侧 `ResizableRightDock` 默认 `390px`）**：
  - **单元卡 1（`task-cost-header`）**：顶部 3 组 KPI + `cost-breakdown-toggle`；中部 **4 段式交互 Context Meter 横条 + 图例**（`regularInput = prompt - cached`、`cached`、`regularOutput = completion - thinking`、`thinking`，严格求和等于 `totalTokens`；悬停联动其余 3 段降透明 `opacity-30`；图例文字使用 WCAG AA 语义色）；底部展开态为 `.clarity-table` 分步明细（`cost-step-*`）。
  - **单元卡 2（流程步骤卡）**：卡片头含未保存提示、`add-smart-split-step-btn`、`add-llm-step-btn`、`save-as-preset-btn`、`save-snapshot-btn`（唯一 `.btn-accent`）；卡片头下方保留折叠 `<details>` 承载 **`task-global-context`**（保持清空发送 `""` 契约）；内部扁平 `divide-y` 步骤行（`step-card-*`、`inspect-step-*`、`step-status-*`、`step-toggle-*`、`move-up/down-*`、`delete-node-*`、`rerun-step-*`、`step-live-error-*`），点击选中并自动展开右栏。
  - **右侧 `ResizableRightDock`（`step-detail-panel`）**：顶部步骤标题 + `运行详情 | 节点参数` Tabs（固定阶段禁用参数 Tab）；运行详情保留加载态/空态防旧数据保护、元信息网格、Token 与缓存遥测、ASR 词/句级时间戳与语种徽章、`step-error-log`、`log_summary`、缓存路径复制、双栏输入/输出对比（`step-diff-comparison`）；节点参数复用 `NodeParamsForm.vue`（保留 `node-prompt-*`）；底部固定「从此步重跑」条；保留 `proofread-overwrite-modal` 与 `save-as-preset-modal`。

### 4.5 `ProofreadTable.vue`
- **全站唯一无卡片通栏工作表**：移除外层 `.clarity-card` 与内层圆角盒，根节点 `flex-1 min-h-0 flex flex-col overflow-hidden bg-app`。
- 顶部工具栏（`.stage-inner py-2.5`）：总数、搜索框（`proofread-search`）、质量筛选分段控件（`proofread-filter-all` / `proofread-filter-issues` 带 `:data-issue-count`）、质量与手工/已保存徽章、次级「保存校对」（`save-proofread-btn`）、唯一 `.btn-accent`「下一步：字幕样式与导出 →」（`proofread-next-style-btn`）及快捷键提示行（`proofread-shortcuts-hint`）。
- Sticky 表头 + 虚拟滚动体（`ROW_HEIGHT = 68`，`shallowRef`，`proofread-scroll-container` 带 `flex-1`）：**100% 保留**可编辑 `cue-start-*` / `cue-end-*` 校验气泡、`14px`（`text-sm`）多行 `<textarea>`、双色 `danger/warning` 左侧 `3px` 色条与 `cue-issue-*` 标签、行及子控件零 CSS `transition`、IME 安全快捷键与合并/删除操作。

### 4.6 `StylePreviewPanel.vue`
- **布局**：`flex-1 min-h-0 flex overflow-hidden` → 中栏（`.stage-inner h-full py-4 flex flex-col gap-4 overflow-hidden`）+ 右侧 `ResizableRightDock`（默认 `400px`，默认展开），左右严格等高。
- **中栏单元卡 1（`flex-1 min-h-0`）**：原视频真实比例暗房预览舞台（由 `media_probe.width / height` 驱动 `ResizeObserver` 计算等比尺寸，支持 `width`-only 回退与 `0.48` 兜底，零 `NaN`；零 `transition` 叠加层 `preview-primary-line` / `preview-secondary-line`；句切换 `‹` / `preview-cue-select` / `›` + 时间码 + `extract-frame-btn` + `precise-preview-btn`）。
- **中栏单元卡 2（`shrink-0`）**：5 张平级单选导出格式卡（`grid-cols-2 sm:grid-cols-3 xl:grid-cols-5`，`export-format-srt` / `ass` / `soft-mkv` / `soft-mp4` / `hard-mp4`）+ 样式/硬件编码器说明胶囊 + 唯一 `.btn-accent` `export-submit-btn` + `export-notice` + 实时后台导出任务进度列表（`export-job-*`）。
- **右侧 `ResizableRightDock`**：固定头 `style-template-select` + `style-template-name-input` / `save-style-template-btn`；滚动区含双语排布 4 段式 Segmented Control（`grid-cols-2 sm:grid-cols-4`）、对齐/底边距/行距、**主/副字幕正上方的 3 段式轨道切换器（`同时展开 | 仅主字幕 | 仅副字幕`）**及完整 8+8 项控件。

### 4.7 `WorkflowPresetsView.vue`
- 顶栏（`WorkspaceHeader :centered="false"`）：次级按钮「新建模板」（`create-preset-btn`，禁用 `.btn-accent`）+ 最右侧「节点参数」右栏伸缩按钮。
- 中栏（`.stage-inner`）：顶部横向模板选择条（`preset-item-${preset.id}` + 末尾 `+ 新建模板`）→ 基础信息单元卡（内置只读 Banner + 复制/常驻 `delete-preset-btn`/自定义保存 `save-preset-btn` 唯一 `.btn-accent`）→ 节点流水线单元卡（扁平 `divide-y`，`preset-node-${node.id}` 保留 `:aria-expanded`，支持 `add-smart-split-btn` / `add-node-btn` / 排序 / 删除 / 开关）。
- 右侧 `ResizableRightDock`（默认 `390px`）：固定阶段展示引导至「模型与引擎」说明卡，可配节点直接复用 `NodeParamsForm.vue`。

### 4.8 `ModelsEnginesView.vue`（拆分为壳组件 `<= 120` 行 + `src/components/models/` 5 个子组件）
1. `LlmProvidersTab.vue` + `LlmModelModal.vue`：顶部横向提供商卡条（+ `add-llm-provider-btn`）→ 12 列连接配置卡（`set-default-llm-btn` 仅非新建展示、`test-llm-btn`、`save-llm-btn` 唯一 `.btn-accent`）→ 模型与计价表 + 编辑/新增弹窗。
2. `CloudAsrTab.vue`：顶部横向提供商卡条（+ `add-asr-provider-btn`）→ 无提供商且非新建时显示 `empty-asr-providers` 空态并隐藏 `set-active-asr-btn`；有/新建态展示 12 列连接与计价卡（保留 `canSaveAsr` 校验与全部 `data-testid`）。
3. `LocalWhisperTab.vue`：环境就绪状态卡（保留 `local-whisper-binary-pick` / `local-whisper-cpu-binary-pick` / `local-whisper-model-pick` 与 `local-whisper-missing-hint`）→ 2 列推理配置卡（真实 `auto | cpu_only` 后端、步进线程 `1..64`、`save-local-whisper-btn` 唯一 `.btn-accent`）。
4. `EnginesMirrorTab.vue`：核心组件就绪清单表（FFmpeg / FFprobe 仅手动导入 / Whisper CLI 含 CPU 回退导入 / Whisper 模型）+ 刷新按钮 + H.264 编码器胶囊 + `engine-archive-guide` + 非 Windows `permission-fix-hint` + 可折叠 `<details>`（内含 `asset-sha256-input` 与手动路径导入行 `local-asset-path-input` / `local-asset-import-btn`）；下方为 12 列三等分对齐的下载镜像与代理卡（Label `h-5` 齐平 + `hf-mirror-quick-btn`）。

### 4.9 `SettingsView.vue`
- 顶栏（`WorkspaceHeader :centered="true"`）：`settings-unsaved-hint` + 唯一 `.btn-accent` `save-settings-btn`。
- 主体（`.stage-inner`）3 张单列分组卡（左侧说明 + `sm:w-[300px]` 右侧控件）：
  1. 语言与外观（`settings-ui-language`、`TargetLanguageSelector`、外观 3 段 Segmented、`accent-preset-*` / `accent-color-picker` / `accent-custom-hex` + 复用 `useTheme.ts` 计算的 WCAG AA 实时对比度徽章）；
  2. 导出与并发配置（默认导出目录 + 浏览、`.ASS | .SRT` 分段控件 `settings-default-export-format-ass/srt`、步进器 `1..16`、汇率、托盘保活）；
  3. 任务缓存空间（浅红警示底色 + 高对比度玫瑰红文字 + `clear-cache-btn`）。
- 保留并发保存锁（`activeSavePromise` / `pendingFlush` / `suppressWatchSync`）。

---

## 5. 测试契约更新矩阵与 i18n 新增键

### 5.1 须同步更新的既有测试（仅限因交互升级而改变的 4 处）

| 测试文件 | 用例 | 原断言 | 同步更新为 |
| :--- | :--- | :--- | :--- |
| `gate_components.spec.ts` & `e2e/gates.spec.ts` | `gate 2` / `e2e_single_video_pipeline_cost_and_step_detail` | `costSummary.getByTestId('cost-breakdown-toggle')` 与 `costSummary.getByTestId('cost-step-translate')` | 在 `new-task-cost-summary` 断言 `cost-total-range`，在流程预览卡断言 `cost-step-translate` 与关闭节点绿色省钱提示 |
| `gate_components.spec.ts` & `e2e/gates.spec.ts` | `gate 4` / `e2e_batch_upload_drilldown_and_batch_export` | `batch-export-target-select` `.selectOption('hard_sub_mp4')` | 点击 `batch-export-format-hard_sub_mp4` 平级单选卡再点 `batch-export-submit-btn` |
| `gate_components.spec.ts` & `e2e/gates.spec.ts` | `gate 11` / `regression 8` / `Task 5` / `e2e_style_frame_preview_and_export` | 直接点击 `export-ass-btn` / `export-hard-mp4-btn` | 先点选 `export-format-ass` / `export-format-hard-mp4`，再点击唯一 `.btn-accent` `export-submit-btn` |
| `gate_components.spec.ts` | `Task 4 SettingsView` | 查找含 `option[value="srt"]` 的 `<select>` | 点击 `settings-default-export-format-srt` 分段按钮并断言 `settings-unsaved-hint` |

> 完成 Phase 4 后同步更新 `docs/ux-design-system.md` 第 1 节第 4 行备注（记录 5 平级格式单选卡 + 1 动态主 CTA）。

### 5.2 新增 i18n 键（4 套语言文件 100% 同步）
- `nav.toggleTheme`
- `dock.toggleNodeDetail` / `dock.toggleStyleParams` / `dock.toggleNodeParams` / `dock.expand` / `dock.collapse` / `dock.resizerTitle` / `dock.resetWidthToast`
- `newTask.scopeSingle` / `newTask.scopeBatch` / `newTask.enabledSteps` / `newTask.skippedSavedHint` / `newTask.skipped` / `newTask.requiredStep` / `newTask.glossaryFilled` / `newTask.glossaryEmpty` / `newTask.asrLocalFree` / `newTask.asrCloudPaid` / `newTask.batchQueueBadge` / `newTask.startBatchWithCount`
- `taskDetail.meter.input` / `taskDetail.meter.cache` / `taskDetail.meter.output` / `taskDetail.meter.thinking` / `taskDetail.tabs.runInfo` / `taskDetail.tabs.nodeParams` / `taskDetail.upstreamCacheReuse` / `taskDetail.advancedTuning`
- `styleExport.liveSyncBadge` / `styleExport.prevCue` / `styleExport.nextCue` / `styleExport.originalRatioBadge` / `styleExport.selectFormatTitle` / `styleExport.equalPeerHint` / `styleExport.trackMode.both` / `styleExport.trackMode.primary` / `styleExport.trackMode.secondary` / `styleExport.formats.{srt,ass,soft_sub_mkv,soft_sub_mp4,hard_sub_mp4}.{title,sub,pill,desc,cta}`
- `models.editModel` / `models.saveModel` / `models.cloudBilledBadge` / `models.manualPathImport` / `models.coreComponentsTitle` / `models.coreComponentsHint` / `models.threadsHint`
- `settings.instantBadge` / `settings.manualSaveBadge` / `settings.wcagBtnBadge` / `settings.wcagTextBadge` / `settings.decreaseConcurrency` / `settings.increaseConcurrency`

---

## 6. 分阶段实施顺序与最终验收命令

1. **Phase 0**：确认在 `refactor/ui-layout-v2` 分支，运行 `pnpm.cmd check:workflow`。
2. **Phase 1（全局壳层与共享原语）**：`theme.css`、`useTheme.ts`、`App.vue`、`WorkspaceHeader.vue`、`useResizableDock.ts`、`ResizableRightDock.vue`、`NodeParamsForm.vue`、4 套 locale 新增键。
3. **Phase 2（侧栏、新建任务、批量队列）**：`SidebarNav.vue`、`NewTaskView.vue`、`BatchView.vue` 及对应单测/E2E。
4. **Phase 3（任务详情、处理流程与无卡片校对）**：`TaskDetailView.vue`、`PipelineStepList.vue`、`ProofreadTable.vue`。
5. **Phase 4（字幕样式预览与平级导出）**：`StylePreviewPanel.vue`、对应单测/E2E 与 `docs/ux-design-system.md` 备注。
6. **Phase 5（工作流模板、模型与引擎拆分、应用设置）**：`WorkflowPresetsView.vue`、`ModelsEnginesView.vue`（拆为 `src/components/models/*` 5 文件）、`SettingsView.vue` 及对应单测。
7. **Phase 6（全量门禁与双端抽检）**：

```powershell
pnpm.cmd check:ui
pnpm.cmd check:workflow -- --tier=L3
pnpm.cmd typecheck
pnpm.cmd test:unit
pnpm.cmd test:e2e
pnpm.cmd build
```
