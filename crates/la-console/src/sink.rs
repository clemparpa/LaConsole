use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use crate::config::Sensibles;
use crate::resolve::{Denied, Resolver};

pub const DEFAULT_MAX_OUTPUT_BYTES: usize = 1024 * 1024;
pub const DEFAULT_MAX_WRITE_BYTES: usize = 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum SinkError {
    #[error("path denied: {0}")]
    Denied(#[from] Denied),
    #[error("sensitive file: {0}")]
    Sensitive(String),
    #[error("write bound exceeded: {0} bytes max")]
    WriteBoundExceeded(usize),
    #[error("disk quota exceeded: {0} bytes max per command")]
    QuotaExceeded(u64),
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
}

/// Per-command disk write quota, shared through `Arc` between every sink a
/// command opens (redirects + in-place rewrites like `sed -i`).
pub struct DiskQuota {
    max: u64,
    used: AtomicU64,
}

impl DiskQuota {
    pub fn new(max: u64) -> Self {
        Self {
            max,
            used: AtomicU64::new(0),
        }
    }

    pub fn try_consume(&self, n: u64) -> Result<(), u64> {
        let mut current = self.used.load(Ordering::Relaxed);
        loop {
            let Some(next) = current.checked_add(n) else {
                return Err(self.max);
            };
            if next > self.max {
                return Err(self.max);
            }
            match self.used.compare_exchange_weak(
                current,
                next,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => return Ok(()),
                Err(actual) => current = actual,
            }
        }
    }

    pub fn used(&self) -> u64 {
        self.used.load(Ordering::Relaxed)
    }
}

pub trait Sink {
    fn write(&mut self, bytes: &[u8]) -> Result<usize, SinkError>;
}

struct TruncatedBuf {
    max: usize,
    head: Vec<u8>,
    tail: VecDeque<u8>,
    total: usize,
    overflowed: bool,
}

impl TruncatedBuf {
    fn new(max: usize) -> Self {
        Self {
            max,
            head: Vec::new(),
            tail: VecDeque::new(),
            total: 0,
            overflowed: false,
        }
    }

    fn push(&mut self, bytes: &[u8]) {
        self.total += bytes.len();
        if !self.overflowed {
            self.head.extend_from_slice(bytes);
            if self.head.len() > self.max {
                let head_keep = self.max / 2;
                let tail_keep = self.max - head_keep;
                self.tail = self.head[self.head.len() - tail_keep..]
                    .iter()
                    .copied()
                    .collect();
                self.head.truncate(head_keep);
                self.overflowed = true;
            }
            return;
        }
        let tail_keep = self.max - self.max / 2;
        for &b in bytes {
            self.tail.push_back(b);
            if self.tail.len() > tail_keep {
                self.tail.pop_front();
            }
        }
    }

    fn into_bytes(self) -> (Vec<u8>, bool) {
        if !self.overflowed {
            return (self.head, false);
        }
        let mut out = self.head;
        out.extend(self.tail.iter().copied());
        (out, true)
    }
}

pub struct FileSink {
    file: File,
    written: usize,
    max_write_bytes: usize,
    quota: Option<Arc<DiskQuota>>,
}

impl FileSink {
    #[allow(clippy::disallowed_methods)] // écriture, indisponible en phase 1 (D1.5), reprise en phase 4
    pub fn create(
        resolver: &Resolver,
        rel_path: &str,
        append: bool,
        sensibles: &Sensibles,
        max_write_bytes: usize,
        quota: Option<Arc<DiskQuota>>,
    ) -> Result<Self, SinkError> {
        let target = resolver.resolve(rel_path)?;
        let rel = target
            .strip_prefix(resolver.root())
            .map_err(|_| Denied::AbsoluteOutsideRoot)?;
        let rel_str = crate::platform::path_to_slash(rel);
        if sensibles.is_sensitive(&rel_str, target.is_dir()) {
            return Err(SinkError::Sensitive(rel_str));
        }
        let file = if append {
            OpenOptions::new().create(true).append(true).open(&target)?
        } else {
            OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&target)?
        };
        Ok(Self {
            file,
            written: 0,
            max_write_bytes,
            quota,
        })
    }

    pub fn written(&self) -> usize {
        self.written
    }
}

