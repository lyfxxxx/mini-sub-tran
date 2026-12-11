# mini-sub-tran 配置就绪度、ASR 配置合并与首次引导设计规范

> **基准原型**：`docs/prototypes/readiness-asr-merge.html`（已确认交互与视觉稿）
> **引导参考**：`D:\downloads\mini_sub_tran (5).html`（引导向导节奏与分步体验）
> **设计体系**：`docs/ui-design-system.md`、`docs/ui-layout-spec.md`、`docs/ux-design-system.md`
> **开发流程**：`docs/development-workflow.md`（`L3` 级前后端协同改造）
> **状态**：待实施（Approved for Handoff）

---

## 1. 背景、目标与非目标

### 1.1 背景痛点
1. **缺少全局就绪度与云端连通性反馈**：当前应用启动后直接进入「新建任务」，缺乏对 FFmpeg/ffprobe、ASR 引擎/模型与文本模型是否可用的明确状态提示；对于云端 ASR 与云端 LLM，仅填写 URL 和 API Key 不代表网络真实可达，用户往往在提交任务后才遇到报错。
2. **本地 Whisper 与云端 ASR 割裂**：旧版将「本地 Whisper」与「云端 ASR」拆分为两个独立 Tab，用户容易误以为两套都要配置；实际上每次任务只需启用其中一种语音识别方式。
3. **基础引擎与 Whisper 重复且层级倒置**：旧版「引擎与镜像」位于最末 Tab 且包含 Whisper 模型检测项，与「本地 Whisper」重复；而 FFmpeg & ffprobe 作为所有流程的公共前置依赖，应置于首位且提供一站式安装/导入能力。
4. **下载加速与代理位置不直观**：旧版镜像配置藏在页面底部，代理配置也未说明具体生效范围，用户不清楚代理用于下载、云端 ASR 还是文本模型。

### 1.2 核心目标
1. **全局 5+1 状态就绪度引擎**：建立覆盖 `基础引擎`、`语音识别 (ASR)`、`文本模型 (LLM)` 三大维度的就绪度状态机（`ready` / `checking` / `unverified` / `failed` / `missing` / `optional`），并在左侧导航栏与新建任务页形成闭环门禁。
2. **ASR 配置合并与双层覆盖**：合并本地离线 Whisper 与云端 ASR API 为单一「语音识别 (ASR)」配置域；全局默认在「模型与引擎」设置，工作流模板支持 `asr` 节点级按需覆盖（`AsrNodeConfig`）。
3. **依赖递进顺序重构**：将「模型与引擎」3 个 Tab 重排为 `1. 基础引擎` → `2. 语音识别 (ASR)` → `3. 文本模型 (LLM)`；基础引擎仅保留公共媒体引擎（`FFmpeg` & `ffprobe`）。
4. **一键安装、断点续传、安全解压与静默区域加速**：内置平台资产清单、置顶下载加速通道条、静默网络区域识别（自动启用国内镜像预设，不暴露“IP 检测”字样）、支持暂停/继续与 SHA-256 校验及安全解压，同时支持导入本地文件（导入 `ffmpeg` 时自动关联同目录 `ffprobe`）。
5. **双宿主模块复用**：抽离 3 个可复用配置模块（`BaseEnginesModule`、`AsrConfigModule`、`LlmConfigModule`），使「首次启动引导向导（5 步）」与「工作台 → 模型与引擎（3 Tab）」共享 100% 同一套业务逻辑与 UI。
6. **语境化代理与设置页净化**：`SettingsView.vue` 仅保留纯粹应用偏好（语言、主题、强调色、默认目标语言、缓存清理），移除所有「模型与引擎」引导入口；全局共享 `proxy_url` 直接嵌入云端 ASR、文本模型与顶部下载通道条中，并清晰标注共享范围。

### 1.3 非目标与原型演示控件裁剪清单
以下控件仅用于 HTML 原型交互演示，**严禁带入生产代码**：

