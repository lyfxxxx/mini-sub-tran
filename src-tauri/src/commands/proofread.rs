use super::{
    clean_opt_str, detect_system_fonts_async, find_fonts_dir_in_list, load_task_or_err,
    load_task_subtitle_doc, resolve_fonts_dir_for_style, resolve_play_res, resolve_style_template,
    to_payload,
};
use crate::events::TaskProgressEvent;
use crate::state::AppState;
use mini_sub_core::{
    atomic_write_bytes, evaluate_subtitle_quality, extract_frame, render_ass_frame_preview,
    resolve_ffmpeg_bin, serialize_ass, serialize_srt, CoreError, CoreErrorPayload, ExportFormat,
    ExportJob, ExportJobKind, SubtitleDocument, SubtitleQualityReport, SubtitleStyleTemplate,
    SynthesisMode, SystemFont, TaskRecord, TaskStatus,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};
use tauri::{AppHandle, State};
use tauri_specta::Event as _;

/// Proofreading document DTO with manual-edit dirty flag.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct ProofreadDocDto {
    pub task_id: String,
    pub doc: SubtitleDocument,
    pub is_manual: bool,
}

/// Target format/mode for a background export or video synthesis job.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case", tag = "kind")]
#[allow(clippy::large_enum_variant)]
pub enum ExportTargetKind {
    SubtitleFile {
        format: ExportFormat,
        /// Style chosen in the export dialog; falls back to the task style when omitted.
        style_template_id: Option<String>,
        style_override: Option<SubtitleStyleTemplate>,
    },
    VideoSynthesis {
        mode: SynthesisMode,
        style_template_id: Option<String>,
        style_override: Option<SubtitleStyleTemplate>,
    },
}

/// Request entry for queueing one background subtitle export or video synthesis job.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct QueueExportJobRequest {
    pub task_id: String,
    pub output_path: Option<String>,
    pub target: ExportTargetKind,
}

struct TempFileCleanupGuard {
    path: PathBuf,
}

impl Drop for TempFileCleanupGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Loads the task's independent proofreading subtitle document (or latest automatic step output).
#[tauri::command]
#[specta::specta]
pub async fn get_proofread(
    state: State<'_, AppState>,
    task_id: String,
) -> Result<ProofreadDocDto, CoreErrorPayload> {
    let task = load_task_or_err(&state.db, &task_id).map_err(to_payload)?;
    let cache = state.cache.clone();
    let tid = task_id.clone();
    let (doc, is_manual) = tokio::task::spawn_blocking(move || -> mini_sub_core::CoreResult<_> {
        let is_manual = cache.has_manual_proofread_edits(&tid)?;
        let doc = load_task_subtitle_doc(&cache, &task)?.unwrap_or_default();
        Ok((doc, is_manual))
    })
    .await
    .map_err(|e| {
        to_payload(CoreError::Storage(format!(
            "get_proofread join failed: {e}"
        )))
    })?
    .map_err(to_payload)?;

    Ok(ProofreadDocDto {
        task_id,
        doc,
        is_manual,
    })
}

/// Saves proofreading edits to `<task_dir>/proofread.json` without mutating pipeline step caches.
#[tauri::command]
#[specta::specta]
pub async fn save_proofread(
    state: State<'_, AppState>,
    task_id: String,
    doc: SubtitleDocument,
    is_manual: bool,
) -> Result<(), CoreErrorPayload> {
    let _task = load_task_or_err(&state.db, &task_id).map_err(to_payload)?;
    let cache = state.cache.clone();
    tokio::task::spawn_blocking(move || cache.write_proofread(&task_id, &doc, is_manual))
        .await
        .map_err(|e| {
            to_payload(CoreError::Storage(format!(
                "save_proofread join failed: {e}"
            )))
        })?
        .map_err(to_payload)?;
    Ok(())
}

/// Evaluates a subtitle document against the deterministic `quality.rs` thresholds.
///
/// Kept side-effect free so the IPC command and unit tests share exactly one code path.
pub fn evaluate_proofread_quality_impl(
    doc: &SubtitleDocument,
    target_language: &str,
) -> SubtitleQualityReport {
    evaluate_subtitle_quality(doc, target_language, &[], None)
}

