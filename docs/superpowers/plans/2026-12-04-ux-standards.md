# mini-sub-tran UX 规范落地与门禁实施计划 (Implementation Plan)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 在 `mini-sub-tran` 现行 `native` UI 设计系统基础上，落地 [ux-design-system.md](file:///d:/workspace/mini-sub-tran/docs/ux-design-system.md) 与全量 `UX-G1 ~ UX-G6` 自动化门禁，关闭全部 11 项 UX 缺口（`UX-01 ~ UX-11`）。

**Architecture:** 沿用「前端规范增量 + 最小只读 Rust/Tauri 契约扩展 + Playwright/Vitest 自动化门禁」路线：Wave 1 完成 Token 增量、文件名中间截断、窄窗防溢出与弹窗无障碍；Wave 2 通过 `evaluate_proofread_quality` IPC 接入 `quality.rs` 告警与 `ProofreadTable` 零动画快捷键工作流；Wave 3 落地三段式错误文案、引擎压缩包/权限引导与 GPU 回退非阻断 Toast；Wave 4 接入 `@axe-core/playwright` 并补全全部 P0 E2E 门禁。

**Tech Stack:** Rust (`mini-sub-core`, `tauri`, `tauri-specta`), Vue 3, TypeScript, Tailwind CSS 3.4, `@tanstack/vue-virtual`, Vitest, Playwright, `@axe-core/playwright`.

