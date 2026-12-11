# mini-sub-tran 配置就绪度、ASR 配置合并与首次引导实施方案（Agent Hand-off Plan）

> **权威设计规范**：`docs/superpowers/specs/2026-12-06-readiness-asr-onboarding-design.md`
> **基准原型**：`docs/prototypes/readiness-asr-merge.html`
> **开发流程与门禁**：`docs/development-workflow.md`（`L3` 级全栈改造）
> **UI / UX 规范**：`docs/ui-design-system.md`、`docs/ui-layout-spec.md`、`docs/ux-design-system.md`

---

## 0. 给实施 Agent 的执行总则与红线

1. **Git 分支与工作区纪律**：
   - 严禁直接在 `main` 上编辑或提交代码。实施前请确认当前处于特性分支（如 `feat/readiness-asr-onboarding` 或当前分支），仅在用户明确要求时使用 Git Worktree。
   - 严禁修改 `AGENTS.md`（必须保持 `<= 40` 行）。
2. **Windows 命令规范**：
   - 本仓库 Windows 环境使用 `pnpm.cmd`（例如 `pnpm.cmd check:ui`、`pnpm.cmd test:unit`、`pnpm.cmd test:e2e`）。
3. **Tauri-Specta 绑定铁律**：
   - 凡修改 `crates/core` 或 `src-tauri` 中任何 `#[specta::specta]` 命令、事件或导出结构体，必须立即运行：
     ```powershell
     $env:UPDATE_BINDINGS="1"; cargo test -p mini-sub-tran-app export_typescript_bindings
     ```
     同步更新 `src/bindings.ts`，并同步更新 `src/api/client.ts` 与 `src/mocks/tauriMock.ts`。
4. **体积与安全红线 (`G4-3`)**：
   - 严禁在 `src-tauri/tauri.conf.json` 中配置 `externalBin`；所有二进制依赖（FFmpeg / ffprobe / whisper-cli）与 Whisper 模型一律运行时按需下载至 `<app_data>/assets/`。
   - 严禁在任何持久化 JSON、日志、错误文本或指纹中存储/输出明文 API Key。
5. **UI/UX 与原型裁剪红线**：
   - 严禁带入原型顶部演示开关条（宿主模式切换、网络环境模拟、模拟全绿/重置）、定时器假进度条或假文件选择器。
   - 严禁修改 `html` 根 `font-size`；最小可见字号 `>= 12px`；严禁 `transition-all` / `transition: all` / `uppercase` / `tracking-wide*`；单屏 `<main>` 内可见 `.btn-accent <= 1`。

---

## Phase 1: Core 数据模型、工作流 ASR 节点覆盖与缓存/估算同步（`crates/core`）

> **目标**：完成 `AppSettings` 扩展、`AsrNodeConfig` 节点覆盖模型、解析器、步骤哈希与预估费用适配，并保证老版本 SQLite JSON 100% 向后兼容。

### 1.1 修改 `crates/core/src/models/provider.rs`
- 新增结构体（派生 `Debug, Clone, Serialize, Deserialize, PartialEq, Eq` 及 `#[cfg_attr(feature = "specta", derive(specta::Type))]`）：
  ```rust
  #[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
  #[cfg_attr(feature = "specta", derive(specta::Type))]
  pub struct VerifiedProviderRecord {
      pub fingerprint: String,
      pub verified_at: String,
      #[serde(default)]
      pub timestamp_granularity: Option<TimestampGranularity>,
  }
  ```
- 在 `AppSettings` 增量添加（全部必须带 `#[serde(default)]`）：
  - `pub onboarding_completed: bool`
  - `pub llm_skip_mode: bool`
  - `pub verified_provider_fingerprints: std::collections::BTreeMap<String, VerifiedProviderRecord>`
- 在 `Default for AppSettings` 中将上述字段分别初始化为 `false`、`false`、`BTreeMap::new()`。

### 1.2 修改 `crates/core/src/models/workflow.rs`
- 新增 `AsrNodeConfig`：
  ```rust
  #[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
  #[cfg_attr(feature = "specta", derive(specta::Type))]
  pub struct AsrNodeConfig {
      #[serde(default)]
      pub mode_override: Option<AsrMode>,
      #[serde(default)]
      pub cloud_provider_id_override: Option<String>,
      #[serde(default)]
      pub local_model_override: Option<String>,
  }
  ```
