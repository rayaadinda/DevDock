use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, RwLock};

use devdock_core::{LogEntry, ServiceId};

/// Thread-safe, bounded ring buffer store for captured service logs.
#[derive(Clone, Debug)]
pub struct LogHub {
    max_lines_per_service: usize,
    inner: Arc<RwLock<HashMap<ServiceId, VecDeque<LogEntry>>>>,
}

impl Default for LogHub {
    fn default() -> Self {
        Self::new(Self::DEFAULT_MAX_LINES_PER_SERVICE)
    }
}

impl LogHub {
    /// Default per-service line retention limit.
    pub const DEFAULT_MAX_LINES_PER_SERVICE: usize = 5_000;

    /// Creates a `LogHub` retaining at most `max_lines_per_service` lines per service.
    pub fn new(max_lines_per_service: usize) -> Self {
        Self {
            max_lines_per_service: max_lines_per_service.max(1),
            inner: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    /// Appends one log entry, evicting the oldest entry if the service buffer is full.
    pub fn push(&self, entry: LogEntry) {
        let mut guard = self.inner.write().unwrap_or_else(|err| err.into_inner());
        let deque = guard
            .entry(entry.service_id.clone())
            .or_insert_with(|| VecDeque::with_capacity(self.max_lines_per_service.min(256)));
        if deque.len() >= self.max_lines_per_service {
            deque.pop_front();
        }
        deque.push_back(entry);
    }

    /// Returns the number of retained lines for `service_id`.
    pub fn len(&self, service_id: &ServiceId) -> usize {
        let guard = self.inner.read().unwrap_or_else(|err| err.into_inner());
        guard.get(service_id).map_or(0, VecDeque::len)
    }

    /// Returns `true` if no lines are stored for `service_id`.
    pub fn is_empty(&self, service_id: &ServiceId) -> bool {
        self.len(service_id) == 0
    }

    /// Returns a cloned snapshot of all retained lines for `service_id`.
    pub fn snapshot(&self, service_id: &ServiceId) -> Vec<LogEntry> {
        let guard = self.inner.read().unwrap_or_else(|err| err.into_inner());
        guard
            .get(service_id)
            .map_or_else(Vec::new, |deque| deque.iter().cloned().collect())
    }

    /// Returns up to the most recent `count` log lines for `service_id`.
    pub fn tail(&self, service_id: &ServiceId, count: usize) -> Vec<LogEntry> {
        let guard = self.inner.read().unwrap_or_else(|err| err.into_inner());
        let Some(deque) = guard.get(service_id) else {
            return Vec::new();
        };
        let skip = deque.len().saturating_sub(count);
        deque.iter().skip(skip).cloned().collect()
    }

    /// Returns all entries matching `query` case-insensitively.
    pub fn search(&self, service_id: &ServiceId, query: &str) -> Vec<LogEntry> {
        if query.is_empty() {
            return self.snapshot(service_id);
        }
        let needle = query.to_ascii_lowercase();
        let guard = self.inner.read().unwrap_or_else(|err| err.into_inner());
        let Some(deque) = guard.get(service_id) else {
            return Vec::new();
        };
        deque
            .iter()
            .filter(|entry| entry.line.to_ascii_lowercase().contains(&needle))
            .cloned()
            .collect()
    }

    /// Removes all retained lines for `service_id`.
    pub fn clear(&self, service_id: &ServiceId) {
        let mut guard = self.inner.write().unwrap_or_else(|err| err.into_inner());
        guard.remove(service_id);
    }
}

#[cfg(test)]
mod tests {
    use devdock_core::LogStream;

    use super::*;

    #[test]
    fn evicts_oldest_lines_at_capacity() {
        let hub = LogHub::new(3);
        let id = ServiceId::from("api");

        for i in 1..=5 {
            hub.push(LogEntry::new(
                id.clone(),
                LogStream::Stdout,
                format!("line-{i}"),
            ));
        }

        assert_eq!(hub.len(&id), 3);
        assert!(!hub.is_empty(&id));

        let lines: Vec<String> = hub.snapshot(&id).into_iter().map(|e| e.line).collect();
        assert_eq!(lines, vec!["line-3", "line-4", "line-5"]);

        let tail_lines: Vec<String> = hub.tail(&id, 2).into_iter().map(|e| e.line).collect();
        assert_eq!(tail_lines, vec!["line-4", "line-5"]);

        assert_eq!(hub.search(&id, "LINE-4").len(), 1);
        hub.clear(&id);
        assert!(hub.is_empty(&id));
    }
}
