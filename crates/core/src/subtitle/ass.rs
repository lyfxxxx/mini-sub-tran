use crate::models::{
    BilingualOrder, SubtitleCue, SubtitleDocument, SubtitleStyleTemplate, TrackStyle,
};
use std::fmt::Write;

/// Converts a CSS hex color (`#RRGGBB`, `#RGB`, or `#RRGGBBAA`) and opacity (`0.0..=1.0`)
/// into ASS `&HAABBGGRR` format, where ASS alpha `00` is opaque and `FF` is transparent.
pub fn css_hex_to_ass_color(hex: &str, alpha_opacity_0_to_1: f32) -> String {
    let base_opacity = if alpha_opacity_0_to_1.is_nan() {
        1.0
    } else {
        alpha_opacity_0_to_1.clamp(0.0, 1.0)
    };

    let (r, g, b, hex_alpha) = parse_css_hex_rgb(hex).unwrap_or((255, 255, 255, 1.0));
    let combined_opacity = (base_opacity * hex_alpha).clamp(0.0, 1.0);
    let ass_alpha = ((1.0 - combined_opacity) * 255.0).round() as u8;
    format!("&H{ass_alpha:02X}{b:02X}{g:02X}{r:02X}")
}

/// Escapes raw subtitle text for safe insertion into an ASS `Dialogue` `Text` field.
///
/// Escapes `{`, `}`, `\`, strips NUL bytes, and converts `\r\n`, `\r`, and `\n` to `\N`.
/// Preserves all multi-byte UTF-8 CJK and Emoji characters intact.
pub fn escape_ass_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();

    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push_str(r"\N");
            }
            '\n' => out.push_str(r"\N"),
            '{' => out.push_str(r"\{"),
            '}' => out.push_str(r"\}"),
            '\\' => {
                // Separate literal backslashes from ASS escape letters (\N, \n, \h, \{, \})
                // using a zero-width space so libass renders the literal backslash without
                // interpreting a line break or override sequence.
                out.push('\\');
                out.push('\u{200B}');
            }
            '\0' => {}
            other => out.push(other),
        }
    }

    out
}

/// Serializes a `SubtitleDocument` and `SubtitleStyleTemplate` into an ASS v4+ script.
pub fn serialize_ass(
    doc: &SubtitleDocument,
    style: &SubtitleStyleTemplate,
    play_res_x: u32,
    play_res_y: u32,
) -> String {
    let res_x = play_res_x.max(1);
    let res_y = play_res_y.max(1);
    let horizontal_margin = (res_x / 32).max(20);
    let alignment = style.alignment.clamp(1, 9);

    let mut out = String::new();
    let _ = writeln!(
        &mut out,
        "[Script Info]\n\
ScriptType: v4.00+\n\
PlayResX: {res_x}\n\
PlayResY: {res_y}\n\
WrapStyle: 0\n\
ScaledBorderAndShadow: yes\n\
\n\
[V4+ Styles]\n\
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding"
    );

    let _ = writeln!(
        &mut out,
        "{}",
        format_ass_style_line(
            "Primary",
            &style.primary,
            alignment,
            horizontal_margin,
            style.margin_bottom,
        )
    );
    let _ = writeln!(
        &mut out,
        "{}",
        format_ass_style_line(
            "Secondary",
            &style.secondary,
            alignment,
            horizontal_margin,
            style.margin_bottom,
        )
    );

    let _ = writeln!(
        &mut out,
        "\n[Events]\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text"
    );

    for cue in &doc.cues {
        if let Some((style_name, text)) = format_ass_dialogue_text(cue, style.bilingual_order) {
            let start = format_ass_timestamp(cue.start_ms);
            let end = format_ass_timestamp(cue.end_ms);
            let _ = writeln!(
                &mut out,
                "Dialogue: 0,{start},{end},{style_name},,0,0,0,,{text}"
            );
        }
    }

    out
}

