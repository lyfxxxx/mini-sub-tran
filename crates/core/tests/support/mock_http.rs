use axum::body::{to_bytes, Body, Bytes};
use axum::extract::Request;
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::MethodRouter;
use axum::Router;
use futures_util::stream;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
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

/// Word entry returned in mock Cloud ASR `verbose_json` responses.
#[derive(Debug, Clone, Serialize)]
pub struct MockAsrWord {
    pub word: String,
    pub start: f64,
    pub end: f64,
}

/// Segment entry returned in mock Cloud ASR `verbose_json` responses.
#[derive(Debug, Clone, Serialize)]
pub struct MockAsrSegment {
    pub id: u32,
    pub start: f64,
    pub end: f64,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub words: Option<Vec<MockAsrWord>>,
}

/// Programmable Cloud ASR mock response modes for `/audio/transcriptions` endpoints.
#[derive(Debug, Clone)]
pub enum MockAsrResponse {
    VerboseJson {
        language: Option<String>,
        duration: f64,
        text: String,
        segments: Vec<MockAsrSegment>,
        words: Vec<MockAsrWord>,
    },
    Srt(String),
    Vtt(String),
    TextOnly {
        text: String,
    },
    StatusError {
        status: StatusCode,
        body: String,
    },
    Delayed {
        delay: Duration,
        inner: Box<MockAsrResponse>,
    },
}

/// Captured multipart Cloud ASR upload request for assertions in tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedAsrRequest {
    pub path: String,
    pub authorization: Option<String>,
    pub model: Option<String>,
    pub response_format: Option<String>,
    pub language: Option<String>,
    pub timestamp_granularities: Vec<String>,
    pub file_name: Option<String>,
    pub file_content_type: Option<String>,
    pub file_size: usize,
    pub file_bytes: Vec<u8>,
}

/// Programmable usage payload for mock OpenAI Chat Completions responses.
#[derive(Debug, Clone, Default)]
pub struct MockLlmUsage {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub openai_cached_tokens: Option<u64>,
    pub deepseek_cache_hit_tokens: Option<u64>,
    pub deepseek_cache_miss_tokens: Option<u64>,
    pub reasoning_tokens: Option<u64>,
}

/// Programmable OpenAI Chat Completions mock response modes for `/chat/completions` endpoints.
#[derive(Debug, Clone)]
pub enum MockLlmResponse {
    JsonContent {
        content: String,
        usage: Option<MockLlmUsage>,
    },
    RawJsonBody {
        status: StatusCode,
        body: String,
    },
    StatusError {
        status: StatusCode,
        body: String,
        retry_after_secs: Option<u64>,
    },
    Delayed {
        delay: Duration,
        inner: Box<MockLlmResponse>,
    },
}

/// Captured OpenAI Chat Completions request for assertions in tests.
#[derive(Debug, Clone)]
pub struct RecordedLlmRequest {
    pub path: String,
    pub authorization: Option<String>,
    pub raw_body: String,
    pub body_json: Value,
}

pub type MockLlmHandler = Arc<dyn Fn(&RecordedLlmRequest) -> MockLlmResponse + Send + Sync>;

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

#[derive(Debug, Clone)]
struct AsrRouteEntry {
    queue: VecDeque<MockAsrResponse>,
    fallback: MockAsrResponse,
}

#[derive(Debug, Default)]
struct MockAsrRegistry {
    routes: HashMap<String, AsrRouteEntry>,
    requests: Vec<RecordedAsrRequest>,
}

#[derive(Clone)]
enum LlmRouteMode {
    Sequence {
        queue: VecDeque<MockLlmResponse>,
        fallback: MockLlmResponse,
    },
    Handler(MockLlmHandler),
}

#[derive(Default)]
struct MockLlmRegistry {
    routes: HashMap<String, LlmRouteMode>,
    requests: Vec<RecordedLlmRequest>,
}

/// Alias matching plan terminology (`MockServer::start`).
pub type MockServer = MockHttpServer;