- 在 `PipelineNode` 增量添加：
  ```rust
  #[serde(default)]
  pub asr_config: Option<AsrNodeConfig>,
  ```
- 更新 `WorkflowSnapshot::validate()`：
  - 允许 `NodeKind::Asr` 携带 `asr_config: Some(...)`；
  - 禁止非 `NodeKind::Asr` 节点携带 `asr_config`；
  - 对已有 `asr_config` 且 `mode_override == Some(AsrMode::CloudAsr)` 的情况，若 `cloud_provider_id_override` 为 `Some("")`，规范校验或报错。
- 默认内置模板 `default_builtin_nodes()` 中 `asr` 节点初始化 `asr_config: None`（即跟随全局设置）。

### 1.3 修改 `crates/core/src/asr/resolve.rs` & `crates/core/src/pipeline/runner.rs`
- 在 `asr/resolve.rs` 新增函数 `resolve_asr_for_node(settings: &AppSettings, asr_providers: &[AsrProviderConfig], asr_config: Option<&AsrNodeConfig>, ...)`：
  - 若 `asr_config` 为 `None`，完全沿用原有全局解析逻辑；
  - 若 `mode_override` 有值，覆盖 `settings.asr_mode`；
  - 若解析为 `LocalWhisper` 且 `local_model_override` 有值，优先解析指定模型名/路径；
  - 若解析为 `CloudAsr` 且 `cloud_provider_id_override` 有值，优先匹配该启用服务商（找不到则报错而非静默回退）。
- 在 `pipeline/runner.rs` 的 `execute_asr_step` 中传入 `node.asr_config.as_ref()`。

### 1.4 修改 `crates/core/src/pipeline/hash.rs` & `crates/core/src/cost/estimator.rs`
- 在 `hash.rs` 的 `compute_node_config_hash` 中：对 `NodeKind::Asr` 不仅哈希 `source_lang`，还哈希解析后的有效 `asr_mode`、`cloud_provider_id` / `local_model` 与 `asr_config`，确保切换 ASR 覆盖配置后旧步骤缓存正确失效。
- 在 `estimator.rs` 的 `estimate_pre_run_with_context` 中：读取工作流内启用的 `asr` 节点的 `asr_config`，结合覆盖后的模式（本地免费 vs 云端 ASR 单价）计算 `asr` 步预估费用。

### 1.5 Phase 1 TDD 测试与验收
- 补充 Rust 单元测试：
  1. 缺少新字段的旧版 `AppSettings` JSON 与 `PipelineNode` JSON 反序列化兼容测试；
  2. `WorkflowSnapshot::validate()` 对 `AsrNodeConfig` 的正反校验；
  3. `resolve_asr_for_node` 全局跟随与局部覆盖解析测试；
  4. `compute_node_config_hash` 覆盖变更失效测试；
  5. `estimator` 在全局本地但节点覆盖为云端 ASR 时的计费测试。
- 执行验收：
  ```powershell
  cargo test -p mini-sub-core
  ```

---

## Phase 2: 资产目录、安全解压、断点暂停/继续与静默区域检测（`crates/core/src/downloader` + `src-tauri`）

> **目标**：打通「一键安装 FFmpeg/ffprobe/whisper-cli/模型 + 暂停继续 + SHA-256 校验 + 安全解压 + 静默国内加速 + 同目录自动关联 ffprobe + 云端密钥指纹与草稿代理测连」。

### 2.1 依赖与资产清单更新
- 修改 `crates/core/Cargo.toml`：新增轻量纯 Rust 解压依赖：
  ```toml
  zip = { version = "2", default-features = false, features = ["deflate"] }
  flate2 = "1"
  tar = "0.4"
  ```
- 更新 `assets/manifest.example.json`（并在 `src-tauri` 通过 `include_str!` 内嵌为默认内置资产目录，避免运行时找不到 manifest 文件）：
  - 保留全平台 `ffmpeg`（darwin-arm64/x64, windows-x64, linux-x64）与 `whisper-cli`；
  - 将 `whisper_model` 精简/对齐为原型中的 **3 个主档位**（`ggml-base-q5_1`、`ggml-medium-q5_0`、`ggml-large-v3-q5_0`、`ggml-large-v3`）；
  - 注：CI/发布脚本 `scripts/verify-manifest.mjs` 负责校验真实发布 SHA-256，开发期可通过环境变量或本地 mock manifest 覆盖。