fn format_ass_style_line(
    name: &str,
    track: &TrackStyle,
    alignment: u8,
    margin_lr: u32,
    margin_v: u32,
) -> String {
    let font_name = sanitize_ass_style_field(&track.font_name);
    let primary_colour = css_hex_to_ass_color(&track.primary_color, 1.0);
    let secondary_colour = primary_colour.clone();

    let (border_style, outline_colour, back_colour, outline, shadow) = match (
        track.background_color.as_deref(),
        track.background_opacity > 0.0,
    ) {
        (Some(bg_hex), true) => {
            let box_colour = css_hex_to_ass_color(bg_hex, track.background_opacity);
            // libass uses OutlineColour + non-zero Outline padding to draw BorderStyle=3 boxes.
            let box_padding = if track.outline_width > 0.0 {
                track.outline_width
            } else {
                (track.font_size as f32 * 0.14).max(4.0)
            };
            (
                3,
                box_colour.clone(),
                box_colour,
                box_padding,
                track.shadow_depth.max(0.0),
            )
        }
        _ => (
            1,
            css_hex_to_ass_color(&track.outline_color, 1.0),
            css_hex_to_ass_color(&track.outline_color, 0.5),
            track.outline_width.max(0.0),
            track.shadow_depth.max(0.0),
        ),
    };

    let bold = if track.bold { -1 } else { 0 };
    let italic = if track.italic { -1 } else { 0 };

    format!(
        "Style: {name},{font_name},{},{primary_colour},{secondary_colour},{outline_colour},{back_colour},{bold},{italic},0,0,100,100,0,0,{border_style},{outline:.2},{shadow:.2},{alignment},{margin_lr},{margin_lr},{margin_v},1",
        track.font_size.max(1)
    )
}

fn sanitize_ass_style_field(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| match c {
            ',' | '\r' | '\n' => ' ',
            other => other,
        })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "Sans".to_string()
    } else {
        trimmed.to_string()
    }
}

fn format_ass_dialogue_text(
    cue: &SubtitleCue,
    order: BilingualOrder,
) -> Option<(&'static str, String)> {
    let source = if cue.source_text.trim().is_empty() {
        None
    } else {
        Some(escape_ass_text(cue.source_text.trim()))
    };
    let target = cue
        .target_text
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(escape_ass_text);

    // Keep untranslated cues single-line instead of rendering the same sentence twice.
    let target = if matches!(order, BilingualOrder::TargetTop | BilingualOrder::SourceTop) {
        target.filter(|t| source.as_deref().is_none_or(|s| !same_cue_text(t, s)))
    } else {
        target
    };

    match order {
        BilingualOrder::TargetTop => match (target, source) {
            (Some(t), Some(s)) => Some(("Primary", format!("{t}\\N{{\\rSecondary}}{s}"))),
            (Some(t), None) => Some(("Primary", t)),
            (None, Some(s)) => Some(("Primary", s)),
            (None, None) => None,
        },
        BilingualOrder::SourceTop => match (source, target) {
            (Some(s), Some(t)) => Some(("Secondary", format!("{s}\\N{{\\rPrimary}}{t}"))),
            (Some(s), None) => Some(("Primary", s)),
            (None, Some(t)) => Some(("Primary", t)),
            (None, None) => None,
        },
        BilingualOrder::TargetOnly => target.map(|t| ("Primary", t)),
        BilingualOrder::SourceOnly => source.map(|s| ("Primary", s)),
    }
}

fn same_cue_text(a: &str, b: &str) -> bool {
    let norm = |raw: &str| {
        raw.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    };
    norm(a) == norm(b)
}

fn format_ass_timestamp(ms: u64) -> String {
    let total_centis = (ms + 5) / 10;
    let centis = total_centis % 100;
    let total_secs = total_centis / 100;
    let seconds = total_secs % 60;
    let total_mins = total_secs / 60;
    let minutes = total_mins % 60;
    let hours = total_mins / 60;
    format!("{hours}:{minutes:02}:{seconds:02}.{centis:02}")
}

fn parse_css_hex_rgb(hex: &str) -> Option<(u8, u8, u8, f32)> {
    let cleaned = hex.trim().strip_prefix('#').unwrap_or_else(|| hex.trim());
    if !cleaned.is_ascii() {
        return None;
    }
    match cleaned.len() {
        3 => {
            let bytes = cleaned.as_bytes();
            let r = parse_nibble(bytes[0])? * 17;
            let g = parse_nibble(bytes[1])? * 17;
            let b = parse_nibble(bytes[2])? * 17;
            Some((r, g, b, 1.0))
        }
        6 => {
            let r = u8::from_str_radix(&cleaned[0..2], 16).ok()?;
            let g = u8::from_str_radix(&cleaned[2..4], 16).ok()?;
            let b = u8::from_str_radix(&cleaned[4..6], 16).ok()?;
            Some((r, g, b, 1.0))
        }
        8 => {
            let r = u8::from_str_radix(&cleaned[0..2], 16).ok()?;
            let g = u8::from_str_radix(&cleaned[2..4], 16).ok()?;
            let b = u8::from_str_radix(&cleaned[4..6], 16).ok()?;
            let a = u8::from_str_radix(&cleaned[6..8], 16).ok()?;
            Some((r, g, b, f32::from(a) / 255.0))
        }
        _ => None,
    }
}

