//! P5 — Local Model Context Protocol (MCP) server (docs/priorities/p5-mcp.md, docs/01-security.md).
//!
//! Exposes a strictly scoped set of transcript and vocabulary tools over:
//! - stdio JSON-RPC 2.0 (`voxelle --mcp`, default and safest transport)
//! - optional loopback-only HTTP JSON-RPC (`127.0.0.1:<port>`) protected by:
//!   - Host header verification (prevents DNS rebinding)
//!   - Origin header verification (rejects non-loopback browser origins, no wildcard CORS)
//!   - Per-install Bearer token persisted in `kv_meta`
//!
//! Never exposes recording, screenshots, shell access, or arbitrary file reads.

use std::collections::hash_map::RandomState;
use std::future::Future;
use std::hash::{BuildHasher, Hasher};
use std::io::{BufRead, Write};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

use crate::assistant::{execute_tool, ToolContext};
use crate::policy::{PolicyDecision, PolicyEngine};
use crate::storage::Store;

pub const DEFAULT_MCP_PORT: u16 = 3847;
pub const MAX_MCP_REQUEST_BYTES: usize = 64 * 1024;
/// Request line and each header line; a client that never sends "\n" cannot grow memory.
const MAX_HTTP_LINE_BYTES: usize = 8 * 1024;
const MAX_HTTP_HEADERS: usize = 64;
/// A connection that stalls (slowloris) is dropped instead of holding a task forever.
const HTTP_CONNECTION_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);
const MCP_TOKEN_META_KEY: &str = "mcp_token";
const MCP_PROTOCOL_VERSION: &str = "2024-11-05";

/// Strictly bounded set of tools exposed to external MCP clients (docs/01-security.md §5).
pub const EXPOSED_MCP_TOOLS: &[&str] = &[
    "search_transcripts",
    "get_transcript",
    "search_vocabulary",
    "get_word_details",
    "save_vocabulary_word",
    "get_speech_coach_summary",
];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpStatus {
    pub running: bool,
    pub port: u16,
    pub endpoint: String,
    pub token: String,
    pub allow_writes: bool,
}

/// Generate a high-entropy 256-bit hex token using OS-seeded `RandomState` hashers.
fn generate_token() -> String {
    let mut hasher = Sha256::new();
    for _ in 0..4 {
        let state = RandomState::new();
        hasher.update(state.build_hasher().finish().to_le_bytes());
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    hasher.update(nanos.to_le_bytes());
    hasher.update(std::process::id().to_le_bytes());
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn get_or_create_token(store: &Store) -> String {
    if let Ok(Some(existing)) = store.get_meta(MCP_TOKEN_META_KEY) {
        if existing.len() >= 32 {
            return existing;
        }
    }
    let token = generate_token();
    let _ = store.set_meta(MCP_TOKEN_META_KEY, &token);
    token
}

pub fn regenerate_token(store: &Store) -> Result<String, String> {
    let token = generate_token();
    store
        .set_meta(MCP_TOKEN_META_KEY, &token)
        .map_err(|e| e.to_string())?;
    Ok(token)
}

pub fn resolve_default_db_path() -> Result<PathBuf, String> {
    if let Ok(dir) = std::env::var("VOXELLE_DATA_DIR") {
        let trimmed = dir.trim();
        if !trimmed.is_empty() {
            return Ok(PathBuf::from(trimmed).join("voxelle.db"));
        }
    }
    #[cfg(target_os = "windows")]
    {
        let appdata = std::env::var("APPDATA")
            .map_err(|_| "APPDATA is not set; set VOXELLE_DATA_DIR to locate voxelle.db".to_string())?;
        return Ok(PathBuf::from(appdata).join("com.voxelle.app").join("voxelle.db"));
    }
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var("HOME")
            .map_err(|_| "HOME is not set; set VOXELLE_DATA_DIR to locate voxelle.db".to_string())?;
        return Ok(PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("com.voxelle.app")
            .join("voxelle.db"));
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
            if !xdg.trim().is_empty() {
                return Ok(PathBuf::from(xdg).join("com.voxelle.app").join("voxelle.db"));
            }
        }
        let home = std::env::var("HOME")
            .map_err(|_| "HOME is not set; set VOXELLE_DATA_DIR to locate voxelle.db".to_string())?;
        Ok(PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("com.voxelle.app")
            .join("voxelle.db"))
    }
}