impl Sink for FileSink {
    fn write(&mut self, bytes: &[u8]) -> Result<usize, SinkError> {
        if self.written + bytes.len() > self.max_write_bytes {
            return Err(SinkError::WriteBoundExceeded(self.max_write_bytes));
        }
        if let Some(quota) = &self.quota {
            quota
                .try_consume(bytes.len() as u64)
                .map_err(SinkError::QuotaExceeded)?;
        }
        self.file.write_all(bytes)?;
        self.written += bytes.len();
        Ok(bytes.len())
    }
}

impl FileSink {
    pub fn finish(mut self) -> Result<(), SinkError> {
        self.file.flush()?;
        Ok(())
    }
}

/// Sortie renvoyée à l'appelant, bornée. Le masquage par format (D1.9) est
/// appliqué par la console sur la réponse complète.
pub struct CallerSink {
    buf: TruncatedBuf,
}

impl CallerSink {
    pub fn new(max_output_bytes: usize) -> Self {
        Self {
            buf: TruncatedBuf::new(max_output_bytes),
        }
    }

    pub fn finish(self) -> (String, bool) {
        let (bytes, truncated) = self.buf.into_bytes();
        (String::from_utf8_lossy(&bytes).into_owned(), truncated)
    }
}

impl Sink for CallerSink {
    fn write(&mut self, bytes: &[u8]) -> Result<usize, SinkError> {
        self.buf.push(bytes);
        Ok(bytes.len())
    }
}

pub struct PipeSink {
    buf: TruncatedBuf,
}

impl PipeSink {
    pub fn new(max_output_bytes: usize) -> Self {
        Self {
            buf: TruncatedBuf::new(max_output_bytes),
        }
    }

    pub fn finish(self) -> (Vec<u8>, bool) {
        self.buf.into_bytes()
    }
}

impl Sink for PipeSink {
    fn write(&mut self, bytes: &[u8]) -> Result<usize, SinkError> {
        self.buf.push(bytes);
        Ok(bytes.len())
    }
}