### 2.2 安全解压模块 `crates/core/src/downloader/extract.rs`（新建）
- 导出于 `crates/core/src/downloader/mod.rs`。
- 实现 `extract_archive_safely(archive_path: &Path, dest_dir: &Path, expected_kind: AssetKind) -> CoreResult<ExtractedAssetPaths>`：
  1. 支持 `.zip` 与 `.tar.gz`（根据后缀识别）；
  2. **防 Zip Slip**：对归档内每个条目路径逐段校验，严禁包含 `..`、根前缀 `/` 或 Windows 盘符，且跳过符号链接；校验拼接后路径必须 `starts_with(canonical_dest_dir)`；
  3. 解压主可执行文件及同目录动态库（`.dll` / `.dylib` / `.so*`）至 `dest_dir`；
  4. Unix 平台自动对可执行文件设置 `0o755` 权限；
  5. 返回 `ExtractedAssetPaths { primary_bin: PathBuf, companion_ffprobe: Option<PathBuf> }`（当 `expected_kind == Ffmpeg` 时自动定位同压缩包内的 `ffprobe` / `ffprobe.exe`）。

### 2.3 扩展事件与运行时状态 (`src-tauri/src/state.rs`, `events.rs`)
- `src-tauri/src/state.rs`：
  - `AppState` 新增：
    - `pub active_downloads: std::sync::Mutex<std::collections::HashMap<String, tokio_util::sync::CancellationToken>>`
    - `pub detected_region: tokio::sync::OnceCell<NetworkRegionDto>`
- `src-tauri/src/events.rs`：
  - 新增枚举 `DownloadPhase { Downloading, Verifying, Extracting, Completed, Paused, Failed }`（派生 `specta::Type`）；
  - `DownloadProgressEvent` 增量添加 `pub phase: DownloadPhase` 与 `pub error: Option<CoreErrorPayload>`。

### 2.4 改造 `src-tauri/src/commands/assets.rs`
1. **新增命令 `list_downloadable_assets`** (`#[tauri::command] #[specta::specta]`)：
   - 按当前运行时 `std::env::consts::OS` 与 `ARCH` 过滤并返回 `Vec<DownloadableAssetDto>`；
   - 每个条目附带 `already_installed`、`partial_bytes`（读取 `<dest>.part` 长度，用于断电/重启后显示“继续下载”）、`tier`（`base | medium | large-v3`）、`quantization`、`recommended`。
2. **新增命令 `pause_asset_download(asset_id: String)`**：
   - 从 `state.active_downloads` 查找并触发 `token.cancel()`，保留 `.part` 临时文件，发送 `DownloadProgressEvent { phase: DownloadPhase::Paused, ... }`。
3. **新增命令 `detect_network_region()`**：
   - 使用 `state.detected_region.get_or_init(...)` 仅探测一次并缓存；
   - 采用轻量 HTTP 探测（总超时 `<= 2s`，不阻塞冷启动）；离线或超时时根据系统语言/时区（如 `zh-CN` / `Asia/Shanghai` 等）优雅回退，返回 `NetworkRegionDto { region: Cn | Global, suggested_github_mirror, suggested_hf_mirror }`；
   - **UI/API 严禁出现"IP 检测"字样**。
4. **改造 `download_asset`**：
   - 支持按 `asset_id` 从内置目录检索真实 `url`/`sha256`/`kind`（也可保留显式参数覆盖）；
   - 将 `CancellationToken` 注册到 `state.active_downloads`，结束时（无论成功、暂停或失败）必须从 `active_downloads` 移除；
   - 下载完成后先发送 `DownloadPhase::Verifying`，SHA-256 通过后对归档文件发送 `DownloadPhase::Extracting` 并调用 `extract_archive_safely`，随后自动更新 `AppSettings` 中的 `ffmpeg_path` + `ffprobe_path` / `whisper_cli_path` / `local_asr.model_path`；
   - 若因取消返回 `CoreError::Cancelled`，不删 `.part` 并发送 `Paused`；其他错误发送 `Failed` 与脱敏 `CoreErrorPayload`。
