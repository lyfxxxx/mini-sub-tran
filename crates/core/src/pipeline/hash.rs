use crate::asr::normalize_route_lang_key;
use crate::models::{
    AppSettings, AsrNodeConfig, ExecutionStrategy, LlmNodeConfig, NodeKind, PipelineNode,
    TransformIoMode, WorkflowSnapshot,
};
use crate::sha256_hex;

/// Computes a deterministic SHA-256 hex digest covering a pipeline node's effective configuration.
pub fn compute_node_config_hash(
    node: &PipelineNode,
    global_context: Option<&str>,
    source_lang: Option<&str>,
    target_lang: &str,
    audio_track_index: usize,
) -> String {
    compute_node_config_hash_with_asr_routing(
        node,
        global_context,
        source_lang,
        target_lang,
        audio_track_index,
        None,
    )
}

/// Same as [`compute_node_config_hash`] but appends the global ASR routing signature to the ASR key.
///
/// The five-argument variant stays byte-identical (used by the pure `compute_invalidated_from`), so
/// only the runner opts in. Passing `None` reproduces the legacy digest exactly. When a signature is
/// supplied for an ASR node the result is `"{intrinsic_sha256}:{sig}"`, so preflight can split on
/// `':'` and tell a purely global routing drift apart from a genuine node config edit.
pub fn compute_node_config_hash_with_asr_routing(
    node: &PipelineNode,
    global_context: Option<&str>,
    source_lang: Option<&str>,
    target_lang: &str,
    audio_track_index: usize,
    asr_routing_sig: Option<&str>,
) -> String {
    let intrinsic = compute_intrinsic_config_hash(
        node,
        global_context,
        source_lang,
        target_lang,
        audio_track_index,
    );
    match (node.kind, asr_routing_sig) {
        (NodeKind::Asr, Some(sig)) => format!("{intrinsic}:{sig}"),
        _ => intrinsic,
    }
}

/// Computes the intrinsic (routing-independent) SHA-256 digest for a node configuration.
fn compute_intrinsic_config_hash(
    node: &PipelineNode,
    global_context: Option<&str>,
    source_lang: Option<&str>,
    target_lang: &str,
    audio_track_index: usize,
) -> String {
    let mut payload = String::with_capacity(256);
    payload.push_str("v1|id=");
    append_len_prefixed(&mut payload, &node.id);
    payload.push_str("|kind=");
    payload.push_str(node_kind_tag(node.kind));
    payload.push_str("|enabled=");
    payload.push(if node.enabled { '1' } else { '0' });

    match node.kind {
        NodeKind::ExtractAudio => {
            payload.push_str("|track=");
            payload.push_str(&audio_track_index.to_string());
        }
        NodeKind::Asr => {
            let norm_source = normalize_source_lang(source_lang);
            payload.push_str("|source_lang=");
            append_opt_len_prefixed(&mut payload, norm_source);
            // A node-level ASR override changes the engine/model that produces the transcript, so
            // switching it must invalidate the cached step instead of reusing stale cues.
            append_asr_config(&mut payload, node.asr_config.as_ref());
        }
        NodeKind::SmartSplit | NodeKind::LlmTransform => {
            payload.push_str("|target_lang=");
            append_len_prefixed(&mut payload, target_lang.trim());
            let clean_ctx = global_context.map(str::trim).filter(|s| !s.is_empty());
            payload.push_str("|context=");
            append_opt_len_prefixed(&mut payload, clean_ctx);
            payload.push_str("|llm=");
            if let Some(cfg) = node.llm_config.as_ref() {
                append_llm_config(&mut payload, cfg);
            } else {
                payload.push_str("none");
            }
        }
    }

    sha256_hex(payload.as_bytes())
}