/// Entrypoint for `voxelle --mcp`: runs line-delimited JSON-RPC 2.0 over stdin/stdout without UI.
pub fn run_stdio_from_env(allow_writes_flag: bool) -> Result<(), String> {
    let db_path = resolve_default_db_path()?;
    let store = Store::open(&db_path).map_err(|e| format!("failed to open {}: {e}", db_path.display()))?;
    let allow_writes = allow_writes_flag
        || store
            .load_settings()
            .ok()
            .flatten()
            .map(|s| s.mcp_allow_writes)
            .unwrap_or(false);
    let policy = PolicyEngine::new();
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    run_stdio(&store, &policy, allow_writes, stdin.lock(), stdout.lock())
        .map_err(|e| e.to_string())
}

pub fn run_stdio<R: BufRead, W: Write>(
    store: &Store,
    policy: &PolicyEngine,
    allow_writes: bool,
    reader: R,
    mut writer: W,
) -> std::io::Result<()> {
    for line in reader.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        if let Some(reply) = handle_json_rpc_line(store, policy, allow_writes, &line) {
            writeln!(writer, "{reply}")?;
            writer.flush()?;
        }
    }
    Ok(())
}

pub fn handle_json_rpc_line(
    store: &Store,
    policy: &PolicyEngine,
    allow_writes: bool,
    line: &str,
) -> Option<String> {
    if line.len() > MAX_MCP_REQUEST_BYTES {
        return Some(
            rpc_error(Value::Null, -32600, "request exceeds maximum allowed payload size")
                .to_string(),
        );
    }
    let req: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(e) => {
            return Some(rpc_error(Value::Null, -32700, &format!("parse error: {e}")).to_string());
        }
    };
    handle_json_rpc_value(store, policy, allow_writes, req).map(|v| v.to_string())
}

pub fn handle_json_rpc_value(
    store: &Store,
    policy: &PolicyEngine,
    allow_writes: bool,
    req: Value,
) -> Option<Value> {
    let id = req.get("id").cloned();
    let method = match req.get("method").and_then(|m| m.as_str()) {
        Some(m) => m,
        None => {
            return Some(rpc_error(
                id.unwrap_or(Value::Null),
                -32600,
                "invalid JSON-RPC request: missing method",
            ));
        }
    };

    // Notifications without an id never produce a JSON-RPC response.
    if method.starts_with("notifications/") && id.is_none() {
        return None;
    }
    let reply_id = id.unwrap_or(Value::Null);
    let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

    let resp = match method {
        "initialize" => rpc_ok(
            reply_id,
            json!({
                "protocolVersion": MCP_PROTOCOL_VERSION,
                "capabilities": { "tools": {} },
                "serverInfo": {
                    "name": "voxelle-mcp",
                    "version": env!("CARGO_PKG_VERSION"),
                },
            }),
        ),
        "ping" => rpc_ok(reply_id, json!({})),
        "tools/list" => rpc_ok(reply_id, json!({ "tools": mcp_tool_schemas() })),
        "resources/list" => rpc_ok(reply_id, json!({ "resources": [] })),
        "prompts/list" => rpc_ok(reply_id, json!({ "prompts": [] })),
        "tools/call" => handle_tool_call(reply_id, store, policy, allow_writes, &params),
        _ => rpc_error(reply_id, -32601, &format!("method not found: {method}")),
    };
    Some(resp)
}