| 原型位置 | 演示控件 | 生产处理方式 |
| :--- | :--- | :--- |
| 顶部全局演示条 | `宿主模式切换`（首次启动引导向导 / 主工作台） | **移除**；由真实启动判定（`!onboarding_completed && !readiness.allReady`）驱动 |
| 顶部全局演示条 | `网络环境切换`（中国大陆 / 海外直连） | **移除**；由后端 `detect_network_region()` 静默探测 |
| 顶部全局演示条 | `模拟全绿` / `重置未配置` 按钮 | **移除**；状态由真实引擎探测与云端连通性测试驱动 |
| 原型 JS 定时器 | `startFakeDownload` 假进度定时器 | **移除**；替换为 `download_asset` + `pause_asset_download` + `DownloadProgressEvent` 真实流式下载 |
| 原型本地导入弹窗 | 模拟文件选择按钮 | **移除**；调用 `tauri-plugin-dialog` 原生系统文件选择器 + `import_local_asset` |

---

## 2. 全局就绪度状态机与云端连通性指纹规范

### 2.1 三大检查维度与 5+1 状态定义

| 状态枚举 | 语义颜色 | 适用场景 | 是否阻塞新建任务 |
| :--- | :--- | :--- | :--- |
| `ready` | 祖母绿 (`emerald`) | 本地引擎/模型文件完整可用，或云端配置当前指纹已通过连通性测试 | 否 |
| `checking` | 强调色/天蓝 (`sky`) | 正在执行本地文件探测或云端连通性请求 | 是（等待检测完成） |
| `unverified` | 琥珀 (`amber`) | 云端服务商已填好 URL / 模型 / API Key，但尚未测试连通性，或修改了 URL / 模型 / API Key / 代理导致旧验证失效 | 是 |
| `failed` | 玫红 (`rose`) | 云端连通性测试失败（网络超时、鉴权失败、云端 ASR 不支持时间戳）或下载校验失败 | 是 |
| `missing` | 琥珀 (`amber`) | 缺少本地可执行文件（FFmpeg / ffprobe / whisper-cli）、缺少 Whisper 模型文件、或未填写必需云端配置 | 是 |
| `optional` | 中性灰 (`slate`) | 仅适用于 `llm` 维度且用户开启了「仅原文字幕模式（`llm_skip_mode: true`）」 | 否 |

各维度判定规则：
1. **`engines`（基础引擎）**：
   - `ffmpeg_ready && ffprobe_ready` → `ready`
   - 否则 → `missing`
2. **`asr`（语音识别）**：
   - 当 `settings.asr_mode === 'local_whisper'`：
     - `engineStatus.whisper_cli_ready && activeWhisperModelReady` → `ready`
     - 否则 → `missing`
   - 当 `settings.asr_mode === 'cloud_asr'`：
     - 未选中已启用的 ASR 服务商，或 `base_url` / `model` / `!has_api_key` 任一缺失 → `missing`
     - 若正在测试 → `checking`
     - 若最近一次测试失败（且配置未变） → `failed`
     - 若当前配置指纹 === `verified_provider_fingerprints["asr:" + id].fingerprint` → `ready`
     - 否则 → `unverified`
3. **`llm`（文本模型）**：
   - 若 `settings.llm_skip_mode === true` → `optional`
   - 否则：
     - 未选中已启用的 LLM 服务商，或 `base_url` / `default_model_id` / `!has_api_key` 任一缺失 → `missing`
     - 若正在测试 → `checking`
     - 若最近一次测试失败（且配置未变） → `failed`
     - 若当前配置指纹 === `verified_provider_fingerprints["llm:" + id].fingerprint` → `ready`
     - 否则 → `unverified`

