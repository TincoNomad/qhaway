//! # MCP client over SSE
//!
//! This module is the only part of the app that knows how to talk to a Model
//! Context Protocol (MCP) server. It is plain Rust: no Tauri types appear
//! here, so every function can be tested with `cargo test` without opening a
//! window.
//!
//! ## The protocol in one paragraph
//!
//! MCP is a small JSON-RPC 2.0 protocol. The client opens a long-lived
//! Server-Sent Events (SSE) connection with `GET`. The server answers with an
//! `endpoint` event that tells the client where to `POST` its JSON-RPC
//! messages. Responses travel back through the same SSE stream. The handshake
//! is: `initialize` (request), `notifications/initialized` (notification,
//! no answer), then `tools/list` (request).
//!
//! ```text
//!   GET  /mcp/sse  ------------->  open SSE stream
//!   <------------- event: endpoint, data: /mcp/message?session_id=...
//!   POST /mcp/message  --------->  {"id":1,"method":"initialize",...}
//!   <------------- event: message, data: {"id":1,"result":{...}}
//!   POST /mcp/message  --------->  {"method":"notifications/initialized"}
//!   POST /mcp/message  --------->  {"id":2,"method":"tools/list","params":{}}
//!   <------------- event: message, data: {"id":2,"result":{"tools":[...]}}
//! ```
//!
//! Every session here is short-lived: connect, list tools, drop the stream.
//! A future version that calls tools could reuse one session for several
//! requests instead, but that is deliberately out of scope for this demo.

use std::fmt;
use std::time::Duration;

use futures_util::StreamExt;
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio::time::timeout;

use crate::sse::{SseEvent, SseParser};

/// Version of the MCP protocol that this client speaks. Servers reply with
/// the version they support; for a demo that only calls `tools/list`, the
/// 2024-11-05 revision is enough.
pub const MCP_PROTOCOL_VERSION: &str = "2024-11-05";

/// Maximum time to wait for the TCP connection itself to be established.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Maximum time to wait for the first SSE event (the `endpoint` event).
///
/// This number is generous on purpose. The demo server runs on a free Render
/// instance that sleeps when idle and takes up to ~50 seconds to wake up on
/// the first request, so a short handshake timeout would make the app look
/// broken right after a cold start.
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(60);

/// Maximum time to wait for the answer to one JSON-RPC request once the SSE
/// stream is already open.
pub const RESPONSE_TIMEOUT: Duration = Duration::from_secs(30);

/// One tool as advertised by an MCP server's `tools/list` response.
///
/// The server sends more fields in the future (annotations, titles), so
/// unknown fields are ignored by serde. `inputSchema` is renamed because the
/// protocol uses camelCase and Rust prefers snake_case.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tool {
    pub name: String,
    pub description: Option<String>,
    #[serde(rename = "inputSchema", default)]
    pub input_schema: Option<Value>,
}

/// Every way this module can fail, with enough context for the UI to show a
/// useful message and for the developer to know which step broke.
#[derive(Debug, Clone, PartialEq)]
pub enum McpError {
    /// The URL is not a valid `http://` or `https://` URL.
    InvalidUrl(String),
    /// A step took longer than its allowed time. `step` names the step and
    /// `after` says how long we waited.
    Timeout { step: &'static str, after: Duration },
    /// The connection failed, the server returned a non-success status, or
    /// the SSE stream closed before an answer arrived.
    Transport(String),
    /// The server answered something we did not understand: invalid JSON,
    /// a JSON-RPC error object, or a missing field.
    Protocol(String),
}

impl fmt::Display for McpError {
    /// Turns the error into a sentence the React UI can render directly.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            McpError::InvalidUrl(url) => {
                write!(f, "That is not a valid http(s) URL: {url}")
            }
            McpError::Timeout { step, after } => {
                write!(f, "Timed out after {}s waiting for {step}", after.as_secs())
            }
            McpError::Transport(message) => write!(f, "Connection problem: {message}"),
            McpError::Protocol(message) => write!(f, "Unexpected server response: {message}"),
        }
    }
}

impl std::error::Error for McpError {}

