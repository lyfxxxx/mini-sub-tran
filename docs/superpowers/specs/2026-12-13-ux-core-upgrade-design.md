# mini-sub-tran UX Experience & Core Architecture Upgrade Design Specification

> **Status**: Approved · Audited against `main@2a54043`  
> **Branch**: `feat/ux-core-upgrade` (directly in workspace, **no Git worktree**)  
> **Workflow Tier**: `L3` (cross-stack `crates/core` + `src-tauri` + `src/bindings.ts` + `src/` + `e2e/`)  
> **Authoritative Gate Docs**: [ui-design-system.md](../../ui-design-system.md), [ui-layout-spec.md](../../ui-layout-spec.md), [ux-design-system.md](../../ux-design-system.md), [motion-design-system.md](../../motion-design-system.md), [development-workflow.md](../../development-workflow.md)

---

## 0. Audit Reconciliations & Non-Negotiable Engineering Guardrails

1. **Git Branch Policy**: Work directly on `feat/ux-core-upgrade` without creating a separate worktree. Preserve any pre-existing unstaged local `Cargo.toml` edit without reverting or staging it.
2. **UI & Motion Compliance (`G3-UI` / `G3-MOTION`)**:
   - Minimum body/UI font size in `src/` is `12px` (`text-xs`). Prototype sizes (`10.5px`, `11px`) MUST be promoted to `12px` (`text-xs`).
   - Strictly forbid `transition-all` / `transition: all`, `uppercase` / `tracking-wide*` in `.vue` templates, and solid `var(--accent)` background on `SidebarNav.vue` or `role="tab"` controls.
   - Maintain `transition-duration: 0s` on `[data-testid="cue-row"]`, its 4 cue inputs (`cue-start-*`, `cue-end-*`, `cue-source-*`, `cue-target-*`), and `[data-testid="preview-primary-line"]` / `[data-testid="preview-secondary-line"]` (`UX-G2-1` / `UX-G2-2`).
   - Single-layer `.clarity-card` architecture; zero prototype-only simulation/debug buttons in production views.
   - Keep `AGENTS.md <= 40` lines untouched.
3. **IPC & Mock Parity**:
   - Every Rust command/event/type change must run `$env:UPDATE_BINDINGS="1"; cargo test -p mini-sub-tran-app export_typescript_bindings` to keep `src/bindings.ts` synchronized without drift.
   - Update `src/api/client.ts` and `src/mocks/tauriMock.ts` symmetrically for every command, DTO field, event payload, and built-in template.
4. **Security Boundaries**:
   - `reveal_in_file_manager_impl` validates canonicalized paths against the asset whitelist plus exact canonical matches to persisted `tasks.source_media_path` values only (file-exact, never whitelisting entire user media parent folders or `shell:*` permissions).
   - Safe task deletion cancels active pipeline/export handles (waiting up to 2s), removes SQLite records and task cache directories only, and **never deletes source media files or exported outputs**.
5. **Four-Locale Completeness**: All UI additions require complete, non-empty translations and matching `{placeholders}` across `zh-CN`, `zh-TW`, `en-US`, and `ja-JP`.

---

## R1. Pipeline Invalidation & Preflight State Machine Fix

### Root Causes Audited in Codebase
- `crates/core/src/pipeline/runner.rs::compute_preflight` previously indexed `existing_runs.get(idx)` positionally instead of matching by `node_id`.
- `PipelineRunner::run_task` previously called `collect_preserved_step_costs(&existing_runs[..inv_idx])` positionally (line 313 & line 1761), which also misaligns preserved costs whenever nodes were inserted, deleted, or reordered.
- `TaskDetailDto` exposed only `invalidated_from: Option<usize>` without distinguishing snapshot edits from global ASR routing drift, deleted local cache, or incomplete prior runs.

