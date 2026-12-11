//! Safe archive extraction for downloaded external binaries.
//!
//! Every archive entry is validated segment-by-segment before it is written, so a malicious
//! release can never escape `dest_dir` (Zip Slip / `..` traversal / absolute paths / drive
//! prefixes) or smuggle symlinks. Unix binaries get `0o755` so a freshly extracted
//! `ffmpeg` / `whisper-cli` is immediately executable.

use crate::downloader::manifest::AssetKind;
use crate::error::{CoreError, CoreResult};
use std::io::Read;
use std::path::{Component, Path, PathBuf};

/// Resolved paths after a successful extraction.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ExtractedAssetPaths {
    /// The main executable (`ffmpeg`, `ffprobe`, `whisper-cli`, …) when the archive contains one.
    pub primary_bin: PathBuf,
    /// `ffprobe` found next to `ffmpeg` in the same archive, auto-linked by the caller.
    pub companion_ffprobe: Option<PathBuf>,
}

const COMPANION_LIBRARY_EXTENSIONS: [&str; 3] = ["dll", "dylib", "so"];

impl ExtractedAssetPaths {
    /// Returns `ffprobe` when extraction produced one next to the primary binary.
    pub fn detect_companion_ffprobe(primary_bin: &Path) -> Option<PathBuf> {
        let dir = primary_bin.parent()?;
        for name in ["ffprobe", "ffprobe.exe"] {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        None
    }
}

/// Extracts `archive_path` into `dest_dir`, refusing any entry that escapes the destination.
///
/// Supports `.zip` and `.tar.gz` / `.tgz`. When `expected_kind` is [`AssetKind::Ffmpeg`], an
/// `ffprobe` inside the same archive is located and returned as `companion_ffprobe`.
pub fn extract_archive_safely(
    archive_path: &Path,
    dest_dir: &Path,
    expected_kind: AssetKind,
) -> CoreResult<ExtractedAssetPaths> {
    if !archive_path.is_file() {
        return Err(CoreError::Storage(format!(
            "archive to extract does not exist: {}",
            archive_path.display()
        )));
    }
    std::fs::create_dir_all(dest_dir)?;

    let lower = archive_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let extracted = if lower.ends_with(".zip") {
        extract_zip(archive_path, dest_dir)?
    } else if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
        extract_tar_gz(archive_path, dest_dir)?
    } else {
        return Err(CoreError::Storage(format!(
            "unsupported archive format for '{}': expected .zip, .tar.gz or .tgz",
            archive_path.display()
        )));
    };

    if extracted.is_empty() {
        return Err(CoreError::Storage(format!(
            "archive '{}' contained no extractable files",
            archive_path.display()
        )));
    }

    let primary_bin = pick_primary_bin(&extracted, expected_kind).ok_or_else(|| {
        CoreError::Storage(format!(
            "archive '{}' did not contain a usable {} binary",
            archive_path.display(),
            kind_label(expected_kind)
        ))
    })?;

    let companion_ffprobe = match expected_kind {
        AssetKind::Ffmpeg => ExtractedAssetPaths::detect_companion_ffprobe(&primary_bin),
        _ => None,
    };

    // Both halves of the FFmpeg toolchain must be executable: an extracted but non-executable
    // `ffprobe` fails later with a confusing EACCES during media probing.
    #[cfg(unix)]
    {
        mark_executable(&primary_bin)?;
        if let Some(ffprobe) = companion_ffprobe.as_ref() {
            mark_executable(ffprobe)?;
        }
    }

    Ok(ExtractedAssetPaths {
        primary_bin,
        companion_ffprobe,
    })
}

fn kind_label(kind: AssetKind) -> &'static str {
    match kind {
        AssetKind::Ffmpeg => "ffmpeg",
        AssetKind::WhisperCli => "whisper-cli",
        AssetKind::WhisperModel => "GGML model",
    }
}

