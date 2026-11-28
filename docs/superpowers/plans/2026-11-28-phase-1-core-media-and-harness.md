# Phase 1: Rust 核心骨架、存储、FFmpeg 媒体与字幕引擎 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 搭建零 Tauri 依赖的 `mini-sub-core` Cargo Workspace、完整领域模型、SQLite 与任务缓存层、SRT/ASS 字幕样式序列化、FFmpeg 音频提取/抽帧/字体与硬编探测/软硬字幕合成引擎，以及供 Agent 自主运行的合成媒体夹具和统一验证脚本 `scripts/verify.*`。

**Architecture:** `crates/core` 作为纯 Rust 库承载全部媒体、字幕与存储能力；`crates/core/tests/support/media_fixture.rs` 动态用本机 `ffmpeg` 生成轻量测试视频；`scripts/verify.ps1` 与 `scripts/verify.sh` 统一封装格式化、Lint、依赖隔离门禁与全量测试执行。

**Tech Stack:** Rust (edition 2021, `tokio`, `serde`, `serde_json`, `rusqlite` bundled, `thiserror`, `sha2`, `tempfile`), FFmpeg / ffprobe CLI subprocesses, PowerShell / Bash verify scripts.

**Spec:** [2026-11-28-mini-sub-tran-design.md](file:///d:/workspace/mini-sub-tran/docs/superpowers/specs/2026-11-28-mini-sub-tran-design.md)

## Global Constraints

- `crates/core` 严禁直接或间接依赖 `tauri` 或任何 GUI crate（由 `G1-1` 门禁强校验）。
- 本机前置环境：执行 Task 1 前需确保已安装 `rustup`（`rustc` / `cargo`）且 PATH 可找到 `ffmpeg` 与 `ffprobe`。
- 所有外部二进制调用必须支持 `CancellationToken` 中止并终止子进程树，禁止遗留僵尸进程。
- 所有错误类型需脱敏，绝不将密钥原样拼入 `Display` / 日志输出。
- 硬字幕压制在硬件编码器失败时必须自动安全回退到软件编码 `libx264`。

## Review Focus

以下 5 类高发边界失效模式由本阶段对应 Task 的测试显式钉死：
1. **Windows 特殊字符路径进入 FFmpeg `ass=` 滤镜**：路径含中文、空格、单引号、盘符冒号（如 `D:\测试 目录\a'b[1].ass`）时必须正确转义，否则硬字幕烧录失败 → 钉死在 Task 6 `test_burn_hardsub_windows_special_path`。
2. **多音轨、无音轨、私有加密与损坏视频**：MKV 含双音轨时必须支持指定音轨索引；无音轨、截断损坏文件、`.qsv`/`.qlv`/`.kux` 必须返回明确区分的 `CoreError` 变体 → 钉死在 Task 4 `test_probe_media_rejects_unsupported_and_selects_track`。
3. **ASS 注入字符转义**：原文/译文含 `{`、`}`、`\N`、换行符、CJK 与 Emoji 时不能破坏 ASS 样式标签 → 钉死在 Task 3 `test_ass_escapes_braces_and_newlines`。
4. **硬编探测假阳性回退**：`ffmpeg -encoders` 列出某硬编器但实际运行因无显卡/无驱动报错时，必须自动降级为 `libx264` 并成功输出有效 MP4 → 钉死在 Task 6 `test_burn_hardsub_falls_back_to_libx264_on_hw_failure`。
5. **中途取消清理**：硬字幕烧录或音频提取在运行中被取消时，子进程退出且不把残缺输出文件留为最终产物 → 钉死在 Task 6 `test_ffmpeg_cancel_cleans_partial_output`。

---

## File Structure

- Create: `Cargo.toml` — Workspace root (`members = ["crates/core"]`, Phase 2/3 追加 `fake-whisper` 与 `src-tauri`)
- Create: `.gitignore` — 忽略 `target/`、`node_modules/`、`dist/`、`.superpowers/`、`.env.live.local`、测试临时产物
- Create: `crates/core/Cargo.toml` — `mini-sub-core` 依赖声明（零 `tauri` 依赖）
- Create: `crates/core/src/lib.rs` — 模块导出与统一 `CoreResult<T>`
- Create: `crates/core/src/error.rs` — `CoreError` 枚举（媒体/加密/无音轨/FFmpeg/存储/取消/配置错误）
- Create: `crates/core/src/models/{mod,subtitle,workflow,style,task,provider,cost}.rs` — 全套强类型领域模型（供后续 `specta` 导出）
- Create: `crates/core/src/storage/{mod,db,cache,secrets}.rs` — SQLite 迁移与 CRUD、任务缓存目录管理、凭证存储抽象
- Create: `crates/core/src/subtitle/{mod,srt,ass,quality}.rs` — `.srt` 读写、`.ass` 双语样式序列化与多语种确定性字幕质量质检引擎
- Create: `crates/core/src/media/{mod,probe,ffmpeg,fonts,encoders}.rs` — `ffprobe` 解析、FFmpeg 音频/抽帧/软封装/硬烧录、系统 CJK 字体与硬件编码器探测
- Create: `crates/core/tests/support/{mod,media_fixture}.rs` — 动态 FFmpeg 合成测试夹具
- Create: `crates/core/tests/gate_phase1_media.rs` — Phase 1 全部门槛用例（`G1-1`～`G1-5`）
- Create: `scripts/verify.ps1` & `scripts/verify.sh` — Agent 一键验证脚本（Phase 1 门禁）

---

### Task 1: Workspace 骨架、领域模型与零 Tauri 架构门禁

**Files:**
- Create: `Cargo.toml`
- Create: `.gitignore`
- Create: `crates/core/Cargo.toml`
- Create: `crates/core/src/lib.rs`
- Create: `crates/core/src/error.rs`
- Create: `crates/core/src/models/mod.rs`
- Create: `crates/core/src/models/subtitle.rs`
- Create: `crates/core/src/models/workflow.rs`
- Create: `crates/core/src/models/style.rs`
- Create: `crates/core/src/models/task.rs`
- Create: `crates/core/src/models/provider.rs`
- Create: `crates/core/src/models/cost.rs`
- Create: `scripts/verify.ps1`
- Create: `scripts/verify.sh`

**Interfaces:**
- Produces:
  - `CoreError`（序列化输出稳定 `error_code` + 结构化参数供前端 i18n 渲染，不硬编码单一界面语种：`UnsupportedEncryptedMedia`, `NoAudioTrack`, `CorruptedMedia`, `FfmpegMissing`, `FfmpegFailed`, `Cancelled`, `Storage`, `InvalidWorkflow`, `UnsupportedAsrNoTimestamps`, `LlmAlignmentFailed`, `DownloadIntegrityFailed`, `ProofreadOverwriteRequiresConfirmation`, `Other`）
  - `SubtitleDocument { cues: Vec<SubtitleCue>, language: Option<String>, has_word_timestamps: bool }`
  - `SubtitleCue { id: u32, start_ms: u64, end_ms: u64, source_text: String, target_text: Option<String>, words: Option<Vec<WordTimestamp>> }`
  - `WordTimestamp { word: String, start_ms: u64, end_ms: u64 }`
  - `WorkflowPreset`, `WorkflowSnapshot`, `PipelineNode`, `NodeKind` (`ExtractAudio`, `Asr`, `SmartSplit`, `LlmTransform`), `TransformIoMode` (`SourceToSource`, `SourceToTarget`, `BilingualToTarget`), `ExecutionStrategy` (`SinglePass`, `TwoPassReflection`), `LlmNodeConfig`（含 `thinking_enabled: bool` 默认 `false`）
  - `SubtitleStyleTemplate`, `BilingualOrder` (`TargetTop`, `SourceTop`, `TargetOnly`, `SourceOnly`), `TrackStyle`, `ExportFormat` (`Srt`, `Ass`), `SynthesisMode` (`SoftSubMkv`, `SoftSubMp4`, `HardSubMp4`)
  - `TaskRecord`, `BatchRecord`, `TaskStatus`, `NodeRunRecord`（含 `model_used`, `duration_ms`, `batches`, `retries`, `usage`, `cost_summary`, `sanitized_error`）, `NodeStatus`, `MediaProbe`, `AudioTrackInfo`
  - `LlmProviderConfig`, `LlmModelConfig`, `ModelPricing`（含 `input_per_million`, `cached_input_per_million`, `output_per_million`, `currency: Currency`）, `Currency` (`Usd`, `Cny`), `AsrProviderConfig`, `LocalAsrConfig`, `AppSettings`（含 `ui_language`, `default_target_language` 默认 `"zh-CN"`, `theme_mode`, `accent_color`）, `SUPPORTED_MAJOR_LANGUAGES`（`zh-CN`, `zh-TW`, `en`, `ja`, `ko`, `fr`, `de`, `es`）
  - `TokenUsage`（含 `prompt_tokens`, `completion_tokens`, `cached_tokens`, `reasoning_tokens`）, `PriceState` (`EstimatedRange`, `Actual`, `LocalFree`, `Unconfigured`), `StepCostSummary`, `TaskCostSummary`, `BatchCostSummary`, `CostEstimateStage`
  - `WorkflowSnapshot::validate(&self) -> Result<(), CoreError>`（校验 `SmartSplit` 必在所有 `LlmTransform` 之前）

- [ ] **Step 1: 初始化 Git 仓库与 Cargo Workspace 骨架**
  在工作区初始化 `.git`（若尚未初始化）、创建 `Cargo.toml`、`.gitignore`、`crates/core/Cargo.toml`（仅引入 `tokio`, `serde`, `serde_json`, `thiserror`, `rusqlite` with `bundled`, `sha2`, `uuid`, `chrono`, `tokio-util`；显式不引入 `tauri`）。

- [ ] **Step 2: Write failing unit tests for domain invariants in `crates/core/src/models/workflow.rs` & `crates/core/src/models/provider.rs`**

```rust
#[test]
fn smart_split_after_llm_transform_is_rejected() {
    let wf = WorkflowSnapshot::with_nodes(vec![
        PipelineNode::llm_transform("translate", TransformIoMode::SourceToTarget),
        PipelineNode::smart_split_default(),
    ]);
    assert!(matches!(wf.validate(), Err(CoreError::InvalidWorkflow(_))));
}

#[test]
fn default_llm_node_disables_thinking_mode_and_uses_low_temp_for_proofread() {
    let split = PipelineNode::smart_split_default();
    let proofread = PipelineNode::default_proofread();
    let translate = PipelineNode::default_translate();
    assert!(!split.llm_config().unwrap().thinking_enabled);
    assert!(!proofread.llm_config().unwrap().thinking_enabled);
    assert!(!translate.llm_config().unwrap().thinking_enabled);
    assert!(proofread.llm_config().unwrap().temperature <= 0.2);
}

#[test]
fn builtin_presets_include_fast_default_and_reflection_and_validate_cleanly() {
    let presets = WorkflowPreset::builtin_presets();
    assert_eq!(presets.len(), 3);
    for p in presets {
        assert!(p.to_snapshot().validate().is_ok());
    }
}
```

- [ ] **Step 3: Run test to verify it fails**
  Run: `cargo test -p mini-sub-core models::`
  Expected: FAIL（类型与方法未定义）。

- [ ] **Step 4: Implement all domain models and `CoreError` across `crates/core/src/error.rs` and `crates/core/src/models/*.rs`**
  实现全部结构体的 `Serialize`/`Deserialize`/`Clone`/`Debug`/`PartialEq`，内置 3 套预置工作流模板（`极速直译`、`默认精翻`、`高质量反思精翻`）和 4 套预置字幕样式模板（`经典白字黑描边`、`电影黄白双色`、`半透明黑底框`、`极简纯字`）。`CoreError` 实现确保不包含任何凭证敏感字样。

- [ ] **Step 5: Run tests to verify pass**
  Run: `cargo test -p mini-sub-core models::`
  Expected: PASS（全部模型单测通过）。

- [ ] **Step 6: Create Agent verify scripts (`scripts/verify.ps1` & `scripts/verify.sh`) with Gate `G1-1`**
  实现 `-Phase 1|2|3|all` 与 `-Mode fast` 分发逻辑；Phase 1 门禁检查：
  1. `cargo tree -p mini-sub-core` 输出中**不包含** `tauri` 字符串（`G1-1` 核心架构隔离门禁）；
  2. `cargo fmt --all -- --check`；
  3. `cargo clippy --workspace --all-targets -- -D warnings`；
  4. `cargo test -p mini-sub-core`。

- [ ] **Step 7: Verify gate script and commit**
  Run: `pwsh scripts/verify.ps1 -Mode fast`
  Expected: EXIT 0, `[PASS] G1-1 core-zero-tauri-dep`, `[PASS] cargo test --lib`.
  Commit: `git add -A && git commit -m "feat(core): bootstrap workspace, domain models, and verify harness"`

---

### Task 2: SQLite 持久化、任务独立缓存目录与凭证存储抽象

**Files:**
- Create: `crates/core/src/storage/mod.rs`
- Create: `crates/core/src/storage/db.rs`
- Create: `crates/core/src/storage/cache.rs`
- Create: `crates/core/src/storage/secrets.rs`

**Interfaces:**
- Consumes: `crates/core/src/models/*`, `CoreError`
- Produces:
  - `AppDatabase::open(db_path: &Path) -> CoreResult<Self>` & `AppDatabase::open_in_memory() -> CoreResult<Self>`
  - Methods on `AppDatabase`: `upsert_workflow_preset`, `list_workflow_presets`, `delete_workflow_preset`, `upsert_style_template`, `list_style_templates`, `create_batch`, `create_task`, `get_task`, `list_history_summary`, `update_task_snapshot`, `upsert_node_run`, `list_node_runs`, `save_settings`, `load_settings`
  - `TaskCacheStore::new(cache_root: PathBuf)`
  - Methods on `TaskCacheStore`: `task_dir(task_id)`, `write_step_doc(task_id, step_id, doc)`, `read_step_doc(task_id, step_id)`, `delete_step_caches_from(task_id, step_ids)`, `write_proofread(task_id, doc, is_manual: bool)`, `read_proofread(task_id)`, `has_manual_proofread_edits(task_id)`, `clear_task(task_id)`, `total_cache_bytes()`, `clear_all()`
  - `trait SecretStore: Send + Sync { fn set_secret(&self, key: &str, val: &str) -> CoreResult<()>; fn get_secret(&self, key: &str) -> CoreResult<Option<String>>; fn delete_secret(&self, key: &str) -> CoreResult<()>; }` + `InMemorySecretStore` + `FileSecretStore`（权限 0600 兜底）

- [ ] **Step 1: Write failing unit tests in `crates/core/src/storage/db.rs` & `cache.rs`**

```rust
#[test]
fn editing_global_workflow_preset_does_not_mutate_existing_task_snapshot() {
    let db = AppDatabase::open_in_memory().unwrap();
    let mut preset = WorkflowPreset::builtin_presets()[1].clone();
    db.upsert_workflow_preset(&preset).unwrap();
    let task = TaskRecord::new_from_preset("t1", "video.mp4", &preset);
    db.create_task(&task).unwrap();

    // Mutate global preset after task creation
    preset.nodes.pop();
    db.upsert_workflow_preset(&preset).unwrap();

    let reloaded = db.get_task("t1").unwrap().unwrap();
    assert_eq!(reloaded.workflow_snapshot.nodes.len(), task.workflow_snapshot.nodes.len());
}

#[test]
fn cache_store_isolates_step_caches_from_proofread_and_tracks_bytes() {
    let tmp = tempfile::tempdir().unwrap();
    let store = TaskCacheStore::new(tmp.path().to_path_buf());
    let doc = SubtitleDocument::sample_two_cues();
    store.write_step_doc("t1", "step_asr", &doc).unwrap();
    assert!(!store.has_manual_proofread_edits("t1").unwrap());
    store.write_proofread("t1", &doc, true).unwrap();
    assert!(store.has_manual_proofread_edits("t1").unwrap());
    assert!(store.total_cache_bytes().unwrap() > 0);
    store.clear_task("t1").unwrap();
    assert_eq!(store.total_cache_bytes().unwrap(), 0);
}
```

- [ ] **Step 2: Run tests to verify failure**
  Run: `cargo test -p mini-sub-core storage::`
  Expected: FAIL（模块未实现）。

- [ ] **Step 3: Implement `AppDatabase`, `TaskCacheStore`, and `SecretStore`**
  `AppDatabase` 使用 `rusqlite` 开启 WAL 模式与外键约束；初始化时自动写入 3 套预置工作流模板与 4 套字幕样式模板（幂等）。`TaskCacheStore` 使用原子写（写 `.tmp` 后 `rename`）避免半写损坏。

- [ ] **Step 4: Run tests to verify pass & commit**
  Run: `cargo test -p mini-sub-core storage::`
  Expected: PASS.
  Commit: `git add crates/core/src/storage && git commit -m "feat(core): add sqlite persistence, task cache store, and secret store"`

---

### Task 3: SRT / ASS 双语字幕序列化与多语种确定性字幕质量质检引擎

**Files:**
- Create: `crates/core/src/subtitle/mod.rs`
- Create: `crates/core/src/subtitle/srt.rs`
- Create: `crates/core/src/subtitle/ass.rs`
- Create: `crates/core/src/subtitle/quality.rs`

**Interfaces:**
- Consumes: `SubtitleDocument`, `SubtitleStyleTemplate`, `BilingualOrder`
- Produces:
  - `serialize_srt(doc: &SubtitleDocument, order: BilingualOrder) -> String`
  - `parse_srt(input: &str) -> CoreResult<SubtitleDocument>`
  - `serialize_ass(doc: &SubtitleDocument, style: &SubtitleStyleTemplate, play_res_x: u32, play_res_y: u32) -> String`
  - `escape_ass_text(raw: &str) -> String`
  - `LanguageQualityProfile::for_lang(lang_code: &str)`（按主要语种自适应规则：`zh-CN`/`zh-TW` 单行 `<=22` 字 & CPS `<=12`；`ja`/`ko` 单行 `<=20` 字 & CPS `<=11–12`；`en`/`es`/`fr`/`de` 单行 `<=46` 字符 & CPS `<=25`；内置对应文字脚本检测）
  - `SubtitleQualityReport { timeline_overlaps, inverted_cues, too_short_or_long_cues, line_length_violations, cps_violations, llm_artifact_leaks, script_mismatch_cues, glossary_hit_rate, passed_hard_gates }`
  - `evaluate_subtitle_quality(doc: &SubtitleDocument, target_lang: &str, expected_glossary: &[String], max_line_override: Option<usize>) -> SubtitleQualityReport`

- [ ] **Step 1: Write failing unit tests in `crates/core/src/subtitle/{srt,ass,quality}.rs`**

```rust
#[test]
fn srt_roundtrip_preserves_timestamps_and_bilingual_order() {
    let doc = SubtitleDocument::sample_two_cues();
    let srt_target_top = serialize_srt(&doc, BilingualOrder::TargetTop);
    assert!(srt_target_top.contains("00:00:01,000 --> 00:00:03,500\n你好世界\nHello world"));
    let srt_only = serialize_srt(&doc, BilingualOrder::TargetOnly);
    assert!(!srt_only.contains("Hello world"));
    let parsed = parse_srt(&srt_target_top).unwrap();
    assert_eq!(parsed.cues.len(), 2);
    assert_eq!(parsed.cues[0].start_ms, 1000);
}

#[test]
fn ass_escapes_braces_and_newlines_and_emits_two_styles_with_play_res() {
    let mut doc = SubtitleDocument::sample_two_cues();
    doc.cues[0].source_text = "Use {braces}\nand \\N safely".into();
    let style = SubtitleStyleTemplate::builtin_templates()[0].clone();
    let ass = serialize_ass(&doc, &style, 1920, 1080);
    assert!(ass.contains("PlayResX: 1920"));
    assert!(ass.contains("PlayResY: 1080"));
    assert!(ass.contains("Style: Primary,"));
    assert!(ass.contains("Style: Secondary,"));
    assert!(!ass.contains("Use {braces}")); // braces escaped so libass won't treat as override tag
}

#[test]
fn quality_evaluator_catches_overlaps_llm_chatter_glossary_misses_and_script_mismatch_across_languages() {
    // 1. Overlapping cues & LLM chatter ("以下是翻译：") & missing glossary term fail hard gates
    // 2. Target lang "ja" with pure English text triggers script_mismatch_cues
    // 3. Clean cues in zh-CN, en, ja, ko, es with proper line length & CPS pass hard gates
}
```

- [ ] **Step 2: Run tests to verify failure**
  Run: `cargo test -p mini-sub-core subtitle::`
  Expected: FAIL.

- [ ] **Step 3: Implement `srt.rs`, `ass.rs`, and `quality.rs`**
  ASS 颜色严格转换为 `&HAABBGGRR` 格式（注意 ASS Alpha `00` 为不透明、`FF` 为全透明，与 CSS 相反，写独立单测锁定转换公式！）；`escape_ass_text` 转义 `{`, `}`, `\`, `\r\n` / `\n` → `\N`；`quality.rs` 内置跨主要语种（`zh-CN`, `zh-TW`, `en`, `ja`, `ko`, `fr`, `de`, `es`）的字符脚本校验、CPS 阈值与 LLM 废话/格式泄露正则集。

- [ ] **Step 4: Run tests to verify pass & commit**
  Run: `cargo test -p mini-sub-core subtitle::`
  Expected: PASS.
  Commit: `git add crates/core/src/subtitle && git commit -m "feat(core): add SRT/ASS serializer and multi-language subtitle quality evaluator"`

---

### Task 4: 合成测试媒体夹具与 `ffprobe` 媒体探测（含边缘格式拒绝）

**Files:**
- Create: `crates/core/src/media/mod.rs`
- Create: `crates/core/src/media/probe.rs`
- Create: `crates/core/tests/support/mod.rs`
- Create: `crates/core/tests/support/media_fixture.rs`

**Interfaces:**
- Consumes: `MediaProbe`, `AudioTrackInfo`, `CoreError`
- Produces:
  - `probe_media(ffprobe_bin: &Path, media_path: &Path) -> CoreResult<MediaProbe>`
  - `MediaFixtureSet::generate(temp_dir: &Path) -> MediaFixtureSet`（测试辅助：用真实 `ffmpeg` 在 0.5s 内生成 `single_audio_mp4`, `dual_audio_mkv`, `no_audio_mp4`, `corrupt_mp4`, `proprietary_qsv`）

- [ ] **Step 1: Write failing tests in `crates/core/src/media/probe.rs` & integration fixture test**

```rust
#[tokio::test]
async fn test_probe_media_rejects_unsupported_and_selects_track() {
    let tmp = tempfile::tempdir().unwrap();
    let fx = MediaFixtureSet::generate(tmp.path()).unwrap();
    let ffprobe = resolve_system_ffprobe().unwrap();

    let single = probe_media(&ffprobe, &fx.single_audio_mp4).await.unwrap();
    assert_eq!(single.audio_tracks.len(), 1);
    assert!(single.duration_ms >= 1800 && single.duration_ms <= 2500);
    assert_eq!((single.width, single.height), (640, 360));

    let dual = probe_media(&ffprobe, &fx.dual_audio_mkv).await.unwrap();
    assert_eq!(dual.audio_tracks.len(), 2);

    assert!(matches!(probe_media(&ffprobe, &fx.no_audio_mp4).await, Err(CoreError::NoAudioTrack)));
    assert!(matches!(probe_media(&ffprobe, &fx.proprietary_qsv).await, Err(CoreError::UnsupportedEncryptedMedia(_))));
    assert!(matches!(probe_media(&ffprobe, &fx.corrupt_mp4).await, Err(CoreError::CorruptedMedia(_))));
}
```

- [ ] **Step 2: Run test to verify failure**
  Run: `cargo test -p mini-sub-core test_probe_media_rejects_unsupported_and_selects_track`
  Expected: FAIL.

- [ ] **Step 3: Implement `probe.rs` and `media_fixture.rs`**
  `probe_media` 首先检查扩展名黑名单（`.qsv`, `.qlv`, `.kux`, `.qmc`）并返回 `UnsupportedEncryptedMedia`；再执行 `ffprobe -v error -print_format json -show_format -show_streams`，校验加密标记/无音轨/解析失败。

- [ ] **Step 4: Run tests to verify pass & commit**
  Run: `cargo test -p mini-sub-core media::probe`
  Expected: PASS.
  Commit: `git add crates/core/src/media crates/core/tests/support && git commit -m "feat(core): add ffprobe media inspection and synthetic media test fixtures"`

---

### Task 5: 跨平台系统 CJK 字体探测与硬件编码器探测

**Files:**
- Create: `crates/core/src/media/fonts.rs`
- Create: `crates/core/src/media/encoders.rs`

**Interfaces:**
- Produces:
  - `SystemFont { family: String, path: PathBuf, supports_cjk_hint: bool }`
  - `detect_system_fonts() -> Vec<SystemFont>`
  - `resolve_default_cjk_font() -> Option<SystemFont>`（Windows 优先 `Microsoft YaHei` / `SimHei`；macOS 优先 `PingFang SC` / `Hiragino Sans GB`；Linux 优先 `Noto Sans CJK SC` / `WenQuanYi Micro Hei`）
  - `HardwareEncoder` (`VideoToolbox`, `Nvenc`, `Qsv`, `Amf`, `Vaapi`, `SoftwareLibx264`, `Custom(String)` 用于测试注入失败编码器回退)
  - `detect_available_encoders(ffmpeg_bin: &Path) -> Vec<HardwareEncoder>`（按平台优先级排序，末尾恒带 `SoftwareLibx264` 兜底）

- [ ] **Step 1: Write failing unit tests in `fonts.rs` & `encoders.rs`**

```rust
#[test]
fn encoder_list_always_ends_with_software_libx264_fallback() {
    let parsed = parse_encoders_output(" V..... libx264 H.264\n V....D h264_nvenc NVIDIA\n", "windows");
    assert_eq!(parsed.first(), Some(&HardwareEncoder::Nvenc));
    assert_eq!(parsed.last(), Some(&HardwareEncoder::SoftwareLibx264));
}

#[test]
fn detects_at_least_one_system_font_and_cjk_font_on_host() {
    let fonts = detect_system_fonts();
    assert!(!fonts.is_empty());
    assert!(resolve_default_cjk_font().is_some());
}
```

- [ ] **Step 2: Run tests to verify failure**
  Run: `cargo test -p mini-sub-core media::fonts media::encoders`
  Expected: FAIL.

- [ ] **Step 3: Implement `fonts.rs` and `encoders.rs`**
  Windows 扫描 `C:\Windows\Fonts` 与 `%LOCALAPPDATA%\Microsoft\Windows\Fonts`；macOS 扫描 `/System/Library/Fonts`, `/Library/Fonts`, `~/Library/Fonts`；Linux 优先调用 `fc-list` 失败则扫描 `/usr/share/fonts`。

- [ ] **Step 4: Run tests to verify pass & commit**
  Run: `cargo test -p mini-sub-core media::fonts media::encoders`
  Expected: PASS.
  Commit: `git add crates/core/src/media/fonts.rs crates/core/src/media/encoders.rs && git commit -m "feat(core): add cross-platform CJK font and hardware encoder detection"`

---

### Task 6: FFmpeg 音频提取、对应帧抽图、`libass` 精准预览、软字幕封装与硬字幕烧录 + Phase 1 门槛套件

**Files:**
- Create: `crates/core/src/media/ffmpeg.rs`
- Create: `crates/core/tests/gate_phase1_media.rs`

**Interfaces:**
- Consumes: `MediaProbe`, `SubtitleStyleTemplate`, `HardwareEncoder`, `resolve_default_cjk_font`, `serialize_ass`, `CancellationToken`
- Produces:
  - `extract_audio(ffmpeg_bin: &Path, input: &Path, track_index: usize, output_wav: &Path, cancel: CancellationToken, on_progress: impl Fn(f32)) -> CoreResult<()>`（16kHz 单声道 PCM WAV）
  - `compress_audio_for_cloud(ffmpeg_bin: &Path, input_wav: &Path, output_mp3: &Path, bitrate_kbps: u32) -> CoreResult<()>`
  - `extract_frame(ffmpeg_bin: &Path, input: &Path, timestamp_ms: u64, output_jpg: &Path, max_width: u32) -> CoreResult<()>`
  - `render_ass_frame_preview(ffmpeg_bin: &Path, input: &Path, timestamp_ms: u64, ass_path: &Path, fonts_dir: Option<&Path>, output_jpg: &Path) -> CoreResult<()>`
  - `mux_softsub(ffmpeg_bin: &Path, video_path: &Path, subtitle_path: &Path, output_path: &Path, mode: SynthesisMode, cancel: CancellationToken) -> CoreResult<()>`
  - `burn_hardsub(ffmpeg_bin: &Path, video_path: &Path, ass_path: &Path, fonts_dir: Option<&Path>, output_mp4: &Path, preferred_encoders: &[HardwareEncoder], cancel: CancellationToken, on_progress: impl Fn(f32, HardwareEncoder)) -> CoreResult<HardwareEncoder>`
  - `escape_ffmpeg_filter_path(path: &Path) -> String`（正确转义 Windows `\`、`:`、`'`、`[`、`]`）

- [ ] **Step 1: Write Phase 1 Gate tests in `crates/core/tests/gate_phase1_media.rs`**
  明确覆盖 5 条 Phase 1 门槛用例：
  - `g1_2_extract_audio_from_dual_track_mkv_selects_requested_track`（校验输出确为 16kHz 单声道 WAV）
  - `g1_3_extract_frame_and_render_ass_preview_produce_valid_jpegs`（校验 JPEG 魔数 `FF D8`、宽度 `<= 1280`，并对比 `preview_raw.jpg` 与 `preview_libass.jpg` 底部 25% 字幕区域存在显著像素差异，证实字幕确实渲染在底部可见安全区而非出屏或隐形）
  - `g1_4_burn_hardsub_windows_special_path_and_softsub_mkv`（创建含中文、空格、单引号目录 `测试 目录/sub'1.ass`，验证软字幕 MKV 含字幕流 + 硬字幕 MP4 成功输出且可被 `ffprobe` 解析）
  - `g1_5_burn_hardsub_falls_back_to_libx264_on_hw_failure`（构造必定失败的编码器优先队列 `[HardwareEncoder::Custom("nonexistent_hw_enc".into()), HardwareEncoder::SoftwareLibx264]`，验证自动回退返回 `SoftwareLibx264` 且输出有效 MP4）
  - `g1_6_cancel_cleans_partial_output`（预取消 token 验证返回 `CoreError::Cancelled` 且目标路径无残缺输出文件）

- [ ] **Step 2: Run gate tests to verify failure**
  Run: `cargo test -p mini-sub-core --test gate_phase1_media`
  Expected: FAIL.

- [ ] **Step 3: Implement `crates/core/src/media/ffmpeg.rs`**
  所有输出先写入同目录 `.part.<ext>`，完成后原子 `rename` 到目标文件；取消或失败时自动删除临时文件。硬字幕烧录遍历 `preferred_encoders`，任一硬编器非零退出时记录日志并自动降级下一个直至 `SoftwareLibx264`。通过 `-progress pipe:1` 实时解析 `out_time_us` 推送 `0.0..=1.0` 进度。

- [ ] **Step 4: Run full Phase 1 Verification Gate via Agent script**
  Run: `pwsh scripts/verify.ps1 -Phase 1`
  Expected: EXIT 0 — `G1-1`（零 Tauri 依赖）、`fmt`、`clippy`、全部单测及 `gate_phase1_media` 5 条门槛全绿！

- [ ] **Step 5: Commit**
  Commit: `git add -A && git commit -m "feat(core): complete Phase 1 FFmpeg media engine and pass Phase 1 gates"`
