# mini-sub-tran UI 整改实施文档

> **配套基准文档**
> - **设计系统与问题审计**：[ui-design-system.md](file:///d:/workspace/mini-sub-tran/docs/ui-design-system.md)
> - **原型参考**：[ui-style-explorer.html](file:///c:/Users/89462/.gemini/antigravity/brain/70d68a68-54a7-428a-a1df-34e25ca17511/ui-style-explorer.html)
> - **设计规范来源**：[gemini-frontend-design/SKILL.md](file:///C:/Users/89462/.gemini/config/skills/gemini-frontend-design/SKILL.md)

---

## 1. 整改目标、依据与核心红线

### 1.1 整改目标
以 [ui-design-system.md](file:///d:/workspace/mini-sub-tran/docs/ui-design-system.md) 为唯一视觉基准，分 4 个独立可验收的批次（Wave 1 → Wave 4）系统性修复现行前端中发现的 **18 项问题（5 项 P0 + 8 项 P1 + 5 项 P2）**，同时 **100% 保持现有单元测试与 Playwright E2E 门禁全绿**。

### 1.2 不可破坏的测试与契约红线（Guardrails）
在实施以下任何界面改造时，必须严格遵守以下 5 条测试契约（均由 [theme.spec.ts](file:///d:/workspace/mini-sub-tran/src/__tests__/theme.spec.ts)、[gate_components.spec.ts](file:///d:/workspace/mini-sub-tran/src/__tests__/gate_components.spec.ts) 与 [gates.spec.ts](file:///d:/workspace/mini-sub-tran/e2e/gates.spec.ts) 锁定）：

1. **主题引擎导出与预设契约**（`theme.spec.ts`）：
   - `ACCENT_PRESETS` 必须保留 6 个预设及其精确 Hex 值（`#007AFF`、`#5856D6`、`#34C759`、`#FF9500`、`#FF2D55`、`#636366`）。
   - `computeAccessibleForeground('#007AFF')` 返回 `'#ffffff'`；`computeAccentSoft('#007AFF')` 返回 `'rgba(0, 122, 255, 0.14)'`。
   - `applyTheme` 必须继续向 `:root` 写入 `--accent`、`--accent-fg`、`--accent-soft` 及 `data-theme` / `.dark`。
2. **左侧栏 DOM 顺序与导航标识**（`gate_components.spec.ts` gate 1 & `e2e_sidebar_layout_and_theme_accent`）：
   - `[data-testid="nav-config-section"]` 在 DOM 与垂直坐标上必须严格位于 `[data-testid="nav-history-section"]` 之上。
   - 保留 `nav-new-task`、`nav-presets`、`nav-models`、`nav-settings` 与 `history-task-*` 的 `data-testid`。
3. **样式预览、导出与任务费用标识**（`e2e_single_video_pipeline_cost_and_step_detail` & `e2e_style_frame_preview_and_export`）：
   - 保留 `[data-testid="style-template-select"]`（E2E 通过 `.selectOption('style-cinema')` 切换模板）。
   - 保留全部 5 个导出按钮 `data-testid`：`export-srt-btn`、`export-ass-btn`、`export-soft-mkv-btn`、`export-soft-mp4-btn`、`export-hard-mp4-btn`。
   - 保留 `[data-testid="task-cost-header"]` 与 `[data-testid="task-cache-hit-rate"]`。
4. **`TargetLanguageSelector` 交互契约**（`gate_components.spec.ts` regression 2）：
   - 当下拉框选择 `'__custom__'` 时，必须渲染 `customInputTestId` 对应输入框并立即向上触发 `update:modelValue` 为 `''`；输入自定义语言后正常回传。
5. **设置页保存按钮样式与并发保存保护**（`gate_components.spec.ts` regression 3 & `e2e_sidebar_layout_and_theme_accent`）：
   - 保留 `[data-testid="save-settings-btn"]` 且其背景色与文字色必须受 `--accent` 与 `--accent-fg` 驱动。
   - 语言 / 外观 / 强调色的即时持久化并发锁与 `suppressWatchSync` 机制不可退化。

---

## 2. 18 项 UI 问题整改总台账（R-01 ~ R-18）

| 编号 | 优先级 | 问题概述 | 涉及文件与行号 | 所属批次 | 验收标准 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **R-01** | **P0** | 选中态滥用实心 `--accent`，同屏多个高饱和蓝块抢焦点 | [SidebarNav.vue](file:///d:/workspace/mini-sub-tran/src/components/SidebarNav.vue#L104-L278)、[TaskDetailView.vue](file:///d:/workspace/mini-sub-tran/src/views/TaskDetailView.vue#L201-L254)、[WorkflowPresetsView.vue](file:///d:/workspace/mini-sub-tran/src/views/WorkflowPresetsView.vue#L272-L280)、[ModelsEnginesView.vue](file:///d:/workspace/mini-sub-tran/src/views/ModelsEnginesView.vue#L721-L1054)、[SettingsView.vue](file:///d:/workspace/mini-sub-tran/src/views/SettingsView.vue#L256-L260)、[StylePreviewPanel.vue](file:///d:/workspace/mini-sub-tran/src/components/StylePreviewPanel.vue#L839-L847) | **Wave 1** | 单屏实心 `--accent` 主 CTA $\le 1$ 处；导航/列表选中态使用 `--active-bg` + `--active-fg`；Segmented Tabs 使用 `--bg-surface` + `--shadow-tab` |
| **R-02** | **P0** | 缺失 `--accent-text` 导致亮强调色文字不可读；浅色侧栏与画布无色差；输入框融于卡片 | [useTheme.ts](file:///d:/workspace/mini-sub-tran/src/composables/useTheme.ts#L12-L148)、[theme.css](file:///d:/workspace/mini-sub-tran/src/styles/theme.css#L8-L43)、[tailwind.config.ts](file:///d:/workspace/mini-sub-tran/tailwind.config.ts#L8-L22) | **Wave 1** | 任意预设或亮色（如 `#FACC15`、`#34C759`）下 `--accent-text` 对比度 $\ge 4.5:1$；侧边栏与主画布、输入框与卡片边界清晰可辨 |
| **R-03** | **P0** | 宽屏孤岛化、缺失固定 `48px` Workspace Header、各页 `max-w-*` 跳动 | [App.vue](file:///d:/workspace/mini-sub-tran/src/App.vue#L41-L69)、[SettingsView.vue](file:///d:/workspace/mini-sub-tran/src/views/SettingsView.vue#L187)、[NewTaskView.vue](file:///d:/workspace/mini-sub-tran/src/views/NewTaskView.vue#L349)、[BatchView.vue](file:///d:/workspace/mini-sub-tran/src/views/BatchView.vue#L242)、[TaskDetailView.vue](file:///d:/workspace/mini-sub-tran/src/views/TaskDetailView.vue#L111)、[WorkflowPresetsView.vue](file:///d:/workspace/mini-sub-tran/src/views/WorkflowPresetsView.vue#L245)、[ModelsEnginesView.vue](file:///d:/workspace/mini-sub-tran/src/views/ModelsEnginesView.vue#L709) | **Wave 2** | 统一 `48px` Workspace Header；表单页统一 `max-w-5xl`、工作台页统一 `max-w-7xl`；边栏收敛至 `236px` |
| **R-04** | **P0** | 云端 ASR 无提供商时右侧空表单仍可点击「设为当前启用」 | [ModelsEnginesView.vue](file:///d:/workspace/mini-sub-tran/src/views/ModelsEnginesView.vue#L1176-L1183) | **Wave 2** | 无提供商且非新建态时显示空状态引导；仅当存在已保存的 `asrDraft.id` 时才渲染「设为当前启用」 |
| **R-05** | **P0** | 字幕样式页调参时预览画面滑出视口 + 硬编码 `PREVIEW_SCALE = 0.48` | [StylePreviewPanel.vue](file:///d:/workspace/mini-sub-tran/src/components/StylePreviewPanel.vue#L28)、[StylePreviewPanel.vue](file:///d:/workspace/mini-sub-tran/src/components/StylePreviewPanel.vue#L552-L1219) | **Wave 3** | 预览舞台桌面端 `lg:sticky lg:top-5` 固定；预览字号与边距按实际容器宽度/视频分辨率动态缩放 |
| **R-06** | **P1** | 任务详情页顶部 3 张费用卡与 `CostSummaryPopover` 双重重复渲染 | [PipelineStepList.vue](file:///d:/workspace/mini-sub-tran/src/components/PipelineStepList.vue#L545-L626) | **Wave 3** | 合并为单一可展开费用汇总头，保留 `task-cost-header` 与 `task-cache-hit-rate`，释放 ~`180px` 首屏空间 |
| **R-07** | **P1** | 样式模板 `<select>` + 胶囊双控件冗余；导出区 5 按钮平铺 | [StylePreviewPanel.vue](file:///d:/workspace/mini-sub-tran/src/components/StylePreviewPanel.vue#L696-L858) | **Wave 3** | 保留 `style-template-select` 下拉并移除冗余胶囊；导出区分为「2 列次级输出 + 全宽硬字幕主 CTA」 |
| **R-08** | **P1** | `TargetLanguageSelector` 常驻自定义框撑高网格导致对齐错位 | [TargetLanguageSelector.vue](file:///d:/workspace/mini-sub-tran/src/components/TargetLanguageSelector.vue#L73-L97) | **Wave 2** | 仅在选择自定义语言时渲染输入框；预置语种模式下两侧网格底部严格对齐 |
| **R-09** | **P1** | 镜像与代理三列输入框因中间带快捷按钮导致横向高度错位 | [ModelsEnginesView.vue](file:///d:/workspace/mini-sub-tran/src/views/ModelsEnginesView.vue#L1619-L1659) | **Wave 2** | 三列标题行统一固定高度（`h-5 flex items-center justify-between`），输入框顶边完全齐平 |
| **R-10** | **P1** | 内部枚举（`extract_audio`、`software_libx264`）、测试提示与静态「就绪」胶囊暴露给用户 | [PipelineStepList.vue](file:///d:/workspace/mini-sub-tran/src/components/PipelineStepList.vue#L738-L740)、[WorkflowPresetsView.vue](file:///d:/workspace/mini-sub-tran/src/views/WorkflowPresetsView.vue#L458-L460)、[ModelsEnginesView.vue](file:///d:/workspace/mini-sub-tran/src/views/ModelsEnginesView.vue#L1482-L1504)、[SidebarNav.vue](file:///d:/workspace/mini-sub-tran/src/components/SidebarNav.vue#L77-L81) | **Wave 4** | 全部技术枚举替换为本地化友好名称或语义副文案；SHA-256 收进可折叠高级校验且去除“模拟模式”文案；移除静态装饰胶囊 |
| **R-11** | **P1** | 字号失控（7 档）与 `10px/11px` 滥用；LLM 模型单价行错乱 | [ModelsEnginesView.vue](file:///d:/workspace/mini-sub-tran/src/views/ModelsEnginesView.vue#L919-L968)、全站 `src/**/*.vue` | **Wave 2** | 全站收敛为 `16px / 14px / 13px / 12px` 四档，彻底移除 `text-[10px]` / `text-[11px]`；LLM 单价 4 列独立成行 |
| **R-12** | **P1** | 校对表写死 `h-[600px]` 且 `ROW_HEIGHT = 96` 过疏，缺少下一步引导 | [ProofreadTable.vue](file:///d:/workspace/mini-sub-tran/src/components/ProofreadTable.vue#L16)、[ProofreadTable.vue](file:///d:/workspace/mini-sub-tran/src/components/ProofreadTable.vue#L416) | **Wave 3** | 滚动区自适应占满视口剩余高度（`flex-1 min-h-0`），`ROW_HEIGHT` 降至 `64`，增加跳转「样式与导出」CTA |
| **R-13** | **P1** | 应用设置页混用“即时自动保存”与“手动保存”，缺少脏状态提示 | [SettingsView.vue](file:///d:/workspace/mini-sub-tran/src/views/SettingsView.vue#L124-L203) | **Wave 2** | 为需点击保存的导出/并发/汇率字段增加未保存提示（保留 `save-settings-btn` 的 `.btn-accent` 样式与并发保护） |
| **R-14** | **P2** | 违规使用 `transition-all` 且缺失 `prefers-reduced-motion` 支持 | [ModelsEnginesView.vue](file:///d:/workspace/mini-sub-tran/src/views/ModelsEnginesView.vue#L1589)、[StylePreviewPanel.vue](file:///d:/workspace/mini-sub-tran/src/components/StylePreviewPanel.vue#L786)、[theme.css](file:///d:/workspace/mini-sub-tran/src/styles/theme.css) | **Wave 1 & 4** | 替换为精确 `transition-[width]`，在 `theme.css` 全局补充 `@media (prefers-reduced-motion: reduce)` |
| **R-15** | **P2** | 大量表单控件缺失一致的焦点环样式 | [ModelsEnginesView.vue](file:///d:/workspace/mini-sub-tran/src/views/ModelsEnginesView.vue#L824-L863)、[WorkflowPresetsView.vue](file:///d:/workspace/mini-sub-tran/src/views/WorkflowPresetsView.vue#L516-L548)、[SettingsView.vue](file:///d:/workspace/mini-sub-tran/src/views/SettingsView.vue#L329-L381)、[StylePreviewPanel.vue](file:///d:/workspace/mini-sub-tran/src/components/StylePreviewPanel.vue#L896-L925) | **Wave 4** | 全站 `<input>` / `<select>` / `<textarea>` / `<button>` 统一 `focus-visible` 焦点环与 `--bg-input` 样式 |
| **R-16** | **P2** | 存在 `uppercase tracking-wider/wide` 与 `<html lang="en">` 硬编码 | [SidebarNav.vue](file:///d:/workspace/mini-sub-tran/src/components/SidebarNav.vue#L96)、[ProofreadTable.vue](file:///d:/workspace/mini-sub-tran/src/components/ProofreadTable.vue#L404)、[StylePreviewPanel.vue](file:///d:/workspace/mini-sub-tran/src/components/StylePreviewPanel.vue#L959)、[index.html](file:///d:/workspace/mini-sub-tran/index.html#L2) | **Wave 2** | 移除全部 `uppercase` / `tracking-wide*`，统一 Sentence case；`useI18n` 同步设置 `document.documentElement.lang` |
| **R-17** | **P2** | 列表项使用带边框阴影的嵌套卡片套娃 | [NewTaskView.vue](file:///d:/workspace/mini-sub-tran/src/views/NewTaskView.vue#L420-L607)、[WorkflowPresetsView.vue](file:///d:/workspace/mini-sub-tran/src/views/WorkflowPresetsView.vue#L438-L443) | **Wave 3** | 改为 `1px` 分割线或无边框浅底列表行 |
| **R-18** | **P2** | 中英文混排、缺折叠箭头、缺路径 `:title`、Toast 不消失、范围符号不一致、色板按钮割裂 | [WorkflowPresetsView.vue](file:///d:/workspace/mini-sub-tran/src/views/WorkflowPresetsView.vue#L37)、[ModelsEnginesView.vue](file:///d:/workspace/mini-sub-tran/src/views/ModelsEnginesView.vue#L1410-L1433)、[SettingsView.vue](file:///d:/workspace/mini-sub-tran/src/views/SettingsView.vue#L295-L301)、[zh-CN.json](file:///d:/workspace/mini-sub-tran/src/locales/zh-CN.json#L266-L268) | **Wave 4** | 逐项对齐 i18n、补齐 `:title` 与折叠箭头、统一 2.5s 自动消失 Toast、统一符号与颜色选择器外观 |

---

## 3. 分批次可执行整改方案

### Wave 1：设计 Token、无障碍对比度与选中态降噪（P0 核心）

> **目标**：先建好语义 Token 地基，再全站替换刺眼的实心蓝块选中态。完成后应用色彩层级立即回到原型 `native` 质感。

#### Task 1.1：升级 `theme.css` 与 `tailwind.config.ts`
- **改动文件**：[src/styles/theme.css](file:///d:/workspace/mini-sub-tran/src/styles/theme.css)、[tailwind.config.ts](file:///d:/workspace/mini-sub-tran/tailwind.config.ts)
- **具体步骤**：
  1. 在 `theme.css` `:root[data-theme='light']` 与 `:root[data-theme='dark']` 中补齐并修正以下变量：
     - Light：`--bg-app: #f5f5f7`（或纯白 `#ffffff` 配卡片阴影）、`--bg-sidebar: #ebedf0`（若 `--bg-app` 为 `#f5f5f7`，则侧边栏需略深形成清晰面色分层；若按原型 `--bg-app: #ffffff` 则 `--bg-sidebar: #f5f5f7`）、`--bg-input: #f9f9fb`、`--bg-hover: rgba(0, 0, 0, 0.04)`、`--border-hairline: rgba(0, 0, 0, 0.08)`、`--border-soft: rgba(0, 0, 0, 0.05)`、`--text-primary: #1d1d1f`、`--text-muted: #6e6e73`、`--shadow-tab: 0 1px 3px rgba(0, 0, 0, 0.10)`。
     - Dark：`--bg-app: #1c1c1e`、`--bg-sidebar: #242426`、`--bg-surface: #2c2c2e`、`--bg-surface-muted: #333336`、`--bg-input: #1c1c1e`、`--bg-hover: rgba(255, 255, 255, 0.07)`、`--border-hairline: rgba(255, 255, 255, 0.10)`、`--border-soft: rgba(255, 255, 255, 0.06)`、`--text-primary: #f5f5f7`、`--text-muted: #98989d`、`--shadow-tab: 0 1px 3px rgba(0, 0, 0, 0.35)`。
     - 动态选中变量默认值：`--active-bg: rgba(0, 122, 255, 0.11)`、`--active-fg: #0066d6`、`--accent-text: #0066d6`（Dark 下为 `rgba(10, 132, 255, 0.20)` 与 `#64b5ff`）。
  2. 在 `theme.css` 增加 `.thin-scroll` 滚动条样式与 `@media (prefers-reduced-motion: reduce)` 全局降级规则。
  3. 在 `tailwind.config.ts` 中映射 `input-bg: 'var(--bg-input)'`、`hover-bg: 'var(--bg-hover)'`、`active-bg: 'var(--active-bg)'`、`active-fg: 'var(--active-fg)'`、`accent-text: 'var(--accent-text)'`、`shadow-tab: 'var(--shadow-tab)'`。
- **DoD**：`pnpm.cmd typecheck` 通过，深浅模式下侧边栏、主画布、卡片与输入框存在明确视觉层次。

#### Task 1.2：增强 `useTheme.ts` 动态无障碍派生
- **改动文件**：[src/composables/useTheme.ts](file:///d:/workspace/mini-sub-tran/src/composables/useTheme.ts)、[src/__tests__/theme.spec.ts](file:///d:/workspace/mini-sub-tran/src/__tests__/theme.spec.ts)
- **具体步骤**：
  1. 新增 `computeAccessibleAccentText(hex: string, resolved: 'light' | 'dark'): string`：
     - Light 模式下检测 `contrastRatio(hex, '#ffffff')`，若 `< 4.5`，按 HSL/RGB 亮度步进压暗直到相对 `#ffffff` 达到 `>= 4.5:1`。
     - Dark 模式下检测 `contrastRatio(hex, '#2c2c2e')`，若 `< 4.5`，按亮度步进提亮直到相对 `#2c2c2e` 达到 `>= 4.5:1`。
  2. 在 `writeThemeToDom` 中同步写入 `--accent-text`、`--active-fg`（同 `--accent-text`）以及 `--active-bg`（`computeAccentSoft(normalized, resolved === 'dark' ? 0.2 : 0.11)`）。
  3. **红线保护**：保持 `computeAccessibleForeground`、`computeAccentSoft` 默认参数 `0.14` 与 `ACCENT_PRESETS` 不变，确保 `theme.spec.ts` 现有 6 个用例 100% 通过，并新增 `computeAccessibleAccentText` 单测。
- **DoD**：`pnpm.cmd test:unit src/__tests__/theme.spec.ts` 全部通过。

#### Task 1.3：全站选中态与 Segmented Control 去“满屏蓝”
- **改动文件**：[SidebarNav.vue](file:///d:/workspace/mini-sub-tran/src/components/SidebarNav.vue)、[TaskDetailView.vue](file:///d:/workspace/mini-sub-tran/src/views/TaskDetailView.vue)、[WorkflowPresetsView.vue](file:///d:/workspace/mini-sub-tran/src/views/WorkflowPresetsView.vue)、[ModelsEnginesView.vue](file:///d:/workspace/mini-sub-tran/src/views/ModelsEnginesView.vue)、[SettingsView.vue](file:///d:/workspace/mini-sub-tran/src/views/SettingsView.vue)、[StylePreviewPanel.vue](file:///d:/workspace/mini-sub-tran/src/components/StylePreviewPanel.vue)
- **具体步骤**：
  1. **左侧导航与列表选中项**（`SidebarNav` 配置项 & 历史任务项、`WorkflowPresetsView` 模板列表、`ModelsEnginesView` LLM/ASR 提供商列表）：移除内联 `:style="{ backgroundColor: 'var(--accent)', color: 'var(--accent-fg)' }"`，改用 `bg-[var(--active-bg)] text-[var(--active-fg)] font-medium`。
  2. **Sidebar 新建任务按钮**：移除 `appStore.activeView === 'new-task' ? 'ring-2 ring-hairline-strong' : ''` 生硬灰框。
  3. **Segmented Controls**（`TaskDetailView` 3 页签、`ModelsEnginesView` 4 页签、`SettingsView` 外观模式 3 按钮）：移除实心 `--accent` 绑定，选中态统一改为 `bg-surface text-ink shadow-tab font-semibold`。
  4. **文字链接**：全站 `text-accent` 改为 `text-[var(--accent-text)]`（或配置 Tailwind `accent-text`）。
  5. **历史任务列表轻量化**：将 `SidebarNav` 中每个历史项右侧带边框的文字状态胶囊替换为 `8px` 实心语义圆点（保留 `title` 与 `sr-only` 状态文字）。
- **DoD**：任意界面同时至多只有 1 个实心 `.btn-accent` 主按钮；`e2e/gates.spec.ts` 中 `e2e_sidebar_layout_and_theme_accent`（含 `save-settings-btn` 颜色断言）通过。

---

### Wave 2：桌面壳层统一、字号收敛与高频表单 Bug 修复（P0 + P1）

#### Task 2.1：桌面壳层与容器宽度标准化
- **改动文件**：[App.vue](file:///d:/workspace/mini-sub-tran/src/App.vue)、[SidebarNav.vue](file:///d:/workspace/mini-sub-tran/src/components/SidebarNav.vue)、6 个 `src/views/*.vue`
- **具体步骤**：
  1. `SidebarNav.vue` 宽度从 `w-[264px]` 收敛至 `w-[236px]`，内边距 `p-3`。
  2. 在 `App.vue` 或统一布局壳层中建立固定 `48px`（`h-12`）顶部 Workspace Header（左侧当前视图/任务标题 + 副状态，右侧预留操作槽位如 Segmented Tabs 或唯一主 CTA）。
  3. 统一各页最大内容宽度：表单/设置类（`NewTaskView`、`SettingsView`、`WorkflowPresetsView`、`ModelsEnginesView`）统一 `max-w-5xl`（`1024px`）；任务工作区类（`BatchView`、`TaskDetailView`）统一 `max-w-7xl`（`1280px`）或 `w-full` 自适应，消除切换页面时宽度跳动。

#### Task 2.2：严格 3+1 字号阶梯与排版治理
- **改动文件**：[index.html](file:///d:/workspace/mini-sub-tran/index.html)、[useI18n.ts](file:///d:/workspace/mini-sub-tran/src/composables/useI18n.ts)、全站 `src/**/*.vue`
- **具体步骤**：
  1. 全局检索替换 `text-[10px]` 与 `text-[11px]`，统一收敛至 `text-xs`（`12px`，辅助档）或 `text-[13px]`（`13px`，标签/控件档），主正文保持 `text-sm`（`14px`），区块标题 `text-base`（`16px`）。
  2. 移除 `SidebarNav.vue:96,166`、`ProofreadTable.vue:404`、`StylePreviewPanel.vue:959,1090` 中的 `uppercase tracking-wider` / `tracking-wide`，统一 Sentence case。
  3. 在 `useI18n.ts` 的 `setUiLanguage` 中同步设置 `document.documentElement.lang`（如 `zh-CN` / `zh-TW` / `en` / `ja`）。

#### Task 2.3：高频表单 Bug 与布局错位修复
- **改动文件**：[ModelsEnginesView.vue](file:///d:/workspace/mini-sub-tran/src/views/ModelsEnginesView.vue)、[TargetLanguageSelector.vue](file:///d:/workspace/mini-sub-tran/src/components/TargetLanguageSelector.vue)、[SettingsView.vue](file:///d:/workspace/mini-sub-tran/src/views/SettingsView.vue)
- **具体步骤**：
  1. **云端 ASR 空状态 Bug**（`ModelsEnginesView.vue:1176-1183`）：
     - 将「设为当前启用」按钮条件改为 `v-if="!asrDraft.isNew && asrDraft.id"`。
     - 当 `configStore.asrProviders.length === 0 && !asrDraft.isNew` 时，右侧显示空状态提示卡片与「+ 新增提供商」引导按钮，避免渲染孤立空表单。
  2. **镜像与代理三列对齐**（`ModelsEnginesView.vue:1619-1659`）：
     - 三列 Label 容器统一加 `h-5 flex items-center justify-between`（即使没有右侧快捷按钮也保持同等 `20px` 高度），确保三个输入框严格齐平。
  3. **LLM 模型单价行重构**（`ModelsEnginesView.vue:919-968`）：
     - 将「支持思考参数」复选框移入上方模型基本信息行，下方「计价币种 / 常规输入 / 缓存命中 / 输出单价」独占整行 `grid-cols-2 sm:grid-cols-4 gap-3`，标签升级为 `12px`。
  4. **`TargetLanguageSelector` 按需展开**（`TargetLanguageSelector.vue:73-97`）：
     - 在自定义 `<input>` 上添加 `v-if="isCustomSelected"`。
     - **红线保护**：`gate_components.spec.ts` `regression 2` 先触发 `setValue('__custom__')` 再查找 `target-custom`，`v-if="isCustomSelected"` 会在 `selectValue` 变为 `'__custom__'` 时立即渲染该输入框，完全兼容测试。
  5. **应用设置页保存心智统一**（`SettingsView.vue:124-203`）：
     - 新增 `hasUnsavedChanges` 计算属性追踪导出目录、格式、并发数、汇率与托盘开关，未保存时在顶栏显示温和的未保存提示并高亮保存按钮（仍保留 `save-settings-btn` 的 `.btn-accent` 类名与颜色供 E2E 断言）。

---

### Wave 3：核心工作流页面减噪与空间体验升级（P0 + P1）

#### Task 3.1：`NewTaskView.vue` 去套娃
- **改动文件**：[NewTaskView.vue](file:///d:/workspace/mini-sub-tran/src/views/NewTaskView.vue)
- **具体步骤**：
  1. 已选文件列表与处理流程预览列表去掉内层带边框卡片样式，改用 `divide-y divide-[var(--border-soft)]` 或无边框 `--bg-surface-muted/60` 轻量行。
  2. 固定步骤（音频提取、ASR）右侧不显示易与复选框混淆的「已启用」胶囊，改为简洁的 `text-[var(--text-muted)]` 状态文字。

#### Task 3.2：`PipelineStepList.vue` 合并双重费用区
- **改动文件**：[PipelineStepList.vue](file:///d:/workspace/mini-sub-tran/src/components/PipelineStepList.vue)
- **具体步骤**：
  1. 将顶部 3 张 KPI 卡片（`546-619` 行）与重复的 `CostSummaryPopover`（`621-625` 行）合并为单一紧凑的 `data-testid="task-cost-header"` 卡片：上方一行横排展示「总费用 + 总 Token + 缓存命中率（保留 `data-testid="task-cache-hit-rate"`）+ 节省金额」，右侧放「查看分步明细」折叠按钮，展开后显示分步明细。
- **DoD**：`e2e_single_video_pipeline_cost_and_step_detail` 与 `gate_components.spec.ts` 对 `task-cost-header` 的全部断言通过。

#### Task 3.3：`ProofreadTable.vue` 视口自适应与高密度排版
- **改动文件**：[ProofreadTable.vue](file:///d:/workspace/mini-sub-tran/src/components/ProofreadTable.vue)、[TaskDetailView.vue](file:///d:/workspace/mini-sub-tran/src/views/TaskDetailView.vue)
- **具体步骤**：
  1. 外层与 `TaskDetailView` 配合改为 `flex-1 min-h-0 flex flex-col`，滚动容器去掉 `h-[600px]`，改用 `flex-1 min-h-[360px]` 自适应撑满剩余桌面高度。
  2. 将 `ROW_HEIGHT` 从 `96` 调整为 `64`（并同步调整单元格内边距与 `rows="2"` 的紧凑行高），一屏可见条目从 5–6 条提升至 10–14 条。
  3. 原文/译文编辑框默认采用无边框透明/极轻底色，仅在 `:hover` 与 `:focus` 时显现细边框，大幅降低表格栅格噪音。
  4. 在工具栏右侧「保存校对」旁增加次级推进按钮（「下一步：字幕样式 →」），触发父组件切换至 `style` Tab。

#### Task 3.4：`StylePreviewPanel.vue` 固定预览画布与控件减噪
- **改动文件**：[StylePreviewPanel.vue](file:///d:/workspace/mini-sub-tran/src/components/StylePreviewPanel.vue)
- **具体步骤**：
  1. 左侧预览列（`lg:col-span-7`）添加 `lg:sticky lg:top-5 lg:self-start`，确保滚动右侧参数面板时视频帧画面始终停留在视野内。
  2. 使用 `ResizeObserver` 监听 `[data-testid="style-preview-stage"]` 宽度，结合 `effectiveTask.media_probe?.width` 动态计算 `previewScale`（回退默认 `1920` 宽度基准），替换硬编码 `PREVIEW_SCALE = 0.48`。
  3. 样式模板卡片只保留 `[data-testid="style-template-select"]` 下拉选择（移除下方重复的 4 个胶囊按钮）。
  4. 导出与视频合成区分层重构：上方 `grid-cols-2 gap-2` 放置次级按钮（`export-srt-btn`、`export-ass-btn`、`export-soft-mkv-btn`、`export-soft-mp4-btn`），下方全宽放置唯一主 CTA（`export-hard-mp4-btn`，保留 `.btn-accent`）。
  5. 修正主/副字幕中颜色选择器与滑块同行垂直居中对齐（`items-center`）。

---

### Wave 4：终端文案净化、动效合规与细节打磨（P1 + P2）

#### Task 4.1：内部标识与开发期文案净化
- **改动文件**：[PipelineStepList.vue](file:///d:/workspace/mini-sub-tran/src/components/PipelineStepList.vue)、[WorkflowPresetsView.vue](file:///d:/workspace/mini-sub-tran/src/views/WorkflowPresetsView.vue)、[ModelsEnginesView.vue](file:///d:/workspace/mini-sub-tran/src/views/ModelsEnginesView.vue)、[SidebarNav.vue](file:///d:/workspace/mini-sub-tran/src/components/SidebarNav.vue)、[zh-CN.json](file:///d:/workspace/mini-sub-tran/src/locales/zh-CN.json)（同步 `zh-TW` / `en-US` / `ja-JP`）
- **具体步骤**：
  1. 移除 `PipelineStepList` 与 `WorkflowPresetsView` 中的 `node.kind`（`extract_audio` / `asr` / `smart_split` / `llm_transform`）原始枚举胶囊，改用人类可读的读写模式/执行摘要副文案。
  2. 移除 `SidebarNav.vue:77-81` 静态「就绪」装饰胶囊。
  3. `ModelsEnginesView.vue` 中：将 `software_libx264` 映射为本地化友好名称（如「软件编码 (x264)」）；将 SHA-256 输入框折叠进“高级：手动校验 SHA-256”区域，并去除占位符中的「模拟模式可留空」测试文案；为 FFmpeg / FFprobe 路径补充 `:title` 悬浮提示。
  4. `WorkflowPresetsView.vue` 中：内置模板描述与节点名优先走 `translateBuiltinName` / i18n；可展开节点行右侧补齐 `ChevronDown` / `ChevronUp` 折叠箭头。
  5. 统一 `zh-CN.json` 中 `estimatedRange` 与 `tokenRange` 的范围连字符格式（统一为 `{min}–{max}`）。

#### Task 4.2：动效、焦点环与 Toast 收口
- **改动文件**：[ModelsEnginesView.vue](file:///d:/workspace/mini-sub-tran/src/views/ModelsEnginesView.vue)、[StylePreviewPanel.vue](file:///d:/workspace/mini-sub-tran/src/components/StylePreviewPanel.vue)、[SettingsView.vue](file:///d:/workspace/mini-sub-tran/src/views/SettingsView.vue)、[WorkflowPresetsView.vue](file:///d:/workspace/mini-sub-tran/src/views/WorkflowPresetsView.vue)、[PipelineStepList.vue](file:///d:/workspace/mini-sub-tran/src/components/PipelineStepList.vue)
- **具体步骤**：
  1. 将 `ModelsEnginesView.vue:1589` 与 `StylePreviewPanel.vue:786` 的 `transition-all` 替换为 `transition-[width] duration-200 ease-[cubic-bezier(0.22,1,0.36,1)]`。
  2. 全站表单输入框与按钮补齐统一 `focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]`（或 `focus:border-accent`）。
  3. 为 `WorkflowPresetsView`、`SettingsView`、`PipelineStepList` 的保存成功提示（`savedToast` / `snapshotSavedToast`）补充 `2500ms` 自动隐藏定时器与手动关闭按钮。
  4. 优化 `SettingsView.vue:295-301` 自定义颜色触发器：使用与圆形预设色板一致的圆形色块包裹隐藏的 `<input type="color">`，消除原生方框割裂感。

---

## 4. 测试契约与回归防线矩阵

### 4.1 必须保持通过的现有门禁
| 测试套件 | 关键覆盖点 | 整改关联批次 |
| :--- | :--- | :--- |
| [theme.spec.ts](file:///d:/workspace/mini-sub-tran/src/__tests__/theme.spec.ts) | 6 色预设、`computeAccessibleForeground` AA 对比度、`applyTheme` 变量注入 | Wave 1 |
| [i18n.spec.ts](file:///d:/workspace/mini-sub-tran/src/__tests__/i18n.spec.ts) | 4 语言键对齐、无缺失翻译键 | Wave 4 |
| [gate_components.spec.ts](file:///d:/workspace/mini-sub-tran/src/__tests__/gate_components.spec.ts) | 侧栏顺序、费用重算、ASR 时间戳校验、`TargetLanguageSelector`、`SettingsView` 并发保存、万条虚拟滚动 DOM 有界 | Wave 1–3 |
| [e2e/gates.spec.ts](file:///d:/workspace/mini-sub-tran/e2e/gates.spec.ts) | 主题切换与 `#FACC15` 对比度、单任务费用与详情、校对覆盖确认弹窗、样式帧预览与导出、批量流程 | Wave 1–4 |

### 4.2 建议随整改补充的新回归单测
1. **`theme.spec.ts` 新增**：校验 6 套预设色与 `#FACC15` 在浅色（相对 `#ffffff`）和深色（相对 `#2c2c2e`）模式下，`--accent-text` 对比度均 $\ge 4.5:1$。
2. **`gate_components.spec.ts` 新增**：`ModelsEnginesView` 在无云端 ASR 提供商时，不渲染「设为当前启用」按钮或处于不可点击状态。
3. **静态门禁检查**：校验 `src/` 中不存在 `transition-all` 与 `text-[10px]`。

---

## 5. 验收命令与视觉巡检清单

### 5.1 自动化验证命令（Windows）
每完成一个 Wave 后，按顺序执行以下验证：

```powershell
pnpm.cmd typecheck
pnpm.cmd test:unit
pnpm.cmd test:e2e
```

### 5.2 全屏视觉巡检矩阵（完成后重新截图对照 `shots/*.png`）
- **视口覆盖**：`1280 × 800`（标准笔记本）与 `1920 × 1080`（桌面宽屏）。
- **主题覆盖**：浅色默认 `#007AFF`、深色默认 `#0A84FF`、亮色自定义 `#FACC15` 与 `#34C759`。
- **10 屏逐一确认**：
  - [ ] 新建任务：网格左右底部对齐、无嵌套卡片套娃、右侧仅 1 个实心主 CTA。
  - [ ] 批量任务：顶栏统一、费用与任务行层次清晰。
  - [ ] 处理流程：单一可展开费用汇总、无 `extract_audio`/`llm_transform` 枚举胶囊。
  - [ ] 字幕校对：自适应撑满窗口高度、单屏可见 $\ge 10$ 行、右上角有下一步按钮。
  - [ ] 字幕样式与导出：左侧预览 `sticky` 固定可见、单一模板下拉、导出按钮主次分层。
  - [ ] 工作流模板：选中项柔和高亮、中文界面无英文残留、节点行有折叠箭头。
  - [ ] 模型与引擎（LLM / 云端 ASR / 本地 Whisper / 引擎与镜像）：单价行不拥挤、空态无误导按钮、三列镜像齐平、无测试文案。
  - [ ] 应用设置：即时保存项与手动保存项提示清晰、自定义色块风格统一。
