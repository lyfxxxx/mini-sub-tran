use crate::models::{LlmNodeConfig, SubtitleCue, TransformIoMode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;

/// A single role/content chat message compatible with OpenAI Chat Completions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PromptPhase {
    Primary,
    ReflectionCritique,
    ReflectionRefine,
}

/// Builds dual-layer prefix-cache-friendly messages for single-pass or Pass-1 draft execution.
///
/// `messages[0]` (`system`) contains only node-level static instructions, the locked JSON schema,
/// interpolated user prompt, and global context so it stays byte-identical across every batch of
/// the same node to maximize server-side KV prefix caching.
pub fn build_dual_layer_messages(
    node: &LlmNodeConfig,
    global_context: Option<&str>,
    target_lang: &str,
    batch_cues: &[SubtitleCue],
    prev_context: &[SubtitleCue],
) -> Vec<ChatMessage> {
    let system_content =
        build_static_system_prefix(node, global_context, target_lang, PromptPhase::Primary);
    let user_content =
        build_user_batch_payload(node, batch_cues, prev_context, None, PromptPhase::Primary);
    vec![
        ChatMessage {
            role: "system".to_string(),
            content: system_content,
        },
        ChatMessage {
            role: "user".to_string(),
            content: user_content,
        },
    ]
}

/// Builds prefix-cache-friendly messages for standalone Pass-2 critique evaluation.
pub fn build_reflection_critique_messages(
    node: &LlmNodeConfig,
    global_context: Option<&str>,
    target_lang: &str,
    batch_cues: &[SubtitleCue],
    prev_context: &[SubtitleCue],
    draft_texts: &HashMap<u32, String>,
) -> Vec<ChatMessage> {
    let system_content = build_static_system_prefix(
        node,
        global_context,
        target_lang,
        PromptPhase::ReflectionCritique,
    );
    let user_content = build_user_batch_payload(
        node,
        batch_cues,
        prev_context,
        Some(draft_texts),
        PromptPhase::ReflectionCritique,
    );
    vec![
        ChatMessage {
            role: "system".to_string(),
            content: system_content,
        },
        ChatMessage {
            role: "user".to_string(),
            content: user_content,
        },
    ]
}

/// Builds prefix-cache-friendly messages for Pass-2 critique-and-refine execution.
///
/// Keeps `messages[0]` byte-identical across every Pass-2 batch for the same node.
pub fn build_reflection_refine_messages(
    node: &LlmNodeConfig,
    global_context: Option<&str>,
    target_lang: &str,
    batch_cues: &[SubtitleCue],
    prev_context: &[SubtitleCue],
    draft_texts: &HashMap<u32, String>,
) -> Vec<ChatMessage> {
    let system_content = build_static_system_prefix(
        node,
        global_context,
        target_lang,
        PromptPhase::ReflectionRefine,
    );
    let user_content = build_user_batch_payload(
        node,
        batch_cues,
        prev_context,
        Some(draft_texts),
        PromptPhase::ReflectionRefine,
    );
    vec![
        ChatMessage {
            role: "system".to_string(),
            content: system_content,
        },
        ChatMessage {
            role: "user".to_string(),
            content: user_content,
        },
    ]
}

pub(crate) fn interpolate_prompt_template(
    template: &str,
    global_context: Option<&str>,
    target_lang: &str,
) -> (String, bool) {
    let clean_lang = target_lang.trim();
    let clean_ctx = global_context.map(str::trim).unwrap_or("");
    let has_ctx_placeholder =
        template.contains("{{context}}") || template.contains("{{ context }}");

    let mut rendered = template
        .replace("{{target_language}}", clean_lang)
        .replace("{{ target_language }}", clean_lang)
        .replace("{{target_lang}}", clean_lang)
        .replace("{{ target_lang }}", clean_lang)
        .replace("{{context}}", clean_ctx)
        .replace("{{ context }}", clean_ctx);

    rendered = rendered.trim().to_string();
    (rendered, has_ctx_placeholder)
}

pub(crate) fn append_global_context_block(
    out: &mut String,
    global_context: Option<&str>,
    already_inlined: bool,
) {
    if already_inlined {
        return;
    }
    if let Some(ctx) = global_context.map(str::trim).filter(|s| !s.is_empty()) {
        out.push_str("\n\n[Global Context / Glossary]\n");
        out.push_str(ctx);
    }
}

