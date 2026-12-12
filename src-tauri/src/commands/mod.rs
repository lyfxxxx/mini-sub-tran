pub mod asr_models;
pub mod assets;
pub mod config;
pub mod proofread;
pub mod tasks;

use mini_sub_core::{
    detect_system_fonts, probe_media, resolve_ffprobe_bin_opt, AppDatabase, AppSettings, CoreError,
    CoreErrorPayload, CoreResult, NodeKind, SubtitleDocument, SubtitleStyleTemplate,
    TaskCacheStore, TaskRecord,
};
use std::path::{Path, PathBuf};

/// Converts a domain `CoreError` into its structured IPC payload.
pub fn to_payload(err: CoreError) -> CoreErrorPayload {
    err.to_payload()
}

/// Loads a task by ID or returns a storage error if absent.
pub fn load_task_or_err(db: &AppDatabase, task_id: &str) -> CoreResult<TaskRecord> {
    db.get_task(task_id)?
        .ok_or_else(|| CoreError::Storage(format!("task not found: {task_id}")))
}

/// Loads the latest editable or generated `SubtitleDocument` for a task.
pub fn load_task_subtitle_doc(
    cache: &TaskCacheStore,
    task: &TaskRecord,
) -> CoreResult<Option<SubtitleDocument>> {
    if let Some(doc) = cache.read_proofread(&task.id)? {
        return Ok(Some(doc));
    }
    for node in task.workflow_snapshot.nodes.iter().rev() {
        if node.enabled && node.kind != NodeKind::ExtractAudio {
            if let Some(doc) = cache.read_step_doc(&task.id, &node.id)? {
                return Ok(Some(doc));
            }
        }
    }
    Ok(None)
}

/// Resolves an effective `SubtitleStyleTemplate` from an override, explicit ID, task default, or built-in.
pub fn resolve_style_template(
    db: &AppDatabase,
    override_style: Option<SubtitleStyleTemplate>,
    explicit_style_id: Option<&str>,
    task_style_id: Option<&str>,
) -> CoreResult<SubtitleStyleTemplate> {
    if let Some(style) = override_style {
        return Ok(style);
    }
    let templates = db.list_style_templates()?;
    for candidate_id in [explicit_style_id, task_style_id].into_iter().flatten() {
        if let Some(found) = templates.iter().find(|t| t.id == candidate_id) {
            return Ok(found.clone());
        }
    }
    Ok(templates
        .into_iter()
        .next()
        .unwrap_or_else(|| SubtitleStyleTemplate::builtin_templates()[0].clone()))
}

/// Resolves `(width, height)` for ASS `PlayResX` / `PlayResY` from probe metadata or fallback `1920x1080`.
pub async fn resolve_play_res(task: &TaskRecord, settings: &AppSettings) -> (u32, u32) {
    if let Some(ref probe) = task.media_probe {
        if probe.width > 0 && probe.height > 0 {
            return (probe.width, probe.height);
        }
    }
    if let Some(ffprobe_bin) = resolve_ffprobe_bin_opt(settings) {
        if let Ok(probe) = probe_media(&ffprobe_bin, Path::new(&task.source_media_path)).await {
            if probe.width > 0 && probe.height > 0 {
                return (probe.width, probe.height);
            }
        }
    }
    (1920, 1080)
}

/// Discovers installed system fonts on a blocking thread pool.
pub async fn detect_system_fonts_async() -> CoreResult<Vec<mini_sub_core::SystemFont>> {
    tokio::task::spawn_blocking(detect_system_fonts)
        .await
        .map_err(|e| CoreError::Other(format!("font scan join failed: {e}")))
}

/// Looks up the parent font directory for the selected primary or secondary font family from a scanned font list.
pub fn find_fonts_dir_in_list(
    fonts: &[mini_sub_core::SystemFont],
    style: &SubtitleStyleTemplate,
) -> Option<PathBuf> {
    for target_family in [&style.primary.font_name, &style.secondary.font_name] {
        if let Some(font) = fonts
            .iter()
            .find(|f| f.family.eq_ignore_ascii_case(target_family.trim()))
        {
            if let Some(dir) = font.path.parent() {
                if !dir.as_os_str().is_empty() && dir.is_dir() {
                    return Some(dir.to_path_buf());
                }
            }
        }
    }
    None
}

/// Resolves an optional font directory containing the selected primary or secondary font family.
pub async fn resolve_fonts_dir_for_style(style: &SubtitleStyleTemplate) -> Option<PathBuf> {
    let fonts = detect_system_fonts_async().await.ok()?;
    find_fonts_dir_in_list(&fonts, style)
}

/// Normalizes an optional string, returning `None` when blank.
pub fn clean_opt_str(raw: Option<String>) -> Option<String> {
    raw.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// Normalizes an optional source language string, treating `"auto"` or blanks as `None`.
pub fn clean_source_lang(raw: Option<String>) -> Option<String> {
    clean_opt_str(raw).filter(|s| !s.eq_ignore_ascii_case("auto"))
}