5. **改造 `import_local_asset`**：
   - 返回 `ImportAssetResultDto { engine_status: EngineStatusDto, auto_linked_ffprobe: bool }`；
   - 当导入 `ffmpeg` 且当前 `settings.ffprobe_path` 为空或失效时，自动检查同一父目录下的 `ffprobe` / `ffprobe.exe` 是否存在；若存在则一并写入 `settings.ffprobe_path` 并返回 `auto_linked_ffprobe: true`。

### 2.5 改造 `src-tauri/src/commands/config.rs` & `crates/core/src/asr/cloud.rs`
1. 在 `LlmProviderDto` 与 `AsrProviderDto` 中新增 `pub api_key_fingerprint: Option<String>`：
   - 仅当 `SecretStore` 中存在非空密钥时，用 `sha2::Sha256` 计算前 8 位小写 hex（绝不返回原文）。
2. 在 `TestProviderRequest` 中新增 `#[serde(default)] pub proxy_url: Option<String>`：
   - 测试连通性时，若 `request.proxy_url` 为 `Some(...)` 则优先使用草稿代理（空字符串视为直连），为 `None` 时回退 `settings.proxy_url`。
3. 检查 `CloudAsrClient::test_connectivity()`：确保测试云端 ASR 连通性时**不强依赖本地 `ffmpeg` 必须已安装**（直接用内存构造 1 秒 16kHz 单声道静音 WAV 字节流发往接口测试时间戳返回），避免用户在无 FFmpeg 时无法单独测试云端 ASR。

### 2.6 注册命令与更新 TS 绑定 (`src-tauri/src/lib.rs`)
- 在 `build_specta_builder()` 注册 `list_downloadable_assets`、`pause_asset_download`、`detect_network_region`。
- 运行绑定导出并执行全量 Rust 测试：
  ```powershell
  $env:UPDATE_BINDINGS="1"; cargo test -p mini-sub-tran-app export_typescript_bindings
  cargo test --workspace
  ```

---

## Phase 3: 前端 API 客户端、Mock 层与就绪度 Store 引擎（`src/api`, `src/mocks`, `src/stores`, `src/utils`）

> **目标**：建立纯函数就绪度引擎、`useConfigStore` 下载/验证闭环，以及支持多场景 E2E 注入的 `tauriMock.ts`。

### 3.1 新建 `src/utils/readiness.ts`
- 实现纯函数：
  - `computeProviderFingerprint(input: { kind: 'asr' | 'llm'; providerId: string; baseUrl: string; model: string; apiKeyFingerprint: string | null; draftApiKey: string; proxyUrl: string | null }): string`
  - `evaluateReadiness(params: { settings: AppSettings; engineStatus: EngineStatusDto | null; providers: ProvidersDto; testingIds: Record<string, boolean>; failedErrors: Record<string, string> }): ReadinessSnapshot`
- `ReadinessSnapshot` 结构：
  - `engines: ReadinessItem` (`status`, `summary`, `targetTab: 'engines'`)
  - `asr: ReadinessItem` (`status`, `summary`, `targetTab: 'asr'`)
  - `llm: ReadinessItem` (`status`, `summary`, `targetTab: 'llm'`)
  - `allReady: boolean`
  - `pendingCount: number`
  - `failedCount: number`
  - `badgeTone: 'ready' | 'pending' | 'failed'`

### 3.2 更新 `src/api/client.ts` 与 `src/mocks/tauriMock.ts`
- `src/api/client.ts`：导出 `listDownloadableAssets`、`pauseAssetDownload`、`detectNetworkRegion`，更新 `importLocalAsset` 返回类型与 `testProviderConnection` 入参类型。
- `src/mocks/tauriMock.ts`：
  - **关键兼容规则**：默认状态（无 URL 参数时）必须保持 **全绿就绪 + `onboarding_completed: true`**，确保现有 20+ 条 E2E 与单元测试零回归；
  - 新增 `?mockState=fresh | unready | cloud-unverified | failed` 查询参数（复用 `?mockCues=` 解析模式）：
    - `fresh`：`onboarding_completed: false`，引擎缺失，触发首次引导向导；
    - `unready`：`onboarding_completed: true`，引擎或模型缺失，触发 `NewTaskView` 配置检查门禁；
    - `cloud-unverified`：`asr_mode: 'cloud_asr'` 且指纹未验证，验证测试连通性变绿流程；
    - `failed`：某云端服务商测试返回失败，验证 `failed` 态与重试恢复。
  - 实现 `listDownloadableAssets`、`pauseAssetDownload`（支持分块进度回调与暂停保留 `partial_bytes`）和 `detectNetworkRegion` Mock。

