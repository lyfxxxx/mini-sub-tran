# mini-sub-tran ASR 两层解耦架构、分语言路由与本地模型管理设计规范

> **状态**：Approved · Ready for Agent Handoff（两项决策已确认，工作区干净无业务代码改动）  
> **基准代码**：`main@337bff0`（已合入 PR #6 `feat/readiness-asr-onboarding` 与 PR #7 `feat/motion-system`）  
> **工作区 / 分支**：`D:/workspace/mini-sub-tran/.worktrees/feat-asr-decoupled-routing` / `feat/asr-decoupled-routing`  
> **输入基准**：`D:\downloads\mini_sub_tran_asr.md`、`D:\downloads\mini_sub_tran_asr_v3 (1).html`  
> **协同规范**：[ui-design-system.md](../../ui-design-system.md)、[ui-layout-spec.md](../../ui-layout-spec.md)、[ux-design-system.md](../../ux-design-system.md)、[motion-design-system.md](../../motion-design-system.md)、[development-workflow.md](../../development-workflow.md)  
> **流程级别**：`L3`（跨 `crates/core` + `crates/fake-whisper` + `src-tauri` + `src/bindings.ts` + `src/`，独立 Worktree）

---

## 0. 现行基座、改造目标与工程红线

### 0.1 `main@337bff0` 已内置基座（严禁推倒重来）
1. **PR #6（`readiness-asr-onboarding`）**：
   - `src/utils/readiness.ts`：纯函数 5+1 就绪度状态机 + `computeProviderFingerprint`。
   - `src/stores/useConfigStore.ts`：`verified_provider_fingerprints`、`testingProviderIds`、`providerTestErrors`、`confirmProviderVerified`。
   - `src/views/OnboardingWizard.vue`：5 步首次引导向导（`preset` / `engines` / `asr` / `llm` / `summary`）。
   - `src/views/NewTaskView.vue`：居中就绪度拦截门 + `64px` 吸底结算栏。
   - `src/components/NodeParamsForm.vue`：节点级 `PipelineNode.asr_config` 覆盖。
   - `crates/core/src/downloader/region.rs`：静默网络区域探测（<= 2s 总预算，无 IP 检测文案）。
   - `crates/core/src/downloader/transfer.rs`：`ResumableDownloader::download_verified`（Range 断点续传 + SHA-256 + 原子提交）。
2. **PR #7（`motion-system`）**：
   - `src/styles/motion.css`：物理采样 `linear(...)` 弹簧曲线 + `@supports` 回退。
   - 4 个共享动效原语：`AccordionPanel.vue`、`SegmentedControl.vue`、`NumericTick.vue`、`ToastBanner.vue`（支持悬停/聚焦暂停计时）。
   - `scripts/check-ui-standards.mjs`：`UI-Q1~Q6` + `M-Q1` 静态门禁；`e2e/ux-gates.spec.ts`：`M-Q2/Q3/Q5/Q6` 运行时门禁。

### 0.2 改造目标
1. **消除本地/云端全局互斥割裂**：以「底层能力与显式已配置模型池 → 分语言路由消费层」替代旧版互斥开关 `active_asr_mode`。
2. **三层 ASR 路由优先级**：工作流节点覆盖（硬报错） > 分语言路由（可选本地 3 点一致性 Pre-LID，失效安全降级兜底） > 必填多语种兜底模型（唯一决定 `readiness.asr`）。
3. **补齐本地模型全生命周期管理（方案 C）**：精选 3 档推荐（按硬件动态推荐）、远端 `manifest.json` 静默热更新、可配置模型与 `whisper-cli` 下载目录（含可选迁移）、GGML 48 字节头部真实解析、原生 `.bin` 导入/直链下载、「仅移除记录 / 永久删除源文件」双向删除。
4. **修复计费与缓存精度隐患**：实际 ASR 费用按真实命中引擎计算，预估费用与缓存哈希按源语言与分语言路由精准作用域化，路由溯源持久化落库。

