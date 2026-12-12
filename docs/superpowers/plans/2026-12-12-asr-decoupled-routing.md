# mini-sub-tran ASR 两层解耦架构与本地模型管理最终实施方案（Agent Handoff Plan）

> **设计规范**：[2026-12-12-asr-decoupled-routing-design.md](../specs/2026-12-12-asr-decoupled-routing-design.md)  
> **基准提交**：`main@337bff0`  
> **工作区 / 分支**：`D:/workspace/mini-sub-tran/.worktrees/feat-asr-decoupled-routing` / `feat/asr-decoupled-routing`  
> **开发模式**：`L3`（TDD 小步推进：RED → GREEN → REFACTOR → 分阶段门禁）

---

## 0. 执行 Agent 交接须知（Handoff Quickstart）

1. **所有读写与命令均在独立 Worktree 内执行**：`D:/workspace/mini-sub-tran/.worktrees/feat-asr-decoupled-routing`（严禁修改 `main`）。
2. **Windows 命令规范**：统一使用 `pnpm.cmd`，PowerShell 5.1 不支持 `&&`（使用 `;`）。
3. **已确认的两项产品决策**：
   - 云端代理统一沿用全局共享 `AppSettings.proxy_url` 输入框（`CloudAsrEditorModal` 与 Wizard 云端分支一致）。
   - 向导 Step 3（`asr`）底部 `wizard-next-btn` **仅在必选 ASR 配置完成（`readiness.asr.status === 'ready'`）后解锁**；添加首个有效模型自动绑定兜底；右上角 `wizard-skip-btn` 始终可用。
4. **环境提示**：添加 `sysinfo = { version = "0.33", default-features = false, features = ["system"] }` 后首次构建可能需要联网拉取 `sysinfo` / `windows v0.57.0` / `ntapi`（若沙箱禁网则单独执行一次 `cargo fetch`）。
5. **零漂移铁律**：每次改动 `#[specta::specta]` 命令/事件/结构体后立即运行：
   ```powershell
   $env:UPDATE_BINDINGS="1"; cargo test -p mini-sub-tran-app export_typescript_bindings
   ```

### 阶段 Checkpoint 总览
- [ ] **Phase 1**：`crates/core` 数据模型、GGML 48B 解析、轻量硬件探测、`manifest.json` v2、下载器校验扩展、一次性迁移与 SQLite `user_version 2 -> 3`
- [ ] **Phase 2**：`crates/fake-whisper -dl` + `crates/core` Pre-LID、三层路由、Runner 防死锁与实际计费修复、作用域化缓存哈希与估算器
- [ ] **Phase 3**：`src-tauri` IPC 命令、`AppState` 缓存、`tauri-specta` 零漂移导出、`client.ts` 与 `tauriMock.ts`
- [ ] **Phase 4**：`readiness.ts`、`useConfigStore.ts`、`AsrConfigModule.vue`、5 个动效合规模态弹窗、`NodeParamsForm.vue`、`NewTaskView.vue`、`PipelineStepList.vue`、`OnboardingWizard.vue` 与 4 语种 i18n
- [ ] **Phase 5**：既有单测/E2E 迁移、新增 `e2e/asr-routing.spec.ts`、全量门禁 `scripts/verify.ps1 -Phase all` + `check-dev-workflow.mjs --tier=L3 --require-worktree`

---

## Phase 1：`crates/core` 基础模型、GGML、硬件探测、清单与迁移

### Task 1.1：依赖与数据模型
- **Edit** `crates/core/Cargo.toml`：新增 `sysinfo = { version = "0.33", default-features = false, features = ["system"] }`。
- **Edit** `crates/core/src/models/provider.rs`：
  - 新增 `LocalModelSource`、`WhisperModelArch`、`ConfiguredLocalModel`、`AsrLanguageRoute`（全部派生 `specta::Type`）。
  - `AppSettings` 增量字段（全部 `#[serde(default)]`）：`asr_routing_migrated`、`whisper_cli_download_dir`、`model_download_dir`、`dedicated_probe_model_path`、`configured_local_models`、`asr_fallback_model_ref`、`asr_auto_pre_detect`（默认 `true`）、`asr_language_routes`。
- **Edit** `crates/core/src/models/task.rs`：
  - 新增 `PreLidSample`、`AsrRouteDecision`、`AsrRouteTrace`。
  - `NodeRunRecord` 增量字段：`#[serde(default)] pub asr_trace: Option<AsrRouteTrace>`。