/// Returns the list of tools exposed by the MCP server at `sse_url`.
///
/// This is the single entry point used by the Tauri command. It opens a fresh
/// session, performs the MCP handshake, asks for `tools/list`, and closes the
/// stream. See the module documentation for the full message sequence.
pub async fn list_tools(sse_url: &str) -> Result<Vec<Tool>, McpError> {
    // Step 1: reject anything that is not a plain http(s) URL before doing
    // any network work. This is the trust boundary of the command: the URL
    // comes directly from a text field in the UI.
    let url = validate_sse_url(sse_url)?;

    // Step 2: build the HTTP client. There is no global timeout because the
    // SSE response is a long-lived stream that would otherwise be cut off.
    // Individual steps below wrap their own futures in `timeout(...)`.
    let client = reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .build()
        .map_err(|error| McpError::Transport(format!("could not build HTTP client: {error}")))?;

    // Step 3: open the SSE stream. The server may take a long time to answer
    // on a cold start, so this wait uses the generous handshake timeout.
    let response = timeout(
        HANDSHAKE_TIMEOUT,
        client
            .get(url.clone())
            .header(reqwest::header::ACCEPT, "text/event-stream")
            .send(),
    )
    .await
    .map_err(|_| McpError::Timeout {
        step: "the SSE connection",
        after: HANDSHAKE_TIMEOUT,
    })?
    .map_err(|error| McpError::Transport(error.to_string()))?;

    let status = response.status();
    if !status.is_success() {
        return Err(McpError::Transport(format!(
            "the server answered HTTP {status} to the SSE request"
        )));
    }

    // Step 4: read the byte stream in a background task and forward parsed
    // events through a channel. The channel decouples the two directions:
    // the main task POSTs requests while this task collects answers.
    let (event_tx, mut event_rx) = mpsc::channel::<SseEvent>(32);
    let mut stream = response.bytes_stream();
    let reader_task = tokio::spawn(async move {
        let mut parser = SseParser::new();
        while let Some(chunk) = stream.next().await {
            let Ok(chunk) = chunk else {
                break;
            };
            for event in parser.feed(&chunk) {
                // If the receiver is gone the session is over; stop reading.
                if event_tx.send(event).await.is_err() {
                    return;
                }
            }
        }
    });

    // Run the protocol on an inner future so the reader task is always
    // aborted afterwards, whether the session succeeded or failed.
    let result = run_session(&client, &url, &mut event_rx).await;
    reader_task.abort();
    result
}

/// Validates that the user typed an absolute `http://` or `https://` URL.
///
/// The command accepts a URL from the UI, so this is where bad input dies:
/// other schemes (`file://`, `ftp://`, etc.) are rejected before reqwest
/// ever sees them.
fn validate_sse_url(sse_url: &str) -> Result<Url, McpError> {
    let url = Url::parse(sse_url).map_err(|_| McpError::InvalidUrl(sse_url.to_string()))?;
    match url.scheme() {
        "http" | "https" => Ok(url),
        _ => Err(McpError::InvalidUrl(sse_url.to_string())),
    }
}

/// Resolves the `endpoint` event's data into the URL where requests are POSTed.
///
/// MCP servers usually send a relative path such as
/// `/mcp/message?session_id=abc`; `Url::join` turns it into an absolute URL
/// using the SSE URL's scheme and host. An absolute endpoint works too,
/// which is what the standard permits.
fn resolve_endpoint(sse_url: &Url, endpoint: &str) -> Result<Url, McpError> {
    sse_url
        .join(endpoint.trim())
        .map_err(|error| McpError::Protocol(format!("invalid endpoint URL: {error}")))
}

/// Runs the JSON-RPC conversation on top of an already open SSE stream.
///
/// This is separated from `list_tools` so the connection setup and the
/// protocol steps can be read (and tested) independently.
async fn run_session(
    client: &reqwest::Client,
    sse_url: &Url,
    event_rx: &mut mpsc::Receiver<SseEvent>,
) -> Result<Vec<Tool>, McpError> {
    // Step 5: wait for the server to announce the message endpoint.
    let message_url = wait_for_endpoint(sse_url, event_rx).await?;

    // Step 6: `initialize` is a request, so it expects an answer with id 1.
    // We do not need the result, only the fact that the server accepted the
    // handshake, but we still wait for it before moving on.
    let initialize = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": MCP_PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": { "name": "qhaway", "version": env!("CARGO_PKG_VERSION") }
        }
    });
    post_jsonrpc(client, &message_url, &initialize).await?;
    wait_for_response(event_rx, 1).await?;

    // Step 7: `notifications/initialized` tells the server the handshake is
    // done. It is a notification: it has no `id`, so the server sends no
    // answer and we do not wait for one.
    let initialized = json!({
        "jsonrpc": "2.0",
        "method": "notifications/initialized"
    });
    post_jsonrpc(client, &message_url, &initialized).await?;

    // Step 8: ask for the tools. The answer is a JSON-RPC response with the
    // same id (2) carrying `result.tools`.
    let list_request = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/list",
        "params": {}
    });
    post_jsonrpc(client, &message_url, &list_request).await?;
    let response = wait_for_response(event_rx, 2).await?;
    parse_tools_response(&response)
}