/// Builder for composing custom `axum::Router` endpoints (Cloud ASR, LLM, downloads) on one `127.0.0.1:0` server.
pub struct MockHttpServerBuilder {
    router: Router,
    registry: Arc<Mutex<MockDownloadRegistry>>,
    asr_registry: Arc<Mutex<MockAsrRegistry>>,
    llm_registry: Arc<Mutex<MockLlmRegistry>>,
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
            asr_registry: Arc::new(Mutex::new(MockAsrRegistry::default())),
            llm_registry: Arc::new(Mutex::new(MockLlmRegistry::default())),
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

    /// Registers a mock Cloud ASR endpoint before starting the server.
    pub fn with_asr(self, path: impl Into<String>, response: MockAsrResponse) -> Self {
        insert_asr_route(&self.asr_registry, path.into(), vec![response]);
        self
    }

    /// Registers a mock OpenAI Chat Completions endpoint before starting the server.
    pub fn with_llm(self, path: impl Into<String>, response: MockLlmResponse) -> Self {
        insert_llm_sequence_route(&self.llm_registry, path.into(), vec![response]);
        self
    }

    /// Registers a mock OpenAI Chat Completions response sequence before starting the server.
    pub fn with_llm_sequence(
        self,
        path: impl Into<String>,
        responses: Vec<MockLlmResponse>,
    ) -> Self {
        insert_llm_sequence_route(&self.llm_registry, path.into(), responses);
        self
    }

    /// Registers a dynamic handler for an OpenAI Chat Completions route before starting the server.
    pub fn with_llm_handler(
        self,
        path: impl Into<String>,
        handler: impl Fn(&RecordedLlmRequest) -> MockLlmResponse + Send + Sync + 'static,
    ) -> Self {
        insert_llm_handler_route(&self.llm_registry, path.into(), Arc::new(handler));
        self
    }

    /// Binds `127.0.0.1:0` and launches the local mock HTTP server in the background.
    pub async fn start(self) -> MockHttpServer {
        let registry = self.registry;
        let asr_registry = self.asr_registry;
        let llm_registry = self.llm_registry;
        let dl_for_fallback = Arc::clone(&registry);
        let asr_for_fallback = Arc::clone(&asr_registry);
        let llm_for_fallback = Arc::clone(&llm_registry);
        let app = self.router.fallback(move |request: Request| {
            let dl_reg = Arc::clone(&dl_for_fallback);
            let asr_reg = Arc::clone(&asr_for_fallback);
            let llm_reg = Arc::clone(&llm_for_fallback);
            async move { handle_fallback(dl_reg, asr_reg, llm_reg, request).await }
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
            asr_registry,
            llm_registry,
            shutdown_tx: Some(shutdown_tx),
            task: Some(task),
        }
    }
}

/// Extensible local `127.0.0.1:0` `axum` mock HTTP server for download, Cloud ASR, and LLM tests.
pub struct MockHttpServer {
    addr: SocketAddr,
    registry: Arc<Mutex<MockDownloadRegistry>>,
    asr_registry: Arc<Mutex<MockAsrRegistry>>,
    llm_registry: Arc<Mutex<MockLlmRegistry>>,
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

    /// Registers or replaces a Cloud ASR endpoint returning `response` for every POST to `path`.
    pub fn register_asr(&self, path: impl Into<String>, response: MockAsrResponse) {
        insert_asr_route(&self.asr_registry, path.into(), vec![response]);
    }

    /// Registers or replaces a Cloud ASR endpoint returning `responses` in sequence (repeating the last).
    pub fn register_asr_sequence(&self, path: impl Into<String>, responses: Vec<MockAsrResponse>) {
        insert_asr_route(&self.asr_registry, path.into(), responses);
    }

