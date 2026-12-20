//! Local-only replay record (ADR-0009). No payload bytes, no TLS keys.

use crate::error::ErrorKind;
use serde::{Deserialize, Serialize};
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttemptRecord {
    pub strategy: String,
    pub outcome: String,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplayRecord {
    pub schema: u32,
    pub session: u64,
    pub host: String,
    pub sni: Option<String>,
    pub attempts: Vec<AttemptRecord>,
    pub selected: Option<String>,
    pub error: Option<ErrorKind>,
}

impl ReplayRecord {
    pub fn new(session: u64, host: impl Into<String>) -> Self {
        Self {
            schema: 1,
            session,
            host: host.into(),
            sni: None,
            attempts: Vec::new(),
            selected: None,
            error: None,
        }
    }

    pub fn attempt(
        &mut self,
        strategy: impl Into<String>,
        outcome: impl Into<String>,
        elapsed_ms: u64,
    ) {
        self.attempts.push(AttemptRecord {
            strategy: strategy.into(),
            outcome: outcome.into(),
            elapsed_ms,
        });
    }
}

#[derive(Debug)]
pub struct ReplayWriter {
    path: std::path::PathBuf,
}

impl ReplayWriter {
    pub fn new(path: impl AsRef<Path>) -> Self {
        Self {
            path: path.as_ref().to_path_buf(),
        }
    }

    pub fn append(&self, record: &ReplayRecord) -> io::Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;
        let line = serde_json::to_string(record)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        writeln!(file, "{line}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_jsonl_without_payload() {
        let path = std::env::temp_dir().join(format!(
            "dpi-replay-{}-{}.jsonl",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let writer = ReplayWriter::new(&path);
        let mut r = ReplayRecord::new(7, "api.x.com");
        r.sni = Some("api.x.com".into());
        r.attempt("split", "tcp_reset", 120);
        r.selected = Some("fake".into());
        r.error = Some(ErrorKind::TcpReset);
        writer.append(&r).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"api.x.com\""));
        assert!(!text.contains("payload"));
        let _ = std::fs::remove_file(path);
    }
}
