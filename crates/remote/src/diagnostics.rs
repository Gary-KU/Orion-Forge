//! Bounded process-local diagnostics. No raw error, path, command, address or
//! user-supplied text can enter the event schema, even with a tracing subscriber.
use serde::Serialize;
use std::{
    collections::VecDeque,
    sync::Mutex,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

const LIMIT: usize = 256;
static EVENTS: Mutex<VecDeque<Event>> = Mutex::new(VecDeque::new());

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    SshConnect,
    HostVerification,
    Authentication,
    SftpConnect,
    SftpRequest,
    IndexQuery,
    Transfer,
}
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Ok,
    Failed,
    Timeout,
    Disconnected,
    HostKey,
    Denied,
    NotFound,
    Index(crate::index_error::ErrorCode),
}

#[derive(Clone, Copy, Serialize)]
struct Event {
    unix_ms: u128,
    operation: Operation,
    outcome: Outcome,
    elapsed_ms: u128,
}

pub struct Timer {
    operation: Operation,
    start: Instant,
}
impl Timer {
    pub fn start(operation: Operation) -> Self {
        Self {
            operation,
            start: Instant::now(),
        }
    }
    pub fn finish(self, outcome: Outcome) {
        let operation = self.operation;
        let elapsed_ms = self.start.elapsed().as_millis();
        let event = Event {
            unix_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis(),
            operation,
            outcome,
            elapsed_ms,
        };
        {
            let mut log = EVENTS.lock().unwrap_or_else(|e| e.into_inner());
            if log.len() == LIMIT {
                log.pop_front();
            }
            log.push_back(event);
        }
        tracing::info!(target:"forge_remote::diagnostics", ?operation, ?outcome, elapsed_ms=elapsed_ms as u64);
    }
    pub fn index_result<T>(
        self,
        r: Result<T, crate::index_error::IndexError>,
    ) -> Result<T, crate::index_error::IndexError> {
        self.finish(match &r {
            Ok(_) => Outcome::Ok,
            Err(error) => Outcome::Index(error.code),
        });
        r
    }
    pub fn result<T, E>(self, r: Result<T, E>) -> Result<T, E> {
        self.finish(if r.is_ok() {
            Outcome::Ok
        } else {
            Outcome::Failed
        });
        r
    }
}

pub fn snapshot() -> Result<Vec<u8>, serde_json::Error> {
    let events = EVENTS.lock().unwrap_or_else(|e| e.into_inner()).clone();
    serde_json::to_vec_pretty(
        &serde_json::json!({"schema":1,"os":std::env::consts::OS,"arch":std::env::consts::ARCH,"events":events}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_and_redacted_before_serialization() {
        for _ in 0..LIMIT + 7 {
            let _ =
                Timer::start(Operation::Transfer).result::<(), _>(Err("private@host:/path/key"));
        }
        let bytes = snapshot().unwrap();
        assert!(!std::str::from_utf8(&bytes).unwrap().contains("private"));
        let report: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let events = report["events"].as_array().unwrap();
        assert_eq!(events.len(), LIMIT);
        for event in events {
            assert!(event.as_object().unwrap().keys().all(|k| matches!(
                k.as_str(),
                "operation" | "outcome" | "elapsed_ms" | "unix_ms"
            )));
        }
    }
}
