use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};

use crate::protocol::{Request, Response, send};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Saved {
    pub at: DateTime<Local>,
    pub request: Request,
}

pub fn path_from_env(default: &Path) -> PathBuf {
    std::env::var_os("PUSHPAK_OUTBOX")
        .map(PathBuf::from)
        .unwrap_or_else(|| default.to_path_buf())
}

pub fn append(path: &Path, request: &Request) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut line = serde_json::to_string(&Saved {
        at: Local::now(),
        request: request.clone(),
    })?;
    line.push('\n');
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .with_context(|| format!("open {}", path.display()))?;
    file.write_all(line.as_bytes())?;
    Ok(())
}

pub fn deliver(
    socket: &Path,
    outbox: &Path,
    request: &Request,
    timeout: Option<Duration>,
) -> Result<Response> {
    match send(socket, request, timeout) {
        Ok(response) => Ok(response),
        Err(err) if matches!(request, Request::Gate { .. }) => Err(err),
        Err(_) => {
            append(outbox, request)?;
            Ok(Response::Ok)
        }
    }
}

pub fn drain(path: &Path) -> Result<Vec<Saved>> {
    let taken = path.with_extension(format!("draining-{}", std::process::id()));
    match std::fs::rename(path, &taken) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err).with_context(|| format!("take {}", path.display())),
    }
    let text = std::fs::read_to_string(&taken)?;
    let saved = text
        .lines()
        .filter_map(|line| serde_json::from_str::<Saved>(line).ok())
        .collect();
    std::fs::remove_file(&taken)?;
    Ok(saved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::WorkerState;

    fn status(card: &str) -> Request {
        Request::Status {
            card_id: card.into(),
            state: WorkerState::Done,
            step: Some("pushed".into()),
            note: None,
        }
    }

    #[test]
    fn reports_saved_while_the_board_is_closed_come_back_in_order_once() {
        let dir = tempfile::tempdir().unwrap();
        let outbox = dir.path().join("state/outbox.jsonl");
        let missing_socket = dir.path().join("no.sock");
        assert_eq!(
            deliver(&missing_socket, &outbox, &status("a"), None).unwrap(),
            Response::Ok
        );
        deliver(&missing_socket, &outbox, &status("b"), None).unwrap();
        std::fs::OpenOptions::new()
            .append(true)
            .open(&outbox)
            .unwrap()
            .write_all(b"not json\n")
            .unwrap();

        let saved = drain(&outbox).unwrap();
        let cards: Vec<&str> = saved.iter().map(|s| s.request.card_id()).collect();
        assert_eq!(cards, ["a", "b"]);
        assert!(drain(&outbox).unwrap().is_empty());
    }

    #[test]
    fn gate_requests_are_never_saved_for_later() {
        let dir = tempfile::tempdir().unwrap();
        let outbox = dir.path().join("outbox.jsonl");
        let gate = Request::Gate {
            card_id: "a".into(),
            tool_name: "Bash".into(),
            tool_input: serde_json::json!({}),
        };
        assert!(deliver(&dir.path().join("no.sock"), &outbox, &gate, None).is_err());
        assert!(!outbox.exists());
    }
}
