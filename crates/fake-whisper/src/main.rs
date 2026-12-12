use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

#[derive(Debug, Default)]
struct CliOptions {
    model: Option<PathBuf>,
    audio_file: Option<PathBuf>,
    output_prefix: Option<PathBuf>,
    language: Option<String>,
    threads: Option<u32>,
    output_json_full: bool,
    print_progress: bool,
    vulkan_flag: bool,
    detect_language: bool,
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let argv0 = args.first().map(String::as_str).unwrap_or("");
    let opts = match parse_args(&args[1..]) {
        Ok(o) => o,
        Err(msg) => {
            eprintln!("fake-whisper: {msg}");
            std::process::exit(2);
        }
    };

    if should_fail_vulkan(argv0, opts.vulkan_flag) {
        eprintln!(
            "ggml_vulkan: error: failed to initialize Vulkan device (VK_ERROR_INCOMPATIBLE_DRIVER)"
        );
        let _ = io::stderr().flush();
        std::process::exit(1);
    }

    if let Some(ref audio) = opts.audio_file {
        if !audio.is_file() {
            eprintln!("error: failed to open audio file '{}'", audio.display());
            std::process::exit(1);
        }
    } else {
        eprintln!("error: missing required -f <audio> argument");
        std::process::exit(2);
    }

    if let Some(ref model) = opts.model {
        if !model.is_file() {
            eprintln!("error: failed to open model '{}'", model.display());
            std::process::exit(1);
        }
    }

    let sleep_ms = env::var("FAKE_WHISPER_SLEEP_MS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(0);

    if opts.detect_language {
        emit_language_detection();
        return;
    }

    emit_progress_and_sleep(opts.print_progress, sleep_ms);

    let out_prefix = match opts.output_prefix {
        Some(p) => p,
        None => {
            eprintln!("error: missing required -of <output_prefix> argument");
            std::process::exit(2);
        }
    };

    if let Some(parent) = out_prefix.parent() {
        if !parent.as_os_str().is_empty() {
            if let Err(err) = fs::create_dir_all(parent) {
                eprintln!("error: failed to create output dir: {err}");
                std::process::exit(1);
            }
        }
    }

    let json_path = append_json_extension(&out_prefix);
    let json_payload = if let Ok(custom_path) = env::var("FAKE_WHISPER_JSON_PATH") {
        match fs::read_to_string(&custom_path) {
            Ok(content) => content,
            Err(err) => {
                eprintln!("error: failed to read FAKE_WHISPER_JSON_PATH '{custom_path}': {err}");
                std::process::exit(1);
            }
        }
    } else {
        let detected_lang = resolve_language(opts.language.as_deref());
        build_default_ojf_json(
            opts.model.as_deref(),
            &detected_lang,
            opts.threads.unwrap_or(4),
            opts.output_json_full,
        )
    };

    if let Err(err) = fs::write(&json_path, json_payload) {
        eprintln!(
            "error: failed to write output JSON '{}': {err}",
            json_path.display()
        );
        std::process::exit(1);
    }
}

fn parse_args(args: &[String]) -> Result<CliOptions, String> {
    let mut opts = CliOptions::default();
    let mut idx = 0usize;
    while idx < args.len() {
        let flag = args[idx].as_str();
        match flag {
            "-m" | "--model" => {
                idx += 1;
                let val = args.get(idx).ok_or("missing value for -m")?;
                opts.model = Some(PathBuf::from(val));
            }
            "-f" | "--file" => {
                idx += 1;
                let val = args.get(idx).ok_or("missing value for -f")?;
                opts.audio_file = Some(PathBuf::from(val));
            }
            "-of" | "--output-file" => {
                idx += 1;
                let val = args.get(idx).ok_or("missing value for -of")?;
                opts.output_prefix = Some(PathBuf::from(val));
            }
            "-l" | "--language" => {
                idx += 1;
                let val = args.get(idx).ok_or("missing value for -l")?;
                opts.language = Some(val.clone());
            }
            "-t" | "--threads" => {
                idx += 1;
                let val = args.get(idx).ok_or("missing value for -t")?;
                let parsed = val
                    .parse::<u32>()
                    .map_err(|_| format!("invalid thread count '{val}'"))?;
                opts.threads = Some(parsed);
            }
            "-ojf" | "--output-json-full" => {
                opts.output_json_full = true;
            }
            "-pp" | "--print-progress" => {
                opts.print_progress = true;
            }
            "-dl" | "--detect-language" => {
                opts.detect_language = true;
            }
            "--vulkan" => {
                opts.vulkan_flag = true;
            }
            other => {
                return Err(format!("unknown argument '{other}'"));
            }
        }
        idx += 1;
    }
    Ok(opts)
}

fn should_fail_vulkan(argv0: &str, vulkan_flag: bool) -> bool {
    let fail_env = match env::var("FAKE_WHISPER_FAIL_VULKAN") {
        Ok(v) => v,
        Err(_) => return false,
    };
    let trimmed = fail_env.trim();
    if trimmed.is_empty() || trimmed == "0" || trimmed.eq_ignore_ascii_case("false") {
        return false;
    }
    if trimmed.eq_ignore_ascii_case("always") || trimmed.eq_ignore_ascii_case("force") {
        return true;
    }

    let argv0_is_vulkan = Path::new(argv0)
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|name| name.to_ascii_lowercase().contains("vulkan"));
    let exe_is_vulkan = env::current_exe()
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .is_some_and(|name| name.to_ascii_lowercase().contains("vulkan"));
    let backend_env_is_vulkan = env::var("FAKE_WHISPER_BACKEND")
        .ok()
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("vulkan"));

    vulkan_flag || argv0_is_vulkan || exe_is_vulkan || backend_env_is_vulkan
}

