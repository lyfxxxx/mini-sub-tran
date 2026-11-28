use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const MAX_FONT_SCAN_DEPTH: usize = 4;

/// Metadata describing a discovered system font file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct SystemFont {
    pub family: String,
    pub path: PathBuf,
    pub supports_cjk_hint: bool,
}

/// Discovers installed system fonts across platform font directories.
pub fn detect_system_fonts() -> Vec<SystemFont> {
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        if let Some(fonts) = detect_fonts_via_fc_list() {
            if !fonts.is_empty() {
                return fonts;
            }
        }
    }

    detect_fonts_in_dirs(&platform_font_dirs())
}

/// Resolves the preferred CJK-capable system font for the current operating system.
pub fn resolve_default_cjk_font() -> Option<SystemFont> {
    let fonts = detect_system_fonts();
    select_default_cjk_font(&fonts, std::env::consts::OS)
}

pub(crate) fn font_from_path(path: &Path) -> Option<SystemFont> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    if !matches!(ext.as_str(), "ttf" | "otf" | "ttc") {
        return None;
    }

    let file_name = path.file_name()?.to_str()?;
    let stem = path.file_stem()?.to_str()?;
    let (family, supports_cjk_hint) = classify_font_name(file_name, stem)?;

    Some(SystemFont {
        family,
        path: path.to_path_buf(),
        supports_cjk_hint,
    })
}

pub(crate) fn detect_fonts_in_dirs(dirs: &[PathBuf]) -> Vec<SystemFont> {
    let mut collected = Vec::new();
    let mut stack: Vec<(PathBuf, usize)> = dirs
        .iter()
        .filter(|dir| dir.is_dir())
        .map(|dir| (dir.clone(), 0))
        .collect();

    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            let entry_path = entry.path();
            if file_type.is_symlink() {
                if entry_path.is_file() {
                    if let Some(font) = font_from_path(&entry_path) {
                        collected.push(font);
                    }
                }
                continue;
            }
            if file_type.is_dir() {
                if depth < MAX_FONT_SCAN_DEPTH {
                    stack.push((entry_path, depth + 1));
                }
                continue;
            }
            if file_type.is_file() {
                if let Some(font) = font_from_path(&entry_path) {
                    collected.push(font);
                }
            }
        }
    }

    dedup_and_sort_fonts(collected)
}

pub(crate) fn select_default_cjk_font(fonts: &[SystemFont], target_os: &str) -> Option<SystemFont> {
    let priorities: &[&str] = match target_os.to_ascii_lowercase().as_str() {
        "windows" => &["Microsoft YaHei", "SimHei", "DengXian", "SimSun"],
        "macos" | "darwin" => &["PingFang SC", "Hiragino Sans GB", "STHeiti"],
        _ => &[
            "Noto Sans CJK SC",
            "WenQuanYi Micro Hei",
            "Droid Sans Fallback",
        ],
    };

    for preferred in priorities {
        if let Some(found) = fonts
            .iter()
            .find(|font| font.family.eq_ignore_ascii_case(preferred))
        {
            return Some(found.clone());
        }
    }

    for preferred in priorities {
        let preferred_lower = preferred.to_ascii_lowercase();
        if let Some(found) = fonts
            .iter()
            .find(|font| font.family.to_ascii_lowercase().contains(&preferred_lower))
        {
            return Some(found.clone());
        }
    }

    fonts.iter().find(|font| font.supports_cjk_hint).cloned()
}

#[cfg_attr(any(target_os = "windows", target_os = "macos"), allow(dead_code))]
pub(crate) fn parse_fc_list_output(stdout: &str) -> Vec<SystemFont> {
    let mut collected = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some((file_part, family_part)) = trimmed.split_once('\t') else {
            continue;
        };
        let path = PathBuf::from(file_part.trim());
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            continue;
        };
        if !matches!(ext.to_ascii_lowercase().as_str(), "ttf" | "otf" | "ttc") {
            continue;
        }

        let family_candidates: Vec<&str> = family_part
            .split(',')
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .collect();
        if family_candidates.is_empty() {
            continue;
        }

        let chosen_family = pick_preferred_fc_family(&family_candidates);
        let supports_cjk_hint = family_candidates.iter().any(|name| has_cjk_hint(name))
            || font_from_path(&path)
                .map(|f| f.supports_cjk_hint)
                .unwrap_or(false);

        collected.push(SystemFont {
            family: chosen_family.to_string(),
            path,
            supports_cjk_hint,
        });
    }

    dedup_and_sort_fonts(collected)
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn detect_fonts_via_fc_list() -> Option<Vec<SystemFont>> {
    let output = std::process::Command::new("fc-list")
        .stdin(std::process::Stdio::null())
        .args(["-f", "%{file}\t%{family}\n"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = std::str::from_utf8(&output.stdout).ok()?;
    Some(parse_fc_list_output(stdout))
}

#[cfg_attr(any(target_os = "windows", target_os = "macos"), allow(dead_code))]
fn pick_preferred_fc_family<'a>(candidates: &[&'a str]) -> &'a str {
    const PREFERRED: &[&str] = &[
        "Noto Sans CJK SC",
        "WenQuanYi Micro Hei",
        "Droid Sans Fallback",
        "Noto Serif CJK SC",
        "WenQuanYi Zen Hei",
        "Source Han Sans SC",
    ];
    for preferred in PREFERRED {
        if let Some(&matched) = candidates
            .iter()
            .find(|candidate| candidate.eq_ignore_ascii_case(preferred))
        {
            return matched;
        }
    }
    candidates[0]
}