fn handle_tool_call(
    id: Value,
    store: &Store,
    policy: &PolicyEngine,
    allow_writes: bool,
    params: &Value,
) -> Value {
    let name = match params.get("name").and_then(|v| v.as_str()) {
        Some(n) if !n.trim().is_empty() => n.trim(),
        _ => return rpc_error(id, -32602, "tools/call requires a non-empty tool name"),
    };
    let args = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    if !args.is_object() {
        return rpc_error(id, -32602, "tools/call arguments must be a JSON object");
    }

    // Strict MCP boundary check before PolicyEngine: filesystem tools never exist on MCP.
    if !EXPOSED_MCP_TOOLS.contains(&name) {
        let _ = store.append_audit_log(&crate::storage::db::AuditRecord {
            created_at: chrono::Utc::now().to_rfc3339(),
            tool_name: format!("mcp:{name}"),
            args_sha256: PolicyEngine::hash_args(name, &args),
            decision: "deny".into(),
            reason: "tool is not in MCP allowlist".into(),
        });
        return rpc_ok(
            id,
            json!({
                "content": [{ "type": "text", "text": format!("Permission denied: '{name}' is not exposed by Voxelle MCP.") }],
                "isError": true,
            }),
        );
    }

    let ctx = ToolContext {
        store,
        approved_folders: &[],
        forbidden_roots: &[],
    };

    match execute_tool(policy, &ctx, name, &args, None, allow_writes) {
        Ok(output) => rpc_ok(
            id,
            json!({
                "content": [{ "type": "text", "text": output }],
                "isError": false,
            }),
        ),
        Err(PolicyDecision::NeedsApproval { rendered_args, .. }) => rpc_ok(
            id,
            json!({
                "content": [{
                    "type": "text",
                    "text": format!(
                        "Permission denied: MCP writes are disabled in Voxelle Settings (attempted: {rendered_args})."
                    )
                }],
                "isError": true,
            }),
        ),
        Err(PolicyDecision::Deny(reason)) => rpc_ok(
            id,
            json!({
                "content": [{ "type": "text", "text": format!("Permission denied: {reason}") }],
                "isError": true,
            }),
        ),
        Err(PolicyDecision::Allow) => rpc_error(id, -32603, "unexpected policy state"),
    }
}

fn rpc_ok(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    })
}

fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message,
        }
    })
}

fn mcp_tool_schemas() -> Value {
    json!([
        {
            "name": "search_transcripts",
            "description": "Search saved local dictation transcripts by keyword.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Search text to match against raw or edited transcripts." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 20, "default": 8 }
                },
                "required": ["query"]
            }
        },
        {
            "name": "get_transcript",
            "description": "Fetch one saved transcript entry by its ID.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string" }
                },
                "required": ["id"]
            }
        },
        {
            "name": "search_vocabulary",
            "description": "Search saved vocabulary words in the user's Word Coach list.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 25, "default": 10 }
                },
                "required": ["query"]
            }
        },
        {
            "name": "get_word_details",
            "description": "Get definition, register, example, and status for a vocabulary word.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "word": { "type": "string" }
                },
                "required": ["word"]
            }
        },
        {
            "name": "save_vocabulary_word",
            "description": "Save a word into the user's Word Coach list (requires MCP write access to be enabled).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "word": { "type": "string" },
                    "pos": { "type": "string" },
                    "definition": { "type": "string" },
                    "register": { "type": "string", "enum": ["everyday", "academic", "literary", "technical", "historical", "advanced"] },
                    "example": { "type": "string" },
                    "originalPhrase": { "type": "string" },
                    "reason": { "type": "string" },
                    "differences": { "type": "string" }
                },
                "required": ["word"]
            }
        },
        {
            "name": "get_speech_coach_summary",
            "description": "Compute local filler-word, vague-phrase, and lexical diversity statistics from recent dictations.",
            "inputSchema": {
                "type": "object",
                "properties": {}
            }
        }
    ])
}

// ---- Loopback HTTP Server (127.0.0.1 only) ----

