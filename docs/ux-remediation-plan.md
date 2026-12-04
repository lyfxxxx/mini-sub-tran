# mini-sub-tran UX 整改实施方案

> **配套基准文档**
> - **UX 设计规范与审计**：[ux-design-system.md](file:///d:/workspace/mini-sub-tran/docs/ux-design-system.md)
> - **UI 视觉基准**：[ui-design-system.md](file:///d:/workspace/mini-sub-tran/docs/ui-design-system.md)
> - **开发流程与门禁**：[development-workflow.md](file:///d:/workspace/mini-sub-tran/docs/development-workflow.md)

---

## 1. 整改目标、增量边界与不可破坏红线

### 1.1 整改目标
以 [ux-design-system.md](file:///d:/workspace/mini-sub-tran/docs/ux-design-system.md) 为唯一交互与体验基准，分 4 个独立可验收的批次（Wave 1 → Wave 4）解决现行实现（`main@fd86f30`）中的 **11 项 UX 缺口（4 项 P0 + 4 项 P1 + 3 项 P2）**，同时 **100% 保持既有 `G3-UI` / `G3-WF`、Vitest 与 Playwright E2E 门禁全绿**。

### 1.2 Rust / Tauri 最小增量边界
本轮已获批准进行最小范围的只读评估与事件标记增量，严格遵守以下工程红线：
1. **`crates/core` 零 Tauri 依赖（`G1-1`）**：`crates/core` 严禁引入任何 `tauri*` crate。
2. **向后兼容序列化**：`AsrOutput` 与 `NodeRunRecord` 新增 `gpu_fallback_to_cpu: bool` 字段时，必须标注 `#[serde(default)]`，保证既有 SQLite 历史记录与 JSON 快照反序列化零破坏。
3. **只读评估边界**：新增 `evaluate_proofread_quality` Tauri 命令仅调用 `mini_sub_core::evaluate_subtitle_quality` 返回 `SubtitleQualityReport`，严禁修改任务状态、写盘或变更缓存。
4. **TypeScript 绑定同步**：`src/bindings.ts` 由 `tauri-specta` 导出并与 Rust 严格一致，通过 `cargo test -p mini-sub-tran-app` 契约校验；`src/mocks/tauriMock.ts` 同步提供等效模拟实现。

### 1.3 不可破坏的既有前端测试契约
1. **主题引擎导出与预设契约**（`theme.spec.ts`）：保留 `ACCENT_PRESETS` 6 色及精确 Hex、`computeAccessibleForeground('#007AFF') === '#ffffff'`、`computeAccentSoft('#007AFF') === 'rgba(0, 122, 255, 0.14)'`，`applyTheme` 写入的 `--accent` 必须等于归一化后的输入 Hex。
2. **侧栏顺序与独立 View `mount()`**（`gate_components.spec.ts` & `e2e/gates.spec.ts`）：`[data-testid="nav-config-section"]` 在 DOM 与 Y 坐标上严格位于 `[data-testid="nav-history-section"]` 之上；6 个 View 保持脱离 `App.vue` 独立 `mount()` 能力。
3. **样式预览、导出与任务费用标识**（`e2e/gates.spec.ts`）：保留 `[data-testid="style-template-select"]`、全部 5 个导出按钮 `export-*-btn`、`[data-testid="task-cost-header"]` 与 `[data-testid="task-cache-hit-rate"]`。
4. **`TargetLanguageSelector` 契约**（`gate_components.spec.ts`）：选 `'__custom__'` 时立即渲染自定义输入框并触发 `update:modelValue` 为 `''`。
5. **设置页保存按钮与并发保护**（`gate_components.spec.ts` & `e2e/gates.spec.ts`）：保留 `[data-testid="save-settings-btn"]` 的 `.btn-accent` 样式及并发保存锁。

---

## 2. 11 项 UX 问题整改总台账（`UX-01 ~ UX-11`）

| 编号 | 优先级 | 问题概述 | 涉及文件与行号 | 所属批次 | 量化验收标准 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **UX-01** | **P0** | 校对表未接入后端 `quality.rs` 质量告警与需关注过滤 | [proofread.rs](file:///d:/workspace/mini-sub-tran/src-tauri/src/commands/proofread.rs#L64-L113)、[ProofreadTable.vue](file:///d:/workspace/mini-sub-tran/src/components/ProofreadTable.vue#L328-L595) | **Wave 2** | 左侧 `3px` 语义色条 + `全部 / 仅看需关注 (N)` 分段过滤；`N` 与后端 `quality.rs` 一致率 `100%` |
| **UX-02** | **P0** | 校对表缺失效率快捷键，虚拟滚动行内子控件绑定了 CSS transition | [ProofreadTable.vue](file:///d:/workspace/mini-sub-tran/src/components/ProofreadTable.vue#L473-L555) | **Wave 2** | 行内 `<input>/<textarea>` `transitionDuration === '0s'`；正文 `14px`；IME 安全快捷键全通 |
| **UX-03** | **P0** | `1024×680` / `980×640` 窄窗下 `TaskDetailView` 顶栏挤压风险，E2E 未测四语种窄窗 | [SidebarNav.vue](file:///d:/workspace/mini-sub-tran/src/components/SidebarNav.vue#L85)、[TaskDetailView.vue](file:///d:/workspace/mini-sub-tran/src/views/TaskDetailView.vue#L135-L220) | **Wave 1** | `1024×680` × 4 语种 `scrollWidth <= clientWidth`，顶栏高度 `<= 56px` |
| **UX-04** | **P0** | 缺失 `@axe-core/playwright` 及 `UX-G1-2 / G2-1 / G2-2 / G3-1` 运行时门禁 | [package.json](file:///d:/workspace/mini-sub-tran/package.json#L26-L40)、[e2e/gates.spec.ts](file:///d:/workspace/mini-sub-tran/e2e/gates.spec.ts) | **Wave 4** | Axe `wcag22aa` `critical/serious = 0`；万条 DOM `< 80`；预览 `0s`；`reducedMotion <= 1ms` |
| **UX-05** | **P1** | 外部引擎下载缺压缩包行内引导与非 Windows 权限/隔离修复命令 | [ModelsEnginesView.vue](file:///d:/workspace/mini-sub-tran/src/views/ModelsEnginesView.vue#L1548-L1603) | **Wave 3** | 下载按钮下方有解压导入提示；非 Windows 权限失败按需渲染一键复制 `chmod +x` / `xattr -cr` |
| **UX-06** | **P1** | 全局错误横幅单行截断且多条错误缺失三段式修复动作 | [App.vue](file:///d:/workspace/mini-sub-tran/src/App.vue#L42-L60)、[zh-CN.json](file:///d:/workspace/mini-sub-tran/src/locales/zh-CN.json#L513-L527) | **Wave 3** | 横幅取消 `truncate` 完整换行展示；4 语言 `errors.*` 三段式；高频错误附快捷跳转 |
| **UX-07** | **P1** | 本地 Whisper GPU 回退 CPU 静默发生，缺少非阻断 Toast 提示 | [local.rs](file:///d:/workspace/mini-sub-tran/crates/core/src/asr/local.rs#L147-L165)、[events.rs](file:///d:/workspace/mini-sub-tran/src-tauri/src/events.rs) | **Wave 3** | `gpu_fallback_to_cpu: true` 透传至前端并弹出非阻断 `warning` `ToastBanner` |
| **UX-08** | **P1** | 顶部文件名尾部截断丢失扩展名与集数后缀 | [WorkspaceHeader.vue](file:///d:/workspace/mini-sub-tran/src/components/WorkspaceHeader.vue#L15-L21) | **Wave 1** | 超长文件名采用中间截断保留扩展名/后缀，并带完整 `:title` |
| **UX-09** | **P2** | 确认弹窗缺少 `Escape` 关闭与 `aria-labelledby` | [TaskDetailView.vue](file:///d:/workspace/mini-sub-tran/src/views/TaskDetailView.vue#L256-L299)、[PipelineStepList.vue](file:///d:/workspace/mini-sub-tran/src/components/PipelineStepList.vue)、[BatchView.vue](file:///d:/workspace/mini-sub-tran/src/views/BatchView.vue) | **Wave 1** | 所有模态框支持 `Escape` 关闭并绑定 `role="dialog" aria-modal="true" aria-labelledby` |
| **UX-10** | **P2** | 语义状态色与动效时长未 Token 化 | [theme.css](file:///d:/workspace/mini-sub-tran/src/styles/theme.css#L1-L58) | **Wave 1** | 补齐 `--color-success/warning/danger/info` 与 `--dur-*` / `--ease-out-expo` |
| **UX-11** | **P2** | 批量拖入多文件时单文件无音轨报错影响同批其他文件 | [NewTaskView.vue](file:///d:/workspace/mini-sub-tran/src/views/NewTaskView.vue#L147-L183) | **Wave 3** | 单文件探测失败隔离提示文件名，其余合法文件正常入列 |

---

## 3. 分批次可执行整改方案（Wave 1 ~ Wave 4）

### Wave 1：Token 增量、文件名中间截断、窄窗防溢出与弹窗无障碍（纯前端）

#### Task 1.1：语义色与动效 Token 增量补齐
- **改动文件**：[src/styles/theme.css](file:///d:/workspace/mini-sub-tran/src/styles/theme.css)、[tailwind.config.ts](file:///d:/workspace/mini-sub-tran/tailwind.config.ts)
- **具体步骤**：
  1. 在 `theme.css` `:root` 与 `:root[data-theme='dark']` 中增量补充 `--color-success`、`--color-warning`、`--color-danger`、`--color-info` 以及 `--dur-instant: 90ms`、`--dur-fast: 150ms`、`--dur-normal: 220ms`、`--ease-out-expo: cubic-bezier(0.22, 1, 0.36, 1)`（保持既有 12 项核心 Token 与 `UI-Q4` 完全不变）。
  2. 在 `tailwind.config.ts` 中按需映射语义色变量，供校对告警色条与提示复用。

#### Task 1.2：文件名中间截断与 `WorkspaceHeader` / 窄窗布局加固
- **改动文件**：[src/utils/format.ts](file:///d:/workspace/mini-sub-tran/src/utils/format.ts)、[src/components/WorkspaceHeader.vue](file:///d:/workspace/mini-sub-tran/src/components/WorkspaceHeader.vue)、[src/components/SidebarNav.vue](file:///d:/workspace/mini-sub-tran/src/components/SidebarNav.vue)、[src/views/TaskDetailView.vue](file:///d:/workspace/mini-sub-tran/src/views/TaskDetailView.vue)
- **具体步骤**：
  1. 在 `src/utils/format.ts` 新增 `truncateMiddleFilename(name: string, maxChars = 36): string`，超长时保留前缀与尾部后缀/扩展名（如 `2026_Conference_…_EP12.mp4`）。
  2. `WorkspaceHeader.vue` 新增可选 prop `fullTitle?: string`（默认回退 `title`）绑定 `:title="fullTitle ?? title"`；`TaskDetailView.vue` 传入中间截断后的显示标题与完整 `:full-title="task.title"`。
  3. `SidebarNav.vue` 侧栏宽度改为 `w-[212px] xl:w-[236px]`。
  4. `TaskDetailView.vue` 顶栏中，语言对与时长徽章从 `< xl` 窄窗中折叠隐藏（改为 `hidden xl:inline-flex`），避免与 3 步 Segmented Tabs + 启停按钮在 `1024×680` 四语种下争夺横向空间。

#### Task 1.3：全站弹窗 `Escape` 关闭与 ARIA 闭环
- **改动文件**：[src/views/TaskDetailView.vue](file:///d:/workspace/mini-sub-tran/src/views/TaskDetailView.vue)、[src/components/PipelineStepList.vue](file:///d:/workspace/mini-sub-tran/src/components/PipelineStepList.vue)、[src/views/BatchView.vue](file:///d:/workspace/mini-sub-tran/src/views/BatchView.vue)
- **具体步骤**：
  1. 为重跑覆盖确认弹窗、另存模板弹窗、批量导出弹窗统一补充 `aria-labelledby` 指向标题 `<h3>` id。
  2. 在弹窗打开期间监听 `window` `keydown` `Escape`（且未在禁用/提交中），触发关闭回调并清理监听。

---

### Wave 2：后端质量评估增量接入 + `ProofreadTable` 零过渡 / 告警 / 过滤 / 快捷键

#### Task 2.1：暴露只读 `evaluate_proofread_quality` 命令与前端绑定
- **改动文件**：[src-tauri/src/commands/proofread.rs](file:///d:/workspace/mini-sub-tran/src-tauri/src/commands/proofread.rs)、[src-tauri/src/lib.rs](file:///d:/workspace/mini-sub-tran/src-tauri/src/lib.rs)、[src/bindings.ts](file:///d:/workspace/mini-sub-tran/src/bindings.ts)、[src/api/client.ts](file:///d:/workspace/mini-sub-tran/src/api/client.ts)、[src/mocks/tauriMock.ts](file:///d:/workspace/mini-sub-tran/src/mocks/tauriMock.ts)
- **具体步骤**：
  1. 在 `proofread.rs` 新增 `#[tauri::command] #[specta::specta] pub async fn evaluate_proofread_quality(state, task_id: String, doc: Option<SubtitleDocument>) -> Result<SubtitleQualityReport, CoreErrorPayload>`：加载 `task` 获取 `target_language`，若 `doc` 为 `None` 则加载任务当前字幕文档，调用 `mini_sub_core::evaluate_subtitle_quality(&effective_doc, &task.target_language, &[], None)` 返回报告。
  2. 在 `lib.rs` `collect_commands!` 注册该命令，运行 `cargo test -p mini-sub-tran-app` 同步更新 `src/bindings.ts`。
  3. 在 `api/client.ts` 与 `mocks/tauriMock.ts` 补齐 `evaluateProofreadQuality` 方法（Mock 实现与 `quality.rs` 核心规则对齐：时间重叠、倒挂、空译文、LLM 围栏/前缀泄露、超长行、超高 CPS）。

#### Task 2.2：`ProofreadTable.vue` 虚拟滚动零动画、质量告警与效率快捷键
- **改动文件**：[src/components/ProofreadTable.vue](file:///d:/workspace/mini-sub-tran/src/components/ProofreadTable.vue)、[src/locales/{zh-CN,zh-TW,en-US,ja-JP}.json](file:///d:/workspace/mini-sub-tran/src/locales/zh-CN.json)
- **具体步骤**：
  1. **虚拟滚动零过渡与排版**：移除 `[data-testid="cue-row"]` 内部 `<input>` / `<textarea>` 的 `transition-[background-color,border-color] duration-150`；原文/译文 `<textarea>` 字号从 `text-[13px]` 升至 `text-sm`（`14px`），`ROW_HEIGHT` 调整为 `68`；时间码与行号保留 `.tabular-nums`。
  2. **质量告警联动**：组件挂载/切换任务时调用 `apiClient.evaluateProofreadQuality`，本地编辑后 `300ms` 防抖重算，保存后同步刷新；汇总每条 `cue.id` 的告警列表（区分为高危 `danger` 与可读性 `warning`），在行左侧渲染 `border-l-[3px]` 语义色条及紧凑原因标签。
  3. **需关注分段过滤**：工具栏新增相连分段切换 `全部条目` / `仅看需关注 (N)`（`data-testid="proofread-filter-all"` / `data-testid="proofread-filter-issues"`），`N` 严格等于后端报告中受影响去重字幕行数；搜索与告警过滤可叠加。
  4. **IME 安全快捷键**：
     - `Cmd/Ctrl + S`：触发 `saveChanges()`；
     - `Cmd/Ctrl + F`：聚焦并选中 `[data-testid="proofread-search"]`；
     - `Alt + ArrowDown` / `Alt + ArrowUp`：跳转至下一条/上一条告警行，调用 `rowVirtualizer.value.scrollToIndex(...)` 并在 `nextTick` 后聚焦其 `[data-testid="cue-target-${id}"]`；
     - 译文 `<textarea>` 内 `Enter`（`!e.isComposing && !e.shiftKey`）与 `Tab` / `Shift+Tab`：移动焦点至下一条/上一条译文框（自动滚动到可视区）。

---

### Wave 3：三段式错误文案、错误横幅重构、引擎引导与 GPU 回退提示

#### Task 3.1：三段式错误文案与全局错误横幅重构
- **改动文件**：`src/locales/{zh-CN,zh-TW,en-US,ja-JP}.json`、[src/App.vue](file:///d:/workspace/mini-sub-tran/src/App.vue)、[src/views/NewTaskView.vue](file:///d:/workspace/mini-sub-tran/src/views/NewTaskView.vue)
- **具体步骤**：
  1. 梳理 4 语言包 `errors.*`，确保每条均包含「发生了什么 + 具体原因 + 可执行修复动作」（保留既有 `{detail}` 占位符与 `i18n.spec.ts` 校验）。
  2. `App.vue` 全局错误横幅去除 `truncate`，改为 `break-words leading-relaxed` 完整显示；对 `ffmpeg_missing` / `unsupported_asr_no_timestamps` 渲染快捷「前往模型与引擎」按钮。
  3. `NewTaskView.vue` `addMediaPaths` 逐个或分组隔离 `probeFiles` 失败项，合法文件正常加入 `selectedFiles`，失败文件聚合报错并列出具体文件名。

#### Task 3.2：外部引擎压缩包行内引导与非 Windows 权限修复命令
- **改动文件**：[src/views/ModelsEnginesView.vue](file:///d:/workspace/mini-sub-tran/src/views/ModelsEnginesView.vue)、`src/locales/*.json`
- **具体步骤**：
  1. 在「按需下载」按钮组正下方添加精简行内引导：明确提示 `.bin` 模型自动注册，`.zip` / `.tar.gz` 压缩包需解压后通过下方「手动导入本地文件」选择可执行文件。
  2. 在非 Windows 环境下，当资产导入或执行报错包含权限/隔离特征（`permission denied` / `EACCES` / `operation not permitted` / `quarantine`）时，在错误提示下方按需渲染带一键复制按钮的 `chmod +x "<path>"`（macOS 附 `xattr -cr "<path>"`）命令块。

#### Task 3.3：本地 Whisper GPU 回退 CPU 非阻断 Toast
- **改动文件**：[crates/core/src/asr/trait_def.rs](file:///d:/workspace/mini-sub-tran/crates/core/src/asr/trait_def.rs)、[crates/core/src/asr/local.rs](file:///d:/workspace/mini-sub-tran/crates/core/src/asr/local.rs)、[crates/core/src/asr/cloud.rs](file:///d:/workspace/mini-sub-tran/crates/core/src/asr/cloud.rs)、[crates/core/src/models/task.rs](file:///d:/workspace/mini-sub-tran/crates/core/src/models/task.rs)、[crates/core/src/pipeline/runner.rs](file:///d:/workspace/mini-sub-tran/crates/core/src/pipeline/runner.rs)、[src/bindings.ts](file:///d:/workspace/mini-sub-tran/src/bindings.ts)、[src/stores/useAppStore.ts](file:///d:/workspace/mini-sub-tran/src/stores/useAppStore.ts)、[src/App.vue](file:///d:/workspace/mini-sub-tran/src/App.vue)
- **具体步骤**：
  1. `AsrOutput` 与 `NodeRunRecord` 新增 `#[serde(default)] pub gpu_fallback_to_cpu: bool`。
  2. `LocalWhisperEngine::transcribe_impl` 在 GPU/Vulkan 二进制失败并成功回退至 `self.cpu_bin` 时置 `gpu_fallback_to_cpu = true`；`PipelineRunner` 将其写入 `NodeRunRecord` 并随 `NodeStatusEvent` 推送。
  3. 前端 `useAppStore` 监听到 `record.gpu_fallback_to_cpu === true` 时触发非阻断 `ToastBanner`（`tone="warning"`）提示已自动回退 CPU 继续执行。

---

### Wave 4：自动化 UX 门禁全量接入与回归验证

#### Task 4.1：接入 `@axe-core/playwright` 与扩展单测
- **改动文件**：[package.json](file:///d:/workspace/mini-sub-tran/package.json)（仅 `devDependencies`）、[src/__tests__/theme.spec.ts](file:///d:/workspace/mini-sub-tran/src/__tests__/theme.spec.ts)、[src/__tests__/gate_components.spec.ts](file:///d:/workspace/mini-sub-tran/src/__tests__/gate_components.spec.ts)
- **具体步骤**：
  1. `pnpm.cmd add -D @axe-core/playwright`（`BypassSandbox: true` 按 Windows pnpm 规则执行，不影响生产包体积）。
  2. `gate_components.spec.ts` 新增：
     - `ProofreadTable` 质量告警色条、过滤计数 `N` 与后端评估一致、`Enter`/`Alt+Down` 快捷键与 IME 组合输入保护；
     - 前端错误脱敏检查（确保 `CoreErrorPayload` 渲染不回显明文 Key）；
     - `ModelsEnginesView` 压缩包引导文本与非 Windows 权限修复命令按需渲染。

#### Task 4.2：新增 Playwright `e2e/ux-gates.spec.ts` 并扩展 `e2e/gates.spec.ts`
- **改动文件**：`e2e/ux-gates.spec.ts`、[e2e/gates.spec.ts](file:///d:/workspace/mini-sub-tran/e2e/gates.spec.ts)
- **具体步骤**：
  1. **UX-G1-2**：断言 `[data-testid*="timecode"]` / `[data-testid*="cost"]` / `[data-testid*="token"]` 计算 `fontVariantNumeric` 包含 `tabular-nums`，校对正文 `>= 14px`。
  2. **UX-G1-3**：使用 `AxeBuilder({ page }).withTags(['wcag22aa'])` 扫描核心视图（新建任务、工作流模板、模型与引擎、应用设置、任务详情 3 页签），断言 `critical` 与 `serious` 违规为 `0`。
  3. **UX-G2-1**：向校对表注入 `10,000` 条字幕，断言 `[data-testid="cue-row"]` DOM 节点数 `< 80`，且行及内部 `<input>/<textarea>` `transitionDuration === '0s'`。
  4. **UX-G2-2**：断言 `StylePreviewPanel` 叠加文字节点 `transitionDuration === '0s'`。
  5. **UX-G3-1**：在 `page.emulateMedia({ reducedMotion: 'reduce' })` 下断言核心交互元素 `transitionDuration <= 1ms`。
  6. **UX-G5-1**：断言 `ProofreadTable` 告警过滤计数 `N` 与后端返回报告完全一致。
  7. **UX-G6-1**：在 `1024×680` 视口遍历核心页面与 4 套 UI 语言（`zh-CN` / `zh-TW` / `en-US` / `ja-JP`），断言 `scrollWidth <= clientWidth` 且顶栏高度 `<= 56px`。

---

## 4. 测试契约与回归防线矩阵

| 测试套件 | 覆盖门禁 | 关联批次 |
| :--- | :--- | :--- |
| [src/__tests__/theme.spec.ts](file:///d:/workspace/mini-sub-tran/src/__tests__/theme.spec.ts) | `UI-Q7`、`UX-G1-1` | Wave 1, 4 |
| [src/__tests__/i18n.spec.ts](file:///d:/workspace/mini-sub-tran/src/__tests__/i18n.spec.ts) | `UX-G6-1`（4 语言键对齐与三段式占位符） | Wave 2, 3 |
| [src/__tests__/gate_components.spec.ts](file:///d:/workspace/mini-sub-tran/src/__tests__/gate_components.spec.ts) | 侧栏顺序、校对告警/快捷键、脱敏、压缩包引导 | Wave 1–4 |
| `cargo test -p mini-sub-core` & `cargo test -p mini-sub-tran-app` | `G1-1`、`UX-G4-1`（脱敏）、`UX-G5-1`（`quality.rs`）、`specta` 绑定一致 | Wave 2, 3 |
| [e2e/gates.spec.ts](file:///d:/workspace/mini-sub-tran/e2e/gates.spec.ts) & `e2e/ux-gates.spec.ts` | `UI-Q9~Q11`、`UX-G1-2`、`UX-G1-3`、`UX-G2-1/2`、`UX-G3-1`、`UX-G4-1`、`UX-G5-1`、`UX-G6-1` | Wave 1–4 |

---

## 5. 验收命令与多视口巡检矩阵

### 5.1 全量自动化验收命令（Windows）
```powershell
pnpm.cmd check:ui
pnpm.cmd check:workflow
pnpm.cmd typecheck
pnpm.cmd test:unit
pnpm.cmd test:e2e
cargo test -p mini-sub-core
cargo test -p mini-sub-tran-app
```

### 5.2 多视口与四语种巡检矩阵
- **视口覆盖**：`1024 × 680`（最小兼容门禁）、`1280 × 800`（标准笔记本）、`1920 × 1080`（桌面宽屏）。
- **语种覆盖**：`zh-CN`、`zh-TW`、`en-US`、`ja-JP`。
- **关键巡检项**：
  - [x] 顶栏固定 `48px` 单行不换行，超长文件名中间保留后缀，零横向溢出。
  - [x] 校对表左侧 `3px` 告警色条、`全部 / 仅看需关注 (N)` 过滤与全套快捷键流畅可用；万条字幕滚动作零卡顿。
  - [x] 错误横幅完整展示三段式文案并可直达修复页；GPU 回退 CPU 弹出非阻断警告 Toast。
  - [x] 压缩包下载项行内提示清晰；非 Windows 权限报错按需展示一键复制修复命令。
