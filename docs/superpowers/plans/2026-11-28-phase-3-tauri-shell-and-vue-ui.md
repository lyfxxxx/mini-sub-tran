# Phase 3: Tauri 2 薄桌面壳与 Vue 3 原生清透前端 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 接入极薄的 Tauri 2 桌面壳（`tauri-specta` 自动类型绑定、实时 Event 推送、Asset 抽帧协议、托盘休眠释放 WebView），并构建 Vue 3 原生清透极简前端（左侧设置置顶于历史之上、可调主题强调色+自动对比度、单/批量融合拖放与实时费用、处理流程+只读节点详情展开+级联重跑、万条虚拟滚动校对表、字幕样式模板+视频帧实时叠加预览与导出），配齐 Vitest 与 Playwright 无头 E2E 门槛套件。

**Architecture:** `src-tauri` 仅做 `mini-sub-core` 的薄命令与事件桥接；前端所有 IPC 通过 `src/api/client.ts` 抽象层访问 `tauri-specta` 生成的 `src/bindings.ts`，当 `VITE_MOCK_TAURI=1` 时无缝切换至强类型内存替身 `src/mocks/tauriMock.ts`，使 Agent 可通过 Vitest 和 Playwright 零依赖验证全部交互与视觉结构红线。

**Tech Stack:** Tauri 2 (`tauri-specta`, `tauri-plugin-dialog`, `tauri-plugin-shell`), Vue 3 + TypeScript + Vite + Tailwind CSS + Pinia + `@tanstack/vue-virtual`, Vitest + `@vue/test-utils`, Playwright (Chromium headless).