fn parse_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{BilingualOrder, SubtitleDocument, SubtitleStyleTemplate};

    #[test]
    fn ass_escapes_braces_and_newlines_and_emits_two_styles_with_play_res() {
        let mut doc = SubtitleDocument::sample_two_cues();
        doc.cues[0].source_text = "Use {braces}\nand \\N safely".into();
        let style = SubtitleStyleTemplate::builtin_templates()[0].clone();
        let ass = serialize_ass(&doc, &style, 1920, 1080);
        assert!(ass.contains("PlayResX: 1920"));
        assert!(ass.contains("PlayResY: 1080"));
        assert!(ass.contains("Style: Primary,"));
        assert!(ass.contains("Style: Secondary,"));
        assert!(!ass.contains("Use {braces}"));
        assert!(ass.contains(r"Use \{braces\}\Nand "));
    }

    #[test]
    fn css_hex_to_ass_color_converts_bgr_order_and_inverted_alpha() {
        assert_eq!(css_hex_to_ass_color("#FF8800", 1.0), "&H000088FF");
        assert_eq!(css_hex_to_ass_color("#000000", 0.5), "&H80000000");
        assert_eq!(css_hex_to_ass_color("#FFFFFF", 0.0), "&HFFFFFFFF");
        assert_eq!(css_hex_to_ass_color("123456", 1.0), "&H00563412");
        assert_eq!(css_hex_to_ass_color("#f80", 1.0), "&H000088FF");
    }

    #[test]
    fn css_hex_to_ass_color_falls_back_safely_on_non_ascii_input() {
        assert_eq!(css_hex_to_ass_color("你好", 1.0), "&H00FFFFFF");
        assert_eq!(css_hex_to_ass_color("你好ab", 0.5), "&H80FFFFFF");
        assert_eq!(css_hex_to_ass_color("#你好a", 0.0), "&HFFFFFFFF");
        assert_eq!(css_hex_to_ass_color("#你", 1.0), "&H00FFFFFF");
    }

    #[test]
    fn escape_ass_text_preserves_cjk_and_emoji_and_escapes_control_sequences() {
        let raw = "你好世界 🎬🔥\r\nKeep {tag} & \\N and \\n safe";
        let escaped = escape_ass_text(raw);
        assert!(escaped.contains("你好世界 🎬🔥\\N"));
        assert!(escaped.contains(r"\{tag\}"));
        assert!(!escaped.contains('\r'));
        assert!(!escaped.contains('\n'));
        assert!(!escaped.contains("and \\N"));
        assert!(!escaped.contains("and \\n"));
    }

    #[test]
    fn ass_supports_bilingual_orders_and_boxed_style_template() {
        let doc = SubtitleDocument::sample_two_cues();
        let mut style = SubtitleStyleTemplate::builtin_templates()[2].clone();
        assert!(style.primary.background_color.is_some());

        let boxed_ass = serialize_ass(&doc, &style, 1280, 720);
        assert!(boxed_ass.contains("&H59000000"));
        assert!(boxed_ass.contains(",3,"));

        style.bilingual_order = BilingualOrder::SourceTop;
        let source_top = serialize_ass(&doc, &style, 1920, 1080);
        let dialogue_line = source_top
            .lines()
            .find(|line| line.starts_with("Dialogue:") && line.contains("Hello world"))
            .unwrap();
        assert!(
            dialogue_line.find("Hello world").unwrap() < dialogue_line.find("你好世界").unwrap()
        );

        style.bilingual_order = BilingualOrder::SourceOnly;
        let source_only = serialize_ass(&doc, &style, 1920, 1080);
        assert!(source_only.contains("Hello world"));
        assert!(!source_only.contains("你好世界"));

        style.bilingual_order = BilingualOrder::TargetOnly;
        let target_only = serialize_ass(&doc, &style, 1920, 1080);
        assert!(target_only.contains("你好世界"));
        assert!(!target_only.contains("Hello world"));
    }
}
