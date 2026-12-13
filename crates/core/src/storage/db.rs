use super::storage_err;
use crate::error::{sanitize_secret_text, CoreError, CoreResult};
use crate::models::{
    AppSettings, AsrProviderConfig, BatchRecord, LlmProviderConfig, NodeKind, NodeRunRecord,
    PipelineNode, SubtitleStyleTemplate, TaskRecord, TaskStatus, WorkflowPreset, WorkflowSnapshot,
    DEFAULT_BATCH_SIZE, LEGACY_DEFAULT_BATCH_SIZE,
};
use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::fmt;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

/// Lightweight task summary row used for history sidebar rendering without loading subtitle documents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct TaskHistoryItem {
    pub id: String,
    pub batch_id: Option<String>,
    pub batch_name: Option<String>,
    pub title: String,
    /// Absolute source media path, used for the sidebar reveal action.
    pub source_media_path: String,
    pub source_language: Option<String>,
    pub target_language: String,
    pub status: TaskStatus,
    pub created_at: String,
    pub updated_at: String,
}

/// Thread-safe SQLite persistence store for tasks, batches, templates, settings, and provider refs.
pub struct AppDatabase {
    conn: Mutex<Connection>,
}

impl fmt::Debug for AppDatabase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AppDatabase").finish_non_exhaustive()
    }
}

impl AppDatabase {
    /// Opens or creates a file-backed SQLite database with WAL mode, foreign keys, and seeded built-ins.
    pub fn open(db_path: &Path) -> CoreResult<Self> {
        if let Some(parent) = db_path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let mut conn = Connection::open(db_path)?;
        conn.execute_batch(
            "PRAGMA busy_timeout = 5000;
             PRAGMA journal_mode = WAL;
             PRAGMA foreign_keys = ON;",
        )?;
        init_schema_and_seed(&mut conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// Opens an isolated in-memory SQLite database with foreign keys and seeded built-ins.
    pub fn open_in_memory() -> CoreResult<Self> {
        let mut conn = Connection::open_in_memory()?;
        conn.execute_batch("PRAGMA foreign_keys = ON;")?;
        init_schema_and_seed(&mut conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    fn lock_conn(&self) -> CoreResult<MutexGuard<'_, Connection>> {
        self.conn
            .lock()
            .map_err(|_| CoreError::Storage("database connection lock poisoned".to_string()))
    }

    /// Inserts or updates a global workflow preset.
    pub fn upsert_workflow_preset(&self, preset: &WorkflowPreset) -> CoreResult<()> {
        let conn = self.lock_conn()?;
        write_workflow_preset(&conn, preset, true)
    }

    /// Lists all global workflow presets, with built-ins first in stable order.
    pub fn list_workflow_presets(&self) -> CoreResult<Vec<WorkflowPreset>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, name, i18n_key, description, is_builtin, nodes_json, created_at
             FROM workflow_presets
             ORDER BY is_builtin DESC, rowid ASC",
        )?;
        let rows = stmt.query_map([], row_to_workflow_preset)?;
        collect_mapped_rows(rows)
    }

    /// Deletes a global workflow preset by ID.
    pub fn delete_workflow_preset(&self, preset_id: &str) -> CoreResult<()> {
        let conn = self.lock_conn()?;
        conn.execute("DELETE FROM workflow_presets WHERE id = ?1", [preset_id])?;
        Ok(())
    }

    /// Inserts or updates a subtitle style template.
    pub fn upsert_style_template(&self, template: &SubtitleStyleTemplate) -> CoreResult<()> {
        let conn = self.lock_conn()?;
        write_style_template(&conn, template, true)
    }

    /// Lists all subtitle style templates, with built-ins first in stable order.
    pub fn list_style_templates(&self) -> CoreResult<Vec<SubtitleStyleTemplate>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, name, i18n_key, is_builtin, bilingual_order,
                    margin_bottom, line_spacing, alignment, primary_style_json, secondary_style_json
             FROM style_templates
             ORDER BY is_builtin DESC, rowid ASC",
        )?;
        let rows = stmt.query_map([], row_to_style_template)?;
        collect_mapped_rows(rows)
    }

    /// Persists a new batch record.
    pub fn create_batch(&self, batch: &BatchRecord) -> CoreResult<()> {
        let task_ids_json = to_json(&batch.task_ids)?;
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO batches (id, name, task_ids_json, created_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![batch.id, batch.name, task_ids_json, batch.created_at],
        )?;
        Ok(())
    }

    /// Persists a new task record holding an isolated workflow snapshot.
    pub fn create_task(&self, task: &TaskRecord) -> CoreResult<()> {
        task.workflow_snapshot.validate()?;
        let fields = SerializedTaskFields::from_task(task)?;
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO tasks (
                 id, batch_id, title, source_media_path, media_probe_json,
                 selected_audio_track, source_language, target_language, global_context,
                 workflow_snapshot_json, style_template_id, status, cost_summary_json,
                 error_summary, created_at, updated_at
             )
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
            params![
                task.id,
                task.batch_id,
                task.title,
                task.source_media_path,
                fields.media_probe_json,
                fields.selected_audio_track,
                task.source_language,
                task.target_language,
                task.global_context,
                fields.snapshot_json,
                task.style_template_id,
                fields.status,
                fields.cost_summary_json,
                fields.error_summary,
                task.created_at,
                task.updated_at,
            ],
        )?;
        Ok(())
    }

    /// Updates mutable fields of an existing task record.
    pub fn update_task(&self, task: &TaskRecord) -> CoreResult<()> {
        task.workflow_snapshot.validate()?;
        let fields = SerializedTaskFields::from_task(task)?;
        let conn = self.lock_conn()?;
        let affected = conn.execute(
            "UPDATE tasks SET
                 batch_id = ?1,
                 title = ?2,
                 source_media_path = ?3,
                 media_probe_json = ?4,
                 selected_audio_track = ?5,
                 source_language = ?6,
                 target_language = ?7,
                 global_context = ?8,
                 workflow_snapshot_json = ?9,
                 style_template_id = ?10,
                 status = ?11,
                 cost_summary_json = ?12,
                 error_summary = ?13,
                 updated_at = ?14
             WHERE id = ?15",
            params![
                task.batch_id,
                task.title,
                task.source_media_path,
                fields.media_probe_json,
                fields.selected_audio_track,
                task.source_language,
                task.target_language,
                task.global_context,
                fields.snapshot_json,
                task.style_template_id,
                fields.status,
                fields.cost_summary_json,
                fields.error_summary,
                task.updated_at,
                task.id,
            ],
        )?;
        if affected == 0 {
            return Err(CoreError::Storage(format!("task not found: {}", task.id)));
        }
        Ok(())
    }

    /// Loads a full task record by ID.
    pub fn get_task(&self, task_id: &str) -> CoreResult<Option<TaskRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, batch_id, title, source_media_path, media_probe_json,
                    selected_audio_track, source_language, target_language, global_context,
                    workflow_snapshot_json, style_template_id, status, cost_summary_json,
                    error_summary, created_at, updated_at
             FROM tasks
             WHERE id = ?1",
        )?;
        let row = stmt.query_row([task_id], row_to_task_record).optional()?;
        match row {
            Some(res) => Ok(Some(res?)),
            None => Ok(None),
        }
    }

    /// Lists lightweight history summary items sorted most-recently-updated first.
    pub fn list_history_summary(&self) -> CoreResult<Vec<TaskHistoryItem>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT t.id, t.batch_id, b.name, t.title, t.source_media_path,
                    t.source_language, t.target_language, t.status, t.created_at, t.updated_at
             FROM tasks t
             LEFT JOIN batches b ON t.batch_id = b.id
             ORDER BY t.updated_at DESC, t.rowid DESC",
        )?;
        let rows = stmt.query_map([], row_to_history_item)?;
        collect_mapped_rows(rows)
    }

    /// Validates and updates the isolated workflow snapshot on an existing task.
    pub fn update_task_snapshot(
        &self,
        task_id: &str,
        snapshot: &WorkflowSnapshot,
    ) -> CoreResult<()> {
        snapshot.validate()?;
        let snapshot_json = to_json(snapshot)?;
        let now = Utc::now().to_rfc3339();
        let conn = self.lock_conn()?;
        let affected = conn.execute(
            "UPDATE tasks
             SET workflow_snapshot_json = ?1, updated_at = ?2
             WHERE id = ?3",
            params![snapshot_json, now, task_id],
        )?;
        if affected == 0 {
            return Err(CoreError::Storage(format!("task not found: {task_id}")));
        }
        Ok(())
    }

    /// Atomically transitions a task's status from `expected` to `next`, returning `true` if updated.
    pub fn transition_task_status_if(
        &self,
        task_id: &str,
        expected: TaskStatus,
        next: TaskStatus,
    ) -> CoreResult<bool> {
        let expected_str = enum_to_str(&expected)?;
        let next_str = enum_to_str(&next)?;
        let now = Utc::now().to_rfc3339();
        let conn = self.lock_conn()?;
        let affected = conn.execute(
            "UPDATE tasks
             SET status = ?1, updated_at = ?2
             WHERE id = ?3 AND status = ?4",
            params![next_str, now, task_id, expected_str],
        )?;
        Ok(affected > 0)
    }

    /// Inserts or updates a pipeline node execution record for `(task_id, node_id)`.
    pub fn upsert_node_run(&self, record: &NodeRunRecord) -> CoreResult<()> {
        let node_kind = enum_to_str(&record.node_kind)?;
        let status = enum_to_str(&record.status)?;
        let duration_ms = u64_to_i64(record.duration_ms)?;
        let usage_json = to_opt_json(&record.usage)?;
        let cost_summary_json = to_opt_json(&record.cost_summary)?;
        let log_summary = record.log_summary.as_deref().map(sanitize_secret_text);
        let sanitized_error = record.sanitized_error.as_deref().map(sanitize_secret_text);
        let asr_trace_json = to_opt_json(&record.asr_trace)?;

        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO node_runs (
                 task_id, node_id, node_name, node_kind, status, model_used,
                 backend_used, config_hash, duration_ms, batches, retries,
                 usage_json, cost_summary_json, input_cache_path, output_cache_path,
                 log_summary, sanitized_error, asr_trace_json, started_at, updated_at
             )
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)
             ON CONFLICT(task_id, node_id) DO UPDATE SET
                 node_name = excluded.node_name,
                 node_kind = excluded.node_kind,
                 status = excluded.status,
                 model_used = excluded.model_used,
                 backend_used = excluded.backend_used,
                 config_hash = excluded.config_hash,
                 duration_ms = excluded.duration_ms,
                 batches = excluded.batches,
                 retries = excluded.retries,
                 usage_json = excluded.usage_json,
                 cost_summary_json = excluded.cost_summary_json,
                 input_cache_path = excluded.input_cache_path,
                 output_cache_path = excluded.output_cache_path,
                 log_summary = excluded.log_summary,
                 sanitized_error = excluded.sanitized_error,
                 asr_trace_json = excluded.asr_trace_json,
                 started_at = excluded.started_at,
                 updated_at = excluded.updated_at",
            params![
                record.task_id,
                record.node_id,
                record.node_name,
                node_kind,
                status,
                record.model_used,
                record.backend_used,
                record.config_hash,
                duration_ms,
                i64::from(record.batches),
                i64::from(record.retries),
                usage_json,
                cost_summary_json,
                record.input_cache_path,
                record.output_cache_path,
                log_summary,
                sanitized_error,
                asr_trace_json,
                record.started_at,
                record.updated_at,
            ],
        )?;
        Ok(())
    }

    /// Lists all node execution records for a task in stable insertion order.
    pub fn list_node_runs(&self, task_id: &str) -> CoreResult<Vec<NodeRunRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT task_id, node_id, node_name, node_kind, status, model_used,
                    backend_used, config_hash, duration_ms, batches, retries,
                    usage_json, cost_summary_json, input_cache_path, output_cache_path,
                    log_summary, sanitized_error, asr_trace_json, started_at, updated_at
             FROM node_runs
             WHERE task_id = ?1
             ORDER BY rowid ASC",
        )?;
        let rows = stmt.query_map([task_id], row_to_node_run_record)?;
        collect_mapped_rows(rows)
    }

    /// Removes node execution records for `task_id` whose `node_id` is not in `keep_node_ids`.
    pub fn delete_node_runs_for_task_except(
        &self,
        task_id: &str,
        keep_node_ids: &[&str],
    ) -> CoreResult<()> {
        let conn = self.lock_conn()?;
        if keep_node_ids.is_empty() {
            conn.execute("DELETE FROM node_runs WHERE task_id = ?1", [task_id])?;
            return Ok(());
        }
        let placeholders = (0..keep_node_ids.len())
            .map(|idx| format!("?{}", idx + 2))
            .collect::<Vec<_>>()
            .join(", ");
        let sql =
            format!("DELETE FROM node_runs WHERE task_id = ?1 AND node_id NOT IN ({placeholders})");
        let mut params_vec: Vec<&dyn rusqlite::ToSql> = Vec::with_capacity(1 + keep_node_ids.len());
        params_vec.push(&task_id);
        for id in keep_node_ids {
            params_vec.push(id);
        }
        conn.execute(&sql, rusqlite::params_from_iter(params_vec))?;
        Ok(())
    }

    /// Persists non-sensitive application settings.
    pub fn save_settings(&self, settings: &AppSettings) -> CoreResult<()> {
        let settings_json = to_json(settings)?;
        let now = Utc::now().to_rfc3339();
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO app_settings (id, settings_json, updated_at)
             VALUES (1, ?1, ?2)
             ON CONFLICT(id) DO UPDATE SET
                 settings_json = excluded.settings_json,
                 updated_at = excluded.updated_at",
            params![settings_json, now],
        )?;
        Ok(())
    }

    /// Loads persisted application settings, falling back to defaults when uninitialized.
    pub fn load_settings(&self) -> CoreResult<AppSettings> {
        let conn = self.lock_conn()?;
        let json: Option<String> = conn
            .query_row(
                "SELECT settings_json FROM app_settings WHERE id = 1",
                [],
                |row| row.get(0),
            )
            .optional()?;
        match json {
            Some(raw) => from_json(&raw),
            None => Ok(AppSettings::default()),
        }
    }

    /// Inserts or updates an LLM provider configuration (storing only `api_key_secret_ref`).
    pub fn upsert_llm_provider(&self, provider: &LlmProviderConfig) -> CoreResult<()> {
        ensure_secret_ref_not_plaintext(&provider.api_key_secret_ref)?;
        let models_json = to_json(&provider.models)?;
        let now = Utc::now().to_rfc3339();
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO llm_providers (
                 id, name, base_url, api_key_secret_ref, models_json,
                 default_model_id, enabled, updated_at
             )
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(id) DO UPDATE SET
                 name = excluded.name,
                 base_url = excluded.base_url,
                 api_key_secret_ref = excluded.api_key_secret_ref,
                 models_json = excluded.models_json,
                 default_model_id = excluded.default_model_id,
                 enabled = excluded.enabled,
                 updated_at = excluded.updated_at",
            params![
                provider.id,
                provider.name,
                provider.base_url,
                provider.api_key_secret_ref,
                models_json,
                provider.default_model_id,
                bool_to_i64(provider.enabled),
                now,
            ],
        )?;
        Ok(())
    }

    /// Lists all configured LLM providers.
    pub fn list_llm_providers(&self) -> CoreResult<Vec<LlmProviderConfig>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, name, base_url, api_key_secret_ref, models_json, default_model_id, enabled
             FROM llm_providers
             ORDER BY rowid ASC",
        )?;
        let rows = stmt.query_map([], row_to_llm_provider)?;
        collect_mapped_rows(rows)
    }

    /// Deletes an LLM provider configuration by ID.
    pub fn delete_llm_provider(&self, provider_id: &str) -> CoreResult<()> {
        let conn = self.lock_conn()?;
        conn.execute("DELETE FROM llm_providers WHERE id = ?1", [provider_id])?;
        Ok(())
    }

    /// Inserts or updates a cloud ASR provider configuration (storing only `api_key_secret_ref`).
    pub fn upsert_asr_provider(&self, provider: &AsrProviderConfig) -> CoreResult<()> {
        ensure_secret_ref_not_plaintext(&provider.api_key_secret_ref)?;
        let max_file_size_bytes = u64_to_i64(provider.max_file_size_bytes)?;
        let currency = enum_to_str(&provider.currency)?;
        let now = Utc::now().to_rfc3339();
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO asr_providers (
                 id, name, base_url, model, api_key_secret_ref,
                 max_file_size_bytes, price_per_minute, currency, enabled, updated_at
             )
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(id) DO UPDATE SET
                 name = excluded.name,
                 base_url = excluded.base_url,
                 model = excluded.model,
                 api_key_secret_ref = excluded.api_key_secret_ref,
                 max_file_size_bytes = excluded.max_file_size_bytes,
                 price_per_minute = excluded.price_per_minute,
                 currency = excluded.currency,
                 enabled = excluded.enabled,
                 updated_at = excluded.updated_at",
            params![
                provider.id,
                provider.name,
                provider.base_url,
                provider.model,
                provider.api_key_secret_ref,
                max_file_size_bytes,
                provider.price_per_minute,
                currency,
                bool_to_i64(provider.enabled),
                now,
            ],
        )?;
        Ok(())
    }

    /// Lists all configured cloud ASR providers.
    pub fn list_asr_providers(&self) -> CoreResult<Vec<AsrProviderConfig>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, name, base_url, model, api_key_secret_ref,
                    max_file_size_bytes, price_per_minute, currency, enabled
             FROM asr_providers
             ORDER BY rowid ASC",
        )?;
        let rows = stmt.query_map([], row_to_asr_provider)?;
        collect_mapped_rows(rows)
    }

    /// Deletes a cloud ASR provider configuration by ID.
    pub fn delete_asr_provider(&self, provider_id: &str) -> CoreResult<()> {
        let conn = self.lock_conn()?;
        conn.execute("DELETE FROM asr_providers WHERE id = ?1", [provider_id])?;
        Ok(())
    }

    /// Deletes one task transactionally, cascading its `node_runs` rows and pruning batch membership.
    ///
    /// Returns `false` when no task row matched. Source media files and exported outputs are never
    /// touched here; they live outside the SQLite database.
    pub fn delete_task(&self, task_id: &str) -> CoreResult<bool> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        let affected = tx.execute("DELETE FROM tasks WHERE id = ?1", [task_id])?;
        if affected == 0 {
            tx.commit()?;
            return Ok(false);
        }
        prune_batches_after_task_deletion(&tx, &[task_id.to_string()])?;
        tx.commit()?;
        Ok(true)
    }

    /// Deletes several tasks in one transaction, returning the IDs that actually existed.
    pub fn delete_tasks_batch(&self, task_ids: &[String]) -> CoreResult<Vec<String>> {
        if task_ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        let mut deleted = Vec::new();
        for task_id in task_ids {
            let affected = tx.execute("DELETE FROM tasks WHERE id = ?1", [task_id.as_str()])?;
            if affected > 0 {
                deleted.push(task_id.clone());
            }
        }
        if !deleted.is_empty() {
            prune_batches_after_task_deletion(&tx, &deleted)?;
        }
        tx.commit()?;
        Ok(deleted)
    }

    /// Lists the distinct persisted source media paths (reveal-in-file-manager whitelist).
    pub fn list_task_source_media_paths(&self) -> CoreResult<Vec<String>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT DISTINCT source_media_path FROM tasks ORDER BY source_media_path ASC",
        )?;
        let paths = stmt
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(paths)
    }
}