**Spec:** [2026-11-28-mini-sub-tran-design.md](file:///d:/workspace/mini-sub-tran/docs/superpowers/specs/2026-11-28-mini-sub-tran-design.md)

## Global Constraints

- 前端技术栈固定为 **Vue 3 + TypeScript + Vite + Tailwind CSS + Pinia + `@tanstack/vue-virtual`**。
- 左侧栏顺序硬约束：`+ 新建任务` → **配置区（工作流模板 / 模型与引擎 / 应用设置）** 位于 **历史任务列表** 之上。
- 视觉风格固定为 **原生清透极简风**（圆角 `10–14px`、浅色/深色/跟随系统、主题强调色可调且自动保障按钮文字对比度）。
- 字幕校对表必须使用 `shallowRef` + `@tanstack/vue-virtual`，严禁将全量历史任务的字幕数组驻留 Pinia。
- 视频抽帧图一律经 Tauri Asset 协议加载，绝不转 Base64 塞入 JS 内存。
- Windows 下脚本与命令统一使用 `pnpm.cmd` 避免 PowerShell 执行策略报错。

## Review Focus

以下 5 类前后端集成与交互失效模式由本阶段门槛用例显式钉死：
1. **Rust ↔ TS 类型契约漂移**：修改 Rust Command 返回结构后忘记更新 `src/bindings.ts` → 钉死在 Task 1 `G3-1`（`cargo test export_bindings` + 校验 `src/bindings.ts` 无未提交漂移 + `vue-tsc --noEmit`）。
2. **万条字幕渲染卡顿 / 内存暴涨**：加载 10,000 条字幕到 `ProofreadTable.vue` 时，真实渲染的 DOM 行数必须严格有界（`< 80` 行）→ 钉死在 Task 4 `g3_3_proofread_virtual_scroll_bounds_dom_for_10k_cues`。
3. **重跑覆盖手工校对的防误操作拦截**：用户修改校对内容后切回「处理流程」点「从此步重跑」，必须弹出确认对话框；点取消时手工修改完好保留，点确认才带 `allowOverwriteProofread: true` 触发重跑 → 钉死在 Task 5 `e2e_rerun_warns_before_overwriting_proofread`。
4. **自定义浅色主题色导致按钮白字不可读**：用户输入高亮度主题色（如 `#FACC15` / `#E5E7EB`）时，`useTheme` 必须自动将 `--accent-fg` 切换为深色（WCAG 对比度 `>= 4.5`）→ 钉死在 Task 2 `test_accent_contrast_switches_fg_for_light_colors`。
5. **左侧栏信息架构与批量无感融合回归**：E2E 自动断言 DOM 中「工作流模板 / 模型与引擎 / 应用设置」的垂直坐标严格小于「历史任务」，且单次选择多文件自动进入批量列表并支持下钻单任务与多选批量导出 → 钉死在 Task 5 `e2e_sidebar_layout_and_batch_drilldown`。

---

## File Structure

- Modify: `Cargo.toml` — 追加 `src-tauri`
- Create: `src-tauri/{Cargo.toml,tauri.conf.json,build.rs,capabilities/default.json}`
- Create: `src-tauri/src/{lib,main,state,events}.rs` & `src-tauri/src/commands/{mod,tasks,proofread,config,assets}.rs`
- Create: `package.json`, `vite.config.ts`, `tsconfig.json`, `vitest.config.ts`, `tailwind.config.ts`
- Create: `src/bindings.ts` — `tauri-specta` 自动生成
- Create: `src/api/client.ts` & `src/mocks/tauriMock.ts` — 统一 IPC 适配与离线状态机替身
- Create: `src/styles/theme.css` — 原生清透风 CSS 变量体系（深浅色 + `--accent`/`--accent-soft`/`--accent-fg`）
- Create: `src/locales/{zh-CN,zh-TW,en-US,ja-JP}.json` — 多语言词典（覆盖全部界面文案、内置预设名与 Rust 错误码映射）
- Create: `src/composables/{useTheme,useI18n}.ts`
- Create: `src/stores/{useAppStore,useConfigStore,useTaskStore}.ts`
- Create: `src/App.vue` & `src/components/{SidebarNav,PipelineStepList,ProofreadTable,StylePreviewPanel,CostSummaryPopover}.vue`
- Create: `src/views/{NewTaskView,BatchView,TaskDetailView,WorkflowPresetsView,ModelsEnginesView,SettingsView}.vue`
- Create: `src/__tests__/{theme.spec,i18n.spec,stores.spec,gate_components.spec}.ts`
- Create: `e2e/{playwright.config.ts,gates.spec.ts}`
- Modify: `scripts/verify.ps1` & `scripts/verify.sh` — 接入 `-Phase 3` 门禁检查

---

### Task 1: Tauri 2 薄壳、`tauri-specta` 契约导出与系统托盘休眠保活

**Files:**
- Modify: `Cargo.toml`
- Create: `src-tauri/Cargo.toml`
- Create: `src-tauri/tauri.conf.json`
- Create: `src-tauri/capabilities/default.json`
- Create: `src-tauri/src/lib.rs`
- Create: `src-tauri/src/main.rs`
- Create: `src-tauri/src/state.rs`
- Create: `src-tauri/src/events.rs`
- Create: `src-tauri/src/commands/{mod,tasks,proofread,config,assets}.rs`
- Create: `src/bindings.ts`

**Interfaces:**
- Consumes: `mini-sub-core` 全部公开类型、`AppDatabase`, `TaskCacheStore`, `JobScheduler`, `ResumableDownloader`, `cost::estimator`
- Produces（经 `tauri-specta` 自动生成至 `src/bindings.ts`）:
  - Commands: `probe_files`, `estimate_task_cost`, `create_tasks`, `list_history`, `get_task_detail`, `get_step_detail`, `update_task_snapshot`, `pause_task`, `rerun_from_step`, `get_proofread`, `save_proofread`, `extract_preview_frame`, `render_precise_preview`, `export_subtitles`, `queue_export_jobs`, `list_workflow_presets`, `save_workflow_preset`, `delete_workflow_preset`, `list_style_templates`, `save_style_template`, `list_providers`, `save_provider`, `test_provider_connection`, `get_engine_status`, `download_asset`, `import_local_asset`, `list_system_fonts`, `get_settings`, `save_settings`, `get_cache_stats`, `clear_cache`
  - Events: `TaskProgressEvent`, `NodeStatusEvent`, `CostUpdatedEvent`, `ExportProgressEvent`, `DownloadProgressEvent`

- [ ] **Step 1: Write failing binding-generation & command smoke test in `src-tauri/src/lib.rs`**

```rust
#[test]
fn export_typescript_bindings_succeeds_without_drift() {
    let generated = build_specta_builder().export_str(specta_typescript::Typescript::default()).unwrap();
    assert!(generated.contains("export const commands"));
    assert!(generated.contains("rerunFromStep"));
    assert!(generated.contains("estimateTaskCost"));
}
```

- [ ] **Step 2: Run test to verify failure**
  Run: `cargo test -p mini-sub-tran-app export_typescript_bindings`
  Expected: FAIL.

- [ ] **Step 3: Implement `src-tauri` thin shell, commands, events, Asset protocol, and tray sleep/wake**
  关闭主窗口时检查 `JobScheduler::has_active_jobs()`：有活动任务且用户开启托盘保活时销毁主 WebView 窗口仅保活 Rust 进程与托盘图标，点击托盘重建主窗口。`tauri.conf.json` 严禁将 `ffmpeg`/`whisper-cli` 加入 `externalBin`。

- [ ] **Step 4: Export `src/bindings.ts` and verify Rust build & `G3-1` drift test**
  Run: `cargo test -p mini-sub-tran-app`
  Expected: PASS，且 `src/bindings.ts` 生成成功。

- [ ] **Step 5: Commit**
  Commit: `git add Cargo.toml src-tauri src/bindings.ts && git commit -m "feat(tauri): add thin Tauri 2 shell, specta bindings, and tray sleep"`

---

### Task 2: Vue 3 工程脚手架、原生清透主题引擎（可调主题色）、i18n 与 Tauri Mock 适配层

**Files:**
- Create: `package.json`, `vite.config.ts`, `tsconfig.json`, `vitest.config.ts`, `tailwind.config.ts`, `index.html`
- Create: `src/main.ts`, `src/styles/theme.css`
- Create: `src/api/client.ts`, `src/mocks/tauriMock.ts`
- Create: `src/locales/{zh-CN,zh-TW,en-US,ja-JP}.json`
- Create: `src/composables/useTheme.ts`, `src/composables/useI18n.ts`
- Create: `src/stores/{useAppStore,useConfigStore,useTaskStore}.ts`
- Create: `src/__tests__/theme.spec.ts`, `src/__tests__/i18n.spec.ts`, `src/__tests__/stores.spec.ts`

**Interfaces:**
- Consumes: `src/bindings.ts`
- Produces:
  - `apiClient`（运行时走 Tauri invoke/listen；`VITE_MOCK_TAURI=1` 或测试环境下走 `createMockApiClient()`）
  - `ACCENT_PRESETS`（6 色：系统蓝 `#007AFF`、靛紫 `#5856D6`、翠绿 `#34C759`、琥珀橙 `#FF9500`、玫瑰红 `#FF2D55`、石墨灰 `#636366`）
  - `computeAccessibleForeground(hex: string): '#ffffff' | '#111827'`（WCAG 2.1 相对亮度计算）
  - `useTheme().applyTheme(mode, accentHex)`
  - `useI18n()`（支持 `system` 自动探测操作系统语言并回退 `en-US`、`zh-CN` / `zh-TW` / `en-US` / `ja-JP` 实时无刷新切换、插值占位符与 `translateCoreError(err)` 统一错误码映射）

- [ ] **Step 1: Write failing Vitest tests in `src/__tests__/theme.spec.ts`, `i18n.spec.ts` & `stores.spec.ts`**

```ts
it('switches accent foreground to dark for bright custom colors (WCAG >= 4.5)', () => {
  expect(computeAccessibleForeground('#007AFF')).toBe('#ffffff');
  expect(computeAccessibleForeground('#FACC15')).toBe('#111827');
  expect(computeAccessibleForeground('#E5E7EB')).toBe('#111827');
});

it('all UI locale packs share identical keys, non-empty values, and matching placeholders', () => {
  // Compare flattened keys & {param} placeholders across zh-CN, zh-TW, en-US, ja-JP -> exact 100% parity
  // Also assert every CoreError code has a mapped translation key
});

it('switches active task without retaining previous task cues in store', async () => {
  const store = useTaskStore();
  await store.selectTask('task-1');
  await store.selectTask('task-2');
  expect(store.activeProofreadDoc?.taskId).toBe('task-2');
});
```

- [ ] **Step 2: Install frontend dependencies & run Vitest to verify failure**
  Run: `pnpm.cmd install`（Windows 沙箱外按规则执行安装），再在沙箱内运行 `pnpm.cmd test:unit`
  Expected: FAIL（模块未实现）。

- [ ] **Step 3: Implement theme CSS, `useTheme`, `useI18n`, `apiClient`, `tauriMock`, and Pinia stores**
  `useTaskStore` 用 `shallowRef` 存放当前打开任务的 `SubtitleDocument`，切换任务即刻覆盖释放旧引用。

- [ ] **Step 4: Run tests to verify pass & commit**
  Run: `pnpm.cmd typecheck && pnpm.cmd test:unit`
  Expected: PASS.
  Commit: `git add package.json pnpm-lock.yaml vite.config.ts tsconfig.json vitest.config.ts tailwind.config.ts index.html src && git commit -m "feat(ui): scaffold Vue 3 app, Native Clarity theme with accent contrast, and Tauri mock"`

---

### Task 3: 左右栏外壳、新建任务态（实时费用明细）、批量列表与全部配置页

**Files:**
- Create: `src/App.vue`
- Create: `src/components/SidebarNav.vue`
- Create: `src/components/CostSummaryPopover.vue`
- Create: `src/views/NewTaskView.vue`
- Create: `src/views/BatchView.vue`
- Create: `src/views/WorkflowPresetsView.vue`
- Create: `src/views/ModelsEnginesView.vue`
- Create: `src/views/SettingsView.vue`
- Create: `src/__tests__/gate_components.spec.ts`

**Interfaces:**
- Consumes: `useAppStore`, `useConfigStore`, `useTaskStore`, `apiClient`
- Produces:
  - `SidebarNav.vue`（data-testid 明确标识 `nav-config-section` 位于 `nav-history-section` 之上）
  - `NewTaskView.vue`（拖入 1 个或 N 个文件自动融合；目标语言自动预填「应用设置」中的默认目标语言并支持本次覆盖——含常用主要语种下拉与自定义输入；实时联动调用 `estimate_task_cost` 更新分步骤/整体费用）
  - `BatchView.vue`（多选已达 `awaiting_review` 的任务 → 一键弹出样式模板+导出方式并调用 `queue_export_jobs`）
  - `ModelsEnginesView.vue`（含模型常规输入/缓存命中输入/输出单价、ASR 时长单价、纯文本 ASR 测试报错反馈、国内镜像/代理设置与本地导入）
  - `SettingsView.vue`（界面语言、**默认目标语言（简中/繁中/英/日/韩/法/德/西 + 自定义语言）**、深浅色切换、6 个主题色预设圆点 + 自定义取色器、默认导出目录、缓存统计与一键清理）

- [ ] **Step 1: Write failing component gate tests in `src/__tests__/gate_components.spec.ts`**
  断言：
  1. `SidebarNav` 渲染顺序：`[data-testid="nav-config-section"]` 在 DOM 中严格先于 `[data-testid="nav-history-section"]`；
  2. `NewTaskView` 勾选关闭“文本纠错”节点后，触发重新估算且总预估费用随之下降；
  3. `ModelsEnginesView` 对返回 `UnsupportedAsrNoTimestamps` 的端点显示明确“不支持无时间戳接口”提示并禁止保存；
  4. `BatchView` 多选 2 个已完成任务并提交批量硬字幕导出，触发 `queueExportJobs` 且参数包含所选 `styleTemplateId` 与 `HardSubMp4`。

- [ ] **Step 2: Run component tests to verify failure**
  Run: `pnpm.cmd test:unit src/__tests__/gate_components.spec.ts`
  Expected: FAIL.

- [ ] **Step 3: Implement `App.vue`, `SidebarNav.vue`, `CostSummaryPopover.vue`, and the 5 views**

- [ ] **Step 4: Run tests to verify pass & commit**
  Run: `pnpm.cmd typecheck && pnpm.cmd test:unit`
  Expected: PASS.
  Commit: `git add src && git commit -m "feat(ui): implement sidebar shell, new/batch task views, cost breakdown, and settings"`

---

### Task 4: 单任务详情三视图（处理流程+节点详情/重跑、万条虚拟校对表、样式模板与视频帧实时预览）

**Files:**
- Create: `src/views/TaskDetailView.vue`
- Create: `src/components/PipelineStepList.vue`
- Create: `src/components/ProofreadTable.vue`
- Create: `src/components/StylePreviewPanel.vue`
- Modify: `src/__tests__/gate_components.spec.ts`

**Interfaces:**
- Consumes: `useTaskStore`, `useConfigStore`, `apiClient`, `@tanstack/vue-virtual`
- Produces:
  - `PipelineStepList.vue`：顶部展示整体费用 + 总 Token + 综合缓存命中率；每张卡片展示预估/实际费用与 Token 摘要；点击已执行/失败节点展开只读详情（含 LLM 输入 vs 输出对比、缓存命中与思考 Token 明细、脱敏错误日志）；暂停/完成态支持编辑/开关/排序/增删节点及「从此步重跑」（若存在手工校对改动则先弹确认框）
  - `ProofreadTable.vue`：`shallowRef` + `@tanstack/vue-virtual` 双栏编辑（搜索、行内改字、改起止时间、合并相邻行、删行）
  - `StylePreviewPanel.vue`：套用/另存样式模板、实时滑块叠加预览在 FFmpeg 抽帧图上、切换任意预览句、「用引擎精准预览」调用 `render_precise_preview`、导出 `.srt`/`.ass` 与软/硬字幕合成

- [ ] **Step 1: Add failing component gate tests (`g3_3_proofread_virtual_scroll_bounds_dom_for_10k_cues` & step detail/rerun guard tests)**

```ts
it('g3_3_proofread_virtual_scroll_bounds_dom_for_10k_cues', async () => {
  const cues = Array.from({ length: 10_000 }, (_, i) => ({
    id: i + 1, start_ms: i * 1000, end_ms: i * 1000 + 800,
    source_text: `Line ${i}`, target_text: `第 ${i} 句`, words: null,
  }));
  const wrapper = mount(ProofreadTable, { props: { cues } });
  await nextTick();
  expect(wrapper.findAll('[data-testid="cue-row"]').length).toBeLessThan(80);
});
```

- [ ] **Step 2: Run tests to verify failure**
  Run: `pnpm.cmd test:unit src/__tests__/gate_components.spec.ts`
  Expected: FAIL.

- [ ] **Step 3: Implement `TaskDetailView.vue`, `PipelineStepList.vue`, `ProofreadTable.vue`, and `StylePreviewPanel.vue`**

- [ ] **Step 4: Run tests to verify pass & commit**
  Run: `pnpm.cmd typecheck && pnpm.cmd test:unit`
  Expected: PASS.
  Commit: `git add src && git commit -m "feat(ui): add pipeline step details/rerun, virtualized proofread table, and live frame style preview"`

---

### Task 5: Playwright 无头 E2E 门槛套件与 Phase 3 一键验证接入

**Files:**
- Create: `e2e/playwright.config.ts`
- Create: `e2e/gates.spec.ts`
- Modify: `scripts/verify.ps1`
- Modify: `scripts/verify.sh`

**Interfaces:**
- Consumes: `pnpm.cmd dev`（`VITE_MOCK_TAURI=1`，由 Playwright `webServer` 同命令拉起并自动回收）
- Produces: 5 条真实浏览器 E2E 门槛用例：
  1. `e2e_sidebar_layout_and_theme_accent`：校验配置区视觉 `boundingBox().y` 严格小于历史任务区；在应用设置切换深/浅色、自定义浅黄主题色与**实时切换界面语言（`zh-CN` → `en-US` → `ja-JP`）**，断言根 CSS 变量 `--accent` 更新、主按钮文字颜色切为深色，且侧栏/按钮文案即时切换且无残留原始 i18n key；
  2. `e2e_single_video_pipeline_cost_and_step_detail`：上传单个视频 → 检查新建页分步骤预计费用展示 → 启动跑完 → 展开 LLM 节点查看只读输入/输出对比、Token 与缓存命中率；
  3. `e2e_rerun_warns_before_overwriting_proofread`：在校对页改字 → 切回处理流程点第 5 步重跑 → 断言弹出覆盖确认框 → 点取消保留修改 → 再次点确认完成级联重跑；
  4. `e2e_style_frame_preview_and_export`：进入样式步骤 → 切换预设与拖动字号滑块 → 断言预览区字幕实时变大且可切换句帧并触发导出/烧录；
  5. `e2e_batch_upload_drilldown_and_batch_export`：一次上传 3 个视频 → 进入批量列表 → 点击第 2 项下钻单任务 → 返回批量列表多选并一键批量套用样式导出。

- [ ] **Step 1: Write Playwright config (`webServer` with `VITE_MOCK_TAURI=1`) and `e2e/gates.spec.ts`**

- [ ] **Step 2: Run Playwright E2E gates to verify all 5 pass**
  Run: `pnpm.cmd test:e2e`
  Expected: 5/5 PASSED in headless Chromium（无残留服务进程）。

- [ ] **Step 3: Wire Phase 3 checks into `scripts/verify.ps1` & `scripts/verify.sh` and run full Phase 3 Gate**
  Phase 3 门禁依次执行：Phase 2 门禁 → `G3-1` `tauri-specta` 零漂移检查 → `pnpm.cmd typecheck` → `pnpm.cmd test:unit` → `pnpm.cmd test:e2e` → `pnpm.cmd build`。
  Run: `pwsh scripts/verify.ps1 -Phase 3`
  Expected: EXIT 0，全绿！

- [ ] **Step 4: Commit**
  Commit: `git add -A && git commit -m "test(e2e): add Playwright gate suite and wire Phase 3 verification"`
