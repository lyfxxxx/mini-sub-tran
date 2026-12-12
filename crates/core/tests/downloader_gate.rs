mod support;

use axum::routing::get;
use axum::Router;
use mini_sub_core::{
    resolve_asset_url, sha256_hex, CancellationToken, CoreError, MirrorConfig, ResumableDownloader,
};
use std::fs;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use support::mock_http::{DownloadRouteOptions, MockHttpServer};

fn deterministic_payload(len: usize) -> Vec<u8> {
    (0..len)
        .map(|idx| ((idx * 31 + (idx >> 8) * 17 + 7) & 0xff) as u8)
        .collect()
}

#[tokio::test]
async fn g2_1_downloader_resumes_range_verifies_sha256_and_resolves_cn_mirror() {
    // 1. China mirror URL resolution
    let gh_url = "https://github.com/org/repo/releases/download/v1/ffmpeg.zip";
    let hf_url = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base-q5_0.bin";
    let mirrors = MirrorConfig {
        github_mirror_prefix: Some("https://ghproxy.example/".to_string()),
        hf_mirror_base: Some("https://hf-mirror.com".to_string()),
        proxy_url: None,
    };
    assert_eq!(
        resolve_asset_url(gh_url, &mirrors),
        "https://ghproxy.example/https://github.com/org/repo/releases/download/v1/ffmpeg.zip"
    );
    assert_eq!(
        resolve_asset_url(hf_url, &mirrors),
        "https://hf-mirror.com/ggerganov/whisper.cpp/resolve/main/ggml-base-q5_0.bin"
    );

    // 2. Range resumption after 50% mid-stream drop
    let payload = deterministic_payload(128 * 1024);
    let expected_sha = sha256_hex(&payload);
    let server = MockHttpServer::start().await;
    server.register_download("/model.bin", payload.clone(), Some(64 * 1024));

    let temp = tempfile::tempdir().unwrap();
    let dest = temp.path().join("models").join("ggml-base.bin");
    let part = temp.path().join("models").join("ggml-base.bin.part");
    let url = server.url("/model.bin");

    let first_err = ResumableDownloader::download_verified(
        &url,
        &dest,
        &expected_sha,
        None,
        CancellationToken::new(),
        |_, _| {},
    )
    .await
    .expect_err("first request dropping at 64 KB should fail");
    assert!(
        !matches!(first_err, CoreError::DownloadIntegrityFailed),
        "mid-stream disconnect should preserve .part rather than fail integrity: {first_err:?}"
    );
    assert!(
        !dest.exists(),
        "partial download must not create final dest"
    );
    assert_eq!(
        fs::metadata(&part).unwrap().len(),
        64 * 1024,
        "partial file must retain 64 KB on disk"
    );

    let progress_events = Arc::new(Mutex::new(Vec::<(u64, u64)>::new()));
    let progress_clone = Arc::clone(&progress_events);
    ResumableDownloader::download_verified(
        &url,
        &dest,
        &expected_sha,
        None,
        CancellationToken::new(),
        move |done, total| {
            progress_clone.lock().unwrap().push((done, total));
        },
    )
    .await
    .expect("second request should resume via Range 206 and succeed");

    assert!(
        !part.exists(),
        ".part file should be removed after atomic commit"
    );
    assert_eq!(fs::read(&dest).unwrap(), payload);

    let requests = server.recorded_download_requests("/model.bin");
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].range_header, None);
    assert_eq!(requests[1].range_header.as_deref(), Some("bytes=65536-"));

    {
        let recorded_progress = progress_events.lock().unwrap();
        assert!(!recorded_progress.is_empty());
        let last = *recorded_progress.last().unwrap();
        assert_eq!(last, (128 * 1024, 128 * 1024));
    }

    // 3. Server rejecting Range with 200 OK restarts cleanly from byte 0 without duplicating bytes
    server.register_download_with_options(
        "/no-range.bin",
        DownloadRouteOptions::new(payload.clone()).with_honor_range(false),
    );
    let no_range_dest = temp.path().join("no-range.bin");
    let no_range_part = temp.path().join("no-range.bin.part");
    fs::write(&no_range_part, &payload[..32 * 1024]).unwrap();

    ResumableDownloader::download_verified(
        &server.url("/no-range.bin"),
        &no_range_dest,
        &expected_sha,
        None,
        CancellationToken::new(),
        |_, _| {},
    )
    .await
    .expect("200 OK fallback when Range is ignored should overwrite .part cleanly from byte 0");
    assert!(!no_range_part.exists());
    assert_eq!(fs::read(&no_range_dest).unwrap(), payload);

    // 4. Tampered 1-byte payload fails SHA-256 check, removes .part, and preserves existing valid <dest>
    let mut tampered = payload.clone();
    tampered[42] ^= 0x01;
    server.register_download("/tampered.bin", tampered, None);

    let err = ResumableDownloader::download_verified(
        &server.url("/tampered.bin"),
        &dest,
        &expected_sha,
        None,
        CancellationToken::new(),
        |_, _| {},
    )
    .await
    .unwrap_err();
    assert_eq!(err, CoreError::DownloadIntegrityFailed);
    assert!(!part.exists(), "corrupted .part must be removed");
    assert_eq!(
        fs::read(&dest).unwrap(),
        payload,
        "existing valid <dest> must remain byte-for-byte untouched"
    );
}