fn platform_font_dirs() -> Vec<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        let mut dirs = Vec::new();
        let windir = std::env::var_os("WINDIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        dirs.push(windir.join("Fonts"));

        if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
            dirs.push(
                PathBuf::from(local_app_data)
                    .join("Microsoft")
                    .join("Windows")
                    .join("Fonts"),
            );
        }
        dirs
    }

    #[cfg(target_os = "macos")]
    {
        let mut dirs = vec![
            PathBuf::from("/System/Library/Fonts"),
            PathBuf::from("/Library/Fonts"),
        ];
        if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
            dirs.push(PathBuf::from(home).join("Library").join("Fonts"));
        }
        dirs
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let mut dirs = vec![
            PathBuf::from("/usr/share/fonts"),
            PathBuf::from("/usr/local/share/fonts"),
        ];
        if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
            dirs.push(
                PathBuf::from(home)
                    .join(".local")
                    .join("share")
                    .join("fonts"),
            );
        }
        dirs
    }
}

fn classify_font_name(file_name: &str, stem: &str) -> Option<(String, bool)> {
    let lower_file = file_name.to_ascii_lowercase();
    let lower_stem = stem.to_ascii_lowercase();

    let known = match lower_file.as_str() {
        "msyh.ttc" | "msyhbd.ttc" | "msyhl.ttc" => Some("Microsoft YaHei"),
        "simhei.ttf" => Some("SimHei"),
        "simsun.ttc" | "simsunb.ttf" => Some("SimSun"),
        "deng.ttf" | "dengb.ttf" | "dengl.ttf" => Some("DengXian"),
        "simfang.ttf" => Some("FangSong"),
        "simkai.ttf" => Some("KaiTi"),
        "msjh.ttc" | "msjhbd.ttc" | "msjhl.ttc" => Some("Microsoft JhengHei"),
        "mingliu.ttc" | "mingliub.ttc" => Some("MingLiU"),
        "yugothm.ttc" | "yugothb.ttc" | "yugothl.ttc" | "yugothr.ttc" => Some("Yu Gothic"),
        "meiryo.ttc" | "meiryob.ttc" => Some("Meiryo"),
        "malgun.ttf" | "malgunbd.ttf" | "malgunsl.ttf" => Some("Malgun Gothic"),
        "pingfang.ttc" => Some("PingFang SC"),
        "hiragino sans gb.ttc" => Some("Hiragino Sans GB"),
        "stheiti light.ttc" | "stheiti medium.ttc" | "stheitilight.ttc" | "stheitimedium.ttc"
        | "stheiti.ttc" => Some("STHeiti"),
        "songti.ttc" => Some("Songti SC"),
        "wqy-microhei.ttc" => Some("WenQuanYi Micro Hei"),
        "wqy-zenhei.ttc" => Some("WenQuanYi Zen Hei"),
        "droidsansfallback.ttf" | "droidsansfallbackfull.ttf" => Some("Droid Sans Fallback"),
        _ => None,
    };

    if let Some(family) = known {
        return Some((family.to_string(), true));
    }

    let compact_stem: String = lower_stem
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();

    if compact_stem.starts_with("notosanscjk") || compact_stem.starts_with("notosanssc") {
        return Some(("Noto Sans CJK SC".to_string(), true));
    }
    if compact_stem.starts_with("notoserifcjk") || compact_stem.starts_with("notoserifsc") {
        return Some(("Noto Serif CJK SC".to_string(), true));
    }
    if compact_stem.starts_with("pingfang") {
        return Some(("PingFang SC".to_string(), true));
    }
    if compact_stem.starts_with("hiraginosansgb") {
        return Some(("Hiragino Sans GB".to_string(), true));
    }
    if compact_stem.starts_with("stheiti") {
        return Some(("STHeiti".to_string(), true));
    }
    if compact_stem.starts_with("sourcehansanssc") || compact_stem.starts_with("sourcehansanscn") {
        return Some(("Source Han Sans SC".to_string(), true));
    }
    if compact_stem.starts_with("sourcehanserifsc") || compact_stem.starts_with("sourcehanserifcn")
    {
        return Some(("Source Han Serif SC".to_string(), true));
    }

    let family = normalize_generic_family(stem);
    if family.is_empty() {
        return None;
    }
    let cjk_hint = has_cjk_hint(&family);
    Some((family, cjk_hint))
}