/// Prunes deleted task IDs from every batch row and drops batches left with no tasks.
fn prune_batches_after_task_deletion(conn: &Connection, deleted_ids: &[String]) -> CoreResult<()> {
    let batches: Vec<(String, String)> = {
        let mut stmt = conn.prepare("SELECT id, task_ids_json FROM batches")?;
        let rows = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows
    };

    for (batch_id, task_ids_json) in batches {
        let mut task_ids: Vec<String> = match from_json(&task_ids_json) {
            Ok(ids) => ids,
            // A malformed membership row must never abort a task deletion.
            Err(_) => continue,
        };
        let before = task_ids.len();
        task_ids.retain(|id| !deleted_ids.iter().any(|deleted| deleted == id));
        if task_ids.len() == before {
            continue;
        }
        if task_ids.is_empty() {
            conn.execute("DELETE FROM batches WHERE id = ?1", [&batch_id])?;
        } else {
            conn.execute(
                "UPDATE batches SET task_ids_json = ?2 WHERE id = ?1",
                params![batch_id, to_json(&task_ids)?],
            )?;
        }
    }
    Ok(())
}

struct SerializedTaskFields {
    media_probe_json: Option<String>,
    selected_audio_track: i64,
    snapshot_json: String,
    status: String,
    cost_summary_json: Option<String>,
    error_summary: Option<String>,
}

impl SerializedTaskFields {
    fn from_task(task: &TaskRecord) -> CoreResult<Self> {
        Ok(Self {
            media_probe_json: to_opt_json(&task.media_probe)?,
            selected_audio_track: usize_to_i64(task.selected_audio_track)?,
            snapshot_json: to_json(&task.workflow_snapshot)?,
            status: enum_to_str(&task.status)?,
            cost_summary_json: to_opt_json(&task.cost_summary)?,
            error_summary: task.error_summary.as_deref().map(sanitize_secret_text),
        })
    }
}

fn write_workflow_preset(
    conn: &Connection,
    preset: &WorkflowPreset,
    update_on_conflict: bool,
) -> CoreResult<()> {
    let nodes_json = to_json(preset.nodes.as_slice())?;
    let sql = if update_on_conflict {
        "INSERT INTO workflow_presets (id, name, i18n_key, description, is_builtin, nodes_json, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(id) DO UPDATE SET
             name = excluded.name,
             i18n_key = excluded.i18n_key,
             description = excluded.description,
             is_builtin = excluded.is_builtin,
             nodes_json = excluded.nodes_json,
             created_at = excluded.created_at"
    } else {
        "INSERT INTO workflow_presets (id, name, i18n_key, description, is_builtin, nodes_json, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(id) DO NOTHING"
    };
    conn.execute(
        sql,
        params![
            preset.id,
            preset.name,
            preset.i18n_key,
            preset.description,
            bool_to_i64(preset.is_builtin),
            nodes_json,
            preset.created_at,
        ],
    )?;
    Ok(())
}