#[tokio::test]
async fn downloader_aborts_promptly_on_mid_stream_cancellation() {
    let payload = deterministic_payload(64 * 1024);
    let expected_sha = sha256_hex(&payload);

    let server = MockHttpServer::start().await;
    server.register_download_with_options(
        "/slow.bin",
        DownloadRouteOptions::new(payload)
            .with_chunk_size(4096)
            .with_chunk_delay(Duration::from_millis(50)),
    );

    let temp = tempfile::tempdir().unwrap();
    let dest = temp.path().join("slow.bin");
    let cancel = CancellationToken::new();
    let cancel_trigger = cancel.clone();

    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(90)).await;
        cancel_trigger.cancel();
    });

    let err = ResumableDownloader::download_verified(
        &server.url("/slow.bin"),
        &dest,
        &expected_sha,
        None,
        cancel,
        |_, _| {},
    )
    .await
    .unwrap_err();

    assert_eq!(err, CoreError::Cancelled);
    assert!(!dest.exists());
}

#[tokio::test]
async fn mock_http_server_supports_mounting_custom_axum_router_routes() {
    let custom_router = Router::new().route("/healthz", get(|| async { "ok" }));
    let server = MockHttpServer::builder()
        .merge(custom_router)
        .with_download("/file.txt", DownloadRouteOptions::new(b"hello".to_vec()))
        .start()
        .await;

    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let health = client
        .get(server.url("/healthz"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert_eq!(health, "ok");

    let file = client
        .get(server.url("/file.txt"))
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    assert_eq!(&file[..], b"hello");
}

#[tokio::test]
async fn downloader_handles_416_for_completed_and_stale_part_files() {
    let payload = deterministic_payload(32 * 1024);
    let expected_sha = sha256_hex(&payload);
    let server = MockHttpServer::start().await;
    server.register_download("/exact.bin", payload.clone(), None);

    let temp = tempfile::tempdir().unwrap();
    // Case A: `.part` is already 100% complete and valid -> 416 commits without re-downloading.
    let complete_dest = temp.path().join("complete.bin");
    let complete_part = temp.path().join("complete.bin.part");
    fs::write(&complete_part, &payload).unwrap();

    ResumableDownloader::download_verified(
        &server.url("/exact.bin"),
        &complete_dest,
        &expected_sha,
        None,
        CancellationToken::new(),
        |_, _| {},
    )
    .await
    .expect("valid complete .part receiving 416 should commit directly");
    assert!(!complete_part.exists());
    assert_eq!(fs::read(&complete_dest).unwrap(), payload);
    assert_eq!(server.recorded_download_requests("/exact.bin").len(), 1);

    // Case B: `.part` is oversized/stale -> 416 clears stale `.part` and restarts cleanly from byte 0.
    let stale_dest = temp.path().join("stale.bin");
    let stale_part = temp.path().join("stale.bin.part");
    fs::write(&stale_part, deterministic_payload(40 * 1024)).unwrap();

    ResumableDownloader::download_verified(
        &server.url("/exact.bin"),
        &stale_dest,
        &expected_sha,
        None,
        CancellationToken::new(),
        |_, _| {},
    )
    .await
    .expect("oversized stale .part should recover via fresh GET");
    assert!(!stale_part.exists());
    assert_eq!(fs::read(&stale_dest).unwrap(), payload);
    assert_eq!(server.recorded_download_requests("/exact.bin").len(), 3);
}

#[tokio::test]
async fn download_with_validator_commits_only_after_the_validator_accepts_the_partial_file() {
    let server = MockHttpServer::start().await;
    let mut payload = b"GGML".to_vec();
    payload.extend(deterministic_payload(32 * 1024));
    server.register_download("/custom.bin", payload.clone(), None);

    let temp = tempfile::tempdir().unwrap();
    let dest = temp.path().join("models").join("custom.bin");
    let part = temp.path().join("models").join("custom.bin.part");
    let seen_part = Arc::new(Mutex::new(Vec::<bool>::new()));
    let seen_clone = Arc::clone(&seen_part);

    ResumableDownloader::download_with_validator(
        &server.url("/custom.bin"),
        &dest,
        None,
        CancellationToken::new(),
        |_, _| {},
        move |candidate| {
            // The validator must inspect the staging file, never the final destination.
            seen_clone.lock().unwrap().push(candidate.exists());
            assert_eq!(candidate.file_name().unwrap(), "custom.bin.part");
            assert!(candidate.to_string_lossy().ends_with(".part"));
            let bytes = fs::read(candidate).map_err(|err| CoreError::Storage(err.to_string()))?;
            if bytes.starts_with(b"GGML") {
                Ok(())
            } else {
                Err(CoreError::InvalidWorkflow(
                    "invalid GGML model header: wrong magic number".to_string(),
                ))
            }
        },
    )
    .await
    .expect("magic-valid payload must commit");

    assert_eq!(*seen_part.lock().unwrap(), vec![true]);
    assert!(!part.exists(), ".part must be renamed away after commit");
    assert_eq!(fs::read(&dest).unwrap(), payload);
}

#[tokio::test]
async fn download_with_validator_rolls_back_corrupt_payloads_and_keeps_destination_intact() {
    let server = MockHttpServer::start().await;
    server.register_download("/broken.bin", deterministic_payload(8 * 1024), None);

    let temp = tempfile::tempdir().unwrap();
    let dest = temp.path().join("broken.bin");
    let part = temp.path().join("broken.bin.part");
    fs::write(&dest, b"previous-good-model").unwrap();

    let err = ResumableDownloader::download_with_validator(
        &server.url("/broken.bin"),
        &dest,
        None,
        CancellationToken::new(),
        |_, _| {},
        |candidate| {
            let bytes = fs::read(candidate).map_err(|e| CoreError::Storage(e.to_string()))?;
            if bytes.starts_with(b"GGML") {
                Ok(())
            } else {
                Err(CoreError::InvalidWorkflow(
                    "invalid GGML model header: wrong magic number".to_string(),
                ))
            }
        },
    )
    .await
    .unwrap_err();

    assert!(matches!(err, CoreError::InvalidWorkflow(_)));
    assert!(
        !part.exists(),
        "rejected payload must delete the staging file"
    );
    assert_eq!(
        fs::read(&dest).unwrap(),
        b"previous-good-model",
        "a failing validator must never overwrite the existing destination"
    );
}

#[tokio::test]
async fn download_with_validator_resumes_an_existing_partial_file() {
    let server = MockHttpServer::start().await;
    let mut payload = b"GGML".to_vec();
    payload.extend(deterministic_payload(96 * 1024));
    server.register_download("/resume.bin", payload.clone(), None);

    let temp = tempfile::tempdir().unwrap();
    let dest = temp.path().join("resume.bin");
    let part = temp.path().join("resume.bin.part");
    fs::write(&part, &payload[..48 * 1024]).unwrap();

    ResumableDownloader::download_with_validator(
        &server.url("/resume.bin"),
        &dest,
        None,
        CancellationToken::new(),
        |_, _| {},
        |_| Ok(()),
    )
    .await
    .expect("resumable custom download must commit");

    assert_eq!(fs::read(&dest).unwrap(), payload);
    let requests = server.recorded_download_requests("/resume.bin");
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].range_header.as_deref(),
        Some(format!("bytes={}-", 48 * 1024).as_str())
    );
}
