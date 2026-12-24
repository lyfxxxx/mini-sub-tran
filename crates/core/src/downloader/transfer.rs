use crate::error::{sanitize_secret_text, CoreError, CoreResult};
use crate::storage::replace_file_atomically;
use futures_util::StreamExt;
use reqwest::header::{CONTENT_RANGE, RANGE};
use reqwest::{Client, Proxy, Response, StatusCode};
use sha2::{Digest, Sha256};
use std::error::Error as StdError;
use std::fmt::Write as _;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::fs::OpenOptions;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

const HASH_BUFFER_BYTES: usize = 64 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
const READ_TIMEOUT: Duration = Duration::from_secs(60);

/// Result of a lightweight HTTP `HEAD` connectivity check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadProbeResult {
    pub host: String,
    pub reachable: bool,
    pub latency_ms: Option<u64>,
    pub status_code: Option<u16>,
    pub error: Option<String>,
}

/// Checks synchronously whether `path` exists and matches `expected_sha256`.
pub fn file_sha256_matches_sync(path: &Path, expected_sha256: &str) -> bool {
    use std::io::Read;
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut hasher = Sha256::new();
    let mut buf = [0u8; HASH_BUFFER_BYTES];
    loop {
        match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => hasher.update(&buf[..n]),
            Err(_) => return false,
        }
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for byte in digest {
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex.eq_ignore_ascii_case(expected_sha256.trim())
}

/// Sends a lightweight 5-second `HEAD` request to test reachability through an optional proxy.
pub async fn probe_url_head(url: &str, proxy: Option<&str>) -> HeadProbeResult {
    let clean_proxy = proxy.map(str::trim).filter(|s| !s.is_empty());
    let host = reqwest::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(ToString::to_string))
        .unwrap_or_else(|| url.to_string());

    let mut builder = Client::builder().timeout(Duration::from_secs(5));
    if let Some(proxy_raw) = clean_proxy {
        match Proxy::all(proxy_raw) {
            Ok(p) => builder = builder.proxy(p),
            Err(err) => {
                return HeadProbeResult {
                    host,
                    reachable: false,
                    latency_ms: None,
                    status_code: None,
                    error: Some(sanitize_secret_text(&format!("invalid proxy url: {err}"))),
                };
            }
        }
    }
    let client = match builder.build() {
        Ok(c) => c,
        Err(err) => {
            return HeadProbeResult {
                host,
                reachable: false,
                latency_ms: None,
                status_code: None,
                error: Some(sanitize_secret_text(&format!(
                    "http client init failed: {err}"
                ))),
            };
        }
    };

    let start = std::time::Instant::now();
    match client.head(url).send().await {
        Ok(resp) => {
            let code = resp.status().as_u16();
            let reachable = resp.status().is_success()
                || resp.status().is_redirection()
                || code == 403
                || code == 405;
            HeadProbeResult {
                host,
                reachable,
                latency_ms: Some(start.elapsed().as_millis() as u64),
                status_code: Some(code),
                error: if reachable {
                    None
                } else {
                    Some(format!("HTTP {code}"))
                },
            }
        }
        Err(err) => HeadProbeResult {
            host,
            reachable: false,
            latency_ms: None,
            status_code: None,
            error: Some(sanitize_download_error(
                &format_error_chain(&err),
                clean_proxy,
            )),
        },
    }
}

/// Resumable, streaming HTTP downloader with SHA-256 verification and atomic commit.
#[derive(Debug, Clone, Copy, Default)]
pub struct ResumableDownloader;

impl ResumableDownloader {
    /// Downloads `url` into `dest` via `<dest>.part`, sending `Range` headers when resuming,
    /// verifying `expected_sha256` before atomically replacing `dest`.
    pub async fn download_verified(
        url: &str,
        dest: &Path,
        expected_sha256: &str,
        proxy: Option<&str>,
        cancel: CancellationToken,
        on_progress: impl Fn(u64, u64) + Send + Sync,
    ) -> CoreResult<()> {
        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }

        let parent = dest.parent().ok_or_else(|| {
            CoreError::Storage(format!(
                "destination path has no parent: {}",
                dest.display()
            ))
        })?;
        if !parent.as_os_str().is_empty() {
            tokio::fs::create_dir_all(parent).await?;
        }

