use serde::{Deserialize, Serialize};

/// Ordering and visibility of bilingual tracks in exported/rendered subtitles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum BilingualOrder {
    #[default]
    TargetTop,
    SourceTop,
    TargetOnly,
    SourceOnly,
}

/// Text subtitle file export format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum ExportFormat {
    Srt,
    #[default]
    Ass,
}

/// Video synthesis output mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum SynthesisMode {
    #[default]
    SoftSubMkv,
    #[serde(rename = "soft_sub_mp4")]
    SoftSubMp4,
    #[serde(rename = "hard_sub_mp4")]
    HardSubMp4,
}

/// Visual styling for either the primary or secondary subtitle track.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct TrackStyle {
    pub font_name: String,
    pub font_size: u32,
    pub primary_color: String,
    pub outline_color: String,
    pub outline_width: f32,
    pub shadow_depth: f32,
    pub background_color: Option<String>,
    pub background_opacity: f32,
    pub bold: bool,
    pub italic: bool,
}

/// Complete bilingual subtitle style template for ASS export, frame preview, and burn-in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct SubtitleStyleTemplate {
    pub id: String,
    pub name: String,
    pub i18n_key: Option<String>,
    pub is_builtin: bool,
    pub bilingual_order: BilingualOrder,
    pub margin_bottom: u32,
    pub line_spacing: u32,
    /// ASS numpad alignment (1..=9, default 2 = bottom center).
    pub alignment: u8,
    pub primary: TrackStyle,
    pub secondary: TrackStyle,
}

/// Returns the platform-preferred default CJK font family name for built-in style templates.
pub fn default_cjk_font_family() -> &'static str {
    default_cjk_font_family_for_os(std::env::consts::OS)
}

fn default_cjk_font_family_for_os(target_os: &str) -> &'static str {
    match target_os.to_ascii_lowercase().as_str() {
        "windows" => "Microsoft YaHei",
        "macos" | "darwin" => "PingFang SC",
        _ => "Noto Sans CJK SC",
    }
}