/// Emits the `whisper-cli -dl` stderr line and exits, mirroring the real binary's contract.
///
/// `FAKE_WHISPER_DL_SEQUENCE` is a comma-separated `lang:probability` list. When
/// `FAKE_WHISPER_DL_STATE` names a writable file the call index is persisted there, so successive
/// probe invocations walk the sequence (`ja:0.97,ja:0.95,ja:0.96`); without a state file the first
/// entry is always reported.
fn emit_language_detection() {
    let sequence = env::var("FAKE_WHISPER_DL_SEQUENCE").unwrap_or_default();
    let entries: Vec<(String, String)> = sequence
        .split(',')
        .filter_map(|raw| {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return None;
            }
            let (lang, prob) = trimmed.split_once(':').unwrap_or((trimmed, "0.99"));
            let lang = lang.trim();
            let prob = prob.trim();
            if lang.is_empty() {
                return None;
            }
            Some((lang.to_string(), prob.to_string()))
        })
        .collect();

    let call_index = next_detection_call_index();
    let (lang, prob) = if entries.is_empty() {
        ("en".to_string(), "0.99".to_string())
    } else {
        entries[call_index % entries.len()].clone()
    };

    eprintln!("auto-detected language: {lang} (p = {prob})");
    let _ = io::stderr().flush();
}

fn next_detection_call_index() -> usize {
    let Ok(state_path) = env::var("FAKE_WHISPER_DL_STATE") else {
        return 0;
    };
    let trimmed = state_path.trim();
    if trimmed.is_empty() {
        return 0;
    }
    let path = Path::new(trimmed);
    let current = fs::read_to_string(path)
        .ok()
        .and_then(|raw| raw.trim().parse::<usize>().ok())
        .unwrap_or(0);
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = fs::create_dir_all(parent);
        }
    }
    let _ = fs::write(path, (current + 1).to_string());
    current
}

fn emit_progress_and_sleep(print_progress: bool, sleep_ms: u64) {
    let steps = [20u32, 45, 75, 100];
    if sleep_ms == 0 {
        if print_progress {
            for pct in steps {
                eprintln!("whisper_print_progress_callback: progress = {pct:3}%");
            }
            let _ = io::stderr().flush();
        }
        return;
    }

    let step_slice_ms = 25u64;
    let mut elapsed = 0u64;
    let mut next_step_idx = 0usize;
    while elapsed < sleep_ms {
        if print_progress && next_step_idx < steps.len() {
            let pct_done = ((elapsed * 100) / sleep_ms.max(1)) as u32;
            if pct_done >= steps[next_step_idx] {
                eprintln!(
                    "whisper_print_progress_callback: progress = {:3}%",
                    steps[next_step_idx]
                );
                let _ = io::stderr().flush();
                next_step_idx += 1;
            }
        }
        let nap = (sleep_ms - elapsed).min(step_slice_ms);
        thread::sleep(Duration::from_millis(nap));
        elapsed += nap;
    }

    if print_progress {
        while next_step_idx < steps.len() {
            eprintln!(
                "whisper_print_progress_callback: progress = {:3}%",
                steps[next_step_idx]
            );
            next_step_idx += 1;
        }
        let _ = io::stderr().flush();
    }
}

fn resolve_language(cli_lang: Option<&str>) -> String {
    if let Some(lang) = cli_lang.map(str::trim).filter(|s| !s.is_empty()) {
        if !lang.eq_ignore_ascii_case("auto") {
            return lang.to_string();
        }
    }
    env::var("FAKE_WHISPER_LANG")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "en".to_string())
}

fn append_json_extension(prefix: &Path) -> PathBuf {
    let mut os = prefix.as_os_str().to_os_string();
    os.push(".json");
    PathBuf::from(os)
}

fn json_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 8);
    for ch in input.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