/// Read-only subtitle quality evaluation used by the bilingual proofreading workspace.
///
/// Loads the task's current editable document when `doc` is omitted and never mutates
/// task status, caches, or the database.
#[tauri::command]
#[specta::specta]
pub async fn evaluate_proofread_quality(
    state: State<'_, AppState>,
    task_id: String,
    doc: Option<SubtitleDocument>,
) -> Result<SubtitleQualityReport, CoreErrorPayload> {
    let task = load_task_or_err(&state.db, &task_id).map_err(to_payload)?;
    let cache = state.cache.clone();
    let target_language = task.target_language.clone();
    let report = tokio::task::spawn_blocking(
        move || -> mini_sub_core::CoreResult<SubtitleQualityReport> {
            let effective_doc = match doc {
                Some(doc) => doc,
                None => load_task_subtitle_doc(&cache, &task)?.unwrap_or_default(),
            };
            Ok(evaluate_proofread_quality_impl(
                &effective_doc,
                &target_language,
            ))
        },
    )
    .await
    .map_err(|e| {
        to_payload(CoreError::Storage(format!(
            "evaluate_proofread_quality join failed: {e}"
        )))
    })?
    .map_err(to_payload)?;

    Ok(report)
}

/// Extracts a raw JPEG video frame at `timestamp_ms` under the task preview cache for Asset protocol display.
#[tauri::command]
#[specta::specta]
pub async fn extract_preview_frame(
    state: State<'_, AppState>,
    task_id: String,
    timestamp_ms: u64,
) -> Result<String, CoreErrorPayload> {
    let task = load_task_or_err(&state.db, &task_id).map_err(to_payload)?;
    let settings = state.db.load_settings().map_err(to_payload)?;
    let ffmpeg_bin = resolve_ffmpeg_bin(&settings).map_err(to_payload)?;

    let preview_dir = state.cache.task_dir(&task_id).join("previews");
    tokio::fs::create_dir_all(&preview_dir)
        .await
        .map_err(|e| to_payload(e.into()))?;
    let out_jpg = preview_dir.join(format!("frame_{timestamp_ms}.jpg"));

    extract_frame(
        &ffmpeg_bin,
        Path::new(&task.source_media_path),
        timestamp_ms,
        &out_jpg,
        1280,
    )
    .await
    .map_err(to_payload)?;

    Ok(out_jpg.to_string_lossy().into_owned())
}

/// Renders a single video frame with real `libass` subtitle burn-in for exact WYSIWYG verification.
#[tauri::command]
#[specta::specta]
pub async fn render_precise_preview(
    state: State<'_, AppState>,
    task_id: String,
    cue_id: Option<u32>,
    timestamp_ms: u64,
    style: SubtitleStyleTemplate,
) -> Result<String, CoreErrorPayload> {
    let task = load_task_or_err(&state.db, &task_id).map_err(to_payload)?;
    let settings = state.db.load_settings().map_err(to_payload)?;
    let ffmpeg_bin = resolve_ffmpeg_bin(&settings).map_err(to_payload)?;
    let cache = state.cache.clone();
    let task_clone = task.clone();
    let doc = tokio::task::spawn_blocking(move || load_task_subtitle_doc(&cache, &task_clone))
        .await
        .map_err(|e| {
            to_payload(CoreError::Storage(format!(
                "load subtitle join failed: {e}"
            )))
        })?
        .map_err(to_payload)?
        .ok_or_else(|| {
            to_payload(CoreError::Storage(format!(
                "no subtitle document available for task '{task_id}'"
            )))
        })?;

    let effective_ts = if timestamp_ms > 0 {
        timestamp_ms
    } else if let Some(cid) = cue_id {
        doc.cues
            .iter()
            .find(|c| c.id == cid)
            .map(|c| c.start_ms + (c.end_ms.saturating_sub(c.start_ms)) / 2)
            .unwrap_or(0)
    } else {
        0
    };

    let (res_x, res_y) = resolve_play_res(&task, &settings).await;
    let ass_content = serialize_ass(&doc, &style, res_x, res_y);

    let preview_dir = state.cache.task_dir(&task_id).join("previews");
    tokio::fs::create_dir_all(&preview_dir)
        .await
        .map_err(|e| to_payload(e.into()))?;

    let nonce = uuid::Uuid::new_v4().simple().to_string();
    let ass_path = preview_dir.join(format!("precise_{nonce}.ass"));
    let ass_path_write = ass_path.clone();
    tokio::task::spawn_blocking(move || {
        atomic_write_bytes(&ass_path_write, ass_content.as_bytes(), false)
    })
    .await
    .map_err(|e| to_payload(CoreError::Storage(format!("write preview ASS failed: {e}"))))?
    .map_err(to_payload)?;
    let _ass_guard = TempFileCleanupGuard {
        path: ass_path.clone(),
    };

    let fonts_dir = resolve_fonts_dir_for_style(&style).await;
    let out_jpg = preview_dir.join(format!("precise_{effective_ts}_{}.jpg", &nonce[..8]));

    render_ass_frame_preview(
        &ffmpeg_bin,
        Path::new(&task.source_media_path),
        effective_ts,
        &ass_path,
        fonts_dir.as_deref(),
        &out_jpg,
        1280,
    )
    .await
    .map_err(to_payload)?;

    Ok(out_jpg.to_string_lossy().into_owned())
}