### 0.3 不可违背的工程红线
- **Git 与分支**：严禁直接编辑 `main`；全部工作在 `.worktrees/feat-asr-decoupled-routing`（分支 `feat/asr-decoupled-routing`）进行。
- **架构与体积**：
  - `crates/core`（`mini-sub-core`）严禁依赖 `tauri` 或任何 GUI crate（`cargo tree -p mini-sub-core` 零 `tauri`）。
  - `src-tauri/tauri.conf.json` 严禁配置 `externalBin`；三端安装包严格 `<= 25 MB`。
  - 硬件探测严禁引入重型 CUDA/Vulkan SDK；禁止使用已废弃的 `wmic`。
  - `src-tauri/capabilities/default.json` 严禁授予任何 `shell:*` 权限（`src-tauri/src/lib.rs` 单测强制校验）。
- **Tauri-Specta 零漂移铁律**：凡修改任何 `#[specta::specta]` 命令、事件或结构体，必须执行：
  ```powershell
  $env:UPDATE_BINDINGS="1"; cargo test -p mini-sub-tran-app export_typescript_bindings
  ```
  并同步更新 `src/bindings.ts`、`src/api/client.ts` 与 `src/mocks/tauriMock.ts`。
- **凭证与成本透明**：
  - API Key 绝不写入明文日志、错误消息、持久化 JSON 或前端状态。
  - 纯云端模式（无本地探针）**严禁在后台静默发起云端付费请求做语种探测**。
- **UI/UX 与原型裁剪**：
  - 严禁将原型 `mini_sub_tran_asr_v3 (1).html` 中的顶部「原型评测调试栏」或模拟下载定时器带入生产代码。
  - 严禁在 UI 或 i18n 文案中出现“IP 检测 / 地区定位”字样。
  - 单层 `.clarity-card` + 内部 1px 分割线（零卡片套卡片）；`<select>` 保持干净中性底色，不随告警行底色染色。
  - Windows PowerShell 下统一使用 `pnpm.cmd`。

---

## 1. 基于 `main@337bff0` 的审查结论与已确认决策（14 项）