汇总规则：
- `allReady = isDimSatisfied(engines) && isDimSatisfied(asr) && isDimSatisfied(llm)`（`ready` 或 `optional` 视为满足）。
- `pendingCount`：统计 `missing`、`unverified`、`checking` 的维度数；`failedCount`：统计 `failed` 的维度数。

### 2.2 云端连通性安全指纹算法（零明文密钥泄露）
- **后端密钥指纹**：`list_providers` 返回 `LlmProviderDto` / `AsrProviderDto` 时，新增 `api_key_fingerprint: Option<String>` 字段。若 `SecretStore` 中存在非空密钥，则计算 `SHA-256(trimmed_secret)` 并截取前 8 位十六进制字符（如 `"a1b2c3d4"`），否则为 `None`。前端**永远不接触明文密钥**。
- **配置指纹生成**：
  ```text
  fingerprint = join("|", [
    kind,                       // "asr" | "llm"
    providerId.trim(),
    normalizedBaseUrl,          // trim + remove trailing '/'
    modelId.trim(),
    apiKeyFingerprintOrDraft,   // 已保存且未改 Key 时用 dto.api_key_fingerprint；草稿新输入 Key 时标记为 "__draft_unsaved__" 强制重测
    normalizedProxyUrl          // settings.proxy_url?.trim() ?? ""
  ])
  ```
- **持久化**：在 `AppSettings` 中新增 `verified_provider_fingerprints: BTreeMap<String, VerifiedProviderRecord>`（key 为 `"asr:<id>"` 或 `"llm:<id>"`）。
- **自动失效**：当用户编辑服务商的 `base_url`、`model`、`api_key` 或共享的 `proxy_url` 并保存后，当前指纹与已存 `VerifiedProviderRecord.fingerprint` 不一致，状态立即自动退回 `unverified`，必须在测试连通性通过后才更新为 `ready`。

### 2.3 跨视图呈现与门禁行为
1. **左侧栏 `SidebarNav.vue`**：
   - 「模型与引擎（`nav-models`）」右侧固定挂载状态徽章 `data-testid="sidebar-models-badge"`：
     - `allReady === true`：祖母绿圆点 + `已就绪`
     - `failedCount > 0`：玫红圆点 + `异常`
     - 否则：琥珀圆点 + `待配 {pendingCount + failedCount}`
   - 严禁在徽章上使用实心 `var(--accent)` 填充（遵守 `UI-Q5`），字号不小于 `12px`（`text-xs`）。
2. **新建任务页 `NewTaskView.vue`**：
   - 当 `!configStore.readiness.allReady` 时：
     - **仅渲染居中的配置检查门禁卡**（`data-testid="new-task-readiness-gate"`），包含：标题与说明、3 项检查行（基础引擎 / 语音识别 / 文本模型，展示状态胶囊、当前摘要及「去配置 →」或「重试测试」按钮）、底部「重新检测全部」按钮；
     - **完全隐藏**媒体文件拖放区（`media-dropzone`）、任务参数卡、处理流程预览卡与底部 64px 吸底结算栏（保证单屏只存在最多 1 个 `.btn-accent`）。
   - 当 `configStore.readiness.allReady` 时：
     - 检查门禁卡自动消失，完整恢复原有 `NewTaskView` 工作台。

---

## 3. 双宿主模块复用与首次启动引导向导设计

### 3.1 模块化复用边界
将配置 UI 拆分为 3 个独立且高内聚的业务模块组件（位于 `src/components/config-modules/`）：
- `BaseEnginesModule.vue`（Props：`host: 'wizard' | 'workbench'`）
- `AsrConfigModule.vue`（Props：`host: 'wizard' | 'workbench'`）
- `LlmConfigModule.vue`（Props：`host: 'wizard' | 'workbench'`）