fn normalize_generic_family(stem: &str) -> String {
    let replaced = stem.replace('_', " ");
    replaced.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn has_cjk_hint(family: &str) -> bool {
    if family.chars().any(is_cjk_char) {
        return true;
    }

    let lower = family.to_ascii_lowercase();
    const KEYWORDS: &[&str] = &[
        "cjk",
        "yahei",
        "simhei",
        "simsun",
        "dengxian",
        "pingfang",
        "hiragino",
        "stheiti",
        "wenquanyi",
        "wqy",
        "source han",
        "sourcehan",
        "droid sans fallback",
        "fangsong",
        "kaiti",
        "songti",
        "heiti",
        "jhenghei",
        "mingliu",
        "meiryo",
        "malgun",
        "yu gothic",
        "sarasa",
        "lxgw",
    ];
    if KEYWORDS.iter().any(|kw| lower.contains(kw)) {
        return true;
    }

    lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|token| matches!(token, "sc" | "tc" | "jp" | "kr" | "han"))
}

fn is_cjk_char(ch: char) -> bool {
    matches!(
        ch as u32,
        0x4E00..=0x9FFF // CJK Unified Ideographs
            | 0x3400..=0x4DBF // CJK Extension A
            | 0x3040..=0x30FF // Hiragana & Katakana
            | 0xAC00..=0xD7AF // Hangul Syllables
    )
}

fn font_variant_rank(path: &Path) -> u8 {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if stem.ends_with("bd")
        || stem.ends_with('b') && matches!(stem.as_str(), "dengb" | "simsunb" | "mingliub")
        || stem.contains("bold")
        || stem.contains("italic")
        || stem.contains("heavy")
    {
        return 2;
    }
    if stem.ends_with('l') && matches!(stem.as_str(), "msyhl" | "dengl" | "msjhl")
        || stem.contains("light")
        || stem.contains("medium")
        || stem.contains("thin")
    {
        return 1;
    }
    0
}