/// Synchronously exports `.srt` or `.ass` subtitles for a single task and returns the written path.
#[tauri::command]
#[specta::specta]
pub async fn export_subtitles(
    app: AppHandle,
    state: State<'_, AppState>,
    task_id: String,
    format: ExportFormat,
    output_path: Option<String>,
    style: Option<SubtitleStyleTemplate>,
) -> Result<String, CoreErrorPayload> {
    let task = load_task_or_err(&state.db, &task_id).map_err(to_payload)?;
    let settings = state.db.load_settings().map_err(to_payload)?;
    let cache = state.cache.clone();
    let task_clone = task.clone();
    let doc = tokio::task::spawn_blocking(move || load_task_subtitle_doc(&cache, &task_clone))
        .await
        .map_err(|e| {
            to_payload(CoreError::Storage(format!(
                "load subtitle join failed: {e}"
            )))
        })?
        .map_err(to_payload)?
        .ok_or_else(|| {
            to_payload(CoreError::Storage(format!(
                "no subtitle document available to export for task '{task_id}'"
            )))
        })?;
    let resolved_style =
        resolve_style_template(&state.db, style, None, task.style_template_id.as_deref())
            .map_err(to_payload)?;

    let ext = match format {
        ExportFormat::Srt => "srt",
        ExportFormat::Ass => "ass",
    };
    let dest_path = resolve_export_output_path(
        &task,
        clean_opt_str(output_path),
        settings.default_export_dir.as_deref(),
        &state.app_data_dir,
        ext,
    )
    .map_err(to_payload)?;

    let content = match format {
        ExportFormat::Srt => serialize_srt(&doc, resolved_style.bilingual_order),
        ExportFormat::Ass => {
            let (res_x, res_y) = resolve_play_res(&task, &settings).await;
            serialize_ass(&doc, &resolved_style, res_x, res_y)
        }
    };

    let write_dest = dest_path.clone();
    tokio::task::spawn_blocking(move || atomic_write_bytes(&write_dest, content.as_bytes(), false))
        .await
        .map_err(|e| to_payload(CoreError::Storage(format!("export write join failed: {e}"))))?
        .map_err(to_payload)?;

    if state
        .db
        .transition_task_status_if(&task.id, TaskStatus::AwaitingReview, TaskStatus::Completed)
        .map_err(to_payload)?
    {
        let _ = TaskProgressEvent {
            task_id: task.id,
            status: TaskStatus::Completed,
            awaiting_review: false,
        }
        .emit(&app);
    }

    Ok(dest_path.to_string_lossy().into_owned())
}