### Design
1. **Enum `InvalidationReason` (`crates/core/src/models/task.rs`)**:
   ```rust
   #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
   #[cfg_attr(feature = "specta", derive(specta::Type))]
   #[serde(rename_all = "snake_case")]
   pub enum InvalidationReason {
       NodeConfigChanged,
       GlobalAsrChanged,
       TaskParamsChanged,
       TopologyChanged,
       CacheMissing,
       PreviousRunIncomplete,
   }
   ```
2. **`PreflightOutcome`, Intrinsic vs Routing Hash & Node-ID Lookup (`crates/core/src/pipeline/hash.rs` & `runner.rs`)**:
   - Add `pub struct PreflightOutcome { pub invalidated_from: Option<usize>, pub invalidation_reason: Option<InvalidationReason> }`.
   - Add `PipelineRunner::inspect_run_preflight(&self, task_id: &str, rerun_from: Option<usize>, allow_overwrite_proofread: bool) -> CoreResult<PreflightOutcome>`.
   - Keep `check_run_preflight(...) -> CoreResult<Option<usize>>` delegating to `inspect_run_preflight` for backward compatibility.
   - Update `compute_node_config_hash_with_asr_routing` (`hash.rs`): for `NodeKind::Asr` when `asr_routing_sig` is `Some(sig)`, compute `intrinsic = sha256_hex(intrinsic_payload)` and return `format!("{intrinsic}:{sig}")`; when `asr_routing_sig` is `None` (or non-ASR nodes), return `intrinsic` unchanged (keeping `compute_node_config_hash` byte-identical).
   - Inside `compute_preflight`, index `existing_runs` into `HashMap<&str, &NodeRunRecord>` keyed by `node_id` and evaluate nodes with this deterministic classification priority table:
     1. No prior run for `node.id`: `PreviousRunIncomplete` if `existing_runs.is_empty()` or `task.status == TaskStatus::Pending`, else `TopologyChanged`.
     2. `prev.node_kind != node.kind` (or extra leftover runs in `existing_runs` outside `task.workflow_snapshot.nodes` at the trailing boundary): `TopologyChanged`.
     3. `!node.enabled`:
        - If `prev.status == NodeStatus::Skipped && prev.config_hash.as_deref() == Some(expected_hash.as_str())` -> valid;
        - Else if `prev.status == NodeStatus::Completed || prev.status == NodeStatus::Skipped` -> `NodeConfigChanged`;
        - Else (`Pending | Running | Failed | Cancelled | Invalidated`) -> `PreviousRunIncomplete`.
     4. `node.enabled && prev.status != NodeStatus::Completed`:
        - If `prev.status == NodeStatus::Skipped` -> `NodeConfigChanged` (step re-enabled);
        - Else -> `PreviousRunIncomplete`.
     5. `prev.config_hash.as_deref() != Some(expected_hash.as_str())`:
        - `NodeKind::ExtractAudio` -> `TaskParamsChanged`.
        - `NodeKind::Asr`: compare `prev_intrinsic = prev.config_hash.as_deref().and_then(|h| h.split(':').next())` with `intrinsic_hash = compute_node_config_hash(...)`:
          - If `prev_intrinsic == Some(intrinsic_hash.as_str())` and `node.asr_config.as_ref().is_none_or(|c| c.is_noop())` -> `GlobalAsrChanged`;
          - Else -> `NodeConfigChanged`.
        - `NodeKind::SmartSplit | NodeKind::LlmTransform` -> `NodeConfigChanged`.
     6. Hashes and statuses match, but required disk artifact (`audio.wav` or `steps/<id>.json`) is missing -> `CacheMissing`.
   - Fix `collect_preserved_step_costs` to look up `runs_by_id.get(node.id.as_str())` over `&task.workflow_snapshot.nodes[..inv_idx]` instead of `&existing_runs[..inv_idx]`.
3. **IPC Exposure (`src-tauri/src/commands/tasks.rs`)**:
   - Add `pub invalidation_reason: Option<InvalidationReason>` to `TaskDetailDto` and populate from `inspect_run_preflight`.