- **Edit** `crates/core/src/models/mod.rs`：重新导出全部新类型。
- **已知必改调用点**（补齐 `asr_trace: None`）：
  - `crates/core/src/pipeline/runner.rs`（全部 `NodeRunRecord { ... }` 字面量：音频提取、ASR、LLM、失败、running、skipped 及单测夹具，共 10 处）。
  - `crates/core/src/storage/db.rs`（`row_to_node_run_record` 及单测 `nr1`/`nr2`/`make_run` 共 4 处）。
  - `crates/core/tests/live_e2e.rs`（共 2 处）。

### Task 1.2：GGML 48 字节头部解析器
- **Create** `crates/core/src/asr/ggml.rs`：
  - `GgmlHeaderInfo { magic, n_vocab, ftype, arch, quantization, size_bytes }`（`specta::Type`）。
  - `inspect_ggml_header(path: &Path) -> CoreResult<GgmlHeaderInfo>`：LE 校验 `0x67676d6c`、`n_vocab`（`51864` → `EnglishOnly`，`>= 51865` → `Multilingual`）、`ftype` 映射（`0/1/2/3/7/8/9/10..14` + 文件名回退）。
  - `infer_official_tier(file_name: &str) -> Option<String>`：严格白名单仅匹配 `ggml-(base|small|medium|large-v3-turbo|large-v3)[.en][-qX_Y].bin`（社区微调如 `kotoba`/`belle` 必返回 `None`）。
- **Edit** `crates/core/src/asr/mod.rs`：导出 `pub mod ggml;` 与关键符号。

### Task 1.3：SQLite `user_version 2 -> 3` 与一次性迁移
- **Edit** `crates/core/src/storage/db.rs`：
  - `CREATE TABLE IF NOT EXISTS node_runs` 增加 `asr_trace_json TEXT`。
  - `init_schema_and_seed` 中幂等执行 `user_version 2 -> 3`（先查 `PRAGMA table_info(node_runs)`，缺列再 `ALTER TABLE`）。
  - `upsert_node_run` / `list_node_runs` / `row_to_node_run_record` 同步读写 `asr_trace_json`。
  - 新增 `migrate_legacy_asr_settings_if_needed(settings: &mut AppSettings, assets_dir: &Path) -> bool`：
    - 若 `settings.asr_routing_migrated` 直接返回 `false`；
    - 置 `settings.asr_routing_migrated = true`；
    - 推导旧 `local_asr.model_path`（存在则解析 GGML 头入池 `local-migrated-1`，微调/stub 兜底不崩）；
    - 按旧 `active_asr_mode` 设 `asr_fallback_model_ref`（`"local:<id>"` 或 `"cloud:<active_cloud_asr_id>"`）。
  - **注意**：同步更新 `db.rs` 中已有迁移单测的 `assert_eq!(version, 2)` → `assert_eq!(version, 3)`。

### Task 1.4：轻量本机硬件探测
- **Create** `crates/core/src/system/mod.rs` & `crates/core/src/system/hardware.rs`：
  - `HardwareProfileDto`、`recommend_slot_for_hardware(...)`、`detect_hardware_profile()`。
  - macOS arm64：Metal 统一内存 `total_ram_mb * 0.6`。
  - Windows：`reg query` 无窗口（`CREATE_NO_WINDOW`）读 `DriverDesc` + 64 位 `HardwareInformation.qwMemorySize`（禁用 `wmic`）。
  - Linux：`/sys/class/drm/card*/device/mem_info_vram_total` + `lspci` 回退。
- **Edit** `crates/core/src/lib.rs`：导出 `pub mod system; pub use system::*;`。

### Task 1.5：Manifest v2 静默热更新与下载器无 SHA 校验器
- **Edit** `crates/core/src/downloader/manifest.rs` & `mod.rs`：
  - `AssetEntry` 增量字段（全部 `#[serde(default)]`）：`slot`、`featured`、`recommended`、`quantization`、`params_label`、`min_whisper_cli_version`、`probe_candidate`、`display_titles`、`descriptions`。
  - 新增 `validate_manifest_entries`、`load_effective_manifest`、`refresh_remote_manifest`（24h TTL / 3s 超时 / 镜像代理 / 64 位 hex `sha256` 校验 / 原子写回）、`filter_manifest_for_whisper_version`。
- **Edit** `crates/core/src/downloader/transfer.rs`：
  - 新增 `ResumableDownloader::download_with_validator(url, dest, proxy, cancel, on_progress, validator)`，在 `.part` 文件上执行 `validator`（如 `inspect_ggml_header`），失败即删 `.part`，成功才原子提交。