impl SubtitleStyleTemplate {
    /// Returns the 7 built-in subtitle style templates with stable i18n keys.
    pub fn builtin_templates() -> Vec<Self> {
        let default_font = default_cjk_font_family();
        vec![
            // 1. Classic white text with a black outline.
            Self {
                id: "style-classic".to_string(),
                name: "经典白字黑描边".to_string(),
                i18n_key: Some("style.template.classic".to_string()),
                is_builtin: true,
                bilingual_order: BilingualOrder::TargetTop,
                margin_bottom: 48,
                line_spacing: 6,
                alignment: 2,
                primary: TrackStyle {
                    font_name: default_font.to_string(),
                    font_size: 52,
                    primary_color: "#FFFFFF".to_string(),
                    outline_color: "#000000".to_string(),
                    outline_width: 2.2,
                    shadow_depth: 1.0,
                    background_color: None,
                    background_opacity: 0.0,
                    bold: true,
                    italic: false,
                },
                secondary: TrackStyle {
                    font_name: default_font.to_string(),
                    font_size: 34,
                    primary_color: "#D1D5DB".to_string(),
                    outline_color: "#000000".to_string(),
                    outline_width: 1.6,
                    shadow_depth: 1.0,
                    background_color: None,
                    background_opacity: 0.0,
                    bold: false,
                    italic: false,
                },
            },
            // 2. Cinema yellow primary with an italic light secondary.
            Self {
                id: "style-cinema".to_string(),
                name: "电影黄白双色".to_string(),
                i18n_key: Some("style.template.cinema".to_string()),
                is_builtin: true,
                bilingual_order: BilingualOrder::TargetTop,
                margin_bottom: 56,
                line_spacing: 8,
                alignment: 2,
                primary: TrackStyle {
                    font_name: default_font.to_string(),
                    font_size: 54,
                    primary_color: "#FACC15".to_string(),
                    outline_color: "#111827".to_string(),
                    outline_width: 2.4,
                    shadow_depth: 2.0,
                    background_color: None,
                    background_opacity: 0.0,
                    bold: true,
                    italic: false,
                },
                secondary: TrackStyle {
                    font_name: default_font.to_string(),
                    font_size: 32,
                    primary_color: "#F3F4F6".to_string(),
                    outline_color: "#000000".to_string(),
                    outline_width: 1.4,
                    shadow_depth: 1.5,
                    background_color: None,
                    background_opacity: 0.0,
                    bold: false,
                    italic: true,
                },
            },
            // 3. Podcast-style dark rounded box behind each track.
            Self {
                id: "style-boxed".to_string(),
                name: "播客暗底框".to_string(),
                i18n_key: Some("style.template.boxed".to_string()),
                is_builtin: true,
                bilingual_order: BilingualOrder::TargetTop,
                margin_bottom: 52,
                line_spacing: 12,
                alignment: 2,
                primary: TrackStyle {
                    font_name: default_font.to_string(),
                    font_size: 48,
                    primary_color: "#FFFFFF".to_string(),
                    outline_color: "#111827".to_string(),
                    outline_width: 0.0,
                    shadow_depth: 0.0,
                    background_color: Some("#111827".to_string()),
                    background_opacity: 0.78,
                    bold: true,
                    italic: false,
                },
                secondary: TrackStyle {
                    font_name: default_font.to_string(),
                    font_size: 32,
                    primary_color: "#CBD5E1".to_string(),
                    outline_color: "#111827".to_string(),
                    outline_width: 0.0,
                    shadow_depth: 0.0,
                    background_color: Some("#111827".to_string()),
                    background_opacity: 0.62,
                    bold: false,
                    italic: false,
                },
            },
            // 4. Streaming-service clean minimal look.
            Self {
                id: "style-minimal".to_string(),
                name: "极简清晰".to_string(),
                i18n_key: Some("style.template.minimal".to_string()),
                is_builtin: true,
                bilingual_order: BilingualOrder::TargetTop,
                margin_bottom: 54,
                line_spacing: 10,
                alignment: 2,
                primary: TrackStyle {
                    font_name: default_font.to_string(),
                    font_size: 50,
                    primary_color: "#F8FAFC".to_string(),
                    outline_color: "#000000".to_string(),
                    outline_width: 0.6,
                    shadow_depth: 2.5,
                    background_color: None,
                    background_opacity: 0.0,
                    bold: false,
                    italic: false,
                },
                secondary: TrackStyle {
                    font_name: default_font.to_string(),
                    font_size: 34,
                    primary_color: "#E2E8F0".to_string(),
                    outline_color: "#000000".to_string(),
                    outline_width: 0.4,
                    shadow_depth: 2.0,
                    background_color: None,
                    background_opacity: 0.0,
                    bold: false,
                    italic: false,
                },
            },
            // 5. Broadcast news high-contrast lower third.
            Self {
                id: "style-broadcast".to_string(),
                name: "新闻高对比".to_string(),
                i18n_key: Some("style.template.broadcast".to_string()),
                is_builtin: true,
                bilingual_order: BilingualOrder::TargetTop,
                margin_bottom: 56,
                line_spacing: 8,
                alignment: 2,
                primary: TrackStyle {
                    font_name: default_font.to_string(),
                    font_size: 48,
                    primary_color: "#FDE047".to_string(),
                    outline_color: "#000000".to_string(),
                    outline_width: 1.0,
                    shadow_depth: 0.0,
                    background_color: Some("#0F172A".to_string()),
                    background_opacity: 0.85,
                    bold: true,
                    italic: false,
                },
                secondary: TrackStyle {
                    font_name: default_font.to_string(),
                    font_size: 32,
                    primary_color: "#FFFFFF".to_string(),
                    outline_color: "#000000".to_string(),
                    outline_width: 0.8,
                    shadow_depth: 0.0,
                    background_color: Some("#0F172A".to_string()),
                    background_opacity: 0.75,
                    bold: false,
                    italic: false,
                },
            },
            // 6. Bilingual study: smaller target below the larger source line.
            Self {
                id: "style-bilingual-study".to_string(),
                name: "双语学习".to_string(),
                i18n_key: Some("style.template.bilingual_study".to_string()),
                is_builtin: true,
                bilingual_order: BilingualOrder::SourceTop,
                margin_bottom: 52,
                line_spacing: 10,
                alignment: 2,
                primary: TrackStyle {
                    font_name: default_font.to_string(),
                    font_size: 38,
                    primary_color: "#93C5FD".to_string(),
                    outline_color: "#0F172A".to_string(),
                    outline_width: 0.0,
                    shadow_depth: 0.0,
                    background_color: Some("#0F172A".to_string()),
                    background_opacity: 0.64,
                    bold: false,
                    italic: false,
                },
                secondary: TrackStyle {
                    font_name: default_font.to_string(),
                    font_size: 44,
                    primary_color: "#FFFFFF".to_string(),
                    outline_color: "#0F172A".to_string(),
                    outline_width: 0.0,
                    shadow_depth: 0.0,
                    background_color: Some("#0F172A".to_string()),
                    background_opacity: 0.76,
                    bold: true,
                    italic: false,
                },
            },
            // 7. Vertical short-form clip with a large safe-area margin.
            Self {
                id: "style-vertical-short".to_string(),
                name: "竖屏短视频".to_string(),
                i18n_key: Some("style.template.vertical_short".to_string()),
                is_builtin: true,
                bilingual_order: BilingualOrder::TargetTop,
                margin_bottom: 96,
                line_spacing: 10,
                alignment: 2,
                primary: TrackStyle {
                    font_name: default_font.to_string(),
                    font_size: 56,
                    primary_color: "#FFFFFF".to_string(),
                    outline_color: "#000000".to_string(),
                    outline_width: 2.8,
                    shadow_depth: 2.0,
                    background_color: None,
                    background_opacity: 0.0,
                    bold: true,
                    italic: false,
                },
                secondary: TrackStyle {
                    font_name: default_font.to_string(),
                    font_size: 36,
                    primary_color: "#FDE047".to_string(),
                    outline_color: "#000000".to_string(),
                    outline_width: 2.2,
                    shadow_depth: 1.5,
                    background_color: None,
                    background_opacity: 0.0,
                    bold: true,
                    italic: false,
                },
            },
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_style_templates_have_seven_presets_with_i18n_keys() {
        let templates = SubtitleStyleTemplate::builtin_templates();
        let expected_font = default_cjk_font_family();
        assert_eq!(templates.len(), 7);

        let expected_ids = [
            "style-classic",
            "style-cinema",
            "style-boxed",
            "style-minimal",
            "style-broadcast",
            "style-bilingual-study",
            "style-vertical-short",
        ];
        let expected_i18n_keys = [
            "style.template.classic",
            "style.template.cinema",
            "style.template.boxed",
            "style.template.minimal",
            "style.template.broadcast",
            "style.template.bilingual_study",
            "style.template.vertical_short",
        ];

        for (idx, tpl) in templates.iter().enumerate() {
            let expected_id = expected_ids[idx];
            let expected_key = expected_i18n_keys[idx];
            assert!(tpl.is_builtin);
            assert_eq!(tpl.id, expected_id);
            assert_eq!(tpl.i18n_key.as_deref(), Some(expected_key));
            assert_eq!(tpl.primary.font_name, expected_font);
            assert_eq!(tpl.secondary.font_name, expected_font);
            for track in [&tpl.primary, &tpl.secondary] {
                assert!(
                    (0.0..=1.0).contains(&track.background_opacity),
                    "{} background_opacity must stay within 0.0..=1.0",
                    tpl.id
                );
            }
            // Target-top presets render the primary track larger; `SourceTop` study style
            // deliberately renders the (larger) source line as the secondary track.
            match tpl.bilingual_order {
                BilingualOrder::SourceTop => {
                    assert!(tpl.secondary.font_size >= tpl.primary.font_size);
                }
                _ => assert!(tpl.primary.font_size > tpl.secondary.font_size),
            }
        }

        let boxed = templates
            .iter()
            .find(|tpl| tpl.id == "style-boxed")
            .unwrap();
        assert_eq!(boxed.primary.background_color.as_deref(), Some("#111827"));
        assert!(boxed.primary.background_opacity > 0.0);

        let study = templates
            .iter()
            .find(|tpl| tpl.id == "style-bilingual-study")
            .unwrap();
        assert_eq!(study.bilingual_order, BilingualOrder::SourceTop);
        assert_eq!(study.secondary.font_size, 44);
        assert_eq!(study.primary.font_size, 38);

        let vertical = templates
            .iter()
            .find(|tpl| tpl.id == "style-vertical-short")
            .unwrap();
        assert_eq!(vertical.margin_bottom, 96);
        assert_eq!(vertical.primary.font_size, 56);
    }

    #[test]
    fn default_cjk_font_family_selects_platform_appropriate_defaults() {
        assert_eq!(default_cjk_font_family_for_os("windows"), "Microsoft YaHei");
        assert_eq!(default_cjk_font_family_for_os("macos"), "PingFang SC");
        assert_eq!(default_cjk_font_family_for_os("darwin"), "PingFang SC");
        assert_eq!(default_cjk_font_family_for_os("linux"), "Noto Sans CJK SC");
    }
}