### 3.3 更新 `src/stores/useConfigStore.ts` & `src/stores/useAppStore.ts`
- `useAppStore.ts`：
  - 将 `activeModelsTab` 类型收拢为 `'engines' | 'asr' | 'llm'`（默认 `'engines'`）；
  - 新增 `showOnboardingWizard: ref(false)` 与 `openModelsTab(tab: 'engines' | 'asr' | 'llm')`（同时切换 `currentView = 'models'`）。
- `useConfigStore.ts`：
  - 新增状态：`downloadCatalog`、`activeDownloads`（`Record<string, DownloadState>`）、`networkRegion`、`testingProviderIds`、`providerTestErrors`；
  - 新增计算属性：`readiness`（调用 `evaluateReadiness`）；
  - `bootstrapConfig()`（应用启动时调用）：
    1. 加载 `settings`、`engineStatus`、`providers`、`downloadCatalog`；
    2. 异步非阻塞调用 `detectNetworkRegion()`：仅当用户首次未手动配置过 `github_mirror_prefix` / `hf_mirror_base` 且探测为 `cn` 时，自动填充默认镜像前缀并保存；
    3. **老用户防打扰判定**：若 `!settings.onboarding_completed` 且 (`readiness.allReady` 或已存在任务历史)，静默保存 `onboarding_completed = true`；否则由 `App.vue` 打开 `OnboardingWizard`；
    4. 注册 `DownloadProgressEvent` 监听器，当 `phase === 'Completed'` 时自动刷新 `engineStatus`、`settings` 与 `downloadCatalog`。
  - 封装 `testAndPersistProvider(request)`：传入当前 `proxyUrl` 草稿，测试通过后自动更新 `settings.verified_provider_fingerprints["kind:id"]` 并持久化，测试失败则记录 `providerTestErrors`（状态变为 `failed`）。
  - 封装 `verifyAllConfiguredCloud()`：供门禁卡与总览页「全部重新检测」按钮调用。

### 3.4 Phase 3 验证命令
```powershell
pnpm.cmd typecheck
pnpm.cmd test:unit src/__tests__/stores.spec.ts
```

---

## Phase 4: 共享配置模块组件与首次启动引导向导（`src/components/config-modules/` + `src/views/OnboardingWizard.vue`）

> **目标**：构建完全同源、可双宿主复用的 3 大配置模块与 5 步首次启动引导向导，严格控制 `.btn-accent <= 1` 与无障碍规范。

### 4.1 创建 `src/components/config-modules/DownloadChannelBar.vue`
- Props：`mode: 'github' | 'hf' | 'both'`、`host: 'wizard' | 'workbench'`。
- 布局（单行置顶，位于下载操作上方）：
  - 左侧：通道状态胶囊（显示当前生效通道，如「国内镜像加速」或「官方直连」或「自定义代理」）；
  - 右侧：`cn` 环境下显示一键「国内加速」拨动开关 + 「调整镜像 / 代理 ▾」展开按钮；
  - 展开内联面板：直接编辑 `github_mirror_prefix`、`hf_mirror_base`（按 `mode` 显示）与 `proxy_url`（注明与云端 API 共享），实时/失焦保存并立即刷新下次下载 URL。

### 4.2 创建 `src/components/config-modules/EngineImportModal.vue`
- 无障碍约束：`role="dialog"`、`aria-modal="true"`、`aria-labelledby`、接入 `useEscapeToClose`。
- 内容：调用 `@tauri-apps/plugin-dialog` 的 `open()` 选择本地二进制或 `.bin` 模型文件；对归档文件展示解压提示（`engine-archive-guide`），非 Windows 平台提供可复制的 `chmod +x` 命令提示；调用 `configStore.importLocalAssetWithStatus(...)`，若自动关联同目录 `ffprobe` 则展示明确成功提示。