- **Edit** `assets/manifest.example.json`：为 5 个模型补齐 v2 元数据（`ggml-base-q5_1` 保持 `slot: "fast", featured: true, probe_candidate: true`；`ggml-medium-q5_0` 为 `slot: "balanced", featured: true, recommended: true`；`ggml-large-v3-turbo-q8_0` 为 `slot: "balanced", featured: false`；两个 `large-v3` 为 `slot: "flagship", featured: true`）。
- **Edit** `scripts/verify-manifest.mjs`：增加可选 v2 字段类型/枚举校验。

### Phase 1 单测与验证
- 覆盖：旧 JSON 兼容、一次性迁移与删后不复活、GGML 48B 头 + `infer_official_tier`、硬件推荐矩阵 + Windows QWORD >4GB 解析、SQLite v2→v3 幂等升级 + `asr_trace_json` 往返、Manifest 校验/缓存/版本过滤、`download_with_validator` 提交与回滚。
- 验证命令：
  ```powershell
  cargo fmt --all -- --check
  cargo clippy --workspace --all-targets -- -D warnings
  cargo test -p mini-sub-core --lib
  cargo tree -p mini-sub-core
  node scripts/verify-manifest.mjs assets/manifest.example.json
  ```

---

## Phase 2：`crates/fake-whisper` + `crates/core` Pre-LID、三层路由、Runner、哈希与计费

### Task 2.1：扩展 `fake-whisper` 支持 `-dl`
- **Edit** `crates/fake-whisper/src/main.rs`：识别 `-dl` / `--detect-language`，读取 `FAKE_WHISPER_DL_SEQUENCE`（逗号分隔 `lang:prob`，如 `ja:0.97,ja:0.95,ja:0.96`）并按调用序号向 stderr 输出 `auto-detected language: <lang> (p = <prob>)` 后退出 0（测试可配合 temp 状态文件按次递增）。

### Task 2.2：多点一致性 Pre-LID 模块
- **Create** `crates/core/src/asr/lid.rs`：
  - `PreLidVerdict { Single { lang, avg_prob, samples }, Mixed { langs, samples }, Uncertain { samples } }`。
  - `select_probe_model(settings, assets_dir) -> Option<PathBuf>`：优先复用 `configured_local_models` 中 `official_tier ∈ {"base","small"}` 且 `arch == Multilingual` 且文件存在者；其次 `dedicated_probe_model_path`；**绝不选外部导入未知 `.bin`**。
  - `slice_wav_pcm_windows(wav_path, work_dir)`：复用 `asr/mod.rs` RIFF chunk 遍历定位真实 `data` 偏移，校验 `16kHz / 16-bit / mono PCM`；`< 45s` 中段 1 段，`>= 45s` `15%/50%/80%` 三段各 20s；RMS `-45 dBFS` 静音滑窗（2s 步长，最多 `±10s`）。
  - `run_multi_point_pre_lid(...)`：复用 `LocalWhisperEngine` 的 GPU→CPU 回退与取消机制，解析 stderr 并按规则判决（次要语种 `>= 0.70` → `Mixed`；一致且多点 `>= 0.80` / 单点 `>= 0.85` → `Single`；其余 → `Uncertain`）。
- **Edit** `crates/core/src/asr/mod.rs`：导出 `pub mod lid;` 及可复用的 RIFF chunk 读取辅助函数。

### Task 2.3：三层路由解析器
- **Edit** `crates/core/src/asr/resolve.rs`：
  - 新增 `effective_models_dir(settings, assets_dir)`、`effective_whisper_cli_dir(settings, assets_dir)`、`normalize_route_lang_key(raw: Option<&str>) -> Option<String>`。
  - `resolve_whisper_assets` 尊重自定义 `whisper_cli_download_dir`，**不再靠扫描 `{assets_dir}/models` 隐式复活已删除模型**。
  - `resolve_local_model_override` 优先按 `ConfiguredLocalModel.id` 查找，再回退绝对路径/文件名/词干（搜索 `effective_models_dir`）。
  - 新增 `resolve_asr_for_step(settings, asr_providers, node_override, explicit_source_lang, pre_lid_verdict, assets_dir) -> CoreResult<EffectiveAsrSelection>`：严格执行 `NodeOverride`（硬报错） > `LanguageRoute`（失效安全降级兜底） > `Fallback`，返回 `route_trace: AsrRouteTrace` 与 `effective_language_arg: Option<String>`。

