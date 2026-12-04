# mini-sub-tran UX 规范与交互升级设计规格（Design Spec）

> **日期**：2026-12-04  
> **状态**：已定稿（待实施 Wave 1–4）  
> **参考依据**：
> - UX 设计规范与审计：[ux-design-system.md](file:///d:/workspace/mini-sub-tran/docs/ux-design-system.md)
> - UX 整改实施方案：[ux-remediation-plan.md](file:///d:/workspace/mini-sub-tran/docs/ux-remediation-plan.md)
> - UI 视觉基准：[ui-design-system.md](file:///d:/workspace/mini-sub-tran/docs/ui-design-system.md)
> - 外部参考输入：[mini_sub_tran_ux_agent.md](file:///d:/downloads/mini_sub_tran_ux_agent.md)

---

## 1. 背景与意图（Intent & Why）

PR #1（`feat/ui-redesign`）已完成 `mini-sub-tran` 视觉重塑与 `G3-UI` / `G3-WF` 静态门禁落地，但对照 [mini_sub_tran_ux_agent.md](file:///d:/downloads/mini_sub_tran_ux_agent.md) 与 `main@fd86f30` 全栈源码审计后，交互效率、窄窗兼容与自动化 UX 门禁仍存在 **11 项系统性缺口（`UX-01 ~ UX-11`）**：
- `crates/core/src/subtitle/quality.rs` 已具备多语种字幕质量评估能力，但未暴露给前端，`ProofreadTable.vue` 缺少告警标识、过滤、效率快捷键，且虚拟滚动行内子控件仍绑定了 CSS transition；
- `1024×680` 四语种窄窗下 `TaskDetailView` 顶栏存在挤压风险，超长文件名尾部截断丢失扩展名；
- 缺少 `@axe-core/playwright` (`wcag22aa`) 扫描及万条字幕真实 DOM `< 80`、预览 `0s`、`reducedMotion <= 1ms` 等 E2E 运行时门禁；
- 外部引擎压缩包下载缺行内解压引导与非 Windows 权限修复命令，本地 Whisper GPU 回退 CPU 静默发生，全局错误横幅被 `truncate` 单行截断。

---

## 2. 目标、非目标与反目标

### 2.1 目标（Goals）
1. **确立 `docs/ux-design-system.md` 为交互与体验权威规范**：合理融合参考文档精华与现行 Apple `native` 设计系统，不推翻已有视觉 Token 与测试契约。
2. **补齐双栏校对核心生产力**：通过只读 IPC `evaluate_proofread_quality` 接入 Rust `quality.rs` 单源评估，落地 `3px` 左侧告警色条、`全部 / 仅看需关注 (N)` 分段过滤、IME 安全快捷键，并彻底消除虚拟滚动行内过渡动画。
3. **窄窗与跨平台异常态闭环**：确保 `1024×680` × 4 语种零横向溢出与 `48px` 单行顶栏，落地三段式错误文案、错误横幅换行与快捷修复按钮、压缩包引导/权限修复命令及 GPU 回退 CPU 非阻断 Toast。
4. **自动化 UX 门禁（`UX-G1 ~ UX-G6`）**：接入 `@axe-core/playwright` 与 `e2e/ux-gates.spec.ts`，全部 P0 门槛可由 CI 自动校验。

### 2.2 非目标（Non-Goals）
- 不推翻现有 `native` 配色体系（不重命名为 `--bg-canvas` / `#2563EB` / `#121316`）。
- 不将 5 个直接执行型的导出按钮改造为分段控件。
- 不将费用弹层强行塞入窄窗顶栏，不引入任何重型前端 UI 库或本地字体/音频资源（主安装包保持 `<= 25 MB`）。

### 2.3 反目标（Anti-Goals）
- **绝不**在 `crates/core` 引入 Tauri 依赖（严格遵守 `G1-1`）。
- **绝不**破坏 `NodeRunRecord` / `AsrOutput` 历史数据反序列化兼容性（新增字段必须 `#[serde(default)]`）。
- **绝不**在虚拟滚动行内绑定 CSS transition 或在预览叠加文字上启用过渡延迟。
- **绝不**破坏 `docs/ui-remediation-plan.md` 中锁定的 5 条既有前端测试契约。

---

## 3. 架构决策与后端增量边界

1. **只读质量评估 IPC**：在 `src-tauri/src/commands/proofread.rs` 新增 `evaluate_proofread_quality(task_id, doc)`，直接复用 `mini_sub_core::evaluate_subtitle_quality` 并经 `tauri-specta` 导出 `src/bindings.ts`，禁止在前端重复实现与后端分叉的硬门禁判定逻辑（`src/mocks/tauriMock.ts` 仅在浏览器 Mock 模式下提供等效对齐实现）。
2. **GPU 回退 CPU 信号透传**：在 `AsrOutput` 与 `NodeRunRecord` 增加 `#[serde(default)] pub gpu_fallback_to_cpu: bool`，由 `LocalWhisperEngine` 在 `auto` 模式 GPU 失败并成功回退 CPU 时置位，经 `PipelineRunner` 与 `NodeStatusEvent` 推送前端触发非阻断 `ToastBanner`。
3. **字号与顶栏策略**：保持 `3+1` 字号阶梯（`16 / 14 / 13 / 12px`），校对正文升至 `14px`；保持 `48px` `WorkspaceHeader`（`<= 56px`）与 `truncateMiddleFilename()`。

---

## 4. 验收门禁

完成后须全量通过：`pnpm.cmd check:ui`、`pnpm.cmd check:workflow`、`pnpm.cmd typecheck`、`pnpm.cmd test:unit`、`pnpm.cmd test:e2e`（含 `UX-G1 ~ UX-G6`）、`cargo test -p mini-sub-core`、`cargo test -p mini-sub-tran-app`。