4. **Frontend Behavior (`PipelineStepList.vue` & `TaskDetailView.vue`)**:
   - Completed nodes whose task-level invalidation reason is `global_asr_changed` or `cache_missing` (with no unsaved local edits) remain visually completed (`completed`) rather than falsely flagged `invalidated`, accompanied by a concise notice banner and tooltip hint indicating what drifted and that rerunning will regenerate affected steps.
   - `topology_changed`, `node_config_changed`, and `task_params_changed` render `invalidated` badges cleanly from `invalidated_from` onward with clear per-node "Cache Hit" vs "Will Rerun" tags.

---

## R2. Multi-Currency (11 Currencies) & Live Exchange Rates

1. **11-Variant `Currency` Enum (`crates/core/src/models/provider.rs`)**:
   - Variants (deriving `PartialOrd, Ord` for deterministic `BTreeMap` ordering):
     `Usd`, `Cny`, `Eur`, `Jpy`, `Gbp`, `Hkd`, `Twd`, `Krw`, `Cad`, `Aud`, `Sgd`.
   - Serde `snake_case` names: `"usd"`, `"cny"`, `"eur"`, `"jpy"`, `"gbp"`, `"hkd"`, `"twd"`, `"krw"`, `"cad"`, `"aud"`, `"sgd"`.
2. **`ExchangeRatesSnapshot` & `AppSettings` (`crates/core/src/models/provider.rs`)**:
   ```rust
   #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
   #[cfg_attr(feature = "specta", derive(specta::Type))]
   pub struct ExchangeRatesSnapshot {
       pub base: Currency,
       pub rates: BTreeMap<String, f64>,
       pub updated_at: Option<String>,
       pub source: String,
       pub is_fallback: bool,
   }
   ```
   - Rate keys in `rates` and `manual_exchange_rates` use canonical uppercase ISO 4217 currency codes (`"USD"`, `"CNY"`, `"EUR"`, `"JPY"`, `"GBP"`, `"HKD"`, `"TWD"`, `"KRW"`, `"CAD"`, `"AUD"`, `"SGD"`), meaning `1 USD = rate[CODE]`. Lookup helpers normalize case (`to_ascii_uppercase()`).
   - Incremental `#[serde(default)]` fields on `AppSettings`:
     - `pub display_currency: Option<Currency>` (when `None`, frontend infers default from active UI locale: `zh-CN -> cny`, `zh-TW -> twd`, `ja-JP -> jpy`, `en-US -> usd`, etc.)
     - `pub exchange_rates: Option<ExchangeRatesSnapshot>`
     - `pub manual_exchange_rates: BTreeMap<String, f64>`
     - `pub use_manual_exchange_rates: bool`
     - Keep legacy `pub usd_to_cny_rate: Option<f64>` untouched for backward compatibility; when loading/applying manual overrides without `"CNY"` entry, migrate/honor legacy `usd_to_cny_rate`.
3. **Exchange Service (`crates/core/src/cost/exchange.rs`)**:
   - `builtin_fallback_rates() -> ExchangeRatesSnapshot` with realistic defaults for all 11 currencies (`is_fallback: true`, `source: "builtin".into()`).
   - `parse_frankfurter_response(raw: &str)` and `parse_er_api_response(raw: &str)` pure parsers for unit testing.
   - `async fn fetch_live_exchange_rates(proxy_url: Option<&str>) -> CoreResult<ExchangeRatesSnapshot>`:
     - Primary: `https://api.frankfurter.app/latest?from=USD&to=CNY,EUR,JPY,GBP,HKD,KRW,CAD,AUD,SGD` (5s timeout, respects `proxy_url`).
     - Supplement/Fallback: `https://open.er-api.com/v6/latest/USD` to fill `TWD` and any missing currencies (or act as full fallback if Frankfurter fails).
     - Fills any remaining missing codes from `builtin_fallback_rates()` so all 11 codes are always present.
   - `convert_amount(amount: f64, from: Currency, to: Currency, rates: &ExchangeRatesSnapshot) -> Option<f64>`.