        let clean_proxy = proxy.map(str::trim).filter(|s| !s.is_empty());
        let client = build_http_client(url, clean_proxy)?;
        let part_path = part_path_for(dest);
        let normalized_expected = expected_sha256.trim().to_ascii_lowercase();

        let mut existing_len = match tokio::fs::metadata(&part_path).await {
            Ok(meta) => meta.len(),
            Err(err) if err.kind() == ErrorKind::NotFound => 0,
            Err(err) => return Err(err.into()),
        };

        let mut already_complete_size: Option<u64> = None;
        let mut verified_on_416 = false;

        for attempt in 0..2 {
            if cancel.is_cancelled() {
                return Err(CoreError::Cancelled);
            }

            let mut request = client.get(url);
            if existing_len > 0 {
                request = request.header(RANGE, format!("bytes={existing_len}-"));
            }

            let response = tokio::select! {
                _ = cancel.cancelled() => return Err(CoreError::Cancelled),
                res = request.send() => res.map_err(|err| {
                    CoreError::Other(sanitize_download_error(
                        &format!("download request failed: {}", format_error_chain(&err)),
                        clean_proxy,
                    ))
                })?,
            };

            let status = response.status();
            if status == StatusCode::RANGE_NOT_SATISFIABLE && existing_len > 0 && attempt == 0 {
                let total_from_header = response
                    .headers()
                    .get(CONTENT_RANGE)
                    .and_then(|v| v.to_str().ok())
                    .and_then(parse_content_range_total);

                if total_from_header == Some(existing_len) {
                    let digest = compute_file_sha256_hex(&part_path, &cancel).await?;
                    if digest == normalized_expected {
                        already_complete_size = Some(existing_len);
                        verified_on_416 = true;
                        break;
                    }
                }

                remove_part_if_exists(&part_path).await?;
                existing_len = 0;
                continue;
            }

            if !status.is_success() {
                return Err(CoreError::Other(sanitize_download_error(
                    &format!("download failed with HTTP status {status} for {url}"),
                    clean_proxy,
                )));
            }

            let final_size = stream_response_to_part(
                response,
                &part_path,
                existing_len,
                clean_proxy,
                &cancel,
                &on_progress,
            )
            .await?;
            already_complete_size = Some(final_size);
            break;
        }

        let final_size = already_complete_size.ok_or_else(|| {
            CoreError::Other("download did not produce a completed partial file".to_string())
        })?;