fn extract_zip(archive_path: &Path, dest_dir: &Path) -> CoreResult<Vec<PathBuf>> {
    let file = std::fs::File::open(archive_path)?;
    let mut zip = zip::ZipArchive::new(file)
        .map_err(|err| CoreError::Storage(format!("cannot read zip archive: {err}")))?;
    let canonical_dest = canonical_dest_dir(dest_dir)?;
    let mut written = Vec::new();

    for index in 0..zip.len() {
        let mut entry = zip
            .by_index(index)
            .map_err(|err| CoreError::Storage(format!("cannot read zip entry #{index}: {err}")))?;
        // `enclosed_name` already drops absolute paths, `..` and drive prefixes; the explicit
        // check afterwards keeps the guarantee independent of the crate's semantics.
        let Some(relative) = entry.enclosed_name() else {
            return Err(CoreError::Storage(format!(
                "zip entry '{}' escapes the destination directory",
                entry.name()
            )));
        };
        if entry.is_dir() {
            continue;
        }
        if is_symlink_mode(entry.unix_mode()) {
            return Err(CoreError::Storage(format!(
                "zip entry '{}' is a symbolic link, which is refused for security reasons",
                entry.name()
            )));
        }
        if !is_extractable_entry(&relative) {
            continue;
        }
        let target = safe_join(&canonical_dest, &relative)?;
        let mut content = Vec::with_capacity(entry.size().min(64 * 1024 * 1024) as usize);
        entry
            .read_to_end(&mut content)
            .map_err(|err| CoreError::Storage(format!("cannot read zip entry: {err}")))?;
        write_entry(&target, &content)?;
        written.push(target);
    }

    Ok(written)
}

fn extract_tar_gz(archive_path: &Path, dest_dir: &Path) -> CoreResult<Vec<PathBuf>> {
    let file = std::fs::File::open(archive_path)?;
    let decoder = flate2::read::GzDecoder::new(file);
    let mut archive = tar::Archive::new(decoder);
    let canonical_dest = canonical_dest_dir(dest_dir)?;
    let mut written = Vec::new();

    let entries = archive
        .entries()
        .map_err(|err| CoreError::Storage(format!("cannot read tar archive: {err}")))?;
    for entry in entries {
        let mut entry =
            entry.map_err(|err| CoreError::Storage(format!("cannot read tar entry: {err}")))?;
        let entry_type = entry.header().entry_type();
        if entry_type.is_symlink() || entry_type.is_hard_link() {
            return Err(CoreError::Storage(
                "tar archive contains a link entry, which is refused for security reasons"
                    .to_string(),
            ));
        }
        if !entry_type.is_file() {
            continue;
        }
        let relative = entry
            .path()
            .map_err(|err| CoreError::Storage(format!("tar entry has an invalid path: {err}")))?
            .into_owned();
        if !is_extractable_entry(&relative) {
            continue;
        }
        let target = safe_join(&canonical_dest, &relative)?;
        let mut content = Vec::new();
        entry
            .read_to_end(&mut content)
            .map_err(|err| CoreError::Storage(format!("cannot read tar entry: {err}")))?;
        write_entry(&target, &content)?;
        written.push(target);
    }

    Ok(written)
}

fn canonical_dest_dir(dest_dir: &Path) -> CoreResult<PathBuf> {
    std::fs::create_dir_all(dest_dir)?;
    dest_dir
        .canonicalize()
        .map_err(|err| CoreError::Storage(format!("cannot resolve destination directory: {err}")))
}

/// Joins `relative` under `dest_root`, rejecting traversal, absolute paths and drive prefixes.
fn safe_join(dest_root: &Path, relative: &Path) -> CoreResult<PathBuf> {
    for component in relative.components() {
        match component {
            Component::Normal(_) => {}
            Component::CurDir => {}
            _ => {
                return Err(CoreError::Storage(format!(
                    "archive entry '{}' contains a forbidden path segment",
                    relative.display()
                )))
            }
        }
    }

    let joined = dest_root.join(relative);
    let parent = joined
        .parent()
        .ok_or_else(|| CoreError::Storage("archive entry has no parent directory".to_string()))?;
    std::fs::create_dir_all(parent)?;
    let canonical_parent = parent.canonicalize().map_err(|err| {
        CoreError::Storage(format!("cannot resolve archive entry directory: {err}"))
    })?;
    if !canonical_parent.starts_with(dest_root) {
        return Err(CoreError::Storage(format!(
            "archive entry '{}' escapes the destination directory",
            relative.display()
        )));
    }
    Ok(joined)
}