辅助共享组件：
- `DownloadChannelBar.vue`：置于下载按钮上方，单行呈现当前通道状态 + `cn` 环境下「国内加速」快捷开关 + 可展开的「调整镜像 / 代理 ▾」内联面板（直接读写 `settings.github_mirror_prefix`、`settings.hf_mirror_base`、`settings.proxy_url`）。
- `EngineImportModal.vue`：统一本地文件导入对话框（`role="dialog"`, `aria-modal="true"`, `useEscapeToClose`），调用原生系统文件选择框并展示压缩包提示与非 Windows `chmod +x` 命令。

`host` 差异仅限外层容器留白与操作按钮降级（在 `wizard` 模式下避免与向导底部「下一步」按钮抢占 `.btn-accent` 预算），内部表单字段、校验逻辑、状态反馈与 Store 操作 100% 同源。

### 3.2 首次启动引导向导（`OnboardingWizard.vue`）
- **触发条件与老用户防打扰**：
  - 应用启动初始化配置完成后，若 `!settings.onboarding_completed`：
    - 若 `readiness.allReady === true` 或 `history.length > 0`（老用户升级场景）：静默调用 `saveSettings({ ...settings, onboarding_completed: true })`，直接进入主工作台，绝不打扰老用户。
    - 否则（全新用户）：展示全屏 `OnboardingWizard.vue`。
  - 支持随时点击右上角「先跳过，稍后再配置」，写入 `onboarding_completed = true` 后进入主工作台（此时 `NewTaskView` 会以配置检查门禁卡接管引导）。
- **5 步线性进度条**：
  1. **选择运行模式**：3 张预设卡片（全能推荐：本地 FFmpeg + 本地 Whisper + 云端 LLM / 纯本地离线：FFmpeg + 本地 Whisper + 跳过 LLM / 纯云端轻量：FFmpeg + 云端 ASR + 云端 LLM），选择后自动写入 `asr_mode` 与 `llm_skip_mode`。
  2. **安装基础引擎**：直接挂载 `<BaseEnginesModule host="wizard" />`。
  3. **配置语音识别 (ASR)**：直接挂载 `<AsrConfigModule host="wizard" />`。
  4. **配置文本模型 (LLM)**：直接挂载 `<LlmConfigModule host="wizard" />`（包含一键切换「暂仅做原文字幕，跳过此步」）。
  5. **就绪总览**：汇总 3 项状态，提供「进入工作台开始创作」主按钮（写入 `onboarding_completed = true` 并跳转 `NewTaskView`）。

---

## 4. 详细业务模块规格

### 4.1 Tab 1: 基础引擎 (`BaseEnginesModule`)
- **内容纯洁性**：仅管理 `FFmpeg`、`ffprobe` 及探测到的硬件编码器摘要；**彻底移除所有 Whisper 模型/引擎项**。
- **顶部下载加速条**：置顶挂载 `<DownloadChannelBar mode="github" />`。
- **操作流**：
  - 「一键下载安装（含 ffprobe）」：调用 `download_asset("ffmpeg-...")`，实时展示百分比、已下载/总大小、阶段文案（下载中 / 校验 SHA-256 / 解压安装中），支持「暂停」与「继续」（`.part` HTTP Range 断点续传）；失败时保留错误信息与「重试」/「切换通道」动作。
  - 「导入本地文件」：打开 `EngineImportModal` 导入 `ffmpeg` 或 `ffprobe`；导入 `ffmpeg` 时后端自动扫描同目录是否存在 `ffprobe`（或 `ffprobe.exe`）并自动关联回写。

### 4.2 Tab 2: 语音识别 ASR (`AsrConfigModule`)
- **顶部单行二选一表单项**：
  - 采用紧凑表单行（`默认语音识别方式` + 行内二选一分段开关 `本地离线 Whisper` | `云端 ASR API`，`data-testid="asr-mode-local"` / `"asr-mode-cloud"`），不占据独立大卡片。
