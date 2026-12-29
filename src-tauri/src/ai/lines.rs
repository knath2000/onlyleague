use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};

/// Read a server-sent event stream and pass each JSON event to `on_event`.
pub async fn read_events(
    mut response: reqwest::Response,
    cancel: &AtomicBool,
    mut on_event: impl FnMut(&Value) -> Result<(), String>,
) -> Result<(), String> {
    let mut buffer = LineBuffer::default();
    while let Some(chunk) = response.chunk().await.map_err(|error| error.to_string())? {
        if cancel.load(Ordering::Relaxed) {
            return Err("Stopped.".to_string());
        }
        for line in buffer.push(&chunk) {
            if let Some(event) = parse_event(&line) {
                on_event(&event)?;
            }
        }
    }
    match buffer.finish().as_deref().and_then(parse_event) {
        Some(event) => on_event(&event),
        None => Ok(()),
    }
}

/// The JSON in a `data:` line. Comments, `[DONE]` and anything unreadable are skipped.
fn parse_event(line: &str) -> Option<Value> {
    serde_json::from_str(line.trim().strip_prefix("data:")?.trim()).ok()
}

/// Splits a byte stream into text lines. Bytes are decoded only once a line is complete, so a
/// character that is split across two network chunks is not turned into `�`.
#[derive(Default)]
pub struct LineBuffer {
    pending: Vec<u8>,
}

impl LineBuffer {
    /// Add a chunk and return the lines it completed.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<String> {
        self.pending.extend_from_slice(chunk);
        let Some(end) = self.pending.iter().rposition(|byte| *byte == b'\n') else {
            return Vec::new();
        };
        let rest = self.pending.split_off(end + 1);
        let complete = std::mem::replace(&mut self.pending, rest);
        String::from_utf8_lossy(&complete)
            .lines()
            .map(str::to_string)
            .collect()
    }

    /// Return the final line when the stream ended without a newline.
    pub fn finish(self) -> Option<String> {
        let line = String::from_utf8_lossy(&self.pending).trim().to_string();
        (!line.is_empty()).then_some(line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_json_data_lines_are_events() {
        assert_eq!(
            parse_event("data: {\"type\":\"error\"}").unwrap()["type"],
            "error"
        );
        for line in [
            "",
            ": keep-alive",
            "event: message",
            "data: [DONE]",
            "data: {\"cut",
        ] {
            assert!(parse_event(line).is_none(), "{line}");
        }
    }

    #[test]
    fn characters_split_across_chunks_survive() {
        let bytes = "data: Rabadon’s → 🔥\ndata: last é".as_bytes();
        for size in 1..6 {
            let mut buffer = LineBuffer::default();
            let mut lines = Vec::new();
            for chunk in bytes.chunks(size) {
                lines.extend(buffer.push(chunk));
            }
            lines.extend(buffer.finish());
            assert_eq!(lines, ["data: Rabadon’s → 🔥", "data: last é"]);
        }
    }
}