fn write_entry(target: &Path, content: &[u8]) -> CoreResult<()> {
    std::fs::write(target, content).map_err(|err| {
        CoreError::Storage(format!(
            "cannot write extracted file '{}': {err}",
            target.display()
        ))
    })?;
    Ok(())
}

/// Keeps executables, `.bin` models and shared libraries; drops macOS resource forks and
/// documentation noise that only bloats the managed assets directory.
fn is_extractable_entry(relative: &Path) -> bool {
    let file_name = relative
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if file_name.is_empty() || file_name == ".ds_store" {
        return false;
    }
    let ext = relative
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    matches!(ext.as_str(), "exe" | "bin" | "cmd" | "bat")
        || COMPANION_LIBRARY_EXTENSIONS.contains(&ext.as_str())
        || ext.is_empty()
}

fn is_symlink_mode(mode: Option<u32>) -> bool {
    mode.map(|m| m & 0o170000 == 0o120000).unwrap_or(false)
}

#[cfg(unix)]
fn mark_executable(path: &Path) -> CoreResult<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut perms = std::fs::metadata(path)?.permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(path, perms)?;
    Ok(())
}

/// Windows has no executable bit; extraction alone is enough.
#[cfg(not(unix))]
#[allow(dead_code)]
fn mark_executable(_path: &Path) -> CoreResult<()> {
    Ok(())
}

/// Chooses the main executable from extracted files, preferring the expected tool name.
fn pick_primary_bin(extracted: &[PathBuf], expected_kind: AssetKind) -> Option<PathBuf> {
    let wanted: &[&str] = match expected_kind {
        AssetKind::Ffmpeg => &["ffmpeg"],
        AssetKind::WhisperCli => &["whisper-cli", "whisper"],
        AssetKind::WhisperModel => &[],
    };

    for target in wanted {
        if let Some(hit) = extracted
            .iter()
            .find(|p| stem_matches(p, target) && is_executable_candidate(p))
        {
            return Some(hit.clone());
        }
    }

    match expected_kind {
        AssetKind::WhisperModel => extracted
            .iter()
            .find(|p| {
                p.extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.eq_ignore_ascii_case("bin"))
                    .unwrap_or(false)
            })
            .cloned(),
        _ => extracted
            .iter()
            .find(|p| is_executable_candidate(p))
            .cloned(),
    }
}

fn stem_matches(path: &Path, wanted: &str) -> bool {
    path.file_stem()
        .and_then(|s| s.to_str())
        .map(|s| s.eq_ignore_ascii_case(wanted))
        .unwrap_or(false)
}

#[cfg(windows)]
fn is_executable_candidate(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| {
            let lower = e.to_ascii_lowercase();
            lower == "exe" || lower == "cmd" || lower == "bat"
        })
        .unwrap_or(false)
}

