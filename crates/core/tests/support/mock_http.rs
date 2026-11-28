use axum::body::{Body, Bytes};
use axum::extract::Request;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::MethodRouter;
use axum::Router;
use futures_util::stream;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

/// Configuration for a mock download endpoint served by `MockHttpServer`.
#[derive(Debug, Clone)]
pub struct DownloadRouteOptions {
    pub payload: Vec<u8>,
    /// Cuts the response stream after sending `n` bytes once (without Range or starting at 0).
    pub fail_after_bytes: Option<usize>,
    /// Whether to honor HTTP `Range` requests with `206 Partial Content`.
    pub honor_range: bool,
    /// Optional delay between streamed chunks (useful for deterministic cancellation tests).
    pub chunk_delay: Option<Duration>,
    /// Size of each streamed chunk in bytes.
    pub chunk_size: usize,
}

impl DownloadRouteOptions {
    pub fn new(payload: Vec<u8>) -> Self {
        Self {
            payload,
            fail_after_bytes: None,
            honor_range: true,
            chunk_delay: None,
            chunk_size: 16 * 1024,
        }
    }

    pub fn with_fail_after_bytes(mut self, bytes: usize) -> Self {
        self.fail_after_bytes = Some(bytes);
        self
    }

    pub fn with_honor_range(mut self, honor_range: bool) -> Self {
        self.honor_range = honor_range;
        self
    }

    pub fn with_chunk_delay(mut self, delay: Duration) -> Self {
        self.chunk_delay = Some(delay);
        self
    }

    pub fn with_chunk_size(mut self, chunk_size: usize) -> Self {
        self.chunk_size = chunk_size.max(1);
        self
    }
}

/// Metadata captured for each incoming request to a registered mock download path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedDownloadRequest {
    pub path: String,
    pub range_header: Option<String>,
}

#[derive(Debug, Clone)]
struct DownloadRouteEntry {
    options: DownloadRouteOptions,
    drop_armed: bool,
}

#[derive(Debug, Default)]
struct MockDownloadRegistry {
    routes: HashMap<String, DownloadRouteEntry>,
    requests: Vec<RecordedDownloadRequest>,
}

/// Alias matching plan terminology (`MockServer::start`).
pub type MockServer = MockHttpServer;

/// Builder for composing custom `axum::Router` endpoints (Cloud ASR, LLM, downloads) on one `127.0.0.1:0` server.
pub struct MockHttpServerBuilder {
    router: Router,
    registry: Arc<Mutex<MockDownloadRegistry>>,
}

impl Default for MockHttpServerBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl MockHttpServerBuilder {
    pub fn new() -> Self {
        Self {
            router: Router::new(),
            registry: Arc::new(Mutex::new(MockDownloadRegistry::default())),
        }
    }

    /// Attaches a route directly to the underlying `axum::Router`.
    pub fn route(mut self, path: &str, method_router: MethodRouter) -> Self {
        self.router = self.router.route(path, method_router);
        self
    }

    /// Merges an external `axum::Router` (e.g. Cloud ASR or LLM mock routes).
    pub fn merge(mut self, other: Router) -> Self {
        self.router = self.router.merge(other);
        self
    }

    /// Nests an external `axum::Router` beneath `path`.
    pub fn nest(mut self, path: &str, other: Router) -> Self {
        self.router = self.router.nest(path, other);
        self
    }

    /// Registers a mock download route before starting the server.
    pub fn with_download(self, path: impl Into<String>, options: DownloadRouteOptions) -> Self {
        insert_download_route(&self.registry, path.into(), options);
        self
    }

    /// Binds `127.0.0.1:0` and launches the local mock HTTP server in the background.
    pub async fn start(self) -> MockHttpServer {
        let registry = self.registry;
        let registry_for_fallback = Arc::clone(&registry);
        let app = self.router.fallback(move |request: Request| {
            let reg = Arc::clone(&registry_for_fallback);
            async move { handle_registered_download(reg, request).await }
        });

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind local mock HTTP server on 127.0.0.1:0");
        let addr = listener
            .local_addr()
            .expect("resolve local mock HTTP server address");

        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
        let task = tokio::spawn(async move {
            let server = axum::serve(listener, app).with_graceful_shutdown(async move {
                let _ = shutdown_rx.await;
            });
            let _ = server.await;
        });

        MockHttpServer {
            addr,
            registry,
            shutdown_tx: Some(shutdown_tx),
            task: Some(task),
        }
    }
}