        if !verified_on_416 {
            let actual_sha256 = compute_file_sha256_hex(&part_path, &cancel).await?;
            if actual_sha256 != normalized_expected {
                let _ = remove_part_if_exists(&part_path).await;
                return Err(CoreError::DownloadIntegrityFailed);
            }
        }

        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }

        let part_clone = part_path.clone();
        let dest_clone = dest.to_path_buf();
        tokio::task::spawn_blocking(move || {
            replace_file_atomically(&part_clone, &dest_clone, false)
        })
        .await
        .map_err(|err| CoreError::Storage(format!("atomic file commit failed: {err}")))??;

        on_progress(final_size, final_size);
        Ok(())
    }

    /// Downloads `url` into `dest` via `<dest>.part` and validates the partial file with
    /// `validator` before the atomic commit.
    ///
    /// This is the path for assets that have no published SHA-256 (user-supplied model URLs). The
    /// validator (for example the GGML 48-byte header check) becomes the integrity gate: when it
    /// rejects the payload the `.part` file is deleted so a corrupt download never reaches `dest`.
    pub async fn download_with_validator<F>(
        url: &str,
        dest: &Path,
        proxy: Option<&str>,
        cancel: CancellationToken,
        on_progress: impl Fn(u64, u64) + Send + Sync,
        validator: F,
    ) -> CoreResult<()>
    where
        F: Fn(&Path) -> CoreResult<()> + Send + Sync,
    {
        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }

        let parent = dest.parent().ok_or_else(|| {
            CoreError::Storage(format!(
                "destination path has no parent: {}",
                dest.display()
            ))
        })?;
        if !parent.as_os_str().is_empty() {
            tokio::fs::create_dir_all(parent).await?;
        }

        let clean_proxy = proxy.map(str::trim).filter(|s| !s.is_empty());
        let client = build_http_client(url, clean_proxy)?;
        let part_path = part_path_for(dest);

        let existing_len = match tokio::fs::metadata(&part_path).await {
            Ok(meta) => meta.len(),
            Err(err) if err.kind() == ErrorKind::NotFound => 0,
            Err(err) => return Err(err.into()),
        };

        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }

        let mut request = client.get(url);
        if existing_len > 0 {
            request = request.header(RANGE, format!("bytes={existing_len}-"));
        }

        let response = tokio::select! {
            _ = cancel.cancelled() => return Err(CoreError::Cancelled),
            res = request.send() => res.map_err(|err| {
                CoreError::Other(sanitize_download_error(
                    &format!("download request failed: {}", format_error_chain(&err)),
                    clean_proxy,
                ))
            })?,
        };

        let status = response.status();
        if status == StatusCode::RANGE_NOT_SATISFIABLE && existing_len == 0 {
            let _ = remove_part_if_exists(&part_path).await;
            return Err(CoreError::Other(format!(
                "server rejected a fresh download request for {url}"
            )));
        }

        if status != StatusCode::RANGE_NOT_SATISFIABLE {
            if !status.is_success() {
                let _ = remove_part_if_exists(&part_path).await;
                return Err(CoreError::Other(sanitize_download_error(
                    &format!("download failed with HTTP status {status} for {url}"),
                    clean_proxy,
                )));
            }
            // A 416 with an existing `.part` means the staging file is already as long as the
            // remote object: skip streaming and let the validator decide whether it is usable.
            stream_response_to_part(
                response,
                &part_path,
                existing_len,
                clean_proxy,
                &cancel,
                &on_progress,
            )
            .await?;
        }
        if let Err(err) = validator(&part_path) {
            let _ = remove_part_if_exists(&part_path).await;
            return Err(err);
        }

        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }

        let final_size = tokio::fs::metadata(&part_path)
            .await
            .map(|meta| meta.len())
            .unwrap_or(0);
        let part_clone = part_path.clone();
        let dest_clone = dest.to_path_buf();
        tokio::task::spawn_blocking(move || {
            replace_file_atomically(&part_clone, &dest_clone, false)
        })
        .await
        .map_err(|err| CoreError::Storage(format!("atomic file commit failed: {err}")))??;

        on_progress(final_size, final_size);
        Ok(())
    }
}

