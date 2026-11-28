# Phase 2: 双轨 ASR、可自定义线性 LLM 流水线与费用/缓存引擎 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 在 `mini-sub-core` 内实现离线可测的断点续传+国内镜像下载器、双轨 ASR（云端分片时间戳接口 + 本地 `whisper-cli` 托管）、可自定义线性 LLM 流水线（双层 Prompt、前缀缓存友好拼装、智能断句、对齐拆批重试、两轮反思、任务快照级联重跑）、三阶段费用/Token/缓存命中率核算，以及本地串行+云端并发调度器。

**Architecture:** 全部网络和本地推理通过 `127.0.0.1:0` 本地 `axum` Mock 服务和 `crates/fake-whisper` 测试替身在单进程内完成全链路集成验证，零外网、零真实 API Key、零真实大模型下载即可跑通全部门槛用例。

**Tech Stack:** Rust (`reqwest` streaming + proxy, `axum` dev-dep for local mock servers, `tokio::sync::Semaphore`, `sha2`), `crates/fake-whisper` binary.

**Spec:** [2026-11-28-mini-sub-tran-design.md](file:///d:/workspace/mini-sub-tran/docs/superpowers/specs/2026-11-28-mini-sub-tran-design.md)

## Global Constraints

- 云端 ASR 强制要求返回至少句级时间戳（`verbose_json` / `srt` / `vtt`），纯文本端点必须在连通测试和运行时返回 `CoreError::UnsupportedAsrNoTimestamps`。
- LLM 节点默认关闭思考模式；智能断句与纠错默认非思考低温度；底层锁定输出 JSON/行号协议，用户仅编辑业务提示词。
- 同节点所有批次请求的静态前缀（系统指令 + 输出协议 + 全局术语/背景）必须**字节完全一致**并位于 `messages[0]` 最前，最大化命中服务端 Prompt Caching。
- 本地 Whisper 与硬字幕烧录在调度器中强制单槽串行；云端 ASR 与 LLM 批次受控并发（默认 3）。
- 手工校对层独立于 `cache[0..N]`，重跑流水线前需显式通过 `allow_overwrite_proofread: bool` 确认，否则返回保护错误。

## Review Focus

以下 5 类高风险失效模式由本阶段门槛用例显式钉死：
1. **云端 ASR 超 25 MB 自动分片与边界去重**：测试中将分片阈值参数化为小值（如 `64 KB`），验证多片上传后时间戳全局偏移准确、重叠边界字幕不重复不丢失 → 钉死在 Task 2 `g2_2_cloud_asr_chunks_large_audio_and_rejects_text_only`。
2. **LLM 漏行/合并行/Markdown 包裹 JSON 容错**：Mock LLM 故意返回缺 ID、多 ID 或 ` ```json ` 包裹内容，验证自动拆小批次重试直至单句兜底，绝不静默错位 → 钉死在 Task 3 `g2_3_llm_alignment_retries_and_splits_batches_without_shifting_timestamps`。
3. **Token、思考 Token 与多厂商缓存命中字段兼容**：同时覆盖 OpenAI `prompt_tokens_details.cached_tokens`、DeepSeek `prompt_cache_hit_tokens`、缺失缓存字段（绝不伪造 `0%`）以及 `reasoning_tokens` 和未配单价模型 → 钉死在 Task 5 `g2_5_cost_three_stage_precision_and_cache_hit_metrics`。
4. **Prompt 前缀字节一致性（保证高缓存命中率）**：Mock LLM 记录同一节点第 1..N 批请求的 `messages[0].content`，断言所有批次字节完全相同 → 钉死在 Task 3 `test_static_prefix_is_byte_identical_across_batches`。
5. **下载器中途断流续传与哈希损坏拒绝**：Mock 下载服务器在 50% 字节主动断开连接，验证 HTTP `Range` 断点续传成功；注入错误字节验证 SHA-256 校验拦截且不覆盖旧版本文件 → 钉死在 Task 1 `g2_1_downloader_resumes_range_verifies_sha256_and_resolves_cn_mirror`。

---

## File Structure

- Modify: `Cargo.toml` — 追加 `crates/fake-whisper` 到 workspace members
- Create: `crates/fake-whisper/Cargo.toml` & `crates/fake-whisper/src/main.rs` — 轻量测试替身（支持进度 stderr、词级 JSON 输出、模拟 Vulkan 启动失败码、取消响应）
- Create: `crates/core/src/downloader/{mod,manifest,transfer}.rs` — `manifest.json` 解析、国内镜像/代理 URL 解析、Range 断点续传与 SHA-256 校验
- Create: `crates/core/src/asr/{mod,trait_def,cloud,local}.rs` — 双轨 ASR 统一抽象、云端分片与时间戳校验、本地 `whisper-cli` 调度与 Vulkan→CPU 回退
- Create: `crates/core/src/llm/{mod,prompt,client,align,smart_split}.rs` — 双层 Prompt 构建、OpenAI 兼容请求与 usage/cache 解析、行号对齐拆批重试、智能断句词级时间戳回映射
- Create: `crates/core/src/cost/{mod,estimator}.rs` — 三阶段费用/Token/缓存命中率精算引擎
- Create: `crates/core/src/pipeline/{mod,hash,runner,scheduler}.rs` — 节点哈希与失效传播、流水线执行器（暂停/取消/级联重跑/校对覆盖保护）、资源隔离并发调度器
- Create: `crates/core/tests/support/{mock_http,fake_whisper}.rs` — 本地 `127.0.0.1:0` Mock HTTP 服务器与 `fake-whisper` 定位器
- Create: `crates/core/tests/gate_phase2_pipeline.rs` — Phase 2 全部门槛用例（`G2-1`～`G2-6`）
- Modify: `scripts/verify.ps1` & `scripts/verify.sh` — 接入 `-Phase 2` 门禁检查

---

### Task 1: 断点续传下载器、国内镜像解析与本地 Mock HTTP 基础夹具

**Files:**
- Create: `crates/core/src/downloader/mod.rs`
- Create: `crates/core/src/downloader/manifest.rs`
- Create: `crates/core/src/downloader/transfer.rs`
- Create: `crates/core/tests/support/mock_http.rs`

**Interfaces:**
- Consumes: `CoreError`, `CancellationToken`
- Produces:
  - `AssetManifest`, `AssetEntry { id, platform, arch, backend, url, sha256, size_bytes }`
  - `MirrorConfig { github_mirror_prefix: Option<String>, hf_mirror_base: Option<String>, proxy_url: Option<String> }`
  - `resolve_asset_url(original_url: &str, mirrors: &MirrorConfig) -> String`（支持 GitHub 前缀镜像与 HF → `hf-mirror.com` / 自定义镜像替换）
  - `ResumableDownloader::download_verified(url: &str, dest: &Path, expected_sha256: &str, proxy: Option<&str>, cancel: CancellationToken, on_progress: impl Fn(u64, u64)) -> CoreResult<()>`
  - `MockServer::start()`（测试夹具：绑定 `127.0.0.1:0`，提供可编程的下载/LLM/ASR Mock 路由）

- [ ] **Step 1: Write failing tests (`g2_1_downloader_resumes_range_verifies_sha256_and_resolves_cn_mirror`)**
  断言：
  1. `resolve_asset_url` 正确把 `https://github.com/...` 重写为镜像前缀，把 `https://huggingface.co/...` 重写为 `https://hf-mirror.com/...`；
  2. Mock 服务首次传输到 50% 主动断流，第二次请求携带 `Range: bytes=<half>-` 续传拼接完成并通过 SHA-256 校验；
  3. 篡改 1 字节后返回 `CoreError::DownloadIntegrityFailed` 且已有合法目标文件不被破坏。

- [ ] **Step 2: Run test to verify failure**
  Run: `cargo test -p mini-sub-core downloader::`
  Expected: FAIL.

- [ ] **Step 3: Implement `manifest.rs`, `transfer.rs`, and `mock_http.rs` base**
  下载写入 `<dest>.part`，存在 `.part` 时自动探测已下载长度并发送 `Range: bytes=<len>-`；校验 SHA-256 通过后原子 `rename`；客户端严格采用流式 `bytes_stream()` 写盘，不将大文件整块载入内存。

- [ ] **Step 4: Run tests to verify pass & commit**
  Run: `cargo test -p mini-sub-core downloader::`
  Expected: PASS.
  Commit: `git add crates/core/src/downloader crates/core/tests/support/mock_http.rs && git commit -m "feat(core): add resumable SHA-256 downloader with China mirror support"`

---

### Task 2: `fake-whisper` 测试替身与双轨 ASR（云端分片 + 本地 `whisper-cli`）

**Files:**
- Modify: `Cargo.toml`
- Create: `crates/fake-whisper/Cargo.toml`
- Create: `crates/fake-whisper/src/main.rs`
- Create: `crates/core/src/asr/mod.rs`
- Create: `crates/core/src/asr/trait_def.rs`
- Create: `crates/core/src/asr/cloud.rs`
- Create: `crates/core/src/asr/local.rs`
- Create: `crates/core/tests/support/fake_whisper.rs`

**Interfaces:**
- Consumes: `extract_audio`, `compress_audio_for_cloud`, `SubtitleDocument`, `AsrProviderConfig`, `LocalAsrConfig`
- Produces:
  - `TimestampGranularity` (`Word`, `Segment`)
  - `AsrOutput { document: SubtitleDocument, detected_language: Option<String>, granularity: TimestampGranularity, backend_used: String, duration_ms: u64 }`
  - `trait AsrEngine: Send + Sync { async fn transcribe(&self, audio_wav: &Path, source_lang: Option<&str>, cancel: CancellationToken, on_progress: ProgressCb) -> CoreResult<AsrOutput>; }`
  - `CloudAsrClient::test_connectivity(&self) -> CoreResult<TimestampGranularity>`（验证连通性并拒绝仅返回纯文本 `{"text":"..."}` 的端点）
  - `CloudAsrClient::with_chunk_limit_bytes(limit: u64)`（默认 24 MB，测试可下调为 64 KB）
  - `LocalWhisperEngine::new(vulkan_bin: Option<PathBuf>, cpu_bin: PathBuf, model_path: PathBuf, threads: u32)`（Vulkan 启动失败自动回退 `cpu_bin`）

- [ ] **Step 1: Write failing tests for Cloud ASR chunking/text-only rejection and Local Whisper Vulkan fallback**
  在 `asr/cloud.rs` 与 `asr/local.rs` 中断言：
  1. Mock 返回纯文本 `{"text":"hello"}` → `test_connectivity` 与 `transcribe` 返回 `Err(CoreError::UnsupportedAsrNoTimestamps)`；
  2. Mock 返回 `verbose_json` 词级时间戳 → 正确解析 `has_word_timestamps = true` 与 `detected_language`；
  3. 音频超分片阈值切分 3 片（带 1s 重叠）→ 合并后时间戳单调递增、总条数无重复；
  4. `fake-whisper` 通过环境变量 `FAKE_WHISPER_FAIL_VULKAN=1` 模拟 Vulkan 启动报错 → `LocalWhisperEngine` 自动切换到 `cpu_bin` 成功产出词级时间戳并上报 `backend_used = "cpu"`。

- [ ] **Step 2: Run tests to verify failure**
  Run: `cargo test -p mini-sub-core asr::`
  Expected: FAIL.

- [ ] **Step 3: Implement `crates/fake-whisper` and `crates/core/src/asr/*`**
  云端上传直接从磁盘流式构建 multipart（避免整文件读入内存）；`LocalWhisperEngine` 通过 `tokio::process::Command` 执行 `whisper-cli -ojf` 解析词级 JSON 时间戳并支持 `CancellationToken` 杀死子进程。

- [ ] **Step 4: Run tests to verify pass & commit**
  Run: `cargo build -p fake-whisper && cargo test -p mini-sub-core asr::`
  Expected: PASS.
  Commit: `git add Cargo.toml crates/fake-whisper crates/core/src/asr crates/core/tests/support/fake_whisper.rs && git commit -m "feat(core): add dual-track Cloud and Local Whisper ASR with fake-whisper test double"`

---

### Task 3: 双层 Prompt（前缀缓存友好）、OpenAI LLM 客户端、对齐拆批重试与智能断句

**Files:**
- Create: `crates/core/src/llm/mod.rs`
- Create: `crates/core/src/llm/prompt.rs`
- Create: `crates/core/src/llm/client.rs`
- Create: `crates/core/src/llm/align.rs`
- Create: `crates/core/src/llm/smart_split.rs`

**Interfaces:**
- Consumes: `SubtitleDocument`, `LlmProviderConfig`, `LlmModelConfig`, `LlmNodeConfig`, `TokenUsage`
- Produces:
  - `build_dual_layer_messages(node: &LlmNodeConfig, global_context: Option<&str>, target_lang: &str, batch_cues: &[SubtitleCue], prev_context: &[SubtitleCue]) -> Vec<ChatMessage>`（静态系统前缀置于 `messages[0]` 且同节点跨批次字节恒定）
  - `LlmBatchResult { outputs: HashMap<u32, String>, usage: TokenUsage, retries: u32 }`
  - `LlmClient::execute_node(doc: &SubtitleDocument, node: &LlmNodeConfig, ...) -> CoreResult<(SubtitleDocument, NodeTelemetry)>`（支持单轮直出与两轮反思 `TwoPassReflection`，自动拆批重试与单句兜底）
  - `run_smart_split(doc: &SubtitleDocument, node: &LlmNodeConfig, client: &LlmClient, ...) -> CoreResult<(SubtitleDocument, SmartSplitOutcome)>`（`SmartSplitOutcome::Applied` 或 `SmartSplitOutcome::SkippedNoWordTimestamps`）

- [ ] **Step 1: Write failing unit & mock-server tests in `crates/core/src/llm/*`**

```rust
#[test]
fn static_prefix_is_byte_identical_across_batches() {
    let m1 = build_dual_layer_messages(&node, Some("术语: Rust"), "zh-CN", &batch1, &[]);
    let m2 = build_dual_layer_messages(&node, Some("术语: Rust"), "zh-CN", &batch2, &tail1);
    assert_eq!(m1[0].content, m2[0].content);
    assert!(m1[0].content.contains("JSON")); // locked output protocol present
}

#[tokio::test]
async fn alignment_splits_batch_and_retries_when_llm_drops_line_ids() {
    // Mock server drops 1 ID on batch size >= 4, succeeds on size <= 2
    // Assert final SubtitleDocument has exact original cue count & unchanged timestamps, retries >= 1
}

#[tokio::test]
async fn smart_split_remaps_word_timestamps_and_skips_when_words_missing() {
    // With words: splits 1 long cue into 2 natural cues with exact first/last word start/end ms
    // Without words: returns SkippedNoWordTimestamps and leaves doc unchanged
}

#[tokio::test]
async fn thinking_mode_is_disabled_in_request_payload_by_default() {
    // Inspect recorded JSON request body at Mock LLM: reasoning/thinking parameter off/omitted when thinking_enabled=false
}
```

- [ ] **Step 2: Run tests to verify failure**
  Run: `cargo test -p mini-sub-core llm::`
  Expected: FAIL.

- [ ] **Step 3: Implement `prompt.rs`, `client.rs`, `align.rs`, and `smart_split.rs`**
  `client.rs` 兼容解析 OpenAI `prompt_tokens_details.cached_tokens`、DeepSeek `prompt_cache_hit_tokens` 与 `completion_tokens_details.reasoning_tokens`；错误消息中强制剥离 Authorization header / API Key；`align.rs` 剥离可能出现的 ` ```json ` 围栏，校验每个输入 ID 均存在且非空，失败时二分拆批递归重试至单句兜底。

- [ ] **Step 4: Run tests to verify pass & commit**
  Run: `cargo test -p mini-sub-core llm::`
  Expected: PASS.
  Commit: `git add crates/core/src/llm && git commit -m "feat(core): add dual-layer LLM client, prefix-cache prompting, alignment retry, and smart split"`

---

### Task 4: 三阶段费用、Token 用量与缓存命中率核算引擎

**Files:**
- Create: `crates/core/src/cost/mod.rs`
- Create: `crates/core/src/cost/estimator.rs`

**Interfaces:**
- Consumes: `WorkflowSnapshot`, `ModelPricing`, `AsrProviderConfig`, `SubtitleDocument`, `TokenUsage`, `StepCostSummary`, `TaskCostSummary`
- Produces:
  - `estimate_pre_run(duration_ms: u64, snapshot: &WorkflowSnapshot, pricing_ctx: &PricingContext) -> TaskCostSummary`（阶段 1：基于 `ffprobe` 时长 + 语速 180–260 tok/min + 反思倍率 `2.2x` 给出区间）
  - `refine_post_asr(doc: &SubtitleDocument, snapshot: &WorkflowSnapshot, completed_steps: &[StepCostSummary], pricing_ctx: &PricingContext) -> TaskCostSummary`（阶段 2：按真实转写字数精算剩余节点）
  - `compute_actual_step_cost(usage: &TokenUsage, pricing: Option<&ModelPricing>) -> StepCostSummary`（阶段 3：含 `cache_hit_rate: Option<f64>`、`estimated_cache_savings`、未配单价时标记 `PriceState::Unconfigured`、本地节点标记 `PriceState::LocalFree`）
  - `aggregate_batch_cost(tasks: &[TaskCostSummary]) -> BatchCostSummary`

- [ ] **Step 1: Write failing unit tests in `crates/core/src/cost/estimator.rs`**

```rust
#[test]
fn calculates_cache_hit_rate_savings_and_handles_missing_cache_or_price() {
    let usage_with_cache = TokenUsage {
        prompt_tokens: 10_000,
        completion_tokens: 2_000,
        cached_tokens: Some(6_000),
        reasoning_tokens: Some(500),
    };
    let price = ModelPricing { input_per_million: 2.0, cached_input_per_million: Some(0.5), output_per_million: 8.0, currency: Currency::Usd };
    let actual = compute_actual_step_cost(&usage_with_cache, Some(&price));
    assert!((actual.cache_hit_rate.unwrap() - 0.6).abs() < 1e-6);
    // 4k normal input ($0.008) + 6k cached ($0.003) + 2k output ($0.016) = $0.027; savings = $0.009
    assert!((actual.actual_cost.unwrap() - 0.027).abs() < 1e-6);
    assert!((actual.cache_savings.unwrap() - 0.009).abs() < 1e-6);

    let usage_no_cache = TokenUsage { prompt_tokens: 1000, completion_tokens: 500, cached_tokens: None, reasoning_tokens: None };
    let no_cache_res = compute_actual_step_cost(&usage_no_cache, None);
    assert!(no_cache_res.cache_hit_rate.is_none()); // NEVER fake 0%
    assert_eq!(no_cache_res.price_state, PriceState::Unconfigured);
}
```

- [ ] **Step 2: Run tests to verify failure**
  Run: `cargo test -p mini-sub-core cost::`
  Expected: FAIL.

- [ ] **Step 3: Implement `crates/core/src/cost/estimator.rs`**
  严格区分 `EstimatedRange { min, max }`、`Actual`、`LocalFree`、`Unconfigured`；支持同币种累加与混币种分币种映射。

- [ ] **Step 4: Run tests to verify pass & commit**
  Run: `cargo test -p mini-sub-core cost::`
  Expected: PASS.
  Commit: `git add crates/core/src/cost && git commit -m "feat(core): add 3-stage cost, token, and prompt cache hit rate estimator"`

---

### Task 5: 线性流水线执行器（哈希失效、级联重跑、校对覆盖拦截）与资源隔离调度器 + Phase 2 门槛套件

**Files:**
- Create: `crates/core/src/pipeline/mod.rs`
- Create: `crates/core/src/pipeline/hash.rs`
- Create: `crates/core/src/pipeline/runner.rs`
- Create: `crates/core/src/pipeline/scheduler.rs`
- Create: `crates/core/tests/gate_phase2_pipeline.rs`
- Modify: `scripts/verify.ps1`
- Modify: `scripts/verify.sh`

**Interfaces:**
- Consumes: `AppDatabase`, `TaskCacheStore`, `ffmpeg`, `AsrEngine`, `LlmClient`, `run_smart_split`, `cost::estimator`
- Produces:
  - `compute_invalidated_from(old: &WorkflowSnapshot, new: &WorkflowSnapshot, explicit_rerun_step: Option<usize>) -> Option<usize>`
  - `PipelineEvent` 枚举（`NodeStarted`, `NodeProgress`, `NodeCompleted`, `NodeFailed`, `CostUpdated`, `TaskAwaitingReview`, `ExportProgress`）
  - `PipelineRunner::run_task(task_id: &str, rerun_from: Option<usize>, allow_overwrite_proofread: bool, cancel: CancellationToken, emit: EventSink) -> CoreResult<()>`
  - `JobScheduler::submit_task(task_id)`, `submit_batch(batch_id)`, `submit_export_jobs(jobs: Vec<ExportJob>)`, `cancel_task(task_id)`（内部维护 `local_whisper_sem = Semaphore::new(1)`, `hardsub_sem = Semaphore::new(1)`, `cloud_sem = Semaphore::new(concurrency)`）

- [ ] **Step 1: Write Phase 2 Gate tests in `crates/core/tests/gate_phase2_pipeline.rs`**
  覆盖 6 条 Phase 2 门槛用例（全部零外网、同进程完成）：
  - `g2_1_downloader_resumes_range_verifies_sha256_and_resolves_cn_mirror`
  - `g2_2_cloud_asr_chunks_large_audio_and_rejects_text_only`
  - `g2_3_llm_alignment_retries_and_splits_batches_without_shifting_timestamps`
  - `g2_4_full_pipeline_cache_hit_and_cascade_rerun_with_proofread_guard`：
    1. 跑完真 FFmpeg 抽音频 + `fake-whisper` + 智能断句 + 纠错 + 两轮反思翻译，验证任务停在 `AwaitingReview` 且初始化 `proofread.json`，并对最终输出调用 `evaluate_subtitle_quality` 断言 `passed_hard_gates == true`（零重叠、零 LLM 废话泄露、目标语脚本正确、术语命中）；
    2. 模拟用户手工修改 `proofread.json`；
    3. 修改第 5 步翻译 Prompt 并触发重跑（`allow_overwrite_proofread = false`）→ 必须返回 `CoreError::ProofreadOverwriteRequiresConfirmation`；
    4. 传 `allow_overwrite_proofread = true` 重跑 → 断言音频提取/ASR/断句/纠错**调用次数均为 0（直接命中缓存）**，仅第 5 步及之后重跑，且更新了 `proofread.json`；
    5. 对已完成第 4 步显式点击「从此步重跑」→ 验证第 1–3 步跳过，第 4、5 步级联重跑。
  - `g2_5_cost_three_stage_precision_and_cache_hit_metrics`（验证运行前估算 → ASR 后精算 → 跑完实际费用、Token 与缓存命中率完整演进）
  - `g2_6_scheduler_serializes_local_whisper_and_hardsub_while_parallelizing_cloud`（提交 3 个批量任务，断言同一时刻运行中的本地 Whisper / 硬字幕烧录并发峰值恒 `<= 1`，而云端任务并发达到 `> 1`）

- [ ] **Step 2: Run gate tests to verify failure**
  Run: `cargo test -p mini-sub-core --test gate_phase2_pipeline`
  Expected: FAIL.

- [ ] **Step 3: Implement `hash.rs`, `runner.rs`, and `scheduler.rs`**
  执行结束后持久化每个节点的 `NodeRunRecord`（含耗时、所用模型、批次数、重试数、Token/缓存指标、输入输出缓存路径与脱敏错误信息），支持 UI 展开任意已执行节点的只读详情面板。

- [ ] **Step 4: Update `scripts/verify.ps1` & `scripts/verify.sh` for `-Phase 2` and run Gate**
  Run: `pwsh scripts/verify.ps1 -Phase 2`
  Expected: EXIT 0 — Phase 1 + Phase 2 全部单测与 `gate_phase2_pipeline` 6 条门槛全绿！

- [ ] **Step 5: Commit**
  Commit: `git add -A && git commit -m "feat(core): complete Phase 2 pipeline, ASR/LLM/cost engines, and pass Phase 2 gates"`
