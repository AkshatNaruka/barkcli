//! Oversize tool output goes to disk; the model gets head+tail and a locator
//! (spec §3.4, evidence K14).

use std::fs::OpenOptions;
use std::io::{Error, ErrorKind, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static COUNTER: AtomicU64 = AtomicU64::new(0);

pub struct Spill {
    dir: PathBuf,
}

impl Spill {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    pub fn save(&self, call_id: &str, content: &str) -> std::io::Result<String> {
        std::fs::create_dir_all(&self.dir)?;
        let safe: String = call_id
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
            .collect();
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let locator = format!("{safe}-{nanos}-{}.txt", COUNTER.fetch_add(1, Ordering::Relaxed));
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(self.dir.join(&locator))?;
        file.write_all(content.as_bytes())?;
        file.sync_all()?;
        Ok(locator)
    }

    pub fn read(&self, locator: &str) -> std::io::Result<String> {
        if locator.is_empty() || locator.contains('/') || locator.contains('\\') || locator.contains("..") {
            return Err(Error::new(ErrorKind::InvalidInput, "invalid spill locator"));
        }
        std::fs::read_to_string(self.dir.join(locator))
    }
}

/// First and last `keep_each` bytes, cut on char boundaries, never overlapping.
pub fn head_tail(s: &str, keep_each: usize) -> (&str, &str) {
    let mut h = keep_each.min(s.len());
    while h > 0 && !s.is_char_boundary(h) {
        h -= 1;
    }
    let mut t = s.len().saturating_sub(keep_each).max(h);
    while t < s.len() && !s.is_char_boundary(t) {
        t += 1;
    }
    (&s[..h], &s[t..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_and_read_round_trip_with_private_mode() {
        let dir = tempfile::tempdir().unwrap();
        let spill = Spill::new(dir.path().join("spill"));
        let loc = spill.save("call/1:x", "hello").unwrap();
        assert!(!loc.contains('/') && !loc.contains(':'), "{loc}");
        assert_eq!(spill.read(&loc).unwrap(), "hello");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.path().join("spill").join(&loc)).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn read_rejects_traversal() {
        let dir = tempfile::tempdir().unwrap();
        let spill = Spill::new(dir.path());
        for bad in ["../etc/passwd", "a/b", "..", "a\\b"] {
            assert!(spill.read(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn head_tail_is_utf8_safe_and_non_overlapping() {
        let s = "é".repeat(100); // 2 bytes per char
        let (h, t) = head_tail(&s, 51);
        assert!(h.len() <= 51 && t.len() <= 51);
        assert!(s.starts_with(h) && s.ends_with(t));
        let short = "abc";
        let (h, t) = head_tail(short, 10);
        assert_eq!(h, "abc");
        assert_eq!(t, "");
    }
}
