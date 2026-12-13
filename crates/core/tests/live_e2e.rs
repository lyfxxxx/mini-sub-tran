use chrono::Utc;
use mini_sub_core::{
    aggregate_batch_cost, burn_hardsub, compute_actual_asr_step_cost, compute_actual_step_cost,
    compute_node_config_hash, currency_code, detect_available_encoders, evaluate_subtitle_quality,
    extract_audio, extract_frame, mux_softsub, probe_media, render_ass_frame_preview,
    resolve_default_cjk_font, resolve_system_ffmpeg, resolve_system_ffprobe, sanitize_secret_text,
    serialize_ass, serialize_srt, strip_markdown_fences, AppDatabase, AsrMode, AsrPricingMode,
    AsrProviderConfig, CancellationToken, ChatMessage, Currency, CurrencyAmount, EventSink,
    HardwareEncoder, InMemorySecretStore, LlmClient, LlmModelConfig, LlmProviderConfig,
    LocalAsrBackend, LocalAsrConfig, ModelPricing, NodeRunRecord, NodeStatus, PipelineEvent,
    PipelineNode, PipelineRunner, PriceState, SecretStore, StepCostSummary, SubtitleCue,
    SubtitleDocument, SubtitleQualityReport, SubtitleStyleTemplate, SynthesisMode, TaskCacheStore,
    TaskCostSummary, TaskRecord, TaskStatus, TokenUsage, WorkflowPreset, WorkflowSnapshot,
};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const REQUIRED_DIRECTIONS: [&str; 6] = ["en-zh", "ja-zh", "zh-en", "en-ja", "en-ko", "en-es"];
const MIN_TYPO_REPAIR_RATE: f64 = 0.80;
const MIN_GLOSSARY_HIT_RATE: f64 = 0.90;

#[derive(Debug, Clone, Deserialize)]
struct GoldenDataset {
    version: u32,
    cases: Vec<GoldenCase>,
}

#[derive(Debug, Clone, Deserialize)]
struct GoldenCase {
    id: String,
    description: String,
    source_language: String,
    target_language: String,
    global_context: String,
    required_glossary: Vec<String>,
    typo_checkpoints: Vec<TypoCheckpoint>,
    seed_cues: Vec<GoldenSeedCue>,
    reference_translations: Vec<GoldenRefTranslation>,
}

#[derive(Debug, Clone, Deserialize)]
struct TypoCheckpoint {
    raw_typo: String,
    expected_fix: String,
}

#[derive(Debug, Clone, Deserialize)]
struct GoldenSeedCue {
    id: u32,
    start_ms: u64,
    end_ms: u64,
    source_text: String,
}

#[derive(Debug, Clone, Deserialize)]
struct GoldenRefTranslation {
    id: u32,
    text: String,
}

impl GoldenCase {
    fn to_seed_document(&self) -> SubtitleDocument {
        SubtitleDocument {
            language: Some(self.source_language.clone()),
            has_word_timestamps: false,
            cues: self
                .seed_cues
                .iter()
                .map(|c| SubtitleCue {
                    id: c.id,
                    start_ms: c.start_ms,
                    end_ms: c.end_ms,
                    source_text: c.source_text.clone(),
                    target_text: None,
                    words: None,
                })
                .collect(),
        }
    }

    fn to_reference_document(&self) -> SubtitleDocument {
        let ref_by_id: HashMap<u32, &str> = self
            .reference_translations
            .iter()
            .map(|r| (r.id, r.text.as_str()))
            .collect();
        SubtitleDocument {
            language: Some(self.source_language.clone()),
            has_word_timestamps: false,
            cues: self
                .seed_cues
                .iter()
                .map(|c| SubtitleCue {
                    id: c.id,
                    start_ms: c.start_ms,
                    end_ms: c.end_ms,
                    source_text: c.source_text.clone(),
                    target_text: ref_by_id.get(&c.id).map(|t| (*t).to_string()),
                    words: None,
                })
                .collect(),
        }
    }
}

#[derive(Debug, Clone)]
enum LiveAsrOverride {
    Cloud {
        base_url: String,
        api_key: String,
        model: String,
    },
    LocalWhisper {
        bin_path: PathBuf,
        model_path: PathBuf,
    },
    SeedTranscript,
}