/// Extensible local `127.0.0.1:0` `axum` mock HTTP server for download, Cloud ASR, and LLM tests.
pub struct MockHttpServer {
    addr: SocketAddr,
    registry: Arc<Mutex<MockDownloadRegistry>>,
    shutdown_tx: Option<oneshot::Sender<()>>,
    task: Option<JoinHandle<()>>,
}

impl MockHttpServer {
    /// Starts an empty `MockHttpServer` ready for dynamic download registration.
    pub async fn start() -> Self {
        Self::builder().start().await
    }

    /// Starts a `MockHttpServer` with a pre-built `axum::Router` mounted alongside download fallback handling.
    pub async fn start_with_router(router: Router) -> Self {
        Self::builder().merge(router).start().await
    }

    /// Returns a builder for composing custom `axum::Router` routes onto the local server.
    pub fn builder() -> MockHttpServerBuilder {
        MockHttpServerBuilder::new()
    }

    /// Returns the bound socket address (`127.0.0.1:<port>`).
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Returns the base HTTP URL without trailing slash (e.g. `http://127.0.0.1:54321`).
    pub fn base_url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// Builds a full URL for `path` under this mock server.
    pub fn url(&self, path: &str) -> String {
        let normalized = normalize_route_path(path);
        format!("{}{}", self.base_url(), normalized)
    }

    /// Registers or replaces a download payload at `path`, optionally dropping the first response after `fail_after_bytes`.
    pub fn register_download(
        &self,
        path: impl Into<String>,
        payload: Vec<u8>,
        fail_after_bytes: Option<usize>,
    ) {
        let mut opts = DownloadRouteOptions::new(payload);
        opts.fail_after_bytes = fail_after_bytes;
        self.register_download_with_options(path, opts);
    }

    /// Registers or replaces a download route with full options.
    pub fn register_download_with_options(
        &self,
        path: impl Into<String>,
        options: DownloadRouteOptions,
    ) {
        insert_download_route(&self.registry, path.into(), options);
    }

    /// Returns all recorded requests targeting `path`.
    pub fn recorded_download_requests(&self, path: &str) -> Vec<RecordedDownloadRequest> {
        let normalized = normalize_route_path(path);
        self.registry
            .lock()
            .expect("mock registry lock")
            .requests
            .iter()
            .filter(|req| req.path == normalized)
            .cloned()
            .collect()
    }

    /// Returns all recorded download requests across all paths.
    pub fn all_download_requests(&self) -> Vec<RecordedDownloadRequest> {
        self.registry
            .lock()
            .expect("mock registry lock")
            .requests
            .clone()
    }
}