/// Human-readable IO mode label, retained for prompt builders that still spell the mode out.
#[allow(dead_code)]
pub(crate) fn io_mode_label(io_mode: TransformIoMode) -> &'static str {
    match io_mode {
        TransformIoMode::SourceToSource => "source_to_source",
        TransformIoMode::SourceToTarget => "source_to_target",
        TransformIoMode::BilingualToTarget => "bilingual_to_target",
    }
}

pub(crate) fn build_static_system_prefix(
    node: &LlmNodeConfig,
    global_context: Option<&str>,
    target_lang: &str,
    phase: PromptPhase,
) -> String {
    let clean_lang = target_lang.trim();
    let mode_desc = match node.io_mode {
        TransformIoMode::SourceToSource => "source_to_source, never translate",
        TransformIoMode::SourceToTarget => "source_to_target",
        TransformIoMode::BilingualToTarget => "bilingual_to_target",
    };

    // A source-to-source node must never be told a target language: doing so nudges the model to
    // translate, which silently replaces the transcript (observed as English source turning into
    // Chinese before the translate node ever ran).
    let language_line = match node.io_mode {
        TransformIoMode::SourceToSource => {
            "Output language: the SAME language as each source cue; translating or romanizing is a hard failure."
                .to_string()
        }
        TransformIoMode::SourceToTarget | TransformIoMode::BilingualToTarget => {
            format!("Target language: {clean_lang}")
        }
    };

    // The static prefix is re-sent with every batch, so it is kept deliberately terse while every
    // hard rule (1-to-1 mapping, patch semantics, mandatory fixes, no language switch) stays stated.
    let mut prefix = match phase {
        PromptPhase::Primary => match node.io_mode {
            TransformIoMode::SourceToSource => format!(
                "Subtitle proofreader ({mode_desc}). {language_line}\n\
                 Return one JSON object {{\"e\":{{\"<n>\":\"<fixed text>\"}}}}: \"n\" = 1-based cue position in \"c\" (1..N), not a subtitle id; only changed cues ({{\"e\":{{}}}} = clean).\n\
                 Fix every homophone/ASR typo (incl. wrong-in-context real words), punctuation, capitalization and spacing error; never skip a fixable cue. Keep 1-to-1 cues: no merge/split/reorder/invent or \"prev\" echo; plain text only."
            ),
            TransformIoMode::SourceToTarget | TransformIoMode::BilingualToTarget => format!(
                "Subtitle translator ({mode_desc}). {language_line}\n\
                 Return one JSON object {{\"t\":{{\"<n>\":\"<translated text>\"}}}}: \"n\" = 1-based cue position in \"c\" (1..N), not a subtitle id; cover every cue once, in order.\n\
                 Keep 1-to-1 cues: no merge/split/reorder/invent or \"prev\" echo; non-empty plain text only."
            ),
        },
        PromptPhase::ReflectionCritique => format!(
            "You are a strict subtitle quality reviewer (Pass 2 Critique).\n\
             {mode_desc}\n\
             {language_line}\n\
             Locked Output Protocol:\n\
             - Return ONLY a single valid JSON object matching this exact schema:\n\
               {{\"critique\":\"<overall review>\",\"issues\":[{{\"id\":<integer>,\"note\":\"<specific issue>\"}}]}}\n\
             - Check accuracy against source text, glossary/terminology consistency, target language naturalness, and subtitle conciseness.\n\
             - Never output markdown code fences or extra commentary."
        ),
        PromptPhase::ReflectionRefine => format!(
            "Subtitle editor, Pass 2 refinement ({mode_desc}). {language_line}\n\
             Input \"c\" maps cue numbers to [source text, pass-1 draft]; improve accuracy, terminology and natural phrasing where the draft falls short.\n\
             Return one JSON object {{\"e\":{{\"<n>\":\"<refined text>\"}}}}: \"n\" = 1-based cue position in \"c\" (1..N), not a subtitle id; only improved cues ({{\"e\":{{}}}} = all accepted).\n\
             No critique field, markdown or commentary; keep 1-to-1 cues and phrasing concise without losing meaning."
        ),
    };

    if let Some(max_chars) = node.max_line_chars {
        prefix.push_str(&format!(
            "\n- Soft readability limit: aim for <= {max_chars} characters per line."
        ));
    }

    let (interpolated, already_inlined) =
        interpolate_prompt_template(&node.prompt_template, global_context, target_lang);
    if !interpolated.is_empty() {
        prefix.push_str("\n\n[Task Instructions]\n");
        prefix.push_str(&interpolated);
    }

    append_global_context_block(&mut prefix, global_context, already_inlined);
    prefix
}

