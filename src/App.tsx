/**
 * # Qhaway — React side of the app
 *
 * This component is the whole UI: a URL field and a list of MCP tools.
 *
 * ## The React mental model in one place
 *
 * - A component is a function that returns markup (JSX). React calls it
 *   again every time its state changes, and replaces what needs replacing.
 * - `useState` is the component's notebook. `const [status, setStatus] =
 *   useState<Status>("idle")` stores a value that survives between renders.
 *   Calling `setStatus("loading")` writes to the notebook and triggers a new
 *   render with the new value.
 * - `useEffect` is for work that happens after a render and talks to the
 *   outside world. This screen does not need it: all the async work starts
 *   in the form's submit handler, which is simpler and easier to follow.
 *
 * No state is shared with other components, so there is no store (Context,
 * Zustand, Redux). If a second screen ever needs the tool list, the state
 * should move up or into a store.
 */

import { useState } from "react";
import type { FormEvent } from "react";

import { listTools } from "./api";
import type { McpTool } from "./api";
import "./App.css";

/**
 * The URL the input starts with. It comes from `VITE_DEFAULT_MCP_URL` when
 * the developer set it in `.env.local`, and falls back to the public demo
 * server used to record the walkthrough.
 */
const DEFAULT_MCP_URL =
  import.meta.env.VITE_DEFAULT_MCP_URL?.trim() || "https://actix-mcp-server.onrender.com/mcp/sse";

/**
 * The four states the screen can be in. Modeling them as one union instead
 * of separate booleans (`isLoading`, `isError`, ...) makes impossible states
 * impossible: the spinner and the tool list can never show at the same time.
 */
type Status = "idle" | "loading" | "success" | "error";

/**
 * The main screen. Renders the header, the connection form and the results.
 */
function App() {
  // The URL typed by the user. Starts with the default and changes on input.
  const [url, setUrl] = useState(DEFAULT_MCP_URL);
  // Which of the four screen states we are in right now.
  const [status, setStatus] = useState<Status>("idle");
  // The last successful tool list. Kept while a retry is loading so the
  // screen does not flash empty between attempts.
  const [tools, setTools] = useState<McpTool[]>([]);
  // The last error message, shown only when status is "error".
  const [error, setError] = useState<string | null>(null);

  /**
   * Runs when the form is submitted (button click or Enter in the input).
   *
   * `event.preventDefault()` stops the browser from doing its default full
   * page reload; a desktop app never wants that. Then the function moves the
   * state through loading -> success | error. The `try/catch` is needed
   * because a rejected `invoke` promise arrives here as a thrown value.
   */
  async function handleSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();

    setStatus("loading");
    setError(null);

    try {
      const result = await listTools(url.trim());
      setTools(result);
      setStatus("success");
    } catch (caught) {
      // Rust rejected with a string. If something else was thrown, String()
      // still turns it into readable text.
      setError(String(caught));
      setStatus("error");
    }
  }

  return (
    <main className="screen">
      {/* ── Header: product name and what it does ─────────────────────── */}
      <header className="header">
        <p className="eyebrow">Tauri 2 · React · Rust</p>
        <h1 className="title">qhaway</h1>
        <p className="subtitle">
          A desktop viewer for MCP servers. Connect to an SSE endpoint and list the tools it
          exposes.
        </p>
      </header>

      {/* ── Connection form ──────────────────────────────────────────── */}
      <form className="connect-form" onSubmit={handleSubmit}>
        <label className="field-label" htmlFor="mcp-url">
          MCP server URL (SSE)
        </label>
        <div className="field-row">
          <input
            id="mcp-url"
            className="url-input"
            type="url"
            value={url}
            onChange={(event) => setUrl(event.target.value)}
            placeholder="https://example.com/mcp/sse"
            required
            spellCheck={false}
            autoComplete="off"
            disabled={status === "loading"}
          />
          <button className="connect-button" type="submit" disabled={status === "loading"}>
            {status === "loading" ? "Connecting…" : "Connect"}
          </button>
        </div>
        <p className="hint">
          The Rust backend performs the MCP handshake: initialize, then tools/list. The first
          request can take up to a minute while the server wakes up.
        </p>
      </form>

      {/* ── Live status line, announced to screen readers ────────────── */}
      <p className="status" role="status" aria-live="polite">
        {status === "loading" && (
          <>
            <span className="spinner" aria-hidden="true" />
            Connecting to the server…
          </>
        )}
        {status === "success" && `${tools.length} ${tools.length === 1 ? "tool" : "tools"} listed.`}
      </p>

      {/* ── Error banner: only rendered when status is "error" ───────── */}
      {status === "error" && error && (
        <div className="error-banner" role="alert">
          <strong className="error-title">Could not list tools</strong>
          <span className="error-message">{error}</span>
        </div>
      )}

      {/* ── Empty state before the first successful connection ───────── */}
      {status === "idle" && (
        <section className="empty-state" aria-label="How it works">
          <p>Nothing loaded yet. Press Connect to run the handshake against the MCP server.</p>
        </section>
      )}

      {/* ── Results: one card per tool ───────────────────────────────── */}
      {tools.length > 0 && (
        <section className="tools" aria-label="Tools exposed by the server">
          <h2 className="tools-heading">
            {tools.length} {tools.length === 1 ? "tool" : "tools"}
          </h2>
          <ul className="tool-list">
            {tools.map((tool) => (
              <li className="tool-card" key={tool.name}>
                <div className="tool-head">
                  <h3 className="tool-name">{tool.name}</h3>
                  <span className="tool-badge">MCP tool</span>
                </div>
                {tool.description && <p className="tool-description">{tool.description}</p>}
                {/* <details> is the native disclosure widget: keyboard and
                    screen-reader support come for free, no React state needed. */}
                {tool.inputSchema && (
                  <details className="tool-schema">
                    <summary>Input schema</summary>
                    <pre>{JSON.stringify(tool.inputSchema, null, 2)}</pre>
                  </details>
                )}
              </li>
            ))}
          </ul>
        </section>
      )}

      <footer className="footer">
        All networking runs in Rust. The webview only calls the list_tools command through invoke.
      </footer>
    </main>
  );
}

export default App;