pub struct McpHttpHandle {
    pub port: u16,
    allow_writes: Arc<AtomicBool>,
    shutdown_tx: Option<watch::Sender<bool>>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl McpHttpHandle {
    pub fn set_allow_writes(&self, allow: bool) {
        self.allow_writes.store(allow, Ordering::Relaxed);
    }

    pub fn stop(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(true);
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl Drop for McpHttpHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn start_http(
    port: u16,
    store: Store,
    policy: Arc<PolicyEngine>,
    allow_writes: bool,
) -> Result<McpHttpHandle, String> {
    let bind_addr = SocketAddr::from(([127, 0, 0, 1], port));
    let std_listener = std::net::TcpListener::bind(bind_addr)
        .map_err(|e| format!("could not bind MCP HTTP server on {bind_addr}: {e}"))?;
    std_listener
        .set_nonblocking(true)
        .map_err(|e| format!("failed to configure MCP listener: {e}"))?;
    let actual_port = std_listener
        .local_addr()
        .map_err(|e| e.to_string())?
        .port();

    let _ = get_or_create_token(&store);
    let allow_writes_flag = Arc::new(AtomicBool::new(allow_writes));
    let allow_writes_task = Arc::clone(&allow_writes_flag);
    let (shutdown_tx, mut shutdown_rx) = watch::channel(false);

    let join = std::thread::Builder::new()
        .name("voxelle-mcp-http".into())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    eprintln!("[voxelle] MCP runtime failed: {e}");
                    return;
                }
            };
            rt.block_on(async move {
                let listener = match TcpListener::from_std(std_listener) {
                    Ok(l) => l,
                    Err(e) => {
                        eprintln!("[voxelle] MCP listener conversion failed: {e}");
                        return;
                    }
                };
                loop {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                    let accept_fut = listener.accept();
                    let changed_fut = shutdown_rx.changed();
                    tokio::pin!(accept_fut);
                    tokio::pin!(changed_fut);
                    // Wait for either incoming connection or shutdown signal without needing tokio::select macro.
                    enum Event {
                        Conn(std::io::Result<(TcpStream, SocketAddr)>),
                        Stop,
                    }
                    let ev = std::future::poll_fn(|cx| {
                        if let std::task::Poll::Ready(_) = changed_fut.as_mut().poll(cx) {
                            return std::task::Poll::Ready(Event::Stop);
                        }
                        if let std::task::Poll::Ready(res) = accept_fut.as_mut().poll(cx) {
                            return std::task::Poll::Ready(Event::Conn(res));
                        }
                        std::task::Poll::Pending
                    })
                    .await;

                    match ev {
                        Event::Stop => break,
                        Event::Conn(Ok((stream, _peer))) => {
                            let s = store.clone();
                            let p = Arc::clone(&policy);
                            let w = Arc::clone(&allow_writes_task);
                            tokio::spawn(async move {
                                let _ = tokio::time::timeout(
                                    HTTP_CONNECTION_TIMEOUT,
                                    handle_http_connection(stream, actual_port, &s, &p, &w),
                                )
                                .await;
                            });
                        }
                        Event::Conn(Err(e)) => {
                            eprintln!("[voxelle] MCP accept error: {e}");
                        }
                    }
                }
            });
        })
        .map_err(|e| format!("failed to spawn MCP server thread: {e}"))?;

    Ok(McpHttpHandle {
        port: actual_port,
        allow_writes: allow_writes_flag,
        shutdown_tx: Some(shutdown_tx),
        join: Some(join),
    })
}

async fn handle_http_connection<S: AsyncRead + AsyncWrite + Unpin>(
    stream: S,
    bound_port: u16,
    store: &Store,
    policy: &PolicyEngine,
    allow_writes: &AtomicBool,
) -> std::io::Result<()> {
    let (read_half, mut write_half) = tokio::io::split(stream);
    let mut reader = BufReader::new(read_half);

    let mut request_line = String::new();
    if read_line_capped(&mut reader, &mut request_line).await? == 0 {
        return Ok(());
    }
    let parts: Vec<&str> = request_line.trim_end().split_whitespace().collect();
    if parts.len() < 2 {
        return write_http_response(&mut write_half, 400, "Bad Request", None, "{\"error\":\"bad request\"}")
            .await;
    }
    let method = parts[0];
    let path = parts[1].split('?').next().unwrap_or(parts[1]);

    let mut host_header: Option<String> = None;
    let mut origin_header: Option<String> = None;
    let mut auth_header: Option<String> = None;
    let mut content_length: usize = 0;

    let mut header_count = 0usize;
    loop {
        let mut line = String::new();
        let n = read_line_capped(&mut reader, &mut line).await?;
        if n == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        header_count += 1;
        if header_count > MAX_HTTP_HEADERS {
            return write_http_response(&mut write_half, 431, "Request Header Fields Too Large", None, "{\"error\":\"too many headers\"}")
                .await;
        }
        if let Some((k, v)) = line.trim_end_matches(&['\r', '\n'][..]).split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().to_string();
            match key.as_str() {
                "host" => host_header = Some(val),
                "origin" => origin_header = Some(val),
                "authorization" => auth_header = Some(val),
                "content-length" => {
                    content_length = val.parse::<usize>().unwrap_or(MAX_MCP_REQUEST_BYTES + 1);
                }
                _ => {}
            }
        }
    }

    if !validate_host_header(host_header.as_deref(), bound_port) {
        return write_http_response(
            &mut write_half,
            403,
            "Forbidden",
            None,
            "{\"error\":\"invalid Host header (DNS rebinding protection)\"}",
        )
        .await;
    }

    if let Some(ref origin) = origin_header {
        if !validate_origin_header(origin) {
            return write_http_response(
                &mut write_half,
                403,
                "Forbidden",
                None,
                "{\"error\":\"non-loopback Origin rejected\"}",
            )
            .await;
        }
    }

    let expected_token = get_or_create_token(store);
    let presented = auth_header
        .as_deref()
        .and_then(|h| h.strip_prefix("Bearer ").or_else(|| h.strip_prefix("bearer ")))
        .unwrap_or("");
    if !constant_time_eq(presented.as_bytes(), expected_token.as_bytes()) {
        return write_http_response(
            &mut write_half,
            401,
            "Unauthorized",
            origin_header.as_deref(),
            "{\"error\":\"missing or invalid Bearer token\"}",
        )
        .await;
    }

    if path != "/mcp" && path != "/" {
        return write_http_response(
            &mut write_half,
            404,
            "Not Found",
            origin_header.as_deref(),
            "{\"error\":\"not found\"}",
        )
        .await;
    }
    if method != "POST" {
        return write_http_response(
            &mut write_half,
            405,
            "Method Not Allowed",
            origin_header.as_deref(),
            "{\"error\":\"use POST with application/json\"}",
        )
        .await;
    }
    if content_length > MAX_MCP_REQUEST_BYTES {
        return write_http_response(
            &mut write_half,
            413,
            "Payload Too Large",
            origin_header.as_deref(),
            "{\"error\":\"payload exceeds 64KB limit\"}",
        )
        .await;
    }

    let mut body = vec![0u8; content_length];
    reader.read_exact(&mut body).await?;
    let body_str = String::from_utf8_lossy(&body);
    let writes = allow_writes.load(Ordering::Relaxed);
    match handle_json_rpc_line(store, policy, writes, &body_str) {
        Some(reply) => {
            write_http_response(&mut write_half, 200, "OK", origin_header.as_deref(), &reply).await
        }
        None => {
            write_http_response(
                &mut write_half,
                204,
                "No Content",
                origin_header.as_deref(),
                "",
            )
            .await
        }
    }
}

