# qhaway

A Tauri 2 desktop app that connects to a Model Context Protocol (MCP) server over SSE and
lists the tools it exposes.

`qhaway` comes from the Quechua verb "to look": this is a viewer for MCP servers.

## Scope

- One desktop window (Tauri 2 + React + TypeScript).
- Enter the SSE URL of an MCP server and list its tools (name, description, input schema).
- All networking happens in the Rust backend; the webview only talks to Rust through `invoke`.

## Roadmap

- [ ] Scaffold: Tauri 2 + React + TypeScript template
- [ ] Build: formatting, lint and CI on both sides
- [ ] MCP client module in Rust, with SSE parsing tests
- [ ] Tauri command that lists tools from a server
- [ ] React UI with loading, error and empty states
- [ ] README with architecture, decisions and what is missing for production

## Not in scope

Calling tools, stdio transport, auth headers, persistence, auto-update and code signing.
Those are listed in the README as the next steps for a production build.