4. **Aggregator Refactor (`crates/core/src/cost/estimator.rs`)**:
   - Refactor `CurrencyAccumulator` from hardcoded `usd`/`cny` struct fields to `BTreeMap<Currency, CurrencyAmount>` supporting all 11 currencies seamlessly.
   - Keep `aggregate_task_cost` / `aggregate_batch_cost` backward-compatible when callers explicitly pass `Some(usd_to_cny_rate)` (preserving existing unit tests), while `PricingContext::from_settings_and_providers` sets `usd_to_cny_rate: None` so task summaries retain raw source currencies in `totals_by_currency`.
5. **Tauri Commands (`src-tauri/src/commands/config.rs` & `lib.rs`)**:
   - `get_exchange_rates`: returns effective rates (stored non-fallback or builtin fallback + manual override layer if enabled; never blocks UI on error).
   - `refresh_exchange_rates`: invokes `fetch_live_exchange_rates(settings.proxy_url.as_deref())`, persists `settings.exchange_rates` on success, and falls back gracefully on offline/error.
6. **Frontend Multi-Currency & FX UI**:
   - `src/utils/currency.ts` + `src/utils/format.ts`: currency metadata (symbol, ISO code, localized label), `defaultDisplayCurrencyForLocale`, `resolveEffectiveRates(settings, snapshot)`, `formatDualCurrency`, `formatDualCurrencyRange`, `formatMixedTotals` (same currency shows single formatted value; different currency shows converted primary + original in parentheses).
   - Add 11-currency `<select>` to `LlmConfigModule.vue`, `CloudAsrEditorModal.vue`, and `AsrConfigModule.vue` wizard cloud form.
   - Upgrade `SettingsView.vue` legacy `usd_to_cny_rate` input into "费用与汇率" section: display currency `<select>`, live FX status + sample rate preview + Refresh button, collapsible manual override toggle + per-currency manual rate inputs.
   - Apply dual-currency display to `CostSummaryPopover.vue`, `BatchView.vue`, `TaskDetailView.vue`, `PipelineStepList.vue`, and `NewTaskView.vue`.

---

## R3. Proofread Fast Navigation & Interactive Timeline

1. **Shared `src/components/SubtitleTimelineNavigator.vue`**:
   - Zero audio decoding (`media_probe.duration_ms` preferred, fallback to last `cue.end_ms`).
   - Props: `cues`, `totalDurationMs`, `currentCueId`, `variant` (`'bar' | 'compact'`), `issueMarkers` (`Array<{ cueId: number; startMs: number; severity: 'danger' | 'warning' }>`), `showStepButtons`, `disabled`.
   - Emits: `jump({ index, cue, ms, commit })`, `step(-1 | 1)`.
   - Interactions:
     - $O(\log N)$ binary search by `cue.start_ms` on pointer click/drag.
     - Pointer hover & drag `instant: true` `AppTooltip` showing `HH:MM:SS` / `#id` text.
     - `commit: false` on pointer drag move, `commit: true` on pointer up / click / keyboard navigation.
     - Proportional cue density visualization and 2px semantic issue markers on the track.
     - Quick jump input accepting `#id`, `MM:SS`, `HH:MM:SS`, or seconds (`750` / `750s`) + keyboard Left/Right stepping when track focused.
2. **Integration in `ProofreadTable.vue`**:
   - Mount `SubtitleTimelineNavigator` (`variant="bar"`) below the toolbar with live `issueMarkers` derived from quality warnings/errors.
   - Add Prev/Next quality issue stepper buttons alongside quick `#id` / `MM:SS` jump.
   - Clicking/jumping calls `rowVirtualizer.scrollToIndex(index, { align: 'center' })` and triggers a 600ms jump-highlight pulse **without adding any CSS `transition` property to `[data-testid="cue-row"]` or its 4 inputs (`cue-start-*`, `cue-end-*`, `cue-source-*`, `cue-target-*`)** so `UX-G2-1` zero-transition guarantee holds 100%.
   - Sync `currentCueId` back to timeline during virtual list scrolling without causing search `<input>` focus loss.