/// Queues background subtitle file exports and/or soft/hard subtitle video synthesis jobs.
#[tauri::command]
#[specta::specta]
pub async fn queue_export_jobs(
    state: State<'_, AppState>,
    requests: Vec<QueueExportJobRequest>,
) -> Result<Vec<String>, CoreErrorPayload> {
    if requests.is_empty() {
        return Ok(Vec::new());
    }
    let settings = state.db.load_settings().map_err(to_payload)?;
    let mut jobs = Vec::with_capacity(requests.len());
    let mut job_ids = Vec::with_capacity(requests.len());
    let mut used_paths: HashSet<String> = HashSet::with_capacity(requests.len());
    let mut cached_system_fonts: Option<Vec<SystemFont>> = None;

    for req in requests {
        let task = load_task_or_err(&state.db, &req.task_id).map_err(to_payload)?;
        let job_id = uuid::Uuid::new_v4().to_string();
        let explicit_out = clean_opt_str(req.output_path);
        let is_explicit = explicit_out.is_some();

        let (raw_output_path, suffix_ext, kind) = match req.target {
            ExportTargetKind::SubtitleFile {
                format,
                style_template_id,
                style_override,
            } => {
                let ext = match format {
                    ExportFormat::Srt => "srt",
                    ExportFormat::Ass => "ass",
                };
                let style = resolve_style_template(
                    &state.db,
                    style_override,
                    style_template_id.as_deref(),
                    task.style_template_id.as_deref(),
                )
                .map_err(to_payload)?;
                let out = resolve_export_output_path(
                    &task,
                    explicit_out,
                    settings.default_export_dir.as_deref(),
                    &state.app_data_dir,
                    ext,
                )
                .map_err(to_payload)?;
                (out, ext, ExportJobKind::SubtitleFile { format, style })
            }
            ExportTargetKind::VideoSynthesis {
                mode,
                style_template_id,
                style_override,
            } => {
                let style = resolve_style_template(
                    &state.db,
                    style_override,
                    style_template_id.as_deref(),
                    task.style_template_id.as_deref(),
                )
                .map_err(to_payload)?;
                if cached_system_fonts.is_none() {
                    cached_system_fonts = detect_system_fonts_async().await.ok();
                }
                let fonts_dir = cached_system_fonts
                    .as_deref()
                    .and_then(|fonts| find_fonts_dir_in_list(fonts, &style));
                let suffix = match mode {
                    SynthesisMode::SoftSubMkv => "softsub.mkv",
                    SynthesisMode::SoftSubMp4 => "softsub.mp4",
                    SynthesisMode::HardSubMp4 => "hardsub.mp4",
                };
                let out = resolve_export_output_path(
                    &task,
                    explicit_out,
                    settings.default_export_dir.as_deref(),
                    &state.app_data_dir,
                    suffix,
                )
                .map_err(to_payload)?;
                (
                    out,
                    suffix,
                    ExportJobKind::VideoSynthesis {
                        mode,
                        style,
                        fonts_dir,
                    },
                )
            }
        };

        let output_path = allocate_unique_export_path(
            raw_output_path,
            is_explicit,
            suffix_ext,
            Path::new(&task.source_media_path),
            &mut used_paths,
        )
        .map_err(to_payload)?;

        job_ids.push(job_id.clone());
        jobs.push(ExportJob {
            job_id,
            task_id: req.task_id,
            output_path,
            kind,
        });
    }

    let _handles = state
        .scheduler
        .submit_export_jobs(jobs)
        .map_err(to_payload)?;
    Ok(job_ids)
}

pub(crate) fn resolve_export_output_path(
    task: &TaskRecord,
    explicit_output_path: Option<String>,
    default_export_dir: Option<&str>,
    app_data_dir: &Path,
    suffix_ext: &str,
) -> mini_sub_core::CoreResult<PathBuf> {
    let source_path = Path::new(&task.source_media_path);

    if let Some(raw_path) = explicit_output_path {
        let trimmed = raw_path.trim();
        if trimmed.is_empty() {
            return Err(CoreError::InvalidWorkflow(
                "export output_path cannot be empty".to_string(),
            ));
        }
        if trimmed.ends_with('/') || trimmed.ends_with('\\') {
            return Err(CoreError::InvalidWorkflow(format!(
                "export output_path '{trimmed}' must include a file name, not a trailing directory separator"
            )));
        }

        let candidate = PathBuf::from(trimmed);
        let has_valid_parent = candidate
            .parent()
            .is_some_and(|p| !p.as_os_str().is_empty());
        let has_valid_name = candidate
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| !n.trim().is_empty());
        if !has_valid_parent || !has_valid_name {
            return Err(CoreError::InvalidWorkflow(format!(
                "export output_path '{trimmed}' must include a non-empty parent directory and file name"
            )));
        }
        if candidate.is_dir() {
            return Err(CoreError::InvalidWorkflow(format!(
                "export output_path '{}' points to an existing directory",
                candidate.display()
            )));
        }
        if paths_refer_to_same_file(&candidate, source_path) {
            return Err(CoreError::InvalidWorkflow(format!(
                "export output_path '{}' must not overwrite the source media file",
                candidate.display()
            )));
        }
        return Ok(candidate);
    }

    let stem = source_path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("subtitles");

    let target_dir = default_export_dir
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            source_path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .map(Path::to_path_buf)
        })
        .unwrap_or_else(|| app_data_dir.join("exports"));

    let candidate = target_dir.join(format!("{stem}.{suffix_ext}"));
    if paths_refer_to_same_file(&candidate, source_path) {
        Ok(target_dir.join(format!("{stem}.output.{suffix_ext}")))
    } else {
        Ok(candidate)
    }
}