| # | 审查维度 | 原方案 / 原型问题 | 现行源码事实（`main@337bff0`） | 最终定案 |
| :--- | :--- | :--- | :--- | :--- |
| **1** | **防扫描复活（`heal_local_asr` + 迁移标记）** | 原方案 §2.2 仅在 `asr_fallback_model_ref.is_none()` 时迁移，用户删兜底后重启会再次迁移复活 | `src-tauri/src/commands/assets.rs::heal_local_asr`（被 `AppState::init`、`get_engine_status`、`save_settings` 调用）扫描 `{assets_dir}/models` 自动回填 `local_asr.model_path` | 1) `heal_local_asr` 收敛为**仅修复二进制**（`whisper_bin_path` / `cpu_whisper_bin_path`），并识别 `whisper_cli_download_dir`；<br>2) `AppSettings` 新增 `asr_routing_migrated: bool`，仅在 `!asr_routing_migrated` 时于 `AppState::init` 执行一次迁移并立即置 `true` 落盘 |
| **2** | **统一字段命名** | 原方案 §1.1 写 `asr_fallback_model_id`，§2.1 写 `asr_fallback_model_ref` | — | 全栈统一命名为 **`asr_fallback_model_ref: Option<String>`**（`"local:<id>"` \| `"cloud:<provider_id>"`）；保留旧字段（`active_asr_mode`、`active_cloud_asr_id`、`local_asr`）维持 JSON 兼容与引擎路径/后端/线程配置 |
| **3** | **缺少云端提供商删除 IPC** | 原型和 §5 支持删除云端 ASR 并清理 Key 与引用，§4 漏列对应 IPC | `crates/core/src/storage/db.rs` 已有 `delete_asr_provider` / `delete_llm_provider`，但 `src-tauri/src/commands/config.rs` 与 `lib.rs` 未暴露删除命令 | 新增 `delete_provider(kind: ProviderKind, provider_id: String)`：删 DB 记录、删 `SecretStore` 凭证、删 `verified_provider_fingerprints["<kind>:<id>"]`、清理受影响的 `asr_fallback_model_ref` 与 `asr_language_routes` |
| **4** | **【已确认 #1】云端代理模型统一** | 原型 `cloud-modal` 用单服务商 `useProxy` 复选框，而向导用共享代理文本框 | `AsrProviderConfig` 无 `use_proxy` 列；`AppSettings.proxy_url` 为全局共享代理且参与 `computeProviderFingerprint` | **统一沿用全局共享 `proxy_url` 输入框**（`CloudAsrEditorModal` 与 Wizard 云端分支一致），与 `LlmConfigModule.vue`、`DownloadChannelBar.vue`、`TestProviderRequest.proxy_url` 对齐，不改 `asr_providers` 表结构 |
| **5** | **自定义 `.bin` 直链下载校验** | §4 假设 `ResumableDownloader` 可直接下载无 `sha256` 直链 | `crates/core/src/downloader/transfer.rs::download_verified` 强制要求 64 位 `expected_sha256` | 重构 `transfer.rs` 新增 `download_with_validator(..., validator)`：`download_custom_whisper_url` 校验 `https://`（测试允许 `http://127.0.0.1`）与安全 `.bin` 文件名，在 `.part` 上完成 **GGML 48B 头部校验**后才原子提交，失败即删 `.part` |
| **6** | **运行时文件存在性与探针状态** | 原型在模型对象上存 `fileExists` | `evaluateReadiness()` 须保持纯函数同步计算 | 不在 `ConfiguredLocalModel` 持久化易陈旧的 `file_exists`；扩展 `EngineStatusDto` 增加 `local_model_file_exists`、`dedicated_probe_available`、`dedicated_probe_path`、`effective_whisper_cli_dir`、`effective_model_download_dir`、`whisper_cli_version` |
| **7** | **Manifest 探针标记与校验脚本** | §2.5 笼统写“探针条目设为 `featured: false`”，会误隐藏 `fast` 档 `ggml-base-q5_1` | `assets/manifest.example.json` 仅含 5 个模型；`scripts/verify-manifest.mjs` 有严格校验 | 保持 `ggml-base-q5_1` 为 `slot: "fast", featured: true, probe_candidate: true`；`download_dedicated_probe` 将其下载至 `{assets_dir}/probe/ggml-base-q5_1.bin`（不入模型池）。若远端未来提供独立 `probe_candidate: true, featured: false` 条目则优先选用；同步扩展 `scripts/verify-manifest.mjs` |
| **8** | **安全「打开目录」与 `!shell:*` 红线** | 原型与 §5 提供「打开目录」 | `src-tauri/src/lib.rs` 硬断言 `capabilities/default.json` 禁含 `shell:*` | 在 `commands/assets.rs` 新增 `reveal_in_file_manager(path: String)`，仅白名单允许定位 `assets_dir`、`effective_whisper_cli_dir`、`effective_model_download_dir`、`whisper_bin_path`、`cpu_whisper_bin_path`、`configured_local_models[*].path`，调用原生资源管理器 |
| **9** | **硬件探测去 `wmic` 与 4GB 截断** | §2.4 提及 `wmic` | Windows 11 24H2+ 已移除 `wmic`；WMI `AdapterRAM` 为 `u32`（封顶 4GB） | 引入 `sysinfo`（`default-features = false, features = ["system"]`）采 CPU/RAM；Windows 读注册表 `HardwareInformation.qwMemorySize`（64 位 QWORD）+ `DriverDesc`（禁用 `CREATE_NO_WINDOW` 黑框）；macOS arm64 按 `total_ram_mb * 0.6`；Linux 读 `/sys/class/drm/card*/device/mem_info_vram_total`；结果缓存于 `AppState::hardware_profile` |
| **10** | **结构化 `AsrRouteTrace` 持久化** | §3.2 仅称“可选扩展字段” | `node_runs` 表当前 `PRAGMA user_version = 2`，无 `asr_trace_json` 列 | 新增 `PreLidSample` / `AsrRouteDecision` / `AsrRouteTrace` 并加入 `NodeRunRecord`（`#[serde(default)]`）；`db.rs` 执行幂等 `user_version 2 -> 3` 迁移新增 `node_runs.asr_trace_json TEXT` 列 |
| **11** | **Pre-LID WAV 偏移与信号量防死锁** | §3.1 假定固定 44 字节头；§3.2 未明确信号量释放时机 | FFmpeg WAV 可能含 `LIST` 元数据块；`local_whisper_sem` 默认 permits = `1` | 1) `lid.rs` 复用 RIFF chunk 遍历逻辑解析真实 `data` 偏移并验证 `16kHz / 16-bit / mono PCM`；<br>2) `runner.rs::execute_asr_step` 将 Pre-LID 放在独立作用域内获取并**立即 drop** `local_whisper_sem` 许可后再解析并获取主 ASR 许可 |
| **12** | **缓存哈希签名与语种归一化** | §3.2 直接改 `compute_node_config_hash` 会影响纯函数 `compute_invalidated_from` | `compute_invalidated_from` 无 `AppSettings` 依赖，调用 5 参数版本 | 保留 5 参数 `compute_node_config_hash`，新增 `compute_node_config_hash_with_asr_routing(..., asr_routing_sig: Option<&str>)` 供 `runner.rs` 调用；统一 `normalize_route_lang_key`（`zh-CN`→`zh`、`ja-JP`→`ja`、`auto`→`None`）；存在非 noop 节点覆盖时忽略全局路由变化 |
| **13** | **节点覆盖下拉 & 计费上下文** | §3.2 未覆盖 `NodeParamsForm.vue` 与 `PricingContext` 扩展 | `NodeParamsForm.vue` 仅列 `downloadCatalog` 已安装模型；`estimate_task_cost` 无 `source_language` 参数 | `NodeParamsForm.vue` 改读 `configured_local_models`；`resolve_local_model_override` 优先按 `ConfiguredLocalModel.id` 匹配；`PricingContext` 扩展 `asr_fallback_pricing` + `asr_route_pricings`；`estimate_task_cost` 增加 `source_language: Option<String>`；`runner.rs` 实际费用改按实际 `selection` 计算 |
| **14** | **【已确认 #2】Wizard Step 3 必选门禁 + PR #7 动效合规** | 原方案需对齐 PR #7 `G3-MOTION` 与现有 E2E | `onboarding.spec.ts` / `readiness-onboarding.spec.ts` 原先允许跳过 Step 3 直接浏览总览 | 1) **Wizard Step 3「下一步」按必选条件放行**：仅当 `readiness.asr.status === 'ready'`（本地：`whisper-cli` 就绪且至少 1 个有效本地模型；云端：至少 1 个已通过时间戳校验的云端 ASR）时解锁 `wizard-next-btn`，添加首个有效模型自动绑定兜底；右上角 `wizard-skip-btn` 始终可用；<br>2) 5 个新弹窗全部包裹 `<Transition name="modal">`，接 `useEscapeToClose`、`role="dialog"`、`aria-modal="true"`、`:aria-labelledby`；复用 `SegmentedControl.vue`、`AccordionPanel.vue`、`.progress-track-scale`、`.progress-shimmer` |

