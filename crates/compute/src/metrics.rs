//! Job metrics convention.
//!
//! A job reports numbers the coordinator can aggregate across shards in two
//! ways, both optional:
//!
//! - print `SOMNIQ_METRIC name=value` on its own stdout line (later lines with
//!   the same name win), or
//! - write a flat JSON object to `somniq-metrics.json` in its working
//!   directory. The file is read after the process exits and wins over stdout.
//!
//! Values parse as JSON numbers or booleans when they can, otherwise they stay
//! strings. Both sources are bounded so a chatty job cannot bloat the result
//! manifest.

use serde_json::{Map, Value};
use std::{collections::BTreeMap, fs, path::Path};

pub const METRICS_FILE: &str = "somniq-metrics.json";
pub const METRIC_LINE_PREFIX: &str = "SOMNIQ_METRIC ";
const MAX_METRICS: usize = 256;
const MAX_NAME_CHARS: usize = 64;
const MAX_VALUE_CHARS: usize = 256;
const MAX_LINE_BYTES: usize = 4 * 1024;
const MAX_FILE_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Default)]
pub(crate) struct MetricScanner {
    pending: Vec<u8>,
    /// The current line is longer than any metric line can be; skip to `\n`.
    discarding: bool,
    metrics: BTreeMap<String, Value>,
}

impl MetricScanner {
    pub(crate) fn feed(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            if byte == b'\n' {
                if !self.discarding {
                    let line = std::mem::take(&mut self.pending);
                    self.line(&String::from_utf8_lossy(&line));
                }
                self.pending.clear();
                self.discarding = false;
            } else if !self.discarding {
                if self.pending.len() >= MAX_LINE_BYTES {
                    self.pending.clear();
                    self.discarding = true;
                } else {
                    self.pending.push(byte);
                }
            }
        }
    }

    pub(crate) fn finish(mut self, working_directory: &Path) -> BTreeMap<String, Value> {
        if !self.discarding && !self.pending.is_empty() {
            let line = std::mem::take(&mut self.pending);
            self.line(&String::from_utf8_lossy(&line));
        }
        for (name, value) in read_metrics_file(&working_directory.join(METRICS_FILE)) {
            self.insert(name, value);
        }
        self.metrics
    }

    fn line(&mut self, line: &str) {
        let Some(rest) = line.trim_end_matches('\r').strip_prefix(METRIC_LINE_PREFIX) else {
            return;
        };
        let Some((name, value)) = rest.split_once('=') else {
            return;
        };
        self.insert(name.trim().to_string(), parse_value(value.trim()));
    }

    fn insert(&mut self, name: String, value: Value) {
        if !valid_name(&name) {
            return;
        }
        let value = match value {
            Value::String(text) if text.chars().count() > MAX_VALUE_CHARS => {
                Value::String(text.chars().take(MAX_VALUE_CHARS).collect())
            }
            Value::String(_) | Value::Number(_) | Value::Bool(_) => value,
            _ => return,
        };
        if self.metrics.len() >= MAX_METRICS && !self.metrics.contains_key(&name) {
            return;
        }
        self.metrics.insert(name, value);
    }
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= MAX_NAME_CHARS
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/'))
}

fn parse_value(text: &str) -> Value {
    match text {
        "true" => return Value::Bool(true),
        "false" => return Value::Bool(false),
        _ => {}
    }
    if let Ok(number) = text.parse::<i64>() {
        return Value::from(number);
    }
    if let Ok(number) = text.parse::<f64>() {
        if number.is_finite() {
            if let Some(number) = serde_json::Number::from_f64(number) {
                return Value::Number(number);
            }
        }
    }
    Value::String(text.to_string())
}

fn read_metrics_file(path: &Path) -> Vec<(String, Value)> {
    let Ok(metadata) = fs::metadata(path) else {
        return Vec::new();
    };
    if !metadata.is_file() || metadata.len() > MAX_FILE_BYTES {
        return Vec::new();
    }
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    match serde_json::from_str::<Map<String, Value>>(text.trim_start_matches('\u{feff}')) {
        Ok(map) => map.into_iter().collect(),
        Err(_) => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_metric_lines_split_across_chunks() {
        let mut scanner = MetricScanner::default();
        scanner.feed(b"epoch 1\nSOMNIQ_METRIC acc=0.");
        scanner.feed(b"91\r\nSOMNIQ_METRIC steps=120\nSOMNIQ_METRIC ok=true\n");
        scanner.feed(b"SOMNIQ_METRIC note=converged early");
        let dir = tempfile::tempdir().expect("tempdir");
        let metrics = scanner.finish(dir.path());
        assert_eq!(metrics["acc"], Value::from(0.91));
        assert_eq!(metrics["steps"], Value::from(120));
        assert_eq!(metrics["ok"], Value::Bool(true));
        assert_eq!(metrics["note"], Value::from("converged early"));
    }

    #[test]
    fn file_wins_and_bad_entries_are_dropped() {
        let dir = tempfile::tempdir().expect("tempdir");
        fs::write(
            dir.path().join(METRICS_FILE),
            r#"{"acc": 0.5, "nested": {"x": 1}, "bad name": 2}"#,
        )
        .expect("write");
        let mut scanner = MetricScanner::default();
        scanner.feed(b"SOMNIQ_METRIC acc=0.9\nSOMNIQ_METRIC =3\nSOMNIQ_METRIC x\n");
        let metrics = scanner.finish(dir.path());
        assert_eq!(metrics.len(), 1);
        assert_eq!(metrics["acc"], Value::from(0.5));
    }

    #[test]
    fn overlong_lines_are_skipped_not_truncated_into_metrics() {
        let mut scanner = MetricScanner::default();
        let mut long = b"SOMNIQ_METRIC big=".to_vec();
        long.extend(std::iter::repeat_n(b'9', MAX_LINE_BYTES + 10));
        long.push(b'\n');
        scanner.feed(&long);
        scanner.feed(b"SOMNIQ_METRIC small=1\n");
        let dir = tempfile::tempdir().expect("tempdir");
        let metrics = scanner.finish(dir.path());
        assert!(!metrics.contains_key("big"));
        assert_eq!(metrics["small"], Value::from(1));
    }
}