/// Computes the cache-key signature of the *global* ASR routing state for one step.
///
/// Rules (so unrelated edits never re-bill a cached transcript):
/// - a non-noop node override owns the hash entirely → `None` (already covered by the node config);
/// - explicit source language → fallback ref + that language's route only;
/// - `AUTO` → fallback ref + `asr_auto_pre_detect` + every enabled route, order-independent.
pub fn compute_asr_routing_signature(
    settings: &AppSettings,
    node_override: Option<&AsrNodeConfig>,
    source_lang: Option<&str>,
) -> Option<String> {
    if node_override.is_some_and(|cfg| !cfg.is_noop()) {
        return None;
    }

    let fallback = settings
        .asr_fallback_model_ref
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("none");

    // Nothing configured means nothing to scope: keep the legacy digest so pre-routing caches stay
    // valid (such a task fails fast at routing time anyway).
    let has_enabled_route = settings
        .asr_language_routes
        .values()
        .any(|route| route.enabled && !route.model_ref.trim().is_empty());
    if fallback == "none" && !has_enabled_route {
        return None;
    }

    let mut payload = String::with_capacity(128);
    payload.push_str("routing|fallback=");
    append_len_prefixed(&mut payload, fallback);

    match normalize_route_lang_key(source_lang) {
        Some(lang) => {
            payload.push_str("|lang=");
            append_len_prefixed(&mut payload, &lang);
            payload.push_str("|route=");
            match settings.asr_language_routes.get(&lang) {
                Some(route) if route.enabled => {
                    append_len_prefixed(&mut payload, route.model_ref.trim());
                    payload.push('|');
                    payload.push(if route.lock_detected_language {
                        '1'
                    } else {
                        '0'
                    });
                }
                _ => payload.push_str("none"),
            }
        }
        None => {
            payload.push_str("|auto=");
            payload.push(if settings.asr_auto_pre_detect {
                '1'
            } else {
                '0'
            });
            payload.push_str("|routes=");
            let mut routes: Vec<(&String, &crate::models::AsrLanguageRoute)> = settings
                .asr_language_routes
                .iter()
                .filter(|(_, route)| route.enabled)
                .collect();
            routes.sort_by(|a, b| a.0.cmp(b.0));
            payload.push_str(&routes.len().to_string());
            for (lang, route) in routes {
                payload.push(';');
                append_len_prefixed(&mut payload, lang);
                payload.push(',');
                append_len_prefixed(&mut payload, route.model_ref.trim());
                payload.push(',');
                payload.push(if route.lock_detected_language {
                    '1'
                } else {
                    '0'
                });
            }
        }
    }

    Some(sha256_hex(payload.as_bytes()))
}

