//! Minimal incremental Server-Sent Events parser.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseEvent {
    pub event: String,
    pub data: String,
}

/// Buffers raw bytes and decodes only complete events, so a multi-byte UTF-8
/// character split across network chunks is never corrupted.
#[derive(Default)]
pub struct SseParser {
    buf: Vec<u8>,
}

fn find_event_end(buf: &[u8]) -> Option<(usize, usize)> {
    let lf = buf.windows(2).position(|w| w == b"\n\n").map(|i| (i, 2));
    let crlf = buf.windows(4).position(|w| w == b"\r\n\r\n").map(|i| (i, 4));
    match (lf, crlf) {
        (Some(a), Some(b)) => Some(if a.0 <= b.0 { a } else { b }),
        (a, b) => a.or(b),
    }
}

impl SseParser {
    /// Feed raw bytes; returns every complete event.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<SseEvent> {
        self.buf.extend_from_slice(chunk);
        let mut out = Vec::new();
        while let Some((end, sep)) = find_event_end(&self.buf) {
            let raw: Vec<u8> = self.buf.drain(..end + sep).collect();
            let text = String::from_utf8_lossy(&raw[..end]).replace("\r\n", "\n");
            let mut event = String::from("message");
            let mut data: Vec<&str> = Vec::new();
            for line in text.lines() {
                if let Some(v) = line.strip_prefix("event:") {
                    event = v.trim().to_string();
                } else if let Some(v) = line.strip_prefix("data:") {
                    data.push(v.strip_prefix(' ').unwrap_or(v));
                }
            }
            if !data.is_empty() {
                out.push(SseEvent { event, data: data.join("\n") });
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multibyte_utf8_split_across_chunks_is_preserved() {
        let event = "data: {\"t\":\"héllo 世界 🙂\"}\n\n".as_bytes().to_vec();
        for cut in 1..event.len() {
            let mut p = SseParser::default();
            let mut evs = p.push(&event[..cut]);
            evs.extend(p.push(&event[cut..]));
            assert_eq!(evs.len(), 1, "cut {cut}");
            assert_eq!(evs[0].data, "{\"t\":\"héllo 世界 🙂\"}", "cut {cut}");
        }
    }

    #[test]
    fn splits_events_across_chunks_and_crlf() {
        let mut p = SseParser::default();
        assert!(p.push(b"event: a\r\nda").is_empty());
        let evs = p.push(b"ta: {\"x\":1}\r\n\r\nevent: b\ndata: 2\n\n");
        assert_eq!(evs, vec![
            SseEvent { event: "a".into(), data: "{\"x\":1}".into() },
            SseEvent { event: "b".into(), data: "2".into() },
        ]);
    }
}
