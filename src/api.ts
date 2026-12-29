/**
 * # The bridge to Rust
 *
 * This file is the only place in the frontend that knows the name of a Tauri
 * command. Every component imports `listTools` from here instead of calling
 * `invoke` directly, so if the Rust side ever renames the command or changes
 * its arguments, there is exactly one line to update.
 *
 * `invoke` sends an IPC message to the Rust process. The second argument is
 * an object whose keys must match the Rust command parameter names in
 * camelCase: the Rust parameter `sse_url` is called `sseUrl` on this side.
 */

import { invoke } from "@tauri-apps/api/core";

/**
 * One tool as the Rust backend sends it to JavaScript.
 *
 * Rust's `Tool` struct has `name`, `description` and `input_schema`. Serde
 * renames `input_schema` to `inputSchema` in both directions, so the JSON
 * that arrives here uses camelCase. Optional fields in Rust (`Option<T>`)
 * arrive as `null` when the server did not send them.
 */
export interface McpTool {
  name: string;
  description: string | null;
  inputSchema: Record<string, unknown> | null;
}

/**
 * Asks the Rust backend for the list of tools exposed by an MCP server.
 *
 * Returns a promise that resolves to the tools, or rejects with the error
 * message string that the Rust command returned. The caller does not need
 * to catch network details: the command already turned every failure into
 * a sentence suitable for the UI.
 */
export async function listTools(sseUrl: string): Promise<McpTool[]> {
  return invoke<McpTool[]>("list_tools", { sseUrl });
}