/// Renvoie le chemin relatif de `target` s'il est sensible (lui-même ou par un
/// dossier parent), selon la liste de `la-console.toml`.
pub fn sensitive_match(sensibles: &Sensibles, root: &Path, target: &Path) -> Option<String> {
    let rel = target.strip_prefix(root).ok()?;
    let rel_str = crate::platform::path_to_slash(rel);
    sensibles
        .is_sensitive(&rel_str, target.is_dir())
        .then_some(rel_str)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn resolver(dir: &tempfile::TempDir) -> Resolver {
        Resolver::new(dir.path()).unwrap()
    }

    #[test]
    fn file_sink_denies_escape_before_creating_anything() {
        let dir = tempfile::tempdir().unwrap();
        let r = resolver(&dir);
        let err = FileSink::create(&r, "../evil.txt", false, &Sensibles::none(), 1024, None)
            .err()
            .unwrap();
        assert!(matches!(err, SinkError::Denied(_)));
        assert!(!dir.path().join("../evil.txt").exists());
        assert!(!dir.path().parent().unwrap().join("evil.txt").exists());
    }

    #[test]
    fn file_sink_denies_sensitive_path_before_opening() {
        let dir = tempfile::tempdir().unwrap();
        let r = resolver(&dir);
        let sensibles = Sensibles::new(&["*.env"]).unwrap();
        let err = FileSink::create(&r, ".env", false, &sensibles, 1024, None)
            .err()
            .unwrap();
        assert!(matches!(err, SinkError::Sensitive(_)));
        assert!(!dir.path().join(".env").exists());
    }

    #[test]
    fn file_sink_enforces_write_bound() {
        let dir = tempfile::tempdir().unwrap();
        let r = resolver(&dir);
        let mut sink = FileSink::create(&r, "out.txt", false, &Sensibles::none(), 5, None).unwrap();
        assert_eq!(sink.write(b"abc").unwrap(), 3);
        assert!(matches!(
            sink.write(b"def"),
            Err(SinkError::WriteBoundExceeded(5))
        ));
        sink.finish().unwrap();
        assert_eq!(fs::read(dir.path().join("out.txt")).unwrap(), b"abc");
    }

    #[test]
    fn file_sink_append_mode_appends() {
        let dir = tempfile::tempdir().unwrap();
        let r = resolver(&dir);
        fs::write(dir.path().join("log.txt"), b"one\n").unwrap();
        let mut sink =
            FileSink::create(&r, "log.txt", true, &Sensibles::none(), 1024, None).unwrap();
        sink.write(b"two\n").unwrap();
        sink.finish().unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join("log.txt")).unwrap(),
            "one\ntwo\n"
        );
    }

    #[test]
    fn file_sink_truncate_mode_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let r = resolver(&dir);
        fs::write(dir.path().join("log.txt"), b"old-content").unwrap();
        let mut sink =
            FileSink::create(&r, "log.txt", false, &Sensibles::none(), 1024, None).unwrap();
        sink.write(b"new").unwrap();
        sink.finish().unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join("log.txt")).unwrap(),
            "new"
        );
    }

    #[test]
    fn caller_sink_passes_through_under_bound() {
        let mut sink = CallerSink::new(1024);
        sink.write(b"hello\n").unwrap();
        let (out, truncated) = sink.finish();
        assert!(!truncated);
        assert_eq!(out, "hello\n");
    }

    #[test]
    fn caller_sink_truncates_head_and_tail_over_bound() {
        let mut sink = CallerSink::new(10);
        sink.write(b"0123456789ABCDEF").unwrap();
        let (out, truncated) = sink.finish();
        assert!(truncated);
        assert_eq!(out.len(), 10);
        assert!(out.starts_with("01234"));
        assert!(out.ends_with("BCDEF"));
    }

    #[test]
    fn pipe_sink_truncates_but_never_masks() {
        let mut sink = PipeSink::new(8);
        sink.write(b"tok-abc123-extra").unwrap();
        let (out, truncated) = sink.finish();
        assert!(truncated);
        assert_eq!(out, b"tok-xtra");
    }

    #[test]
    fn pipe_sink_passes_through_under_bound() {
        let mut sink = PipeSink::new(1024);
        sink.write(b"raw tok-abc123").unwrap();
        let (out, truncated) = sink.finish();
        assert!(!truncated);
        assert_eq!(out, b"raw tok-abc123");
    }

    #[test]
    fn sensitive_match_reports_relative_path() {
        let dir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        let target = root.join("cfg/.env");
        let re = crate::config::Sensibles::new(&["*.env"]).unwrap();
        assert_eq!(
            sensitive_match(&re, &root, &target),
            Some("cfg/.env".to_string())
        );
        assert_eq!(sensitive_match(&re, &root, &root.join("ok.txt")), None);
    }

    #[test]
    fn file_sink_enforces_shared_disk_quota() {
        let dir = tempfile::tempdir().unwrap();
        let r = resolver(&dir);
        let quota = std::sync::Arc::new(DiskQuota::new(5));
        let mut a = FileSink::create(
            &r,
            "a.txt",
            false,
            &Sensibles::none(),
            1024,
            Some(quota.clone()),
        )
        .unwrap();
        let mut b = FileSink::create(
            &r,
            "b.txt",
            false,
            &Sensibles::none(),
            1024,
            Some(quota.clone()),
        )
        .unwrap();
        a.write(b"abc").unwrap();
        b.write(b"de").unwrap();
        assert!(matches!(b.write(b"f"), Err(SinkError::QuotaExceeded(5))));
        assert_eq!(quota.used(), 5);
    }

    #[test]
    fn disk_quota_counts_across_sinks() {
        let quota = DiskQuota::new(10);
        assert!(quota.try_consume(6).is_ok());
        assert!(quota.try_consume(4).is_ok());
        assert!(quota.try_consume(1).is_err());
        assert_eq!(quota.used(), 10);
    }
}