fn write_style_template(
    conn: &Connection,
    template: &SubtitleStyleTemplate,
    update_on_conflict: bool,
) -> CoreResult<()> {
    let bilingual_order = enum_to_str(&template.bilingual_order)?;
    let primary_json = to_json(&template.primary)?;
    let secondary_json = to_json(&template.secondary)?;
    let sql = if update_on_conflict {
        "INSERT INTO style_templates (
             id, name, i18n_key, is_builtin, bilingual_order,
             margin_bottom, line_spacing, alignment, primary_style_json, secondary_style_json
         )
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
         ON CONFLICT(id) DO UPDATE SET
             name = excluded.name,
             i18n_key = excluded.i18n_key,
             is_builtin = excluded.is_builtin,
             bilingual_order = excluded.bilingual_order,
             margin_bottom = excluded.margin_bottom,
             line_spacing = excluded.line_spacing,
             alignment = excluded.alignment,
             primary_style_json = excluded.primary_style_json,
             secondary_style_json = excluded.secondary_style_json"
    } else {
        "INSERT INTO style_templates (
             id, name, i18n_key, is_builtin, bilingual_order,
             margin_bottom, line_spacing, alignment, primary_style_json, secondary_style_json
         )
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
         ON CONFLICT(id) DO NOTHING"
    };
    conn.execute(
        sql,
        params![
            template.id,
            template.name,
            template.i18n_key,
            bool_to_i64(template.is_builtin),
            bilingual_order,
            i64::from(template.margin_bottom),
            i64::from(template.line_spacing),
            i64::from(template.alignment),
            primary_json,
            secondary_json,
        ],
    )?;
    Ok(())
}

fn init_schema_and_seed(conn: &mut Connection) -> CoreResult<()> {
    let tx = conn.transaction()?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS workflow_presets (
             id TEXT PRIMARY KEY,
             name TEXT NOT NULL,
             i18n_key TEXT,
             description TEXT,
             is_builtin INTEGER NOT NULL DEFAULT 0,
             nodes_json TEXT NOT NULL,
             created_at TEXT NOT NULL
         );

         CREATE TABLE IF NOT EXISTS style_templates (
             id TEXT PRIMARY KEY,
             name TEXT NOT NULL,
             i18n_key TEXT,
             is_builtin INTEGER NOT NULL DEFAULT 0,
             bilingual_order TEXT NOT NULL,
             margin_bottom INTEGER NOT NULL,
             line_spacing INTEGER NOT NULL,
             alignment INTEGER NOT NULL,
             primary_style_json TEXT NOT NULL,
             secondary_style_json TEXT NOT NULL
         );

         CREATE TABLE IF NOT EXISTS batches (
             id TEXT PRIMARY KEY,
             name TEXT NOT NULL,
             task_ids_json TEXT NOT NULL,
             created_at TEXT NOT NULL
         );

         CREATE TABLE IF NOT EXISTS tasks (
             id TEXT PRIMARY KEY,
             batch_id TEXT REFERENCES batches(id) ON DELETE SET NULL,
             title TEXT NOT NULL,
             source_media_path TEXT NOT NULL,
             media_probe_json TEXT,
             selected_audio_track INTEGER NOT NULL DEFAULT 0,
             source_language TEXT,
             target_language TEXT NOT NULL,
             global_context TEXT,
             workflow_snapshot_json TEXT NOT NULL,
             style_template_id TEXT REFERENCES style_templates(id) ON DELETE SET NULL,
             status TEXT NOT NULL,
             cost_summary_json TEXT,
             error_summary TEXT,
             created_at TEXT NOT NULL,
             updated_at TEXT NOT NULL
         );

         CREATE TABLE IF NOT EXISTS node_runs (
             task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
             node_id TEXT NOT NULL,
             node_name TEXT NOT NULL,
             node_kind TEXT NOT NULL,
             status TEXT NOT NULL,
             model_used TEXT,
             backend_used TEXT,
             config_hash TEXT,
             duration_ms INTEGER NOT NULL DEFAULT 0,
             batches INTEGER NOT NULL DEFAULT 0,
             retries INTEGER NOT NULL DEFAULT 0,
             usage_json TEXT,
             cost_summary_json TEXT,
             input_cache_path TEXT,
             output_cache_path TEXT,
             log_summary TEXT,
             sanitized_error TEXT,
             asr_trace_json TEXT,
             started_at TEXT,
             updated_at TEXT NOT NULL,
             PRIMARY KEY (task_id, node_id)
         );

         CREATE TABLE IF NOT EXISTS app_settings (
             id INTEGER PRIMARY KEY CHECK (id = 1),
             settings_json TEXT NOT NULL,
             updated_at TEXT NOT NULL
         );

         CREATE TABLE IF NOT EXISTS llm_providers (
             id TEXT PRIMARY KEY,
             name TEXT NOT NULL,
             base_url TEXT NOT NULL,
             api_key_secret_ref TEXT NOT NULL,
             models_json TEXT NOT NULL,
             default_model_id TEXT,
             enabled INTEGER NOT NULL DEFAULT 1,
             updated_at TEXT NOT NULL
         );

         CREATE TABLE IF NOT EXISTS asr_providers (
             id TEXT PRIMARY KEY,
             name TEXT NOT NULL,
             base_url TEXT NOT NULL,
             model TEXT NOT NULL,
             api_key_secret_ref TEXT NOT NULL,
             max_file_size_bytes INTEGER NOT NULL,
             price_per_minute REAL,
             currency TEXT NOT NULL,
             enabled INTEGER NOT NULL DEFAULT 1,
             updated_at TEXT NOT NULL
         );

         CREATE INDEX IF NOT EXISTS idx_tasks_updated_at ON tasks(updated_at DESC);
         CREATE INDEX IF NOT EXISTS idx_tasks_batch_id ON tasks(batch_id);
         CREATE INDEX IF NOT EXISTS idx_node_runs_task_id ON node_runs(task_id);",
    )?;

    for preset in WorkflowPreset::builtin_presets() {
        write_workflow_preset(&tx, &preset, false)?;
    }

    for template in SubtitleStyleTemplate::builtin_templates() {
        write_style_template(&tx, &template, false)?;
    }

    let current_version: i64 = tx.query_row("PRAGMA user_version;", [], |row| row.get(0))?;
    if current_version < 1 {
        tx.execute_batch("PRAGMA user_version = 1;")?;
    }
    if (1..2).contains(&current_version) {
        // v2 refreshes the built-in presets only (default `batch_size` 20 -> 40). Custom presets and
        // every task snapshot keep their stored configuration; cache keys are not rewritten.
        refresh_builtin_presets(&tx)?;
    }
    if current_version < 2 {
        tx.execute_batch("PRAGMA user_version = 2;")?;
    }
    if current_version < 3 {
        // v3 adds ASR routing provenance (`asr_trace_json`). `CREATE TABLE IF NOT EXISTS` never
        // touches an existing table, so databases created by an older build need an explicit ALTER.
        ensure_node_runs_asr_trace_column(&tx)?;
        tx.execute_batch("PRAGMA user_version = 3;")?;
    }
    if current_version < 4 {
        // v4 adds stage start timestamps and refreshes the built-in style templates (7 presets).
        ensure_node_runs_started_at_column(&tx)?;
        refresh_builtin_style_templates(&tx)?;
        tx.execute_batch("PRAGMA user_version = 4;")?;
    }

    tx.commit()?;
    Ok(())
}

/// Idempotently adds `node_runs.started_at` for databases created before `user_version = 4`.
fn ensure_node_runs_started_at_column(conn: &Connection) -> CoreResult<()> {
    let mut stmt = conn.prepare("PRAGMA table_info(node_runs);")?;
    let columns: Vec<String> = stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if !columns.iter().any(|name| name == "started_at") {
        conn.execute_batch("ALTER TABLE node_runs ADD COLUMN started_at TEXT;")?;
    }
    Ok(())
}

/// Refreshes built-in style templates for `user_version = 4` without touching custom templates.
///
/// Only rows flagged `is_builtin = 1` are rewritten. A row that reuses a built-in id but is flagged
/// `is_builtin = 0` is a user template and must never be modified; a missing built-in id is only
/// inserted when no row occupies it at all.
fn refresh_builtin_style_templates(conn: &Connection) -> CoreResult<()> {
    let builtin_ids: Vec<String> = {
        let mut stmt = conn.prepare("SELECT id FROM style_templates WHERE is_builtin = 1")?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows
    };

    for template in SubtitleStyleTemplate::builtin_templates() {
        let is_existing_builtin = builtin_ids.iter().any(|id| id == &template.id);
        if !is_existing_builtin {
            let row_exists: i64 = conn.query_row(
                "SELECT COUNT(*) FROM style_templates WHERE id = ?1",
                [&template.id],
                |row| row.get(0),
            )?;
            if row_exists == 0 {
                write_style_template(conn, &template, false)?;
            }
            continue;
        }

        conn.execute(
            "UPDATE style_templates
             SET name = ?2, i18n_key = ?3, bilingual_order = ?4,
                 margin_bottom = ?5, line_spacing = ?6, alignment = ?7,
                 primary_style_json = ?8, secondary_style_json = ?9
             WHERE id = ?1 AND is_builtin = 1",
            params![
                template.id,
                template.name,
                template.i18n_key,
                enum_to_str(&template.bilingual_order)?,
                i64::from(template.margin_bottom),
                i64::from(template.line_spacing),
                i64::from(template.alignment),
                to_json(&template.primary)?,
                to_json(&template.secondary)?,
            ],
        )?;
    }
    Ok(())
}

/// Idempotently adds `node_runs.asr_trace_json` for databases created before `user_version = 3`.
fn ensure_node_runs_asr_trace_column(conn: &Connection) -> CoreResult<()> {
    let mut stmt = conn.prepare("PRAGMA table_info(node_runs);")?;
    let columns: Vec<String> = stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if !columns.iter().any(|name| name == "asr_trace_json") {
        conn.execute_batch("ALTER TABLE node_runs ADD COLUMN asr_trace_json TEXT;")?;
    }
    Ok(())
}

/// Folds the pre-routing ASR settings into the two-layer model exactly once.
///
/// Runs only while `asr_routing_migrated` is `false`, then flips the flag so a later restart can
/// never re-import a model the user deleted (the historical "scan resurrects deleted models" bug).
/// Returns `true` when settings changed and therefore need persisting.
pub fn migrate_legacy_asr_settings_if_needed(
    settings: &mut AppSettings,
    assets_dir: &Path,
) -> bool {
    if settings.asr_routing_migrated {
        return false;
    }
    settings.asr_routing_migrated = true;
    let mut changed = true;

    let migrated_model_id = register_legacy_local_model(settings, assets_dir);
    if settings.asr_fallback_model_ref.is_none() {
        settings.asr_fallback_model_ref = match settings.active_asr_mode {
            crate::models::AsrMode::Local => migrated_model_id.map(|id| format!("local:{id}")),
            crate::models::AsrMode::Cloud => settings
                .active_cloud_asr_id
                .as_deref()
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .map(|id| format!("cloud:{id}")),
        };
        changed = true;
    }

    // `model_download_dir` stays unset so `effective_models_dir` keeps resolving to the managed
    // layout lazily; writing it here would freeze old installs out of future default changes.
    changed
}