    /// Returns all recorded Cloud ASR multipart requests targeting `path`.
    pub fn recorded_asr_requests(&self, path: &str) -> Vec<RecordedAsrRequest> {
        let normalized = normalize_route_path(path);
        self.asr_registry
            .lock()
            .expect("mock asr registry lock")
            .requests
            .iter()
            .filter(|req| req.path == normalized)
            .cloned()
            .collect()
    }

    /// Returns all recorded Cloud ASR multipart requests across all paths.
    pub fn all_asr_requests(&self) -> Vec<RecordedAsrRequest> {
        self.asr_registry
            .lock()
            .expect("mock asr registry lock")
            .requests
            .clone()
    }

    /// Registers or replaces an OpenAI Chat Completions endpoint returning `response` for every POST to `path`.
    pub fn register_llm(&self, path: impl Into<String>, response: MockLlmResponse) {
        insert_llm_sequence_route(&self.llm_registry, path.into(), vec![response]);
    }

    /// Registers or replaces an OpenAI Chat Completions endpoint returning `responses` in sequence (repeating the last).
    pub fn register_llm_sequence(&self, path: impl Into<String>, responses: Vec<MockLlmResponse>) {
        insert_llm_sequence_route(&self.llm_registry, path.into(), responses);
    }

    /// Registers or replaces an OpenAI Chat Completions endpoint handled dynamically by `handler`.
    pub fn register_llm_handler(
        &self,
        path: impl Into<String>,
        handler: impl Fn(&RecordedLlmRequest) -> MockLlmResponse + Send + Sync + 'static,
    ) {
        insert_llm_handler_route(&self.llm_registry, path.into(), Arc::new(handler));
    }

    /// Returns all recorded LLM JSON requests targeting `path`.
    pub fn recorded_llm_requests(&self, path: &str) -> Vec<RecordedLlmRequest> {
        let normalized = normalize_route_path(path);
        self.llm_registry
            .lock()
            .expect("mock llm registry lock")
            .requests
            .iter()
            .filter(|req| req.path == normalized)
            .cloned()
            .collect()
    }

    /// Returns all recorded LLM JSON requests across all paths.
    pub fn all_llm_requests(&self) -> Vec<RecordedLlmRequest> {
        self.llm_registry
            .lock()
            .expect("mock llm registry lock")
            .requests
            .clone()
    }

    /// Clears recorded LLM requests targeting `path`.
    pub fn clear_llm_requests(&self, path: &str) {
        let normalized = normalize_route_path(path);
        self.llm_registry
            .lock()
            .expect("mock llm registry lock")
            .requests
            .retain(|req| req.path != normalized);
    }