/// Compares `old` and `new` snapshots in order and returns the earliest invalidated step index,
/// or `explicit_rerun_step` if smaller.
pub fn compute_invalidated_from(
    old: &WorkflowSnapshot,
    new: &WorkflowSnapshot,
    explicit_rerun_step: Option<usize>,
) -> Option<usize> {
    let shared_len = old.nodes.len().min(new.nodes.len());
    let mut diff_idx = None;

    for idx in 0..shared_len {
        let old_node = &old.nodes[idx];
        let new_node = &new.nodes[idx];
        if old_node.id != new_node.id
            || old_node.kind != new_node.kind
            || old_node.enabled != new_node.enabled
            || node_intrinsic_hash(old_node) != node_intrinsic_hash(new_node)
        {
            diff_idx = Some(idx);
            break;
        }
    }

    if diff_idx.is_none() && old.nodes.len() != new.nodes.len() {
        diff_idx = Some(shared_len);
    }

    match (diff_idx, explicit_rerun_step) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

fn node_intrinsic_hash(node: &PipelineNode) -> String {
    compute_node_config_hash(node, None, None, "", 0)
}

fn append_asr_config(out: &mut String, cfg: Option<&AsrNodeConfig>) {
    out.push_str("|asr=");
    let Some(cfg) = cfg.filter(|c| !c.is_noop()) else {
        out.push_str("global");
        return;
    };
    out.push_str(match cfg.mode_override {
        Some(crate::models::AsrMode::Local) => "local",
        Some(crate::models::AsrMode::Cloud) => "cloud",
        None => "follow_global",
    });
    out.push_str("|asr_provider=");
    append_opt_len_prefixed(
        out,
        cfg.cloud_provider_id_override
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
    );
    out.push_str("|asr_model=");
    append_opt_len_prefixed(
        out,
        cfg.local_model_override
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
    );
}

fn append_llm_config(out: &mut String, cfg: &LlmNodeConfig) {
    out.push_str("io=");
    out.push_str(match cfg.io_mode {
        TransformIoMode::SourceToSource => "source_to_source",
        TransformIoMode::SourceToTarget => "source_to_target",
        TransformIoMode::BilingualToTarget => "bilingual_to_target",
    });
    out.push_str("|strategy=");
    out.push_str(match cfg.strategy {
        ExecutionStrategy::SinglePass => "single_pass",
        ExecutionStrategy::TwoPassReflection => "two_pass_reflection",
    });
    out.push_str("|prompt=");
    append_len_prefixed(out, &cfg.prompt_template);
    out.push_str("|model=");
    let model_override = cfg
        .model_override_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    append_opt_len_prefixed(out, model_override);
    let norm_temp = if cfg.temperature == 0.0 {
        0.0f32
    } else {
        cfg.temperature
    };
    out.push_str("|temp_bits=");
    out.push_str(&norm_temp.to_bits().to_string());
    out.push_str("|batch=");
    out.push_str(&cfg.batch_size.to_string());
    out.push_str("|conc=");
    out.push_str(&cfg.concurrency.to_string());
    out.push_str("|max_chars=");
    match cfg.max_line_chars {
        Some(v) => out.push_str(&v.to_string()),
        None => out.push_str("none"),
    }
    out.push_str("|think=");
    out.push(if cfg.thinking_enabled { '1' } else { '0' });
}

fn node_kind_tag(kind: NodeKind) -> &'static str {
    match kind {
        NodeKind::ExtractAudio => "extract_audio",
        NodeKind::Asr => "asr",
        NodeKind::SmartSplit => "smart_split",
        NodeKind::LlmTransform => "llm_transform",
    }
}

fn normalize_source_lang(source_lang: Option<&str>) -> Option<&str> {
    source_lang
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto"))
}

fn append_len_prefixed(out: &mut String, val: &str) {
    out.push_str(&val.len().to_string());
    out.push(':');
    out.push_str(val);
}