---

## 2. 总体架构：两层解耦模型与状态机

```text
┌─────────────────────────────────────────────────────────────────────────┐
│ 层级一：底层能力层（纯云端用户可全空跳过，未安装呈中性态，无告警底色）      │
│  • whisper-cli 推理引擎（下载目录可选 + 加速后端 auto / cpu_only）       │
│  • AUTO 语种预探测探针（可选非必要：智能复用官方轻量多语种模型 / 专属探针） │
├─────────────────────────────────────────────────────────────────────────┤
│ 层级二：显式「已配置模型」池（唯一事实来源，禁止扫描目录隐式复活）          │
│  • configured_local_models: Vec<ConfiguredLocalModel>（在线下载/本地导入）│
│  • asr_providers: Vec<AsrProviderConfig>（手动 12 列云端 API + 指纹校验） │
├─────────────────────────────────────────────────────────────────────────┤
│ 层级三：分语言配置（路由消费层 & readiness.asr 的唯一校验源）              │
│  • asr_fallback_model_ref（必填 · 硬约束，唯一决定全局语音识别就绪度）    │
│  • asr_auto_pre_detect（3 点一致性 Pre-LID，混语/低置信度一律回退兜底）   │
│  • asr_language_routes（可选，行内非阻塞告警，失效安全降级至兜底）         │
└─────────────────────────────────────────────────────────────────────────┘
```

