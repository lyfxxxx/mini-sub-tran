# mini-sub-tran UX Experience & Core Upgrade Implementation Plan (L3 Superpowers)

> **Design Spec**: [2026-12-13-ux-core-upgrade-design.md](../specs/2026-12-13-ux-core-upgrade-design.md)  
> **Branch**: `feat/ux-core-upgrade` (in main workspace, **no Git worktree**)  
> **Subagent Assignment**: Delegate each phase to OpenCode (`opencode-go/deepseek-v4.1-flash`, `isolation: "shared"`) following strict TDD (`RED -> GREEN -> REFACTOR`) with mandatory planner code review between phases.  
> **Shell**: Windows PowerShell 5.1 (`;` separator, `pnpm.cmd`, `$env:UPDATE_BINDINGS="1"`).

---

## Global Invariants (Checked at Every Phase)
1. **Do NOT touch or stage pre-existing `Cargo.toml` local tweak** (`[profile.dev.package."*"] debug = false`). Always `git add <explicit paths>`.
2. Keep `AGENTS.md` unchanged (`<= 40` lines).
3. Zero `transition-all` / `transition: all`, zero `< 12px` font sizes, zero `uppercase` / `tracking-wide*` in `.vue` templates, zero solid `var(--accent)` background on sidebar nav / tabs, zero transitions on `cue-row` / inputs / preview overlay lines (`UX-G2-1`, `UX-G2-2`).
4. All 4 locale files (`zh-CN`, `zh-TW`, `en-US`, `ja-JP`) must stay 100% in sync on keys and `{placeholders}`.

---

## Phase 1: Rust Core, SQLite v4, Multi-Currency/FX, Safe Delete, Telemetry & Bindings

### Goal
Deliver the complete backend foundation, SQLite v3 -> v4 migration, `tauri-specta` TypeScript bindings, `src/api/client.ts`, and `src/mocks/tauriMock.ts` so `cargo test --workspace`, `export_typescript_bindings`, and `pnpm.cmd typecheck` pass with zero errors.

### Task 1.1: Core Domain Models (`crates/core/src/models/`)
- **`crates/core/src/models/task.rs`**:
  - Add `InvalidationReason` enum (`NodeConfigChanged`, `GlobalAsrChanged`, `TaskParamsChanged`, `TopologyChanged`, `CacheMissing`, `PreviousRunIncomplete`) deriving `Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize` + `#[cfg_attr(feature = "specta", derive(specta::Type))]` + `#[serde(rename_all = "snake_case")]`.
  - Add `#[serde(default)] pub started_at: Option<String>` on `NodeRunRecord`.
  - Update all `NodeRunRecord` literals across `runner.rs`, `db.rs`, `crates/core/tests/gate_phase2_pipeline.rs`, and `crates/core/tests/live_e2e.rs`.
- **`crates/core/src/models/provider.rs`**:
  - Expand `Currency` (derive `PartialOrd, Ord`) to 11 variants: `Usd`, `Cny`, `Eur`, `Jpy`, `Gbp`, `Hkd`, `Twd`, `Krw`, `Cad`, `Aud`, `Sgd`.
  - Add `ExchangeRatesSnapshot` (`base: Currency`, `rates: BTreeMap<String, f64>`, `updated_at: Option<String>`, `source: String`, `is_fallback: bool`).
  - Add `#[serde(default)]` fields on `AppSettings`: `display_currency: Option<Currency>`, `exchange_rates: Option<ExchangeRatesSnapshot>`, `manual_exchange_rates: BTreeMap<String, f64>`, `use_manual_exchange_rates: bool` (preserve `usd_to_cny_rate: Option<f64>`).
- **`crates/core/src/models/cost.rs`**:
  - Add `#[serde(default)] pub estimated_duration_ms_min: Option<u64>` and `estimated_duration_ms_max: Option<u64>` on `StepCostSummary`.
  - Add `#[serde(default)] pub estimated_total_duration_ms_min: Option<u64>` and `estimated_total_duration_ms_max: Option<u64>` on `TaskCostSummary`.
  - Update `StepCostSummary` / `TaskCostSummary` struct literals in `estimator.rs`, `cost.rs`, `runner.rs`, and `db.rs` tests.