async fn stream_response_to_part(
    response: Response,
    part_path: &Path,
    existing_len: u64,
    clean_proxy: Option<&str>,
    cancel: &CancellationToken,
    on_progress: &(impl Fn(u64, u64) + Send + Sync),
) -> CoreResult<u64> {
    let status = response.status();
    let expected_body_len = response.content_length();
    let content_range = response
        .headers()
        .get(CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(parse_content_range);

    let (start_offset, total_bytes, append_mode) = match status {
        StatusCode::PARTIAL_CONTENT if existing_len > 0 => {
            let (range_start, range_total) = match content_range {
                Some(parsed) => (parsed.start, parsed.total),
                None => (existing_len, None),
            };
            if range_start == existing_len {
                let total = range_total
                    .or_else(|| expected_body_len.map(|len| existing_len + len))
                    .unwrap_or(0);
                (existing_len, total, true)
            } else if range_start == 0 {
                let total = range_total.or(expected_body_len).unwrap_or(0);
                (0, total, false)
            } else {
                return Err(CoreError::Other(format!(
                    "server returned unexpected Content-Range start {range_start} for requested offset {existing_len}"
                )));
            }
        }
        _ => (0, expected_body_len.unwrap_or(0), false),
    };

    let mut open_opts = OpenOptions::new();
    open_opts.create(true).write(true);
    if append_mode {
        open_opts.append(true);
    } else {
        open_opts.truncate(true);
    }
    let mut file = open_opts.open(part_path).await?;

    let mut downloaded = start_offset;
    let mut received_this_request = 0u64;
    let mut stream = response.bytes_stream();

    loop {
        let next_chunk = tokio::select! {
            _ = cancel.cancelled() => {
                let _ = file.flush().await;
                drop(file);
                return Err(CoreError::Cancelled);
            }
            item = stream.next() => item,
        };

        match next_chunk {
            Some(Ok(chunk)) => {
                file.write_all(&chunk).await?;
                let chunk_len = chunk.len() as u64;
                downloaded += chunk_len;
                received_this_request += chunk_len;
                emit_in_progress(downloaded, total_bytes, on_progress);
            }
            Some(Err(err)) => {
                let _ = file.flush().await;
                drop(file);
                return Err(CoreError::Other(sanitize_download_error(
                    &format!("download stream interrupted: {}", format_error_chain(&err)),
                    clean_proxy,
                )));
            }
            None => break,
        }
    }

    if let Some(expected_body) = expected_body_len {
        if received_this_request < expected_body {
            let _ = file.flush().await;
            drop(file);
            return Err(CoreError::Other(format!(
                "download stream truncated: received {received_this_request} of {expected_body} bytes"
            )));
        }
    }

    file.flush().await?;
    file.sync_all().await?;
    drop(file);
    Ok(downloaded)
}

fn emit_in_progress(
    downloaded: u64,
    total_bytes: u64,
    on_progress: &(impl Fn(u64, u64) + Send + Sync),
) {
    if total_bytes > 0 {
        // Defer exact (total, total) completion until SHA-256 verification and atomic commit succeed.
        let capped = downloaded.min(total_bytes.saturating_sub(1));
        on_progress(capped, total_bytes);
    } else {
        on_progress(downloaded, 0);
    }
}

fn build_http_client(url: &str, clean_proxy: Option<&str>) -> CoreResult<Client> {
    let mut builder = Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(READ_TIMEOUT);

    if let Some(proxy_url) = clean_proxy {
        let parsed = Proxy::all(proxy_url).map_err(|err| {
            CoreError::Other(sanitize_download_error(
                &format!("invalid proxy URL: {}", format_error_chain(&err)),
                clean_proxy,
            ))
        })?;
        builder = builder.proxy(parsed);
    } else if is_loopback_http_url(url) {
        builder = builder.no_proxy();
    }

    builder.build().map_err(|err| {
        CoreError::Other(sanitize_download_error(
            &format!("failed to build HTTP client: {}", format_error_chain(&err)),
            clean_proxy,
        ))
    })
}

async fn compute_file_sha256_hex(path: &Path, cancel: &CancellationToken) -> CoreResult<String> {
    let mut file = tokio::fs::File::open(path).await?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; HASH_BUFFER_BYTES];

    loop {
        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }
        let read = file.read(&mut buf).await?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }

    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(&mut hex, "{byte:02x}");
    }
    Ok(hex)
}

async fn remove_part_if_exists(part_path: &Path) -> CoreResult<()> {
    match tokio::fs::remove_file(part_path).await {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err.into()),
    }
}

pub(crate) fn part_path_for(dest: &Path) -> PathBuf {
    let mut os = dest.as_os_str().to_os_string();
    os.push(".part");
    PathBuf::from(os)
}

struct ParsedContentRange {
    start: u64,
    total: Option<u64>,
}

fn parse_content_range(raw: &str) -> Option<ParsedContentRange> {
    let spec = raw.trim().strip_prefix("bytes ")?;
    let (range_part, total_part) = spec.split_once('/')?;
    let (start_str, _end_str) = range_part.split_once('-')?;
    let start = start_str.trim().parse::<u64>().ok()?;
    let total = if total_part.trim() == "*" {
        None
    } else {
        total_part.trim().parse::<u64>().ok()
    };
    Some(ParsedContentRange { start, total })
}

fn parse_content_range_total(raw: &str) -> Option<u64> {
    let spec = raw.trim().strip_prefix("bytes ")?;
    let (_range_part, total_part) = spec.split_once('/')?;
    if total_part.trim() == "*" {
        None
    } else {
        total_part.trim().parse::<u64>().ok()
    }
}

fn is_loopback_http_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    let Some(rest) = lower
        .strip_prefix("http://")
        .or_else(|| lower.strip_prefix("https://"))
    else {
        return false;
    };
    let host_port = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = if let Some(after_bracket) = host_port.strip_prefix('[') {
        after_bracket.split(']').next().unwrap_or("")
    } else {
        host_port.split(':').next().unwrap_or("")
    };
    matches!(host, "127.0.0.1" | "localhost" | "::1")
}