### Task 2.4：作用域化缓存哈希、Runner 防死锁与实际费用修复
- **Edit** `crates/core/src/pipeline/hash.rs`：
  - 保留 5 参 `compute_node_config_hash`（供 `compute_invalidated_from` 纯函数调用）。
  - 新增 `compute_asr_routing_signature(settings, node_override, source_lang) -> Option<String>` 与 `compute_node_config_hash_with_asr_routing(..., asr_routing_sig: Option<&str>)`。
  - 规则：有非 noop 节点覆盖时忽略全局路由变化；显式源语言仅哈希兜底 + 该语种路由条目；`AUTO` 哈希兜底 + `asr_auto_pre_detect` + 全部启用路由条目。
- **Edit** `crates/core/src/pipeline/runner.rs`：
  - `compute_preflight` 与 `run_task_body` 调用带路由签名的哈希函数。
  - `execute_asr_step`：
    1. 若无节点覆盖且 `source_language.is_none()` 且 `asr_auto_pre_detect` 且存在启用语言规则且探针就绪：在**独立作用域** `{ let _lid_permit = acquire_cancellable_permit(&self.local_whisper_sem, cancel).await?; ... }` 内跑 `run_multi_point_pre_lid` 并立即 drop 许可（彻底杜绝单许可自死锁）。
    2. 调用 `resolve_asr_for_step` 决定最终引擎、`effective_language_arg`、`route_trace`。
    3. 按最终选中的 `Local / Cloud` 获取主信号量执行转写。
    4. **修复实际费用核算**：按本次实际命中的 `selection`（本地免费 vs 命中云端提供商 `price_per_minute` + `currency`）构造 `AsrPricingMode` 计算真实 `step_cost`。
    5. 写入 `NodeRunRecord.asr_trace` 与 `log_summary`。

### Task 2.5：估算器联动分语言路由
- **Edit** `crates/core/src/cost/estimator.rs`：
  - `PricingContext` 增量 `asr_fallback_pricing: AsrPricingMode`、`asr_route_pricings: HashMap<String, AsrPricingMode>`、`asr_auto_pre_detect: bool`（由 `from_settings_and_providers` 填充）。
  - `estimate_pre_run_with_context` 根据 `context.source_language` 与路由表估算 ASR 费用（`AUTO` 动态匹配按兜底估算）。

### Phase 2 集成测试与验证
- 在 `crates/core/tests/gate_phase2_pipeline.rs` 新增离线集成测试：
  1. 纯日语 `AUTO`（含片头静音滑窗）→ `Single("ja")` → 命中日语本地路由。
  2. 中英双语交替 `AUTO` → `Mixed(["zh","en"])` → 回退兜底且保持 `-l auto`。
  3. 外部导入未知 `.bin` 绝不被自动选作探针。
  4. 单许可 `local_whisper_sem` 下 Pre-LID + 本地 ASR 不死锁。
  5. 节点覆盖 > 分语言路由 > 兜底；路由失效安全降级并写入 `asr_trace`。
  6. 不同单价云端路由核算实际费用准确；改日语路由不失效英语缓存。
- 验证命令：
  ```powershell
  powershell -ExecutionPolicy Bypass -File scripts/verify.ps1 -Phase 2
  ```

---

## Phase 3：`src-tauri` IPC 命令与 `tauri-specta` 零漂移同步

### Task 3.1：`AppState` 与一次性迁移
- **Edit** `src-tauri/src/state.rs`：
  - `AppState::init` 调用 `migrate_legacy_asr_settings_if_needed(&mut settings, &assets_dir)`，有变动则落盘。
  - 新增 `pub hardware_profile: Arc<tokio::sync::OnceCell<HardwareProfileDto>>`。

### Task 3.2：资产与本地模型管理 IPC
- **Edit** `src-tauri/src/commands/assets.rs`：
  - 收敛 `heal_local_asr` 为**仅修复二进制路径**（尊重 `whisper_cli_download_dir`），**禁止扫描回填 `model_path`**（检查 `state.rs`、`assets.rs`、`config.rs` 全部调用点）。
  - 扩展 `EngineStatusDto`（`local_model_file_exists`、`dedicated_probe_available`、`dedicated_probe_path`、`effective_whisper_cli_dir`、`effective_model_download_dir`、`whisper_cli_version`）。
  - 扩展 `DownloadableAssetDto`（`slot`、`featured`、`params_label`、`min_whisper_cli_version`、`probe_candidate`、`display_titles`、`descriptions`）。
  - 新增命令：`get_hardware_profile`、`refresh_remote_manifest`、`validate_storage_dir`、`update_storage_dir`、`inspect_ggml_model`、`import_local_whisper_model`、`download_custom_whisper_url`、`delete_configured_local_model`、`download_dedicated_probe`、`delete_dedicated_probe`、`reveal_in_file_manager`（白名单校验，不启 `shell:*`）。
  - `download_asset` 下载完 `WhisperModel` 时自动校验 GGML 头并登记到 `configured_local_models`（若尚无兜底则自动设为 `asr_fallback_model_ref`）。