- **`crates/core/src/models/style.rs`**:
  - Refresh the 4 built-in presets (`style-classic`, `style-cinema`, `style-boxed`, `style-minimal`) and add 3 new built-in presets (`style-broadcast`, `style-bilingual-study` with `BilingualOrder::SourceTop`, `style-vertical-short`), using `f32` `0.0..=1.0` `background_opacity`.
  - Update `builtin_style_templates_have_four_presets_with_i18n_keys` test -> 7 presets & order-aware font size checks (`source_top` allows `secondary.font_size >= primary.font_size`).
- **`crates/core/src/models/mod.rs`**: Export `InvalidationReason`, `ExchangeRatesSnapshot`, and ensure all new types are publicly re-exported via `crates/core/src/lib.rs`.

### Task 1.2: Live Exchange Rate Module & Multi-Currency/Duration Estimator (`crates/core/src/cost/`)
- **Create `crates/core/src/cost/exchange.rs`** + wire `crates/core/src/cost/mod.rs` & `lib.rs`:
  - `builtin_fallback_rates() -> ExchangeRatesSnapshot` (all 11 uppercase ISO codes with `base: Currency::Usd`, `is_fallback: true`).
  - Pure parsers `parse_frankfurter_response(raw: &str)` and `parse_er_api_response(raw: &str)`.
  - `async fn fetch_live_exchange_rates(proxy_url: Option<&str>) -> CoreResult<ExchangeRatesSnapshot>` (5s timeout, proxy-aware, Frankfurter primary + `open.er-api.com/v6/latest/USD` fallback/TWD fill, always populates all 11 codes).
  - `convert_amount(amount: f64, from: Currency, to: Currency, snapshot: &ExchangeRatesSnapshot) -> Option<f64>`.
  - Write unit tests for parsers (valid, malformed, missing TWD merge), fallback completeness, and conversion math.
- **Edit `crates/core/src/cost/estimator.rs`**:
  - Refactor `CurrencyAccumulator` to `BTreeMap<Currency, CurrencyAmount>` supporting all 11 currencies cleanly.
  - Keep `aggregate_task_cost` / `aggregate_batch_cost` accepting `usd_to_cny_rate: Option<f64>` (so explicit `Some(rate)` unit tests pass unchanged), while `PricingContext::from_settings_and_providers` leaves `usd_to_cny_rate: None` so raw currencies remain preserved in `totals_by_currency`.
  - Add hardware-aware step duration estimation helpers (`estimate_step_durations` / `HardwareProfileDto` optional parameter via `estimate_pre_run_with_hardware_and_context` and populate `estimated_duration_ms_min/max` + `estimated_total_duration_ms_min/max` cleanly in `estimate_pre_run_with_context` and `refine_post_asr_with_context`).
  - Add unit tests for 11-currency accumulation (`Eur`, `Jpy`, `Twd`, `Krw`, etc.) and duration interval sanity across Local/GPU/Cloud.

### Task 1.3: SQLite Schema v3 -> v4 Migration, History Metadata & Safe Deletion (`crates/core/src/storage/` & `pipeline/scheduler.rs`)
- **Edit `crates/core/src/storage/db.rs`**:
  - Add `pub source_media_path: String` on `TaskHistoryItem` and update `list_history_summary` + `row_to_history_item` SQL/mapping + `db.rs` unit assertions.
  - Add `started_at TEXT` to `node_runs` DDL, `upsert_node_run`, `list_node_runs`, and `row_to_node_run_record`.
  - In `init_schema_and_seed`: implement `user_version < 4` migration:
    - Idempotently add `node_runs.started_at TEXT` via `PRAGMA table_info(node_runs)`.
    - Refresh built-in style templates ONLY where `is_builtin = 1` + insert the 3 new built-ins (`write_style_template(&tx, &tpl, true)` for `tpl.id` ONLY IF existing row is `is_builtin = 1` or does not exist!).
    - Set `PRAGMA user_version = 4`.
    - Update `db.rs` existing migration test (`version == 4`) and style count assertions (`7`), plus add a dedicated `v3_to_v4_migration_refreshes_builtins_adds_started_at_and_preserves_custom_styles` test.
  - Add transactional `delete_task(&self, task_id: &str) -> CoreResult<()>` and `delete_tasks_batch(&self, task_ids: &[String]) -> CoreResult<Vec<String>>` (pruning `batches.task_ids_json` and removing empty `batches`), plus `list_task_source_media_paths(&self) -> CoreResult<Vec<String>>` (or `has_task_with_source_media_path`).
  - Add unit tests for single delete, batch delete, cascade `node_runs` deletion, and empty-batch cleanup.