### 2.1 三层 ASR 路由优先级
1. **工作流节点覆盖（`PipelineNode.asr_config`）**：最高优先级；显式覆盖目标缺失/禁用时保持**硬报错**，禁止静默切换计费端点。
2. **分语言路由（`AppSettings.asr_language_routes[lang]`）**：
   - 显式源语言（`task.source_language != None`）→ `normalize_route_lang_key` 查表。
   - `AUTO`（`task.source_language == None`）→ 仅当 `asr_auto_pre_detect == true` 且存在启用规则且本地探针就绪时执行 **3 点一致性 Pre-LID**；仅判定 `Single { lang, .. }` 才查表；`Mixed` / `Uncertain` 直接走兜底。
   - 命中规则但目标不可用（缺 `whisper-cli`、`.bin` 丢失、云端未验证/禁用）→ **安全降级至兜底模型**并写入 `asr_trace` 与 `log_summary`。
3. **兜底模型（`AppSettings.asr_fallback_model_ref`）**：最终保障。

### 2.2 全局就绪度状态机（`readiness.asr`）
严格只检查 `asr_fallback_model_ref` 合法性（单语言规则失效绝不阻塞全局就绪）：
- 未设置或目标不在已配置池 → `missing`
- 指向本地 `local:<id>`：`!engineStatus.whisper_bin_available` 或 `!engineStatus.local_model_file_exists[id]` → `missing`；否则 → `ready`
- 指向云端 `cloud:<id>`：提供商缺失/禁用/缺必填项（`base_url`/`model`/`api_key`）→ `missing`；探测中 → `checking`；最近失败 → `failed`；指纹匹配 `verified_provider_fingerprints["asr:" + id]` → `ready`；否则 → `unverified`

### 2.3 `whisper-cli` 缺失时的全链路联动规则
| 模块 | 表现与约束 |
| :--- | :--- |
| **卡片一 · 引擎与探针** | `whisper-cli` 显示中性灰「未安装」（无告警底色），提供下载/导入与更改下载位置；探针区置灰禁用。 |
| **卡片二 · 已配置模型** | **不展示全局缺失告警横幅**；禁用「在线下载本地模型」与「导入本地模型 (.bin)」；存量本地模型仍可见，仅在对应本地行标琥珀底色 + `缺少 whisper-cli` + 行内「安装引擎」按钮，并允许正常删除；云端 API 不受影响。 |
| **卡片三 · 分语言配置** | 兜底与所有语言规则下拉中**本地 `<optgroup>` 下所有 `<option>` 严格 `disabled`**；若历史已绑本地兜底，不静默清空，原位标红并阻塞就绪；若历史已绑语言规则为本地，行内标琥珀降级提示，不阻塞就绪；`AUTO` 预探测开关置灰禁用。 |

---

## 3. 核心数据结构与后端契约

### 3.1 `crates/core/src/models/provider.rs` 增量定义
```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum LocalModelSource {
    Managed,
    Imported,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum WhisperModelArch {
    Multilingual,
    EnglishOnly,
    #[default]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct ConfiguredLocalModel {
    pub id: String,
    pub display_name: String,
    pub file_name: String,
    pub path: String,
    pub size_bytes: u64,
    pub source: LocalModelSource,
    pub quantization: String,
    pub arch: WhisperModelArch,
    #[serde(default)]
    pub official_tier: Option<String>,
}

fn default_true() -> bool { true }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct AsrLanguageRoute {
    pub model_ref: String, // "local:<id>" | "cloud:<provider_id>"
    #[serde(default = "default_true")]
    pub lock_detected_language: bool,
    #[serde(default = "default_true")]
    pub enabled: bool,
}
```
`AppSettings` 增量字段（全部带 `#[serde(default)]`）：
- `pub asr_routing_migrated: bool`（默认 `false`）
- `pub whisper_cli_download_dir: Option<String>`（空则 `{assets_dir}/whisper`）
- `pub model_download_dir: Option<String>`（空则 `{assets_dir}/models`）
- `pub dedicated_probe_model_path: Option<String>`（专属探针路径，绝不写入 `configured_local_models`）
- `pub configured_local_models: Vec<ConfiguredLocalModel>`
- `pub asr_fallback_model_ref: Option<String>`
- `pub asr_auto_pre_detect: bool`（`#[serde(default = "default_true")]`）
- `pub asr_language_routes: BTreeMap<String, AsrLanguageRoute>`