### Task 3.3：云端删除 IPC、估算器参数扩展与绑定同步
- **Edit** `src-tauri/src/commands/config.rs`：新增 `delete_provider(kind: ProviderKind, provider_id: String)`（删 DB、删 Secret、删指纹、清理受影响的 `asr_fallback_model_ref` 与 `asr_language_routes`）。
- **Edit** `src-tauri/src/commands/tasks.rs`：`estimate_task_cost` 增加 `source_language: Option<String>` 传入 `EstimateContext::new(clean_source_lang(source_language), ...)`。
- **Edit** `src-tauri/src/lib.rs`：`build_specta_builder()` 注册全部新命令并在 `export_typescript_bindings_succeeds_without_drift` 断言全部新符号。
- **Regenerate** `src/bindings.ts`：
  ```powershell
  $env:UPDATE_BINDINGS="1"; cargo test -p mini-sub-tran-app export_typescript_bindings
  ```
- **Edit** `src/api/client.ts` & `src/mocks/tauriMock.ts`：同步封装全部新 IPC 与 Mock 情景：
  - 默认（无参数）：`full_ready`（本地兜底 `medium` + 日语本地 `kotoba` + 英语云端 `Groq` + 探针就绪）。
  - 既有：`fresh`、`unready`、`cloud-unverified`、`failed`。
  - 新增：`missing-cli`、`missing-ja-bin`、`unverified-cloud-ja`。

---

## Phase 4：前端组件、5 个动效合规模态弹窗、联动视图与 4 语种 i18n

### Task 4.1：纯函数状态机与 Store
- **Edit** `src/utils/readiness.ts`：
  - 重写 `evaluateReadiness` 的 `asr` 分支，严格只校验 `asr_fallback_model_ref`。
  - 新增纯函数：`parseModelRef()`、`getProbeStatus()`、`getModelBindings()`、`getRuleHealth()`、`resolvePreviewAsrRoute()`。
- **Edit** `src/stores/useConfigStore.ts`：
  - 扩展 `defaultSettingsFallback`（补齐 8 个新字段）。
  - 新增 `hardwareProfile` 状态及全部新 IPC actions。
  - 更新 `verifyAllConfiguredCloud` 适配 `asr_fallback_model_ref` 与启用的云端路由。

### Task 4.2：主组件与 5 个模态弹窗
- **Edit** `src/components/config-modules/AsrConfigModule.vue`（按 `host: 'workbench' | 'wizard'`）：
  - `workbench`：顶部状态条 + 3 张同级单层 `.clarity-card`（一、引擎与探针；二、已配置模型；三、分语言配置）。
  - `wizard`：本地/云端分段切换 + 双入口卡 + 已配置本地模型清单（本地） / 12 列空白手动表单 + 全局共享 `proxy_url`（云端）。
- **Create** `src/components/config-modules/asr-modals/`（全部包裹 `<Transition name="modal">`，用 `useEscapeToClose`、`role="dialog"`、`aria-modal="true"`、`:aria-labelledby`）：
  1. `DownloadWhisperModelsModal.vue`
  2. `StorageDirModal.vue`
  3. `ImportLocalModelModal.vue`
  4. `CloudAsrEditorModal.vue`（全局共享 `proxy_url`）
  5. `DeleteConfiguredModelModal.vue`