- **Edit `crates/core/src/storage/cache.rs`**:
  - Add `pub fn task_cache_bytes(&self, task_id: &str) -> CoreResult<u64>` reusing `validated_task_dir` and `dir_size_bytes`, with unit test.
- **Edit `crates/core/src/pipeline/scheduler.rs`**:
  - Add `pub fn is_task_active(&self, task_id: &str) -> bool` and `pub async fn cancel_and_wait_task(&self, task_id: &str, timeout: std::time::Duration) -> bool` (polling/waiting cleanly up to `timeout` after calling `cancel_task` until neither `task_tokens` nor `export_tokens_by_task` holds `task_id`), with unit test.

### Task 1.4: Preflight Refactor, Node-ID Cost Preservation & Batch Progress Telemetry (`crates/core/src/llm/` & `pipeline/runner.rs`)
- **Edit `crates/core/src/llm/client.rs` & `smart_split.rs`**:
  - Add telemetry-enabled batch progress callback helpers (e.g. `execute_transform_node_with_telemetry` / `run_smart_split_with_telemetry` keeping existing `execute_transform_node` / `run_smart_split` signatures intact so zero callers break) reporting `(progress: f32, completed_batches: u32, total_batches: u32, accumulated_usage: Option<TokenUsage>)` on batch completions.
- **Edit `crates/core/src/pipeline/hash.rs` & `crates/core/src/pipeline/runner.rs`**:
  - In `hash.rs::compute_node_config_hash_with_asr_routing`, for `NodeKind::Asr` when `asr_routing_sig` is `Some(sig)`, return `format!("{intrinsic_hex}:{sig}")` so preflight can split on `:` and compare intrinsic vs routing drift independently across multiple global ASR changes (keeping `compute_node_config_hash` 64-char SHA-256 identical).
  - Extend `PipelineEvent::NodeProgress` with `completed_batches: Option<u32>`, `total_batches: Option<u32>`, `partial_usage: Option<TokenUsage>`. Update existing destructuring patterns (`events.rs`, `runner.rs`, `gate_phase2_pipeline.rs`, `live_e2e.rs`).
  - Define `PreflightOutcome { pub invalidated_from: Option<usize>, pub invalidation_reason: Option<InvalidationReason> }` and `inspect_run_preflight(&self, task_id: &str, rerun_from: Option<usize>, allow_overwrite_proofread: bool) -> CoreResult<PreflightOutcome>`.
  - Refactor `compute_preflight` to build `HashMap<&str, &NodeRunRecord>` keyed by `node_id` for BOTH validity matching AND `collect_preserved_step_costs(&task.workflow_snapshot.nodes[..inv_idx], &existing_runs)`. Classify `InvalidationReason` per Design §R1.
  - Note: in `crates/core/src/storage/db.rs::delete_node_runs_for_task_except`, also preserve cleanup accuracy when nodes are reordered.
  - Set `started_at` on running/completed/failed `NodeRunRecord`s; throttle batch progress callbacks (>= 400ms or per-batch completion) and emit `NodeProgress` + partial `CostUpdated` during LLM/SmartSplit steps.
  - Add Rust unit tests in `runner.rs`:
    1. Reordered/inserted/deleted nodes match `existing_runs` by `node_id` cleanly (no positional shift bug in either preflight or preserved cost collection).
    2. Global ASR route change vs task snapshot edit (`NodeConfigChanged` / `TaskParamsChanged`) vs cache deletion (`CacheMissing`) vs incomplete prior run (`PreviousRunIncomplete`) return distinct `InvalidationReason` variants.
    3. Batch progress telemetry emits intermediate `completed_batches`, `total_batches`, and `partial_usage`.