    /// Clears all recorded LLM requests across all paths.
    pub fn clear_all_llm_requests(&self) {
        self.llm_registry
            .lock()
            .expect("mock llm registry lock")
            .requests
            .clear();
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

fn insert_asr_route(
    registry: &Arc<Mutex<MockAsrRegistry>>,
    path: String,
    responses: Vec<MockAsrResponse>,
) {
    let normalized = normalize_route_path(&path);
    let fallback = responses
        .last()
        .cloned()
        .unwrap_or_else(|| MockAsrResponse::StatusError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            body: "empty mock ASR response sequence".to_string(),
        });
    let queue = VecDeque::from(responses);
    let mut guard = registry.lock().expect("mock asr registry lock");
    guard
        .routes
        .insert(normalized, AsrRouteEntry { queue, fallback });
}

fn insert_llm_sequence_route(
    registry: &Arc<Mutex<MockLlmRegistry>>,
    path: String,
    responses: Vec<MockLlmResponse>,
) {
    let normalized = normalize_route_path(&path);
    let fallback = responses
        .last()
        .cloned()
        .unwrap_or_else(|| MockLlmResponse::StatusError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            body: "empty mock LLM response sequence".to_string(),
            retry_after_secs: None,
        });
    let queue = VecDeque::from(responses);
    let mut guard = registry.lock().expect("mock llm registry lock");
    guard
        .routes
        .insert(normalized, LlmRouteMode::Sequence { queue, fallback });
}

fn insert_llm_handler_route(
    registry: &Arc<Mutex<MockLlmRegistry>>,
    path: String,
    handler: MockLlmHandler,
) {
    let normalized = normalize_route_path(&path);
    let mut guard = registry.lock().expect("mock llm registry lock");
    guard
        .routes
        .insert(normalized, LlmRouteMode::Handler(handler));
}

async fn handle_fallback(
    dl_registry: Arc<Mutex<MockDownloadRegistry>>,
    asr_registry: Arc<Mutex<MockAsrRegistry>>,
    llm_registry: Arc<Mutex<MockLlmRegistry>>,
    request: Request,
) -> Response {
    if request.method() == Method::POST {
        let path = request.uri().path().to_string();
        let has_asr_route = asr_registry
            .lock()
            .expect("mock asr registry lock")
            .routes
            .contains_key(&path);
        if has_asr_route {
            return handle_registered_asr(asr_registry, request).await;
        }
        let has_llm_route = llm_registry
            .lock()
            .expect("mock llm registry lock")
            .routes
            .contains_key(&path);
        if has_llm_route {
            return handle_registered_llm(llm_registry, request).await;
        }
    }
    handle_registered_download(dl_registry, request).await
}

async fn handle_registered_llm(
    registry: Arc<Mutex<MockLlmRegistry>>,
    request: Request,
) -> Response {
    let path = request.uri().path().to_string();
    let authorization =
        header_str(request.headers(), &header::AUTHORIZATION).map(ToString::to_string);
    let body_bytes = match to_bytes(request.into_body(), 16 * 1024 * 1024).await {
        Ok(b) => b,
        Err(err) => {
            return (
                StatusCode::BAD_REQUEST,
                format!("failed to read LLM request body: {err}"),
            )
                .into_response();
        }
    };
    let raw_body = String::from_utf8_lossy(&body_bytes).into_owned();
    let body_json: Value = serde_json::from_str(&raw_body).unwrap_or(Value::Null);
    let recorded = RecordedLlmRequest {
        path: path.clone(),
        authorization,
        raw_body,
        body_json,
    };

    enum Selected {
        Ready(MockLlmResponse),
        Dynamic(MockLlmHandler),
        Missing,
    }

    let selected = {
        let mut guard = registry.lock().expect("mock llm registry lock");
        guard.requests.push(recorded.clone());
        match guard.routes.get_mut(&path) {
            Some(LlmRouteMode::Sequence { queue, fallback }) => {
                Selected::Ready(queue.pop_front().unwrap_or_else(|| fallback.clone()))
            }
            Some(LlmRouteMode::Handler(handler)) => Selected::Dynamic(Arc::clone(handler)),
            None => Selected::Missing,
        }
    };

    let response = match selected {
        Selected::Ready(resp) => resp,
        Selected::Dynamic(handler) => handler(&recorded),
        Selected::Missing => return (StatusCode::NOT_FOUND, "llm route not found").into_response(),
    };

    render_llm_response(response).await
}

fn render_llm_response(
    response: MockLlmResponse,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Response> + Send>> {
    Box::pin(async move {
        match response {
            MockLlmResponse::Delayed { delay, inner } => {
                tokio::time::sleep(delay).await;
                render_llm_response(*inner).await
            }
            MockLlmResponse::JsonContent { content, usage } => {
                let mut payload = json!({
                    "id": "chatcmpl-mock",
                    "object": "chat.completion",
                    "choices": [
                        {
                            "index": 0,
                            "message": {
                                "role": "assistant",
                                "content": content,
                            },
                            "finish_reason": "stop"
                        }
                    ]
                });
                if let Some(u) = usage {
                    let mut usage_obj = serde_json::Map::new();
                    usage_obj.insert("prompt_tokens".to_string(), json!(u.prompt_tokens));
                    usage_obj.insert("completion_tokens".to_string(), json!(u.completion_tokens));
                    usage_obj.insert(
                        "total_tokens".to_string(),
                        json!(u.prompt_tokens + u.completion_tokens),
                    );
                    if let Some(cached) = u.openai_cached_tokens {
                        usage_obj.insert(
                            "prompt_tokens_details".to_string(),
                            json!({ "cached_tokens": cached }),
                        );
                    }
                    if let Some(hit) = u.deepseek_cache_hit_tokens {
                        usage_obj.insert("prompt_cache_hit_tokens".to_string(), json!(hit));
                    }
                    if let Some(miss) = u.deepseek_cache_miss_tokens {
                        usage_obj.insert("prompt_cache_miss_tokens".to_string(), json!(miss));
                    }
                    if let Some(reasoning) = u.reasoning_tokens {
                        usage_obj.insert(
                            "completion_tokens_details".to_string(),
                            json!({ "reasoning_tokens": reasoning }),
                        );
                    }
                    payload["usage"] = Value::Object(usage_obj);
                }
                Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(payload.to_string()))
                    .expect("build mock llm json response")
            }
            MockLlmResponse::RawJsonBody { status, body } => Response::builder()
                .status(status)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body))
                .expect("build raw mock llm response"),
            MockLlmResponse::StatusError {
                status,
                body,
                retry_after_secs,
            } => {
                let mut builder = Response::builder()
                    .status(status)
                    .header(header::CONTENT_TYPE, "application/json");
                if let Some(secs) = retry_after_secs {
                    builder = builder.header(header::RETRY_AFTER, secs.to_string());
                }
                builder
                    .body(Body::from(body))
                    .expect("build mock llm error response")
            }
        }
    })
}