### 4.3 创建 `src/components/config-modules/BaseEnginesModule.vue`
- 仅包含：
  1. 顶部 `<DownloadChannelBar mode="github" :host="host" />`；
  2. `FFmpeg` 与 `ffprobe` 状态卡片：展示检测状态、版本/路径、硬件编码器摘要（本地化名称），「一键下载安装（含 ffprobe）」按钮、实时进度条（下载百分比 / 校验 / 解压）、暂停/继续按钮、错误重试与「导入本地文件」按钮；
  3. 仅当需要强调主动作时使用次级按钮或严格遵守单屏 `.btn-accent <= 1`（`host="wizard"` 时禁止在模块内放置 `.btn-accent`，主按钮留给向导底栏「下一步」）。
- **严禁出现任何 Whisper 检测项**。

### 4.4 创建 `src/components/config-modules/AsrConfigModule.vue`
- 顶部单行表单项：`默认语音识别方式` + 行内二选一分段开关（`data-testid="asr-mode-local"` / `data-testid="asr-mode-cloud"`），切换后立即持久化 `settings.asr_mode`（并重算 `readiness`）。
- **本地离线 Whisper 分支**：
  - 顶部 `<DownloadChannelBar mode="both" :host="host" />`；
  - `whisper-cli` 引擎行：状态、一键安装/进度/暂停继续/导入按钮 + 执行设备下拉（`auto` / `cpu_only`）；
  - 模型来源分段开关：`在线下载模型` (`data-testid="whisper-source-download"`) | `导入本地 .bin 文件` (`data-testid="whisper-source-import"`)；
  - 在线下载列表**仅渲染 3 个主档位**（移除任何细分规格折叠区）：
    1. `base`（极速轻量，~59 MB）
    2. `medium`（均衡主力，~539 MB，推荐徽章）
    3. `large-v3`（旗舰精翻，行内量化切换 `q5_0` 1.08 GB | `fp16` 3.09 GB）
    - 每个档位支持：已就绪（点击设为当前启用模型）、未下载（下载 / 暂停 / 继续 / 进度条）。
- **云端 ASR API 分支**：
  - 服务商列表 + 编辑表单；
  - 表单内直接包含「网络代理（共享全局）」输入框（与 `settings.proxy_url` 同步，附用途说明）；
  - 「测试连通性（含时间戳检查）」按钮（`data-testid="test-asr-btn"`）与状态胶囊（`ready / unverified / failed / checking`）；
  - 保存按钮（`data-testid="save-asr-btn"`，`host="workbench"` 时为 `.btn-accent`，`host="wizard"` 时降级为次级按钮）。

### 4.5 创建 `src/components/config-modules/LlmConfigModule.vue`
- 保留原 `LlmProvidersTab.vue` 完整服务商列表、模型与计价表、Thinking 开关、新增/删除/设为默认能力；
- 表单内嵌入「网络代理（共享全局）」输入框与用途说明；
- 增加「测试连通性」按钮（`data-testid="test-llm-btn"`）与状态胶囊；修改 URL / 模型 / API Key / 代理后立即标记当前草稿为 `unverified`；
- 增加轻量「仅原文字幕模式（跳过文本模型）」开关条（切换 `settings.llm_skip_mode`）。

### 4.6 创建 `src/views/OnboardingWizard.vue`
- 5 步线性进度指示器：
  1. **选择运行模式**（全能推荐 / 纯本地离线 / 纯云端轻量，带 `data-testid="wizard-preset-hybrid" / "wizard-preset-local" / "wizard-preset-cloud"`）；
  2. **基础引擎**：`<BaseEnginesModule host="wizard" />`；
  3. **语音识别**：`<AsrConfigModule host="wizard" />`；
  4. **文本模型**：`<LlmConfigModule host="wizard" />`；
  5. **就绪总览**：展示 3 项检查状态、支持「重新检测」与「进入工作台」按钮（`data-testid="wizard-finish-btn"`）。
- 右上角提供「跳过引导，稍后再配」（`data-testid="wizard-skip-btn"`）；底部仅保留唯一 `.btn-accent`（「下一步」或「进入工作台」）。

---

## Phase 5: 主工作台视图集成与改造

### 5.1 改造 `src/views/ModelsEnginesView.vue` 并清理旧组件
- 3 个 Tab 按依赖递进顺序排列：
  1. `models-tab-engines`（「基础引擎」）→ `<BaseEnginesModule host="workbench" />`
  2. `models-tab-asr`（「语音识别」）→ `<AsrConfigModule host="workbench" />`
  3. `models-tab-llm`（「文本模型」）→ `<LlmConfigModule host="workbench" />`