### Task 1.5: Tauri IPC Commands, Reveal Security Fix, Events & Bindings (`src-tauri/`)
- **Edit `src-tauri/src/events.rs`**: Add `completed_batches: Option<u32>`, `total_batches: Option<u32>`, `partial_usage: Option<TokenUsage>` on `NodeStatusEvent` and map from `PipelineEvent::NodeProgress` (setting `None` on other variants).
- **Edit `src-tauri/src/commands/tasks.rs`**:
  - Add `pub invalidation_reason: Option<InvalidationReason>` to `TaskDetailDto` and populate from `inspect_run_preflight`.
  - Add `DeleteTaskResult { pub deleted_ids: Vec<String>, pub freed_bytes: u64 }`.
  - Add `#[tauri::command] #[specta::specta] pub async fn delete_task(...)` and `delete_tasks_batch(...)` implementing `cancel_and_wait_task(..., 2s)` -> `task_cache_bytes` -> `db.delete_task`/`delete_tasks_batch` -> `cache.clear_task`, leaving source media & exports untouched.
  - Pass cached `HardwareProfileDto` (if initialized on `state.hardware_profile`) into pre-run cost/duration estimation in `estimate_task_cost` and `create_tasks_impl`.
- **Edit `src-tauri/src/commands/config.rs`**:
  - Add `#[tauri::command] #[specta::specta] pub async fn get_exchange_rates(state: State<'_, AppState>) -> Result<ExchangeRatesSnapshot, CoreErrorPayload>` and `refresh_exchange_rates`.
- **Edit `src-tauri/src/commands/asr_models.rs`**:
  - Update `reveal_in_file_manager_impl` so exact canonicalized matches to persisted `tasks.source_media_path` entries are permitted (file itself only, never arbitrary siblings in the same parent dir), plus add unit test verifying allowed task media vs blocked sibling file.
- **Edit `src-tauri/src/lib.rs`**:
  - Register `commands::tasks::delete_task`, `commands::tasks::delete_tasks_batch`, `commands::config::get_exchange_rates`, `commands::config::refresh_exchange_rates` in `collect_commands!` and in `export_typescript_bindings_succeeds_without_drift` `expected_symbol`.
- **Export Bindings**: Run `$env:UPDATE_BINDINGS="1"; cargo test -p mini-sub-tran-app export_typescript_bindings`.

### Task 1.6: Frontend Contract Parity (`src/api/client.ts` & `src/mocks/tauriMock.ts`)
- Update `src/api/client.ts` to expose `deleteTask`, `deleteTasksBatch`, `getExchangeRates`, `refreshExchangeRates` with clean Tauri IPC & mock delegation.
- Update `src/mocks/tauriMock.ts`:
  - `createInitialSettings()`: include `display_currency`, `exchange_rates`, `manual_exchange_rates`, `use_manual_exchange_rates`.
  - `createBuiltinStyles()`: 7 presets matching `crates/core/src/models/style.rs`.
  - `listHistory()`: include `source_media_path`.
  - `getTaskDetail()`: include `invalidation_reason` + node-ID keyed preflight check (`computeTaskInvalidatedFrom`).
  - `aggregateTaskCost` / `computePreRunSummary`: populate `estimated_duration_ms_min/max`, `estimated_total_duration_ms_min/max`, and raw currencies in `totals_by_currency` (no forced `usd_to_cny_rate` collapsing when `null`).
  - `runPipelineFrom`: set `started_at`, emit intermediate `nodeStatus` batch telemetry (`completed_batches`, `total_batches`, `partial_usage`).
  - Implement `deleteTask`, `deleteTasksBatch`, `getExchangeRates`, `refreshExchangeRates`, and extend `revealInFileManager` mock to allow task `source_media_path` values.
