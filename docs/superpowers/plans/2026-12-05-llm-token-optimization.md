# mini-sub-tran LLM Token 与费用优化改造计划（方案 1–6）

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 在不降低字幕校对与翻译质量的前提下，通过 6 项协议、批处理、局部确定性切分与 KV Prefix Cache 优化方案，将典型 50–62 分钟长视频在 `preset-default` 下的 LLM 费用降低 **50%–65%**、在 `preset-reflection` 下降低 **55%–70%**，并同步保持 Pre-Run / Post-ASR 费用预估器精度。

**Architecture:** 采用三波次渐进交付路线（Wave 1：方案 1 + 方案 2 + 方案 3 + 估算器同步；Wave 2：方案 4 + 方案 6；Wave 3：方案 5）。所有线上协议改造均附带旧版 `{"items":[...]}` 解析兜底与递归二分拆批恢复机制；不修改任何 Tauri IPC 契约或 `src/bindings.ts`。

**Tech Stack:** Rust (`mini-sub-core`, `rusqlite`, `tokio`, `reqwest`, `serde_json`), TypeScript (`src/mocks/tauriMock.ts`), Vitest, `assets/eval/golden_multilang.json` (`live_e2e`)。

**Workflow Level:** `L3`（涉及 `crates/core` LLM 协议、默认预设 `batch_size`、SQLite 迁移、估算器与 `live_e2e` 质量门禁；实施阶段应在基于 `main` 的独立特性分支 `feat/llm-token-optimization` 上推进，严禁直接修改 `main`）。

---

## 1. 实测基线与 Token 消耗解剖（仅脱敏统计）

以下基线数据取自本地开发库中两组已完成的长视频真实任务遥测（`preset-default`，EN→ZH，非思考模式，已剥离历史遗留推理/旧版切分干扰），按 `deepseek-flash` 定价口径（`input = 1.0`、`cached_input = 0.02`、`output = 4.0` CNY/M，**输出单价为输入的 4 倍**）统计：

| 脱敏样本 | 时长 / 字幕条数 | 阶段 | 批次数 / 重试 | Prompt Tokens | Cached Tokens | Completion Tokens | 实际费用 (CNY) |
| :--- | :--- | :--- | :--- | ---: | ---: | ---: | ---: |
| Profile A | 61.6 min / 1,124 cues | `proofread_source` | 57 / 0 | 38,950 | 7,296 (18.7%) | 19,379 | ¥0.1093 |
| Profile A | 61.6 min / 1,124 cues | `translate` | 57 / 0 | 35,962 | 0 (0.0%) | 17,057 | ¥0.1042 |
| Profile B | 48.9 min / 1,499 cues | `proofread_source` | 75 / 0 | 45,789 | 0 (0.0%) | 22,239 | ¥0.1347 |
| Profile B | 48.9 min / 1,499 cues | `translate` | 77 / 2 | 43,462 | 256 (0.6%) | 21,233 | ¥0.1281 |

### 根因解剖（1,500 条字幕典型长视频）

1. **纯字幕文本仅占总 Token 的 ~30%，其余 ~70% 为协议与信封开销**：
   - 在 4 倍单价的 `completion_tokens` 中，超过 **55%** 是重复的 JSON 骨架语法（`{"id":1234,"text":"..."}`，每条约 `8.5` tokens）以及 `proofread_source` 对未修改字幕的原文回吐。
2. **`batch_size = 20` 导致批次数过多（~75 批）**：
   - 每批重复支付 `system` 前缀、批级 JSON 外壳及 `previous_context_readonly`（3 条上下文）输入开销。
3. **高并发冷启动击穿 KV Prefix Cache**：
   - 75 批以 `concurrency = 3` 同时发出，首批尚未在服务端完成 KV Cache 写入时，后续批次已经并发到达，导致实测缓存命中率仅 `0%–18.7%`。
4. **`TwoPassReflection` Pass 2 全量重吐 + 强制 `critique`**：
   - Pass 2 重新输出全部字幕文本与固定模板的 `critique` 摘要，即使多数条目 Pass 1 已达标。
5. **`SmartSplit` 600 词大窗计数重试率高**：
   - 遇到密集口播时，模型对 `400–600` 词长串计数容易偏差触发重试，同时原本靠静音或强标点即可 100% 确定的短句也被送入 LLM。

---

## 2. 不可妥协的质量与工程红线（Guardrails）