- 每个 Tab 标签旁展示对应维度的实时语义圆点（祖母绿 / 琥珀 / 玫红 / 中性灰），严禁在 `role="tab"` 上使用实心 `var(--accent)` 填充（`UI-Q5`）。
- 确认无其他引用后，删除旧组件：`LocalWhisperTab.vue`、`CloudAsrTab.vue`、`LlmProvidersTab.vue`、`EnginesMirrorTab.vue`。

### 5.2 改造 `src/components/SidebarNav.vue`
- 在 `nav-models` 导航项右侧挂载 `data-testid="sidebar-models-badge"`：
  - `badgeTone === 'ready'`：祖母绿圆点 + `t('readiness.badgeReady')`（「已就绪」）
  - `badgeTone === 'failed'`：玫红圆点 + `t('readiness.badgeFailed')`（「异常」）
  - `badgeTone === 'pending'`：琥珀圆点 + `t('readiness.badgePending', { count })`（「待配 {count}」）
- 保持 `w-[212px] xl:w-[236px]` 与 `1024×680` 四语种零换行/零溢出。

### 5.3 改造 `src/views/NewTaskView.vue`
- 在 `<main>` 内增加顶层分支：
  - **`!configStore.readiness.allReady` 时**：
    - 仅渲染居中的配置检查门禁卡（`data-testid="new-task-readiness-gate"`），包含 3 项状态明细、每项「去配置 →」按钮（调用 `appStore.openModelsTab(item.targetTab)`）以及唯一 `.btn-accent`「重新检测全部」（或首项待配动作，确保 `.btn-accent <= 1`）；
    - 不渲染 `media-dropzone`、任务参数卡、流程预览卡和底部结算栏。
  - **`configStore.readiness.allReady` 时**：
    - 门禁卡完全消失，完整渲染原有新建任务工作台（零破坏既有单文件/批量上传、探针隔离、步骤开关和费用估算逻辑）。

### 5.4 改造 `src/components/NodeParamsForm.vue`、`WorkflowPresetsView.vue`、`PipelineStepList.vue`
- 当选中节点 `node.kind === 'asr'` 时，在 `NodeParamsForm.vue` 渲染「ASR 引擎覆盖」区块：
  - 下拉/单选：`跟随全局默认`（`asr_config = null`）| `指定本地 Whisper 模型` | `指定云端 ASR 服务商`；
  - 切换后立即更新节点草稿并可保存至工作流模板或任务快照。

### 5.5 审查并净化 `src/views/SettingsView.vue` & 接入 `src/App.vue`
- 核查 `SettingsView.vue`：确保不存在任何「模型与引擎」配置跳转入口、卡片或按钮。
- `App.vue`：当 `appStore.showOnboardingWizard` 为 `true` 时挂载 `<OnboardingWizard />`，否则正常渲染主工作台壳层。

---

## Phase 6: 国际化（4 语种 100% 键对齐）与样式合规

- 同步更新 `src/locales/zh-CN.json`、`zh-TW.json`、`en-US.json`、`ja-JP.json`，补齐所有新增命名空间键：
  - `readiness.*`（状态名、门禁卡片标题/副标题、侧栏徽章、跳转按钮）
  - `onboarding.*`（5 步标题、3 种运行模式卡片、跳过/下一步/进入工作台）
  - `models.tabs.*`、`models.downloadChannel.*`、`models.whisper.tiers.*`、`models.proxyContext.*`
  - `workflow.asrOverride.*`
- 运行 `pnpm.cmd test:unit src/__tests__/i18n.spec.ts` 与 `pnpm.cmd check:ui` 确保四语种键集 100% 对齐且零静态门禁违规。

---

## Phase 7: 既有测试迁移、新增门禁测试与全量验收