fn build_default_ojf_json(
    model: Option<&Path>,
    lang: &str,
    threads: u32,
    include_tokens: bool,
) -> String {
    let model_str = model
        .map(|p| json_escape(&p.to_string_lossy()))
        .unwrap_or_default();
    let lang_esc = json_escape(lang);

    let tokens_seg_1 = if include_tokens {
        r#",
      "tokens": [
        { "text": "[_BEG_]", "timestamps": { "from": "00:00:00,000", "to": "00:00:00,000" }, "offsets": { "from": 0, "to": 0 }, "id": 50364, "p": 0.99 },
        { "text": " Hello", "timestamps": { "from": "00:00:00,100", "to": "00:00:00,600" }, "offsets": { "from": 100, "to": 600 }, "id": 2425, "p": 0.98 },
        { "text": " world", "timestamps": { "from": "00:00:00,650", "to": "00:00:01,150" }, "offsets": { "from": 650, "to": 1150 }, "id": 1002, "p": 0.99 },
        { "text": ",", "timestamps": { "from": "00:00:01,150", "to": "00:00:01,200" }, "offsets": { "from": 1150, "to": 1200 }, "id": 11, "p": 0.95 },
        { "text": " welcome", "timestamps": { "from": "00:00:01,250", "to": "00:00:01,750" }, "offsets": { "from": 1250, "to": 1750 }, "id": 9102, "p": 0.97 },
        { "text": " to", "timestamps": { "from": "00:00:01,750", "to": "00:00:01,950" }, "offsets": { "from": 1750, "to": 1950 }, "id": 281, "p": 0.99 },
        { "text": " Rust", "timestamps": { "from": "00:00:01,950", "to": "00:00:02,350" }, "offsets": { "from": 1950, "to": 2350 }, "id": 18234, "p": 0.96 },
        { "text": ".", "timestamps": { "from": "00:00:02,350", "to": "00:00:02,400" }, "offsets": { "from": 2350, "to": 2400 }, "id": 13, "p": 0.95 },
        { "text": "[_TT_120]", "timestamps": { "from": "00:00:02,400", "to": "00:00:02,400" }, "offsets": { "from": 2400, "to": 2400 }, "id": 50484, "p": 0.99 }
      ]"#
    } else {
        ""
    };

    let tokens_seg_2 = if include_tokens {
        r#",
      "tokens": [
        { "text": "[_BEG_]", "timestamps": { "from": "00:00:02,500", "to": "00:00:02,500" }, "offsets": { "from": 2500, "to": 2500 }, "id": 50364, "p": 0.99 },
        { "text": " Let", "timestamps": { "from": "00:00:02,550", "to": "00:00:02,850" }, "offsets": { "from": 2550, "to": 2850 }, "id": 961, "p": 0.98 },
        { "text": " us", "timestamps": { "from": "00:00:02,850", "to": "00:00:03,050" }, "offsets": { "from": 2850, "to": 3050 }, "id": 505, "p": 0.99 },
        { "text": " build", "timestamps": { "from": "00:00:03,050", "to": "00:00:03,500" }, "offsets": { "from": 3050, "to": 3500 }, "id": 1322, "p": 0.98 },
        { "text": " fast", "timestamps": { "from": "00:00:03,500", "to": "00:00:03,900" }, "offsets": { "from": 3500, "to": 3900 }, "id": 2370, "p": 0.98 },
        { "text": " sub", "timestamps": { "from": "00:00:03,950", "to": "00:00:04,350" }, "offsets": { "from": 3950, "to": 4350 }, "id": 1422, "p": 0.97 },
        { "text": "titles", "timestamps": { "from": "00:00:04,350", "to": "00:00:04,900" }, "offsets": { "from": 4350, "to": 4900 }, "id": 19388, "p": 0.97 },
        { "text": ".", "timestamps": { "from": "00:00:04,900", "to": "00:00:05,000" }, "offsets": { "from": 4900, "to": 5000 }, "id": 13, "p": 0.95 },
        { "text": "[_TT_250]", "timestamps": { "from": "00:00:05,000", "to": "00:00:05,000" }, "offsets": { "from": 5000, "to": 5000 }, "id": 50614, "p": 0.99 }
      ]"#
    } else {
        ""
    };

    format!(
        r#"{{
  "systeminfo": "fake-whisper threads={threads}",
  "model": {{ "type": "small", "multilingual": true }},
  "params": {{ "model": "{model_str}", "language": "{lang_esc}", "translate": false }},
  "result": {{ "language": "{lang_esc}" }},
  "transcription": [
    {{
      "timestamps": {{ "from": "00:00:00,000", "to": "00:00:02,400" }},
      "offsets": {{ "from": 0, "to": 2400 }},
      "text": " Hello world, welcome to Rust."{tokens_seg_1}
    }},
    {{
      "timestamps": {{ "from": "00:00:02,500", "to": "00:00:05,000" }},
      "offsets": {{ "from": 2500, "to": 5000 }},
      "text": " Let us build fast subtitles."{tokens_seg_2}
    }}
  ]
}}"#
    )
}