1. **质量零妥协**：
   - 严格保持 1-to-1 `cue.id` 映射、零时间轴（`start_ms` / `end_ms`）漂移、零丢词改词（`SmartSplit` 输出文本与 ASR 词字节一致）。
   - 完整保留 `detect_source_language_drift`（`SourceToSource` 合并增量 Patch 后对整批执行语种漂移检测）。
   - 必须通过 [golden_multilang.json](file:///d:/workspace/mini-sub-tran/assets/eval/golden_multilang.json) 全 6 语向（`en-zh`、`ja-zh`、`zh-en`、`en-ja`、`en-ko`、`en-es`）实测硬门禁：`MIN_TYPO_REPAIR_RATE >= 0.80`、`MIN_GLOSSARY_HIT_RATE >= 0.90`、0 对齐失败，且 LLM-as-a-Judge 评分不退化。
2. **协议向后兼容与降级兜底**：
   - 新解析器优先解析紧凑/增量格式，同时必须兼容回退解析旧版 `{"items":[{"id":...,"text":"..."}]}`（避免部分兼容端点或弱模型偶尔回吐旧格式时触发不必要重试）。
   - 保留 `build_dual_layer_messages`、`build_reflection_critique_messages`、`build_reflection_refine_messages`、`parse_and_validate_alignment` 等公共 Rust API 签名兼容。
3. **零 IPC / 零前端破坏性变更**：
   - 严禁修改 `src/bindings.ts` 或任何 Tauri IPC 命令签名；`crates/core` 保持零 Tauri 依赖（`G1-1`）。
   - **缓存键兼容原则**：不在 [hash.rs](file:///d:/workspace/mini-sub-tran/crates/core/src/pipeline/hash.rs) 中强行修改既有 `v1|` 节点配置哈希前缀，避免升级后已有已完成任务在断点续传/打开详情时被误判整条链路失效；新任务通过 `batch_size = 40` 自然区分哈希，而 `SmartSplit` 临时批次缓存通过 `SplitBatchCache::key` 升级版本前缀（`smart_split_v2`）安全隔离。
4. **隐私红线**：
   - 严禁在任何代码、单测、文档或注释中写入本地个人文件路径、视频标题或真实台词文本，仅允许使用脱敏统计摘要。

---

## 3. 6 大方案详细设计（方案 1 – 方案 6）

### 方案 1：`proofread_source`（`SourceToSource`）增量 Patch 输出

- **目标与预期收益**：消除校对阶段对未改动字幕的全文回吐，预期降低 `proofread_source` **55%–70%** 总费用（输出 tokens 减少 **75%–85%**）。
- **涉及文件与核心符号**：
  - [prompt.rs](file:///d:/workspace/mini-sub-tran/crates/core/src/llm/prompt.rs)：`build_static_system_prefix`
  - [align.rs](file:///d:/workspace/mini-sub-tran/crates/core/src/llm/align.rs)：新增 `parse_patch_alignment`
  - [client.rs](file:///d:/workspace/mini-sub-tran/crates/core/src/llm/client.rs)：`execute_batch_recursive`、`append_language_guard_hint`
- **协议前后对比**：
  - **改造前（全量回吐）**：
    ```json
    {"items":[{"id":1201,"text":"Hello everyone"},{"id":1202,"text":"Welcome to Rust"}]}
    ```
  - **改造后（增量 Patch + 联合方案 2 批内短序号 `1..N`）**：
    ```json
    {"e":{"2":"Welcome to Rust"}}
    ```
    若当前批次全部字幕均无错误，允许直接返回 `{"e":{}}`（仅约 5–6 个输出 tokens）。
- **提示词关键约束（防漏改）**：
  - 必须在 `PromptPhase::Primary`（当 `io_mode == TransformIoMode::SourceToSource` 时）明确要求：**凡存在同音错别字（含上下文明显错误的常见词替代专业术语）、标点缺失或大小写错误均须输出修改；仅对完全正确的条目省略输出**。禁止出现「不确定就不改」等弱化召回率的措辞，确保错别字修复率维持 `>= 80%`。
- **边界情况与降级策略**：
  - **解析兼容**：`parse_patch_alignment` 按顺序支持：`{"e":{"1":"..."}}` → `{"edits":[{"id":1,"text":"..."}]}` → 旧版全量 `{"items":[...]}` 兜底。
  - **严格校验**：任何越界 `local_id`（不在 `1..=batch_cues.len()`）、重复键、非字符串值或空字符串均视为 `CoreError::LlmAlignmentFailed`，触发既有的重试/二分拆批逻辑。
  - **合并与语种漂移检测**：在 `client.rs` 中将 Patch 覆盖到 `batch_cues` 原 `source_text` 上得到完整 `merged_map` 后，再执行 `detect_source_language_drift(batch_cues, &merged_map)`。
- **风险与规避**：若模型错误返回全局 ID 而非批内短序号（例如在批大小 40 的第 3 批返回 `"81"`），`1..=40` 校验会立即拦截并二分重试；同时提示词中通过 `c` 键映射示例强化批内短序号对齐。

---

### 方案 2：紧凑序列化协议 + 批内短序号（`1..N`）+ 去除重复元字段

- **目标与预期收益**：将输入与输出端每条字幕的 JSON 骨架开销从 ~`7.5–9.5` tokens/cue 降至 ~`3.0–3.5` tokens/cue，预期降低 `translate` 阶段 **25%–35%** 费用。
- **涉及文件与核心符号**：
  - [prompt.rs](file:///d:/workspace/mini-sub-tran/crates/core/src/llm/prompt.rs)：`build_user_batch_payload`、`build_static_system_prefix`
  - [align.rs](file:///d:/workspace/mini-sub-tran/crates/core/src/llm/align.rs)：新增 `parse_compact_alignment`
  - [client.rs](file:///d:/workspace/mini-sub-tran/crates/core/src/llm/client.rs)：`execute_batch_recursive`
  - [llm_gate.rs](file:///d:/workspace/mini-sub-tran/crates/core/tests/llm_gate.rs)、[gate_phase2_pipeline.rs](file:///d:/workspace/mini-sub-tran/crates/core/tests/gate_phase2_pipeline.rs)：更新 Mock HTTP 请求断言与响应夹具
- **协议前后对比**：
  - **改造前用户输入**：
    ```json
    {
      "task":"transform","io_mode":"source_to_target","target_language":"zh-CN",
      "previous_context_readonly":[{"id":1198,"source":"...","target":"..."}],
      "cues":[{"id":1199,"source":"Hello world"},{"id":1200,"source":"Rust rocks"}]
    }
    ```
  - **改造后用户输入**：
    - 移除已在缓存 `system` 消息中声明的 `"task"`、`"io_mode"`、`"target_language"` 冗余字段。
    - `"previous_context_readonly"` 精简为无 ID 的 `"prev"` 字符串数组（双语上下文为 `["src","tgt"]` 元组），从物理结构上杜绝模型误将前文 ID 输出到当前批。
    - `"cues"` 精简为 1-based 批内短序号对象 `"c":{"1":"Hello world","2":"Rust rocks"}`（`BilingualToTarget` 为 `"c":{"1":["source","target"]}`）。
  - **改造后模型输出（翻译阶段）**：
    ```json
    {"t":{"1":"你好，世界","2":"Rust 很棒"}}
    ```
- **设计决策说明（为什么选择 `"t":{"1":"..."}` 而不是裸数组 `"t":[...]`）**：
  - 当 `batch_size` 提升至 `40` 时，裸数组只要某一句被模型意外合并或拆行，就会造成后续整批台词出现隐蔽的**错位漂移（off-by-one shift）**且难以自检；保留极短的 `"1".."40"` 键仅多消耗 ~1–1.5 tok/cue，却能维持严格的 1-to-1 显式对齐校验。
- **边界情况与降级策略**：
  - `parse_compact_alignment` 优先解析 `{"t":{"1":"..."}}`，并兼容回退旧版 `{"items":[{"id":...,"text":"..."}]}`（先按 `1..=N` 映射，若恰好全部匹配全局 `expected_ids` 也允许通过）。
  - 批内映射在 `client.rs` 中完成：先将 `1..=batch_cues.len()` 还原为全局 `cue.id`，对上层 `run_transform_pass` 与 `SubtitleDocument` 完全透明。

---

### 方案 3：增大默认 `batch_size`（20 → 40）+ Token 预算动态合批 + 精简 System Prompt + SQLite 迁移

- **目标与预期收益**：将 1,500 条字幕的批次数从 ~75 批降至 ~38 批，减半 `system` 前缀、批信封与 `prev` 上下文重复次数，同时增强长段语境连贯性，预期节省 **20%–25%** 输入 tokens。
- **涉及文件与核心符号**：
  - [workflow.rs](file:///d:/workspace/mini-sub-tran/crates/core/src/models/workflow.rs)：`LlmNodeConfig::default`、`default_proofread`、`default_translate`、`default_reflection_translate`
  - [db.rs](file:///d:/workspace/mini-sub-tran/crates/core/src/storage/db.rs)：`PRAGMA user_version` `1 -> 2` 内置预设刷新
  - [client.rs](file:///d:/workspace/mini-sub-tran/crates/core/src/llm/client.rs)：新增 `build_batch_windows`
  - [prompt.rs](file:///d:/workspace/mini-sub-tran/crates/core/src/llm/prompt.rs)：精简 `build_static_system_prefix`
  - [tauriMock.ts](file:///d:/workspace/mini-sub-tran/src/mocks/tauriMock.ts)：同步 `defaultBuiltinNodes` `batch_size: 40`
- **关键机制**：
  1. **默认批大小提升至 `40`**：`proofread_source`、`translate`、`reflection_translate` 与 `LlmNodeConfig::default` 统一由 `20` 改为 `40`（`smart_split` 保持 `30`，由方案 5 单独约束词数）。
  2. **Token 预算动态封顶合批（`build_batch_windows`）**：
     - 不再单纯按固定 `cues.chunks(batch_size)` 切分，而是同时受 `max_cues = node.batch_size` 和 `MAX_BATCH_TEXT_TOKENS = 1400`（按 `estimator` 估算当前批正文 tokens）双重封顶，且每批至少包含 1 条 cue。
     - 这样普通短字幕可满载 40 条/批，而遇到超长独白句时会自动提前收口，避免单批输出超长截断或触发递归重跑。
  3. **精简 System Prompt**：
     - 在不删减任何硬约束（1-to-1、禁止翻译 `SourceToSource`、`max_line_chars`、`{{context}}`、`{{target_language}}`）的前提下，压缩冗余英文修辞，将基础 `system` 前缀从 ~170 tokens 精简至 ~95–110 tokens。
  4. **SQLite 幂等迁移（`user_version: 1 -> 2`）**：
     - 现有 `db.rs` 第 752 行以 `overwrite = false` 写入内置预设；若用户本地已有库，需在 `current_version < 2` 时仅对 `is_builtin = 1` 的内置预设执行更新（或仅当 `batch_size == 20` 时升级为 `40`），**绝不覆盖用户自定义预设（`is_builtin = 0`）及既有任务快照**。

---

### 方案 4：`TwoPassReflection` Pass 2 增量 Patch 输出 + 去除强制 `critique` 文本

- **目标与预期收益**：消除 `TwoPassReflection` Pass 2 的全量重吐与冗长 `critique` 文本，预期降低反思模式 **35%–45%** 总费用。
- **涉及文件与核心符号**：
  - [prompt.rs](file:///d:/workspace/mini-sub-tran/crates/core/src/llm/prompt.rs)：`build_static_system_prefix`（`PromptPhase::ReflectionRefine`）、`build_user_batch_payload`
  - [align.rs](file:///d:/workspace/mini-sub-tran/crates/core/src/llm/align.rs)：复用 `parse_patch_alignment`
  - [client.rs](file:///d:/workspace/mini-sub-tran/crates/core/src/llm/client.rs)：`execute_batch_recursive` 中 `draft_texts.is_some()` 分支合并逻辑
  - [estimator.rs](file:///d:/workspace/mini-sub-tran/crates/core/src/cost/estimator.rs) & [tauriMock.ts](file:///d:/workspace/mini-sub-tran/src/mocks/tauriMock.ts)
- **协议前后对比**：
  - **输入（Pass 2）**：由冗余键对象改为紧凑元组 `"c":{"1":["source_text","draft_text"],...}`，省去每条重复的 `"id"`、`"source"`、`"draft_text"` 键名。
  - **输出（Pass 2）**：由 `{"critique":"...","items":[...]}` 改为增量 Patch `{"e":{"4":"更自然的译文","11":"修正后的术语"}}`（若 Pass 1 草稿全部满意，输出 `{"e":{}}`）；不再强制输出 `"critique"` 字段（若模型附带则忽略）。
- **边界情况与降级策略**：
  - `client.rs` 将 `parse_patch_alignment` 返回的修正条目覆盖到 Pass 1 `draft_map`；若模型回退输出完整 `items` / `t` 对象，同样兼容接收。

---

### 方案 5：`SmartSplit` 静音/强标点本地预切分 + 计数安全小窗（180 词）

- **目标与预期收益**：将长视频中 50%–75% 原本已足够短或已有清晰停顿/句末标点的片段在本地零成本切分完毕，仅把超过 `max_line_chars` 的长连句送入 LLM 且收紧单批词数上限（`600 -> 180` 词），预期降低 `SmartSplit` **50%–75%** 费用并基本消除计数偏差重试。
- **涉及文件与核心符号**：
  - [smart_split.rs](file:///d:/workspace/mini-sub-tran/crates/core/src/llm/smart_split.rs)：新增 `pre_segment_words_locally`、`SMART_SPLIT_SAFE_MAX_WORDS`、更新 `SplitBatchCache::key`
  - [estimator.rs](file:///d:/workspace/mini-sub-tran/crates/core/src/cost/estimator.rs) & [tauriMock.ts](file:///d:/workspace/mini-sub-tran/src/mocks/tauriMock.ts)
  - [llm_gate.rs](file:///d:/workspace/mini-sub-tran/crates/core/tests/llm_gate.rs)：补充本地预切分跳过 LLM 与混合批测试
- **算法设计**：
  1. **确定性边界切分（`pre_segment_words_locally`）**：
     - 静音边界：`words[i+1].start_ms.saturating_sub(words[i].end_ms) >= 600`（`HARD_PAUSE_SPLIT_MS`）。
     - 强句末标点：`.`、`!`、`?`、`。`、`！`、`？`（附常见缩写/小数点守卫：`Mr.`、`Dr.`、`U.S.`、`e.g.`、数字小数如 `3.14` 不切分）。
     - **微片段合并守卫**：避免切出 1–2 词的碎字幕；若相邻两段间无强句末标点、静音 `< 250 ms` 且合并后总字符数 `<= max_line_chars`，在本地合并。
  2. **分流执行**：
     - 长度 `<= max_line_chars` 的片段：**直接生成 `SubtitleCue`，不调用 LLM**。
     - 长度 `> max_line_chars` 的长片段：送入 LLM，且将单批词数上限收紧至 `SMART_SPLIT_SAFE_MAX_WORDS = 180`（默认 `batch_size * 6` 钳位在 `[60, 180]`），大幅降低模型计数偏差率与 `SPLIT_MAX_ATTEMPTS` 重试。
  3. **后处理与缓存隔离**：
     - 汇总本地直出片段与 LLM 切分片段后按词序拼接，继续执行 `split_oversized_cues`、`enforce_strict_monotonic_word_cues` 与 `1..N` 重编号。
     - 将 `SplitBatchCache::key` 版本前缀升级为 `b"smart_split_v2"`，防止复用旧缓存。

---

### 方案 6：首批预热（Warm-up First Batch）提升 KV Prefix Cache 命中率

- **目标与预期收益**：消除高并发冷启动导致的 KV Cache 击穿，将大任务 `cached_tokens` 命中率从实测 `0%–18%` 稳定提升至 `50%–85%`，预期再降 **15%–40%** 输入费用（在携带长 `global_context` 术语表或 `TwoPassReflection` 时收益尤为显著）。
- **涉及文件与核心符号**：
  - [client.rs](file:///d:/workspace/mini-sub-tran/crates/core/src/llm/client.rs)：`run_transform_pass`
  - [smart_split.rs](file:///d:/workspace/mini-sub-tran/crates/core/src/llm/smart_split.rs)：`run_smart_split`
  - [estimator.rs](file:///d:/workspace/mini-sub-tran/crates/core/src/cost/estimator.rs) & [tauriMock.ts](file:///d:/workspace/mini-sub-tran/src/mocks/tauriMock.ts)：适度上调达预热阈值任务（`batches >= 6`）的 `WARM_CACHE_HIT_RATIO`
- **调度策略**：
  - 触发条件：`windows.len() >= 6`（`WARMUP_MIN_BATCHES`）且 `concurrency > 1` 且静态 `system` 前缀字节数 `>= 256`（短提示不强行串行）。
  - 执行流程：在开启并发池之前，先单独 `await` 第 0 批请求完成（受 `cancel` 取消令牌保护，正常计入进度 `1 / logical_count`），确保服务端 KV Cache 已写入静态 `system` 前缀后，再以完整 `concurrency` 并发派发剩余 `1..` 批。
  - 若第 0 批触发失败或取消，直接短路返回，避免并发下发出多批无效请求浪费 Token。
  - **耗时代价**：仅对 `>= 6` 批的长任务增加 1 个 RTT（约 1–2 秒），短任务完全无感知。

---

## 4. 综合收益预估矩阵（1,500 条字幕长视频基准）

| 优化组合 | `preset-default` 总费用降幅（估算） | `preset-reflection` 总费用降幅（估算） | 主要省钱来源 |
| :--- | :---: | :---: | :--- |
| **Wave 1**（方案 1 + 方案 2 + 方案 3） | **-42% ~ -55%** | **-30% ~ -40%** | 校对增量输出、翻译紧凑键映射、批次数减半 |
| **Wave 1 + Wave 2**（叠加方案 4 + 方案 6） | **-48% ~ -62%** | **-52% ~ -68%** | Pass 2 增量 Patch、高命中 KV Prefix Cache |
| **Wave 1 + 2 + 3**（全量方案 1–6） | **-50% ~ -65%** | **-55% ~ -70%** | 叠加上游 `SmartSplit` 50%–75% 省流与零重试 |

> [!NOTE]
> 每完成一个 Wave 的代码改造，必须**同步更新** [estimator.rs](file:///d:/workspace/mini-sub-tran/crates/core/src/cost/estimator.rs) 中的协议常数与模型（如 `CUE_IN_JSON_TOKENS`、`CUE_OUT_JSON_*`、校对保留比例、`SmartSplit` 本地预切分直出比例及 `WARM_CACHE_HIT_RATIO`）以及 [tauriMock.ts](file:///d:/workspace/mini-sub-tran/src/mocks/tauriMock.ts)，确保前端预估区间与实际消费保持同步校准。

---

## 5. 分阶段任务清单（Wave 1 ~ Wave 3）

### Wave 1：核心协议瘦身与动态合批（方案 1 + 方案 2 + 方案 3 + 估算器同步）

- [x] **Task 1.1（方案 2 & 3 输入/系统前缀改造）**：修改 [prompt.rs](file:///d:/workspace/mini-sub-tran/crates/core/src/llm/prompt.rs)，精简 `build_static_system_prefix`，并将 `build_user_batch_payload` 升级为紧凑 `"prev"` + `"c":{"1":...}` 格式（移除冗余 `"task"` / `"io_mode"` / `"target_language"`），更新 `prompt.rs` 内置单测。
- [x] **Task 1.2（方案 1 校对增量格式与解析器）**：在 [prompt.rs](file:///d:/workspace/mini-sub-tran/crates/core/src/llm/prompt.rs) 为 `SourceToSource` 启用 `{"e":{"1":"..."}}` 输出协议与严格防漏改说明；在 [align.rs](file:///d:/workspace/mini-sub-tran/crates/core/src/llm/align.rs) 实现 `parse_compact_alignment` 与 `parse_patch_alignment`（均内置旧版 `{"items":[...]}` 回退），补齐单测。
- [x] **Task 1.3（方案 1 & 2 & 3 执行器接入）**：在 [client.rs](file:///d:/workspace/mini-sub-tran/crates/core/src/llm/client.rs) 实现 `build_batch_windows`（`MAX_BATCH_TEXT_TOKENS = 1400`），完成批内 `1..N` 映射还原、Patch 合并至原 `source_text` 及 `detect_source_language_drift` 联动，更新 `append_language_guard_hint`。
- [x] **Task 1.4（默认 `batch_size = 40` 与 SQLite 迁移）**：更新 [workflow.rs](file:///d:/workspace/mini-sub-tran/crates/core/src/models/workflow.rs) 与 [tauriMock.ts](file:///d:/workspace/mini-sub-tran/src/mocks/tauriMock.ts) 默认 `batch_size = 40`；在 [db.rs](file:///d:/workspace/mini-sub-tran/crates/core/src/storage/db.rs) 实现 `user_version` `1 -> 2` 迁移（仅更新 `is_builtin = 1` 预设，保护用户自定义预设），补齐 DB 迁移单测。
- [x] **Task 1.5（集成测试与估算器同步）**：同步更新 [llm_gate.rs](file:///d:/workspace/mini-sub-tran/crates/core/tests/llm_gate.rs)、[gate_phase2_pipeline.rs](file:///d:/workspace/mini-sub-tran/crates/core/tests/gate_phase2_pipeline.rs) 的 Mock HTTP 请求/响应夹具，以及 [estimator.rs](file:///d:/workspace/mini-sub-tran/crates/core/src/cost/estimator.rs) / [tauriMock.ts](file:///d:/workspace/mini-sub-tran/src/mocks/tauriMock.ts) 的 Token 估算模型与单测。

### Wave 2：反思模式瘦身与缓存预热（方案 4 + 方案 6）

- [x] **Task 2.1（方案 4 Pass 2 增量 Patch）**：修改 `PromptPhase::ReflectionRefine` 系统前缀与输入格式（`"c":{"1":["src","draft"]}`），移除强制 `"critique"` 要求；在 `client.rs` 接入 `parse_patch_alignment` 合并 Pass 1 `draft_map`，补齐 `prompt.rs` / `align.rs` / `llm_gate.rs` 测试。
- [x] **Task 2.2（方案 6 首批预热调度）**：在 `client.rs::run_transform_pass`（及 `smart_split.rs::run_smart_split`）实现 `WARMUP_MIN_BATCHES = 6` 首批预热串行先行逻辑；在 `llm_gate.rs` 新增并发时序测试，验证第 0 批请求先于第 1..N 批完成发送。
- [x] **Task 2.3（Wave 2 估算器同步）**：更新 `estimator.rs` 与 `tauriMock.ts` 中 `TwoPassReflection` Pass 2 估算常数与多批任务 `WARM_CACHE_HIT_RATIO`。

### Wave 3：`SmartSplit` 本地预切分与安全小窗（方案 5）

- [x] **Task 3.1（方案 5 本地预切分与微片段合并）**：在 [smart_split.rs](file:///d:/workspace/mini-sub-tran/crates/core/src/llm/smart_split.rs) 实现 `pre_segment_words_locally`（`600 ms` 静音 + 句末标点 + 缩写/小数点守卫 + 微片段合并守卫），短于 `max_line_chars` 的片段直接输出零 LLM 调用。
- [x] **Task 3.2（小窗收紧与缓存版本升级）**：将送审批次上限调整为 `SMART_SPLIT_SAFE_MAX_WORDS = 180`，将 `SplitBatchCache::key` 升级至 `smart_split_v2`，补齐 `smart_split.rs` 边界单测与 `llm_gate.rs` 集成测试。
- [x] **Task 3.3（Wave 3 估算器同步与全量 Live E2E 验收）**：更新 `estimator.rs` 与 `tauriMock.ts` 的 `SmartSplit` 预估模型，运行全量静态/单元/集成门禁及真实 API `live_e2e` 质量与费用 A/B 对比验收。

---

## 6. 验证与验收门禁（Verification Matrix）

每次 Wave 提交前，均须在 Windows PowerShell（加载 VS BuildTools `vcvars64.bat` 后执行 Cargo）全部通过以下门禁：

| 检查项 | 执行命令 | 验收通过标准 |
| :--- | :--- | :--- |
| Rust Clippy | `cargo clippy --workspace --all-targets -- -D warnings` | 0 warnings / 0 errors |
| Core 单元与门禁测试 | `cargo test -p mini-sub-core` | 全部 lib 单测、`gate_phase2_pipeline`、`llm_gate`、`probe_integration` 通过 |
| Tauri 契约防漂移 | `cargo test -p mini-sub-tran-app` | 全部通过，含 `export_typescript_bindings_succeeds_without_drift` |
| 前端 & 工作流门禁 | `pnpm.cmd check:workflow`、`pnpm.cmd check:ui`、`pnpm.cmd typecheck`、`pnpm.cmd test:unit` | 全部绿灯，无类型或门禁报错 |
| 真实 API 质量与省流验收 | 配置真实测试 Key 后运行 `cargo test -p mini-sub-core --test live_e2e -- --ignored --nocapture` | 6 语向 `typo_repair >= 0.80`、`glossary_hit >= 0.90`、0 对齐失败；长视频模拟/实测 Token 费用降幅达标 |

---

## 7. 风险登记册与回滚预案

| 风险项 | 影响面 | 预防与自动兜底机制 |
| :--- | :--- | :--- |
| 弱模型/小模型不遵守 `{"e":{...}}` 或 `{"t":{"1":...}}` 格式 | 解析失败触发重试/拆批 | 解析器原生支持旧版 `{"items":[...]}` 回退；若仍失败则走既有 `execute_batch_recursive` 二分降级 |
| `proofread_source` 改为增量后出现同音错别字漏改 | 校对召回率下降 | 提示词显式强调上下文同音词纠错；以 `golden_multilang.json` `>= 80%` 为硬门禁，不达标则调整提示词后重测 |
| `batch_size = 40` 遇到超长口播导致单批输出截断 | 触发整批重试 | 通过 `build_batch_windows`（`MAX_BATCH_TEXT_TOKENS = 1400`）动态提前截断窗口 |
| SQLite `user_version` 迁移误改用户自定义模板 | 破坏用户自建预设 | 迁移 SQL 严格限定 `WHERE is_builtin = 1`（或匹配默认配置），绝不触碰 `is_builtin = 0` 与历史任务快照 |
| 协议省流后预估器未同步导致预估再次偏高 | UI 预估与实际脱节 | 每个 Wave 强制绑定更新 `estimator.rs` 与 `tauriMock.ts` 作为同批交付任务 |

---

## 8. 实施记录（2026-12-05，`fix/cost-token-estimator`）

### 协议落地形态

| 环节 | 用户输入 | 模型输出 | 解析器 |
| :--- | :--- | :--- | :--- |
| `proofread_source` | `{"prev":["…"],"c":{"1":"…"}}` | `{"e":{"2":"…"}}`（仅改动项） | `parse_patch_alignment` |
| `translate` | 同上 | `{"t":{"1":"…"}}` | `parse_compact_alignment` |
| `bilingual_to_target` | `"c":{"1":["src","tgt"]}` | `{"t":{"1":"…"}}` | `parse_compact_alignment` |
| `reflection_translate` Pass 2 | `"c":{"1":["src","draft"]}` | `{"e":{"4":"…"}}`（无 `critique`） | `parse_patch_alignment` |

- 所有解析器均保留旧版 `{"items":[{"id":…,"text":…}]}` 回退；越界/重复/空值一律 `LlmAlignmentFailed`，交由既有重试与二分拆批处理。
- 批内 `1..N` 映射在 `client.rs` 还原为全局 `cue.id`，上层 `run_transform_pass` / `SubtitleDocument` 无感知。
- `detect_source_language_drift` 改为在「Patch 合并后的完整 map」上执行，行为不变。

### 调度与本地化

- `build_batch_windows`：`max_cues = batch_size` 与 `MAX_BATCH_TEXT_TOKENS = 1400` 双封顶，长独白自动提前收口。
- 首批预热：`windows >= 6` && `concurrency > 1` && 静态前缀 `>= 1024` 字节时先单独 `await` 第 0 批；`run_smart_split` 同样适用（实际基础前缀约 733 字节，带术语表时达标）。
- `SmartSplit`：`pre_segment_words_locally` 按 `600 ms` 静音 / 句末强标点 / 超长句弱标点切分，`<= max_line_chars` 的片段本地直出零调用；送审批次上限 `SMART_SPLIT_SAFE_MAX_WORDS = 180`；`SplitBatchCache::key` 前缀升级为 `smart_split_v2`。
- 默认 `batch_size`：`LlmNodeConfig::default` 与三个内置 transform 预设 `20 -> 40`（`smart_split` 保持 30）；SQLite `user_version 1 -> 2` 仅就地改写 `is_builtin = 1` 且仍为 `20` 的 `batch_size`，自定义预设与任务快照不受影响。

### 估算器同步

- `estimator.rs` / `tauriMock.ts` 同步：紧凑 key 开销（输入 `2.6`、双语/草稿 `2.0`、输出 `2.2–3.2`）、校对 Patch 保留比例 `15%–30%`、Pass 2 `20%–45%`、`WARM_CACHE_HIT_RATIO 0.60`（仅 `batches >= 6` 生效）、`SmartSplit` 本地直出后仅 `25%–50%` 词量送审。
- 长视频基准预测（相对改造前实测基线）：`proofread` 约 **-49% tokens / -66% 费用**，`translate` 约 **-37% tokens / -31% 费用**，与第 4 节收益矩阵一致。

### 门禁结果

| 门禁 | 结果 |
| :--- | :--- |
| `cargo clippy --workspace --all-targets -- -D warnings` | 通过 |
| `cargo test -p mini-sub-core` | 194 lib + 34 集成测试全部通过 |
| `cargo test -p mini-sub-tran-app` | 12 项通过（含 bindings 防漂移） |
| `pnpm typecheck` / `check:ui` / `check:workflow` | 通过 |
| `pnpm test:unit` | 9 文件 63 用例全部通过（本机 Temp 目录写入 EPERM 为沙箱环境噪声） |
| `live_e2e`（真实 API，2026-12-05 23:43 执行） | **通过**：`cargo test -p mini-sub-core --test live_e2e -- --ignored --nocapture`，2 项 ok（全流程 + 6 语向），详见下方 A/B |

### Code Review 修复（第二轮）

| 项 | 修复要点 |
| :--- | :--- |
| P0-1 | `build_user_batch_payload` 判断顺序改为「反思/批评阶段草稿」优先，`BilingualToTarget + TwoPassReflection` Pass 2 不再误用旧 `target_text`；新增两组单测覆盖 Pass 1/Pass 2 载荷。 |
| P0-2 | 新增 `parse_legacy_items_alignment`：旧版 `{"items":[...]}` 整批按 `1..=N` 批内序号映射，全部命中后再回退全局 ID 精确匹配；`parse_compact_alignment` 与 `parse_patch_alignment` 共用该回退，并补充「第 2 批 `1/2/3 → 41/42/43`」单测。 |
| P0-3 | `WARMUP_MIN_SYSTEM_PREFIX_BYTES` 回调至 `256`（对齐 64-token 缓存块），默认 `translate` 前缀约 733 B 即可预热；新增 `warmup_triggers_for_default_translate_without_glossary` 集成测试。 |
| P0-4 | `ReflectionRefine` 前缀不再写死 `in the target language`，长度约束改为 `concise without losing meaning`；新增 `reflection_refine_prefix_never_pins_a_foreign_target_language`。 |
| P1-5 | `is_protected_dot` 允许点号参与缩写判定（`i.e.` / `a.m.` / `U.K.` / `Ph.D.`），并守卫纯点 token；微片段合并改用真实拼接长度，CJK 不再多算 1 个空格。 |
| P1-6 | 估算器：移除 `>=100` 多位数 ID 惩罚、批信封下调至 `6/10`、预热后仅 1 个冷批、`SmartSplit` 事后改用 `plan_split_jobs` 精确计划（全本地直出为 0）、`SPLIT_RETRY_MAX_FACTOR` 收敛至 `1.10`、Post-ASR 改用 `build_batch_windows` 真实批次数。`tauriMock.ts` 同步常数（该 mock 只实现 Pre-Run，无 Post-ASR/SmartSplit 事后模型）。 |
| P1-7 | `build_batch_windows` 增加第二列预算（`WindowSecondColumn::{None,Drafts,ExistingTarget}`），双列长口播不再超预算，附单测。 |
| P2-8 | 系统前缀重新凝练：协议本体 `SourceToSource = 140.3`、`translate = 83.7`、`ReflectionRefine = 127.9 tokens`（含内置任务模板分别 `188.9 / 103.5 / 147.7`），并精简了与协议重复的内置校对模板文本。 |
| P3-9 | 全部改动 `.rs` 已 `rustfmt --edition 2021` 格式化并通过 `--check`。 |
| P3-10 | 先按「未执行」保持 Task 3.3 未勾选；2026-12-05 23:43 真实 API `live_e2e` 通过后已勾选，并记录 A/B 数据与长视频口径说明。 |

### 真实 API A/B 验收（deepseek-flash，2026-12-05）

**质量硬门禁（6 语向）**：`hard_gates=true` ×6，`glossary_hit=100%` ×6，`typo_fix=100% (4/4)` ×6；LLM-as-a-Judge：SinglePass 均分 4.33，TwoPassReflection 均分 4.75–5.00，均未低于改造前基线（4.25/4.50 量级）。

**费用 A/B（同数据集 6 语向，`preset-reflection` 的 proofread + reflection 两阶段，同口径）**

| 指标 | 改造前（20261129-150345-multilang） | 改造后（20261205-154345-multilang） | 变化 |
| :--- | ---: | ---: | ---: |
| Prompt tokens | 8,098 | 6,030 | **-25.5%** |
| Completion tokens | 2,537 | 1,229 | **-51.6%** |
| 总 tokens | 10,635 | 7,259 | **-31.7%** |
| 费用 (CNY) | 0.018246 | 0.010946 | **-40.0%** |

**全流程 A/B（同一 13.8 s 测试视频、同一 preset，extract→asr→smart_split→proofread→reflection）**

| 指标 | 改造前（20261129-150345） | 改造后（20261205-154345） | 变化 |
| :--- | ---: | ---: | ---: |
| Prompt tokens | 1,606 | 1,240 | -22.8% |
| Completion tokens | 347 | 150 | -56.8% |
| 总 tokens | 1,953 | 1,390 | -28.8% |
| 费用 (CNY) | 0.002367 | 0.001589 | **-32.9%** |
| Retries | 0 | 0 | 持平 |

> [!IMPORTANT]
> 上述两个 A/B 都是短样本（6 条字幕 / 13.8 s 视频），单批静态前缀与信封开销占主导，因此降幅低于第 4 节对 1,500 条字幕长视频的 **-50%～-65%** 预测区间；该长视频口径目前仍是估算器模型预测（Profile A/B 预测 proofread ≈ -66% 费用、translate ≈ -31%～-37%），尚未用真实长视频实测。

**顺带修复的真实缺陷**：首轮 live_e2e 暴露 deepseek 网关在 `response_format=json_object` 时要求提示词包含字面量 `json`；前一轮前缀瘦身把它删掉了，导致每个 transform 请求先吃一次 HTTP 400 再降级重试（proofread 1 次、reflection 2 次重试）。已在协议行补回 `JSON` 一词，重试归零，上表即修复后的结果。
