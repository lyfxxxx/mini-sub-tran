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
    /// Returns the 4 built-in subtitle style templates with stable i18n keys.
    pub fn builtin_templates() -> Vec<Self> {
        let default_font = default_cjk_font_family();
        vec![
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
                    bold: false,
                    italic: false,
                },
                secondary: TrackStyle {
                    font_name: default_font.to_string(),
                    font_size: 36,
                    primary_color: "#E5E7EB".to_string(),
                    outline_color: "#000000".to_string(),
                    outline_width: 1.6,
                    shadow_depth: 1.0,
                    background_color: None,
                    background_opacity: 0.0,
                    bold: false,
                    italic: false,
                },
            },
            Self {
                id: "style-cinema".to_string(),
                name: "电影黄白双色".to_string(),
                i18n_key: Some("style.template.cinema".to_string()),
                is_builtin: true,
                bilingual_order: BilingualOrder::TargetTop,
                margin_bottom: 54,
                line_spacing: 8,
                alignment: 2,
                primary: TrackStyle {
                    font_name: default_font.to_string(),
                    font_size: 54,
                    primary_color: "#FACC15".to_string(),
                    outline_color: "#000000".to_string(),
                    outline_width: 2.4,
                    shadow_depth: 1.5,
                    background_color: None,
                    background_opacity: 0.0,
                    bold: true,
                    italic: false,
                },
                secondary: TrackStyle {
                    font_name: default_font.to_string(),
                    font_size: 34,
                    primary_color: "#FFFFFF".to_string(),
                    outline_color: "#000000".to_string(),
                    outline_width: 1.8,
                    shadow_depth: 1.0,
                    background_color: None,
                    background_opacity: 0.0,
                    bold: false,
                    italic: false,
                },
            },
            Self {
                id: "style-boxed".to_string(),
                name: "半透明黑底框".to_string(),
                i18n_key: Some("style.template.boxed".to_string()),
                is_builtin: true,
                bilingual_order: BilingualOrder::TargetTop,
                margin_bottom: 44,
                line_spacing: 6,
                alignment: 2,
                primary: TrackStyle {
                    font_name: default_font.to_string(),
                    font_size: 50,
                    primary_color: "#FFFFFF".to_string(),
                    outline_color: "#000000".to_string(),
                    outline_width: 0.0,
                    shadow_depth: 0.0,
                    background_color: Some("#000000".to_string()),
                    background_opacity: 0.65,
                    bold: false,
                    italic: false,
                },
                secondary: TrackStyle {
                    font_name: default_font.to_string(),
                    font_size: 34,
                    primary_color: "#E5E7EB".to_string(),
                    outline_color: "#000000".to_string(),
                    outline_width: 0.0,
                    shadow_depth: 0.0,
                    background_color: Some("#000000".to_string()),
                    background_opacity: 0.65,
                    bold: false,
                    italic: false,
                },
            },
            Self {
                id: "style-minimal".to_string(),
                name: "极简纯字".to_string(),
                i18n_key: Some("style.template.minimal".to_string()),
                is_builtin: true,
                bilingual_order: BilingualOrder::TargetTop,
                margin_bottom: 44,
                line_spacing: 6,
                alignment: 2,
                primary: TrackStyle {
                    font_name: default_font.to_string(),
                    font_size: 48,
                    primary_color: "#FFFFFF".to_string(),
                    outline_color: "#000000".to_string(),
                    outline_width: 1.0,
                    shadow_depth: 2.0,
                    background_color: None,
                    background_opacity: 0.0,
                    bold: false,
                    italic: false,
                },
                secondary: TrackStyle {
                    font_name: default_font.to_string(),
                    font_size: 32,
                    primary_color: "#D1D5DB".to_string(),
                    outline_color: "#000000".to_string(),
                    outline_width: 0.8,
                    shadow_depth: 1.5,
                    background_color: None,
                    background_opacity: 0.0,
                    bold: false,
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
    fn builtin_style_templates_have_four_presets_with_i18n_keys() {
        let templates = SubtitleStyleTemplate::builtin_templates();
        let expected_font = default_cjk_font_family();
        assert_eq!(templates.len(), 4);
        for tpl in &templates {
            assert!(tpl.is_builtin);
            assert!(tpl.i18n_key.is_some());
            assert!(tpl.primary.font_size > tpl.secondary.font_size);
            assert_eq!(tpl.primary.font_name, expected_font);
            assert_eq!(tpl.secondary.font_name, expected_font);
        }
        assert!(templates[2].primary.background_color.is_some());
        assert!(templates[2].primary.background_opacity > 0.0);
    }

    #[test]
    fn default_cjk_font_family_selects_platform_appropriate_defaults() {
        assert_eq!(default_cjk_font_family_for_os("windows"), "Microsoft YaHei");
        assert_eq!(default_cjk_font_family_for_os("macos"), "PingFang SC");
        assert_eq!(default_cjk_font_family_for_os("darwin"), "PingFang SC");
        assert_eq!(default_cjk_font_family_for_os("linux"), "Noto Sans CJK SC");
    }
}