fn format_error_chain(err: &dyn StdError) -> String {
    let mut out = err.to_string();
    let mut current = err.source();
    while let Some(source) = current {
        let msg = source.to_string();
        if !out.contains(&msg) {
            out.push_str(": ");
            out.push_str(&msg);
        }
        current = source.source();
    }
    out
}

fn sanitize_download_error(raw: &str, proxy: Option<&str>) -> String {
    let mut sanitized = sanitize_secret_text(raw);
    if let Some(proxy_url) = proxy {
        if let Some((user, pass)) = extract_proxy_userinfo(proxy_url) {
            if !pass.is_empty() {
                sanitized = sanitized.replace(pass, "[REDACTED]");
            }
            if !user.is_empty() && !matches!(user, "http" | "https" | "socks" | "socks5") {
                sanitized = sanitized.replace(user, "[REDACTED]");
            }
        }
    }
    sanitized
}

fn extract_proxy_userinfo(proxy_url: &str) -> Option<(&str, &str)> {
    let after_scheme = proxy_url.split_once("://")?.1;
    let authority = after_scheme.split(['/', '?', '#']).next()?;
    let userinfo = authority.rsplit_once('@')?.0;
    match userinfo.split_once(':') {
        Some((user, pass)) => Some((user, pass)),
        None => Some((userinfo, "")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn part_path_appends_dot_part_without_replacing_extension() {
        assert_eq!(
            part_path_for(Path::new("/tmp/models/ggml-base.bin")),
            PathBuf::from("/tmp/models/ggml-base.bin.part")
        );
        assert_eq!(
            part_path_for(Path::new("/tmp/bin/ffmpeg")),
            PathBuf::from("/tmp/bin/ffmpeg.part")
        );
    }

    #[tokio::test]
    async fn cancelled_download_aborts_before_network() {
        let temp = tempfile::tempdir().unwrap();
        let dest = temp.path().join("asset.bin");
        let cancel = CancellationToken::new();
        cancel.cancel();

        let err = ResumableDownloader::download_verified(
            "http://127.0.0.1:1/unused.bin",
            &dest,
            &"0".repeat(64),
            None,
            cancel,
            |_, _| {},
        )
        .await
        .unwrap_err();

        assert_eq!(err, CoreError::Cancelled);
    }

    #[tokio::test]
    async fn proxy_credentials_are_redacted_in_error_messages() {
        let temp = tempfile::tempdir().unwrap();
        let dest = temp.path().join("asset.bin");

        for (proxy_url, user, pass) in [
            ("http://alice:secretpass@127.0.0.1:1", "alice", "secretpass"),
            (
                "socks5://bob:sockssecret99@127.0.0.1:1",
                "bob",
                "sockssecret99",
            ),
            (
                "socks5h://carol:socks5hsecret@127.0.0.1:1",
                "carol",
                "socks5hsecret",
            ),
        ] {
            let err = ResumableDownloader::download_verified(
                "http://127.0.0.1:1/unused.bin",
                &dest,
                &"0".repeat(64),
                Some(proxy_url),
                CancellationToken::new(),
                |_, _| {},
            )
            .await
            .unwrap_err();

            let rendered = err.to_string();
            assert!(
                !rendered.contains(pass),
                "leaked pass in display: {rendered}"
            );
            assert!(
                !rendered.contains(user),
                "leaked user in display: {rendered}"
            );
            let debug_str = format!("{err:?}");
            assert!(
                !debug_str.contains(pass),
                "leaked pass in debug: {debug_str}"
            );
            let json = err.to_json_value().to_string();
            assert!(!json.contains(pass), "leaked pass in json: {json}");
            assert_eq!(sanitize_secret_text(&rendered), rendered);
        }
    }

    #[tokio::test]
    async fn invalid_proxy_url_returns_sanitized_error() {
        let temp = tempfile::tempdir().unwrap();
        let dest = temp.path().join("asset.bin");
        let err = ResumableDownloader::download_verified(
            "http://127.0.0.1:1/unused.bin",
            &dest,
            &"0".repeat(64),
            Some("://bad-proxy"),
            CancellationToken::new(),
            |_, _| {},
        )
        .await
        .unwrap_err();
        assert!(matches!(err, CoreError::Other(_)));
    }
}