#[cfg(not(windows))]
fn is_executable_candidate(path: &Path) -> bool {
    path.extension().is_none() || path.extension().is_some_and(|e| e == "bin")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn write_zip(path: &Path, entries: &[(&str, &[u8])], symlink: bool) {
        let file = std::fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, content) in entries {
            zip.start_file(*name, options).unwrap();
            zip.write_all(content).unwrap();
        }
        if symlink {
            let link_options = options.unix_permissions(0o120777);
            zip.add_symlink("evil-link", "/etc/passwd", link_options)
                .unwrap();
        }
        zip.finish().unwrap();
    }

    fn write_tar_gz(path: &Path, entries: &[(&str, &[u8])]) {
        let file = std::fs::File::create(path).unwrap();
        let encoder = flate2::write::GzEncoder::new(file, flate2::Compression::fast());
        let mut builder = tar::Builder::new(encoder);
        for (name, content) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_size(content.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder.append_data(&mut header, name, *content).unwrap();
        }
        builder.finish().unwrap();
        let encoder = builder.into_inner().unwrap();
        encoder.finish().unwrap();
    }

    /// Builds a tar.gz whose entry name is written verbatim (including absolute paths), which the
    /// safe `tar::Builder` API refuses to produce on purpose.
    fn write_tar_gz_raw_name(path: &Path, raw_name: &str, content: &[u8]) {
        let file = std::fs::File::create(path).unwrap();
        let encoder = flate2::write::GzEncoder::new(file, flate2::Compression::fast());
        let mut builder = tar::Builder::new(encoder);

        let mut header = tar::Header::new_gnu();
        header.set_size(content.len() as u64);
        header.set_mode(0o644);
        header.set_entry_type(tar::EntryType::Regular);
        {
            let gnu = header.as_gnu_mut().expect("gnu header");
            let bytes = raw_name.as_bytes();
            gnu.name[..bytes.len()].copy_from_slice(bytes);
        }
        header.set_cksum();
        builder.append(&header, content).unwrap();

        builder.finish().unwrap();
        let encoder = builder.into_inner().unwrap();
        encoder.finish().unwrap();
    }

    fn bin_name(base: &str) -> String {
        if cfg!(windows) {
            format!("{base}.exe")
        } else {
            base.to_string()
        }
    }

    #[test]
    fn extracts_zip_with_ffmpeg_and_links_companion_ffprobe() {
        let tmp = tempfile::tempdir().unwrap();
        let archive = tmp.path().join("ffmpeg.zip");
        let ffmpeg = format!("{}/bin/{}", "ffmpeg-6.1", bin_name("ffmpeg"));
        let ffprobe = format!("{}/bin/{}", "ffmpeg-6.1", bin_name("ffprobe"));
        let ffmpeg_bytes = b"fake-ffmpeg";
        let ffprobe_bytes = b"fake-ffprobe";
        write_zip(
            &archive,
            &[(&ffmpeg, ffmpeg_bytes), (&ffprobe, ffprobe_bytes)],
            false,
        );

        let dest = tmp.path().join("assets/ffmpeg");
        let result = extract_archive_safely(&archive, &dest, AssetKind::Ffmpeg).unwrap();

        assert!(result.primary_bin.is_file());
        assert_eq!(
            result
                .primary_bin
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap(),
            bin_name("ffmpeg")
        );
        let companion = result.companion_ffprobe.expect("ffprobe must auto-link");
        assert_eq!(std::fs::read(&companion).unwrap(), ffprobe_bytes.to_vec());
    }

    #[test]
    fn extracts_tar_gz_whisper_cli() {
        let tmp = tempfile::tempdir().unwrap();
        let archive = tmp.path().join("whisper-cli.tar.gz");
        let name = format!("whisper/bin/{}", bin_name("whisper-cli"));
        write_tar_gz(&archive, &[(&name, b"fake-whisper")]);

        let dest = tmp.path().join("assets/whisper");
        let result = extract_archive_safely(&archive, &dest, AssetKind::WhisperCli).unwrap();
        assert_eq!(
            std::fs::read(&result.primary_bin).unwrap(),
            b"fake-whisper".to_vec()
        );
        assert!(result.companion_ffprobe.is_none());
    }

    #[test]
    fn rejects_zip_slip_entries_instead_of_writing_outside_destination() {
        let tmp = tempfile::tempdir().unwrap();
        let archive = tmp.path().join("evil.zip");
        write_zip(&archive, &[("../escaped.txt", b"pwned")], false);

        let dest = tmp.path().join("assets/ffmpeg");
        let err = extract_archive_safely(&archive, &dest, AssetKind::Ffmpeg).unwrap_err();
        assert!(matches!(err, CoreError::Storage(_)), "got {err:?}");
        assert!(!tmp.path().join("escaped.txt").exists());
    }

    #[test]
    fn rejects_absolute_and_drive_prefixed_entries() {
        for raw_name in ["/etc/passwd", "C:/Windows/system32/evil.exe"] {
            let tmp = tempfile::tempdir().unwrap();
            let archive = tmp.path().join("abs.tar.gz");
            write_tar_gz_raw_name(&archive, raw_name, b"pwned");

            let dest = tmp.path().join("assets/whisper");
            let err = extract_archive_safely(&archive, &dest, AssetKind::WhisperCli).unwrap_err();
            assert!(
                matches!(err, CoreError::Storage(_)),
                "expected '{raw_name}' to be rejected, got {err:?}"
            );
        }
    }

    #[test]
    fn rejects_symlink_entries_inside_zip() {
        let tmp = tempfile::tempdir().unwrap();
        let archive = tmp.path().join("link.zip");
        write_zip(&archive, &[(bin_name("ffmpeg").as_str(), b"fake")], true);

        let dest = tmp.path().join("assets/ffmpeg");
        let err = extract_archive_safely(&archive, &dest, AssetKind::Ffmpeg).unwrap_err();
        assert!(matches!(err, CoreError::Storage(_)), "got {err:?}");
    }

    #[test]
    fn rejects_unknown_archive_formats_and_empty_archives() {
        let tmp = tempfile::tempdir().unwrap();
        let bogus = tmp.path().join("asset.7z");
        std::fs::write(&bogus, b"not an archive").unwrap();
        let err =
            extract_archive_safely(&bogus, &tmp.path().join("out"), AssetKind::Ffmpeg).unwrap_err();
        assert!(matches!(err, CoreError::Storage(ref m) if m.contains("unsupported")));

        let empty = tmp.path().join("empty.zip");
        write_zip(&empty, &[], false);
        let err = extract_archive_safely(&empty, &tmp.path().join("out2"), AssetKind::Ffmpeg)
            .unwrap_err();
        assert!(matches!(err, CoreError::Storage(_)), "got {err:?}");
    }

    #[cfg(unix)]
    #[test]
    fn extracted_unix_binaries_become_executable() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let archive = tmp.path().join("whisper-cli.tar.gz");
        write_tar_gz(&archive, &[("whisper-cli", b"#!/bin/sh\n")]);

        let dest = tmp.path().join("assets/whisper");
        let result = extract_archive_safely(&archive, &dest, AssetKind::WhisperCli).unwrap();
        let mode = std::fs::metadata(&result.primary_bin)
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o755);
    }

    #[cfg(unix)]
    #[test]
    fn extracted_unix_ffprobe_companion_is_executable_too() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let archive = tmp.path().join("ffmpeg.tar.gz");
        write_tar_gz(
            &archive,
            &[
                ("bin/ffmpeg", b"#!/bin/sh\n"),
                ("bin/ffprobe", b"#!/bin/sh\n"),
            ],
        );

        let dest = tmp.path().join("assets/ffmpeg");
        let result = extract_archive_safely(&archive, &dest, AssetKind::Ffmpeg).unwrap();

        let ffprobe = result
            .companion_ffprobe
            .expect("ffprobe must be auto-linked next to ffmpeg");
        for path in [&result.primary_bin, &ffprobe] {
            let mode = std::fs::metadata(path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o755, "{} must be executable", path.display());
        }
    }

    #[test]
    fn whisper_model_archive_yields_the_bin_file() {
        let tmp = tempfile::tempdir().unwrap();
        let archive = tmp.path().join("model.zip");
        write_zip(&archive, &[("ggml-medium-q5_0.bin", b"ggml")], false);

        let dest = tmp.path().join("assets/models");
        let result = extract_archive_safely(&archive, &dest, AssetKind::WhisperModel).unwrap();
        assert_eq!(
            result.primary_bin.file_name().and_then(|n| n.to_str()),
            Some("ggml-medium-q5_0.bin")
        );
    }
}