- **本地离线 Whisper 分支**：
  - 顶部置顶 `<DownloadChannelBar mode="both" />`（同时支持 GitHub 镜像与 HuggingFace 镜像）。
  - `whisper-cli` 引擎行：显示当前检测路径、一键下载安装/进度/暂停继续/本地导入按钮，以及执行设备下拉框（`auto` 自动优先 GPU / `cpu_only` 强制 CPU）。
  - 模型来源分段开关：`在线下载模型` | `导入本地 .bin 文件`。
  - **在线下载模型仅保留 3 个主档位**（无额外细分规格折叠列表）：
    1. **极速轻量档**（`base` / `ggml-base-q5_1.bin`，约 59 MB）：适合短视频与快速试听。
    2. **均衡主力档**（`medium` / `ggml-medium-q5_0.bin`，约 539 MB，带「推荐」徽章）：中英日多语种识别准确率与速度最佳平衡。
    3. **旗舰精翻档**（`large-v3`）：提供行内量化规格开关（`q5_0` 1.08 GB | `fp16` 3.09 GB），适合高难度口音与专业精翻。
  - 本地导入 `.bin`：支持文件选择器导入任意本地 GGML `.bin` 模型文件并自动设为当前启用模型。
- **云端 ASR API 分支**：
  - 服务商列表 + 详情配置表单（名称、Base URL、Model、API Key 留空保持不变、最大文件限制、每分钟单价与币种、启用开关）。
  - **语境化代理字段**：在表单内直接展示 `网络代理（共享全局）`，双向绑定 `settings.proxy_url`，下方附说明文字：「用于请求云端 ASR API，与文本模型及下载加速共享同一全局代理设置」。
  - **连通性与时间戳检查**：提供「测试连通性（含时间戳检查）」按钮（`data-testid="test-asr-btn"`）；测试请求优先携带表单当前草稿 `proxy_url`，通过后刷新 `verified_provider_fingerprints` 并变绿就绪。

### 4.3 Tab 3: 文本模型 LLM (`LlmConfigModule`)
- 保留服务商列表、详情配置表单、模型与计价表、Thinking 开关等既有全部能力。
- 在表单中嵌入**语境化代理字段**（共享 `settings.proxy_url`，附说明：「用于请求文本模型 API，与云端 ASR 及下载加速共享同一全局代理设置」）。
- 修改 Base URL / 默认模型 / API Key / 代理后立即使该服务商指纹失效（状态退回 `unverified`），需点击「测试连通性」通过后恢复 `ready`。
- 底部/顶部提供轻量切换条：支持「仅原文字幕模式（跳过文本模型翻译）」，开启后 `llm` 维度状态转为 `optional`，允许仅使用 ASR 跑通流程。

### 4.4 工作流模板节点级 ASR 覆盖
- 在 `PipelineNode` 上新增 `asr_config: Option<AsrNodeConfig>`：
  - `mode_override: Option<AsrMode>`
  - `cloud_provider_id_override: Option<String>`
  - `local_model_override: Option<String>`
- `WorkflowPresetsView.vue` 与 `PipelineStepList.vue` 中选中 `asr` 节点时，右侧停靠栏 `NodeParamsForm.vue` 渲染「ASR 引擎覆盖」区块：
  - 默认选项：`跟随全局默认设置`（`asr_config = null`）；
  - 可切换为自定义覆盖：选择使用 `本地 Whisper（指定已就绪模型）` 或 `云端 ASR（指定已启用服务商）`。
- 费用估算器（`estimator.rs`）、步骤缓存哈希（`hash.rs`）与流水线执行器（`runner.rs`）均以有效解析结果为准。

### 4.5 应用设置净化 (`SettingsView.vue`)
- 保持纯粹应用偏好：界面语言（4 语种）、明暗主题、强调色与 WCAG 实时对比度检验、默认目标语言、任务缓存管理。
- **严禁**在 `SettingsView.vue` 中渲染「模型与引擎」入口卡片、按钮或提示跳转链接。

---

## 5. 前后端数据契约、IPC 与安全/UI 红线