pub(crate) fn allocate_unique_export_path(
    candidate: PathBuf,
    is_explicit: bool,
    suffix_ext: &str,
    source_path: &Path,
    used_paths: &mut HashSet<String>,
) -> mini_sub_core::CoreResult<PathBuf> {
    let key = path_dedup_key(&candidate);
    if is_explicit {
        if !used_paths.insert(key) {
            return Err(CoreError::InvalidWorkflow(format!(
                "duplicate explicit export output_path '{}' in batch",
                candidate.display()
            )));
        }
        return Ok(candidate);
    }

    if used_paths.insert(key) {
        return Ok(candidate);
    }

    let parent = candidate.parent().unwrap_or_else(|| Path::new(""));
    let stem = source_path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("subtitles");

    let mut counter = 2usize;
    loop {
        let next = parent.join(format!("{stem}_{counter}.{suffix_ext}"));
        if !paths_refer_to_same_file(&next, source_path) && used_paths.insert(path_dedup_key(&next))
        {
            return Ok(next);
        }
        counter += 1;
    }
}

fn paths_refer_to_same_file(a: &Path, b: &Path) -> bool {
    if let (Ok(ca), Ok(cb)) = (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        if ca == cb {
            return true;
        }
    }
    path_dedup_key(a) == path_dedup_key(b)
}