### 3.2 `crates/core/src/models/task.rs` 与 SQLite `user_version 2 -> 3`
```rust
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct PreLidSample {
    pub position_label: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub detected_lang: String,
    pub probability: f32,
    pub rms_dbfs: f32,
    pub shifted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum AsrRouteDecision {
    NodeOverride,
    LanguageRoute,
    MixedFallback,
    DegradedFallback,
    DefaultFallback,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct AsrRouteTrace {
    pub decision: AsrRouteDecision,
    pub resolved_model_ref: Option<String>,
    pub engine_display: String,
    pub engine_path: String,
    pub lang_param: Option<String>,
    pub pre_lid_summary: String,
    pub degraded_reason: Option<String>,
    #[serde(default)]
    pub samples: Vec<PreLidSample>,
}
```
- `NodeRunRecord` 增量字段：`#[serde(default)] pub asr_trace: Option<AsrRouteTrace>`。
- `db.rs` 在 `init_schema_and_seed` 中幂等执行 `user_version 2 -> 3`：检查 `PRAGMA table_info(node_runs)`，若无 `asr_trace_json` 则 `ALTER TABLE node_runs ADD COLUMN asr_trace_json TEXT;`，更新 `PRAGMA user_version = 3;`。

### 3.3 GGML 48 字节头部解析（`crates/core/src/asr/ggml.rs`）
- Little-Endian 读取前 48 字节：
  - `0..4`: `magic == 0x67676d6c`（`'ggml'`），失败返回 `CoreError::InvalidWorkflow("invalid GGML model header")`。
  - `4..8`: `n_vocab` (`i32`)：`51864` → `EnglishOnly`；`>= 51865` → `Multilingual`；其余 → `Unknown`。
  - `44..48`: `ftype` (`i32`)：映射 `0->FP32`、`1->FP16`、`2->Q4_0`、`3->Q4_1`、`7->Q8_0`、`8->Q5_0`、`9->Q5_1`、`10..14->Q2_K..Q6_K`，未知时回退文件名正则或 `"GGML"`。
- `infer_official_tier(file_name)`：严格白名单仅匹配 `ggml-(base|small|medium|large-v3-turbo|large-v3)[.en][-q<digits_or_underscore>].bin`；社区微调（如 `kotoba`、`belle`）必须返回 `None`。

### 3.4 轻量硬件探测（`crates/core/src/system/hardware.rs`）
- `HardwareProfileDto { detected, tier_label, cpu_model, cpu_cores, gpu_summary, vram_mb: Option<u64>, has_gpu_accel, total_ram_mb, recommended_slot: Option<String> }`
- 推荐矩阵：
  - `!detected` → `None`（回退清单默认）
  - `total_ram_mb <= 9_216 || !has_gpu_accel` → `Some("fast")`
  - `vram_mb >= 8_192 || (is_apple_silicon && total_ram_mb >= 24_576)` → `Some("flagship")`
  - 其余 → `Some("balanced")`
- 平台实现：
  - CPU/RAM：`sysinfo = { version = "0.33", default-features = false, features = ["system"] }`。
  - macOS arm64：Metal 统一内存，`vram_mb = total_ram_mb * 0.6`。
  - Windows：无窗口调用 `reg query HKLM\SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318} /s /v DriverDesc` 与 `HardwareInformation.qwMemorySize`（64 位 QWORD，避免 32 位 `AdapterRAM` 4GB 截断）。
  - Linux：扫描 `/sys/class/drm/card*/device/mem_info_vram_total` + `lspci` 回退。

### 3.5 Manifest v2 静默热更新（`crates/core/src/downloader/manifest.rs`）
- `AssetEntry` 增量字段（全部 `#[serde(default)]`）：`slot: Option<String>`、`featured: bool`、`recommended: bool`、`quantization: Option<String>`、`params_label: Option<String>`、`min_whisper_cli_version: Option<String>`、`probe_candidate: bool`、`display_titles: BTreeMap<String, String>`、`descriptions: BTreeMap<String, String>`。
- 首帧读 `{assets_dir}/manifest_cache.json`（通过 `validate_manifest_entries`）> `builtin_manifest()`。
- 后台刷新：`refresh_remote_manifest(assets_dir, mirrors, remote_url, force)`，24h TTL、3s 超时、复用镜像/代理、全部条目校验 64 位小写 hex `sha256` 后原子写回缓存，失败静默忽略。
- `filter_manifest_for_whisper_version(manifest, cli_version)`：仅在 `cli_version` 可解析为 `major.minor.patch` 时过滤不兼容条目。