/// Waits for the `endpoint` SSE event and resolves it into a full URL.
///
/// Events of any other type are skipped. If the stream closes or the
/// handshake timeout expires, this returns a typed error.
async fn wait_for_endpoint(
    sse_url: &Url,
    event_rx: &mut mpsc::Receiver<SseEvent>,
) -> Result<Url, McpError> {
    let step = async {
        loop {
            match event_rx.recv().await {
                Some(event) if event.event == "endpoint" => {
                    return resolve_endpoint(sse_url, &event.data);
                }
                Some(_) => continue,
                None => {
                    return Err(McpError::Transport(
                        "the SSE stream closed before the endpoint event arrived".to_string(),
                    ));
                }
            }
        }
    };

    timeout(HANDSHAKE_TIMEOUT, step)
        .await
        .map_err(|_| McpError::Timeout {
            step: "the endpoint event",
            after: HANDSHAKE_TIMEOUT,
        })?
}

/// POSTs one JSON-RPC message to the session endpoint.
///
/// MCP servers answer a successful POST with HTTP 202 Accepted, sometimes
/// 200 OK. Anything else is treated as a transport error with the status
/// code included, which makes debugging a wrong URL much easier.
async fn post_jsonrpc(
    client: &reqwest::Client,
    message_url: &Url,
    body: &Value,
) -> Result<(), McpError> {
    let response = timeout(
        RESPONSE_TIMEOUT,
        client.post(message_url.clone()).json(body).send(),
    )
    .await
    .map_err(|_| McpError::Timeout {
        step: "sending a JSON-RPC message",
        after: RESPONSE_TIMEOUT,
    })?
    .map_err(|error| McpError::Transport(error.to_string()))?;

    let status = response.status();
    if status != reqwest::StatusCode::OK && status != reqwest::StatusCode::ACCEPTED {
        return Err(McpError::Transport(format!(
            "the server answered HTTP {status} to {}",
            body.get("method")
                .and_then(Value::as_str)
                .unwrap_or("a JSON-RPC message")
        )));
    }
    Ok(())
}

/// Waits for the SSE message whose JSON-RPC `id` matches `expected_id`.
///
/// The stream can carry other events in between (notifications, responses to
/// other requests). Those are parsed, checked, and skipped. The whole wait is
/// wrapped in `RESPONSE_TIMEOUT` so unrelated events cannot extend it
/// forever.
async fn wait_for_response(
    event_rx: &mut mpsc::Receiver<SseEvent>,
    expected_id: u64,
) -> Result<Value, McpError> {
    let step = async {
        loop {
            match event_rx.recv().await {
                Some(event) if event.event == "message" => {
                    let Ok(json) = serde_json::from_str::<Value>(&event.data) else {
                        // Not valid JSON: ignore it and wait for the next
                        // event instead of failing the whole session on one
                        // noisy line.
                        continue;
                    };
                    if json.get("id").and_then(Value::as_u64) == Some(expected_id) {
                        return Ok(json);
                    }
                }
                Some(_) => continue,
                None => {
                    return Err(McpError::Transport(
                        "the SSE stream closed before the response arrived".to_string(),
                    ));
                }
            }
        }
    };

    timeout(RESPONSE_TIMEOUT, step)
        .await
        .map_err(|_| McpError::Timeout {
            step: "a JSON-RPC response",
            after: RESPONSE_TIMEOUT,
        })?
}