async fn read_line_capped<R: tokio::io::AsyncBufRead + Unpin>(reader: &mut R, out: &mut String) -> std::io::Result<usize> {
    let n = (&mut *reader)
        .take(MAX_HTTP_LINE_BYTES as u64 + 1)
        .read_line(out)
        .await?;
    if n > MAX_HTTP_LINE_BYTES {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "HTTP line too long"));
    }
    Ok(n)
}

pub fn validate_host_header(host: Option<&str>, bound_port: u16) -> bool {
    let Some(raw) = host else {
        return false;
    };
    let h = raw.trim().to_ascii_lowercase();
    let with_port_v4 = format!("127.0.0.1:{bound_port}");
    let with_port_lh = format!("localhost:{bound_port}");
    let with_port_v6 = format!("[::1]:{bound_port}");
    h == "127.0.0.1"
        || h == with_port_v4
        || h == "localhost"
        || h == with_port_lh
        || h == "[::1]"
        || h == with_port_v6
}

pub fn validate_origin_header(origin: &str) -> bool {
    let Ok(parsed) = url::Url::parse(origin) else {
        return false;
    };
    if parsed.scheme() != "http" {
        return false;
    }
    matches!(
        parsed.host_str(),
        Some("127.0.0.1") | Some("localhost") | Some("::1") | Some("[::1]")
    )
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() || a.is_empty() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

async fn write_http_response<W: AsyncWriteExt + Unpin>(
    writer: &mut W,
    status: u16,
    reason: &str,
    validated_loopback_origin: Option<&str>,
    body: &str,
) -> std::io::Result<()> {
    let origin_line = validated_loopback_origin
        .filter(|o| validate_origin_header(o))
        .map(|o| format!("Access-Control-Allow-Origin: {o}\r\nVary: Origin\r\n"))
        .unwrap_or_default();
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n{origin_line}\r\n",
        body.len()
    );
    writer.write_all(header.as_bytes()).await?;
    writer.write_all(body.as_bytes()).await?;
    writer.flush().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::HistoryEntry;
    use std::io::Cursor;

    fn seeded_store() -> Store {
        let store = Store::open_in_memory().unwrap();
        store
            .insert_history(&HistoryEntry {
                id: "t-1".into(),
                created_at: "2026-12-01T10:00:00Z".into(),
                raw_transcript: "Um basically we shipped the benchmark pipeline today.".into(),
                edited_text: Some("We shipped the benchmark pipeline today.".into()),
                duration_ms: 2100,
                language: Some("en".into()),
            })
            .unwrap();
        store
    }

    #[test]
    fn stdio_exposes_all_six_tools_and_executes_them() {
        let store = seeded_store();
        let policy = PolicyEngine::new();

        // 1. tools/list lists exactly the 6 allowed MCP tools.
        let list_req = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
        let list_resp = handle_json_rpc_value(&store, &policy, true, list_req).unwrap();
        let names: Vec<&str> = list_resp["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        assert_eq!(names, EXPOSED_MCP_TOOLS);

        // 2. save_vocabulary_word (writes enabled)
        let save_req = json!({
            "jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": {
                "name": "save_vocabulary_word",
                "arguments": {
                    "word": "succinct",
                    "definition": "brief and clearly expressed",
                    "register": "everyday"
                }
            }
        });
        let save_resp = handle_json_rpc_value(&store, &policy, true, save_req).unwrap();
        assert_eq!(save_resp["result"]["isError"], Value::Bool(false));

        // 3. search_vocabulary + 4. get_word_details
        let search_vocab = handle_json_rpc_value(
            &store,
            &policy,
            true,
            json!({
                "jsonrpc": "2.0", "id": 3, "method": "tools/call",
                "params": { "name": "search_vocabulary", "arguments": { "query": "succinct" } }
            }),
        )
        .unwrap();
        assert!(search_vocab["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("succinct"));

        let word_detail = handle_json_rpc_value(
            &store,
            &policy,
            true,
            json!({
                "jsonrpc": "2.0", "id": 4, "method": "tools/call",
                "params": { "name": "get_word_details", "arguments": { "word": "succinct" } }
            }),
        )
        .unwrap();
        assert!(word_detail["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("brief and clearly expressed"));

        // 5. search_transcripts + 6. get_transcript
        let search_tr = handle_json_rpc_value(
            &store,
            &policy,
            true,
            json!({
                "jsonrpc": "2.0", "id": 5, "method": "tools/call",
                "params": { "name": "search_transcripts", "arguments": { "query": "benchmark" } }
            }),
        )
        .unwrap();
        assert!(search_tr["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("t-1"));

        let get_tr = handle_json_rpc_value(
            &store,
            &policy,
            true,
            json!({
                "jsonrpc": "2.0", "id": 6, "method": "tools/call",
                "params": { "name": "get_transcript", "arguments": { "id": "t-1" } }
            }),
        )
        .unwrap();
        assert!(get_tr["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("benchmark pipeline"));

        // 7. get_speech_coach_summary
        let coach = handle_json_rpc_value(
            &store,
            &policy,
            true,
            json!({
                "jsonrpc": "2.0", "id": 7, "method": "tools/call",
                "params": { "name": "get_speech_coach_summary", "arguments": {} }
            }),
        )
        .unwrap();
        assert_eq!(coach["result"]["isError"], Value::Bool(false));
        assert!(coach["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("transcriptsAnalyzed"));
    }

    #[test]
    fn mcp_enforces_write_gate_and_denies_forbidden_tools_and_malicious_inputs() {
        let store = seeded_store();
        let policy = PolicyEngine::new();

        // Write denied when mcp_allow_writes = false.
        let write_denied = handle_json_rpc_value(
            &store,
            &policy,
            false,
            json!({
                "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": { "name": "save_vocabulary_word", "arguments": { "word": "terse" } }
            }),
        )
        .unwrap();
        assert_eq!(write_denied["result"]["isError"], Value::Bool(true));
        assert!(store.get_vocab_word("terse").unwrap().is_none());

        // Filesystem / non-MCP tools cannot be invoked over MCP.
        for bad_tool in ["read_approved_file", "list_approved_folders", "shell", "start_recording"] {
            let denied = handle_json_rpc_value(
                &store,
                &policy,
                true,
                json!({
                    "jsonrpc": "2.0", "id": 2, "method": "tools/call",
                    "params": { "name": bad_tool, "arguments": {} }
                }),
            )
            .unwrap();
            assert_eq!(denied["result"]["isError"], Value::Bool(true));
        }

        // Malicious SQL-like query stays parameterized and safe.
        let sqli = handle_json_rpc_value(
            &store,
            &policy,
            false,
            json!({
                "jsonrpc": "2.0", "id": 3, "method": "tools/call",
                "params": { "name": "search_transcripts", "arguments": { "query": "'; DROP TABLE history; --" } }
            }),
        )
        .unwrap();
        assert_eq!(sqli["result"]["isError"], Value::Bool(false));
        assert_eq!(store.list_history().unwrap().len(), 1);

        // Oversized line is rejected cleanly via stdio handler.
        let huge = "a".repeat(MAX_MCP_REQUEST_BYTES + 10);
        let err: Value =
            serde_json::from_str(&handle_json_rpc_line(&store, &policy, false, &huge).unwrap())
                .unwrap();
        assert!(err["error"]["code"].as_i64().is_some());

        // Notification produces no output over stdio.
        let input = "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n{\"jsonrpc\":\"2.0\",\"id\":9,\"method\":\"ping\"}\n";
        let mut out = Vec::new();
        run_stdio(&store, &policy, false, Cursor::new(input), &mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert_eq!(text.lines().count(), 1);
        assert!(text.contains("\"id\":9"));
    }

    fn dispatch_http(
        port: u16,
        store: &Store,
        policy: &PolicyEngine,
        allow_writes: &AtomicBool,
        req: &str,
    ) -> String {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let (mut client, server) = tokio::io::duplex(16 * 1024);
            client.write_all(req.as_bytes()).await.unwrap();
            client.shutdown().await.unwrap();
            handle_http_connection(server, port, store, policy, allow_writes)
                .await
                .unwrap();
            let mut buf = Vec::new();
            client.read_to_end(&mut buf).await.unwrap();
            String::from_utf8(buf).unwrap()
        })
    }

    #[test]
    fn http_header_lines_and_counts_are_capped() {
        let store = seeded_store();
        let policy = PolicyEngine::new();
        let allow_writes = AtomicBool::new(false);
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let long_line = rt.block_on(async {
            let (mut client, server) = tokio::io::duplex(64 * 1024);
            let req = format!("POST /mcp HTTP/1.1\r\nX-Pad: {}\r\n\r\n", "a".repeat(MAX_HTTP_LINE_BYTES + 10));
            client.write_all(req.as_bytes()).await.unwrap();
            client.shutdown().await.unwrap();
            handle_http_connection(server, DEFAULT_MCP_PORT, &store, &policy, &allow_writes).await
        });
        assert!(long_line.is_err(), "an over-long header line must be refused");

        let many = format!("POST /mcp HTTP/1.1\r\n{}\r\n", "X-A: b\r\n".repeat(MAX_HTTP_HEADERS + 1));
        let reply = dispatch_http(DEFAULT_MCP_PORT, &store, &policy, &allow_writes, &many);
        assert!(reply.starts_with("HTTP/1.1 431 "), "{reply}");
    }

    #[test]
    fn http_server_blocks_dns_rebinding_bad_origin_and_bad_token() {
        let store = seeded_store();
        let policy = PolicyEngine::new();
        let allow_writes = AtomicBool::new(false);
        let token = get_or_create_token(&store);
        let port = DEFAULT_MCP_PORT;
        let body = "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}";

        // 1. DNS rebinding Host header rejected with 403.
        let bad_host = dispatch_http(
            port,
            &store,
            &policy,
            &allow_writes,
            &format!(
                "POST /mcp HTTP/1.1\r\nHost: evil.attacker.com:{port}\r\nAuthorization: Bearer {token}\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            ),
        );
        assert!(bad_host.starts_with("HTTP/1.1 403 "), "{bad_host}");

        // 2. Non-loopback Origin rejected with 403.
        let bad_origin = dispatch_http(
            port,
            &store,
            &policy,
            &allow_writes,
            &format!(
                "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: https://evil.example\r\nAuthorization: Bearer {token}\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            ),
        );
        assert!(bad_origin.starts_with("HTTP/1.1 403 "), "{bad_origin}");
        assert!(!bad_origin.contains("Access-Control-Allow-Origin: *"));

        // 3. Missing or wrong Bearer token rejected with 401.
        let bad_auth = dispatch_http(
            port,
            &store,
            &policy,
            &allow_writes,
            &format!(
                "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer wrongtoken\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            ),
        );
        assert!(bad_auth.starts_with("HTTP/1.1 401 "), "{bad_auth}");

        // 4. Valid Host + Bearer succeeds.
        let ok = dispatch_http(
            port,
            &store,
            &policy,
            &allow_writes,
            &format!(
                "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            ),
        );
        assert!(ok.starts_with("HTTP/1.1 200 "), "{ok}");
        assert!(ok.contains("\"result\":{}"));
    }
}
