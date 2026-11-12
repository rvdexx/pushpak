use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Request {
    Status {
        card_id: String,
        state: WorkerState,
        step: Option<String>,
        note: Option<String>,
    },
    Link {
        card_id: String,
        kind: String,
        url: String,
    },
    Hook {
        card_id: String,
        event: String,
        payload: Value,
    },
    Gate {
        card_id: String,
        tool_name: String,
        tool_input: Value,
    },
}

impl Request {
    pub fn card_id(&self) -> &str {
        match self {
            Request::Status { card_id, .. }
            | Request::Link { card_id, .. }
            | Request::Hook { card_id, .. }
            | Request::Gate { card_id, .. } => card_id,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerState {
    Working,
    Blocked,
    Done,
}

impl WorkerState {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "working" => Some(WorkerState::Working),
            "blocked" => Some(WorkerState::Blocked),
            "done" => Some(WorkerState::Done),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Response {
    Ok,
    Gate {
        verdict: GateVerdict,
        reason: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        updated_input: Option<Value>,
    },
    Error {
        message: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GateVerdict {
    Pass,
    Allow,
    Deny,
}

pub fn send(socket: &Path, request: &Request, read_timeout: Option<Duration>) -> Result<Response> {
    let mut stream =
        UnixStream::connect(socket).with_context(|| format!("connect {}", socket.display()))?;
    stream.set_read_timeout(read_timeout)?;
    let mut line = serde_json::to_string(request)?;
    line.push('\n');
    stream.write_all(line.as_bytes())?;
    stream.flush()?;
    let mut reply = String::new();
    BufReader::new(stream).read_line(&mut reply)?;
    if reply.trim().is_empty() {
        bail!("pushpak closed the connection without a reply");
    }
    Ok(serde_json::from_str(reply.trim())?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn request_wire_format_is_tagged() {
        let request = Request::Status {
            card_id: "c".into(),
            state: WorkerState::Working,
            step: Some("tests".into()),
            note: None,
        };
        let wire = serde_json::to_value(&request).unwrap();
        assert_eq!(
            wire,
            json!({"type": "status", "card_id": "c", "state": "working", "step": "tests", "note": null})
        );
        assert_eq!(serde_json::from_value::<Request>(wire).unwrap(), request);
    }
}