### 3.6 多点一致性 Pre-LID（`crates/core/src/asr/lid.rs`）
- **探针选择**：要求 `whisper_cli` 可用；优先复用 `configured_local_models` 中 `official_tier ∈ {"base", "small"}` 且 `arch == Multilingual` 且文件存在者；其次 `dedicated_probe_model_path`；**绝不自动选用外部导入未知 `.bin`**。
- **WAV 解析与滑窗**：复用 RIFF chunk 遍历逻辑定位真实 `data` 偏移并验证 `16kHz / 16-bit / mono PCM`。`< 45s` 取中段 1 段（最长 20s）；`>= 45s` 取 `15% / 50% / 80%` 三段各 20s；静音阈值 `-45 dBFS`，以 2s 步长滑动最多 `±10s`。
- **判决阈值**：
  - 有效点检出 `>= 2` 种语种且次要语种最高置信度 `>= 0.70` → `Mixed`
  - 有效点语种一致且多点均置信度 `>= 0.80`（单点 `>= 0.85`）→ `Single { lang, avg_prob }`
  - 其余 → `Uncertain`
- **防死锁**：`runner.rs` 在独立作用域获取并立即释放 `local_whisper_sem` 运行 Pre-LID 后，再解析与获取主 ASR 信号量。
- **离线替身**：`crates/fake-whisper/src/main.rs` 支持 `-dl` 与 `FAKE_WHISPER_DL_SEQUENCE`（如 `ja:0.97,ja:0.95,ja:0.96`）。

---

## 4. IPC 与安全契约（`src-tauri`）

| Command | 签名 / 返回 | 核心职责与安全约束 |
| :--- | :--- | :--- |
| `get_hardware_profile` | `() -> HardwareProfileDto` | 首次探测并缓存于 `AppState::hardware_profile` |
| `refresh_remote_manifest` | `(force: bool) -> Vec<DownloadableAssetDto>` | 静默刷新远端 `manifest.json` 并返回最新目录 |
| `validate_storage_dir` | `(dir_path: String) -> DirCheckDto` | 写/删零字节探针校验写权限 + 返回剩余可用字节 |
| `update_storage_dir` | `(target: "model" \| "cli", new_dir: String, migrate_existing: bool) -> EngineStatusDto` | 有活跃下载时拒绝；支持跨盘 copy+verify+remove 迁移（`cli` 需连同同目录依赖 DLL/dylib 一并迁移） |
| `inspect_ggml_model` | `(file_path: String) -> GgmlHeaderInfo` | 前端选择 `.bin` 时实时解析 48B 头部预览 |
| `import_local_whisper_model` | `(file_path: String, display_name: Option<String>) -> ConfiguredLocalModel` | 校验 GGML 头并入池（不覆盖已有兜底；无兜底时自动绑定） |
| `download_custom_whisper_url` | `(url: String, display_name: Option<String>) -> ConfiguredLocalModel` | 仅允许 `https://`（测试允许 `http://127.0.0.1`）；走 `download_with_validator` 校验 GGML 头后入池 |
| `delete_configured_local_model` | `(model_id: String, delete_source_file: bool) -> EngineStatusDto` | 有运行中任务占用时拒绝删源文件；自动清理受影响兜底/路由引用 |
| `delete_provider` | `(kind: ProviderKind, provider_id: String) -> ()` | 删 DB 行、清 `SecretStore`、删指纹记录、清理受影响 ASR 引用 |
| `download_dedicated_probe` | `() -> EngineStatusDto` | 下载 `probe_candidate` 模型至 `{assets_dir}/probe/`（不入模型池） |
| `delete_dedicated_probe` | `() -> EngineStatusDto` | 物理删除专属探针并清空 `dedicated_probe_model_path` |
| `reveal_in_file_manager` | `(path: String) -> ()` | 白名单校验路径（仅限 `assets_dir` / 引擎/模型目录 / 已登记文件），调用 OS 资源管理器（不启 `shell:*`） |
| `estimate_task_cost`（扩展） | `(duration_ms, snapshot, source_language: Option<String>) -> TaskCostSummary` | 联动分语言路由单价 |