const LEGACY_MIGRATED_MODEL_ID: &str = "local-migrated-1";

/// Adds the legacy `local_asr.model_path` file to the explicit pool, tolerating stub/fine-tuned
/// files that fail GGML header parsing (they are recorded as `unknown` instead of aborting).
fn register_legacy_local_model(settings: &mut AppSettings, assets_dir: &Path) -> Option<String> {
    let raw = settings
        .local_asr
        .model_path
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())?;
    let path = Path::new(raw);
    if !path.is_file() {
        return None;
    }
    if let Some(existing) = settings
        .configured_local_models
        .iter()
        .find(|model| model.path == raw)
    {
        return Some(existing.id.clone());
    }

    let header = crate::asr::ggml::inspect_ggml_header(path).ok();
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(raw)
        .to_string();
    let official_tier = crate::asr::ggml::infer_official_tier(&file_name);
    let display_name = official_tier
        .clone()
        .unwrap_or_else(|| file_name.trim_end_matches(".bin").to_string());
    // A GGML-header-less file still deserves a real size: fall back to the file system instead
    // of registering a 0-byte entry the UI would render as broken.
    let size_bytes = header
        .as_ref()
        .map(|h| h.size_bytes)
        .or_else(|| std::fs::metadata(path).map(|m| m.len()).ok())
        .unwrap_or(0);
    // Managed downloads live under `<assets>/models`; anything else the user pointed at is an
    // import and must never be touched by the managed-file lifecycle.
    let source = if path.starts_with(assets_dir.join("models")) {
        crate::models::LocalModelSource::Managed
    } else {
        crate::models::LocalModelSource::Imported
    };
    let model = crate::models::ConfiguredLocalModel {
        id: LEGACY_MIGRATED_MODEL_ID.to_string(),
        display_name,
        file_name,
        path: raw.to_string(),
        size_bytes,
        source,
        quantization: header
            .as_ref()
            .map(|h| h.quantization.clone())
            .unwrap_or_else(|| "GGML".to_string()),
        arch: header
            .as_ref()
            .map(|h| h.arch)
            .unwrap_or(crate::models::WhisperModelArch::Unknown),
        official_tier,
    };
    settings.configured_local_models.push(model);
    Some(LEGACY_MIGRATED_MODEL_ID.to_string())
}

/// Upgrades the stored `batch_size` of built-in presets from the v1 default (20) to 40.
///
/// Only rows flagged `is_builtin = 1` are touched, and only their untouched `batch_size` value is
/// rewritten: custom prompts, custom presets, and historical task snapshots keep their content.
fn refresh_builtin_presets(conn: &Connection) -> CoreResult<()> {
    let mut stmt =
        conn.prepare("SELECT id, nodes_json FROM workflow_presets WHERE is_builtin = 1")?;
    let rows: Vec<(String, String)> = stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    for (id, nodes_json) in rows {
        let mut nodes: Vec<PipelineNode> = match from_json(&nodes_json) {
            Ok(nodes) => nodes,
            Err(_) => continue,
        };
        let mut changed = false;
        for node in &mut nodes {
            if matches!(node.kind, NodeKind::SmartSplit) {
                continue;
            }
            if let Some(cfg) = node.llm_config.as_mut() {
                if cfg.batch_size == LEGACY_DEFAULT_BATCH_SIZE {
                    cfg.batch_size = DEFAULT_BATCH_SIZE;
                    changed = true;
                }
            }
        }
        if !changed {
            continue;
        }
        conn.execute(
            "UPDATE workflow_presets SET nodes_json = ?2 WHERE id = ?1 AND is_builtin = 1",
            params![id, to_json(nodes.as_slice())?],
        )?;
    }
    Ok(())
}

fn ensure_secret_ref_not_plaintext(secret_ref: &str) -> CoreResult<()> {
    if sanitize_secret_text(secret_ref) != secret_ref {
        return Err(CoreError::Storage(
            "api_key_secret_ref must reference SecretStore instead of storing a raw credential"
                .to_string(),
        ));
    }
    Ok(())
}

fn row_to_workflow_preset(row: &Row<'_>) -> rusqlite::Result<CoreResult<WorkflowPreset>> {
    let id: String = row.get(0)?;
    let name: String = row.get(1)?;
    let i18n_key: Option<String> = row.get(2)?;
    let description: Option<String> = row.get(3)?;
    let is_builtin: i64 = row.get(4)?;
    let nodes_json: String = row.get(5)?;
    let created_at: String = row.get(6)?;
    Ok((|| {
        Ok(WorkflowPreset {
            id,
            name,
            i18n_key,
            description,
            is_builtin: is_builtin != 0,
            nodes: from_json(&nodes_json)?,
            created_at,
        })
    })())
}

fn row_to_style_template(row: &Row<'_>) -> rusqlite::Result<CoreResult<SubtitleStyleTemplate>> {
    let id: String = row.get(0)?;
    let name: String = row.get(1)?;
    let i18n_key: Option<String> = row.get(2)?;
    let is_builtin: i64 = row.get(3)?;
    let bilingual_order: String = row.get(4)?;
    let margin_bottom: i64 = row.get(5)?;
    let line_spacing: i64 = row.get(6)?;
    let alignment: i64 = row.get(7)?;
    let primary_json: String = row.get(8)?;
    let secondary_json: String = row.get(9)?;
    Ok((|| {
        Ok(SubtitleStyleTemplate {
            id,
            name,
            i18n_key,
            is_builtin: is_builtin != 0,
            bilingual_order: enum_from_str(&bilingual_order)?,
            margin_bottom: i64_to_u32(margin_bottom)?,
            line_spacing: i64_to_u32(line_spacing)?,
            alignment: i64_to_u8(alignment)?,
            primary: from_json(&primary_json)?,
            secondary: from_json(&secondary_json)?,
        })
    })())
}

fn row_to_task_record(row: &Row<'_>) -> rusqlite::Result<CoreResult<TaskRecord>> {
    let id: String = row.get(0)?;
    let batch_id: Option<String> = row.get(1)?;
    let title: String = row.get(2)?;
    let source_media_path: String = row.get(3)?;
    let media_probe_json: Option<String> = row.get(4)?;
    let selected_audio_track: i64 = row.get(5)?;
    let source_language: Option<String> = row.get(6)?;
    let target_language: String = row.get(7)?;
    let global_context: Option<String> = row.get(8)?;
    let snapshot_json: String = row.get(9)?;
    let style_template_id: Option<String> = row.get(10)?;
    let status: String = row.get(11)?;
    let cost_summary_json: Option<String> = row.get(12)?;
    let error_summary: Option<String> = row.get(13)?;
    let created_at: String = row.get(14)?;
    let updated_at: String = row.get(15)?;
    Ok((|| {
        Ok(TaskRecord {
            id,
            batch_id,
            title,
            source_media_path,
            media_probe: from_opt_json(media_probe_json.as_deref())?,
            selected_audio_track: i64_to_usize(selected_audio_track)?,
            source_language,
            target_language,
            global_context,
            workflow_snapshot: from_json(&snapshot_json)?,
            style_template_id,
            status: enum_from_str(&status)?,
            cost_summary: from_opt_json(cost_summary_json.as_deref())?,
            error_summary: error_summary.as_deref().map(sanitize_secret_text),
            created_at,
            updated_at,
        })
    })())
}

fn row_to_history_item(row: &Row<'_>) -> rusqlite::Result<CoreResult<TaskHistoryItem>> {
    let id: String = row.get(0)?;
    let batch_id: Option<String> = row.get(1)?;
    let batch_name: Option<String> = row.get(2)?;
    let title: String = row.get(3)?;
    let source_media_path: String = row.get(4)?;
    let source_language: Option<String> = row.get(5)?;
    let target_language: String = row.get(6)?;
    let status: String = row.get(7)?;
    let created_at: String = row.get(8)?;
    let updated_at: String = row.get(9)?;
    Ok((|| {
        Ok(TaskHistoryItem {
            id,
            batch_id,
            batch_name,
            title,
            source_media_path,
            source_language,
            target_language,
            status: enum_from_str(&status)?,
            created_at,
            updated_at,
        })
    })())
}

fn row_to_node_run_record(row: &Row<'_>) -> rusqlite::Result<CoreResult<NodeRunRecord>> {
    let task_id: String = row.get(0)?;
    let node_id: String = row.get(1)?;
    let node_name: String = row.get(2)?;
    let node_kind: String = row.get(3)?;
    let status: String = row.get(4)?;
    let model_used: Option<String> = row.get(5)?;
    let backend_used: Option<String> = row.get(6)?;
    let config_hash: Option<String> = row.get(7)?;
    let duration_ms: i64 = row.get(8)?;
    let batches: i64 = row.get(9)?;
    let retries: i64 = row.get(10)?;
    let usage_json: Option<String> = row.get(11)?;
    let cost_summary_json: Option<String> = row.get(12)?;
    let input_cache_path: Option<String> = row.get(13)?;
    let output_cache_path: Option<String> = row.get(14)?;
    let log_summary: Option<String> = row.get(15)?;
    let sanitized_error: Option<String> = row.get(16)?;
    let asr_trace_json: Option<String> = row.get(17)?;
    let started_at: Option<String> = row.get(18)?;
    let updated_at: String = row.get(19)?;
    Ok((|| {
        Ok(NodeRunRecord {
            task_id,
            node_id,
            node_name,
            node_kind: enum_from_str(&node_kind)?,
            status: enum_from_str(&status)?,
            model_used,
            backend_used,
            config_hash,
            duration_ms: i64_to_u64(duration_ms)?,
            batches: i64_to_u32(batches)?,
            retries: i64_to_u32(retries)?,
            usage: from_opt_json(usage_json.as_deref())?,
            cost_summary: from_opt_json(cost_summary_json.as_deref())?,
            input_cache_path,
            output_cache_path,
            log_summary: log_summary.as_deref().map(sanitize_secret_text),
            sanitized_error: sanitized_error.as_deref().map(sanitize_secret_text),
            // Runtime-only flag: not a node_run column, so persisted rows always read back false.
            gpu_fallback_to_cpu: false,
            asr_trace: from_opt_json(asr_trace_json.as_deref())?,
            started_at,
            updated_at,
        })
    })())
}

fn row_to_llm_provider(row: &Row<'_>) -> rusqlite::Result<CoreResult<LlmProviderConfig>> {
    let id: String = row.get(0)?;
    let name: String = row.get(1)?;
    let base_url: String = row.get(2)?;
    let api_key_secret_ref: String = row.get(3)?;
    let models_json: String = row.get(4)?;
    let default_model_id: Option<String> = row.get(5)?;
    let enabled: i64 = row.get(6)?;
    Ok((|| {
        Ok(LlmProviderConfig {
            id,
            name,
            base_url,
            api_key_secret_ref,
            models: from_json(&models_json)?,
            default_model_id,
            enabled: enabled != 0,
        })
    })())
}