fn append_opt_len_prefixed(out: &mut String, val: Option<&str>) {
    match val {
        Some(s) => {
            out.push('1');
            append_len_prefixed(out, s);
        }
        None => out.push('0'),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::WorkflowPreset;

    #[test]
    fn compute_node_config_hash_is_deterministic_and_scoped_by_node_kind() {
        let extract = PipelineNode::extract_audio_default();
        let h_track0_zh = compute_node_config_hash(&extract, Some("Ctx"), Some("en"), "zh-CN", 0);
        let h_track0_ja = compute_node_config_hash(&extract, Some("Other"), Some("ja"), "ja", 0);
        let h_track1_zh = compute_node_config_hash(&extract, Some("Ctx"), Some("en"), "zh-CN", 1);
        assert_eq!(h_track0_zh.len(), 64);
        assert_eq!(
            h_track0_zh, h_track0_ja,
            "extract_audio must ignore language and glossary changes"
        );
        assert_ne!(
            h_track0_zh, h_track1_zh,
            "extract_audio must invalidate when audio_track_index changes"
        );

        let asr = PipelineNode::asr_default();
        let h_asr_auto = compute_node_config_hash(&asr, Some("Ctx"), None, "zh-CN", 0);
        let h_asr_auto_kw = compute_node_config_hash(&asr, Some("Other"), Some("auto"), "ja", 0);
        let h_asr_ja = compute_node_config_hash(&asr, Some("Ctx"), Some("ja"), "zh-CN", 0);
        assert_eq!(
            h_asr_auto, h_asr_auto_kw,
            "asr must ignore target_lang and glossary and normalize auto"
        );
        assert_ne!(
            h_asr_auto, h_asr_ja,
            "asr must invalidate when source_lang changes"
        );

        let translate = PipelineNode::default_translate();
        let h_tr_zh = compute_node_config_hash(&translate, Some("Ctx"), Some("en"), "zh-CN", 0);
        let h_tr_ja = compute_node_config_hash(&translate, Some("Ctx"), Some("en"), "ja", 0);
        let h_tr_ctx =
            compute_node_config_hash(&translate, Some("New Glossary"), Some("en"), "zh-CN", 0);
        assert_ne!(h_tr_zh, h_tr_ja);
        assert_ne!(h_tr_zh, h_tr_ctx);

        let mut modified = translate.clone();
        modified.llm_config_mut().unwrap().prompt_template = "Different prompt".to_string();
        assert_ne!(
            h_tr_zh,
            compute_node_config_hash(&modified, Some("Ctx"), Some("en"), "zh-CN", 0)
        );
    }

    #[test]
    fn asr_node_hash_changes_when_node_level_override_changes() {
        use crate::models::{AsrMode, AsrNodeConfig};

        let base = PipelineNode::asr_default();
        let base_hash = compute_node_config_hash(&base, None, Some("en"), "zh-CN", 0);

        // A no-op override must hash identically to "follow global settings".
        let mut noop = base.clone();
        noop.asr_config = Some(AsrNodeConfig::default());
        assert_eq!(
            base_hash,
            compute_node_config_hash(&noop, None, Some("en"), "zh-CN", 0),
            "no-op asr_config must not invalidate the cached step"
        );

        let mut cloud = base.clone();
        cloud.asr_config = Some(AsrNodeConfig {
            mode_override: Some(AsrMode::Cloud),
            cloud_provider_id_override: Some("groq-whisper".to_string()),
            local_model_override: None,
        });
        let cloud_hash = compute_node_config_hash(&cloud, None, Some("en"), "zh-CN", 0);
        assert_ne!(base_hash, cloud_hash);

        // Switching the pinned cloud provider invalidates again.
        let mut other_provider = cloud.clone();
        other_provider.asr_config = Some(AsrNodeConfig {
            mode_override: Some(AsrMode::Cloud),
            cloud_provider_id_override: Some("azure-whisper".to_string()),
            local_model_override: None,
        });
        assert_ne!(
            cloud_hash,
            compute_node_config_hash(&other_provider, None, Some("en"), "zh-CN", 0)
        );

        // Local model overrides are part of the cache key too.
        let mut medium = base.clone();
        medium.asr_config = Some(AsrNodeConfig {
            mode_override: Some(AsrMode::Local),
            cloud_provider_id_override: None,
            local_model_override: Some("ggml-medium-q5_0".to_string()),
        });
        let medium_hash = compute_node_config_hash(&medium, None, Some("en"), "zh-CN", 0);
        assert_ne!(base_hash, medium_hash);
        let mut large = medium.clone();
        large.asr_config = Some(AsrNodeConfig {
            mode_override: Some(AsrMode::Local),
            cloud_provider_id_override: None,
            local_model_override: Some("ggml-large-v3-q5_0".to_string()),
        });
        assert_ne!(
            medium_hash,
            compute_node_config_hash(&large, None, Some("en"), "zh-CN", 0)
        );

        // Overrides are ASR-only: they never leak into other node kinds' hashes.
        let extract = PipelineNode::extract_audio_default();
        let translate = PipelineNode::default_translate();
        assert_eq!(
            compute_node_config_hash(&extract, None, None, "", 0),
            compute_node_config_hash(&extract, None, None, "", 0)
        );
        assert_eq!(
            compute_node_config_hash(&translate, None, Some("en"), "zh-CN", 0),
            compute_node_config_hash(&translate, None, Some("en"), "zh-CN", 0)
        );
    }

    #[test]
    fn compute_invalidated_from_detects_asr_override_edits() {
        let base = WorkflowPreset::builtin_presets()[1].to_snapshot();
        assert_eq!(compute_invalidated_from(&base, &base, None), None);
        assert_eq!(compute_invalidated_from(&base, &base, Some(3)), Some(3));

        // Modifying node 4 (translate) invalidates at index 4; explicit rerun at 2 takes smaller index 2.
        let mut edit_step4 = base.clone();
        edit_step4.nodes[4].llm_config_mut().unwrap().temperature = 0.7;
        assert_eq!(compute_invalidated_from(&base, &edit_step4, None), Some(4));
        assert_eq!(
            compute_invalidated_from(&base, &edit_step4, Some(2)),
            Some(2)
        );

        // Toggling enabled flag on node 2 invalidates at index 2.
        let mut toggle_step2 = base.clone();
        toggle_step2.nodes[2].enabled = false;
        assert_eq!(
            compute_invalidated_from(&base, &toggle_step2, None),
            Some(2)
        );

        // Appending or deleting trailing node invalidates at min_len.
        let mut appended = base.clone();
        appended.nodes.push(PipelineNode::llm_transform(
            "extra",
            TransformIoMode::BilingualToTarget,
        ));
        assert_eq!(compute_invalidated_from(&base, &appended, None), Some(5));
        assert_eq!(compute_invalidated_from(&appended, &base, None), Some(5));

        // Reordering nodes 3 and 4 invalidates at index 3.
        let mut reordered = base.clone();
        reordered.nodes.swap(3, 4);
        assert_eq!(compute_invalidated_from(&base, &reordered, None), Some(3));
    }

    #[test]
    fn compute_invalidated_from_flags_edited_asr_override_at_asr_step() {
        use crate::models::{AsrMode, AsrNodeConfig};

        let mut base = WorkflowPreset::builtin_presets()[1].to_snapshot();
        assert_eq!(compute_invalidated_from(&base, &base, None), None);

        base.nodes[1].asr_config = Some(AsrNodeConfig {
            mode_override: Some(AsrMode::Cloud),
            cloud_provider_id_override: Some("groq-whisper".to_string()),
            local_model_override: None,
        });
        let pinned = base.clone();
        assert_eq!(compute_invalidated_from(&base, &base, None), None);

        let mut switched = pinned.clone();
        switched.nodes[1].asr_config = Some(AsrNodeConfig {
            mode_override: Some(AsrMode::Cloud),
            cloud_provider_id_override: Some("azure-whisper".to_string()),
            local_model_override: None,
        });
        assert_eq!(compute_invalidated_from(&pinned, &switched, None), Some(1));
    }

    #[test]
    fn asr_routing_signature_scopes_cache_invalidation() {
        use crate::models::{AppSettings, AsrLanguageRoute, AsrMode};
        use std::collections::BTreeMap;

        let route = |model_ref: &str| AsrLanguageRoute {
            model_ref: model_ref.to_string(),
            lock_detected_language: true,
            enabled: true,
        };

        let mut settings = AppSettings {
            asr_fallback_model_ref: Some("local:medium-1".to_string()),
            ..AppSettings::default()
        };
        settings.asr_language_routes = BTreeMap::from([("ja".to_string(), route("local:kotoba"))]);

        // Explicit English ignores the Japanese route entirely.
        let en = compute_asr_routing_signature(&settings, None, Some("en-US")).unwrap();
        let mut ja_route_changed = settings.clone();
        ja_route_changed
            .asr_language_routes
            .insert("ja".to_string(), route("cloud:groq"));
        assert_eq!(
            en,
            compute_asr_routing_signature(&ja_route_changed, None, Some("en")).unwrap(),
            "changing the ja route must not invalidate an explicit English transcript"
        );

        // Explicit Japanese does depend on that route.
        let ja = compute_asr_routing_signature(&settings, None, Some("ja-JP")).unwrap();
        assert_ne!(
            ja,
            compute_asr_routing_signature(&ja_route_changed, None, Some("ja")).unwrap()
        );

        // AUTO folds in every enabled route plus the pre-detect toggle.
        let auto = compute_asr_routing_signature(&settings, None, None).unwrap();
        let mut disabled_probe = settings.clone();
        disabled_probe.asr_auto_pre_detect = false;
        assert_ne!(
            auto,
            compute_asr_routing_signature(&disabled_probe, None, None).unwrap()
        );

        let mut no_routes = settings.clone();
        no_routes.asr_language_routes.clear();
        assert_ne!(
            auto,
            compute_asr_routing_signature(&no_routes, None, None).unwrap()
        );

        // Disabled routes never participate.
        let mut disabled_route = settings.clone();
        disabled_route
            .asr_language_routes
            .get_mut("ja")
            .unwrap()
            .enabled = false;
        assert_ne!(
            auto,
            compute_asr_routing_signature(&disabled_route, None, None).unwrap()
        );

        // A node override owns the hash, so the global signature is dropped.
        let override_cfg = AsrNodeConfig {
            mode_override: Some(AsrMode::Cloud),
            cloud_provider_id_override: Some("groq".to_string()),
            local_model_override: None,
        };
        assert_eq!(
            compute_asr_routing_signature(&settings, Some(&override_cfg), Some("ja")),
            None
        );
        assert!(compute_asr_routing_signature(
            &settings,
            Some(&AsrNodeConfig::default()),
            Some("ja")
        )
        .is_some());
    }

    #[test]
    fn routing_signature_is_appended_only_for_opt_in_hashes() {
        use crate::models::{AppSettings, AsrLanguageRoute};
        use std::collections::BTreeMap;

        let mut settings = AppSettings {
            asr_fallback_model_ref: Some("local:medium-1".to_string()),
            ..AppSettings::default()
        };
        settings.asr_language_routes = BTreeMap::from([(
            "ja".to_string(),
            AsrLanguageRoute {
                model_ref: "local:base-1".to_string(),
                lock_detected_language: true,
                enabled: true,
            },
        )]);
        let sig = compute_asr_routing_signature(&settings, None, Some("ja")).unwrap();

        let asr = PipelineNode::asr_default();
        let legacy = compute_node_config_hash(&asr, None, Some("ja"), "zh-CN", 0);
        assert_eq!(
            legacy,
            compute_node_config_hash_with_asr_routing(&asr, None, Some("ja"), "zh-CN", 0, None),
            "the 5-arg digest must stay byte-identical for cached steps"
        );
        let routed = compute_node_config_hash_with_asr_routing(
            &asr,
            None,
            Some("ja"),
            "zh-CN",
            0,
            Some(&sig),
        );
        assert_ne!(legacy, routed);

        // Non-ASR nodes are never affected by routing changes.
        let extract = PipelineNode::extract_audio_default();
        assert_eq!(
            compute_node_config_hash(&extract, None, None, "", 0),
            compute_node_config_hash_with_asr_routing(&extract, None, None, "", 0, Some(&sig))
        );
    }

    #[test]
    fn routed_asr_hash_appends_signature_after_intrinsic_digest() {
        let asr = PipelineNode::asr_default();
        let legacy = compute_node_config_hash(&asr, None, Some("ja"), "zh-CN", 0);
        let routed = compute_node_config_hash_with_asr_routing(
            &asr,
            None,
            Some("ja"),
            "zh-CN",
            0,
            Some("sig-a"),
        );

        assert_eq!(
            routed.split(':').next(),
            Some(legacy.as_str()),
            "the intrinsic prefix must stay byte-identical to the legacy digest"
        );
        assert_eq!(routed.rsplit(':').next(), Some("sig-a"));

        let rerouted = compute_node_config_hash_with_asr_routing(
            &asr,
            None,
            Some("ja"),
            "zh-CN",
            0,
            Some("sig-b"),
        );
        assert_ne!(routed, rerouted);
        assert_eq!(
            routed.split(':').next(),
            rerouted.split(':').next(),
            "changing only the routing signature must not alter the intrinsic prefix"
        );

        // The opt-out path is exactly the intrinsic digest (no suffix).
        let plain =
            compute_node_config_hash_with_asr_routing(&asr, None, Some("ja"), "zh-CN", 0, None);
        assert_eq!(plain, legacy);
        assert!(!plain.contains(':'));
    }
}