### Task 4.3：联动视图与 4 语种文案
- **Edit** `src/components/NodeParamsForm.vue`：`readyWhisperModels` 改读 `configStore.settings.configured_local_models`。
- **Edit** `src/views/NewTaskView.vue`：监听 `sourceLanguage` 传给 `estimateTaskCost`；ASR 步骤副标题动态展示三层路由预测结果。
- **Edit** `src/components/PipelineStepList.vue`：右侧检查器展示 `asr_trace`（决策徽章、生效引擎、路径/URL、透传语种参数、实际费用、3 点 Pre-LID 采样明细表）与「切换源语言并从 ASR 步重跑」。
- **Edit** `src/views/OnboardingWizard.vue`：Step 3 底部 `wizard-next-btn` 在 `readiness.asr.status !== 'ready'` 时 `disabled`，完成后自动解锁；`wizard-skip-btn` 始终可用。
- **Edit** `src/locales/{zh-CN,zh-TW,en-US,ja-JP}.json`：补齐 4 语种全部新键（零硬编码、“IP 检测”零出现）。

### 关键 `data-testid` 契约
| 区域 | 必须保持/新增的 `data-testid` |
| :--- | :--- |
| 顶栏与三张卡片 | `asr-readiness-pill`、`asr-card-engine`、`asr-card-models`、`asr-card-routing` |
| 卡片一（引擎与探针） | `whisper-cli-path`、`whisper-backend-select`、`download-whisper-cli-btn`、`import-whisper-cli-btn`、`change-cli-dir-btn`、`reveal-cli-dir-btn`、`probe-status-row`、`download-probe-btn`、`delete-probe-btn` |
| 卡片二（已配置模型） | `model-pool-filter`、`open-download-models-btn`、`open-import-model-btn`、`open-add-cloud-asr-btn`、`configured-model-row-<id>` |
| 卡片三（分语言配置） | `asr-fallback-select`、`asr-auto-pre-detect-switch`、`add-language-rule-btn`、`asr-rule-row-<lang>`、`toggle-lock-lang-help-btn` |
| 5 个模态弹窗 | `download-whisper-models-modal`、`storage-dir-modal`、`import-local-model-modal`、`cloud-asr-editor-modal`、`delete-configured-model-modal` |
| Wizard Step 3 | `wizard-asr-branch-local`、`wizard-asr-branch-cloud`、`wizard-download-models-tile`、`wizard-import-model-tile`、`wizard-next-btn`（Step 3 门控）、`wizard-skip-btn` |
| 详情检查器 | `asr-trace-panel`、`asr-trace-decision`、`asr-trace-samples-table`、`asr-rerun-lang-select`、`asr-rerun-btn` |

---

## Phase 5：自动化测试迁移与全量门禁验收

- **Edit** `src/__tests__/readiness.spec.ts`：覆盖兜底单源判定、单语言规则失效不阻塞、`whisper-cli` 缺失联动、探针智能复用。
- **Edit** `src/__tests__/onboarding.spec.ts`：覆盖 Step 3 必选门禁（未配完禁用 `wizard-next-btn`、添加首个有效模型自动绑定兜底解锁、`wizard-skip-btn` 始终可用）。
- **Edit** `src/__tests__/gate_components.spec.ts`：对齐新 `AsrConfigModule` / `NewTaskView` / `PipelineStepList`。
- **Edit** `e2e/readiness-onboarding.spec.ts`：迁移云端 ASR 表单操作至 `CloudAsrEditorModal` 及 Step 3 新门禁流程。
- **Create** `e2e/asr-routing.spec.ts`：
  1. Wizard 空白闭环（下载 `whisper-cli` → 推荐弹窗下载入池自动设兜底 → 解锁下一步）；
  2. `missing-cli` 三卡片联动（卡片一中性无告警底色、卡片二无全局横幅仅本地行标缺、卡片三下拉本地选项 `disabled`、切云端兜底立即恢复绿色就绪）；
  3. 双向删除与非阻塞降级（仅移除记录删日语路由本地模型 → 全局保持绿色 → 新建任务自动回退兜底）；
  4. 任务详情 ASR 溯源检查器（3 点 Pre-LID 明细表 + 换源语言重跑）。

### 最终全量验收命令
```powershell
powershell -ExecutionPolicy Bypass -File scripts/verify.ps1 -Phase all
node scripts/check-dev-workflow.mjs --tier=L3 --require-worktree
```
全部通过标准：
- `G1-1` `mini-sub-core` 零 `tauri` 依赖；
- `cargo fmt --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace` 全绿；
- `tauri-specta` 零漂移；
- `pnpm.cmd check:ui`（`UI-Q1~Q6` + `M-Q1`）、`pnpm.cmd typecheck`、`pnpm.cmd test:unit`、`pnpm.cmd test:e2e`、`pnpm.cmd build` 全绿；
- `scripts/check-dev-workflow.mjs --tier=L3 --require-worktree`（`WF-Q1~Q4`）全绿。