`EngineStatusDto` 增量字段：
- `local_model_file_exists: BTreeMap<String, bool>`
- `dedicated_probe_available: bool`
- `dedicated_probe_path: Option<String>`
- `effective_whisper_cli_dir: String`
- `effective_model_download_dir: String`
- `whisper_cli_version: Option<String>`

---

## 5. 前端 UI、动效与无障碍契约

### 5.1 工作台 `AsrConfigModule.vue`（`host === 'workbench'`）
三张同级单层 `.clarity-card` 纵向分区（无二级子页签）：
1. **顶部状态条**：反映 `readiness.asr`（唯一由兜底决定）。
2. **卡片一 · 本地推理引擎与语种探针**：Row 1 `whisper-cli`（中性灰未安装态、更改位置、打开目录、下载/导入、加速后端下拉）；Row 2 `AUTO` 语种预探测探针（可选非必要、智能复用/下载/删除专属探针）。
3. **卡片二 · 已配置模型**：头部 `SegmentedControl`（`全部 / 本地 / 云端`）+ 3 按钮（在线下载本地模型、导入本地模型、新增云端 API）；统一列表展示 GGML 标签、绑定标签、路径/URL/大小与操作；缺失 `whisper-cli` 时无全局横幅，仅本地行标缺。
4. **卡片三 · 分语言配置**：兜底模型（必填硬约束，缺 `whisper-cli` 时本地 `<option>` 全部 `disabled`）、`AUTO` 3 点预探测开关、4 列按语言路由表（源语言、指定已配置模型、AUTO 探测命中后 + `AccordionPanel` 可展开说明、启用开关 + 删除）。

### 5.2 首次引导向导 Step 3（`AsrConfigModule.vue`, `host === 'wizard'`）
- 保留「本地离线 / 云端 API」分段切换与零预设手动表单，隐藏「探针」与「分语言配置」。
- 本地分支：步骤 1 安装 `whisper-cli`（支持更改位置）；步骤 2 并列双入口卡（在线下载推荐模型 / 导入本地模型）+ 已配置本地模型清单（含 `默认兜底` 标签与双向删除）。
- 云端分支：统一使用全局共享 `proxy_url` 输入框。
- **门禁（已确认 #2）**：Step 3 底部 `wizard-next-btn` 仅在 `readiness.asr.status === 'ready'` 时启用；添加首个有效模型自动绑定兜底解锁下一步；右上角 `wizard-skip-btn` 始终可用。

### 5.3 5 个独立模态弹窗（`src/components/config-modules/asr-modals/`）
全部包裹 `<Transition name="modal">`，使用 `useEscapeToClose`、`role="dialog"`、`aria-modal="true"`、`:aria-labelledby`（满足 `M-Q5 <= 220ms` 与 Axe `wcag22aa`）：
1. `DownloadWhisperModelsModal.vue`（下载目录行 + 本机硬件摘要条 + 静默下载源条 + 精选 3 档含 `large-v3` `Q5_0 / FP16` 切换）
2. `StorageDirModal.vue`（`model` / `cli` 双目标 + 写权限探针与剩余空间 + 仅更改新位置 / 一并迁移）
3. `ImportLocalModelModal.vue`（双 Tab：系统原生 `.bin` 文件选择 + GGML 头部预览 / 粘贴 `.bin` 直链下载）
4. `CloudAsrEditorModal.vue`（12 列纯手动表单 + 全局共享 `proxy_url` + 强制时间戳连通性测试）
5. `DeleteConfiguredModelModal.vue`（受影响绑定提醒；本地模型默认「仅移除记录保留文件」/ 可选「永久删除源文件」）

### 5.4 门禁红线
- `G3-UI`：字号 `>= 12px`、零 `transition-all` / `transition: all`、模板零 `uppercase` / `tracking-wide*`、单屏 `main .btn-accent:visible <= 1`、数字/体积/时间/费用统一 `.tabular-nums`。
- `G3-MOTION`：复用 `motion.css` 原语，弹窗 `<= 220ms`，进度条统一 `scaleX()` + `.progress-shimmer`，运行圆点用 `.animate-status-pulse`。
- `i18n`：`zh-CN` / `zh-TW` / `en-US` / `ja-JP` 4 语种键 100% 对齐。
