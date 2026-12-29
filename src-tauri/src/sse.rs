//! # Server-Sent Events parser
//!
//! This module knows how to read the Server-Sent Events (SSE) wire format. It
//! is a small, self-contained state machine with no networking and no MCP
//! knowledge, so it can be tested with plain byte slices and reused if the
//! app ever needs another SSE stream.
//!
//! ## The format in one paragraph
//!
//! An SSE response is a long-lived HTTP body made of text lines. Lines come
//! in blocks separated by an empty line. Inside a block, `event: name` sets
//! the event type, `data: text` adds one line of payload, and lines starting
//! with `:` are comments, usually keep-alive pings. When a blank line
//! arrives, the block becomes one event with all its `data:` lines joined by
//! newlines. If the stream did not send an `event:` line, the event type is
//! `"message"`.
//!
//! ## Why an incremental parser
//!
//! The bytes do not arrive event by event. The network hands them over in
//! arbitrary chunks that can cut a line, or even a single UTF-8 character, in
//! half. The parser therefore keeps a byte buffer, only consumes complete
//! lines, and returns whatever events became complete when it is fed a chunk.

/// One Server-Sent Event after it has been parsed.
///
/// `event` defaults to `"message"` when the stream does not name an event,
/// which is exactly what an MCP server does for JSON-RPC responses.
#[derive(Debug, Clone, PartialEq)]
pub struct SseEvent {
    pub event: String,
    pub data: String,
}

/// Incremental parser for the Server-Sent Events wire format.
///
/// Supported line endings: `\n` and `\r\n`. A lone `\r` (classic Mac style)
/// is not supported, because no real SSE server emits it.
#[derive(Debug, Default)]
pub struct SseParser {
    /// Raw bytes received but not yet ending in a newline.
    buffer: Vec<u8>,
    /// Name of the event being assembled (`event:` field).
    event: String,
    /// Data lines of the event being assembled (`data:` fields), joined
    /// with `\n` when the event is dispatched.
    data_lines: Vec<String>,
}

impl SseParser {
    /// Creates an empty parser. Nothing has been received yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Consumes one network chunk and returns every event completed by it.
    ///
    /// A chunk can finish zero, one, or several events, and it can also end
    /// in the middle of a line; the incomplete tail stays in `buffer` until
    /// the next `feed` call completes it.
    pub fn feed(&mut self, chunk: &[u8]) -> Vec<SseEvent> {
        self.buffer.extend_from_slice(chunk);
        let mut events = Vec::new();

        // A newline marks the end of a line. Only lines that arrived whole
        // are processed; the rest waits in the buffer.
        while let Some(position) = self.buffer.iter().position(|byte| *byte == b'\n') {
            let line_bytes: Vec<u8> = self.buffer.drain(..=position).collect();
            let line = String::from_utf8_lossy(&line_bytes);
            let line = line.trim_end_matches(['\r', '\n']);

            if line.is_empty() {
                // An empty line dispatches the event that was accumulated so
                // far, exactly like a blank line ends a paragraph.
                if let Some(event) = self.dispatch() {
                    events.push(event);
                }
                continue;
            }

            // Lines that start with ':' are comments (often used as
            // keep-alive pings). They are ignored.
            if line.starts_with(':') {
                continue;
            }

            // A field is `name: value`. The single space after the colon is
            // optional and belongs to the format, not to the value.
            let (field, value) = match line.split_once(':') {
                Some((field, value)) => (field, value.strip_prefix(' ').unwrap_or(value)),
                None => (line, ""),
            };

            match field {
                "event" => self.event = value.to_string(),
                "data" => self.data_lines.push(value.to_string()),
                // `id`, `retry` and unknown fields are not needed by this
                // client. Unknown fields must be ignored per the SSE spec.
                _ => {}
            }
        }

        events
    }

    /// Builds one event from the fields accumulated so far and resets them.
    ///
    /// Per the SSE specification, a block with no `data:` lines dispatches
    /// nothing. The event name defaults to `"message"` when the stream did
    /// not send an `event:` field.
    fn dispatch(&mut self) -> Option<SseEvent> {
        if self.data_lines.is_empty() {
            self.event.clear();
            return None;
        }

        let data = self.data_lines.join("\n");
        self.data_lines.clear();
        let event = if self.event.is_empty() {
            "message".to_string()
        } else {
            std::mem::take(&mut self.event)
        };

        Some(SseEvent { event, data })
    }
}

// ── Tests ────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    /// An event can arrive split at any byte, even inside the event name.
    /// Feeding the two halves separately must produce the same event as
    /// feeding the whole payload at once.
    #[test]
    fn parser_reassembles_an_event_split_across_chunks() {
        let mut parser = SseParser::new();
        assert!(parser.feed(b"event: endpo").is_empty());
        let events = parser.feed(b"int\ndata: /mcp/message?session_id=abc\n\n");
        assert_eq!(
            events,
            vec![SseEvent {
                event: "endpoint".to_string(),
                data: "/mcp/message?session_id=abc".to_string(),
            }]
        );
    }

    /// One chunk can contain several events, CRLF line endings, a comment
    /// line and a multi-line data field. Each blank line closes one event.
    #[test]
    fn parser_handles_multiple_events_comments_and_crlf() {
        let mut parser = SseParser::new();
        let payload = b": keep-alive\r\nevent: message\r\ndata: {\"id\":1}\r\n\r\n\
            data: first\ndata: second\n\n";
        let events = parser.feed(payload);
        assert_eq!(
            events,
            vec![
                SseEvent {
                    event: "message".to_string(),
                    data: "{\"id\":1}".to_string(),
                },
                SseEvent {
                    // No event field: the default name applies.
                    event: "message".to_string(),
                    data: "first\nsecond".to_string(),
                },
            ]
        );
    }

    /// A block with no `data:` lines must not dispatch anything, and the
    /// event name must not leak into the next block.
    #[test]
    fn parser_ignores_blocks_without_data_and_resets_the_event_name() {
        let mut parser = SseParser::new();
        let events = parser.feed(b"event: endpoint\n\nevent: other\ndata: x\n\n");
        assert_eq!(
            events,
            vec![SseEvent {
                event: "other".to_string(),
                data: "x".to_string(),
            }]
        );
    }
}
