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
enum PromptPhase {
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
    let user_content = build_user_batch_payload(
        node,
        target_lang,
        batch_cues,
        prev_context,
        None,
        "transform",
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
        target_lang,
        batch_cues,
        prev_context,
        Some(draft_texts),
        "critique",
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
        target_lang,
        batch_cues,
        prev_context,
        Some(draft_texts),
        "critique_and_refine",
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

pub(crate) fn io_mode_label(io_mode: TransformIoMode) -> &'static str {
    match io_mode {
        TransformIoMode::SourceToSource => "source_to_source",
        TransformIoMode::SourceToTarget => "source_to_target",
        TransformIoMode::BilingualToTarget => "bilingual_to_target",
    }
}

fn build_static_system_prefix(
    node: &LlmNodeConfig,
    global_context: Option<&str>,
    target_lang: &str,
    phase: PromptPhase,
) -> String {
    let clean_lang = target_lang.trim();
    let mode_desc = match node.io_mode {
        TransformIoMode::SourceToSource => {
            "Mode: source_to_source (proofread/refine the source subtitle text in its original language)."
        }
        TransformIoMode::SourceToTarget => {
            "Mode: source_to_target (translate/adapt source subtitles into target_language)."
        }
        TransformIoMode::BilingualToTarget => {
            "Mode: bilingual_to_target (produce refined target_language subtitles from source and existing target draft)."
        }
    };

    // A source-to-source node must never be told a target language: doing so nudges the model to
    // translate, which silently replaces the transcript (observed as English source turning into
    // Chinese before the translate node ever ran).
    let language_line = match node.io_mode {
        TransformIoMode::SourceToSource => "Output language: the SAME language as each source cue. \n\
             Translating, romanizing, or switching languages is a hard failure."
            .to_string(),
        TransformIoMode::SourceToTarget | TransformIoMode::BilingualToTarget => {
            format!("Target language: {clean_lang}")
        }
    };

    let mut prefix = match phase {
        PromptPhase::Primary => format!(
            "You are a professional subtitle processing engine.\n\
             {mode_desc}\n\
             {language_line}\n\
             Locked Output Protocol:\n\
             - Return ONLY a single valid JSON object matching this exact schema:\n\
               {{\"items\":[{{\"id\":<integer>,\"text\":\"<string>\"}}]}}\n\
             - Preserve a strict 1-to-1 mapping for every input cue id in \"cues\".\n\
             - Never merge, split, drop, reorder, or invent cue ids.\n\
             - Never include ids from \"previous_context_readonly\" in your output.\n\
             - Every \"text\" value must be non-empty plain subtitle text with no markdown fences, commentary, XML tags, or template placeholders."
        ),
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
            "You are a professional subtitle editor performing Pass 2 Critique & Refine.\n\
             {mode_desc}\n\
             {language_line}\n\
             Review each Pass-1 \"draft_text\" against the source cue and glossary for accuracy, terminology consistency, natural phrasing, and subtitle conciseness, then output the refined final subtitle for every cue.\n\
             Locked Output Protocol:\n\
             - Return ONLY a single valid JSON object matching this exact schema:\n\
               {{\"critique\":\"<brief review>\",\"items\":[{{\"id\":<integer>,\"text\":\"<refined string>\"}}]}}\n\
             - Preserve a strict 1-to-1 mapping for every input cue id in \"cues\".\n\
             - Never merge, split, drop, reorder, or invent cue ids.\n\
             - Never include ids from \"previous_context_readonly\" in your output.\n\
             - Every \"text\" value must be non-empty plain subtitle text with no markdown fences, commentary, XML tags, or template placeholders."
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
    target_lang: &str,
    batch_cues: &[SubtitleCue],
    prev_context: &[SubtitleCue],
    draft_texts: Option<&HashMap<u32, String>>,
    task_name: &str,
) -> String {
    let prev_json: Vec<Value> = prev_context
        .iter()
        .map(|cue| {
            let mut obj = serde_json::Map::new();
            obj.insert("id".to_string(), json!(cue.id));
            obj.insert("source".to_string(), json!(cue.source_text));
            if let Some(ref target) = cue.target_text {
                obj.insert("target".to_string(), json!(target));
            }
            Value::Object(obj)
        })
        .collect();

    let cues_json: Vec<Value> = batch_cues
        .iter()
        .map(|cue| {
            let mut obj = serde_json::Map::new();
            obj.insert("id".to_string(), json!(cue.id));
            obj.insert("source".to_string(), json!(cue.source_text));
            if matches!(node.io_mode, TransformIoMode::BilingualToTarget) {
                if let Some(ref target) = cue.target_text {
                    obj.insert("target".to_string(), json!(target));
                }
            }
            if let Some(drafts) = draft_texts {
                if let Some(draft) = drafts.get(&cue.id) {
                    obj.insert("draft_text".to_string(), json!(draft));
                }
            }
            Value::Object(obj)
        })
        .collect();

    let mut root = serde_json::Map::new();
    root.insert("task".to_string(), json!(task_name));
    root.insert("io_mode".to_string(), json!(io_mode_label(node.io_mode)));
    root.insert("target_language".to_string(), json!(target_lang.trim()));
    if !prev_json.is_empty() {
        root.insert(
            "previous_context_readonly".to_string(),
            Value::Array(prev_json),
        );
    }
    root.insert("cues".to_string(), Value::Array(cues_json));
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
            assert!(m1[0].content.contains("\"items\""));
            assert!(!m1[0].content.contains("{{"));
            assert!(!m1[0].content.contains("}}"));
            assert_ne!(m1[1].content, m2[1].content);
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
        assert!(r1[0].content.contains("\"items\""));
        assert!(r1[1].content.contains("你好"));
        assert!(r2[1].content.contains("世界"));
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
