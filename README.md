# qhaway

A Tauri 2 desktop app that connects to a Model Context Protocol (MCP) server over SSE and
lists the tools it exposes.

`qhaway` comes from the Quechua verb "to look": this is a viewer for MCP servers.

<!-- Loom walkthrough: paste the link here, it should stay above this comment -->

> **Status: personal demo, not production.** It was built as a timeboxed ramp-up exercise
> (Rust backend engineer learning Tauri + React) and to be read as a walkthrough: every
> source file starts with a header explaining its role, and every function says what it
> does and why.

## What it does

1. You type the SSE URL of an MCP server (or keep the pre-filled demo server).
2. The React webview calls the Rust command `list_tools` through Tauri's `invoke`.
3. The Rust backend opens an SSE stream, performs the MCP handshake
   (`initialize`, `notifications/initialized`, `tools/list`) and returns the tools.
4. The UI renders one card per tool: name, description and a collapsible `inputSchema`.

## Stack

| Layer     | Choice                                                           |
| --------- | ---------------------------------------------------------------- |
| Desktop   | Tauri 2 (Rust backend + system webview)                          |
| Frontend  | React 19 + TypeScript + Vite                                     |
| Backend   | Rust 2024, `reqwest` (rustls) for HTTP, `tokio` for timeouts     |
| Transport | MCP over Server-Sent Events (JSON-RPC 2.0)                       |
| Tests     | `cargo test` (SSE parser, client parsing, one ignored live test) |

## Architecture

```mermaid
flowchart LR
    UI["React webview<br/>App.tsx"] -->|"invoke('list_tools', { sseUrl })"| CMD["Rust command<br/>lib.rs: list_tools"]
    CMD --> CLIENT["mcp_client.rs<br/>handshake + tools/list"]
    CLIENT --> PARSER["sse.rs<br/>incremental SSE parser"]
    CLIENT -->|"GET /mcp/sse (stream)<br/>POST /mcp/message"| SRV[("MCP server")]
```

The webview only has Tauri's `core:default` capability. It cannot open sockets, read files or
run commands. All networking happens in Rust with `reqwest`, which means the trust boundary
is a single function: `validate_sse_url` rejects anything that is not an `http(s)` URL before
any request is made.

### The MCP handshake

```text
GET  /mcp/sse        ->  open SSE stream
                     <-  event: endpoint, data: /mcp/message?session_id=...
POST /mcp/message    ->  {"id":1,"method":"initialize", ...}
                     <-  {"id":1,"result":{...}}
POST /mcp/message    ->  {"method":"notifications/initialized"}   (no answer)
POST /mcp/message    ->  {"id":2,"method":"tools/list","params":{}}
                     <-  {"id":2,"result":{"tools":[...]}}
```

Every call uses a short-lived session: connect, list, drop the stream. That keeps the demo
small; a version that calls tools would reuse the session for several requests.

## Project layout

```text
src/                      React frontend
  App.tsx                 the whole screen: form, status union, tool cards
  api.ts                  typed wrapper around invoke("list_tools")
  App.css                 design tokens and styles
  main.tsx                React entry point
src-tauri/                Rust backend
  src/lib.rs              the list_tools command, logging, app entry point
  src/mcp_client.rs       URL validation, MCP protocol, typed errors, tests
  src/sse.rs              incremental Server-Sent Events parser, tests
  capabilities/default.json   the only permission the webview gets: core:default
  tauri.conf.json         window, build and bundle settings
.github/workflows/ci.yml  rust: fmt, clippy, test; frontend: prettier, build
```

## Run it

Prerequisites: Rust (stable), Node 22+, pnpm 12, and the
[Tauri system dependencies](https://tauri.app/start/prerequisites/) for your OS.

```bash
pnpm install
pnpm tauri dev
```

The URL field is pre-filled with a public demo server. To point it somewhere else by default,
create `.env.local` with:

```bash
VITE_DEFAULT_MCP_URL=https://your-server.example.com/mcp/sse
```

## Test and lint

```bash
# Frontend
pnpm format:check
pnpm build            # tsc && vite build

# Rust
cd src-tauri
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test

# Optional: talk to a real MCP server (not run in CI)
QHAWAY_LIVE_MCP_URL=https://actix-mcp-server.onrender.com/mcp/sse \
  cargo test live_list_tools -- --ignored --nocapture
```

## Design decisions

- **Networking lives in Rust, not in the webview.** The frontend never sees a URL allowlist
  or a CORS policy because it never opens a connection. The webview keeps the smallest
  capability set Tauri allows.
- **Timeouts match the real world.** `HANDSHAKE_TIMEOUT` is 60 s because free-tier Render
  instances sleep and take up to ~50 s to wake; `RESPONSE_TIMEOUT` is 30 s per JSON-RPC
  request; `CONNECT_TIMEOUT` is 10 s. Each timeout becomes a typed `McpError::Timeout` with
  the step name, so the UI can say which part was slow.
- **A hand-written SSE parser instead of an SDK.** The protocol surface needed is tiny and
  the parser is ~90 lines with tests for chunk boundaries, CRLF, comments and multi-line
  data. Owning it keeps the dependency tree small and made the desktop ramp-up readable.
- **A state union instead of booleans.** `Status = "idle" | "loading" | "success" | "error"`
  makes impossible UI states impossible: the spinner and the results cannot render at once.
- **Errors cross the IPC boundary as sentences.** `McpError` implements `Display`; the
  command maps it to a `String`, which is what a rejected `invoke` promise carries.

## What is deliberately missing for production

- Calling tools (`tools/call`), reusing a session for several requests, stdio transport.
- Auth headers for private servers, with secrets stored in the OS keychain.
- A strict Content Security Policy: `tauri.conf.json` still has `csp: null`.
- Code signing, notarization and an auto-updater.
- Structured logging to a file instead of `eprintln!`.
- Server-list persistence and a mock MCP server for integration tests in CI.

## License

MIT — see [LICENSE](LICENSE).