**Spec:** [2026-12-04-ux-standards-design.md](file:///d:/workspace/mini-sub-tran/docs/superpowers/specs/2026-12-04-ux-standards-design.md)  
**Remediation Plan:** [ux-remediation-plan.md](file:///d:/workspace/mini-sub-tran/docs/ux-remediation-plan.md)

---

## Global Constraints

- **独立 Worktree 开发**：所有源码修改必须在独立 Worktree（`.worktrees/feat-ux-standards`）特性分支上执行，严禁直接修改 `main`。
- **后端增量红线**：`crates/core` 零 Tauri 依赖（`G1-1`）；`NodeRunRecord` / `AsrOutput` 新增 `gpu_fallback_to_cpu: bool` 必须带 `#[serde(default)]`；`evaluate_proofread_quality` 严格只读不落盘；`src/bindings.ts` 与 Rust 契约通过 `cargo test -p mini-sub-tran-app` 校验。
- **既有契约红线**：100% 保持 `ACCENT_PRESETS` 6 色与 `--accent` 原值、侧栏顺序与独立 View `mount()`、`style-template-select` & 5 导出按钮 & `task-cost-header`、`TargetLanguageSelector` `__custom__` 行为、`SettingsView` 并发保存锁、`UI-Q1 ~ UI-Q11` 门禁以及主安装包 `<= 25 MB`。

## Review Focus

1. `ProofreadTable.vue` 在虚拟滚动行复用与过滤切换时，`cue-row` 及其内部 `<input>/<textarea>` 必须保持 `transitionDuration === '0s'`，且 IME 组合输入（中文/日文输入法回车选词）不得误触发 `Enter` 跳行。
2. `TaskDetailView.vue` 在 `1024×680` × 4 套 UI 语言（`zh-CN / zh-TW / en-US / ja-JP`）下，顶栏不得换行（`<= 56px`）且主容器 `scrollWidth <= clientWidth`。
3. `evaluate_proofread_quality` 与 `ProofreadTable` 本地防抖刷新在任务切换快速操作时不得发生竞态覆盖（需校验 `taskId` / 请求序号）。
4. `NodeRunRecord` 新增 `gpu_fallback_to_cpu` 后，旧版 SQLite/JSON 测试夹具反序列化不得报错。

---

## Tasks (Wave 1 ~ Wave 4)

### Wave 1：Token 增量、文件名中间截断、窄窗防溢出与弹窗无障碍
- [x] **Task 1.1**: 在 `src/styles/theme.css` 与 `tailwind.config.ts` 增量补齐 `--color-success/warning/danger/info`、`--dur-instant/fast/normal`、`--ease-out-expo`，运行 `pnpm.cmd check:ui` 与 `pnpm.cmd test:unit src/__tests__/theme.spec.ts` 验证通过。
- [x] **Task 1.2**: 在 `src/utils/format.ts` 新增 `truncateMiddleFilename()`（附单测），更新 `WorkspaceHeader.vue`（`:title` 完整提示）、`SidebarNav.vue`（`w-[212px] xl:w-[236px]`）与 `TaskDetailView.vue`（窄窗隐藏次要徽章），确保 `1024×680` 零溢出。
- [x] **Task 1.3**: 为 `TaskDetailView.vue`、`PipelineStepList.vue`、`BatchView.vue` 的弹窗补充 `Escape` 关闭与 `aria-labelledby`。

### Wave 2：后端质量评估增量 + `ProofreadTable` 零过渡 / 告警 / 过滤 / 快捷键
- [x] **Task 2.1**: 在 `src-tauri/src/commands/proofread.rs` 与 `src-tauri/src/lib.rs` 注册只读命令 `evaluate_proofread_quality`，同步更新 `src/bindings.ts`、`src/api/client.ts` 与 `src/mocks/tauriMock.ts`，运行 `cargo test -p mini-sub-tran-app`。
- [x] **Task 2.2**: 在 `src/components/ProofreadTable.vue` 移除行内 `<input>/<textarea>` CSS transition、正文升至 `14px`（`ROW_HEIGHT = 68`）、接入质量告警（3px 左侧色条 + 原因标签）、新增 `全部 / 仅看需关注 (N)` 分段过滤，并实现 `Cmd/Ctrl+S`、`Cmd/Ctrl+F`、`Alt+Up/Down`、`Enter`/`Tab`（避让 IME `isComposing`）。补充 `gate_components.spec.ts` 单测并运行 `pnpm.cmd test:unit`。

### Wave 3：三段式错误文案、错误横幅、引擎引导与 GPU 回退提示
- [x] **Task 3.1**: 升级 4 套语言包 `errors.*` 为三段式文案，重构 `App.vue` 全局错误横幅（取消 `truncate`、支持快捷跳转修复页），改造 `NewTaskView.vue` 批量拖入单文件隔离容错。运行 `pnpm.cmd test:unit src/__tests__/i18n.spec.ts`。
- [x] **Task 3.2**: 在 `ModelsEnginesView.vue` 增加下载按钮下方压缩包解压导入行内引导，以及非 Windows 权限/隔离失败时一键复制 `chmod +x` / `xattr -cr` 修复命令。
- [x] **Task 3.3**: 在 `crates/core/src/asr/{trait_def,local,cloud}.rs`、`crates/core/src/models/task.rs`、`crates/core/src/pipeline/runner.rs` 与 `src/bindings.ts` 透传 `#[serde(default)] gpu_fallback_to_cpu: bool`，并在 `useAppStore.ts` / `App.vue` 弹出非阻断 `ToastBanner`。运行 `cargo test -p mini-sub-core` 与 `cargo test -p mini-sub-tran-app`。

### Wave 4：自动化 UX 门禁全量落地与回归验证
- [x] **Task 4.1**: `pnpm.cmd add -D @axe-core/playwright`（仅 `devDependencies`），补齐 `theme.spec.ts` 与 `gate_components.spec.ts` 回归单测。
- [x] **Task 4.2**: 新增 `e2e/ux-gates.spec.ts`（并扩展 `e2e/gates.spec.ts`）覆盖 `UX-G1-2`、`UX-G1-3`（Axe `wcag22aa`）、`UX-G2-1`（万条真实 DOM `< 80` & 行内 `0s`）、`UX-G2-2`（预览 `0s`）、`UX-G3-1`（`reducedMotion <= 1ms`）、`UX-G5-1`（告警计数一致）、`UX-G6-1`（`1024×680` × 4 语种零溢出 + 顶栏 `<= 56px`）。
- [x] **Task 4.3**: 全量执行 `pnpm.cmd check:ui`、`pnpm.cmd check:workflow`、`pnpm.cmd typecheck`、`pnpm.cmd test:unit`、`pnpm.cmd test:e2e`、`cargo test -p mini-sub-core`、`cargo test -p mini-sub-tran-app` 验证全部通过。