fn row_to_asr_provider(row: &Row<'_>) -> rusqlite::Result<CoreResult<AsrProviderConfig>> {
    let id: String = row.get(0)?;
    let name: String = row.get(1)?;
    let base_url: String = row.get(2)?;
    let model: String = row.get(3)?;
    let api_key_secret_ref: String = row.get(4)?;
    let max_file_size_bytes: i64 = row.get(5)?;
    let price_per_minute: Option<f64> = row.get(6)?;
    let currency: String = row.get(7)?;
    let enabled: i64 = row.get(8)?;
    Ok((|| {
        Ok(AsrProviderConfig {
            id,
            name,
            base_url,
            model,
            api_key_secret_ref,
            max_file_size_bytes: i64_to_u64(max_file_size_bytes)?,
            price_per_minute,
            currency: enum_from_str(&currency)?,
            enabled: enabled != 0,
        })
    })())
}

fn collect_mapped_rows<T, F>(rows: rusqlite::MappedRows<'_, F>) -> CoreResult<Vec<T>>
where
    F: FnMut(&Row<'_>) -> rusqlite::Result<CoreResult<T>>,
{
    let mut items = Vec::new();
    for row in rows {
        items.push(row??);
    }
    Ok(items)
}

fn to_json<T: Serialize + ?Sized>(val: &T) -> CoreResult<String> {
    serde_json::to_string(val).map_err(storage_err)
}

fn to_opt_json<T: Serialize>(val: &Option<T>) -> CoreResult<Option<String>> {
    val.as_ref().map(to_json).transpose()
}

fn from_json<T: DeserializeOwned>(raw: &str) -> CoreResult<T> {
    serde_json::from_str(raw).map_err(storage_err)
}

fn from_opt_json<T: DeserializeOwned>(raw: Option<&str>) -> CoreResult<Option<T>> {
    raw.map(from_json).transpose()
}

fn enum_to_str<T: Serialize>(val: &T) -> CoreResult<String> {
    match serde_json::to_value(val).map_err(storage_err)? {
        serde_json::Value::String(s) => Ok(s),
        other => Ok(other.to_string()),
    }
}

fn enum_from_str<T: DeserializeOwned>(raw: &str) -> CoreResult<T> {
    serde_json::from_value(serde_json::Value::String(raw.to_string())).map_err(storage_err)
}

fn bool_to_i64(flag: bool) -> i64 {
    i64::from(flag)
}

fn u64_to_i64(val: u64) -> CoreResult<i64> {
    i64::try_from(val).map_err(storage_err)
}

fn usize_to_i64(val: usize) -> CoreResult<i64> {
    i64::try_from(val).map_err(storage_err)
}

fn i64_to_u64(val: i64) -> CoreResult<u64> {
    u64::try_from(val).map_err(storage_err)
}

fn i64_to_usize(val: i64) -> CoreResult<usize> {
    usize::try_from(val).map_err(storage_err)
}

fn i64_to_u32(val: i64) -> CoreResult<u32> {
    u32::try_from(val).map_err(storage_err)
}

fn i64_to_u8(val: i64) -> CoreResult<u8> {
    u8::try_from(val).map_err(storage_err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::CoreError;
    use crate::models::{
        AppSettings, AsrProviderConfig, AudioTrackInfo, BatchRecord, CostEstimateStage, Currency,
        LlmModelConfig, LlmProviderConfig, MediaProbe, NodeKind, NodeRunRecord, NodeStatus,
        SubtitleStyleTemplate, TaskCostSummary, TaskRecord, TaskStatus, TokenUsage, WorkflowPreset,
        WorkflowSnapshot,
    };
    use rusqlite::{params, OptionalExtension};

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
        assert_eq!(
            reloaded.workflow_snapshot.nodes.len(),
            task.workflow_snapshot.nodes.len()
        );
    }

    #[test]
    fn open_and_reopen_seeds_builtin_presets_and_style_templates_idempotently() {
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("nested").join("app.db");

        {
            let db = AppDatabase::open(&db_path).unwrap();
            let presets = db.list_workflow_presets().unwrap();
            assert_eq!(presets.len(), 3);
            assert!(presets.iter().any(|p| p.id == "preset-fast"));
            assert!(presets.iter().any(|p| p.id == "preset-default"));
            assert!(presets.iter().any(|p| p.id == "preset-reflection"));

            let styles = db.list_style_templates().unwrap();
            assert_eq!(styles.len(), 7);
            assert!(styles.iter().any(|s| s.id == "style-classic"));
            assert!(styles.iter().any(|s| s.id == "style-cinema"));
            assert!(styles.iter().any(|s| s.id == "style-boxed"));
            assert!(styles.iter().any(|s| s.id == "style-minimal"));
            assert!(styles.iter().any(|s| s.id == "style-broadcast"));
            assert!(styles.iter().any(|s| s.id == "style-bilingual-study"));
            assert!(styles.iter().any(|s| s.id == "style-vertical-short"));

            // Verify WAL journal mode is active for file-backed DB.
            let mode: String = db
                .lock_conn()
                .unwrap()
                .query_row("PRAGMA journal_mode;", [], |r| r.get(0))
                .unwrap();
            assert_eq!(mode.to_ascii_lowercase(), "wal");

            // Customize one built-in preset to ensure re-open does not clobber user edits.
            let mut customized = presets[0].clone();
            customized.name = "Custom Fast Name".to_string();
            db.upsert_workflow_preset(&customized).unwrap();
        }

        let reopened = AppDatabase::open(&db_path).unwrap();
        let presets = reopened.list_workflow_presets().unwrap();
        assert_eq!(presets.len(), 3);
        assert_eq!(presets[0].name, "Custom Fast Name");
        assert_eq!(reopened.list_style_templates().unwrap().len(), 7);
    }

    #[test]
    fn workflow_preset_and_style_template_crud_roundtrip() {
        let db = AppDatabase::open_in_memory().unwrap();
        let mut custom_preset = WorkflowPreset::builtin_presets()[0].clone();
        custom_preset.id = "preset-custom-1".to_string();
        custom_preset.name = "My Custom Workflow".to_string();
        custom_preset.is_builtin = false;
        db.upsert_workflow_preset(&custom_preset).unwrap();

        let presets = db.list_workflow_presets().unwrap();
        assert_eq!(presets.len(), 4);
        assert!(presets.iter().any(|p| p.id == "preset-custom-1"));

        db.delete_workflow_preset("preset-custom-1").unwrap();
        assert_eq!(db.list_workflow_presets().unwrap().len(), 3);

        let mut custom_style = SubtitleStyleTemplate::builtin_templates()[0].clone();
        custom_style.id = "style-custom-1".to_string();
        custom_style.name = "Custom Neon".to_string();
        custom_style.is_builtin = false;
        db.upsert_style_template(&custom_style).unwrap();

        let styles = db.list_style_templates().unwrap();
        assert_eq!(styles.len(), 8);
        assert!(styles
            .iter()
            .any(|s| s.id == "style-custom-1" && s.name == "Custom Neon"));
    }

    #[test]
    fn batch_task_history_snapshot_and_node_runs_roundtrip() {
        let db = AppDatabase::open_in_memory().unwrap();
        let preset = WorkflowPreset::builtin_presets()[1].clone();

        let batch = BatchRecord::new("Batch Demo", vec!["t1".to_string()]);
        db.create_batch(&batch).unwrap();

        let mut t1 = TaskRecord::new_from_preset("t1", "D:/videos/ep01.mp4", &preset);
        t1.batch_id = Some(batch.id.clone());
        t1.source_language = Some("en".to_string());
        t1.global_context = Some("Glossary: mini-sub-tran".to_string());
        t1.style_template_id = Some("style-classic".to_string());
        t1.media_probe = Some(MediaProbe {
            path: "D:/videos/ep01.mp4".to_string(),
            format_name: "mp4".to_string(),
            duration_ms: 120_000,
            width: 1920,
            height: 1080,
            size_bytes: 20_480_000,
            video_codec: Some("h264".to_string()),
            audio_tracks: vec![AudioTrackInfo {
                index: 0,
                stream_index: 1,
                codec_name: "aac".to_string(),
                language: Some("eng".to_string()),
                title: None,
                channels: 2,
                sample_rate: 48_000,
            }],
        });
        t1.cost_summary = Some(TaskCostSummary {
            stage: CostEstimateStage::Final,
            steps: vec![],
            total_usage: TokenUsage {
                prompt_tokens: 500,
                completion_tokens: 200,
                cached_tokens: Some(100),
                reasoning_tokens: None,
            },
            overall_cache_hit_rate: Some(0.2),
            totals_by_currency: vec![],
            has_unconfigured_pricing: false,
            estimated_total_duration_ms_min: None,
            estimated_total_duration_ms_max: None,
        });
        t1.status = TaskStatus::Running;
        t1.updated_at = "2026-11-28T10:00:00Z".to_string();
        db.create_task(&t1).unwrap();

        let mut t2 = TaskRecord::new_from_preset("t2", "D:/videos/ep02.mp4", &preset);
        t2.status = TaskStatus::Completed;
        t2.updated_at = "2026-11-28T11:00:00Z".to_string();
        db.create_task(&t2).unwrap();

        assert!(db.get_task("missing").unwrap().is_none());
        assert_eq!(db.get_task("t1").unwrap().unwrap(), t1);

        let history = db.list_history_summary().unwrap();
        assert_eq!(history.len(), 2);
        assert_eq!(history[0].id, "t2");
        assert_eq!(history[0].batch_id, None);
        assert_eq!(history[0].batch_name, None);
        assert_eq!(history[0].source_media_path, "D:/videos/ep02.mp4");
        assert_eq!(history[0].status, TaskStatus::Completed);
        assert_eq!(history[1].id, "t1");
        assert_eq!(history[1].batch_id.as_deref(), Some(batch.id.as_str()));
        assert_eq!(history[1].batch_name.as_deref(), Some("Batch Demo"));
        assert_eq!(history[1].title, "ep01.mp4");
        assert_eq!(history[1].source_media_path, "D:/videos/ep01.mp4");
        assert_eq!(history[1].source_language.as_deref(), Some("en"));
        assert_eq!(history[1].target_language, "zh-CN");

        // Update task status & verify missing task update fails
        t1.status = TaskStatus::AwaitingReview;
        t1.updated_at = "2026-11-28T12:00:00Z".to_string();
        db.update_task(&t1).unwrap();
        assert_eq!(
            db.get_task("t1").unwrap().unwrap().status,
            TaskStatus::AwaitingReview
        );
        let mut missing_task = t1.clone();
        missing_task.id = "does-not-exist".to_string();
        assert!(matches!(
            db.update_task(&missing_task),
            Err(CoreError::Storage(_))
        ));

        let mut updated_snap = t1.workflow_snapshot.clone();
        updated_snap.nodes.pop();
        db.update_task_snapshot("t1", &updated_snap).unwrap();
        let reloaded = db.get_task("t1").unwrap().unwrap();
        assert_eq!(
            reloaded.workflow_snapshot.nodes.len(),
            updated_snap.nodes.len()
        );

        // Missing task or invalid snapshot fails cleanly
        assert!(matches!(
            db.update_task_snapshot("does-not-exist", &updated_snap),
            Err(CoreError::Storage(_))
        ));
        let invalid_snap = WorkflowSnapshot::with_nodes(vec![]);
        assert!(matches!(
            db.update_task_snapshot("t1", &invalid_snap),
            Err(CoreError::InvalidWorkflow(_))
        ));

        // Upsert node runs and verify updates don't duplicate
        let mut nr1 = NodeRunRecord {
            task_id: "t1".to_string(),
            node_id: "extract_audio".to_string(),
            node_name: "Extract Audio".to_string(),
            node_kind: NodeKind::ExtractAudio,
            status: NodeStatus::Running,
            model_used: None,
            backend_used: Some("ffmpeg".to_string()),
            config_hash: Some("abc".to_string()),
            duration_ms: 100,
            batches: 0,
            retries: 0,
            usage: None,
            cost_summary: None,
            input_cache_path: None,
            output_cache_path: Some("t1/audio.wav".to_string()),
            log_summary: Some("extracting".to_string()),
            sanitized_error: None,
            gpu_fallback_to_cpu: false,
            asr_trace: None,
            started_at: None,
            updated_at: "2026-11-28T10:01:00Z".to_string(),
        };
        db.upsert_node_run(&nr1).unwrap();
        nr1.status = NodeStatus::Completed;
        nr1.duration_ms = 250;
        db.upsert_node_run(&nr1).unwrap();

        let nr2 = NodeRunRecord {
            task_id: "t1".to_string(),
            node_id: "asr".to_string(),
            node_name: "Speech Recognition".to_string(),
            node_kind: NodeKind::Asr,
            status: NodeStatus::Completed,
            model_used: Some("small".to_string()),
            backend_used: Some("whisper-cpu".to_string()),
            config_hash: Some("def".to_string()),
            duration_ms: 1200,
            batches: 1,
            retries: 0,
            usage: None,
            cost_summary: None,
            input_cache_path: Some("t1/audio.wav".to_string()),
            output_cache_path: Some("t1/steps/asr.json".to_string()),
            log_summary: None,
            sanitized_error: None,
            gpu_fallback_to_cpu: false,
            asr_trace: None,
            started_at: Some("2026-11-28T10:01:30Z".to_string()),
            updated_at: "2026-11-28T10:02:00Z".to_string(),
        };
        db.upsert_node_run(&nr2).unwrap();

        let runs = db.list_node_runs("t1").unwrap();
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].node_id, "extract_audio");
        assert_eq!(runs[0].status, NodeStatus::Completed);
        assert_eq!(runs[0].duration_ms, 250);
        assert_eq!(runs[0].started_at, None);
        assert_eq!(runs[1].node_id, "asr");
        assert_eq!(runs[1].started_at.as_deref(), Some("2026-11-28T10:01:30Z"));
    }

    #[test]
    fn settings_defaults_and_persists_across_reopen() {
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("settings.db");

        {
            let db = AppDatabase::open(&db_path).unwrap();
            let defaults = db.load_settings().unwrap();
            assert_eq!(defaults, AppSettings::default());

            let mut updated = defaults;
            updated.default_target_language = "ja".to_string();
            updated.cloud_concurrency = 5;
            updated.accent_color = "#34C759".to_string();
            db.save_settings(&updated).unwrap();
        }

        let reopened = AppDatabase::open(&db_path).unwrap();
        let loaded = reopened.load_settings().unwrap();
        assert_eq!(loaded.default_target_language, "ja");
        assert_eq!(loaded.cloud_concurrency, 5);
        assert_eq!(loaded.accent_color, "#34C759");
    }

    #[test]
    fn provider_configs_crud_stores_secret_refs_without_plaintext_keys() {
        let db = AppDatabase::open_in_memory().unwrap();
        let llm = LlmProviderConfig {
            id: "openai".to_string(),
            name: "OpenAI".to_string(),
            base_url: "https://api.openai.com/v1".to_string(),
            api_key_secret_ref: "llm:openai".to_string(),
            models: vec![LlmModelConfig {
                id: "gpt-4o-mini".to_string(),
                display_name: "GPT-4o mini".to_string(),
                supports_thinking: false,
                pricing: None,
                is_local_free: false,
            }],
            default_model_id: Some("gpt-4o-mini".to_string()),
            enabled: true,
        };
        db.upsert_llm_provider(&llm).unwrap();
        let llms = db.list_llm_providers().unwrap();
        assert_eq!(llms, vec![llm.clone()]);

        // Raw secret in `api_key_secret_ref` is rejected.
        let mut bad_llm = llm;
        bad_llm.api_key_secret_ref = "sk-plaintext-key-999999".to_string();
        assert!(matches!(
            db.upsert_llm_provider(&bad_llm),
            Err(CoreError::Storage(_))
        ));

        let asr = AsrProviderConfig {
            id: "groq-whisper".to_string(),
            name: "Groq Whisper".to_string(),
            base_url: "https://api.groq.com/openai/v1".to_string(),
            model: "whisper-large-v3-turbo".to_string(),
            api_key_secret_ref: "asr:groq".to_string(),
            max_file_size_bytes: 25 * 1024 * 1024,
            price_per_minute: Some(0.00067),
            currency: Currency::Usd,
            enabled: true,
        };
        db.upsert_asr_provider(&asr).unwrap();
        let asrs = db.list_asr_providers().unwrap();
        assert_eq!(asrs, vec![asr.clone()]);

        let mut bad_asr = asr;
        bad_asr.api_key_secret_ref = "gsk_plaintext_99999999".to_string();
        assert!(matches!(
            db.upsert_asr_provider(&bad_asr),
            Err(CoreError::Storage(_))
        ));

        db.delete_llm_provider("openai").unwrap();
        db.delete_asr_provider("groq-whisper").unwrap();
        assert!(db.list_llm_providers().unwrap().is_empty());
        assert!(db.list_asr_providers().unwrap().is_empty());
    }

    #[test]
    fn foreign_key_and_secret_redaction_are_enforced() {
        let db = AppDatabase::open_in_memory().unwrap();
        let preset = WorkflowPreset::builtin_presets()[0].clone();
        let mut orphan = TaskRecord::new_from_preset("orphan", "clip.mp4", &preset);
        orphan.batch_id = Some("nonexistent-batch".to_string());
        assert!(matches!(
            db.create_task(&orphan),
            Err(CoreError::Storage(_))
        ));

        let mut leaky = TaskRecord::new_from_preset("t-redact", "clip.mp4", &preset);
        leaky.error_summary = Some("Bearer sk-secret-leak-987654321".to_string());
        db.create_task(&leaky).unwrap();
        let loaded = db.get_task("t-redact").unwrap().unwrap();
        let err_msg = loaded.error_summary.unwrap();
        assert!(!err_msg.contains("sk-secret-leak-987654321"));
        assert!(err_msg.contains("[REDACTED]"));
    }

    #[test]
    fn create_and_update_task_reject_invalid_workflow_snapshot_bounds() {
        let db = AppDatabase::open_in_memory().unwrap();
        let preset = WorkflowPreset::builtin_presets()[0].clone();

        type SnapshotMutator = fn(&mut WorkflowSnapshot);

        let make_task_with_mut = |id: &str, mutator: SnapshotMutator| {
            let mut task = TaskRecord::new_from_preset(id, "clip.mp4", &preset);
            mutator(&mut task.workflow_snapshot);
            task
        };

        let invalid_cases: Vec<(&str, SnapshotMutator)> = vec![
            ("bad-batch", |wf| {
                wf.nodes[2].llm_config_mut().unwrap().batch_size = 0;
            }),
            ("bad-concurrency", |wf| {
                wf.nodes[2].llm_config_mut().unwrap().concurrency = 0;
            }),
            ("bad-temp-nan", |wf| {
                wf.nodes[2].llm_config_mut().unwrap().temperature = f32::NAN;
            }),
            ("bad-temp-neg", |wf| {
                wf.nodes[2].llm_config_mut().unwrap().temperature = -0.2;
            }),
            ("bad-temp-high", |wf| {
                wf.nodes[2].llm_config_mut().unwrap().temperature = 2.5;
            }),
            ("bad-max-chars", |wf| {
                wf.nodes[2].llm_config_mut().unwrap().max_line_chars = Some(0);
            }),
        ];

        for (id, mutator) in invalid_cases {
            let bad_task = make_task_with_mut(id, mutator);
            assert!(
                matches!(
                    db.create_task(&bad_task),
                    Err(CoreError::InvalidWorkflow(_))
                ),
                "create_task must reject {id}"
            );
            assert!(db.get_task(id).unwrap().is_none());
        }

        let valid = TaskRecord::new_from_preset("valid-task", "clip.mp4", &preset);
        db.create_task(&valid).unwrap();

        let mut updated_bad = valid.clone();
        updated_bad.workflow_snapshot.nodes[2]
            .llm_config_mut()
            .unwrap()
            .batch_size = 0;
        assert!(matches!(
            db.update_task(&updated_bad),
            Err(CoreError::InvalidWorkflow(_))
        ));
    }

    #[test]
    fn schema_initialization_sets_user_version_to_four_idempotently() {
        let mem_db = AppDatabase::open_in_memory().unwrap();
        let mem_ver: i64 = mem_db
            .lock_conn()
            .unwrap()
            .query_row("PRAGMA user_version;", [], |row| row.get(0))
            .unwrap();
        assert_eq!(mem_ver, 4);

        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("versioned.db");
        {
            let file_db = AppDatabase::open(&db_path).unwrap();
            let conn = file_db.lock_conn().unwrap();
            let file_ver: i64 = conn
                .query_row("PRAGMA user_version;", [], |row| row.get(0))
                .unwrap();
            assert_eq!(file_ver, 4);
            conn.execute_batch("PRAGMA user_version = 2;").unwrap();
        }

        let reopened = AppDatabase::open(&db_path).unwrap();
        let reopened_ver: i64 = reopened
            .lock_conn()
            .unwrap()
            .query_row("PRAGMA user_version;", [], |row| row.get(0))
            .unwrap();
        assert_eq!(reopened_ver, 4);
    }

    #[test]
    fn v3_migration_adds_asr_trace_column_and_keeps_existing_rows() {
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("v2.db");
        {
            let db = AppDatabase::open(&db_path).unwrap();
            let preset = WorkflowPreset::builtin_presets()[1].clone();
            let task = TaskRecord::new_from_preset("t-legacy", "a.mp4", &preset);
            db.create_task(&task).unwrap();
            let conn = db.lock_conn().unwrap();
            // Rewind to the v2 shape: no `asr_trace_json`, `user_version = 2`.
            conn.execute_batch(
                "ALTER TABLE node_runs DROP COLUMN asr_trace_json;
                 INSERT INTO node_runs (task_id, node_id, node_name, node_kind, status, updated_at)
                 VALUES ('t-legacy', 'asr', 'ASR', 'asr', 'completed', '2026-12-01T00:00:00Z');
                 PRAGMA user_version = 2;",
            )
            .unwrap();
        }

        let reopened = AppDatabase::open(&db_path).unwrap();
        let runs = reopened.list_node_runs("t-legacy").unwrap();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].node_id, "asr");
        assert!(runs[0].asr_trace.is_none());

        let version: i64 = reopened
            .lock_conn()
            .unwrap()
            .query_row("PRAGMA user_version;", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, 4);

        // Idempotent: reopening an already-migrated database is a no-op.
        drop(reopened);
        let again = AppDatabase::open(&db_path).unwrap();
        assert_eq!(again.list_node_runs("t-legacy").unwrap().len(), 1);
    }

    #[test]
    fn node_run_asr_trace_roundtrips_through_sqlite() {
        let db = AppDatabase::open_in_memory().unwrap();
        let preset = WorkflowPreset::builtin_presets()[1].clone();
        let task = TaskRecord::new_from_preset("t-trace", "a.mp4", &preset);
        db.create_task(&task).unwrap();

        let trace = crate::models::AsrRouteTrace {
            decision: crate::models::AsrRouteDecision::LanguageRoute,
            resolved_model_ref: Some("local:kotoba-ja".to_string()),
            engine_display: "whisper.cpp (kotoba)".to_string(),
            engine_path: "/models/kotoba.bin".to_string(),
            lang_param: Some("ja".to_string()),
            pre_lid_summary: "single ja 0.96".to_string(),
            degraded_reason: None,
            samples: vec![crate::models::PreLidSample {
                position_label: "middle".to_string(),
                start_ms: 1_000,
                end_ms: 21_000,
                detected_lang: "ja".to_string(),
                probability: 0.96,
                rms_dbfs: -18.2,
                shifted: false,
            }],
        };
        let mut record = NodeRunRecord {
            task_id: "t-trace".to_string(),
            node_id: "asr".to_string(),
            node_name: "ASR".to_string(),
            node_kind: NodeKind::Asr,
            status: NodeStatus::Completed,
            model_used: Some("kotoba".to_string()),
            backend_used: Some("vulkan".to_string()),
            config_hash: Some("h".to_string()),
            duration_ms: 1_234,
            batches: 1,
            retries: 0,
            usage: None,
            cost_summary: None,
            input_cache_path: None,
            output_cache_path: None,
            log_summary: Some("backend=vulkan lang=ja".to_string()),
            sanitized_error: None,
            gpu_fallback_to_cpu: false,
            asr_trace: Some(trace.clone()),
            started_at: Some("2026-12-12T09:59:00Z".to_string()),
            updated_at: "2026-12-12T10:00:00Z".to_string(),
        };
        db.upsert_node_run(&record).unwrap();
        assert_eq!(
            db.list_node_runs("t-trace").unwrap()[0].asr_trace,
            Some(trace)
        );

        record.asr_trace = None;
        db.upsert_node_run(&record).unwrap();
        assert!(db.list_node_runs("t-trace").unwrap()[0].asr_trace.is_none());
    }

    #[test]
    fn legacy_asr_migration_runs_once_and_never_resurrects_deleted_models() {
        let tmp = tempfile::tempdir().unwrap();
        let assets = tmp.path().join("assets");
        let models = assets.join("models");
        std::fs::create_dir_all(&models).unwrap();
        let model_path = models.join("ggml-medium-q5_0.bin");
        std::fs::write(&model_path, b"stub-not-ggml").unwrap();

        let mut settings = AppSettings {
            active_asr_mode: crate::models::AsrMode::Local,
            ..AppSettings::default()
        };
        settings.local_asr.model_path = Some(model_path.to_string_lossy().into_owned());

        assert!(migrate_legacy_asr_settings_if_needed(
            &mut settings,
            &assets
        ));
        assert!(settings.asr_routing_migrated);
        assert_eq!(settings.configured_local_models.len(), 1);
        let migrated = &settings.configured_local_models[0];
        assert_eq!(migrated.id, LEGACY_MIGRATED_MODEL_ID);
        assert_eq!(migrated.official_tier.as_deref(), Some("medium"));
        // A non-GGML stub file must not abort the migration.
        assert_eq!(migrated.arch, crate::models::WhisperModelArch::Unknown);
        assert_eq!(
            settings.asr_fallback_model_ref.as_deref(),
            Some("local:local-migrated-1")
        );

        // The user deletes the model, then restarts: nothing may come back.
        settings.configured_local_models.clear();
        settings.asr_fallback_model_ref = None;
        assert!(!migrate_legacy_asr_settings_if_needed(
            &mut settings,
            &assets
        ));
        assert!(settings.configured_local_models.is_empty());
        assert!(settings.asr_fallback_model_ref.is_none());
    }

    #[test]
    fn legacy_asr_migration_maps_cloud_mode_and_ignores_missing_files() {
        let tmp = tempfile::tempdir().unwrap();
        let mut settings = AppSettings {
            active_asr_mode: crate::models::AsrMode::Cloud,
            active_cloud_asr_id: Some("groq".to_string()),
            ..AppSettings::default()
        };
        settings.local_asr.model_path = Some("/nowhere/ggml-small.bin".to_string());

        assert!(migrate_legacy_asr_settings_if_needed(
            &mut settings,
            tmp.path()
        ));
        assert!(settings.configured_local_models.is_empty());
        assert_eq!(
            settings.asr_fallback_model_ref.as_deref(),
            Some("cloud:groq")
        );
    }

    #[test]
    fn v1_migration_upgrades_only_builtin_batch_size_and_preserves_custom_presets() {
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("v1.db");
        let builtin_id = {
            let db = AppDatabase::open(&db_path).unwrap();
            let mut builtin = db.list_workflow_presets().unwrap()[0].clone();
            assert!(builtin.is_builtin);

            // Simulate a schema-v1 row: transform nodes still ship the legacy batch size while the
            // user's prompt edit must survive the migration.
            for node in &mut builtin.nodes {
                if matches!(node.kind, NodeKind::SmartSplit) {
                    continue;
                }
                if let Some(cfg) = node.llm_config.as_mut() {
                    cfg.batch_size = LEGACY_DEFAULT_BATCH_SIZE;
                    cfg.prompt_template = "KEEP_ME {{target_language}}".to_string();
                }
            }
            db.upsert_workflow_preset(&builtin).unwrap();

            // A user-created preset with the same legacy batch size must never be rewritten.
            let mut custom = builtin.clone();
            custom.id = "custom-keep".to_string();
            custom.is_builtin = false;
            custom.name = "Custom".to_string();
            db.upsert_workflow_preset(&custom).unwrap();

            db.lock_conn()
                .unwrap()
                .execute_batch("PRAGMA user_version = 1;")
                .unwrap();
            builtin.id
        };

        let reopened = AppDatabase::open(&db_path).unwrap();
        let presets = reopened.list_workflow_presets().unwrap();

        let migrated = presets.iter().find(|p| p.id == builtin_id).unwrap();
        for node in &migrated.nodes {
            if matches!(node.kind, NodeKind::SmartSplit) {
                continue;
            }
            let Some(cfg) = node.llm_config.as_ref() else {
                continue;
            };
            assert_eq!(cfg.batch_size, DEFAULT_BATCH_SIZE);
            assert_eq!(cfg.prompt_template, "KEEP_ME {{target_language}}");
        }

        let custom = presets.iter().find(|p| p.id == "custom-keep").unwrap();
        for node in &custom.nodes {
            if matches!(node.kind, NodeKind::SmartSplit) {
                continue;
            }
            if let Some(cfg) = node.llm_config.as_ref() {
                assert_eq!(
                    cfg.batch_size, LEGACY_DEFAULT_BATCH_SIZE,
                    "custom presets must not be migrated"
                );
            }
        }

        let version: i64 = reopened
            .lock_conn()
            .unwrap()
            .query_row("PRAGMA user_version;", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, 4);
    }

    #[test]
    fn delete_node_runs_for_task_except_removes_stale_nodes_only_for_target_task() {
        let db = AppDatabase::open_in_memory().unwrap();
        let preset = WorkflowPreset::builtin_presets()[1].clone();
        let t1 = TaskRecord::new_from_preset("t1", "a.mp4", &preset);
        let t2 = TaskRecord::new_from_preset("t2", "b.mp4", &preset);
        db.create_task(&t1).unwrap();
        db.create_task(&t2).unwrap();

        let make_run = |task_id: &str, node_id: &str, kind: NodeKind| NodeRunRecord {
            task_id: task_id.to_string(),
            node_id: node_id.to_string(),
            node_name: node_id.to_string(),
            node_kind: kind,
            status: NodeStatus::Completed,
            model_used: None,
            backend_used: None,
            config_hash: Some("h".to_string()),
            duration_ms: 10,
            batches: 1,
            retries: 0,
            usage: None,
            cost_summary: None,
            input_cache_path: None,
            output_cache_path: None,
            log_summary: None,
            sanitized_error: None,
            gpu_fallback_to_cpu: false,
            asr_trace: None,
            started_at: None,
            updated_at: "2026-11-28T10:00:00Z".to_string(),
        };

        db.upsert_node_run(&make_run("t1", "extract_audio", NodeKind::ExtractAudio))
            .unwrap();
        db.upsert_node_run(&make_run("t1", "asr", NodeKind::Asr))
            .unwrap();
        db.upsert_node_run(&make_run("t1", "translate", NodeKind::LlmTransform))
            .unwrap();
        db.upsert_node_run(&make_run("t2", "translate", NodeKind::LlmTransform))
            .unwrap();

        db.delete_node_runs_for_task_except("t1", &["extract_audio", "asr"])
            .unwrap();
        let t1_runs: Vec<String> = db
            .list_node_runs("t1")
            .unwrap()
            .into_iter()
            .map(|r| r.node_id)
            .collect();
        assert_eq!(t1_runs, vec!["extract_audio", "asr"]);
        assert_eq!(db.list_node_runs("t2").unwrap().len(), 1);

        db.delete_node_runs_for_task_except("t1", &[]).unwrap();
        assert!(db.list_node_runs("t1").unwrap().is_empty());
        assert_eq!(db.list_node_runs("t2").unwrap().len(), 1);
    }

    #[test]
    fn transition_task_status_if_is_conditional_and_preserves_other_fields() {
        let db = AppDatabase::open_in_memory().unwrap();
        let preset = WorkflowPreset::builtin_presets()[0].clone();
        let mut task = TaskRecord::new_from_preset("t-cond", "clip.mp4", &preset);
        task.status = TaskStatus::AwaitingReview;
        task.title = "Edited Title".to_string();
        db.create_task(&task).unwrap();

        assert!(!db
            .transition_task_status_if("t-cond", TaskStatus::Pending, TaskStatus::Completed)
            .unwrap());
        assert!(db
            .transition_task_status_if("t-cond", TaskStatus::AwaitingReview, TaskStatus::Completed)
            .unwrap());
        assert!(!db
            .transition_task_status_if("t-cond", TaskStatus::AwaitingReview, TaskStatus::Completed)
            .unwrap());

        let reloaded = db.get_task("t-cond").unwrap().unwrap();
        assert_eq!(reloaded.status, TaskStatus::Completed);
        assert_eq!(reloaded.title, "Edited Title");
    }

    #[test]
    fn v3_to_v4_migration_refreshes_builtins_adds_started_at_and_preserves_custom_styles() {
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("v3.db");
        let classic = SubtitleStyleTemplate::builtin_templates()
            .into_iter()
            .find(|t| t.id == "style-classic")
            .unwrap();
        let custom_style = {
            let mut style = classic.clone();
            style.id = "style-custom-v3".to_string();
            style.name = "Custom V3".to_string();
            style.is_builtin = false;
            style.primary.font_size = 99;
            style
        };

        // Hand-build a schema-v3 database: no `started_at`, stale builtin styling, a custom style.
        {
            let conn = rusqlite::Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "CREATE TABLE style_templates (
                     id TEXT PRIMARY KEY,
                     name TEXT NOT NULL,
                     i18n_key TEXT,
                     is_builtin INTEGER NOT NULL DEFAULT 0,
                     bilingual_order TEXT NOT NULL,
                     margin_bottom INTEGER NOT NULL,
                     line_spacing INTEGER NOT NULL,
                     alignment INTEGER NOT NULL,
                     primary_style_json TEXT NOT NULL,
                     secondary_style_json TEXT NOT NULL
                 );
                 CREATE TABLE node_runs (
                     task_id TEXT NOT NULL,
                     node_id TEXT NOT NULL,
                     node_name TEXT NOT NULL,
                     node_kind TEXT NOT NULL,
                     status TEXT NOT NULL,
                     model_used TEXT,
                     backend_used TEXT,
                     config_hash TEXT,
                     duration_ms INTEGER NOT NULL DEFAULT 0,
                     batches INTEGER NOT NULL DEFAULT 0,
                     retries INTEGER NOT NULL DEFAULT 0,
                     usage_json TEXT,
                     cost_summary_json TEXT,
                     input_cache_path TEXT,
                     output_cache_path TEXT,
                     log_summary TEXT,
                     sanitized_error TEXT,
                     asr_trace_json TEXT,
                     updated_at TEXT NOT NULL,
                     PRIMARY KEY (task_id, node_id)
                 );",
            )
            .unwrap();

            let mut stale = classic.clone();
            stale.name = "Stale Classic".to_string();
            stale.i18n_key = Some("style.template.stale".to_string());
            stale.primary.font_size = 12;
            for template in [stale, custom_style.clone()] {
                conn.execute(
                    "INSERT INTO style_templates (
                         id, name, i18n_key, is_builtin, bilingual_order,
                         margin_bottom, line_spacing, alignment,
                         primary_style_json, secondary_style_json
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                    params![
                        template.id,
                        template.name,
                        template.i18n_key,
                        bool_to_i64(template.is_builtin),
                        enum_to_str(&template.bilingual_order).unwrap(),
                        i64::from(template.margin_bottom),
                        i64::from(template.line_spacing),
                        i64::from(template.alignment),
                        to_json(&template.primary).unwrap(),
                        to_json(&template.secondary).unwrap(),
                    ],
                )
                .unwrap();
            }

            // A legacy node run row must survive the `started_at` ALTER.
            conn.execute(
                "INSERT INTO node_runs (
                     task_id, node_id, node_name, node_kind, status,
                     duration_ms, batches, retries, updated_at
                 ) VALUES ('legacy-task', 'asr', 'ASR', 'asr', 'completed', 42, 1, 0, '2026-12-01T00:00:00Z')",
                [],
            )
            .unwrap();
            conn.execute_batch("PRAGMA user_version = 3;").unwrap();
        }

        let db = AppDatabase::open(&db_path).unwrap();

        let version: i64 = db
            .lock_conn()
            .unwrap()
            .query_row("PRAGMA user_version;", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, 4);

        let columns: Vec<String> = {
            let conn = db.lock_conn().unwrap();
            let mut stmt = conn.prepare("PRAGMA table_info(node_runs);").unwrap();
            stmt.query_map([], |row| row.get::<_, String>(1))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap()
        };
        assert!(columns.iter().any(|name| name == "started_at"));
        let legacy_runs = db.list_node_runs("legacy-task").unwrap();
        assert_eq!(legacy_runs.len(), 1);
        assert_eq!(legacy_runs[0].duration_ms, 42);
        assert_eq!(legacy_runs[0].started_at, None);

        let styles = db.list_style_templates().unwrap();
        assert_eq!(styles.len(), 8);
        let refreshed = styles.iter().find(|s| s.id == "style-classic").unwrap();
        assert_eq!(refreshed.name, classic.name);
        assert_eq!(
            refreshed.i18n_key.as_deref(),
            Some("style.template.classic")
        );
        assert_eq!(refreshed.primary.font_size, classic.primary.font_size);
        assert!(refreshed.is_builtin);

        let preserved = styles.iter().find(|s| s.id == "style-custom-v3").unwrap();
        assert_eq!(preserved.name, "Custom V3");
        assert!(!preserved.is_builtin);
        assert_eq!(preserved.primary.font_size, 99);

        // The three new built-ins were seeded by the v4 pass.
        for id in [
            "style-broadcast",
            "style-bilingual-study",
            "style-vertical-short",
        ] {
            assert!(styles.iter().any(|s| s.id == id && s.is_builtin));
        }
    }

    fn seed_named_tasks(db: &AppDatabase, ids: &[(&str, &str)]) {
        let preset = WorkflowPreset::builtin_presets()[0].clone();
        for (id, path) in ids {
            let task = TaskRecord::new_from_preset(*id, *path, &preset);
            db.create_task(&task).unwrap();
            db.upsert_node_run(&NodeRunRecord {
                task_id: (*id).to_string(),
                node_id: "extract_audio".to_string(),
                node_name: "Extract Audio".to_string(),
                node_kind: NodeKind::ExtractAudio,
                status: NodeStatus::Completed,
                model_used: None,
                backend_used: None,
                config_hash: None,
                duration_ms: 10,
                batches: 0,
                retries: 0,
                usage: None,
                cost_summary: None,
                input_cache_path: None,
                output_cache_path: None,
                log_summary: None,
                sanitized_error: None,
                gpu_fallback_to_cpu: false,
                asr_trace: None,
                started_at: None,
                updated_at: "2026-12-13T00:00:00Z".to_string(),
            })
            .unwrap();
        }
    }

    #[test]
    fn delete_task_cascades_node_runs_and_prunes_batch_membership() {
        let db = AppDatabase::open_in_memory().unwrap();
        seed_named_tasks(&db, &[("t1", "a.mp4"), ("t2", "b.mp4")]);

        let batch = BatchRecord::new("Batch", vec!["t1".to_string(), "t2".to_string()]);
        db.create_batch(&batch).unwrap();
        let other = BatchRecord::new("Other", vec!["t1".to_string()]);
        db.create_batch(&other).unwrap();
        db.lock_conn()
            .unwrap()
            .execute(
                "UPDATE tasks SET batch_id = ?1 WHERE id = ?2",
                params![batch.id, "t1"],
            )
            .unwrap();
        db.lock_conn()
            .unwrap()
            .execute(
                "UPDATE tasks SET batch_id = ?1 WHERE id = ?2",
                params![batch.id, "t2"],
            )
            .unwrap();

        assert!(db.delete_task("t1").unwrap());
        assert!(db.get_task("t1").unwrap().is_none());
        assert!(db.list_node_runs("t1").unwrap().is_empty());
        assert!(db.get_task("t2").unwrap().is_some());
        assert_eq!(db.list_node_runs("t2").unwrap().len(), 1);

        // The shared batch keeps t2 and drops the empty batch entirely.
        let remaining: Option<String> = db
            .lock_conn()
            .unwrap()
            .query_row(
                "SELECT task_ids_json FROM batches WHERE id = ?1",
                [&batch.id],
                |row| row.get(0),
            )
            .optional()
            .unwrap();
        assert_eq!(remaining, Some(r#"["t2"]"#.to_string()));
        let other_count: i64 = db
            .lock_conn()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM batches WHERE id = ?1",
                [&other.id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(other_count, 0, "empty batch rows must be removed");

        // Deleting the last task drops the now-empty batch row.
        assert!(db.delete_task("t2").unwrap());
        let batch_count: i64 = db
            .lock_conn()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM batches", [], |row| row.get(0))
            .unwrap();
        assert_eq!(batch_count, 0);
        assert!(!db.delete_task("t2").unwrap());
    }

    #[test]
    fn delete_tasks_batch_reports_only_existing_ids_and_prunes_once() {
        let db = AppDatabase::open_in_memory().unwrap();
        seed_named_tasks(&db, &[("t1", "a.mp4"), ("t2", "b.mp4"), ("t3", "c.mp4")]);
        let batch = BatchRecord::new(
            "Batch",
            vec!["t1".to_string(), "t2".to_string(), "t3".to_string()],
        );
        db.create_batch(&batch).unwrap();

        let deleted = db
            .delete_tasks_batch(&["t1".to_string(), "missing".to_string(), "t3".to_string()])
            .unwrap();
        assert_eq!(deleted, vec!["t1".to_string(), "t3".to_string()]);
        assert!(db.get_task("t1").unwrap().is_none());
        assert!(db.get_task("t3").unwrap().is_none());
        assert!(db.list_node_runs("t1").unwrap().is_empty());
        assert_eq!(db.list_node_runs("t2").unwrap().len(), 1);

        let remaining: String = db
            .lock_conn()
            .unwrap()
            .query_row(
                "SELECT task_ids_json FROM batches WHERE id = ?1",
                [&batch.id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(remaining, r#"["t2"]"#);

        // A second pass deletes nothing and reports an empty result.
        assert!(db
            .delete_tasks_batch(&["t1".to_string()])
            .unwrap()
            .is_empty());
        assert!(db.delete_tasks_batch(&[]).unwrap().is_empty());

        // Removing the final member deletes the empty batch row.
        db.delete_tasks_batch(&["t2".to_string()]).unwrap();
        let batch_count: i64 = db
            .lock_conn()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM batches", [], |row| row.get(0))
            .unwrap();
        assert_eq!(batch_count, 0);
    }

    #[test]
    fn list_task_source_media_paths_returns_distinct_persisted_paths() {
        let db = AppDatabase::open_in_memory().unwrap();
        seed_named_tasks(
            &db,
            &[
                ("t1", "D:/videos/ep01.mp4"),
                ("t2", "D:/videos/ep01.mp4"),
                ("t3", "D:/videos/ep02.mp4"),
            ],
        );

        assert_eq!(
            db.list_task_source_media_paths().unwrap(),
            vec![
                "D:/videos/ep01.mp4".to_string(),
                "D:/videos/ep02.mp4".to_string()
            ]
        );

        db.delete_task("t1").unwrap();
        assert_eq!(
            db.list_task_source_media_paths().unwrap(),
            vec![
                "D:/videos/ep01.mp4".to_string(),
                "D:/videos/ep02.mp4".to_string()
            ]
        );
        db.delete_tasks_batch(&["t2".to_string()]).unwrap();
        assert_eq!(
            db.list_task_source_media_paths().unwrap(),
            vec!["D:/videos/ep02.mp4".to_string()]
        );
    }
}