---

## R4. Style Preview Full-Cue Searchable Picker & Timeline Scrubbing

1. **Remove `.slice(0, 50)` / Cue Limit (`src/components/StylePreviewPanel.vue`)**:
   - Render all cues through a lightweight searchable combobox/popover (`data-testid="preview-cue-picker"`) searchable by `#id`, source text, target text, or timestamp.
   - Add Prev/Next cue stepper controls and mount `SubtitleTimelineNavigator` (`variant="compact"`, `showStepButtons: true`).
2. **Debounced Frame Scrubbing & Sequence Guard**:
   - While dragging (`commit: false`), update preview subtitle overlay text immediately (keeping `preview-primary-line` / `preview-secondary-line` `transition-duration: 0s` per `UX-G2-2`).
   - On release or settled `180ms` debounce (`commit: true`), invoke `extractPreviewFrame` with a monotonic `frameRequestSeq` guard so out-of-order async responses never overwrite newer frame selections.

---

## R5. NewTaskView Empty State & Per-File Batch Configuration

1. **Empty State (`files.length === 0`)**:
   - Centered minimalist drop zone (`data-testid="new-task-dropzone"`, with primary button `data-testid="pick-files-btn"` / `browse-files-btn` clarity).
   - Hide workflow configuration cards and sticky checkout footer (`start-tasks-btn`) until at least one file is added.
   - Display a concise one-line summary of active defaults beneath the drop zone.
2. **Populated State (`files.length > 0`)**:
   - Smooth `<Transition name="stage-reveal">` entry adhering to `docs/motion-design-system.md` (only `opacity` and `transform`, respecting `prefers-reduced-motion`).
   - Dual editing scope:
     - **"全部文件统一配置" (`activeFileIndex === null`)** for shared edits across non-overridden files, AND
     - **Click any file row (`activeFileIndex = idx`)** to customize that single file's independent `WorkflowSnapshot`, `sourceLanguage`, `targetLanguage`, `globalContext`, and `selectedAudioTrack` (showing a subtle "已独立配置" / customized indicator badge).
   - Provide clear actions: **"将当前配置同步至全部文件"** and **"恢复跟随统一配置"**.
   - Re-run per-file `estimateTaskCost` (150ms debounce) whenever active file parameters/workflow change.
   - Sticky footer renders aggregate batch dual-currency cost + concurrent ETA interval (`cloud_concurrency`-aware), plus selected-file subtotal & token estimate.

---

## R6. Safe Task Deletion, Batch Deletion & Source Media Reveal Whitelist

1. **Backend Data & Storage (`crates/core`)**:
   - `TaskHistoryItem` (`crates/core/src/storage/db.rs`): add `pub source_media_path: String` and populate from `tasks.source_media_path`.
   - `AppDatabase::delete_task(&self, task_id: &str) -> CoreResult<()>` & `AppDatabase::delete_tasks_batch(&self, task_ids: &[String]) -> CoreResult<Vec<String>>`:
     - Execute inside a SQLite transaction (`tasks` deletion cascades `node_runs`).
     - Update or delete affected `batches` rows (`batches.task_ids_json`: prune deleted IDs and delete empty `batches` rows).
   - `AppDatabase::list_task_source_media_paths(&self) -> CoreResult<Vec<String>>` for reveal whitelist checks.
   - `TaskCacheStore::task_cache_bytes(&self, task_id: &str) -> CoreResult<u64>`: returns size of validated per-task cache dir (`clear_task` already exists for safe recursive deletion).
   - `JobScheduler::is_task_active(&self, task_id: &str) -> bool` & `JobScheduler::cancel_and_wait_task(&self, task_id: &str, timeout: Duration) -> bool`: cancels pipeline + export tokens and awaits token cleanup up to `timeout` (2s) so Windows file handles close before `clear_task`.