impl Drop for MockHttpServer {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

fn normalize_route_path(path: &str) -> String {
    if path.starts_with('/') {
        path.to_string()
    } else {
        format!("/{path}")
    }
}

fn insert_download_route(
    registry: &Arc<Mutex<MockDownloadRegistry>>,
    path: String,
    options: DownloadRouteOptions,
) {
    let normalized = normalize_route_path(&path);
    let drop_armed = options.fail_after_bytes.is_some();
    let mut guard = registry.lock().expect("mock registry lock");
    guard.routes.insert(
        normalized,
        DownloadRouteEntry {
            options,
            drop_armed,
        },
    );
}

async fn handle_registered_download(
    registry: Arc<Mutex<MockDownloadRegistry>>,
    request: Request,
) -> Response {
    let path = request.uri().path().to_string();
    let range_header = request
        .headers()
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .map(ToString::to_string);

    let (options, should_fail_after) = {
        let mut guard = registry.lock().expect("mock registry lock");
        guard.requests.push(RecordedDownloadRequest {
            path: path.clone(),
            range_header: range_header.clone(),
        });

        let Some(entry) = guard.routes.get_mut(&path) else {
            return (StatusCode::NOT_FOUND, "not found").into_response();
        };

        let fail_after = if entry.drop_armed {
            entry.drop_armed = false;
            entry.options.fail_after_bytes
        } else {
            None
        };
        (entry.options.clone(), fail_after)
    };

    let total_len = options.payload.len();
    if options.honor_range {
        if let Some(raw_range) = range_header.as_deref() {
            match parse_byte_range(raw_range, total_len) {
                RangeParse::Valid { start, end } => {
                    let slice = options.payload[start..=end].to_vec();
                    let content_len = slice.len();
                    let body = build_stream_body(
                        slice,
                        should_fail_after,
                        options.chunk_size,
                        options.chunk_delay,
                    );
                    return Response::builder()
                        .status(StatusCode::PARTIAL_CONTENT)
                        .header(header::ACCEPT_RANGES, "bytes")
                        .header(
                            header::CONTENT_RANGE,
                            format!("bytes {start}-{end}/{total_len}"),
                        )
                        .header(header::CONTENT_LENGTH, content_len.to_string())
                        .body(body)
                        .expect("build 206 partial content response");
                }
                RangeParse::NotSatisfiable => {
                    return Response::builder()
                        .status(StatusCode::RANGE_NOT_SATISFIABLE)
                        .header(header::CONTENT_RANGE, format!("bytes */{total_len}"))
                        .body(Body::empty())
                        .expect("build 416 response");
                }
                RangeParse::Ignored => {}
            }
        }
    }

    let body = build_stream_body(
        options.payload,
        should_fail_after,
        options.chunk_size,
        options.chunk_delay,
    );
    let mut builder = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_LENGTH, total_len.to_string());
    if options.honor_range {
        builder = builder.header(header::ACCEPT_RANGES, "bytes");
    }
    builder.body(body).expect("build 200 OK response")
}

fn build_stream_body(
    payload: Vec<u8>,
    fail_after_bytes: Option<usize>,
    chunk_size: usize,
    chunk_delay: Option<Duration>,
) -> Body {
    let limit = fail_after_bytes.map(|n| n.min(payload.len()));
    let to_send = match limit {
        Some(n) => payload[..n].to_vec(),
        None => payload,
    };

    let mut chunks: Vec<Result<Bytes, std::io::Error>> = to_send
        .chunks(chunk_size.max(1))
        .map(|chunk| Ok(Bytes::copy_from_slice(chunk)))
        .collect();

    if limit.is_some() {
        chunks.push(Err(std::io::Error::new(
            std::io::ErrorKind::ConnectionReset,
            "simulated mid-stream connection drop",
        )));
    }

    let s = stream::unfold(chunks.into_iter(), move |mut iter| async move {
        let next = iter.next()?;
        if next.is_err() {
            // Give hyper time to flush headers and preceding bytes over TCP before aborting.
            tokio::time::sleep(Duration::from_millis(20)).await;
        } else if let Some(delay) = chunk_delay {
            tokio::time::sleep(delay).await;
        }
        Some((next, iter))
    });

    Body::from_stream(s)
}

enum RangeParse {
    Valid { start: usize, end: usize },
    NotSatisfiable,
    Ignored,
}

fn parse_byte_range(raw: &str, total_len: usize) -> RangeParse {
    let Some(spec) = raw.trim().strip_prefix("bytes=") else {
        return RangeParse::Ignored;
    };
    if spec.contains(',') {
        return RangeParse::Ignored;
    }
    let Some((start_str, end_str)) = spec.split_once('-') else {
        return RangeParse::Ignored;
    };
    if start_str.is_empty() {
        return RangeParse::Ignored;
    }
    let Ok(start) = start_str.trim().parse::<usize>() else {
        return RangeParse::Ignored;
    };
    if total_len == 0 || start >= total_len {
        return RangeParse::NotSatisfiable;
    }
    let end = if end_str.trim().is_empty() {
        total_len - 1
    } else {
        let Ok(parsed_end) = end_str.trim().parse::<usize>() else {
            return RangeParse::Ignored;
        };
        if parsed_end < start {
            return RangeParse::NotSatisfiable;
        }
        parsed_end.min(total_len - 1)
    };
    RangeParse::Valid { start, end }
}

/// Helper to extract headers cleanly from mock routes when needed by Phase 2 tasks.
pub fn header_str<'a>(headers: &'a HeaderMap, name: &header::HeaderName) -> Option<&'a str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}