- Adjust `src/utils/format.ts::currencySymbol` (record mapping all 11 currencies) and `src/__tests__/stores.spec.ts` / `i18n.spec.ts` if needed ONLY for compilation/Phase 1 parity (`styleTemplates` count 7 checked cleanly).

### Phase 1 Exit Verification
- `cargo test --workspace` (all green)
- `cargo test -p mini-sub-tran-app export_typescript_bindings` (0 drift)
- `pnpm.cmd typecheck` (0 errors)
- Hand back for **`[plan review]`** before starting Phase 2.

---

## Phase 2: Multi-Currency UI, Settings FX, Unified Tooltip, Sidebar Actions & Workflow Dock

### Goal
Implement `AppTooltip.vue`, 11-currency utilities & Settings/Model currency UIs, dual-currency formatting in cost displays, Sidebar hover/reveal/batch-delete actions, and `WorkflowPresetsView.vue` dock defaults.

### Scope & Files
- **New**: `src/composables/useTooltip.ts`, `src/components/AppTooltip.vue` (`<Teleport to="body">`, `z-[90]`, `280ms`/`80ms` delay + `instant` mode, auto-flip & clamp, `role="tooltip"`, `>= 12px`, zero `transition-all`, mounted once in `src/App.vue`), `src/utils/currency.ts`.
- **Edit**:
  - `src/utils/format.ts`: multi-currency helpers (`formatDualCurrency`, `formatDualCurrencyRange`, `formatMixedTotals`, `formatDurationRange`).
  - `src/stores/useConfigStore.ts`: exchange rates state (`exchangeRates`), startup background load (`loadExchangeRates`), `refreshExchangeRates`.
  - `src/stores/useTaskStore.ts` & `src/components/SidebarNav.vue`: `source_media_path` reveal button, per-task delete button + safe deletion modal, batch selection manage mode + batch delete, redirect if active task deleted.
  - `src/components/config-modules/LlmConfigModule.vue`: add currency `<select>` column (all 11 currencies) in model pricing table.
  - `src/components/config-modules/asr-modals/CloudAsrEditorModal.vue` & `src/components/config-modules/AsrConfigModule.vue`: upgrade currency `<select>` to 11 currencies (and expose currency `<select>` in wizard cloud form if applicable).
  - `src/views/SettingsView.vue`: replace raw `usd_to_cny_rate` input with full "费用与汇率" section (display currency `<select>`, rate source/updated timestamp + `Refresh` button, collapsible manual override toggle & per-currency rates).
  - `src/components/CostSummaryPopover.vue`, `src/views/BatchView.vue`, `src/views/TaskDetailView.vue`: use dual-currency formatting.
  - `src/views/WorkflowPresetsView.vue`: `dockOpen` default `false`, collapse & clear selection on preset switch, `MousePointerClick` empty-state guidance.
  - `src/locales/{zh-CN,zh-TW,en-US,ja-JP}.json` + `src/__tests__/` unit tests (`currency.spec.ts`, `tooltip.spec.ts`, sidebar & workflow dock tests).

### Phase 2 Exit Verification
- `pnpm.cmd check:ui`, `pnpm.cmd typecheck`, `pnpm.cmd test:unit` -> all green -> hand back for `[plan review]`.

---

## Phase 3: NewTaskView Empty/Batch Refactor & Pipeline Invalidation / Dual-Bar Telemetry UI

### Goal
Refactor `NewTaskView.vue` empty state + per-file batch customization + ETA checkout bar, and upgrade `PipelineStepList.vue` & `TaskDetailView.vue` with `InvalidationReason` UX, dual proportion bars (existing 4-segment Token Context Meter + new Stage Duration Bar), and live batch progress.