2. **Backend Tauri Commands & Reveal Security (`src-tauri`)**:
   - Add `DeleteTaskResult { pub deleted_ids: Vec<String>, pub freed_bytes: u64 }`.
   - Add Tauri commands `delete_task(task_id: String) -> Result<DeleteTaskResult, CoreErrorPayload>` and `delete_tasks_batch(task_ids: Vec<String>) -> Result<DeleteTaskResult, CoreErrorPayload>`. Both run `cancel_and_wait_task(..., 2s)`, compute `task_cache_bytes`, delete DB rows, then run `clear_task`, never touching `source_media_path` or exported outputs.
   - Extend `reveal_in_file_manager_impl` (`src-tauri/src/commands/asr_models.rs`): besides asset directories and configured local models, allow exact canonical matches to persisted `tasks.source_media_path` strings from SQLite (exact file match `canonical == task_canonical`, never `starts_with` on parent directory).
3. **Frontend Sidebar (`src/components/SidebarNav.vue` & `src/stores/useTaskStore.ts`)**:
   - Task rows expose hover / focus-visible actions: reveal source media folder (`revealInFileManager(item.source_media_path)`) and delete task (confirmation modal explicitly stating source media and exports remain untouched, warning if task is currently running).
   - Add batch manage toggle in sidebar history section (multi-select checkboxes, select all, batch delete button + confirmation).
   - Redirect automatically if the currently active task is deleted.

---

## R7. Unified `AppTooltip` Primitive & Workflow Dock Polish

1. **`src/components/AppTooltip.vue` & `src/composables/useTooltip.ts`**:
   - Single root `<Teleport to="body">` floating layer at `z-[90]`, `pointer-events: none`, `role="tooltip"`.
   - Show/hide delays: standard `280ms` show / `80ms` hide (`instant: true` bypasses delay for interactive timeline scrubbing).
   - Automatic viewport flipping & edge clamping (`>= 8px` viewport padding).
   - Typography `>= 12px` (`text-xs`), zero `transition-all`, honors `prefers-reduced-motion`.
2. **`src/views/WorkflowPresetsView.vue` & Dock Alignment**:
   - Change `dockOpen` default from `true` to `false`.
   - Collapse `dockOpen = false` and clear `selectedNodeId` whenever switching presets.
   - Selecting any workflow node opens the dock; keep `preset-dock-toggle-btn` and `task-dock-toggle-btn` right-aligned in `WorkspaceHeader #actions` with zero duplicate close button inside `ResizableRightDock`.
   - Empty right-dock state replaces `<ChevronRight>` icon with `MousePointerClick` + explicit two-line guidance title & subtitle.

---

## R8. Built-in Subtitle Style Templates (7 Presets & DB v4 Migration)

1. **`SubtitleStyleTemplate::builtin_templates()` (`crates/core/src/models/style.rs`)**:
   - Preserve the 4 original IDs with refined styling (`background_opacity` as `f32` in `0.0..=1.0`) and add 3 new presets (total **7 presets**):
     1. `style-classic` (`style.template.classic`): Classic White / black outline (`2.2` / `1.6`), `TargetTop`.
     2. `style-cinema` (`style.template.cinema`): Cinema Yellow (`#FACC15` bold primary + italic `#F3F4F6` secondary), `TargetTop`.
     3. `style-boxed` (`style.template.boxed`): Podcast Dark Box (`#111827` box opacity `0.78` / `0.62`, outline `0`), `TargetTop`.
     4. `style-minimal` (`style.template.minimal`): Netflix Clean Minimal (fine outline `0.6` / `0.4`, soft shadow `2.5` / `2.0`), `TargetTop`.
     5. `style-broadcast` (`style.template.broadcast`): Broadcast News High-Contrast (`#0F172A` opacity `0.85` / `0.75`, crisp yellow/white tracks), `TargetTop`.
     6. `style-bilingual-study` (`style.template.bilingual_study`): Bilingual Study (`BilingualOrder::SourceTop`, primary `#93C5FD` 38px opacity `0.64`, secondary `#FFFFFF` 44px bold opacity `0.76`).
     7. `style-vertical-short` (`style.template.vertical_short`): Vertical Short-Form Clip (larger centered bottom margin `96`, bold `#FFFFFF` 56px + `#FDE047` secondary, strong outline `2.8`).