async fn handle_registered_asr(
    registry: Arc<Mutex<MockAsrRegistry>>,
    request: Request,
) -> Response {
    let path = request.uri().path().to_string();
    let authorization =
        header_str(request.headers(), &header::AUTHORIZATION).map(ToString::to_string);
    let content_type = header_str(request.headers(), &header::CONTENT_TYPE)
        .map(ToString::to_string)
        .unwrap_or_default();

    let body_bytes = match to_bytes(request.into_body(), 64 * 1024 * 1024).await {
        Ok(b) => b,
        Err(err) => {
            return (
                StatusCode::BAD_REQUEST,
                format!("failed to read multipart body: {err}"),
            )
                .into_response();
        }
    };

    let parsed = parse_multipart_form_data(&content_type, &body_bytes);

    let next_response = {
        let mut guard = registry.lock().expect("mock asr registry lock");
        guard.requests.push(RecordedAsrRequest {
            path: path.clone(),
            authorization,
            model: parsed.model,
            response_format: parsed.response_format,
            language: parsed.language,
            timestamp_granularities: parsed.timestamp_granularities,
            file_name: parsed.file_name,
            file_content_type: parsed.file_content_type,
            file_size: parsed.file_bytes.len(),
            file_bytes: parsed.file_bytes,
        });

        let Some(entry) = guard.routes.get_mut(&path) else {
            return (StatusCode::NOT_FOUND, "asr route not found").into_response();
        };
        entry
            .queue
            .pop_front()
            .unwrap_or_else(|| entry.fallback.clone())
    };

    render_asr_response(next_response).await
}

