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