/// Extracts the tool list from a JSON-RPC response to `tools/list`.
///
/// A JSON-RPC response is either `{"result": ...}` or `{"error": ...}`.
/// This function handles both and turns any unexpected shape into a readable
/// `McpError::Protocol` message.
fn parse_tools_response(response: &Value) -> Result<Vec<Tool>, McpError> {
    if let Some(error) = response.get("error") {
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("unknown error");
        return Err(McpError::Protocol(format!("JSON-RPC error: {message}")));
    }

    let tools = response
        .get("result")
        .and_then(|result| result.get("tools"))
        .cloned()
        .ok_or_else(|| McpError::Protocol("the response has no result.tools field".to_string()))?;

    serde_json::from_value(tools)
        .map_err(|error| McpError::Protocol(format!("could not read the tools list: {error}")))
}

// ── Tests ────────────────────────────────────────────────────────────────────
//
// These tests cover the parts that do not need a network: URL validation,
// endpoint resolution and response parsing. The SSE parser has its own tests
// in `sse.rs`. The one test that talks to a real server is marked `#[ignore]`
// so CI stays offline; run it by hand with:
//
//   QHAWAY_LIVE_MCP_URL=https://your-server/mcp/sse \
//     cargo test live_list_tools -- --ignored --nocapture

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// `validate_sse_url` accepts only absolute http(s) URLs. This is the
    /// trust boundary: the URL comes from a text field in the UI.
    #[test]
    fn url_validation_rejects_other_schemes_and_garbage() {
        assert!(validate_sse_url("https://example.com/mcp/sse").is_ok());
        assert!(validate_sse_url("http://localhost:8080/mcp/sse").is_ok());
        assert!(matches!(
            validate_sse_url("file:///etc/passwd"),
            Err(McpError::InvalidUrl(_))
        ));
        assert!(matches!(
            validate_sse_url("not a url"),
            Err(McpError::InvalidUrl(_))
        ));
    }

    /// A relative endpoint path is joined onto the SSE URL's origin, which
    /// is how every real MCP server answers.
    #[test]
    fn endpoint_is_resolved_against_the_sse_url() {
        let base = Url::parse("https://example.com/mcp/sse").unwrap();
        let resolved = resolve_endpoint(&base, "/mcp/message?session_id=abc").unwrap();
        assert_eq!(
            resolved.as_str(),
            "https://example.com/mcp/message?session_id=abc"
        );
    }

    /// `parse_tools_response` reads a successful answer, tolerates unknown
    /// fields and keeps only the three fields the UI needs.
    #[test]
    fn tools_response_is_parsed_into_tools() {
        let response = json!({
            "jsonrpc": "2.0",
            "id": 2,
            "result": {
                "tools": [{
                    "name": "get_ventas",
                    "description": "List sales",
                    "inputSchema": { "type": "object" },
                    "annotations": { "readOnlyHint": true }
                }]
            }
        });
        let tools = parse_tools_response(&response).unwrap();
        assert_eq!(
            tools,
            vec![Tool {
                name: "get_ventas".to_string(),
                description: Some("List sales".to_string()),
                input_schema: Some(json!({ "type": "object" })),
            }]
        );
    }

    /// A JSON-RPC error object and a response without `result.tools` both
    /// become protocol errors with a readable message.
    #[test]
    fn tools_response_errors_are_reported() {
        let rpc_error = json!({
            "jsonrpc": "2.0",
            "id": 2,
            "error": { "code": -32601, "message": "Method not found" }
        });
        assert!(matches!(
            parse_tools_response(&rpc_error),
            Err(McpError::Protocol(message)) if message.contains("Method not found")
        ));

        let missing_tools = json!({ "jsonrpc": "2.0", "id": 2, "result": {} });
        assert!(matches!(
            parse_tools_response(&missing_tools),
            Err(McpError::Protocol(_))
        ));
    }

    /// End-to-end check against a real MCP server. Ignored by default because
    /// it needs the network and the server may be asleep on a free tier.
    #[tokio::test]
    #[ignore = "hits a real MCP server; set QHAWAY_LIVE_MCP_URL to run it"]
    async fn live_list_tools() {
        let url = std::env::var("QHAWAY_LIVE_MCP_URL")
            .expect("set QHAWAY_LIVE_MCP_URL to a real MCP SSE endpoint");
        let tools = list_tools(&url).await.expect("list_tools should succeed");
        assert!(
            !tools.is_empty(),
            "the server should expose at least one tool"
        );
        for tool in &tools {
            println!("{} — {:?}", tool.name, tool.description);
        }
    }
}