fn render_asr_response(
    response: MockAsrResponse,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Response> + Send>> {
    Box::pin(async move {
        match response {
            MockAsrResponse::Delayed { delay, inner } => {
                tokio::time::sleep(delay).await;
                render_asr_response(*inner).await
            }
            MockAsrResponse::VerboseJson {
                language,
                duration,
                text,
                segments,
                words,
            } => {
                #[derive(Serialize)]
                struct VerbosePayload {
                    task: &'static str,
                    #[serde(skip_serializing_if = "Option::is_none")]
                    language: Option<String>,
                    duration: f64,
                    text: String,
                    segments: Vec<MockAsrSegment>,
                    #[serde(skip_serializing_if = "Vec::is_empty")]
                    words: Vec<MockAsrWord>,
                }
                let payload = VerbosePayload {
                    task: "transcribe",
                    language,
                    duration,
                    text,
                    segments,
                    words,
                };
                let body = serde_json::to_string(&payload).expect("serialize mock verbose_json");
                Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(body))
                    .expect("build verbose_json response")
            }
            MockAsrResponse::Srt(srt_body) => Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
                .body(Body::from(srt_body))
                .expect("build srt response"),
            MockAsrResponse::Vtt(vtt_body) => Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, "text/vtt; charset=utf-8")
                .body(Body::from(vtt_body))
                .expect("build vtt response"),
            MockAsrResponse::TextOnly { text } => {
                let body = serde_json::json!({ "text": text }).to_string();
                Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(body))
                    .expect("build text-only response")
            }
            MockAsrResponse::StatusError { status, body } => Response::builder()
                .status(status)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body))
                .expect("build error response"),
        }
    })
}

#[derive(Default)]
struct ParsedMultipartAsr {
    model: Option<String>,
    response_format: Option<String>,
    language: Option<String>,
    timestamp_granularities: Vec<String>,
    file_name: Option<String>,
    file_content_type: Option<String>,
    file_bytes: Vec<u8>,
}

fn parse_multipart_form_data(content_type: &str, body: &[u8]) -> ParsedMultipartAsr {
    let mut parsed = ParsedMultipartAsr::default();
    let Some(boundary) = extract_multipart_boundary(content_type) else {
        return parsed;
    };
    let marker = format!("--{boundary}").into_bytes();
    let mut cursor = 0usize;

    while let Some(pos) = find_bytes(&body[cursor..], &marker) {
        let part_start = cursor + pos + marker.len();
        if part_start >= body.len() {
            break;
        }
        if body[part_start..].starts_with(b"--") {
            break;
        }
        let body_start = if body[part_start..].starts_with(b"\r\n") {
            part_start + 2
        } else if body[part_start..].starts_with(b"\n") {
            part_start + 1
        } else {
            part_start
        };
        let Some(next_rel) = find_bytes(&body[body_start..], &marker) else {
            break;
        };
        let mut part_end = body_start + next_rel;
        if part_end >= body_start + 2 && &body[part_end - 2..part_end] == b"\r\n" {
            part_end -= 2;
        } else if part_end > body_start && body[part_end - 1] == b'\n' {
            part_end -= 1;
        }
        let part_slice = &body[body_start..part_end];

        let (hdr_bytes, val_bytes) = if let Some(sep) = find_bytes(part_slice, b"\r\n\r\n") {
            (&part_slice[..sep], &part_slice[sep + 4..])
        } else if let Some(sep) = find_bytes(part_slice, b"\n\n") {
            (&part_slice[..sep], &part_slice[sep + 2..])
        } else {
            cursor = body_start + next_rel;
            continue;
        };

        let hdr_text = String::from_utf8_lossy(hdr_bytes);
        let mut field_name: Option<String> = None;
        let mut file_name: Option<String> = None;
        let mut part_ct: Option<String> = None;

        for line in hdr_text.lines() {
            let trimmed = line.trim();
            if let Some((k, v)) = trimmed.split_once(':') {
                if k.trim().eq_ignore_ascii_case("content-disposition") {
                    field_name = extract_header_param(v, "name");
                    file_name = extract_header_param(v, "filename");
                } else if k.trim().eq_ignore_ascii_case("content-type") {
                    part_ct = Some(v.trim().to_string());
                }
            }
        }

        if let Some(name) = field_name {
            match name.as_str() {
                "model" => parsed.model = Some(String::from_utf8_lossy(val_bytes).into_owned()),
                "response_format" => {
                    parsed.response_format = Some(String::from_utf8_lossy(val_bytes).into_owned());
                }
                "language" => {
                    parsed.language = Some(String::from_utf8_lossy(val_bytes).into_owned());
                }
                "timestamp_granularities[]" => {
                    parsed
                        .timestamp_granularities
                        .push(String::from_utf8_lossy(val_bytes).into_owned());
                }
                "file" => {
                    parsed.file_name = file_name;
                    parsed.file_content_type = part_ct;
                    parsed.file_bytes = val_bytes.to_vec();
                }
                _ => {}
            }
        }

        cursor = body_start + next_rel;
    }

    parsed
}

