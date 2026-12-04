# mini-sub-tran UI 视觉与交互全面整改设计规格（Design Spec）

> **日期**：2026-12-03  
> **状态**：已确认（含 UI 规范文档与可量化门禁，进入实施计划阶段）  
> **参考依据**：
> - 原型文件：[ui-style-explorer.html](file:///c:/Users/89462/.gemini/antigravity/brain/70d68a68-54a7-428a-a1df-34e25ca17511/ui-style-explorer.html)
> - 设计系统规范：[ui-design-system.md](file:///d:/workspace/mini-sub-tran/docs/ui-design-system.md)
> - 问题审计与整改台账：[ui-remediation-plan.md](file:///d:/workspace/mini-sub-tran/docs/ui-remediation-plan.md)
> - 前端设计准则：[gemini-frontend-design/SKILL.md](file:///C:/Users/89462/.gemini/config/skills/gemini-frontend-design/SKILL.md)

---

## 1. 背景与意图（Intent & Why）

`mini-sub-tran` 已完成 Phase 1–4 核心链路与功能实现，但在对照原型 [ui-style-explorer.html](file:///c:/Users/89462/.gemini/antigravity/brain/70d68a68-54a7-428a-a1df-34e25ca17511/ui-style-explorer.html) 中的「原生清透风（`native`）」以及 10 张桌面实机截图（`shots/*.png`）进行视觉与可用性审计后，发现现行 Vue 3 前端存在 **18 项系统性问题（`R-01 ~ R-18`）**：

- 导航、列表、分段 Tab 与样式胶囊大面积滥用高饱和实心 `--accent`，同屏出现 4–5 块纯蓝，严重抢夺焦点；
- 缺少 `--accent-text` 派生变量，导致用户选择翠绿、琥珀橙或自定义亮色时白底链接不可读；
- 浅色模式下侧栏（`rgba(246,246,248,0.88)`）与主画布（`#f5f5f7`）几乎无色差，输入框纯白融于纯白卡片；
- 缺少统一的 `48px` Workspace Header，各页最大宽度在 `max-w-4xl / 5xl / 6xl` 间跳动，宽屏下形成孤岛；
- 云端 ASR 空状态时「设为当前启用」按钮仍误导可点击、字幕样式页调参时预览画面滑出视口、双栏校对表写死 `h-[600px]`、任务详情页费用数据双重重复渲染、内部技术枚举（`extract_audio` / `llm_transform` / `software_libx264`）与测试提示直接暴露给终端用户。

本次设计旨在**不触动 Rust 核心引擎与既有业务契约**的前提下，完成全站 UI 视觉层级、布局骨架、交互密度与无障碍规范的系统性重塑。

---

## 2. 目标、非目标与反目标

### 2.1 目标（Goals）
1. **闭环全部 18 项问题（`R-01 ~ R-18`）**：按 4 个独立可测模块推进，实现原生清透风（`native`）的克制桌面质感。
2. **无障碍对比度达标**：所有正文、弱化文本、按钮前景与 `--accent-text` 文字链接在浅/深色模式下均满足 WCAG 2.1 AA（$\ge 4.5:1$）。
3. **单屏强调色克制（Accent Budget）**：每个独立视图同一时刻实心 `--accent` 主 CTA $\le 1$ 处；导航与列表选中态使用 `--active-bg` + `--active-fg`；Segmented Tabs 使用浮起卡片 `--bg-surface` + `--shadow-tab`。
4. **壳层统一与核心工作区体验升级**：统一 `48px` 贴顶 Workspace Header、高密度自适应双栏校对表（`flex-1 min-h-0` + `ROW_HEIGHT = 64`）、以及桌面端 `sticky` 固定且动态缩放的视频帧样式预览舞台。
5. **既有门禁 100% 保持通过**：Vitest 单元测试（`theme.spec.ts`、`i18n.spec.ts`、`gate_components.spec.ts`）与 Playwright E2E（`e2e/gates.spec.ts`）零破坏。
6. **UI 规范制度化与可量化门禁落地（`G3-UI` & `G3-WF`）**：将 [ui-design-system.md](file:///d:/workspace/mini-sub-tran/docs/ui-design-system.md) 定稿为仓库权威 UI 规范，补充 `docs/development-workflow.md`（强制本地开发遵循 Superpowers 流程并新开独立 Git Worktree 与特性分支）与根级 `AGENTS.md`（渐进式披露索引），并在 `package.json`、`scripts/verify.ps1` / `scripts/verify.sh`（自动覆盖 `.github/workflows/ci.yml` 三端 CI）、Vitest 单测与 Playwright E2E 中固化可量化 UI 与开发流程门禁（CI 环境自动跳过本地 worktree/分支检查以保证无假红）。

### 2.2 非目标（Non-Goals）
- 不修改任何 Rust 后端代码（`crates/core`、`src-tauri`）及自动生成的类型绑定 `src/bindings.ts`。
- 不引入任何新的第三方 UI 组件库（坚持 Vue 3 + Tailwind CSS + Lucide Icons 原生轻量组合）。
- 不实现原型 `precision`（精密工具风）或 `studio`（暖调纸感风）的运行时切换功能（保持单一 `native` 原生清透风 + 浅/深/跟随系统 + 6 预设及自定义强调色）。

### 2.3 反目标（Anti-Goals）
- **绝不**在导航菜单、模板/提供商列表、Segmented Tabs 中使用整块实心 `--accent` 作为选中背景。
- **绝不**破坏 5 条既定测试契约（见 §3）。
- **绝不**使用 `transition-all` / `transition: all` 或 `< 12px` 的 `10px / 11px` 微小文字。
- **绝不**在界面中暴露 `extract_audio` / `llm_transform` / `software_libx264` 等内部枚举或「模拟模式可留空」等开发测试文案。

---

## 3. 工程与测试硬约束（Constraints）

1. **技术栈与命令**：Vue 3 + TypeScript + Vite + Tailwind CSS + Pinia + `@tanstack/vue-virtual`；Windows 下统一使用 `pnpm.cmd`（`pnpm.cmd typecheck`、`pnpm.cmd test:unit`、`pnpm.cmd test:e2e`）。
2. **5 条不可破坏的测试契约红线**：
   - **契约 A（`src/__tests__/theme.spec.ts`）**：
     - `ACCENT_PRESETS` 必须保留 6 个预设及其精确 Hex（`#007AFF`、`#5856D6`、`#34C759`、`#FF9500`、`#FF2D55`、`#636366`）。
     - `computeAccessibleForeground('#007AFF') === '#ffffff'`；`computeAccentSoft('#007AFF') === 'rgba(0, 122, 255, 0.14)'`。
     - `applyTheme(mode, accentHex)` 写入 `:root` 的 `--accent` **必须等于归一化后的用户输入 Hex**（不可在深色模式下改写 `--accent` 本身）；深色模式下文字/链接的明暗适配必须通过 `--accent-text`、`--active-fg`、`--active-bg` 完成。
   - **契约 B（`src/__tests__/gate_components.spec.ts` gate 1 & `e2e/gates.spec.ts`）**：
     - `SidebarNav` 中 `[data-testid="nav-config-section"]` 在 DOM 与垂直坐标上必须严格位于 `[data-testid="nav-history-section"]` 之上；保留 `nav-new-task`、`nav-presets`、`nav-models`、`nav-settings`、`history-task-*` 的 `data-testid`。
     - 所有 6 个 View 必须保持脱离 `App.vue` 独立 `mount()` 的能力（门禁单测直接 `mount(NewTaskView)`、`mount(SettingsView)` 等）。
   - **契约 C（`e2e_style_frame_preview_and_export` & `e2e_single_video_pipeline_cost_and_step_detail`）**：
     - 必须保留 `[data-testid="style-template-select"]` 下拉框，以及全部 5 个导出按钮 `data-testid`（`export-srt-btn`、`export-ass-btn`、`export-soft-mkv-btn`、`export-soft-mp4-btn`、`export-hard-mp4-btn`）。
     - 必须保留 `[data-testid="task-cost-header"]` 与 `[data-testid="task-cache-hit-rate"]`。
   - **契约 D（`gate_components.spec.ts` regression 2）**：
     - `TargetLanguageSelector` 选择 `'__custom__'` 时必须立即渲染 `customInputTestId` 输入框并向上 `emit('update:modelValue', '')`。
   - **契约 E（`gate_components.spec.ts` regression 3 & `e2e_sidebar_layout_and_theme_accent`）**：
     - `SettingsView` 保持语言/外观/强调色的即时并发安全保存，且 `[data-testid="save-settings-btn"]` 必须保留 `.btn-accent` 类名（背景色为 `--accent`、文字色为 `--accent-fg`）。
3. **多语言同步约束（`src/__tests__/i18n.spec.ts`）**：`zh-CN.json`、`zh-TW.json`、`en-US.json`、`ja-JP.json` 必须保持键集 100% 一致。

---

## 4. 技术路线对比与选型（Approaches）

在头脑风暴阶段对比了 3 套实现路线与 2 种浅色分层方案：

| 方案 | 做法摘要 | 主要优势 | 主要代价 |
| :--- | :--- | :--- | :--- |
| **方案一：Token 驱动 + 极薄共享原语增量重构（已选定）** | 补齐语义 Token 与 `--accent-text`；新增 `WorkspaceHeader.vue`（内嵌于各 View 保持独立 `mount()`）与 `ToastBanner.vue`；全量覆盖 Wave 1–4 全部 18 项 | 零破坏现有门禁单测、风险最低、4 批可独立验证交付 | 各 View 需显式引入 `<WorkspaceHeader>` |
| **方案二：`App.vue` 全局接管顶栏** | 把标题、Tabs 和主按钮全部提升到 `App.vue`，各 View 经 Store 注册顶栏 | 顶栏集中在一处 | 破坏直接 `mount(View)` 的单测，增加跨层状态耦合 |
| **方案三：最小改动** | 仅修配色与表单 Bug，保留现有页面骨架 | 改动最少 | 无法解决宽屏孤岛、校对表固定高度与预览滑出视口等核心痛点 |

**用户最终拍板选型**：
- **实现路线**：**方案一（Wave 1–4 全部 18 项）**
- **浅色模式面色分层**：**原版 macOS 清透分层**（侧栏 `#F5F5F7` + 主画布 `#FFFFFF` + 白色卡片配 `1px rgba(0,0,0,0.08)` 细边框与柔和阴影 + 输入框 `#F9F9FB`）。

---

## 5. 详细架构与交互设计

### 5.1 Token 体系与 `useTheme.ts`

1. **`src/styles/theme.css` 变量定义**：

| CSS 变量 | Light 模式 | Dark 模式 | 说明 |
| :--- | :--- | :--- | :--- |
| `--bg-app` | `#ffffff` | `#1c1c1e` | 主画布底色 |
| `--bg-sidebar` | `#f5f5f7` | `#242426` | 左侧边栏底色 |
| `--bg-surface` | `#ffffff` | `#2c2c2e` | 卡片、表格容器、Segmented 选中滑块 |
| `--bg-surface-muted` | `#f2f2f7` | `#333336` | 次级面、Segmented 外轨、表头、幽灵按钮底色 |
| `--bg-input` | `#f9f9fb` | `#1c1c1e` | 输入框/下拉框底色（浅色微压暗以区分纯白卡片） |
| `--bg-elevated` | `rgba(255,255,255,0.94)` | `rgba(44,44,46,0.94)` | Modal / Popover 毛玻璃底色 |
| `--bg-hover` | `rgba(0,0,0,0.04)` | `rgba(255,255,255,0.07)` | 导航项与幽灵按钮 Hover 底色 |
| `--border-hairline` | `rgba(0,0,0,0.08)` | `rgba(255,255,255,0.10)` | 常规 `1px` 细边框 |
| `--border-soft` | `rgba(0,0,0,0.05)` | `rgba(255,255,255,0.06)` | 列表内部分割线 |
| `--border-strong` | `rgba(0,0,0,0.16)` | `rgba(255,255,255,0.18)` | 虚线拖放区、Hover 边框 |
| `--text-primary` | `#1d1d1f` | `#f5f5f7` | 主文本 |
| `--text-secondary` | `#4b5563` | `#d1d5db` | 次级文本 / 表单 Label |
| `--text-muted` | `#6e6e73` | `#98989d` | 弱化辅助文本（AA $\ge 5.0:1$） |
| `--shadow-card` | `0 2px 10px rgba(0,0,0,0.05)` | `0 4px 14px rgba(0,0,0,0.22)` | Level 1 卡片阴影 |
| `--shadow-tab` | `0 1px 3px rgba(0,0,0,0.10)` | `0 1px 3px rgba(0,0,0,0.35)` | Level 2 Segmented Active 滑块阴影 |
| `--active-bg` | `rgba(0,122,255,0.11)` | `rgba(10,132,255,0.20)` | 选中态柔和背景（动态派生） |
| `--active-fg` / `--accent-text` | `#0066d6` | `#64b5ff` | 选中态文字与文字链接（动态派生，AA $\ge 4.5:1$） |

2. **`tailwind.config.ts` 扩展映射**：新增 `input-bg: 'var(--bg-input)'`、`hover-bg: 'var(--bg-hover)'`、`active-bg: 'var(--active-bg)'`、`active-fg: 'var(--active-fg)'`、`accent-text: 'var(--accent-text)'`、`border-soft: 'var(--border-soft)'`、`shadow-tab: 'var(--shadow-tab)'`。
3. **`src/composables/useTheme.ts` 派生函数**：
   - 新增 `computeAccessibleAccentText(hex: string, resolved: 'light' | 'dark'): string`：在 Light 模式下以 `#ffffff` 为底、Dark 模式下以 `#2c2c2e` 为底校验 `contrastRatio >= 4.5`；不达标时在 HSL 空间逐步降低（Light）或提高（Dark）亮度直到满足 `>= 4.5:1`。
   - `writeThemeToDom` 保持写入 `--accent`（归一化用户原值）、`--accent-fg`、`--accent-soft`，同时写入 `--accent-text`、`--active-fg`（等于 `--accent-text`）与 `--active-bg`（`computeAccentSoft(normalized, resolved === 'dark' ? 0.2 : 0.11)`）。

### 5.2 排版、动效与无障碍规范
- **字体族**：仅保留 `--font-sans`（主 UI 与 `.tabular-nums` 数字）与 `--font-mono`（仅限文件路径、SHA-256、Hex 色值）。
- **字号阶梯（严格 3+1 档）**：`20px`（独立页面 `<h1>`，顶栏内标题用 `14–16px`） / `16px`（区块标题与 KPI） / `14px`（标准正文与表单值） / `13px`（控件 Label、表格表头、Segmented Tabs、状态徽章） / `12px`（密集工具限定辅助提示、路径、侧栏分组标题）。**全站消除 `text-[10px]` 与 `text-[11px]`**。
- **大小写与语言标记**：移除所有 `uppercase tracking-wider/wide`，统一 Sentence case；`useI18n.ts` 的 `setUiLanguage` 同步更新 `document.documentElement.lang`。
- **动效与滚动条**：`theme.css` 添加 `.thin-scroll` 与 `@media (prefers-reduced-motion: reduce)`；全站移除 `transition-all`，改用精确属性过渡（`transition-[width]` / `transition-[background-color,border-color,color]`，`150ms–200ms`，`cubic-bezier(0.22, 1, 0.36, 1)`）；全站表单控件统一 `focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]`（或 `focus:border-accent`）。

### 5.3 壳层布局与共享原语组件

1. **新建 `src/components/WorkspaceHeader.vue`**：
   - 固定 `h-12`（`48px`）贴顶吸顶栏（`sticky top-0 z-20 px-6 bg-app/95 backdrop-blur-sm border-b border-hairline flex items-center justify-between gap-4 shrink-0`）。
   - Props：`title`、`subtitle?`；Slots：`#meta`（标题旁精简状态或返回按钮）、`#actions`（右侧 Segmented Tabs 或唯一主操作按钮）。
   - 由 6 个 View 各自置顶引入，确保无论在 `App.vue` 中还是在单测独立 `mount(View)` 中均完整渲染且宽度跳动归零。
2. **新建 `src/components/ToastBanner.vue`**：
   - 统一封装轻提示条（支持 `tone: 'success' | 'info' | 'warning'`、`autoHideMs = 2500`、带手动关闭按钮），替代各处永不消失的内联状态条。
3. **`SidebarNav.vue` 改造**：
   - 宽度从 `w-[264px]` 收敛至 `w-[236px]`；移除左上角静态「就绪」装饰胶囊；移除 `+ 新建任务` 按钮激活态的 `ring-2 ring-hairline-strong`。
   - 配置区导航与历史任务列表选中态统一使用 `bg-[var(--active-bg)] text-[var(--active-fg)] font-medium`。
   - 历史任务条目状态指示从带边框文字胶囊改为 `8px` 实心语义圆点（配合 `title` 与 `sr-only` 状态文）。
4. **容器最大宽度标准化**：
   - 表单/配置页（`NewTaskView`、`WorkflowPresetsView`、`ModelsEnginesView`、`SettingsView`）：内部滚动区统一 `max-w-5xl mx-auto p-6`。
   - 工作台页（`BatchView`、`TaskDetailView`）：内部内容区统一 `max-w-7xl mx-auto p-6`（且 `TaskDetailView` 在 `proofread` Tab 下允许向下 `flex-1 min-h-0` 撑满视口）。

### 5.4 各视图与核心组件改造规格

- **`NewTaskView.vue` & `TargetLanguageSelector.vue`**：
  - 已选文件列表与处理流程预览去掉内层带边框卡片（消除套娃），改用 `divide-y divide-[var(--border-soft)]` 或无边框 `bg-surface-muted/60` 轻量行；固定步骤（音频提取、ASR）右侧不显示复选框式「已启用」胶囊，改为弱化文字。
  - `TargetLanguageSelector.vue`：自定义 `<input>` 添加 `v-if="isCustomSelected"`，仅在选择自定义语言时展开（完全兼容 `regression 2` 先选 `__custom__` 再填值的断言）。
- **`TaskDetailView.vue` & `PipelineStepList.vue`**：
  - `TaskDetailView` 将任务标题、返回批量按钮、状态、语言对与 Segmented Tabs（浮起卡片式 `bg-surface text-ink shadow-tab`）整合进 `WorkspaceHeader` 及紧邻紧凑条；去掉卡片内重复大标题。
  - `PipelineStepList.vue` 将顶部 3 张重复 KPI 卡与 `CostSummaryPopover` 合并为**单一可展开的 `data-testid="task-cost-header"` 汇总卡片**（首行展示总费用 + 总 Token + 保留 `data-testid="task-cache-hit-rate"` + 节省金额，右侧折叠按钮展开分步明细）；步骤行移除 `extract_audio` / `llm_transform` 枚举胶囊，改用人类可读的读写模式/执行摘要副文案。
- **`ProofreadTable.vue`**：
  - 与 `TaskDetailView` 配合使用 `flex-1 min-h-0 flex flex-col`，移除固定 `h-[600px]`；`ROW_HEIGHT` 从 `96` 降至 `64`；原文/译文编辑框默认无边框轻量态、`:hover/:focus` 显细边框；工具栏右侧新增「下一步：字幕样式 →」按钮触发 `emit('next-step')` 切至 `style` Tab。
- **`StylePreviewPanel.vue`**：
  - 左侧视频预览列（`lg:col-span-7`）设为 `lg:sticky lg:top-16 lg:self-start`，调参时画面始终停留在视口内。
  - 通过 `ResizeObserver` 监听 `[data-testid="style-preview-stage"]` 宽度并结合 `effectiveTask?.media_probe?.width || 1920` 动态计算 `previewScale`（替换硬编码 `0.48`）。
  - 样式模板保留 `[data-testid="style-template-select"]` 下拉框，移除下方重复的 4 个胶囊按钮。
  - 导出区按“2 列次级输出（`export-srt-btn`、`export-ass-btn`、`export-soft-mkv-btn`、`export-soft-mp4-btn`）+ 下方全宽主 CTA（`export-hard-mp4-btn`，唯一 `.btn-accent`）”分层；修正颜色选择器与滑块同行垂直居中（`items-center`）。
- **`WorkflowPresetsView.vue`**：
  - 模板列表选中态改用 `--active-bg` + `--active-fg`；移除 `node.kind` 枚举胶囊；内置模板描述与节点名优先走 `translateBuiltinName` / i18n；可展开节点行右侧补齐 `ChevronDown` / `ChevronUp` 折叠箭头。
- **`ModelsEnginesView.vue`**：
  - 顶部 4 页签与左侧 LLM/ASR 列表选中态改用 Segmented 浮起卡片与 `--active-bg`/`--active-fg`。
  - 云端 ASR 修复空状态 Bug：`设为当前启用` 条件改为 `v-if="!asrDraft.isNew && asrDraft.id"`，无提供商时右侧显示空态引导与「+ 新增提供商」按钮。
  - LLM 模型行将「支持思考参数」移至基本行，单价 4 列独立成行（`grid-cols-2 sm:grid-cols-4 gap-3`）；镜像与代理三列 Label 行统一 `h-5 flex items-center justify-between` 齐平。
  - 编码器 `software_libx264` 等映射为本地化友好名称；SHA-256 校验输入收进可折叠的「高级：手动校验 SHA-256」区域并去掉「模拟模式可留空」测试文案；FFmpeg/FFprobe 路径补充 `:title`；进度条 `transition-all` 改为 `transition-[width]`。
- **`SettingsView.vue`**：
  - 外观模式切换改为 Segmented 浮起卡片；保留语言/外观/强调色即时持久化并发保护，为需手动保存的「导出与并发」字段增加 `hasUnsavedChanges` 提示；`save-settings-btn` 保留 `.btn-accent`；自定义颜色按钮采用与预设色板一致的圆形色块包裹隐藏 `<input type="color">`。
- **i18n 与 Locale**：
  - 4 套语言文件同步补充新增文案 key（如空态提示、高级校验折叠标题、未保存提示、友好编码器名称、`下一步：字幕样式`），并统一 `zh-CN.json` 中 `estimatedRange` 与 `tokenRange` 的 `{min}–{max}` 连字符格式。

### 5.5 UI 规范文档、本地开发流程与可量化门禁体系（G3-UI & G3-WF）

1. **规范与开发流程文档**：
   - **权威 UI 规范**：更新 `docs/ui-design-system.md`，新增「可量化门禁指标与豁免规则」章节，作为全部前端开发的唯一 UI 真源。
   - **本地开发流程规范（`docs/development-workflow.md`）**：明确要求本地开发必须严格遵循 **Superpowers 流程**（`brainstorming` → `docs/superpowers/specs/*.md` → `writing-plans` → `using-git-worktrees` 新开独立 Worktree 与特性分支 → TDD 实现 → `verify` 门禁 → `finishing-a-development-branch`），并附可选本地 Git Hook 配置指南（`core.hooksPath`）与 `G3-UI` / `G3-WF` 豁免说明。
   - **仓内渐进式披露索引（`AGENTS.md`）**：在根目录新建 `AGENTS.md`，**必须严格遵循渐进式披露（Progressive Disclosure）**：仅作为极精简的文档索引（`<= 40` 行），按「任务场景 → 对应文档/脚本路径」列出索引（`docs/ui-design-system.md`、`docs/development-workflow.md`、`docs/superpowers/specs/`、`scripts/verify.{ps1,sh}`），**严禁**在 `AGENTS.md` 中内联或拷贝具体的配色 Token、字号表、门禁细则或长篇说明。

2. **三层可量化 UI 门禁（`G3-UI`）**：
   - **静态源码门禁（`scripts/check-ui-standards.mjs` → `pnpm check:ui`）**：
     - `UI-Q1` 禁止 `< 12px` 字号类：`src/**/*.{vue,css}` 中 `text-[10px]`、`text-[11px]` 或任意小于 `12px` 的字号类计数 `=== 0`。
     - `UI-Q2` 禁止全属性过渡：`src/**/*.{vue,css}` 中 `transition-all` / `transition:\s*all` 计数 `=== 0`。
     - `UI-Q3` 禁止 `ALL CAPS` 微标签：`src/**/*.vue` 中禁止 `uppercase` 与 `tracking-wide*`（支持单行显式豁免注释 `<!-- ui-gate-allow: hex-uppercase -->` 用于 Hex 输入框）。
     - `UI-Q4` 必需 Token 与动态降级：`src/styles/theme.css` 必须声明 `@media (prefers-reduced-motion: reduce)` 及全部核心 Token（`--bg-app`、`--bg-sidebar`、`--bg-surface`、`--bg-surface-muted`、`--bg-input`、`--bg-hover`、`--active-bg`、`--active-fg`、`--accent-text`、`--border-hairline`、`--border-soft`、`--shadow-tab`）。
     - `UI-Q5` 禁止选中态滥用实心强调色：`SidebarNav.vue` 及含 `role="tab"` 的模板中禁止通过 `backgroundColor: 'var(--accent)'` 做选中态填充。
     - `UI-Q6` 禁止内部枚举与测试文案裸露：`PipelineStepList.vue` / `WorkflowPresetsView.vue` 模板禁止直接渲染 `{{ node.kind }}`；`src/locales/*.json` 禁止包含 `模拟模式` / `mock mode`。
   - **单元测试量化门禁（`src/__tests__/theme.spec.ts` + `src/__tests__/ui_gate.spec.ts`）**：
     - `UI-Q7` WCAG 2.1 AA 对比度：全部 6 个 `ACCENT_PRESETS` 与亮/暗极端色（`#FACC15`、`#E5E7EB`、`#FFFFFF`、`#000000`）在浅色（对 `#FFFFFF`）与深色（对 `#2C2C2E`）下 `contrastRatio(computeAccessibleAccentText(...)) >= 4.5`。
     - `UI-Q8` 门禁脚本自测：`ui_gate.spec.ts` 验证 `check-ui-standards.mjs` 在合法/违规样本与豁免注释上的精准检出与放行。
   - **Playwright E2E 运行时量化门禁（`e2e/gates.spec.ts`）**：
     - `UI-Q9` 单屏主工作区 Accent Budget：核心视图主内容区（`main` 内）可见 `.btn-accent` 数量 `<= 1`。
     - `UI-Q10` 零水平溢出：`1280×800` 与 `1920×1080` 视口下 `document.documentElement.scrollWidth <= window.innerWidth`。
     - `UI-Q11` 多语言 `<html lang>` 同步与最小可读字号：切换 `zh-CN` / `en-US` / `ja-JP` 时 `document.documentElement.lang` 同步匹配，且页面可见常规文本计算字号 `>= 12px`。

3. **本地开发流程可量化门禁（`G3-WF`：`scripts/check-dev-workflow.mjs` → `pnpm check:workflow`）**：
   - `WF-Q1`（非主分支编码，**本地强制**）：当前分支不得为 `main` / `master` 或 detached `HEAD`，须为规范特性分支（`^(feat|fix|refactor|docs|chore|test|ci)/[a-z0-9._-]+$`）。
   - `WF-Q2`（独立 Worktree 编码，**本地强制**）：必须位于独立 Git Worktree（`git rev-parse --git-dir` 与 `--git-common-dir` 规范路径不同，且工作区根 `.git` 为指向 `.git/worktrees/*` 的文件而非目录），严禁在主仓目录直接编码。
   - `WF-Q3`（Superpowers 流程产物校验，**本地强制**）：当分支改动涉及源码目录（`src/`、`crates/`、`src-tauri/`、`scripts/`）时，仓库必须存在对应的 `docs/superpowers/specs/YYYY-MM-DD-*.md` 与 `docs/superpowers/plans/YYYY-MM-DD-*.md`。
   - `WF-Q4`（`AGENTS.md` 渐进式披露门禁，**本地与 CI 始终强制**）：`AGENTS.md` 必须存在、总行数 `<= 40` 行、包含指向 `docs/ui-design-system.md` 与 `docs/development-workflow.md` 的索引，且不含内联 CSS 变量定义（如 `--bg-app:`）或长代码块。
   - **CI 兼容策略**：当检测到环境变量 `CI=true` 或 `GITHUB_ACTIONS=true` 时，自动跳过 `WF-Q1 ~ WF-Q3`（因为 GitHub Actions 在标准单仓 `main`/PR ref 上运行）并打印明确跳过说明，同时**始终强制执行 `WF-Q4`**。

4. **CI 与本地验证集成**：
   - 将 `pnpm check:ui`（`G3-UI`）与 `pnpm check:workflow`（`G3-WF`）同时接入 `scripts/verify.ps1`（`Invoke-Phase3` 与 `fast` 模式）与 `scripts/verify.sh`（`run_phase3` 与 `fast` 模式），通过现有 `.github/workflows/ci.yml` 自动在 Windows / macOS / Linux 三端强制执行。

### 5.6 默认决策清单（Agent Calls）
以下细节由本次设计默认拍板，审阅时如有异议可直接调整：
1. **颜色对比度步进算法**：采用 HSL 亮度微调将 `--accent-text` 迭代至对比度 `>= 4.5:1`，而不修改用户选定的 `--accent` 原色。
2. **动态预览基准宽**：当 `task.media_probe?.width` 为空或 `0` 时，预览缩放默认按 `1920` 宽度基准计算。
3. **校对表行高**：`ROW_HEIGHT` 由 `96px` 调整为 `64px`，保留 `rows="2"` 的紧凑双行字幕编辑容量。

---

## 6. 留给实现者决定的事项（Left to the Builder）

- `computeAccessibleAccentText` 内部 HSL 转换与亮度步进的具体数学实现细节。
- `WorkspaceHeader.vue` 与 `ToastBanner.vue` 的具体 Props/Slots 命名与过渡时长微调（须控制在 `140ms–220ms` 内）。
- 在实施计划中将 Wave 1–4 拆分为具体 TDD Task 的粒度与提交顺序。