### 7.1 既有测试契约迁移矩阵
| 测试文件 | 旧断言 / 选择器 | 迁移后动作 |
| :--- | :--- | :--- |
| `src/__tests__/gate_components.spec.ts` | `models-tab-cloud-asr` / `models-tab-local-asr` | 改为点击 `models-tab-asr` 后点击 `asr-mode-cloud` / `asr-mode-local` |
| `src/__tests__/gate_components.spec.ts` | `models-tab-engines` 断言 | 增加断言确认无 Whisper 检测项，且展示顶部下载通道条与本地导入入口 |
| `e2e/gates.spec.ts` & `e2e/ux-gates.spec.ts` | `coreViews` / `modelTabs` 中 4 Tab 列表 | 更新为 `models-tab-engines`、`models-tab-asr`（本地+云端分支）、`models-tab-llm`，同步校验 `UI-Q9/Q10/Q11` 与 `@axe-core/playwright` |

### 7.2 新增专项测试
1. **Vitest 单元测试**：
   - `src/__tests__/readiness.spec.ts`：覆盖 5+1 状态机、指纹变更自动失效、仅原文字幕 `optional` 模式；
   - `src/__tests__/onboarding.spec.ts`：覆盖全新用户触发向导、老用户升级自动跳过向导、跳过向导落入 `NewTaskView` 门禁。
2. **Playwright E2E 测试（`e2e/readiness-onboarding.spec.ts`）**：
   - `?mockState=fresh`：完整走通 5 步向导进入工作台 + `@axe-core/playwright` (`wcag22aa`) + `1024×680` 无溢出；
   - `?mockState=unready`：验证 `NewTaskView` 仅显示 `new-task-readiness-gate`、侧栏显示 `待配 N`、点击去配置直达对应 Tab；
   - `?mockState=cloud-unverified`：验证修改代理/URL 后退回 `unverified`、测试连通性通过后变绿且侧栏显示 `已就绪`；
   - `WorkflowPresetsView` 为 `asr` 节点配置局部覆盖并保存。

### 7.3 全量验收命令（按序执行，全部通过方可交付）
```powershell
$env:UPDATE_BINDINGS="1"; cargo test -p mini-sub-tran-app export_typescript_bindings
cargo test --workspace
pnpm.cmd check:ui
pnpm.cmd check:workflow -- --tier=L3
pnpm.cmd typecheck
pnpm.cmd test:unit
pnpm.cmd test:e2e
powershell -ExecutionPolicy Bypass -File scripts/verify.ps1
```

---

## 8. 常见陷阱与防踩坑检查表（Pitfalls）

1. **草稿代理未保存时测试连通性**：用户常在表单里刚填完 `proxy_url` 就直接点「测试连通性」。若 `TestProviderRequest` 不带 `proxy_url` 字段，后端会读取数据库里的旧代理导致误报失败。**务必让 `TestProviderRequest` 优先使用草稿传入的 `proxy_url`**。
2. **无 FFmpeg 时测试云端 ASR**：`CloudAsrClient::test_connectivity()` 若依赖本地 `ffmpeg` 生成测试音频，会导致用户还没装基础引擎时无法单独测试云端 ASR。**务必改用内存极短静音 WAV 字节流**。
3. **老用户升级误弹引导向导**：新增 `onboarding_completed: bool` 默认为 `false`。若不做升级判定，已配好环境的老用户升级后会被强行弹出引导向导。**务必在 `bootstrapConfig` 中对 `readiness.allReady || history.length > 0` 静默补写 `true`**。
4. **Mock 默认态导致既有 E2E 集体失败**：`tauriMock.ts` 默认必须保持全绿就绪且 `onboarding_completed: true`，仅在 `?mockState=...` 时切换到未就绪或全新引导态。
5. **单屏 `.btn-accent <= 1` (`UI-Q9`)**：`BaseEnginesModule`、`AsrConfigModule`（同时有引擎下载、模型下载与保存）和 `OnboardingWizard` 极易同时出现多个强调按钮。**只有当前屏幕唯一主操作可使用 `.btn-accent`，其余全部使用次级按钮**。
6. **`UI-Q5` 与 `UI-Q1`**：`SidebarNav` 就绪绿点徽章与 `role="tab"` 严禁使用实心 `var(--accent)` 填充；所有状态胶囊字号必须 `>= 12px`（`text-xs`）。
7. **Bundle 体积 (`G4-3`)**：严禁在 `tauri.conf.json` 中加 `externalBin`；解压 crate (`zip`/`flate2`/`tar`) 仅使用纯 Rust 轻量特征，发布构建必须通过 `scripts/check-bundle-size.mjs`（`<= 25 MB`）。