fn extract_multipart_boundary(content_type: &str) -> Option<String> {
    for part in content_type.split(';') {
        let trimmed = part.trim();
        if let Some((k, v)) = trimmed.split_once('=') {
            if k.trim().eq_ignore_ascii_case("boundary") {
                return Some(v.trim().trim_matches('"').to_string());
            }
        }
    }
    None
}

fn extract_header_param(header_val: &str, key: &str) -> Option<String> {
    for part in header_val.split(';') {
        let trimmed = part.trim();
        if let Some((k, v)) = trimmed.split_once('=') {
            if k.trim().eq_ignore_ascii_case(key) {
                return Some(v.trim().trim_matches('"').to_string());
            }
        }
    }
    None
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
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

/// One cue entry read back from a transform request payload, regardless of protocol version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestCue {
    /// 1-based position inside the batch payload (`"c"` key).
    pub position: usize,
    pub source: String,
    /// Existing target text, pass-1 draft, or `None` depending on the phase.
    pub second: Option<String>,
}

/// Reads the ordered cues from a transform request, supporting the compact `"c"` object and the
/// legacy `"cues"` array so fixtures stay readable while the protocol evolves.
pub fn request_cues(req: &RecordedLlmRequest) -> Vec<RequestCue> {
    let messages = req.body_json["messages"].as_array().unwrap();
    let user: Value = serde_json::from_str(messages[1]["content"].as_str().unwrap()).unwrap();

    if let Some(obj) = user.get("c").and_then(Value::as_object) {
        let mut entries: Vec<(usize, &Value)> = obj
            .iter()
            .map(|(key, value)| (key.parse::<usize>().unwrap(), value))
            .collect();
        entries.sort_by_key(|(position, _)| *position);
        return entries
            .into_iter()
            .map(|(position, value)| match value {
                Value::String(text) => RequestCue {
                    position,
                    source: text.clone(),
                    second: None,
                },
                other => {
                    let arr = other.as_array().unwrap();
                    RequestCue {
                        position,
                        source: arr[0].as_str().unwrap_or_default().to_string(),
                        second: arr.get(1).and_then(Value::as_str).map(ToString::to_string),
                    }
                }
            })
            .collect();
    }

    user["cues"]
        .as_array()
        .expect("request payload must carry \"c\" or legacy \"cues\"")
        .iter()
        .enumerate()
        .map(|(idx, cue)| RequestCue {
            position: idx + 1,
            source: cue["source"].as_str().unwrap_or_default().to_string(),
            second: cue
                .get("draft_text")
                .or_else(|| cue.get("target"))
                .and_then(Value::as_str)
                .map(ToString::to_string),
        })
        .collect()
}

/// Builds a compact full-coverage answer (`{"t":{"1":"..."}}`) from per-position texts.
pub fn compact_translation_response<F>(cues: &[RequestCue], mut render: F) -> String
where
    F: FnMut(&RequestCue) -> String,
{
    let mut map = serde_json::Map::new();
    for cue in cues {
        map.insert(cue.position.to_string(), json!(render(cue)));
    }
    json!({ "t": map }).to_string()
}

/// Builds an incremental patch answer (`{"e":{"<position>":"..."}}`) for the selected cues.
pub fn patch_response<I>(edits: I) -> String
where
    I: IntoIterator<Item = (usize, String)>,
{
    let mut map = serde_json::Map::new();
    for (position, text) in edits {
        map.insert(position.to_string(), json!(text));
    }
    json!({ "e": map }).to_string()
}