fn dedup_and_sort_fonts(fonts: Vec<SystemFont>) -> Vec<SystemFont> {
    let mut by_family: BTreeMap<String, (u8, SystemFont)> = BTreeMap::new();
    for font in fonts {
        let key = font.family.to_ascii_lowercase();
        let rank = font_variant_rank(&font.path);
        match by_family.get_mut(&key) {
            Some((existing_rank, existing_font)) => {
                let replace = (rank, font.path.as_os_str())
                    < (*existing_rank, existing_font.path.as_os_str());
                if replace {
                    *existing_rank = rank;
                    *existing_font = font;
                }
            }
            None => {
                by_family.insert(key, (rank, font));
            }
        }
    }

    let mut result: Vec<SystemFont> = by_family.into_values().map(|(_, font)| font).collect();
    result.sort_by(|a, b| {
        (!a.supports_cjk_hint, a.family.to_ascii_lowercase(), &a.path).cmp(&(
            !b.supports_cjk_hint,
            b.family.to_ascii_lowercase(),
            &b.path,
        ))
    });
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn detects_at_least_one_system_font_and_cjk_font_on_host() {
        let fonts = detect_system_fonts();
        assert!(!fonts.is_empty());
        assert!(resolve_default_cjk_font().is_some());
    }

    #[test]
    fn maps_known_windows_cjk_font_filenames_to_canonical_families() {
        let cases = [
            ("msyh.ttc", "Microsoft YaHei"),
            ("MSYHBD.TTC", "Microsoft YaHei"),
            ("simhei.ttf", "SimHei"),
            ("simsun.ttc", "SimSun"),
            ("deng.ttf", "DengXian"),
        ];

        for (filename, expected_family) in cases {
            let font = font_from_path(&PathBuf::from("C:/Windows/Fonts").join(filename))
                .expect("known Windows CJK font should be recognized");
            assert_eq!(font.family, expected_family, "for {filename}");
            assert!(font.supports_cjk_hint, "for {filename}");
        }
    }

    #[test]
    fn discovers_generic_ttf_otf_ttc_and_deduplicates_deterministically() {
        let tmp = tempfile::tempdir().unwrap();
        let dir_a = tmp.path().join("a");
        let dir_b = tmp.path().join("b");
        let nested = dir_a.join("nested");
        fs::create_dir_all(&nested).unwrap();
        fs::create_dir_all(&dir_b).unwrap();

        fs::write(dir_a.join("msyhbd.ttc"), b"font").unwrap();
        fs::write(dir_b.join("msyh.ttc"), b"font").unwrap();
        fs::write(dir_a.join("custom_sans.otf"), b"font").unwrap();
        fs::write(nested.join("my_serif.ttf"), b"font").unwrap();
        fs::write(dir_a.join("readme.txt"), b"not a font").unwrap();

        let first = detect_fonts_in_dirs(&[dir_a.clone(), dir_b.clone()]);
        let second = detect_fonts_in_dirs(&[dir_b, dir_a]);

        assert_eq!(first, second, "discovery must be deterministic");
        assert!(first.iter().all(|f| f.family != "readme"));

        let yahei: Vec<&SystemFont> = first
            .iter()
            .filter(|f| f.family == "Microsoft YaHei")
            .collect();
        assert_eq!(yahei.len(), 1);
        assert!(yahei[0].path.ends_with("msyh.ttc"));

        assert!(first
            .iter()
            .any(|f| f.family == "custom sans" && !f.supports_cjk_hint));
        assert!(first
            .iter()
            .any(|f| f.family == "my serif" && !f.supports_cjk_hint));
    }

    #[test]
    fn selects_default_cjk_font_by_platform_priority() {
        let fonts = vec![
            SystemFont {
                family: "SimSun".to_string(),
                path: PathBuf::from("/fonts/simsun.ttc"),
                supports_cjk_hint: true,
            },
            SystemFont {
                family: "DengXian".to_string(),
                path: PathBuf::from("/fonts/deng.ttf"),
                supports_cjk_hint: true,
            },
            SystemFont {
                family: "SimHei".to_string(),
                path: PathBuf::from("/fonts/simhei.ttf"),
                supports_cjk_hint: true,
            },
            SystemFont {
                family: "Microsoft YaHei".to_string(),
                path: PathBuf::from("/fonts/msyh.ttc"),
                supports_cjk_hint: true,
            },
            SystemFont {
                family: "STHeiti".to_string(),
                path: PathBuf::from("/System/Library/Fonts/STHeiti.ttc"),
                supports_cjk_hint: true,
            },
            SystemFont {
                family: "PingFang SC".to_string(),
                path: PathBuf::from("/System/Library/Fonts/PingFang.ttc"),
                supports_cjk_hint: true,
            },
            SystemFont {
                family: "Droid Sans Fallback".to_string(),
                path: PathBuf::from("/usr/share/fonts/DroidSansFallback.ttf"),
                supports_cjk_hint: true,
            },
            SystemFont {
                family: "Noto Sans CJK SC".to_string(),
                path: PathBuf::from("/usr/share/fonts/NotoSansCJK-Regular.ttc"),
                supports_cjk_hint: true,
            },
        ];

        assert_eq!(
            select_default_cjk_font(&fonts, "windows").map(|f| f.family),
            Some("Microsoft YaHei".to_string())
        );
        assert_eq!(
            select_default_cjk_font(&fonts, "macos").map(|f| f.family),
            Some("PingFang SC".to_string())
        );
        assert_eq!(
            select_default_cjk_font(&fonts, "linux").map(|f| f.family),
            Some("Noto Sans CJK SC".to_string())
        );
    }

    #[test]
    fn parse_fc_list_output_prefers_cjk_family_and_ignores_non_fonts() {
        let stdout = "\
/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc\tNoto Sans CJK TC,Noto Sans CJK SC\n\
/usr/share/fonts/truetype/wqy/wqy-microhei.ttc\tWenQuanYi Micro Hei\n\
/usr/share/fonts/readme.txt\tIgnored\n";

        let fonts = parse_fc_list_output(stdout);
        assert_eq!(fonts.len(), 2);
        assert!(fonts
            .iter()
            .any(|f| f.family == "Noto Sans CJK SC" && f.supports_cjk_hint));
        assert!(fonts
            .iter()
            .any(|f| f.family == "WenQuanYi Micro Hei" && f.supports_cjk_hint));
    }

    #[test]
    fn crate_root_reexports_font_symbols() {
        let _: fn() -> Vec<crate::SystemFont> = crate::detect_system_fonts;
        let _: fn() -> Option<crate::SystemFont> = crate::resolve_default_cjk_font;
    }
}
