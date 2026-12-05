# mini-sub-tran UX 设计规范与现行实现审计

> **文档来源与基准**
> - **参考输入**：[mini_sub_tran_ux_agent.md](file:///d:/downloads/mini_sub_tran_ux_agent.md)
> - **UI 视觉基准**：[ui-design-system.md](file:///d:/workspace/mini-sub-tran/docs/ui-design-system.md)（`native` 原生清透风 + `G3-UI` 静态与运行时门禁）
> - **开发流程基准**：[development-workflow.md](file:///d:/workspace/mini-sub-tran/docs/development-workflow.md)（Superpowers + Worktree + `G3-WF`）
> - **代码审计基准**：`main@fd86f30` 全量前后端源码（`src/**`、`crates/core/src/**`、`src-tauri/src/**`、`e2e/**`、`scripts/**`）

---

## 1. 定位与参考文档取舍决策

`mini-sub-tran` 是基于 Tauri 2 + Vue 3 + Rust 的轻量跨平台桌面双语字幕生成与合成工作台。PR #1（`feat/ui-redesign`）已完成视觉重塑与 `UI-Q1 ~ UI-Q11` 门禁落地。为避免推倒重来或引入与桌面窄窗/测试契约冲突的方案，本规范对参考文档（[mini_sub_tran_ux_agent.md](file:///d:/downloads/mini_sub_tran_ux_agent.md)）逐项作出如下取舍决策：

| 议题 | 参考文档方案 | 现行 UI 规范 / 实现 | 本项目最终规范决策与理由 |
| :--- | :--- | :--- | :--- |
| **1. 设计 Token 与色板** | 重命名为 `--bg-canvas: #F8F9FA`、暗色 `#121316`、默认蓝 `#2563EB`、`color-mix()` | 已确立 Apple `native` 清透风（Light `#FFFFFF / #F5F5F7`、Dark `#1C1C1E / #242426 / #2C2C2E`、默认蓝 `#007AFF`），并动态派生 `--accent-text` / `--active-bg` / `--active-fg` | **保留现有 `native` Token，仅增量补齐语义色与动效时长变量**。现有 `computeAccessibleAccentText()` 已解决亮强调色在浅/深底的文字对比度问题，优于参考文档仅算 `--accent-fg`；增量吸收 `--color-success/warning/danger/info` 与 `--dur-instant/fast/normal`、`--ease-out-expo`。 |
| **2. 字号阶梯** | 首屏核心区禁止 `< 13px`，所有时间码/费用/Token 强制 `>= 13px` | 严格 `3+1` 阶梯：`16 / 14 / 13 / 12px`（`<h1>` 独立 `20px`），`UI-Q1/Q11` 禁 `< 12px` | **改良融合，不做一刀切**。双栏校对正文（原文/译文 `<textarea>`）从 `13px` 升至 `14px` 提升长时校对舒适度；表头、导航、Tab、主要操作按钮保持 `>= 13px`；保留 `12px` 密集工具辅助档（历史副行、路径、行内时间戳微调框），避免 `980–1024px` 窄窗挤压截断。 |
| **3. 顶栏与费用摘要** | 固定 `56px` `TaskHeader`，右侧放 `CostSummaryPopover` | 全站统一 `48px` [WorkspaceHeader.vue](file:///d:/workspace/mini-sub-tran/src/components/WorkspaceHeader.vue)，`TaskDetailView` 顶栏放标题+状态+Tab+启停，费用汇总在 `PipelineStepList` 折叠卡 | **保留 `48px`（`<= 56px`）统一顶栏与单卡费用汇总，拒绝把费用弹层强塞进窄窗顶栏**。`980–1024px` 窄窗下 `TaskDetailView` 顶栏已接近满载，硬塞费用触发器必引发横向溢出；**采纳“文件名中间截断保留扩展名/后缀”**与窄窗次要元数据分级折叠。 |
| **4. 样式面板控件** | 将「双语排布」和「导出 5 按钮」全部改为相连分段控件 | 双语排布为 `<select>`；导出为「2×2 次级按钮 + 全宽硬字幕主 CTA」 | **导出改为 5 张平级单选卡 + 1 个动态主 CTA（v2 定稿）**：`.SRT / .ASS / 软字幕 MKV / 软字幕 MP4 / 硬字幕 MP4` 以 `role="radiogroup"` 平级单选呈现（`grid-cols-2 sm:grid-cols-3 xl:grid-cols-5`），选中项用 `border-accent + bg-active-bg` 而非实心强调色；右侧仅保留 1 个 `.btn-accent`，其文案与 `export-submit-btn` 行为随所选格式切换（等价于原 `export-*-btn` 的单次点击）。双语排布保留 `<select>` 或 `2×2` 分段切换，右栏宽度有限，单行 4 格分段在英文/日文下易溢出。 |
| **5. 校对质量告警与快捷键** | 接入 `quality.rs`、左侧 `3px` 色条、`全部 / 仅看需关注 (N)`、快捷键 | `quality.rs` 已实现但未暴露给前端；`ProofreadTable.vue` 无告警、无过滤、无快捷键 | **全面采纳**。通过新增只读 Tauri 命令复用 Rust `crates/core/src/subtitle/quality.rs`，确保前后端告警计数 `N` 100% 同源一致；快捷键兼顾 IME 组合输入（`!e.isComposing`）与换行（`Shift+Enter` 换行、`Enter`/`Tab`/`Shift+Tab` 译文行切换、`Cmd/Ctrl+S` 保存、`Cmd/Ctrl+F` 搜索、`Alt+Up/Down` 告警跳转）。 |
| **6. 虚拟滚动零动画与预览零滞后** | 校对行及子输入框零过渡；预览叠加文字 `transitionDuration === '0s'` | 校对行子 `<input>/<textarea>` 仍有 `duration-150`；预览叠加已为 `0s` 但缺 E2E 锁定 | **全面采纳**。清除 `ProofreadTable.vue` 行内 `<input>/<textarea>` 的 CSS transition，并在 E2E 锁定万条字幕 DOM `< 80` 行与 `StylePreviewPanel.vue` 预览叠加文字 `transitionDuration === '0s'`。 |
| **7. 外部引擎引导与权限修复** | `.zip/.tar.gz` 下载项行内解压导入引导；macOS/Linux 权限失败时一键复制 `chmod +x` / `xattr -cr` | `assets.rs` 对压缩包仅落盘不自动注册，前端无引导也无权限修复命令 | **全面采纳**。贴合 `mini-sub-tran` 跨平台分发机制，仅在非 Windows 检测到权限/隔离错误时按需展示一键复制修复命令，不污染常规界面。 |
| **8. 门禁融合** | 单独写 bash `grep` 查 `transition-all`；接入 `@axe-core/playwright` (`wcag22aa`)；加 `1024×680` 四语种溢出门禁 | 已有跨平台更精确的 [check-ui-standards.mjs](file:///d:/workspace/mini-sub-tran/scripts/check-ui-standards.mjs)（`UI-Q1~Q6`）；缺少 Axe 扫描、`1024×680` 四语种溢出、`tabular-nums` 与 `reduced-motion` 运行时断言 | **不重复写 bash grep**，统一扩展现有 `G3-UI` + `e2e/gates.spec.ts`；**采纳 `@axe-core/playwright`**（仅 `devDependencies`，零安装包增量）与 `1024×680` 四语种 + `reduced-motion` E2E 门禁。 |

---

## 2. 不可违背的 5 条 UX 红线（Hard Constraints）

1. **安装包体积红线**：严禁引入重型前端依赖、本地字体包或音频文件，保持主安装包 `<= 25 MB`（`node scripts/check-bundle-size.mjs <bundle_dir> --max-mb 25`）。
2. **零 `transition: all` & Reduced Motion 归零**：全仓 `.vue` 与 `.css` 文件中 `transition-all` / `transition: all` 出现次数必须严格为 `0`；在 `prefers-reduced-motion: reduce` 下核心交互元素 `transitionDuration <= 1ms`。
3. **万条字幕虚拟滚动零滞后**：[ProofreadTable.vue](file:///d:/workspace/mini-sub-tran/src/components/ProofreadTable.vue) 中的 `[data-testid="cue-row"]` 及行内 `<input>` / `<textarea>` 严禁绑定任何 CSS 过渡、进入/离开或布局动画；加载 `10,000` 条字幕时真实渲染 DOM 行数必须 `< 80`。
4. **样式预览单帧同步**：[StylePreviewPanel.vue](file:///d:/workspace/mini-sub-tran/src/components/StylePreviewPanel.vue) 中随滑块联动的字幕叠加文字节点（`[data-testid="preview-primary-line"]`、`[data-testid="preview-secondary-line"]`）必须禁用 CSS `transition`（`transitionDuration === '0s'`），保证拖动滑块时无过渡延迟。
5. **非破坏性安全与脱敏**：
   - 任何错误横幅、Toast、步骤诊断日志不得回显明文 API Key、Bearer Token 或代理凭据。
   - 当任务存在手工校对修改时，点击「从此步重跑」或「继续运行」必须 100% 触发确认拦截弹窗，取消后数据零变更。
   - 左侧栏全局配置区（`[data-testid="nav-config-section"]`）的 DOM 顺序与 Y 坐标必须严格小于历史任务列表（`[data-testid="nav-history-section"]`）。

---

## 3. Token、排版与微动效增量规范

### 3.1 增量 CSS 变量（保留既有 `native` 12 项核心 Token）
在 [src/styles/theme.css](file:///d:/workspace/mini-sub-tran/src/styles/theme.css) 现有 `:root` / `[data-theme='dark']` 基础上仅做增量补齐（严禁修改或重命名 `UI-Q4` 要求的核心 Token）：
- **语义状态 Token**：
  - Light：`--color-success: #059669`、`--color-warning: #D97706`、`--color-danger: #E11D48`、`--color-info: #0284C7`
  - Dark：`--color-success: #34D399`、`--color-warning: #FBBF24`、`--color-danger: #FB7185`、`--color-info: #38BDF8`
- **动效时长与曲线 Token**：
  - `--dur-instant: 90ms`、`--dur-fast: 150ms`、`--dur-normal: 220ms`
  - `--ease-out-expo: cubic-bezier(0.22, 1, 0.36, 1)`
- 常规交互按钮与页签切换统一引用 `var(--dur-fast)` 与 `var(--ease-out-expo)`，消除各组件重复硬编码 `duration-[150ms] ease-[cubic-bezier(0.22,1,0.36,1)]`。

### 3.2 字号分工与等宽数字（`tabular-nums`）
- **字号分工**（严格遵守 `3+1` 阶梯，全站禁用 `< 12px`）：
  - `16px`（`text-base`）：卡片区块标题、弹窗标题、费用汇总核心数字。
  - `14px`（`text-sm`）：常规正文、表单输入框/下拉框、主 CTA 按钮、**双栏校对原文/译文 `<textarea>`**。
  - `13px`（`text-[13px]`）：表格表头、侧栏配置导航项、Segmented Tabs、次级操作按钮。
  - `12px`（`text-xs`）：仅限密集工具辅助信息（历史任务副行、文件路径截断、行内时间戳微调框、辅助提示文案）。
- **等宽对齐**：所有时间码（`[data-testid*="timecode"]`、`cue-start-*`、`cue-end-*`）、行号、Token 数（`[data-testid*="token"]`）、费用金额（`[data-testid*="cost"]`）、缓存命中率与进度百分比统一绑定 `.tabular-nums`（`font-variant-numeric: tabular-nums`）。

---

## 4. 空间拓扑与窄窗适配规范

- **左侧栏响应式宽度**（[SidebarNav.vue](file:///d:/workspace/mini-sub-tran/src/components/SidebarNav.vue)）：
  - 宽屏（`>= 1280px`）：`236px`（`xl:w-[236px]`）。
  - 窄窗（`< 1280px`，覆盖最小窗体 `980×640` 与门禁视口 `1024×680`）：收敛至 `212px`（`w-[212px]`），释放右侧工作区横向空间。
  - 顺序严格保持：`品牌标识` → `+ 新建任务` → `工作区配置（工作流模板、模型与引擎、应用设置）` → `历史任务/批量组列表`。
- **单行防溢出顶栏**（[WorkspaceHeader.vue](file:///d:/workspace/mini-sub-tran/src/components/WorkspaceHeader.vue)）：
  - 全站统一固定高度 `48px`（`h-12`，满足 `<= 56px`），严格单行不换行。
  - **文件名中间截断**：超长标题采用 `truncateMiddleFilename()` 保留头尾与扩展名/集数后缀（如 `2026_Conference_…_EP12.mp4`），并通过 `:title` 暴露完整文件名。
  - **窄窗元数据让位**：在 [TaskDetailView.vue](file:///d:/workspace/mini-sub-tran/src/views/TaskDetailView.vue) 中，次要徽章（语言对、媒体时长）在 `< xl` 视口下自动让位，确保「返回按钮 + 截断文件名 + 状态徽章 + 3 步 Segmented Tabs + 暂停/继续按钮」在 `1024×680` 与 4 套 UI 语种（`zh-CN` / `zh-TW` / `en-US` / `ja-JP`）下零横向溢出（`scrollWidth <= clientWidth`）。

---

## 5. 核心工作流交互与键盘效率规范

### 5.1 双栏字幕校对（[ProofreadTable.vue](file:///d:/workspace/mini-sub-tran/src/components/ProofreadTable.vue)）
1. **后端同源质量告警**：
   - 接入 Rust `crates/core/src/subtitle/quality.rs` 的 `evaluate_subtitle_quality` 结果（打开校对页加载、编辑防抖 `300ms` 重算、保存后同步刷新）。
   - 在受影响字幕行左侧渲染 `3px` 语义色条（`border-l-[3px]`）：
     - **高危告警**（时间轴重叠 `timeline_overlaps`、时间倒挂 `inverted_cues`、LLM 产物泄露 `llm_artifact_leaks`、目标脚本不匹配/空译文 `script_mismatch_cues`）：`var(--color-danger)`。
     - **可读性告警**（超长行 `line_length_violations`、超高 CPS `cps_violations`、时长过短或过长 `too_short_or_long_cues`）：`var(--color-warning)`。
   - 行内展示紧凑语义原因标签（或悬浮摘要），让校对者无需猜测告警来源。
2. **需关注过滤器**：
   - 工具栏增加相连分段过滤切换：`全部条目` / `仅看需关注 (N)`（`data-testid="proofread-filter-all"` / `data-testid="proofread-filter-issues"`），`N` 为存在至少 1 项后端告警的去重字幕行数，与后端评估结果 100% 一致。
3. **效率快捷键（全部避让 IME `e.isComposing`）**：
   - `Cmd/Ctrl + S`：保存校对（存在时间格式错误或无内容时安全拦截）。
   - `Cmd/Ctrl + F`：聚焦并选中校对搜索框（`[data-testid="proofread-search"]`）。
   - `Alt + Down` / `Alt + Up`：跳转到下一条 / 上一条告警行（自动调用虚拟滚动 `scrollToIndex` 并聚焦对应译文框）。
   - 译文框内 `Enter`（非 `Shift+Enter` 且非 IME 组合态）：提交并跳至下一条译文框；`Shift + Enter` 插入换行。
   - 译文框内 `Tab` / `Shift + Tab`：快速切换下一条 / 上一条译文框（不劫持工具栏与操作按钮的正常 Tab 遍历）。

### 5.2 外部引擎压缩包引导与跨平台权限修复（[ModelsEnginesView.vue](file:///d:/workspace/mini-sub-tran/src/views/ModelsEnginesView.vue)）
- **压缩包行内引导**：在下载按钮组正下方增加精简行内提示，明确说明 `.bin` 模型下载后自动注册，而 `.zip` / `.tar.gz` 引擎压缩包需解压后通过「手动导入本地文件」选择可执行文件。
- **按需权限/隔离修复命令**：仅在非 Windows（macOS / Linux）平台且检测到权限或隔离属性错误（`Permission denied` / `EACCES` / Gatekeeper 拦截）时，在错误提示下方行内渲染带**一键复制**按钮的修复命令（`chmod +x "<path>"`；macOS 额外提示 `xattr -cr "<path>"`）。

### 5.3 弹窗无障碍闭环
- 全站模态框（重跑覆盖确认、另存为模板、批量导出）必须具备 `role="dialog"`、`aria-modal="true"` 与 `aria-labelledby`，并支持 `Escape` 键关闭且恢复焦点。

---

## 6. 异常态三段式文案与实时反馈规范

1. **三段式错误文案**：所有 `src/locales/*.json` 中的 `errors.*` 文案遵循 **`[发生了什么] + [具体原因] + [可执行修复动作]`**。
2. **全局错误横幅可读性**（[App.vue](file:///d:/workspace/mini-sub-tran/src/App.vue)）：移除 `truncate` 单行截断，改为自动换行完整展示（`break-words leading-relaxed`）；针对高频可恢复错误（如 `ffmpeg_missing`、`unsupported_asr_no_timestamps`）提供直达「模型与引擎」的快捷跳转按钮。
3. **批量拖入单文件隔离容错**（[NewTaskView.vue](file:///d:/workspace/mini-sub-tran/src/views/NewTaskView.vue)）：拖入多个媒体文件时，单个无音轨或损坏文件明确标出具体文件名并拦截，不阻塞同批其余合法文件进入待处理列表。
4. **本地 GPU 回退 CPU 非阻断提示**：`LocalWhisperEngine` 在 `auto` 模式下因 GPU 失败自动回退至 CPU 执行时，通过 `NodeRunRecord` / `NodeStatusEvent` 向前端透出 `gpu_fallback_to_cpu` 标记，前端弹出非阻断 `ToastBanner`（`tone="warning"`）告知用户已安全降级继续转录。

---

## 7. 量化自动化 UX 门禁体系（`UX-G1 ~ UX-G6`）

在既有 `G3-UI`（`UI-Q1 ~ UI-Q11`）基础上，融合并扩展以下 P0 自动化门禁：

| 门禁编号 | 级别 | 量化阈值 | 执行载体（复用优先） |
| :--- | :--- | :--- | :--- |
| **UX-G1-1** | P0 | 全预设及极端色下 `--accent-text`（Light 对 `#FFFFFF`、Dark 对 `#2C2C2E`）与 `--accent-fg` 对比度 `>= 4.5:1` | `pnpm.cmd test:unit`（[theme.spec.ts](file:///d:/workspace/mini-sub-tran/src/__tests__/theme.spec.ts)） |
| **UX-G1-2** | P0 | 时间码/费用/Token 节点 `fontVariantNumeric` 含 `tabular-nums`；常规文本 `>= 12px`、校对编辑区 `>= 14px` | `pnpm.cmd test:e2e`（[e2e/gates.spec.ts](file:///d:/workspace/mini-sub-tran/e2e/gates.spec.ts) / `ux-gates.spec.ts`） |
| **UX-G1-3** | P0 | `@axe-core/playwright`（`wcag22aa`）扫描核心视图，`critical` 与 `serious` 违规 `= 0` | `pnpm.cmd test:e2e`（`e2e/ux-gates.spec.ts`） |
| **UX-G2-1** | P0 | `10,000` 条字幕真实 DOM `[data-testid="cue-row"]` `< 80` 行，行及子输入框 `transitionDuration === '0s'` | `pnpm.cmd test:e2e`（`e2e/ux-gates.spec.ts`） |
| **UX-G2-2** | P0 | `StylePreviewPanel` 预览字幕节点 `transitionDuration === '0s'`，滑块调节即时同步 | `pnpm.cmd test:e2e`（`e2e/ux-gates.spec.ts`） |
| **UX-G3-1** | P0 | `transition-all` / `transition: all` 出现 `= 0`；`reducedMotion: 'reduce'` 下核心交互元素 `transitionDuration <= 1ms` | `pnpm.cmd check:ui`（`UI-Q2`）+ Playwright E2E |
| **UX-G4-1** | P0 | 重跑覆盖弹窗拦截 `100%` 且取消零变更；侧栏配置 Y `<` 历史 Y；API Key 泄露 `= 0` | `pnpm.cmd test:e2e` + Rust `error.rs` 测试 + 前端错误脱敏单测 |
| **UX-G5-1** | P0 | `quality.rs` 硬门禁单测全绿；`ProofreadTable` 告警数 `N` 与后端评估结果 `100%` 一致 | `cargo test -p mini-sub-core` + `pnpm.cmd test:e2e` |
| **UX-G6-1** | P0 | `1024×680` × 4 语种（`zh-CN/zh-TW/en-US/ja-JP`）横向溢出 `= 0px`、顶栏 `<= 56px`；4 语种 Key 100% 一致 | `pnpm.cmd test:unit`（[i18n.spec.ts](file:///d:/workspace/mini-sub-tran/src/__tests__/i18n.spec.ts)）+ Playwright E2E |
| **UX-G6-2** | P0 | 主安装包体积 `<= 25 MB` | CI / 打包阶段 `node scripts/check-bundle-size.mjs <bundle_dir> --max-mb 25` |

---

## 8. 现行实现（`main@fd86f30`）全量 UX 审计清单

> **PR #1 已达标项（无需返工）**：`native` 色彩 Token 与 `--accent-text` 动态派生、全站选中态去“满屏蓝”、`48px` `WorkspaceHeader` 统一顶栏、单卡费用汇总、`StylePreviewPanel` sticky 预览与动态缩放、`NewTaskView`/`WorkflowPresetsView` 去套娃、`ToastBanner` 自动消失、`UI-Q1 ~ UI-Q11` 门禁、Rust 凭据脱敏与重跑覆盖拦截弹窗。

以下为对照本 UX 规范审计出的 **11 项可改造缺口（`UX-01 ~ UX-11`）**：

### P0 级缺口

1. **`UX-01`：`ProofreadTable.vue` 未接入后端 `quality.rs` 质量告警与过滤**
   - **实证**：[crates/core/src/subtitle/quality.rs](file:///d:/workspace/mini-sub-tran/crates/core/src/subtitle/quality.rs#L150-L262) 已实现多语种时间重叠、倒挂、超长、高 CPS、LLM 泄露与脚本匹配检查，但 [src-tauri/src/commands/proofread.rs](file:///d:/workspace/mini-sub-tran/src-tauri/src/commands/proofread.rs#L64-L113) 未暴露评估命令，[ProofreadTable.vue](file:///d:/workspace/mini-sub-tran/src/components/ProofreadTable.vue#L328-L595) 无色条、无 `全部 / 仅看需关注 (N)` 分段切换。
2. **`UX-02`：`ProofreadTable.vue` 缺失效率快捷键，且虚拟滚动行内子控件绑定了 CSS transition**
   - **实证**：[ProofreadTable.vue](file:///d:/workspace/mini-sub-tran/src/components/ProofreadTable.vue#L473-L555) 在虚拟滚动行内 `<input>` / `<textarea>` 上绑定了 `transition-[background-color,border-color] duration-150`；未实现 `Cmd/Ctrl+S`、`Cmd/Ctrl+F`、`Alt+Up/Down`、`Enter/Tab` 跳转；原文/译文框字号为 `text-[13px]`。
3. **`UX-03`：窄窗（`1024×680` / `980×640`）下 `TaskDetailView` 顶栏挤压风险，且 E2E 未覆盖四语种窄窗**
   - **实证**：[tauri.conf.json](file:///d:/workspace/mini-sub-tran/src-tauri/tauri.conf.json#L19-L20) 最小窗体为 `980×640`，[SidebarNav.vue](file:///d:/workspace/mini-sub-tran/src/components/SidebarNav.vue#L85) 写死 `w-[236px]`，[TaskDetailView.vue](file:///d:/workspace/mini-sub-tran/src/views/TaskDetailView.vue#L135-L220) 顶栏元素过多；[e2e/gates.spec.ts](file:///d:/workspace/mini-sub-tran/e2e/gates.spec.ts#L514-L546) 未测 `1024×680` 与 `zh-TW`。
4. **`UX-04`：缺失 `@axe-core/playwright` 无障碍扫描及 `UX-G1-2 / G2-1 / G2-2 / G3-1` 运行时门禁**
   - **实证**：[package.json](file:///d:/workspace/mini-sub-tran/package.json#L26-L40) 未接入 `@axe-core/playwright`；[e2e/gates.spec.ts](file:///d:/workspace/mini-sub-tran/e2e/gates.spec.ts) 尚无 `tabular-nums`、万条真实 DOM `< 80`、预览 `0s`、`reducedMotion <= 1ms` 断言。

### P1 级缺口

5. **`UX-05`：外部引擎下载缺失压缩包行内引导与非 Windows 权限/隔离修复命令**
   - **实证**：[src-tauri/src/commands/assets.rs](file:///d:/workspace/mini-sub-tran/src-tauri/src/commands/assets.rs#L235-L305) 对压缩包仅落盘不注册，但 [ModelsEnginesView.vue](file:///d:/workspace/mini-sub-tran/src/views/ModelsEnginesView.vue#L1548-L1603) 无解压导入引导，也无 `chmod +x` / `xattr -cr` 一键复制修复命令。
6. **`UX-06`：全局错误横幅单行截断且多条错误文案缺少“三段式修复动作”**
   - **实证**：[App.vue](file:///d:/workspace/mini-sub-tran/src/App.vue#L50) 对 `errorMessage` 使用了 `truncate`；[zh-CN.json](file:///d:/workspace/mini-sub-tran/src/locales/zh-CN.json#L513-L527) 等多条错误缺少原因与修复动作，横幅无快捷跳转按钮。
7. **`UX-07`：本地 Whisper GPU 回退 CPU 静默发生，缺少非阻断 Toast 提示**
   - **实证**：[crates/core/src/asr/local.rs](file:///d:/workspace/mini-sub-tran/crates/core/src/asr/local.rs#L147-L165) 自动回退 CPU 后，[events.rs](file:///d:/workspace/mini-sub-tran/src-tauri/src/events.rs) 与前端未透出回退标记与提醒。
8. **`UX-08`：顶部文件名尾部截断丢失扩展名与集数后缀**
   - **实证**：[WorkspaceHeader.vue](file:///d:/workspace/mini-sub-tran/src/components/WorkspaceHeader.vue#L15-L21) 使用普通 `truncate` 尾部省略且无 `:title` 完整路径/文件名提示。

### P2 级缺口

9. **`UX-09`：确认弹窗缺少 `Escape` 关闭与 `aria-labelledby` 绑定**
   - **实证**：[TaskDetailView.vue](file:///d:/workspace/mini-sub-tran/src/views/TaskDetailView.vue#L256-L299)（及 `PipelineStepList.vue` / `BatchView.vue` 的弹窗）未绑定 `Escape` 监听与 `aria-labelledby`。
10. **`UX-10`：语义状态色与动效时长未 Token 化**
    - **实证**：[theme.css](file:///d:/workspace/mini-sub-tran/src/styles/theme.css#L1-L58) 缺少 `--color-success/warning/danger/info` 与 `--dur-*` / `--ease-out-expo`，部分视图内联重复书写缓动曲线。
11. **`UX-11`：批量拖入多文件时单文件无音轨报错影响同批其他合法文件**
    - **实证**：[NewTaskView.vue](file:///d:/workspace/mini-sub-tran/src/views/NewTaskView.vue#L159) 使用单次 `probeFiles(uniqueNew)`，任一文件探测失败会导致整批合法文件无法入列。