2. **SQLite Schema `user_version` v3 -> v4 Migration (`crates/core/src/storage/db.rs`)**:
   - Ensure `node_runs.started_at TEXT` column exists via `PRAGMA table_info(node_runs)` + `ALTER TABLE` if missing.
   - Refresh built-in style templates ONLY where `is_builtin = 1` and idempotently insert the 3 new builtin templates (`style-broadcast`, `style-bilingual-study`, `style-vertical-short`). Never modify user templates where `is_builtin = 0`.
   - Bump `PRAGMA user_version = 4`.
3. **Frontend Mini Preset Picker (`StylePreviewPanel.vue`)**:
   - Render compact visual mini-cards alongside `<select data-testid="style-template-select">` (preserving existing `data-testid` contract) showing all 7 presets plus any user-saved custom templates.

---

## R9. Stage Duration Telemetry & Real-Time LLM Batch Progress

1. **Node Start Timestamp (`started_at`)**:
   - Add `#[serde(default)] pub started_at: Option<String>` to `NodeRunRecord` and persist in SQLite `node_runs.started_at`.
   - Populate `started_at = Some(Utc::now().to_rfc3339())` in `build_running_record` and carry that timestamp into completed/failed `NodeRunRecord` (`PipelineRunner`).
2. **Real-Time Batch Telemetry (`llm/client.rs`, `llm/smart_split.rs`, `runner.rs`, `events.rs`)**:
   - Extend `PipelineEvent::NodeProgress` and `NodeStatusEvent` with:
     - `pub completed_batches: Option<u32>`
     - `pub total_batches: Option<u32>`
     - `pub partial_usage: Option<TokenUsage>`
   - Wire throttled (~500ms or per-batch) batch telemetry emission from `LlmClient` and `run_smart_split` up through `PipelineRunner` to `NodeStatusEvent`, alongside incremental partial `CostUpdated` emissions so running steps show live batch counts, live token counts, and accrued spend without flashing `$0.00` before batch 1 finishes.
3. **Hardware-Aware Duration Estimation (`cost/estimator.rs` & `AppState`)**:
   - Add `#[serde(default)] pub estimated_duration_ms_min: Option<u64>`, `estimated_duration_ms_max: Option<u64>` to `StepCostSummary`, and `estimated_total_duration_ms_min: Option<u64>`, `estimated_total_duration_ms_max: Option<u64>` to `TaskCostSummary`.
   - Cache `HardwareProfileDto` in `AppState` and compute realistic duration intervals per stage (ExtractAudio via FFmpeg demux speed factor, Local vs Cloud ASR weighted by GPU accel / VRAM / tier, SmartSplit & LlmTransform weighted by estimated tokens / effective throughput / concurrency / TwoPassReflection multiplier).
4. **Dual Proportion Bars in `PipelineStepList.vue`**:
   - **Keep** the existing 4-segment Token Context Meter untouched and accurate.
   - **Add** the Stage Duration Proportion Bar below/beside it showing relative stage times + hover tooltip breakdown, live elapsed `mm:ss` ticker for running steps, ETA countdown when progress `>= 10%`, LLM batch counter (`completed_batches / total_batches`), and live accumulated token count.