fn path_dedup_key(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let stripped = if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        raw.into_owned()
    };

    let normalized_path = PathBuf::from(stripped);
    let mut prefix_str = String::new();
    let mut parts: Vec<String> = Vec::new();
    let mut has_root = false;

    for comp in normalized_path.components() {
        match comp {
            Component::Prefix(p) => {
                prefix_str = p.as_os_str().to_string_lossy().into_owned();
            }
            Component::RootDir => {
                has_root = true;
            }
            Component::CurDir => {}
            Component::ParentDir => {
                if let Some(last) = parts.last() {
                    if last != ".." {
                        parts.pop();
                        continue;
                    }
                }
                if !has_root {
                    parts.push("..".to_string());
                }
            }
            Component::Normal(s) => {
                parts.push(s.to_string_lossy().into_owned());
            }
        }
    }

    let mut out = String::new();
    if !prefix_str.is_empty() {
        out.push_str(&prefix_str);
    }
    if has_root {
        out.push('/');
    }
    out.push_str(&parts.join("/"));

    #[cfg(windows)]
    {
        out.to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mini_sub_core::{SubtitleCue, WorkflowPreset};

    fn cue(id: u32, start_ms: u64, end_ms: u64, target: Option<&str>) -> SubtitleCue {
        SubtitleCue {
            id,
            start_ms,
            end_ms,
            source_text: format!("source line {id}"),
            target_text: target.map(|t| t.to_string()),
            words: None,
        }
    }

    #[test]
    fn evaluate_proofread_quality_impl_matches_quality_rs_rules() {
        let doc = SubtitleDocument {
            cues: vec![
                // Overlaps the next cue and carries an LLM fence leak.
                cue(1, 0, 3_000, Some("```\n你好世界")),
                // Inverted timestamps.
                cue(2, 2_500, 2_000, Some("正常译文")),
                // Too short for the zh-CN profile (< 500ms).
                cue(3, 4_000, 4_100, Some("短暂")),
                // Clean cue that must not be flagged.
                cue(4, 6_000, 9_000, Some("这是一句完全正常的中文译文。")),
            ],
            language: Some("zh-CN".to_string()),
            has_word_timestamps: false,
        };

        let report = evaluate_proofread_quality_impl(&doc, "zh-CN");

        assert!(report
            .timeline_overlaps
            .iter()
            .any(|o| o.first_cue_id == 1 && o.second_cue_id == 2));
        assert!(report.inverted_cues.contains(&2));
        assert!(report
            .too_short_or_long_cues
            .iter()
            .any(|v| v.cue_id == 3 && v.duration_ms == 100));
        assert!(report.llm_artifact_leaks.iter().any(|l| l.cue_id == 1));
        assert!(!report.passed_hard_gates);
        // The clean cue is never reported by any rule.
        assert!(!report.inverted_cues.contains(&4));
        assert!(!report.too_short_or_long_cues.iter().any(|v| v.cue_id == 4));
        assert!(!report.llm_artifact_leaks.iter().any(|l| l.cue_id == 4));
        assert!(!report.script_mismatch_cues.contains(&4));
    }

    #[test]
    fn evaluate_proofread_quality_impl_is_read_only_and_stable() {
        let doc = SubtitleDocument {
            cues: vec![cue(1, 0, 2_000, Some("干净的一行字幕"))],
            language: Some("zh-CN".to_string()),
            has_word_timestamps: false,
        };
        let snapshot = doc.clone();

        let first = evaluate_proofread_quality_impl(&doc, "zh-CN");
        let second = evaluate_proofread_quality_impl(&doc, "zh-CN");

        assert_eq!(first, second, "evaluation must be deterministic");
        assert_eq!(doc, snapshot, "evaluation must never mutate the document");
        assert!(first.passed_hard_gates);
    }

    #[test]
    fn resolve_export_output_path_rejects_source_overwrite_directories_and_missing_parent() {
        let tmp = tempfile::tempdir().unwrap();
        let dir_path = tmp.path().join("exports");
        std::fs::create_dir_all(&dir_path).unwrap();

        let source_file = tmp.path().join("demo.mp4");
        std::fs::write(&source_file, b"video").unwrap();

        let preset = WorkflowPreset::builtin_presets()[0].clone();
        let task = TaskRecord::new_from_preset("t-1", source_file.to_string_lossy(), &preset);

        // Reject explicit path pointing to same file (even via relative/separator variants).
        let same_variant = tmp.path().join(".").join("demo.mp4");
        assert!(matches!(
            resolve_export_output_path(
                &task,
                Some(same_variant.to_string_lossy().into_owned()),
                None,
                tmp.path(),
                "hardsub.mp4"
            ),
            Err(CoreError::InvalidWorkflow(_))
        ));

        // Reject explicit path pointing to an existing directory or trailing slash.
        assert!(matches!(
            resolve_export_output_path(
                &task,
                Some(dir_path.to_string_lossy().into_owned()),
                None,
                tmp.path(),
                "srt"
            ),
            Err(CoreError::InvalidWorkflow(_))
        ));
        assert!(matches!(
            resolve_export_output_path(
                &task,
                Some(format!("{}/", dir_path.display())),
                None,
                tmp.path(),
                "srt"
            ),
            Err(CoreError::InvalidWorkflow(_))
        ));

        // Reject bare filename with empty parent dir.
        assert!(matches!(
            resolve_export_output_path(
                &task,
                Some("bare_output.srt".to_string()),
                None,
                tmp.path(),
                "srt"
            ),
            Err(CoreError::InvalidWorkflow(_))
        ));

        // Valid explicit output path succeeds.
        let valid_out = dir_path.join("custom.srt");
        assert_eq!(
            resolve_export_output_path(
                &task,
                Some(valid_out.to_string_lossy().into_owned()),
                None,
                tmp.path(),
                "srt"
            )
            .unwrap(),
            valid_out
        );
    }

    #[test]
    fn allocate_unique_export_path_deduplicates_auto_batch_collisions_and_rejects_duplicate_explicit(
    ) {
        let tmp = tempfile::tempdir().unwrap();
        let out_dir = tmp.path().join("exports");
        let src1 = tmp.path().join("a").join("clip.mp4");
        let src2 = tmp.path().join("b").join("clip.mp4");

        let mut used = HashSet::new();
        let p1 = allocate_unique_export_path(
            out_dir.join("clip.hardsub.mp4"),
            false,
            "hardsub.mp4",
            &src1,
            &mut used,
        )
        .unwrap();
        let p2 = allocate_unique_export_path(
            out_dir.join("clip.hardsub.mp4"),
            false,
            "hardsub.mp4",
            &src2,
            &mut used,
        )
        .unwrap();
        assert_eq!(p1, out_dir.join("clip.hardsub.mp4"));
        assert_eq!(p2, out_dir.join("clip_2.hardsub.mp4"));

        let explicit = out_dir.join("fixed.srt");
        allocate_unique_export_path(explicit.clone(), true, "srt", &src1, &mut used).unwrap();
        assert!(matches!(
            allocate_unique_export_path(explicit, true, "srt", &src2, &mut used),
            Err(CoreError::InvalidWorkflow(_))
        ));
    }
}