impl LiveAsrOverride {
    fn label(&self) -> &'static str {
        match self {
            Self::Cloud { .. } => "cloud_asr",
            Self::LocalWhisper { .. } => "local_whisper",
            Self::SeedTranscript => "seed_transcript",
        }
    }

    fn secret_key(&self) -> Option<&str> {
        match self {
            Self::Cloud { api_key, .. } if !api_key.trim().is_empty() => Some(api_key.as_str()),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
struct LiveEnvConfig {
    llm_base_url: String,
    llm_api_key: String,
    llm_model: String,
    llm_pricing: Option<ModelPricing>,
    proxy_url: Option<String>,
    eval_langs: Vec<String>,
    enable_llm_judge: bool,
    video_path: Option<PathBuf>,
    asr_override: LiveAsrOverride,
}

impl LiveEnvConfig {
    fn load() -> Self {
        let file_vars = read_env_file_map(&repo_root().join(".env.live.local"));
        Self::from_lookup(|name| {
            std::env::var(name)
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
                .or_else(|| {
                    file_vars
                        .get(name)
                        .cloned()
                        .filter(|v| !v.trim().is_empty())
                })
        })
    }

    fn from_lookup<F>(lookup: F) -> Self
    where
        F: Fn(&str) -> Option<String>,
    {
        let get_var = |name: &str| -> Option<String> {
            lookup(name)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };

        let llm_base_url = get_var("LIVE_LLM_BASE_URL").expect(
            "LIVE_LLM_BASE_URL is required (copy .env.live.example to .env.live.local or set env var)",
        );
        let llm_api_key = get_var("LIVE_LLM_API_KEY").expect(
            "LIVE_LLM_API_KEY is required (copy .env.live.example to .env.live.local or set env var)",
        );
        let llm_model = get_var("LIVE_LLM_MODEL").expect(
            "LIVE_LLM_MODEL is required (copy .env.live.example to .env.live.local or set env var)",
        );

        let price_in = parse_optional_env_price("LIVE_LLM_PRICE_IN", get_var("LIVE_LLM_PRICE_IN"));
        let price_cached = parse_optional_env_price(
            "LIVE_LLM_PRICE_CACHED_IN",
            get_var("LIVE_LLM_PRICE_CACHED_IN"),
        );
        let price_out =
            parse_optional_env_price("LIVE_LLM_PRICE_OUT", get_var("LIVE_LLM_PRICE_OUT"));
        let currency = match get_var("LIVE_LLM_CURRENCY")
            .unwrap_or_else(|| "usd".to_string())
            .to_ascii_lowercase()
            .as_str()
        {
            "usd" => Currency::Usd,
            "cny" => Currency::Cny,
            "eur" => Currency::Eur,
            "jpy" => Currency::Jpy,
            "gbp" => Currency::Gbp,
            "hkd" => Currency::Hkd,
            "twd" => Currency::Twd,
            "krw" => Currency::Krw,
            "cad" => Currency::Cad,
            "aud" => Currency::Aud,
            "sgd" => Currency::Sgd,
            other => {
                panic!("unsupported LIVE_LLM_CURRENCY='{other}' (expected a supported ISO code)")
            }
        };
        let llm_pricing = if price_in.is_some() || price_out.is_some() {
            Some(ModelPricing {
                input_per_million: price_in.unwrap_or(0.0),
                cached_input_per_million: price_cached,
                output_per_million: price_out.unwrap_or(0.0),
                currency,
            })
        } else {
            None
        };

        let eval_langs_raw =
            get_var("LIVE_EVAL_LANGS").unwrap_or_else(|| REQUIRED_DIRECTIONS.join(","));
        let mut seen_eval_langs = HashSet::new();
        let eval_langs: Vec<String> = eval_langs_raw
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .filter(|s| seen_eval_langs.insert((*s).to_string()))
            .map(ToString::to_string)
            .collect();
        assert!(
            !eval_langs.is_empty(),
            "LIVE_EVAL_LANGS must select at least one language direction"
        );

        let enable_llm_judge = matches!(
            get_var("LIVE_ENABLE_LLM_JUDGE")
                .unwrap_or_else(|| "0".to_string())
                .to_ascii_lowercase()
                .as_str(),
            "1" | "true" | "yes"
        );

        let video_path = get_var("LIVE_VIDEO_PATH").map(PathBuf::from);
        if let Some(ref vp) = video_path {
            assert!(
                vp.is_file(),
                "LIVE_VIDEO_PATH does not point to an existing file: {}",
                vp.display()
            );
        }

        let asr_override = match (
            get_var("LIVE_ASR_BASE_URL"),
            get_var("LIVE_ASR_API_KEY"),
            get_var("LIVE_ASR_MODEL"),
        ) {
            (Some(base_url), Some(api_key), Some(model)) => LiveAsrOverride::Cloud {
                base_url,
                api_key,
                model,
            },
            _ => match (get_var("LIVE_WHISPER_BIN"), get_var("LIVE_WHISPER_MODEL")) {
                (Some(bin), Some(model)) => {
                    let bin_path = PathBuf::from(bin);
                    let model_path = PathBuf::from(model);
                    assert!(
                        bin_path.is_file(),
                        "LIVE_WHISPER_BIN not found: {}",
                        bin_path.display()
                    );
                    assert!(
                        model_path.is_file(),
                        "LIVE_WHISPER_MODEL not found: {}",
                        model_path.display()
                    );
                    LiveAsrOverride::LocalWhisper {
                        bin_path,
                        model_path,
                    }
                }
                _ => {
                    let use_seed =
                        get_var("LIVE_USE_SEED_TRANSCRIPT").unwrap_or_else(|| "1".to_string());
                    assert!(
                        !matches!(use_seed.as_str(), "0" | "false" | "no"),
                        "LIVE_USE_SEED_TRANSCRIPT=0 requires either Cloud ASR (LIVE_ASR_*) or Local Whisper (LIVE_WHISPER_*) to be configured"
                    );
                    LiveAsrOverride::SeedTranscript
                }
            },
        };

        if matches!(
            asr_override,
            LiveAsrOverride::Cloud { .. } | LiveAsrOverride::LocalWhisper { .. }
        ) && video_path.is_none()
        {
            panic!(
                "LIVE_VIDEO_PATH is required when {} ASR is configured: the synthetic fallback video only contains a 440 Hz sine tone without speech",
                asr_override.label()
            );
        }

        Self {
            llm_base_url,
            llm_api_key,
            llm_model,
            llm_pricing,
            proxy_url: get_var("LIVE_PROXY_URL"),
            eval_langs,
            enable_llm_judge,
            video_path,
            asr_override,
        }
    }
}

#[derive(Debug, Clone)]
struct TypoRepairReport {
    fixed: usize,
    total: usize,
    rate: f64,
    details: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct JudgeScores {
    fidelity: f64,
    fluency: f64,
    conciseness: f64,
    terminology: f64,
    #[serde(default)]
    notes: Option<String>,
}

impl JudgeScores {
    fn validate(&self, label: &str) {
        for (dim, val) in [
            ("fidelity", self.fidelity),
            ("fluency", self.fluency),
            ("conciseness", self.conciseness),
            ("terminology", self.terminology),
        ] {
            assert!(
                val.is_finite() && (1.0..=5.0).contains(&val),
                "invalid Judge score {label}.{dim}={val} (expected 1.0..=5.0)"
            );
        }
    }

    fn mean(&self) -> f64 {
        (self.fidelity + self.fluency + self.conciseness + self.terminology) / 4.0
    }
}

#[derive(Debug, Clone, Deserialize)]
struct RawJudgePair {
    candidate_a: JudgeScores,
    candidate_b: JudgeScores,
}

#[derive(Debug, Clone)]
struct JudgeComparisonResult {
    single_pass_scores: JudgeScores,
    two_pass_scores: JudgeScores,
    single_pass_cost: StepCostSummary,
    two_pass_usage: TokenUsage,
    two_pass_cost: Option<StepCostSummary>,
    judge_usage: TokenUsage,
}

fn parse_optional_env_price(name: &str, raw: Option<String>) -> Option<f64> {
    let text = raw?;
    let parsed: f64 = text
        .parse()
        .unwrap_or_else(|err| panic!("invalid float for {name}='{text}': {err}"));
    assert!(
        parsed.is_finite() && parsed >= 0.0,
        "{name} must be a finite non-negative number, got '{text}'"
    );
    Some(parsed)
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

fn golden_dataset_path() -> PathBuf {
    repo_root()
        .join("assets")
        .join("eval")
        .join("golden_multilang.json")
}

fn load_golden_dataset() -> GoldenDataset {
    let path = golden_dataset_path();
    let raw = fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("failed to read golden dataset {}: {err}", path.display()));
    serde_json::from_str(&raw)
        .unwrap_or_else(|err| panic!("failed to parse golden dataset {}: {err}", path.display()))
}

fn strip_unquoted_inline_comment(raw_val: &str) -> &str {
    let trimmed_start = raw_val.trim_start();
    let mut in_quote: Option<char> = None;
    let mut just_closed_quote = false;
    let mut prev_was_ws = true;

    for (idx, ch) in trimmed_start.char_indices() {
        if let Some(q) = in_quote {
            if ch == q {
                in_quote = None;
                just_closed_quote = true;
                prev_was_ws = false;
            }
            continue;
        }

        if ch == '#' && (prev_was_ws || just_closed_quote) {
            return &trimmed_start[..idx];
        }
        if idx == 0 && (ch == '"' || ch == '\'') {
            in_quote = Some(ch);
            prev_was_ws = false;
        } else {
            prev_was_ws = ch.is_whitespace();
            if !ch.is_whitespace() {
                just_closed_quote = false;
            }
        }
    }

    trimmed_start
}

fn parse_env_lines(raw: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for raw_line in raw.lines() {
        let mut line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(after) = line.strip_prefix("export") {
            if after.starts_with(char::is_whitespace) {
                line = after.trim_start();
            }
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let key = k.trim();
        if key.is_empty() {
            continue;
        }
        let mut val = strip_unquoted_inline_comment(v).trim();
        if val.len() >= 2
            && ((val.starts_with('"') && val.ends_with('"'))
                || (val.starts_with('\'') && val.ends_with('\'')))
        {
            val = &val[1..val.len() - 1];
        }
        map.insert(key.to_string(), val.to_string());
    }
    map
}

fn read_env_file_map(path: &Path) -> HashMap<String, String> {
    match fs::read_to_string(path) {
        Ok(raw) => parse_env_lines(&raw),
        Err(_) => HashMap::new(),
    }
}

fn run_sync_tool(bin: &Path, args: &[&str]) -> std::process::Output {
    let mut cmd = Command::new(bin);
    cmd.stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.args(args)
        .output()
        .unwrap_or_else(|err| panic!("failed to run {}: {err}", bin.display()))
}

fn generate_synthetic_1080p_mp4(ffmpeg: &Path, dest: &Path) {
    let dest_str = dest.to_str().expect("utf8 destination path");
    let out = run_sync_tool(
        ffmpeg,
        &[
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=1920x1080:rate=24:duration=15",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=15",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-tune",
            "zerolatency",
            "-crf",
            "28",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-b:a",
            "96k",
            "-metadata:s:a:0",
            "language=eng",
            "-metadata:s:a:0",
            "title=English",
            dest_str,
        ],
    );
    assert!(
        out.status.success(),
        "synthetic 15s 1080p video generation failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn decode_bottom_quarter_rgb24(ffmpeg: &Path, image: &Path) -> Vec<u8> {
    let img_str = image.to_str().expect("utf8 image path");
    let out = run_sync_tool(
        ffmpeg,
        &[
            "-hide_banner",
            "-loglevel",
            "error",
            "-i",
            img_str,
            "-vf",
            "crop=iw:ih/4:0:ih*3/4",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "pipe:1",
        ],
    );
    assert!(
        out.status.success(),
        "ffmpeg bottom-25% RGB decode failed for {}: {}",
        image.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

fn crop_bottom_quarter_jpg(ffmpeg: &Path, src_jpg: &Path, dst_jpg: &Path) {
    let src_str = src_jpg.to_str().expect("utf8 source jpg path");
    let dst_str = dst_jpg.to_str().expect("utf8 cropped jpg path");
    let out = run_sync_tool(
        ffmpeg,
        &[
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-i",
            src_str,
            "-vf",
            "crop=iw:ih/4:0:ih*3/4",
            "-q:v",
            "2",
            "-update",
            "1",
            dst_str,
        ],
    );
    assert!(
        out.status.success(),
        "ffmpeg subtitle crop failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let bytes = fs::read(dst_jpg).expect("cropped preview should exist");
    assert!(
        bytes.starts_with(&[0xFF, 0xD8]),
        "preview_sub_crop.jpg must be valid JPEG"
    );
}

fn ffprobe_streams(ffprobe: &Path, media: &Path) -> Vec<Value> {
    let media_str = media.to_str().expect("utf8 media path");
    let out = run_sync_tool(
        ffprobe,
        &[
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_streams",
            media_str,
        ],
    );
    assert!(
        out.status.success(),
        "ffprobe streams query failed for {}: {}",
        media.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    let root: Value = serde_json::from_slice(&out.stdout).expect("valid ffprobe JSON");
    root["streams"]
        .as_array()
        .cloned()
        .expect("ffprobe streams array")
}

fn build_live_runner(
    cfg: &LiveEnvConfig,
    asr_override: &LiveAsrOverride,
    cache_dir: &Path,
    ffmpeg: &Path,
    ffprobe: &Path,
) -> (
    Arc<AppDatabase>,
    Arc<TaskCacheStore>,
    Arc<InMemorySecretStore>,
    PipelineRunner,
) {
    let db = Arc::new(AppDatabase::open_in_memory().unwrap());
    let cache = Arc::new(TaskCacheStore::new(cache_dir.to_path_buf()));
    let secrets = Arc::new(InMemorySecretStore::new());
    secrets.set_secret("llm:live", &cfg.llm_api_key).unwrap();

    let mut settings = db.load_settings().unwrap();
    settings.ffmpeg_path = Some(ffmpeg.to_string_lossy().into_owned());
    settings.ffprobe_path = Some(ffprobe.to_string_lossy().into_owned());
    settings.default_llm_provider_id = Some("live-llm".to_string());
    settings.default_llm_model_id = Some(cfg.llm_model.clone());
    settings.proxy_url = cfg.proxy_url.clone();

    match asr_override {
        LiveAsrOverride::Cloud {
            base_url,
            api_key,
            model,
        } => {
            secrets.set_secret("asr:live", api_key).unwrap();
            settings.active_asr_mode = AsrMode::Cloud;
            settings.active_cloud_asr_id = Some("live-asr".to_string());
            db.upsert_asr_provider(&AsrProviderConfig {
                id: "live-asr".to_string(),
                name: "Live Cloud ASR".to_string(),
                base_url: base_url.clone(),
                model: model.clone(),
                api_key_secret_ref: "asr:live".to_string(),
                max_file_size_bytes: 24 * 1024 * 1024,
                price_per_minute: None,
                currency: Currency::Usd,
                enabled: true,
            })
            .unwrap();
        }
        LiveAsrOverride::LocalWhisper {
            bin_path,
            model_path,
        } => {
            settings.active_asr_mode = AsrMode::Local;
            settings.local_asr = LocalAsrConfig {
                whisper_bin_path: Some(bin_path.to_string_lossy().into_owned()),
                cpu_whisper_bin_path: Some(bin_path.to_string_lossy().into_owned()),
                model_path: Some(model_path.to_string_lossy().into_owned()),
                model_name: model_path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("custom")
                    .to_string(),
                backend: LocalAsrBackend::Auto,
                threads: 4,
            };
        }
        LiveAsrOverride::SeedTranscript => {
            settings.active_asr_mode = AsrMode::Local;
        }
    }

    db.save_settings(&settings).unwrap();
    db.upsert_llm_provider(&LlmProviderConfig {
        id: "live-llm".to_string(),
        name: "Live LLM".to_string(),
        base_url: cfg.llm_base_url.clone(),
        api_key_secret_ref: "llm:live".to_string(),
        models: vec![LlmModelConfig {
            id: cfg.llm_model.clone(),
            display_name: cfg.llm_model.clone(),
            supports_thinking: false,
            pricing: cfg.llm_pricing.clone(),
            is_local_free: false,
        }],
        default_model_id: Some(cfg.llm_model.clone()),
        enabled: true,
    })
    .unwrap();

    let runner = PipelineRunner::new(
        Arc::clone(&db),
        Arc::clone(&cache),
        Arc::clone(&secrets) as Arc<dyn SecretStore>,
    );
    (db, cache, secrets, runner)
}

fn seed_asr_step_cache(
    db: &AppDatabase,
    cache: &TaskCacheStore,
    task: &TaskRecord,
    asr_node: &PipelineNode,
    seed_doc: &SubtitleDocument,
) {
    let asr_hash = compute_node_config_hash(
        asr_node,
        task.global_context.as_deref(),
        task.source_language.as_deref(),
        &task.target_language,
        task.selected_audio_track,
    );
    let asr_out_path = cache
        .write_step_doc(&task.id, &asr_node.id, seed_doc)
        .unwrap();
    let step_cost =
        compute_actual_asr_step_cost(&asr_node.id, &asr_node.name, 0, &AsrPricingMode::LocalFree);
    db.upsert_node_run(&NodeRunRecord {
        task_id: task.id.clone(),
        node_id: asr_node.id.clone(),
        node_name: asr_node.name.clone(),
        node_kind: asr_node.kind,
        status: NodeStatus::Completed,
        model_used: Some("seed-transcript".to_string()),
        backend_used: Some("seed_transcript".to_string()),
        config_hash: Some(asr_hash),
        duration_ms: 0,
        batches: 1,
        retries: 0,
        usage: None,
        cost_summary: Some(step_cost),
        input_cache_path: None,
        output_cache_path: Some(asr_out_path.to_string_lossy().into_owned()),
        log_summary: Some(format!("seeded cues={}", seed_doc.cues.len())),
        sanitized_error: None,
        gpu_fallback_to_cpu: false,
        asr_trace: None,
        started_at: None,
        updated_at: Utc::now().to_rfc3339(),
    })
    .unwrap();
}

fn evaluate_typo_repairs(
    doc: &SubtitleDocument,
    checkpoints: &[TypoCheckpoint],
) -> TypoRepairReport {
    let corpus_lower = doc
        .cues
        .iter()
        .map(|c| c.source_text.as_str())
        .collect::<Vec<_>>()
        .join("\n")
        .to_lowercase();

    let mut fixed = 0usize;
    let mut details = Vec::with_capacity(checkpoints.len());
    for cp in checkpoints {
        let fix_lower = cp.expected_fix.to_lowercase();
        let raw_lower = cp.raw_typo.to_lowercase();
        let ok = corpus_lower.contains(&fix_lower) && !corpus_lower.contains(&raw_lower);
        if ok {
            fixed += 1;
        }
        details.push(format!(
            "{} -> {} [{}]",
            cp.raw_typo,
            cp.expected_fix,
            if ok { "FIXED" } else { "MISSED" }
        ));
    }

    let total = checkpoints.len();
    let rate = if total == 0 {
        1.0
    } else {
        fixed as f64 / total as f64
    };
    TypoRepairReport {
        fixed,
        total,
        rate,
        details,
    }
}

fn collect_event_sink() -> (Arc<Mutex<Vec<String>>>, EventSink) {
    let logs = Arc::new(Mutex::new(Vec::<String>::new()));
    let logs_ref = Arc::clone(&logs);
    let sink: EventSink = Arc::new(move |ev| {
        let line = match &ev {
            PipelineEvent::NodeStarted {
                task_id,
                node_id,
                step_index,
            } => format!("NodeStarted task={task_id} step={step_index} node={node_id}"),
            PipelineEvent::NodeCompleted {
                task_id,
                node_id,
                record,
            } => format!(
                "NodeCompleted task={task_id} node={node_id} status={:?} duration_ms={} summary={}",
                record.status,
                record.duration_ms,
                record.log_summary.as_deref().unwrap_or("-")
            ),
            PipelineEvent::NodeFailed {
                task_id,
                node_id,
                error,
            } => format!("NodeFailed task={task_id} node={node_id} error={error}"),
            PipelineEvent::TaskStatusChanged { task_id, status } => {
                format!("TaskStatusChanged task={task_id} status={status:?}")
            }
            PipelineEvent::TaskAwaitingReview { task_id } => {
                format!("TaskAwaitingReview task={task_id}")
            }
            PipelineEvent::CostUpdated {
                task_id,
                cost_summary,
            } => format!(
                "CostUpdated task={task_id} stage={:?} prompt={} completion={}",
                cost_summary.stage,
                cost_summary.total_usage.prompt_tokens,
                cost_summary.total_usage.completion_tokens
            ),
            PipelineEvent::NodeProgress { .. }
            | PipelineEvent::ExportProgress { .. }
            | PipelineEvent::ExportCompleted { .. }
            | PipelineEvent::ExportFailed { .. } => return,
        };
        logs_ref.lock().unwrap().push(line);
    });
    (logs, sink)
}

fn parse_judge_pair_json(raw: &str) -> RawJudgePair {
    let cleaned = strip_markdown_fences(raw);
    if let Ok(parsed) = serde_json::from_str::<RawJudgePair>(cleaned) {
        return parsed;
    }
    if let (Some(start), Some(end)) = (cleaned.find('{'), cleaned.rfind('}')) {
        if start < end {
            let slice = &cleaned[start..=end];
            if let Ok(parsed) = serde_json::from_str::<RawJudgePair>(slice) {
                return parsed;
            }
        }
    }
    let err = serde_json::from_str::<RawJudgePair>(cleaned).unwrap_err();
    panic!("failed to parse LLM-as-a-Judge JSON ({err}): {cleaned}");
}

async fn run_llm_judge_comparison(
    client: &LlmClient,
    cfg: &LiveEnvConfig,
    proofread_source_doc: &SubtitleDocument,
    two_pass_doc: &SubtitleDocument,
    two_pass_run: Option<&NodeRunRecord>,
    global_context: Option<&str>,
    target_lang: &str,
) -> JudgeComparisonResult {
    let single_node = PipelineNode::default_translate().llm_config.unwrap();
    let (single_doc, single_tel) = client
        .execute_transform_node(
            proofread_source_doc,
            &single_node,
            global_context,
            target_lang,
            CancellationToken::new(),
            |_| {},
        )
        .await
        .expect("SinglePass comparison run should succeed");

    let single_cost = compute_actual_step_cost(
        "single_pass_compare",
        "SinglePass Compare",
        &single_tel.usage,
        cfg.llm_pricing.as_ref(),
        false,
    );

    let pairs_payload: Vec<Value> = proofread_source_doc
        .cues
        .iter()
        .zip(single_doc.cues.iter())
        .zip(two_pass_doc.cues.iter())
        .map(|((src, sp), tp)| {
            serde_json::json!({
                "id": src.id,
                "source": src.source_text,
                "candidate_a": sp.target_text.as_deref().unwrap_or(""),
                "candidate_b": tp.target_text.as_deref().unwrap_or(""),
            })
        })
        .collect();

    let judge_prompt = format!(
        "You are an expert subtitle localization evaluator.\n\
         Score candidate_a and candidate_b independently on a 1.0 to 5.0 scale across four dimensions:\n\
         - fidelity: accurate meaning vs source\n\
         - fluency: natural target-language phrasing for subtitles\n\
         - conciseness: tight subtitle readability without wordy filler\n\
         - terminology: consistent domain/glossary terms\n\
         Target language: {target_lang}\n\
         Global context/glossary: {}\n\
         Return ONLY valid JSON matching:\n\
         {{\"candidate_a\":{{\"fidelity\":4,\"fluency\":4,\"conciseness\":4,\"terminology\":4,\"notes\":\"...\"}},\"candidate_b\":{{\"fidelity\":5,\"fluency\":5,\"conciseness\":5,\"terminology\":5,\"notes\":\"...\"}}}}",
        global_context.unwrap_or("none")
    );

    let messages = vec![
        ChatMessage {
            role: "system".to_string(),
            content: judge_prompt,
        },
        ChatMessage {
            role: "user".to_string(),
            content: serde_json::json!({ "cues": pairs_payload }).to_string(),
        },
    ];

    let (raw_judge, judge_usage) = client
        .chat_json(messages, 0.1, false, CancellationToken::new())
        .await
        .expect("LLM-as-a-Judge call should succeed");
    let parsed = parse_judge_pair_json(&raw_judge);
    parsed.candidate_a.validate("single_pass");
    parsed.candidate_b.validate("two_pass_reflection");

    let two_pass_usage = two_pass_run
        .and_then(|r| r.usage.clone())
        .unwrap_or_default();
    let two_pass_cost = two_pass_run.and_then(|r| r.cost_summary.clone());

    JudgeComparisonResult {
        single_pass_scores: parsed.candidate_a,
        two_pass_scores: parsed.candidate_b,
        single_pass_cost: single_cost,
        two_pass_usage,
        two_pass_cost,
        judge_usage,
    }
}

fn format_cache_rate(usage: &TokenUsage) -> String {
    match usage.cached_tokens {
        Some(cached) if usage.prompt_tokens > 0 => {
            let pct = (cached as f64 / usage.prompt_tokens as f64) * 100.0;
            format!("{cached} ({pct:.1}%)")
        }
        Some(cached) => format!("{cached} (0.0%)"),
        None => "N/A".to_string(),
    }
}

fn format_cost_value(cost_summary: Option<&StepCostSummary>) -> String {
    let Some(summary) = cost_summary else {
        return "-".to_string();
    };
    match summary.price_state {
        PriceState::LocalFree => "LocalFree (0)".to_string(),
        PriceState::Unconfigured => "Unconfigured".to_string(),
        PriceState::Actual => {
            let cur = currency_code(summary.currency.unwrap_or(Currency::Usd));
            format!("{cur} {:.6}", summary.actual_cost.unwrap_or(0.0))
        }
        PriceState::EstimatedRange { min, max } => format!("Est {min:.6}..{max:.6}"),
    }
}

fn format_currency_totals(totals: &[CurrencyAmount], has_unconfigured_pricing: bool) -> String {
    if totals.is_empty() {
        if has_unconfigured_pricing {
            "Unconfigured pricing".to_string()
        } else {
            "LocalFree".to_string()
        }
    } else {
        totals
            .iter()
            .map(|c| {
                let tag = currency_code(c.currency);
                format!(
                    "{tag} {:.6} (cache savings {:.6})",
                    c.actual_spent, c.cache_savings
                )
            })
            .collect::<Vec<_>>()
            .join(", ")
    }
}

fn format_task_totals(cost: &TaskCostSummary) -> String {
    let cache_str = cost
        .overall_cache_hit_rate
        .map(|r| format!("{:.1}%", r * 100.0))
        .unwrap_or_else(|| "N/A".to_string());
    let currency_str =
        format_currency_totals(&cost.totals_by_currency, cost.has_unconfigured_pricing);

    format!(
        "prompt={}, completion={}, cached={}, reasoning={}, cache_hit_rate={}, spend=[{}]",
        cost.total_usage.prompt_tokens,
        cost.total_usage.completion_tokens,
        cost.total_usage
            .cached_tokens
            .map(|v| v.to_string())
            .unwrap_or_else(|| "N/A".to_string()),
        cost.total_usage
            .reasoning_tokens
            .map(|v| v.to_string())
            .unwrap_or_else(|| "N/A".to_string()),
        cache_str,
        currency_str
    )
}

fn append_node_runs_table(out: &mut String, runs: &[NodeRunRecord]) {
    let _ = writeln!(
        out,
        "| Node ID | Status | Duration (ms) | Batches | Retries | Prompt | Completion | Cached (Hit %) | Reasoning | Cost |"
    );
    let _ = writeln!(
        out,
        "| :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | :--- |"
    );
    for r in runs {
        let usage = r.usage.as_ref();
        let prompt = usage.map(|u| u.prompt_tokens).unwrap_or(0);
        let completion = usage.map(|u| u.completion_tokens).unwrap_or(0);
        let cached = usage
            .map(format_cache_rate)
            .unwrap_or_else(|| "-".to_string());
        let reasoning = usage
            .and_then(|u| u.reasoning_tokens)
            .map(|v| v.to_string())
            .unwrap_or_else(|| "N/A".to_string());
        let _ = writeln!(
            out,
            "| `{}` | `{:?}` | {} | {} | {} | {} | {} | {} | {} | {} |",
            r.node_id,
            r.status,
            r.duration_ms,
            r.batches,
            r.retries,
            prompt,
            completion,
            cached,
            reasoning,
            format_cost_value(r.cost_summary.as_ref())
        );
    }
}

fn append_judge_markdown(out: &mut String, j: &JudgeComparisonResult) {
    let sp = &j.single_pass_scores;
    let tp = &j.two_pass_scores;
    let _ = writeln!(
        out,
        "| Strategy | Fidelity | Fluency | Conciseness | Terminology | Mean | Prompt / Completion Tokens | Cost |"
    );
    let _ = writeln!(
        out,
        "| :--- | ---: | ---: | ---: | ---: | ---: | ---: | :--- |"
    );
    let sp_usage = j.single_pass_cost.usage.as_ref();
    let _ = writeln!(
        out,
        "| SinglePass | {:.2} | {:.2} | {:.2} | {:.2} | {:.2} | {} / {} | {} |",
        sp.fidelity,
        sp.fluency,
        sp.conciseness,
        sp.terminology,
        sp.mean(),
        sp_usage.map(|u| u.prompt_tokens).unwrap_or(0),
        sp_usage.map(|u| u.completion_tokens).unwrap_or(0),
        format_cost_value(Some(&j.single_pass_cost))
    );
    let _ = writeln!(
        out,
        "| TwoPassReflection | {:.2} | {:.2} | {:.2} | {:.2} | {:.2} | {} / {} | {} |",
        tp.fidelity,
        tp.fluency,
        tp.conciseness,
        tp.terminology,
        tp.mean(),
        j.two_pass_usage.prompt_tokens,
        j.two_pass_usage.completion_tokens,
        format_cost_value(j.two_pass_cost.as_ref())
    );
    let sp_notes = sp.notes.as_deref().map(str::trim).unwrap_or("");
    let tp_notes = tp.notes.as_deref().map(str::trim).unwrap_or("");
    if !sp_notes.is_empty() || !tp_notes.is_empty() {
        let _ = writeln!(
            out,
            "- Judge Notes: SinglePass=`{sp_notes}` | TwoPassReflection=`{tp_notes}`"
        );
    }
    let _ = writeln!(
        out,
        "- Judge Overhead Tokens: prompt={}, completion={}",
        j.judge_usage.prompt_tokens, j.judge_usage.completion_tokens
    );
}

fn assert_no_secrets_leaked(text: &str, cfg: &LiveEnvConfig, context_label: &str) {
    for (env_name, raw_opt) in [
        ("LIVE_LLM_API_KEY", Some(cfg.llm_api_key.as_str())),
        ("LIVE_ASR_API_KEY", cfg.asr_override.secret_key()),
    ] {
        if let Some(raw_key) = raw_opt {
            let key = raw_key.trim();
            if key.len() >= 8 {
                assert!(
                    !text.contains(key),
                    "SECURITY FAILURE: raw {env_name} leaked in {context_label}"
                );
            }
        }
    }
}

fn assert_quality_gates_pass(
    label: &str,
    quality: &SubtitleQualityReport,
    typo_report: Option<&TypoRepairReport>,
    expect_glossary: bool,
) {
    assert!(
        quality.passed_hard_gates,
        "[{label}] subtitle quality hard gates failed: {quality:?}"
    );
    assert!(
        quality.timeline_overlaps.is_empty(),
        "[{label}] unexpected timeline overlaps: {:?}",
        quality.timeline_overlaps
    );
    assert!(
        quality.inverted_cues.is_empty(),
        "[{label}] unexpected inverted cues: {:?}",
        quality.inverted_cues
    );
    assert!(
        quality.llm_artifact_leaks.is_empty(),
        "[{label}] LLM artifact leaks detected: {:?}",
        quality.llm_artifact_leaks
    );
    assert!(
        quality.script_mismatch_cues.is_empty(),
        "[{label}] target script mismatch cues: {:?}",
        quality.script_mismatch_cues
    );
    if expect_glossary {
        let glossary_rate = quality.glossary_hit_rate.unwrap_or(1.0);
        assert!(
            glossary_rate >= MIN_GLOSSARY_HIT_RATE,
            "[{label}] glossary hit rate {glossary_rate:.2} < {MIN_GLOSSARY_HIT_RATE}"
        );
    }
    if let Some(tr) = typo_report {
        assert!(
            tr.rate >= MIN_TYPO_REPAIR_RATE,
            "[{label}] ASR typo repair rate {:.2} ({}/{}) < {MIN_TYPO_REPAIR_RATE}: {:?}",
            tr.rate,
            tr.fixed,
            tr.total,
            tr.details
        );
    }
}

#[test]
fn golden_multilang_dataset_matches_schema_and_covers_six_directions() {
    let dataset = load_golden_dataset();
    assert_eq!(dataset.version, 1, "golden dataset version must be 1");
    assert_eq!(
        dataset.cases.len(),
        REQUIRED_DIRECTIONS.len(),
        "expected exactly {} golden directions",
        REQUIRED_DIRECTIONS.len()
    );

    let mut seen_ids = HashSet::new();
    for case in &dataset.cases {
        assert!(
            seen_ids.insert(case.id.as_str()),
            "duplicate golden case id: {}",
            case.id
        );
        assert!(
            (5..=8).contains(&case.seed_cues.len()),
            "[{}] expected 5..=8 seed_cues, got {}",
            case.id,
            case.seed_cues.len()
        );
        assert!(!case.description.trim().is_empty());
        assert!(!case.global_context.trim().is_empty());
        assert!(!case.required_glossary.is_empty());
        assert!(!case.typo_checkpoints.is_empty());
        assert_eq!(case.reference_translations.len(), case.seed_cues.len());

        let seed_corpus_lower = case
            .seed_cues
            .iter()
            .map(|c| c.source_text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
            .to_lowercase();
        for cp in &case.typo_checkpoints {
            assert!(
                seed_corpus_lower.contains(&cp.raw_typo.to_lowercase()),
                "[{}] raw_typo '{}' missing from seed_cues",
                case.id,
                cp.raw_typo
            );
            assert!(!cp.expected_fix.trim().is_empty());
        }

        let mut prev_end = 0u64;
        for (idx, cue) in case.seed_cues.iter().enumerate() {
            let expected_id = (idx + 1) as u32;
            assert_eq!(cue.id, expected_id, "[{}] cue id mismatch", case.id);
            assert_eq!(
                case.reference_translations[idx].id, expected_id,
                "[{}] reference_translation id mismatch",
                case.id
            );
            assert!(cue.start_ms < cue.end_ms, "[{}] inverted cue", case.id);
            assert!(
                cue.start_ms >= prev_end,
                "[{}] overlapping cue {}",
                case.id,
                cue.id
            );
            prev_end = cue.end_ms;
        }

        let ref_doc = case.to_reference_document();
        let quality = evaluate_subtitle_quality(
            &ref_doc,
            &case.target_language,
            &case.required_glossary,
            None,
        );
        assert_quality_gates_pass(&case.id, &quality, None, true);
        assert_eq!(
            quality.glossary_hit_rate,
            Some(1.0),
            "[{}] reference translations must hit 100% glossary",
            case.id
        );
        assert!(
            quality.line_length_violations.is_empty(),
            "[{}] reference line length violations: {:?}",
            case.id,
            quality.line_length_violations
        );
        assert!(
            quality.cps_violations.is_empty(),
            "[{}] reference CPS violations: {:?}",
            case.id,
            quality.cps_violations
        );
    }

    for required in REQUIRED_DIRECTIONS {
        assert!(
            seen_ids.contains(required),
            "missing required direction '{required}' in golden_multilang.json"
        );
    }
}

#[test]
fn env_file_parser_strips_inline_comments_and_preserves_quoted_hashes() {
    let raw = "\
# Leading comment
LIVE_ENABLE_LLM_JUDGE=1 # judge
LIVE_LLM_MODEL=\"gpt-4o-mini\" # fast
LIVE_LLM_BASE_URL='https://api.example.com/v1'#tight comment
export   LIVE_LLM_API_KEY=\"sk-hash#inside-quotes\" # trailing comment
LIVE_SINGLE_HASH='value#kept' # trailing
LIVE_EMPTY_WITH_COMMENT=# empty
LIVE_VIDEO_PATH=\"C:\\Users\\demo\\clip.mp4\" # windows path
";
    let parsed = parse_env_lines(raw);
    assert_eq!(
        parsed.get("LIVE_ENABLE_LLM_JUDGE").map(String::as_str),
        Some("1")
    );
    assert_eq!(
        parsed.get("LIVE_LLM_MODEL").map(String::as_str),
        Some("gpt-4o-mini")
    );
    assert_eq!(
        parsed.get("LIVE_LLM_BASE_URL").map(String::as_str),
        Some("https://api.example.com/v1")
    );
    assert_eq!(
        parsed.get("LIVE_LLM_API_KEY").map(String::as_str),
        Some("sk-hash#inside-quotes")
    );
    assert_eq!(
        parsed.get("LIVE_SINGLE_HASH").map(String::as_str),
        Some("value#kept")
    );
    assert_eq!(
        parsed.get("LIVE_EMPTY_WITH_COMMENT").map(String::as_str),
        Some("")
    );
    assert_eq!(
        parsed.get("LIVE_VIDEO_PATH").map(String::as_str),
        Some("C:\\Users\\demo\\clip.mp4")
    );
}

#[test]
fn judge_json_parser_handles_fences_null_notes_and_surrounding_prose() {
    let null_notes_raw = "```json\n{\"candidate_a\":{\"fidelity\":4,\"fluency\":4,\"conciseness\":4,\"terminology\":5,\"notes\":null},\"candidate_b\":{\"fidelity\":5,\"fluency\":5,\"conciseness\":4,\"terminology\":5}}\n```";
    let parsed_a = parse_judge_pair_json(null_notes_raw);
    assert_eq!(parsed_a.candidate_a.notes, None);
    assert_eq!(parsed_a.candidate_b.notes, None);
    parsed_a.candidate_a.validate("a");
    parsed_a.candidate_b.validate("b");

    let prose_wrapped_raw = "Here is the evaluation:\n{\"candidate_a\":{\"fidelity\":3.5,\"fluency\":4,\"conciseness\":4,\"terminology\":4,\"notes\":\"ok\"},\"candidate_b\":{\"fidelity\":5,\"fluency\":5,\"conciseness\":5,\"terminology\":5,\"notes\":\"great\"}}\nDone.";
    let parsed_b = parse_judge_pair_json(prose_wrapped_raw);
    assert_eq!(parsed_b.candidate_a.notes.as_deref(), Some("ok"));
    assert_eq!(parsed_b.candidate_b.notes.as_deref(), Some("great"));
}

fn panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(s) = payload.downcast_ref::<String>() {
        return s.clone();
    }
    if let Some(s) = payload.downcast_ref::<&str>() {
        return (*s).to_string();
    }
    String::new()
}

#[test]
fn live_env_config_deduplicates_eval_langs_preserving_order() {
    let vars: HashMap<&str, String> = HashMap::from([
        (
            "LIVE_LLM_BASE_URL",
            "https://api.example.com/v1".to_string(),
        ),
        ("LIVE_LLM_API_KEY", "sk-test-key-12345".to_string()),
        ("LIVE_LLM_MODEL", "gpt-4o-mini".to_string()),
        (
            "LIVE_EVAL_LANGS",
            " en-zh , ja-zh , en-zh , zh-en , ja-zh , , en-es ".to_string(),
        ),
    ]);
    let cfg = LiveEnvConfig::from_lookup(|name| vars.get(name).cloned());
    assert_eq!(cfg.eval_langs, vec!["en-zh", "ja-zh", "zh-en", "en-es"]);
}

#[test]
fn live_env_config_requires_live_video_path_for_cloud_and_local_asr() {
    let tmp = tempfile::tempdir().expect("create temp dir");
    let fake_video = tmp.path().join("sample.mp4");
    let fake_whisper = tmp.path().join("whisper-cli");
    let fake_model = tmp.path().join("ggml-base-q5_1.bin");
    fs::write(&fake_video, b"video").unwrap();
    fs::write(&fake_whisper, b"bin").unwrap();
    fs::write(&fake_model, b"model").unwrap();

    let cloud_without_video: HashMap<&str, String> = HashMap::from([
        (
            "LIVE_LLM_BASE_URL",
            "https://api.example.com/v1".to_string(),
        ),
        ("LIVE_LLM_API_KEY", "sk-test-key-12345".to_string()),
        ("LIVE_LLM_MODEL", "gpt-4o-mini".to_string()),
        (
            "LIVE_ASR_BASE_URL",
            "https://asr.example.com/v1".to_string(),
        ),
        ("LIVE_ASR_API_KEY", "sk-asr-key-12345".to_string()),
        ("LIVE_ASR_MODEL", "whisper-1".to_string()),
    ]);
    let err_cloud = std::panic::catch_unwind(|| {
        LiveEnvConfig::from_lookup(|name| cloud_without_video.get(name).cloned())
    })
    .expect_err("cloud ASR without LIVE_VIDEO_PATH must fail fast");
    let msg_cloud = panic_message(err_cloud);
    assert!(
        msg_cloud.contains("LIVE_VIDEO_PATH") && msg_cloud.contains("440 Hz"),
        "unexpected panic message for cloud ASR: {msg_cloud}"
    );

    let local_without_video: HashMap<&str, String> = HashMap::from([
        (
            "LIVE_LLM_BASE_URL",
            "https://api.example.com/v1".to_string(),
        ),
        ("LIVE_LLM_API_KEY", "sk-test-key-12345".to_string()),
        ("LIVE_LLM_MODEL", "gpt-4o-mini".to_string()),
        (
            "LIVE_WHISPER_BIN",
            fake_whisper.to_string_lossy().into_owned(),
        ),
        (
            "LIVE_WHISPER_MODEL",
            fake_model.to_string_lossy().into_owned(),
        ),
    ]);
    let err_local = std::panic::catch_unwind(|| {
        LiveEnvConfig::from_lookup(|name| local_without_video.get(name).cloned())
    })
    .expect_err("local whisper without LIVE_VIDEO_PATH must fail fast");
    let msg_local = panic_message(err_local);
    assert!(
        msg_local.contains("LIVE_VIDEO_PATH") && msg_local.contains("440 Hz"),
        "unexpected panic message for local whisper: {msg_local}"
    );

    let mut cloud_with_video = cloud_without_video;
    cloud_with_video.insert("LIVE_VIDEO_PATH", fake_video.to_string_lossy().into_owned());
    let ok_cloud = LiveEnvConfig::from_lookup(|name| cloud_with_video.get(name).cloned());
    assert_eq!(ok_cloud.asr_override.label(), "cloud_asr");
    assert_eq!(ok_cloud.video_path.as_deref(), Some(fake_video.as_path()));

    let mut local_with_video = local_without_video;
    local_with_video.insert("LIVE_VIDEO_PATH", fake_video.to_string_lossy().into_owned());
    let ok_local = LiveEnvConfig::from_lookup(|name| local_with_video.get(name).cloned());
    assert_eq!(ok_local.asr_override.label(), "local_whisper");
    assert_eq!(ok_local.video_path.as_deref(), Some(fake_video.as_path()));
}

#[test]
fn assert_no_secrets_leaked_ignores_short_dummy_keys_and_catches_real_keys() {
    let base_cfg = LiveEnvConfig {
        llm_base_url: "http://127.0.0.1:11434/v1".to_string(),
        llm_api_key: "none".to_string(),
        llm_model: "qwen2.5".to_string(),
        llm_pricing: None,
        proxy_url: None,
        eval_langs: vec!["en-zh".to_string()],
        enable_llm_judge: false,
        video_path: None,
        asr_override: LiveAsrOverride::Cloud {
            base_url: "http://127.0.0.1:9000/v1".to_string(),
            api_key: "123".to_string(),
            model: "whisper-1".to_string(),
        },
    };
    assert_no_secrets_leaked(
        "Summary: none of the 123 cues failed with ollama placeholder",
        &base_cfg,
        "dummy key prose",
    );

    let mut real_llm_cfg = base_cfg.clone();
    real_llm_cfg.llm_api_key = "sk-live-secret-987654".to_string();
    let llm_leak_err = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        assert_no_secrets_leaked(
            "error header Authorization: Bearer sk-live-secret-987654",
            &real_llm_cfg,
            "llm leak check",
        );
    }))
    .expect_err("real LLM API key >= 8 chars must trigger leak failure");
    assert!(panic_message(llm_leak_err).contains("LIVE_LLM_API_KEY"));

    let mut real_asr_cfg = base_cfg;
    real_asr_cfg.asr_override = LiveAsrOverride::Cloud {
        base_url: "https://asr.example.com/v1".to_string(),
        api_key: "asr-secret-token-888".to_string(),
        model: "whisper-1".to_string(),
    };
    let asr_leak_err = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        assert_no_secrets_leaked(
            "debug: asr-secret-token-888",
            &real_asr_cfg,
            "asr leak check",
        );
    }))
    .expect_err("real ASR API key >= 8 chars must trigger leak failure");
    assert!(panic_message(asr_leak_err).contains("LIVE_ASR_API_KEY"));
}

#[tokio::test]
#[ignore = "Live E2E: requires real LLM API credentials in .env.live.local or env vars"]
async fn live_e2e_real_llm_and_local_ffmpeg_full_pipeline() {
    let cfg = LiveEnvConfig::load();
    let ffmpeg = resolve_system_ffmpeg().expect("local ffmpeg is required");
    let ffprobe = resolve_system_ffprobe().expect("local ffprobe is required");
    let dataset = load_golden_dataset();
    let en_zh_case = dataset
        .cases
        .iter()
        .find(|c| c.id == "en-zh")
        .expect("en-zh case must exist in golden_multilang.json");

    let timestamp = Utc::now().format("%Y%m%d-%H%M%S").to_string();
    let artifacts_dir = repo_root()
        .join("target")
        .join("live-e2e-artifacts")
        .join(&timestamp);
    fs::create_dir_all(&artifacts_dir).expect("create live e2e artifacts dir");

    let temp_work = tempfile::tempdir().expect("create temp workspace");
    let video_path = match &cfg.video_path {
        Some(path) => path.clone(),
        None => {
            let synthetic = temp_work.path().join("synthetic_15s_1080p.mp4");
            generate_synthetic_1080p_mp4(&ffmpeg, &synthetic);
            synthetic
        }
    };
    let source_probe = probe_media(&ffprobe, &video_path)
        .await
        .expect("source media probe should succeed");

    // 1. Direct LLM connectivity test (non-thinking)
    let llm_client = LlmClient::new(
        cfg.llm_base_url.clone(),
        cfg.llm_api_key.clone(),
        cfg.llm_model.clone(),
        false,
        cfg.proxy_url.clone(),
    )
    .expect("construct LlmClient");
    llm_client
        .test_connectivity(CancellationToken::new())
        .await
        .expect("real LLM connectivity check must pass");

    // 2. Build PipelineRunner + task from `preset-reflection` (thinking_enabled = false on all nodes)
    let (db, cache, _secrets, runner) = build_live_runner(
        &cfg,
        &cfg.asr_override,
        &temp_work.path().join("cache"),
        &ffmpeg,
        &ffprobe,
    );

    let reflection_preset = WorkflowPreset::builtin_presets()[2].clone();
    assert!(
        reflection_preset
            .nodes
            .iter()
            .filter_map(|n| n.llm_config())
            .all(|c| !c.thinking_enabled),
        "all preset LLM nodes must default to thinking_enabled=false"
    );

    let task_id = format!("live-e2e-{timestamp}");
    let mut task = TaskRecord::new_from_preset(
        &task_id,
        video_path.to_string_lossy().into_owned(),
        &reflection_preset,
    );
    task.media_probe = Some(source_probe.clone());
    task.target_language = en_zh_case.target_language.clone();

    let is_seeded = matches!(cfg.asr_override, LiveAsrOverride::SeedTranscript);
    if is_seeded {
        task.source_language = Some(en_zh_case.source_language.clone());
        task.global_context = Some(en_zh_case.global_context.clone());
    }
    db.create_task(&task).unwrap();

    if is_seeded {
        // Still exercise real `extract_audio` on the 15s test video via local FFmpeg!
        let wav_path = cache.task_dir(&task_id).join("audio.wav");
        let extract_started = std::time::Instant::now();
        extract_audio(
            &ffmpeg,
            &video_path,
            0,
            &wav_path,
            CancellationToken::new(),
            |_| {},
        )
        .await
        .expect("extract_audio on synthetic/live video should succeed");
        let extract_ms = extract_started.elapsed().as_millis() as u64;
        let wav_probe = probe_media(&ffprobe, &wav_path)
            .await
            .expect("extracted WAV probe should succeed");
        assert_eq!(wav_probe.audio_tracks[0].sample_rate, 16_000);
        assert_eq!(wav_probe.audio_tracks[0].channels, 1);

        let extract_node = &task.workflow_snapshot.nodes[0];
        let extract_hash = compute_node_config_hash(
            extract_node,
            task.global_context.as_deref(),
            task.source_language.as_deref(),
            &task.target_language,
            task.selected_audio_track,
        );
        db.upsert_node_run(&NodeRunRecord {
            task_id: task_id.clone(),
            node_id: extract_node.id.clone(),
            node_name: extract_node.name.clone(),
            node_kind: extract_node.kind,
            status: NodeStatus::Completed,
            model_used: None,
            backend_used: Some("ffmpeg".to_string()),
            config_hash: Some(extract_hash),
            duration_ms: extract_ms,
            batches: 1,
            retries: 0,
            usage: None,
            cost_summary: Some(compute_actual_asr_step_cost(
                &extract_node.id,
                &extract_node.name,
                0,
                &AsrPricingMode::LocalFree,
            )),
            input_cache_path: Some(task.source_media_path.clone()),
            output_cache_path: Some(wav_path.to_string_lossy().into_owned()),
            log_summary: Some("track=0".to_string()),
            sanitized_error: None,
            gpu_fallback_to_cpu: false,
            asr_trace: None,
            started_at: None,
            updated_at: Utc::now().to_rfc3339(),
        })
        .unwrap();

        let asr_node = &task.workflow_snapshot.nodes[1];
        seed_asr_step_cache(&db, &cache, &task, asr_node, &en_zh_case.to_seed_document());
    }

    let (logs_1, sink_1) = collect_event_sink();
    runner
        .run_task(&task_id, None, false, CancellationToken::new(), sink_1)
        .await
        .expect("full live pipeline run should succeed");

    let after_1 = db.get_task(&task_id).unwrap().unwrap();
    assert_eq!(after_1.status, TaskStatus::AwaitingReview);
    let runs_1 = db.list_node_runs(&task_id).unwrap();
    assert_eq!(runs_1.len(), 5);
    assert_eq!(runs_1[3].node_id, "proofread_source");
    assert_eq!(runs_1[3].status, NodeStatus::Completed);
    assert_eq!(runs_1[4].node_id, "reflection_translate");
    assert_eq!(runs_1[4].status, NodeStatus::Completed);

    let doc_after_1 = cache.read_proofread(&task_id).unwrap().unwrap();
    let expected_glossary = if is_seeded {
        en_zh_case.required_glossary.as_slice()
    } else {
        &[]
    };
    let quality_1 = evaluate_subtitle_quality(&doc_after_1, "zh-CN", expected_glossary, None);
    let typo_report =
        is_seeded.then(|| evaluate_typo_repairs(&doc_after_1, &en_zh_case.typo_checkpoints));
    assert_quality_gates_pass("en-zh", &quality_1, typo_report.as_ref(), is_seeded);

    let cost_1 = after_1
        .cost_summary
        .clone()
        .expect("final TaskCostSummary should be present");
    assert!(
        cost_1.total_usage.prompt_tokens > 0 && cost_1.total_usage.completion_tokens > 0,
        "expected non-zero real LLM token usage: {:?}",
        cost_1.total_usage
    );

    // 3. Optional LLM-as-a-Judge comparing SinglePass vs TwoPassReflection
    let judge_result = if cfg.enable_llm_judge {
        let proofread_source_doc = cache
            .read_step_doc(&task_id, "proofread_source")
            .unwrap()
            .unwrap();
        Some(
            run_llm_judge_comparison(
                &llm_client,
                &cfg,
                &proofread_source_doc,
                &doc_after_1,
                Some(&runs_1[4]),
                task.global_context.as_deref(),
                "zh-CN",
            )
            .await,
        )
    } else {
        None
    };

    // 4. Cascade rerun test: modify translate prompt template -> upstream steps hit cache!
    let mut updated_snap = after_1.workflow_snapshot.clone();
    updated_snap.nodes[4]
        .llm_config_mut()
        .unwrap()
        .prompt_template
        .push_str(" Keep punctuation clean and concise.");
    db.update_task_snapshot(&task_id, &updated_snap).unwrap();

    assert_eq!(
        runner.check_run_preflight(&task_id, None, true).unwrap(),
        Some(4),
        "editing node 4 prompt must invalidate starting at index 4"
    );

    let upstream_before: Vec<(String, String, u64)> = runs_1[..4]
        .iter()
        .map(|r| (r.node_id.clone(), r.updated_at.clone(), r.duration_ms))
        .collect();
    tokio::time::sleep(std::time::Duration::from_millis(25)).await;

    let (logs_2, sink_2) = collect_event_sink();
    runner
        .run_task(&task_id, None, true, CancellationToken::new(), sink_2)
        .await
        .expect("cascade rerun from reflection_translate should succeed");

    let rerun_started_nodes: Vec<String> = logs_2
        .lock()
        .unwrap()
        .iter()
        .filter(|line| line.starts_with("NodeStarted "))
        .filter_map(|line| {
            line.split_whitespace()
                .find_map(|tok| tok.strip_prefix("node="))
                .map(ToString::to_string)
        })
        .collect();
    assert_eq!(
        rerun_started_nodes,
        vec!["reflection_translate".to_string()],
        "upstream extract_audio/asr/smart_split/proofread_source must be skipped via cache"
    );

    let runs_2 = db.list_node_runs(&task_id).unwrap();
    for (idx, (expected_id, expected_ts, expected_dur)) in upstream_before.iter().enumerate() {
        assert_eq!(&runs_2[idx].node_id, expected_id);
        assert_eq!(
            &runs_2[idx].updated_at, expected_ts,
            "upstream node {expected_id} updated_at changed unexpectedly on cascade rerun"
        );
        assert_eq!(
            runs_2[idx].duration_ms, *expected_dur,
            "upstream node {expected_id} duration_ms changed unexpectedly on cascade rerun"
        );
    }

    let final_doc = cache.read_proofread(&task_id).unwrap().unwrap();
    let final_quality = evaluate_subtitle_quality(&final_doc, "zh-CN", expected_glossary, None);
    let final_typo_report =
        is_seeded.then(|| evaluate_typo_repairs(&final_doc, &en_zh_case.typo_checkpoints));
    assert_quality_gates_pass(
        "en-zh-after-rerun",
        &final_quality,
        final_typo_report.as_ref(),
        is_seeded,
    );

    // 5. Export SRT/ASS, render frame previews, check bottom-25% diff, crop subtitle box, mux softsub, burn hardsub
    let detected_font = resolve_default_cjk_font();
    let mut style = SubtitleStyleTemplate::builtin_templates()[0].clone();
    let fonts_dir = detected_font.as_ref().and_then(|f| {
        style.primary.font_name = f.family.clone();
        style.secondary.font_name = f.family.clone();
        f.path.parent().map(Path::to_path_buf)
    });
    let preferred_encoders = detect_available_encoders(&ffmpeg).await;

    let (play_res_x, play_res_y) = if source_probe.width > 0 && source_probe.height > 0 {
        (source_probe.width, source_probe.height)
    } else {
        (1920, 1080)
    };
    let srt_path = artifacts_dir.join("output.srt");
    let ass_path = artifacts_dir.join("output.ass");
    fs::write(&srt_path, serialize_srt(&final_doc, style.bilingual_order)).unwrap();
    fs::write(
        &ass_path,
        serialize_ass(&final_doc, &style, play_res_x, play_res_y),
    )
    .unwrap();

    let preview_ts_ms = final_doc
        .cues
        .iter()
        .map(|c| c.start_ms.saturating_add(c.end_ms) / 2)
        .find(|&mid| mid > 100 && mid + 100 < source_probe.duration_ms)
        .unwrap_or(source_probe.duration_ms / 2);

    let preview_raw_jpg = artifacts_dir.join("preview_raw.jpg");
    let preview_libass_jpg = artifacts_dir.join("preview_libass.jpg");
    let preview_sub_crop_jpg = artifacts_dir.join("preview_sub_crop.jpg");

    extract_frame(&ffmpeg, &video_path, preview_ts_ms, &preview_raw_jpg, 1280)
        .await
        .expect("extract_frame for preview_raw.jpg should succeed");
    render_ass_frame_preview(
        &ffmpeg,
        &video_path,
        preview_ts_ms,
        &ass_path,
        fonts_dir.as_deref(),
        &preview_libass_jpg,
        1280,
    )
    .await
    .expect("render_ass_frame_preview for preview_libass.jpg should succeed");

    let raw_bottom_rgb = decode_bottom_quarter_rgb24(&ffmpeg, &preview_raw_jpg);
    let libass_bottom_rgb = decode_bottom_quarter_rgb24(&ffmpeg, &preview_libass_jpg);
    assert!(!raw_bottom_rgb.is_empty());
    assert_eq!(raw_bottom_rgb.len(), libass_bottom_rgb.len());

    let diff_sum: u64 = raw_bottom_rgb
        .iter()
        .zip(&libass_bottom_rgb)
        .map(|(&a, &b)| u64::from(a.abs_diff(b)))
        .sum();
    let mae = diff_sum as f64 / raw_bottom_rgb.len() as f64;
    let changed_channels = raw_bottom_rgb
        .iter()
        .zip(&libass_bottom_rgb)
        .filter(|(&a, &b)| a.abs_diff(b) > 20)
        .count();
    assert!(
        changed_channels > 500 && mae > 0.2,
        "expected visible subtitle rendering in bottom 25% of preview_libass.jpg vs preview_raw.jpg (changed_channels={changed_channels}, mae={mae:.4})"
    );

    crop_bottom_quarter_jpg(&ffmpeg, &preview_libass_jpg, &preview_sub_crop_jpg);
    let libass_streams = ffprobe_streams(&ffprobe, &preview_libass_jpg);
    let crop_streams = ffprobe_streams(&ffprobe, &preview_sub_crop_jpg);
    let lib_h = libass_streams[0]["height"].as_u64().unwrap();
    let crop_h = crop_streams[0]["height"].as_u64().unwrap();
    assert!(
        crop_h > 0 && crop_h <= lib_h / 3,
        "unexpected preview_sub_crop.jpg height {crop_h} vs full {lib_h}"
    );

    let softsub_mkv = artifacts_dir.join("output_softsub.mkv");
    mux_softsub(
        &ffmpeg,
        &video_path,
        &ass_path,
        &softsub_mkv,
        SynthesisMode::SoftSubMkv,
        CancellationToken::new(),
    )
    .await
    .expect("mux_softsub MKV should succeed");
    let mkv_streams = ffprobe_streams(&ffprobe, &softsub_mkv);
    assert!(
        mkv_streams.iter().any(|s| s["codec_type"] == "subtitle"),
        "expected subtitle stream in output_softsub.mkv: {mkv_streams:?}"
    );

    let hardsub_mp4 = artifacts_dir.join("output_hardsub.mp4");
    let used_encoder: HardwareEncoder = burn_hardsub(
        &ffmpeg,
        &video_path,
        &ass_path,
        fonts_dir.as_deref(),
        &hardsub_mp4,
        &preferred_encoders,
        CancellationToken::new(),
        |_, _| {},
    )
    .await
    .expect("burn_hardsub MP4 should succeed");
    let hardsub_probe = probe_media(&ffprobe, &hardsub_mp4)
        .await
        .expect("probe_media on output_hardsub.mp4 should succeed");
    assert!(hardsub_probe.video_codec.is_some());
    assert!(hardsub_probe.width > 0 && hardsub_probe.height > 0);
    let duration_diff_ms =
        (hardsub_probe.duration_ms as i64 - source_probe.duration_ms as i64).abs();
    assert!(
        duration_diff_ms < 500,
        "output_hardsub.mp4 duration diff {duration_diff_ms}ms >= 500ms"
    );

    // 6. Build and verify report.md + strict zero-secret-leak assertion
    let all_logs = format!(
        "{}\n{}",
        logs_1.lock().unwrap().join("\n"),
        logs_2.lock().unwrap().join("\n")
    );
    assert_no_secrets_leaked(&all_logs, &cfg, "pipeline event logs");

    let after_2 = db.get_task(&task_id).unwrap().unwrap();
    let cost_2 = after_2.cost_summary.as_ref().unwrap_or(&cost_1);
    let font_desc = detected_font
        .as_ref()
        .map(|f| format!("{} (`{}`)", f.family, f.path.display()))
        .unwrap_or_else(|| "System Default".to_string());

    let mut report = String::new();
    let _ = writeln!(report, "# Live E2E Full Pipeline Sign-Off Report\n");
    let _ = writeln!(report, "- **Timestamp (UTC)**: `{timestamp}`");
    let _ = writeln!(report, "- **LLM Model**: `{}`", cfg.llm_model);
    let _ = writeln!(
        report,
        "- **LLM Base URL**: `{}`",
        sanitize_secret_text(&cfg.llm_base_url)
    );
    let _ = writeln!(report, "- **ASR Mode**: `{}`", cfg.asr_override.label());
    let _ = writeln!(
        report,
        "- **Source Video**: `{}` ({}x{}, {} ms)",
        video_path.display(),
        source_probe.width,
        source_probe.height,
        source_probe.duration_ms
    );
    let _ = writeln!(report, "- **CJK Font**: {font_desc}");
    let _ = writeln!(
        report,
        "- **Video Encoder Used**: `{used_encoder:?}` (`{}`)",
        used_encoder.ffmpeg_codec_name()
    );
    let _ = writeln!(
        report,
        "- **Initial Run Totals**: {}",
        format_task_totals(&cost_1)
    );
    let _ = writeln!(
        report,
        "- **Post-Rerun Totals**: {}\n",
        format_task_totals(cost_2)
    );

    let _ = writeln!(report, "## Pipeline Step Telemetry (Initial Run)\n");
    append_node_runs_table(&mut report, &runs_1);
    let _ = writeln!(report, "\n## Cascade Rerun Cache Verification\n");
    let _ = writeln!(
        report,
        "- Re-executed nodes after editing `reflection_translate` prompt: `{}`",
        rerun_started_nodes.join(", ")
    );
    let _ = writeln!(
        report,
        "- Upstream `extract_audio`, `asr`, `smart_split`, `proofread_source` `updated_at` & `duration_ms` preserved verbatim.\n"
    );
    append_node_runs_table(&mut report, &runs_2);

    let _ = writeln!(report, "\n## Deterministic Subtitle Quality (`zh-CN`)\n");
    let _ = writeln!(
        report,
        "- `passed_hard_gates`: `{}`",
        final_quality.passed_hard_gates
    );
    let _ = writeln!(
        report,
        "- Overlaps: {}, Inverted: {}, LLM Leaks: {}, Script Mismatches: {}",
        final_quality.timeline_overlaps.len(),
        final_quality.inverted_cues.len(),
        final_quality.llm_artifact_leaks.len(),
        final_quality.script_mismatch_cues.len()
    );
    let _ = writeln!(
        report,
        "- Line Length Violations: {}, CPS Violations: {}, Too Short/Long: {}",
        final_quality.line_length_violations.len(),
        final_quality.cps_violations.len(),
        final_quality.too_short_or_long_cues.len()
    );
    if let Some(rate) = final_quality.glossary_hit_rate {
        let _ = writeln!(report, "- Glossary Hit Rate: `{:.1}%`", rate * 100.0);
    }
    if let Some(ref tr) = final_typo_report {
        let _ = writeln!(
            report,
            "- Seeded ASR Typo Repair Rate: `{:.1}%` ({}/{}) — {}",
            tr.rate * 100.0,
            tr.fixed,
            tr.total,
            tr.details.join("; ")
        );
    }

    if let Some(ref judge) = judge_result {
        let _ = writeln!(
            report,
            "\n## LLM-as-a-Judge Comparison (SinglePass vs TwoPassReflection)\n"
        );
        append_judge_markdown(&mut report, judge);
    }

    let _ = writeln!(report, "\n## Generated Artifacts & Visual Diff\n");
    let _ = writeln!(
        report,
        "- Bottom-25% Subtitle Region RGB Diff (`preview_libass.jpg` vs `preview_raw.jpg`): `MAE = {mae:.3}`, `changed_channels = {changed_channels}`"
    );
    let _ = writeln!(report, "- `output.srt`: `{}`", srt_path.display());
    let _ = writeln!(report, "- `output.ass`: `{}`", ass_path.display());
    let _ = writeln!(
        report,
        "- `preview_raw.jpg`: `{}`",
        preview_raw_jpg.display()
    );
    let _ = writeln!(
        report,
        "- `preview_libass.jpg`: `{}`",
        preview_libass_jpg.display()
    );
    let _ = writeln!(
        report,
        "- `preview_sub_crop.jpg`: `{}`",
        preview_sub_crop_jpg.display()
    );
    let _ = writeln!(
        report,
        "- `output_softsub.mkv`: `{}`",
        softsub_mkv.display()
    );
    let _ = writeln!(
        report,
        "- `output_hardsub.mp4`: `{}`",
        hardsub_mp4.display()
    );

    let _ = writeln!(report, "\n## Sample Output Cues\n");
    for cue in &final_doc.cues {
        let _ = writeln!(
            report,
            "- **#{}** [{}..{} ms]: `{}` => `{}`",
            cue.id,
            cue.start_ms,
            cue.end_ms,
            cue.source_text,
            cue.target_text.as_deref().unwrap_or("")
        );
    }

    assert_no_secrets_leaked(&report, &cfg, "report.md");
    let report_path = artifacts_dir.join("report.md");
    fs::write(&report_path, &report).expect("write report.md");
    assert_no_secrets_leaked(
        &fs::read_to_string(&report_path).unwrap(),
        &cfg,
        "written report.md",
    );

    println!(
        "[LIVE_E2E] Artifacts directory: {}",
        artifacts_dir.display()
    );
    println!("[LIVE_E2E] Full pipeline report: {}", report_path.display());
}

#[tokio::test]
#[ignore = "Live E2E: requires real LLM API credentials in .env.live.local or env vars"]
async fn live_e2e_multilang_subtitle_quality_benchmark() {
    let cfg = LiveEnvConfig::load();
    let ffmpeg = resolve_system_ffmpeg().unwrap_or_else(|_| PathBuf::from("ffmpeg"));
    let ffprobe = resolve_system_ffprobe().unwrap_or_else(|_| PathBuf::from("ffprobe"));
    let dataset = load_golden_dataset();
    let cases_by_id: HashMap<&str, &GoldenCase> =
        dataset.cases.iter().map(|c| (c.id.as_str(), c)).collect();

    let selected_cases: Vec<&GoldenCase> = cfg
        .eval_langs
        .iter()
        .map(|lang_id| {
            *cases_by_id.get(lang_id.as_str()).unwrap_or_else(|| {
                panic!(
                    "unknown direction '{lang_id}' in LIVE_EVAL_LANGS (expected subset of {:?})",
                    REQUIRED_DIRECTIONS
                )
            })
        })
        .collect();

    let timestamp = Utc::now().format("%Y%m%d-%H%M%S").to_string();
    let artifacts_dir = repo_root()
        .join("target")
        .join("live-e2e-artifacts")
        .join(format!("{timestamp}-multilang"));
    fs::create_dir_all(&artifacts_dir).expect("create multilang artifacts dir");

    let temp_work = tempfile::tempdir().expect("create temp workspace");
    let (db, cache, _secrets, runner) = build_live_runner(
        &cfg,
        &LiveAsrOverride::SeedTranscript,
        &temp_work.path().join("cache"),
        &ffmpeg,
        &ffprobe,
    );

    let llm_client = LlmClient::new(
        cfg.llm_base_url.clone(),
        cfg.llm_api_key.clone(),
        cfg.llm_model.clone(),
        false,
        cfg.proxy_url.clone(),
    )
    .expect("construct LlmClient");

    let asr_node = PipelineNode::asr_default();
    let proofread_node = PipelineNode::default_proofread();
    let translate_node = PipelineNode::default_reflection_translate();
    assert!(!proofread_node.llm_config().unwrap().thinking_enabled);
    assert!(!translate_node.llm_config().unwrap().thinking_enabled);

    struct DirectionEvalOutcome<'a> {
        case: &'a GoldenCase,
        quality: SubtitleQualityReport,
        typo_report: TypoRepairReport,
        cost: TaskCostSummary,
        runs: Vec<NodeRunRecord>,
        doc: SubtitleDocument,
        judge: Option<JudgeComparisonResult>,
    }

    let mut outcomes = Vec::with_capacity(selected_cases.len());
    let mut all_logs = Vec::new();

    for case in selected_cases {
        let task_id = format!("multilang-{}", case.id);
        let preset = WorkflowPreset::builtin_presets()[2].clone();
        let mut task = TaskRecord::new_from_preset(&task_id, format!("{}.mp4", case.id), &preset);
        task.source_language = Some(case.source_language.clone());
        task.target_language = case.target_language.clone();
        task.global_context = Some(case.global_context.clone());
        task.workflow_snapshot = WorkflowSnapshot::with_nodes(vec![
            asr_node.clone(),
            proofread_node.clone(),
            translate_node.clone(),
        ]);
        db.create_task(&task).unwrap();
        seed_asr_step_cache(&db, &cache, &task, &asr_node, &case.to_seed_document());

        let (logs, sink) = collect_event_sink();
        runner
            .run_task(&task_id, None, false, CancellationToken::new(), sink)
            .await
            .unwrap_or_else(|err| panic!("[{}] pipeline run failed: {err}", case.id));
        all_logs.extend(logs.lock().unwrap().drain(..));

        let completed_task = db.get_task(&task_id).unwrap().unwrap();
        assert_eq!(completed_task.status, TaskStatus::AwaitingReview);
        let runs = db.list_node_runs(&task_id).unwrap();
        assert_eq!(runs.len(), 3);

        let doc = cache.read_proofread(&task_id).unwrap().unwrap();
        let quality =
            evaluate_subtitle_quality(&doc, &case.target_language, &case.required_glossary, None);
        let typo_report = evaluate_typo_repairs(&doc, &case.typo_checkpoints);
        assert_quality_gates_pass(&case.id, &quality, Some(&typo_report), true);

        let cost = completed_task
            .cost_summary
            .expect("TaskCostSummary should be present");
        assert!(
            cost.total_usage.prompt_tokens > 0 && cost.total_usage.completion_tokens > 0,
            "[{}] expected non-zero token usage",
            case.id
        );

        let judge = if cfg.enable_llm_judge {
            let proofread_source_doc = cache
                .read_step_doc(&task_id, "proofread_source")
                .unwrap()
                .unwrap();
            Some(
                run_llm_judge_comparison(
                    &llm_client,
                    &cfg,
                    &proofread_source_doc,
                    &doc,
                    Some(&runs[2]),
                    Some(&case.global_context),
                    &case.target_language,
                )
                .await,
            )
        } else {
            None
        };

        outcomes.push(DirectionEvalOutcome {
            case,
            quality,
            typo_report,
            cost,
            runs,
            doc,
            judge,
        });
    }

    let task_costs: Vec<TaskCostSummary> = outcomes.iter().map(|o| o.cost.clone()).collect();
    let batch_cost = aggregate_batch_cost(&task_costs, None);

    let logs_joined = all_logs.join("\n");
    assert_no_secrets_leaked(&logs_joined, &cfg, "multilang pipeline event logs");

    let mut report = String::new();
    let _ = writeln!(
        report,
        "# Multi-Language Subtitle Quality Benchmark Report\n"
    );
    let _ = writeln!(report, "- **Timestamp (UTC)**: `{timestamp}`");
    let _ = writeln!(report, "- **LLM Model**: `{}`", cfg.llm_model);
    let _ = writeln!(
        report,
        "- **LLM Base URL**: `{}`",
        sanitize_secret_text(&cfg.llm_base_url)
    );
    let _ = writeln!(
        report,
        "- **Evaluated Directions ({})**: `{}`",
        outcomes.len(),
        cfg.eval_langs.join(", ")
    );
    let batch_cache_str = batch_cost
        .overall_cache_hit_rate
        .map(|r| format!("{:.1}%", r * 100.0))
        .unwrap_or_else(|| "N/A".to_string());
    let batch_spend_str = format_currency_totals(
        &batch_cost.totals_by_currency,
        batch_cost.has_unconfigured_pricing,
    );
    let _ = writeln!(
        report,
        "- **Batch Usage**: prompt={}, completion={}, cached={}, cache_hit_rate={}, spend=[{}]\n",
        batch_cost.total_usage.prompt_tokens,
        batch_cost.total_usage.completion_tokens,
        batch_cost
            .total_usage
            .cached_tokens
            .map(|v| v.to_string())
            .unwrap_or_else(|| "N/A".to_string()),
        batch_cache_str,
        batch_spend_str
    );

    let _ = writeln!(report, "## Summary Matrix\n");
    let _ = writeln!(
        report,
        "| Direction | Target | Hard Gates | Glossary Hit | Typo Fix | Prompt / Completion | Cache Hit | Cost |"
    );
    let _ = writeln!(
        report,
        "| :--- | :--- | :--- | ---: | ---: | ---: | ---: | :--- |"
    );
    for o in &outcomes {
        let glossary_str = o
            .quality
            .glossary_hit_rate
            .map(|r| format!("{:.1}%", r * 100.0))
            .unwrap_or_else(|| "N/A".to_string());
        let cache_str = o
            .cost
            .overall_cache_hit_rate
            .map(|r| format!("{:.1}%", r * 100.0))
            .unwrap_or_else(|| "N/A".to_string());
        let cost_str = if o.cost.totals_by_currency.is_empty() {
            "Unconfigured".to_string()
        } else {
            o.cost
                .totals_by_currency
                .iter()
                .map(|c| {
                    let cur = currency_code(c.currency);
                    format!("{cur} {:.6}", c.actual_spent)
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        let _ = writeln!(
            report,
            "| `{}` | `{}` | `{}` | {} | {:.1}% ({}/{}) | {} / {} | {} | {} |",
            o.case.id,
            o.case.target_language,
            o.quality.passed_hard_gates,
            glossary_str,
            o.typo_report.rate * 100.0,
            o.typo_report.fixed,
            o.typo_report.total,
            o.cost.total_usage.prompt_tokens,
            o.cost.total_usage.completion_tokens,
            cache_str,
            cost_str
        );
    }

    for o in &outcomes {
        let _ = writeln!(
            report,
            "\n## Direction `{}` ({})\n",
            o.case.id, o.case.description
        );
        let _ = writeln!(
            report,
            "- **Typo Checkpoints**: {}",
            o.typo_report.details.join("; ")
        );
        let _ = writeln!(report, "- **Totals**: {}\n", format_task_totals(&o.cost));
        append_node_runs_table(&mut report, &o.runs);
        if let Some(ref judge) = o.judge {
            let _ = writeln!(report, "\n### LLM-as-a-Judge (`{}`)\n", o.case.id);
            append_judge_markdown(&mut report, judge);
        }
        let _ = writeln!(
            report,
            "\n### Proofread & Translated Cues (`{}`)\n",
            o.case.id
        );
        for cue in &o.doc.cues {
            let _ = writeln!(
                report,
                "- **#{}**: `{}` => `{}`",
                cue.id,
                cue.source_text,
                cue.target_text.as_deref().unwrap_or("")
            );
        }
    }

    assert_no_secrets_leaked(&report, &cfg, "multilang report.md");
    let report_path = artifacts_dir.join("report.md");
    fs::write(&report_path, &report).expect("write multilang report.md");
    assert_no_secrets_leaked(
        &fs::read_to_string(&report_path).unwrap(),
        &cfg,
        "written multilang report.md",
    );

    println!(
        "[LIVE_E2E_MULTILANG] Artifacts directory: {}",
        artifacts_dir.display()
    );
    println!(
        "[LIVE_E2E_MULTILANG] Consolidated report: {}",
        report_path.display()
    );
}