### Scope & Files
- **Edit**:
  - `src/styles/motion.css` / `theme.css`: add `stage-reveal` enter transition (`220ms cubic-bezier(0.22, 1, 0.36, 1)`, `opacity` + `transform` only, `prefers-reduced-motion` aware).
  - `src/views/NewTaskView.vue`:
    - Centered minimalist drop zone when `files.length === 0`; hide config cards & checkout footer (`start-tasks-btn`) until files are present.
    - When populated: support both shared defaults (`activeFileIndex === null`) and clicking individual file rows (`activeFileIndex: number`) to edit per-file `WorkflowSnapshot`, languages, audio track, and glossary, with "同步至全部文件" and "恢复跟随默认", customized indicator badge, debounced per-file `estimateTaskCost`, dual-currency batch total & ETA range in sticky footer.
  - `src/components/PipelineStepList.vue` & `src/views/TaskDetailView.vue`:
    - `InvalidationReason` banner + smart status resolution (completed nodes stay green on `global_asr_changed` / `cache_missing` with advisory banner/tooltip; snapshot/topology/param edits show per-node Cache Hit vs Will Rerun markers).
    - **Keep** the 4-segment Token Context Meter (`prompt`, `cached`, `completion`, `reasoning`) AND **add** the Stage Duration Proportion Bar with interactive segment tooltips (`AppTooltip`).
    - Live elapsed timer (`mm:ss`) for running steps, remaining ETA when progress `>= 10%`, LLM batch counter (`completed_batches / total_batches`), and live partial tokens / accrued spend.
  - `src/locales/{zh-CN,zh-TW,en-US,ja-JP}.json` + Vitest tests (`new_task.spec.ts`, `pipeline_telemetry.spec.ts`, updates to `gate_components.spec.ts`).

### Phase 3 Exit Verification
- `pnpm.cmd check:ui`, `pnpm.cmd typecheck`, `pnpm.cmd test:unit` -> all green -> hand back for `[plan review]`.

---

## Phase 4: Timeline Navigator, Proofread Navigation, Full-Cue Style Preview & Full Verification Suite

### Goal
Implement `SubtitleTimelineNavigator.vue`, integrate fast jump/issue stepping into `ProofreadTable.vue`, remove cue truncation & add searchable full-cue picker + visual 7-preset mini-cards in `StylePreviewPanel.vue`, finalize 4-locale i18n parity, update E2E gates cleanly, and pass the entire L3 verification suite.

### Scope & Files
- **New**: `src/components/SubtitleTimelineNavigator.vue`.
- **Edit**:
  - `src/components/ProofreadTable.vue`: mount timeline bar, `#id`/`MM:SS` jump box, Prev/Next quality issue stepper, 600ms jump highlight pulse **preserving `transitionDuration === '0s'` on `[data-testid="cue-row"]` and inputs (`UX-G2-1`)**.
  - `src/components/StylePreviewPanel.vue`: remove 50-cue cap; searchable full-cue dropdown picker + Prev/Next stepper + compact `SubtitleTimelineNavigator` (180ms debounced frame rendering + monotonic request seq guard) + 7 built-in preset visual mini-cards alongside `<select data-testid="style-template-select">`, preserving `transitionDuration === '0s'` on preview lines (`UX-G2-2`).
  - `src/locales/{zh-CN,zh-TW,en-US,ja-JP}.json`: 100% key and placeholder parity.
  - Tests & E2E: update `src/__tests__/i18n.spec.ts`, `src/__tests__/stores.spec.ts`, `src/__tests__/gate_components.spec.ts`, `e2e/gates.spec.ts`, `e2e/ux-gates.spec.ts`, and add E2E tests covering empty state/per-file batch config, timeline jump, full-cue preview picker, safe delete, currency/FX settings, and workflow dock defaults.

### Final Verification Checklist (`L3 Full Superpowers`)
- `cargo test --workspace`
- `cargo test -p mini-sub-tran-app export_typescript_bindings`
- `pnpm.cmd check:ui`
- `pnpm.cmd check:workflow -- --tier=L3`
- `pnpm.cmd typecheck`
- `pnpm.cmd test:unit`
- `pnpm.cmd test:e2e`
- `pnpm.cmd build`
- `powershell -NoProfile -ExecutionPolicy Bypass -File scripts/verify.ps1 -Phase all`
- Comprehensive planner code review & polish loop until all checks pass with zero warnings/errors.