### 5.1 Rust 核心数据契约变更
1. **`AppSettings` (`crates/core/src/models/provider.rs`)**（新增字段全部标记 `#[serde(default)]`）：
   - `onboarding_completed: bool`
   - `llm_skip_mode: bool`
   - `verified_provider_fingerprints: BTreeMap<String, VerifiedProviderRecord>`
2. **`VerifiedProviderRecord` (`crates/core/src/models/provider.rs`)**：
   - `fingerprint: String`
   - `verified_at: String`
   - `timestamp_granularity: Option<TimestampGranularity>`
3. **`AsrNodeConfig` 与 `PipelineNode` (`crates/core/src/models/workflow.rs`)**：
   - `AsrNodeConfig { mode_override: Option<AsrMode>, cloud_provider_id_override: Option<String>, local_model_override: Option<String> }`
   - `PipelineNode` 新增 `#[serde(default)] pub asr_config: Option<AsrNodeConfig>`
4. **DTO 与资产/网络接口 (`src-tauri/src/commands/config.rs`, `assets.rs`, `events.rs`)**：
   - `LlmProviderDto` & `AsrProviderDto` 新增 `pub api_key_fingerprint: Option<String>`
   - `TestProviderRequest` 新增 `#[serde(default)] pub proxy_url: Option<String>`
   - `DownloadableAssetDto`：包含 `id`, `kind`, `display_name`, `tier`, `quantization`, `recommended`, `url`, `sha256`, `size_bytes`, `already_installed`, `partial_bytes`
   - `NetworkRegionDto`：`region: NetworkRegion` (`Cn | Global`), `suggested_github_mirror: Option<String>`, `suggested_hf_mirror: Option<String>`
   - `DownloadProgressEvent`：新增 `phase: DownloadPhase` (`Downloading | Verifying | Extracting | Completed | Paused | Failed`) 与 `error: Option<CoreErrorPayload>`
   - `ImportAssetResultDto`：包含 `engine_status: EngineStatusDto` 与 `auto_linked_ffprobe: bool`

### 5.2 SQLite 向后兼容性
- `app_settings.settings_json` 与 `workflow_presets.nodes_json` 均为 JSON 存储。所有新增结构体字段均带 `#[serde(default)]`，老版本数据库无需 `ALTER TABLE` 即可零错误反序列化。

### 5.3 安全、体积与性能红线
1. **零明文密钥泄露**：`api_key_fingerprint` 仅输出 `SHA-256(key)` 前 8 位 hex；日志、错误提示、`AppSettings` JSON 及前端内存均不保存明文 API Key。
2. **安全解压与强制校验**：所有下载资产必须先通过 SHA-256 校验，再经 `extract_archive_safely` 解压；严格拒绝 `..`、绝对路径及越界路径（防 Zip Slip），Unix 下自动赋予可执行权限 `0o755`。
3. **静默区域探测**：超时上限 `<= 2s`，结果缓存于 `AppState`，绝不阻塞应用冷启动；断网时按系统时区/Locale 优雅回退。
4. **体积红线 (`G4-3`)**：严禁在 `src-tauri/tauri.conf.json` 中配置 `externalBin`；安装包体必须保持 `<= 25 MB`。
5. **UI/UX 与无障碍门禁 (`UI-Q1 ~ Q11` & `UX-G1 ~ G6`)**：
   - 严禁修改 `html` 根字号（保持 `16px`），最小字号 `>= 12px`；
   - 严禁使用 `transition-all` / `transition: all`、`uppercase` / `tracking-wide*`；
   - `<main>` 内单屏可见 `.btn-accent <= 1`；
   - `1024×680`（4 语种）、`1280×800`、`1920×1080` 零水平溢出，顶栏单行 `<= 56px`；
   - `@axe-core/playwright` (`wcag22aa`) 0 `critical` / `serious` 违规；所有模态框支持 `Escape` 关闭与 `role="dialog"`。