fn build_user_batch_payload(
    node: &LlmNodeConfig,
    batch_cues: &[SubtitleCue],
    prev_context: &[SubtitleCue],
    draft_texts: Option<&HashMap<u32, String>>,
    phase: PromptPhase,
) -> String {
    // `prev` and `c` deliberately carry no ids: numbering cues 1..N inside the batch keeps the
    // protocol cheap and makes it impossible for the model to echo a stale global id from context.
    let entry_value = |cue: &SubtitleCue| -> Value {
        match (node.io_mode, phase, draft_texts) {
            // Pass 2 of a two-pass run must always carry the Pass-1 draft, including bilingual
            // nodes: reading `target_text` there would silently discard the whole draft pass.
            (_, PromptPhase::ReflectionCritique | PromptPhase::ReflectionRefine, Some(drafts)) => {
                Value::Array(vec![
                    json!(cue.source_text),
                    json!(drafts.get(&cue.id).map(String::as_str).unwrap_or_default()),
                ])
            }
            (TransformIoMode::BilingualToTarget, _, _) => Value::Array(vec![
                json!(cue.source_text),
                json!(cue.target_text.as_deref().unwrap_or_default()),
            ]),
            _ => json!(cue.source_text),
        }
    };

    let prev_json: Vec<Value> = prev_context.iter().map(entry_value).collect();

    let mut cues_obj = serde_json::Map::with_capacity(batch_cues.len());
    for (idx, cue) in batch_cues.iter().enumerate() {
        cues_obj.insert((idx + 1).to_string(), entry_value(cue));
    }

    let mut root = serde_json::Map::new();
    if !prev_json.is_empty() {
        root.insert("prev".to_string(), Value::Array(prev_json));
    }
    root.insert("c".to_string(), Value::Object(cues_obj));
    Value::Object(root).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{
        ExecutionStrategy, PipelineNode, TransformIoMode, SUPPORTED_MAJOR_LANGUAGES,
    };

    fn make_cue(id: u32, source: &str, target: Option<&str>) -> SubtitleCue {
        SubtitleCue {
            id,
            start_ms: (id as u64 - 1) * 2000,
            end_ms: (id as u64) * 2000,
            source_text: source.to_string(),
            target_text: target.map(ToString::to_string),
            words: None,
        }
    }

    #[test]
    fn test_static_prefix_is_byte_identical_across_batches() {
        let mut node = PipelineNode::default_translate().llm_config.unwrap();
        node.prompt_template =
            "Translate accurately into {{target_lang}} (language={{target_language}}). {{context}}"
                .to_string();

        let batch1 = vec![
            make_cue(1, "Hello world", None),
            make_cue(2, "Rust rocks", None),
        ];
        let prev2 = vec![
            make_cue(1, "Hello world", Some("你好世界")),
            make_cue(2, "Rust rocks", Some("Rust 很棒")),
        ];
        let batch2 = vec![
            make_cue(3, "Async IO", None),
            make_cue(4, "Zero cost", None),
        ];

        for lang in SUPPORTED_MAJOR_LANGUAGES {
            let m1 = build_dual_layer_messages(&node, Some("Rust=Rust语言"), lang, &batch1, &[]);
            let m2 = build_dual_layer_messages(&node, Some("Rust=Rust语言"), lang, &batch2, &prev2);

            assert_eq!(m1.len(), 2);
            assert_eq!(m2.len(), 2);
            assert_eq!(m1[0].role, "system");
            assert_eq!(m2[0].role, "system");
            assert_eq!(
                m1[0].content, m2[0].content,
                "system prefix differed across batches for lang={lang}"
            );
            assert!(m1[0].content.contains(lang), "missing target_lang={lang}");
            assert!(m1[0].content.contains("Rust=Rust语言"));
            assert!(m1[0].content.contains("\"t\""));
            assert!(m1[0].content.contains("1..N"));
            assert!(!m1[0].content.contains("{{"));
            assert!(!m1[0].content.contains("{{context}}"));
            assert!(!m1[0].content.contains("{{target"));
            assert_ne!(m1[1].content, m2[1].content);

            // Compact payload: no global ids, 1-based positions only, prev carries no ids.
            let payload: Value = serde_json::from_str(&m2[1].content).unwrap();
            assert!(payload.get("task").is_none());
            assert!(payload.get("io_mode").is_none());
            assert!(payload.get("target_language").is_none());
            assert!(payload.get("cues").is_none());
            let cues = payload["c"].as_object().unwrap();
            assert_eq!(cues.len(), 2);
            assert_eq!(cues["1"], Value::String("Async IO".to_string()));
            assert_eq!(cues["2"], Value::String("Zero cost".to_string()));
            let prev = payload["prev"].as_array().unwrap();
            assert_eq!(prev.len(), 2);
            assert!(prev.iter().all(Value::is_string));
        }

        // Also verify global_context is still placed in messages[0] even if template omits {{context}}.
        let mut no_ctx_placeholder = node.clone();
        no_ctx_placeholder.prompt_template = "Translate to {{target_lang}}.".to_string();
        let m_no_placeholder = build_dual_layer_messages(
            &no_ctx_placeholder,
            Some("FFmpeg=FFmpeg工具"),
            "zh-CN",
            &batch1,
            &[],
        );
        assert!(m_no_placeholder[0].content.contains("FFmpeg=FFmpeg工具"));
        assert!(!m_no_placeholder[0].content.contains("{{"));
    }

    #[test]
    fn source_to_source_prefix_never_advertises_a_target_language() {
        let node = PipelineNode::default_proofread().llm_config.unwrap();
        assert_eq!(node.io_mode, TransformIoMode::SourceToSource);
        let msgs = build_dual_layer_messages(
            &node,
            Some("Rust=Rust"),
            "zh-CN",
            &[make_cue(1, "Hello world", None)],
            &[],
        );
        let system = &msgs[0].content;
        assert!(
            !system.contains("Target language:"),
            "source_to_source must not name a target language: {system}"
        );
        assert!(system.contains("SAME language"));
        assert!(system.contains("hard failure"));
        assert!(!system.contains("zh-CN"));

        // Translation nodes still advertise the target language.
        let translate = PipelineNode::default_translate().llm_config.unwrap();
        let t = build_dual_layer_messages(
            &translate,
            None,
            "zh-CN",
            &[make_cue(1, "Hello", None)],
            &[],
        );
        assert!(t[0].content.contains("Target language: zh-CN"));
    }

    #[test]
    fn proofread_prefix_demands_patch_output_and_forbids_cautious_omission() {
        let node = PipelineNode::default_proofread().llm_config.unwrap();
        let msgs = build_dual_layer_messages(
            &node,
            None,
            "zh-CN",
            &[make_cue(1, "Helo world", None)],
            &[],
        );
        let system = &msgs[0].content;
        assert!(system.contains("\"e\""));
        assert!(system.contains("1..N"));
        assert!(
            system.contains("homophone") && system.contains("punctuation"),
            "must enumerate fixable defect classes: {system}"
        );
        assert!(
            !system.to_ascii_lowercase().contains("unsure, so leave it")
                || system.contains("not allowed"),
            "must not weaken recall: {system}"
        );
        let payload: Value = serde_json::from_str(&msgs[1].content).unwrap();
        assert_eq!(payload["c"]["1"], Value::String("Helo world".to_string()));
    }

    #[test]
    fn reflection_prompts_preserve_static_prefix_and_include_draft() {
        let mut node = PipelineNode::default_reflection_translate()
            .llm_config
            .unwrap();
        node.strategy = ExecutionStrategy::TwoPassReflection;
        let batch1 = vec![make_cue(1, "Hello", None)];
        let batch2 = vec![make_cue(2, "World", None)];
        let prev2 = vec![make_cue(1, "Hello", None)];
        let mut draft1 = HashMap::new();
        draft1.insert(1, "你好".to_string());
        let mut draft2 = HashMap::new();
        draft2.insert(2, "世界".to_string());

        let c1 =
            build_reflection_critique_messages(&node, Some("Ctx"), "zh-CN", &batch1, &[], &draft1);
        let c2 = build_reflection_critique_messages(
            &node,
            Some("Ctx"),
            "zh-CN",
            &batch2,
            &prev2,
            &draft2,
        );
        assert_eq!(c1[0], c2[0]);
        assert!(c1[1].content.contains("你好"));

        let r1 =
            build_reflection_refine_messages(&node, Some("Ctx"), "zh-CN", &batch1, &[], &draft1);
        let r2 =
            build_reflection_refine_messages(&node, Some("Ctx"), "zh-CN", &batch2, &prev2, &draft2);
        assert_eq!(r1[0], r2[0]);
        assert!(!r1[0].content.contains("{{"));
        assert!(r1[0].content.contains("\"e\""));
        assert!(
            !r1[0].content.contains("\"critique\""),
            "Pass 2 must not bill a critique field any more: {}",
            r1[0].content
        );
        assert!(r1[1].content.contains("你好"));
        assert!(r2[1].content.contains("世界"));
        let payload: Value = serde_json::from_str(&r1[1].content).unwrap();
        assert_eq!(payload["c"]["1"][0], Value::String("Hello".to_string()));
        assert_eq!(payload["c"]["1"][1], Value::String("你好".to_string()));
    }

    #[test]
    fn bilingual_reflection_pass2_carries_pass1_draft_not_stale_target() {
        let node = LlmNodeConfig {
            io_mode: TransformIoMode::BilingualToTarget,
            strategy: ExecutionStrategy::TwoPassReflection,
            prompt_template: "Polish {{target_lang}} subtitles.".to_string(),
            ..Default::default()
        };
        let batch = vec![make_cue(10, "Fast subtitle", Some("快速字幕"))];
        let mut drafts = HashMap::new();
        drafts.insert(10, "更快的字幕草稿".to_string());

        let refine = build_reflection_refine_messages(&node, None, "zh-CN", &batch, &[], &drafts);
        let payload: Value = serde_json::from_str(&refine[1].content).unwrap();
        assert_eq!(
            payload["c"]["1"][1],
            Value::String("更快的字幕草稿".to_string()),
            "Pass 2 must send the Pass-1 draft, never the pre-existing target text"
        );

        let critique =
            build_reflection_critique_messages(&node, None, "zh-CN", &batch, &[], &drafts);
        let critique_payload: Value = serde_json::from_str(&critique[1].content).unwrap();
        assert_eq!(
            critique_payload["c"]["1"][1],
            Value::String("更快的字幕草稿".to_string())
        );

        // Pass 1 of the same node still pairs source with the existing target subtitle.
        let primary = build_dual_layer_messages(&node, None, "zh-CN", &batch, &[]);
        let primary_payload: Value = serde_json::from_str(&primary[1].content).unwrap();
        assert_eq!(
            primary_payload["c"]["1"][1],
            Value::String("快速字幕".to_string())
        );
    }

    #[test]
    fn reflection_refine_prefix_never_pins_a_foreign_target_language() {
        let mut node = PipelineNode::default_proofread().llm_config.unwrap();
        node.strategy = ExecutionStrategy::TwoPassReflection;
        assert_eq!(node.io_mode, TransformIoMode::SourceToSource);

        let batch = vec![make_cue(1, "Helo world", None)];
        let mut drafts = HashMap::new();
        drafts.insert(1, "Hello world".to_string());
        let msgs = build_reflection_refine_messages(&node, None, "zh-CN", &batch, &[], &drafts);
        let system = &msgs[0].content;

        assert!(system.contains("SAME language"));
        assert!(
            !system.contains("in the target language"),
            "source_to_source Pass 2 must not contradict its own language rule: {system}"
        );
        assert!(!system.contains("Target language:"));
        assert!(system.contains("concise without losing meaning"));
    }

    #[test]
    fn bilingual_to_target_serializes_source_and_existing_target() {
        let node = LlmNodeConfig {
            io_mode: TransformIoMode::BilingualToTarget,
            prompt_template: "Polish {{target_lang}} subtitles.".to_string(),
            ..Default::default()
        };
        let batch = vec![make_cue(10, "Fast subtitle", Some("快速字幕"))];
        let msgs = build_dual_layer_messages(&node, None, "zh-CN", &batch, &[]);
        assert_eq!(msgs[0].role, "system");
        assert!(msgs[0].content.contains("zh-CN"));
        assert!(msgs[1].content.contains("Fast subtitle"));
        assert!(msgs[1].content.contains("快速字幕"));
    }
}
