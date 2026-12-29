//! # Qhaway — Rust side of the app
//!
//! This file is the bridge between the React webview and the Rust backend.
//!
//! ## How the two sides talk
//!
//! The webview runs HTML, CSS and JavaScript, but it cannot open sockets to
//! arbitrary servers. When the user clicks "Connect", React calls
//! `invoke("list_tools", { sseUrl })`. That message travels over Tauri's IPC
//! (inter-process communication) to the Rust process, which runs the function
//! marked with `#[tauri::command]` below. The command does the network work
//! and returns a `Result`: `Ok(tools)` arrives in React as resolved data,
//! `Err(message)` arrives as a rejected promise with that message.
//!
//! ## Module map
//!
//! - `sse`: incremental parser for Server-Sent Events, no networking.
//! - `mcp_client`: the MCP protocol (handshake + `tools/list`) over SSE.
//! - this file: the Tauri command, its logging, and the app entry point.

// The MCP client lives in its own module so it stays free of Tauri types and
// can be tested without a window.
pub mod mcp_client;
// The SSE parser is protocol-agnostic and tested on its own.
pub mod sse;

use std::time::Instant;

use mcp_client::Tool;

/// Tauri command: connects to an MCP server and returns the tools it lists.
///
/// React calls it with `invoke("list_tools", { sseUrl })`. Tauri matches the
/// JavaScript argument name `sseUrl` to the Rust parameter `sse_url`
/// automatically (camelCase to snake_case).
///
/// Errors are returned as plain strings because that is what a rejected
/// promise carries to JavaScript. The typed `McpError` already implements
/// `Display`, so `error.to_string()` is a sentence the UI can show as is.
///
/// Every call leaves two log lines in the terminal: one when it starts and
/// one when it ends, with the number of tools or the error, and the elapsed
/// milliseconds. That is enough to tell a slow cold start from a real failure.
#[tauri::command]
async fn list_tools(sse_url: String) -> Result<Vec<Tool>, String> {
    let started = Instant::now();
    eprintln!("[qhaway] list_tools: connecting to {sse_url}");

    match mcp_client::list_tools(&sse_url).await {
        Ok(tools) => {
            eprintln!(
                "[qhaway] list_tools: {} tools in {} ms",
                tools.len(),
                started.elapsed().as_millis()
            );
            Ok(tools)
        }
        Err(error) => {
            eprintln!(
                "[qhaway] list_tools failed after {} ms: {error}",
                started.elapsed().as_millis()
            );
            Err(error.to_string())
        }
    }
}

/// Starts the desktop application.
///
/// `invoke_handler` is the list of commands the webview is allowed to call.
/// If a command is not registered here, `invoke` rejects it even if the
/// function exists. The capabilities file (`capabilities/default.json`)
/// grants the webview `core:default`, which includes permission to call the
/// commands registered here; no filesystem, shell or HTTP permission is
/// granted to the webview, because every network request happens in Rust.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![list_tools])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
